//! Win32 窗口 + 消息循环（事件驱动，空闲不重绘）与 Direct2D 帧调度。

use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, HINSTANCE, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, EndPaint, FillRect, InvalidateRect,
    ScreenToClient, SetBkColor, SetTextColor, UpdateWindow, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DeleteObject, GetDC, GetTextFaceW, ReleaseDC, SelectObject, HBRUSH, HDC, PAINTSTRUCT,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;
const WM_MOUSELEAVE: u32 = 0x02A3;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;

use crate::app::ExplorerApp;
use crate::egui::{self, Context, CursorIcon, Key, Pos2, Renderer, ViewportCommand};
use crate::theme;

pub const WM_REPAINT: u32 = WM_APP + 1;
pub const WM_EDIT_DONE: u32 = WM_APP + 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditKind { Address, Search, Rename }

struct NativeEdit {
    hwnd: HWND,
    orig_proc: isize,
    brush: HBRUSH,
    active: EditKind,
    shown: bool,
}
thread_local! {
    static PLATFORM: RefCell<Option<Box<Platform>>> = RefCell::new(None);
    static EDIT_STATE: RefCell<Option<NativeEdit>> = RefCell::new(None);
}

pub fn ui_scale() -> f32 { PLATFORM.with(|p| p.borrow().as_ref().map(|s| s.scale).unwrap_or(1.0)) }

/// 创建与 D2D 一致的无点阵字体：依次尝试候选，用 GetTextFaceW 验证实际选中的字体，
/// 避免 GDI 因 charset/字体名不匹配把中文 fallback 到点阵宋体。
unsafe fn create_edit_font(size: i32) -> windows::Win32::Graphics::Gdi::HFONT {
    use windows::Win32::Graphics::Gdi::HFONT;
    // GDI 里 "Microsoft YaHei"（不带 UI）对中文最稳；"Microsoft YaHei UI" 在某些机器上
    // 中文会 fallback 到点阵宋体，导致与 DirectWrite 渲染的界面字体明显不同。
    let candidates = [w!("Microsoft YaHei"), w!("微软雅黑"), w!("Microsoft YaHei UI"), w!("Segoe UI")];
    let mut first: Option<HFONT> = None;
    let mut log = String::new();
    for face in candidates {
        let font = CreateFontW(
            -size, 0, 0, 0, 400, 0, 0, 0,
            DEFAULT_CHARSET.0 as u32, 4, 0, CLEARTYPE_QUALITY.0 as u32, 0, face,
        );
        if first.is_none() { first = Some(font); }
        let dc = GetDC(HWND(std::ptr::null_mut()));
        if !dc.0.is_null() {
            let prev = SelectObject(dc, font);
            let mut buf = [0u16; 128];
            let n = GetTextFaceW(dc, Some(&mut buf));
            let name = if n > 0 { String::from_utf16_lossy(&buf[..n as usize]) } else { String::new() };
            log.push_str(&format!("请求 {face:?} -> 实际 {name}\n"));
            let _ = SelectObject(dc, prev);
            let _ = ReleaseDC(HWND(std::ptr::null_mut()), dc);
            let lower = name.to_ascii_lowercase();
            if lower.contains("yahei") || lower.contains("雅黑") || lower.contains("segoe") {
                let _ = std::fs::write("rfe_font.log", &log);
                return font;
            }
        }
        let _ = DeleteObject(font);
    }
    log.push_str("未找到雅黑，使用第一个候选\n");
    let _ = std::fs::write("rfe_font.log", &log);
    first.unwrap()
}

fn edit_get_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd) as usize;
        let mut buf = vec![0u16; len + 1];
        let _ = GetWindowTextW(hwnd, &mut buf);
        let n = buf.iter().position(|&c| c == 0).unwrap_or(len);
        String::from_utf16_lossy(&buf[..n])
    }
}

fn edit_sync_text() {
    let Some((kind, text)) = EDIT_STATE.with(|e| {
        let g = e.borrow();
        g.as_ref().filter(|s| s.shown).map(|s| (s.active, edit_get_text(s.hwnd)))
    }) else { return };
    PLATFORM.with(|cell| {
        let mut g = cell.borrow_mut();
        let Some(p) = g.as_mut() else { return };
        match kind {
            EditKind::Address => { if let Some(a) = p.app.addr_edit.as_mut() { a.text = text; } }
            EditKind::Search => {
                let i = p.app.active;
                p.app.tabs[i].search = text;
                p.app.on_search_changed();
            }
            EditKind::Rename => { if let Some(r) = p.app.renaming.as_mut() { r.text = text; } }
        }
    });
}

fn edit_finish(commit: bool) {
    let Some((kind, text)) = EDIT_STATE.with(|e| {
        let g = e.borrow();
        g.as_ref().filter(|s| s.shown).map(|s| (s.active, edit_get_text(s.hwnd)))
    }) else { return };
    PLATFORM.with(|cell| {
        let mut g = cell.borrow_mut();
        let Some(p) = g.as_mut() else { return };
        match kind {
            EditKind::Address => {
                if commit { p.app.commit_address(text); } else { p.app.addr_edit = None; }
            }
            EditKind::Search => {
                p.app.search_input_active = false;
                let i = p.app.active;
                p.app.tabs[i].search = text;
                if commit { p.app.on_search_changed(); }
            }
            EditKind::Rename => {
                if let Some(r) = p.app.renaming.as_mut() { r.text = text; }
                if commit { p.app.commit_rename(); } else { p.app.cancel_rename(); }
            }
        }
    });
    edit_end();
    unsafe { let hwnd = PLATFORM.with(|p| p.borrow().as_ref().map(|s| s.hwnd).unwrap_or(HWND(std::ptr::null_mut()))); let _ = InvalidateRect(hwnd, None, false); }
}

pub fn edit_begin(kind: EditKind, rect: egui::Rect, text: &str, scale: f32) {
    // 关键：不能在持有 EDIT_STATE borrow 时调用 Win32 API ——
    // SetWindowTextW 会同步发 EN_CHANGE 回 wndproc，那里再 borrow 同一 RefCell 会 panic（release 直接 abort）。
    let (hwnd, changed) = EDIT_STATE.with(|cell| {
        let mut g = cell.borrow_mut();
        let Some(st) = g.as_mut() else { return (None, false) };
        let changed = !st.shown || st.active != kind;
        st.active = kind;
        (Some(st.hwnd), changed)
    });
    let Some(hwnd) = hwnd else { return };
    unsafe {
        let x = (rect.min.x * scale) as i32;
        let y = (rect.min.y * scale) as i32;
        let w = (rect.width() * scale).max(1.0) as i32;
        let h = (rect.height() * scale).max(1.0) as i32;
        let _ = MoveWindow(hwnd, x, y, w, h, false);
        if changed {
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = SetWindowTextW(hwnd, windows::core::PCWSTR::from_raw(wide.as_ptr()));
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetFocus(hwnd);
            // 点击地址框等进入编辑时直接全选，输入即替换。
            let _ = SendMessageW(hwnd, 0x00B1u32, WPARAM(0), LPARAM(-1isize));
            EDIT_STATE.with(|c| { if let Some(st) = c.borrow_mut().as_mut() { st.shown = true; } });
        }
    }
}

pub fn edit_end() {
    let hwnd = EDIT_STATE.with(|cell| {
        let mut g = cell.borrow_mut();
        match g.as_mut() {
            Some(st) if st.shown => { st.shown = false; Some(st.hwnd) }
            _ => None,
        }
    });
    if let Some(hwnd) = hwnd { unsafe { let _ = ShowWindow(hwnd, SW_HIDE); } }
}

pub fn edit_active() -> Option<EditKind> {
    EDIT_STATE.with(|e| e.borrow().as_ref().filter(|s| s.shown).map(|s| s.active))
}

unsafe extern "system" fn edit_subproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_GETDLGCODE => return LRESULT(DLGC_WANTALLKEYS as isize),
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if vk == 0x0D || vk == 0x1B || vk == 0x09 {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = PostMessageW(parent, WM_EDIT_DONE, WPARAM(if vk == 0x1B { 0 } else { 1 }), LPARAM(0));
                }
                return LRESULT(0);
            }
        }
        WM_KILLFOCUS => {
            // 点击 EDIT 以外区域只取消编辑、不跳转；提交仅由回车/Tab 触发。
            if let Ok(parent) = GetParent(hwnd) {
                let _ = PostMessageW(parent, WM_EDIT_DONE, WPARAM(0), LPARAM(0));
            }
        }
        _ => {}
    }
    let orig = EDIT_STATE.with(|e| e.borrow().as_ref().map(|s| s.orig_proc).unwrap_or(0));
    if orig != 0 {
        let proc: WNDPROC = std::mem::transmute(orig);
        CallWindowProcW(proc, hwnd, msg, wparam, lparam)
    } else { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

struct Platform {
    hwnd: HWND,
    ctx: Context,
    renderer: Renderer,
    app: ExplorerApp,
    scale: f32,
    mouse_pos: Option<Pos2>,
    left_down: bool,
    right_down: bool,
    pending_left_down: bool,
    pending_left_up: bool,
    pending_right_down: bool,
    pending_right_up: bool,
    pending_double: bool,
    next_release_double: bool,
    pending_wheel: f32,
    pending_keys: Vec<Key>,
    pending_chars: Vec<char>,
    last_click: Option<(Instant, Pos2)>,
    timer_on: bool,
}

fn logical_pos(p: Pos2, scale: f32) -> Pos2 { Pos2::new(p.x / scale, p.y / scale) }
fn cursor_client_pos(hwnd: HWND) -> Option<Pos2> {
    unsafe {
        let mut pt = windows::Win32::Foundation::POINT::default();
        if windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt).is_ok() {
            let _ = ScreenToClient(hwnd, &mut pt);
            Some(Pos2::new(pt.x as f32, pt.y as f32))
        } else { None }
    }
}

pub fn viewport_command(hwnd: HWND, cmd: ViewportCommand) {
    unsafe {
        match cmd {
            ViewportCommand::Close => { let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)); }
            ViewportCommand::Minimized(true) => { let _ = ShowWindow(hwnd, SW_MINIMIZE); }
            ViewportCommand::Minimized(false) => { let _ = ShowWindow(hwnd, SW_RESTORE); }
            ViewportCommand::Maximized(true) => { let _ = ShowWindow(hwnd, SW_MAXIMIZE); }
            ViewportCommand::Maximized(false) => { let _ = ShowWindow(hwnd, SW_RESTORE); }
            ViewportCommand::StartDrag => {
                let _ = ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
            }
        }
    }
}

pub fn set_clipboard(text: &str) {
    unsafe {
        use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
        use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
        const CF_UNICODETEXT: u32 = 13;
        let hwnd = PLATFORM.with(|p| p.borrow().as_ref().map(|s| s.hwnd.0 as *mut core::ffi::c_void).unwrap_or(std::ptr::null_mut()));
        if OpenClipboard(hwnd) == 0 { return; }
        let _ = EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !hmem.is_null() {
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(hmem);
                SetClipboardData(CF_UNICODETEXT, hmem as *mut core::ffi::c_void);
            }
        }
        let _ = CloseClipboard();
    }
}

/// 读取剪贴板中的 Unicode 文本。
pub fn get_clipboard() -> Option<String> {
    unsafe {
        use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
        use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
        const CF_UNICODETEXT: u32 = 13;
        let hwnd = PLATFORM.with(|p| p.borrow().as_ref().map(|s| s.hwnd.0 as *mut core::ffi::c_void).unwrap_or(std::ptr::null_mut()));
        if OpenClipboard(hwnd) == 0 { return None; }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let mut text = None;
        if !handle.is_null() {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 { len += 1; }
                text = Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)));
                let _ = GlobalUnlock(handle);
            }
        }
        let _ = CloseClipboard();
        text
    }
}

fn vk_to_key(vk: u32) -> Option<Key> {
    Some(match vk {
        0x25 => Key::ArrowLeft, 0x26 => Key::ArrowUp, 0x27 => Key::ArrowRight, 0x28 => Key::ArrowDown,
        0x0D => Key::Enter, 0x1B => Key::Escape, 0x09 => Key::Tab, 0x08 => Key::Backspace, 0x2E => Key::Delete,
        0x71 => Key::F2, 0x74 => Key::F5,
        0x41 => Key::A, 0x43 => Key::C, 0x46 => Key::F, 0x4C => Key::L, 0x4E => Key::N, 0x54 => Key::T, 0x56 => Key::V, 0x57 => Key::W, 0x58 => Key::X,
        _ => return None,
    })
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // 交给 DefWindowProcW 保存窗口标题/样式（直接返回 1 会让窗口标题为空）。
        WM_NCCREATE => { return DefWindowProcW(hwnd, msg, wparam, lparam); }
        // 使用原生 Win32 标题栏/边框，最大化、贴靠、缩放与标题栏绘制全部交给系统。
        // 仅在系统主题或合成器变化后重新声明深色标题栏，保持标题栏为深色。
        WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
            apply_dwm_frame(hwnd);
        }
        WM_NCHITTEST => {
            // 先让系统判断边框/原生标题栏；客户区内只有标签栏右侧的空白区域
            // 伪装成标题栏（HTCAPTION），这样拖动、双击最大化/还原、拖到屏幕
            // 顶部贴靠最大化、从最大化拖出还原都走 Windows 原生逻辑。
            let def = DefWindowProcW(hwnd, msg, wparam, lparam);
            if def.0 as u32 == HTCLIENT as u32 {
                let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut pt = windows::Win32::Foundation::POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                let (scale, tabs_end) = PLATFORM.with(|cell| {
                    let guard = cell.borrow();
                    match guard.as_ref() {
                        Some(p) => {
                            let count = p.app.tabs.len().min(6) as f32;
                            // 与 ui::draw_titlebar 中的标签与 + 按钮占位保持一致
                            let end = (4.0 + count * 224.0 + 10.0 + 30.0 + 6.0) * p.scale;
                            (p.scale, end)
                        }
                        None => (1.0, 0.0),
                    }
                });
                let bar_h = theme::TAB_BAR_H * scale;
                let x = pt.x as f32;
                let y = pt.y as f32;
                if y >= 0.0 && y < bar_h && (x > tabs_end || x < 4.0 * scale) {
                    return LRESULT(HTCAPTION as isize);
                }
            }
            return def;
        }
        WM_GETMINMAXINFO => {
            let mmi = lparam.0 as *mut MINMAXINFO;
            if !mmi.is_null() {
                let scale = PLATFORM.with(|p| p.borrow().as_ref().map(|s| s.scale).unwrap_or(1.0));
                // 按客户区最小尺寸套上原生边框后的窗口尺寸限制最小拖动大小。
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: (900.0 * scale) as i32,
                    bottom: (520.0 * scale) as i32,
                };
                let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
                let _ = AdjustWindowRectEx(&mut rc, style, false, WINDOW_EX_STYLE(0));
                (*mmi).ptMinTrackSize.x = rc.right - rc.left;
                (*mmi).ptMinTrackSize.y = rc.bottom - rc.top;
                return LRESULT(0);
            }
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            PLATFORM.with(|cell| {
                if let Some(p) = cell.borrow_mut().as_mut() {
                    if w > 0 && h > 0 { p.renderer.resize(w, h); }
                    let _ = InvalidateRect(hwnd, None, false);
                }
            });
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            PLATFORM.with(|cell| {
                let p = cell.borrow_mut().take();
                if let Some(mut p) = p {
                    paint_frame(&mut p);
                    *cell.borrow_mut() = Some(p);
                }
            });
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => {
            // 用窗口类的深色画刷擦除背景，任何未及绘制的区域都不会露出系统白色底。
            unsafe {
                let brush = windows::Win32::Graphics::Gdi::HBRUSH(
                    GetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND) as *mut core::ffi::c_void,
                );
                if !brush.0.is_null() {
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    let _ = FillRect(HDC(wparam.0 as *mut core::ffi::c_void), &rc, brush);
                }
            }
            return LRESULT(1);
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            PLATFORM.with(|cell| {
                if let Some(p) = cell.borrow_mut().as_mut() {
                    p.mouse_pos = Some(logical_pos(Pos2::new(x, y), p.scale));
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            PLATFORM.with(|cell| { if let Some(p) = cell.borrow_mut().as_mut() { p.mouse_pos = None; } });
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // 原生 EDIT 拥有焦点时，点击主窗口其它区域（EDIT 区域外）→ 夺回焦点触发提交。
            if EDIT_STATE.with(|e| e.borrow().as_ref().map(|s| s.shown).unwrap_or(false)) {
                let _ = SetFocus(hwnd);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            PLATFORM.with(|cell| {
                if let Some(p) = cell.borrow_mut().as_mut() {
                    let pos = logical_pos(Pos2::new(x, y), p.scale);
                    p.mouse_pos = Some(pos);
                    p.left_down = true;
                    p.pending_left_down = true;
                    let is_dbl = msg == WM_LBUTTONDBLCLK || p.last_click.map(|(t, last)| t.elapsed() < Duration::from_millis(350) && (last.x - pos.x).abs() < 5.0 && (last.y - pos.y).abs() < 5.0).unwrap_or(false);
                    p.next_release_double = is_dbl;
                    p.last_click = Some((Instant::now(), pos));
                    let _ = SetCapture(hwnd);
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            PLATFORM.with(|cell| {
                if let Some(p) = cell.borrow_mut().as_mut() {
                    p.mouse_pos = Some(logical_pos(Pos2::new(x, y), p.scale));
                    p.left_down = false;
                    p.pending_left_up = true;
                    p.pending_double = p.next_release_double;
                    p.next_release_double = false;
                    let _ = ReleaseCapture();
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_RBUTTONDOWN => {
            PLATFORM.with(|cell| { if let Some(p) = cell.borrow_mut().as_mut() { p.right_down = true; p.pending_right_down = true; } });
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            PLATFORM.with(|cell| { if let Some(p) = cell.borrow_mut().as_mut() { p.right_down = false; p.pending_right_up = true; } });
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
            PLATFORM.with(|cell| { if let Some(p) = cell.borrow_mut().as_mut() { p.pending_wheel += delta; } });
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if let Some(k) = vk_to_key(vk) {
                PLATFORM.with(|cell| { if let Some(p) = cell.borrow_mut().as_mut() { p.pending_keys.push(k); } });
                let _ = InvalidateRect(hwnd, None, false);
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            let code = wparam.0 as u32;
            if let Some(c) = char::from_u32(code) {
                if c >= ' ' {
                    PLATFORM.with(|cell| { if let Some(p) = cell.borrow_mut().as_mut() { p.pending_chars.push(c); } });
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_APP_REPAINT_VALUE => {
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            let icon = egui::cursor_icon();
            let cur = match icon {
                CursorIcon::PointingHand => LoadCursorW(None, IDC_HAND),
                CursorIcon::Text => LoadCursorW(None, IDC_IBEAM),
                _ => LoadCursorW(None, IDC_ARROW),
            };
            if let Ok(c) = cur { SetCursor(c); return LRESULT(1); }
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as u32;
            let scale = dpi as f32 / 96.0;
            let suggested = lparam.0 as *const RECT;
            PLATFORM.with(|cell| {
                if let Some(p) = cell.borrow_mut().as_mut() {
                    p.scale = scale;
                    p.renderer.scale = scale;
                    if !suggested.is_null() {
                        let r = *suggested;
                        let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_COMMAND => {
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if code == EN_CHANGE { edit_sync_text(); }
            return LRESULT(0);
        }
        WM_EDIT_DONE => { edit_finish(wparam.0 != 0); return LRESULT(0); }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
            let _ = SetTextColor(hdc, COLORREF(0x00F2F2F2));
            let _ = SetBkColor(hdc, COLORREF(0x002c2c2c));
            let brush = EDIT_STATE.with(|e| e.borrow().as_ref().map(|s| s.brush).unwrap_or(HBRUSH(std::ptr::null_mut())));
            return LRESULT(brush.0 as isize);
        }
        WM_CLOSE => { let _ = DestroyWindow(hwnd); return LRESULT(0); }
        WM_DESTROY => { PostQuitMessage(0); return LRESULT(0); }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// WM_APP + 1 作为常量表达式在 match 中需要常量模式
const WM_APP_REPAINT_VALUE: u32 = WM_REPAINT;

impl Platform {
    fn take_input(&mut self, maximized: bool) -> egui::InputState {
        let left_pressed = std::mem::take(&mut self.pending_left_down);
        let left_released = std::mem::take(&mut self.pending_left_up);
        let right_pressed = std::mem::take(&mut self.pending_right_down);
        let right_released = std::mem::take(&mut self.pending_right_up);
        let double_click = std::mem::take(&mut self.pending_double);
        let wheel = std::mem::take(&mut self.pending_wheel);
        let keys = std::mem::take(&mut self.pending_keys);
        let chars = std::mem::take(&mut self.pending_chars);
        egui::make_input(self.mouse_pos, left_pressed, left_released, right_pressed, right_released, double_click, wheel, keys, chars, maximized, self.left_down)
    }
}

fn paint_frame(p: &mut Platform) {
    let maximized = unsafe { IsZoomed(p.hwnd).as_bool() };
    let input = p.take_input(maximized);
    let began = egui::begin_frame(&mut p.renderer, &p.ctx, input, theme::CONTENT_BG);
    let mut need_repeat = !began;
    if began {
        p.app.frame(&p.ctx);
        egui::finish_frame(&p.ctx);
        if !egui::end_render(&mut p.renderer, &p.ctx) { need_repeat = true; }
    }
    // 光标
    let icon = egui::cursor_icon();
    unsafe {
        let cur = match icon {
            CursorIcon::PointingHand => LoadCursorW(None, IDC_HAND),
            CursorIcon::Text => LoadCursorW(None, IDC_IBEAM),
            _ => LoadCursorW(None, IDC_ARROW),
        };
        if let Ok(c) = cur { SetCursor(c); }
    }
    // 延迟重绘计时器
    if let Some(ms) = p.ctx.take_repaint_after_ms() {
        unsafe { let _ = SetTimer(p.hwnd, 1, ms.clamp(16, 1000) as u32, None); }
        p.timer_on = true;
    } else if p.timer_on {
        unsafe { let _ = KillTimer(p.hwnd, 1); }
        p.timer_on = false;
    }
    if need_repeat {
        unsafe { let _ = InvalidateRect(p.hwnd, None, false); }
    }
    if let Some((_, path)) = p.ctx.take_cmd() {
        if let Some(path) = path {
            if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
            if capture_window(p.hwnd, &path) {
                eprintln!("[screenshot] saved {} ({}x{})", path.display(), p.renderer.logical_size().x * p.scale, p.renderer.logical_size().y * p.scale);
            } else {
                eprintln!("[screenshot] failed");
            }
        }
        viewport_command(p.hwnd, ViewportCommand::Close);
    }
}

fn capture_window(hwnd: HWND, path: &Path) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
        ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    unsafe {
        let mut rect: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
        if GetClientRect(hwnd.0 as _, &mut rect) == 0 { return false; }
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w <= 0 || h <= 0 { return false; }
        let hdc = GetDC(hwnd.0 as *mut core::ffi::c_void);
        if hdc.is_null() { return false; }
        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old = SelectObject(mem, bmp);
        let ok = PrintWindow(hwnd, windows::Win32::Graphics::Gdi::HDC(mem), PRINT_WINDOW_FLAGS(2)).as_bool();
        if !ok {
            let _ = BitBlt(mem, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
        }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = 0; // BI_RGB
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(hdc, bmp, 0, h as u32, buf.as_mut_ptr() as *mut core::ffi::c_void, &mut bi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(hwnd.0 as *mut core::ffi::c_void, hdc);
        if lines == 0 { return false; }
        for px in buf.chunks_exact_mut(4) { px.swap(0, 2); px[3] = 255; }
        image::save_buffer(path, &buf, w as u32, h as u32, image::ColorType::Rgba8).is_ok()
    }
}

/// 加载嵌入的 logo 图标资源（ID 1）：大图标用于任务栏/Alt+Tab，小图标用于标题栏。
/// 资源缺失时回退到系统默认应用程序图标。
fn load_app_icons(hinstance: HINSTANCE) -> (HICON, HICON) {
    unsafe fn load(hinstance: HINSTANCE, small: bool) -> Option<HICON> {
        let (cx, cy) = if small {
            (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON))
        } else {
            (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON))
        };
        let handle = LoadImageW(hinstance, PCWSTR(1 as _), IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR).ok()?;
        if handle.0.is_null() { None } else { Some(HICON(handle.0)) }
    }
    unsafe {
        let fallback_big = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        let fallback_small = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        (
            load(hinstance, false).unwrap_or(fallback_big),
            load(hinstance, true).unwrap_or(fallback_small),
        )
    }
}

/// 告诉 DWM 窗口使用深色模式并关闭系统边框/圆角：即使 Windows 在切换焦点、
/// 调整尺寸或重建合成时重画非客户区，也会沿用深色而不是冒出白色边框。
fn apply_dwm_frame(hwnd: HWND) {
    unsafe {
        // 原生窗口只保留深色标题栏；边框、圆角、阴影都由系统按原生方式绘制。
        let dark = BOOL::from(true);
        let r1 = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const core::ffi::c_void,
            core::mem::size_of::<BOOL>() as u32,
        );
        // 原生标题栏背景与标签栏同色（#0d0d0d），让标题栏和标签栏连成一个整体。
        let caption = COLORREF(0x000d_0d0d);
        let r2 = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            &caption as *const _ as *const core::ffi::c_void,
            core::mem::size_of::<COLORREF>() as u32,
        );
        let text = COLORREF(0x00f2_f2f2);
        let r3 = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            &text as *const _ as *const core::ffi::c_void,
            core::mem::size_of::<COLORREF>() as u32,
        );
        if std::env::var_os("RFE_DWM_LOG").is_some() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(std::env::temp_dir().join("rfe-dwm.log"))
            {
                let _ = writeln!(f, "apply dark={r1:?} caption={r2:?} text={r3:?}");
            }
        }
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("[RFE PANIC] {info}\n");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("rfe_panic.log") {
            use std::io::Write;
            let _ = f.write_all(msg.as_bytes());
        }
    }));
}

pub fn run(cli: crate::app::CliOptions) -> Result<(), String> {
    install_panic_hook();
    let ctx = Context::new();
    unsafe {
        let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let hinstance: HINSTANCE = hinst.into();
        // 优先使用嵌入的 logo 图标资源（ID 1），缺失时回退系统默认图标。
        let (icon_big, icon_small) = load_app_icons(hinstance);
        let class_name = w!("RustFileExplorerWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0, cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: icon_big,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            // 与内容背景同色的深色画刷：避免系统擦除背景时露出白色。
            hbrBackground: unsafe { CreateSolidBrush(COLORREF(0x0019_1919)) },
            lpszMenuName: PCWSTR::null(),
            lpszClassName: class_name,
            hIconSm: icon_small,
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 { return Err("RegisterClassExW 失败".into()); }
        // 原生可缩放窗口：系统标题栏（深色）、边框、最大化/最小化/关闭按钮。
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        // 先用 96 DPI 估算，创建后再按窗口 DPI 缩放
        let sys_scale = {
            let dc = windows_sys::Win32::Graphics::Gdi::GetDC(std::ptr::null_mut());
            let dpi = windows_sys::Win32::Graphics::Gdi::GetDeviceCaps(dc, 88); // LOGPIXELSX
            windows_sys::Win32::Graphics::Gdi::ReleaseDC(std::ptr::null_mut(), dc);
            if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 }
        };
        // 指定客户区大小，再把原生标题栏与边框计入窗口外框尺寸，保证首屏布局尺寸精确。
        let client_w = (cli.width * sys_scale) as i32;
        let client_h = (cli.height * sys_scale) as i32;
        let mut frame = RECT { left: 0, top: 0, right: client_w, bottom: client_h };
        let _ = AdjustWindowRectEx(&mut frame, style, false, WINDOW_EX_STYLE(0));
        let w = frame.right - frame.left;
        let h = frame.bottom - frame.top;
        let x = ((screen_w - w) / 2).max(0);
        let y = ((screen_h - h) / 2).max(0);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0), class_name, w!("RustFileExplorer"), style,
            x, y, w, h, None, None, hinstance, None,
        ).map_err(|e| format!("CreateWindowExW 失败：{e}"))?;
        apply_dwm_frame(hwnd);
        // 显式设置窗口大/小图标，确保任务栏与 Alt+Tab 使用嵌入的 Logo。
        let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon_big.0 as isize));
        let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(icon_small.0 as isize));
        ctx.attach_window(hwnd);
        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { sys_scale };
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let renderer = Renderer::new(
            hwnd,
            (client.right - client.left).max(1) as u32,
            (client.bottom - client.top).max(1) as u32,
            scale,
        )?;
        let app = ExplorerApp::new(&ctx);
        PLATFORM.with(|cell| {
            *cell.borrow_mut() = Some(Box::new(Platform {
                hwnd, ctx: ctx.clone(), renderer, app, scale,
                mouse_pos: None, left_down: false, right_down: false,
                pending_left_down: false, pending_left_up: false, pending_right_down: false, pending_right_up: false,
                pending_double: false, next_release_double: false, pending_wheel: 0.0,
                pending_keys: Vec::new(), pending_chars: Vec::new(), last_click: None, timer_on: false,
            }));
        });
        // 原生 EDIT 子窗口：地址栏 / 搜索框 / 重命名共用，原生支持 Ctrl+A/C/X/V、输入法与右键菜单。
        let edit_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("Edit"), w!(""),
            WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WINDOW_STYLE(ES_LEFT as u32),
            0, 0, 10, 10, hwnd, None, hinstance, None,
        ).map_err(|e| format!("CreateWindowExW(Edit) 失败：{e}"))?;
        let edit_orig = SetWindowLongPtrW(edit_hwnd, GWLP_WNDPROC, edit_subproc as isize);
        let edit_brush = CreateSolidBrush(COLORREF(0x002c2c2c));
        let edit_font = create_edit_font(13);
        let _ = SendMessageW(edit_hwnd, WM_SETFONT, WPARAM(edit_font.0 as usize), LPARAM(1));
        EDIT_STATE.with(|e| *e.borrow_mut() = Some(NativeEdit {
            hwnd: edit_hwnd, orig_proc: edit_orig, brush: edit_brush,
            active: EditKind::Address, shown: false,
        }));
        let _ = ShowWindow(edit_hwnd, SW_HIDE);
        let _ = ShowWindow(hwnd, SW_SHOW);
        // 首次显示后再次应用，防止 DWM 在首次合成时重置边框属性。
        apply_dwm_frame(hwnd);
        let _ = UpdateWindow(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

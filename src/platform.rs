//! Win32 窗口 + 消息循环（事件驱动，空闲不重绘）与 Direct2D 帧调度。

use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, HINSTANCE, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, EndPaint, FillRect, GetMonitorInfoW, InvalidateRect,
    MonitorFromWindow, ScreenToClient, UpdateWindow, HDC, MONITORINFO, PAINTSTRUCT,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
const WM_MOUSELEAVE: u32 = 0x02A3;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;

use crate::app::ExplorerApp;
use crate::egui::{self, Context, CursorIcon, Key, Pos2, Renderer, ViewportCommand};
use crate::theme;

pub const WM_REPAINT: u32 = WM_APP + 1;

thread_local! {
    static PLATFORM: RefCell<Option<Box<Platform>>> = RefCell::new(None);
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
        // 无边框窗口：拦截所有非客户区激活/绘制消息，禁止系统在激活状态切换、
        // 主题刷新时重画默认标题栏与高亮边框（表现为界面四周偶发白框）。
        WM_NCACTIVATE => { return LRESULT(1); }
        WM_NCPAINT => { return LRESULT(0); }
        0x00AE | 0x00AF => { return LRESULT(0); }
        WM_ACTIVATE | WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
            apply_dwm_frame(hwnd);
        }
        // 无边框窗口：客户区默认覆盖整个窗口。若 wParam=0 时交回 DefWindowProcW，
        // Windows 会按默认厚边框布局缩进客户区，界面上就会周期性冒出一圈白色窗口边框。
        // 最大化时窗口矩形会被系统向外扩出边框厚度，需要把客户区收回到工作区内，
        // 避免标题栏与窗口按钮被屏幕边缘裁掉。
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
                if !params.is_null() && IsZoomed(hwnd).as_bool() {
                    let pad = GetSystemMetrics(SM_CXPADDEDBORDER);
                    let fx = GetSystemMetrics(SM_CXFRAME) + pad;
                    let fy = GetSystemMetrics(SM_CYFRAME) + pad;
                    let r = &mut (*params).rgrc[0];
                    r.left += fx;
                    r.top += fy;
                    r.right -= fx;
                    r.bottom -= fy;
                }
            }
            return LRESULT(0);
        }
        WM_NCHITTEST => {
            let maximized = PLATFORM.with(|p| p.borrow().as_ref().map(|_| IsZoomed(hwnd).as_bool()).unwrap_or(false));
            if !maximized {
                let mut wr = RECT::default();
                let _ = GetWindowRect(hwnd, &mut wr);
                let mut pt = windows::Win32::Foundation::POINT::default();
                let _ = GetCursorPos(&mut pt);
                let scale = PLATFORM.with(|p| p.borrow().as_ref().map(|s| s.scale).unwrap_or(1.0));
                let b = (6.0 * scale).round() as i32;
                let left = pt.x < wr.left + b;
                let right = pt.x >= wr.right - b;
                let top = pt.y < wr.top + b;
                let bottom = pt.y >= wr.bottom - b;
                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCLIENT,
                };
                if hit != HTCLIENT { return LRESULT(hit as isize); }
            }
            return LRESULT(HTCLIENT as isize);
        }
        WM_GETMINMAXINFO => {
            let mmi = lparam.0 as *mut MINMAXINFO;
            if !mmi.is_null() {
                let scale = PLATFORM.with(|p| p.borrow().as_ref().map(|s| s.scale).unwrap_or(1.0));
                (*mmi).ptMinTrackSize.x = (900.0 * scale) as i32;
                (*mmi).ptMinTrackSize.y = (560.0 * scale) as i32;
                // WS_POPUP 窗口默认最大化会铺满整个显示器（盖住任务栏）；
                // 这里按显示器工作区 + 边框厚度设置最大化位置与尺寸，
                // 配合 WM_NCCALCSIZE 的边框内缩，使最大化客户区正好贴合工作区。
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut info: MONITORINFO = std::mem::zeroed();
                info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(monitor, &mut info).as_bool() {
                    let pad = GetSystemMetrics(SM_CXPADDEDBORDER);
                    let fx = GetSystemMetrics(SM_CXFRAME) + pad;
                    let fy = GetSystemMetrics(SM_CYFRAME) + pad;
                    let work = info.rcWork;
                    (*mmi).ptMaxPosition.x = work.left - fx;
                    (*mmi).ptMaxPosition.y = work.top - fy;
                    (*mmi).ptMaxSize.x = (work.right - work.left) + fx * 2;
                    (*mmi).ptMaxSize.y = (work.bottom - work.top) + fy * 2;
                }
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
            let cur = match icon { CursorIcon::PointingHand => LoadCursorW(None, IDC_HAND), _ => LoadCursorW(None, IDC_ARROW) };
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
        egui::make_input(self.mouse_pos, left_pressed, left_released, right_pressed, right_released, double_click, wheel, keys, chars, maximized)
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
        let cur = match icon { CursorIcon::PointingHand => LoadCursorW(None, IDC_HAND), _ => LoadCursorW(None, IDC_ARROW) };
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
        let dark = BOOL::from(true);
        let r1 = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const core::ffi::c_void,
            core::mem::size_of::<BOOL>() as u32,
        );
        let corner = DWMWCP_DONOTROUND;
        let r2 = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const core::ffi::c_void,
            core::mem::size_of_val(&corner) as u32,
        );
        let border = DWMWA_COLOR_NONE;
        let r3 = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const _ as *const core::ffi::c_void,
            core::mem::size_of_val(&border) as u32,
        );
        if std::env::var_os("RFE_DWM_LOG").is_some() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(std::env::temp_dir().join("rfe-dwm.log"))
            {
                let _ = writeln!(f, "apply: dark={r1:?} corner={r2:?} border={r3:?}");
            }
        }
    }
}

pub fn run(cli: crate::app::CliOptions) -> Result<(), String> {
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
        let style = WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        // 先用 96 DPI 估算，创建后再按窗口 DPI 缩放
        let sys_scale = {
            let dc = windows_sys::Win32::Graphics::Gdi::GetDC(std::ptr::null_mut());
            let dpi = windows_sys::Win32::Graphics::Gdi::GetDeviceCaps(dc, 88); // LOGPIXELSX
            windows_sys::Win32::Graphics::Gdi::ReleaseDC(std::ptr::null_mut(), dc);
            if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 }
        };
        let w = (cli.width * sys_scale) as i32;
        let h = (cli.height * sys_scale) as i32;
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
        let renderer = Renderer::new(hwnd, w as u32, h as u32, scale)?;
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

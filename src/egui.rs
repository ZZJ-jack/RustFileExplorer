//! 兼容 egui 常用 API 的薄层 + Direct2D / DirectWrite 渲染后端。
//!
//! 界面代码（src/ui/*.rs）保持原来的立即模式写法，实际绘制全部改由
//! Direct2D（ID2D1HwndRenderTarget）与 DirectWrite 完成。
#![allow(dead_code, unused_imports, unused_variables, clippy::too_many_arguments)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Foundation::Numerics::Matrix3x2;

// ---------------------------------------------------------------------------
// 几何 / 颜色 / 字体
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pos2 { pub x: f32, pub y: f32 }
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 { pub x: f32, pub y: f32 }
pub fn pos2(x: f32, y: f32) -> Pos2 { Pos2 { x, y } }
pub fn vec2(x: f32, y: f32) -> Vec2 { Vec2 { x, y } }
pub fn vec(x: f32, y: f32) -> Vec2 { Vec2 { x, y } }

impl Pos2 {
    pub const ZERO: Pos2 = Pos2 { x: 0.0, y: 0.0 };
    pub fn new(x: f32, y: f32) -> Self { Self { x, y } }
}
impl Vec2 {
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };
    pub fn new(x: f32, y: f32) -> Self { Self { x, y } }
}
impl std::ops::Add<Vec2> for Pos2 { type Output = Pos2; fn add(self, r: Vec2) -> Pos2 { Pos2::new(self.x + r.x, self.y + r.y) } }
impl std::ops::Sub<Vec2> for Pos2 { type Output = Pos2; fn sub(self, r: Vec2) -> Pos2 { Pos2::new(self.x - r.x, self.y - r.y) } }
impl std::ops::Add<Pos2> for Vec2 { type Output = Pos2; fn add(self, r: Pos2) -> Pos2 { Pos2::new(self.x + r.x, self.y + r.y) } }
impl std::ops::Sub<Vec2> for Vec2 { type Output = Vec2; fn sub(self, r: Vec2) -> Vec2 { Vec2::new(self.x - r.x, self.y - r.y) } }
impl std::ops::Add for Vec2 { type Output = Vec2; fn add(self, r: Vec2) -> Vec2 { Vec2::new(self.x + r.x, self.y + r.y) } }
impl std::ops::Mul<f32> for Vec2 { type Output = Vec2; fn mul(self, s: f32) -> Vec2 { Vec2::new(self.x * s, self.y * s) } }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub min: Pos2, pub max: Pos2 }
impl Rect {
    pub fn from_min_size(min: Pos2, size: Vec2) -> Self { Self { min, max: Pos2::new(min.x + size.x, min.y + size.y) } }
    pub fn from_min_max(min: Pos2, max: Pos2) -> Self { Self { min, max } }
    pub fn from_center_size(center: Pos2, size: Vec2) -> Self {
        Self { min: Pos2::new(center.x - size.x * 0.5, center.y - size.y * 0.5), max: Pos2::new(center.x + size.x * 0.5, center.y + size.y * 0.5) }
    }
    pub fn left(&self) -> f32 { self.min.x }
    pub fn right(&self) -> f32 { self.max.x }
    pub fn top(&self) -> f32 { self.min.y }
    pub fn bottom(&self) -> f32 { self.max.y }
    pub fn width(&self) -> f32 { self.max.x - self.min.x }
    pub fn height(&self) -> f32 { self.max.y - self.min.y }
    pub fn size(&self) -> Vec2 { Vec2::new(self.width(), self.height()) }
    pub fn center(&self) -> Pos2 { Pos2::new((self.min.x + self.max.x) * 0.5, (self.min.y + self.max.y) * 0.5) }
    pub fn shrink(&self, d: f32) -> Rect { Rect::from_min_max(Pos2::new(self.min.x + d, self.min.y + d), Pos2::new(self.max.x - d, self.max.y - d)) }
    pub fn shrink2(&self, v: Vec2) -> Rect { Rect::from_min_max(Pos2::new(self.min.x + v.x, self.min.y + v.y), Pos2::new(self.max.x - v.x, self.max.y - v.y)) }
    pub fn expand(&self, d: f32) -> Rect { Rect::from_min_max(Pos2::new(self.min.x - d, self.min.y - d), Pos2::new(self.max.x + d, self.max.y + d)) }
    pub fn translate(&self, v: Vec2) -> Rect { Rect::from_min_max(Pos2::new(self.min.x + v.x, self.min.y + v.y), Pos2::new(self.max.x + v.x, self.max.y + v.y)) }
    pub fn contains(&self, p: Pos2) -> bool { p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y }
    pub fn intersect(&self, o: &Rect) -> Rect {
        Rect::from_min_max(Pos2::new(self.min.x.max(o.min.x), self.min.y.max(o.min.y)), Pos2::new(self.max.x.min(o.max.x), self.max.y.min(o.max.y)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Color32(pub u8, pub u8, pub u8, pub u8);
impl Color32 {
    pub const TRANSPARENT: Color32 = Color32(0, 0, 0, 0);
    pub const WHITE: Color32 = Color32(255, 255, 255, 255);
    pub const BLACK: Color32 = Color32(0, 0, 0, 255);
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self { Self(r, g, b, 255) }
    pub const fn from_rgba_unmultiplied(r: u8, g: u8, b: u8, a: u8) -> Self { Self(r, g, b, a) }
    pub const fn from_rgba_premultiplied(r: u8, g: u8, b: u8, a: u8) -> Self { Self(r, g, b, a) }
    pub const fn r(&self) -> u8 { self.0 }
    pub const fn g(&self) -> u8 { self.1 }
    pub const fn b(&self) -> u8 { self.2 }
    pub const fn a(&self) -> u8 { self.3 }
    pub const fn to_array(&self) -> [u8; 4] { [self.0, self.1, self.2, self.3] }
}

#[derive(Clone, Debug)]
pub struct ColorImage { pub size: [usize; 2], pub pixels: Vec<Color32> }
impl ColorImage {
    pub fn from_rgba_unmultiplied(size: [usize; 2], rgba: &[u8]) -> Self {
        let mut pixels = Vec::with_capacity(size[0] * size[1]);
        for chunk in rgba.chunks_exact(4) {
            pixels.push(Color32(chunk[0], chunk[1], chunk[2], chunk[3]));
        }
        Self { size, pixels }
    }
    pub fn as_raw(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|p| [p.0, p.1, p.2, p.3]).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke { pub width: f32, pub color: Color32 }
impl Stroke { pub fn new(width: f32, color: Color32) -> Self { Self { width, color } } }

#[derive(Clone, Copy, Debug, Default)]
pub struct CornerRadius { pub nw: u32, pub ne: u32, pub sw: u32, pub se: u32 }
impl CornerRadius { pub fn same(r: u32) -> Self { Self { nw: r, ne: r, sw: r, se: r } } }
impl From<u8> for CornerRadius { fn from(v: u8) -> Self { Self::same(v as u32) } }
impl From<f32> for CornerRadius { fn from(v: f32) -> Self { Self::same(v.max(0.0).round() as u32) } }
impl From<i32> for CornerRadius { fn from(v: i32) -> Self { Self::same(v.max(0) as u32) } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeKind { Inside, Middle, Outside }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Align2 { pub x: f32, pub y: f32 }
impl Align2 {
    pub const LEFT_TOP: Align2 = Align2 { x: 0.0, y: 0.0 };
    pub const LEFT_CENTER: Align2 = Align2 { x: 0.0, y: 0.5 };
    pub const RIGHT_TOP: Align2 = Align2 { x: 1.0, y: 0.0 };
    pub const RIGHT_CENTER: Align2 = Align2 { x: 1.0, y: 0.5 };
    pub const CENTER_TOP: Align2 = Align2 { x: 0.5, y: 0.0 };
    pub const CENTER_CENTER: Align2 = Align2 { x: 0.5, y: 0.5 };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontFamily { Proportional, Icon }
#[derive(Clone, Debug, PartialEq)]
pub struct FontId { pub size: f32, pub family: FontFamily }
impl FontId {
    pub fn new(size: f32, family: FontFamily) -> Self { Self { size, family } }
    pub fn proportional(size: f32) -> Self { Self { size, family: FontFamily::Proportional } }
}

pub trait ToF32 { fn to_f32(self) -> f32; }
impl ToF32 for f32 { fn to_f32(self) -> f32 { self } }
impl ToF32 for i32 { fn to_f32(self) -> f32 { self as f32 } }
impl ToF32 for u32 { fn to_f32(self) -> f32 { self as f32 } }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Margin { pub left: f32, pub right: f32, pub top: f32, pub bottom: f32 }
impl Margin {
    pub const ZERO: Margin = Margin { left: 0.0, right: 0.0, top: 0.0, bottom: 0.0 };
    pub fn symmetric(x: impl ToF32, y: impl ToF32) -> Self {
        let (x, y) = (x.to_f32(), y.to_f32());
        Self { left: x, right: x, top: y, bottom: y }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id(pub u64);
impl Id {
    pub fn new(source: impl Hash) -> Self { let mut h = std::collections::hash_map::DefaultHasher::new(); source.hash(&mut h); Self(h.finish()) }
    pub fn with(self, source: impl Hash) -> Self { let mut h = std::collections::hash_map::DefaultHasher::new(); self.0.hash(&mut h); source.hash(&mut h); Self(h.finish()) }
    pub fn value(self) -> u64 { self.0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorIcon { Default, PointingHand, Text }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order { Background, Middle, Foreground }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton { Primary, Secondary }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key { ArrowLeft, ArrowRight, ArrowUp, ArrowDown, Enter, Escape, Tab, Backspace, Delete, F2, F5, A, C, F, L, N, T, V, W, X }

// ---------------------------------------------------------------------------
// 输入 / 纹理
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
pub struct Modifiers { pub alt: bool, pub shift: bool, pub ctrl: bool, pub command: bool }

#[derive(Clone, Debug, Default)]
pub struct PointerState {
    pos: Option<Pos2>,
    pub any_click_flag: bool,
    pub left_down: bool,
}
impl PointerState {
    pub fn interact_pos(&self) -> Option<Pos2> { self.pos }
    pub fn any_click(&self) -> bool { self.any_click_flag }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ViewportInfo { pub maximized: Option<bool> }

#[derive(Clone, Debug, Default)]
pub struct InputState {
    pub pointer: PointerState,
    pub modifiers: Modifiers,
    pub keys: Vec<Key>,
    pub chars: Vec<char>,
    pub wheel: f32,
    pub left_pressed: bool,
    pub left_released: bool,
    pub right_pressed: bool,
    pub right_released: bool,
    pub double_click: bool,
    pub context_menu_key: bool,
    pub viewport_info: ViewportInfo,
}
impl InputState {
    pub fn key_pressed(&self, key: Key) -> bool { self.keys.contains(&key) }
    pub fn viewport(&self) -> ViewportInfo { self.viewport_info }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureId { pub id: u64 }
#[derive(Clone, Copy, Debug, Default)]
pub struct TextureOptions { pub linear: bool }
impl TextureOptions {
    pub const LINEAR: TextureOptions = TextureOptions { linear: true };
    pub const NEAREST: TextureOptions = TextureOptions { linear: false };
}

enum Cmd { Capture(PathBuf) }

struct Shared {
    hwnd: AtomicIsize,
    textures: Mutex<HashMap<u64, ColorImage>>,
    uploads: Mutex<Vec<u64>>,
    removed: Mutex<Vec<u64>>,
    next_tex: AtomicU64,
    repaint_after_ms: AtomicU64,
    cmds: Mutex<Vec<Cmd>>,
}

#[derive(Clone)]
pub struct Context { shared: Arc<Shared> }
impl Context {
    pub fn new() -> Self {
        Self { shared: Arc::new(Shared {
            hwnd: AtomicIsize::new(0),
            textures: Mutex::new(HashMap::new()),
            uploads: Mutex::new(Vec::new()),
            removed: Mutex::new(Vec::new()),
            next_tex: AtomicU64::new(1),
            repaint_after_ms: AtomicU64::new(u64::MAX),
            cmds: Mutex::new(Vec::new()),
        }) }
    }
    pub fn attach_window(&self, hwnd: HWND) { self.shared.hwnd.store(hwnd.0 as isize, Ordering::Relaxed); }
    pub fn hwnd(&self) -> HWND { HWND(self.shared.hwnd.load(Ordering::Relaxed) as *mut core::ffi::c_void) }
    pub fn request_repaint(&self) {
        let h = self.shared.hwnd.load(Ordering::Relaxed);
        if h != 0 {
            unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(HWND(h as *mut core::ffi::c_void), crate::WM_REPAINT, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0)); }
        }
    }
    pub fn request_repaint_after(&self, d: Duration) {
        let ms = d.as_millis() as u64;
        let mut cur = self.shared.repaint_after_ms.load(Ordering::Relaxed);
        while ms < cur {
            match self.shared.repaint_after_ms.compare_exchange(cur, ms, Ordering::Relaxed, Ordering::Relaxed) { Ok(_) => break, Err(n) => cur = n }
        }
    }
    pub fn take_repaint_after_ms(&self) -> Option<u64> {
        let v = self.shared.repaint_after_ms.swap(u64::MAX, Ordering::Relaxed);
        if v == u64::MAX { None } else { Some(v) }
    }
    pub fn load_texture(&self, _name: impl Into<String>, image: ColorImage, _options: TextureOptions) -> TextureHandle {
        let id = self.shared.next_tex.fetch_add(1, Ordering::Relaxed);
        self.shared.textures.lock().unwrap().insert(id, image);
        self.shared.uploads.lock().unwrap().push(id);
        TextureHandle { id: TextureId { id }, guard: Arc::new(TextureGuard { id, shared: Arc::clone(&self.shared) }) }
    }
    pub fn copy_text(&self, text: String) { crate::platform::set_clipboard(&text); }
    pub fn send_viewport_cmd(&self, cmd: ViewportCommand) { crate::platform::viewport_command(self.hwnd(), cmd); }
    pub fn capture_and_close(&self, path: PathBuf) { self.shared.cmds.lock().unwrap().push(Cmd::Capture(path)); }
    pub fn take_cmd(&self) -> Option<(bool, Option<PathBuf>)> {
        let mut g = self.shared.cmds.lock().unwrap();
        if g.is_empty() { return None; }
        let mut capture = None;
        for c in g.drain(..) { match c { Cmd::Capture(p) => capture = Some(p) } }
        Some((capture.is_some(), capture))
    }
    pub fn wants_keyboard_input(&self) -> bool { with_st(|s| s.focus.is_some()) }
    pub fn set_cursor_icon(&self, icon: CursorIcon) { with_st(|s| s.cursor_icon = icon); }
    pub fn input<R>(&self, f: impl FnOnce(&InputState) -> R) -> R { with_st(|s| f(&s.input)) }
    pub fn memory<R>(&self, f: impl FnOnce(&Memory) -> R) -> R { with_st(|s| f(&Memory { focus: s.focus })) }
    pub fn memory_mut<R>(&self, f: impl FnOnce(&mut Memory) -> R) -> R {
        with_st(|s| { let mut m = Memory { focus: s.focus }; let r = f(&mut m); s.focus = m.focus; r })
    }
    pub fn fonts<R>(&self, f: impl FnOnce(&FontsProxy) -> R) -> R { f(&FontsProxy) }
}

pub struct TextureGuard { id: u64, shared: Arc<Shared> }
impl Drop for TextureGuard {
    fn drop(&mut self) {
        self.shared.textures.lock().unwrap().remove(&self.id);
        self.shared.removed.lock().unwrap().push(self.id);
    }
}
#[derive(Clone)]
pub struct TextureHandle { id: TextureId, guard: Arc<TextureGuard> }
impl TextureHandle {
    pub fn id(&self) -> TextureId { self.id }
    pub fn size_vec2(&self) -> Vec2 {
        with_st(|s| { let d = s.rend_opt().and_then(|r| r.tex_size(self.id.id)); d.unwrap_or(Vec2::ZERO) })
    }
}

pub struct Memory { pub focus: Option<u64> }
impl Memory {
    pub fn has_focus(&self, id: Id) -> bool { self.focus == Some(id.0) }
    pub fn request_focus(&mut self, id: Id) { self.focus = Some(id.0); }
}

pub struct FontsProxy;
impl FontsProxy {
    pub fn layout_no_wrap(&self, text: String, font: FontId, _color: Color32) -> Galley {
        let size = with_st(|s| s.rend_opt().map(|r| r.measure_no_wrap(&text, &font)).unwrap_or(Vec2::ZERO));
        Galley { size, text, font, wrap_width: 0.0 }
    }
}

#[derive(Clone)]
pub struct Galley { pub size: Vec2, pub text: String, pub font: FontId, pub wrap_width: f32 }
impl Galley { pub fn size(&self) -> Vec2 { self.size } }

#[derive(Clone, Debug)]
pub enum ViewportCommand { Close, Minimized(bool), Maximized(bool), StartDrag }
pub struct UserData;
pub struct IconData { pub rgba: Vec<u8>, pub width: u32, pub height: u32 }

// ---------------------------------------------------------------------------
// 交互 / 响应
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
pub struct Sense { pub click: bool, pub drag: bool, pub hover_only: bool }
impl Sense {
    pub fn click() -> Self { Self { click: true, drag: false, hover_only: false } }
    pub fn hover() -> Self { Self { click: false, drag: false, hover_only: true } }
    pub fn click_and_drag() -> Self { Self { click: true, drag: true, hover_only: false } }
}

#[derive(Clone, Debug)]
pub struct Response {
    pub rect: Rect,
    pub id: u64,
    hovered: bool,
    clicked: bool,
    double_clicked: bool,
    secondary_clicked: bool,
    changed: bool,
    lost_focus: bool,
    drag_primary_started: bool,
    sense_click: bool,
}
impl Response {
    pub fn hovered(&self) -> bool { self.hovered }
    pub fn clicked(&self) -> bool { self.clicked }
    pub fn double_clicked(&self) -> bool { self.double_clicked }
    pub fn secondary_clicked(&self) -> bool { self.secondary_clicked }
    pub fn changed(&self) -> bool { self.changed }
    pub fn lost_focus(&self) -> bool { self.lost_focus }
    pub fn drag_started_by(&self, _button: PointerButton) -> bool { self.drag_primary_started }
    pub fn on_hover_text(self, text: impl Into<String>) -> Self {
        if self.hovered {
            let txt: String = text.into();
            let id = self.id;
            with_st(|s| { if let Some(p) = s.input.pointer.interact_pos() { s.tooltips.push((id, txt, p)); } });
        }
        self
    }
}

struct ScrollState { offset: f32, max_offset: f32 }

struct State {
    renderer: Option<*mut Renderer>,
    input: InputState,
    regions_prev: Vec<(u64, Rect)>,
    regions_curr: Vec<(u64, Rect)>,
    hot_id: Option<u64>,
    click_id: Option<u64>,
    secondary_id: Option<u64>,
    press_id: Option<u64>,
    double_click: bool,
    wheel_consumed: bool,
    focus: Option<u64>,
    prev_focus: Option<u64>,
    scroll: HashMap<u64, ScrollState>,
    tooltips: Vec<(u64, String, Pos2)>,
    /// 当前等待显示的提示（控件 id 与开始悬停的时刻）：悬停满 TOOLTIP_DELAY 才显示。
    tooltip_key: Option<u64>,
    tooltip_since: Option<std::time::Instant>,
    cursor_icon: CursorIcon,
    screen_rect: Rect,
    cursor_pos: Pos2,
}
impl State {
    fn new() -> Self {
        Self {
            renderer: None, input: InputState::default(), regions_prev: Vec::new(), regions_curr: Vec::new(),
            hot_id: None, click_id: None, secondary_id: None, press_id: None, double_click: false,
            wheel_consumed: false, focus: None, prev_focus: None, scroll: HashMap::new(), tooltips: Vec::new(),
            tooltip_key: None, tooltip_since: None,
            cursor_icon: CursorIcon::Default, screen_rect: Rect::from_min_max(Pos2::ZERO, Pos2::new(1440.0, 860.0)),
            cursor_pos: Pos2::ZERO,
        }
    }
    fn rend(&mut self) -> &mut Renderer { unsafe { &mut *self.renderer.unwrap() } }
    fn rend_opt(&self) -> Option<&mut Renderer> { self.renderer.map(|p| unsafe { &mut *p }) }
}

thread_local! { static ST: RefCell<State> = RefCell::new(State::new()); }

fn with_st<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with(|cell| { let mut g = cell.borrow_mut(); f(&mut g) })
}

fn register(rect: Rect, id: u64, sense: Sense) -> Response {
    with_st(|s| {
        s.regions_curr.push((id, rect));
        let hovered = s.hot_id == Some(id);
        let clicked = sense.click && s.click_id == Some(id);
        let secondary = sense.click && s.secondary_id == Some(id);
        let double = clicked && s.double_click;
        let drag_started = sense.drag && s.press_id == Some(id) && s.input.left_pressed;
        Response { rect, id, hovered, clicked, double_clicked: double, secondary_clicked: secondary, changed: false, lost_focus: false, drag_primary_started: drag_started, sense_click: sense.click }
    })
}

// ---------------------------------------------------------------------------
// Painter / Ui
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Painter { pub clip: Rect, ctx: Context }
impl Painter {
    pub fn ctx(&self) -> &Context { &self.ctx }
    pub fn with_clip_rect(&self, rect: Rect) -> Painter { Painter { clip: self.clip.intersect(&rect), ctx: self.ctx.clone() } }
    pub fn rect_filled(&self, rect: Rect, corner: impl Into<CornerRadius>, color: Color32) {
        let corner = corner.into();
        with_st(|s| if let Some(r) = s.rend_opt() { r.fill_rect(self.clip, rect, corner, color); });
    }
    pub fn rect_stroke(&self, rect: Rect, corner: impl Into<CornerRadius>, stroke: Stroke, _kind: StrokeKind) {
        let corner = corner.into();
        with_st(|s| if let Some(r) = s.rend_opt() { r.stroke_rect(self.clip, rect, corner, stroke); });
    }
    pub fn line_segment(&self, points: [Pos2; 2], stroke: Stroke) {
        with_st(|s| if let Some(r) = s.rend_opt() { r.line(self.clip, points[0], points[1], stroke); });
    }
    pub fn text(&self, pos: Pos2, align: Align2, text: impl AsRef<str>, font: FontId, color: Color32) -> Rect {
        let t = text.as_ref();
        with_st(|s| if let Some(r) = s.rend_opt() { r.text(self.clip, pos, align, t, &font, color, None); });
        let size = with_st(|s| s.rend_opt().map(|r| r.measure_no_wrap(t, &font)).unwrap_or(Vec2::new(font.size, font.size)));
        Rect::from_min_size(Pos2::new(pos.x - size.x * align.x, pos.y - size.y * align.y), size)
    }
    pub fn image(&self, texture: TextureId, rect: Rect, _uv: Rect, color: Color32) {
        with_st(|s| if let Some(r) = s.rend_opt() { r.image(self.clip, texture.id, rect, color); });
    }
    pub fn layout(&self, text: String, font: FontId, _color: Color32, wrap_width: f32) -> Galley {
        let size = with_st(|s| s.rend_opt().map(|r| r.measure_wrapped(&text, &font, wrap_width)).unwrap_or(Vec2::ZERO));
        Galley { size, text, font, wrap_width }
    }
    pub fn galley(&self, pos: Pos2, galley: Galley, color: Color32) {
        with_st(|s| if let Some(r) = s.rend_opt() { r.text(self.clip, pos, Align2::LEFT_TOP, &galley.text, &galley.font, color, Some(galley.wrap_width)); });
    }
}

pub struct Ui {
    pub ctx: Context,
    pub max_rect: Rect,
    pub painter: Painter,
    pub cursor: Pos2,
    id_salt: u64,
    auto_counter: u64,
}
impl Ui {
    fn new(ctx: Context, rect: Rect, clip: Rect) -> Self {
        Self { ctx: ctx.clone(), painter: Painter { clip: clip.intersect(&rect), ctx }, max_rect: rect, cursor: rect.min, id_salt: 0x9e3779b97f4a7c15, auto_counter: 0 }
    }
    pub fn ctx(&self) -> &Context { &self.ctx }
    pub fn painter(&self) -> &Painter { &self.painter }
    pub fn id(&self) -> Id { Id(self.id_salt) }
    pub fn max_rect(&self) -> Rect { self.max_rect }
    pub fn clip_rect(&self) -> Rect { self.painter.clip }
    pub fn available_width(&self) -> f32 { self.max_rect.width().max(0.0) }
    pub fn set_width(&mut self, w: f32) { self.max_rect.max.x = self.max_rect.min.x + w; }
    pub fn set_clip_rect(&mut self, rect: Rect) { self.painter.clip = rect; }
    pub fn input<R>(&self, f: impl FnOnce(&InputState) -> R) -> R { self.ctx.input(f) }
    pub fn interact(&self, rect: Rect, id: Id, sense: Sense) -> Response { register(rect, id.0, sense) }
    pub fn allocate_exact_size(&mut self, size: Vec2, sense: Sense) -> (Rect, Response) {
        let rect = Rect::from_min_size(Pos2::new(self.max_rect.left(), self.cursor.y), size);
        self.cursor.y += size.y;
        let id = self.id().with(("auto", self.auto_counter)).0;
        self.auto_counter += 1;
        let resp = register(rect, id, sense);
        (rect, resp)
    }
    pub fn allocate_space(&mut self, size: Vec2) {
        self.cursor.y += size.y;
    }
    pub fn allocate_new_ui<R>(&mut self, builder: UiBuilder, f: impl FnOnce(&mut Ui) -> R) -> R {
        let max_rect = builder.max_rect.unwrap_or(self.max_rect);
        let mut child = Ui { ctx: self.ctx.clone(), max_rect, painter: Painter { clip: self.painter.clip.intersect(&max_rect), ctx: self.ctx.clone() }, cursor: max_rect.min, id_salt: self.id_salt ^ 0x12345678, auto_counter: 0 };
        f(&mut child)
    }
    pub fn put<W: Widget>(&mut self, rect: Rect, widget: W) -> Response { widget.show(self, Some(rect)) }
    pub fn add<W: Widget>(&mut self, widget: W) -> Response { widget.show(self, None) }
}

pub struct UiBuilder { max_rect: Option<Rect> }
impl UiBuilder {
    pub fn new() -> Self { Self { max_rect: None } }
    pub fn max_rect(mut self, rect: Rect) -> Self { self.max_rect = Some(rect); self }
}

// ---------------------------------------------------------------------------
// 滚动区域
// ---------------------------------------------------------------------------

pub struct ScrollArea { id_salt_hash: u64, forced_offset: Option<f32> }
impl ScrollArea {
    pub fn vertical() -> Self { Self { id_salt_hash: 0, forced_offset: None } }
    pub fn id_salt(self, salt: impl Hash) -> Self {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        salt.hash(&mut h);
        Self { id_salt_hash: h.finish() ^ self.id_salt_hash.rotate_left(7), forced_offset: self.forced_offset }
    }
    pub fn auto_shrink(self, _v: [bool; 2]) -> Self { self }
    pub fn vertical_scroll_offset(mut self, offset: f32) -> Self { self.forced_offset = Some(offset); self }
    fn key(&self, ui: &Ui) -> u64 { self.id_salt_hash ^ ui.id_salt.rotate_left(13) }
    fn begin(&mut self, ui: &mut Ui, total_height: Option<f32>) -> (Ui, f32, f32, u64) {
        let viewport = ui.max_rect;
        let key = self.key(ui);
        let (offset, max_offset_prev, content_hint) = with_st(|s| {
            let st = s.scroll.entry(key).or_insert(ScrollState { offset: 0.0, max_offset: 0.0 });
            if let Some(off) = self.forced_offset.take() { st.offset = off.max(0.0); }
            // 滚轮
            if !s.wheel_consumed && s.input.wheel != 0.0 {
                if let Some(p) = s.input.pointer.interact_pos() {
                    if viewport.contains(p) {
                        st.offset = (st.offset - s.input.wheel * 64.0).clamp(0.0, st.max_offset);
                        s.wheel_consumed = true;
                    }
                }
            }
            (st.offset, st.max_offset, st.max_offset)
        });
        let _ = content_hint;
        let mut child = Ui {
            ctx: ui.ctx.clone(),
            max_rect: Rect::from_min_size(Pos2::new(viewport.left(), viewport.top() - offset), Vec2::new(viewport.width(), total_height.unwrap_or(100000.0))),
            painter: Painter { clip: ui.painter.clip.intersect(&viewport), ctx: ui.ctx.clone() },
            cursor: Pos2::new(viewport.left(), viewport.top() - offset),
            id_salt: ui.id_salt ^ key,
            auto_counter: 0,
        };
        if let Some(th) = total_height {
            child.max_rect.max.y = viewport.top() - offset + th.max(viewport.height());
        }
        (child, offset, max_offset_prev, key)
    }
    fn finish(&self, ui: &Ui, child: &Ui, key: u64, offset: f32) {
        let viewport = ui.max_rect;
        let content_h = (child.cursor.y - (viewport.top() - offset)).max(0.0);
        let max_offset = (content_h - viewport.height()).max(0.0);
        let clamped = offset.clamp(0.0, max_offset);
        with_st(|s| {
            let st = s.scroll.entry(key).or_insert(ScrollState { offset: 0.0, max_offset: 0.0 });
            st.max_offset = max_offset;
            st.offset = clamped;
        });
        if max_offset > 0.0 && viewport.height() > 0.0 {
            let track = Rect::from_min_max(Pos2::new(viewport.right() - 8.0, viewport.top()), Pos2::new(viewport.right() - 2.0, viewport.bottom()));
            let painter = ui.painter();
            painter.rect_filled(track, CornerRadius::same(3), Color32::from_rgba_unmultiplied(255, 255, 255, 14));
            let ratio = (viewport.height() / (viewport.height() + max_offset)).clamp(0.05, 1.0);
            let thumb_h = (viewport.height() * ratio).max(24.0);
            let t = (clamped / max_offset).clamp(0.0, 1.0);
            let thumb = Rect::from_min_size(Pos2::new(track.left() + 1.0, track.top() + (viewport.height() - thumb_h) * t), Vec2::new(track.width() - 2.0, thumb_h));
            painter.rect_filled(thumb, CornerRadius::same(3), Color32::from_rgba_unmultiplied(255, 255, 255, 70));
        }
    }
    pub fn show<R>(mut self, ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> R {
        let (mut child, offset, _mx, key) = self.begin(ui, None);
        let r = f(&mut child);
        self.finish(ui, &child, key, offset);
        r
    }
    pub fn show_rows<R>(mut self, ui: &mut Ui, row_height: f32, total_rows: usize, f: impl FnOnce(&mut Ui, std::ops::Range<usize>) -> R) -> R {
        let total_h = total_rows as f32 * row_height;
        let (mut child, offset, _mx, key) = self.begin(ui, Some(total_h));
        let viewport_h = ui.max_rect.height();
        let first = ((offset / row_height).floor() as usize).min(total_rows);
        let visible = (viewport_h / row_height).ceil() as usize + 1;
        let last = (first + visible).min(total_rows);
        child.cursor.y = ui.max_rect.top() - offset + first as f32 * row_height;
        let r = f(&mut child, first..last);
        self.finish(ui, &child, key, offset);
        r
    }
    pub fn show_viewport<R>(mut self, ui: &mut Ui, f: impl FnOnce(&mut Ui, Rect) -> R) -> R {
        let (mut child, offset, _mx, key) = self.begin(ui, None);
        let viewport = ui.max_rect;
        let content_viewport = Rect::from_min_size(Pos2::new(0.0, offset), Vec2::new(viewport.width(), viewport.height()));
        let r = f(&mut child, content_viewport);
        self.finish(ui, &child, key, offset);
        r
    }
}

// ---------------------------------------------------------------------------
// 文本输入 / 标签 / 面板 / 浮层
// ---------------------------------------------------------------------------

pub struct RichText { text: String, font: Option<FontId>, color: Option<Color32> }
impl RichText {
    pub fn new(text: impl Into<String>) -> Self { Self { text: text.into(), font: None, color: None } }
    pub fn font(mut self, font: FontId) -> Self { self.font = Some(font); self }
    pub fn color(mut self, color: Color32) -> Self { self.color = Some(color); self }
}
impl From<&str> for RichText { fn from(s: &str) -> Self { RichText::new(s) } }
impl From<String> for RichText { fn from(s: String) -> Self { RichText::new(s) } }

pub trait Widget {
    fn show(self, ui: &mut Ui, rect: Option<Rect>) -> Response;
}

pub struct Label { text: String, font: FontId, color: Color32, wrap: bool }
impl Label {
    pub fn new(text: impl Into<RichText>) -> Self {
        let rt: RichText = text.into();
        Self { text: rt.text, font: rt.font.unwrap_or_else(|| FontId::proportional(13.0)), color: rt.color.unwrap_or(Color32::WHITE), wrap: false }
    }
    pub fn wrap(mut self) -> Self { self.wrap = true; self }
}
impl Widget for Label {
    fn show(self, ui: &mut Ui, rect: Option<Rect>) -> Response {
        let avail_w = ui.available_width();
        let h = if self.wrap {
            with_st(|s| s.rend_opt().map(|r| r.measure_wrapped(&self.text, &self.font, avail_w).y).unwrap_or(20.0))
        } else {
            with_st(|s| s.rend_opt().map(|r| r.measure_no_wrap(&self.text, &self.font).y).unwrap_or(20.0))
        };
        let (area, resp) = match rect {
            Some(r) => (r, Response { rect: r, id: 0, hovered: false, clicked: false, double_clicked: false, secondary_clicked: false, changed: false, lost_focus: false, drag_primary_started: false, sense_click: false }),
            None => ui.allocate_exact_size(Vec2::new(avail_w, h), Sense::hover()),
        };
        let pos = Pos2::new(area.left(), area.top());
        with_st(|s| if let Some(r) = s.rend_opt() {
            if self.wrap {
                r.text(ui.painter.clip, pos, Align2::LEFT_TOP, &self.text, &self.font, self.color, Some(avail_w));
            } else {
                r.text(ui.painter.clip, pos, Align2::LEFT_TOP, &self.text, &self.font, self.color, None);
            }
        });
        resp
    }
}

pub struct TextEdit<'a> {
    text: &'a mut String,
    id: Id,
    frame: bool,
    margin: Margin,
    font: FontId,
    text_color: Color32,
    hint: Option<RichText>,
    desired_width: f32,
}
impl<'a> TextEdit<'a> {
    pub fn singleline(text: &'a mut String) -> Self {
        Self { text, id: Id(0), frame: true, margin: Margin::symmetric(4.0, 2.0), font: FontId::proportional(13.0), text_color: Color32::WHITE, hint: None, desired_width: 0.0 }
    }
    pub fn id(mut self, id: Id) -> Self { self.id = id; self }
    pub fn frame(mut self, frame: bool) -> Self { self.frame = frame; self }
    pub fn margin(mut self, margin: Margin) -> Self { self.margin = margin; self }
    pub fn font(mut self, font: FontId) -> Self { self.font = font; self }
    pub fn text_color(mut self, color: Color32) -> Self { self.text_color = color; self }
    pub fn hint_text(mut self, hint: impl Into<RichText>) -> Self { self.hint = Some(hint.into()); self }
    pub fn desired_width(mut self, w: f32) -> Self { self.desired_width = w; self }
    pub fn vertical_align(self, _align: Align) -> Self { self }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align { Center }

impl<'a> Widget for TextEdit<'a> {
    fn show(self, ui: &mut Ui, rect: Option<Rect>) -> Response {
        let area = rect.unwrap_or_else(|| Rect::from_min_size(ui.cursor, Vec2::new(if self.desired_width > 0.0 { self.desired_width } else { ui.available_width() }, 24.0)));
        if rect.is_none() { ui.cursor.y += area.height(); }
        let was_focused = with_st(|s| s.focus == Some(self.id.0) || s.prev_focus == Some(self.id.0));
        let mut resp = register(area, self.id.0, Sense::click());
        if resp.clicked || (resp.hovered && with_st(|s| s.input.left_pressed)) {
            with_st(|s| { s.focus = Some(self.id.0); });
        }
        let focused = with_st(|s| s.focus == Some(self.id.0));
        resp.lost_focus = was_focused && !focused;
        if focused {
            let mut changed = false;
            with_st(|s| {
                let chars = std::mem::take(&mut s.input.chars);
                for c in chars {
                    if !c.is_control() { self.text.push(c); changed = true; }
                }
                if s.input.key_pressed(Key::Backspace) { if self.text.pop().is_some() { changed = true; } }
                if s.input.key_pressed(Key::Enter) { s.focus = None; }
            });
            if focused && with_st(|s| s.focus == Some(self.id.0)) == false { resp.lost_focus = true; }
            resp.changed = changed;
        }
        if self.frame {
            let bg = if focused { Color32::from_rgb(0x2a, 0x2a, 0x2a) } else { Color32::from_rgb(0x2c, 0x2c, 0x2c) };
            ui.painter.rect_filled(area, CornerRadius::same(3), bg);
            ui.painter.rect_stroke(area, CornerRadius::same(3), Stroke::new(1.0, if focused { Color32::from_rgb(0x60, 0xcd, 0xff) } else { Color32::from_rgb(0x3a, 0x3a, 0x3a) }), StrokeKind::Inside);
        }
        let inner = Rect::from_min_max(Pos2::new(area.left() + self.margin.left, area.top()), Pos2::new(area.right() - self.margin.right, area.bottom()));
        let clip = ui.painter.clip.intersect(&area);
        let text_h = with_st(|s| s.rend_opt().map(|r| r.measure_no_wrap("国", &self.font).y).unwrap_or(16.0));
        let y = area.center().y;
        if self.text.is_empty() {
            if let Some(hint) = &self.hint {
                let color = hint.color.unwrap_or(Color32::from_rgb(0x86, 0x86, 0x86));
                with_st(|s| if let Some(r) = s.rend_opt() { r.text_clipped(clip, Pos2::new(inner.left(), y), Align2::LEFT_CENTER, &hint.text, &hint.font.clone().unwrap_or(self.font.clone()), color, None); });
            }
        } else {
            with_st(|s| if let Some(r) = s.rend_opt() { r.text_clipped(clip, Pos2::new(inner.left(), y), Align2::LEFT_CENTER, &self.text, &self.font, self.text_color, None); });
        }
        if focused {
            let w = with_st(|s| s.rend_opt().map(|r| r.measure_no_wrap(&self.text, &self.font).x).unwrap_or(0.0));
            let cx = (inner.left() + w + 1.0).min(area.right() - 2.0);
            let caret = Rect::from_min_max(Pos2::new(cx, y - text_h * 0.55), Pos2::new(cx + 1.0, y + text_h * 0.55));
            ui.painter.rect_filled(caret, CornerRadius::same(0), self.text_color);
        }
        resp
    }
}

pub struct Frame { fill: Option<Color32> }
impl Frame {
    pub const NONE: Frame = Frame { fill: None };
    pub fn fill(mut self, color: Color32) -> Self { self.fill = Some(color); self }
}

pub struct CentralPanel { frame: Frame }
impl CentralPanel {
    pub fn default() -> Self { Self { frame: Frame::NONE } }
    pub fn frame(mut self, frame: Frame) -> Self { self.frame = frame; self }
    pub fn show<R>(self, ctx: &Context, f: impl FnOnce(&mut Ui) -> R) -> R {
        let screen = with_st(|s| s.screen_rect);
        if let Some(c) = self.frame.fill { with_st(|s| if let Some(r) = s.rend_opt() { r.fill_rect(screen, screen, CornerRadius::same(0), c); }); }
        let mut ui = Ui::new(ctx.clone(), screen, screen);
        f(&mut ui)
    }
}

pub struct Area { id: Id, pos: Option<Pos2> }
impl Area {
    pub fn new(id: Id) -> Self { Self { id, pos: None } }
    pub fn order(self, _order: Order) -> Self { self }
    pub fn fixed_pos(mut self, pos: Pos2) -> Self { self.pos = Some(pos); self }
    pub fn show<R>(self, ctx: &Context, f: impl FnOnce(&mut Ui) -> R) -> R {
        let screen = with_st(|s| s.screen_rect);
        let pos = self.pos.unwrap_or(screen.min);
        let rect = Rect::from_min_max(pos, screen.max);
        let mut ui = Ui::new(ctx.clone(), rect, screen);
        ui.id_salt = self.id.0;
        f(&mut ui)
    }
}

// ---------------------------------------------------------------------------
// Direct2D / DirectWrite 渲染器
// ---------------------------------------------------------------------------

pub struct Renderer {
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    target: Option<ID2D1HwndRenderTarget>,
    fill: Option<ID2D1SolidColorBrush>,
    stroke: Option<ID2D1SolidColorBrush>,
    bitmaps: HashMap<u64, ID2D1Bitmap>,
    formats: HashMap<(u8, i32, bool), IDWriteTextFormat>,
    measures: HashMap<(u8, i32, u32, String), Vec2>,
    hwnd: HWND,
    pub scale: f32,
    client_w: u32,
    client_h: u32,
    font_icon: bool,
}

fn color_f(c: Color32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: c.3 as f32 / 255.0 }
}
fn rect_f(r: Rect) -> D2D_RECT_F { D2D_RECT_F { left: r.left(), top: r.top(), right: r.right(), bottom: r.bottom() } }
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().collect() }

impl Renderer {
    pub fn new(hwnd: HWND, client_w: u32, client_h: u32, scale: f32) -> Result<Self, String> {
        let factory: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }.map_err(|e| format!("D2D1CreateFactory: {e}"))?;
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.map_err(|e| format!("DWriteCreateFactory: {e}"))?;
        let mut this = Self {
            factory, dwrite, target: None, fill: None, stroke: None, bitmaps: HashMap::new(), formats: HashMap::new(),
            measures: HashMap::new(), hwnd, scale, client_w, client_h, font_icon: true,
        };
        this.ensure_target()?;
        Ok(this)
    }
    pub fn logical_size(&self) -> Vec2 { Vec2::new(self.client_w as f32 / self.scale, self.client_h as f32 / self.scale) }
    pub fn resize(&mut self, w: u32, h: u32) {
        self.client_w = w.max(1); self.client_h = h.max(1);
        if let Some(t) = &self.target {
            unsafe { let _ = t.Resize(&D2D_SIZE_U { width: w.max(1), height: h.max(1) }); }
        }
    }
    fn ensure_target(&mut self) -> Result<(), String> {
        if self.target.is_some() { return Ok(()); }
        let rt = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0, usage: D2D1_RENDER_TARGET_USAGE_NONE, minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let hw = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: self.hwnd, pixelSize: D2D_SIZE_U { width: self.client_w.max(1), height: self.client_h.max(1) }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
        let target: ID2D1HwndRenderTarget = unsafe { self.factory.CreateHwndRenderTarget(&rt, &hw) }.map_err(|e| format!("CreateHwndRenderTarget: {e}"))?;
        unsafe {
            let _ = target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush_props = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::identity() };
            let white = D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
            let fill = target.CreateSolidColorBrush(&white, Some(&brush_props)).map_err(|e| format!("brush: {e}"))?;
            let stroke = target.CreateSolidColorBrush(&white, Some(&brush_props)).map_err(|e| format!("brush: {e}"))?;
            self.fill = Some(fill); self.stroke = Some(stroke);
        }
        self.target = Some(target);
        Ok(())
    }
    fn drop_target(&mut self) {
        self.target = None; self.fill = None; self.stroke = None; self.bitmaps.clear();
    }
    fn sync_bitmaps(&mut self, shared: &Shared) {
        let removed: Vec<u64> = { let mut g = shared.removed.lock().unwrap(); g.drain(..).collect() };
        for id in removed { self.bitmaps.remove(&id); }
        let uploads: Vec<u64> = { let mut g = shared.uploads.lock().unwrap(); g.drain(..).collect() };
        for id in uploads {
            // 创建 ID2D1Bitmap 后立即丢弃 CPU 端 RGBA 副本，避免私有内存翻倍。
            let image = { shared.textures.lock().unwrap().remove(&id) };
            let Some(image) = image else { continue };
            let Some(target) = &self.target else { continue };
            let w = image.size[0] as u32; let h = image.size[1] as u32;
            if w == 0 || h == 0 { continue; }
            let mut data = Vec::with_capacity((w * h * 4) as usize);
            for p in &image.pixels {
                let pr = (p.0 as u32 * p.3 as u32 / 255) as u8;
                let pg = (p.1 as u32 * p.3 as u32 / 255) as u8;
                let pb = (p.2 as u32 * p.3 as u32 / 255) as u8;
                data.extend_from_slice(&[pb, pg, pr, p.3]);
            }
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0, dpiY: 96.0,
            };
            if let Ok(bitmap) = unsafe { target.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(data.as_ptr() as *const core::ffi::c_void), w * 4, &props) } {
                self.bitmaps.insert(id, bitmap);
            }
        }
    }
    pub fn begin_draw(&mut self, shared: &Shared, clear: Color32) -> bool {
        if self.ensure_target().is_err() { return false; }
        self.sync_bitmaps(shared);
        let Some(target) = &self.target else { return false };
        unsafe { target.BeginDraw(); }
        unsafe {
            let m = Matrix3x2 { M11: self.scale, M12: 0.0, M21: 0.0, M22: self.scale, M31: 0.0, M32: 0.0 };
            target.SetTransform(&m);
            let _ = target.Clear(Some(&color_f(clear)));
        }
        true
    }
    pub fn end_draw(&mut self, shared: &Shared) -> bool {
        let Some(target) = &self.target else { return false };
        match unsafe { target.EndDraw(None, None) } {
            Ok(()) => true,
            Err(e) => {
                if e.code().0 == 0x8899000Cu32 as i32 {
                    // D2DERR_RECREATE_TARGET：丢弃所有设备相关资源，下一帧重建目标。
                    self.drop_target();
                }
                false
            }
        }
    }
    fn tex_size(&self, id: u64) -> Option<Vec2> {
        let b = self.bitmaps.get(&id)?;
        let s = unsafe { b.GetSize() };
        Some(Vec2::new(s.width, s.height))
    }
    fn set_fill(&self, c: Color32) -> bool {
        let (Some(t), Some(b)) = (&self.target, &self.fill) else { return false };
        unsafe { b.SetColor(&color_f(c)); let _ = t; }
        true
    }
    fn set_stroke(&self, c: Color32) -> bool {
        let (Some(t), Some(b)) = (&self.target, &self.stroke) else { return false };
        unsafe { b.SetColor(&color_f(c)); let _ = t; }
        true
    }
    fn push_clip(&self, clip: Rect) {
        if let Some(t) = &self.target {
            unsafe { let _ = t.PushAxisAlignedClip(&rect_f(clip), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); }
        }
    }
    fn pop_clip(&self) {
        if let Some(t) = &self.target { unsafe { let _ = t.PopAxisAlignedClip(); } }
    }
    fn fill_rect(&mut self, clip: Rect, rect: Rect, corner: CornerRadius, color: Color32) {
        if color.3 == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 { return; }
        let Some(t) = &self.target else { return };
        let Some(b) = &self.fill else { return };
        self.push_clip(clip);
        unsafe {
            b.SetColor(&color_f(color));
            let r = if corner.nw > 0 { (corner.nw.max(corner.ne).max(corner.sw).max(corner.se)) as f32 } else { 0.0 };
            if r > 0.0 {
                let rr = D2D1_ROUNDED_RECT { rect: rect_f(rect), radiusX: r, radiusY: r };
                let _ = t.FillRoundedRectangle(&rr, b);
            } else {
                let _ = t.FillRectangle(&rect_f(rect), b);
            }
        }
        self.pop_clip();
    }
    fn stroke_rect(&mut self, clip: Rect, rect: Rect, corner: CornerRadius, stroke: Stroke) {
        if stroke.color.3 == 0 || stroke.width <= 0.0 { return; }
        let Some(t) = &self.target else { return };
        let Some(b) = &self.stroke else { return };
        self.push_clip(clip);
        unsafe {
            b.SetColor(&color_f(stroke.color));
            let r = corner.nw.max(corner.ne).max(corner.sw).max(corner.se) as f32;
            if r > 0.0 {
                let rr = D2D1_ROUNDED_RECT { rect: rect_f(rect), radiusX: r, radiusY: r };
                let _ = t.DrawRoundedRectangle(&rr, b, stroke.width, None::<&ID2D1StrokeStyle>);
            } else {
                let _ = t.DrawRectangle(&rect_f(rect), b, stroke.width, None::<&ID2D1StrokeStyle>);
            }
        }
        self.pop_clip();
    }
    fn line(&mut self, clip: Rect, a: Pos2, b: Pos2, stroke: Stroke) {
        let Some(t) = &self.target else { return };
        let Some(br) = &self.stroke else { return };
        self.push_clip(clip);
        unsafe {
            br.SetColor(&color_f(stroke.color));
            let _ = t.DrawLine(D2D_POINT_2F { x: a.x, y: a.y }, D2D_POINT_2F { x: b.x, y: b.y }, br, stroke.width, None::<&ID2D1StrokeStyle>);
        }
        self.pop_clip();
    }
    fn image(&mut self, clip: Rect, id: u64, dest: Rect, color: Color32) {
        let Some(t) = &self.target else { return };
        let Some(bitmap) = self.bitmaps.get(&id) else { return };
        let size = unsafe { bitmap.GetSize() };
        let src = D2D_RECT_F { left: 0.0, top: 0.0, right: size.width, bottom: size.height };
        self.push_clip(clip);
        unsafe {
            let _ = t.DrawBitmap(bitmap, Some(&rect_f(dest)), color.3 as f32 / 255.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&src));
        }
        self.pop_clip();
    }
    fn get_format(&mut self, font: &FontId, wrap: bool) -> Option<IDWriteTextFormat> {
        let kind = match font.family { FontFamily::Proportional => 0u8, FontFamily::Icon => 1u8 };
        let size_key = (font.size * 100.0).round() as i32;
        let key = (kind, size_key, wrap);
        if let Some(f) = self.formats.get(&key) { return Some(f.clone()); }
        let family: PCWSTR = if kind == 1 {
            if self.font_icon { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") }
        } else {
            w!("Microsoft YaHei UI")
        };
        let fmt = unsafe {
            self.dwrite.CreateTextFormat(family, None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, font.size.max(1.0), w!("zh-CN")).ok()?
        };
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = fmt.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        }
        self.formats.insert(key, fmt.clone());
        Some(fmt)
    }
    fn measure_no_wrap(&mut self, text: &str, font: &FontId) -> Vec2 {
        if text.is_empty() { return Vec2::new(0.0, font.size * 1.3); }
        let kind = match font.family { FontFamily::Proportional => 0u8, FontFamily::Icon => 1u8 };
        let size_key = (font.size * 100.0).round() as i32;
        let key = (kind, size_key, 0u32, text.to_owned());
        if let Some(v) = self.measures.get(&key) { return *v; }
        let Some(fmt) = self.get_format(font, false) else { return Vec2::new(text.chars().count() as f32 * font.size * 0.6, font.size * 1.3) };
        let w = wide(text);
        let v = unsafe {
            match self.dwrite.CreateTextLayout(&w, &fmt, 100000.0, 100000.0) {
                Ok(layout) => {
                    let mut m: DWRITE_TEXT_METRICS = std::mem::zeroed();
                    let _ = layout.GetMetrics(&mut m);
                    Vec2::new(m.widthIncludingTrailingWhitespace.max(m.width), m.height.max(font.size))
                }
                Err(_) => Vec2::new(text.chars().count() as f32 * font.size * 0.6, font.size * 1.3),
            }
        };
        if self.measures.len() > 30000 { self.measures.clear(); }
        self.measures.insert(key, v);
        v
    }
    fn measure_wrapped(&mut self, text: &str, font: &FontId, wrap_width: f32) -> Vec2 {
        if text.is_empty() { return Vec2::new(0.0, 0.0); }
        let kind = match font.family { FontFamily::Proportional => 0u8, FontFamily::Icon => 1u8 };
        let size_key = (font.size * 100.0).round() as i32;
        let wkey = wrap_width.max(1.0).to_bits();
        let key = (kind, size_key, wkey, text.to_owned());
        if let Some(v) = self.measures.get(&key) { return *v; }
        let Some(fmt) = self.get_format(font, true) else { return Vec2::ZERO };
        let w = wide(text);
        let v = unsafe {
            match self.dwrite.CreateTextLayout(&w, &fmt, wrap_width.max(1.0), 100000.0) {
                Ok(layout) => {
                    let mut m: DWRITE_TEXT_METRICS = std::mem::zeroed();
                    let _ = layout.GetMetrics(&mut m);
                    Vec2::new(m.width.min(wrap_width), m.height.max(font.size))
                }
                Err(_) => Vec2::ZERO,
            }
        };
        if self.measures.len() > 30000 { self.measures.clear(); }
        self.measures.insert(key, v);
        v
    }
    fn text(&mut self, clip: Rect, pos: Pos2, align: Align2, text: &str, font: &FontId, color: Color32, wrap_width: Option<f32>) {
        self.text_impl(clip, pos, align, text, font, color, wrap_width, clip);
    }
    fn text_clipped(&mut self, clip: Rect, pos: Pos2, align: Align2, text: &str, font: &FontId, color: Color32, wrap_width: Option<f32>) {
        self.text_impl(clip, pos, align, text, font, color, wrap_width, clip);
    }
    fn text_impl(&mut self, clip: Rect, pos: Pos2, align: Align2, text: &str, font: &FontId, color: Color32, wrap_width: Option<f32>, layout_clip: Rect) {
        if text.is_empty() || color.3 == 0 { return; }
        let wrap = wrap_width;
        let dims = if let Some(w) = wrap { self.measure_wrapped(text, font, w) } else { self.measure_no_wrap(text, font) };
        let top_left = if wrap.is_some() {
            pos
        } else {
            Pos2::new(pos.x - dims.x * align.x, pos.y - dims.y * align.y)
        };
        let Some(fmt) = self.get_format(font, wrap.is_some()) else { return };
        let Some(t) = &self.target else { return };
        let Some(b) = &self.fill else { return };
        let w = wide(text);
        let rect = D2D_RECT_F { left: top_left.x, top: top_left.y, right: top_left.x + dims.x + 2.0, bottom: top_left.y + dims.y + 2.0 };
        self.push_clip(layout_clip);
        unsafe {
            b.SetColor(&color_f(color));
            let _ = t.DrawText(&w, &fmt, &rect, b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        self.pop_clip();
    }
}

// ---------------------------------------------------------------------------
// 帧生命周期（平台层调用）
// ---------------------------------------------------------------------------

pub fn begin_frame(renderer: &mut Renderer, ctx: &Context, input: InputState, clear: Color32) -> bool {
    let screen_size = renderer.logical_size();
    // 同步纹理并开始绘制
    if !renderer.begin_draw(&ctx.shared, clear) { return false; }
    with_st(|s| {
        s.renderer = Some(renderer as *mut Renderer);
        s.input = input;
        s.screen_rect = Rect::from_min_size(Pos2::ZERO, screen_size);
        let pos = s.input.pointer.pos;
        if let Some(p) = pos { s.cursor_pos = p; }
        // 命中测试：基于上一帧区域
        let hit = |regions: &Vec<(u64, Rect)>, p: Option<Pos2>| -> Option<u64> {
            let p = p?;
            regions.iter().rev().find(|(_, r)| r.contains(p)).map(|(id, _)| *id)
        };
        s.hot_id = hit(&s.regions_prev, pos);
        s.click_id = if s.input.left_released { s.hot_id } else { None };
        s.secondary_id = if s.input.right_released { s.hot_id } else { None };
        s.press_id = if s.input.left_pressed { hit(&s.regions_prev, pos) } else { None };
        s.double_click = s.input.double_click;
        s.wheel_consumed = false;
        s.regions_curr.clear();
        s.tooltips.clear();
        s.cursor_icon = CursorIcon::Default;
        // 焦点：点击焦点外 → 失焦
        if s.focus.is_some() {
            let pressed = s.input.left_pressed || s.input.right_pressed;
            if pressed && s.press_id != s.focus && s.input.double_click == false {
                // 点击的是其他区域，取消输入框焦点
                if s.press_id.map(|id| id != s.focus.unwrap()).unwrap_or(true) { s.focus = None; }
            }
        }
        s.prev_focus = s.focus;
    });
    true
}

/// 悬停多久后才显示提示（全部 on_hover_text 提示共用）。
const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

pub fn finish_frame(ctx: &Context) {
    let mut renderer_ptr: Option<*mut Renderer> = None;
    with_st(|s| {
        // 工具提示：同一控件持续悬停满 TOOLTIP_DELAY 才绘制；等待期间安排一次延迟重绘，
        // 这样鼠标不动时也会在到点后自动弹出，而不是等到下次鼠标移动。
        let tooltips = std::mem::take(&mut s.tooltips);
        let show_tooltip = if let Some((id, text, pos)) = tooltips.last().cloned() {
            let now = std::time::Instant::now();
            if s.tooltip_key != Some(id) {
                s.tooltip_key = Some(id);
                s.tooltip_since = Some(now);
            }
            let since = s.tooltip_since.unwrap_or(now);
            let elapsed = now.saturating_duration_since(since);
            if elapsed >= TOOLTIP_DELAY {
                Some((text, pos))
            } else {
                ctx.request_repaint_after(TOOLTIP_DELAY - elapsed);
                None
            }
        } else {
            s.tooltip_key = None;
            s.tooltip_since = None;
            None
        };
        if let Some((text, pos)) = show_tooltip {
            if let Some(ptr) = s.renderer {
                let r = unsafe { &mut *ptr };
                let font = FontId::proportional(12.0);
                let dims = r.measure_no_wrap(&text, &font);
                let box_rect = Rect::from_min_size(Pos2::new(pos.x + 12.0, pos.y + 18.0), Vec2::new(dims.x + 16.0, dims.y + 10.0));
                let screen = s.screen_rect;
                let box_rect = if box_rect.right() > screen.right() - 4.0 { box_rect.translate(Vec2::new(screen.right() - 4.0 - box_rect.right(), 0.0)) } else { box_rect };
                r.fill_rect(screen, box_rect, CornerRadius::same(4), Color32::from_rgb(0x2b, 0x2b, 0x2b));
                r.stroke_rect(screen, box_rect, CornerRadius::same(4), Stroke::new(1.0, Color32::from_rgb(0x3d, 0x3d, 0x3d)));
                r.text(screen, Pos2::new(box_rect.left() + 8.0, box_rect.top() + 5.0), Align2::LEFT_TOP, &text, &font, Color32::from_rgb(0xf2, 0xf2, 0xf2), None);
            }
        }
        renderer_ptr = s.renderer.take();
        // 命中测试使用上一帧的交互区域；帧结束时必须把本帧区域滚动为下一帧的 regions_prev，
        // 否则 hot_id 永远为 None，所有控件都无法响应悬停与点击。
        s.regions_prev = std::mem::take(&mut s.regions_curr);
    });
    let _ = renderer_ptr;
}

pub fn end_render(renderer: &mut Renderer, ctx: &Context) -> bool {
    renderer.end_draw(&ctx.shared)
}

/// 由平台层在每帧开始前收集事件。
pub fn make_input(pos: Option<Pos2>, left_pressed: bool, left_released: bool, right_pressed: bool, right_released: bool, double_click: bool, wheel: f32, keys: Vec<Key>, chars: Vec<char>, maximized: bool, left_down: bool) -> InputState {
    let mut modifiers = Modifiers::default();
    unsafe {
        let down = |vk: i32| -> bool { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) < 0 };
        modifiers.shift = down(0x10);
        modifiers.ctrl = down(0x11);
        modifiers.command = modifiers.ctrl;
        modifiers.alt = down(0x12);
    }
    InputState {
        pointer: PointerState { pos, any_click_flag: left_released || right_released, left_down },
        modifiers, keys, chars, wheel,
        left_pressed, left_released, right_pressed, right_released, double_click,
        context_menu_key: false,
        viewport_info: ViewportInfo { maximized: Some(maximized) },
    }
}

pub fn cursor_icon() -> CursorIcon { with_st(|s| s.cursor_icon) }

//! Windows 11 深色主题的视觉设计令牌、字体与图标字形。
//!
//! 所有颜色与字形集中在一个模块中，便于整体换肤，
//! 并保证每个界面使用同一套配色。

use std::borrow::Cow;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};

// ---------------------------------------------------------------------------
// 配色（取样自 Windows 11 文件资源管理器深色模式）
// ---------------------------------------------------------------------------

pub const WINDOW_BORDER: Color32 = Color32::from_rgb(0x13, 0x13, 0x13);
pub const TAB_BAR_BG: Color32 = Color32::from_rgb(0x0d, 0x0d, 0x0d);
pub const TAB_ACTIVE_BG: Color32 = Color32::from_rgb(0x1c, 0x1c, 0x1c);
pub const TAB_HOVER_BG: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);
pub const NAV_BG: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x1f);
pub const COMMAND_BG: Color32 = Color32::from_rgb(0x19, 0x19, 0x19);
pub const CONTENT_BG: Color32 = Color32::from_rgb(0x19, 0x19, 0x19);
pub const SIDEBAR_BG: Color32 = Color32::from_rgb(0x19, 0x19, 0x19);
pub const PREVIEW_BG: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);
pub const STATUS_BG: Color32 = Color32::from_rgb(0x1c, 0x1c, 0x1c);

pub const BORDER: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x2b);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
pub const DIVIDER: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);

pub const FIELD_BG: Color32 = Color32::from_rgb(0x2c, 0x2c, 0x2c);
pub const FIELD_BG_HOVER: Color32 = Color32::from_rgb(0x32, 0x32, 0x32);
pub const FIELD_BG_FOCUS: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
pub const FIELD_BORDER: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);

pub const HOVER_STRONG: Color32 = Color32::from_rgb(0x2d, 0x2d, 0x2d);
pub const PRESSED: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
pub const SELECTED: Color32 = Color32::from_rgb(0x2d, 0x2d, 0x2d);

pub const TEXT: Color32 = Color32::from_rgb(0xf2, 0xf2, 0xf2);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xa8, 0xa8, 0xa8);
pub const TEXT_TERTIARY: Color32 = Color32::from_rgb(0x86, 0x86, 0x86);
pub const TEXT_DISABLED: Color32 = Color32::from_rgb(0x5e, 0x5e, 0x5e);
pub const TEXT_ON_ACCENT: Color32 = Color32::from_rgb(0x0a, 0x0a, 0x0a);

pub const ACCENT: Color32 = Color32::from_rgb(0x60, 0xcd, 0xff);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x2a, 0x5a, 0x78);
pub const DANGER: Color32 = Color32::from_rgb(0xe8, 0x4a, 0x4a);
pub const CLOSE_HOVER: Color32 = Color32::from_rgb(0xc4, 0x2b, 0x1c);

pub const DRIVE_USED: Color32 = Color32::from_rgb(0x2f, 0x8f, 0xd8);
pub const DRIVE_TRACK: Color32 = Color32::from_rgb(0xbc, 0xbc, 0xbc);
pub const DRIVE_TRACK_DARK: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);

pub const MENU_BG: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x2b);
pub const MENU_BORDER: Color32 = Color32::from_rgb(0x3d, 0x3d, 0x3d);
pub const DIALOG_BG: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);
pub const DIALOG_BORDER: Color32 = Color32::from_rgb(0x3d, 0x3d, 0x3d);
pub const SCRIM: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 110);

// ---------------------------------------------------------------------------
// 布局常量
// ---------------------------------------------------------------------------

pub const TAB_BAR_H: f32 = 34.0;
pub const NAV_BAR_H: f32 = 48.0;
pub const COMMAND_BAR_H: f32 = 48.0;
pub const STATUS_BAR_H: f32 = 25.0;
pub const SIDEBAR_W: f32 = 220.0;
pub const PREVIEW_W: f32 = 300.0;
pub const DETAIL_ROW_H: f32 = 28.0;

// ---------------------------------------------------------------------------
// Fluent 图标字形（Segoe Fluent Icons / SegoeIcons.ttf）
// ---------------------------------------------------------------------------

pub mod glyph {
    pub const BACK: &str = "\u{E72B}";
    pub const FORWARD: &str = "\u{E72A}";
    pub const UP: &str = "\u{E74A}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const SEARCH: &str = "\u{E721}";
    pub const ADD: &str = "\u{E710}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const CHEVRON_RIGHT: &str = "\u{E76C}";
    pub const CHEVRON_UP: &str = "\u{E70E}";
    pub const MORE: &str = "\u{E712}";
    pub const CANCEL: &str = "\u{E711}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const MAXIMIZE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const CUT: &str = "\u{E8C6}";
    pub const COPY: &str = "\u{E8C8}";
    pub const PASTE: &str = "\u{E77F}";
    pub const RENAME: &str = "\u{E8AC}";
    pub const SHARE: &str = "\u{E72D}";
    pub const DELETE: &str = "\u{E74D}";
    pub const SORT: &str = "\u{E8CB}";
    pub const VIEW: &str = "\u{E890}";
    pub const PREVIEW: &str = "\u{E8A1}";
    pub const PIN: &str = "\u{E718}";
    pub const CHECK: &str = "\u{E73E}";
    pub const INFO: &str = "\u{E946}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const ERROR: &str = "\u{E783}";
}

// ---------------------------------------------------------------------------
// 字体
// ---------------------------------------------------------------------------

pub fn icon_family() -> FontFamily {
    static FAMILY: OnceLock<FontFamily> = OnceLock::new();
    FAMILY
        .get_or_init(|| FontFamily::Name(Arc::from("fluent_icons")))
        .clone()
}

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, icon_family())
}

fn read_font(file: &str) -> Option<Vec<u8>> {
    let path = Path::new("C:\\Windows\\Fonts").join(file);
    std::fs::read(path).ok()
}

/// 安装 Segoe UI、微软雅黑 UI 与 Segoe Fluent Icons 字体，并设置扁平化
/// 深色样式；启动时调用一次即可。
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let mut proportional = Vec::new();
    if let Some(bytes) = read_font("segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".into(), Arc::new(FontData::from_owned(bytes)));
        proportional.push("segoe_ui".to_owned());
    }
    if let Some(bytes) = read_font("msyh.ttc") {
        fonts.font_data.insert(
            "msyh".into(),
            Arc::new(FontData {
                font: Cow::Owned(bytes),
                index: 0,
                tweak: Default::default(),
            }),
        );
        proportional.push("msyh".to_owned());
    }
    // 保留 egui 内置字体，作为生僻字形的最后兜底。
    for name in ["Ubuntu-Light", "NotoEmoji-Regular", "emoji-icon-font"] {
        if fonts.font_data.contains_key(name) {
            proportional.push(name.to_owned());
        }
    }
    if !proportional.is_empty() {
        fonts.families.insert(FontFamily::Proportional, proportional);
    }

    if let Some(bytes) = read_font("SegoeIcons.ttf").or_else(|| read_font("segmdl2.ttf")) {
        fonts
            .font_data
            .insert("fluent_icons".into(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .insert(icon_family(), vec!["fluent_icons".to_owned()]);
    }

    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(0.0, 0.0);
    style.spacing.button_padding = egui::vec2(0.0, 0.0);
    style.spacing.interact_size = egui::vec2(0.0, 0.0);
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = false;
    style.text_styles.insert(TextStyle::Body, font(13.0));
    style.text_styles.insert(TextStyle::Button, font(13.0));
    style.text_styles.insert(TextStyle::Small, font(12.0));
    style.text_styles.insert(TextStyle::Heading, font(17.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace));

    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = CONTENT_BG;
    visuals.window_fill = DIALOG_BG;
    visuals.extreme_bg_color = FIELD_BG;
    visuals.faint_bg_color = Color32::TRANSPARENT;
    visuals.code_bg_color = FIELD_BG;
    visuals.selection.bg_fill = ACCENT_DIM;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.noninteractive.bg_fill = CONTENT_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(0.0_f32, Color32::TRANSPARENT);
    visuals.widgets.hovered.bg_fill = HOVER_STRONG;
    visuals.widgets.hovered.weak_bg_fill = HOVER_STRONG;
    visuals.widgets.hovered.bg_stroke = Stroke::new(0.0_f32, Color32::TRANSPARENT);
    visuals.widgets.active.bg_fill = PRESSED;
    visuals.widgets.active.weak_bg_fill = PRESSED;
    visuals.widgets.active.bg_stroke = Stroke::new(0.0_f32, Color32::TRANSPARENT);
    visuals.window_stroke = Stroke::new(1.0_f32, DIALOG_BORDER);
    visuals.window_corner_radius = egui::CornerRadius::same(8);
    visuals.menu_corner_radius = egui::CornerRadius::same(6);
    style.visuals = visuals;

    ctx.set_style(style);
}

/// 生成清晰的 64×64 应用图标（蓝色圆角底 + 白色文件夹），
/// 无需附带二进制资源即可让任务栏图标更自然。
pub fn app_icon() -> egui::IconData {
    const S: usize = 64;
    let mut rgba = vec![0u8; S * S * 4];
    let put = |buf: &mut [u8], x: usize, y: usize, c: [u8; 4]| {
        let i = (y * S + x) * 4;
        buf[i..i + 4].copy_from_slice(&c);
    };
    for y in 0..S {
        for x in 0..S {
            // 圆角方形遮罩
            let r = 14.0f32;
            let cx = (x as f32 + 0.5).clamp(r, S as f32 - r);
            let cy = (y as f32 + 0.5).clamp(r, S as f32 - r);
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            if dx * dx + dy * dy > r * r {
                continue;
            }
            // 竖向蓝色渐变
            let t = y as f32 / S as f32;
            let c = [
                (0x2f as f32 + (0x1c - 0x2f) as f32 * t) as u8,
                (0x8b as f32 + (0x5c - 0x8b) as f32 * t) as u8,
                (0xf0 as f32 + (0xd8 - 0xf0) as f32 * t) as u8,
                255,
            ];
            put(&mut rgba, x, y, c);
        }
    }
    // 文件夹主体
    for y in 22..46 {
        for x in 12..52 {
            let inside_tab = y >= 16 && y < 23 && x >= 12 && x < 30;
            let inside_body = y >= 22 && y <= 46 && x >= 12 && x <= 52;
            let corner_cut = y >= 44 && (x < 15 || x > 49);
            if (inside_tab || inside_body) && !corner_cut {
                let shade = if y < 28 { [0xff, 0xee, 0xd2, 255] } else { [0xff, 0xff, 0xff, 255] };
                put(&mut rgba, x, y, shade);
            }
        }
    }
    egui::IconData {
        rgba,
        width: S as u32,
        height: S as u32,
    }
}

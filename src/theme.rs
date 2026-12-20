//! Windows 11 深色主题的视觉设计令牌、字体与图标字形。
//!
//! 所有颜色与字形集中在一个模块中，便于整体换肤，
//! 并保证每个界面使用同一套配色。

use crate::egui::{Color32, FontFamily, FontId};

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
/// 工具条按钮前景色：冷调蓝白，替代刺眼的纯白图标与文字。
pub const TOOLBAR_FG: Color32 = Color32::from_rgb(0xcf, 0xe3, 0xff);
pub const TOOLBAR_FG_HOVER: Color32 = Color32::from_rgb(0xe6, 0xf2, 0xff);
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
    pub const VIEW: &str = "\u{E8FD}";
    pub const PREVIEW: &str = "\u{E8A1}";
    pub const PIN: &str = "\u{E718}";
    pub const CHECK: &str = "\u{E73E}";
    pub const INFO: &str = "\u{E946}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const ERROR: &str = "\u{E783}";
}

// 字体（由 DirectWrite 渲染，字体族在 egui.rs 后端中按 Proportial / Icon 选择）
// ---------------------------------------------------------------------------

pub fn font(size: f32) -> FontId { FontId::proportional(size) }

pub fn icon_font(size: f32) -> FontId { FontId::new(size, FontFamily::Icon) }

/// 保留入口：字体由 Direct2D/DirectWrite 后端统一管理，无需额外安装。
pub fn install(_ctx: &crate::egui::Context) {}

//! 界面绘制入口与窗口外框（标题栏、导航栏、命令栏、状态栏）。
//!
//! 所有界面都基于 egui 的立即模式自绘：布局坐标完全可控，视觉上贴近
//! Windows 11 文件资源管理器深色主题；业务逻辑全部通过 `ExplorerApp` 方法调用。

mod content;
mod overlays;
mod preview;
mod sidebar;

use std::cell::RefCell;

use crate::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Painter, Pos2, Rect, Response,
    Sense, Stroke, StrokeKind, TextureHandle, TextureId, Ui, Vec2,
};

use crate::app::{ExplorerApp, MenuKind};
use crate::model::{IconKey, KnownIcon, Location, ViewMode};
use crate::theme::{self, glyph};

// ---------------------------------------------------------------------------
// 通用绘制辅助
// ---------------------------------------------------------------------------

/// 将文本裁剪到指定宽度，超出部分用省略号代替。
pub(crate) fn ellipsize(painter: &Painter, text: &str, font: FontId, max_width: f32) -> String {
    if max_width <= 4.0 {
        return String::new();
    }
    let width = |s: &str| -> f32 {
        painter
            .ctx()
            .fonts(|f| f.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE).size().x)
    };
    if width(text) <= max_width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if width(&candidate) <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('…');
    out
}

/// 绘制 Fluent 图标字体的单个字形。
pub(crate) fn paint_glyph(
    painter: &Painter,
    center: Pos2,
    glyph: &str,
    size: f32,
    color: Color32,
) -> Rect {
    painter.text(center, Align2::CENTER_CENTER, glyph, theme::icon_font(size), color)
}

/// 绘制 Shell 图标（异步缓存）；未就绪时画一个占位方块。
pub(crate) fn paint_shell_icon(
    app: &mut ExplorerApp,
    painter: &Painter,
    key: &IconKey,
    rect: Rect,
) {
    if let Some(texture) = app.icons.texture(key) {
        painter.image(
            texture,
            rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let radius = (rect.width() * 0.16).clamp(2.0, 6.0);
        painter.rect_filled(rect.shrink(rect.width() * 0.14), radius, Color32::from_rgb(0x38, 0x38, 0x38));
    }
}

/// 在指定矩形上注册点击区域并设置手型光标。
fn hit(ui: &Ui, rect: Rect, id: impl std::hash::Hash, sense: Sense) -> Response {
    let response = ui.interact(rect, ui.id().with(id), sense);
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

/// 把屏幕坐标限制在窗口内。
fn clamp_pos(pos: Pos2, size: Vec2, screen: Rect) -> Pos2 {
    let x = pos.x.clamp(screen.left() + 4.0, (screen.right() - size.x - 4.0).max(screen.left() + 4.0));
    let y = pos.y.clamp(screen.top() + 4.0, (screen.bottom() - size.y - 4.0).max(screen.top() + 4.0));
    Pos2::new(x, y)
}

// ---------------------------------------------------------------------------
// 顶层绘制
// ---------------------------------------------------------------------------

pub(crate) fn draw(app: &mut ExplorerApp, ctx: &egui::Context) {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(theme::CONTENT_BG))
        .show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter().clone();

            let title_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), theme::TAB_BAR_H));
            let nav_rect = Rect::from_min_size(
                Pos2::new(rect.left(), title_rect.bottom()),
                Vec2::new(rect.width(), theme::NAV_BAR_H),
            );
            let cmd_rect = Rect::from_min_size(
                Pos2::new(rect.left(), nav_rect.bottom()),
                Vec2::new(rect.width(), theme::COMMAND_BAR_H),
            );
            let status_rect = Rect::from_min_size(
                Pos2::new(rect.left(), rect.bottom() - theme::STATUS_BAR_H),
                Vec2::new(rect.width(), theme::STATUS_BAR_H),
            );

            let body_top = cmd_rect.bottom();
            let body_bottom = status_rect.top();
            let sidebar_w = theme::SIDEBAR_W.min(rect.width() * 0.28);
            let preview_w = if app.show_preview {
                theme::PREVIEW_W.min(rect.width() * 0.30).max(220.0)
            } else {
                0.0
            };
            let sidebar_rect = Rect::from_min_max(
                Pos2::new(rect.left(), body_top),
                Pos2::new(rect.left() + sidebar_w, body_bottom),
            );
            let preview_rect = Rect::from_min_max(
                Pos2::new(rect.right() - preview_w, body_top),
                Pos2::new(rect.right(), body_bottom),
            );
            let content_rect = Rect::from_min_max(
                Pos2::new(sidebar_rect.right(), body_top),
                Pos2::new(preview_rect.left(), body_bottom),
            );

            // 背景分区
            painter.rect_filled(title_rect, 0, theme::TAB_BAR_BG);
            painter.rect_filled(nav_rect, 0, theme::NAV_BG);
            painter.rect_filled(cmd_rect, 0, theme::COMMAND_BG);
            painter.rect_filled(sidebar_rect, 0, theme::SIDEBAR_BG);
            painter.rect_filled(content_rect, 0, theme::CONTENT_BG);
            painter.rect_filled(status_rect, 0, theme::STATUS_BG);
            if app.show_preview {
                painter.rect_filled(preview_rect, 0, theme::PREVIEW_BG);
            }

            // 顶栏与底栏
            draw_titlebar(app, ui, title_rect, ctx);
            draw_navbar(app, ui, nav_rect, ctx);
            draw_commandbar(app, ui, cmd_rect, ctx);
            draw_statusbar(app, ui, status_rect, ctx);

            // 主体三栏
            sidebar::draw_sidebar(app, ui, sidebar_rect);
            content::draw_content(app, ui, content_rect, ctx);
            if app.show_preview {
                preview::draw_preview(app, ui, preview_rect, ctx);
            }

            // 分隔线
            painter.line_segment(
                [Pos2::new(nav_rect.left(), nav_rect.bottom() - 0.5), Pos2::new(nav_rect.right(), nav_rect.bottom() - 0.5)],
                Stroke::new(1.0_f32, theme::BORDER_STRONG),
            );
            painter.line_segment(
                [Pos2::new(cmd_rect.left(), cmd_rect.bottom() - 0.5), Pos2::new(cmd_rect.right(), cmd_rect.bottom() - 0.5)],
                Stroke::new(1.0_f32, theme::BORDER_STRONG),
            );
            painter.line_segment(
                [Pos2::new(sidebar_rect.right() - 0.5, body_top), Pos2::new(sidebar_rect.right() - 0.5, body_bottom)],
                Stroke::new(1.0_f32, theme::BORDER),
            );
            if app.show_preview {
                painter.line_segment(
                    [Pos2::new(preview_rect.left() + 0.5, body_top), Pos2::new(preview_rect.left() + 0.5, body_bottom)],
                    Stroke::new(1.0_f32, theme::BORDER),
                );
            }
            painter.line_segment(
                [Pos2::new(status_rect.left(), status_rect.top() + 0.5), Pos2::new(status_rect.right(), status_rect.top() + 0.5)],
                Stroke::new(1.0_f32, theme::BORDER),
            );

            // 浮层（菜单、对话框、提示）永远最后绘制
            overlays::draw(app, ctx, rect);

            // 窗口外边框
            painter.rect_stroke(
                rect.shrink(0.5),
                CornerRadius::same(0),
                Stroke::new(1.0_f32, theme::WINDOW_BORDER),
                StrokeKind::Inside,
            );
        });
}

// ---------------------------------------------------------------------------
// 标题栏 / 标签栏
// ---------------------------------------------------------------------------

fn draw_titlebar(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, ctx: &egui::Context) {
    let painter = ui.painter().clone();


    // 标签页
    const TAB_W: f32 = 224.0;
    let mut tab_actions: Vec<TabAction> = Vec::new();
    let count = app.tabs.len();
    for i in 0..count {
        let x = rect.left() + 4.0 + i as f32 * TAB_W;
        if x + TAB_W > rect.right() - 8.0 {
            break;
        }
        let tab_rect = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(TAB_W, rect.height()));
        let active = i == app.active;
        let tab_id = app.tabs[i].id;
        let title = app.tab_title(&app.tabs[i]);
        let icon_key = match &app.tabs[i].location {
            Location::ThisPC => IconKey::Known(KnownIcon::ThisPc),
            Location::Network => IconKey::Known(KnownIcon::Network),
            Location::Home => IconKey::Path(app.paths.profile.clone()),
            Location::Gallery => IconKey::Path(app.paths.pictures.clone()),
            Location::Folder(_) => IconKey::FileType { ext: String::new(), is_dir: true },
        };
        let close_rect = Rect::from_center_size(
            Pos2::new(tab_rect.right() - 22.0, tab_rect.center().y),
            Vec2::new(26.0, 26.0),
        );
        let tab_resp = ui.interact(
            Rect::from_min_max(tab_rect.min, Pos2::new(close_rect.left() - 2.0, tab_rect.bottom())),
            ui.id().with(("tab", tab_id)),
            Sense::click(),
        );
        let close_resp = ui.interact(close_rect, ui.id().with(("tab-close", tab_id)), Sense::click());

        if active {
            painter.rect_filled(
                tab_rect,
                CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 },
                theme::TAB_ACTIVE_BG,
            );
        } else if tab_resp.hovered() {
            painter.rect_filled(
                tab_rect.shrink2(Vec2::new(2.0, 3.0)),
                CornerRadius::same(6),
                theme::TAB_HOVER_BG,
            );
        }

        let icon_rect = Rect::from_center_size(
            Pos2::new(tab_rect.left() + 22.0, tab_rect.center().y),
            Vec2::new(16.0, 16.0),
        );
        paint_shell_icon(app, &painter, &icon_key, icon_rect);
        let text_color = if active { theme::TEXT } else { theme::TEXT_SECONDARY };
        let max_text_w = close_rect.left() - (icon_rect.right() + 8.0) - 4.0;
        let label = ellipsize(&painter, &title, theme::font(12.0), max_text_w);
        painter.text(
            Pos2::new(icon_rect.right() + 8.0, tab_rect.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::font(12.0),
            text_color,
        );

        if close_resp.hovered() {
            painter.rect_filled(close_rect, CornerRadius::same(4), Color32::from_rgba_unmultiplied(255, 255, 255, 22));
        }
        paint_glyph(
            &painter,
            close_rect.center(),
            glyph::CANCEL,
            12.5,
            Color32::WHITE,
        );

        if close_resp.clicked() {
            tab_actions.push(TabAction::Close(i));
        } else if tab_resp.clicked() {
            tab_actions.push(TabAction::Activate(i));
        }
    }

    // 新建标签页按钮
    let plus_x = rect.left() + 4.0 + count.min(6) as f32 * TAB_W + 10.0;
    let plus_rect = Rect::from_center_size(Pos2::new(plus_x + 14.0, rect.center().y), Vec2::new(30.0, 28.0));
    if plus_x + 34.0 < rect.right() - 8.0 {
        let resp = hit(ui, plus_rect, "new-tab", Sense::click()).on_hover_text("新建标签页 (Ctrl+T)");
        if resp.hovered() {
            painter.rect_filled(plus_rect, CornerRadius::same(4), Color32::from_rgba_unmultiplied(255, 255, 255, 16));
        }
        paint_glyph(&painter, plus_rect.center(), glyph::ADD, 14.0, theme::TEXT);
        if resp.clicked() {
            tab_actions.push(TabAction::NewTab);
        }
    }

    for action in tab_actions {
        match action {
            TabAction::Activate(i) => {
                if app.active != i {
                    app.active = i;
                    app.renaming = None;
                    app.menu = None;
                    app.reset_preview();
                    app.ensure_view(i);
                }
            }
            TabAction::Close(i) => app.close_tab(i, ctx),
            TabAction::NewTab => app.new_tab(Location::ThisPC),
        }
    }
}

enum TabAction {
    Activate(usize),
    Close(usize),
    NewTab,
}

// ---------------------------------------------------------------------------
// 导航栏：后退 / 前进 / 向上 / 刷新 / 地址栏 / 搜索框
// ---------------------------------------------------------------------------

fn draw_navbar(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, ctx: &egui::Context) {
    let painter = ui.painter().clone();
    let tab = app.active_tab();
    let can_back = tab.can_go_back();
    let can_forward = tab.can_go_forward();
    let can_up = !matches!(tab.location, Location::ThisPC);
    let y = rect.center().y;

    let nav_buttons = [
        (glyph::BACK, "后退 (Alt+←)", can_back, 0u8),
        (glyph::FORWARD, "前进 (Alt+→)", can_forward, 1u8),
        (glyph::UP, "上移到上一级 (Alt+↑)", can_up, 2u8),
        (glyph::REFRESH, "刷新 (F5)", true, 3u8),
    ];
    for (index, (glyph_str, tip, enabled, kind)) in nav_buttons.iter().enumerate() {
        let center = Pos2::new(rect.left() + 26.0 + index as f32 * 40.0, y);
        let btn_rect = Rect::from_center_size(center, Vec2::new(28.0, 28.0));
        let resp = hit(ui, btn_rect, ("nav-btn", *kind), Sense::click()).on_hover_text(*tip);
        if resp.hovered() && *enabled {
            painter.rect_filled(btn_rect, CornerRadius::same(4), Color32::from_rgba_unmultiplied(255, 255, 255, 18));
        }
        let color = if *enabled { theme::TEXT } else { theme::TEXT_DISABLED };
        paint_glyph(&painter, center, glyph_str, 13.5, color);
        if resp.clicked() && *enabled {
            match kind {
                0 => app.go_back(),
                1 => app.go_forward(),
                2 => app.go_up(),
                _ => app.refresh(),
            }
        }
    }

    // 地址栏与搜索框尺寸
    let search_w = 300.0f32.min(rect.width() * 0.24).max(200.0);
    let search_rect = Rect::from_min_size(
        Pos2::new(rect.right() - search_w - 12.0, y - 16.0),
        Vec2::new(search_w, 32.0),
    );
    let addr_left = rect.left() + 172.0;
    let addr_right = (search_rect.left() - 8.0).max(addr_left + 120.0);
    let addr_rect = Rect::from_min_size(
        Pos2::new(addr_left, y - 16.0),
        Vec2::new(addr_right - addr_left, 32.0),
    );
    painter.rect_filled(addr_rect, CornerRadius::same(4), theme::FIELD_BG);

    // 地址栏编辑模式：点击地址栏空白处进入，可直接输入 / 复制 / 粘贴路径。
    let editing = app.addr_edit.is_some();
    if editing {
        painter.rect_stroke(addr_rect, CornerRadius::same(4), Stroke::new(1.0_f32, theme::ACCENT), StrokeKind::Inside);
        // 原生单行 EDIT 文本视觉偏上：高度收窄到 20px 并在地址栏内垂直居中，再下移 1px 补偿基线。
        let edit_h = 20.0;
        let cy = addr_rect.center().y + 1.0;
        let edit_rect = Rect::from_min_max(
            Pos2::new(addr_rect.left() + 34.0, cy - edit_h / 2.0),
            Pos2::new(addr_rect.right() - 6.0, cy + edit_h / 2.0),
        );
        let text = app.addr_edit.as_ref().map(|s| s.text.clone()).unwrap_or_default();
        crate::platform::edit_begin(crate::platform::EditKind::Address, edit_rect, &text, crate::platform::ui_scale());
        // 搜索框仍需绘制
        draw_search_box(app, ui, rect, ctx, search_rect, y);
        return;
    }

    // 地址栏：位置图标 + 面包屑
    let addr_clip = painter.with_clip_rect(addr_rect.shrink2(Vec2::new(2.0, 0.0)));
    let location = app.tabs[app.active].location.clone();
    let loc_icon_key = match &location {
        Location::ThisPC => IconKey::Known(KnownIcon::ThisPc),
        Location::Network => IconKey::Known(KnownIcon::Network),
        Location::Home => IconKey::Path(app.paths.profile.clone()),
        Location::Gallery => IconKey::Path(app.paths.pictures.clone()),
        Location::Folder(_) => IconKey::FileType { ext: String::new(), is_dir: true },
    };
    let loc_icon_rect = Rect::from_center_size(Pos2::new(addr_rect.left() + 18.0, y), Vec2::new(16.0, 16.0));
    paint_shell_icon(app, &addr_clip, &loc_icon_key, loc_icon_rect);

    let segments = app.breadcrumbs(&location);
    let sep_w = 20.0;
    let font = theme::font(13.0);
    let seg_width = |label: &str| -> f32 {
        ctx.fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE).size().x) + 14.0
    };
    let available = (addr_rect.right() - 10.0) - (addr_rect.left() + 36.0);
    let mut display: Vec<(String, Option<Location>, bool)> = Vec::new(); // (文本, 可点击位置, 是否省略号)
    let total: f32 = segments.iter().map(|(l, _)| seg_width(l) + sep_w).sum::<f32>() + 4.0;
    if total <= available || segments.len() <= 2 {
        for (label, loc) in &segments {
            display.push((label.clone(), Some(loc.clone()), false));
        }
    } else {
        let first = &segments[0];
        let last = segments.last().unwrap();
        let middle_w: f32 = segments[1..segments.len() - 1]
            .iter()
            .map(|(l, _)| seg_width(l) + sep_w)
            .sum();
        let last_w = seg_width(&last.0) + sep_w;
        if seg_width(&first.0) + sep_w + last_w <= available {
            display.push((first.0.clone(), Some(first.1.clone()), false));
            if seg_width(&first.0) + sep_w + 30.0 + last_w <= available {
                display.push(("…".to_owned(), None, true));
                display.push((last.0.clone(), Some(last.1.clone()), false));
            } else {
                display.push((last.0.clone(), Some(last.1.clone()), false));
            }
        } else {
            display.push((last.0.clone(), Some(last.1.clone()), false));
        }
        let _ = middle_w;
    }

    let mut cursor_x = addr_rect.left() + 34.0;
    let mut pending_nav: Option<Location> = None;
    for (idx, (label, loc, is_ellipsis)) in display.iter().enumerate() {
        // 分隔箭头
        paint_glyph(
            &addr_clip,
            Pos2::new(cursor_x + sep_w * 0.5, y),
            glyph::CHEVRON_RIGHT,
            8.0,
            theme::TEXT_SECONDARY,
        );
        cursor_x += sep_w;
        let w = seg_width(label);
        let seg_rect = Rect::from_min_size(Pos2::new(cursor_x - 5.0, y - 13.0), Vec2::new(w, 26.0));
        let clickable = loc.is_some();
        let resp = ui.interact(seg_rect, ui.id().with(("crumb", idx, label)), Sense::click());
        if resp.hovered() && clickable {
            addr_clip.rect_filled(seg_rect, CornerRadius::same(3), Color32::from_rgba_unmultiplied(255, 255, 255, 16));
        }
        addr_clip.text(
            Pos2::new(cursor_x + 2.0, y),
            Align2::LEFT_CENTER,
            label,
            font.clone(),
            if *is_ellipsis { theme::TEXT_SECONDARY } else { theme::TEXT },
        );
        cursor_x += w;
        if resp.clicked() {
            if let Some(target) = loc {
                pending_nav = Some(target.clone());
            }
        }
    }
    // 点击地址栏空白区域 → 进入编辑模式（可直接复制 / 粘贴路径）
    let blank_rect = Rect::from_min_max(
        Pos2::new(cursor_x.max(addr_rect.left() + 34.0), addr_rect.top()),
        Pos2::new(addr_rect.right(), addr_rect.bottom()),
    );
    if blank_rect.width() > 4.0 {
        let resp = ui.interact(blank_rect, ui.id().with("addr-blank"), Sense::click());
        if resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::Text);
        }
        if resp.clicked() && pending_nav.is_none() {
            app.begin_address_edit();
        }
    }

    // 末尾箭头（与资源管理器一致）
    if cursor_x + 12.0 < addr_rect.right() {
        paint_glyph(
            &addr_clip,
            Pos2::new(cursor_x + 8.0, y),
            glyph::CHEVRON_RIGHT,
            8.0,
            theme::TEXT_SECONDARY,
        );
    }
    if let Some(target) = pending_nav {
        app.navigate(target);
    }

    draw_search_box(app, ui, rect, ctx, search_rect, y);
}

fn draw_search_box(
    app: &mut ExplorerApp,
    ui: &mut Ui,
    _rect: Rect,
    ctx: &egui::Context,
    search_rect: Rect,
    y: f32,
) {
    let painter = ui.painter().clone();
    // 搜索框
    let ready = app.everything.is_ready();
    let search_resp = ui.interact(search_rect, ui.id().with("search-box"), Sense::click());
    let text_nonempty = !app.tabs[app.active].search.is_empty();
    let has_focus = app.search_input_active;

    if !ready {
        if search_resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        let status_label = app.everything_status().label();
        let tip = format!("搜索由 Everything 提供支持。\n当前状态：{status_label}\n请先安装并运行 Everything。");
        let clicked = search_resp.clicked();
        let _ = search_resp.on_hover_text(tip);
        painter.rect_filled(search_rect, CornerRadius::same(4), theme::FIELD_BG);
        paint_glyph(
            &painter,
            Pos2::new(search_rect.left() + 16.0, y),
            glyph::SEARCH,
            13.0,
            theme::TEXT_TERTIARY,
        );
        painter.text(
            Pos2::new(search_rect.left() + 32.0, y),
            Align2::LEFT_CENTER,
            "搜索需要 Everything（未运行）",
            theme::font(12.5),
            theme::TEXT_TERTIARY,
        );
        if clicked {
            app.toast_error("搜索依赖 Everything，请先安装并运行 Everything。".to_owned());
        }
        return;
    }

    let border_color = if has_focus { theme::ACCENT } else { theme::FIELD_BORDER };
    painter.rect_filled(search_rect, CornerRadius::same(4), if has_focus { theme::FIELD_BG_FOCUS } else { theme::FIELD_BG });
    painter.rect_stroke(
        search_rect,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, border_color),
        StrokeKind::Inside,
    );
    paint_glyph(
        &painter,
        Pos2::new(search_rect.left() + 16.0, y),
        glyph::SEARCH,
        13.0,
        if has_focus { theme::TEXT } else { theme::TEXT_SECONDARY },
    );

    if app.search_focus_request {
        app.search_focus_request = false;
        app.search_input_active = true;
    }

    let input_rect = Rect::from_min_max(
        Pos2::new(search_rect.left() + 30.0, search_rect.top() + 4.0),
        Pos2::new(search_rect.right() - 28.0, search_rect.bottom() - 4.0),
    );
    let hint = app.search_placeholder(app.active_tab());
    // 点击搜索框进入输入态；原生 EDIT 接管键盘，原生支持 Ctrl+A/C/X/V、输入法、右键菜单。
    if search_resp.clicked() {
        app.search_input_active = true;
    }
    if app.search_input_active {
        let text = app.tabs[app.active].search.clone();
        crate::platform::edit_begin(crate::platform::EditKind::Search, input_rect, &text, crate::platform::ui_scale());
    } else if app.tabs[app.active].search.is_empty() {
        painter.text(
            Pos2::new(input_rect.left(), input_rect.center().y),
            Align2::LEFT_CENTER,
            hint,
            theme::font(13.0),
            theme::TEXT_TERTIARY,
        );
    }

    // 清除按钮
    if text_nonempty {
        let clear_rect = Rect::from_center_size(Pos2::new(search_rect.right() - 16.0, y), Vec2::new(20.0, 20.0));
        let resp = hit(ui, clear_rect, "search-clear", Sense::click()).on_hover_text("清除搜索");
        if resp.hovered() {
            painter.rect_filled(clear_rect, CornerRadius::same(10), Color32::from_rgba_unmultiplied(255, 255, 255, 24));
        }
        paint_glyph(&painter, clear_rect.center(), glyph::CANCEL, 9.0, theme::TEXT_SECONDARY);
        if resp.clicked() {
            app.clear_search();
        }
    }
}

// ---------------------------------------------------------------------------
// 命令栏
// ---------------------------------------------------------------------------

/// 命令栏矢量图标（按设计稿 SVG 渲染为透明 PNG，白 + 蓝双色）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum CmdIcon {
    New,
    Cut,
    Copy,
    Paste,
    Rename,
    Share,
    Delete,
    Sort,
    View,
    More,
    Preview,
    Chevron,
}

struct CommandIconTextures {
    new: TextureHandle,
    cut: TextureHandle,
    copy: TextureHandle,
    paste: TextureHandle,
    rename: TextureHandle,
    share: TextureHandle,
    delete: TextureHandle,
    sort: TextureHandle,
    view: TextureHandle,
    more: TextureHandle,
    preview: TextureHandle,
    chevron: TextureHandle,
}

thread_local! {
    static COMMAND_ICONS: RefCell<Option<CommandIconTextures>> = RefCell::new(None);
}

fn decode_embedded_icon(ctx: &egui::Context, name: &str, bytes: &[u8]) -> TextureHandle {
    // 资源损坏或缺失时优雅降级为 1x1 透明纹理，绝不让程序崩溃。
    let image = match image::load_from_memory(bytes) {
        Ok(decoded) => decoded.to_rgba8(),
        Err(error) => {
            eprintln!("内置图标 {name} 解码失败：{error}");
            image::RgbaImage::new(1, 1)
        }
    };
    let (w, h) = image.dimensions();
    let color = crate::egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], image.as_raw());
    ctx.load_texture(format!("cmd-icon-{name}"), color, egui::TextureOptions::LINEAR)
}

fn with_command_icons<R>(ctx: &egui::Context, f: impl FnOnce(&CommandIconTextures) -> R) -> R {
    COMMAND_ICONS.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.is_none() {
            let load = |name: &str, bytes: &[u8]| decode_embedded_icon(ctx, name, bytes);
            *guard = Some(CommandIconTextures {
                new: load("new", include_bytes!("../../assets/cmd_icons/new.png")),
                cut: load("cut", include_bytes!("../../assets/cmd_icons/cut.png")),
                copy: load("copy", include_bytes!("../../assets/cmd_icons/copy.png")),
                paste: load("paste", include_bytes!("../../assets/cmd_icons/paste.png")),
                rename: load("rename", include_bytes!("../../assets/cmd_icons/rename.png")),
                share: load("share", include_bytes!("../../assets/cmd_icons/share.png")),
                delete: load("delete", include_bytes!("../../assets/cmd_icons/delete.png")),
                sort: load("sort", include_bytes!("../../assets/cmd_icons/sort.png")),
                view: load("view", include_bytes!("../../assets/cmd_icons/view.png")),
                more: load("more", include_bytes!("../../assets/cmd_icons/more.png")),
                preview: load("preview", include_bytes!("../../assets/cmd_icons/preview.png")),
                chevron: load("chevron", include_bytes!("../../assets/cmd_icons/chevron.png")),
            });
        }
        f(guard.as_ref().unwrap())
    })
}

impl CommandIconTextures {
    fn texture(&self, icon: CmdIcon) -> TextureId {
        match icon {
            CmdIcon::New => self.new.id(),
            CmdIcon::Cut => self.cut.id(),
            CmdIcon::Copy => self.copy.id(),
            CmdIcon::Paste => self.paste.id(),
            CmdIcon::Rename => self.rename.id(),
            CmdIcon::Share => self.share.id(),
            CmdIcon::Delete => self.delete.id(),
            CmdIcon::Sort => self.sort.id(),
            CmdIcon::View => self.view.id(),
            CmdIcon::More => self.more.id(),
            CmdIcon::Preview => self.preview.id(),
            CmdIcon::Chevron => self.chevron.id(),
        }
    }
}

/// 各图标显示尺寸（相对设计稿按命令栏高度等比缩放）。
fn command_icon_size(icon: CmdIcon) -> Vec2 {
    match icon {
        CmdIcon::New => Vec2::new(19.0, 19.0),
        CmdIcon::Cut | CmdIcon::Paste | CmdIcon::Rename | CmdIcon::Share | CmdIcon::Delete => {
            Vec2::new(26.0, 26.0)
        }
        CmdIcon::Copy => Vec2::new(29.0, 29.0),
        CmdIcon::Sort | CmdIcon::View => Vec2::new(18.0, 18.0),
        CmdIcon::More => Vec2::new(26.0, 26.0),
        CmdIcon::Preview => Vec2::new(22.0, 20.2),
        CmdIcon::Chevron => Vec2::new(10.0, 10.0),
    }
}

fn paint_command_icon(
    painter: &Painter,
    icons: &CommandIconTextures,
    icon: CmdIcon,
    center: Pos2,
    opacity: f32,
) {
    let size = command_icon_size(icon);
    let rect = Rect::from_center_size(center, size);
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    painter.image(
        icons.texture(icon),
        rect,
        Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
        Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
    );
}

struct CommandSpec<'a> {
    id: &'a str,
    icon: CmdIcon,
    label: Option<&'a str>,
    chevron: bool,
    enabled: bool,
    active: bool,
    tooltip: &'a str,
}

fn command_width(spec: &CommandSpec<'_>) -> f32 {
    let mut width = 10.0 + command_icon_size(spec.icon).x + 7.0;
    if let Some(label) = spec.label {
        width += label.chars().count() as f32 * 13.0;
    }
    if spec.chevron {
        width += 5.0 + 10.0;
    }
    width + 10.0
}

fn draw_command_item(
    ui: &mut Ui,
    painter: &Painter,
    icons: &CommandIconTextures,
    rect: Rect,
    spec: &CommandSpec<'_>,
    ctx: &egui::Context,
) -> bool {
    let resp = hit(ui, rect, ("cmd", spec.id), Sense::click()).on_hover_text(spec.tooltip);
    let hovered = resp.hovered() && spec.enabled;
    if spec.active {
        painter.rect_filled(rect, CornerRadius::same(5), theme::SELECTED);
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(5), Color32::from_rgb(0x2b, 0x2b, 0x2b));
    }
    let opacity = if spec.enabled { 1.0 } else { 0.32 };
    let label_color = if spec.enabled {
        if spec.active { Color32::WHITE } else { Color32::from_rgb(0xe6, 0xe6, 0xe6) }
    } else {
        theme::TEXT_DISABLED
    };
    let center_y = rect.center().y;
    let icon_w = command_icon_size(spec.icon).x;
    let mut x = rect.left() + 10.0;
    paint_command_icon(painter, icons, spec.icon, Pos2::new(x + icon_w * 0.5, center_y), opacity);
    x += icon_w + 7.0;
    if let Some(label) = spec.label {
        painter.text(
            Pos2::new(x, center_y),
            Align2::LEFT_CENTER,
            label,
            theme::font(13.0),
            label_color,
        );
        x += label.chars().count() as f32 * 13.0;
    }
    if spec.chevron {
        paint_command_icon(
            painter,
            icons,
            CmdIcon::Chevron,
            Pos2::new(x + 5.0 + 5.0, center_y),
            if spec.enabled { 1.0 } else { 0.35 },
        );
    }
    let _ = ctx;
    resp.clicked() && spec.enabled
}

fn draw_commandbar(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, ctx: &egui::Context) {
    let painter = ui.painter().clone();
    with_command_icons(ctx, |icons| {
        draw_commandbar_with_icons(app, ui, &painter, icons, rect, ctx);
    });
}

fn draw_commandbar_with_icons(
    app: &mut ExplorerApp,
    ui: &mut Ui,
    painter: &Painter,
    icons: &CommandIconTextures,
    rect: Rect,
    ctx: &egui::Context,
) {
    let y = rect.center().y;
    let can_edit_location = app.listing_dir(&app.tabs[app.active].location).is_some();

    // 收集选中项状态，避免绘制过程中反复借用
    let selected: Vec<crate::model::Entry> = app
        .active_tab()
        .selected_entries()
        .into_iter()
        .cloned()
        .collect();
    let has_selection = !selected.is_empty();
    let any_drive = selected.iter().any(|e| e.is_drive());
    let item_enabled = has_selection && !any_drive;
    let rename_enabled = selected.len() == 1 && !any_drive && can_edit_location;
    let new_enabled = can_edit_location;
    let paste_enabled = app.can_paste();

    let mut x = rect.left() + 10.0;
    let item_h = 34.0;
    let item_rect = |x: f32, w: f32| Rect::from_min_size(Pos2::new(x, y - item_h * 0.5), Vec2::new(w, item_h));

    // 新建
    let new_spec = CommandSpec {
        id: "new",
        icon: CmdIcon::New,
        label: Some("新建"),
        chevron: true,
        enabled: new_enabled,
        active: matches!(&app.menu, Some(m) if m.kind == MenuKind::New),
        tooltip: "新建 (Ctrl+Shift+N)",
    };
    let new_w = command_width(&new_spec);
    let new_rect = item_rect(x, new_w);
    if draw_command_item(ui, painter, icons, new_rect, &new_spec, ctx) {
        app.toggle_menu(MenuKind::New, Pos2::new(new_rect.left(), rect.bottom() + 2.0));
    }
    x += new_w + 3.0;

    // 分隔线（高度 21、颜色 #383838，左右各留 8px）
    let sep_color = Color32::from_rgb(0x38, 0x38, 0x38);
    let sep = |x: &mut f32| {
        painter.line_segment(
            [Pos2::new(*x + 8.0, y - 10.5), Pos2::new(*x + 8.0, y + 10.5)],
            Stroke::new(1.0_f32, sep_color),
        );
        *x += 17.0;
    };
    sep(&mut x);

    // 剪切 / 复制 / 粘贴 / 重命名 / 共享 / 删除
    let icon_buttons: [(CmdIcon, bool, &str, u8); 6] = [
        (CmdIcon::Cut, item_enabled, "剪切 (Ctrl+X)", 0),
        (CmdIcon::Copy, item_enabled, "复制 (Ctrl+C)", 1),
        (CmdIcon::Paste, paste_enabled, "粘贴 (Ctrl+V)", 2),
        (CmdIcon::Rename, rename_enabled, "重命名 (F2)", 3),
        (CmdIcon::Share, item_enabled, "复制路径以分享 (Ctrl+Shift+C)", 4),
        (CmdIcon::Delete, item_enabled, "删除 (Delete)", 5),
    ];
    for (icon, enabled, tip, kind) in icon_buttons {
        let btn_rect = item_rect(x, 48.0);
        let resp = hit(ui, btn_rect, ("cmd-icon", kind), Sense::click()).on_hover_text(tip);
        if resp.hovered() && enabled {
            painter.rect_filled(btn_rect, CornerRadius::same(5), Color32::from_rgb(0x2b, 0x2b, 0x2b));
        }
        paint_command_icon(
            painter,
            icons,
            icon,
            btn_rect.center(),
            if enabled { 1.0 } else { 0.32 },
        );
        if resp.clicked() && enabled {
            match kind {
                0 => app.copy_selection(true),
                1 => app.copy_selection(false),
                2 => app.paste(),
                3 => app.start_rename_selected(),
                4 => app.copy_paths_of_selection(ctx),
                _ => app.request_delete_selected(),
            }
        }
        x += 48.0;
    }
    x += 2.0;
    sep(&mut x);

    // 排序
    let sort_spec = CommandSpec {
        id: "sort",
        icon: CmdIcon::Sort,
        label: Some("排序"),
        chevron: true,
        enabled: true,
        active: matches!(&app.menu, Some(m) if m.kind == MenuKind::Sort),
        tooltip: "排序方式",
    };
    let sort_w = command_width(&sort_spec);
    let sort_rect = item_rect(x, sort_w);
    if draw_command_item(ui, painter, icons, sort_rect, &sort_spec, ctx) {
        app.toggle_menu(MenuKind::Sort, Pos2::new(sort_rect.left(), rect.bottom() + 2.0));
    }
    x += sort_w + 5.0;

    // 查看
    let view_spec = CommandSpec {
        id: "view",
        icon: CmdIcon::View,
        label: Some("查看"),
        chevron: true,
        enabled: true,
        active: matches!(&app.menu, Some(m) if m.kind == MenuKind::View),
        tooltip: "查看方式",
    };
    let view_w = command_width(&view_spec);
    let view_rect = item_rect(x, view_w);
    if draw_command_item(ui, painter, icons, view_rect, &view_spec, ctx) {
        app.toggle_menu(MenuKind::View, Pos2::new(view_rect.left(), rect.bottom() + 2.0));
    }
    x += view_w + 2.0;
    sep(&mut x);

    // 更多
    let more_rect = item_rect(x, 42.0);
    let more_resp = hit(ui, more_rect, ("cmd", "more"), Sense::click()).on_hover_text("查看更多选项");
    let more_active = matches!(&app.menu, Some(m) if m.kind == MenuKind::More);
    if more_active {
        painter.rect_filled(more_rect, CornerRadius::same(5), theme::SELECTED);
    } else if more_resp.hovered() {
        painter.rect_filled(more_rect, CornerRadius::same(5), Color32::from_rgb(0x2b, 0x2b, 0x2b));
    }
    paint_command_icon(painter, icons, CmdIcon::More, more_rect.center(), 1.0);
    if more_resp.clicked() {
        app.toggle_menu(MenuKind::More, Pos2::new(more_rect.left(), rect.bottom() + 2.0));
    }

    // 右侧预览窗格开关
    let preview_w = 76.0;
    let preview_rect = Rect::from_min_size(
        Pos2::new(rect.right() - preview_w - 10.0, y - item_h * 0.5),
        Vec2::new(preview_w, item_h),
    );
    let preview_spec = CommandSpec {
        id: "preview",
        icon: CmdIcon::Preview,
        label: Some("预览"),
        chevron: false,
        enabled: true,
        active: app.show_preview,
        tooltip: "显示或隐藏预览窗格 (Alt+P)",
    };
    if draw_command_item(ui, painter, icons, preview_rect, &preview_spec, ctx) {
        app.toggle_preview();
    }
}

// ---------------------------------------------------------------------------
// 状态栏
// ---------------------------------------------------------------------------

fn draw_statusbar(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, ctx: &egui::Context) {
    let painter = ui.painter().clone();
    let y = rect.center().y;
    let tab = app.active_tab();

    let mut text = if tab.search_active {
        if tab.searching && tab.search_error.is_none() {
            format!("正在搜索“{}”…", tab.search.trim())
        } else if let Some(error) = &tab.search_error {
            format!("搜索不可用：{error}")
        } else if tab.search_total as usize > tab.search_entries.len() {
            format!(
                "找到 {} 个项目（显示前 {} 个） | Everything {:.1} ms",
                tab.search_total,
                tab.search_entries.len(),
                tab.search_ms
            )
        } else {
            format!("找到 {} 个项目 | Everything {:.1} ms", tab.search_total, tab.search_ms)
        }
    } else if tab.loading && tab.base_entries.is_empty() {
        "正在扫描…".to_owned()
    } else {
        let count = tab.view.len();
        let mut s = format!("{count} 个项目");
        if !tab.selected.is_empty() {
            s.push_str(&format!("  |  已选择 {} 个项目", tab.selected.len()));
        }
        if tab.error.is_none() {
            s.push_str(&format!("  |  扫描 {:.1} ms", tab.elapsed_ms));
        }
        s
    };
    if let Some(error) = &tab.error {
        if !tab.search_active {
            text = format!("无法访问此位置：{}", error.lines().next().unwrap_or(""));
        }
    }
    let label = ellipsize(&painter, &text, theme::font(12.0), rect.width() - 100.0);
    painter.text(
        Pos2::new(rect.left() + 14.0, y),
        Align2::LEFT_CENTER,
        label,
        theme::font(12.0),
        theme::TEXT_SECONDARY,
    );

    // 右下角视图切换按钮
    let active_mode = tab.view_mode;
    let btn_size = Vec2::new(28.0, 21.0);
    let grid_rect = Rect::from_center_size(Pos2::new(rect.right() - 12.0 - 14.0, y), btn_size);
    let detail_rect = Rect::from_center_size(Pos2::new(rect.right() - 12.0 - 42.0, y), btn_size);

    // 大图标按钮（四个小方块）
    let resp_grid = hit(ui, grid_rect, "status-grid", Sense::click()).on_hover_text("大图标");
    if active_mode == ViewMode::LargeIcons {
        painter.rect_filled(grid_rect, CornerRadius::same(3), theme::SELECTED);
    } else if resp_grid.hovered() {
        painter.rect_filled(grid_rect, CornerRadius::same(3), Color32::from_rgba_unmultiplied(255, 255, 255, 16));
    }
    let grid_color = if active_mode == ViewMode::LargeIcons { theme::TEXT } else { theme::TEXT_SECONDARY };
    // 4 个 7x7 方块以按钮中心对称（总跨度 16，半宽 8），整体正好居中。
    for (dx, dy) in [(-8.0, -8.0), (1.0, -8.0), (-8.0, 1.0), (1.0, 1.0)] {
        let r = Rect::from_min_size(
            Pos2::new(grid_rect.center().x + dx, grid_rect.center().y + dy),
            Vec2::new(7.0, 7.0),
        );
        painter.rect_filled(r, CornerRadius::same(1), grid_color);
    }
    if resp_grid.clicked() {
        app.set_view_mode(ViewMode::LargeIcons);
    }

    // 详细信息按钮（小方块 + 横线）
    let resp_detail = hit(ui, detail_rect, "status-details", Sense::click()).on_hover_text("详细信息");
    if active_mode == ViewMode::Details {
        painter.rect_filled(detail_rect, CornerRadius::same(3), theme::SELECTED);
    } else if resp_detail.hovered() {
        painter.rect_filled(detail_rect, CornerRadius::same(3), Color32::from_rgba_unmultiplied(255, 255, 255, 16));
    }
    let detail_color = if active_mode == ViewMode::Details { theme::TEXT } else { theme::TEXT_SECONDARY };
    for row in 0..3 {
        let ry = detail_rect.center().y - 6.0 + row as f32 * 6.0;
        let dot = Rect::from_min_size(Pos2::new(detail_rect.center().x - 9.0, ry - 2.0), Vec2::new(4.0, 4.0));
        painter.rect_filled(dot, CornerRadius::same(1), detail_color);
        painter.line_segment(
            [
                Pos2::new(detail_rect.center().x - 3.0, ry),
                Pos2::new(detail_rect.center().x + 9.0, ry),
            ],
            Stroke::new(1.8_f32, detail_color),
        );
    }
    if resp_detail.clicked() {
        app.set_view_mode(ViewMode::Details);
    }
    let _ = ctx;
}

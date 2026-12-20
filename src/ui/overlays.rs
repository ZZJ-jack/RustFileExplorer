//! 浮层：下拉菜单、右键菜单、确认对话框与轻提示。

use std::time::Instant;

use crate::egui::{
    self, Align2, Color32, CornerRadius, Id, Order, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};

use super::{clamp_pos, paint_glyph};
use crate::app::{DialogState, ExplorerApp, MenuKind, ToastKind};
use crate::model::{Location, SortDir, SortKey, ViewMode};
use crate::theme::{self, glyph, STATUS_BAR_H};

pub(crate) fn draw(app: &mut ExplorerApp, ctx: &egui::Context, screen: Rect) {
    draw_menu(app, ctx, screen);
    draw_dialog(app, ctx, screen);
    draw_toast(app, ctx, screen);
}

// ---------------------------------------------------------------------------
// 菜单
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum MenuAction {
    NewFolder,
    NewTextFile,
    SortBy(SortKey),
    SortDir(SortDir),
    ViewMode(ViewMode),
    TogglePreview,
    ToggleHidden,
    Refresh,
    SelectAll,
    NewTab,
    About,
    Open,
    Copy,
    Cut,
    CopyPath,
    Paste,
    Rename,
    Delete,
    Properties,
}

enum MenuItem {
    Action {
        label: String,
        shortcut: Option<&'static str>,
        enabled: bool,
        checked: bool,
        action: MenuAction,
    },
    Separator,
}

fn action(label: &str, shortcut: Option<&'static str>, enabled: bool, checked: bool, action: MenuAction) -> MenuItem {
    MenuItem::Action {
        label: label.to_owned(),
        shortcut,
        enabled,
        checked,
        action,
    }
}

fn build_menu(app: &ExplorerApp, kind: MenuKind) -> (Vec<MenuItem>, f32) {
    let tab = app.active_tab();
    let selected = tab.selected_entries();
    let has_selection = !selected.is_empty();
    let any_drive = selected.iter().any(|e| e.is_drive());
    let item_enabled = has_selection && !any_drive;
    let can_edit_location = app.listing_dir(&tab.location).is_some();
    let rename_enabled = selected.len() == 1 && !any_drive && can_edit_location;
    let sort = tab.sort;

    match kind {
        MenuKind::New => (
            vec![
                action("新建文件夹", Some("Ctrl+Shift+N"), can_edit_location, false, MenuAction::NewFolder),
                MenuItem::Separator,
                action("新建文本文档", None, can_edit_location, false, MenuAction::NewTextFile),
            ],
            220.0,
        ),
        MenuKind::Sort => (
            vec![
                action("名称", None, true, sort.key == SortKey::Name, MenuAction::SortBy(SortKey::Name)),
                action("修改日期", None, true, sort.key == SortKey::Modified, MenuAction::SortBy(SortKey::Modified)),
                action("类型", None, true, sort.key == SortKey::Type, MenuAction::SortBy(SortKey::Type)),
                action("大小", None, true, sort.key == SortKey::Size, MenuAction::SortBy(SortKey::Size)),
                MenuItem::Separator,
                action("递增", None, true, sort.dir == SortDir::Asc, MenuAction::SortDir(SortDir::Asc)),
                action("递减", None, true, sort.dir == SortDir::Desc, MenuAction::SortDir(SortDir::Desc)),
            ],
            200.0,
        ),
        MenuKind::View => (
            vec![
                action("大图标", None, true, tab.view_mode == ViewMode::LargeIcons, MenuAction::ViewMode(ViewMode::LargeIcons)),
                action("详细信息", None, true, tab.view_mode == ViewMode::Details, MenuAction::ViewMode(ViewMode::Details)),
                MenuItem::Separator,
                action("显示预览窗格", Some("Alt+P"), true, app.show_preview, MenuAction::TogglePreview),
                action("显示隐藏的项目", None, true, app.show_hidden, MenuAction::ToggleHidden),
            ],
            224.0,
        ),
        MenuKind::More => (
            vec![
                action("刷新", Some("F5"), true, false, MenuAction::Refresh),
                action("全选", Some("Ctrl+A"), true, false, MenuAction::SelectAll),
                MenuItem::Separator,
                action("新建标签页", Some("Ctrl+T"), true, false, MenuAction::NewTab),
                MenuItem::Separator,
                action("关于 RustFileExplorer 预览版", None, true, false, MenuAction::About),
            ],
            248.0,
        ),
        MenuKind::ItemContext => {
            let single = selected.len() == 1;
            (
                vec![
                    action("打开", Some("Enter"), single, false, MenuAction::Open),
                    MenuItem::Separator,
                    action("复制", Some("Ctrl+C"), item_enabled, false, MenuAction::Copy),
                    action("剪切", Some("Ctrl+X"), item_enabled, false, MenuAction::Cut),
                    action("复制文件地址", Some("Ctrl+Shift+C"), has_selection, false, MenuAction::CopyPath),
                    MenuItem::Separator,
                    action("重命名", Some("F2"), rename_enabled, false, MenuAction::Rename),
                    action("删除", Some("Delete"), item_enabled, false, MenuAction::Delete),
                    MenuItem::Separator,
                    action("属性", Some("Alt+Enter"), has_selection, false, MenuAction::Properties),
                ],
                248.0,
            )
        }
        MenuKind::BackgroundContext => (
            vec![
                action("刷新", Some("F5"), true, false, MenuAction::Refresh),
                action("粘贴", Some("Ctrl+V"), app.can_paste(), false, MenuAction::Paste),
                MenuItem::Separator,
                action("新建文件夹", Some("Ctrl+Shift+N"), can_edit_location, false, MenuAction::NewFolder),
                action("全选", Some("Ctrl+A"), true, false, MenuAction::SelectAll),
                MenuItem::Separator,
                action("显示隐藏的项目", None, true, app.show_hidden, MenuAction::ToggleHidden),
            ],
            232.0,
        ),
    }
}

fn draw_menu(app: &mut ExplorerApp, ctx: &egui::Context, screen: Rect) {
    let Some(menu) = app.menu.clone() else {
        return;
    };
    let (items, width) = build_menu(app, menu.kind);
    let height = 8.0 + items
        .iter()
        .map(|item| match item {
            MenuItem::Action { .. } => 30.0,
            MenuItem::Separator => 9.0,
        })
        .sum::<f32>();
    let pos = clamp_pos(menu.pos, Vec2::new(width, height), screen);
    let menu_rect = Rect::from_min_size(pos, Vec2::new(width, height));
    let mut chosen: Option<MenuAction> = None;

    egui::Area::new(Id::new("explorer-context-menu"))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            let (outer, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
            let painter = ui.painter().clone();
            // 轻微阴影 + 菜单主体
            painter.rect_filled(outer.expand(3.0).translate(Vec2::new(0.0, 2.0)), CornerRadius::same(8), Color32::from_rgba_unmultiplied(0, 0, 0, 70));
            painter.rect_filled(outer, CornerRadius::same(6), theme::MENU_BG);
            painter.rect_stroke(outer, CornerRadius::same(6), Stroke::new(1.0_f32, theme::MENU_BORDER), StrokeKind::Inside);

            let mut y = outer.top() + 4.0;
            for (index, item) in items.iter().enumerate() {
                match item {
                    MenuItem::Separator => {
                        painter.line_segment(
                            [Pos2::new(outer.left() + 10.0, y + 4.5), Pos2::new(outer.right() - 10.0, y + 4.5)],
                            Stroke::new(1.0_f32, theme::DIVIDER),
                        );
                        y += 9.0;
                    }
                    MenuItem::Action { label, shortcut, enabled, checked, action } => {
                        let row = Rect::from_min_size(Pos2::new(outer.left() + 4.0, y), Vec2::new(width - 8.0, 30.0));
                        let resp = ui.interact(row, ui.id().with(("menu-item", index)), Sense::click());
                        if resp.hovered() && *enabled {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            painter.rect_filled(row, CornerRadius::same(4), Color32::from_rgba_unmultiplied(255, 255, 255, 20));
                        }
                        let color = if *enabled { theme::TEXT } else { theme::TEXT_DISABLED };
                        if *checked {
                            paint_glyph(&painter, Pos2::new(row.left() + 14.0, row.center().y), glyph::CHECK, 11.0, theme::ACCENT);
                        }
                        painter.text(
                            Pos2::new(row.left() + 30.0, row.center().y),
                            Align2::LEFT_CENTER,
                            label,
                            theme::font(13.0),
                            color,
                        );
                        if let Some(shortcut) = shortcut {
                            painter.text(
                                Pos2::new(row.right() - 10.0, row.center().y),
                                Align2::RIGHT_CENTER,
                                *shortcut,
                                theme::font(12.0),
                                theme::TEXT_TERTIARY,
                            );
                        }
                        if resp.clicked() && *enabled {
                            chosen = Some(action.clone());
                        }
                        y += 30.0;
                    }
                }
            }
        });

    if let Some(action) = chosen {
        app.menu = None;
        apply_action(app, ctx, action);
    } else {
        // 点击菜单外部关闭；若本次点击已经打开了新菜单则保持新菜单
        let same_menu = app
            .menu
            .as_ref()
            .map(|m| m.kind == menu.kind && m.pos == menu.pos)
            .unwrap_or(false);
        // 打开菜单的那一次点击发生在同一帧，不能立刻按“点击外部”关闭，否则菜单会闪一下就消失。
        if same_menu
            && app.frame_no > menu.opened_frame
            && ctx.input(|i| {
                i.pointer.any_click()
                    && i.pointer
                        .interact_pos()
                        .map(|p| !menu_rect.contains(p))
                        .unwrap_or(false)
            })
        {
            app.menu = None;
        }
    }
}

fn apply_action(app: &mut ExplorerApp, ctx: &egui::Context, action: MenuAction) {
    match action {
        MenuAction::NewFolder => app.new_folder(),
        MenuAction::NewTextFile => app.new_text_file(),
        MenuAction::SortBy(key) => {
            app.active_tab_mut().sort.key = key;
            app.active_tab_mut().view_dirty = true;
            app.menu = None;
        }
        MenuAction::SortDir(dir) => app.set_sort_dir(dir),
        MenuAction::ViewMode(mode) => app.set_view_mode(mode),
        MenuAction::TogglePreview => app.toggle_preview(),
        MenuAction::ToggleHidden => app.toggle_hidden(),
        MenuAction::Refresh => {
            app.menu = None;
            app.refresh();
        }
        MenuAction::SelectAll => {
            app.menu = None;
            app.select_all();
        }
        MenuAction::NewTab => {
            app.menu = None;
            app.new_tab(Location::ThisPC);
        }
        MenuAction::About => {
            app.menu = None;
            app.toast("RustFileExplorer 预览版 · Rust + egui · Everything 索引搜索".to_owned());
        }
        MenuAction::Open => {
            app.menu = None;
            app.open_selected();
        }
        MenuAction::Copy => app.copy_selection(false),
        MenuAction::Cut => app.copy_selection(true),
        MenuAction::CopyPath => app.copy_paths_of_selection(ctx),
        MenuAction::Paste => app.paste(),
        MenuAction::Rename => app.start_rename_selected(),
        MenuAction::Delete => app.request_delete_selected(),
        MenuAction::Properties => app.show_properties_selected(),
    }
}

// ---------------------------------------------------------------------------
// 确认对话框
// ---------------------------------------------------------------------------

fn draw_dialog(app: &mut ExplorerApp, ctx: &egui::Context, screen: Rect) {
    let Some(DialogState::ConfirmDelete {
        title,
        message,
        confirm_label,
        ..
    }) = &app.dialog
    else {
        return;
    };
    let title = title.clone();
    let message = message.clone();
    let confirm_label = confirm_label.clone();
    let mut cancel = false;
    let mut confirm = false;

    egui::Area::new(Id::new("explorer-dialog"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (full, _) = ui.allocate_exact_size(screen.size(), Sense::hover());
            let painter = ui.painter().clone();
            painter.rect_filled(full, 0, theme::SCRIM);
            let blocker = ui.interact(full, ui.id().with("dialog-blocker"), Sense::click());
            if blocker.clicked() {
                cancel = true;
            }

            let card_w = 440.0f32.min(screen.width() - 40.0);
            let msg_galley = painter.layout(message.clone(), theme::font(13.0), theme::TEXT_SECONDARY, card_w - 48.0);
            let card_h = 66.0 + msg_galley.size().y + 62.0;
            let card = Rect::from_center_size(screen.center(), Vec2::new(card_w, card_h));
            // 阻止点击卡片空白处关闭对话框
            let _card_block = ui.interact(card, ui.id().with("dialog-card"), Sense::click());

            painter.rect_filled(card.expand(1.0), CornerRadius::same(9), theme::DIALOG_BORDER);
            painter.rect_filled(card, CornerRadius::same(8), theme::DIALOG_BG);
            painter.text(
                Pos2::new(card.left() + 24.0, card.top() + 28.0),
                Align2::LEFT_CENTER,
                &title,
                theme::font(16.0),
                theme::TEXT,
            );
            painter.galley(Pos2::new(card.left() + 24.0, card.top() + 52.0), msg_galley, theme::TEXT_SECONDARY);

            let btn_y = card.bottom() - 44.0;
            let confirm_w = (confirm_label.chars().count() as f32 * 13.0 + 40.0).max(96.0);
            let confirm_rect = Rect::from_min_size(Pos2::new(card.right() - 24.0 - confirm_w, btn_y), Vec2::new(confirm_w, 32.0));
            let cancel_rect = Rect::from_min_size(Pos2::new(confirm_rect.left() - 10.0 - 88.0, btn_y), Vec2::new(88.0, 32.0));

            let cancel_resp = ui.interact(cancel_rect, ui.id().with("dialog-cancel"), Sense::click());
            if cancel_resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let cancel_bg = if cancel_resp.hovered() { theme::FIELD_BG_HOVER } else { theme::FIELD_BG };
            painter.rect_filled(cancel_rect, CornerRadius::same(4), cancel_bg);
            painter.rect_stroke(cancel_rect, CornerRadius::same(4), Stroke::new(1.0_f32, theme::FIELD_BORDER), StrokeKind::Inside);
            painter.text(cancel_rect.center(), Align2::CENTER_CENTER, "取消", theme::font(13.0), theme::TEXT);

            let confirm_resp = ui.interact(confirm_rect, ui.id().with("dialog-confirm"), Sense::click());
            if confirm_resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let confirm_bg = if confirm_resp.hovered() {
                Color32::from_rgb(0x7a, 0xd7, 0xff)
            } else {
                theme::ACCENT
            };
            painter.rect_filled(confirm_rect, CornerRadius::same(4), confirm_bg);
            painter.text(
                confirm_rect.center(),
                Align2::CENTER_CENTER,
                &confirm_label,
                theme::font(13.0),
                theme::TEXT_ON_ACCENT,
            );

            if confirm_resp.clicked() {
                confirm = true;
            }
            if cancel_resp.clicked() {
                cancel = true;
            }
        });

    if confirm {
        app.confirm_delete();
    } else if cancel {
        app.dialog = None;
    }
}

// ---------------------------------------------------------------------------
// 轻提示
// ---------------------------------------------------------------------------

fn draw_toast(app: &ExplorerApp, ctx: &egui::Context, screen: Rect) {
    let Some(toast) = &app.toast else {
        return;
    };
    let remaining = toast.until.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return;
    }
    let alpha = (remaining.as_secs_f32() / 0.35).clamp(0.0, 1.0);
    let text = toast.text.clone();
    let is_error = toast.kind == ToastKind::Error;
    let text_w = ctx.fonts(|f| {
        f.layout_no_wrap(text.clone(), theme::font(13.0), Color32::WHITE)
            .size()
            .x
    });
    let width = (text_w + 58.0).max(140.0);
    let height = 38.0;
    let pos = Pos2::new(screen.center().x - width * 0.5, screen.bottom() - STATUS_BAR_H - 50.0);

    egui::Area::new(Id::new("explorer-toast"))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
            let painter = ui.painter();
            let a = (alpha * 255.0) as u8;
            painter.rect_filled(rect.translate(Vec2::new(0.0, 2.0)), CornerRadius::same(19), Color32::from_rgba_unmultiplied(0, 0, 0, (a as u16 * 60 / 255) as u8));
            painter.rect_filled(rect, CornerRadius::same(19), Color32::from_rgba_unmultiplied(0x2d, 0x2d, 0x2d, a));
            painter.rect_stroke(
                rect,
                CornerRadius::same(19),
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0x4d, 0x4d, 0x4d, a)),
                StrokeKind::Inside,
            );
            let icon = if is_error { glyph::ERROR } else { glyph::CHECK };
            let icon_color = if is_error { theme::DANGER } else { theme::ACCENT };
            paint_glyph(
                painter,
                Pos2::new(rect.left() + 23.0, rect.center().y),
                icon,
                14.0,
                Color32::from_rgba_unmultiplied(icon_color.r(), icon_color.g(), icon_color.b(), a),
            );
            painter.text(
                Pos2::new(rect.left() + 42.0, rect.center().y),
                Align2::LEFT_CENTER,
                text,
                theme::font(13.0),
                Color32::from_rgba_unmultiplied(0xf2, 0xf2, 0xf2, a),
            );
        });
}

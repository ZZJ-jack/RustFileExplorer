//! 主内容区：此电脑（驱动器磁贴）、文件夹（详细信息 / 大图标）、搜索结果与空状态。

use std::time::Instant;

use crate::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2,
};

use super::{ellipsize, hit, paint_glyph, paint_shell_icon};

fn rects_overlap(a: &Rect, b: &Rect) -> bool {
    a.min.x <= b.max.x && a.max.x >= b.min.x && a.min.y <= b.max.y && a.max.y >= b.min.y
}

fn paint_rubber_band(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(rect, CornerRadius::same(0), Color32::from_rgba_unmultiplied(0x60, 0xcd, 0xff, 38));
    painter.rect_stroke(rect, CornerRadius::same(0), Stroke::new(1.0_f32, theme::ACCENT), StrokeKind::Inside);
}
use crate::app::{ExplorerApp, MenuKind};
use crate::model::{format_size, format_time, Entry, Location, SortKey, ViewMode};
use crate::theme::{self, glyph, DETAIL_ROW_H};

pub(crate) fn draw_content(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, ctx: &egui::Context) {
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 0, theme::CONTENT_BG);
    let idx = app.active;
    app.ensure_view(idx);

    let location = app.tabs[idx].location.clone();
    let search_active = app.tabs[idx].search_active;
    let loading = app.tabs[idx].loading;
    let error = app.tabs[idx].error.clone();

    // 1. 目录访问失败
    if !search_active && error.is_some() && app.tabs[idx].base_entries.is_empty() && !loading {
        draw_error_state(app, ui, rect, error.as_deref().unwrap_or(""));
        return;
    }

    // 2. Everything 搜索视图
    if search_active {
        let searching = app.tabs[idx].searching;
        let search_error = app.tabs[idx].search_error.clone();
        let has_results = !app.tabs[idx].search_entries.is_empty();
        if let Some(err) = search_error {
            if !has_results {
                if searching {
                    // 搜索进行中：中部保持空白，仅由左下角状态栏显示提示
                } else {
                    draw_error_state(app, ui, rect, &err);
                }
                return;
            }
        }
        if searching && !has_results {
            // 搜索进行中：中部不闪提示，左下角状态栏已有“正在搜索…”
            return;
        }
        if !has_results && !searching {
            draw_message(
                app,
                ui,
                rect,
                Some(glyph::SEARCH),
                "没有与搜索条件匹配的项。",
                Some("请尝试其他关键词，或检查 Everything 的索引范围。"),
                None,
            );
            return;
        }
        draw_details(app, ui, rect, ctx, true);
        return;
    }

    // 3. 此电脑 / 网络
    match &location {
        Location::ThisPC => {
            if app.tabs[idx].base_entries.is_empty() {
                if !loading {
                    draw_message(
                        app,
                        ui,
                        rect,
                        Some(glyph::INFO),
                        "没有可显示的驱动器",
                        Some("未检测到本地磁盘或网络位置。"),
                        None,
                    );
                }
                // 加载中不画中部提示，仅保留左下角状态栏
            } else {
                draw_drives(app, ui, rect, ctx, false);
            }
            return;
        }
        Location::Network => {
            if !(app.tabs[idx].base_entries.is_empty() && loading) {
                draw_drives(app, ui, rect, ctx, true);
            }
            return;
        }
        _ => {}
    }

    // 4. 普通文件夹
    // 加载中不在中部显示提示，只由左下角状态栏提示，避免大目录切换时闪动。
    if loading && app.tabs[idx].base_entries.is_empty() {
        return;
    }
    if app.tabs[idx].view.is_empty() {
        draw_message(
            app,
            ui,
            rect,
            None,
            "此文件夹为空。",
            if app.show_hidden { None } else { Some("隐藏的项目不会显示；可在“查看”菜单中打开。") },
            None,
        );
        return;
    }
    match app.tabs[idx].view_mode {
        ViewMode::Details => draw_details(app, ui, rect, ctx, false),
        ViewMode::LargeIcons => draw_grid(app, ui, rect, ctx),
    }
}

// ---------------------------------------------------------------------------
// 通用状态页
// ---------------------------------------------------------------------------

fn draw_message(
    app: &mut ExplorerApp,
    ui: &mut Ui,
    rect: Rect,
    glyph_opt: Option<&str>,
    title: &str,
    subtitle: Option<&str>,
    button: Option<&str>,
) {
    let painter = ui.painter().clone();
    let cy = rect.center().y - 20.0;
    let mut y = cy;
    if let Some(g) = glyph_opt {
        paint_glyph(&painter, Pos2::new(rect.center().x, y - 26.0), g, 26.0, theme::TEXT_TERTIARY);
        y += 8.0;
    }
    painter.text(
        Pos2::new(rect.center().x, y),
        Align2::CENTER_CENTER,
        title,
        theme::font(15.0),
        theme::TEXT,
    );
    if let Some(sub) = subtitle {
        let galley = painter.layout(sub.to_owned(), theme::font(12.5), theme::TEXT_SECONDARY, (rect.width() - 80.0).min(480.0));
        painter.galley(Pos2::new(rect.center().x - galley.size().x * 0.5, y + 22.0), galley, theme::TEXT_SECONDARY);
    }
    if let Some(label) = button {
        let btn_rect = Rect::from_center_size(Pos2::new(rect.center().x, y + 68.0), Vec2::new(96.0, 32.0));
        let resp = hit(ui, btn_rect, "state-retry", Sense::click());
        let bg = if resp.hovered() { theme::FIELD_BG_HOVER } else { theme::FIELD_BG };
        painter.rect_filled(btn_rect, CornerRadius::same(4), bg);
        painter.rect_stroke(btn_rect, CornerRadius::same(4), Stroke::new(1.0_f32, theme::FIELD_BORDER), StrokeKind::Inside);
        painter.text(btn_rect.center(), Align2::CENTER_CENTER, label, theme::font(13.0), theme::TEXT);
        if resp.clicked() {
            let idx = app.active;
            if app.tabs[idx].search_active {
                let tab = &mut app.tabs[idx];
                tab.search_token = 0;
                tab.search_error = None;
                tab.searching = true;
                tab.search_pending_at = Some(Instant::now());
            } else {
                app.refresh();
            }
        }
    }
}

fn draw_error_state(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, message: &str) {
    let painter = ui.painter().clone();
    let cx = rect.center().x;
    let y = rect.center().y - 46.0;
    paint_glyph(&painter, Pos2::new(cx, y), glyph::WARNING, 30.0, theme::TEXT_SECONDARY);
    painter.text(
        Pos2::new(cx, y + 38.0),
        Align2::CENTER_CENTER,
        "无法访问此位置",
        theme::font(16.0),
        theme::TEXT,
    );
    let galley = painter.layout(message.to_owned(), theme::font(12.5), theme::TEXT_SECONDARY, (rect.width() - 100.0).min(460.0));
    painter.galley(Pos2::new(cx - galley.size().x * 0.5, y + 60.0), galley, theme::TEXT_SECONDARY);

    let btn_rect = Rect::from_center_size(Pos2::new(cx, y + 138.0), Vec2::new(96.0, 32.0));
    let resp = hit(ui, btn_rect, "error-retry", Sense::click());
    let bg = if resp.hovered() { theme::FIELD_BG_HOVER } else { theme::FIELD_BG };
    painter.rect_filled(btn_rect, CornerRadius::same(4), bg);
    painter.rect_stroke(btn_rect, CornerRadius::same(4), Stroke::new(1.0_f32, theme::FIELD_BORDER), StrokeKind::Inside);
    painter.text(btn_rect.center(), Align2::CENTER_CENTER, "重试", theme::font(13.0), theme::TEXT);
    if resp.clicked() {
        let idx = app.active;
        if app.tabs[idx].search_active {
            let tab = &mut app.tabs[idx];
            tab.search_token = 0;
            tab.search_error = None;
            tab.searching = true;
            tab.search_pending_at = Some(Instant::now());
        } else {
            app.refresh();
        }
    }
}

// ---------------------------------------------------------------------------
// 此电脑 / 网络：驱动器磁贴
// ---------------------------------------------------------------------------

fn draw_drives(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, ctx: &egui::Context, network_only: bool) {
    let idx = app.active;
    let drives: Vec<Entry> = app.tabs[idx]
        .base_entries
        .iter()
        .filter(|e| e.drive.is_some())
        .cloned()
        .collect();
    let local: Vec<Entry> = drives
        .iter()
        .filter(|e| !e.drive.as_ref().map(|d| d.is_network).unwrap_or(false))
        .cloned()
        .collect();
    let network: Vec<Entry> = drives
        .iter()
        .filter(|e| e.drive.as_ref().map(|d| d.is_network).unwrap_or(false))
        .cloned()
        .collect();

    if network_only && network.is_empty() {
        draw_message(
            app,
            ui,
            rect,
            Some(glyph::INFO),
            "没有可显示的网络位置",
            Some("映射的网络驱动器或可访问的网络共享会显示在这里。"),
            None,
        );
        return;
    }

    // 左键拖动框选
    let (pressed, released, down, pointer, additive) = ui.input(|i| {
        (
            i.left_pressed,
            i.left_released,
            i.pointer.left_down,
            i.pointer.interact_pos(),
            i.modifiers.ctrl || i.modifiers.command,
        )
    });
    let band = app.rubber_update(rect, pressed, released, down, pointer, additive);
    let rubber_suppress = app.rubber_suppress;
    let mut band_hits: Vec<std::path::PathBuf> = Vec::new();

    // 空白处点击取消选择、右键弹出背景菜单（与详细信息/大图标一致）。
    let bg_resp = ui.interact(rect, ui.id().with(("drives-bg", idx)), Sense::click());
    if bg_resp.secondary_clicked() && !rubber_suppress {
        let pos = ui.input(|i| i.pointer.interact_pos()).unwrap_or(rect.center());
        app.clear_selection();
        app.open_menu(MenuKind::BackgroundContext, pos);
    } else if bg_resp.clicked() && !rubber_suppress {
        app.clear_selection();
    }

    let clip = rect;
    ui.allocate_new_ui(UiBuilder::new().max_rect(rect), |ui| {
        ui.set_clip_rect(clip);
        ScrollArea::vertical()
            .id_salt(("drives-scroll", idx))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let width = ui.available_width();
                let pad_x = 10.0f32;
                let tile_w = 260.0f32;
                let tile_h = 64.0f32;
                let gap_x = 3.0f32;
                let gap_y = 0.0f32;
                let cols = (((width - pad_x * 2.0 + gap_x) / (tile_w + gap_x)).floor() as usize).max(1);

                if !network_only && !local.is_empty() {
                    section_header(ui, width, "设备和驱动器");
                    drive_rows(app, ui, width, &local, pad_x, tile_w, tile_h, gap_x, gap_y, cols, ctx, band.as_ref(), &mut band_hits);
                }
                if !network.is_empty() {
                    section_header(ui, width, "网络位置");
                    drive_rows(app, ui, width, &network, pad_x, tile_w, tile_h, gap_x, gap_y, cols, ctx, band.as_ref(), &mut band_hits);
                }
                ui.allocate_space(Vec2::new(width, 6.0));
            });
    });
    if let Some((band_rect, base)) = &band {
        app.rubber_apply(base, &band_hits);
        paint_rubber_band(&ui.painter().clone(), *band_rect);
    }
}

fn section_header(ui: &mut Ui, width: f32, label: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    let painter = ui.painter();
    let cy = rect.center().y;
    paint_glyph(painter, Pos2::new(rect.left() + 12.0, cy), glyph::CHEVRON_DOWN, 8.0, theme::TEXT_SECONDARY);
    painter.text(
        Pos2::new(rect.left() + 26.0, cy),
        Align2::LEFT_CENTER,
        label,
        theme::font(13.0),
        theme::TEXT,
    );
}

#[allow(clippy::too_many_arguments)]
fn drive_rows(
    app: &mut ExplorerApp,
    ui: &mut Ui,
    width: f32,
    drives: &[Entry],
    pad_x: f32,
    tile_w: f32,
    tile_h: f32,
    gap_x: f32,
    gap_y: f32,
    cols: usize,
    ctx: &egui::Context,
    band: Option<&(Rect, std::collections::BTreeSet<std::path::PathBuf>)>,
    band_hits: &mut Vec<std::path::PathBuf>,
) {
    let idx = app.active;
    let row_h = tile_h + gap_y;
    let rubber_suppress = app.rubber_suppress;
    for (row_index, chunk) in drives.chunks(cols).enumerate() {
        let (row_rect, _) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::hover());
        let _ = row_index;
        for (col, entry) in chunk.iter().enumerate() {
            let tile_rect = Rect::from_min_size(
                Pos2::new(row_rect.left() + pad_x + col as f32 * (tile_w + gap_x), row_rect.top()),
                Vec2::new(tile_w, tile_h),
            );
            let resp = hit(ui, tile_rect, ("drive-tile", entry.path.clone()), Sense::click());
            // 右键按下立刻选中（不等松开）。
            let right_press_here = ui.input(|i| {
                i.right_pressed && i.pointer.interact_pos().map(|p| tile_rect.contains(p)).unwrap_or(false)
            });
            if right_press_here && !app.tabs[idx].selected.contains(&entry.path) {
                app.select_path(&entry.path);
            }
            let in_band = band.map(|(r, _)| rects_overlap(r, &tile_rect)).unwrap_or(false);
            if in_band {
                band_hits.push(entry.path.clone());
            }
            let selected = app.tabs[idx].selected.contains(&entry.path) || in_band;
            let painter = ui.painter().clone();
            if selected {
                painter.rect_filled(tile_rect, CornerRadius::same(6), theme::SELECTED);
            } else if resp.hovered() {
                painter.rect_filled(tile_rect, CornerRadius::same(6), Color32::from_rgba_unmultiplied(255, 255, 255, 10));
            }

            // 图标（未连接的网盘由壳层图标 + 手绘红叉组成，避免访问断开的网络路径）
            let icon_rect = Rect::from_min_size(Pos2::new(tile_rect.left() + 6.0, tile_rect.top() + 12.0), Vec2::new(40.0, 40.0));
            paint_shell_icon(app, &painter, &entry.icon_key(), icon_rect);
            if entry.is_unavailable_network_drive() {
                paint_red_cross(&painter, Pos2::new(icon_rect.right() - 8.0, icon_rect.bottom() - 8.0));
            }

            let text_x = tile_rect.left() + 56.0;
            let name = ellipsize(&painter, &entry.name, theme::font(13.0), tile_w - 56.0 - 14.0);
            painter.text(
                Pos2::new(text_x, tile_rect.top() + 12.0),
                Align2::LEFT_CENTER,
                name,
                theme::font(13.0),
                theme::TEXT,
            );

            if let Some(info) = &entry.drive {
                if info.available && info.total > 0 {
                    let bar_w = tile_w - 56.0 - 16.0;
                    let bar_rect = Rect::from_min_size(Pos2::new(text_x, tile_rect.top() + 25.0), Vec2::new(bar_w, 7.0));
                    painter.rect_filled(bar_rect, CornerRadius::same(3), theme::DRIVE_TRACK);
                    let used_w = (bar_w * info.used_fraction()).max(if info.used() > 0 { 4.0 } else { 0.0 });
                    if used_w > 0.0 {
                        let used_rect = Rect::from_min_size(bar_rect.min, Vec2::new(used_w.min(bar_w), bar_rect.height()));
                        painter.rect_filled(used_rect, CornerRadius::same(3), theme::DRIVE_USED);
                    }
                    let summary = ellipsize(&painter, &info.summary(), theme::font(12.0), tile_w - 56.0 - 14.0);
                    painter.text(
                        Pos2::new(text_x, tile_rect.top() + 43.0),
                        Align2::LEFT_CENTER,
                        summary,
                        theme::font(12.0),
                        theme::TEXT_SECONDARY,
                    );
                }
            }

            if resp.double_clicked() && !rubber_suppress {
                app.select_path(&entry.path);
                app.open_entry(entry);
            } else if resp.clicked() && !rubber_suppress {
                app.select_path(&entry.path);
            } else if resp.secondary_clicked() && !rubber_suppress {
                app.select_path(&entry.path);
                let pos = ui.input(|i| i.pointer.interact_pos()).unwrap_or(resp.rect.center());
                app.open_menu(MenuKind::ItemContext, pos);
            }
        }
    }
    let _ = ctx;
}

fn paint_red_cross(painter: &egui::Painter, center: Pos2) {
    let r = 6.5;
    // 白色描边打底，再画红色叉号，保证在深色背景上清晰可见
    let white = Stroke::new(4.2_f32, Color32::from_rgb(0xf2, 0xf2, 0xf2));
    let red = Stroke::new(2.4_f32, Color32::from_rgb(0xe6, 0x3b, 0x3b));
    for stroke in [white, red] {
        painter.line_segment([Pos2::new(center.x - r, center.y - r), Pos2::new(center.x + r, center.y + r)], stroke);
        painter.line_segment([Pos2::new(center.x + r, center.y - r), Pos2::new(center.x - r, center.y + r)], stroke);
    }
}

// ---------------------------------------------------------------------------
// 详细信息视图（虚拟滚动）
// ---------------------------------------------------------------------------

fn draw_details(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, _ctx: &egui::Context, search_mode: bool) {
    let idx = app.active;
    app.ensure_view(idx);
    let total_rows = app.tabs[idx].view.len();
    let sort = app.tabs[idx].sort;

    let pad_l = 10.0f32;
    let pad_r = 10.0f32;
    let avail_w = rect.width();
    let (date_w, type_w, size_w, loc_w) = if search_mode {
        (138.0, 108.0, 82.0, (avail_w * 0.25).clamp(150.0, 320.0))
    } else {
        (138.0, 128.0, 90.0, 0.0)
    };
    let name_w = (avail_w - pad_l - pad_r - date_w - type_w - size_w - loc_w).max(150.0);
    let x_name = rect.left() + pad_l;
    let x_date = x_name + name_w;
    let x_type = x_date + date_w;
    let x_size = x_type + type_w;
    let x_loc = x_size + size_w;

    // 表头
    let header_rect = Rect::from_min_size(rect.min, Vec2::new(avail_w, 30.0));
    let painter = ui.painter().clone();
    painter.rect_filled(header_rect, 0, theme::CONTENT_BG);

    let columns: [(&str, f32, f32, Option<SortKey>); 4] = [
        ("名称", x_name, name_w, Some(SortKey::Name)),
        ("修改日期", x_date, date_w, Some(SortKey::Modified)),
        ("类型", x_type, type_w, Some(SortKey::Type)),
        ("大小", x_size, size_w, Some(SortKey::Size)),
    ];
    for (col_index, (label, x, w, key)) in columns.iter().enumerate() {
        let cell = Rect::from_min_size(Pos2::new(*x, header_rect.top()), Vec2::new(*w, header_rect.height()));
        if let Some(key) = key {
            let resp = hit(ui, cell, ("detail-header", col_index), Sense::click());
            if resp.hovered() {
                painter.rect_filled(cell.shrink2(Vec2::new(1.0, 3.0)), CornerRadius::same(3), Color32::from_rgba_unmultiplied(255, 255, 255, 10));
            }
            if resp.clicked() {
                app.set_sort(*key);
            }
        }
        let active = sort.key == key.unwrap_or(SortKey::Name);
        let text_x = if col_index == 0 { *x + 28.0 } else { *x + 9.0 };
        let color = if active { theme::TEXT } else { theme::TEXT_SECONDARY };
        painter.text(Pos2::new(text_x, header_rect.center().y), Align2::LEFT_CENTER, *label, theme::font(12.0), color);
        if active {
            let label_w = label.chars().count() as f32 * 12.0;
            paint_glyph(
                &painter,
                Pos2::new(text_x + label_w + 9.0, header_rect.center().y),
                if sort.dir == crate::model::SortDir::Asc { glyph::CHEVRON_UP } else { glyph::CHEVRON_DOWN },
                7.0,
                theme::TEXT_SECONDARY,
            );
        }
        if col_index > 0 {
            painter.line_segment(
                [Pos2::new(*x, header_rect.top() + 6.0), Pos2::new(*x, header_rect.bottom() - 6.0)],
                Stroke::new(1.0_f32, theme::BORDER),
            );
        }
    }
    if search_mode {
        let cell = Rect::from_min_size(Pos2::new(x_loc, header_rect.top()), Vec2::new(loc_w, header_rect.height()));
        painter.line_segment(
            [Pos2::new(x_loc, header_rect.top() + 6.0), Pos2::new(x_loc, header_rect.bottom() - 6.0)],
            Stroke::new(1.0_f32, theme::BORDER),
        );
        let _ = cell;
        painter.text(
            Pos2::new(x_loc + 9.0, header_rect.center().y),
            Align2::LEFT_CENTER,
            "文件位置",
            theme::font(12.0),
            theme::TEXT_SECONDARY,
        );
    }

    let rows_rect = Rect::from_min_max(Pos2::new(rect.left(), header_rect.bottom()), rect.max);

    // 左键拖动框选：按下记起点，移动超过 4px 进入框选，松开结束。
    let (pressed, released, down, pointer, additive) = ui.input(|i| {
        (
            i.left_pressed,
            i.left_released,
            i.pointer.left_down,
            i.pointer.interact_pos(),
            i.modifiers.ctrl || i.modifiers.command,
        )
    });
    let band = app.rubber_update(rows_rect, pressed, released, down, pointer, additive);
    let rubber_suppress = app.rubber_suppress;
    let mut band_hits: Vec<std::path::PathBuf> = Vec::new();

    // 空白处点击取消选择、右键弹出背景菜单
    let bg_resp = ui.interact(rows_rect, ui.id().with(("details-bg", idx)), Sense::click());
    if bg_resp.secondary_clicked() && !rubber_suppress {
        let pos = ui.input(|i| i.pointer.interact_pos()).unwrap_or(rows_rect.center());
        app.clear_selection();
        app.open_menu(MenuKind::BackgroundContext, pos);
    } else if bg_resp.clicked() && !rubber_suppress {
        app.clear_selection();
    }

    // 需要时滚动到选中项
    let mut scroll = ScrollArea::vertical()
        .id_salt(("details-scroll", idx))
        .auto_shrink([false, false]);
    if app.tabs[idx].scroll_to_selected {
        let selected_path = app.tabs[idx].selected.iter().next().cloned();
        let selected_vi = selected_path.and_then(|path| {
            let tab = &app.tabs[idx];
            tab.view.iter().position(|&ei| tab.entries()[ei].path == path)
        });
        if let Some(vi) = selected_vi {
            let offset = (vi as f32 * DETAIL_ROW_H - rows_rect.height() * 0.4).max(0.0);
            scroll = scroll.vertical_scroll_offset(offset);
        }
        app.tabs[idx].scroll_to_selected = false;
    }

    ui.allocate_new_ui(UiBuilder::new().max_rect(rows_rect), |ui| {
        ui.set_clip_rect(rows_rect);
        scroll.show_rows(ui, DETAIL_ROW_H, total_rows, |ui, range| {
            let width = ui.available_width();
            for vi in range.clone() {
                // 克隆当前可见行的数据，避免与 app 其它字段的可变借用冲突
                let entry = {
                    let tab = &app.tabs[idx];
                    let Some(&ei) = tab.view.get(vi) else { continue };
                    tab.entries()[ei].clone()
                };
                let is_renaming = app.renaming.as_ref().map(|r| r.path == entry.path).unwrap_or(false);
                let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(width, DETAIL_ROW_H), Sense::click());
                // 右键按下立刻选中（不等松开），当帧即高亮并触发预览与状态栏。
                if !is_renaming {
                    let right_press_here = ui.input(|i| {
                        i.right_pressed && i.pointer.interact_pos().map(|p| row_rect.contains(p)).unwrap_or(false)
                    });
                    if right_press_here && !app.tabs[idx].selected.contains(&entry.path) {
                        app.select_only(vi);
                    }
                }
                let in_band = band.as_ref().map(|(r, _)| rects_overlap(r, &row_rect)).unwrap_or(false);
                if in_band {
                    band_hits.push(entry.path.clone());
                }
                let selected = app.tabs[idx].selected.contains(&entry.path) || in_band;
                let painter = ui.painter().clone();
                let row_painter = painter.with_clip_rect(Rect::from_min_max(row_rect.min, Pos2::new(rect.right(), row_rect.bottom())));

                if selected {
                    row_painter.rect_filled(row_rect, 0, theme::SELECTED);
                } else if resp.hovered() && !is_renaming {
                    row_painter.rect_filled(row_rect, 0, Color32::from_rgba_unmultiplied(255, 255, 255, 9));
                }

                // 图标
                let icon_rect = Rect::from_center_size(Pos2::new(x_name + 16.0, row_rect.center().y), Vec2::new(16.0, 16.0));
                paint_shell_icon(app, &row_painter, &entry.icon_key(), icon_rect);

                // 名称（或重命名输入框）
                let name_x = x_name + 30.0;
                if is_renaming {
                    let edit_rect = Rect::from_min_size(
                        Pos2::new(name_x - 4.0, row_rect.top() + 2.0),
                        Vec2::new((name_w - 34.0).max(80.0), DETAIL_ROW_H - 4.0),
                    );
                    let has_error = app.renaming.as_ref().and_then(|r| r.error.as_ref()).is_some();
                    row_painter.rect_filled(edit_rect, CornerRadius::same(2), theme::FIELD_BG);
                    row_painter.rect_stroke(
                        edit_rect,
                        CornerRadius::same(2),
                        Stroke::new(1.0_f32, if has_error { theme::DANGER } else { theme::ACCENT }),
                        StrokeKind::Inside,
                    );
                    let text = app.renaming.as_ref().map(|s| s.text.clone()).unwrap_or_default();
                    crate::platform::edit_begin(
                        crate::platform::EditKind::Rename,
                        edit_rect,
                        &text,
                        crate::platform::ui_scale(),
                    );
                } else {
                    let label = ellipsize(&row_painter, &entry.name, theme::font(13.0), name_w - 36.0);
                    row_painter.text(
                        Pos2::new(name_x, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        theme::font(13.0),
                        if entry.is_hidden { theme::TEXT_SECONDARY } else { theme::TEXT },
                    );
                }

                // 修改日期
                let date = format_time(entry.modified);
                let date_label = ellipsize(&row_painter, &date, theme::font(12.0), date_w - 14.0);
                row_painter.text(
                    Pos2::new(x_date + 9.0, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    date_label,
                    theme::font(12.0),
                    theme::TEXT_SECONDARY,
                );

                // 类型
                let type_name = entry.type_name();
                let type_label = ellipsize(&row_painter, &type_name, theme::font(12.0), type_w - 14.0);
                row_painter.text(
                    Pos2::new(x_type + 9.0, row_rect.center().y),
                    Align2::LEFT_CENTER,
                    type_label,
                    theme::font(12.0),
                    theme::TEXT_SECONDARY,
                );

                // 大小（仅文件显示）
                if matches!(entry.kind, crate::model::EntryKind::File) {
                    row_painter.text(
                        Pos2::new(x_size + size_w - 10.0, row_rect.center().y),
                        Align2::RIGHT_CENTER,
                        format_size(entry.size),
                        theme::font(12.0),
                        theme::TEXT_SECONDARY,
                    );
                }

                // 文件位置（搜索结果）
                if search_mode {
                    let parent = entry
                        .path
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let loc_label = ellipsize(&row_painter, &parent, theme::font(12.0), loc_w - 16.0);
                    row_painter.text(
                        Pos2::new(x_loc + 9.0, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        loc_label,
                        theme::font(12.0),
                        theme::TEXT_TERTIARY,
                    );
                }

                // 交互
                if !is_renaming && !rubber_suppress {
                    if resp.double_clicked() {
                        app.select_only(vi);
                        app.open_visible(vi);
                    } else if resp.clicked() {
                        let mods = ui.input(|i| i.modifiers);
                        if mods.shift {
                            app.select_range(vi);
                        } else if mods.ctrl || mods.command {
                            app.toggle_select(vi);
                        } else {
                            app.select_only(vi);
                        }
                    } else if resp.secondary_clicked() {
                        if !selected {
                            app.select_only(vi);
                        }
                        let pos = ui.input(|i| i.pointer.interact_pos()).unwrap_or(resp.rect.center());
                        app.open_menu(MenuKind::ItemContext, pos);
                    }
                }
            }
            if let Some((band_rect, base)) = &band {
                app.rubber_apply(base, &band_hits);
                paint_rubber_band(&ui.painter().clone(), *band_rect);
            }
            // 预取视口之后的图标，滚动时不出现占位方块。
            let warm_end = (range.end + 40).min(total_rows);
            for vi in range.end..warm_end {
                let key = {
                    let tab = &app.tabs[idx];
                    tab.view.get(vi).map(|&ei| tab.entries()[ei].icon_key())
                };
                if let Some(key) = key {
                    app.icons.prefetch(&key);
                }
            }
        });
    });
}

// ---------------------------------------------------------------------------
// 大图标视图（自定义虚拟滚动网格）
// ---------------------------------------------------------------------------

fn draw_grid(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, _ctx: &egui::Context) {
    let idx = app.active;
    app.ensure_view(idx);
    let total = app.tabs[idx].view.len();

    let pad_x = 14.0f32;
    let pad_y = 12.0f32;
    let tile_w = 112.0f32;
    let tile_h = 88.0f32;
    let gap = 4.0f32;
    let width = rect.width();
    let cols = (((width - pad_x * 2.0 + gap) / (tile_w + gap)).floor() as usize).max(1);
    let rows = total.div_ceil(cols);
    let row_h = tile_h + gap;
    let content_h = pad_y * 2.0 + rows as f32 * row_h;

    // 左键拖动框选
    let (pressed, released, down, pointer, additive) = ui.input(|i| {
        (
            i.left_pressed,
            i.left_released,
            i.pointer.left_down,
            i.pointer.interact_pos(),
            i.modifiers.ctrl || i.modifiers.command,
        )
    });
    let band = app.rubber_update(rect, pressed, released, down, pointer, additive);
    let rubber_suppress = app.rubber_suppress;
    let mut band_hits: Vec<std::path::PathBuf> = Vec::new();

    // 空白区域交互
    let bg_resp = ui.interact(rect, ui.id().with(("grid-bg", idx)), Sense::click());
    if bg_resp.secondary_clicked() && !rubber_suppress {
        let pos = ui.input(|i| i.pointer.interact_pos()).unwrap_or(rect.center());
        app.clear_selection();
        app.open_menu(MenuKind::BackgroundContext, pos);
    } else if bg_resp.clicked() && !rubber_suppress {
        app.clear_selection();
    }

    let mut scroll = ScrollArea::vertical()
        .id_salt(("grid-scroll", idx))
        .auto_shrink([false, false]);
    if app.tabs[idx].scroll_to_selected {
        let selected_path = app.tabs[idx].selected.iter().next().cloned();
        let selected_vi = selected_path.and_then(|path| {
            let tab = &app.tabs[idx];
            tab.view.iter().position(|&ei| tab.entries()[ei].path == path)
        });
        if let Some(vi) = selected_vi {
            let row = vi / cols;
            let offset = (pad_y + row as f32 * row_h - rect.height() * 0.4).max(0.0);
            scroll = scroll.vertical_scroll_offset(offset);
        }
        app.tabs[idx].scroll_to_selected = false;
    }

    ui.allocate_new_ui(UiBuilder::new().max_rect(rect), |ui| {
        ui.set_clip_rect(rect);
        scroll.show_viewport(ui, |ui, viewport| {
            let (content_rect, _) = ui.allocate_exact_size(Vec2::new(width, content_h), Sense::hover());
            let origin = content_rect.min;
            let clip = ui.clip_rect();
            let painter = ui.painter().with_clip_rect(clip);

            let first_row = ((viewport.min.y - pad_y).max(0.0) / row_h).floor() as usize;
            let last_row = (((viewport.max.y - pad_y).max(0.0) / row_h).ceil() as usize).min(rows.saturating_sub(1));
            if rows == 0 {
                return;
            }
            for row in first_row..=last_row {
                for col in 0..cols {
                    let vi = row * cols + col;
                    if vi >= total {
                        break;
                    }
                    let tile_rect = Rect::from_min_size(
                        Pos2::new(origin.x + pad_x + col as f32 * (tile_w + gap), origin.y + pad_y + row as f32 * row_h),
                        Vec2::new(tile_w, tile_h),
                    );
                    let entry = {
                        let tab = &app.tabs[idx];
                        let Some(&ei) = tab.view.get(vi) else { continue };
                        tab.entries()[ei].clone()
                    };
                    let is_renaming = app.renaming.as_ref().map(|r| r.path == entry.path).unwrap_or(false);
                    let resp = hit(ui, tile_rect, ("grid-tile", vi), Sense::click());
                    // 右键按下立刻选中（不等松开），当帧即高亮并触发预览与状态栏。
                    if !is_renaming {
                        let right_press_here = ui.input(|i| {
                            i.right_pressed && i.pointer.interact_pos().map(|p| tile_rect.contains(p)).unwrap_or(false)
                        });
                        if right_press_here && !app.tabs[idx].selected.contains(&entry.path) {
                            app.select_only(vi);
                        }
                    }
                    let in_band = band.as_ref().map(|(r, _)| rects_overlap(r, &tile_rect)).unwrap_or(false);
                    if in_band {
                        band_hits.push(entry.path.clone());
                    }
                    let selected = app.tabs[idx].selected.contains(&entry.path) || in_band;

                    if selected {
                        painter.rect_filled(tile_rect, CornerRadius::same(6), theme::SELECTED);
                    } else if resp.hovered() && !is_renaming {
                        painter.rect_filled(tile_rect, CornerRadius::same(6), Color32::from_rgba_unmultiplied(255, 255, 255, 10));
                    }

                    let icon_rect = Rect::from_center_size(Pos2::new(tile_rect.center().x, tile_rect.top() + 28.0), Vec2::new(32.0, 32.0));
                    paint_shell_icon(app, &painter, &entry.icon_key(), icon_rect);

                    if is_renaming {
                        let edit_rect = Rect::from_min_size(
                            Pos2::new(tile_rect.left() + 5.0, tile_rect.top() + 48.0),
                            Vec2::new(tile_w - 10.0, 24.0),
                        );
                        painter.rect_filled(edit_rect, CornerRadius::same(2), theme::FIELD_BG);
                        painter.rect_stroke(edit_rect, CornerRadius::same(2), Stroke::new(1.0_f32, theme::ACCENT), StrokeKind::Inside);
                        let text = app.renaming.as_ref().map(|s| s.text.clone()).unwrap_or_default();
                        crate::platform::edit_begin(
                            crate::platform::EditKind::Rename,
                            edit_rect,
                            &text,
                            crate::platform::ui_scale(),
                        );
                    } else {
                        let label = ellipsize(&painter, &entry.name, theme::font(12.0), tile_w - 12.0);
                        painter.text(
                            Pos2::new(tile_rect.center().x, tile_rect.top() + 60.0),
                            Align2::CENTER_CENTER,
                            label,
                            theme::font(12.0),
                            theme::TEXT,
                        );
                    }

                    if !is_renaming && !rubber_suppress {
                        if resp.double_clicked() {
                            app.select_only(vi);
                            app.open_visible(vi);
                        } else if resp.clicked() {
                            let mods = ui.input(|i| i.modifiers);
                            if mods.shift {
                                app.select_range(vi);
                            } else if mods.ctrl || mods.command {
                                app.toggle_select(vi);
                            } else {
                                app.select_only(vi);
                            }
                        } else if resp.secondary_clicked() {
                            if !selected {
                                app.select_only(vi);
                            }
                            let pos = ui.input(|i| i.pointer.interact_pos()).unwrap_or(tile_rect.center());
                            app.open_menu(MenuKind::ItemContext, pos);
                        }
                    }
                }
            }
            if let Some((band_rect, base)) = &band {
                app.rubber_apply(base, &band_hits);
                paint_rubber_band(&ui.painter().clone(), *band_rect);
            }
            // 预取视口之后几行的图标，滚动时不出现占位方块。
            let warm_start = (last_row + 1) * cols;
            let warm_end = ((last_row + 5) * cols).min(total);
            for vi in warm_start..warm_end {
                let key = {
                    let tab = &app.tabs[idx];
                    tab.view.get(vi).map(|&ei| tab.entries()[ei].icon_key())
                };
                if let Some(key) = key {
                    app.icons.prefetch(&key);
                }
            }
        });
    });
}

#[allow(dead_code)]
fn _font_hint(_: FontId) {}

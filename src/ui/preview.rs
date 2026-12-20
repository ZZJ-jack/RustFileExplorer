//! 右侧预览窗格：文件信息、图片预览、文本预览与驱动器摘要。

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Pos2, Rect, ScrollArea, Stroke, Ui, UiBuilder, Vec2,
};

use super::ellipsize;
use crate::app::{ExplorerApp, PreviewContent};
use crate::model::{format_capacity, format_size, format_time, EntryKind};
use crate::theme::{self, glyph};

pub(crate) fn draw_preview(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect, _ctx: &egui::Context) {
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 0, theme::PREVIEW_BG);
    let clip = painter.with_clip_rect(rect);

    let selected_count = app.tabs[app.active].selected.len();
    if selected_count == 0 {
        clip.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "选择要预览的文件。",
            theme::font(12.0),
            theme::TEXT_SECONDARY,
        );
        return;
    }
    if selected_count > 1 {
        clip.text(
            rect.center(),
            Align2::CENTER_CENTER,
            format!("已选择 {selected_count} 个项目"),
            theme::font(13.0),
            theme::TEXT,
        );
        return;
    }

    let Some(entry) = app.preview.entry.clone() else {
        clip.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "选择要预览的文件。",
            theme::font(12.0),
            theme::TEXT_SECONDARY,
        );
        return;
    };

    let pad = 16.0f32;
    let x = rect.left() + pad;
    let max_w = rect.width() - pad * 2.0;
    let mut y = rect.top() + 18.0;

    // 名称
    let name = ellipsize(&clip, &entry.name, theme::font(14.0), max_w);
    clip.text(Pos2::new(x, y), Align2::LEFT_TOP, name, theme::font(14.0), theme::TEXT);
    y += 26.0;

    // 类型 · 大小
    let mut meta = entry.type_name();
    if entry.kind == EntryKind::File {
        meta.push_str(" · ");
        meta.push_str(&format_size(entry.size));
    }
    clip.text(
        Pos2::new(x, y),
        Align2::LEFT_TOP,
        ellipsize(&clip, &meta, theme::font(12.0), max_w),
        theme::font(12.0),
        theme::TEXT_SECONDARY,
    );
    y += 21.0;

    if let Some(modified) = entry.modified {
        clip.text(
            Pos2::new(x, y),
            Align2::LEFT_TOP,
            format!("修改日期: {}", format_time(Some(modified))),
            theme::font(12.0),
            theme::TEXT_SECONDARY,
        );
        y += 21.0;
    }

    // 驱动器摘要
    if let Some(info) = &entry.drive {
        y += 4.0;
        clip.line_segment([Pos2::new(x, y), Pos2::new(x + max_w, y)], Stroke::new(1.0_f32, theme::DIVIDER));
        y += 16.0;
        if info.available && info.total > 0 {
            clip.text(Pos2::new(x, y), Align2::LEFT_TOP, "已使用空间", theme::font(12.0), theme::TEXT_SECONDARY);
            clip.text(
                Pos2::new(x + max_w, y),
                Align2::RIGHT_TOP,
                format!("{} / {}", format_capacity(info.used()), format_capacity(info.total)),
                theme::font(12.0),
                theme::TEXT,
            );
            y += 24.0;
            let bar = Rect::from_min_size(Pos2::new(x, y), Vec2::new(max_w, 8.0));
            clip.rect_filled(bar, CornerRadius::same(4), theme::DRIVE_TRACK_DARK);
            let used_w = (max_w * info.used_fraction()).max(if info.used() > 0 { 4.0 } else { 0.0 });
            if used_w > 0.0 {
                clip.rect_filled(
                    Rect::from_min_size(bar.min, Vec2::new(used_w.min(max_w), 8.0)),
                    CornerRadius::same(4),
                    theme::DRIVE_USED,
                );
            }
            y += 24.0;
            clip.text(
                Pos2::new(x, y),
                Align2::LEFT_TOP,
                format!("{} 可用", format_capacity(info.free)),
                theme::font(12.0),
                theme::TEXT_SECONDARY,
            );
            y += 22.0;
            clip.text(
                Pos2::new(x, y),
                Align2::LEFT_TOP,
                format!("文件系统: {}", if info.filesystem.is_empty() { "未知" } else { &info.filesystem }),
                theme::font(12.0),
                theme::TEXT_SECONDARY,
            );
        } else {
            clip.text(
                Pos2::new(x, y),
                Align2::LEFT_TOP,
                "位置不可用",
                theme::font(13.0),
                theme::DANGER,
            );
            y += 24.0;
            let note = "无法访问此网络位置。请检查网络连接，或在“此电脑”中重新映射该驱动器。";
            let galley = clip.layout(note.to_owned(), theme::font(12.0), theme::TEXT_SECONDARY, max_w);
            clip.galley(Pos2::new(x, y), galley, theme::TEXT_SECONDARY);
        }
        return;
    }

    // 位置
    let parent = entry
        .path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !parent.is_empty() {
        let galley = clip.layout(format!("位置: {parent}"), theme::font(12.0), theme::TEXT_SECONDARY, max_w);
        clip.galley(Pos2::new(x, y), galley.clone(), theme::TEXT_SECONDARY);
        y += galley.size().y + 8.0;
    }

    // 文件夹只显示信息，不加载内容
    if entry.is_dir() {
        return;
    }

    y += 6.0;
    clip.line_segment([Pos2::new(x, y), Pos2::new(x + max_w, y)], Stroke::new(1.0_f32, theme::DIVIDER));
    y += 12.0;

    let area = Rect::from_min_max(Pos2::new(x, y), Pos2::new(x + max_w, rect.bottom() - pad));
    if area.height() < 40.0 {
        return;
    }

    match &app.preview.content {
        PreviewContent::None => {}
        PreviewContent::Loading => {
            clip.text(
                area.center(),
                Align2::CENTER_CENTER,
                "正在加载预览…",
                theme::font(12.0),
                theme::TEXT_SECONDARY,
            );
        }
        PreviewContent::Image { texture, dimensions } => {
            let tex_size = texture.size_vec2();
            if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
                return;
            }
            let reserve = 26.0;
            let fit_w = area.width();
            let fit_h = (area.height() - reserve).max(40.0);
            let scale = (fit_w / tex_size.x).min(fit_h / tex_size.y).min(1.0);
            let size = tex_size * scale;
            let img_rect = Rect::from_min_size(
                Pos2::new(area.center().x - size.x * 0.5, area.top() + (fit_h - size.y).max(0.0) * 0.25),
                size,
            );
            let img_painter = clip.with_clip_rect(area);
            img_painter.image(
                texture.id(),
                img_rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            img_painter.text(
                Pos2::new(area.center().x, img_rect.bottom() + 14.0),
                Align2::CENTER_CENTER,
                format!("{} × {} 像素", dimensions[0], dimensions[1]),
                theme::font(12.0),
                theme::TEXT_TERTIARY,
            );
        }
        PreviewContent::Text(text) => {
            let text = text.clone();
            ui.allocate_new_ui(UiBuilder::new().max_rect(area), |ui| {
                ui.set_clip_rect(area);
                ScrollArea::vertical()
                    .id_salt("preview-text-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(area.width() - 6.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(text)
                                    .font(theme::font(12.0))
                                    .color(theme::TEXT_SECONDARY),
                            )
                            .wrap(),
                        );
                    });
            });
        }
        PreviewContent::Unsupported(message) => {
            draw_centered_note(&clip, area, glyph::INFO, message);
        }
        PreviewContent::Error(message) => {
            draw_centered_note(&clip, area, glyph::WARNING, message);
        }
    }
}

fn draw_centered_note(painter: &egui::Painter, area: Rect, glyph_str: &str, message: &str) {
    let cy = area.top() + area.height() * 0.34;
    painter.text(
        Pos2::new(area.center().x, cy - 24.0),
        Align2::CENTER_CENTER,
        glyph_str,
        theme::icon_font(24.0),
        theme::TEXT_TERTIARY,
    );
    let galley = painter.layout(message.to_owned(), theme::font(12.0), theme::TEXT_SECONDARY, area.width());
    painter.galley(
        Pos2::new(area.center().x - galley.size().x * 0.5, cy),
        galley,
        theme::TEXT_SECONDARY,
    );
}

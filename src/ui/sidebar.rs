//! 左侧导航窗格：主文件夹、图库、固定文件夹、此电脑（含驱动器）与网络。

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Response, ScrollArea, Sense, Ui, UiBuilder, Vec2};

use super::{ellipsize, hit, paint_glyph, paint_shell_icon};
use crate::app::ExplorerApp;
use crate::model::{IconKey, KnownIcon, Location};
use crate::theme::{self, glyph};

const ROW_H: f32 = 30.0;

pub(crate) fn draw_sidebar(app: &mut ExplorerApp, ui: &mut Ui, rect: Rect) {
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 0, theme::SIDEBAR_BG);
    let inner = rect.shrink2(Vec2::new(0.0, 6.0));
    ui.allocate_new_ui(UiBuilder::new().max_rect(inner), |ui| {
        ui.set_clip_rect(inner);
        ScrollArea::vertical()
            .id_salt("sidebar-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let width = ui.available_width();

                // 顶部：主文件夹、图库
                let home = Location::Home;
                let gallery = Location::Gallery;
                if sidebar_item(
                    ui,
                    app,
                    width,
                    RowSpec {
                        label: "主文件夹",
                        icon: IconKey::Path(app.paths.profile.clone()),
                        selected: app.tabs[app.active].location == home,
                        indent: 16.0,
                        chevron: None,
                        pinned: false,
                    },
                )
                .clicked()
                {
                    app.navigate(home);
                }
                if sidebar_item(
                    ui,
                    app,
                    width,
                    RowSpec {
                        label: "图库",
                        icon: IconKey::Path(app.paths.pictures.clone()),
                        selected: app.tabs[app.active].location == gallery,
                        indent: 16.0,
                        chevron: None,
                        pinned: false,
                    },
                )
                .clicked()
                {
                    app.navigate(gallery);
                }

                divider(ui, width);

                // 固定文件夹
                let pinned_items: [(&str, std::path::PathBuf); 6] = [
                    ("桌面", app.paths.desktop.clone()),
                    ("下载", app.paths.downloads.clone()),
                    ("文档", app.paths.documents.clone()),
                    ("图片", app.paths.pictures.clone()),
                    ("音乐", app.paths.music.clone()),
                    ("视频", app.paths.videos.clone()),
                ];
                for (label, path) in pinned_items {
                    let location = Location::Folder(path.clone());
                    let selected = app.tabs[app.active].location == location;
                    if sidebar_item(
                        ui,
                        app,
                        width,
                        RowSpec {
                            label,
                            icon: IconKey::Path(path),
                            selected,
                            indent: 16.0,
                            chevron: None,
                            pinned: true,
                        },
                    )
                    .clicked()
                    {
                        app.navigate(location);
                    }
                }

                divider(ui, width);

                // 此电脑（可展开 / 折叠）
                let this_pc = Location::ThisPC;
                let expanded = app.sidebar_expanded;
                let row = sidebar_item(
                    ui,
                    app,
                    width,
                    RowSpec {
                        label: "此电脑",
                        icon: IconKey::Known(KnownIcon::ThisPc),
                        selected: app.tabs[app.active].location == this_pc,
                        indent: 26.0,
                        chevron: Some(expanded),
                        pinned: false,
                    },
                );
                // 点击左侧小箭头仅切换展开状态
                let row_rect = row.rect;
                let chevron_rect = Rect::from_center_size(Pos2::new(row_rect.left() + 18.0, row_rect.center().y), Vec2::new(22.0, 24.0));
                let chevron_resp = hit(ui, chevron_rect, "side-this-pc-chevron", Sense::click());
                if chevron_resp.clicked() {
                    app.sidebar_expanded = !expanded;
                } else if row.clicked() {
                    app.navigate(this_pc);
                }

                if expanded {
                    let drives = app.drives.clone();
                    for (index, drive) in drives.iter().enumerate() {
                        let Some(info) = &drive.drive else {
                            continue;
                        };
                        let location = Location::Folder(drive.path.clone());
                        let selected = app.tabs[app.active]
                            .location
                            .folder()
                            .map(|p| p.to_string_lossy().eq_ignore_ascii_case(&drive.path.to_string_lossy()))
                            .unwrap_or(false);
                        let resp = sidebar_item(
                            ui,
                            app,
                            width,
                            RowSpec {
                                label: &info.display_name(),
                                icon: drive.icon_key(),
                                selected,
                                indent: 40.0,
                                chevron: None,
                                pinned: false,
                            },
                        );
                        let _ = index;
                        if resp.clicked() {
                            app.navigate(location);
                        }
                    }
                }

                // 网络
                let network = Location::Network;
                if sidebar_item(
                    ui,
                    app,
                    width,
                    RowSpec {
                        label: "网络",
                        icon: IconKey::Known(KnownIcon::Network),
                        selected: app.tabs[app.active].location == network,
                        indent: 26.0,
                        chevron: Some(false),
                        pinned: false,
                    },
                )
                .clicked()
                {
                    app.navigate(network);
                }

                ui.allocate_space(Vec2::new(width, 10.0));
            });
    });
}

struct RowSpec<'a> {
    label: &'a str,
    icon: IconKey,
    selected: bool,
    indent: f32,
    chevron: Option<bool>,
    pinned: bool,
}

fn sidebar_item(ui: &mut Ui, app: &mut ExplorerApp, width: f32, spec: RowSpec<'_>) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::click());
    let row_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 4.0, rect.top() + 1.0),
        Vec2::new(rect.width() - 8.0, ROW_H - 2.0),
    );
    let painter = ui.painter().clone();

    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if spec.selected {
        painter.rect_filled(row_rect, CornerRadius::same(4), theme::SELECTED);
    } else if response.hovered() {
        painter.rect_filled(row_rect, CornerRadius::same(4), Color32::from_rgba_unmultiplied(255, 255, 255, 14));
    }

    let cy = row_rect.center().y;
    let icon_x = row_rect.left() + spec.indent;
    let icon_rect = Rect::from_center_size(Pos2::new(icon_x + 8.0, cy), Vec2::new(16.0, 16.0));
    paint_shell_icon(app, &painter, &spec.icon, icon_rect);

    if let Some(expanded) = spec.chevron {
        // 折叠箭头画在图标左侧
        let chevron_x = row_rect.left() + 12.0;
        paint_glyph(
            &painter,
            Pos2::new(chevron_x, cy),
            if expanded { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT },
            8.0,
            theme::TEXT_SECONDARY,
        );
    }

    let text_x = icon_rect.right() + 8.0;
    let text_right = if spec.pinned { row_rect.right() - 30.0 } else { row_rect.right() - 8.0 };
    let label = ellipsize(&painter, spec.label, theme::font(13.0), text_right - text_x);
    painter.text(
        Pos2::new(text_x, cy),
        Align2::LEFT_CENTER,
        label,
        theme::font(13.0),
        theme::TEXT,
    );

    if spec.pinned {
        paint_glyph(
            &painter,
            Pos2::new(row_rect.right() - 16.0, cy),
            glyph::PIN,
            11.0,
            if response.hovered() { theme::TEXT_SECONDARY } else { theme::TEXT_TERTIARY },
        );
    }
    response
}

fn divider(ui: &mut Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 13.0), Sense::hover());
    let painter = ui.painter();
    painter.line_segment(
        [
            Pos2::new(rect.left() + 16.0, rect.center().y),
            Pos2::new(rect.right() - 16.0, rect.center().y),
        ],
        egui::Stroke::new(1.0_f32, theme::DIVIDER),
    );
}

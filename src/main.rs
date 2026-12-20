//! RustFileExplorer 入口：配置无边框窗口并启动 egui 应用。
//!
//! 默认使用 wgpu + DirectX 12 进行 GPU 硬件加速渲染；如果当前会话无法创建
//! DX12 设备（例如某些远程桌面或虚拟机环境），会自动回退到 OpenGL 渲染。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod everything;
mod icons;
mod model;
mod ops;
mod scanner;
mod shell;
mod theme;
mod ui;

use std::sync::Arc;

use eframe::egui;

fn run(renderer: eframe::Renderer, cli: &app::CliOptions) -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("RustFileExplorer")
        .with_inner_size([cli.width, cli.height])
        .with_min_inner_size([900.0, 560.0])
        .with_decorations(false)
        .with_resizable(true)
        .with_icon(Arc::new(theme::app_icon()));

    let options = eframe::NativeOptions {
        viewport,
        renderer,
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "RustFileExplorer",
        options,
        Box::new(|cc| Ok(Box::new(app::ExplorerApp::new(cc)))),
    )
}

fn main() -> eframe::Result<()> {
    let cli = app::CliOptions::parse();
    match run(eframe::Renderer::Wgpu, &cli) {
        Ok(()) => Ok(()),
        Err(error) => {
            // 非 Windows 子系统（调试版）下可看到回退原因。
            eprintln!("DirectX 12 初始化失败：{error}，尝试使用 OpenGL 渲染。");
            run(eframe::Renderer::Glow, &cli)
        }
    }
}

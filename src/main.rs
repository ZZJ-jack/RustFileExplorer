//! RustFileExplorer 入口：配置无边框窗口并启动 egui 应用。
//!
//! 默认使用 OpenGL（Glow）后端进行 GPU 渲染：wgpu 的 DX12 后端在本机 AMD
//! 核显上仅驱动/分配器层就会额外占用约 240 MB 内存，而 egui 的 2D 自绘界面
//! 在 OpenGL 下已经足够流畅、常驻内存低得多。如需 DX12，可设置环境变量
//! `RFE_RENDERER=wgpu`；任一后端初始化失败时会自动回退到另一个后端。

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

    // wgpu 的 DX12 后端默认采用 MemoryHints::Performance，gpu-allocator 会一次性
    // 预留 256 MiB 显存块 + 64 MiB 主机内存块，即使只渲染一张小界面也会占用
    // 三百多 MB 内存。改用 MemoryUsage（8 MiB / 4 MiB 小块）可把 wgpu 基线
    // 降低约 120 MB，界面性能几乎没有可感知差异。
    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        let base_descriptor = setup.device_descriptor.clone();
        setup.device_descriptor = Arc::new(move |adapter| {
            let mut descriptor = base_descriptor(adapter);
            descriptor.memory_hints = wgpu::MemoryHints::MemoryUsage;
            descriptor
        });
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer,
        wgpu_options,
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
    let prefer_wgpu = std::env::var("RFE_RENDERER")
        .map(|value| value.eq_ignore_ascii_case("wgpu"))
        .unwrap_or(false);
    if prefer_wgpu {
        return match run(eframe::Renderer::Wgpu, &cli) {
            Ok(()) => Ok(()),
            Err(error) => {
                // 非 Windows 子系统（调试版）下可看到回退原因。
                eprintln!("DirectX 12 初始化失败：{error}，尝试使用 OpenGL 渲染。");
                run(eframe::Renderer::Glow, &cli)
            }
        };
    }
    match run(eframe::Renderer::Glow, &cli) {
        Ok(()) => Ok(()),
        Err(error) => {
            eprintln!("OpenGL 初始化失败：{error}，尝试使用 DirectX 12 渲染。");
            run(eframe::Renderer::Wgpu, &cli)
        }
    }
}

//! RustFileExplorer 入口：Win32 窗体 + Direct2D/DirectWrite 事件驱动渲染。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod egui;
mod everything;
mod icons;
mod model;
mod ops;
mod platform;
mod scanner;
mod shell;
mod theme;
mod ui;

pub const WM_REPAINT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

fn main() {
    let cli = app::CliOptions::parse();
    if let Err(error) = platform::run(cli) {
        eprintln!("RustFileExplorer 启动失败：{error}");
        std::process::exit(1);
    }
}

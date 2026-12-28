//! SRDBG - 跨平台 Rust 串口调试助手程序入口。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod fonts;
mod model;
mod serial_worker;

use app::SerialDebugApp;

fn main() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SRDBG - 跨平台串口调试助手")
            .with_inner_size([1180.0, 740.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "srdbg",
        native_options,
        Box::new(|cc| Ok(Box::new(SerialDebugApp::new(cc)))),
    )
}

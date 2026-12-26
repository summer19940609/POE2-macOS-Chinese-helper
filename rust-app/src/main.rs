mod backend;
mod campaign;
mod config;
mod filters;
mod ini;
mod ooz;
mod opencc_t2s;
mod patcher;
mod poe_bundle;
mod ui;
mod uimerge;
mod updater;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("流放之路 2 汉化助手")
            .with_inner_size([1000.0, 672.0])
            .with_min_inner_size([920.0, 610.0]),
        ..Default::default()
    };
    eframe::run_native(
        "流放之路 2 汉化助手",
        options,
        Box::new(|cc| Ok(Box::new(ui::HelperApp::new(cc)))),
    )
}

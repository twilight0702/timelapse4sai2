#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "../gui/mod.rs"]
mod gui;

fn main() -> eframe::Result {
    eframe::run_native(
        gui::APP_NAME,
        eframe::NativeOptions {
            viewport: eframe::egui::ViewportBuilder::default()
                .with_title(gui::APP_NAME)
                .with_decorations(true)
                .with_inner_size([560.0, 720.0])
                .with_min_inner_size([440.0, 480.0]),
            ..Default::default()
        },
        Box::new(|cc| {
            let result = timelapse4sai2::config::Preferences::load()
                .map_err(|e| e.to_string())
                .and_then(|prefs| gui::app::App::new(cc, prefs));
            match result {
                Ok(app) => Ok(Box::new(app)),
                Err(e) => {
                    rfd::MessageDialog::new()
                        .set_title("配置读取失败")
                        .set_description(&e)
                        .show();
                    Err(e.into())
                }
            }
        }),
    )
}

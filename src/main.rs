// No console window behind the app on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use greenline::{app, instance, system};

fn main() -> eframe::Result {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let new_window = instance::new_window_requested(&args);
    let paths: Vec<std::path::PathBuf> = args.iter().filter(|a| *a != "--new-window").map(|a| instance::absolute(std::path::Path::new(a))).collect();
    // A window already running takes the files (in new tabs) and comes to the front.
    let server = match instance::launch(&paths, new_window) {
        instance::Launch::Sent => return Ok(()),
        instance::Launch::First(s) => Some(s),
        instance::Launch::Alone => None,
    };
    system::watch();
    let mut paths = paths.into_iter();
    let path = paths.next();
    let more: Vec<_> = paths.collect();
    let icon = egui::IconData { rgba: include_bytes!("../assets/icon128.rgba").to_vec(), width: 128, height: 128 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Greenline")
            .with_app_id("greenline")
            .with_icon(icon)
            .with_inner_size([1400.0, 950.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    let r = eframe::run_native(
        "Greenline",
        options,
        Box::new(move |cc| {
            if let Some(s) = server {
                s.serve_window(cc.egui_ctx.clone());
            }
            // Further files on the command line open in tabs beside the first.
            if !more.is_empty() {
                let _ = instance::hand_to_window(more);
            }
            Ok(Box::new(app::App::new(cc, path)))
        }),
    );
    instance::closing();
    r
}

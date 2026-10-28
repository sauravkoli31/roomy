// Windows: release builds are GUI apps, so no console window opens alongside them.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backend;
mod ui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Roomy")
            // Linux: the Wayland app_id / X11 WM_CLASS, matching the .desktop file's name.
            .with_app_id("roomy")
            // Dock and taskbar icon when the binary runs outside an app bundle.
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icons/hicolor/256x256/apps/roomy.png")).unwrap_or_default())
            .with_inner_size([1320.0, 860.0])
            .with_min_inner_size([1000.0, 600.0])
            .with_drag_and_drop(true)
            // macOS: draw our toolbar under the traffic lights, like a native unified toolbar.
            .with_fullsize_content_view(true)
            .with_title_shown(false)
            .with_titlebar_shown(false),
        multisampling: 4,
        ..Default::default()
    };
    // Optional: start scanning a path passed on the command line.
    let initial = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    eframe::run_native("Roomy", options, Box::new(move |cc| Ok(Box::new(ui::app::App::new(cc, initial)))))
}

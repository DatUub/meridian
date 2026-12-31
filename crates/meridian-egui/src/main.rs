#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod data;
mod frames;
mod macabre;
mod theme;
mod views;
mod vr;
mod widgets;

fn main() -> eframe::Result<()> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../src-tauri/icons/icon.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_title("Macabre Bench Tool")
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([1040.0, 680.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Macabre Bench Tool",
        options,
        Box::new(|cc| Ok(Box::new(app::MeridianApp::new(cc)))),
    )
}

#[cfg(all(test, windows))]
#[test]
fn native_windows_build_has_a_complete_runner_bundle() {
    let test = std::env::current_exe().unwrap();
    let runner = test
        .ancestors()
        .find(|p| {
            p.file_name()
                .is_some_and(|name| name == "build" || name == "deps")
        })
        .unwrap()
        .parent()
        .unwrap()
        .join("runner");
    for name in [
        "meridian-runner.exe",
        "runner_camera.dll",
        "tools/PresentMon.exe",
        "routes/meridian-kit.json",
    ] {
        let file = runner.join(name);
        assert!(file.is_file(), "Missing {}", file.display());
    }
}

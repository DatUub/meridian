#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod data;
mod frames;
mod theme;
mod views;
mod vr;
mod widgets;

fn main() -> eframe::Result<()> {
    #[cfg(windows)]
    unsafe {
        #[link(name = "kernel32")]
        extern "system" {
            fn SetDefaultDllDirectories(flags: u32) -> i32;
        }
        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Meridian")
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([1040.0, 680.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Meridian",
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
        "routes/meridian-city.json",
    ] {
        let file = runner.join(name);
        assert!(file.is_file(), "Missing {}", file.display());
    }
}

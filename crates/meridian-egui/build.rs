//! Mirror tools/package.py's runner bundle beside the native Windows executable.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn stage(src: &Path, dest: &Path) {
    println!("cargo:rerun-if-changed={}", src.display());
    println!("cargo:rerun-if-changed={}", dest.display());
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    if fs::read(dest).ok()
        != Some(fs::read(src).unwrap_or_else(|e| panic!("{}: {e}", src.display())))
    {
        fs::copy(src, dest).unwrap_or_else(|e| panic!("{}: {e}", dest.display()));
    }
}

/// The flags for the runner's own build when the app is built with `--remap-path-prefix`, else none. The app's flags
/// would replace the runner's, which ask for the static C runtime. Without them the runner carries the folders of
/// this PC, and `tools/package.py` refuses it. So only what hides the folders goes along.
fn runner_flags(app: &str) -> Option<String> {
    let mut flags = vec!["-Ctarget-feature=+crt-static".to_string()];
    let mut given = app.split('\x1f');
    while let Some(flag) = given.next() {
        if flag == "--remap-path-prefix" {
            flags.extend(given.next().map(|what| format!("--remap-path-prefix={what}")));
        } else if flag.starts_with("--remap-path-prefix=") {
            flags.push(flag.to_string());
        }
    }
    (flags.len() > 1).then(|| flags.join("\x1f"))
}

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    // Native file dialogs link against the version 6 common controls.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rerun-if-changed=app.manifest");
        println!(
            "cargo:rustc-link-arg=/MANIFESTINPUT:{}/app.manifest",
            env!("CARGO_MANIFEST_DIR")
        );
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    // What Explorer, the taskbar and the Task Manager show of the program.
    let icon = root.join("src-tauri/icons/icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    tauri_winres::WindowsResource::new()
        .set_icon(icon.to_str().unwrap())
        .set("ProductName", "Macabre Bench Tool")
        .set("FileDescription", "Macabre Bench Tool")
        .compile()
        .expect("the program's icon and name");
    let runner = root.join("runner");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let bundle = out
        .ancestors()
        .find(|p| p.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
        .expect("Cargo profile directory above build/")
        .join("runner");
    for file in [
        "src",
        "routes",
        "Cargo.toml",
        "Cargo.lock",
        ".cargo/config.toml",
    ] {
        println!("cargo:rerun-if-changed={}", runner.join(file).display());
    }
    println!("cargo:rerun-if-env-changed=CARGO_ENCODED_RUSTFLAGS");
    println!("cargo:rerun-if-env-changed=RUSTFLAGS");
    // The runner is a standalone workspace with its own static CRT configuration.
    // Keep it optimized even for a debug frontend, as in the shipping package.
    let target = env::var("TARGET").unwrap();
    let mut cargo = Command::new(env::var_os("CARGO").unwrap());
    cargo
        .current_dir(&runner)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTFLAGS")
        .args([
            "build",
            "--locked",
            "--release",
            "--lib",
            "--bin",
            "meridian-runner",
            "--target-dir",
            "target",
        ]);
    if let Some(flags) = runner_flags(&env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default()) {
        cargo.env("CARGO_ENCODED_RUSTFLAGS", flags);
    }
    let mut artifacts = runner.join("target");
    if target != env::var("HOST").unwrap() {
        cargo.args(["--target", &target]);
        artifacts.push(target);
    }
    assert!(
        cargo.status().expect("start runner build").success(),
        "runner build failed"
    );
    for name in ["meridian-runner.exe", "runner_camera.dll"] {
        stage(&artifacts.join("release").join(name), &bundle.join(name));
    }
    for name in ["LICENSE", "CREDITS.md", "SOURCES.md"] {
        stage(&runner.join(name), &bundle.join(name));
    }
    for entry in fs::read_dir(runner.join("routes")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.ends_with(".json") && !matches!(name, "meridian-riot.json" | "riot-shootout.json") {
            stage(&path, &bundle.join("routes").join(name));
        }
    }
    for name in ["PresentMon.exe", "PresentMon-LICENSE.txt"] {
        stage(
            &root.join("assets/activity-kit/tools").join(name),
            &bundle.join("tools").join(name),
        );
    }
}

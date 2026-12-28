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

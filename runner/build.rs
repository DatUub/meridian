// SPDX-License-Identifier: GPL-3.0-only
fn main() {
    // No rerun-if-env-changed for MERIDIAN_RUNNER_DLL_SHA256: that would build the DLL again, and its SHA-256 would
    // be another one. Cargo sees by itself that the program reads the variable.
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rerun-if-changed=app.manifest");
        println!("cargo:rustc-link-arg-bin=meridian-runner=/DEPENDENTLOADFLAG:0x800");
        println!("cargo:rustc-link-arg-bin=meridian-runner=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=meridian-runner=/MANIFESTINPUT:{}/app.manifest",
            env!("CARGO_MANIFEST_DIR")
        );
    }
}

// SPDX-License-Identifier: GPL-3.0-only
fn main() {
    println!("cargo:rerun-if-env-changed=MERIDIAN_RUNNER_DLL_SHA256");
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

// SPDX-License-Identifier: GPL-3.0-only
//! The runner's program. See `starter::main`.

fn main() {
    #[cfg(windows)]
    unsafe {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetDefaultDllDirectories(flags: u32) -> i32;
        }
        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    if let Some(sha256) = option_env!("MERIDIAN_RUNNER_DLL_SHA256") {
        let _ = runner_camera::starter::game::BUILT_WITH.set(sha256);
    }
    std::process::exit(runner_camera::starter::main());
}

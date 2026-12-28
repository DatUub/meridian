// SPDX-License-Identifier: GPL-3.0-only
//! The part of PengVIn's Native Linux Mod ABI v1 that this plugin uses.
//!
//! Verified against PengVIn upstream `868b0c824a88fde6517187d9b02a0397a2e3ffbc`,
//! `crates/pengvin-mod/include/pengvin_mod.h` (ABI minor 9, `sizeof(pengvin_host_api_t) ==
//! 1752`) and the layout assertions in `crates/pengvin-mod/src/lib.rs`.
//!
//! `HostApi` below is deliberately only the frozen prefix through `natives` (248 bytes):
//! the header allows a mod to require `host->size >= offsetof(pengvin_host_api_t, first
//! unused field)`, and the first field this plugin does not use is `memory` at offset 248.
//! Nothing after `natives` is ever read or called. In particular this plugin never touches
//! the memory, hooks, detours, regions or code tables.
//!
//! The original reference header was also read from
//! `d1ll3x3/Topper-Trainer` `port/include/pengvin_mod.h` (commit
//! `2d1d15bce89c1ff87d1f2207c2278c35cc4979fe`), which describes the same v1 prefix.

use std::ffi::c_void;

/// Frozen major ABI version checked in `pengvin_mod_entry`.
pub const ABI_VERSION: u32 = 1;

/// Newest minor the upstream header describes at the commit above. Kept for the report;
/// this plugin only needs the v1.0 prefix and declares `abi = "1.0"` in `mod.toml`.
pub const ABI_MINOR_UPSTREAM: u32 = 9;

/// Symbol the host looks up with `dlsym`.
pub const ENTRY_SYMBOL: &str = "pengvin_mod_entry";

pub const LOG_ERROR: u8 = 0;
pub const LOG_WARN: u8 = 1;
pub const LOG_INFO: u8 = 2;
pub const LOG_DEBUG: u8 = 3;

/// Borrowed UTF-8 view: pointer plus length, no trailing NUL required.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Utf8 {
    pub data: *const u8,
    pub len: usize,
}

impl Utf8 {
    pub const fn empty() -> Self {
        Self { data: std::ptr::null(), len: 0 }
    }

    pub fn new(text: &str) -> Self {
        Self { data: text.as_ptr(), len: text.len() }
    }

    /// Reads the view as a UTF-8 string, borrowing it only for this call.
    ///
    /// # Safety
    /// The host must have supplied a readable `data` pointer for `len` bytes.
    pub unsafe fn text(&self) -> Option<&str> {
        if self.len == 0 {
            return Some("");
        }
        if self.data.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(self.data, self.len) };
        std::str::from_utf8(bytes).ok()
    }
}

impl Default for Utf8 {
    fn default() -> Self {
        Self::empty()
    }
}

/// `pengvin_natives_api_t`: the only service table used by this plugin.
///
/// Options are ABI-identical to C function pointers, but make a null entry fail cleanly
/// instead of becoming an invalid call.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NativesApi {
    /// Resolves a native name such as `"CAMERA::SET_CAM_PARAMS"` to its 64-bit hash.
    pub resolve: Option<unsafe extern "C" fn(Utf8) -> u64>,
    /// Whether a verified handler exists for `hash` in the live title image.
    pub exists: Option<unsafe extern "C" fn(u64) -> bool>,
    /// Invokes a native on the title's script thread (up to 32 argument cells, 16 result cells).
    pub invoke: Option<
        unsafe extern "C" fn(
            hash: u64,
            args: *const u64,
            arg_count: usize,
            results: *mut u64,
            result_cap: usize,
        ) -> bool,
    >,
    /// Whether the calling thread is the title's script tick thread.
    pub on_script_thread: Option<unsafe extern "C" fn() -> bool>,
    /// Active title script thread pointer, or 0 outside a tick. Never called by this plugin.
    pub script_thread: Option<unsafe extern "C" fn() -> usize>,
}

/// Opaque 16-byte prefix of `pengvin_actions_api_t`; not used.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ActionsApi {
    pub ctx: usize,
    pub register_action: Option<unsafe extern "C" fn()>,
}

/// Opaque 112-byte prefix of `pengvin_config_api_t`; not used.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ConfigApi {
    pub fields: [usize; 14],
}

/// First 248 bytes of `pengvin_host_api_t`, through `natives`.
///
/// Offsets are pinned by tests: natives at 208, end at 248 (the offset of `memory` in the
/// full v1.9 table). `active` callbacks are stored in `ModCallbacks`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HostApi {
    pub abi_version: u32,
    pub size: u32,
    pub title_base: usize,
    pub title_image_size: u32,
    pub title_timestamp: u32,
    pub mod_id: Utf8,
    pub data_dir: Utf8,
    pub ctx: usize,
    pub log: Option<unsafe extern "C" fn(usize, u8, Utf8)>,
    pub toast: Option<unsafe extern "C" fn(usize, Utf8, u32)>,
    pub actions: ActionsApi,
    pub config: ConfigApi,
    pub natives: NativesApi,
}

/// `pengvin_mod_callbacks_t`, 64 bytes. The host zeroes it and sets `size` before entry.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModCallbacks {
    pub size: u32,
    pub user: usize,
    pub tick: Option<unsafe extern "C" fn(usize, u32, f64, bool)>,
    pub overlay: Option<unsafe extern "C" fn(usize, *const c_void)>,
    pub on_key: Option<unsafe extern "C" fn(usize, u8, bool, u16, u8) -> bool>,
    pub on_mouse: Option<unsafe extern "C" fn(usize, u8, i32, i32, i32) -> bool>,
    pub on_gamepad: Option<unsafe extern "C" fn(usize, u32, bool, *mut c_void) -> u32>,
    pub shutdown: Option<unsafe extern "C" fn(usize)>,
}

impl Default for ModCallbacks {
    fn default() -> Self {
        Self {
            size: std::mem::size_of::<Self>() as u32,
            user: 0,
            tick: None,
            overlay: None,
            on_key: None,
            on_mouse: None,
            on_gamepad: None,
            shutdown: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    #[test]
    fn abi_prefix_matches_upstream_v1_layout() {
        assert_eq!(ABI_VERSION, 1);
        assert_eq!(ABI_MINOR_UPSTREAM, 9);
        assert_eq!(size_of::<Utf8>(), 16);
        assert_eq!(size_of::<NativesApi>(), 40);
        assert_eq!(size_of::<ActionsApi>(), 16);
        assert_eq!(size_of::<ConfigApi>(), 112);
        assert_eq!(align_of::<HostApi>(), 8);
        assert_eq!(size_of::<HostApi>(), 248);
        assert_eq!(offset_of!(HostApi, abi_version), 0);
        assert_eq!(offset_of!(HostApi, size), 4);
        assert_eq!(offset_of!(HostApi, title_base), 8);
        assert_eq!(offset_of!(HostApi, title_image_size), 16);
        assert_eq!(offset_of!(HostApi, title_timestamp), 20);
        assert_eq!(offset_of!(HostApi, mod_id), 24);
        assert_eq!(offset_of!(HostApi, data_dir), 40);
        assert_eq!(offset_of!(HostApi, ctx), 56);
        assert_eq!(offset_of!(HostApi, log), 64);
        assert_eq!(offset_of!(HostApi, toast), 72);
        assert_eq!(offset_of!(HostApi, actions), 80);
        assert_eq!(offset_of!(HostApi, config), 96);
        assert_eq!(offset_of!(HostApi, natives), 208);

        assert_eq!(align_of::<ModCallbacks>(), 8);
        assert_eq!(size_of::<ModCallbacks>(), 64);
        assert_eq!(offset_of!(ModCallbacks, size), 0);
        assert_eq!(offset_of!(ModCallbacks, user), 8);
        assert_eq!(offset_of!(ModCallbacks, tick), 16);
        assert_eq!(offset_of!(ModCallbacks, overlay), 24);
        assert_eq!(offset_of!(ModCallbacks, on_key), 32);
        assert_eq!(offset_of!(ModCallbacks, on_mouse), 40);
        assert_eq!(offset_of!(ModCallbacks, on_gamepad), 48);
        assert_eq!(offset_of!(ModCallbacks, shutdown), 56);
    }
}

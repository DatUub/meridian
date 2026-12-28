// SPDX-License-Identifier: GPL-3.0-only
//! Native Linux PengVIn Freecam camera plugin for Meridian.
//!
//! Builds as `libmeridian_camera.so` (cdylib) and exports `pengvin_mod_entry` for PengVIn's
//! Native Linux Mod ABI v1. See `README.md` and `ABI.md` in this folder.
//!
//! The route parser, interpolation, flight phases and title native IDs are the runner's own
//! modules, reused verbatim from `runner/src/`:
//! - `route.rs`: route JSON, poses, limits;
//! - `flight.rs`: Settle, Load, Tries, Rest, Route, Done and timing;
//! - `title.rs`: game native hashes for build 1.0.2.1.
//!
//! This crate adds the PengVIn ABI binding, the documented-native camera driver, and the
//! atomic `camera.json` report. It never injects code, hooks title functions, or reads or
//! writes title memory.

#![allow(dead_code)]

#[path = "../../src/title.rs"]
mod title;
#[path = "../../src/route.rs"]
mod route;
#[path = "../../src/flight.rs"]
mod flight;

pub mod abi;
mod native;
mod plugin;
mod report;

#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};

/// PengVIn ABI v1 entry point exported from the cdylib.
///
/// # Safety
/// Called by PengVIn on its loader thread before the title starts. `host` and `callbacks`
/// must be the valid ABI v1 pointers supplied by the host.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pengvin_mod_entry(
    host: *const abi::HostApi,
    callbacks: *mut abi::ModCallbacks,
) -> bool {
    let outcome = catch_unwind(AssertUnwindSafe(|| unsafe { plugin::entry(host, callbacks) }));
    match outcome {
        Ok(accepted) => accepted,
        Err(_) => {
            let _ = catch_unwind(AssertUnwindSafe(plugin::entry_panicked));
            false
        }
    }
}

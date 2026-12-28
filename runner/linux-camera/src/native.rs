// SPDX-License-Identifier: GPL-3.0-only
//! Documented PengVIn native calls used for the Freecam camera.
//!
//! No title memory is read or written, and no hook, detour or code patch is installed.
//! Every call goes through `host->natives.exists` / `host->natives.invoke` on the title's
//! script tick thread.

use crate::abi::NativesApi;
use crate::title;

/// `CAMERA::CREATE_CAMERA` on title build 1.0.2.1.
///
/// The game native IDs that already live in `runner/src/title.rs` are reused directly.
/// This one additional ID comes from PengVIn upstream `868b0c824a88fde6517187d9b02a0397a2e3ffbc`
/// (`crates/pengvin-runtime/src/native_catalog.rs` line 352 and
/// `mods/vise-bridge/sdk/include/vise_natives.hpp`), and matches
/// `mods/villain-wear/src/native_trace_logic.rs` (`u32,b->i32`).
pub(crate) const CREATE_CAMERA: u64 = 0x15B9_93B9_A832_0786;

/// The title's JOAAT hash of `"DEFAULT_SCRIPTED_CAMERA"`, the camera type passed to
/// `CAMERA::CREATE_CAMERA` (also used by `wasted-extender` and QFV's Windows DLL).
pub(crate) const DEFAULT_SCRIPTED_CAMERA_HASH: u32 = title::hash("DEFAULT_SCRIPTED_CAMERA");

/// Native calls that must exist before playback may start.
///
/// `GET_FINAL_RENDERED_CAM_FOV` is only needed when the route has `fov_deg: null`, because
/// then the game's own field of view is kept.
pub(crate) fn required_natives(route_has_fov: bool) -> Vec<(&'static str, u64)> {
    let mut out = vec![
        ("CAMERA::CREATE_CAMERA", CREATE_CAMERA),
        ("CAMERA::SET_CAM_PARAMS", title::SET_CAM_PARAMS.number),
        ("CAMERA::SET_CAM_ACTIVE", title::SET_CAM_ACTIVE.number),
        ("CAMERA::RENDER_SCRIPT_CAMS", title::RENDER_SCRIPT_CAMS.number),
        ("CAMERA::DESTROY_CAM", title::DESTROY_CAM.number),
        ("STREAMING::SET_FOCUS_POS_AND_VEL", title::SET_FOCUS.number),
        ("STREAMING::CLEAR_FOCUS", title::CLEAR_FOCUS.number),
    ];
    if !route_has_fov {
        out.push(("CAMERA::GET_FINAL_RENDERED_CAM_FOV", title::FINAL_FOV.number));
    }
    out
}

/// Check that the host exposes the natives table and every handler this route needs.
pub(crate) fn preflight(native: Native, route_has_fov: bool) -> Result<(), String> {
    if native.api.exists.is_none() || native.api.invoke.is_none() {
        return Err("the PengVIn host does not provide the natives API".into());
    }
    for (name, hash) in required_natives(route_has_fov) {
        if !native.exists(hash) {
            return Err(format!("required native {name} ({hash:#018x}) is not available"));
        }
    }
    Ok(())
}

/// Small checked wrapper around `pengvin_natives_api_t`.
#[derive(Clone, Copy)]
pub(crate) struct Native {
    pub(crate) api: NativesApi,
}

impl Native {
    pub(crate) fn new(api: NativesApi) -> Self {
        Self { api }
    }

    pub(crate) fn exists(&self, hash: u64) -> bool {
        self.api.exists.is_some_and(|exists| unsafe { exists(hash) })
    }

    pub(crate) fn on_script_thread(&self) -> bool {
        self.api.on_script_thread.is_some_and(|on_script_thread| unsafe { on_script_thread() })
    }

    /// Invokes `hash` with `args`, returning the first four result cells on success.
    pub(crate) fn invoke(&self, hash: u64, args: &[u64]) -> Option<[u64; 4]> {
        let invoke = self.api.invoke?;
        let args_ptr = if args.is_empty() { std::ptr::null() } else { args.as_ptr() };
        let mut results = [0u64; 4];
        // SAFETY: invoked from `tick`, the host's script thread callback; argument and
        // result arrays are valid for this synchronous call and at most 4 result cells
        // are requested (the host allows up to 16).
        let ok = unsafe {
            invoke(hash, args_ptr, args.len(), results.as_mut_ptr(), results.len())
        };
        ok.then_some(results)
    }
}

/// Two cells holding a packed `float3`: `[x | y << 32, z]`, with each float as its bits.
pub(crate) fn cells(v: [f32; 3]) -> [u64; 2] {
    let [x, y, z] = v.map(|f| u64::from(f.to_bits()));
    [x | y << 32, z]
}

/// The 12 cells of `CAMERA::SET_CAM_PARAMS`, identical to the cells built by
/// `runner/src/dll/calls.rs::put_cells` and QFV:
/// `camera, position (2), rotation in radians (2), fov, 0, 0, 0, rotation order 2, cut, 0`.
pub(crate) fn put_cells(camera: i32, pos: [f32; 3], rot_deg: [f32; 3], fov: f32, cut: bool) -> [u64; 12] {
    let (p, r) = (cells(pos), cells(rot_deg.map(f32::to_radians)));
    let fov = u64::from(fov.to_bits());
    [u64::from(camera as u32), p[0], p[1], r[0], r[1], fov, 0, 0, 0, 2, u64::from(cut), 0]
}

/// The 4 cells of `STREAMING::SET_FOCUS_POS_AND_VEL`: position and zero velocity.
pub(crate) fn focus_cells(pos: [f32; 3]) -> [u64; 4] {
    let ([a, b], [c, d]) = (cells(pos), cells([0.0; 3]));
    [a, b, c, d]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_put_has_the_cells_of_the_title() {
        let c = put_cells(7, [1.0, 2.0, 3.0], [180.0, 0.0, 90.0], 50.0, true);
        let bits = |f: f32| u64::from(f.to_bits());
        assert_eq!(c.len(), title::SET_CAM_PARAMS.argc);
        assert_eq!(c[0], 7);
        assert_eq!((c[1], c[2]), (bits(1.0) | bits(2.0) << 32, bits(3.0)));
        assert_eq!(c[3], bits(std::f32::consts::PI));
        assert_eq!(c[4], bits(std::f32::consts::FRAC_PI_2));
        assert_eq!(c[5..], [bits(50.0), 0, 0, 0, 2, 1, 0]);
        assert_eq!(put_cells(7, [0.0; 3], [0.0; 3], 50.0, false)[10], 0);
        assert_eq!(DEFAULT_SCRIPTED_CAMERA_HASH, 0x0192_86a9);
    }

    #[test]
    fn focus_packs_position_and_zero_velocity() {
        let cells = focus_cells([1.0, 2.0, 3.0]);
        let bits = |f: f32| u64::from(f.to_bits());
        assert_eq!(cells, [bits(1.0) | bits(2.0) << 32, bits(3.0), 0, 0]);
    }

    #[test]
    fn create_camera_is_present_in_every_preflight() {
        let with_fov = required_natives(true);
        let without_fov = required_natives(false);
        assert_eq!(with_fov.len(), 7);
        assert_eq!(without_fov.len(), 8);
        assert!(with_fov.iter().all(|(_, h)| *h != 0));
        assert!(with_fov.iter().any(|(_, h)| *h == CREATE_CAMERA));
        assert!(without_fov.iter().any(|(_, h)| *h == title::FINAL_FOV.number));
        assert!(with_fov.iter().all(|(n, _)| *n != "CAMERA::GET_FINAL_RENDERED_CAM_FOV"));
    }
}

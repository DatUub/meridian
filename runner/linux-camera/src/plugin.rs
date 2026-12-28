// SPDX-License-Identifier: GPL-3.0-only
//! PengVIn mod entry point, playback state machine and `camera.json` reports.
//!
//! All title interaction is through the documented `natives` table only. The route parsing,
//! interpolation, flight phases and native command IDs come from `runner/src/{route,flight,title}.rs`.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::abi::{self, HostApi, ModCallbacks, LOG_ERROR, LOG_INFO, LOG_WARN};
use crate::flight::{Flight, Phase, Plan, TIMING};
use crate::native::{self, Native};
use crate::report::{CameraReport, write_atomic};
use crate::route::Route;
use crate::title;

/// Flight clock resolution passed to `Flight::new`. One microsecond is finer than any frame.
const TICKS_PER_S: i64 = 1_000_000;

static ENGINE: Mutex<Option<Plugin>> = Mutex::new(None);

fn lock_engine() -> MutexGuard<'static, Option<Plugin>> {
    ENGINE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone, Copy)]
pub(crate) struct Host {
    ctx: usize,
    log: Option<unsafe extern "C" fn(usize, u8, abi::Utf8)>,
    native: Native,
}

impl Host {
    /// # Safety
    /// `ptr` must point to a readable PengVIn `HostApi` of at least 248 bytes.
    unsafe fn from_raw(ptr: *const HostApi) -> Self {
        let raw = unsafe { &*ptr };
        Self { ctx: raw.ctx, log: raw.log, native: Native::new(raw.natives) }
    }

    pub(crate) fn log(&self, level: u8, text: &str) {
        if let Some(log) = self.log {
            // SAFETY: text is borrowed for the synchronous host logging call. The host copies it
            // before returning; the ABI explicitly forbids unwinding across this boundary.
            unsafe { log(self.ctx, level, abi::Utf8::new(text)) };
        }
    }

    pub(crate) fn native(&self) -> Native {
        self.native
    }
}

struct Playback {
    flight: Flight,
    fov: f32,
    clock_s: f64,
    camera: Option<i32>,
    activated: bool,
    /// Successfully applied frames in `Phase::Route` only.
    frames: u64,
    /// Route time of the last successfully applied route frame.
    route_seconds: f64,
}

pub(crate) struct Plugin {
    host: Host,
    route: Route,
    out_dir: PathBuf,
    playback: Option<Playback>,
    reported: bool,
    done: bool,
}

impl Plugin {
    fn new(host: Host, route: Route, out_dir: PathBuf) -> Self {
        Self { host, route, out_dir, playback: None, reported: false, done: false }
    }

    fn progress(&self) -> (u64, f64) {
        self.playback.as_ref().map_or((0, 0.0), |playback| (playback.frames, playback.route_seconds))
    }

    /// One script-thread tick. Returns an error only when playback must stop with `ok: false`.
    fn tick(&mut self, _frame: u32, dt: f64, player_ready: bool) -> Result<(), String> {
        if self.done {
            return Ok(());
        }
        if self.reported {
            // Hold the last pose for one frame after the successful report, then give the
            // script camera back. If the host stops the game on seeing camera.json, the last
            // pose was still the one being rendered.
            let camera = self.playback.as_mut().and_then(|playback| playback.camera.take());
            if let Some(camera) = camera {
                self.release_camera(camera);
            }
            self.done = true;
            return Ok(());
        }

        let started_now = if self.playback.is_none() {
            if !player_ready {
                return Ok(());
            }
            self.start_playback()?;
            true
        } else {
            false
        };

        if !started_now && dt.is_finite() && dt > 0.0
            && let Some(playback) = self.playback.as_mut()
        {
            playback.clock_s += dt;
        }

        let route_seconds = self.route.path.seconds();
        let api = self.host.native();
        let already_reported = self.reported;
        let mut finish_success = false;

        {
            let playback = self.playback.as_mut().ok_or_else(|| "playback did not start".to_string())?;
            let now = (playback.clock_s * TICKS_PER_S as f64).round() as i64;
            let (_phase_started, put) = playback.flight.frame(now);
            if put.phase == Phase::Done {
                playback.route_seconds = route_seconds;
            }

            let camera = playback.camera.ok_or_else(|| "camera is not available".to_string())?;
            let pose = put.pose;
            let pos = pose.pos.map(|value| value as f32);
            let rot = [pose.pitch as f32, 0.0, pose.yaw as f32];
            let args = native::put_cells(camera, pos, rot, playback.fov, put.cut);

            if api
                .invoke(title::SET_CAM_PARAMS.number, &args)
                .is_none()
            {
                return Err(format!(
                    "CAMERA::SET_CAM_PARAMS failed at {:?} t={:.3}",
                    put.phase, put.t
                ));
            }

            if !playback.activated {
                if api
                    .invoke(title::SET_CAM_ACTIVE.number, &[u64::from(camera as u32), 1])
                    .is_none()
                {
                    return Err("CAMERA::SET_CAM_ACTIVE failed".into());
                }
                if api
                    .invoke(title::RENDER_SCRIPT_CAMS.number, &[1, 0, 0, 1, 0, 0])
                    .is_none()
                {
                    return Err("CAMERA::RENDER_SCRIPT_CAMS failed".into());
                }
                playback.activated = true;
            }

            if api
                .invoke(title::SET_FOCUS.number, &native::focus_cells(pos))
                .is_none()
            {
                return Err("STREAMING::SET_FOCUS_POS_AND_VEL failed".into());
            }

            match put.phase {
                Phase::Route => {
                    playback.frames += 1;
                    if put.t.is_finite() && put.t > playback.route_seconds {
                        playback.route_seconds = put.t;
                    }
                }
                Phase::Done if !already_reported => finish_success = true,
                _ => {}
            }
        }

        if finish_success {
            self.finish_success()?;
        }
        Ok(())
    }

    fn start_playback(&mut self) -> Result<(), String> {
        let api = self.host.native();
        if !api.on_script_thread() {
            return Err("not on the title's script tick thread".into());
        }

        let fov = match self.route.fov_deg {
            Some(fov) => fov as f32,
            None => {
                let results = api
                    .invoke(title::FINAL_FOV.number, &[])
                    .ok_or_else(|| "CAMERA::GET_FINAL_RENDERED_CAM_FOV failed".to_string())?;
                let fov = f32::from_bits(results[0] as u32);
                if !fov.is_finite() || !(1.0..=170.0).contains(&fov) {
                    return Err(format!(
                        "CAMERA::GET_FINAL_RENDERED_CAM_FOV returned {fov}, outside 1..=170"
                    ));
                }
                fov
            }
        };

        let create_args = [u64::from(native::DEFAULT_SCRIPTED_CAMERA_HASH), 0];
        let results = api
            .invoke(native::CREATE_CAMERA, &create_args)
            .ok_or_else(|| "CAMERA::CREATE_CAMERA failed".to_string())?;
        let handle = results[0] as u32 as i32;
        if handle <= 0 {
            return Err(format!(
                "CAMERA::CREATE_CAMERA returned no camera (handle {handle})"
            ));
        }

        let plan = Plan::new(self.route.path.clone(), TIMING);
        self.playback = Some(Playback {
            flight: Flight::new(plan, TICKS_PER_S),
            fov,
            clock_s: 0.0,
            camera: Some(handle),
            activated: false,
            frames: 0,
            route_seconds: 0.0,
        });
        Ok(())
    }

    fn finish_success(&mut self) -> Result<(), String> {
        let frames = self.playback.as_ref().map_or(0, |playback| playback.frames);
        let duration_s = self.route.path.seconds();
        let report = CameraReport::success(frames, duration_s);
        match write_atomic(&self.out_dir, &report) {
            Ok(()) => {
                self.reported = true;
                self.host.log(
                    LOG_INFO,
                    &format!("meridian-camera: playback finished: {frames} route frames, {duration_s:.3} s"),
                );
                Ok(())
            }
            Err(error) => Err(format!("could not write camera.json: {error}")),
        }
    }

    fn fail(&mut self, reason: String) {
        if self.reported {
            self.done = true;
            return;
        }
        let (frames, duration_s) = self.progress();
        let camera = self.playback.as_mut().and_then(|playback| playback.camera.take());
        if let Some(camera) = camera {
            self.release_camera(camera);
        }
        let report = CameraReport::failure(reason.clone(), frames, duration_s);
        match write_atomic(&self.out_dir, &report) {
            Ok(()) => self.host.log(LOG_ERROR, &format!("meridian-camera: {reason}")),
            Err(error) => self.host.log(
                LOG_ERROR,
                &format!("meridian-camera: {reason}; could not write camera.json: {error}"),
            ),
        }
        self.reported = true;
        self.done = true;
    }

    /// Returns the script camera to the title. Cleanup calls are logged on failure but never
    /// change the playback verdict.
    fn release_camera(&self, camera: i32) {
        let api = self.host.native();
        if !api.on_script_thread() {
            self.host.log(LOG_WARN, "meridian-camera: cannot give the camera back outside the script thread");
            return;
        }
        if api.invoke(title::RENDER_SCRIPT_CAMS.number, &[0, 0, 0, 1, 0, 0]).is_none() {
            self.host.log(LOG_WARN, "meridian-camera: CAMERA::RENDER_SCRIPT_CAMS(false) failed");
        }
        if api.invoke(title::DESTROY_CAM.number, &[u64::from(camera as u32), 1]).is_none() {
            self.host.log(LOG_WARN, "meridian-camera: CAMERA::DESTROY_CAM failed");
        }
        if api.invoke(title::CLEAR_FOCUS.number, &[]).is_none() {
            self.host.log(LOG_WARN, "meridian-camera: STREAMING::CLEAR_FOCUS failed");
        }
    }
}

fn absolute_env(name: &str) -> Result<PathBuf, String> {
    let value = std::env::var_os(name).ok_or_else(|| format!("{name} is not set"))?;
    if value.is_empty() {
        return Err(format!("{name} is empty"));
    }
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(format!("{name} must be an absolute path, got {}", path.display()));
    }
    Ok(path)
}

fn refuse(host: &Host, out_dir: &Path, reason: &str) -> bool {
    let report = CameraReport::failure(reason.to_string(), 0, 0.0);
    if let Err(error) = write_atomic(out_dir, &report) {
        host.log(LOG_ERROR, &format!("meridian-camera: could not write camera.json: {error}"));
    }
    host.log(LOG_ERROR, &format!("meridian-camera: {reason}"));
    false
}

/// # Safety
/// `host_ptr` and `callbacks_ptr` are the pointers passed by PengVIn to `pengvin_mod_entry`.
pub(crate) unsafe fn entry(host_ptr: *const HostApi, callbacks_ptr: *mut ModCallbacks) -> bool {
    if host_ptr.is_null() || callbacks_ptr.is_null() {
        return false;
    }

    // Read only the leading header words before trusting either structure.
    let abi_version = unsafe { (&raw const (*host_ptr).abi_version).read() };
    let host_size = unsafe { (&raw const (*host_ptr).size).read() } as usize;
    let callbacks_size = unsafe { (&raw const (*callbacks_ptr).size).read() } as usize;
    if abi_version != abi::ABI_VERSION
        || host_size < std::mem::size_of::<HostApi>()
        || callbacks_size < std::mem::size_of::<ModCallbacks>()
    {
        return false;
    }

    let host = unsafe { Host::from_raw(host_ptr) };
    let mut slot = lock_engine();
    if slot.is_some() {
        host.log(LOG_ERROR, "meridian-camera: already loaded");
        return false;
    }

    let out_dir = match absolute_env("MERIDIAN_OUT") {
        Ok(path) => path,
        Err(reason) => {
            host.log(LOG_ERROR, &format!("meridian-camera: {reason}"));
            return false;
        }
    };
    if let Err(error) = fs::create_dir_all(&out_dir) {
        host.log(
            LOG_ERROR,
            &format!("meridian-camera: cannot create MERIDIAN_OUT {}: {error}", out_dir.display()),
        );
        return false;
    }

    let route_path = match absolute_env("MERIDIAN_ROUTE") {
        Ok(path) => path,
        Err(reason) => return refuse(&host, &out_dir, &reason),
    };
    let text = match fs::read_to_string(&route_path) {
        Ok(text) => text,
        Err(error) => {
            let reason = format!("cannot read MERIDIAN_ROUTE {}: {error}", route_path.display());
            return refuse(&host, &out_dir, &reason);
        }
    };
    let route = match Route::parse(&text) {
        Ok(route) => route,
        Err(error) => {
            let reason = format!("MERIDIAN_ROUTE {} is not a valid route: {error}", route_path.display());
            return refuse(&host, &out_dir, &reason);
        }
    };
    if let Err(reason) = native::preflight(host.native(), route.fov_deg.is_some()) {
        return refuse(&host, &out_dir, &reason);
    }

    let sample_count = route.path.samples().len();
    let seconds = route.path.seconds();
    let name = route.name.clone();
    host.log(
        LOG_INFO,
        &format!("meridian-camera: starting route {name:?}: {sample_count} samples, {seconds:.3} s"),
    );

    *slot = Some(Plugin::new(host, route, out_dir));
    drop(slot);

    // SAFETY: callbacks_ptr is non-null, aligned and at least 64 bytes, checked above; the host
    // lends it exclusively for this entry call. Any callback fields not used are left null.
    let callbacks = unsafe { &mut *callbacks_ptr };
    callbacks.user = 0;
    callbacks.tick = Some(tick_callback);
    callbacks.overlay = None;
    callbacks.on_key = None;
    callbacks.on_mouse = None;
    callbacks.on_gamepad = None;
    callbacks.shutdown = Some(shutdown_callback);
    true
}

unsafe extern "C" fn tick_callback(_user: usize, frame: u32, dt: f64, player_ready: bool) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let mut slot = lock_engine();
        let Some(plugin) = slot.as_mut() else { return };
        if let Err(reason) = plugin.tick(frame, dt, player_ready) {
            plugin.fail(reason);
        }
    }));
    if outcome.is_err() {
        let _ = catch_unwind(AssertUnwindSafe(tick_panicked));
    }
}

unsafe extern "C" fn shutdown_callback(_user: usize) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut slot = lock_engine();
        if let Some(mut plugin) = slot.take() {
            if !plugin.reported {
                let reason = if plugin.playback.is_some() {
                    "shutdown before playback completed"
                } else {
                    "shutdown before playback started"
                };
                plugin.fail(reason.into());
            }
        }
    }));
}

/// Called if a tick panicked. Never unwinds into the host.
pub(crate) fn tick_panicked() {
    let mut slot = lock_engine();
    if let Some(mut plugin) = slot.take() {
        plugin.fail("panic during playback tick".into());
    }
}

/// Last-resort report when `pengvin_mod_entry` itself panicked before returning.
pub(crate) fn entry_panicked() {
    if let Ok(out_dir) = absolute_env("MERIDIAN_OUT") {
        let report = CameraReport::failure("panic in pengvin_mod_entry", 0, 0.0);
        let _ = write_atomic(&out_dir, &report);
    }
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    *lock_engine() = None;
}

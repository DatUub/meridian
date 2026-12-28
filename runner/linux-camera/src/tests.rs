// SPDX-License-Identifier: GPL-3.0-only
//! Mock-host tests: no PengVIn, no game, no Linux shared library is loaded.

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::abi::{self, ActionsApi, ConfigApi, HostApi, ModCallbacks, NativesApi, Utf8};
use crate::native::{self, CREATE_CAMERA, DEFAULT_SCRIPTED_CAMERA_HASH};
use crate::plugin;
use crate::report::{CameraReport, write_atomic};
use crate::title;

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone)]
struct MockState {
    exists: HashSet<u64>,
    reject: HashSet<u64>,
    create_handle: i32,
    fov: f32,
    script_thread: bool,
    calls: Vec<(u64, Vec<u64>)>,
    logs: Vec<(u8, String)>,
    /// When set, `CAMERA::SET_CAM_PARAMS` returns false as soon as x equals this value.
    fail_x: Option<f32>,
}

impl MockState {
    fn new() -> Self {
        Self {
            exists: native::required_natives(false).into_iter().map(|(_, hash)| hash).collect(),
            reject: HashSet::new(),
            create_handle: 7,
            fov: 55.0,
            script_thread: true,
            calls: Vec::new(),
            logs: Vec::new(),
            fail_x: None,
        }
    }
}

thread_local! {
    static MOCK: RefCell<MockState> = RefCell::new(MockState::new());
}

unsafe extern "C" fn mock_log(_ctx: usize, level: u8, msg: Utf8) {
    let text = unsafe { msg.text() }.unwrap_or("<invalid utf8>").to_owned();
    MOCK.with(|mock| mock.borrow_mut().logs.push((level, text)));
}

unsafe extern "C" fn mock_resolve(_name: Utf8) -> u64 {
    0
}

unsafe extern "C" fn mock_exists(hash: u64) -> bool {
    MOCK.with(|mock| mock.borrow().exists.contains(&hash))
}

unsafe extern "C" fn mock_on_script_thread() -> bool {
    MOCK.with(|mock| mock.borrow().script_thread)
}

unsafe extern "C" fn mock_script_thread() -> usize {
    1
}

unsafe extern "C" fn mock_invoke(
    hash: u64,
    args: *const u64,
    arg_count: usize,
    results: *mut u64,
    result_cap: usize,
) -> bool {
    let args = if arg_count == 0 {
        Vec::new()
    } else {
        // SAFETY: the plugin passes a readable slice of `arg_count` cells.
        unsafe { std::slice::from_raw_parts(args, arg_count) }.to_vec()
    };
    MOCK.with(|mock| mock.borrow_mut().calls.push((hash, args.clone())));
    MOCK.with(|mock| {
        let state = &mut *mock.borrow_mut();
        if !state.script_thread {
            return false;
        }
        let expected = match hash {
            CREATE_CAMERA => Some(2),
            h if h == title::SET_CAM_PARAMS.number => Some(title::SET_CAM_PARAMS.argc),
            h if h == title::SET_CAM_ACTIVE.number => Some(title::SET_CAM_ACTIVE.argc),
            h if h == title::RENDER_SCRIPT_CAMS.number => Some(title::RENDER_SCRIPT_CAMS.argc),
            h if h == title::DESTROY_CAM.number => Some(title::DESTROY_CAM.argc),
            h if h == title::SET_FOCUS.number => Some(title::SET_FOCUS.argc),
            h if h == title::CLEAR_FOCUS.number => Some(title::CLEAR_FOCUS.argc),
            h if h == title::FINAL_FOV.number => Some(title::FINAL_FOV.argc),
            _ => None,
        };
        if expected.is_some_and(|expected| expected != args.len()) {
            state.logs.push((abi::LOG_ERROR, format!("mock: wrong argument count for {hash:#x}")));
            return false;
        }
        if state.reject.contains(&hash) {
            return false;
        }
        if hash == title::SET_CAM_PARAMS.number
            && let Some(fail_x) = state.fail_x
            && args.len() >= 2
            && (args[1] as u32) == fail_x.to_bits()
        {
            return false;
        }
        if result_cap > 0 && !results.is_null() {
            // SAFETY: the plugin passes a writable 4-cell result buffer.
            let out = unsafe { std::slice::from_raw_parts_mut(results, result_cap) };
            out.fill(0);
            if hash == CREATE_CAMERA {
                out[0] = state.create_handle as u32 as u64;
            } else if hash == title::FINAL_FOV.number {
                out[0] = u64::from(state.fov.to_bits());
            }
        }
        true
    })
}

fn mock_host() -> HostApi {
    HostApi {
        abi_version: abi::ABI_VERSION,
        size: std::mem::size_of::<HostApi>() as u32,
        title_base: 0,
        title_image_size: 0,
        title_timestamp: 0,
        mod_id: Utf8::empty(),
        data_dir: Utf8::empty(),
        ctx: 0,
        log: Some(mock_log),
        toast: None,
        actions: ActionsApi { ctx: 0, register_action: None },
        config: ConfigApi::default(),
        natives: NativesApi {
            resolve: Some(mock_resolve),
            exists: Some(mock_exists),
            invoke: Some(mock_invoke),
            on_script_thread: Some(mock_on_script_thread),
            script_thread: Some(mock_script_thread),
        },
    }
}

fn reset_mock(state: MockState) {
    MOCK.with(|mock| *mock.borrow_mut() = state);
}

fn with_mock<R>(state: MockState, run: impl FnOnce(&HostApi, &mut ModCallbacks) -> R) -> R {
    reset_mock(state);
    let host = mock_host();
    let mut callbacks = ModCallbacks::default();
    run(&host, &mut callbacks)
}

fn call_entry(host: &HostApi, callbacks: &mut ModCallbacks) -> bool {
    unsafe { crate::pengvin_mod_entry(host, callbacks) }
}

fn tick(callbacks: &ModCallbacks, frame: u32, dt: f64, player_ready: bool) {
    unsafe { (callbacks.tick.unwrap())(callbacks.user, frame, dt, player_ready) };
}

fn shutdown(callbacks: &ModCallbacks) {
    if let Some(shutdown) = callbacks.shutdown {
        unsafe { shutdown(callbacks.user) };
    }
}

fn mock_calls() -> Vec<(u64, Vec<u64>)> {
    MOCK.with(|mock| mock.borrow().calls.clone())
}

fn mock_logs() -> Vec<(u8, String)> {
    MOCK.with(|mock| mock.borrow().logs.clone())
}

fn configure_mock(run: impl FnOnce(&mut MockState)) {
    MOCK.with(|mock| run(&mut mock.borrow_mut()));
}

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("meridian-camera-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct EnvRestore(Vec<(&'static str, Option<OsString>)>);

impl EnvRestore {
    fn set(values: &[(&'static str, Option<&OsStr>)]) -> Self {
        let mut saved = Vec::new();
        for &(name, value) in values {
            saved.push((name, std::env::var_os(name)));
            // SAFETY: every test that touches the environment holds `SERIAL`.
            unsafe {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
        Self(saved)
    }
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        for (name, old) in &self.0 {
            // SAFETY: every test that touches the environment holds `SERIAL`.
            unsafe {
                match old {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }
}

fn write_route(dir: &Path, name: &str, seconds: f64, fov: Option<f64>) -> PathBuf {
    let fov = fov.map_or_else(|| "null".to_string(), |value| value.to_string());
    let text = format!(
        r#"{{
  "schema": 1,
  "name": "{name}",
  "origin": "mock test",
  "time_of_day": "12:00",
  "weather": "CLEAR",
  "fov_deg": {fov},
  "samples": [
    {{"t": 0.0, "x": 1.0, "y": 2.0, "z": 3.0, "yaw": 0.0, "pitch": 0.0}},
    {{"t": {seconds}, "x": 5.0, "y": 2.0, "z": 3.0, "yaw": 90.0, "pitch": 10.0}}
  ]
}}"#
    );
    let path = dir.join(format!("{name}.json"));
    fs::write(&path, text).unwrap();
    path
}

fn set_route_env(route: &Path, out: &Path) -> EnvRestore {
    EnvRestore::set(&[
        ("MERIDIAN_ROUTE", Some(route.as_os_str())),
        ("MERIDIAN_OUT", Some(out.as_os_str())),
    ])
}

fn read_report(out: &Path) -> Value {
    let text = fs::read_to_string(out.join("camera.json")).expect("camera.json exists");
    serde_json::from_str(&text).expect("camera.json is valid JSON")
}

fn assert_report_schema(value: &Value) {
    let object = value.as_object().expect("report is an object");
    assert_eq!(object.len(), 4);
    assert!(value["ok"].is_boolean());
    assert!(value["reason"].is_string());
    assert!(value["frames"].is_u64());
    assert!(value["duration_s"].is_f64());
}

fn no_temp_files(out: &Path) {
    let names: Vec<String> = fs::read_dir(out)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|name| name == "camera.json"), "{names:?}");
}

#[test]
fn mock_playback_writes_success_report_and_restores_camera() {
    let _serial = serial();
    plugin::reset_for_tests();
    let dir = TempDir::new("happy");
    let route = write_route(dir.path(), "happy", 0.5, None);
    let out = dir.path().join("out");
    let _env = set_route_env(&route, &out);

    let (accepted, callbacks) = with_mock(MockState::new(), |host, callbacks| {
        let accepted = call_entry(host, callbacks);
        (accepted, *callbacks)
    });
    assert!(accepted);
    assert_eq!(callbacks.user, 0);
    assert!(callbacks.tick.is_some() && callbacks.shutdown.is_some());
    assert!(callbacks.overlay.is_none() && callbacks.on_key.is_none());
    assert!(callbacks.on_mouse.is_none() && callbacks.on_gamepad.is_none());

    // Before the host reports the player ready, no camera native is touched.
    tick(&callbacks, 0, 0.25, false);
    tick(&callbacks, 1, 0.25, false);
    assert!(mock_calls().is_empty(), "calls before player_ready: {:?}", mock_calls());
    assert!(!out.join("camera.json").exists());

    let mut frame = 2;
    for _ in 0..400 {
        tick(&callbacks, frame, 0.25, true);
        frame += 1;
        if out.join("camera.json").exists() {
            break;
        }
    }
    assert!(out.join("camera.json").exists(), "playback did not finish");
    let report = read_report(&out);
    assert_report_schema(&report);
    assert_eq!(report["ok"], true);
    assert_eq!(report["reason"], "");
    assert!(report["frames"].as_u64().unwrap() >= 2, "{report}");
    assert_eq!(report["duration_s"].as_f64().unwrap(), 0.5);
    no_temp_files(&out);

    let calls = mock_calls();
    let create = calls.iter().position(|(hash, _)| *hash == CREATE_CAMERA).unwrap();
    assert_eq!(calls[create].1.as_slice(), &[u64::from(DEFAULT_SCRIPTED_CAMERA_HASH), 0][..]);
    let first_params = calls.iter().find(|(hash, _)| *hash == title::SET_CAM_PARAMS.number).unwrap();
    assert_eq!(first_params.1.len(), 12);
    assert_eq!(first_params.1[0], 7);
    assert_eq!(first_params.1[10], 1, "the first put is a cut");

    let active = calls
        .iter()
        .position(|(hash, args)| *hash == title::SET_CAM_ACTIVE.number && args.as_slice() == &[7, 1][..])
        .unwrap();
    let render_on = calls
        .iter()
        .position(|(hash, args)| {
            *hash == title::RENDER_SCRIPT_CAMS.number && args.as_slice() == &[1, 0, 0, 1, 0, 0][..]
        })
        .unwrap();
    assert!(create < active && active < render_on && first_params.1[0] == 7);

    let params: Vec<_> = calls.iter().filter(|(hash, _)| *hash == title::SET_CAM_PARAMS.number).collect();
    let last = params.last().unwrap();
    assert_eq!(last.1[1] as u32, 5.0f32.to_bits(), "final x is the route end");
    assert_eq!(last.1[2], u64::from(3.0f32.to_bits()), "final z is the route end");
    assert_eq!(last.1[5] as u32, 55.0f32.to_bits(), "null fov_deg keeps the game's fov");

    // The final pose is held for one tick after the report, then the camera is given back.
    assert!(calls.iter().all(|(hash, args)| {
        !(*hash == title::DESTROY_CAM.number && args.as_slice() == &[7, 1][..])
    }));
    tick(&callbacks, frame, 0.25, true);
    frame += 1;
    let calls = mock_calls();
    let render_off = calls
        .iter()
        .rposition(|(hash, args)| {
            *hash == title::RENDER_SCRIPT_CAMS.number && args.as_slice() == &[0, 0, 0, 1, 0, 0][..]
        })
        .unwrap();
    assert_eq!(calls[render_off + 1], (title::DESTROY_CAM.number, vec![7, 1]));
    assert_eq!(calls[render_off + 2].0, title::CLEAR_FOCUS.number);

    let allowed: HashSet<u64> = native::required_natives(false).into_iter().map(|(_, hash)| hash).collect();
    assert!(calls.iter().all(|(hash, _)| allowed.contains(hash)));

    // Done is terminal, and shutdown does not replace the success report.
    let count = calls.len();
    tick(&callbacks, frame, 0.25, true);
    assert_eq!(mock_calls().len(), count);
    shutdown(&callbacks);
    assert_eq!(read_report(&out), report);
    assert!(mock_logs().iter().any(|(level, text)| *level == abi::LOG_INFO && text.contains("playback finished")));
    plugin::reset_for_tests();
}

#[test]
fn mock_route_fov_override_uses_no_final_fov_native() {
    let _serial = serial();
    plugin::reset_for_tests();
    let dir = TempDir::new("fov");
    let route = write_route(dir.path(), "fov", 0.25, Some(60.0));
    let out = dir.path().join("out");
    let _env = set_route_env(&route, &out);

    let mut state = MockState::new();
    state.exists.remove(&title::FINAL_FOV.number);
    let (accepted, callbacks) = with_mock(state, |host, callbacks| (call_entry(host, callbacks), *callbacks));
    assert!(accepted, "a route with fov_deg must not require FINAL_FOV: {:?}", mock_logs());

    for frame in 0..200 {
        tick(&callbacks, frame, 0.25, true);
        if out.join("camera.json").exists() {
            break;
        }
    }
    let report = read_report(&out);
    assert_eq!(report["ok"], true, "{report}");
    let calls = mock_calls();
    assert!(calls.iter().all(|(hash, _)| *hash != title::FINAL_FOV.number));
    let first_params = calls.iter().find(|(hash, _)| *hash == title::SET_CAM_PARAMS.number).unwrap();
    assert_eq!(first_params.1[5] as u32, 60.0f32.to_bits());
    shutdown(&callbacks);
    plugin::reset_for_tests();
}

#[test]
fn mock_rejects_bad_host_callbacks_and_abi_sizes() {
    let _serial = serial();
    plugin::reset_for_tests();
    let dir = TempDir::new("abi");
    let route = write_route(dir.path(), "abi", 0.25, Some(60.0));
    let out = dir.path().join("out");
    let _env = set_route_env(&route, &out);

    reset_mock(MockState::new());
    let good_host = mock_host();

    let mut callbacks = ModCallbacks::default();
    assert!(!unsafe { crate::pengvin_mod_entry(std::ptr::null(), &mut callbacks) });
    assert!(!unsafe { crate::pengvin_mod_entry(&good_host, std::ptr::null_mut()) });

    let mut bad_abi = good_host;
    bad_abi.abi_version = abi::ABI_VERSION + 1;
    assert!(!call_entry(&bad_abi, &mut callbacks));

    let mut too_small = good_host;
    too_small.size = std::mem::size_of::<HostApi>() as u32 - 1;
    assert!(!call_entry(&too_small, &mut callbacks));

    let mut small_callbacks = ModCallbacks { size: std::mem::size_of::<ModCallbacks>() as u32 - 1, ..ModCallbacks::default() };
    assert!(!call_entry(&good_host, &mut small_callbacks));
    assert!(!out.join("camera.json").exists(), "a refused ABI must not write a report");

    // A larger v1 table is accepted: the plugin checks only the 248-byte prefix.
    let mut larger = good_host;
    larger.size = 1752;
    assert!(call_entry(&larger, &mut callbacks), "{:?}", mock_logs());
    shutdown(&callbacks);
    plugin::reset_for_tests();
}

#[test]
fn mock_entry_failures_write_camera_json() {
    let _serial = serial();
    plugin::reset_for_tests();
    let dir = TempDir::new("entry-fail");
    let route = write_route(dir.path(), "entry", 0.25, Some(60.0));

    // Relative MERIDIAN_ROUTE is refused and reported in MERIDIAN_OUT.
    let out = dir.path().join("out-relative-route");
    let _env = EnvRestore::set(&[
        ("MERIDIAN_ROUTE", Some(OsStr::new("relative/route.json"))),
        ("MERIDIAN_OUT", Some(out.as_os_str())),
    ]);
    let (accepted, _) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), ()));
    assert!(!accepted);
    let report = read_report(&out);
    assert_report_schema(&report);
    assert_eq!(report["ok"], false);
    assert!(report["reason"].as_str().unwrap().contains("MERIDIAN_ROUTE must be an absolute path"), "{report}");
    assert_eq!((report["frames"].as_u64(), report["duration_s"].as_f64()), (Some(0), Some(0.0)));
    assert!(mock_logs().iter().any(|(level, _)| *level == abi::LOG_ERROR));

    // A missing route file is reported.
    let out = dir.path().join("out-missing-route");
    let missing = dir.path().join("missing.json");
    let _env = set_route_env(&missing, &out);
    let (accepted, _) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), ()));
    assert!(!accepted);
    let report = read_report(&out);
    assert_eq!(report["ok"], false);
    assert!(report["reason"].as_str().unwrap().contains("cannot read MERIDIAN_ROUTE"), "{report}");

    // Malformed route JSON is reported.
    let out = dir.path().join("out-bad-route");
    let bad = dir.path().join("bad.json");
    fs::write(&bad, "{ not json").unwrap();
    let _env = set_route_env(&bad, &out);
    let (accepted, _) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), ()));
    assert!(!accepted);
    let report = read_report(&out);
    assert_eq!(report["ok"], false);
    assert!(report["reason"].as_str().unwrap().contains("is not a valid route"), "{report}");

    // Invalid route content (too few samples) is reported.
    let out = dir.path().join("out-short-route");
    let short = dir.path().join("short.json");
    fs::write(
        &short,
        r#"{"schema":1,"name":"short","origin":"mock","time_of_day":"12:00","weather":"CLEAR","fov_deg":null,"samples":[{"t":0.0,"x":0.0,"y":0.0,"z":0.0,"yaw":0.0,"pitch":0.0}]}"#,
    )
    .unwrap();
    let _env = set_route_env(&short, &out);
    let (accepted, _) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), ()));
    assert!(!accepted);
    let report = read_report(&out);
    assert_eq!(report["ok"], false);
    assert!(report["reason"].as_str().unwrap().contains("2 to"), "{report}");

    // Relative MERIDIAN_OUT is refused before any file can be written.
    let _env = EnvRestore::set(&[
        ("MERIDIAN_ROUTE", Some(route.as_os_str())),
        ("MERIDIAN_OUT", Some(OsStr::new("relative-out"))),
    ]);
    let (accepted, _) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), ()));
    assert!(!accepted);
    assert!(mock_logs().iter().any(|(_, text)| text.contains("MERIDIAN_OUT must be an absolute path")));

    // Unset variables are refused.
    let _env = EnvRestore::set(&[
        ("MERIDIAN_ROUTE", None::<&OsStr>),
        ("MERIDIAN_OUT", None::<&OsStr>),
    ]);
    let (accepted, _) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), ()));
    assert!(!accepted);
    assert!(mock_logs().iter().any(|(_, text)| text.contains("MERIDIAN_OUT is not set")));

    plugin::reset_for_tests();
}

#[test]
fn mock_missing_required_native_writes_failure_report() {
    let _serial = serial();
    plugin::reset_for_tests();
    let dir = TempDir::new("missing-native");
    let route = write_route(dir.path(), "missing", 0.25, Some(60.0));
    let out = dir.path().join("out");
    let _env = set_route_env(&route, &out);

    let mut state = MockState::new();
    state.exists.remove(&title::SET_CAM_PARAMS.number);
    let accepted = with_mock(state, |host, callbacks| call_entry(host, callbacks));
    assert!(!accepted);
    let report = read_report(&out);
    assert_report_schema(&report);
    assert_eq!(report["ok"], false);
    let reason = report["reason"].as_str().unwrap();
    assert!(reason.contains("CAMERA::SET_CAM_PARAMS") && reason.contains("not available"), "{reason}");
    assert_eq!(report["frames"], 0);
    assert!(mock_logs().iter().any(|(_, text)| text.contains("CAMERA::SET_CAM_PARAMS")));
    plugin::reset_for_tests();
}

#[test]
fn mock_create_camera_refusal_fails_cleanly() {
    let _serial = serial();
    plugin::reset_for_tests();
    let dir = TempDir::new("no-camera");
    let route = write_route(dir.path(), "nocamera", 0.25, None);
    let out = dir.path().join("out");
    let _env = set_route_env(&route, &out);

    let (accepted, callbacks) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), *callbacks));
    assert!(accepted);
    configure_mock(|state| state.create_handle = -1);
    tick(&callbacks, 0, 0.25, true);

    let report = read_report(&out);
    assert_eq!(report["ok"], false);
    let reason = report["reason"].as_str().unwrap();
    assert!(reason.contains("CAMERA::CREATE_CAMERA") && reason.contains("returned no camera"), "{reason}");
    assert_eq!((report["frames"].as_u64(), report["duration_s"].as_f64()), (Some(0), Some(0.0)));
    let calls = mock_calls();
    assert!(calls.iter().any(|(hash, _)| *hash == title::FINAL_FOV.number));
    assert!(calls.iter().any(|(hash, _)| *hash == CREATE_CAMERA));
    assert!(calls.iter().all(|(hash, _)| *hash != title::SET_CAM_PARAMS.number));
    assert!(calls.iter().all(|(hash, _)| *hash != title::DESTROY_CAM.number));
    shutdown(&callbacks);
    plugin::reset_for_tests();
}

#[test]
fn mock_failure_mid_route_counts_route_frames_and_gives_camera_back() {
    let _serial = serial();
    plugin::reset_for_tests();
    let dir = TempDir::new("mid-route");
    let route = write_route(dir.path(), "midroute", 1.0, None);
    let out = dir.path().join("out");
    let _env = set_route_env(&route, &out);

    let (accepted, callbacks) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), *callbacks));
    assert!(accepted);
    // Route starts at x=1.0, then x=2.0 at t=0.25, x=3.0 at t=0.50: fail at x=3.0.
    configure_mock(|state| state.fail_x = Some(3.0));

    for frame in 0..400 {
        tick(&callbacks, frame, 0.25, true);
        if out.join("camera.json").exists() {
            break;
        }
    }
    assert!(out.join("camera.json").exists());
    let report = read_report(&out);
    assert_report_schema(&report);
    assert_eq!(report["ok"], false);
    let reason = report["reason"].as_str().unwrap();
    assert!(reason.contains("CAMERA::SET_CAM_PARAMS failed at Route"), "{reason}");
    assert_eq!(report["frames"], 2, "{report}");
    assert!((report["duration_s"].as_f64().unwrap() - 0.25).abs() < 1e-9, "{report}");

    let calls = mock_calls();
    assert!(calls.iter().any(|(hash, args)| {
        *hash == title::RENDER_SCRIPT_CAMS.number && args.as_slice() == &[0, 0, 0, 1, 0, 0][..]
    }));
    assert!(calls.iter().any(|(hash, args)| {
        *hash == title::DESTROY_CAM.number && args.as_slice() == &[7, 1][..]
    }));
    assert!(calls.iter().any(|(hash, _)| *hash == title::CLEAR_FOCUS.number));
    shutdown(&callbacks);
    plugin::reset_for_tests();
}

#[test]
fn mock_shutdown_before_done_reports_failure_only_if_unreported() {
    let _serial = serial();
    plugin::reset_for_tests();
    let dir = TempDir::new("shutdown");
    let route = write_route(dir.path(), "shutdown", 0.25, Some(60.0));
    let out = dir.path().join("out");
    let _env = set_route_env(&route, &out);

    let (accepted, callbacks) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), *callbacks));
    assert!(accepted);
    shutdown(&callbacks);
    let report = read_report(&out);
    assert_report_schema(&report);
    assert_eq!(report["ok"], false);
    assert_eq!(report["reason"], "shutdown before playback started");
    assert_eq!((report["frames"].as_u64(), report["duration_s"].as_f64()), (Some(0), Some(0.0)));

    // A second entry is allowed after shutdown reset the plugin state.
    plugin::reset_for_tests();
    let out = dir.path().join("out-mid");
    let _env = set_route_env(&route, &out);
    let (accepted, callbacks) = with_mock(MockState::new(), |host, callbacks| (call_entry(host, callbacks), *callbacks));
    assert!(accepted);
    tick(&callbacks, 0, 0.25, true);
    shutdown(&callbacks);
    let report = read_report(&out);
    assert_eq!(report["ok"], false);
    assert_eq!(report["reason"], "shutdown before playback completed");
    assert_eq!(report["frames"], 0);
    plugin::reset_for_tests();
}

#[test]
fn report_is_written_atomically_with_exact_fields() {
    let _serial = serial();
    let dir = TempDir::new("report");
    let out = dir.path().join("nested").join("out");
    let failure = CameraReport::failure("bad route", 3, f64::NAN);
    write_atomic(&out, &failure).unwrap();
    let first = read_report(&out);
    assert_report_schema(&first);
    assert_eq!(first, serde_json::json!({"ok": false, "reason": "bad route", "frames": 3, "duration_s": 0.0}));
    no_temp_files(&out);

    let success = CameraReport::success(42, 12.5);
    write_atomic(&out, &success).unwrap();
    let second = read_report(&out);
    assert_eq!(second, serde_json::json!({"ok": true, "reason": "", "frames": 42, "duration_s": 12.5}));
    no_temp_files(&out);
}

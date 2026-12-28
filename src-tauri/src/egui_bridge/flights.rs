//! Freecam for the native egui front end: route choice, import, deletion and the
//! route recorder, plus starting and aborting a flight. Every action calls the
//! same Rust core as the Tauri commands; no external program is wrapped.
use super::*;
use crate::flight_backend::EventSink;
use crate::{active_project, display_path, freecam_run, read_state, routes, AppState};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex};

use super::NATIVE_STATE as APP_STATE;
/// Events emitted by the flight core, drained by the Freecam view on each frame.
static EVENTS: LazyLock<Mutex<VecDeque<Value>>> = LazyLock::new(|| Mutex::new(VecDeque::new()));
/// Last `recorder:state` of the route recorder, in the shape the page reads.
static RECORDER: LazyLock<Mutex<Value>> =
    LazyLock::new(|| Mutex::new(json!({"phase": "", "text": "", "error": "", "seconds": 0})));
/// The event sink used by flights and recordings started here.
static SINK: LazyLock<Arc<dyn EventSink>> = LazyLock::new(|| Arc::new(EventCollector));
/// Runtime for the async start, abort and flight tasks. Kept alive for the
/// whole window so a started flight can run to its end.
static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("could not start the Freecam bridge runtime")
});

struct EventCollector;

impl EventSink for EventCollector {
    fn send(&self, event: &str, payload: Value) {
        if event == "recorder:state" {
            update_recorder(&payload);
        }
        push_event(event, payload);
    }

    fn continue_queue(&self) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async {})
    }
}

fn push_event(event: &str, payload: Value) {
    if let Some(line) = payload["line"].as_str().filter(|_| event == "run:log") {
        if let Ok(mut last) = LAST_LINE.lock() {
            *last = line.to_owned();
        }
    }
    let mut events = EVENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    while events.len() >= 8000 {
        events.pop_front();
    }
    events.push_back(json!({"event": event, "payload": payload}));
}

fn update_recorder(payload: &Value) {
    let phase = payload.get("phase").and_then(Value::as_str).unwrap_or("");
    let mut recorder = RECORDER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if phase == "closed" {
        let ok = payload.get("ok").and_then(Value::as_bool).unwrap_or(false);
        let text = if ok { "The recorder is closed." } else { "" };
        let error = if ok {
            String::new()
        } else {
            payload
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("The recorder did not finish.")
                .to_string()
        };
        *recorder = json!({"phase": "", "text": text, "error": error, "seconds": 0});
        return;
    }
    let mut next = recorder.clone();
    if !phase.is_empty() {
        next["phase"] = json!(phase);
    }
    for key in ["text", "error"] {
        if let Some(value) = payload.get(key).and_then(Value::as_str) {
            next[key] = json!(value);
        }
    }
    if let Some(seconds) = payload.get("seconds").and_then(Value::as_f64) {
        next["seconds"] = json!(seconds);
    }
    if let Some(file) = payload.get("file").and_then(Value::as_str) {
        next["file"] = json!(file);
        if phase == "saved" {
            let _ = routes::set_freecam_route(file.to_string());
        }
    }
    *recorder = next;
}

fn current_recorder() -> Value {
    RECORDER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn current_live() -> Value {
    live_snapshot()
}

fn is_running() -> bool {
    if queue_active() {
        return true;
    }
    APP_STATE.job_status.lock().ok().is_some_and(|status| {
        status
            .get("running")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }) || APP_STATE.job_pid.lock().ok().and_then(|pid| *pid).is_some()
        || APP_STATE
            .build_active
            .lock()
            .map(|active| *active)
            .unwrap_or(false)
}

/// Freecam state, routes, history and the live status of this window.
pub fn state() -> Value {
    let mut answer = freecam_run::freecam_state_sync();
    answer["live"] = current_live();
    answer["recorder"] = current_recorder();
    answer["running"] = json!(is_running());
    answer
}

/// Drains the events since the last poll and returns them with the current
/// recorder, live status and whether a run is active.
pub fn poll() -> Value {
    let events: Vec<Value> = {
        let mut queue = EVENTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        queue.drain(..).collect()
    };
    json!({
        "events": events,
        "recorder": current_recorder(),
        "live": current_live(),
        "running": is_running(),
    })
}

/// Saves the chosen track or route in the active project and returns the new state.
pub fn set_route(route: &str) -> Result<Value, String> {
    routes::set_freecam_route(route.trim().to_string())?;
    Ok(state())
}

/// Deletes a route recorded on this PC and returns the new state.
pub fn delete_route(file: &str) -> Result<Value, String> {
    let answer = routes::delete_route(file.trim().to_string());
    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(state())
    } else {
        Err(answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Could not delete the route.")
            .to_string())
    }
}

fn simple_json_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
}

fn read_route_json(path: &Path) -> Result<Value, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Could not read {}: {}", display_path(path), err))?;
    let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|err| format!("{} is not a route file: {}", display_path(path), err))?;
    if value.get("schema").and_then(Value::as_u64) != Some(1) {
        return Err(format!(
            "{} is not a route file of a format this Meridian knows.",
            display_path(path)
        ));
    }
    Ok(value)
}

fn route_seconds(value: &Value) -> Option<f64> {
    value
        .get("samples")?
        .as_array()?
        .last()?
        .get("t")?
        .as_f64()
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
}

/// Copies a route file, or a track with the route files it names, into the
/// recorded-routes folder, chooses it and returns the new state.
pub fn import_route(path: &str) -> Result<Value, String> {
    let source = PathBuf::from(path.trim());
    if source.as_os_str().is_empty() || !source.is_file() {
        return Err("Choose a route file to import.".into());
    }
    let file_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("The route file needs a plain name.")?
        .to_string();
    if !simple_json_name(&file_name) {
        return Err("A route is a .json file.".into());
    }
    let value = read_route_json(&source)?;
    let parent = source.parent().ok_or("The route file has no folder.")?;
    let mut copies: Vec<(PathBuf, String)> = Vec::new();
    if let Some(zones) = value.get("zones").and_then(Value::as_array) {
        if zones.is_empty() {
            return Err("This track has no zones.".into());
        }
        for zone in zones {
            let name = zone
                .get("route")
                .and_then(Value::as_str)
                .ok_or("This track names no route file in one of its zones.")?;
            if !simple_json_name(name) {
                return Err(format!(
                    "The track refers to a route outside its folder: {name}"
                ));
            }
            let zone_path = parent.join(name);
            let zone_value = read_route_json(&zone_path)?;
            if route_seconds(&zone_value).is_none() {
                return Err(format!(
                    "{} is not a route with a duration.",
                    display_path(&zone_path)
                ));
            }
            copies.push((zone_path, name.to_string()));
        }
    } else if route_seconds(&value).is_none() {
        return Err("This JSON file is not a route with a duration.".into());
    }
    copies.push((source.clone(), file_name.clone()));

    let mut unique: Vec<(PathBuf, String)> = Vec::new();
    for (src, name) in copies {
        if !unique
            .iter()
            .any(|(_, existing)| existing.eq_ignore_ascii_case(&name))
        {
            unique.push((src, name));
        }
    }

    let project = active_project(&read_state()).clone();
    let own = routes::own_folder(&project);
    if own.as_os_str().is_empty() {
        return Err("Set the build destination in Settings first.".into());
    }
    fs::create_dir_all(&own)
        .map_err(|err| format!("Could not create {}: {}", display_path(&own), err))?;

    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for (src, name) in &unique {
        let destination = own.join(name);
        if destination.exists() {
            return Err(format!("A route named {} already exists.", name));
        }
        let bytes = fs::read(src)
            .map_err(|err| format!("Could not read {}: {}", display_path(src), err))?;
        writes.push((destination, bytes));
        let csv_source = src.with_extension("csv");
        if csv_source.is_file() {
            let csv_destination = own.join(Path::new(name).with_extension("csv"));
            if csv_destination.exists() {
                let existing = csv_destination
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                return Err(format!("A route file named {} already exists.", existing));
            }
            let bytes = fs::read(&csv_source)
                .map_err(|err| format!("Could not read {}: {}", display_path(&csv_source), err))?;
            writes.push((csv_destination, bytes));
        }
    }

    let mut written: Vec<PathBuf> = Vec::new();
    for (destination, bytes) in writes {
        let result = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
            .and_then(|mut file| {
                written.push(destination.clone());
                file.write_all(&bytes)?;
                file.sync_all()
            });
        if let Err(err) = result {
            for path in written {
                let _ = fs::remove_file(path);
            }
            return Err(format!(
                "Could not import {}: {}",
                display_path(&destination),
                err
            ));
        }
    }
    let route_path = own.join(&file_name);
    routes::set_freecam_route(display_path(&route_path))?;
    Ok(state())
}

/// Starts a Freecam flight with the given form values. The outcome and all
/// output arrive through `poll()`.
pub fn start_freecam(
    slug: &str,
    consoles: &str,
    fps_cap: u32,
    skip_warmup: bool,
    repeats: u32,
    wait_idle: bool,
) -> Result<Value, String> {
    if queue_active() || builds::is_building() {
        return Err("Wait for the queue or build to finish.".into());
    }
    let slug = slug.trim().to_string();
    if slug.is_empty() {
        return Err("Choose a build first.".into());
    }
    let consoles = consoles.trim().to_string();
    let app: &'static AppState = &APP_STATE;
    let task = freecam_run::start_freecam_for_egui(
        Arc::clone(&*SINK),
        app,
        slug,
        consoles,
        fps_cap,
        skip_warmup,
        repeats,
        wait_idle,
    );
    RUNTIME.spawn(async move {
        let answer = match task.await {
            Ok(answer) => answer,
            Err(message) => json!({"ok": false, "message": message}),
        };
        let ok = answer.get("ok").and_then(Value::as_bool).unwrap_or(false);
        let message = answer.get("message").and_then(Value::as_str).unwrap_or("").to_string();
        push_event("freecam:start", json!({"ok": ok, "message": message, "name": answer.get("name").cloned().unwrap_or(Value::Null)}));
    });
    Ok(json!({"ok": true, "message": "Starting Freecam"}))
}

/// Starts the route recorder with the chosen build and console. `both` records
/// with Series S, as the desktop page does.
pub fn start_recorder(slug: &str, console: &str, fps_cap: u32) -> Result<Value, String> {
    if queue_active() || builds::is_building() {
        return Err("Wait for the queue or build to finish.".into());
    }
    let slug = slug.trim().to_string();
    if slug.is_empty() {
        return Err("Choose a build first.".into());
    }
    let console = match console.trim() {
        "both" => "series-s".to_string(),
        other => other.to_string(),
    };
    {
        let mut recorder = RECORDER
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *recorder = json!({"phase": "starting", "text": "", "error": "", "seconds": 0});
    }
    push_event(
        "recorder:state",
        json!({"phase": "starting", "text": "", "error": "", "seconds": 0}),
    );
    let app: &'static AppState = &APP_STATE;
    let task =
        freecam_run::start_recorder_for_egui(Arc::clone(&*SINK), app, slug, console, fps_cap);
    RUNTIME.spawn(async move {
        let error = match task.await {
            Ok(answer) if answer.get("ok").and_then(Value::as_bool) == Some(true) => None,
            Ok(answer) => Some(
                answer
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("The recorder did not start.")
                    .to_string(),
            ),
            Err(message) => Some(message),
        };
        if let Some(message) = error {
            let payload = json!({"phase": "", "text": "", "error": message, "seconds": 0});
            {
                let mut recorder = RECORDER
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *recorder = payload.clone();
            }
            push_event("recorder:state", payload);
        }
    });
    Ok(json!({"ok": true}))
}

/// Sends one command to the running route recorder: `record`, `end`, `save`,
/// `discard` or `stop`.
pub fn tell_recorder(what: &str, name: &str) -> Result<Value, String> {
    let order = routes::order(what, name)?;
    let recorder = APP_STATE.recorder.lock().map_err(|err| err.to_string())?;
    let sent = recorder
        .as_ref()
        .and_then(|orders| orders.send(order).ok())
        .is_some();
    if sent {
        Ok(json!({"ok": true}))
    } else {
        Err("The route recorder is not running.".into())
    }
}

/// Asks the active flight or recording to stop. The result arrives as a
/// `freecam:abort` event.
pub fn abort() -> Result<Value, String> {
    let app: &'static AppState = &APP_STATE;
    let task = freecam_run::abort_flight(app);
    RUNTIME.spawn(async move {
        let answer = match task.await {
            Ok(answer) => answer,
            Err(message) => json!({"ok": false, "message": message}),
        };
        let ok = answer.get("ok").and_then(Value::as_bool).unwrap_or(false);
        let message = answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        push_event("freecam:abort", json!({"ok": ok, "message": message}));
    });
    Ok(json!({"ok": true, "message": "Abort requested"}))
}

static LAST_LINE: Mutex<String> = Mutex::new(String::new());
static QUEUE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn queue_active() -> bool {
    QUEUE.load(std::sync::atomic::Ordering::Acquire)
}
pub(super) fn last_line() -> String {
    LAST_LINE.lock().map(|s| s.clone()).unwrap_or_default()
}

fn queue_ids(project: &Value, selected: &[String]) -> Vec<String> {
    project["run_queue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["paused"] != true)
        .filter_map(|row| row["id"].as_str())
        .filter(|id| !id.is_empty() && (selected.is_empty() || selected.iter().any(|s| s == id)))
        .map(str::to_owned)
        .collect()
}

pub fn start_queue(selected: &[String]) -> Result<(), String> {
    let ids = queue_ids(active_project(&read_state()), selected);
    if ids.is_empty() {
        return Err("No unpaused builds to run.".into());
    }
    if builds::is_building()
        || is_running()
        || QUEUE.swap(true, std::sync::atomic::Ordering::AcqRel)
    {
        return Err("Another run or build is active.".into());
    }
    let lock = match run_record::lock_for_app() {
        Ok(lock) => lock,
        Err(e) => {
            QUEUE.store(false, std::sync::atomic::Ordering::Release);
            return Err(e);
        }
    };
    if let Ok(mut flag) = APP_STATE.abort_flag.lock() {
        *flag = false;
    }
    RUNTIME.spawn(async move {
        let _lock = lock;
        let mut first = true;
        for id in ids {
            if cancelled() {
                break;
            }
            let state = read_state();
            let project = active_project(&state);
            let Some(item) = project["run_queue"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|row| row["id"] == id && row["paused"] != true)
            else {
                continue;
            };
            match prepare_and_run(project, item, &id, first).await {
                Ok(true) => first = false,
                Ok(false) => break,
                Err(message) => {
                    set_queue_status(
                        Some(&id),
                        if cancelled() { "cancelled" } else { "error" },
                        &message,
                    );
                    push_event("run:log", json!({"line": message}));
                    if cancelled() {
                        break;
                    }
                }
            }
        }
        QUEUE.store(false, std::sync::atomic::Ordering::Release);
    });
    Ok(())
}

fn cancelled() -> bool {
    APP_STATE
        .abort_flag
        .lock()
        .map(|flag| *flag)
        .unwrap_or(true)
}

async fn prepare_and_run(project: &Value, item: &Value, id: &str, first: bool) -> Result<bool, String> {
    let slug = item["slug"].as_str().filter(|s| !s.is_empty()).ok_or("Missing build slug.")?;
    if !resolve_executable_path(project, item, slug).is_empty() {
        return run_item(project, item.clone(), id, first).await;
    }
    if build_source_for(project, item, slug).trim().is_empty() {
        return Err("Executable missing. Edit this build to select its executable.".into());
    }
    set_queue_status(Some(id), "building", "");
    builds::build_for_run(slug).await?;
    if cancelled() { return Err("Cancelled.".into()); }
    let refreshed = read_state();
    let project = active_project(&refreshed);
    let Some(row) = project["run_queue"].as_array().into_iter().flatten()
        .find(|row| row["id"] == id && row["slug"] == slug) else { return Ok(true); };
    if row["paused"] == true {
        set_queue_status(Some(id), "queued", "");
        return Ok(true);
    }
    if resolve_executable_path(project, row, slug).is_empty() {
        return Err("Build finished without a usable executable.".into());
    }
    run_item(project, row.clone(), id, first).await
}

async fn run_item(project: &Value, item: Value, id: &str, first: bool) -> Result<bool, String> {
    let state = &*APP_STATE;
    let sink = Arc::clone(&*SINK);
    if item_kit(project, &item) == "freecam" {
        let flight = freecam_run::queued_flight(sink, state, item, id.to_owned())?;
        if cancelled() {
            return Err("Cancelled.".into());
        }
        set_queue_status(Some(id), "running", "");
        return Ok(flight
            .run(run_record::runs(), vec![benchmark_console(project)], None)
            .await);
    }
    if let Some(problem) = capture_problem(project, session_user::may_record_frames()) {
        return Err(problem);
    }
    let mut prepared = prepare_run_for(Some(id.to_owned()), false)?;
    if first {
        if let Some(note) = clear_old_stop(&prepared.guard_stop_root)? {
            prepared.pre_run_notes.push(note);
        }
    }
    for note in &prepared.pre_run_notes {
        sink.send("run:log", json!({"line":note}));
    }
    if cancelled() {
        return Err("Cancelled.".into());
    }
    let child = spawn_run_under_lock(&state.build_active, &state.job_pid, &mut prepared.command)?;
    if let Ok(mut t) = state.started_at.lock() {
        *t = Some(Instant::now());
    }
    if let Ok(mut status) = state.job_status.lock() {
        *status = json!({"running":true,"state":"RUNNING","label":prepared.kit_label});
    }
    let ctx = RunContext {
        sink,
        app: None,
        job_pid: state.job_pid.clone(),
        job_status: state.job_status.clone(),
        queue_running: state.queue_running.clone(),
        abort_flag: state.abort_flag.clone(),
        started_at: state.started_at.clone(),
        build_active: state.build_active.clone(),
        _lock: None,
    };
    Ok(run_task_loop(ctx, child, prepared, false, None).await)
}

#[test]
fn queue_selection_preserves_order_and_skips_paused_rows() {
    let project = json!({"run_queue":[{"id":"b"},{"id":"pause","paused":true},{"id":"a"}]});
    assert_eq!(queue_ids(&project, &[]), ["b", "a"]);
    assert_eq!(queue_ids(&project, &["a".into(), "pause".into()]), ["a"]);
}

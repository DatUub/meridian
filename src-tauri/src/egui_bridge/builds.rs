//! Builds bridge for the native egui front end. It calls the same state helpers,
//! queue helpers, deletion code and build preparation code as the Tauri commands so
//! both windows share one build library, queue and configuration.
use super::*;
use serde_json::{json, Value};
use std::sync::{Arc, LazyLock, Mutex};

/// Last known build worker state, read by the Builds view while a build runs.
#[derive(Default, Clone)]
struct BuildState {
    running: bool,
    slug: String,
    name: String,
    line: String,
    log: String,
    last: String,
    ok: Option<bool>,
    seq: u64,
}

static BUILD: LazyLock<Mutex<BuildState>> = LazyLock::new(|| Mutex::new(BuildState::default()));

fn build_state() -> std::sync::MutexGuard<'static, BuildState> {
    BUILD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn note_build_line(raw: &str) {
    let line = raw.trim_end();
    if line.is_empty() {
        return;
    }
    let mut st = build_state();
    if !st.line.is_empty() && !st.log.ends_with('\n') {
        st.log.push('\n');
    }
    st.line = line.to_string();
    st.log.push_str(line);
    st.log.push('\n');
    if st.log.len() > 32_000 {
        let mut cut = st.log.len() - 24_000;
        while cut < st.log.len() && !st.log.is_char_boundary(cut) {
            cut += 1;
        }
        if let Some(next) = st.log[cut..].find('\n') {
            cut += next + 1;
        }
        st.log.drain(..cut);
    }
}

/// Build worker status for the Builds view: running, current line, log tail and last result.
pub fn builds_build_status() -> Value {
    let st = build_state();
    json!({
        "running": st.running,
        "slug": st.slug,
        "name": st.name,
        "line": st.line,
        "log": st.log,
        "last": st.last,
        "ok": st.ok,
        "seq": st.seq,
    })
}

/// The active build card from the shared store, wrapped into the bridge reply shape.
fn reply(answer: Value) -> Result<(Value, String), String> {
    let ok = answer.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let message = answer
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if ok {
        Ok((snapshot(), message))
    } else {
        Err(if message.is_empty() {
            "The build action failed.".to_string()
        } else {
            message
        })
    }
}

/// Adds one or more repository or release URLs to the active kit, exactly like `add_builds_batch`.
/// A browser tag is sent separately so it is pinned as `refs/tags/<tag>`.
pub fn builds_add(text: &str, tag: Option<&str>) -> Result<(Value, String), String> {
    let answer = crate::add_builds_batch(text.trim().to_string(), tag.map(str::to_string))?;
    reply(answer)
}

/// Registers a local executable (or a folder holding one, or a Linux run.sh) as a build.
pub fn builds_import_local(path: &str) -> Result<(Value, String), String> {
    let answer = crate::import_local_build(path.trim().to_string())?;
    reply(answer)
}

/// Removes a build and its files through the same `remove_build` the desktop window uses.
pub fn builds_delete(slug: &str) -> Result<(Value, String), String> {
    let slug = slug.trim();
    if slug.is_empty() {
        return Err("Select a build first.".to_string());
    }
    if build_state().running {
        return Err("Wait for the current build to finish before removing a build.".to_string());
    }
    if crate::run_record::runs().active().is_some() {
        return Err(
            "Wait for the current run, queue or build to finish before removing a build."
                .to_string(),
        );
    }
    let guard = cache_clean::hold(&NATIVE_STATE)?;
    let answer = crate::remove_build(slug)?;
    drop(guard);
    reply(answer)
}

/// Queues a build for the active kit with the same `enqueue_build` helper as the desktop window.
pub fn builds_enqueue(slug: &str) -> Result<(Value, String), String> {
    let answer = crate::enqueue_build(slug.trim().to_string())?;
    reply(answer)
}

/// Saves the per-build configuration (currently the NVIDIA heap profile) into the shared state.
pub fn builds_save_settings(
    slug: &str,
    nvidia_heap_mb: Option<u32>,
) -> Result<(Value, String), String> {
    let slug = slug.trim();
    if slug.is_empty() {
        return Err("Select a build first.".to_string());
    }
    let payload = json!({ "nvidia_heap_mb": nvidia_heap_mb });
    let config = crate::build_config_from_value(&payload);
    let _change = crate::changing_state();
    let mut st = crate::read_state();
    let idx = crate::active_index(&st);
    if !crate::write_build_config_to_state(&mut st, idx, slug, &config) {
        return Err(format!("Build not found: {slug}"));
    }
    crate::write_state(&st)?;
    let label = config
        .nvidia_heap_mb
        .map(|mb| format!("{mb} MB"))
        .unwrap_or_else(|| "Default".to_string());
    Ok((
        snapshot(),
        format!("Build settings saved for {slug}: NVIDIA heap {label}"),
    ))
}

/// What the NVIDIA driver currently holds for this build, for the configuration pills.
pub fn builds_heap_state(slug: &str) -> Value {
    match crate::nvidia_heap_target(slug.trim()) {
        Some((exe, mb)) => crate::nv_heap::status(&exe, mb),
        None => Value::Null,
    }
}

/// Applies the configured NVIDIA heap profile through UAC (or directly when elevated).
pub fn builds_apply_heap(slug: &str) -> Result<(Value, String), String> {
    let slug = slug.trim();
    if slug.is_empty() {
        return Err("Select a build first.".to_string());
    }
    if build_state().running || crate::run_record::runs().active().is_some() {
        return Err("Wait for the current run, queue or build to finish before changing the NVIDIA heap profile.".to_string());
    }
    let answer = crate::apply_nvidia_heap_blocking(slug)?;
    let ok = answer.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let message = answer
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if ok {
        Ok((snapshot(), message))
    } else {
        Err(if message.is_empty() {
            "Could not set the NVIDIA shader heap.".to_string()
        } else {
            message
        })
    }
}

/// Asks the repository of a build for a newer version, on a click only. Says whether there is one, and changes nothing.
/// It waits for the network, so a worker calls it.
pub fn builds_check_update(slug: &str) -> Result<(bool, String), String> {
    let project = crate::active_project(&crate::read_state()).clone();
    let info = crate::flight_zip::build_info_for(&project, slug.trim(), "", None);
    let text = |key: &str| info[key].as_str().unwrap_or_default();
    let name = if text("display").is_empty() { slug } else { text("display") };
    crate::build_updates::check(text("source"), text("version"), text("commit"))
        .map(|(newer, said)| (newer, format!("{name}: {said}")))
        .map_err(|why| format!("{name}: could not check for a newer version: {why}"))
}

/// Opens the build's folder in the system file manager.
pub fn builds_open_folder(slug: &str) -> Result<String, String> {
    let answer = crate::open_build_folder(slug.trim().to_string());
    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok("Opened build folder.".to_string())
    } else {
        Err(answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Could not open the build folder.")
            .to_string())
    }
}

/// Build Browser repository scan (only on explicit user action; nothing is fetched at startup).
pub fn builds_browse_forge() -> Result<Value, String> {
    tauri::async_runtime::block_on(crate::forge_browser::browse_forge_builds())
}

/// Latest version, OS and GPU hints for one Build Browser row.
pub fn builds_forge_details(full_name: &str) -> Result<Value, String> {
    tauri::async_runtime::block_on(crate::forge_browser::forge_repo_details(
        full_name.to_string(),
    ))
}

struct BuildSink;

impl flight_backend::EventSink for BuildSink {
    fn send(&self, event: &str, payload: Value) {
        if event == "run:log" {
            if let Some(line) = payload["line"].as_str() {
                note_build_line(line);
            }
        } else if event == "run:status" {
            let mut state = build_state();
            state.name = payload["name"].as_str().unwrap_or_default().to_owned();
            if payload["event"] == "BUILD_FINISHED" {
                state.running = false;
                state.ok = payload["ok"].as_bool();
                state.last = payload["detail"].as_str().unwrap_or_default().to_owned();
                state.seq = state.seq.wrapping_add(1);
            }
        }
    }

    fn continue_queue(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async {})
    }
}

pub(super) fn is_building() -> bool {
    build_state().running
}

pub fn builds_start_build(slug: &str) -> Result<(Value, String), String> {
    if flights::queue_active() {
        return Err("Wait for the queue to finish.".into());
    }
    let slug = slug.trim().to_string();
    begin_build(&slug)?;
    tauri::async_runtime::spawn(async move {
        let result = start_build_with_sink(Arc::new(BuildSink), &NATIVE_STATE, slug, None, None).await;
        let message = match result {
            Ok(v) if v["ok"] == true => return,
            Ok(v) => v["message"].as_str().unwrap_or("Build refused.").to_owned(),
            Err(error) => error,
        };
        note_build_line(&message);
        let mut state = build_state();
        state.running = false;
        state.ok = Some(false);
        state.last = message;
        state.seq = state.seq.wrapping_add(1);
    });
    Ok((snapshot(), "Preparing build…".into()))
}

fn begin_build(slug: &str) -> Result<(), String> {
    {
        let mut state = build_state();
        if state.running {
            return Err("A build is already running.".into());
        }
        *state = BuildState {
            running: true,
            slug: slug.to_owned(),
            name: slug.to_owned(),
            seq: state.seq.wrapping_add(1),
            ..Default::default()
        };
    }
    Ok(())
}

pub(super) async fn build_for_run(slug: &str) -> Result<(), String> {
    begin_build(slug)?;
    let (done, finished) = tokio::sync::oneshot::channel();
    let result = match start_build_with_sink(Arc::new(BuildSink), &NATIVE_STATE, slug.to_owned(), None, Some(done)).await {
        Ok(v) if v["ok"] == true => finished.await.unwrap_or_else(|_| Err("Build worker stopped.".into())),
        Ok(v) => Err(v["message"].as_str().unwrap_or("Build refused.").to_owned()),
        Err(message) => Err(message),
    };
    if let Err(message) = &result {
        let mut state = build_state();
        state.running = false;
        state.ok = Some(false);
        state.last = message.clone();
        state.seq = state.seq.wrapping_add(1);
    }
    result
}

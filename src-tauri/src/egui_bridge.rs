//! Small public bridge for the native egui front end. It calls the existing Meridian
//! core functions directly so both front ends share one state, queue, results and kit
//! store, without duplicating parsing or shelling out to our own CLI.
pub mod builds;
pub mod flights;
use super::flight_frames as frames_store;
use super::*;

static NATIVE_STATE: std::sync::LazyLock<AppState> = std::sync::LazyLock::new(AppState::default);

fn snapshot_with_status(status: &str) -> Value {
    let state = read_state();
    let project = active_project(&state);
    let mut data = full_state(project, &state, live_snapshot(), status);
    data["freecam"] = freecam_run::freecam_state_sync();
    data["pcSpec"] = pc_info::pc_spec_sync();
    data
}

/// Read only the active record on each tick, without rebuilding history or probing hardware.
pub fn live_snapshot() -> Value {
    let mut live = live_status(&NATIVE_STATE);
    if flights::queue_active() && live["running"] != true {
        live["running"] = json!(true);
        live["state"] = json!("PREPARING");
    }
    if live["running"] == true {
        live["line"] = json!(flights::last_line());
    }
    if builds::is_building() {
        live["line"] = builds::builds_build_status()["line"].clone();
    }
    live
}

/// Everything the egui views read: project, builds, queue, results, freecam history,
/// hardware spec, settings and version. One call keeps every tab on the same store.
pub fn snapshot() -> Value {
    snapshot_with_status("Ready")
}

/// Between two items of its queue nothing of this window runs, so the queue is asked too.
fn nothing_runs() -> Result<(), String> {
    if flights::queue_active() || builds::is_building() {
        return Err("Wait for the current build or queue to finish.".into());
    }
    kit_list_is_free(&NATIVE_STATE).map_err(str::to_string)
}

/// Changes the active kit through the same state field the Benchmarks and Results views read.
pub fn set_active_kit(label: &str) -> Result<Value, String> {
    let _change = changing_state();
    let mut state = read_state();
    let index = active_index(&state);
    let normalized = normalize_kit(label);
    state["projects"][index]["test_kit"] = json!(normalized);
    write_state(&state)?;
    Ok(snapshot())
}

pub fn add_kit(path: &str) -> Result<Value, String> {
    nothing_runs()?;
    let answer = add_kit_for(&NATIVE_STATE, Some(path.trim().to_string()))?;
    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(snapshot())
    } else {
        Err(answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Could not add kit")
            .to_string())
    }
}

pub fn remove_kit() -> Result<Value, String> {
    nothing_runs()?;
    let answer = remove_kit_for(&NATIVE_STATE)?;
    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(snapshot())
    } else {
        Err(answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Could not remove kit")
            .to_string())
    }
}

/// Saves the console the Run Queue and Benchmarks page use, through the same project field.
pub fn set_benchmark_console(console: &str) -> Result<Value, String> {
    nothing_runs()?;
    let _lock = run_record::lock_for_app()?;
    let _change = changing_state();
    let mut state = read_state();
    let index = active_index(&state);
    state["projects"][index]["benchmark_console"] = if console.trim().is_empty() {
        Value::Null
    } else {
        json!(freecam::Console::parse(console)?.id())
    };
    write_state(&state)?;
    Ok(snapshot())
}

/// Reorders, pauses or removes selected queue rows with the same helpers the Tauri commands use.
pub fn queue_action(action: &str, ids: &[String]) -> Result<Value, String> {
    match action {
        "up" => {
            reorder_queue(ids.to_vec(), -1)?;
        }
        "down" => {
            reorder_queue(ids.to_vec(), 1)?;
        }
        "pause" => {
            pause_resume_queue(ids.to_vec())?;
        }
        "remove" => {
            for id in ids {
                remove_queue_item(id.clone())?;
            }
        }
        other => return Err(format!("Unknown queue action: {other}")),
    }
    Ok(snapshot())
}

/// Moves one queue row to its new index after a drag-to-reorder drop.
pub fn queue_move(id: &str, to_index: usize) -> Result<Value, String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("Select a queue row first.".to_string());
    }
    let _change = changing_state();
    let mut state = read_state();
    let index = active_index(&state);
    let queue = state["projects"][index]["run_queue"]
        .as_array_mut()
        .ok_or("No run queue")?;
    let from = queue
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(id))
        .ok_or("Queue item no longer exists.")?;
    let item = queue.remove(from);
    let target = to_index.min(queue.len());
    queue.insert(target, item);
    write_state(&state)?;
    Ok(snapshot())
}

/// Frame series and CPU/GPU-limited shares of one saved Freecam run.
pub fn flight_frames(dir: &str) -> Value {
    frames_store::frames_for_egui(dir)
}

/// Apply only changed settings, so unrelated edits never opt into telemetry or MCP.
pub fn save_settings(changes: Value) -> Result<(), String> {
    let _change = changing_state();
    let mut st = read_state();
    apply_native_settings(&mut st, changes)?;
    write_state(&st)
}

fn apply_native_settings(st: &mut Value, mut changes: Value) -> Result<(), String> {
    let fields = changes.as_object_mut().ok_or("Invalid settings")?;
    for key in ["telemetry_enabled", "mcp_flights"] {
        if let Some(value) = fields.remove(key) {
            st[key] = json!(value.as_bool().ok_or("Expected an on/off setting")?);
        }
    }
    apply_project_settings(st, &changes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_settings_round_trip_without_changing_queue_or_kit() {
        let dir = build_repairs::ScratchFolder::new("native-settings").unwrap();
        let path = dir.0.join("state.json");
        let mut state = read_state_from(&path);
        state["projects"][0]["test_kit"] = json!("freecam");
        state["projects"][0]["run_queue"] = json!([{"id":"existing"}]);
        let patch = json!({
            "build_dir": "D:/Builds", "game": "D:/Game/game.exe",
            "source": "https://example.org/sample.git", "ref": "abc123",
            "theme": "nova-blue", "background_dim": 0.65,
            "background_blur": 8.0, "telemetry_enabled": true
        });
        apply_native_settings(&mut state, patch.clone()).unwrap();
        write_state_to(&path, &state).unwrap();
        let mut saved = read_state_from(&path);
        let project = active_project(&saved);
        for key in [
            "build_dir",
            "game",
            "source",
            "ref",
            "background_dim",
            "background_blur",
        ] {
            assert_eq!(project[key], patch[key], "{key}");
        }
        assert_eq!(project["test_kit"], "freecam");
        assert_eq!(project["run_queue"][0]["id"], "existing");
        assert!(project.get("telemetry_enabled").is_none());
        assert!(telemetry_enabled(&saved));
        assert_eq!(
            saved["theme"],
            resolve_theme_id("nova-blue", &load_themes())
        );
        apply_native_settings(&mut saved, json!({"telemetry_enabled":false})).unwrap();
        assert!(!telemetry_enabled(&saved));
    }
}

/// Keep the stable slug for history and change all references to the executable together.
pub fn edit_build(slug: &str, name: &str, exe: &str) -> Result<Value, String> {
    if flights::queue_active() {
        return Err("Wait for the queue to finish.".into());
    }
    let _guard = cache_clean::hold(&NATIVE_STATE)?;
    let change = changing_state();
    let mut state = read_state();
    let idx = active_index(&state);
    edit_build_in(&mut state["projects"][idx], slug, name.trim(), exe.trim())?;
    write_state(&state)?;
    drop(change);
    drop(_guard);
    Ok(snapshot())
}

fn edit_build_in(project: &mut Value, slug: &str, name: &str, exe: &str) -> Result<(), String> {
    if slug.is_empty() || name.is_empty() {
        return Err("A build name is required.".into());
    }
    let card = project_builds(project)
        .into_iter()
        .find(|card| card["slug"] == slug)
        .ok_or("Build no longer exists.")?;
    if card["blocked"] == true {
        return Err("This build is blocked.".into());
    }
    if let Some(reason) = blocked_build_reason(slug, name, exe) {
        return Err(reason);
    }
    let file = Path::new(exe);
    if !exe.is_empty() && !file.is_file() {
        return Err("Choose an existing executable.".into());
    }
    if exe.is_empty() && card["path"] != "not built yet" {
        return Err("Choose a replacement executable.".into());
    }
    for item in project["run_queue"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|item| item["slug"] == slug)
    {
        item["name"] = json!(name);
        if !exe.is_empty() && card["path"] != exe {
            item["exe_path"] = json!(exe);
        }
    }
    if project["build_registry"][slug].is_object() {
        project["build_registry"][slug]["name"] = json!(name);
    }
    if !exe.is_empty() {
        if !project["local_builds"].is_array() {
            project["local_builds"] = json!([]);
        }
        let locals = project["local_builds"].as_array_mut().unwrap();
        let index = locals
            .iter()
            .position(|l| l["slug"] == slug)
            .unwrap_or_else(|| {
                locals.push(json!({"slug":slug, "version":card["revision"]}));
                locals.len() - 1
            });
        let local = &mut locals[index];
        local["name"] = json!(name);
        local["exe"] = json!(exe);
        local["root"] = json!(file.parent());
        local["sha256"] = json!(sha256_file(file));
    }
    Ok(())
}

#[test]
fn editing_a_build_preserves_queue_ids_and_updates_its_executable() {
    let dir = build_repairs::ScratchFolder::new("edit-build").unwrap();
    let exe = dir.0.join("demo.exe");
    fs::write(&exe, b"MZ").unwrap();
    let mut project =
        json!({"build_dir":dir.0,"run_queue":[{"id":"keep","slug":"demo","name":"Old"}]});
    edit_build_in(&mut project, "demo", "New", exe.to_str().unwrap()).unwrap();
    assert_eq!(project["run_queue"][0]["id"], "keep");
    assert_eq!(project["run_queue"][0]["exe_path"], json!(exe));
    assert_eq!(project["local_builds"][0]["exe"], json!(exe));
    assert_eq!(project_builds(&project)[0]["name"], "New");
}

pub fn current_queue() -> Value {
    json!(queue_rows(active_project(&read_state())))
}

pub fn shader_cache_report(old_only: bool, preview: bool) -> Result<Value, String> {
    if flights::queue_active() || builds::is_building() {
        return Err("Wait for the queue or build to finish.".into());
    }
    let answer = tauri::async_runtime::block_on(cache_clean::clean_for_window(old_only, preview, &NATIVE_STATE))?;
    if answer["ok"] == true { Ok(answer) } else { Err(answer["message"].as_str().unwrap_or("Cache scan failed.").into()) }
}

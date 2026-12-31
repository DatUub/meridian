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
    data["pcSpec"] = pc_spec(true).unwrap_or_else(|| json!({"pending": true}));
    for key in [LOAD_ERROR, SETTINGS_LOST] {
        if let Some(message) = state.get(key) { data[key] = message.clone(); }
    }
    data
}

/// This PC, once Windows has said what it is. That takes some seconds the first time, so a worker asks for it.
/// `ask`: start it when there is no answer yet. One that failed is asked for again with the next snapshot.
fn pc_spec(ask: bool) -> Option<Value> {
    enum Spec { Unknown, Asked, Known(Value) }
    static SPEC: Mutex<Spec> = Mutex::new(Spec::Unknown);
    let hold = || SPEC.lock().unwrap_or_else(|broken| broken.into_inner());
    let mut spec = hold();
    match &*spec {
        Spec::Known(known) => {
            let known = known.clone();
            // Nothing in it: shown as it is, and asked for again.
            if ask && known.as_object().is_none_or(|known| known.is_empty()) { *spec = Spec::Unknown; }
            Some(known)
        }
        Spec::Unknown if ask => {
            *spec = Spec::Asked;
            std::thread::spawn(move || {
                let known = std::panic::catch_unwind(pc_info::pc_spec_sync).unwrap_or_else(|_| json!({}));
                *hold() = Spec::Known(known);
            });
            None
        }
        _ => None,
    }
}

/// For the tick of a window whose snapshot came before the answer.
pub fn pc_spec_when_known() -> Option<Value> {
    pc_spec(false)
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

/// To be called once, before the first snapshot of a window.
pub fn settle_rows_at_start() {
    settle_interrupted_rows();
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
        "pause" => set_queue_paused(ids, true)?,
        "resume" => set_queue_paused(ids, false)?,
        "remove" => {
            for id in ids {
                remove_queue_item(id.clone())?;
            }
        }
        other => return Err(format!("Unknown queue action: {other}")),
    }
    Ok(snapshot())
}

fn set_queue_paused(ids: &[String], paused: bool) -> Result<(), String> {
    let _change = changing_state();
    let mut state = read_state();
    let index = active_index(&state);
    mark_paused(&mut state["projects"][index], ids, paused);
    write_state(&state)
}

/// Gives these rows the wanted state. Turned over one by one, a mixed selection only swapped its rows.
fn mark_paused(project: &mut Value, ids: &[String], paused: bool) {
    for row in project["run_queue"].as_array_mut().into_iter().flatten() {
        if row["id"].as_str().is_some_and(|id| ids.iter().any(|chosen| chosen == id)) {
            row["paused"] = json!(paused);
        }
    }
}

#[test]
fn pausing_a_mixed_selection_gives_all_its_rows_the_same_state() {
    let mut project = json!({"run_queue": [{"id": "a", "paused": true}, {"id": "b", "paused": false}, {"id": "c"}, {"id": "other"}]});
    let chosen = ["a".to_string(), "b".to_string(), "c".to_string()];
    let states = |project: &Value| project["run_queue"].as_array().unwrap().iter().map(|row| row["paused"].as_bool()).collect::<Vec<_>>();
    mark_paused(&mut project, &chosen, true);
    assert_eq!(states(&project), [Some(true), Some(true), Some(true), None]);
    mark_paused(&mut project, &chosen, false);
    assert_eq!(states(&project), [Some(false), Some(false), Some(false), None]);
}

/// Takes in a results ZIP that somebody else made. It reads the whole ZIP, so a worker calls it.
pub fn import_results(zip: &str) -> Result<(Value, String), String> {
    nothing_runs()?;
    let _lock = run_record::lock_for_app()?;
    let state = read_state();
    let project = active_project(&state);
    let runs: Vec<PathBuf> = project["imports"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    let (kit_run, message) = results_import::take(Path::new(zip.trim()), &work_dir(project), &runs)?;
    if let Some(copy) = kit_run {
        let _change = changing_state();
        let mut state = read_state();
        let index = active_index(&state);
        let imports = &mut state["projects"][index]["imports"];
        if !imports.is_array() {
            *imports = json!([]);
        }
        if let Some(imports) = imports.as_array_mut() {
            imports.push(json!(copy.to_string_lossy()));
        }
        write_state(&state)?;
    }
    Ok((snapshot(), message))
}

/// Writes the results that the window shows into a table for a spreadsheet.
pub fn save_results_csv(snapshot: &Value, file: &Path) -> Result<String, String> {
    let text = results_csv::of(snapshot).ok_or("There are no results to export.")?;
    fs::write(file, text).map_err(|err| format!("Could not write {}: {err}", display_path(file)))?;
    Ok(format!("Saved the results to {}.", display_path(file)))
}

/// Lets the user's Windows account record frame times without administrator rights. It returns when the prompt of
/// Windows is answered, so a worker calls it.
pub fn allow_recording() -> Result<String, String> {
    let answer = tauri::async_runtime::block_on(allow_without_admin());
    let message = answer["message"].as_str().unwrap_or_default().to_string();
    if answer["ok"] == true { Ok(message) } else { Err(message) }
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
    apply_native_settings(&mut st, changes, &app_data_dir().join("backgrounds"))?;
    write_state(&st)
}

fn apply_native_settings(st: &mut Value, mut changes: Value, backgrounds: &Path) -> Result<(), String> {
    let fields = changes.as_object_mut().ok_or("Invalid settings")?;
    if let Some(value) = fields.remove("background_image") {
        let path = value.as_str().ok_or("Expected a path")?;
        let kept = if path.trim().is_empty() { String::new() } else { keep_background(path, backgrounds)?.to_string_lossy().into_owned() };
        let index = active_index(st);
        st["projects"][index]["background_image"] = json!(kept);
    }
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
        apply_native_settings(&mut state, patch.clone(), &dir.0).unwrap();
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
        apply_native_settings(&mut saved, json!({"telemetry_enabled":false}), &dir.0).unwrap();
        assert!(!telemetry_enabled(&saved));
    }

    #[test]
    fn a_background_chosen_in_the_window_is_kept() {
        let dir = build_repairs::ScratchFolder::new("native-background").unwrap();
        let (chosen, kept) = (dir.0.join("mine.PNG"), dir.0.join("backgrounds"));
        fs::write(&chosen, "picture").unwrap();
        let mut state = read_state_from(&dir.0.join("state.json"));
        apply_native_settings(&mut state, json!({"background_image": chosen}), &kept).unwrap();
        let saved = PathBuf::from(state["projects"][0]["background_image"].as_str().unwrap());
        assert_eq!((saved.parent(), fs::read_to_string(&saved).unwrap()), (Some(kept.as_path()), "picture".to_string()));
        // The kept one again, then one that cannot be used, then none.
        apply_native_settings(&mut state, json!({"background_image": saved}), &kept).unwrap();
        assert_eq!(fs::read_to_string(&saved).unwrap(), "picture");
        fs::write(dir.0.join("no.txt"), "x").unwrap();
        assert!(apply_native_settings(&mut state, json!({"background_image": dir.0.join("no.txt")}), &kept).is_err());
        assert_eq!(state["projects"][0]["background_image"], json!(saved));
        apply_native_settings(&mut state, json!({"background_image": ""}), &kept).unwrap();
        assert_eq!(state["projects"][0]["background_image"], "");
    }
}

/// Keep the stable slug for history and change all references to the executable together. Only another program for a
/// repository's build gets a slug of its own; `edited` in the answer is the slug that has the changes.
pub fn edit_build(slug: &str, name: &str, exe: &str) -> Result<Value, String> {
    if flights::queue_active() {
        return Err("Wait for the queue to finish.".into());
    }
    let _guard = cache_clean::hold(&NATIVE_STATE)?;
    let change = changing_state();
    let mut state = read_state();
    let idx = active_index(&state);
    let edited = edit_build_in(&mut state["projects"][idx], slug, name.trim(), exe.trim())?;
    write_state(&state)?;
    drop(change);
    drop(_guard);
    let mut data = snapshot();
    data["edited"] = json!(edited);
    Ok(data)
}

fn edit_build_in(project: &mut Value, slug: &str, name: &str, exe: &str) -> Result<String, String> {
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
    // The card does not know an address that only its queue row has. A local build can have a word there, not an address.
    let row = project["run_queue"].as_array().into_iter().flatten().find(|row| row["slug"] == slug).cloned()
        .unwrap_or_else(|| json!({"slug": slug}));
    let source = build_source_for(project, &row, slug);
    let from_repository = source.contains("://") || source.trim_start().starts_with("git@");
    if from_repository && !exe.is_empty() && Path::new(card["path"].as_str().unwrap_or_default()) != file {
        return use_another_program(project, &card, &source, name, file);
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
    if from_repository {
        // Only the shown name is new. An entry in `local_builds` pinned the build to the version it has today.
        for local in project["local_builds"].as_array_mut().into_iter().flatten().filter(|local| local["slug"] == slug) {
            local["name"] = json!(name);
        }
        if !project["build_registry"].is_object() {
            project["build_registry"] = json!({});
        }
        if !project["build_registry"][slug].is_object() {
            project["build_registry"][slug] = json!({"slug": slug});
        }
        project["build_registry"][slug]["name"] = json!(name);
        return Ok(slug.to_string());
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
                locals.push(json!({"slug":slug, "version":"local"}));
                locals.len() - 1
            });
        let local = &mut locals[index];
        local["name"] = json!(name);
        local["exe"] = json!(exe);
        local["root"] = json!(file.parent());
        local["sha256"] = json!(sha256_file(file));
    }
    Ok(slug.to_string())
}

/// Flies another program in place of a repository's build. Version, commit and source are found by the slug, and they
/// say nothing of this program, so it becomes a local build with its own slug, as an imported one is. The queue rows
/// keep their ids and go over to it. The repository's build, at `source`, stays in the list.
fn use_another_program(project: &mut Value, card: &Value, source: &str, name: &str, exe: &Path) -> Result<String, String> {
    let digest = sha256_file(exe);
    if digest.is_empty() {
        return Err(format!("Macabre Bench Tool could not read {}, so the build was not changed.", display_path(exe)));
    }
    let own = card["slug"].as_str().unwrap_or_default();
    let slug = format!("{own}-{}", &digest[..digest.len().min(6)]);
    let row = project["run_queue"].as_array().into_iter().flatten().find(|row| row["slug"] == own).cloned();
    if let Some(row) = row.filter(|_| project["build_registry"][own]["source"].as_str().is_none_or(|source| source.trim().is_empty())) {
        // Only its rows knew the address.
        remember_added_build(project, own, card["name"].as_str().unwrap_or(own), source, row["revision"].as_str().unwrap_or("latest"));
    }
    if !project["local_builds"].is_array() {
        project["local_builds"] = json!([]);
    }
    let locals = project["local_builds"].as_array_mut().unwrap();
    locals.retain(|local| local["slug"] != slug.as_str());
    locals.push(json!({
        "slug": slug,
        "name": name,
        "exe": exe,
        "root": exe.parent(),
        "version": "local",
        "sha256": digest,
        "nvidia_heap_mb": card["nvidia_heap_mb"],
    }));
    for row in project["run_queue"].as_array_mut().into_iter().flatten().filter(|row| row["slug"] == own) {
        row["slug"] = json!(slug);
        row["name"] = json!(name);
        row["revision"] = json!("local");
        row["source"] = json!("");
        row["exe_path"] = json!(exe);
    }
    Ok(slug)
}

#[test]
fn renaming_a_repository_build_changes_only_its_name() {
    let dir = build_repairs::ScratchFolder::new("rename-build").unwrap();
    let exe = dir.0.join("demo.exe");
    fs::write(&exe, b"MZ").unwrap();
    let row = json!({"id": "keep", "slug": "demo", "name": "Old", "revision": "latest", "source": "https://example.org/demo.git", "exe_path": exe});
    let mut project = json!({"build_dir": dir.0, "run_queue": [row]});
    assert_eq!(edit_build_in(&mut project, "demo", "New", exe.to_str().unwrap()).unwrap(), "demo");
    let mut renamed = row.clone();
    renamed["name"] = json!("New");
    assert_eq!(project["run_queue"], json!([renamed]));
    assert!(project["local_builds"].is_null(), "no entry that pins a version");
    assert_eq!(project["build_registry"]["demo"], json!({"slug": "demo", "name": "New"}));
}

#[test]
fn another_program_does_not_carry_the_version_of_the_repository() {
    let dir = build_repairs::ScratchFolder::new("other-program").unwrap();
    let exe = dir.0.join("mine.exe");
    fs::write(&exe, b"MZ").unwrap();
    fs::create_dir_all(dir.0.join("build-info")).unwrap();
    fs::write(dir.0.join("build-info/demo.json"), r#"{"ready":true,"display":"Demo","version":"v2","commit":"abc1234","source":"https://example.org/demo.git"}"#).unwrap();
    let mut project = json!({"build_dir": dir.0, "run_queue": [
        {"id": "keep", "slug": "demo", "name": "Demo", "revision": "v2", "source": "https://example.org/demo.git"},
        {"id": "other", "slug": "other", "name": "Other"}]});
    let slug = edit_build_in(&mut project, "demo", "Mine", exe.to_str().unwrap()).unwrap();
    assert!(slug.starts_with("demo-"), "{slug}");
    let row = &project["run_queue"][0];
    assert_eq!((&row["id"], &row["slug"], &row["revision"], &row["exe_path"]), (&json!("keep"), &json!(slug), &json!("local"), &json!(exe)));
    assert_eq!(project["run_queue"][1]["slug"], "other");
    let info = flight_zip::build_info_for(&project, &slug, "Mine", None);
    assert_eq!((&info["version"], &info["source"]), (&json!("local"), &json!("")));
    assert_eq!(info["commit"], json!(sha256_file(&exe)));
    let names = |project: &Value| ["demo", slug.as_str()].map(|slug| project_builds(project).iter().find(|card| card["slug"] == slug).unwrap()["name"].clone());
    assert_eq!(names(&project), ["Demo", "Mine"]);
    // Not in the queue any more, the build of the repository has its name from the Build's record until it gets another.
    edit_build_in(&mut project, "demo", "Demo 2", "").unwrap();
    assert_eq!(names(&project), ["Demo 2", "Mine"]);
}

#[test]
fn a_repository_that_only_the_queue_knew_stays_in_the_list() {
    let dir = build_repairs::ScratchFolder::new("row-address").unwrap();
    let exe = dir.0.join("mine.exe");
    fs::write(&exe, b"MZ").unwrap();
    let mut project = json!({"build_dir": dir.0, "run_queue": [{"id": "keep", "slug": "demo", "name": "Demo", "revision": "v2", "source": "https://example.org/demo.git"}]});
    let slug = edit_build_in(&mut project, "demo", "Mine", exe.to_str().unwrap()).unwrap();
    assert_ne!(slug, "demo");
    assert_eq!(project["build_registry"]["demo"], json!({"slug": "demo", "name": "Demo", "source": "https://example.org/demo.git", "revision": "v2"}));
}

#[test]
fn an_imported_build_keeps_its_slug_with_another_program() {
    let dir = build_repairs::ScratchFolder::new("imported-build").unwrap();
    let exe = dir.0.join("mine.exe");
    fs::write(&exe, b"MZ").unwrap();
    for source in ["", "LOCAL"] {
        let mut project = json!({"build_dir": dir.0,
            "run_queue": [{"id": "keep", "slug": "mine-1", "name": "Mine", "revision": "local", "source": source}],
            "local_builds": [{"slug": "mine-1", "name": "Mine", "exe": "gone.exe", "version": "local"}]});
        assert_eq!(edit_build_in(&mut project, "mine-1", "Mine 2", exe.to_str().unwrap()).unwrap(), "mine-1");
        let local = &project["local_builds"][0];
        assert_eq!((&local["name"], &local["exe"], &local["version"]), (&json!("Mine 2"), &json!(exe), &json!("local")));
        assert_eq!(project["run_queue"][0]["exe_path"], json!(exe));
    }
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

//! Built-in read-only actions, meridian-cli syntax and MCP connection details.
use crate::app::MeridianApp;
use crate::data::{active_kit, arr, bool_at, clean_path, first_text, obj, outcome_label, s};
use crate::theme::{Palette, Tone};
use crate::widgets::{self, ButtonKind};
use eframe::egui::{
    self, Align, CollapsingHeader, Frame, Label, Layout, Margin, RichText, ScrollArea, TextEdit,
    TextWrapMode, Ui, Vec2,
};
use meridian_lib::egui_bridge as bridge;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CliAction {
    Info,
    Builds,
    Queue,
    Tracks,
    Runs,
    Status,
    Parity,
}

impl CliAction {
    const ALL: [CliAction; 7] = [
        CliAction::Info,
        CliAction::Builds,
        CliAction::Queue,
        CliAction::Tracks,
        CliAction::Runs,
        CliAction::Status,
        CliAction::Parity,
    ];

    fn label(self) -> &'static str {
        match self {
            CliAction::Info => "Info",
            CliAction::Builds => "Builds",
            CliAction::Queue => "Queue",
            CliAction::Tracks => "Tracks",
            CliAction::Runs => "Runs",
            CliAction::Status => "Status",
            CliAction::Parity => "Parity",
        }
    }

    fn description(self) -> &'static str {
        match self {
            CliAction::Info => "Active kit, chosen track, counts and the active run.",
            CliAction::Builds => "All builds with slugs, revisions and status.",
            CliAction::Queue => "Queued builds in order, with kit and status.",
            CliAction::Tracks => "Available Freecam tracks and routes.",
            CliAction::Runs => "Recent Freecam flights and Activity Kit runs.",
            CliAction::Status => "State and result of the active or selected run.",
            CliAction::Parity => "Saved gate receipt of the selected run.",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            CliAction::Info => "Show the active kit, track, counts and active run",
            CliAction::Builds => "List all builds with their slugs",
            CliAction::Queue => "List the run queue with kit and status",
            CliAction::Tracks => "List tracks and routes for Freecam",
            CliAction::Runs => "List recent runs with FPS, gates and run IDs",
            CliAction::Status => "Show the active run, or the run ID in the field above",
            CliAction::Parity => "Show the gate receipt of the run ID, or the newest run",
        }
    }
}

#[derive(Default)]
pub(crate) struct CliToolsState {
    action: Option<CliAction>,
    output: String,
    run_id: String,
    copied: bool,
}

impl MeridianApp {
    pub(crate) fn view_tools(&mut self, ui: &mut Ui) {
        let p = self.palette.clone();
        if !self.show_mcp {
            self.view_cli_tools(ui, &p);
            return;
        }
        let settings = obj(&self.snapshot, "settings");
        let platform = s(obj(&self.snapshot, "project"), "platform");
        let windows = !platform.eq_ignore_ascii_case("linux");
        let suffix = if windows { ".exe" } else { "" };
        let cli = clean_path(s(settings, "cliPath"));
        let mcp = clean_path(s(settings, "mcpPath"));
        let cli_present = !cli.trim().is_empty();
        let mcp_present = !mcp.trim().is_empty();
        let folder = if windows { "C:\\Path\\To\\" } else { "/path/to/" };
        let server = if mcp_present { mcp.clone() } else { format!("{folder}meridian-mcp{suffix}") };
        let cli_fallback = format!("{folder}meridian-cli{suffix}");
        let cli_target = if cli_present { cli.clone() } else { cli_fallback.clone() };
        let mcp_args: Vec<String> = if mcp_present {
            Vec::new()
        } else {
            vec!["--cli".to_string(), cli_target.clone()]
        };
        let config = if mcp_args.is_empty() {
            format!(
                "{{\n  \"mcpServers\": {{\n    \"meridian\": {{\n      \"command\": \"{}\"\n    }}\n  }}\n}}",
                server.replace('\\', "\\\\")
            )
        } else {
            format!(
                "{{\n  \"mcpServers\": {{\n    \"meridian\": {{\n      \"command\": \"{}\",\n      \"args\": [\"--cli\", \"{}\"]\n    }}\n  }}\n}}",
                server.replace('\\', "\\\\"),
                cli_target.replace('\\', "\\\\")
            )
        };
        let flights_allowed = bool_at(settings, "mcp_flights");

        widgets::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    widgets::heading(ui, &p, "AI assistants (MCP)", 14.0);
                    widgets::muted(
                        ui,
                        &p,
                        "Once it is set up, ask your assistant in your own words, such as \"fly LarpRTX on Series S and tell me the result\".",
                        12.0,
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if flights_allowed {
                        widgets::status_badge(ui, &p, "Can start runs", Tone::Green, true);
                    } else {
                        widgets::status_badge(ui, &p, "Read-only", Tone::Neutral, true);
                    }
                });
            });
            ui.add_space(8.0);
            info_row(ui, &p, "Server", &server);
            info_row(ui, &p, "CLI", &cli_target);
            info_row(ui, &p, "Starting runs", if flights_allowed { "On. Your assistant may start Freecam flights and Activity Kit runs." } else { "Off by default. Your assistant can only read states and results; enable run access in Settings to let it start runs." });
            if !mcp_present {
                ui.add_space(4.0);
                widgets::muted(
                    ui,
                    &p,
                    "meridian-mcp is a separate program and not in the release ZIP. Build it once from github.com/ERROR890/meridian-mcp, then copy it next to Macabre-Bench-Tool.exe.",
                    11.5,
                );
            }
            ui.add_space(8.0);
            widgets::section_label(ui, &p, "ADD IT TO YOUR ASSISTANT");
            ui.add_space(3.0);
            let target_line = if mcp_args.is_empty() {
                quote_if_needed(&server)
            } else {
                format!("{} --cli {}", quote_if_needed(&server), quote_if_needed(&cli_target))
            };
            code_line(ui, &p, &format!("claude mcp add --scope user meridian -- {target_line}"), "claude_mcp");
            ui.add_space(4.0);
            code_line(ui, &p, &format!("opencode mcp add --global meridian -- {target_line}"), "opencode_mcp");
            ui.add_space(8.0);
            widgets::section_label(ui, &p, "MCP SETTINGS JSON");
            ui.add_space(3.0);
            code_block_multiline(ui, &p, &config, "mcp_json");
            ui.add_space(6.0);
            widgets::muted(ui, &p, "Select a command or configuration block to copy it.", 11.5);
        });
    }

    fn view_cli_tools(&mut self, ui: &mut Ui, p: &Palette) {
        let settings = obj(&self.snapshot, "settings");
        let platform = s(obj(&self.snapshot, "project"), "platform").to_string();
        let windows = !platform.eq_ignore_ascii_case("linux");
        let suffix = if windows { ".exe" } else { "" };
        let cli = clean_path(s(settings, "cliPath"));
        let cli_present = !cli.trim().is_empty();
        let prefix = if windows { ".\\" } else { "./" };

        let mut run_action: Option<CliAction> = None;
        {
            let state = &mut self.cli_tools;
            widgets::card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        widgets::heading(ui, p, "Built-in actions", 14.0);
                        widgets::muted(
                            ui,
                            p,
                            "Read-only views computed directly from the app's local state. No terminal or subprocess is started.",
                            12.0,
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        widgets::status_badge(ui, p, "In-process", Tone::Info, true);
                    });
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for action in CliAction::ALL {
                        let active = state.action == Some(action);
                        let kind = if active { ButtonKind::Primary } else { ButtonKind::Secondary };
                        if widgets::small_button(ui, p, action.label(), kind, true)
                            .on_hover_text(action.hint())
                            .clicked()
                        {
                            run_action = Some(action);
                        }
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add(
                        Label::new(RichText::new("Run ID").size(11.5).color(p.muted))
                            .selectable(false),
                    );
                    let response = ui.add(
                        TextEdit::singleline(&mut state.run_id)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(300.0)
                            .hint_text(widgets::hint(&p, "Optional for Status / Parity")),
                    );
                    if response.changed() {
                        state.copied = false;
                    }
                    if !state.run_id.trim().is_empty()
                        && widgets::link_button(ui, p, "Clear", true).clicked()
                    {
                        state.run_id.clear();
                        state.copied = false;
                    }
                });
                widgets::muted(
                    ui,
                    p,
                    "Leave Run ID blank to read the active run (Status) or the newest run (Parity).",
                    11.5,
                );
            });
            if let Some(action) = state.action {
                let output = state.output.clone();
                let bytes = output.len();
                widgets::card(ui, p, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            widgets::heading(ui, p, action.label(), 14.0);
                            widgets::muted(ui, p, action.description(), 12.0);
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::small_button(
                                ui,
                                p,
                                "Copy",
                                ButtonKind::Secondary,
                                !output.is_empty(),
                            )
                            .on_hover_text("Copy the JSON output to the clipboard")
                            .clicked()
                            {
                                ui.ctx().copy_text(output.clone());
                                state.copied = true;
                            }
                            if state.copied {
                                widgets::muted(ui, p, "Copied", 11.5);
                            }
                            widgets::pill(ui, p, &format!("{bytes} bytes"), Tone::Neutral);
                        });
                    });
                    ui.add_space(8.0);
                    Frame::new()
                        .fill(p.field)
                        .corner_radius(egui::CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            let width = ui.available_width();
                            ui.set_min_width(width);
                            ScrollArea::both()
                                .id_salt(("cli_output", action.label()))
                                .max_height(420.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&output)
                                                .size(11.5)
                                                .monospace()
                                                .color(p.text),
                                        )
                                        .wrap_mode(TextWrapMode::Extend)
                                        .selectable(true),
                                    );
                                });
                        });
                });
            } else {
                widgets::card(ui, p, |ui| {
                    widgets::empty_state(
                        ui,
                        p,
                        "No action run yet",
                        "Choose Info, Builds, Queue, Tracks, Runs, Status or Parity above to inspect the app's state as JSON.",
                    );
                });
            }
        }

        if let Some(action) = run_action {
            let snapshot = bridge::snapshot();
            let freecam_state = bridge::flights::state();
            let result = cli_action_output(
                action,
                &snapshot,
                &freecam_state,
                self.cli_tools.run_id.trim(),
            );
            self.snapshot = snapshot;
            self.sync_defaults();
            self.cli_tools.action = Some(action);
            self.cli_tools.output =
                serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string());
            self.cli_tools.copied = false;
            ui.ctx().request_repaint();
        }

        widgets::card(ui, p, |ui| {
            CollapsingHeader::new(
                RichText::new("Raw meridian-cli syntax").size(13.0).color(p.text),
            )
            .id_salt("cli_raw_syntax")
            .default_open(false)
            .show(ui, |ui| {
                widgets::muted(
                    ui,
                    p,
                    "For scripts, AI tools or a terminal. The built-in actions above do not need meridian-cli.",
                    12.0,
                );
                ui.add_space(6.0);
                if cli_present {
                    let dir = cli
                        .rsplit_once(['\\', '/'])
                        .map(|(folder, _)| folder.to_string())
                        .unwrap_or_default();
                    let setup = if windows { format!("cd \"{dir}\"") } else { cli.clone() };
                    code_block(ui, p, &setup, "cli_setup");
                    ui.add_space(2.0);
                    widgets::muted(
                        ui,
                        p,
                        if windows {
                            "First go to the app's folder in PowerShell. Then use the commands below."
                        } else {
                            "The program path above can be used directly."
                        },
                        11.5,
                    );
                } else {
                    widgets::notice_banner(
                        ui,
                        p,
                        &format!(
                            "meridian-cli{suffix} is not in the app's folder. It comes with the release ZIP."
                        ),
                        Tone::Amber,
                    );
                }
                ui.add_space(8.0);
                let commands: [(&str, &str); 11] = [
                    ("info", "The active kit and track, the active run, and how much is in the app"),
                    ("builds", "All builds with their slugs"),
                    ("queue", "The builds in the queue, with kit and status"),
                    ("tracks", "Tracks and routes for Freecam"),
                    ("runs --limit 20", "Past runs with FPS, gates and run IDs. --build <slug> for one build"),
                    ("status --run-id <id>", "State and result of a run. Without an ID: of the active one"),
                    ("parity --run-id <id>", "The gates of a run in detail"),
                    ("flight run --build <slug> --console series-s", "Fly Freecam. This starts the game"),
                    ("kit run --build <slug>", "Run the whole Activity Kit. This starts the game and can take hours"),
                    ("verify --zip <file>", "Check a results ZIP from anyone"),
                    ("cache clean --dry-run", "Show what old shader caches take. Without --dry-run they are deleted"),
                ];
                for (index, (command, note)) in commands.iter().enumerate() {
                    widgets::inset(ui, p, |ui| {
                        let line = format!("{prefix}meridian-cli {command}");
                        code_line(ui, p, &line, ("cli_cmd", index));
                        widgets::muted(ui, p, note, 11.5);
                    });
                    if index + 1 < commands.len() {
                        ui.add_space(4.0);
                    }
                }
            });
        });
    }
}

fn cli_error(code: &str, message: &str) -> Value {
    json!({"schema": 1, "error": {"code": code, "message": message}})
}

fn freecam_view<'a>(snapshot: &'a Value, freecam_state: &'a Value) -> &'a Value {
    let state = if freecam_state.is_object() {
        freecam_state
    } else {
        obj(snapshot, "freecam")
    };
    if state.is_object() {
        state
    } else {
        obj(snapshot, "freecam")
    }
}

fn kit_json(snapshot: &Value) -> Value {
    let kit = active_kit(snapshot);
    json!({"key": kit.key, "name": kit.name})
}

fn chosen_track_name(freecam_state: &Value) -> Option<String> {
    let routes = arr(freecam_state, "routes");
    let wanted = s(freecam_state, "route");
    let route = routes
        .iter()
        .find(|route| s(route, "file") == wanted)
        .or_else(|| routes.first())?;
    let name = s(route, "name").trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn flight_history<'a>(snapshot: &'a Value, freecam_state: &'a Value) -> &'a [Value] {
    let state = freecam_view(snapshot, freecam_state);
    let fresh = arr(state, "history");
    if fresh.is_empty() {
        arr(obj(snapshot, "freecam"), "history")
    } else {
        fresh
    }
}

fn flight_run_id(flight: &Value) -> String {
    let dir = s(flight, "dir");
    if !dir.is_empty() {
        if let Some(name) = Path::new(dir).file_name().and_then(|name| name.to_str()) {
            if !name.is_empty() {
                return name.to_string();
            }
        }
        return dir.to_string();
    }
    first_text(flight, &["run_id", "id"])
}

fn flight_result_json(flight: &Value) -> Value {
    let measured = obj(flight, "measured");
    let check = obj(flight, "check");
    json!({
        "outcome": flight["outcome"],
        "complete": flight["complete"] == true,
        "comparable": flight["comparable"] == true,
        "track": flight["track"],
        "zones": flight["zones"],
        "track_sha256": measured["track_sha256"],
        "fps": measured["fps"],
        "low_1pct_fps": measured["low_1pct_fps"],
        "frames": measured["frames"],
        "has_parity_report": check.as_object().is_some_and(|object| !object.is_empty()),
    })
}

fn flight_state(flight: &Value) -> &'static str {
    let code = s(obj(flight, "outcome"), "code").to_ascii_lowercase();
    if code == "cancelled" || bool_at(flight, "cancelled") {
        "cancelled"
    } else if bool_at(flight, "complete") {
        "completed"
    } else {
        "failed"
    }
}

fn kit_run_state(run: &Value) -> &'static str {
    let outcome = obj(run, "outcome");
    let code = s(outcome, "code").to_ascii_lowercase();
    if code == "cancelled" {
        return "cancelled";
    }
    if matches!(code.as_str(), "ok" | "warnings") {
        return "completed";
    }
    let status = s(run, "status").to_ascii_lowercase();
    if status.contains("cancel") {
        "cancelled"
    } else if status.contains("fail") || status.contains("crash") || status.contains("error") {
        "failed"
    } else {
        "completed"
    }
}

fn past_run_rows(snapshot: &Value, freecam_state: &Value) -> Vec<Value> {
    let mut rows: Vec<Value> = Vec::new();
    for flight in flight_history(snapshot, freecam_state) {
        let measured = obj(flight, "measured");
        let check = obj(flight, "check");
        rows.push(json!({
            "run_id": flight_run_id(flight),
            "kind": "freecam",
            "slug": flight["slug"],
            "build": flight["build"],
            "console": flight["console"],
            "track": flight["track"],
            "started_utc": flight["started_utc"],
            "result": outcome_label(flight, ""),
            "fps": measured["fps"],
            "low_1pct_fps": measured["low_1pct_fps"],
            "gates": check["overall"],
        }));
    }
    for run in arr(obj(snapshot, "results"), "runs") {
        let receipt = obj(run, "gateReceipt");
        let gates = if run["gateOverall"].is_string() && !s(run, "gateOverall").is_empty() {
            run["gateOverall"].clone()
        } else {
            receipt["overall"].clone()
        };
        rows.push(json!({
            "run_id": run["id"],
            "kind": "kit",
            "slug": Value::Null,
            "build": run["build"],
            "console": run["profile"],
            "track": Value::Null,
            "started_utc": first_text(run, &["date"]),
            "result": outcome_label(run, s(run, "status")),
            "fps": run["avgFps"],
            "low_1pct_fps": run["low1Fps"],
            "gates": gates,
        }));
    }
    rows.sort_by(|a, b| s(b, "started_utc").cmp(s(a, "started_utc")));
    rows
}

fn find_flight<'a>(snapshot: &'a Value, freecam_state: &'a Value, id: &str) -> Option<&'a Value> {
    flight_history(snapshot, freecam_state)
        .iter()
        .find(|flight| flight_run_id(flight) == id || s(flight, "dir") == id)
}

fn find_kit_run<'a>(snapshot: &'a Value, id: &str) -> Option<&'a Value> {
    arr(obj(snapshot, "results"), "runs")
        .iter()
        .find(|run| s(run, "id") == id)
}

fn status_output(snapshot: &Value, freecam_state: &Value, id: &str) -> Value {
    if id.is_empty() {
        let live = obj(snapshot, "live");
        if !bool_at(live, "running") {
            return json!({"schema": 1, "state": "idle"});
        }
        let kind = if s(live, "state").eq_ignore_ascii_case("FREECAM")
            || s(live, "label").to_ascii_lowercase().contains("freecam")
        {
            "freecam"
        } else {
            "kit"
        };
        return json!({
            "schema": 1,
            "run_id": live.get("run_id").cloned().unwrap_or(Value::Null),
            "kind": kind,
            "state": "running",
            "build": first_text(live, &["build", "label"]),
            "console": s(live, "console"),
            "started_utc": Value::Null,
            "updated_utc": Value::Null,
            "phase": first_text(live, &["phase", "state"]),
            "scene": s(live, "scene"),
            "progress": live.get("progress").cloned().unwrap_or(Value::Null),
            "live_fps": live.get("fps").cloned().or_else(|| live.get("live_fps").cloned()).unwrap_or(Value::Null),
            "message": s(live, "message"),
            "result": Value::Null,
        });
    }
    if let Some(flight) = find_flight(snapshot, freecam_state, id) {
        return json!({
            "schema": 1,
            "run_id": id,
            "kind": "freecam",
            "state": flight_state(flight),
            "build": flight["build"],
            "console": flight["console"],
            "started_utc": flight["started_utc"],
            "updated_utc": Value::Null,
            "phase": Value::Null,
            "scene": Value::Null,
            "progress": Value::Null,
            "live_fps": Value::Null,
            "message": "",
            "result": flight_result_json(flight),
        });
    }
    if let Some(run) = find_kit_run(snapshot, id) {
        return json!({
            "schema": 1,
            "run_id": id,
            "kind": "kit",
            "state": kit_run_state(run),
            "build": run["build"],
            "console": run["profile"],
            "started_utc": first_text(run, &["date"]),
            "updated_utc": Value::Null,
            "phase": Value::Null,
            "scene": Value::Null,
            "progress": Value::Null,
            "live_fps": Value::Null,
            "message": "",
            "result": {
                "fps": run["avgFps"],
                "low_1pct_fps": run["low1Fps"],
                "frame_time_ms": run["frameTimeMs"],
                "gates": run["gateOverall"],
                "status": run["status"],
                "outcome": run["outcome"],
            },
        });
    }
    cli_error("unknown_run", "Macabre Bench Tool has no such run.")
}

fn parity_output(snapshot: &Value, freecam_state: &Value, id: &str) -> Value {
    let selected = if id.is_empty() {
        past_run_rows(snapshot, freecam_state)
            .into_iter()
            .find_map(|row| {
                let id = s(&row, "run_id").trim().to_string();
                (!id.is_empty()).then_some(id)
            })
    } else {
        Some(id.to_string())
    };
    let Some(id) = selected else {
        return cli_error("no_report", "There are no saved runs to inspect.");
    };
    if let Some(flight) = find_flight(snapshot, freecam_state, &id) {
        let check = obj(flight, "check");
        if check.as_object().is_some_and(|object| !object.is_empty()) {
            return check.clone();
        }
        return cli_error(
            "no_report",
            "The flight has no measured part, so its log was not checked.",
        );
    }
    if let Some(run) = find_kit_run(snapshot, &id) {
        let receipt = obj(run, "gateReceipt");
        if receipt.as_object().is_some_and(|object| !object.is_empty()) {
            return receipt.clone();
        }
        return cli_error("no_report", "The run left no gate receipt.");
    }
    cli_error("unknown_run", "Macabre Bench Tool has no such run.")
}

fn cli_action_output(action: CliAction, snapshot: &Value, freecam_state: &Value, run_id: &str) -> Value {
    let freecam = freecam_view(snapshot, freecam_state);
    match action {
        CliAction::Info => {
            let live = obj(snapshot, "live");
            let active_run = if bool_at(live, "running") {
                let kind = if s(live, "state").eq_ignore_ascii_case("FREECAM")
                    || s(live, "label").to_ascii_lowercase().contains("freecam")
                {
                    "freecam"
                } else {
                    "kit"
                };
                json!({
                    "run_id": live.get("run_id").cloned().unwrap_or(Value::Null),
                    "kind": kind,
                    "build": first_text(live, &["build", "label"]),
                    "console": s(live, "console"),
                    "phase": first_text(live, &["phase", "state"]),
                })
            } else {
                Value::Null
            };
            json!({
                "schema": 1,
                "version": s(snapshot, "version"),
                "kit": kit_json(snapshot),
                "track": chosen_track_name(freecam),
                "builds": arr(snapshot, "builds").len(),
                "queued": arr(snapshot, "queue").len(),
                "ai_may_start_runs": bool_at(obj(snapshot, "settings"), "mcp_flights"),
                "active_run": active_run,
            })
        }
        CliAction::Builds => {
            let builds: Vec<Value> = arr(snapshot, "builds")
                .iter()
                .map(|card| {
                    let mut row = json!({
                        "slug": card["slug"],
                        "name": card["name"],
                        "revision": card["revision"],
                        "status": card["status"],
                        "queued": card["queued"],
                    });
                    if bool_at(card, "blocked") {
                        row["status"] = json!("BLOCKED");
                        row["reason"] = card["unsafeReason"].clone();
                    }
                    row
                })
                .collect();
            json!({"schema": 1, "kit": kit_json(snapshot), "builds": builds})
        }
        CliAction::Queue => {
            let queue: Vec<Value> = arr(snapshot, "queue")
                .iter()
                .enumerate()
                .map(|(at, item)| {
                    json!({
                        "position": at + 1,
                        "slug": item["slug"],
                        "name": item["name"],
                        "revision": item["revision"],
                        "kit": item["testKit"],
                        "status": item["status"],
                        "last_result": item["lastResult"],
                    })
                })
                .collect();
            json!({"schema": 1, "kit": kit_json(snapshot), "queue": queue})
        }
        CliAction::Tracks => {
            let wanted = s(freecam, "route");
            let routes = arr(freecam, "routes");
            let chosen = routes
                .iter()
                .find(|route| s(route, "file") == wanted)
                .or_else(|| routes.first())
                .map(|route| s(route, "name").to_string());
            let tracks: Vec<Value> = routes
                .iter()
                .map(|route| {
                    json!({
                        "name": route["name"],
                        "kind": if bool_at(route, "track") { "track" } else { "route" },
                        "zones": route["zones"],
                        "seconds": route["seconds"],
                        "chosen": chosen.as_deref() == Some(s(route, "name")),
                    })
                })
                .collect();
            json!({"schema": 1, "tracks": tracks})
        }
        CliAction::Runs => {
            let runs: Vec<Value> = past_run_rows(snapshot, freecam_state)
                .into_iter()
                .take(20)
                .collect();
            json!({"schema": 1, "runs": runs})
        }
        CliAction::Status => status_output(snapshot, freecam_state, run_id),
        CliAction::Parity => parity_output(snapshot, freecam_state, run_id),
    }
}

fn info_row(ui: &mut Ui, p: &Palette, key: &str, value: &str) {
    ui.horizontal(|ui| {
        widgets::cell(ui, 132.0, 20.0, |ui| {
            ui.add(Label::new(RichText::new(key).size(12.0).color(p.muted)).selectable(false));
        });
        let width = ui.available_width().max(80.0);
        ui.allocate_ui_with_layout(Vec2::new(width, 20.0), Layout::left_to_right(Align::Center), |ui| {
            let text = if value.contains(['/', '\\']) || value.contains("FPS") {
                RichText::new(value).monospace().size(11.5)
            } else {
                RichText::new(value).size(13.0)
            };
            ui.add(Label::new(text.color(p.text)).wrap().selectable(true));
        });
    });
}

fn quote_if_needed(path: &str) -> String {
    if path.chars().any(char::is_whitespace) {
        format!("\"{path}\"")
    } else {
        path.to_string()
    }
}

fn code_line(ui: &mut Ui, p: &Palette, line: &str, id: impl std::hash::Hash) {
    Frame::new()
        .fill(p.field)
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            ScrollArea::horizontal()
                .id_salt(("code_line", id))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        Label::new(RichText::new(line).size(12.0).monospace().color(p.text))
                            .wrap_mode(TextWrapMode::Extend)
                            .selectable(true),
                    );
                });
        });
}

fn code_block(ui: &mut Ui, p: &Palette, line: &str, id: &str) {
    code_line(ui, p, line, id);
}

fn code_block_multiline(ui: &mut Ui, p: &Palette, content: &str, id: &str) {
    Frame::new()
        .fill(p.field)
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            ScrollArea::horizontal()
                .id_salt(("code_block", id))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        Label::new(RichText::new(content).size(11.5).monospace().color(p.text))
                            .wrap_mode(TextWrapMode::Extend)
                            .selectable(true),
                    );
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Value {
        json!({
            "version": "0.4.3",
            "project": {"testKit": "Freecam (Default)", "testKitKey": "freecam"},
            "settings": {"mcp_flights": false},
            "builds": [
                {"slug": "demo", "name": "Demo", "revision": "v1", "status": "INSTALLED", "queued": true},
                {"slug": "blocked", "name": "Blocked", "revision": "v2", "status": "NOT_BUILT", "queued": false, "blocked": true, "unsafeReason": "unsafe"}
            ],
            "queue": [
                {"slug": "demo", "name": "Demo", "revision": "v1", "testKit": "Freecam (Default)", "status": "Queued", "lastResult": ""}
            ],
            "live": {"running": false},
            "freecam": {
                "route": "C:/routes/demo.json",
                "routes": [
                    {"file": "C:/routes/demo.json", "name": "demo", "track": false, "zones": 1, "seconds": 42.0},
                    {"file": "C:/routes/city.json", "name": "city", "track": true, "zones": 6, "seconds": 300.0}
                ],
                "history": [{
                    "dir": "C:/freecam/run-1",
                    "slug": "demo",
                    "build": "Demo",
                    "console": "series-s",
                    "track": "demo",
                    "started_utc": "2026-12-28T03:00:00Z",
                    "complete": true,
                    "outcome": {"label": "Completed", "code": "ok"},
                    "measured": {"fps": 120.5, "low_1pct_fps": 90.0, "frames": 1000},
                    "check": {"overall": "PASS", "gates": {"G1": {"status": "PASS"}}, "parity": {"status": "PASS"}}
                }]
            },
            "results": {
                "runs": [{
                    "id": "kit-1",
                    "build": "Demo",
                    "profile": "Series S",
                    "status": "Completed",
                    "date": "2026-12-27",
                    "avgFps": 95.0,
                    "low1Fps": 70.0,
                    "gateOverall": "PASS",
                    "gateReceipt": {"overall": "PASS", "gates": {"G1": {"status": "PASS"}}},
                    "outcome": {"label": "Completed", "code": "ok"}
                }]
            }
        })
    }

    #[test]
    fn built_in_actions_return_structured_json() {
        let snapshot = snapshot();
        let freecam = &snapshot["freecam"];
        let info = cli_action_output(CliAction::Info, &snapshot, freecam, "");
        assert_eq!(info["schema"], 1);
        assert_eq!(info["kit"]["name"], "Freecam (Default)");
        assert_eq!(info["track"], "demo");
        assert_eq!(info["builds"], 2);
        assert_eq!(info["queued"], 1);
        assert!(info["active_run"].is_null());

        let builds = cli_action_output(CliAction::Builds, &snapshot, freecam, "");
        assert_eq!(builds["builds"][0]["slug"], "demo");
        assert_eq!(builds["builds"][1]["status"], "BLOCKED");

        let queue = cli_action_output(CliAction::Queue, &snapshot, freecam, "");
        assert_eq!(queue["queue"][0]["position"], 1);
        assert_eq!(queue["queue"][0]["kit"], "Freecam (Default)");

        let tracks = cli_action_output(CliAction::Tracks, &snapshot, freecam, "");
        assert_eq!(tracks["tracks"][0]["chosen"], true);
        assert_eq!(tracks["tracks"][1]["kind"], "track");

        let runs = cli_action_output(CliAction::Runs, &snapshot, freecam, "");
        assert_eq!(runs["runs"].as_array().unwrap().len(), 2);
        assert_eq!(runs["runs"][0]["run_id"], "run-1");

        let idle = cli_action_output(CliAction::Status, &snapshot, freecam, "");
        assert_eq!(idle["state"], "idle");
        let flight = cli_action_output(CliAction::Status, &snapshot, freecam, "run-1");
        assert_eq!(flight["state"], "completed");
        assert_eq!(flight["result"]["fps"], 120.5);
        let kit = cli_action_output(CliAction::Status, &snapshot, freecam, "kit-1");
        assert_eq!(kit["kind"], "kit");
        assert_eq!(kit["result"]["fps"], 95.0);

        let parity = cli_action_output(CliAction::Parity, &snapshot, freecam, "run-1");
        assert_eq!(parity["overall"], "PASS");
        let parity_kit = cli_action_output(CliAction::Parity, &snapshot, freecam, "kit-1");
        assert_eq!(parity_kit["overall"], "PASS");
        let missing = cli_action_output(CliAction::Status, &snapshot, freecam, "missing");
        assert_eq!(missing["error"]["code"], "unknown_run");
    }
}

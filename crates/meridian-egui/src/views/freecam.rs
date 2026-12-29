//! Freecam view: route choice, import, deletion and recording, flight start
//! and abort, live status and recent flights.
use crate::app::{MeridianApp, View};
use crate::data::{
    arr, bool_at, build_has_exe, clean_path, flight_name, fps_text, num, obj, outcome_label,
    outcome_tone, route_label, s, short_date, text,
};
use crate::theme::Tone;
use crate::widgets::{self, ButtonKind};
use eframe::egui::{self, Align, Label, Layout, RichText, TextEdit, Ui, Vec2};
use meridian_lib::egui_bridge as bridge;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub struct FreecamUi {
    state: Value,
    loaded: bool,
    last_refresh: Option<Instant>,
    slug: String,
    consoles: String,
    cap: u32,
    repeats: u32,
    skip_warmup: bool,
    wait_idle: bool,
    route_name: String,
    recorder: Value,
    live: Value,
    running: bool,
    starting: bool,
    pub(crate) aborting: bool,
    notice: Option<(String, Tone)>,
    confirm_delete: bool,
    confirm_discard: bool,
    confirm_close: bool,
}

impl FreecamUi {
    /// Reads routes and history again when the page is shown next: another kit has its own.
    pub(crate) fn reload(&mut self) {
        self.loaded = false;
    }
}

impl Default for FreecamUi {
    fn default() -> Self {
        Self {
            state: Value::Null,
            loaded: false,
            last_refresh: None,
            slug: String::new(),
            consoles: "series-s".to_string(),
            cap: 240,
            repeats: 1,
            skip_warmup: false,
            wait_idle: false,
            route_name: String::new(),
            recorder: json!({"phase": "", "text": "", "error": "", "seconds": 0}),
            live: json!({}),
            running: false,
            starting: false,
            aborting: false,
            notice: None,
            confirm_delete: false,
            confirm_discard: false,
            confirm_close: false,
        }
    }
}

impl MeridianApp {
    pub(crate) fn view_freecam(&mut self, ui: &mut Ui) {
        let p = self.palette.clone();

        let mut poll = bridge::flights::poll();
        self.bench_ui.keep_abort_answers(&mut poll, self.freecam_ui.aborting);
        let deferred = self.bench_ui.take_deferred_events();
        if !deferred.is_empty() {
            if let Some(events) = poll["events"].as_array_mut() {
                events.splice(0..0, deferred);
            }
        }
        let reload_events = apply_poll(&mut self.freecam_ui, &poll);
        self.bench_ui.ingest_log_events(&poll);
        self.snapshot["live"] = poll["live"].clone();

        let now = Instant::now();
        let stale = self.freecam_ui.last_refresh.is_none_or(|at| {
            !self.freecam_ui.running && now.duration_since(at) >= Duration::from_secs(15)
        });
        if reload_events || !self.freecam_ui.loaded || stale {
            let state = bridge::flights::state();
            self.adopt_freecam_state(state);
        }

        let builds: Vec<Value> = arr(&self.snapshot, "builds")
            .iter()
            .filter(|card| !bool_at(card, "blocked") && build_has_exe(card))
            .cloned()
            .collect();
        let preferred = self.selected_build.clone();
        let fc = &mut self.freecam_ui;
        if !builds
            .iter()
            .any(|card| s(card, "slug") == fc.slug.as_str())
        {
            let chosen = preferred
                .as_deref()
                .and_then(|wanted| builds.iter().find(|card| s(card, "slug") == wanted))
                .or_else(|| builds.first())
                .map(|card| s(card, "slug").to_string())
                .unwrap_or_default();
            fc.slug = chosen;
        }

        let state = fc.state.clone();
        let runner = obj(&state, "runner").clone();
        let routes = arr(&state, "routes").to_vec();
        let route_path = s(&state, "route").to_string();
        let history = arr(&state, "history").to_vec();
        let root = clean_path(s(&state, "root"));
        let runner_ok = bool_at(&runner, "ok");
        let runner_message = s(&runner, "message").to_string();
        let tool_ready = runner_ok && !routes.is_empty();
        let selected_route = routes
            .iter()
            .find(|route| s(route, "file") == route_path.as_str())
            .cloned();
        let route_note_text = route_note(selected_route.as_ref(), runner_ok, &runner_message);
        let route_warn = !runner_ok || selected_route.is_none();

        let mut set_route: Option<String> = None;
        let mut delete_file: Option<String> = None;
        let mut import_clicked = false;
        let mut start_clicked = false;
        let mut abort_clicked = false;
        let mut open_recorder_clicked = false;
        let mut tell: Option<(String, String)> = None;
        let mut clear_notice = false;
        let mut go_benchmarks = false;
        let mut go_results = false;
        let mut next_selected_build: Option<String> = None;

        widgets::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    widgets::heading(ui, &p, "Freecam Flight", 14.0);
                    ui.add(
                        Label::new(
                            RichText::new(
                                "Flies the camera along the same track or route for every build. The first flight compiles the shaders, the second one is measured. Results stay on this PC.",
                            )
                            .size(12.0)
                            .color(p.muted),
                        )
                        .wrap()
                        .selectable(false),
                    );
                });

            });
            ui.add_space(10.0);

            widgets::section_label(ui, &p, "TRACK OR ROUTE");
            ui.horizontal(|ui| {
                if routes.is_empty() {
                    widgets::muted(ui, &p, "None", 12.0);
                } else {
                    let selected_label = selected_route
                        .as_ref()
                        .map(route_label)
                        .unwrap_or_else(|| "Choose a route".to_string());
                    egui::ComboBox::from_id_salt("freecam_route")
                        .selected_text(selected_label)
                        .width(340.0)
                        .show_ui(ui, |ui| {
                            for route in &routes {
                                let file = s(route, "file");
                                let selected = file == route_path.as_str();
                                if ui
                                    .selectable_label(selected, route_label(route))
                                    .on_hover_text(clean_path(file))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                    && !selected
                                {
                                    set_route = Some(file.to_string());
                                    fc.confirm_delete = false;
                                }
                            }
                        })
                        .response
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                }
                if widgets::small_button(ui, &p, "Import...", ButtonKind::Secondary, true)
                    .on_hover_text("Copy a route file from this PC into the recorded routes")
                    .clicked()
                {
                    import_clicked = true;
                }
                if let Some(route) = &selected_route {
                    if !bool_at(route, "bundled") {
                        if fc.confirm_delete {
                            if widgets::small_button(
                                ui,
                                &p,
                                "Confirm delete",
                                ButtonKind::Danger,
                                true,
                            )
                            .clicked()
                            {
                                delete_file = Some(s(route, "file").to_string());
                                fc.confirm_delete = false;
                            }
                            if widgets::link_button(ui, &p, "Cancel", true).clicked() {
                                fc.confirm_delete = false;
                            }
                        } else if widgets::small_button(ui, &p, "Delete", ButtonKind::Danger, true)
                            .on_hover_text("Delete this recorded route")
                            .clicked()
                        {
                            fc.confirm_delete = true;
                        }
                    }
                }
            });
            ui.add(
                Label::new(
                    RichText::new(route_note_text.clone())
                        .size(11.5)
                        .color(if route_warn { p.amber } else { p.muted }),
                )
                .wrap()
                .selectable(false),
            );
            ui.add_space(8.0);

            ui.horizontal_wrapped(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(190.0, 58.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        widgets::section_label(ui, &p, "BUILD");
                        if builds.is_empty() {
                            widgets::muted(ui, &p, "No build has an exe yet", 12.0);
                        } else {
                            let selected_name = builds
                                .iter()
                                .find(|card| s(card, "slug") == fc.slug.as_str())
                                .map(|card| {
                                    let name = s(card, "name");
                                    if name.is_empty() {
                                        s(card, "slug").to_string()
                                    } else {
                                        name.to_string()
                                    }
                                })
                                .unwrap_or_else(|| "Choose a build".to_string());
                            egui::ComboBox::from_id_salt("freecam_build")
                                .selected_text(selected_name)
                                .width(168.0)
                                .show_ui(ui, |ui| {
                                    for card in &builds {
                                        let slug = s(card, "slug");
                                        let name = s(card, "name");
                                        let label = if name.is_empty() { slug } else { name };
                                        if ui
                                            .selectable_label(fc.slug == slug, label)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                            && fc.slug != slug
                                        {
                                            fc.slug = slug.to_string();
                                            next_selected_build = Some(slug.to_string());
                                        }
                                    }
                                })
                                .response
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                        }
                    },
                );

                let console_label = match fc.consoles.as_str() {
                    "series-x" => "Series X",
                    "both" => "Series S, then Series X",
                    _ => "Series S",
                };
                ui.allocate_ui_with_layout(
                    Vec2::new(180.0, 58.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        widgets::section_label(ui, &p, "CONSOLE SETTINGS");
                        egui::ComboBox::from_id_salt("freecam_console")
                            .selected_text(console_label)
                            .width(158.0)
                            .show_ui(ui, |ui| {
                                for (value, label) in [
                                    ("series-s", "Series S"),
                                    ("series-x", "Series X"),
                                    ("both", "Series S, then Series X"),
                                ] {
                                    if ui
                                        .selectable_label(fc.consoles == value, label)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        fc.consoles = value.to_string();
                                    }
                                }
                            })
                            .response
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                    },
                );

                let cap_label = if fc.cap == 60 { "60" } else { "240 (default)" };
                ui.allocate_ui_with_layout(
                    Vec2::new(128.0, 58.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        widgets::section_label(ui, &p, "FRAME RATE CAP");
                        egui::ComboBox::from_id_salt("freecam_cap")
                            .selected_text(cap_label)
                            .width(106.0)
                            .show_ui(ui, |ui| {
                                for (value, label) in [(240, "240 (default)"), (60, "60")] {
                                    if ui
                                        .selectable_label(fc.cap == value, label)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        fc.cap = value;
                                    }
                                }
                            })
                            .response
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                    },
                );

                let repeat_label = match fc.repeats {
                    3 => "3 (shows the spread)",
                    5 => "5 (shows the spread)",
                    _ => "1",
                };
                ui.allocate_ui_with_layout(
                    Vec2::new(238.0, 58.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        widgets::section_label(ui, &p, "FLIGHTS IN A ROW");
                        egui::ComboBox::from_id_salt("freecam_repeats")
                            .selected_text(repeat_label)
                            .width(216.0)
                            .show_ui(ui, |ui| {
                                for (value, label) in [
                                    (1, "1"),
                                    (3, "3 (shows the spread, warm-up only once)"),
                                    (5, "5 (shows the spread, warm-up only once)"),
                                ] {
                                    if ui
                                        .selectable_label(fc.repeats == value, label)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        fc.repeats = value;
                                    }
                                }
                            })
                            .response
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                    },
                );
            });
            ui.add_space(6.0);
            ui.add(
                Label::new(
                    RichText::new(console_memory(&fc.consoles))
                        .size(11.5)
                        .color(p.muted),
                )
                .wrap()
                .selectable(false),
            );
            ui.add(
                Label::new(
                    RichText::new(
                        "240 FPS is the standard cap used by queued flights. Repeats show how far equal flights spread; only the first flight warms up.",
                    )
                    .size(11.5)
                    .color(p.muted),
                )
                .wrap()
                .selectable(false),
            );
            ui.add_space(6.0);
            widgets::checkbox(
                ui,
                &p,
                &mut fc.skip_warmup,
                RichText::new("Skip the warm-up flight").size(12.5),
            );
            ui.add(
                Label::new(
                    RichText::new(
                        "Only if this build already flew; shader stutter lowers the result.",
                    )
                    .size(11.5)
                    .color(p.dim),
                )
                .wrap()
                .selectable(false),
            );
            widgets::checkbox(
                ui,
                &p,
                &mut fc.wait_idle,
                RichText::new("Wait until other programs are quiet before each flight").size(12.5),
            );
            ui.add(
                Label::new(RichText::new("10 minutes at most.").size(11.5).color(p.dim))
                    .wrap()
                    .selectable(false),
            );

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ready = tool_ready && !fc.slug.is_empty() && !fc.running && !fc.starting;
                let why = if !runner_ok {
                    if runner_message.is_empty() {
                        "The app's own flight program is missing.".to_string()
                    } else {
                        runner_message.clone()
                    }
                } else if !tool_ready {
                    "There is no route yet. Import one or record one below.".to_string()
                } else if fc.slug.is_empty() {
                    "Choose a build first.".to_string()
                } else if fc.running {
                    "A run is already active.".to_string()
                } else if fc.starting {
                    "Starting the flight...".to_string()
                } else {
                    "Fly the selected track or route with this build.".to_string()
                };
                if widgets::button(ui, &p, "Start Flight", ButtonKind::Primary, ready)
                    .on_disabled_hover_text(why)
                    .clicked()
                {
                    start_clicked = true;
                }
                if widgets::button(ui, &p, "Abort", ButtonKind::Danger, fc.running)
                    .on_disabled_hover_text("No run is active in this window.")
                    .clicked()
                {
                    abort_clicked = true;
                }
                if widgets::link_button(ui, &p, "Live Console", true).clicked() {
                    go_benchmarks = true;
                }
                if fc.starting {
                    ui.add(
                        Label::new(RichText::new("Starting...").size(12.0).color(p.muted))
                            .selectable(false),
                    );
                }
                if fc.aborting {
                    ui.add(
                        Label::new(RichText::new("Aborting...").size(12.0).color(p.muted))
                            .selectable(false),
                    );
                }
            });
            if let Some((text, tone)) = fc.notice.clone() {
                ui.add_space(4.0);
                if widgets::notice_banner(ui, &p, &text, tone) {
                    clear_notice = true;
                }
            }
            ui.add_space(4.0);
            let live_now = fc.live.clone();
            super::bench::live_strip(ui, &p, &live_now);
        });

        if !history.is_empty() {
            widgets::card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    widgets::heading(ui, &p, "Recent flights", 14.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::link_button(ui, &p, "View Results", true).clicked() {
                            go_results = true;
                        }
                    });
                });
                ui.add_space(6.0);
                let shown = history.len().min(10);
                for (index, flight) in history.iter().take(10).enumerate() {
                    let measured = obj(flight, "measured");
                    let report = if measured.is_object() {
                        measured
                    } else {
                        obj(flight, "warmup")
                    };
                    let fallback = if bool_at(flight, "complete") {
                        "COMPLETE"
                    } else if bool_at(flight, "cancelled") {
                        "CANCELLED"
                    } else if bool_at(report, "contaminated") {
                        "NOT COMPARABLE"
                    } else {
                        "INCOMPLETE"
                    };
                    let label = outcome_label(flight, fallback);
                    let tone = outcome_tone(flight, fallback);
                    let console = {
                        let label = text(flight, "console_label");
                        if label.is_empty() {
                            text(flight, "console")
                        } else {
                            label
                        }
                    };
                    let cap = text(flight, "fps_cap");
                    let track_value = obj(flight, "track_group");
                    let track_label = s(track_value, "label");
                    let track = if track_label.is_empty() {
                        s(flight, "track").to_string()
                    } else {
                        track_label.to_string()
                    };
                    let date = short_date(s(flight, "started_utc"));
                    let meta = [
                        console,
                        if cap.trim().is_empty() {
                            String::new()
                        } else {
                            format!("cap {cap}")
                        },
                        track,
                        date,
                    ]
                    .into_iter()
                    .filter(|part| !part.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                    let stats = format!(
                        "Average FPS {}    1% low {}    P95 {}    P99 {}",
                        fps_text(num(report, "fps")),
                        fps_text(num(report, "low_1pct_fps")),
                        ms_text(num(report, "p95_ms")),
                        ms_text(num(report, "p99_ms")),
                    );
                    widgets::inset(ui, &p, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                Label::new(
                                    RichText::new(flight_name(flight)).size(13.0).color(p.text),
                                )
                                .selectable(false),
                            );
                            widgets::status_badge(ui, &p, &label, tone, true);
                            if !measured.is_object() && !bool_at(flight, "cancelled") {
                                ui.add(
                                    Label::new(
                                        RichText::new("Warm-up flight").size(11.0).color(p.amber),
                                    )
                                    .selectable(false),
                                );
                            }
                        });
                        if !meta.is_empty() {
                            ui.add(
                                Label::new(RichText::new(meta).size(11.0).color(p.muted))
                                    .wrap()
                                    .selectable(false),
                            );
                        }
                        ui.add(
                            Label::new(RichText::new(stats).size(11.5).monospace().color(p.muted))
                                .selectable(false),
                        );
                    });
                    if index + 1 < shown {
                        ui.add_space(4.0);
                    }
                }
                if history.len() > shown {
                    ui.add_space(4.0);
                    let older = if root.is_empty() {
                        String::new()
                    } else {
                        format!(" Older ones are in {root}.")
                    };
                    widgets::muted(
                        ui,
                        &p,
                        &format!(
                            "Showing the newest {shown} of {} flights.{older}",
                            history.len()
                        ),
                        11.5,
                    );
                }
            });
        } else {
            widgets::card(ui, &p, |ui| {
                widgets::empty_state(
                    ui,
                    &p,
                    "No flights yet",
                    "Choose a route and a build, then start a flight.",
                );
            });
        }

        let recorder = fc.recorder.clone();
        let phase = s(&recorder, "phase").to_string();
        let flyable = phase == "ready" || phase == "saved";
        let words = recorder_words(&recorder);
        let recorder_error = s(&recorder, "error").to_string();
        let open_ready =
            phase.is_empty() && !fc.running && !fc.starting && runner_ok && !fc.slug.is_empty();
        let open_why = if !runner_ok {
            if runner_message.is_empty() {
                "The app's own flight program is missing.".to_string()
            } else {
                runner_message.clone()
            }
        } else if fc.slug.is_empty() {
            "Choose a build first.".to_string()
        } else if fc.running {
            "A run is already active.".to_string()
        } else if fc.starting {
            "A flight is starting.".to_string()
        } else if !phase.is_empty() {
            "The recorder is already open.".to_string()
        } else {
            "Start the game with the route recorder.".to_string()
        };

        widgets::card(ui, &p, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            widgets::heading(ui, &p, "Record a Route", 14.0);
            ui.add(
                Label::new(
                    RichText::new(
                        "Starts the build chosen above and lets you fly the camera by hand. W A S D move, E and Q go up and down, the arrow keys turn, Shift is faster, Ctrl is slower. R starts and stops a recording without leaving the game. A route takes 5 s to 10 min.",
                    )
                    .size(12.0)
                    .color(p.muted),
                )
                .wrap()
                .selectable(false),
            );
            ui.add_space(6.0);
            widgets::section_label(ui, &p, "ROUTE NAME");
            ui.add_sized(
                Vec2::new(ui.available_width().min(460.0), 30.0),
                TextEdit::singleline(&mut fc.route_name).hint_text(widgets::hint(&p, "Date and time, if left empty")),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if widgets::small_button(ui, &p, "Open Recorder", ButtonKind::Primary, open_ready)
                    .on_disabled_hover_text(open_why)
                    .clicked()
                {
                    open_recorder_clicked = true;
                }
                if widgets::small_button(ui, &p, "Record", ButtonKind::Secondary, flyable).clicked()
                {
                    tell = Some(("record".into(), String::new()));
                }
                if widgets::small_button(
                    ui,
                    &p,
                    "Stop",
                    ButtonKind::Secondary,
                    phase == "recording",
                )
                .clicked()
                {
                    tell = Some(("end".into(), String::new()));
                }
                if widgets::small_button(ui, &p, "Save", ButtonKind::Secondary, phase == "recorded")
                    .clicked()
                {
                    tell = Some(("save".into(), fc.route_name.clone()));
                }
                if fc.confirm_discard {
                    if widgets::small_button(ui, &p, "Confirm discard", ButtonKind::Danger, true)
                        .clicked()
                    {
                        fc.confirm_discard = false;
                        tell = Some(("discard".into(), String::new()));
                    }
                    if widgets::link_button(ui, &p, "Cancel", true).clicked() {
                        fc.confirm_discard = false;
                    }
                } else if widgets::small_button(
                    ui,
                    &p,
                    "Discard",
                    ButtonKind::Danger,
                    phase == "recorded",
                )
                .clicked()
                {
                    fc.confirm_discard = true;
                }
                if fc.confirm_close {
                    if widgets::small_button(ui, &p, "Confirm close", ButtonKind::Danger, true)
                        .clicked()
                    {
                        fc.confirm_close = false;
                        tell = Some(("stop".into(), String::new()));
                    }
                    if widgets::link_button(ui, &p, "Cancel", true).clicked() {
                        fc.confirm_close = false;
                    }
                } else if widgets::small_button(
                    ui,
                    &p,
                    "Close Recorder",
                    ButtonKind::Secondary,
                    flyable || phase == "recorded",
                )
                .clicked()
                {
                    if phase == "recorded" {
                        fc.confirm_close = true;
                    } else {
                        tell = Some(("stop".into(), String::new()));
                    }
                }
            });
            ui.add_space(2.0);
            ui.add(
                Label::new(RichText::new(&words).size(12.0).color(
                    if phase.is_empty() && recorder_error.is_empty() {
                        p.muted
                    } else {
                        p.text
                    },
                ))
                .wrap()
                .selectable(false),
            );
            if !recorder_error.is_empty() {
                ui.add(
                    Label::new(RichText::new(&recorder_error).size(12.0).color(p.red))
                        .wrap()
                        .selectable(false),
                );
            }
        });

        if let Some(slug) = next_selected_build {
            self.selected_build = Some(slug);
        }
        if clear_notice {
            self.freecam_ui.notice = None;
        }
        if let Some(route) = set_route {
            match bridge::flights::set_route(&route) {
                Ok(state) => {
                    self.adopt_freecam_state(state);
                    self.freecam_ui.confirm_delete = false;
                }
                Err(err) => self.freecam_ui.notice = Some((err, Tone::Red)),
            }
        }
        if import_clicked {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Route files", &["json"])
                .set_title("Import a Route")
                .pick_file()
            {
                let path_text = path.to_string_lossy().into_owned();
                match bridge::flights::import_route(&path_text) {
                    Ok(state) => {
                        self.adopt_freecam_state(state);
                        self.freecam_ui.confirm_delete = false;
                        self.freecam_ui.notice =
                            Some(("Route imported and chosen.".into(), Tone::Green));
                    }
                    Err(err) => self.freecam_ui.notice = Some((err, Tone::Red)),
                }
            }
        }
        if let Some(file) = delete_file {
            match bridge::flights::delete_route(&file) {
                Ok(state) => {
                    self.adopt_freecam_state(state);
                    self.freecam_ui.confirm_delete = false;
                }
                Err(err) => self.freecam_ui.notice = Some((err, Tone::Red)),
            }
        }
        if start_clicked {
            let fc = &mut self.freecam_ui;
            fc.starting = true;
            fc.notice = None;
            if let Err(err) = bridge::flights::start_freecam(
                &fc.slug,
                &fc.consoles,
                fc.cap,
                fc.skip_warmup,
                fc.repeats,
                fc.wait_idle,
            ) {
                fc.starting = false;
                fc.notice = Some((err, Tone::Red));
            }
        }
        if abort_clicked {
            self.freecam_ui.aborting = true;
            self.freecam_ui.notice = Some(("Abort requested".into(), Tone::Info));
            if let Err(err) = bridge::flights::abort() {
                self.freecam_ui.aborting = false;
                self.freecam_ui.notice = Some((err, Tone::Red));
            }
        }
        if open_recorder_clicked {
            let fc = &mut self.freecam_ui;
            match bridge::flights::start_recorder(&fc.slug, &fc.consoles, fc.cap) {
                Ok(_) => {
                    fc.recorder =
                        json!({"phase": "starting", "text": "", "error": "", "seconds": 0});
                    fc.confirm_discard = false;
                    fc.confirm_close = false;
                }
                Err(err) => {
                    fc.recorder = json!({"phase": "", "text": "", "error": err, "seconds": 0});
                }
            }
        }
        if let Some((what, name)) = tell {
            if let Err(err) = bridge::flights::tell_recorder(&what, &name) {
                self.freecam_ui.notice = Some((err, Tone::Red));
            }
        }
        if go_benchmarks {
            self.navigate(View::Benchmarks);
        } else if go_results {
            self.navigate(View::Results);
        }
        let repaint = if s(&self.freecam_ui.recorder, "phase").is_empty() {
            Duration::from_secs(1)
        } else {
            Duration::from_millis(500)
        };
        ui.ctx().request_repaint_after(repaint);
    }

    fn adopt_freecam_state(&mut self, state: Value) {
        self.freecam_ui.state = state.clone();
        self.freecam_ui.recorder = state["recorder"].clone();
        self.freecam_ui.live = state["live"].clone();
        self.freecam_ui.running = bool_at(&state, "running");
        self.snapshot["freecam"] = state;
        self.freecam_ui.loaded = true;
        self.freecam_ui.last_refresh = Some(Instant::now());
    }
}

fn apply_poll(fc: &mut FreecamUi, poll: &Value) -> bool {
    let mut reload = false;
    for event in arr(poll, "events") {
        let name = s(event, "event");
        let payload = obj(event, "payload");
        match name {
            "freecam:start" => {
                fc.starting = false;
                let ok = bool_at(payload, "ok");
                if ok {
                    fc.notice = None;
                } else {
                    let message = s(payload, "message");
                    fc.notice = Some((
                        if message.is_empty() {
                            "The freecam flight did not start.".to_string()
                        } else {
                            message.to_string()
                        },
                        Tone::Red,
                    ));
                }
                reload = true;
            }
            "freecam:abort" => {
                fc.aborting = false;
                let message = s(payload, "message");
                if bool_at(payload, "ok") {
                    // It says when a second Abort is needed to end the game at once.
                    if !message.is_empty() {
                        fc.notice = Some((message.to_string(), Tone::Info));
                    }
                } else {
                    fc.notice = Some((
                        if message.is_empty() {
                            "Abort failed.".to_string()
                        } else {
                            message.to_string()
                        },
                        Tone::Red,
                    ));
                }
            }
            "run:completed" if bool_at(payload, "freecam") => {
                fc.starting = false;
                fc.aborting = false;
                reload = true;
                if bool_at(payload, "ok") {
                    let mut message = "Freecam flight complete.".to_string();
                    let zips: Vec<String> = payload["zips"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(clean_path)
                        .collect();
                    if !zips.is_empty() {
                        message.push_str(&format!(" Results ZIP: {}", zips.join(", ")));
                    }
                    fc.notice = Some((message, Tone::Green));
                } else {
                    let reason = s(payload, "reason");
                    fc.notice = Some((
                        if reason.is_empty() {
                            "The freecam flight did not finish.".to_string()
                        } else {
                            reason.to_string()
                        },
                        Tone::Red,
                    ));
                }
            }
            "recorder:state" => {
                let phase = s(payload, "phase");
                if phase == "saved" {
                    fc.route_name.clear();
                    fc.confirm_discard = false;
                    fc.confirm_close = false;
                    reload = true;
                } else if phase == "recorded" {
                    fc.confirm_discard = false;
                    fc.confirm_close = false;
                } else if phase == "closed" || phase == "done" {
                    reload = true;
                }
            }
            _ => {}
        }
    }
    fc.recorder = obj(poll, "recorder").clone();
    fc.live = obj(poll, "live").clone();
    fc.running = bool_at(poll, "running");
    reload
}

fn route_note(route: Option<&Value>, runner_ok: bool, runner_message: &str) -> String {
    if !runner_ok {
        return if runner_message.is_empty() {
            "The app's own flight program is missing.".to_string()
        } else {
            runner_message.to_string()
        };
    }
    let Some(route) = route else {
        return "There is no route yet. Import one or record one below.".to_string();
    };
    let seconds = num(route, "seconds").unwrap_or(0.0).round() as i64;
    let track_start = if bool_at(route, "track") {
        "starts at "
    } else {
        ""
    };
    let time = text(route, "time_of_day");
    let time = if time.is_empty() {
        "-".to_string()
    } else {
        time
    };
    let weather = text(route, "weather");
    let weather = if weather.is_empty() {
        "-".to_string()
    } else {
        weather
    };
    let source = if bool_at(route, "bundled") {
        "Comes with Macabre Bench Tool."
    } else {
        "Recorded on this PC."
    };
    format!("{seconds} s, {track_start}{time}, weather {weather}. {source} The queue flies it too.")
}

fn console_memory(consoles: &str) -> &'static str {
    if consoles == "series-s" {
        "Recommended for Series S: a graphics card with 12 GB of video memory. With 8 GB the game can stutter or crash. Also have 32 GB of RAM and close other programs."
    } else {
        "Recommended for Series X: a graphics card with 16 GB of video memory. With 12 GB or less the game can stutter or crash. Also have 32 GB of RAM and close other programs."
    }
}

fn recorder_words(recorder: &Value) -> String {
    let phase = s(recorder, "phase");
    let said = s(recorder, "text");
    let seconds = num(recorder, "seconds").unwrap_or(0.0);
    match phase {
        "" => {
            if said.is_empty() {
                "Closed.".to_string()
            } else {
                said.to_string()
            }
        }
        "starting" => "The game starts. Leave the keyboard alone until it says Ready.".to_string(),
        "loading" => "The game world loads.".to_string(),
        "ready" => {
            "Ready. Click the Route recorder window and fly to the start of your scene.".to_string()
        }
        "recording" => format!("Recording, {:.0} s.", seconds.floor()),
        "recorded" => format!("Recorded {seconds:.1} s. Not saved yet."),
        "saved" => "Saved and chosen as the route. You can record another one.".to_string(),
        "closing" | "done" => "The game closes.".to_string(),
        _ => {
            if said.is_empty() {
                phase.to_string()
            } else {
                said.to_string()
            }
        }
    }
}

#[test]
fn the_answer_to_an_abort_is_shown() {
    let mut fc = FreecamUi { aborting: true, ..Default::default() };
    let answer = |ok: bool, message: &str| json!({"events": [{"event": "freecam:abort", "payload": {"ok": ok, "message": message}}]});
    assert!(!apply_poll(&mut fc, &answer(true, "Press Abort again to end it at once.")));
    assert!(!fc.aborting && fc.notice.as_ref().is_some_and(|(text, _)| text.contains("again")));
    apply_poll(&mut fc, &answer(false, ""));
    assert_eq!(fc.notice.unwrap().0, "Abort failed.");
}

fn ms_text(value: Option<f64>) -> String {
    value
        .map(|ms| format!("{ms:.1} ms"))
        .unwrap_or_else(|| "-".to_string())
}

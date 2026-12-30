//! Benchmarks view: hardware strip, run setup, live status, live console and queue.
use crate::app::{MeridianApp, View};
use crate::data::{
    active_kit, arr, bool_at, first_text, kit_description, num, obj, queue_label, s,
};
use crate::theme::{Palette, Tone};
use crate::widgets::{self, cell, ButtonKind};
use eframe::egui::{self, Align, Frame, Label, Layout, Margin, RichText, ScrollArea, Ui, Vec2};
use meridian_lib::egui_bridge as bridge;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const LIVE_LOG_LIMIT: usize = 500;
const DEFERRED_EVENT_LIMIT: usize = 500;
const QUEUE_EXPAND_THRESHOLD: usize = 4;

/// Benchmarks view state owned by `MeridianApp`: live console output, event
/// polling bookkeeping and the queue height preference.
#[derive(Default)]
pub(crate) struct BenchUi {
    log_lines: VecDeque<String>,
    deferred_events: VecDeque<Value>,
    last_live_line: String,
    last_event_poll: Option<Instant>,
    follow_until: Option<Instant>,
    /// Aborts pressed outside the Freecam page whose answer has not come yet.
    abort_answers_due: u32,
    abort_answer: Option<(String, Tone)>,
    pub(crate) queue_expanded: bool,
    pub(crate) was_running: bool,
}

impl BenchUi {
    pub(crate) fn start_following(&mut self) {
        self.follow_until = Some(Instant::now() + Duration::from_secs(3));
    }

    pub(crate) fn should_poll(&self, running: bool) -> bool {
        running || self.was_running || self.follow_until.is_some_and(|until| Instant::now() <= until)
    }

    /// Drain backend events at most once a second while a run is active or
    /// starting. Non-log events are kept for the Freecam view, see `keep_abort_answers` for `freecam_waits`.
    pub(crate) fn poll_events(&mut self, freecam_waits: bool) {
        if self.last_event_poll.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.last_event_poll = Some(Instant::now());
        let mut poll = bridge::flights::poll();
        self.keep_abort_answers(&mut poll, freecam_waits);
        self.ingest_log_events(&poll);
        for event in arr(&poll, "events") {
            if s(event, "event") == "run:log" {
                continue;
            }
            self.deferred_events.push_back(event.clone());
        }
        while self.deferred_events.len() > DEFERRED_EVENT_LIMIT {
            self.deferred_events.pop_front();
        }
    }

    pub(crate) fn ingest_log_events(&mut self, poll: &Value) {
        for event in arr(poll, "events") {
            if s(event, "event") != "run:log" {
                continue;
            }
            let payload = obj(event, "payload");
            let line = s(payload, "line");
            if line.trim().is_empty() {
                continue;
            }
            let line = if s(payload, "stream") == "stderr" {
                format!("[stderr] {line}")
            } else {
                line.to_string()
            };
            self.push_log_line(line);
        }
    }

    /// Asks what runs to stop. The backend says only later, as an event, what came of it.
    pub(crate) fn abort(&mut self) -> Result<(), String> {
        bridge::flights::abort()?;
        self.abort_answers_due += 1;
        Ok(())
    }

    pub(crate) fn waits_for_abort_answer(&self) -> bool {
        self.abort_answers_due > 0
    }

    /// Takes the answers to `abort` out of the polled events. `freecam_waits`: Abort was pressed on the Freecam page
    /// too. That page needs an answer to free its button, so it gets this one as well.
    pub(crate) fn keep_abort_answers(&mut self, poll: &mut Value, freecam_waits: bool) {
        let Some(events) = poll["events"].as_array_mut() else { return; };
        events.retain(|event| {
            if self.abort_answers_due == 0 || s(event, "event") != "freecam:abort" {
                return true;
            }
            self.abort_answers_due -= 1;
            let payload = obj(event, "payload");
            let message = s(payload, "message");
            if !bool_at(payload, "ok") {
                self.abort_answer = Some((if message.is_empty() { "Abort failed." } else { message }.to_string(), Tone::Red));
            } else if !message.is_empty() {
                self.abort_answer = Some((message.to_string(), Tone::Info));
            }
            freecam_waits
        });
    }

    pub(crate) fn take_abort_answer(&mut self) -> Option<(String, Tone)> {
        self.abort_answer.take()
    }

    pub(crate) fn take_deferred_events(&mut self) -> Vec<Value> {
        self.deferred_events.drain(..).collect()
    }

    fn push_log_line(&mut self, line: String) {
        if line.is_empty() {
            return;
        }
        self.log_lines.push_back(line);
        while self.log_lines.len() > LIVE_LOG_LIMIT {
            self.log_lines.pop_front();
        }
    }

    /// Include the latest runner/build line when no event delivered it.
    pub(crate) fn sync_live_line(&mut self, line: &str) {
        if line.is_empty() || line == self.last_live_line {
            return;
        }
        self.last_live_line = line.to_string();
        if let Some(last) = self.log_lines.back() {
            if last == line || last.ends_with(&format!(" {line}")) {
                return;
            }
        }
        self.push_log_line(line.to_string());
    }

    pub(crate) fn log_text(&self) -> String {
        self.log_lines.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

impl MeridianApp {
    pub(crate) fn sidebar_console(&mut self, ui: &mut Ui) {
        let kit = active_kit(&self.snapshot);
        let current = s(&self.snapshot["project"], "benchmarkConsole");
        let default = if kit.key == "freecam" { "Default (Series S)" } else { "Kit defaults" };
        let choices = [("", default), ("series-s", "Series S"), ("series-x", "Series X")];
        let mut new_console = None;
        widgets::inset(ui, &self.palette, |ui| {
            widgets::section_label(ui, &self.palette, "QUEUE CONSOLE");
            egui::ComboBox::from_id_salt("bench_console")
                .width(ui.available_width())
                .selected_text(choices.iter().find(|(id,_)| *id == current).map_or(default, |c| c.1))
                .show_ui(ui, |ui| {
                    for (id, label) in choices {
                        if ui.selectable_label(current == id, label).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && id != current {
                            new_console = Some(id.to_owned());
                        }
                    }
                }).response.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(console_hint(current, &kit.label));
        });
        if let Some(value) = new_console {
            match bridge::set_benchmark_console(&value) {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.sync_defaults();
                    self.set_notice("Queue console updated.", Tone::Green);
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
    }

    pub(crate) fn view_benchmarks(&mut self, ui: &mut Ui) {
        let p = self.palette.clone();
        let live_hint = bool_at(obj(&self.snapshot, "live"), "running");
        if self.bench_ui.should_poll(live_hint) {
            self.bench_ui.poll_events(self.freecam_ui.aborting);
        }
        let spec = obj(&self.snapshot, "pcSpec").clone();
        let project = obj(&self.snapshot, "project").clone();
        let queue = arr(&self.snapshot, "queue").to_vec();
        let live = obj(&self.snapshot, "live").clone();
        let presentmon = s(&self.snapshot, "presentmonProblem").to_string();
        let platform = s(&project, "platform");
        let running = bool_at(&live, "running");
        self.bench_ui.sync_live_line(&first_text(&live, &["line"]));
        let log_text = self.bench_ui.log_text();
        let console_auto_open = running && !self.bench_ui.was_running;
        let mut console_open = self.console_open || console_auto_open;
        let mut queue_expanded = self.bench_ui.queue_expanded;

        let mut view_action: Option<View> = None;
        let mut queue_request: Option<(&'static str, Vec<String>)> = None;
        let mut queue_reorder: Option<(String, usize)> = None;
        let mut queue_drag = self.queue_drag.clone();
        let mut ephemeral_notice: Option<(String, Tone)> = None;
        let mut start_follow = false;

        hardware_strip(ui, &p, &spec, platform);
        ui.add_space(4.0);

        live_strip(ui, &p, &live);
        ui.add_space(4.0);

        // Live Console card, directly under the live status strip.
        widgets::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                widgets::heading(ui, &p, "Live Console", 14.0);
                ui.add_space(2.0);
                widgets::mono(ui, &p, "run:log", p.dim);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::link_button(ui, &p, "View Results", true).clicked() {
                        view_action = Some(View::Results);
                    }
                    ui.add_space(2.0);
                    if widgets::link_button(ui, &p, if console_open { "Hide" } else { "Show" }, true)
                        .on_hover_text(if console_open { "Collapse live output" } else { "Expand live output" })
                        .clicked()
                    {
                        console_open = !console_open;
                    }
                });
            });
            if console_open {
                ui.add_space(6.0);
                let body_h = console_body_height(running, ui.ctx().screen_rect().height());
                let empty = log_text.trim().is_empty();
                Frame::new()
                    .fill(p.field)
                    .stroke(egui::Stroke::new(1.0_f32, p.border_soft))
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        let width = ui.available_width();
                        ui.set_min_width(width);
                        ScrollArea::vertical()
                            .id_salt("bench_live_console")
                            .max_height(body_h)
                            .min_scrolled_height(body_h)
                            .auto_shrink([false, false])
                            .stick_to_bottom(running)
                            .show(ui, |ui| {
                                if empty {
                                    if running {
                                        widgets::muted(ui, &p, "Waiting for runner output...", 12.0);
                                    } else {
                                        widgets::muted(ui, &p, "Runner output will stream here.", 12.0);
                                    }
                                } else {
                                    ui.add(
                                        Label::new(
                                            RichText::new(log_text.clone())
                                                .size(12.0)
                                                .monospace()
                                                .color(p.text),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                }
                            });
                    });
            } else {
                ui.add_space(2.0);
                widgets::muted(
                    ui,
                    &p,
                    if running {
                        "Live console hidden while a run is active."
                    } else {
                        "Idle · Select rows to run or start the full queue."
                    },
                    12.0,
                );
            }
        });
        self.console_open = console_open;
        ui.add_space(4.0);

        // Queue card.
        let mut queue_selected = self.queue_selected.clone();
        let mut open_error = self.open_error.clone();
        let selected_ids: Vec<String> = queue
            .iter()
            .filter(|row| queue_selected.contains(s(row, "id")))
            .map(|row| s(row, "id").to_string())
            .collect();
        let show_presentmon = !presentmon.is_empty() && queue.iter().any(needs_presentmon);
        // Only the selected rows run then, so the others do not matter.
        let selected_presentmon = !presentmon.is_empty()
            && queue.iter().any(|row| queue_selected.contains(s(row, "id")) && needs_presentmon(row));
        widgets::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    widgets::heading(ui, &p, "Run Queue", 14.0);
                    widgets::muted(ui, &p, "Run actions build missing executables automatically.", 12.0);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let count_text = if queue.len() == 1 { "1 build".to_string() } else { format!("{} builds", queue.len()) };
                    widgets::pill(ui, &p, &count_text, Tone::Neutral);
                    if queue.len() > QUEUE_EXPAND_THRESHOLD {
                        ui.add_space(2.0);
                        if widgets::link_button(ui, &p, if queue_expanded { "Collapse" } else { "Expand" }, true)
                            .on_hover_text(if queue_expanded {
                                "Use a compact queue height"
                            } else {
                                "Show more queue rows at once"
                            })
                            .clicked()
                        {
                            queue_expanded = !queue_expanded;
                        }
                    }
                });
            });
            ui.add_space(8.0);

            if queue.is_empty() {
                Frame::new()
                    .fill(p.card_inset)
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(16, 18))
                    .show(ui, |ui| {
                        let width = ui.available_width();
                        ui.set_min_width(width);
                        ui.with_layout(Layout::top_down(Align::Center), |ui| {
                            ui.add(Label::new(RichText::new("Run queue is empty").size(14.0).color(p.text)).selectable(false));
                            ui.add_space(2.0);
                            ui.add(Label::new(RichText::new("Paste a repo URL to add a build.").size(12.5).color(p.muted)).selectable(false));
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if widgets::small_button(ui, &p, "Open Builds", ButtonKind::Secondary, true).clicked() {
                                    view_action = Some(View::Builds);
                                }
                                if widgets::small_button(ui, &p, "+ Add build", ButtonKind::Primary, true).clicked() {
                                    view_action = Some(View::Builds);
                                }
                            });
                        });
                    });
            } else {
                // One fixed grid for header and rows; rows stay single-height and errors open in an overlay.
                let gap = ui.spacing().item_spacing.x;
                let handle_w = 24.0;
                let action_w = 68.0;
                let grid_w = (ui.available_width() - 20.0 - handle_w - action_w - 5.0 * gap).max(320.0);
                let build_w = grid_w * 0.32;
                let rev_w = grid_w * 0.21;
                let kit_w = grid_w * 0.16;
                let status_w = (grid_w - build_w - rev_w - kit_w).max(140.0);
                Frame::new().inner_margin(Margin::symmetric(10, 0)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        cell(ui, handle_w, 20.0, |_| {});
                        for (width, label) in [
                            (build_w, "BUILD"),
                            (rev_w, "COMMIT/TAG"),
                            (kit_w, "TEST KIT"),
                            (status_w, "STATUS"),
                            (action_w, "ACTION"),
                        ] {
                            cell(ui, width, 20.0, |ui| widgets::section_label(ui, &p, label));
                        }
                    });
                });
                let queue_for_ui = queue.clone();
                let mut row_rects: Vec<(String, egui::Rect)> = Vec::new();
                let mut drag_stopped = false;
                let rows_height = queue_rows_height(queue_expanded, ui.ctx().screen_rect().height());
                let scroll_output = ScrollArea::vertical()
                    .id_salt("bench_queue_rows")
                    .max_height(rows_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (index, row) in queue_for_ui.iter().enumerate() {
                            let id_key = queue_row_key(row, index);
                            let selected = queue_selected.contains(&id_key);
                            let dragging = queue_drag.as_ref().is_some_and(|drag| drag.id == id_key);
                            let detail_text = queue_row_detail(row);
                            let show_open = open_error.as_deref() == Some(id_key.as_str());
                            let active = queue_row_active(row);
                            let mut child_clicked = false;
                            let (response, handle) = widgets::table_row(ui, &p, ("queue_row", index), 42.0, selected, |ui| {
                                let handle = cell(ui, handle_w, 42.0, |ui| drag_handle(ui, &p, &id_key, dragging));
                                let name = if s(row, "name").is_empty() { s(row, "slug") } else { s(row, "name") };
                                cell(ui, build_w, 42.0, |ui| {
                                    widgets::stack(ui, build_w - 6.0, |ui| {
                                        ui.add(Label::new(RichText::new(name).size(13.0).color(p.text)).truncate().selectable(false));
                                        ui.add(Label::new(RichText::new(s(row, "slug")).size(11.5).monospace().color(p.dim)).truncate().selectable(false));
                                    });
                                });
                                cell(ui, rev_w, 42.0, |ui| {
                                    ui.add(Label::new(RichText::new(s(row, "revision")).size(12.0).monospace().color(p.muted)).truncate().selectable(false));
                                });
                                cell(ui, kit_w, 42.0, |ui| {
                                    let kit_text = if s(row, "testKit").is_empty() { "Activity Kit" } else { s(row, "testKit") };
                                    ui.add(Label::new(RichText::new(kit_text).size(12.0).color(p.muted)).truncate().selectable(false));
                                });
                                cell(ui, status_w, 42.0, |ui| {
                                    let (label, tone) = queue_label(row);
                                    let badge = widgets::status_badge(ui, &p, &label, tone, true);
                                    if !detail_text.is_empty() {
                                        let badge_click = ui
                                            .interact(badge.rect, ui.make_persistent_id(("queue_status_click", &id_key)), egui::Sense::click())
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text("Show full result");
                                        let link_click = widgets::link_button(ui, &p, if show_open { "Hide" } else { "Show full" }, true)
                                            .on_hover_text("Show full result details")
                                            .clicked();
                                        if badge_click.clicked() || link_click {
                                            child_clicked = true;
                                            toggle_open_error(&mut open_error, &id_key);
                                        }
                                    }
                                });
                                cell(ui, action_w, 42.0, |ui| {
                                    let remove = widgets::small_button(ui, &p, "Remove", ButtonKind::Danger, !active);
                                    let remove = if active {
                                        remove.on_disabled_hover_text("This build is running. Stop it before removing it from the queue.")
                                    } else {
                                        remove.on_hover_text("Remove from the run queue")
                                    };
                                    if remove.clicked() {
                                        child_clicked = true;
                                        queue_request = Some(("remove", vec![id_key.clone()]));
                                    }
                                });
                                handle
                            });
                            row_rects.push((id_key.clone(), response.rect));
                            if handle.dragged() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            } else if handle.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                            }
                            if handle.drag_started() {
                                queue_drag = Some(crate::app::QueueDrag {
                                    id: id_key.clone(),
                                    from: index,
                                    slot: index,
                                });
                                drag_stopped = false;
                            }
                            if handle.drag_stopped() {
                                drag_stopped = true;
                            }
                            if response.clicked() && !child_clicked {
                                if queue_selected.contains(&id_key) {
                                    queue_selected.remove(&id_key);
                                } else {
                                    queue_selected.insert(id_key.clone());
                                }
                            }
                            let remove_ids = if selected_ids.len() > 1 && selected_ids.iter().any(|id| id == &id_key) {
                                selected_ids.clone()
                            } else {
                                vec![id_key.clone()]
                            };
                            response.context_menu(|ui| {
                                ui.set_min_width(144.0);
                                let label = if remove_ids.len() > 1 {
                                    format!("Remove {} selected", remove_ids.len())
                                } else {
                                    "Remove".to_string()
                                };
                                let remove = widgets::small_button(ui, &p, &label, ButtonKind::Danger, !active);
                                let remove = if active {
                                    remove.on_disabled_hover_text("This build is running. Stop it before removing it from the queue.")
                                } else {
                                    remove.on_hover_text("Remove from the run queue")
                                };
                                if remove.clicked() {
                                    queue_request = Some(("remove", remove_ids.clone()));
                                    ui.close_menu();
                                }
                            });
                        }
                    });
                if let Some(open_id) = open_error.clone() {
                    if let Some((_, anchor)) = row_rects.iter().find(|(id, _)| *id == open_id) {
                        if let Some(row) = queue_for_ui
                            .iter()
                            .enumerate()
                            .find(|(index, row)| queue_row_key(row, *index) == open_id)
                            .map(|(_, row)| row)
                        {
                            if draw_queue_error_popover(ui.ctx(), &p, &open_id, row, *anchor) {
                                open_error = None;
                            }
                        }
                    }
                }
                if let Some(mut drag) = queue_drag.clone() {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        drag.slot = row_rects.iter().filter(|(_, rect)| pos.y > rect.center().y).count();
                    }
                    let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    let primary_down = ui.input(|i| i.pointer.primary_down());
                    if cancelled {
                        queue_drag = None;
                    } else if drag_stopped || !primary_down {
                        queue_drag = None;
                        if let Some(target) = drag_target(drag.from, drag.slot, queue_for_ui.len()) {
                            queue_reorder = Some((drag.id, target));
                        }
                    } else {
                        paint_drop_line(ui, &p, &row_rects, drag.slot, Some(scroll_output.inner_rect));
                        queue_drag = Some(drag);
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                }
                ui.add_space(6.0);

                // Toolbar: queue management on the left, run actions on the right.
                let any_selected = !selected_ids.is_empty();
                let pause_text = selected_pause_label(&queue, &selected_ids);
                ui.horizontal(|ui| {
                    if widgets::small_button(ui, &p, pause_text, ButtonKind::Secondary, any_selected)
                        .on_disabled_hover_text("Select a queue row first.")
                        .on_hover_text(if pause_text == "Resume" {
                            "Resume selected queued rows"
                        } else {
                            "Pause selected queued rows"
                        })
                        .clicked()
                    {
                        queue_request = Some((if pause_text == "Resume" { "resume" } else { "pause" }, selected_ids.clone()));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let run_enabled = !running && !queue.is_empty() && !show_presentmon;
                        let mut run_clicked = None;
                        if widgets::small_button(ui, &p, "Abort", ButtonKind::Danger, running)
                            .on_disabled_hover_text("No run is active in this window.")
                            .clicked()
                        {
                            ephemeral_notice = Some(match self.bench_ui.abort() {
                                Ok(()) => ("Abort requested.".into(),Tone::Info),
                                Err(message) => (message,Tone::Red),
                            });
                        }
                        if widgets::small_button(ui, &p, "Run Queue", ButtonKind::Primary, run_enabled)
                            .on_disabled_hover_text(if show_presentmon { presentmon.as_str() } else { "The queue is empty." })
                            .clicked()
                        {
                            run_clicked = Some(Vec::new());
                        }
                        if widgets::small_button(ui, &p, "Run Selected", ButtonKind::Secondary, !running && any_selected && !selected_presentmon)
                            .on_disabled_hover_text(if selected_presentmon { presentmon.as_str() } else { "Select a queue row first." })
                            .clicked()
                        {
                            run_clicked = Some(selected_ids.clone());
                        }
                        if let Some(ids) = run_clicked {
                            match bridge::flights::start_queue(&ids) {
                                Ok(()) => {
                                    start_follow = true;
                                    ephemeral_notice = Some(("Preparing queued runs.".into(), Tone::Info));
                                }
                                Err(message) => ephemeral_notice = Some((message, Tone::Red)),
                            }
                        }
                    });
                });
                if show_presentmon {
                    ui.add_space(4.0);
                    muted_presentmon(ui, &p, &presentmon);
                }
            }
        });
        self.queue_drag = queue_drag;
        self.queue_selected = queue_selected;
        self.open_error = open_error;
        self.bench_ui.queue_expanded = queue_expanded;
        self.bench_ui.was_running = running;
        if start_follow {
            self.console_open = true;
            self.bench_ui.start_following();
        }

        if let Some((message, tone)) = ephemeral_notice {
            self.set_notice(message, tone);
        }
        if let Some((action, ids)) = queue_request {
            if ids.is_empty() {
                self.set_notice("Select a queue row first.", Tone::Amber);
            } else {
                let before_len = arr(&self.snapshot, "queue").len();
                match bridge::queue_action(action, &ids) {
                    Ok(snapshot) => {
                        let after_len = arr(&snapshot, "queue").len();
                        let reported_count = if action == "remove" {
                            before_len.saturating_sub(after_len)
                        } else {
                            ids.len()
                        };
                        self.snapshot = snapshot;
                        self.sync_defaults();
                        self.set_notice(queue_done_message(action, reported_count), Tone::Green);
                    }
                    Err(err) => self.set_notice(err, Tone::Red),
                }
            }
        }
        if let Some((id, to_index)) = queue_reorder {
            match bridge::queue_move(&id, to_index) {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.sync_defaults();
                    self.set_notice("Queue reordered.", Tone::Green);
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
        if let Some(view) = view_action {
            self.navigate(view);
        }
    }
}

fn queue_row_key(row: &Value, index: usize) -> String {
    let id = s(row, "id");
    if id.is_empty() {
        format!("{}-{index}", s(row, "slug"))
    } else {
        id.to_string()
    }
}

/// Toggles the single active queue error popover ID.
fn toggle_open_error(slot: &mut Option<String>, id_key: &str) {
    if slot.as_deref() == Some(id_key) {
        *slot = None;
    } else {
        *slot = Some(id_key.to_string());
    }
}

/// Rows that are running, preparing, waiting on elevation, or building may not be removed from the queue.
fn queue_row_active(row: &Value) -> bool {
    matches!(
        s(row, "status").trim().to_ascii_lowercase().as_str(),
        "running" | "active" | "building" | "preparing" | "waiting"
    )
}

/// Combines a row's lastResult and persistent compileNote for display in the row popover.
fn queue_row_detail(row: &Value) -> String {
    let last = s(row, "lastResult").trim();
    let note = s(row, "compileNote").trim();
    match (last.is_empty(), note.is_empty()) {
        (true, true) => String::new(),
        (false, true) => last.to_string(),
        (true, false) => note.to_string(),
        (false, false) => {
            if last.contains(note) {
                last.to_string()
            } else {
                format!("{last}\n\n{note}")
            }
        }
    }
}

/// Compact anchored popover for a queue row's full error/result text. Returns true to close it.
fn draw_queue_error_popover(
    ctx: &egui::Context,
    p: &Palette,
    id_key: &str,
    row: &Value,
    anchor: egui::Rect,
) -> bool {
    let last_result = queue_row_detail(row);
    if last_result.is_empty() {
        return false;
    }
    let is_error = {
        let st = s(row, "status").to_ascii_lowercase();
        st.contains("error") || st.contains("fail") || st.contains("cancel")
    };
    let tone = if is_error { Tone::Red } else { Tone::Amber };
    let screen = ctx.screen_rect();
    let width = 400.0_f32.min((screen.width() - 24.0).max(240.0));
    let est_height = 150.0;
    let x = (anchor.right() - width).clamp(screen.left() + 8.0, (screen.right() - width - 8.0).max(screen.left() + 8.0));
    let y = if anchor.bottom() + est_height > screen.bottom() - 8.0 {
        (anchor.top() - est_height - 4.0).max(screen.top() + 8.0)
    } else {
        anchor.bottom() + 4.0
    };
    let mut closed = false;
    egui::Area::new(egui::Id::new(("queue_error_popover", id_key)))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(x, y))
        .movable(false)
        .interactable(true)
        .show(ctx, |ui| {
            Frame::new()
                .fill(p.card)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        widgets::status_badge(ui, p, if is_error { "Error" } else { "Note" }, tone, false);
                        let name = if s(row, "name").is_empty() { s(row, "slug") } else { s(row, "name") };
                        ui.add(Label::new(RichText::new(name).size(13.0).color(p.text)).truncate().selectable(false));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::link_button(ui, p, "Close", true).clicked() {
                                closed = true;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.add(Label::new(RichText::new(last_result).size(12.0).color(p.text)).wrap().selectable(true));
                });
        });
    closed || ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// Whether this row runs, and with a kit that records with PresentMon. A Freecam flight does not use it.
fn needs_presentmon(row: &Value) -> bool {
    if bool_at(row, "paused") {
        return false;
    }
    let key = s(row, "testKitKey").trim().to_ascii_lowercase();
    if key.is_empty() {
        !s(row, "testKit").trim().to_ascii_lowercase().starts_with("freecam")
    } else {
        key != "freecam"
    }
}

fn selected_pause_label(queue: &[Value], selected_ids: &[String]) -> &'static str {
    let selected: Vec<&Value> = queue
        .iter()
        .filter(|row| selected_ids.iter().any(|id| id == s(row, "id")))
        .collect();
    if !selected.is_empty() && selected.iter().all(|row| bool_at(row, "paused")) {
        "Resume"
    } else {
        "Pause"
    }
}

fn drag_target(from: usize, slot: usize, len: usize) -> Option<usize> {
    if len == 0 || from >= len {
        return None;
    }
    let slot = slot.min(len);
    let target = if slot > from { slot - 1 } else { slot };
    let target = target.min(len - 1);
    (target != from).then_some(target)
}

fn console_body_height(running: bool, screen_height: f32) -> f32 {
    let share = if running { 0.32 } else { 0.22 };
    let min = if running { 220.0 } else { 150.0 };
    (screen_height * share).clamp(min, 320.0)
}

fn queue_rows_height(expanded: bool, screen_height: f32) -> f32 {
    if expanded {
        (screen_height * 0.55).clamp(300.0, 520.0)
    } else {
        216.0
    }
}

fn drag_handle(ui: &mut Ui, p: &Palette, id_key: &str, active: bool) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::new(18.0, 28.0));
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("queue_drag_handle", id_key)),
        egui::Sense::drag(),
    );
    let color = if active || response.dragged() {
        p.accent
    } else if response.hovered() {
        p.text
    } else {
        p.dim
    };
    let painter = ui.painter();
    let center = rect.center();
    for row in -1..=1 {
        for col in [-1.0_f32, 1.0] {
            painter.circle_filled(center + Vec2::new(col * 3.0, row as f32 * 4.0), 1.25, color);
        }
    }
    let response = response
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text("Drag to reorder");
    if response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    response
}

fn paint_drop_line(
    ui: &Ui,
    p: &Palette,
    rows: &[(String, egui::Rect)],
    slot: usize,
    clip: Option<egui::Rect>,
) {
    let Some((_, first)) = rows.first() else { return; };
    let Some((_, last)) = rows.last() else { return; };
    let y = if slot == 0 {
        first.top() - 3.0
    } else if slot >= rows.len() {
        last.bottom() + 3.0
    } else {
        (rows[slot - 1].1.bottom() + rows[slot].1.top()) * 0.5
    };
    let line = egui::Rect::from_min_max(
        egui::pos2(first.left(), y - 1.0),
        egui::pos2(first.right(), y + 1.0),
    );
    let clip = clip.unwrap_or_else(|| ui.clip_rect());
    let painter = ui.painter().with_clip_rect(clip);
    painter.rect_filled(line, egui::CornerRadius::same(1), p.accent);
    painter.circle_filled(egui::pos2(first.left() + 4.0, y), 3.0, p.accent);
    painter.circle_filled(egui::pos2(first.right() - 4.0, y), 3.0, p.accent);
}

fn queue_done_message(action: &str, count: usize) -> String {
    match action {
        "pause" => "Selected rows paused.".to_string(),
        "resume" => "Selected rows resumed.".to_string(),
        "remove" => if count == 1 { "Queue item removed.".to_string() } else { format!("{count} queue items removed.") },
        _ => "Queue updated.".to_string(),
    }
}

fn hardware_strip(ui: &mut Ui, p: &Palette, spec: &Value, platform: &str) {
    let missing = if bool_at(spec, "pending") { "Reading..." } else { "Unavailable" };
    let cpu = {
        let value = first_text(spec, &["CPU Model"]);
        if value.is_empty() { missing.to_string() } else { value }
    };
    let gpu = {
        let name = first_text(spec, &["GPU Model"]);
        if name.is_empty() {
            missing.to_string()
        } else {
            let mb = num(spec, "GPU Memory (MB)").unwrap_or(0.0);
            if mb > 0.0 { format!("{name} · {:.0} GB", mb / 1024.0) } else { name }
        }
    };
    let memory = {
        let gb = num(spec, "System Memory (GB)").unwrap_or(0.0);
        if gb > 0.0 { format!("{gb:.0} GB") } else { missing.to_string() }
    };
    let os = {
        let name = first_text(spec, &["OS Name", "OS Version"]);
        if !name.is_empty() {
            name
        } else if platform == "windows" {
            "Windows".to_string()
        } else if platform == "linux" {
            "Linux".to_string()
        } else {
            "Unavailable".to_string()
        }
    };
    let cards = [("PROCESSOR", cpu), ("GRAPHICS", gpu), ("MEMORY", memory), ("OS", os)];
    widgets::card(ui, p, |ui| {
        let width = ui.available_width() - 3.0 * ui.spacing().item_spacing.x;
        ui.horizontal_top(|ui| {
            for ((label, value), share) in cards.into_iter().zip([0.30, 0.29, 0.15, 0.26]) {
                let short = value.trim_start_matches("AMD ").trim_start_matches("NVIDIA GeForce ")
                    .trim_start_matches("Microsoft ").replace("(R)", "").replace("(TM)", "");
                let short = short.split(" 10.0.").next().unwrap_or(&short);
                let short = short.split(" Processor").next().unwrap_or(&short);
                let model = short.split_once("-Core").and_then(|(prefix, _)| prefix.rsplit_once(' '))
                    .map_or(short, |(name, _)| name);
                widgets::stack(ui, width * share, |ui| {
                    ui.set_width(width * share);
                    widgets::section_label(ui, p, label);
                    ui.add(Label::new(RichText::new(model).size(13.0).color(p.text))
                        .wrap().selectable(false)).on_hover_text(&value);
                });
            }
        });
    });
}

fn live_summary(live: &Value) -> (&str, String, String) {
    let running = bool_at(live, "running") && !s(live, "state").eq_ignore_ascii_case("idle");
    let state = match (running, s(live, "state")) {
        (false, _) => "IDLE",
        (true, "") => "RUNNING",
        (true, state) => state,
    };
    let metric = |keys: &[&str]| {
        let value = first_text(live, keys);
        if running && !value.trim().is_empty() { value } else { "-".to_owned() }
    };
    let scene = if running { metric(&["scene"]) } else { "No active run".to_owned() };
    let elapsed = num(live, "elapsed").filter(|v| running && *v >= 0.0)
        .map_or_else(|| "-".to_owned(), |v| format!("{v:.1}s"));
    let summary = format!("Elapsed {elapsed}   FPS {}   VRAM {}   Frame {}   Draws {}",
        metric(&["fps"]), metric(&["vram"]), metric(&["frametime", "frame"]), metric(&["draws"]));
    (state, scene, summary)
}

pub(super) fn live_strip(ui: &mut Ui, p: &Palette, live: &Value) {
    let (state, scene, summary) = live_summary(live);
    let tone = if state == "IDLE" { Tone::Neutral } else { Tone::Accent };
    widgets::card(ui, p, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
            widgets::section_label(ui, p, "LIVE RUN STATUS");
            ui.add_space(4.0);
            widgets::status_badge(ui, p, state, tone, true);
            let font = egui::FontId::monospace(11.5);
            let reserved = ui.painter().layout_no_wrap(summary.clone(), font.clone(), p.muted).size().x;
            let scene_w = (ui.available_width() - reserved - 16.0).max(80.0);
            cell(ui, scene_w, 22.0, |ui| {
                ui.add(Label::new(RichText::new(&scene).size(11.5).color(p.muted))
                    .truncate().selectable(false)).on_hover_text(&scene);
            });
            ui.add(Label::new(RichText::new(summary).font(font).color(p.muted)).selectable(false));
        });
    });
}

fn console_hint(value: &str, kit_label: &str) -> String {
    match value {
        "series-x" => "All queued runs use Series X. 16 GB VRAM recommended. With 12 GB or less the game can crash.".to_string(),
        "series-s" => "All queued runs use Series S. 12 GB VRAM recommended.".to_string(),
        _ => kit_description(if kit_label.to_ascii_lowercase().starts_with("freecam") { "freecam" } else { "activity-kit" }).to_string(),
    }
}

fn muted_presentmon(ui: &mut Ui, p: &Palette, message: &str) {
    ui.add(
        Label::new(RichText::new(message).size(12.0).color(p.amber))
            .wrap()
            .selectable(false),
    );
}

#[cfg(test)]
mod live_tests {
    use super::live_summary;
    use serde_json::json;

    #[test]
    fn idle_ignores_cached_scenes_and_counters() {
        for live in [
            json!({}),
            json!({"state":"IDLE", "running":false, "pass":"old suite", "scene":"old scene",
                "elapsed":123, "fps":60, "frametime":"17 ms", "vram":"1000 MB", "draws":98}),
            json!({"state":"FREECAM", "running":false, "scene":"last zone"}),
        ] {
            let (state, scene, metrics) = live_summary(&live);
            assert_eq!((state, scene.as_str()), ("IDLE", "No active run"));
            assert_eq!(metrics, "Elapsed -   FPS -   VRAM -   Frame -   Draws -");
        }
    }

    #[test]
    fn running_uses_current_scene_and_only_available_metrics() {
        let mut live = json!({"state":"WARM-UP", "running":true, "scene":"Starting", "pass":"old suite"});
        assert_eq!(live_summary(&live).1, "Starting");
        live = json!({"state":"FREECAM", "running":true, "scene":"Measured zone 2/6", "elapsed":3.14,
            "fps":"60.0", "frametime":"16.7 ms", "draws":0});
        let (state, scene, metrics) = live_summary(&live);
        assert_eq!((state, scene.as_str()), ("FREECAM", "Measured zone 2/6"));
        assert_eq!(metrics, "Elapsed 3.1s   FPS 60.0   VRAM -   Frame 16.7 ms   Draws 0");
    }
}

#[cfg(test)]
mod queue_tests {
    use super::{
        console_body_height, drag_target, needs_presentmon, queue_row_active, queue_rows_height,
        selected_pause_label, BenchUi, LIVE_LOG_LIMIT,
    };
    use crate::theme::Tone;
    use serde_json::json;

    #[test]
    fn only_the_running_or_building_row_cannot_be_removed() {
        for status in ["Running", "running", "Active", "building"] {
            assert!(queue_row_active(&json!({"status": status})), "{status}");
        }
        for status in ["Queued", "Paused", "Error", "Cancelled", "Done", "ready", ""] {
            assert!(!queue_row_active(&json!({"status": status})), "{status}");
        }
    }

    #[test]
    fn only_rows_that_run_with_presentmon_need_it() {
        assert!(!needs_presentmon(&json!({"testKitKey":"freecam", "testKit":"Freecam"})));
        assert!(!needs_presentmon(&json!({"testKit":"Freecam (Default)"})));
        assert!(!needs_presentmon(&json!({"testKitKey":"activity-kit", "paused":true})));
        assert!(needs_presentmon(&json!({"testKitKey":"activity-kit"})));
        assert!(needs_presentmon(&json!({})));
    }

    #[test]
    fn the_answer_to_an_abort_stays_on_the_page_that_asked() {
        let answers = |ok: bool, message: &str| json!({"events": [
            {"event": "run:completed", "payload": {}},
            {"event": "freecam:abort", "payload": {"ok": ok, "message": message}}
        ]});
        let left = |poll: &serde_json::Value| poll["events"].as_array().unwrap().len();
        let mut bench = BenchUi::default();

        // Asked on the Freecam page only.
        let mut poll = answers(true, "Press Abort again.");
        bench.keep_abort_answers(&mut poll, true);
        assert_eq!((left(&poll), bench.take_abort_answer()), (2, None));

        // Asked here: shown here, and not handed on.
        bench.abort_answers_due = 1;
        bench.keep_abort_answers(&mut poll, false);
        assert_eq!((left(&poll), bench.take_abort_answer()), (1, Some(("Press Abort again.".to_string(), Tone::Info))));
        assert!(!bench.waits_for_abort_answer());

        // Asked on both.
        bench.abort_answers_due = 1;
        let mut poll = answers(false, "");
        bench.keep_abort_answers(&mut poll, true);
        assert_eq!((left(&poll), bench.take_abort_answer()), (2, Some(("Abort failed.".to_string(), Tone::Red))));
    }

    #[test]
    fn pause_button_label_follows_selected_rows() {
        let queue = [
            json!({"id":"a", "paused":true}),
            json!({"id":"b", "paused":false}),
        ];
        let ids = |values: &[&str]| values.iter().map(|value| value.to_string()).collect::<Vec<_>>();
        assert_eq!(selected_pause_label(&queue, &ids(&[])), "Pause");
        assert_eq!(selected_pause_label(&queue, &ids(&["a"])), "Resume");
        assert_eq!(selected_pause_label(&queue, &ids(&["b"])), "Pause");
        assert_eq!(selected_pause_label(&queue, &ids(&["a", "b"])), "Pause");
    }

    #[test]
    fn drag_target_accounts_for_the_removed_row() {
        assert_eq!(drag_target(0, 0, 3), None);
        assert_eq!(drag_target(0, 1, 3), None);
        assert_eq!(drag_target(0, 2, 3), Some(1));
        assert_eq!(drag_target(0, 3, 3), Some(2));
        assert_eq!(drag_target(1, 0, 3), Some(0));
        assert_eq!(drag_target(1, 3, 3), Some(2));
        assert_eq!(drag_target(2, 0, 3), Some(0));
        assert_eq!(drag_target(2, 3, 3), None);
        assert_eq!(drag_target(3, 0, 3), None);
    }

    #[test]
    fn live_log_tracks_events_and_skips_duplicate_live_line() {
        let mut bench = BenchUi::default();
        bench.ingest_log_events(&json!({
            "events": [
                {"event": "run:log", "payload": {"line": "hello"}},
                {"event": "run:log", "payload": {"stream": "stderr", "line": "oops"}},
                {"event": "run:status", "payload": {}}
            ]
        }));
        assert_eq!(bench.log_text(), "hello\n[stderr] oops");
        bench.sync_live_line("oops");
        assert_eq!(bench.log_text(), "hello\n[stderr] oops");
        bench.sync_live_line("next");
        assert_eq!(bench.log_text(), "hello\n[stderr] oops\nnext");
        for i in 0..600 {
            bench.push_log_line(format!("line {i}"));
        }
        assert_eq!(bench.log_lines.len(), LIVE_LOG_LIMIT);
        assert_eq!(bench.log_lines.back().map(|line| line.as_str()), Some("line 599"));
    }

    #[test]
    fn console_and_queue_heights_stay_bounded() {
        assert!(console_body_height(true, 860.0) > console_body_height(false, 860.0));
        assert_eq!(console_body_height(true, 200.0), 220.0);
        assert_eq!(console_body_height(true, 5000.0), 320.0);
        assert_eq!(queue_rows_height(false, 860.0), 216.0);
        assert!(queue_rows_height(true, 860.0) >= queue_rows_height(false, 860.0));
        assert!(queue_rows_height(true, 5000.0) <= 520.0);
    }

    #[test]
    fn only_one_queue_error_popover_stays_open_and_active_statuses_are_protected() {
        let mut open: Option<String> = None;
        super::toggle_open_error(&mut open, "row-a");
        assert_eq!(open.as_deref(), Some("row-a"));
        super::toggle_open_error(&mut open, "row-b");
        assert_eq!(open.as_deref(), Some("row-b"));
        super::toggle_open_error(&mut open, "row-b");
        assert_eq!(open, None);

        for active_status in ["Running", "Active", "Building", "Preparing", "Waiting"] {
            assert!(super::queue_row_active(&json!({"status": active_status})), "{active_status}");
        }
        for removable in ["Queued", "Paused", "Error", "Done", "Cancelled"] {
            assert!(!super::queue_row_active(&json!({"status": removable})), "{removable}");
        }
    }
}

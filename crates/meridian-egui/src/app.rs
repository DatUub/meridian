//! Application shell: window state, sidebar, top bar and view dispatch.
use crate::data::{active_kit, arr, bool_at, build_has_exe, flight_id, is_finished_flight, num, obj, s};
use crate::frames::FrameStore;
use crate::theme::{self, Palette, Tone};
use crate::widgets::{self, ButtonKind, NavIcon};
use eframe::egui::{
    self, Align, Align2, Context, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, Response,
    RichText, ScrollArea, Sense, SidePanel, Stroke, Ui, UiBuilder, Vec2,
};
use meridian_lib::egui_bridge as bridge;
use serde_json::Value;
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Benchmarks,
    Builds,
    Kit,
    Results,
    Tools,
    Settings,
}

impl View {
    pub const ALL: [View; 6] = [
        View::Benchmarks,
        View::Builds,
        View::Kit,
        View::Results,
        View::Tools,
        View::Settings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            View::Benchmarks => "Benchmarks",
            View::Builds => "Builds",
            View::Kit => "Kit",
            View::Results => "Results",
            View::Tools => "Tools",
            View::Settings => "Settings",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            View::Benchmarks => "Run builds with the active kit and watch progress.",
            View::Builds => "Build library and release browser.",
            View::Kit => "Manage your kit, record routes and start Freecam flights.",
            View::Results => "Run rows, frame times and A/B overlays.",
            View::Tools => "Built-in diagnostics, command line reference and AI assistant setup.",
            View::Settings => "Paths, appearance and application options.",
        }
    }

    pub fn icon(self) -> NavIcon {
        match self {
            View::Benchmarks => NavIcon::Benchmarks,
            View::Builds => NavIcon::Builds,
            View::Kit => NavIcon::Kit,
            View::Results => NavIcon::Results,
            View::Tools => NavIcon::Tools,
            View::Settings => NavIcon::Settings,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub text: String,
    pub tone: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultsTab {
    Freecam,
    Activity,
}

pub struct ResultsState {
    pub tab: ResultsTab,
    pub open_flight: Option<String>,
    pub open_run: Option<String>,
    pub failed_open: Option<String>,
    pub compare_a: Option<String>,
    pub compare_b: Option<String>,
    pub search: String,
    pub show_incomplete: bool,
    pub zoom_zone: Option<i64>,
}

impl ResultsState {
    pub fn for_kit(freecam: bool) -> Self {
        Self {
            tab: if freecam { ResultsTab::Freecam } else { ResultsTab::Activity },
            open_flight: None,
            open_run: None,
            failed_open: None,
            compare_a: None,
            compare_b: None,
            search: String::new(),
            show_incomplete: false,
            zoom_zone: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum KitTab {
    #[default]
    Overview,
    Freecam,
}

#[derive(Clone, Debug)]
pub(crate) struct QueueDrag {
    pub id: String,
    pub from: usize,
    pub slot: usize,
}

/// What the NVIDIA driver holds for the chosen build. It takes a quarter of a second to say so, so a worker asks.
#[derive(Default)]
pub(crate) struct HeapReading {
    slug: Option<String>,
    value: Value,
    asked: bool,
    answer: Option<std::sync::mpsc::Receiver<Value>>,
}

impl HeapReading {
    /// Asks the driver again. The reading of before stays until its answer.
    pub(crate) fn forget(&mut self) {
        self.asked = false;
    }

    pub(crate) fn of(&mut self, slug: Option<&str>, ctx: &Context) -> &Value {
        self.of_with(slug, ctx, bridge::builds::builds_heap_state)
    }

    fn of_with(&mut self, slug: Option<&str>, ctx: &Context, read: impl FnOnce(&str) -> Value + Send + 'static) -> &Value {
        if self.slug.as_deref() != slug {
            *self = Self { slug: slug.map(str::to_owned), ..Default::default() };
        }
        match self.answer.as_ref().map(|answer| answer.try_recv()) {
            Some(Ok(value)) => {
                self.value = value;
                self.answer = None;
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => self.answer = None,
            _ => {}
        }
        if let Some(slug) = self.slug.clone().filter(|_| !self.asked && self.answer.is_none()) {
            self.asked = true;
            let (tx, rx) = std::sync::mpsc::channel();
            self.answer = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(read(&slug));
                ctx.request_repaint();
            });
        }
        &self.value
    }
}

/// The window was to be closed while it runs something, and the user is asked what to do.
#[derive(Default)]
struct Closing {
    /// "Stop it and close" was pressed: the window closes as soon as nothing runs.
    stopping: bool,
    /// Why the last Abort did not work.
    failure: Option<String>,
}

pub struct MeridianApp {
    kit_tab: KitTab,
    pub(crate) show_mcp: bool,
    pub(crate) cache_ui: crate::views::kit::CacheUi,
    pub(crate) allow_ui: crate::views::kit::AllowUi,
    pub(crate) view: View,
    pub(crate) snapshot: Value,
    next_live_poll: Instant,
    was_running: bool,
    closing: Option<Closing>,
    pub(crate) builds_ui: crate::views::builds::BuildsUi,
    pub(crate) freecam_ui: crate::views::freecam::FreecamUi,
    pub(crate) vr: crate::vr::VrState,
    pub(crate) settings_ui: crate::views::settings::SettingsUi,
    pub(crate) cli_tools: crate::views::stubs::CliToolsState,

    pub(crate) palette: Palette,
    pub(crate) notice: Option<Notice>,
    pub(crate) selected_build: Option<String>,
    pub(crate) heap: HeapReading,
    pub(crate) queue_drag: Option<QueueDrag>,
    pub(crate) queue_selected: HashSet<String>,
    pub(crate) open_errors: HashSet<String>,
    pub(crate) bench_ui: crate::views::bench::BenchUi,
    pub(crate) console_open: bool,
    pub(crate) add_kit_open: bool,
    pub(crate) add_kit_path: String,
    pub(crate) confirm_remove_kit: bool,
    pub(crate) results: ResultsState,
    pub(crate) frames: FrameStore,
}

impl MeridianApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::setup_fonts(&cc.egui_ctx);
        bridge::settle_rows_at_start();
        Self::from_snapshot(&cc.egui_ctx, bridge::snapshot())
    }

    fn from_snapshot(ctx: &Context, snapshot: Value) -> Self {
        let palette = Palette::from_snapshot(&snapshot);
        theme::apply_style(ctx, &palette);
        let freecam = active_kit(&snapshot).key == "freecam";
        let was_running = snapshot["live"]["running"] == true;
        let mut app = Self {
            view: View::Benchmarks,
            kit_tab: KitTab::Overview,
            show_mcp: false,
            cache_ui: Default::default(),
            allow_ui: Default::default(),
            was_running,
            closing: None,
            snapshot,
            builds_ui: Default::default(),
            freecam_ui: Default::default(),
            vr: crate::vr::VrState::new(),
            settings_ui: Default::default(),
            cli_tools: Default::default(),
            next_live_poll: Instant::now() + Duration::from_secs(1),
            palette,
            notice: None,
            selected_build: None,
            heap: HeapReading::default(),
            queue_drag: None,
            queue_selected: HashSet::new(),
            open_errors: HashSet::new(),
            bench_ui: Default::default(),
            console_open: true,
            add_kit_open: false,
            add_kit_path: String::new(),
            confirm_remove_kit: false,
            results: ResultsState::for_kit(freecam),
            frames: FrameStore::default(),
        };
        app.sync_defaults();
        app.notice = app.load_error();
        app
    }

    pub(crate) fn set_notice(&mut self, text: impl Into<String>, tone: Tone) {
        self.notice = Some(Notice { text: text.into(), tone });
    }

    /// Why Meridian could not read its saved settings. Empty ones stand in for them and nothing is saved until it can,
    /// so each page says it again. Settings that were damaged are said too, until something is saved.
    fn load_error(&self) -> Option<Notice> {
        [("load_error", Tone::Red), ("settings_lost", Tone::Amber)].into_iter()
            .map(|(key, tone)| Notice { text: s(&self.snapshot, key).to_string(), tone })
            .find(|notice| !notice.text.is_empty())
    }

    pub(crate) fn refresh_snapshot(&mut self, ctx: &Context) {
        let snapshot = bridge::snapshot();
        let palette = Palette::from_snapshot(&snapshot);
        if palette != self.palette {
            theme::apply_style(ctx, &palette);
            self.palette = palette;
        }
        self.snapshot = snapshot;
        self.heap.forget();
        self.sync_defaults();
        self.set_notice("State refreshed from the shared store.", Tone::Info);
        if let Some(error) = self.load_error() {
            self.notice = Some(error);
        }
    }

    pub(crate) fn active_kit_key(&self) -> String {
        active_kit(&self.snapshot).key
    }

    fn kit_tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (tab, title) in [(KitTab::Overview, "Overview"), (KitTab::Freecam, "Freecam")] {
                if widgets::segment_button(ui, &self.palette, title, None, self.kit_tab == tab, true).clicked() {
                    self.kit_tab = tab;
                    self.confirm_remove_kit = false;
                    self.notice = self.load_error();
                }
            }
        });
    }

    fn kit_content(&mut self, ui: &mut Ui) {
        match self.kit_tab {
            KitTab::Overview => self.view_kit(ui),
            KitTab::Freecam => self.view_freecam(ui),
        }
    }

    pub(crate) fn navigate(&mut self, view: View) {
        if self.view != view {
            self.notice = self.load_error();
            self.confirm_remove_kit = false;
            self.queue_drag = None;
            if view != View::Kit {
                self.add_kit_open = false;
            }
        }
        if view == View::Results {
            let freecam = self.active_kit_key() == "freecam";
            self.results = ResultsState::for_kit(freecam);
            // Keep the A/B comparison picks across visits when they still exist.
            self.sync_compare_defaults();
        }
        if view == View::Benchmarks {
            self.bench_ui.start_following();
        }
        self.view = view;
    }

    pub(crate) fn sync_defaults(&mut self) {
        let builds = arr(&self.snapshot, "builds");
        let selected_valid = self
            .selected_build
            .as_ref()
            .map(|slug| builds.iter().any(|card| s(card, "slug") == slug))
            .unwrap_or(false);
        if !selected_valid {
            self.selected_build = preferred_build_slug(&self.snapshot);
        }
        let queue_ids: HashSet<String> = arr(&self.snapshot, "queue").iter().map(|row| s(row, "id").to_string()).collect();
        self.queue_selected.retain(|id| queue_ids.contains(id));
        self.open_errors.retain(|id| queue_ids.contains(id));

        let flights = arr(obj(&self.snapshot, "freecam"), "history");
        let flight_ids: HashSet<String> = flights.iter().map(flight_id).collect();
        if let Some(open) = self.results.open_flight.clone() {
            if !flight_ids.contains(&open) {
                self.results.open_flight = None;
            }
        }
        if let Some(a) = self.results.compare_a.clone() {
            if !flight_ids.contains(&a) {
                self.results.compare_a = None;
            }
        }
        if let Some(b) = self.results.compare_b.clone() {
            if !flight_ids.contains(&b) {
                self.results.compare_b = None;
            }
        }
        if self.results.compare_a.is_some() && self.results.compare_a == self.results.compare_b {
            self.results.compare_b = None;
        }
        self.sync_compare_defaults();

        let runs = arr(obj(&self.snapshot, "results"), "runs");
        if let Some(open) = self.results.open_run.clone() {
            if !runs.iter().any(|run| s(run, "id") == open) {
                self.results.open_run = None;
            }
        }
        let failed = arr(&self.snapshot, "failedRuns");
        if let Some(open) = self.results.failed_open.clone() {
            if !failed.iter().any(|row| s(row, "name") == open) {
                self.results.failed_open = None;
            }
        }
    }

    fn sync_compare_defaults(&mut self) {
        if self.results.compare_a.is_none() {
            let flights = arr(obj(&self.snapshot, "freecam"), "history");
            // As in the web page, one that may be compared. Never by itself one that somebody else flew.
            let first = flights.iter().find(|flight| is_finished_flight(flight) && bool_at(flight, "comparable") && !flight["imported"].is_object());
            self.results.compare_a = first.map(flight_id);
        }
    }

    fn show_sidebar(&mut self, ctx: &Context) {
        let p = self.palette.clone();
        let width = (ctx.screen_rect().width() * 0.175).clamp(196.0, 236.0);
        SidePanel::left("meridian_sidebar")
            .resizable(false)
            .exact_width(width)
            .frame(Frame::new().fill(p.sidebar).inner_margin(Margin::symmetric(14, 16)))
            .show_separator_line(true)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                // What stands below the name takes about 640 points.
                crate::macabre::wordmark(ui, &p, ui.available_height() - 720.0);
                if !p.macabre {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(RichText::new("Uniform benchmarking & parity verification.").size(11.5).color(p.muted))
                            .wrap()
                            .selectable(false),
                    );
                    ui.add_space(12.0);
                }

                let mut clicked = None;
                for view in View::ALL {
                    let active = self.view == view;
                    if sidebar_nav_item(ui, &p, view.icon(), view.title(), active).clicked() {
                        clicked = Some(view);
                    }
                }
                if let Some(view) = clicked {
                    self.navigate(view);
                }

                ui.add_space(10.0);
                self.sidebar_checks(ui);
                self.sidebar_console(ui);

                let remaining = ui.available_height();
                if remaining > 54.0 {
                    ui.add_space(remaining - 54.0);
                }
                let status = s(&self.snapshot, "status");
                let version = s(&self.snapshot, "version");
                widgets::inset(ui, &p, |ui| {
                    ui.horizontal(|ui| {
                        if p.macabre { crate::macabre::candle(ui); } else { widgets::dot(ui, p.green, 7.0); }
                        ui.add(egui::Label::new(RichText::new(if status.is_empty() { "Ready" } else { status }).size(12.0).color(p.muted)).selectable(false));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(format!("v{version}")).size(11.0).monospace().color(p.dim)).selectable(false));
                        });
                    });
                });
            });
    }

    fn sidebar_checks(&mut self, ui: &mut Ui) {
        let builds = arr(&self.snapshot, "builds");
        let selected_slug = self
            .selected_build
            .as_deref()
            .filter(|slug| builds.iter().any(|card| s(card, "slug") == *slug))
            .map(str::to_string);
        let selected_card = selected_slug
            .as_deref()
            .and_then(|slug| builds.iter().find(|card| s(card, "slug") == slug))
            .cloned();
        let heap = self.heap.of(selected_slug.as_deref(), ui.ctx()).clone();

        let p = &self.palette;
        let project = obj(&self.snapshot, "project");
        let game = s(project, "game");
        let platform = s(project, "platform");
        let freecam = self.active_kit_key() == "freecam";
        let presentmon = s(&self.snapshot, "presentmonProblem");
        let ready_queue = arr(&self.snapshot, "queue").iter().filter(|row| !crate::data::bool_at(row, "paused")).count();

        let game_row = if game.trim().is_empty() {
            ("Game".to_string(), "Set in Settings".to_string(), Tone::Amber, None)
        } else {
            ("Game".to_string(), "Configured".to_string(), Tone::Green, None)
        };
        let build_row = match selected_card.as_ref() {
            Some(card) if build_has_exe(card) => {
                let name = if s(card, "name").is_empty() { s(card, "slug").to_string() } else { s(card, "name").to_string() };
                ("Build".to_string(), name, Tone::Green, None)
            }
            Some(card) if crate::data::bool_at(card, "blocked") => ("Build".to_string(), "Blocked".to_string(), Tone::Red, None),
            Some(card) => ("Build".to_string(), format!("{} · not built", if s(card, "name").is_empty() { s(card, "slug") } else { s(card, "name") }), Tone::Amber, None),
            None => ("Build".to_string(), "None selected".to_string(), Tone::Neutral, None),
        };
        let capture_row = if freecam {
            ("Capture".to_string(), "Freecam kit".to_string(), Tone::Info, None)
        } else if !presentmon.is_empty() {
            ("PresentMon".to_string(), "Needs attention".to_string(), Tone::Red, None)
        } else if platform == "windows" || platform.is_empty() {
            ("PresentMon".to_string(), "Ready".to_string(), Tone::Green, None)
        } else {
            ("Capture".to_string(), "System ready".to_string(), Tone::Green, None)
        };
        let queue_row = if ready_queue > 0 {
            ("Queue".to_string(), format!("{ready_queue} ready"), Tone::Accent, None)
        } else {
            ("Queue".to_string(), "Empty".to_string(), Tone::Neutral, None)
        };
        let (heap_value, heap_tone, heap_tooltip) = heap_check(selected_card.as_ref(), &heap);
        let heap_row = ("Heap".to_string(), heap_value, heap_tone, Some(heap_tooltip));
        let (vr_label, vr_openxr) = self.vr.probe.readiness();
        let (vr_tone, vr_tooltip) = if vr_openxr {
            (Tone::Green, format!("OpenXR runtime detected: {}. The VR preview on the Kit page does not use it yet: its numbers are calculated.", self.vr.probe.label()))
        } else {
            (Tone::Info, "No OpenXR runtime manifest was detected. The vr-openxr-v1 synthetic stereo fallback is active.".to_string())
        };
        let vr_row = ("VR".to_string(), vr_label, vr_tone, Some(vr_tooltip));
        let rows: [(String, String, Tone, Option<String>); 6] =
            [game_row, build_row, capture_row, queue_row, heap_row, vr_row];

        widgets::inset(ui, p, |ui| {
            ui.set_width(ui.available_width());
            widgets::section_label(ui, p, "CHECKS");
            ui.add_space(4.0);
            for (label, value, tone, tooltip) in rows {
                let response = ui.horizontal(|ui| {
                    let color = match tone {
                        Tone::Green => p.green,
                        Tone::Amber => p.amber,
                        Tone::Red => p.red,
                        Tone::Accent => p.accent,
                        Tone::Info => p.info,
                        Tone::Violet => p.violet,
                        Tone::Neutral => p.dim,
                    };
                    widgets::dot(ui, color, 6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add(egui::Label::new(RichText::new(label).size(12.0).color(p.text)).selectable(false));
                        ui.add(
                            egui::Label::new(RichText::new(value).size(11.0).color(p.muted))
                                .truncate()
                                .selectable(false),
                        );
                    });
                })
                .response;
                if let Some(tooltip) = tooltip {
                    response.on_hover_text(tooltip);
                }
            }
        });
    }

    fn show_topbar(&mut self, ui: &mut Ui) -> bool {
        let mut refresh = false;
        let p = self.palette.clone();
        let title = self.view.title();
        let subtitle = self.view.subtitle();
        let kit = active_kit(&self.snapshot);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(
                    egui::Label::new(RichText::new(title).font(crate::theme::title(&p, 22.0)).color(if p.macabre { p.accent_text } else { p.text }))
                        .selectable(false),
                );
                ui.add(
                    egui::Label::new(RichText::new(subtitle).font(crate::theme::regular(11.5)).color(p.muted))
                        .selectable(false),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::small_button(ui, &p, "Refresh", ButtonKind::Secondary, true)
                    .on_hover_text("Reload the shared state (F5)")
                    .clicked()
                {
                    refresh = true;
                }
                ui.add_space(2.0);
                widgets::status_badge(ui, &p, &format!("Kit · {}", kit.name), Tone::Accent, false);
            });
        });
        refresh
    }

    pub(crate) fn show_notice_bar(&mut self, ui: &mut Ui) {
        let Some(notice) = self.notice.clone() else { return; };
        let p = self.palette.clone();
        if widgets::notice_banner(ui, &p, &notice.text, notice.tone) {
            self.notice = None;
        }
        ui.add_space(10.0);
    }

    /// Takes the new live status and says whether a run ended since the last one. The Freecam page writes each status it
    /// polls into the snapshot, so what ran before has its own field.
    fn take_live(&mut self, live: Value) -> bool {
        let running = live["running"] == true;
        self.snapshot["live"] = live;
        std::mem::replace(&mut self.was_running, running) && !running
    }

    /// Shows what the backend answered to an Abort of the Benchmarks page or of the question below, on any page.
    fn show_abort_answer(&mut self) {
        // The Freecam page polls by itself.
        let freecam_open = self.view == View::Kit && self.kit_tab == KitTab::Freecam;
        if self.bench_ui.waits_for_abort_answer() && !freecam_open {
            self.bench_ui.poll_events(self.freecam_ui.aborting);
        }
        let Some((message, tone)) = self.bench_ui.take_abort_answer() else { return; };
        if let Some(closing) = &mut self.closing {
            closing.failure = (tone == Tone::Red).then_some(message);
        } else {
            self.set_notice(message, tone);
        }
    }

    /// A run, a recording or a Build ends with the window, so closing it asks first.
    fn ask_before_close(&mut self, ctx: &Context, busy: impl FnOnce() -> bool) {
        let requested = ctx.input(|i| i.viewport().close_requested());
        if !requested && self.closing.is_none() {
            return;
        }
        if !busy() {
            // When it ended by itself, before an answer, the window stays: nothing is lost with one more click.
            if self.closing.take().is_some_and(|closing| closing.stopping) && !requested {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        if requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // Closed from the taskbar, the question would stay out of sight.
            if ctx.input(|i| i.viewport().minimized) == Some(true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let closing = self.closing.get_or_insert_with(Closing::default);
        let p = &self.palette;
        let what = running_words(obj(&self.snapshot, "live"), &bridge::builds::builds_build_status());
        let (mut keep, mut stop) = (false, false);
        egui::Modal::new(egui::Id::new("ask_before_close")).frame(Frame::NONE).show(ctx, |ui| {
            ui.set_width(440.0);
            widgets::card(ui, p, |ui| {
                let line = |ui: &mut Ui, text: &str, color: egui::Color32| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(color)).wrap().selectable(false));
                };
                widgets::heading(ui, p, "Close Macabre Bench Tool?", 15.0);
                ui.add_space(4.0);
                line(ui, &what, p.text);
                line(ui, if closing.stopping {
                    "Macabre Bench Tool stops it and closes when it has ended. Press \"Stop it and close\" again to end it at once."
                } else {
                    "It ends when the window closes."
                }, p.muted);
                if let Some(failure) = &closing.failure {
                    line(ui, failure, p.red);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    stop = widgets::small_button(ui, p, "Stop it and close", ButtonKind::Danger, true).clicked();
                    // After an Abort it does not go on, but the window can stay.
                    let label = if closing.stopping { "Keep the window open" } else { "Keep running" };
                    keep = widgets::small_button(ui, p, label, ButtonKind::Secondary, true).clicked();
                });
            });
        });
        if stop {
            closing.stopping = true;
            closing.failure = self.bench_ui.abort().err();
        } else if keep {
            self.closing = None;
        }
    }
}

impl eframe::App for MeridianApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if Instant::now() >= self.next_live_poll {
            if self.take_live(bridge::live_snapshot()) {
                self.snapshot = bridge::snapshot();
                self.heap.forget();
                self.sync_defaults();
            } else if self.snapshot["live"]["running"] == true {
                self.snapshot["queue"] = bridge::current_queue();
            }
            self.next_live_poll = Instant::now() + Duration::from_secs(1);
        }
        if bool_at(&self.snapshot["pcSpec"], "pending") {
            if let Some(spec) = bridge::pc_spec_when_known() {
                self.snapshot["pcSpec"] = spec;
            }
        }
        ctx.request_repaint_after(self.next_live_poll.saturating_duration_since(Instant::now()));
        self.show_abort_answer();
        if ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            self.refresh_snapshot(ctx);
        }
        let mut refresh = false;
        let busy = self.snapshot["live"]["running"] == true || bridge::flights::busy();
        crate::macabre::allow_motion(ctx, !busy && ctx.input(|i| i.focused));
        self.show_sidebar(ctx);
        let p = self.palette.clone();
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.canvas).inner_margin(Margin::symmetric(22, 16)))
            .show(ctx, |ui| {
                if p.macabre && s(&self.snapshot["settings"], "background_image").is_empty() {
                    crate::macabre::backdrop(ui.painter(), ui.max_rect().expand2(Vec2::new(22.0, 16.0)), self.view.icon());
                }
                self.paint_backdrop(ui);
                refresh = self.show_topbar(ui);
                ui.add_space(10.0);
                if self.view == View::Kit {
                    self.kit_tabs(ui);
                    ui.add_space(4.0);
                } else if self.view == View::Tools {
                    ui.horizontal(|ui| {
                        for (label, mcp) in [("CLI", false), ("MCP", true)] {
                            if widgets::segment_button(ui, &p, label, None, self.show_mcp == mcp, true).clicked() {
                                self.show_mcp = mcp;
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt(("view_scroll", self.view.title(), (self.view == View::Kit).then_some(self.kit_tab), self.view == View::Tools && self.show_mcp))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.show_notice_bar(ui);
                        match self.view {
                            View::Benchmarks => self.view_benchmarks(ui),
                            View::Builds => self.view_builds(ui),
                            View::Kit => self.kit_content(ui),
                            View::Results => self.view_results(ui),
                            View::Tools => self.view_tools(ui),
                            View::Settings => self.view_settings(ui),
                        }
                        ui.add_space(20.0);
                    });
            });
        if refresh {
            self.refresh_snapshot(ctx);
        }
        self.ask_before_close(ctx, bridge::flights::busy);
    }
}

/// What this window runs, for the question before it closes.
fn running_words(live: &Value, build: &Value) -> String {
    if build["running"] == true {
        return format!("The Build of {} is running.", s(build, "name"));
    }
    let label = s(live, "label");
    match s(live, "state") {
        "RECORDER" => "The route recorder is open. A recording that is not saved is lost.".to_string(),
        "PREPARING" => "The run queue is running.".to_string(),
        // The status is of another Meridian, or it is not there yet.
        _ if live["running"] != true || live["elsewhere"] == true || label.is_empty() => "A run is starting or ending.".to_string(),
        _ => format!("{label} is running."),
    }
}

fn preferred_build_slug(snapshot: &Value) -> Option<String> {
    let builds = arr(snapshot, "builds");
    let unbuilt = builds
        .iter()
        .find(|card| !crate::data::bool_at(card, "blocked") && !build_has_exe(card));
    let usable = builds.iter().find(|card| !crate::data::bool_at(card, "blocked"));
    let first = builds.first();
    unbuilt
        .or(usable)
        .or(first)
        .map(|card| s(card, "slug").to_string())
        .filter(|slug| !slug.is_empty())
}

fn heap_check(card: Option<&Value>, heap: &Value) -> (String, Tone, String) {
    let Some(card) = card else {
        return (
            "No build selected".to_string(),
            Tone::Neutral,
            "Select a build to inspect its NVIDIA shader heap profile.".to_string(),
        );
    };
    let configured = num(card, "nvidia_heap_mb")
        .map(|value| value.round() as u32)
        .filter(|value| *value == 1024 || *value == 2048);
    let state = s(heap, "state");
    let wanted = num(heap, "wanted_mb")
        .map(|value| value.round() as u32)
        .or(configured)
        .unwrap_or(2048);
    let active = num(heap, "active_mb").map(|value| value.round() as u32);
    let text = s(heap, "text");
    let profile = s(heap, "profile");
    let profile_note = if profile.is_empty() {
        String::new()
    } else {
        format!(" Driver profile: {profile}.")
    };
    let help = "Shader heap size in the NVIDIA driver profile of this build. 2048 MB is recommended: the driver's 512 MB can crash long flights.";
    match state {
        "active" => {
            let mb = active.unwrap_or(wanted);
            let label = if configured.is_some() { "Configured" } else { "Default" };
            let detail = if text.is_empty() {
                format!("{mb} MB shader heap is active.")
            } else {
                format!("{text}.")
            };
            (
                format!("{label} · {mb} MB"),
                Tone::Green,
                format!("{detail}{profile_note} {help}"),
            )
        }
        "needs_admin" => {
            let detail = if text.is_empty() {
                format!("{wanted} MB needs administrator rights to apply.")
            } else {
                format!("{text}.")
            };
            (
                format!("Admin required · {wanted} MB"),
                Tone::Amber,
                format!(
                    "{detail}{profile_note} Open Builds and click Set (UAC), or start Macabre Bench Tool once as administrator."
                ),
            )
        }
        "pending" => {
            let detail = if text.is_empty() {
                format!("{wanted} MB is applied when a run starts.")
            } else {
                format!("{text}.")
            };
            (
                format!("Pending · {wanted} MB"),
                Tone::Amber,
                format!("{detail}{profile_note} Macabre Bench Tool applies it automatically when a run starts."),
            )
        }
        "failed" => {
            let detail = if text.is_empty() {
                format!("{wanted} MB could not be applied.")
            } else {
                format!("{text}.")
            };
            (
                format!("Not applied · {wanted} MB"),
                Tone::Amber,
                format!("{detail}{profile_note} Open Builds and click Retry (UAC)."),
            )
        }
        "unknown" => {
            let detail = if text.is_empty() {
                "The active NVIDIA shader heap could not be read.".to_string()
            } else {
                text.to_string()
            };
            let lower = detail.to_ascii_lowercase();
            if lower.contains("no nvidia driver") {
                (
                    "Non-NVIDIA".to_string(),
                    Tone::Neutral,
                    format!("{detail} Shader heap profiles apply only on NVIDIA GPUs."),
                )
            } else {
                ("Unavailable".to_string(), Tone::Amber, detail)
            }
        }
        _ => match configured {
            Some(mb) => (
                format!("Configured · {mb} MB"),
                Tone::Green,
                format!("{mb} MB is configured in Macabre Bench Tool and applied when a run starts. Build the executable and open Builds to see the active driver value."),
            ),
            None => (
                "Default".to_string(),
                Tone::Neutral,
                format!("No override is configured. 2048 MB is used on NVIDIA GPUs when a run starts. {help}"),
            ),
        },
    }
}

fn sidebar_nav_item(ui: &mut Ui, p: &Palette, icon: NavIcon, label: &str, active: bool) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 36.0), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let state = theme::ActionState::of(&response);
    if p.macabre {
        if active || hovered || response.has_focus() {
            crate::macabre::nav_bar(painter, rect, active, &response);
        }
    } else if active || hovered || response.is_pointer_button_down_on() {
        let kind = if active { ButtonKind::Primary } else { ButtonKind::Ghost };
        let colors = p.action(kind, state);
        painter.rect_filled(rect, CornerRadius::same(6), colors.fill);
        painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0_f32, colors.border), egui::StrokeKind::Inside);
    }
    if active && !p.macabre {
        let bar = Rect::from_min_size(Pos2::new(rect.left() + 1.0, rect.top() + 7.0), Vec2::new(2.5, rect.height() - 14.0));
        painter.rect_filled(bar, CornerRadius::same(2), p.accent);
    }
    let icon_color = if active { p.accent } else if hovered { p.muted } else { p.dim };
    // The ends of the painted bar are torn: the icon stands behind them.
    let left = rect.left() + if p.macabre { 20.0 } else { 10.0 };
    let icon_rect = Rect::from_min_size(Pos2::new(left, rect.center().y - 9.0), Vec2::splat(18.0));
    ui.scope_builder(
        UiBuilder::new().max_rect(icon_rect).layout(Layout::left_to_right(Align::Center)),
        |ui| {
            widgets::nav_icon(ui, p, icon, icon_color);
        },
    );
    ui.painter().text(
        Pos2::new(left + if p.macabre { 32.0 } else { 28.0 }, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.5),
        if active { p.text } else if hovered { p.text } else { p.muted },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[test]
fn closing_the_window_asks_first_while_something_runs() {
    use egui::{ViewportCommand, ViewportEvent, ViewportId};
    let ctx = Context::default();
    theme::setup_fonts(&ctx);
    let mut app = MeridianApp::from_snapshot(&ctx, serde_json::json!({"live":{"running":true,"state":"FREECAM","label":"Freecam Series S"}}));
    let frame = |app: &mut MeridianApp, close: bool, busy: bool| {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280., 860.))),
            ..Default::default()
        };
        if close {
            input.viewports.entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close);
        }
        let output = ctx.run(input, |ctx| app.ask_before_close(ctx, || busy));
        let commands = &output.viewport_output[&ViewportId::ROOT].commands;
        (commands.contains(&ViewportCommand::CancelClose), commands.contains(&ViewportCommand::Close))
    };
    assert_eq!(frame(&mut app, true, false), (false, false), "nothing runs, so the window just closes");
    assert!(app.closing.is_none());

    assert_eq!(frame(&mut app, true, true), (true, false));
    assert!(app.closing.is_some());
    assert_eq!(frame(&mut app, false, false), (false, false), "it ended before an answer");
    assert!(app.closing.is_none());

    frame(&mut app, true, true);
    app.closing.as_mut().unwrap().stopping = true;
    assert_eq!(frame(&mut app, false, true), (false, false), "it still ends");
    assert_eq!(frame(&mut app, false, false), (false, true));
    assert!(app.closing.is_none());
}

#[test]
fn a_comparison_starts_with_a_flight_of_this_pc() {
    use serde_json::json;
    let flight = |dir: &str| json!({"dir": dir, "comparable": true, "complete": true, "measured": {"fps": 60.0}});
    let mut other = flight("imported-1");
    other["imported"] = json!({"from": "a.zip"});
    let ctx = Context::default();
    let app = MeridianApp::from_snapshot(&ctx, json!({"freecam": {"history": [other.clone(), flight("own")]}}));
    assert_eq!(app.results.compare_a.as_deref(), Some("own"));
    let app = MeridianApp::from_snapshot(&ctx, json!({"freecam": {"history": [other]}}));
    assert_eq!(app.results.compare_a, None);
}

#[test]
fn the_question_before_closing_names_what_runs() {
    use serde_json::json;
    let words = |live: Value| running_words(&live, &json!({"running":false,"name":"Old"}));
    assert_eq!(running_words(&Value::Null, &json!({"running":true,"name":"Demo"})), "The Build of Demo is running.");
    assert_eq!(words(json!({"running":true,"state":"FREECAM","label":"Freecam Series S"})), "Freecam Series S is running.");
    assert_eq!(words(json!({"running":true,"state":"PREPARING","label":""})), "The run queue is running.");
    assert!(words(json!({"running":true,"state":"RECORDER","label":"Route recorder"})).contains("not saved"));
    assert_eq!(words(json!({"running":true,"elsewhere":true,"label":"Freecam"})), "A run is starting or ending.");
}

#[test]
fn each_entry_of_the_sidebar_opens_its_page() {
    use egui::{Event, Modifiers, PointerButton};
    let ctx = Context::default();
    theme::setup_fonts(&ctx);
    let mut app = MeridianApp::from_snapshot(&ctx, serde_json::json!({}));
    let mut frame = |events: Vec<Event>| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280., 860.))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.show_sidebar(ctx));
        app.view
    };
    frame(Vec::new());
    let entries = [(153., View::Builds), (186., View::Kit), (219., View::Results), (252., View::Tools), (285., View::Settings), (120., View::Benchmarks)];
    for quick in [false, true] {
        for (y, view) in entries {
            let pos = Pos2::new(112., y);
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let click = [Event::PointerMoved(pos), button(true), button(false)];
            // A quick tap has all three between two frames.
            let after = if quick { frame(click.to_vec()) } else { click.map(|event| frame(vec![event]))[2] };
            assert!(after == view, "the entry at {y}, quick: {quick}");
        }
    }
}

#[test]
fn drawing_a_page_leaves_the_state_as_it_was() {
    use serde_json::json;
    let ctx = Context::default();
    theme::setup_fonts(&ctx);
    let flight = |at: u32| json!({"dir": format!("C:/flights/{at}"), "build": "Demo", "complete": true, "comparable": true, "measured": {"fps": 60.0}});
    for state in [json!({}), json!({"freecam": {"history": [flight(1), flight(2)]}, "builds": [{"slug": "demo", "name": "Demo"}]})] {
        let mut app = MeridianApp::from_snapshot(&ctx, state.clone());
        for _ in 0..2 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| { app.view_results(ui); app.view_builds(ui); });
            });
        }
        for key in ["freecam", "builds"] {
            let empty = |value: &Value| value.is_null() || *value == json!({"history": null});
            assert!(app.snapshot[key] == state[key] || empty(&app.snapshot[key]) && empty(&state[key]), "{key}: {}", app.snapshot[key]);
        }
    }
}

#[test]
fn the_heap_of_the_driver_is_read_beside_the_window() {
    use serde_json::json;
    let ctx = Context::default();
    let mut heap = HeapReading::default();
    let wait = |heap: &mut HeapReading, slug: &str, wanted: &Value| {
        for _ in 0..500 {
            if heap.of_with(Some(slug), &ctx, |_| panic!("asked already")) == wanted { return; }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no answer");
    };
    assert!(heap.of_with(None, &ctx, |_| panic!("no build")).is_null());
    assert!(heap.of_with(Some("a"), &ctx, |slug| json!(slug)).is_null(), "it does not wait");
    wait(&mut heap, "a", &json!("a"));
    heap.forget();
    assert_eq!(heap.of_with(Some("a"), &ctx, |_| json!("new")), &json!("a"), "the old one until the answer");
    wait(&mut heap, "a", &json!("new"));
    assert!(heap.of_with(Some("b"), &ctx, |slug| json!(slug)).is_null(), "never that of another build");
    wait(&mut heap, "b", &json!("b"));
}

#[test]
fn a_run_that_ends_on_the_freecam_page_is_noticed() {
    use serde_json::json;
    let mut app = MeridianApp::from_snapshot(&Context::default(), json!({"live":{"running":false}}));
    assert!(!app.take_live(json!({"running":true})));
    app.snapshot["live"] = json!({"running":false}); // as the Freecam page does
    assert!(app.take_live(json!({"running":false})));
    assert!(!app.take_live(json!({"running":false})));
}

#[test]
fn settings_that_cannot_be_read_are_said_on_every_page() {
    let mut app = MeridianApp::from_snapshot(&Context::default(), serde_json::json!({"load_error":"Access is denied."}));
    for view in [View::Builds, View::Kit] {
        let notice = app.notice.take().unwrap();
        assert_eq!((notice.text.as_str(), notice.tone), ("Access is denied.", Tone::Red));
        app.navigate(view);
    }
    assert!(app.notice.is_some());
    let lost = MeridianApp::from_snapshot(&Context::default(), serde_json::json!({"settings_lost":"Started with empty ones."})).notice.unwrap();
    assert_eq!((lost.text.as_str(), lost.tone), ("Started with empty ones.", Tone::Amber));
}

#[test]
fn sidebar_heap_check_reports_configured_default_and_admin_states() {
    use serde_json::json;
    let card = json!({"slug":"demo","name":"Demo","nvidia_heap_mb":2048,"installed":true});
    let active = json!({"state":"active","wanted_mb":2048,"active_mb":2048,"profile":"Meridian demo.exe","text":"Active: 2048 MB"});
    let (value, tone, tooltip) = heap_check(Some(&card), &active);
    assert_eq!(value, "Configured · 2048 MB");
    assert_eq!(tone, Tone::Green);
    assert!(tooltip.contains("Meridian demo.exe"), "{tooltip}");

    let default_card = json!({"slug":"demo","name":"Demo"});
    let (value, tone, _) = heap_check(Some(&default_card), &active);
    assert_eq!(value, "Default · 2048 MB");
    assert_eq!(tone, Tone::Green);

    let needs_admin = json!({"state":"needs_admin","wanted_mb":2048,"active_mb":512,"text":"Active: 512 MB. 2048 MB: Needs Admin / UAC to apply"});
    let (value, tone, tooltip) = heap_check(Some(&card), &needs_admin);
    assert_eq!(value, "Admin required · 2048 MB");
    assert_eq!(tone, Tone::Amber);
    assert!(tooltip.contains("Set (UAC)"), "{tooltip}");

    let (value, tone, _) = heap_check(Some(&card), &Value::Null);
    assert_eq!(value, "Configured · 2048 MB");
    assert_eq!(tone, Tone::Green);

    let (value, tone, _) = heap_check(None, &Value::Null);
    assert_eq!(value, "No build selected");
    assert_eq!(tone, Tone::Neutral);

    let no_nvidia = json!({"state":"unknown","wanted_mb":2048,"active_mb":null,"text":"Unknown: no NVIDIA driver found"});
    let (value, tone, tooltip) = heap_check(Some(&card), &no_nvidia);
    assert_eq!(value, "Non-NVIDIA");
    assert_eq!(tone, Tone::Neutral);
    assert!(tooltip.contains("NVIDIA"), "{tooltip}");

    let unavailable = json!({"state":"unknown","wanted_mb":2048,"active_mb":null,"text":"Unknown: only known on Windows"});
    let (value, tone, _) = heap_check(Some(&card), &unavailable);
    assert_eq!(value, "Unavailable");
    assert_eq!(tone, Tone::Amber);
}

#[test]
fn benchmarks_and_sidebar_render_queue_and_heap_checks() {
    use serde_json::json;
    let ctx = Context::default();
    theme::setup_fonts(&ctx);
    let snapshot = json!({
        "project":{"game":"","platform":"windows","testKit":"Freecam (Default)","testKitKey":"freecam"},
        "settings":{"theme":"dark"},
        "themes":[{"id":"dark","name":"Dark"}],
        "pcSpec":{"CPU Model":"Test CPU","GPU Model":"Test GPU","GPU Memory (MB)":8192,"System Memory (GB)":32},
        "builds":[],
        "queue":[
            {"id":"a","slug":"alpha","name":"Alpha","revision":"refs/tags/v1","testKit":"Freecam","status":"queued"},
            {"id":"b","slug":"beta","name":"Beta","revision":"refs/tags/v2","testKit":"Freecam","status":"paused","paused":true,"lastResult":"failed to start"}
        ],
        "live":{"running":false},
        "presentmonProblem":null
    });
    let mut app = MeridianApp::from_snapshot(&ctx, snapshot);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280., 860.))),
        ..Default::default()
    };
    let output = ctx.run(input, |ctx| {
        SidePanel::left("test_sidebar")
            .exact_width(220.0)
            .show(ctx, |ui| app.sidebar_checks(ui));
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.set_width(1000.0);
            app.view_benchmarks(ui);
        });
    });
    assert!(!output.shapes.is_empty());
}

#[test]
fn native_editors_render_with_and_without_a_build() {
    use serde_json::json;
    let ctx = Context::default();
    theme::setup_fonts(&ctx);
    for builds in [json!([]), json!([{"slug":"demo","name":"Demo","exe_path":"D:/demo.exe","revision":"123abc"}])] {
        let snapshot = json!({
            "settings":{"fields":[{"key":"game","label":"Game executable","value":"D:/game.exe"}],
                "theme":"dark","background_dim":0.65,"background_blur":4.0,"telemetry_enabled":false},
            "themes":[{"id":"dark","name":"Dark"}],
            "freecam":{"runner":{"ok":true},"routes":[{"file":"demo.json","name":"demo"}],"route":"demo.json"},
            "builds":builds,"live":{"running":false}
        });
        let mut app = MeridianApp::from_snapshot(&ctx,snapshot);
        for width in [1040.,1280.,1440.] {
            for (view, tab) in [
                (View::Builds, KitTab::Overview),
                (View::Kit, KitTab::Overview),
                (View::Kit, KitTab::Freecam),
                (View::Tools, KitTab::Overview),
                (View::Settings, KitTab::Overview),
            ] {
                app.kit_tab = tab;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width,860.))),
                    ..Default::default()
                };
                let output = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.set_width(width - 250.);
                        match view {
                            View::Builds => app.view_builds(ui),
                            View::Kit => {
                                app.kit_tabs(ui);
                                app.kit_content(ui);
                            }
                            View::Tools => {
                                app.show_mcp = false;
                                app.view_tools(ui);
                                app.show_mcp = true;
                                app.view_tools(ui);
                            }
                            View::Settings => app.view_settings(ui),
                            _ => unreachable!(),
                        }
                    });
                });
                assert!(!output.shapes.is_empty());
            }
        }
    }
}

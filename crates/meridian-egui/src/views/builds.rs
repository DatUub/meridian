//! Builds view: build library, configuration, add/import, removal, queueing, building
//! and the git.gtahub.st Build Browser.
use crate::app::MeridianApp;
use crate::data::{arr, bool_at, build_has_exe, clean_path, num, obj, s};
use crate::theme::{Palette, Tone};
use crate::widgets::{self, ButtonKind};
use eframe::egui::{
    self, Align, Context, Frame, Label, Layout, Margin, RichText, ScrollArea, TextEdit, Ui,
};
use meridian_lib::egui_bridge as bridge;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

const FORGE_PAGE_SIZE: usize = 12;
const HEAP_HELP: &str = "Shader heap size in the NVIDIA driver profile of this build. 2048 MB is recommended: with the driver's 512 MB, long flights can crash. Macabre Bench Tool sets it when a run starts, which needs administrator rights once. It then stays in the driver until you change it.";

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum BuildsTab {
    #[default]
    MyBuilds,
    Browser,
}

#[derive(Clone)]
struct DeleteTarget {
    slug: String,
    name: String,
    folder: String,
}

#[derive(Default)]
struct ForgeUi {
    loaded: bool,
    loading: bool,
    error: String,
    builds: Vec<Value>,
    scanned: usize,
    fetched_at: Option<Instant>,
    search: String,
    os: String,
    gpu: String,
    page: usize,
    details: HashMap<String, Value>,
    details_pending: HashSet<String>,
    load_rx: Option<Receiver<Result<Value, String>>>,
    details_rx: Option<Receiver<(String, Result<Value, String>)>>,
}

/// View state owned by `MeridianApp` and kept across frames.
#[derive(Default)]
pub struct BuildsUi {
    edit: Option<(String, String, String)>,
    tab: BuildsTab,
    add_open: bool,
    add_urls: String,
    confirm_delete: Option<DeleteTarget>,
    delete_job: Option<Receiver<Result<(Value, String), String>>>,
    heap: Value,
    heap_job: Option<Receiver<Result<(Value, String), String>>>,
    update_job: Option<Receiver<Result<(bool, String), String>>>,
    forge: ForgeUi,
    build_seq: u64,
    build_running: bool,
    show_build_log: bool,
}

#[derive(Default)]
struct BuildsActions {
    save_edit: Option<(String, String, String)>,
    select: Option<String>,
    submit_urls: Option<String>,
    import_file: bool,
    import_folder: bool,
    open_folder: Option<String>,
    build: Option<String>,
    enqueue: Option<String>,
    confirm_delete: Option<DeleteTarget>,
    delete_now: Option<DeleteTarget>,
    cancel_delete: bool,
    heap_change: Option<Option<u32>>,
    heap_apply: Option<String>,
    check_update: Option<String>,
    forge_load: Option<bool>,
    forge_add: Option<(String, Option<String>)>,
    forge_details_wanted: Vec<String>,
}

impl MeridianApp {
    pub(crate) fn view_builds(&mut self, ui: &mut Ui) {
        self.builds_poll_jobs(ui.ctx());
        let p = self.palette.clone();
        // Taken for as long as the page is drawn: a copy in each frame has all past flights in it.
        let snapshot = std::mem::take(&mut self.snapshot);
        let builds = arr(&snapshot, "builds");
        let build_status = bridge::builds::builds_build_status();

        // Tabs.
        let mut clicked_tab: Option<BuildsTab> = None;
        ui.horizontal(|ui| {
            let active = self.builds_ui.tab;
            if widgets::segment_button(
                ui,
                &p,
                "My Builds",
                Some(builds.len()),
                active == BuildsTab::MyBuilds,
                true,
            )
            .clicked()
            {
                clicked_tab = Some(BuildsTab::MyBuilds);
            }
            let browser_count = if self.builds_ui.forge.loaded {
                Some(self.builds_ui.forge.builds.len())
            } else {
                None
            };
            if widgets::segment_button(
                ui,
                &p,
                "Build Browser",
                browser_count,
                active == BuildsTab::Browser,
                true,
            )
            .clicked()
            {
                clicked_tab = Some(BuildsTab::Browser);
            }
        });
        if let Some(tab) = clicked_tab {
            if tab != self.builds_ui.tab {
                self.builds_ui.tab = tab;
                if tab == BuildsTab::Browser
                    && !self.builds_ui.forge.loaded
                    && !self.builds_ui.forge.loading
                {
                    self.builds_spawn_forge_load(false);
                }
            }
        }
        ui.add_space(6.0);

        // Load the heap reading whenever the selected build changes.
        let selected_card = self
            .selected_build
            .as_deref()
            .and_then(|slug| builds.iter().find(|card| s(card, "slug") == slug));
        let want_heap = selected_card.map(|card| s(card, "slug").to_string());
        self.builds_ui.heap = self.heap.of(want_heap.as_deref(), ui.ctx()).clone();

        let actions = match self.builds_ui.tab {
            BuildsTab::MyBuilds => render_my_builds(
                ui,
                &p,
                &snapshot,
                &self.selected_build,
                &mut self.builds_ui,
                &build_status,
            ),
            BuildsTab::Browser => render_browser(ui, &p, &mut self.builds_ui.forge, builds),
        };

        self.snapshot = snapshot;

        // Apply actions collected during rendering.
        if let Some((slug, name, exe)) = actions.save_edit {
            match bridge::edit_build(&slug, &name, &exe) {
                Ok(data) => {
                    // Another program for the build of a repository is a build of its own.
                    let edited = data["edited"].as_str().map(str::to_owned);
                    install_snapshot(self, ui.ctx(), data);
                    if edited.is_some() {
                        self.selected_build = edited;
                    }
                    self.builds_ui.edit = None;
                    self.heap.forget();
                    self.set_notice("Build updated.", Tone::Green);
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
        if let Some(slug) = actions.select {
            self.selected_build = Some(slug);
        }
        if let Some(target) = actions.confirm_delete {
            self.builds_ui.confirm_delete = Some(target);
        }
        if actions.cancel_delete {
            self.builds_ui.confirm_delete = None;
        }
        if let Some(slug) = actions.open_folder {
            if let Err(err) = bridge::builds::builds_open_folder(&slug) {
                self.set_notice(err, Tone::Red);
            }
        }
        if let Some(slug) = actions.enqueue {
            match bridge::builds::builds_enqueue(&slug) {
                Ok((snap, msg)) => {
                    install_snapshot(self, ui.ctx(), snap);
                    if !msg.is_empty() {
                        self.set_notice(msg, Tone::Green);
                    }
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
        if let Some(slug) = actions.build {
            match bridge::builds::builds_start_build(&slug) {
                Ok((snap, msg)) => {
                    install_snapshot(self, ui.ctx(), snap);
                    self.selected_build = Some(slug);
                    let status = bridge::builds::builds_build_status();
                    self.builds_ui.build_seq =
                        status.get("seq").and_then(Value::as_u64).unwrap_or(0);
                    self.builds_ui.build_running = bool_at(&status, "running");
                    self.set_notice(msg, Tone::Info);
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
        if let Some(payload) = actions.heap_change {
            let slug = self.selected_build.clone().unwrap_or_default();
            match bridge::builds::builds_save_settings(&slug, payload) {
                Ok((snap, msg)) => {
                    install_snapshot(self, ui.ctx(), snap);
                    self.heap.forget();
                    self.set_notice(msg, Tone::Green);
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
        if let Some(slug) = actions.heap_apply {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(bridge::builds::builds_apply_heap(&slug));
            });
            self.builds_ui.heap_job = Some(rx);
            self.set_notice("Applying the NVIDIA shader heap profile...", Tone::Info);
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        if let Some(slug) = actions.check_update {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(bridge::builds::builds_check_update(&slug));
            });
            self.builds_ui.update_job = Some(rx);
            self.set_notice("Asking the build's repository for its versions...", Tone::Info);
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        if let Some(target) = actions.delete_now {
            let (tx, rx) = std::sync::mpsc::channel();
            let slug = target.slug.clone();
            std::thread::spawn(move || {
                let _ = tx.send(bridge::builds::builds_delete(&slug));
            });
            self.builds_ui.delete_job = Some(rx);
            self.builds_ui.confirm_delete = None;
            self.set_notice(format!("Removing {}...", target.name), Tone::Info);
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        if actions.import_file || actions.import_folder {
            let project = obj(&self.snapshot, "project");
            let linux = s(project, "platform") == "linux";
            let picked = if actions.import_folder {
                rfd::FileDialog::new()
                    .set_title("Import local build folder")
                    .pick_folder()
            } else {
                let mut dialog = rfd::FileDialog::new().set_title(if linux {
                    "Import local executable or run.sh"
                } else {
                    "Import local .exe"
                });
                if !linux {
                    dialog = dialog.add_filter("Executable", &["exe", "sh"]);
                }
                dialog.pick_file()
            };
            if let Some(path) = picked {
                let before = build_slugs(&self.snapshot);
                match bridge::builds::builds_import_local(&path.to_string_lossy()) {
                    Ok((snap, msg)) => {
                        let added = first_new_build(&snap, &before);
                        install_snapshot(self, ui.ctx(), snap);
                        if let Some(slug) = added {
                            self.selected_build = Some(slug);
                        }
                        if !msg.is_empty() {
                            self.set_notice(msg, Tone::Green);
                        }
                    }
                    Err(err) => self.set_notice(err, Tone::Red),
                }
            }
        }
        if let Some(text) = actions.submit_urls {
            let before = build_slugs(&self.snapshot);
            match bridge::builds::builds_add(&text, None) {
                Ok((snap, msg)) => {
                    let added = first_new_build(&snap, &before);
                    install_snapshot(self, ui.ctx(), snap);
                    if let Some(slug) = added {
                        self.selected_build = Some(slug);
                    }
                    self.builds_ui.add_open = false;
                    self.builds_ui.add_urls.clear();
                    if !msg.is_empty() {
                        self.set_notice(msg, Tone::Green);
                    }
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
        if let Some((url, tag)) = actions.forge_add {
            let before = build_slugs(&self.snapshot);
            match bridge::builds::builds_add(&url, tag.as_deref()) {
                Ok((snap, msg)) => {
                    let added = first_new_build(&snap, &before);
                    install_snapshot(self, ui.ctx(), snap);
                    if let Some(slug) = added {
                        self.selected_build = Some(slug);
                    }
                    if !msg.is_empty() {
                        self.set_notice(msg, Tone::Green);
                    }
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
        if let Some(force) = actions.forge_load {
            self.builds_spawn_forge_load(force);
        }
        if !actions.forge_details_wanted.is_empty() {
            spawn_forge_details(&mut self.builds_ui.forge, actions.forge_details_wanted);
        }

        if self.builds_ui.delete_job.is_some()
            || self.builds_ui.heap_job.is_some()
            || self.builds_ui.update_job.is_some()
            || self.builds_ui.forge.loading
            || self.builds_ui.forge.details_rx.is_some()
        {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
    }

    fn builds_poll_jobs(&mut self, ctx: &Context) {
        // Build worker.
        let status = bridge::builds::builds_build_status();
        let running = bool_at(&status, "running");
        let seq = status.get("seq").and_then(Value::as_u64).unwrap_or(0);
        if running {
            if !self.builds_ui.build_running {
                self.builds_ui.build_running = true;
                self.builds_ui.build_seq = seq;
            }
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if self.builds_ui.build_running || seq > self.builds_ui.build_seq {
            let ok = status.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let msg = s(&status, "last").to_string();
            if seq > self.builds_ui.build_seq || self.builds_ui.build_running {
                let snap = bridge::snapshot();
                install_snapshot(self, ctx, snap);
                if !msg.is_empty() {
                    self.set_notice(msg, if ok { Tone::Green } else { Tone::Red });
                }
                self.builds_ui.build_seq = seq;
            }
            self.builds_ui.build_running = false;
        }

        // Build removal job.
        let mut delete_outcome: Option<Result<(Value, String), String>> = None;
        let mut delete_disconnected = false;
        if let Some(rx) = self.builds_ui.delete_job.as_ref() {
            match rx.try_recv() {
                Ok(result) => delete_outcome = Some(result),
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(150)),
                Err(TryRecvError::Disconnected) => delete_disconnected = true,
            }
        }
        if delete_disconnected {
            self.builds_ui.delete_job = None;
            self.set_notice("Build removal stopped unexpectedly.", Tone::Red);
        }
        if let Some(result) = delete_outcome {
            self.builds_ui.delete_job = None;
            match result {
                Ok((snap, msg)) => {
                    install_snapshot(self, ctx, snap);
                    self.heap.forget();
                    if !msg.is_empty() {
                        self.set_notice(msg, Tone::Green);
                    }
                }
                Err(err) => {
                    self.heap.forget();
                    self.set_notice(err, Tone::Red);
                }
            }
        }

        // NVIDIA heap apply job.
        let mut heap_outcome: Option<Result<(Value, String), String>> = None;
        let mut heap_disconnected = false;
        if let Some(rx) = self.builds_ui.heap_job.as_ref() {
            match rx.try_recv() {
                Ok(result) => heap_outcome = Some(result),
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(150)),
                Err(TryRecvError::Disconnected) => heap_disconnected = true,
            }
        }
        if heap_disconnected {
            self.builds_ui.heap_job = None;
            self.heap.forget();
            self.set_notice(
                "Changing the NVIDIA heap profile stopped unexpectedly.",
                Tone::Red,
            );
        }
        if let Some(result) = heap_outcome {
            self.builds_ui.heap_job = None;
            self.heap.forget();
            match result {
                Ok((snap, msg)) => {
                    install_snapshot(self, ctx, snap);
                    if !msg.is_empty() {
                        self.set_notice(msg, Tone::Green);
                    }
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }

        // Check for a newer version.
        let answer = self.builds_ui.update_job.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("The check for a newer version stopped unexpectedly.".to_string())),
        });
        if let Some(answer) = answer {
            self.builds_ui.update_job = None;
            match answer {
                Ok((newer, message)) => self.set_notice(message, if newer { Tone::Amber } else { Tone::Green }),
                Err(message) => self.set_notice(message, Tone::Red),
            }
        }

        // Build Browser load.
        let mut load_outcome: Option<Result<Value, String>> = None;
        let mut load_disconnected = false;
        if let Some(rx) = self.builds_ui.forge.load_rx.as_ref() {
            match rx.try_recv() {
                Ok(result) => load_outcome = Some(result),
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(150)),
                Err(TryRecvError::Disconnected) => load_disconnected = true,
            }
        }
        if load_disconnected {
            self.builds_ui.forge.load_rx = None;
            self.builds_ui.forge.loading = false;
            self.builds_ui.forge.error =
                "The Build Browser request stopped unexpectedly.".to_string();
        }
        if let Some(result) = load_outcome {
            self.builds_ui.forge.load_rx = None;
            self.builds_ui.forge.loading = false;
            match result {
                Ok(answer) => {
                    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
                        self.builds_ui.forge.builds = arr(&answer, "builds").to_vec();
                        self.builds_ui.forge.scanned = answer
                            .get("scanned")
                            .and_then(Value::as_u64)
                            .unwrap_or(self.builds_ui.forge.builds.len() as u64)
                            as usize;
                        self.builds_ui.forge.loaded = true;
                        self.builds_ui.forge.error.clear();
                        self.builds_ui.forge.fetched_at = Some(Instant::now());
                        self.builds_ui.forge.page = 1;
                        self.builds_ui.forge.details.clear();
                        self.builds_ui.forge.details_pending.clear();
                        self.builds_ui.forge.details_rx = None;
                    } else {
                        self.builds_ui.forge.error = answer
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("Could not load the build browser.")
                            .to_string();
                    }
                }
                Err(err) => self.builds_ui.forge.error = err,
            }
        }

        // Build Browser details.
        let forge = &mut self.builds_ui.forge;
        let mut updates: Vec<(String, Result<Value, String>)> = Vec::new();
        let mut details_disconnected = false;
        if let Some(rx) = forge.details_rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(item) => updates.push(item),
                    Err(TryRecvError::Empty) => {
                        ctx.request_repaint_after(Duration::from_millis(150));
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        details_disconnected = true;
                        break;
                    }
                }
            }
        }
        for (full_name, result) in updates {
            forge.details_pending.remove(&full_name);
            match result {
                Ok(value) => {
                    forge.details.insert(full_name, value);
                }
                Err(_) => {
                    forge.details.insert(full_name, Value::Null);
                }
            }
        }
        if details_disconnected {
            forge.details_rx = None;
            forge.details_pending.clear();
        }
    }

    fn builds_spawn_forge_load(&mut self, force: bool) {
        let forge = &mut self.builds_ui.forge;
        if forge.loading {
            return;
        }
        forge.loading = true;
        forge.error.clear();
        if force {
            forge.details.clear();
            forge.details_pending.clear();
            forge.details_rx = None;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(bridge::builds::builds_browse_forge());
        });
        forge.load_rx = Some(rx);
    }
}

fn build_slugs(snapshot: &Value) -> HashSet<String> {
    arr(snapshot, "builds")
        .iter()
        .filter_map(|card| {
            let slug = s(card, "slug");
            (!slug.is_empty()).then(|| slug.to_string())
        })
        .collect()
}

fn first_new_build(after: &Value, before: &HashSet<String>) -> Option<String> {
    arr(after, "builds").iter().find_map(|card| {
        let slug = s(card, "slug");
        (!slug.is_empty() && !before.contains(slug)).then(|| slug.to_string())
    })
}

pub(super) fn install_snapshot(app: &mut MeridianApp, ctx: &Context, snapshot: Value) {
    app.snapshot = snapshot;
    app.heap.forget();
    let palette = Palette::from_snapshot(&app.snapshot);
    if palette != app.palette {
        crate::theme::apply_style(ctx, &palette);
        app.palette = palette;
    }
    app.sync_defaults();
}

fn build_name(card: &Value) -> &str {
    let name = s(card, "name");
    if name.is_empty() {
        s(card, "slug")
    } else {
        name
    }
}

fn heap_mb(card: &Value) -> Option<u32> {
    num(card, "nvidia_heap_mb")
        .map(|value| value.round() as u32)
        .filter(|value| *value == 1024 || *value == 2048)
}

fn heap_label(value: Option<u32>) -> &'static str {
    match value {
        Some(1024) => "1024 MB",
        Some(2048) => "2048 MB",
        _ => "Auto (2048 MB)",
    }
}

fn render_my_builds(
    ui: &mut Ui,
    p: &Palette,
    snapshot: &Value,
    selected_build: &Option<String>,
    state: &mut BuildsUi,
    build_status: &Value,
) -> BuildsActions {
    let mut actions = BuildsActions::default();
    let builds = arr(snapshot, "builds");
    let selected_card = selected_build
        .as_deref()
        .and_then(|slug| builds.iter().find(|card| s(card, "slug") == slug));

    // Build configuration card.
    widgets::card(ui, p, |ui| {
        ui.horizontal(|ui| {
            widgets::heading(ui, p, "Build Configuration", 14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(card) = selected_card {
                    let name = build_name(card);
                    let resp = ui.add(
                        Label::new(RichText::new(name).size(12.5).color(p.text))
                            .truncate()
                            .selectable(false),
                    );
                    let slug = s(card, "slug");
                    if !slug.is_empty() {
                        resp.on_hover_text(format!("{name} · {slug}"));
                    }
                } else {
                    widgets::muted(ui, p, "No build selected", 12.0);
                }
            });
        });
        ui.add_space(8.0);
        let Some(card) = selected_card else {
            widgets::inset(ui, p, |ui| {
                widgets::muted(
                    ui,
                    p,
                    "Select a build in the list to edit its configuration.",
                    12.0,
                );
            });
            return;
        };
        let slug = s(card, "slug");
        let path = s(card, "path");
        if let Some((id, name, exe)) = state.edit.as_mut().filter(|(id, _, _)| id == slug) {
            let mut cancel = false;
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.text_edit_singleline(name);
                if widgets::small_button(
                    ui,
                    p,
                    "Save changes",
                    ButtonKind::Primary,
                    !name.trim().is_empty(),
                )
                .clicked()
                {
                    actions.save_edit = Some((id.clone(), name.clone(), exe.clone()));
                }
                cancel = widgets::link_button(ui, p, "Cancel", true).clicked();
            });
            ui.horizontal(|ui| {
                ui.label("Executable");
                ui.add(
                    TextEdit::singleline(exe)
                        .font(egui::TextStyle::Monospace)
                        .desired_width((ui.available_width() - 120.).max(100.)),
                );
                if widgets::small_button(ui, p, "Browse…", ButtonKind::Secondary, true).clicked()
                {
                    let dialog = rfd::FileDialog::new().set_title("Choose build executable");
                    let dialog = if cfg!(windows) {
                        dialog.add_filter("Executable", &["exe"])
                    } else {
                        dialog
                    };
                    if let Some(file) = dialog.pick_file() {
                        *exe = file.to_string_lossy().into_owned();
                    }
                }
            });
            if cancel {
                state.edit = None;
            }
        } else {
            ui.horizontal(|ui| {
                if widgets::small_button(
                    ui,
                    p,
                    "Edit build",
                    ButtonKind::Secondary,
                    !bool_at(card, "blocked") && !state.build_running,
                )
                .clicked()
                {
                    state.edit = Some((
                        slug.into(),
                        build_name(card).into(),
                        if path == "not built yet" {
                            String::new()
                        } else {
                            path.into()
                        },
                    ));
                }
                let checking = state.update_job.is_some();
                if widgets::small_button(
                    ui,
                    p,
                    if checking { "Checking..." } else { "Check for newer version" },
                    ButtonKind::Secondary,
                    !checking && !bool_at(card, "blocked"),
                )
                .on_hover_text("Asks the build's repository for its versions. Nothing is downloaded or changed")
                .clicked()
                {
                    actions.check_update = Some(slug.into());
                }
                ui.add(
                    Label::new(RichText::new(path).monospace().size(11.5).color(p.muted))
                        .truncate(),
                )
                .on_hover_text(path);
            });
        }
        widgets::section_label(ui, p, "NVIDIA HEAP PROFILE");
        ui.add_space(4.0);

        let heap = &state.heap;
        let heap_state = s(heap, "state");
        ui.horizontal_wrapped(|ui| {
            if !heap_state.is_empty() {
                let active_mb = num(heap, "active_mb");
                let text = s(heap, "text");
                let profile = s(heap, "profile");
                let hover = if profile.is_empty() { text.to_string() } else { format!("{text}. Driver profile: {profile}.") };
                if let Some(mb) = active_mb {
                    let badge = widgets::status_badge(ui, p, &format!("Active: {:.0} MB", mb), if heap_state == "active" { Tone::Green } else { Tone::Amber }, true);
                    if !hover.trim().is_empty() { badge.on_hover_text(&hover); }
                }
                let wanted = num(heap, "wanted_mb").unwrap_or(2048.0).round() as i64;
                match heap_state {
                    "active" => {}
                    "needs_admin" | "pending" | "failed" => {
                        let (label, button_label) = match heap_state {
                            "needs_admin" => (format!("{wanted} MB: Needs Admin / UAC to apply"), "Set (UAC)"),
                            "pending" => (format!("{wanted} MB: set when a run starts"), "Set now"),
                            _ => (format!("{wanted} MB: not applied"), "Retry (UAC)"),
                        };
                        let badge = widgets::status_badge(ui, p, &label, Tone::Amber, true);
                        if !hover.trim().is_empty() { badge.on_hover_text(&hover); }
                        let busy = state.heap_job.is_some();
                        let label = if busy { "Setting..." } else { button_label };
                        if widgets::small_button(ui, p, label, ButtonKind::Secondary, !busy)
                            .on_hover_text(format!("Opens Windows UAC and writes the {wanted} MB shader heap profile for this build"))
                            .clicked()
                        {
                            actions.heap_apply = selected_build.clone();
                        }
                    }
                    _ => {
                        let badge = widgets::status_badge(ui, p, "Heap unknown", Tone::Amber, true);
                        if !hover.trim().is_empty() { badge.on_hover_text(&hover); }
                    }
                }
            }
        });
        if !heap_state.is_empty() {
            ui.add_space(4.0);
        }

        let current_heap = heap_mb(card);
        let mut heap_change: Option<Option<u32>> = None;
        egui::ComboBox::from_id_salt("builds_heap_profile")
            .selected_text(heap_label(current_heap))
            .width(190.0)
            .show_ui(ui, |ui| {
                for (label, value) in [
                    ("Auto (2048 MB)", None),
                    ("1024 MB", Some(1024u32)),
                    ("2048 MB", Some(2048u32)),
                ] {
                    let current = current_heap == value;
                    if ui
                        .selectable_label(current, label)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                        && !current
                    {
                        heap_change = Some(value);
                    }
                }
            })
            .response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(HEAP_HELP);
        if let Some(value) = heap_change {
            actions.heap_change = Some(value);
        }
        ui.add_space(4.0);
        ui.add(
            Label::new(RichText::new(HEAP_HELP).size(11.5).color(p.muted))
                .wrap()
                .selectable(false),
        );
    });
    ui.add_space(4.0);

    // Remove confirmation.
    if let Some(target) = state.confirm_delete.clone() {
        widgets::card(ui, p, |ui| {
            ui.horizontal(|ui| {
                widgets::heading(
                    ui,
                    p,
                    &format!("Remove \"{}\" from Macabre Bench Tool?", target.name),
                    14.0,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::status_badge(ui, p, "Cannot be undone", Tone::Red, false);
                });
            });
            ui.add_space(6.0);
            ui.add(
                Label::new(RichText::new("This deletes its source, build and shader caches in the app's build folder. It cannot be undone, and changes you made to the source there are lost.")
                    .size(12.0).color(p.muted))
                    .wrap()
                    .selectable(false),
            );
            ui.add_space(4.0);
            widgets::muted(
                ui,
                p,
                "Results stay. A program you added from another folder stays too.",
                12.0,
            );
            if !target.folder.is_empty() {
                ui.add_space(4.0);
                ui.add(
                    Label::new(
                        RichText::new(format!("Program: {}", target.folder))
                            .size(11.5)
                            .monospace()
                            .color(p.dim),
                    )
                    .wrap()
                    .selectable(false),
                );
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let busy = state.delete_job.is_some();
                if widgets::small_button(ui, p, "Remove from Macabre", ButtonKind::Danger, !busy)
                    .clicked()
                {
                    actions.delete_now = Some(target.clone());
                }
                if widgets::small_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                    actions.cancel_delete = true;
                }
                if busy {
                    widgets::muted(ui, p, "Removing build and its files...", 12.0);
                }
            });
        });
        ui.add_space(4.0);
    }

    // Builds list card.
    let delete_busy = state.delete_job.is_some();
    widgets::card(ui, p, |ui| {
        ui.horizontal(|ui| {
            widgets::heading(ui, p, "Builds", 14.0);
            widgets::pill(ui, p, &builds.len().to_string(), Tone::Neutral);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::small_button(ui, p, "Import Local", ButtonKind::Secondary, true)
                    .on_hover_text("Browse for a local executable (or run.sh) to add as a build")
                    .clicked()
                {
                    actions.import_file = true;
                }
                if widgets::small_button(ui, p, "+ Add Build", ButtonKind::Primary, true).clicked()
                {
                    state.add_open = !state.add_open;
                }
            });
        });

        // Build worker status and log.
        if bool_at(build_status, "running") {
            ui.add_space(8.0);
            widgets::inset(ui, p, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(15.0));
                    widgets::section_label(ui, p, "BUILDING");
                    let name = s(build_status, "name");
                    ui.add(
                        Label::new(RichText::new(name).size(12.5).color(p.text))
                            .truncate()
                            .selectable(false),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let log = s(build_status, "log");
                        if !log.trim().is_empty() {
                            let label = if state.show_build_log {
                                "Hide log"
                            } else {
                                "Show log"
                            };
                            if widgets::link_button(ui, p, label, true).clicked() {
                                state.show_build_log = !state.show_build_log;
                            }
                        }
                    });
                });
                let line = s(build_status, "line");
                if !line.is_empty() {
                    ui.add(
                        Label::new(RichText::new(line).size(11.5).monospace().color(p.muted))
                            .wrap()
                            .selectable(false),
                    );
                }
                if state.show_build_log {
                    ui.add_space(3.0);
                    let log = s(build_status, "log");
                    Frame::new()
                        .fill(p.field)
                        .corner_radius(egui::CornerRadius::same(5))
                        .inner_margin(Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            let width = ui.available_width();
                            ui.set_min_width(width);
                            ScrollArea::vertical()
                                .id_salt("builds_build_log")
                                .max_height(130.0)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(log).size(11.0).monospace().color(p.text),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                        });
                }
            });
        }

        // Add build panel.
        if state.add_open {
            ui.add_space(8.0);
            widgets::inset(ui, p, |ui| {
                widgets::section_label(ui, p, "BUILD URLS");
                ui.add_space(3.0);
                ui.add(
                    TextEdit::multiline(&mut state.add_urls)
                        .hint_text(
                            widgets::hint(p, "https://github.com/owner/repo\nhttps://github.com/owner/repo@v1.2.0"),
                        )
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.add(
                    Label::new(RichText::new("Paste one or more GitHub / release URLs (newline or comma separated, optional @tag).")
                        .size(11.5).color(p.muted))
                        .wrap()
                        .selectable(false),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if widgets::small_button(ui, p, "Add URLs & Queue", ButtonKind::Primary, true)
                        .clicked()
                    {
                        actions.submit_urls = Some(state.add_urls.clone());
                    }
                    if widgets::small_button(
                        ui,
                        p,
                        "Import Local .exe",
                        ButtonKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        actions.import_file = true;
                    }
                    if widgets::small_button(
                        ui,
                        p,
                        "Import Local Folder",
                        ButtonKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        actions.import_folder = true;
                    }
                    if widgets::small_button(ui, p, "Cancel", ButtonKind::Ghost, true).clicked() {
                        state.add_open = false;
                        state.add_urls.clear();
                    }
                });
            });
        }

        if builds.is_empty() {
            ui.add_space(8.0);
            widgets::empty_state(
                ui,
                p,
                "No builds yet",
                "Use + Add Build and paste a repo URL, or import a local executable.",
            );
            return;
        }

        ui.add_space(8.0);
        let gap = ui.spacing().item_spacing.x;
        let total = ui.available_width();
        let actions_w = 288.0;
        let status_w = 100.0;
        let ref_w = (total * 0.13).clamp(104.0, 170.0);
        let name_w = ((total - 20.0) * 0.20).clamp(132.0, 190.0);
        let source_w = (total - 20.0 - name_w - ref_w - status_w - actions_w - 4.0 * gap).max(70.0);

        Frame::new()
            .inner_margin(Margin::symmetric(10, 0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (width, label) in [
                        (name_w, "BUILD"),
                        (source_w, "SOURCE / PATH"),
                        (ref_w, "TAG / COMMIT"),
                        (status_w, "STATUS"),
                    ] {
                        widgets::cell(ui, width, 20.0, |ui| widgets::section_label(ui, p, label));
                    }
                    widgets::cell(ui, actions_w, 20.0, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            widgets::section_label(ui, p, "ACTIONS")
                        });
                    });
                });
            });

        let list: Vec<Value> = builds.to_vec();
        for (index, card) in list.iter().enumerate() {
            let slug = s(card, "slug").to_string();
            let name = build_name(card).to_string();
            let blocked = bool_at(card, "blocked");
            let has_exe = build_has_exe(card);
            let raw_status = s(card, "status");
            let queued = bool_at(card, "queued");
            let local = bool_at(card, "local") || raw_status == "LOCAL";
            let revision = {
                let value = s(card, "revision");
                if value.is_empty() {
                    "latest"
                } else {
                    value
                }
            };
            let source = s(card, "source").to_string();
            let path = {
                let value = clean_path(s(card, "path"));
                if value == "not built yet" || value == "not installed" {
                    String::new()
                } else {
                    value
                }
            };
            let folder = clean_path(s(card, "folder"));
            let has_folder = !folder.is_empty();
            let (status_label, status_tone) = if blocked {
                ("Blocked · unsafe".to_string(), Tone::Red)
            } else if !has_exe {
                if queued {
                    ("Queued".to_string(), Tone::Amber)
                } else {
                    ("Not Built".to_string(), Tone::Neutral)
                }
            } else if local {
                ("Local".to_string(), Tone::Green)
            } else {
                ("Installed".to_string(), Tone::Green)
            };
            let is_selected = selected_build.as_deref() == Some(slug.as_str());
            let mut action_clicked = false;
            let (response, ()) = widgets::table_row(
                ui,
                p,
                ("build_row", &slug),
                46.0,
                is_selected,
                |ui| {
                    widgets::cell(ui, name_w, 46.0, |ui| {
                        widgets::stack(ui, (name_w - 8.0).max(80.0), |ui| {
                            ui.add(
                                Label::new(RichText::new(&name).size(13.0).color(p.text))
                                    .truncate()
                                    .selectable(false),
                            );
                            let sub = if local {
                                format!("{slug} · Local")
                            } else {
                                slug.clone()
                            };
                            ui.add(
                                Label::new(RichText::new(sub).size(11.5).monospace().color(p.dim))
                                    .truncate()
                                    .selectable(false),
                            );
                        });
                    });
                    widgets::cell(ui, source_w, 46.0, |ui| {
                        widgets::stack(ui, (source_w - 8.0).max(60.0), |ui| {
                            let main = if !source.is_empty() {
                                source.as_str()
                            } else if !path.is_empty() {
                                path.as_str()
                            } else {
                                "-"
                            };
                            let resp = ui.add(
                                Label::new(RichText::new(main).size(11.5).monospace().color(
                                    if source.is_empty() && path.is_empty() {
                                        p.dim
                                    } else {
                                        p.muted
                                    },
                                ))
                                .truncate()
                                .selectable(false),
                            );
                            if main.len() > 18 {
                                resp.on_hover_text(main);
                            }
                            if !source.is_empty() && !path.is_empty() {
                                ui.add(
                                    Label::new(
                                        RichText::new(&path).size(11.0).monospace().color(p.dim),
                                    )
                                    .truncate()
                                    .selectable(false),
                                )
                                .on_hover_text(&path);
                            }
                        });
                    });
                    widgets::cell(ui, ref_w, 46.0, |ui| {
                        ui.add(Label::new(RichText::new(revision).size(11.5).monospace().color(p.muted))
                            .truncate().selectable(false)).on_hover_text(revision);
                    });
                    widgets::cell(ui, status_w, 46.0, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let resp =
                                widgets::status_badge(ui, p, &status_label, status_tone, true);
                            if blocked {
                                let reason = if s(card, "unsafeReason").is_empty() {
                                    "This build is blocked as unsafe."
                                } else {
                                    s(card, "unsafeReason")
                                };
                                resp.on_hover_text(format!("Why blocked: {reason}"));
                            }
                        });
                    });
                    widgets::cell(ui, actions_w, 46.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let remove_btn = widgets::small_button(ui, p, "Remove", ButtonKind::Danger, !delete_busy);
                        let remove_btn = if delete_busy {
                            remove_btn.on_disabled_hover_text("Wait for the current removal to finish.")
                        } else {
                            remove_btn.on_hover_text("Removes the build and deletes its files in the build folder. Results stay.")
                        };
                        if remove_btn.clicked() {
                            actions.confirm_delete = Some(DeleteTarget {
                                slug: slug.clone(),
                                name: name.clone(),
                                folder: if has_folder { folder.clone() } else { String::new() },
                            });
                            action_clicked = true;
                        }
                        let folder_btn = widgets::mini_toggle(ui, p, "Folder", false, has_folder);
                        let folder_btn = if has_folder {
                            if folder.is_empty() { folder_btn } else { folder_btn.on_hover_text(format!("Open Folder: {folder}")) }
                        } else {
                            folder_btn.on_disabled_hover_text("Build folder not created yet")
                        };
                        if folder_btn.clicked() {
                            actions.open_folder = Some(slug.clone());
                            action_clicked = true;
                        }
                        if !queued && has_exe && !blocked {
                            if widgets::mini_toggle(ui, p, "Queue", false, true)
                                .on_hover_text("Add this build to the run queue for the active kit")
                                .clicked()
                            {
                                actions.enqueue = Some(slug.clone());
                                action_clicked = true;
                            }
                        }
                        let repair = bool_at(card, "needsLauncherRepair");
                        let can_attempt_build = !(has_exe && source.trim().is_empty());
                        if can_attempt_build {
                            let label = if repair { "Repair" } else { "Build" };
                            let build_btn = widgets::mini_toggle(ui, p, label, true, !blocked);
                            let build_btn = if !blocked {
                                if repair {
                                    build_btn.on_hover_text(format!("Rebuild {name} with the native mod hook so this kit can run its linked game copy"))
                                } else if has_exe {
                                    build_btn.on_hover_text("Rebuild this build with the active kit")
                                } else {
                                    build_btn.on_hover_text("Build this build with the active kit")
                                }
                            } else {
                                let reason = if s(card, "unsafeReason").is_empty() { "This build is blocked as unsafe." } else { s(card, "unsafeReason") };
                                build_btn.on_disabled_hover_text(reason)
                            };
                            if build_btn.clicked() {
                                actions.build = Some(slug.clone());
                                action_clicked = true;
                            }
                        }
                    });
                    });
                },
            );
            if response.clicked() && !action_clicked {
                actions.select = Some(slug);
            }
            if index + 1 < list.len() {
                ui.add_space(2.0);
            }
        }
    });

    actions
}

/// `+ Add` pins the displayed release tag; the separate + Latest action leaves the revision unpinned.
fn forge_add_request(clone_url: &str, version: &str, latest: bool) -> (String, Option<String>) {
    let url = clone_url.trim().to_string();
    let tag = version.trim();
    let tag = if latest || tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    };
    (url, tag)
}

/// Whether a row is in Meridian and whether it is installed, from the builds that are there now. The row only knows
/// the builds of its scan (`meridianSlugs`), and some can be removed or added before the next Refresh.
fn forge_row_state(row: &Value, builds: &[Value]) -> (bool, bool) {
    let address = |url: &str| {
        let url = url.trim().trim_end_matches('/');
        url.trim_end_matches(".git").to_ascii_lowercase()
    };
    let clone_url = address(s(row, "cloneUrl"));
    let mut in_meridian = false;
    let mut installed = false;
    for card in builds {
        let slug = s(card, "slug");
        let scanned = arr(row, "meridianSlugs")
            .iter()
            .any(|known| known.as_str() == Some(slug));
        if scanned || (!clone_url.is_empty() && address(s(card, "source")) == clone_url) {
            in_meridian = true;
            installed |= bool_at(card, "installed");
        }
    }
    (in_meridian, installed)
}

fn forge_chip(ui: &mut Ui, p: &Palette, label: &str, active: bool) -> bool {
    widgets::small_button(
        ui,
        p,
        label,
        if active {
            ButtonKind::Primary
        } else {
            ButtonKind::Secondary
        },
        true,
    )
    .clicked()
}

fn forge_gpus_for(build: &Value, detail: Option<&Value>) -> Vec<String> {
    let mut gpus: Vec<String> = Vec::new();
    for source in [
        build.get("gpus"),
        detail.and_then(|value| value.get("gpus")),
    ] {
        if let Some(items) = source.and_then(Value::as_array) {
            for gpu in items.iter().filter_map(Value::as_str) {
                if !gpus.iter().any(|existing| existing == gpu) {
                    gpus.push(gpu.to_string());
                }
            }
        }
    }
    let order = ["NVIDIA", "AMD", "Intel"];
    gpus.sort_by_key(|gpu| order.iter().position(|known| known == gpu).unwrap_or(99));
    gpus
}

fn forge_os_for(build: &Value, detail: Option<&Value>) -> String {
    let base = s(build, "os");
    let base = if base.is_empty() { "Windows" } else { base };
    let extra = detail.map(|value| s(value, "os")).unwrap_or("");
    if base.contains("Linux") || extra.contains("Linux") {
        "Windows · Linux".to_string()
    } else {
        base.to_string()
    }
}

fn forge_matches(forge: &ForgeUi, build: &Value) -> bool {
    let full_name = s(build, "fullName");
    let detail = forge
        .details
        .get(full_name)
        .filter(|value| !value.is_null());
    let query = forge.search.trim().to_lowercase();
    if !query.is_empty() {
        let gpus = forge_gpus_for(build, detail).join(" ");
        let haystack = format!(
            "{} {} {} {} {} {}",
            s(build, "name"),
            full_name,
            s(build, "owner"),
            s(build, "description"),
            s(build, "family"),
            gpus
        )
        .to_lowercase();
        if !haystack.contains(&query) {
            return false;
        }
    }
    if !forge.os.is_empty() && !forge_os_for(build, detail).contains(&forge.os) {
        return false;
    }
    if !forge.gpu.is_empty()
        && !forge_gpus_for(build, detail)
            .iter()
            .any(|gpu| gpu == &forge.gpu)
    {
        return false;
    }
    true
}

fn forge_page_items(page: usize, pages: usize) -> Vec<Option<usize>> {
    if pages <= 7 {
        return (1..=pages).map(Some).collect();
    }
    let mut items = vec![Some(1)];
    if page > 4 {
        items.push(None);
    }
    for number in page.saturating_sub(1).max(2)..=(page + 1).min(pages - 1) {
        items.push(Some(number));
    }
    if page + 3 < pages {
        items.push(None);
    }
    items.push(Some(pages));
    items
}

fn forge_time_ago(fetched: Option<Instant>) -> String {
    let Some(stamp) = fetched else {
        return String::new();
    };
    let seconds = stamp.elapsed().as_secs();
    if seconds < 60 {
        "just now".to_string()
    } else if seconds < 3600 {
        format!("{} min ago", (seconds / 60).max(1))
    } else {
        format!("{} h ago", seconds / 3600)
    }
}

fn spawn_forge_details(forge: &mut ForgeUi, names: Vec<String>) {
    if forge.details_rx.is_some() || names.is_empty() {
        return;
    }
    let mut wanted: Vec<String> = Vec::new();
    for name in names {
        if name.is_empty()
            || forge.details.contains_key(&name)
            || forge.details_pending.contains(&name)
            || wanted.contains(&name)
        {
            continue;
        }
        wanted.push(name);
    }
    if wanted.is_empty() {
        return;
    }
    for name in &wanted {
        forge.details_pending.insert(name.clone());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for name in wanted {
            let result = bridge::builds::builds_forge_details(&name);
            if tx.send((name, result)).is_err() {
                break;
            }
        }
    });
    forge.details_rx = Some(rx);
}

fn render_browser(
    ui: &mut Ui,
    p: &Palette,
    forge: &mut ForgeUi,
    builds: &[Value],
) -> BuildsActions {
    let mut actions = BuildsActions::default();

    if !forge.loaded {
        widgets::card(ui, p, |ui| {
            if forge.loading {
                widgets::inset(ui, p, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(15.0));
                        widgets::muted(ui, p, "Scanning git.gtahub.st/explore/repos...", 12.5);
                    });
                });
            } else if !forge.error.trim().is_empty() {
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 82.0).max(160.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, 24.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(
                                Label::new(RichText::new(&forge.error).size(12.5).color(p.amber))
                                    .wrap()
                                    .selectable(false),
                            );
                        },
                    );
                    if widgets::small_button(ui, p, "Retry", ButtonKind::Primary, true).clicked() {
                        actions.forge_load = Some(true);
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        widgets::heading(ui, p, "Build Browser", 14.0);
                        ui.add(Label::new(RichText::new("Load public build repositories from git.gtahub.st/explore/repos. Nothing is fetched until you open the browser.")
                            .size(12.0).color(p.muted)).wrap().selectable(false));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::small_button(ui, p, "Open Build Browser", ButtonKind::Primary, !forge.loading).clicked() {
                            actions.forge_load = Some(false);
                        }
                    });
                });
            }
        });
        return actions;
    }

    let total_filtered = forge
        .builds
        .iter()
        .filter(|build| forge_matches(forge, build))
        .count();
    let pages = ((total_filtered + FORGE_PAGE_SIZE - 1) / FORGE_PAGE_SIZE).max(1);
    let page = forge.page.clamp(1, pages);
    forge.page = page;

    widgets::card(ui, p, |ui| {
        // Toolbar.
        ui.horizontal_wrapped(|ui| {
            let search_resp = ui.add(
                TextEdit::singleline(&mut forge.search)
                    .hint_text(widgets::hint(p, "Search builds, owners, families..."))
                    .desired_width(210.0),
            );
            if search_resp.changed() {
                forge.page = 1;
            }
            ui.add_space(4.0);
            widgets::section_label(ui, p, "OS");
            for (label, value) in [("All", ""), ("Windows", "Windows"), ("Linux", "Linux")] {
                if forge_chip(ui, p, label, forge.os == value) {
                    forge.os = value.to_string();
                    forge.page = 1;
                }
            }
            ui.add_space(4.0);
            widgets::section_label(ui, p, "GPU");
            for (label, value) in [
                ("All", ""),
                ("NVIDIA", "NVIDIA"),
                ("AMD", "AMD"),
                ("Intel", "Intel"),
            ] {
                if forge_chip(ui, p, label, forge.gpu == value) {
                    forge.gpu = value.to_string();
                    forge.page = 1;
                }
            }
            let refresh_label = if forge.loading {
                "Refreshing..."
            } else {
                "Refresh"
            };
            if widgets::small_button(ui, p, refresh_label, ButtonKind::Secondary, !forge.loading)
                .clicked()
            {
                actions.forge_load = Some(true);
            }
        });
        ui.add_space(4.0);
        let cached = forge_time_ago(forge.fetched_at);
        let mut meta = format!(
            "{total_filtered} build{} matched · {} repos scanned",
            if total_filtered == 1 { "" } else { "s" },
            forge.scanned
        );
        if !cached.is_empty() {
            meta.push_str(&format!(" · cached {cached}"));
        }
        if !forge.error.trim().is_empty() {
            meta.push_str(&format!(" · {}", forge.error));
        }
        if forge.loading {
            meta.push_str(" · refreshing...");
        }
        widgets::muted(ui, p, &meta, 11.5);
        ui.add_space(6.0);

        let items: Vec<Value> = forge
            .builds
            .iter()
            .filter(|build| forge_matches(forge, build))
            .skip((page - 1) * FORGE_PAGE_SIZE)
            .take(FORGE_PAGE_SIZE)
            .cloned()
            .collect();

        let gap = ui.spacing().item_spacing.x;
        let total = ui.available_width();
        let action_w = (widgets::small_button_width(ui, "+ Add")
            + gap
            + widgets::small_button_width(ui, "+ Latest")
            + 2.0)
            .max(78.0);
        let version_w = 76.0;
        let installed_w = 96.0;
        let os_w = 92.0;
        let family_w = 76.0;
        let gpu_w = 92.0;
        let name_w = (total
            - 20.0
            - action_w
            - version_w
            - installed_w
            - os_w
            - family_w
            - gpu_w
            - 6.0 * gap)
            .max(120.0);

        Frame::new()
            .inner_margin(Margin::symmetric(10, 0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (width, label) in [
                        (name_w, "BUILD"),
                        (version_w, "VERSION"),
                        (installed_w, "INSTALLED"),
                        (os_w, "OS"),
                        (family_w, "FAMILY"),
                        (gpu_w, "GPU"),
                    ] {
                        widgets::cell(ui, width, 20.0, |ui| widgets::section_label(ui, p, label));
                    }
                    widgets::cell(ui, action_w, 20.0, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            widgets::section_label(ui, p, "ACTION")
                        });
                    });
                });
            });

        if items.is_empty() {
            ui.add_space(6.0);
            widgets::inset(ui, p, |ui| {
                ui.vertical_centered(|ui| {
                    widgets::muted(ui, p, "No builds match these filters.", 12.5);
                });
            });
        }

        for (index, build) in items.iter().enumerate() {
            let full_name = s(build, "fullName").to_string();
            let name = s(build, "name").to_string();
            let description = s(build, "description").to_string();
            let detail = forge
                .details
                .get(&full_name)
                .filter(|value| !value.is_null());
            let detail_known = forge.details.contains_key(&full_name);
            let version_text = if detail_known {
                match detail {
                    Some(value) => {
                        let version = s(value, "version");
                        if version.is_empty() {
                            "—".to_string()
                        } else {
                            version.to_string()
                        }
                    }
                    None => "—".to_string(),
                }
            } else {
                "…".to_string()
            };
            let (in_meridian, installed) = forge_row_state(build, builds);
            let os_text = forge_os_for(build, detail);
            let family = s(build, "family").to_string();
            let gpus = forge_gpus_for(build, detail);
            let gpu_text = if gpus.is_empty() {
                "—".to_string()
            } else {
                gpus.join(", ")
            };
            let version = detail.map(|value| s(value, "version").trim()).unwrap_or("");
            if !detail_known && !forge.details_pending.contains(&full_name) {
                actions.forge_details_wanted.push(full_name.clone());
            }

            widgets::inset(ui, p, |ui| {
                ui.horizontal(|ui| {
                    widgets::cell(ui, name_w, 42.0, |ui| {
                        widgets::stack(ui, (name_w - 8.0).max(80.0), |ui| {
                            let name_resp = ui.add(
                                Label::new(RichText::new(&name).size(13.0).color(p.text))
                                    .truncate()
                                    .selectable(false),
                            );
                            if !description.is_empty() {
                                name_resp.on_hover_text(&description);
                            }
                            let below = if description.is_empty() {
                                full_name.clone()
                            } else {
                                format!("{full_name} · {description}")
                            };
                            ui.add(
                                Label::new(
                                    RichText::new(&full_name)
                                        .size(11.0)
                                        .monospace()
                                        .color(p.dim),
                                )
                                .truncate()
                                .selectable(false),
                            )
                            .on_hover_text(&below);
                        });
                    });
                    widgets::cell(ui, version_w, 42.0, |ui| {
                        let color = if detail_known { p.text } else { p.dim };
                        ui.add(
                            Label::new(
                                RichText::new(&version_text)
                                    .size(11.5)
                                    .monospace()
                                    .color(color),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    });
                    widgets::cell(ui, installed_w, 42.0, |ui| {
                        if installed {
                            widgets::status_badge(ui, p, "Installed", Tone::Green, true);
                        } else {
                            widgets::status_badge(ui, p, "Not installed", Tone::Neutral, true);
                        }
                    });
                    widgets::cell(ui, os_w, 42.0, |ui| {
                        ui.add(
                            Label::new(RichText::new(&os_text).size(12.0).color(p.muted))
                                .truncate()
                                .selectable(false),
                        );
                    });
                    widgets::cell(ui, family_w, 42.0, |ui| {
                        Frame::new()
                            .fill(p.field)
                            .corner_radius(egui::CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(6, 3))
                            .show(ui, |ui| {
                                ui.add(
                                    Label::new(RichText::new(&family).size(11.0).color(p.muted))
                                        .truncate()
                                        .selectable(false),
                                );
                            });
                    });
                    widgets::cell(ui, gpu_w, 42.0, |ui| {
                        let resp = ui.add(
                            Label::new(
                                RichText::new(&gpu_text)
                                    .size(11.5)
                                    .color(if gpus.is_empty() { p.dim } else { p.muted }),
                            )
                            .truncate()
                            .selectable(false),
                        );
                        if !gpus.is_empty() {
                            resp.on_hover_text(gpus.join(", "));
                        }
                    });
                    widgets::cell(ui, action_w, 42.0, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if in_meridian {
                                let tone = if installed {
                                    Tone::Green
                                } else {
                                    Tone::Neutral
                                };
                                widgets::status_badge(ui, p, "In Macabre", tone, false);
                            } else {
                                let clone_url = s(build, "cloneUrl");
                                let pending = !detail_known;
                                let version_present = !version.is_empty();
                                let can_add = !clone_url.is_empty();
                                let add = |ui: &mut Ui, label: &str, kind: ButtonKind, enabled: bool, tip: String| -> bool {
                                    let button = widgets::small_button(ui, p, label, kind, enabled);
                                    let button = if enabled {
                                        button.on_hover_text(tip)
                                    } else {
                                        button.on_disabled_hover_text(tip)
                                    };
                                    button.clicked()
                                };
                                // Right-to-left layout: add Latest first so + Add sits on the right,
                                // matching the desktop window order (+ Add, + Latest).
                                if version_present {
                                    if add(ui, "+ Latest", ButtonKind::Secondary, can_add, "Add without pinning a version".to_string()) {
                                        actions.forge_add = Some(forge_add_request(clone_url, version, true));
                                    }
                                    if add(ui, "+ Add", ButtonKind::Primary, can_add, format!("Add release tag {version}")) {
                                        actions.forge_add = Some(forge_add_request(clone_url, version, false));
                                    }
                                } else if pending {
                                    if add(ui, "+ Latest", ButtonKind::Secondary, can_add, "Add without pinning a version".to_string()) {
                                        actions.forge_add = Some(forge_add_request(clone_url, version, true));
                                    }
                                    let _ = add(ui, "+ Add", ButtonKind::Primary, false, "Waiting for the release or tag".to_string());
                                } else if add(ui, "+ Latest", ButtonKind::Primary, can_add, "Add without pinning a version".to_string()) {
                                    actions.forge_add = Some(forge_add_request(clone_url, version, true));
                                }
                            }
                        });
                    });
                });
            });
            if index + 1 < items.len() {
                ui.add_space(4.0);
            }
        }

        // Footer / pager.
        ui.add_space(6.0);
        let first = if total_filtered == 0 {
            0
        } else {
            (page - 1) * FORGE_PAGE_SIZE + 1
        };
        let last = (page * FORGE_PAGE_SIZE).min(total_filtered);
        let mut go_page: Option<usize> = None;
        ui.horizontal(|ui| {
            widgets::muted(
                ui,
                p,
                &format!("Showing {first}–{last} of {total_filtered} builds"),
                11.5,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::small_button(ui, p, "Next", ButtonKind::Secondary, page < pages)
                    .clicked()
                {
                    go_page = Some(page + 1);
                }
                for item in forge_page_items(page, pages).into_iter().rev() {
                    match item {
                        Some(number) => {
                            let active = number == page;
                            if widgets::small_button(
                                ui,
                                p,
                                &number.to_string(),
                                if active {
                                    ButtonKind::Primary
                                } else {
                                    ButtonKind::Ghost
                                },
                                true,
                            )
                            .clicked()
                            {
                                go_page = Some(number);
                            }
                        }
                        None => widgets::muted(ui, p, "…", 11.5),
                    }
                }
                if widgets::small_button(ui, p, "Prev", ButtonKind::Secondary, page > 1).clicked() {
                    go_page = Some(page.saturating_sub(1));
                }
            });
        });
        if let Some(target) = go_page {
            if target >= 1 && target <= pages && target != forge.page {
                forge.page = target;
            }
        }
    });

    ui.add_space(6.0);
    ui.add(
        Label::new(RichText::new("Repositories come from git.gtahub.st/explore/repos. Family, OS and GPU tags are inferred from the repo name, description and README; the version is the latest release or tag. + Add pins that tag; + Latest queues an unpinned build. Refresh re-scans the forge.")
            .size(11.5).color(p.muted))
            .wrap()
            .selectable(false),
    );

    actions
}

#[cfg(test)]
mod tests {
    use super::{forge_add_request, forge_row_state};
    use serde_json::json;

    #[test]
    fn a_forge_row_follows_the_builds_that_are_there_now() {
        // The scan found a build by the description of its repository, so its source is another address.
        let row = json!({"cloneUrl": "https://git.gtahub.st/owner/repo.git", "inMeridian": true,
            "installed": true, "meridianSlugs": ["repo-aaaaaa"]});
        let scanned = json!({"slug": "repo-aaaaaa", "source": "https://github.com/x/repo", "installed": true});
        let other = json!({"slug": "repo-nvidia-cccccc", "installed": true,
            "source": "https://git.gtahub.st/owner/repo-nvidia.git"});
        assert_eq!(forge_row_state(&row, &[other.clone(), scanned]), (true, true));
        // Removed: the row can be added again.
        assert_eq!(forge_row_state(&row, &[other.clone()]), (false, false));
        assert_eq!(forge_row_state(&row, &[]), (false, false));
        // Added from the row, not built yet.
        let added = json!({"slug": "repo-bbbbbb", "source": "https://git.gtahub.st/Owner/repo/", "installed": false});
        assert_eq!(forge_row_state(&row, &[other, added]), (true, false));
    }

    #[test]
    fn forge_add_pins_the_displayed_version_unless_latest_is_chosen() {
        let url = "https://git.gtahub.st/owner/repo.git";
        assert_eq!(
            forge_add_request(url, "v1.2.3", false),
            (url.to_string(), Some("v1.2.3".to_string()))
        );
        assert_eq!(
            forge_add_request(url, " v1.2.3 ", false),
            (url.to_string(), Some("v1.2.3".to_string()))
        );
        assert_eq!(forge_add_request(url, "v1.2.3", true), (url.to_string(), None));
        assert_eq!(forge_add_request(url, "", false), (url.to_string(), None));
        assert_eq!(forge_add_request(url, "  ", false), (url.to_string(), None));
    }
}

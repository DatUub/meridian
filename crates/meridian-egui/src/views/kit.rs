//! Kit view: the single home for the active kit, kit management and workspace paths.
use crate::app::{MeridianApp, View};
use crate::data::{active_kit, bool_at, clean_path, kit_description, obj, s};
use crate::theme::{Palette, Tone};
use crate::widgets::{self, ButtonKind};
use eframe::egui::{self, Align, Label, Layout, RichText, TextEdit, Ui, Vec2};
use meridian_lib::egui_bridge as bridge;

#[derive(Default)]
pub(crate) struct CacheUi {
    pending: Option<std::sync::mpsc::Receiver<Result<serde_json::Value, String>>>,
    preview: Option<serde_json::Value>,
    message: String,
}

impl CacheUi {
    fn start(&mut self, old_only: bool, preview: bool, ctx: egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.preview = None;
        self.pending = Some(rx);
        self.message = if preview { "Scanning shader caches…" } else { "Cleaning shader caches…" }.into();
        std::thread::spawn(move || {
            let _ = tx.send(bridge::shader_cache_report(old_only, preview));
            ctx.request_repaint();
        });
    }

    fn show(&mut self, ui: &mut Ui, p: &Palette, running: bool) {
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err("Cache worker stopped.".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.pending = None;
                self.message = match result {
                    Ok(data) if data["report"]["dry_run"] == true => {
                        let report = &data["report"];
                        let scope = if report["scope"] == "inactive" { "Old builds" } else { "All builds" };
                        if report["files"].as_u64().unwrap_or_default() > 0 { self.preview = Some(report.clone()); }
                        format!("{scope} · {} files · {:.2} GB",report["files"], report["gb"].as_f64().unwrap_or_default())
                    }
                    Ok(data) => s(&data,"message").to_string(),
                    Err(message) => message,
                };
            }
        }
        widgets::heading(ui, p, "Shader caches", 13.0);
        ui.add(Label::new(RichText::new("Old builds are missing from Macabre Bench Tool or unchanged for 30 days. Review the size before deleting caches. Games, saves, builds and results stay on disk.").color(p.muted).size(12.0)).wrap());
        if !self.message.is_empty() { ui.label(&self.message); }
        ui.horizontal_wrapped(|ui| {
            let enabled = !running && self.pending.is_none();
            if let Some(report) = &self.preview {
                let old_only = report["scope"] == "inactive";
                if widgets::small_button(ui,p,"Confirm cleanup",ButtonKind::Danger,enabled).clicked() {
                    self.start(old_only,false,ui.ctx().clone());
                } else if widgets::link_button(ui,p,"Cancel",true).clicked() {
                    self.preview = None;
                    self.message.clear();
                }
            } else {
                for (title,old_only) in [("Clean old builds",true),("Clean all",false)] {
                    if widgets::small_button(ui,p,title,ButtonKind::Secondary,enabled).clicked() {
                        self.start(old_only,true,ui.ctx().clone());
                    }
                }
            }
        });
    }
}

/// "Allow without admin". The prompt of Windows can stay open for any time, so a worker waits for it.
#[derive(Default)]
pub(crate) struct AllowUi {
    pending: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    confirm: bool,
    /// What it did, until Meridian is closed: the new right counts only from the next sign-in.
    answer: Option<(String, Tone)>,
}

impl AllowUi {
    fn show(&mut self, ui: &mut Ui, p: &Palette) {
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err("The request to Windows stopped.".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.pending = None;
                self.answer = Some(match result {
                    Ok(message) => (message, Tone::Green),
                    Err(message) => (message, Tone::Red),
                });
            }
        }
        if let Some((message, tone)) = &self.answer {
            let (_, _, color) = p.tone(*tone);
            ui.add(Label::new(RichText::new(message).size(12.0).color(color)).wrap().selectable(false));
        }
        if self.confirm {
            ui.add(Label::new(RichText::new("Macabre Bench Tool adds your Windows account to the Windows group \"Performance Log Users\". Every program you start can then record performance data of this PC without administrator rights. Windows asks for administrator approval once. Sign out of Windows and back in afterwards.").size(12.0).color(p.text)).wrap().selectable(false));
        }
        ui.horizontal_wrapped(|ui| {
            if self.confirm {
                if widgets::small_button(ui, p, "Add my account", ButtonKind::Primary, true).clicked() {
                    self.confirm = false;
                    self.answer = None;
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.pending = Some(rx);
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(bridge::allow_recording());
                        ctx.request_repaint();
                    });
                } else if widgets::link_button(ui, p, "Cancel", true).clicked() {
                    self.confirm = false;
                }
            } else if self.pending.is_some() {
                widgets::muted(ui, p, "Waiting for Windows...", 12.0);
            } else if widgets::small_button(ui, p, "Allow without admin", ButtonKind::Secondary, true).clicked() {
                self.confirm = true;
            }
        });
    }
}

impl MeridianApp {
    pub(crate) fn view_kit(&mut self, ui: &mut Ui) {
        let p = self.palette.clone();
        let snapshot = &self.snapshot;
        let project = obj(snapshot, "project").clone();
        let settings = obj(snapshot, "settings").clone();
        let mut kit_options: Vec<String> = project
            .get("testKitOptions")
            .and_then(|v| v.as_array())
            .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if kit_options.is_empty() {
            kit_options = vec!["Freecam (Default)".to_string(), "Activity Kit".to_string()];
        }
        if !kit_options.iter().any(|option| crate::vr::is_vr_kit_option(option)) {
            kit_options.push("VR (OpenXR)".to_string());
        }
        let active = active_kit(snapshot);
        let vr_selected = self.vr.preset_selected;
        let shown_kit_label = if vr_selected {
            "VR (OpenXR)".to_string()
        } else if active.label.is_empty() {
            "Freecam (Default)".to_string()
        } else {
            active.label.clone()
        };
        let runs_without_admin = bool_at(snapshot, "runsWithoutAdmin");
        let live_running = bool_at(obj(snapshot, "live"), "running");

        let mut selected_kit: Option<String> = None;
        let mut add_path: Option<String> = None;
        let mut do_remove = false;
        let mut refresh = false;
        let mut view_action: Option<View> = None;


        widgets::card(ui, &p, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            widgets::heading(ui, &p, "Benchmark Kit", 14.0);
            widgets::muted(
                ui,
                &p,
                "The module used by Benchmarks, Freecam and Results. Change it here once and every page follows.",
                12.0,
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(292.0, 58.0), Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    widgets::section_label(ui, &p, "ACTIVE KIT");
                    egui::ComboBox::from_id_salt("kit_active_select")
                        .selected_text(&shown_kit_label)
                        .width(270.0)
                        .show_ui(ui, |ui| {
                            for option in &kit_options {
                                let is_vr = crate::vr::is_vr_kit_option(option);
                                let selected = if is_vr { vr_selected } else { !vr_selected && active.label == *option };
                                let mut row = ui.selectable_label(selected, option).on_hover_cursor(egui::CursorIcon::PointingHand);
                                if option.to_ascii_lowercase().contains("activity") {
                                    row = row.on_hover_text("Scripted input can get stuck on scenery or in a scene. Watch the first run of a build.");
                                } else if is_vr {
                                    row = row.on_hover_text("Opt-in VR prototype with its own vr-openxr-v1 output. Leaves the active flat-screen kit and Run Queue unchanged.");
                                }
                                if row.clicked() && !selected {
                                    if is_vr {
                                        self.vr.preset_selected = true;
                                        self.set_notice("VR (OpenXR) prototype preset selected. Active flat-screen kit and Run Queue are unchanged.", Tone::Info);
                                    } else {
                                        self.vr.preset_selected = false;
                                        selected_kit = Some(option.clone());
                                    }
                                }
                            }
                        }).response.on_hover_cursor(egui::CursorIcon::PointingHand);
                });
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.add_space(19.0);
                    ui.horizontal_wrapped(|ui| {
                        let tone = if vr_selected || active.key == "freecam" { Tone::Info } else { Tone::Accent };
                        let badge = if vr_selected { "VR (OpenXR) prototype" } else { active.name.as_str() };
                        widgets::status_badge(ui, &p, badge, tone, false);
                        let width = (ui.available_width() - 4.0).max(120.0);
                        let description = if vr_selected {
                            "Opt-in vr-openxr-v1 stereo preset. Keep the flat-screen active kit unchanged."
                        } else {
                            kit_description(&active.key)
                        };
                        widgets::wrapped_text(ui, width, RichText::new(description).size(12.0).color(p.muted));
                    });
                    if !vr_selected && active.key != "freecam" {
                        ui.add_space(3.0);
                        ui.add(
                            Label::new(
                                RichText::new("Scripted input can get stuck on scenery or in a scene. Watch the first run of a build.")
                                    .size(11.5)
                                    .color(p.amber),
                            )
                            .wrap()
                            .selectable(false),
                        );
                    }
                });
            });
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if widgets::small_button(ui, &p, "Add kit", ButtonKind::Secondary, true).clicked() {
                    self.add_kit_open = !self.add_kit_open;
                }
                let remove_label = if self.confirm_remove_kit { "Confirm remove" } else { "Remove kit" };
                let remove_kind = if self.confirm_remove_kit { ButtonKind::Danger } else { ButtonKind::Ghost };
                if widgets::small_button(ui, &p, remove_label, remove_kind, true).clicked() {
                    if self.confirm_remove_kit {
                        do_remove = true;
                    } else {
                        self.confirm_remove_kit = true;
                    }
                }
                if widgets::small_button(ui, &p, "Open kit settings", ButtonKind::Secondary, true).clicked() {
                    view_action = Some(View::Settings);
                }
            });
            if self.add_kit_open {
                ui.add_space(8.0);
                widgets::inset(ui, &p, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    widgets::section_label(ui, &p, "KIT FOLDER");
                    ui.horizontal(|ui| {
                        let buttons_w = 146.0;
                        let field_w = (ui.available_width() - buttons_w).max(180.0);
                        ui.add_sized(
                            Vec2::new(field_w, 30.0),
                            TextEdit::singleline(&mut self.add_kit_path)
                                .hint_text(widgets::hint(&p, "C:\\Path\\To\\Kit folder"))
                                .desired_width(field_w),
                        );
                        ui.add_space(4.0);
                        if widgets::small_button(ui, &p, "Add", ButtonKind::Primary, true).clicked() {
                            if self.add_kit_path.trim().is_empty() {
                                self.set_notice("Enter the path of an existing kit folder.", Tone::Amber);
                            } else {
                                add_path = Some(self.add_kit_path.clone());
                            }
                        }
                        if widgets::small_button(ui, &p, "Cancel", ButtonKind::Ghost, true).clicked() {
                            self.add_kit_open = false;
                            self.add_kit_path.clear();
                        }
                    });
                    widgets::muted(ui, &p, "The folder must already exist. Macabre Bench Tool uses it as an Activity Kit project.", 11.5);
                });
            }
        });

        if self.vr.preset_selected {
            ui.add_space(10.0);
            self.vr_kit_card(ui);
        }

        ui.add_space(10.0);
        widgets::card(ui, &p, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            widgets::heading(ui, &p, "Kit & Workspace", 14.0);
            widgets::muted(ui, &p, "Folders, permissions and caches used by the active kit.", 12.0);
            ui.add_space(10.0);
            kv_row(ui, &p, "Project kit", &clean_path(s(&settings, "projectRoot")), true);
            kv_row(ui, &p, "Kit root", &clean_path(s(&settings, "kitRoot")), true);
            kv_row(ui, &p, "State file", &clean_path(s(&settings, "statePath")), true);
            ui.add_space(8.0);
            widgets::divider(ui, &p);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add(Label::new(RichText::new("Benchmarks without administrator rights").size(13.0).color(p.text)).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if runs_without_admin {
                        widgets::status_badge(ui, &p, "Allowed", Tone::Green, false);
                    } else {
                        widgets::status_badge(ui, &p, "Needs admin", Tone::Amber, false);
                    }
                });
            });
            let note = if runs_without_admin {
                "Your Windows account may record frame times. Only a new NVIDIA heap size still needs administrator rights."
            } else {
                "Freecam flights and the Activity Kit need administrator rights to record frame times. Allow it once for your Windows account, and you can start Macabre Bench Tool normally."
            };
            ui.add(Label::new(RichText::new(note).size(12.0).color(p.muted)).wrap().selectable(false));
            if !runs_without_admin {
                self.allow_ui.show(ui, &p);
            }
            ui.add_space(8.0);
            widgets::divider(ui, &p);
            ui.add_space(8.0);
            self.cache_ui.show(ui, &p, live_running);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if widgets::small_button(ui, &p, "Refresh", ButtonKind::Secondary, true).clicked() {
                    refresh = true;
                }
                widgets::muted(ui, &p, "Folders and permissions come from the shared kit state.", 11.5);
            });
        });

        if let Some(label) = selected_kit {
            match bridge::set_active_kit(&label) {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.sync_defaults();
                    let kit = active_kit(&self.snapshot);
                    self.set_notice(format!("Active kit: {}", kit.name), Tone::Green);
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
        if let Some(path) = add_path {
            match bridge::add_kit(&path) {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.add_kit_open = false;
                    self.add_kit_path.clear();
                    // What stands in Settings unsaved belongs to the kit before; Save would write it into this one.
                    self.settings_ui = Default::default();
                    self.freecam_ui.reload();
                    self.sync_defaults();
                    self.set_notice("Kit added and selected.", Tone::Green);
                }
                Err(err) => self.set_notice(err, Tone::Red),
            }
        }
        if do_remove {
            match bridge::remove_kit() {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.results = crate::app::ResultsState::for_kit(self.active_kit_key() == "freecam");
                    self.confirm_remove_kit = false;
                    self.settings_ui = Default::default();
                    self.freecam_ui.reload();
                    self.sync_defaults();
                    self.set_notice("Kit removed.", Tone::Green);
                }
                Err(err) => {
                    self.confirm_remove_kit = false;
                    self.set_notice(err, Tone::Red);
                }
            }
        }
        if refresh {
            self.refresh_snapshot(ui.ctx());
        }
        if let Some(view) = view_action {
            self.navigate(view);
        }
    }
}

fn kv_row(ui: &mut Ui, p: &Palette, key: &str, value: &str, mono: bool) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(128.0, 20.0), Layout::left_to_right(Align::Min), |ui| {
            ui.set_min_width(128.0);
            ui.add(Label::new(RichText::new(key).size(12.0).color(p.muted)).selectable(false));
        });
        let width = ui.available_width().max(80.0);
        let shown = if value.trim().is_empty() { "-" } else { value };
        ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
            let mut rich = RichText::new(shown).size(12.0).color(p.text);
            if mono {
                rich = rich.monospace();
            }
            ui.add(Label::new(rich).wrap().selectable(true));
        });
    });
}

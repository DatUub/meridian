use crate::{
    app::MeridianApp,
    data::{arr, s},
    theme::Tone,
    widgets::{self, ButtonKind},
};
use eframe::egui::{self, Label, RichText, Ui};
use serde_json::{json, Value};

/// The native egui front end has no Tauri updater runtime. Keep that visible instead of
/// omitting the App Updates controls that the Tauri front end shows.
const NATIVE_UPDATES_UNAVAILABLE: &str = "In-app updates are disabled in this window. Download the latest ZIP of Macabre Bench Tool from GitHub Releases and replace this folder by hand.";

#[derive(Default)]
pub(crate) struct SettingsUi {
    original: Value,
    draft: Value,
    backdrop: Option<Backdrop>,
}

/// The background image as the settings want it. A worker reads, scales and blurs it: a large one takes seconds.
struct Backdrop {
    path: String,
    blur: f32,
    texture: Option<egui::TextureHandle>,
    loading: Option<std::sync::mpsc::Receiver<Option<egui::ColorImage>>>,
}

impl Backdrop {
    fn load(ctx: &egui::Context, path: &str, blur: f32) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let (file, ctx) = (path.to_string(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(load_backdrop(&file, blur));
            ctx.request_repaint();
        });
        Self { path: path.into(), blur, texture: None, loading: Some(rx) }
    }

    fn take_loaded(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.loading else { return; };
        let image = match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            answer => answer.ok().flatten(),
        };
        self.loading = None;
        self.texture = image.map(|image| ctx.load_texture("backdrop", image, egui::TextureOptions::LINEAR));
    }

    fn failed(&self) -> bool {
        self.loading.is_none() && self.texture.is_none()
    }
}

fn values(settings: &Value) -> Value {
    let mut result = json!({});
    for field in arr(settings, "fields") {
        result[s(field, "key")] = field["value"].clone();
    }
    for key in [
        "background_image",
        "background_dim",
        "background_blur",
        "theme",
        "memory_timings",
        "telemetry_enabled",
        "mcp_flights",
    ] {
        result[key] = settings[key].clone();
    }
    result
}

fn changes(original: &Value, draft: &Value) -> Result<Value, String> {
    let mut patch = json!({});
    for (key, value) in draft.as_object().ok_or("Missing settings")? {
        if original[key] == *value {
            continue;
        }
        if key == "disk_guard_gb" {
            let limit = value
                .as_str()
                .unwrap_or("")
                .trim()
                .parse::<f64>()
                .unwrap_or_default();
            if !(1.0..=1000.0).contains(&limit) {
                return Err("Run disk guard must be between 1 and 1000 GB.".into());
            }
        }
        patch[key] = value.clone();
    }
    Ok(patch)
}

fn path_field_width(content_width: f32, label_width: f32, browse_width: f32, gap: f32) -> f32 {
    (content_width - label_width - browse_width - 2.0 * gap).max(160.0)
}

fn load_backdrop(path: &str, blur: f32) -> Option<egui::ColorImage> {
    let source = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let mut image = source.thumbnail(1920, 1080);
    if blur > 0.0 {
        image = image.blur(blur);
    }
    let pixels = image.to_rgba8();
    let size = [pixels.width() as usize, pixels.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &pixels))
}

#[test]
fn a_background_is_loaded_beside_the_window() {
    let ctx = egui::Context::default();
    let wait = |mut backdrop: Backdrop| {
        assert!(!backdrop.failed(), "not failed while it loads");
        for _ in 0..1000 {
            backdrop.take_loaded(&ctx);
            if backdrop.loading.is_none() { return backdrop; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("no answer");
    };
    let file = std::env::temp_dir().join(format!("meridian-backdrop-{}.png", std::process::id()));
    image::RgbaImage::from_pixel(40, 30, image::Rgba([10, 20, 30, 255])).save(&file).unwrap();
    let loaded = wait(Backdrop::load(&ctx, file.to_str().unwrap(), 1.0));
    std::fs::remove_file(&file).unwrap();
    assert!(!loaded.failed() && loaded.texture.is_some());
    assert!(wait(Backdrop::load(&ctx, file.to_str().unwrap(), 0.0)).failed());
}

impl MeridianApp {
    pub(crate) fn paint_backdrop(&mut self, ui: &Ui) {
        let settings = &self.snapshot["settings"];
        let path = s(settings, "background_image");
        if path.is_empty() {
            self.settings_ui.backdrop = None;
            return;
        }
        let blur = settings["background_blur"]
            .as_f64()
            .unwrap_or_default()
            .clamp(0., 24.) as f32;
        let cache = &mut self.settings_ui.backdrop;
        if !matches!(cache, Some(now) if now.path == path && now.blur == blur) {
            *cache = Some(Backdrop::load(ui.ctx(), path, blur));
        }
        if let Some(now) = cache {
            now.take_loaded(ui.ctx());
        }
        if let Some(Backdrop { texture: Some(tex), .. }) = cache {
            let rect = ui.max_rect();
            let scale = (rect.size() / tex.size_vec2()).max_elem();
            let size = rect.size() / tex.size_vec2() / scale;
            let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), size);
            let dim = settings["background_dim"].as_f64().unwrap_or(0.9);
            ui.painter().image(
                tex.id(),
                rect,
                uv,
                egui::Color32::from_white_alpha(((1. - dim) * 255.) as u8),
            );
        }
    }

    pub(crate) fn view_settings(&mut self, ui: &mut Ui) {
        let settings = &self.snapshot["settings"];
        let p = &self.palette;
        let state = &mut self.settings_ui;
        if state.original == state.draft {
            state.original = values(settings);
            state.draft = state.original.clone();
        }
        let draft = &mut state.draft;
        let previous_theme = draft["theme"].clone();
        let mut save = false;
        let mut revert = false;
        ui.horizontal(|ui| {
            let dirty = *draft != state.original;
            save = widgets::button(ui, p, "Save settings", ButtonKind::Primary, dirty).clicked();
            revert = widgets::button(ui, p, "Revert", ButtonKind::Secondary, dirty).clicked();
            if dirty {
                widgets::muted(ui, p, "Unsaved changes", 12.);
            }
        });
        widgets::card(ui, p, |ui| {
            widgets::heading(ui, p, "Paths & defaults", 14.);
            let row_height = 30.0;
            let content_width = ui.available_width();
            let gap = ui.spacing().item_spacing.x;
            let label_width = if content_width < 560.0 { 140.0 } else { 176.0 };
            let browse_label = "Browse…";
            let action_width = widgets::small_button_width(ui, browse_label);
            let field_width = path_field_width(content_width, label_width, action_width, gap);
            for field in arr(settings, "fields") {
                let key = s(field, "key");
                let title = s(field, "label");
                let desc = s(field, "desc");
                let mut text = s(draft, key).to_owned();
                let folder = matches!(key, "build_dir" | "zip_output");
                let browsable = folder || matches!(key, "game" | "presentmon");
                let mut picked = None;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    // Fixed cells keep every label, text field and action column aligned.
                    widgets::cell(ui, label_width, row_height, |ui| {
                        ui.add(
                            Label::new(RichText::new(title).size(13.0).color(p.text))
                                .truncate()
                                .selectable(false),
                        )
                        .on_hover_text(desc);
                    });
                    let edited = widgets::cell(ui, field_width, row_height, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut text)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(field_width),
                        )
                        .changed()
                    });
                    let clicked = if browsable {
                        widgets::cell(ui, action_width, row_height, |ui| {
                            widgets::small_button(
                                ui,
                                p,
                                browse_label,
                                ButtonKind::Secondary,
                                true,
                            )
                            .clicked()
                        })
                    } else {
                        widgets::cell(ui, action_width, row_height, |_ui| false);
                        false
                    };
                    if clicked {
                        let dialog = rfd::FileDialog::new();
                        picked = if folder {
                            dialog.pick_folder()
                        } else {
                            dialog.pick_file()
                        };
                    }
                    if let Some(path) = picked {
                        draft[key] = json!(path.to_string_lossy());
                    } else if edited {
                        draft[key] = json!(text);
                    }
                });
                ui.add_space(4.0);
            }
        });
        widgets::card(ui, p, |ui| {
            widgets::heading(ui, p, "Appearance", 14.);
            egui::Grid::new("appearance")
                .spacing([14., 10.])
                .show(ui, |ui| {
                    ui.label("Theme");
                    let themes = arr(&self.snapshot, "themes");
                    let current = themes
                        .iter()
                        .find(|t| t["id"] == draft["theme"])
                        .map(|t| s(t, "name"))
                        .unwrap_or("Default");
                    egui::ComboBox::from_id_salt("theme")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for theme in themes {
                                ui.selectable_value(
                                    &mut draft["theme"],
                                    theme["id"].clone(),
                                    s(theme, "name"),
                                );
                            }
                        });
                    ui.end_row();
                    ui.label("Background image");
                    ui.horizontal(|ui| {
                        if widgets::small_button(
                            ui,
                            p,
                            "Choose image…",
                            ButtonKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                                .pick_file()
                            {
                                draft["background_image"] = json!(path.to_string_lossy());
                            }
                        }
                        if widgets::link_button(
                            ui,
                            p,
                            "Clear",
                            !s(draft, "background_image").is_empty(),
                        )
                        .clicked()
                        {
                            draft["background_image"] = json!("");
                        }
                        let path = s(draft, "background_image");
                        ui.label(
                            std::path::Path::new(path)
                                .file_name()
                                .and_then(|f| f.to_str())
                                .unwrap_or("None"),
                        )
                        .on_hover_text(path);
                    });
                    ui.end_row();
                    for (key, label, range) in [
                        ("background_dim", "Dim", 0.15..=0.9),
                        ("background_blur", "Backdrop Blur", 0.0..=24.0),
                    ] {
                        ui.label(label);
                        let mut n = draft[key].as_f64().unwrap_or_default();
                        if ui.add(egui::Slider::new(&mut n, range)).changed() {
                            draft[key] = json!(n);
                        }
                        ui.end_row();
                    }
                });
            if state.backdrop.as_ref().is_some_and(Backdrop::failed) {
                widgets::muted(
                    ui,
                    p,
                    "Cannot load this background. Choose a local PNG, JPEG or WebP.",
                    12.,
                );
            }
        });
        widgets::card(ui, p, |ui| {
            widgets::heading(ui, p, "System & privacy", 14.);
            ui.horizontal(|ui| {
                ui.label("Memory timings");
                let mut text = s(draft, "memory_timings").to_owned();
                if ui.text_edit_singleline(&mut text).changed() {
                    draft["memory_timings"] = json!(text);
                }
            });
            for (key, label) in [
                ("telemetry_enabled", "Allow telemetry"),
                ("mcp_flights", "Allow MCP assistants to start runs"),
            ] {
                let mut on = draft[key] == true;
                if widgets::checkbox(ui, p, &mut on, RichText::new(label)).changed() {
                    draft[key] = json!(on);
                }
            }
            for key in ["projectRoot", "kitRoot", "statePath"] {
                ui.monospace(s(settings, key));
            }
        });
        widgets::card(ui, p, |ui| {
            widgets::heading(ui, p, "App Updates", 14.);
            ui.label(format!("Installed version: v{}", s(&self.snapshot, "version")));
            widgets::muted(ui, p, NATIVE_UPDATES_UNAVAILABLE, 12.);
            ui.horizontal(|ui| {
                let _ = widgets::small_button(ui, p, "Check for updates", ButtonKind::Secondary, false);
                let _ = widgets::small_button(ui, p, "Install update and restart", ButtonKind::Secondary, false);
            });
        });
        if previous_theme != draft["theme"] {
            let preview = json!({"settings":{"theme":draft["theme"]},"themes":self.snapshot["themes"]});
            self.palette = crate::theme::Palette::from_snapshot(&preview);
            crate::theme::apply_style(ui.ctx(), &self.palette);
            ui.ctx().request_repaint();
        }
        if save {
            match changes(&state.original, draft).and_then(meridian_lib::egui_bridge::save_settings)
            {
                Ok(()) => {
                    *state = SettingsUi::default();
                    self.refresh_snapshot(ui.ctx());
                    self.set_notice("Settings saved.", Tone::Green);
                }
                Err(e) => self.set_notice(e, Tone::Red),
            }
        } else if revert {
            *state = SettingsUi::default();
            self.refresh_snapshot(ui.ctx());
        }
    }
}

#[test]
fn path_fields_use_available_card_width() {
    assert!(path_field_width(758.0, 176.0, 80.0, 8.0) > 480.0);
    assert_eq!(path_field_width(250.0, 140.0, 80.0, 8.0), 160.0);
}

#[test]
fn changing_a_path_does_not_change_consent_or_disk_guard() {
    let original = values(
        &json!({"fields":[{"key":"game","value":"old"},{"key":"disk_guard_gb","value":"40"}],"telemetry_enabled":false}),
    );
    let mut draft = original.clone();
    draft["game"] = json!("new");
    assert_eq!(changes(&original, &draft).unwrap(), json!({"game":"new"}));
    draft["disk_guard_gb"] = json!("NaN");
    assert!(changes(&original, &draft).is_err());
}

#[test]
fn native_app_updates_are_explicitly_disabled() {
    assert!(NATIVE_UPDATES_UNAVAILABLE.contains("disabled"));
    assert!(NATIVE_UPDATES_UNAVAILABLE.contains("GitHub Releases"));
}

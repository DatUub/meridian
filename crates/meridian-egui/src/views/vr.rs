//! Isolated `VR (OpenXR)` prototype card for the Kit view.
//!
//! This view is opt-in and self-contained: selecting the VR preset changes
//! only local UI state, never the active flat-screen kit or the Run Queue.

use crate::app::MeridianApp;
use crate::theme::{Palette, Tone};
use crate::vr::{
    MotionSmoothingState, FRAMES_FILE, MANIFEST_FILE, RESOLUTION_PRESETS, SCHEMA,
    TARGET_REFRESH_RATES, VrRun,
};
use crate::widgets;
use eframe::egui::{self, Align, Label, Layout, RichText, Ui};

impl MeridianApp {
    pub(crate) fn vr_kit_card(&mut self, ui: &mut Ui) {
        let p = self.palette.clone();
        let probe = self.vr.probe.clone();
        let mut refresh_hz = self.vr.target_refresh_hz;
        let mut resolution_index = self.vr.resolution_index;
        let mut validation_opt_in = self.vr.validation_opt_in;
        let mut refresh_runtime = false;
        let mut export_preview = false;
        let preview = self.vr.preview();

        widgets::card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    widgets::heading(ui, &p, "VR (OpenXR) Prototype", 14.0);
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "Opt-in {SCHEMA} preset with its own {MANIFEST_FILE} and {FRAMES_FILE}. It does not change flat-screen schemas, tracks, gate receipts or the active Run Queue kit.",
                            ))
                            .size(12.0)
                            .color(p.muted),
                        )
                        .wrap()
                        .selectable(false),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::status_badge(ui, &p, SCHEMA, Tone::Info, false);
                });
            });
            ui.add_space(10.0);

            ui.horizontal_wrapped(|ui| {
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(250.0, 58.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        widgets::section_label(ui, &p, "RUNTIME / HEADSET (READ-ONLY)");
                        ui.horizontal(|ui| {
                            ui.add(
                                Label::new(RichText::new(probe.label()).size(12.5).color(p.text))
                                    .truncate()
                                    .selectable(true),
                            );
                            if widgets::link_button(ui, &p, "Refresh", true)
                                .on_hover_text("Re-check the OpenXR runtime manifest")
                                .clicked()
                            {
                                refresh_runtime = true;
                            }
                        });
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(160.0, 58.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        widgets::section_label(ui, &p, "TARGET REFRESH");
                        egui::ComboBox::from_id_salt("vr_target_refresh")
                            .selected_text(format!("{refresh_hz} Hz"))
                            .width(140.0)
                            .show_ui(ui, |ui| {
                                for hz in TARGET_REFRESH_RATES {
                                    ui.selectable_value(&mut refresh_hz, hz, format!("{hz} Hz"));
                                }
                            });
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(190.0, 58.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        widgets::section_label(ui, &p, "PER-EYE RESOLUTION PRESET");
                        let selected = RESOLUTION_PRESETS
                            .get(resolution_index)
                            .map(|resolution| resolution.label)
                            .unwrap_or("1832 x 1920");
                        egui::ComboBox::from_id_salt("vr_per_eye_resolution")
                            .selected_text(selected)
                            .width(170.0)
                            .show_ui(ui, |ui| {
                                for (index, resolution) in RESOLUTION_PRESETS.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut resolution_index,
                                        index,
                                        format!("{} x 2", resolution.label),
                                    );
                                }
                            });
                    },
                );
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::Checkbox::new(
                        &mut validation_opt_in,
                        RichText::new("Enable VR integrity check (opt-in)").size(12.0).color(p.text),
                    ),
                )
                .on_hover_text(
                    "Separate from G0-G6: flags motion smoothing/reprojection enabled or an actual per-eye resolution that does not match the selected preset.",
                );
                widgets::muted(
                    ui,
                    &p,
                    "Render scale 100% | fixed per-eye resolution in the synthetic fallback",
                    11.5,
                );
                if widgets::link_button(ui, &p, "Save preview files...", true)
                    .on_hover_text(format!("Write {MANIFEST_FILE} and {FRAMES_FILE} to a folder"))
                    .clicked()
                {
                    export_preview = true;
                }
            });
            ui.add_space(8.0);

            widgets::inset(ui, &p, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                ui.horizontal(|ui| {
                    widgets::section_label(ui, &p, "SYNTHETIC STEREO PREVIEW");
                    let source = if preview.telemetry.synthetic_fallback {
                        "Calculated, not measured"
                    } else {
                        "Measured in the headset"
                    };
                    let tone = if preview.telemetry.synthetic_fallback { Tone::Info } else { Tone::Green };
                    widgets::status_badge(ui, &p, source, tone, false);
                });
                ui.horizontal_wrapped(|ui| {
                    metric(ui, &p, "Avg FPS", &format!("{:.1}", preview.summary.avg_fps));
                    metric(ui, &p, "P99 frame time", &format!("{:.2} ms", preview.summary.p99_frame_time_ms));
                    metric(ui, &p, "On-time", &format!("{:.1}%", preview.summary.pct_on_time));
                    metric(
                        ui,
                        &p,
                        "Reprojection / drop",
                        &format!("{:.2}%", preview.summary.reprojection_drop_ratio * 100.0),
                    );
                });
                widgets::muted(
                    ui,
                    &p,
                    &format!(
                        "Per-eye {} x {} x 2 | budget {:.2} ms at {} Hz | app render {:.2} ms | compositor {:.2} ms | smoothing/ASW {}",
                        preview.telemetry.actual_width,
                        preview.telemetry.actual_height,
                        preview.telemetry.frame_budget_ms,
                        preview.telemetry.target_refresh_hz,
                        preview.telemetry.app_render_ms_avg,
                        preview.telemetry.compositor_ms_avg,
                        preview.telemetry.motion_smoothing.as_str(),
                    ),
                    11.5,
                );
                if preview.telemetry.synthetic_fallback {
                    widgets::muted(
                        ui,
                        &p,
                        "No headset is measured, also when a runtime is found: these numbers come from a fixed per-eye resolution, a scripted head pose and calculated frame times.",
                        11.5,
                    );
                }
                validation_line(ui, &p, &preview);
            });
        });

        if refresh_runtime {
            self.vr.refresh_runtime();
        }
        if export_preview {
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("Save VR OpenXR preview files")
                .pick_folder()
            {
                match preview.write_to_dir(&folder) {
                    Ok((manifest, frames)) => self.set_notice(
                        format!("VR preview saved: {} and {}", manifest.file_name().unwrap_or_default().to_string_lossy(), frames.file_name().unwrap_or_default().to_string_lossy()),
                        Tone::Green,
                    ),
                    Err(err) => self.set_notice(format!("Could not save VR preview: {err}"), Tone::Red),
                }
            }
        }
        self.vr.target_refresh_hz = refresh_hz;
        self.vr.resolution_index = resolution_index;
        self.vr.validation_opt_in = validation_opt_in;
    }
}

fn metric(ui: &mut Ui, p: &Palette, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(Label::new(RichText::new(label).size(11.0).color(p.muted)).selectable(false));
        ui.add(Label::new(RichText::new(value).size(14.0).color(p.text)).selectable(false));
    });
    ui.add_space(14.0);
}

fn validation_line(ui: &mut Ui, p: &Palette, preview: &VrRun) {
    let (label, tone) = match preview.validation.status.as_str() {
        "pass" if preview.telemetry.synthetic_fallback => ("VR check PASS (calculated)".to_string(), Tone::Info),
        "pass" => ("VR check PASS".to_string(), Tone::Green),
        "fail" => ("VR check FAIL".to_string(), Tone::Red),
        _ => ("VR check off (opt-in)".to_string(), Tone::Neutral),
    };
    ui.horizontal_wrapped(|ui| {
        widgets::status_badge(ui, p, &label, tone, false);
        if preview.validation.checked {
            if preview.validation.reasons.is_empty() {
                widgets::muted(
                    ui,
                    p,
                    &format!(
                        "Per-eye resolution matches the selected preset; motion smoothing/ASW is {}.",
                        preview.telemetry.motion_smoothing.as_str()
                    ),
                    11.5,
                );
            } else {
                ui.add(
                    Label::new(
                        RichText::new(preview.validation.reasons.join("; "))
                            .size(11.5)
                            .color(p.red),
                    )
                    .wrap()
                    .selectable(false),
                );
            }
        } else {
            widgets::muted(
                ui,
                p,
                &format!(
                    "Not checked. Enable the opt-in check to flag motion smoothing/ASW = {} or a per-eye resolution mismatch.",
                    MotionSmoothingState::On.as_str()
                ),
                11.5,
            );
        }
    });
}

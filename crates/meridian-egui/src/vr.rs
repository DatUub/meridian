//! Isolated prototype for the opt-in `vr-openxr-v1` benchmark kit.
//!
//! The module owns its schema, manifest block, CSV layout, OpenXR runtime
//! detection, synthetic stereo fallback and VR-only validation. It does not
//! read or write flat-screen run schemas, `frames.csv`, Freecam/Save-Game
//! tracks or Gate Rubric v3 receipts.
//!
//! Runtime detection follows the OpenXR active runtime manifest: the
//! `XR_RUNTIME_JSON` environment variable first, then the Windows
//! `HKLM\SOFTWARE\Khronos\OpenXR\1\ActiveRuntime` registry value. When no
//! runtime manifest is available the synthetic stereo fallback is active.
//! This prototype fills the frame telemetry with a deterministic synthetic
//! stereo generator; a live OpenXR session adapter can populate the same
//! `VrRun` structures without touching the flat-screen paths.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

pub const SCHEMA: &str = "vr-openxr-v1";
pub const MANIFEST_FILE: &str = "vr_manifest.json";
pub const FRAMES_FILE: &str = "vr_frames.csv";
pub const TARGET_REFRESH_RATES: [u32; 3] = [72, 90, 120];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerEyeResolution {
    pub label: &'static str,
    pub width: u32,
    pub height: u32,
}

pub const RESOLUTION_PRESETS: [PerEyeResolution; 4] = [
    PerEyeResolution { label: "1280 x 1280", width: 1280, height: 1280 },
    PerEyeResolution { label: "1600 x 1600", width: 1600, height: 1600 },
    PerEyeResolution { label: "1832 x 1920", width: 1832, height: 1920 },
    PerEyeResolution { label: "2064 x 2208", width: 2064, height: 2208 },
];

#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeProbe {
    pub detected: bool,
    pub name: String,
    pub version: String,
    pub headset: String,
    pub source: String,
}

impl RuntimeProbe {
    pub fn synthetic() -> Self {
        Self {
            detected: false,
            name: "Synthetic Stereo Fallback".to_string(),
            version: "1".to_string(),
            headset: "Virtual stereo".to_string(),
            source: "synthetic".to_string(),
        }
    }

    pub fn label(&self) -> String {
        if !self.detected {
            return "Synthetic stereo fallback".to_string();
        }
        let version = if self.version.trim().is_empty() || self.version == "unknown" {
            String::new()
        } else {
            format!(" {}", self.version.trim())
        };
        let headset = self.headset.trim();
        if headset.is_empty() || headset.eq_ignore_ascii_case(&self.name) || headset.eq_ignore_ascii_case("unknown") {
            format!("{}{}", self.name, version)
        } else {
            format!("{}{} / {}", self.name, version, headset)
        }
    }

    pub fn readiness(&self) -> (String, bool) {
        if self.detected {
            (format!("OpenXR: {}", self.name), true)
        } else {
            ("Synthetic fallback".to_string(), false)
        }
    }
}

pub fn cached_runtime_probe() -> RuntimeProbe {
    static PROBE: OnceLock<RuntimeProbe> = OnceLock::new();
    PROBE.get_or_init(detect_openxr_runtime).clone()
}

pub fn detect_openxr_runtime() -> RuntimeProbe {
    use std::io::Read as _;
    const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
    let Some((path, source)) = active_runtime_manifest() else {
        return RuntimeProbe::synthetic();
    };
    let Ok(file) = std::fs::File::open(&path) else {
        return RuntimeProbe::synthetic();
    };
    let mut text = String::new();
    if file.take(MAX_MANIFEST_BYTES).read_to_string(&mut text).is_err() {
        return RuntimeProbe::synthetic();
    }
    parse_runtime_manifest(&text, source).unwrap_or_else(RuntimeProbe::synthetic)
}

fn active_runtime_manifest() -> Option<(PathBuf, String)> {
    if let Ok(path) = std::env::var("XR_RUNTIME_JSON") {
        let path = path.trim();
        if !path.is_empty() {
            return Some((PathBuf::from(path), "XR_RUNTIME_JSON".to_string()));
        }
    }
    #[cfg(windows)]
    {
        if let Some(value) = machine_text(r"SOFTWARE\Khronos\OpenXR\1", "ActiveRuntime") {
            return Some((PathBuf::from(value), "Windows registry".to_string()));
        }
    }
    None
}

/// A text value of HKEY_LOCAL_MACHINE. Read by Windows itself: this ran `reg` by its name at each start, and Windows
/// looks for a program with that name beside Meridian first.
#[cfg(windows)]
fn machine_text(key: &str, name: &str) -> Option<String> {
    use std::ffi::c_void;
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(key: *mut c_void, sub_key: *const u16, value: *const u16, flags: u32,
            kind: *mut u32, data: *mut c_void, bytes: *mut u32) -> i32;
    }
    const MACHINE: *mut c_void = 0x8000_0002_u32 as i32 as isize as *mut c_void;
    const TEXT_ONLY: u32 = 2;
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut data = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&data) as u32;
    let status = unsafe {
        RegGetValueW(MACHINE, wide(key).as_ptr(), wide(name).as_ptr(), TEXT_ONLY, std::ptr::null_mut(), data.as_mut_ptr().cast(), &mut bytes)
    };
    if status != 0 {
        return None;
    }
    let end = data.iter().position(|unit| *unit == 0).unwrap_or(data.len());
    Some(String::from_utf16_lossy(&data[..end]).trim().to_string()).filter(|text| !text.is_empty())
}

pub(crate) fn parse_runtime_manifest(text: &str, source: String) -> Option<RuntimeProbe> {
    let value: Value = serde_json::from_str(text).ok()?;
    let runtime = value.get("runtime")?;
    let name = runtime.get("name").and_then(Value::as_str).map(str::trim).filter(|name| !name.is_empty())?;
    let version = runtime
        .get("version")
        .map(|version| match version {
            Value::String(text) => text.trim().to_string(),
            other => other.to_string(),
        })
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let headset = value
        .get("headset")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|headset| !headset.is_empty())
        .unwrap_or(name)
        .to_string();
    Some(RuntimeProbe {
        detected: true,
        name: name.to_string(),
        version,
        headset,
        source,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionSmoothingState {
    Off,
    On,
    /// Accepted for runtime telemetry; the synthetic fallback reports `Off`.
    #[allow(dead_code)]
    Auto,
    /// Accepted for runtime telemetry when the runtime does not expose smoothing state.
    #[allow(dead_code)]
    Unknown,
}

impl MotionSmoothingState {
    pub fn as_str(self) -> &'static str {
        match self {
            MotionSmoothingState::Off => "off",
            MotionSmoothingState::On => "on",
            MotionSmoothingState::Auto => "auto",
            MotionSmoothingState::Unknown => "unknown",
        }
    }

    pub fn is_enabled(self) -> bool {
        matches!(self, MotionSmoothingState::On | MotionSmoothingState::Auto)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VrPreset {
    pub target_refresh_hz: u32,
    pub per_eye: PerEyeResolution,
    pub render_scale_pct: f32,
}

impl VrPreset {
    pub fn synthetic_default() -> Self {
        Self {
            target_refresh_hz: 90,
            per_eye: RESOLUTION_PRESETS[2],
            render_scale_pct: 100.0,
        }
    }

    pub fn frame_budget_ms(&self) -> f64 {
        1000.0 / f64::from(self.target_refresh_hz.max(1))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VrFrame {
    pub frame_idx: u32,
    pub elapsed_ms: f64,
    pub frame_time_ms: f64,
    pub app_render_ms: f64,
    pub compositor_ms: f64,
    pub dropped: bool,
    pub reprojected: bool,
    pub motion_smoothing: MotionSmoothingState,
    pub target_refresh_hz: u32,
    pub frame_budget_ms: f64,
    pub actual_width: u32,
    pub actual_height: u32,
    pub render_scale_pct: f32,
    pub pose_yaw_deg: f64,
    pub pose_pitch_deg: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VrTelemetry {
    pub runtime: RuntimeProbe,
    pub headset_label: String,
    pub synthetic_fallback: bool,
    pub actual_width: u32,
    pub actual_height: u32,
    pub render_scale_pct: f32,
    pub target_refresh_hz: u32,
    pub frame_budget_ms: f64,
    pub app_render_ms_avg: f64,
    pub compositor_ms_avg: f64,
    pub dropped_frames: u32,
    pub reprojected_frames: u32,
    pub motion_smoothing: MotionSmoothingState,
    pub head_pose_mode: String,
    pub head_pose_position_m: [f64; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct VrSummary {
    pub frames: u32,
    pub avg_fps: f64,
    pub p99_frame_time_ms: f64,
    pub pct_on_time: f64,
    pub dropped_frames: u32,
    pub reprojected_frames: u32,
    pub dropped_or_reprojected_frames: u32,
    pub reprojection_drop_ratio: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VrValidation {
    pub opt_in: bool,
    pub checked: bool,
    pub passed: Option<bool>,
    pub status: String,
    pub reasons: Vec<String>,
}

impl VrValidation {
    fn not_checked() -> Self {
        Self {
            opt_in: false,
            checked: false,
            passed: None,
            status: "not_checked".to_string(),
            reasons: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VrRun {
    pub preset: VrPreset,
    pub telemetry: VrTelemetry,
    pub frames: Vec<VrFrame>,
    pub summary: VrSummary,
    pub validation: VrValidation,
}

pub fn summarize_frames(frames: &[VrFrame], frame_budget_ms: f64) -> VrSummary {
    let count = frames.len();
    if count == 0 {
        return VrSummary {
            frames: 0,
            avg_fps: 0.0,
            p99_frame_time_ms: 0.0,
            pct_on_time: 0.0,
            dropped_frames: 0,
            reprojected_frames: 0,
            dropped_or_reprojected_frames: 0,
            reprojection_drop_ratio: 0.0,
        };
    }
    let total_ms: f64 = frames.iter().map(|frame| frame.frame_time_ms).sum();
    let mut ordered: Vec<f64> = frames.iter().map(|frame| frame.frame_time_ms).collect();
    ordered.sort_by(f64::total_cmp);
    let p99_index = ((count * 99).div_ceil(100)).saturating_sub(1).min(count - 1);
    let on_time = frames
        .iter()
        .filter(|frame| frame.frame_time_ms <= frame_budget_ms + 1e-9)
        .count();
    let dropped = frames.iter().filter(|frame| frame.dropped).count() as u32;
    let reprojected = frames.iter().filter(|frame| frame.reprojected).count() as u32;
    let affected = frames
        .iter()
        .filter(|frame| frame.dropped || frame.reprojected)
        .count() as u32;
    VrSummary {
        frames: count as u32,
        avg_fps: if total_ms > 0.0 { count as f64 * 1000.0 / total_ms } else { 0.0 },
        p99_frame_time_ms: round4(ordered[p99_index]),
        pct_on_time: on_time as f64 / count as f64 * 100.0,
        dropped_frames: dropped,
        reprojected_frames: reprojected,
        dropped_or_reprojected_frames: affected,
        reprojection_drop_ratio: affected as f64 / count as f64,
    }
}

pub fn validate_run(run: &VrRun, selected: &VrPreset, opt_in: bool) -> VrValidation {
    if !opt_in {
        return VrValidation::not_checked();
    }
    let mut reasons = Vec::new();
    if run.telemetry.motion_smoothing.is_enabled()
        || run.frames.iter().any(|frame| frame.motion_smoothing.is_enabled())
    {
        reasons.push(format!(
            "motion smoothing/ASW remained enabled (state: {})",
            run.telemetry.motion_smoothing.as_str()
        ));
    }
    let reprojected = run
        .telemetry
        .reprojected_frames
        .max(run.frames.iter().filter(|frame| frame.reprojected).count() as u32);
    if reprojected > 0 {
        reasons.push(format!("reprojection occurred in {reprojected} frame(s)"));
    }
    if run.telemetry.actual_width != selected.per_eye.width
        || run.telemetry.actual_height != selected.per_eye.height
    {
        reasons.push(format!(
            "actual per-eye resolution {}x{} does not match selected preset {}x{}",
            run.telemetry.actual_width,
            run.telemetry.actual_height,
            selected.per_eye.width,
            selected.per_eye.height
        ));
    }
    let passed = reasons.is_empty();
    VrValidation {
        opt_in: true,
        checked: true,
        passed: Some(passed),
        status: if passed { "pass".to_string() } else { "fail".to_string() },
        reasons,
    }
}

pub fn synthetic_run(preset: &VrPreset, probe: &RuntimeProbe, validation_opt_in: bool) -> VrRun {
    let frame_count = if preset.target_refresh_hz == 120 { 240 } else { 180 };
    let budget = preset.frame_budget_ms();
    let mut state = 0x9E37_79B9u32;
    let mut elapsed_ms = 0.0_f64;
    let mut frames = Vec::with_capacity(frame_count as usize);
    for index in 0..frame_count {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = ((state >> 8) as f64 / 16_777_216.0) - 0.5;
        let jitter = noise * budget * 0.06;
        let compile_spike = if index % 90 == 89 { budget * 0.025 } else { 0.0 };
        let app_render_ms = (budget * 0.66 + jitter.abs() + compile_spike).max(0.25);
        let compositor_ms = (budget * 0.075 + jitter * 0.35).max(0.05);
        let frame_time_ms = round4(app_render_ms + compositor_ms);
        elapsed_ms += frame_time_ms;
        let angle = std::f64::consts::TAU * f64::from(index) / 120.0;
        frames.push(VrFrame {
            frame_idx: index,
            elapsed_ms: round4(elapsed_ms),
            frame_time_ms,
            app_render_ms: round4(app_render_ms),
            compositor_ms: round4(compositor_ms),
            dropped: false,
            reprojected: false,
            motion_smoothing: MotionSmoothingState::Off,
            target_refresh_hz: preset.target_refresh_hz,
            frame_budget_ms: round4(budget),
            actual_width: preset.per_eye.width,
            actual_height: preset.per_eye.height,
            render_scale_pct: preset.render_scale_pct,
            pose_yaw_deg: round3(3.0 * angle.sin()),
            pose_pitch_deg: round3(0.8 * (std::f64::consts::TAU * f64::from(index) / 180.0).sin()),
        });
    }
    let summary = summarize_frames(&frames, budget);
    let app_render_ms_avg = average(frames.iter().map(|frame| frame.app_render_ms));
    let compositor_ms_avg = average(frames.iter().map(|frame| frame.compositor_ms));
    let telemetry = VrTelemetry {
        runtime: probe.clone(),
        headset_label: probe.label(),
        // Also with a runtime: no headset was measured for these frames.
        synthetic_fallback: true,
        actual_width: preset.per_eye.width,
        actual_height: preset.per_eye.height,
        render_scale_pct: preset.render_scale_pct,
        target_refresh_hz: preset.target_refresh_hz,
        frame_budget_ms: round4(budget),
        app_render_ms_avg: round4(app_render_ms_avg),
        compositor_ms_avg: round4(compositor_ms_avg),
        dropped_frames: summary.dropped_frames,
        reprojected_frames: summary.reprojected_frames,
        motion_smoothing: MotionSmoothingState::Off,
        head_pose_mode: "scripted".to_string(),
        head_pose_position_m: [0.0, 1.6, 0.0],
    };
    let mut run = VrRun {
        preset: preset.clone(),
        telemetry,
        frames,
        summary,
        validation: VrValidation::not_checked(),
    };
    run.validation = validate_run(&run, preset, validation_opt_in);
    run
}

impl VrRun {
    pub fn manifest_json(&self) -> Value {
        let telemetry = &self.telemetry;
        let summary = &self.summary;
        json!({
            "schema": SCHEMA,
            "kind": "vr-openxr",
            "frames_file": FRAMES_FILE,
            "vr_openxr": {
                "runtime": {
                    "detected": telemetry.runtime.detected,
                    "name": telemetry.runtime.name,
                    "version": telemetry.runtime.version,
                    "headset_label": telemetry.headset_label,
                    "source": telemetry.runtime.source,
                },
                "synthetic_fallback": telemetry.synthetic_fallback,
                "preset": {
                    "target_refresh_hz": self.preset.target_refresh_hz,
                    "per_eye_resolution_preset": self.preset.per_eye.label,
                    "per_eye_width": self.preset.per_eye.width,
                    "per_eye_height": self.preset.per_eye.height,
                    "eyes": 2,
                    "render_scale_pct": round1(f64::from(self.preset.render_scale_pct)),
                },
                "telemetry": {
                    "runtime_name": telemetry.runtime.name,
                    "runtime_version": telemetry.runtime.version,
                    "headset_label": telemetry.headset_label,
                    "per_eye_resolution": {
                        "width": telemetry.actual_width,
                        "height": telemetry.actual_height,
                        "eyes": 2,
                        "label": format!("{} x {} x 2", telemetry.actual_width, telemetry.actual_height),
                    },
                    "render_scale_pct": round1(f64::from(telemetry.render_scale_pct)),
                    "target_refresh_hz": telemetry.target_refresh_hz,
                    "frame_budget_ms": telemetry.frame_budget_ms,
                    "app_render_time_ms_avg": telemetry.app_render_ms_avg,
                    "compositor_time_ms_avg": telemetry.compositor_ms_avg,
                    "dropped_frames": telemetry.dropped_frames,
                    "reprojected_frames": telemetry.reprojected_frames,
                    "motion_smoothing": telemetry.motion_smoothing.as_str(),
                    "asw_state": telemetry.motion_smoothing.as_str(),
                    "head_pose": {
                        "mode": telemetry.head_pose_mode,
                        "position_m": telemetry.head_pose_position_m,
                        "samples": self.frames.len(),
                    },
                },
                "headline": {
                    "avg_fps": round3(summary.avg_fps),
                    "p99_frame_time_ms": summary.p99_frame_time_ms,
                    "pct_on_time": round3(summary.pct_on_time),
                    "reprojection_drop_ratio": round6(summary.reprojection_drop_ratio),
                    "dropped_or_reprojected_frames": summary.dropped_or_reprojected_frames,
                    "frames": summary.frames,
                },
                "validation": {
                    "opt_in": self.validation.opt_in,
                    "checked": self.validation.checked,
                    "status": self.validation.status,
                    "passed": self.validation.passed,
                    "reasons": self.validation.reasons,
                }
            }
        })
    }

    pub fn frames_csv(&self) -> String {
        let mut out = String::from(
            "frame_idx,elapsed_ms,frame_time_ms,app_render_ms,compositor_ms,dropped,reprojected,motion_smoothing,target_refresh_hz,frame_budget_ms,actual_width,actual_height,render_scale_pct,pose_yaw_deg,pose_pitch_deg\n",
        );
        for frame in &self.frames {
            out.push_str(&format!(
                "{},{:.4},{:.4},{:.4},{:.4},{},{},{},{},{:.4},{},{},{:.1},{:.3},{:.3}\n",
                frame.frame_idx,
                frame.elapsed_ms,
                frame.frame_time_ms,
                frame.app_render_ms,
                frame.compositor_ms,
                if frame.dropped { 1 } else { 0 },
                if frame.reprojected { 1 } else { 0 },
                frame.motion_smoothing.as_str(),
                frame.target_refresh_hz,
                frame.frame_budget_ms,
                frame.actual_width,
                frame.actual_height,
                frame.render_scale_pct,
                frame.pose_yaw_deg,
                frame.pose_pitch_deg,
            ));
        }
        out
    }

    pub fn write_to_dir(&self, dir: &Path) -> std::io::Result<(PathBuf, PathBuf)> {
        std::fs::create_dir_all(dir)?;
        let manifest_path = dir.join(MANIFEST_FILE);
        let frames_path = dir.join(FRAMES_FILE);
        let manifest = serde_json::to_string_pretty(&self.manifest_json())
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::Other, err))?;
        std::fs::write(&manifest_path, format!("{manifest}\n"))?;
        std::fs::write(&frames_path, self.frames_csv())?;
        Ok((manifest_path, frames_path))
    }
}

#[derive(Clone, Debug)]
pub struct VrState {
    pub preset_selected: bool,
    pub target_refresh_hz: u32,
    pub resolution_index: usize,
    pub validation_opt_in: bool,
    pub probe: RuntimeProbe,
    /// The last preview, and what it was made for. The window is drawn many times a second.
    made: Option<(VrPreset, RuntimeProbe, bool, Rc<VrRun>)>,
}

impl Default for VrState {
    fn default() -> Self {
        Self::new()
    }
}

impl VrState {
    pub fn new() -> Self {
        let defaults = VrPreset::synthetic_default();
        let resolution_index = RESOLUTION_PRESETS
            .iter()
            .position(|resolution| *resolution == defaults.per_eye)
            .unwrap_or(2);
        Self {
            preset_selected: false,
            target_refresh_hz: defaults.target_refresh_hz,
            resolution_index,
            validation_opt_in: false,
            probe: cached_runtime_probe(),
            made: None,
        }
    }

    pub fn refresh_runtime(&mut self) {
        self.probe = detect_openxr_runtime();
    }

    pub fn preset(&self) -> VrPreset {
        let per_eye = RESOLUTION_PRESETS
            .get(self.resolution_index)
            .copied()
            .unwrap_or(RESOLUTION_PRESETS[2]);
        VrPreset {
            target_refresh_hz: if TARGET_REFRESH_RATES.contains(&self.target_refresh_hz) {
                self.target_refresh_hz
            } else {
                90
            },
            per_eye,
            render_scale_pct: 100.0,
        }
    }

    pub fn preview(&mut self) -> Rc<VrRun> {
        let (preset, opt_in) = (self.preset(), self.validation_opt_in);
        if let Some((_, _, _, run)) = self.made.as_ref().filter(|(p, r, o, _)| (p, r, *o) == (&preset, &self.probe, opt_in)) {
            return run.clone();
        }
        let run = Rc::new(synthetic_run(&preset, &self.probe, opt_in));
        self.made = Some((preset, self.probe.clone(), opt_in, run.clone()));
        run
    }
}

pub fn is_vr_kit_option(option: &str) -> bool {
    option.trim().eq_ignore_ascii_case("VR (OpenXR)")
}

fn average(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = values.fold((0.0, 0usize), |(sum, count), value| (sum + value, count + 1));
    if count == 0 { 0.0 } else { sum / count as f64 }
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

fn round6(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn values_of_the_registry_are_read_without_another_program() {
        assert!(machine_text(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "SystemRoot").is_some_and(|root| std::path::Path::new(&root).is_dir()));
        assert_eq!(machine_text(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "no such value"), None);
    }

    fn temp_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("meridian-vr-{name}-{}-{stamp}", std::process::id()))
    }

    #[test]
    fn synthetic_telemetry_has_headline_metrics_and_separate_output_names() {
        let probe = RuntimeProbe::synthetic();
        let preset = VrPreset::synthetic_default();
        let run = synthetic_run(&preset, &probe, true);
        assert_eq!(run.telemetry.target_refresh_hz, 90);
        assert_eq!(run.telemetry.frame_budget_ms, 11.1111);
        assert_eq!(run.telemetry.actual_width, 1832);
        assert_eq!(run.telemetry.actual_height, 1920);
        assert!(run.summary.avg_fps > 80.0, "{}", run.summary.avg_fps);
        assert!(run.summary.p99_frame_time_ms > 0.0);
        assert_eq!(run.summary.pct_on_time, 100.0);
        assert_eq!(run.summary.reprojection_drop_ratio, 0.0);
        assert_eq!(run.validation.status, "pass");
        let manifest = run.manifest_json();
        assert_eq!(manifest["schema"], "vr-openxr-v1");
        assert_eq!(manifest["frames_file"], "vr_frames.csv");
        assert_eq!(manifest["vr_openxr"]["telemetry"]["per_eye_resolution"]["eyes"], 2);
        assert_eq!(manifest["vr_openxr"]["telemetry"]["motion_smoothing"], "off");
        assert_eq!(manifest["vr_openxr"]["telemetry"]["head_pose"]["mode"], "scripted");
        let csv = run.frames_csv();
        assert!(csv.starts_with("frame_idx,elapsed_ms,frame_time_ms,app_render_ms,compositor_ms"));
        assert!(!csv.contains("qpc_ticks"));
    }

    #[test]
    fn synthetic_run_writes_manifest_and_vr_frames_without_frames_csv() {
        let dir = temp_dir("write");
        let run = synthetic_run(&VrPreset::synthetic_default(), &RuntimeProbe::synthetic(), false);
        let (manifest, frames) = run.write_to_dir(&dir).unwrap();
        assert_eq!(manifest.file_name().unwrap(), MANIFEST_FILE);
        assert_eq!(frames.file_name().unwrap(), FRAMES_FILE);
        assert!(manifest.is_file());
        assert!(frames.is_file());
        assert!(!dir.join("frames.csv").exists());
        assert!(!dir.join("result.json").exists());
        let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
        assert_eq!(parsed["schema"], SCHEMA);
        assert_eq!(parsed["vr_openxr"]["validation"]["status"], "not_checked");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn runtime_manifest_parser_reads_name_and_version() {
        let probe = parse_runtime_manifest(
            r#"{"file_format_version":"1.0.0","runtime":{"name":"Test OpenXR Runtime","version":"2.4.1","library_path":"test.dll"},"headset":"Test HMD"}"#,
            "test".to_string(),
        )
        .unwrap();
        assert!(probe.detected);
        assert_eq!(probe.name, "Test OpenXR Runtime");
        assert_eq!(probe.version, "2.4.1");
        assert_eq!(probe.headset, "Test HMD");
        assert_eq!(probe.label(), "Test OpenXR Runtime 2.4.1 / Test HMD");
        assert_eq!(parse_runtime_manifest("not json", "test".to_string()), None);
    }

    #[test]
    fn validation_is_opt_in_and_flags_smoothing_or_resolution_mismatch() {
        let preset = VrPreset::synthetic_default();
        let mut run = synthetic_run(&preset, &RuntimeProbe::synthetic(), false);
        assert_eq!(run.validation.status, "not_checked");
        assert!(!run.validation.checked);

        let skipped = validate_run(&run, &preset, false);
        assert_eq!(skipped.status, "not_checked");
        assert!(skipped.reasons.is_empty());

        run.telemetry.motion_smoothing = MotionSmoothingState::On;
        let failed = validate_run(&run, &preset, true);
        assert_eq!(failed.status, "fail");
        assert!(failed.reasons.iter().any(|reason| reason.contains("motion smoothing")));

        run.telemetry.motion_smoothing = MotionSmoothingState::Off;
        run.telemetry.actual_width = 1600;
        let mismatch = validate_run(&run, &preset, true);
        assert_eq!(mismatch.status, "fail");
        assert!(mismatch.reasons.iter().any(|reason| reason.contains("does not match selected preset")));
    }

    #[test]
    fn validation_flags_reprojection_frames() {
        let preset = VrPreset::synthetic_default();
        let mut run = synthetic_run(&preset, &RuntimeProbe::synthetic(), true);
        run.frames[3].reprojected = true;
        run.telemetry.reprojected_frames = 1;
        run.summary = summarize_frames(&run.frames, preset.frame_budget_ms());
        let validation = validate_run(&run, &preset, true);
        assert_eq!(validation.status, "fail");
        assert!(validation.reasons.iter().any(|reason| reason.contains("reprojection occurred")));
        assert!(run.summary.reprojection_drop_ratio > 0.0);
    }

    #[test]
    fn calculated_frames_are_called_synthetic_with_a_runtime_too() {
        let mut state = VrState::new();
        state.probe = RuntimeProbe { detected: true, name: "Test".into(), version: "1".into(), headset: "HMD".into(), source: "test".into() };
        let first = state.preview();
        let manifest = first.manifest_json();
        assert_eq!(manifest["vr_openxr"]["synthetic_fallback"], true);
        assert_eq!(manifest["vr_openxr"]["runtime"]["detected"], true);
        // The same run until something is chosen.
        assert!(Rc::ptr_eq(&first, &state.preview()));
        state.validation_opt_in = true;
        assert_eq!(state.preview().validation.status, "pass");
        state.target_refresh_hz = 120;
        assert_eq!(state.preview().frames.len(), 240);
    }

    #[test]
    fn preset_selection_keeps_default_and_accepts_vr_option() {
        let mut state = VrState::new();
        assert!(!state.preset_selected);
        state.target_refresh_hz = 120;
        state.resolution_index = 3;
        let preset = state.preset();
        assert_eq!(preset.target_refresh_hz, 120);
        assert_eq!(preset.per_eye.width, 2064);
        assert!((preset.frame_budget_ms() - 8.3333).abs() < 0.001);
        assert!(is_vr_kit_option("VR (OpenXR)"));
        assert!(!is_vr_kit_option("Freecam (Default)"));
    }
}

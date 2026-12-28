// SPDX-License-Identifier: GPL-3.0-only
//! `camera.json` and its atomic replacement.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

static TEMP_NONCE: AtomicU64 = AtomicU64::new(0);

/// Result written to `$MERIDIAN_OUT/camera.json`.
///
/// - `ok`: playback reached the route's last pose and gave the camera back.
/// - `reason`: empty on success; why it failed otherwise.
/// - `frames`: successfully placed frames while the flight was in `Phase::Route`.
/// - `duration_s`: route length on success; last route-second reached on failure.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CameraReport {
    pub ok: bool,
    pub reason: String,
    pub frames: u64,
    pub duration_s: f64,
}

impl CameraReport {
    pub fn success(frames: u64, duration_s: f64) -> Self {
        Self { ok: true, reason: String::new(), frames, duration_s: finite_duration(duration_s) }
    }

    pub fn failure(reason: impl Into<String>, frames: u64, duration_s: f64) -> Self {
        Self {
            ok: false,
            reason: reason.into(),
            frames,
            duration_s: finite_duration(duration_s),
        }
    }
}

fn finite_duration(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 { value } else { 0.0 }
}

/// Writes `camera.json` via a unique temporary file in the same folder and a rename.
///
/// A reader sees either the old complete file or the new complete file, never a torn JSON
/// document. The temporary file is removed if any step fails.
pub fn write_atomic(out_dir: &Path, report: &CameraReport) -> std::io::Result<()> {
    fs::create_dir_all(out_dir)?;
    let mut bytes = serde_json::to_vec(report).map_err(std::io::Error::other)?;
    bytes.push(b'\n');

    let pid = std::process::id();
    let (mut file, tmp) = loop {
        let nonce = TEMP_NONCE.fetch_add(1, Ordering::Relaxed);
        let candidate = out_dir.join(format!(".camera.json.tmp.{pid}.{nonce}"));
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(file) => break (file, candidate),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };

    let written = file.write_all(&bytes).and_then(|()| file.flush()).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp, out_dir.join("camera.json")) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

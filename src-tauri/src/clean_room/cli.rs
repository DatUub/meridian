//! Standalone `meridian-audit` shadow hook.
//!
//! After the legacy CLI prints JSON on stdout and its summary on stderr,
//! `MERIDIAN_CLEAN_ROOM_SHADOW=1` reuses the clean-room audit shadow format.
//! Legacy stdout, the readable summary, and the exit status stay unchanged.
//! New evaluation reads flight files and calls clean-room formatters only.
//!
//! LARP RTX `shader_opt=32767` (run
//! `freecam/20261229T100529Z-larp-rtx-439450-series-s`, warmup and measured
//! `game-stderr.txt`): NVIDIA Blackwell logged `shader_opt=32767 float_bits=0`
//! on the vendor-policy line. No `LARP_SHADER_OPT` / `LARP_HOST_FLOAT` appears
//! in that run folder. Available vodka-continued and tequila sources compute
//! the unset non-AMD default as `ALL | 256 | 512 | 16384` = 32767, which
//! includes host legacy multiply (`FAST_MUL_LEGACY`) and f32 fast-math
//! (`FAST_FP`). `float_bits=0` is the separate `LARP_HOST_FLOAT` default.
//! LARP RTX 0.5.0 in this workspace is binary-only, so bit identity with that
//! binary is inferred from the matching log line and those sources, not
//! proven from LARP RTX source. This note does not change legacy cut rules.

use super::shadow::{
    format_audit_diff, maybe_shadow_audit, read_frames_csv_beside, shadow_enabled, LegacyAuditView,
};
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const LOG_CAP: u64 = 16 * 1024 * 1024;

/// Both binaries keep legacy stdout and the original exit status.
pub fn audit_cli_main(args: Vec<String>) -> i32 {
    if !shadow_enabled() {
        return crate::integrity::audit_cli_main(args);
    }
    let code = crate::integrity::audit_cli_main(args.clone());
    if let Some(session) = CliSession::from_args(&args, code) {
        maybe_shadow_audit(&session.view(), &session.flight);
    }
    code
}

/// Privacy-safe shadow text for the standalone CLI, or `None` when there is
/// nothing to compare (help, bad arguments, or no receipt path).
pub fn cli_shadow_text(args: &[String], exit_code: i32) -> Option<String> {
    if exit_code == 4 || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return None;
    }
    let session = CliSession::from_args(args, exit_code)?;
    let frames_csv = read_frames_csv_beside(&session.flight);
    Some(format_audit_diff(&session.view(), frames_csv.as_deref()))
}

struct CliSession {
    flight: PathBuf,
    overall: String,
    finding_count: usize,
    manual_review: bool,
    crash_code: Option<String>,
    frames: u64,
    completed: bool,
    console: String,
    cold_log: String,
    measured_log: String,
    game_exit_code: Option<i64>,
    watchdog: bool,
}

impl CliSession {
    fn from_args(args: &[String], exit_code: i32) -> Option<Self> {
        let paths = CliPaths::parse(args)?;
        let flight = paths.flight_dir()?;
        let receipt = read_json(flight.join("gate_receipt.json"))
            .or_else(|| paths.receipt.as_ref().and_then(read_json))
            .or_else(|| paths.freecam.as_ref().and_then(read_json));
        let freecam = read_json(flight.join("freecam.json"))
            .or_else(|| paths.freecam.as_ref().and_then(read_json));
        let run = paths
            .run
            .as_ref()
            .and_then(read_json)
            .or_else(|| read_json(flight.join("measured/run/result.json")))
            .or_else(|| paths.result.as_ref().and_then(read_json));
        let overall = receipt
            .as_ref()
            .and_then(|doc| {
                doc.get("valid")
                    .and_then(Value::as_bool)
                    .map(|v| if v { "VALID" } else { "INVALID" })
                    .or_else(|| text_at(doc, &["status"]))
                    .or_else(|| text_at(doc, &["overall"]))
                    .or_else(|| text_at(doc, &["check", "overall"]))
            })
            .map(str::to_string)
            .unwrap_or_else(|| overall_from_exit(exit_code).to_string());
        let finding_count = receipt
            .as_ref()
            .and_then(|doc| {
                doc.get("findings")
                    .and_then(Value::as_array)
                    .or_else(|| doc.pointer("/check/findings").and_then(Value::as_array))
            })
            .map(Vec::len)
            .unwrap_or(0);
        let manual_review = receipt
            .as_ref()
            .and_then(|doc| doc.get("manualReviewRequired").and_then(Value::as_bool))
            .unwrap_or(false);
        let crash_code = freecam
            .as_ref()
            .and_then(|doc| text_at(doc, &["crash", "code"]))
            .map(str::to_string);
        let frames = freecam
            .as_ref()
            .and_then(|doc| u64_at(doc, &["measured", "frames"]))
            .or_else(|| run.as_ref().and_then(|doc| u64_at(doc, &["capture", "frames"])))
            .unwrap_or(0);
        let completed = freecam
            .as_ref()
            .and_then(|doc| {
                doc.get("complete")
                    .and_then(Value::as_bool)
                    .or_else(|| doc.pointer("/measured/complete").and_then(Value::as_bool))
            })
            .or_else(|| {
                receipt.as_ref().and_then(|doc| {
                    doc.get("runStatus")
                        .and_then(Value::as_str)
                        .map(|status| status.eq_ignore_ascii_case("COMPLETED"))
                })
            })
            .unwrap_or(false);
        let console = freecam
            .as_ref()
            .and_then(|doc| text_at(doc, &["console"]))
            .or_else(|| run.as_ref().and_then(|doc| text_at(doc, &["console"])))
            .or_else(|| receipt.as_ref().and_then(|doc| text_at(doc, &["console"])))
            .unwrap_or("")
            .to_string();
        let game_exit_code = freecam
            .as_ref()
            .and_then(|doc| i64_at(doc, &["measured", "game_exit_code"]))
            .or_else(|| run.as_ref().and_then(|doc| i64_at(doc, &["game_exit_code"])));
        let measured = {
            let pass = read_pass_log(&flight, "measured");
            if !pass.is_empty() {
                pass
            } else {
                let beside = read_beside_logs(
                    paths
                        .result
                        .as_deref()
                        .or(paths.run.as_deref())
                        .or(paths.freecam.as_deref()),
                    &flight,
                );
                if beside.is_empty() {
                    read_kit_logs(paths.fair.as_deref().or(paths.receipt.as_deref()), &flight)
                } else {
                    beside
                }
            }
        };
        Some(Self {
            cold_log: read_pass_log(&flight, "warmup"),
            measured_log: measured,
            flight,
            overall,
            finding_count,
            manual_review,
            crash_code,
            frames,
            completed,
            console,
            game_exit_code,
            watchdog: false,
        })
    }

    fn view(&self) -> LegacyAuditView<'_> {
        LegacyAuditView {
            overall: &self.overall,
            finding_count: self.finding_count,
            manual_review: self.manual_review,
            crash_code: self.crash_code.as_deref(),
            frames: self.frames,
            completed: self.completed,
            console: &self.console,
            cold_log: &self.cold_log,
            measured_log: &self.measured_log,
            game_exit_code: self.game_exit_code,
            watchdog: self.watchdog,
        }
    }
}

/// Logged `shader_opt=` value from a game log. Used by focused tests; the
/// shadow block itself stays the shared audit format.
pub(super) fn logged_shader_opt(log: &str) -> Option<u32> {
    let needle = "shader_opt=";
    for line in log.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(at) = lower.find(needle) else {
            continue;
        };
        let rest = &line[at + needle.len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(value) = digits.parse() {
            return Some(value);
        }
    }
    None
}

struct CliPaths {
    result: Option<PathBuf>,
    frames: Option<PathBuf>,
    freecam: Option<PathBuf>,
    run: Option<PathBuf>,
    receipt: Option<PathBuf>,
    fair: Option<PathBuf>,
}

impl CliPaths {
    fn parse(args: &[String]) -> Option<Self> {
        let mut paths = Self {
            result: None,
            frames: None,
            freecam: None,
            run: None,
            receipt: None,
            fair: None,
        };
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            if arg == "--json" {
                continue;
            }
            let slot = match arg.as_str() {
                "--result" => &mut paths.result,
                "--frames" => &mut paths.frames,
                "--freecam" => &mut paths.freecam,
                "--run" => &mut paths.run,
                "--receipt" => &mut paths.receipt,
                "--fair" => &mut paths.fair,
                _ => return None,
            };
            let value = iter.next()?.trim();
            if value.is_empty() {
                return None;
            }
            *slot = Some(PathBuf::from(value));
        }
        if paths.result.is_none()
            && paths.freecam.is_none()
            && paths.run.is_none()
            && paths.receipt.is_none()
            && paths.fair.is_none()
        {
            return None;
        }
        Some(paths)
    }

    fn flight_dir(&self) -> Option<PathBuf> {
        for path in [
            self.freecam.as_deref(),
            self.receipt.as_deref(),
            self.fair.as_deref(),
            self.run.as_deref(),
            self.result.as_deref(),
            self.frames.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(dir) = find_flight_dir(path) {
                return Some(dir);
            }
        }
        None
    }
}

fn find_flight_dir(path: &Path) -> Option<PathBuf> {
    let mut current = if path.is_dir() {
        Some(path.to_path_buf())
    } else {
        path.parent().map(Path::to_path_buf)
    };
    for _ in 0..5 {
        let dir = current?;
        if dir.join("freecam.json").is_file()
            || dir.join("gate_receipt.json").is_file()
            || dir.join("warmup").is_dir()
            || dir.join("measured").is_dir()
            || dir.join("fair.json").is_file()
        {
            return Some(dir);
        }
        current = dir.parent().map(Path::to_path_buf);
    }
    path.parent().map(Path::to_path_buf)
}

fn read_pass_log(flight: &Path, pass: &str) -> String {
    let run = flight.join(pass).join("run");
    let mut text = String::new();
    for name in [
        "game-stdout.txt",
        "game-stderr.txt",
        "game.log",
        "game.err.log",
    ] {
        if let Some(chunk) = read_capped(&run.join(name)) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&chunk);
        }
    }
    text
}

fn read_beside_logs(anchor: Option<&Path>, flight: &Path) -> String {
    let dir = anchor
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| flight.to_path_buf());
    let mut text = String::new();
    for name in [
        "game-stdout.txt",
        "game-stderr.txt",
        "game.log",
        "game.err.log",
    ] {
        if let Some(chunk) = read_capped(&dir.join(name)).or_else(|| read_capped(&flight.join(name)))
        {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&chunk);
        }
    }
    text
}

fn read_kit_logs(anchor: Option<&Path>, flight: &Path) -> String {
    let dir = anchor
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| flight.to_path_buf());
    let mut text = String::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return text;
    };
    let mut names: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    names.sort();
    for path in names {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.ends_with(".game.log")
            || name.ends_with(".game.err.log")
            || name == "game-stderr.txt"
        {
            if let Some(chunk) = read_capped(&path) {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&chunk);
            }
        }
    }
    text
}

fn read_capped(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(LOG_CAP).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn read_json(path: impl AsRef<Path>) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn text_at<'a>(doc: &'a Value, keys: &[&str]) -> Option<&'a str> {
    let mut cur = doc;
    for key in keys {
        cur = cur.get(*key)?;
    }
    cur.as_str()
}

fn u64_at(doc: &Value, keys: &[&str]) -> Option<u64> {
    let mut cur = doc;
    for key in keys {
        cur = cur.get(*key)?;
    }
    cur.as_u64()
}

fn i64_at(doc: &Value, keys: &[&str]) -> Option<i64> {
    let mut cur = doc;
    for key in keys {
        cur = cur.get(*key)?;
    }
    cur.as_i64()
}

fn overall_from_exit(code: i32) -> &'static str {
    match code {
        0 => "VALID",
        _ => "INVALID",
    }
}

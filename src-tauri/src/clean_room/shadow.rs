//! Opt-in shadow comparison against the live legacy preflight and audit paths.
//!
//! `MERIDIAN_CLEAN_ROOM_SHADOW=1` runs clean-room checks beside the legacy
//! result and writes a privacy-safe side-by-side report to stderr. Legacy
//! findings, receipts, `frames.csv`, and verdicts stay authoritative.

use super::capability::{CapabilityProbe, ShadowLiveProbe};
use super::capture::inspect_frames_csv;
use super::crash::{classify_run, scrub_pii, CrashClass, RunObservation};
use super::preflight::{
    inspect_image_header, run_preflight_with_probe, Finding, FindingLevel, IoBudget, PreflightReport,
    TestProfile, TitleIdentity,
};
use super::receipt::{check_kv_baseline, complete_receipt_from_logs, BaselineVerdict};
use super::topology::{observe_flight_topology, observe_shadow_topology};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

pub const SHADOW_ENV: &str = "MERIDIAN_CLEAN_ROOM_SHADOW";

#[derive(Debug, Clone, Copy)]
pub struct LegacyFindingView<'a> {
    pub code: &'a str,
    pub block: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct LegacyAuditView<'a> {
    pub overall: &'a str,
    pub finding_count: usize,
    pub manual_review: bool,
    pub crash_code: Option<&'a str>,
    pub frames: u64,
    pub completed: bool,
    pub console: &'a str,
    pub cold_log: &'a str,
    pub measured_log: &'a str,
    pub game_exit_code: Option<i64>,
    pub watchdog: bool,
}

pub fn shadow_enabled() -> bool {
    shadow_enabled_value(std::env::var(SHADOW_ENV).ok().as_deref())
}

pub fn shadow_enabled_value(value: Option<&str>) -> bool {
    value == Some("1")
}

pub fn maybe_shadow_preflight(
    build_exe: &Path,
    game_exe: &Path,
    legacy: &[LegacyFindingView<'_>],
) {
    if !shadow_enabled() {
        return;
    }
    let report = run_shadow_preflight(build_exe, game_exe, &ShadowLiveProbe);
    emit_stderr(&format_preflight_diff(legacy, &report));
}

pub fn maybe_shadow_crash(
    log: &str,
    game_exit_code: Option<i64>,
    watchdog: bool,
    frames_csv: Option<&str>,
    frames_were_shown: bool,
    legacy_crash_code: Option<&str>,
) {
    if !shadow_enabled() {
        return;
    }
    emit_stderr(&format_crash_diff(
        log,
        game_exit_code,
        watchdog,
        frames_csv,
        frames_were_shown,
        legacy_crash_code,
    ));
}

pub fn maybe_shadow_audit(view: &LegacyAuditView<'_>, flight: &Path) {
    if !shadow_enabled() {
        return;
    }
    let frames_csv = read_frames_csv_beside(flight);
    let mut text = format_audit_diff(view, frames_csv.as_deref());
    text.push_str(&flight_topology_line(flight));
    emit_stderr(&text);
}

pub fn run_shadow_preflight(
    build_exe: &Path,
    game_exe: &Path,
    probe: &dyn CapabilityProbe,
) -> PreflightReport {
    let budget = IoBudget::default();
    let mut extra = Vec::new();
    let _starter_header = title_from_exe(build_exe, &budget, &mut extra);
    let game_title = title_from_exe(game_exe, &budget, &mut extra);
    let same_file = files_match(build_exe, game_exe);
    let topology = observe_shadow_topology(build_exe, game_exe, game_title, same_file, &budget);
    let env: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let mut report = run_preflight_with_probe(
        topology.started_pid,
        &topology.tree,
        &env,
        &shadow_profile(""),
        None,
        probe,
        false,
        &budget,
    );
    report.topology = topology.source;
    report.findings.splice(0..0, extra);
    report
}

pub fn format_preflight_diff(
    legacy: &[LegacyFindingView<'_>],
    report: &PreflightReport,
) -> String {
    let legacy_block = legacy.iter().any(|finding| finding.block);
    let clean_block = report.blocked();
    let mut legacy_codes: Vec<&str> = legacy.iter().map(|finding| finding.code).collect();
    legacy_codes.sort_unstable();
    legacy_codes.dedup();
    let mut clean_codes: Vec<&str> = report.findings.iter().map(|finding| finding.code).collect();
    clean_codes.sort_unstable();
    clean_codes.dedup();
    let legacy_only = codes_only(&legacy_codes, &clean_codes);
    let clean_only = codes_only(&clean_codes, &legacy_codes);
    let holds = report
        .findings
        .iter()
        .filter(|finding| finding.level == FindingLevel::Hold)
        .count();
    let warns = report
        .findings
        .iter()
        .filter(|finding| finding.level == FindingLevel::Warn)
        .count();
    let provenance = report
        .capability
        .as_ref()
        .map(|snapshot| format!("{:?}", snapshot.provenance.source))
        .unwrap_or_else(|| "none".into());
    privacy_safe(&format!(
        "clean-room-shadow preflight: topology={} game_pid={}\n  \
         legacy: block={legacy_block} codes={}\n  \
         clean_room: block={clean_block} holds={holds} warns={warns} codes={} capability={provenance}\n  \
         diff: outcome_agree={} legacy_only={} clean_room_only={}\n",
        report.topology.label(),
        report
            .game_pid
            .map(|pid| pid.to_string())
            .unwrap_or_else(|| "none".into()),
        join_codes(&legacy_codes),
        join_codes(&clean_codes),
        legacy_block == clean_block,
        join_codes(&legacy_only),
        join_codes(&clean_only),
    ))
}

pub fn format_crash_diff(
    log: &str,
    game_exit_code: Option<i64>,
    watchdog: bool,
    frames_csv: Option<&str>,
    frames_were_shown: bool,
    legacy_crash_code: Option<&str>,
) -> String {
    let clean = classify_run(&RunObservation {
        log,
        frames_csv,
        frames_were_shown,
        game_exit_code,
        runner_exit_code: None,
        watchdog_fired: watchdog,
        shader_prep_stuck: false,
        hook_named: false,
    });
    let frames = inspect_frames_csv(frames_csv, frames_were_shown);
    let legacy_crashed = legacy_crash_code.is_some();
    let clean_crashed = !matches!(clean.class, CrashClass::None | CrashClass::HarnessStop);
    privacy_safe(&format!(
        "clean-room-shadow crash:\n  \
         legacy: crash={}\n  \
         clean_room: class={} source={:?} confidence={} not_judged={} frames={} anomalies={}\n  \
         diff: crash_agree={}\n",
        legacy_crash_code.unwrap_or("none"),
        crash_class_name(clean.class),
        clean.match_source,
        clean.confidence,
        clean.not_judged,
        frames.frames,
        frames.anomalies.len(),
        legacy_crashed == clean_crashed,
    ))
}

#[derive(Default)]
struct DrawReadings {
    count: usize,
    sum: f64,
}

impl DrawReadings {
    fn summary(&self) -> String {
        if self.count == 0 {
            return "0 avg=unknown".into();
        }
        format!("{} avg={:.4}", self.count, self.sum / self.count as f64)
    }
}

// Descriptive settings never supply evidence to check_kv_baseline.
fn telemetry_summary(warmup: &str, measured: &str, partial: bool) -> String {
    use regex::Regex;
    use std::sync::OnceLock;
    static FIELDS: OnceLock<Regex> = OnceLock::new();
    let fields = FIELDS.get_or_init(|| Regex::new(concat!(
        r"(?im)\bdropped per frame:\s*([0-9]*\.?[0-9]+)\s+without a host pipeline\b",
        r"|\bfeatures=\[(series_[sx])(?:,|\])",
        r"|^(?:resolution[^\n]*?output size this run:|ui layout\s+output)\s+([0-9]+x[0-9]+)",
        r"|\bupscaler=([a-z0-9_(). -]{1,48})(?:,|\s*$|\s+\w+=)"
    )).unwrap());
    let mut warm = DrawReadings::default();
    let mut run = DrawReadings::default();
    let (mut profile, mut output, mut upscaler) = ("unknown", "unknown", "unknown");
    let mut override_value = "unknown";
    for (log, stats) in [(warmup, &mut warm), (measured, &mut run)] {
        for caps in fields.captures_iter(log) {
            if let Some(value) = caps.get(1) {
                if let Ok(n) = value.as_str().parse::<f64>() {
                    if n.is_finite() {
                        stats.count += 1;
                        stats.sum += n;
                    }
                }
            } else if let Some(value) = caps.get(2) {
                profile = value.as_str();
            } else if let Some(value) = caps.get(3) {
                output = value.as_str();
            } else if let Some(value) = caps.get(4) {
                let setting = value.as_str().trim();
                if let Some(value) = setting.strip_suffix(" (LARP_UPSCALER)") {
                    override_value = value;
                } else {
                    upscaler = setting;
                }
            }
        }
    }
    let all = DrawReadings { count: warm.count + run.count, sum: warm.sum + run.sum };
    let mut text = format!("dropped_draws: warmup_count={} measured_count={} combined_count={}",
        warm.summary(), run.summary(), all.summary());
    if partial {
        text.push_str(&format!("\n  partial: profile={profile} output={output} upscaler={upscaler:?} upscaler_override={override_value:?}"));
    }
    text
}

/// Match an applied replacement event, not configuration or a folder scan.
fn shader_replaced(log: &str) -> bool {
    use regex::Regex;
    use std::sync::OnceLock;
    static EVENT: OnceLock<Regex> = OnceLock::new();
    let event = EVENT.get_or_init(|| {
        Regex::new(r#"(?i)(?:^|:\s*)shader\s+replaced(?:\s*$|\s+[a-z_]\w*="?[^"\s]+)"#).unwrap()
    });
    log.lines().any(|line| event.is_match(line.trim()))
}

pub fn format_audit_diff(view: &LegacyAuditView<'_>, frames_csv: Option<&str>) -> String {
    use regex::Regex;
    use std::sync::OnceLock;
    static ANSI: OnceLock<Regex> = OnceLock::new();
    let ansi = ANSI.get_or_init(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").unwrap());
    let warm = ansi.replace_all(view.cold_log, "");
    let measured = ansi.replace_all(view.measured_log, "");
    let view = LegacyAuditView { cold_log: &warm, measured_log: &measured, ..*view };
    // Complete receipts need both internal and output. Output-only telemetry stays absent.
    let parsed = complete_receipt_from_logs(view.measured_log, view.cold_log);
    let telemetry = telemetry_summary(view.cold_log, view.measured_log, parsed.is_none());
    let baseline = check_kv_baseline(view.console, parsed.as_ref());
    let frames_were_shown = view.frames > 0 || view.completed;
    let crash = classify_run(&RunObservation {
        log: view.measured_log,
        frames_csv,
        frames_were_shown,
        game_exit_code: view.game_exit_code,
        runner_exit_code: None,
        watchdog_fired: view.watchdog,
        shader_prep_stuck: false,
        hook_named: false,
    });
    let frames = inspect_frames_csv(frames_csv, frames_were_shown);
    use super::gates::GateVerdict;
    let g2 = super::rt::evaluate(&warm, &measured);
    let g3 = super::sync::evaluate(&measured, view.completed, view.frames);
    let g4 = super::mesh::evaluate(&warm, &measured);
    let gates = [g2, g3, g4];
    let clean_hold = gates.contains(&GateVerdict::Hold) || !view.completed || view.watchdog || matches!(baseline, BaselineVerdict::Hold)
        || !frames.anomalies.is_empty()
        || matches!(crash.class, CrashClass::HarnessOrIo);
    let g1b_failed = shader_replaced(view.measured_log) || shader_replaced(view.cold_log);
    let clean_fail = g1b_failed || gates.contains(&GateVerdict::Fail) || matches!(baseline, BaselineVerdict::Fail)
        || (!matches!(crash.class, CrashClass::None | CrashClass::HarnessStop) && !matches!(crash.class, CrashClass::HarnessOrIo));
    let clean_overall = if clean_fail {
        "FAIL"
    } else if clean_hold {
        "HOLD"
    } else {
        "PASS"
    };
    privacy_safe(&format!(
        "clean-room-shadow audit:\n  \
         legacy: overall={} findings={} manual_review={} crash={} frames={} completed={}\n  \
         clean_room: overall={} baseline={} class={} confidence={} frames_csv={} anomalies={} receipt={} g1b={} g2={} g3={} g4={}\n  {telemetry}\n  \
         diff: overall_agree={} crash_agree={}\n",
        view.overall,
        view.finding_count,
        view.manual_review,
        view.crash_code.unwrap_or("none"),
        view.frames,
        view.completed,
        clean_overall,
        baseline_name(baseline),
        crash_class_name(crash.class),
        crash.confidence,
        if frames_csv.is_some() { "present" } else { "absent" },
        frames.anomalies.len(),
        if parsed.is_some() { "present" } else { "absent" },
        if g1b_failed { "fail" } else { "no_evidence" },
        g2.label(), g3.label(), g4.label(),
        view.overall.eq_ignore_ascii_case(clean_overall)
            || (view.overall.eq_ignore_ascii_case("REJECT") && clean_fail)
            || (view.overall.eq_ignore_ascii_case("HOLD") && clean_hold && !clean_fail),
        view.crash_code.is_some()
            == !matches!(crash.class, CrashClass::None | CrashClass::HarnessStop),
    ))
}

pub fn read_frames_csv_beside(flight: &Path) -> Option<String> {
    for rel in [
        "measured/run/frames.csv",
        "measured/frames.csv",
        "frames.csv",
    ] {
        let path = flight.join(rel);
        if path.is_file() {
            if let Ok(text) = fs::read_to_string(&path) {
                return Some(text);
            }
        }
    }
    None
}

pub fn privacy_safe(text: &str) -> String {
    let mut out = scrub_pii(text);
    out = redact_windows_paths(&out);
    out = redact_unix_paths(&out);
    redact_secret_assignments(&out)
}

fn redact_secret_assignments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_alphanumeric() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let key: String = chars[start..i].iter().collect();
            if i < chars.len() && chars[i] == '=' {
                let key_upper = key.to_ascii_uppercase();
                if key_upper.contains("TOKEN")
                    || key_upper.contains("SECRET")
                    || key_upper.contains("PASSWORD")
                {
                    out.push_str(&key);
                    out.push_str("=<redacted>");
                    i += 1;
                    while i < chars.len() && !chars[i].is_whitespace() {
                        i += 1;
                    }
                    continue;
                }
            }
            out.push_str(&key);
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn shadow_profile(console: &str) -> TestProfile {
    TestProfile {
        console: console.into(),
        fps_cap: 60,
        allowed_keys: vec!["MERIDIAN_CACHE".into(), "MERIDIAN_DATA".into()],
        workload_keys: vec![
            "RESOLUTION".into(),
            "UPSCALER".into(),
            "FRAME_GENERATION".into(),
            "SHADER_REPLACE".into(),
        ],
        owned_prefixes: vec!["MERIDIAN_".into()],
    }
}

fn title_from_exe(path: &Path, budget: &IoBudget, extra: &mut Vec<Finding>) -> Option<TitleIdentity> {
    if !path.is_file() {
        extra.push(Finding {
            code: "image_missing",
            level: FindingLevel::Hold,
            detail: "chosen image is missing".into(),
        });
        return None;
    }
    match read_header(path, budget) {
        Ok(bytes) => match inspect_image_header(&bytes) {
            Ok(header) => Some(TitleIdentity {
                module_hash: format!("{:x}", Sha256::digest(&bytes)),
                pe_timestamp: header.timestamp.unwrap_or(0),
                image_size: header.image_size.unwrap_or(bytes.len() as u32),
            }),
            Err(finding) => {
                extra.push(finding);
                None
            }
        },
        Err(finding) => {
            extra.push(finding);
            None
        }
    }
}

fn read_header(path: &Path, budget: &IoBudget) -> Result<Vec<u8>, Finding> {
    let mut file = fs::File::open(path).map_err(|_| Finding {
        code: "unread_image",
        level: FindingLevel::Hold,
        detail: "image could not be opened".into(),
    })?;
    let cap = budget.per_file_bytes.max(1);
    let mut buf = vec![0u8; cap];
    let read = file.read(&mut buf).map_err(|_| Finding {
        code: "unread_image",
        level: FindingLevel::Hold,
        detail: "image header could not be read".into(),
    })?;
    buf.truncate(read);
    Ok(buf)
}

fn files_match(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(a), Ok(b)) => a == b,
        _ => left == right && left.is_file(),
    }
}

fn crash_class_name(class: CrashClass) -> &'static str {
    match class {
        CrashClass::None => "none",
        CrashClass::ResourceExhaustion => "resource_exhaustion",
        CrashClass::ShaderOrPipeline => "shader_or_pipeline",
        CrashClass::DeviceOrDriverLoss => "device_or_driver_loss",
        CrashClass::ContentHookOrMod => "content_hook_or_mod",
        CrashClass::HarnessOrIo => "harness_or_io",
        CrashClass::Unclassified => "unclassified",
        CrashClass::HarnessStop => "harness_stop",
    }
}

fn baseline_name(verdict: BaselineVerdict) -> &'static str {
    match verdict {
        BaselineVerdict::Pass => "pass",
        BaselineVerdict::Hold => "hold",
        BaselineVerdict::Fail => "fail",
    }
}

fn codes_only<'a>(left: &[&'a str], right: &[&str]) -> Vec<&'a str> {
    left.iter()
        .copied()
        .filter(|code| !right.contains(code))
        .collect()
}

fn join_codes(codes: &[&str]) -> String {
    if codes.is_empty() {
        "none".into()
    } else {
        codes.join(",")
    }
}

fn redact_windows_paths(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let drive = i + 2 < chars.len()
            && chars[i].is_ascii_alphabetic()
            && chars[i + 1] == ':'
            && (chars[i + 2] == '\\' || chars[i + 2] == '/');
        let unc = i + 1 < chars.len() && chars[i] == '\\' && chars[i + 1] == '\\';
        if drive || unc {
            out.push_str("<path>");
            i += if drive { 3 } else { 2 };
            while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '"' && chars[i] != '\''
            {
                i += 1;
            }
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn redact_unix_paths(text: &str) -> String {
    let mut out = String::new();
    for (index, part) in text.split('/').enumerate() {
        if index == 0 {
            out.push_str(part);
            continue;
        }
        let previous_is_path = out.ends_with("<path>")
            || out.ends_with("<user>")
            || out.ends_with("home")
            || out.ends_with("Users");
        if previous_is_path || part.starts_with("home") || part.starts_with("Users") {
            if !out.ends_with("<path>") {
                if !out.ends_with('/') && !out.is_empty() && !out.ends_with(' ') {
                    out.push('/');
                }
                out.push_str("<path>");
            }
        } else {
            out.push('/');
            out.push_str(part);
        }
    }
    out
}

fn flight_topology_line(flight: &Path) -> String {
    let budget = IoBudget::default();
    match observe_flight_topology(flight, None, &budget) {
        Some(observed) => privacy_safe(&format!(
            "clean-room-shadow topology: topology={} started_pid={} game_pid={}\n",
            observed.source.label(),
            observed.started_pid,
            observed
                .game_pid
                .map(|pid| pid.to_string())
                .unwrap_or_else(|| "none".into()),
        )),
        None => "clean-room-shadow topology: topology=inferred\n".into(),
    }
}

fn emit_stderr(text: &str) {
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(text.as_bytes());
    let _ = err.flush();
}

//! Provenance-tagged GPU/API capability snapshots and the live-probe boundary.
//!
//! Live D3D12, Vulkan, and OpenXR device creation stays behind this trait.
//! The crate does not link those APIs.

use super::preflight::{Finding, FindingLevel, IoBudget};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySource {
    LiveProbe,
    RecordedFixture,
    ManualOverride,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityProvenance {
    pub source: CapabilitySource,
    pub captured_at_unix_ms: u64,
    pub adapter_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilitySnapshot {
    pub os: String,
    pub gpu_vendor: Option<String>,
    pub gpu_device: Option<String>,
    pub driver_version: Option<String>,
    pub d3d12: Option<bool>,
    pub vulkan: Option<bool>,
    pub openxr: Option<bool>,
    pub capture_tool_present: bool,
    pub provenance: CapabilityProvenance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeHold {
    pub code: &'static str,
    pub detail: String,
}

impl ProbeHold {
    pub fn into_finding(self) -> Finding {
        Finding {
            code: self.code,
            level: FindingLevel::Hold,
            detail: self.detail,
        }
    }
}

pub trait CapabilityProbe {
    fn probe(&self, budget: &IoBudget) -> Result<CapabilitySnapshot, ProbeHold>;
}

/// In-memory probe for tests and callers that already hold a snapshot.
/// A stored snapshot is never returned as live telemetry.
pub struct SnapshotProbe {
    snapshot: CapabilitySnapshot,
}

impl SnapshotProbe {
    pub fn new(mut snapshot: CapabilitySnapshot) -> Self {
        if snapshot.provenance.source == CapabilitySource::LiveProbe {
            snapshot.provenance.source = CapabilitySource::RecordedFixture;
        }
        Self { snapshot }
    }
}

impl CapabilityProbe for SnapshotProbe {
    fn probe(&self, budget: &IoBudget) -> Result<CapabilitySnapshot, ProbeHold> {
        if budget.wall_clock.is_zero() {
            return Err(ProbeHold {
                code: "probe_timeout",
                detail: "capability probe timed out".into(),
            });
        }
        Ok(self.snapshot.clone())
    }
}

/// Shadow probe: a genuine supplied live result, otherwise the unlinked hold.
pub struct ShadowLiveProbe;

impl CapabilityProbe for ShadowLiveProbe {
    fn probe(&self, budget: &IoBudget) -> Result<CapabilitySnapshot, ProbeHold> {
        load_shadow_capability(budget)
    }
}

/// Boundary stub for a future live adapter. It does not create GPU devices.
pub struct UnlinkedLiveProbe;

impl CapabilityProbe for UnlinkedLiveProbe {
    fn probe(&self, _budget: &IoBudget) -> Result<CapabilitySnapshot, ProbeHold> {
        Err(ProbeHold {
            code: "live_probe_unlinked",
            detail: "live GPU/API probe is not linked in this crate".into(),
        })
    }
}

pub const LIVE_CAPABILITY_ENV: &str = "MERIDIAN_CLEAN_ROOM_LIVE_CAPABILITY";
const LIVE_FRESHNESS: Duration = Duration::from_secs(60);

/// Holds a caller-supplied live snapshot. The crate still does not create GPU devices.
pub struct SuppliedLiveProbe {
    snapshot: CapabilitySnapshot,
}

impl SuppliedLiveProbe {
    pub fn accept(snapshot: CapabilitySnapshot, max_age: Duration) -> Result<Self, ProbeHold> {
        genuine_fresh_live(&snapshot, max_age)?;
        Ok(Self { snapshot })
    }

    pub fn from_supplied_text(text: &str, max_age: Duration) -> Result<Self, ProbeHold> {
        let snapshot = parse_supplied_live_snapshot(text)?;
        Self::accept(snapshot, max_age)
    }
}

impl CapabilityProbe for SuppliedLiveProbe {
    fn probe(&self, budget: &IoBudget) -> Result<CapabilitySnapshot, ProbeHold> {
        if budget.wall_clock.is_zero() {
            return Err(ProbeHold {
                code: "probe_timeout",
                detail: "capability probe timed out".into(),
            });
        }
        genuine_fresh_live(&self.snapshot, LIVE_FRESHNESS)?;
        Ok(self.snapshot.clone())
    }
}

/// Use a supplied live result when it is genuine and fresh; otherwise keep the unlinked hold.
pub fn probe_supplied_or_unlinked(
    supplied: Option<&str>,
    budget: &IoBudget,
) -> Result<CapabilitySnapshot, ProbeHold> {
    match supplied.and_then(load_supplied_text) {
        Some(text) => match SuppliedLiveProbe::from_supplied_text(&text, LIVE_FRESHNESS) {
            Ok(probe) => probe.probe(budget),
            Err(_) => UnlinkedLiveProbe.probe(budget),
        },
        None => UnlinkedLiveProbe.probe(budget),
    }
}

pub fn load_shadow_capability(budget: &IoBudget) -> Result<CapabilitySnapshot, ProbeHold> {
    let supplied = std::env::var(LIVE_CAPABILITY_ENV).ok();
    probe_supplied_or_unlinked(supplied.as_deref(), budget)
}

fn load_supplied_text(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') {
        return Some(trimmed.to_string());
    }
    std::fs::read_to_string(trimmed).ok()
}

pub fn parse_supplied_live_snapshot(text: &str) -> Result<CapabilitySnapshot, ProbeHold> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| ProbeHold {
        code: "live_probe_unlinked",
        detail: "supplied capability result is not valid JSON".into(),
    })?;
    let source = json_source(&value).ok_or_else(|| ProbeHold {
        code: "live_probe_unlinked",
        detail: "supplied capability result has no live source".into(),
    })?;
    if source != CapabilitySource::LiveProbe {
        return Err(ProbeHold {
            code: "live_probe_unlinked",
            detail: "supplied capability result is not live telemetry".into(),
        });
    }
    let captured_at = json_u64(&value, "captured_at_unix_ms")
        .or_else(|| {
            value
                .get("provenance")
                .and_then(|item| json_u64(item, "captured_at_unix_ms"))
        })
        .unwrap_or(0);
    let adapter_id = json_string(&value, "adapter_id").or_else(|| {
        value
            .get("provenance")
            .and_then(|item| json_string(item, "adapter_id"))
    });
    Ok(CapabilitySnapshot {
        os: json_string(&value, "os").unwrap_or_else(|| {
            format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
        }),
        gpu_vendor: json_string(&value, "gpu_vendor"),
        gpu_device: json_string(&value, "gpu_device"),
        driver_version: json_string(&value, "driver_version"),
        d3d12: json_bool(&value, "d3d12"),
        vulkan: json_bool(&value, "vulkan"),
        openxr: json_bool(&value, "openxr"),
        capture_tool_present: json_bool(&value, "capture_tool_present").unwrap_or(true),
        provenance: CapabilityProvenance {
            source: CapabilitySource::LiveProbe,
            captured_at_unix_ms: captured_at,
            adapter_id,
        },
    })
}

pub fn genuine_fresh_live(
    snapshot: &CapabilitySnapshot,
    max_age: Duration,
) -> Result<(), ProbeHold> {
    if snapshot.provenance.source != CapabilitySource::LiveProbe {
        return Err(ProbeHold {
            code: "live_probe_unlinked",
            detail: "supplied capability result is not live telemetry".into(),
        });
    }
    if snapshot.provenance.captured_at_unix_ms == 0 {
        return Err(ProbeHold {
            code: "live_probe_unlinked",
            detail: "supplied live result has no capture timestamp".into(),
        });
    }
    let age_ms = now_unix_ms().saturating_sub(snapshot.provenance.captured_at_unix_ms);
    if Duration::from_millis(age_ms) > max_age {
        return Err(ProbeHold {
            code: "live_probe_unlinked",
            detail: "supplied live result is older than the freshness window".into(),
        });
    }
    if !has_gpu_observation(snapshot) {
        return Err(ProbeHold {
            code: "live_probe_unlinked",
            detail: "supplied live result has no GPU or API observation".into(),
        });
    }
    Ok(())
}

fn has_gpu_observation(snapshot: &CapabilitySnapshot) -> bool {
    snapshot.gpu_vendor.is_some()
        || snapshot.gpu_device.is_some()
        || snapshot.driver_version.is_some()
        || snapshot.d3d12.is_some()
        || snapshot.vulkan.is_some()
        || snapshot.openxr.is_some()
        || snapshot.provenance.adapter_id.is_some()
}

fn json_source(value: &serde_json::Value) -> Option<CapabilitySource> {
    let raw = json_string(value, "source").or_else(|| {
        value
            .get("provenance")
            .and_then(|item| json_string(item, "source"))
    })?;
    match raw.to_ascii_lowercase().as_str() {
        "live_probe" | "liveprobe" | "live" => Some(CapabilitySource::LiveProbe),
        "recorded_fixture" | "recordedfixture" | "fixture" => Some(CapabilitySource::RecordedFixture),
        "manual_override" | "manualoverride" | "manual" => Some(CapabilitySource::ManualOverride),
        _ => None,
    }
}

fn json_string(value: &serde_json::Value, key: &str) -> Option<String> {
    value.get(key).and_then(|item| item.as_str()).map(str::to_string)
}

fn json_u64(value: &serde_json::Value, key: &str) -> Option<u64> {
    value.get(key).and_then(|item| item.as_u64())
}

fn json_bool(value: &serde_json::Value, key: &str) -> Option<bool> {
    value.get(key).and_then(|item| item.as_bool())
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::from_secs(0))
        .as_millis() as u64
}

pub fn fixture_provenance(adapter_id: Option<String>) -> CapabilityProvenance {
    CapabilityProvenance {
        source: CapabilitySource::RecordedFixture,
        captured_at_unix_ms: now_unix_ms(),
        adapter_id,
    }
}

pub fn is_live_telemetry(snapshot: &CapabilitySnapshot) -> bool {
    snapshot.provenance.source == CapabilitySource::LiveProbe
}

pub fn capability_findings(
    snapshot: &CapabilitySnapshot,
    require_live: bool,
    max_age: Duration,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    if snapshot.provenance.captured_at_unix_ms == 0 {
        findings.push(Finding {
            code: "capability_timestamp_missing",
            level: FindingLevel::Hold,
            detail: "capability snapshot has no capture timestamp".into(),
        });
    } else {
        let age_ms = now_unix_ms().saturating_sub(snapshot.provenance.captured_at_unix_ms);
        if Duration::from_millis(age_ms) > max_age {
            findings.push(Finding {
                code: "capability_stale",
                level: FindingLevel::Hold,
                detail: format!(
                    "capability snapshot from {:?} is older than the probe budget",
                    snapshot.provenance.source
                ),
            });
        }
    }
    if require_live && !is_live_telemetry(snapshot) {
        findings.push(Finding {
            code: "capability_not_live",
            level: FindingLevel::Hold,
            detail: format!(
                "capability snapshot source {:?} is not live telemetry",
                snapshot.provenance.source
            ),
        });
    }
    if !require_live && snapshot.provenance.source == CapabilitySource::RecordedFixture {
        findings.push(Finding {
            code: "capability_recorded",
            level: FindingLevel::Warn,
            detail: "capability snapshot is a recorded fixture, not live telemetry".into(),
        });
    }
    if snapshot.provenance.source == CapabilitySource::ManualOverride {
        findings.push(Finding {
            code: "capability_manual",
            level: FindingLevel::Warn,
            detail: "capability snapshot is a manual override, not live telemetry".into(),
        });
    }
    if !snapshot.capture_tool_present {
        findings.push(Finding {
            code: "capture_missing",
            level: FindingLevel::Block,
            detail: "required capture tool is missing".into(),
        });
    }
    if snapshot.openxr == Some(false) {
        findings.push(Finding {
            code: "openxr_absent",
            level: FindingLevel::Warn,
            detail: "OpenXR runtime is absent; a flat-screen run is still allowed".into(),
        });
    }
    findings
}

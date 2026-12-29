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

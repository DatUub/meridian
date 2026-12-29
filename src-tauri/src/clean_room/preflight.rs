//! Clean-room preflight: process tree, environment policy, bounded I/O, headers.

use super::capability::{
    capability_findings, fixture_provenance, CapabilityProbe, CapabilitySnapshot, ProbeHold,
};
use super::topology::TopologySource;
use super::receipt::{check_kv_baseline, parse_kv_receipt, shader_math_is_lowered, BaselineVerdict};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingLevel {
    Block,
    Warn,
    Hold,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub code: &'static str,
    pub level: FindingLevel,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleIdentity {
    pub module_hash: String,
    pub pe_timestamp: u32,
    pub image_size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessNode {
    pub pid: u32,
    pub parent_pid: u32,
    pub image_path: String,
    pub title: Option<TitleIdentity>,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestProfile {
    pub console: String,
    pub fps_cap: u32,
    pub allowed_keys: Vec<String>,
    pub workload_keys: Vec<String>,
    pub owned_prefixes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvClass {
    MeridianOwned,
    Neutral,
    ForeignOverride,
}

#[derive(Debug, Clone)]
pub struct IoBudget {
    pub wall_clock: Duration,
    pub directory_entries: usize,
    pub file_count: usize,
    pub per_file_bytes: usize,
    pub total_bytes: usize,
    pub path_depth: usize,
}

impl Default for IoBudget {
    fn default() -> Self {
        Self {
            wall_clock: Duration::from_secs(8),
            directory_entries: 4096,
            file_count: 1024,
            per_file_bytes: 64 * 1024,
            total_bytes: 2 * 1024 * 1024,
            path_depth: 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageHeader {
    pub kind: &'static str,
    pub timestamp: Option<u32>,
    pub image_size: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct PreflightReport {
    pub findings: Vec<Finding>,
    pub game_pid: Option<u32>,
    pub game_exit_code: Option<i32>,
    pub env: BTreeMap<String, EnvClass>,
    pub baseline: Option<BaselineVerdict>,
    pub capability: Option<CapabilitySnapshot>,
    pub topology: TopologySource,
}

impl PreflightReport {
    pub fn blocked(&self) -> bool {
        self.findings.iter().any(|f| f.level == FindingLevel::Block)
    }
}

pub fn resolve_title_process(
    started_pid: u32,
    tree: &[ProcessNode],
) -> Result<u32, Finding> {
    let members: Vec<&ProcessNode> = tree
        .iter()
        .filter(|node| node.pid == started_pid || descends_from(node, started_pid, tree))
        .collect();
    let titled: Vec<&ProcessNode> = members
        .iter()
        .copied()
        .filter(|node| node.title.is_some())
        .collect();
    match titled.as_slice() {
        [one] => Ok(one.pid),
        [] => {
            let starter = tree.iter().find(|node| node.pid == started_pid);
            Err(Finding {
                code: "no_title_image",
                level: FindingLevel::Block,
                detail: format!(
                    "starter pid {started_pid} produced no title image; last exit {:?}",
                    starter.and_then(|node| node.exit_code)
                ),
            })
        }
        _ => Err(Finding {
            code: "duplicate_title_image",
            level: FindingLevel::Block,
            detail: "more than one title image is present in the start tree".into(),
        }),
    }
}

fn descends_from(node: &ProcessNode, ancestor: u32, tree: &[ProcessNode]) -> bool {
    let mut current = node.parent_pid;
    for _ in 0..tree.len() {
        if current == ancestor {
            return true;
        }
        let Some(parent) = tree.iter().find(|item| item.pid == current) else {
            return false;
        };
        if parent.pid == parent.parent_pid {
            return false;
        }
        current = parent.parent_pid;
    }
    false
}

fn key_is_secret(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("TOKEN") || upper.contains("SECRET") || upper.contains("PASSWORD")
}

fn workload_key(name: &str, profile: &TestProfile) -> bool {
    let upper = name.to_ascii_uppercase();
    profile
        .workload_keys
        .iter()
        .any(|key| upper == key.to_ascii_uppercase() || upper.ends_with(&key.to_ascii_uppercase()))
        || upper.contains("RESOLUTION")
        || upper.contains("UPSCALER")
        || upper.contains("FRAME_GENERATION")
        || upper.contains("SHADER_REPLACE")
}

pub fn classify_environment(
    vars: &[(String, String)],
    profile: &TestProfile,
) -> (BTreeMap<String, EnvClass>, Vec<Finding>) {
    let mut classes = BTreeMap::new();
    let mut findings = Vec::new();
    for (name, value) in vars {
        let upper = name.to_ascii_uppercase();
        let owned = profile
            .owned_prefixes
            .iter()
            .any(|prefix| upper.starts_with(&prefix.to_ascii_uppercase()))
            || profile
                .allowed_keys
                .iter()
                .any(|key| upper == key.to_ascii_uppercase());
        let class = if owned {
            EnvClass::MeridianOwned
        } else if workload_key(name, profile) {
            EnvClass::ForeignOverride
        } else {
            EnvClass::Neutral
        };
        if class == EnvClass::ForeignOverride {
            findings.push(Finding {
                code: "foreign_override",
                level: FindingLevel::Block,
                detail: format!("unauthorized profile variable {name}"),
            });
        }
        let stored = if key_is_secret(name) {
            format!("{name}=<redacted>")
        } else {
            let digest = Sha256::digest(value.as_bytes());
            format!("{name}#{digest:x}")
        };
        classes.insert(stored, class);
    }
    (classes, findings)
}

pub fn inspect_image_header(bytes: &[u8]) -> Result<ImageHeader, Finding> {
    if bytes.len() < 4 {
        return Err(Finding {
            code: "truncated_header",
            level: FindingLevel::Hold,
            detail: "image header is truncated".into(),
        });
    }
    if bytes.starts_with(b"MZ") {
        return inspect_pe(bytes);
    }
    if bytes.starts_with(&[0x7f, b'E', b'L', b'F']) {
        return Ok(ImageHeader {
            kind: "elf",
            timestamp: None,
            image_size: None,
        });
    }
    Err(Finding {
        code: "unknown_image",
        level: FindingLevel::Hold,
        detail: "file is neither PE nor ELF".into(),
    })
}

fn inspect_pe(bytes: &[u8]) -> Result<ImageHeader, Finding> {
    if bytes.len() < 0x40 {
        return Err(Finding {
            code: "truncated_header",
            level: FindingLevel::Hold,
            detail: "PE header is truncated".into(),
        });
    }
    let e_lfanew = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
    if bytes.len() < e_lfanew + 24 + 60 {
        return Err(Finding {
            code: "truncated_header",
            level: FindingLevel::Hold,
            detail: "PE optional header is truncated".into(),
        });
    }
    if &bytes[e_lfanew..e_lfanew + 4] != b"PE\0\0" {
        return Err(Finding {
            code: "unknown_image",
            level: FindingLevel::Hold,
            detail: "PE signature is missing".into(),
        });
    }
    let timestamp = u32::from_le_bytes(bytes[e_lfanew + 8..e_lfanew + 12].try_into().unwrap());
    let image_size = u32::from_le_bytes(bytes[e_lfanew + 24 + 56..e_lfanew + 24 + 60].try_into().unwrap());
    Ok(ImageHeader {
        kind: "pe",
        timestamp: Some(timestamp),
        image_size: Some(image_size),
    })
}

pub fn walk_bounded(root: &Path, budget: &IoBudget, started: Instant) -> Result<Vec<PathBuf>, Finding> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut entries = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if started.elapsed() > budget.wall_clock {
            return Err(Finding {
                code: "io_timeout",
                level: FindingLevel::Hold,
                detail: "probe timed out".into(),
            });
        }
        if depth > budget.path_depth {
            continue;
        }
        let read = fs::read_dir(&dir).map_err(|err| Finding {
            code: "unread_path",
            level: FindingLevel::Hold,
            detail: format!("could not read {}: {err}", dir.display()),
        })?;
        for entry in read {
            entries += 1;
            if entries > budget.directory_entries || out.len() > budget.file_count {
                return Err(Finding {
                    code: "listing_truncated",
                    level: FindingLevel::Hold,
                    detail: "listing truncated".into(),
                });
            }
            let entry = entry.map_err(|err| Finding {
                code: "unread_path",
                level: FindingLevel::Hold,
                detail: err.to_string(),
            })?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|err| Finding {
                code: "unread_path",
                level: FindingLevel::Hold,
                detail: err.to_string(),
            })?;
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push((path, depth + 1));
            } else {
                out.push(path);
            }
        }
    }
    Ok(out)
}

pub fn read_bounded(path: &Path, budget: &IoBudget, used: &mut usize) -> Result<Vec<u8>, Finding> {
    let bytes = fs::read(path).map_err(|err| Finding {
        code: "unread_path",
        level: FindingLevel::Hold,
        detail: err.to_string(),
    })?;
    let take = bytes.len().min(budget.per_file_bytes);
    *used = used.saturating_add(take);
    if *used > budget.total_bytes {
        return Err(Finding {
            code: "io_budget",
            level: FindingLevel::Hold,
            detail: "I/O budget exhausted".into(),
        });
    }
    Ok(bytes[..take].to_vec())
}

pub fn record_capabilities(snapshot: &CapabilitySnapshot) -> Vec<Finding> {
    capability_findings(snapshot, false, Duration::from_secs(60))
}

pub fn host_os_snapshot() -> CapabilitySnapshot {
    CapabilitySnapshot {
        os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        gpu_vendor: None,
        gpu_device: None,
        driver_version: None,
        d3d12: None,
        vulkan: None,
        openxr: None,
        capture_tool_present: true,
        provenance: super::capability::CapabilityProvenance {
            source: super::capability::CapabilitySource::ManualOverride,
            captured_at_unix_ms: super::capability::now_unix_ms(),
            adapter_id: None,
        },
    }
}

pub fn fixture_snapshot(capture_tool_present: bool) -> CapabilitySnapshot {
    CapabilitySnapshot {
        os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        gpu_vendor: None,
        gpu_device: None,
        driver_version: None,
        d3d12: None,
        vulkan: None,
        openxr: None,
        capture_tool_present,
        provenance: fixture_provenance(Some("recorded-fixture".into())),
    }
}

pub fn run_preflight(
    started_pid: u32,
    tree: &[ProcessNode],
    env: &[(String, String)],
    profile: &TestProfile,
    receipt_line: Option<&str>,
    capture_tool_present: bool,
) -> PreflightReport {
    run_preflight_with_probe(
        started_pid,
        tree,
        env,
        profile,
        receipt_line,
        &super::capability::SnapshotProbe::new(fixture_snapshot(capture_tool_present)),
        false,
        &IoBudget::default(),
    )
}

pub fn run_preflight_with_probe(
    started_pid: u32,
    tree: &[ProcessNode],
    env: &[(String, String)],
    profile: &TestProfile,
    receipt_line: Option<&str>,
    probe: &dyn CapabilityProbe,
    require_live: bool,
    budget: &IoBudget,
) -> PreflightReport {
    let mut findings = Vec::new();
    let game = resolve_title_process(started_pid, tree);
    let (game_pid, game_exit_code) = match game {
        Ok(pid) => (Some(pid), tree.iter().find(|node| node.pid == pid).and_then(|node| node.exit_code)),
        Err(finding) => {
            findings.push(finding);
            (None, None)
        }
    };
    let (env_classes, env_findings) = classify_environment(env, profile);
    findings.extend(env_findings);
    let capability = match probe.probe(budget) {
        Ok(snapshot) => {
            findings.extend(capability_findings(
                &snapshot,
                require_live,
                budget.wall_clock,
            ));
            Some(snapshot)
        }
        Err(hold) => {
            findings.push(hold.into_finding());
            None
        }
    };
    let parsed = receipt_line.and_then(parse_kv_receipt);
    if parsed.as_ref().is_some_and(shader_math_is_lowered) {
        findings.push(Finding {
            code: "shader_math_lowered",
            level: FindingLevel::Warn,
            detail: "receipt reports shader math was lowered".into(),
        });
    }
    let baseline = receipt_line.map(|_| check_kv_baseline(&profile.console, parsed.as_ref()));
    if matches!(baseline, Some(BaselineVerdict::Fail)) {
        findings.push(Finding {
            code: "console_baseline",
            level: FindingLevel::Block,
            detail: "KvReceipt does not match the declared console baseline".into(),
        });
    }
    if receipt_line.is_none() || matches!(baseline, Some(BaselineVerdict::Hold)) {
        findings.push(Finding {
            code: "console_baseline",
            level: FindingLevel::Hold,
            detail: "KvReceipt baseline is missing or incomplete".into(),
        });
    }
    PreflightReport {
        findings,
        game_pid,
        game_exit_code,
        env: env_classes,
        baseline,
        capability,
        topology: TopologySource::Observed,
    }
}

pub fn probe_or_hold(
    probe: &dyn CapabilityProbe,
    budget: &IoBudget,
) -> Result<CapabilitySnapshot, ProbeHold> {
    probe.probe(budget)
}

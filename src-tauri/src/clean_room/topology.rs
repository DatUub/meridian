//! Runner process-tree tracking from available observations.
//!
//! Membership comes from runner `report.txt` lines, a live OS snapshot of the
//! started image, or `frames.csv` only as corroboration. When none of those
//! name a started process, callers keep an inferred image tree.

use super::capture::inspect_frames_csv;
use super::preflight::{IoBudget, ProcessNode, TitleIdentity};
use regex::Regex;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopologySource {
    Observed,
    Inferred,
}

impl TopologySource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Inferred => "inferred",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedTopology {
    pub started_pid: u32,
    pub tree: Vec<ProcessNode>,
    pub game_pid: Option<u32>,
    pub source: TopologySource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsProcess {
    pub pid: u32,
    pub parent_pid: u32,
    pub image_path: String,
}

pub fn inferred_image_tree(
    build_exe: &Path,
    game_exe: &Path,
    game_title: Option<TitleIdentity>,
    same_file: bool,
) -> ObservedTopology {
    const STARTER_PID: u32 = 1;
    const TITLE_PID: u32 = 2;
    let mut tree = vec![ProcessNode {
        pid: STARTER_PID,
        parent_pid: 0,
        image_path: "starter".into(),
        title: if same_file { game_title.clone() } else { None },
        exit_code: None,
    }];
    if game_exe.is_file() && !same_file {
        tree.push(ProcessNode {
            pid: TITLE_PID,
            parent_pid: STARTER_PID,
            image_path: "title".into(),
            title: game_title,
            exit_code: None,
        });
    }
    let _ = build_exe;
    ObservedTopology {
        started_pid: STARTER_PID,
        game_pid: tree.iter().find(|node| node.title.is_some()).map(|node| node.pid),
        tree,
        source: TopologySource::Inferred,
    }
}

pub fn observe_shadow_topology(
    build_exe: &Path,
    game_exe: &Path,
    game_title: Option<TitleIdentity>,
    same_file: bool,
    budget: &IoBudget,
) -> ObservedTopology {
    if let Some(observed) = observe_from_env_report(game_title.clone(), budget) {
        return observed;
    }
    if let Some(observed) = observe_from_os(build_exe, game_exe, game_title.clone(), budget) {
        return observed;
    }
    inferred_image_tree(build_exe, game_exe, game_title, same_file)
}

pub fn observe_flight_topology(
    flight: &Path,
    game_title: Option<TitleIdentity>,
    budget: &IoBudget,
) -> Option<ObservedTopology> {
    let report = read_report_beside(flight, budget)?;
    let frames = read_frames_beside_for_topology(flight, budget);
    parse_runner_report(&report, frames.as_deref(), game_title)
}

pub fn parse_runner_report(
    report: &str,
    frames_csv: Option<&str>,
    game_title: Option<TitleIdentity>,
) -> Option<ObservedTopology> {
    let started = started_re().captures(report).and_then(|caps| caps.get(1)?.as_str().parse().ok())?;
    let mut nodes: BTreeMap<u32, ProcessNode> = BTreeMap::new();
    nodes.insert(
        started,
        ProcessNode {
            pid: started,
            parent_pid: 0,
            image_path: "started".into(),
            title: None,
            exit_code: None,
        },
    );
    for caps in child_re().captures_iter(report) {
        let Some(pid) = caps.get(1).and_then(|m| m.as_str().parse().ok()) else {
            continue;
        };
        let name = caps.get(2).map(|m| m.as_str().to_string()).unwrap_or_else(|| "child".into());
        nodes.entry(pid).or_insert(ProcessNode {
            pid,
            parent_pid: started,
            image_path: name,
            title: None,
            exit_code: None,
        });
    }
    let mut game_pid = None;
    if let Some(caps) = started_game_re().captures(report) {
        if let Some(pid) = caps.get(1).and_then(|m| m.as_str().parse().ok()) {
            game_pid = Some(pid);
            if let Some(node) = nodes.get_mut(&pid) {
                if let Some(name) = caps.get(2) {
                    node.image_path = name.as_str().to_string();
                }
                node.title = game_title.clone();
            }
        }
    }
    if let Some(caps) = child_game_re().captures(report) {
        if let (Some(pid), Some(parent)) = (
            caps.get(1).and_then(|m| m.as_str().parse().ok()),
            caps.get(3).and_then(|m| m.as_str().parse().ok()),
        ) {
            game_pid = Some(pid);
            let name = caps.get(2).map(|m| m.as_str().to_string()).unwrap_or_else(|| "game".into());
            nodes.entry(pid).or_insert(ProcessNode {
                pid,
                parent_pid: parent,
                image_path: name.clone(),
                title: None,
                exit_code: None,
            });
            if let Some(node) = nodes.get_mut(&pid) {
                node.image_path = name;
                node.parent_pid = parent;
                node.title = game_title.clone();
            }
        }
    }
    for caps in ended_re().captures_iter(report) {
        let Some(pid) = caps.get(1).and_then(|m| m.as_str().parse().ok()) else {
            continue;
        };
        let code = caps.get(3).and_then(|m| parse_exit_code(m.as_str()));
        if let Some(node) = nodes.get_mut(&pid) {
            if let Some(name) = caps.get(2) {
                node.image_path = name.as_str().to_string();
            }
            node.exit_code = code;
        }
    }
    if let Some(code) = game_exit_re()
        .captures(report)
        .and_then(|caps| caps.get(1).and_then(|m| parse_exit_code(m.as_str())))
    {
        if let Some(pid) = game_pid {
            if let Some(node) = nodes.get_mut(&pid) {
                node.exit_code = Some(code);
            }
        }
    }
    if game_pid.is_none() {
        if let Some(pid) = frames_csv.and_then(single_frames_pid) {
            if nodes.contains_key(&pid) {
                game_pid = Some(pid);
                if let Some(node) = nodes.get_mut(&pid) {
                    node.title = game_title;
                }
            }
        }
    }
    Some(ObservedTopology {
        started_pid: started,
        tree: nodes.into_values().collect(),
        game_pid,
        source: TopologySource::Observed,
    })
}

pub fn observe_from_os(
    build_exe: &Path,
    game_exe: &Path,
    game_title: Option<TitleIdentity>,
    budget: &IoBudget,
) -> Option<ObservedTopology> {
    let started_at = Instant::now();
    let processes = snapshot_os_processes(budget, started_at)?;
    let starters: Vec<&OsProcess> = processes
        .iter()
        .filter(|process| path_matches(&process.image_path, build_exe))
        .collect();
    let [starter] = starters.as_slice() else {
        return None;
    };
    let mut tree = Vec::new();
    for process in &processes {
        if process.pid == starter.pid || descends_os(process, starter.pid, &processes) {
            let title = if path_matches(&process.image_path, game_exe)
                || (process.pid == starter.pid && path_matches(build_exe, game_exe))
            {
                game_title.clone()
            } else {
                None
            };
            tree.push(ProcessNode {
                pid: process.pid,
                parent_pid: process.parent_pid,
                image_path: process.image_path.clone(),
                title,
                exit_code: None,
            });
        }
    }
    if tree.is_empty() {
        return None;
    }
    let game_pid = tree.iter().find(|node| node.title.is_some()).map(|node| node.pid);
    Some(ObservedTopology {
        started_pid: starter.pid,
        tree,
        game_pid,
        source: TopologySource::Observed,
    })
}

fn observe_from_env_report(
    game_title: Option<TitleIdentity>,
    budget: &IoBudget,
) -> Option<ObservedTopology> {
    let path = std::env::var_os("MERIDIAN_CLEAN_ROOM_REPORT")?;
    let text = read_budgeted(Path::new(&path), budget)?;
    parse_runner_report(&text, None, game_title)
}

fn read_report_beside(flight: &Path, budget: &IoBudget) -> Option<String> {
    for rel in [
        "report.txt",
        "measured/run/report.txt",
        "measured/report.txt",
        "warmup/run/report.txt",
        "run/report.txt",
    ] {
        if let Some(text) = read_budgeted(&flight.join(rel), budget) {
            return Some(text);
        }
    }
    None
}

fn read_frames_beside_for_topology(flight: &Path, budget: &IoBudget) -> Option<String> {
    for rel in [
        "frames.csv",
        "measured/run/frames.csv",
        "measured/frames.csv",
        "warmup/run/frames.csv",
    ] {
        if let Some(text) = read_budgeted(&flight.join(rel), budget) {
            return Some(text);
        }
    }
    None
}

fn read_budgeted(path: &Path, budget: &IoBudget) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let take = bytes.len().min(budget.per_file_bytes.max(budget.total_bytes));
    String::from_utf8(bytes[..take].to_vec()).ok()
}

fn single_frames_pid(csv: &str) -> Option<u32> {
    let frames = inspect_frames_csv(Some(csv), true);
    if frames.anomalies.iter().any(|anomaly| {
        matches!(anomaly, super::capture::CaptureAnomaly::MultipleProcesses)
    }) {
        return None;
    }
    frames.process_id
}

fn parse_exit_code(raw: &str) -> Option<i32> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")) {
        return i32::from_str_radix(hex, 16).ok();
    }
    trimmed.parse().ok()
}

fn path_matches(left: impl AsRef<Path>, right: impl AsRef<Path>) -> bool {
    let left = left.as_ref();
    let right = right.as_ref();
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(a), Ok(b)) => a == b,
        _ => normalize_path(left) == normalize_path(right),
    }
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_ascii_lowercase()
}

fn descends_os(node: &OsProcess, ancestor: u32, tree: &[OsProcess]) -> bool {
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

fn snapshot_os_processes(budget: &IoBudget, started: Instant) -> Option<Vec<OsProcess>> {
    if started.elapsed() > budget.wall_clock {
        return None;
    }
    #[cfg(windows)]
    {
        snapshot_windows(budget, started)
    }
    #[cfg(not(windows))]
    {
        snapshot_proc(budget, started)
    }
}

#[cfg(windows)]
fn snapshot_windows(budget: &IoBudget, started: Instant) -> Option<Vec<OsProcess>> {
    type Handle = *mut std::ffi::c_void;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> Handle;
        fn QueryFullProcessImageNameW(
            process: Handle,
            flags: u32,
            name: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn CloseHandle(object: Handle) -> i32;
    }

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: ProcessEntry32W = std::mem::zeroed();
        entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
        let mut processes = Vec::new();
        let mut ok = Process32FirstW(snapshot, &mut entry) != 0;
        while ok {
            if started.elapsed() > budget.wall_clock || processes.len() > budget.file_count {
                CloseHandle(snapshot);
                return None;
            }
            let pid = entry.th32_process_id;
            let parent_pid = entry.th32_parent_process_id;
            let image_path = {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                let queried = if process.is_null() || process == INVALID_HANDLE_VALUE {
                    None
                } else {
                    let mut buf = [0u16; 1024];
                    let mut size = buf.len() as u32;
                    let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut size);
                    CloseHandle(process);
                    if ok == 0 || size == 0 {
                        None
                    } else {
                        Some(String::from_utf16_lossy(&buf[..size as usize]))
                    }
                };
                queried.unwrap_or_else(|| {
                    let len = entry
                        .sz_exe_file
                        .iter()
                        .position(|&unit| unit == 0)
                        .unwrap_or(entry.sz_exe_file.len());
                    String::from_utf16_lossy(&entry.sz_exe_file[..len])
                })
            };
            processes.push(OsProcess {
                pid,
                parent_pid,
                image_path,
            });
            entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            ok = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        Some(processes)
    }
}

#[cfg(not(windows))]
fn snapshot_proc(budget: &IoBudget, started: Instant) -> Option<Vec<OsProcess>> {
    let entries = fs::read_dir("/proc").ok()?;
    let mut processes = Vec::new();
    for entry in entries.flatten() {
        if started.elapsed() > budget.wall_clock || processes.len() > budget.file_count {
            return None;
        }
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|text| text.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(parent_pid) = parse_proc_ppid(&stat) else {
            continue;
        };
        let image_path = fs::read_link(format!("/proc/{pid}/exe"))
            .ok()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        processes.push(OsProcess {
            pid,
            parent_pid,
            image_path,
        });
    }
    Some(processes)
}

#[cfg(not(windows))]
fn parse_proc_ppid(stat: &str) -> Option<u32> {
    let close = stat.rfind(')')?;
    let rest = stat.get(close + 2..)?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

fn started_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)(?:\[[^\]]+\]\s*)?process\s+(\d+)\s+started\b").unwrap())
}

fn child_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?m)(?:\[[^\]]+\]\s*)?the build has started process\s+(\d+)\s+\(([^)]+)\)").unwrap()
    })
}

fn started_game_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?m)(?:\[[^\]]+\]\s*)?the game is the started process\s+(\d+)\s+\(([^)]+)\)").unwrap()
    })
}

fn child_game_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?m)(?:\[[^\]]+\]\s*)?the game is process\s+(\d+)\s+\(([^)]+)\):\s+it has loaded the title, and it comes from the started process\s+(\d+)",
        )
        .unwrap()
    })
}

fn ended_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?m)(?:\[[^\]]+\]\s*)?process\s+(\d+)\s+\(([^)]+)\)\s+has ended with exit code\s+(\S+)",
        )
        .unwrap()
    })
}

fn game_exit_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)the game's exit code is\s+(\S+)").unwrap())
}

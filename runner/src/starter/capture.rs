// SPDX-License-Identifier: GPL-3.0-only
//! PresentMon: may it capture, is it the right file, start it for the game's
//! process, and end it cleanly.

use std::io::Read as _;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use sha2::Digest as _;
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::Security::{
    CheckTokenMembership, CreateWellKnownSid, SECURITY_MAX_SID_SIZE, WELL_KNOWN_SID_TYPE,
    WinBuiltinAdministratorsSid, WinBuiltinPerfLoggingUsersSid,
};
use windows_sys::Win32::System::Performance::{
    QueryPerformanceCounter, QueryPerformanceFrequency,
};
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject};

pub const TOOL: &str = "PresentMon 2.6.1";
pub const MANGOHUD_TOOL: &str = "MangoHud";
pub const SHA256: &str = "809c339627136cb618b1c702a330045614d90bed42a9a4c74f0d817d8142845a";
/// Our own fixed name: a session that a crash has left over is replaced.
pub const SESSION: &str = "MeridianRunner";

/// For the end of a PresentMon that a killed runner has left over.
const LEFT_OVER_WAIT: Duration = Duration::from_secs(5);
/// PresentMon ends within this time after its session was ended.
const END_WAIT: Duration = Duration::from_secs(15);
/// The call that only ends a session answers within this time. It takes less
/// than a second; the limit is for a call that hangs.
const SESSION_END_WAIT: Duration = Duration::from_secs(30);

pub fn sha256(file: &Path) -> Result<String, String> {
    let mut hasher = sha2::Sha256::new();
    let mut f = std::fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    std::io::copy(&mut f, &mut hasher).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether this process may start a trace session: administrator rights that
/// it already has, or the group "Performance Log Users".
pub fn may_capture() -> bool {
    let member = |kind: WELL_KNOWN_SID_TYPE| {
        // Aligned as the structure in it wants it.
        let mut sid = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
        let (mut size, mut is) = (SECURITY_MAX_SID_SIZE, 0);
        // SAFETY: the buffer has the largest size of a SID. A group that is
        // only there to deny does not count.
        unsafe {
            let sid = sid.as_mut_ptr().cast();
            CreateWellKnownSid(kind, std::ptr::null_mut(), sid, &mut size) != 0
                && CheckTokenMembership(std::ptr::null_mut(), sid, &mut is) != 0
                && is != 0
        }
    };
    member(WinBuiltinPerfLoggingUsersSid) || member(WinBuiltinAdministratorsSid)
}

pub const NO_RIGHT: &str = "this account may not capture frames. Add it to the Windows group \
                            \"Performance Log Users\" (S-1-5-32-559), then sign out and in again. \
                            The runner does not ask for administrator rights";

/// Waits for the end of a tool, for `limit` at the most, and ends it by force
/// after that. A tool that hangs would hang the runner with it: the heartbeat
/// goes on, so the DLL never gives the camera back, and no result is written.
/// None if the tool had to be ended.
pub(super) fn end_within(tool: &mut Child, limit: Duration) -> Option<ExitStatus> {
    // SAFETY: the tool's own handle, which is open as long as `tool` lives.
    let ended = unsafe { WaitForSingleObject(tool.as_raw_handle(), limit.as_millis() as u32) };
    if ended == WAIT_OBJECT_0 {
        return tool.wait().ok();
    }
    let _ = tool.kill();
    None
}

/// Ends the session of this name if there is one: exit code 0, and 7 if there
/// is none.
fn end_session(exe: &Path, session: &str) -> Result<i32, String> {
    let mut tool = Command::new(exe)
        .args(["--session_name", session, "--terminate_existing_session"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    let status = end_within(&mut tool, SESSION_END_WAIT)
        .ok_or_else(|| format!("no answer within {} s", SESSION_END_WAIT.as_secs()))?;
    status.code().ok_or("no exit code".into())
}

/// A process with the name of `exe` runs.
fn runs(exe: &Path) -> bool {
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    let running = super::game::processes().unwrap_or_default();
    running.iter().any(|p| p.name.eq_ignore_ascii_case(&name))
}

enum CaptureKind {
    PresentMon {
        exe: PathBuf,
        session: String,
        /// None once it has ended.
        child: Option<Child>,
    },
    MangoHud {
        dir: PathBuf,
        csv_out: PathBuf,
        started_qpc: i64,
        qpc_freq: i64,
        seen_csv: Option<PathBuf>,
        ended: bool,
    },
}

fn qpc_now() -> i64 {
    let mut v = 0i64;
    // SAFETY: valid pointer to i64.
    unsafe { QueryPerformanceCounter(&mut v) };
    v
}

fn qpc_freq() -> i64 {
    let mut v = 0i64;
    // SAFETY: valid pointer to i64.
    unsafe { QueryPerformanceFrequency(&mut v) };
    v.max(1)
}

fn newest_csv(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("csv")))
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
}

/// A running capture. It is ended when it is dropped, at the latest.
pub struct Capture {
    kind: CaptureKind,
}

impl Capture {
    /// Captures the process `pid` into `csv`, for at most `limit_s` seconds:
    /// if the runner is killed, the capture still ends by itself. PresentMon
    /// can't always see the end of a process without administrator rights.
    pub fn start(
        exe: &Path,
        session: &str,
        pid: u32,
        csv: &Path,
        limit_s: f64,
    ) -> Result<Capture, String> {
        // A session that is left over: `--stop_existing_session` alone is not
        // enough. The PresentMon that it belongs to can still run, and when it
        // ends, it takes the new session of the same name with it.
        if end_session(exe, session) == Ok(0) {
            let from = Instant::now();
            while runs(exe) && from.elapsed() < LEFT_OVER_WAIT {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let mut c = Command::new(exe);
        c.args(["--process_id", &pid.to_string()]).arg("--output_file").arg(csv);
        c.args(["--session_name", session, "--stop_existing_session", "--qpc_time"]);
        c.args(["--timed", &(limit_s.ceil() as u64).to_string(), "--terminate_after_timed"]);
        // No keyboard and mouse events: nothing here needs them.
        c.args(["--no_console_stats", "--no_track_input"]);
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        c.creation_flags(CREATE_NO_WINDOW);
        let child = c.spawn().map_err(|e| format!("{} did not start: {e}", exe.display()))?;
        Ok(Capture {
            kind: CaptureKind::PresentMon {
                exe: exe.into(),
                session: session.into(),
                child: Some(child),
            },
        })
    }

    /// Watches `dir` for a MangoHud CSV written by the Linux Vulkan layer and
    /// copies it to `csv_out` when the capture ends.
    pub fn start_mangohud(dir: &Path, csv_out: &Path) -> Result<Capture, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let seen_csv = newest_csv(dir);
        Ok(Capture {
            kind: CaptureKind::MangoHud {
                dir: dir.into(),
                csv_out: csv_out.into(),
                started_qpc: qpc_now(),
                qpc_freq: qpc_freq(),
                seen_csv,
                ended: false,
            },
        })
    }

    /// Returns `(started_qpc, qpc_freq)` when capturing via MangoHud.
    pub fn mangohud_clock(&self) -> Option<(i64, i64)> {
        match &self.kind {
            CaptureKind::MangoHud { started_qpc, qpc_freq, .. } => Some((*started_qpc, *qpc_freq)),
            CaptureKind::PresentMon { .. } => None,
        }
    }

    /// An error if it has ended although nobody ended it.
    pub fn still_runs(&mut self) -> Result<(), String> {
        match &mut self.kind {
            CaptureKind::PresentMon { child, .. } => {
                let ended = child.as_mut().and_then(|c| c.try_wait().ok().flatten());
                let Some(status) = ended else { return Ok(()) };
                let said = said(child.take());
                let code = status.code().unwrap_or(-1);
                Err(format!("PresentMon ended by itself with exit code {code}: {said}"))
            }
            CaptureKind::MangoHud { dir, started_qpc, seen_csv, .. } => {
                if seen_csv.is_none() {
                    if let Some(found) = newest_csv(dir) {
                        *started_qpc = qpc_now();
                        *seen_csv = Some(found);
                    }
                }
                Ok(())
            }
        }
    }

    /// Ends the session, waits for PresentMon to write everything, and
    /// answers with what it said. A warning in there is no failure.
    pub fn end(&mut self) -> Result<String, String> {
        match &mut self.kind {
            CaptureKind::PresentMon { exe, session, child } => {
                let Some(mut child) = child.take() else { return Ok(String::new()) };
                let ended = end_session(exe, session);
                let from = Instant::now();
                while from.elapsed() < END_WAIT {
                    if let Ok(Some(status)) = child.try_wait() {
                        let said = said(Some(child));
                        return match status.code() {
                            Some(0) => Ok(said),
                            code => {
                                Err(format!("PresentMon ended with exit code {code:?}: {said}"))
                            }
                        };
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = child.kill();
                let _ = child.wait();
                Err(format!(
                    "PresentMon did not end within {} s and was stopped by force (ending its \
                     session: {ended:?})",
                    END_WAIT.as_secs()
                ))
            }
            CaptureKind::MangoHud { dir, csv_out, seen_csv, ended, .. } => {
                if *ended {
                    return Ok(String::new());
                }
                *ended = true;
                let src = newest_csv(dir).or_else(|| seen_csv.clone()).ok_or_else(|| {
                    format!("MangoHud wrote no CSV file in {}", dir.display())
                })?;
                std::fs::copy(&src, &*csv_out)
                    .map_err(|e| format!("copying {} to {}: {e}", src.display(), csv_out.display()))?;
                Ok(format!("MangoHud CSV copied from {}", src.display()))
            }
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

/// What an ended PresentMon has printed, on one line.
fn said(child: Option<Child>) -> String {
    let Some(mut child) = child else { return String::new() };
    let (mut out, mut err) = (vec![], vec![]);
    let _ = child.stdout.take().map(|mut o| o.read_to_end(&mut out));
    let _ = child.stderr.take().map(|mut e| e.read_to_end(&mut err));
    let text = decode(&err) + " " + &decode(&out);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// PresentMon writes UTF-16 into a pipe.
fn decode(bytes: &[u8]) -> String {
    let wide = bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes[1] == 0;
    if !wide {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let units: Vec<u16> = bytes.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_of_text_are_read() {
        let wide: Vec<u8> = "error: no".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&wide), "error: no");
        assert_eq!((decode(b"error: no"), decode(b"")), ("error: no".into(), String::new()));
    }

    #[test]
    fn a_tool_that_hangs_is_ended_after_its_time() {
        let root = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
        let mut cmd = Command::new(Path::new(&root).join(r"System32\cmd.exe"));
        cmd.stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
        // Its input is a pipe that nobody writes to: it waits without an end.
        let mut hangs = cmd.stdin(Stdio::piped()).spawn().unwrap();
        let from = Instant::now();
        assert!(end_within(&mut hangs, Duration::from_millis(300)).is_none());
        assert!(from.elapsed() < Duration::from_secs(5));
        // It was ended by force. Left alone, it would end well once its input closes.
        assert!(!hangs.wait().unwrap().success());
        let mut ends = cmd.args(["/c", "exit 3"]).stdin(Stdio::null()).spawn().unwrap();
        let status = end_within(&mut ends, Duration::from_secs(30));
        assert_eq!(status.and_then(|s| s.code()), Some(3));
    }

    /// Where the release takes PresentMon from (tools/package.py). `runner/tools` is only in a release.
    fn shipped_tools() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/activity-kit/tools")
    }

    #[test]
    fn the_shipped_presentmon_is_the_expected_file() {
        let tools = shipped_tools();
        assert_eq!(sha256(&tools.join("PresentMon.exe")).unwrap(), SHA256);
        assert!(tools.join("PresentMon-LICENSE.txt").is_file());
        assert!(sha256(&tools.join("missing.exe")).is_err());
    }

    /// The real PresentMon on this test's own process, which shows no frames:
    /// it starts, runs, ends cleanly, and its warning is no failure. Run it
    /// with `cargo test --lib --locked -- --ignored real --nocapture`.
    #[test]
    #[ignore = "needs the right to capture"]
    fn the_real_presentmon_starts_and_ends() {
        assert!(may_capture(), "{NO_RIGHT}");
        let exe = shipped_tools().join("PresentMon.exe");
        let csv = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("real.csv");
        let pid = std::process::id();
        let begin = || Capture::start(&exe, "MeridianRunnerTest", pid, &csv, 60.0).unwrap();
        // A second one replaces the first, as after a crash of the runner.
        let mut left_over = begin();
        std::thread::sleep(Duration::from_secs(2));
        left_over.still_runs().unwrap();
        let mut capture = begin();
        std::thread::sleep(Duration::from_secs(2));
        capture.still_runs().unwrap();
        assert!(left_over.still_runs().is_err());
        let said = capture.end().unwrap();
        println!("{said}");
        assert!(said.contains("Started recording"), "{said}");
    }

    /// Only that the question can be asked; the answer depends on the account.
    #[test]
    fn the_right_to_capture_can_be_asked() {
        may_capture();
    }
}

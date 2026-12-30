//! Manual in-app updates for the portable Windows release.
//!
//! The Tauri updater plugin checks the signed update manifest and verifies the downloaded
//! archive. Meridian then swaps its own folder (exe, kit and flight runner) after it exits, because
//! the release is a portable ZIP rather than an installer.
//!
//! Up to v0.2.0-rc3a the app was called Dora Bench, and its updater only takes an archive with `Dora Bench/Dora-Bench.exe`
//! and starts that exe again. So the update archive has that layout, with Meridian.exe beside it.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;

/// The folder in the archive: of the download, and of the update archive.
const RELEASE_ROOTS: [&str; 2] = ["Meridian", "Dora Bench"];
const RELEASE_EXE: &str = "Meridian.exe";
/// The name of the exe up to v0.2.0-rc3a. A folder that was updated from there still has it.
const OLD_EXE: &str = "Dora-Bench.exe";
const MAX_UPDATE_BYTES: usize = 512 * 1024 * 1024;
const STABLE_ENDPOINTS: [&str; 2] = [
    "https://raw.githubusercontent.com/ERROR890/meridian/updater/meridian-latest.json",
    "https://raw.githubusercontent.com/ERROR890/bench-rs/updater/meridian-latest.json",
];
const BETA_ENDPOINTS: [&str; 2] = [
    "https://raw.githubusercontent.com/ERROR890/meridian/updater/meridian-beta.json",
    "https://raw.githubusercontent.com/ERROR890/bench-rs/updater/meridian-beta.json",
];

fn endpoints_for_channel(beta: bool) -> Result<Vec<tauri::Url>, String> {
    let urls = if beta { BETA_ENDPOINTS } else { STABLE_ENDPOINTS };
    urls.iter()
        .map(|raw| tauri::Url::parse(raw).map_err(|err| format!("Invalid updater URL: {}", err)))
        .collect()
}
const UPDATE_HELPER: &str = concat!(r#"param(
    [Parameter(Mandatory=$true)][string]$Zip,
    [Parameter(Mandatory=$true)][string]$Sha256,
    [Parameter(Mandatory=$true)][string]$Target,
    [Parameter(Mandatory=$true)][string]$Exe,
    [Parameter(Mandatory=$true)][int]$WaitPid,
    [Parameter(Mandatory=$true)][string]$Log,
    [int]$LockWait = 30
)
$ErrorActionPreference = 'Stop'
"#, include_str!("safe_tree.ps1"), r#"
function Write-Log([string]$Message) {
    try {
        Add-Content -LiteralPath $Log -Value ("{0} {1}" -f (Get-Date -Format o), $Message)
    } catch { }
}
$stage = Join-Path ([IO.Path]::GetTempPath()) ("meridian-update-" + [Guid]::NewGuid().ToString("N"))
$payloadDir = Join-Path $stage "payload"
$archive = Join-Path $stage "update.zip"
try {
    Assert-SafeTree $Zip
    Assert-SafeTree $Target
    Assert-SafeTree ([IO.Path]::GetDirectoryName($Log)) -ParentsOnly
    if (Test-Path -LiteralPath $Log) { Assert-SafeTree $Log }
    Assert-SafeTree ([IO.Path]::GetTempPath()) -ParentsOnly
    $safeLog = $true
    Write-Log "waiting for process $WaitPid"
    try { Wait-Process -Id $WaitPid -Timeout 90 -ErrorAction Stop } catch { }
    Start-Sleep -Milliseconds 500
    if ($Sha256 -notmatch '^[0-9a-fA-F]{64}$') { throw "Invalid expected update hash." }
    if (Test-Path -LiteralPath $stage) { throw "Staging folder already exists." }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    Assert-SafeTree $stage
    Copy-Item -LiteralPath $Zip -Destination $archive -Force
    Assert-SafeTree $archive
    $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
    if ($actual -ne $Sha256) { throw "Update archive changed after verification." }
    New-Item -ItemType Directory -Force -Path $payloadDir | Out-Null
    Assert-SafeTree $payloadDir
    Expand-Archive -LiteralPath $archive -DestinationPath $payloadDir -Force
    Assert-SafeTree $payloadDir
    $payload = @("Meridian", "Dora Bench") | ForEach-Object { Join-Path $payloadDir $_ } | Where-Object { Test-Path (Join-Path $_ "Meridian.exe") } | Select-Object -First 1
    if (-not $payload) { throw "Update archive has no Meridian.exe" }
    New-Item -ItemType Directory -Force -Path $Target | Out-Null
    # A program that is still open cannot be replaced. This is found out before any file changes: an update that
    # stops in the middle leaves the new kit and runner beside the old Meridian.exe.
    $locked = @(Get-ChildItem -LiteralPath $payload -Recurse -File | Where-Object { $_.Extension -in ".exe", ".dll" } |
        ForEach-Object { Join-Path $Target $_.FullName.Substring($payload.Length).TrimStart("\") } | Where-Object { Test-Path -LiteralPath $_ })
    for ($waited = 0; $locked; $waited++) {
        $locked = @($locked | Where-Object { try { [IO.File]::Open($_, "Open", "ReadWrite", "None").Close(); $false } catch [IO.IOException] { $true } catch { $false } })
        if (-not $locked) { break }
        if ($waited -ge $LockWait) { throw ("nothing was changed, because these are still in use: " + ($locked -join ", ")) }
        Start-Sleep -Seconds 1
    }
    Assert-SafeTree $stage
    Assert-SafeTree $Target
    & robocopy.exe $payload $Target /E /XJ /IS /IT /XF "Dora-Bench.exe" /R:2 /W:1 /NJH /NJS /NP | Out-Null
    $code = $LASTEXITCODE
    if ($code -ge 8) { throw "robocopy failed with exit code $code" }
    # Shortcuts to the old name must not start an old version.
    $old = Join-Path $Target "Dora-Bench.exe"
    if (Test-Path -LiteralPath $old) { Copy-Item -LiteralPath (Join-Path $Target "Meridian.exe") -Destination $old -Force }
    $Exe = Join-Path $Target "Meridian.exe"
    Assert-SafeTree $Exe
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $Zip -Force -ErrorAction SilentlyContinue
    Write-Log "updated $Target; starting $Exe"
    Start-Process -FilePath $Exe -WorkingDirectory $Target
} catch {
    if (-not $safeLog) { exit 1 }
    Assert-SafeTree $Target
    Write-Log ("FAILED: " + $_.Exception.Message)
    try {
        if (Test-Path -LiteralPath $Exe) { Assert-SafeTree $Exe } else { Assert-SafeTree ([IO.Path]::GetDirectoryName($Exe)) -ParentsOnly }
        Start-Process -FilePath $Exe -WorkingDirectory $Target
    } catch { }
    exit 1
} finally {
    if (Test-Path -LiteralPath $stage) { Assert-SafeTree $stage; Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
}
"#);

/// The signed update archive is a Windows program.
fn only_on_windows() -> Result<(), String> {
    if cfg!(windows) { return Ok(()); }
    Err("In-app updates are for Windows. On Linux, download the new AppImage from GitHub Releases.".into())
}

fn error_text(err: impl std::fmt::Display) -> String {
    let text = err.to_string();
    if text.contains("404") || text.to_ascii_lowercase().contains("not found") {
        "No update manifest has been published yet.".to_string()
    } else {
        format!("Update check failed: {}", text)
    }
}

/// A downloaded release ZIP must be the portable Meridian archive and may not contain paths
/// that escape its one folder.
fn validate_portable_release_zip(bytes: &[u8]) -> Result<(), String> {
    const MAX_ENTRIES: usize = 2000;
    const MAX_UNCOMPRESSED: u64 = 1024 * 1024 * 1024;
    if bytes.len() > MAX_UPDATE_BYTES {
        return Err("The update package is larger than 512 MB.".into());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| format!("The update package is not a valid ZIP: {}", err))?;
    if archive.len() > MAX_ENTRIES {
        return Err("The update package has too many files.".into());
    }
    let mut has_exe = false;
    let mut root = None;
    let mut total_uncompressed: u64 = 0;
    let mut seen = std::collections::HashSet::new();
    for i in 0..archive.len() {
        let file = archive.by_index(i).map_err(|err| format!("Could not read the update package: {}", err))?;
        let raw = file.name().map_err(|err| format!("Could not read the update package: {}", err))?.replace('\\', "/");
        if file.is_symlink() {
            return Err(format!("Symlink not allowed in update package: {}", raw));
        }
        let is_dir = raw.ends_with('/');
        let trimmed = raw.trim_end_matches('/');
        if !seen.insert(trimmed.to_ascii_lowercase()) {
            return Err(format!("Duplicate entry in the update package: {}", raw));
        }
        if is_dir && RELEASE_ROOTS.contains(&trimmed) {
            if root.get_or_insert_with(|| trimmed.to_string()) != trimmed {
                return Err(format!("Unexpected file in the update package: {}", raw));
            }
            continue;
        }
        let (folder, rel) = trimmed.split_once('/').filter(|(folder, _)| RELEASE_ROOTS.contains(folder))
            .ok_or_else(|| format!("Unexpected file in the update package: {}", raw))?;
        if root.get_or_insert_with(|| folder.to_string()) != folder {
            return Err(format!("Unexpected file in the update package: {}", raw));
        }
        if rel.is_empty()
            || rel.starts_with('/')
            || rel.contains(':')
            || rel.split('/').any(|part| part.is_empty() || part == "." || part == ".." || part.ends_with('.') || part.ends_with(' '))
        {
            return Err(format!("Unsafe path in the update package: {}", raw));
        }
        if is_dir { continue; }
        total_uncompressed = total_uncompressed.saturating_add(file.size());
        if total_uncompressed > MAX_UNCOMPRESSED {
            return Err("The update package expands past 1 GB.".into());
        }
        if rel == RELEASE_EXE { has_exe = true; }
    }
    if !has_exe {
        return Err("The update package has no Meridian.exe.".into());
    }
    Ok(())
}

fn ensure_writable_folder(dir: &Path) -> Result<(), String> {
    let probe = dir.join(format!(".meridian-update-probe-{}.tmp", std::process::id()));
    let opened = fs::OpenOptions::new().write(true).create_new(true).open(&probe);
    match opened {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(err) => Err(format!("The Meridian folder {} cannot be updated: {}", dir.display(), err)),
    }
}

fn busy_message() -> &'static str {
    "Stop the active run or build before installing an update."
}

fn app_is_busy(state: &crate::AppState) -> bool {
    let job = state.job_pid.lock().ok().map(|pid| pid.is_some()).unwrap_or(false);
    let build = state.build_active.lock().map(|active| *active).unwrap_or(false);
    let build_pid = state.build_pid.lock().ok().map(|pid| pid.is_some()).unwrap_or(false);
    job || build || build_pid || crate::run_record::runs().elsewhere().is_some()
}

/// Where the archive, the helper and its log wait until Meridian has closed. The helper runs with Meridian's rights.
/// When Meridian runs elevated under another account than the person at the screen, its data folder is that
/// person's, who could then change the helper before it starts. So the files wait in the folder of Meridian's own
/// account. `own_local`: the LOCALAPPDATA of this process.
fn staging_folder(app_data: &Path, behind_elevation: bool, own_local: Option<&Path>) -> Result<PathBuf, String> {
    if !behind_elevation { return Ok(app_data.join("updates")); }
    match own_local.filter(|local| local.is_absolute()) {
        Some(local) => Ok(local.join("Meridian").join("updates")),
        // Never the shared folder instead: nothing is installed.
        None => Err("Meridian runs as an administrator and did not find the data folder of that account (LOCALAPPDATA), so the update was not installed. Download the latest ZIP from GitHub Releases.".into()),
    }
}

#[cfg(windows)]
fn system_powershell() -> PathBuf {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len > 0 && len < buf.len() {
        let candidate = PathBuf::from(String::from_utf16_lossy(&buf[..len]))
            .join(r"WindowsPowerShell\v1.0\powershell.exe");
        if candidate.is_file() { return candidate; }
    }
    PathBuf::from("powershell.exe")
}

#[cfg(not(windows))]
fn system_powershell() -> PathBuf { PathBuf::from("powershell.exe") }

/// The start of the update helper. The app and the test share it, so that the test covers the real flags.
fn helper_command(script: &Path, zip: &Path, sha256: &str, target: &Path, exe: &Path, wait_pid: u32, log: &Path) -> Command {
    let mut command = Command::new(system_powershell());
    command
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
        .arg(script)
        .arg("-Zip").arg(zip)
        .arg("-Sha256").arg(sha256)
        .arg("-Target").arg(target)
        .arg("-Exe").arg(exe)
        .arg("-WaitPid").arg(wait_pid.to_string())
        .arg("-Log").arg(log)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Started from PowerShell 7, the app has its module path, and Windows PowerShell cannot unpack the archive with those modules.
    command.env_remove("PSModulePath");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Not DETACHED_PROCESS: without a console, powershell.exe exits with code 0 and never runs the script.
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[tauri::command]
pub(crate) async fn check_for_app_update(app: AppHandle) -> Result<Value, String> {
    only_on_windows()?;
    let beta = crate::beta_updates_enabled(&crate::read_state());
    let channel = if beta { "beta" } else { "stable" };
    let endpoints = endpoints_for_channel(beta)?;
    let update = app
        .updater_builder()
        .endpoints(endpoints)
        .map_err(|err| error_text(err))?
        .build()
        .map_err(|err| error_text(err))?
        .check()
        .await
        .map_err(|err| error_text(err))?;
    Ok(match update {
        None => json!({
            "ok": true,
            "available": false,
            "channel": channel,
            "currentVersion": env!("CARGO_PKG_VERSION"),
        }),
        Some(update) => json!({
            "ok": true,
            "available": true,
            "channel": channel,
            "version": update.version,
            "currentVersion": update.current_version,
            "notes": update.body.unwrap_or_default(),
            "date": update.date.map(|date| date.to_string()),
            "downloadUrl": update.download_url.as_str(),
        }),
    })
}

#[tauri::command]
pub(crate) async fn install_app_update(app: AppHandle) -> Result<Value, String> {
    only_on_windows()?;
    let state = app.state::<crate::AppState>();
    if app_is_busy(&state) { return Err(busy_message().into()); }

    let exe = std::env::current_exe().map_err(|err| format!("Could not find Meridian's exe: {}", err))?;
    if !exe.file_name().and_then(|name| name.to_str()).is_some_and(|name| [RELEASE_EXE, OLD_EXE].contains(&name)) {
        return Err("In-app updates are for the packaged Meridian release. Download the latest ZIP from GitHub Releases.".into());
    }
    let target = exe.parent().map(Path::to_path_buf)
        .ok_or("Could not find Meridian's folder.")?;
    ensure_writable_folder(&target)?;

    let beta = crate::beta_updates_enabled(&crate::read_state());
    let endpoints = endpoints_for_channel(beta)?;
    let update = app
        .updater_builder()
        .endpoints(endpoints)
        .map_err(|err| error_text(err))?
        .build()
        .map_err(|err| error_text(err))?
        .check()
        .await
        .map_err(|err| error_text(err))?
        .ok_or("Meridian is already up to date.")?;

    if update.download_url.scheme() != "https" {
        return Err("Refusing non-HTTPS update download URL.".into());
    }
    let bytes = update
        .download(|_chunk, _total| {}, || {})
        .await
        .map_err(|err| format!("Could not download the update: {}", err))?;
    validate_portable_release_zip(&bytes)?;

    if app_is_busy(&state) { return Err(busy_message().into()); }

    let own_local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let updates = staging_folder(&crate::app_data_dir(), crate::session_user::behind_elevation().is_some(), own_local.as_deref())?;
    fs::create_dir_all(&updates).map_err(|err| format!("Could not create {}: {}", updates.display(), err))?;
    let zip_path = updates.join(format!("Meridian-{}-update.zip", update.version));
    let script_path = updates.join("apply-update.ps1");
    let log_path = updates.join("apply-update.log");
    fs::write(&zip_path, &bytes).map_err(|err| format!("Could not save the update: {}", err))?;
    let zip_sha256 = crate::receipt::sha256_file(&zip_path)
        .map_err(|err| format!("Could not hash the update: {}", err))?;
    fs::write(&script_path, UPDATE_HELPER).map_err(|err| format!("Could not save the updater: {}", err))?;
    let _ = fs::write(&log_path, "");

    let mut command = helper_command(&script_path, &zip_path, &zip_sha256, &target, &exe, std::process::id(), &log_path);
    let child = command.spawn().map_err(|err| format!("Could not start the updater: {}", err))?;
    drop(child);

    let exiting = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(600)).await;
        exiting.exit(0);
    });
    Ok(json!({
        "ok": true,
        "installing": true,
        "version": update.version,
        "message": format!("Installing Meridian {}. It will close and restart to finish.", update.version),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn release_zip(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn accepts_the_download_and_the_update_archive() {
        for root in RELEASE_ROOTS {
            let names = ["Meridian.exe", "activity-kit/Start-Bench.ps1", "runner/CREDITS.md"].map(|name| format!("{root}/{name}"));
            assert!(validate_portable_release_zip(&release_zip(&names.each_ref().map(|name| (name.as_str(), "MZ")))).is_ok(), "{root}");
        }
    }

    #[test]
    fn rejects_unexpected_or_unsafe_entries() {
        let refused = |entries: &[(&str, &str)]| validate_portable_release_zip(&release_zip(entries)).unwrap_err();
        assert!(refused(&[("freecam.json", "{}"), ("Meridian/Meridian.exe", "MZ")]).contains("Unexpected file"));
        assert!(refused(&[("Other/Meridian.exe", "MZ")]).contains("Unexpected file"));
        assert!(refused(&[("Meridian/Meridian.exe", "MZ"), ("Dora Bench/Dora-Bench.exe", "MZ")]).contains("Unexpected file"), "one folder only");
        assert!(refused(&[("Meridian/../evil.txt", "x"), ("Meridian/Meridian.exe", "MZ")]).contains("Unsafe path"));
        assert!(refused(&[("Meridian/../escape/", ""), ("Meridian/Meridian.exe", "MZ")]).contains("Unsafe path"));
        assert!(refused(&[("Meridian/activity-kit/Start-Bench.ps1", "# kit")]).contains("Meridian.exe"));
        assert!(refused(&[("Dora Bench/Dora-Bench.exe", "MZ")]).contains("Meridian.exe"), "a release from before the new name");
        assert!(validate_portable_release_zip(&release_zip(&[
            ("Meridian/", ""), ("Meridian/activity-kit/", ""), ("Meridian/Meridian.exe", "MZ"),
        ])).is_ok(), "safe directory entries stay accepted");
        assert!(validate_portable_release_zip(b"not a zip").is_err());
    }

    /// Older copies cannot install any update, so new versions must stay out of the manifest that those copies read.
    #[test]
    fn new_versions_have_their_own_manifest() {
        let config: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let endpoints = config["plugins"]["updater"]["endpoints"].as_array().unwrap();
        assert!(!endpoints.is_empty());
        for url in endpoints { assert!(url.as_str().unwrap().ends_with("/updater/meridian-latest.json"), "{url}"); }
        assert!(include_str!("../../tools/package.py").contains("MANIFEST = \"meridian-latest.json\""), "package.py writes another file");
    }

    #[test]
    fn beta_channel_switches_to_beta_manifest() {
        let stable = endpoints_for_channel(false).unwrap();
        let beta = endpoints_for_channel(true).unwrap();
        assert_eq!(stable.len(), 2);
        assert_eq!(beta.len(), 2);
        assert!(stable.iter().all(|u| u.as_str().ends_with("/updater/meridian-latest.json")));
        assert!(beta.iter().all(|u| u.as_str().ends_with("/updater/meridian-beta.json")));
    }

    /// A standard user who gave an administrator's password has Meridian's data in their own folder. The helper
    /// runs as that administrator, so it must not wait where the standard user can write.
    #[cfg(windows)]
    #[test]
    fn the_helper_waits_where_only_meridians_own_account_can_write() {
        let (shared, own) = (Path::new(r"D:\Profiles\guest\Local\Meridian"), Path::new(r"D:\Profiles\admin\Local"));
        assert_eq!(staging_folder(shared, false, Some(own)).unwrap(), shared.join("updates"), "one account: its own data folder, as before");
        assert_eq!(staging_folder(shared, false, None).unwrap(), shared.join("updates"));
        assert_eq!(staging_folder(shared, true, Some(own)).unwrap(), own.join("Meridian").join("updates"));
        for unknown in [None, Some(Path::new("Local"))] {
            assert!(staging_folder(shared, true, unknown).unwrap_err().contains("was not installed"), "never the shared folder: {unknown:?}");
        }
    }

    /// Runs the helper on a folder. It writes down what it would start.
    #[cfg(windows)]
    fn update(archive: &[(&str, &str)], installed: &[(&str, &str)]) -> crate::build_repairs::ScratchFolder {
        let (dir, status) = run_update(archive, installed, None);
        assert!(status.success(), "{status}");
        dir
    }

    /// `in_use`: a file of the installed folder that another program has open during the update.
    #[cfg(windows)]
    fn run_update(archive: &[(&str, &str)], installed: &[(&str, &str)], in_use: Option<&str>) -> (crate::build_repairs::ScratchFolder, std::process::ExitStatus) {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = crate::build_repairs::ScratchFolder::new("update").unwrap();
        let target = dir.0.join("Dora Bench");
        fs::create_dir_all(&target).unwrap();
        for (name, body) in installed { fs::write(target.join(name), body).unwrap(); }
        fs::write(dir.0.join("update.zip"), release_zip(archive)).unwrap();
        let digest = crate::receipt::sha256_file(&dir.0.join("update.zip")).unwrap();
        let start = "Start-Process -FilePath $Exe -WorkingDirectory $Target";
        assert_eq!(UPDATE_HELPER.matches("Start-Process").count(), UPDATE_HELPER.matches(start).count());
        // The test does not wait half a minute for a program that stays open.
        let wait = "[int]$LockWait = 30";
        assert_eq!(UPDATE_HELPER.matches(wait).count(), 1);
        fs::write(dir.0.join("apply.ps1"), UPDATE_HELPER.replace(start, "Write-Log \"started $Exe\"").replace(wait, "[int]$LockWait = 1")).unwrap();
        let _open = in_use.map(|name| fs::OpenOptions::new().read(true).share_mode(0).open(target.join(name)).unwrap());
        // No process has this id.
        let status = helper_command(&dir.0.join("apply.ps1"), &dir.0.join("update.zip"), &digest, &target, &target.join("Dora-Bench.exe"), 999_999_999, &dir.0.join("log.txt"))
            .status().unwrap();
        (dir, status)
    }

    /// A Meridian.exe that is still open stops the update before the first file: the old program with the new kit
    /// and runner beside it is an install that nobody tested.
    #[cfg(windows)]
    #[test]
    fn a_program_that_is_still_open_leaves_the_folder_as_it_was() {
        let archive = [("Dora Bench/Meridian.exe", "new"), ("Dora Bench/LICENSE", "new"), ("Dora Bench/runner/meridian-runner.exe", "new"),
            ("Dora Bench/activity-kit/Start-Bench.ps1", "new")];
        let installed = [("Meridian.exe", "old"), ("LICENSE", "old")];
        let (dir, status) = run_update(&archive, &installed, Some("Meridian.exe"));
        assert_eq!(status.code(), Some(1));
        let target = dir.0.join("Dora Bench");
        for (name, body) in installed { assert_eq!(fs::read_to_string(target.join(name)).unwrap(), body, "{name}"); }
        assert!(!target.join("runner").exists() && !target.join("activity-kit").exists(), "nothing new was copied");
        let log = fs::read_to_string(dir.0.join("log.txt")).unwrap();
        assert!(log.contains("FAILED: nothing was changed") && log.contains("Meridian.exe") && log.contains("started "), "{log}");

        // The same update goes through when nothing has the program open.
        let (dir, status) = run_update(&archive, &installed, None);
        assert!(status.success(), "{status}");
        assert_eq!(fs::read_to_string(dir.0.join("Dora Bench").join("runner").join("meridian-runner.exe")).unwrap(), "new");
    }

    #[cfg(windows)]
    #[test]
    fn a_changed_update_archive_is_rejected_before_extracting() {
        let dir = crate::build_repairs::ScratchFolder::new("update-hash").unwrap();
        let target = dir.0.join("Dora Bench");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("Meridian.exe"), "old").unwrap();
        let zip = dir.0.join("update.zip");
        fs::write(&zip, release_zip(&[("Dora Bench/Meridian.exe", "new")])).unwrap();
        let script = dir.0.join("apply.ps1");
        let start = "Start-Process -FilePath $Exe -WorkingDirectory $Target";
        let wait = "[int]$LockWait = 30";
        fs::write(&script, UPDATE_HELPER.replace(start, "Write-Log \"started $Exe\"").replace(wait, "[int]$LockWait = 1")).unwrap();
        let status = helper_command(&script, &zip, &"0".repeat(64), &target, &target.join("Dora-Bench.exe"), 999_999_999, &dir.0.join("log.txt"))
            .status().unwrap();
        assert_eq!(status.code(), Some(1));
        assert_eq!(fs::read_to_string(target.join("Meridian.exe")).unwrap(), "old");
        let log = fs::read_to_string(dir.0.join("log.txt")).unwrap();
        assert!(log.contains("Update archive changed after verification"), "{log}");
    }

    #[cfg(windows)]
    #[test]
    fn the_helper_updates_folders_of_both_names() {
        let archive = [("Dora Bench/Meridian.exe", "new"), ("Dora Bench/Dora-Bench.exe", "new"), ("Dora Bench/LICENSE", "text")];
        let read = |dir: &crate::build_repairs::ScratchFolder, name: &str| fs::read_to_string(dir.0.join("Dora Bench").join(name)).ok();
        let old = update(&archive, &[("Dora-Bench.exe", "old"), ("own.txt", "mine")]);
        for name in ["Meridian.exe", "Dora-Bench.exe"] { assert_eq!(read(&old, name).as_deref(), Some("new"), "{name}"); }
        assert_eq!(read(&old, "own.txt").as_deref(), Some("mine"));
        let log = fs::read_to_string(old.0.join("log.txt")).expect("the helper did not run");
        assert!(log.trim_end().ends_with("Meridian.exe") && log.contains("started ") && !log.contains("FAILED"), "{log}");
        let new = update(&archive, &[("Meridian.exe", "old")]);
        assert_eq!(read(&new, "Meridian.exe").as_deref(), Some("new"));
        assert_eq!(read(&new, "Dora-Bench.exe"), None, "a new install does not get the old name");
    }
}

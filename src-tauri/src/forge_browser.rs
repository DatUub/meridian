//! Build Browser: lists the build repositories on git.gtahub.st and reads the
//! details of the rows on screen (latest release or tag, OS and GPU support).
//! It only runs when the user opens the browser or presses Refresh; nothing is
//! fetched at startup.
use super::*;
use crate::family;
use std::collections::HashMap;
use std::sync::LazyLock;

const FORGE_API: &str = "https://git.gtahub.st/api/v1";
const FORGE_PAGE_SIZE: usize = 50;
const FORGE_MAX_PAGES: u32 = 80;
const FORGE_WORKERS: u32 = 6;
const FORGE_TIMEOUT: &str = "30";

/// What one repo row answers: fetched once per session.
static DETAILS_CACHE: LazyLock<Mutex<HashMap<String, Value>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn curl_program() -> &'static str {
    if cfg!(windows) { "curl.exe" } else { "curl" }
}

fn curl_bytes(url: &str, extra: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new(curl_program());
    {
        let cmd = no_window(&mut command);
        cmd.args(["--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--proto-redir", "=https"]);
        cmd.args(["--retry", "2", "--connect-timeout", "15", "--max-time", FORGE_TIMEOUT]);
        cmd.args(extra);
        cmd.args(["--url", url]);
        cmd.stdin(std::process::Stdio::null());
    }
    let output = command.output().map_err(|err| format!("Could not start curl: {err}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(if detail.is_empty() { "git.gtahub.st did not answer".to_string() } else { detail })
}

fn fetch_forge_page(page: u32) -> Result<Vec<Value>, String> {
    let url = format!("{FORGE_API}/repos/search?limit={FORGE_PAGE_SIZE}&page={page}&sort=updated&order=desc");
    let body = curl_bytes(&url, &[])?;
    let parsed: Value = serde_json::from_slice(&body)
        .map_err(|err| format!("git.gtahub.st sent an unreadable repository list: {err}"))?;
    Ok(parsed.get("data").and_then(Value::as_array).cloned().unwrap_or_default())
}

/// All public repositories of git.gtahub.st, a few pages at a time. Stops at
/// the first short page, so the usual scan is about 30 requests over 5 rounds.
fn fetch_forge_repos() -> Result<Vec<Value>, String> {
    let mut repos: Vec<Value> = Vec::new();
    let mut next_page: u32 = 1;
    while next_page <= FORGE_MAX_PAGES {
        let pages: Vec<u32> = (next_page..(next_page + FORGE_WORKERS).min(FORGE_MAX_PAGES + 1)).collect();
        let answers: Vec<Result<Vec<Value>, String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = pages.iter().map(|page| {
                let page = *page;
                scope.spawn(move || fetch_forge_page(page))
            }).collect();
            handles.into_iter().map(|handle| {
                handle.join().unwrap_or_else(|_| Err("A git.gtahub.st request stopped unexpectedly.".to_string()))
            }).collect()
        });
        let mut short_page = false;
        for answer in answers {
            let items = answer?;
            if items.len() < FORGE_PAGE_SIZE { short_page = true; }
            repos.extend(items);
        }
        if short_page { break; }
        next_page += FORGE_WORKERS;
    }
    Ok(repos)
}

fn normalize_url(url: &str) -> String {
    let lower = url.trim().to_ascii_lowercase();
    let without_scheme = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://")).unwrap_or(lower.as_str());
    let without_www = without_scheme.strip_prefix("www.").unwrap_or(without_scheme);
    without_www.trim_end_matches('/').trim_end_matches(".git").to_ascii_lowercase()
}

fn repo_matches_source(full_name: &str, description: &str, clone_url: &str, source: &str) -> bool {
    let source = normalize_url(source);
    if source.is_empty() { return false; }
    if normalize_url(clone_url) == source { return true; }
    let description = description.to_ascii_lowercase();
    if !description.is_empty() && description.contains(source.as_str()) { return true; }
    let lowered_full = full_name.to_ascii_lowercase();
    let full_suffix = format!("/{lowered_full}");
    if source.ends_with(full_suffix.as_str()) { return true; }
    if let Some(rest) = full_name.strip_prefix("github/") {
        let encoded = rest.replace("--", "/").to_ascii_lowercase();
        let encoded_suffix = format!("/{encoded}");
        if !encoded.is_empty() && (source == encoded || source.ends_with(encoded_suffix.as_str())) { return true; }
    }
    false
}

fn display_name(repo_name: &str) -> String {
    match repo_name.rsplit_once("--") {
        Some((_, tail)) if !tail.trim().is_empty() => tail.trim().to_string(),
        _ => repo_name.trim().to_string(),
    }
}

fn infer_os(text: &str) -> &'static str {
    let lower = text.to_ascii_lowercase();
    let linux = ["linux", "proton", "steam deck", "appimage"].iter().any(|word| lower.contains(*word));
    if linux { "Windows · Linux" } else { "Windows" }
}

fn infer_gpus(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let mut gpus = Vec::new();
    if ["nvidia", "geforce", "rtx", "gtx", "cuda", "dlss"].iter().any(|word| lower.contains(*word)) {
        gpus.push("NVIDIA".to_string());
    }
    if ["amd", "radeon", "rdna"].iter().any(|word| lower.contains(*word)) {
        gpus.push("AMD".to_string());
    }
    if ["intel", "xess", "arc a", "arc b", "arc gpu"].iter().any(|word| lower.contains(*word)) {
        gpus.push("Intel".to_string());
    }
    gpus
}

fn safe_full_name(full_name: &str) -> Result<String, String> {
    let trimmed = full_name.trim();
    let parts: Vec<&str> = trimmed.split('/').collect();
    let valid = parts.len() == 2 && parts.iter().all(|part| {
        !part.is_empty()
            && part != &"."
            && part != &".."
            && part.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    });
    if valid { Ok(trimmed.to_string()) } else { Err("Unknown repository.".to_string()) }
}

fn browse_forge_builds_blocking() -> Result<Value, String> {
    let repos = fetch_forge_repos()?;
    let scanned = repos.len();
    let st = read_state();
    let project = active_project(&st);
    let cards = project_builds(project);
    let local: Vec<(String, String, bool)> = cards.iter().filter_map(|card| {
        let source = card.get("source").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if source.is_empty() { return None; }
        let slug = card.get("slug").and_then(Value::as_str).unwrap_or("").to_string();
        let installed = card.get("installed").and_then(Value::as_bool).unwrap_or(false);
        Some((slug, source, installed))
    }).collect();
    let mut builds = Vec::new();
    for repo in repos {
        let repo_name = repo.get("name").and_then(Value::as_str).unwrap_or("").trim();
        let full_name = repo.get("full_name").and_then(Value::as_str).unwrap_or("").trim();
        if repo_name.is_empty() || full_name.is_empty() { continue; }
        let description = repo.get("description").and_then(Value::as_str).unwrap_or("");
        let website = repo.get("website").and_then(Value::as_str).unwrap_or("");
        let topics = repo.get("topics").and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        let family_name = family::resolve_family(&[repo_name, description, full_name, website, topics.as_str()]);
        if family_name == "unknown" { continue; }
        let clone_url = repo.get("clone_url").and_then(Value::as_str).unwrap_or("").trim();
        let html_url = repo.get("html_url").and_then(Value::as_str).unwrap_or("").trim();
        if clone_url.is_empty() { continue; }
        let owner = repo.get("owner").and_then(|value| value.get("login")).and_then(Value::as_str).unwrap_or("");
        let mut in_meridian = false;
        let mut installed = false;
        let mut installed_slug = String::new();
        for (slug, source, is_installed) in &local {
            if repo_matches_source(full_name, description, clone_url, source) {
                in_meridian = true;
                if *is_installed {
                    installed = true;
                    installed_slug = slug.clone();
                    break;
                }
            }
        }
        let meta_text = format!("{repo_name} {description} {topics}");
        let full_text = format!("{meta_text} {website}");
        let gpus = infer_gpus(&full_text);
        let os = infer_os(&full_text);
        builds.push(json!({
            "name": display_name(repo_name),
            "repoName": repo_name,
            "fullName": full_name,
            "owner": owner,
            "description": description,
            "cloneUrl": clone_url,
            "htmlUrl": html_url,
            "family": family_name,
            "os": os,
            "gpus": gpus,
            "installed": installed,
            "installedSlug": installed_slug,
            "inMeridian": in_meridian,
            "stars": repo.get("stars_count").and_then(Value::as_u64).unwrap_or(0),
            "updatedAt": repo.get("updated_at").and_then(Value::as_str).unwrap_or(""),
            "language": repo.get("language").and_then(Value::as_str).unwrap_or(""),
        }));
    }
    let build_count = builds.len();
    Ok(json!({
        "ok": true,
        "builds": builds,
        "buildCount": build_count,
        "scanned": scanned,
        "source": "https://git.gtahub.st/explore/repos",
    }))
}

fn forge_repo_details_blocking(full_name: &str) -> Result<Value, String> {
    let mut version = String::new();
    let releases_url = format!("{FORGE_API}/repos/{full_name}/releases?limit=1");
    if let Ok(body) = curl_bytes(&releases_url, &[]) {
        if let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(&body) {
            if let Some(tag) = items.first().and_then(|item| item.get("tag_name")).and_then(Value::as_str) {
                version = tag.trim().to_string();
            }
        }
    }
    if version.is_empty() {
        let tags_url = format!("{FORGE_API}/repos/{full_name}/tags?limit=1");
        if let Ok(body) = curl_bytes(&tags_url, &[]) {
            if let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(&body) {
                if let Some(tag) = items.first().and_then(|item| item.get("name")).and_then(Value::as_str) {
                    version = tag.trim().to_string();
                }
            }
        }
    }
    let mut readme = String::new();
    let readme_url = format!("{FORGE_API}/repos/{full_name}/raw/README.md");
    if let Ok(bytes) = curl_bytes(&readme_url, &["--max-filesize", "262144"]) {
        let end = bytes.len().min(131072);
        readme = String::from_utf8_lossy(&bytes[..end]).into_owned();
    }
    let os = if readme.is_empty() { String::new() } else { infer_os(&readme).to_string() };
    let gpus = if readme.is_empty() { Vec::new() } else { infer_gpus(&readme) };
    Ok(json!({
        "ok": true,
        "fullName": full_name,
        "version": version,
        "os": os,
        "gpus": gpus,
    }))
}

#[tauri::command]
pub(crate) async fn browse_forge_builds() -> Result<Value, String> {
    crate::app_diag_log("browse_forge_builds start");
    let answer = tauri::async_runtime::spawn_blocking(browse_forge_builds_blocking)
        .await
        .map_err(|err| format!("Build browser failed: {err}"))?;
    crate::app_diag_log(&format!("browse_forge_builds end ok={}", answer.is_ok()));
    answer
}

#[tauri::command]
pub(crate) async fn forge_repo_details(full_name: String) -> Result<Value, String> {
    let key = safe_full_name(&full_name)?;
    if let Some(hit) = DETAILS_CACHE.lock().ok().and_then(|cache| cache.get(&key).cloned()) {
        return Ok(hit);
    }
    let lookup = key.clone();
    let answer = tauri::async_runtime::spawn_blocking(move || forge_repo_details_blocking(&lookup))
        .await
        .map_err(|err| format!("Could not read {key}: {err}"))??;
    if let Ok(mut cache) = DETAILS_CACHE.lock() { cache.insert(key, answer.clone()); }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forge_urls_and_names_are_readable() {
        assert_eq!(normalize_url("https://github.com/lewisdoesstuff/qfv/"), "github.com/lewisdoesstuff/qfv");
        assert_eq!(normalize_url("https://GitHub.com/lewisdoesstuff/qfv.git"), "github.com/lewisdoesstuff/qfv");
        assert_eq!(display_name("git.getmandy.ch--Mandy--Mandy"), "Mandy");
        assert_eq!(display_name("vodka-continued"), "vodka-continued");
        assert_eq!(safe_full_name("Mandy/Mandy").unwrap(), "Mandy/Mandy");
        assert!(safe_full_name("Mandy/Mandy?x=1").is_err());
        assert!(safe_full_name("../etc").is_err());
    }

    #[test]
    fn forge_infers_os_and_gpu_from_repo_text() {
        assert_eq!(infer_os("Darner on Windows PCs"), "Windows");
        assert_eq!(infer_os("Vodka for Linux with a Proton launcher"), "Windows · Linux");
        let found = infer_gpus("PC runtime with AMD and NVIDIA builds");
        let gpus: Vec<&str> = found.iter().map(String::as_str).collect();
        assert_eq!(gpus, ["NVIDIA", "AMD"]);
        assert!(infer_gpus("A Vulkan-native layer").is_empty());
    }

    #[test]
    fn forge_matches_github_mirrors_and_clone_urls() {
        let full = "github/lewisdoesstuff--qfv";
        let src = "https://github.com/lewisdoesstuff/qfv";
        assert!(repo_matches_source(full, "", "https://git.gtahub.st/github/lewisdoesstuff--qfv.git", src));
        assert!(repo_matches_source("ClemEsBot1/vodka-continued", "", "https://git.gtahub.st/ClemEsBot1/vodka-continued.git", "https://git.gtahub.st/ClemEsBot1/vodka-continued"));
        assert!(!repo_matches_source("TrustNo1/Darner", "", "https://git.gtahub.st/TrustNo1/Darner.git", "https://github.com/example/other"));
    }
}

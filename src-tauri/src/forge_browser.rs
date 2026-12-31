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

/// What one repo row answers: fetched once, until the list is loaded again. An answer with a failed request is not in it.
static DETAILS_CACHE: LazyLock<Mutex<HashMap<String, Value>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// More than any answer of the site.
const MOST_BYTES: u64 = 32 << 20;

fn curl_bytes(url: &str, extra: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new(hw_meta::windows_tool("curl"));
    {
        let cmd = no_window(&mut command);
        // No redirects: the answer is the API's own, from the host that was asked.
        cmd.args(["--silent", "--show-error", "--fail", "--proto", "=https"]);
        cmd.args(["--retry", "2", "--connect-timeout", "15", "--max-time", FORGE_TIMEOUT, "--max-filesize", &MOST_BYTES.to_string()]);
        cmd.args(extra);
        cmd.args(["--url", url]);
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    }
    let mut child = command.spawn().map_err(|err| format!("Could not start curl: {err}"))?;
    // An older curl checks the size only when the server tells it in advance, so it is counted here as well.
    let mut body = Vec::new();
    let read = child.stdout.take().map_or(Ok(0), |out| std::io::Read::read_to_end(&mut std::io::Read::take(out, MOST_BYTES + 1), &mut body));
    if read.is_err() || body.len() as u64 > MOST_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return Err("The answer could not be read, or it is far too large.".to_string());
    }
    let output = child.wait_with_output().map_err(|err| format!("curl stopped: {err}"))?;
    if output.status.success() {
        return Ok(body);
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

/// Whether the text names this repository, and not only one whose address begins or ends the same: foo/bar is not
/// in foo/bar-nvidia. Both are lower case, and `address` comes from `normalize_url`.
fn names_address(text: &str, address: &str) -> bool {
    let in_name = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_');
    text.match_indices(address).any(|(at, _)| {
        let before = &text[..at];
        let before = before.strip_suffix("www.").unwrap_or(before);
        if before.ends_with(|ch: char| in_name(ch) || ch == '.') { return false; }
        let after = &text[at + address.len()..];
        let after = after.strip_prefix(".git").unwrap_or(after);
        // A dot belongs to the name when the name goes on after it, and otherwise ends a sentence.
        !after.strip_prefix('.').unwrap_or(after).starts_with(in_name)
    })
}

fn repo_matches_source(full_name: &str, description: &str, clone_url: &str, source: &str) -> bool {
    let source = normalize_url(source);
    if source.is_empty() { return false; }
    if normalize_url(clone_url) == source { return true; }
    if names_address(&description.to_ascii_lowercase(), &source) { return true; }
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
            && !part.starts_with('-')
            && !part.ends_with('.')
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
        if !valid_source(clone_url.trim_end_matches('/'), "") { continue; }
        let owner = repo.get("owner").and_then(|value| value.get("login")).and_then(Value::as_str).unwrap_or("");
        let mut in_meridian = false;
        let mut installed = false;
        let mut installed_slug = String::new();
        // All of them: the native window looks which ones are still there after a build was removed.
        let mut meridian_slugs: Vec<&str> = Vec::new();
        for (slug, source, is_installed) in &local {
            if repo_matches_source(full_name, description, clone_url, source) {
                in_meridian = true;
                meridian_slugs.push(slug);
                if *is_installed && !installed {
                    installed = true;
                    installed_slug = slug.clone();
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
            "trusted": false,
            "htmlUrl": html_url,
            "family": family_name,
            "os": os,
            "gpus": gpus,
            "installed": installed,
            "installedSlug": installed_slug,
            "inMeridian": in_meridian,
            "meridianSlugs": meridian_slugs,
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

/// Errors of curl that say something about the repository: it does not have this (404), or its README is over the
/// size limit (63). All others are a request that failed.
fn is_an_answer(err: &str) -> bool {
    err.contains("returned error: 404") || err.contains("curl: (63)")
}

/// The name of the first release or tag in a list, empty when the repository has none. `Err` for a failed request.
fn first_name(list: Result<Vec<u8>, String>, key: &str) -> Result<String, String> {
    let body = match list {
        Ok(body) => body,
        Err(err) if is_an_answer(&err) => return Ok(String::new()),
        Err(err) => return Err(err),
    };
    let items: Vec<Value> = serde_json::from_slice(&body).map_err(|err| err.to_string())?;
    Ok(items.first().and_then(|item| item.get(key)).and_then(Value::as_str).unwrap_or("").trim().to_string())
}

/// The details of one row, and whether every request was answered: only then they may be kept. `fetch` is `curl_bytes`.
fn forge_repo_details_blocking(full_name: &str, fetch: impl Fn(&str, &[&str]) -> Result<Vec<u8>, String>) -> (Value, bool) {
    let mut answered = true;
    let mut version = String::new();
    for (list, key) in [("releases", "tag_name"), ("tags", "name")] {
        if !version.is_empty() { break; }
        match first_name(fetch(&format!("{FORGE_API}/repos/{full_name}/{list}?limit=1"), &[]), key) {
            Ok(name) => version = name,
            Err(_) => answered = false,
        }
    }
    let mut readme = String::new();
    let readme_url = format!("{FORGE_API}/repos/{full_name}/raw/README.md");
    match fetch(&readme_url, &["--max-filesize", "262144"]) {
        Ok(bytes) => {
            let end = bytes.len().min(131072);
            readme = String::from_utf8_lossy(&bytes[..end]).into_owned();
        }
        Err(err) => answered &= is_an_answer(&err),
    }
    let os = if readme.is_empty() { String::new() } else { infer_os(&readme).to_string() };
    let gpus = if readme.is_empty() { Vec::new() } else { infer_gpus(&readme) };
    (json!({
        "ok": true,
        "fullName": full_name,
        "version": version,
        "os": os,
        "gpus": gpus,
        "answered": answered,
    }), answered)
}

#[tauri::command]
pub(crate) async fn browse_forge_builds() -> Result<Value, String> {
    crate::app_diag_log("browse_forge_builds start");
    let answer = tauri::async_runtime::spawn_blocking(browse_forge_builds_blocking)
        .await
        .map_err(|err| format!("Build browser failed: {err}"))?;
    crate::app_diag_log(&format!("browse_forge_builds end ok={}", answer.is_ok()));
    // Refresh asks for the rows again too. Without a new list the old answers stay.
    if answer.is_ok() {
        if let Ok(mut cache) = DETAILS_CACHE.lock() { cache.clear(); }
    }
    answer
}

#[tauri::command]
pub(crate) async fn forge_repo_details(full_name: String) -> Result<Value, String> {
    let key = safe_full_name(&full_name)?;
    if let Some(hit) = DETAILS_CACHE.lock().ok().and_then(|cache| cache.get(&key).cloned()) {
        return Ok(hit);
    }
    let lookup = key.clone();
    let (answer, answered) = tauri::async_runtime::spawn_blocking(move || forge_repo_details_blocking(&lookup, curl_bytes))
        .await
        .map_err(|err| format!("Could not read {key}: {err}"))?;
    if answered {
        if let Ok(mut cache) = DETAILS_CACHE.lock() { cache.insert(key, answer.clone()); }
    }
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
        for name in ["-owner/repo", "owner/-repo", "owner/repo.", "owner/repo/extra"] {
            assert!(safe_full_name(name).is_err());
        }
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

    #[test]
    fn forge_matches_a_source_in_the_description_only_as_a_whole_address() {
        let matches = |description: &str, source: &str| repo_matches_source("Someone/copy", description, "https://git.gtahub.st/Someone/copy.git", source);
        for source in ["https://github.com/foo/bar", "https://github.com/foo/bar/", "https://github.com/foo/bar.git", "https://GitHub.com/Foo/Bar"] {
            for same in ["Mirror of https://github.com/foo/bar", "https://GitHub.com/Foo/Bar.git", "https://www.github.com/foo/bar/ for PC", "See github.com/foo/bar.", "(github.com/foo/bar)",
                "Not github.com/foo/bar-nvidia but github.com/foo/bar"] {
                assert!(matches(same, source), "{same} {source}");
            }
            for other in ["Mirror of https://github.com/foo/bar-nvidia", "https://github.com/foo/bar2.git", "github.com/foo/bar_x", "github.com/foo/bar.x", "github.com/foo/bar.github", "https://gist.github.com/foo/bar",
                "github.com/foo/ba", ""] {
                assert!(!matches(other, source), "{other} {source}");
            }
        }
        // The other way round, and in the names of the repositories.
        assert!(!matches("Mirror of https://github.com/foo/bar", "https://github.com/foo/bar-nvidia"));
        assert!(!repo_matches_source("foo/bar-nvidia", "", "https://git.gtahub.st/foo/bar-nvidia.git", "https://git.gtahub.st/foo/bar"));
    }

    #[test]
    fn forge_details_with_a_failed_request_are_not_kept() {
        let missing = || Err("curl: (22) The requested URL returned error: 404".to_string());
        let timeout = || Err("curl: (28) Operation timed out after 30001 milliseconds with 0 bytes received".to_string());
        let list = |text: &str| Ok(text.as_bytes().to_vec());
        let read = |releases: Result<Vec<u8>, String>, tags: Result<Vec<u8>, String>, readme: Result<Vec<u8>, String>| {
            let (details, answered) = forge_repo_details_blocking("foo/bar", |url, _| {
                if url.contains("/releases?") { releases.clone() } else if url.contains("/tags?") { tags.clone() } else { readme.clone() }
            });
            assert_eq!(details["answered"], json!(answered));
            (details["version"].as_str().unwrap().to_string(), answered)
        };
        // A repository without releases, tags or a README is an answer, and so is a README that is too large.
        assert_eq!(read(list("[]"), list("[]"), missing()), (String::new(), true));
        assert_eq!(read(missing(), list(r#"[{"name": " v2 "}]"#), list("For AMD")), ("v2".to_string(), true));
        assert_eq!(read(list(r#"[{"tag_name": "v3"}]"#), timeout(), Err("curl: (63) Maximum file size exceeded".to_string())), ("v3".to_string(), true));
        assert_eq!(read(timeout(), timeout(), timeout()), (String::new(), false));
        assert_eq!(read(timeout(), list("[]"), missing()), (String::new(), false));
        assert_eq!(read(list(r#"[{"tag_name": "v3"}]"#), list("[]"), timeout()), ("v3".to_string(), false));
        assert_eq!(read(Err("curl: (22) The requested URL returned error: 503".to_string()), list("[]"), missing()), (String::new(), false));
        assert_eq!(read(list("<html>Sign in</html>"), list("[]"), missing()), (String::new(), false));
    }
}

/// Repository discovery is not an endorsement. Check both catalog entries and direct input.
pub(crate) fn valid_source(url: &str, reference: &str) -> bool {
    let Some((host, path)) = url.strip_prefix("https://").and_then(|s| s.split_once('/')) else { return false };
    let ordinary = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    host.split('.').all(|part| !part.is_empty() && !part.starts_with('-') && !part.ends_with('-')
        && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        // "rad:" is how the addresses of Radicle name a repository.
        && path.split('/').map(|part| part.strip_prefix("rad:").unwrap_or(part))
            .all(|part| !part.is_empty() && part != "." && part != ".." && part.chars().all(ordinary))
        && (reference.is_empty() || (!reference.starts_with('-') && !reference.contains("..")
            && !reference.ends_with('.') && reference != "@"
            && reference.split('/').all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock")
                && part.chars().all(|c| ordinary(c) || matches!(c, '+' | '@')))))
}

#[test]
fn restricted_build_inputs() {
    for url in ["-option", "file:///repo", "ssh://host/repo", "http://host/a", "https://user@host/a", "https://host/../x", "https://host/a:b", "https://host/rad:"] {
        assert!(!valid_source(url, ""));
    }
    for tag in ["-flag", "bad..ref", "refs//x", "a.lock", "a b", ".hidden"] {
        assert!(!valid_source("https://host/a", tag));
    }
    assert!(valid_source("https://git.gtahub.st/team/repo.git", "refs/tags/v1.2"));
    assert!(valid_source("https://radicle.network/nodes/oak.radicle.garden/rad:z4Xabc", ""));
}

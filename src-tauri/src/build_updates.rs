//! Whether the repository of a build has a newer version than the build. Only on a click of the user: git asks the
//! repository for its list of versions, and nothing is downloaded or changed.
use std::io::Read;
use std::time::{Duration, Instant};

const TIME_LIMIT: Duration = Duration::from_secs(30);
/// Of the list. One with ten thousand versions has less than 1 MB.
const MOST_BYTES: u64 = 8 << 20;

/// `Ok((newer, what to say))`, or why it could not be checked.
pub(crate) fn check(source: &str, version: &str, commit: &str) -> Result<(bool, String), String> { compare(&ask(&address(source)?)?, version, commit) }

/// The address as the kit gives it to git: with `.git`, which some hosts want. One that starts with "-" would be an
/// option to git, and other protocols can start programs.
fn address(source: &str) -> Result<String, String> {
    let source = source.trim().trim_end_matches('/');
    if source.is_empty() { return Err("no repository is recorded for this build.".into()); }
    if !source.get(..8).is_some_and(|start| start.eq_ignore_ascii_case("https://")) || source.len() == 8 || source.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Err(format!("only https addresses are asked, and this one is {source}"));
    }
    Ok(if source.ends_with(".git") { source.to_string() } else { format!("{source}.git") })
}

/// The versions of the repository, the newest first. Git never asks for a password here: a window of it would come up
/// behind this one.
fn ask(address: &str) -> Result<String, String> {
    let git = crate::hw_meta::installed_tool("git").ok_or("Git is not installed.")?;
    let mut command = crate::hw_meta::hidden_command(&git);
    // With the suffix, v1.0-beta counts as older than v1.0.
    command.args(["-c", "versionsort.suffix=-", "ls-remote", "--sort=-v:refname", "--", address, "HEAD", "refs/heads/*", "refs/tags/*"])
        .env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never").env("GIT_ALLOW_PROTOCOL", "https").current_dir(std::env::temp_dir());
    let mut child = command.spawn().map_err(|err| if err.kind() == std::io::ErrorKind::NotFound { "Git is not installed.".to_string() } else { format!("Git did not start: {err}") })?;
    // Read beside the wait: with a long list git waits until somebody reads it.
    let (done, list) = std::sync::mpsc::channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut raw = Vec::new();
            let _ = out.take(MOST_BYTES).read_to_end(&mut raw);
            let _ = done.send(String::from_utf8_lossy(&raw).into_owned());
        });
    }
    let end = Instant::now() + TIME_LIMIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                // Git has a program of its own for https, which goes on without it.
                tauri::async_runtime::block_on(crate::kill_tree(child.id()));
                let _ = child.wait();
                return Err(format!("the repository did not answer in {} seconds.", TIME_LIMIT.as_secs()));
            }
        }
    };
    if !status.success() { return Err("the repository could not be reached, or it needs a sign-in.".into()); }
    list.recv_timeout(Duration::from_secs(5)).map_err(|_| "the answer of the repository could not be read.".to_string())
}

/// A commit, whole or shortened. Builds that were added as a program have the SHA-256 of the program in its place.
fn commit_in(text: &str) -> Option<String> {
    let text = text.trim();
    ((7..=40).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_hexdigit())).then(|| text.to_ascii_lowercase())
}

/// `v` of `v1.2`. Only tags with the same beginning are versions of the same thing: `docs-3` is not newer than `v1.2`.
fn beginning(tag: &str) -> &str { tag.find(|c: char| c.is_ascii_digit()).map_or(tag, |at| &tag[..at]) }

/// `list` is the answer of git, the newest version first. `version` is what the build was made from: a tag, a branch,
/// a commit or nothing in particular.
fn compare(list: &str, version: &str, commit: &str) -> Result<(bool, String), String> {
    let list: Vec<(&str, &str)> = list.lines().filter_map(|line| line.split_once('\t')).map(|(commit, name)| (commit.trim(), name.trim())).collect();
    let at = |name: String| list.iter().find(|(_, known)| *known == name).map(|(commit, _)| *commit);
    let commit = commit_in(commit).or_else(|| commit_in(version));
    let of_build = |found: &str| commit.as_ref().is_some_and(|commit| found.starts_with(commit.as_str()));
    let short = |commit: &str| commit.chars().take(7).collect::<String>();
    let version = version.trim();
    let tag = version.strip_prefix("refs/tags/").unwrap_or(version);
    // A tag with a text of its own has a second line with the commit.
    if let Some(found) = at(format!("refs/tags/{tag}^{{}}")).or_else(|| at(format!("refs/tags/{tag}"))) {
        let tags = list.iter().filter_map(|(_, name)| name.strip_prefix("refs/tags/")).filter(|name| !name.ends_with("^{}"));
        let newest = tags.into_iter().find(|name| beginning(name) == beginning(tag)).unwrap_or(tag);
        return Ok(if newest != tag { (true, format!("Newer version: {newest}. This build is {tag}.")) }
            else if commit.is_some() && !of_build(found) { (true, format!("{tag} was published again after this build was made.")) }
            else { (false, format!("This build is the newest version, {tag}.")) });
    }
    let branch = version.strip_prefix("refs/heads/").unwrap_or(version);
    let found = at(format!("refs/heads/{branch}"))
        .or_else(|| (["", "head", "latest", "local"].contains(&branch.to_ascii_lowercase().as_str()) || commit_in(branch).is_some()).then(|| at("HEAD".into())).flatten())
        .ok_or_else(|| if list.is_empty() { "the repository is empty.".to_string() } else { format!("{version} is not in the repository.") })?;
    let Some(own) = &commit else { return Err("no commit is recorded for this build, so there is nothing to compare.".into()) };
    Ok(if of_build(found) { (false, format!("This build is the newest commit, {}.", short(own))) }
        else { (true, format!("Newer commit: {}. This build is {}.", short(found), short(own))) })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "cccccccccccccccccccccccccccccccccccccccc";

    /// As git gives it with `--sort=-v:refname`.
    fn list() -> String {
        [(C, "refs/tags/v0.10.0"), (B, "refs/tags/v0.9.0"), (A, "refs/tags/v0.9.0^{}"), (B, "refs/tags/v0.9.0-beta"), (B, "refs/tags/docs-99"), (A, "refs/tags/nightly"),
            (B, "refs/heads/main"), (A, "refs/heads/dev"), (B, "HEAD")].map(|(commit, name)| format!("{commit}\t{name}\n")).concat()
    }

    #[test]
    fn a_build_of_a_tag_is_held_against_the_newest_tag() {
        let said = |version: &str, commit: &str| compare(&list(), version, commit).unwrap();
        assert_eq!(said("v0.10.0", C), (false, "This build is the newest version, v0.10.0.".into()));
        assert_eq!(said("v0.9.0", A), (true, "Newer version: v0.10.0. This build is v0.9.0.".into()));
        assert_eq!(said("refs/tags/v0.9.0-beta", ""), (true, "Newer version: v0.10.0. This build is v0.9.0-beta.".into()));
        assert_eq!(said("v0.10.0", A), (true, "v0.10.0 was published again after this build was made.".into()));
        // The SHA-256 of a program is no commit.
        assert!(!said("v0.10.0", &A.repeat(2)[..64]).0);
        assert!(!said("nightly", A).0 && !said("docs-99", "").0, "other tags are versions of something else");
    }

    #[test]
    fn a_build_of_a_branch_is_held_against_its_last_commit() {
        let said = |version: &str, commit: &str| compare(&list(), version, commit).unwrap();
        assert_eq!(said("HEAD", B), (false, "This build is the newest commit, bbbbbbb.".into()));
        assert_eq!(said("latest", &A[..8]), (true, "Newer commit: bbbbbbb. This build is aaaaaaa.".into()));
        assert!(!said("dev", A).0 && !said(&B[..10], "").0);
        assert!(said(A, "").0, "a build that was pinned to a commit");
    }

    #[test]
    fn what_cannot_be_compared_is_said() {
        let refused = |version: &str, commit: &str| compare(&list(), version, commit).unwrap_err();
        assert!(refused("latest", "").contains("no commit is recorded"));
        assert!(refused("v0.1.0", A).contains("v0.1.0 is not in the repository"));
        assert!(compare("", "latest", A).unwrap_err().contains("empty"));
    }

    #[test]
    fn only_https_addresses_reach_git() {
        for bad in ["", "-upload-pack=calc", "--help", "http://example.test/a", "git@example.test:a/b", "file:///c:/a", "ext::sh -c calc", "https://", "https://example.test/a b"] {
            assert!(address(bad).is_err(), "{bad}");
        }
        assert_eq!(address(" https://example.test/a/b/ ").unwrap(), "https://example.test/a/b.git");
        assert_eq!(address("https://example.test/a/b.git").unwrap(), "https://example.test/a/b.git");
    }
}

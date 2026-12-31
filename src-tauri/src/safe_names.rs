//! What a build's name, address and version may be made of, checked before they get into a path, a file of the kit
//! or a command line. The kit's `scripts/setup.ps1` has the same rules (`Assert-SafeSource`), and so
//! has `universal/fairkit_mode.py` for names (`safe_name`).
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use sha2::{Digest, Sha256};

/// A name that is one plain part of a path: letters, digits, `.`, `_` and `-`, without `..` and without a dot at an
/// end. Windows drops a dot at the end, so two names could be one folder.
pub(crate) fn is_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 120 && !name.contains("..") && !name.starts_with('.') && !name.ends_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `name` for a path. One that is not plain becomes a name that no build has, so a path made with it stays in its
/// folder and finds nothing.
pub(crate) fn for_path(name: &str) -> Cow<'_, str> {
    if is_name(name) { return Cow::Borrowed(name); }
    Cow::Owned(format!("not-a-build-name-{}", &format!("{:x}", Sha256::digest(name.as_bytes()))[..12]))
}

/// Why nothing is started or deleted for this build.
pub(crate) fn name_problem(name: &str) -> Option<String> {
    (!is_name(name)).then(|| format!("The build's name \"{}\" cannot be used for files. Only letters, digits, \".\", \"_\" and \"-\" are allowed.",
        name.chars().filter(|c| !c.is_control()).take(80).collect::<String>()))
}

/// The address of a repository as git may get it: https, or `git@host:path` for people with an SSH key.
pub(crate) fn repository(address: &str) -> Result<String, String> {
    let address = address.trim().trim_end_matches('/');
    let plain = |text: &str, more: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c));
    let starts_plain = |text: &str| text.starts_with(|c: char| c.is_ascii_alphanumeric());
    let https = address.get(..8).filter(|start| start.eq_ignore_ascii_case("https://")).map(|_| &address[8..])
        .is_some_and(|rest| starts_plain(rest) && plain(rest, "._~:/%+@=&?#-"));
    let ssh = address.strip_prefix("git@").and_then(|rest| rest.split_once(':'))
        .is_some_and(|(host, path)| starts_plain(host) && plain(host, ".-") && !path.starts_with('-') && plain(path, "._~/-"));
    if https || ssh { return Ok(address.to_string()); }
    Err("This is not a repository address that can be used. It has to start with https:// and have no spaces, quotes or other special characters.".to_string())
}

/// A tag, a branch or a commit as git may get it. It never starts with `-`, which git would read as an option.
pub(crate) fn version_problem(version: &str) -> Option<String> {
    let valid = version.starts_with(|c: char| c.is_ascii_alphanumeric())
        && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+' | '@'))
        && !version.contains("..")
        && !version.ends_with('.')
        && version.split('/').all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"));
    (!valid).then(|| "This version cannot be safely passed to the build tools. Use an explicit commit instead.".to_string())
}

/// The file that a build record names, below `folder`. The records are files of the kit's work folder, and a name
/// such as `..\\..\\other.exe` or a full path would start a program from anywhere.
pub(crate) fn inside(folder: &Path, relative: &str) -> Option<PathBuf> {
    let plain = !relative.contains(|c: char| c == ':' || c.is_control())
        && relative.split(['/', '\\']).all(|part| !part.is_empty() && part != "." && part != "..");
    plain.then(|| folder.join(relative))
}

/// A path on another PC (`\\\\server\\share`) or of a device (`\\\\.\\`). To look at one, Windows signs in at that PC with
/// the user's account. A folder of the network still works through a drive letter.
pub(crate) fn network_path_problem(path: &str) -> Option<String> {
    let text = path.trim().replace('/', "\\");
    let bytes = text.strip_prefix(r"\\?\").unwrap_or(&text).as_bytes();
    let on_drive = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    (cfg!(windows) && text.starts_with(r"\\") && !on_drive).then(||
        "Paths that start with \\\\ are not opened. Give the network folder a drive letter in Windows and choose it there.".to_string())
}

/// Whether the path is a link: a symbolic link, or on Windows also a junction.
pub(crate) fn is_link(path: &Path) -> bool {
    let Ok(info) = std::fs::symlink_metadata(path) else { return false };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        const DIRECTORY: u32 = 0x10;
        // A file that OneDrive keeps online has this mark too, and is no link.
        if info.file_attributes() & (REPARSE_POINT | DIRECTORY) == REPARSE_POINT | DIRECTORY && std::fs::read_link(path).is_ok() { return true; }
    }
    info.file_type().is_symlink()
}

/// Variables that decide which programs, libraries or scripts get loaded. A queue line or a build record sets
/// switches of a build and never one of these. `scripts/launch_env.ps1` and `universal/linux_run.py` have the same list.
pub(crate) fn may_set_variable(name: &str) -> bool {
    const NAMES: [&str; 44] = ["PATH", "PATHEXT", "COMSPEC", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "TEMP", "TMP", "TMPDIR", "HOME", "HOMEDRIVE",
        "HOMEPATH", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "PROGRAMDATA", "ALLUSERSPROFILE", "PROGRAMFILES", "PROGRAMW6432", "COMMONPROGRAMFILES", "PSMODULEPATH",
        "SHELL", "IFS", "ENV", "PS4", "SHELLOPTS", "BASHOPTS", "PROMPT_COMMAND", "NODE_OPTIONS", "NODE_PATH", "RUBYOPT", "RUBYLIB", "PERL5OPT", "PERL5LIB",
        "PERL5DB", "CLASSPATH", "JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS", "JDK_JAVA_OPTIONS", "GCONV_PATH", "VK_LAYER_PATH", "VK_ADD_LAYER_PATH", "__COMPAT_LAYER", "XR_RUNTIME_JSON"];
    const STARTS: [&str; 13] = ["LD_", "DYLD_", "PYTHON", "BASH_", "COR_", "CORECLR_", "COMPLUS_", "DOTNET_", "GIT_", "SSH_", "CARGO_", "RUST", "MERIDIAN_"];
    let name = name.to_ascii_uppercase();
    name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !NAMES.contains(&name.as_str()) && !STARTS.iter().any(|start| name.starts_with(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_record_names_only_files_of_its_folder() {
        let folder = Path::new("builds").join("demo-src");
        for name in ["demo.exe", "target/release/demo.exe", r"target\release\demo.exe", "run..sh"] {
            assert_eq!(inside(&folder, name), Some(folder.join(name)), "{name}");
        }
        for name in ["", ".", "..", "../x.exe", r"a\..\..\x.exe", r"C:\x.exe", "C:x.exe", "/bin/sh", r"\x.exe", r"\\pc\share\x.exe", "a//b", "a\nb", "x.exe:y"] {
            assert_eq!(inside(&folder, name), None, "{name:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn paths_of_other_pcs_are_refused() {
        for path in [r"C:\kit", r"\\?\C:\kit", "D:/kit", "kit"] { assert_eq!(network_path_problem(path), None, "{path}"); }
        for path in [r"\\server\share\x.zip", "//server/share", r"\\?\UNC\server\share", r"\\.\pipe\x", r" \\server\share", r"\/server/share", r"\\?\GLOBALROOT\x"] {
            assert!(network_path_problem(path).is_some(), "{path}");
        }
    }

    #[test]
    fn only_switches_of_a_build_can_be_set() {
        for name in ["BENCH_DATA_DIR", "VICTORY_HW_RT", "CLANCY_RAY_TRACING", "larp_x", "DXVK_HUD", "PROTON_LOG"] { assert!(may_set_variable(name), "{name}"); }
        for name in ["", "PATH", "Path", "LD_PRELOAD", "PYTHONPATH", "BASH_ENV", "PSModulePath", "COR_PROFILER", "A B", "A=B", "1A", "ComSpec", "GIT_SSH_COMMAND"] {
            assert!(!may_set_variable(name), "{name}");
        }
    }

    #[test]
    fn a_name_is_one_plain_part_of_a_path() {
        for name in ["larp-6a9850", "victory-rtx3050-4gb", "Demo_1.2", "-abc123"] {
            assert!(is_name(name), "{name}");
            assert_eq!(for_path(name), name);
            assert_eq!(name_problem(name), None);
        }
        for name in ["", ".", "..", "../x", "a/b", r"a\b", "C:x", "a..b", "a.", ".git", "a b", "a|b", "a'b", "a\u{2019}b", "a\nb", "a$b", "a*"] {
            assert!(!is_name(name), "{name:?}");
            assert!(is_name(&for_path(name)), "{name:?}");
            assert!(name_problem(name).is_some(), "{name:?}");
        }
        assert_ne!(for_path("../a"), for_path("../b"));
    }

    #[test]
    fn git_gets_only_plain_https_and_ssh_addresses() {
        for address in ["https://github.com/someone/build", "https://git.gtahub.st/a/b.git", "HTTPS://example.test/a",
            "https://radicle.network/nodes/oak.radicle.garden/rad:z4Xabc", "git@github.com:someone/build.git"] {
            assert_eq!(repository(address).as_deref(), Ok(address));
        }
        assert_eq!(repository(" https://example.test/a/ ").as_deref(), Ok("https://example.test/a"));
        for address in ["", "https://", "http://example.test/a", "file:///c:/x", "ext::sh -c x", "ssh://example.test/a", "--upload-pack=x",
            "https://-x/a", "https://example.test/a b", "https://example.test/a|b", "https://example.test/a\"b", "https://example.test/a'b",
            "https://example.test/a\\b", "https://example.test/a\nb", "git@-oProxyCommand=x:a", "git@example.test:-a", "git@example.test"] {
            assert!(repository(address).is_err(), "{address:?}");
        }
    }

    #[test]
    fn a_version_is_never_an_option_of_git() {
        for version in ["v1.2.3", "refs/tags/v1", "main", "22fded6be9ec0c59bef55829756ea38977ca58f6", "v1@2", "v1.0+b"] {
            assert_eq!(version_problem(version), None, "{version}");
        }
        for version in ["", "-x", "--upload-pack=x", "a b", "a..b", "a//b", "a/", "/a", "a.lock", "a\"b", "a\nb", "a|b", "+a", "a."] {
            assert!(version_problem(version).is_some(), "{version:?}");
        }
    }
}

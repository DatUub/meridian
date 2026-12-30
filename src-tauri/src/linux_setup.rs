//! Whether this Linux PC has what a run of the Activity Kit needs: Proton, MangoHud and the game.

use serde_json::Value;
use std::fs;

/// Returns the discovered Proton executable path. If multiple Protons are installed
/// and none is pinned in `config.linux.json`, prefers Proton Experimental, then the
/// highest versioned Proton, so Freecam works out of the box across distros.
pub(crate) fn proton_path() -> Option<std::path::PathBuf> {
    let mut list: Vec<std::path::PathBuf> = find_protons().into_iter().collect();
    if list.is_empty() {
        return None;
    }
    if list.len() == 1 {
        return list.into_iter().next();
    }
    list.sort_by(|a, b| {
        let rank = |p: &std::path::Path| {
            let name = p
                .parent()
                .and_then(|d| d.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_lowercase();
            let experimental = name.contains("experimental");
            (experimental, name)
        };
        rank(b).cmp(&rank(a))
    });
    list.into_iter().next()
}

/// Returns a Steam installation root for `STEAM_COMPAT_CLIENT_INSTALL_PATH`,
/// covering Arch, Debian/Ubuntu/Linux Mint, Fedora, Flatpak, and Ubuntu Snap.
pub(crate) fn steam_root() -> std::path::PathBuf {
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        for rel in [
            ".steam/steam",
            ".local/share/Steam",
            ".steam/debian-installation",
            ".steam/root",
            ".var/app/com.valvesoftware.Steam/.local/share/Steam",
            "snap/steam/common/.local/share/Steam",
        ] {
            let p = home.join(rel);
            if p.is_dir() {
                return p;
            }
        }
    }
    std::path::PathBuf::from("/usr/share/steam")
}

fn find_protons() -> std::collections::HashSet<std::path::PathBuf> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let mut roots = vec![
        std::path::PathBuf::from("/usr/share/steam/compatibilitytools.d"),
        std::path::PathBuf::from("/usr/local/share/steam/compatibilitytools.d"),
    ];
    if let Some(home) = home {
        for steam in [
            ".steam/root",
            ".steam/steam",
            ".steam/debian-installation",
            ".local/share/Steam",
            ".var/app/com.valvesoftware.Steam/.local/share/Steam",
            "snap/steam/common/.local/share/Steam",
        ] {
            for rel in ["steamapps/common", "compatibilitytools.d"] {
                roots.push(home.join(steam).join(rel));
            }
        }
    }
    let state = crate::read_state();
    let project = crate::active_project(&state);
    let root = crate::run_kit_root(project);
    let configured = crate::linux_config_str(&root, "proton");
    let mut candidates = std::collections::HashSet::new();
    let canon_roots: Vec<std::path::PathBuf> = roots.iter().filter_map(|r| r.canonicalize().ok()).collect();
    if let Some(path) = configured {
        let path = match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
            (Some(rel), Some(home)) => std::path::PathBuf::from(home).join(rel),
            _ => std::path::PathBuf::from(&path),
        };
        let file = if path.is_dir() {
            path.join("proton")
        } else {
            path
        };
        if file.is_file() {
            if let Ok(canon) = file.canonicalize() {
                if canon_roots.iter().any(|root| canon.starts_with(root)) {
                    candidates.insert(canon);
                }
            }
        }
    } else {
        for dir in roots {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path().join("proton");
                if path.is_file() {
                    candidates.insert(path.canonicalize().unwrap_or(path));
                }
            }
        }
    }
    candidates
}

/// What the page Benchmarks lists before a run.
pub(crate) fn readiness() -> Value {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let mut layers = vec!["/usr/share", "/usr/local/share", "/etc"]
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect::<Vec<_>>();
    if let Some(home) = home {
        layers.push(home.join(".local/share"));
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_DIRS") {
        for dir in xdg.split(':').filter(|s| !s.is_empty()) {
            layers.push(std::path::PathBuf::from(dir));
        }
    }
    let mut explicit_layer_dirs: Vec<std::path::PathBuf> = Vec::new();
    for var in ["VK_LAYER_PATH", "VK_ADD_LAYER_PATH"] {
        if let Ok(val) = std::env::var(var) {
            for dir in val.split(':').filter(|s| !s.is_empty()) {
                explicit_layer_dirs.push(std::path::PathBuf::from(dir));
            }
        }
    }
    let state = crate::read_state();
    let project = crate::active_project(&state);
    let root = crate::run_kit_root(project);
    let candidates = find_protons();
    let game = project
        .get("game")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let enabled = fs::read_to_string(root.join("universal/config.linux.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok())
        .and_then(|config| config["linux"]["mangohud"].as_bool())
        .unwrap_or(true);
    let has_mangohud_json = |dir: std::path::PathBuf| {
        fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| {
                let name = e.file_name().to_string_lossy().to_lowercase();
                name.contains("mangohud") && name.ends_with(".json")
            })
    };
    let hud = layers
        .into_iter()
        .map(|d| d.join("vulkan/implicit_layer.d"))
        .chain(explicit_layer_dirs)
        .any(has_mangohud_json);
    serde_json::json!({"proton": candidates.len() == 1, "multiple": candidates.len() > 1,
        "mangohud": hud && enabled, "disabled": !enabled,
        "gameReady": crate::linux_game_path_problem(game, &root).is_none()})
}

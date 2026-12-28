//! Small, forgiving readers over the shared Meridian JSON snapshot.
use crate::theme::Tone;
use serde_json::Value;

pub fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

pub fn first_text(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        let out = text(value, key);
        if !out.trim().is_empty() {
            return out;
        }
    }
    String::new()
}

pub fn num(value: &Value, key: &str) -> Option<f64> {
    match value.get(key) {
        Some(Value::Number(n)) => n.as_f64().filter(|v| v.is_finite()),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

pub fn bool_at(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn arr<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

pub fn obj<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

/// Strips the Windows verbatim prefix that canonical paths carry.
pub fn clean_path(path: &str) -> String {
    let s = path.trim();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.to_string()
    }
}

pub fn short_date(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.len() >= 16 && s.as_bytes().get(10) == Some(&b'T') {
        return format!("{} {}", &s[0..10], &s[11..16]);
    }
    s.chars().take(16).collect()
}

pub fn pretty_name(name: &str) -> String {
    let spaced: String = name
        .chars()
        .map(|c| if matches!(c, '-' | '_' | '/') { ' ' } else { c })
        .collect();
    let mut out = String::new();
    for word in spaced.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(&chars.as_str().to_lowercase());
        }
    }
    out
}

pub fn zone_label(index: i64, name: &str) -> String {
    let name = pretty_name(name);
    if name.is_empty() {
        format!("Zone {index}")
    } else {
        format!("{index}. {name}")
    }
}

pub fn fps_text(value: Option<f64>) -> String {
    value.map(|v| format!("{v:.1}")).unwrap_or_else(|| "-".to_string())
}

/// The one active kit store every view reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveKit {
    pub label: String,
    pub key: String,
    pub name: String,
}

pub fn active_kit(snapshot: &Value) -> ActiveKit {
    let project = obj(snapshot, "project");
    let label = if s(project, "testKit").is_empty() {
        "Freecam (Default)".to_string()
    } else {
        s(project, "testKit").to_string()
    };
    let explicit = s(project, "testKitKey").to_ascii_lowercase();
    let key = if explicit.starts_with("freecam") || label.to_ascii_lowercase().starts_with("freecam") || explicit.is_empty() {
        "freecam".to_string()
    } else {
        "activity-kit".to_string()
    };
    let name = if key == "freecam" {
        "Freecam (Default)".to_string()
    } else if label.to_ascii_lowercase().contains("activity") || label.eq_ignore_ascii_case("Standard Kit") || label.eq_ignore_ascii_case("Alternate Kit") {
        "Activity Kit".to_string()
    } else {
        label.clone()
    };
    ActiveKit { label, key, name }
}

pub fn kit_description(key: &str) -> &'static str {
    if key == "freecam" {
        "Fly the same route for every build. Freecam results are separate from Activity Kit results."
    } else {
        "Plays from saves using scripted input. The selected kit defines the scenes, warm-ups and pass durations."
    }
}

pub fn outcome_info(item: &Value) -> Option<(String, String, String)> {
    let outcome = item.get("outcome")?.as_object()?;
    let code = outcome.get("code").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    let label = outcome.get("label").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let reason = outcome.get("reason").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if label.is_empty() && code.is_empty() {
        None
    } else {
        Some((label, code, reason))
    }
}

pub fn outcome_label(item: &Value, fallback: &str) -> String {
    if let Some((label, _, _)) = outcome_info(item) {
        if !label.is_empty() {
            return label;
        }
    }
    fallback.to_string()
}

pub fn outcome_tone(item: &Value, fallback: &str) -> Tone {
    if let Some((_, code, _)) = outcome_info(item) {
        return match code.as_str() {
            "ok" => Tone::Green,
            "warnings" | "busy" | "marked" => Tone::Amber,
            "watchdog" | "no_frames" | "cancelled" | "failed" => Tone::Red,
            _ => badge_tone(&fallback.to_uppercase()),
        };
    }
    badge_tone(&fallback.to_uppercase())
}

/// Formats a v3 gate status with a canonical upper-case base and sub-tag.
pub fn gate_status_label(raw: &str) -> String {
    let text = raw.trim();
    if text.is_empty() {
        return "-".to_string();
    }
    let at = text
        .find(|c: char| c.is_whitespace() || c == '(')
        .unwrap_or(text.len());
    let base = text[..at].to_ascii_uppercase();
    let rest = text[at..].trim();
    if rest.is_empty() {
        return base;
    }
    let tag = match rest.to_ascii_lowercase().as_str() {
        "(g1a/g1b)" => "(G1a/G1b)",
        "(g1a)" => "(G1a)",
        "(g1b)" => "(G1b)",
        "(fg-path)" => "(FG-path)",
        _ => rest,
    };
    format!("{base} {tag}")
}

/// Turns a status string into a quiet colour family.
pub fn badge_tone(raw: &str) -> Tone {
    let v = raw.trim().to_ascii_uppercase();
    if v.is_empty() {
        return Tone::Neutral;
    }
    let base = v
        .split(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap_or("");
    if matches!(base, "PASS" | "PASS-C") {
        return Tone::Green;
    }
    if base == "HOLD" {
        return Tone::Amber;
    }
    if matches!(base, "FAIL" | "REJECT") {
        return Tone::Red;
    }
    if matches!(base, "N/A-CARD" | "OPEN") {
        return Tone::Neutral;
    }
    if matches!(v.as_str(), "TRUE" | "COMPLETED" | "COMPLETE" | "DONE" | "YES" | "OK" | "RECORDED" | "READY" | "ALLOWED") {
        Tone::Green
    } else if matches!(v.as_str(), "PAUSED" | "PENDING" | "WARN" | "WARNING" | "UNCHECKED") {
        Tone::Amber
    } else if matches!(v.as_str(), "MANUAL" | "INFO") {
        Tone::Info
    } else if v.contains("QUEUED") || v == "WAITING" || v == "IDLE" {
        Tone::Neutral
    } else if v.contains("FAIL") || matches!(v.as_str(), "FALSE" | "REJECTED" | "CANCELLED" | "CANCELED" | "CRASHED" | "ERROR") || v.contains("UNREADABLE") || v.contains("MISSING") || v.contains("NO FRAME") || v.contains("WATCHDOG") {
        Tone::Red
    } else if v.contains("RUNNING") || v.contains("ACTIVE") || v.contains("BUILDING") || v.contains("LIVE") {
        Tone::Accent
    } else {
        Tone::Neutral
    }
}

pub fn queue_label(row: &Value) -> (String, Tone) {
    let raw = s(row, "status").trim();
    let lower = raw.to_ascii_lowercase();
    if bool_at(row, "paused") || lower == "paused" {
        ("Paused".into(), Tone::Amber)
    } else if lower == "running" || lower == "active" {
        ("Running".into(), Tone::Accent)
    } else if lower == "error" || lower == "failed" {
        ("Error".into(), Tone::Red)
    } else if lower == "cancelled" || lower == "canceled" {
        ("Cancelled".into(), Tone::Red)
    } else if lower == "completed" || lower == "complete" || lower == "done" {
        ("Done".into(), Tone::Green)
    } else if lower == "queued" || lower == "ready" || lower.is_empty() {
        ("Ready".into(), Tone::Neutral)
    } else {
        (raw.to_string(), badge_tone(raw))
    }
}

pub fn is_finished_flight(flight: &Value) -> bool {
    let measured = obj(flight, "measured");
    let fps = num(measured, "fps").filter(|v| *v > 0.0);
    if fps.is_none() || bool_at(flight, "cancelled") {
        return false;
    }
    bool_at(flight, "complete") || bool_at(measured, "contaminated")
}

/// A build card is runnable when it has an installed executable and is not blocked.
pub fn build_has_exe(card: &Value) -> bool {
    bool_at(card, "installed") || s(card, "status") == "LOCAL" || s(card, "status") == "INSTALLED"
}

pub fn flight_id(flight: &Value) -> String {
    let dir = s(flight, "dir");
    if !dir.is_empty() {
        return dir.to_string();
    }
    format!(
        "{}|{}|{}|{}",
        first_text(flight, &["slug", "build"]),
        s(flight, "started_utc"),
        s(flight, "console"),
        text(flight, "fps_cap")
    )
}

pub fn flight_name(flight: &Value) -> String {
    let name = first_text(flight, &["build", "slug"]);
    if name.is_empty() { "Flight".into() } else { name }
}

pub fn route_label(route: &Value) -> String {
    let name = s(route, "name");
    let zones = num(route, "zones").unwrap_or(0.0).round() as i64;
    if bool_at(route, "track") && zones > 0 {
        format!("{name} (track, {zones} zones)")
    } else if name.is_empty() {
        s(route, "file").to_string()
    } else {
        name.to_string()
    }
}

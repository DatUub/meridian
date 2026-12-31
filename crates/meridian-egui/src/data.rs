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

/// Our two tracks keep the names that saved results have; the window shows them under the name of the app.
pub fn shown_track(name: &str) -> String {
    match name.strip_prefix("meridian-") {
        Some(rest @ ("kit" | "heavy")) => format!("macabre-{rest}"),
        _ => name.to_string(),
    }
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

fn virage_version(flight: &Value) -> String {
    let version = first_text(flight, &["virage_version"]);
    let version = if version.is_empty() { first_text(obj(flight, "tool"), &["version"]) } else { version };
    if version.is_empty() { "unknown".into() } else { version }
}

fn cap_text(flight: &Value) -> String {
    num(flight, "fps_cap").map(|cap| cap.to_string()).unwrap_or_default()
}

/// What has to be the same before two flights may be compared: `flightGroup` of ui/app.js. The key of the track is its
/// SHA-256, so a name alone never puts two flights together.
fn flight_group(flight: &Value) -> [String; 6] {
    let track = obj(flight, "track_group");
    let flown_by = if text(flight, "backend").is_empty() {
        format!("{} {}", virage_version(flight), text(flight, "virage_profile"))
    } else {
        String::new()
    };
    [text(track, "key"), text(track, "label"), text(flight, "console_label"), cap_text(flight), flown_by, text(flight, "rules")]
}

/// The same in words for the user: `facts` in `flightEntry` of ui/app.js.
fn flight_facts(flight: &Value) -> [(&'static str, String); 5] {
    let rules = text(flight, "rules");
    let backend = text(flight, "backend");
    [
        ("Track", text(obj(flight, "track_group"), "label")),
        ("Console", first_text(flight, &["console_label", "console"])),
        ("Frame rate cap", cap_text(flight)),
        ("Rules", if rules.is_empty() { "before 23 Dec 2026".into() } else { rules }),
        ("Flight program", if backend.is_empty() { format!("VIrage {}", virage_version(flight)) } else { backend }),
    ]
}

/// Why the numbers of two flights may not be compared, one line per reason. Empty when they may be. The rule is the one
/// of the web page: both are marked as comparable, and both are in the same group.
pub fn compare_blockers(a: &Value, b: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (letter, flight) in [("A", a), ("B", b)] {
        if bool_at(flight, "comparable") {
            continue;
        }
        // Another outcome, such as a busy PC, is not the reason for this mark.
        let reason = outcome_info(flight)
            .filter(|(_, code, _)| matches!(code.as_str(), "marked" | "failed"))
            .map(|(_, _, reason)| reason)
            .unwrap_or_default();
        let reason = reason.strip_prefix("Not comparable: ").unwrap_or(&reason);
        out.push(if reason.is_empty() {
            format!("{letter} is marked as not comparable.")
        } else {
            format!("{letter} is marked as not comparable: {reason}")
        });
    }
    if flight_group(a) != flight_group(b) {
        let known = out.len();
        let or_unknown = |value: String| if value.is_empty() { "unknown".to_string() } else { value };
        for ((name, of_a), (_, of_b)) in flight_facts(a).into_iter().zip(flight_facts(b)) {
            if of_a != of_b {
                out.push(format!("{name}: {} and {}", or_unknown(of_a), or_unknown(of_b)));
            }
        }
        if out.len() == known {
            out.push("The two flights did not fly the same track in the same way.".to_string());
        }
    }
    out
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
    let name = shown_track(s(route, "name"));
    let zones = num(route, "zones").unwrap_or(0.0).round() as i64;
    if bool_at(route, "track") && zones > 0 {
        format!("{name} (track, {zones} zones)")
    } else if name.is_empty() {
        s(route, "file").to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn flight() -> Value {
        json!({"complete": true, "comparable": true, "console": "series-s", "console_label": "Series S", "fps_cap": 240,
            "rules": "5", "backend": "meridian-runner", "track_group": {"key": "route:aa11", "label": "route city (aa11)"},
            "measured": {"fps": 60.0}, "outcome": {"code": "ok", "label": "Completed", "reason": ""}})
    }

    #[test]
    fn flights_are_compared_only_in_the_same_group() {
        let a = flight();
        // The build, its version and its numbers may differ, and 240.0 is the same cap as 240.
        let mut b = flight();
        b["build"] = json!("Other");
        b["fps_cap"] = json!(240.0);
        b["measured"]["fps"] = json!(30.0);
        assert!(compare_blockers(&a, &b).is_empty());
        for (key, value, reason) in [
            ("console_label", json!("Series X"), "Console: Series S and Series X"),
            ("fps_cap", json!(60), "Frame rate cap: 240 and 60"),
            ("rules", json!("4"), "Rules: 5 and 4"),
            ("rules", Value::Null, "Rules: 5 and before 23 Dec 2026"),
            ("track_group", json!({"key": "route:bb22", "label": "route pier (bb22)"}), "Track: route city (aa11) and route pier (bb22)"),
        ] {
            let mut b = flight();
            b[key] = value;
            assert_eq!(compare_blockers(&a, &b), [reason]);
        }
        // The same name of another track is another track.
        let mut b = flight();
        b["track_group"]["key"] = json!("route:cc33");
        assert_eq!(compare_blockers(&a, &b).len(), 1);
    }

    #[test]
    fn only_virage_flights_are_grouped_by_the_version_of_the_flight_program() {
        let virage = |version: &str| {
            let mut flight = flight();
            flight["backend"] = Value::Null;
            flight["tool"] = json!({"version": version});
            flight
        };
        assert!(compare_blockers(&virage("0.1.0"), &virage("0.1.0")).is_empty());
        assert_eq!(compare_blockers(&virage("0.1.0"), &virage("0.2.0")), ["Flight program: VIrage 0.1.0 and VIrage 0.2.0"]);
        let mut newer_runner = flight();
        newer_runner["tool"] = json!({"version": "9.9.9"});
        assert!(compare_blockers(&flight(), &newer_runner).is_empty());
    }

    #[test]
    fn a_flight_marked_as_not_comparable_blocks_the_comparison_with_its_reason() {
        let mut marked = flight();
        marked["comparable"] = json!(false);
        marked["outcome"] = json!({"code": "marked", "label": "Completed, not comparable", "reason": "Not comparable: zone 6 does not count."});
        assert_eq!(compare_blockers(&flight(), &marked), ["B is marked as not comparable: zone 6 does not count."]);
        marked["outcome"] = json!({"code": "busy", "label": "Completed, PC was busy", "reason": "Other programs loaded the PC."});
        assert_eq!(compare_blockers(&marked, &flight()), ["A is marked as not comparable."]);
        // Old flights without the field are not comparable in the web page either.
        marked["comparable"] = Value::Null;
        assert_eq!(compare_blockers(&marked, &marked).len(), 2);
    }
}

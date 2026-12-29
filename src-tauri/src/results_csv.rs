//! The results as a table for a spreadsheet: one line for each Freecam flight and each Activity Kit run. Pure module:
//! the snapshot of the window goes in, the text of the file comes out.
use serde_json::Value;

const COLUMNS: [&str; 16] = ["Kind", "Build", "Version", "Commit", "Console", "Track", "Date", "Result", "Average FPS", "1% low FPS", "0.1% low FPS",
    "P95 ms", "P99 ms", "Frame rate cap", "Imported", "File"];

/// One cell. A spreadsheet runs a text that starts with one of these signs as a formula, and names of builds come from
/// other people, so such a text gets an apostrophe in front. A negative number is no formula.
fn cell(text: &str) -> String {
    let number = text.parse::<f64>().is_ok_and(f64::is_finite);
    let text = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) && !number { format!("'{text}") } else { text.to_string() };
    if text.contains([',', '"', '\r', '\n']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text }
}

fn line(cells: &[String]) -> String { cells.iter().map(|text| cell(text)).collect::<Vec<_>>().join(",") + "\r\n" }

/// Text as it is, a number with three digits at most, and nothing for anything else.
fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_string(),
        Value::Number(number) => number.as_f64().map(|number| ((number * 1000.0).round() / 1000.0).to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The first of these fields with something in it.
fn first(row: &Value, keys: &[&str]) -> String { keys.iter().map(|key| plain(&row[*key])).find(|text| !text.is_empty()).unwrap_or_default() }

/// The last part of a path only: the folders above it have the name of the user's Windows account.
fn file(path: &Value) -> String { plain(path).rsplit(['/', '\\']).next().unwrap_or("").to_string() }

fn yes(value: &Value) -> String { if value.is_null() || value == false { "no" } else { "yes" }.to_string() }

/// A flight without a measured part has no numbers here: those of its warm-up are no result.
fn flight(flight: &Value) -> [String; 16] {
    let measured = &flight["measured"];
    let track = first(&flight["track_group"], &["label", "key"]);
    ["Freecam".to_string(), first(flight, &["build", "slug"]), first(flight, &["version", "ref"]), first(flight, &["commit"]), first(flight, &["console_label", "console"]),
        if track.is_empty() { first(flight, &["track"]) } else { track }, first(flight, &["started_utc"]), first(&flight["outcome"], &["label"]),
        plain(&measured["fps"]), plain(&measured["low_1pct_fps"]), plain(&flight["quality"]["low_01pct_fps"]), plain(&measured["p95_ms"]), plain(&measured["p99_ms"]),
        plain(&flight["fps_cap"]), yes(&flight["imported"]), file(&flight["dir"])]
}

/// `run` is a kit run or a failed one, which has no numbers.
fn kit_run(run: &Value) -> [String; 16] {
    // Made from the 1% low when the run has no P99, so it is no measured value.
    let p99 = if run["frameTimeDerived"] == true { String::new() } else { plain(&run["frameTimeMs"]) };
    let path = if plain(&run["importPath"]).is_empty() { &run["path"] } else { &run["importPath"] };
    ["Activity Kit".to_string(), first(run, &["build", "name"]), first(run, &["version"]), first(run, &["commit"]), first(run, &["profile", "platform"]),
        String::new(), first(run, &["date"]), first(&run["outcome"], &["label"]), plain(&run["avgFps"]), plain(&run["low1Fps"]), plain(&run["low01Fps"]),
        String::new(), p99, String::new(), yes(&run["imported"]), file(path)]
}

/// The whole file. The mark at its start makes Excel read it as UTF-8. `None` without any result.
pub(crate) fn of(snapshot: &Value) -> Option<String> {
    let rows = |list: &Value, row: fn(&Value) -> [String; 16]| list.as_array().into_iter().flatten().map(|item| line(&row(item))).collect::<Vec<_>>();
    let mut lines = rows(&snapshot["freecam"]["history"], flight);
    lines.extend(rows(&snapshot["results"]["runs"], kit_run));
    lines.extend(rows(&snapshot["failedRuns"], kit_run));
    (!lines.is_empty()).then(|| format!("\u{feff}{}{}", line(&COLUMNS.map(str::to_string)), lines.concat()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_text_that_is_a_formula_stays_a_text() {
        for (text, shown) in [("=1+1", "'=1+1"), ("+cmd", "'+cmd"), ("-lite", "'-lite"), ("@SUM(A1)", "'@SUM(A1)"), ("\t=1", "'\t=1"), ("-inf", "'-inf"), ("-", "'-"),
            ("-1.5", "-1.5"), ("+2", "+2"), ("60.25", "60.25"), ("v0.4", "v0.4"), ("", ""),
            ("a,b", "\"a,b\""), ("say \"hi\"", "\"say \"\"hi\"\"\""), ("two\nlines", "\"two\nlines\""), ("=A1,\"x\"", "\"'=A1,\"\"x\"\"\"")] {
            assert_eq!(cell(text), shown, "{text:?}");
        }
    }

    #[test]
    fn each_flight_and_run_has_a_line() {
        let snapshot = json!({
            "freecam": {"history": [
                {"build": "=evil()", "console_label": "Series S", "started_utc": "2026-12-25T10:00:00Z", "fps_cap": 240, "outcome": {"label": "Completed"}, "track_group": {"label": "city"},
                    "measured": {"fps": 61.23456, "low_1pct_fps": 40, "p95_ms": 20.5, "p99_ms": 25}, "quality": {"low_01pct_fps": 30.5}, "dir": "C:\\Users\\Jane Doe\\freecam\\20261225T100000Z-evil-series-s"},
                {"slug": "warm", "imported": {"from": "a.zip"}, "warmup": {"fps": 99.0}, "measured": null, "outcome": {"label": "Failed"}}]},
            "results": {"runs": [{"build": "Demo", "version": "v1", "commit": "0123abcd", "profile": "Series X", "date": "2026-12-24", "avgFps": 50.5, "low1Fps": 33.0, "frameTimeMs": 30.3, "frameTimeDerived": true,
                "importPath": "/home/jane/results/demo-sx.zip", "outcome": {"label": "Completed"}}]},
            "failedRuns": [{"build": "Broken", "date": "2026-12-23", "path": "C:\\kit\\failed", "outcome": {"label": "Failed"}}]});
        let text = of(&snapshot).unwrap();
        let lines: Vec<&str> = text.strip_prefix('\u{feff}').unwrap().split_terminator("\r\n").collect();
        assert_eq!(lines, [
            "Kind,Build,Version,Commit,Console,Track,Date,Result,Average FPS,1% low FPS,0.1% low FPS,P95 ms,P99 ms,Frame rate cap,Imported,File",
            "Freecam,'=evil(),,,Series S,city,2026-12-25T10:00:00Z,Completed,61.235,40,30.5,20.5,25,240,no,20261225T100000Z-evil-series-s",
            "Freecam,warm,,,,,,Failed,,,,,,,yes,",
            "Activity Kit,Demo,v1,0123abcd,Series X,,2026-12-24,Completed,50.5,33,,,,,no,demo-sx.zip",
            "Activity Kit,Broken,,,,,2026-12-23,Failed,,,,,,,no,failed"]);
        assert!(!text.contains("Jane") && of(&json!({"freecam": {"history": []}})).is_none());
    }
}

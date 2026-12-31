//! Results ZIPs that somebody else made, taken in beside the results of this PC. A flight is unpacked into a folder of
//! its own beside the other flights, a kit run's ZIP is copied into the build folder. Both are marked, so the results
//! of another PC never pass as the user's own.
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use crate::verify;

/// Beside the freecam.json of a flight from elsewhere: which ZIP it is from and what the check of the ZIP found.
const MARK: &str = "imported.json";
/// In the build folder, with a folder for each ZIP. No kit writes its own results into a folder of this name.
const KIT_FOLDER: &str = "imported-results";
/// What the ZIP of a flight has: `flight_zip` packs nothing else.
const TEXTS: [&str; 7] = ["json", "jsonl", "log", "txt", "ini", "toml", "csv"];

/// What `imported.json` says when the flight in this folder is from elsewhere.
pub(crate) fn mark(flight: &Path) -> Option<Value> {
    let file = flight.join(MARK);
    // One that cannot be read marks the flight too.
    file.is_file().then(|| fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).filter(Value::is_object).unwrap_or_else(|| json!({})))
}

/// Whether the ZIP of a kit run is one that was taken in here.
pub(crate) fn is_imported_zip(zip: &Path) -> bool { zip.ancestors().nth(2).and_then(Path::file_name).is_some_and(|name| name == KIT_FOLDER) }

/// The build's name in all lists. The mark comes first, since a long name is cut at its end.
pub(crate) fn name(build: &str) -> String { format!("Imported: {build}") }

/// The row of a kit run in the list, with the mark when its ZIP was taken in here.
pub(crate) fn marked(zip: &Path, mut row: Value) -> Value {
    if is_imported_zip(zip) {
        row["build"] = json!(name(row["build"].as_str().unwrap_or("")));
        row["imported"] = json!(true);
    }
    row
}

/// Takes the ZIP in and says what it was. For a kit run with the copy of its ZIP, which the caller adds to the list.
/// `work` is the build folder, `kit_runs` the ZIPs that are in the list now.
pub(crate) fn take(zip: &Path, work: &Path, kit_runs: &[PathBuf]) -> Result<(Option<PathBuf>, String), String> {
    if !crate::is_zip_path(zip) { return Err("Choose the results ZIP of a Freecam flight or of an Activity Kit run.".into()); }
    if !work.is_absolute() { return Err("Choose a build folder in Settings first. The imported results are kept there.".into()); }
    let file = zip.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let refused = |why: String| format!("{file} was not imported: {why}");
    if has_flight(zip).map_err(refused)? { flight(zip, &file, &work.join("freecam")).map(|said| (None, said)) }
    else { kit_run(zip, work, kit_runs).map(|copy| (Some(copy), format!("Imported the Activity Kit run of {file}."))) }.map_err(refused)
}

/// Whether it is the ZIP of a flight. Reads only the list of its files, and refuses one that is too much to read.
fn has_flight(zip: &Path) -> Result<bool, String> {
    let failed = |err: &dyn std::fmt::Display| format!("it could not be read ({err}).");
    let mut archive = zip::ZipArchive::new(fs::File::open(zip).map_err(|err| failed(&err))?).map_err(|err| failed(&err))?;
    if archive.len() > verify::MOST_FILES { return Err(format!("it has {} files, which no results ZIP has.", archive.len())); }
    let mut bytes = 0u64;
    for at in 0..archive.len() { bytes = bytes.saturating_add(archive.by_index_raw(at).map_err(|err| failed(&err))?.size()); }
    if bytes > verify::MOST_BYTES { return Err("its files are larger than those of any results ZIP.".into()); }
    let found = archive.file_names().any(|name| name.is_ok_and(|name| name == "freecam.json"));
    Ok(found)
}

/// Why a file of this name is not written, or nothing. The names come from whoever made the ZIP: `..`, a drive or an
/// absolute path lead out of the folder, and Windows opens a device for some names and drops a dot at the end.
fn wrong_name(name: &str) -> Option<&'static str> {
    let device = |part: &str| {
        let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
        ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
            || ["COM", "LPT"].iter().any(|port| stem.strip_prefix(port).is_some_and(|number| number.chars().count() == 1 && !number.starts_with(|c: char| c.is_ascii_alphabetic())))
    };
    let bad = |part: &str| part.is_empty() || part.ends_with(['.', ' ']) || part.contains(|c: char| c.is_control() || "\\:*?\"<>|".contains(c)) || device(part);
    if name.split('/').any(bad) { return Some("its path is not safe"); }
    let known = name == verify::SUMS || Path::new(name).extension().is_some_and(|ext| ext == "html" || TEXTS.iter().any(|known| ext.eq_ignore_ascii_case(known)));
    (!known).then_some("no flight writes such a file")
}

/// Checks and unpacks a flight. `root` has the flights of this PC.
fn flight(zip: &Path, file: &str, root: &Path) -> Result<String, String> {
    let files = verify::read(zip)?;
    let summary = verify::parsed(&files, "freecam.json");
    if !summary.is_object() { return Err("its freecam.json is damaged.".into()); }
    let mut names = HashSet::new();
    for name in files.keys() {
        if let Some(why) = wrong_name(name) { return Err(format!("it holds {name:?}, and {why}.")); }
        if !names.insert(name.to_lowercase()) { return Err(format!("it has two files with the name {name}.")); }
    }
    let found = verify::check(&files);
    let said = |check: &Value| {
        let detail = check["detail"].as_str().unwrap_or("");
        let parts: Vec<&str> = detail.split("; ").collect();
        if parts.len() > 3 { format!("{} and {} more", parts[..3].join("; "), parts.len() - 3) } else { detail.trim_end_matches('.').to_string() }
    };
    let checks = found["checks"].as_array().map(Vec::as_slice).unwrap_or_default();
    // Files that were changed, or numbers that the frames do not give. The other two checks are about the build and
    // the points, which are made anew here: the flight comes in with what they found.
    if let Some(wrong) = checks.iter().find(|check| check["status"] == "FAIL" && (check["check"] == "Files" || check["check"] == "Numbers")) {
        return Err(format!("its results do not hold. {}.", said(wrong)));
    }
    let flown = |flight: &Value| ["started_utc", "finished_utc", "console"].map(|key| flight[key].as_str().unwrap_or("").to_string());
    if !flown(&summary)[0].is_empty() && crate::freecam::history(root).iter().any(|own| own["imported"].is_null() && flown(own) == flown(&summary)) {
        return Err("this flight was flown on this PC and is in the list.".into());
    }
    let dir = root.join(format!("imported-{}", &verify::sha256(&files["freecam.json"])[..12]));
    if dir.join("freecam.json").is_file() { return Err("this flight was imported before.".into()); }
    let failed = |err: io::Error| format!("it could not be saved ({err}).");
    // Left by an import that was cut off: freecam.json is written last.
    if dir.exists() { fs::remove_dir_all(&dir).map_err(failed)?; }
    let mark = json!({"schema": 1, "from": file, "imported_utc": crate::memguard::utc_now_rfc3339(), "check": found});
    let written = (|| -> io::Result<()> {
        fs::create_dir_all(&dir)?;
        // The mark is the first file: without it the flight would be one of this PC.
        fs::write(dir.join(MARK), serde_json::to_string_pretty(&mark)?)?;
        for (name, body) in files.iter().filter(|(name, _)| !["freecam.json", verify::SUMS].contains(&name.as_str()) && !name.eq_ignore_ascii_case(MARK) && !name.ends_with(".html")) {
            let to = dir.join(name);
            if let Some(folder) = to.parent() { fs::create_dir_all(folder)?; }
            fs::write(to, body)?;
        }
        let last = dir.join("freecam.json");
        fs::write(&last, &files["freecam.json"])?;
        // The list is sorted by this time. As new as the import, somebody else's flight stood above the user's last one.
        if let Some(time) = flown(&summary).iter().rev().skip(1).find_map(|text| utc(text)) { fs::File::options().write(true).open(&last)?.set_modified(time.min(SystemTime::now()))?; }
        Ok(())
    })();
    if let Err(err) = written {
        let _ = fs::remove_dir_all(&dir);
        return Err(failed(err));
    }
    let open: Vec<String> = checks.iter().filter(|check| check["status"] != "PASS").map(said).collect();
    let build = ["build", "slug"].iter().filter_map(|key| summary[*key].as_str()).find(|name| !name.trim().is_empty()).unwrap_or("an unnamed build");
    Ok(format!("Imported the flight of {build} from {file}.{}", if open.is_empty() { String::new() } else { format!(" Note: {}.", open.join(". ")) }))
}

/// Copies the ZIP of a kit run, so it stays when the download is deleted. The ZIP itself stays as its maker packed it.
fn kit_run(zip: &Path, work: &Path, kit_runs: &[PathBuf]) -> Result<PathBuf, String> {
    let data = crate::read_result_zip(zip).unwrap_or_default();
    if data.screen.is_null() && data.summary.is_null() && data.passes.is_empty() && data.gate.is_null() {
        return Err("it has no results of a Freecam flight or an Activity Kit run.".into());
    }
    let size = |path: &Path| fs::metadata(path).ok().map(|info| info.len());
    let hash = crate::sha256_file(zip);
    if hash.is_empty() { return Err("it could not be read.".into()); }
    if kit_runs.iter().any(|run| size(run) == size(zip) && crate::sha256_file(run) == hash) { return Err("this run is in the list already.".into()); }
    let dir = work.join(KIT_FOLDER).join(&hash[..12]);
    let copy = dir.join(zip.file_name().unwrap_or_default());
    fs::create_dir_all(&dir).and_then(|()| fs::copy(zip, &copy)).map_err(|err| format!("it could not be saved ({err})."))?;
    Ok(copy)
}

/// The time of `2026-12-25T19:58:47Z`.
fn utc(text: &str) -> Option<SystemTime> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let numbers = |text: &str, sign: char| text.split(sign).map(|part| part.split('.').next()?.parse::<i64>().ok()).collect::<Option<Vec<i64>>>();
    let (date, time) = (numbers(date, '-')?, numbers(time, ':')?);
    let (&[year, month @ 1..=12, day @ 1..=31], &[hour @ 0..=23, minute @ 0..=59, second @ 0..=60]) = (date.as_slice(), time.as_slice()) else { return None };
    if !(1970..=9999).contains(&year) { return None; }
    // Days since 1970, with March as the first month, so the leap day is the last of its year.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 1 - 719_468;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(days * 86_400 + hour * 3600 + minute * 60 + second).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_repairs::ScratchFolder;
    use std::io::Write;

    fn pack(path: &Path, files: &[(&str, String)]) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, body) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    /// The files of a flight with their sums.
    fn packed(mut files: Vec<(&'static str, String)>) -> Vec<(&'static str, String)> {
        let sums: Vec<(String, String)> = files.iter().map(|(name, body)| (name.to_string(), verify::sha256(body.as_bytes()))).collect();
        files.push((verify::SUMS, verify::sums(&sums)));
        files
    }

    fn summary(started: &str) -> String {
        json!({"kind": "freecam", "build": "Demo", "slug": "demo-1a2b3c", "console": "series-s", "started_utc": started, "finished_utc": "2026-12-25T10:10:00Z", "complete": false, "measured": null}).to_string()
    }

    #[test]
    fn a_flight_from_elsewhere_is_listed_and_marked() {
        let dir = ScratchFolder::new("import-flight").unwrap();
        let (zip, root) = (dir.0.join("demo-ss-freecam-20261225T100000Z.zip"), dir.0.join("freecam"));
        pack(&zip, &packed(vec![("freecam.json", summary("2026-12-25T10:00:00Z")), ("measured/run/frames.csv", "a,b\n".into()), ("report.html", "<p>".into()), ("imported.json", "{}".into())]));
        let (copy, said) = take(&zip, &dir.0, &[]).unwrap();
        assert!(copy.is_none() && said.starts_with("Imported the flight of Demo from demo-ss-freecam-20261225T100000Z.zip. Note: "), "{said}");
        let list = crate::freecam::history(&root);
        assert_eq!((list.len(), &list[0]["build"], &list[0]["imported"]["from"]), (1, &json!("Imported: Demo"), &json!("demo-ss-freecam-20261225T100000Z.zip")));
        assert_eq!((&list[0]["zip"], &list[0]["imported"]["check"]["overall"]), (&Value::Null, &json!("HOLD")));
        let flight = PathBuf::from(list[0]["dir"].as_str().unwrap());
        assert!(flight.join("measured/run/frames.csv").is_file() && !flight.join("report.html").exists() && mark(&flight).is_some());
        assert_eq!(fs::metadata(flight.join("freecam.json")).unwrap().modified().unwrap(), utc("2026-12-25T10:10:00Z").unwrap());
        assert!(take(&zip, &dir.0, &[]).unwrap_err().ends_with("this flight was imported before."));
        // Cut off before its freecam.json: the next import begins anew.
        fs::remove_file(flight.join("freecam.json")).unwrap();
        assert!(take(&zip, &dir.0, &[]).is_ok());
    }

    #[test]
    fn a_flight_of_this_pc_stays_the_users_own() {
        let dir = ScratchFolder::new("import-own").unwrap();
        let own = dir.0.join("freecam").join("20261225T100000Z-demo-1a2b3c-series-s");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("freecam.json"), summary("2026-12-25T10:00:00Z")).unwrap();
        let zip = dir.0.join("a.zip");
        pack(&zip, &packed(vec![("freecam.json", summary("2026-12-25T10:00:00Z"))]));
        assert!(take(&zip, &dir.0, &[]).unwrap_err().contains("flown on this PC"));
        let list = crate::freecam::history(&dir.0.join("freecam"));
        assert_eq!((list.len(), &list[0]["build"], &list[0]["imported"]), (1, &json!("Demo"), &Value::Null));
    }

    #[test]
    fn nothing_is_written_outside_the_folder_of_the_flight() {
        let dir = ScratchFolder::new("import-unsafe").unwrap();
        let (zip, work) = (dir.0.join("a.zip"), dir.0.join("work"));
        for name in ["../out.txt", "a/../../out.txt", "/out.txt", "C:/out.txt", "a\\..\\out.txt", "a//b.txt", "nul.txt", "a/COM1.log", "a/b.txt.", "a/b.txt:c.txt", "run.exe", "go.lnk", "noending", "freecam.JSON"] {
            pack(&zip, &packed(vec![("freecam.json", summary("2026-12-25T10:00:00Z")), (name, "x".into())]));
            assert!(take(&zip, &work, &[]).unwrap_err().starts_with("a.zip was not imported: it h"), "{name}");
            assert!(!work.exists() && !dir.0.join("out.txt").exists(), "{name}");
        }
        for good in ["measured/run/game-stdout.txt", "settings/7952987A/settings.ini", "zone-2.json", "report.html", "console.log", "COMBAT1.csv", "SHA256SUMS"] { assert_eq!(wrong_name(good), None, "{good}"); }
    }

    #[test]
    fn a_changed_flight_is_refused_with_the_reason() {
        let dir = ScratchFolder::new("import-changed").unwrap();
        let zip = dir.0.join("a.zip");
        let mut files = packed(vec![("freecam.json", summary("2026-12-25T10:00:00Z")), ("fair.json", "{}".into())]);
        files[1].1 = "{\"fidelity\": 100}".into();
        pack(&zip, &files);
        assert_eq!(take(&zip, &dir.0, &[]).unwrap_err(), "a.zip was not imported: its results do not hold. fair.json was changed.");
        pack(&zip, &[("freecam.json", "[]".into())]);
        assert!(take(&zip, &dir.0, &[]).unwrap_err().contains("damaged"));
        fs::write(&zip, "no zip").unwrap();
        assert!(take(&zip, &dir.0, &[]).unwrap_err().contains("could not be read"));
        assert!(take(&dir.0.join("a.exe"), &dir.0, &[]).unwrap_err().starts_with("Choose"));
        assert!(take(&zip, Path::new(""), &[]).unwrap_err().contains("Settings"));
        assert!(!dir.0.join("freecam").exists());
    }

    #[test]
    fn a_kit_run_from_elsewhere_is_copied_and_marked() {
        let dir = ScratchFolder::new("import-kit").unwrap();
        let zip = dir.0.join("demo-1a2b3c-ss.zip");
        pack(&zip, &[("gate_receipt.json", json!({"overall": "HOLD", "gates": {}}).to_string()), ("build-info.json", json!({"name": "demo", "display": "Demo"}).to_string())]);
        let before = fs::read(&zip).unwrap();
        let (copy, said) = take(&zip, &dir.0, &[]).unwrap();
        let copy = copy.unwrap();
        assert!(is_imported_zip(&copy) && !is_imported_zip(&zip) && said.contains("demo-1a2b3c-ss.zip"));
        assert_eq!(fs::read(&copy).unwrap(), before, "nothing of this PC is added to it");
        let results = crate::results_data(&json!({"imports": [copy.to_string_lossy()]}));
        let run = &results["runs"][0];
        assert!(run["imported"] == true && run["build"].as_str().unwrap().starts_with("Imported: "), "{run}");
        assert_eq!((&results["gateOverall"], &results["count"]), (&json!(""), &json!(0)), "no verdict of this PC");
        assert!(take(&zip, &dir.0, &[copy]).unwrap_err().contains("in the list already"));
        pack(&zip, &[("readme.txt", "x".into())]);
        assert!(take(&zip, &dir.0, &[]).unwrap_err().contains("no results"));
    }

    #[test]
    fn times_are_read() {
        let seconds = |text: &str| utc(text).map(|time| time.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs());
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(seconds("2026-12-25T19:58:47Z"), Some(1_798_228_727));
        assert_eq!(seconds("2024-02-29T12:00:00.5Z"), Some(1_709_208_000));
        for bad in ["", "2026-12-25", "2026-13-01T00:00:00Z", "2026-12-25T24:00:00Z", "a-b-cT0:0:0Z", "99999999999-01-01T00:00:00Z"] { assert_eq!(utc(bad), None, "{bad}"); }
    }
}

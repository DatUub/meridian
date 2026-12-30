"""Native Linux Freecam launcher for PengVIn builds.

Meridian embeds this file with include_str! and runs it as `python3 -u -c ...`.
It stages the Freecam plugin as a documented PengVIn native mod, launches the
build, collects camera.json and MangoHud frame times, and writes a schema 1
result.json compatible with src-tauri/src/runner.rs.

Nothing is injected into the game, an existing mods folder is never changed,
and a failed/incomplete flight never becomes status "ok".
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

SCHEMA = 1
RUNNER_VERSION = "0.1.0"
CONSOLES = ("series-s", "series-x")
MIN_COVERED = 0.9
MOD_ID = "libmeridian_camera"
MOD_LIBRARY = "libmeridian_camera.so"
MAX_ROUTE_SECONDS = 3600.0
MAX_SAMPLES = 60_000
MAX_CLOCK_CHANGES = 256
MAX_ZONES = 64
MAX_SETTLE_S = 300.0
MAX_PLACE_M = 1e5
MAX_PITCH_DEG = 89.0
MAX_ENEMIES = 256
MAX_ENEMY_OFFSET_M = 1000.0
FT_COLUMNS = {"frametime", "frametime_ms", "frame_time", "frame_time_ms", "frametimems"}
ROUTE_KEYS = {"schema", "name", "origin", "time_of_day", "weather", "fov_deg", "clock_changes", "samples"}
TRACK_KEYS = {"schema", "name", "origin", "zones"}
SAMPLE_KEYS = {"t", "x", "y", "z", "yaw", "pitch"}
ZONE_KEYS = {"name", "route", "place", "settle_s", "scene"}
PLACE_KEYS = {"x", "y", "z"}
SCENE_KEYS = {"invincible", "no_wanted", "traffic", "probe_ground", "map_ground", "riot", "gang_war", "enemies"}
ENEMY_KEYS = {"t", "model", "east_m", "north_m"}
CLOCK_CHANGE_KEYS = {"t", "time_of_day"}
WEATHER_NAME = re.compile(r"^[A-Za-z0-9_]+$")
HEX32 = re.compile(r"^0[xX][0-9a-fA-F]+$")


class Refusal(Exception):
    """The flight was refused before the game was started (exit code 2)."""


def absolute(value: str | os.PathLike[str]) -> Path:
    return Path(os.path.expanduser(str(value))).resolve(strict=False)


def is_number(value) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(float(value))


def is_u32(value) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and 0 <= value <= 0xFFFFFFFF


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str | None:
    try:
        h = hashlib.sha256()
        with path.open("rb") as handle:
            for chunk in iter(lambda: handle.read(1024 * 1024), b""):
                h.update(chunk)
        return h.hexdigest()
    except OSError:
        return None


def empty_camera() -> dict:
    return {
        "lag_frames": None,
        "max_position_error_m": None,
        "max_heading_error_deg": None,
        "samples": None,
    }


def empty_capture() -> dict:
    return {
        "tool": None,
        "sha256": None,
        "runtime": None,
        "frames": None,
        "seconds": None,
        "fps": None,
        "low_1pct_fps": None,
        "p50_ms": None,
        "p95_ms": None,
        "p99_ms": None,
        "max_ms": None,
        "gpu_busy_mean_ms": None,
        "gpu_busy_p95_ms": None,
    }


def empty_route() -> dict:
    return {
        "name": None,
        "sha256": None,
        "seconds": None,
        "time_of_day": None,
        "weather": None,
    }


def new_result(build: Path | None, game_exe: Path | None, console: str | None) -> dict:
    return {
        "schema": SCHEMA,
        "runner_version": RUNNER_VERSION,
        "status": "failed",
        "reason": "the runner did not finish",
        "build": {"exe": str(build) if build is not None else None, "sha256": None},
        "game": {"exe": str(game_exe) if game_exe is not None else None, "blake3": None},
        "console": console,
        "route": empty_route(),
        "camera": empty_camera(),
        "capture": empty_capture(),
        "game_exit_code": None,
    }


def write_json_atomic(path: Path, value: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, raw = tempfile.mkstemp(prefix=".result-", suffix=".tmp", dir=str(path.parent))
    tmp = Path(raw)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            json.dump(value, handle, indent=2, ensure_ascii=False, allow_nan=False)
            handle.write("\n")
            handle.flush()
        os.replace(tmp, path)
    except Exception:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def write_result(out: Path, result: dict) -> None:
    write_json_atomic(out / "result.json", result)


# ---------------------------------------------------------------- route and track files

def valid_time(text) -> bool:
    if not isinstance(text, str) or len(text) != 5 or text[2] != ":":
        return False
    hh, mm = text[:2], text[3:]
    return hh.isdigit() and mm.isdigit() and int(hh) < 24 and int(mm) < 60


def valid_weather(text) -> bool:
    if not isinstance(text, str) or not text:
        return False
    if HEX32.match(text):
        try:
            value = int(text[2:], 16)
        except ValueError:
            return False
        return 0 < value <= 0xFFFFFFFF
    return WEATHER_NAME.match(text) is not None


def parse_route(path: Path) -> dict:
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise Refusal(f"{path}: {exc}") from exc
    try:
        text = raw.decode("utf-8-sig")
    except UnicodeDecodeError as exc:
        raise Refusal(f"{path}: not UTF-8: {exc}") from exc
    try:
        obj = json.loads(text)
    except ValueError as exc:
        raise Refusal(f"{path}: {exc}") from exc
    if not isinstance(obj, dict):
        raise Refusal(f"{path}: route is not a JSON object")
    extra = set(obj) - ROUTE_KEYS
    if extra:
        raise Refusal(f"{path}: unknown field {sorted(extra)[0]!r}")
    for key in ("schema", "name", "origin", "time_of_day", "weather", "samples"):
        if key not in obj:
            raise Refusal(f"{path}: missing field {key!r}")
    if obj["schema"] != 1 or isinstance(obj["schema"], bool):
        raise Refusal(f"{path}: schema {obj['schema']!r} is not known, only 1")
    if not isinstance(obj["name"], str) or not obj["name"].strip():
        raise Refusal(f"{path}: name or origin is empty")
    if not isinstance(obj["origin"], str) or not obj["origin"].strip():
        raise Refusal(f"{path}: name or origin is empty")
    if not valid_time(obj["time_of_day"]):
        raise Refusal(f"{path}: time_of_day {obj['time_of_day']!r} is not HH:MM")
    if not valid_weather(obj["weather"]):
        raise Refusal(f"{path}: weather {obj['weather']!r} is neither a name nor 0x and a hash")
    fov = obj.get("fov_deg")
    if fov is not None:
        if not is_number(fov) or not (1.0 <= float(fov) <= 170.0):
            raise Refusal(f"{path}: fov_deg is not between 1 and 170")
    samples = obj["samples"]
    if not isinstance(samples, list) or not (2 <= len(samples) <= MAX_SAMPLES):
        count = len(samples) if isinstance(samples, list) else "not a list"
        raise Refusal(f"{path}: a route has 2 to {MAX_SAMPLES} samples, not {count}")
    previous = None
    for index, sample in enumerate(samples):
        if not isinstance(sample, dict) or set(sample) != SAMPLE_KEYS:
            raise Refusal(f"{path}: sample {index} has the wrong fields")
        if not all(is_number(sample[k]) for k in ("t", "x", "y", "z", "yaw", "pitch")):
            raise Refusal(f"{path}: sample {index} has a place or an angle that can't be flown")
        if not all(abs(float(sample[k])) < MAX_PLACE_M for k in ("x", "y", "z")):
            raise Refusal(f"{path}: sample {index} has a place or an angle that can't be flown")
        if not (-MAX_PITCH_DEG <= float(sample["pitch"]) <= MAX_PITCH_DEG):
            raise Refusal(f"{path}: sample {index} has a place or an angle that can't be flown")
        if index == 0 and float(sample["t"]) != 0.0:
            raise Refusal(f"{path}: the first sample's t is not 0")
        if previous is not None and float(sample["t"]) <= previous:
            raise Refusal(f"{path}: the time does not grow at sample {index}")
        previous = float(sample["t"])
    seconds = float(samples[-1]["t"])
    if seconds > MAX_ROUTE_SECONDS:
        raise Refusal(f"{path}: the route is longer than {MAX_ROUTE_SECONDS:g} s")
    changes = obj.get("clock_changes", [])
    if changes is None:
        changes = []
    if not isinstance(changes, list):
        raise Refusal(f"{path}: clock_changes is not a list")
    if len(changes) > MAX_CLOCK_CHANGES:
        raise Refusal(f"{path}: more than {MAX_CLOCK_CHANGES} clock changes")
    last_t = 0.0
    for index, change in enumerate(changes):
        if not isinstance(change, dict) or set(change) != CLOCK_CHANGE_KEYS:
            raise Refusal(f"{path}: clock_changes[{index}] has the wrong fields")
        if not is_number(change["t"]) or not (last_t < float(change["t"]) < seconds):
            raise Refusal(
                f"{path}: clock_changes[{index}] t={change['t']!r} must grow strictly inside (0, {seconds:g})"
            )
        if not valid_time(change["time_of_day"]):
            raise Refusal(f"{path}: clock_changes[{index}] time_of_day {change['time_of_day']!r} is not HH:MM")
        last_t = float(change["t"])
    return {
        "kind": "route",
        "file": path,
        "name": obj["name"],
        "sha256": sha256_bytes(raw),
        "seconds": seconds,
        "time_of_day": obj["time_of_day"],
        "weather": obj["weather"],
    }


def check_bool(value, where: str) -> bool:
    if not isinstance(value, bool):
        raise Refusal(f"{where} must be true or false")
    return value


def parse_scene(scene, route_seconds: float, where: str) -> None:
    if scene is None:
        return
    if not isinstance(scene, dict):
        raise Refusal(f"{where}: scene is not a JSON object")
    extra = set(scene) - SCENE_KEYS
    if extra:
        raise Refusal(f"{where}: unknown scene field {sorted(extra)[0]!r}")
    for key in ("invincible", "no_wanted", "probe_ground", "map_ground", "riot", "gang_war"):
        if key in scene:
            check_bool(scene[key], f"{where}: scene.{key}")
    traffic = scene.get("traffic", "natural")
    if traffic != "natural":
        if not is_number(traffic) or not (0.0 <= float(traffic) <= 1.0):
            raise Refusal(f"{where}: traffic {traffic!r} is not \"natural\" or a factor in 0..=1")
    enemies = scene.get("enemies", [])
    if not isinstance(enemies, list):
        raise Refusal(f"{where}: scene.enemies is not a list")
    if len(enemies) > MAX_ENEMIES:
        raise Refusal(f"{where}: more than {MAX_ENEMIES} enemies")
    for index, enemy in enumerate(enemies):
        if not isinstance(enemy, dict) or set(enemy) != ENEMY_KEYS:
            raise Refusal(f"{where}: enemies[{index}] has the wrong fields")
        if not is_number(enemy["t"]) or not (0.0 <= float(enemy["t"]) <= route_seconds):
            raise Refusal(f"{where}: enemies[{index}] t is outside 0..={route_seconds:g}")
        model = enemy["model"]
        if not isinstance(model, str):
            raise Refusal(f"{where}: enemies[{index}] model is not a hex hash")
        digits = model[2:] if model[:2] in ("0x", "0X") else model
        try:
            value = int(digits, 16)
        except ValueError as exc:
            raise Refusal(f"{where}: enemies[{index}] model is not a hex hash") from exc
        if value <= 0 or value > 0xFFFFFFFFFFFFFFFF:
            raise Refusal(f"{where}: enemies[{index}] model is not a 64-bit hex hash")
        for key in ("east_m", "north_m"):
            if not is_number(enemy[key]) or abs(float(enemy[key])) > MAX_ENEMY_OFFSET_M:
                raise Refusal(f"{where}: enemies[{index}] offset is out of range")
    unsupported = []
    if scene.get("riot", False):
        unsupported.append("riot")
    if scene.get("gang_war", False):
        unsupported.append("gang_war")
    if enemies:
        unsupported.append("enemies")
    if unsupported:
        raise Refusal(f"{where}: unsupported scene control(s): {', '.join(unsupported)}")


def parse_track(path: Path) -> dict:
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise Refusal(f"{path}: {exc}") from exc
    try:
        text = raw.decode("utf-8-sig")
    except UnicodeDecodeError as exc:
        raise Refusal(f"{path}: not UTF-8: {exc}") from exc
    try:
        obj = json.loads(text)
    except ValueError as exc:
        raise Refusal(f"{path}: {exc}") from exc
    if not isinstance(obj, dict):
        raise Refusal(f"{path}: track is not a JSON object")
    extra = set(obj) - TRACK_KEYS
    if extra:
        raise Refusal(f"{path}: unknown field {sorted(extra)[0]!r}")
    for key in ("schema", "name", "origin", "zones"):
        if key not in obj:
            raise Refusal(f"{path}: missing field {key!r}")
    if obj["schema"] != 1 or isinstance(obj["schema"], bool):
        raise Refusal(f"{path}: schema {obj['schema']!r} is not known, only 1")
    if not isinstance(obj["name"], str) or not obj["name"].strip():
        raise Refusal(f"{path}: name or origin is empty")
    if not isinstance(obj["origin"], str) or not obj["origin"].strip():
        raise Refusal(f"{path}: name or origin is empty")
    zones_file = obj["zones"]
    if not isinstance(zones_file, list) or not (1 <= len(zones_file) <= MAX_ZONES):
        count = len(zones_file) if isinstance(zones_file, list) else "not a list"
        raise Refusal(f"{path}: a track has 1 to {MAX_ZONES} zones, not {count}")
    base = path.parent
    zones = []
    names = set()
    for index, zone in enumerate(zones_file):
        z_num = index + 1
        if not isinstance(zone, dict):
            raise Refusal(f"{path}: zone {z_num}: not a JSON object")
        extra = set(zone) - ZONE_KEYS
        if extra:
            raise Refusal(f"{path}: zone {z_num}: unknown field {sorted(extra)[0]!r}")
        route_rel = zone.get("route")
        if not isinstance(route_rel, str) or not route_rel.strip():
            raise Refusal(f"{path}: zone {z_num}: route path is empty")
        rel_path = Path(route_rel)
        if rel_path.is_absolute() or any(part == ".." for part in rel_path.parts):
            raise Refusal(f"{path}: zone {z_num}: route must stay beside the track file (no .. or root)")
        route_path = (base / rel_path).resolve(strict=False)
        try:
            route = parse_route(route_path)
        except Refusal as exc:
            raise Refusal(f"{path}: zone {z_num} ({route_rel}): {exc}") from exc
        name = zone.get("name")
        if name is not None:
            if not isinstance(name, str) or not name.strip():
                raise Refusal(f"{path}: zone {z_num}: name is empty")
        else:
            name = route["name"]
        if name in names:
            raise Refusal(f"{path}: zone {z_num}: duplicate zone name {name!r}")
        names.add(name)
        settle = zone.get("settle_s")
        if settle is not None:
            if not is_number(settle) or not (0.0 <= float(settle) <= MAX_SETTLE_S):
                raise Refusal(f"{path}: zone {z_num}: settle_s {settle!r} is not in 0..={MAX_SETTLE_S:g}")
        place = zone.get("place")
        if place is not None:
            if not isinstance(place, dict) or set(place) != PLACE_KEYS:
                raise Refusal(f"{path}: zone {z_num}: place has the wrong fields")
            if not all(is_number(place[k]) and abs(float(place[k])) < MAX_PLACE_M for k in PLACE_KEYS):
                raise Refusal(f"{path}: zone {z_num}: place has coordinates that can't be used")
        parse_scene(zone.get("scene"), route["seconds"], f"{path}: zone {z_num} ({name})")
        zones.append({
            "name": name,
            "route_file": route_rel,
            "route": route,
            "place": place,
            "settle_s": settle,
        })
    track_sha = sha256_bytes(raw)
    h = hashlib.sha256()
    h.update(b"meridian-track-v1\n")
    h.update(track_sha.encode("ascii"))
    h.update(b"\n")
    for zone in zones:
        h.update(zone["route"]["sha256"].encode("ascii"))
        h.update(b"\n")
    return {
        "kind": "track",
        "file": path,
        "name": obj["name"],
        "sha256": h.hexdigest(),
        "zones": zones,
    }


def load_route_or_track(path: Path) -> dict:
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise Refusal(f"{path}: {exc}") from exc
    try:
        obj = json.loads(raw.decode("utf-8-sig"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise Refusal(f"{path}: {exc}") from exc
    if isinstance(obj, dict) and "zones" in obj:
        return parse_track(path)
    return parse_route(path)


def route_info(route: dict) -> dict:
    return {
        "name": route["name"],
        "sha256": route["sha256"],
        "seconds": route["seconds"],
        "time_of_day": route["time_of_day"],
        "weather": route["weather"],
    }


def zone_result(zone: dict) -> dict:
    return {
        "name": zone["name"],
        "route_sha256": zone["route"]["sha256"],
        "seconds": zone["route"]["seconds"],
        "status": None,
        "reason": None,
        "camera": empty_camera(),
        "capture": empty_capture(),
    }


# ---------------------------------------------------------------- MangoHud and statistics

def read_mangohud(path: Path) -> tuple[list[tuple[float, float]], str | None]:
    """Parse a MangoHud CSV log into (seconds since log start, frametime ms) rows."""
    try:
        text = path.read_text(encoding="utf-8-sig", errors="replace")
    except OSError as exc:
        return [], f"MangoHud log can't be read: {exc}"
    lines = text.splitlines()
    header_at = None
    ft_col = None
    elapsed_col = None
    elapsed_unit = "ns"
    for index, line in enumerate(lines):
        cells = [cell.strip() for cell in line.split(",")]
        lower = [cell.lower() for cell in cells]
        for column, name in enumerate(lower):
            if name in FT_COLUMNS:
                header_at, ft_col = index, column
                if "elapsed" in lower:
                    elapsed_col, elapsed_unit = lower.index("elapsed"), "ns"
                elif "elapsed_ms" in lower:
                    elapsed_col, elapsed_unit = lower.index("elapsed_ms"), "ms"
                elif "elapsed_s" in lower:
                    elapsed_col, elapsed_unit = lower.index("elapsed_s"), "s"
                break
        if header_at is not None:
            break
    if header_at is None or ft_col is None:
        return [], "MangoHud capture has no frametime column"
    raw_rows: list[tuple[float | None, float, float]] = []
    cumulative_ms = 0.0
    for line in lines[header_at + 1:]:
        line = line.strip()
        if not line:
            continue
        cells = [cell.strip() for cell in line.split(",")]
        if len(cells) <= ft_col:
            continue
        if elapsed_col is not None and len(cells) <= elapsed_col:
            continue
        try:
            frame_ms = float(cells[ft_col])
        except ValueError:
            continue
        if not math.isfinite(frame_ms) or frame_ms <= 0.0:
            continue
        elapsed_value = None
        if elapsed_col is not None:
            try:
                elapsed_value = float(cells[elapsed_col])
            except ValueError:
                elapsed_value = None
            if elapsed_value is not None and (not math.isfinite(elapsed_value) or elapsed_value < 0.0):
                elapsed_value = None
        raw_rows.append((elapsed_value, frame_ms, cumulative_ms))
        cumulative_ms += frame_ms
    if not raw_rows:
        return [], "MangoHud logged no frames of the measured time"
    elapsed_values = [row[0] for row in raw_rows if row[0] is not None]
    if elapsed_col is not None and len(elapsed_values) == len(raw_rows):
        maximum = max(elapsed_values)
        if elapsed_unit == "s":
            factor = 1.0
        elif elapsed_unit == "ms":
            factor = 0.001
        else:
            # MangoHud's elapsed column is nanoseconds. If a stand-in log wrote
            # seconds or milliseconds under the same header, choose the unit
            # whose converted duration is closest to the summed frame times.
            cumulative_seconds = cumulative_ms / 1000.0
            factor = 1e-9
            if cumulative_seconds > 0.0 and maximum > 0.0:
                candidates = (1e-9, 1e-3, 1.0)
                factor = min(
                    candidates,
                    key=lambda candidate: abs(math.log((maximum * candidate) / cumulative_seconds)),
                )
        rows = [(float(elapsed) * factor, ms) for elapsed, ms, _ in raw_rows]  # type: ignore[arg-type]
    else:
        rows = [(cumulative / 1000.0, ms) for _, ms, cumulative in raw_rows]
    return rows, None


def select_window(rows: list[tuple[float, float]], duration_s: float,
                  camera_mtime: float, log_mtime: float) -> list[float]:
    if not rows:
        return []
    last_t = rows[-1][0]
    # MangoHud writes rows as frames happen. If the game kept logging after the
    # plugin wrote camera.json, remove those trailing seconds from the window.
    trailing = max(0.0, log_mtime - camera_mtime)
    end_t = last_t - trailing
    start_t = end_t - duration_s
    tol = 1e-6 + abs(last_t) * 1e-9
    picked = [ms for at, ms in rows if start_t - tol <= at <= end_t + tol]
    if picked:
        return picked
    # A log whose mtime is unreliable or whose elapsed clock differs still
    # yields the final flight-duration slice of its real frames.
    picked = [ms for at, ms in rows if at >= last_t - duration_s - tol]
    if picked:
        return picked
    average_ms = sum(ms for _, ms in rows) / len(rows)
    count = max(1, min(len(rows), round(duration_s * 1000.0 / average_ms)))
    return [ms for _, ms in rows[-count:]]


def capture_from_mangohud(folder: Path, duration_s: float, camera_path: Path) -> tuple[Path | None, list[float] | None, str | None]:
    if not folder.is_dir():
        return None, None, "MangoHud wrote no log: is it installed, with its Vulkan layer?"
    logs = [
        path for path in sorted(folder.iterdir())
        if path.is_file() and path.suffix.lower() == ".csv" and not path.name.lower().endswith("_summary.csv")
    ]
    if not logs:
        return None, None, "MangoHud wrote no log: is it installed, with its Vulkan layer?"
    try:
        camera_mtime = camera_path.stat().st_mtime
    except OSError:
        camera_mtime = time.time()
    best = None
    parse_error = None
    for log in logs:
        rows, error = read_mangohud(log)
        if error:
            parse_error = parse_error or error
            continue
        try:
            log_mtime = log.stat().st_mtime
        except OSError:
            continue
        picked = select_window(rows, duration_s, camera_mtime, log_mtime)
        if not picked:
            continue
        if best is None or len(picked) > best[0] or (len(picked) == best[0] and log_mtime > best[3]):
            best = (len(picked), log, picked, log_mtime)
    if best is None:
        return None, None, parse_error or "MangoHud logged no frames of the measured time"
    return best[1], best[2], None


def nearest_rank(sorted_values: list[float], percent: int) -> float:
    index = (len(sorted_values) * percent + 99) // 100 - 1
    return sorted_values[max(0, min(len(sorted_values) - 1, index))]


def stats_from_frames(frame_ms: list[float]) -> dict:
    values = [float(ms) for ms in frame_ms if math.isfinite(float(ms)) and float(ms) > 0.0]
    if not values:
        raise ValueError("no positive frame times")
    ordered = sorted(values)
    count = len(ordered)
    total = sum(ordered)
    slow_count = max(count // 100, 1)
    slow = ordered[-slow_count:]
    slow_sum = sum(slow)
    if slow_sum <= 0.0 or total <= 0.0:
        raise ValueError("the frame times are all 0")
    capture = empty_capture()
    capture.update({
        "tool": "MangoHud",
        "runtime": "Vulkan",
        "frames": count,
        "seconds": total / 1000.0,
        "fps": count * 1000.0 / total,
        "low_1pct_fps": 1000.0 * slow_count / slow_sum,
        "p50_ms": nearest_rank(ordered, 50),
        "p95_ms": nearest_rank(ordered, 95),
        "p99_ms": nearest_rank(ordered, 99),
        "max_ms": ordered[-1],
    })
    return capture


# ---------------------------------------------------------------- process and launch helpers

def posix_targets(root_pid: int) -> set[int]:
    """All descendants of root_pid and every process in its new session."""
    proc = Path("/proc")
    if not proc.is_dir():
        return {root_pid} if root_pid > 0 else set()
    edges: dict[int, int] = {}
    sessions: dict[int, int] = {}
    for entry in proc.iterdir():
        if not entry.name.isdigit():
            continue
        try:
            pid = int(entry.name)
            stat = (entry / "stat").read_text(encoding="utf-8", errors="replace")
        except (OSError, ValueError):
            continue
        at = stat.rfind(")")
        if at < 0:
            continue
        rest = stat[at + 2:].split()
        if len(rest) < 4:
            continue
        try:
            ppid, sid = int(rest[1]), int(rest[3])
        except ValueError:
            continue
        edges[pid] = ppid
        sessions[pid] = sid
    targets: set[int] = set()
    stack = [root_pid]
    while stack:
        pid = stack.pop()
        if pid in targets:
            continue
        targets.add(pid)
        stack.extend(child for child, parent in edges.items() if parent == pid)
    targets.update(pid for pid, sid in sessions.items() if sid == root_pid)
    targets.discard(os.getpid())
    return targets


def signal_pids(pids, sig) -> None:
    for pid in list(pids):
        if pid <= 0 or pid == os.getpid():
            continue
        try:
            os.kill(pid, sig)
        except (OSError, ProcessLookupError, PermissionError):
            pass


def terminate_tree(proc: subprocess.Popen) -> None:
    """Stop the host and every child it started, without leaving orphans."""
    root = proc.pid
    if os.name == "nt":
        try:
            subprocess.run(
                ["taskkill", "/PID", str(root), "/T", "/F"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=8,
                check=False,
            )
        except (OSError, subprocess.TimeoutExpired):
            pass
        try:
            proc.kill()
        except OSError:
            pass
        try:
            proc.wait(timeout=5)
        except (OSError, subprocess.TimeoutExpired):
            pass
        return
    targets = posix_targets(root)
    try:
        os.killpg(root, signal.SIGTERM)
    except (OSError, ProcessLookupError, PermissionError):
        pass
    signal_pids(targets, signal.SIGTERM)
    deadline = time.monotonic() + 0.08
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            break
        time.sleep(0.01)
    targets |= posix_targets(root)
    try:
        os.killpg(root, signal.SIGKILL)
    except (OSError, ProcessLookupError, PermissionError):
        pass
    signal_pids(targets, signal.SIGKILL)
    try:
        proc.wait(timeout=5)
    except (OSError, subprocess.TimeoutExpired):
        pass


def cleanup_leftovers(root: int) -> None:
    """After a normal exit, end any child that stayed in the launcher's session."""
    if os.name == "nt" or root <= 0:
        return
    targets = posix_targets(root) - {root}
    if not targets:
        return
    signal_pids(targets, signal.SIGTERM)
    deadline = time.monotonic() + 0.05
    while time.monotonic() < deadline and targets:
        alive = set()
        for pid in targets:
            try:
                os.kill(pid, 0)
                alive.add(pid)
            except (OSError, ProcessLookupError, PermissionError):
                pass
        targets = alive
        if targets:
            time.sleep(0.01)
    if targets:
        signal_pids(targets, signal.SIGKILL)


class _WindowsJob:
    """Kill-on-close Windows job so a host's leftover children cannot survive."""

    def __init__(self, kernel32, handle):
        self.kernel32 = kernel32
        self.handle = handle

    @classmethod
    def create(cls):
        if os.name != "nt":
            return None
        try:
            import ctypes
            from ctypes import wintypes

            class BasicLimit(ctypes.Structure):
                _fields_ = [
                    ("PerProcessUserTimeLimit", ctypes.c_int64),
                    ("PerJobUserTimeLimit", ctypes.c_int64),
                    ("LimitFlags", wintypes.DWORD),
                    ("MinimumWorkingSetSize", ctypes.c_size_t),
                    ("MaximumWorkingSetSize", ctypes.c_size_t),
                    ("ActiveProcessLimit", wintypes.DWORD),
                    ("Affinity", ctypes.c_size_t),
                    ("PriorityClass", wintypes.DWORD),
                    ("SchedulingClass", wintypes.DWORD),
                ]

            class IoCounters(ctypes.Structure):
                _fields_ = [
                    ("ReadOperationCount", ctypes.c_uint64),
                    ("WriteOperationCount", ctypes.c_uint64),
                    ("OtherOperationCount", ctypes.c_uint64),
                    ("ReadTransferCount", ctypes.c_uint64),
                    ("WriteTransferCount", ctypes.c_uint64),
                    ("OtherTransferCount", ctypes.c_uint64),
                ]

            class ExtendedLimits(ctypes.Structure):
                _fields_ = [
                    ("BasicLimitInformation", BasicLimit),
                    ("IoInfo", IoCounters),
                    ("ProcessMemoryLimit", ctypes.c_size_t),
                    ("JobMemoryLimit", ctypes.c_size_t),
                    ("PeakProcessMemoryUsed", ctypes.c_size_t),
                    ("PeakJobMemoryUsed", ctypes.c_size_t),
                ]

            kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel32.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
            kernel32.CreateJobObjectW.restype = wintypes.HANDLE
            kernel32.SetInformationJobObject.argtypes = [
                wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD,
            ]
            kernel32.SetInformationJobObject.restype = wintypes.BOOL
            kernel32.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
            kernel32.AssignProcessToJobObject.restype = wintypes.BOOL
            kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
            kernel32.CloseHandle.restype = wintypes.BOOL
            handle = kernel32.CreateJobObjectW(None, None)
            if not handle:
                return None
            limits = ExtendedLimits()
            limits.BasicLimitInformation.LimitFlags = 0x00002000  # KILL_ON_JOB_CLOSE
            ok = kernel32.SetInformationJobObject(
                handle, 9, ctypes.byref(limits), ctypes.sizeof(limits)
            )
            if not ok:
                kernel32.CloseHandle(handle)
                return None
            return cls(kernel32, handle)
        except Exception:
            return None

    def assign(self, proc: subprocess.Popen) -> None:
        try:
            handle = int(getattr(proc, "_handle", 0))
            if handle:
                self.kernel32.AssignProcessToJobObject(self.handle, handle)
        except Exception:
            pass

    def close(self) -> None:
        if self.handle:
            try:
                self.kernel32.CloseHandle(self.handle)
            except Exception:
                pass
            self.handle = None


def host_command(build: Path, args: list[str]) -> list[str]:
    if os.name == "nt" and build.suffix.lower() in (".cmd", ".bat"):
        sysroot = os.environ.get("SystemRoot") or r"C:\Windows"
        cmd_exe = Path(sysroot) / "System32" / "cmd.exe"
        return [str(cmd_exe if cmd_exe.is_file() else os.environ.get("COMSPEC", "cmd.exe")), "/d", "/c", str(build), *args]
    return [str(build), *args]


def host_environment(route_path: Path, out_dir: Path, hud_conf: Path, mangohud_dir: Path) -> dict[str, str]:
    env = os.environ.copy()
    env["MERIDIAN_ROUTE"] = str(route_path)
    env["MERIDIAN_OUT"] = str(out_dir)
    # PengVIn's documented display.hud/display.hud_config settings are the real
    # path; these variables also make the same request explicit for stand-ins.
    options = (
        f"output_folder={mangohud_dir},autostart_log=1,log_duration=0,"
        "log_interval=0,alpha=0,background_alpha=0,fps_limit=0"
    )
    env.pop("DISABLE_MANGOHUD", None)
    env["MANGOHUD"] = "1"
    env["MANGOHUD_CONFIGFILE"] = str(hud_conf)
    env["MANGOHUD_CONFIG"] = options
    return env


def prepare_mod_folder(stage: Path, plugin: Path) -> Path:
    mods = stage / "mods"
    mods.mkdir(parents=True, exist_ok=False)
    destination = mods / MOD_LIBRARY
    # A loose .so at the mods root has mod id "libmeridian_camera". It is a
    # real copy, never a symlink: PengVIn rejects symlinked mods, and this
    # keeps the caller's build/plugin files and mods folders untouched.
    shutil.copyfile(plugin, destination)
    state_dir = mods / ".pengvin"
    state_dir.mkdir(parents=True, exist_ok=False)
    state = f"[enabled]\n{MOD_ID} = true\n"
    (state_dir / "state.toml").write_text(state, encoding="utf-8", newline="\n")
    return mods


def write_hud_config(path: Path, mangohud_dir: Path) -> None:
    # MangoHud config files are newline separated. Keeping the log fully
    # transparent avoids no_display, which disables logging on MangoHud 0.8.4.
    text = (
        f"output_folder={mangohud_dir}\n"
        "autostart_log=1\n"
        "log_duration=0\n"
        "log_interval=0\n"
        "alpha=0\n"
        "background_alpha=0\n"
        "fps_limit=0\n"
    )
    path.write_text(text, encoding="utf-8", newline="\n")


def read_camera(path: Path) -> tuple[dict | None, str | None]:
    if not path.is_file():
        return None, "camera.json was not written by the native Freecam plugin"
    try:
        data = json.loads(path.read_text(encoding="utf-8-sig"))
    except (OSError, ValueError) as exc:
        return None, f"camera.json is not valid: {exc}"
    if not isinstance(data, dict):
        return None, "camera.json is not a JSON object"
    if type(data.get("ok")) is not bool:
        return None, "camera.json ok is not a boolean"
    reason = data.get("reason")
    if not isinstance(reason, str):
        return None, "camera.json reason is not a string"
    frames = data.get("frames")
    if not is_number(frames) or float(frames) < 0.0:
        return None, "camera.json frames is not a non-negative number"
    duration = data.get("duration_s")
    if not is_number(duration) or float(duration) < 0.0:
        return None, "camera.json duration_s is not a non-negative number"
    return {"ok": data["ok"], "reason": reason, "frames": frames, "duration_s": float(duration)}, None


def run_host(proc_command: list[str], env: dict[str, str], cwd: Path,
             deadline: float, timeout_limit: float, cancel: threading.Event,
             stdout_path: Path, stderr_path: Path) -> tuple[int | None, str | None, str | None]:
    """Returns (returncode, termination, spawn_error). termination is cancelled/timed_out."""
    kwargs: dict = {
        "cwd": str(cwd),
        "env": env,
        "stdin": subprocess.DEVNULL,
    }
    if os.name == "nt":
        kwargs["creationflags"] = getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0) | getattr(subprocess, "CREATE_NO_WINDOW", 0)
    else:
        kwargs["start_new_session"] = True
    job = _WindowsJob.create()
    stdout_handle = stdout_path.open("wb")
    stderr_handle = stderr_path.open("wb")
    try:
        try:
            proc = subprocess.Popen(proc_command, stdout=stdout_handle, stderr=stderr_handle, **kwargs)
        except OSError as exc:
            if job is not None:
                job.close()
            return None, None, f"Could not start PengVIn: {exc}"
        if job is not None:
            job.assign(proc)
        try:
            while True:
                if cancel.is_set():
                    terminate_tree(proc)
                    if job is not None:
                        job.close()
                        job = None
                    return None, "cancelled", None
                code = proc.poll()
                if code is not None:
                    if cancel.is_set():
                        terminate_tree(proc)
                        if job is not None:
                            job.close()
                            job = None
                        return None, "cancelled", None
                    cleanup_leftovers(proc.pid)
                    if job is not None:
                        job.close()
                        job = None
                    return code, None, None
                if time.monotonic() >= deadline:
                    terminate_tree(proc)
                    if job is not None:
                        job.close()
                        job = None
                    return None, "timed_out", None
                time.sleep(0.02)
        finally:
            if proc.poll() is None:
                terminate_tree(proc)
            if job is not None:
                job.close()
    finally:
        stdout_handle.close()
        stderr_handle.close()


def evaluate_zone(zone_out: Path, mangohud_dir: Path, route: dict,
                  code: int | None, termination: str | None,
                  timeout_limit: float) -> dict:
    if termination == "cancelled":
        return {"status": "stopped", "reason": "stopped by the caller", "stats": None,
                "frames_ms": None, "host_code": None, "exit_code": 3}
    if termination == "timed_out":
        return {"status": "failed", "reason": f"timed out after {timeout_limit:g} s", "stats": None,
                "frames_ms": None, "host_code": None, "exit_code": 1}
    camera, camera_error = read_camera(zone_out / "camera.json")
    host_code = code if code is not None and code >= 0 else None
    if code is None or code != 0:
        reason = None
        if camera is not None and camera.get("ok") is False and camera["reason"].strip():
            reason = camera["reason"].strip()
        if not reason:
            reason = f"PengVIn ended with exit code {code if code is not None else 'unknown'}"
        return {"status": "failed", "reason": reason, "stats": None,
                "frames_ms": None, "host_code": host_code, "exit_code": 1}
    if camera_error or camera is None:
        return {"status": "failed", "reason": camera_error or "camera.json is missing",
                "stats": None, "frames_ms": None, "host_code": host_code, "exit_code": 1}
    if not camera["ok"]:
        reason = camera["reason"].strip() or "the camera flight did not finish"
        return {"status": "failed", "reason": reason, "stats": None,
                "frames_ms": None, "host_code": host_code, "exit_code": 1}
    if float(camera["frames"]) <= 0.0:
        return {"status": "failed", "reason": "camera.json reported no camera frames",
                "stats": None, "frames_ms": None, "host_code": host_code, "exit_code": 1}
    if camera["duration_s"] <= 0.0:
        return {"status": "failed", "reason": "camera.json reported no flight duration",
                "stats": None, "frames_ms": None, "host_code": host_code, "exit_code": 1}
    log, frame_ms, capture_error = capture_from_mangohud(
        mangohud_dir, camera["duration_s"], zone_out / "camera.json"
    )
    if capture_error or log is None or not frame_ms:
        return {"status": "failed", "reason": capture_error or "MangoHud logged no frames of the measured time",
                "stats": None, "frames_ms": None, "host_code": host_code, "exit_code": 1}
    try:
        stats = stats_from_frames(frame_ms)
    except ValueError as exc:
        return {"status": "failed", "reason": f"MangoHud capture is not usable: {exc}",
                "stats": None, "frames_ms": None, "host_code": host_code, "exit_code": 1}
    try:
        shutil.copyfile(log, zone_out / "frames.csv")
    except OSError:
        pass
    covered = stats["seconds"] / route["seconds"] if route["seconds"] > 0 else 0.0
    if covered < MIN_COVERED:
        return {
            "status": "failed",
            "reason": f"the capture covers only {covered * 100.0:.0f} % of the route",
            "stats": stats,
            "frames_ms": list(frame_ms),
            "host_code": host_code,
            "exit_code": 1,
        }
    return {"status": "ok", "reason": None, "stats": stats, "frames_ms": list(frame_ms),
            "host_code": host_code, "exit_code": 0}


def launch_zone(route: dict, route_path: Path, zone_out: Path, build: Path, game_dir: Path,
                mods_root: Path, config_path: Path, data_path: Path, cache_path: Path,
                console: str, deadline: float, timeout_limit: float,
                cancel: threading.Event) -> dict:
    zone_out.mkdir(parents=True, exist_ok=True)
    mangohud_dir = zone_out / "mangohud"
    mangohud_dir.mkdir(parents=True, exist_ok=True)
    hud_conf = zone_out / "mangohud.conf"
    write_hud_config(hud_conf, mangohud_dir)
    logs_dir = zone_out / "pengvin-logs"
    logs_dir.mkdir(parents=True, exist_ok=True)
    args = [
        "run",
        "--profile", "default",
        "--config", str(config_path),
        "--game", str(game_dir),
        "--set", f"title.mods={mods_root}",
        "--set", f"title.console={console}",
        "--set", f"paths.saves={data_path}",
        "--set", f"paths.cache={cache_path}",
        "--set", f"paths.logs={logs_dir}",
        "--set", "display.hud=true",
        "--set", f"display.hud_config={hud_conf}",
    ]
    env = host_environment(route_path, zone_out, hud_conf, mangohud_dir)
    code, termination, spawn_error = run_host(
        host_command(build, args), env, zone_out, deadline, timeout_limit, cancel,
        zone_out / "game-stdout.txt", zone_out / "game-stderr.txt",
    )
    if spawn_error:
        return {"status": "failed", "reason": spawn_error, "stats": None, "frames_ms": None,
                "host_code": None, "exit_code": 2}
    return evaluate_zone(zone_out, mangohud_dir, route, code, termination, timeout_limit)


# ---------------------------------------------------------------- main

def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(prog="native_flight.py", add_help=True)
    parser.add_argument("--build", required=True)
    parser.add_argument("--game", required=True)
    parser.add_argument("--route", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--plugin", required=True)
    parser.add_argument("--console", required=True)
    parser.add_argument("--data", required=True)
    parser.add_argument("--cache", required=True)
    parser.add_argument("--timeout", type=float, default=None,
                        help="overall wall-clock timeout in seconds (optional)")
    return parser.parse_args(argv)


def resolve_game(raw: str) -> tuple[Path, Path]:
    path = absolute(raw)
    looks_like_folder = path.is_dir() or str(raw).endswith(("/", "\\"))
    if not path.exists() and path.suffix.lower() not in (".exe", ".dll", ".so", ".sh", ".bat", ".cmd"):
        looks_like_folder = True
    if looks_like_folder:
        exe = path / "game_scarlett_master.exe"
        return path, exe
    return path.parent, path


def check_out_folder(raw: str) -> Path:
    out = absolute(raw)
    if out.exists():
        if not out.is_dir():
            raise Refusal(f"The run folder is not a directory: {out}")
        try:
            occupied = next(out.iterdir(), None) is not None
        except OSError as exc:
            raise Refusal(f"The run folder can't be read: {out}: {exc}") from exc
        if occupied:
            raise Refusal(f"The run folder must be empty or missing: {out}")
    out.mkdir(parents=True, exist_ok=True)
    return out


def install_cancel_handlers(cancel: threading.Event) -> None:
    def handler(_signum, _frame):
        cancel.set()

    for name in ("SIGINT", "SIGTERM", "SIGHUP"):
        sig = getattr(signal, name, None)
        if sig is None:
            continue
        try:
            signal.signal(sig, handler)
        except (OSError, ValueError):
            pass


def listen_for_stop(cancel: threading.Event) -> None:
    # Closed stdin is not a stop. Only an explicit command line cancels.
    stream = sys.stdin
    if stream is None:
        return

    def watch():
        try:
            for line in stream:
                if line.strip().lower() in ("stop", "cancel", "abort"):
                    cancel.set()
                    break
        except (OSError, ValueError):
            pass

    threading.Thread(target=watch, name="native-flight-stdin", daemon=True).start()


def default_timeout(spec: dict) -> float:
    if spec["kind"] == "track":
        launches = len(spec["zones"])
        seconds = sum(zone["route"]["seconds"] for zone in spec["zones"])
    else:
        launches = 1
        seconds = spec["seconds"]
    return max(1800.0, 900.0 * launches + seconds * 3.0)


def safe_slug(text: str) -> str:
    cleaned = re.sub(r"[^A-Za-z0-9_.-]+", "-", text).strip("-._")
    return cleaned[:48] or "zone"


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    cancel = threading.Event()
    install_cancel_handlers(cancel)
    listen_for_stop(cancel)

    try:
        out = check_out_folder(args.out)
    except Refusal as exc:
        print(f"Native Freecam: {exc}", file=sys.stderr)
        return 2

    build = absolute(args.build)
    game_dir, game_exe = resolve_game(args.game)
    plugin = absolute(args.plugin)
    route_path = absolute(args.route)
    data_path = absolute(args.data)
    cache_path = absolute(args.cache)
    console = args.console
    result = new_result(build, game_exe, console)
    stage: Path | None = None
    try:
        if console not in CONSOLES:
            raise Refusal(f"--console is series-s or series-x, not {console}")
        timeout_limit = args.timeout
        if timeout_limit is None:
            raw_env = (
                os.environ.get("MERIDIAN_TIMEOUT_S")
                or os.environ.get("MERIDIAN_NATIVE_TIMEOUT_S")
                or ""
            ).strip()
            if raw_env:
                try:
                    timeout_limit = float(raw_env)
                except ValueError as exc:
                    raise Refusal(f"MERIDIAN_TIMEOUT_S is not a number: {raw_env!r}") from exc
        if timeout_limit is not None and (not math.isfinite(timeout_limit) or timeout_limit <= 0.0):
            raise Refusal("--timeout must be a positive number of seconds")

        spec = load_route_or_track(route_path)
        result["build"] = {"exe": str(build), "sha256": sha256_file(build)}
        result["game"] = {"exe": str(game_exe), "blake3": None}
        if spec["kind"] == "route":
            result["route"] = route_info(spec)
        else:
            result["route"] = empty_route()
            result["track"] = {"name": spec["name"], "sha256": spec["sha256"]}
            result["zones"] = [zone_result(zone) for zone in spec["zones"]]
        # Leave a fail-closed report behind even if this process is killed hard.
        write_result(out, result)

        if not build.is_file():
            raise Refusal(f"PengVIn build not found: {build}")
        if not plugin.is_file():
            raise Refusal(f"Native Freecam plugin not found: {plugin}")
        if not route_path.is_file():
            raise Refusal(f"Route or track file not found: {route_path}")
        try:
            data_path.mkdir(parents=True, exist_ok=True)
            cache_path.mkdir(parents=True, exist_ok=True)
        except OSError as exc:
            raise Refusal(f"Cannot prepare data or cache folder: {exc}") from exc

        stage = Path(tempfile.mkdtemp(prefix="meridian-native-flight-"))
        try:
            mods_root = prepare_mod_folder(stage, plugin)
            config_path = stage / "config.toml"
            config_path.write_text(
                "# Isolated per-run config written by Meridian native Freecam.\n",
                encoding="utf-8",
                newline="\n",
            )
        except OSError as exc:
            raise Refusal(f"Cannot stage the Freecam plugin: {exc}") from exc

        if timeout_limit is None:
            timeout_limit = default_timeout(spec)
        deadline = time.monotonic() + timeout_limit

        if cancel.is_set():
            result["status"] = "stopped"
            result["reason"] = "stopped by the caller"
            write_result(out, result)
            return 3

        if spec["kind"] == "route":
            outcome = launch_zone(
                spec, route_path, out, build, game_dir, mods_root, config_path,
                data_path, cache_path, console, deadline, timeout_limit, cancel,
            )
            result["status"] = outcome["status"]
            result["reason"] = outcome["reason"]
            result["capture"] = outcome["stats"] if outcome["stats"] is not None else empty_capture()
            result["camera"] = empty_camera()
            result["game_exit_code"] = outcome["host_code"]
            write_result(out, result)
            code = outcome["exit_code"]
            if outcome["status"] == "stopped":
                code = 3
            if outcome["status"] == "failed" and outcome["reason"]:
                print(f"Native Freecam: {outcome['reason']}", file=sys.stderr)
            return code

        pooled_ms: list[float] = []
        overall_exit = 0
        for index, zone in enumerate(spec["zones"]):
            entry = result["zones"][index]
            if cancel.is_set():
                result["status"] = "stopped"
                result["reason"] = "stopped by the caller"
                overall_exit = 3
                break
            zone_out = out / "zones" / f"zone-{index + 1:02d}-{safe_slug(zone['name'])}"
            zone_out.mkdir(parents=True, exist_ok=True)
            outcome = launch_zone(
                zone["route"], zone["route"]["file"], zone_out, build, game_dir,
                mods_root, config_path, data_path, cache_path, console,
                deadline, timeout_limit, cancel,
            )
            entry["status"] = outcome["status"]
            entry["reason"] = outcome["reason"]
            entry["capture"] = outcome["stats"] if outcome["stats"] is not None else empty_capture()
            entry["camera"] = empty_camera()
            result["game_exit_code"] = outcome["host_code"]
            if outcome["frames_ms"]:
                pooled_ms.extend(outcome["frames_ms"])
            if outcome["status"] == "ok":
                write_result(out, result)
                continue
            if outcome["status"] == "stopped":
                result["status"] = "stopped"
                result["reason"] = "stopped by the caller"
                overall_exit = 3
                write_result(out, result)
                break
            wrapped = f"zone {index + 1} ({zone['name']}): {outcome['reason']}"
            result["status"] = "failed"
            result["reason"] = wrapped
            overall_exit = outcome["exit_code"]
            print(f"Native Freecam: {wrapped}", file=sys.stderr)
            write_result(out, result)
            break
        else:
            result["status"] = "ok"
            result["reason"] = None
            overall_exit = 0
        if pooled_ms:
            try:
                result["capture"] = stats_from_frames(pooled_ms)
            except ValueError:
                result["capture"] = empty_capture()
        else:
            result["capture"] = empty_capture()
        result["camera"] = empty_camera()
        write_result(out, result)
        return overall_exit
    except Refusal as exc:
        result["status"] = "failed"
        result["reason"] = str(exc)
        try:
            write_result(out, result)
        except OSError:
            pass
        print(f"Native Freecam: {exc}", file=sys.stderr)
        return 2
    except Exception as exc:  # keep result.json truthful even for an unexpected bug
        result["status"] = "failed"
        result["reason"] = f"Native Freecam failed: {exc}"
        try:
            write_result(out, result)
        except OSError:
            pass
        print(f"Native Freecam: {result['reason']}", file=sys.stderr)
        return 1
    finally:
        if stage is not None:
            shutil.rmtree(stage, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())

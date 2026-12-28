"""Tests for src-tauri/src/native_flight.py using a mock PengVIn host.

No game, plugin binary, build, or real PengVIn is run here. The mock host stands
in for PengVIn's documented `run` command, native mod loader and MangoHud layer,
and checks the launcher's arguments, environment and output.
"""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

sys.dont_write_bytecode = True
REPO = Path(__file__).resolve().parent.parent
SCRIPT_PATH = REPO / "src-tauri" / "src" / "native_flight.py"
SCRIPT_TEXT = SCRIPT_PATH.read_text(encoding="utf-8")
# Windows CreateProcess caps a command line at 8191 characters, so the tests
# use the same `python -u -c` entry point with a tiny bootstrap that compiles
# the real file contents without defining __file__ (matching include_str!).
SCRIPT_BOOTSTRAP = (
    "import os; "
    "exec(compile(open(os.environ['NATIVE_FLIGHT_SCRIPT'], 'rb').read(), "
    "'<native_flight>', 'exec'))"
)

MOCK_HOST = r'''
import hashlib, json, os, subprocess, sys, time
from pathlib import Path

record_dir = Path(os.environ["TEST_RECORD"])
record_dir.mkdir(parents=True, exist_ok=True)
mode = os.environ.get("TEST_MODE", "success")
args = sys.argv[1:]

def value_after(flag):
    return args[args.index(flag) + 1] if flag in args else None

settings = {}
i = 0
while i < len(args):
    if args[i] == "--set" and i + 1 < len(args):
        key, _, value = args[i + 1].partition("=")
        settings[key] = value
        i += 2
    else:
        i += 1

out_dir = Path(os.environ["MERIDIAN_OUT"])
out_existed_before = out_dir.is_dir()
out_dir.mkdir(parents=True, exist_ok=True)
route_path = Path(os.environ["MERIDIAN_ROUTE"])
route_bytes = route_path.read_bytes()
route = json.loads(route_bytes.decode("utf-8-sig"))
route_seconds = float(route["samples"][-1]["t"])
route_name = route["name"]

mods_root = Path(settings.get("title.mods", ""))
mod_files = []
mod_state = ""
lib_is_symlink = None
if mods_root.is_dir():
    for path in sorted(mods_root.rglob("*")):
        if path.is_file() and path.name != "game-stdout.txt":
            rel = str(path.relative_to(mods_root)).replace("\\", "/")
            if not rel.startswith(".pengvin/"):
                mod_files.append(rel)
    state = mods_root / ".pengvin" / "state.toml"
    mod_state = state.read_text(encoding="utf-8") if state.is_file() else ""
    library = mods_root / "libmeridian_camera.so"
    lib_is_symlink = library.is_symlink() if library.exists() or library.is_symlink() else None

hud_conf = Path(settings.get("display.hud_config") or os.environ.get("MANGOHUD_CONFIGFILE") or "")
hud_options = {}
if hud_conf.is_file():
    for line in hud_conf.read_text(encoding="utf-8", errors="replace").splitlines():
        if "=" in line:
            key, _, value = line.partition("=")
            hud_options[key.strip()] = value.strip()
if "output_folder" not in hud_options:
    for item in os.environ.get("MANGOHUD_CONFIG", "").split(","):
        if item.startswith("output_folder="):
            hud_options["output_folder"] = item.split("=", 1)[1]

record = {
    "argv": args,
    "cwd": str(Path.cwd()),
    "settings": settings,
    "game": value_after("--game"),
    "config": value_after("--config"),
    "profile": value_after("--profile"),
    "config_exists": Path(value_after("--config") or "").is_file(),
    "route_env": os.environ.get("MERIDIAN_ROUTE"),
    "out_env": os.environ.get("MERIDIAN_OUT"),
    "route_is_absolute": route_path.is_absolute(),
    "out_is_absolute": out_dir.is_absolute(),
    "route_name": route_name,
    "route_bytes_sha256": hashlib.sha256(route_bytes).hexdigest(),
    "out_existed_before": out_existed_before,
    "mods_root": str(mods_root),
    "mod_files": mod_files,
    "mod_state": mod_state,
    "lib_is_symlink": lib_is_symlink,
    "mangohud_env": os.environ.get("MANGOHUD"),
    "mangohud_config_env": os.environ.get("MANGOHUD_CONFIG", ""),
    "hud_options": hud_options,
    "ld_preload": os.environ.get("LD_PRELOAD"),
}
record_path = record_dir / f"call-{time.time_ns()}-{os.getpid()}.json"
record_path.write_text(json.dumps(record), encoding="utf-8")

def write_camera(ok, reason, frames, duration):
    (out_dir / "camera.json").write_text(
        json.dumps({"ok": ok, "reason": reason, "frames": frames, "duration_s": duration}),
        encoding="utf-8",
    )

def write_mangohud(frame_ms, route_frames):
    folder = Path(hud_options.get("output_folder", str(out_dir / "mangohud")))
    folder.mkdir(parents=True, exist_ok=True)
    lines = [
        "os,cpu,gpu,ram,kernel,driver,cpuscheduler",
        "Linux,a,b,c,d,e,f",
        "fps,frametime,cpu_load,elapsed",
    ]
    at = 0.0
    # Five loading frames before the measured slice; these must not be counted.
    for _ in range(5):
        lines.append(f"{1000.0 / 100.0},100.0,1,{int(round(at * 1e9))}")
        at += 0.1
    for _ in range(route_frames):
        lines.append(f"{1000.0 / frame_ms},{frame_ms},1,{int(round(at * 1e9))}")
        at += frame_ms / 1000.0
    # A cut-off last line like MangoHud can leave after a hard stop.
    (folder / "game_1.csv").write_text("\n".join(lines) + "\n60.0,16.", encoding="utf-8")

def spawn_child():
    child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(120)"])
    marker = os.environ.get("TEST_CHILD_PID")
    if marker:
        Path(marker).write_text(str(child.pid), encoding="utf-8")
    return child

if mode in ("sleep", "stdin_stop"):
    spawn_child()
    time.sleep(120)
elif mode == "camera_fail":
    write_mangohud(20.0, int(round(route_seconds * 50)))
    write_camera(False, "the camera left the route", 12, 0.4)
elif mode == "no_mangohud":
    write_camera(True, "", int(round(route_seconds * 50)), route_seconds)
elif mode == "low_coverage":
    write_mangohud(20.0, 5)
    write_camera(True, "", 5, 0.1)
elif mode == "missing_camera":
    write_mangohud(20.0, int(round(route_seconds * 50)))
elif mode == "bad_camera":
    write_mangohud(20.0, int(round(route_seconds * 50)))
    (out_dir / "camera.json").write_text("{not json", encoding="utf-8")
elif mode == "host_error":
    write_camera(True, "", int(round(route_seconds * 50)), route_seconds)
    raise SystemExit(7)
elif mode == "exit_after_child":
    spawn_child()
    write_camera(True, "", int(round(route_seconds * 50)), route_seconds)
    write_mangohud(20.0, int(round(route_seconds * 50)))
else:
    frames = max(1, int(round(route_seconds * 50)))
    write_mangohud(20.0, frames)
    write_camera(True, "", frames, route_seconds)
'''

ROUTE = {
    "schema": 1,
    "name": "test-route",
    "origin": "made for native flight tests",
    "time_of_day": "12:00",
    "weather": "CLEAR",
    "fov_deg": None,
    "samples": [
        {"t": 0.0, "x": 0.0, "y": 0.0, "z": 3.0, "yaw": 0.0, "pitch": 0.0},
        {"t": 1.0, "x": 1.0, "y": 0.0, "z": 3.0, "yaw": 10.0, "pitch": 0.0},
    ],
}


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def process_alive(pid: int) -> bool:
    if os.name == "nt":
        try:
            result = subprocess.run(
                ["tasklist", "/FI", f"PID eq {pid}", "/NH"],
                capture_output=True, text=True, timeout=5, check=False,
            )
        except (OSError, subprocess.TimeoutExpired):
            return False
        return str(pid) in result.stdout
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    try:
        stat = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8", errors="replace")
        return ") Z " not in stat
    except OSError:
        return True


def wait_dead(pid: int, timeout: float = 3.0) -> bool:
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if not process_alive(pid):
            return True
        time.sleep(0.05)
    return not process_alive(pid)


class NativeFlightTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="native-flight-test-")
        self.root = Path(self.temp.name)
        self.mock_py = self.root / "mock_host.py"
        self.mock_py.write_text(MOCK_HOST, encoding="utf-8")
        self.build = self.make_host(self.root / "pengvin")
        self.plugin = self.root / "libmeridian_camera.so"
        self.plugin.write_bytes(b"\x7fELF fake plugin for the mock host")
        self.game_dir = self.root / "game"
        self.game_dir.mkdir()
        self.game_exe = self.game_dir / "game_scarlett_master.exe"
        self.game_exe.write_bytes(b"MZ game fixture")
        self.route = self.root / "route.json"
        self.route.write_text(json.dumps(ROUTE), encoding="utf-8")
        self.data = self.root / "data"
        self.data.mkdir()
        (self.data / "save.txt").write_text("save copy", encoding="utf-8")
        self.cache = self.root / "cache"
        self.cache.mkdir()
        self.records = self.root / "records"
        self.records.mkdir()
        self.fake_home = self.root / "home"
        self.user_mods = self.fake_home / ".local" / "share" / "PengVIn" / "mods"
        self.user_mods.mkdir(parents=True)
        self.user_plugin = self.user_mods / "keep-my-mod.so"
        self.user_plugin.write_bytes(b"existing user mod")
        self.user_state = self.user_mods / ".pengvin"
        self.user_state.mkdir()
        (self.user_state / "state.toml").write_text(
            '[enabled]\nkeep-my-mod = true\n', encoding="utf-8"
        )

    def tearDown(self):
        self.temp.cleanup()

    def make_host(self, path: Path) -> Path:
        if os.name == "nt":
            host = path.with_suffix(".cmd")
            host.write_text(
                f'@echo off\r\n"{sys.executable}" "{self.mock_py}" %*\r\n',
                encoding="utf-8",
            )
            return host
        host = path
        host.write_text(
            f'#!/bin/sh\nexec "{sys.executable}" "{self.mock_py}" "$@"\n',
            encoding="utf-8",
        )
        host.chmod(0o755)
        return host

    def env(self, mode: str = "success") -> dict:
        env = os.environ.copy()
        env.update({
            "TEST_RECORD": str(self.records),
            "TEST_MODE": mode,
            "NATIVE_FLIGHT_SCRIPT": str(SCRIPT_PATH),
            "HOME": str(self.fake_home),
            "USERPROFILE": str(self.fake_home),
            "XDG_DATA_HOME": str(self.fake_home / ".local" / "share"),
            "XDG_CONFIG_HOME": str(self.fake_home / ".config"),
        })
        return env

    def args(self, out: Path, route: Path | None = None,
             plugin: Path | None = None, game: Path | None = None,
             extra: list[str] | None = None) -> list[str]:
        result = [
            "--build", str(self.build),
            "--game", str(game or self.game_exe),
            "--route", str(route or self.route),
            "--out", str(out),
            "--plugin", str(plugin or self.plugin),
            "--console", "series-s",
            "--data", str(self.data),
            "--cache", str(self.cache),
        ]
        if extra:
            result.extend(extra)
        return result

    def invoke(self, args: list[str], mode: str = "success", **kwargs) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, "-u", "-c", SCRIPT_BOOTSTRAP, *args],
            env=self.env(mode), capture_output=True, text=True, timeout=20, check=False,
            **kwargs,
        )

    def calls(self) -> list[dict]:
        return [
            json.loads(path.read_text(encoding="utf-8"))
            for path in sorted(self.records.glob("call-*.json"), key=lambda p: p.name)
        ]

    def result(self, out: Path) -> dict:
        return json.loads((out / "result.json").read_text(encoding="utf-8"))

    def assert_empty_capture(self, capture: dict):
        for key in ("tool", "runtime", "frames", "seconds", "fps", "low_1pct_fps",
                    "p50_ms", "p95_ms", "p99_ms", "max_ms",
                    "gpu_busy_mean_ms", "gpu_busy_p95_ms"):
            self.assertIsNone(capture[key], key)

    def assert_successful_route(self, out: Path, proc: subprocess.CompletedProcess):
        self.assertEqual(proc.returncode, 0, proc.stderr)
        result = self.result(out)
        self.assertEqual(result["schema"], 1)
        self.assertEqual(result["status"], "ok")
        self.assertIsNone(result["reason"])
        self.assertEqual(result["console"], "series-s")
        self.assertEqual(result["build"]["exe"], str(self.build.resolve()))
        self.assertEqual(result["build"]["sha256"], sha256_file(self.build))
        self.assertEqual(result["game"]["exe"], str(self.game_exe.resolve()))
        self.assertIsNone(result["game"]["blake3"])
        self.assertEqual(result["route"], {
            "name": "test-route",
            "sha256": sha256_file(self.route),
            "seconds": 1.0,
            "time_of_day": "12:00",
            "weather": "CLEAR",
        })
        self.assertEqual(result["camera"], {
            "lag_frames": None, "max_position_error_m": None,
            "max_heading_error_deg": None, "samples": None,
        })
        capture = result["capture"]
        self.assertEqual(capture["tool"], "MangoHud")
        self.assertEqual(capture["runtime"], "Vulkan")
        self.assertEqual(capture["frames"], 50)
        self.assertAlmostEqual(capture["seconds"], 1.0, places=9)
        self.assertAlmostEqual(capture["fps"], 50.0, places=9)
        self.assertAlmostEqual(capture["low_1pct_fps"], 50.0, places=9)
        self.assertEqual(capture["p50_ms"], 20.0)
        self.assertEqual(capture["p95_ms"], 20.0)
        self.assertEqual(capture["p99_ms"], 20.0)
        self.assertEqual(capture["max_ms"], 20.0)
        self.assertIsNone(capture["gpu_busy_mean_ms"])
        self.assertIsNone(capture["gpu_busy_p95_ms"])
        self.assertEqual(result["game_exit_code"], 0)
        self.assertNotIn("track", result)
        self.assertNotIn("zones", result)
        # The real MangoHud log is copied as frames.csv, not invented PresentMon rows.
        self.assertTrue((out / "frames.csv").is_file())
        self.assertIn("frametime", (out / "frames.csv").read_text(encoding="utf-8"))

    def test_successful_route_uses_documented_native_mod_loader(self):
        out = self.root / "run"
        proc = self.invoke(self.args(out))
        self.assert_successful_route(out, proc)
        calls = self.calls()
        self.assertEqual(len(calls), 1)
        call = calls[0]
        self.assertEqual(call["argv"][0], "run")
        self.assertEqual(call["profile"], "default")
        self.assertTrue(call["config_exists"])
        self.assertEqual(call["game"], str(self.game_dir.resolve()))
        settings = call["settings"]
        self.assertEqual(settings["title.console"], "series-s")
        self.assertEqual(Path(settings["paths.saves"]), self.data.resolve())
        self.assertEqual(Path(settings["paths.cache"]), self.cache.resolve())
        self.assertEqual(settings["display.hud"], "true")
        self.assertIsNone(call["ld_preload"])
        # The plugin was staged by copying it as a regular loose .so, in an
        # isolated temp mods folder, enabled through .pengvin/state.toml.
        mods_root = Path(call["mods_root"])
        self.assertNotEqual(mods_root.resolve(), self.user_mods.resolve())
        self.assertFalse(str(mods_root.resolve()).startswith(str(self.user_mods.resolve())))
        self.assertEqual(call["mod_files"], ["libmeridian_camera.so"])
        self.assertFalse(call["lib_is_symlink"])
        self.assertIn("libmeridian_camera = true", call["mod_state"])
        self.assertEqual(Path(settings["title.mods"]), mods_root)
        # Plugin contract and MangoHud configuration.
        self.assertEqual(call["route_env"], str(self.route.resolve()))
        self.assertTrue(call["route_is_absolute"])
        self.assertEqual(call["out_env"], str(out.resolve()))
        self.assertTrue(call["out_is_absolute"])
        self.assertEqual(call["mangohud_env"], "1")
        hud_conf = Path(settings["display.hud_config"])
        self.assertTrue(hud_conf.is_file())
        self.assertTrue(call["hud_options"]["output_folder"].endswith("mangohud"))
        self.assertIn("autostart_log=1", call["mangohud_config_env"])
        self.assertIn("fps_limit=0", call["mangohud_config_env"])
        # The user's own mods folder is untouched.
        self.assertEqual(self.user_plugin.read_bytes(), b"existing user mod")
        self.assertEqual(
            (self.user_state / "state.toml").read_text(encoding="utf-8"),
            "[enabled]\nkeep-my-mod = true\n",
        )
        # Staging is cleaned up after the run.
        self.assertFalse(mods_root.exists())

    def test_camera_failure_is_failed_and_has_no_metrics(self):
        out = self.root / "run"
        proc = self.invoke(self.args(out), mode="camera_fail")
        self.assertEqual(proc.returncode, 1)
        result = self.result(out)
        self.assertEqual(result["status"], "failed")
        self.assertEqual(result["reason"], "the camera left the route")
        self.assert_empty_capture(result["capture"])
        self.assertEqual(result["game_exit_code"], 0)
        self.assertIn("camera left the route", proc.stderr)

    def test_missing_mangohud_data_never_becomes_ok(self):
        out = self.root / "run"
        proc = self.invoke(self.args(out), mode="no_mangohud")
        self.assertEqual(proc.returncode, 1)
        result = self.result(out)
        self.assertEqual(result["status"], "failed")
        self.assertIn("MangoHud wrote no log", result["reason"])
        self.assert_empty_capture(result["capture"])

    def test_short_mangohud_capture_fails_coverage_with_real_stats(self):
        out = self.root / "run"
        proc = self.invoke(self.args(out), mode="low_coverage")
        self.assertEqual(proc.returncode, 1)
        result = self.result(out)
        self.assertEqual(result["status"], "failed")
        self.assertIn("covers only 10 % of the route", result["reason"])
        capture = result["capture"]
        self.assertEqual(capture["frames"], 5)
        self.assertAlmostEqual(capture["seconds"], 0.1, places=9)
        self.assertAlmostEqual(capture["fps"], 50.0, places=9)

    def test_missing_or_malformed_camera_json_fails(self):
        for mode, needle in (("missing_camera", "camera.json was not written"),
                             ("bad_camera", "camera.json is not valid")):
            with self.subTest(mode=mode):
                out = self.root / f"run-{mode}"
                proc = self.invoke(self.args(out), mode=mode)
                self.assertEqual(proc.returncode, 1)
                result = self.result(out)
                self.assertEqual(result["status"], "failed")
                self.assertIn(needle, result["reason"])
                self.assert_empty_capture(result["capture"])

    def test_host_error_keeps_result_failed_even_with_ok_camera(self):
        out = self.root / "run"
        proc = self.invoke(self.args(out), mode="host_error")
        self.assertEqual(proc.returncode, 1)
        result = self.result(out)
        self.assertEqual(result["status"], "failed")
        self.assertIn("exit code 7", result["reason"])
        self.assertEqual(result["game_exit_code"], 7)
        self.assert_empty_capture(result["capture"])

    def test_track_launches_each_individual_route_and_pools_frames(self):
        track_dir = self.root / "track"
        track_dir.mkdir()
        route_a = dict(ROUTE, name="zone-a")
        route_b = dict(ROUTE, name="zone-b")
        (track_dir / "a.json").write_text(json.dumps(route_a), encoding="utf-8")
        (track_dir / "b.json").write_text(json.dumps(route_b), encoding="utf-8")
        track_bytes = json.dumps({
            "schema": 1,
            "name": "two-zones",
            "origin": "made for native flight tests",
            "zones": [
                {"route": "a.json", "name": "first"},
                {"route": "b.json"},
            ],
        }).encode("utf-8")
        track = track_dir / "track.json"
        track.write_bytes(track_bytes)
        out = self.root / "run-track"
        proc = self.invoke(self.args(out, route=track))
        self.assertEqual(proc.returncode, 0, proc.stderr)
        result = self.result(out)
        self.assertEqual(result["status"], "ok")
        self.assertIsNone(result["reason"])
        self.assertEqual(result["route"], {
            "name": None, "sha256": None, "seconds": None,
            "time_of_day": None, "weather": None,
        })
        # Same combined hash rule as runner/src/track.rs.
        combined = hashlib.sha256()
        combined.update(b"meridian-track-v1\n")
        combined.update(hashlib.sha256(track_bytes).hexdigest().encode("ascii"))
        combined.update(b"\n")
        for name in ("a.json", "b.json"):
            combined.update(hashlib.sha256((track_dir / name).read_bytes()).hexdigest().encode("ascii"))
            combined.update(b"\n")
        self.assertEqual(result["track"], {"name": "two-zones", "sha256": combined.hexdigest()})
        self.assertEqual(len(result["zones"]), 2)
        self.assertEqual([zone["name"] for zone in result["zones"]], ["first", "zone-b"])
        for zone in result["zones"]:
            self.assertEqual(zone["status"], "ok")
            self.assertIsNone(zone["reason"])
            self.assertEqual(zone["capture"]["frames"], 50)
            self.assertEqual(zone["capture"]["fps"], 50.0)
            self.assertEqual(zone["camera"]["lag_frames"], None)
        # Top level pools the frames of both zones: 100 frames, 2 s, 50 FPS.
        self.assertEqual(result["capture"]["frames"], 100)
        self.assertAlmostEqual(result["capture"]["seconds"], 2.0, places=9)
        self.assertAlmostEqual(result["capture"]["fps"], 50.0, places=9)
        calls = self.calls()
        self.assertEqual(len(calls), 2)
        self.assertEqual(
            {Path(call["route_env"]) for call in calls},
            {(track_dir / "a.json").resolve(), (track_dir / "b.json").resolve()},
        )
        self.assertEqual(len({call["out_env"] for call in calls}), 2)
        self.assertTrue(all(call["route_name"] != "two-zones" for call in calls))
        self.assertTrue(all(Path(call["out_env"]).is_dir() for call in calls))
        self.assertTrue(all(Path(call["out_env"]).resolve().is_relative_to(out.resolve()) for call in calls))

    def test_timeout_kills_host_and_child_and_writes_failed_result(self):
        out = self.root / "run-timeout"
        child_pid_file = self.root / "child-pid"
        env = self.env("sleep")
        env["TEST_CHILD_PID"] = str(child_pid_file)
        started = time.monotonic()
        proc = subprocess.run(
            [sys.executable, "-u", "-c", SCRIPT_BOOTSTRAP, *self.args(out, extra=["--timeout", "0.8"])],
            env=env, capture_output=True, text=True, timeout=15, check=False,
        )
        elapsed = time.monotonic() - started
        self.assertEqual(proc.returncode, 1, proc.stderr)
        self.assertLess(elapsed, 8.0)
        result = self.result(out)
        self.assertEqual(result["status"], "failed")
        self.assertIn("timed out after 0.8 s", result["reason"])
        self.assertIsNone(result["game_exit_code"])
        self.assert_empty_capture(result["capture"])
        self.assertTrue(child_pid_file.is_file())
        self.assertTrue(wait_dead(int(child_pid_file.read_text(encoding="utf-8"))))

    def test_normal_exit_also_cleans_stray_child(self):
        out = self.root / "run-stray"
        child_pid_file = self.root / "child-pid"
        env = self.env("exit_after_child")
        env["TEST_CHILD_PID"] = str(child_pid_file)
        proc = subprocess.run(
            [sys.executable, "-u", "-c", SCRIPT_BOOTSTRAP, *self.args(out)],
            env=env, capture_output=True, text=True, timeout=15, check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(self.result(out)["status"], "ok")
        self.assertTrue(child_pid_file.is_file())
        self.assertTrue(wait_dead(int(child_pid_file.read_text(encoding="utf-8"))))

    def test_stdin_stop_cancels_and_cleans_child(self):
        out = self.root / "run-stop"
        child_pid_file = self.root / "child-pid"
        env = self.env("stdin_stop")
        env["TEST_CHILD_PID"] = str(child_pid_file)
        proc = subprocess.Popen(
            [sys.executable, "-u", "-c", SCRIPT_BOOTSTRAP, *self.args(out)],
            env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True,
        )
        try:
            until = time.monotonic() + 8.0
            while time.monotonic() < until and not child_pid_file.is_file():
                time.sleep(0.05)
            self.assertTrue(child_pid_file.is_file(), "mock host did not start")
            proc.stdin.write("stop\n")
            proc.stdin.flush()
            stdout, stderr = proc.communicate(timeout=8)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
        self.assertEqual(proc.returncode, 3, stderr)
        result = self.result(out)
        self.assertEqual(result["status"], "stopped")
        self.assertEqual(result["reason"], "stopped by the caller")
        self.assertIsNone(result["game_exit_code"])
        self.assertTrue(wait_dead(int(child_pid_file.read_text(encoding="utf-8"))))

    @unittest.skipIf(os.name == "nt", "POSIX SIGTERM test")
    def test_sigterm_cancels_with_stopped_result(self):
        out = self.root / "run-sigterm"
        child_pid_file = self.root / "child-pid"
        env = self.env("sleep")
        env["TEST_CHILD_PID"] = str(child_pid_file)
        proc = subprocess.Popen(
            [sys.executable, "-u", "-c", SCRIPT_BOOTSTRAP, *self.args(out)],
            env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True,
        )
        try:
            until = time.monotonic() + 8.0
            while time.monotonic() < until and not child_pid_file.is_file():
                time.sleep(0.05)
            self.assertTrue(child_pid_file.is_file(), "mock host did not start")
            proc.terminate()
            _stdout, stderr = proc.communicate(timeout=5)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
        self.assertEqual(proc.returncode, 3, stderr)
        result = self.result(out)
        self.assertEqual(result["status"], "stopped")
        self.assertEqual(result["reason"], "stopped by the caller")
        self.assertTrue(wait_dead(int(child_pid_file.read_text(encoding="utf-8"))))

    def test_closed_stdin_is_not_a_stop(self):
        out = self.root / "run-closed-stdin"
        proc = self.invoke(self.args(out), stdin=subprocess.DEVNULL)
        self.assert_successful_route(out, proc)

    def test_nonempty_out_is_refused_without_touching_it(self):
        out = self.root / "run-occupied"
        out.mkdir()
        sentinel = out / "keep.txt"
        sentinel.write_text("keep", encoding="utf-8")
        proc = self.invoke(self.args(out))
        self.assertEqual(proc.returncode, 2)
        self.assertEqual(sentinel.read_text(encoding="utf-8"), "keep")
        self.assertFalse((out / "result.json").exists())
        self.assertEqual(self.calls(), [])

    def test_missing_plugin_is_refused_before_launch(self):
        out = self.root / "run-no-plugin"
        proc = self.invoke(self.args(out, plugin=self.root / "missing.so"))
        self.assertEqual(proc.returncode, 2)
        result = self.result(out)
        self.assertEqual(result["status"], "failed")
        self.assertIn("plugin not found", result["reason"])
        self.assertEqual(self.calls(), [])

    def test_unsupported_track_scene_is_refused_before_launch(self):
        track_dir = self.root / "track-riot"
        track_dir.mkdir()
        (track_dir / "a.json").write_text(json.dumps(ROUTE), encoding="utf-8")
        track = track_dir / "track.json"
        track.write_text(json.dumps({
            "schema": 1, "name": "riot-track", "origin": "test",
            "zones": [{"route": "a.json", "scene": {"riot": True}}],
        }), encoding="utf-8")
        out = self.root / "run-riot"
        proc = self.invoke(self.args(out, route=track))
        self.assertEqual(proc.returncode, 2)
        result = self.result(out)
        self.assertEqual(result["status"], "failed")
        self.assertIn("unsupported scene control(s): riot", result["reason"])
        self.assertEqual(self.calls(), [])


class NativeFlightUnits(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("native_flight", SCRIPT_PATH)
        cls.mod = importlib.util.module_from_spec(spec)
        assert spec.loader is not None
        spec.loader.exec_module(cls.mod)

    def test_statistics_follow_runner_contract(self):
        # 200 frames, 1..200 ms, in an awkward order.
        frames = [float((i * 77) % 200 + 1) for i in range(200)]
        capture = self.mod.stats_from_frames(frames)
        self.assertEqual(capture["frames"], 200)
        self.assertAlmostEqual(capture["seconds"], 20.1, places=9)
        self.assertAlmostEqual(capture["fps"], 200.0 * 1000.0 / 20100.0, places=9)
        # Slowest 1% = 2 frames: 199 ms and 200 ms.
        self.assertAlmostEqual(capture["low_1pct_fps"], 1000.0 / 199.5, places=9)
        self.assertEqual((capture["p50_ms"], capture["p95_ms"], capture["p99_ms"]),
                         (100.0, 190.0, 198.0))
        self.assertEqual(capture["max_ms"], 200.0)
        # Fewer than 200 frames still takes the single slowest frame.
        small = self.mod.stats_from_frames([10.0, 30.0, 20.0])
        self.assertAlmostEqual(small["low_1pct_fps"], 1000.0 / 30.0, places=9)

    def test_mangohud_parser_and_window_skip_loading_frames(self):
        temp = tempfile.TemporaryDirectory(prefix="native-flight-unit-")
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        log = root / "game.csv"
        lines = ["os,cpu", "Linux,x", "fps,frametime,cpu_load,elapsed"]
        at = 0.0
        for _ in range(5):
            lines.append(f"10,100.0,1,{int(at * 1e9)}")
            at += 0.1
        for _ in range(50):
            lines.append(f"50,20.0,1,{int(at * 1e9)}")
            at += 0.02
        log.write_text("\n".join(lines) + "\n60,16.", encoding="utf-8")
        rows, error = self.mod.read_mangohud(log)
        self.assertIsNone(error)
        self.assertEqual(len(rows), 55)
        camera = root / "camera.json"
        camera.write_text("{}", encoding="utf-8")
        picked = self.mod.select_window(rows, 1.0, camera.stat().st_mtime, log.stat().st_mtime)
        self.assertEqual(len(picked), 50)
        self.assertTrue(all(ms == 20.0 for ms in picked))

    def test_route_validation_matches_runner_rules(self):
        temp = tempfile.TemporaryDirectory(prefix="native-flight-validate-")
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        good = root / "good.json"
        good.write_text(json.dumps(ROUTE), encoding="utf-8")
        self.assertEqual(self.mod.parse_route(good)["name"], "test-route")
        bad_cases = [
            (dict(ROUTE, schema=2), "schema 2"),
            (dict(ROUTE, name=" "), "name or origin"),
            (dict(ROUTE, time_of_day="24:00"), "HH:MM"),
            (dict(ROUTE, weather=""), "weather"),
            (dict(ROUTE, samples=[ROUTE["samples"][0], dict(ROUTE["samples"][1], t=0.0)]), "time does not grow"),
            (dict(ROUTE, samples=[dict(ROUTE["samples"][0], t=0.5), ROUTE["samples"][1]]), "first sample"),
        ]
        for index, (payload, needle) in enumerate(bad_cases):
            with self.subTest(index=index):
                path = root / f"bad-{index}.json"
                path.write_text(json.dumps(payload), encoding="utf-8")
                with self.assertRaises(self.mod.Refusal) as raised:
                    self.mod.parse_route(path)
                self.assertIn(needle, str(raised.exception))


if __name__ == "__main__":
    unittest.main()

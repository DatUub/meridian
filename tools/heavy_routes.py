"""Writes the routes and the track of Meridian's heavy benchmark. Standard library only.

  python tools/heavy_routes.py     write the three files into runner/routes/

  runner/routes/sky-run.json         a plane-style flight over the city: 150 s at a constant ground speed
  runner/routes/blast-plaza.json     one turn in 60 s around a plaza, the camera on its centre
  runner/routes/meridian-heavy.json  the track: sky-run, blast-plaza with its explosions, river-motorway

Nothing here reads a clock or the machine: the same script gives the same bytes. Every file is built
twice and compared, checked against the rules of runner/src/route.rs and runner/src/track.rs as far
as this script knows them, and only then written. A broken rule stops the script with a message and
writes nothing.

The route format, in short: seconds, metres, degrees. Yaw 0 looks along +Y (north) and a left turn
is positive, so a camera that looks along (dx, dy) has yaw = atan2(-dx, dy). Negative pitch looks
down. The runner goes in a straight line from one sample to the next, so the samples are close:
8 per second, like the city routes.
"""
import hashlib
import json
import math
import pathlib
import random
import sys

REPO = pathlib.Path(__file__).resolve().parent.parent
ROUTES = REPO / "runner" / "routes"

ORIGIN = "Made by BZRK for Meridian (GPL-3.0-only)."
STEP_S = 0.125

# The limits of runner/src/route.rs.
MAX_SAMPLES = 60_000
MAX_PITCH_DEG = 89.0

# sky-run
SKY_SECONDS = 150.0
SKY_WAYPOINTS = (
    (-412.0, -2869.0),
    (335.0, -442.0),
    (1930.0, 330.0),
    (1809.0, 1878.0),
    (-1350.0, 1155.0),
    (-1737.0, -768.0),
    (-2025.0, -2367.0),
)
SKY_FILLET_M = 600.0
SKY_PITCH_DEG = -14.0
# 260 m and a sine of 30 m would reach 230 m, under the floor, so the middle is 280 m: 250 to 310 m.
SKY_ALT_MID_M = 280.0
SKY_ALT_SWING_M = 30.0
SKY_ALT_PERIOD_S = 50.0
SKY_ALT_MIN_M = 240.0
SKY_ALT_MAX_M = 320.0
SKY_MAX_CLIMB_MPS = 6.0
SKY_MAX_YAW_RATE_DPS = 9.0
SKY_KEEP_OUT = (-4600.0, -2850.0)
SKY_KEEP_OUT_M = 1500.0
# The speed is the length over 150 s. It was asked to be near 85 m/s; this is how far it may be off.
SKY_SPEED_MIN_MPS = 75.0
SKY_SPEED_MAX_MPS = 95.0
# A sample is rounded to 1 cm, which moves the speed between two samples by up to 0.12 m/s.
SKY_SPEED_SPREAD_MPS = 0.25

# blast-plaza
PLAZA_SECONDS = 60.0
PLAZA_CENTRE = (-1301.6, 420.2)
PLAZA_GROUND_Z = 1.45
PLAZA_RADIUS_M = 30.0
PLAZA_CAMERA_Z = 13.5
PLAZA_LOOK_Z = 3.5
PLAZA_MAX_YAW_RATE_DPS = 6.5

# The explosions of the blast-plaza zone.
BLAST_SEED = 20261227
BLAST_COUNT = 76
BLAST_FIRST_S = 4.0
BLAST_EVERY_S = 0.7
BLAST_NEAR_M = 12.0
BLAST_FAR_M = 45.0
BLAST_UP_M = 1.0
BLAST_KIND = 0

# river-motorway's zone in meridian-city.json. Checked against that file at each run.
RIVER_PLACE = {"x": -2739.0, "y": 882.0, "z": 3.65}
RIVER_SETTLE_S = 6.0


class Broken(Exception):
    """A rule of this script or of the runner's file formats does not hold."""


def need(ok, text):
    if not ok:
        raise Broken(text)


def wrap_deg(a):
    """Into [-180, 180), as the runner does."""
    return (a + 180.0) % 360.0 - 180.0


def r2(v):
    """Two decimals, and never -0.0."""
    return round(v, 2) + 0.0


def yaw_r2(v):
    """Two decimals inside [-180, 180): 179.996 must not become 180.0."""
    r = r2(wrap_deg(v))
    return -180.0 if r >= 180.0 else r


def yaw_along(dx, dy):
    return math.degrees(math.atan2(-dx, dy))


# ---- the path of sky-run: straight legs, each corner rounded with an arc ----


def fillets(points, radius):
    """The radius of the arc at each inner corner: `radius`, or less where a leg is too short for
    the arcs at its two ends. Returns (radii, tangent lengths, signed turns in radians)."""
    n = len(points)
    dirs, lens = [], []
    for a, b in zip(points, points[1:]):
        dx, dy = b[0] - a[0], b[1] - a[1]
        length = math.hypot(dx, dy)
        need(length > 0.0, "sky-run: two waypoints are the same point")
        dirs.append((dx / length, dy / length))
        lens.append(length)
    turns = []
    for i in range(1, n - 1):
        u, v = dirs[i - 1], dirs[i]
        turns.append(math.atan2(u[0] * v[1] - u[1] * v[0], u[0] * v[0] + u[1] * v[1]))
    need(all(abs(t) < math.radians(170.0) for t in turns), "sky-run: a corner turns back on itself")
    radii = [radius] * len(turns)

    def tangent(i):
        return radii[i] * math.tan(abs(turns[i]) / 2.0)

    # A leg holds the tangent of the corner at each end. Where it can't, both get shorter by the
    # same factor. A shorter tangent never makes another leg worse, so this ends.
    for _ in range(4 * n):
        changed = False
        for leg in range(n - 1):
            ends = [c for c in (leg - 1, leg) if 0 <= c < len(turns)]
            used = sum(tangent(c) for c in ends)
            if used > lens[leg] + 1e-9:
                factor = lens[leg] / used
                for c in ends:
                    radii[c] *= factor
                changed = True
        if not changed:
            break
    else:
        raise Broken("sky-run: the corners do not fit their legs")
    return radii, [tangent(i) for i in range(len(turns))], turns, dirs, lens


def sky_pieces():
    """The path as pieces in order: ("line", length, start, direction) and
    ("arc", length, centre, radius, start angle, signed turn)."""
    radii, tangents, turns, dirs, lens = fillets(SKY_WAYPOINTS, SKY_FILLET_M)
    pieces = []
    for leg, (d, length) in enumerate(zip(dirs, lens)):
        before = tangents[leg - 1] if leg > 0 else 0.0
        after = tangents[leg] if leg < len(turns) else 0.0
        a = SKY_WAYPOINTS[leg]
        start = (a[0] + d[0] * before, a[1] + d[1] * before)
        straight = length - before - after
        if straight > 1e-9:
            pieces.append(("line", straight, start, d))
        if leg < len(turns):
            turn, radius = turns[leg], radii[leg]
            if abs(turn) < 1e-12:
                continue
            side = 1.0 if turn > 0.0 else -1.0
            corner = SKY_WAYPOINTS[leg + 1]
            begin = (corner[0] - d[0] * after, corner[1] - d[1] * after)
            # The centre is to the left of the way for a left turn.
            centre = (begin[0] - d[1] * radius * side, begin[1] + d[0] * radius * side)
            angle = math.atan2(begin[1] - centre[1], begin[0] - centre[0])
            pieces.append(("arc", radius * abs(turn), centre, radius, angle, turn))
    return pieces, radii


def sky_at(pieces, s):
    """Place and direction of travel at `s` metres along the path."""
    for i, p in enumerate(pieces):
        if s <= p[1] or i == len(pieces) - 1:
            if p[0] == "line":
                _, _, start, d = p
                return (start[0] + d[0] * s, start[1] + d[1] * s), d
            _, length, centre, radius, angle, turn = p
            side = 1.0 if turn > 0.0 else -1.0
            a = angle + turn * (s / length)
            place = (centre[0] + radius * math.cos(a), centre[1] + radius * math.sin(a))
            return place, (-math.sin(a) * side, math.cos(a) * side)
        s -= p[1]
    raise Broken("sky-run: no path")


def sky_run():
    pieces, radii = sky_pieces()
    length = sum(p[1] for p in pieces)
    speed = length / SKY_SECONDS
    count = round(SKY_SECONDS / STEP_S)
    samples = []
    for i in range(count + 1):
        t = i * STEP_S
        (x, y), (dx, dy) = sky_at(pieces, length * i / count)
        z = SKY_ALT_MID_M + SKY_ALT_SWING_M * math.sin(2.0 * math.pi * t / SKY_ALT_PERIOD_S)
        samples.append(
            {"t": t, "x": r2(x), "y": r2(y), "z": r2(z), "yaw": yaw_r2(yaw_along(dx, dy)), "pitch": SKY_PITCH_DEG}
        )
    route = {
        "schema": 1,
        "name": "sky-run",
        "origin": ORIGIN,
        "time_of_day": "12:00",
        "weather": "CLEAR",
        "fov_deg": 60.0,
        "clock_changes": [{"t": 75.0, "time_of_day": "22:00"}],
        "samples": samples,
    }
    facts = {"length_m": length, "speed_mps": speed, "radii_m": radii}
    return route, facts


# ---- blast-plaza ----


def blast_plaza():
    cx, cy = PLAZA_CENTRE
    count = round(PLAZA_SECONDS / STEP_S)
    pitch = math.degrees(math.atan2(PLAZA_LOOK_Z - PLAZA_CAMERA_Z, PLAZA_RADIUS_M))
    samples = []
    for i in range(count + 1):
        # Due south of the centre at the start, then east, north and west: counter-clockwise from
        # above. The last sample is the first one's place, so its angle is taken as the same number.
        a = math.radians(-90.0 + 360.0 * (i % count) / count)
        x = cx + PLAZA_RADIUS_M * math.cos(a)
        y = cy + PLAZA_RADIUS_M * math.sin(a)
        samples.append(
            {
                "t": i * STEP_S,
                "x": r2(x),
                "y": r2(y),
                "z": r2(PLAZA_CAMERA_Z),
                "yaw": yaw_r2(yaw_along(cx - x, cy - y)),
                "pitch": r2(pitch),
            }
        )
    route = {
        "schema": 1,
        "name": "blast-plaza",
        "origin": ORIGIN,
        "time_of_day": "12:00",
        "weather": "CLEAR",
        "fov_deg": 55.0,
        "clock_changes": [{"t": 30.0, "time_of_day": "22:00"}],
        "samples": samples,
    }
    return route, {"pitch_deg": pitch}


# ---- the track ----


def explosions():
    """76 explosions around the player's place. The bearing is clockwise from north."""
    rng = random.Random(BLAST_SEED)
    out, redrawn = [], 0
    for i in range(BLAST_COUNT):
        while True:
            bearing = math.radians(rng.uniform(0.0, 360.0))
            distance = rng.uniform(BLAST_NEAR_M, BLAST_FAR_M)
            east = round(distance * math.sin(bearing), 1) + 0.0
            north = round(distance * math.cos(bearing), 1) + 0.0
            # Rounding to 10 cm can move a point at the inner edge inside it: draw that one again.
            if math.hypot(east, north) >= BLAST_NEAR_M:
                break
            redrawn += 1
        out.append(
            {
                "t": round(BLAST_FIRST_S + BLAST_EVERY_S * i, 1),
                "east_m": east,
                "north_m": north,
                "up_m": BLAST_UP_M,
                "kind": BLAST_KIND,
            }
        )
    return out, redrawn


def heavy_track():
    blasts, redrawn = explosions()
    track = {
        "schema": 1,
        "name": "meridian-heavy",
        "origin": ORIGIN,
        "zones": [
            {
                "name": "sky-run",
                "route": "sky-run.json",
                "place": {"x": -412.1, "y": -2868.8, "z": 9.6},
                "settle_s": 6.0,
                "scene": {"invincible": True, "no_wanted": True},
            },
            {
                "name": "blast-plaza",
                "route": "blast-plaza.json",
                "place": {"x": PLAZA_CENTRE[0], "y": PLAZA_CENTRE[1], "z": PLAZA_GROUND_Z},
                "settle_s": 6.0,
                "scene": {"invincible": True, "no_wanted": True, "traffic": 1.0, "explosions": blasts},
            },
            {
                "name": "river-motorway",
                "route": "river-motorway.json",
                "place": dict(RIVER_PLACE),
                "settle_s": RIVER_SETTLE_S,
            },
        ],
    }
    return track, {"redrawn": redrawn}


# ---- the text of the files, as the shipped ones are laid out ----


def route_text(route):
    """Two spaces, the head one key per line, then one sample per line."""
    lines = ["{"]
    for key in ("schema", "name", "origin", "time_of_day", "weather", "fov_deg"):
        lines.append(f"  {json.dumps(key)}: {json.dumps(route[key])},")
    lines.append('  "clock_changes": [')
    changes = [f"    {json.dumps(c)}" for c in route["clock_changes"]]
    lines.append(",\n".join(changes))
    lines.append("  ],")
    lines.append('  "samples": [')
    lines.append(",\n".join(f"    {json.dumps(s)}" for s in route["samples"]))
    lines.append("  ]")
    lines.append("}")
    return "\n".join(lines) + "\n"


def track_text(track):
    return json.dumps(track, indent=2) + "\n"


# ---- the checks, on what the text says ----

ROUTE_KEYS = ["schema", "name", "origin", "time_of_day", "weather", "fov_deg", "clock_changes", "samples"]
SAMPLE_KEYS = ["t", "x", "y", "z", "yaw", "pitch"]
TRACK_KEYS = ["schema", "name", "origin", "zones"]
ZONE_KEYS = {"name", "route", "place", "settle_s", "scene"}
SCENE_KEYS = {"invincible", "no_wanted", "traffic", "explosions"}
BLAST_KEYS = ["t", "east_m", "north_m", "up_m", "kind"]


def is_time(text):
    h, _, m = text.partition(":")
    return len(h) == 2 and len(m) == 2 and h.isdigit() and m.isdigit() and int(h) < 24 and int(m) < 60


def check_text(name, text):
    need(text.isascii(), f"{name}: not plain ASCII")
    need("\r" not in text, f"{name}: has a carriage return")
    need(text.endswith("\n") and not text.endswith("\n\n"), f"{name}: does not end with one newline")


def check_route(stem, text, seconds):
    """The rules of the route file. Returns what was measured on the samples as written."""
    name = f"{stem}.json"
    check_text(name, text)
    f = json.loads(text)
    need(list(f) == ROUTE_KEYS, f"{name}: the keys are {list(f)}")
    need(f["schema"] == 1, f"{name}: schema is not 1")
    need(f["name"] == stem, f"{name}: name is {f['name']!r}")
    need(f["origin"] == ORIGIN, f"{name}: origin is {f['origin']!r}")
    need(is_time(f["time_of_day"]), f"{name}: time_of_day is not HH:MM")
    need(f["weather"] == "CLEAR", f"{name}: weather is not CLEAR")
    need(isinstance(f["fov_deg"], float) and 1.0 <= f["fov_deg"] <= 170.0, f"{name}: fov_deg")
    samples = f["samples"]
    need(2 <= len(samples) <= MAX_SAMPLES, f"{name}: {len(samples)} samples")
    need(len(samples) == round(seconds / STEP_S) + 1, f"{name}: {len(samples)} samples for {seconds} s")
    need(samples[0]["t"] == 0.0, f"{name}: the first t is not 0.0")
    need(samples[-1]["t"] == seconds, f"{name}: the last t is {samples[-1]['t']}, not {seconds}")
    for i, s in enumerate(samples):
        need(list(s) == SAMPLE_KEYS, f"{name}: sample {i} has the keys {list(s)}")
        need(all(isinstance(v, float) and math.isfinite(v) for v in s.values()), f"{name}: sample {i} has a value that is no number")
        need(s["t"] == i * STEP_S, f"{name}: sample {i} is not at {i * STEP_S} s")
        need(i == 0 or s["t"] > samples[i - 1]["t"], f"{name}: the time does not grow at sample {i}")
        need(-180.0 <= s["yaw"] < 180.0, f"{name}: sample {i} yaw {s['yaw']} is outside [-180, 180)")
        need(-MAX_PITCH_DEG <= s["pitch"] <= MAX_PITCH_DEG, f"{name}: sample {i} pitch {s['pitch']}")
        for key in ("x", "y", "z", "yaw", "pitch"):
            need(round(s[key], 2) == s[key], f"{name}: sample {i} {key} has more than 2 decimals")
    last = 0.0
    for i, c in enumerate(f["clock_changes"]):
        need(list(c) == ["t", "time_of_day"], f"{name}: clock_changes[{i}] has the keys {list(c)}")
        need(last < c["t"] < seconds, f"{name}: clock_changes[{i}] t={c['t']} is not inside (0, {seconds}) in order")
        need(is_time(c["time_of_day"]), f"{name}: clock_changes[{i}] time_of_day is not HH:MM")
        last = c["t"]
    speeds, climbs, yaw_rates = [], [], []
    for a, b in zip(samples, samples[1:]):
        dt = b["t"] - a["t"]
        speeds.append(math.hypot(b["x"] - a["x"], b["y"] - a["y"]) / dt)
        climbs.append(abs(b["z"] - a["z"]) / dt)
        yaw_rates.append(abs(wrap_deg(b["yaw"] - a["yaw"])) / dt)
    return {
        "samples": samples,
        "count": len(samples),
        "speed_min": min(speeds),
        "speed_max": max(speeds),
        "climb_max": max(climbs),
        "yaw_rate_max": max(yaw_rates),
        "z_min": min(s["z"] for s in samples),
        "z_max": max(s["z"] for s in samples),
        "length": sum(v * STEP_S for v in speeds),
    }


def point_to_segment(p, a, b):
    ax, ay, bx, by = a[0], a[1], b[0], b[1]
    dx, dy = bx - ax, by - ay
    span = dx * dx + dy * dy
    f = 0.0 if span == 0.0 else max(0.0, min(1.0, ((p[0] - ax) * dx + (p[1] - ay) * dy) / span))
    return math.hypot(p[0] - (ax + dx * f), p[1] - (ay + dy * f))


def check_sky(text, facts):
    m = check_route("sky-run", text, SKY_SECONDS)
    s = m["samples"]
    need(SKY_SPEED_MIN_MPS <= facts["speed_mps"] <= SKY_SPEED_MAX_MPS, f"sky-run: the speed is {facts['speed_mps']:.2f} m/s")
    need(
        abs(m["speed_min"] - facts["speed_mps"]) <= SKY_SPEED_SPREAD_MPS
        and abs(m["speed_max"] - facts["speed_mps"]) <= SKY_SPEED_SPREAD_MPS,
        f"sky-run: the speed between samples is {m['speed_min']:.2f} to {m['speed_max']:.2f} m/s, not {facts['speed_mps']:.2f}",
    )
    need(SKY_ALT_MIN_M <= m["z_min"] and m["z_max"] <= SKY_ALT_MAX_M, f"sky-run: the height is {m['z_min']} to {m['z_max']} m")
    need(m["climb_max"] < SKY_MAX_CLIMB_MPS, f"sky-run: it climbs or sinks at {m['climb_max']:.2f} m/s")
    need(m["yaw_rate_max"] < SKY_MAX_YAW_RATE_DPS, f"sky-run: it turns at {m['yaw_rate_max']:.2f} degrees per second")
    need(all(p["pitch"] == SKY_PITCH_DEG for p in s), "sky-run: the pitch is not steady")
    first, last = SKY_WAYPOINTS[0], SKY_WAYPOINTS[-1]
    need(math.hypot(s[0]["x"] - first[0], s[0]["y"] - first[1]) < 0.02, "sky-run: does not start at the first waypoint")
    need(math.hypot(s[-1]["x"] - last[0], s[-1]["y"] - last[1]) < 0.02, "sky-run: does not end at the last waypoint")
    m["keep_out"] = min(
        point_to_segment(SKY_KEEP_OUT, (a["x"], a["y"]), (b["x"], b["y"])) for a, b in zip(s, s[1:])
    )
    need(m["keep_out"] >= SKY_KEEP_OUT_M, f"sky-run: comes within {m['keep_out']:.1f} m of {SKY_KEEP_OUT}")
    # Yaw is the direction of travel: the way from each sample to the next lies within the turn of
    # one step of both yaws.
    for i, (a, b) in enumerate(zip(s, s[1:])):
        chord = yaw_along(b["x"] - a["x"], b["y"] - a["y"])
        off = max(abs(wrap_deg(chord - a["yaw"])), abs(wrap_deg(chord - b["yaw"])))
        need(off < SKY_MAX_YAW_RATE_DPS * STEP_S + 0.1, f"sky-run: sample {i} looks {off:.2f} degrees off its way")
    return m


def check_plaza(text, facts):
    m = check_route("blast-plaza", text, PLAZA_SECONDS)
    s = m["samples"]
    cx, cy = PLAZA_CENTRE
    need(all(s[0][k] == s[-1][k] for k in ("x", "y", "z")), "blast-plaza: does not end where it starts")
    need(s[0]["x"] == r2(cx) and s[0]["y"] == r2(cy - PLAZA_RADIUS_M), "blast-plaza: does not start due south of the centre")
    need(s[1]["x"] > s[0]["x"], "blast-plaza: does not go counter-clockwise")
    need(m["yaw_rate_max"] < PLAZA_MAX_YAW_RATE_DPS, f"blast-plaza: it turns at {m['yaw_rate_max']:.2f} degrees per second")
    need(all(wrap_deg(b["yaw"] - a["yaw"]) > 0.0 for a, b in zip(s, s[1:])), "blast-plaza: the turn is not to the left all the way")
    for i, p in enumerate(s):
        need(abs(math.hypot(p["x"] - cx, p["y"] - cy) - PLAZA_RADIUS_M) < 0.01, f"blast-plaza: sample {i} is not 30 m out")
        need(p["z"] == PLAZA_CAMERA_Z, f"blast-plaza: sample {i} is not at {PLAZA_CAMERA_Z} m")
        need(p["pitch"] == r2(facts["pitch_deg"]), f"blast-plaza: sample {i} has another pitch")
        need(abs(wrap_deg(p["yaw"] - yaw_along(cx - p["x"], cy - p["y"]))) < 0.03, f"blast-plaza: sample {i} does not look at the centre")
    return m


def check_track(text, plaza_samples):
    name = "meridian-heavy.json"
    check_text(name, text)
    f = json.loads(text)
    need(list(f) == TRACK_KEYS, f"{name}: the keys are {list(f)}")
    need(f["schema"] == 1 and f["name"] == "meridian-heavy" and f["origin"] == ORIGIN, f"{name}: the head is wrong")
    zones = f["zones"]
    need([z["name"] for z in zones] == ["sky-run", "blast-plaza", "river-motorway"], f"{name}: the zones are not the three in order")
    for z in zones:
        need(set(z) <= ZONE_KEYS, f"{name}: zone {z['name']} has the keys {list(z)}")
        need(z["route"] == f"{z['name']}.json", f"{name}: zone {z['name']} names the route {z['route']!r}")
        need(list(z["place"]) == ["x", "y", "z"], f"{name}: zone {z['name']} place")
        need(z["settle_s"] == 6.0, f"{name}: zone {z['name']} settle_s")
        need(set(z.get("scene", {})) <= SCENE_KEYS, f"{name}: zone {z['name']} has a scene key that is not known")
    need(zones[0]["place"] == {"x": -412.1, "y": -2868.8, "z": 9.6}, f"{name}: sky-run's place")
    need(zones[0]["scene"] == {"invincible": True, "no_wanted": True}, f"{name}: sky-run's scene")
    need(zones[1]["place"] == {"x": -1301.6, "y": 420.2, "z": 1.45}, f"{name}: blast-plaza's place")
    scene = zones[1]["scene"]
    need(list(scene) == ["invincible", "no_wanted", "traffic", "explosions"], f"{name}: blast-plaza's scene has the keys {list(scene)}")
    need(scene["invincible"] is True and scene["no_wanted"] is True and scene["traffic"] == 1.0, f"{name}: blast-plaza's scene")
    need("scene" not in zones[2], f"{name}: river-motorway has a scene")

    # river-motorway is flown as meridian-city flies it.
    city = json.loads((ROUTES / "meridian-city.json").read_text(encoding="utf-8"))
    theirs = [z for z in city["zones"] if z["route"] == "river-motorway.json"]
    need(len(theirs) == 1, "meridian-city.json: no single river-motorway zone")
    need(
        zones[2]["place"] == theirs[0]["place"] and zones[2]["settle_s"] == theirs[0]["settle_s"],
        f"{name}: river-motorway's place or settle_s is not the one of meridian-city.json: {theirs[0]['place']}, {theirs[0]['settle_s']}",
    )

    blasts = scene["explosions"]
    need(len(blasts) == BLAST_COUNT, f"{name}: {len(blasts)} explosions, not {BLAST_COUNT}")
    nearest, farthest, to_camera = math.inf, 0.0, math.inf
    for i, b in enumerate(blasts):
        need(list(b) == BLAST_KEYS, f"{name}: explosions[{i}] has the keys {list(b)}")
        need(type(b["kind"]) is int and b["kind"] == BLAST_KIND, f"{name}: explosions[{i}] kind")
        need(all(isinstance(b[k], float) for k in ("t", "east_m", "north_m", "up_m")), f"{name}: explosions[{i}] has a value that is no number")
        need(b["t"] == round(BLAST_FIRST_S + BLAST_EVERY_S * i, 1), f"{name}: explosions[{i}] t={b['t']}")
        need(0.0 <= b["t"] <= PLAZA_SECONDS, f"{name}: explosions[{i}] t={b['t']} is outside the route")
        need(i == 0 or b["t"] >= blasts[i - 1]["t"], f"{name}: explosions[{i}] is before the one in front of it")
        need(b["up_m"] == BLAST_UP_M, f"{name}: explosions[{i}] up_m")
        need(round(b["east_m"], 1) == b["east_m"] and round(b["north_m"], 1) == b["north_m"], f"{name}: explosions[{i}] has more than 1 decimal")
        away = math.hypot(b["east_m"], b["north_m"])
        need(away >= BLAST_NEAR_M, f"{name}: explosions[{i}] is {away:.2f} m from the player")
        need(away <= BLAST_FAR_M + 0.1, f"{name}: explosions[{i}] is {away:.2f} m out")
        nearest, farthest = min(nearest, away), max(farthest, away)
        # Where the camera is then: for the report only, no rule was given for it.
        cam = plaza_samples[round(b["t"] / STEP_S)] if (b["t"] / STEP_S).is_integer() else None
        if cam is None:
            lo = plaza_samples[int(b["t"] / STEP_S)]
            hi = plaza_samples[int(b["t"] / STEP_S) + 1]
            part = (b["t"] - lo["t"]) / STEP_S
            cam = {k: lo[k] + (hi[k] - lo[k]) * part for k in ("x", "y", "z")}
        place = zones[1]["place"]
        gap = math.dist(
            (cam["x"], cam["y"], cam["z"]),
            (place["x"] + b["east_m"], place["y"] + b["north_m"], place["z"] + b["up_m"]),
        )
        to_camera = min(to_camera, gap)
    need(blasts[0]["t"] == 4.0 and blasts[-1]["t"] == 56.5, f"{name}: the explosions run from {blasts[0]['t']} to {blasts[-1]['t']} s")
    return {"blasts": blasts, "nearest": nearest, "farthest": farthest, "to_camera": to_camera, "routes": [z["route"] for z in zones]}


def build():
    sky, sky_facts = sky_run()
    plaza, plaza_facts = blast_plaza()
    track, track_facts = heavy_track()
    texts = {
        "sky-run.json": route_text(sky),
        "blast-plaza.json": route_text(plaza),
        "meridian-heavy.json": track_text(track),
    }
    return texts, sky_facts, plaza_facts, track_facts


def main():
    texts, sky_facts, plaza_facts, track_facts = build()
    again = build()[0]
    need(texts == again, "the second build gave other files than the first")

    sky = check_sky(texts["sky-run.json"], sky_facts)
    plaza = check_plaza(texts["blast-plaza.json"], plaza_facts)
    track = check_track(texts["meridian-heavy.json"], plaza["samples"])

    # The routes first: the track is only written when every route it names is beside it.
    for name in ("sky-run.json", "blast-plaza.json"):
        (ROUTES / name).write_bytes(texts[name].encode("ascii"))
    for route in track["routes"]:
        need((ROUTES / route).is_file(), f"meridian-heavy.json: the route {route} is not in {ROUTES}")
    (ROUTES / "meridian-heavy.json").write_bytes(texts["meridian-heavy.json"].encode("ascii"))

    for name, text in texts.items():
        data = (ROUTES / name).read_bytes()
        need(data == text.encode("ascii"), f"{name}: the file on disk is not what was written")
        print(f"{hashlib.sha256(data).hexdigest()}  {len(data):>6} bytes  runner/routes/{name}")

    radii = ", ".join(f"{r:.1f}" for r in sky_facts["radii_m"])
    print(f"sky-run: {sky['count']} samples, {SKY_SECONDS} s, {sky_facts['length_m']:.2f} m at {sky_facts['speed_mps']:.4f} m/s")
    print(f"  between samples: {sky['speed_min']:.3f} to {sky['speed_max']:.3f} m/s, {sky['length']:.2f} m in all")
    print(f"  fillet radius at corners 2 to 6: {radii} m")
    print(f"  height {sky['z_min']} to {sky['z_max']} m, climb or sink at most {sky['climb_max']:.3f} m/s")
    print(f"  turn at most {sky['yaw_rate_max']:.3f} degrees per second, pitch {SKY_PITCH_DEG}")
    print(f"  nearest to {SKY_KEEP_OUT}: {sky['keep_out']:.1f} m")
    print(f"blast-plaza: {plaza['count']} samples, {PLAZA_SECONDS} s, pitch {r2(plaza_facts['pitch_deg'])}")
    print(f"  turn at most {plaza['yaw_rate_max']:.3f} degrees per second, {plaza['speed_min']:.3f} to {plaza['speed_max']:.3f} m/s")
    blasts = track["blasts"]
    print(f"meridian-heavy: 3 zones, {len(blasts)} explosions from {blasts[0]['t']} to {blasts[-1]['t']} s, {track_facts['redrawn']} drawn again")
    print(f"  {track['nearest']:.2f} to {track['farthest']:.2f} m from the player, nearest to the camera {track['to_camera']:.2f} m")
    for b in blasts[:3] + blasts[-1:]:
        print(f"  {json.dumps(b)}")


if __name__ == "__main__":
    try:
        main()
    except Broken as e:
        sys.exit(f"heavy_routes: {e}")

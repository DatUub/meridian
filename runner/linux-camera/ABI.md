# PengVIn ABI and loader report

## Reference checked

- Primary verification: PengVIn upstream bare repository, `HEAD`
  `868b0c824a88fde6517187d9b02a0397a2e3ffbc` ("PengVIn 0.3.3 hotfix"), checked from
  `crates/pengvin-mod/include/pengvin_mod.h`, `crates/pengvin-mod/src/lib.rs`,
  `crates/pengvin-runtime/src/mods/{mod.rs,packages.rs,natives.rs}`,
  `crates/pengvin-runtime/src/native_catalog.rs`, `mods/example-mod/`, and
  `apps/pengvin/src/title.rs`.
- The header named in the task was also checked: `d1ll3x3/Topper-Trainer`
  `port/include/pengvin_mod.h`, commit `2d1d15bce89c1ff87d1f2207c2278c35cc4979fe`, plus its
  `port/entry.cpp`, `Cargo.toml` and `mod.toml`. It describes the same ABI v1 prefix.
- Upstream header at `868b0c8` declares `PENGVIN_MOD_ABI_VERSION = 1`,
  `PENGVIN_MOD_ABI_MINOR = 9`, entry symbol `pengvin_mod_entry`, and
  `sizeof(pengvin_host_api_t) == 1752`. The fields used by this plugin are the unchanged
  v1.0 prefix. The table grows only by appending fields, so the prefix offsets below are
  stable across v1.x.

## ABI used by `libmeridian_camera.so`

- Library type: Linux x86-64 C ABI (`cdylib`), exported symbol `pengvin_mod_entry`.
- Entry signature:

  ```c
  bool pengvin_mod_entry(const pengvin_host_api_t *host,
                         pengvin_mod_callbacks_t *callbacks);
  ```

- Entry checks, in order:
  1. `host != NULL`, `callbacks != NULL`.
  2. `host->abi_version == 1`.
  3. `host->size >= 248`, the size of the prefix through `natives`. In the full v1.9 table,
     248 is `offsetof(pengvin_host_api_t, memory)`, the first field this plugin does not need.
     The header explicitly allows this reduced requirement for older hosts.
  4. `callbacks->size >= 64` (`sizeof(pengvin_mod_callbacks_t)`).
- Every callback is wrapped with `catch_unwind`; no Rust panic may unwind across C ABI.
- The plugin fills only `tick` and `shutdown`, leaves `overlay`, `on_key`, `on_mouse` and
  `on_gamepad` null, and sets `callbacks->user = 0` (state is process-global).

### Host table prefix (`HostApi`, 248 bytes, alignment 8)

| Offset | Size | Field | Used |
|---:|---:|---|---|
| 0 | 4 | `abi_version: u32` | checked |
| 4 | 4 | `size: u32` | checked |
| 8 | 8 | `title_base: usize` | ignored |
| 16 | 4 | `title_image_size: u32` | ignored |
| 20 | 4 | `title_timestamp: u32` | ignored |
| 24 | 16 | `mod_id: Utf8` | ignored |
| 40 | 16 | `data_dir: Utf8` | ignored |
| 56 | 8 | `ctx: usize` | passed to `log` |
| 64 | 8 | `log` | used for diagnostics |
| 72 | 8 | `toast` | ignored |
| 80 | 16 | `actions` | opaque placeholder |
| 96 | 112 | `config` | opaque placeholder |
| 208 | 40 | `natives` | used |

`natives` (`pengvin_natives_api_t`, 40 bytes) is laid out as five pointers:

| Offset in `natives` | Field | Used |
|---:|---|---|
| 0 | `resolve(Utf8) -> u64` | ignored (hashes are compiled in) |
| 8 | `exists(u64) -> bool` | used in preflight |
| 16 | `invoke(hash, args, arg_count, results, result_cap) -> bool` | used in `tick` |
| 24 | `on_script_thread() -> bool` | used before invoking |
| 32 | `script_thread() -> usize` | ignored |

`HostApi` in the full upstream header has `memory` at offset 248, `hooks` at 304, `input` at
368 and ends at 1752. None of those bytes are read by this plugin. There are no references to
`memory`, `memory_ext`, `hooks`, `detours`, `regions`, `code`, `input` or `overlay` services.

### Callback table (`ModCallbacks`, 64 bytes, alignment 8)

| Offset | Field |
|---:|---|
| 0 | `size: u32` |
| 8 | `user: usize` |
| 16 | `tick(user, frame: u32, dt: f64, player_ready: bool)` |
| 24 | `overlay` (null) |
| 32 | `on_key` (null) |
| 40 | `on_mouse` (null) |
| 48 | `on_gamepad` (null) |
| 56 | `shutdown(user)` |

`tick` receives `dt` in seconds from upstream `ModRuntime::run_tick` (`Instant` elapsed since the
previous tick; `0.0` on the first tick). `natives.invoke` is only legal inside `tick`, which
upstream calls inside `natives::during_tick` on the title script thread. `shutdown` runs on the
title teardown path, not the script thread, so this plugin never invokes natives from it; it
only writes an unfinished `camera.json` report.

## `mod.toml` and loader requirements

The package manifest in this folder is valid for upstream `Manifest` (`deny_unknown_fields`):

```toml
name = "Meridian Camera"
version = "0.1.0"
author = "Meridian"
description = "Native Linux PengVIn Freecam camera plugin for Meridian."
abi = "1.0"
library = "libmeridian_camera.so"
enabled = false
```

Requirements from upstream `crates/pengvin-runtime/src/mods/packages.rs` and `mod.rs`:

- Mods folder is `title.mods` (Launcher Mods page, `~/.config/PengVIn/config.toml`, or
  `--set title.mods=/path/to/mods`).
- Discovery looks one level deep: a package folder containing `mod.toml` and a plain `.so`
  filename, or a loose `.so`. Symlinked package folders and symlinked libraries are refused.
  `library` must be a plain filename ending in `.so`; no path separators.
- `abi = "1.0"` is accepted by any v1 host with minor >= 0 (upstream checks major equality and
  minor <= host minor). Omitting `abi` also works, but keeping it documents the requirement.
- Newly discovered mods start disabled (`enabled = false` unless overridden). Enable
  `meridian-camera` in the Launcher Mods page, or persist the override in
  `<title.mods>/.pengvin/state.toml`:

  ```toml
  [enabled]
  meridian-camera = true
  ```

- On Linux the host opens the library with `dlopen(RTLD_NOW | RTLD_LOCAL)` before the title
  starts, looks up `pengvin_mod_entry`, and expects it to return `true`. Libraries are never
  `dlclose`d or hot-unloaded; enabling or disabling takes effect on the next launch.
- The host pins `HostApi` and its sub-tables until after `shutdown` returns.
- Mod discovery/loading is skipped entirely when PengVIn runs its built-in `rush_hour`,
  `downtown` or `flight` benchmark route (`route_run()` in `apps/pengvin/src/title.rs`). Launch
  the title normally with this mod enabled and the two environment variables set.
- Environment variables (`MERIDIAN_ROUTE`, `MERIDIAN_OUT`) are inherited from the PengVIn
  process that the launcher starts; they must be set before PengVIn launches the title.
  `MERIDIAN_ROUTE` and `MERIDIAN_OUT` must both be absolute paths.
- The title must reach gameplay so `tick(..., player_ready = true)` is delivered. Playback
  waits indefinitely before that point; if the title shuts down first, the plugin writes a
  failure report with `reason: "shutdown before playback started"`.
- The native registry is prepared by upstream `natives::prepare` before mod `entry`, so
  `natives.exists` works during `pengvin_mod_entry`. `natives.invoke` requires the script
  thread (`on_script_thread() == true`).

## Native IDs and signatures

The game native hashes for `SET_CAM_PARAMS`, `SET_CAM_ACTIVE`, `RENDER_SCRIPT_CAMS`,
`DESTROY_CAM`, `SET_FOCUS_POS_AND_VEL`, `CLEAR_FOCUS` and `GET_FINAL_RENDERED_CAM_FOV` come
from `runner/src/title.rs` (title build 1.0.2.1, PE timestamp 1794606036). All seven also
appear in upstream `crates/pengvin-runtime/src/native_catalog.rs` at `868b0c8`.

`CAMERA::CREATE_CAMERA` (`0x15B993B9A8320786`, handler RVA `0x03CCFE80`) is additionally
verified against:

- upstream `crates/pengvin-runtime/src/native_catalog.rs` line 352;
- upstream `mods/vise-bridge/sdk/include/vise_natives.hpp` and `vise_game.hpp`;
- upstream `mods/villain-wear/src/native_trace_logic.rs` signature `u32,b->i32`;
- upstream `mods/wasted-extender/src/lib.rs`, which uses the same hash with camera hash
  `0x019286A9` (`"DEFAULT_SCRIPTED_CAMERA"`).

Cell formats follow upstream `vise_game.hpp` and the existing runner's `dll/calls.rs`:

- `CREATE_CAMERA`: 2 cells, `[cam_hash, active]`; result cell 0 is the i32 handle.
- `SET_CAM_PARAMS`: 12 cells (`i32 cam, v3 pos, v3 rot radians, f32 fov, i32, i32, i32, i32,
  bool cut, bool`), built by the same packing as `put_cells` in the runner.
- `SET_CAM_ACTIVE`: `[cam, active]`.
- `RENDER_SCRIPT_CAMS`: 6 cells `[render, ease, ease_time, force_relative, blend_out, options]`.
- `DESTROY_CAM`: `[cam, p1]`.
- `SET_FOCUS_POS_AND_VEL`: packed `pos` (2 cells) and zero `vel` (2 cells).
- `CLEAR_FOCUS`: 0 cells.
- `GET_FINAL_RENDERED_CAM_FOV`: 0 cells; result cell 0 low 32 bits are f32 bits.

## Known title-side constraint

Upstream PengVIn's own camera flight notes that `camScriptDirector::CreateCamera` checks a
global create-allowed byte (`0xAB7F998`, the same address `runner/src/title.rs` calls
`SCRIPTS_RUN`) and that the open world runs with it at `0`. Upstream's flight bypasses the check
by calling the routine after its prologue; `wasted-extender` flips the byte through
`host.memory`. Neither route is allowed for this plugin ("documented mod native calls only, no
injection or memory manipulation"). The plugin therefore calls the documented
`CAMERA::CREATE_CAMERA` native and treats a non-positive handle as a clean failure, atomically
writing `camera.json` with `ok:false` and a reason naming `CAMERA::CREATE_CAMERA`. If the title
returns a valid positive handle, playback proceeds normally.

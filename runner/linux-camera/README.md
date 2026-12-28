# Meridian Camera (native Linux PengVIn Freecam plugin)

`libmeridian_camera.so` is Meridian's native Linux camera plugin for PengVIn. It is a PengVIn
Native Linux Mod ABI v1 mod that plays one Meridian route JSON using documented game native
calls, then writes `camera.json` atomically.

It does not inject code, install hooks or detours, patch title code, or read or write title
memory. The only host services it uses are `log`, `natives.exists`, `natives.invoke` and
`natives.on_script_thread`. The plugin never calls the host's memory, hooks, detours, regions
or code APIs.

## Input and output

Environment variables, read during `pengvin_mod_entry`:

| Variable | Required | Meaning |
|---|---|---|
| `MERIDIAN_ROUTE` | yes | Absolute path to one individual route JSON file (the same schema as `runner/CONTRACT.md`, `schema: 1`). A track file is not accepted. |
| `MERIDIAN_OUT` | yes | Absolute path to the output folder. It is created if missing. |

The route parser, pose interpolation, limits, flight phases and timing are reused verbatim from
`../src/route.rs`, `../src/flight.rs` and `../src/title.rs` (via `#[path]` in `src/lib.rs`).
Playback waits for the host's `tick(..., player_ready = true)`, then runs the runner's phases
(`Settle`, `Load`, `Tries`, `Rest`, `Route`, `Done`) on the host tick's `dt`.

`$MERIDIAN_OUT/camera.json` is replaced atomically via a unique temporary file in the same
folder and a rename. It has exactly these four fields:

```json
{"ok":true,"reason":"","frames":3600,"duration_s":60.0}
```

| Field | Meaning |
|---|---|
| `ok` | `true` only when playback reached `Phase::Done`, gave the camera back and wrote the success report. |
| `reason` | Empty string on success. On failure, the concrete reason (bad environment, route parse error, missing native, title refusal, failed native call, shutdown before completion, or panic). |
| `frames` | Successful camera puts made while in `Phase::Route` only. `0` if playback failed before the route phase. |
| `duration_s` | On success, the route's length in seconds. On failure, the last route second reached (finite and non-negative; `0.0` before the route starts). |

The same atomic failure report is written when route/environment validation fails (if
`MERIDIAN_OUT` itself is valid), when the host lacks a required native, when playback fails,
and when the host shuts down before a report exists. A shutdown after a completed report does
not overwrite it. On failure the plugin issues `RENDER_SCRIPT_CAMS(false)`, `DESTROY_CAM` and
`CLEAR_FOCUS` immediately. On success it writes `camera.json`, holds the last pose for one more
tick so that pose is shown, then issues the same three calls on the next tick (or holds the
pose until the process exits if the host stops the game as soon as the report appears).

## Camera and native calls

All calls use `host->natives.invoke` from the script-thread `tick` callback:

| Native | Hash | Args | Result |
|---|---|---|---|
| `CAMERA::CREATE_CAMERA` | `0x15B993B9A8320786` | `camHash=0x019286A9` (`"DEFAULT_SCRIPTED_CAMERA"`), `active=0` | i32 handle in cell 0 |
| `CAMERA::SET_CAM_PARAMS` | `0x47C2B2F55B844000` | 12 cells from `put_cells` (same cells as `runner/src/dll/calls.rs`) | none |
| `CAMERA::SET_CAM_ACTIVE` | `0x9EC7FF3778D6A435` | handle, `1` | none |
| `CAMERA::RENDER_SCRIPT_CAMS` | `0x1B6BD1B0CCD7EE98` | `1, 0, 0, 1, 0, 0` | none |
| `STREAMING::SET_FOCUS_POS_AND_VEL` | `0x99BABF1DDA091077` | position (2 cells), zero velocity (2 cells) | none |
| `CAMERA::GET_FINAL_RENDERED_CAM_FOV` | `0xE1AF7095FB508868` | none | f32 bits in cell 0; only when `fov_deg` is `null` |
| `CAMERA::RENDER_SCRIPT_CAMS` (off) | `0x1B6BD1B0CCD7EE98` | `0, 0, 0, 1, 0, 0` | none |
| `CAMERA::DESTROY_CAM` | `0x2802AEBAB1981F49` | handle, `1` | none |
| `STREAMING::CLEAR_FOCUS` | `0x1B6C104179335083` | none | none |

`CAMERA::CREATE_CAMERA` is the only native ID not already in `runner/src/title.rs`; its hash and
camera-type hash are verified against PengVIn upstream `868b0c8` (see `ABI.md`). All other
hashes come from `runner/src/title.rs`, which the Windows runner uses, and are also present in
PengVIn's upstream catalog.

Route `fov_deg` is used when present; otherwise the plugin queries
`CAMERA::GET_FINAL_RENDERED_CAM_FOV`. The plugin is camera-only: it does not change clock,
weather, scene controls or player state, and ignores `time_of_day`, `weather` and
`clock_changes` from the route. The route still has to pass `Route::parse`.

## Build and test

On Linux x86-64 with a Rust toolchain (edition 2024, Cargo):

```sh
cd runner/linux-camera
cargo test --locked
cargo build --release --locked
```

Outputs:

- `target/release/libmeridian_camera.so` (cdylib, the PengVIn mod library).
- `target/debug/libmeridian_camera.so` for a debug build.

The crate is standalone (`[workspace]` in `Cargo.toml`), so `cargo build` here does not build the
Windows runner. No Windows SDK or C++ compiler is needed. `cargo test` runs the mock-host tests
in `src/tests.rs`, the ABI layout tests, and the reused runner route/flight/title tests; it
loads no PengVIn, no game and no `.so`.

## Install for PengVIn

1. Build `libmeridian_camera.so`.
2. Create a package folder in PengVIn's mods folder:

   ```sh
   mkdir -p /path/to/mods/meridian-camera
   cp mod.toml /path/to/mods/meridian-camera/
   cp target/release/libmeridian_camera.so /path/to/mods/meridian-camera/
   ```

   A loose `libmeridian_camera.so` directly in the mods folder also works; the package folder
   gives the mod its name, version and `abi = "1.0"` declaration.
3. Point PengVIn at the mods folder: **PengVIn Launcher -> Mods**, or
   `~/.config/PengVIn/config.toml`:

   ```toml
   [title]
   mods = "/path/to/mods"
   ```

   or pass `--set title.mods=/path/to/mods` for one run.
4. Enable **Meridian Camera** in the Launcher's Mods page, or write
   `meridian-camera = true` under the package id in `/path/to/mods/.pengvin/state.toml`.
   Newly discovered mods start disabled; `enabled = false` in `mod.toml` is the default.
5. Launch PengVIn normally with both environment variables exported before the process starts:

   ```sh
   MERIDIAN_ROUTE=/abs/path/route.json \
   MERIDIAN_OUT=/abs/path/out \
   /path/to/pengvin
   ```

   The game must reach the world (`player_ready` becomes true on the script tick). When
   `camera.json` appears, read it and close the game normally.

The launcher/loader requirements and the exact ABI check are in [`ABI.md`](ABI.md).

## Limits and live-game note

- The plugin is skipped by PengVIn on its built-in benchmark route runs (`route_run()` in
  upstream `apps/pengvin/src/title.rs` loads no mods for `rush_hour`, `downtown` or `flight`
  routes). It is meant for a normal title launch with the environment variables set.
- Upstream PengVIn's own camera flight bypasses the title's script-camera create check by
  detouring `camScriptDirector::CreateCamera` because the title's create-allowed byte is `0`
  in the open world. This plugin intentionally stays within documented mod native calls and
  does not read or write that byte. If the title's `CAMERA::CREATE_CAMERA` returns no camera
  (`-1` or `0`), playback stops and writes `camera.json` with `ok:false` and the
  `CAMERA::CREATE_CAMERA` reason.
- The plugin is Linux x86-64 because PengVIn native mods are Linux x86-64 shared libraries.
  The standalone `cargo test` suite also runs on other platforms because all tests use mocks.

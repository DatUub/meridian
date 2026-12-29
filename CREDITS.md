# Credits

Meridian is licensed under `GPL-3.0-only` (see `LICENSE`).

## activity-workbench tables brought in with `14bd340`

Commit `14bd340` (`Add freecam flights, pre-checks and a log check, bump to v0.1.2-rc10`) brought in preflight, parity, and audit tables and lists that match earlier work in `DatUub/activity-workbench` (`GPL-3.0-or-later`). Those lists now live in `src-tauri/src/preflight.rs`, `src-tauri/src/freecam.rs`, and `src-tauri/src/audit.rs`:

- launcher names
- environment prefixes
- noise tokens
- PE and mod scan limits
- picture locks
- key aliases
- the `classify_crash` branch sequence
- receipt field name `manualReviewRequired`

The `beta/clean-room-credits` branch has removed the legacy receipt aliases `virageDxgiFrames` and `virage_dxgi_frames` and the `JAXE_*` and `VESPER_*` environment overrides. These removals are pending merge into `main`.

Meridian modified the remaining material after it was brought in:

- `classify_crash` returns a structured crash record and ignores advisor lines
- noise tokens are stored without the workbench trailing `_`
- later `audit.rs` work, including the key/value receipt parser, and the PR #31 gate and receipt changes

## Meridian's own code

These parts are Meridian's own work, not activity-workbench material:

- the native Rust flight runner (`0.1.0+meridian.1`)
- the native `egui` frontend
- `KvReceipt` parsing
- Gate Rubric v3
- the `vr-openxr-v1` prototype

`runner/CREDITS.md` records the separate credits for `meridian-runner`.

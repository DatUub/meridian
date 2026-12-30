# Integrity and parity gates (v3)

Updated 2026-12-30 (external reference only). Gate Rubric v3 (G0–G6) is used exclusively for manual human review in `MASTER_MATRIX.md` and is not enforced or displayed in Meridian or `meridian-audit`.

Every gate asks whether a build preserves the console's logical GPU workload, waits and frame accounting. Host-only optimizations that keep the exact work, order and dependencies are allowed.

## Gates

| Gate | Name | What must hold |
| --- | --- | --- |
| G0 | Provenance & Compliance | Shipped binary hash matches the audited tag or commit; complete corresponding source exists; license, credits and lineage are intact. FAIL: missing source, mismatched hash, stripped attribution. HOLD: incomplete lineage credit where the license is otherwise valid. |
| G1 | Pipelines (`G1a` Waits / `G1b` Translation Purity) | `G1a`: unbounded wait for every pipeline type (graphics + quad variants, mesh, compute, RT) before drawing or dispatching; watchdog feeding is allowed. `G1b`: no mandatory hand-written replacement shaders (`shader-replace`) used in place of translation. FAIL: `G1a` compile-time budget, base-pipeline fallback, skip/left-out lists, released compute drops, quick-start or late-pipeline caps; `G1b` mandatory stand-in or replacement shaders. Sub-tag which half fails (for example `FAIL (G1a/G1b)`, `FAIL (G1a)`, `FAIL (G1b)`). HOLD: heartbeat-gated waits only when the supported title build is pinned and unknown builds cannot silently hit a capped path. |
| G2 | RT Geometry | On DXR 1.1+, all submitted RT geometry is built and traced in full; `InstanceMask 0` is used only for unmapped instances and counted. FAIL: per-frame triangle, instance or ray budgets; default unbuilt BLAS or TLAS drops; empty-TLAS substitution for valid geometry; vendor-default drops even when counted. HOLD: deferred rebuild pacing where geometry is eventually built without permanent loss. Below DXR 1.1: `N/A-CARD`. |
| G3 | Present Sync | Every presented frame has met all preceding fence, memory and gate waits; waits stay held across frames; frame generation is off by default in every preset. FAIL: forced drain at present; timeout bypass that still presents; stale-frame re-present behind a world gate; frame generation auto-enabled in any preset. HOLD: a timeout path that returns no frame and logs the stall. |
| G4 | Loops & Mesh | Exact iteration and group counts: `LOOP_LIMIT = 0` in the shipped translation; full `x, y, z` `DispatchMesh`; indirect `DispatchMeshX` through `ExecuteIndirect` with the 12-byte `{x,y,z}` record; compute keeps `x, y, z`. FAIL: loop caps, counters or aborts (`128/256/4096`/`65536`); helper-lane kill hacks; mesh or compute truncation; non-hardware internal caps on split-dispatch or indirect execution; per-stage caps. HOLD: true API hardware-limit clamps only (for example D3D12/Vulkan `65,535` per dispatch axis), explicitly logged and counted. |
| G5 | FG & Counters | Exact observed frames only: SDK-acknowledged counts; raw and generated frames separated; dropped generated frames reported; FPS and frame times from presented events (PresentMon receipts). FAIL: grace-window masking (`POST_REARM_GRACE`); fabricated or smoothed counts; generated frames mixed into raw FPS. Tag dormant FG-only defects (when FG is off by default) as `FAIL (FG-path)`; overall G5 remains FAIL. HOLD: none; inaccurate accounting is always FAIL. |
| G6 | Default Config & Parity | Launcher defaults match a declared Series S or Series X preset: output resolution, internal render resolution, upscaler, FG off. Benchmark profiles use an identical workload unless every difference is listed. Every G6 check or audit explicitly records which entry point was scored (fresh launcher, CLI binary or README preset). FAIL: undocumented resolution or upscaler overrides that lower workload; hidden FG defaults; incomparable presets. HOLD: a declared non-console default upscaler when explicitly labeled and scored separately. |

## Scoring

- Score each shipped default profile separately (`vendor x console preset x card tier`); the worst cell drives the summary verdict and the scope tag is required.
- Any FAIL in G0-G6: REJECT.
- Zero FAIL and at least one HOLD: HOLD.
- All PASS without runtime receipts: PASS-C (pending receipt).
- All PASS with verified runtime receipts on Series S and Series X (cold and warm, every claimed vendor, DXR 1.1+, all violation counters at 0): FULL PASS.
- Missing runtime receipts are OPEN, not HOLD. G2 is N/A-CARD below DXR 1.1.
- Toggles that relax a gate are opt-in only, off in every preset and never auto-selected. Launcher checkboxes that relax gates are not allowed. Dedicated benchmark-mode fixes must be documented and scored on a separate row.
- Counters prove honesty, never fidelity: counting a drop does not turn FAIL into PASS.
- Any diff in gate-relevant paths triggers a re-audit; release-note FPS claims must be checked against gate changes, and verdict changes need a second pass.

## Offline receipt verification

`meridian-audit` checks the receipt files a flight saved. It does not run the game or inspect binary code. Gate statuses are classified by their base verdict, so v3 sub-tags (`FAIL (G1a/G1b)`, `FAIL (G1b)`, `FAIL (FG-path)`) remain FAIL and `PASS-C` remains a pass.

- G0: required hashes, versions, status and provenance fields are present and agree across the receipt set. For a flight up to v0.3 (a VIrage flight) the track must fit too: a known track name with the SHA-256 of another track, or with another number of zones than it has (6 for `virage-reference`, 7 for `virage-reference-v2`), is a FAIL. So is `comparable` for a track that Meridian does not know. For a `meridian-runner` flight along a track, every zone needs its name, the SHA-256 of its route and the status `ok`, and the frames of all zones must add up to the frames of the flight.
- G1, G2, G4: reported as HOLD with `not checked by offline receipt verifier` unless the receipt set supplies a card class below the gate's scope (G2 below DXR 1.1 is N/A-CARD). The verifier never assumes PASS. G1 failures found from logs are tagged with the failing half (`G1a` waits, `G1b` replacement shaders, `G1a/G1b` both). G4 accepts evidence of logged and counted true API hardware-limit clamps as HOLD; non-hardware internal caps on split-dispatch or indirect execution fail.
- G3 and G5: `frames.csv` must be present. A PresentMon capture needs the required counter columns and finite values, a single process, raw and generated frame accounting where applicable, and no missing or synthetic counter flags. A dormant FG-only defect when frame generation is off by default is tagged `FAIL (FG-path)` and still fails G5.
- G3 and G5 of a flight up to v0.3 also take the `frames.csv` that its own flight program wrote (`elapsed_seconds,qpc_ticks,qpc_hz,swap_chain,frametime_ms,pass,phase`, exactly these columns).
  - G5 is a PASS only when every frame time equals the time between its two presents, no frame time is left out within a pass, and `summary.swap_chain`, `summary.samples` and `summary.fps_mean` in `run.json` come from exactly these frames. Anything else is a FAIL. The file does not mark generated frames; G6 checks that frame generation is off.
  - G3 is a HOLD, because the file records no process, runtime, GPU time or fence waits. Rows that are damaged or out of order are a FAIL.
  - A `meridian-runner` receipt says that PresentMon measured the flight, so there this layout is a FAIL.
- G6: `freecam.json` and `run.json` must agree on the console, resolution, upscaler and frame generation off, and the rendering GPU is selected and checked with the same fail-closed adapter matching as the app (`pc-info.json` evidence, ambiguous or mismatched adapters fail). A recorded mismatch is a FAIL. A resolution, upscaler, frame generation, `comparable`, track or GPU value that no file records is a HOLD: the default that should apply is no evidence. The audit output records the scored entry point (`entryPoint` / `entry_point` / `scoredEntryPoint` in the receipt set, otherwise `not recorded`).

### Activity Kit runs

`meridian-audit --receipt <gate_receipt.json> --fair <fair.json>` applies the parity rules of the app (`receipt.rs`) to a kit run, with one exception for old 16-bit findings (`warnings` below). The kit's own gates (G1 to G4 and Item5) are taken as recorded; their v3 labels and sub-tags are preserved, and a sub-tagged FAIL is still a FAIL. Draws that a build reports as left out do not fail the kit's G1, as they do in the table above. They fail the console values instead: a pattern of `cuts.json` in the log, or an average of 0.05 dropped draws a frame or more. A smaller average is only named in the detail of the console values, so a PASS there does not say that every draw was made.

- REJECT (exit code 1): the fair check found a wrong console value, an active shortcut or a black picture, the run used the build's own settings, a gate is FAIL (including `FAIL (G1a/G1b)` and `FAIL (FG-path)`), `runStatus` says that the run did not finish (anything but `COMPLETED` or `UNKNOWN`), or the kit itself said REJECT. A recorded `overall` of PASS does not change that; it is shown as `recorded_overall`.
- HOLD (exit code 2): a gate, `overall`, `runStatus` (also when it is `UNKNOWN`), the console, `consoleValuesHeld` or the list of findings is missing, or the console values are not confirmed.
- FAIL (exit code 1): one of the two files is missing or not valid JSON.
- `entry_point`: the entry point recorded by the receipt or fair check for v3 G6, or `not recorded`.
- `warnings`: `native_16=true` or `false` in a game log says what the card can do, not what the shaders use, so it has no say in the verdict. Older kits recorded it as lowered shader math (`"line": "native 16"`). The verifier checks the game logs beside `fair.json` again with the current rule: lowered shader math (for example `NATIVE_F16=1` or `SHADER_OPT=3`) is still a REJECT, and without a log that tells the two apart the run is a HOLD. The results view of the app does not read the logs again and still shows REJECT for such an old finding.
- `native_16`: that value for each pass with such a finding, `null` when no log says it.

### Verdict of a flight

The summary verdict is PASS, FAIL, HOLD or N/A-CARD. Any FAIL gives FAIL; otherwise HOLD gates give HOLD unless the card is outside the gate scope. A clean receipt set therefore reports HOLD until the gates not checked offline are verified by their own evidence.

# MCP parity for 4.0.0 features (release 4.1.0)

Status: questions answered by Cole (2026-12-17), all as recommended: Q1 MCP parity only (video sync
and live logging move to 4.2), Q2 headless with `show`, Q3 cars, pull setup, markers and tracks
saved, health limits session-only, Q4 all five view tools, Q5 English always, Q6 log units with the
unit named, Q7 the older generators and the histogram included. Revised after a skeptical review
(2026-12-17, 20 findings, all taken): R1-R20 below mark where. Branch `release/4.1.0`, built
directly on that branch like 4.0.0.

## Why

UltraLog 4.0.0 added twelve features. Through MCP, Claude can reach only some of them: markers
(`list_markers`, `add_marker`, `delete_marker`), pulls (`find_pulls`, `get_pull_curve`), health
(`get_health_report`) and laps (`get_laps`). Range statistics and the new formula functions are
reachable through older tools (`get_channel_stats` with `time_range`, `evaluate_formula`). Find by
condition, Knock Map, tune tables, the frequency view, starter views, the lap overlay and log
compare are GUI only. So are three older tools: the table generators (Lambda Delay, Accel
Enrichment, Fuel Correction, listed in CLAUDE.md as "not yet implemented"), the histogram and the
exports.

The goal is parity "as far as makes sense", not one tool per button. A tool belongs in MCP when it
gives Claude a **result to reason about** (places, tables, spectra, power), or **the setup that a
result needs** (a car for power, a start/finish line for laps). A tool that only arranges the
screen is lower value, but Q4 keeps five of them so Claude can show the user what it found.

## Coverage today

| Feature | MCP today | Gap |
|---|---|---|
| Range statistics | `get_channel_stats` + `time_range` | No Change (last minus first), one channel per call |
| Formula functions | `evaluate_formula`, `create_computed_channel` (`validate_for_log`) | None |
| Markers | list / add / delete | No edit, no "mark every place" |
| Pulls | `find_pulls`, `get_pull_curve` | No car setup, so no power without a car made in the GUI |
| Health | `get_health_report` | No limits, no channel picks |
| Lap timing | `get_laps` | No line or splits, no reference, no delta channels, no saved tracks |
| Lap overlay | none | all |
| Find by condition | none (`evaluate_formula` returns a series, not places) | all |
| Knock Map, Lambda Delay, Accel Enrichment, Fuel Correction | none | all |
| Tune tables | none; no way to attach an `.msq` | all |
| Frequency view | none | all |
| Histogram | none (`show_scatter_plot` only) | all |
| Starter views, Same scale | none | all |
| Log compare | none, on purpose until now (Log Compare Contract) | all |
| Plot layouts, histogram templates, exports | none | stay out (Q4) |

## P1. Rules every new tool follows

- **Read tools change nothing.** A `get_*` / `find_*` / `run_*` tool computes from the log and
  returns. It does not select a channel, switch the tool, tick a pull, move the cursor, show a
  toast or write a cache the GUI reads. Where a GUI function mixes the computation with GUI state,
  the computation is extracted into a pure function that both call (P6). No second
  implementation of any analysis.
- **Setup tools say what they change**, are fast (no analysis run inside them) and are
  idempotent: a call repeated after a timeout gives the same state (R12). A save never replaces
  a saved item of the same name unless the call says `replace: true` (R7).
- **View tools** (`show_*`, `apply_*`, `set_active_tool`, `compare_logs`) drive the GUI, like
  `show_scatter_plot` today, and name the tab they changed.
- **Response size (R2, R20).** One table measure per response passes the 512 KiB guard; all
  measures of a 64 × 64 Fuel Correction grid (9 measures) do not. So:
  - grids go out as column arrays (`values[]`, `counts[]`, `confidence[]`, row-major), never an
    object per cell, one measure per call (`measure`, default the primary);
  - flags only for flagged cells, as stable ids;
  - never `TableEvent`s or `CellStats::samples`; events only on request, capped, with `total`
    and `truncated`;
  - every list has a cap and reports `total` / `truncated` (as `find_peaks` does);
  - every series takes `max_points`.
  A size test per new tool builds its largest response on a fixture and asserts it is under the
  guard.
- **Aggregates read full columns** (`channel_series`), never a downsampled series.
- **Same refusals as the screen**, returned as errors with the same reason and a stable id.
  Where the GUI is lenient because the user can see a red note (an invalid histogram formula
  filters nothing), MCP refuses instead (R10).
- **Text in English (Q5, R9)**, with a stable id beside every reason, check and warning. The
  analysis layer is already English (`RejectReason::label`, Fuel Correction warnings,
  `parse_table` errors). The localized text is in UI builders: health `title` / `reason_text` /
  `check_name`, pulls `no_power`, tune `load_refusal`, `filter.blocked`, `filter.mixed`,
  `tune.other_tune`, starter-view plot names. Those take a locale argument and MCP passes `"en"`
  (`t!(key, locale = "en")`). Never switch the process locale around a handler: it is global
  and the loader thread writes text too.
- **Units (Q6, R5).** Values are in the log's own units, the stored units (health limits in °C,
  V, %, degrees) or SI for derived quantities (power W, torque N·m, speed m/s, distance m), with
  the unit named on every value. `display_unit` is added where the screen shows another unit.
  This changes two 4.0.0 tools: `get_health_report` (today in display units, and its "per
  second" unit is translated) and `find_pulls` / `get_pull_curve` (today in the user's
  `power_unit`). The release notes name the changed fields for existing MCP clients.
- **Blocking (R12).** Every handler runs on the GUI thread, up to 10 per frame, and both IPC ends
  time out at 30 s; a command that times out still runs. Measure Fuel Correction on the 224k-row
  Haltech multi-log and the 2^18-point spectrum before step 3; cap `files` per
  `run_table_generator` call by that measure; every analysis response carries
  `computation_time_ms`. If the measure is over a few seconds, the tool runs on a worker thread
  with the log behind an `Arc` and answers when done (decided after the measure).
  **Measured (step 1, release build, `mcp_timing`):** on the 224k-row Haltech multi-log with
  suggested mappings and default axes, Lambda Delay 103 ms (5,976 events), Accel Enrichment
  60 ms, Fuel Correction 70 ms, Knock Map 16 ms; a 261,144-sample spectrum 30 ms. So the tools
  stay on the GUI thread, and `run_table_generator` takes at most 8 files per call (under 1 s).
- **Tests** for each handler through `UltraLogApp::default()` on fixtures in `exampleLogs/` (no
  user files touched).

## P2. Analysis tools (read only)

| Tool | Input | Output | Calls (after P6) |
|---|---|---|---|
| `find_places` | file, formula, optional time range, `max_places` (default 200, cap 500) | each place: start and end time **and record**, duration; `total`, `truncated`. A place that crosses a range end is clipped to the range (R19) | `filter::evaluate_filter`, `find::places` |
| `get_range_stats` | file, channels (list), start, end | per channel: min, mean, max, change, unit, sample count, record of min and max | `range_stats` (log units) |
| `get_spectrum` | file, channel, start, end (file time), `max_points` | peaks (Hz, period, amplitude), resolution, held-band start, bins (max per bucket, so a narrow peak survives), unit; or the refusal | `spectrum_for` (R11) |
| `get_tune` | file | source (log or opened `.msq`), family, signature, stoich, tables: name, kind, load, axis sizes, units | `LoadedFile::tune`, `Tune::tables` |
| `get_tune_table` | file, table name | RPM axis, load axis, values (rows highest load first, as TunerStudio shows them), units | `Tune::grid` |
| `run_table_generator` | see below | see below | `run_generator` (R3) |
| `get_histogram` | file, X, Y, optional Z, mode, grid size, optional ranges, sample filters, formula filter, min hits | one grid (values or hits, column arrays), edges, units, samples kept | `histogram_bins_for` (R10) |
| `get_lap_overlay` | file, channel, lap A, lap B, `max_points` | both traces over distance (against the **second** lap's path), the delta, lap times; non-finite distance dropped before downsampling; refuses a ragged column | `lap_timing::lap_trace` directly, no overlay cache write (R14) |

**`run_table_generator` (R3).** Input:
- `generator`: `lambda_delay`, `accel_enrich`, `fuel_correction`, `knock_map`;
- `files` (list, capped per R12);
- `mapping` (optional role → channel name). Each file is re-suggested by `mapping_for`, with the
  given names kept where the file has them; the mapping used per file is returned with
  suggestion scores and ties;
- `params` (optional, the generator's `TableParam`s by id);
- axes: one set for all files. `axes_from_tune: "<table>"`, or `pasted_table` (text, parsed by
  `parse_table`), or the generator's default axes from the first file (stated in the
  response);
- `load_unit_map`: `auto` (default, `AxisUnitMap::suggest`, as a paste does), `none`, or explicit;
  the map used is returned. A Haltech gauge MAP against an absolute tune axis otherwise clamps
  every sample into one row;
- `delay_table` (Accel Enrichment, Fuel Correction): `gui` (the GUI's Lambda Delay table, if
  Medium/High cells exist), `run` (a Lambda Delay run on the same files in this call), or
  `none` (`750 000 / rpm`); the response says which was used, because Fuel Correction's `d`
  depends on it;
- `filter` (Fuel Correction): a formula; an invalid one is an error, as in the GUI;
- `measure`, `show`, `include_events` (capped).

Output: run report per file (events found, rejected by reason id, sample rejects), the grid of
one measure (P1 shape), flags for flagged cells, warnings with ids, `computation_time_ms`.

`show: true` (Q2) replaces the GUI tool's accumulator, mapping and axes with this run's (as
*Run* does on a new axes set, the `axes_match` rule), clears the selected cell and switches to
the tool. Without `show` the GUI's state is untouched.

## P3. Setup tools (change state)

| Tool | Changes | Notes |
|---|---|---|
| `list_vehicles`, `save_vehicle` | `vehicles.json` | fields `name, mass_kg, cda_m2, crr, inertia, loss_pct, gears[kmh_per_1000]`, with the GUI's `DragValue` ranges as limits. A gear can be given as gearbox ratio × final drive × tyre size and is turned into `kmh_per_1000` by `kmh_per_1000_from_gearing`. Same name refused unless `replace: true` (R7, R8) |
| `delete_vehicle` | `vehicles.json` | needs `confirm: true`; returns the logs whose setup named the car (R7) |
| `set_pull_setup` | `pulls/<content id>.json` | car by id, `speed_unit_mps`, `channels`, `full_throttle`, `weather`, `sae`, gear per pull stored as `GearPick { record, gear id }` (a pull number is resolved at call time, because pulls renumber on a rescan); through `change_pull_setup(.., rescan)` with `rescan: true` when channels or the throttle threshold change. Smoothing is session-wide `PullsState::smoothing`, a separate argument (R8) |
| `set_lap_line` | lap state of the log (session) | one lat/lon point (or a time, through `gate_at_record`), converted with `Frame::to_m`, then `Track::gate_near` places the line square to the track and `set_lap_gate(file, Some(gate))` applies it; `auto` is `set_lap_gate(None)` (R6) |
| `set_lap_sectors` | lap state | sector count 1-10 (`set_lap_sectors`); a split moved by index and point (`set_lap_split`) (R18) |
| `set_reference_lap` | lap state, lap channels | best, a lap number, or a lap of a compared log (needs `compare_logs` first, R15) |
| `show_lap_delta` | lap channels | re-makes the lap channels in place (Lap Timing Contract) |
| `save_track` | `tracks.json` | only with a full lap; same name refused unless `replace: true`; refactored to return `Result` instead of toasts (R7) |
| `edit_marker` | marker file | refused while the GUI has that marker's note open (its draft would overwrite the edit), through `change_markers` (R13) |
| `mark_places` | marker file | a formula, found with `find_places`, marked by an extracted `mark_places(file, &[Place], text)` with the GUI's caps (100 per call, 500 per log); returns added and skipped (R13) |
| `attach_tune` | the log's opened tune (session) | a `.msq` path, read like `load_file` reads a path, through the same checks as File → Open tune (R18) |
| `set_health_picks` | `health/<content id>.json` | channel per check, through `change_health_setup` (R18) |

**Health limits (R1).** No setter: `eframe::App::save` writes `self.health.limits` to
`settings.json` on every auto-save, so a session-only setter is not possible on that field.
`get_health_report` takes optional `limits` instead and runs `health::run` with them without
storing the result in `file.health`, so the read rule holds.

## P4. View tools (drive the GUI, Q4)

| Tool | Does |
|---|---|
| `list_starter_views`, `apply_starter_view` | the views `find_views` finds for the file; applied to the file's own tab (a `tab` argument, not `active_tab`), English plot names (R17) |
| `set_same_scale` | per plot (stacked) or single mode, in the file's tab |
| `compare_logs` | add or remove a compared log (B, C) and set its offset, through `add_compare_file` / `remove_compare_file` / `set_compare_offset` with the file's tab. The Log Compare Contract's "no compare commands" line changes with it (R16) |
| `set_active_tool` | switch tool through `set_active_tool` |
| `show_spectrum` | selects the channel in the file's tab (the window lists selected channels only), sets `stats_range` in tab time (offset added), sets `spectrum.pick`, then opens the window (R11) |

Exports to a file stay out: a path from a model is a write anywhere on disk.

## P5. Changes to existing tools

- `find_pulls` (R4): the default tick moves out of `find_all_pulls` into a flag on `LogPulls`,
  set the first time the Pulls view draws that log, so a scan from MCP neither ticks a pull nor
  stops the GUI from ticking its default later. A load problem goes in the response, not a
  toast.
- `get_health_report`, `find_pulls`, `get_pull_curve`: English text and ids (P1), units per Q6
  (P1). Named in the release notes as changed output.
- `get_health_report`: optional `limits` (R1).
- `get_channel_stats`: add `change` (one channel; `get_range_stats` takes many).
- `get_state`: each file's tune (yes/no and source), compared logs of each tab, active tool.
- Tool descriptions name the units of each value.

## P6. Refactors (one implementation, two callers)

| New function | Extracted from | Used by |
|---|---|---|
| `run_generator(kind, file, mapping, axes, params, ctx) -> Result<(events, report, warnings)>`, `mapping_for(kind, file, overrides)`, `fuel_axes_from(grid, layout, load_map)` | `run_table_generator`, `suggest_table_mapping` (incl. `fc::prefer_channels`), `resuggest_fuel_load_map`, `apply_fuel_axes`, `fuel_table_from_tune`, `knock_axes_from_tune` (`src/ui/table_generator.rs`) | GUI *Run*, `run_table_generator` |
| `histogram_bins_for(file, &HistogramConfig)` and its mask | `histogram_bins(tab)`, `histogram_filter_mask` (`src/ui/histogram.rs`) | GUI view, copy, export; `get_histogram` (a temporary config from channel names, computed channels too) |
| `spectrum_for(file, channel, t0, t1, convert) -> (Result<Spectrum, Refusal>, unit)` in file time, with `require_aligned` | `make_spectrum` (`src/ui/spectrum.rs`) | Frequency window, `get_spectrum` |
| `mark_places(file, &[Place], text)` | `mark_found_places` (`src/ui/markers.rs`) | *Mark all*, `mark_places` |
| scan without tick | `find_all_pulls` (`src/ui/pulls.rs`) | Pulls view, `find_pulls` |
| `save_track -> Result` | `save_track` (`src/ui/laps.rs`) | *Save track*, `save_track` |
| localized builders with a locale argument | health, pulls, tune refusal, filter messages, starter views | GUI (UI locale), MCP (`"en"`) |

Each refactor lands with the GUI on it and every existing test green before the MCP tool that
uses it.

## Order of work

1. P1 groundwork: locale argument for the builders, units in the health and pulls info,
   the `find_pulls` tick fix, a cap helper, the size-test harness. Measure Fuel Correction and
   the largest spectrum (R12).
2. Read tools: `find_places`, `get_range_stats`, `get_spectrum`, `get_tune`, `get_tune_table`,
   `attach_tune`.
3. P6 generator refactor, then `run_table_generator` for the four generators, then
   `histogram_bins_for` and `get_histogram`.
4. `compare_logs` (needed by a reference lap of another log, R15) and the other view tools.
5. Setup: cars and pull setup, lap line / sectors / reference / delta, `save_track`,
   `get_lap_overlay`, markers, health picks.
6. Wiki page *Claude and MCP* listing every tool; CLAUDE.md (MCP section, Log Compare Contract
   compare line, a short MCP contract for P1); release notes with the changed outputs.

Each step is its own commit on `release/4.1.0`.

## Questions (answered 2026-12-17)

- **Q1. Release scope.** 4.1.0 is MCP parity only; video sync and live logging move to 4.2. *Yes.*
- **Q2. Table generators.** Headless by default, `show: true` to also show it. *Yes.*
- **Q3. Writes to saved files.** Cars, pull setup, markers and saved tracks yes; health limits
  session-only. *Yes* (implemented as a `limits` argument, R1).
- **Q4. View tools.** All five; plot layouts, histogram templates and exports out. *Yes.*
- **Q5. Language.** English always, with stable ids. *Yes.*
- **Q6. Units.** Log units, unit named, `display_unit` where the screen differs. *Yes.*
- **Q7. Old gaps.** The older generators and the histogram are included. *Yes.*

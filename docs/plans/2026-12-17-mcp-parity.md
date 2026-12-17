# MCP parity for 4.0.0 features (release 4.1.0)

Status: questions answered by Cole (2026-12-17), all as recommended: Q1 MCP parity only (video sync
and live logging move to 4.2), Q2 headless with `show`, Q3 cars, pull setup, markers and tracks
saved, health limits session-only, Q4 all five view tools, Q5 English always, Q6 log units with the
unit named, Q7 the older generators and the histogram included. Branch `release/4.1.0`, built directly on that branch like 4.0.0.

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
screen is lower value: Claude cannot see the screen.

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
| Tune tables | none | all |
| Frequency view | none | all |
| Histogram | none (`show_scatter_plot` only) | all |
| Starter views, Same scale, plot layouts, histogram templates | none | all |
| Log compare | none, on purpose (Log Compare Contract) | all |
| Exports | none | all |

## Design

**P1. Rules every new tool follows.**
- **Read tools change nothing.** A `get_*` / `find_*` / `run_*` tool computes from the log and
  returns. It does not select a channel, switch the tool, tick a pull or move the cursor. Today
  `find_pulls` ticks a pull in the GUI (open item from the 4.0.0 review); fix it here.
- **Setup tools say what they change.** A `set_*` / `save_*` tool changes app state or a saved
  file, and its description says which.
- **View tools** (`show_*`, `apply_*`) drive the GUI, like `show_scatter_plot` today.
- **Same response guards.** Every list has a cap and reports `total` and `truncated`
  (as `find_peaks` does with `MAX_PEAKS`). Every series takes `max_points` (`limit_samples`).
  Grids are already capped at `MAX_BINS_PER_AXIS` (64), so a 64 × 64 table of value, count and
  confidence is about 200 KB at worst and passes the 512 KiB guard. Aggregates read full columns
  (`channel_series`), never a downsampled series.
- **Same refusals as the screen.** A tool calls the same function the GUI calls and returns its
  refusal as an error with the same reason (spectrum `Refusal`, tune `load_refusal`, generator
  `RejectReason` counts). No second implementation of any analysis.
- **Stable English text** (Q5). MCP output does not follow the UI language.
- **Tests** for each handler through `UltraLogApp::default()` on fixtures in `exampleLogs/`
  (no user files touched), plus a size test for the largest response of each new tool.

**P2. Analysis tools (read only).**

| Tool | Input | Output | Calls |
|---|---|---|---|
| `find_places` | file, formula, optional time range, `max_places` (default 200, cap 500) | each place: start/end time and record, duration; `total`, `truncated` | `filter::evaluate_filter`, `find::places` |
| `get_range_stats` | file, channels (list), start, end | per channel: min, mean, max, change, unit, sample count, record of min and max | `range_stats` |
| `get_spectrum` | file, channel, start, end, `max_points` | peaks (Hz, period, amplitude), resolution, held-band start, bins (downsampled), unit; or the refusal | `spectrum::check_range`, `spectrum::spectrum` |
| `get_tune` | file | source (log or opened `.msq`), family, signature, stoich, tables: name, kind, load, axis sizes, units | `LoadedFile::tune`, `Tune::tables` |
| `get_tune_table` | file, table name | RPM axis, load axis, values (rows highest load first, as TunerStudio shows them), units | `Tune::grid` |
| `run_table_generator` | generator (`lambda_delay`, `accel_enrich`, `fuel_correction`, `knock_map`), files (list), optional role mapping, optional parameters, optional axes from tune | mapping used (with suggestion scores and ties), run report per file (events found, rejected by reason, sample rejects), grid per measure (value, count, confidence, flags), warnings | `TableAnalyzer::analyze`, `TableAccumulator`, `suggest_mapping` |
| `get_histogram` | file, X, Y, optional Z, mode, grid size, optional ranges, sample filters, formula filter, min hits | grid (value or hits per cell), edges, units, sample count kept | `bin_histogram` |
| `get_lap_overlay` | file, channel, lap A, lap B, `max_points` | both traces over distance, the delta, lap times | `lap_timing::lap_trace` |

`run_table_generator` runs **headless** (Q2): its own accumulator, not the GUI's, so a call never
replaces a table the user built. `show: true` also puts the result in the GUI tool. Fuel
Correction needs its axes: from a tune table (`axes_from_tune: "veTable"`), from a pasted table
in the call (text, parsed by `parse_table`, so every paste check holds), or the generator's
default axes.

**P3. Setup tools (change state).**

| Tool | Changes | Notes |
|---|---|---|
| `list_vehicles`, `save_vehicle`, `delete_vehicle` | `vehicles.json` | weight, CdA, Crr, gears, final drive, tyre; same validation as the GUI (`ids_missing`) |
| `set_pull_setup` | `pulls/<content id>.json` | car per log, gear per pull, smoothing; through `change_pull_setup` |
| `set_lap_line` | lap state of the log (session) | line by two lat/lon points or `auto`; splits; through the same placement as a drag (`Track::gate_near`) |
| `set_reference_lap`, `show_lap_delta` | lap state, lap channels | re-makes the lap channels in place (Lap Timing Contract) |
| `save_track` | `tracks.json` | only with a full lap |
| `edit_marker`, `mark_places` | marker file | `mark_places` takes a `find_places` formula; same cap as the GUI's *Mark all* (100) |
| `set_health_limits` | `UserSettings::health_limits` | limits in °C, V, %, degrees, as stored (Q3) |

**P4. View tools (drive the GUI)** (Q4).

| Tool | Does |
|---|---|
| `list_starter_views`, `apply_starter_view` | the views `find_views` finds for the file; apply through `apply_starter_view` |
| `set_same_scale` | per plot (stacked) or single mode |
| `compare_logs` | add or remove a compared log (B, C) and set its offset, through `add_compare_file` / `set_compare_offset` |
| `set_active_tool` | switch tool through `set_active_tool` |
| `show_spectrum` | opens the Frequency window on a channel and range |

Exports to a file stay out: a path from a model is a write anywhere on disk.

**P5. Smaller fixes in existing tools.**
- `get_channel_stats`: add `change`; accept a list of channels (or leave it and point to
  `get_range_stats`).
- `find_pulls`: stop ticking a pull in the GUI.
- `get_health_report`, `find_pulls`, `get_pull_curve`: English text (Q5).
- `get_state`: each file's tune (yes/no), compared logs of the active tab, active tool.
- Tool descriptions name the units each value is in (Q6).

## Order of work

1. P1 groundwork: English text, the `find_pulls` fix, a shared cap helper, the size test harness.
2. Read tools: `find_places`, `get_range_stats`, `get_spectrum`, `get_tune`, `get_tune_table`.
3. `run_table_generator` for the four generators (the largest piece), then `get_histogram`.
4. Setup: cars and pull setup, lap line / reference / delta, `get_lap_overlay`, markers.
5. View tools (per Q4).
6. Wiki page *Claude and MCP* listing every tool; CLAUDE.md contract section; release notes.

Each step is its own commit on `release/4.1.0`.

## Questions

- **Q1. Release scope.** 4.1.0 is MCP parity only, and video sync and live logging move to 4.2?
  Recommended: yes. They are each as large as this, and unrelated.
- **Q2. Table generators.** Headless by default (own accumulator, the GUI's table untouched) with
  `show: true` to also show it, or always run into the GUI tool? Recommended: headless with `show`.
- **Q3. Writes to saved files.** Which setup tools may write user files? Recommended: cars, pull
  setup, markers and saved tracks yes (they are what the results need, and the GUI writes them the
  same way); health limits session-only through MCP, because they apply to every log.
- **Q4. View tools.** Include `apply_starter_view`, `set_same_scale`, `compare_logs`,
  `set_active_tool`, `show_spectrum`? Recommended: yes for all five; they are thin wrappers and let
  Claude show the user what it found. Plot layouts and histogram templates: no.
- **Q5. Language.** MCP text in English always, or in the UI language as today? Recommended:
  English always, with stable ids for checks and reasons beside the text.
- **Q6. Units.** Values in the log's own units (what `get_channel_data` does today) or the user's
  display units (what the screen shows)? Recommended: log units everywhere, with the unit named
  on every value, plus `display_unit` where the screen differs. One rule beats a mix.
- **Q7. Old gaps.** Include the older GUI-only tools in the same release (table generators,
  histogram), or only 4.0.0 features? Recommended: include them; the generators are the most
  useful thing Claude could run.

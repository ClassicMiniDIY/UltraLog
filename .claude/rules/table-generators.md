---
paths:
  - 'src/analysis/mod.rs'
  - 'src/analysis/afr.rs'
  - 'src/analysis/derived.rs'
  - 'src/analysis/filters.rs'
  - 'src/analysis/statistics.rs'
  - 'src/analysis/tables/**'
  - 'src/ui/table_generator.rs'
  - 'src/ui/table_export.rs'
  - 'src/ipc/tables.rs'
---

### Analysis System (src/analysis/)

Trait-based framework (`Analyzer`) for algorithms that process log data and can feed results back into the computed-channels system:

- **`afr.rs`** - AFR/Lambda analysis: fuel trim drift detection (CUSUM), rich/lean zone detection, AFR deviation. Supports both AFR and Lambda units with automatic detection.
- **`derived.rs`** - Derived engine metrics: Volumetric Efficiency (from MAF or MAP/IAT speed-density), injector duty cycle, and similar calculated values.
- **`filters.rs`** - Signal-processing filters for smoothing and noise reduction (e.g., moving average).
- **`statistics.rs`** - Descriptive statistics and correlation analysis.

The `analysis_panel.rs` UI module (see below) hosts these analyzers, with category tabs and configurable parameters per algorithm.

### Table Generators (src/analysis/tables/)

Three generators mine events out of loaded logs into 2-D tuning tables, and a fourth (Knock Map,
see its contract) maps knock events the same way (design doc:
`docs/plans/2026-07-16-tuning-table-generators.md`, revised per the 2026-09-17 review on issues #3/#4):

- **`lambda_delay.rs`** (issue #4) - injector pulse-width steps → first wideband crossing of
  `max(k·σ, min_delta)`, binned RPM × load (MAP or TPS). Primary value is dead time (ms); t63,
  response magnitude and step size are alternate measures. Strict/relaxed gating profiles.
- **`accel_enrich.rs`** (issue #3) - tip-ins from a native throttle-rate channel (scale detected;
  Haltech's parser already divides ×10) or a computed TPS/MAP derivative → delay-compensated
  signed excursion vs target/baseline, binned RPM × peak rate. Measures: correction %, depth,
  duration, area-based %, area, delay used. When an `AeActive` role is mapped the table kind is
  *additional* (multiply the ECU's current value) and events without ECU activity are rejected
  (`AeKindMismatch`) so one cell never mixes kinds.

They implement the sibling `TableAnalyzer` trait (not `Analyzer`, whose result is one value per
timestamp). Every event, accepted or rejected with a `RejectReason`, stays in the list so the
inspector and the run report's rejection breakdown ("41 events found · 39 rejected: 30 unsteady,
9 no response") can tell the user what to log next. `TableAccumulator` keeps raw per-event values
(medians/MADs cannot be merged incrementally) so logs can be added and removed, and re-bins per
measure on demand. Cells are median + MAD + `Confidence` (Empty / Low / Medium / High); empty and
low cells are never interpolated and export blank.

**Load-bearing behaviors:**

- **Sample-and-hold interpolation** (`events::find_crossing`, `stats::update_instants`) - CAN
  widebands often update at 10-20 Hz inside a 50-500 Hz log. Noise (`robust_sigma_diff`) and
  crossings are computed over distinct-value *update instants*, never raw samples (most raw first
  differences are exactly zero). The previous reading for interpolation is the last update, but no
  earlier than `t - effective_update_interval`: a flat baseline is still being sampled every
  interval, so interpolating from its last value change would place every crossing far too early.
- **Invalid-sample masking** (`events::mask_invalid`) - ECUs write an i32 sentinel family
  (`-2147483617`, `…637`, …) for "no reading"; those and out-of-band samples become `NaN` before any
  math, and a window with >10 % masked lambda rejects as `InvalidSamples`. Haltech sentinels never
  get this far: the Haltech parser fills them (see its load-bearing behaviors), so a Haltech wideband
  dropout reaches the generators as a held value and is caught by steadiness / band gating instead.
- **Alignment** (`tables::mapped_column`) - in a ragged log a column can be shorter than `times`
  (see the Column Store Contract); the generators refuse with `ComputationError` rather than index
  misaligned pairs (same contract as `channel_series` in the IPC handler).
- **Log identity** - accumulated events key on `LoadedFile::load_id`, a per-load nonce, never the
  file index (shifts when a tab closes) or the bare file name (every rusEFI install has a
  `Log1.mlg`). The UI's mapping cache keys on the same nonce.
- **Lambda-delay → AE composition** - `GeneratorContext::delay_table` carries the session's
  lambda-delay grid; an AE event uses the matching cell's median when that cell is Medium/High,
  else `assumed_delay_ms`, and records which in `TableEvent::note` and the `delay_used_ms` measure.
- **Axis cap** - `binning::MAX_BINS_PER_AXIS` (64) keeps any future MCP payload well under the
  512 KiB response guard. `histogram.rs` now calls `binning::uniform_bin` for its cell math so both
  tools agree on boundaries.
- **Tools, not a window** - `ActiveTool::LambdaDelay` / `ActiveTool::AccelEnrich` render like
  Histogram: setup in the Setup panel (`render_table_tool_properties`), results in the
  central panel (`render_table_tool_view`). `ActiveTool::generator_kind()` is the one helper the
  match sites use. `ActiveTool::ALL` fixes the Cmd+1..9 order and `ActiveTool::GROUPED` the
  order on screen, so a new tool goes in both (Shell Contract). The digits are `DIGITS` in
  `src/ui/shortcuts.rs`: nine keys, so a tenth tool needs a key of its own there, or
  `no_two_shortcuts_share_their_keys` fails. Tool switches go through `UltraLogApp::set_active_tool`
  (analytics + table selection reset), not direct assignment.
- **State is app-level, not per-tab** - unlike `Tab::histogram_state`, `UltraLogApp::table_generator`
  holds the accumulators, mappings and export options for both generators. The tables are
  multi-log by design, so the active tab only decides which file *Run / Add current file* reads;
  switching tabs or tools does not lose a table.
- **The table's axes are kept while it holds a log (4.2.0, D1).** `ensure_table_mapping` sets a
  new active log up on the accumulator's axes when its `AxisBasis` (what the Y axis is, units of
  the RPM and load channels, gauge or absolute MAP by `fuel_correction::reads_gauge`) equals the one
  recorded in `TableGeneratorState::basis` when the table started. Until 4.2.0 every log got
  axes from its own data, which differ, so *Add current file* replaced the table.
  `UltraLogApp::table_run_plan` is the one decision: `First`, `Add`, `Rerun` or
  `StartNew { reason, drops }`. The Run button's label and the line under it come from it, and
  `run_table_generator` replaces the accumulator only on `First` / `StartNew`. In the GUI a log is
  never binned on axes in another unit, and a button that replaces a table says so and names the
  logs that leave it. MCP `run_table_generator` builds one table per call on the first file's
  axes: a later file whose basis differs is left out with `error` starting
  `axes_basis_differs` (`basis_refusal` in `src/ipc/tables.rs`, 4.2.0; until then it was binned
  into the wrong cells). `delay_table: "run"` leaves the same files out of its Lambda Delay
  table and names them in the `delay_run_skipped` warning. A file with no RPM or load
  channel mapped has no basis (`file_basis`), so the generator's own refusal answers. `show` puts that table in the GUI. The basis is the Y axis the
  generator gives the log (`default_axes`: Accel Enrichment's is `TPS rate` or `MAP rate`, not
  the load), so it is made per generator. It costs a column copy and a sort: it is kept in
  `MappingState::basis` with its inputs (`ensure_table_basis`) and never made per frame.
  Anything that inserts an accumulator must also set `basis` (`show_table_run` does); a table
  with no basis is treated as not matching. When a table holds no log any more, `table_emptied`
  drops its basis and gives a mapping set up on the table's axes its own log's axes again.
- **Setup in three steps (4.2.0).** `render_table_setup` draws `1 Channels` (the roles a run
  needs, the roles of a "one of" group, a role with two close candidates and Fuel
  Correction's target; the others are in the closed `table.optional` section), `2 Table and
  axes` and *Advanced* (`table.filter`, `table.params`; a dot when a parameter is not at its
  default, with *Reset to defaults*). `render_table_run` is step 3, pinned at the panel's
  bottom (the steps scroll in the height it leaves, which is last frame's).
- **Pre-run checks** (`table_run_block`, the one gate of every Run button): a required role,
  one role of each `role_groups` entry (Knock Map: count or retard; Accel Enrichment:
  throttle, rate or MAP; the active load role), valid axes. A new generator that refuses a
  log without a channel adds its group there, or the user only learns it from the error.
  MCP `run_table_generator` does not call it; the generator's own refusal answers there.
- **Stored run setup (E4).** `run_marks` holds `table_setup_mark` (mapping, load kind, axes,
  parameters, Fuel Correction's filter) per generator and `load_id` from the last run.
  `table_setup_changed` compares it; the Run step and the results say "The setup changed
  since this run" with *Re-run*. A new input of a run must join the mark (the session's
  Lambda Delay table is in it for the two generators that read it). The mapping is one per
  generator and is made for the log the Setup shows: the results view calls
  `ensure_table_mapping` before it compares or runs, and `table_setup_changed` is false while
  the mapping is another log's. The results' *Re-run* is drawn only when the plan is
  `Rerun`; a run that would start a new table is the Setup's, which names the logs that go.
  `show_table_run` (MCP) drops the generator's marks.
- **Results header (B6).** One row: measure, delay unit, *Copy*, *Export* (CSV, or the
  ExportDialog), and a "⋯" menu (Blank low-confidence cells, Remove log, Reset). The menu
  is a `Popup::menu` that closes only on a click outside it: egui's `menu_button` closes on
  the first click, and the two-click Reset then never confirmed. One status
  line, the largest reject reason with its help text, then *Details* (the breakdown per log,
  each reason with a tooltip, and the notes). `RunReport::attention` holds the notes the
  user must act on (no lambda target, a table from another tune, mixed filters); they are
  drawn open above the grid and are also in `warnings`. A Fuel Correction run with no
  target shows *Measured lambda* when the table holds that log only and the shown measure
  is an empty one; `auto_measure` sends it back to the correction at the next run with a
  target. The "most rejected" reason is read from `sample_rejects` for a generator that
  gates per sample, else from `rejected`.
- **Help texts.** `table_gen.measure_tip.<generator id>.<measure key>` and
  `table_gen.reject_tip.<RejectReason::id()>`; `every_measure_and_reject_reason_has_a_tip`
  fails for a new measure or reason without one. `RejectReason::ALL` lists the reasons.
- **Exports go through the ExportSheet** - `table_export::table_sheet` builds a `GridModel`
  (values, count badges whose fill style shows confidence, edge labels) and `ui::export_sheet`
  draws PNG and PDF from it (see the Export Contract below). Cell values go through
  `tables::export::cell_value`, so PNG, PDF, CSV and clipboard blank the same cells and convert
  delay units identically.
- **Auto-suggestion** (`channel_map::suggest_mapping`) - normalization hit (100) → strong name
  hints (50) → spec category + hint (60) → generic hints (40), then a data-plausibility veto on the
  channel median; `overall|avg|average` names lose 10 points so a single sensor beats an averaged
  one (averaging sensors with different transport delays smears the rise). Ties within 10 points
  are flagged ⚠ in the UI. New built-in normalization entries back this: injector on-time names →
  `Pulse Width`, and `TPS DOT` / `Throttle Position Derivative` / `TPS Delta` → `TPS Rate`.

**MCP `run_table_generator` (4.1.0, `src/ipc/tables.rs`)** runs on the GUI's own path:
`mapping_for` (suggestion + `fc::prefer_channels`), `run_generator` (filter, run, tune warning,
`log_id`) and `fc::pasted_axes`; a change to *Run* goes in those, never in a copy. It starts from
the GUI's configured generator (`generator_for`, a clone) and builds its own accumulator, so the
GUI's tables change only with `show` (`show_table_run`). Grids go out one measure per response as
row-major column arrays; reject and role ids are the variant names in snake case.

Not yet implemented from the design: per-ECU mapping presets on disk (mapping and accumulators
are session-only), the windowed cross-correlation mode, and the wiki page.


### Knock Map Contract (src/analysis/tables/knock_map.rs)

The ninth tool (`ActiveTool::KnockMap`, Cmd+9) and the fourth table generator
(`GeneratorKind::KnockMap`). Design: `docs/plans/2026-12-16-knock-map.md` (K1-K6).

- **Events, not samples.** A counter rise is one event (its value is the rise; a fall is a reset).
  Without a counter, a run of retard above the threshold is one event at its peak. With both, the
  counter decides and the retard gives the worst value in the window after the event.
- **A family of channels is one channel.** The mapped name and every channel with the same name
  apart from its digits and the same unit (`Cyl1..6 Timing Cor`) are read together: rises summed,
  worst cylinder. The suggestion for MHD is `Cyl1 Timing Cor`, which never moves; the family is
  what finds the knock on cylinders 2-6.
- **Cells aggregate by `MeasureSpec::aggregate`**: `knocks` sums, `worst_retard` takes the maximum
  (`binning::Aggregate`, `TableGrid::build_with`). A sum or maximum has no spread: any non-empty
  cell is High, the confidence legend and *exclude low* are hidden, and the inspector, tooltip and
  export meta say events, not median / MAD / confidence. `CellStats::median` holds the cell value
  for every aggregate. A new measure with another key is a median, as before.
- **Not while starting or stopping** (`RejectReason::NotRunning`): the DynamicEFI example counts
  2,502 while it stalls, and all of it is rejected.
- **Per recording, masked.** The knock channels go through `mask_invalid` like RPM and load (a
  sentinel once read as 2,147,483,617° of retard). Rises, retard runs, the retard window and the
  start / stop test never cross a recording join or a time gap (`health::cut_at_gaps`, as the
  Health report cuts). A recording that begins with the engine running has no start in it, so a
  log that begins mid-pull keeps its first second. A retard adding timing counts as 0.
- `KnockRetard` vetoes `long term`: Haltech's `Knock Control Bank 1 Long Term Trim` is the learned
  trim, not the knock the ECU reacts to now.


### Fuel Correction Contract (src/analysis/tables/fuel_correction.rs)

The third table generator (`ActiveTool::FuelCorrection`, Cmd+6) suggests the fuel change per
cell that would have put measured lambda on target. Design:
`docs/plans/2026-12-12-fuel-correction.md` section 4 (PR B). It shares the table-generator
framework above (`TableAnalyzer`, accumulator, inspector, export).

- **Formula.** Per kept sample, `(λm(t + d) / λt(t)) × (1 + s·stft) × (1 + s·ltft)`, as a
  percent change. `d` is the session Lambda Delay cell when it is Medium/High, else
  `750 000 / rpm` ms clamped to 80-600 ms. Exact for tables whose delivered fuel is
  proportional to the value (VE, effective pulse width). **No target channel, no correction**:
  the correction measures are `NaN` and the report says so (a fixed target would read every rich
  boost cell as too rich).
- **Trim scale is detected, never guessed from the median.** Unit, then the p1-p99 range:
  percent-of-base (60-150, Speeduino `Gego`), percent (unit `%`, or a range crossing 0 within
  ±50), multiplier (0.6-1.5, median 0.8-1.2). Anything else is not folded and the report says
  why. A mapped channel whose name contains `total` (rusEFI `Fuel: Total correction`) is never
  folded: it multiplies in CLT/IAT corrections that stay applied after the table changes. An
  unmapped or `NaN` trim is 0 (`f64::max(NaN, x)` is `x`; a clamp on the raw value once turned
  "no trim" into −90 %). The clamp is on each multiplier *after* the sign (`1 + s·d ≥ 0.1`), so
  a large trim read with the other sign can never zero or flip the correction.
- **Trim sign: the controller's direction first.** Pearson r between the raw trim and
  `λm/λt − 1` over kept samples with a non-zero trim (at least 200); |r| ≥ 0.1 decides
  (`r > 0` = positive adds fuel). Only then the sign with the lower relative within-cell spread,
  and only by a 20 % margin; else positive adds fuel with a note. The spread test alone picked
  the wrong sign on the Haltech multi-log fixture, whose STFT sits pegged at −10 % in rich
  cells; the correlation there is r = +0.34 over 48k samples (Haltech: positive adds fuel). The
  user can override both scale and sign in the parameters.
- **Gates per sample, each with a hold-off** (`RunReport::sample_rejects` counts them by
  reason, shown as "22 % of running samples used; rejected: 61 % unsteady, ..."): engine running
  < 20 s, coolant < 70 °C (converted from the channel unit first: Haltech stores Kelvin, so a
  raw compare never fired on a cold engine), clutch, fuel cut (+1 s), limiter/launch cut (+0.5 s), ECU AE (+0.3 s;
  off when the mapped channel is a `derivative`; a channel idling at 90-110 is a Speeduino-style
  percentage; `prefer_channels` maps Haltech's `Transient Throttle Fuel Peak Synchronous Output`
  over the shared suggestion's `Transient Throttle Load Derivative`, in the UI and the tests), gear shift, TPS / MAP / target rate (+0.3 s), pulse width under 15 % of its
  running median, lambda invalid (outside 0.6-1.35), stale (no update for 2 × its interval) or
  flat for 2 s (sensor not ready), out of axis. MAP rate is relative to absolute MAP; a log whose
  MAP p5 is below −5 % of an atmosphere is gauge (Haltech) and gets one atmosphere added, in the
  channel's unit (kPa, psi or bar). The session Lambda Delay cell is looked up with that table's
  own load (its Y axis label, MAP or TPS), not this tool's.
- **Visits, not samples.** A visit is a run of consecutive kept samples in one cell; under
  0.3 s or 3 lambda updates it is a `TooShort` event. Each visit is one `TableEvent` whose values
  are medians over the visit, so one long cruise is one vote. On breakpoint (pasted) axes, data
  beyond the outer breakpoints clamps into the outer cells, so idle below the lowest RPM
  breakpoint counts toward the first column, as the ECU's lookup does.
- **Absolute confidence** (`binning::AbsoluteRule`, applied by `TableAccumulator::grid` to every
  measure from the correction measure and the dwell measure): Low under 3 visits, 2 s dwell or
  MAD over 3 %; High at 6 visits, 5 s and MAD ≤ 1.5 %; Medium between. A cell with no primary
  value (no target, so no correction) keeps the measure's own tier, so measured lambda never
  shows data under Empty. A new generator can opt in through `ConfidenceRule::absolute`.
- **Lean-out protection never clamps, it keeps.** `cell_flags`: |correction| > 15 %, removing
  fuel at a target richer than 0.90 λ, injector duty > 85 %, or fuel pressure more than 5 % below
  expected in any visit. A flagged, Low or empty cell keeps its pasted value in *Copy corrected
  table* unless *Include flagged cells* is on; Low and empty cells always keep it. Values are
  shown unclamped with a ⚠ on the heatmap and the reasons in the inspector. *Copy correction*
  obeys the same two controls (`fc::correction_tsv(.., ApplyOptions)`, 4.2.0): the multiplier is
  `1 + fraction × correction`, and a flagged cell is `1.000` unless *Include flagged cells* is
  on. Until 4.2.0 it ignored both, so a pasted multiplier table leaned out the cells the tool
  had flagged. The toast gives the count of flagged cells kept at 1.00.
- **The pasted fuel table is the axes.** *Paste fuel table* parses strictly (Pasted Table
  Contract), guesses the layout (`guess_load_across_top`: rows reach 2000+ and columns stay
  under 1000) and suggests the load-axis `AxisUnitMap` from the mapped load channel, again on a
  layout change, a MAP/TPS switch, a new load channel or a new file (`resuggest_fuel_load_map`;
  a stale gauge map on a TPS axis clamped every sample into one row); the run
  bins on the breakpoints. *Copy corrected table* renders through `PastedGrid::render`, so the
  copy is in the pasted layout, and refuses when the accumulator's axes no longer equal the
  pasted ones (a new paste, a layout or unit change) instead of resampling. *Copy correction*
  writes multipliers (1.05 = +5 %), highest load first. The fuel paste is session-only, on
  `TableGeneratorState::fuel`.
- **Role suggestions.** `LongTermTrim` vetoes `knock`, `ignition`, `spark`, `timing` and
  `correcting`: Haltech logs `Knock Control Bank 1 Long Term Trim` (ignition) and no fuel LTFT,
  and rusEFI `LTFT correcting` is a 0/1 flag. `tests/integration/fuel_correction_tests.rs`
  prints the mapping, the rejection breakdown and the table for the Haltech fixtures and the MLG
  fixtures (`--nocapture`); the MLG fixtures have no usable wideband (`Lambda` reads 0, or RPM
  never leaves 0), so they only prove the gates refuse cleanly.

---
paths:
  - 'src/histogram_templates.rs'
  - 'src/ui/histogram.rs'
  - 'src/ui/scatter_plot.rs'
  - 'src/analysis/scatter.rs'
  - 'src/analysis/tables/paste.rs'
  - 'src/ui/table_block.rs'
  - 'src/tune.rs'
  - 'src/ui/tune.rs'
---

### Histogram Template Contract (issue #154)

A saved histogram template (`src/histogram_templates.rs`) records the Histogram setup so it can
be applied to the next log. Design: `docs/plans/2026-12-13-histogram-templates.md` (D1-D8). UI:
Setup → Histogram → *Histogram templates* (the same `saved_library_section` widget as
*Plot layouts*, in `src/ui/tool_properties_panel.rs`).

- **What it holds:** X, Y and Z by raw channel name (with the `computed` flag, plot layouts D3),
  cell mode, grid preset and custom columns/rows, X and Y Data Range (raw channel units, as
  `HistogramConfig` stores them), minimum hits, sample filters (channel by name, min, max,
  enabled) and the formula filter (text and enabled).
- **The pasted table is never in a template** (D4): not the table, its operation, the comparison
  view, *Table axes* or the Y unit map. Apply keeps whatever is pasted. The table is the user's
  tune; a template that restored an old one would compare the log with the wrong table.
- **Resolution** is the plot-layout rule (`resolve_layout_channel` / `resolve_layout_computed`):
  exact, case-insensitive, then `pair_key`, against the tab's own file. An axis that does not
  resolve is left empty, a filter that does not resolve is dropped, and the toast names them.
  A Data Range that is not finite with min < max is not applied.
- **Apply writes every field above and clears the selected cell.** When Y changes and a table is
  pasted it calls `resuggest_y_unit_map`, as a Y pick does. No cache is cleared:
  `HistogramCacheKey` holds every binning input.
- **`histogram_templates.json`, through `JsonLibrary`** (list key `templates`, version 1), never a
  field of `plot_layouts.json` or `UserSettings`. `HistogramMode` (`average_z`, `hit_count`) and
  `HistogramGridSize` (`"16"`, `"32"`, `"64"`) serialize by those names; renaming a variant or its
  `serde` name breaks every saved file. A **new variant needs a format version bump**: an older
  build cannot parse an unknown enum value, fails the whole file and backs it up, while a higher
  `version` makes it load read-only instead. Capture saves only finite ranges and filter bounds
  (serde_json writes infinity as `null`, which then fails to load).
- In memory under `UltraLogApp::default()`, like plot layouts; only `new` loads the file.
- Save needs X and Y. Stored by name, so `remap_selections_after_computed_removed` does not touch
  templates.

### Pasted Table Contract (src/analysis/tables/paste.rs, src/ui/histogram.rs)

A table pasted into the Histogram (and, from 3.6.0, the Fuel Correction tool) is copied back
into ECU software, so it is parsed strictly. Design: `docs/plans/2026-12-12-fuel-correction.md`
(PR A, decision D1).

- **Refuse, never half-read.** `parse_table` errors on a ragged row, a non-numeric cell, a table
  without axes (first row and first column must be breakpoints; the corner cell empty or text,
  or the axis row one cell short), an axis not strictly ascending or descending, mixed `.` and
  `,` decimal marks, more than `MAX_BINS_PER_AXIS` breakpoints, or an axis that may use a
  thousands separator (`1,000` / `2.500`, no value using the mark: read as decimals it is 1, 2, 3
  and every sample clamps into the last cell). The old parser dropped bad
  cells (shifting the row left), read `0,95` as 95, and sorted a descending axis without
  reversing its rows.
- **The pasted layout is kept.** `PastedGrid::render` writes the axis text, corner, separators,
  decimal mark, unchanged cells' text, row order and line ending as pasted (a changed cell gets
  the table's largest decimal places, so `100` beside `99.5` is not rounded to whole numbers);
  `render(|_, _, v| v)` gives back the pasted text byte for byte (pinned by tests). Indices into
  a `PastedGrid` from outside are ascending bin indices; `pasted_index` maps them.
- **Breakpoint axes (D1):** `AxisSpec::from_breakpoints` centres one cell on each breakpoint
  (inner edges at midpoints) and sets `open_ends`, so data beyond the outer breakpoints counts
  toward the outer cells, as the ECU clamps its lookup. `AxisSpec::label_value` labels a bin by
  its breakpoint.
- **Gauge vs absolute pressure.** UltraLog shows Haltech `Manifold Pressure` as gauge kPa, while
  an ECU table axis may be absolute. `HistogramConfig::y_unit_map` (`AxisUnitMap`) maps the
  pasted Y breakpoints into the log's unit; a paste suggests a map when the breakpoints are all
  ≥ 0 and the channel's median is < 0 (or the reverse), and the controls warn when more than
  30 % of the log is outside either pasted axis (`fraction_outside`). A map is suggested only
  when it plainly improves coverage, so RPM rows (load across the top) never get one, and it is
  re-suggested on *Swap axes* and on a new Y channel.
- **Cell to Find (4.2.0, `src/ui/tool_starters.rs`).** A selected Histogram or Scatter Plot
  cell shows its X and Y ranges with units and *Show in log*: `cell_condition` builds a Find
  formula from `CellSide`s (the outer cell of a breakpoint axis or of an Auto range has one
  side only; the last cell of a custom range includes its upper edge; numbers are written
  in their shortest exact form, because a rounded edge lost the samples at a channel's
  minimum or maximum), and `show_cell_in_log` puts it in the
  tab's Find, switches to the Log Viewer and steps to the first place. A Find formula sees
  only the log's own channels, so the button is disabled with the reason for a computed
  channel. The formula it replaces goes to the undo slot (`UndoSnapshot::FindFormula`,
  marked by the tab's formula text). A Histogram cell's formula also holds the enabled
  sample filters (`histogram_filter_conditions`, inclusive limits as `bin_histogram` tests
  them; a filter on a computed channel disables the button with the reason) and the formula
  filter in brackets when it is on and valid (`histogram_cell_formula`, made on the click
  because it evaluates the filter). In Average Z mode a record with no Z is in no cell, so
  `Z == Z` joins the condition; a computed Z with a non-finite value (a lap channel)
  disables the button. `find_counts_the_records_a_histogram_cell_counted` compares the
  Find count with every cell's hit count. A new input of `bin_histogram` that drops records
  must join it, or *Show in log* shows places the cell did not count. One known difference:
  a formula filter whose value is infinite (`1 / RPM` at 0 RPM) drops the record in the
  view and keeps it in Find.
- **Starter buttons (4.2.0).** With no axes picked the Histogram and the Scatter Plot offer
  setups from `tool_roles` (RPM, MAP, lambda, ignition, found by `starter_views::find_roles`
  and kept in `StarterViewsState::roles`, dropped by `forget`). A button is drawn only when
  its channels resolve.
- **Comparison view.** The operation is one line, *Result = Histogram (op) Table*. A table
  from the tune's target sets Subtract. The three panels share one hover: the same cell is
  ringed in each and one box gives its three values (`mini_plot_rect` is the geometry of a
  panel; the draw and the hover both use it).
- **A sample filter's Min and Max start from the channel's own range**, and any filter
  change clears the selected cell. Data Range and filter fields show the channel's unit.
- **One binning path.** `UltraLogApp::histogram_bins` (axes from `histogram_axes`, filters,
  custom ranges) feeds the view's cache, both clipboard copies and the export sheet. It calls
  `histogram_bins_for(file, config, keep)`, which MCP `get_histogram` also calls with a temporary
  config; there an invalid formula is an error, in the view it filters nothing. On
  breakpoint axes the pasted table needs no resampling, and *Copy result* writes the pasted
  layout with a cell without log data (or under the minimum-hits filter) keeping its pasted
  value. The comparison view shows the same result the copy writes. A cell without log data, or
  a division by a zero cell, never has a result: it used to count as 0, so × and ÷ wrote 0 into
  the copied table.


### Tune File Contract (src/tune.rs, src/ui/tune.rs)

A TunerStudio tune gives the table tools their table without a paste. Design:
`docs/plans/2026-12-16-open-a-tune-file.md` (T1-T9, Q1-Q7).

- **The tune in the log comes first.** TunerStudio writes the whole `<msq>` into an MLG v2 info
  block; `Speeduino::parse_binary` reads it into `SpeeduinoMeta::tune`. It is the tune the ECU ran
  for every record. `LoadedFile::tune()` returns an opened `.msq` (`opened_tune`) before it. The
  Speeduino 2025 MLG and both rusEFI MLGs in `exampleLogs` carry one; `speeduino.mlg` does not.
- **Tables by constant name, never the `.ini`.** `specs()` lists fuel, target and ignition tables
  with their RPM and load axes for Speeduino, rusEFI and MegaSquirt; a name that is missing or
  whose size does not fit its axes leaves the table out. No other constant is guessed at. The base
  `.msq` in `not-a-log` says `Speeduino+202207` but has MegaSquirt names, so the family is the
  signature's only when its fuel table resolves.
- **A table goes through `parse_table`.** `Tune::table_text` writes it as TunerStudio shows it
  (RPM across, highest load first, numbers to the constant's `digits`; `.msq` row 0 is the lowest
  load), and `Tune::grid` parses that like a paste, so every paste check holds.
  `PastedGrid::tune_table` names the source. A copy of a tune table is values only
  (`render_values`, `corrected_table_as`), as TunerStudio's table editor pastes; *Copy with axes*
  stays. Q2 (what TunerStudio pastes) is not confirmed in TunerStudio yet.
- **The load is the tune's, and a mismatch is refused** (`TableLoad`, `ui::tune::load_refusal`):
  Speeduino `algorithm` / `ignAlgorithm`, rusEFI `fuelAlgorithm` and the `*OverrideMode`s,
  MegaSquirt `algorithm` / `IgnAlgorithm` (a second algorithm is a blend, `afrload` must be the
  primary load). Fuel Correction's MAP role also drives its gates, so it is never remapped to a
  fuel-load channel. The Speeduino 2025 tune has its ignition table over TPS.
- **Units are not trusted.** rusEFI writes `lambdaTable` in `afr`, axes can have no unit or the
  wrong one. An AFR target is offered a second time as λ through `Tune::stoich`: the tune's
  `stoich`, but always 14.7 for rusEFI, whose `lambdaTable` AFR is at 14.7 whatever
  `stoichRatioPrimary` says (12.5 in `rusefilog.mlg` would read its boost targets as λ 1.15).
- **A tune file starts with XML** (`looks_like_tune`). Never test for `<msq` alone: an MLG log
  with 42 fields or fewer has its embedded `<msq>` inside the first 4 KB.
- **Read only, session only.** Nothing writes a tune; nothing saves which one was opened. MCP
  `attach_tune` goes through `attach_tune_from`, the same read and checks as File → Open tune;
  `get_tune` / `get_tune_table` read `LoadedFile::tune()`.
  Closing the log drops it. A histogram template never names a tune table.
- **A dropped `.msq` never reaches the log loader**: `is_tune_file` (first 4 KB) splits it off in
  `accept_dropped_files`, so it fires no `file_load_failed`. Dropped with a log it waits in
  `pending_tunes` (one entry per log and tune pair) for that log's path only (attached at once
  when that log is already open), and is attached after the load toast so its own toast is seen.
  A tune dropped by itself while a log loads waits for the newest log dropped, not the tab in
  front. Several tunes in one drop (4.2.0): a tune goes to the log with the same file stem
  (case ignored, one tune per log per drop), looked for among the drop's logs (the tune's
  own folder first), then the logs that load or wait, then the open ones. Exactly one tune
  with no such log follows the old rule (the first log of the drop without a tune; alone,
  the loading log or the tab in front). Two or more are never guessed: they are named in a
  warning toast (`toast.tunes_not_attached`), shown at the end of the load batch
  (`report_tunes_not_attached`, beside `report_overview_batch`) so the load toasts do not
  push it out. A wrong tune is not a visible fault, so the attach toast names the tune
  file. A dropped log is never thrown
  away: until 4.2.0 a drop during a load, or within a short time of the last one, was ignored
  with no message. Files go into the load queue, and `start_loading_file`
  skips only a path that is loading now. `load_file_sync` and `identify_non_log` still refuse it as a log.
- Fuel Correction keeps the tune table's values (`FuelPaste::tune_values`); a run on a log whose
  tune holds a different table gets a warning (T6).

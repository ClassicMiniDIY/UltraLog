# Histogram templates (issue #154)

Status: approved 2026-12-13; implemented for 3.7.0.

## Problem

The reporter builds an AFR histogram (X = RPM, Y = MAP, Z = AFR, Average Z) and sets the X and
Y Data Range to the breakpoints of their engine's AFR target table, so the histogram reads like
that table. They tune in open loop and compare the histogram with the target table log by log.
Every log they open starts with a default histogram, so they set all of it again each time.

`HistogramConfig` lives on `Tab::histogram_state`, so it is per tab and session-only by design.
Plot layouts (issue #124, `docs/plans/2026-12-08-plot-layouts.md`) solved the same problem for
the Log Viewer. This change does the same for the Histogram and reuses the same rules.

## Decisions

- **D1 — Name.** *Histogram template*, the reporter's word. Plot layouts avoided "template"
  because the Log Viewer's Tool Properties panel also shows computed-channel templates; the
  Histogram's panel does not.
- **D2 — Storage.** A global library in `{config_dir}/histogram_templates.json`, written at once
  on every save or delete. Not `UserSettings` (same reasons as plot layouts D2). Not a new field
  in `plot_layouts.json`: a 3.6.x build that saves a layout would drop the unknown field and
  delete every histogram template.
- **D2a — Same file safety as plot layouts.** Backup of an unreadable file to `.json.bak`,
  BOM accepted, a newer format version loads read-only, `refresh()` before each change, temp
  file + `sync_all` + rename. The read/backup/write code in `src/layouts.rs` moves into a shared
  generic `JsonLibrary<T>` so both libraries use one tested implementation. The plot-layout
  JSON format does not change (the list key stays `layouts`).
  AS-BUILT: `src/json_library.rs`, `JsonLibrary<T: LibraryItem>`; plot layouts use it as
  `PlotLayoutLibrary`, unchanged on disk.
- **D3 — What a template holds.**
  - X, Y and Z channels **by name**, each with a `computed` flag (plot layouts D3).
  - Cell mode (Average Z / Hit Count).
  - Grid: the size preset and the custom columns and rows.
  - X and Y Data Range (the custom ranges, raw channel units, as `HistogramConfig` stores them).
  - Minimum hits.
  - Sample filters: channel by name, min, max, enabled.
  - The formula filter text and its enabled flag (it names channels already, so it needs no
    resolution).
- **D4 — Not in a template:** the pasted table, its operation, the comparison view, *Table
  axes* and the Y unit map. The pasted table is the user's tune, and it changes as they tune.
  A template that silently brings back last week's target table would compare the log with the
  wrong table. The selected cell is view state and is not saved either.
- **D5 — Name resolution** on apply, against the tab's own file, first hit wins: exact name,
  then case-insensitive, then `pair_key` (normalized display name when field normalization is
  on). This is plot layouts D4. A computed entry resolves only to a computed channel already
  applied to that file, by template name.
- **D6 — Apply replaces the histogram setup.** Every field in D3 is written. An axis or filter
  whose channel does not resolve is left empty (axis) or dropped (filter), and the toast names
  it. The fields in D4 are kept as they are, so a pasted table survives an apply. The selected
  cell is cleared. No cache needs clearing: `histogram_grid_cache` keys on every input.
- **D7 — Report.** The apply toast says how many channels matched and names up to five that the
  log does not have (plot layouts D7). *Delete* takes two clicks.
- **D8 — Save.** Saves the active tab's histogram setup under a name. A name that already exists
  is replaced in place. Saving with no X or Y channel is refused.

## Format

```json
{
  "version": 1,
  "templates": [
    {
      "name": "AFR target",
      "x": { "name": "RPM" },
      "y": { "name": "MAP" },
      "z": { "name": "AFR" },
      "mode": "average_z",
      "grid": "32",
      "custom_columns": 16,
      "custom_rows": 12,
      "x_range": [500.0, 7000.0],
      "y_range": [20.0, 200.0],
      "min_hits": 3,
      "sample_filters": [ { "channel": { "name": "TPS" }, "min": 5.0, "max": null, "enabled": true } ],
      "formula_filter": "CLT > 70"
    }
  ]
}
```

Unknown fields are ignored and missing ones default, so later versions can add fields
(for example the pasted table, if D4 changes) without breaking older files. A new `mode` or
`grid` value is not a field: an older build fails to parse it, so it needs a version bump.
Non-finite ranges and filter bounds are not saved (JSON has no infinity).

## UI

Tool Properties → Histogram, at the top above the axis pickers: a *Histogram templates* section with a
template picker, *Apply* and *Delete*, and a name field with *Save*. The same widgets and
behaviour as *Plot layouts*. Strings are added to all locale files under `histogram_templates.*`.

## Tests

- Library: round trip, corrupt file backed up, BOM, newer version read-only, refresh merges a
  second instance's save (the existing plot-layout tests move to the generic library and keep
  passing on the plot-layout file).
- Capture then apply on a second log with the same names restores every D3 field.
- Apply with a missing Y channel: Y empty, other fields applied, the name reported.
- Apply resolves case-insensitively and through normalization.
- Apply keeps a pasted table.
- Settings contract: the library is in memory under `UltraLogApp::default()` (tests never touch
  the user's file).

## Not in this change

- Applying a template automatically to new tabs (a "default template"). If the reporter still
  finds one click per log too many, that is the next step.
- MCP/IPC commands for templates.
- Saving the pasted table in a template (D4).

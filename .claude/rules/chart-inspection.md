---
paths:
  - 'src/range_stats.rs'
  - 'src/ui/range_stats.rs'
  - 'src/find.rs'
  - 'src/ui/find.rs'
  - 'src/markers.rs'
  - 'src/ui/markers.rs'
  - 'src/ui/review.rs'
  - 'src/ipc/setup.rs'
---

### Range Statistics Contract (src/range_stats.rs, src/ui/range_stats.rs)

Shift+drag on a plot (or *Range stats* beside the record counter) sets `Tab::stats_range`, and the
channel cards show Min / Mean / Max / Change for it. Design:
`docs/plans/2026-12-15-range-stats-and-formula-functions.md` (A1-A10).

- **Tab time, session-only.** Log B's samples are read at `t - offset_s`. Set it through
  `set_stats_range`, which orders and clamps the ends. `update_tab_time_range` clamps it again,
  and the assumed-time-unit switch drops it *before* that, because its ends are in the old unit.
- **The selection must not move the view.** `selecting_range` turns `allow_drag` off, and
  `note_plot_interaction` (the one place that marks a pan and pauses Follow, for both plot
  modes) skips while `range_drag` is set. *Select range* in the chart toolbar
  (`range_armed`) is a second way to start the same drag, without Shift. With Shift held a click
  clears the range and does not move the cursor. Escape does not clear it.
- **Full column, never the plotted points.** A column that is not one value per record, or has no
  finite sample in the range, shows an en dash, not 0.
- **Min and max are taken over converted samples, the mean over raw ones.** L/100km to mpg is a
  reciprocal: it swaps min and max, and a mean of mpg values is not the economy. The whole-log
  cards use the same code for that unit.

### Find by Condition (src/find.rs, src/ui/find.rs)

`Tab::find` holds a formula and the places (runs of records) where it is true. It uses
`evaluate_filter`, so the NaN rules of the Expression Filter Contract apply, and it searches log A
only. The result is stored as record numbers and **must be dropped when the formula or the time axis
changes** (`set_assumed_time_unit` does). Steps compare record numbers, not times, because some
logs (Emerald) repeat timestamps. A new search may stay where the cursor is; a step always moves.
The marks are joined below one pixel (`visible_spans`), so a noisy condition stays cheap to draw.
MCP `find_places` (4.1.0) runs the same `evaluate_filter` + `find::places` on any time range of a
file and never touches `Tab::find`.

### Markers Contract (src/markers.rs, src/ui/markers.rs)

Named points and ranges on a log, kept for the next time it opens. Design:
`docs/plans/2026-12-15-markers-and-notes.md` (M1-M11).

- **Found by content, not path.** `content_id` (size + FNV-1a 128 of both ends and 64 blocks between)
  names the file `{config_dir}/markers/<id>.json`. **Never change `content_id`**: every saved marker
  would be lost. A parser change does not touch it.
- **The record number is the position**, the time is the fallback. Times are stored as the parser read
  them (`parsed_time_scale` undoes an assumed-time-unit switch). `fit_to_log` uses the times only when
  the saved record count differs, and runs after every load **and every `refresh()`**.
- **All changes go through `UltraLogApp::change_markers`** (refresh, fit, change, sort, save). Markers
  are keyed in memory by content, not file index, so closing a file needs no remap.
- `JsonLibrary::header` keeps the other top-level fields of a library file and writes them back; a
  marker file has `log`, `log_id` and `records` there. An export is the same format, so any marker
  file can be imported. One from another log is placed by time, after the user agrees.
- **A failed save stays in memory** (`JsonLibrary::unsaved`): `refresh()` then keeps the list instead
  of reading the older file. `refresh()` also makes the library read-only when a newer UltraLog has
  written the file since it was loaded.
- eframe's auto-save (about 30 s) saves a note while it is typed, so Escape brings back the last
  saved text, not always the text from before the edit.
- The note field takes the focus **after** it is drawn, or the M that added the marker is typed into it.
- `UltraLogApp::default()` has no `markers_dir`, so tests never touch the user's markers.
- MCP `edit_marker` is refused while the GUI has that marker's note open (`marker_note_open`):
  the draft would overwrite it. *Mark all* and MCP `mark_places` share `mark_places`.
- Log B's markers show at `t + offset_s` with a `B` tag. *Add marker* always writes to log A.


### Review Bar Contract (4.2.0, src/ui/review.rs)

After *Show in the Log Viewer* from Health or Pulls, a bar above the chart toolbar names the
finding, gives "3 of 31", steps to the next and previous place and goes back to the tool.

- **The bar holds no list.** `UltraLogApp::review` is a `Review` (source tool, `load_id`, title,
  finding index, place, count). A step calls `show_finding_in_log` / `show_pull_in_log` again,
  which set the bar themselves, so the view, range and channels are the tool's own. A new tool
  with a *Show in the Log Viewer* sets `review` in that function and adds its arm to
  `review_step`.
- **It is dropped when what it counts is made again:** `refresh_health` (Health), `rescan_pulls`
  (Pulls), file removal and the time-unit switch call `drop_review_of`. A finding index or a pull
  number from the report before would point at another place.
- **Shown only in the Log Viewer on that log's tab** (`review_shown`). Escape closes it when
  nothing plays (the Escape that stops playback does not) and nothing else takes the key: a
  floating window, an open popup, *Select range*, *Start range here*, an Align-at-cursor pick or a
  widget that had the focus in the frame before (`focus_last_frame`; egui gives up the focus on
  Escape before the key handler runs). *Back* switches to the log's tab and
  the source tool; Health then shows the place the user stopped at (`HealthState::place`).
- MCP never sets it: both setters are GUI actions.

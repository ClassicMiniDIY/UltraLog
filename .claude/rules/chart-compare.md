---
paths:
  - 'src/ui/chart.rs'
  - 'src/ui/plot_style.rs'
  - 'src/ui/channels.rs'
  - 'src/same_scale.rs'
  - 'src/starter_views.rs'
  - 'src/ui/starter_views.rs'
  - 'src/layouts.rs'
  - 'src/json_library.rs'
  - 'src/ipc/views.rs'
---

### Follow Contract (4.2.0: Follow, linked time, chart toolbar; src/ui/chart.rs)

How the Log Viewer decides the time range a plot shows. Plan:
`docs/plans/2026-12-27-ux-release-plan.md` section 8.

- **One resolver.** `chart::resolve_view(&ViewInput)` gives the range for single and stacked
  plots. Until 4.2.0 each mode had a copy of the logic and they differed (scroll-to-zoom
  worked in one). Order: a requested range (`zoom_to_range`), a jump, Follow, then the plot's
  own or the tab's range kept inside the data, then scroll-to-zoom. A new way to move the
  view is a new field of `ViewInput`, never code in a plot closure.
- **`Tab::x_bounds` is the visible range.** Linked plots, the export (`chart_visible_range`),
  *Range stats* (`visible_plot_range`) and the toolbar's zoom buttons read it. With
  *Independent time* (`Tab::independent_time`, Plots section, stacked mode) each plot keeps
  its own range and `x_bounds` is the first open, non-empty plot's. `chart_last_x_bounds` (app
  level, by plot id) is only the downsample viewport and each plot's own last range; never
  read it for "what the user sees". `set_assumed_time_unit` resets `x_bounds`.
- **The initial 60 s view is a first-draw rule** (`ViewInput::first`: the tab has no
  `x_bounds` yet), not a flag that a later frame tests. `Tab::chart_interacted` is still set
  but no longer decides the view.
- **Plot ids are shared between tabs** (`plot_<area id>` in egui's memory), so on the first
  frame after a tab switch (`chart_fresh_tab`) every plot takes the tab's range, also one the
  pointer is on.
- **Follow** (`cursor_tracking`, the *Follow* button) moves the view only in a frame where
  the cursor is somewhere the view has not followed yet (`Tab::follow_seen`,
  `begin_follow_frame` / `end_follow_frame`). It keeps the width of the view and moves its
  centre. So a zoom changes the followed width, and a click on the chart, which moves the
  cursor, does not move the view (`follow_seen` is set after the click is handled).
- **A pan pauses Follow** (`Tab::follow_paused`): a drag on a plot, or a horizontal scroll
  over it when scroll-to-zoom is off. Only the plot's own response counts
  (`note_plot_interaction`), so a scroll over a side panel does nothing. A zoom does not
  pause. *Zoom to range*, *Show in the Log Viewer* (Pulls, Health) and a card's jump go
  through `zoom_to` / a jump. A requested range ranks above Follow in `resolve_view`, so the
  view goes where it was sent; `zoom_to` also pauses Follow so playback does not pull it back.
- **A range asked for during a frame is shown in the next.** `render_chart` takes
  `zoom_to_range` into `zoom_now` at its start, and the plots read `zoom_now`. The toolbar
  and a plot's menu run after a plot has drawn; when the field was taken at the end of the
  frame their request was thrown away. The Follow button works the same way
  (`follow_request`).
- **Playback never ends a pause.** A pause ends on a new Play, on any cursor move while not
  playing (scrub, step, Home/End, jump, MCP `set_cursor`) and on the Follow button, which
  also brings the view back to the cursor. So the user can pan away during playback and stay
  there. The frame that stops playback counts as playing (`was_playing`): the last tick
  moves the cursor before Space or the end of the log clears `is_playing`.
- **The follow window** (`view_window_seconds`, Settings → Chart) is the width a log opens at
  while Follow is on (`ViewInput::initial_seconds`) and the least width after a jump. Moving
  the slider sets the active tab's view to that width. After that Follow keeps whatever
  width the user zooms to.
- **A linked plot is "worked on" only by its own drag or by the pointer with no other drag**
  (`ViewInput::with_plot`): `contains_pointer` is true for a plot a drag from another plot
  crosses, and its old range then replaced the pan.
- **Drag and scroll are always allowed** on a plot; until 4.2.0 cursor tracking turned both
  off and *Zoom to range* was disabled while it was on.
- **Toolbar and menu.** `render_chart_toolbar`: *Select range* (`range_armed`: the next drag
  selects without Shift; Escape or the drag's end disarms), zoom out, zoom in, Fit, Follow.
  Right-click on a plot (`plot_context_menu`): Add marker here (log A's own record through
  `record_at`; disabled where log A has no data), Start / End range here (`range_anchor`
  holds its tab's id; Escape or the time-unit switch drops it), Zoom to range, Frequency,
  Fit log. The toolbar sits above the plots, so a test that clicks at a
  y in the plot adds `chart_top - rect.top()`.


### Log Compare Contract (issue #98, 4.0 item 11)

A tab can overlay up to two more logs: `Tab::others: Vec<CompareLog>` (file, offset, `LogRole`
B or C; the tab's own file is log **A**), `Tab::align` (the pending Align-at-cursor pick, with its
file) and `Tab::list_file` (the A | B | C list switch). Designs: `docs/plans/2026-10-25-log-compare.md`
(D1-D5, R1-R4) and `docs/plans/2026-12-16-compare-more-logs.md`. Session-only; not in `UserSettings`.

- **Letters are stable.** `next_role` gives the lowest free letter; removing B keeps C as C, and
  the next log added is B. `MAX_COMPARE_LOGS` (2) is the cap; an open over the cap toasts
  (`compare.full`) and the file stays in its own tab. `pending_compare` keeps one request per
  open, so a tab may wait for two files.
- **One time axis.** Tab time is log A's time. A compared log's sample at file time `t` is drawn
  at `t + offset_s` (`Tab::time_offset(file)`). Values at the cursor come from
  `UltraLogApp::record_at` (nearest sample, **`None` outside that log's span**, R4) for every file.
  The tab's `cursor_record` is a record of log A only; arrow keys step it with `state::arrow_step`.
  Each log has its own offset and its own Align at cursor (`start_alignment(tab, file)`; the pick
  stores the cursor time). A pick is cancelled on a tab or tool switch. `Tab::time_range` is the
  union of A and every shifted log (`update_tab_time_range`, which also clamps the cursor); call
  it after any compare or offset change (`set_compare_file`, `add_compare_file`,
  `remove_compare_file`, `set_compare_offset` do).
- **Groups are colour slots.** A group is the log channels with the same `color_index`, at most
  one per log (`Tab::group_mates`, `group_roles`). `insert_channel` joins a channel to a group of
  the same `pair_key` (normalized display name, case-insensitive) that has no member from its log
  (`group_without`); a log-A channel then fills the group from every compared log (`fill_group`).
  Computed channels are never grouped (R3). A group counts as **one** against `MAX_CHANNELS` /
  `MAX_CHANNELS_PER_PLOT` (`Tab::channel_units`, `plot_has_capacity`, R2); with two compared logs
  the total cap counts series (`total_cap_units`), because three lines per slot is the cost.
- **A group shares one y range** (R1): `UltraLogApp::pair_y_range` on screen and the same union
  in `export_scales`. Otherwise every channel is scaled to its own 0..1 and two pulls with
  different peaks look identical.
- **The stroke shows the log, the colour shows the channel**: `theme::compare_series(.., role)`,
  A solid, B dashed, C dotted (`role_stroke`). Slots past the palette repeat colours without a
  stroke change; the letter in the legend, direct labels and cards tells them apart.
- **The downsample cache holds raw file-time points.** `compute_viewport_points` applies the
  offset and the y scale to the copy it returns. Never store shifted or normalized points in
  `downsample_cache`.
- **Every file-index consumer must accept every compared log or refuse it on purpose.** The add
  guards use `Tab::accepts_file`; the track map's "Color by" takes log A only; scatter, histogram
  and table generators read log A. Health shows a report per log in letter order; markers and
  the laps reference list cover every compared log (the laps of the others are cached on the
  line, splits and the compared logs' load_ids, `LapsState::others_cache`).
- **Plot areas and the active plot (4.2.0).** Single mode keeps the plot areas: the switch to
  single is refused when the tab has more than `MAX_CHANNELS` units (it used to merge every
  plot into the first and delete the rest). A channel added in single mode is in **no** area;
  `Tab::place_unplaced_channels` puts it in its group's plot, else the first plot with room,
  else a new plot, on the switch to stacked and at the start of every stacked draw (a layout,
  Undo or MCP can make a tab stacked without the switch). So code that reads
  `plot_areas[..].channel_indices` in single mode must not expect every channel there. A
  channel clicked in the Channels panel goes to `Tab::active_plot` (set by a click on a plot
  or its name) through `add_channel_from_list`; `add_channel` keeps "first plot with room"
  because MCP `select_channel` calls it. A card's Colour pick (`set_channel_colour`) moves
  the whole group to the slot and swaps with a slot in use, so two groups never share one.
- **Removal is index-shifting, in every tab.** `remove_file` calls `Tab::remap_after_file_removed`
  on **all** tabs (which calls `remove_other` for a closed compared log, and shifts `others`,
  `align` and `list_file`), and every removal of a selected channel goes through
  `Tab::remove_selected_channel`. A stale index renders another file's channel with no error.
- **Exports** use the tab range, slice each log in its own time and shift it, stroke it by
  `SeriesModel::log`, tag the legend with the letter and add one meta line per log (file and
  offset).
- **MCP/IPC:** `compare_logs` (4.1.0, `src/ipc/views.rs`) adds, removes and offsets a compared log
  through `add_compare_file` / `remove_compare_file` / `set_compare_offset` on the file's own tab;
  `get_state` lists each tab's compared logs. `get_cursor_values` reads every file through `record_at`.
  `deselect_all_channels` keeps the compared logs. Tests written for two logs use the
  `cfg(test)` helpers `Tab::compare_file`, `Tab::partner`, `set_b_offset` and `start_b_alignment`.


### Starter Views and Same Scale Contract (src/starter_views.rs, src/same_scale.rs)

The empty chart and the Channels panel offer ready-made stacked views (Overview, Fuel, Boost,
Ignition and knock, Temperatures and pressures, Track). Design:
`docs/plans/2026-12-16-starter-views.md` (S1-S7, C1-C6, V1-V6).

- **A log the user opens starts on Overview (4.2.0).** `check_loading_complete` applies the
  Overview view to a new tab when `open_with` is `Overview`, the load's `LoadOrigin` is `Gui`
  and the log has that view; a load asked through MCP or as a compare log gets nothing (MCP
  callers set their own view, and a test asserts no channel is selected). One log: a toast
  with Undo, unless the tab changed between the apply and the end of the batch (its
  `tab_mark` is kept with the batch). Several in one batch: one toast and no Undo
  (`report_overview_batch`).
  `OpenWith` has `#[serde(other)]` on `Empty`, so a value from a newer build does not reset
  the settings file.
- **Views name roles, a view is applied as a plot layout.** `find_views` returns raw channel
  names; `apply_starter_view` builds a `PlotLayout` and calls `apply_plot_layout`, so log B,
  pairs and caps behave as for a saved layout. Views are not saved anywhere.
- **Only the best name (C2).** A role takes the top-scoring name that is not constant, never a
  weaker one: when the real channel is missing or still, the next name in the list was wrong in
  real logs (a calibration resistance as lambda). Health may take a weaker name, because it tests
  values; the two can differ. A lambda target needs a score above 40 (the word `target` alone
  matched throttle targets). Health picks count, an empty pick is "none".
- **Cache:** `StarterViewsState::views` by `load_id`, dropped by `refresh_health` (picks, field
  names), the time-unit switch and file removal. A new input to `find_views` must drop it too.
- **Same scale is the fix for a wrong order, not a style.** The chart scales each channel to its
  own range, which drew the Haltech target above the measured lambda in 34 % of records.
  `PlotArea::same_scale` (stacked) and `Tab::single_same_scale` (single mode, its own switch)
  turn on one range per **display** unit within a plot, converting each point first (AFR and λ
  meet in λ; a lambda channel without a usable unit is read by name, then values). The shared
  lambda range is cut to 0.6-1.6 λ and lines are clamped to the plot. Off, every point is as
  before. The chart (`plot_scales`) and the export (`export_scales`, grouped by plot because the
  export draws one chart) both call `same_scale::scales`; change one and you change both.
- **`plot_layouts.json` is version 2** (`LayoutPlot::same_scale`). Older builds read it
  read-only. Version 1 files still load.
- **Health's *Show in the Log Viewer*** puts a value and its target in a new plot with the
  switch on (stacked). When one of them is already in a plot, the other joins that plot and the
  switch goes on there (`add_channels_beside`), because two plots would give two ranges; only
  channels that share a display unit with another in that plot change scale
  (`show_range_in_log(.., same_scale)`).


### Plot Layout Contract (issue #124)

A saved plot layout (`src/layouts.rs`, applied by `UltraLogApp::apply_plot_layout` in
`src/app.rs`) records the Log Viewer's plot mode, plot areas (name, pixel height, collapsed) and
channels. Design: `docs/plans/2026-12-08-plot-layouts.md` (decisions D1-D8). UI: Channels panel
→ Log Viewer → *Plot layouts*.

- **Channels are stored by raw name, never by index.** A layout is applied to other logs.
  Resolution against the tab's own file (log A): exact name, then case-insensitive, then
  `pair_key` (normalized display name when field normalization is on) — the rule log compare
  uses. Do not store normalized names: the user may turn normalization off.
- **Its own file, not `UserSettings`.** `{config_dir}/plot_layouts.json`, written at once on every
  save or delete: a per-process temp file, `sync_all`, then a rename, so neither a crash nor a
  power loss truncates it. Since 3.7.0 the file handling (this rule and the next) is the generic
  `JsonLibrary<T>` in `src/json_library.rs`, shared with histogram templates;
  `PlotLayoutLibrary = JsonLibrary<PlotLayout>`. The format did not change: list key `layouts`,
  version 1. A new library kind implements `LibraryItem` and gets its own file and list key;
  never add a field to an existing library file, because an older build that saves it drops the
  unknown field.
- **Never write over layouts the app could not read.** A file that exists but does not read
  (I/O error, not UTF-8, bad JSON) is copied to `plot_layouts.json.bak` and the startup toast
  names the copy; if the copy fails too, `save` refuses. A leading UTF-8 BOM is accepted. A file
  with `version` above `CURRENT_VERSION` loads but `save` refuses, because serde would drop the
  newer fields. Save and delete call `refresh()` first, so a second running UltraLog's save is
  merged, not lost.
- **`UltraLogApp::default()` keeps the library in memory** (no path, `save` is a no-op); only
  `UltraLogApp::new` loads the file. Tests build the app through `default()`, so they never read
  or write the user's layouts. Keep it that way if the field moves.
- **Apply replaces the tab's view** through `Tab::remove_selected_channel` (so the track-map
  colour slot and plot indices stay right), rebuilds `plot_areas` with ids `0..n` and
  `next_plot_area_id = n`, and adds log channels through `insert_channel`, so log-B partners and
  the unit caps (R2) behave exactly as for a hand-picked channel. Log B stays chosen. Capture
  stores log-A channels only.
- **Computed channels** are stored with `computed: true` and resolve only to a computed channel
  already applied to that file (by template name). Applying a layout never creates one.
- No cache needs clearing on apply: the downsample, min/max and scatter caches key on file and
  channel index, which a layout does not change.

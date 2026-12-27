# UX release: implementation plan

Date: 2026-12-27. Reviewed against the code the same day (15 corrections applied). Source: `docs/plans/2026-12-27-ux-audit.md` (finding IDs A1.., B1.., D1.. come
from there; its section 8 holds the eight decisions this plan follows).

## 1. Shape of the release

- **One release.** Branch `release/4.2.0` off `main`. Each PR below goes into that branch, as for
  3.6.0. One final PR `release/4.2.0` → `main` carries the version bump and the release notes.
- **Version 4.2.0.** No file format, MCP tool or settings field is removed or renamed. If the
  release is to be announced as a redesign, 5.0.0 is the alternative; nothing in the plan
  depends on the number.
- **No function is removed.** Each PR description lists the controls it moves, with old and new
  place. That list becomes the "what moved" note (PR I).
- **Order rule:** shared parts first (PR A, B, C, D), then the screens that use them (PR E to H).
  PR A is independent and merges first.

| PR | Title | Audit IDs | Depends on | Size |
|---|---|---|---|---|
| A | Trust fixes | D1-D16 | none | 4-5 days |
| B | Feedback and safety | E1-E3, E5, E6, F2-F4, F6-F8 | none | 4-5 days |
| C | Shared parts | G1-G3, A1, A3-A5 | B | 7-8 days |
| D | Shell and navigation | C1-C5, D-5, D-6, B4 | B | 4-5 days |
| E | Log Viewer | B1, B8, D-1 to D-4, D-7 to D-9, F1, F5, G6, H6, Q2 | B, C, D | 7-9 days |
| F | Grid and table tools | A2, B2, B6, E4, G4, G7, H1-H3, H5 | B, C, D | 6-7 days |
| G | Pulls, Health, Map, Laps | A2, B3, B7, D-10, D-11, F6, F9, G5, H1, H4, H5, H7, H8 | B, C, D, E | 6-7 days |
| H | Editors and Analysis window | B5, G8, G9 | C, E | 4 days |
| I | Language sweep, "what moved", release | C6, docs, wiki, notes | all | 3 days |

Total: about 46 to 54 working days of implementation. PR E and F can run in parallel after D.
PR G and H follow E (G needs the Log Viewer's review bar host and Follow; H adds rows and a menu
to the channel list that E rebuilds).

## 2. Rules for every PR

1. **Contracts in `CLAUDE.md` hold.** The ones this work touches most:
   - `ActiveTool::ALL` order and Cmd+1..9 do not change. Grouping is display only.
   - Channel-indexed state must be dropped or remapped on file removal and computed-channel
     removal. This now includes the undo slot (PR B).
   - A new persisted preference goes in three places (`UserSettings`, `UltraLogApp::new`,
     `eframe::App::save`), with a default equal to the in-app default.
   - MCP read tools change nothing on screen. A GUI function that gains a toast, an undo entry or
     a screen change is split so that MCP calls the core only.
   - No hard-coded colour, size or radius; components from `src/ui/components/`; Phosphor icons;
     no emoji.
   - A number field that the caller clamps or refuses uses `components::number_field`.
2. **Text.** Every new string goes in `i18n/en.yaml` and the 14 other locales in the same PR
   (the `i18n-translator` agent). Casing and units follow `design/design-system/README.md`
   ("Voice and copy"). Errors say what happened, then what to do.
3. **Tests.** Behaviour is tested through `UltraLogApp::default()` on `exampleLogs/`, as the MCP
   handler tests do. Each defect in PR A gets a test that fails before the fix.
4. **Visual check.** Each PR is run as a dev copy beside the installed app and its changed
   screens are captured. PR A adds an `ULTRALOG_IPC_PORT` environment override in
   `IpcServer::start_with_repaint` (default unchanged) so that this needs no source edit.
5. **Review.** A Code Reviewer pass (Opus) before each PR opens. `cargo fmt --all -- --check`,
   `cargo clippy -- -D warnings`, `cargo test`, the colour gate and the contrast check pass.
6. **`CLAUDE.md`.** Each PR adds its new contract (listed per PR below).

## 3. New shared state

| Item | Where | Persisted | PR |
|---|---|---|---|
| Toast queue: `VecDeque<Toast>`; a `Toast` has message, type, optional action (Undo, Copy details, Open panel), `sticky` | `src/state.rs`, `src/ui/toast.rs` | no | B |
| `PendingUndo`: one slot, an enum of snapshots (tab view, plot area, computed template, name mappings, splits, table accumulator). A tab snapshot is keyed by `Tab::id` | `src/state.rs`, `src/app.rs` | no | B |
| Failed loads: `Vec<FailedLoad>` (name, reason, path) | `src/state.rs`, Files panel | no | B |
| `components::notice_inline`, `components::confirm_button` (two-step) | `src/ui/components/` | no | A |
| `components::disabled_reason` | `src/ui/components/` | no | B |
| `tile_notice_seen: Vec<String>` (provider ids); the old `tile_privacy_notice_seen` bool is still read and counts for the provider then selected | `UserSettings` | yes | A |
| `components::channel_picker` (search, suggested first, unit, raw name). A new component: it works on channel indices (log and computed) and has no match limit. `pulls.rs:2490` works on names and stops at 200 matches, so it is replaced, not extended | `src/ui/components/` | no | C |
| `components::copy_menu`, `ui::ecu_table` block | `src/ui/components/`, new `src/ui/ecu_table.rs` | no | C |
| `ui::empty_state` | new `src/ui/empty_state.rs` | no | C |
| `recent_files: Vec<PathBuf>` (10) | `UserSettings` | yes | C |
| `open_sections: BTreeSet<String>` (side-panel sections left open) | `UserSettings` | yes | D |
| `view_window_seconds` (exists, not saved today) | `UserSettings` | yes | D |
| `open_with: OpenWith` (`Overview` default, `Empty`) | `UserSettings` | yes | E |
| `LoadOrigin` (`Gui`, `Mcp`, `Compare`) carried with each entry of `loading_path` and `pending_loads` | `src/app.rs` | no | E |
| `Tab::follow_paused: bool`, `Tab::active_plot: Option<u64>` | `src/state.rs` | no | E |
| `Tab::x_bounds: Option<[f64; 2]>` (the one source for linked plots, export and range statistics), `Tab::independent_time: bool` | `src/state.rs` | no | E |
| `closed_tab: Option<Tab>` (one, for Reopen closed tab) | `src/app.rs` | no | E |
| `favourite_channels: BTreeSet<String>` (raw names) | `UserSettings` | yes | E |
| `compact_cards: bool` (default true) | `UserSettings` | yes | E |
| `moved_note_seen: String` (version) | `UserSettings` | yes | I |

`cursor_tracking` keeps its name and its saved value. Its meaning changes in PR E (section 8).

## 4. PR A: trust fixes

One commit per defect, each with its test. No design change.

| ID | Change | Test |
|---|---|---|
| D1 | With a table present, a new active log keeps the accumulator's axes **only when** its load kind (MAP or TPS), channel unit and gauge/absolute reference equal those of the table; then the button is *Add*. In any other case, and after an axis edit, the button is *Start new table*, with the reason and the logs it drops. Never bin a log on axes in another unit. | Run log 1, switch to a like log, run: both are in the accumulator. A log with another load unit is refused with the reason |
| D2 | *Copy correction* applies *Apply %* and *Include flagged cells*; toast states the count of flagged cells kept at 1.00 | Flagged cell copies as 1.00 by default |
| D3 | One `add_computed_to_chart` path: plot choice and caps as `insert_channel`; used by the manager, the Analysis window and the lap delta | Stacked mode: the channel is in a plot area |
| D4 | Columns and Rows resolve separately | Columns 20, Rows 0 → 20 × preset |
| D5 | The jump request is cleared after all plots have read it | Two plots get the same bounds |
| D6 | Cmd+E above the selected-channel check. Playback keys (Space, arrows, Home/End) need a tab **and a visible timeline** (`show_timeline`), not a selected channel; Space must not start playback in a tool that shows none | Key handling per tool |
| D7 | `export_availability() -> Result<(), Reason>` used by menu, panel and Cmd+E | Health, Histogram without axes, Log Viewer |
| D8 | Drops go to the load queue; both early returns removed. `pending_tune` becomes a list keyed by log path, so a second tune dropped during a load does not replace the first | Two drops in 1 s both load; two log + tune pairs both attach |
| D9 | A manual check always reports | Startup checks off → "up to date" toast |
| D10 | Track name per log; *Replace "X"* through a two-step button when the name exists. A saved-tracks list in the Laps window with Rename and Delete (two-step) | Second log does not inherit the name |
| D11 | Tiles fetch only after the notice is confirmed (inline, once per provider) | No fetch request before confirm |
| D12 | *Show delta* at the cap: toast with the reason; the button does not change | 10 channels plotted |
| D13 | Histogram copies use the table tools' `copy_text`; disabled without a grid | Failure path returns an error toast |
| D14 | `on_disabled_hover_text` in the Analysis window | none (visual) |
| D15 | Quick Create asks for the channel, then opens the editor with it filled in | Template text has no `{channel}` |
| D16 | Two wrong texts in Pulls | none (text) |

Also: the `ULTRALOG_IPC_PORT` override (rule 4; the MCP HTTP port stays 52453, so a second copy
has IPC but no MCP endpoint). PR A adds `confirm_button` and `notice_inline`, because D10 and D11
need them; PR B then uses them.

`CLAUDE.md`: Table Generators (axes are kept while a table exists); Export Contract
(`export_availability` is the one rule).

## 5. PR B: feedback and safety

- **E1 Toasts.** A queue, newest at the bottom, at most three shown. Time = 3 s + 40 ms per
  character, at most 10 s. `Error` toasts are sticky until dismissed or replaced by the next of the same source; a toast
  with an action lasts 10 s. A toast without an action stays non-interactable (it
  must not take Esc or clicks: the current rule); a toast with an action is an interactable
  `Area` limited to its own rectangle and stays at `Order::Tooltip` (`finish_window` compares
  layers of the window's own order only, so Esc handling is not affected).
- **E2 Failed loads** stay as cards at the top of the Files panel: name, reason, *Retry*, *Copy
  details*, *Report issue* (opens the GitHub new-issue page; no file data in the URL), *Dismiss*.
  `file_load_failed` analytics is unchanged.
- **E3 Inline notices.** `notice_inline` under the control that failed, kept until the next
  attempt: paste errors (Histogram, Fuel Correction), with a three-line example of the layout.
  A good paste says "12 × 16 table pasted. Pick X and Y to compare."
- **E5 Disabled reasons.** `disabled_reason(ui, enabled, reason, widget)` for Run, Save, Zoom to
  range, Export, Copy.
- **E6 Caps.** "This plot holds 10 channels. Remove one, or use stacked plots for up to 60." with
  a *Use stacked plots* action. Computed channels use the stacked limit.
- **Undo (F2, F3, F7).** One slot. `set_undo(label, snapshot)` shows a toast "Plot removed ·
  Undo" (10 s, not sticky). Undo restores the snapshot, so edits made after the action are lost;
  to keep that rare and visible, the slot is cleared by **any later edit of the same object**
  (a channel added or removed in that tab, a plot change), and the toast then loses its button.
  It is also cleared by: the next undoable action, file removal, computed-channel removal, the
  time-unit switch, removal of a compared log from that tab, and the close of that tab (snapshots
  hold channel indices and times). A toast whose slot was replaced loses its action, so no Undo
  button is ever dead. Cmd+Z triggers the slot when no text field has focus. Used for: plot
  trash, apply starter view, apply layout, delete computed template, reset name mappings.
- **Two-step confirm (F4, F6, F8).** `confirm_button` (first click arms for 3 s and changes the
  label, second click acts), as saved templates do today: table *Reset*, sector count change
  after a moved split, delete car (the armed label names the logs that use it).

`CLAUDE.md`: a new "Feedback Contract" (toast rules, where a persistent error lives, the undo
slot and its clear sites).

## 6. PR C: shared parts

- **G1 Channel picker.** A popup with a search field (focused on open), groups *Suggested*
  (from `suggest_mapping` or the tool's own candidates) and *All channels*, unit on the right,
  raw name in the tooltip when normalization renamed it, "No channel matches 'x'", arrows and
  Enter. The closed button shows the full name in a tooltip when it is cut. Replaces every
  `ComboBox` of channels in Histogram, Scatter, table tools, Pulls, Health, lap overlay,
  Frequency and the Track Map colour list. Computed channels are marked with ƒ where the tool
  accepts them.
- **G2 Copy menu.** One *Copy* button with a menu; each row has a title and one line that says
  what is copied and where it is pasted. Histogram: *Table*, *Result*. Table tools: *Values*,
  *With axes*, *Correction (multipliers)*, *Corrected table*. Fuel Correction's *Apply %* and
  *Include flagged cells* sit inside the menu above the two rows they affect.
- **G3 ECU table block.** One block for *Paste*, *From tune*, layout (*Load across the top*,
  one name in both tools), unit map, source line and *Clear*; used by Histogram, Fuel Correction
  and Knock Map. Parsing and rendering do not change (Pasted Table Contract).
- **A1 Empty state.** `empty_state::no_file(tool)`: drop target, *Select a file*, recent files,
  supported ECU names, one line on the tool. `empty_state::needs_setup(tool, steps)`: used by
  PR E to G.
- **A3 Recent files.** File → Open recent (with *Clear*), and the list in the empty state. A
  missing file is shown greyed with *Remove*. Paths never go to analytics.
- **A4 Drop overlay.** Window-wide "Drop to open" while a file is dragged over the window.
- **A5 Loading status.** A loading tab in the tab bar with "2 of 4".

`CLAUDE.md`: Settings Persistence (new field); a "Shared Components" note (which picker, copy
menu and table block to use; do not add a channel `ComboBox`).

## 7. PR D: shell and navigation

- **C1 Tool row.** `ActiveTool::group() -> ToolGroup` (`View`, `Check`, `Tune`). The row draws
  the tools in group order with a group label and a separator:

  ```
  VIEW  Log Viewer · Scatter Plot · Histogram  |  CHECK  Health · Pulls  |  TUNE  Fuel Correction · Knock Map · Lambda Delay · Accel Enrichment
  ```

  Each tab has a tooltip: one line and the shortcut. When the row does not fit, each group
  becomes one menu button that shows the active tool's name. The View menu lists the tools under
  the same three headings. Shortcuts keep the `ALL` order, so Cmd+4 is still Lambda Delay; the
  tooltip is where the user learns it.
- **C2 Names.** Rail and header: "Channels" in the Log Viewer, "Setup" elsewhere; "Analyze" for
  the third panel with its own icon. Every help text that says "Tool Properties" changes
  (15 locales). Rail icons get tooltips with the shortcut.
- **C3** Messages that name the panel get an *Open setup* button (`open_panel(section)`).
- **C4** "Track Map" as the panel title while it holds one widget; View → Track Map (disabled
  with a reason when the log has no GPS).
- **C5** The file tab bar is drawn in every tool. Playback pauses on a switch to a tool without
  a timeline.
- **D-5 Shortcuts.** Menu items show `shortcut_text` per platform. Transport tooltips name their
  keys ("Play · Space"). New Edit menu: Undo, Find,
  Find next, Find previous, Add marker. Help → Keyboard shortcuts (also `?`): one window, grouped
  as the menus are, including the mouse gestures.
- **D-6 Laps doors.** View → Laps, an entry in Analyze, and a file-card line ("8 laps · best
  1:42.318 · fits Track X") that opens the window. The line is computed when the log's laps are
  first needed, not on load, unless the track is already cached. With no GPS channels found, the
  window shows latitude and longitude pickers.
- **B4 Settings.** New order and section names (Units, Chart, Appearance, Accessibility,
  Channel names, Logs, Updates, Language), first two open, a filter box, `view_window_seconds`
  saved.
- **Side-panel sections.** `components::section(id, title, summary)`: a collapsing header whose
  closed state shows the summary; open ids are saved in `open_sections`. Used here for Settings
  and by PR E to G.

`CLAUDE.md`: UI Modules (names, groups), Keyboard Shortcuts, Settings Persistence.

## 8. PR E: Log Viewer

**Side panel (B1, G6).** New order:

```
Channels                                  ← panel title
[ Search channels…                    × ]
Selected 6 of 60 · 114 channels
▾ Plot 1 · Engine (2)        ← stacked mode: the plots, the active one highlighted
▾ With data (89)             ← category groups when the spec gives them
    ☐ AFR                 AFR
    ☐ Coolant Temp         °C
▸ Empty (25)
──────────────────────────────
▸ Plots            Stacked · 4 plots · Same scale on
▸ Starter views    Overview applied
▸ Find             off
▸ Markers          3
▸ Plot layouts     2 saved
▸ Compare          B: Log1120.csv
▸ Computed channels 1 on this log
```

The channel list takes the height that is left; the sections below it are pinned at the bottom
of the panel and scroll only when several are open. Search opens closed groups, Enter adds the
first hit. Cmd+F opens Find; under its field each referenced
channel's log unit is listed (H5), and "Searches log A" while comparing. Favourites (a star on a row; favourites group first) are saved by
channel name in `UserSettings`.

**First screen (Q2).** A log that opens in a new tab gets the Overview starter view when
`open_with == Overview` and the tab has no channels. The toast "Overview: 6 channels · Undo"
uses the undo slot. Not applied when: the log has no Overview (the empty state shows the starter buttons, as
today), or the load did not come from the GUI. GUI, MCP and compare loads all go through
`start_loading_file` and the tab is made in the shared `check_loading_complete`
(`src/app.rs:1040-1110`), and the queue holds bare paths today. So each queued load carries a
`LoadOrigin`, and Overview is applied only for `Gui`. MCP callers set their own view; a test
through `handle_load_file` plus `check_loading_complete` asserts no channel is selected. In a
multi-file drop each log gets Overview, but only one toast is shown ("Overview applied to 5
logs"), with no Undo for the batch.
Settings → Logs → "Open a log with: Overview | Empty chart".

**Follow (Q3, D-3).** `cursor_tracking` on means: the view follows the cursor while it moves by
playback, the scrubber, arrow keys, Home/End, a jump (Find, marker, min/max) or MCP
`set_cursor`. Rules:

- A drag or a scroll-pan **on the chart** sets `Tab::follow_paused`. The check uses the plot's
  own response, not the global `smooth_scroll_delta` / `zoom_delta` that `chart.rs:307-315` and
  `:660-667` read today, so a scroll over a side panel does not pause it.
- A zoom does not pause. As today (`chart.rs:66-100`), a zoom while following changes the width
  of the followed window.
- **Playback ticks never clear a pause.** A pause is cleared by: the Follow toggle, a new Play,
  a scrub, a step, a jump. So a user can pan away during playback and stay there.
- Follow keeps the current view width; it only moves the centre. `current_view_window` starts at
  the initial 60 s view, so the first Play does not change the zoom.
- A click on the chart moves the cursor and does not move the view.
- Drag and scroll panning are always allowed.
- *Zoom to range* is enabled while following (`range_stats.rs:272` disables it today), and
  *Show in the Log Viewer* from Pulls and Health always zooms (`pulls.rs:1205` skips it today).
  Each of them pauses Follow.

A *Follow* toggle sits in the chart toolbar and shows the paused state. A saved
`cursor_tracking` value is kept; only the behaviour behind it changes, and the release notes
say so.

**Linked time (D-4).** Stacked plots share `Tab::x_bounds`, and it becomes the one source of
the visible range. Today the readers disagree: the export reads key `0` of the app-level
`chart_last_x_bounds` (`src/ui/export.rs:271`), which is stale after plot 0 is deleted and is
shared between tabs; range statistics use the first open, non-empty plot
(`range_stats.rs:140-155`). Both move to `Tab::x_bounds`. With *Independent time* on (per tab,
in the Plots section), `Tab::x_bounds` is the first open plot's range. `set_assumed_time_unit`
resets it.

**Chart toolbar (D-1) and menu (D-2).** One row above the plots, right-aligned:

```
[ Select range ] [ − ] [ + ] [ Fit ] [ Follow ● ]        … Frequency · Zoom to range (with a range)
```

*Select range* arms one drag without Shift. Right-click on a plot: Add marker here, Start range
here, Zoom to range, Frequency, Fit log. The range bar keeps its place.

**Stacked mode (D-7, F1).** A click on a channel adds it to the active plot (`Tab::active_plot`,
set by a click on a plot or its header; shown by an accent on the header). The active plot is
resolved in the GUI click handler and passed in; `add_channel` itself keeps its rule (first plot
with room), because MCP `select_channel` calls it (`src/ipc/handler.rs:774`). Drag stays. A drop
on a full plot shows the cap toast.

Single mode keeps the plot areas (F1). This changes three rules in `src/app.rs`:
- Single mode draws the union of all areas' channels. Its cap is checked on that union, so a
  switch to single with more than 10 channel units is refused with the reason ("Single plot
  holds 10 channels; this tab has 14"), not merged.
- A channel added in single mode goes to no area. On the return to stacked, only channels that
  are in no area are placed, in the first plot with room, or a new plot. Today
  `toggle_stacked_mode` puts every channel in plot 0 when plot 0 is empty (`app.rs:1891`) and
  single-mode adds always go to area 0 (`app.rs:1834`); both rules go.
- A channel removed in single mode is removed from its area too.

**Cards and legend (Q7, B8, D-8, H6).** Compact card: colour, name, remove. Min, max and the
range statistics show in a hover card and, while a range is selected, on the card itself. A card
menu: Colour, Move to plot, Remove. `compact_cards` off restores today's cards. The legend can
be collapsed to a tab on the plot edge (per plot, in egui memory). Values use
`precision_for(unit, range)`: lambda 3 decimals, AFR 2, voltage 2, RPM 0, else by range.

**Own-scale note (D-9).** A muted line under a plot header when two channels there share a
display unit and Same scale is off: "Each line has its own scale · Same scale".

**Tabs (F5).** Tooltips "Close tab (log stays loaded)" and "Unload log"; View → Reopen closed
tab (Cmd+Shift+W) restores the last closed tab's view while its file is loaded. The Cmd+W branch
does not test Shift today (`src/app.rs:3340`), so it gets `!shift`. The kept `closed_tab` is
outside `self.tabs`, so the loops that remap tabs miss it: it is **dropped** (not remapped) on
file removal, computed-channel removal and the time-unit switch.

Mock-up of the centre after a log opens:

```
[HAL  Logs658to874.csv ×]                      [Select range][−][+][Fit][Follow ●]
● RPM ×  ● Vehicle Speed ×  ● Pedal ×  ● MAP ×  ● AFR 1 ×  ● Lambda Target ×
▾ Engine                                                        Same scale ☑  ⋯
  ┌──────────────────────────────────────────────────────┬─ Cursor   7.589 s
  │                                                      │  RPM       968 rpm
  │                                                      │  Speed    0.0 km/h
  └──────────────────────────────────────────────────────┴─ ‹ collapse
▾ Throttle …
```

`CLAUDE.md`: Log Compare (active plot and groups), Range Statistics (the armed drag is a second
way to select; the two `chart_interacted` checks still apply), Starter Views (auto apply, MCP
exception), a new "Follow Contract".

## 9. PR F: grid and table tools

- **B2 Numbered setup.** `1 Channels` (required and ambiguous roles shown; "Optional channels ·
  9 of 13 found" collapsed; it opens by itself when a needed one is missing), `2 Table and axes`
  (ECU table block, then edges), `3 Run` pinned at the panel bottom with the active log's name.
  Formula filter and Parameters are sections under *Advanced*; a dot marks a changed parameter
  and *Reset to defaults* is in the section.
- **A2 First result.** Before a run the centre shows: what the tool gives (one line), "Channels
  found: 15 of 17" with the missing ones named, and a primary *Run on <log>*. Histogram and
  Scatter show starter buttons from the role suggestion: Histogram *Lambda over RPM × MAP*,
  *Time per cell (RPM × MAP)*, *Ignition over RPM × MAP*; Scatter *Lambda against RPM*, *MAP
  against RPM*. A button is shown only when its channels resolve.
- **H1 Pre-run checks.** Role groups "one of": Knock Map (count or retard), Accel (throttle,
  rate or MAP), the active load role. *Run* is disabled with the reason. Fuel Correction without
  a target: a warning beside the role before the run; after it, a notice above the grid and the
  measure set to *Measured lambda*.
- **B6 Results header.** One row: measure, *Copy* menu, *Export*, a "⋯" menu (Blank
  low-confidence cells, Remove log, Reset). One status line ("631 events from 1 log · 60 of 104
  cells · 14 % of running samples used"); *Details* opens the rejection breakdown and notes.
  Notes that need action are shown open above the grid.
- **E4** "Setup changed since this run · Re-run" when the stored run setup differs.
- **H2, H3** Tooltips for each measure and reject reason; "spread ±" for MAD; one advice line
  for the largest reject reason.
- **G4 Cells.** Histogram and Scatter: the selected cell shows its X and Y ranges with units and
  *Show in log*, which sets the Find condition to the cell's ranges and switches to the Log
  Viewer. A Find formula sees only the log's own channels, so the button is disabled with a
  reason when X or Y is a computed channel. It replaces the user's Find formula, so the old
  formula goes to the undo slot. The unused `render_histogram_stats` is used or removed.
- **H5 Units.** Histogram Data Range fields show the channel's unit. (Find's log units are in
  PR E's Find section: each referenced channel's log unit is listed under the field.)
- **G7 Comparison view.** "Result = Histogram − Table" as a labelled operation picker; Subtract
  is the default for a table from the tune's target; axis labels and one hover across the three
  panels.
- Sample-filter Min and Max start from the channel's own range; a filter change clears the
  selected cell.

`CLAUDE.md`: Table Generators (stored run setup, pre-run role groups), Pasted Table Contract
(the block), Histogram (cell → Find).

## 10. PR G: Pulls, Health, Track Map, Laps

- **Pulls (A2, H1, H7, B3).** Setup card in the plot area while power is not possible: weight
  field (kg | lb), *Create car*, and three state lines (weight, gear, speed unit) each with its
  one-click fix. Until power exists the plot shows the compared channel (boost, else lambda) over
  RPM. "No pull found" names the highest pedal position and the longest full-throttle run seen,
  and shows the threshold control. The reason "gear needed" splits into three. The list gets
  column titles, a car picker on each log's row, *Use this car for all open logs*, and the
  last-used car offered on a new log. Side panel: *Advanced car values*, *Weather* and *Channels*
  collapsed with summaries. No power value is guessed (Pulls Contract).
- **Review bar (G5).** After *Show in the Log Viewer* from Health or Pulls, a bar above the
  chart: "Lean under load · 3 of 31 ‹ › · Back to Health". It holds a list of places and the
  source tool; Esc or the × closes it.
- **Health (H4, B3).** *What this means* on each finding; tooltips on limits; *Change limit* on
  a finding opens the Limits section at that row; "Several recordings in one file · 217
  recordings". Channels section collapsed ("18 channels · 16 found").
- **Track Map (B7, D-10, D-11, H5, F9).** *Map options* popover; Colormap shown only when a
  channel colours the track; colour list = all channels through the shared picker, plotted
  first; legend labelled with channel and display unit, range
  fields in display units; hover shows a preview cursor and restores the old one on leave, click
  commits; a one-time hint "Drag the line to move it".
- **Laps (H8, F6).** A saved track whose line or splits were changed shows "modified" until
  *Save track*. Overlay default is best against second best when the last lap is the best;
  *Show this lap on the Track Map* opens the map and the Log Viewer.

`CLAUDE.md`: Pulls Contract (setup card, no guess), Health (review bar), Lap Timing (hover
preview does not write the cursor).

## 11. PR H: editors and the Analysis window

- **G8 Formula editor.** Insert at the caret; the shared picker as channel browser (normalized
  and raw names); preview over the full log; a reason beside a disabled *Save*; primary *Save and
  add to chart*, secondary *Save to library*. Applied computed channels appear in the channel
  list marked ƒ.
- **G9 Name mapping.** One form: source from the picker (open log) or typed, target name, *Add*
  disabled with a reason. "Rename channel…" on a channel row's menu opens it filled in. One name
  for the feature: "Channel names".
- **B5 Analysis window.** Collapsed cards, one open at a time, a one-line purpose each,
  parameters under *Advanced* with units, one primary button in the open card.

## 12. PR I: language sweep, "what moved", release

- **C6.** Every remaining hard-coded string in `src/ui/` moves to `i18n/`. A test fails when a
  `label("…")` with letters is added outside an allow-list. Emoji are replaced with Phosphor
  icons; a grep gate for emoji ranges joins the colour gate in CI.
- **"What moved".** One window on the first launch of 4.2.0 for an existing install, not a new
  one. `UserSettings::load` returns defaults for a missing and for a corrupt file alike
  (`src/settings.rs:203-217`), and `save` writes only on a change, so the settings file is not
  proof. An install is "existing" when `settings.json`, `app.ron` or any library file is in the
  config folder before 4.2.0 first writes there. Content: the tool groups, the panel names, the channel list position, Follow, and
  where Laps, shortcuts and recent files are. Help → What moved reopens it.
- **Docs.** `CLAUDE.md` final pass, README screenshots, wiki (User-Guide, each tool page,
  Claude-and-MCP unchanged), `.github/release-notes/v4.2.0.md`, version bump.
- **Translations.** The six machine-drafted locales (bn, hi, ur, id, ar, ja) get the same review
  caveat as before in the notes.

## 13. Risks

| Risk | Control |
|---|---|
| Regular users lose their place | Nothing is removed; "what moved"; `compact_cards` and `open_with` settings; Cmd+1..9 unchanged |
| Follow change surprises users who rely on always-centred | Follow toggle is visible; the release notes name it; *(option)* a third setting value "Always" if you want the old behaviour kept selectable |
| Interactable toasts take clicks or Esc | Only toasts with an action are interactable, only inside their rectangle; test with a window open under a toast |
| Undo snapshots and the closed tab hold stale indices | Listed clear sites, each with a test, as for the caches |
| Auto Overview breaks MCP or tests | There is one shared load path, so each load carries a `LoadOrigin` and only `Gui` applies it; a test through `handle_load_file` + `check_loading_complete` asserts no selected channel |
| Kept axes bin a log in the wrong unit (D1) | Axes are kept only when load kind, unit and reference match; else refused with the reason |
| Undo discards later edits | The slot is cleared by any later edit of the same object; 10 s toast |
| Shared picker regressions across eight tools | The picker lands in PR C with all call sites converted and handler tests unchanged |
| 15 locales × many new strings | Strings land per PR; PR I checks every locale has every key |
| Size (about 50 days) | PR A and B are useful alone; the release can be cut after any PR boundary if needed |

## 14. Open points

- **P1.** 4.2.0 or 5.0.0.
- **P2.** Keep an "Always follow" value for cursor tracking (three values), or two as planned.
- **P3.** Favourites in PR E, or later.

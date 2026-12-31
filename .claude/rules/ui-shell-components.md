---
paths:
  - 'src/ui/mod.rs'
  - 'src/ui/activity_bar.rs'
  - 'src/ui/side_panel.rs'
  - 'src/ui/files_panel.rs'
  - 'src/ui/tools_panel.rs'
  - 'src/ui/tool_properties_panel.rs'
  - 'src/ui/tool_switcher.rs'
  - 'src/ui/shortcuts.rs'
  - 'src/ui/menu.rs'
  - 'src/ui/tab_bar.rs'
  - 'src/ui/timeline.rs'
  - 'src/ui/toast.rs'
  - 'src/ui/channel_list.rs'
  - 'src/ui/table_block.rs'
  - 'src/ui/empty_state.rs'
  - 'src/ui/components/**'
---

### UI Modules (src/ui/)

UI rendering is split into focused modules that implement methods on `UltraLogApp`. The layout is a VS Code-style activity bar + side panel:

- **`activity_bar.rs`** - Vertical icon strip on the far left for switching between side panels (Files / Channels or Setup / Analyze / Settings)
- **`side_panel.rs`** - Container that routes to the panel selected in the activity bar
- **`files_panel.rs`** - File management, loading, and file list
- **`tools_panel.rs`** - The Analyze panel: analysis tools, table tools, computed channels library, Laps and export
- **`settings_panel.rs`** - Settings in eight sections (Units, Chart, Appearance, Accessibility, Channel names, Logs, Updates, Language) with a filter box
- **`shortcuts.rs`** - `Shortcut`: every key in one table, with the platform's text for menus and tooltips, and the Help → Keyboard shortcuts window
- **`tool_properties_panel.rs`** - The second panel, named "Channels" in the Log Viewer and "Setup" in every other tool: channel selection for Log Viewer, axis/grid/filter controls for Histogram, controls for Scatter Plot
- **`analysis_panel.rs`** - Window for running `src/analysis` algorithms (filters, statistics, AFR, derived metrics) against the active log, with category tabs
- **`channels.rs`** - Selected-channel cards (`render_selected_channels`); channel picking lives in `tool_properties_panel.rs`
- **`chart.rs`** - Main chart with egui_plot, min/max legend overlay, LTTB downsampling, normalization
- **`timeline.rs`** - Bottom panel: playback controls (play/pause/stop), speed selector, timeline scrubber
- **`menu.rs`** - Top menu bar (File, Edit, View, Help; units are in Settings → Units)
- **`toast.rs`** - Toast notification overlay for user feedback
- **`tab_bar.rs`** - Chrome-style tabs for multi-file support
- **`tool_switcher.rs`** - The tool row: the nine tools in three groups, in `ActiveTool::GROUPED` order (View: Log Viewer, Scatter Plot, Histogram · Check: Health, Pulls · Tune: Fuel Correction, Knock Map, Lambda Delay, Accel Enrichment). See the Shell Contract
- **`scatter_plot.rs`** - XY scatter plot for channel correlation analysis. Cells are coloured by hit count or, per plot, by the mean / min / max of a Z channel (issue #114), with an auto or fixed colour range; the X/Y/Z pickers list computed channels too
- **`histogram.rs`** - 2D histogram/heatmap view of channel distributions, with configurable cell coloring (average Z-value or hit count)
- **`export.rs`** / **`export_dialog.rs`** / **`export_sheet/`** - the ExportDialog and the one ExportSheet layout every PNG/PDF export uses (see the Export Contract)
- **`normalization_editor.rs`** - Dialog for creating custom field name mappings
- **`computed_channels_manager.rs`** - Window for managing computed channel library
- **`formula_editor.rs`** - Dialog for creating/editing computed channel formulas
- **`update_dialog.rs`** - Update notification and download progress dialog


### Shell Contract (4.2.0: tool groups, panel names, shortcuts, sections)

How the user gets around. Plan: `docs/plans/2026-12-27-ux-release-plan.md` section 7.

- **Two orders of the tools.** `ActiveTool::GROUPED` is the order on screen (tool row, View
  menu, shortcuts window), by `ActiveTool::group()` (`ToolGroup::View`, `Check`, `Tune`).
  `ActiveTool::ALL` is the shortcut order and does not change: Cmd/Ctrl+4 is Lambda Delay
  whatever the row shows. A new tool is appended to `ALL` (its digit) **and** put in
  `GROUPED` and `group()`; `every_tool_is_in_one_group_and_the_groups_are_whole` fails
  otherwise. Tool names come from `ActiveTool::label()` (the `tools.*` strings); `name()` is
  the fixed English name for analytics only.
- **The row never loses a tool.** When the tabs do not fit, each group is one menu button that
  names the active tool when it is in that group (`RowLayout::Menus`,
  `UltraLogApp::tool_row_layout`).
- **Panel names depend on the tool.** `ActivePanel::label(tool)`: the second panel
  (`ActivePanel::ToolProperties`, the old variant name) is "Channels" in the Log Viewer and
  "Setup" in every other tool; the third (`ActivePanel::Tools`) is "Analyze". Text that
  sends the user to the second panel says "Setup" and, on screen, has an *Open setup* button
  (`open_setup_button`, or the same button inline where `self` is borrowed). Every door to a
  panel calls `UltraLogApp::open_panel`.
- **One shortcut table** (`src/ui/shortcuts.rs`). `Shortcut::keys()` is the only place a key
  is written. The key handler tests `Shortcut::pressed`; the playback and cursor keys (Space,
  arrows, Home, End) take only their key from the table and accept any modifiers, as before
  (Shift on an arrow is the 10-record step), menu items use
  `shortcuts::menu_button` / `menu_item`, tooltips use `shortcuts::with_keys`, and Help →
  Keyboard shortcuts (`?`) draws `shortcuts::groups()`. A new shortcut is a new variant, a
  row in `groups()` and an entry in the tests' `all()`; `no_two_shortcuts_share_their_keys`
  and `the_window_lists_every_shortcut` check it. Never write `"\u{2318}W"` in a tooltip
  again: it was wrong on Windows and Linux. `pressed` compares Cmd/Ctrl, Shift and Alt
  exactly, so Cmd+F (Find) and Cmd+Shift+F (Files) cannot both fire.
- **The file tabs are drawn in every tool** (`render_root`, before the tool's view): the
  active tab is the log a tool reads. `set_active_tool` stops playback when the new tool has
  no timeline (`timeline_visible`).
- **Sections** (`components::Section`): a part of a side panel that closes to its title and
  a one-line summary. The user's choice is kept by section id in egui temp data
  (`section::load_states` at startup, `take_changed` in `logic`) and saved as
  `UserSettings::open_sections` (id to open). A section the user never clicked follows its
  `default_open`. **A section id is saved: never rename one.** `force_open` (a filter
  matched) draws it open without changing the saved state. The Settings panel uses it
  (`SettingsSection`), and so does the Log Viewer's Channels panel (`log.plots`,
  `log.starter_views`, `log.find`, `log.markers`, `log.layouts`, `log.compare`,
  `log.computed`). `section::open(ctx, id)` opens one because something in it was asked for
  (Cmd+F opens `log.find`, or its field has nowhere to draw); Markers is forced open while a
  note is typed and Compare while an Align-at-cursor pick waits.
- **The Channels panel is one list** (`render_log_viewer_properties`): search, the count, the
  list (favourites, computed channels marked ƒ, with data, empty), then the sections. The list takes the height the sections leave (their height is
  last frame's, at most 60 % of the panel). In stacked mode the plots come first in the
  list, and the A | B | C switch sits above the list while logs are compared (not in the
  Compare section, which may be closed). Rows are `ChannelRows` (favourites, with data,
  empty); a search opens every group and
  Enter adds `first_unselected`. A favourite is the log's **raw** channel name, so it holds
  whether field normalization is on or off.
- **Reopen closed tab** (View menu, Cmd/Ctrl+Shift+W): `close_tab` keeps the last tab in
  `UltraLogApp::closed_tab`. It is outside `tabs`, so no remap reaches it: it is **dropped**
  on file removal, computed-channel removal and the time-unit switch. A new place that
  shifts file or channel indices must drop it too. It is not offered while its log has a tab.
- **Laps has three doors** (D-6): View → Laps, the Analyze panel, and a line on the file
  card. The card line (`UltraLogApp::laps_line`) reports laps that are already worked out and
  **never works them out**; for a log with GPS channels and no laps yet it only offers the
  window. A log in which UltraLog finds no GPS track gets latitude and longitude pickers in
  the Laps window; the pick is `LapsState::gps_picks` (by `load_id`, session only) and
  **every reader of a log's GPS channels calls `UltraLogApp::gps_channels_of`**, never
  `find_gps_channels` directly, or the Track Map and the laps disagree.
  `set_gps_channels` / `clear_gps_channels` forget the log's line, splits and laps, clear
  every tab's cached lookup and re-make the lap channels. The pickers change nothing until
  *Use these channels*: a pair with one channel changed can still give a track, and a wrong
  track is not a visible fault. They stay in the Laps window while a pick is in use.
- **Edit → Find asks for the focus one frame later** (`focus_find_next_frame`). egui gives up
  the focus of a field the pointer is not on in a frame with a click, so a request in the
  menu click's own frame is lost and the next key typed runs a shortcut.
- **The data panel has its widget's name** ("Track Map") while one widget is registered, and
  draws it without a second header. View → Track Map shows or hides it
  (`toggle_track_map`); `track_map_block` gives the reason when it cannot.

### Shared Components Contract (4.2.0: picker, Copy menu, ECU table block, empty state)

One part per job, so every tool behaves the same. Plan: `docs/plans/2026-12-27-ux-release-plan.md` section 6.

- **Never add a channel `ComboBox`.** A channel is picked with `components::ChannelPicker`
  (search field focused on open, *Suggested* and *All channels*, unit on the right, the log's
  own name in the tooltip when normalization renamed it, ƒ for a computed channel, arrows and
  Enter). Callers use the helpers in `src/ui/channel_list.rs`: `UltraLogApp::channel_list(file,
  computed)` and `ChannelList::pick` for a pick stored as a channel index; `name_list` and
  `pick_name` for a pick stored by raw name (table roles, Pulls, Health). `pick_name` calls its
  `suggest` closure only while the popup is open: a suggestion copies and sorts columns. No
  channel `ComboBox` is left (the Analysis window's went in 4.2.0).
- **The picker's state is in egui temp memory** under its popup id and is removed when the
  popup closes. Text typed in the frame the popup opens is put in the search by hand
  (the field has the focus one frame later); do not remove that, or a fast typist loses keys.
  The list draws at most `MAX_ROWS` rows and says how many more there are. The keyboard
  cursor is kept as a pick (`OpenState::anchor`), not a row number: `pick_name` gives its
  suggestions one frame after the popup opens, and a row number then pointed at another
  channel. Enter and the arrows are not read in the opening frame, or the Enter that opened
  the popup from the keyboard would pick a row. A stored name the log does not have is shown
  on the closed button (`ChannelPicker::stored`), never as "None". `pick_name_made` is true
  for any pick, also of the row already chosen (the table tools clear the ⚠ on it).
- **One Copy button per table** (`components::copy_menu`): each row is a title and one line on
  what is copied and where it is pasted. A row that cannot work is disabled with its reason
  (`row_if`). Controls that change a copy (Fuel Correction's *Apply %* and *Include flagged
  cells*) are inside the menu, above the rows they change (`CopyMenu::controls`). A new copy is
  a new row, never a second button.
- **One ECU table block** (`ui::table_block::Block`, `table_block::layout`): *Paste*, *From
  tune*, the notice, the source line, *Clear*, *Load across the top* and the load unit map.
  Histogram, Fuel Correction and Knock Map use it; it only draws and reports clicks
  (`Head`), so parsing and rendering stay in each tool (Pasted Table and Tune File contracts).
  The layout switch has one name in every tool; the Histogram stores it as `transpose`.
- **Empty states.** With no log open the central panel shows `render_no_file` for every tool
  (`shows_no_file`; a table tool that still holds a table is not empty). The Files panel then
  shows one line, not a second drop target. A tool with a log that cannot draw yet uses
  `empty_state::needs_setup(ui, title, steps)`; a new tool adds its line to `tool_line_key`.
- **Recent files** (`UltraLogApp::recent_files`, saved in `UserSettings`, at most
  `MAX_RECENT_FILES`): a file is listed when it has **loaded**, never on a failed load, and
  never for a load asked through MCP, because no MCP tool may change `UserSettings`. The user
  loads through `start_loading_file`, MCP through `start_loading_file_unlisted` (its mark is
  `loads_not_recent`); the queue calls `begin_load`. A file the user also asked for is the
  user's. A path that is not UTF-8 is not listed: serde cannot write it, and one such entry
  would stop every setting from saving. A missing file is greyed with *Remove*; nothing
  removes it silently. Whether a file is missing is checked on a worker thread
  (`MissingFiles`), never per frame: `exists()` on a network drive that does not answer can
  block for seconds. Paths never go to analytics.
- **Drop overlay and loading tab.** `render_drop_overlay` draws over the whole window while a
  file is dragged over it (a non-interactable `Order::Foreground` area: it must never take the
  drop). The tab bar draws the load in progress as a tab from `load_progress()`; the count is
  `load_batch_done + 1` of that plus `pending_loads`, and the batch ends when the queue is empty.

### Feedback Contract (4.2.0: src/ui/toast.rs, src/ui/undo.rs, src/state.rs `Toast`)

How the app tells the user what happened. Plan: `docs/plans/2026-12-27-ux-release-plan.md` section 5.

- **Toasts are a queue** (`UltraLogApp::toasts`, newest last and drawn at the bottom, at most
  `Toast::MAX_SHOWN` = 3). Time on screen is 3 s + 40 ms per character, at most 10 s; 10 s with a
  button. The same message is shown once (the older copy goes). Over the cap, the oldest toast
  that is not sticky goes. Tests read `last_toast()` or `toasts`; there is no `toast_message`.
- **An error toast is sticky**: it stays until its × is clicked, until newer toasts push it out,
  or until the next error **from the same call site** replaces it. The call site is
  `#[track_caller]` on every `show_toast*` function, so a new wrapper around them needs
  `#[track_caller]` too, or every error it raises counts as one source.
- **Only a toast with a button or a × takes the pointer** (`Toast::interactable`), and only inside
  its own rectangle. A plain toast is a non-interactable `Area`, so it never takes Esc or a click
  from the window under it. All are `Order::Tooltip`; `finish_window` compares layers of the
  window's own order, so a toast does not change which window Esc closes.
- **Buttons are `ToastAction`** (`Undo`, `UseStackedPlots`, `ShowFiles`), run by
  `run_toast_action`. A new action is a new variant there, never a closure in the toast.
- **Where a message goes.** Done and nothing to do: a toast. Something the user must answer or
  read twice: `components::notice_inline` where the action is. A failed load: a card at the top of
  the Files panel (`failed_loads`, one per path, with Retry, Copy details, Report issue, Dismiss)
  plus an error toast whose button opens the panel (`ToastAction::ShowFiles(path)`; the toast
  goes with the card, through `drop_failed_load`). `note_failed_load` cuts the file's own
  folder out of the reason: *Copy details* is pasted into public reports. A paste: `PasteNotice` under the Paste button
  of the Histogram (`HistogramState::paste_notice`) and Fuel Correction (`FuelPaste::notice`),
  kept until the next attempt; a refused paste shows the layout that is read and changes nothing.
  *Report issue* opens `FailedLoad::REPORT_URL` with no query: nothing about the file leaves the
  machine. `file_load_failed` analytics is unchanged.
- **One undo slot** (`UltraLogApp::undo`, `ui::undo`). `toast_with_undo(message, kind, snapshot)`
  reports an action and offers Undo; the snapshot is taken **before** the action and the call is
  made **after** it. Used by: plot delete, apply plot layout, apply starter view (those three
  snapshot the tab's view, `TabView`, keyed by `Tab::id`), delete computed template, reset name
  mappings. Cmd/Ctrl+Z restores the slot when no text field has the focus.
- **Undo restores a snapshot, so a later edit of the same object would be lost.** The slot is
  therefore dropped when the object changes again: `settle_undo` (once per frame, in `logic`)
  compares a mark (a hash of the tab's channels, plots, mode and compared logs; of the template
  list; of the mappings) with the mark taken right after the action. A closed tab has no mark.
  `clear_undo` is also called by file removal, computed-channel removal
  (`remap_selections_after_computed_removed`) and the time-unit switch, because a snapshot holds
  file and channel indices. A dropped slot takes the button off its toast: **no Undo button is
  ever dead**. A new field of the tab view that Undo must restore goes in `TabView` **and** in
  `tab_mark` (plot heights and the Track Map colour are in both). Undo brings the tab it
  changed to the front.
- **MCP sets no undo slot and shows no undo toast**: `apply_starter_view_to` and
  `apply_plot_layout` are the cores MCP calls; the GUI wrappers (`apply_starter_view`,
  `apply_saved_plot_layout`) add the snapshot.
- **A disabled control says why**: `components::disabled_reason(ui, enabled, reason, add)`.
- **Caps give the next step.** A full single plot says so with a *Use stacked plots* button
  (`show_chart_full`; the button only when the reason is that cap). The texts are
  `toast.plot_full`, `plots_full`, `total_full`.
- **Two clicks where there is no undo**: table *Reset* and *Delete* of a car go through
  `confirm_button` (the armed car label names the open logs that use it). A sector count typed
  while a split was placed by hand (`LogLaps::splits_moved`) waits in `pending_sectors` behind an
  inline notice; MCP `set_lap_sectors` is direct, as before. The notice is drawn **below** the
  field: a widget added above a `DragValue` in the same `Ui` changes its automatic id and ends
  the drag or the typing in progress (`push_id` does not prevent that).
- `ComputedChannelLibrary::save` writes nothing under `cfg!(test)`: the path is the user's own
  library, and unit tests create and delete templates through the app's real paths.


### Keyboard Shortcuts

Mouse on the chart: **Shift+drag** (or *Select range*, then a drag) selects a range for the
statistics, **Shift+click** clears it, right-click opens the plot menu.

Handled in `UltraLogApp::handle_keyboard_shortcuts` (`src/app.rs`); ignored while a text field has focus.
The keys themselves are in `src/ui/shortcuts.rs` (`Shortcut::keys`), which the menus, the
tooltips and Help → Keyboard shortcuts also read (see the Shell Contract).
The playback and cursor keys (Space, arrows, Home/End) act only while the timeline is on screen
(`UltraLogApp::timeline_visible`, the same test the bottom panel uses): in a tool without a
timeline they used to move a cursor nobody could see. Escape and Cmd/Ctrl+E are handled before
that gate. A new tool with a timeline changes `timeline_visible`, not the key handler.

- **Cmd/Ctrl+O** - Open file
- **Cmd/Ctrl+W** - Close current tab (the log stays loaded)
- **Cmd/Ctrl+Shift+W** - Reopen the last closed tab
- **Cmd/Ctrl+Z** - Undo the last undoable action (see the Feedback Contract)
- **M** - Add a marker at the cursor or on the selected range (Log Viewer)
- **Cmd/Ctrl+F** - Find by condition; **Cmd/Ctrl+G** / **Cmd/Ctrl+Shift+G** - next / previous place
- **Cmd/Ctrl+,** - Open Settings panel
- **Cmd/Ctrl+1..9** - Switch tool, in `ActiveTool::ALL` order (Log Viewer / Scatter Plot / Histogram / Lambda Delay / Accel Enrichment / Fuel Correction / Pulls / Health / Knock Map), not the order of the grouped tool row
- **Cmd/Ctrl+Shift+F/C/T** - Switch side panel (Files / Channels or Setup / Analyze)
- **Arrow Left/Right** - Step cursor one record (Shift = 10 records)
- **Home/End** - Jump cursor to start/end of log
- **Escape** - Stop playback
- **Cmd/Ctrl+E** - Open the ExportDialog for the current view
- **Space** - Toggle play/pause
- **?** - Help → Keyboard shortcuts

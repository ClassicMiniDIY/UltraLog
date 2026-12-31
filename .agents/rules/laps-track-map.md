---
trigger: glob
globs: "**/src/laps.rs, **/src/lap_timing.rs, **/src/tiles.rs, **/src/ui/laps.rs, **/src/ui/lap_overlay.rs, **/src/ui/data_panel.rs, **/src/ui/widgets/**"
---

### Lap Timing Contract (src/lap_timing.rs, src/ui/laps.rs)

Laps on a start/finish line, sector times and the delta to a reference lap. Design:
`docs/plans/2026-12-16-lap-delta-and-sectors.md` (D1-D10). No fixture has a real track session
(the AiM parser does not read GPS), so the core is pinned on synthetic circuits with known times.

- **Fixes, not samples.** A fix is the first record of each new position; crossings, distance and
  the delta use fixes only. Nothing crosses a recording join or a time gap: the track's runs are
  `health::cut_at_gaps` segments, and a lap never spans two runs.
- **A crossing counts** in the line's direction, at most 60° off its normal (the other leg of a
  figure eight), 20 s and 300 m after the last one of the run. Its time is a cubic Hermite in the
  speeds of the two fixes (from neighbouring fixes, not a speed channel, whose unit is not
  trusted), limited to keep the curve monotone. Measured: within 10 ms at 10 Hz, 0.1 s at 1 Hz.
- **The automatic line** goes where the car first comes back, moving over 20 km/h, in the same
  direction (45°), 20 s and 300 m later (segment grid, linear in the fixes). It is refused when no
  lap is a circuit lap: every lap stopped (a queue) or driven out and back (`doubles_back`, a hill
  climb's return road). The circle gate (`laps::detect_laps`) stays only as the Track Map's lap
  list when there is no line. The line is not the real start/finish line, and the UI and MCP say so.
- **Delta by place, not distance.** A fix is projected onto the reference lap's segments, forward
  only within 150 m; over 30 m off the path the delta is `NaN` until it is back within 15 m, found
  by a whole-path search in the same direction. At the closing line it is exactly the lap time
  difference.
- **Lap channels are `ComputedSource::Lap`** (`Lap delta`, `Lap distance`, `Lap number`; fixed
  English names, plot layouts and MCP find them by name). They are **re-made in place** (same
  index) and every channel-indexed cache is cleared then; never remove and add them, which would
  drop them from their plots. They are `NaN` outside full laps, which the chart, stats, bins and
  exports skip (the NaN commit before this feature). Formulas, Find and filters do not see them
  (they bind only the log's own channels). *Hide delta* and MCP `delete_computed_channel` remove all
  three through `remove_file_computed_channel`, which also fixes every tab's selection.
- **State per log, keyed by `load_id`** (`LapsState::logs`): line, splits, sectors, table,
  reference. File removal forgets it; the time-unit switch (`laps_times_changed`) rebuilds the
  track and laps but keeps the line, splits and reference, and re-makes the lap channels.
- **Log B as reference** is projected into log A's frame on log A's line (D8), so the offset of
  log B does not matter. Its laps are worked out only while the reference list is open.
- **Saved tracks** (`tracks.json`, `JsonLibrary<SavedTrack>`, list key `tracks`, version 1): name,
  line, splits, the best lap's path every 10 m. A log is offered a track when 80 % of its fixes are
  within 20 m of the path, never by the line alone (layouts share a line). Never applied silently;
  moving a line changes the log at once and the saved track only on *Save track*.
  The name typed for *Save track* is per log (`LogLaps::save_name`); until 4.2.0 it was one field
  for the app, so a name typed on one circuit replaced that track from a log of another. A name
  in use is a *Replace "X"* `confirm_button` (two clicks); `save_track(.., replace)` is true
  only from that second click, so a name another UltraLog saved meanwhile is refused too. The Laps window lists the saved tracks
  with Rename and Delete (`rename_saved_track` never replaces another track;
  `delete_saved_track` leaves a log's line in place and clears its track name).
- **Lap overlay** (`ui::lap_overlay`, Q2): two full laps of the same log, both traced
  (`lap_timing::lap_trace`) against the *second* lap's path, so X is distance along that lap and
  the two meet by place. It reads a log channel (by index, converted through `unit_preferences`),
  not log B and not computed channels. The traces are cached on load_id, channel, lap numbers and
  the laps' start and end times; anything else that changes a log channel's values in place must
  clear `LapsState::overlay`. A click puts the cursor on the first lap's record at that distance.
- **MCP (4.1.0):** `set_lap_line`, `set_lap_sectors`, `set_reference_lap`, `show_lap_delta`,
  `save_track` and `get_lap_overlay` call the GUI's own setters (`set_lap_gate`, `set_lap_split`,
  `save_track_as`, ...). `get_lap_overlay` calls `lap_trace` itself and never writes
  `LapsState::overlay`. MCP `save_track` refuses a log with no full lap, where the GUI keeps the
  path already saved under the name.
- **A moved line marks the saved track "modified"** (`LogLaps::modified_track`, 4.2.0):
  `set_lap_gate` / `set_lap_split` take `saved_track` as before and keep its name there, and the
  Laps window shows the name with a warning badge until *Save track*, *Use* of a saved track or
  the automatic line clears it. Rename and delete of a track update it like `saved_track`.
- **Overlay default:** the last lap against the reference; when the last lap *is* the reference
  (the best lap), against the fastest other lap, never a lap against itself.
- **`show_lap_on_map`** switches to the log's tab and the Log Viewer and shows the data panel
  (it also takes `track_map` out of `hidden_widgets`). The lap goes in
  `TrackMapState::pending_lap` too: the map's first draw builds its track and laps and resets
  `selected_lap`, and takes the pending lap after that.
- `set_lap_sectors` (GUI and MCP) marks a saved track modified as a moved split does.
- **Map lines**: drawn from degrees through `TrackProjection::project_deg` (both local and
  Mercator), dragged by their handle (a drag elsewhere pans), and placed on release square to the
  track at the nearest point (`Track::gate_near`).


### Map Tile Fetching Contract (src/tiles.rs)

The Track Map widget can draw map tile backgrounds. Tiles are **opt-in** (off by default) and only two hardcoded HTTPS providers exist: Esri World Imagery and OpenStreetMap. Requests carry integer tile coordinates plus the UltraLog User-Agent, nothing else. No tile is requested before the user confirms the notice for the chosen provider (4.2.0, D11): with the background ticked and the provider not in `tile_notice_seen` (`TileProviderId::key`, saved in `UserSettings`), an inline notice under the map toolbar names the provider and what is shared, with *Show map tiles* and *Not now*. **Every tile gate reads `track_map::tiles_allowed`, never `tiles_enabled` alone** (the draw path and `tile_rendering_is_active`); a new gate must too. Until 4.2.0 the notice was a toast shown after the first requests had gone out, once for all providers. The old `tile_privacy_notice_seen` flag is still read (it covers the provider saved with it, `UserSettings::tile_notices`) and still written for an older build. Never change a `TileProviderId::key`.

**Load-bearing invariant:** network fetches are gated by per-provider permits (`FetchPermits` + `TileProvider::max_concurrent_fetches`). The OSM tile usage policy allows at most **2 simultaneous download connections** (<https://operations.osmfoundation.org/policies/tiles/>), so `OpenStreetMap::max_concurrent_fetches` returns 2. Do not raise it and do not bypass the permit gate — exceeding the policy risks a per-IP block that would hit every UltraLog user at once.

### Track Map Contract (4.2.0, src/ui/widgets/track_map.rs)

- **The colour is a channel of log A, by channel index** (`TrackMapState::color_channel`, computed
  channels after the log's). Until 4.2.0 it was a slot of `Tab.selected_channels`, so only a
  plotted channel could colour the track. Removing a selected channel no longer touches it;
  `remap_selections_after_computed_removed` shifts it
  (`remap_color_after_channel_removed`). `color_source` is the one reader and refuses an index
  past the file's channels. The picker is the shared `ChannelPicker`, plotted channels as
  *Suggested*. A new track cache (first draw, new file, time-unit switch) starts solid.
- **The range is stored in the log's unit and shown in the display unit** (`color_unit`): only
  when the conversion is a scale and an offset (`spectrum::is_affine`, scale above 0). A
  reciprocal unit (L/100km to mpg) keeps the log's unit, because it would turn the range round.
  The legend names the channel and that unit.
- **A hover is a preview, a click is the cursor** (F9). The pointer on the track sets
  `TrackMapState::preview_record` (a ring on the map) and `Tab::map_preview_time`, which the
  chart draws as a dashed line (`plot_style::preview_line`) in the same frame and clears at the
  end of `render_chart`. The map is drawn before the chart, so there is no frame of lag. Nothing
  else may write the cursor from a hover: until 4.2.0 crossing the map moved it.
- **Map options** (one button, a `Popup::menu` that stays open): the tile background, provider,
  opacity and grayscale. Colormap and Range are drawn only while a channel colours the track.
- **One-time hints** are ids in `UserSettings::hints_seen` (`lap_line_drag`: "Drag the line to
  move it", shown at the start/finish handle until a line is dragged or 12 s have passed).
  Never rename an id. No MCP tool writes it.

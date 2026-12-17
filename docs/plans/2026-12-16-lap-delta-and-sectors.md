# Lap delta and sectors

Status: approved by Cole with the recommended answers to Q1-Q6, and built (2026-12-16) in
`src/lap_timing.rs` and `src/ui/laps.rs`; the lap overlay (Q2) in `src/ui/lap_overlay.rs`. Q1 (a
real session) is still open: do not release without one.

Differences from the design as built:

- D1: the Hermite speeds come from the neighbouring fixes, not a GPS speed channel (its unit is
  not trusted, and every log has fixes).
- D2: a point-to-point course is told apart by its laps, not by where runs end: the line is refused
  when every lap is stopped (a queue at the start) or driven out and back on one road
  (`doubles_back`); up to five places are tried.
- D5: `ComputedSource::{Formula, Analysis, Lap}`. MCP `list_computed_channels` lists the library
  only, which never holds lap channels, so it needed no change.
- Q2 as built: a window (*Overlay laps…* in the Laps window), not a tool. Two full laps of one
  log, a log channel over the distance along the second lap, and the delta below it. Log B and
  computed channels are not offered, and the overlay is not in the PDF/PNG export.
- MLG fixture: 18 full laps on the line, each within 0.05 s of 35 s (the generator adds ±0.5 m of
  noise per record), not 10 ms.

## Problem

The Track Map finds laps (`src/laps.rs`) and lists them with their times, and that is all. A driver
or tuner at a track day wants to know *where* a lap was won or lost: the time gained or lost against
the best lap at every point of the lap, and the split times of the track's sectors. MoTeC i2, AiM
Race Studio and RaceChrono all show this.

Three things in the current lap code stand in the way:

- **The lap gate is a circle, not a line.** A lap ends at the first GPS fix within 10 m of the
  first fix of the log. The lap time is off by up to one GPS interval. On the MLG GPS fixture (15 Hz)
  the lap times alternate 34.93 / 35.07 s for laps of the same length: that is the error, and it is
  the size of the deltas the feature must show.
- **The gate is wherever the log starts**, usually the pit lane, not the start/finish line.
- **No lap is compared with another.** Nothing gives the position of one lap on another.

## What real logs showed

No log in `exampleLogs` has real track laps (checked by loading each one through the app's path:
`GpsCoordSpec`, `sanitize_gps_track`, `detect_laps`):

| Log | GPS | Laps found |
|---|---|---|
| `megasquirt/2026-04-12_12.49.36_gps.mlg` | synthetic loop, 15 Hz | 19 of 34.93 / 35.07 s |
| `torque/trackLog_synthetic_two_sessions.csv` | synthetic, 0.9 Hz, a 30 s restart | 1 |
| `racechrono/session_massa_finalese_v3_excerpt.csv` | real, 1 Hz, 170 × 69 m: pit lane only | 0 |
| `aim/*.xrk` (Thunderhill 5-mile, a closed circuit) | **not read**: the three `GPS` channels are all 0 | – |

The AiM `Lap Time` channel runs 0 to 2.07, so the AiM parser has a gap of its own (Q3). The design
is tested on synthetic tracks with known answers and needs one real session before release (Q1).

## What the user gets

- **A start/finish line** drawn across the track on the Track Map. UltraLog places it at the first
  place the car comes round to again (D2); the map says *Line placed automatically · drag it to the
  real start/finish line*. Lap times use the crossing time, interpolated between GPS fixes.
- **A lap list** in the Track Map panel, as now (lap, time, gap to best), and a **Laps window**
  (opened from the panel; the panel is too narrow for up to 13 columns) with each sector time, the
  best lap and best sectors marked with an icon and a word, and a *theoretical best* row. Out laps
  and in laps (D6) are listed and marked; they are never the best lap. The logger's own lap count is
  shown beside ours when the log has one and the two differ (RaceChrono `lap_number`).
- **Sectors.** Three equal sectors by distance at first. The user sets the count (1 to 10) or drags a
  split on the map. Splits are lines across the track, like the start line.
- **Delta in the Log Viewer.** *Show delta* adds three lap channels to log A: `Lap delta` (s, minus =
  ahead of the reference lap at the same place), `Lap distance` (m along the reference lap) and
  `Lap number`. They plot, take range statistics and export. They are **not** visible to formulas,
  Find or filters (those bind only the log's own channels; Q6).
- **Reference lap.** The best lap by default; any lap from the list; in Log Compare, a lap of log B.
- **MCP:** `get_laps` returns the lap list with sector times.

## Decisions

- **D1. A line crossing, interpolated, with rules.** A lap ends where the segment between two
  consecutive GPS fixes crosses the line (2-D intersection in local metres). The crossing must be in
  the line's direction, at most 60° off its normal (so the other leg of a figure eight does not
  count), at least 20 s and 300 m after the previous crossing, and never across a recording join or
  a time gap (`health::cut_at_gaps` over `recordings()`, as the Knock Map). The time is interpolated
  along the segment, using GPS speed at both ends when the log has it (cubic Hermite), else
  linearly. Stated accuracy: within 10 ms at 10 Hz, within 0.1 s at 1 Hz (linear interpolation under
  braking is the error). Sector splits use the same code. Line width 30 m by default.
- **D2. The automatic line.** Walk the fixes; at each, look for an earlier *segment* within 15 m
  (point-to-segment distance, so 1 Hz fixes 40 m apart still meet), at least 20 s and 300 m of
  travel before, with the heading within 45°, and the car moving above 20 km/h at both. A grid index
  of segments keeps it linear in the fixes (90,000 an hour at 25 Hz). The first such place gets the
  line, square to the heading. A log with none has no line and no laps: a road drive, a single pull.
  **A point-to-point course** (several runs of a hill climb in one log) also revisits its own path
  in the same direction; it is told apart because every "lap" ends far (over 200 m) from where it
  started its run. Such a log gets no line, and the user can still place one by hand. The old circle
  gate (`detect_laps`) stays only as the fallback for the Track Map lap list when no line is found,
  so no log loses the laps it shows today.
- **D3. GPS fixes, not samples.** Crossings, positions and distance use distinct fixes only (the
  sample-and-hold rule of the table generators). A record between two fixes takes the time-
  interpolated position. Nothing is interpolated across a gap (D1).
- **D4. Delta by position on the reference lap.** Each fix of a lap is projected onto the reference
  lap's path, **onto segments**, not onto its nearest fix (which would step the delta by one fix
  interval). The search runs forward only, in a window of 150 m ahead of the last match, so a
  hairpin cannot snap to the other leg. When the car is more than 30 m from the reference path (a
  spin, an off, a GPS gap) the delta is `NaN` until it is back within 15 m, found by a search of the
  whole path. The reference time at a point is interpolated along its segment; the projection is
  clamped to [0, reference length], and at the closing crossing the delta is exactly lap time −
  reference lap time. Matching by raw distance was rejected: a lap 0.5 to 1 % longer (a wider line,
  GPS noise) drifts by up to 0.3 s by the end of a 2 km lap.
- **D5. Lap channels are their own kind of computed channel.** Today an analysis-derived channel is
  a `ComputedChannel` with a placeholder formula (`_analysis_result_N`), kept as it is through a
  time-unit switch, and nothing re-makes one in place. So:
  - `ComputedChannel` gets a `source` (`Formula`, `Analysis`, `Lap(kind)`), so the lap channels can
    be found and replaced by identity, never by name.
  - They are **re-made in place** (same index) when the reference lap, the line, a split or the
    time axis changes, and every channel-indexed cache is cleared then: downsample, min/max, range
    statistics, scatter and histogram. Remove + add was rejected: it drops the channel from every
    plot through `remap_selections_after_computed_removed` each time the reference changes.
  - `set_assumed_time_unit` re-makes them (today it keeps analysis channels unchanged, so a delta
    would be 1000× wrong after an s/ms switch). Closing the file drops them with the file.
  - MCP `delete_computed_channel` on a lap channel turns *Show delta* off; `list_computed_channels`
    shows `source` instead of the placeholder formula.
  - A plot layout names them like other computed channels and, as now, resolves them only when the
    log already has them: applying a layout with `Lap delta` does not turn the delta on.
  - `Lap distance` is in `m` and goes through the distance unit preference like any `m` channel.
- **D6. NaN is new to the chart and must be checked first.** Every column today is finite
  (`evaluate_all_records` writes NaN as 0). `Lap delta` is `NaN` outside complete laps and off the
  reference path. Before this lands: LTTB (`downsample_lttb`) must skip NaN areas (one NaN now
  makes every area in a bucket NaN, so the first point is always taken), the line must break at NaN,
  and the legend, hover readout, range statistics, CSV export, `bin_scatter` and the histogram must
  show or skip NaN, never print "NaN". A test for each.
- **D7. Out laps and in laps.** The part before the first crossing is the out lap, after the last
  crossing the in lap; both are listed and never best. A lap with a stop (GPS speed under 5 km/h for
  5 s) is marked too.
- **D8. One projection for log A and log B.** The track map anchors each file at its own first fix
  and keeps `f32` points; the lap code works in its own `f64` local frame anchored at the start line,
  shared by log A and a reference lap of log B, so the two meet. Log B's time offset does not matter
  (D4 matches by place).
- **D9. State at app level, keyed by `load_id`.** `LapsState` (line, splits, laps, reference, the
  lap channels made) per log, like `PullsState`, not the per-tab `track_map` state keyed by file
  index. The time-unit switch and file removal drop it.
- **D10. Saved tracks, matched by the path, chosen by the user.** `tracks.json` (`JsonLibrary`, list
  key `tracks`) holds a name, the line, the splits and a thinned path (one point per 10 m). A log
  matches a track when 80 % of its fixes are within 20 m of the saved path; matching on the line
  alone fails (the automatic line moves between sessions) and is wrong where layouts share a line
  (Thunderhill East, West and 5-mile). A match is offered on the panel (*Use Thunderhill 5-mile*),
  never applied silently. Moving the line or a split changes the log's laps at once and the saved
  track only on *Save track*.

## Questions for Cole

- **Q1. A real session.** One real track session with GPS and several laps (a RaceChrono CSV v3
  export, a Haltech or MLG log with a GPS module) for `exampleLogs`, trimmed if needed.
  *Recommendation: build on synthetic tracks; do not release the feature without one real session
  checked.*
- **Q2. Lap overlay over distance.** Speed or throttle of two laps over lap distance, in a chart with
  a distance axis like the Pulls chart. *Recommendation: yes in 4.0, after the delta and sectors.*
- **Q3. AiM GPS.** *Recommendation: a separate fix after 4.0 (the XRK GPS records and their own
  fixtures). The three Thunderhill logs would then be the real test Q1 asks for.*
- **Q4. The logger's own laps.** *Recommendation: show their count beside ours from the start (the
  only real-data check we have), but time laps with UltraLog's line on every log.*
- **Q5. Saved tracks (`tracks.json`, D10).** *Recommendation: yes; without it sector splits are
  placed again for every session.*
- **Q6. Lap channels in formulas, Find and filters** (`Lap number == 3`). It needs the formula
  binding to see computed channels, which changes every tool that evaluates a formula.
  *Recommendation: not in 4.0.*

## Not in this work

Predictive lap timing during playback, a track database, corner names, automatic splits per corner,
AiM GPS (Q3), lap overlay (Q2 decides), video.

## Tests

- Synthetic tracks (arcs and straights at a known speed profile, GPS at 1, 10 and 25 Hz inside a
  100 Hz log, with noise): lap times within 10 ms of the truth at 10 Hz and 0.1 s at 1 Hz; a lap
  0.5 s slower in one corner shows that 0.5 s appearing at that corner and staying.
- A hairpin and a figure eight: no false laps at the crossover, no delta jump between legs.
- A spin off the path: `NaN` while off, the right delta after.
- The pit lane: out and in laps marked and never best; a car parked 30 s in the pits gets no line.
- A road drive, a single pull and a point-to-point log with three runs: no line, no laps.
- The MLG GPS fixture: 18 complete laps with the line (the log starts just past the place the line
  goes), all the same time to within 10 ms, plus an out lap and an in lap.
- A gap: the Torque fixture's 30 s restart is never crossed.
- NaN in the chart, legend, hover, range statistics, CSV, scatter and histogram (D6).
- Lap channels re-made in place: same index, caches cleared, still in their plots; after an s/ms
  switch the delta is right.
- Saved tracks: a second session on the same path is offered the track; a different layout from the
  same line is not.

---
trigger: glob
globs: "**/src/analysis/pulls.rs, **/src/vehicles.rs, **/src/ui/pulls.rs, **/src/analysis/health.rs, **/src/ui/health.rs, **/src/analysis/spectrum.rs, **/src/ui/spectrum.rs"
---

### Pulls Contract (src/analysis/pulls.rs, src/vehicles.rs, src/ui/pulls.rs)

The seventh tool (`ActiveTool::Pulls`, Cmd+7): full-throttle pulls over RPM with estimated wheel
power. Design and differences: `docs/plans/2026-12-15-pull-finder-virtual-dyno.md`.

- **Power comes from RPM and one ratio per gear, never from the speed channel.** Real logs update
  speed far less often than RPM (2 Hz against 20 Hz in a Haltech dyno session). The ratio is the
  median of all steady pulls in that gear, or the car's own gear when within 8 %. Never fit a ratio
  per pull: power goes with its square, and two equal runs would differ.
- **Speed is late in many logs**, which reads as a ratio that is too low in low gears. `find_gears`
  finds one delay per log. Wheelspin can fit between two speed readings, so `before_jump` looks at
  RPM alone.
- **No guesses.** No car preset, no default drivetrain loss, a speed without a unit is not used, and
  a pull that slips or is shorter than two fitting windows gives no power. A wrong figure looks like
  a right one. The word *estimated* stays on the screen, in the exports and in MCP.
- **The fit is quadratic over a fixed RPM span**, the same for every pull. A straight line cuts the
  top off the curve. `edge` points (window cut by the end of the pull) are dashed.
- **State:** `PullsState::logs` is keyed by `load_id`; `forget` drops a log on close and on a
  time-unit switch. `pull_views` caches by the values of every input (cars, setups, ticks, smoothing),
  so a new input must join its key. Channels are mapped when a log is scanned, not on every frame.
  A pick refers to a car or gear by `id`, never by name, and to a pull by record, not by number.
- **Saving:** go through `change_pull_setup` / `change_vehicles`. While a mouse button is down they
  change memory only, and `settle_pull_changes` (once per frame) writes when it is up, so a dragged
  number is not saved on every frame.
- **Files:** cars in `vehicles.json`; the choices for a log in `pulls/<content id>.json`, found like
  markers but a separate file, because marker files are shared. `UltraLogApp::default()` has no
  `dir`, so tests never touch the user's files.
- **A scan ticks nothing.** `find_all_pulls` only scans; `settle_new_pulls` (called by the Pulls
  view and its Setup panel, never by MCP) shows a log's load problem and ticks the default pull
  the first time the view draws that log (`LogPulls::unseen`). An MCP read must not change the
  screen.
- **MCP setup (4.1.0):** `save_vehicle`, `delete_vehicle` and `set_pull_setup` go through
  `change_vehicles` / `change_pull_setup`, check every input before changing anything, and take a
  pull by number only at call time (stored as `GearPick` by record). Limits are the GUI's
  `number` ranges; change one and change both.
- **The setup card (4.2.0)** (`render_pull_setup_card`) is drawn above the plots while the first
  ticked pull has no power: one line each for the weight, the gear ratio and the speed unit, each
  with its fix. `PullView::cause` (`RatioCause`: `NoSpeed`, `NoUnit`, `NotSteady`) says why a ratio
  is missing; `no_power` turns it into the text. A car is **offered, never applied**: a car made
  for one log (`PullsState::last_car`) shows as *Use {car}* on the next log's row, and a log's car
  changes only on a click (`choose_pull_car`). The "no guesses" rule above covers this too.
- **The lower plot has a default channel** (`LogPulls::auto_channel`: boost, else lambda, from
  `starter_views::find_roles` at scan time). It is used until the user picks one
  (`PullsState::channel_picked`). *Show in the Log Viewer* and *Mark all* add it beside RPM.
  The plot has one axis, so the default is one kind for all ticked logs: when a ticked log has
  boost (`auto_boost`), a log with lambda only shows nothing there (`pull_channel_name`).
- **A number on the card or in the list must not remove its own field mid-drag**: the weight of
  a car without one is a draft until the pointer is up and the field has lost the focus, and the
  list's threshold control stays while a level is set by hand.
- **No pull found says what the scan saw** (`Found::top_throttle`, `Found::longest_rejected`,
  `pull_minimums`): the highest throttle and the longest run that was too short, with the
  threshold control beside it.
- **Section ids:** `pulls.advanced`, `pulls.weather`, `pulls.channels` (forced open while RPM or
  the speed unit is missing).
- **The export chart** uses `ChartModel::axes` (labelled value axis, X is not time) and `lower`. With
  both `None` the Log Viewer's sheet is drawn as before.

### Health Report Contract (src/analysis/health.rs, src/ui/health.rs)

The eighth tool (`ActiveTool::Health`, Cmd+8): checks that run on the loading thread after every parse
(`check_loaded`), with the result in `LoadedFile::health`. Design and differences:
`docs/plans/2026-12-15-log-health-report.md` (H1-H6, U1-U3, C1-C10).

- **Evidence, not a verdict.** A finding names its channel, limit, worst value and places. No text may
  say what is wrong with the engine. The file card line is the only sign: no toast, no window.
- **A check that did not run says why** (`Reason`), on the screen, in the copied text and in MCP.
  "Nothing found" may only list checks that ran.
- **Nothing is compared across a join or a gap**: use `Ctx::runs`, `Ctx::held` and `Ctx::rises`, which
  work per segment. 9 coolant jumps in the Haltech multi-log are all at joins.
- **Channels: by name, then the check's own test.** `name_candidates` does not look at values, unlike
  `suggest_mapping`, because a cranking log fails the usual RPM test. Short names go in
  `ChannelRole::exact_names`, never in a hint list (`ect` is inside "injector").
- **Counters** count rises only, with the engine in the state the check is about. Trigger errors at
  0 RPM and knock in the 2 s before a stop are not findings.
- **Limits are stored in °C, V, % and degrees** whatever the display units are, for all logs. A
  changed limit is applied by `settle_health_limits` when the mouse button is up.
- **A new check** needs: `Check` and `Kind` with ids, texts under `health.check` / `found` / `hint` in 15
  locales, and a run over `exampleLogs/` first. Every check of the draft gave false findings on
  real logs. `tests/integration/health_tests.rs` pins the real ones and the false ones.
- Picks per log are in `{config_dir}/health/<content id>.json`; `UltraLogApp::default()` has no `dir`.
- Call `refresh_health` after anything that changes a log's times or channels in place.
- **The hint is on screen** (4.2.0): *What this means* on a finding opens `health.hint.<kind>`
  under it (egui temp data by load_id and finding). *Change limit* is drawn only for a finding
  with a limit of the user's (`LimitRow::of`); it opens `health.limits` and marks the row for
  `FOCUS_S`. A new limit needs a `LimitRow`, its `health.limit_tip.<id>` and an arm in `of`.
  Section ids: `health.limits` (open by default), `health.channels` (closed; its summary counts
  the roles found, and the "did not run" hint opens it).
- MCP `get_health_report` takes `limits` and runs `health::run` with them without storing the
  report: `self.health.limits` is saved to `settings.json`, so no MCP setter may change it.
  `set_health_picks` goes through `change_health_setup`.


### Frequency View Contract (src/analysis/spectrum.rs, src/ui/spectrum.rs)

The *Frequency* button in the range bar opens a window with the amplitude spectrum of one selected
channel over the selected range. Design: `docs/plans/2026-12-16-frequency-view.md` (F1-F8, Q1-Q6).

- **A range is required.** The visible range changes on every pan and during tracked playback,
  which would mean a transform per frame.
- **Refused, never drawn wrong:** a range across a recording join, a time gap (the
  `health::cut_at_gaps` rule) or a filled stretch of the channel; fewer than 64 or more than 2^18
  grid points; a constant channel. A join can step a value with no time gap, and the step puts
  energy across the whole spectrum.
- **Order of work:** finite samples, ties averaged (Emerald), the update interval on these raw
  samples (`effective_update_interval`; after resampling every value differs), conversion, linear
  resampling at the median step, linear detrend, Hann, padding to 4× (next power of two),
  amplitude `2|X|/Σw`. Peaks: above 4 × the median of the band above 2/T and 5 % of the largest (Hann sidelobes are 2.7 %), at least 1.5 resolutions
  apart, never in the held band, parabolic on log magnitude. Fewer than 64 finite samples is refused.
- **Held values:** above half the estimated update rate the spectrum is greyed with a note, not
  hidden: the estimate counts value changes, so a coarse channel reads slower than it updates.
  The window always warns that a peak can be an alias (no anti-alias filter in a logger).
- **Units:** an affine display unit converts each sample; a reciprocal one (L/100km to mpg) keeps
  the log's unit, because its amplitude would depend on the level (`spectrum::is_affine`).
- **Cache:** one spectrum, keyed on load_id, file, channel, the range in the file's own time
  (offset folded in) and the unit. Channel indices shift, so `SpectrumState::clear` is called
  beside **every** `downsample_cache.clear()`. A new clear site must call both.
- Not in exports. MCP `get_spectrum` (4.1.0) calls the same `spectrum_for` in file time and the
  log's own unit, with `Refusal::id`; a channel not one value per record is refused there and in
  the window. *Copy* gives every bin at the unpadded spacing (1/T) as TSV. The window's channel pick is indices too and is dropped by `clear`.

# Range statistics, and smoothing and power functions in formulas

Status: approved by Cole 2026-12-15 with one change (the power functions read the log's own speed
unit, B2). Built on `release/4.0.0`, with no separate PRs; see `2026-12-15-roadmap-4.0.0.md`.

## Problem

Two gaps against MegaLogViewer HD:

1. **Range statistics.** MLV HD gives averages when you drag on the time scale. UltraLog's
   channel cards show only Min and Max of the whole log. The only way to get the mean of one pull
   is the MCP tool `get_channel_stats`.
2. **Formula functions.** MLV HD formulas have `smoothBasic`, `smoothFiltered`, `accelHp`,
   `aerodynamicDragHp` and `rollingDragHp`. UltraLog's filters live in the Analysis window, so a
   formula cannot smooth a value before it uses it, and cannot get a clean rate of change.

"PR A" and "PR B" below are the two parts. Neither needs the other.

## PR A: Range statistics

- **A1. Select with Shift+drag** on the plot, in single and stacked mode, also while cursor
  tracking is on. Plain drag still pans and right-drag is still egui_plot's box zoom.
  `allow_drag` is off while Shift is held or a selection is in progress, so releasing Shift
  mid-drag does not start a pan. Shift+drag does nothing while *Align at cursor* is picking.
  It must not set `chart_interacted`, or the initial zoom would change under the selection. Both
  places that set it on `dragged()` need the check: single mode and `render_single_plot`.
- **A2. A second way in.** A *Range stats* button beside the record counter uses the visible
  time range. It makes the feature findable and needs no modifier key. In stacked mode it reads
  the first plot that is not collapsed (stacked plots zoom independently).
- **A3. State:** `Tab::stats_range: Option<(f64, f64)>` in tab time (log A's time).
  Session-only. One range per tab, drawn on every plot of the tab with the `plot_selection`
  token and an edge line on each side. egui's own drag detection decides what is a drag (6 px);
  a second threshold would let one gesture set a range and move the cursor.
- **A4. Display in the channel cards.** With a range set, each card shows **Min, Mean, Max and
  Change** (last value minus first) for the range instead of the whole-log Min and Max. The jump
  buttons go to the range's own extremes. A line above the cards shows start, end, duration and
  the buttons *Zoom to range*, *Copy* and *Clear*. *Copy* puts a tab-separated table on the
  clipboard (channel, unit, min, mean, max, change, samples).
- **A5. Clear:** the *Clear* button, or Shift+click on the plot. With Shift held,
  `handle_chart_click` does not run, so the cursor does not move and playback does not stop. A
  plain click still moves the cursor and keeps the range. Escape does **not** clear it: Escape
  already stops playback, closes the top window and cancels *Align at cursor*, nothing consumes
  the key, and the shortcut handler is skipped while a clicked button holds focus.
- **A6. Full data, not plotted points.** Statistics read the stored column between two
  `partition_point` lookups on `times`, never the downsampled points. Non-finite values are
  skipped. The mean is the mean of the samples, as in `get_channel_stats`. A column that is not
  one value per record shows no statistics, as the chart does not plot it.
- **A7. Units.** Min, Max and their jump records are taken over converted samples, because fuel
  economy (L/100km to mpg) is a reciprocal and swaps them. Mean is the raw mean, then converted: a
  mean of per-sample mpg is not the economy over the range, and fuel cut (0 L/100km) converts to
  0 mpg and would pull it down. Every other conversion is linear, so the order does not matter.
  Change is converted last minus converted first. The whole-log cards have the same Min/Max swap
  for mpg today; PR A fixes them too.
- **A8. Compare (issue #98).** Log B's samples are those with `t + offset_s` inside the range. A
  channel with no samples in the range shows an en dash, not 0.
- **A9. Cache.** Statistics are computed when the drag ends, not on every drag frame, and held in
  `range_stats_cache`, keyed by file, channel, range in that file's own time (bits) and
  the channel's display unit. It is keyed by index, so it is cleared everywhere `downsample_cache` is cleared or
  remapped: file removal, both computed-channel removals and the assumed-time-unit switch.
- **A10. Range lifecycle.** `update_tab_time_range` clamps the range to the new span and drops it
  when nothing is left. `set_assumed_time_unit` drops it before that clamp runs, because the
  numbers are in the old unit. The MCP `set_time_range` command writes the tab range directly and
  skips the clamp; a range outside the data then shows en dashes (A8). Closing another file does not change it.

Not in PR A: dragging the range edges, statistics in the PDF/PNG export, a CSV "selected range"
option, standard deviation, and a new MCP command.

## PR B: Formula functions

| Function | Result |
|---|---|
| `smooth(x, seconds)` | Mean of `x` over a centred time window |
| `rate(x, seconds)` | Slope of `x` per second, least squares over a centred time window |
| `accel_hp(speed, mass_kg, seconds)` | Wheel power that accelerates the car, hp |
| `aero_hp(speed, cd, area_m2)` | Power against air drag, hp |
| `roll_hp(speed, mass_kg, crr)` | Power against rolling resistance, hp |
| `lb(x)` | Pounds to kg |

Example:

```
accel_hp("Vehicle Speed", 720, 0.5) + aero_hp("Vehicle Speed", 0.48, 1.4)
  + roll_hp("Vehicle Speed", 720, 0.015)
```

The car values are placeholders that show the syntax, not Mini specifications.

- **B1. Windows are in seconds, not records.** `smoothBasic` counts records, so its result
  changes with the log rate. A window of `s` covers `t - s/2` to `t + s/2`. It is centred, so it
  adds no lag. At the log edges it uses the samples that exist.
- **B2. Speed in the log's own unit** (changed at approval). Formulas read raw log values, so the
  functions must know the unit. Math that keeps the unit (a plain channel, with or without a time
  shift, `smooth`, `abs`, `max(Speed, 0)`, `A + B`) is read in the channel's own unit: km/h, mph,
  m/s, knots or ft/s. Math that can change it (`*`, `/`, `^`, `rate`) is read as km/h, so a hand
  conversion such as `Speed * 1.609344` is not converted twice. On a channel in another unit it
  must contain that conversion, or it is an error: `(A + B) / 2` on an mph log would otherwise be
  read as km/h. A channel with no unit, or with one that is not a speed, is an error that says
  what to write. A guess would give a wrong power with no sign of it. Mass is kg, area
  is m², and `lb()` converts pounds. 1 hp = 745.7 W.
- **B3. Physics.** With `v` in m/s:
  - `accel_hp = mass * smooth(v, s) * rate(v, s) / 745.7`
  - `aero_hp = 0.5 * 1.225 * cd * area * v^3 / 745.7`
  - `roll_hp = crr * mass * 9.80665 * v / 745.7`

  Negative acceleration gives negative power and is not clamped. The result is an estimate at the
  wheels. It ignores wind, road grade, wheel and engine inertia and weather correction. The help
  text says so. The virtual dyno, a later feature, handles pulls, gearing and correction.
- **B4. No existing formula changes meaning.** The names are *not* added to
  `RESERVED_NAMES`. They are functions only when a `(` follows, so a formula that uses a channel
  called `rate` without quotes still works. No formula with `rate(` was valid before, because the
  parser rejected the unknown function. `extract_channel_references` takes every word that is not
  reserved as a channel, so it must skip these names when optional whitespace and `(` follow, the
  same rule as the tokenizer. The skip ignores case, so `Rate(` gives "unknown function 'Rate'",
  as `Sin(` does today, and not "unknown channel".
- **B5. Evaluation.** These functions need neighbouring records, while the engine evaluates one
  record at a time. The compiler lifts each `smooth`, `rate` and `accel_hp` call out of the RPN
  as a *series call*: its first argument becomes a sub-expression, evaluated over the whole log
  into a column, and the call becomes a variable slot read from the result. Calls can nest; a formula
  can have 32 of them. `aero_hp` and `roll_hp` need one record, so they are ordinary functions. A formula
  with no series call runs through today's loop unchanged.
- **B6. Arguments.** The window must be a positive constant: a number or an expression of numbers.
  A channel there is an error. `smooth(RPM, 0.5)[-1]` is an error; shift inside the call:
  `smooth(RPM[-1], 0.5)`.
- **B7. Missing values.** Inside a series call, NaN and infinite samples are left out of the
  window. They are **not** turned into 0 first, which is what the engine does to a final result. A
  window with no finite sample gives NaN, and the final result rule then writes 0.0.
- **B8. Short windows.** `rate` needs two samples at different times. If the window holds fewer,
  it widens to the nearest record with a *different* time on each side. Without this, a 10 Hz log with a 0.05 s window
  reads 0 everywhere, which looks like a real answer. Equal timestamps (Emerald logs) are valid.
- **B9. Cost.** Both functions are one sliding pass, O(records) whatever the window. Running sums
  are rebuilt at intervals so rounding error cannot build up. `rate` accumulates times relative to
  an origin that moves at each rebuild: with absolute times near 10,000 s and a 0.05 s window, the
  least-squares sums cancel and lose most of their digits. Each series call holds one extra
  column while it runs.
- **B10. The time-unit switch must see them.** `refresh_time_shifted_computed_channels` evaluates
  again only formulas with an `@` shift. A formula with a series call depends on time too. The
  test becomes `formula_depends_on_time(formula)`, true for either. Without this, switching
  ms to s leaves `rate` wrong by 1000 with no error.
- **B11. Where it works.** Every caller in the app goes through `validate_for_log` and
  `evaluate_for_log`, which know the units: computed channels, the Histogram and Fuel Correction
  filters and the MCP tools. Times and columns of different lengths are an error for a series call.
- **B12. User interface.** Insert buttons in the formula editor, rows in the formula help, and the
  MCP tool descriptions. `formula_syntax` already colours any name before `(` as a function.

Not in PR B: a median function, trailing windows, and air density or grade arguments.

## Tests

- **Range statistics:** known values on a small log; NaN skipped; log B with an offset; a range
  outside log B; mpg mean with fuel cut, and mpg order; clamp and drop on a compare change; cache cleared on computed
  channel removal and on the time-unit switch; Shift+drag does not pan, move the
  cursor or set `chart_interacted`, in both plot modes.
- **Formulas:** `smooth` of a constant and of a straight line; `rate` of a straight line is its
  slope at 10 Hz, 100 Hz and with uneven steps, and past 10,000 s; nested calls; equal timestamps; NaN inside a
  window; every B6 error; a channel named `rate` with and without quotes; the time-unit switch.
- **Power:** constant acceleration from a synthetic speed trace gives `m * a * v` within 0.1 %.
- **Speed:** run `large_log_bench` before and after. Formulas without series calls must not slow.

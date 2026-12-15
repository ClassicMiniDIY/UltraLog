# Pull finder and virtual dyno

Status: approved by Cole 2026-12-15 (seventh tool, no default loss, no car preset) and built. For
4.0.0 (roadmap item 5). The differences from this design are in *As built* at the end.

## Problem

A tuner makes the same full-throttle run many times and changes one thing between runs. UltraLog has
no way to find those runs, and no way to draw two of them over RPM. Virtual Dyno, MegaLogViewer HD
and Datazap do this. `accel_hp` (roadmap item 1) gives power over time for one formula. It does not
find the pull, choose a smoothing that suits the log, or compare pulls.

## What the user gets

A seventh tool, **Pulls** (Cmd+7):

1. A list of every full-throttle pull in the open logs: start time, gear, RPM range, duration.
2. A chart over **RPM**, not time, with the ticked pulls on top of each other. Any channel can be
   drawn: AFR, boost, timing.
3. **Power and torque** on that chart after the user enters the car's mass. Without it the list and
   the channel overlay still work.

## What real logs showed

I ran a prototype on the example logs and on one full Haltech dyno session (3.5 hours at 20 Hz).

| Finding | Consequence |
|---|---|
| The dyno session gave 26 pulls. Speed per 1000 RPM fell into two groups, 16.3–16.4 and 20.4–20.8 km/h | Gears can be found from the log (P4) |
| That log writes speed twice a second, RPM 20 times. For one 6 s run with a 0.5 s window, peak power from speed was 38 hp and from RPM 32 hp; with 0.2 s it was 84 and 45 | Power comes from RPM; speed only gives the ratio, one per gear (D1) |
| One of the 26 gave 1135 hp from RPM and its ratio was off by 7 %, against 1–3 % for the others | A pull with an unsteady ratio is flagged and gives no power (P5) |
| On a clean rusEFI log with RPM and speed at 100 Hz, both sources gave 406–409 hp at 0.5 s and 402 hp at 1 s | The two methods agree when the data is good |
| Emerald and one MegaSquirt log have pulls but no speed channel | The user must be able to type the ratio (D2) |
| One car's throttle channel never passes 81 % | "Full throttle" is relative to the log (P1) |

The horsepower figures use an assumed 900 kg and no drag. They compare methods and are not a
statement about any car.

I also simulated pulls with a known power curve at 3 to 50 Hz with RPM noise, and compared ways to
get the slope. A straight-line fit (what `rate` does) over a wide window cuts the top off the curve,
and over a narrow one it reads noise as power. A **quadratic fit over 30–40 % of the pull** had an
average error of 1.4–3.4 % of peak in the noisy cases, and 0.3–0.4 % with clean RPM. The simulated
curve was smooth, gained 4000 RPM, and included the ends of the pull. A sudden boost step will be
rounded off more than that. 1200 RPM is 30 % of that pull (D4).

## Finding pulls

- **P1. Full throttle:** at or above 90 % of the highest throttle held for at least 0.5 s. (A
  percentile fails on an hour-long log with one short pull.) If that level is under 60 %, the tool says
  that the log has no full-throttle running. The user can type a threshold instead. The accelerator
  pedal is preferred over the throttle plate when a log has both, because the ECU can close the plate
  while the pedal stays down.
- **P2. A pull** is a run of samples at full throttle with RPM rising by more than 50 RPM/s
  (smoothed), over 1000 RPM. It lasts at least 1.5 s and gains at least 800 RPM. Gaps of up to 0.15 s
  or 1.5 sample intervals, whichever is longer, are bridged. It ends at a fall in RPM, a throttle
  lift, or a fuel or ignition cut when the log has that channel. The first 0.3 s gives no power,
  because the throttle is still opening.
- **P3. No throttle channel:** RPM alone, with a gain of at least 1500 RPM, and the list says that
  the throttle is unknown.
- **P4. Gear:** the change in speed per change in RPM over the pull (a line with an intercept). A
  speed channel that lags then shifts the intercept and not the ratio. Pulls within 4 % of each other
  get the same letter (A, B, ...). The log's own gear channel is shown as its most common value over
  the pull and decides nothing: in the 2025 Haltech log it changes 34 times inside one fourth-gear pull.
- **P5. Slip:** the pull is marked *Ratio not steady: clutch or tyre slip, or a bad signal* when the
  ratio drifts by more than 3 % from start to end, or when one part of the pull is more than 5 % off.
  An average error is not used: slip that grows to 4 % over a pull averages about 1 %. A marked pull
  can be overlaid and gives no power. Both limits are checked against the dyno session's 26 pulls
  before they are fixed. Steady slip cannot be seen, and the help text says so.

Channels come from `suggest_mapping` with new roles for pedal, speed and air pressure. The speed role
prefers the driven wheels, refuses names such as `Engine Speed`, `Idle Speed` and fan speeds, and
refuses a channel that is always 0. It does not judge by the median, which is 0 in a log with much
idling. All can be changed in Tool Properties.

## Power and torque

- **D1. Speed for the calculation is RPM × ratio.** RPM has finer steps and more updates. Power goes
  with the ratio squared, so a 2 % difference in the ratio is 4 % of power. The ratio is therefore
  **one value per gear, from all pulls in that gear together**, and saved with the car. It is never
  fitted per pull, or two equal runs would show different power.
- **D2. Typed ratio.** The user can enter km/h or mph per 1000 RPM, or let UltraLog work it out from
  gear ratio × final drive × tyre circumference. A log without speed needs this, and the user picks
  the gear for each pull. It is also the better choice when the speed sensor is not calibrated: 5 %
  wrong speed is 10 % wrong power.
- **D3. Formula**, with `v` in m/s and `ω` the engine speed in rad/s:
  `P = (M·a + ½ρ·CdA·v² + Crr·mass·g) × v`, where `M = mass × 1.04 + J·(ω/v)²`. 1.04 is the wheels and
  shafts. `J` is the inertia of engine, flywheel and clutch. It matters in low gears: with
  `J` = 0.10 kg·m² and 900 kg it adds about 4 % at 20.8 km/h per 1000 RPM, and about 30 % at 7.
  A fixed percentage would make first gear read far too low.
- **D4. Slope:** a quadratic fit in time over a window that covers a fixed RPM span: 1200 RPM
  (*Normal*), 700 (*Less*) or 1800 (*More*). The span is the same for every ticked pull, so a boost
  step is rounded by the same amount in each. The window needs at least 5 different RPM readings and
  widens until it has them. A pull shorter than two windows gives no power. The curve is interpolated
  to 50 RPM steps.
- **D5. Ends of the pull.** The window cannot be centred in the first and last half-window, and peak
  power is often there. That part is drawn dashed. If the peak is in it, the figure is shown as
  *at the end of the pull* and not as the engine's peak.
- **D6. Car:** mass with driver (required), CdA, rolling resistance (0.015), `J` (0.10 kg·m², marked
  as an estimate) and the gear ratios. CdA is empty until the user types it, and the curve is then
  marked *without air drag*. For CdA 0.6 m² that leaves out about 10 hp at 100 km/h. No car is
  preset: a wrong mass gives a believable wrong number.
- **D7. Cars are saved** by name in `vehicles.json` through `JsonLibrary`, never in `UserSettings`.
  The car and the gear chosen for a log are kept in `{config_dir}/pulls/<content id>.json`. They do
  not go in the marker file, because that file is also what users export and share.
- **D8. Torque** is `P / ω` at engine speed: wheel power referred to engine RPM, as dyno sheets
  show it. Units are hp and lb·ft, or kW and N·m, from a new `UserSettings` field.
- **D9. The result is called *estimated wheel power*.** A *drivetrain loss* field (empty) adds an
  *estimated crank* curve. There is no default loss, because no log can tell it.
- **D10. Weather correction** is off. *SAE J1349* can be turned on, and the export names it. It needs
  outside air pressure, temperature and humidity. Pressure can come from a barometer channel.
  Temperature is typed: an intake sensor after a turbo reads charge air, and 55 °C there would add 6 %.
  On a boosted engine the correction can be wrong in both directions, because the boost control
  already compensates, and the tool says so. Air density for drag uses the same values, or 1.2 kg/m³.
- **D11. Dyno logs:** on a dyno the rollers set the load, so mass and drag mean nothing. UltraLog
  cannot detect this. The tool says in one line under the chart: *For road and track runs on level
  ground. Not valid for a log from a dyno.* The overlay is valid for both.
- **D12. `accel_hp` in formulas stays as it is** and gives a lower number, because it leaves out all
  rotating mass and uses the speed channel. Its help text will point to this tool.

Errors UltraLog cannot see: slope, wind, a wrong mass. A 1 % slope changes the result by
`mass × g × 0.01 × v`, which is about 3.3 hp for 900 kg at 100 km/h. The help text says this and
tells the user to run both directions on the same road, in third or fourth gear. Comparing two runs
on one road is more reliable than either number.

## Overlay and other tools

- **O1.** Up to 8 pulls at once, from any open log. Colours come from `theme::series`; the legend
  names the log, the gear and the start time.
- **O2.** Two plots share the RPM axis: power and torque on top, one chosen channel below. Values at
  the pointer are shown for every pull.
- **O3.** Power is compared only between pulls that use the same car. The tool warns when the ticked
  pulls use different values (mass, CdA, `J`, ratios, smoothing), not only a different car name. All
  pulls share one scale per channel, on screen and in the export.
- **O4.** *Show in log* opens the Log Viewer at the pull and sets it as the statistics range.
  *Mark* adds a range marker. *Mark all* does it for the list.
- **O5.** Export as PDF or PNG through the ExportSheet, with the car, smoothing, correction and the
  word *estimated* on the sheet. CSV writes one row per 50 RPM step.
- **O6.** MCP: `find_pulls` (list) and `get_pull_curve` (one pull, in RPM steps).

## Code

- `src/analysis/pulls.rs`: detection, gear grouping, power. Pure functions, no UI.
- `src/vehicles.rs`: the car and its `JsonLibrary`.
- `src/ui/pulls.rs`: the tool. `ActiveTool::Pulls` is appended to `ActiveTool::ALL`, and the `KEYS`
  array in `handle_keyboard_shortcuts` grows by one.
- Results are cached by `load_id` and the car's values, not its name, and dropped on file removal and on a time-unit switch.
- The export needs real axes. `ChartModel` takes time on X and scales each series to its own 0..1,
  so a 100 hp and a 110 hp pull would draw as one line. It gets a general X axis and an optional
  shared, labelled Y axis. Today's chart export must not change.

## Not in this version

Finding slope from GPS altitude, coast-down measurement of drag, 0–60 and quarter-mile times,
averaging several pulls into one curve, and automatic dyno detection.

## Tests

- Simulated pulls with a known power curve at 3, 8, 20 and 50 Hz with RPM noise: average error under
  4 % of peak, and separate limits for peak power, peak RPM and the dashed ends.
- Speed averaged over each 0.5 s and delayed by 0.2 s gives the same ratio as clean speed, within 1 %.
- Two equal runs in one gear give the same power. First and fourth gear runs of one simulated car
  agree when `J` is right.
- Slip that grows to 4 % over a pull is marked and gives no power. Two gears get two letters.
- A gear change splits a pull; a throttle lift ends it; one missing sample at 3 Hz does not. A 6 s
  pull in a one-hour log is found.
- Example logs: `rusefi/rusefilog.mlg` gives one pull, about 3250 to 7450 RPM;
  `2025-03-06_0937pm_Logs658to874.csv` gives none (its two runs are at 73–87 % pedal; a typed 70 % finds them); `Log1118`, `Log1120` and `EM Log K3 idle` none;
  `EM Log MG ZS Turbo boost run` four, with no power until a ratio is typed and a gear is picked.
- mph, km/h and m/s logs of one run give the same power.

## Decisions for Cole (all three as recommended)

1. **Where it lives.** A seventh tool beside Fuel Correction (recommended): it needs its own chart
   over RPM and its own settings. The other choice is a window over the Log Viewer.
2. **Crank power.** Only when the user types a loss (recommended), or a default such as 15 %, which
   most people expect but no log supports.
3. **Car presets.** None (recommended), or an example Classic Mini entry the user must edit. The
   ratio calculator (D2) is included in both cases.

## As built

- **Speed delay (P4).** Instead of a line with an intercept, the tool finds one delay for the whole
  log (0 to 1 s): the one that makes speed ÷ RPM most steady inside the pulls. On the dyno session the
  ratios of a gear then agree within 1 % (2 % with the line).
- **Wheelspin ends a pull (P5).** The bad pull of the dyno session was 700 RPM of wheelspin in 50 ms
  at 5100 RPM, between two speed readings. The ratio test cannot see that. A pull now ends where RPM
  rises more than 6 times faster than its usual rate. One speed reading over 8 % off also marks a pull.
- **The 3 % and 5 % limits stay:** none of the dyno session's other pulls reaches them.
- **Car gears win over measured ones** when they are within 8 %, so a typed ratio corrects a speed
  sensor that is some % off without picking the gear for each pull.
- **Crank power is a switch**, *Wheels | Crank*, and not a second curve: with several pulls a second
  set of lines cannot be read.
- **A speed channel without a unit is not used** until the user says km/h or mph.
- **The curve of an export carries no separate peak-at-end note;** that part of the line is dashed.
- **The legend (O1)** names the pull number, and the log when there are several. Gear and start time
  are in the list. An export has no list of logs of its own, for the same reason.
- **Cars and gears have an id.** A log refers to them by id, so a renamed car keeps its logs and a
  new gear that gets the name of a deleted one does not take over its pulls.
- **A throttle channel of 0 to 1** counts as a fraction, and a log with coarse, repeated times works.

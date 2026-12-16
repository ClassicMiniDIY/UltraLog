# Starter views

Status: built on release/4.0.0 (2026-12-16) with the recommended answers to the questions below. For 4.0.0 (roadmap item 7).

## Problem

A new log opens on an empty chart. The user then finds 5 to 10 channels in a list of up to 1,081 and
builds the plots by hand. Plot layouts help only after the user has built one, and they store channel
names, so a layout from a Haltech log finds little in a Link log.

## What the user gets

The empty chart offers the views this log has channels for, as buttons: *Overview*, *Fuel*, *Boost*,
*Ignition and knock*, *Temperatures and pressures*, *Track*. One click builds the stacked plots. The
same list is in Tool Properties, above *Plot layouts*, to change view later.

## What real logs showed

I ran a draft of the rules on the 44 different logs in `exampleLogs` that load.

| View | Offered on | |
|---|---|---|
| Overview | 26 | |
| Temperatures and pressures | 25 | |
| Fuel | 23 | |
| Ignition and knock | 18 | |
| Boost | 11 | One is wrong: an engine that only cranks (V3) |
| Track | 5 | 3 AiM, RaceChrono, Torque |
| No view at all | 10 | 4 gearbox logs, 3 OBD logs with one or two sensor voltages, 2 Haltech logs with the engine off, 1 locomotive |

An idle view was in the draft. Only the Haltech logs have an idle channel that moves, so it is left out.

**The first draft also chose wrong channels.** Each one gives a rule:

| Wrong choice | Cause | Rule |
|---|---|---|
| `Internal Wideband 1 Calibration Resistance` as lambda, `Knock CLT Scaling` as coolant | The real channel is constant, so the next name in the list was taken | C2 |
| `sync: instant RPM` as RPM in a cranking log | Same | C2 |
| `E-Throttle 1 Target`, a gearbox `target`, as the lambda target | The word *target* alone is enough for the role today | C3 |
| A target without a measured lambda | The sensor is not connected | C3 |
| Injector duty twice in one plot | One channel fits two roles | C4 |
| MHD `Lambda bank 1` | It stays near 15.1 for the whole pull while bank 2 moves | C5 |

## The chart shows lambda and its target on two different scales

Today each channel is drawn from its own lowest to its own highest value. For two channels of
different kinds that is right. For a measured value and its target it is not: the lines can be in the
wrong order.

I compared the order of the two lines with the order of the two values, where they differ by more than
2 % and both are between 0.6 and 1.6 λ:

| Log | Records where the chart shows the wrong order |
|---|---|
| Haltech 2025-03-06 | 34 % of 168,425 |
| Link 2024-03-22 | 65 % of 10,764. Its target channel has readings from -49 to 4117 |
| Haltech Log1118 and Log1120 | 16 % and 9 % |
| ME221 2026-04-12 | 11 % |
| Tactrix, Speeduino-type 2026-04-12 | 2 % and 1 % |

I also saw it in the app. *Show in the Log Viewer* opened a lean place from the health report with
measured 13.8 and target 12.2, and drew the target above the measured line. A Fuel view with that
fault is worse than none, so this work includes the fix.

## Decisions

### Scale

- **S1. *Same scale* is a switch on each plot.** When it is on, channels in that plot with the same
  display unit share one range. It is off for plots the user makes, so nothing changes for them. Starter
  views turn it on. In single-plot mode the chart has one switch of its own, which a change of plot mode
  does not touch.
- **S2. The shared range is worked out in the display unit.** The chart scales raw values today, and two
  raw units can have one display unit (AFR and λ, K and °C). With the switch on, each point is converted
  before it is scaled. Lambda and AFR count as one unit. A lambda or target channel without a usable unit
  is converted by its values, as Health does: the Speeduino-type log gives AFR the unit `O2` and its
  target none.
- **S3. The shared lambda range is the range of the data, cut to 0.6 to 1.6 λ** (what the health report
  calls usable). A sensor in free air reads up to 5 λ and would press the useful part flat. A value outside
  runs along the edge of the plot. That needs a new limit in the chart, which today draws such a line
  outside the plot, where nobody sees it. The legend and cards keep the real values.
- **S4. Health uses it too.** In stacked mode *Show in the Log Viewer* puts a value and its target in a new
  plot of their own with the switch on, so it does not change a plot the user built. In single-plot mode it
  turns the switch on only if the chart was empty.
- **S5. Log compare:** a pair shares a range today. With the switch on, the pair joins the shared range.
- **S6. Exports** use the same function as the screen. The chart export draws all plots as one chart, so it
  looks up the plot of each channel to find its range.
- **S7. Saved layouts keep the switch.** That is a new field in `plot_layouts.json`, so its format goes to
  version 2. 4.0.0 reads version 1, and its first save of any layout writes version 2. After that an older
  UltraLog still reads the layouts but cannot change them.

### Channels

- **C1. Views store roles, not names.** The roles and name rules of the table tools, Pulls and Health are
  used. New roles: ignition timing, intake air temperature, boost target, boost control output, oil
  pressure, oil temperature, lateral G, longitudinal G, brake.
- **C2. Only the best name.** A constant channel is left out. Another is taken only when its name fits
  equally well, never a weaker one. Health keeps its own rule: it may take a weaker name, because it tests
  the values. So the two can differ, and S4 shows the channel Health used.
- **C3. A target needs a name that says lambda or AFR,** and is shown only beside a measured lambda. Short
  trim needs a name that says so too: Haltech `O2 Control State` is a set of flags, not a trim.
- **C4. A channel is in a view once.**
- **C5. Lambda must pass the health report's test of the values** for a working sensor, within C2.
- **C6. The user's channel picks count.** A pick made in Health for this log is used here, also the pick
  *None*.

### Views

A plot without channels is left out. *Offered when* is on top of that.

| View | Plots | Offered when |
|---|---|---|
| Overview | RPM, speed · pedal or throttle · MAP · lambda, target | 3 of RPM, speed, throttle, MAP, lambda |
| Fuel | lambda, target · short and long trim · pulse width, duty · RPM, MAP | Lambda, and RPM or MAP |
| Boost | MAP, boost target · boost output · RPM, pedal or throttle | See V3 |
| Ignition and knock | timing · knock timing, knock count · RPM, MAP | Any of the first three |
| Temperatures and pressures | coolant, oil, intake air · oil and fuel pressure · battery · RPM | Any temperature or pressure |
| Track | speed, gear · pedal or throttle, brake · lateral and longitudinal G · RPM | Either G channel |

- **V1. A view replaces the channels and plots of the tab,** like a plot layout. Log B stays, and its
  partners come back. The plots share the height of the chart.
- **V2. Nothing opens by itself.** The user clicks.
- **V3. Boost needs boost:** MAP above 110 kPa absolute for half a second with the engine above 1500 RPM. A
  boost target that moves is not enough: the Haltech one reads 117 kPa at cruise. It counts only in a log
  without MAP, as in the MHD log.
- **V4. A view is not saved anywhere.** To change one, the user applies it, edits the plots and saves a plot
  layout as today. Views cannot be edited or deleted.
- **V5. No views, no buttons.** The empty chart then shows the text it shows today.
- **V6. Worked out once per log,** when the empty chart or the list first needs it, and again after a
  changed pick, field name or time unit. The draft took up to 116 ms on the largest channel list in a build
  without optimization.

## Not in this work

- Views for Histogram and Scatter Plot.
- Making your own role-based views.
- MCP commands. Plot layouts have none either.

## Tests

- The chosen channels and offered views of one log per format, as fixed lists.
- The wrong choices in the table above stay away.
- The order of the lines matches the order of the values on the Haltech log, on screen and in an export.
- AFR against a target in λ, and °C beside K, land on the right height with every unit preference.
- With the switch off, every plotted point is the same as before.
- A version 1 layout file loads, and a layout with the switch on survives a save and a load.
- Applying a view with log B open brings the pairs back.

## Questions for Cole

1. **Are these six views the right ones?** Recommended: yes.
2. **Fix the lambda scale as described, with the switch on each plot?** Recommended: yes, off for the plots
   people build themselves. The other way is to always share the scale for lambda and its target, with no
   switch. That also corrects charts people have already, but changes how they look.
3. **Should a new log open on Overview by itself?** Recommended: no, buttons only.

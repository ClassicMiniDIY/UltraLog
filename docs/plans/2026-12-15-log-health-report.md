# Log health report

Status: approved by Cole and built 2026-12-15, with the recommended choices. For 4.0.0 (roadmap
item 6). Differences from this text are in "As built" at the end.

## Problem

A user opens a log and has to know where to look. A long log can hold a lean run or a fuel pressure
drop that nobody sees, because nobody plotted that channel at that minute. UltraLog has the parts to
find these places (channel roles, steady gates, find by condition) but the user must ask each
question.

## What the user gets

After a log opens, its card in the Files panel says *3 things to check*. A click opens the report:

1. One line per finding: what, how bad at worst, how many places, total time.
2. Arrows to step through the places. *Show in the Log Viewer* opens the place with the channels the
   check used, and sets the statistics range.
3. A list of the checks that ran and found nothing, and of those that could not run, with the reason.

## What real logs showed

I ran draft checks on 25 logs from 14 formats. A reviewer then ran the conditions of this document
again. These are the results with the corrected rules.

| Log | Finding |
|---|---|
| Haltech 2025-03-06 (75 min, 217 recordings) | Fuel pressure is normally 36 kPa above the ECU's expected value. From 3195 s to 3866 s it falls by more than 10 % of the expected value, 51 times, 542 s in total. Near 3270 s it is about 100 kPa lower than usual and the fuel trim is near +12 % instead of below 0 |
| Same log | 31 lean places under load, 29 s in total. 6 recordings start with no wideband reading for 7 to 15 s. The check-engine lamp comes on 3 times, two of them at the start of one of those 6 |
| Speeduino-type log 2026-04-12 (in the `megasquirt` folder) | At full throttle the AFR reads 16.8 to 17.8 for over 2 s against a target of 12.6. 27 places, 51 s in total |
| Haltech dyno session 2024-04-16 | Injector duty is above 85 % 18 times, 33 s in total |
| `speeduino.mlg`, rusEFI `Log1` | The engine is only cranking: 207 to 213 RPM for nearly the whole log, and 66 RPM. The sync loss counter goes from 103 to 190, the trigger error counter from 491 to 544 |

The log cannot say whether a lean reading is the mixture or the sensor. The report says what the
channel read, and not what is wrong with the engine.

**The drafts also gave false findings.** Each one gives a rule:

| False finding | Cause | Rule |
|---|---|---|
| Oil pressure 0 for a whole rusEFI log | No sensor connected | H2 |
| 100 V and 23 V batteries (Speeduino `Gbattery`, Emerald) | A percent channel; a channel whose scale is not confirmed | H3 |
| ME221 lean under load | `Fuel Lambda Mod` is a correction and `O2 Val` a voltage, not the reading | H3 |
| MHD N55 bank 1 lean for a whole pull | The channel stays at 15.1 while bank 2 goes to 12 | H3 |
| Coolant jumps of more than 10 °C | All 9 are where the Haltech file joins two recordings | H4 |
| 80 wideband "dropouts" in the Haltech log | The sensor was out of range (above 2 λ), usually with the throttle closed | C8 |
| 206 s "under load" with the throttle closed | MAP in mbar read as kPa | U2 |

## Principles

- **H1. Evidence, not a verdict.** A finding names the channel, the limit, the worst value and the
  time. The report never says that an engine or a log is healthy. With no findings it says
  *Nothing found by the 7 checks that could run*.
- **H2. A check without data does not count as passed.** No channel, or a channel with one value for
  the whole log, is in the *could not run* list with that reason. Counters and lamps are the
  exception: for them a constant value means that nothing happened.
- **H3. A channel must look like what the check needs.** Unit and usual value must fit (battery:
  volts, middle value 9 to 16). A lambda channel that does not move while throttle and load do is not
  used, and the report says so. The user can pick the channel for each role, as in Pulls; the pick
  is saved with the log.
- **H4. Nothing is compared across a join or a gap.** See P1.
- **H5. The ECU's own figures come first:** its lambda target, its expected fuel pressure, its knock
  and error counters. A fixed limit is used only where there is none, and is shown and editable.
- **H6. One line per check, not per place.** The Haltech log has 31 lean places. They are one finding
  with 31 places.

## Terms the checks share

- **U1. Running.** RPM above 400, or above half the idle speed if that is higher. The time starts
  when RPM rises past the limit. A recording that starts above the limit counts as already running:
  216 of the 217 Haltech recordings do, and half of them are shorter than 12 s. One sample above the
  limit does not count, because a sync loss can make RPM jump.
- **U2. Under load.** RPM above 1500, and either MAP at 90 % of the outside pressure or more, or pedal
  or throttle at 70 % or more. This must have been true for 0.5 s, and no fuel or limiter cut may
  have been active in that time. MAP is first changed to absolute kPa with the gauge and unit rules
  of Fuel Correction, extended with mbar. Outside pressure is the barometer channel, else 101.3 kPa.
  At altitude an engine without boost never reaches that, so the throttle half finds it.
- **U3. Usable lambda.** Between 0.6 and 1.6, and not a filled reading (P2).

## Checks

*Check* findings count on the file card. *Note* findings are shown in the report only.

| # | Check | Condition | Kind |
|---|---|---|---|
| C1 | Lean under load | Measured over 10 % above the target for 0.5 s, under load, with usable lambda. The two are compared in the same unit. Without a target: lambda above 1.05, and not at all if the middle value under load is above 1.1 (diesel or lean-burn) | Check |
| C2 | Injector duty | Above 85 % for 0.1 s | Check |
| C3 | Fuel pressure | Lower than expected by more than 10 % for 1 s, running for 2 s, after the log's usual difference is taken off. The usual difference is the middle value while running. If it is over 20 % of the expected value the check does not run | Check |
| C4 | Knock | The ECU's knock counter goes up, or it takes out more than 3° of timing for knock. Never from the noise level | Check |
| C5 | Coolant | Above 110 °C for 3 s, running for 60 s or in a recording that started running. Between 105 and 110 °C it is a note, because some engines run at that temperature | Check |
| C6 | Battery | Below 12.0 V or above 15.5 V for 1 s, running for 5 s. From 12.0 to 12.5 V it is a note, because some cars let the battery fall on purpose | Check |
| C7 | Trigger and sync errors | A counter goes up while RPM is above 0. Below 400 RPM the line says *while cranking* | Check |
| C8 | Sensor without a reading | No reading for over 1 s and over 10 times the channel's usual interval (P2), at the start of a recording or after a normal reading. After a lambda above 2 it is *out of range* and goes to C10 | Check |
| C9 | ECU warning lamp | The check-engine or engine-protection channel turns on, or is on when the recording starts | Check |
| C10 | The log itself | Gaps over 1 s, joined recordings, an assumed time unit, time with lambda out of range, a lambda channel that does not move, lambda slower than 2 readings a second | Note |

- **C1.** The limits come from a sweep on the Haltech log. 90 kPa, 10 % and 0.5 s gave 40 places
  before the lambda and fuel-cut rules, and 31 with them. 70 kPa gave 104, many in part-throttle
  transients.
- **C4.** The MHD log shows timing taken out on 5 cylinders: 3.0° on four and 3.3° on one. So it gives
  one finding. No log we have shows a knock counter that moves, so that half is tested with made-up
  data only. Timing taken out in fuel cut (rusEFI `DFCO: Timing retard`) is not knock.
- **C7.** The two logs with trigger errors are both of a cranking engine. That is where this
  check helps most, so it must not wait for a running engine.
- **C9.** Only lamps and severity channels. Haltech `Engine Limiting Function` changes in every
  fuel cut (63 times in one log), and the rusEFI warning counter went up 93 times in 17 s with no
  known meaning. Neither is used.

## What the parsers must add

- **P1. Recordings.** A Haltech export can hold many recordings, and the parser drops the `Log :`
  lines between them. `Log` gets a list of record numbers where a recording starts. MSL and Torque
  know their own restarts and fill it too. Pulls and the table tools do not change in this work.
- **P2. Filled readings.** Parsers repeat the last value when a channel has no reading, so a lost
  sensor looks like a steady one. In the Haltech log 185 stretches of wideband "no reading" (15,773
  records) are hidden this way. The Haltech parser gets a list, per channel, of the stretches of
  1 s or more that it filled from the "no reading" code. That gives 86 in this log: 80 are the sensor
  out of range and 6 are at the start of a recording. Shorter ones are not kept, because one 2024 log
  has the code on 99 % of the wideband rows, between slow readings. Blank cells do not count: slow
  channels are blank on most rows.

Other formats have no such code. There C8 is in the *could not run* list.

## Where it lives

- **L1.** An eighth tool, *Health* (Cmd+8), beside Pulls. The file card links to it. The settings of
  the report (channels, limits) are in Tool Properties.
- **L2.** The checks run on the loading thread after the parse, so the window does not wait. Finding
  the channels took 49 ms on a 770,036-record log that loads in 321 ms. The draft rules for C1 and C3 took
  11 ms on 223,559 records. The result is kept per open log and worked out again when a channel, a limit or the assumed time unit changes.
- **L3.** No window opens by itself and there is no toast. The line on the file card is the only
  sign. *Check logs when they open* in Settings turns it off.
- **L4.** Limits are for all logs, saved in the settings: lean 10 %, duty 85 %, fuel pressure 10 %,
  knock 3°, coolant 110 °C, battery 12.0 and 15.5 V. They are stored in these units and shown in the
  display units, so a change of units does not change a limit.
- **L5.** *Mark all* puts range markers on the places of a finding (at most 100, as in Find).
- **L6.** *Copy as text* for a forum post or an email. No PDF in this version.
- **L7.** MCP: `get_health_report`, with the checks that could not run and their reasons.
- **L8.** While two logs are compared, each has its own report.

## Code

- `src/analysis/health.rs`: the checks. Pure functions from channels, limits, joins and filled
  stretches to findings. `find::places` supplies the runs of records.
- `src/ui/health.rs`: the tool. `ActiveTool::Health` is appended to `ActiveTool::ALL`.
- Roles come from `suggest_mapping`. New roles: battery, knock count, knock retard, trigger
  errors, warning lamp. `Lambda` gets a veto on `lambda mod`, which also corrects the suggestion in
  Fuel Correction for ME221 logs. Only that text: `mod` alone would also refuse "Mode" and "Module".
- Channel picks are saved like those of Pulls, by the log's content.

## Not in this version

Oil pressure: no log says what is right for the engine, so it needs a limit per car. A fuel trim at its
limit: the draft took open loop for a trim that does not move. Both can follow later. Also not
included: advice on what to repair, a score or a grade, limits per car, checks
written by the user (Find does that for one formula), exhaust temperature, comparison with earlier logs, and fuel pressure without
an expected value.

## Tests

- Each check on made-up data: just under and just over the limit, shorter and longer than its time,
  across a join, during a cut, and with a channel that is missing, constant or full of NaN.
- Haltech 2025-03: C3 51 places, first at 3195 s. C1 31 places. C8 6 places, first at 471.9 s. C9 3
  places, at 945.9, 2272.6 and 2468.8 s. No coolant finding.
- Speeduino-type log 2026-04: C1 first at 281.5 s. `Log1.mlg` and `speeduino.mlg`: C7 while cranking.
  MHD: C4 on one cylinder. The Haltech trigger errors at 448.8 s are at 0 RPM: no finding.
- No finding from the false ones above: rusEFI oil, Speeduino `Gbattery`, Emerald battery, ME221
  lambda, MHD bank 1.
- The Haltech parser lists its 217 recordings and filled stretches, and its values do not change.
- Loading time of the 500 MB benchmark log before and after.

## Decisions for Cole

1. **Where it lives.** An eighth tool with a line on the file card (recommended), or a window that
   opens from the file card. The window needs less space but cannot stay open beside its settings.
2. **When it runs.** By itself after every load (recommended), or only when the user asks. By itself
   is the point of the feature: it finds what nobody asked about.
3. **Limits.** One set for all logs (recommended for now), or a set per saved car from the Pulls
   tool. Per car is what oil pressure needs, but a log has a car only after the user picks one.
   If you want oil pressure in this version, choose per car.

## As built

- **Wideband without a reading at the start of a recording is a note**, not a check (C8). All 6
  places in the Haltech log are of this kind: the sensor was probably still warming up after a
  restart. Any other sensor at a start, and any sensor after a normal reading, stays a check.
- **P1 and P2 are on `ColumnStore`**, not on `Log`: `start_recording()` / `recordings()` and
  `add_filled()` / `filled()`.
- **C3 finds 60 places, not 51**, with the same total time (542 s). The draft script joined places
  across a join; H4 does not allow that.
- **C4 ignores the 2 s before the engine stops.** The DynamicEFI log counts 2,502 knock events while
  the engine stalls.
- **C8 also reads** temperature, pressure, throttle and pedal channels that are in no role. A channel
  without a reading on over 90 % of the records is a sensor that the car does not have.
- **Channels are found by name first** (`name_candidates`), then by the check's own test of the
  values. `suggest_mapping` drops a channel with unusual values without a reason, and the report must
  say why a check did not run. RPM is the case that matters: a cranking log has a middle RPM of 66.
- **Short names** such as `ECT`, `MIL` and `KnkCt` are matched only as the whole name.
- `Lambda` also refuses `axis` (rusEFI `afrTableYAxis` is a table axis), `Rpm` refuses `sampling`, and
  `CutActive` refuses `table`.
- **Time.** 63 ms for the 223,559-record Haltech log and 2 ms or less for most others, on the loading
  thread. The load itself did not change: 0.9 s for 830,000 × 100 before and after.

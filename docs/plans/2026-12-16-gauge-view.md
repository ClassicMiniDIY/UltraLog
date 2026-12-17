# Gauge view

**Dropped by Cole (2026-12-16): not built, not planned.** Kept as a record of the design.

Status: questions answered by Cole (2026-12-16), all as recommended: Q1 a panel widget off by
default, Q2 the selected channels, Q3 dial and bar, Q4 zones from the Health limits only, Q5 log
A's needle with the other logs as text. Revised after a skeptical review the same day. For 4.0.0 (roadmap item 12). A short design: it adds one data-panel widget and changes no
data.

## What it is for

MegaLogViewer HD, MoTeC i2 and Race Studio show dials beside the plot. While the log plays or
the cursor is dragged, a dial reads faster than a number in a legend: the eye takes the needle
angle, a bar's length, or a zone colour without reading digits. UltraLog shows the values at the
cursor only as text (the legend and the channel cards).

## Design

**G1. A data-panel widget, "Gauges".** The right-hand data panel already hosts widgets through
`DataWidget` (`src/ui/widgets/mod.rs`); the Track Map is the only one. Gauges is a second widget
(`src/ui/widgets/gauges.rs`), so it gets the panel's header, hide/restore, split and per-tab
state with no new layout code.

- **It must not open the panel on every log** (see Q1). Today a log without GPS opens no panel;
  the panel's default is 40 % of the width (minimum 260 pt). Gauges is therefore *off* until the
  user turns it on (View → Gauges, or the panel's + button), and then available only while the
  tab has a gauge to show. The choice is per tab, like the Track Map's.
- **It goes first in `registered()`** and takes the height its grid needs. The Track Map claims
  all remaining height (minimum 160 pt) inside one vertical scroll area, so a widget after it
  would sit a full viewport down.

**G2. The gauges are the tab's selected channels** (see Q2). One gauge per compare group or
lone channel, in `selected_channels` order (card order, not plot order, on purpose), at most 12
(then "12 of 15 channels shown"). The needle is the group's first member by letter, so a channel
only log B has still gets a gauge, its needle labelled `B`. A channel whose column length differs
from its file's `times` (an unevaluated computed channel, a short analysis-derived one; the
`channel_series` test) gets no gauge. Adding or removing a channel changes the gauges at once.
An empty tab shows one line: "Select channels to see gauges."

**G3. Two kinds: dial and bar** (see Q3). A dial is a 240° arc with a needle and the value in
mono below; a bar is a horizontal bar with the value at its right. The default is a dial for
RPM, speed and boost/MAP (by `ChannelRole` suggestion: `Rpm`, `VehicleSpeed`, `Map`) and a bar
for everything else; a right click on a gauge switches it. The choice is per tab, keyed by
channel name, and not saved.

**G4. Range: the whole-log minimum and maximum, in display units**, widened to round ticks (1, 2,
2.5, 5 × 10ⁿ). The extrema come from `minmax_cache` (`get_channel_extrema`), which holds *raw*
values: each end goes through `convert_value` and the two are then ordered, because L/100km to
mpg is a reciprocal and swaps them (the whole-log cards do not swap them today: a bug of the same
class, fixed with this work, not copied). A group's range is the union of its members' converted
ranges, never of raw ones (`pair_y_range` unions raw values, which is wrong when one log stores
Kelvin and the other °C). A constant channel gets ±1 around its value; a channel with no finite
value has no range and shows only an en dash. *Same scale* is not applied: AFR and λ in one plot
get their own dials.

**G5. Zones only where UltraLog already has a limit** (see Q4). The Health limits
(`health::Limits`, stored in °C, % and V) mark a warning band on coolant (above `coolant_c`),
injector duty (above `duty_pct`) and battery (below `battery_low_v`, above `battery_high_v`),
converted to the display unit (coolant through `to_celsius`'s inverse first: Haltech stores
Kelvin). The channel for each role is the one the Health report used for that log (the first
per role). A zone is a mark on the scale, not a finding: it does not apply Health's running gates
(coolant only with the engine running, battery only above 5 V), so it can light while cranking,
and the gauge says nothing about the engine. No knock zone: Health reads retard as `abs` for some
names and `-value` for corrections, and one zone rule would be wrong for one of them. With Health
off for the log (`health.auto`), there are no picks and no zones. No other channel gets a zone:
no guessed redline or boost limit. A value in a zone draws in the status colour with its word
(`Status`), never colour alone.

**G6. Value at the cursor, as the legend reads it.** `UltraLogApp::record_at` (nearest sample,
`None` outside the log's span, R4) at the tab's cursor time; converted through
`unit_preferences`. No cursor, outside the span, or a NaN sample (lap channels are NaN outside
full laps): the needle parks at the minimum, greyed, and the value is an en dash. During playback the cursor moves each frame and the panel repaints with
it; nothing new drives the repaint.

**G7. Compare: log A's needle, the other logs as text** (see Q5). Under log A's value, one mono
line per compared log of the group: `B 5 820`, `C 6 010` (blank outside that log's span). A
second and third needle on one dial are hard to read and a bar cannot show them.

**G8. Look.** Tokens only (Theme Contract): the arc and bar track `line_control`, the needle and
fill the channel's series colour (`channel_style`, so a gauge matches its line), values in
`DATA` mono, the name in `ui`. Gauges wrap in a grid of 2 or 3 columns by panel width; a dial is
at least 120 pt wide.

**G8a. Cost.** Per frame: one extrema lookup, one `record_at` search and one conversion per
gauge. The role defaults (G3) and the Health channel per role (G5) are looked up once per log
and cached by `load_id` in `DataPanelState::gauges`, dropped where `StarterViewsState::views` is
dropped (`refresh_health`, the time-unit switch, file removal).

**G9. Out of scope.** Gauges are not in exports or MCP (both already give values at the cursor
as text). No saved gauge layouts, no peak-hold needle, no shift light, no user-set ranges or
zones. Each can follow later without changing G1-G8.

## Tests

- Ticks: `nice_range` for a range of signs and sizes; a constant channel.
- Zones: a coolant channel in Kelvin (Haltech) gets its zone at `coolant_c` converted; a channel
  with no Health pick gets none.
- The value at the cursor equals the legend's for log A and log B (same `record_at`).
- A computed channel that is not one value per record gets no gauge; removing a channel removes
  its gauge.

## Questions

- **Q1. Where and when.** A data-panel widget, off until turned on per tab (recommended: the
  chart keeps its width), a data-panel widget shown whenever channels are selected (every log
  opens the panel at 40 % width), or a view of its own in the tool switcher (a tenth tool; the
  chart is not visible with it)?
- **Q2. Which channels.** The tab's selected channels (recommended: nothing to keep in step), or
  a separate pick list for the gauges, with a default set from channel roles?
- **Q3. Kinds.** Dial and bar, chosen by role and switched by right click (recommended), dials
  only, or bars only?
- **Q4. Zones.** Only from the Health limits for coolant, duty and battery (recommended: no
  guesses), none at all, or also a zone the user sets per gauge (a saved setting, more UI)?
- **Q5. Compare.** Log A's needle with the other logs as text (recommended), or one needle per
  log on the same dial?

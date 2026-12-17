# Compare more than two logs

Status: questions answered by Cole (2026-12-16): Q1 three logs, Q2 stroke per log, Q3 an
offset per log against A, Q4 a pick adds the match from every log, Q5 no B switcher. Built on
release/4.0.0 (2026-12-16). For 4.0.0 (roadmap item 11). Builds on the two-log compare of
issue #98 (`docs/plans/2026-10-25-log-compare.md`, decisions D1-D5 and rules R1-R4). Revised after
a skeptical review (2026-12-16): three logs instead of four, stable letters, the two-log sites
that compile unchanged listed by name, Health, the menu and the pending-open flow added.

## Problem

A tab can overlay one second log (log B). A tuner who makes three runs after changes (base, +2°
timing, +4° timing), or compares this session with older ones, must open several tabs and flip
between them. MegaLogViewer HD, MoTeC i2 and AiM Race Studio all overlay more than two logs.

## What exists today

- `Tab::compare: Option<CompareState>`: one file index, its offset, the Align-at-cursor pick and
  the A | B list switch. `LogRole` is `A` or `B`.
- A **pair** is an A and a B channel with the same `color_index` (`Tab::partner`). It shares one
  y range (R1) and counts as one channel against the caps (R2).
- Log B is drawn in its pair's colour, dashed (`theme::compare_series`). Legend, direct labels,
  cards, CSV and PDF/PNG exports carry an `A · ` / `B · ` tag.
- About 180 places name the second log (`compare_file()`, `.compare`, `LogRole`, `time_offset`,
  `partner`, `log_tag`): `app.rs` 81, `state.rs` 41, `export.rs` 12, then tool properties,
  channels, the export sheet, theme, starter views, chart, range statistics, markers, laps,
  histogram, health, layouts, menu, IPC.
- Tools that read log B today: the Log Viewer, markers, range statistics, laps (a lap of B as
  the reference), Health (B's report under A's, `health.rs` ~478), starter views and plot layouts
  (B stays chosen), the File menu's *Compare with* (one choice). Scatter, histogram, the table
  tools, Pulls, Knock Map and the track map read log A only.

## Proposal

### Model

- `Tab::compare: Option<CompareState>` becomes `Tab::others: Vec<CompareLog>`, at most
  `MAX_COMPARE_LOGS` = 2 (three logs with A; Q1). `CompareLog { file_index, offset_s, letter }`.
- **Letters are stable.** A log gets the lowest free letter (B, then C) when it is added and
  keeps it until it is removed. Removing B leaves C as C; the next log added takes B. Its stroke
  and tag never change while it is open. `LogRole` becomes `LogRole::A | LogRole::Other(letter)`.
- The pick and the list switch move to the tab and name a **file index**, never a position:
  `align: Option<AlignPick { file_index, target }>`, `list_file: Option<usize>` (`None` is A).
  Both are cancelled or reset when their file leaves the tab.
- Helpers: `compare_files()`, `time_offset(file)` (same signature), `accepts_file(file)`,
  `is_comparing()`, `letter_of(file)`. `compare_file()` is removed so the compiler lists every
  direct use.

### Groups instead of pairs (D5, R1, R2 generalised)

- A **group** is the selected log channels with one `color_index`, at most one per log. Members
  are looked up by slot, without allocating (`Tab::group_members(slot) -> impl Iterator`).
- Adding an A channel adds its match from **every** other log (normalized name, first match, as
  today; Q4). Adding another log's channel joins the group of a selected channel with the same
  `pair_key` that has no member from that log, whichever log that channel is in (so B and C
  channels group without an A channel), else it takes a free slot.
- **One y range per group** (R1): the union of every member's min/max, whatever members are
  left (a group whose A channel was removed keeps one range for B and C).
- **Caps** (R2): a group counts as one unit against `MAX_CHANNELS` and `MAX_CHANNELS_PER_PLOT`.
  `MAX_TOTAL_CHANNELS` (stacked mode, 60 units) counts **series**, not groups, while three logs
  are compared, so the most lines drawn stays at today's 120.
- Computed channels are never grouped (R3).

### Sites that compile unchanged but assume one other log

These keep their signatures, so the compiler will not flag them. Each is rewritten in step 1:

- `Tab::channel_units` (`state.rs` ~1330): counts distinct slots, not "A, or B without partner".
- `joins_a_pair` (`app.rs` ~2082, used at ~1739 and ~1999): "joins a group that has no member
  from this log".
- `attach_partner` (`app.rs` ~2142): returns early when the A channel has any partner, so C would
  never join. It fills every missing log of the group.
- `unpaired_match` (`app.rs` ~2129): "the group has no member from log X".
- `log_tag` and the card's "not in B" note (`channels.rs` ~88, ~255): names the logs a group is
  missing (`not in B, C`); the locale key takes the list.
- `pair_y_range`: the union over the group.

### Drawing (D2)

- The colour is the group's; the **stroke is the log**: A solid, B dashed, C dotted (Q2). These
  are the three strokes the chart and export already have, so no new stroke.
- Every value at the cursor and in the hover readout goes through `record_at` (R4) per log.

### Choosing logs and aligning them

- The Compare row in Tool Properties becomes a list: one line per other log (letter, file name
  and badge, offset with nudge buttons, Align at cursor, remove), and **Add log…** (a loaded
  file or Open file…) while fewer than two are chosen.
- File menu *Compare with* becomes *Add log to compare* (same list, disabled at the cap) and
  *Stop comparing*.
- **Opening a file to compare**: `pending_compare` keeps every pending request (one per open,
  not one per tab), and `finish_compare_request` checks the cap when the load finishes; over it,
  the file opens in its own tab only and a toast says so.
- Align at cursor works per log: the line's button starts the pick for that file.
- The channel-list switch becomes `A | B | C` (only the letters in use).
- The tab range is the union of A and every shifted other log (`update_tab_time_range`).
- **Time-unit switch** (`app.rs` ~1301): switching log A resets every offset in the tab;
  switching another log resets that log's offset only. A pick on a rescaled file is cancelled.

### Tools that read another log

| Tool | Today | With three logs |
|---|---|---|
| Log Viewer, legend, cards, range stats, hover readout | A and B | every log |
| Markers | B's markers with a `B` tag | every log's markers with its letter; *Add marker* writes to A |
| Health | B's report under A's | every log's report, each under its letter |
| Laps reference | a lap of log B | a lap of any compared log, labelled with the letter (`B · lap 3`); each log's laps worked out once per open of the list and cached by `load_id` and line |
| Plot layouts, starter views | B stays chosen | every other log stays chosen; groups form as for a hand pick |
| CSV / PDF / PNG export | A and B, tags, one meta line | every log; the meta lines name one file and offset per line |
| Track map, scatter, histogram, tables, Pulls, Knock Map | A only | A only |
| MCP | no compare commands; `get_cursor_values` reads B through `record_at` | the same for every log |

### Removing files (load-bearing)

`remove_file` in every tab: drop the file from `others` (its channels through
`remove_selected_channel`), cancel a pick or reset the list switch that names it, shift every
`file_index` above it (`others`, the pick, the list switch, pending requests), then
`update_tab_time_range`. Other members of its groups keep their slots and colours.

## Questions for Cole (answered: the recommendations, all five)

- **Q1. How many logs?** *Recommendation: three (A, B, C). They use the strokes the app already
  has (solid, dashed, dotted). A fourth would need a long dash, which is hard to tell from a dash
  on a noisy trace, and doubles the lines per plot.*
- **Q2. How a log looks.** *Recommendation: the stroke shows the log, the colour shows the
  channel, as now. A colour per log would change a channel's colour when a log is added.*
- **Q3. Alignment.** *Recommendation: an offset and Align at cursor for each log, all against
  log A. No automatic alignment (D3 stands).*
- **Q4. Adding a channel.** *Recommendation: picking a channel adds its match from every other
  log. Removing a card removes that one line; "Remove pair" becomes "Remove group".*
- **Q5. The simpler choice.** Instead of all this: keep two logs and add a fast **B switcher**
  that steps log B through the other open files, each remembering its own offset. Almost no model
  change, but never three lines at once. *Recommendation: three logs, as above; the switcher does
  not answer "base against two changes".*

## Not in this work

More than three logs, a colour per log, automatic alignment, tools other than those in the table
reading more than log A, compare state saved between sessions, MCP commands to choose logs.

## Tests

- `state.rs`: roles and letters, letters kept after removing B, groups, units against the caps,
  `remap_after_file_removed` for a file before, between and after the compared ones, the pick
  and list switch after a removal.
- `app.rs`: adding an A channel adds every match; a B and a C channel group without A; the
  group's y range; the tab range; time-unit switch on A and on C; two Open file… requests, the
  second over the cap.
- Export: three strokes and letters; one meta line per log.
- The existing two-log tests must still pass unchanged in what they assert.

## Implementation plan (on `release/4.0.0`)

1. Model: `others`, stable letters, groups, helpers, the sites listed above; behaviour with one
   other log unchanged (the existing tests pin it).
2. Drawing and text: `compare_series` by letter, tags, the "not in" note.
3. Compare row as a list, File menu, pending opens, per-log offset and Align at cursor, the
   channel-list switch, the time-unit switch.
4. Markers, Health, laps reference, layouts, starter views, exports, MCP `get_cursor_values`.
5. Docs: the Log Compare Contract in CLAUDE.md, release notes, README, 15 locales.

## Risks

- Step 1 touches about 180 lines in 20 files. The direct uses are found by the compiler; the
  helpers that keep their signatures are listed above. A missed one silently uses only B.
- An outlier in one of three logs compresses the whole group's range more often than in a pair.
  The per-channel y range is unchanged when only one member is selected.
- The chart caches key on file and channel index, never on role, so they need no change; the
  group y range is applied after the cache, as the pair range is.

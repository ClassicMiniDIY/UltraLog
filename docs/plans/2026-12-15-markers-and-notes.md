# Markers and notes

Status: approved 2026-12-15 with markers in the settings folder; built for 4.0.0 (roadmap item 4).

## Problem

A tuner finds something in a log: a knock event, a lean spot, the pull to keep. UltraLog has no
way to mark it. The next time the log opens, the place has to be found again, and there is no
way to show somebody else which second of the log matters.

## Decisions

- **M1. Two kinds, one list.** A *point* (one record) and a *range* (first and last record). Both
  have a text of at most 200 characters, which can be empty.
- **M2. How to add one.** The **M** key or *Add marker* beside *Range stats*. With a statistics
  range selected it makes a range, otherwise a point at the cursor. The text field gets the
  keyboard focus, so typing starts at once. The *Find* box gets *Mark all*, which turns the places
  found into markers (at most 100, with the formula as the text).
- **M3. On the chart.** A point is a thin vertical line with a small flag at the top; a range is
  a light band with the flag at its start. The text shows beside the flag when there is room and
  always on hover. A click on the flag moves the cursor there. Markers draw on every plot in
  stacked mode.
- **M4. The list.** A *Markers* section in Tool Properties, in time order: time, text, jump, edit,
  delete. A deleted marker can be brought back with *Undo* in the toast. *Range stats* on a
  range marker selects that range.
- **M5. Markers belong to the log, not the tab.** They are found again by content: file size plus
  a hash of the first and last 64 KB. A renamed or moved log keeps its markers. Two copies of the
  same log share them. Reading 128 KB costs nothing next to the parse.
- **M6. Storage.** One small JSON file per log in `{config_dir}/markers/<hash>.json`, with a format
  version and the log's file name for reference. It uses the file safety rules of `JsonLibrary`:
  backup of an unreadable file, read-only for a newer version, temp file and rename. Nothing is
  written next to the log and the log itself is never changed.
- **M7. Share.** *Export markers* writes `<log name>.ultralog-markers.json` where the user picks,
  and *Import markers* adds the markers from such a file. If the file was made from a different
  log, UltraLog says so and asks first.
- **M8. Position is the record number**, with the time beside it. The assumed-time-unit switch
  changes every time in the log but no record number. If the number of records differs from the one
  saved (a later version reads the file differently), the time decides.
- **M9. Compare (issue #98).** Log B's markers show at `t + offset_s` with a `B` tag. *Add marker*
  always writes to log A.
- **M10. PDF and PNG export.** Markers in the exported range are drawn, with their texts listed
  under the legend (at most 10, then "and n more"). The CSV does not change.
- **M11. MCP.** `list_markers`, `add_marker` and `delete_marker`, so Claude can mark what it
  finds. A marker added that way is the same as one added by hand.

Not included: colours per marker, pictures, markers on the track map, and markers on the Histogram
or Scatter Plot.

## As built

- **M4:** toasts take no clicks, so *Undo delete* is a button in the Markers section. It brings back
  the last deletion. There is also *Delete all*.
- **M5:** the hash also covers 64 blocks of 4 KB between the ends (about 400 KB read in total), so two
  logs that differ only in the middle do not share markers unless the change falls between blocks.
- A log can have at most 500 markers.
- An import replaces a marker with the same id, so a file that comes back with edited notes does not
  double them. Markers of another log outside this log's time are left out, and the toast says so.

## Tests

- Round trip; a renamed copy finds its markers; a log with a different middle gets its own.
- Time-unit switch keeps every marker on its record; record count change falls back to the time.
- Log B with an offset; file removal with the tab of log B open.
- A damaged and a newer-version file are never written over.
- Import from another log asks first; a text with line breaks or control characters is cleaned.

## Decisions (answered 2026-12-15: 1 settings folder, 2 as written)

1. **Where markers live (M6, M7).** Recommended: the UltraLog settings folder, plus export and
   import. The alternative is a file beside each log. That shares by itself with the folder, but
   puts extra files in log folders and fails on read-only cards.
2. **The M key (M2).** It works only when no text field has the focus, like Space and the arrows.

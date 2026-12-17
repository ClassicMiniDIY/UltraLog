# Open a tune file

Status: built on release/4.0.0 (2026-12-16) with the recommended answers to Q1-Q7. Revised after a
skeptical review before the build.

Built differently from the text below: the tune in the log is parsed on the loading thread (a few
ms; `SpeeduinoMeta::tune`), not kept as a byte range; it is small and parsing it once is simpler
than reading the file again. A Knock Map takes the ignition table's axes with no load unit map.

## Problem

Two tools compare a log with the tune: the Histogram (*Compare with table*) and Fuel Correction
(*Paste fuel table*, then *Copy corrected table*). Both need the user to copy the table out of the
tuning software, with both axes, and paste it. A table copied without its axes is refused (Pasted
Table Contract), and nothing tells the user whether the table is the one the ECU ran when it logged.

MegaSquirt (MS2, MS3), Speeduino and rusEFI all tune through TunerStudio, which keeps the tune as
XML. Today UltraLog refuses an `.msq` with "This is a TunerStudio tune file, not a log".

## The best source is already in the log

An MLG v2 log from TunerStudio carries the whole tune the ECU ran, as an `<msq>` in the info block
between the header and the data. Checked in `exampleLogs/`:

| Log | Firmware | Tune in the log |
|---|---|---|
| `megasquirt/2026-04-12_12.49.36.mlg` (and `_gps`) | Speeduino 2025.01.6 | 94 KB |
| `rusefi/Log1.mlg` | rusEFI 2024.07 | 186 KB |
| `rusefi/rusefilog.mlg` | rusEFI 2025.09 | 203 KB |
| `speeduino/speeduino.mlg` | | none |

That tune is the one the ECU used for every record in the log, so "is this the right tune?" does not
arise. A separate `.msq` can be newer or older than the log.

## What the user gets

- **Tune in this log.** When an MLG carries a tune, the file card says *Tune in log: Speeduino
  2025.01.6*, and the two tools offer its tables with no further step.
- **Open tune…** for the other cases (an MSL or CSV log, an MLG without a tune, a newer tune):
  *File → Open tune…*, or drop an `.msq` on the window. It attaches to the active tab's log and is
  used instead of the tune in the log; the card shows both.
- **Pick a table instead of pasting.** Beside *Paste table*, *From tune* lists the tune's fuel,
  target and ignition tables (T2). The table and its axes go where a paste goes.
- **Copy back.** *Copy corrected table* writes values only, in the layout TunerStudio's table editor
  takes (Q2). *Copy with axes* stays.

## Decisions

- **T1. Sources, in order: the tune in the log, then a file the user opens.** No search of the disk
  beside the log in 4.0: it would add a second, possibly stale tune the user did not ask for.
  `SpeeduinoMeta` keeps the byte range of the embedded `<msq>`; it is parsed only when a tool asks
  for a table, so loading a log costs nothing more.
- **T2. Tables from a built-in list, no `.ini` in 4.0.** Reading the firmware `.ini` needs `#if` /
  `#else` / `#endif` with nesting, symbols from `projectCfg/project.properties` (the `.msq`'s
  `<settings>` are only defaults), `[Datalog]` to turn an output-channel name into a log column
  title, and page scoping: a project of its own (Q5). 4.0 matches by constant name, family from the
  `signature`, every name below checked in a real tune:

  | Family | Fuel | Target | Ignition |
  |---|---|---|---|
  | Speeduino | `veTable` × `rpmBins` / `fuelLoadBins` | `afrTable` or `lambdaTable` × `rpmBinsAFR` / `loadBinsAFR` | `advTable1` × `rpmBins2` / `mapBins1` |
  | rusEFI | `veTable` × `veRpmBins` / `veLoadBins` | `lambdaTable` × `lambdaRpmBins` / `lambdaLoadBins` | `ignitionTable` × `ignitionRpmBins` / `ignitionLoadBins` |
  | MS2 / MS3 | `veTable1` × `frpm_table1` / `fmap_table1` | `afrTable1` × `arpm_table1` / `amap_table1` | `advanceTable1` × `srpm_table1` / `smap_table1` |

  MS names are checked only in `BaseSpeeduinoMegaSquirt.msq`, which is MS3 naming despite its
  `Speeduino+202207` firmware tag. A missing name, or a size that does not match its axes, leaves the
  table out. No other 2-D constant is guessed at.
- **T3. A table from a tune becomes a `PastedGrid`, built for that purpose.** Downstream does not
  work unchanged:
  - Rows as TunerStudio shows them, highest load at the top. Row 0 in the `.msq` is the lowest load
    (checked on `veTable1`), so rows are reversed once, in one place.
  - `PasteFormat::cells` and `decimals` come from `digits`, not the XML text (Speeduino writes `35.0`
    with `digits="0"`), so unchanged and changed cells print alike.
  - `load_across_top` is known (load is Y), never guessed with `guess_load_across_top`.
  - `PastedGrid::render` gets a values-only mode (Q2).
  - The strict checks still run: an axis that is not strictly ascending is refused with the paste
    message. The table axes in all four tunes are ascending; some 1-D curves are not, and none is
    offered.
  - The pasted table records its source (`Pasted` or `Tune { file, table }`), so the "axes changed"
    refusal and the toasts name the table.
- **T4. Units are read, not trusted.** A tune is written in the user's display units: rusEFI writes
  `lambdaTable` as `afr`, a tune can be in °F, `lambdaLoadBins` has no unit, and `fmap_table2` in the
  base tune says `%` but holds kPa. The load axis gets the usual `AxisUnitMap::suggest` against the
  mapped load channel, as a paste does. A target in AFR is compared with a λ channel through the
  tune's `stoich` (14.7 in the Speeduino tune), and not at all when the tune has none.
- **T5. The load axis: refuse a mismatch, do not remap the gates.** Fuel Correction's Map role also
  drives the MAP-rate gate, gauge detection and the Lambda Delay lookup, so it is never mapped to a
  fuel-load channel. The tune says what the table's load is: Speeduino `algorithm` (`"MAP"`) and
  `ignAlgorithm` (`"TPS"` in the embedded tune, so its ignition table is over TPS), rusEFI
  `fuelAlgorithm` (`"Speed Density"`), MS3's to be confirmed. A table over TPS is offered when the
  tool's load is TPS; over MAP when it is MAP; any other load (%baro, alpha-N blends, MAF) is listed
  with the reason it cannot be used. A separate "table load" role is Q6.
- **T6. The tune belongs to the log; a multi-log run checks agreement.** `LoadedFile::tune:
  Option<Tune>` (source, signature, tables, read lazily). Fuel Correction's table is app-wide and
  runs over several logs, so the table comes from the active log, and a run that adds a log whose
  tune holds different values for it gets a warning, as a run that mixes formula filters does today.
  Closing the log drops its tune. Nothing is saved, and a histogram template never names a tune table
  (the pasted table is never in a template).
- **T7. Opening and dropping.** An `.msq` dropped or opened is recognised on the UI thread by its
  first 4 KB (`<msq`) before `start_loading_file`, so it never reaches the log loader and never fires
  `file_load_failed`. With no tab open it is refused with a toast (*Open a log first*). Dropped
  together with a log, it waits for that log and attaches to it. *Open tune…* has its own dialog
  filter. `load_file_sync`, `test_parser` and `identify_non_log` keep refusing an `.msq` as a log.
- **T8. Parsing is strict and small.** Decode with `encoding_rs` from the XML declaration, then
  `roxmltree` (read-only, no unsafe, no network). Only `<constant>` elements are read. A quoted body
  is one value (716 of the base tune's constants are strings, some with spaces). A table or axis whose
  number count is not `rows × cols` is refused. Files over 20 MB are refused (real ones are under
  1 MB). `writeDate` is shown as written (Java date text with zone abbreviations), never compared.
- **T9. Read only, TunerStudio only.** The tune is never written; output is the clipboard (Q3).
  Haltech, Link, ECUMaster and MaxxECU tune files stay "not a log".

## Questions for Cole

- **Q1. One real MS2 or MS3 tune with a log from the same car**, before release, if you have one.
  *Recommendation: build on the four tunes in the repo; MS names stay checked by the base tune only.*
- **Q2. What does TunerStudio paste?** I believe its table editor pastes values only, tab-separated,
  top row = highest load. *Recommendation: build it that way; you check one paste before release.*
- **Q3. Write a corrected `.msq`?** One click from a wrong cell to the ECU. *Recommendation: no, not
  in 4.0.*
- **Q4. Use the tune's target table when the log has no target channel?** It misses every live
  change to the target (warm-up, IAT, blending). *Recommendation: no.*
- **Q5. Read the `.ini`** (titles, every table, the axis channel). *Recommendation: after 4.0, its own
  design.*
- **Q6. A "table load" role** so Fuel Correction can bin by `FuelLoad` while MAP drives the gates.
  *Recommendation: after 4.0; T5 refuses the mismatch until then.*
- **Q7. Knock Map axes from the ignition table** (with `ignAlgorithm` choosing TPS or MAP).
  *Recommendation: yes, in 4.0 if it stays a small step after the two paste tools.*

## Not in this work

The `.ini` (Q5), a table-load role (Q6), finding a tune beside the log, comparing table lookups with
the logged `VE1` (the tune in the log makes it unnecessary), live ECU connection, writing tunes,
1-D curves, MCP tools for tunes, other tune formats.

## Tests

- The tune in the log is found in the three MLG fixtures (range, signature) and absent in
  `speeduino.mlg`; the parsed log is unchanged.
- Parsing the base tune and the three embedded tunes: every T2 table found with the right sizes,
  `digits`, row order and ascending axes; quoted strings; refusals (wrong count, too large, not XML,
  missing constant).
- A table from a tune and the same table typed as a paste give the same `PastedGrid` axes and values,
  and the same Histogram and Fuel Correction results; `render` values-only and with axes.
- T5: the Speeduino ignition table (TPS) is not offered against a MAP load.
- T6: two logs with different tunes warn.
- T7: an `.msq` drop never calls `start_loading_file` or analytics; with no tab it toasts.

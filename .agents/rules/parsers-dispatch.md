---
trigger: glob
globs: "**/src/parsers/**, **/src/app.rs, **/src/bin/test_parser.rs, **/tests/**, **/exampleLogs/**"
---

### Parser System

The parser system uses a trait-based design for supporting multiple ECU formats:

- **`parsers/types.rs`** - Core types: `Log`, `Channel`, `Value`, `Meta`, `EcuType`, `ComputedChannelInfo`, and the `Parseable` trait
- **`parsers/haltech.rs`** - Haltech CSV parser (NSP exports). Has its own `detect()` (`%DataLog%` in the first 5 lines, or a `Channel :` / `Type :` block) since it stopped being the default
- **`parsers/generic.rs`** - Generic delimited-text fallback, the last step of text detection (see the contract below)
- **`parsers/ecumaster.rs`** - ECUMaster EMU Pro CSV parser (semicolon/tab delimited)
- **`parsers/romraider.rs`** - RomRaider CSV parser with unit extraction from headers. Also the
  catch-all for generic `Time,...` CSVs that no earlier parser claims — see the time-unit
  contract below.
- **`parsers/speeduino.rs`** - Speeduino/rusEFI MLG binary format parser
- **`parsers/aim.rs`** - AiM XRK/DRK binary format parser for motorsport data loggers
- **`parsers/link.rs`** - Link ECU LLG binary format parser
- **`parsers/woolich.rs`** - Woolich Racing Tuned CSV parser (HH:MM:SS.mmm timestamps, boolean channels)
- **`parsers/emerald.rs`** - Emerald K6/M3D ECU binary parser (`.lg2` channel definitions + `.lg1` 24-byte timestamped records)
- **`parsers/locomotive.rs`** - Locomotive datalogger CSV parser (detected via `TimeStamp:` / `Customer:` header lines, day-of-week-prefixed data rows)
- **`parsers/megasquirt.rs`** - MegaSquirt (MS1/MS2/MS3/MS3Pro) TunerStudio CSV parser
- **`parsers/mhd.rs`** - MHD Tuning CSV parser (BMW N54/N55/S55/B58 flashed with MHD)
- **`parsers/msl.rs`** - TunerStudio MSL parser (tab-delimited legacy ASCII datalog; header row + units row; also written by RealDash)
- **`parsers/motorsport_electronics.rs`** - Motorsport Electronics ME221/ME442 (ME Tuner) CSV parser
- **`parsers/racechrono.rs`** - RaceChrono CSV v3 session export parser (lap-timing app; GPS + phone sensors + OBD/CAN merged on a unix-time base)
- **`parsers/bluedriver.rs`** - BlueDriver OBD-II scan tool CSV parser (UTF-16 with BOM)
- **`parsers/dynamicefi.rs`** - DynamicEFI EBL WhatsUp CSV parser (modified GM TBI systems)
- **`parsers/tactrix.rs`** - Tactrix OpenPort 2.0 standalone log parser (`sample,time,...` CSV from the logger's SD card; issue #132)
- **`parsers/torque.rs`** - Torque Pro trackLog CSV parser (Android OBD-II app; phone GPS + accelerometer + OBD-II/custom PIDs)

Note: `EcuType` also reserves `Aem`, `MaxxEcu`, and `MotEc` variants for formats without an implemented parser yet (no `detect()`/`Parseable` wiring in `app.rs`) — don't assume these are supported just because the enum has a slot for them.

**Supported ECU Systems:**

- Haltech (via NSP CSV export)
- ECUMaster EMU Pro (via CSV export)
- RomRaider (Subaru ECUs)
- Speeduino (MLG binary)
- rusEFI (MLG binary)
- AiM (XRK/DRK binary)
- Link ECU (LLG binary)
- Emerald K6/M3D (.lg1/.lg2 binary)
- MegaSquirt MS1/MS2/MS3 (TunerStudio CSV export)
- MHD Tuning (CSV export — BMW N54/N55/S55/B58)
- TunerStudio MSL (`.msl` legacy ASCII export — Speeduino/MegaSquirt via TunerStudio or RealDash)
- Motorsport Electronics ME221/ME442 (ME Tuner CSV export)
- RaceChrono / RaceChrono Pro (CSV v3 session export — lap-timing app)
- Woolich Racing Tuned (WRT CSV export — motorcycle ECUs)
- BlueDriver (OBD-II scan tool CSV export)
- DynamicEFI EBL WhatsUp (modified GM TBI CSV export)
- Tactrix OpenPort 2.0 standalone logging (SD card CSV)
- Torque Pro (Android OBD-II app trackLog CSV)
- Locomotive datalogger (CSV export)

To add a new ECU format:

1. Create a new module in `src/parsers/` (e.g., `newformat.rs`)
2. Define format-specific channel types and metadata structs
3. Implement the `Parseable` trait
4. Add enum variants to `Channel`, `Meta`, `EcuType`, and wire up in `mod.rs`
5. Update detection logic in `app.rs` file loading

**Text dispatch preprocessing contract** (`UltraLogApp::parse_text_content` in `src/app.rs`):

Before the text detection chain runs, the content is normalized twice, so individual parsers do not each have to handle it:

1. A leading **UTF-8 BOM** is stripped (`trim_start_matches('\u{FEFF}')`). Windows and mobile exporters commonly prepend one.
2. A leading block of **`#`-prefixed comment lines** is dropped via `parsers::strip_leading_comment_lines`, so the real CSV header row is the first line detection sees. MHD Tuning and OBD-II apps such as OBDLink write a metadata preamble there; without this the header is never found and the log loads with zero channels (issue #78). Only the *leading* contiguous block is removed — a `#` after the header row is data.

**Load-bearing invariant:** a parser whose own fingerprint lives inside that comment preamble must run its `detect()` against the **raw** text, before the strip. `Mhd::detect` is the current case, which is why it is dispatched ahead of `dispatch_text_content` rather than inside the chain. Anything added to the chain itself sees comment-stripped content.

**Generic fallback contract** (`src/parsers/generic.rs`, last branch of `dispatch_text_content`):

Until 2026-12 the last branch was "default to Haltech", so any unknown text file (a tune, a
native ECUMaster log read as lossy text, a CSV no detector claimed) loaded as an empty Haltech log
or failed with a Haltech error. `Haltech::detect` now runs just before the fallback, and the
fallback is `Generic`, `EcuType::Generic` ("Generic CSV", badge `CSV`).

- **Known non-logs are refused by name first.** `generic::identify_non_log` names TunerStudio
  `.msq`, MaxxECU `.MaxxECU-save`, DTAfast `DTAMAPVER` maps, MegaJolt `.mjlj` and other XML/HTML.
  The negative fixtures in `exampleLogs/not-a-log/` pin each message.
- **Layout is sniffed, not assumed:** delimiter (`,` `;` tab `|`), a header row in the first 50
  lines (at most a third of its fields numeric), an optional units row (no time-named cell, at
  least half its cells unit-like), then rows that fit the header width and are at least half
  numeric. The header or its units row must be followed directly by a data row, so a preamble
  line with the header's width (`Log Date,2026-05-11,`) is never taken as the header. A trailing
  `(...)` / `[...]` is split off as the unit only when it looks like one (`MAP (kPa)`, not
  `Lambda (Bank 1)`). Fewer than two such rows is the "does not
  recognise this file" error.
- **Time column by name, then the first strictly increasing column**; none is an error, never a
  row index. **Unit from the header suffix or units row, else seconds** with
  `GenericMeta::time_unit_assumed = true` (the issue #80 / #95 class; see the Assumed Time Unit
  contract). `HH:MM:SS` clocks are seconds and step forward across midnight. Times are forced monotonic
  and start at 0. Note the RomRaider catch-all reads a bare first-column `Time` as ms, while the
  fallback (which only sees time columns RomRaider did not claim) assumes seconds.
- **It must stay last.** It accepts almost any table, so a named parser added later goes above
  it. `tests/integration/fallback_tests.rs::test_fixtures_keep_their_detected_format` loads real
  fixtures through `UltraLogApp::load_file_sync` and fails if one starts landing in `Generic`.
- `src/bin/test_parser` calls `UltraLogApp::load_file_sync`, so it reports exactly what the app
  detects. Until 2026-12 it had its own, shorter chain (no ME, RomRaider, DynamicEFI, HEPS or AiM
  steps) and reported some fixtures as Generic. Never give it a detection chain of its own again.

**RomRaider time-column unit contract** (`src/parsers/romraider.rs`):

`RomRaider::detect` accepts any CSV whose first column starts with `time`, which makes it the
effective catch-all for generic OBD-II exports, not just Subaru logs. The unit is therefore not
implied by the format — it must be read from the header:

- `Time (msec)` / `Time(ms)` / `Time (milliseconds)` -> milliseconds
- `Time (sec)` / `Time (s)` / `Time (seconds)` -> seconds
- a bare `Time` with no parenthesised unit -> **milliseconds**, RomRaider's own convention

Milliseconds must be tested before seconds, since `sec` is a substring of `msec`. Hardcoding the
`/1000.0` is what made a 2049-second OBDLink log render as 2.05 seconds (issue #80). Note this
interacts with the dispatch order above: `MotorsportElectronics::detect` runs first precisely
because it also leads with a `Time` column, and only matches a first column of exactly `Time`.

**Motorsport Electronics detection contract** (`src/parsers/motorsport_electronics.rs`):

ME Tuner's channel list is whatever the user picks, so the column names cannot be the
fingerprint. A short ME442 log with a custom 8-channel list has none of the ME221
columns (`Sync status`, `MAP Raw`, ...), failed detection, and fell through to the RomRaider
catch-all, which read its bare `Time` as milliseconds: 1,878 s showed as 1.878 s (issue #95).
`MotorsportElectronics::detect` therefore accepts `Time` first plus `Marker` second (ME Tuner
writes the marker button state there in every export), and keeps the two-ME221-column rule
only as a fallback. Unit inference returns no unit for any name containing the word `raw` or
`status`: those are ADC counts and state enums, and a `kPa` or `°C` label would make the unit
preferences convert them.

**RaceChrono parser load-bearing behaviors** (`src/parsers/racechrono.rs`):

- **Time base is the unix `timestamp` column, never `elapsed_time`** - `elapsed_time` resets to zero at every fragment boundary (a fragment is one recording segment; sessions paused/resumed at the track have several), so re-basing `timestamp` to the first record is the only way to get a monotonic time axis. Monotonic times are required because computed-channel time-shift lookups binary-search the `times` vector.
- **Duplicate column names are disambiguated by source, unique names stay raw** - RaceChrono exports the same column name once per source (`speed` from GPS and calc, `device_update_rate` from every sensor). Duplicates get the sources-row label appended (`speed (gps)`); unique names — including `latitude`/`longitude` — must stay exactly as exported because `find_gps_channels` in `src/ui/widgets/track_map.rs` matches those names *exactly* (lowercased), and a suffix would silently disable the GPS Track Map for RaceChrono logs. When the short labels themselves collide (two location devices both labeled `gps`), the first occurrence keeps its bare name — so `latitude` still survives — and later ones carry the full source tag (`latitude (101: gps)`).
- **Detection accepts any `Format,N` version; `parse` rejects non-v3** - so a v1/v2 export surfaces a clear "re-export as CSV v3" error instead of falling through to the Haltech default parser and failing cryptically.

**Torque Pro parser load-bearing behaviors** (`src/parsers/torque.rs`):

- **Detection is the `GPS Time, Device Time` header pair, searched in the first 64 lines** - the
  first column is not `Time`, so without `Torque::detect` (dispatched right after RaceChrono) the
  file falls through to the Haltech default and fails. A file cut out of a longer log still
  detects when a restart header follows within 64 lines; the rows above it are skipped because
  they cannot be mapped to channels.
- **Time base is `Device Time`, never `GPS Time`** - `Device Time` (`05-Jan-2013 14:32:13.526`)
  has milliseconds; `GPS Time` is a Java `Date.toString()` with 1 s resolution and can lag the
  device clock by minutes. Epoch milliseconds stay `i64` until the first row is subtracted, so
  steps are exact. The source is chosen from the first 50 data rows (`choose_time_source`), so
  one corrupt first row cannot put the file on the 1 s GPS clock: full datetime if any row has
  one, else the clock in the last token (Excel re-saves the column as `mm:ss.0`, which wraps each
  hour; a non-English month name also lands here), else the `GPS Time` clock.
- **`TimeAxis::place` keeps `times` sorted without dropping data** - `Device Time` is local
  time, so a time-zone crossing or the DST fall-back steps it back. A clock step back of more
  than half its period is a wrap (one period added); any other step back over 1 s is a clock
  change that the offset absorbs, so the axis continues from the last row (same contract as
  MSL); 1 s or less is jitter and that row is dropped. Do not go back to "drop every row that
  steps backwards": that lost up to an hour of data after a DST change.
- **Restart gaps are lost in the clock-only modes** - an `mm:ss` or `HH:MM:SS` clock carries no
  date, so a restart hours or a day later shows a gap of only the clock difference. The data
  cannot recover it; do not try to "fix" it.
- **A repeated header row starts a new section** - Torque appends a restarted session to the same
  file and writes the header again, and the PID set can change. Channels are the union of all
  sections by raw header text; a channel missing from a section carries its last value (and one
  first seen in a later section reads 0.0 for the earlier ones). A header that names one column
  twice keys the second occurrence separately, so its `-` cannot overwrite the first reading.
- **Rows are stored sparse** - `(channel, reading)` pairs only, because with "log all PIDs" about
  90 % of fields are `-`; a dense `Vec<Option<f64>>` per row cost ~320 MB at 100k rows.
- **`-` means no reading; empty columns are dropped** - Torque polls PIDs round-robin and writes
  `-` until one answers, so readings carry forward (0.0 before the first). With "log all PIDs"
  the header lists ~220 PIDs, most of which the car never answers; a column with no numeric
  value anywhere is dropped (`TorqueMeta::empty_columns_dropped`).
- **Names: fixed columns from a table, PIDs split on the last parenthesis group** - PID headers
  are `Name(unit)`, and only the last group is the unit (`Air Fuel Ratio(Commanded)(:1)`). The
  fixed `G(x)` / `G(y)` / `G(z)` columns would all become `G` under that rule, so the leading
  GPS/G columns come from `FIXED_COLUMNS`. `Latitude` / `Longitude` must keep those exact names
  for `find_gps_channels` in `src/ui/widgets/track_map.rs`. Display names that still collide
  get the unit, then a counter (`unique_name`). `canonical_unit` maps `l/100km`, `l`, `:1`
  (AFR) and `lambda` to the spellings `UnitPreferences` converts.
- **A header-only file is an error, not an empty log** - the issue #97 reporter's first file had
  no data rows; the error says Torque recorded no samples.
- **No built-in normalization for Torque PID names** - `Engine RPM` and `Timing Advance` are
  already source or display names in the OECUA specs (Haltech, RomRaider, ...), and the built-in
  map in `normalize.rs` runs before the spec map, so adding them there would rename those
  parsers' channels too.

**Tactrix parser load-bearing behaviors** (`src/parsers/tactrix.rs`, issue #132):

- **Detection is the header pair `sample,time`** (first two fields, case-insensitive) plus a first
  data row with an integer sample and a time with **exactly three decimals** (`60.300`), which is
  what the logger writes. A DIY `sample,time` log with integer milliseconds must not match: it
  falls through to the generic fallback, which marks the unit as assumed and offers the s | ms
  switch, while Tactrix states seconds. Dispatched just before Woolich and Haltech, so before the
  generic fallback, which until then claimed these files with an *assumed* seconds unit and kept
  `sample` as a channel. Before 3.4.0 the time was not read at all.
- **`time` is seconds since the logger powered up**, a stated unit (no `time_unit_assumed`, no
  toast), rebased to 0; `TactrixMeta::start_time_s` keeps the original. Times stay strictly
  increasing: a repeated time or a step back of 1 s or less is jitter and the row is dropped; a
  bigger step back (clock restart) continues from the last row at the last step.
- **`sample` is a row counter and is never a channel.** A row whose width differs from the
  header, or whose sample is not an integer (a repeated header), is skipped and counted in
  `TactrixMeta::skipped_rows`; blank cells carry the last value. A trailing comma is accepted,
  and a parameter name listed twice gets ` (2)`.
- **Units come only from the standard Mazda MZR parameter names** (`infer_unit`), checked against
  the issue #132 MX-5 NC log (ECT 95 at warm idle, BARO 101, VSS to 109 km/h). Lambda is `λ`,
  the spelling `UnitPreferences` converts to AFR. The columns are scaled by the user's own
  `logcfg.txt`, so `plausible` drops a `°C` or `kPa` the values do not fit (ECT above 150 is °F;
  BARO outside 60-110 is psi or inHg), so the unit preferences never convert a value twice. Any
  other name gets no unit. A name that states its unit wins (`VSS_MPH`, `ECT_F`, `BARO_PSI`,
  ...): that is how a logcfg that scales `VSS` to mph is labelled right, because the values alone
  cannot tell mph from km/h. A plain `VSS` is km/h, the ECU's own unit (OBD-II PID 0x0D).
- **The MCP `load_file` description names every format with a parser.**
  `mcp::server::tests::load_file_description_names_every_supported_format` has an exhaustive
  match on `EcuType`, so a new variant does not compile until it is classified there.

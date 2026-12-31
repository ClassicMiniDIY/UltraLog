---
trigger: glob
globs: "**/src/parsers/**, **/tests/**, **/exampleLogs/**"
---

# ECU Format Contracts & Test Data

**TunerStudio MSL parser load-bearing behaviors** (`src/parsers/msl.rs`):

- **Detection requires the header/units row *pair*** - `.msl` is tab-delimited with `Time` as
  the first column, which several other formats also are. What makes MSL unambiguous is the
  second row: it holds a unit per column and names a time unit (`sec`, `s`, `ms`, ...) under
  `Time`. Dropping that requirement would make the parser claim tab-delimited ECUMaster and
  generic `Time`-first exports. `Msl::detect` runs after `MegaSquirt::detect` and before
  `EcuMaster::detect` in the `dispatch_text_content` chain.
- **Time scale comes from the units row, never assumed** - `sec`/`s`/`seconds` -> seconds,
  `ms`/`msec`/`milliseconds` -> milliseconds. Same class of bug as issue #80's RomRaider
  time-unit hardcode.
- **Non-numeric and blank fields carry the last known value forward** - MSL columns are not
  all numeric: RealDash writes `GPS Date` as `18.8.2026` and leaves fields blank until the GPS
  gets a fix. Substitution preserves column alignment, the same approach as
  `parsers/haltech.rs` and `parsers/ecumaster.rs`. Clock-style fields (`HH:MM`, `HH:MM:SS`)
  are the exception: they convert to seconds since midnight so `GPS Time` plots as a channel.
- **Times are forced monotonic** - a `.msl` can concatenate sessions, so a backwards jump in
  `Time` accumulates an offset rather than being written through. Monotonic times are required
  because computed-channel time-shift lookups binary-search the `times` vector.
- **GPS column names stay exactly as exported** - `GPS Latitude` / `GPS Longitude` are matched
  by name (lowercased) in `find_gps_channels` (`src/ui/widgets/track_map.rs`); renaming or
  suffixing them silently disables the Track Map for MSL logs.

**Speeduino/rusEFI MLG field-count contract** (`src/parsers/speeduino.rs`):

- **No fixed channel cap** - the field count is bounded by the file itself: the descriptor table
  (`offset + num_fields * field_length`) must end at or before `data_begin_index`, which must be
  inside the file. A hard limit of 1000 rejected every log from current rusEFI firmware, which
  writes 1096 fields (issue #100). In real rusEFI v2 logs the table ends exactly at
  `info_data_start`. Do not add a numeric cap back; the file-size bound already stops a crafted
  header from allocating more than the file can describe.

**Emerald parser load-bearing behaviors** (`src/parsers/emerald.rs`):

- **Channel IDs come from EM Soft's variable list, and most are unconfirmed** - the `[chanN]`
  value in the `.lg2` is an ID into EM Soft's logger variable list, which Emerald does not
  document. Only IDs 1, 2, 15, 16, 20, 24, 26, 31, 32, 33 and 41 are confirmed: 1, 15, 20, 24,
  26, 31, 32 and 41 by issue #93 (reporter's EM Soft labels and export), 2, 16 and 33 by a
  user's K3 log and its EM Soft export (2026-12). The rest are original guesses. ID 1 is EM
  Soft's AFR/Lambda (not TPS), 41 is TPS, 31 is the 0-15 load site (not injector duty), 33 is
  the speed site (not barometric pressure), 16 is the boost target (not vehicle speed). Confirm
  an ID against an EM Soft screenshot or export before renaming it. A rename must also go into
  the `source_names` of `spec/openecu/adapters/emerald/emerald-lg.adapter.yaml` in this repo;
  spec normalization matches on those names. Its `internal_id` field documents the IDs but
  UltraLog does not read it.
- **MAP scaling depends on `[ValU]`** - the second `[ValU]` value is the logger's pressure unit:
  `1` stores MAP in whole kPa, `2` in mbar. Hardcoding either one makes the other log read 10x
  wrong. Unknown codes keep the mbar scaling. The boost target (ID 16) gets the same scaling,
  but only raw 0 (-1.0 bar in EM Soft) has been seen, so its non-zero scale is inferred.
- **K3 EM Soft fit** - `EM Log K3 idle` is the first 500 records of a user's `new.lg1` (sent
  by email). Its EM Soft export (`new ul.xls`, 248 rows at a 50 % sample, not in the repo)
  matches the parser on every row and channel, so it also confirms IDs 1, 20, 31, 32 and 41
  on a second car. EM Soft shows MAP and BoostTarget in gauge bar (kPa / 100 - 1). AirTemp
  (ID 2) is `raw - 30` °C. `test_k3_channels_match_em_soft` pins 15 rows. The +30
  offset is confirmed for ID 2 only; do not copy it to the coolant or other temperature IDs
  without an EM Soft reading.
- **ID 1 is AFR = 9 + raw / 100** - raw 0-900 in steps of 10, so 9.0-18.0 AFR in 0.1 steps,
  exactly as EM Soft shows it. Fitted against the issue #93 reporter's EM Soft export of the
  boost run log (`270626.xlsx` on the issue, not in the repo): every row EM Soft exported
  matches with no residual (1873 of the 1895 records the parser keeps; EM Soft leaves out some
  tied timestamps). Up to 3.5.x it was read as a 0-1 V narrowband input named "Lambda Sensor
  Voltage" (raw 260 showed 0.26 V where EM Soft shows 11.6 AFR). The formula holds on two cars
  (the four MG ZS K6 fixtures and the K3 excerpt), both with a wideband. Nothing in the `.lg2`
  says how the lambda input is set up, so a narrowband-only install may log ID 1 differently. Do not change the formula without an EM Soft reading from
  such a log. `test_issue_93_afr_and_advance_match_em_soft` pins 28 EM Soft points. The rails
  are real readings now: raw 900 (18.0, overrun / free air) is common, and one raw 0 (9.0) at
  939 RPM in `short drive back diff channels` is a false reading the table generators can see.
- **Repeated names get the channel ID appended** - IDs 21/24, 10/16 and 1/45/46 share a name, and
  name lookups return the first match. IDs 45/46 are unconfirmed and read about 3 AFR below ID 1
  in the same car's logs (or 0), so since 3.6.0 a log with ID 1 and 45 shows `AFR` (ID 1) and
  `AFR (ID 45)`; before, `AFR` was ID 45. `disambiguate_names` keeps the plain name on a
  `CONFIRMED_IDS` entry (else the first by slot) and appends ` (ID n)` to the others, so a
  formula bound to `Ignition Advance` does not change meaning with slot order. The same holds
  for `Boost Target`: ID 16 keeps it and the unconfirmed ID 10 becomes `Boost Target (ID 10)`.
- **The value column is the slot number, not the list position** - `[chanN]` reads bytes
  `8 + (N-1)*2` of the record. `parse_lg2` drops slots outside 1-8 and repeated slots, so an
  unreadable or missing `[chanN]` cannot shift later channels onto the wrong data.
- **Ign Adv (ID 24) is `raw * 0.1 - 50`** - confirmed against the issue #93 EM Soft export:
  every exported row matches (14.5° to 28.5° in that log). It is not from Emerald documentation.
- **EM Soft shows MAP as gauge bar, UltraLog shows absolute kPa** - with `[ValU]` pressure code
  `1`, raw 215 is 215 kPa absolute and EM Soft displays 1.15 Bar. Both are correct. EM Soft's
  bar is `kPa / 100 - 1.00` for every row of the issue #93 export (a 100 kPa reference, not
  101.325).
- **Zero-timestamp records are filler and are skipped** - EM Soft writes records with an OLE
  timestamp of 0 that repeat the previous values (105 of 2000 in the issue #93 log). Up to
  3.5.0 each one put a time about 4e9 s before the log start, so `times` was not monotonic.
  `parse_binary_with_channels` drops records outside `OLE_DATE_RANGE`, earlier than the last
  kept record, or more than `MAX_LOG_SPAN_DAYS` after the first (one corrupt in-range date
  would otherwise drop the rest of the log), and `detect` accepts a zero second record (the
  first must be a real date). In that log the filler comes in 21 runs of 5, each followed by
  one real record and then a real time gap of 1-160 s: it most likely marks a pause in
  triggered logging. Those gaps are in the data, not a parser bug.
- **Equal timestamps are real samples and are kept** - the OLE clock ticks in about 15.6 ms
  steps while records come every 15-31 ms, so about 2-5 % of records in every fixture share the
  previous record's timestamp exactly, mostly with different values. `times` is therefore
  non-decreasing, not strictly increasing. Do not drop ties to make it strict: that loses data.

**Haltech parser load-bearing behaviors** (`src/parsers/haltech.rs`, added for wall-clock-timestamped exports):

- **DrivenDistance is metres, shown as km** - `ChannelType::DrivenDistance` divides by 1000. The scale was checked on `Odometer`: its rate in m/s equals `Vehicle Speed` (km/h × 10) / 36. `test_haltech_odometer_change_matches_integrated_speed` pins it (within 1 % over one 446 s drive in the 2025 multi-log). A negative odometer is not a bug to fix: Haltech's own CAN spec declares the trip meter signed 32-bit, metres (`Trip_Meter_1` in `haltech-elite-broadcast`), and differences are identical under a signed or unsigned reading, so an offset or a bit reinterpretation would change no real distance. On Cole's car it is most likely an odometer that was never set. `Mileage` (fuel consumption per volume) keeps `y = x` with no unit label, so the unit preferences do not convert it as a distance; its scale is not verified.
- **Last-known-value substitution** - Unparseable/blank fields are filled with the last successfully parsed value for that column (`0.0` before the first valid sample), matching the approach used in `parsers/ecumaster.rs`. This preserves column alignment instead of shifting subsequent columns when a field fails to parse.
- **"No reading" sentinels are filled before scaling** - NSP writes an i32 sentinel family (`-2147483617`, `-2147483637`, ...) when a channel has no reading. The parser checks the *raw* value with `analysis::tables::events::is_invalid_sample` and treats a hit like a blank field (last known value, `0.0` before the first). It must run before `ChannelType::convert_value`: once scaled (lambda / 1000, pressure / 10) the sentinel drops below `SENTINEL_MAGNITUDE`, no longer matches, and showed up as a -31,568,009 AFR minimum on the channel card and a flattened chart.
- **Midnight rollover handling** - Timestamps are wall-clock time-of-day, so a logging session that crosses midnight wraps from ~86400 back toward 0. The parser tracks the previous raw timestamp and accumulates a 24h (`86_400.0`) offset on each backwards jump greater than 1 second (the 1s guard avoids tripping on timestamp jitter), keeping `times` monotonically increasing. This is the same technique used in `parsers/woolich.rs` (`Log Time` column) — monotonic times are required because computed-channel time-shift lookups binary-search the `times` vector.


## Test Data

Example log files are in `exampleLogs/` organized by ECU type:

- `exampleLogs/haltech/` - Haltech NSP CSV exports, all from Cole's car (BadWolfTurboMap, `haltech/R3/all-logs/`). `NSP SoftwareVersion` is masked as `999.999.999.999` in every one, so "oldest/newest firmware" means by download date. Added 2026-12 (header block kept whole, data rows trimmed): `2024-04-16_0525pm_Logs162to222_excerpt.csv` (oldest, a dyno multi-log; 3000 lines centred on the 6981 RPM peak, crossing two `Log :` index boundaries), `2026-05-11_1243pm_Log1386_excerpt.csv` (newest, 119 channels; a bench wheel-speed test, engine off, 800 rows round the wheel-speed peak), `PCLog_2026-05-11_1248pm_excerpt.csv` (a PC log, 1081 channels, first 60 rows) and `2025-07-18_0221pm_Log1120.csv` (whole, 505 rows). No GPS channels. `Odometer` (raw metres, shown in km) reads about -1.79e6 km: the odometer on that car was never set, so only differences are real distances
- `exampleLogs/not-a-log/` - files that must be refused, not loaded: a TunerStudio `.msq`, a MegaJolt `.mjlj`, a DTAfast `.map`, the first 16 KB of a MaxxECU `.MaxxECU-save` and a Haltech `.hlgzip` (`HEPS` magic), all from BadWolfTurboMap
- `exampleLogs/aim/` - AiM XRK/DRK files
- `exampleLogs/link/` - Link ECU LLG files
- `exampleLogs/woolich/` - Woolich Racing Tuned CSV exports
- `exampleLogs/emerald/` - Emerald K6/M3D `.lg1`/`.lg2` files (`EM Log MG ZS Turbo boost run` is the issue #93 log, `[ValU]` pressure unit kPa; `EM Log K3 idle` is a 500-record excerpt of a K3 log with an EM Soft export, also kPa; the others use mbar)
- `exampleLogs/megasquirt/` - MegaSquirt TunerStudio CSV exports, plus a `_gps.mlg` fixture with synthetic GPS channels (generated by `examples/inject_fake_gps_mlg.rs`; the coordinates are a fake closed loop, not a real location)
- `exampleLogs/mhd/` - MHD Tuning CSV exports (VIN redacted)
- `exampleLogs/msl/` - TunerStudio MSL excerpt from issue #86 (RealDash logging a Speeduino; trimmed to 2000 data rows, keeping the leading no-GPS-fix rows where `GPS Date`/`GPS Time` are blank)
- `exampleLogs/motorsportElectronics/` - Motorsport Electronics ME Tuner CSV exports (two ME221 logs with the full channel list; `ME442-V2B-PNP_...csv` is the issue #95 log, an ME442 with an 8-channel custom list over 1,878 s)
- `exampleLogs/racechrono/` - RaceChrono CSV v3 session excerpt (user-contributed track session, trimmed; covers blank-heavy pit-lane rows, the genuine fragment 0->1 boundary where `elapsed_time` resets, and fully-populated on-track rows)
- `exampleLogs/bluedriver/` - BlueDriver OBD-II CSV exports
- `exampleLogs/obdlink/` - OBDLink (iOS) OBD-II CSV exports (parsed by the RomRaider chain)
- `exampleLogs/dynamicEFI/` - DynamicEFI EBL WhatsUp CSV exports
- `exampleLogs/tactrix/` - Tactrix OpenPort 2.0 standalone log: `log0105_issue132_excerpt.csv` is the first 600 rows (90 s, engine start and pull-away) of the issue #132 reporter's MX-5 NC log, unchanged
- `exampleLogs/torque/` - Torque Pro trackLogs: `trackLog_header_only_issue97.csv` is the issue #97 reporter's file (a header row and no data; it carries the full "log all PIDs" header). `trackLog_synthetic_two_sessions.csv` is synthetic rows on that header (generated, fake GPS loop) with a repeated header after a 30 s restart
- `exampleLogs/locomotive/` - Locomotive datalogger CSV exports
- `exampleLogs/rusefi/`, `exampleLogs/speeduino/` - MLG binary logs
- `exampleLogs/ecumaster/`, `exampleLogs/RomRaider/` - CSV exports
- Additional directories (`aem/`, `HondaTuningStudio/`) hold sample data for formats without an implemented parser yet — don't assume a directory's presence means the format is supported

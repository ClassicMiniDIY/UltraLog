---
paths:
  - 'src/app.rs'
  - 'src/state.rs'
  - 'src/settings.rs'
  - 'src/units.rs'
  - 'src/parsers/types.rs'
  - 'src/ui/settings_panel.rs'
  - 'src/ui/chart.rs'
  - 'src/ui/scatter_plot.rs'
  - 'src/ui/histogram.rs'
  - 'src/ui/laps.rs'
  - 'src/ipc/handler.rs'
---

### Data Flow

**Startup and Spec Loading:**

1. **App initialization** - `registry.rs` parses the YAML embedded from `spec/openecu/` on first
   access. No network, no cache, no background thread.
2. **Normalization maps built** - Extract `source_names` from adapter specs to build field name mappings

**File Loading and Visualization:**

1. Files are loaded asynchronously via `start_loading_file()` → background thread
2. Parser converts file (CSV or binary) to `Log` struct with channels, times and a `ColumnStore` (one `Vec<f64>` per channel, the only copy of the values)
3. Field normalization optionally applied using spec-driven or custom mappings to standardize channel names
4. User selects channels (raw or computed) → added to `selected_channels` with unique color assignment
5. Computed channels evaluate formulas across all records with time-shifting support
6. Chart renders downsampled data from cache, limited to 2000 points per channel using LTTB algorithm
7. Unit conversions applied at display time based on `unit_preferences`

**Adapter Spec Loading:**

```text
spec/openecu/*.yaml  --include_str!-->  EMBEDDED_ADAPTERS / EMBEDDED_PROTOCOLS
                                              |
                                        parsed once (LazyLock)
                                              |
                              ADAPTER_SPECS, PROTOCOL_SPECS, and the
                              normalization and metadata maps built from them
```

One tier, resolved at compile time. There is no fallback because there is nothing to fall back
from.

### Settings Persistence Contract

`UserSettings` (`src/settings.rs`) is a `Serialize`/`Deserialize` struct persisted as JSON at `{app_data_dir}/UltraLog/settings.json` (or `.../ultralog/settings.json` on Linux). It currently covers: `language`, `scroll_to_zoom`, `show_grid`, `hover_readout` (default on), `recent_files`, `grid_opacity`, `unit_preferences`, `font_scale`, `color_blind_mode`, `ultra_intensity`, `high_contrast`, `field_normalization`, `cursor_tracking`, `auto_check_updates`, `custom_normalizations`, and the Track Map preferences (`tile_provider`, `tile_cache_max_mb`, `tiles_enabled`, `tile_opacity`, `tile_grayscale`, `tile_notice_seen` with the older `tile_privacy_notice_seen`, `hidden_widgets`), and `export` (the ExportDialog's last format and theme per format, plus the CSV flag and range), `power_unit` (Pulls tool), `health_auto` and `health_limits` (Health tool), `hints_seen` (one-time hints by id), `open_sections` (side-panel sections the user opened or closed, by id), `open_with` (what a log opens on: the Overview starter view or an empty chart), `favourite_channels` (raw channel names, listed first in the Channels panel of every log), `compact_cards` (default on) and `view_window_seconds` (the follow window; read through `UserSettings::follow_window`, which keeps it in the slider's 5 to 120 s).

- **Load** - `UltraLogApp::new` calls `UserSettings::load()` and copies each field into the corresponding live `UltraLogApp` field (e.g. `app.color_blind_mode = user_settings.color_blind_mode`).
- **Save** - `UltraLogApp` implements `eframe::App::save`, which eframe calls on its auto-save interval (~30s) and again at shutdown. `save()` rebuilds a `UserSettings` from the current live fields, and only writes to disk if it differs from the last-loaded/saved value.
- **Defaults for new fields must match the in-app default, not the type default.** `serde(default)` on a `u8` gives 0; `ultra_intensity` uses `default_ultra_intensity`, which returns `theme::DEFAULT_INTENSITY` (0, Stealth), so a 2.x settings file opens at the same level as a new install (`test_settings_from_before_3_0_open_at_stealth`). `DEFAULT_INTENSITY` is the default only; the Night Drive anchor that `tokens_at` blends around is `NIGHT_DRIVE_INTENSITY` (35).
- **Load-bearing invariant:** because the sync is manual field-by-field (not `#[derive]` magic), **any new persisted preference must be added in three places**: the field on the `UserSettings` struct, the copy in `UltraLogApp::new`, and the reconstruction in `eframe::App::save` in `src/app.rs`. Missing any one of the three means the preference silently resets on restart or never saves at all.

### Column Store Contract (src/parsers/types.rs `ColumnStore`)

Since 3.6.0 a `Log` holds its values column-major: `Log::columns` is a `ColumnStore`, one
`Vec<f64>` per channel. It replaced `Log::data: Vec<Vec<Value>>` (one heap row per record) and
the lazy `OnceLock` transpose `LoadedFile::channel_columns`, which built a second copy of every
channel on the UI thread the first time any channel was read (599 ms and +840 MB on an
830,000 × 100 CSV). Design: `docs/plans/2026-12-12-columnar-store.md`.

- **One copy, borrowed.** `Log::channel(i)`, `LoadedFile::get_channel_column(i)` and
  `UltraLogApp::get_channel_data_ref` all borrow the stored column. Never add a second
  transposed or cached copy of a whole column; `Log::get_channel_data` (owned) is for callers
  that really need a `Vec`. `Log::record_count()` is the record count (it was `data.len()`).
- **Ragged rows keep the old meaning.** `push_row` writes `row[i]` to column `i` for each `i`
  the row has, so a short row leaves later columns one short: exactly what the old
  `filter_map` over rows returned, so every fixture is bit-identical. A ragged column is
  *misaligned* with `times`, and every consumer that pairs them checks lengths
  (`channel_series`, `tables::mapped_column`, the chart, CSV export). Values past the channel
  count are dropped and counted in `ColumnStore::dropped_values()`, which parser tests assert is
  0 (the old per-row width checks caught such rows). `Log::value(record, i)` reads position
  `record` of the column, which for a ragged log is not the value from row `record` of the file.
  The same holds for computed channels: the expression engine reads `value(record, i)`, so on a
  ragged log every record after the short row evaluates against the next row's value (the old
  row store gave 0.0 for the missing cell and kept later rows in place). No parser produces
  ragged rows today; a parser that can must not rely on either behaviour.
- **Recordings and filled readings** (4.0.0). `recordings()` gives the record ranges of the recordings
  in one file: Haltech `Log :` lines between data rows, an MSL step back of over 1 s, a repeated
  Torque header. `filled()` lists stretches of 1 s or more where the file says "no reading" and the
  parser repeated the last value (Haltech sentinel only; a blank cell does not count, because slow
  channels are blank on most rows). Both only describe the data: the values are the same as before.
  A parser that learns of a restart should call `start_recording()` before it pushes the row.
- **The expression engine takes `&ColumnStore`** (`evaluate_all_records*`, `generate_preview`,
  `compute_*_statistics`; pass `&log.columns`). The record count is `ColumnStore::len()`.
- **Parsers** end in a `ColumnStore` sized to `channels.len()` and call `finish()`. The text
  parsers write it directly (`with_capacity` then `push_row` / `push_value_row` per record), so a
  parse holds one copy of the values. Haltech and Locomotive parse in parallel through
  `parsers::par_lines::parse_lines`: chunks of at most 512 lines and 51,200 values (so a
  1,081-channel PC log does not hold hundreds of MB per batch), one batch of chunks per round (2 per worker
  thread), handed to a sequential sink in file order, so carried state (last value, midnight
  offset, first timestamp) stays sequential and only one batch of parsed values is alive. The
  binary parsers write directly too: MLG and Emerald per record, AiM after a first pass that
  counts its `)(G` records (so the columns are allocated once), Link per channel with
  `ColumnStore::from_columns` (its samples are already per channel). No parser uses
  `ColumnStore::from_rows`; it and `From<Vec<Vec<Value>>>` hold rows and columns at once and are
  for tests and fixtures only. Do not add a parser on them.
  Size the store with `parsers::types::line_count`, an exact row count, or bytes left over the
  smallest possible record (MLG, which counts an unknown field type as one byte so a corrupt
  header cannot reserve gigabytes), never a count the file states about itself or a
  bytes-per-row guess: the reserve is channels × rows × 8 bytes and Windows commits it.
  MegaSquirt's `Total Frames:` once sized every column, so an edited header could abort the app. Building a `Log` in a test: `columns: rows.into()`
  (`From<Vec<Vec<Value>>>`, as wide as the widest row).
- **AiM is parsed from the loader's bytes** (`Aim::parse_bytes`), not re-read from disk.
  `Advice::Sequential` on the map was measured and gave no gain, so it is not used.

### Chart/Scatter Cache Invalidation Contract

Several `UltraLogApp` fields cache expensive per-file, per-channel computations across frames:

- **`downsample_cache`** (`(file_index, channel_index) -> (DownsampleViewKey, Vec<[f64; 2]>)`) - LTTB-downsampled chart points, tagged with the view key (zoom/bucket state) they were computed for. Read/written in `src/ui/chart.rs`.
- **`minmax_cache`** (`CacheKey -> Option<ChannelExtrema>`) - Per-channel min and max of the *finite* values with the record of each (first minimum, last maximum). It feeds the chart's y scale, the selected-channel cards and the histogram's Auto-range defaults, so none of them scans a whole column per frame. `None` is cached for a non-empty channel with no finite value; an empty slice (an unevaluated computed channel) is never cached. Read it through `get_channel_extrema` / `get_channel_min_max`.
- **`range_stats_cache`** (`RangeStatsKey -> Option<RangeStats>`) - range statistics per file, channel, range (bits, in the file's own time) and display unit; see the Range Statistics Contract. **Cleared wherever `downsample_cache` is.**
- **`histogram_grid_cache`** (`HistogramCacheKey -> Arc<HistogramBins>`) - binned histogram grids (`ui::histogram::bin_histogram`). The key holds every input besides the data: file, X, Y, Z (none in Hit Count mode), grid size, custom ranges, enabled sample filters (floats by bits) and the active expression filter's formula. Cleared at `HISTOGRAM_CACHE_MAX_ENTRIES` and **wherever `scatter_histogram_cache` is cleared**.
- **`scatter_histogram_cache`** (keyed by `ScatterCacheKey { file, x, y, z }`) - binned `ScatterGrid`s (or the `ScatterError` that refused one) for the scatter view (`src/ui/scatter_plot.rs`). The Z statistic and colour range are applied at draw time, so they are not in the key. Cleared when it reaches `SCATTER_CACHE_MAX_ENTRIES` (a 512² grid with Z planes is ~5 MiB).

None of these caches holds a copy of a whole raw column: raw channels are borrowed from
`log.columns` (Column Store Contract), so loading or reading a channel invalidates nothing.

**Load-bearing invariant:** these caches are keyed by index (file index / channel index), not by identity. Any code path that mutates or reindexes channel data — removing a file, or removing/editing a computed channel (which shifts later computed channels' indices down) — **must clear the relevant caches**, or stale entries will silently render the wrong data against a different channel's index. See `remove_computed_channel` and the file-removal path in `src/app.rs`, and `handle_delete_computed_channel` in `src/ipc/handler.rs`, for the current call sites (`self.downsample_cache.clear()`, `self.range_stats_cache.clear()`, `self.minmax_cache.clear()`, `self.scatter_histogram_cache.clear()`, `self.histogram_grid_cache.clear()`). The assumed-time-unit switch clears them too, because it re-evaluates time-shifted computed channels in place. **Every removal of a computed channel goes through `remove_file_computed_channel`** (`src/ui/laps.rs`): the Computed Channels window (`remove_computed_channel`), MCP `delete_computed_channel` and the lap channels. It takes the channel off every tab's chart, shifts later selections down one, calls the remap below and clears the six caches. Until 4.2.0 the first two removed the list entry themselves and left `selected_channels` alone, so the removed channel's card drew the next channel's data. Never `remove` from `file_computed_channels` directly. It calls `remap_selections_after_computed_removed`, because scatter and histogram selections are channel indices too: a selection of the removed channel is cleared and later indices shift down. For a scatter plot that is X, Y and Z (Z falls back to Hits; `ScatterPlotConfig::remap_after_channel_removed`). For the histogram of every tab whose own file lost the channel it is X, Y, Z and each sample filter's channel (a filter on the removed channel is dropped, and the selected cell is cleared; `HistogramConfig::remap_after_channel_removed`). Until 2026-12 the histogram was not remapped and silently binned whatever channel took the old index. A new view that stores channel indices must join this function.

A cache that holds derived **colours** has a second key: `UltraLogApp::theme_generation`, which
increments on every theme install. The Track Map's coloured-polyline cache stores it
(`theme_generation` in `state.rs`) and rebuilds when it differs, so a change of intensity, Color
blind mode or High contrast never leaves the old palette on screen.

### Assumed Time Unit Contract (src/state.rs `TimeUnit`, `UltraLogApp::set_assumed_time_unit`)

Two parsers guess a time unit when the file names none: the generic fallback assumes seconds
(`GenericMeta::time_unit_assumed`) and the RomRaider catch-all assumes milliseconds for a bare
`Time` header (`RomRaiderMeta::time_unit_assumed`). `TimeUnit::assumed_by(&log.meta)` maps
those flags to `LoadedFile::assumed_time_unit` at load; a parser that adds a guess must set a
meta flag and add an arm there, or the user is never told.

- **Told on load, switched in the Files panel.** A guessed file gets a warning toast
  (`toast.time_unit_assumed`) instead of the success toast, and its file card shows the note and
  an `s | ms` segmented control.
- **The switch rescales in place, no reload.** It divides or multiplies `log.times` by 1000
  (a round trip is exact to within 1 ulp), then: re-evaluates computed channels whose formula
  has a time shift (`@-0.5s`) or a window function (`rate`); drops the file's `analysis_results`, its events from every
  table-generator accumulator (by `load_id`) and the run reports; clears the downsample, min/max
  and scatter caches and `chart_last_x_bounds`; and, in every tab where the file is log A or B,
  resets the compare offset to 0 (an alignment does not survive a rescale) and cancels a pending
  Align-at-cursor pick, drops the track-map cache and laps when the file is log A (lap times and
  the GPS jump filter use time), recomputes the time range, puts log A's cursor back on the same
  record and resets `chart_interacted` so the initial zoom applies. Analysis-derived computed channels are kept as
  they are (they are index-aligned; a time-based filter in one would need re-running by hand).
- **MCP sees it too.** `FileInfo::time_unit_assumed` (`get_state`, `load_file`) is `"s"` / `"ms"`
  for a guessed file and `null` otherwise. The `set_time_unit` tool (`IpcCommand::SetTimeUnit`)
  calls the same `set_assumed_time_unit` as the switch and refuses a file that states its unit.
- Session-only: the choice is not persisted, and reloading the file guesses again.

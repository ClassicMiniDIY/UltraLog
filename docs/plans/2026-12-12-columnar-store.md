# Columnar log store (large-log phase 2)

Status: **in progress** — PR 1 (#141) and PR 2 (#142) merged, PR 3 (#143) open, PR 4 (binary parsers) done; measured results at the end. Target release: 3.6.0 (`release/3.6.0`).
Research: `workbench/research/2026-12-10-ultralog-large-logs.md`, options 2, 3 and 8. Phase 1
(frame-time caches, borrowed slices) shipped in 3.5.0.

## Problem

`Log` keeps every record as its own heap row (`data: Vec<Vec<Value>>`). The UI reads columns, so
`LoadedFile::get_channel_column` builds a second, column-major copy of **every** channel the
first time any channel is read. That copy is built on the UI thread and kept for the life of the
file.

Benchmark (`src/large_log_bench.rs`, 622 MB CSV, 830,000 rows × 100 channels, RomRaider path,
macOS, release build, `release/3.6.0` at `1af2c25`):

| Point | Heap live (peak) | RSS (max) |
|---|---|---|
| After load | 691 MB (699 MB) | 1,220 MB (1,417 MB) |
| After first channel cards frame | **1,531 MB** | 1,225 MB |
| After chart and histogram | 1,534 MB | 1,244 MB |

| Timing | Value |
|---|---|
| Load (`load_file_sync`) | 3.9 s |
| First frame that reads a channel (cards) | **599 ms**, on the UI thread |
| Steady frames (cards / chart / histogram, median) | 0.04 / 0.09 / 0.22 ms |

- The parsed data is 664 MB (830,000 × 100 × 8 bytes) plus 6.6 MB of `times`. The row store
  holds that plus 20 MB of row headers. The transpose then adds 840 MB, more than the data,
  because each column is collected from a `filter_map` with no size hint and grows by doubling.
- Heap is counted by a counting allocator in the benchmark (added in this work). macOS
  compresses idle pages, so its RSS and physical-footprint figures understate the store (RSS is
  below the live heap above). RSS max includes the 622 MB mapped file during the parse.
- The 3.66 GB figure in the brief is `ru_maxrss` from an earlier run, which also counts the mapped
  file and ran before macOS compressed anything.

## Goal

- One store, column-major, no row copy. Steady memory close to the parsed data
  (8 bytes × records × channels, plus `times`).
- No full-file copy on the UI thread.
- Every parser writes into the store.
- Values bit-identical to today on every fixture in `exampleLogs/`.

Non-goals: f32 storage (research option 7), lazy mmap-backed columns (option 8), a min/max
pyramid (option 4), a faster generic parser (option 3 beyond what falls out of this work).

## Design

### `ColumnStore` (`src/parsers/types.rs`)

```rust
pub struct ColumnStore {
    columns: Vec<Vec<f64>>, // one Vec per channel
    records: usize,         // number of push_row calls
}

impl ColumnStore {
    pub fn new(channels: usize) -> Self;
    pub fn with_capacity(channels: usize, records: usize) -> Self;
    pub fn from_rows(channels: usize, rows: Vec<Vec<Value>>) -> Self; // consumes rows one by one
    pub fn push_row(&mut self, row: &[f64]);
    pub fn push_value_row(&mut self, row: &[Value]);
    pub fn finish(&mut self);                     // shrink_to_fit every column
    pub fn len(&self) -> usize;                   // records
    pub fn channel_count(&self) -> usize;
    pub fn column(&self, channel: usize) -> Option<&[f64]>;
    pub fn column_mut(&mut self, channel: usize) -> Option<&mut [f64]>;
    pub fn value(&self, record: usize, channel: usize) -> Option<f64>;
    pub fn heap_bytes(&self) -> usize;
}
```

- **One `Vec<f64>` per channel**, not one flat buffer. A flat buffer needs the record count before
  the first row; most parsers do not know it, and a final transpose would bring the second copy
  back. 100 allocations instead of 830,000.
- **Ragged rows keep today's meaning.** `push_row` writes `row[i]` to column `i` for each `i` the
  row has, so a short row leaves later columns one shorter. That is exactly what
  `Log::get_channel_data` (a `filter_map` over rows) returns now, so `channel_series`,
  `mapped_column` and the chart keep refusing a ragged pair for the same reason. Values past the
  channel count are dropped; nothing could read them.
  - One edge changes: `value(record, channel)` reads `column[channel][record]`. For a ragged log
    that is not the value in row `record`. Only `get_value_at_record` uses it, and a ragged pair
    is already refused everywhere data is served or plotted.
- **Capacity.** Text parsers reserve from a newline count (one vectorised byte scan) and call
  `finish()`. Reserved but unwritten capacity is untouched virtual memory, not resident.
- `Value` stays for now: parsers build rows of it, and `push_value_row` takes them without a
  copy per value.

### `Log`

```rust
pub struct Log {
    pub meta: Meta,
    pub channels: Vec<Channel>,
    pub times: Vec<f64>,
    pub columns: ColumnStore, // replaces `data: Vec<Vec<Value>>`
}
impl Log {
    pub fn channel(&self, idx: usize) -> Option<&[f64]>; // new, borrowed
    pub fn record_count(&self) -> usize;                 // new; was data.len()
    pub fn value(&self, record: usize, idx: usize) -> Option<f64>; // new
    pub fn get_channel_data(&self, idx: usize) -> Vec<f64>; // kept, now column.to_vec()
}
```

### Accessors: what stays and what changes

| Accessor | Change |
|---|---|
| `LoadedFile::get_channel_column(i) -> Option<&[f64]>` | **Same signature.** Now a direct borrow; the `OnceLock` transpose is deleted. |
| `UltraLogApp::get_channel_data_ref` / `get_channel_data` / `get_value_at_record` | Same signatures. |
| `minmax_cache`, `get_channel_extrema`, `get_channel_min_max` | Unchanged. Keys are still (file, channel) indices. |
| `Log::get_channel_data` | Kept (owned copy). Prefer `Log::channel`. |
| `LogDataAccess` (analysis) | Unchanged trait; the `Log` impl reads columns. |
| `tables::mapped_column` | Unchanged (owned `Vec`). |
| `Log.data` | **Removed.** Use `log.channel(i)`, `log.record_count()`, `log.value(r, i)`. |
| `expression::{evaluate_all_records, evaluate_all_records_with_stats, generate_preview, compute_channel_statistics, compute_all_channel_statistics}` | **Changed:** `log_data: &[Vec<Value>]` becomes `&ColumnStore` (pass `&log.columns`). Results identical. |
| Building a `Log` in tests | `Log { data: rows, .. }` becomes `Log { columns: ColumnStore::from_rows(n, rows), .. }`. |

The fuel-correction session is told of the two changed rows before PR 1 opens.

### `LoadedFile`

- `channel_columns: OnceLock<Vec<Vec<f64>>>` is deleted.
- `channels_with_data` is computed from borrowed columns on the loader thread, with no temporary
  vectors.

### Cache-invalidation contract

No change in substance: the caches still key on (file, channel) index, and the same paths must
clear them. The `CLAUDE.md` text that says the chart caches a "lazy column-major view" is updated,
and `Log::get_channel_data` is described as a column copy.

### Parsers

Every parser ends in `columns`. Three steps, so each PR stays reviewable:

1. **Shim (PR 1).** Parsers still build rows, then `ColumnStore::from_rows` consumes them one row at
   a time into pre-reserved columns, freeing each row as it goes. Peak during that conversion is
   about one copy of the data, because the reserved columns are only resident where written. Gets
   the steady-state and UI-thread wins for every format at once.
2. **Direct writes (PR 2, PR 4).** Text parsers, then binary parsers, call `push_row` with one
   reused row buffer. No `Vec<Vec<Value>>`, no 830,000 row allocations.
3. **Haltech and Locomotive (PR 3).** These are the two parallel parsers. Haltech's phase 2 holds
   `Vec<Option<Value>>` (16 bytes a cell) for the whole file. New shape:
   - split the data lines into chunks of about 16,384 lines;
   - parse a batch of chunks in parallel (rayon) into per-chunk column buffers plus a validity
     bitmap (1 bit a cell) for blank / sentinel fields;
   - append each batch in order to the final store, doing last-value fill and the midnight
     rollover sequentially, then drop the batch;
   - batch size is bounded (threads × 2 chunks), so peak is one copy of the data plus one batch.
   - Last-value fill must still run over rows that the width filter later drops, exactly as now.

### Memory mapping

Kept as it is: files over 10 MB are mapped for the parse and unmapped after. Not extended to lazy
mmap-backed columns (research option 8: CSV has no column access, the undefined-behaviour window
would grow to the whole session, Windows would lock the file, and load-time work reads every column
anyway).

Two small changes are measured in PR 1, and kept only if the numbers show a gain:

- `Mmap::advise(Advice::Sequential)` on Unix.
- Passing the mapped bytes to AiM and Emerald instead of reading the file a second time.

Note on the numbers: the heap counter is the figure the PRs are judged on. RSS max (and Linux
`VmHWM`) also counts mapped file pages, so it is reported beside it, not instead of it.

## PR plan (all into `release/3.6.0`)

| PR | Content | Expected effect (622 MB CSV) |
|---|---|---|
| 1 `refactor(store)` | `ColumnStore`, `Log.columns`, readers on columns, expression API on `&ColumnStore`, delete `channel_columns`, `from_rows` shim in every parser, bench memory report, CLAUDE.md | Heap 1,531 MB → about 672 MB; first channel frame 599 ms → under 1 ms; load peak about 700 MB |
| 2 `perf(parsers)` text | RomRaider, generic, ECUMaster, MegaSquirt, MSL, MHD, ME, RaceChrono, BlueDriver, DynamicEFI, Tactrix, Torque, Woolich write columns directly | Fewer allocations, faster load, lower parse peak |
| 3 `perf(haltech)` | Chunked parallel Haltech and Locomotive into columns; bench gains a Haltech generator | Haltech parse peak from about 2× to about 1× data |
| 4 `perf(parsers)` binary | MLG, Link, AiM, Emerald direct; remove the `from_rows` shim if unused | Same, binary formats |

Each PR: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`,
`RUSTDOCFLAGS='-D warnings' cargo doc --no-deps`, `cargo test`, the bench before and after, a Code
Reviewer pass on Opus, then Cole's OK before it opens.

**Bit-identity check:** before PR 1, a throwaway test dumps every fixture in `exampleLogs/`
(times and each column, as f64 bits) through `load_file_sync` to a hash file outside the repo.
Each PR re-runs it and the hashes must match.

## Risks

- **Test churn.** About 200 test lines read `log.data`. They move to `log.channel(i)` /
  `log.value(r, i)`. Mechanical, but large; PR 1 is big for that reason.
- **Sibling branch.** `feature/fuel-correction` rebases onto PR 1. It reads data through the
  accessors that stay, so the expected conflict is small.
- **Ragged `value()` edge** (above). Accepted.

## Decisions (Cole, 2026-12-12)

1. The five `expression` functions take `&ColumnStore`; `times` stays a separate argument.
2. `Log.data` is removed outright in PR 1. No deprecated alias.
3. Ragged rows keep today's behaviour (short columns, bit-identical). No NaN or last-value padding.
4. Scope for 3.6.0 is all four PRs.
5. Memory mapping: measure `Advice::Sequential` and passing the map to AiM and Emerald; keep each
   only if the benchmark shows a gain, and report the numbers either way. No lazy mmap-backed
   columns.

## Results (622 MB CSV, 830,000 × 100, RomRaider path, macOS, release)

| | Baseline | PR 1 | PR 2 |
|---|---|---|---|
| Load time (warm) | 3.0–3.9 s | 3.0–3.5 s | 3.0–3.4 s |
| Heap peak during load | 699 MB | 1,355 MB | **671 MB** |
| RSS after load | 1,220 MB | 1,462 MB | **683 MB** |
| RSS max during load (includes the 622 MB map) | 1,417 MB | 2,084 MB | **1,305 MB** |
| First channel-cards frame | 599 ms | 14 ms | 11–12 ms |
| Heap after all views | 1,534 MB | 675 MB | 675 MB |

- PR 1 raised the load peak: rows and columns lived side by side, and freed rows stayed in
  malloc's free lists. PR 2 removes the rows for every text parser, so the peak is now one copy.
- Memory mapping (PR 1): `Advice::Sequential` gave no gain (3.1 s either way) and is not used.
  AiM from the loader's bytes gave no time gain (0.23 s) but drops a second heap copy of the
  file, so it is kept. Emerald needs two files and they are small, so it is unchanged.
- Every PR re-ran the fixture hashes: all 62 files in `exampleLogs/` are bit-identical.

### PR 3: Haltech and Locomotive (generated 377 MB Haltech export, 830,000 × 100)

| | Before (release/3.6.0 at #142) | PR 3 |
|---|---|---|
| Load time (warm) | 0.9 s | 0.6–0.9 s |
| Heap peak during load | 2,036 MB | **717 MB** |
| RSS after load | 2,278 MB | **740 MB** |
| RSS max during load (includes the map) | 2,655 MB | **1,117 MB** |

- Before, the parse held every row three times over: parsed `Option<Value>` rows (16 bytes a
  value), the filled `Vec<Value>` rows, the length-filtered copy, then the columns.
- `par_lines` parses one batch of 512-line chunks (2 per worker thread) in parallel, then feeds
  them to a sequential sink in file order. 4,096- and 1,024-line chunks peaked at 992 and 764 MB
  with the same load time, so 512 was kept. Review: a chunk sized in lines alone held about
  320 MB per batch on a 1,081-channel PC log, so a chunk is also capped at 51,200 values
  (`CHUNK_VALUES`) and reserves its buffer up front. A generated 80,000 × 1,081 Haltech export now
  peaks 31 MB over its 693 MB store.
- Besides the fixtures, a generated 20,000-row Haltech file (midnight wrap, a backwards jitter,
  sentinels, `N/A`, blank, short and wide rows, two `Log :` lines, 39 chunks over two batches) and
  a 15,000-row Locomotive file hash identically through the old and the new parser.

### PR 4: binary parsers (largest fixtures, `ULTRALOG_BENCH_FILE`)

| File | Store | Heap peak before → after | RSS after load before → after |
|---|---|---|---|
| AiM `BMW_THill 5mi_BY_Race_a_1448.xrk` (22 MB, 107,401 × 269) | 232 MB | 466 → **234 MB** | 542 → **247 MB** |
| rusEFI `rusefilog.mlg` (1,702 × 968) | 13 MB | 32 → **18 MB** | 43 → **29 MB** |
| Link `ECU Log 2024-03-22 11;20;32 am.llg5` (25,453 × 50) | 10 MB | 30 → **19 MB** | 41 → **29 MB** |
| Emerald `EM Log MG ZS Turbo short drive.lg1` (9,467 × 8) | 1 MB | 2 → **1 MB** | 11 → **10 MB** |

Load times are unchanged (AiM 0.2 s, the others under 0.05 s).

- MLG sizes the store from the exact record size (header + fields + CRC) instead of 4 bytes a
  field, and checks each record's width as it is pushed.
- AiM finds its records in a first pass and decodes them in a second, so the columns are
  allocated once at the right size. The scan was already there; it is not repeated.
- Link's samples are per channel already: each column is built straight from them on the common
  timeline (same binary search, same 50,001-sample cap), with no rows.
- `ColumnStore::from_rows` stays for tests and fixtures only; no parser calls it.

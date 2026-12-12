# Fuel Correction table (UltraLog 3.6.0)

Status: **approved by Cole 2026-12-12** (decisions in section 9). v2 takes in a skeptical Opus review.
Branch `feature/fuel-correction`, PRs into `release/3.6.0`.

Source: `workbench/research/2026-12-10-ultralog-competitor-gap.md`, Option 1 (gaps 2 then 1).
That report was checked against 3.3.0. The Log Viewer CSV export has shipped since (3.5.1), so
its gap 4 is closed and is not in this plan.

## 1. What the tool is

A table on the tune's own fuel-table breakpoints. Each cell holds the fuel change that would
have put measured lambda on target, taken only from steady-state samples. It is the
MegaLogViewer HD histogram workflow and the Link PCLink Mixture Map, built on the existing table
framework (`src/analysis/tables/`): multi-log accumulation, median + MAD cells, confidence
tiers, the heatmap, the event inspector and the ExportSheet.

User flow:

1. Copy the fuel table from NSP / PCLink / TunerStudio, axes included, and click **Paste fuel
   table**. Its breakpoints become the table axes. Typing breakpoints also works.
2. Check the auto-mapped channels: RPM, load, lambda, target, and the gate channels.
3. **Run** on the current log; **Add current file** for more logs.
4. Read the suggested correction per cell, with visits, dwell time and confidence.
5. **Copy corrected table**: the pasted table times the correction, in the same layout and
   number format as pasted. Cells without enough evidence, and flagged cells, keep the original
   value. Paste it back into the ECU software, re-log, run again.

## 2. PR order

The task brief said formulas first. The review showed formulas are not on the fuel tool's
critical path (the expression gate is optional), and the expression filter needs the row store,
which `columnar-logs` is changing now. Recommended order (Q6):

| PR | Scope | Days |
|---|---|---|
| A | Breakpoint axes: `AxisSpec::from_breakpoints`, a strict table paste parser, pasted-axis units. Histogram uses them (no resampling). | 2 |
| B | Fuel Correction tool, docs, wiki page | 4–5 |
| C | Comparisons, logic and `if()` in formulas | 1–2 |
| D | Expression filter for histogram and Fuel Correction, after `columnar-logs` lands | 1–2 |

Each PR passes `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`,
`RUSTDOCFLAGS='-D warnings' cargo doc --no-deps` and `cargo test`, and gets an Opus Code
Reviewer pass before Cole's OK to open it.

## 3. PR A — breakpoint axes and the table parser

The table that goes back into an ECU passes through this parser twice, so it must be strict.
The present `paste_table_from_clipboard` (`src/ui/histogram.rs:2410`) is not: an unparseable
cell shifts the row left, `"0,95"` becomes 95, row 1 / column 1 are always taken as axes, and a
descending Y axis (TunerStudio puts high load on top) is sorted without reversing the rows.

New `src/analysis/tables/paste.rs`:

- **Refuse** ragged rows and non-numeric cells, with the row and column in the error.
- Detect the decimal separator (`.` or `,`) and the field separator (tab, `;`, spaces). Keep
  both for output.
- Detect whether the first row and first column are axes (monotonic, and the corner cell empty
  or non-numeric). Without axes, ask for breakpoints.
- Detect ascending or descending order per axis; keep it for output. **Transpose** toggle for
  ECUs that put load across the top.
- Refuse more than 64 breakpoints per axis (`MAX_BINS_PER_AXIS`) instead of truncating.
- Round-trip test: paste, then copy with 0 % change, gives byte-identical text, for NSP, PCLink
  and TunerStudio samples (and a decimal-comma one).

Edge rule (D1): **cells are centred on the breakpoints.** Inner edges sit at the midpoints
between breakpoints. **The outer edges are open**: a sample beyond the last breakpoint counts
toward it, as the ECU clamps there. High-RPM and high-boost data must not fall out of the
axis. Nearest breakpoint under-corrects samples between breakpoints, so convergence can take
another iteration; the help text says so (Q1).

**Load units (blocker in v1).** UltraLog shows Haltech `Manifold Pressure` as **gauge** kPa
(`ChannelType::Pressure` is `x/10 − 101.3`; the fixture runs −82 to +37 kPa). If the pasted
table's MAP axis is absolute, every row is off by 101.3 kPa. So the pasted Y axis has a unit
selector: kPa absolute, kPa gauge, psi gauge, bar gauge, %. Defaults:

- If the breakpoints are all ≥ 0 and the load channel's median is < 0, suggest kPa absolute
  and show the mismatch.
- Warn when more than 30 % of running samples are outside the breakpoints.

Q4 asks what NSP shows on the R3 car.

Histogram: `HistogramConfig` gains `x_axis` / `y_axis: Option<AxisSpec>`. When set, binning uses
`AxisSpec::bin_index`; the table operation (+ − × ÷) runs without `resample_table`; *Copy
result* and the exports label cells with the breakpoints.

## 4. PR B — the Fuel Correction tool

### 4.1 Where it lives

`ActiveTool::FuelCorrection`, appended to `ActiveTool::ALL`. `KEYS` in `src/app.rs` (zipped with
`ALL`) gets a sixth key, so Cmd+6 works; the CLAUDE.md sentence "appended there and nowhere
else" is corrected. `GeneratorKind::FuelCorrection`, `src/analysis/tables/fuel_correction.rs`.
Setup in Tool Properties, grid in the central panel, state in `UltraLogApp::table_generator`
(multi-log, survives tab and tool switches).

### 4.2 Channel roles

| Role | Req. | Haltech fixture pick | Notes |
|---|---|---|---|
| `Rpm` | yes | `RPM` | X axis |
| load | yes | `Fuel - Load (MAP)` | The ECU's own fuel-table load channel first (S5), then MAP, then TPS |
| `Lambda` | yes | `Wideband O2 1` | single sensor beats `Overall` |
| `LambdaTarget` | see 4.3 | `Target Lambda` | |
| `ClosedLoopState` (STFT) | no | `O2 Control Bank 1 Short Term Fuel Trim` | |
| `LongTermTrim` (new) | no | none logged | |
| `TpsRate` | no | `Throttle Position Derivative` | else computed |
| `FuelCut` | no | `Decel Cut State` | |
| `CutActive` (new) | no | `Cut Percentage` | limiter, launch, flat shift, traction |
| `InjectorDuty` (new) | no | `Injection Stage 1 Outputs Highest Duty Cycle` | |
| `FuelPressure` + expected (new) | no | `Fuel Pressure`, `Fuel Pressure Expected` | |
| `AeActive` | no | `Transient Throttle Fuel Peak Synchronous Output` | see 4.5 |
| `CoolantTemp` | no | `Coolant Temperature` | |
| `Clutch` | no | `Clutch State` (tie with `Clutch Switch Input State`, flagged ⚠) | |

Data is read only through `mapped_column` (`Log::get_channel_data`, alignment checked), as the
other generators do. No row-store access, no new storage code.

### 4.3 Target

- **No target channel means no correction by default.** A fixed λ 1.00 would read every
  rich-target boost cell as too rich and suggest removing 15–22 % fuel under boost (the fixture
  target is 0.78–0.86 λ above 0 kPa gauge). Without a target channel the user pastes a target
  table (same parser), or the tool shows only measured λ and λ error, and both copy-outs are
  off.
- Haltech also logs `O2 Control Bank 1 Target`. The tool uses the fuel target (`Target
  Lambda`), which is what the ECU's fuel calculation aims at; the help text names it.

### 4.4 Units and the correction maths

Lambda and target are each converted to λ on their own (λ = AFR / stoich), using
`detect_fuel_mixture_unit` (`src/analysis/afr.rs`) for the unit. The stoich parameter is **the
wideband's display stoich**, not the fuel's (a wideband shows gasoline-scale AFR on E85 too).
If both channels are AFR, stoich cancels out of the correction; if one is AFR and one is λ, it
does not, and the UI says so. Displayed measured / target values follow the `afr_lambda`
preference.

For one sample at time `t`, with `d` the transport delay (4.6):

```
λm   = measured lambda at t + d
λt   = target lambda at t
trim = STFT multiplier at t × LTFT multiplier at t   (1.0 for an unmapped role)

correction = (λm / λt) × trim
```

- Lean (λm > λt) gives > 1, more fuel. If the ECU already added 5 % and the mixture still reads
  2 % lean, the base table needs 1.02 × 1.05 = 1.071. Ignoring trim understates the correction
  by whatever the ECU applied while logging.
- It is exact when delivered fuel is proportional to the table value: VE tables (Haltech VE
  mode, Link, Speeduino, rusEFI) and effective-pulse-width tables with dead time added
  separately. The help text says it is not exact for tables that include dead time.

**Trim scale**, by evidence in this order, and shown in the run report:

1. The channel unit (Haltech `Percentage` → percent).
2. The p1–p99 range of the data: a multiplier stays in 0.6–1.5; a percent trim spans about ±5
   to ±25 around 0; percent-of-base (Speeduino `Gego`) stays in 60–150.
3. Ambiguous → refuse to fold and say why. Never guess from the median alone (a +1 % median
   would read as a multiplier, and +5 % would apply as ×5).

**Trim sign**: run both signs and keep the one with the lower median within-cell spread. With
the right sign the trim cancels the lambda swing it causes; with the wrong sign it adds to it.
The report shows the detected sign and the spread under both; the user can override. Checked on
the Haltech fixture: trim and λm/λt correlate positively (r = 0.38 over 171k samples; median
trim −1.3 % when lean, −8.5 % when rich), so positive = more fuel there, and the STFT reads
exactly 0 whenever `O2 Control State` ≠ 0 (inhibited). Folding is safe on Haltech without the
state channel.

> **AS-BUILT (PR B):** the sign is read from the controller's direction first (Pearson r of the
> raw trim against λm/λt − 1, |r| ≥ 0.1 decides), and the spread test is only the fallback, with
> a 20 % margin. On the Haltech multi-log the spread test alone chose "negative adds fuel"
> (6.73 % vs 7.58 %): the STFT sits pegged at −10 % in rich cells, where it cancels no swing.
> The correlation gives r = +0.34 over 48k kept samples, the right convention. A mapped channel
> named `total` (rusEFI `Fuel: Total correction`) is never folded.

v1's *Exclude closed loop* mode (drop samples where trim moved) is **removed**: it kept only the
cells that were already right. If a user wants to exclude closed loop, they do it by state, with
the expression filter (PR D). `O2 Control State` is a bit field; the preset decodes it.

### 4.5 Sample gates

A sample is used only if all gates pass. Rejections are counted per sample by reason
(`RunReport` gains per-sample counters, because `from_events` counts events), so the report
says what to fix: "62 % of running samples used; rejected: 18 % shift, 9 % fuel cut, ...".

| Gate | Default | Reason |
|---|---|---|
| Lambda valid: not a sentinel, 0.6 ≤ λm ≤ 1.35 | on | `InvalidSamples` |
| Lambda updating: new reading within 2 × effective update interval | on | `InvalidSamples` |
| Engine running ≥ 20 s and λm not flat for > 2 s (sensor warm-up, the 0.42 λ block in the fixture) | on | `SensorNotReady` (new) |
| Throttle steady: \|TPS rate\| ≤ 15 %/s over the last 0.3 s | on | `Unsteady` |
| MAP steady: \|dMAP/dt\| ≤ 30 % of current absolute MAP per second, over 0.3 s | on | `Unsteady` |
| Shift: RPM drops > 300 rpm in 0.2 s, or rises faster than 3000 rpm/s (a steady pull passes) | on | `GearShift` |
| Settle hold-off after any rate gate fails | 0.3 s | `Unsteady` |
| Target changing: \|dλt/dt\| ≤ 0.1 λ/s | on | `Unsteady` |
| Fuel cut active, and 1.0 s after | if mapped | `FuelCut` |
| Ignition / fuel cut (limiter, launch, flat shift, traction) active, and 0.5 s after | if mapped | `CutActive` (new) |
| ECU AE output active, and 0.3 s after | if mapped | `AeActive` (new) |
| Coolant below 70 °C | if mapped | `ColdEngine` |
| Clutch in | if mapped | `Clutch` |
| Injector pulse width below a floor (non-linear region) | if PW mapped | `LowPw` |
| Expression filter false (PR D) | off | `Filtered` (new) |
| Outside the breakpoints after clamping | n/a | `OutOfAxis` |

Why the rates changed from v1: on the fixture, 48 % of samples above 10 kPa gauge had
|dMAP/dt| > 20 kPa/s and 9 % had |dRPM/dt| > 500 rpm/s. A steady-throttle pull is quasi-steady
for fuel, and the boost cells are the ones that matter for lean safety. PR B records the
boost-cell rejection rate on the fixture and tunes these defaults on it.

AE on Haltech: `Transient Throttle Load Derivative` matches today's `AeActive` hint but is a
load derivative, not an activity flag. It duplicates the rate gates and rejects about 8 % of
samples. This tool prefers the AE fuel output (`Transient Throttle Fuel Peak Synchronous
Output` > 0) through a per-tool hint; if only a derivative is available, the AE gate is off
because the rate gates already cover it.

Enrichments the log does not carry (warm-up, IAT, after-start) show up as table error. The
coolant and engine-running gates cover the common ones; the help text says so.

### 4.6 Delay compensation

As Accel Enrichment does: per sample, the matching cell of the session's Lambda Delay table if
that cell is Medium or High (load looked up with AE's `load_for_delay`, since the delay table
may be on TPS), else a fixed delay. `run_table_generator` builds `delay_grid` only for Accel
Enrichment today (`src/ui/table_generator.rs:641`); PR B extends it. The fixed default scales
with RPM (`clamp(0.75 s × 1000 / rpm, 0.08, 0.6)`, so 375 ms at 2000 rpm and 125 ms at 6000 rpm)
instead of one 150 ms figure, which is too short at idle. The inspector shows the delay used. A
λ reading past the end of the log drops the sample.

### 4.7 Evidence: visits, not samples

Consecutive samples are not independent, and one event per sample is 90 000 events for a 30
minute 50 Hz log. So:

- A **visit** is a continuous stay of kept samples in one cell, at least 0.3 s and 3 distinct
  lambda updates long (`TooShort` otherwise).
- Each visit is one `TableEvent`: `values` = correction % (median of per-sample correction,
  minus 1, × 100), λ error (median λm − λt), measured λ, target λ, trim %, dwell s. `time` is the
  visit start, so jump-to-log works.
- The cell value is the **median of visit medians.** The spread is the MAD of visit medians.
  One long cruise is one vote, so it cannot outvote other visits; the dwell is shown beside
  the value.

`TableEvent` needs no new field for this (v1's `visit_id` and segments are gone).

### 4.8 Confidence

`Confidence::classify` uses relative spread (MAD / |median|), which is infinite at 0 % and
tiny around a ratio of 1.0. `ConfidenceRule` gains an absolute-spread mode with a min-visits
rule, used only by this tool. Confidence is **computed once from the correction measure** and
applied to every measure and every export (today each measure is classified on its own, and
"measured λ" or "dwell" would get meaningless tiers).

| Tier | Rule (defaults) | On screen | Export (CSV / PNG / PDF / copy correction) | Copy corrected table |
|---|---|---|---|---|
| Empty | no visits | hatched | blank | original value |
| Low | < 3 visits, or total dwell < 2 s, or MAD of visit medians > 3 points | greyed, hatched | blank unless "include low" | **original value, always** |
| Medium | otherwise | value | value | corrected |
| High | ≥ 6 visits and dwell ≥ 5 s and MAD ≤ 1.5 points | value, bold badge | value | corrected |

Thresholds are advanced parameters; lowering them puts a warning on the report.

**Lean-out protection.** The value is always shown, never clamped (clamping hides a fault),
but these cells are left at the original value in *Copy corrected table* unless the user ticks
"include flagged cells":

- |correction| > 15 % (⚠ check wideband, injector data, fuel pressure).
- Any correction that removes fuel where target < 0.90 λ (a rich-reading wideband at WOT must
  not lean the boost cells).
- Injector duty above 85 % in the cell's visits (more table value cannot add fuel there).
- Fuel pressure below expected by more than 5 % in the cell's visits (a failing pump reads lean;
  adding fuel would hide it).

Empty, Low and flagged cells are never interpolated or filled from neighbours.

**Apply fraction** (Q3): corrected = pasted × (1 + fraction × correction). Default 100 %, which
is exact for VE tables, together with the protections above.

### 4.9 Outputs

- Heatmap: diverging map with rich · target · lean labels (`lean_is_positive` gains the new
  `lambda_error` key). Measures: correction %, λ error, measured, target, trim, dwell.
- Inspector: per cell, the visits with log, time, dwell, measured, target, trim, delay used.
  Click to jump to the log.
- **Copy correction (TSV)**: multipliers on the breakpoints, blank for Empty and Low.
- **Copy corrected table**: only when a table was pasted; the pasted layout, separators, decimal
  mark and axis order, as in 4.8.
- CSV, PNG, PDF through `table_export::table_sheet` and `export::cell_value`, so the formats
  blank the same cells.
- Wording: **"suggested correction"**; the help says to apply, re-log and run again.

### 4.10 Not in PR B

No tune-file writing (clipboard only), no MCP tool, no bilinear sample weighting (Q1), no
ignition or boost tables, no persisted parameters (session-only, like the other table tools).

## 5. PR C — conditional formulas

`src/expression/engine.rs`:

- Comparison `< <= > >= == !=`, logic `&& ||`, unary `!`, function `if(cond, a, b)` (eager:
  evaluation has no side effects). True is 1.0, false 0.0.
- **NaN rules:** a value is true when it is non-zero and not NaN. `!NaN` is 0. Every comparison
  with NaN is false, and `!=` is defined as `!(a == b)` (so `NaN != x` is true; documented).
  `evaluate_all_records` already turns a non-finite result into 0.0, so a filter whose result is
  NaN drops the record; documented.
- Precedence (all values renumbered), lowest first: `||`, `&&`, comparisons, `+ -`, `* / %`,
  unary (`-`, `+`, `!`), `^`. `-2^2` stays −4. Comparisons are non-associative: `a < b < c` is a
  parse error, checked explicitly in the shunting-yard step.
- Tokenising: `!=` against `!` and `<=` against `<` need lookahead. Tests for `!!a`, `a!=-1`,
  `a<=-1`, `a<-1`, `a+1 > b*2`, `if(RPM > 3000 && TPS > 80, AFR, 0)`, `abs(TPS - TPS[-4]) < 2`.
- `if` goes into `RESERVED_NAMES` (`src/expression/mod.rs`), or the channel regex takes it as a
  channel. Test pins it. The `<`/`>` regex safety is confirmed; tests pin `RPM[-1] > RPM` and
  `"Target Lambda"@-0.1s < 1`.
- Existing formulas are unchanged (none of the new tokens parse today). `formula_syntax.rs`
  colours the operators; help text and locale files list them.

## 6. PR D — expression filter

> **AS-BUILT (PR D):** one `ExpressionFilter` per tool (not a list), `src/expression/filter.rs`
> with the shared editor in `src/ui/expression_filter.rs`. The closed-loop presets need no bit
> decode: Haltech `O2 Control State` is 0 exactly when closed loop runs (the STFT is 0 at every
> non-zero state on the multi-log), so the presets are `== 0` and `!= 0`. The cache key holds
> the formula string, not a hash. The coordination note below is moot: the column store landed
> first (#141-#144) and evaluation reads `&ColumnStore`.

`ExpressionFilter { formula, enabled }` beside the range `SampleFilter`, ANDed with it. A record
is kept when the formula is true. Presets offered when their channels resolve: steady
throttle, not in fuel cut, engine warm, closed loop off (decoding the Haltech state bit).

- Histogram: an invalid formula filters nothing and shows its error in red. The export applies
  the same filters; `HistogramCacheKey` gains a hash of the enabled formulas.
- Fuel Correction: an invalid formula **blocks the run** with the error.
- `get_shifted_value` clamps at the log edges, so `TPS@-0.2s` reads the first sample for the
  first 0.2 s. Harmless for a filter; documented.
- **Coordination:** `evaluate_all_records` reads `log_data: &[Vec<Value>]`, the row store that
  `columnar-logs` is replacing. PR D starts after that lands, or I agree the evaluation
  accessor with that session first. PR D is why it is last.

## 7. Tests and checks

- Paste parser round trips (PR A), including decimal comma, descending Y, transpose, refusal of
  ragged and non-numeric input.
- Synthetic ground truth (`synthetic.rs`): a +8 % lean region with wideband noise at 20 Hz in
  a 50 Hz log, tip-ins, a gear shift, overrun fuel cut, a limiter hit, a cold start. Expected:
  those cells read +8.0 ± 0.5 %; thin cells blank; each transient rejected under its reason; a
  +5 % trim folds to +13.4 %; a wrong-sign trim is detected; one long visit cannot reach High
  alone.
- Multi-log: add a log, visits rise; remove it, the grid equals the single-log grid.
- Haltech wideband dropouts produce no visits. Export parity across CSV, clipboard, PNG, PDF.
- Lean-out protection: a −20 % cell at 0.80 λ target is shown but copied as the original.
- **Real logs** (results in the PR body): `exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv`
  (224k rows, every gate channel), `2025-07-18_0221pm_Log1120.csv`, `speeduino/speeduino.mlg`,
  `rusefi/*.mlg`. Record the mapping found, the trim scale and sign detected, the rejection
  breakdown (boost cells separately), and corrections in well-visited cells against the logged
  STFT.

## 8. Documentation

`CLAUDE.md` gets a "Fuel Correction contract": the formula, trim scale and sign detection, the
visit rule, the confidence rule, the never-interpolate / never-clamp / never-copy-flagged
rules, the paste parser's refusal rules, Haltech gauge MAP. README feature list. Wiki page
`Fuel-Correction.md` with steps for NSP, PCLink and TunerStudio.

## 9. Decisions (Cole, 2026-12-12)

- **Q1 cell rule:** nearest breakpoint, edges at midpoints, open outer edges. Interpolation
  weighting is out of 3.6.0.
- **Q2 trim:** fold STFT and LTFT in, scale and sign detected from the data, user override.
- **Q3 apply fraction:** default 100 %, with the lean-out protections of 4.8.
- **Q4 NSP MAP axis:** not known. The pasted Y-axis unit is detected from the data (breakpoints
  all ≥ 0 while the load channel's median is < 0 → kPa absolute), the mismatch is shown, and the
  user can change it. Confirm against NSP before 3.6.0 ships.
- **Q5 gates:** the defaults in 4.5, tuned on the 224k-row Haltech log in PR B.
- **Q6 PR order:** A axes + parser → B fuel tool → C formulas → D expression filter.

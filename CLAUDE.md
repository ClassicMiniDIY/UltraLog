# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Repository Structure

This project uses two repositories:

1. **UltraLog** (main repo) - Contains all source code, build configuration, and tests
2. **UltraLog.wiki** (separate repo) - Contains GitHub wiki documentation

The wiki is managed as a separate Git repository (standard GitHub wiki setup). When updating documentation:

- Code documentation (README.md, CLAUDE.md) stays in the main repo
- User-facing wiki pages (User-Guide.md, Supported-ECU-Formats.md, etc.) go in the wiki repo
- The wiki repo is typically located adjacent to the main repo (e.g., `../UltraLog.wiki/`)

**Website (ultralog.co):** a separate repo, `ClassicMiniDIY/ultralog-site` (Nuxt 4, a static
Cloudflare Worker), usually at `../ultralog-site/`. GitHub Pages and `docs/index.html` are retired.
The site builds from this repo's GitHub releases and from the wiki, so a release needs no site
edit: the last step of `release.yml` sends a `repository_dispatch` (`app-release`) to the site
repo, and `.github/workflows/site-dispatch.yml` does the same when a release is edited, published
or deleted by hand. Both use the `SITE_DISPATCH_TOKEN` secret (a fine-grained PAT with Contents
write on `ultralog-site` only). That is needed because a release created with `GITHUB_TOKEN`
starts no other workflow, so `release: published` never fires for releases from `release.yml`.
Wiki edits go live with the site's next build (daily, or on any dispatch).

**Release notes:** write a release's own notes in `.github/release-notes/<tag>.md` (e.g.
`v3.2.0.md`) before pushing the tag. The *Assemble release notes* step in `release.yml` puts that
file above the install steps of `.github/RELEASE_TEMPLATE.md`, and GitHub appends the generated
PR list. Without the file the release body is the install template only (prereleases use the
inline beta body).

## Project Overview

UltraLog is a high-performance ECU (Engine Control Unit) log viewer written in pure Rust. It parses log files from automotive ECUs (Haltech, ECUMaster, RomRaider, Speeduino, rusEFI, AiM, Link, etc.) and displays channel data as interactive time-series graphs with support for computed/virtual channels derived from mathematical formulas.

## Build Commands

The crate is on **edition 2024** with `rust-version = "1.95"`. The MSRV is set by
egui/eframe 0.37, not by the edition (2024 itself only needs 1.85) — so bumping
egui is what moves it. Edition 2024 means let-chains (`if a && let Some(b) = ..`)
are available and clippy's `collapsible_if` will ask for them, and that rustfmt
sorts imports with the 2024 style ordering. CI installs the latest stable toolchain
(`dtolnay/rust-toolchain@stable`), so a new Rust release can add lints that fail
`clippy -D warnings` with no code change here.

**egui 0.37 renames:** `Id::new` is deprecated; use `Id::unique` (same hash as the old
`Id::new`) for a root id such as a `Window::id`, `Area::new` or temp-data key, and
`IdSalt::new` for a local salt. `Panel::left/right/..` and egui_plot's `Plot::new` now take a
*salt* that is combined with the parent `Ui::scope_id`, so pass the salt itself
(`Panel::right(("ultralog_data_panel", tab_id))`), never an `Id`. That change moved the
persisted panel keys once, in 3.1.1: a dragged side-panel width reset to the default on the
first launch. `Ui::id` is `Ui::scope_id`, and `WidgetType` is `egui::Role` (accesskit).

```bash
# Development build
cargo build

# Release build (optimized)
cargo build --release

# Run the application
cargo run --release

# Run the test parser CLI utility
cargo run --bin test_parser

# Run tests
cargo test

# Check formatting
cargo fmt --all -- --check

# Run clippy lints
cargo clippy -- -D warnings

# Frame-time and memory harness on a generated ~500 MB CSV (temp dir, never committed).
# Prints load time, per-view frame times and heap live/peak from a counting allocator
# (judge memory on heap: macOS compresses idle pages, so RSS reads low; RSS max counts the mmap).
# ULTRALOG_BENCH_FORMAT=haltech writes a Haltech NSP export of the same size instead
cargo test --release --lib large_log_bench -- --ignored --nocapture
```

## Architecture

### Source Structure

```text
src/
├── main.rs           # Application entry point
├── lib.rs             # Library exports and module declarations
├── app.rs             # Main application state and eframe::App impl
├── state.rs           # Core data types and constants
├── settings.rs        # UserSettings — persisted user preferences (see Settings Persistence below)
├── units.rs           # Unit preference types and conversions
├── normalize.rs       # Field name normalization system
├── computed.rs        # Computed channels data types and library
├── find.rs            # Find by condition: runs of records where a formula is true, stepping, spans
├── vehicles.rs        # Pulls tool: saved cars (vehicles.json) and the choices per log
├── markers.rs         # Markers: data, content id of a log, placing saved markers on records
├── range_stats.rs     # Statistics of one channel over a time range (Shift+drag in the Log Viewer)
├── same_scale.rs      # Same scale: one range per display unit within a plot (chart and export)
├── starter_views.rs   # Starter views: ready-made stacked plots found from a log's channel roles
├── csv_export.rs      # CSV writer for the Log Viewer's channel export (CsvRange, quoting, formula guard)
├── colormap.rs        # Colour-map entry point: theme Sequential / Diverging maps (no rainbow LUTs)
├── laps.rs            # GPS coordinate-format normalization, track sanitization, circle-gate lap fallback
├── lap_timing.rs      # Laps on a start/finish line: fixes, crossings, sectors, auto line, delta, path match
├── layouts.rs         # Saved plot layouts (issue #124): PlotLayoutLibrary in plot_layouts.json
├── histogram_templates.rs # Saved histogram templates (issue #154): capture/apply, histogram_templates.json
├── json_library.rs    # JsonLibrary<T>: the safe JSON file behind plot layouts and histogram templates
├── tiles.rs           # Map tile providers, bounded worker pool, disk/texture caches
├── tune.rs            # TunerStudio tunes (.msq, or the tune in an MLG): tables by name per firmware
├── expression/
│   ├── mod.rs         # Formula parsing, channel refs, time shifts, evaluation
│   ├── engine.rs      # Built-in expression compiler/evaluator (replaced meval)
│   ├── window.rs      # smooth / rate: sliding windows in seconds over a whole column
│   └── filter.rs      # Expression filters: evaluate_filter, presets (see Expression Filter Contract)
├── updater.rs          # Auto-update functionality
├── analytics.rs        # Privacy-respecting analytics (PostHog; see Failed-Load Analytics Contract)
├── i18n.rs             # rust-i18n language/locale selection
├── adapters/
│   ├── mod.rs        # Adapter module exports
│   ├── types.rs      # OpenECU Alliance spec types (AdapterSpec, ProtocolSpec, etc.)
│   └── registry.rs   # Spec registry over the embedded corpus (no network, no cache)
├── analysis/
│   ├── mod.rs         # Analyzer trait + shared analysis framework
│   ├── afr.rs         # AFR/Lambda analysis (fuel trim drift CUSUM, rich/lean zones)
│   ├── derived.rs      # Derived metrics (Volumetric Efficiency, injector duty cycle, ...)
│   ├── health.rs       # Log health report: the checks, findings and why a check did not run (see Health Report Contract)
│   ├── pulls.rs        # Pull finder and virtual dyno: detection, gears, power curve (see Pulls Contract)
│   ├── filters.rs      # Signal-processing filters (moving average, etc.)
│   ├── spectrum.rs     # Frequency view: resample, detrend, Hann, radix-2 FFT, peaks, range refusals
│   ├── scatter.rs      # Scatter Plot binning (bin_scatter): hits + per-cell Z mean/min/max, shared by screen and export
│   ├── statistics.rs   # Descriptive statistics and correlation analysis
│   └── tables/         # Table generators (issues #3, #4) — see Table Generators below
│       ├── mod.rs          # TableAnalyzer trait, TableEvent/RejectReason/RunReport, TableAccumulator
│       ├── stats.rs        # median/MAD/percentile, update instants, effective update interval, robust sigma
│       ├── binning.rs      # AxisSpec (edge lists), CellStats, Confidence, TableGrid, uniform_bin
│       ├── channel_map.rs  # ChannelRole, ChannelMapping, three-tier auto-suggestion
│       ├── events.rs       # invalid-sample masking, steadiness, interpolated crossings, rate runs
│       ├── lambda_delay.rs # Lambda delay table generator (#4)
│       ├── accel_enrich.rs # Acceleration enrichment table generator (#3)
│       ├── fuel_correction.rs # Fuel Correction table (3.6.0): steady-state gates, visits, trim folding, lean-out flags
│       ├── knock_map.rs    # Knock Map (4.0.0): knock events over RPM × load, knocks summed, worst retard
│       ├── export.rs       # CSV / clipboard TSV rendering, delay unit conversion
│       ├── paste.rs        # Strict parser/writer for tables pasted from ECU software (keeps the pasted layout)
│       └── synthetic.rs    # Synthetic-log builder + xorshift RNG for ground-truth tests
├── ipc/
│   ├── mod.rs          # IPC module exports, DEFAULT_IPC_PORT
│   ├── commands.rs     # IpcCommand/IpcResponse wire types shared with mcp/client.rs
│   ├── handler.rs      # UltraLogApp command handlers (executes commands from the MCP server)
│   ├── tables.rs       # MCP run_table_generator and get_histogram (on the GUI's own paths)
│   ├── views.rs        # MCP view tools: starter views, Same scale, compare_logs, tool, spectrum
│   ├── setup.rs        # MCP setup glue: markers, health picks (cars, pulls, laps live in ui/)
│   └── server.rs       # TCP IPC server — background thread, wakes the GUI via a repaint callback
├── mcp/
│   ├── mod.rs          # MCP module exports, DEFAULT_MCP_PORT
│   ├── client.rs       # TCP client the MCP server uses to talk to the running GUI's IPC server
│   └── server.rs       # Embedded MCP HTTP server (rmcp + axum) for Claude Desktop integration
├── parsers/
│   ├── mod.rs                     # Parser module exports
│   ├── types.rs                   # Core parser types (Log, ColumnStore, Channel, Value, EcuType, etc.)
│   ├── par_lines.rs               # Chunked parallel line parse into a sequential sink (Haltech, Locomotive)
│   ├── haltech.rs                 # Haltech ECU log parser
│   ├── ecumaster.rs               # ECUMaster EMU Pro CSV parser
│   ├── romraider.rs               # RomRaider CSV parser
│   ├── speeduino.rs               # Speeduino/rusEFI MLG binary parser
│   ├── aim.rs                     # AiM XRK/DRK binary parser
│   ├── link.rs                    # Link ECU LLG binary parser
│   ├── woolich.rs                 # Woolich Racing Tuned CSV parser (motorcycle ECUs)
│   ├── emerald.rs                 # Emerald K6/M3D ECU (.lg1/.lg2) binary parser
│   ├── locomotive.rs               # Locomotive datalogger CSV parser (TimeStamp/Customer/UnitNumber header)
│   ├── megasquirt.rs               # MegaSquirt (MS1/MS2/MS3) TunerStudio CSV parser
│   ├── mhd.rs                      # MHD Tuning CSV parser (BMW N54/N55/S55/B58)
│   ├── msl.rs                      # TunerStudio MSL (legacy ASCII, tab-delimited) parser
│   ├── motorsport_electronics.rs   # Motorsport Electronics ME221/ME442 (ME Tuner) CSV parser
│   ├── racechrono.rs               # RaceChrono CSV v3 session export parser (GPS + sensors + OBD/CAN)
│   ├── tactrix.rs                  # Tactrix OpenPort 2.0 standalone (SD card) CSV parser
│   ├── torque.rs                   # Torque Pro (Android OBD-II app) trackLog CSV parser
│   ├── bluedriver.rs               # BlueDriver OBD-II scan tool CSV parser
│   ├── dynamicefi.rs               # DynamicEFI EBL WhatsUp (GM TBI) CSV parser
│   └── generic.rs                  # Generic delimited-text fallback (last step of text detection)
└── ui/
    ├── mod.rs                        # UI module exports
    ├── activity_bar.rs               # Rail: Files, Channels / Setup, Analyze, Settings (tooltips with shortcuts)
    ├── side_panel.rs                 # Container that routes to the active panel by activity-bar selection
    ├── files_panel.rs                # File management, loading, and file list (current files panel)
    ├── tools_panel.rs                # The Analyze panel: analysis, table tools, computed channels, Laps, export
    ├── settings_panel.rs             # Settings in eight sections (SettingsSection) with a filter box
    ├── shortcuts.rs                  # Shortcut: the one table of keys; menu items, tooltips, Help > Keyboard shortcuts
    ├── tool_properties_panel.rs      # The second panel ("Channels" in the Log Viewer, "Setup" elsewhere): the active tool's controls
    ├── analysis_panel.rs             # Analysis window: one open card at a time, channels, Advanced numbers with units
    ├── table_generator.rs            # Table tools: Setup panel + central heatmap / inspector view
    ├── table_export.rs               # ExportSheet model for generated tables (`table_sheet`)
    ├── data_panel.rs                 # Right-side data panel hosting DataWidget panes (rail, header, hide/restore)
    ├── widgets/
    │   ├── mod.rs                    # DataWidget trait + static widget registry
    │   └── track_map.rs              # GPS Track Map widget (polyline, laps, tile backgrounds)
    ├── channels.rs                   # Selected-channel cards
    ├── chart.rs                      # Chart rendering, legends, LTTB algorithm
    ├── find.rs                       # Find box in the Channels panel, marks on the plots, Cmd+F/G
    ├── health.rs                     # Health tool: report, limits, channel picks, file-card line, MCP data
    ├── pulls.rs                      # Pulls tool: list, plots over RPM, cars, exports, MCP data
    ├── markers.rs                    # Markers list, flags on the plots, save / import / export
    ├── starter_views.rs              # Starter view buttons (empty chart, Channels panel), apply
    ├── range_stats.rs                # Shift+drag range selection, its band, the bar above the cards
    ├── review.rs                     # Review bar above the chart: step through a finding's places, back to the tool
    ├── timeline.rs                   # Timeline scrubber and playback controls
    ├── menu.rs                       # Menu bar (File, Edit, View, Help)
    ├── toast.rs                      # Toast notification system
    ├── tab_bar.rs                    # Multi-file tab interface, with the loading tab
    ├── channel_list.rs               # ChannelList / pick_name: a file's channels as picker options
    ├── table_block.rs                # ECU table block: Paste, From tune, source line, Clear, layout
    ├── empty_state.rs                # No-file empty state, needs_setup, recent files, drop overlay
    ├── fonts.rs                      # Font families (per weight), script/CJK fallbacks, the type scale as TextStyles
    ├── formula_syntax.rs             # Formula tokenizer + LayoutJob colouring (editor, help window)
    ├── plot_style.rs                 # Chart chrome: series strokes, bloom, Ultra floor, cursor, custom legend, direct labels
    ├── heatmap.rs                    # Heatmap/table cells: seq/div fill, value plate, hatch, count badges, ring, ColorScale
    ├── components/
    │   ├── mod.rs                    # Night Drive components; re-exports Phosphor as `icon`
    │   ├── button.rs                 # primary / secondary / ghost / danger / sm / icon buttons
    │   ├── controls.rs               # segmented, checkbox, Ultra intensity slider
    │   ├── notice.rs                 # Status (icon + word), notice, status and ECU badges
    │   ├── picker.rs                 # ChannelPicker: the one searchable channel list
    │   ├── copy_menu.rs              # copy_menu: one Copy button with a menu of rows
    │   └── window.rs                 # window(): Saira title; finish_window(): redline + Esc
    ├── theme/
    │   ├── mod.rs                    # Night Drive runtime: tokens_at, series/seq/div, egui Visuals, install/current
    │   ├── tokens.rs                 # GENERATED from design/tokens/tokens.json — never edit by hand
    │   └── codegen.rs                # tokens.json -> tokens.rs generator (cargo run --example gen_theme)
    ├── tool_switcher.rs              # Tool row: the nine tools in three groups (ActiveTool::GROUPED), a menu per group when narrow
    ├── tune.rs                       # From tune menu, Open tune / drop / attach, file card line
    ├── laps.rs                       # Lap state per log, lap channels, saved tracks, Laps window, MCP laps
    ├── lap_overlay.rs                # Lap overlay window: a channel of two laps over distance, and the delta
    ├── spectrum.rs                   # Frequency window: spectrum of one channel over the selected range
    ├── scatter_plot.rs               # XY scatter plot: hits or a Z channel (mean/min/max) per cell, ZScale
    ├── histogram.rs                  # 2D histogram/heatmap view for channel distributions
    ├── export.rs                     # Builds the ExportSheet per tool; file export and Copy image
    ├── expression_filter.rs          # Formula-filter editor shared by Histogram and Fuel Correction
    ├── export_dialog.rs              # ExportDialog: format (PDF/PNG, + CSV in Log Viewer), Paper/Graphite or CSV range, Copy image / Export
    ├── about_window.rs               # About window (Help menu): lockup on bg_void, version, links
    ├── export_sheet/                 # ExportSheet layout + Canvas back ends (see Export Contract)
    │   ├── mod.rs                    # Sheet / ChartModel / GridModel, draw_sheet, render_png/pdf
    │   ├── canvas.rs                 # Canvas trait (points, top-left origin, baseline text)
    │   ├── text.rs                   # skrifa layout, font fallback, glyph outlines
    │   ├── png.rs                    # vello_cpu back end (2×), lockup composited after render
    │   └── pdf.rs                    # printpdf back end, bundled TTFs embedded
    ├── normalization_editor.rs       # Channel names window: one form (log name, name to show), Rename channel…
    ├── computed_channels_manager.rs  # Computed channels library UI, put_template_on_chart
    ├── formula_editor.rs             # Formula editor: insert at the caret, full-log preview, Save and add to chart
    ├── update_dialog.rs              # Auto-update notification dialog
    ├── what_moved.rs                 # Help → What moved: once for an install from before 4.2.0
    └── i18n_gate.rs                  # Tests: no hard-coded UI text, no emoji (see the Language Contract)
```

### Core Modules

- **`app.rs`** - Main `UltraLogApp` struct with application state. Contains:
  - File loading (background threads via `std::sync::mpsc`)
  - Channel management (add/remove/color assignment)
  - Cursor and time range tracking
  - eframe::App implementation

- **`state.rs`** - Core data types:
  - `LoadedFile` - Represents a parsed log file
  - `SelectedChannel` - A channel selected for visualization
  - `CacheKey`, `LoadResult`, `LoadingState`, `DownsampleViewKey` - Internal state types
  - No colour constants: series colours come from `theme::series` (see the Theme Contract)

- **`settings.rs`** - `UserSettings` persistence (see [Settings Persistence Contract](#settings-persistence-contract) below)

- **`i18n.rs`** - Internationalization: the `Language` enum and locale selection for `rust-i18n`

- **`units.rs`** - Unit preference system:
  - Enums for each unit type (Temperature, Pressure, Speed, etc.)
  - `UnitPreferences` struct for storing user selections
  - Conversion methods between metric/imperial units

- **`normalize.rs`** - Field name normalization:
  - Maps ECU-specific channel names to standardized names
  - Built-in mappings for common channels across ECU systems
  - Custom mapping support via UI editor

- **`computed.rs`** - Computed/virtual channels:
  - `ComputedChannelTemplate` - Reusable formula templates with metadata
  - `ComputedChannel` - Instantiated channel with bindings and cached data
  - `ComputedChannelLibrary` - Global persistent library stored as JSON
  - Support for time-shifting: index offsets (e.g., `RPM[-1]`) and time offsets (e.g., `RPM@-0.1s`)

- **`expression/`** - Formula evaluation engine:
  - `engine.rs` - Self-contained expression compiler/evaluator (zero deps; replaced the unmaintained meval crate while preserving its exact grammar: `+ - * / % ^` with standard precedence, right-assoc `^`, `-2^2 == -4`, variadic `min`/`max`, `pi`/`e`/`tau`/`phi` constants). Since 3.6.0 it also has conditionals: `< <= > >= == !=`, `&& ||`, unary `!` and eager `if(c, a, b)`; precedence lowest first `||`, `&&`, comparisons, `+ -`, `* / %`, unary, `^`. **NaN rules (a filter relies on them):** true is non-zero and not NaN; `!NaN` is 0 as well, so a missing reading passes neither `x` nor `!x`; every comparison with NaN is false and `!=` is `!(a == b)`, so `NaN != x` is true. Comparisons do not chain (`a < b < c` is a parse error, checked in the shunting-yard step). `if` is in `RESERVED_NAMES` (matched case-insensitively, so an unquoted channel named `If` must now be quoted), or the channel regex would take it as a channel
  - Formulas compile once to an RPN instruction list; per-record evaluation fills variable slots from log data with no parsing, hashing, or allocation in the loop
  - Extracts channel references with time-shift syntax (regex preprocessing). Words inside a quoted reference are skipped by the regex match's own span; until 3.6.0 it used `formula.find`, which saw only the first copy, so a quoted name used twice was split into channel words
  - **A NaN or infinite result is written as 0.0** by `evaluate_all_records*`; a filter built on a formula relies on that to drop records whose condition is NaN
  - Validates formulas against available channels
  - **Window and power functions (4.0.0):** `smooth(x, s)`, `rate(x, s)`, `accel_hp`, `aero_hp`,
    `roll_hp`, `lb`. `smooth`/`rate` need neighbouring records, so the compiler lifts each call out
    (`SeriesCall`): its argument is evaluated over the whole log into a column, the window runs over
    it, and the call becomes a slot. Inside a window NaN and infinity are left out, never turned
    into 0. These names are **not** in `RESERVED_NAMES`: they are functions only where a `(`
    follows, so an unquoted channel called `rate` keeps working
  - **Speed units** (`engine::speed_to_mps`): math that keeps the unit (a plain channel, `smooth`,
    `abs`, `max(Speed, 0)`, `A + B`, `_mean_Speed`) is read in the log's own unit. Math with `*`,
    `/`, `^` or `rate` is km/h, and on a channel in another unit it needs the conversion factor in
    it (`Speed * 1.609344`) or it is an error. No speed unit is an error too, never a guess. Only `validate_for_log` / `evaluate_for_log` know the
    units, so **app code must use those**, not `validate_formula` / `evaluate_all_records*`
  - A formula with a window function depends on the time axis like an `@` shift does:
    `formula_depends_on_time` decides what the assumed-time-unit switch re-evaluates
  - Statistical variables (`_mean_X`, `_stdev_X`, ...) resolve to constants at compile time — callers must pass statistics via `evaluate_all_records_with_stats` when `formula_uses_statistics()` is true (a formula using them without statistics is now an error instead of silent zeros)

- **`updater.rs`** - Auto-update system:
  - Checks GitHub releases for new versions
  - Downloads platform-specific binaries
  - Handles installation on Windows, macOS, and Linux
  - Supports seamless background updates

### Adapter System (src/adapters/)

The adapter system reads the **OpenECU spec corpus** that this repository owns (see "OpenECU spec corpus"). The specs are compiled in and immutable for the life of the process: there is no network call, no disk cache and no refresh. Until 2026-11-23 there were three tiers — a background fetch from `openecualliance.org`, a 24-hour disk cache, then the embedded corpus — and `api.rs`, `cache.rs`, `RefreshResult`, `refresh_specs_from_api`, `specs_refreshed`, `spec_generation` and `get_spec_source` are all gone with them.

**Why they went, beyond tidiness.** The Alliance was retired and its domain will lapse. Any response that deserialized into `Vec<AdapterSpec>` was written to the disk cache and then shadowed the embedded corpus for 24 hours on every start — so once the name was free, whoever registered it could have overridden the specs on users' machines. The fetch was also unconditional at startup, against a host that no longer answers.

**A leftover on disk.** Installs that ran an older build may still have `{app_data_dir}/UltraLog/oecua_specs/`. Nothing reads or writes it now; it is a few hundred KB of orphaned JSON and no code removes it.

- **`types.rs`** - OpenECU Alliance spec types:
  - `AdapterSpec` - Log file format adapter definitions with channel specifications
  - `ProtocolSpec` - CAN/network protocol definitions for real-time streaming
  - `ChannelSpec` - Channel metadata (name, category, unit, min/max, precision)
  - `MessageSpec`, `SignalSpec` - CAN message and signal definitions
  - `ChannelCategory` - Categorization enum (Engine, Fuel, Ignition, etc.)

- **`registry.rs`** - Spec registry over the embedded corpus:
  - **Embedded specs** - Compile-time YAML from `spec/openecu/` via `include_str!`, parsed once into `LazyLock<Vec<_>>`
  - **Normalization maps** - Builds source_name → display_name mappings for field normalization
  - **Metadata lookup** - Provides channel metadata (category, unit, min/max, precision)
  - No locks and no generation counter: nothing can replace the specs at runtime, so `EMBEDDED_ADAPTERS` order is the only order and `test_normalize_rpm` asserts what actually ships

## OpenECU spec corpus (`spec/openecu/`) — load-bearing

UltraLog owns this corpus. It moved here when the OpenECU Alliance site was retired
(2026-11-22); `oecua.org`, its REST API and the `ClassicMiniDIY/OpenECUAlliance` and
`ClassicMiniDIY/OECUASpecs` repositories are gone or archived. **There is no upstream.**
Nothing validates these files but this repo.

**Nothing fetches it any more either.** The API client and the disk cache were removed on
2026-11-23; see "Adapter System" for what went and why. The app makes no network call for
spec data.

It was previously downloaded by `build.rs` into a gitignored `spec/OECUASpecs/`, so a
clean clone could not build without network access to an archived repository. That is
why it is vendored and tracked now. `build.rs` downloads nothing.

10 log adapters, 12 CAN broadcast protocols, 466 canonical channels. `registry.rs`
embeds every adapter and protocol with `include_str!`; `tests/spec_corpus.rs` fails if one
of those is not embedded. `channels.yaml` is not embedded — see "Known gaps" below.

**`branding.banner` was dropped from all 8 specs that had it (2026-11-23), and must not come
back without the files.** The eight `<vendor>-banner.png` images it named never existed: not
in any commit on any ref of the retired repository, not on disk in any of its checkouts, and
not in any of the 8 S3 buckets (both large ones enumerated in full). The retired site served
them from an empty directory, so `/api/assets/banners/*` was already dangling in production.
`branding.logo` and `branding.icon` are real and stay — those files are in
`spec/openecu/assets/`. Nothing in `src/` ever read `banner`, and two adapters (BMW,
MegaSquirt) never declared one, so the key was always optional.

### Channel Registry Contract

`spec/openecu/channels.yaml` is the canonical channel vocabulary and the **source of
truth**. `spec/openecu/SPECIFICATION.md` is generated from it — never hand-edit the
Markdown. The generator (`generate-spec-doc.ts`) did not come across; regenerating the
document means porting it or editing both in step.

- **An adapter channel's `unit` describes the log file, not the ideal.** If the vendor
  writes psi, the adapter says `psi`. Rewriting it to look canonical makes the spec lie
  about the file it is describing.
- **The conversion mandate lives in the registry.** When a log unit differs from the
  canonical one, the declaring entry carries `to_canonical: {scale, offset}` and a
  consumer computes `canonical = raw * scale + offset`. Adapter **channels** carry it (30
  of them) and so do CAN **protocol signals** (5, all BMW) — do not assume channels only.
- **Two ID pairs were split, not converted**: `fuel_flow` (l/h) vs `fuel_flow_mass`
  (g/s), and `knock_level` (volts) vs `knock_level_db` (decibels). Mass and volume flow
  are not inter-convertible without fuel density, and a dB scale is not linear in volts.
  Do not "unify" these.
- **31 aliases across 23 channels resolve but are deprecated** (`baro` →
  `barometric_pressure`, `dbw_position` → `etb_position`, ...). New adapter channels use
  the canonical ID.
- **A signal may carry `disputed: '<reason>'`** when the vendor's own documentation is
  self-contradictory. The validator downgrades that signal's overlap error to a warning.
  Use it to record a conflict, never to silence one you could resolve. Currently used
  **19 signals carry one**: 13 in `bmw-ms42-dme-broadcast`, 5 in `bmw-e8x-e9x-powertrain`
  and 1 in `haltech-elite-broadcast`. Only the Haltech one currently suppresses anything
  (an overlap), but a bit-layout edit inside any of the other 18 would be downgraded to a
  warning without comment — the newest and least verified part of the corpus is also the
  part most able to fail quietly.
- **BMW is the only OEM vendor in the corpus** (MS42, MS43, MS4x, E8x/E9x). Its specs
  come from community reverse engineering — the MS4X wiki and the E8x/E9x DBC merge
  project — not from a manufacturer document. Several signals carry `disputed` notes
  recording what the source itself flags as unverified. **Do not quietly resolve those.**

### Validation

`cargo test --test spec_corpus` checks every adapter and protocol against the registry
and against the serde types that consume it. It is a port of the OpenECU Alliance's
`validate-specs.ts`, which gated that repo's deploy. It catches unknown channel IDs,
category mismatches, missing conversions, unit misspellings, implausible CAN baud rates,
duplicate or out-of-range CAN IDs, overlapping signals, and signals that overflow their
frame.

Upstream ran two layers: zod schemas plus hand-written registry checks. Deserializing
into `AdapterSpec` / `ProtocolSpec` stands in for most of the schema layer, but the serde
types are deliberately permissive — `#[serde(other)]`, `#[serde(default)]`, plain `Vec`
and `String` where zod had bounds — so `tests/spec_corpus.rs` re-states those bounds
explicitly. Read its module comment for what is enforced and the two things that are not.

It is not decoration — on its first run upstream it found two real bugs nothing else
had: a signal overflowing the rusEFI status frame and an overlap in Haltech `0x477`.
Current state: **0 errors, 27 warnings** (deprecated aliases, two redundant
`to_canonical` declarations, and the one disputed Haltech overlap).

The upstream version also required a version bump plus a matching changelog entry for
any spec changed against `origin/main`, because external consumers pinned versions over
the API. That check was not ported: there is no API and no external consumer, and the
corpus now changes in the same commit as the code that reads it.

### Known gaps, all pre-existing

**Nothing applies unit conversions.** 30 channels across nine of the ten adapters
(`link-llg` has none) and 5 BMW protocol signals declare `to_canonical`.
`ChannelSpec::to_canonical` and `SignalSpec::to_canonical` now deserialize it — but no
parser reads it, and `conversion` and `source_unit` have never been read either. UltraLog
displays raw log units throughout. `tests/spec_corpus.rs` guards the data against being
dropped again; wiring it into the parsers changes displayed values and needs its own
change, verified against real logs.

**Protocol signal metadata is still dropped.** `SignalSpec` models neither `id`,
`reserved` nor `vendor_specific`, so the signal-to-canonical-channel mapping for ~1100
signals is validated by the test and then discarded by serde — the same data-loss class
`to_canonical` was in, and the `to_canonical` fix did not close it.

**`channels.yaml` is not embedded.** `registry.rs` embeds the adapters and protocols;
the canonical registry itself is read only by the test, so the shipped binary has no
access to it. That matters as soon as `to_canonical` is wired in, since the target unit
lives there. `tests/spec_corpus.rs` checks that every file under `adapters/` and
`protocols/` is embedded — not `channels.yaml`.

**Source-name collisions resolve by array order.** `build_normalization_map` and
`build_metadata_map` key one flat map on the lowercased `source_names` entry, so a name
two adapters both claim resolves to whichever appears LAST in `EMBEDDED_ADAPTERS`. In
this corpus **54 source names get conflicting display names and 43 resolve to different
canonical ids**: `"boost"` is `boost` or `mgp`; `"knock"` is `knock_level`,
`knock_level_db` or `knock_retard`; `"fuel flow"` is `fuel_flow` or `fuel_flow_mass` —
the two pairs the registry contract says must never be unified. The same column name
genuinely means different things in different vendors' logs, so the flat namespace is
wrong: normalization needs a per-adapter namespace keyed on the adapter actually matched
to the file. Until then `EMBEDDED_ADAPTERS` order is load-bearing and documented at its
definition; BMW sits first so that adding it changed no existing mapping. Only one of
the 54 collisions had a test (`test_normalize_rpm`), which is how this surfaced.

### Analysis System (src/analysis/)

Trait-based framework (`Analyzer`) for algorithms that process log data and can feed results back into the computed-channels system:

- **`afr.rs`** - AFR/Lambda analysis: fuel trim drift detection (CUSUM), rich/lean zone detection, AFR deviation. Supports both AFR and Lambda units with automatic detection.
- **`derived.rs`** - Derived engine metrics: Volumetric Efficiency (from MAF or MAP/IAT speed-density), injector duty cycle, and similar calculated values.
- **`filters.rs`** - Signal-processing filters for smoothing and noise reduction (e.g., moving average).
- **`statistics.rs`** - Descriptive statistics and correlation analysis.

The `analysis_panel.rs` UI module (see below) hosts these analyzers, with category tabs and configurable parameters per algorithm.

### Table Generators (src/analysis/tables/)

Three generators mine events out of loaded logs into 2-D tuning tables, and a fourth (Knock Map,
see its contract) maps knock events the same way (design doc:
`docs/plans/2026-07-16-tuning-table-generators.md`, revised per the 2026-09-17 review on issues #3/#4):

- **`lambda_delay.rs`** (issue #4) - injector pulse-width steps → first wideband crossing of
  `max(k·σ, min_delta)`, binned RPM × load (MAP or TPS). Primary value is dead time (ms); t63,
  response magnitude and step size are alternate measures. Strict/relaxed gating profiles.
- **`accel_enrich.rs`** (issue #3) - tip-ins from a native throttle-rate channel (scale detected;
  Haltech's parser already divides ×10) or a computed TPS/MAP derivative → delay-compensated
  signed excursion vs target/baseline, binned RPM × peak rate. Measures: correction %, depth,
  duration, area-based %, area, delay used. When an `AeActive` role is mapped the table kind is
  *additional* (multiply the ECU's current value) and events without ECU activity are rejected
  (`AeKindMismatch`) so one cell never mixes kinds.

They implement the sibling `TableAnalyzer` trait (not `Analyzer`, whose result is one value per
timestamp). Every event, accepted or rejected with a `RejectReason`, stays in the list so the
inspector and the run report's rejection breakdown ("41 events found · 39 rejected: 30 unsteady,
9 no response") can tell the user what to log next. `TableAccumulator` keeps raw per-event values
(medians/MADs cannot be merged incrementally) so logs can be added and removed, and re-bins per
measure on demand. Cells are median + MAD + `Confidence` (Empty / Low / Medium / High); empty and
low cells are never interpolated and export blank.

**Load-bearing behaviors:**

- **Sample-and-hold interpolation** (`events::find_crossing`, `stats::update_instants`) - CAN
  widebands often update at 10-20 Hz inside a 50-500 Hz log. Noise (`robust_sigma_diff`) and
  crossings are computed over distinct-value *update instants*, never raw samples (most raw first
  differences are exactly zero). The previous reading for interpolation is the last update, but no
  earlier than `t - effective_update_interval`: a flat baseline is still being sampled every
  interval, so interpolating from its last value change would place every crossing far too early.
- **Invalid-sample masking** (`events::mask_invalid`) - ECUs write an i32 sentinel family
  (`-2147483617`, `…637`, …) for "no reading"; those and out-of-band samples become `NaN` before any
  math, and a window with >10 % masked lambda rejects as `InvalidSamples`. Haltech sentinels never
  get this far: the Haltech parser fills them (see its load-bearing behaviors), so a Haltech wideband
  dropout reaches the generators as a held value and is caught by steadiness / band gating instead.
- **Alignment** (`tables::mapped_column`) - in a ragged log a column can be shorter than `times`
  (see the Column Store Contract); the generators refuse with `ComputationError` rather than index
  misaligned pairs (same contract as `channel_series` in the IPC handler).
- **Log identity** - accumulated events key on `LoadedFile::load_id`, a per-load nonce, never the
  file index (shifts when a tab closes) or the bare file name (every rusEFI install has a
  `Log1.mlg`). The UI's mapping cache keys on the same nonce.
- **Lambda-delay → AE composition** - `GeneratorContext::delay_table` carries the session's
  lambda-delay grid; an AE event uses the matching cell's median when that cell is Medium/High,
  else `assumed_delay_ms`, and records which in `TableEvent::note` and the `delay_used_ms` measure.
- **Axis cap** - `binning::MAX_BINS_PER_AXIS` (64) keeps any future MCP payload well under the
  512 KiB response guard. `histogram.rs` now calls `binning::uniform_bin` for its cell math so both
  tools agree on boundaries.
- **Tools, not a window** - `ActiveTool::LambdaDelay` / `ActiveTool::AccelEnrich` render like
  Histogram: setup in the Setup panel (`render_table_tool_properties`), results in the
  central panel (`render_table_tool_view`). `ActiveTool::generator_kind()` is the one helper the
  match sites use. `ActiveTool::ALL` fixes the Cmd+1..9 order and `ActiveTool::GROUPED` the
  order on screen, so a new tool goes in both (Shell Contract). The digits are `DIGITS` in
  `src/ui/shortcuts.rs`: nine keys, so a tenth tool needs a key of its own there, or
  `no_two_shortcuts_share_their_keys` fails. Tool switches go through `UltraLogApp::set_active_tool`
  (analytics + table selection reset), not direct assignment.
- **State is app-level, not per-tab** - unlike `Tab::histogram_state`, `UltraLogApp::table_generator`
  holds the accumulators, mappings and export options for both generators. The tables are
  multi-log by design, so the active tab only decides which file *Run / Add current file* reads;
  switching tabs or tools does not lose a table.
- **The table's axes are kept while it holds a log (4.2.0, D1).** `ensure_table_mapping` sets a
  new active log up on the accumulator's axes when its `AxisBasis` (what the Y axis is, units of
  the RPM and load channels, gauge or absolute MAP by `fuel_correction::reads_gauge`) equals the one
  recorded in `TableGeneratorState::basis` when the table started. Until 4.2.0 every log got
  axes from its own data, which differ, so *Add current file* replaced the table.
  `UltraLogApp::table_run_plan` is the one decision: `First`, `Add`, `Rerun` or
  `StartNew { reason, drops }`. The Run button's label and the line under it come from it, and
  `run_table_generator` replaces the accumulator only on `First` / `StartNew`. In the GUI a log is
  never binned on axes in another unit, and a button that replaces a table says so and names the
  logs that leave it. MCP `run_table_generator` builds one table per call on the first file's
  axes: a later file whose basis differs is left out with `error` starting
  `axes_basis_differs` (`basis_refusal` in `src/ipc/tables.rs`, 4.2.0; until then it was binned
  into the wrong cells). `delay_table: "run"` leaves the same files out of its Lambda Delay
  table and names them in the `delay_run_skipped` warning. A file with no RPM or load
  channel mapped has no basis (`file_basis`), so the generator's own refusal answers. `show` puts that table in the GUI. The basis is the Y axis the
  generator gives the log (`default_axes`: Accel Enrichment's is `TPS rate` or `MAP rate`, not
  the load), so it is made per generator. It costs a column copy and a sort: it is kept in
  `MappingState::basis` with its inputs (`ensure_table_basis`) and never made per frame.
  Anything that inserts an accumulator must also set `basis` (`show_table_run` does); a table
  with no basis is treated as not matching. When a table holds no log any more, `table_emptied`
  drops its basis and gives a mapping set up on the table's axes its own log's axes again.
- **Setup in three steps (4.2.0).** `render_table_setup` draws `1 Channels` (the roles a run
  needs, the roles of a "one of" group, a role with two close candidates and Fuel
  Correction's target; the others are in the closed `table.optional` section), `2 Table and
  axes` and *Advanced* (`table.filter`, `table.params`; a dot when a parameter is not at its
  default, with *Reset to defaults*). `render_table_run` is step 3, pinned at the panel's
  bottom (the steps scroll in the height it leaves, which is last frame's).
- **Pre-run checks** (`table_run_block`, the one gate of every Run button): a required role,
  one role of each `role_groups` entry (Knock Map: count or retard; Accel Enrichment:
  throttle, rate or MAP; the active load role), valid axes. A new generator that refuses a
  log without a channel adds its group there, or the user only learns it from the error.
  MCP `run_table_generator` does not call it; the generator's own refusal answers there.
- **Stored run setup (E4).** `run_marks` holds `table_setup_mark` (mapping, load kind, axes,
  parameters, Fuel Correction's filter) per generator and `load_id` from the last run.
  `table_setup_changed` compares it; the Run step and the results say "The setup changed
  since this run" with *Re-run*. A new input of a run must join the mark (the session's
  Lambda Delay table is in it for the two generators that read it). The mapping is one per
  generator and is made for the log the Setup shows: the results view calls
  `ensure_table_mapping` before it compares or runs, and `table_setup_changed` is false while
  the mapping is another log's. The results' *Re-run* is drawn only when the plan is
  `Rerun`; a run that would start a new table is the Setup's, which names the logs that go.
  `show_table_run` (MCP) drops the generator's marks.
- **Results header (B6).** One row: measure, delay unit, *Copy*, *Export* (CSV, or the
  ExportDialog), and a "⋯" menu (Blank low-confidence cells, Remove log, Reset). The menu
  is a `Popup::menu` that closes only on a click outside it: egui's `menu_button` closes on
  the first click, and the two-click Reset then never confirmed. One status
  line, the largest reject reason with its help text, then *Details* (the breakdown per log,
  each reason with a tooltip, and the notes). `RunReport::attention` holds the notes the
  user must act on (no lambda target, a table from another tune, mixed filters); they are
  drawn open above the grid and are also in `warnings`. A Fuel Correction run with no
  target shows *Measured lambda* when the table holds that log only and the shown measure
  is an empty one; `auto_measure` sends it back to the correction at the next run with a
  target. The "most rejected" reason is read from `sample_rejects` for a generator that
  gates per sample, else from `rejected`.
- **Help texts.** `table_gen.measure_tip.<generator id>.<measure key>` and
  `table_gen.reject_tip.<RejectReason::id()>`; `every_measure_and_reject_reason_has_a_tip`
  fails for a new measure or reason without one. `RejectReason::ALL` lists the reasons.
- **Exports go through the ExportSheet** - `table_export::table_sheet` builds a `GridModel`
  (values, count badges whose fill style shows confidence, edge labels) and `ui::export_sheet`
  draws PNG and PDF from it (see the Export Contract below). Cell values go through
  `tables::export::cell_value`, so PNG, PDF, CSV and clipboard blank the same cells and convert
  delay units identically.
- **Auto-suggestion** (`channel_map::suggest_mapping`) - normalization hit (100) → strong name
  hints (50) → spec category + hint (60) → generic hints (40), then a data-plausibility veto on the
  channel median; `overall|avg|average` names lose 10 points so a single sensor beats an averaged
  one (averaging sensors with different transport delays smears the rise). Ties within 10 points
  are flagged ⚠ in the UI. New built-in normalization entries back this: injector on-time names →
  `Pulse Width`, and `TPS DOT` / `Throttle Position Derivative` / `TPS Delta` → `TPS Rate`.

**MCP `run_table_generator` (4.1.0, `src/ipc/tables.rs`)** runs on the GUI's own path:
`mapping_for` (suggestion + `fc::prefer_channels`), `run_generator` (filter, run, tune warning,
`log_id`) and `fc::pasted_axes`; a change to *Run* goes in those, never in a copy. It starts from
the GUI's configured generator (`generator_for`, a clone) and builds its own accumulator, so the
GUI's tables change only with `show` (`show_table_run`). Grids go out one measure per response as
row-major column arrays; reject and role ids are the variant names in snake case.

Not yet implemented from the design: per-ECU mapping presets on disk (mapping and accumulators
are session-only), the windowed cross-correlation mode, and the wiki page.

### IPC + MCP System (src/ipc/, src/mcp/)

UltraLog embeds an MCP (Model Context Protocol) HTTP server so Claude Desktop can drive the running GUI — select channels, add computed channels, and query log data.

- **`mcp/server.rs`** - The MCP server itself (`rmcp` + `axum`), served over HTTP at `http://localhost:52453/mcp` (`DEFAULT_MCP_PORT`). This is what Claude Desktop connects to.
- **`mcp/client.rs`** - A TCP client the MCP server uses internally to talk to the GUI's IPC server. Each command opens a fresh TCP connection (no persistent/stale connections).
- **`ipc/server.rs`** - A TCP server (`DEFAULT_IPC_PORT` = 52384) that runs in a background thread inside the GUI process and receives commands from `mcp/client.rs`.
- **`ipc/commands.rs`** - The shared `IpcCommand`/`IpcResponse` wire types.
- **`ipc/handler.rs`** - `UltraLogApp` methods that execute each `IpcCommand` against live app state.
- **`ipc/tables.rs`, `ipc/views.rs`, `ipc/setup.rs`** - the 4.1.0 tools. A handler that needs a
  tool's private state lives beside the GUI code as a `*_info` method (`pulls_info`,
  `set_lap_line_info`, `lap_overlay_info`, ...).

**MCP tool contract (4.1.0, 58 tools; design `docs/plans/2026-12-17-mcp-parity.md`, user page
wiki *Claude-and-MCP*):**

- **One implementation.** A tool calls the function the GUI calls (`run_generator`,
  `histogram_bins_for`, `spectrum_for`, `mark_places`, `save_track_as`, `change_pull_setup`,
  `apply_starter_view_to`, ...). When a GUI function mixes the work with toasts or screen state,
  split it so both call the same core; never copy an analysis into `src/ipc/`.
- **Read tools change nothing** (`get_*`, `find_*`, `list_*`, `run_*` without `show`): no cursor,
  selection, tool switch, ticked pull, toast or GUI cache write. `find_pulls` scans without the
  default tick (`settle_new_pulls` is the view's), `get_lap_overlay` does not touch
  `LapsState::overlay`, `get_health_report` with `limits` does not store its report.
- **Setup tools check every input before they change anything**, so a refused call changes
  nothing (tests assert it), save through the GUI's change functions, never replace a saved item
  of the same name without `replace: true`, and delete only with `confirm: true`.
- **View tools act on the file's own tab** (`front_tab`), never on whichever tab is active.
- **No MCP tool writes a file the user names** (no export to a path) and none changes
  `UserSettings`: `eframe::App::save` writes those fields on every auto-save.
- Each new tool gets a handler test through `UltraLogApp::default()` on `exampleLogs/` and, when
  its response can grow, an `assert_response_fits` test.
- `load_file_description_names_every_supported_format` and the server tests check descriptions;
  the wiki page lists every tool, so a new tool goes there too.

**Development copy:** `ULTRALOG_IPC_PORT=<port>` (1024 or above) moves the IPC port, so a build
from the worktree runs beside an installed UltraLog. The MCP HTTP port stays 52453, so the second
copy has IPC and no MCP endpoint. The default is unchanged.

**Load-bearing contract:** the IPC server wakes the GUI via a repaint callback (`request_repaint()`), not a polling timer — see `IpcServer::start_with_repaint` in `src/ipc/server.rs` and its wiring in `UltraLogApp::new`. Incoming commands are drained in `UltraLogApp::process_ipc_commands`, which caps processing at **10 commands per frame** to avoid blocking the UI thread; if more are queued, it requests another repaint to continue next frame.

**Response size contract (load-bearing):** every MCP tool result travels as a single
Server-Sent Event, and streamable-HTTP MCP clients cap one SSE event at **1 MiB**
(`DEFAULT_MAX_EVENT_SIZE_BYTES` in the reference client). An event over that cap is
discarded inside the client's SSE decoder — the caller receives no value *and* no error,
so the tool call simply never returns, even past the IPC layer's own 30s timeout. That
is issue #80's cousin for the MCP path: issue #88, where `evaluate_formula` worked up to
~22,000 rows and hung on everything larger.

Two defenses keep that from recurring, and both must stay in place:

1. **Sample budget** — `UltraLogApp::limit_samples` (`src/ipc/handler.rs`) reduces any
   per-record series to `DEFAULT_MAX_POINTS` (2000), clamped to `MAX_POINTS_LIMIT`
   (10,000), using the chart's LTTB so peaks and dropouts survive. `GetChannelData` and
   `EvaluateFormula` carry an optional `max_points`; responses report `total_samples` and
   `downsampled` so a caller can tell what it got. `FindPeaks` is capped at `MAX_PEAKS`
   (500) because peak count scales with channel noise rather than with anything the
   caller asked for; it *selects* by prominence but *returns* chronologically, and
   reports `total_peaks`/`truncated` — a bare truncated list is indistinguishable from a
   complete one, so a caller counting events would read exactly 500 and believe it.
2. **Byte guard** — `UltraLogMcpServer::json_result` (`src/mcp/server.rs`) serializes
   compactly (never `to_string_pretty`: one array element per line roughly doubles the
   payload for no benefit) and refuses anything over `MAX_RESPONSE_BYTES` (512 KiB) with
   an error naming `max_points` and the time range. An honest error beats silence.

**Language and units (4.1.0, `docs/plans/2026-12-17-mcp-parity.md` P1):** MCP text is English
(`i18n::MCP_LOCALE`, passed as `t!(key, locale = MCP_LOCALE)`; a GUI function whose refusal also reaches MCP has an `_in(.., locale)` form for that, as `computed_chart_place_in`, `add_computed_to_chart_in` and `set_lap_channels_in`; never switch the process locale
around a handler, it is global and the loader thread writes text too), with a stable id beside every
reason. Values are in the log's own units, the stored units (health: °C, λ, %, V, degrees) or SI for
derived quantities (power W, torque N·m), with the unit named; `display_unit` says what the screen
shows when it differs. A capped list is `Capped<T>` (`items`, `total`, `truncated`); a new tool's
largest response gets an `assert_response_fits` test.

**Corollary:** anything needing exact aggregates must read the *full* series, not a
downsampled response. `UltraLogApp::channel_series` is that accessor, and
`handle_get_channel_stats`, `handle_find_peaks` and `handle_correlate_channels` all go
through it. `handle_evaluate_formula` does not use it — it has already evaluated its own
series — but it holds the same invariant by calling `compute_stats` *before*
`limit_samples`. Either way the rule is the same: routing an aggregate through a
downsampled series would silently compute statistics over 2000 samples instead of 178,000.

`channel_series` also enforces that `times` and `values` are the same length
(`require_aligned`). In a ragged log a column is short (a row missing the column added no
value to it; see the Column Store Contract), and an analysis-derived `cached_data` is only as
long as the algorithm made it, so a ragged log yields a pair that is *misaligned*, not merely short — and
`downsample_lttb` indexes `values` off `times.len()`, which panics on the GUI thread.
`src/ui/chart.rs` refuses to plot that case; the data API refuses to serve it.

### UI Modules (src/ui/)

UI rendering is split into focused modules that implement methods on `UltraLogApp`. The layout is a VS Code-style activity bar + side panel:

- **`activity_bar.rs`** - Vertical icon strip on the far left for switching between side panels (Files / Channels or Setup / Analyze / Settings)
- **`side_panel.rs`** - Container that routes to the panel selected in the activity bar
- **`files_panel.rs`** - File management, loading, and file list
- **`tools_panel.rs`** - The Analyze panel: analysis tools, table tools, computed channels library, Laps and export
- **`settings_panel.rs`** - Settings in eight sections (Units, Chart, Appearance, Accessibility, Channel names, Logs, Updates, Language) with a filter box
- **`shortcuts.rs`** - `Shortcut`: every key in one table, with the platform's text for menus and tooltips, and the Help → Keyboard shortcuts window
- **`tool_properties_panel.rs`** - The second panel, named "Channels" in the Log Viewer and "Setup" in every other tool: channel selection for Log Viewer, axis/grid/filter controls for Histogram, controls for Scatter Plot
- **`analysis_panel.rs`** - Window for running `src/analysis` algorithms (filters, statistics, AFR, derived metrics) against the active log, with category tabs
- **`channels.rs`** - Selected-channel cards (`render_selected_channels`); channel picking lives in `tool_properties_panel.rs`
- **`chart.rs`** - Main chart with egui_plot, min/max legend overlay, LTTB downsampling, normalization
- **`timeline.rs`** - Bottom panel: playback controls (play/pause/stop), speed selector, timeline scrubber
- **`menu.rs`** - Top menu bar (File, Edit, View, Help; units are in Settings → Units)
- **`toast.rs`** - Toast notification overlay for user feedback
- **`tab_bar.rs`** - Chrome-style tabs for multi-file support
- **`tool_switcher.rs`** - The tool row: the nine tools in three groups, in `ActiveTool::GROUPED` order (View: Log Viewer, Scatter Plot, Histogram · Check: Health, Pulls · Tune: Fuel Correction, Knock Map, Lambda Delay, Accel Enrichment). See the Shell Contract
- **`scatter_plot.rs`** - XY scatter plot for channel correlation analysis. Cells are coloured by hit count or, per plot, by the mean / min / max of a Z channel (issue #114), with an auto or fixed colour range; the X/Y/Z pickers list computed channels too
- **`histogram.rs`** - 2D histogram/heatmap view of channel distributions, with configurable cell coloring (average Z-value or hit count)
- **`export.rs`** / **`export_dialog.rs`** / **`export_sheet/`** - the ExportDialog and the one ExportSheet layout every PNG/PDF export uses (see the Export Contract)
- **`normalization_editor.rs`** - Dialog for creating custom field name mappings
- **`computed_channels_manager.rs`** - Window for managing computed channel library
- **`formula_editor.rs`** - Dialog for creating/editing computed channel formulas
- **`update_dialog.rs`** - Update notification and download progress dialog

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

### Computed Channels on the Chart (4.2.0)

Every path that puts a computed channel on the chart goes through
`UltraLogApp::add_computed_to_chart` (the Computed Channels manager, MCP, the Analysis window's
*Run & Chart*, *Show delta* in Laps). It finds the plot with `computed_chart_place`, applies
`MAX_CHANNELS` / `MAX_CHANNELS_PER_PLOT` as for a log channel, and returns the reason when the
chart is full. Until 4.2.0 these paths pushed to `selected_channels` themselves: in stacked mode
the channel got a card and no line, and the caps did not apply. A caller that creates the channel
first (analysis, lap channels) checks for room **before** it creates anything, so a refusal
leaves no orphan channel. A jump (`zoom_to_range`) is cleared once in `render_chart`, after every
plot has used it; a plot renderer must not `take()` it, or only the first stacked plot moves.

The update check has one entry, `start_update_check_with(manual, ..)`: a check the user asked
for always ends in a toast or the dialog (`update_check_manual`), a startup check stays silent
unless there is an update.

`HistogramConfig::effective_grid_size` resolves columns and rows separately (a custom value above
0, else the preset), so one custom dimension is not dropped.

### Editors Contract (4.2.0: formula editor, Channel names, Analysis window)

Plan: `docs/plans/2026-12-27-ux-release-plan.md` section 11.

- **Formula editor: every insert goes in at the caret.** `insert_in_formula` calls the pure
  `insert_at` (character indices; a selection is replaced, a function opener such as `abs(`
  goes round it, a postfix such as `[-1]` goes behind it), puts the caret after the insert
  and gives the field the focus. **The caret is `FormulaEditorState::caret`, never the field's
  `TextEditState` read at click time:** egui turns a selection into a plain caret in any
  frame where the field has no focus, and the click on a button is such a frame.
  `note_formula_caret` copies it before the field is drawn, while the field has the focus. A
  fresh open clears both, or the last formula's caret is used. A new insert button sets the
  row's `insert` value; never `push_str` onto the formula. A channel is inserted with the shared picker and
  goes in as `channel_ref(log's own name)`: a formula binds the log's names, not the shown ones.
- **The formula is checked for what is on screen.** `FormulaEditorState::checked` holds the
  formula text and the active log's `load_id` of the last check; `render_formula_editor` checks
  again when either differs, so an opened template, a new log and a tab switch need no
  *Validate* button. `validate_current_formula` always sets `checked`, also for an empty
  formula or a failed evaluation, or the check would run on every frame. Every way to open or
  close the editor clears `checked`.
- **The preview is the whole log** (`FormulaPreview::of`: records, min, mean, max, the first
  five values). Until 4.2.0 it was the first 100 records, so a log that starts with the engine
  off showed zeros for a correct formula. The evaluation is one pass per change of the text.
- **Two saves.** `SaveAs::Library` is the old save. `SaveAs::Chart` (the primary button while a
  log is open) saves, then `put_template_on_chart`: room on the chart is checked first, then
  the template is applied to the active log and put on the chart. A channel that log already
  has from the same template id is **worked out again in place** (same index), with the six
  channel caches and the spectrum cleared and every tab's `SelectedChannel` copy of its name,
  formula and unit updated, so one log never has two channels from one template through this
  path. When the chart cannot take it the template is still saved, and the toast says both.
  `formula_save_block(how)` is the one reason a save is off; it is drawn above the buttons.
  A channel the log already has is updated **before** the room check (the library holds the
  new formula, so the log must not keep the old one); only a new channel waits for room. The
  in-place update also drops the undo slot and the closed tab, which hold copies of the name.
- **A name the open log does not have is not an error** (`missing_channels`): the template
  can be saved to the library, with a note, and only *Save and add to chart* is off. With no
  log every name is unchecked. So a template can be opened and renamed with any log open or
  none, as before 4.2.0. A syntax error blocks both saves.
- **Applied computed channels are in the Channels list** (`ChannelRows::computed`, marked ƒ, the
  tab's own log only). Their index is past the log's channels, so **every action of a list row
  goes through `add_listed_channel`**, which sends such an index to the computed path (into
  the active plot, `add_computed_to_plot`). They
  have no star (a favourite is a log channel's own name) and no drag payload
  (`add_channel_to_plot` takes log channels).
- **Channel names is one form and one name.** The window, the Settings section and the button
  all say "Channel names"; the code still says normalization. `name_mapping_block` is the one
  reason *Add* is off, `add_name_mapping` the one writer of the form (key: the log name in
  lowercase, both names trimmed). *Rename channel…* (a channel row's right-click menu and a
  card's menu) calls `open_channel_names_for(raw)`. While the setting is off the window says
  so with *Turn on*: a name added then shows nowhere. Anything that changes
  `custom_normalizations` calls `names_changed()` (Health and Pulls stale, starter views and
  starter buttons forgotten for every log; the table tools' role mappings are kept). *Add* is
  off only when it would change nothing (`mapped_name(source) == target`): a channel's own
  log name as the target is allowed, because that turns a standard name off for it.
- **Analysis window: one open card** (`analysis_open_card`, `toggle_analysis_card`). A closed
  card is the name and `analysis.purpose.<id>` (a new analyzer without one gets the first
  sentence of its description; `every_analyzer_has_a_purpose_line_and_parameters` fails first).
  The open card has the channels (the shared picker over `AnalysisChannels`, which keeps the
  log's own name of each option, because an analyzer reads by that name), the numbers in the
  `analysis.advanced` section with `param_unit` as suffix, and the two run buttons.
  `missing_channel` is the one gate of both: a channel not picked, or not in this log, blocks
  the run with the reason on the card. A new numeric parameter adds its unit to `param_unit`
  (the drift limits have none: they are in the picked trim channel's unit). A card returns
  its action and its changed config separately, and the config is applied first.

### Follow Contract (4.2.0: Follow, linked time, chart toolbar; src/ui/chart.rs)

How the Log Viewer decides the time range a plot shows. Plan:
`docs/plans/2026-12-27-ux-release-plan.md` section 8.

- **One resolver.** `chart::resolve_view(&ViewInput)` gives the range for single and stacked
  plots. Until 4.2.0 each mode had a copy of the logic and they differed (scroll-to-zoom
  worked in one). Order: a requested range (`zoom_to_range`), a jump, Follow, then the plot's
  own or the tab's range kept inside the data, then scroll-to-zoom. A new way to move the
  view is a new field of `ViewInput`, never code in a plot closure.
- **`Tab::x_bounds` is the visible range.** Linked plots, the export (`chart_visible_range`),
  *Range stats* (`visible_plot_range`) and the toolbar's zoom buttons read it. With
  *Independent time* (`Tab::independent_time`, Plots section, stacked mode) each plot keeps
  its own range and `x_bounds` is the first open, non-empty plot's. `chart_last_x_bounds` (app
  level, by plot id) is only the downsample viewport and each plot's own last range; never
  read it for "what the user sees". `set_assumed_time_unit` resets `x_bounds`.
- **The initial 60 s view is a first-draw rule** (`ViewInput::first`: the tab has no
  `x_bounds` yet), not a flag that a later frame tests. `Tab::chart_interacted` is still set
  but no longer decides the view.
- **Plot ids are shared between tabs** (`plot_<area id>` in egui's memory), so on the first
  frame after a tab switch (`chart_fresh_tab`) every plot takes the tab's range, also one the
  pointer is on.
- **Follow** (`cursor_tracking`, the *Follow* button) moves the view only in a frame where
  the cursor is somewhere the view has not followed yet (`Tab::follow_seen`,
  `begin_follow_frame` / `end_follow_frame`). It keeps the width of the view and moves its
  centre. So a zoom changes the followed width, and a click on the chart, which moves the
  cursor, does not move the view (`follow_seen` is set after the click is handled).
- **A pan pauses Follow** (`Tab::follow_paused`): a drag on a plot, or a horizontal scroll
  over it when scroll-to-zoom is off. Only the plot's own response counts
  (`note_plot_interaction`), so a scroll over a side panel does nothing. A zoom does not
  pause. *Zoom to range*, *Show in the Log Viewer* (Pulls, Health) and a card's jump go
  through `zoom_to` / a jump. A requested range ranks above Follow in `resolve_view`, so the
  view goes where it was sent; `zoom_to` also pauses Follow so playback does not pull it back.
- **A range asked for during a frame is shown in the next.** `render_chart` takes
  `zoom_to_range` into `zoom_now` at its start, and the plots read `zoom_now`. The toolbar
  and a plot's menu run after a plot has drawn; when the field was taken at the end of the
  frame their request was thrown away. The Follow button works the same way
  (`follow_request`).
- **Playback never ends a pause.** A pause ends on a new Play, on any cursor move while not
  playing (scrub, step, Home/End, jump, MCP `set_cursor`) and on the Follow button, which
  also brings the view back to the cursor. So the user can pan away during playback and stay
  there. The frame that stops playback counts as playing (`was_playing`): the last tick
  moves the cursor before Space or the end of the log clears `is_playing`.
- **The follow window** (`view_window_seconds`, Settings → Chart) is the width a log opens at
  while Follow is on (`ViewInput::initial_seconds`) and the least width after a jump. Moving
  the slider sets the active tab's view to that width. After that Follow keeps whatever
  width the user zooms to.
- **A linked plot is "worked on" only by its own drag or by the pointer with no other drag**
  (`ViewInput::with_plot`): `contains_pointer` is true for a plot a drag from another plot
  crosses, and its old range then replaced the pan.
- **Drag and scroll are always allowed** on a plot; until 4.2.0 cursor tracking turned both
  off and *Zoom to range* was disabled while it was on.
- **Toolbar and menu.** `render_chart_toolbar`: *Select range* (`range_armed`: the next drag
  selects without Shift; Escape or the drag's end disarms), zoom out, zoom in, Fit, Follow.
  Right-click on a plot (`plot_context_menu`): Add marker here (log A's own record through
  `record_at`; disabled where log A has no data), Start / End range here (`range_anchor`
  holds its tab's id; Escape or the time-unit switch drops it), Zoom to range, Frequency,
  Fit log. The toolbar sits above the plots, so a test that clicks at a
  y in the plot adds `chart_top - rect.top()`.

### Language Contract (4.2.0: no hard-coded text, no emoji, What moved)

- **Text the GUI shows is a `t!` key** in `i18n/en.yaml` and the 14 other locales, added
  in the same PR. `src/ui/i18n_gate.rs` has two tests: one fails on a string literal with
  letters in a `label(..)`, `button(..)`, `RichText::new(..)`, `on_hover_text(..)` and the
  like in `src/ui/` and `src/app.rs` outside its allow-list, one fails on an emoji in `src/`
  or `i18n/`. It does not see text passed through a variable or an `Err("..")`.
- **Labels from outside `src/ui/` are translated at the draw site** (4.2.0), and the
  English function stays as it is for MCP, analytics and data files: `role_label` /
  `role_hint` (`src/ui/channel_list.rs`, keys `role.<id>.*`), `analyzer_name` /
  `analyzer_description`, and in `src/ui/table_generator.rs` `generator_name`,
  `measure_label`, `param_label` / `param_tip`, `reject_label`, `confidence_label`,
  `delay_unit_label`; `table_block::unit_map_label`. Each has a test that the `en` text
  equals the function for every variant, so a new variant fails until its key exists.
  Never draw `x.label()` of an analysis type directly. A new plot is named
  `PlotArea::default_name(n)` (`chart.plot_name`) in the UI language when it is made;
  the name is then stored and not renamed by a change of language.
- **Still English on screen (known gaps, not rules):** the reasons a log does not load,
  the refusals of a table run or analysis (`AnalysisError`), the choice values of a table
  parameter (they are the stored config strings), the notes and warnings of a table run (`RunReport::warnings` / `attention`,
  `TableEvent::note`; built in `src/analysis/tables`, shared with MCP), the word "as" in a
  tune table's label, and the name of an analysis result (`AnalysisResult::name`, such as
  `RPM (MA5)`: it becomes a computed channel's name, which layouts and MCP find by name).
- **Export sheets are in the UI language**, all of them (Cole's decision, 2026-12-28): the
  text a sheet adds (`export.meta.*`, the footer) is translated like the rest. The sheet's
  text layout has no shaping (Export Contract), so Arabic and Urdu letters print unjoined and
  Hindi and Bengali conjuncts unformed; the release notes say so. Do not add an English
  fallback for those four again without asking. CI has the emoji
  grep too (*Emoji gate*, beside the colour gate). An allow-list entry needs its reason.
- **Not translated, on purpose:** MCP and IPC text (English, `i18n::MCP_LOCALE`), the fixed
  names of lap channels, proper nouns (ECU names, map providers), analytics names, log
  messages. A function whose error reaches both MCP and a toast stays English.
- **What moved** (`src/ui/what_moved.rs`): a window that lists the controls 4.2.0 moved. An
  install from before 4.2.0 sees it once; a new install never unasked; Help → What moved
  opens it. "Seen" is the id `what_moved_4_2` in `hints_seen` (never rename it), set at the
  first launch either way (`settle_what_moved`). **"Existing install" is
  `is_existing_install(config dir)`, read in `UltraLogApp::new` before anything writes there:**
  `UserSettings::load` gives defaults for a missing and for a corrupt file alike, so the loaded
  settings are not proof. A new file or folder UltraLog writes in the config folder joins
  `TRACES`. A row of the window is an id in `ROWS` with `what_moved.<id>` and
  `what_moved.<id>_text`. A later release that moves controls adds its own hint id and rows;
  it does not reuse this one.

### Shell Contract (4.2.0: tool groups, panel names, shortcuts, sections)

How the user gets around. Plan: `docs/plans/2026-12-27-ux-release-plan.md` section 7.

- **Two orders of the tools.** `ActiveTool::GROUPED` is the order on screen (tool row, View
  menu, shortcuts window), by `ActiveTool::group()` (`ToolGroup::View`, `Check`, `Tune`).
  `ActiveTool::ALL` is the shortcut order and does not change: Cmd/Ctrl+4 is Lambda Delay
  whatever the row shows. A new tool is appended to `ALL` (its digit) **and** put in
  `GROUPED` and `group()`; `every_tool_is_in_one_group_and_the_groups_are_whole` fails
  otherwise. Tool names come from `ActiveTool::label()` (the `tools.*` strings); `name()` is
  the fixed English name for analytics only.
- **The row never loses a tool.** When the tabs do not fit, each group is one menu button that
  names the active tool when it is in that group (`RowLayout::Menus`,
  `UltraLogApp::tool_row_layout`).
- **Panel names depend on the tool.** `ActivePanel::label(tool)`: the second panel
  (`ActivePanel::ToolProperties`, the old variant name) is "Channels" in the Log Viewer and
  "Setup" in every other tool; the third (`ActivePanel::Tools`) is "Analyze". Text that
  sends the user to the second panel says "Setup" and, on screen, has an *Open setup* button
  (`open_setup_button`, or the same button inline where `self` is borrowed). Every door to a
  panel calls `UltraLogApp::open_panel`.
- **One shortcut table** (`src/ui/shortcuts.rs`). `Shortcut::keys()` is the only place a key
  is written. The key handler tests `Shortcut::pressed`; the playback and cursor keys (Space,
  arrows, Home, End) take only their key from the table and accept any modifiers, as before
  (Shift on an arrow is the 10-record step), menu items use
  `shortcuts::menu_button` / `menu_item`, tooltips use `shortcuts::with_keys`, and Help →
  Keyboard shortcuts (`?`) draws `shortcuts::groups()`. A new shortcut is a new variant, a
  row in `groups()` and an entry in the tests' `all()`; `no_two_shortcuts_share_their_keys`
  and `the_window_lists_every_shortcut` check it. Never write `"\u{2318}W"` in a tooltip
  again: it was wrong on Windows and Linux. `pressed` compares Cmd/Ctrl, Shift and Alt
  exactly, so Cmd+F (Find) and Cmd+Shift+F (Files) cannot both fire.
- **The file tabs are drawn in every tool** (`render_root`, before the tool's view): the
  active tab is the log a tool reads. `set_active_tool` stops playback when the new tool has
  no timeline (`timeline_visible`).
- **Sections** (`components::Section`): a part of a side panel that closes to its title and
  a one-line summary. The user's choice is kept by section id in egui temp data
  (`section::load_states` at startup, `take_changed` in `logic`) and saved as
  `UserSettings::open_sections` (id to open). A section the user never clicked follows its
  `default_open`. **A section id is saved: never rename one.** `force_open` (a filter
  matched) draws it open without changing the saved state. The Settings panel uses it
  (`SettingsSection`), and so does the Log Viewer's Channels panel (`log.plots`,
  `log.starter_views`, `log.find`, `log.markers`, `log.layouts`, `log.compare`,
  `log.computed`). `section::open(ctx, id)` opens one because something in it was asked for
  (Cmd+F opens `log.find`, or its field has nowhere to draw); Markers is forced open while a
  note is typed and Compare while an Align-at-cursor pick waits.
- **The Channels panel is one list** (`render_log_viewer_properties`): search, the count, the
  list (favourites, computed channels marked ƒ, with data, empty), then the sections. The list takes the height the sections leave (their height is
  last frame's, at most 60 % of the panel). In stacked mode the plots come first in the
  list, and the A | B | C switch sits above the list while logs are compared (not in the
  Compare section, which may be closed). Rows are `ChannelRows` (favourites, with data,
  empty); a search opens every group and
  Enter adds `first_unselected`. A favourite is the log's **raw** channel name, so it holds
  whether field normalization is on or off.
- **Reopen closed tab** (View menu, Cmd/Ctrl+Shift+W): `close_tab` keeps the last tab in
  `UltraLogApp::closed_tab`. It is outside `tabs`, so no remap reaches it: it is **dropped**
  on file removal, computed-channel removal and the time-unit switch. A new place that
  shifts file or channel indices must drop it too. It is not offered while its log has a tab.
- **Laps has three doors** (D-6): View → Laps, the Analyze panel, and a line on the file
  card. The card line (`UltraLogApp::laps_line`) reports laps that are already worked out and
  **never works them out**; for a log with GPS channels and no laps yet it only offers the
  window. A log in which UltraLog finds no GPS track gets latitude and longitude pickers in
  the Laps window; the pick is `LapsState::gps_picks` (by `load_id`, session only) and
  **every reader of a log's GPS channels calls `UltraLogApp::gps_channels_of`**, never
  `find_gps_channels` directly, or the Track Map and the laps disagree.
  `set_gps_channels` / `clear_gps_channels` forget the log's line, splits and laps, clear
  every tab's cached lookup and re-make the lap channels. The pickers change nothing until
  *Use these channels*: a pair with one channel changed can still give a track, and a wrong
  track is not a visible fault. They stay in the Laps window while a pick is in use.
- **Edit → Find asks for the focus one frame later** (`focus_find_next_frame`). egui gives up
  the focus of a field the pointer is not on in a frame with a click, so a request in the
  menu click's own frame is lost and the next key typed runs a shortcut.
- **The data panel has its widget's name** ("Track Map") while one widget is registered, and
  draws it without a second header. View → Track Map shows or hides it
  (`toggle_track_map`); `track_map_block` gives the reason when it cannot.

### Shared Components Contract (4.2.0: picker, Copy menu, ECU table block, empty state)

One part per job, so every tool behaves the same. Plan: `docs/plans/2026-12-27-ux-release-plan.md` section 6.

- **Never add a channel `ComboBox`.** A channel is picked with `components::ChannelPicker`
  (search field focused on open, *Suggested* and *All channels*, unit on the right, the log's
  own name in the tooltip when normalization renamed it, ƒ for a computed channel, arrows and
  Enter). Callers use the helpers in `src/ui/channel_list.rs`: `UltraLogApp::channel_list(file,
  computed)` and `ChannelList::pick` for a pick stored as a channel index; `name_list` and
  `pick_name` for a pick stored by raw name (table roles, Pulls, Health). `pick_name` calls its
  `suggest` closure only while the popup is open: a suggestion copies and sorts columns. No
  channel `ComboBox` is left (the Analysis window's went in 4.2.0).
- **The picker's state is in egui temp memory** under its popup id and is removed when the
  popup closes. Text typed in the frame the popup opens is put in the search by hand
  (the field has the focus one frame later); do not remove that, or a fast typist loses keys.
  The list draws at most `MAX_ROWS` rows and says how many more there are. The keyboard
  cursor is kept as a pick (`OpenState::anchor`), not a row number: `pick_name` gives its
  suggestions one frame after the popup opens, and a row number then pointed at another
  channel. Enter and the arrows are not read in the opening frame, or the Enter that opened
  the popup from the keyboard would pick a row. A stored name the log does not have is shown
  on the closed button (`ChannelPicker::stored`), never as "None". `pick_name_made` is true
  for any pick, also of the row already chosen (the table tools clear the ⚠ on it).
- **One Copy button per table** (`components::copy_menu`): each row is a title and one line on
  what is copied and where it is pasted. A row that cannot work is disabled with its reason
  (`row_if`). Controls that change a copy (Fuel Correction's *Apply %* and *Include flagged
  cells*) are inside the menu, above the rows they change (`CopyMenu::controls`). A new copy is
  a new row, never a second button.
- **One ECU table block** (`ui::table_block::Block`, `table_block::layout`): *Paste*, *From
  tune*, the notice, the source line, *Clear*, *Load across the top* and the load unit map.
  Histogram, Fuel Correction and Knock Map use it; it only draws and reports clicks
  (`Head`), so parsing and rendering stay in each tool (Pasted Table and Tune File contracts).
  The layout switch has one name in every tool; the Histogram stores it as `transpose`.
- **Empty states.** With no log open the central panel shows `render_no_file` for every tool
  (`shows_no_file`; a table tool that still holds a table is not empty). The Files panel then
  shows one line, not a second drop target. A tool with a log that cannot draw yet uses
  `empty_state::needs_setup(ui, title, steps)`; a new tool adds its line to `tool_line_key`.
- **Recent files** (`UltraLogApp::recent_files`, saved in `UserSettings`, at most
  `MAX_RECENT_FILES`): a file is listed when it has **loaded**, never on a failed load, and
  never for a load asked through MCP, because no MCP tool may change `UserSettings`. The user
  loads through `start_loading_file`, MCP through `start_loading_file_unlisted` (its mark is
  `loads_not_recent`); the queue calls `begin_load`. A file the user also asked for is the
  user's. A path that is not UTF-8 is not listed: serde cannot write it, and one such entry
  would stop every setting from saving. A missing file is greyed with *Remove*; nothing
  removes it silently. Whether a file is missing is checked on a worker thread
  (`MissingFiles`), never per frame: `exists()` on a network drive that does not answer can
  block for seconds. Paths never go to analytics.
- **Drop overlay and loading tab.** `render_drop_overlay` draws over the whole window while a
  file is dragged over it (a non-interactable `Order::Foreground` area: it must never take the
  drop). The tab bar draws the load in progress as a tab from `load_progress()`; the count is
  `load_batch_done + 1` of that plus `pending_loads`, and the batch ends when the queue is empty.

### Feedback Contract (4.2.0: src/ui/toast.rs, src/ui/undo.rs, src/state.rs `Toast`)

How the app tells the user what happened. Plan: `docs/plans/2026-12-27-ux-release-plan.md` section 5.

- **Toasts are a queue** (`UltraLogApp::toasts`, newest last and drawn at the bottom, at most
  `Toast::MAX_SHOWN` = 3). Time on screen is 3 s + 40 ms per character, at most 10 s; 10 s with a
  button. The same message is shown once (the older copy goes). Over the cap, the oldest toast
  that is not sticky goes. Tests read `last_toast()` or `toasts`; there is no `toast_message`.
- **An error toast is sticky**: it stays until its × is clicked, until newer toasts push it out,
  or until the next error **from the same call site** replaces it. The call site is
  `#[track_caller]` on every `show_toast*` function, so a new wrapper around them needs
  `#[track_caller]` too, or every error it raises counts as one source.
- **Only a toast with a button or a × takes the pointer** (`Toast::interactable`), and only inside
  its own rectangle. A plain toast is a non-interactable `Area`, so it never takes Esc or a click
  from the window under it. All are `Order::Tooltip`; `finish_window` compares layers of the
  window's own order, so a toast does not change which window Esc closes.
- **Buttons are `ToastAction`** (`Undo`, `UseStackedPlots`, `ShowFiles`), run by
  `run_toast_action`. A new action is a new variant there, never a closure in the toast.
- **Where a message goes.** Done and nothing to do: a toast. Something the user must answer or
  read twice: `components::notice_inline` where the action is. A failed load: a card at the top of
  the Files panel (`failed_loads`, one per path, with Retry, Copy details, Report issue, Dismiss)
  plus an error toast whose button opens the panel (`ToastAction::ShowFiles(path)`; the toast
  goes with the card, through `drop_failed_load`). `note_failed_load` cuts the file's own
  folder out of the reason: *Copy details* is pasted into public reports. A paste: `PasteNotice` under the Paste button
  of the Histogram (`HistogramState::paste_notice`) and Fuel Correction (`FuelPaste::notice`),
  kept until the next attempt; a refused paste shows the layout that is read and changes nothing.
  *Report issue* opens `FailedLoad::REPORT_URL` with no query: nothing about the file leaves the
  machine. `file_load_failed` analytics is unchanged.
- **One undo slot** (`UltraLogApp::undo`, `ui::undo`). `toast_with_undo(message, kind, snapshot)`
  reports an action and offers Undo; the snapshot is taken **before** the action and the call is
  made **after** it. Used by: plot delete, apply plot layout, apply starter view (those three
  snapshot the tab's view, `TabView`, keyed by `Tab::id`), delete computed template, reset name
  mappings. Cmd/Ctrl+Z restores the slot when no text field has the focus.
- **Undo restores a snapshot, so a later edit of the same object would be lost.** The slot is
  therefore dropped when the object changes again: `settle_undo` (once per frame, in `logic`)
  compares a mark (a hash of the tab's channels, plots, mode and compared logs; of the template
  list; of the mappings) with the mark taken right after the action. A closed tab has no mark.
  `clear_undo` is also called by file removal, computed-channel removal
  (`remap_selections_after_computed_removed`) and the time-unit switch, because a snapshot holds
  file and channel indices. A dropped slot takes the button off its toast: **no Undo button is
  ever dead**. A new field of the tab view that Undo must restore goes in `TabView` **and** in
  `tab_mark` (plot heights and the Track Map colour are in both). Undo brings the tab it
  changed to the front.
- **MCP sets no undo slot and shows no undo toast**: `apply_starter_view_to` and
  `apply_plot_layout` are the cores MCP calls; the GUI wrappers (`apply_starter_view`,
  `apply_saved_plot_layout`) add the snapshot.
- **A disabled control says why**: `components::disabled_reason(ui, enabled, reason, add)`.
- **Caps give the next step.** A full single plot says so with a *Use stacked plots* button
  (`show_chart_full`; the button only when the reason is that cap). The texts are
  `toast.plot_full`, `plots_full`, `total_full`.
- **Two clicks where there is no undo**: table *Reset* and *Delete* of a car go through
  `confirm_button` (the armed car label names the open logs that use it). A sector count typed
  while a split was placed by hand (`LogLaps::splits_moved`) waits in `pending_sectors` behind an
  inline notice; MCP `set_lap_sectors` is direct, as before. The notice is drawn **below** the
  field: a widget added above a `DragValue` in the same `Ui` changes its automatic id and ends
  the drag or the typing in progress (`push_id` does not prevent that).
- `ComputedChannelLibrary::save` writes nothing under `cfg!(test)`: the path is the user's own
  library, and unit tests create and delete templates through the app's real paths.

### Log Compare Contract (issue #98, 4.0 item 11)

A tab can overlay up to two more logs: `Tab::others: Vec<CompareLog>` (file, offset, `LogRole`
B or C; the tab's own file is log **A**), `Tab::align` (the pending Align-at-cursor pick, with its
file) and `Tab::list_file` (the A | B | C list switch). Designs: `docs/plans/2026-10-25-log-compare.md`
(D1-D5, R1-R4) and `docs/plans/2026-12-16-compare-more-logs.md`. Session-only; not in `UserSettings`.

- **Letters are stable.** `next_role` gives the lowest free letter; removing B keeps C as C, and
  the next log added is B. `MAX_COMPARE_LOGS` (2) is the cap; an open over the cap toasts
  (`compare.full`) and the file stays in its own tab. `pending_compare` keeps one request per
  open, so a tab may wait for two files.
- **One time axis.** Tab time is log A's time. A compared log's sample at file time `t` is drawn
  at `t + offset_s` (`Tab::time_offset(file)`). Values at the cursor come from
  `UltraLogApp::record_at` (nearest sample, **`None` outside that log's span**, R4) for every file.
  The tab's `cursor_record` is a record of log A only; arrow keys step it with `state::arrow_step`.
  Each log has its own offset and its own Align at cursor (`start_alignment(tab, file)`; the pick
  stores the cursor time). A pick is cancelled on a tab or tool switch. `Tab::time_range` is the
  union of A and every shifted log (`update_tab_time_range`, which also clamps the cursor); call
  it after any compare or offset change (`set_compare_file`, `add_compare_file`,
  `remove_compare_file`, `set_compare_offset` do).
- **Groups are colour slots.** A group is the log channels with the same `color_index`, at most
  one per log (`Tab::group_mates`, `group_roles`). `insert_channel` joins a channel to a group of
  the same `pair_key` (normalized display name, case-insensitive) that has no member from its log
  (`group_without`); a log-A channel then fills the group from every compared log (`fill_group`).
  Computed channels are never grouped (R3). A group counts as **one** against `MAX_CHANNELS` /
  `MAX_CHANNELS_PER_PLOT` (`Tab::channel_units`, `plot_has_capacity`, R2); with two compared logs
  the total cap counts series (`total_cap_units`), because three lines per slot is the cost.
- **A group shares one y range** (R1): `UltraLogApp::pair_y_range` on screen and the same union
  in `export_scales`. Otherwise every channel is scaled to its own 0..1 and two pulls with
  different peaks look identical.
- **The stroke shows the log, the colour shows the channel**: `theme::compare_series(.., role)`,
  A solid, B dashed, C dotted (`role_stroke`). Slots past the palette repeat colours without a
  stroke change; the letter in the legend, direct labels and cards tells them apart.
- **The downsample cache holds raw file-time points.** `compute_viewport_points` applies the
  offset and the y scale to the copy it returns. Never store shifted or normalized points in
  `downsample_cache`.
- **Every file-index consumer must accept every compared log or refuse it on purpose.** The add
  guards use `Tab::accepts_file`; the track map's "Color by" takes log A only; scatter, histogram
  and table generators read log A. Health shows a report per log in letter order; markers and
  the laps reference list cover every compared log (the laps of the others are cached on the
  line, splits and the compared logs' load_ids, `LapsState::others_cache`).
- **Plot areas and the active plot (4.2.0).** Single mode keeps the plot areas: the switch to
  single is refused when the tab has more than `MAX_CHANNELS` units (it used to merge every
  plot into the first and delete the rest). A channel added in single mode is in **no** area;
  `Tab::place_unplaced_channels` puts it in its group's plot, else the first plot with room,
  else a new plot, on the switch to stacked and at the start of every stacked draw (a layout,
  Undo or MCP can make a tab stacked without the switch). So code that reads
  `plot_areas[..].channel_indices` in single mode must not expect every channel there. A
  channel clicked in the Channels panel goes to `Tab::active_plot` (set by a click on a plot
  or its name) through `add_channel_from_list`; `add_channel` keeps "first plot with room"
  because MCP `select_channel` calls it. A card's Colour pick (`set_channel_colour`) moves
  the whole group to the slot and swaps with a slot in use, so two groups never share one.
- **Removal is index-shifting, in every tab.** `remove_file` calls `Tab::remap_after_file_removed`
  on **all** tabs (which calls `remove_other` for a closed compared log, and shifts `others`,
  `align` and `list_file`), and every removal of a selected channel goes through
  `Tab::remove_selected_channel`. A stale index renders another file's channel with no error.
- **Exports** use the tab range, slice each log in its own time and shift it, stroke it by
  `SeriesModel::log`, tag the legend with the letter and add one meta line per log (file and
  offset).
- **MCP/IPC:** `compare_logs` (4.1.0, `src/ipc/views.rs`) adds, removes and offsets a compared log
  through `add_compare_file` / `remove_compare_file` / `set_compare_offset` on the file's own tab;
  `get_state` lists each tab's compared logs. `get_cursor_values` reads every file through `record_at`.
  `deselect_all_channels` keeps the compared logs. Tests written for two logs use the
  `cfg(test)` helpers `Tab::compare_file`, `Tab::partner`, `set_b_offset` and `start_b_alignment`.

### Range Statistics Contract (src/range_stats.rs, src/ui/range_stats.rs)

Shift+drag on a plot (or *Range stats* beside the record counter) sets `Tab::stats_range`, and the
channel cards show Min / Mean / Max / Change for it. Design:
`docs/plans/2026-12-15-range-stats-and-formula-functions.md` (A1-A10).

- **Tab time, session-only.** Log B's samples are read at `t - offset_s`. Set it through
  `set_stats_range`, which orders and clamps the ends. `update_tab_time_range` clamps it again,
  and the assumed-time-unit switch drops it *before* that, because its ends are in the old unit.
- **The selection must not move the view.** `selecting_range` turns `allow_drag` off, and
  `note_plot_interaction` (the one place that marks a pan and pauses Follow, for both plot
  modes) skips while `range_drag` is set. *Select range* in the chart toolbar
  (`range_armed`) is a second way to start the same drag, without Shift. With Shift held a click
  clears the range and does not move the cursor. Escape does not clear it.
- **Full column, never the plotted points.** A column that is not one value per record, or has no
  finite sample in the range, shows an en dash, not 0.
- **Min and max are taken over converted samples, the mean over raw ones.** L/100km to mpg is a
  reciprocal: it swaps min and max, and a mean of mpg values is not the economy. The whole-log
  cards use the same code for that unit.

### Find by Condition (src/find.rs, src/ui/find.rs)

`Tab::find` holds a formula and the places (runs of records) where it is true. It uses
`evaluate_filter`, so the NaN rules of the Expression Filter Contract apply, and it searches log A
only. The result is stored as record numbers and **must be dropped when the formula or the time axis
changes** (`set_assumed_time_unit` does). Steps compare record numbers, not times, because some
logs (Emerald) repeat timestamps. A new search may stay where the cursor is; a step always moves.
The marks are joined below one pixel (`visible_spans`), so a noisy condition stays cheap to draw.
MCP `find_places` (4.1.0) runs the same `evaluate_filter` + `find::places` on any time range of a
file and never touches `Tab::find`.

### Markers Contract (src/markers.rs, src/ui/markers.rs)

Named points and ranges on a log, kept for the next time it opens. Design:
`docs/plans/2026-12-15-markers-and-notes.md` (M1-M11).

- **Found by content, not path.** `content_id` (size + FNV-1a 128 of both ends and 64 blocks between)
  names the file `{config_dir}/markers/<id>.json`. **Never change `content_id`**: every saved marker
  would be lost. A parser change does not touch it.
- **The record number is the position**, the time is the fallback. Times are stored as the parser read
  them (`parsed_time_scale` undoes an assumed-time-unit switch). `fit_to_log` uses the times only when
  the saved record count differs, and runs after every load **and every `refresh()`**.
- **All changes go through `UltraLogApp::change_markers`** (refresh, fit, change, sort, save). Markers
  are keyed in memory by content, not file index, so closing a file needs no remap.
- `JsonLibrary::header` keeps the other top-level fields of a library file and writes them back; a
  marker file has `log`, `log_id` and `records` there. An export is the same format, so any marker
  file can be imported. One from another log is placed by time, after the user agrees.
- **A failed save stays in memory** (`JsonLibrary::unsaved`): `refresh()` then keeps the list instead
  of reading the older file. `refresh()` also makes the library read-only when a newer UltraLog has
  written the file since it was loaded.
- eframe's auto-save (about 30 s) saves a note while it is typed, so Escape brings back the last
  saved text, not always the text from before the edit.
- The note field takes the focus **after** it is drawn, or the M that added the marker is typed into it.
- `UltraLogApp::default()` has no `markers_dir`, so tests never touch the user's markers.
- MCP `edit_marker` is refused while the GUI has that marker's note open (`marker_note_open`):
  the draft would overwrite it. *Mark all* and MCP `mark_places` share `mark_places`.
- Log B's markers show at `t + offset_s` with a `B` tag. *Add marker* always writes to log A.

### Starter Views and Same Scale Contract (src/starter_views.rs, src/same_scale.rs)

The empty chart and the Channels panel offer ready-made stacked views (Overview, Fuel, Boost,
Ignition and knock, Temperatures and pressures, Track). Design:
`docs/plans/2026-12-16-starter-views.md` (S1-S7, C1-C6, V1-V6).

- **A log the user opens starts on Overview (4.2.0).** `check_loading_complete` applies the
  Overview view to a new tab when `open_with` is `Overview`, the load's `LoadOrigin` is `Gui`
  and the log has that view; a load asked through MCP or as a compare log gets nothing (MCP
  callers set their own view, and a test asserts no channel is selected). One log: a toast
  with Undo, unless the tab changed between the apply and the end of the batch (its
  `tab_mark` is kept with the batch). Several in one batch: one toast and no Undo
  (`report_overview_batch`).
  `OpenWith` has `#[serde(other)]` on `Empty`, so a value from a newer build does not reset
  the settings file.
- **Views name roles, a view is applied as a plot layout.** `find_views` returns raw channel
  names; `apply_starter_view` builds a `PlotLayout` and calls `apply_plot_layout`, so log B,
  pairs and caps behave as for a saved layout. Views are not saved anywhere.
- **Only the best name (C2).** A role takes the top-scoring name that is not constant, never a
  weaker one: when the real channel is missing or still, the next name in the list was wrong in
  real logs (a calibration resistance as lambda). Health may take a weaker name, because it tests
  values; the two can differ. A lambda target needs a score above 40 (the word `target` alone
  matched throttle targets). Health picks count, an empty pick is "none".
- **Cache:** `StarterViewsState::views` by `load_id`, dropped by `refresh_health` (picks, field
  names), the time-unit switch and file removal. A new input to `find_views` must drop it too.
- **Same scale is the fix for a wrong order, not a style.** The chart scales each channel to its
  own range, which drew the Haltech target above the measured lambda in 34 % of records.
  `PlotArea::same_scale` (stacked) and `Tab::single_same_scale` (single mode, its own switch)
  turn on one range per **display** unit within a plot, converting each point first (AFR and λ
  meet in λ; a lambda channel without a usable unit is read by name, then values). The shared
  lambda range is cut to 0.6-1.6 λ and lines are clamped to the plot. Off, every point is as
  before. The chart (`plot_scales`) and the export (`export_scales`, grouped by plot because the
  export draws one chart) both call `same_scale::scales`; change one and you change both.
- **`plot_layouts.json` is version 2** (`LayoutPlot::same_scale`). Older builds read it
  read-only. Version 1 files still load.
- **Health's *Show in the Log Viewer*** puts a value and its target in a new plot with the
  switch on (stacked). When one of them is already in a plot, the other joins that plot and the
  switch goes on there (`add_channels_beside`), because two plots would give two ranges; only
  channels that share a display unit with another in that plot change scale
  (`show_range_in_log(.., same_scale)`).

### Pulls Contract (src/analysis/pulls.rs, src/vehicles.rs, src/ui/pulls.rs)

The seventh tool (`ActiveTool::Pulls`, Cmd+7): full-throttle pulls over RPM with estimated wheel
power. Design and differences: `docs/plans/2026-12-15-pull-finder-virtual-dyno.md`.

- **Power comes from RPM and one ratio per gear, never from the speed channel.** Real logs update
  speed far less often than RPM (2 Hz against 20 Hz in a Haltech dyno session). The ratio is the
  median of all steady pulls in that gear, or the car's own gear when within 8 %. Never fit a ratio
  per pull: power goes with its square, and two equal runs would differ.
- **Speed is late in many logs**, which reads as a ratio that is too low in low gears. `find_gears`
  finds one delay per log. Wheelspin can fit between two speed readings, so `before_jump` looks at
  RPM alone.
- **No guesses.** No car preset, no default drivetrain loss, a speed without a unit is not used, and
  a pull that slips or is shorter than two fitting windows gives no power. A wrong figure looks like
  a right one. The word *estimated* stays on the screen, in the exports and in MCP.
- **The fit is quadratic over a fixed RPM span**, the same for every pull. A straight line cuts the
  top off the curve. `edge` points (window cut by the end of the pull) are dashed.
- **State:** `PullsState::logs` is keyed by `load_id`; `forget` drops a log on close and on a
  time-unit switch. `pull_views` caches by the values of every input (cars, setups, ticks, smoothing),
  so a new input must join its key. Channels are mapped when a log is scanned, not on every frame.
  A pick refers to a car or gear by `id`, never by name, and to a pull by record, not by number.
- **Saving:** go through `change_pull_setup` / `change_vehicles`. While a mouse button is down they
  change memory only, and `settle_pull_changes` (once per frame) writes when it is up, so a dragged
  number is not saved on every frame.
- **Files:** cars in `vehicles.json`; the choices for a log in `pulls/<content id>.json`, found like
  markers but a separate file, because marker files are shared. `UltraLogApp::default()` has no
  `dir`, so tests never touch the user's files.
- **A scan ticks nothing.** `find_all_pulls` only scans; `settle_new_pulls` (called by the Pulls
  view and its Setup panel, never by MCP) shows a log's load problem and ticks the default pull
  the first time the view draws that log (`LogPulls::unseen`). An MCP read must not change the
  screen.
- **MCP setup (4.1.0):** `save_vehicle`, `delete_vehicle` and `set_pull_setup` go through
  `change_vehicles` / `change_pull_setup`, check every input before changing anything, and take a
  pull by number only at call time (stored as `GearPick` by record). Limits are the GUI's
  `number` ranges; change one and change both.
- **The setup card (4.2.0)** (`render_pull_setup_card`) is drawn above the plots while the first
  ticked pull has no power: one line each for the weight, the gear ratio and the speed unit, each
  with its fix. `PullView::cause` (`RatioCause`: `NoSpeed`, `NoUnit`, `NotSteady`) says why a ratio
  is missing; `no_power` turns it into the text. A car is **offered, never applied**: a car made
  for one log (`PullsState::last_car`) shows as *Use {car}* on the next log's row, and a log's car
  changes only on a click (`choose_pull_car`). The "no guesses" rule above covers this too.
- **The lower plot has a default channel** (`LogPulls::auto_channel`: boost, else lambda, from
  `starter_views::find_roles` at scan time). It is used until the user picks one
  (`PullsState::channel_picked`). *Show in the Log Viewer* and *Mark all* add it beside RPM.
  The plot has one axis, so the default is one kind for all ticked logs: when a ticked log has
  boost (`auto_boost`), a log with lambda only shows nothing there (`pull_channel_name`).
- **A number on the card or in the list must not remove its own field mid-drag**: the weight of
  a car without one is a draft until the pointer is up and the field has lost the focus, and the
  list's threshold control stays while a level is set by hand.
- **No pull found says what the scan saw** (`Found::top_throttle`, `Found::longest_rejected`,
  `pull_minimums`): the highest throttle and the longest run that was too short, with the
  threshold control beside it.
- **Section ids:** `pulls.advanced`, `pulls.weather`, `pulls.channels` (forced open while RPM or
  the speed unit is missing).
- **The export chart** uses `ChartModel::axes` (labelled value axis, X is not time) and `lower`. With
  both `None` the Log Viewer's sheet is drawn as before.

### Health Report Contract (src/analysis/health.rs, src/ui/health.rs)

The eighth tool (`ActiveTool::Health`, Cmd+8): checks that run on the loading thread after every parse
(`check_loaded`), with the result in `LoadedFile::health`. Design and differences:
`docs/plans/2026-12-15-log-health-report.md` (H1-H6, U1-U3, C1-C10).

- **Evidence, not a verdict.** A finding names its channel, limit, worst value and places. No text may
  say what is wrong with the engine. The file card line is the only sign: no toast, no window.
- **A check that did not run says why** (`Reason`), on the screen, in the copied text and in MCP.
  "Nothing found" may only list checks that ran.
- **Nothing is compared across a join or a gap**: use `Ctx::runs`, `Ctx::held` and `Ctx::rises`, which
  work per segment. 9 coolant jumps in the Haltech multi-log are all at joins.
- **Channels: by name, then the check's own test.** `name_candidates` does not look at values, unlike
  `suggest_mapping`, because a cranking log fails the usual RPM test. Short names go in
  `ChannelRole::exact_names`, never in a hint list (`ect` is inside "injector").
- **Counters** count rises only, with the engine in the state the check is about. Trigger errors at
  0 RPM and knock in the 2 s before a stop are not findings.
- **Limits are stored in °C, V, % and degrees** whatever the display units are, for all logs. A
  changed limit is applied by `settle_health_limits` when the mouse button is up.
- **A new check** needs: `Check` and `Kind` with ids, texts under `health.check` / `found` / `hint` in 15
  locales, and a run over `exampleLogs/` first. Every check of the draft gave false findings on
  real logs. `tests/integration/health_tests.rs` pins the real ones and the false ones.
- Picks per log are in `{config_dir}/health/<content id>.json`; `UltraLogApp::default()` has no `dir`.
- Call `refresh_health` after anything that changes a log's times or channels in place.
- **The hint is on screen** (4.2.0): *What this means* on a finding opens `health.hint.<kind>`
  under it (egui temp data by load_id and finding). *Change limit* is drawn only for a finding
  with a limit of the user's (`LimitRow::of`); it opens `health.limits` and marks the row for
  `FOCUS_S`. A new limit needs a `LimitRow`, its `health.limit_tip.<id>` and an arm in `of`.
  Section ids: `health.limits` (open by default), `health.channels` (closed; its summary counts
  the roles found, and the "did not run" hint opens it).
- MCP `get_health_report` takes `limits` and runs `health::run` with them without storing the
  report: `self.health.limits` is saved to `settings.json`, so no MCP setter may change it.
  `set_health_picks` goes through `change_health_setup`.

### Review Bar Contract (4.2.0, src/ui/review.rs)

After *Show in the Log Viewer* from Health or Pulls, a bar above the chart toolbar names the
finding, gives "3 of 31", steps to the next and previous place and goes back to the tool.

- **The bar holds no list.** `UltraLogApp::review` is a `Review` (source tool, `load_id`, title,
  finding index, place, count). A step calls `show_finding_in_log` / `show_pull_in_log` again,
  which set the bar themselves, so the view, range and channels are the tool's own. A new tool
  with a *Show in the Log Viewer* sets `review` in that function and adds its arm to
  `review_step`.
- **It is dropped when what it counts is made again:** `refresh_health` (Health), `rescan_pulls`
  (Pulls), file removal and the time-unit switch call `drop_review_of`. A finding index or a pull
  number from the report before would point at another place.
- **Shown only in the Log Viewer on that log's tab** (`review_shown`). Escape closes it when
  nothing plays (the Escape that stops playback does not) and nothing else takes the key: a
  floating window, an open popup, *Select range*, *Start range here*, an Align-at-cursor pick or a
  widget that had the focus in the frame before (`focus_last_frame`; egui gives up the focus on
  Escape before the key handler runs). *Back* switches to the log's tab and
  the source tool; Health then shows the place the user stopped at (`HealthState::place`).
- MCP never sets it: both setters are GUI actions.

### Plot Layout Contract (issue #124)

A saved plot layout (`src/layouts.rs`, applied by `UltraLogApp::apply_plot_layout` in
`src/app.rs`) records the Log Viewer's plot mode, plot areas (name, pixel height, collapsed) and
channels. Design: `docs/plans/2026-12-08-plot-layouts.md` (decisions D1-D8). UI: Channels panel
→ Log Viewer → *Plot layouts*.

- **Channels are stored by raw name, never by index.** A layout is applied to other logs.
  Resolution against the tab's own file (log A): exact name, then case-insensitive, then
  `pair_key` (normalized display name when field normalization is on) — the rule log compare
  uses. Do not store normalized names: the user may turn normalization off.
- **Its own file, not `UserSettings`.** `{config_dir}/plot_layouts.json`, written at once on every
  save or delete: a per-process temp file, `sync_all`, then a rename, so neither a crash nor a
  power loss truncates it. Since 3.7.0 the file handling (this rule and the next) is the generic
  `JsonLibrary<T>` in `src/json_library.rs`, shared with histogram templates;
  `PlotLayoutLibrary = JsonLibrary<PlotLayout>`. The format did not change: list key `layouts`,
  version 1. A new library kind implements `LibraryItem` and gets its own file and list key;
  never add a field to an existing library file, because an older build that saves it drops the
  unknown field.
- **Never write over layouts the app could not read.** A file that exists but does not read
  (I/O error, not UTF-8, bad JSON) is copied to `plot_layouts.json.bak` and the startup toast
  names the copy; if the copy fails too, `save` refuses. A leading UTF-8 BOM is accepted. A file
  with `version` above `CURRENT_VERSION` loads but `save` refuses, because serde would drop the
  newer fields. Save and delete call `refresh()` first, so a second running UltraLog's save is
  merged, not lost.
- **`UltraLogApp::default()` keeps the library in memory** (no path, `save` is a no-op); only
  `UltraLogApp::new` loads the file. Tests build the app through `default()`, so they never read
  or write the user's layouts. Keep it that way if the field moves.
- **Apply replaces the tab's view** through `Tab::remove_selected_channel` (so the track-map
  colour slot and plot indices stay right), rebuilds `plot_areas` with ids `0..n` and
  `next_plot_area_id = n`, and adds log channels through `insert_channel`, so log-B partners and
  the unit caps (R2) behave exactly as for a hand-picked channel. Log B stays chosen. Capture
  stores log-A channels only.
- **Computed channels** are stored with `computed: true` and resolve only to a computed channel
  already applied to that file (by template name). Applying a layout never creates one.
- No cache needs clearing on apply: the downsample, min/max and scatter caches key on file and
  channel index, which a layout does not change.

### Histogram Template Contract (issue #154)

A saved histogram template (`src/histogram_templates.rs`) records the Histogram setup so it can
be applied to the next log. Design: `docs/plans/2026-12-13-histogram-templates.md` (D1-D8). UI:
Setup → Histogram → *Histogram templates* (the same `saved_library_section` widget as
*Plot layouts*, in `src/ui/tool_properties_panel.rs`).

- **What it holds:** X, Y and Z by raw channel name (with the `computed` flag, plot layouts D3),
  cell mode, grid preset and custom columns/rows, X and Y Data Range (raw channel units, as
  `HistogramConfig` stores them), minimum hits, sample filters (channel by name, min, max,
  enabled) and the formula filter (text and enabled).
- **The pasted table is never in a template** (D4): not the table, its operation, the comparison
  view, *Table axes* or the Y unit map. Apply keeps whatever is pasted. The table is the user's
  tune; a template that restored an old one would compare the log with the wrong table.
- **Resolution** is the plot-layout rule (`resolve_layout_channel` / `resolve_layout_computed`):
  exact, case-insensitive, then `pair_key`, against the tab's own file. An axis that does not
  resolve is left empty, a filter that does not resolve is dropped, and the toast names them.
  A Data Range that is not finite with min < max is not applied.
- **Apply writes every field above and clears the selected cell.** When Y changes and a table is
  pasted it calls `resuggest_y_unit_map`, as a Y pick does. No cache is cleared:
  `HistogramCacheKey` holds every binning input.
- **`histogram_templates.json`, through `JsonLibrary`** (list key `templates`, version 1), never a
  field of `plot_layouts.json` or `UserSettings`. `HistogramMode` (`average_z`, `hit_count`) and
  `HistogramGridSize` (`"16"`, `"32"`, `"64"`) serialize by those names; renaming a variant or its
  `serde` name breaks every saved file. A **new variant needs a format version bump**: an older
  build cannot parse an unknown enum value, fails the whole file and backs it up, while a higher
  `version` makes it load read-only instead. Capture saves only finite ranges and filter bounds
  (serde_json writes infinity as `null`, which then fails to load).
- In memory under `UltraLogApp::default()`, like plot layouts; only `new` loads the file.
- Save needs X and Y. Stored by name, so `remap_selections_after_computed_removed` does not touch
  templates.

### Pasted Table Contract (src/analysis/tables/paste.rs, src/ui/histogram.rs)

A table pasted into the Histogram (and, from 3.6.0, the Fuel Correction tool) is copied back
into ECU software, so it is parsed strictly. Design: `docs/plans/2026-12-12-fuel-correction.md`
(PR A, decision D1).

- **Refuse, never half-read.** `parse_table` errors on a ragged row, a non-numeric cell, a table
  without axes (first row and first column must be breakpoints; the corner cell empty or text,
  or the axis row one cell short), an axis not strictly ascending or descending, mixed `.` and
  `,` decimal marks, more than `MAX_BINS_PER_AXIS` breakpoints, or an axis that may use a
  thousands separator (`1,000` / `2.500`, no value using the mark: read as decimals it is 1, 2, 3
  and every sample clamps into the last cell). The old parser dropped bad
  cells (shifting the row left), read `0,95` as 95, and sorted a descending axis without
  reversing its rows.
- **The pasted layout is kept.** `PastedGrid::render` writes the axis text, corner, separators,
  decimal mark, unchanged cells' text, row order and line ending as pasted (a changed cell gets
  the table's largest decimal places, so `100` beside `99.5` is not rounded to whole numbers);
  `render(|_, _, v| v)` gives back the pasted text byte for byte (pinned by tests). Indices into
  a `PastedGrid` from outside are ascending bin indices; `pasted_index` maps them.
- **Breakpoint axes (D1):** `AxisSpec::from_breakpoints` centres one cell on each breakpoint
  (inner edges at midpoints) and sets `open_ends`, so data beyond the outer breakpoints counts
  toward the outer cells, as the ECU clamps its lookup. `AxisSpec::label_value` labels a bin by
  its breakpoint.
- **Gauge vs absolute pressure.** UltraLog shows Haltech `Manifold Pressure` as gauge kPa, while
  an ECU table axis may be absolute. `HistogramConfig::y_unit_map` (`AxisUnitMap`) maps the
  pasted Y breakpoints into the log's unit; a paste suggests a map when the breakpoints are all
  ≥ 0 and the channel's median is < 0 (or the reverse), and the controls warn when more than
  30 % of the log is outside either pasted axis (`fraction_outside`). A map is suggested only
  when it plainly improves coverage, so RPM rows (load across the top) never get one, and it is
  re-suggested on *Swap axes* and on a new Y channel.
- **Cell to Find (4.2.0, `src/ui/tool_starters.rs`).** A selected Histogram or Scatter Plot
  cell shows its X and Y ranges with units and *Show in log*: `cell_condition` builds a Find
  formula from `CellSide`s (the outer cell of a breakpoint axis or of an Auto range has one
  side only; the last cell of a custom range includes its upper edge; numbers are written
  in their shortest exact form, because a rounded edge lost the samples at a channel's
  minimum or maximum), and `show_cell_in_log` puts it in the
  tab's Find, switches to the Log Viewer and steps to the first place. A Find formula sees
  only the log's own channels, so the button is disabled with the reason for a computed
  channel. The formula it replaces goes to the undo slot (`UndoSnapshot::FindFormula`,
  marked by the tab's formula text). A Histogram cell's formula also holds the enabled
  sample filters (`histogram_filter_conditions`, inclusive limits as `bin_histogram` tests
  them; a filter on a computed channel disables the button with the reason) and the formula
  filter in brackets when it is on and valid (`histogram_cell_formula`, made on the click
  because it evaluates the filter). In Average Z mode a record with no Z is in no cell, so
  `Z == Z` joins the condition; a computed Z with a non-finite value (a lap channel)
  disables the button. `find_counts_the_records_a_histogram_cell_counted` compares the
  Find count with every cell's hit count. A new input of `bin_histogram` that drops records
  must join it, or *Show in log* shows places the cell did not count. One known difference:
  a formula filter whose value is infinite (`1 / RPM` at 0 RPM) drops the record in the
  view and keeps it in Find.
- **Starter buttons (4.2.0).** With no axes picked the Histogram and the Scatter Plot offer
  setups from `tool_roles` (RPM, MAP, lambda, ignition, found by `starter_views::find_roles`
  and kept in `StarterViewsState::roles`, dropped by `forget`). A button is drawn only when
  its channels resolve.
- **Comparison view.** The operation is one line, *Result = Histogram (op) Table*. A table
  from the tune's target sets Subtract. The three panels share one hover: the same cell is
  ringed in each and one box gives its three values (`mini_plot_rect` is the geometry of a
  panel; the draw and the hover both use it).
- **A sample filter's Min and Max start from the channel's own range**, and any filter
  change clears the selected cell. Data Range and filter fields show the channel's unit.
- **One binning path.** `UltraLogApp::histogram_bins` (axes from `histogram_axes`, filters,
  custom ranges) feeds the view's cache, both clipboard copies and the export sheet. It calls
  `histogram_bins_for(file, config, keep)`, which MCP `get_histogram` also calls with a temporary
  config; there an invalid formula is an error, in the view it filters nothing. On
  breakpoint axes the pasted table needs no resampling, and *Copy result* writes the pasted
  layout with a cell without log data (or under the minimum-hits filter) keeping its pasted
  value. The comparison view shows the same result the copy writes. A cell without log data, or
  a division by a zero cell, never has a result: it used to count as 0, so × and ÷ wrote 0 into
  the copied table.

### Knock Map Contract (src/analysis/tables/knock_map.rs)

The ninth tool (`ActiveTool::KnockMap`, Cmd+9) and the fourth table generator
(`GeneratorKind::KnockMap`). Design: `docs/plans/2026-12-16-knock-map.md` (K1-K6).

- **Events, not samples.** A counter rise is one event (its value is the rise; a fall is a reset).
  Without a counter, a run of retard above the threshold is one event at its peak. With both, the
  counter decides and the retard gives the worst value in the window after the event.
- **A family of channels is one channel.** The mapped name and every channel with the same name
  apart from its digits and the same unit (`Cyl1..6 Timing Cor`) are read together: rises summed,
  worst cylinder. The suggestion for MHD is `Cyl1 Timing Cor`, which never moves; the family is
  what finds the knock on cylinders 2-6.
- **Cells aggregate by `MeasureSpec::aggregate`**: `knocks` sums, `worst_retard` takes the maximum
  (`binning::Aggregate`, `TableGrid::build_with`). A sum or maximum has no spread: any non-empty
  cell is High, the confidence legend and *exclude low* are hidden, and the inspector, tooltip and
  export meta say events, not median / MAD / confidence. `CellStats::median` holds the cell value
  for every aggregate. A new measure with another key is a median, as before.
- **Not while starting or stopping** (`RejectReason::NotRunning`): the DynamicEFI example counts
  2,502 while it stalls, and all of it is rejected.
- **Per recording, masked.** The knock channels go through `mask_invalid` like RPM and load (a
  sentinel once read as 2,147,483,617° of retard). Rises, retard runs, the retard window and the
  start / stop test never cross a recording join or a time gap (`health::cut_at_gaps`, as the
  Health report cuts). A recording that begins with the engine running has no start in it, so a
  log that begins mid-pull keeps its first second. A retard adding timing counts as 0.
- `KnockRetard` vetoes `long term`: Haltech's `Knock Control Bank 1 Long Term Trim` is the learned
  trim, not the knock the ECU reacts to now.

### Lap Timing Contract (src/lap_timing.rs, src/ui/laps.rs)

Laps on a start/finish line, sector times and the delta to a reference lap. Design:
`docs/plans/2026-12-16-lap-delta-and-sectors.md` (D1-D10). No fixture has a real track session
(the AiM parser does not read GPS), so the core is pinned on synthetic circuits with known times.

- **Fixes, not samples.** A fix is the first record of each new position; crossings, distance and
  the delta use fixes only. Nothing crosses a recording join or a time gap: the track's runs are
  `health::cut_at_gaps` segments, and a lap never spans two runs.
- **A crossing counts** in the line's direction, at most 60° off its normal (the other leg of a
  figure eight), 20 s and 300 m after the last one of the run. Its time is a cubic Hermite in the
  speeds of the two fixes (from neighbouring fixes, not a speed channel, whose unit is not
  trusted), limited to keep the curve monotone. Measured: within 10 ms at 10 Hz, 0.1 s at 1 Hz.
- **The automatic line** goes where the car first comes back, moving over 20 km/h, in the same
  direction (45°), 20 s and 300 m later (segment grid, linear in the fixes). It is refused when no
  lap is a circuit lap: every lap stopped (a queue) or driven out and back (`doubles_back`, a hill
  climb's return road). The circle gate (`laps::detect_laps`) stays only as the Track Map's lap
  list when there is no line. The line is not the real start/finish line, and the UI and MCP say so.
- **Delta by place, not distance.** A fix is projected onto the reference lap's segments, forward
  only within 150 m; over 30 m off the path the delta is `NaN` until it is back within 15 m, found
  by a whole-path search in the same direction. At the closing line it is exactly the lap time
  difference.
- **Lap channels are `ComputedSource::Lap`** (`Lap delta`, `Lap distance`, `Lap number`; fixed
  English names, plot layouts and MCP find them by name). They are **re-made in place** (same
  index) and every channel-indexed cache is cleared then; never remove and add them, which would
  drop them from their plots. They are `NaN` outside full laps, which the chart, stats, bins and
  exports skip (the NaN commit before this feature). Formulas, Find and filters do not see them
  (they bind only the log's own channels). *Hide delta* and MCP `delete_computed_channel` remove all
  three through `remove_file_computed_channel`, which also fixes every tab's selection.
- **State per log, keyed by `load_id`** (`LapsState::logs`): line, splits, sectors, table,
  reference. File removal forgets it; the time-unit switch (`laps_times_changed`) rebuilds the
  track and laps but keeps the line, splits and reference, and re-makes the lap channels.
- **Log B as reference** is projected into log A's frame on log A's line (D8), so the offset of
  log B does not matter. Its laps are worked out only while the reference list is open.
- **Saved tracks** (`tracks.json`, `JsonLibrary<SavedTrack>`, list key `tracks`, version 1): name,
  line, splits, the best lap's path every 10 m. A log is offered a track when 80 % of its fixes are
  within 20 m of the path, never by the line alone (layouts share a line). Never applied silently;
  moving a line changes the log at once and the saved track only on *Save track*.
  The name typed for *Save track* is per log (`LogLaps::save_name`); until 4.2.0 it was one field
  for the app, so a name typed on one circuit replaced that track from a log of another. A name
  in use is a *Replace "X"* `confirm_button` (two clicks); `save_track(.., replace)` is true
  only from that second click, so a name another UltraLog saved meanwhile is refused too. The Laps window lists the saved tracks
  with Rename and Delete (`rename_saved_track` never replaces another track;
  `delete_saved_track` leaves a log's line in place and clears its track name).
- **Lap overlay** (`ui::lap_overlay`, Q2): two full laps of the same log, both traced
  (`lap_timing::lap_trace`) against the *second* lap's path, so X is distance along that lap and
  the two meet by place. It reads a log channel (by index, converted through `unit_preferences`),
  not log B and not computed channels. The traces are cached on load_id, channel, lap numbers and
  the laps' start and end times; anything else that changes a log channel's values in place must
  clear `LapsState::overlay`. A click puts the cursor on the first lap's record at that distance.
- **MCP (4.1.0):** `set_lap_line`, `set_lap_sectors`, `set_reference_lap`, `show_lap_delta`,
  `save_track` and `get_lap_overlay` call the GUI's own setters (`set_lap_gate`, `set_lap_split`,
  `save_track_as`, ...). `get_lap_overlay` calls `lap_trace` itself and never writes
  `LapsState::overlay`. MCP `save_track` refuses a log with no full lap, where the GUI keeps the
  path already saved under the name.
- **A moved line marks the saved track "modified"** (`LogLaps::modified_track`, 4.2.0):
  `set_lap_gate` / `set_lap_split` take `saved_track` as before and keep its name there, and the
  Laps window shows the name with a warning badge until *Save track*, *Use* of a saved track or
  the automatic line clears it. Rename and delete of a track update it like `saved_track`.
- **Overlay default:** the last lap against the reference; when the last lap *is* the reference
  (the best lap), against the fastest other lap, never a lap against itself.
- **`show_lap_on_map`** switches to the log's tab and the Log Viewer and shows the data panel
  (it also takes `track_map` out of `hidden_widgets`). The lap goes in
  `TrackMapState::pending_lap` too: the map's first draw builds its track and laps and resets
  `selected_lap`, and takes the pending lap after that.
- `set_lap_sectors` (GUI and MCP) marks a saved track modified as a moved split does.
- **Map lines**: drawn from degrees through `TrackProjection::project_deg` (both local and
  Mercator), dragged by their handle (a drag elsewhere pans), and placed on release square to the
  track at the nearest point (`Track::gate_near`).

### Frequency View Contract (src/analysis/spectrum.rs, src/ui/spectrum.rs)

The *Frequency* button in the range bar opens a window with the amplitude spectrum of one selected
channel over the selected range. Design: `docs/plans/2026-12-16-frequency-view.md` (F1-F8, Q1-Q6).

- **A range is required.** The visible range changes on every pan and during tracked playback,
  which would mean a transform per frame.
- **Refused, never drawn wrong:** a range across a recording join, a time gap (the
  `health::cut_at_gaps` rule) or a filled stretch of the channel; fewer than 64 or more than 2^18
  grid points; a constant channel. A join can step a value with no time gap, and the step puts
  energy across the whole spectrum.
- **Order of work:** finite samples, ties averaged (Emerald), the update interval on these raw
  samples (`effective_update_interval`; after resampling every value differs), conversion, linear
  resampling at the median step, linear detrend, Hann, padding to 4× (next power of two),
  amplitude `2|X|/Σw`. Peaks: above 4 × the median of the band above 2/T and 5 % of the largest (Hann sidelobes are 2.7 %), at least 1.5 resolutions
  apart, never in the held band, parabolic on log magnitude. Fewer than 64 finite samples is refused.
- **Held values:** above half the estimated update rate the spectrum is greyed with a note, not
  hidden: the estimate counts value changes, so a coarse channel reads slower than it updates.
  The window always warns that a peak can be an alias (no anti-alias filter in a logger).
- **Units:** an affine display unit converts each sample; a reciprocal one (L/100km to mpg) keeps
  the log's unit, because its amplitude would depend on the level (`spectrum::is_affine`).
- **Cache:** one spectrum, keyed on load_id, file, channel, the range in the file's own time
  (offset folded in) and the unit. Channel indices shift, so `SpectrumState::clear` is called
  beside **every** `downsample_cache.clear()`. A new clear site must call both.
- Not in exports. MCP `get_spectrum` (4.1.0) calls the same `spectrum_for` in file time and the
  log's own unit, with `Refusal::id`; a channel not one value per record is refused there and in
  the window. *Copy* gives every bin at the unpadded spacing (1/T) as TSV. The window's channel pick is indices too and is dropped by `clear`.

### Tune File Contract (src/tune.rs, src/ui/tune.rs)

A TunerStudio tune gives the table tools their table without a paste. Design:
`docs/plans/2026-12-16-open-a-tune-file.md` (T1-T9, Q1-Q7).

- **The tune in the log comes first.** TunerStudio writes the whole `<msq>` into an MLG v2 info
  block; `Speeduino::parse_binary` reads it into `SpeeduinoMeta::tune`. It is the tune the ECU ran
  for every record. `LoadedFile::tune()` returns an opened `.msq` (`opened_tune`) before it. The
  Speeduino 2025 MLG and both rusEFI MLGs in `exampleLogs` carry one; `speeduino.mlg` does not.
- **Tables by constant name, never the `.ini`.** `specs()` lists fuel, target and ignition tables
  with their RPM and load axes for Speeduino, rusEFI and MegaSquirt; a name that is missing or
  whose size does not fit its axes leaves the table out. No other constant is guessed at. The base
  `.msq` in `not-a-log` says `Speeduino+202207` but has MegaSquirt names, so the family is the
  signature's only when its fuel table resolves.
- **A table goes through `parse_table`.** `Tune::table_text` writes it as TunerStudio shows it
  (RPM across, highest load first, numbers to the constant's `digits`; `.msq` row 0 is the lowest
  load), and `Tune::grid` parses that like a paste, so every paste check holds.
  `PastedGrid::tune_table` names the source. A copy of a tune table is values only
  (`render_values`, `corrected_table_as`), as TunerStudio's table editor pastes; *Copy with axes*
  stays. Q2 (what TunerStudio pastes) is not confirmed in TunerStudio yet.
- **The load is the tune's, and a mismatch is refused** (`TableLoad`, `ui::tune::load_refusal`):
  Speeduino `algorithm` / `ignAlgorithm`, rusEFI `fuelAlgorithm` and the `*OverrideMode`s,
  MegaSquirt `algorithm` / `IgnAlgorithm` (a second algorithm is a blend, `afrload` must be the
  primary load). Fuel Correction's MAP role also drives its gates, so it is never remapped to a
  fuel-load channel. The Speeduino 2025 tune has its ignition table over TPS.
- **Units are not trusted.** rusEFI writes `lambdaTable` in `afr`, axes can have no unit or the
  wrong one. An AFR target is offered a second time as λ through `Tune::stoich`: the tune's
  `stoich`, but always 14.7 for rusEFI, whose `lambdaTable` AFR is at 14.7 whatever
  `stoichRatioPrimary` says (12.5 in `rusefilog.mlg` would read its boost targets as λ 1.15).
- **A tune file starts with XML** (`looks_like_tune`). Never test for `<msq` alone: an MLG log
  with 42 fields or fewer has its embedded `<msq>` inside the first 4 KB.
- **Read only, session only.** Nothing writes a tune; nothing saves which one was opened. MCP
  `attach_tune` goes through `attach_tune_from`, the same read and checks as File → Open tune;
  `get_tune` / `get_tune_table` read `LoadedFile::tune()`.
  Closing the log drops it. A histogram template never names a tune table.
- **A dropped `.msq` never reaches the log loader**: `is_tune_file` (first 4 KB) splits it off in
  `accept_dropped_files`, so it fires no `file_load_failed`. Dropped with a log it waits in
  `pending_tunes` (one entry per log and tune pair) for that log's path only (attached at once
  when that log is already open), and is attached after the load toast so its own toast is seen.
  A tune dropped by itself while a log loads waits for the newest log dropped, not the tab in
  front. Several tunes in one drop (4.2.0): a tune goes to the log with the same file stem
  (case ignored, one tune per log per drop), looked for among the drop's logs (the tune's
  own folder first), then the logs that load or wait, then the open ones. Exactly one tune
  with no such log follows the old rule (the first log of the drop without a tune; alone,
  the loading log or the tab in front). Two or more are never guessed: they are named in a
  warning toast (`toast.tunes_not_attached`), shown at the end of the load batch
  (`report_tunes_not_attached`, beside `report_overview_batch`) so the load toasts do not
  push it out. A wrong tune is not a visible fault, so the attach toast names the tune
  file. A dropped log is never thrown
  away: until 4.2.0 a drop during a load, or within a short time of the last one, was ignored
  with no message. Files go into the load queue, and `start_loading_file`
  skips only a path that is loading now. `load_file_sync` and `identify_non_log` still refuse it as a log.
- Fuel Correction keeps the tune table's values (`FuelPaste::tune_values`); a run on a log whose
  tune holds a different table gets a warning (T6).

### Fuel Correction Contract (src/analysis/tables/fuel_correction.rs)

The third table generator (`ActiveTool::FuelCorrection`, Cmd+6) suggests the fuel change per
cell that would have put measured lambda on target. Design:
`docs/plans/2026-12-12-fuel-correction.md` section 4 (PR B). It shares the table-generator
framework above (`TableAnalyzer`, accumulator, inspector, export).

- **Formula.** Per kept sample, `(λm(t + d) / λt(t)) × (1 + s·stft) × (1 + s·ltft)`, as a
  percent change. `d` is the session Lambda Delay cell when it is Medium/High, else
  `750 000 / rpm` ms clamped to 80-600 ms. Exact for tables whose delivered fuel is
  proportional to the value (VE, effective pulse width). **No target channel, no correction**:
  the correction measures are `NaN` and the report says so (a fixed target would read every rich
  boost cell as too rich).
- **Trim scale is detected, never guessed from the median.** Unit, then the p1-p99 range:
  percent-of-base (60-150, Speeduino `Gego`), percent (unit `%`, or a range crossing 0 within
  ±50), multiplier (0.6-1.5, median 0.8-1.2). Anything else is not folded and the report says
  why. A mapped channel whose name contains `total` (rusEFI `Fuel: Total correction`) is never
  folded: it multiplies in CLT/IAT corrections that stay applied after the table changes. An
  unmapped or `NaN` trim is 0 (`f64::max(NaN, x)` is `x`; a clamp on the raw value once turned
  "no trim" into −90 %). The clamp is on each multiplier *after* the sign (`1 + s·d ≥ 0.1`), so
  a large trim read with the other sign can never zero or flip the correction.
- **Trim sign: the controller's direction first.** Pearson r between the raw trim and
  `λm/λt − 1` over kept samples with a non-zero trim (at least 200); |r| ≥ 0.1 decides
  (`r > 0` = positive adds fuel). Only then the sign with the lower relative within-cell spread,
  and only by a 20 % margin; else positive adds fuel with a note. The spread test alone picked
  the wrong sign on the Haltech multi-log fixture, whose STFT sits pegged at −10 % in rich
  cells; the correlation there is r = +0.34 over 48k samples (Haltech: positive adds fuel). The
  user can override both scale and sign in the parameters.
- **Gates per sample, each with a hold-off** (`RunReport::sample_rejects` counts them by
  reason, shown as "22 % of running samples used; rejected: 61 % unsteady, ..."): engine running
  < 20 s, coolant < 70 °C (converted from the channel unit first: Haltech stores Kelvin, so a
  raw compare never fired on a cold engine), clutch, fuel cut (+1 s), limiter/launch cut (+0.5 s), ECU AE (+0.3 s;
  off when the mapped channel is a `derivative`; a channel idling at 90-110 is a Speeduino-style
  percentage; `prefer_channels` maps Haltech's `Transient Throttle Fuel Peak Synchronous Output`
  over the shared suggestion's `Transient Throttle Load Derivative`, in the UI and the tests), gear shift, TPS / MAP / target rate (+0.3 s), pulse width under 15 % of its
  running median, lambda invalid (outside 0.6-1.35), stale (no update for 2 × its interval) or
  flat for 2 s (sensor not ready), out of axis. MAP rate is relative to absolute MAP; a log whose
  MAP p5 is below −5 % of an atmosphere is gauge (Haltech) and gets one atmosphere added, in the
  channel's unit (kPa, psi or bar). The session Lambda Delay cell is looked up with that table's
  own load (its Y axis label, MAP or TPS), not this tool's.
- **Visits, not samples.** A visit is a run of consecutive kept samples in one cell; under
  0.3 s or 3 lambda updates it is a `TooShort` event. Each visit is one `TableEvent` whose values
  are medians over the visit, so one long cruise is one vote. On breakpoint (pasted) axes, data
  beyond the outer breakpoints clamps into the outer cells, so idle below the lowest RPM
  breakpoint counts toward the first column, as the ECU's lookup does.
- **Absolute confidence** (`binning::AbsoluteRule`, applied by `TableAccumulator::grid` to every
  measure from the correction measure and the dwell measure): Low under 3 visits, 2 s dwell or
  MAD over 3 %; High at 6 visits, 5 s and MAD ≤ 1.5 %; Medium between. A cell with no primary
  value (no target, so no correction) keeps the measure's own tier, so measured lambda never
  shows data under Empty. A new generator can opt in through `ConfidenceRule::absolute`.
- **Lean-out protection never clamps, it keeps.** `cell_flags`: |correction| > 15 %, removing
  fuel at a target richer than 0.90 λ, injector duty > 85 %, or fuel pressure more than 5 % below
  expected in any visit. A flagged, Low or empty cell keeps its pasted value in *Copy corrected
  table* unless *Include flagged cells* is on; Low and empty cells always keep it. Values are
  shown unclamped with a ⚠ on the heatmap and the reasons in the inspector. *Copy correction*
  obeys the same two controls (`fc::correction_tsv(.., ApplyOptions)`, 4.2.0): the multiplier is
  `1 + fraction × correction`, and a flagged cell is `1.000` unless *Include flagged cells* is
  on. Until 4.2.0 it ignored both, so a pasted multiplier table leaned out the cells the tool
  had flagged. The toast gives the count of flagged cells kept at 1.00.
- **The pasted fuel table is the axes.** *Paste fuel table* parses strictly (Pasted Table
  Contract), guesses the layout (`guess_load_across_top`: rows reach 2000+ and columns stay
  under 1000) and suggests the load-axis `AxisUnitMap` from the mapped load channel, again on a
  layout change, a MAP/TPS switch, a new load channel or a new file (`resuggest_fuel_load_map`;
  a stale gauge map on a TPS axis clamped every sample into one row); the run
  bins on the breakpoints. *Copy corrected table* renders through `PastedGrid::render`, so the
  copy is in the pasted layout, and refuses when the accumulator's axes no longer equal the
  pasted ones (a new paste, a layout or unit change) instead of resampling. *Copy correction*
  writes multipliers (1.05 = +5 %), highest load first. The fuel paste is session-only, on
  `TableGeneratorState::fuel`.
- **Role suggestions.** `LongTermTrim` vetoes `knock`, `ignition`, `spark`, `timing` and
  `correcting`: Haltech logs `Knock Control Bank 1 Long Term Trim` (ignition) and no fuel LTFT,
  and rusEFI `LTFT correcting` is a 0/1 flag. `tests/integration/fuel_correction_tests.rs`
  prints the mapping, the rejection breakdown and the table for the Haltech fixtures and the MLG
  fixtures (`--nocapture`); the MLG fixtures have no usable wideband (`Lambda` reads 0, or RPM
  never leaves 0), so they only prove the gates refuse cleanly.

### Expression Filter Contract (src/expression/filter.rs, src/ui/expression_filter.rs)

A formula read as a condition (3.6.0, PR D of the fuel-correction design, section 6): a record is
kept when the formula is non-zero. One editor (`ui::expression_filter::editor`) serves the
Histogram (`HistogramConfig::expression_filter`) and Fuel Correction
(`TableGeneratorState::fuel_filter`); both are session-only.

- **`evaluate_filter` is the one evaluator.** It validates, binds the log's own channels (computed
  channels are not visible to a formula), supplies statistics when `_mean_X` etc. are used, and
  refuses a result that is not one value per record. A NaN or infinite value is 0 (dropped), and
  the engine's NaN rules make a missing reading fail `x` and `!x` alike.
- **An error means different things per tool, on purpose.** Histogram: an invalid formula filters
  nothing and its error shows in red under the field, so the view never goes blank while typing.
  Fuel Correction: an invalid formula **blocks the run** (error and toast), because a table the
  user believes is filtered must not be built unfiltered.
- **Histogram:** the mask is ANDed with the range `sample_filters` inside `bin_histogram` (`keep`),
  so the view, both clipboard copies and the export agree; `HistogramCacheKey::expression` holds
  the active formula; the export meta names a valid filter. It stores channel names, not
  indices, so `remap_selections_after_computed_removed` does not touch it.
- **Fuel Correction:** the mask reaches the generator as `GeneratorContext::keep`; a sample it
  drops is `RejectReason::Filtered`, checked first, after the hold-off state updates (so a
  filtered fuel cut still holds off the samples after it). It ends a visit like any reject.
  Events already in the accumulator keep the filter they were run with; `RunReport::filter`
  records it, a run whose filter differs from a log already in the table gets a "mixes formula
  filters" warning, and the table export names every filter used. `analyze` refuses a mask that
  is not one entry per record.
- **Presets** (`filter::presets`) appear only when their channel resolves: throttle, fuel cut and
  coolant through `suggest_mapping`; the coolant threshold (70 °C) is written in the channel's own
  unit (Haltech Kelvin gives `> 343.15`). Haltech `O2 Control State` is a bitmask of the reasons
  closed loop is inhibited, so `== 0` is closed loop active: on the 224k-row multi-log the STFT
  is non-zero in 99 % of state-0 samples and exactly 0 at every other state. Presets are built
  once per load when their menu first opens and kept in egui temp memory keyed on `load_id`
  (the popup body runs every frame it is open, and the suggestion copies and sorts columns).
  `channel_ref` quotes a reserved name (a channel called `e` would read the constant) and
  leaves out a name with a `"`, which no formula can reference.
- **Histogram mask length:** the mask is per record; `bin_histogram` refuses it only when it is
  shorter than X, so a short analysis-derived X/Y/Z still bins. The export names the filter on
  the same condition the bins applied it (`histogram_filter_mask`).
- `get_shifted_value` clamps at the log edges, so `TPS@-0.2s` reads the first sample for the
  first 0.2 s; harmless for a filter.

### Failed-Load Analytics Contract (src/analytics.rs)

`file_load_failed` fires from the loader thread (`start_loading_file`) whenever
`load_file_sync` returns an error, so the formats people try and fail to open can be counted.
It sends exactly three properties beside the common ones: `extension` (lowercase, `[a-z0-9_-]`,
at most 12 characters, else `other`; `none` if absent), `magic_hex` (the first 8 bytes as hex
for a binary file; `text`, `utf16-text` or `empty` otherwise, because the first bytes of a text
file are the user's own data, see `magic_summary`) and `file_size_kb`. Never the path, the file name, the error message or more content.
`failed_load_payload_has_no_path_or_name` pins the key set; adding a property means changing that
test on purpose. UltraLog has no analytics opt-out setting; every event, this one included, is
sent unconditionally. Unit tests send nothing: `capture_event` returns at once under
`cfg!(test)`, because tests drive the real load, channel and update-check paths.

### Auto-Update Archive Contract (src/updater.rs, .github/workflows/release.yml)

The in-app updater downloads the release asset named by `Platform::asset_name`
(`ultralog-windows.zip`, `ultralog-linux.tar.gz`, `ultralog-macos-{intel,arm64}.dmg`) and, on
Windows and Linux, extracts it and swaps the binary through a helper script. Two files must agree:

- **Asset names are fixed.** Every installed copy matches them by exact name; renaming an asset
  breaks auto-update for all of them.
- **The binary inside the archive is `ultralog.exe` on Windows (since 3.1.1) and
  `ultralog-linux` on Linux.** Up to 3.1.0 the zip held `ultralog-windows.exe`, while the updater
  looked for `ultralog.exe` / `ultralog`, so auto-install on Windows and Linux always failed with
  "Could not find ...". The updater now accepts the old and new names (`update_binary_names`, exact
  match, case-insensitive on Windows).
- **What that means for installs at 3.1.0 or older (old updater code):**
  - Windows: it now finds `ultralog.exe`. Its script waits by image name `ultralog.exe`, which
    never matches an app run as `ultralog-windows.exe`, so it copies once after `timeout /t 1`
    with no retry. That works if the app has exited by then; else "Update failed!" in a minimized
    window, and the user installs by hand once.
  - Linux: the Linux inner name stays `ultralog-linux` **on purpose**. Renaming it to `ultralog`
    would let the old updater find it, but its `pgrep -x ultralog` wait does not match
    `ultralog-linux`, so it copies onto the running binary (ETXTBSY), reports success (it tests
    the `chmod` status) and relaunches the old version: a silent update loop. Keeping the name
    keeps the old, clear "Could not find" error. Linux users at 3.1.0 or older install 3.1.1 by
    hand once; say so in the release notes.
- **The helper scripts wait for the app's PID, never an image name.** Users run the binary under
  the name they extracted or renamed (`ultralog-windows.exe`, `ultralog-linux`, ...), and the
  script copies onto `current_exe`, so that name is kept. The Windows wait gives up after 60 s
  (a reused PID); the copy then retries 10 times, about 9 s, for a file Windows still holds.
- **Paths never go into script text.** Windows gets them in `ULTRALOG_UPDATE_NEW_EXE` /
  `ULTRALOG_UPDATE_TARGET_EXE` (cmd.exe reads a batch file in the OEM code page, so a UTF-8
  `C:\Users\José\...` would break, and `%` would expand); Linux gets them as `$1` / `$2`.
- **Linux swaps atomically** (copy to `TARGET.new`, then `mv`) and relaunches the app whether or
  not the swap worked. The swap needs write access to the binary's directory (`/usr/local/bin`
  installs update by hand).
- macOS opens the DMG for a manual drag-install; there is nothing to extract.
- `install_windows` / `install_linux` are behind `#[cfg]` and CI lints on Linux only, so the
  Windows path is first compiled by the release workflow. The name matching and the script text
  are pure functions with tests (`updater::tests`) that run on every host; on Unix one test runs
  the real Linux script against a fake app.
- Known gap: extraction uses the fixed `{temp}/ultralog-update` directory, which another user on a
  shared Linux host could create first. A unique temp directory would close it.

**Linux glibc floor (issue #113):** a Linux binary needs the glibc of the image that built it.
3.1.1 was built on `ubuntu-latest` after it moved to 26.04, needed `atan2f@GLIBC_2.43`, and would
not start on Ubuntu 24.04 or older. Since 3.2.0 `build-linux` in `release.yml` is pinned to
`ubuntu-24.04` (floor glibc 2.35: Ubuntu 22.04+, Debian 12+), and two steps guard it: *Check
glibc floor* fails the release if any strong symbol in `objdump -T` needs a version above
`GLIBC_FLOOR` (weak ones, such as std's `pidfd_*` at 2.39, are ignored), and *Load test on oldest
supported distro* runs `ldd` in `GLIBC_FLOOR_IMAGE` (`ubuntu:22.04`) and fails on any `not found`
except `weak version` notes, which `ldd` prints for those same optional symbols but the loader
ignores (the first v3.2.0 tag run failed on exactly that). Never move that job back to
`ubuntu-latest`. Raising the floor is a deliberate change to `GLIBC_FLOOR`, `GLIBC_FLOOR_IMAGE`
and the release notes' "Requires glibc" line together. The way to lower the floor or leave the
runner images behind (`cargo-zigbuild` against `x86_64-unknown-linux-gnu.2.31`) is in
`docs/plans/2026-11-17-linux-glibc-floor.md`. This matters more now that the Linux updater really
installs: a build that cannot load would replace a working binary.
- **A winget install is never swapped in place.** `installed_by_winget()` matches `current_exe()`
  containing a `\WinGet\Packages\` or `\WinGet\Links\` segment (user or machine scope; started as
  `ultralog`, `current_exe()` is the Links symlink) or a parent folder named
  `ClassicMiniDIY.UltraLog_<source>` (custom package root). The dialog then shows `winget upgrade
  ClassicMiniDIY.UltraLog` instead of Download & Install, and `install_windows` refuses. A swap
  works, but winget then fails every `winget upgrade` with "Portable package ... has been
  modified" until `--force` (tested on a Windows runner; `packaging/winget/README.md`).

### Map Tile Fetching Contract (src/tiles.rs)

The Track Map widget can draw map tile backgrounds. Tiles are **opt-in** (off by default) and only two hardcoded HTTPS providers exist: Esri World Imagery and OpenStreetMap. Requests carry integer tile coordinates plus the UltraLog User-Agent, nothing else. No tile is requested before the user confirms the notice for the chosen provider (4.2.0, D11): with the background ticked and the provider not in `tile_notice_seen` (`TileProviderId::key`, saved in `UserSettings`), an inline notice under the map toolbar names the provider and what is shared, with *Show map tiles* and *Not now*. **Every tile gate reads `track_map::tiles_allowed`, never `tiles_enabled` alone** (the draw path and `tile_rendering_is_active`); a new gate must too. Until 4.2.0 the notice was a toast shown after the first requests had gone out, once for all providers. The old `tile_privacy_notice_seen` flag is still read (it covers the provider saved with it, `UserSettings::tile_notices`) and still written for an older build. Never change a `TileProviderId::key`.

**Load-bearing invariant:** network fetches are gated by per-provider permits (`FetchPermits` + `TileProvider::max_concurrent_fetches`). The OSM tile usage policy allows at most **2 simultaneous download connections** (<https://operations.osmfoundation.org/policies/tiles/>), so `OpenStreetMap::max_concurrent_fetches` returns 2. Do not raise it and do not bypass the permit gate — exceeding the policy risks a per-IP block that would hit every UltraLog user at once.

### Track Map Contract (4.2.0, src/ui/widgets/track_map.rs)

- **The colour is a channel of log A, by channel index** (`TrackMapState::color_channel`, computed
  channels after the log's). Until 4.2.0 it was a slot of `Tab.selected_channels`, so only a
  plotted channel could colour the track. Removing a selected channel no longer touches it;
  `remap_selections_after_computed_removed` shifts it
  (`remap_color_after_channel_removed`). `color_source` is the one reader and refuses an index
  past the file's channels. The picker is the shared `ChannelPicker`, plotted channels as
  *Suggested*. A new track cache (first draw, new file, time-unit switch) starts solid.
- **The range is stored in the log's unit and shown in the display unit** (`color_unit`): only
  when the conversion is a scale and an offset (`spectrum::is_affine`, scale above 0). A
  reciprocal unit (L/100km to mpg) keeps the log's unit, because it would turn the range round.
  The legend names the channel and that unit.
- **A hover is a preview, a click is the cursor** (F9). The pointer on the track sets
  `TrackMapState::preview_record` (a ring on the map) and `Tab::map_preview_time`, which the
  chart draws as a dashed line (`plot_style::preview_line`) in the same frame and clears at the
  end of `render_chart`. The map is drawn before the chart, so there is no frame of lag. Nothing
  else may write the cursor from a hover: until 4.2.0 crossing the map moved it.
- **Map options** (one button, a `Popup::menu` that stays open): the tile background, provider,
  opacity and grayscale. Colormap and Range are drawn only while a channel colours the track.
- **One-time hints** are ids in `UserSettings::hints_seen` (`lap_line_drag`: "Drag the line to
  move it", shown at the start/finish handle until a line is dragged or 12 s have passed).
  Never rename an id. No MCP tool writes it.

### Theme Contract (src/ui/theme/)

UI work follows the Night Drive design system in `design/` (brand book
`design/design-system/README.md`, brief `design/HANDOFF-APP.md`, implementation plan
`docs/plans/2026-10-23-night-drive-design-system.md`). It shipped in 3.0.0; every screen reads
the tokens, and the CI colour gate keeps it that way.

- **Never hard-code a colour, size or radius.** Read `UltraLogApp::tokens` (or
  `theme::current(ctx)` where there is no app reference, e.g. `DataWidget`s) and the
  `tokens::{space, radius, stroke, text}` modules.
- **`tokens.rs` is generated.** Edit `design/tokens/tokens.json`, then run
  `cargo run --example gen_theme`. The test `committed_tokens_match_json` fails when the two
  drift. The module is `#[rustfmt::skip]` so the generator's output is what gets committed.
  Resolution rules (night fallback, `{ref}` in-theme, effects from the shadow tokens) are
  documented at the top of `codegen.rs`; they match `design/tokens/tokens.ts`.
- **One install path.** `UltraLogApp::sync_theme` runs every frame from `logic()`, derives
  `ThemeSettings` from the live preference fields and reinstalls only on a change, so a setting
  toggled anywhere applies next frame without its own hook. `theme::install` pins
  `ThemePreference::Dark` (otherwise egui follows the OS appearance and swaps in its light
  style) and stores the tokens in `ctx.data`.
- **Data colours ignore intensity.** Series, colour maps, status and cursor follow Color blind
  mode only (tested by `data_colors_ignore_intensity`). The exception is by design: the diverging
  midpoint `div_2` is a ground-tinted neutral outside Color blind mode.
- **Series beyond the palette** change stroke, not colour: `theme::series` returns
  `SeriesStroke::Dashed` for the second lap and `Dotted` after (laps of 10, or of 8 when
  `color_blind_like` — Color blind mode, High contrast and exports). **One exception:** while a
  tab compares logs, `theme::compare_series` uses the stroke for the log (A solid, B dashed, C dotted),
  so slots past the palette repeat colours without a stroke change; the A/B tag in the legend,
  direct labels and cards tells them apart. Draw selected channels through
  `UltraLogApp::channel_style`, never `series_style`, so compare mode is respected.
- **Colour maps:** never add a rainbow (jet, Turbo) or a hand-rolled ramp; everything that colours by magnitude goes through `colormap::sample` / `theme::seq` / `theme::div`, cells through `ui::heatmap` (value plate, hatched empty cells, badge fill styles).
- **Caches of derived colours** must key on `UltraLogApp::theme_generation`, which increments on
  every install, or they keep the old palette after a theme change.
- **Fonts** (`src/ui/fonts.rs`): egui families have no weight axis, so each weight is its own
  family (`ui-medium`, `ui-semibold`, `display`, `display-bold-italic`, `display-black-italic`,
  `mono-medium`; Proportional = Outfit 400, Monospace = JetBrains Mono 400), built from static
  instances in `assets/fonts/` (`scripts/fonts/build_static_fonts.sh`; egui renders only a
  variable font's default instance). Every family falls back to egui's defaults (Greek,
  Cyrillic, emoji — Outfit has none of these), bundled Noto Devanagari/Bengali/Arabic, a 3 KB
  Noto SC subset holding only the language picker's 简体中文日本語, and for `ja`/`zh-CN` only a
  system CJK `.ttc` read at runtime (`cjk_candidates`; bundling CJK would add ~10 MB).
  `UltraLogApp::sync_fonts` reinstalls on a language change. The type scale lives in
  `Style::text_styles` (installed with the visuals, scaled by `FontScale`); use `TextStyle`s and
  `fonts::style::*` names rather than `FontId::proportional(scaled_font(n))`.
  Arabic/Urdu still lack right-to-left layout (an egui limitation).
- **Components** (`src/ui/components/`) read `theme::current(ui.ctx())`, so any `Ui` can call
  them. New floating windows go through `components::window(..)` and must call
  `components::finish_window` after `.show(..)` (redline, Esc closes the topmost window). Use
  `components::button(.., Kind::..)` instead of hand-built `Frame` buttons; one primary per view.
  Status is always icon + word (`components::Status`), never colour alone.
  An action that discards work and has no undo goes through `components::confirm_button` (first
  click arms it for 4 s, second click acts, a click elsewhere disarms). A message the user has
  to answer, or may need to read twice, is a `components::notice_inline` with its buttons, not
  a toast. A disabled control gives its reason through `components::disabled_reason` (or
  `on_disabled_hover_text`): egui never shows `on_hover_text` on a disabled widget.
- **Clipboard writes go through `UltraLogApp::copy_text_noting`** (`src/ui/clipboard.rs`): it
  reports success or the failure as a toast and returns the result. A copy that cannot be made
  (no axes, no pasted table) says why. Tests read `clipboard::last_copied()` and force a
  failure with `clipboard::fail_with`; no test touches the system clipboard.
- **A number field the caller refuses, clamps or rescales goes through `components::number_field`**
  (pass it the built `DragValue`), not `ui.add(DragValue)`. egui commits a `DragValue` on every
  keystroke; when the value it reads back differs from the one it wrote (Max below Min refused,
  `pct / 100` not round-tripping), it treats the typed text as stale and puts the old value
  back under the cursor, so the next digits land inside it (`8000` over `7000` became `70000`,
  issue #152). `number_field` commits on Enter, Tab or a click elsewhere, and Escape drops the
  text (egui alone applies it a frame after Escape). Users: Histogram Data Range, Track Map
  colour range, Fuel Correction apply fraction, Log Compare offset. A field stored exactly as
  typed (or only clamped by its own `.range`) may stay a plain `DragValue`.
- **Charts** draw series through `plot_style::draw_series` and the legend through
  `plot_style::legend_overlay` (egui_plot's built-in `Legend` is off: it cannot show the Cursor row,
  live mono values or the solo fade). The soloed series is kept per plot in egui temp memory
  (`plot_style::solo_memory`). Colour slots are unbounded (`state::next_color_index`); past the
  palette `theme::series` repeats colours dashed, then dotted.
- **Custom painting** stays in `src/ui/theme/paint.rs`: redline, glow, floor, dashed outline and
  the one keyboard focus ring (`keyboard_focus_ring`, called once per frame at the end of
  `ui()`; it shows after Tab/arrow navigation or on a text field, not after a mouse click).
  Chart-specific painting (series strokes and Ultra bloom, the legend overlay, direct labels)
  lives in `src/ui/plot_style.rs`.
- **Icons are Phosphor** (`components::icon::*`, regular outline). The `phosphor` font sits right
  after each brand face in every family, so an icon codepoint works in any label; the filled
  set (`fonts::PHOSPHOR_FILL`) is only for transport glyphs and the favourite star. No emoji.
- **Brand assets are generated, not edited.** `assets/icons/*` come from
  `design/logos/ultralog-app-icon-1024.png` via `scripts/brand/build_app_icons.sh` (macOS keeps
  Apple's 824 px tile in the 1024 canvas; the paths are fixed because `main.rs`, `build.rs` and
  `release.yml` read them). `assets/brand/*` lockups come from `scripts/brand/rasterize_lockups.sh`.
- **Colour gate (CI):** `grep -rnE 'Color32::|Rgba\(|Rgb::new|\[u8; 3\]' src/` may match only
  `src/ui/theme/`, `Color32::TRANSPARENT`, the PDF/PNG type conversion in
  `src/ui/export_sheet/{pdf,png}.rs` and a byte triple in `parsers/link.rs`. Image tints go
  through `theme::image_tint`, translucent export colours through `theme::flatten`.
- **CI** runs `python3 design/tools/check_contrast.py design/tokens/tokens.json`. A token change
  that breaks a pair fails the build: fix the token, never relax the check.

### Export Contract (src/ui/export.rs, src/ui/export_sheet/)

Every PNG and PDF export is one ExportSheet (`design/design-system/4-exports.md`): sunset
redline, lockup, title, mono meta (time range, counts), the chart or grids, a legend or
ColorScale, and the footer (ultralog.co · version · export date).

- **One path.** `UltraLogApp::export_sheet` builds a `Sheet` for the active tool (chart, scatter,
  histogram, table via `table_export::table_sheet`); `export_to_file` and `copy_export_image` are
  the only sheet writers (`export_csv` writes the Log Viewer's CSV, below). Menu, Tools panel and Cmd+E open the ExportDialog; do not add a direct
  per-tool export again.
- **One availability rule.** `UltraLogApp::export_availability()` returns `Ok` or an
  `ExportBlock` with the reason. The File menu, the Tools panel and Cmd+E all read it
  (`request_export`), so they never disagree: until 4.2.0 each had its own test, the menu was
  enabled where the dialog then failed, and Cmd+E did nothing with no message. A new tool adds
  its case there.
- **Models, not app state, are drawn.** `draw_sheet` lays out `ChartModel` / `GridModel` once on a
  `Canvas`; `PngCanvas` (vello_cpu, 960 × 540 pt at 2×) and `PdfCanvas` (printpdf, A4 landscape)
  implement it. A layout change is made once and both formats follow.
- **Exports ignore app settings.** Colours come from `export_tokens(ExportTheme)` only, the series
  palette is always the colour-blind one (`theme::series(.., true)`), and there are no intensity
  effects. PDF has no cheap alpha, so translucent tokens go through `canvas::flatten`.
- **PDF text is embedded TTF, PNG text is outlines.** `PdfCanvas` embeds the bundled faces
  (`fonts::face_bytes`) so text stays selectable and `−`, `λ`, `°`, Cyrillic and Devanagari print;
  never go back to built-in Helvetica (its encoding mangles anything past Latin-1). PNG text is
  skrifa glyph outlines filled by vello_cpu. `text::layout` has no shaping or kerning and falls
  back per character Outfit/Saira → JetBrains Mono → Noto scripts → a system CJK face
  (`fonts::export_cjk_face`, any UI language), so Arabic prints unjoined. A character no face has
  prints as `?`, never `.notdef`: printpdf's `.notdef` width differs from skrifa's and shifted the
  text after it.
- **The scatter export bins like the screen.** `scatter_grid` calls the same
  `UltraLogApp::build_scatter_grid` / `analysis::scatter::bin_scatter` as the view (at the
  coarser `SCATTER_BINS`) and the same `scatter_plot::z_scale` (diverging only when the Z range
  spans zero, a fixed range when one is set). When the grids' ColorScales differ (one plot by hit
  count, one by a Z channel) each grid gets its own scale under its column; identical scales are
  drawn once.
- **Exported scales match the screen.** The table export picks the diverging map for values on
  both sides of zero exactly as `render_table_tool_view` does, and only lambda-deviation measures
  (`MeasureSpec::lean_is_positive`) get the rich · target · lean labels; PW step does not.
- **The lockup is a pre-rasterized PNG** (`assets/brand/ultralog-lockup{,-paper}.png`,
  `scripts/brand/rasterize_lockups.sh`, rsvg-convert): there is no SVG renderer at runtime. PNG
  composites it after the vector render; PDF places it as an image XObject.
- **The export matches the screen.** The chart exports the visible range
  (`chart_last_x_bounds[0]`) normalized per channel like the chart; the histogram applies the
  same custom ranges, sample filters, min-hits blanking and `binning::uniform_bin` as
  `render_histogram_grid`. Change one and change the other.
- **Remembered choices** live in `UserSettings::export` (`ExportChoice`: last format, last theme
  per format, the CSV flag and range), synced in the usual three places.
- **CSV is the one non-sheet export** (Log Viewer only): `UltraLogApp::write_channels_csv`
  writes the tab's selected channels, log and computed, through `crate::csv_export`. Rows are
  log A's records (full log, or `chart_visible_range`, the same range the chart PDF/PNG uses);
  headers are `export_channel_name` plus the `log_tag` (`A · ` / `B · `) and the display unit;
  values go through `unit_preferences`. A channel that is not one value per record of its own
  file (an unevaluated computed channel, a ragged column, a short analysis-derived channel) is
  skipped and counted in a warning toast, never written against the wrong rows. An empty range
  is an error. `export_csv` checks all of that before the save dialog and writes a temp file
  beside the target, then renames it, so a failure never truncates or deletes the user's file. A log-B channel takes B's sample at the row's tab time
  via `state::record_at` (nearest, `None` outside B's span, R4), never by row index. The file
  starts with a UTF-8 BOM (Excel reads `°C` / `λ` as ANSI otherwise), rows end in CRLF, a header
  starting with `= + - @`, tab or CR gets an apostrophe (formula injection), and non-finite
  values are empty cells.
- **CSV is a flag, not an `ExportFormat` variant.** `ExportChoice::csv` and `csv_range` sit
  beside `format`, which stays PDF/PNG: an older build would fail to parse an unknown enum
  variant and `UserSettings::load` would then reset every preference, while an unknown field is
  ignored. The dialog writes the choice back only when the user changes the format, so opening
  it on another tool does not forget CSV.
- **Visual check:** `EXPORT_SHEET_DUMP=<dir> cargo test --lib dump_ -- --ignored` writes sample
  chart, scatter and table sheets in both themes.

## Key Features

- **Multi-ECU Support** - Haltech, ECUMaster, RomRaider, Speeduino, rusEFI, AiM, Link, Emerald, MegaSquirt, TunerStudio MSL, MHD Tuning, Motorsport Electronics, RaceChrono, Tactrix OpenPort, Torque Pro, Woolich Racing Tuned, BlueDriver, DynamicEFI, and Locomotive log formats
- **Computed Channels** - Create virtual channels from mathematical formulas with time-shifting (e.g., `RPM[-1]`, `Boost@-0.5s`)
- **Analysis Algorithms** - AFR/Lambda drift and zone detection, derived metrics (VE, injector duty cycle), signal filters, and descriptive statistics (`src/analysis/`)
- **Table Generators** - Lambda delay, acceleration enrichment and fuel correction tuning tables mined from one or more logs, each a top-level tool beside Histogram, with auto-suggested channel roles, confidence-tiered cells, an event inspector, and CSV/clipboard/PNG/PDF export (`src/analysis/tables/`, `src/ui/table_generator.rs`, `src/ui/table_export.rs`)
- **GPS Track Map** - Right-side data panel with a track map: lap detection, channel-colored polyline (theme Sequential / Diverging map with editable range, 3px with a bg_void casing), hover-scrub/click-seek cursor sync, and opt-in Esri/OSM tile backgrounds (`src/ui/widgets/track_map.rs`, `src/tiles.rs`, `src/laps.rs`). GPS coordinate encodings are auto-detected and normalized to decimal degrees (`GpsCoordSpec` in `src/laps.rs`): NMEA `DDMM.mmmm`, milli/micro/1e-7-scaled integer degrees, and 0-360 longitude. Detection is conservative - values already in valid degree ranges are never transformed, and radians are deliberately not detected (ambiguous with genuine near-equator degree tracks).
- **Claude Desktop / MCP Integration** - Embedded MCP server (`src/mcp/`) lets Claude control the running app over `http://localhost:52453/mcp` — select channels, add computed channels, query log data
- **Unit Preferences** - Users can select display units for temperature, pressure, speed, distance, fuel economy, volume, flow rate, and acceleration
- **Field Normalization** - Maps ECU-specific channel names to standardized names for cross-ECU comparison
- **Scatter Plot Tool** - XY scatter plot for analyzing channel correlations; colour each cell by hit count or by the mean, min or max of a third channel (e.g. AFR over RPM × MAP, issue #114), also settable through MCP `show_scatter_plot` (`z_channel`, `z_stat`)
- **Histogram Tool** - 2D heatmap view of channel distributions
- **Export Options** - Export the chart, scatter plots, histogram or a tuning table as PNG or PDF on the Paper or Graphite sheet, or copy it as an image for pasting; export the Log Viewer's selected channels as CSV (full log or visible range, legend names, display units)
- **Histogram Templates** - Save the Histogram's axes, grid, Data Range and filters under a name and apply them to the next log (issue #154); the pasted table is not saved (see the Histogram Template Contract)
- **Plot Layouts** - Save the Log Viewer's plot mode, plot areas, heights and channels under a name and apply them to any log (issue #124); channels match by name (see the Plot Layout Contract)
- **Log Compare** - Overlay up to two more logs in the same tab (issue #98): channels group by name, log B dashed and log C dotted in the group's colour on a shared scale, an offset and Align at cursor per log, A/B/C tags and compare-aware exports (see the Log Compare Contract)
- **Night Drive design system** - one dark theme with an Ultra intensity slider (Stealth · Night Drive · Ultra), Color blind mode (Okabe-Ito series, cividis and blue/orange maps) and High contrast; tokens generated from `design/tokens/tokens.json` (see the Theme Contract)
- **About window** - Help → About UltraLog: version, licence, links, Check for Updates
- **What moved** - Help → What moved: the controls with a new place in 4.2.0, shown once to an install from an older version (see the Language Contract)
- **Playback** - Play through log data at 0.25x to 8x speed
- **Follow** - The view goes with the cursor in playback, scrubbing, steps and jumps; a pan pauses it (see the Follow Contract)
- **Linked time** - Stacked plots share one time range, or each its own with *Independent time*
- **Channel cards** - Compact by default: min, max and the jumps are in the hover card and the card menu (Colour, Move to plot, Remove); values use `units::precision_for`
- **Min/Max Legend** - Shows peak values for each channel; the legend closes to a tab per plot
- **Hover Readout** - A hairline and a value box at the mouse pointer with every series' value there (issue #98 follow-up), beside the cursor legend; `plot_style::hover_readout`, rows from `series_rows_at`, so log B and R4 apply. It turns off egui_plot's crosshair (`show_crosshair(!hover_readout)`); Settings → Display → Values at the pointer
- **Range Statistics** - Shift+drag on the chart shows Min, Mean, Max and Change per channel on the cards (see the Range Statistics Contract)
- **Find by Condition** - Step through the places where a formula is true, marked on the plots
- **Pulls (virtual dyno)** - Full-throttle pulls of every open log over RPM, estimated wheel power and torque, saved cars, also in MCP (`find_pulls`, `get_pull_curve`; see the Pulls Contract)
- **Health Report** - Checks every log when it opens and lists places worth a look, also in MCP (`get_health_report`; see the Health Report Contract)
- **Lap timing** - A start/finish line on the Track Map (placed automatically, draggable), lap and sector times, best and theoretical best, the delta to a reference lap as channels, a lap overlay over distance, saved tracks, MCP `get_laps` (see the Lap Timing Contract)
- **Tune tables** - The tune TunerStudio writes into an MLG log, or an `.msq` opened with File → Open tune…, gives Histogram, Fuel Correction and Knock Map their table without a paste (see the Tune File Contract)
- **Frequency view** - Shift+drag a range, then *Frequency*: the spectrum of one channel, its three largest peaks with frequency and period (see the Frequency View Contract)
- **Markers** - Points and ranges with a note, saved per log, also in PDF/PNG exports and MCP (`list_markers`, `add_marker`, `delete_marker`)
- **Initial Zoom** - Charts start zoomed to first 60 seconds for better initial view
- **Overview on open** - A log the user opens starts on the Overview starter view (Settings → Logs)
- **Multi-File Tabs** - Chrome-style tabs for working with multiple log files simultaneously
- **Recent files** - File → Open recent and the empty state list the last ten logs opened (see the Shared Components Contract)
- **Internationalization** - `rust-i18n`-backed language selection (`src/i18n.rs`)
- **Settings Persistence** - Unit/display/theme/normalization/export preferences survive restarts (see [Settings Persistence Contract](#settings-persistence-contract))
- **Auto-Update** - Automatic update checking and installation

### Keyboard Shortcuts

Mouse on the chart: **Shift+drag** (or *Select range*, then a drag) selects a range for the
statistics, **Shift+click** clears it, right-click opens the plot menu.

Handled in `UltraLogApp::handle_keyboard_shortcuts` (`src/app.rs`); ignored while a text field has focus.
The keys themselves are in `src/ui/shortcuts.rs` (`Shortcut::keys`), which the menus, the
tooltips and Help → Keyboard shortcuts also read (see the Shell Contract).
The playback and cursor keys (Space, arrows, Home/End) act only while the timeline is on screen
(`UltraLogApp::timeline_visible`, the same test the bottom panel uses): in a tool without a
timeline they used to move a cursor nobody could see. Escape and Cmd/Ctrl+E are handled before
that gate. A new tool with a timeline changes `timeline_visible`, not the key handler.

- **Cmd/Ctrl+O** - Open file
- **Cmd/Ctrl+W** - Close current tab (the log stays loaded)
- **Cmd/Ctrl+Shift+W** - Reopen the last closed tab
- **Cmd/Ctrl+Z** - Undo the last undoable action (see the Feedback Contract)
- **M** - Add a marker at the cursor or on the selected range (Log Viewer)
- **Cmd/Ctrl+F** - Find by condition; **Cmd/Ctrl+G** / **Cmd/Ctrl+Shift+G** - next / previous place
- **Cmd/Ctrl+,** - Open Settings panel
- **Cmd/Ctrl+1..9** - Switch tool, in `ActiveTool::ALL` order (Log Viewer / Scatter Plot / Histogram / Lambda Delay / Accel Enrichment / Fuel Correction / Pulls / Health / Knock Map), not the order of the grouped tool row
- **Cmd/Ctrl+Shift+F/C/T** - Switch side panel (Files / Channels or Setup / Analyze)
- **Arrow Left/Right** - Step cursor one record (Shift = 10 records)
- **Home/End** - Jump cursor to start/end of log
- **Escape** - Stop playback
- **Cmd/Ctrl+E** - Open the ExportDialog for the current view
- **Space** - Toggle play/pause
- **?** - Help → Keyboard shortcuts

## Key Dependencies

- **eframe/egui** (0.37) - Native GUI framework
- **egui_plot** (0.38) - Charting/plotting
- **egui-phosphor** (0.14) - Phosphor icon font bytes and codepoint constants. 0.14 still
  requires egui 0.36, so the lock holds a second egui 0.36 (with its epaint and vello_cpu 0.1)
  that only egui-phosphor links. No egui type crosses that boundary (the app reads
  `Variant::font_bytes()` and `&str` constants only), so it is build time, not behavior.
  Drop the duplicate when egui-phosphor ships an egui 0.37 release (amPerl/egui-phosphor#49).
- **rfd** (0.18) - Native file dialogs
- **open** (5) - Cross-platform URL/email opening
- **strum** (0.28) - Enum string conversion for channel types
- **regex** (1.13) - Log file parsing
- **ureq** (3.5) - HTTP client for auto-updates and OpenECU Alliance API
  - **TLS trusts `webpki-roots`, not the OS store** - ureq's rustls backend uses the root list
    compiled into the binary. When a CA is distrusted (eMudhra, 2026-10: `webpki-roots` 1.0.10
    dropped `emSign ECC Root CA - G3`), OS updates do not reach UltraLog users. Bump
    `webpki-roots`/`rustls-webpki` and ship a tagged release.
- **semver** (1.0) - Version comparison
- **serde_norway** (0.9) - YAML parsing for adapter/protocol specs. Replaced `serde_yml`, which was
  flagged unsound (RUSTSEC-2025-0068) and then deprecated; `serde_norway` is the maintained
  `serde_yaml` fork, and unlike `serde_yaml_ng` its libyaml backend is maintained too.
  Do not go back to `serde_yml` or `serde_yaml`.
- **printpdf** (0.12) - PDF generation
- **image** (0.25) - PNG encoding
- **skrifa** (0.44) / **vello_cpu** (0.2) - PNG export text and shapes: skrifa reads glyph outlines from the bundled fonts, vello_cpu fills them as paths (its glyph-atlas `text` feature is off). Keep both on the versions epaint builds (`cargo tree -i skrifa`), not the newest on crates.io, or the build compiles two copies
- **memmap2** (0.9) - Memory-mapped file loading for large files
- **rayon** (1.12) - Parallel iteration for parsing
- **dirs** (7.0) - Cross-platform app data directory detection for cache and settings. 7.0 moved only `preference_dir` on Windows; the app uses `config_dir` and `data_dir`, so do not switch to `preference_dir` without a migration from the old location
- **rmcp** (3.10) - MCP server implementation (`src/mcp/`), used with `axum` as the HTTP transport.
  3.x fixes a DNS-rebinding hole in the streamable-HTTP transport; its `StreamableHttpService`
  config defaults `allowed_hosts` to localhost/127.0.0.1/::1, so keep passing `Default::default()`
  rather than clearing it.
- **tokio** (1) - Async runtime backing the MCP server
- **axum** (0.8) - HTTP server framework for the embedded MCP endpoint
- **schemars** (1.2) - JSON schema generation for MCP tool definitions
- **arboard** (3.7) - Clipboard support (histogram copy/paste)
- **rust-i18n** (4.2) - Internationalization / locale strings
- **uuid** (1.0) - Anonymous user ID generation for analytics
- **chrono** (0.4) - Date/time parsing (Locomotive, Woolich timestamps)
- **encoding_rs** (0.8) - Character encoding detection/conversion (e.g., UTF-16 BlueDriver exports)
- **thiserror** (2.0) - Error handling (parsers return `Box<dyn Error>`; `anyhow` was never used and was removed in 3.1.1)
- **zip** (9.5, Windows only) / **flate2** + **tar** (Linux only) - auto-update archive extraction. They are target-specific dependencies matching the `#[cfg]` on `install_windows` / `install_linux` in `src/updater.rs`. CI lints on Linux only, so a zip API break shows first in the Windows job of `release.yml`
- **tracing** / **tracing-subscriber** - Structured logging

Computed-channel formula evaluation is handled by the built-in `src/expression/engine.rs` (no external crate — do not re-add meval or an expression-evaluator dependency; meval was removed because it was unmaintained and its `nom` 1.2.4 transitive dep will be rejected by future Rust).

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

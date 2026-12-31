# CLAUDE.md

Always-on guidance for **UltraLog** (Claude Code, Google Antigravity via `AGENTS.md`, and Paseo).
Domain contracts live in `.claude/rules/*.md` (mirrored to `.agents/rules/*.md` by
`python3 -I scripts/sync_agent_rules.py` and checked in CI). Every file stays under 24,000 bytes.
Code comments citing a `CLAUDE.md` section ("OpenECU spec corpus", "Source-name collisions",
"Auto-Update Archive Contract", "Language Contract", "Chart/Scatter Cache Invalidation Contract",
"Key Dependencies", ...) resolve to the matching file in the **Area Rules** table below.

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

### Source Structure (full file-by-file map: `.claude/rules/architecture-map.md`)

```text
src/
├── main.rs, lib.rs, app.rs, state.rs, settings.rs, units.rs, normalize.rs, i18n.rs
├── computed.rs, find.rs, vehicles.rs, markers.rs, range_stats.rs, same_scale.rs, starter_views.rs
├── csv_export.rs, colormap.rs, laps.rs, lap_timing.rs, tiles.rs, tune.rs, updater.rs, analytics.rs
├── layouts.rs, histogram_templates.rs, json_library.rs
├── expression/       — RPN formula compiler/evaluator (`engine.rs`), sliding windows (`window.rs`), filters (`filter.rs`)
├── adapters/         — Embedded `spec/openecu/` types and immutable `LazyLock` registry (offline)
├── analysis/         — `Analyzer` trait (AFR, derived, filters, stats, spectrum, scatter, pulls, health)
│   └── tables/       — `TableAnalyzer` generators (lambda_delay, accel_enrich, fuel_correction, knock_map, paste, export)
├── ipc/              — Background TCP IPC server (`52384` default) + repaint callback + GUI command handlers
├── mcp/              — Embedded Streamable HTTP MCP server (`http://localhost:52453/mcp`) + TCP IPC client
├── parsers/          — 19 ECU/logger parsers (`Parseable` trait) + `ColumnStore` + `generic.rs` fallback
└── ui/               — egui panels, 9 tools, Night Drive `theme/` (`tokens.rs` generated), `components/`, `export_sheet/`, `i18n_gate.rs`
```

## Cross-Cutting Invariants (Always On)

- **Theme tokens only — never hard-code colours.** Every colour in `src/` comes from
  `src/ui/theme/` (`design/tokens/tokens.json` → `cargo run --example gen_theme`; never hand-edit
  `tokens.rs`). CI's Colour gate rejects `Color32::`, `Rgba(`, `Rgb::new`, and `[u8; 3]` outside
  `src/ui/theme/` (full rules: `.claude/rules/theme-export.md`).
- **No hard-coded UI strings and no emoji (`i18n_gate.rs` + CI Emoji gate).** All user-facing text
  goes through `rust-i18n` (`i18n/*.yml`, 15 locales), and icons come from `egui-phosphor`
  (`components::icon`). Full rules: `.claude/rules/i18n-language.md`.
- **OpenECU spec corpus (`spec/openecu/`) is vendored and offline.** UltraLog owns this corpus
  (no upstream, no startup fetch, no disk cache). Edit `spec/openecu/channels.yaml`, never
  hand-edit generated `SPECIFICATION.md`, and check `EMBEDDED_ADAPTERS` order for source-name
  collisions. Full rules: `.claude/rules/openecu-adapters.md`.
- **Expression evaluation must be unit-aware.** App code calls `validate_for_log` /
  `evaluate_for_log` (never bare `validate_formula` / `evaluate_all_records*`), and passes
  statistics when `formula_uses_statistics()` is true. Do not re-add `meval`. Full rules:
  `.claude/rules/expression-editors.md`.
- **Embedded MCP (`http://localhost:52453/mcp`) + IPC (`src/ipc/`, `src/mcp/`):** streamable-HTTP
  SSE drops payloads over 1 MiB silently, so keep both `limit_samples` (LTTB cap) and the 512 KiB
  compact-JSON byte guard, and compute aggregates on the full `channel_series` (`require_aligned`)
  before downsampling. Full rules: `.claude/rules/ipc-mcp.md`.
- **Storage, settings, and cache invalidation:** every `UserSettings` field is wired in three
  places (`settings.rs` struct/default, load/apply, save); `ColumnStore` alignment and
  chart/scatter `CacheKey` / `DownsampleViewKey` invalidation rules live in
  `.claude/rules/state-storage.md`.
- **Parser detection order is load-bearing:** `Mhd::detect` runs on raw text before `#`-comment
  stripping; `MotorsportElectronics` runs before `RomRaider` (`Time` ms catch-all); `Generic`
  stays last; `test_parser` must call `UltraLogApp::load_file_sync` rather than keeping its own
  chain. GPS `latitude`/`longitude` column names must stay exact for `track_map.rs`. Full rules:
  `.claude/rules/parsers-dispatch.md` and `.claude/rules/parsers-formats.md`.
- **Dependencies & updater archives:** keep `serde_norway` (never `serde_yml`/`serde_yaml`),
  keep `skrifa`/`vello_cpu` matched to `epaint`'s version, remember `ureq` trusts `webpki-roots`
  (not the OS store), and preserve platform archive binary names in `src/updater.rs` and
  `release.yml`. Full rules: `.claude/rules/release-updater-deps.md`.
- **Keep rule mirrors synced:** after editing `.claude/rules/*.md` or `CLAUDE.md`, run
  `python3 -I scripts/sync_agent_rules.py` (CI runs `--check`).

## Area Rules (Path-Scoped in `.claude/rules/` & `.agents/rules/`)

| Rule file | Covers |
|---|---|
| `architecture-map.md` | Full file-by-file `src/` module map |
| `openecu-adapters.md` | Adapter System, vendored `spec/openecu/` corpus, Channel Registry, source-name collisions |
| `ipc-mcp.md` | Embedded MCP HTTP server (`52453`), TCP IPC repaint loop, 512 KiB SSE guard, worktree IPC port |
| `parsers-dispatch.md` | Parser trait, BOM/`#` strip, Generic fallback, RomRaider, Motorsport Electronics, RaceChrono, Torque, Tactrix |
| `parsers-formats.md` | MSL, Speeduino/rusEFI MLG, Emerald, Haltech, Link, AiM, and `exampleLogs/` test fixtures |
| `state-storage.md` | Data Flow, Settings Persistence, `ColumnStore`, Chart/Scatter cache invalidation, Assumed Time Unit |
| `expression-editors.md` | Core modules, RPN expression compiler, window/speed functions, Editors & Expression Filter contracts |
| `i18n-language.md` | Language Contract (no hard-coded text, no emoji, `What moved` 4.2.0 dialog) |
| `ui-shell-components.md` | UI modules, Shell Contract (tool groups, panels, shortcuts), Shared Components, Toast/Undo Feedback |
| `chart-compare.md` | Follow & linked time, Log Compare (A/B/C), Starter Views & Same Scale, Plot Layouts |
| `chart-inspection.md` | Range Statistics, Find by Condition, Markers, Review Bar |
| `table-generators.md` | Analysis framework, `TableAnalyzer` (Lambda Delay, Accel Enrichment, Knock Map, Fuel Correction) |
| `histogram-tunes.md` | Histogram Templates, Pasted ECU Tables, TunerStudio `.msq` / MLG Tune File Contract |
| `pulls-health-spectrum.md` | Pulls (virtual dyno & `vehicles.json`), Health Report, Frequency / FFT Spectrum View |
| `laps-track-map.md` | Lap Timing (start/finish line, sectors, delta), Map Tile worker/cache, GPS Track Map widget |
| `theme-export.md` | Night Drive Theme Contract (`tokens.json`, CVD, HC) & `ExportSheet` PNG/PDF/CSV Export Contract |
| `release-updater-deps.md` | Auto-Update Archive Contract, Failed-Load Analytics, Key Features, Key Dependencies (`Cargo.toml`) |

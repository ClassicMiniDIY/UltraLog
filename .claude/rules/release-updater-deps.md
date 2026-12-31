---
paths:
  - 'Cargo.toml'
  - 'Cargo.lock'
  - 'src/updater.rs'
  - 'src/analytics.rs'
  - 'src/ui/update_dialog.rs'
  - 'src/ui/about_window.rs'
  - '.github/workflows/**'
  - '.github/release-notes/**'
  - 'scripts/**'
---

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

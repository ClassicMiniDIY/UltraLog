---
trigger: glob
globs: "**/src/**"
---

# Source Structure Map (`src/`)

### Source Structure

```text
src/
├── main.rs — Application entry point
├── lib.rs — Library exports and module declarations
├── app.rs — Main application state and eframe::App impl
├── state.rs — Core data types and constants
├── settings.rs — UserSettings — persisted user preferences (see Settings Persistence below)
├── units.rs — Unit preference types and conversions
├── normalize.rs — Field name normalization system
├── computed.rs — Computed channels data types and library
├── find.rs — Find by condition: runs of records where a formula is true, stepping, spans
├── vehicles.rs — Pulls tool: saved cars (vehicles.json) and the choices per log
├── markers.rs — Markers: data, content id of a log, placing saved markers on records
├── range_stats.rs — Statistics of one channel over a time range (Shift+drag in the Log Viewer)
├── same_scale.rs — Same scale: one range per display unit within a plot (chart and export)
├── starter_views.rs — Starter views: ready-made stacked plots found from a log's channel roles
├── csv_export.rs — CSV writer for the Log Viewer's channel export (CsvRange, quoting, formula guard)
├── colormap.rs — Colour-map entry point: theme Sequential / Diverging maps (no rainbow LUTs)
├── laps.rs — GPS coordinate-format normalization, track sanitization, circle-gate lap fallback
├── lap_timing.rs — Laps on a start/finish line: fixes, crossings, sectors, auto line, delta, path match
├── layouts.rs — Saved plot layouts (issue #124): PlotLayoutLibrary in plot_layouts.json
├── histogram_templates.rs # Saved histogram templates (issue #154): capture/apply, histogram_templates.json
├── json_library.rs — JsonLibrary<T>: the safe JSON file behind plot layouts and histogram templates
├── tiles.rs — Map tile providers, bounded worker pool, disk/texture caches
├── tune.rs — TunerStudio tunes (.msq, or the tune in an MLG): tables by name per firmware
├── expression/
│   ├── mod.rs — Formula parsing, channel refs, time shifts, evaluation
│   ├── engine.rs — Built-in expression compiler/evaluator (replaced meval)
│   ├── window.rs — smooth / rate: sliding windows in seconds over a whole column
│   └── filter.rs — Expression filters: evaluate_filter, presets (see Expression Filter Contract)
├── updater.rs — Auto-update functionality
├── analytics.rs — Privacy-respecting analytics (PostHog; see Failed-Load Analytics Contract)
├── i18n.rs — rust-i18n language/locale selection
├── adapters/
│   ├── mod.rs — Adapter module exports
│   ├── types.rs — OpenECU Alliance spec types (AdapterSpec, ProtocolSpec, etc.)
│   └── registry.rs — Spec registry over the embedded corpus (no network, no cache)
├── analysis/
│   ├── mod.rs — Analyzer trait + shared analysis framework
│   ├── afr.rs — AFR/Lambda analysis (fuel trim drift CUSUM, rich/lean zones)
│   ├── derived.rs — Derived metrics (Volumetric Efficiency, injector duty cycle, ...)
│   ├── health.rs — Log health report: the checks, findings and why a check did not run (see Health Report Contract)
│   ├── pulls.rs — Pull finder and virtual dyno: detection, gears, power curve (see Pulls Contract)
│   ├── filters.rs — Signal-processing filters (moving average, etc.)
│   ├── spectrum.rs — Frequency view: resample, detrend, Hann, radix-2 FFT, peaks, range refusals
│   ├── scatter.rs — Scatter Plot binning (bin_scatter): hits + per-cell Z mean/min/max, shared by screen and export
│   ├── statistics.rs — Descriptive statistics and correlation analysis
│   └── tables/ — Table generators (issues #3, #4) — see Table Generators below
│       ├── mod.rs — TableAnalyzer trait, TableEvent/RejectReason/RunReport, TableAccumulator
│       ├── stats.rs — median/MAD/percentile, update instants, effective update interval, robust sigma
│       ├── binning.rs — AxisSpec (edge lists), CellStats, Confidence, TableGrid, uniform_bin
│       ├── channel_map.rs  # ChannelRole, ChannelMapping, three-tier auto-suggestion
│       ├── events.rs — invalid-sample masking, steadiness, interpolated crossings, rate runs
│       ├── lambda_delay.rs # Lambda delay table generator (#4)
│       ├── accel_enrich.rs # Acceleration enrichment table generator (#3)
│       ├── fuel_correction.rs # Fuel Correction table (3.6.0): steady-state gates, visits, trim folding, lean-out flags
│       ├── knock_map.rs — Knock Map (4.0.0): knock events over RPM × load, knocks summed, worst retard
│       ├── export.rs — CSV / clipboard TSV rendering, delay unit conversion
│       ├── paste.rs — Strict parser/writer for tables pasted from ECU software (keeps the pasted layout)
│       └── synthetic.rs — Synthetic-log builder + xorshift RNG for ground-truth tests
├── ipc/
│   ├── mod.rs — IPC module exports, DEFAULT_IPC_PORT
│   ├── commands.rs — IpcCommand/IpcResponse wire types shared with mcp/client.rs
│   ├── handler.rs — UltraLogApp command handlers (executes commands from the MCP server)
│   ├── tables.rs — MCP run_table_generator and get_histogram (on the GUI's own paths)
│   ├── views.rs — MCP view tools: starter views, Same scale, compare_logs, tool, spectrum
│   ├── setup.rs — MCP setup glue: markers, health picks (cars, pulls, laps live in ui/)
│   └── server.rs — TCP IPC server — background thread, wakes the GUI via a repaint callback
├── mcp/
│   ├── mod.rs — MCP module exports, DEFAULT_MCP_PORT
│   ├── client.rs — TCP client the MCP server uses to talk to the running GUI's IPC server
│   └── server.rs — Embedded MCP HTTP server (rmcp + axum) for Claude Desktop integration
├── parsers/
│   ├── mod.rs — Parser module exports
│   ├── types.rs — Core parser types (Log, ColumnStore, Channel, Value, EcuType, etc.)
│   ├── par_lines.rs — Chunked parallel line parse into a sequential sink (Haltech, Locomotive)
│   ├── haltech.rs — Haltech ECU log parser
│   ├── ecumaster.rs — ECUMaster EMU Pro CSV parser
│   ├── romraider.rs — RomRaider CSV parser
│   ├── speeduino.rs — Speeduino/rusEFI MLG binary parser
│   ├── aim.rs — AiM XRK/DRK binary parser
│   ├── link.rs — Link ECU LLG binary parser
│   ├── woolich.rs — Woolich Racing Tuned CSV parser (motorcycle ECUs)
│   ├── emerald.rs — Emerald K6/M3D ECU (.lg1/.lg2) binary parser
│   ├── locomotive.rs — Locomotive datalogger CSV parser (TimeStamp/Customer/UnitNumber header)
│   ├── megasquirt.rs — MegaSquirt (MS1/MS2/MS3) TunerStudio CSV parser
│   ├── mhd.rs — MHD Tuning CSV parser (BMW N54/N55/S55/B58)
│   ├── msl.rs — TunerStudio MSL (legacy ASCII, tab-delimited) parser
│   ├── motorsport_electronics.rs — Motorsport Electronics ME221/ME442 (ME Tuner) CSV parser
│   ├── racechrono.rs — RaceChrono CSV v3 session export parser (GPS + sensors + OBD/CAN)
│   ├── tactrix.rs — Tactrix OpenPort 2.0 standalone (SD card) CSV parser
│   ├── torque.rs — Torque Pro (Android OBD-II app) trackLog CSV parser
│   ├── bluedriver.rs — BlueDriver OBD-II scan tool CSV parser
│   ├── dynamicefi.rs — DynamicEFI EBL WhatsUp (GM TBI) CSV parser
│   └── generic.rs — Generic delimited-text fallback (last step of text detection)
└── ui/
    ├── mod.rs — UI module exports
    ├── activity_bar.rs — Rail: Files, Channels / Setup, Analyze, Settings (tooltips with shortcuts)
    ├── side_panel.rs — Container that routes to the active panel by activity-bar selection
    ├── files_panel.rs — File management, loading, and file list (current files panel)
    ├── tools_panel.rs — The Analyze panel: analysis, table tools, computed channels, Laps, export
    ├── settings_panel.rs — Settings in eight sections (SettingsSection) with a filter box
    ├── shortcuts.rs — Shortcut: the one table of keys; menu items, tooltips, Help > Keyboard shortcuts
    ├── tool_properties_panel.rs — The second panel ("Channels" in the Log Viewer, "Setup" elsewhere): the active tool's controls
    ├── analysis_panel.rs — Analysis window: one open card at a time, channels, Advanced numbers with units
    ├── table_generator.rs — Table tools: Setup panel + central heatmap / inspector view
    ├── table_export.rs — ExportSheet model for generated tables (`table_sheet`)
    ├── data_panel.rs — Right-side data panel hosting DataWidget panes (rail, header, hide/restore)
    ├── widgets/
    │   ├── mod.rs — DataWidget trait + static widget registry
    │   └── track_map.rs — GPS Track Map widget (polyline, laps, tile backgrounds)
    ├── channels.rs — Selected-channel cards
    ├── chart.rs — Chart rendering, legends, LTTB algorithm
    ├── find.rs — Find box in the Channels panel, marks on the plots, Cmd+F/G
    ├── health.rs — Health tool: report, limits, channel picks, file-card line, MCP data
    ├── pulls.rs — Pulls tool: list, plots over RPM, cars, exports, MCP data
    ├── markers.rs — Markers list, flags on the plots, save / import / export
    ├── starter_views.rs — Starter view buttons (empty chart, Channels panel), apply
    ├── range_stats.rs — Shift+drag range selection, its band, the bar above the cards
    ├── review.rs — Review bar above the chart: step through a finding's places, back to the tool
    ├── timeline.rs — Timeline scrubber and playback controls
    ├── menu.rs — Menu bar (File, Edit, View, Help)
    ├── toast.rs — Toast notification system
    ├── tab_bar.rs — Multi-file tab interface, with the loading tab
    ├── channel_list.rs — ChannelList / pick_name: a file's channels as picker options
    ├── table_block.rs — ECU table block: Paste, From tune, source line, Clear, layout
    ├── empty_state.rs — No-file empty state, needs_setup, recent files, drop overlay
    ├── fonts.rs — Font families (per weight), script/CJK fallbacks, the type scale as TextStyles
    ├── formula_syntax.rs — Formula tokenizer + LayoutJob colouring (editor, help window)
    ├── plot_style.rs — Chart chrome: series strokes, bloom, Ultra floor, cursor, custom legend, direct labels
    ├── heatmap.rs — Heatmap/table cells: seq/div fill, value plate, hatch, count badges, ring, ColorScale
    ├── components/
    │   ├── mod.rs — Night Drive components; re-exports Phosphor as `icon`
    │   ├── button.rs — primary / secondary / ghost / danger / sm / icon buttons
    │   ├── controls.rs — segmented, checkbox, Ultra intensity slider
    │   ├── notice.rs — Status (icon + word), notice, status and ECU badges
    │   ├── picker.rs — ChannelPicker: the one searchable channel list
    │   ├── copy_menu.rs — copy_menu: one Copy button with a menu of rows
    │   └── window.rs — window(): Saira title; finish_window(): redline + Esc
    ├── theme/
    │   ├── mod.rs — Night Drive runtime: tokens_at, series/seq/div, egui Visuals, install/current
    │   ├── tokens.rs — GENERATED from design/tokens/tokens.json — never edit by hand
    │   └── codegen.rs — tokens.json -> tokens.rs generator (cargo run --example gen_theme)
    ├── tool_switcher.rs — Tool row: the nine tools in three groups (ActiveTool::GROUPED), a menu per group when narrow
    ├── tune.rs — From tune menu, Open tune / drop / attach, file card line
    ├── laps.rs — Lap state per log, lap channels, saved tracks, Laps window, MCP laps
    ├── lap_overlay.rs — Lap overlay window: a channel of two laps over distance, and the delta
    ├── spectrum.rs — Frequency window: spectrum of one channel over the selected range
    ├── scatter_plot.rs — XY scatter plot: hits or a Z channel (mean/min/max) per cell, ZScale
    ├── histogram.rs — 2D histogram/heatmap view for channel distributions
    ├── export.rs — Builds the ExportSheet per tool; file export and Copy image
    ├── expression_filter.rs — Formula-filter editor shared by Histogram and Fuel Correction
    ├── export_dialog.rs — ExportDialog: format (PDF/PNG, + CSV in Log Viewer), Paper/Graphite or CSV range, Copy image / Export
    ├── about_window.rs — About window (Help menu): lockup on bg_void, version, links
    ├── export_sheet/ — ExportSheet layout + Canvas back ends (see Export Contract)
    │   ├── mod.rs — Sheet / ChartModel / GridModel, draw_sheet, render_png/pdf
    │   ├── canvas.rs — Canvas trait (points, top-left origin, baseline text)
    │   ├── text.rs — skrifa layout, font fallback, glyph outlines
    │   ├── png.rs — vello_cpu back end (2×), lockup composited after render
    │   └── pdf.rs — printpdf back end, bundled TTFs embedded
    ├── normalization_editor.rs — Channel names window: one form (log name, name to show), Rename channel…
    ├── computed_channels_manager.rs  # Computed channels library UI, put_template_on_chart
    ├── formula_editor.rs — Formula editor: insert at the caret, full-log preview, Save and add to chart
    ├── update_dialog.rs — Auto-update notification dialog
    ├── what_moved.rs — Help → What moved: once for an install from before 4.2.0
    └── i18n_gate.rs — Tests: no hard-coded UI text, no emoji (see the Language Contract)
```

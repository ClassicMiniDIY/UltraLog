---
paths:
  - 'src/ui/theme/**'
  - 'src/colormap.rs'
  - 'src/ui/heatmap.rs'
  - 'src/ui/fonts.rs'
  - 'src/ui/export.rs'
  - 'src/ui/export_dialog.rs'
  - 'src/ui/export_sheet/**'
  - 'src/csv_export.rs'
  - 'design/**'
---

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

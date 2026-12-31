---
paths:
  - 'src/expression/**'
  - 'src/computed.rs'
  - 'src/normalize.rs'
  - 'src/ui/formula_editor.rs'
  - 'src/ui/formula_syntax.rs'
  - 'src/ui/computed_channels_manager.rs'
  - 'src/ui/expression_filter.rs'
  - 'src/ui/normalization_editor.rs'
  - 'src/ui/analysis_panel.rs'
---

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

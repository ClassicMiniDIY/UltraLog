---
trigger: glob
globs: "**/i18n/**, **/src/i18n.rs, **/src/ui/i18n_gate.rs, **/src/ui/what_moved.rs"
---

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

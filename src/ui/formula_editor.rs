//! Formula Editor UI.
//!
//! A window for creating and editing computed channel formulas. Operators, functions and
//! channels go in at the caret (G8), a channel is found with the shared picker, the preview
//! is over the whole log, and one click saves the channel and puts it on the chart.

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::computed::{ComputedChannelTemplate, FormulaPreview};
use crate::expression::filter::channel_ref;
use crate::expression::{
    build_channel_bindings, evaluate_for_log, extract_channel_references, validate_for_log,
    validate_formula,
};
use crate::ui::components::{self, Kind, Status};
use crate::ui::fonts::{self, style};
use crate::ui::formula_syntax;
use crate::ui::theme::tokens::space;

/// How the editor's save ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SaveAs {
    /// The template goes in the library
    Library,
    /// And it is applied to the active log and put on its chart
    Chart,
}

/// The id of the formula field: the insert buttons read its caret.
fn formula_field_id() -> egui::Id {
    egui::Id::unique("formula_editor_field")
}

/// Put `text` in `formula` at the caret. `range` is the selection in characters, ends in any
/// order; `None` (the field never had the caret) is the end of the text. A selection is
/// replaced, but a function opener such as `abs(` goes round it: `abs(selection)`. Returns
/// the caret after the insert. Until 4.2.0 every button appended to the end.
pub(crate) fn insert_at(formula: &mut String, range: Option<(usize, usize)>, text: &str) -> usize {
    let chars = formula.chars().count();
    let (start, end) = match range {
        Some((a, b)) => (a.min(b).min(chars), a.max(b).min(chars)),
        None => (chars, chars),
    };
    let byte_of = |at: usize| {
        formula
            .char_indices()
            .nth(at)
            .map_or(formula.len(), |(i, _)| i)
    };
    let (from, to) = (byte_of(start), byte_of(end));
    let selected = &formula[from..to];
    let inserted = if text.ends_with('(') && !selected.is_empty() {
        format!("{text}{selected})")
    } else {
        text.to_string()
    };
    formula.replace_range(from..to, &inserted);
    start + inserted.chars().count()
}

impl UltraLogApp {
    /// The reason the editor cannot save, or `None` when it can.
    pub(crate) fn formula_save_block(&self) -> Option<String> {
        let state = &self.formula_editor_state;
        if state.name.trim().is_empty() {
            Some(t!("formula.save_needs_name").to_string())
        } else if state.formula.trim().is_empty() {
            Some(t!("formula.save_needs_formula").to_string())
        } else if state.validation_error.is_some() {
            Some(t!("formula.save_fix_error").to_string())
        } else {
            None
        }
    }

    /// Insert `text` at the formula field's caret, put the caret after it and give the field
    /// the focus again, so the user can go on typing.
    fn insert_in_formula(&mut self, ctx: &egui::Context, text: &str) {
        use egui::text::{CCursor, CCursorRange};
        let id = formula_field_id();
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        let range = state
            .cursor
            .char_range()
            .map(|r| (r.primary.index.0, r.secondary.index.0));
        let caret = insert_at(&mut self.formula_editor_state.formula, range, text);
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(caret))));
        egui::TextEdit::store_state(ctx, id, state);
        ctx.memory_mut(|m| m.request_focus(id));
        self.validate_current_formula();
    }

    /// Render the formula editor dialog
    pub fn render_formula_editor(&mut self, ctx: &egui::Context) {
        if !self.formula_editor_state.is_open {
            return;
        }

        // An opened template, a new log or another tab: check the formula for what is on
        // screen now, not for what it was checked against
        let log_id = self
            .active_tab
            .and_then(|i| self.files.get(self.tabs[i].file_index))
            .map(|file| file.load_id);
        let checked = self.formula_editor_state.checked.as_ref();
        if checked.is_none_or(|(formula, log)| {
            *formula != self.formula_editor_state.formula || *log != log_id
        }) {
            self.validate_current_formula();
        }

        let mut open = true;
        let mut save: Option<SaveAs> = None;
        let file_idx = self
            .active_tab
            .map(|i| self.tabs[i].file_index)
            .filter(|&i| i < self.files.len());

        let title = if self.formula_editor_state.is_editing() {
            t!("formula.edit_computed_channel")
        } else {
            t!("formula.new_computed_channel")
        };

        let window_response = components::window(title)
            .open(&mut open)
            .resizable(true)
            .default_width(550.0)
            .collapsible(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                let t = self.tokens;
                let label = |text: std::borrow::Cow<'_, str>| {
                    egui::RichText::new(text)
                        .text_style(fonts::text_style(style::LABEL))
                        .color(t.ink_muted)
                };

                // Name field
                ui.horizontal(|ui| {
                    ui.label(label(t!("formula.name")));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.formula_editor_state.name)
                            .hint_text(t!("formula.name_hint"))
                            .desired_width(300.0),
                    );
                });

                ui.add_space(space::SPACE_2);

                // Formula field, syntax coloured
                ui.label(label(t!("formula.formula")));
                let data_font = fonts::text_style(style::DATA).resolve(ui.style());
                let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
                    let job =
                        formula_syntax::layout(text.as_str(), data_font.clone(), &t, wrap_width);
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                let formula_response = ui.add(
                    egui::TextEdit::multiline(&mut self.formula_editor_state.formula)
                        .id(formula_field_id())
                        .hint_text(t!("formula.formula_hint"))
                        .desired_width(ui.available_width())
                        .desired_rows(2)
                        .font(fonts::text_style(style::DATA))
                        .layouter(&mut layouter),
                );

                // Validate on formula change
                if formula_response.changed() {
                    self.validate_current_formula();
                }

                // Operators, functions and channels, put in at the caret
                ui.add_space(space::SPACE_1);
                let mut insert: Option<String> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(t!("formula.insert"))
                            .small()
                            .color(t.ink_subtle),
                    );
                    ui.add_space(space::SPACE_1);

                    // The channels of the open log, by the name the app shows; the log's own
                    // name goes in the formula, because that is what a formula binds
                    if let Some(file_idx) = file_idx {
                        let list = self.channel_list(file_idx, false);
                        let picked = list.pick(
                            ui,
                            |p| p.placeholder(t!("formula.insert_channel")).width(170.0),
                            "formula_insert_channel",
                            None,
                        );
                        if let Some(Some(index)) = picked {
                            let raw = self.files[file_idx].log.channels[index].name();
                            match channel_ref(&raw) {
                                Some(reference) => insert = Some(reference),
                                None => self.show_toast_warning(&t!(
                                    "computed.quick_bad_name",
                                    name = raw.as_str()
                                )),
                            }
                        }
                        ui.separator();
                    }

                    // Math operators and functions
                    for (label, text) in [
                        ("+", " + "),
                        ("-", " - "),
                        ("*", " * "),
                        ("/", " / "),
                        ("()", "("),
                        ("abs", "abs("),
                        ("sqrt", "sqrt("),
                        ("smooth", "smooth("),
                        ("rate", "rate("),
                        ("accel_hp", "accel_hp("),
                        ("aero_hp", "aero_hp("),
                        ("roll_hp", "roll_hp("),
                    ] {
                        if ui
                            .small_button(
                                egui::RichText::new(label)
                                    .text_style(fonts::text_style(style::DATA_SM))
                                    .color(t.ink_muted),
                            )
                            .on_hover_text(t!("formula.insert_tooltip", op = text.trim()))
                            .clicked()
                        {
                            insert = Some(text.to_string());
                        }
                    }

                    ui.separator();

                    // Time-shift operators
                    for (text, tip) in [
                        ("[-1]", t!("formula.prev_sample_tooltip")),
                        ("@-0.1s", t!("formula.time_ago_tooltip")),
                    ] {
                        if ui
                            .small_button(
                                egui::RichText::new(text)
                                    .text_style(fonts::text_style(style::DATA_SM))
                                    .color(t.orange),
                            )
                            .on_hover_text(tip)
                            .clicked()
                        {
                            insert = Some(text.to_string());
                        }
                    }
                });
                if let Some(text) = insert {
                    self.insert_in_formula(ui.ctx(), &text);
                }

                // Show validation status
                ui.add_space(space::SPACE_1);
                if let Some(error) = &self.formula_editor_state.validation_error {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {}",
                                Status::Danger.icon(),
                                t!("formula.error")
                            ))
                            .color(t.danger),
                        );
                        ui.label(egui::RichText::new(error).color(t.ink));
                    });
                } else if !self.formula_editor_state.formula.is_empty() {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {}",
                            Status::Success.icon(),
                            t!("formula.formula_valid")
                        ))
                        .color(t.success),
                    );
                }

                ui.add_space(8.0);

                // Unit and description in a row
                ui.horizontal(|ui| {
                    ui.label(label(t!("formula.unit")));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.formula_editor_state.unit)
                            .hint_text(t!("formula.unit_hint"))
                            .desired_width(100.0),
                    );

                    ui.add_space(16.0);

                    ui.label(label(t!("formula.description")));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.formula_editor_state.description)
                            .hint_text(t!("formula.description_hint"))
                            .desired_width(ui.available_width() - 20.0),
                    );
                });

                ui.add_space(8.0);

                // The result over the whole log
                if let Some(preview) = &self.formula_editor_state.preview {
                    ui.add_space(space::SPACE_2);
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(t!(
                                "formula.preview_records",
                                count = preview.records
                            ))
                            .strong(),
                        );
                        ui.add_space(space::SPACE_2);
                        for (name, value) in [
                            (t!("formula.min"), preview.min),
                            (t!("formula.avg"), preview.mean),
                            (t!("formula.max"), preview.max),
                        ] {
                            ui.label(
                                egui::RichText::new(name)
                                    .text_style(fonts::text_style(style::DATA_SM))
                                    .color(t.ink_subtle),
                            );
                            ui.label(
                                egui::RichText::new(format!("{value:.2}"))
                                    .text_style(fonts::text_style(style::DATA))
                                    .color(t.ink),
                            );
                            ui.add_space(space::SPACE_2);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(t!("formula.first_values"))
                                .small()
                                .color(t.ink_subtle),
                        );
                        let first: Vec<String> =
                            preview.first.iter().map(|v| format!("{v:.2}")).collect();
                        let more = if preview.records > preview.first.len() {
                            ", \u{2026}"
                        } else {
                            ""
                        };
                        ui.label(
                            egui::RichText::new(format!("{}{more}", first.join(", ")))
                                .text_style(fonts::text_style(style::DATA))
                                .color(t.ink_muted),
                        );
                    });
                }

                ui.add_space(space::SPACE_4);
                ui.separator();
                ui.add_space(space::SPACE_2);

                // Why Save is off, in words on the screen and not only on hover
                let block = self.formula_save_block();
                if let Some(reason) = &block {
                    ui.label(
                        egui::RichText::new(format!("{} {reason}", Status::Warning.icon()))
                            .small()
                            .color(t.ink_muted),
                    );
                    ui.add_space(space::SPACE_1);
                }

                // Footer, right-aligned: the primary action, then the others. With a log open
                // the primary saves the channel and shows it; with none it can only be saved.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let reason = block.clone().unwrap_or_default();
                    let can_save = block.is_none();
                    if file_idx.is_some() {
                        if components::disabled_reason(ui, can_save, reason.as_str(), |ui| {
                            components::button(ui, Kind::Primary, None, t!("formula.save_add"))
                        })
                        .on_hover_text(t!("formula.save_add_tip"))
                        .clicked()
                        {
                            save = Some(SaveAs::Chart);
                        }
                        if components::disabled_reason(ui, can_save, reason.as_str(), |ui| {
                            components::button(
                                ui,
                                Kind::Secondary,
                                None,
                                t!("formula.save_library"),
                            )
                        })
                        .clicked()
                        {
                            save = Some(SaveAs::Library);
                        }
                    } else if components::disabled_reason(ui, can_save, reason.as_str(), |ui| {
                        components::button(ui, Kind::Primary, None, t!("formula.save_library"))
                    })
                    .clicked()
                    {
                        save = Some(SaveAs::Library);
                    }
                    if components::button(ui, Kind::Ghost, None, t!("formula.cancel")).clicked() {
                        self.formula_editor_state.close();
                    }
                });
            });

        // Handle save action (outside of window closure to avoid borrow issues)
        if let Some(how) = save {
            self.save_formula_editor(how);
        }

        components::finish_window(
            ctx,
            window_response.as_ref().map(|r| &r.response),
            &mut open,
        );
        if !open {
            self.formula_editor_state.close();
        }
    }

    /// Check the editor's formula against the active log and work out its preview over the
    /// whole log. With no log open only the syntax and the names can be checked.
    pub(crate) fn validate_current_formula(&mut self) {
        let formula = self.formula_editor_state.formula.clone();
        let file = self
            .active_tab
            .and_then(|idx| self.files.get(self.tabs[idx].file_index));
        let log_id = file.map(|file| file.load_id);

        let (error, preview) = if formula.is_empty() {
            (None, None)
        } else {
            match file {
                Some(file) => match validate_for_log(&formula, &file.log) {
                    Ok(()) => {
                        let names: Vec<String> =
                            file.log.channels.iter().map(|c| c.name()).collect();
                        let refs = extract_channel_references(&formula);
                        let values = build_channel_bindings(&refs, &names)
                            .and_then(|bindings| evaluate_for_log(&formula, &bindings, &file.log));
                        (None, values.ok().and_then(|v| FormulaPreview::of(&v)))
                    }
                    Err(e) => (Some(e), None),
                },
                None => (validate_formula(&formula, &[]).err(), None),
            }
        };
        let state = &mut self.formula_editor_state;
        state.validation_error = error;
        state.preview = preview;
        state.checked = Some((formula, log_id));
    }

    /// Save the editor's template to the library and close the editor. `SaveAs::Chart` also
    /// applies it to the active log and puts it on the chart.
    pub(crate) fn save_formula_editor(&mut self, how: SaveAs) {
        let state = &self.formula_editor_state;
        let (name, formula) = (state.name.trim().to_string(), state.formula.clone());
        let (unit, description) = (state.unit.clone(), state.description.clone());

        let edited = state
            .editing_template_id
            .clone()
            .and_then(|id| self.computed_library.find_template_mut(&id))
            .map(|template| {
                template.name = name.clone();
                template.formula = formula.clone();
                template.unit = unit.clone();
                template.description = description.clone();
                template.touch();
                template.clone()
            });
        // A template deleted while its editor was open is saved as a new one
        let template = edited.unwrap_or_else(|| {
            let template = ComputedChannelTemplate::new(name, formula, unit, description);
            self.computed_library.add_template(template.clone());
            template
        });
        self.formula_editor_state.close();

        if let Err(e) = self.computed_library.save() {
            self.show_toast_error(&t!("toast.failed_to_save", error = e));
        } else if how == SaveAs::Library {
            self.show_toast_success(&t!("toast.channel_saved"));
        }
        if how == SaveAs::Chart {
            match self.put_template_on_chart(&template) {
                Ok(()) => self.show_toast_success(&t!(
                    "toast.channel_saved_added",
                    name = template.name.as_str()
                )),
                Err(reason) => {
                    // The template is in the library; only the chart did not take it
                    self.show_toast_success(&t!("toast.channel_saved"));
                    self.show_chart_full(&reason);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    #[test]
    fn an_insert_goes_in_at_the_caret() {
        let mut formula = String::from("RPM  2");
        // Caret between the two spaces
        assert_eq!(insert_at(&mut formula, Some((4, 4)), "*"), 5);
        assert_eq!(formula, "RPM * 2");
        // No caret yet: the end
        assert_eq!(insert_at(&mut formula, None, " + 1"), 11);
        assert_eq!(formula, "RPM * 2 + 1");
        // A caret past the end is the end
        insert_at(&mut formula, Some((99, 99)), "!");
        assert_eq!(formula, "RPM * 2 + 1!");
    }

    #[test]
    fn a_selection_is_replaced_and_a_function_goes_round_it() {
        let mut formula = String::from("RPM + MAP");
        // "MAP" selected backwards (primary before secondary)
        assert_eq!(insert_at(&mut formula, Some((9, 6)), "TPS"), 9);
        assert_eq!(formula, "RPM + TPS");
        assert_eq!(insert_at(&mut formula, Some((0, 3)), "abs("), 8);
        assert_eq!(formula, "abs(RPM) + TPS");
        // No selection: only the opener
        insert_at(&mut formula, Some((0, 0)), "sqrt(");
        assert_eq!(formula, "sqrt(abs(RPM) + TPS");
    }

    #[test]
    fn the_caret_counts_characters_not_bytes() {
        let mut formula = String::from("\"Lambda λ\" ");
        assert_eq!(insert_at(&mut formula, Some((11, 11)), "* 2"), 14);
        assert_eq!(formula, "\"Lambda λ\" * 2");
    }

    #[test]
    fn the_preview_is_over_the_whole_log() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        let records = app.files[0].log.record_count();
        let name = app.files[0].log.channels[0].name();
        let reference = channel_ref(&name).unwrap();
        app.formula_editor_state.open_new();
        app.formula_editor_state.formula = format!("{reference} * 0 + 3");
        app.validate_current_formula();
        let preview = app.formula_editor_state.preview.clone().unwrap();
        assert_eq!(preview.records, records);
        assert!(records > 100, "the old preview stopped at 100 records");
        assert_eq!((preview.min, preview.mean, preview.max), (3.0, 3.0, 3.0));
        assert_eq!(preview.first.len(), FormulaPreview::FIRST);
    }

    #[test]
    fn save_is_blocked_with_a_reason_until_the_form_is_whole() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        app.formula_editor_state.open_new();
        assert_eq!(
            app.formula_save_block().unwrap(),
            t!("formula.save_needs_name")
        );
        app.formula_editor_state.name = "Double".into();
        assert_eq!(
            app.formula_save_block().unwrap(),
            t!("formula.save_needs_formula")
        );
        app.formula_editor_state.formula = "NoSuchChannel * 2".into();
        app.validate_current_formula();
        assert_eq!(
            app.formula_save_block().unwrap(),
            t!("formula.save_fix_error")
        );
        app.formula_editor_state.formula = "2 * 2".into();
        app.validate_current_formula();
        assert_eq!(app.formula_save_block(), None);
    }

    #[test]
    fn save_and_add_puts_the_channel_on_the_chart() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        let before = app.tabs[0].selected_channels.len();
        let log_channels = app.files[0].log.channels.len();
        app.formula_editor_state.open_new();
        app.formula_editor_state.name = "Four".into();
        app.formula_editor_state.formula = "2 * 2".into();
        app.validate_current_formula();
        app.save_formula_editor(SaveAs::Chart);

        assert!(!app.formula_editor_state.is_open);
        assert!(
            app.computed_library
                .templates
                .iter()
                .any(|t| t.name == "Four")
        );
        let applied = &app.file_computed_channels[&0];
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].cached_data.as_ref().unwrap()[0], 4.0);
        let tab = &app.tabs[0];
        assert_eq!(tab.selected_channels.len(), before + 1);
        assert_eq!(
            tab.selected_channels.last().unwrap().channel_index,
            log_channels
        );
    }

    #[test]
    fn save_to_library_changes_no_chart() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        let before = app.tabs[0].selected_channels.len();
        app.formula_editor_state.open_new();
        app.formula_editor_state.name = "Four".into();
        app.formula_editor_state.formula = "2 * 2".into();
        app.validate_current_formula();
        app.save_formula_editor(SaveAs::Library);
        assert!(
            app.computed_library
                .templates
                .iter()
                .any(|t| t.name == "Four")
        );
        assert!(!app.file_computed_channels.contains_key(&0));
        assert_eq!(app.tabs[0].selected_channels.len(), before);
    }

    #[test]
    fn an_edited_template_updates_its_channel_in_place() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        app.formula_editor_state.open_new();
        app.formula_editor_state.name = "Four".into();
        app.formula_editor_state.formula = "2 * 2".into();
        app.validate_current_formula();
        app.save_formula_editor(SaveAs::Chart);
        let selected = app.tabs[0].selected_channels.len();

        let template = app
            .computed_library
            .templates
            .iter()
            .find(|t| t.name == "Four")
            .unwrap()
            .clone();
        app.formula_editor_state.open_edit(&template);
        app.formula_editor_state.name = "Six".into();
        app.formula_editor_state.formula = "2 * 3".into();
        app.validate_current_formula();
        app.save_formula_editor(SaveAs::Chart);

        // One channel still, with the new name and values, and one line on the chart
        let applied = &app.file_computed_channels[&0];
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].name(), "Six");
        assert_eq!(applied[0].cached_data.as_ref().unwrap()[0], 6.0);
        let tab = &app.tabs[0];
        assert_eq!(tab.selected_channels.len(), selected);
        assert_eq!(tab.selected_channels.last().unwrap().channel.name(), "Six");
    }

    #[test]
    fn an_opened_template_is_checked_without_an_edit() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        let template = ComputedChannelTemplate::new(
            "Bad".into(),
            "NoSuchChannel * 2".into(),
            String::new(),
            String::new(),
        );
        app.formula_editor_state.open_edit(&template);
        assert!(app.formula_editor_state.validation_error.is_none());
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.render_formula_editor(ui.ctx())
        });
        out.textures_delta.clear();
        assert!(app.formula_editor_state.validation_error.is_some());
    }
}

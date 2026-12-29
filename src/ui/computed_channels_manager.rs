//! Computed Channels Manager UI.
//!
//! Provides a simplified window for users to manage their computed channel library
//! and apply computed channels to the active log file.

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::computed::{ComputedChannel, ComputedChannelTemplate};
use crate::expression::{build_channel_bindings, evaluate_for_log, extract_channel_references};
use crate::state::ToastType;
use crate::ui::components::{self, Kind, Status, icon};
use crate::ui::fonts::{self, style};
use crate::ui::formula_syntax;
use crate::ui::theme::{self, tokens::radius};
use crate::ui::undo::UndoSnapshot;

impl UltraLogApp {
    /// Delete a template from the library and offer Undo (F7). The channels already made
    /// from it stay.
    pub(crate) fn delete_computed_template(&mut self, id: &str) {
        let Some(index) = self
            .computed_library
            .templates
            .iter()
            .position(|t| t.id == id)
        else {
            return;
        };
        let template = self.computed_library.templates.remove(index);
        // Deleted here but not on disk: not a plain success
        let mut kind = ToastType::Success;
        if let Err(e) = self.computed_library.save() {
            self.show_toast_error(&t!("toast.library_save_failed", error = e));
            kind = ToastType::Warning;
        }
        let message = t!("computed.template_deleted", name = template.name.as_str());
        self.toast_with_undo(
            &message,
            kind,
            UndoSnapshot::ComputedTemplate {
                index,
                template: Box::new(template),
            },
        );
    }

    /// Render the computed channels manager window
    pub fn render_computed_channels_manager(&mut self, ctx: &egui::Context) {
        if !self.show_computed_channels_manager {
            return;
        }

        let mut open = true;

        let window_response = components::window(t!("computed.title"))
            // First open is centered; egui's default (0, 0) put the title bar
            // over the menu bar. The user can still drag it, and egui keeps
            // the moved position after that.
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .open(&mut open)
            .resizable(true)
            .default_width(500.0)
            .default_height(450.0)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                // Header with help button
                ui.horizontal(|ui| {
                    ui.heading(t!("computed.title"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Help button
                        let help_btn = ui.add(
                            egui::Button::new(
                                egui::RichText::new(icon::QUESTION)
                                    .text_style(egui::TextStyle::Body),
                            )
                            .min_size(egui::vec2(24.0, 24.0)),
                        );
                        if help_btn.clicked() {
                            self.show_computed_channels_help = !self.show_computed_channels_help;
                        }
                        help_btn.on_hover_text(t!("computed.show_help"));

                        if ui.button(t!("computed.new")).clicked() {
                            self.formula_editor_state.open_new();
                        }
                    });
                });

                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(t!("computed.description"))
                        .small()
                        .color(self.tokens.ink_subtle),
                );

                ui.add_space(8.0);

                // Quick Create section
                ui.label(
                    egui::RichText::new(t!("computed.quick_create"))
                        .small()
                        .strong(),
                );
                ui.add_space(4.0);
                // Each pattern asks for its channel first, then opens the editor filled in
                let channels = self.get_available_channel_names();
                let mut quick: Option<(usize, String)> = None;
                ui.horizontal_wrapped(|ui| {
                    for (i, pattern) in QUICK_PATTERNS.iter().enumerate() {
                        let name = t!(pattern.name);
                        ui.add_enabled_ui(!channels.is_empty(), |ui| {
                            ui.menu_button(format!("{name} {}", icon::CARET_DOWN), |ui| {
                                if let Some(channel) = quick_channel_menu(ui, &channels) {
                                    quick = Some((i, channel));
                                    ui.close();
                                }
                            })
                            .response
                            .on_hover_text(t!(pattern.hint))
                            .on_disabled_hover_text(t!("computed.quick_needs_file"));
                        });
                    }
                });
                if let Some((i, channel)) = quick {
                    let p = &QUICK_PATTERNS[i];
                    if !self.formula_editor_state.open_quick(
                        &t!(p.name),
                        p.formula,
                        &channel,
                        p.unit,
                        &t!(p.description),
                    ) {
                        self.show_toast_warning(&t!("computed.quick_bad_name", name = channel));
                    }
                }

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);

                // Search filter
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(t!(
                            "computed.your_library",
                            count = self.computed_library.templates.len()
                        ))
                        .heading()
                        .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.computed_channels_search)
                                .hint_text(format!(
                                    "{} {}",
                                    icon::MAGNIFYING_GLASS,
                                    t!("computed.search")
                                ))
                                .desired_width(120.0),
                        );
                    });
                });

                ui.add_space(4.0);

                // Library templates section
                if self.computed_library.templates.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(20.0);
                        ui.label(
                            egui::RichText::new(t!("computed.no_channels"))
                                .color(self.tokens.ink_subtle),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(t!("computed.get_started"))
                                .color(self.tokens.ink_subtle)
                                .small(),
                        );
                        ui.add_space(20.0);
                    });
                } else {
                    // Collect actions to perform after rendering
                    let mut template_to_edit: Option<String> = None;
                    let mut template_to_delete: Option<String> = None;
                    let mut template_to_apply: Option<ComputedChannelTemplate> = None;
                    let mut template_to_duplicate: Option<ComputedChannelTemplate> = None;

                    let search_lower = self.computed_channels_search.to_lowercase();

                    egui::ScrollArea::vertical()
                        .id_salt("library_templates_scroll")
                        .show(ui, |ui| {
                            for template in &self.computed_library.templates {
                                // Filter by search
                                if !search_lower.is_empty() {
                                    let matches = template
                                        .name
                                        .to_lowercase()
                                        .contains(&search_lower)
                                        || template.formula.to_lowercase().contains(&search_lower)
                                        || template.category.to_lowercase().contains(&search_lower);
                                    if !matches {
                                        continue;
                                    }
                                }

                                self.render_template_card(
                                    ui,
                                    template,
                                    &mut template_to_edit,
                                    &mut template_to_delete,
                                    &mut template_to_apply,
                                    &mut template_to_duplicate,
                                );
                                ui.add_space(4.0);
                            }
                        });

                    // Process actions after rendering
                    if let Some(id) = template_to_edit
                        && let Some(template) = self.computed_library.find_template(&id)
                    {
                        self.formula_editor_state.open_edit(template);
                    }

                    if let Some(id) = template_to_delete {
                        self.delete_computed_template(&id);
                    }

                    if let Some(ref template) = template_to_apply {
                        self.apply_computed_channel_template(template);
                    }

                    if let Some(ref template) = template_to_duplicate {
                        let mut new_template = template.clone();
                        new_template.id = uuid::Uuid::new_v4().to_string();
                        new_template.name = format!("{} ({})", template.name, t!("computed.copy"));
                        new_template.is_builtin = false;
                        self.computed_library.add_template(new_template);
                        let _ = self.computed_library.save();
                        self.show_toast_success(&t!("toast.template_duplicated"));
                    }
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                // Applied channels section (for current file)
                self.render_applied_channels_section(ui);
            });

        // Render help popup if open
        if self.show_computed_channels_help {
            self.render_computed_channels_help(ctx);
        }

        components::finish_window(
            ctx,
            window_response.as_ref().map(|r| &r.response),
            &mut open,
        );
        if !open {
            self.show_computed_channels_manager = false;
        }
    }

    /// Render a single template card with cleaner layout
    #[allow(clippy::too_many_arguments)]
    fn render_template_card(
        &self,
        ui: &mut egui::Ui,
        template: &ComputedChannelTemplate,
        template_to_edit: &mut Option<String>,
        template_to_delete: &mut Option<String>,
        template_to_apply: &mut Option<ComputedChannelTemplate>,
        template_to_duplicate: &mut Option<ComputedChannelTemplate>,
    ) {
        let t = self.tokens;
        egui::Frame::NONE
            .fill(t.bg_raised)
            .stroke(egui::Stroke::new(1.0, t.line))
            .corner_radius(egui::CornerRadius::same(radius::RADIUS_MD))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Template info
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            // The magenta italic ƒ marks a computed channel everywhere.
                            ui.label(
                                egui::RichText::new("\u{0192}")
                                    .text_style(egui::TextStyle::Body)
                                    .family(egui::FontFamily::Name(
                                        fonts::DISPLAY_BOLD_ITALIC.into(),
                                    ))
                                    .color(t.magenta),
                            );
                            ui.label(
                                egui::RichText::new(&template.name)
                                    .text_style(egui::TextStyle::Heading)
                                    .color(t.ink),
                            );
                            if !template.unit.is_empty() {
                                ui.label(
                                    egui::RichText::new(&template.unit)
                                        .text_style(fonts::text_style(style::DATA_SM))
                                        .color(t.ink_subtle),
                                );
                            }
                            if template.is_builtin {
                                ui.label(
                                    egui::RichText::new(icon::STAR)
                                        .family(egui::FontFamily::Name(fonts::PHOSPHOR_FILL.into()))
                                        .color(t.gold),
                                )
                                .on_hover_text(t!("computed.builtin_template"));
                            }
                        });
                        ui.label(
                            egui::RichText::new(&template.formula)
                                .text_style(fonts::text_style(style::DATA))
                                .color(t.ink_muted),
                        );
                    });

                    // Buttons on the right
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Overflow menu for Edit/Delete/Duplicate
                        ui.menu_button(
                            egui::RichText::new(icon::DOTS_THREE).color(t.ink_muted),
                            |ui| {
                                if ui.button(t!("common.edit")).clicked() {
                                    *template_to_edit = Some(template.id.clone());
                                    ui.close();
                                }
                                if ui.button(t!("common.duplicate")).clicked() {
                                    *template_to_duplicate = Some(template.clone());
                                    ui.close();
                                }
                                ui.separator();
                                if ui
                                    .button(
                                        egui::RichText::new(t!("common.delete")).color(t.danger),
                                    )
                                    .clicked()
                                {
                                    *template_to_delete = Some(template.id.clone());
                                    ui.close();
                                }
                            },
                        );

                        if self.active_tab.is_some()
                            && components::button_sm(ui, Kind::Secondary, None, t!("common.apply"))
                                .clicked()
                        {
                            *template_to_apply = Some(template.clone());
                        }
                    });
                });
            });
    }

    fn render_applied_channels_section(&mut self, ui: &mut egui::Ui) {
        if let Some(tab_idx) = self.active_tab {
            let file_idx = self.tabs[tab_idx].file_index;
            let applied_count = self
                .file_computed_channels
                .get(&file_idx)
                .map(|c| c.len())
                .unwrap_or(0);

            ui.label(
                egui::RichText::new(t!("computed.applied_to_file", count = applied_count))
                    .heading()
                    .strong(),
            );
            ui.add_space(4.0);

            if applied_count == 0 {
                ui.label(
                    egui::RichText::new(t!("computed.apply_templates_hint"))
                        .color(self.tokens.ink_subtle)
                        .small(),
                );
            } else {
                let mut channel_to_remove: Option<usize> = None;
                let mut channel_to_select: Option<usize> = None;

                if let Some(channels) = self.file_computed_channels.get(&file_idx) {
                    for (idx, channel) in channels.iter().enumerate() {
                        egui::Frame::NONE
                            .fill(self.tokens.bg_raised)
                            .corner_radius(egui::CornerRadius::same(radius::RADIUS_SM))
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    // Status indicator
                                    let (status, word) = if channel.is_valid() {
                                        (Status::Success, t!("formula.formula_valid"))
                                    } else {
                                        (Status::Danger, t!("formula.error"))
                                    };
                                    ui.label(
                                        egui::RichText::new(status.icon())
                                            .color(status.color(&self.tokens)),
                                    )
                                    .on_hover_text(word);

                                    ui.label(
                                        egui::RichText::new(format!("\u{0192} {}", channel.name()))
                                            .text_style(egui::TextStyle::Body)
                                            .color(self.tokens.ink),
                                    );

                                    if let Some(error) = &channel.error {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} {error}",
                                                crate::ui::components::Status::Danger.icon()
                                            ))
                                            .small()
                                            .color(self.tokens.danger),
                                        );
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button("x")
                                                .on_hover_text(t!("common.remove"))
                                                .clicked()
                                            {
                                                channel_to_remove = Some(idx);
                                            }
                                            if channel.is_valid()
                                                && ui
                                                    .small_button(t!("computed.add_chart"))
                                                    .on_hover_text(t!("computed.add_to_chart"))
                                                    .clicked()
                                            {
                                                channel_to_select = Some(idx);
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(2.0);
                    }
                }

                if let Some(idx) = channel_to_remove {
                    self.remove_computed_channel(idx);
                }

                if let Some(idx) = channel_to_select {
                    self.add_computed_channel_to_chart(idx);
                }
            }
        } else {
            ui.label(
                egui::RichText::new(t!("computed.load_file_hint"))
                    .color(self.tokens.ink_subtle)
                    .small(),
            );
        }
    }

    /// Render the help popup with examples and syntax reference
    fn render_computed_channels_help(&mut self, ctx: &egui::Context) {
        let mut open = true;

        let window_response = components::window(t!("computed.help_title"))
            .open(&mut open)
            .resizable(false)
            .default_width(400.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(400.0)
                    .show(ui, |ui| {
                        // Channel References
                        ui.label(egui::RichText::new(t!("computed.help_channel_refs")).strong());
                        ui.add_space(4.0);
                        Self::help_row(ui, "RPM", &t!("computed.help_current_value"));
                        Self::help_row(
                            ui,
                            "\"Manifold Pressure\"",
                            &t!("computed.help_quoted_channel"),
                        );
                        Self::help_row(ui, "RPM[-1]", &t!("computed.help_prev_sample"));
                        Self::help_row(ui, "RPM[+2]", &t!("computed.help_samples_ahead"));
                        Self::help_row(ui, "RPM@-0.1s", &t!("computed.help_time_offset"));

                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(t!("computed.help_operators")).strong());
                        ui.add_space(4.0);
                        Self::help_row(ui, "+ - * /", &t!("computed.help_basic_math"));
                        Self::help_row(ui, "^", &t!("computed.help_power"));
                        Self::help_row(ui, "( )", &t!("computed.help_grouping"));
                        Self::help_row(ui, "< <= > >= == !=", &t!("computed.help_compare"));
                        Self::help_row(ui, "&& || !", &t!("computed.help_logic"));
                        Self::help_row(ui, "if(c, a, b)", &t!("computed.help_if"));

                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(t!("computed.help_functions")).strong());
                        ui.add_space(4.0);
                        Self::help_row(ui, "sin, cos, tan", &t!("computed.help_trig"));
                        Self::help_row(ui, "sqrt, abs", &t!("computed.help_sqrt_abs"));
                        Self::help_row(ui, "ln, log, exp", &t!("computed.help_log"));
                        Self::help_row(ui, "min, max", &t!("computed.help_minmax"));
                        Self::help_row(ui, "floor, ceil", &t!("computed.help_rounding"));
                        Self::help_row(ui, "smooth(x, 0.5)", &t!("computed.help_smooth"));
                        Self::help_row(ui, "rate(x, 0.5)", &t!("computed.help_rate"));

                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(t!("computed.help_power_title")).strong());
                        ui.add_space(4.0);
                        Self::help_row(
                            ui,
                            "accel_hp(speed, kg, 0.5)",
                            &t!("computed.help_accel_hp"),
                        );
                        Self::help_row(ui, "aero_hp(speed, cd, m2)", &t!("computed.help_aero_hp"));
                        Self::help_row(ui, "roll_hp(speed, kg, crr)", &t!("computed.help_roll_hp"));
                        Self::help_row(ui, "lb(1500)", &t!("computed.help_lb"));
                        for note in [
                            t!("computed.help_power_units"),
                            t!("computed.help_power_limits"),
                            t!("pulls.formula_note"),
                        ] {
                            ui.label(
                                egui::RichText::new(note)
                                    .small()
                                    .color(theme::current(ui.ctx()).ink_subtle),
                            );
                        }

                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(t!("computed.help_statistics")).strong());
                        ui.add_space(4.0);
                        Self::help_row(ui, "_mean_RPM", &t!("computed.help_mean"));
                        Self::help_row(ui, "_stdev_RPM", &t!("computed.help_stdev"));
                        Self::help_row(ui, "_min_RPM / _max_RPM", &t!("computed.help_min_max"));

                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(t!("computed.help_examples")).strong());
                        ui.add_space(4.0);
                        Self::example_row(ui, "RPM - RPM[-1]", &t!("computed.help_ex_rate"));
                        Self::example_row(
                            ui,
                            "if(RPM > 3000 && TPS > 80, AFR, 0)",
                            &t!("computed.help_ex_conditional"),
                        );
                        Self::example_row(
                            ui,
                            "(AFR - 14.7) / 14.7 * 100",
                            &t!("computed.help_ex_deviation"),
                        );
                        Self::example_row(
                            ui,
                            "(RPM - _mean_RPM) / _stdev_RPM",
                            &t!("computed.help_ex_zscore"),
                        );
                    });
            });

        components::finish_window(
            ctx,
            window_response.as_ref().map(|r| &r.response),
            &mut open,
        );
        if !open {
            self.show_computed_channels_help = false;
        }
    }

    fn help_row(ui: &mut egui::Ui, code: &str, description: &str) {
        let t = theme::current(ui.ctx());
        let font = fonts::text_style(style::DATA).resolve(ui.style());
        ui.horizontal(|ui| {
            ui.label(formula_syntax::layout(code, font, &t, f32::INFINITY));
            ui.label(egui::RichText::new("\u{2014}").color(t.ink_subtle));
            ui.label(egui::RichText::new(description).color(t.ink_muted));
        });
    }

    fn example_row(ui: &mut egui::Ui, formula: &str, description: &str) {
        let t = theme::current(ui.ctx());
        let font = fonts::text_style(style::DATA).resolve(ui.style());
        ui.label(formula_syntax::layout(
            formula,
            font,
            &t,
            ui.available_width(),
        ));
        ui.label(
            egui::RichText::new(format!("  {}", description))
                .small()
                .color(t.ink_subtle),
        );
    }

    /// A template's bindings and values for one file, or why it cannot be worked out there.
    fn evaluate_template(
        &self,
        file_idx: usize,
        template: &ComputedChannelTemplate,
    ) -> Result<(std::collections::HashMap<String, usize>, Vec<f64>), String> {
        let file = self
            .files
            .get(file_idx)
            .ok_or_else(|| t!("toast.no_file_selected").to_string())?;
        let available_channels: Vec<String> = file.log.channels.iter().map(|c| c.name()).collect();
        let refs = extract_channel_references(&template.formula);
        let bindings = build_channel_bindings(&refs, &available_channels)
            .map_err(|e| t!("toast.failed_to_apply", error = e).to_string())?;
        let data = evaluate_for_log(&template.formula, &bindings, &file.log)
            .map_err(|e| t!("toast.evaluation_failed", error = e).to_string())?;
        Ok((bindings, data))
    }

    pub fn apply_computed_channel_template(&mut self, template: &ComputedChannelTemplate) {
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return;
        };
        let file_idx = self.tabs[tab_idx].file_index;
        let (bindings, data) = match self.evaluate_template(file_idx, template) {
            Ok(done) => done,
            Err(reason) => {
                self.show_toast_error(&reason);
                return;
            }
        };

        // Create the computed channel
        let mut channel = ComputedChannel::from_template(template.clone());
        channel.channel_bindings = bindings;
        channel.cached_data = Some(data);

        // Add to file's computed channels
        self.file_computed_channels
            .entry(file_idx)
            .or_default()
            .push(channel);

        self.show_toast_success(&t!("toast.applied_template", name = template.name.as_str()));
    }

    /// Apply a template to the active log and put the channel on its chart: the formula
    /// editor's *Save and add to chart*. A channel this log already has from the same
    /// template (the template was edited) is worked out again in place, so the log never
    /// gets two channels from one template here. Room on the chart is checked before a
    /// channel is made, so a refusal leaves no channel behind. No toast: the caller reports.
    pub(crate) fn put_template_on_chart(
        &mut self,
        template: &ComputedChannelTemplate,
    ) -> Result<(), String> {
        let tab_idx = self
            .active_tab
            .ok_or_else(|| t!("toast.no_active_tab").to_string())?;
        let file_idx = self.tabs[tab_idx].file_index;
        let log_channels = self
            .files
            .get(file_idx)
            .ok_or_else(|| t!("toast.no_file_selected").to_string())?
            .log
            .channels
            .len();
        let existing = self.file_computed_channels.get(&file_idx).and_then(|list| {
            list.iter().position(|c| {
                c.template.id == template.id && c.source == crate::computed::ComputedSource::Formula
            })
        });
        let on_chart = existing.is_some_and(|i| {
            self.tabs[tab_idx]
                .selected_channels
                .iter()
                .any(|c| c.file_index == file_idx && c.channel_index == log_channels + i)
        });
        // A new channel is made only when the chart has room for it. A channel the log
        // already has is brought up to date first, whatever the chart says: the library
        // holds the new formula, and the log must not keep the old one under the same name.
        if existing.is_none() {
            self.computed_chart_place(tab_idx)?;
        }
        let (bindings, data) = self.evaluate_template(file_idx, template)?;

        let computed_idx = match existing {
            Some(i) => {
                let channel = &mut self.file_computed_channels.get_mut(&file_idx).unwrap()[i];
                channel.template = template.clone();
                channel.channel_bindings = bindings;
                channel.cached_data = Some(data);
                channel.error = None;
                // The values changed under the same channel index
                self.downsample_cache.clear();
                self.spectrum.clear();
                self.range_stats_cache.clear();
                self.minmax_cache.clear();
                self.scatter_histogram_cache.clear();
                self.histogram_grid_cache.clear();
                // A selected channel keeps a copy of the name, formula and unit: in every
                // tab here, and in the undo slot and the closed tab, which are dropped
                self.clear_undo();
                self.closed_tab = None;
                let info = crate::parsers::types::ComputedChannelInfo {
                    name: template.name.clone(),
                    formula: template.formula.clone(),
                    unit: template.unit.clone(),
                };
                for tab in &mut self.tabs {
                    for selected in &mut tab.selected_channels {
                        if selected.file_index == file_idx
                            && selected.channel_index == log_channels + i
                        {
                            selected.channel = crate::parsers::Channel::Computed(info.clone());
                        }
                    }
                }
                i
            }
            None => {
                let mut channel = ComputedChannel::from_template(template.clone());
                channel.channel_bindings = bindings;
                channel.cached_data = Some(data);
                let list = self.file_computed_channels.entry(file_idx).or_default();
                list.push(channel);
                list.len() - 1
            }
        };
        if on_chart {
            Ok(())
        } else {
            self.add_computed_to_chart(file_idx, computed_idx)
        }
    }

    /// Add a computed channel of the active tab's file to the chart, with the toast.
    pub(crate) fn add_computed_channel_to_chart(&mut self, computed_idx: usize) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };
        let file_idx = self.tabs[tab_idx].file_index;
        let Some(name) = self
            .file_computed_channels
            .get(&file_idx)
            .and_then(|list| list.get(computed_idx))
            .map(|c| c.name().to_string())
        else {
            return;
        };
        match self.add_computed_to_chart(file_idx, computed_idx) {
            Ok(()) => self.show_toast_success(&t!("toast.added_to_chart", name = name)),
            Err(reason) => self.show_chart_full(&reason),
        }
    }
}

/// A Quick Create pattern: `formula` marks its channel with `{channel}`.
struct QuickPattern {
    name: &'static str,
    hint: &'static str,
    description: &'static str,
    formula: &'static str,
    unit: &'static str,
}

const QUICK_PATTERNS: [QuickPattern; 3] = [
    QuickPattern {
        name: "computed.rate_of_change",
        hint: "computed.rate_of_change_hint",
        description: "computed.rate_of_change_desc",
        formula: "{channel} - {channel}[-1]",
        unit: "/sample",
    },
    QuickPattern {
        name: "computed.moving_avg",
        hint: "computed.moving_avg_hint",
        description: "computed.moving_avg_desc",
        formula: "({channel} + {channel}[-1] + {channel}[-2]) / 3",
        unit: "",
    },
    QuickPattern {
        name: "computed.deviation",
        hint: "computed.deviation_hint",
        description: "computed.deviation_desc",
        formula: "({channel} - 14.7) / 14.7 * 100",
        unit: "%",
    },
];

/// The channel list of a Quick Create menu, with a filter field. Returns the picked channel.
fn quick_channel_menu(ui: &mut egui::Ui, channels: &[String]) -> Option<String> {
    let id = ui.make_persistent_id("quick_create_filter");
    let mut filter = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
    ui.add(
        egui::TextEdit::singleline(&mut filter)
            .hint_text(t!("computed.quick_pick_channel"))
            .desired_width(220.0),
    )
    .request_focus();
    let needle = filter.to_lowercase();
    let mut picked = None;
    egui::ScrollArea::vertical()
        .max_height(260.0)
        .show(ui, |ui| {
            for name in channels
                .iter()
                .filter(|n| needle.is_empty() || n.to_lowercase().contains(&needle))
            {
                if ui.button(name).clicked() {
                    picked = Some(name.clone());
                }
            }
        });
    ui.data_mut(|d| match picked {
        Some(_) => d.remove_temp::<String>(id),
        None => {
            d.insert_temp(id, filter);
            None
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computed::{FormulaEditorState, quick_formula};

    /// D15: Quick Create opens the editor on a formula for the picked channel, never on the
    /// literal `{channel}` text.
    #[test]
    fn quick_create_fills_in_the_channel() {
        for p in &QUICK_PATTERNS {
            for channel in ["RPM", "Manifold Pressure", "e"] {
                let formula = quick_formula(p.formula, channel).unwrap();
                assert!(!formula.contains("{channel}"), "{formula}");
                assert!(
                    crate::expression::validate_formula(&formula, &[channel.to_string()]).is_ok(),
                    "{formula}"
                );
            }
        }
        assert_eq!(
            quick_formula(QUICK_PATTERNS[0].formula, "Manifold Pressure").unwrap(),
            "\"Manifold Pressure\" - \"Manifold Pressure\"[-1]"
        );

        let mut editor = FormulaEditorState::default();
        assert!(editor.open_quick("Rate of Change", QUICK_PATTERNS[0].formula, "RPM", "", ""));
        assert!(editor.is_open);
        assert_eq!(editor.formula, "RPM - RPM[-1]");
        assert_eq!(editor.name, "RPM Rate of Change");

        // A name no formula can reference opens nothing
        let mut editor = FormulaEditorState::default();
        assert!(!editor.open_quick("x", QUICK_PATTERNS[0].formula, "5\" pipe", "", ""));
        assert!(!editor.is_open);
    }
}

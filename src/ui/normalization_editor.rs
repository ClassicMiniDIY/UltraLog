//! The Channel names window (G9): one form that shows a channel of the user's logs under
//! another name. Until 4.2.0 it had two forms ("extend built-in" and "create new") that wrote
//! the same map, and the source name had to be typed from memory.

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::normalize::{get_builtin_mappings, normalize_channel_name_with_custom};
use crate::state::ToastType;
use crate::ui::components::{self, ChannelOption, ChannelPicker, Kind, Picked, Status};
use crate::ui::theme::tokens::space;
use crate::ui::undo::UndoSnapshot;

impl UltraLogApp {
    /// Remove every custom name mapping and offer Undo (F7).
    pub(crate) fn reset_name_mappings(&mut self) {
        self.names_changed();
        let before = std::mem::take(&mut self.custom_normalizations);
        let count = before.len();
        self.toast_with_undo(
            &t!("normalization.reset_done", count = count),
            ToastType::Success,
            UndoSnapshot::NameMappings(before),
        );
    }

    /// The names the app shows changed (a mapping, or the setting): everything that finds
    /// channels by name works them out again. Health and Pulls on their next draw; the
    /// starter views and the Histogram / Scatter starter buttons are forgotten for every log
    /// (until 4.2.0 only a Health refresh did that, so with *Check logs when they open* off
    /// they kept the old names). The table tools keep a role mapping the user may have
    /// picked by hand, so they are not touched.
    pub(crate) fn names_changed(&mut self) {
        self.health.stale = true;
        self.pulls.stale = true;
        let logs: Vec<u64> = self.files.iter().map(|f| f.load_id).collect();
        for load_id in logs {
            self.starter.forget(load_id);
        }
    }

    /// The name a channel has with the user's and the standard names, whatever the setting.
    fn mapped_name(&self, raw: &str) -> String {
        normalize_channel_name_with_custom(raw, Some(&self.custom_normalizations))
    }

    /// Open the Channel names window with the form filled in for one channel of a log:
    /// *Rename channel…* on a channel row or card. `raw` is the log's own name. The name
    /// shown now is the start of the new one, and its field has the focus.
    pub(crate) fn open_channel_names_for(&mut self, raw: &str) {
        // With the setting off the row shows the log's own name
        let shown = if self.field_normalization {
            self.mapped_name(raw)
        } else {
            raw.to_string()
        };
        self.norm_editor_custom_source = raw.to_string();
        self.norm_editor_custom_target = shown;
        self.norm_editor_focus_target = true;
        self.show_normalization_editor = true;
    }

    /// Why the form's *Add* is off, or `None` when it can add. An add that changes the name
    /// the channel has is allowed. That includes the channel's own log name as the target:
    /// it is how a standard name is turned off for one channel.
    pub(crate) fn name_mapping_block(&self) -> Option<String> {
        let source = self.norm_editor_custom_source.trim();
        let target = self.norm_editor_custom_target.trim();
        if source.is_empty() {
            Some(t!("normalization.add_needs_source").to_string())
        } else if target.is_empty() {
            Some(t!("normalization.add_needs_target").to_string())
        } else if self.mapped_name(source) != target {
            None
        } else if source == target {
            Some(t!("normalization.add_same").to_string())
        } else {
            Some(t!("normalization.add_exists").to_string())
        }
    }

    /// Add the form's mapping and clear the form. `false`, and nothing changes, while the
    /// form is not whole.
    pub(crate) fn add_name_mapping(&mut self) -> bool {
        if self.name_mapping_block().is_some() {
            return false;
        }
        let source = self.norm_editor_custom_source.trim().to_string();
        let target = self.norm_editor_custom_target.trim().to_string();
        self.names_changed();
        self.custom_normalizations
            .insert(source.to_lowercase(), target.clone());
        self.norm_editor_custom_source.clear();
        self.norm_editor_custom_target.clear();
        self.show_toast_success(&t!(
            "normalization.added",
            source = source.as_str(),
            target = target.as_str()
        ));
        true
    }

    /// Render the Channel names window
    pub fn render_normalization_editor(&mut self, ctx: &egui::Context) {
        if !self.show_normalization_editor {
            return;
        }

        let mut open = true;

        let window_response = components::window(t!("normalization.title"))
            // First open is centered; egui's default (0, 0) put the title bar
            // over the menu bar. The user can still drag it, and egui keeps
            // the moved position after that.
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .open(&mut open)
            .resizable(true)
            .default_width(550.0)
            .default_height(500.0)
            .order(egui::Order::Foreground) // Ensure window is on top of chart overlays
            .show(ctx, |ui| {
                let t = self.tokens;
                ui.label(
                    egui::RichText::new(t!("normalization.intro"))
                        .small()
                        .color(t.ink_subtle),
                );
                ui.add_space(space::SPACE_2);

                // A name added here shows nowhere while the setting is off
                if !self.field_normalization {
                    let turn_on = components::notice_inline(
                        ui,
                        Status::Warning,
                        &t!("normalization.off_lead"),
                        &t!("normalization.off_rest"),
                        |ui| {
                            components::button_sm(
                                ui,
                                Kind::Secondary,
                                None,
                                t!("normalization.turn_on"),
                            )
                            .clicked()
                        },
                    );
                    if turn_on {
                        self.field_normalization = true;
                        self.names_changed();
                    }
                    ui.add_space(space::SPACE_2);
                }

                self.render_name_mapping_form(ui);
                ui.add_space(space::SPACE_3);

                // --- The user's names ---
                if !self.custom_normalizations.is_empty() {
                    ui.separator();
                    ui.add_space(space::SPACE_1);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(t!("normalization.your_mappings")).strong());
                        ui.label(
                            egui::RichText::new(format!("({})", self.custom_normalizations.len()))
                                .color(t.ink_subtle),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button(t!("normalization.reset_defaults"))
                                .clicked()
                            {
                                self.reset_name_mappings();
                            }
                        });
                    });
                    ui.add_space(space::SPACE_1);

                    let mut to_remove: Option<String> = None;
                    let mut to_edit: Option<(String, String)> = None;

                    egui::ScrollArea::vertical()
                        .id_salt("custom_mappings_scroll")
                        .max_height(140.0)
                        .show(ui, |ui| {
                            egui::Grid::new("custom_mappings_grid")
                                .striped(true)
                                .num_columns(3)
                                .min_col_width(100.0)
                                .spacing([space::SPACE_4, space::SPACE_2])
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(t!("normalization.source_name"))
                                            .strong(),
                                    );
                                    ui.label(
                                        egui::RichText::new(t!("normalization.display_as"))
                                            .strong(),
                                    );
                                    ui.label("");
                                    ui.end_row();

                                    // Sort by target name for better organization
                                    let mut sorted: Vec<_> =
                                        self.custom_normalizations.iter().collect();
                                    sorted.sort_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(b.0)));

                                    for (source, target) in sorted {
                                        ui.label(source);
                                        ui.label(egui::RichText::new(target).color(t.ink));
                                        ui.horizontal(|ui| {
                                            if ui.small_button(t!("common.edit")).clicked() {
                                                to_edit = Some((source.clone(), target.clone()));
                                            }
                                            if ui.small_button(t!("common.remove")).clicked() {
                                                to_remove = Some(source.clone());
                                            }
                                        });
                                        ui.end_row();
                                    }
                                });
                        });

                    if let Some((source, target)) = to_edit {
                        self.norm_editor_custom_source = source;
                        self.norm_editor_custom_target = target;
                        self.norm_editor_focus_target = true;
                    }
                    if let Some(key) = to_remove {
                        self.names_changed();
                        self.custom_normalizations.remove(&key);
                    }
                }

                ui.add_space(space::SPACE_3);
                ui.separator();

                // Built-in names reference (collapsible)
                egui::CollapsingHeader::new(t!("normalization.builtin_reference"))
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(t!("normalization.builtin_description"))
                                .color(t.ink_subtle),
                        );
                        ui.add_space(space::SPACE_2);

                        egui::ScrollArea::vertical()
                            .id_salt("builtin_mappings_scroll")
                            .max_height(200.0)
                            .show(ui, |ui| {
                                for (normalized, sources) in &get_builtin_mappings() {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            egui::RichText::new(*normalized).strong().color(t.ink),
                                        );
                                        ui.label("\u{2190}");
                                        ui.label(
                                            egui::RichText::new(sources.join(", "))
                                                .color(t.ink_subtle),
                                        );
                                    });
                                    ui.add_space(2.0);
                                }
                            });
                    });
            });

        components::finish_window(
            ctx,
            window_response.as_ref().map(|r| &r.response),
            &mut open,
        );
        if !open {
            self.show_normalization_editor = false;
        }
    }

    /// The one form: the name in the log (typed, or picked from the open log), the name to
    /// show (typed, or a standard name) and *Add* with its reason while it is off.
    fn render_name_mapping_form(&mut self, ui: &mut egui::Ui) {
        const FIELD: f32 = 210.0;
        let t = self.tokens;
        let file_idx = self
            .active_tab
            .map(|i| self.tabs[i].file_index)
            .filter(|&i| i < self.files.len());
        let mut add = false;

        egui::Grid::new("name_mapping_form")
            .num_columns(3)
            .spacing([space::SPACE_2, space::SPACE_2])
            .show(ui, |ui| {
                ui.label(t!("normalization.source_name"));
                // `add_sized`: in a grid a field's `desired_width` is cut to the width the
                // column had, which left both fields a few characters wide
                let size = egui::vec2(FIELD, ui.spacing().interact_size.y);
                ui.add_sized(
                    size,
                    egui::TextEdit::singleline(&mut self.norm_editor_custom_source)
                        .hint_text(t!("normalization.source_hint")),
                );
                // The open log's channels, so the name need not be typed from memory
                match file_idx {
                    Some(file_idx) => {
                        let list = self.channel_list(file_idx, false);
                        let picked = list.pick(
                            ui,
                            |p| p.placeholder(t!("normalization.from_log")).width(150.0),
                            "name_mapping_from_log",
                            None,
                        );
                        if let Some(Some(index)) = picked {
                            self.norm_editor_custom_source =
                                self.files[file_idx].log.channels[index].name();
                            self.norm_editor_focus_target = true;
                        }
                    }
                    None => {
                        ui.label(
                            egui::RichText::new(t!("normalization.no_log"))
                                .small()
                                .color(t.ink_subtle),
                        );
                    }
                }
                ui.end_row();

                ui.label(t!("normalization.display_as"));
                let target = ui.add_sized(
                    size,
                    egui::TextEdit::singleline(&mut self.norm_editor_custom_target)
                        .hint_text(t!("normalization.custom_target_hint")),
                );
                if std::mem::take(&mut self.norm_editor_focus_target) {
                    target.request_focus();
                }
                if target.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    add = true;
                }
                // A standard name puts the channel where the tools look for it
                let standard: Vec<ChannelOption> = get_builtin_mappings()
                    .iter()
                    .map(|(name, _)| ChannelOption::new(*name))
                    .collect();
                let picked = ChannelPicker::new("name_mapping_standard", &standard, None)
                    .placeholder(t!("normalization.standard_names"))
                    .width(150.0)
                    .show(ui);
                if let Some(Picked::Channel(i)) = picked {
                    self.norm_editor_custom_target = standard[i].name.clone();
                }
                ui.end_row();
            });

        ui.add_space(space::SPACE_2);
        let block = self.name_mapping_block();
        ui.horizontal(|ui| {
            let reason = block.clone().unwrap_or_default();
            if components::disabled_reason(ui, block.is_none(), reason.as_str(), |ui| {
                components::button(ui, Kind::Primary, None, t!("common.add"))
            })
            .clicked()
            {
                add = true;
            }
            // The reason is on the screen once the user has started the form
            let started = !self.norm_editor_custom_source.trim().is_empty()
                || !self.norm_editor_custom_target.trim().is_empty();
            if let Some(reason) = block.as_ref().filter(|_| started) {
                ui.label(egui::RichText::new(reason).small().color(t.ink_muted));
            } else if let Some(old) = self
                .custom_normalizations
                .get(&self.norm_editor_custom_source.trim().to_lowercase())
            {
                ui.label(
                    egui::RichText::new(t!("normalization.replaces", old = old.as_str()))
                        .small()
                        .color(t.ink_muted),
                );
            }
        });
        if add {
            self.add_name_mapping();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    #[test]
    fn add_is_blocked_with_a_reason_until_the_form_is_whole() {
        let mut app = UltraLogApp::default();
        assert_eq!(
            app.name_mapping_block().unwrap(),
            t!("normalization.add_needs_source")
        );
        app.norm_editor_custom_source = " Sensor_XYZ ".into();
        assert_eq!(
            app.name_mapping_block().unwrap(),
            t!("normalization.add_needs_target")
        );
        app.norm_editor_custom_target = "Sensor_XYZ".into();
        assert_eq!(
            app.name_mapping_block().unwrap(),
            t!("normalization.add_same")
        );
        assert!(!app.add_name_mapping());
        assert!(app.custom_normalizations.is_empty());

        app.norm_editor_custom_target = " Oil Temp ".into();
        assert_eq!(app.name_mapping_block(), None);
        assert!(app.add_name_mapping());
        // Stored under the lowercase log name, without the spaces round either name
        assert_eq!(app.custom_normalizations["sensor_xyz"], "Oil Temp");
        assert!(app.norm_editor_custom_source.is_empty());
        assert!(app.norm_editor_custom_target.is_empty());
        assert!(app.health.stale && app.pulls.stale);

        // The same mapping again is refused; another target replaces it
        app.norm_editor_custom_source = "SENSOR_XYZ".into();
        app.norm_editor_custom_target = "Oil Temp".into();
        assert_eq!(
            app.name_mapping_block().unwrap(),
            t!("normalization.add_exists")
        );
        app.norm_editor_custom_target = "Gearbox Temp".into();
        assert!(app.add_name_mapping());
        assert_eq!(app.custom_normalizations.len(), 1);
        assert_eq!(app.custom_normalizations["sensor_xyz"], "Gearbox Temp");
    }

    #[test]
    fn a_channel_can_get_its_own_log_name_back() {
        // "Manifold Pressure" has the standard name "MAP"
        let mut app = UltraLogApp::default();
        app.field_normalization = true;
        let raw = "Manifold Pressure";
        let standard = normalize_channel_name_with_custom(raw, None);
        assert_ne!(standard, raw, "the test needs a name with a standard name");
        app.open_channel_names_for(raw);
        assert_eq!(app.norm_editor_custom_target, standard);
        // The standard name again changes nothing
        assert_eq!(
            app.name_mapping_block().unwrap(),
            t!("normalization.add_exists")
        );
        // The log's own name does: it turns the standard name off for this channel
        app.norm_editor_custom_target = raw.into();
        assert_eq!(app.name_mapping_block(), None);
        assert!(app.add_name_mapping());
        assert_eq!(
            normalize_channel_name_with_custom(raw, Some(&app.custom_normalizations)),
            raw
        );
    }

    #[test]
    fn a_name_change_forgets_the_starter_views() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        let load_id = app.files[0].load_id;
        app.starter.views.insert(load_id, Vec::new());
        app.norm_editor_custom_source = "Some Channel".into();
        app.norm_editor_custom_target = "Other Name".into();
        assert!(app.add_name_mapping());
        assert!(!app.starter.views.contains_key(&load_id));
    }

    #[test]
    fn rename_opens_the_form_filled_in() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        let raw = app.files[0].log.channels[0].name();
        app.open_channel_names_for(&raw);
        assert!(app.show_normalization_editor);
        assert_eq!(app.norm_editor_custom_source, raw);
        // The setting is off in a new app: the row shows the log's own name
        assert_eq!(app.norm_editor_custom_target, raw);
        assert!(app.norm_editor_focus_target);

        // The window draws, and the focus request is used up by the field
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.render_normalization_editor(ui.ctx())
        });
        out.textures_delta.clear();
        assert!(!app.norm_editor_focus_target);
    }

    #[test]
    fn a_renamed_channel_shows_under_the_new_name() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        app.field_normalization = true;
        let raw = app.files[0].log.channels[0].name();
        app.open_channel_names_for(&raw);
        app.norm_editor_custom_target = "My Own Name".into();
        assert!(app.add_name_mapping());
        let list = app.channel_list(0, false);
        let at = list.indices.iter().position(|&i| i == 0).unwrap();
        assert_eq!(list.options[at].name, "My Own Name");
    }
}

//! Tool Properties panel - dynamic panel that shows controls for the current tool.
//!
//! For Log Viewer: Shows channel selection (former channels panel)
//! For Histogram: Shows histogram controls (axes, grid, ranges, filters, etc.)
//! For Scatter Plot: Shows scatter plot controls

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::normalize::sort_channels_by_priority;
use crate::state::{ActiveTool, MAX_CHANNELS};
use crate::ui::components::{self, Kind, icon};
use crate::ui::fonts::{self, style};
use crate::ui::plot_style;
use crate::ui::theme::tokens::{radius, space, stroke};

impl UltraLogApp {
    /// Render the tool properties panel content (called from side_panel.rs)
    /// Routes to the appropriate sub-panel based on active_tool
    pub fn render_tool_properties_panel_content(&mut self, ui: &mut egui::Ui) {
        match self.active_tool {
            ActiveTool::LogViewer => self.render_log_viewer_properties(ui),
            ActiveTool::Histogram => self.render_histogram_properties(ui),
            ActiveTool::ScatterPlot => self.render_scatter_plot_properties(ui),
            ActiveTool::LambdaDelay
            | ActiveTool::AccelEnrich
            | ActiveTool::FuelCorrection
            | ActiveTool::KnockMap => self.render_table_tool_properties(ui),
            ActiveTool::Pulls => self.render_pulls_properties(ui),
            ActiveTool::Health => self.render_health_properties(ui),
        }
    }

    /// Render Log Viewer properties (channel selection)
    fn render_log_viewer_properties(&mut self, ui: &mut egui::Ui) {
        // Pre-compute scaled font sizes

        // Get active tab info including stacked mode
        let tab_info = self.active_tab.and_then(|tab_idx| {
            let tab = &self.tabs[tab_idx];
            if tab.file_index < self.files.len() {
                Some((
                    tab.file_index,
                    tab.channel_search.clone(),
                    tab.selected_channels.len(),
                    tab.stacked_mode,
                ))
            } else {
                None
            }
        });

        if let Some((tab_file, current_search, _, stacked_mode)) = tab_info {
            let Some(tab_idx) = self.active_tab else {
                return;
            };

            // Stacked Mode Toggle Section - Pill Style
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Plot mode").heading().strong());
                });
                ui.add_space(4.0);

                let mut stacked = stacked_mode;
                if components::segmented(
                    ui,
                    &mut stacked,
                    &[(false, "Single plot"), (true, "Stacked plots")],
                ) {
                    self.toggle_stacked_mode();
                }
                // Stacked plots have the switch in each plot's header
                if !stacked_mode {
                    ui.add_space(4.0);
                    let mut same = self.tabs[tab_idx].single_same_scale;
                    if components::checkbox(ui, &mut same, t!("chart.same_scale"))
                        .on_hover_text(t!("chart.same_scale_tooltip"))
                        .changed()
                    {
                        self.tabs[tab_idx].single_same_scale = same;
                    }
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            self.render_starter_views_section(ui);

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            self.render_find(ui, tab_idx);

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            self.render_markers(ui, tab_idx);

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            self.render_plot_layouts(ui, tab_idx);

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            self.render_compare_row(ui, tab_idx);

            // The list shows log A's channels, or a compared log's with the A | B | C switch.
            let file_index = match self.tabs[tab_idx].list_file {
                Some(f) if self.tabs[tab_idx].other(f).is_some() && f < self.files.len() => f,
                _ => tab_file,
            };
            let channel_count = self.files[file_index].log.channels.len();
            let selected_count = self.tabs[tab_idx].total_channel_units();

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            // Computed Channels button
            if components::button(
                ui,
                Kind::Secondary,
                Some("\u{0192}"),
                t!("channels.computed_channels"),
            )
            .on_hover_text(t!("channels.computed_channels_tooltip"))
            .clicked()
            {
                self.show_computed_channels_manager = true;
            }

            ui.add_space(8.0);

            // Search box
            let mut search_text = current_search;
            let mut search_changed = false;
            egui::Frame::NONE
                .fill(self.tokens.bg_raised)
                .corner_radius(4)
                .inner_margin(egui::vec2(8.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(icon::MAGNIFYING_GLASS)
                                .text_style(egui::TextStyle::Body)
                                .color(self.tokens.ink_subtle),
                        );
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut search_text)
                                .hint_text(t!("channels.search_hint"))
                                .desired_width(f32::INFINITY)
                                .frame(egui::Frame::NONE),
                        );
                        search_changed = response.changed();
                    });
                });

            if search_changed {
                self.set_channel_search(search_text.clone());
            }

            ui.add_space(4.0);

            // Channel count
            ui.label(
                egui::RichText::new(t!(
                    "channels.selected_count",
                    selected = selected_count,
                    max = MAX_CHANNELS,
                    total = channel_count
                ))
                .small()
                .color(self.tokens.ink_subtle),
            );

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            // Render appropriate view based on mode
            if stacked_mode {
                self.render_stacked_plot_list(ui, file_index, &search_text);
            } else {
                self.render_channel_list_compact(ui, file_index, &search_text);
            }
        } else {
            // No file selected
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new(icon::TRAY)
                        .text_style(crate::ui::fonts::text_style(
                            crate::ui::fonts::style::HEADLINE,
                        ))
                        .color(self.tokens.ink_subtle),
                );
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(t!("channels.no_file_selected"))
                        .text_style(egui::TextStyle::Body)
                        .color(self.tokens.ink_muted),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(t!("channels.load_file_to_view"))
                        .small()
                        .color(self.tokens.ink_subtle),
                );
            });
        }
    }

    /// Plot layouts (issue #124): pick a saved layout and apply or delete it, or save this
    /// tab's plots and channels under a name.
    fn render_plot_layouts(&mut self, ui: &mut egui::Ui, tab_idx: usize) {
        // Forget a pick whose layout is gone (deleted, or a different file on disk).
        if let Some(name) = &self.selected_plot_layout
            && self.plot_layouts.find(name).is_none()
        {
            self.selected_plot_layout = None;
        }
        let names = self.plot_layouts.names();
        let action = saved_library_section(
            ui,
            self.tokens.ink_subtle,
            "layouts",
            ("plot_layout", self.tabs[tab_idx].id),
            &names,
            &mut self.selected_plot_layout,
            &mut self.confirm_delete_layout,
            &mut self.plot_layout_name,
        );
        match action {
            Some(LibraryAction::Apply(name)) => self.apply_saved_plot_layout(&name),
            Some(LibraryAction::Delete(name)) => self.delete_plot_layout(&name),
            // The name field is cleared only when the save went into the library.
            Some(LibraryAction::Save(name)) if self.save_plot_layout(&name) => {
                self.plot_layout_name.clear()
            }
            Some(LibraryAction::Save(_)) | None => {}
        }
    }

    /// Histogram templates (issue #154): pick a saved template and apply or delete it, or save
    /// this tab's histogram setup under a name.
    fn render_histogram_templates(&mut self, ui: &mut egui::Ui, tab_idx: usize) {
        if let Some(name) = &self.selected_histogram_template
            && self.histogram_templates.find(name).is_none()
        {
            self.selected_histogram_template = None;
        }
        let names = self.histogram_templates.names();
        let action = saved_library_section(
            ui,
            self.tokens.ink_subtle,
            "histogram_templates",
            ("histogram_template", self.tabs[tab_idx].id),
            &names,
            &mut self.selected_histogram_template,
            &mut self.confirm_delete_histogram_template,
            &mut self.histogram_template_name,
        );
        match action {
            Some(LibraryAction::Apply(name)) => self.apply_saved_histogram_template(&name),
            Some(LibraryAction::Delete(name)) => self.delete_histogram_template(&name),
            // The name field is cleared only when the save went into the library.
            Some(LibraryAction::Save(name)) if self.save_histogram_template(&name) => {
                self.histogram_template_name.clear()
            }
            Some(LibraryAction::Save(_)) | None => {}
        }
    }

    /// The Compare row (issue #98, roadmap 4.0 item 11): one line per compared log (letter,
    /// file, offset, Align at cursor, remove), *Add log…* while the tab has room, and the
    /// A | B | C switch for the channel list.
    fn render_compare_row(&mut self, ui: &mut egui::Ui, tab_idx: usize) {
        let tab = &self.tabs[tab_idx];
        let tab_file = tab.file_index;
        let mut logs: Vec<(usize, crate::state::LogRole)> =
            tab.others.iter().map(|o| (o.file_index, o.role)).collect();
        logs.sort_by_key(|l| l.1);
        let can_add = tab.next_role().is_some();
        let addable: Vec<(usize, String)> = self
            .files
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != tab_file && tab.other(*i).is_none())
            .map(|(i, f)| (i, f.name.clone()))
            .collect();

        ui.label(egui::RichText::new(t!("compare.title")).heading().strong());
        ui.add_space(4.0);

        let mut remove = None;
        for &(file, role) in &logs {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(role.letter())
                        .monospace()
                        .strong()
                        .color(self.tokens.ink),
                );
                let name = self.files.get(file).map_or("", |f| f.name.as_str());
                ui.add(egui::Label::new(name).truncate())
                    .on_hover_text(name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if components::icon_button(ui, icon::X, t!("compare.remove_log")).clicked() {
                        remove = Some(file);
                    }
                });
            });
            self.render_compare_offset(ui, tab_idx, file, role);
            ui.add_space(6.0);
        }
        if let Some(file) = remove {
            self.remove_compare_file(tab_idx, file);
        }

        let mut add: Option<usize> = None;
        let mut open_file = false;
        if can_add {
            egui::ComboBox::from_id_salt(("compare_add", self.tabs[tab_idx].id))
                .selected_text(t!("compare.add_log"))
                .width(ui.available_width() - space::SPACE_2)
                .truncate()
                .show_ui(ui, |ui| {
                    for (i, name) in &addable {
                        if ui.selectable_label(false, name).clicked() {
                            add = Some(*i);
                        }
                    }
                    if !addable.is_empty() {
                        ui.separator();
                    }
                    if ui
                        .selectable_label(false, t!("compare.open_file"))
                        .clicked()
                    {
                        open_file = true;
                    }
                });
        }

        if !logs.is_empty() {
            ui.add_space(4.0);
            let mut list = self.tabs[tab_idx].list_file;
            // Letters only, so A reads like B and C
            let mut options: Vec<(Option<usize>, &str)> = vec![(None, "A")];
            for (file, role) in &logs {
                options.push((Some(*file), role.letter()));
            }
            if components::segmented(ui, &mut list, &options) {
                self.tabs[tab_idx].list_file = list;
            }
            ui.label(
                egui::RichText::new(t!("compare.hint"))
                    .small()
                    .color(self.tokens.ink_subtle),
            );
        } else if addable.is_empty() {
            ui.label(
                egui::RichText::new(t!("compare.no_other_files"))
                    .small()
                    .color(self.tokens.ink_subtle),
            );
        }

        if let Some(file) = add {
            self.add_compare_log(tab_idx, file);
        }
        if open_file {
            self.pick_compare_file(tab_idx);
        }
    }

    /// A compared log's time offset (D3): a seconds field, nudge buttons, Reset, and Align at
    /// cursor.
    fn render_compare_offset(
        &mut self,
        ui: &mut egui::Ui,
        tab_idx: usize,
        file: usize,
        role: crate::state::LogRole,
    ) {
        let tab = &self.tabs[tab_idx];
        let Some(other) = tab.other(file) else {
            return;
        };
        let stored = other.offset_s;
        let mut offset = stored;
        let picking = tab.align.as_ref().is_some_and(|a| a.file_index == file);
        let has_cursor = tab.cursor_time.is_some();

        ui.push_id(("compare_offset", role), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(t!("compare.offset_of", log = role.letter()))
                        .text_style(egui::TextStyle::Body),
                );
                // Rounded to 3 decimals before it is stored, so a typed 4th decimal would not
                // round-trip: number_field keeps the typed text intact (issue #152).
                components::number_field(
                    ui,
                    egui::DragValue::new(&mut offset)
                        .speed(0.01)
                        .fixed_decimals(2)
                        .suffix(" s"),
                )
                .on_hover_text(t!("compare.offset_hint"));
            });
            ui.horizontal(|ui| {
                for (label, step) in [("−1", -1.0), ("−0.1", -0.1), ("+0.1", 0.1), ("+1", 1.0)]
                {
                    if components::button_sm(ui, Kind::Secondary, None, label).clicked() {
                        offset += step;
                    }
                }
                if components::button_sm(ui, Kind::Ghost, None, t!("compare.reset")).clicked() {
                    offset = 0.0;
                }
            });
            // Round away float drift from the nudges (0.1 steps).
            let offset = (offset * 1000.0).round() / 1000.0;
            if offset != stored {
                self.set_compare_offset(tab_idx, file, offset);
            }

            ui.add_space(4.0);
            if picking {
                components::notice(
                    ui,
                    components::Status::Info,
                    &t!("compare.align_pick_of", log = role.letter()),
                    &t!("compare.align_pick_rest"),
                );
                if components::button(ui, Kind::Ghost, Some(icon::X), t!("compare.align_cancel"))
                    .clicked()
                {
                    self.cancel_alignment(tab_idx);
                }
            } else {
                let response = ui
                    .add_enabled_ui(has_cursor, |ui| {
                        components::button(
                            ui,
                            Kind::Secondary,
                            Some(icon::CROSSHAIR),
                            t!("compare.align"),
                        )
                    })
                    .inner
                    .on_hover_text(t!("compare.align_hint_of", log = role.letter()))
                    .on_disabled_hover_text(t!("compare.align_no_cursor"));
                if response.clicked() {
                    self.start_alignment(tab_idx, file);
                }
            }
        });
    }

    /// The native file dialog for "Open file…" in the Compare row.
    pub fn pick_compare_file(&mut self, tab_idx: usize) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Log Files", crate::state::SUPPORTED_EXTENSIONS)
            .pick_file()
        {
            self.open_compare_file(tab_idx, path);
        }
    }

    /// Render the channel list in compact form
    fn render_channel_list_compact(&mut self, ui: &mut egui::Ui, file_index: usize, search: &str) {
        let search_lower = search.to_lowercase();

        let mut channel_to_add: Option<(usize, usize)> = None;
        let mut channel_to_remove: Option<usize> = None;

        let file = &self.files[file_index];
        let sorted_channels = sort_channels_by_priority(
            file.log.channels.len(),
            |idx| file.log.channels[idx].name(),
            self.field_normalization,
            Some(&self.custom_normalizations),
        );

        let channel_names: Vec<String> = (0..file.log.channels.len())
            .map(|idx| file.log.channels[idx].name())
            .collect();

        let channels_with_data = &file.channels_with_data;
        let (channels_with, channels_without): (Vec<_>, Vec<_>) = sorted_channels
            .into_iter()
            .partition(|(idx, _, _)| channels_with_data[*idx]);

        let selected_channels = self.get_selected_channels().to_vec();

        let render_channel = |ui: &mut egui::Ui,
                              channel_index: usize,
                              display_name: &str,
                              is_empty: bool,
                              channel_to_add: &mut Option<(usize, usize)>,
                              channel_to_remove: &mut Option<usize>| {
            let original_name = &channel_names[channel_index];

            if !search_lower.is_empty()
                && !original_name.to_lowercase().contains(&search_lower)
                && !display_name.to_lowercase().contains(&search_lower)
            {
                return;
            }

            let selected_idx = selected_channels
                .iter()
                .position(|c| c.file_index == file_index && c.channel_index == channel_index);
            let is_selected = selected_idx.is_some();

            let t = self.tokens;
            let text_color = if is_empty { t.ink_disabled } else { t.ink };
            let row_height = 28.0;
            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), row_height),
                egui::Sense::click(),
            );
            let painter = ui.painter();
            let corner = egui::CornerRadius::same(radius::RADIUS_MD);
            if is_selected {
                painter.rect_filled(rect, corner, t.bg_active);
            } else if response.hovered() {
                painter.rect_filled(rect, corner, t.bg_hover);
            }

            // Checkbox (same look as components::checkbox)
            let boxr = egui::Rect::from_center_size(
                egui::pos2(rect.left() + space::SPACE_2 + 8.0, rect.center().y),
                egui::vec2(16.0, 16.0),
            );
            let box_corner = egui::CornerRadius::same(radius::RADIUS_XS + 1);
            if is_selected {
                painter.rect_filled(boxr, box_corner, t.cyan);
                painter.text(
                    boxr.center(),
                    egui::Align2::CENTER_CENTER,
                    icon::CHECK,
                    egui::FontId::proportional(12.0),
                    t.on_cyan,
                );
            } else {
                painter.rect(
                    boxr,
                    box_corner,
                    t.bg_field,
                    egui::Stroke::new(stroke::STROKE_HAIRLINE, t.line_control),
                    egui::StrokeKind::Inside,
                );
            }

            let body = egui::TextStyle::Body.resolve(ui.style());
            painter.text(
                egui::pos2(boxr.right() + space::SPACE_3, rect.center().y),
                egui::Align2::LEFT_CENTER,
                display_name,
                body,
                text_color,
            );

            // Right side: unit in mono, and the series swatch when the channel is on the chart
            let unit = file.log.channels[channel_index].unit();
            let display_unit = self.unit_preferences.convert_value(0.0, unit).1;
            let mut right = rect.right() - space::SPACE_2;
            if !display_unit.is_empty() {
                let galley = painter.layout_no_wrap(
                    display_unit.to_string(),
                    fonts::text_style(style::DATA_SM).resolve(ui.style()),
                    t.ink_subtle,
                );
                right -= galley.size().x;
                painter.galley(
                    egui::pos2(right, rect.center().y - galley.size().y / 2.0),
                    galley,
                    t.ink_subtle,
                );
                right -= space::SPACE_2;
            }
            if let Some(idx) = selected_idx {
                let (color, kind) = self.channel_style(&selected_channels[idx]);
                plot_style::swatch(
                    painter,
                    egui::pos2(right - 14.0, rect.center().y),
                    14.0,
                    color,
                    kind,
                );
            }

            if response.clicked() {
                if let Some(idx) = selected_idx {
                    *channel_to_remove = Some(idx);
                } else {
                    *channel_to_add = Some((file_index, channel_index));
                }
            }

            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        };

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Channels with data
                if !channels_with.is_empty() {
                    egui::CollapsingHeader::new(
                        egui::RichText::new(
                            t!("channels.with_data", count = channels_with.len()).to_uppercase(),
                        )
                        .text_style(fonts::text_style(style::OVERLINE))
                        .extra_letter_spacing(0.9)
                        .color(self.tokens.ink_muted),
                    )
                    .default_open(true)
                    .show(ui, |ui| {
                        for (channel_index, display_name, _) in &channels_with {
                            render_channel(
                                ui,
                                *channel_index,
                                display_name,
                                false,
                                &mut channel_to_add,
                                &mut channel_to_remove,
                            );
                        }
                    });
                }

                ui.add_space(4.0);

                // Empty channels
                if !channels_without.is_empty() {
                    egui::CollapsingHeader::new(
                        egui::RichText::new(
                            t!("channels.empty", count = channels_without.len()).to_uppercase(),
                        )
                        .text_style(fonts::text_style(style::OVERLINE))
                        .extra_letter_spacing(0.9)
                        .color(self.tokens.ink_subtle),
                    )
                    .default_open(false)
                    .show(ui, |ui| {
                        for (channel_index, display_name, _) in &channels_without {
                            render_channel(
                                ui,
                                *channel_index,
                                display_name,
                                true,
                                &mut channel_to_add,
                                &mut channel_to_remove,
                            );
                        }
                    });
                }
            });

        if let Some(idx) = channel_to_remove {
            self.remove_channel(idx);
        }

        if let Some((file_idx, channel_idx)) = channel_to_add {
            self.add_channel(file_idx, channel_idx);
        }
    }

    /// Render stacked plot list with channels organized by plot
    fn render_stacked_plot_list(&mut self, ui: &mut egui::Ui, file_index: usize, search: &str) {
        let search_lower = search.to_lowercase();

        let Some(tab_idx) = self.active_tab else {
            return;
        };

        let plot_areas = self.tabs[tab_idx].plot_areas.clone();
        let selected_channels = self.tabs[tab_idx].selected_channels.clone();

        // Clone needed data to avoid borrow checker issues
        let channel_count = self.files[file_index].log.channels.len();
        let channel_names: Vec<String> = (0..channel_count)
            .map(|idx| self.files[file_index].log.channels[idx].name())
            .collect();
        let channels_with_data = self.files[file_index].channels_with_data.clone();

        let mut channel_to_add: Option<(usize, usize, usize)> = None; // (file_idx, channel_idx, plot_id)
        let mut channel_to_remove: Option<usize> = None;
        let mut plot_to_delete: Option<usize> = None;

        // "+ New Plot" button
        if components::button(ui, Kind::Secondary, Some(icon::PLUS), "New plot")
            .on_hover_text("Create a new plot area")
            .clicked()
        {
            let next_id = self.tabs[tab_idx].next_plot_area_id;
            let name = format!("Plot {}", next_id + 1);
            self.create_plot_area(name);
        }

        ui.add_space(8.0);

        // Render each plot area with its channels
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for plot_area in &plot_areas {
                    let plot_channels: Vec<(usize, String)> = plot_area
                        .channel_indices
                        .iter()
                        .filter_map(|&idx| {
                            selected_channels.get(idx).map(|ch| {
                                // "A · " / "B · " while comparing: both halves of a pair
                                // have the same name.
                                let name = match self.log_tag(ch) {
                                    Some(tag) => format!("{tag} \u{00B7} {}", ch.channel.name()),
                                    None => ch.channel.name(),
                                };
                                (idx, name)
                            })
                        })
                        .collect();

                    let plot_id = plot_area.id;
                    let has_capacity = self.tabs[tab_idx].plot_has_capacity(plot_id);
                    // A compare pair counts as one channel (R2).
                    let plot_units = self.tabs[tab_idx].channel_units(&plot_area.channel_indices);

                    ui.push_id(format!("plot_{}", plot_id), |ui| {
                        // Custom header with delete button
                        let header_response = ui
                            .horizontal(|ui| {
                                let header_text = format!("{} ({plot_units}/10)", plot_area.name);

                                // Collapsing state
                                let id = ui.scope_id().with(plot_id);
                                let mut open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(true));

                                // Arrow icon (custom drawn triangle)
                                let (rect, response) = ui.allocate_exact_size(
                                    egui::vec2(16.0, 16.0),
                                    egui::Sense::click(),
                                );
                                let center = rect.center();
                                let color = if response.hovered() {
                                    self.tokens.ink
                                } else {
                                    self.tokens.ink_muted
                                };

                                ui.painter().text(
                                    center,
                                    egui::Align2::CENTER_CENTER,
                                    if open {
                                        icon::CARET_DOWN
                                    } else {
                                        icon::CARET_RIGHT
                                    },
                                    egui::FontId::proportional(14.0),
                                    color,
                                );

                                if response.clicked() {
                                    open = !open;
                                    ui.data_mut(|d| d.insert_temp(id, open));
                                }
                                if response.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }

                                // Header label
                                ui.label(
                                    egui::RichText::new(&header_text)
                                        .heading()
                                        .strong()
                                        .color(self.tokens.ink),
                                );

                                // Right-aligned delete button (only if not last plot)
                                if plot_areas.len() > 1 {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let delete_btn = ui.small_button("🗑");
                                            if delete_btn.clicked() {
                                                plot_to_delete = Some(plot_id);
                                            }
                                            if delete_btn.hovered() {
                                                ui.ctx().set_cursor_icon(
                                                    egui::CursorIcon::PointingHand,
                                                );
                                            }
                                            delete_btn.on_hover_text("Delete this plot");
                                        },
                                    );
                                }

                                open
                            })
                            .inner;

                        // Body content (if open)
                        if header_response {
                            ui.indent(format!("plot_body_{}", plot_id), |ui| {
                                // Allocate full width for drop zone
                                let available_width = ui.available_width();
                                let desired_height = if plot_channels.is_empty() {
                                    80.0
                                } else {
                                    (plot_channels.len() as f32 * 30.0) + 20.0
                                };

                                let (rect, response) = ui.allocate_exact_size(
                                    egui::vec2(available_width, desired_height),
                                    egui::Sense::hover(),
                                );

                                // Check for dropped channel
                                if let Some(payload) =
                                    response.dnd_release_payload::<(usize, usize)>()
                                    && has_capacity
                                {
                                    let (dropped_file_idx, dropped_channel_idx) = *payload;
                                    channel_to_add =
                                        Some((dropped_file_idx, dropped_channel_idx, plot_id));
                                }

                                // Highlight as drop zone when hovering with drag payload
                                if response.dnd_hover_payload::<(usize, usize)>().is_some()
                                    && has_capacity
                                {
                                    ui.painter().rect_stroke(
                                        rect,
                                        egui::CornerRadius::same(4),
                                        egui::Stroke::new(2.0, self.tokens.cyan),
                                        egui::StrokeKind::Inside,
                                    );
                                }

                                // Draw content on top of the drop zone
                                let mut child_ui =
                                    ui.new_child(egui::UiBuilder::new().max_rect(rect));

                                if plot_channels.is_empty() {
                                    child_ui.vertical_centered(|ui| {
                                        ui.add_space(30.0);
                                        ui.label(
                                            egui::RichText::new("Drag channels here")
                                                .text_style(egui::TextStyle::Body)
                                                .color(self.tokens.ink_subtle)
                                                .italics(),
                                        );
                                    });
                                } else {
                                    child_ui.add_space(10.0);
                                    for (channel_idx, channel_name) in &plot_channels {
                                        let frame = egui::Frame::NONE
                                            .fill(self.tokens.bg_active)
                                            .corner_radius(3)
                                            .inner_margin(egui::Margin::symmetric(6, 3));

                                        let response = frame
                                            .show(&mut child_ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        egui::RichText::new(icon::CHECK)
                                                            .text_style(egui::TextStyle::Body)
                                                            .color(self.tokens.ink),
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(channel_name)
                                                            .text_style(egui::TextStyle::Body)
                                                            .color(self.tokens.ink),
                                                    );
                                                });
                                            })
                                            .response
                                            .interact(egui::Sense::click())
                                            .on_hover_text("Click to remove channel");

                                        if response.clicked() {
                                            channel_to_remove = Some(*channel_idx);
                                        }

                                        if response.hovered() {
                                            child_ui
                                                .ctx()
                                                .set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                    }
                                }
                            });
                        }
                    });

                    ui.add_space(6.0);
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                // Available channels section
                ui.label(egui::RichText::new("Available Channels").heading().strong());
                ui.add_space(4.0);

                // Get all available channels not yet selected
                let sorted_channels = sort_channels_by_priority(
                    channel_count,
                    |idx| channel_names[idx].clone(),
                    self.field_normalization,
                    Some(&self.custom_normalizations),
                );

                // Partition into channels with and without data
                let (channels_with, channels_without): (Vec<_>, Vec<_>) = sorted_channels
                    .into_iter()
                    .filter(|(idx, _, _)| {
                        // Filter out already selected channels
                        !selected_channels
                            .iter()
                            .any(|c| c.file_index == file_index && c.channel_index == *idx)
                    })
                    .partition(|(idx, _, _)| channels_with_data[*idx]);

                // Render function for draggable channels
                let render_draggable_channel =
                    |ui: &mut egui::Ui,
                     channel_index: usize,
                     display_name: &str,
                     is_empty: bool| {
                        let original_name = &channel_names[channel_index];

                        // Skip if doesn't match search
                        if !search_lower.is_empty()
                            && !original_name.to_lowercase().contains(&search_lower)
                            && !display_name.to_lowercase().contains(&search_lower)
                        {
                            return;
                        }

                        let text_color = if is_empty {
                            self.tokens.ink_disabled
                        } else {
                            self.tokens.ink_muted
                        };

                        // Make channel draggable
                        let id = egui::Id::unique(format!(
                            "drag_channel_{}_{}",
                            file_index, channel_index
                        ));
                        let response = ui
                            .scope(|ui| {
                                ui.dnd_drag_source(id, (file_index, channel_index), |ui| {
                                    // Sense hover to change background
                                    let is_hovered = ui.ui_contains_pointer();

                                    let fill_color = if is_hovered {
                                        self.tokens.bg_hover
                                    } else {
                                        self.tokens.bg_raised
                                    };

                                    let frame = egui::Frame::NONE
                                        .fill(fill_color)
                                        .corner_radius(4)
                                        .inner_margin(egui::Margin::symmetric(10, 8));

                                    frame.show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            // Larger, more prominent grab handle icon
                                            ui.label(
                                                egui::RichText::new("☰")
                                                    .text_style(egui::TextStyle::Body)
                                                    .color(if is_hovered {
                                                        self.tokens.ink
                                                    } else {
                                                        text_color
                                                    }),
                                            );
                                            ui.add_space(4.0);
                                            ui.label(
                                                egui::RichText::new(display_name)
                                                    .text_style(egui::TextStyle::Body)
                                                    .color(if is_hovered {
                                                        self.tokens.ink
                                                    } else {
                                                        text_color
                                                    }),
                                            );
                                        });
                                    });
                                });
                            })
                            .response;

                        if response.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                        }
                    };

                // Channels with data
                if !channels_with.is_empty() {
                    egui::CollapsingHeader::new(
                        egui::RichText::new(format!(
                            "{} Channels with data ({})",
                            icon::WAVEFORM,
                            channels_with.len()
                        ))
                        .heading()
                        .strong(),
                    )
                    .default_open(true)
                    .show(ui, |ui| {
                        for (channel_index, display_name, _) in &channels_with {
                            render_draggable_channel(ui, *channel_index, display_name, false);
                        }
                    });
                }

                ui.add_space(4.0);

                // Empty channels
                if !channels_without.is_empty() {
                    egui::CollapsingHeader::new(
                        egui::RichText::new(format!(
                            "{} Empty channels ({})",
                            icon::TRAY,
                            channels_without.len()
                        ))
                        .text_style(egui::TextStyle::Body)
                        .color(self.tokens.ink_subtle),
                    )
                    .default_open(false)
                    .show(ui, |ui| {
                        for (channel_index, display_name, _) in &channels_without {
                            render_draggable_channel(ui, *channel_index, display_name, true);
                        }
                    });
                }
            });

        // Apply deferred actions
        if let Some(idx) = channel_to_remove {
            self.remove_channel(idx);
        }

        if let Some((file_idx, channel_idx, plot_id)) = channel_to_add {
            self.add_channel_to_plot(file_idx, channel_idx, plot_id);
        }

        if let Some(plot_id) = plot_to_delete {
            self.delete_plot_area(plot_id);
        }
    }

    /// Render Histogram properties: saved templates, then the histogram controls.
    fn render_histogram_properties(&mut self, ui: &mut egui::Ui) {
        if let Some(tab_idx) = self.active_tab
            && self.tabs[tab_idx].file_index < self.files.len()
        {
            self.render_histogram_templates(ui, tab_idx);
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
        }
        self.render_histogram_controls(ui);
    }

    /// Render Scatter Plot properties (controls for scatter plot tool)
    fn render_scatter_plot_properties(&mut self, ui: &mut egui::Ui) {
        // Call the scatter plot controls function from scatter_plot.rs
        self.render_scatter_plot_controls(ui);
    }
}

/// What the user did in a saved-library section (plot layouts, histogram templates).
enum LibraryAction {
    Apply(String),
    Delete(String),
    Save(String),
}

/// A saved-library section: a heading, a picker with Apply and two-click Delete, and a name
/// field with Save. Strings come from the `{key}.*` locale table (`title`, `none_saved`,
/// `choose`, `apply`, `apply_hint`, `delete`, `confirm_delete`, `name_hint`, `save`,
/// `save_hint`). The caller removes a `selected` name that is no longer in `names`.
#[expect(clippy::too_many_arguments)]
fn saved_library_section(
    ui: &mut egui::Ui,
    subtle: egui::Color32,
    key: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    names: &[String],
    selected: &mut Option<String>,
    confirm_delete: &mut Option<String>,
    name_field: &mut String,
) -> Option<LibraryAction> {
    let text = |k: &str| {
        let full = format!("{key}.{k}");
        t!(&full).to_string()
    };
    ui.label(egui::RichText::new(text("title")).heading().strong());
    ui.add_space(4.0);

    let mut apply: Option<String> = None;
    let mut delete: Option<String> = None;
    if names.is_empty() {
        ui.label(
            egui::RichText::new(text("none_saved"))
                .small()
                .color(subtle),
        );
    } else {
        let selected_text = selected.clone().unwrap_or_else(|| text("choose"));
        egui::ComboBox::from_id_salt(id_salt)
            .selected_text(selected_text)
            .width(ui.available_width() - space::SPACE_2)
            .truncate()
            .show_ui(ui, |ui| {
                for name in names {
                    let on = selected.as_deref() == Some(name.as_str());
                    if ui.selectable_label(on, name).clicked() {
                        *selected = Some(name.clone());
                    }
                }
            });
        ui.add_space(4.0);
        let picked = selected.clone();
        ui.horizontal(|ui| {
            ui.add_enabled_ui(picked.is_some(), |ui| {
                if components::button_sm(ui, Kind::Secondary, None, text("apply"))
                    .on_hover_text(text("apply_hint"))
                    .on_disabled_hover_text(text("needs_pick"))
                    .clicked()
                {
                    apply = picked.clone();
                }
                // Delete takes two clicks: it is permanent and sits next to Apply.
                let armed = picked.is_some() && *confirm_delete == picked;
                let (kind, label) = if armed {
                    (Kind::Danger, text("confirm_delete"))
                } else {
                    (Kind::Ghost, text("delete"))
                };
                if components::button_sm(ui, kind, Some(icon::TRASH), label).clicked() {
                    if armed {
                        delete = picked.clone();
                    } else {
                        *confirm_delete = picked.clone();
                    }
                }
            });
        });
    }

    ui.add_space(6.0);
    let mut save = false;
    // The field is sized from the Save button's width in the last frame. It used to be
    // `available_width() - 72`, a guess at the button's width. At the Large and Extra large
    // font sizes the button is wider, so the row overflowed, the side panel grew to fit it, and
    // the next frame's field filled the new width: the panel grew on every repaint until the
    // chart left the window (a 3.6.1 report from Windows). The button's width does not depend
    // on the space left, so the measured width settles after one frame. Until it is measured
    // the guess is generous: a field one frame too narrow is not seen, while one frame too wide
    // widens the panel for good (egui keeps a panel's widest width). The field stays first so
    // Tab goes field, then Save.
    let button_w_id = ui.scope_id().with((key, "save_button_width"));
    let button_w = ui
        .ctx()
        .data(|d| d.get_temp::<f32>(button_w_id))
        .unwrap_or(160.0);
    ui.horizontal(|ui| {
        let field_w = (ui.available_width() - button_w - ui.spacing().item_spacing.x).max(40.0);
        let field = ui.add(
            egui::TextEdit::singleline(name_field)
                .hint_text(text("name_hint"))
                .desired_width(field_w),
        );
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let has_name = !name_field.trim().is_empty();
        let button = ui.add_enabled_ui(has_name, |ui| {
            components::button_sm(ui, Kind::Secondary, Some(icon::FLOPPY_DISK), text("save"))
                .on_hover_text(text("save_hint"))
                .on_disabled_hover_text(text("save_needs_name"))
        });
        ui.ctx()
            .data_mut(|d| d.insert_temp(button_w_id, button.inner.rect.width()));
        save = has_name && (button.inner.clicked() || enter);
    });

    // A pending delete is cancelled by picking another item or doing anything else here.
    if *confirm_delete != *selected || apply.is_some() || save {
        *confirm_delete = None;
    }
    if let Some(name) = apply {
        return Some(LibraryAction::Apply(name));
    }
    if let Some(name) = delete {
        *confirm_delete = None;
        return Some(LibraryAction::Delete(name));
    }
    save.then(|| LibraryAction::Save(name_field.clone()))
}

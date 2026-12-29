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

/// One channel of the Channels panel's list.
struct ChannelRow {
    /// Index in the log's channels
    index: usize,
    /// The name shown (normalized when field normalization is on)
    name: String,
    /// The log's own name: the favourite key and the tooltip
    raw: String,
    /// Display unit
    unit: String,
    empty: bool,
    favourite: bool,
    /// A computed channel applied to the log (`index` is past the log's own channels)
    computed: bool,
}

/// The list, grouped and already cut down to the search.
#[derive(Default)]
struct ChannelRows {
    favourites: Vec<ChannelRow>,
    /// The computed channels applied to the log, marked ƒ
    computed: Vec<ChannelRow>,
    with_data: Vec<ChannelRow>,
    empty: Vec<ChannelRow>,
    searching: bool,
}

impl ChannelRows {
    fn is_empty(&self) -> bool {
        self.favourites.is_empty()
            && self.computed.is_empty()
            && self.with_data.is_empty()
            && self.empty.is_empty()
    }

    /// The first channel in list order that is not on the chart: what Enter adds.
    fn first_unselected(&self, tab: &crate::state::Tab, file_index: usize) -> Option<usize> {
        // The log's own channels before the computed ones: Enter on "rpm" adds RPM, as it
        // did before the list had computed channels
        self.favourites
            .iter()
            .chain(&self.with_data)
            .chain(&self.computed)
            .chain(&self.empty)
            .map(|row| row.index)
            .find(|&index| {
                !tab.selected_channels
                    .iter()
                    .any(|c| c.file_index == file_index && c.channel_index == index)
            })
    }
}

/// What a click in the list asks for; applied after the list is drawn.
enum ListAction {
    /// Add this channel of the listed file
    Add(usize),
    /// Remove this selected channel
    Remove(usize),
    /// A channel (file, index) dropped on a plot
    Drop(usize, usize, usize),
    DeletePlot(usize),
    Activate(usize),
    Favourite(String),
    /// Open the Channel names form on this log name
    Rename(String),
}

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
        let Some(tab_idx) = self
            .active_tab
            .filter(|&i| self.tabs[i].file_index < self.files.len())
        else {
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
            return;
        };
        let tab_file = self.tabs[tab_idx].file_index;
        // The list shows log A's channels, or a compared log's with the A | B | C switch.
        let file_index = match self.tabs[tab_idx].list_file {
            Some(f) if self.tabs[tab_idx].other(f).is_some() && f < self.files.len() => f,
            _ => tab_file,
        };

        // Search: the first thing in the panel, because the list is what the panel is for
        let mut search = self.tabs[tab_idx].channel_search.clone();
        let mut changed = false;
        let mut add_first = false;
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
                    let clear_width = if search.is_empty() { 0.0 } else { 28.0 };
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut search)
                            .hint_text(t!("channels.search_hint"))
                            .desired_width(ui.available_width() - clear_width)
                            .frame(egui::Frame::NONE),
                    );
                    changed = response.changed();
                    // Enter adds the first channel found and keeps the field for the next
                    if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        add_first = !search.trim().is_empty();
                        response.request_focus();
                    }
                    if !search.is_empty()
                        && components::icon_button(ui, icon::X, t!("channels.clear_search"))
                            .clicked()
                    {
                        search.clear();
                        changed = true;
                    }
                });
            });
        if changed {
            self.set_channel_search(search.clone());
        }
        // While comparing: which log's channels the list shows. Here, above the list, and
        // not in the Compare section, which may be closed.
        let mut logs: Vec<(usize, crate::state::LogRole)> = self.tabs[tab_idx]
            .others
            .iter()
            .map(|o| (o.file_index, o.role))
            .collect();
        if !logs.is_empty() {
            logs.sort_by_key(|l| l.1);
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
        }
        let rows = self.channel_rows(file_index, &search);
        if add_first && let Some(row) = rows.first_unselected(&self.tabs[tab_idx], file_index) {
            self.add_listed_channel(file_index, row);
        }

        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(t!(
                "channels.selected_count",
                selected = self.tabs[tab_idx].total_channel_units(),
                max = MAX_CHANNELS,
                total = self.files[file_index].log.channels.len()
            ))
            .small()
            .color(self.tokens.ink_subtle),
        );
        ui.add_space(4.0);

        // The list takes the height the sections leave. Their height is last frame's
        // (one frame late when a section opens), and never more than 60 % of the panel.
        let total = ui.available_height();
        let height_id = egui::Id::unique("log_viewer_sections_height");
        let wanted = ui
            .data(|d| d.get_temp::<f32>(height_id))
            .unwrap_or(7.0 * 30.0);
        let sections = wanted.min(total * 0.6);
        let list = (total - sections - 12.0).max(120.0).min(total);
        self.render_channel_rows(ui, tab_idx, file_index, &rows, list);

        ui.separator();
        let out = egui::ScrollArea::vertical()
            .id_salt("log_viewer_sections")
            .max_height((total - list - 12.0).max(0.0))
            .auto_shrink([false, true])
            .show(ui, |ui| self.render_log_viewer_sections(ui, tab_idx));
        ui.data_mut(|d| d.insert_temp(height_id, out.content_size.y + 4.0));
    }

    /// The parts of the Channels panel under the list. Each closes to its title and one
    /// line of state (Shell Contract, sections); the ids are saved, so they never change.
    fn render_log_viewer_sections(&mut self, ui: &mut egui::Ui, tab_idx: usize) {
        use components::Section;
        let tab = &self.tabs[tab_idx];
        let file_index = tab.file_index;

        // Plots
        let summary = if tab.stacked_mode {
            let plots = t!("channels.plots_stacked", count = tab.plot_areas.len()).to_string();
            let on = tab.plot_areas.iter().filter(|p| p.same_scale).count();
            if on > 0 {
                format!("{plots} \u{00B7} {}", t!("channels.same_scale_on"))
            } else {
                plots
            }
        } else if tab.single_same_scale {
            format!(
                "{} \u{00B7} {}",
                t!("channels.single_plot"),
                t!("channels.same_scale_on")
            )
        } else {
            t!("channels.single_plot").to_string()
        };
        Section::new("log.plots", t!("channels.plots"))
            .summary(summary)
            .show(ui, |ui| self.render_plots_section(ui, tab_idx));

        Section::new("log.starter_views", t!("views.title"))
            .show(ui, |ui| self.render_starter_views_section(ui));

        // Find
        let formula = self.tabs[tab_idx].find.formula.trim().to_string();
        let places = self.tabs[tab_idx].find.places().len();
        let summary = match (formula.is_empty(), places) {
            (true, _) => String::new(),
            (false, 0) => formula,
            (false, n) => format!("{formula} \u{00B7} {n}"),
        };
        Section::new("log.find", t!("find.title"))
            .summary(summary)
            .show(ui, |ui| self.render_find(ui, tab_idx));

        // Markers: open while a note is being typed, or the field has nowhere to draw
        let markers = self.markers(file_index).len();
        Section::new("log.markers", t!("markers.title"))
            .summary(if markers > 0 {
                markers.to_string()
            } else {
                String::new()
            })
            .force_open(self.marker_edit.is_some())
            .show(ui, |ui| self.render_markers(ui, tab_idx));

        let saved = self.plot_layouts.names().len();
        Section::new("log.layouts", t!("layouts.title"))
            .summary(if saved > 0 {
                t!("channels.saved_count", count = saved).to_string()
            } else {
                String::new()
            })
            .show(ui, |ui| self.render_plot_layouts(ui, tab_idx));

        // Compare: open while an Align at cursor pick waits for its click
        let tab = &self.tabs[tab_idx];
        let mut others: Vec<(crate::state::LogRole, usize)> =
            tab.others.iter().map(|o| (o.role, o.file_index)).collect();
        others.sort_by_key(|o| o.0);
        let summary = others
            .iter()
            .filter_map(|(role, file)| {
                Some(format!(
                    "{}: {}",
                    role.letter(),
                    self.files.get(*file)?.name
                ))
            })
            .collect::<Vec<_>>()
            .join(" \u{00B7} ");
        Section::new("log.compare", t!("compare.title"))
            .summary(summary)
            .force_open(tab.align.is_some())
            .show(ui, |ui| self.render_compare_row(ui, tab_idx));

        let computed = self
            .file_computed_channels
            .get(&file_index)
            .map_or(0, Vec::len);
        Section::new("log.computed", t!("channels.computed_channels"))
            .summary(if computed > 0 {
                t!("channels.computed_count", count = computed).to_string()
            } else {
                String::new()
            })
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(t!("channels.computed_channels_tooltip"))
                        .small()
                        .color(self.tokens.ink_subtle),
                );
                ui.add_space(4.0);
                if components::button(
                    ui,
                    Kind::Secondary,
                    Some("\u{0192}"),
                    t!("channels.computed_open"),
                )
                .clicked()
                {
                    self.show_computed_channels_manager = true;
                }
            });
    }

    /// Plots section: the plot mode, and what belongs to the mode.
    fn render_plots_section(&mut self, ui: &mut egui::Ui, tab_idx: usize) {
        let stacked_mode = self.tabs[tab_idx].stacked_mode;
        let mut stacked = stacked_mode;
        let (single, many) = (t!("channels.single_plot"), t!("channels.stacked_plots"));
        if components::segmented(ui, &mut stacked, &[(false, &single), (true, &many)]) {
            self.toggle_stacked_mode();
        }
        ui.add_space(4.0);
        if stacked_mode {
            if components::button_sm(
                ui,
                Kind::Secondary,
                Some(icon::PLUS),
                t!("channels.new_plot"),
            )
            .clicked()
            {
                let next_id = self.tabs[tab_idx].next_plot_area_id;
                self.create_plot_area(crate::state::PlotArea::default_name(next_id + 1));
            }
            // Stacked plots share one time range unless the user wants each on its own
            let mut independent = self.tabs[tab_idx].independent_time;
            if components::checkbox(ui, &mut independent, t!("channels.independent_time"))
                .on_hover_text(t!("channels.independent_time_tip"))
                .changed()
            {
                self.tabs[tab_idx].independent_time = independent;
            }
        } else {
            // Stacked plots have the switch in each plot's header
            let mut same = self.tabs[tab_idx].single_same_scale;
            if components::checkbox(ui, &mut same, t!("chart.same_scale"))
                .on_hover_text(t!("chart.same_scale_tooltip"))
                .changed()
            {
                self.tabs[tab_idx].single_same_scale = same;
            }
            let all: Vec<usize> = (0..self.tabs[tab_idx].selected_channels.len()).collect();
            if !same && self.shares_a_unit(&all) {
                ui.label(
                    egui::RichText::new(t!("chart.own_scale"))
                        .small()
                        .color(self.tokens.ink_subtle),
                );
            }
        }
    }

    /// The channels of `file_index` for the list: favourites, with data, empty, each in the
    /// usual order and cut down to the search.
    fn channel_rows(&self, file_index: usize, search: &str) -> ChannelRows {
        let file = &self.files[file_index];
        let needle = search.trim().to_lowercase();
        let sorted = sort_channels_by_priority(
            file.log.channels.len(),
            |idx| file.log.channels[idx].name(),
            self.field_normalization,
            Some(&self.custom_normalizations),
        );
        let mut rows = ChannelRows::default();
        for (index, name, _) in sorted {
            let raw = file.log.channels[index].name();
            if !needle.is_empty()
                && !raw.to_lowercase().contains(&needle)
                && !name.to_lowercase().contains(&needle)
            {
                continue;
            }
            let unit = file.log.channels[index].unit();
            let row = ChannelRow {
                index,
                unit: self.unit_preferences.convert_value(0.0, unit).1.to_string(),
                empty: !file.channels_with_data[index],
                favourite: self.favourite_channels.contains(&raw),
                computed: false,
                name,
                raw,
            };
            if row.favourite {
                rows.favourites.push(row);
            } else if row.empty {
                rows.empty.push(row);
            } else {
                rows.with_data.push(row);
            }
        }
        // The log's computed channels, on the tab's own log only: a compared log's cannot
        // be put on this chart
        let own_log = self
            .active_tab
            .is_some_and(|i| self.tabs[i].file_index == file_index);
        if own_log && let Some(computed) = self.file_computed_channels.get(&file_index) {
            let base = file.log.channels.len();
            for (i, channel) in computed.iter().enumerate() {
                let name = channel.name().to_string();
                if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                    continue;
                }
                rows.computed.push(ChannelRow {
                    index: base + i,
                    unit: self
                        .unit_preferences
                        .convert_value(0.0, channel.unit())
                        .1
                        .to_string(),
                    empty: false,
                    favourite: false,
                    computed: true,
                    raw: name.clone(),
                    name,
                });
            }
        }
        rows.searching = !needle.is_empty();
        rows
    }

    /// Add a channel of the list to the chart: a log channel, or a computed one (its index
    /// is past the log's own channels).
    fn add_listed_channel(&mut self, file_index: usize, index: usize) {
        let log_channels = self
            .files
            .get(file_index)
            .map_or(0, |f| f.log.channels.len());
        let Some(computed) = index.checked_sub(log_channels) else {
            self.add_channel_from_list(file_index, index);
            return;
        };
        // As for a log channel: into the plot the user works in
        let active = self.active_tab.and_then(|i| {
            self.tabs[i]
                .active_plot
                .filter(|_| self.tabs[i].stacked_mode)
        });
        let name = self
            .file_computed_channels
            .get(&file_index)
            .and_then(|list| list.get(computed))
            .map(|c| c.name().to_string())
            .unwrap_or_default();
        match self.add_computed_to_plot(file_index, computed, active) {
            Ok(()) => self.show_toast_success(&t!("toast.added_to_chart", name = name)),
            Err(reason) => self.show_chart_full(&reason),
        }
    }

    /// The channel list: in stacked mode the plots first, then the channel groups. One list
    /// for both modes (until 4.2.0 stacked mode had its own, drag only, without units).
    fn render_channel_rows(
        &mut self,
        ui: &mut egui::Ui,
        tab_idx: usize,
        file_index: usize,
        rows: &ChannelRows,
        height: f32,
    ) {
        let stacked = self.tabs[tab_idx].stacked_mode;
        let mut actions: Vec<ListAction> = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("log_viewer_channels")
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if stacked {
                    self.render_plot_blocks(ui, tab_idx, &mut actions);
                    ui.add_space(4.0);
                }
                let groups = [
                    ("favourites", "channels.favourites", &rows.favourites, true),
                    ("computed", "channels.computed_list", &rows.computed, true),
                    ("with_data", "channels.with_data", &rows.with_data, true),
                    ("empty", "channels.empty", &rows.empty, false),
                ];
                for (salt, key, group, open) in groups {
                    if group.is_empty() {
                        continue;
                    }
                    egui::CollapsingHeader::new(
                        egui::RichText::new(t!(key, count = group.len()).to_uppercase())
                            .text_style(fonts::text_style(style::OVERLINE))
                            .extra_letter_spacing(0.9)
                            .color(self.tokens.ink_muted),
                    )
                    .id_salt(("channel_group", salt))
                    .default_open(open)
                    // A search shows what it found, also in a group the user closed
                    .open(rows.searching.then_some(true))
                    .show(ui, |ui| {
                        for row in group {
                            self.channel_row(ui, tab_idx, file_index, row, &mut actions);
                        }
                    });
                }
                if rows.is_empty() {
                    ui.label(
                        egui::RichText::new(t!("channels.none_found"))
                            .small()
                            .color(self.tokens.ink_subtle),
                    );
                }
            });
        for action in actions {
            match action {
                ListAction::Add(channel) => self.add_listed_channel(file_index, channel),
                ListAction::Remove(selected) => self.remove_channel(selected),
                ListAction::Drop(file, channel, plot) => {
                    self.add_channel_to_plot(file, channel, plot)
                }
                ListAction::DeletePlot(plot) => self.delete_plot_area(plot),
                ListAction::Activate(plot) => self.tabs[tab_idx].active_plot = Some(plot),
                ListAction::Rename(raw) => self.open_channel_names_for(&raw),
                ListAction::Favourite(raw) => {
                    if !self.favourite_channels.remove(&raw) {
                        self.favourite_channels.insert(raw);
                    }
                }
            }
        }
    }

    /// One channel of the list: a tick, the name, the unit, the series swatch when it is on
    /// the chart, and a star. A click adds or removes it; in stacked mode it can also be
    /// dragged onto a plot.
    fn channel_row(
        &self,
        ui: &mut egui::Ui,
        tab_idx: usize,
        file_index: usize,
        row: &ChannelRow,
        actions: &mut Vec<ListAction>,
    ) {
        let tab = &self.tabs[tab_idx];
        let selected_idx = tab
            .selected_channels
            .iter()
            .position(|c| c.file_index == file_index && c.channel_index == row.index);
        let t = self.tokens;
        let text_color = if row.empty { t.ink_disabled } else { t.ink };
        let sense = if tab.stacked_mode {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::click()
        };
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), sense);
        // A computed channel is added with a click: a drop takes a log channel only
        if tab.stacked_mode && selected_idx.is_none() && !row.computed {
            response.dnd_set_drag_payload((file_index, row.index));
        }
        let painter = ui.painter();
        let corner = egui::CornerRadius::same(radius::RADIUS_MD);
        if selected_idx.is_some() {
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
        if selected_idx.is_some() {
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

        // Right side, from the edge: star, unit in mono, series swatch
        let star = egui::Rect::from_center_size(
            egui::pos2(rect.right() - space::SPACE_2 - 8.0, rect.center().y),
            egui::vec2(20.0, 20.0),
        );
        // A favourite is a log channel's own name, so a computed channel has no star
        let star_sense = if row.computed {
            egui::Sense::hover()
        } else {
            egui::Sense::click()
        };
        let star_response = ui.interact(star, response.id.with("star"), star_sense);
        let star_response = if row.computed {
            star_response
        } else {
            star_response.on_hover_text(if row.favourite {
                t!("channels.favourite_remove")
            } else {
                t!("channels.favourite_add")
            })
        };
        let painter = ui.painter();
        if !row.computed && (row.favourite || response.hovered() || star_response.hovered()) {
            let family = if row.favourite {
                egui::FontFamily::Name(fonts::PHOSPHOR_FILL.into())
            } else {
                egui::FontFamily::Proportional
            };
            painter.text(
                star.center(),
                egui::Align2::CENTER_CENTER,
                icon::STAR,
                egui::FontId::new(14.0, family),
                if row.favourite {
                    t.warning
                } else {
                    t.ink_subtle
                },
            );
        }
        let mut right = star.left() - space::SPACE_1;
        if !row.unit.is_empty() {
            let galley = painter.layout_no_wrap(
                row.unit.clone(),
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
            let (color, kind) = self.channel_style(&tab.selected_channels[idx]);
            right -= 14.0;
            plot_style::swatch(
                painter,
                egui::pos2(right, rect.center().y),
                14.0,
                color,
                kind,
            );
            right -= space::SPACE_2;
        }

        // The name, cut where the right side starts
        let left = boxr.right() + space::SPACE_3;
        let body = egui::TextStyle::Body.resolve(ui.style());
        let shown = if row.computed {
            format!("\u{0192} {}", row.name)
        } else {
            row.name.clone()
        };
        let galley = painter.layout_no_wrap(shown, body, text_color);
        painter
            .with_clip_rect(egui::Rect::from_min_max(
                egui::pos2(left, rect.top()),
                egui::pos2(right.max(left), rect.bottom()),
            ))
            .galley(
                egui::pos2(left, rect.center().y - galley.size().y / 2.0),
                galley,
                text_color,
            );

        if star_response.clicked() {
            actions.push(ListAction::Favourite(row.raw.clone()));
        } else if response.clicked() {
            actions.push(match selected_idx {
                Some(idx) => ListAction::Remove(idx),
                None => ListAction::Add(row.index),
            });
        }
        if !row.computed {
            response.context_menu(|ui| {
                let on_chart = selected_idx.is_some();
                let toggle = if on_chart {
                    t!("channels.remove")
                } else {
                    t!("channels.add_to_chart")
                };
                if ui.button(toggle).clicked() {
                    actions.push(match selected_idx {
                        Some(idx) => ListAction::Remove(idx),
                        None => ListAction::Add(row.index),
                    });
                    ui.close();
                }
                if ui.button(t!("channels.rename")).clicked() {
                    actions.push(ListAction::Rename(row.raw.clone()));
                    ui.close();
                }
            });
        }
        // The log's own name, when normalization shows another
        let response = if row.raw != row.name {
            response.on_hover_text(&row.raw)
        } else {
            response
        };
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    /// Stacked mode: each plot with its channels. A click on a plot's name makes it the
    /// active plot, where a clicked channel goes; a channel can also be dropped on a plot.
    fn render_plot_blocks(&self, ui: &mut egui::Ui, tab_idx: usize, actions: &mut Vec<ListAction>) {
        let tab = &self.tabs[tab_idx];
        let t = self.tokens;
        for plot_area in &tab.plot_areas {
            let plot_id = plot_area.id;
            let active = tab.active_plot == Some(plot_id);
            // A compare pair counts as one channel (R2).
            let units = tab.channel_units(&plot_area.channel_indices);
            let open_id = egui::Id::unique(("plot_block_open", tab.id, plot_id));
            let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(true));

            let header = ui
                .horizontal(|ui| {
                    let caret = if open {
                        icon::CARET_DOWN
                    } else {
                        icon::CARET_RIGHT
                    };
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new(caret).color(t.ink_muted))
                                .frame(false),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        open = !open;
                        ui.data_mut(|d| d.insert_temp(open_id, open));
                    }
                    let title = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(&plot_area.name)
                                    .strong()
                                    .color(if active { t.cyan } else { t.ink }),
                            )
                            .truncate()
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(if active {
                            t!("chart.plot_active")
                        } else {
                            t!("chart.plot_make_active")
                        });
                    if title.clicked() {
                        actions.push(ListAction::Activate(plot_id));
                    }
                    ui.label(
                        egui::RichText::new(format!(
                            "{units}/{}",
                            crate::state::MAX_CHANNELS_PER_PLOT
                        ))
                        .text_style(fonts::text_style(style::DATA_SM))
                        .color(t.ink_subtle),
                    );
                    if tab.plot_areas.len() > 1 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if components::icon_button(ui, icon::TRASH, t!("channels.delete_plot"))
                                .clicked()
                            {
                                actions.push(ListAction::DeletePlot(plot_id));
                            }
                        });
                    }
                })
                .response;

            // The whole block takes a dropped channel; a full plot answers with its reason
            let body = ui
                .scope(|ui| {
                    if !open {
                        return;
                    }
                    ui.indent(("plot_block", plot_id), |ui| {
                        if plot_area.channel_indices.is_empty() {
                            ui.label(
                                egui::RichText::new(t!("channels.plot_empty"))
                                    .small()
                                    .color(t.ink_subtle),
                            );
                        }
                        for &idx in &plot_area.channel_indices {
                            let Some(channel) = tab.selected_channels.get(idx) else {
                                continue;
                            };
                            // "A · " / "B · " while comparing: both halves of a pair have
                            // the same name.
                            let name = match self.log_tag(channel) {
                                Some(tag) => format!("{tag} \u{00B7} {}", channel.channel.name()),
                                None => channel.channel.name(),
                            };
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 24.0),
                                egui::Sense::click(),
                            );
                            let response = response.on_hover_text(t!("channels.click_to_remove"));
                            let painter = ui.painter();
                            if response.hovered() {
                                painter.rect_filled(
                                    rect,
                                    egui::CornerRadius::same(radius::RADIUS_MD),
                                    t.bg_hover,
                                );
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            let (color, kind) = self.channel_style(channel);
                            plot_style::swatch(
                                painter,
                                egui::pos2(rect.left() + space::SPACE_1, rect.center().y),
                                14.0,
                                color,
                                kind,
                            );
                            let left = rect.left() + space::SPACE_1 + 14.0 + space::SPACE_2;
                            let galley = painter.layout_no_wrap(
                                name,
                                egui::TextStyle::Body.resolve(ui.style()),
                                t.ink,
                            );
                            painter
                                .with_clip_rect(egui::Rect::from_min_max(
                                    egui::pos2(left, rect.top()),
                                    rect.right_bottom(),
                                ))
                                .galley(
                                    egui::pos2(left, rect.center().y - galley.size().y / 2.0),
                                    galley,
                                    t.ink,
                                );
                            if response.clicked() {
                                actions.push(ListAction::Remove(idx));
                            }
                        }
                    });
                })
                .response;
            let block = header.rect.union(body.rect);
            let drop = ui.interact(
                block,
                egui::Id::unique(("plot_block_drop", tab.id, plot_id)),
                egui::Sense::hover(),
            );
            if let Some(payload) = drop.dnd_release_payload::<(usize, usize)>() {
                actions.push(ListAction::Drop(payload.0, payload.1, plot_id));
            }
            if drop.dnd_hover_payload::<(usize, usize)>().is_some() || active {
                // The active plot has a quiet bar at its left edge; a drop target a ring
                if active && drop.dnd_hover_payload::<(usize, usize)>().is_none() {
                    ui.painter().rect_filled(
                        egui::Rect::from_min_max(
                            block.left_top(),
                            egui::pos2(block.left() + 2.0, block.bottom()),
                        ),
                        0,
                        t.cyan,
                    );
                } else {
                    ui.painter().rect_stroke(
                        block,
                        egui::CornerRadius::same(radius::RADIUS_MD),
                        egui::Stroke::new(stroke::STROKE_INDICATOR, t.cyan),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            ui.add_space(4.0);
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
        ui.label(
            egui::RichText::new(t!("histogram_templates.title"))
                .heading()
                .strong(),
        );
        ui.add_space(4.0);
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
            .add_filter(t!("files.filter_logs"), crate::state::SUPPORTED_EXTENSIONS)
            .pick_file()
        {
            self.open_compare_file(tab_idx, path);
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

#[cfg(test)]
mod tests {
    use super::*;

    const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    #[test]
    fn an_applied_computed_channel_is_in_the_list_and_a_click_plots_it() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        let log_channels = app.files[0].log.channels.len();
        assert!(app.channel_rows(0, "").computed.is_empty());

        let template = crate::computed::ComputedChannelTemplate::new(
            "Twice Two".into(),
            "2 * 2".into(),
            "x".into(),
            String::new(),
        );
        app.apply_computed_channel_template(&template);
        let rows = app.channel_rows(0, "");
        assert_eq!(rows.computed.len(), 1);
        let row = &rows.computed[0];
        assert!(row.computed && !row.favourite);
        assert_eq!((row.index, row.name.as_str()), (log_channels, "Twice Two"));
        // A search finds it by name, and another search leaves it out
        assert_eq!(app.channel_rows(0, "twice").computed.len(), 1);
        assert!(app.channel_rows(0, "no such name").computed.is_empty());

        // A click (and Enter on a search) adds it through the computed path
        let before = app.tabs[0].selected_channels.len();
        app.add_listed_channel(0, row.index);
        let tab = &app.tabs[0];
        assert_eq!(tab.selected_channels.len(), before + 1);
        let added = tab.selected_channels.last().unwrap();
        assert_eq!(added.channel_index, log_channels);
        assert!(added.channel.is_computed());
        // On the chart it is no longer "the first not selected"
        let rows = app.channel_rows(0, "twice");
        assert_eq!(rows.first_unselected(&app.tabs[0], 0), None);
    }

    #[test]
    fn the_list_puts_favourites_first_and_a_search_cuts_it() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        let all = app.files[0].log.channels.len();
        let rows = app.channel_rows(0, "");
        assert!(rows.favourites.is_empty() && !rows.searching);
        assert_eq!(rows.with_data.len() + rows.empty.len(), all);

        // A favourite is kept by the log's own name and leaves its group
        let raw = rows.with_data[3].raw.clone();
        app.favourite_channels.insert(raw.clone());
        let rows = app.channel_rows(0, "");
        assert_eq!(rows.favourites.len(), 1);
        assert_eq!(rows.favourites[0].raw, raw);
        assert!(rows.with_data.iter().all(|r| r.raw != raw));
        assert_eq!(
            rows.favourites.len() + rows.with_data.len() + rows.empty.len(),
            all
        );

        // Enter adds the first channel in list order that is not on the chart
        let first = rows.first_unselected(&app.tabs[0], 0).unwrap();
        assert_eq!(first, rows.favourites[0].index);
        app.add_channel_from_list(0, first);
        let next = rows.first_unselected(&app.tabs[0], 0).unwrap();
        assert_eq!(next, rows.with_data[0].index);

        // A search matches the shown name or the log's own, in any case
        let rows = app.channel_rows(0, "  RPM ");
        assert!(rows.searching && !rows.is_empty());
        for row in rows.with_data.iter().chain(&rows.empty) {
            assert!(
                row.raw.to_lowercase().contains("rpm") || row.name.to_lowercase().contains("rpm"),
                "{} / {}",
                row.raw,
                row.name
            );
        }
        assert!(app.channel_rows(0, "no such channel").is_empty());
    }

    /// The panel draws in both plot modes with every section open, and the sections' saved
    /// ids are the ones documented (a renamed id forgets the user's choice).
    #[test]
    fn the_panel_draws_with_every_section_open() {
        for stacked in [false, true] {
            let mut app = UltraLogApp::with_logs(&[HALTECH, HALTECH]);
            app.active_tab = Some(0);
            app.add_channel(0, 0);
            app.add_channel(0, 1);
            if stacked {
                app.toggle_stacked_mode();
                app.create_plot_area("Plot 2".to_string());
            }
            app.set_compare_file(0, Some(1));
            let ctx = egui::Context::default();
            app.sync_theme(&ctx);
            app.sync_fonts(&ctx);
            for id in [
                "log.plots",
                "log.starter_views",
                "log.find",
                "log.markers",
                "log.layouts",
                "log.compare",
                "log.computed",
            ] {
                components::section::open(&ctx, id);
            }
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, 900.0),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    app.render_tool_properties_panel_content(ui);
                });
                out.textures_delta.clear();
            }
            let saved = components::section::take_changed(&ctx).expect("opened");
            assert_eq!(saved.len(), 7);
        }
    }
}

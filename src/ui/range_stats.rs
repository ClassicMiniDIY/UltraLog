//! Range statistics in the Log Viewer: the Shift+drag selection on a plot, its band, and the bar
//! above the channel cards. The numbers come from [`crate::range_stats`].

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::range_stats::{RangeStats, range_stats};
use crate::state::SelectedChannel;
use crate::ui::components::{self, Kind};
use crate::ui::fonts::{self, style};
use crate::ui::theme::tokens::{space, stroke};

/// A Shift+drag in progress, in tab time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeDrag {
    /// The active tab and the number of tabs when it started. egui keeps a drag going on the next
    /// tab's plot, where the start time means nothing.
    pub tabs: (Option<usize>, usize),
    /// The plot area it started on.
    pub plot_area_id: usize,
    pub start: f64,
    pub end: f64,
}

/// Every input of one channel's range statistics besides its data.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RangeStatsKey {
    file_index: usize,
    channel_index: usize,
    /// Range in the file's own time, as bits.
    range: (u64, u64),
    /// The display unit; with the channel's fixed source unit it names the conversion.
    unit: String,
}

/// Entries kept before the cache starts again.
const CACHE_MAX_ENTRIES: usize = 256;

impl UltraLogApp {
    /// The active tab's selected range, in tab time.
    pub fn stats_range(&self) -> Option<(f64, f64)> {
        self.tabs.get(self.active_tab?)?.stats_range
    }

    /// Select a range on the active tab (`None` clears it). The ends are put in order and
    /// clamped to the data.
    pub fn set_stats_range(&mut self, range: Option<(f64, f64)>) {
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get_mut(i)) else {
            return;
        };
        tab.stats_range = range
            .and_then(|(a, b)| crate::state::clamp_range((a.min(b), a.max(b)), tab.time_range));
    }

    /// Whether a drag on a plot selects a range now instead of panning: Shift is held or a
    /// selection is in progress. "Align at cursor" has the plot to itself while it waits.
    pub(super) fn selecting_range(&self, ui: &egui::Ui) -> bool {
        !self.picking_alignment() && (self.range_drag.is_some() || ui.input(|i| i.modifiers.shift))
    }

    /// Follow a Shift+drag on one plot and paint the selected range on it. Call it after the
    /// plot, before its overlays.
    pub(super) fn handle_range_select<R>(
        &mut self,
        ui: &egui::Ui,
        plot: &egui_plot::PlotResponse<R>,
        plot_area_id: usize,
    ) {
        let response = &plot.response;
        let time_at = |pos: egui::Pos2| plot.transform.value_from_position(pos).x;
        let primary = egui::PointerButton::Primary;

        if self.selecting_range(ui) {
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if response.drag_started_by(primary)
                && let Some(origin) = ui.input(|i| i.pointer.press_origin())
            {
                let start = time_at(origin);
                self.range_drag = Some(RangeDrag {
                    tabs: (self.active_tab, self.tabs.len()),
                    plot_area_id,
                    start,
                    end: start,
                });
            }
        }
        if let Some(mut drag) = self.range_drag
            && drag.plot_area_id == plot_area_id
        {
            if let Some(pos) = response.interact_pointer_pos() {
                drag.end = time_at(pos);
                self.range_drag = Some(drag);
            }
            if !response.dragged_by(primary) {
                // Released: the statistics are computed once, for the final range.
                self.range_drag = None;
                self.set_stats_range(Some((drag.start, drag.end)));
                ui.ctx().request_repaint();
            }
        }

        let range = match self.range_drag {
            Some(d) => Some((d.start.min(d.end), d.start.max(d.end))),
            None => self.stats_range(),
        };
        if let Some((a, b)) = range {
            self.paint_range_band(ui, &plot.transform, a, b);
        }
    }

    fn paint_range_band(
        &self,
        ui: &egui::Ui,
        transform: &egui_plot::PlotTransform,
        start: f64,
        end: f64,
    ) {
        let frame = *transform.frame();
        let x = |t: f64| {
            transform
                .position_from_point(&egui_plot::PlotPoint::new(t, 0.0))
                .x
        };
        let band = egui::Rect::from_x_y_ranges(x(start)..=x(end), frame.y_range());
        let painter = ui.painter().with_clip_rect(frame.intersect(ui.clip_rect()));
        painter.rect_filled(band, 0.0, self.tokens.plot_selection);
        for edge in [band.left(), band.right()] {
            painter.vline(
                edge,
                band.y_range(),
                egui::Stroke::new(stroke::STROKE_HAIRLINE, self.tokens.cyan),
            );
        }
    }

    /// The part of the log the plot shows: the first open plot in stacked mode, because stacked
    /// plots zoom on their own.
    fn visible_plot_range(&self) -> Option<(f64, f64)> {
        let tab = self.tabs.get(self.active_tab?)?;
        let area = if tab.stacked_mode {
            tab.plot_areas
                .iter()
                .find(|p| !p.collapsed && !p.channel_indices.is_empty())?
                .id
        } else {
            0
        };
        let bounds = self.chart_last_x_bounds.get(&area).copied();
        bounds.map_or(tab.time_range, |b| {
            crate::state::clamp_range(b, tab.time_range)
        })
    }

    /// The *Range stats* button beside the record counter: selects what the plot shows.
    pub(super) fn range_stats_button(&mut self, ui: &mut egui::Ui) {
        let has_channels = !self.get_selected_channels().is_empty();
        let button =
            components::disabled_reason(ui, has_channels, t!("range.needs_channels"), |ui| {
                components::button_sm(ui, Kind::Ghost, None, t!("range.button"))
            })
            .on_hover_text(t!("range.button_tooltip"));
        if button.clicked()
            && let Some(range) = self.visible_plot_range()
        {
            self.set_stats_range(Some(range));
        }
    }

    /// A channel's statistics over a range in tab time, in display units, with the unit.
    /// `None` when it has no sample there.
    pub fn channel_range_stats(
        &mut self,
        selected: &SelectedChannel,
        range: (f64, f64),
    ) -> (Option<RangeStats>, String) {
        let (file_index, channel_index) = (selected.file_index, selected.channel_index);
        let source_unit = selected.channel.unit();
        let unit = self
            .unit_preferences
            .convert_value(0.0, source_unit)
            .1
            .to_string();
        let offset = self
            .active_tab
            .map_or(0.0, |i| self.tabs[i].time_offset(file_index));
        let (t0, t1) = (range.0 - offset, range.1 - offset);
        let key = RangeStatsKey {
            file_index,
            channel_index,
            range: (t0.to_bits(), t1.to_bits()),
            unit: unit.clone(),
        };
        if let Some(&cached) = self.range_stats_cache.get(&key) {
            return (cached, unit);
        }
        let Some(file) = self.files.get(file_index) else {
            return (None, unit);
        };
        let data = self.get_channel_data_ref(file_index, channel_index);
        let units = &self.unit_preferences;
        let stats = range_stats(file.log.get_times_as_f64(), data, t0, t1, |v| {
            units.convert_value(v, source_unit).0
        });
        // No data yet (a computed channel that is not evaluated) is not an answer to keep.
        if !data.is_empty() {
            if self.range_stats_cache.len() >= CACHE_MAX_ENTRIES {
                self.range_stats_cache.clear();
            }
            self.range_stats_cache.insert(key, stats);
        }
        (stats, unit)
    }

    /// The selected range as tab-separated text, one row per selected channel.
    fn range_stats_tsv(&mut self, range: (f64, f64)) -> String {
        let mut out = String::from("Channel\tUnit\tMin\tMean\tMax\tChange\tSamples\n");
        for selected in self.get_selected_channels().to_vec() {
            let (stats, unit) = self.channel_range_stats(&selected, range);
            let mut name = self.export_channel_name(selected.file_index, selected.channel_index);
            if let Some(tag) = self.log_tag(&selected) {
                name = format!("{tag} · {name}");
            }
            // The text is pasted into a spreadsheet, where a name from the log could be a formula.
            // A unit can come from the file too.
            let cell =
                |s: &str| crate::csv_export::sanitize_header(s).replace(['\t', '\n', '\r'], " ");
            let (name, unit) = (cell(&name), cell(&unit));
            match stats {
                Some(s) => out.push_str(&format!(
                    "{name}\t{unit}\t{}\t{}\t{}\t{}\t{}\n",
                    crate::csv_export::format_value(s.min),
                    crate::csv_export::format_value(s.mean),
                    crate::csv_export::format_value(s.max),
                    crate::csv_export::format_value(s.change),
                    s.samples
                )),
                None => out.push_str(&format!("{name}\t{unit}\t\t\t\t\t0\n")),
            }
        }
        out
    }

    /// The line above the channel cards while a range is selected.
    pub(super) fn render_range_bar(&mut self, ui: &mut egui::Ui) {
        let Some(range) = self.stats_range() else {
            return;
        };
        let t = self.tokens;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(t!("range.title"))
                    .text_style(fonts::text_style(style::LABEL))
                    .color(t.ink_muted),
            );
            ui.label(
                egui::RichText::new(format!(
                    "{} – {}  ({:.3} s)",
                    Self::format_time(range.0),
                    Self::format_time(range.1),
                    range.1 - range.0
                ))
                .text_style(egui::TextStyle::Monospace)
                .color(t.ink),
            );
            ui.add_space(space::SPACE_2);
            // Cursor tracking sets the view on every frame, so there is nothing to zoom.
            let zoom = components::disabled_reason(
                ui,
                !self.cursor_tracking,
                t!("range.zoom_follows_cursor"),
                |ui| components::button_sm(ui, Kind::Ghost, None, t!("range.zoom")),
            );
            if zoom.clicked() {
                self.zoom_to_range = Some(range);
            }
            if components::button_sm(ui, Kind::Ghost, None, t!("range.copy")).clicked() {
                let tsv = self.range_stats_tsv(range);
                self.copy_text_noting(tsv, &t!("range.copied"));
            }
            if components::button_sm(ui, Kind::Ghost, None, t!("spectrum.button"))
                .on_hover_text(t!("spectrum.button_tooltip"))
                .clicked()
            {
                self.spectrum.open = true;
            }
            if components::button_sm(ui, Kind::Ghost, None, t!("range.clear")).clicked() {
                self.set_stats_range(None);
            }
        });
    }
}

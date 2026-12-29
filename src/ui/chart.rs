//! Chart rendering and data processing utilities.

use eframe::egui;
use egui_plot::{Plot, PlotBounds};
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::normalize::normalize_channel_name_with_custom;
use crate::same_scale::{self, Member, Scale};
use crate::state::{
    DownsampleViewKey, MAX_CHART_POINTS, MIN_PLOT_HEIGHT, PLOT_RESIZE_HANDLE_HEIGHT, PlotArea,
    SelectedChannel,
};
use crate::ui::components::{self, icon};
use crate::ui::fonts::{self, style};
use crate::ui::plot_style::{self, PlotStyle, SeriesRow};

/// Sensitivity multiplier for scroll-to-zoom (higher = faster zoom per scroll tick).
const SCROLL_ZOOM_SENSITIVITY: f64 = 0.003;

/// Everything that decides the time range one plot shows in one frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ViewInput {
    /// The plot's own range, after egui_plot applied this frame's drag, scroll and pinch.
    pub own: (f64, f64),
    /// The tab's range, for a plot that is linked to the others or has not drawn yet.
    pub shared: Option<(f64, f64)>,
    /// The pointer is on this plot or drags it: its own range is the new one.
    pub interacting: bool,
    /// First frame of this tab: egui's memory holds another tab's range under the same id.
    pub fresh: bool,
    /// The tab's chart has never drawn: the plot's own range is egui_plot's default, not a
    /// view anybody chose.
    pub first: bool,
    /// *Zoom to range*, Fit, the zoom buttons, *Show in the Log Viewer*.
    pub zoom_to: Option<(f64, f64)>,
    /// A jump (min/max, Find step, marker): centre here.
    pub jump: Option<f64>,
    /// Follow: the cursor moved to here and the view goes with it.
    pub follow: Option<f64>,
    pub time_range: Option<(f64, f64)>,
    pub initial_seconds: f64,
    /// The least width of the view after a jump.
    pub view_window: f64,
    /// Scroll-to-zoom: the scroll and the time under the pointer.
    pub scroll_zoom: Option<(f64, Option<f64>)>,
}

impl ViewInput {
    /// The same input for one plot: its own range, whether the pointer works on it, and
    /// its scroll-to-zoom.
    fn with_plot(self, plot_ui: &egui_plot::PlotUi<'_>, scroll_y: f32) -> Self {
        let bounds = plot_ui.plot_bounds();
        let response = plot_ui.response();
        let over = response.contains_pointer();
        // A drag that began on another plot and crosses this one is not work on this one:
        // `contains_pointer` is true for it, and its old range would win over the pan
        let other_drag = !response.dragged() && plot_ui.ctx().dragged_id().is_some();
        Self {
            own: (bounds.min()[0], bounds.max()[0]),
            interacting: response.dragged() || (over && !other_drag),
            scroll_zoom: (over && scroll_y.abs() > 0.1).then(|| {
                (
                    f64::from(scroll_y),
                    plot_ui.pointer_coordinate().map(|p| p.x),
                )
            }),
            ..self
        }
    }
}

/// Move `(lo, hi)` into `(min_t, max_t)` without changing its width; a view wider than the
/// data is the data.
fn fit_into(lo: f64, hi: f64, min_t: f64, max_t: f64) -> (f64, f64) {
    let width = hi - lo;
    if width >= max_t - min_t {
        (min_t, max_t)
    } else if lo < min_t {
        (min_t, min_t + width)
    } else if hi > max_t {
        (max_t - width, max_t)
    } else {
        (lo, hi)
    }
}

/// The time range a plot shows this frame. One function for single and stacked plots, so
/// they cannot disagree (until 4.2.0 each had a copy, and scroll-to-zoom worked in one).
///
/// Order: a requested range, a jump, Follow, then the plot's own or the tab's range kept
/// inside the data. Follow keeps the width of the view and only moves its centre.
pub(crate) fn resolve_view(v: &ViewInput) -> (f64, f64) {
    let (mut lo, mut hi) = match (v.shared, v.time_range) {
        (Some(shared), _) if !v.interacting || v.fresh => shared,
        (None, Some(full)) if v.first => full,
        _ => v.own,
    };
    // A long log opens on its first part. Only the first draw: after it the tab's range is
    // kept (`Tab::x_bounds`), so nothing has to remember whether the user moved the view.
    let initial = |min_t: f64, max_t: f64| {
        (v.first && max_t - min_t > v.initial_seconds).then_some(v.initial_seconds)
    };
    if let Some((start, end)) = v.zoom_to {
        (lo, hi) = (start, end);
    } else if let (Some(jump), Some((min_t, max_t))) = (v.jump, v.time_range) {
        let width = (hi - lo).max(v.view_window);
        (lo, hi) = fit_into(jump - width / 2.0, jump + width / 2.0, min_t, max_t);
    } else if let (Some(cursor), Some((min_t, max_t))) = (v.follow, v.time_range) {
        let width = initial(min_t, max_t).unwrap_or(hi - lo);
        (lo, hi) = fit_into(cursor - width / 2.0, cursor + width / 2.0, min_t, max_t);
    } else if let Some((min_t, max_t)) = v.time_range {
        (lo, hi) = match initial(min_t, max_t) {
            Some(width) => (min_t, min_t + width),
            None => fit_into(lo, hi, min_t, max_t),
        };
    }
    if let (Some((scroll, pointer)), Some((min_t, max_t))) = (v.scroll_zoom, v.time_range) {
        let factor = (1.0 - scroll * SCROLL_ZOOM_SENSITIVITY).clamp(0.8, 1.25);
        let width = hi - lo;
        let new_width = (width * factor).clamp(0.01, max_t - min_t);
        // Zoom about the pointer, or the centre
        let center = pointer.map_or((lo + hi) / 2.0, |x| x.clamp(lo, hi));
        let ratio = if width > 0.0 {
            (center - lo) / width
        } else {
            0.5
        };
        (lo, hi) = fit_into(
            center - new_width * ratio,
            center + new_width * (1.0 - ratio),
            min_t,
            max_t,
        );
    }
    (lo, hi)
}

impl UltraLogApp {
    /// Render the main chart with cached downsampled data
    pub fn render_chart(&mut self, ui: &mut egui::Ui) {
        // "Align at cursor" handles its own Esc: the global shortcuts skip a frame where a
        // widget (the Align button) still has focus, and their Esc stops playback.
        if self.picking_alignment()
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
            && let Some(tab_idx) = self.active_tab
        {
            self.cancel_alignment(tab_idx);
        }

        // Drop a selection whose plot went away mid-drag (it would keep every plot from panning)
        // or whose tab changed.
        if let Some(drag) = self.range_drag
            && (drag.tabs != (self.active_tab, self.tabs.len())
                || ui.input(|i| !i.pointer.primary_down() && !i.pointer.primary_released()))
        {
            self.range_drag = None;
        }

        self.begin_follow_frame();
        // A range asked for before this frame. One asked for during it (the toolbar, a
        // plot's menu, which run after a plot has drawn) waits for the next frame: taking
        // the field at the end of the frame threw those away.
        self.zoom_now = self.zoom_to_range.take();

        // Check if stacked mode is enabled
        let stacked_mode = self
            .active_tab
            .map(|idx| self.tabs[idx].stacked_mode)
            .unwrap_or(false);

        self.render_review_bar(ui);
        if !self.get_selected_channels().is_empty() {
            self.render_chart_toolbar(ui);
        }
        self.chart_top = ui.cursor().top();

        if stacked_mode {
            self.render_chart_stacked_mode(ui);
        } else {
            self.render_chart_single_mode(ui);
        }

        // Every plot has read the jump request (min/max, Find step, marker), so clear it here
        // and not in a plot: the first stacked plot used to clear it, and the others stayed
        // where they were. Mark the chart as interacted so the initial zoom does not return.
        if self.get_jump_to_time().is_some() {
            self.clear_jump_to_time();
            self.set_chart_interacted(true);
        }

        // Every plot has shown the requested range. Keep it: the initial zoom must not return.
        if self.zoom_now.take().is_some() {
            self.set_chart_interacted(true);
            ui.ctx().request_repaint();
        }
        if self.zoom_to_range.is_some() || self.follow_request {
            ui.ctx().request_repaint();
        }
        // *Start range here* is taken back with Escape
        if self.range_anchor.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.range_anchor = None;
        }
        // The map sets it again next frame while the pointer is on the track
        if let Some(tab) = self.active_tab {
            self.tabs[tab].map_preview_time = None;
        }
        self.end_follow_frame();
    }

    /// The row above the plots (D-1): Select range, zoom out, zoom in, Fit and Follow. Every
    /// one of them was a gesture or a setting only until 4.2.0.
    fn render_chart_toolbar(&mut self, ui: &mut egui::Ui) {
        use crate::ui::components::Kind;
        let Some(tab_idx) = self.active_tab else {
            return;
        };
        let (visible, full) = (self.visible_plot_range(), self.get_time_range());
        let paused = self.tabs[tab_idx].follow_paused;
        let mut zoom: Option<(f64, f64)> = None;
        // Inside a row: a right-to-left layout by itself takes all the height that is left
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Follow: on, off, or paused by a pan
                let (label, tip) = if self.cursor_tracking && paused {
                    (t!("chart.follow_paused"), t!("chart.follow_paused_tip"))
                } else {
                    (t!("chart.follow"), t!("chart.follow_tip"))
                };
                let on = self.cursor_tracking && !paused;
                let follow = ui
                    .add(egui::Button::selectable(
                        on,
                        egui::RichText::new(format!("{} {label}", icon::CROSSHAIR))
                            .text_style(egui::TextStyle::Small),
                    ))
                    .on_hover_text(tip);
                if follow.clicked() {
                    if self.cursor_tracking && paused {
                        self.tabs[tab_idx].follow_paused = false;
                    } else {
                        self.cursor_tracking = !self.cursor_tracking;
                    }
                    // Back to the cursor, in the next frame: this frame's follow is decided
                    self.follow_request = self.cursor_tracking;
                }
                if components::button_sm(ui, Kind::Ghost, None, t!("chart.fit"))
                    .on_hover_text(t!("chart.fit_tip"))
                    .clicked()
                {
                    zoom = full;
                }
                if let (Some((lo, hi)), Some((min_t, max_t))) = (visible, full) {
                    let (mid, width) = ((lo + hi) / 2.0, hi - lo);
                    if components::icon_button(ui, icon::PLUS, t!("chart.zoom_in")).clicked() {
                        zoom = Some((mid - width / 4.0, mid + width / 4.0));
                    }
                    if components::icon_button(ui, icon::MINUS, t!("chart.zoom_out")).clicked() {
                        zoom = Some(fit_into(mid - width, mid + width, min_t, max_t));
                    }
                }
                let select = ui
                    .add(egui::Button::selectable(
                        self.range_armed,
                        egui::RichText::new(t!("chart.select_range"))
                            .text_style(egui::TextStyle::Small),
                    ))
                    .on_hover_text(t!("chart.select_range_tip"));
                if select.clicked() {
                    self.range_armed = !self.range_armed;
                }
            });
        });
        if let Some(range) = zoom {
            // A zoom does not pause Follow; Fit shows the cursor too
            self.zoom_to_range = Some(range);
        }
        // Escape takes back an armed selection that was not started
        if self.range_armed && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.range_armed = false;
        }
    }

    /// Right-click on a plot (D-2): the things a time on the chart can start.
    fn plot_context_menu(
        &mut self,
        response: &egui::Response,
        pointer: Option<egui_plot::PlotPoint>,
    ) {
        if response.secondary_clicked() {
            self.plot_menu_time = pointer.map(|p| p.x);
        }
        let Some(time) = self.plot_menu_time else {
            return;
        };
        let full = self.get_time_range();
        let range = self.stats_range();
        let tab = self.active_tab.and_then(|i| self.tabs.get(i));
        let tab_id = tab.map(|t| t.id);
        // The anchor of another tab is not this tab's
        let anchor = self
            .range_anchor
            .filter(|(id, _)| Some(*id) == tab_id)
            .map(|(_, time)| time);
        // A marker goes on log A, which may not reach this far while logs are compared
        let on_log_a = tab.is_some_and(|t| self.record_at(t.file_index, time).is_some());
        response.context_menu(|ui| {
            if ui
                .add_enabled(on_log_a, egui::Button::new(t!("chart.menu_add_marker")))
                .on_disabled_hover_text(t!("chart.menu_marker_outside"))
                .clicked()
            {
                self.add_marker_at(time);
                ui.close();
            }
            match anchor {
                Some(start) => {
                    if ui.button(t!("chart.menu_end_range")).clicked() {
                        self.set_stats_range(Some((start, time)));
                        self.range_anchor = None;
                        ui.close();
                    }
                }
                None => {
                    if ui.button(t!("chart.menu_start_range")).clicked() {
                        self.range_anchor = tab_id.map(|id| (id, time));
                        ui.close();
                    }
                }
            }
            ui.separator();
            let needs_range = t!("chart.menu_needs_range");
            if ui
                .add_enabled(range.is_some(), egui::Button::new(t!("range.zoom")))
                .on_disabled_hover_text(needs_range.clone())
                .clicked()
            {
                if let Some(range) = range {
                    self.zoom_to(range);
                }
                ui.close();
            }
            if ui
                .add_enabled(range.is_some(), egui::Button::new(t!("spectrum.button")))
                .on_disabled_hover_text(needs_range)
                .clicked()
            {
                self.spectrum.open = true;
                ui.close();
            }
            if ui.button(t!("chart.fit")).clicked() {
                self.zoom_to_range = full;
                ui.close();
            }
        });
    }

    /// Before the plots: is the cursor somewhere the view has not followed yet, and does a
    /// pause end? Playback ticks never end a pause, so the user can pan away during playback
    /// and stay there; a new Play and every other cursor move (scrub, step, jump, MCP) do.
    fn begin_follow_frame(&mut self) {
        let was_playing = self.was_playing;
        let started = self.is_playing && !was_playing;
        self.was_playing = self.is_playing;
        // The last tick moves the cursor in the frame that stops playback (Space, the end of
        // the log), so a move in that frame is playback's too
        let playing = self.is_playing || was_playing;
        let request = std::mem::take(&mut self.follow_request);
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get_mut(i)) else {
            self.follow_now = false;
            return;
        };
        // Another tab's plots are in egui's memory under the same ids
        self.chart_fresh_tab = self.chart_drawn_tab != Some(tab.id);
        self.chart_drawn_tab = Some(tab.id);
        let cursor = tab.cursor_time.map(f64::to_bits);
        let moved = cursor != tab.follow_seen;
        if started || (moved && !playing) {
            tab.follow_paused = false;
        }
        self.follow_now = self.cursor_tracking
            && !tab.follow_paused
            && cursor.is_some()
            && (moved || started || request);
    }

    /// After the plots and the click on them: the view is where the cursor is, or the cursor
    /// was put where the user clicked, which must not move the view.
    fn end_follow_frame(&mut self) {
        if let Some(tab) = self.active_tab.and_then(|i| self.tabs.get_mut(i)) {
            tab.follow_seen = tab.cursor_time.map(f64::to_bits);
        }
    }

    /// What every plot of this frame needs to place its view (`resolve_view`).
    fn view_input(&self, linked: bool, plot_area_id: usize) -> ViewInput {
        let tab = self.active_tab.and_then(|i| self.tabs.get(i));
        // A plot with its own time still starts from the tab's range: on its first draw, and
        // on the first frame of a tab (egui's memory holds another tab's plot)
        let own_known =
            !self.chart_fresh_tab && self.chart_last_x_bounds.contains_key(&plot_area_id);
        ViewInput {
            own: (0.0, 1.0),
            shared: tab
                .filter(|_| linked || !own_known)
                .and_then(|t| t.x_bounds)
                .filter(|(a, b)| b > a),
            interacting: false,
            fresh: self.chart_fresh_tab,
            first: tab.is_none_or(|t| t.x_bounds.is_none()),
            zoom_to: self.zoom_now,
            jump: self.get_jump_to_time(),
            follow: self.follow_now.then(|| self.get_cursor_time()).flatten(),
            time_range: self.get_time_range(),
            // With Follow on a log opens at the saved follow window, so the setting holds
            // for every log; Follow then keeps whatever width the user zooms to
            initial_seconds: if self.cursor_tracking {
                self.current_view_window
            } else {
                self.initial_view_seconds
            },
            view_window: self.current_view_window,
            scroll_zoom: None,
        }
    }

    /// Keep what a plot showed: its own range for the next frame's downsampling, and the
    /// tab's range, which linked plots, the export and *Range stats* read. With independent
    /// time the tab's range is the first open plot's.
    fn note_plot_bounds(&mut self, plot_area_id: usize, bounds: (f64, f64), linked: bool) {
        self.chart_last_x_bounds.insert(plot_area_id, bounds);
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get_mut(i)) else {
            return;
        };
        let first = !tab.stacked_mode
            || tab
                .plot_areas
                .iter()
                .find(|p| !p.collapsed && !p.channel_indices.is_empty())
                .is_some_and(|p| p.id == plot_area_id);
        if linked || first {
            tab.x_bounds = Some(bounds);
        }
    }

    /// A drag, zoom or scroll on a plot: the initial zoom does not return, and a pan pauses
    /// Follow. Only this plot's own response counts, so a scroll over a side panel does
    /// neither.
    fn note_plot_interaction(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        scroll_zoom: f32,
    ) {
        let over = response.contains_pointer();
        let panned = self.range_drag.is_none()
            && !self.picking_alignment()
            && (response.dragged() || response.drag_started());
        let scrolled = over && ui.input(|i| i.smooth_scroll_delta.x != 0.0);
        let zoomed = over
            && (ui.input(|i| i.zoom_delta() != 1.0)
                || (self.scroll_to_zoom && scroll_zoom.abs() > 0.1));
        if panned || scrolled || zoomed {
            self.set_chart_interacted(true);
        }
        // A scroll is a zoom, not a pan, when scroll-to-zoom is on
        if (panned || (scrolled && !self.scroll_to_zoom)) && self.cursor_tracking {
            self.pause_follow();
        }
    }

    /// Stop following until the cursor is moved by something other than playback.
    pub(crate) fn pause_follow(&mut self) {
        if let Some(tab) = self.active_tab.and_then(|i| self.tabs.get_mut(i)) {
            tab.follow_paused = true;
        }
    }

    /// Render single-plot mode chart (original implementation)
    fn render_chart_single_mode(&mut self, ui: &mut egui::Ui) {
        // Get selected channels from active tab
        let selected_channels = self.get_selected_channels().to_vec();
        self.starter.chart_height = ui.available_height();

        if selected_channels.is_empty() {
            self.render_empty_chart(ui);
            return;
        }

        // Compute downsampled + normalized data sliced to the current viewport.
        // Detail scales with zoom level: a 1% viewport gets MAX_CHART_POINTS
        // over that 1%, not over the whole log.
        let viewport = self.chart_last_x_bounds.get(&0).copied();
        let same = self
            .active_tab
            .is_some_and(|i| self.tabs[i].single_same_scale);
        let chart_points = self.plot_points(&selected_channels, 0, viewport, same);

        let rows = self.series_rows(&selected_channels);

        // Prepare data for the plot closure (can't borrow self mutably inside)
        let chart_points = &chart_points;
        let cursor_time = self.get_cursor_time();
        let preview_time = self
            .active_tab
            .and_then(|tab| self.tabs[tab].map_preview_time);
        let view = self.view_input(true, 0);
        // Shift+drag selects a range for the statistics, so it must not pan
        let selecting = self.selecting_range(ui);
        let scroll_to_zoom = self.scroll_to_zoom;
        let show_grid = self.show_grid;
        let grid_color = grid_color_with_opacity(self.tokens.plot_grid_major, self.grid_opacity);
        let plot_id = egui::Id::unique("log_chart");
        let tokens = self.tokens;
        let style = PlotStyle {
            tokens: &tokens,
            cvd_like: self.color_blind_mode || self.high_contrast,
            solo: plot_style::solo_memory(ui.ctx(), plot_id, None),
        };

        // Read scroll input before plot consumes it (for scroll-to-zoom mode)
        let scroll_delta_y = if scroll_to_zoom {
            ui.input(|i| i.smooth_scroll_delta.y)
        } else {
            0.0
        };

        // Fixed Y bounds for normalized data (0-1 with small padding)
        const Y_MIN: f64 = -0.05;
        const Y_MAX: f64 = 1.05;

        // Build the plot - X-axis zoom only, Y fixed
        // When scroll_to_zoom is enabled, disable scroll-to-pan so we handle scroll as zoom
        let plot = Plot::new("log_chart")
            .y_axis_label("") // Hide Y axis label since values are normalized
            .show_axes([true, false]) // Show X axis (time), hide Y axis (normalized 0-1)
            // The hover readout draws its own time line; egui_plot's crosshair adds a y line,
            // which means nothing on the normalized axis.
            .show_crosshair(!self.hover_readout)
            // egui_plot's hover dot and coordinate label snap to the nearest 2-D sample, at a
            // different time than the readout line, and cost a scan of every point.
            .show_x(!self.hover_readout)
            .show_y(!self.hover_readout)
            .show_grid([show_grid, show_grid])
            .grid_color(grid_color)
            .allow_zoom([true, false]) // Only allow X-axis zoom
            .allow_drag([!selecting, false]) // Only allow X-axis drag, never Y
            .allow_scroll([!scroll_to_zoom, false]); // Disable scroll-pan when scroll-to-zoom enabled

        let response = with_plot_bg(ui, tokens.plot_bg, |ui| {
            plot.show(ui, |plot_ui| {
                let (x_min, x_max) = resolve_view(&view.with_plot(plot_ui, scroll_delta_y));

                // Always enforce bounds: X clamped to data, Y fixed to normalized range
                let new_bounds = PlotBounds::from_min_max([x_min, Y_MIN], [x_max, Y_MAX]);
                plot_ui.set_plot_bounds(new_bounds);

                plot_style::draw_series(plot_ui, &style, &rows, chart_points, cursor_time);
                if let Some(time) = preview_time {
                    plot_style::preview_line(plot_ui, &style, time);
                }

                // Return pointer position if hovering for click detection
                plot_ui.pointer_coordinate()
            })
        });

        // Remember the X-axis bounds we just rendered so the next frame can
        // slice raw data to this viewport before LTTB-downsampling.
        let final_bounds = response.transform.bounds();
        self.note_plot_bounds(0, (final_bounds.min()[0], final_bounds.max()[0]), true);
        self.handle_range_select(ui, &response, 0);
        self.paint_markers(ui, &response.transform, 0);
        self.paint_find_places(ui, &response.transform);
        self.paint_plot_overlays(
            ui,
            &response,
            &style,
            &rows,
            chart_points,
            cursor_time,
            plot_id,
            &selected_channels,
        );

        // Detect user interaction with chart (drag, zoom, scroll)
        // This marks the chart as "interacted" so we stop using the initial zoomed view
        // A range selection is a drag too, but it leaves the view alone.
        self.note_plot_interaction(ui, &response.response, scroll_delta_y);

        self.handle_chart_click(ui, &response.response, response.inner);
        self.plot_context_menu(&response.response, response.inner);
    }

    /// A click on a plot (single or stacked mode): finishes "Align at cursor" while it waits,
    /// otherwise sets the cursor. Shows a crosshair over the plot while aligning.
    fn handle_chart_click(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        pointer: Option<egui_plot::PlotPoint>,
    ) {
        let picking = self.picking_alignment();
        if picking && response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if !response.clicked() {
            return;
        }
        // Shift+click clears the statistics range and leaves the cursor and playback alone
        if !picking && ui.input(|i| i.modifiers.shift) {
            self.set_stats_range(None);
            return;
        }
        let Some(pos) = pointer else {
            return;
        };
        let clicked_time = pos.x;
        if picking {
            if let Some(tab_idx) = self.active_tab {
                self.finish_alignment(tab_idx, clicked_time);
            }
            ui.ctx().request_repaint();
            return;
        }
        // Clamp to time range
        if let Some((min, max)) = self.get_time_range() {
            // Stop playback when user clicks on chart
            self.is_playing = false;
            self.last_frame_time = None;

            let clamped_time = clicked_time.clamp(min, max);
            self.set_cursor_time(Some(clamped_time));
            let record = self.find_record_at_time(clamped_time);
            self.set_cursor_record(record);
            // Force repaint to update legend values immediately
            ui.ctx().request_repaint();
        }
    }

    /// Render stacked plot areas
    fn render_chart_stacked_mode(&mut self, ui: &mut egui::Ui) {
        let Some(tab_idx) = self.active_tab else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new(t!("toast.no_active_tab"))
                        .heading()
                        .color(self.tokens.ink_subtle),
                );
            });
            return;
        };

        // A channel in no plot area would have a card and no line. The mode switch places
        // them; this covers every other way a tab becomes stacked (a layout, Undo, MCP).
        self.tabs[tab_idx].place_unplaced_channels();
        let plot_areas = self.tabs[tab_idx].plot_areas.clone();
        let num_selected = self.tabs[tab_idx].selected_channels.len();

        // Get available height to constrain scroll area
        let max_scroll_height = ui.available_height();
        self.starter.chart_height = max_scroll_height;

        if num_selected == 0 {
            self.render_empty_chart(ui);
            return;
        }

        // Track resize drag
        let mut resize_drag: Option<(usize, f32)> = None;

        // Wrap in scroll area to allow vertical scrolling when plots don't fit
        egui::ScrollArea::vertical()
            .id_salt("stacked_plots_scroll")
            .max_height(max_scroll_height)
            .auto_shrink([false; 2])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .show(ui, |ui| {
                // Render each plot area
                for (plot_idx, plot_area) in plot_areas.iter().enumerate() {
                    // Skip collapsed plots (just show header)
                    if plot_area.collapsed {
                        self.render_plot_area_header_collapsed(ui, plot_area, plot_idx);
                        ui.add_space(5.0);
                        continue;
                    }

                    // Use the plot's own pixel height
                    let plot_height = plot_area.height_pixels.max(MIN_PLOT_HEIGHT);

                    // Render plot area header
                    ui.horizontal(|ui| {
                        self.render_plot_area_header(ui, plot_area, plot_idx);
                    });

                    ui.add_space(5.0);

                    // Get channels for this plot
                    let plot_channels: Vec<SelectedChannel> = plot_area
                        .channel_indices
                        .iter()
                        .filter_map(|&idx| self.tabs[tab_idx].selected_channels.get(idx).cloned())
                        .collect();

                    let plot_has_capacity = self.tabs[tab_idx].plot_has_capacity(plot_area.id);

                    if plot_channels.is_empty() {
                        // Empty plot area with drop zone
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), plot_height),
                            egui::Sense::hover(),
                        );

                        // Check for dropped channel
                        if let Some(payload) = response.dnd_release_payload::<(usize, usize)>()
                            && plot_has_capacity
                        {
                            let (dropped_file_idx, dropped_channel_idx) = *payload;
                            self.add_channel_to_plot(
                                dropped_file_idx,
                                dropped_channel_idx,
                                plot_area.id,
                            );
                        }

                        // Highlight if hovering with drag payload
                        let is_drop_target =
                            response.dnd_hover_payload::<(usize, usize)>().is_some();
                        let stroke_color = if is_drop_target && plot_has_capacity {
                            self.tokens.cyan
                        } else {
                            self.tokens.line_control
                        };
                        let stroke_width = if is_drop_target { 2.0 } else { 1.0 };

                        ui.painter().rect_stroke(
                            rect,
                            egui::CornerRadius::same(4),
                            egui::Stroke::new(stroke_width, stroke_color),
                            egui::StrokeKind::Outside,
                        );
                        ui.put(
                            rect,
                            egui::Label::new(
                                egui::RichText::new(if is_drop_target && plot_has_capacity {
                                    t!("chart.drop_here")
                                } else {
                                    t!("chart.plot_no_channels")
                                })
                                .italics()
                                .color(if is_drop_target {
                                    self.tokens.ink
                                } else {
                                    self.tokens.ink_subtle
                                }),
                            ),
                        );
                    } else {
                        // Render the plot with drop zone support
                        self.render_single_plot(ui, &plot_channels, plot_area.id, plot_height);
                    }

                    ui.add_space(5.0);

                    // Resize handle (except after last plot)
                    if plot_idx < plot_areas.len() - 1 {
                        let handle_response = self.render_resize_handle(ui);
                        if handle_response.dragged() {
                            let delta_pixels = handle_response.drag_delta().y;
                            resize_drag = Some((plot_idx, delta_pixels));
                        }
                    }
                }

                // Apply resize if drag occurred
                if let Some((plot_idx, delta_pixels)) = resize_drag {
                    self.adjust_plot_heights(plot_idx, delta_pixels);
                }
            });
    }

    /// Render a single plot within a plot area
    fn render_single_plot(
        &mut self,
        ui: &mut egui::Ui,
        channels: &[SelectedChannel],
        plot_area_id: usize,
        height: f32,
    ) {
        // Compute viewport-aware downsampled + normalized points for this plot area.
        let viewport = self.chart_last_x_bounds.get(&plot_area_id).copied();
        let same = self.active_tab.is_some_and(|i| {
            self.tabs[i]
                .plot_areas
                .iter()
                .any(|p| p.id == plot_area_id && p.same_scale)
        });
        let chart_points = self.plot_points(channels, plot_area_id, viewport, same);

        let rows = self.series_rows(channels);

        // Prepare data for plot
        let chart_points = &chart_points;
        let cursor_time = self.get_cursor_time();
        let preview_time = self
            .active_tab
            .and_then(|tab| self.tabs[tab].map_preview_time);
        let linked = self
            .active_tab
            .is_some_and(|i| !self.tabs[i].independent_time);
        let view = self.view_input(linked, plot_area_id);
        // Shift+drag selects a range for the statistics, so it must not pan
        let selecting = self.selecting_range(ui);

        // Fixed Y bounds
        const Y_MIN: f64 = -0.05;
        const Y_MAX: f64 = 1.05;

        let show_grid = self.show_grid;
        let grid_color = grid_color_with_opacity(self.tokens.plot_grid_major, self.grid_opacity);
        let plot_id = egui::Id::unique(("plot_area", plot_area_id));
        let tokens = self.tokens;
        let style = PlotStyle {
            tokens: &tokens,
            cvd_like: self.color_blind_mode || self.high_contrast,
            solo: plot_style::solo_memory(ui.ctx(), plot_id, None),
        };

        // Build plot with fixed height
        let plot = Plot::new(format!("plot_{}", plot_area_id))
            .height(height)
            .y_axis_label("")
            .show_axes([true, false])
            // The hover readout draws its own time line; egui_plot's crosshair adds a y line,
            // which means nothing on the normalized axis.
            .show_crosshair(!self.hover_readout)
            // egui_plot's hover dot and coordinate label snap to the nearest 2-D sample, at a
            // different time than the readout line, and cost a scan of every point.
            .show_x(!self.hover_readout)
            .show_y(!self.hover_readout)
            .show_grid([show_grid, show_grid])
            .grid_color(grid_color)
            .allow_zoom([true, false])
            .allow_drag([!selecting, false])
            .allow_scroll([true, false]);

        let response = with_plot_bg(ui, tokens.plot_bg, |ui| {
            plot.show(ui, |plot_ui| {
                let (x_min, x_max) = resolve_view(&view.with_plot(plot_ui, 0.0));

                // Set bounds
                let new_bounds = PlotBounds::from_min_max([x_min, Y_MIN], [x_max, Y_MAX]);
                plot_ui.set_plot_bounds(new_bounds);

                plot_style::draw_series(plot_ui, &style, &rows, chart_points, cursor_time);
                if let Some(time) = preview_time {
                    plot_style::preview_line(plot_ui, &style, time);
                }

                plot_ui.pointer_coordinate()
            })
        });

        // Save the bounds we just rendered so the next frame's downsample
        // matches the visible viewport.
        let final_bounds = response.transform.bounds();
        self.note_plot_bounds(
            plot_area_id,
            (final_bounds.min()[0], final_bounds.max()[0]),
            linked,
        );
        self.handle_range_select(ui, &response, plot_area_id);
        self.paint_markers(ui, &response.transform, plot_area_id);
        self.paint_find_places(ui, &response.transform);
        self.paint_plot_overlays(
            ui,
            &response,
            &style,
            &rows,
            chart_points,
            cursor_time,
            plot_id,
            channels,
        );

        // Detect interaction
        // A range selection is a drag too, but it leaves the view alone.
        self.note_plot_interaction(ui, &response.response, 0.0);
        if (response.response.clicked() || response.response.drag_started())
            && let Some(tab_idx) = self.active_tab
        {
            self.tabs[tab_idx].active_plot = Some(plot_area_id);
        }

        self.handle_chart_click(ui, &response.response, response.inner);
        self.plot_context_menu(&response.response, response.inner);

        // Handle dropped channel on the plot
        if let Some(payload) = response.response.dnd_release_payload::<(usize, usize)>() {
            let (dropped_file_idx, dropped_channel_idx) = *payload;
            self.add_channel_to_plot(dropped_file_idx, dropped_channel_idx, plot_area_id);
        }

        // Highlight plot when hovering with drag payload
        if response
            .response
            .dnd_hover_payload::<(usize, usize)>()
            .is_some()
        {
            ui.painter().rect_stroke(
                response.response.rect,
                egui::CornerRadius::same(4),
                egui::Stroke::new(2.0, self.tokens.cyan),
                egui::StrokeKind::Outside,
            );
        }
    }

    /// Render plot area header with title and controls
    fn render_plot_area_header(
        &mut self,
        ui: &mut egui::Ui,
        plot_area: &PlotArea,
        plot_idx: usize,
    ) {
        // Collapse/expand icon (custom drawn triangle)
        let (rect, response) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
        let center = rect.center();
        let color = if response.hovered() {
            self.tokens.ink
        } else {
            self.tokens.ink_muted
        };

        if plot_area.collapsed {
            ui.painter().text(
                center,
                egui::Align2::CENTER_CENTER,
                icon::CARET_RIGHT,
                egui::FontId::proportional(14.0),
                color,
            );
        } else {
            ui.painter().text(
                center,
                egui::Align2::CENTER_CENTER,
                icon::CARET_DOWN,
                egui::FontId::proportional(14.0),
                color,
            );
        }

        if response.clicked()
            && let Some(tab_idx) = self.active_tab
        {
            self.tabs[tab_idx].plot_areas[plot_idx].collapsed = !plot_area.collapsed;
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        // Plot title. A click makes this the active plot: channels clicked in the Channels
        // panel go to it (D-7). The active plot's name is in the accent colour.
        let active = self
            .active_tab
            .is_some_and(|i| self.tabs[i].active_plot == Some(plot_area.id));
        let title = ui
            .add(
                egui::Label::new(
                    egui::RichText::new(&plot_area.name)
                        .text_style(egui::TextStyle::Heading)
                        .color(if active {
                            self.tokens.cyan
                        } else {
                            self.tokens.ink
                        }),
                )
                .sense(egui::Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if active {
                t!("chart.plot_active")
            } else {
                t!("chart.plot_make_active")
            });
        if title.clicked()
            && let Some(tab_idx) = self.active_tab
        {
            self.tabs[tab_idx].active_plot = Some(plot_area.id);
        }

        // Channel count: a compare pair counts as one (R2)
        let units = self
            .active_tab
            .map_or(plot_area.channel_indices.len(), |idx| {
                self.tabs[idx].channel_units(&plot_area.channel_indices)
            });
        ui.label(
            egui::RichText::new(format!("({units}/{})", crate::state::MAX_CHANNELS_PER_PLOT))
                .text_style(fonts::text_style(style::DATA_SM))
                .color(self.tokens.ink_subtle),
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Delete button
            if components::icon_button(ui, icon::TRASH, t!("chart.delete_plot_area")).clicked() {
                self.delete_plot_area(plot_area.id);
            }
            let mut same = plot_area.same_scale;
            if components::checkbox(ui, &mut same, t!("chart.same_scale"))
                .on_hover_text(t!("chart.same_scale_tooltip"))
                .changed()
                && let Some(tab_idx) = self.active_tab
                && let Some(area) = self.tabs[tab_idx].plot_areas.get_mut(plot_idx)
            {
                area.same_scale = same;
            }
            // D-9: two lines with one unit, each on its own scale, can be drawn in the
            // wrong order. Say so where the switch is.
            if !plot_area.same_scale && self.shares_a_unit(&plot_area.channel_indices) {
                ui.label(
                    egui::RichText::new(t!("chart.own_scale"))
                        .small()
                        .color(self.tokens.ink_subtle),
                )
                .on_hover_text(t!("chart.same_scale_tooltip"));
            }
        });
    }

    /// Whether two of these selected channels of the active tab have the same display unit.
    pub(crate) fn shares_a_unit(&self, indices: &[usize]) -> bool {
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get(i)) else {
            return false;
        };
        let mut seen: Vec<(String, usize)> = Vec::new();
        for c in indices.iter().filter_map(|&i| tab.selected_channels.get(i)) {
            let unit = self.unit_preferences.convert_value(0.0, c.channel.unit()).1;
            if unit.is_empty() {
                continue;
            }
            // A compare group is one channel on one scale already (R1)
            if seen
                .iter()
                .any(|(u, slot)| *u == unit && *slot != c.color_index)
            {
                return true;
            }
            seen.push((unit.to_string(), c.color_index));
        }
        false
    }

    /// Render collapsed plot area header
    fn render_plot_area_header_collapsed(
        &mut self,
        ui: &mut egui::Ui,
        plot_area: &PlotArea,
        plot_idx: usize,
    ) {
        ui.horizontal(|ui| {
            // Expand icon (custom drawn triangle)
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
            let center = rect.center();
            let color = if response.hovered() {
                self.tokens.ink
            } else {
                self.tokens.ink_muted
            };

            ui.painter().text(
                center,
                egui::Align2::CENTER_CENTER,
                icon::CARET_RIGHT,
                egui::FontId::proportional(14.0),
                color,
            );

            if response.clicked()
                && let Some(tab_idx) = self.active_tab
            {
                self.tabs[tab_idx].plot_areas[plot_idx].collapsed = false;
            }
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            ui.label(egui::RichText::new(&plot_area.name).color(self.tokens.ink_muted));
        });
    }

    /// Render resize handle between plots
    fn render_resize_handle(&self, ui: &mut egui::Ui) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), PLOT_RESIZE_HANDLE_HEIGHT),
            egui::Sense::drag(),
        );

        // Visual indicator
        let color = if response.hovered() || response.dragged() {
            self.tokens.cyan
        } else {
            self.tokens.line
        };

        ui.painter().rect_filled(rect, 2.0, color);

        // Change cursor on hover
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }

        response
    }

    /// Legend / line rows for `channels`: normalized name, value at the cursor (converted to the
    /// user's units, mono column), and the series colour and stroke.
    fn series_rows(&self, channels: &[SelectedChannel]) -> Vec<SeriesRow> {
        self.series_rows_at(channels, self.get_cursor_time())
    }

    /// Legend rows with each channel's value at tab time `time` (the cursor for the legend, the
    /// pointer for the hover readout).
    fn series_rows_at(&self, channels: &[SelectedChannel], time: Option<f64>) -> Vec<SeriesRow> {
        let cursor_time = time;
        channels
            .iter()
            .map(|selected| {
                let original_name = selected.channel.name();
                let name = if self.field_normalization {
                    normalize_channel_name_with_custom(
                        &original_name,
                        Some(&self.custom_normalizations),
                    )
                } else {
                    original_name
                };
                // Each log's own record at the cursor, and no value outside its span (R4).
                let value = cursor_time
                    .and_then(|t| self.record_at(selected.file_index, t))
                    .and_then(|r| {
                        self.get_value_at_record(selected.file_index, selected.channel_index, r)
                    })
                    // NaN is "no value" (a lap channel outside a lap): a dash, never "NaN"
                    .filter(|value| value.is_finite())
                    .map(|value| {
                        let (converted, unit) = self
                            .unit_preferences
                            .convert_value(value, selected.channel.unit());
                        let places = self.value_places(selected);
                        if unit.is_empty() {
                            format!("{converted:.places$}")
                        } else {
                            format!("{converted:.places$} {unit}")
                        }
                    });
                let (color, stroke) = self.channel_style(selected);
                SeriesRow {
                    name,
                    tag: self.log_tag(selected),
                    value,
                    color,
                    stroke,
                }
            })
            .collect()
    }

    /// Decimal places for a value of this channel (`units::precision_for`), from its display
    /// unit and its span in that unit. The span is read from the min/max cache without
    /// filling it: the cards fill it for every channel on the chart.
    pub(crate) fn value_places(&self, selected: &SelectedChannel) -> usize {
        let key = crate::state::CacheKey {
            file_index: selected.file_index,
            channel_index: selected.channel_index,
            plot_area_id: 0,
        };
        let source_unit = selected.channel.unit();
        let unit = self.unit_preferences.convert_value(0.0, source_unit).1;
        let span = self.minmax_cache.get(&key).copied().flatten().map(|e| {
            let lo = self.unit_preferences.convert_value(e.min, source_unit).0;
            let hi = self.unit_preferences.convert_value(e.max, source_unit).0;
            (hi - lo).abs()
        });
        crate::units::precision_for(unit, span)
    }

    /// Legend overlay, direct end labels (color-blind safe palettes) and the solo state for the
    /// next frame.
    #[allow(clippy::too_many_arguments)]
    fn paint_plot_overlays(
        &self,
        ui: &egui::Ui,
        response: &egui_plot::PlotResponse<Option<egui_plot::PlotPoint>>,
        style: &PlotStyle<'_>,
        rows: &[SeriesRow],
        points: &[Option<Vec<[f64; 2]>>],
        cursor_time: Option<f64>,
        plot_id: egui::Id,
        channels: &[SelectedChannel],
    ) {
        let plot_rect = *response.transform.frame();
        if style.cvd_like {
            plot_style::direct_labels(ui, &response.transform, rows, points);
        }
        let (hovered, legend_rect) = plot_style::legend_overlay(
            ui,
            plot_rect,
            style,
            rows,
            cursor_time.map(Self::format_time),
            plot_id,
        );
        // The hover readout (issue #98): values at the pointer, beside the cursor legend. Off
        // while panning and over the legend; only the line while picking an alignment point.
        if self.hover_readout
            && !response.response.dragged()
            && response.response.hovered()
            && let Some(pointer) = ui.ctx().pointer_hover_pos()
            && !legend_rect.is_some_and(|r| r.contains(pointer))
        {
            if self.picking_alignment() {
                plot_style::hover_line(ui, plot_rect, style, pointer);
            } else if hovered.is_none() {
                // This frame's transform: `response.inner` (pointer_coordinate) uses last
                // frame's, which lags during cursor-tracking playback and zoom.
                let time = response.transform.value_from_position(pointer).x;
                let hover_rows = self.series_rows_at(channels, Some(time));
                plot_style::hover_readout(
                    ui,
                    plot_rect,
                    style,
                    &hover_rows,
                    &Self::format_time(time),
                    pointer,
                );
            }
        }
        if hovered != style.solo {
            ui.ctx().request_repaint();
        }
        plot_style::solo_memory(ui.ctx(), plot_id, Some(hovered));
    }

    /// Format time in seconds to a human-readable string (h:mm:ss.xxx or m:ss.xxx or s.xxx)
    pub fn format_time(seconds: f64) -> String {
        let total_seconds = seconds.abs();
        let hours = (total_seconds / 3600.0).floor() as u32;
        let minutes = ((total_seconds % 3600.0) / 60.0).floor() as u32;
        let secs = total_seconds % 60.0;

        let sign = if seconds < 0.0 { "-" } else { "" };

        if hours > 0 {
            // h:mm:ss.xxx format
            format!("{}{}:{:02}:{:06.3}", sign, hours, minutes, secs)
        } else if minutes > 0 {
            // m:ss.xxx format
            format!("{}{}:{:06.3}", sign, minutes, secs)
        } else {
            // s.xxxs format
            format!("{}{:.3}s", sign, secs)
        }
    }

    /// Compute the points to plot for one channel, sliced to the currently
    /// visible viewport before LTTB-downsampling. Y is normalized to [0, 1]
    /// against the channel's full-range min/max so heights stay stable when
    /// the user pans or zooms. `viewport` is the previous frame's X bounds;
    /// when `None` (e.g., first frame after load) the full data range is used.
    /// Chart points for one selected channel on the tab's time axis: log B's viewport is shifted
    /// back into its own time, and its points forward by the offset; a compare pair shares one
    /// y range (R1).
    fn channel_plot_points(
        &mut self,
        selected: &SelectedChannel,
        plot_area_id: usize,
        viewport: Option<(f64, f64)>,
        scale: &Scale,
    ) -> Option<Vec<[f64; 2]>> {
        let offset = self
            .active_tab
            .map_or(0.0, |idx| self.tabs[idx].time_offset(selected.file_index));
        self.compute_viewport_points(
            selected.file_index,
            selected.channel_index,
            plot_area_id,
            viewport.map(|(lo, hi)| (lo - offset, hi - offset)),
            offset,
            scale,
        )
    }

    /// The chart points of every channel of one plot, each on its scale (`plot_scales`).
    fn plot_points(
        &mut self,
        channels: &[SelectedChannel],
        plot_area_id: usize,
        viewport: Option<(f64, f64)>,
        same: bool,
    ) -> Vec<Option<Vec<[f64; 2]>>> {
        let scales = self.plot_scales(channels, same);
        channels
            .iter()
            .zip(&scales)
            .map(|(selected, scale)| {
                self.channel_plot_points(selected, plot_area_id, viewport, scale)
            })
            .collect()
    }

    /// How each channel of one plot is drawn: its own range (a compare pair's union, R1), or
    /// with *Same scale* on, one range per display unit (`crate::same_scale`).
    pub(crate) fn plot_scales(&mut self, channels: &[SelectedChannel], same: bool) -> Vec<Scale> {
        let ranges: Vec<Option<(f64, f64)>> =
            channels.iter().map(|c| self.pair_y_range(c)).collect();
        let names: Vec<String> = channels.iter().map(|c| c.channel.name()).collect();
        let members: Vec<Member> = channels
            .iter()
            .zip(&ranges)
            .zip(&names)
            .map(|((c, range), name)| Member {
                name,
                unit: c.channel.unit(),
                range: *range,
                values: self.get_channel_data_ref(c.file_index, c.channel_index),
            })
            .collect();
        same_scale::scales(&members, same, &self.unit_preferences)
    }

    /// Downsampled points of one channel over `viewport` (in the file's own time), scaled to
    /// 0..1 by `y_range` and moved by `offset` seconds onto the tab's time axis. The cache holds
    /// the raw file-time points: offset and scale are applied to the copy returned, so a nudge
    /// smaller than one bucket, or a new pair range, takes effect at once.
    fn compute_viewport_points(
        &mut self,
        file_index: usize,
        channel_index: usize,
        plot_area_id: usize,
        viewport: Option<(f64, f64)>,
        offset: f64,
        scale: &Scale,
    ) -> Option<Vec<[f64; 2]>> {
        let prefs = self.unit_preferences.clone();
        let file = self.files.get(file_index)?;
        let times = file.log.get_times_as_f64();
        let data = self.get_channel_data_ref(file_index, channel_index);
        if times.is_empty() || times.len() != data.len() {
            return None;
        }

        // Derive the cache key for this viewport. The bucketed downsampler
        // below is anchored to a fixed grid, so its output only changes when
        // the first bucket index or the bucket width changes — steady frames
        // (idle, cursor moves within a bucket) reuse the cached points.
        let n_buckets = (MAX_CHART_POINTS / 2).max(1);
        let view_key = match viewport {
            Some((vmin, vmax)) if vmax > vmin => {
                let pad = (vmax - vmin) * 0.1;
                let padded_span = (vmax - vmin) + 2.0 * pad;
                let bucket_size = padded_span / n_buckets as f64;
                if bucket_size <= 0.0 {
                    DownsampleViewKey::Full
                } else {
                    let raw_lo = vmin - pad;
                    DownsampleViewKey::Bucketed {
                        k_lo: (raw_lo / bucket_size).floor() as i64,
                        bucket_bits: bucket_size.to_bits(),
                    }
                }
            }
            _ => DownsampleViewKey::Full,
        };

        let cache_key = (file_index, channel_index, plot_area_id);
        // A constant channel sits at mid-height (`Scale::place`).
        let place = |points: &[[f64; 2]]| -> Vec<[f64; 2]> {
            points
                .iter()
                .map(|p| [p[0] + offset, scale.place(&prefs, p[1])])
                .collect()
        };
        if let Some((cached_key, points)) = self.downsample_cache.get(&cache_key)
            && *cached_key == view_key
        {
            return Some(place(points));
        }

        let downsampled = match view_key {
            DownsampleViewKey::Bucketed { k_lo, bucket_bits } => {
                // Anchored min/max-per-bucket downsampling. Bucket
                // boundaries are at multiples of `bucket_size` from t=0,
                // so during cursor-tracked playback samples slide through
                // a fixed grid instead of being re-bucketed every frame.
                // Without this anchoring, LTTB-by-index re-selects a
                // different "best peak" per frame and the curve jitters
                // at far zoom-out.
                let bucket_size = f64::from_bits(bucket_bits);
                let mut points: Vec<[f64; 2]> = Vec::with_capacity(MAX_CHART_POINTS);
                let mut idx = times.partition_point(|&t| t < k_lo as f64 * bucket_size);
                for k in 0..n_buckets as i64 {
                    let bucket_end = (k_lo + k + 1) as f64 * bucket_size;
                    let mut end_idx = idx;
                    while end_idx < times.len() && times[end_idx] < bucket_end {
                        end_idx += 1;
                    }
                    if end_idx > idx {
                        push_bucket_min_max(&mut points, &times[idx..end_idx], &data[idx..end_idx]);
                    }
                    idx = end_idx;
                }
                points
            }
            DownsampleViewKey::Full => Self::downsample_lttb(times, data, MAX_CHART_POINTS),
        };

        let points = place(&downsampled);
        self.downsample_cache
            .insert(cache_key, (view_key, downsampled));
        Some(points)
    }

    /// Normalize values to 0-1 range for overlay display
    pub fn normalize_points(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
        if points.is_empty() {
            return Vec::new();
        }

        // Find min and max Y values
        let mut min_y = f64::MAX;
        let mut max_y = f64::MIN;
        for point in points {
            min_y = min_y.min(point[1]);
            max_y = max_y.max(point[1]);
        }

        // Handle case where all values are the same
        let range = max_y - min_y;
        if range.abs() < f64::EPSILON {
            // All values are the same, put at 0.5
            return points.iter().map(|p| [p[0], 0.5]).collect();
        }

        // Normalize to 0-1 range
        points
            .iter()
            .map(|p| [p[0], (p[1] - min_y) / range])
            .collect()
    }

    /// Downsample data using the LTTB (Largest Triangle Three Buckets) algorithm.
    /// This preserves visual characteristics while reducing point count for performance.
    ///
    /// A `NaN` value means "no value here" (a lap channel outside a lap) and must break the line,
    /// never pull it to a number. `NaN` samples are left out of the bucket averages and never
    /// chosen while a bucket has a finite sample; a bucket that holds a `NaN` keeps one `NaN`
    /// point in time order, so the line breaks there. For input with no `NaN` the output is
    /// exactly what it was before `NaN` handling was added.
    pub fn downsample_lttb(times: &[f64], values: &[f64], target_points: usize) -> Vec<[f64; 2]> {
        let n = times.len();

        if n <= target_points || target_points < 3 {
            // No downsampling needed
            return times
                .iter()
                .zip(values.iter())
                .map(|(t, v)| [*t, *v])
                .collect();
        }

        let mut result = Vec::with_capacity(target_points);

        // Always include first point
        result.push([times[0], values[0]]);

        // Bucket size
        let bucket_size = (n - 2) as f64 / (target_points - 2) as f64;

        // The anchor of the triangle: the last finite point chosen (the first point when none).
        let mut a_index = 0usize;

        for i in 0..(target_points - 2) {
            // Calculate bucket range
            let bucket_start = ((i as f64 + 1.0) * bucket_size).floor() as usize + 1;
            let bucket_end = (((i + 2) as f64) * bucket_size).floor() as usize + 1;
            let bucket_end = bucket_end.min(n - 1);

            // Calculate average point for next bucket (for triangle calculation)
            let next_bucket_start = bucket_end;
            let next_bucket_end = (((i + 3) as f64) * bucket_size).floor() as usize + 1;
            let next_bucket_end = next_bucket_end.min(n);

            let (avg_x, avg_y) = if next_bucket_start < next_bucket_end {
                let mut count = 0usize;
                let mut sum_x = 0.0f64;
                let mut sum_y = 0.0f64;
                for j in next_bucket_start..next_bucket_end {
                    if !values[j].is_nan() {
                        count += 1;
                        sum_x += times[j];
                        sum_y += values[j];
                    }
                }
                if count > 0 {
                    (sum_x / count as f64, sum_y / count as f64)
                } else {
                    // No value in the next bucket: aim at its middle, level with the anchor
                    let mid = times[next_bucket_start..next_bucket_end]
                        .iter()
                        .sum::<f64>()
                        / (next_bucket_end - next_bucket_start) as f64;
                    (mid, values[a_index])
                }
            } else {
                (times[n - 1], values[n - 1])
            };

            // Find point in current bucket with largest triangle area
            let mut max_area = -1.0f64;
            let mut max_index = None;
            let mut nan_index = None;

            let a_x = times[a_index];
            let a_y = values[a_index];

            for j in bucket_start..bucket_end {
                if values[j].is_nan() {
                    nan_index.get_or_insert(j);
                    continue;
                }
                // Calculate triangle area
                let area =
                    ((a_x - avg_x) * (values[j] - a_y) - (a_x - times[j]) * (avg_y - a_y)).abs();

                if area > max_area || max_index.is_none() {
                    max_area = area;
                    max_index = Some(j);
                }
            }

            match (max_index, nan_index) {
                (Some(m), None) => result.push([times[m], values[m]]),
                (Some(m), Some(gap)) => {
                    // The value and the break, in time order
                    if gap < m {
                        result.push([times[gap], f64::NAN]);
                        result.push([times[m], values[m]]);
                    } else {
                        result.push([times[m], values[m]]);
                        result.push([times[gap], f64::NAN]);
                    }
                }
                (None, Some(gap)) => result.push([times[gap], f64::NAN]),
                // An empty bucket (not reached while n > target_points), as before
                (None, None) => result.push([times[bucket_start], values[bucket_start]]),
            }
            if let Some(m) = max_index {
                a_index = m;
            }
        }

        // Always include last point
        result.push([times[n - 1], values[n - 1]]);

        result
    }
}

/// Push one bucket of the anchored chart downsampler: its minimum and maximum in time order.
/// `NaN` (no value) is never a minimum or maximum; a bucket holding one also gets one `NaN`
/// point in time order, so the line breaks there instead of joining across the gap. For a
/// bucket with no `NaN` the points are the same as before `NaN` handling was added.
fn push_bucket_min_max(points: &mut Vec<[f64; 2]>, times: &[f64], data: &[f64]) {
    let mut min_i: Option<usize> = None;
    let mut max_i: Option<usize> = None;
    let mut gap: Option<usize> = None;
    for (i, &v) in data.iter().enumerate() {
        if v.is_nan() {
            gap.get_or_insert(i);
            continue;
        }
        if min_i.is_none_or(|m| v < data[m]) {
            min_i = Some(i);
        }
        if max_i.is_none_or(|m| v > data[m]) {
            max_i = Some(i);
        }
    }
    let mut picked: Vec<usize> = Vec::with_capacity(3);
    if let (Some(lo), Some(hi)) = (min_i, max_i) {
        picked.push(lo.min(hi));
        if lo != hi {
            picked.push(lo.max(hi));
        }
    }
    if let Some(g) = gap {
        let at = picked.partition_point(|&i| i < g);
        picked.insert(at, g);
    }
    for i in picked {
        points.push([times[i], data[i]]);
    }
}

/// The grid colour scaled by the user's "Show grid" opacity. egui_plot fades finer grid levels
/// on top, so `plot_grid_major` as the base gives major and minor lines.
fn grid_color_with_opacity(base: egui::Color32, alpha: u8) -> egui::Color32 {
    base.gamma_multiply(f32::from(alpha) / 255.0)
}

/// Run `add` with the plot canvas set to `plot_bg` (egui_plot paints its background with
/// `extreme_bg_color`, which the theme sets to `bg_field` for text inputs).
pub(super) fn with_plot_bg<R>(
    ui: &mut egui::Ui,
    plot_bg: egui::Color32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.scope(|ui| {
        ui.visuals_mut().extreme_bg_color = plot_bg;
        add(ui)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use eframe::egui;

    use crate::app::UltraLogApp;
    use crate::parsers::aim::AimChannel;
    use crate::parsers::types::Meta;
    use crate::parsers::{Channel, ColumnStore, EcuType, Log, Value};
    use crate::state::{LoadedFile, Tab};

    /// One "Boost" channel at 10 Hz for `secs` seconds, value `f(t)`.
    fn file(name: &str, secs: usize, f: impl Fn(f64) -> f64) -> LoadedFile {
        let times: Vec<f64> = (0..=secs * 10).map(|i| i as f64 * 0.1).collect();
        let log = Log {
            meta: Meta::Empty,
            channels: vec![Channel::Aim(AimChannel {
                name: "Boost".to_string(),
                unit: String::new(),
            })],
            columns: ColumnStore::from(
                times
                    .iter()
                    .map(|&t| vec![Value::Float(f(t))])
                    .collect::<Vec<_>>(),
            ),
            times,
        };
        LoadedFile::new(PathBuf::from(name), name.to_string(), EcuType::Aim, log)
    }

    /// Tab 0: A = pull peaking at 1.5, B = pull peaking at 1.8, paired on colour slot 0.
    fn comparing_app() -> UltraLogApp {
        let mut app = UltraLogApp::default();
        app.files.push(file("a.csv", 20, |t| 1.5 * (t / 20.0)));
        app.files.push(file("b.csv", 20, |t| 1.8 * (t / 20.0)));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.set_compare_file(0, Some(1));
        app.add_channel(0, 0);
        app.add_channel(1, 0);
        let b = &mut app.tabs[0].selected_channels[1];
        b.color_index = 0; // pair it with A (step 3 does this when pairing)
        app
    }

    /// Run one frame of the chart with pointer `events`, Shift held when `shift`.
    fn frame(
        app: &mut UltraLogApp,
        ctx: &egui::Context,
        shift: bool,
        events: Vec<egui::Event>,
    ) -> egui::Rect {
        let modifiers = egui::Modifiers {
            shift,
            ..Default::default()
        };
        let mut all = vec![egui::Event::ModifiersChanged(modifiers)];
        all.extend(events);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 600.0),
            )),
            events: all,
            ..Default::default()
        };
        let mut rect = egui::Rect::NOTHING;
        let mut out = ctx.run_ui(input, |ui| {
            rect = ui.available_rect_before_wrap();
            app.render_chart(ui);
        });
        out.textures_delta.clear();
        rect
    }

    fn press(x: f32, y: f32, pressed: bool, shift: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: egui::pos2(x, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers {
                shift,
                ..Default::default()
            },
        }
    }

    fn drag(app: &mut UltraLogApp, ctx: &egui::Context, shift: bool, from: f32, to: f32) {
        let y = 200.0;
        let moved = |x: f32| egui::Event::PointerMoved(egui::pos2(x, y));
        frame(app, ctx, shift, vec![moved(from)]);
        frame(app, ctx, shift, vec![press(from, y, true, shift)]);
        for k in 1..=4 {
            let x = from + (to - from) * k as f32 / 4.0;
            frame(app, ctx, shift, vec![moved(x)]);
        }
        frame(app, ctx, shift, vec![press(to, y, false, shift)]);
        frame(app, ctx, shift, vec![]);
    }

    #[test]
    fn shift_drag_selects_a_range_and_leaves_the_view_alone() {
        for (stacked, tracking) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut app = comparing_app();
            app.tabs[0].stacked_mode = stacked;
            app.cursor_tracking = tracking;
            app.set_cursor_time(Some(3.0));
            let ctx = egui::Context::default();
            app.sync_theme(&ctx);
            app.sync_fonts(&ctx);
            for _ in 0..3 {
                frame(&mut app, &ctx, false, vec![]);
            }
            // The first hover clamps the tracking window to the log length
            let hover = egui::Event::PointerMoved(egui::pos2(500.0, 200.0));
            frame(&mut app, &ctx, false, vec![hover]);
            frame(&mut app, &ctx, false, vec![]);
            let before = app.chart_last_x_bounds[&0];

            // Right to left works too: the ends are put in order.
            drag(&mut app, &ctx, true, 700.0, 300.0);
            let (a, b) = app.stats_range().expect("a range is selected");
            assert!(a < b && a > before.0 && b < before.1, "{a} {b} {before:?}");
            let width = (b - a) / (before.1 - before.0);
            assert!(
                (0.35..0.45).contains(&width),
                "stacked {stacked}, tracking {tracking}: {width}"
            );
            assert!(app.range_drag.is_none());
            assert_eq!(app.chart_last_x_bounds[&0], before, "the view moved");
            assert!(!app.get_chart_interacted());
            assert_eq!(app.get_cursor_time(), Some(3.0));

            // Plain click: the cursor moves, the range stays. Shift+click: the reverse.
            frame(
                &mut app,
                &ctx,
                false,
                vec![press(500.0, 200.0, true, false)],
            );
            frame(
                &mut app,
                &ctx,
                false,
                vec![press(500.0, 200.0, false, false)],
            );
            let cursor = app.get_cursor_time();
            assert_ne!(cursor, Some(3.0));
            assert_eq!(app.stats_range(), Some((a, b)));
            frame(&mut app, &ctx, true, vec![]);
            frame(&mut app, &ctx, true, vec![press(600.0, 200.0, true, true)]);
            frame(&mut app, &ctx, true, vec![press(600.0, 200.0, false, true)]);
            assert_eq!(app.stats_range(), None);
            assert_eq!(app.get_cursor_time(), cursor);
        }
    }

    #[test]
    fn closing_the_tab_mid_drag_selects_nothing_on_the_next_tab() {
        let mut app = comparing_app();
        app.tabs.push(Tab::new(1, "b.csv".to_string()));
        app.update_tab_time_range(1);
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        let moved = |x: f32| egui::Event::PointerMoved(egui::pos2(x, 200.0));
        frame(&mut app, &ctx, true, vec![moved(300.0)]);
        frame(&mut app, &ctx, true, vec![moved(300.0)]);
        frame(&mut app, &ctx, true, vec![press(300.0, 200.0, true, true)]);
        frame(&mut app, &ctx, true, vec![moved(400.0)]);
        assert!(app.range_drag.is_some());
        app.close_tab(0);
        frame(&mut app, &ctx, true, vec![moved(500.0)]);
        frame(&mut app, &ctx, true, vec![press(500.0, 200.0, false, true)]);
        frame(&mut app, &ctx, false, vec![]);
        assert!(app.range_drag.is_none());
        assert_eq!(app.stats_range(), None);
    }

    fn click(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    fn view(own: (f64, f64)) -> super::ViewInput {
        super::ViewInput {
            own,
            shared: None,
            interacting: false,
            fresh: false,
            first: false,
            zoom_to: None,
            jump: None,
            follow: None,
            time_range: Some((0.0, 200.0)),
            initial_seconds: 60.0,
            view_window: 30.0,
            scroll_zoom: None,
        }
    }

    #[test]
    fn follow_keeps_the_width_of_the_view_and_moves_its_centre() {
        use super::resolve_view;
        // 20 s wide, the cursor goes to 100 s
        let v = super::ViewInput {
            follow: Some(100.0),
            ..view((10.0, 30.0))
        };
        assert_eq!(resolve_view(&v), (90.0, 110.0));
        // At the ends the view stops and keeps its width
        let v = super::ViewInput {
            follow: Some(2.0),
            ..view((10.0, 30.0))
        };
        assert_eq!(resolve_view(&v), (0.0, 20.0));
        let v = super::ViewInput {
            follow: Some(199.0),
            ..view((10.0, 30.0))
        };
        assert_eq!(resolve_view(&v), (180.0, 200.0));
        // Before the user has moved the view, the first Play keeps the initial 60 s
        let v = super::ViewInput {
            follow: Some(0.0),
            first: true,
            ..view((-1.0, 1.0))
        };
        assert_eq!(resolve_view(&v), (0.0, 60.0));
        // No follow: the view stays, inside the data
        assert_eq!(resolve_view(&view((10.0, 30.0))), (10.0, 30.0));
        assert_eq!(resolve_view(&view((-5.0, 15.0))), (0.0, 20.0));
        assert_eq!(resolve_view(&view((-50.0, 500.0))), (0.0, 200.0));
    }

    #[test]
    fn a_linked_plot_takes_the_tabs_range_unless_the_pointer_works_on_it() {
        use super::resolve_view;
        let linked = super::ViewInput {
            shared: Some((40.0, 80.0)),
            ..view((10.0, 30.0))
        };
        assert_eq!(resolve_view(&linked), (40.0, 80.0));
        let working = super::ViewInput {
            interacting: true,
            ..linked
        };
        assert_eq!(resolve_view(&working), (10.0, 30.0));
        // The first frame of another tab: egui's memory is the other tab's range
        let fresh = super::ViewInput {
            fresh: true,
            ..working
        };
        assert_eq!(resolve_view(&fresh), (40.0, 80.0));
        // A requested range wins over all of it
        let zoom = super::ViewInput {
            zoom_to: Some((5.0, 6.0)),
            follow: Some(100.0),
            ..working
        };
        assert_eq!(resolve_view(&zoom), (5.0, 6.0));
    }

    /// A long log with one channel on the chart, drawn until the view is steady.
    fn long_app(stacked: bool) -> (UltraLogApp, egui::Context) {
        let mut app = UltraLogApp::default();
        app.files.push(file("long.csv", 300, |t| t.sin()));
        app.tabs.push(Tab::new(0, "long.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.tabs[0].stacked_mode = stacked;
        // With Follow on a log opens at the follow window
        app.current_view_window = 60.0;
        app.add_channel(0, 0);
        app.set_cursor_time(Some(0.0));
        app.set_cursor_record(Some(0));
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        for _ in 0..3 {
            frame(&mut app, &ctx, false, vec![]);
        }
        (app, ctx)
    }

    /// Q3 / D-3: the view goes with a cursor that moves, a click on the chart does not move
    /// it, a pan pauses it, playback does not end the pause and a step does.
    #[test]
    fn follow_goes_with_the_cursor_and_a_pan_pauses_it() {
        for stacked in [false, true] {
            let (mut app, ctx) = long_app(stacked);
            assert_eq!(app.tabs[0].x_bounds, Some((0.0, 60.0)), "the initial view");

            // A scrub or a step: the cursor moves, the view goes with it at the same width
            app.set_cursor_time(Some(150.0));
            frame(&mut app, &ctx, false, vec![]);
            frame(&mut app, &ctx, false, vec![]);
            assert_eq!(
                app.tabs[0].x_bounds,
                Some((120.0, 180.0)),
                "stacked {stacked}"
            );

            // A click on the chart moves the cursor and not the view
            let at = egui::pos2(300.0, 200.0);
            frame(&mut app, &ctx, false, vec![egui::Event::PointerMoved(at)]);
            frame(&mut app, &ctx, false, vec![press(at.x, at.y, true, false)]);
            frame(&mut app, &ctx, false, vec![press(at.x, at.y, false, false)]);
            frame(&mut app, &ctx, false, vec![]);
            assert_ne!(app.get_cursor_time(), Some(150.0));
            assert_eq!(
                app.tabs[0].x_bounds,
                Some((120.0, 180.0)),
                "stacked {stacked}"
            );
            assert!(!app.tabs[0].follow_paused);

            // A pan during playback pauses Follow
            app.is_playing = true;
            frame(&mut app, &ctx, false, vec![]);
            frame(&mut app, &ctx, false, vec![]);
            let before = app.tabs[0].x_bounds.unwrap();
            drag(&mut app, &ctx, false, 600.0, 400.0);
            assert!(app.tabs[0].follow_paused, "stacked {stacked}");
            let panned = app.tabs[0].x_bounds.unwrap();
            assert!(panned.0 > before.0, "{panned:?} {before:?}");

            // Playback ticks move the cursor and leave the view where the user put it
            let cursor = app.get_cursor_time().unwrap();
            app.set_cursor_time(Some(cursor + 20.0));
            frame(&mut app, &ctx, false, vec![]);
            assert!(app.tabs[0].follow_paused);
            assert_eq!(app.tabs[0].x_bounds, Some(panned));
            app.is_playing = false;
            frame(&mut app, &ctx, false, vec![]);

            // A step (any cursor move that is not playback) ends the pause
            app.set_cursor_time(Some(30.0));
            frame(&mut app, &ctx, false, vec![]);
            frame(&mut app, &ctx, false, vec![]);
            assert!(!app.tabs[0].follow_paused);
            let (lo, hi) = app.tabs[0].x_bounds.unwrap();
            assert!((lo + hi) / 2.0 - 30.0 < 1e-6 && lo >= 0.0, "{lo} {hi}");

            // A new Play ends a pause too
            app.pause_follow();
            app.is_playing = true;
            frame(&mut app, &ctx, false, vec![]);
            assert!(!app.tabs[0].follow_paused);
        }
    }

    /// Review of PR E: the last playback tick moves the cursor in the frame that stops
    /// playback, and that move must not end a pause.
    #[test]
    fn stopping_playback_does_not_end_a_pause() {
        let (mut app, ctx) = long_app(false);
        app.set_cursor_time(Some(150.0));
        frame(&mut app, &ctx, false, vec![]);
        app.is_playing = true;
        frame(&mut app, &ctx, false, vec![]);
        drag(&mut app, &ctx, false, 600.0, 400.0);
        assert!(app.tabs[0].follow_paused);
        let panned = app.tabs[0].x_bounds;

        // Space: the tick has moved the cursor, then playback stops, in one frame
        app.set_cursor_time(Some(151.0));
        app.is_playing = false;
        frame(&mut app, &ctx, false, vec![]);
        frame(&mut app, &ctx, false, vec![]);
        assert!(app.tabs[0].follow_paused);
        assert_eq!(app.tabs[0].x_bounds, panned);

        // The Follow button's request brings the view back to the cursor
        app.tabs[0].follow_paused = false;
        app.follow_request = true;
        frame(&mut app, &ctx, false, vec![]);
        frame(&mut app, &ctx, false, vec![]);
        assert_eq!(app.tabs[0].x_bounds, Some((121.0, 181.0)));
    }

    /// Review of PR E: a range asked for after a plot has drawn (its right-click menu, the
    /// toolbar) is shown in the next frame, not thrown away at the end of this one.
    #[test]
    fn a_range_asked_for_during_a_frame_is_shown_in_the_next() {
        for stacked in [false, true] {
            let (mut app, ctx) = long_app(stacked);
            app.cursor_tracking = false;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    app.render_chart(ui);
                    // What Fit in the plot menu does, after the plots have drawn
                    app.zoom_to_range = Some((0.0, 300.0));
                },
            );
            out.textures_delta.clear();
            assert_eq!(
                app.zoom_to_range,
                Some((0.0, 300.0)),
                "kept for the next frame"
            );
            frame(&mut app, &ctx, false, vec![]);
            assert_eq!(
                app.tabs[0].x_bounds,
                Some((0.0, 300.0)),
                "stacked {stacked}"
            );
            assert_eq!(app.zoom_to_range, None);
            frame(&mut app, &ctx, false, vec![]);
            assert_eq!(app.tabs[0].x_bounds, Some((0.0, 300.0)), "and it stays");
        }
    }

    /// Review of PR E: a marker from the plot menu goes on log A's own record, and nowhere
    /// when log A has no data at that time.
    #[test]
    fn a_marker_from_the_plot_menu_is_not_put_past_the_end_of_log_a() {
        let mut app = comparing_app();
        let end = *app.files[0].log.times.last().unwrap();
        // Log B is moved to start where log A ends, so the tab goes on past log A
        app.set_b_offset(0, end);
        let before = app.markers(0).len();
        app.add_marker_at(end + 1.0);
        assert_eq!(app.markers(0).len(), before, "log A has no record there");
        app.add_marker_at(end / 2.0);
        assert_eq!(app.markers(0).len(), before + 1);
    }

    /// D-4: stacked plots show one time range; with independent time each keeps its own and
    /// the tab's range is the first plot's.
    #[test]
    fn stacked_plots_share_one_time_range() {
        let (mut app, ctx) = long_app(true);
        app.cursor_tracking = false;
        let channel = app.files[0].log.channels[0].clone();
        app.files[0].log.channels.push(channel);
        let column = app.files[0].log.channel(0).unwrap().to_vec();
        app.files[0].log.columns.push_column(column);
        app.create_plot_area("Plot 2".to_string());
        let second = app.tabs[0].plot_areas[1].id;
        app.add_channel_to_plot(0, 1, second);
        for _ in 0..3 {
            frame(&mut app, &ctx, false, vec![]);
        }
        let first = app.tabs[0].plot_areas[0].id;
        // Pan the first plot: the second shows the same range
        drag(&mut app, &ctx, false, 600.0, 400.0);
        frame(&mut app, &ctx, false, vec![]);
        let shared = app.tabs[0].x_bounds.unwrap();
        assert!(shared.0 > 0.0);
        assert_eq!(app.chart_last_x_bounds[&first], shared);
        assert_eq!(app.chart_last_x_bounds[&second], shared);

        // A drag that starts on the first plot and ends over the second is still the first
        // plot's pan (review of PR E: the second plot's old range won, and the pan was lost)
        let first_y = 150.0;
        let second_y = app.chart_top + 300.0 + 150.0;
        let at = |x: f32, y: f32| egui::Event::PointerMoved(egui::pos2(x, y));
        frame(&mut app, &ctx, false, vec![at(600.0, first_y)]);
        frame(
            &mut app,
            &ctx,
            false,
            vec![press(600.0, first_y, true, false)],
        );
        frame(&mut app, &ctx, false, vec![at(500.0, first_y)]);
        frame(&mut app, &ctx, false, vec![at(450.0, second_y)]);
        frame(&mut app, &ctx, false, vec![at(400.0, second_y)]);
        let during = app.tabs[0].x_bounds.unwrap();
        assert!(during.0 > shared.0, "{during:?} {shared:?}");
        frame(
            &mut app,
            &ctx,
            false,
            vec![press(400.0, second_y, false, false)],
        );
        frame(&mut app, &ctx, false, vec![]);
        let after = app.tabs[0].x_bounds.unwrap();
        assert!(after.0 >= during.0, "the pan is kept: {after:?} {during:?}");
        assert_eq!(app.chart_last_x_bounds[&first], after);
        assert_eq!(app.chart_last_x_bounds[&second], after);
        let shared = after;

        // Independent: the first plot moves alone, and the tab's range is the first plot's
        app.tabs[0].independent_time = true;
        frame(&mut app, &ctx, false, vec![]);
        drag(&mut app, &ctx, false, 600.0, 400.0);
        frame(&mut app, &ctx, false, vec![]);
        assert_eq!(app.chart_last_x_bounds[&second], shared);
        assert_ne!(app.chart_last_x_bounds[&first], shared);
        assert_eq!(app.tabs[0].x_bounds, Some(app.chart_last_x_bounds[&first]));
    }

    #[test]
    fn a_click_on_a_flag_moves_the_cursor_to_its_marker() {
        for compare in [false, true] {
            let mut app = comparing_app();
            if !compare {
                app.set_compare_file(0, None);
            }
            // Record 10 of log A or of log B, which starts 0.3 s later
            let file_index = usize::from(compare);
            if compare {
                app.set_b_offset(0, 0.3);
            }
            let f = &app.files[file_index];
            let marker = crate::markers::Marker::new(f, 10, None, "knock").unwrap();
            let time = f.log.times[10] + app.tabs[0].time_offset(file_index);
            app.add_markers(file_index, vec![marker]);

            let ctx = egui::Context::default();
            app.sync_theme(&ctx);
            app.sync_fonts(&ctx);
            app.cursor_tracking = false;
            let rect = frame(&mut app, &ctx, false, vec![]);
            frame(&mut app, &ctx, false, vec![]);
            let (t0, t1) = app.chart_last_x_bounds[&0];
            let toolbar = app.chart_top - rect.top();
            // The plot's frame is the chart rect less the axis, so search along the flag row
            let mut hits = 0;
            for dx in 0..40 {
                let x = rect.left()
                    + ((time - t0) / (t1 - t0)) as f32 * rect.width()
                    + (dx - 20) as f32 * 2.0;
                // Below the chart toolbar, in the flag row of the plot
                let pos = egui::pos2(x, rect.top() + 12.0 + toolbar);
                app.set_cursor_time(Some(0.0));
                app.set_cursor_record(Some(0));
                frame(&mut app, &ctx, false, vec![egui::Event::PointerMoved(pos)]);
                frame(&mut app, &ctx, false, vec![click(pos, true)]);
                frame(&mut app, &ctx, false, vec![click(pos, false)]);
                if app
                    .get_cursor_time()
                    .is_some_and(|c| (c - time).abs() < 1e-9)
                {
                    hits += 1;
                }
            }
            // A click on the plot beside it gives its own time, not exactly this one
            assert!(
                hits >= 3,
                "compare {compare}: {hits} clicks reached the flag"
            );
        }
    }

    #[test]
    fn find_steps_through_the_places_and_wraps() {
        let mut app = UltraLogApp::default();
        // Over 1 from 2.0 to 3.0 s and from 6.0 to 7.0 s
        let pulse = |t: f64| f64::from((1.95..3.05).contains(&t) || (5.95..7.05).contains(&t));
        app.files.push(file("a.csv", 10, pulse));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.add_channel(0, 0);
        app.set_cursor_time(Some(0.0));
        app.set_cursor_record(Some(0));
        app.tabs[0].find.formula = "Boost > 0.5".to_string();
        let record = |app: &UltraLogApp| app.get_cursor_record().unwrap();
        for (forward, want) in [(true, 20), (true, 60), (true, 20), (false, 60), (false, 20)] {
            app.find_step(forward);
            assert_eq!(record(&app), want);
            assert_eq!(app.get_jump_to_time(), Some(want as f64 * 0.1));
        }
        // It draws in both modes
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        for stacked in [false, true] {
            app.tabs[0].stacked_mode = stacked;
            frame(&mut app, &ctx, false, vec![]);
        }
        // A new search stays on a place the cursor is already in; nothing found does not move it
        app.set_cursor_time(Some(6.5));
        app.set_cursor_record(Some(65));
        app.tabs[0].find.result = None;
        app.find_step(true);
        assert_eq!(record(&app), 65);
        app.tabs[0].find.formula = "Boost > 5".to_string();
        app.tabs[0].find.result = None;
        app.find_step(true);
        assert_eq!(record(&app), 65);
        assert_eq!(app.tabs[0].find.places(), []);
        app.tabs[0].find.formula = "Nope > 5".to_string();
        app.tabs[0].find.result = None;
        app.find_step(true);
        assert!(matches!(app.tabs[0].find.result, Some(Err(_))));
    }

    /// D5: a jump moves every stacked plot, not only the first.
    #[test]
    fn a_jump_moves_every_stacked_plot() {
        let mut app = UltraLogApp::default();
        app.files.push(file("a.csv", 300, |t| t));
        app.files.push(file("b.csv", 300, |t| 2.0 * t));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.set_compare_file(0, Some(1));
        app.cursor_tracking = false;
        app.add_channel(0, 0);
        app.toggle_stacked_mode();
        app.create_plot_area("Plot 2".to_string());
        let second = app.tabs[0].plot_areas[1].id;
        // Log A's line in the first plot, log B's in the second
        assert_eq!(app.tabs[0].selected_channels.len(), 2);
        app.tabs[0].plot_areas[0].channel_indices = vec![0];
        app.tabs[0].plot_areas[1].channel_indices = vec![1];

        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        for _ in 0..3 {
            frame(&mut app, &ctx, false, vec![]);
        }
        app.set_jump_to_time(Some(250.0));
        for _ in 0..3 {
            frame(&mut app, &ctx, false, vec![]);
        }
        assert_eq!(app.get_jump_to_time(), None);
        let first = app.tabs[0].plot_areas[0].id;
        let (a, b) = (
            app.chart_last_x_bounds[&first],
            app.chart_last_x_bounds[&second],
        );
        assert!(a.0 < 250.0 && 250.0 < a.1, "the first plot shows it: {a:?}");
        assert_eq!(a, b, "both plots show the same range");
    }

    #[test]
    fn zoom_to_range_shows_the_range_and_stays() {
        let mut app = comparing_app();
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        frame(&mut app, &ctx, false, vec![]);
        app.cursor_tracking = false;
        app.zoom_to_range = Some((4.0, 6.0));
        for _ in 0..4 {
            frame(&mut app, &ctx, false, vec![]);
        }
        let (a, b) = app.chart_last_x_bounds[&0];
        assert!((a - 4.0).abs() < 1e-6 && (b - 6.0).abs() < 1e-6, "{a} {b}");
    }

    #[test]
    fn range_statistics_follow_each_logs_own_time() {
        let mut app = comparing_app();
        app.set_stats_range(Some((4.0, 2.0)));
        assert_eq!(app.stats_range(), Some((2.0, 4.0)));
        let [a, b] = [0, 1].map(|i| app.tabs[0].selected_channels[i].clone());
        let mean = |app: &mut UltraLogApp, s, r| app.channel_range_stats(s, r).0.map(|s| s.mean);
        assert!((mean(&mut app, &a, (2.0, 4.0)).unwrap() - 1.5 * 3.0 / 20.0).abs() < 1e-9);
        // Log B moved 1 s later: tab time 2..4 is its own 1..3.
        app.set_b_offset(0, 1.0);
        assert!((mean(&mut app, &b, (2.0, 4.0)).unwrap() - 1.8 * 2.0 / 20.0).abs() < 1e-9);
        // Before log B starts there is nothing to show, and no 0.
        app.set_b_offset(0, 10.0);
        assert_eq!(mean(&mut app, &b, (2.0, 4.0)), None);
        assert!(app.channel_range_stats(&a, (2.0, 4.0)).0.is_some());

        // The range is cut to the data when log B leaves, and dropped when nothing is left.
        app.set_stats_range(Some((15.0, 28.0)));
        app.set_compare_file(0, None);
        assert_eq!(app.stats_range(), Some((15.0, 20.0)));
        app.tabs[0].stats_range = Some((25.0, 28.0));
        app.update_tab_time_range(0);
        assert_eq!(app.stats_range(), None);
    }

    #[test]
    fn a_pair_shares_one_y_range() {
        let mut app = comparing_app();
        let [a, b] = [0, 1].map(|i| app.tabs[0].selected_channels[i].clone());
        assert_eq!(app.pair_y_range(&a), Some((0.0, 1.8)));
        assert_eq!(app.pair_y_range(&b), Some((0.0, 1.8)));

        // A's peak sits below B's on the shared scale.
        let pa = app.plot_points(std::slice::from_ref(&a), 0, None, false)[0]
            .clone()
            .unwrap();
        let pb = app.plot_points(std::slice::from_ref(&b), 0, None, false)[0]
            .clone()
            .unwrap();
        let top = |p: &[[f64; 2]]| p.iter().map(|q| q[1]).fold(f64::MIN, f64::max);
        assert!((top(&pa) - 1.5 / 1.8).abs() < 1e-9);
        assert!((top(&pb) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_nudge_smaller_than_a_bucket_moves_log_b() {
        let mut app = comparing_app();
        let b = app.tabs[0].selected_channels[1].clone();
        let viewport = Some((0.0, 20.0));
        let points = |app: &mut UltraLogApp| {
            app.plot_points(std::slice::from_ref(&b), 0, viewport, false)[0]
                .clone()
                .unwrap()
        };
        let before = points(&mut app);

        // 0.01 s is far below the bucket width over a 20 s view, so the cache key may not
        // change; the points must move anyway.
        app.set_b_offset(0, 0.01);
        let after = points(&mut app);
        assert_eq!(before.len(), after.len());
        for (p, q) in before.iter().zip(&after) {
            assert!((q[0] - p[0] - 0.01).abs() < 1e-9);
            assert_eq!(p[1], q[1]);
        }
    }

    #[test]
    fn hover_rows_read_the_pointer_time_not_the_cursor() {
        let mut app = comparing_app();
        app.set_b_offset(0, -5.0);
        app.tabs[0].cursor_time = Some(10.0);
        let channels = app.tabs[0].selected_channels.clone();
        // The cursor legend stays at 10 s; the pointer at 4 s reads A at 4 s and B at 9 s.
        let cursor = app.series_rows(&channels);
        let hover = app.series_rows_at(&channels, Some(4.0));
        assert_eq!(cursor[0].value.as_deref(), Some("0.75"));
        assert_eq!(hover[0].value.as_deref(), Some("0.30"));
        assert_eq!(hover[1].value.as_deref(), Some("0.81"));
        assert_eq!(hover[1].tag, Some("B"));
        // Past log B's end (file time 25 s > 20 s): a dash, not a stale value.
        assert_eq!(app.series_rows_at(&channels, Some(19.5))[1].value, None);
    }

    #[test]
    fn legend_values_come_from_each_logs_own_record() {
        let mut app = comparing_app();
        app.set_b_offset(0, -5.0);
        app.tabs[0].cursor_time = Some(10.0);
        let channels = app.tabs[0].selected_channels.clone();
        let rows = app.series_rows(&channels);
        assert_eq!(rows[0].tag, Some("A"));
        assert_eq!(rows[1].tag, Some("B"));
        // A at t = 10: 0.75. B at file time 15: 1.35.
        assert_eq!(rows[0].value.as_deref(), Some("0.75"));
        assert_eq!(rows[1].value.as_deref(), Some("1.35"));

        // Past B's end (file time 20 + 5 = 25 > 20): no B value.
        app.tabs[0].cursor_time = Some(19.0);
        app.set_b_offset(0, -5.0);
        let rows = app.series_rows(&channels);
        assert!(rows[0].value.is_some());
        assert_eq!(rows[1].value, None);
    }

    /// LTTB as it was before NaN handling, kept to pin that finite input is unchanged.
    fn lttb_before_nan(times: &[f64], values: &[f64], target_points: usize) -> Vec<[f64; 2]> {
        let n = times.len();
        if n <= target_points || target_points < 3 {
            return times.iter().zip(values).map(|(t, v)| [*t, *v]).collect();
        }
        let mut result = vec![[times[0], values[0]]];
        let bucket_size = (n - 2) as f64 / (target_points - 2) as f64;
        let mut a_index = 0usize;
        for i in 0..(target_points - 2) {
            let bucket_start = ((i as f64 + 1.0) * bucket_size).floor() as usize + 1;
            let bucket_end = ((((i + 2) as f64) * bucket_size).floor() as usize + 1).min(n - 1);
            let next_start = bucket_end;
            let next_end = ((((i + 3) as f64) * bucket_size).floor() as usize + 1).min(n);
            let (avg_x, avg_y) = if next_start < next_end {
                let count = (next_end - next_start) as f64;
                let sx: f64 = times[next_start..next_end].iter().sum();
                let sy: f64 = values[next_start..next_end].iter().sum();
                (sx / count, sy / count)
            } else {
                (times[n - 1], values[n - 1])
            };
            let mut max_area = -1.0f64;
            let mut max_index = bucket_start;
            let (a_x, a_y) = (times[a_index], values[a_index]);
            for j in bucket_start..bucket_end {
                let area =
                    ((a_x - avg_x) * (values[j] - a_y) - (a_x - times[j]) * (avg_y - a_y)).abs();
                if area > max_area {
                    max_area = area;
                    max_index = j;
                }
            }
            result.push([times[max_index], values[max_index]]);
            a_index = max_index;
        }
        result.push([times[n - 1], values[n - 1]]);
        result
    }

    /// A noisy finite series (xorshift), with repeats and a flat stretch.
    fn noisy(n: usize) -> (Vec<f64>, Vec<f64>) {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let times: Vec<f64> = (0..n).map(|i| i as f64 * 0.01).collect();
        let values = (0..n)
            .map(|i| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                if (4000..4500).contains(&i) {
                    2.0
                } else {
                    (i as f64 * 0.003).sin() * 50.0 + (state % 1000) as f64 / 100.0
                }
            })
            .collect();
        (times, values)
    }

    #[test]
    fn lttb_is_unchanged_for_finite_input() {
        let (times, values) = noisy(30_000);
        for target in [3, 100, 2000, 29_999] {
            let new = UltraLogApp::downsample_lttb(&times, &values, target);
            let old = lttb_before_nan(&times, &values, target);
            let bits = |v: &[[f64; 2]]| {
                v.iter()
                    .map(|p| (p[0].to_bits(), p[1].to_bits()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(bits(&new), bits(&old), "target {target}");
        }
    }

    #[test]
    fn lttb_keeps_a_break_where_values_are_nan() {
        let (times, mut values) = noisy(10_000);
        for v in &mut values[3000..6000] {
            *v = f64::NAN;
        }
        let points = UltraLogApp::downsample_lttb(&times, &values, 500);
        // The gap is in the output as NaN, and no finite point is taken from inside it
        assert!(points.iter().any(|p| p[1].is_nan()));
        for p in &points {
            let i = (p[0] / 0.01).round() as usize;
            if (3000..6000).contains(&i) {
                assert!(p[1].is_nan(), "a value at {i} inside the gap");
            } else {
                assert!(p[1].is_finite(), "NaN at {i} outside the gap");
            }
        }
        // Points stay in time order, and the values either side still show their peaks
        assert!(points.windows(2).all(|w| w[0][0] <= w[1][0]));
        let finite_max = points
            .iter()
            .filter(|p| p[1].is_finite())
            .map(|p| p[1])
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(finite_max > 45.0);
    }

    #[test]
    fn bucket_min_max_skips_nan_and_marks_the_break() {
        let mut points = Vec::new();
        super::push_bucket_min_max(
            &mut points,
            &[0.0, 1.0, 2.0, 3.0],
            &[f64::NAN, 5.0, 1.0, 3.0],
        );
        assert_eq!(points.len(), 3);
        assert!(points[0][1].is_nan() && points[0][0] == 0.0);
        assert_eq!(&points[1..], &[[1.0, 5.0], [2.0, 1.0]]);

        // All NaN: one break point
        let mut points = Vec::new();
        super::push_bucket_min_max(&mut points, &[0.0, 1.0], &[f64::NAN, f64::NAN]);
        assert_eq!(points.len(), 1);
        assert!(points[0][1].is_nan());

        // Finite: first minimum, first maximum, in time order, as before
        let mut points = Vec::new();
        super::push_bucket_min_max(&mut points, &[0.0, 1.0, 2.0, 3.0], &[2.0, 9.0, 1.0, 9.0]);
        assert_eq!(points, vec![[1.0, 9.0], [2.0, 1.0]]);
        let mut points = Vec::new();
        super::push_bucket_min_max(&mut points, &[0.0, 1.0], &[4.0, 4.0]);
        assert_eq!(points, vec![[0.0, 4.0]]);
    }

    #[test]
    fn a_nan_value_shows_no_number_in_the_legend() {
        let mut app = UltraLogApp::default();
        app.files.push(file("a.csv", 20, |t| {
            if (5.0..10.0).contains(&t) {
                f64::NAN
            } else {
                t
            }
        }));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.add_channel(0, 0);
        let channels = app.tabs[0].selected_channels.clone();
        assert_eq!(app.series_rows_at(&channels, Some(7.0))[0].value, None);
        assert!(app.series_rows_at(&channels, Some(12.0))[0].value.is_some());
    }

    #[test]
    fn a_nan_value_stays_nan_on_the_plot_scale() {
        let scale = crate::same_scale::Scale::own((1.0, 1.0));
        let prefs = crate::units::UnitPreferences::default();
        // Even a constant channel's NaN is not put at mid-height
        assert!(scale.place(&prefs, f64::NAN).is_nan());
        assert_eq!(scale.place(&prefs, 1.0), 0.5);
    }
}

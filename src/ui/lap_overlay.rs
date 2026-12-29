//! Lap overlay (lap delta design, Q2): a channel of two laps of one log over distance, and the
//! delta between them. Both laps are traced against the second lap's path, so they meet by place,
//! not by time. A click on a plot puts the cursor on the first lap at that place.

use std::sync::Arc;

use eframe::egui;
use egui_plot::{Line, LineStyle, Plot, PlotPoints};
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::lap_timing::{self, LapTrace, RefPath};
use crate::ui::components;
use crate::ui::theme;

use super::laps::Reference;

/// What the traces were made from; a change of any part makes them again.
#[derive(Clone, Debug, PartialEq)]
struct OverlayKey {
    load_id: u64,
    channel: usize,
    lap: usize,
    against: usize,
    /// Start and end of both laps (a moved line changes them)
    times: [u64; 4],
}

/// The overlay window's state (one window, for the active tab's log).
#[derive(Debug, Default)]
pub struct OverlayState {
    pub open: bool,
    /// Log channel shown; `None` picks a speed channel
    pub channel: Option<usize>,
    /// Lap numbers; `None` picks the last lap and the reference (or best) lap
    pub lap: Option<usize>,
    pub against: Option<usize>,
    /// The log the picks were made for
    load_id: Option<u64>,
    cache: Option<(OverlayKey, Arc<(LapTrace, LapTrace)>)>,
}

/// A speed channel by name, else the first channel.
fn default_channel(names: &[String]) -> usize {
    let lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    ["vehicle speed", "gps speed", "speed"]
        .iter()
        .find_map(|want| lower.iter().position(|n| n.contains(want)))
        .unwrap_or(0)
}

/// The finite (distance, value) points of a trace.
fn points(trace: &LapTrace, delta: bool, convert: impl Fn(f64) -> f64) -> Vec<[f64; 2]> {
    trace
        .dist
        .iter()
        .zip(if delta { &trace.delta } else { &trace.value })
        .map(|(&d, &v)| [d, if delta { v } else { convert(v) }])
        .collect()
}

/// The value nearest distance `d` within 20 m.
fn nearest(points: &[[f64; 2]], d: f64) -> Option<f64> {
    points
        .iter()
        .filter(|p| p[0].is_finite() && p[1].is_finite() && (p[0] - d).abs() <= 20.0)
        .min_by(|a, b| (a[0] - d).abs().total_cmp(&(b[0] - d).abs()))
        .map(|p| p[1])
}

impl UltraLogApp {
    pub(crate) fn open_lap_overlay(&mut self) {
        self.laps.overlay.open = true;
    }

    /// The two traces for the current picks, made again only when an input changed.
    fn overlay_traces(&mut self, file_idx: usize) -> Option<Arc<(LapTrace, LapTrace)>> {
        let file = self.files.get(file_idx)?;
        let load_id = file.load_id;
        let log = self.laps_of(file_idx)?;
        let track = log.track.clone()?;
        let ov = &self.laps.overlay;
        let channel = ov.channel?;
        let lap = log.table.lap(ov.lap?)?.clone();
        let against = log.table.lap(ov.against?)?.clone();
        let key = OverlayKey {
            load_id,
            channel,
            lap: lap.number,
            against: against.number,
            times: [
                lap.start_t.to_bits(),
                lap.end_t.to_bits(),
                against.start_t.to_bits(),
                against.end_t.to_bits(),
            ],
        };
        if let Some((k, traces)) = &self.laps.overlay.cache
            && *k == key
        {
            return Some(traces.clone());
        }
        let reference = RefPath::from_lap(&track, &against)?;
        let times = self.files[file_idx].log.get_times_as_f64();
        let values = self.get_channel_data_ref(file_idx, channel);
        // A ragged column is not one value per record: reading it by record is misaligned
        if values.len() != times.len() {
            return None;
        }
        let traces = Arc::new((
            lap_timing::lap_trace(times, values, &track, &lap, &reference),
            lap_timing::lap_trace(times, values, &track, &against, &reference),
        ));
        self.laps.overlay.cache = Some((key, traces.clone()));
        Some(traces)
    }

    /// MCP `get_lap_overlay`: both traces in the log's own unit, made by `lap_trace` directly,
    /// so the window's cache is not touched (R14).
    pub(crate) fn lap_overlay_info(
        &mut self,
        p: &crate::ipc::commands::LapOverlayParams,
    ) -> Result<crate::ipc::commands::LapOverlayInfo, String> {
        use crate::ipc::commands::{LapOverlayInfo, OverlaySeries};
        let file_idx = self.file_index(&p.file_id)?;
        let log = self
            .ensure_laps(file_idx)
            .ok_or("The file is not loaded")?
            .clone();
        let track = log
            .track
            .clone()
            .ok_or("The log has no GPS latitude and longitude channels")?;
        let lap_of = |n: usize| {
            log.table
                .lap(n)
                .cloned()
                .ok_or_else(|| format!("Lap {n} is not a full lap of the log. Call get_laps"))
        };
        let (lap, against) = (lap_of(p.lap)?, lap_of(p.against)?);
        let file = &self.files[file_idx];
        let channel = file
            .log
            .channels
            .iter()
            .position(|c| c.name().eq_ignore_ascii_case(p.channel_name.trim()))
            .ok_or_else(|| {
                format!(
                    "The log has no channel {} (computed channels are not read)",
                    p.channel_name
                )
            })?;
        let (name, unit) = (
            file.log.channels[channel].name(),
            file.log.channels[channel].unit().to_string(),
        );
        let reference = RefPath::from_lap(&track, &against)
            .ok_or("The second lap has no path to measure along")?;
        let times = file.log.get_times_as_f64();
        let values = self.get_channel_data_ref(file_idx, channel);
        if values.len() != times.len() {
            return Err("The channel is not one value per record".to_string());
        }
        let a = lap_timing::lap_trace(times, values, &track, &lap, &reference);
        let b = lap_timing::lap_trace(times, values, &track, &against, &reference);
        let series = |dist: &[f64], vals: &[f64]| {
            let (d, v): (Vec<f64>, Vec<f64>) = dist
                .iter()
                .zip(vals)
                .filter(|(d, v)| d.is_finite() && v.is_finite())
                .map(|(d, v)| (*d, *v))
                .unzip();
            let total_samples = d.len();
            let (distance_m, values, downsampled) = Self::limit_samples(d, v, p.max_points);
            OverlaySeries {
                distance_m,
                values,
                total_samples,
                downsampled,
            }
        };
        Ok(LapOverlayInfo {
            channel: name,
            unit,
            lap: lap.number,
            against: against.number,
            lap_time_s: lap.end_t - lap.start_t,
            against_time_s: against.end_t - against.start_t,
            lap_values: series(&a.dist, &a.value),
            against_values: series(&b.dist, &b.value),
            delta_s: series(&a.dist, &a.delta),
        })
    }

    /// The overlay window, for the active tab's log.
    pub(crate) fn render_lap_overlay(&mut self, ctx: &egui::Context) {
        if !self.laps.overlay.open {
            return;
        }
        let Some(file_idx) = self.active_tab.map(|t| self.tabs[t].file_index) else {
            return;
        };
        self.ensure_laps(file_idx);
        let mut open = true;
        let response = components::window(t!("laps.overlay_title"))
            .id(egui::Id::unique("ultralog_lap_overlay"))
            .open(&mut open)
            .default_width(640.0)
            .default_height(460.0)
            .resizable(true)
            .show(ctx, |ui| self.lap_overlay_body(ui, file_idx));
        components::finish_window(ctx, response.as_ref().map(|r| &r.response), &mut open);
        self.laps.overlay.open = open;
    }

    /// Fill in the picks the user has not made (or that no longer exist).
    fn settle_overlay_picks(&mut self, file_idx: usize) -> bool {
        let file = &self.files[file_idx];
        let load_id = file.load_id;
        let count = file.log.channels.len();
        let Some(log) = self.laps_of(file_idx) else {
            return false;
        };
        let numbers: Vec<usize> = log.table.full_laps().map(|l| l.number).collect();
        let (Some(&last), false) = (numbers.last(), count == 0) else {
            return false;
        };
        let reference = match log.reference {
            Reference::Lap(n) => Some(n),
            _ => log.table.best.map(|b| log.table.laps[b].number),
        };
        // When the last lap is the reference itself, the default was a lap against itself:
        // two identical lines. The fastest other lap is the comparison then (H8).
        let other = |not: usize| {
            log.table
                .full_laps()
                .filter(|l| l.number != not)
                .min_by(|a, b| a.time_s.total_cmp(&b.time_s))
                .map(|l| l.number)
        };
        let against = match reference {
            Some(r) if r != last => r,
            _ => other(last).unwrap_or(last),
        };
        let default = || {
            let names: Vec<String> = self.files[file_idx]
                .log
                .channels
                .iter()
                .map(|c| c.name())
                .collect();
            default_channel(&names)
        };
        let ov = &mut self.laps.overlay;
        if ov.load_id != Some(load_id) {
            *ov = OverlayState {
                open: ov.open,
                load_id: Some(load_id),
                ..OverlayState::default()
            };
        }
        if ov.channel.is_none_or(|c| c >= count) {
            ov.channel = Some(default());
        }
        if ov.lap.is_none_or(|n| !numbers.contains(&n)) {
            ov.lap = Some(last);
        }
        if ov.against.is_none_or(|n| !numbers.contains(&n)) {
            ov.against = Some(against);
        }
        true
    }

    fn lap_overlay_body(&mut self, ui: &mut egui::Ui, file_idx: usize) {
        if !self.settle_overlay_picks(file_idx) {
            ui.label(t!("laps.overlay_none"));
            return;
        }
        let Some(log) = self.laps_of(file_idx).cloned() else {
            return;
        };
        let file = &self.files[file_idx];
        let names: Vec<String> = file.log.channels.iter().map(|c| c.name()).collect();
        // Log channels only: the overlay does not read computed channels
        let list = self.channel_list(file_idx, false);
        let channel = self.laps.overlay.channel.unwrap_or(0);
        let unit = file
            .log
            .channels
            .get(channel)
            .map(|c| c.unit().to_string())
            .unwrap_or_default();
        let lap_text = |n: usize| {
            let time = log.table.lap(n).map(|l| l.time_s).unwrap_or(f64::NAN);
            format!(
                "{} · {}",
                t!("laps.lap_n", n = n),
                crate::laps::fmt_mmssms(time)
            )
        };

        // Picks
        let mut picked = (None, None, None);
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("laps.overlay_channel"));
            if let Some(Some(i)) = list.pick(
                ui,
                |p| p.width(220.0),
                ("lap_overlay_channel", file_idx),
                Some(channel),
            ) {
                picked.0 = Some(i);
            }
            ui.separator();
            for (k, label, current) in [
                (0, t!("laps.overlay_lap"), self.laps.overlay.lap),
                (1, t!("laps.overlay_against"), self.laps.overlay.against),
            ] {
                ui.label(label);
                egui::ComboBox::from_id_salt(("lap_overlay_lap", k, file_idx))
                    .selected_text(current.map(lap_text).unwrap_or_default())
                    .show_ui(ui, |ui| {
                        for lap in log.table.full_laps() {
                            if ui
                                .selectable_label(current == Some(lap.number), lap_text(lap.number))
                                .clicked()
                            {
                                if k == 0 {
                                    picked.1 = Some(lap.number);
                                } else {
                                    picked.2 = Some(lap.number);
                                }
                            }
                        }
                    });
            }
        });
        let ov = &mut self.laps.overlay;
        ov.channel = picked.0.or(ov.channel);
        ov.lap = picked.1.or(ov.lap);
        ov.against = picked.2.or(ov.against);
        let (lap_n, against_n) = (ov.lap.unwrap_or(0), ov.against.unwrap_or(0));

        let Some(traces) = self.overlay_traces(file_idx) else {
            ui.label(t!("laps.overlay_none"));
            return;
        };
        let (a, b) = (&traces.0, &traces.1);
        let prefs = &self.unit_preferences;
        let shown_unit = prefs.convert_value(0.0, &unit).1.to_string();
        let convert = |v: f64| prefs.convert_value(v, &unit).0;
        let (a_val, b_val) = (points(a, false, convert), points(b, false, convert));
        let a_delta = points(a, true, |v| v);

        let t = self.tokens;
        let cvd_like = self.color_blind_mode || self.high_contrast;
        let (color_a, _) = theme::series(&t, 0, cvd_like);
        let (color_b, _) = theme::series(&t, 1, cvd_like);
        let grid = self.show_grid;
        let height = ((ui.available_height() - 60.0) * 0.62).max(140.0);
        // Salted by the log, so one log's zoom never carries to another
        let load_id = self.files[file_idx].load_id;
        let link = egui::Id::unique(("lap_overlay_distance", load_id));
        let mut hover: Option<f64> = None;
        let mut clicked: Option<f64> = None;

        let value_title = if shown_unit.is_empty() {
            names.get(channel).cloned().unwrap_or_default()
        } else {
            format!(
                "{} ({shown_unit})",
                names.get(channel).cloned().unwrap_or_default()
            )
        };
        let plot = |id: &str, h: f32| {
            Plot::new((id.to_string(), load_id))
                .height(h)
                .link_axis(link, [true, false])
                .link_cursor(link, [true, false])
                .show_grid([grid, grid])
                .y_axis_min_width(60.0)
                .show_x(false)
                .show_y(false)
                .allow_scroll([true, false])
                .allow_drag([true, false])
                .allow_zoom([true, false])
        };

        ui.label(egui::RichText::new(&value_title).small().color(t.ink_muted));
        let shown = super::chart::with_plot_bg(ui, t.plot_bg, |ui| {
            plot("lap_overlay_value", height).show(ui, |p| {
                for (pts, color, style, n) in [
                    (
                        &b_val,
                        color_b,
                        LineStyle::Dashed { length: 6.0 },
                        against_n,
                    ),
                    (&a_val, color_a, LineStyle::Solid, lap_n),
                ] {
                    for run in super::plot_style::finite_runs(pts) {
                        p.line(
                            Line::new(t!("laps.lap_n", n = n), PlotPoints::from(run.to_vec()))
                                .color(color)
                                .style(style)
                                .width(1.8),
                        );
                    }
                }
                // egui_plot gives the pointer anywhere on screen: only a hovered plot reads it
                p.response()
                    .hovered()
                    .then(|| p.pointer_coordinate().map(|c| c.x))
                    .flatten()
            })
        });
        hover = shown.inner.or(hover);
        if shown.response.clicked() {
            clicked = shown.inner;
        }

        ui.label(
            egui::RichText::new(t!("laps.overlay_delta", a = lap_n, b = against_n))
                .small()
                .color(t.ink_muted),
        );
        let shown = super::chart::with_plot_bg(ui, t.plot_bg, |ui| {
            plot("lap_overlay_delta", (height * 0.55).max(90.0)).show(ui, |p| {
                p.hline(
                    egui_plot::HLine::new("", 0.0)
                        .color(t.ink_subtle)
                        .width(1.0),
                );
                for run in super::plot_style::finite_runs(&a_delta) {
                    p.line(
                        Line::new("Δ", PlotPoints::from(run.to_vec()))
                            .color(color_a)
                            .width(1.8),
                    );
                }
                // egui_plot gives the pointer anywhere on screen: only a hovered plot reads it
                p.response()
                    .hovered()
                    .then(|| p.pointer_coordinate().map(|c| c.x))
                    .flatten()
            })
        });
        hover = shown.inner.or(hover);
        if shown.response.clicked() {
            clicked = shown.inner;
        }

        // Readout at the pointer
        ui.horizontal_wrapped(|ui| {
            let Some(d) = hover else {
                ui.label(egui::RichText::new(t!("laps.overlay_hint")).weak().small());
                return;
            };
            let fmt = |v: Option<f64>| v.map_or("–".to_string(), |v| format!("{v:.2}"));
            ui.monospace(format!("{d:.0} m"));
            ui.separator();
            ui.colored_label(
                color_a,
                format!(
                    "{}  {}",
                    t!("laps.lap_n", n = lap_n),
                    fmt(nearest(&a_val, d))
                ),
            );
            ui.colored_label(
                color_b,
                format!(
                    "{}  {}",
                    t!("laps.lap_n", n = against_n),
                    fmt(nearest(&b_val, d))
                ),
            );
            if let Some(delta) = nearest(&a_delta, d) {
                ui.separator();
                ui.monospace(format!("Δ {delta:+.2} s"));
            }
        });

        if let Some(d) = clicked
            && let Some(record) = a.record_at(d)
            && let Some(tab_idx) = self.active_tab
            && self.tabs[tab_idx].file_index == file_idx
        {
            let time = self.files[file_idx].log.get_times_as_f64()[record];
            self.is_playing = false;
            self.tabs[tab_idx].cursor_record = Some(record);
            self.tabs[tab_idx].cursor_time = Some(time);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overlay_traces_two_laps_and_keeps_them_until_a_pick_changes() {
        let mut app = crate::ui::laps::tests::app_with_circuit(3, Some(2));
        app.ensure_laps(0);
        app.set_lap_gate(
            0,
            Some(crate::lap_timing::tests::start_gate(
                &crate::lap_timing::Frame::new(39.538, -122.331),
            )),
        );
        assert!(app.settle_overlay_picks(0));
        let ov = &app.laps.overlay;
        assert_eq!(ov.lap, Some(3), "the last lap");
        assert_ne!(ov.against, Some(2), "the best lap, not the slow one");
        app.laps.overlay.lap = Some(2);
        let first = app.overlay_traces(0).unwrap();
        // Lap 2 is 0.5 s slower: its delta ends there
        let end = first.0.delta.iter().rev().find(|d| d.is_finite()).unwrap();
        assert!((end - 0.5).abs() < 0.05, "{end}");
        assert!(Arc::ptr_eq(&first, &app.overlay_traces(0).unwrap()));
        app.laps.overlay.lap = Some(3);
        assert!(!Arc::ptr_eq(&first, &app.overlay_traces(0).unwrap()));
    }

    /// H8: with no pick, a lap is never compared with itself while the log has another.
    #[test]
    fn the_default_compares_two_different_laps() {
        for slow in [None, Some(1), Some(2), Some(3)] {
            let mut app = crate::ui::laps::tests::app_with_circuit(3, slow);
            app.ensure_laps(0);
            app.set_lap_gate(
                0,
                Some(crate::lap_timing::tests::start_gate(
                    &crate::lap_timing::Frame::new(39.538, -122.331),
                )),
            );
            assert!(app.settle_overlay_picks(0));
            let ov = &app.laps.overlay;
            assert_ne!(ov.lap, ov.against, "slow lap {slow:?}");
            // The comparison is never the slow lap when a faster one is there
            if let Some(slow) = slow
                && ov.lap != Some(slow as usize)
            {
                assert_ne!(ov.against, Some(slow as usize), "slow lap {slow:?}");
            }
        }
    }

    #[test]
    fn speed_is_picked_by_name() {
        let names: Vec<String> = ["RPM", "GPS Speed", "Vehicle Speed"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(default_channel(&names), 2);
        assert_eq!(default_channel(&["RPM".to_string()]), 0);
    }

    #[test]
    fn nearest_skips_gaps_and_far_points() {
        let pts = [[0.0, 1.0], [10.0, f64::NAN], [20.0, 3.0]];
        assert_eq!(nearest(&pts, 11.0), Some(3.0));
        assert_eq!(nearest(&pts, 100.0), None);
    }
}

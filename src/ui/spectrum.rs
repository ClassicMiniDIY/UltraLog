//! Frequency window (roadmap item 13): the amplitude spectrum of one selected channel over the
//! selected range. Design: `docs/plans/2026-12-16-frequency-view.md` (F1-F8).

use eframe::egui;
use egui_plot::{Line, Plot, PlotPoints, Points, Text, VLine};
use rust_i18n::t;

use crate::analysis::spectrum::{self, Refusal, Spectrum};
use crate::app::UltraLogApp;
use crate::ui::components;

/// Most points drawn for one spectrum.
const DRAWN_POINTS: usize = 2000;

/// What the spectrum was made from; a change of any part makes it again.
#[derive(Clone, Debug, PartialEq)]
struct SpectrumKey {
    load_id: u64,
    file: usize,
    channel: usize,
    /// The range in the file's own time (the log's offset is in it), as bits
    range: (u64, u64),
    unit: String,
}

/// A made spectrum with what the window shows beside it.
#[derive(Debug)]
struct Made {
    result: Result<Spectrum, Refusal>,
    points: Vec<[f64; 2]>,
    /// The log's offset, to show refusal times in tab time
    offset: f64,
    /// The unit converts by more than a scale, so the spectrum is in the log's unit
    own_unit: bool,
}

/// The frequency window's state (one window, for the active tab).
#[derive(Debug, Default)]
pub struct SpectrumState {
    pub open: bool,
    /// (file, channel) picked in the window
    pick: Option<(usize, usize)>,
    cache: Option<(SpectrumKey, Made)>,
}

impl SpectrumState {
    /// Drop the made spectrum. Called wherever `downsample_cache` is cleared: the key holds
    /// channel and file indices, which shift.
    pub fn clear(&mut self) {
        self.cache = None;
        // The pick is indices too: after a shift it would name another channel
        self.pick = None;
    }
}

impl UltraLogApp {
    /// Open the Frequency window on a channel (MCP `show_spectrum`). The channel must be
    /// selected in the active tab and a range set, as the window lists only those.
    pub(crate) fn open_spectrum(&mut self, file: usize, channel: usize) {
        self.spectrum.pick = Some((file, channel));
        self.spectrum.open = true;
    }

    pub(crate) fn render_spectrum_window(&mut self, ctx: &egui::Context) {
        if !self.spectrum.open {
            return;
        }
        let mut open = true;
        let response = components::window(t!("spectrum.title"))
            .id(egui::Id::unique("ultralog_spectrum"))
            .open(&mut open)
            .default_width(620.0)
            .default_height(420.0)
            .resizable(true)
            .show(ctx, |ui| self.spectrum_body(ui));
        components::finish_window(ctx, response.as_ref().map(|r| &r.response), &mut open);
        self.spectrum.open = open;
    }

    fn spectrum_body(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        let hint = |ui: &mut egui::Ui, text: String| {
            ui.label(egui::RichText::new(text).color(t.ink_subtle));
        };
        let Some(tab_idx) = self.active_tab else {
            return hint(ui, t!("spectrum.select_range").to_string());
        };
        let Some(range) = self.stats_range() else {
            return hint(ui, t!("spectrum.select_range").to_string());
        };

        // Channels that are one value per record of their file
        let choices: Vec<((usize, usize), String)> = self
            .get_selected_channels()
            .to_vec()
            .iter()
            .filter(|c| {
                self.files.get(c.file_index).is_some_and(|f| {
                    self.get_channel_data_ref(c.file_index, c.channel_index)
                        .len()
                        == f.log.get_times_as_f64().len()
                })
            })
            .map(|c| {
                let mut name = self.export_channel_name(c.file_index, c.channel_index);
                if let Some(tag) = self.log_tag(c) {
                    name = format!("{tag} · {name}");
                }
                ((c.file_index, c.channel_index), name)
            })
            .collect();
        if choices.is_empty() {
            return hint(ui, t!("spectrum.no_channels").to_string());
        }
        let pick = match self.spectrum.pick {
            Some(p) if choices.iter().any(|c| c.0 == p) => p,
            _ => choices[0].0,
        };
        let name_of = |p: (usize, usize)| {
            choices
                .iter()
                .find(|c| c.0 == p)
                .map(|c| c.1.clone())
                .unwrap_or_default()
        };
        let mut new_pick = pick;
        ui.horizontal(|ui| {
            ui.label(t!("spectrum.channel"));
            let options: Vec<components::ChannelOption> = choices
                .iter()
                .map(|(_, name)| components::ChannelOption::new(name.clone()))
                .collect();
            let current = choices.iter().position(|c| c.0 == pick);
            if let Some(components::Picked::Channel(i)) =
                components::ChannelPicker::new("spectrum_channel", &options, current)
                    .width(280.0)
                    .show(ui)
            {
                new_pick = choices[i].0;
            }
            ui.label(
                egui::RichText::new(format!(
                    "{} – {}",
                    Self::format_time(range.0),
                    Self::format_time(range.1)
                ))
                .monospace()
                .color(t.ink_muted),
            );
        });
        self.spectrum.pick = Some(new_pick);
        let (file, channel) = new_pick;

        self.make_spectrum(tab_idx, file, channel, range);
        let Some((key, made)) = &self.spectrum.cache else {
            return;
        };
        let unit = key.unit.clone();
        let spec = match &made.result {
            Ok(s) => s,
            Err(r) => {
                let text = refusal_text(
                    r,
                    |time| Self::format_time(time + made.offset),
                    &rust_i18n::locale(),
                );
                ui.add_space(8.0);
                components::notice(ui, components::Status::Info, &text, "");
                return;
            }
        };

        // What the spectrum can and cannot say
        let small = |ui: &mut egui::Ui, text: String| {
            ui.label(egui::RichText::new(text).small().color(t.ink_muted));
        };
        small(
            ui,
            t!(
                "spectrum.info",
                points = spec.points,
                rate = fmt_hz(1.0 / spec.dt),
                res = fmt_hz(spec.resolution)
            )
            .to_string(),
        );
        if let Some(hz) = spec.held_above {
            small(
                ui,
                t!(
                    "spectrum.held",
                    secs = format!("{:.3}", 0.5 / hz),
                    hz = fmt_hz(hz)
                )
                .to_string(),
            );
        }
        small(
            ui,
            t!("spectrum.alias", hz = fmt_hz(spec.nyquist())).to_string(),
        );
        if made.own_unit {
            small(ui, t!("spectrum.own_unit", unit = &unit).to_string());
        }

        // The spectrum: real band in the channel's colour, the held band greyed
        let color = self
            .get_selected_channels()
            .iter()
            .find(|c| c.file_index == file && c.channel_index == channel)
            .cloned()
            .map(|c| self.channel_style(&c).0)
            .unwrap_or(t.ink);
        let cut = spec.held_above.unwrap_or(f64::INFINITY);
        let (real, held): (Vec<[f64; 2]>, Vec<[f64; 2]>) = {
            let split = made.points.partition_point(|p| p[0] <= cut);
            let real = made.points[..split].to_vec();
            // The held band starts at the last real point, so the line has no hole
            let start = split.saturating_sub(1);
            (real, made.points[start..].to_vec())
        };
        let peaks = spec.peaks.clone();
        let amp_title = if unit.is_empty() {
            t!("spectrum.amplitude").to_string()
        } else {
            format!("{} ({unit})", t!("spectrum.amplitude"))
        };
        let grid = self.show_grid;
        let height = (ui.available_height() - 40.0).max(160.0);
        let shown = super::chart::with_plot_bg(ui, t.plot_bg, |ui| {
            Plot::new("spectrum_plot")
                .height(height)
                .show_grid([grid, grid])
                .x_axis_label(t!("spectrum.hertz"))
                .y_axis_label(amp_title)
                .include_y(0.0)
                .include_x(0.0)
                .show_x(false)
                .show_y(false)
                .allow_scroll([true, false])
                .allow_drag([true, false])
                .allow_zoom([true, false])
                .show(ui, |p| {
                    p.line(
                        Line::new("", PlotPoints::from(real))
                            .color(color)
                            .width(1.6),
                    );
                    if cut.is_finite() && held.len() > 1 {
                        p.line(
                            Line::new("", PlotPoints::from(held))
                                .color(t.ink_subtle)
                                .width(1.2),
                        );
                        p.vline(VLine::new("", cut).color(t.ink_subtle).width(1.0));
                    }
                    for peak in &peaks {
                        p.points(
                            Points::new("", vec![[peak.freq, peak.amp]])
                                .color(color)
                                .radius(3.5),
                        );
                        p.text(
                            Text::new(
                                "",
                                egui_plot::PlotPoint::new(peak.freq, peak.amp),
                                egui::RichText::new(format!(
                                    "  {} Hz · {} s",
                                    fmt_hz(peak.freq),
                                    fmt_secs(1.0 / peak.freq)
                                ))
                                .monospace()
                                .color(t.ink),
                            )
                            .anchor(egui::Align2::LEFT_BOTTOM),
                        );
                    }
                    p.response()
                        .hovered()
                        .then(|| p.pointer_coordinate().map(|c| c.x))
                        .flatten()
                })
        });

        let mut copied: Option<String> = None;
        ui.horizontal(|ui| {
            match shown.inner.filter(|f| *f >= 0.0) {
                Some(f) => {
                    let amp = spec
                        .amp_at(f)
                        .map_or("–".to_string(), |a| format!("{a:.4}"));
                    ui.monospace(format!(
                        "{} Hz · {} s · {amp} {unit}",
                        fmt_hz(f),
                        fmt_secs(1.0 / f)
                    ));
                }
                None => {
                    ui.label(
                        egui::RichText::new(t!("spectrum.hover"))
                            .small()
                            .color(t.ink_subtle),
                    );
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if components::button_sm(ui, components::Kind::Ghost, None, t!("spectrum.copy"))
                    .clicked()
                {
                    let header = crate::csv_export::sanitize_header(&format!(
                        "{} ({unit})",
                        name_of(new_pick)
                    ))
                    .replace(['\t', '\n', '\r'], " ");
                    let mut out = format!("Hz\t{header}\n");
                    for p in spec.bins() {
                        out.push_str(&format!("{}\t{}\n", p[0], p[1]));
                    }
                    copied = Some(out);
                }
            });
        });
        if let Some(text) = copied {
            self.copy_text_noting(text, &t!("spectrum.copied"));
        }
    }

    /// Make the spectrum of `channel` of `file` over `range` (tab time) unless it is cached.
    fn make_spectrum(&mut self, tab_idx: usize, file: usize, channel: usize, range: (f64, f64)) {
        let Some(loaded) = self.files.get(file) else {
            return;
        };
        let offset = self.tabs[tab_idx].time_offset(file);
        let (t0, t1) = (range.0 - offset, range.1 - offset);
        let source_unit = self
            .get_selected_channels()
            .iter()
            .find(|c| c.file_index == file && c.channel_index == channel)
            .map(|c| c.channel.unit().to_string())
            .unwrap_or_default();
        let (unit, own_unit) = self.spectrum_unit(file, channel, t0, t1, &source_unit, true);
        let key = SpectrumKey {
            load_id: loaded.load_id,
            file,
            channel,
            range: (t0.to_bits(), t1.to_bits()),
            unit: unit.clone(),
        };
        if self.spectrum.cache.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let result = self.spectrum_for(file, channel, t0, t1, &source_unit, !own_unit);
        let points = result
            .as_ref()
            .map(|s| s.display_points(DRAWN_POINTS))
            .unwrap_or_default();
        self.spectrum.cache = Some((
            key,
            Made {
                result,
                points,
                offset,
                own_unit,
            },
        ));
    }
}

impl UltraLogApp {
    /// The unit a spectrum of `channel` over `t0..=t1` (file time) is in, and whether it keeps
    /// the log's unit: with `display` off, or when the display unit is not affine near the
    /// range's level (a reciprocal one such as L/100km to mpg, F7).
    pub(crate) fn spectrum_unit(
        &self,
        file: usize,
        channel: usize,
        t0: f64,
        t1: f64,
        source_unit: &str,
        display: bool,
    ) -> (String, bool) {
        if !display {
            return (source_unit.to_string(), true);
        }
        let times = self.files[file].log.get_times_as_f64();
        let data = self.get_channel_data_ref(file, channel);
        let lo = times.partition_point(|&x| x < t0);
        let hi = times.partition_point(|&x| x <= t1).min(data.len());
        let near = data[lo.min(hi)..hi]
            .iter()
            .copied()
            .find(|v| v.is_finite())
            .unwrap_or(0.0);
        let units = &self.unit_preferences;
        if spectrum::is_affine(|v| units.convert_value(v, source_unit).0, near) {
            (units.convert_value(0.0, source_unit).1.to_string(), false)
        } else {
            (source_unit.to_string(), true)
        }
    }

    /// The spectrum of `channel` of `file` over `t0..=t1` in the file's own time, converted to
    /// the display unit when `convert` is set (P6, R11). A channel that is not one value per
    /// record is refused, never paired with the wrong times.
    pub(crate) fn spectrum_for(
        &self,
        file: usize,
        channel: usize,
        t0: f64,
        t1: f64,
        source_unit: &str,
        convert: bool,
    ) -> Result<Spectrum, Refusal> {
        let loaded = self.files.get(file).ok_or(Refusal::NoData)?;
        let times = loaded.log.get_times_as_f64();
        let data = self.get_channel_data_ref(file, channel);
        if data.len() != times.len() {
            return Err(Refusal::NoData);
        }
        let lo = times.partition_point(|&x| x < t0);
        let hi = times.partition_point(|&x| x <= t1);
        let log_channel = (channel < loaded.log.channels.len()).then_some(channel);
        spectrum::check_range(
            times,
            &loaded.log.columns.recordings(),
            loaded.log.columns.filled(),
            log_channel,
            lo..hi,
        )?;
        let units = &self.unit_preferences;
        spectrum::spectrum(&times[lo..hi], &data[lo..hi], |v| {
            if convert {
                units.convert_value(v, source_unit).0
            } else {
                v
            }
        })
    }
}

/// Why no spectrum is drawn, in `locale`. `at` writes a file time.
pub(crate) fn refusal_text(r: &Refusal, at: impl Fn(f64) -> String, locale: &str) -> String {
    match r {
        Refusal::NoData => t!("spectrum.refuse_no_data", locale = locale),
        Refusal::TooFew(n) => t!(
            "spectrum.refuse_too_few",
            locale = locale,
            n = n,
            min = spectrum::MIN_POINTS
        ),
        Refusal::TooMany(n) => t!(
            "spectrum.refuse_too_many",
            locale = locale,
            n = n,
            max = spectrum::MAX_POINTS
        ),
        Refusal::Join(time) => t!("spectrum.refuse_join", locale = locale, t = at(*time)),
        Refusal::Gap(time) => t!("spectrum.refuse_gap", locale = locale, t = at(*time)),
        Refusal::Filled(time) => t!("spectrum.refuse_filled", locale = locale, t = at(*time)),
        Refusal::Constant => t!("spectrum.refuse_constant", locale = locale),
    }
    .to_string()
}

/// Hertz with three significant digits.
fn fmt_hz(hz: f64) -> String {
    if hz >= 100.0 {
        format!("{hz:.0}")
    } else if hz >= 10.0 {
        format!("{hz:.1}")
    } else {
        format!("{hz:.2}")
    }
}

/// Seconds with three significant digits.
fn fmt_secs(s: f64) -> String {
    if !s.is_finite() {
        "–".to_string()
    } else if s >= 10.0 {
        format!("{s:.1}")
    } else if s >= 1.0 {
        format!("{s:.2}")
    } else {
        format!("{s:.3}")
    }
}

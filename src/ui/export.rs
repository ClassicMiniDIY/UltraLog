//! Export: build an ExportSheet (`ui/export_sheet`) from the active tool's state and write it
//! as PNG or PDF, or copy the chart or table as an image for pasting. The Log Viewer can also
//! write its selected channels' data as CSV (`write_channels_csv`, `crate::csv_export`).
//!
//! Every tool exports through [`UltraLogApp::export_sheet`], so the chart, scatter plots,
//! histogram and tuning tables share one layout, the export themes and one file path.

use std::path::Path;

use rust_i18n::t;

use crate::analysis::tables::binning::finite_bounds;
use crate::analytics;
use crate::app::UltraLogApp;
use crate::csv_export::{CellFn, CsvColumn, CsvRange, channel_header, rows_in_range, write_csv};
use crate::normalize::normalize_channel_name_with_custom;
use crate::same_scale::{self, Member, Scale};
use crate::state::{
    ActiveTool, HistogramMode, ScatterPlotConfig, ScatterZ, SelectedChannel, record_at,
};
use crate::ui::export_sheet::{
    self, Body, ChartModel, ExportFormat, GridModel, MarkerModel, SeriesModel, Sheet,
};
use crate::ui::heatmap::MapKind;
use crate::ui::scatter_plot::z_scale;
use crate::ui::theme::ExportTheme;

/// Points per series on an exported chart (LTTB keeps peaks and dropouts).
const CHART_POINTS: usize = 1500;
/// Bins per axis on an exported scatter density map.
const SCATTER_BINS: usize = 96;

pub(crate) type ExportResult<T> = Result<T, Box<dyn std::error::Error>>;

/// Why the active tool has nothing to export now. One rule for the File menu, the Analyze
/// panel and Cmd+E ([`UltraLogApp::export_availability`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExportBlock {
    /// No log is open in the active tab.
    NoFile,
    /// Log Viewer without a selected channel.
    NoChannels,
    /// Histogram or Scatter Plot without an X and a Y channel.
    NoAxes,
    /// A table tool before its first run.
    NoTable,
    /// Pulls with no pull ticked.
    NoPull,
    /// Health has no sheet: its report is copied as text from the tool.
    HealthIsText,
}

impl ExportBlock {
    /// The reason as the user reads it (tooltip, help line, toast).
    pub(crate) fn text(self) -> String {
        match self {
            Self::NoFile => t!("export.block_no_file"),
            Self::NoChannels => t!("export.block_no_channels"),
            Self::NoAxes => t!("export.block_no_axes"),
            Self::NoTable => t!("export.block_no_table"),
            Self::NoPull => t!("export.block_no_pull"),
            Self::HealthIsText => t!("export.block_health"),
        }
        .to_string()
    }
}

/// What the CSV export writes: log A's times, the rows in range, and one column per channel.
struct CsvPlan<'a> {
    times: &'a [f64],
    rows: std::ops::Range<usize>,
    columns: Vec<CsvColumn<'a>>,
    /// Selected channels left out (unevaluated or misaligned).
    skipped: usize,
}

/// Write `sheet` to `path` in `format`.
pub fn write_sheet(
    sheet: &Sheet,
    format: ExportFormat,
    theme: ExportTheme,
    path: &Path,
) -> ExportResult<()> {
    match format {
        ExportFormat::Png => export_sheet::render_png(sheet, theme).save(path)?,
        ExportFormat::Pdf => std::fs::write(path, export_sheet::render_pdf(sheet, theme))?,
    }
    Ok(())
}

/// Decimals that keep about three significant digits across `range`.
fn decimals_for(range: f64) -> usize {
    if range >= 100.0 {
        0
    } else if range >= 10.0 {
        1
    } else {
        2
    }
}

/// `count + 1` evenly spaced axis labels from `min` to `min + range`.
pub(crate) fn even_ticks(min: f64, range: f64, count: usize) -> Vec<(f32, String)> {
    let d = decimals_for(range);
    (0..=count)
        .map(|i| {
            let k = i as f64 / count as f64;
            (k as f32, format!("{:.d$}", min + k * range))
        })
        .collect()
}

/// `n` with thin-space thousands separators (`223 559`).
pub(crate) fn group_thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{2009}');
        }
        out.push(ch);
    }
    out
}

/// `points` (sorted by time) cut to `t0..=t1`: an edge point outside the range is moved to
/// the boundary along its segment, so the edge segment keeps its true slope.
fn clip_to_range(points: &[[f64; 2]], t0: f64, t1: f64) -> Vec<[f64; 2]> {
    let lerp = |a: [f64; 2], b: [f64; 2], t: f64| {
        let k = if b[0] > a[0] {
            (t - a[0]) / (b[0] - a[0])
        } else {
            0.0
        };
        [t, a[1] + (b[1] - a[1]) * k]
    };
    let mut out = Vec::with_capacity(points.len());
    for (i, &p) in points.iter().enumerate() {
        if (t0..=t1).contains(&p[0]) {
            if p[0] > t0
                && out.is_empty()
                && let Some(&prev) = i.checked_sub(1).and_then(|j| points.get(j))
            {
                out.push(lerp(prev, p, t0));
            }
            out.push(p);
        } else if p[0] > t1 {
            if let Some(&prev) = i.checked_sub(1).and_then(|j| points.get(j))
                && prev[0] <= t1
                && prev[0] >= t0
            {
                out.push(lerp(prev, p, t1));
            }
            break;
        }
    }
    out
}

fn nonzero(range: f64) -> f64 {
    if range.abs() < f64::EPSILON {
        1.0
    } else {
        range
    }
}

impl UltraLogApp {
    /// The display name of a channel (normalized when field normalization is on).
    pub(crate) fn export_channel_name(&self, file_idx: usize, channel_idx: usize) -> String {
        let name = self.get_channel_name(file_idx, channel_idx);
        if self.field_normalization {
            normalize_channel_name_with_custom(&name, Some(&self.custom_normalizations))
        } else {
            name
        }
    }

    fn active_file_index(&self) -> Option<usize> {
        self.active_tab
            .and_then(|i| self.tabs.get(i))
            .map(|tab| tab.file_index)
            .filter(|&i| i < self.files.len())
    }

    /// The file-name stem and analytics id for the active tool's export.
    fn export_slug(&self) -> String {
        match self.active_tool {
            ActiveTool::LogViewer => "chart".into(),
            ActiveTool::ScatterPlot => "scatter_plot".into(),
            ActiveTool::Histogram => "histogram".into(),
            ActiveTool::Pulls => "pulls".into(),
            _ => self
                .active_tool
                .generator_kind()
                .map_or("table".into(), |k| k.id().to_string()),
        }
    }

    /// Whether the active tool can export now, and why not. The File menu, the Analyze panel
    /// and Cmd+E all ask this, so none of them opens a dialog that can only fail.
    pub(crate) fn export_availability(&self) -> Result<(), ExportBlock> {
        let tool = self.active_tool;
        // Tables and pulls are built from several logs and outlive the tab they came from
        if let Some(kind) = tool.generator_kind() {
            return match self.table_generator.table(kind) {
                Some(_) => Ok(()),
                None => Err(ExportBlock::NoTable),
            };
        }
        if tool == ActiveTool::Pulls {
            return if self.has_pulls_chart() {
                Ok(())
            } else {
                Err(ExportBlock::NoPull)
            };
        }
        if tool == ActiveTool::Health {
            return Err(ExportBlock::HealthIsText);
        }
        let tab = self
            .active_tab
            .and_then(|i| self.tabs.get(i))
            .filter(|tab| tab.file_index < self.files.len())
            .ok_or(ExportBlock::NoFile)?;
        let ready = match tool {
            ActiveTool::LogViewer => {
                if tab.selected_channels.is_empty() {
                    return Err(ExportBlock::NoChannels);
                }
                true
            }
            ActiveTool::Histogram => {
                let config = &tab.histogram_state.config;
                config.x_channel.is_some() && config.y_channel.is_some()
            }
            ActiveTool::ScatterPlot => {
                let state = &tab.scatter_plot_state;
                [&state.left, &state.right]
                    .into_iter()
                    .any(|c| c.x_channel.is_some() && c.y_channel.is_some())
            }
            _ => true,
        };
        if ready {
            Ok(())
        } else {
            Err(ExportBlock::NoAxes)
        }
    }

    /// Open the ExportDialog when the active tool can export; else say why. Returns whether
    /// it opened.
    pub(crate) fn request_export(&mut self) -> bool {
        match self.export_availability() {
            Ok(()) => {
                self.show_export_dialog = true;
                true
            }
            Err(block) => {
                self.show_toast_warning(&block.text());
                false
            }
        }
    }

    /// Build the ExportSheet for the active tool.
    pub fn export_sheet(&self) -> ExportResult<Sheet> {
        match self.active_tool {
            ActiveTool::LogViewer => self.chart_sheet(),
            ActiveTool::ScatterPlot => self.scatter_sheet(),
            ActiveTool::Histogram => self.histogram_sheet(),
            ActiveTool::Pulls => self.pulls_sheet(),
            _ => {
                let kind = self
                    .active_tool
                    .generator_kind()
                    .ok_or_else(|| t!("export.err.nothing").to_string())?;
                let acc = self
                    .table_generator
                    .table(kind)
                    .ok_or_else(|| t!("table_gen.no_events").to_string())?;
                crate::ui::table_export::table_sheet(
                    acc,
                    self.table_generator.measure_index(kind),
                    &self.table_generator.export,
                    self.active_tool.name(),
                )
            }
        }
    }

    /// Export the active tool to a file the user picks.
    pub fn export_to_file(&mut self, format: ExportFormat, theme: ExportTheme) {
        let sheet = match self.export_sheet() {
            Ok(sheet) => sheet,
            Err(e) => {
                self.show_toast_error(&t!("toast.export_failed", error = e.to_string()));
                return;
            }
        };
        let slug = self.export_slug();
        let ext = format.extension();
        let filter = match format {
            ExportFormat::Pdf => t!("export.filter_pdf"),
            ExportFormat::Png => t!("export.filter_png"),
        };
        let success = match (self.active_tool, format) {
            (ActiveTool::LogViewer | ActiveTool::Pulls, ExportFormat::Pdf) => {
                t!("toast.export_pdf_success")
            }
            (ActiveTool::LogViewer | ActiveTool::Pulls, ExportFormat::Png) => {
                t!("toast.export_png_success")
            }
            (ActiveTool::ScatterPlot, ExportFormat::Pdf) => t!("toast.scatter_exported_pdf"),
            (ActiveTool::ScatterPlot, ExportFormat::Png) => t!("toast.scatter_exported_png"),
            (ActiveTool::Histogram, ExportFormat::Pdf) => t!("toast.histogram_exported_pdf"),
            (ActiveTool::Histogram, ExportFormat::Png) => t!("toast.histogram_exported_png"),
            (_, ExportFormat::Pdf) => t!("toast.table_exported_pdf"),
            (_, ExportFormat::Png) => t!("toast.table_exported_png"),
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(filter, &[ext])
            .set_file_name(format!("ultralog_{slug}.{ext}"))
            .save_file()
        else {
            return;
        };
        match write_sheet(&sheet, format, theme, &path) {
            Ok(()) => {
                // The chart keeps its pre-3.0 event names ("png" / "pdf").
                let event = if slug == "chart" {
                    ext.to_string()
                } else {
                    format!("{slug}_{ext}")
                };
                analytics::track_export(&event);
                self.show_toast_success(&success);
            }
            Err(e) => self.show_toast_error(&t!("toast.export_failed", error = e.to_string())),
        }
    }

    /// Copy the chart or table alone (no header or footer) as an image for pasting.
    pub fn copy_export_image(&mut self, theme: ExportTheme) {
        let result = self.export_sheet().and_then(|sheet| {
            let img = export_sheet::render_png_body(&sheet, theme);
            let data = arboard::ImageData {
                width: img.width() as usize,
                height: img.height() as usize,
                bytes: std::borrow::Cow::Owned(img.into_raw()),
            };
            arboard::Clipboard::new()?.set_image(data)?;
            Ok(())
        });
        match result {
            Ok(()) => {
                analytics::track_export(&format!("{}_clipboard", self.export_slug()));
                self.show_toast_success(&t!("toast.export_copied"));
            }
            Err(e) => self.show_toast_error(&t!("toast.export_failed", error = e.to_string())),
        }
    }

    /// The chart's visible time range on the tab axis: `Tab::x_bounds` (until 4.2.0 plot 0's
    /// bounds, kept for the app, which were stale after plot 0 was deleted or the tab changed) cut to
    /// the tab range (log A joined with the shifted log B), or the whole tab range before the
    /// chart has drawn. The PDF/PNG chart and the CSV "Visible range" both use it.
    fn chart_visible_range(&self) -> ExportResult<(f64, f64)> {
        let (full0, full1) = self
            .get_time_range()
            .ok_or_else(|| t!("export.err.no_time_range").to_string())?;
        Ok(self
            .active_tab
            .and_then(|i| self.tabs[i].x_bounds)
            .map(|(a, b)| (a.max(full0), b.min(full1)))
            .filter(|(a, b)| b > a)
            .unwrap_or((full0, full1)))
    }

    /// Export the Log Viewer's selected channels as CSV to a file the user picks.
    ///
    /// Everything that can fail without touching the disk is checked before the save dialog
    /// opens (as `export_to_file` builds its sheet first). The file is written to a temporary
    /// file beside the target and renamed into place, so a failed write never truncates or
    /// deletes a file the user chose to replace.
    pub fn export_csv(&mut self, range: CsvRange) {
        let checked = self.csv_plan(range).map(|_| ()).map_err(|e| e.to_string());
        if let Err(e) = checked {
            self.show_toast_error(&t!("toast.export_failed", error = e));
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .set_file_name("ultralog_data.csv")
            .save_file()
        else {
            return;
        };
        let name = path
            .file_name()
            .map_or("ultralog_data.csv".into(), |n| n.to_string_lossy());
        let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
        let result = (|| -> ExportResult<usize> {
            let file = std::fs::File::create(&tmp)?;
            let mut out = std::io::BufWriter::with_capacity(1 << 20, file);
            let skipped = self.write_channels_csv(&mut out, range)?;
            let file = out.into_inner().map_err(|e| e.into_error())?;
            file.sync_all()?;
            std::fs::rename(&tmp, &path)?;
            Ok(skipped)
        })();
        match result {
            Ok(skipped) => {
                analytics::track_export(match range {
                    CsvRange::Full => "csv",
                    CsvRange::Visible => "csv_visible",
                });
                if skipped == 0 {
                    self.show_toast_success(&t!("toast.export_csv_success"));
                } else {
                    self.show_toast_warning(&t!(
                        "toast.export_csv_skipped",
                        count = skipped.to_string()
                    ));
                }
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                self.show_toast_error(&t!("toast.export_failed", error = e.to_string()));
            }
        }
    }

    /// The rows and columns of the CSV export, or why there is nothing to write.
    ///
    /// One row per record of log A (the tab's own file) in `range`, with log A's time in the
    /// first column. Headers are the legend names (normalized when field normalization is on,
    /// `A · ` / `B · ` while comparing) with the display unit; values are converted to the
    /// display units. A log-B channel takes B's nearest sample at the row's tab time
    /// (`record_at`, the cursor rule), and is empty outside B's span (rule R4).
    ///
    /// A channel whose data is not one value per record of its own file is skipped and
    /// counted: an unevaluated computed channel (empty), or a ragged log column or
    /// analysis-derived channel, which is misaligned rather than short (the chart refuses to
    /// draw it for the same reason).
    fn csv_plan(&self, range: CsvRange) -> ExportResult<CsvPlan<'_>> {
        let tab = self
            .active_tab
            .and_then(|i| self.tabs.get(i))
            .ok_or_else(|| t!("export.err.no_log").to_string())?;
        let selected = self.get_selected_channels();
        if selected.is_empty() {
            return Err(t!("export.err.no_channels").to_string().into());
        }
        let file_a = self
            .files
            .get(tab.file_index)
            .ok_or_else(|| t!("export.err.invalid_file").to_string())?;
        let times_a = file_a.log.get_times_as_f64();
        let rows = match range {
            CsvRange::Full => 0..times_a.len(),
            CsvRange::Visible => {
                let (t0, t1) = self.chart_visible_range()?;
                rows_in_range(times_a, t0, t1)
            }
        };
        if rows.is_empty() {
            return Err(t!("export.err.empty_range").to_string().into());
        }

        let prefs = &self.unit_preferences;
        let mut columns = Vec::with_capacity(selected.len());
        let mut skipped = 0;
        for sel in selected {
            let Some(file) = self.files.get(sel.file_index) else {
                skipped += 1;
                continue;
            };
            let times = file.log.get_times_as_f64();
            let data = self.get_channel_data_ref(sel.file_index, sel.channel_index);
            if data.is_empty() || data.len() != times.len() {
                skipped += 1;
                continue;
            }
            let source_unit = sel.channel.unit();
            // The display unit depends on the source unit only, not on the value.
            let unit = prefs.convert_value(0.0, source_unit).1;
            let mut name = self.export_channel_name(sel.file_index, sel.channel_index);
            if let Some(tag) = self.log_tag(sel) {
                name = format!("{tag} · {name}");
            }
            let convert = move |v: f64| prefs.convert_value(v, source_unit).0;
            let cell: CellFn = if sel.file_index == tab.file_index {
                Box::new(move |row, _| data.get(row).copied().map(convert))
            } else {
                // Log B: its own time base, shifted onto the tab axis.
                let offset = tab.time_offset(sel.file_index);
                Box::new(move |_, t| {
                    record_at(times, t - offset)
                        .and_then(|j| data.get(j).copied())
                        .map(convert)
                })
            };
            columns.push(CsvColumn {
                header: channel_header(&name, unit),
                cell,
            });
        }
        if columns.is_empty() {
            return Err(t!("export.err.no_channel_data").to_string().into());
        }
        Ok(CsvPlan {
            times: times_a,
            rows,
            columns,
            skipped,
        })
    }

    /// Write the active tab's selected channels (log and computed) as CSV; see `csv_plan`.
    /// Returns how many selected channels were skipped.
    pub fn write_channels_csv<W: std::io::Write>(
        &self,
        out: &mut W,
        range: CsvRange,
    ) -> ExportResult<usize> {
        let plan = self.csv_plan(range)?;
        write_csv(out, plan.times, plan.rows, &plan.columns)?;
        Ok(plan.skipped)
    }

    /// How each selected channel is drawn, as on the screen (S6): normalized to the whole
    /// channel, a compare pair on one range (R1), and with *Same scale* on, one range per
    /// display unit within each plot. The export draws all plots as one chart, so a channel's
    /// plot is looked up for its switch.
    pub(crate) fn export_scales(&self, channels: &[SelectedChannel]) -> Vec<Scale> {
        let tab = self.active_tab.map(|i| &self.tabs[i]);
        let range = |c: &SelectedChannel| {
            let own = finite_bounds(self.get_channel_data_ref(c.file_index, c.channel_index))?;
            let mut range = own;
            for p in tab.into_iter().flat_map(|t| t.group_mates_of(c)) {
                if let Some((lo, hi)) =
                    finite_bounds(self.get_channel_data_ref(p.file_index, p.channel_index))
                {
                    range = (range.0.min(lo), range.1.max(hi));
                }
            }
            Some(range)
        };
        // Groups of channel indices that are one plot, with the plot's switch.
        let groups: Vec<(Vec<usize>, bool)> = match tab {
            Some(t) if t.stacked_mode => {
                let mut groups: Vec<(Vec<usize>, bool)> = t
                    .plot_areas
                    .iter()
                    .map(|p| (p.channel_indices.clone(), p.same_scale))
                    .collect();
                let placed: Vec<usize> = groups.iter().flat_map(|g| g.0.clone()).collect();
                groups.extend(
                    (0..channels.len())
                        .filter(|i| !placed.contains(i))
                        .map(|i| (vec![i], false)),
                );
                groups
            }
            Some(t) => vec![((0..channels.len()).collect(), t.single_same_scale)],
            None => vec![((0..channels.len()).collect(), false)],
        };
        let mut out: Vec<Scale> = vec![Scale::own((0.0, 1.0)); channels.len()];
        for (indices, same) in groups {
            let indices: Vec<usize> = indices
                .into_iter()
                .filter(|&i| i < channels.len())
                .collect();
            let names: Vec<String> = indices
                .iter()
                .map(|&i| channels[i].channel.name())
                .collect();
            let members: Vec<Member> = indices
                .iter()
                .zip(&names)
                .map(|(&i, name)| {
                    let c = &channels[i];
                    Member {
                        name,
                        unit: c.channel.unit(),
                        range: range(c),
                        values: self.get_channel_data_ref(c.file_index, c.channel_index),
                    }
                })
                .collect();
            for (&i, scale) in
                indices
                    .iter()
                    .zip(same_scale::scales(&members, same, &self.unit_preferences))
            {
                out[i] = scale;
            }
        }
        out
    }

    /// The Log Viewer chart over the visible time range.
    fn chart_sheet(&self) -> ExportResult<Sheet> {
        let channels = self.get_selected_channels();
        if channels.is_empty() {
            return Err(t!("export.err.no_channels").to_string().into());
        }
        let tab = self.active_tab.map(|i| &self.tabs[i]);
        let (t0, t1) = self.chart_visible_range()?;
        if t1 <= t0 {
            return Err(t!("export.err.invalid_range").to_string().into());
        }

        let scales = self.export_scales(channels);
        let mut series = Vec::new();
        for (selected, scale) in channels.iter().zip(&scales) {
            let Some(file) = self.files.get(selected.file_index) else {
                continue;
            };
            let times = file.log.get_times_as_f64();
            let data = self.get_channel_data_ref(selected.file_index, selected.channel_index);
            if times.is_empty() || times.len() != data.len() || finite_bounds(data).is_none() {
                continue;
            }
            // Log B is sliced in its own time, then moved onto the tab axis.
            let offset = tab.map_or(0.0, |t| t.time_offset(selected.file_index));
            let (s0, s1) = (t0 - offset, t1 - offset);
            let a = times.partition_point(|&t| t < s0).saturating_sub(1);
            let b = (times.partition_point(|&t| t <= s1) + 1).min(times.len());
            if a >= b {
                continue;
            }
            let raw: Vec<[f64; 2]> =
                crate::app::UltraLogApp::downsample_lttb(&times[a..b], &data[a..b], CHART_POINTS)
                    .into_iter()
                    // A non-finite value is "no value": kept as NaN so the line breaks there
                    .map(|[t, v]| [t + offset, if v.is_finite() { v } else { f64::NAN }])
                    .collect();
            let points = clip_to_range(&raw, t0, t1)
                .into_iter()
                .map(|[t, v]| [t, scale.place(&self.unit_preferences, v).clamp(0.0, 1.0)])
                .collect();
            let unit = self
                .unit_preferences
                .convert_value(0.0, selected.channel.unit())
                .1
                .to_string();
            series.push(SeriesModel {
                name: self.export_channel_name(selected.file_index, selected.channel_index),
                unit,
                color_index: selected.color_index,
                log: tab
                    .filter(|t| t.is_comparing())
                    .map(|t| t.log_role(selected)),
                points,
                extra: Vec::new(),
            });
        }
        if series.is_empty() {
            return Err(t!("export.err.no_data").to_string().into());
        }

        let file = self
            .active_file_index()
            .or(channels.first().map(|c| c.file_index))
            .and_then(|i| self.files.get(i))
            .ok_or_else(|| t!("export.err.no_file").to_string())?;
        let mut meta = vec![
            format!(
                "{} \u{2013} {}",
                Self::format_time(t0),
                Self::format_time(t1)
            ),
            t!(
                "export.meta.records_channels",
                locale = &crate::i18n::sheet_locale(),
                records = group_thousands(file.log.times.len()),
                channels = file.log.channels.len()
            )
            .to_string(),
        ];
        // Every file and offset, one line per log, so the sheet says what is compared with
        // what (long file names would not fit on one line).
        if let Some(tab) = tab.filter(|t| t.is_comparing()) {
            meta.push(format!("A {}", file.name));
            for o in &tab.others {
                if let Some(f) = self.files.get(o.file_index) {
                    meta.push(
                        t!(
                            "export.meta.offset",
                            locale = &crate::i18n::sheet_locale(),
                            role = o.role.letter(),
                            file = f.name,
                            offset = format!("{:+.2}", o.offset_s)
                        )
                        .to_string(),
                    );
                }
            }
        }
        Ok(Sheet {
            title: file.name.clone(),
            meta,
            body: Body::Chart(ChartModel {
                series,
                t0,
                t1,
                markers: self.marker_models(t0, t1),
                axes: None,
                lower: None,
            }),
        })
    }

    /// The markers of log A and log B inside `t0..=t1` of the active tab.
    fn marker_models(&self, t0: f64, t1: f64) -> Vec<MarkerModel> {
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get(i)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let logs: Vec<(usize, String)> = std::iter::once((tab.file_index, String::new()))
            .chain(
                tab.others
                    .iter()
                    .map(|o| (o.file_index, format!("{} \u{00B7} ", o.role.letter()))),
            )
            .collect();
        for (file_index, tag) in logs {
            let Some(file) = self.files.get(file_index) else {
                continue;
            };
            let offset = tab.time_offset(file_index);
            for m in self.markers(file_index) {
                let Some((start, end)) = m.span(&file.log.times) else {
                    continue;
                };
                let (start, end) = (start + offset, end.map(|e| e + offset));
                if start > t1 || end.unwrap_or(start) < t0 {
                    continue;
                }
                let time = match end {
                    Some(e) => format!(
                        "{} \u{2013} {}",
                        Self::format_time(start),
                        Self::format_time(e)
                    ),
                    None => Self::format_time(start),
                };
                out.push(MarkerModel {
                    start,
                    end,
                    label: format!("{time}  {tag}{}", m.text),
                });
            }
        }
        out.sort_by(|a, b| a.start.total_cmp(&b.start));
        out
    }

    /// The histogram as the Histogram tool shows it (custom ranges, sample filters, min hits).
    fn histogram_sheet(&self) -> ExportResult<Sheet> {
        let tab_idx = self
            .active_tab
            .ok_or_else(|| t!("toast.no_active_tab").to_string())?;
        let config = &self.tabs[tab_idx].histogram_state.config;
        let file_idx = self
            .active_file_index()
            .ok_or_else(|| t!("export.err.invalid_file").to_string())?;
        let mode = config.mode;

        let x_idx = config
            .x_channel
            .ok_or_else(|| t!("export.err.no_x").to_string())?;
        let y_idx = config
            .y_channel
            .ok_or_else(|| t!("export.err.no_y").to_string())?;
        let z_idx = match mode {
            HistogramMode::AverageZ => config.z_channel,
            HistogramMode::HitCount => None,
        };

        // The same binning as `render_histogram_grid`: axes (pasted breakpoints or uniform),
        // custom ranges and sample filters all come from `histogram_bins`.
        let bins = self.histogram_bins(tab_idx)?;
        let (cols, rows) = (bins.x_axis.n(), bins.y_axis.n());
        let hits = &bins.hit_counts;
        let z_sums = &bins.z_sums;
        let samples = bins.samples;

        // Like `render_histogram_grid`: the colour range spans every cell with hits, and cells
        // under the minimum-hits filter are blanked afterwards (they still widen the range).
        let min_hits = config.min_hits_filter;
        let mut values = vec![vec![None::<f64>; cols]; rows];
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for r in 0..rows {
            for c in 0..cols {
                let h = hits[r][c];
                if h == 0 {
                    continue;
                }
                let v = match mode {
                    HistogramMode::HitCount => h as f64,
                    HistogramMode::AverageZ => z_sums[r][c] / h as f64,
                };
                lo = lo.min(v);
                hi = hi.max(v);
                if !(min_hits > 0 && h < min_hits) {
                    values[r][c] = Some(v);
                }
            }
        }
        if !lo.is_finite() {
            // No sample landed in the grid: export it empty, as the tool shows it.
            (lo, hi) = (0.0, 1.0);
        }
        let value_range = nonzero(hi - lo);
        let norm = values
            .iter()
            .map(|row| {
                row.iter()
                    .map(|v| {
                        v.map(|v| {
                            let k = if mode == HistogramMode::HitCount && hi > 1.0 {
                                v.ln() / hi.ln()
                            } else {
                                (v - lo) / value_range
                            };
                            k.clamp(0.0, 1.0) as f32
                        })
                    })
                    .collect()
            })
            .collect();
        let labels = values
            .iter()
            .enumerate()
            .map(|(r, row)| {
                row.iter()
                    .enumerate()
                    .map(|(c, v)| {
                        v.map(|v| match mode {
                            HistogramMode::HitCount => hits[r][c].to_string(),
                            HistogramMode::AverageZ => format!("{v:.1}"),
                        })
                    })
                    .collect()
            })
            .collect();
        let (scale_title, scale_min, scale_max) = match mode {
            HistogramMode::HitCount => (
                t!("histogram.scale_hits").to_string(),
                "0".to_string(),
                format!("{hi:.0}"),
            ),
            HistogramMode::AverageZ => (
                format!(
                    "{} \u{00B7} {}",
                    t!("histogram.scale_average"),
                    self.export_channel_name(file_idx, z_idx.unwrap_or(0))
                ),
                format!("{lo:.1}"),
                format!("{hi:.1}"),
            ),
        };

        let file = &self.files[file_idx];
        let mut meta = vec![
            format!("{cols} \u{00D7} {rows}"),
            t!(
                "export.meta.samples",
                locale = &crate::i18n::sheet_locale(),
                count = group_thousands(samples)
            )
            .to_string(),
        ];
        // The expression filter changes which samples are counted, so the sheet names it, on
        // the same condition the bins applied it (an invalid one filters nothing).
        if self.histogram_filter_mask(tab_idx).is_some() {
            meta.push(
                t!(
                    "export.meta.filter",
                    locale = &crate::i18n::sheet_locale(),
                    formula = config.expression_filter.formula.trim()
                )
                .to_string(),
            );
        }
        Ok(Sheet {
            title: file.name.clone(),
            meta,
            body: Body::Grids(vec![GridModel {
                caption: None,
                x_title: self.export_channel_name(file_idx, x_idx),
                y_title: self.export_channel_name(file_idx, y_idx),
                x_ticks: bins.x_axis.ticks(),
                y_ticks: bins.y_axis.ticks(),
                norm,
                labels,
                counts: None,
                kind: MapKind::Sequential,
                scale_title,
                scale_min,
                scale_max,
                rich_lean: false,
                dense: false,
            }]),
        })
    }

    /// Both scatter plots as density maps, side by side.
    fn scatter_sheet(&self) -> ExportResult<Sheet> {
        let tab_idx = self
            .active_tab
            .ok_or_else(|| t!("toast.no_active_tab").to_string())?;
        let state = &self.tabs[tab_idx].scatter_plot_state;
        let fallback = self.tabs[tab_idx].file_index;
        let grids: Vec<GridModel> = [&state.left, &state.right]
            .into_iter()
            .filter_map(|config| self.scatter_grid(config, fallback))
            .collect();
        if grids.is_empty() {
            return Err(t!("export.err.scatter_axes").to_string().into());
        }
        let file = self
            .files
            .get(state.left.file_index.unwrap_or(fallback))
            .ok_or_else(|| t!("export.err.invalid_file").to_string())?;
        Ok(Sheet {
            title: file.name.clone(),
            meta: vec![
                t!(
                    "export.meta.records",
                    locale = &crate::i18n::sheet_locale(),
                    count = group_thousands(file.log.times.len())
                )
                .to_string(),
            ],
            body: Body::Grids(grids),
        })
    }

    /// One scatter plot as a density map (or a Z-channel map), binned by the same
    /// `bin_scatter` as the screen at the export's coarser `SCATTER_BINS`, with the same colour
    /// scale rule (`scatter_plot::z_scale`).
    fn scatter_grid(&self, config: &ScatterPlotConfig, fallback: usize) -> Option<GridModel> {
        let file_idx = config.file_index.unwrap_or(fallback);
        let (x_idx, y_idx) = (config.x_channel?, config.y_channel?);
        if file_idx >= self.files.len() {
            return None;
        }
        let grid = self
            .build_scatter_grid(file_idx, x_idx, y_idx, config.z.channel(), SCATTER_BINS)
            .ok()?;
        let n = grid.bins;
        let scale = z_scale(&grid, config);
        let norm = (0..n)
            .map(|y| {
                (0..n)
                    .map(|x| {
                        let idx = grid.index(x, y);
                        let hits = grid.hits[idx];
                        if hits == 0 {
                            return None;
                        }
                        match (config.z, scale) {
                            (ScatterZ::Channel { stat, .. }, Some(scale)) => {
                                grid.z_value(idx, stat).map(|(v, _)| scale.norm(v as f64))
                            }
                            (ScatterZ::Channel { .. }, None) => None,
                            (ScatterZ::Hits, _) if grid.max_hits > 1 => {
                                Some(((hits as f64).ln() / (grid.max_hits as f64).ln()) as f32)
                            }
                            (ScatterZ::Hits, _) => Some(1.0),
                        }
                    })
                    .collect()
            })
            .collect();
        let (kind, scale_title, scale_min, scale_max) = match (config.z, scale) {
            (ScatterZ::Channel { .. }, Some(scale)) => {
                let (lo, hi) = scale.end_labels();
                (scale.kind, self.scatter_z_label(config, file_idx), lo, hi)
            }
            (ScatterZ::Channel { .. }, None) => (
                MapKind::Sequential,
                self.scatter_z_label(config, file_idx),
                String::new(),
                String::new(),
            ),
            (ScatterZ::Hits, _) => (
                MapKind::Sequential,
                t!("histogram.scale_hits").to_string(),
                "1".into(),
                grid.max_hits.to_string(),
            ),
        };
        let x_title = self.export_channel_name(file_idx, x_idx);
        let y_title = self.export_channel_name(file_idx, y_idx);
        let caption = match config.z {
            ScatterZ::Hits => t!(
                "export.meta.vs",
                locale = &crate::i18n::sheet_locale(),
                y = y_title,
                x = x_title
            )
            .to_string(),
            ScatterZ::Channel { .. } => format!(
                "{} \u{00B7} {}",
                t!(
                    "export.meta.vs",
                    locale = &crate::i18n::sheet_locale(),
                    y = y_title,
                    x = x_title
                ),
                self.scatter_z_label(config, file_idx)
            ),
        };
        Some(GridModel {
            caption: Some(caption),
            x_title,
            y_title,
            x_ticks: even_ticks(grid.x_min, grid.x_range(), 4),
            y_ticks: even_ticks(grid.y_min, grid.y_range(), 4),
            norm,
            labels: Vec::new(),
            counts: None,
            kind,
            scale_title,
            scale_min,
            scale_max,
            rich_lean: false,
            dense: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::LogRole;

    const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    /// D7: the menu, the panel and Cmd+E ask one rule, and it names the reason.
    #[test]
    fn export_availability_is_one_rule_per_tool() {
        let app = UltraLogApp::default();
        assert_eq!(app.export_availability(), Err(ExportBlock::NoFile));

        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        assert_eq!(app.export_availability(), Err(ExportBlock::NoChannels));
        app.add_channel(0, 0);
        assert_eq!(app.export_availability(), Ok(()));

        app.active_tool = ActiveTool::Histogram;
        assert_eq!(app.export_availability(), Err(ExportBlock::NoAxes));
        app.tabs[0].histogram_state.config.x_channel = Some(0);
        assert_eq!(app.export_availability(), Err(ExportBlock::NoAxes));
        app.tabs[0].histogram_state.config.y_channel = Some(1);
        assert_eq!(app.export_availability(), Ok(()));

        app.active_tool = ActiveTool::ScatterPlot;
        assert_eq!(app.export_availability(), Err(ExportBlock::NoAxes));
        app.tabs[0].scatter_plot_state.right.x_channel = Some(0);
        app.tabs[0].scatter_plot_state.right.y_channel = Some(1);
        assert_eq!(app.export_availability(), Ok(()));

        // Selected Log Viewer channels do not make these tools exportable
        app.active_tool = ActiveTool::Health;
        assert_eq!(app.export_availability(), Err(ExportBlock::HealthIsText));
        app.active_tool = ActiveTool::FuelCorrection;
        assert_eq!(app.export_availability(), Err(ExportBlock::NoTable));
        app.active_tool = ActiveTool::Pulls;
        assert_eq!(app.export_availability(), Err(ExportBlock::NoPull));
    }

    /// D7: a tool that cannot export says why and opens no dialog; the rule and the sheet
    /// builder agree.
    #[test]
    fn export_request_opens_only_what_can_export() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        app.add_channel(0, 0);
        app.active_tool = ActiveTool::Health;
        assert!(!app.request_export());
        assert!(!app.show_export_dialog);
        let (text, kind) = app.last_toast().expect("a reason is shown");
        let text = text.to_string();
        assert_eq!(text, ExportBlock::HealthIsText.text());
        assert_eq!(kind, crate::state::ToastType::Warning);
        assert!(app.export_sheet().is_err());

        app.active_tool = ActiveTool::LogViewer;
        assert!(app.request_export());
        assert!(app.show_export_dialog);
        assert!(app.export_sheet().is_ok());
    }

    #[test]
    fn thousands_use_thin_spaces() {
        assert_eq!(group_thousands(223_559), "223\u{2009}559");
        assert_eq!(group_thousands(1_000_000), "1\u{2009}000\u{2009}000");
        assert_eq!(group_thousands(999), "999");
    }

    #[test]
    fn constant_channel_sits_mid_height() {
        let prefs = crate::units::UnitPreferences::default();
        assert_eq!(Scale::own((5.0, 5.0)).place(&prefs, 5.0), 0.5);
        assert_eq!(Scale::own((5.0, 10.0)).place(&prefs, 7.5), 0.5);
    }

    #[test]
    fn edge_points_move_along_their_segment() {
        let pts = [[0.0, 0.0], [10.0, 10.0], [20.0, 0.0], [30.0, 10.0]];
        let clipped = clip_to_range(&pts, 5.0, 25.0);
        assert_eq!(clipped.first(), Some(&[5.0, 5.0]));
        assert_eq!(clipped.last(), Some(&[25.0, 5.0]));
        assert_eq!(clipped.len(), 4);
        // Fully inside: unchanged.
        assert_eq!(clip_to_range(&pts, 0.0, 30.0), pts.to_vec());
    }

    /// One "MAP" channel at 10 Hz over 0..=`secs` s, value `f(t)`.
    fn file(name: &str, secs: usize, f: impl Fn(f64) -> f64) -> crate::state::LoadedFile {
        use crate::parsers::aim::AimChannel;
        use crate::parsers::types::Meta;
        use crate::parsers::{Channel, ColumnStore, EcuType, Log, Value};
        let times: Vec<f64> = (0..=secs * 10).map(|i| i as f64 * 0.1).collect();
        let log = Log {
            meta: Meta::Empty,
            channels: vec![Channel::Aim(AimChannel {
                name: "MAP".to_string(),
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
        crate::state::LoadedFile::new(
            std::path::PathBuf::from(name),
            name.to_string(),
            EcuType::Aim,
            log,
        )
    }

    /// "RPM", "MAP" and `z_name` at 10 Hz over 10 s; Z = `z(t)`.
    fn scatter_file(z_name: &str, z: impl Fn(f64) -> f64) -> crate::state::LoadedFile {
        use crate::parsers::aim::AimChannel;
        use crate::parsers::types::Meta;
        use crate::parsers::{Channel, ColumnStore, EcuType, Log, Value};
        let times: Vec<f64> = (0..=100).map(|i| i as f64 * 0.1).collect();
        let log = Log {
            meta: Meta::Empty,
            channels: ["RPM", "MAP", z_name]
                .iter()
                .map(|n| {
                    Channel::Aim(AimChannel {
                        name: n.to_string(),
                        unit: String::new(),
                    })
                })
                .collect(),
            columns: ColumnStore::from(
                times
                    .iter()
                    .map(|&t| {
                        vec![
                            Value::Float(1000.0 + 500.0 * t),
                            Value::Float(30.0 + 10.0 * t),
                            Value::Float(z(t)),
                        ]
                    })
                    .collect::<Vec<_>>(),
            ),
            times,
        };
        crate::state::LoadedFile::new(
            std::path::PathBuf::from("scatter.csv"),
            "scatter.csv".to_string(),
            EcuType::Aim,
            log,
        )
    }

    fn scatter_app(z_name: &str, z: impl Fn(f64) -> f64, mode: ScatterZ) -> UltraLogApp {
        let mut app = UltraLogApp::default();
        app.files.push(scatter_file(z_name, z));
        app.tabs
            .push(crate::state::Tab::new(0, "scatter.csv".to_string()));
        app.active_tab = Some(0);
        let left = &mut app.tabs[0].scatter_plot_state.left;
        left.x_channel = Some(0);
        left.y_channel = Some(1);
        left.z = mode;
        app
    }

    fn only_grid(app: &UltraLogApp) -> GridModel {
        match app.scatter_sheet().unwrap().body {
            Body::Grids(mut grids) => {
                assert_eq!(grids.len(), 1);
                grids.remove(0)
            }
            _ => panic!("scatter exports grids"),
        }
    }

    #[test]
    fn scatter_export_hits_mode_is_a_density_map() {
        let app = scatter_app("AFR", |_| 14.7, ScatterZ::Hits);
        let grid = only_grid(&app);
        assert_eq!(grid.kind, MapKind::Sequential);
        assert_eq!(grid.scale_min, "1");
        assert_eq!(grid.caption.as_deref(), Some("MAP vs RPM"));
    }

    #[test]
    fn scatter_export_colours_by_z_channel() {
        let z = ScatterZ::Channel {
            index: 2,
            stat: crate::analysis::scatter::ZStat::Max,
        };
        let app = scatter_app("AFR", |t| 11.0 + 0.5 * t, z);
        let grid = only_grid(&app);
        assert_eq!(grid.kind, MapKind::Sequential);
        assert!(grid.scale_title.starts_with("AFR"), "{}", grid.scale_title);
        // Max per cell: the first cell holds 11.00 and 11.05, so the scale starts at 11.05.
        assert_eq!(
            (grid.scale_min.as_str(), grid.scale_max.as_str()),
            ("11.05", "16.00")
        );
        // The richest cell (lowest AFR) is at the start of the pull: bottom-left, value 0.
        let first = grid
            .norm
            .iter()
            .flatten()
            .flatten()
            .copied()
            .fold(f32::MAX, f32::min);
        assert_eq!(first, 0.0);
        assert!(grid.caption.unwrap().contains("AFR"));
    }

    #[test]
    fn scatter_export_uses_diverging_map_across_zero() {
        let z = ScatterZ::Channel {
            index: 2,
            stat: crate::analysis::scatter::ZStat::Mean,
        };
        let app = scatter_app("Lambda error", |t| (t - 5.0) / 50.0, z);
        let grid = only_grid(&app);
        assert_eq!(grid.kind, MapKind::Diverging);
        assert!(grid.scale_min.starts_with('\u{2212}'));
        assert!(grid.scale_max.starts_with('+'));
    }

    #[test]
    fn compare_export_keeps_log_bs_early_part_and_shared_scale() {
        let mut app = UltraLogApp::default();
        app.files.push(file("a.csv", 10, |t| t)); // 0..10
        app.files.push(file("b.csv", 8, |t| 2.0 * t)); // 0..16
        app.tabs
            .push(crate::state::Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.choose_compare_file(0, Some(1));
        app.add_channel(0, 0); // MAP pairs with B's MAP
        app.set_b_offset(0, -3.0);

        let sheet = app.chart_sheet().expect("chart sheet");
        let Body::Chart(chart) = &sheet.body else {
            panic!("chart body");
        };
        assert_eq!((chart.t0, chart.t1), (-3.0, 10.0));
        let (a, b) = (&chart.series[0], &chart.series[1]);
        assert_eq!(a.log, Some(LogRole::A));
        assert_eq!(b.log, Some(LogRole::B));
        // Log B starts at tab time -3 (its file time 0), before log A exists.
        assert!((b.points.first().unwrap()[0] + 3.0).abs() < 1e-9);
        // Shared scale 0..16: A's peak (10) sits at 10/16, B's (16) at the top.
        let top = |p: &[[f64; 2]]| p.iter().map(|q| q[1]).fold(f64::MIN, f64::max);
        assert!((top(&a.points) - 10.0 / 16.0).abs() < 1e-9);
        assert!((top(&b.points) - 1.0).abs() < 1e-9);
        // One line per compared log: its letter, file and offset
        let last = sheet.meta.last().unwrap();
        assert!(
            last.starts_with("B ") && last.ends_with("offset -3.00 s"),
            "{last}"
        );
    }

    fn csv_text(app: &UltraLogApp, range: CsvRange) -> Vec<String> {
        let mut buf = Vec::new();
        app.write_channels_csv(&mut buf, range).expect("csv");
        let text = String::from_utf8(buf).unwrap();
        text.trim_start_matches('\u{FEFF}')
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// One log "a.csv" over 0..=10 s with MAP (t) and a Kelvin coolant channel.
    fn csv_app() -> UltraLogApp {
        use crate::parsers::aim::AimChannel;
        use crate::parsers::types::Meta;
        use crate::parsers::{Channel, ColumnStore, EcuType, Log, Value};
        let times: Vec<f64> = (0..=100).map(|i| i as f64 * 0.1).collect();
        let log = Log {
            meta: Meta::Empty,
            channels: vec![
                Channel::Aim(AimChannel {
                    name: "MAP".to_string(),
                    unit: String::new(),
                }),
                Channel::Aim(AimChannel {
                    name: "Coolant, Temp".to_string(),
                    unit: "K".to_string(),
                }),
            ],
            columns: ColumnStore::from(
                times
                    .iter()
                    .map(|&t| vec![Value::Float(t), Value::Float(363.15)])
                    .collect::<Vec<_>>(),
            ),
            times,
        };
        let mut app = UltraLogApp::default();
        app.files.push(crate::state::LoadedFile::new(
            std::path::PathBuf::from("a.csv"),
            "a.csv".to_string(),
            EcuType::Aim,
            log,
        ));
        app.tabs
            .push(crate::state::Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.add_channel(0, 0);
        app.add_channel(0, 1);
        app
    }

    #[test]
    fn csv_full_log_has_every_record_in_display_units() {
        let app = csv_app();
        let lines = csv_text(&app, CsvRange::Full);
        assert_eq!(lines.len(), 1 + 101);
        // Kelvin is shown (and written) in the default °C; a comma in a name is quoted.
        assert_eq!(lines[0], "Time (s),MAP,\"Coolant, Temp (°C)\"");
        assert_eq!(lines[1], "0,0,90");
        assert_eq!(lines[101], "10,10,90");
    }

    #[test]
    fn csv_visible_range_matches_the_chart() {
        let mut app = csv_app();
        app.tabs[0].x_bounds = Some((2.0, 3.0));
        let lines = csv_text(&app, CsvRange::Visible);
        // 2.0..=3.0 s at 10 Hz: 11 records (float times, so compare the ends loosely).
        assert_eq!(lines.len(), 1 + 11);
        assert!(lines[1].starts_with("2,2,"), "{}", lines[1]);
        assert!(lines[11].starts_with("3,3,"), "{}", lines[11]);
        // Before the chart has drawn, the visible range is the whole log.
        app.tabs[0].x_bounds = None;
        assert_eq!(csv_text(&app, CsvRange::Visible).len(), 1 + 101);
    }

    #[test]
    fn csv_without_channels_is_an_error() {
        let mut app = csv_app();
        app.tabs[0].selected_channels.clear();
        assert!(
            app.write_channels_csv(&mut Vec::new(), CsvRange::Full)
                .is_err()
        );
    }

    #[test]
    fn csv_skips_a_misaligned_channel_and_counts_it() {
        let mut app = csv_app();
        // A ragged log: record 50 lacks the coolant column, so that column is one short and
        // misaligned from record 50 on. It must be left out, not written shifted.
        let columns = &mut app.files[0].log.columns;
        columns.column_mut(0).unwrap()[50] = 5.0;
        for c in 1..columns.channel_count() {
            columns.column_vec_mut(c).unwrap().remove(50);
        }
        let mut buf = Vec::new();
        let skipped = app.write_channels_csv(&mut buf, CsvRange::Full).unwrap();
        assert_eq!(skipped, 1);
        let text = String::from_utf8(buf).unwrap();
        assert!(text.starts_with("\u{FEFF}Time (s),MAP\r\n"), "{text}");
    }

    #[test]
    fn csv_visible_range_without_log_a_records_is_an_error() {
        let mut app = csv_app();
        app.files.push(file("b.csv", 30, |t| t));
        app.choose_compare_file(0, Some(1));
        // Zoomed into the part only log B covers (A ends at 10 s).
        app.tabs[0].x_bounds = Some((15.0, 20.0));
        assert!(
            app.write_channels_csv(&mut Vec::new(), CsvRange::Visible)
                .is_err()
        );
    }

    #[test]
    fn csv_compare_samples_log_b_at_log_a_rows() {
        let mut app = UltraLogApp::default();
        app.files.push(file("a.csv", 10, |t| t)); // 0..10
        app.files.push(file("b.csv", 8, |t| 2.0 * t)); // file 0..8, tab 5..13
        app.tabs
            .push(crate::state::Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.choose_compare_file(0, Some(1));
        app.add_channel(0, 0); // MAP pairs with B's MAP
        app.set_b_offset(0, 5.0);

        let lines = csv_text(&app, CsvRange::Full);
        // Rows are log A's records only; tags as in the legend.
        assert_eq!(lines.len(), 1 + 101);
        assert_eq!(lines[0], "Time (s),A · MAP,B · MAP");
        // Before B starts (tab 5 s) its cell is empty (R4).
        assert_eq!(lines[1 + 20], "2,2,");
        // Tab 6 s is B's file time 1 s: 2 * 1.
        assert_eq!(lines[1 + 60], "6,6,2");
        assert_eq!(lines[1 + 100], "10,10,10");
    }

    #[test]
    fn even_ticks_span_the_range() {
        let ticks = even_ticks(1000.0, 6000.0, 4);
        assert_eq!(ticks.first().unwrap(), &(0.0, "1000".to_string()));
        assert_eq!(ticks.last().unwrap(), &(1.0, "7000".to_string()));
        assert_eq!(even_ticks(0.5, 1.0, 2)[1].1, "1.00");
    }
}

//! Histogram / 2D heatmap view for analyzing channel distributions.
//!
//! This module provides a histogram view where users can visualize
//! relationships between channels as a 2D grid with configurable
//! cell coloring based on average Z-value or hit count.

use eframe::egui;
use rust_i18n::t;

use crate::analysis::tables::AxisSpec;
use crate::analysis::tables::binning::finite_bounds;
use crate::analysis::tables::paste::{AxisUnitMap, PastedGrid, fraction_outside, parse_table};
use crate::app::UltraLogApp;
use crate::normalize::sort_channels_by_priority;
use std::sync::Arc;

use crate::state::{
    HISTOGRAM_CACHE_MAX_ENTRIES, HistogramCacheKey, HistogramConfig, HistogramMode, PasteNotice,
    PastedTable, SampleFilter, SelectedHistogramCell, TableOperation,
};
use crate::ui::components;
use crate::ui::fonts::{self, style};
use crate::ui::heatmap::{self, MapKind};
use crate::ui::theme::{self, tokens::radius};

/// Margin for axis labels and titles
const AXIS_LABEL_MARGIN_LEFT: f32 = 75.0;
const AXIS_LABEL_MARGIN_BOTTOM: f32 = 45.0;
const AXIS_LABEL_MARGIN_TOP: f32 = 10.0;
const AXIS_LABEL_MARGIN_RIGHT: f32 = 25.0;

/// Height reserved for legend at bottom
const LEGEND_HEIGHT: f32 = 55.0;

/// Maximum length for axis labels before truncation
const MAX_AXIS_LABEL_LENGTH: usize = 20;

/// Calculate which bin a normalized value (0.0 to 1.0) falls into.
/// Delegates to the table generators' binning helper so both tools agree on
/// cell boundaries.
#[inline]
fn calculate_bin(normalized: f32, grid_size: usize) -> usize {
    crate::analysis::tables::binning::uniform_bin(normalized as f64, 0.0, 1.0, grid_size)
}

/// Draw every `n`-th of `count` tick labels so labels `min_gap` apart fit in `length` points.
fn tick_step(count: usize, length: f32, min_gap: f32) -> usize {
    if count == 0 || length <= 0.0 {
        return 1;
    }
    let fits = (length / min_gap).floor().max(1.0) as usize;
    count.div_ceil(fits).max(1)
}

/// Truncate a string to max length with ellipsis
fn truncate_label(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        format!("{}…", &s[..max_len - 1])
    }
}

/// One histogram axis: a uniform split of a value range, or a pasted table's breakpoints.
///
/// Cells are drawn the same size on screen either way; only the mapping between a value and a
/// screen position differs (piecewise linear across a breakpoint axis's uneven cells).
#[derive(Debug, Clone, PartialEq)]
pub enum HistAxis {
    Uniform {
        min: f64,
        max: f64,
        /// `max - min`, or 1.0 when that is zero.
        range: f64,
        n: usize,
        /// A custom range is set: values outside `[min, max]` are skipped, not clamped.
        strict: bool,
    },
    Breakpoints {
        axis: AxisSpec,
        /// Breakpoint text as pasted, ascending, one per bin.
        labels: Vec<String>,
    },
}

impl HistAxis {
    /// A uniform axis over the custom range when it is valid, else the finite data bounds.
    pub fn uniform(custom: Option<(f64, f64)>, data: &[f64], n: usize) -> Self {
        let (min, max, strict) = match custom {
            Some((lo, hi)) if hi > lo => (lo, hi, true),
            _ => {
                let (lo, hi) = finite_bounds(data).unwrap_or((0.0, 1.0));
                (lo, hi, false)
            }
        };
        let range = if (max - min).abs() < f64::EPSILON {
            1.0
        } else {
            max - min
        };
        Self::Uniform {
            min,
            max,
            range,
            n: n.max(1),
            strict,
        }
    }

    /// Number of cells.
    pub fn n(&self) -> usize {
        match self {
            Self::Uniform { n, .. } => *n,
            Self::Breakpoints { axis, .. } => axis.bins(),
        }
    }

    /// The cell a value falls in, or `None` when it is skipped.
    pub fn bin(&self, v: f64) -> Option<usize> {
        // NaN (no value) is never binned: `uniform_bin` would clamp it into the first cell
        if !v.is_finite() {
            return None;
        }
        match self {
            Self::Uniform {
                min,
                max,
                range,
                n,
                strict,
            } => {
                if *strict && (v < *min || v > *max) {
                    return None;
                }
                Some(crate::analysis::tables::binning::uniform_bin(
                    v, *min, *range, *n,
                ))
            }
            Self::Breakpoints { axis, .. } => axis.bin_index(v),
        }
    }

    /// Screen position (0 = left / bottom, 1 = right / top) of a value, or `None` when it is
    /// outside a uniform axis. A breakpoint axis clamps, as its binning does.
    pub fn frac(&self, v: f64) -> Option<f32> {
        if !v.is_finite() {
            return None;
        }
        let f = match self {
            Self::Uniform { min, range, .. } => (v - min) / range,
            Self::Breakpoints { axis, .. } => {
                let e = &axis.edges;
                let n = axis.bins() as f64;
                // Beyond the outer edges a sample counts in the outer cell (the ECU clamps), so
                // the cursor stays on that cell rather than disappearing.
                let v = v.clamp(e[0], e[e.len() - 1]);
                let b = e
                    .partition_point(|&x| x <= v)
                    .saturating_sub(1)
                    .min(e.len() - 2);
                let t = ((v - e[b]) / (e[b + 1] - e[b])).clamp(0.0, 1.0);
                (b as f64 + t) / n
            }
        };
        (0.0..=1.0).contains(&f).then_some(f as f32)
    }

    /// The value at a screen position (inverse of [`Self::frac`]).
    pub fn value_at(&self, frac: f64) -> f64 {
        match self {
            Self::Uniform { min, range, .. } => min + frac * range,
            Self::Breakpoints { axis, .. } => {
                let e = &axis.edges;
                let pos = (frac * axis.bins() as f64).clamp(0.0, axis.bins() as f64);
                let b = (pos.floor() as usize).min(axis.bins() - 1);
                e[b] + (pos - b as f64) * (e[b + 1] - e[b])
            }
        }
    }

    /// The value range a cell covers. A breakpoint axis's outer cells are open-ended; their
    /// drawn edges are returned.
    pub fn cell_range(&self, bin: usize) -> (f64, f64) {
        match self {
            Self::Uniform { min, range, n, .. } => {
                let w = range / *n as f64;
                (min + bin as f64 * w, min + (bin + 1) as f64 * w)
            }
            Self::Breakpoints { axis, .. } => (axis.edges[bin], axis.edges[bin + 1]),
        }
    }

    /// Text that labels a cell in a copied table: the pasted breakpoint, or a uniform cell's
    /// centre.
    pub fn cell_label(&self, bin: usize) -> String {
        match self {
            Self::Uniform { .. } => {
                let (lo, hi) = self.cell_range(bin);
                format!("{:.1}", (lo + hi) / 2.0)
            }
            Self::Breakpoints { labels, .. } => labels[bin].clone(),
        }
    }

    /// Axis tick labels at screen positions 0..=1: five even ticks on a uniform axis (decimal
    /// places from the range, as the export always had), one per breakpoint at the cell centres
    /// on a breakpoint axis.
    pub fn ticks(&self) -> Vec<(f32, String)> {
        match self {
            Self::Uniform { min, range, .. } => crate::ui::export::even_ticks(*min, *range, 4),
            Self::Breakpoints { labels, .. } => {
                let n = labels.len() as f32;
                labels
                    .iter()
                    .enumerate()
                    .map(|(i, l)| ((i as f32 + 0.5) / n, l.clone()))
                    .collect()
            }
        }
    }

    pub fn is_breakpoints(&self) -> bool {
        matches!(self, Self::Breakpoints { .. })
    }
}

/// The X and Y axes the histogram bins on: the pasted table's breakpoints when
/// [`HistogramConfig::table_axes`] is on, else a uniform grid. `Err` when the pasted breakpoints
/// cannot make an axis.
pub(crate) fn histogram_axes(
    config: &HistogramConfig,
    x: &[f64],
    y: &[f64],
) -> Result<(HistAxis, HistAxis), String> {
    match config.breakpoint_axes() {
        Some(Ok((xa, ya))) => {
            let grid = &config
                .pasted_table
                .as_ref()
                .expect("breakpoint axes come from a pasted table")
                .grid;
            Ok((
                HistAxis::Breakpoints {
                    axis: xa,
                    labels: grid.x_labels_ascending(),
                },
                HistAxis::Breakpoints {
                    axis: ya,
                    labels: grid.y_labels_ascending(),
                },
            ))
        }
        Some(Err(e)) => Err(e),
        None => {
            let (cols, rows) = config.effective_grid_size();
            Ok((
                HistAxis::uniform(config.custom_x_range, x, cols),
                HistAxis::uniform(config.custom_y_range, y, rows),
            ))
        }
    }
}

/// One binned histogram grid with its axes, as `render_histogram_grid` draws it.
/// Grids are `[row][col] = [y][x]`.
#[derive(Debug, Clone, PartialEq)]
pub struct HistogramBins {
    pub x_axis: HistAxis,
    pub y_axis: HistAxis,
    pub hit_counts: Vec<Vec<u32>>,
    pub z_sums: Vec<Vec<f64>>,
    pub z_sum_sq: Vec<Vec<f64>>,
    pub z_mins: Vec<Vec<f64>>,
    pub z_maxs: Vec<Vec<f64>>,
    /// Samples that landed in a cell.
    pub samples: usize,
}

impl HistogramBins {
    /// Per-cell value (hit count or mean Z), `None` for a cell without hits.
    pub fn cell_values(&self, mode: HistogramMode) -> Vec<Vec<Option<f64>>> {
        self.hit_counts
            .iter()
            .zip(&self.z_sums)
            .map(|(hits, sums)| {
                hits.iter()
                    .zip(sums)
                    .map(|(&h, &sum)| {
                        (h > 0).then(|| match mode {
                            HistogramMode::HitCount => h as f64,
                            HistogramMode::AverageZ => sum / h as f64,
                        })
                    })
                    .collect()
            })
            .collect()
    }
}

/// Bin every sample of `x` / `y` (and `z`) that passes `filters` (and `keep`, the expression
/// filter's mask, one entry per record) onto the given axes. `None` when `x` is empty, `y` or
/// `z` differs from `x` in length, or `keep` is shorter than `x`. A short analysis-derived
/// column is shorter than the record-indexed mask, which is fine: index `i` is record `i`.
pub(crate) fn bin_histogram(
    x: &[f64],
    y: &[f64],
    z: Option<&[f64]>,
    filters: &[(&SampleFilter, &[f64])],
    keep: Option<&[bool]>,
    x_axis: HistAxis,
    y_axis: HistAxis,
) -> Option<HistogramBins> {
    if x.is_empty()
        || x.len() != y.len()
        || z.is_some_and(|z| z.len() != x.len())
        || keep.is_some_and(|k| k.len() < x.len())
    {
        return None;
    }
    let (cols, rows) = (x_axis.n(), y_axis.n());
    let mut hit_counts = vec![vec![0u32; cols]; rows];
    let mut z_sums = vec![vec![0.0f64; cols]; rows];
    let mut z_sum_sq = vec![vec![0.0f64; cols]; rows];
    let mut z_mins = vec![vec![f64::INFINITY; cols]; rows];
    let mut z_maxs = vec![vec![f64::NEG_INFINITY; cols]; rows];
    let mut samples = 0usize;

    'sample_loop: for i in 0..x.len() {
        if keep.is_some_and(|k| !k[i]) {
            continue;
        }
        // Check all sample filters (AND logic)
        for (filter, data) in filters {
            let Some(&val) = data.get(i) else {
                continue 'sample_loop;
            };
            // A sample with no value of the filter channel cannot be in its range
            if !val.is_finite() {
                continue 'sample_loop;
            }
            if let Some(min) = filter.min_value
                && val < min
            {
                continue 'sample_loop;
            }
            if let Some(max) = filter.max_value
                && val > max
            {
                continue 'sample_loop;
            }
        }

        let (Some(x_bin), Some(y_bin)) = (x_axis.bin(x[i]), y_axis.bin(y[i])) else {
            continue;
        };
        // In Average Z mode a sample with no Z is skipped whole, so hits and the Z sums agree
        if z.is_some_and(|z| !z[i].is_finite()) {
            continue;
        }

        samples += 1;
        hit_counts[y_bin][x_bin] += 1;
        if let Some(z) = z {
            let z_val = z[i];
            z_sums[y_bin][x_bin] += z_val;
            z_sum_sq[y_bin][x_bin] += z_val * z_val;
            z_mins[y_bin][x_bin] = z_mins[y_bin][x_bin].min(z_val);
            z_maxs[y_bin][x_bin] = z_maxs[y_bin][x_bin].max(z_val);
        }
    }

    Some(HistogramBins {
        x_axis,
        y_axis,
        hit_counts,
        z_sums,
        z_sum_sq,
        z_mins,
        z_maxs,
        samples,
    })
}

/// The layout a pasted table must have, shown with a refused paste (tab-separated in real
/// life; spaces here so it lines up in any font).
const PASTE_EXAMPLE: &str =
    "        1000   2000   3000\n 40     45.0   47.5   50.0\n 60     52.0   55.0   58.5";

/// Draw the result of the last paste under its button (E3), for the Histogram and Fuel
/// Correction. A refused paste also shows the layout that is read.
pub(crate) fn paste_notice(ui: &mut egui::Ui, notice: &PasteNotice) {
    let t = crate::ui::theme::current(ui.ctx());
    components::notice_inline(ui, notice.status, &notice.lead, &notice.rest, |ui| {
        if notice.failed() {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(t!("histogram.paste_example"))
                        .small()
                        .color(t.ink_muted),
                );
                ui.label(
                    egui::RichText::new(PASTE_EXAMPLE)
                        .text_style(egui::TextStyle::Monospace)
                        .small()
                        .color(t.ink),
                );
            });
        }
    });
}

impl UltraLogApp {
    /// Bin the tab's histogram as configured: axes (breakpoints or uniform), enabled sample
    /// filters, custom ranges. The one binning path for the view, both clipboard copies and the
    /// export, so they always agree.
    pub(crate) fn histogram_bins(&self, tab_idx: usize) -> Result<HistogramBins, String> {
        let config = &self.tabs[tab_idx].histogram_state.config;
        // An invalid formula filters nothing; the editor shows its error.
        let keep = self.histogram_filter_mask(tab_idx);
        self.histogram_bins_for(self.tabs[tab_idx].file_index, config, keep.as_deref())
    }

    /// Bin a file's histogram as `config` says, with the formula filter's mask `keep` (P6: the
    /// GUI, where an invalid formula filters nothing, and MCP `get_histogram`, where it is an
    /// error).
    pub(crate) fn histogram_bins_for(
        &self,
        file_idx: usize,
        config: &HistogramConfig,
        keep: Option<&[bool]>,
    ) -> Result<HistogramBins, String> {
        if file_idx >= self.files.len() {
            return Err("No file".to_string());
        }
        let x_idx = config.x_channel.ok_or("X axis not selected")?;
        let y_idx = config.y_channel.ok_or("Y axis not selected")?;
        let z_idx = match config.mode {
            HistogramMode::AverageZ => Some(
                config
                    .z_channel
                    .ok_or("Z axis not selected for Average mode")?,
            ),
            HistogramMode::HitCount => None,
        };
        let x = self.get_channel_data_ref(file_idx, x_idx);
        let y = self.get_channel_data_ref(file_idx, y_idx);
        let (x_axis, y_axis) = histogram_axes(config, x, y)?;
        let filter_data: Vec<(&SampleFilter, &[f64])> = config
            .sample_filters
            .iter()
            .filter(|f| f.enabled)
            .map(|f| (f, self.get_channel_data_ref(file_idx, f.channel_idx)))
            .collect();
        bin_histogram(
            x,
            y,
            z_idx.map(|z| self.get_channel_data_ref(file_idx, z)),
            &filter_data,
            keep,
            x_axis,
            y_axis,
        )
        .ok_or_else(|| "No data available".to_string())
    }

    /// The tab's expression-filter mask, or `None` when the filter is off or does not evaluate
    /// (then it filters nothing). The export names the filter only when this is `Some`.
    pub(crate) fn histogram_filter_mask(&self, tab_idx: usize) -> Option<Vec<bool>> {
        let config = &self.tabs[tab_idx].histogram_state.config;
        let file = self.files.get(self.tabs[tab_idx].file_index)?;
        config
            .expression_filter
            .is_active()
            .then(|| {
                crate::expression::filter::evaluate_filter(
                    &config.expression_filter.formula,
                    &file.log,
                )
                .ok()
            })
            .flatten()
    }

    /// Main entry point: render the histogram view
    pub fn render_histogram_view(&mut self, ui: &mut egui::Ui) {
        if self.active_tab.is_none() || self.files.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new(t!("histogram.no_file_loaded"))
                        .heading()
                        .color(self.tokens.ink_subtle),
                );
            });
            return;
        }

        // Render tab bar
        self.render_tab_bar(ui);
        ui.add_space(10.0);

        // Controls are now in the sidebar (tool properties panel)
        // Render the histogram grid
        self.render_histogram_grid(ui);
    }

    /// Render the control panel with axis selectors, mode toggle, and grid size
    /// This is now called from the tool properties sidebar panel
    pub(crate) fn render_histogram_controls(&mut self, ui: &mut egui::Ui) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };
        let file_idx = self.tabs[tab_idx].file_index;

        if file_idx >= self.files.len() {
            return;
        }

        let file = &self.files[file_idx];
        let base_channel_count = file.log.channels.len();

        // Sort channels for dropdown (including computed channels)
        let mut sorted_channels = sort_channels_by_priority(
            base_channel_count,
            |idx| file.log.channels[idx].name(),
            self.field_normalization,
            Some(&self.custom_normalizations),
        );

        // Add computed channels to the dropdown
        if let Some(computed_channels) = self.file_computed_channels.get(&file_idx) {
            for (computed_idx, computed) in computed_channels.iter().enumerate() {
                let channel_idx = base_channel_count + computed_idx;
                // Add with is_priority=false (computed channels listed after prioritized channels)
                sorted_channels.push((
                    channel_idx,
                    computed_channel_label(&computed.template.name),
                    false,
                ));
            }
        }

        // Get current selections
        let config = &self.tabs[tab_idx].histogram_state.config;
        let current_x = config.x_channel;
        let current_y = config.y_channel;
        let current_z = config.z_channel;
        let current_mode = config.mode;
        let current_grid_size = config.grid_size;
        let current_custom_grid_cols = config.custom_grid_columns;
        let current_custom_grid_rows = config.custom_grid_rows;
        let current_min_hits = config.min_hits_filter;
        let current_custom_x = config.custom_x_range;
        let current_custom_y = config.custom_y_range;
        let has_pasted_table = config.pasted_table.is_some();
        let current_table_op = config.table_operation;
        let current_show_compare = config.show_comparison_view;
        let table_axes_state = config.breakpoint_axes();
        let on_table_axes = matches!(table_axes_state, Some(Ok(_)));
        let current_table_axes = config.table_axes;
        let current_y_unit_map = config.y_unit_map;
        let current_transpose = config
            .pasted_table
            .as_ref()
            .is_some_and(|p| p.grid.transpose);
        let pasted_outside = self.pasted_outside(tab_idx);

        // Calculate dynamic data bounds for use as defaults when unchecking Auto
        // Data bounds (cached, finite values only) as defaults when Auto is unchecked
        let (dynamic_x_min, dynamic_x_max) = current_x
            .and_then(|x_idx| self.get_channel_min_max(file_idx, x_idx))
            .unwrap_or((0.0, 100.0));
        let (dynamic_y_min, dynamic_y_max) = current_y
            .and_then(|y_idx| self.get_channel_min_max(file_idx, y_idx))
            .unwrap_or((0.0, 100.0));

        // Build channel name lookup
        let channel_names: std::collections::HashMap<usize, String> = sorted_channels
            .iter()
            .map(|(idx, name, _)| (*idx, name.clone()))
            .collect();

        // Track selections for deferred updates
        let mut new_x: Option<usize> = None;
        let mut new_y: Option<usize> = None;
        let mut new_z: Option<usize> = None;
        let mut new_mode: Option<HistogramMode> = None;
        let mut new_custom_grid_cols: Option<usize> = None;
        let mut new_custom_grid_rows: Option<usize> = None;
        let mut new_min_hits: Option<u32> = None;
        let mut new_custom_x: Option<Option<(f64, f64)>> = None;
        let mut new_custom_y: Option<Option<(f64, f64)>> = None;
        let mut new_table_op: Option<TableOperation> = None;
        let mut new_show_compare: Option<bool> = None;
        let mut clear_pasted_table = false;
        let mut new_table_axes: Option<bool> = None;
        let mut new_y_unit_map: Option<AxisUnitMap> = None;
        let mut new_transpose: Option<bool> = None;
        let mut do_paste = false;
        let mut from_tune: Option<crate::tune::TuneTable> = None;
        let mut sample_filter_updates: Vec<(usize, SampleFilter)> = Vec::new();
        let mut sample_filters_to_remove: Vec<usize> = Vec::new();
        let mut new_sample_filter: Option<SampleFilter> = None;
        let mut new_expression_filter = None;

        // Pre-compute scaled font sizes

        // ============================================================================
        // AXES SECTION
        // ============================================================================
        ui.label(egui::RichText::new("📊 Axes").heading().strong());
        ui.add_space(8.0);

        // X Axis
        ui.label(egui::RichText::new(t!("histogram.x_axis")).text_style(egui::TextStyle::Body));
        egui::ComboBox::from_id_salt("histogram_x")
            .selected_text(
                current_x
                    .and_then(|i| channel_names.get(&i).map(|n| n.as_str()))
                    .unwrap_or("Select..."),
            )
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                for (idx, name, _) in &sorted_channels {
                    if ui.selectable_label(current_x == Some(*idx), name).clicked() {
                        new_x = Some(*idx);
                    }
                }
            });

        ui.add_space(8.0);

        // Y Axis
        ui.label(egui::RichText::new(t!("histogram.y_axis")).text_style(egui::TextStyle::Body));
        egui::ComboBox::from_id_salt("histogram_y")
            .selected_text(
                current_y
                    .and_then(|i| channel_names.get(&i).map(|n| n.as_str()))
                    .unwrap_or("Select..."),
            )
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                for (idx, name, _) in &sorted_channels {
                    if ui.selectable_label(current_y == Some(*idx), name).clicked() {
                        new_y = Some(*idx);
                    }
                }
            });

        ui.add_space(8.0);

        // Z Axis (only for Average Z mode)
        let z_enabled = current_mode == HistogramMode::AverageZ;
        ui.add_enabled_ui(z_enabled, |ui| {
            ui.label(
                egui::RichText::new(t!("histogram.z_axis"))
                    .text_style(egui::TextStyle::Body)
                    .color(if z_enabled {
                        self.tokens.ink
                    } else {
                        self.tokens.ink_subtle
                    }),
            );
            egui::ComboBox::from_id_salt("histogram_z")
                .selected_text(
                    current_z
                        .and_then(|i| channel_names.get(&i).map(|n| n.as_str()))
                        .unwrap_or("Select..."),
                )
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    for (idx, name, _) in &sorted_channels {
                        if ui.selectable_label(current_z == Some(*idx), name).clicked() {
                            new_z = Some(*idx);
                        }
                    }
                });
        });

        ui.add_space(16.0);
        ui.separator();
        ui.add_space(16.0);

        // ============================================================================
        // DISPLAY OPTIONS SECTION
        // ============================================================================
        ui.label(egui::RichText::new("⚙ Display").heading().strong());
        ui.add_space(8.0);

        // Mode selector - Pill style
        ui.label(egui::RichText::new(t!("histogram.mode")).heading().strong());
        ui.horizontal(|ui| {
            // Hit Count button
            let is_hit_count = current_mode == HistogramMode::HitCount;
            let hit_fill = if is_hit_count {
                self.tokens.cyan_soft
            } else {
                self.tokens.bg_field
            };
            let hit_text = if is_hit_count {
                self.tokens.cyan
            } else {
                self.tokens.ink_muted
            };
            let hit_stroke = if is_hit_count {
                egui::Stroke::new(1.0, self.tokens.cyan)
            } else {
                egui::Stroke::new(1.0, self.tokens.line_control)
            };

            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(t!("histogram.hit_count"))
                            .text_style(egui::TextStyle::Body)
                            .color(hit_text),
                    )
                    .fill(hit_fill)
                    .stroke(hit_stroke)
                    .corner_radius(egui::CornerRadius::same(radius::RADIUS_SM))
                    .min_size(egui::vec2(80.0, 28.0)),
                )
                .clicked()
            {
                new_mode = Some(HistogramMode::HitCount);
            }

            ui.add_space(4.0);

            // Average Z button
            let is_avg_z = current_mode == HistogramMode::AverageZ;
            let avg_fill = if is_avg_z {
                self.tokens.cyan_soft
            } else {
                self.tokens.bg_field
            };
            let avg_text = if is_avg_z {
                self.tokens.cyan
            } else {
                self.tokens.ink_muted
            };
            let avg_stroke = if is_avg_z {
                egui::Stroke::new(1.0, self.tokens.cyan)
            } else {
                egui::Stroke::new(1.0, self.tokens.line_control)
            };

            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(t!("histogram.average_z"))
                            .text_style(egui::TextStyle::Body)
                            .color(avg_text),
                    )
                    .fill(avg_fill)
                    .stroke(avg_stroke)
                    .corner_radius(egui::CornerRadius::same(radius::RADIUS_SM))
                    .min_size(egui::vec2(80.0, 28.0)),
                )
                .clicked()
            {
                new_mode = Some(HistogramMode::AverageZ);
            }
        });

        ui.add_space(8.0);

        if on_table_axes {
            let (cols, rows) = self.tabs[tab_idx]
                .histogram_state
                .config
                .effective_grid_size();
            ui.label(
                egui::RichText::new(format!(
                    "Cells follow the pasted table's breakpoints ({cols} × {rows})"
                ))
                .color(self.tokens.ink_muted),
            );
        } else {
            // Grid columns
            ui.label(egui::RichText::new("Columns (X bins)").text_style(egui::TextStyle::Body));
            let effective_cols = if current_custom_grid_cols > 0 {
                current_custom_grid_cols
            } else {
                current_grid_size.size()
            };
            let mut cols_value = effective_cols as i32;
            ui.add(
                egui::DragValue::new(&mut cols_value)
                    .range(4..=256)
                    .speed(1.0),
            );
            if cols_value != effective_cols as i32 {
                new_custom_grid_cols = Some(cols_value.clamp(4, 256) as usize);
            }

            ui.add_space(8.0);

            // Grid rows
            ui.label(egui::RichText::new("Rows (Y bins)").text_style(egui::TextStyle::Body));
            let effective_rows = if current_custom_grid_rows > 0 {
                current_custom_grid_rows
            } else {
                current_grid_size.size()
            };
            let mut rows_value = effective_rows as i32;
            ui.add(
                egui::DragValue::new(&mut rows_value)
                    .range(4..=256)
                    .speed(1.0),
            );
            if rows_value != effective_rows as i32 {
                new_custom_grid_rows = Some(rows_value.clamp(4, 256) as usize);
            }
        }

        ui.add_space(8.0);

        // Min hits filter
        ui.label(egui::RichText::new(t!("histogram.min_hits")).text_style(egui::TextStyle::Body));
        let mut min_hits_value = current_min_hits as i32;
        ui.add(
            egui::DragValue::new(&mut min_hits_value)
                .range(0..=1000)
                .speed(1.0),
        );
        if min_hits_value != current_min_hits as i32 {
            new_min_hits = Some(min_hits_value.max(0) as u32);
        }

        ui.add_space(16.0);
        ui.separator();
        ui.add_space(16.0);

        // ============================================================================
        // DATA RANGE SECTION
        // ============================================================================
        ui.label(egui::RichText::new("📏 Data Range").heading().strong());
        ui.add_space(8.0);

        if on_table_axes {
            ui.label(
                egui::RichText::new(
                    "Set by the pasted table: data beyond its outer breakpoints counts toward the \
                     outer cells, as the ECU's lookup clamps there.",
                )
                .color(self.tokens.ink_muted),
            );
        } else {
            // X Range
            ui.label(
                egui::RichText::new(t!("histogram.x_range")).text_style(egui::TextStyle::Body),
            );
            let mut x_auto = current_custom_x.is_none();
            if ui.checkbox(&mut x_auto, t!("histogram.auto")).changed() {
                if x_auto {
                    new_custom_x = Some(None);
                } else {
                    new_custom_x = Some(Some((dynamic_x_min, dynamic_x_max)));
                }
            }
            if !x_auto {
                let (mut x_min, mut x_max) =
                    current_custom_x.unwrap_or((dynamic_x_min, dynamic_x_max));
                ui.horizontal(|ui| {
                    ui.label("Min:");
                    components::number_field(ui, egui::DragValue::new(&mut x_min).speed(1.0));
                    ui.label("Max:");
                    components::number_field(ui, egui::DragValue::new(&mut x_max).speed(1.0));
                });
                if x_max > x_min {
                    new_custom_x = Some(Some((x_min, x_max)));
                }
            }

            ui.add_space(8.0);

            // Y Range
            ui.label(
                egui::RichText::new(t!("histogram.y_range")).text_style(egui::TextStyle::Body),
            );
            let mut y_auto = current_custom_y.is_none();
            if ui.checkbox(&mut y_auto, t!("histogram.auto")).changed() {
                if y_auto {
                    new_custom_y = Some(None);
                } else {
                    new_custom_y = Some(Some((dynamic_y_min, dynamic_y_max)));
                }
            }
            if !y_auto {
                let (mut y_min, mut y_max) =
                    current_custom_y.unwrap_or((dynamic_y_min, dynamic_y_max));
                ui.horizontal(|ui| {
                    ui.label("Min:");
                    components::number_field(ui, egui::DragValue::new(&mut y_min).speed(1.0));
                    ui.label("Max:");
                    components::number_field(ui, egui::DragValue::new(&mut y_max).speed(1.0));
                });
                if y_max > y_min {
                    new_custom_y = Some(Some((y_min, y_max)));
                }
            }
        }

        ui.add_space(16.0);
        ui.separator();
        ui.add_space(16.0);

        // ============================================================================
        // SAMPLE FILTERS SECTION
        // ============================================================================
        let current_sample_filters = self.tabs[tab_idx]
            .histogram_state
            .config
            .sample_filters
            .clone();
        egui::CollapsingHeader::new(
            egui::RichText::new(format!("🔍 {}", t!("histogram.sample_filters"))).heading(),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(4.0);

            if current_sample_filters.is_empty() {
                ui.label(
                    egui::RichText::new(t!("histogram.no_filters"))
                        .text_style(egui::TextStyle::Body)
                        .color(self.tokens.ink_subtle),
                );
            } else {
                for (filter_idx, filter) in current_sample_filters.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut enabled = filter.enabled;
                        if ui.checkbox(&mut enabled, "").changed() {
                            let mut updated_filter = filter.clone();
                            updated_filter.enabled = enabled;
                            sample_filter_updates.push((filter_idx, updated_filter));
                        }

                        ui.label(
                            egui::RichText::new(&filter.channel_name)
                                .text_style(egui::TextStyle::Body)
                                .color(if enabled {
                                    self.tokens.ink
                                } else {
                                    self.tokens.ink_subtle
                                }),
                        );

                        if ui
                            .button(egui::RichText::new("❌").text_style(egui::TextStyle::Body))
                            .on_hover_text(t!("histogram.remove_filter"))
                            .clicked()
                        {
                            sample_filters_to_remove.push(filter_idx);
                        }
                    });

                    // Min/Max on separate row for cleaner layout
                    if filter.enabled {
                        ui.horizontal(|ui| {
                            ui.add_space(20.0);
                            let mut min_val = filter.min_value.unwrap_or(f64::NEG_INFINITY);
                            let mut use_min = filter.min_value.is_some();
                            if ui
                                .checkbox(&mut use_min, t!("histogram.filter_min"))
                                .changed()
                                || (use_min
                                    && ui
                                        .add(
                                            egui::DragValue::new(&mut min_val)
                                                .speed(1.0)
                                                .range(f64::NEG_INFINITY..=f64::INFINITY),
                                        )
                                        .changed())
                            {
                                let mut updated_filter = filter.clone();
                                updated_filter.min_value =
                                    if use_min { Some(min_val) } else { None };
                                sample_filter_updates.push((filter_idx, updated_filter));
                            }
                        });

                        ui.horizontal(|ui| {
                            ui.add_space(20.0);
                            let mut max_val = filter.max_value.unwrap_or(f64::INFINITY);
                            let mut use_max = filter.max_value.is_some();
                            if ui
                                .checkbox(&mut use_max, t!("histogram.filter_max"))
                                .changed()
                                || (use_max
                                    && ui
                                        .add(
                                            egui::DragValue::new(&mut max_val)
                                                .speed(1.0)
                                                .range(f64::NEG_INFINITY..=f64::INFINITY),
                                        )
                                        .changed())
                            {
                                let mut updated_filter = filter.clone();
                                updated_filter.max_value =
                                    if use_max { Some(max_val) } else { None };
                                sample_filter_updates.push((filter_idx, updated_filter));
                            }
                        });
                    }

                    ui.add_space(4.0);
                }
            }

            ui.add_space(8.0);

            // Add filter
            ui.label(
                egui::RichText::new(t!("histogram.add_filter")).text_style(egui::TextStyle::Body),
            );
            egui::ComboBox::from_id_salt("add_sample_filter")
                .selected_text(t!("histogram.filter_channel"))
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    for (idx, name, _) in &sorted_channels {
                        if ui.selectable_label(false, name).clicked() {
                            new_sample_filter = Some(SampleFilter::new(*idx, name.clone()));
                        }
                    }
                });

            ui.add_space(8.0);
            let mut expression = self.tabs[tab_idx]
                .histogram_state
                .config
                .expression_filter
                .clone();
            if crate::ui::expression_filter::editor(
                ui,
                "histogram",
                &mut expression,
                &self.files[file_idx],
            ) {
                new_expression_filter = Some(expression);
            }
        });

        ui.add_space(16.0);
        ui.separator();
        ui.add_space(16.0);

        // ============================================================================
        // TABLE OPERATIONS SECTION
        // ============================================================================
        ui.label(
            egui::RichText::new("📋 Table Operations")
                .heading()
                .strong(),
        );
        ui.add_space(8.0);

        let has_grid = {
            let config = &self.tabs[tab_idx].histogram_state.config;
            config.x_channel.is_some() && config.y_channel.is_some()
        };
        // Copy/Paste buttons; wrapped, so a large font cannot widen the side panel
        ui.horizontal_wrapped(|ui| {
            let copy_button = egui::Button::new(
                egui::RichText::new(format!("📋 {}", t!("histogram.copy")))
                    .text_style(egui::TextStyle::Body),
            )
            .fill(self.tokens.bg_raised)
            .stroke(egui::Stroke::new(1.0, self.tokens.line))
            .corner_radius(4);

            // Nothing to copy until both axes are set
            if ui
                .add_enabled(has_grid, copy_button)
                .on_disabled_hover_text(t!("histogram.copy_needs_axes"))
                .clicked()
            {
                self.copy_histogram(tab_idx, false);
            }

            ui.add_space(6.0);

            let paste_button = egui::Button::new(
                egui::RichText::new(format!("📥 {}", t!("histogram.paste")))
                    .text_style(egui::TextStyle::Body),
            )
            .fill(self.tokens.bg_raised)
            .stroke(egui::Stroke::new(1.0, self.tokens.line))
            .corner_radius(4);

            if ui.add(paste_button).clicked() {
                do_paste = true;
            }

            let tune = self
                .files
                .get(self.tabs[tab_idx].file_index)
                .and_then(|f| f.tune())
                .map(|t| t.as_ref());
            from_tune = crate::ui::tune::from_tune_menu(
                ui,
                tune,
                &[
                    crate::tune::TableKind::Fuel,
                    crate::tune::TableKind::Target,
                    crate::tune::TableKind::Ignition,
                ],
                |_| None,
            );
        });

        if let Some(notice) = &self.tabs[tab_idx].histogram_state.paste_notice {
            ui.add_space(6.0);
            // "Pick X and Y" is the next step only until both are picked
            let config = &self.tabs[tab_idx].histogram_state.config;
            let picked = config.x_channel.is_some() && config.y_channel.is_some();
            if picked && notice.rest == t!("histogram.paste_pick_axes") {
                let mut done = notice.clone();
                done.rest.clear();
                paste_notice(ui, &done);
            } else {
                paste_notice(ui, notice);
            }
        }

        // Comparison controls (shown when table is pasted)
        if has_pasted_table {
            ui.add_space(12.0);

            let mut table_axes = current_table_axes;
            if ui
                .checkbox(&mut table_axes, "Bin on the table's breakpoints")
                .on_hover_text(
                    "One cell per breakpoint, centred on it, so the result lines up with the \
                     table. Off: a uniform grid that the table is resampled onto.",
                )
                .changed()
            {
                new_table_axes = Some(table_axes);
            }
            if current_table_axes {
                let mut transpose = current_transpose;
                if ui
                    .checkbox(&mut transpose, "Swap axes (load across the top)")
                    .changed()
                {
                    new_transpose = Some(transpose);
                }
                ui.label(egui::RichText::new("Load axis unit").text_style(egui::TextStyle::Body));
                egui::ComboBox::from_id_salt("histogram_y_unit_map")
                    .selected_text(current_y_unit_map.label())
                    .show_ui(ui, |ui| {
                        for map in AxisUnitMap::ALL {
                            if ui
                                .selectable_label(map == current_y_unit_map, map.label())
                                .clicked()
                            {
                                new_y_unit_map = Some(map);
                            }
                        }
                    });
                if let Some(Err(e)) = &table_axes_state {
                    components::notice(ui, components::Status::Danger, "Table axes", e);
                }
                if let Some((x_frac, _)) = pasted_outside
                    && x_frac > 0.3
                {
                    components::notice(
                        ui,
                        components::Status::Warning,
                        "Axis mismatch",
                        &format!(
                            "{:.0} % of the log is outside the table's column axis. Check the \
                             channel on X and that the axis was copied without digit grouping.",
                            x_frac * 100.0
                        ),
                    );
                }
                if let Some((_, frac)) = pasted_outside
                    && frac > 0.3
                {
                    components::notice(
                        ui,
                        components::Status::Warning,
                        "Load axis mismatch",
                        &format!(
                            "{:.0} % of the log is outside the table's load axis. Check the load \
                             axis unit (gauge or absolute) and that the right channel is on Y.",
                            frac * 100.0
                        ),
                    );
                }
            }

            ui.label(
                egui::RichText::new(t!("histogram.operation"))
                    .heading()
                    .strong(),
            );
            ui.horizontal(|ui| {
                // Add button
                let is_selected = current_table_op == TableOperation::Add;
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("+")
                                .text_style(egui::TextStyle::Body)
                                .color(if is_selected {
                                    self.tokens.cyan
                                } else {
                                    self.tokens.ink_muted
                                }),
                        )
                        .fill(if is_selected {
                            self.tokens.cyan_soft
                        } else {
                            self.tokens.bg_field
                        })
                        .stroke(if is_selected {
                            egui::Stroke::new(1.0, self.tokens.cyan)
                        } else {
                            egui::Stroke::new(1.0, self.tokens.line_control)
                        })
                        .corner_radius(egui::CornerRadius::same(radius::RADIUS_SM))
                        .min_size(egui::vec2(40.0, 28.0)),
                    )
                    .clicked()
                {
                    new_table_op = Some(TableOperation::Add);
                }

                ui.add_space(4.0);

                // Subtract button
                let is_selected = current_table_op == TableOperation::Subtract;
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("−")
                                .text_style(egui::TextStyle::Body)
                                .color(if is_selected {
                                    self.tokens.cyan
                                } else {
                                    self.tokens.ink_muted
                                }),
                        )
                        .fill(if is_selected {
                            self.tokens.cyan_soft
                        } else {
                            self.tokens.bg_field
                        })
                        .stroke(if is_selected {
                            egui::Stroke::new(1.0, self.tokens.cyan)
                        } else {
                            egui::Stroke::new(1.0, self.tokens.line_control)
                        })
                        .corner_radius(egui::CornerRadius::same(radius::RADIUS_SM))
                        .min_size(egui::vec2(40.0, 28.0)),
                    )
                    .clicked()
                {
                    new_table_op = Some(TableOperation::Subtract);
                }

                ui.add_space(4.0);

                // Multiply button
                let is_selected = current_table_op == TableOperation::Multiply;
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("×")
                                .text_style(egui::TextStyle::Body)
                                .color(if is_selected {
                                    self.tokens.cyan
                                } else {
                                    self.tokens.ink_muted
                                }),
                        )
                        .fill(if is_selected {
                            self.tokens.cyan_soft
                        } else {
                            self.tokens.bg_field
                        })
                        .stroke(if is_selected {
                            egui::Stroke::new(1.0, self.tokens.cyan)
                        } else {
                            egui::Stroke::new(1.0, self.tokens.line_control)
                        })
                        .corner_radius(egui::CornerRadius::same(radius::RADIUS_SM))
                        .min_size(egui::vec2(40.0, 28.0)),
                    )
                    .clicked()
                {
                    new_table_op = Some(TableOperation::Multiply);
                }

                ui.add_space(4.0);

                // Divide button
                let is_selected = current_table_op == TableOperation::Divide;
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("÷")
                                .text_style(egui::TextStyle::Body)
                                .color(if is_selected {
                                    self.tokens.cyan
                                } else {
                                    self.tokens.ink_muted
                                }),
                        )
                        .fill(if is_selected {
                            self.tokens.cyan_soft
                        } else {
                            self.tokens.bg_field
                        })
                        .stroke(if is_selected {
                            egui::Stroke::new(1.0, self.tokens.cyan)
                        } else {
                            egui::Stroke::new(1.0, self.tokens.line_control)
                        })
                        .corner_radius(egui::CornerRadius::same(radius::RADIUS_SM))
                        .min_size(egui::vec2(40.0, 28.0)),
                    )
                    .clicked()
                {
                    new_table_op = Some(TableOperation::Divide);
                }
            });

            ui.add_space(8.0);

            let mut show_compare = current_show_compare;
            if ui
                .checkbox(&mut show_compare, t!("histogram.compare"))
                .changed()
            {
                new_show_compare = Some(show_compare);
            }

            ui.add_space(8.0);

            ui.horizontal(|ui| {
                let clear_button = egui::Button::new(
                    egui::RichText::new(format!("❌ {}", t!("histogram.clear")))
                        .text_style(egui::TextStyle::Body),
                )
                .fill(self.tokens.bg_raised)
                .stroke(egui::Stroke::new(1.0, self.tokens.line))
                .corner_radius(4);

                if ui.add(clear_button).clicked() {
                    clear_pasted_table = true;
                }

                ui.add_space(6.0);

                let copy_result_button = egui::Button::new(
                    egui::RichText::new(format!("📋 {}", t!("histogram.copy_result")))
                        .text_style(egui::TextStyle::Body),
                )
                .fill(self.tokens.bg_raised)
                .stroke(egui::Stroke::new(1.0, self.tokens.line))
                .corner_radius(4);

                if ui
                    .add_enabled(has_grid, copy_result_button)
                    .on_disabled_hover_text(t!("histogram.copy_needs_axes"))
                    .clicked()
                {
                    self.copy_histogram(tab_idx, true);
                }
            });
        }
        let config = &mut self.tabs[tab_idx].histogram_state.config;
        if let Some(x) = new_x {
            config.x_channel = Some(x);
            config.selected_cell = None; // Clear selection on axis change
        }
        if let Some(y) = new_y {
            config.y_channel = Some(y);
            config.selected_cell = None;
        }
        let resuggest = new_y.is_some() || new_transpose.is_some();
        if let Some(z) = new_z {
            config.z_channel = Some(z);
            config.selected_cell = None;
        }
        if let Some(mode) = new_mode {
            config.mode = mode;
            config.selected_cell = None;
        }
        if let Some(cols) = new_custom_grid_cols {
            config.custom_grid_columns = cols;
            config.selected_cell = None;
        }
        if let Some(rows) = new_custom_grid_rows {
            config.custom_grid_rows = rows;
            config.selected_cell = None;
        }
        if let Some(min_hits) = new_min_hits {
            config.min_hits_filter = min_hits;
        }
        if let Some(range) = new_custom_x {
            config.custom_x_range = range;
            config.selected_cell = None;
        }
        if let Some(range) = new_custom_y {
            config.custom_y_range = range;
            config.selected_cell = None;
        }
        if let Some(op) = new_table_op {
            config.table_operation = op;
        }
        if let Some(show) = new_show_compare {
            config.show_comparison_view = show;
        }
        if let Some(on) = new_table_axes {
            config.table_axes = on;
            config.selected_cell = None;
        }
        if let Some(map) = new_y_unit_map {
            config.y_unit_map = map;
            config.selected_cell = None;
        }
        if let Some(t) = new_transpose
            && let Some(pasted) = config.pasted_table.as_mut()
        {
            pasted.grid.transpose = t;
            config.selected_cell = None;
        }
        if clear_pasted_table {
            config.pasted_table = None;
            config.show_comparison_view = false;
        }
        if clear_pasted_table {
            self.tabs[tab_idx].histogram_state.paste_notice = None;
        }
        let config = &mut self.tabs[tab_idx].histogram_state.config;

        // Apply sample filter updates
        for (idx, updated_filter) in sample_filter_updates {
            if idx < config.sample_filters.len() {
                config.sample_filters[idx] = updated_filter;
            }
        }

        // Remove filters (in reverse order to preserve indices)
        for idx in sample_filters_to_remove.iter().rev() {
            if *idx < config.sample_filters.len() {
                config.sample_filters.remove(*idx);
            }
        }

        // Add new filter
        if let Some(filter) = new_sample_filter {
            config.sample_filters.push(filter);
        }
        if let Some(filter) = new_expression_filter {
            config.expression_filter = filter;
            config.selected_cell = None;
        }

        if resuggest {
            self.resuggest_y_unit_map(tab_idx);
        }

        // Handle paste after all config updates are done
        if let Some(table) = from_tune {
            self.histogram_table_from_tune(tab_idx, &table);
        } else if do_paste {
            self.paste_table_from_clipboard(tab_idx);
        }
    }

    /// Render the histogram grid with current position indicator
    fn render_histogram_grid(&mut self, ui: &mut egui::Ui) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };

        let config = &self.tabs[tab_idx].histogram_state.config;
        let file_idx = self.tabs[tab_idx].file_index;
        let mode = config.mode;
        let min_hits_filter = config.min_hits_filter;
        let show_comparison = config.show_comparison_view && config.pasted_table.is_some();
        let pasted_table = config.pasted_table.clone();
        let table_operation = config.table_operation;

        // Pre-compute scaled font sizes for use in closures
        let font_10 = self.scaled_font(10.0);
        let font_12 = self.scaled_font(12.0);
        let font_13 = self.scaled_font(13.0);
        let font_16 = self.scaled_font(16.0);

        // Check valid axis selections
        let (x_idx, y_idx) = match (config.x_channel, config.y_channel) {
            (Some(x), Some(y)) => (x, y),
            _ => {
                let available = ui.available_size();
                let (rect, _) = ui.allocate_exact_size(available, egui::Sense::hover());
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Select X and Y axes",
                    egui::FontId::proportional(font_16),
                    self.tokens.ink_subtle,
                );
                return;
            }
        };

        // Check Z axis for AverageZ mode
        let z_idx = if mode == HistogramMode::AverageZ {
            match config.z_channel {
                Some(z) => Some(z),
                None => {
                    let available = ui.available_size();
                    let (rect, _) = ui.allocate_exact_size(available, egui::Sense::hover());
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Select Z axis for Average mode",
                        egui::FontId::proportional(font_16),
                        self.tokens.ink_subtle,
                    );
                    return;
                }
            }
        } else {
            None
        };

        if file_idx >= self.files.len() {
            return;
        }

        // The binned grid is cached: an idle frame does no per-sample work.
        let key = HistogramCacheKey::new(
            file_idx,
            x_idx,
            y_idx,
            z_idx,
            self.tabs[tab_idx]
                .histogram_state
                .config
                .effective_grid_size(),
            &self.tabs[tab_idx].histogram_state.config,
        );
        let bins = match self.histogram_grid_cache.get(&key) {
            Some(bins) => Arc::clone(bins),
            None => {
                let binned = match self.histogram_bins(tab_idx) {
                    Ok(b) => b,
                    Err(e) => {
                        let available = ui.available_size();
                        let (rect, _) = ui.allocate_exact_size(available, egui::Sense::hover());
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            e,
                            egui::FontId::proportional(font_16),
                            self.tokens.ink_subtle,
                        );
                        return;
                    }
                };
                let bins = Arc::new(binned);
                if self.histogram_grid_cache.len() >= HISTOGRAM_CACHE_MAX_ENTRIES {
                    self.histogram_grid_cache.clear();
                }
                self.histogram_grid_cache.insert(key, Arc::clone(&bins));
                bins
            }
        };
        let HistogramBins {
            ref x_axis,
            ref y_axis,
            ref hit_counts,
            ref z_sums,
            ref z_sum_sq,
            ref z_mins,
            ref z_maxs,
            ..
        } = *bins;

        // X and Y at the cursor record, read once instead of holding the columns
        let cursor_xy = self.get_cursor_record().and_then(|r| {
            let x = *self.get_channel_data_ref(file_idx, x_idx).get(r)?;
            let y = *self.get_channel_data_ref(file_idx, y_idx).get(r)?;
            Some((x, y))
        });

        let (grid_cols, grid_rows) = (x_axis.n(), y_axis.n());

        // Calculate cell values and find min/max for color scaling
        let cell_values = bins.cell_values(mode);
        let mut min_value: f64 = f64::INFINITY;
        let mut max_value: f64 = f64::NEG_INFINITY;
        for v in cell_values.iter().flatten().flatten() {
            min_value = min_value.min(*v);
            max_value = max_value.max(*v);
        }

        // Handle case where all values are the same
        let value_range = if (max_value - min_value).abs() < f64::EPSILON {
            1.0
        } else {
            max_value - min_value
        };

        // Comparison view: show Histogram, Pasted Table, and Result side-by-side
        if show_comparison && let Some(ref pasted) = pasted_table {
            // On breakpoint axes the table already is the grid; otherwise resample it.
            let resampled = if x_axis.is_breakpoints() {
                pasted.grid.ascending_grid()
            } else {
                Self::resample_table(&pasted.grid.ascending_grid(), grid_cols, grid_rows)
            };
            let pasted_values: Vec<Vec<Option<f64>>> = resampled
                .iter()
                .map(|row| row.iter().map(|&v| Some(v)).collect())
                .collect();

            // The same result *Copy result* writes (cells under the minimum hits have none).
            let result_values = self.histogram_result(tab_idx, &bins).unwrap_or_else(|| {
                Self::apply_table_operation(&cell_values, &resampled, table_operation)
            });

            // Find min/max for pasted and result
            let mut pasted_min = f64::INFINITY;
            let mut pasted_max = f64::NEG_INFINITY;
            for row in &resampled {
                for &v in row {
                    pasted_min = pasted_min.min(v);
                    pasted_max = pasted_max.max(v);
                }
            }

            let mut result_min = f64::INFINITY;
            let mut result_max = f64::NEG_INFINITY;
            for row in &result_values {
                for val in row.iter().flatten() {
                    result_min = result_min.min(*val);
                    result_max = result_max.max(*val);
                }
            }

            // Allocate space for comparison view
            let available = ui.available_size();
            let chart_height = (available.y - LEGEND_HEIGHT - 40.0).max(200.0);
            let panel_width = (available.x - 20.0) / 3.0;

            let (full_rect, _response) = ui.allocate_exact_size(
                egui::vec2(available.x, chart_height + 30.0),
                egui::Sense::hover(),
            );

            let painter = ui.painter_at(full_rect);

            // Draw three panels
            let panel1_rect = egui::Rect::from_min_size(
                full_rect.min,
                egui::vec2(panel_width, chart_height + 30.0),
            );
            let panel2_rect = egui::Rect::from_min_size(
                egui::pos2(full_rect.left() + panel_width + 10.0, full_rect.top()),
                egui::vec2(panel_width, chart_height + 30.0),
            );
            let panel3_rect = egui::Rect::from_min_size(
                egui::pos2(
                    full_rect.left() + 2.0 * (panel_width + 10.0),
                    full_rect.top(),
                ),
                egui::vec2(panel_width, chart_height + 30.0),
            );

            // Render the three panels
            Self::render_mini_heat_map(
                &painter,
                panel1_rect,
                &cell_values,
                min_value,
                max_value,
                &t!("histogram.comparison_histogram"),
                font_13,
                Some(hit_counts),
                min_hits_filter,
            );

            Self::render_mini_heat_map(
                &painter,
                panel2_rect,
                &pasted_values,
                pasted_min,
                pasted_max,
                &t!("histogram.comparison_pasted"),
                font_13,
                None,
                0,
            );

            let op_symbol = match table_operation {
                TableOperation::Add => "+",
                TableOperation::Subtract => "−",
                TableOperation::Multiply => "×",
                TableOperation::Divide => "÷",
            };
            Self::render_mini_heat_map(
                &painter,
                panel3_rect,
                &result_values,
                result_min,
                result_max,
                &format!("{} ({})", t!("histogram.comparison_result"), op_symbol),
                font_13,
                None,
                0,
            );

            // Render legend with comparison info
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {:.1} to {:.1}",
                        t!("histogram.comparison_histogram"),
                        min_value,
                        max_value
                    ))
                    .small()
                    .color(self.tokens.ink),
                );
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {:.1} to {:.1}",
                        t!("histogram.comparison_pasted"),
                        pasted_min,
                        pasted_max
                    ))
                    .small()
                    .color(self.tokens.ink),
                );
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {:.1} to {:.1}",
                        t!("histogram.comparison_result"),
                        result_min,
                        result_max
                    ))
                    .small()
                    .color(self.tokens.ink),
                );
            });

            return;
        }

        // Allocate space for the grid
        let available = ui.available_size();
        let chart_size = egui::vec2(available.x, (available.y - LEGEND_HEIGHT).max(200.0));
        let (full_rect, response) = ui.allocate_exact_size(chart_size, egui::Sense::click());

        // Create inner plot rect with margins
        let plot_rect = egui::Rect::from_min_max(
            egui::pos2(
                full_rect.left() + AXIS_LABEL_MARGIN_LEFT,
                full_rect.top() + AXIS_LABEL_MARGIN_TOP,
            ),
            egui::pos2(
                full_rect.right() - AXIS_LABEL_MARGIN_RIGHT,
                full_rect.bottom() - AXIS_LABEL_MARGIN_BOTTOM,
            ),
        );

        let t = self.tokens;
        let painter = ui.painter_at(full_rect);
        painter.rect_filled(plot_rect, 0.0, t.plot_bg);

        let cell_width = plot_rect.width() / grid_cols as f32;
        let cell_height = plot_rect.height() / grid_rows as f32;

        // Get selected cell for highlighting
        let selected_cell = self.tabs[tab_idx]
            .histogram_state
            .config
            .selected_cell
            .clone();

        // Cell value font: mono, smaller as the grid gets denser
        let max_dim = grid_cols.max(grid_rows);
        let base_font_size = if max_dim <= 16 {
            11.0
        } else if max_dim <= 32 {
            9.0
        } else {
            7.0
        };
        let cell_font = egui::FontId::monospace(self.scaled_font(base_font_size));

        // Small cells: one empty-ground fill for the whole grid instead of a shape per empty
        // cell (a sparse 256² grid would otherwise add ~65k shapes every frame).
        let small_cells =
            cell_width < heatmap::MIN_HATCH_CELL || cell_height < heatmap::MIN_HATCH_CELL;
        if small_cells {
            painter.rect_filled(plot_rect, 0.0, t.cell_empty);
        }

        // Draw grid cells with values
        for y_bin in 0..grid_rows {
            for x_bin in 0..grid_cols {
                let cell_x = plot_rect.left() + x_bin as f32 * cell_width;
                let cell_y = plot_rect.bottom() - (y_bin + 1) as f32 * cell_height;
                let cell_rect = egui::Rect::from_min_size(
                    egui::pos2(cell_x, cell_y),
                    egui::vec2(cell_width, cell_height),
                );

                let hits = hit_counts[y_bin][x_bin];
                let rect = cell_rect.shrink(1.0);

                // Cells below the minimum-hits threshold read as empty, like cells with no data
                let value = cell_values[y_bin][x_bin]
                    .filter(|_| !(min_hits_filter > 0 && hits < min_hits_filter));
                let Some(value) = value else {
                    if !small_cells {
                        heatmap::empty_cell(&painter, rect, &t);
                    }
                    continue;
                };
                let normalized = if mode == HistogramMode::HitCount && max_value > 1.0 {
                    (value.ln() / max_value.ln()).clamp(0.0, 1.0)
                } else {
                    ((value - min_value) / value_range).clamp(0.0, 1.0)
                };
                // Value text only where the cell is large enough to hold it
                let label = (cell_width > 25.0 && cell_height > 18.0).then(|| {
                    if mode == HistogramMode::HitCount {
                        format!("{}", hits)
                    } else {
                        format!("{:.1}", value)
                    }
                });
                heatmap::cell(
                    &painter,
                    rect,
                    &t,
                    MapKind::Sequential,
                    normalized as f32,
                    label.as_deref(),
                    &cell_font,
                );
            }
        }

        // Get channel names for axis labels (handles computed channels)
        let x_channel_name = self.get_channel_name(file_idx, x_idx);
        let y_channel_name = self.get_channel_name(file_idx, y_idx);

        // Draw axis labels: values in mono `plot_axis`, titles in `ink_muted`
        let text_color = t.plot_axis;
        let axis_title_color = t.ink_muted;

        // Y axis value labels (every breakpoint that fits, on a breakpoint axis)
        let y_ticks = y_axis.ticks();
        let y_step = tick_step(y_ticks.len(), plot_rect.height(), font_10 * 1.4);
        for (t, label) in y_ticks.iter().step_by(y_step) {
            let y_pos = plot_rect.bottom() - t * plot_rect.height();
            painter.text(
                egui::pos2(plot_rect.left() - 8.0, y_pos),
                egui::Align2::RIGHT_CENTER,
                label,
                egui::FontId::monospace(font_10),
                text_color,
            );
        }

        // Y axis title (wrapped vertically on word boundaries)
        let y_title_x = full_rect.left() + 12.0;
        let y_title_center_y = plot_rect.center().y;

        // Wrap long names on word boundaries for vertical display
        let y_title_display = if y_channel_name.len() > MAX_AXIS_LABEL_LENGTH {
            // Try to wrap on spaces, showing up to 2 lines
            let words: Vec<&str> = y_channel_name.split_whitespace().collect();
            let mut lines = Vec::new();
            let mut current_line = String::new();

            for word in words {
                if current_line.is_empty() {
                    current_line = word.to_string();
                } else if current_line.len() + 1 + word.len() <= MAX_AXIS_LABEL_LENGTH {
                    current_line.push(' ');
                    current_line.push_str(word);
                } else {
                    lines.push(current_line);
                    current_line = word.to_string();
                    if lines.len() >= 2 {
                        // Truncate if more than 2 lines
                        current_line = truncate_label(&current_line, MAX_AXIS_LABEL_LENGTH);
                        break;
                    }
                }
            }
            if !current_line.is_empty() {
                lines.push(current_line);
            }
            lines.join("\n")
        } else {
            y_channel_name.clone()
        };

        // Calculate text height for multi-line labels
        let line_count = y_title_display.lines().count() as f32;
        let line_height = font_13 * 1.2;
        let total_height = line_count * line_height;
        let y_start = y_title_center_y - total_height / 2.0 + line_height / 2.0;

        // Draw each line centered
        let mut combined_rect: Option<egui::Rect> = None;
        for (i, line) in y_title_display.lines().enumerate() {
            let line_y = y_start + i as f32 * line_height;
            let rect = painter.text(
                egui::pos2(y_title_x, line_y),
                egui::Align2::CENTER_CENTER,
                line,
                egui::FontId::proportional(font_13),
                axis_title_color,
            );
            combined_rect = Some(combined_rect.map_or(rect, |r| r.union(rect)));
        }

        // Show full name as tooltip if wrapped or truncated
        if (y_title_display != y_channel_name || y_title_display.contains('\n'))
            && let Some(rect) = combined_rect
        {
            let y_title_response = ui.interact(
                rect,
                ui.scope_id().with("y_title_tooltip"),
                egui::Sense::hover(),
            );
            y_title_response.on_hover_text(&y_channel_name);
        }

        // X axis value labels
        let x_ticks = x_axis.ticks();
        let x_step = tick_step(x_ticks.len(), plot_rect.width(), font_10 * 4.0);
        for (t, label) in x_ticks.iter().step_by(x_step) {
            let x_pos = plot_rect.left() + t * plot_rect.width();
            painter.text(
                egui::pos2(x_pos, plot_rect.bottom() + 5.0),
                egui::Align2::CENTER_TOP,
                label,
                egui::FontId::monospace(font_10),
                text_color,
            );
        }

        // X axis title (truncate long names for consistency)
        let x_title_x = plot_rect.center().x;
        let x_title_y = full_rect.bottom() - 8.0;
        let x_title_truncated = truncate_label(&x_channel_name, MAX_AXIS_LABEL_LENGTH);
        let x_title_rect = painter.text(
            egui::pos2(x_title_x, x_title_y),
            egui::Align2::CENTER_CENTER,
            &x_title_truncated,
            egui::FontId::proportional(font_13),
            axis_title_color,
        );
        // Show full name as tooltip if truncated
        if x_title_truncated != x_channel_name {
            let x_title_response = ui.interact(
                x_title_rect,
                ui.scope_id().with("x_title_tooltip"),
                egui::Sense::hover(),
            );
            x_title_response.on_hover_text(&x_channel_name);
        }

        // Draw selected cell highlight
        if let Some(ref sel) = selected_cell
            && sel.x_bin < grid_cols
            && sel.y_bin < grid_rows
        {
            let sel_x = plot_rect.left() + sel.x_bin as f32 * cell_width;
            let sel_y = plot_rect.bottom() - (sel.y_bin + 1) as f32 * cell_height;
            let sel_rect = egui::Rect::from_min_size(
                egui::pos2(sel_x, sel_y),
                egui::vec2(cell_width, cell_height),
            );
            heatmap::selected_ring(&painter, sel_rect.shrink(1.0), &t);
        }

        // Draw current position indicator (cursor time)
        if let Some((cursor_x, cursor_y)) = cursor_xy
            && let (Some(rel_x), Some(rel_y)) = (x_axis.frac(cursor_x), y_axis.frac(cursor_y))
        {
            let pos_x = plot_rect.left() + rel_x * plot_rect.width();
            let pos_y = plot_rect.bottom() - rel_y * plot_rect.height();

            // Draw grey crosshairs tracking the cursor position
            painter.line_segment(
                [
                    egui::pos2(pos_x, plot_rect.top()),
                    egui::pos2(pos_x, plot_rect.bottom()),
                ],
                egui::Stroke::new(1.0, t.plot_grid_major),
            );
            painter.line_segment(
                [
                    egui::pos2(plot_rect.left(), pos_y),
                    egui::pos2(plot_rect.right(), pos_y),
                ],
                egui::Stroke::new(1.0, t.plot_grid_major),
            );

            // Highlight the cell containing the cursor
            let cell_x_bin = calculate_bin(rel_x, grid_cols);
            let cell_y_bin = calculate_bin(rel_y, grid_rows);

            let highlight_x = plot_rect.left() + cell_x_bin as f32 * cell_width;
            let highlight_y = plot_rect.bottom() - (cell_y_bin + 1) as f32 * cell_height;

            let highlight_rect = egui::Rect::from_min_size(
                egui::pos2(highlight_x, highlight_y),
                egui::vec2(cell_width, cell_height),
            );
            painter.rect_stroke(
                highlight_rect.shrink(1.0),
                egui::CornerRadius::same(2),
                egui::Stroke::new(1.0, t.ink),
                egui::StrokeKind::Inside,
            );

            // Draw circle at exact position
            // Current position: a plot_cursor dot with a bg_void ring
            painter.circle(
                egui::pos2(pos_x, pos_y),
                5.0,
                t.plot_cursor,
                egui::Stroke::new(2.0, t.bg_void),
            );
        }

        // Handle hover tooltip
        if let Some(pos) = response.hover_pos()
            && plot_rect.contains(pos)
        {
            let rel_x = (pos.x - plot_rect.left()) / plot_rect.width();
            let rel_y = 1.0 - (pos.y - plot_rect.top()) / plot_rect.height();

            if (0.0..=1.0).contains(&rel_x) && (0.0..=1.0).contains(&rel_y) {
                let x_val = x_axis.value_at(rel_x as f64);
                let y_val = y_axis.value_at(rel_y as f64);

                let x_bin = calculate_bin(rel_x, grid_cols);
                let y_bin = calculate_bin(rel_y, grid_rows);

                let hits = hit_counts[y_bin][x_bin];
                let cell_value = cell_values[y_bin][x_bin];

                // Truncate channel names for tooltip display
                let x_label = truncate_label(&x_channel_name, 10);
                let y_label = truncate_label(&y_channel_name, 10);

                let tooltip_text = match mode {
                    HistogramMode::HitCount => {
                        format!(
                            "{}: {:.1}\n{}: {:.1}\nHits: {}",
                            x_label, x_val, y_label, y_val, hits
                        )
                    }
                    HistogramMode::AverageZ => {
                        let avg = cell_value
                            .map(|v| format!("{:.2}", v))
                            .unwrap_or("-".to_string());
                        format!(
                            "{}: {:.1}\n{}: {:.1}\nAvg: {}\nHits: {}",
                            x_label, x_val, y_label, y_val, avg, hits
                        )
                    }
                };

                // Draw hover crosshairs
                let hover_x = plot_rect.left() + rel_x * plot_rect.width();
                let hover_y = plot_rect.top() + (1.0 - rel_y) * plot_rect.height();
                let crosshair_color = t.ink_subtle;

                painter.line_segment(
                    [
                        egui::pos2(hover_x, plot_rect.top()),
                        egui::pos2(hover_x, plot_rect.bottom()),
                    ],
                    egui::Stroke::new(1.0, crosshair_color),
                );
                painter.line_segment(
                    [
                        egui::pos2(plot_rect.left(), hover_y),
                        egui::pos2(plot_rect.right(), hover_y),
                    ],
                    egui::Stroke::new(1.0, crosshair_color),
                );

                painter.text(
                    egui::pos2(plot_rect.right() - 10.0, plot_rect.top() + 15.0),
                    egui::Align2::RIGHT_TOP,
                    tooltip_text,
                    egui::FontId::monospace(font_12),
                    t.ink,
                );
            }
        }

        // Handle click to select cell
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
            && plot_rect.contains(pos)
        {
            let rel_x = (pos.x - plot_rect.left()) / plot_rect.width();
            let rel_y = 1.0 - (pos.y - plot_rect.top()) / plot_rect.height();

            if (0.0..=1.0).contains(&rel_x) && (0.0..=1.0).contains(&rel_y) {
                let x_bin = calculate_bin(rel_x, grid_cols);
                let y_bin = calculate_bin(rel_y, grid_rows);

                let hits = hit_counts[y_bin][x_bin];

                // Calculate cell value ranges
                let (cell_x_min, cell_x_max) = x_axis.cell_range(x_bin);
                let (cell_y_min, cell_y_max) = y_axis.cell_range(y_bin);

                // Calculate statistics
                let mean = if hits > 0 {
                    z_sums[y_bin][x_bin] / hits as f64
                } else {
                    0.0
                };

                let variance = if hits > 1 {
                    let n = hits as f64;
                    (z_sum_sq[y_bin][x_bin] - (z_sums[y_bin][x_bin].powi(2) / n)) / (n - 1.0)
                } else {
                    0.0
                };

                let std_dev = variance.sqrt();
                let cell_weight = z_sums[y_bin][x_bin];

                let minimum = if hits > 0 && z_mins[y_bin][x_bin] != f64::INFINITY {
                    z_mins[y_bin][x_bin]
                } else {
                    0.0
                };

                let maximum = if hits > 0 && z_maxs[y_bin][x_bin] != f64::NEG_INFINITY {
                    z_maxs[y_bin][x_bin]
                } else {
                    0.0
                };

                let selected = SelectedHistogramCell {
                    x_bin,
                    y_bin,
                    x_range: (cell_x_min, cell_x_max),
                    y_range: (cell_y_min, cell_y_max),
                    hit_count: hits,
                    cell_weight,
                    variance,
                    std_dev,
                    minimum,
                    mean,
                    maximum,
                };

                self.tabs[tab_idx].histogram_state.config.selected_cell = Some(selected);
            }
        }

        // Render legend with selected cell info
        ui.add_space(8.0);
        let selected_cell = self.tabs[tab_idx]
            .histogram_state
            .config
            .selected_cell
            .as_ref();
        self.render_histogram_legend(ui, min_value, max_value, mode, selected_cell);
    }

    /// Render the legend with color scale and cell statistics
    fn render_histogram_legend(
        &self,
        ui: &mut egui::Ui,
        min_value: f64,
        max_value: f64,
        mode: HistogramMode,
        selected_cell: Option<&SelectedHistogramCell>,
    ) {
        ui.horizontal(|ui| {
            ui.add_space(4.0);

            // ColorScale with the real min / max
            ui.vertical(|ui| {
                let (title, min_label, max_label) = match mode {
                    HistogramMode::HitCount => (
                        t!("histogram.scale_hits"),
                        "0".to_string(),
                        format!("{:.0}", max_value),
                    ),
                    HistogramMode::AverageZ => (
                        t!("histogram.scale_average"),
                        format!("{:.1}", min_value),
                        format!("{:.1}", max_value),
                    ),
                };
                heatmap::color_scale(
                    ui,
                    MapKind::Sequential,
                    &title,
                    &min_label,
                    &max_label,
                    false,
                );
            });

            ui.add_space(16.0);

            // Cell statistics panel (only shown when a cell is selected)
            if let Some(cell) = selected_cell {
                egui::Frame::NONE
                    .fill(self.tokens.bg_raised)
                    .corner_radius(4)
                    .inner_margin(8.0)
                    .stroke(egui::Stroke::new(1.0, self.tokens.cyan))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            // Cell identifier
                            ui.label(
                                egui::RichText::new(format!(
                                    "Cell [{}, {}]",
                                    cell.x_bin, cell.y_bin
                                ))
                                .text_style(fonts::text_style(style::LABEL))
                                .color(self.tokens.cyan),
                            );
                            ui.add_space(12.0);

                            // Key statistics inline
                            let stat_color = self.tokens.ink_subtle;
                            let value_color = self.tokens.ink;

                            ui.label(egui::RichText::new("Hits:").small().color(stat_color));
                            ui.label(
                                egui::RichText::new(format!("{}", cell.hit_count))
                                    .monospace()
                                    .color(value_color),
                            );

                            // Only show Z-related statistics in AverageZ mode
                            if mode == HistogramMode::AverageZ {
                                ui.add_space(8.0);

                                ui.label(egui::RichText::new("Mean:").small().color(stat_color));
                                ui.label(
                                    egui::RichText::new(format!("{:.2}", cell.mean))
                                        .monospace()
                                        .color(value_color),
                                );
                                ui.add_space(8.0);

                                ui.label(egui::RichText::new("Min:").small().color(stat_color));
                                ui.label(
                                    egui::RichText::new(format!("{:.2}", cell.minimum))
                                        .monospace()
                                        .color(value_color),
                                );
                                ui.add_space(8.0);

                                ui.label(egui::RichText::new("Max:").small().color(stat_color));
                                ui.label(
                                    egui::RichText::new(format!("{:.2}", cell.maximum))
                                        .monospace()
                                        .color(value_color),
                                );
                                ui.add_space(8.0);

                                ui.label(egui::RichText::new("σ:").small().color(stat_color));
                                ui.label(
                                    egui::RichText::new(format!("{:.2}", cell.std_dev))
                                        .monospace()
                                        .color(value_color),
                                );
                            }
                        });
                    });
            } else {
                // Hint when no cell is selected
                egui::Frame::NONE
                    .fill(self.tokens.bg_raised)
                    .corner_radius(4)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new("Click a cell to view statistics")
                                .small()
                                .italics()
                                .color(self.tokens.ink_subtle),
                        );
                    });
            }
        });
    }

    /// Render histogram cell statistics in sidebar
    pub fn render_histogram_stats(&self, ui: &mut egui::Ui) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };

        let config = &self.tabs[tab_idx].histogram_state.config;
        let selected = &config.selected_cell;
        let mode = config.mode;

        ui.add_space(10.0);
        ui.separator();
        ui.add_space(5.0);

        ui.label(
            egui::RichText::new("Cell Statistics")
                .heading()
                .strong()
                .color(self.tokens.ink),
        );

        ui.add_space(5.0);

        if let Some(cell) = selected {
            egui::Frame::NONE
                .fill(self.tokens.bg_raised)
                .corner_radius(4)
                .inner_margin(8.0)
                .stroke(egui::Stroke::new(1.0, self.tokens.cyan))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("Cell [{}, {}]", cell.x_bin, cell.y_bin))
                                .text_style(fonts::text_style(style::LABEL))
                                .color(self.tokens.cyan),
                        );
                    });

                    ui.add_space(4.0);

                    // Build stats list - always show range and hit count
                    let mut stats: Vec<(&str, String)> = vec![
                        (
                            "X Range",
                            format!("{:.2} - {:.2}", cell.x_range.0, cell.x_range.1),
                        ),
                        (
                            "Y Range",
                            format!("{:.2} - {:.2}", cell.y_range.0, cell.y_range.1),
                        ),
                        ("Hit Count", format!("{}", cell.hit_count)),
                    ];

                    // Only show Z-related stats in AverageZ mode
                    if mode == HistogramMode::AverageZ {
                        stats.extend([
                            ("Cell Weight", format!("{:.4}", cell.cell_weight)),
                            ("Mean", format!("{:.4}", cell.mean)),
                            ("Minimum", format!("{:.4}", cell.minimum)),
                            ("Maximum", format!("{:.4}", cell.maximum)),
                            ("Variance", format!("{:.4}", cell.variance)),
                            ("Std Dev", format!("{:.4}", cell.std_dev)),
                        ]);
                    }

                    for (label, value) in stats {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{}:", label))
                                    .small()
                                    .color(self.tokens.ink_subtle),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(&value)
                                            .monospace()
                                            .color(self.tokens.ink),
                                    );
                                },
                            );
                        });
                    }

                    ui.add_space(4.0);

                    if ui.small_button("Clear Selection").clicked() {
                        // We can't mutate here, set a flag instead
                    }
                });
        } else {
            ui.label(
                egui::RichText::new("Click a cell to view statistics")
                    .small()
                    .italics()
                    .color(self.tokens.ink_subtle),
            );
        }
    }

    /// Resample a table (`[y][x]`, both ascending) to the target grid by bilinear
    /// interpolation over cell index, for a uniform histogram grid that does not use the table's
    /// breakpoints.
    #[allow(clippy::needless_range_loop)]
    fn resample_table(table: &[Vec<f64>], target_cols: usize, target_rows: usize) -> Vec<Vec<f64>> {
        let src_rows = table.len();
        let src_cols = table.first().map_or(0, Vec::len);
        if src_rows == 0 || src_cols == 0 {
            return vec![vec![0.0; target_cols]; target_rows];
        }
        if src_rows == target_rows && src_cols == target_cols {
            return table.to_vec();
        }
        let mut result = vec![vec![0.0; target_cols]; target_rows];
        for ty in 0..target_rows {
            for tx in 0..target_cols {
                let sx = tx as f64 * (src_cols - 1) as f64 / (target_cols - 1).max(1) as f64;
                let sy = ty as f64 * (src_rows - 1) as f64 / (target_rows - 1).max(1) as f64;
                let (x0, y0) = (sx.floor() as usize, sy.floor() as usize);
                let (x1, y1) = ((x0 + 1).min(src_cols - 1), (y0 + 1).min(src_rows - 1));
                let (fx, fy) = (sx - x0 as f64, sy - y0 as f64);
                result[ty][tx] = table[y0][x0] * (1.0 - fx) * (1.0 - fy)
                    + table[y0][x1] * fx * (1.0 - fy)
                    + table[y1][x0] * (1.0 - fx) * fy
                    + table[y1][x1] * fx * fy;
            }
        }
        result
    }

    /// Apply an operation between histogram values and pasted table values
    /// A cell without histogram data, or a division by a zero cell, has no result (`None`).
    fn apply_table_operation(
        hist_values: &[Vec<Option<f64>>],
        pasted_values: &[Vec<f64>],
        operation: TableOperation,
    ) -> Vec<Vec<Option<f64>>> {
        let rows = hist_values.len();
        let cols = if rows > 0 { hist_values[0].len() } else { 0 };

        let mut result = vec![vec![None; cols]; rows];

        for y in 0..rows {
            for x in 0..cols {
                let pasted_val = pasted_values
                    .get(y)
                    .and_then(|r| r.get(x))
                    .copied()
                    .unwrap_or(0.0);

                // A cell without log data has no result. (It used to count as 0, so a
                // multiply or divide wrote 0 into the copied fuel table.)
                let Some(hist_val) = hist_values[y][x] else {
                    continue;
                };
                let res_val = match operation {
                    TableOperation::Add => hist_val + pasted_val,
                    TableOperation::Subtract => hist_val - pasted_val,
                    TableOperation::Multiply => hist_val * pasted_val,
                    // Dividing by a zero cell has no result (it used to write 0).
                    TableOperation::Divide if pasted_val.abs() <= f64::EPSILON => continue,
                    TableOperation::Divide => hist_val / pasted_val,
                };
                result[y][x] = Some(res_val);
            }
        }

        result
    }

    /// Render a mini heat map panel (used in comparison view)
    /// hit_counts is optional - when provided, cells below min_hits_filter are grayed out
    #[allow(clippy::too_many_arguments)]
    fn render_mini_heat_map(
        painter: &egui::Painter,
        rect: egui::Rect,
        values: &[Vec<Option<f64>>],
        min_value: f64,
        max_value: f64,
        title: &str,
        font_size: f32,
        hit_counts: Option<&[Vec<u32>]>,
        min_hits_filter: u32,
    ) {
        let grid_rows = values.len();
        if grid_rows == 0 {
            return;
        }
        let grid_cols = values.first().map(|row| row.len()).unwrap_or(0);
        if grid_cols == 0 {
            return;
        }

        let t = theme::current(&painter.ctx().clone());
        // Draw title
        painter.text(
            egui::pos2(rect.center().x, rect.top() + 15.0),
            egui::Align2::CENTER_CENTER,
            title,
            egui::FontId::proportional(font_size),
            t.ink_muted,
        );

        // Calculate plot area
        let plot_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 10.0, rect.top() + 30.0),
            egui::pos2(rect.right() - 10.0, rect.bottom() - 10.0),
        );

        painter.rect_filled(plot_rect, 0.0, t.plot_bg);

        let cell_width = plot_rect.width() / grid_cols as f32;
        let cell_height = plot_rect.height() / grid_rows as f32;

        let value_range = if (max_value - min_value).abs() < f64::EPSILON {
            1.0
        } else {
            max_value - min_value
        };
        let max_dim = grid_cols.max(grid_rows);
        let font = egui::FontId::monospace(if max_dim <= 16 { 9.0 } else { 7.0 });

        for (y_bin, row) in values.iter().enumerate().take(grid_rows) {
            for (x_bin, cell_value) in row.iter().enumerate().take(grid_cols) {
                let cell_x = plot_rect.left() + x_bin as f32 * cell_width;
                let cell_y = plot_rect.bottom() - (y_bin + 1) as f32 * cell_height;
                let rect = egui::Rect::from_min_size(
                    egui::pos2(cell_x, cell_y),
                    egui::vec2(cell_width, cell_height),
                )
                .shrink(0.5);

                let filtered = hit_counts.is_some_and(|hits| {
                    min_hits_filter > 0
                        && hits
                            .get(y_bin)
                            .and_then(|r| r.get(x_bin))
                            .copied()
                            .unwrap_or(0)
                            < min_hits_filter
                });
                match cell_value {
                    Some(value) if !filtered => {
                        let normalized = ((value - min_value) / value_range).clamp(0.0, 1.0);
                        let label = (cell_width > 20.0 && cell_height > 14.0)
                            .then(|| format!("{:.1}", value));
                        heatmap::cell(
                            painter,
                            rect,
                            &t,
                            MapKind::Sequential,
                            normalized as f32,
                            label.as_deref(),
                            &font,
                        );
                    }
                    _ => heatmap::empty_cell(painter, rect, &t),
                }
            }
        }
    }

    /// The histogram as TSV (tab-separated values), as *Copy* writes it. An error when there
    /// is no grid (no X or Y channel, or the axes cannot be binned).
    pub(crate) fn histogram_copy_text(&self, tab_idx: usize) -> Result<String, String> {
        let bins = self.histogram_bins(tab_idx)?;
        let config = &self.tabs[tab_idx].histogram_state.config;
        let (mode, min_hits) = (config.mode, config.min_hits_filter);
        let values = bins.cell_values(mode);
        Ok(grid_tsv(&bins, |x, y| {
            if min_hits > 0 && bins.hit_counts[y][x] < min_hits {
                return None;
            }
            match mode {
                HistogramMode::HitCount => Some(format!("{}", bins.hit_counts[y][x])),
                HistogramMode::AverageZ => values[y][x].map(|v| format!("{v:.2}")),
            }
        }))
    }

    /// Copy the histogram, or its result with the pasted table, and say what happened: the
    /// copy, a clipboard failure, or why there was nothing to copy (D13).
    fn copy_histogram(&mut self, tab_idx: usize, result: bool) {
        let (text, copied) = if result {
            (
                self.histogram_result_text(tab_idx),
                t!("histogram.result_copied"),
            )
        } else {
            (self.histogram_copy_text(tab_idx), t!("histogram.copied"))
        };
        match text {
            Ok(text) => {
                self.copy_text_noting(text, &copied);
            }
            Err(e) => self.show_toast_error(&e),
        }
    }

    /// The histogram ⊕ pasted table result per cell (`[y][x]`, ascending), with cells under the
    /// minimum-hits filter treated as having no data. `None` when there is no pasted table.
    pub(crate) fn histogram_result(
        &self,
        tab_idx: usize,
        bins: &HistogramBins,
    ) -> Option<Vec<Vec<Option<f64>>>> {
        let config = &self.tabs[tab_idx].histogram_state.config;
        let pasted = config.pasted_table.as_ref()?;
        let min_hits = config.min_hits_filter;
        let mut hist = bins.cell_values(config.mode);
        for (row, hits) in hist.iter_mut().zip(&bins.hit_counts) {
            for (v, &h) in row.iter_mut().zip(hits) {
                if min_hits > 0 && h < min_hits {
                    *v = None;
                }
            }
        }
        let (cols, rows) = (bins.x_axis.n(), bins.y_axis.n());
        let table = if bins.x_axis.is_breakpoints() {
            pasted.grid.ascending_grid()
        } else {
            Self::resample_table(&pasted.grid.ascending_grid(), cols, rows)
        };
        Some(Self::apply_table_operation(
            &hist,
            &table,
            config.table_operation,
        ))
    }

    /// The result of the histogram + pasted table operation, as *Copy Result* writes it. On the table's own
    /// breakpoints the result is written in the pasted layout (axes, separators, decimal mark,
    /// decimal places, row order), and a cell without log data keeps the pasted value, so it can
    /// be pasted straight back into the ECU software.
    pub(crate) fn histogram_result_text(&self, tab_idx: usize) -> Result<String, String> {
        let bins = self.histogram_bins(tab_idx)?;
        let result = self
            .histogram_result(tab_idx, &bins)
            .ok_or_else(|| t!("histogram.no_pasted_table").to_string())?;
        let config = &self.tabs[tab_idx].histogram_state.config;
        let text = match &config.pasted_table {
            Some(pasted) if bins.x_axis.is_breakpoints() => {
                let cell = |x: usize, y: usize, old: f64| {
                    result[y][x].filter(|v| v.is_finite()).unwrap_or(old)
                };
                // A tune table goes back as values only, as TunerStudio pastes (tune design Q2)
                if pasted.grid.tune_table.is_some() {
                    pasted.grid.render_values(cell)
                } else {
                    pasted.grid.render(cell)
                }
            }
            _ => grid_tsv(&bins, |x, y| result[y][x].map(|v| format!("{v:.2}"))),
        };
        Ok(text)
    }

    /// Paste a table from the clipboard. It is parsed strictly
    /// ([`crate::analysis::tables::paste::parse_table`]); a table that cannot be read exactly is
    /// refused with the reason, never half-read.
    fn paste_table_from_clipboard(&mut self, tab_idx: usize) {
        let text = arboard::Clipboard::new()
            .ok()
            .and_then(|mut c| c.get_text().ok());
        self.paste_histogram_table(tab_idx, text.as_deref());
    }

    /// Read `text` as the pasted table and leave the result under the Paste button (E3): the
    /// reason when it is refused, else the size and the next step. `None` is a clipboard with
    /// no text.
    pub(crate) fn paste_histogram_table(&mut self, tab_idx: usize, text: Option<&str>) {
        let failed = t!("histogram.paste_failed");
        let notice = match text.map(parse_table) {
            None => PasteNotice::error(failed, t!("histogram.paste_no_text")),
            Some(Err(e)) => PasteNotice::error(failed, e.to_string()),
            Some(Ok(grid)) => {
                let (cols, rows) = grid.size();
                let lead = t!("histogram.pasted", cols = cols, rows = rows);
                self.histogram_table_notice(tab_idx, grid, &lead)
            }
        };
        self.tabs[tab_idx].histogram_state.paste_notice = Some(notice);
    }

    /// Put `grid` in the comparison view; the notice for it.
    fn histogram_table_notice(
        &mut self,
        tab_idx: usize,
        grid: PastedGrid,
        lead: &str,
    ) -> PasteNotice {
        let map = self.set_histogram_table(tab_idx, grid);
        let config = &self.tabs[tab_idx].histogram_state.config;
        let next = if config.x_channel.is_some() && config.y_channel.is_some() {
            String::new()
        } else {
            t!("histogram.paste_pick_axes").to_string()
        };
        let warning = map.map(|m| t!("histogram.paste_map", map = m.label()).to_string());
        PasteNotice::pasted(lead, warning, next)
    }

    /// Use a table of the log's tune as the pasted table (tune design T3). Its rows are load,
    /// its columns RPM, so the user picks Y = load and X = RPM.
    fn histogram_table_from_tune(&mut self, tab_idx: usize, table: &crate::tune::TuneTable) {
        let Some(tune) = self
            .files
            .get(self.tabs[tab_idx].file_index)
            .and_then(|f| f.tune())
            .cloned()
        else {
            return;
        };
        let notice = match tune.grid(table) {
            Ok(grid) => {
                let label = grid.tune_table.clone().unwrap_or_default();
                let used = t!("tune.used", table = label);
                self.histogram_table_notice(tab_idx, grid, &used)
            }
            Err(e) => PasteNotice::error(t!("histogram.paste_failed"), e.to_string()),
        };
        self.tabs[tab_idx].histogram_state.paste_notice = Some(notice);
    }

    /// Put a table in the comparison view; returns the load-axis unit map it suggested.
    fn set_histogram_table(&mut self, tab_idx: usize, grid: PastedGrid) -> Option<AxisUnitMap> {
        let config = &mut self.tabs[tab_idx].histogram_state.config;
        config.pasted_table = Some(PastedTable { grid });
        config.table_axes = true;
        config.show_comparison_view = true;
        config.selected_cell = None;
        self.resuggest_y_unit_map(tab_idx)
    }

    /// Fraction of the X and Y channels outside the pasted axes, for the mismatch warning.
    fn pasted_outside(&self, tab_idx: usize) -> Option<(f64, f64)> {
        let config = &self.tabs[tab_idx].histogram_state.config;
        let file_idx = self.tabs[tab_idx].file_index;
        if file_idx >= self.files.len() {
            return None;
        }
        let (x, y) = (config.x_channel?, config.y_channel?);
        let Some(Ok((x_axis, y_axis))) = config.breakpoint_axes() else {
            return None;
        };
        Some((
            fraction_outside(&x_axis, self.get_channel_data_ref(file_idx, x)),
            fraction_outside(&y_axis, self.get_channel_data_ref(file_idx, y)),
        ))
    }

    /// Suggest the load-axis unit map again for the current Y channel and axis orientation
    /// (after a paste, a swap of axes or a new Y channel). `Same` when nothing looks wrong.
    pub(crate) fn resuggest_y_unit_map(&mut self, tab_idx: usize) -> Option<AxisUnitMap> {
        let file_idx = self.tabs[tab_idx].file_index;
        let config = &self.tabs[tab_idx].histogram_state.config;
        let grid = &config.pasted_table.as_ref()?.grid;
        let y = config.y_channel.filter(|_| file_idx < self.files.len());
        let suggestion = y.and_then(|y| {
            AxisUnitMap::suggest(grid.y_breakpoints(), self.get_channel_data_ref(file_idx, y))
        });
        self.tabs[tab_idx].histogram_state.config.y_unit_map = suggestion.unwrap_or_default();
        suggestion
    }
}

/// How the histogram's channel pickers (and a sample filter's name) show a computed channel.
pub(crate) fn computed_channel_label(name: &str) -> String {
    format!("📊 {name}")
}

/// A binned grid as TSV: a header row of X cell labels, then rows from the highest Y down, each
/// led by its Y label. `cell` gives a cell's text, `None` for an empty cell.
fn grid_tsv(bins: &HistogramBins, cell: impl Fn(usize, usize) -> Option<String>) -> String {
    let (cols, rows) = (bins.x_axis.n(), bins.y_axis.n());
    let mut tsv = String::new();
    for x in 0..cols {
        tsv.push('\t');
        tsv.push_str(&bins.x_axis.cell_label(x));
    }
    tsv.push('\n');
    for y in (0..rows).rev() {
        tsv.push_str(&bins.y_axis.cell_label(y));
        for x in 0..cols {
            tsv.push('\t');
            tsv.push_str(&cell(x, y).unwrap_or_default());
        }
        tsv.push('\n');
    }
    tsv
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{LoadedFile, Tab};

    const X: [f64; 4] = [0.0, 1.0, 2.0, 3.0];
    const Y: [f64; 4] = [0.0, 0.0, 3.0, 3.0];
    const Z: [f64; 4] = [10.0, 20.0, 30.0, 40.0];

    fn filter(channel_idx: usize, min_value: Option<f64>) -> SampleFilter {
        SampleFilter {
            channel_idx,
            channel_name: String::new(),
            min_value,
            max_value: None,
            enabled: true,
        }
    }

    /// The default uniform 2 × 2 axes over `X` / `Y`.
    fn bin2(
        x: &[f64],
        y: &[f64],
        z: Option<&[f64]>,
        filters: &[(&SampleFilter, &[f64])],
        custom_x: Option<(f64, f64)>,
    ) -> Option<HistogramBins> {
        bin_histogram(
            x,
            y,
            z,
            filters,
            None,
            HistAxis::uniform(custom_x, x, 2),
            HistAxis::uniform(None, y, 2),
        )
    }

    #[test]
    fn nan_samples_are_never_binned() {
        let nan = f64::NAN;
        // A NaN X or Y is skipped, not clamped into the first cell
        let x = [0.0, 1.0, 2.0, 3.0, nan, 0.0];
        let y = [0.0, 0.0, 3.0, 3.0, 0.0, nan];
        let b = bin2(&x, &y, None, &[], None).unwrap();
        assert_eq!(b.hit_counts, vec![vec![2, 0], vec![0, 2]]);
        assert_eq!(b.samples, 4);
        // A NaN Z drops the whole sample in Average Z mode, so hits and sums agree
        let z = [10.0, nan, 30.0, 40.0];
        let b = bin2(&X, &Y, Some(&z), &[], None).unwrap();
        assert_eq!(b.hit_counts, vec![vec![1, 0], vec![0, 2]]);
        assert_eq!(b.z_sums, vec![vec![10.0, 0.0], vec![0.0, 70.0]]);
        // A NaN filter value is outside the filter's range
        let f = filter(0, None);
        let data = [1.0, nan, 1.0, 1.0];
        let b = bin2(&X, &Y, None, &[(&f, &data)], None).unwrap();
        assert_eq!(b.samples, 3);
        // A breakpoint axis with open ends does not take NaN into an outer cell either
        assert_eq!(breakpoint_axis(&[0.0, 10.0, 20.0]).bin(nan), None);
    }

    #[test]
    fn bins_match_a_hand_computed_grid() {
        let b = bin2(&X, &Y, Some(&Z), &[], None).unwrap();
        assert!(matches!(
            b.x_axis,
            HistAxis::Uniform {
                min: 0.0,
                max: 3.0,
                range: 3.0,
                ..
            }
        ));
        assert_eq!(b.hit_counts, vec![vec![2, 0], vec![0, 2]]);
        assert_eq!(b.z_sums, vec![vec![30.0, 0.0], vec![0.0, 70.0]]);
        assert_eq!(b.z_sum_sq, vec![vec![500.0, 0.0], vec![0.0, 2500.0]]);
        assert_eq!(b.z_mins[0][0], 10.0);
        assert_eq!(b.z_maxs[1][1], 40.0);
        assert_eq!(b.z_mins[0][1], f64::INFINITY);
        assert_eq!(b.samples, 4);
        assert_eq!(
            b.cell_values(HistogramMode::AverageZ),
            vec![vec![Some(15.0), None], vec![None, Some(35.0)]]
        );
    }

    #[test]
    fn bins_apply_filters_and_custom_ranges() {
        let gate = [0.0, 5.0, 5.0, 5.0];
        let f = filter(9, Some(1.0));
        let b = bin2(&X, &Y, None, &[(&f, &gate)], None).unwrap();
        assert_eq!(b.hit_counts, vec![vec![1, 0], vec![0, 2]]);

        // A filter column shorter than X drops the records it does not cover
        let short = [5.0, 5.0];
        let b = bin2(&X, &Y, None, &[(&f, &short)], None).unwrap();
        assert_eq!(b.hit_counts, vec![vec![2, 0], vec![0, 0]]);

        let b = bin2(&X, &Y, None, &[], Some((0.0, 1.5))).unwrap();
        assert!(matches!(b.x_axis, HistAxis::Uniform { range: 1.5, .. }));
        assert_eq!(b.hit_counts, vec![vec![1, 1], vec![0, 0]]);
        assert_eq!(b.samples, 2);

        assert!(bin2(&X, &Y[..3], None, &[], None).is_none());
        assert!(bin2(&X, &Y, Some(&Z[..3]), &[], None).is_none());

        // Auto bounds ignore non-finite samples, as the export does
        let x = [0.0, f64::INFINITY, 2.0, 3.0];
        let b = bin2(&x, &Y, None, &[], None).unwrap();
        assert!(matches!(
            b.x_axis,
            HistAxis::Uniform {
                min: 0.0,
                max: 3.0,
                ..
            }
        ));
        assert!(bin2(&[], &[], None, &[], None).is_none());
    }

    fn breakpoint_axis(bps: &[f64]) -> HistAxis {
        HistAxis::Breakpoints {
            axis: AxisSpec::from_breakpoints("x", "", bps).unwrap(),
            labels: bps.iter().map(|b| b.to_string()).collect(),
        }
    }

    #[test]
    fn breakpoint_axes_bin_to_the_nearest_breakpoint_and_clamp() {
        let rpm = [900.0, 1400.0, 1600.0, 2900.0, 7000.0];
        let map = [20.0, 20.0, 80.0, 80.0, 300.0];
        let b = bin_histogram(
            &rpm,
            &map,
            None,
            &[],
            None,
            breakpoint_axis(&[1000.0, 2000.0, 3000.0]),
            breakpoint_axis(&[30.0, 100.0]),
        )
        .unwrap();
        // 900 and 1400 -> 1000 rpm; 1600 -> 2000; 2900 and 7000 (clamped) -> 3000.
        assert_eq!(b.hit_counts, vec![vec![2, 0, 0], vec![0, 1, 2]]);
        assert_eq!(b.samples, 5);
    }

    #[test]
    fn breakpoint_axis_screen_mapping_round_trips() {
        let a = breakpoint_axis(&[1000.0, 2000.0, 4000.0]);
        // Edges 500 / 1500 / 3000 / 5000; each cell a third of the screen.
        assert_eq!(a.frac(500.0), Some(0.0));
        assert_eq!(a.frac(1500.0), Some(1.0 / 3.0));
        assert_eq!(a.frac(4000.0), Some((2.0 + 1.0 / 2.0) / 3.0));
        assert_eq!(a.frac(6000.0), Some(1.0));
        assert_eq!(a.frac(f64::NAN), None);
        for v in [600.0, 1200.0, 2500.0, 4900.0] {
            let f = a.frac(v).unwrap() as f64;
            assert!((a.value_at(f) - v).abs() < 1e-3, "{v}");
        }
        assert_eq!(a.cell_range(1), (1500.0, 3000.0));
        assert_eq!(a.cell_label(2), "4000");
        let ticks = a.ticks();
        assert_eq!(ticks.len(), 3);
        assert_eq!(ticks[0], (1.0 / 6.0, "1000".to_string()));
    }

    #[test]
    fn a_cell_without_log_data_has_no_result() {
        let hist = vec![vec![Some(2.0), None]];
        let table = vec![vec![10.0, 20.0]];
        let r = UltraLogApp::apply_table_operation(&hist, &table, TableOperation::Multiply);
        assert_eq!(r, vec![vec![Some(20.0), None]]);
        let zero = vec![vec![0.0, 20.0]];
        let hist = vec![vec![Some(2.0), Some(4.0)]];
        let r = UltraLogApp::apply_table_operation(&hist, &zero, TableOperation::Divide);
        assert_eq!(r, vec![vec![None, Some(0.2)]]);
    }

    #[test]
    fn tick_step_thins_labels_that_would_overlap() {
        assert_eq!(tick_step(16, 800.0, 40.0), 1);
        assert_eq!(tick_step(32, 400.0, 40.0), 4);
        assert_eq!(tick_step(0, 400.0, 40.0), 1);
    }

    fn app_with_xyz() -> UltraLogApp {
        use crate::parsers::generic::GenericChannel;
        use crate::parsers::types::{EcuType, Meta};
        use crate::parsers::{Channel, ColumnStore, Log, Value};
        let names = ["X", "Y", "Z"];
        let log = Log {
            meta: Meta::Empty,
            channels: names
                .iter()
                .map(|n| {
                    Channel::Generic(GenericChannel {
                        name: n.to_string(),
                        unit: String::new(),
                    })
                })
                .collect(),
            columns: ColumnStore::from(
                (0..4)
                    .map(|i| vec![Value::Float(X[i]), Value::Float(Y[i]), Value::Float(Z[i])])
                    .collect::<Vec<_>>(),
            ),
            times: X.to_vec(),
        };
        let mut app = UltraLogApp::default();
        app.files.push(LoadedFile::new(
            "a.csv".into(),
            "a.csv".into(),
            EcuType::Generic,
            log,
        ));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        let cfg = &mut app.tabs[0].histogram_state.config;
        cfg.x_channel = Some(0);
        cfg.y_channel = Some(1);
        cfg.z_channel = Some(2);
        cfg.mode = HistogramMode::AverageZ;
        app
    }

    /// D13: a copy says what happened. A clipboard failure is an error toast, never
    /// "Result copied"; without a grid there is a reason; a copy that worked says so.
    #[test]
    fn histogram_copies_report_their_result() {
        use crate::state::ToastType;
        use crate::ui::clipboard;
        let toast = |app: &mut UltraLogApp| {
            let toast = app.toasts.pop_back().expect("a toast");
            let (text, kind) = (toast.message, toast.kind);
            (text, kind)
        };
        let mut app = app_with_xyz();

        app.copy_histogram(0, false);
        assert_eq!(
            toast(&mut app),
            (t!("histogram.copied").to_string(), ToastType::Success)
        );
        assert_eq!(
            clipboard::last_copied(),
            Some(app.histogram_copy_text(0).unwrap())
        );

        // Copy Result with no pasted table: the reason, and nothing copied
        app.copy_histogram(0, true);
        assert_eq!(
            toast(&mut app),
            (
                t!("histogram.no_pasted_table").to_string(),
                ToastType::Error
            )
        );

        clipboard::fail_with(Some("clipboard busy"));
        app.copy_histogram(0, false);
        let (text, kind) = toast(&mut app);
        assert_eq!(kind, ToastType::Error);
        assert!(text.contains("clipboard busy"), "{text}");
        clipboard::fail_with(None);

        // No axes: no grid, so an error and not a silent return
        app.tabs[0].histogram_state.config.y_channel = None;
        assert!(app.histogram_copy_text(0).is_err());
        app.copy_histogram(0, false);
        assert_eq!(toast(&mut app).1, ToastType::Error);
    }

    fn frame(ctx: &egui::Context, app: &mut UltraLogApp) {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| app.render_histogram_grid(ui));
        });
        out.textures_delta.clear();
    }

    #[test]
    fn the_grid_is_binned_once_and_rebinned_on_a_config_change() {
        let mut app = app_with_xyz();
        let ctx = egui::Context::default();
        app.sync_fonts(&ctx);
        app.sync_theme(&ctx);

        frame(&ctx, &mut app);
        assert_eq!(app.histogram_grid_cache.len(), 1);
        let first = Arc::clone(app.histogram_grid_cache.values().next().unwrap());
        frame(&ctx, &mut app);
        let again = app.histogram_grid_cache.values().next().unwrap();
        assert!(Arc::ptr_eq(&first, again), "an idle frame reuses the grid");

        // Any input to the binning is part of the key
        app.tabs[0].histogram_state.config.custom_x_range = Some((0.0, 1.5));
        frame(&ctx, &mut app);
        app.tabs[0]
            .histogram_state
            .config
            .sample_filters
            .push(filter(2, Some(15.0)));
        frame(&ctx, &mut app);
        app.tabs[0].histogram_state.config.mode = HistogramMode::HitCount;
        frame(&ctx, &mut app);
        app.tabs[0].histogram_state.config.expression_filter =
            crate::expression::filter::ExpressionFilter::new("Z > 15");
        frame(&ctx, &mut app);
        assert_eq!(app.histogram_grid_cache.len(), 5);
    }

    #[test]
    fn the_expression_filter_drops_samples_and_an_invalid_one_drops_none() {
        let mut app = app_with_xyz();
        let total = app.histogram_bins(0).unwrap().samples;
        assert_eq!(total, 4);
        app.tabs[0].histogram_state.config.expression_filter =
            crate::expression::filter::ExpressionFilter::new("Z > 15 && Z < 35");
        assert_eq!(app.histogram_bins(0).unwrap().samples, 2);
        // ANDed with a range filter.
        app.tabs[0]
            .histogram_state
            .config
            .sample_filters
            .push(filter(2, Some(25.0)));
        assert_eq!(app.histogram_bins(0).unwrap().samples, 1);
        app.tabs[0].histogram_state.config.sample_filters.clear();
        // Turned off, or invalid: filters nothing.
        app.tabs[0].histogram_state.config.expression_filter.enabled = false;
        assert_eq!(app.histogram_bins(0).unwrap().samples, 4);
        app.tabs[0].histogram_state.config.expression_filter =
            crate::expression::filter::ExpressionFilter::new("Boost > 1");
        assert_eq!(app.histogram_bins(0).unwrap().samples, 4);
    }

    #[test]
    fn a_short_column_still_bins_under_a_record_mask() {
        // An analysis-derived channel can be shorter than the log; the mask is per record.
        let x = [0.0, 1.0, 2.0];
        let keep = [true, false, true, true];
        let b = bin_histogram(
            &x,
            &x,
            None,
            &[],
            Some(&keep),
            HistAxis::uniform(None, &x, 2),
            HistAxis::uniform(None, &x, 2),
        )
        .expect("a mask longer than x is fine");
        assert_eq!(b.samples, 2);
        assert!(
            bin_histogram(
                &x,
                &x,
                None,
                &[],
                Some(&keep[..2]),
                HistAxis::uniform(None, &x, 2),
                HistAxis::uniform(None, &x, 2),
            )
            .is_none(),
            "a mask shorter than x is refused"
        );
    }

    #[test]
    fn the_grid_cache_is_cleared_with_the_other_index_keyed_caches() {
        use crate::computed::{ComputedChannel, ComputedChannelTemplate};
        let mut app = app_with_xyz();
        let ctx = egui::Context::default();
        app.sync_fonts(&ctx);
        app.sync_theme(&ctx);

        let mut c = ComputedChannel::from_template(ComputedChannelTemplate::new(
            "c".into(),
            "X".into(),
            String::new(),
            String::new(),
        ));
        c.cached_data = Some(vec![0.0; 4]);
        app.add_computed_channel(c);
        frame(&ctx, &mut app);
        assert!(!app.histogram_grid_cache.is_empty());
        app.remove_computed_channel(0);
        assert!(app.histogram_grid_cache.is_empty());

        frame(&ctx, &mut app);
        assert!(!app.histogram_grid_cache.is_empty());
        app.remove_file(0);
        assert!(app.histogram_grid_cache.is_empty());
    }
    /// E3: a refused paste leaves its reason under the button and changes nothing; a good one
    /// says its size and the next step. Neither is a toast.
    #[test]
    fn a_paste_reports_under_the_button() {
        let mut app =
            UltraLogApp::with_logs(&["exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv"]);
        let notice = |app: &UltraLogApp| app.tabs[0].histogram_state.paste_notice.clone().unwrap();

        app.paste_histogram_table(0, Some("1\t2\n3"));
        let refused = notice(&app);
        assert!(refused.failed());
        assert!(!refused.rest.is_empty(), "the parser's reason is shown");
        assert!(app.tabs[0].histogram_state.config.pasted_table.is_none());

        app.paste_histogram_table(0, None);
        assert!(notice(&app).failed());
        assert!(app.toasts.is_empty(), "the result is inline, not a toast");

        let table = "\t1000\t2000\t3000\n40\t45.0\t47.5\t50.0\n60\t52.0\t55.0\t58.5";
        app.paste_histogram_table(0, Some(table));
        let pasted = notice(&app);
        assert_eq!(pasted.status, crate::ui::components::Status::Success);
        assert!(pasted.lead.contains("3 × 2"), "{}", pasted.lead);
        assert_eq!(pasted.rest, t!("histogram.paste_pick_axes"));
        assert!(app.tabs[0].histogram_state.config.pasted_table.is_some());

        // With both axes picked there is no next step to name
        app.tabs[0].histogram_state.config.x_channel = Some(0);
        app.tabs[0].histogram_state.config.y_channel = Some(1);
        app.paste_histogram_table(0, Some(table));
        assert!(notice(&app).rest != t!("histogram.paste_pick_axes"));

        // The next attempt replaces the notice, and a refused one keeps the table
        app.paste_histogram_table(0, Some("not a table"));
        assert!(notice(&app).failed());
        assert!(app.tabs[0].histogram_state.config.pasted_table.is_some());
    }
}

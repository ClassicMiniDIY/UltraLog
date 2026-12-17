//! Axis specifications and 2-D binning for generated tuning tables.
//!
//! An [`AxisSpec`] is a list of cell *edges* (N+1 edges give N bins), so
//! uneven spacing like a real ECU table axis is natural. Binning is
//! lower-edge inclusive: a value exactly on an edge lands in the cell that
//! starts there, and a value equal to the last edge is out of range.

use serde::{Deserialize, Serialize};

use super::stats::{mad, median, percentile};

/// Maximum bins per axis. Keeps a grid (values + counts + spreads) well
/// under the 512 KiB MCP response guard and keeps the heatmap legible.
pub const MAX_BINS_PER_AXIS: usize = 64;

/// Bin index of a value in `[min, min + range)` split into `n` equal cells,
/// clamped into range. Shared with the histogram view so both tools agree on
/// cell boundaries.
#[inline]
pub fn uniform_bin(value: f64, min: f64, range: f64, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let normalized = if range > 0.0 {
        ((value - min) / range).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    ((normalized * n as f32).floor() as usize).min(n - 1)
}

/// Finite min and max of `values`, or `None` when there are none.
pub fn finite_bounds(values: &[f64]) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &v in values.iter().filter(|v| v.is_finite()) {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    (lo <= hi).then_some((lo, hi))
}

/// One table axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AxisSpec {
    /// Display label, e.g. `RPM`, `MAP`, `TPS rate`.
    pub label: String,
    /// Unit suffix for headers, e.g. `kPa`, `%/s`. Empty when unitless.
    pub unit: String,
    /// Strictly increasing cell edges. `len() - 1` bins.
    pub edges: Vec<f64>,
    /// The ECU table breakpoints this axis was built from, one per bin, ascending. Empty for an
    /// axis built from edges. When set, a bin is labelled with its breakpoint, not its edge.
    #[serde(default)]
    pub breakpoints: Vec<f64>,
    /// Values below the first edge count toward the first bin and values at or above the last
    /// edge toward the last, as an ECU clamps a table lookup at its outer breakpoints.
    #[serde(default)]
    pub open_ends: bool,
}

impl AxisSpec {
    /// Build an axis, sorting and de-duplicating the edges and capping the
    /// bin count at [`MAX_BINS_PER_AXIS`].
    pub fn new(label: impl Into<String>, unit: impl Into<String>, edges: Vec<f64>) -> Self {
        let mut edges: Vec<f64> = edges.into_iter().filter(|e| e.is_finite()).collect();
        edges.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        edges.dedup();
        edges.truncate(MAX_BINS_PER_AXIS + 1);
        Self {
            label: label.into(),
            unit: unit.into(),
            edges,
            breakpoints: Vec::new(),
            open_ends: false,
        }
    }

    /// Build an axis centred on ECU table breakpoints (design D1): each breakpoint is the centre
    /// of one bin, inner edges sit at the midpoints between breakpoints, and the outer edges sit
    /// half a step outside the first and last breakpoint but are open ([`Self::open_ends`]), so
    /// data beyond them counts toward the outer bins as the ECU's lookup clamps there.
    ///
    /// The breakpoints may be ascending or descending (they are sorted); they must be finite,
    /// distinct, at least two and at most [`MAX_BINS_PER_AXIS`]. A table that breaks any of
    /// these is refused rather than truncated, because its values would land in the wrong cells.
    pub fn from_breakpoints(
        label: impl Into<String>,
        unit: impl Into<String>,
        breakpoints: &[f64],
    ) -> Result<Self, String> {
        if breakpoints.len() < 2 {
            return Err("an axis needs at least two breakpoints".to_string());
        }
        if breakpoints.len() > MAX_BINS_PER_AXIS {
            return Err(format!(
                "{} breakpoints is more than the {} UltraLog supports per axis",
                breakpoints.len(),
                MAX_BINS_PER_AXIS
            ));
        }
        if let Some(bad) = breakpoints.iter().find(|b| !b.is_finite()) {
            return Err(format!("breakpoint {bad} is not a finite number"));
        }
        let mut bps = breakpoints.to_vec();
        bps.sort_by(|a, b| a.total_cmp(b));
        if let Some(w) = bps.windows(2).find(|w| w[0] == w[1]) {
            return Err(format!("breakpoint {} appears twice", w[0]));
        }
        let n = bps.len();
        let mut edges = Vec::with_capacity(n + 1);
        edges.push(bps[0] - (bps[1] - bps[0]) / 2.0);
        edges.extend(bps.windows(2).map(|w| (w[0] + w[1]) / 2.0));
        edges.push(bps[n - 1] + (bps[n - 1] - bps[n - 2]) / 2.0);
        Ok(Self {
            label: label.into(),
            unit: unit.into(),
            edges,
            breakpoints: bps,
            open_ends: true,
        })
    }

    /// The value that labels a bin: its breakpoint on a breakpoint axis, else its lower edge.
    pub fn label_value(&self, bin: usize) -> f64 {
        self.breakpoints
            .get(bin)
            .copied()
            .unwrap_or_else(|| self.edges[bin])
    }

    /// Number of bins.
    pub fn bins(&self) -> usize {
        self.edges.len().saturating_sub(1)
    }

    /// Whether the axis has at least one bin.
    pub fn is_valid(&self) -> bool {
        self.bins() >= 1
    }

    /// Lower-edge-inclusive bin lookup. `None` when out of range or the value
    /// is not finite.
    pub fn bin_index(&self, value: f64) -> Option<usize> {
        if !value.is_finite() || self.edges.len() < 2 {
            return None;
        }
        let last = *self.edges.last()?;
        if self.open_ends {
            if value < self.edges[0] {
                return Some(0);
            }
            if value >= last {
                return Some(self.bins() - 1);
            }
        } else if value < self.edges[0] || value >= last {
            return None;
        }
        // partition_point gives the number of edges <= value; subtract one for
        // the bin whose lower edge that is.
        Some(self.edges.partition_point(|&e| e <= value) - 1)
    }

    /// Lower edge of a bin, used as the row/column header value.
    pub fn lower_edge(&self, bin: usize) -> f64 {
        self.edges[bin]
    }

    /// Centre of a bin.
    pub fn center(&self, bin: usize) -> f64 {
        (self.edges[bin] + self.edges[bin + 1]) / 2.0
    }

    /// Axis label with unit, e.g. `MAP (kPa)`.
    pub fn header(&self) -> String {
        if self.unit.is_empty() {
            self.label.clone()
        } else {
            format!("{} ({})", self.label, self.unit)
        }
    }

    /// Edges as a comma-separated list, the editable form shown in the UI.
    pub fn edges_text(&self) -> String {
        self.edges
            .iter()
            .map(|e| format_edge(*e))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Parse a comma / whitespace separated edge list. Returns `None` when
    /// fewer than two distinct finite numbers are given.
    pub fn parse_edges(text: &str) -> Option<Vec<f64>> {
        let mut edges: Vec<f64> = text
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .collect();
        edges.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        edges.dedup();
        if edges.len() < 2 { None } else { Some(edges) }
    }

    /// Uniform edges from the 1st to the 99th percentile of the data, snapped
    /// outward to multiples of `step`. Falls back to `fallback` when the data
    /// has no usable spread.
    pub fn from_data(
        label: impl Into<String>,
        unit: impl Into<String>,
        values: &[f64],
        step: f64,
        fallback: &[f64],
    ) -> Self {
        let (lo, hi) = match (percentile(values, 1.0), percentile(values, 99.0)) {
            (Some(lo), Some(hi)) if hi > lo && step > 0.0 => (lo, hi),
            _ => return Self::new(label, unit, fallback.to_vec()),
        };
        let lo = (lo / step).floor() * step;
        let hi = (hi / step).ceil() * step;
        let mut n = ((hi - lo) / step).round() as usize;
        let mut step = step;
        // Coarsen rather than exceed the bin cap.
        while n > MAX_BINS_PER_AXIS {
            step *= 2.0;
            n = ((hi - lo) / step).ceil() as usize;
        }
        if n == 0 {
            return Self::new(label, unit, fallback.to_vec());
        }
        let edges: Vec<f64> = (0..=n).map(|i| lo + i as f64 * step).collect();
        Self::new(label, unit, edges)
    }
}

fn format_edge(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

/// How much a cell's value can be trusted, from its sample count and spread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Confidence {
    /// No samples.
    #[default]
    Empty,
    /// Fewer than `min_samples`, or MAD/|median| above 0.5.
    Low,
    /// Enough samples with acceptable spread.
    Medium,
    /// At least `good_samples` with MAD/|median| at or below 0.25.
    High,
}

impl Confidence {
    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Derive the tier from a sample list.
    pub fn classify(
        count: usize,
        median: f64,
        mad: f64,
        min_samples: usize,
        good_samples: usize,
    ) -> Self {
        if count == 0 {
            return Self::Empty;
        }
        // Relative spread; a near-zero median with any spread counts as noisy.
        let rel = if median.abs() > 1e-9 {
            mad / median.abs()
        } else if mad > 1e-9 {
            f64::INFINITY
        } else {
            0.0
        };
        if count < min_samples || rel > 0.5 {
            Self::Low
        } else if count >= good_samples && rel <= 0.25 {
            Self::High
        } else {
            Self::Medium
        }
    }
}

/// Thresholds for [`Confidence::classify`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConfidenceRule {
    pub min_samples: usize,
    pub good_samples: usize,
    /// Absolute-spread mode (Fuel Correction). `None`: the relative rule of
    /// [`Confidence::classify`].
    #[serde(default)]
    pub absolute: Option<AbsoluteRule>,
}

impl Default for ConfidenceRule {
    fn default() -> Self {
        Self {
            min_samples: 3,
            good_samples: 8,
            absolute: None,
        }
    }
}

/// Confidence from the count, total dwell and *absolute* MAD of one primary measure, for a
/// measure whose value is near zero by design (a correction %), where relative spread is
/// meaningless. One tier per cell, applied to every measure.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AbsoluteRule {
    /// Measure index the tiers are computed from.
    pub primary_measure: usize,
    /// Measure index summed for the dwell rule (seconds per event), if any.
    pub dwell_measure: Option<usize>,
    /// Low below this many events.
    pub min_count: usize,
    /// Low below this total dwell (s).
    pub min_dwell_s: f64,
    /// Low above this MAD (primary units).
    pub low_mad: f64,
    /// High needs this many events...
    pub good_count: usize,
    /// ...this total dwell (s)...
    pub good_dwell_s: f64,
    /// ...and at most this MAD.
    pub high_mad: f64,
}

impl AbsoluteRule {
    pub fn classify(&self, count: usize, dwell_s: f64, mad: f64) -> Confidence {
        if count == 0 {
            Confidence::Empty
        } else if count < self.min_count || dwell_s < self.min_dwell_s || mad > self.low_mad {
            Confidence::Low
        } else if count >= self.good_count && dwell_s >= self.good_dwell_s && mad <= self.high_mad {
            Confidence::High
        } else {
            Confidence::Medium
        }
    }
}

/// How a cell turns its events' values into one value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Aggregate {
    /// Median, with MAD and the confidence tiers (the tuning tables).
    #[default]
    Median,
    /// Sum of the values (Knock Map: knocks counted in the cell). Any event is a value to show,
    /// so a non-empty cell is High.
    Sum,
    /// Largest value (Knock Map: worst retard). Same confidence as `Sum`.
    Max,
}

/// Statistics for one table cell.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CellStats {
    /// Raw per-event values. Medians and MADs cannot be merged incrementally,
    /// so the samples are kept and re-derived when a log is removed.
    pub samples: Vec<f64>,
    /// The cell value: the median, or the sum or maximum for those [`Aggregate`]s.
    pub median: f64,
    pub mad: f64,
    pub count: usize,
    pub confidence: Confidence,
}

impl CellStats {
    pub fn from_samples(samples: Vec<f64>, rule: ConfidenceRule) -> Self {
        Self::aggregate(samples, rule, Aggregate::Median)
    }

    pub fn aggregate(samples: Vec<f64>, rule: ConfidenceRule, how: Aggregate) -> Self {
        if how != Aggregate::Median {
            let finite = samples.iter().copied().filter(|v| v.is_finite());
            let count = finite.clone().count();
            let value = match how {
                Aggregate::Sum => finite.sum(),
                _ => finite.fold(f64::NEG_INFINITY, f64::max),
            };
            return Self {
                median: if count == 0 { 0.0 } else { value },
                mad: 0.0,
                count,
                confidence: if count == 0 {
                    Confidence::Empty
                } else {
                    Confidence::High
                },
                samples,
            };
        }
        let med = median(&samples).unwrap_or(0.0);
        let spread = mad(&samples).unwrap_or(0.0);
        let count = samples.iter().filter(|v| v.is_finite()).count();
        Self {
            confidence: Confidence::classify(
                count,
                med,
                spread,
                rule.min_samples,
                rule.good_samples,
            ),
            samples,
            median: med,
            mad: spread,
            count,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// A binned 2-D table: `cells[row][col]` where rows follow the Y axis and
/// columns the X axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableGrid {
    pub x_axis: AxisSpec,
    pub y_axis: AxisSpec,
    pub cells: Vec<Vec<CellStats>>,
    pub rule: ConfidenceRule,
}

impl TableGrid {
    /// Bin `(x, y, value)` triples. Out-of-axis points are skipped (callers
    /// that need to count them use [`AxisSpec::bin_index`] first).
    pub fn build<I>(x_axis: AxisSpec, y_axis: AxisSpec, points: I, rule: ConfidenceRule) -> Self
    where
        I: IntoIterator<Item = (f64, f64, f64)>,
    {
        Self::build_with(x_axis, y_axis, points, rule, Aggregate::Median)
    }

    /// [`TableGrid::build`] with the cells aggregated by `how`.
    pub fn build_with<I>(
        x_axis: AxisSpec,
        y_axis: AxisSpec,
        points: I,
        rule: ConfidenceRule,
        how: Aggregate,
    ) -> Self
    where
        I: IntoIterator<Item = (f64, f64, f64)>,
    {
        let cols = x_axis.bins();
        let rows = y_axis.bins();
        let mut buckets: Vec<Vec<Vec<f64>>> = vec![vec![Vec::new(); cols]; rows];
        for (x, y, v) in points {
            if let (Some(c), Some(r)) = (x_axis.bin_index(x), y_axis.bin_index(y))
                && v.is_finite()
            {
                buckets[r][c].push(v);
            }
        }
        let cells = buckets
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|s| CellStats::aggregate(s, rule, how))
                    .collect()
            })
            .collect();
        Self {
            x_axis,
            y_axis,
            cells,
            rule,
        }
    }

    /// Replace every cell's confidence with the [`AbsoluteRule`] tier of the same cell in
    /// `primary` (and `dwell`, summed). The grids must share axes.
    pub fn apply_absolute_confidence(
        &mut self,
        primary: &TableGrid,
        dwell: Option<&TableGrid>,
        rule: AbsoluteRule,
    ) {
        for (r, row) in self.cells.iter_mut().enumerate() {
            for (c, cell) in row.iter_mut().enumerate() {
                // No primary value (no target channel, so no correction): keep the measure's own
                // tier, or measured lambda would show data under an Empty tier.
                let Some(p) = primary.cell(r, c).filter(|p| !p.is_empty()) else {
                    continue;
                };
                let dwell_s = dwell.and_then(|d| d.cell(r, c)).map_or(f64::INFINITY, |d| {
                    d.samples.iter().filter(|v| v.is_finite()).sum()
                });
                cell.confidence = rule.classify(p.count, dwell_s, p.mad);
            }
        }
    }

    pub fn rows(&self) -> usize {
        self.cells.len()
    }

    pub fn cols(&self) -> usize {
        self.cells.first().map_or(0, Vec::len)
    }

    pub fn cell(&self, row: usize, col: usize) -> Option<&CellStats> {
        self.cells.get(row).and_then(|r| r.get(col))
    }

    /// Number of non-empty cells and number at `High` confidence.
    pub fn coverage(&self) -> (usize, usize) {
        let mut filled = 0;
        let mut high = 0;
        for c in self.cells.iter().flatten() {
            if !c.is_empty() {
                filled += 1;
            }
            if c.confidence == Confidence::High {
                high += 1;
            }
        }
        (filled, high)
    }

    /// Min and max of the non-empty cell medians, for colour scaling.
    pub fn value_range(&self) -> Option<(f64, f64)> {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for c in self.cells.iter().flatten().filter(|c| !c.is_empty()) {
            lo = lo.min(c.median);
            hi = hi.max(c.median);
        }
        if lo.is_finite() && hi.is_finite() {
            Some((lo, hi))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_bin_matches_floor_semantics() {
        assert_eq!(uniform_bin(0.0, 0.0, 10.0, 10), 0);
        assert_eq!(uniform_bin(9.99, 0.0, 10.0, 10), 9);
        assert_eq!(uniform_bin(10.0, 0.0, 10.0, 10), 9);
        assert_eq!(uniform_bin(-5.0, 0.0, 10.0, 10), 0);
        assert_eq!(uniform_bin(5.0, 0.0, 0.0, 10), 0);
        assert_eq!(uniform_bin(5.0, 0.0, 10.0, 0), 0);
    }

    #[test]
    fn bin_index_is_lower_edge_inclusive() {
        let axis = AxisSpec::new("RPM", "", vec![1000.0, 2000.0, 3000.0]);
        assert_eq!(axis.bins(), 2);
        assert_eq!(axis.bin_index(1000.0), Some(0));
        assert_eq!(axis.bin_index(1999.9), Some(0));
        assert_eq!(axis.bin_index(2000.0), Some(1));
        assert_eq!(axis.bin_index(3000.0), None);
        assert_eq!(axis.bin_index(999.0), None);
        assert_eq!(axis.bin_index(f64::NAN), None);
    }

    #[test]
    fn edges_are_sorted_deduped_and_capped() {
        let axis = AxisSpec::new("x", "", vec![3.0, 1.0, 2.0, 2.0, f64::NAN]);
        assert_eq!(axis.edges, vec![1.0, 2.0, 3.0]);
        let big: Vec<f64> = (0..200).map(|i| i as f64).collect();
        let axis = AxisSpec::new("x", "", big);
        assert_eq!(axis.bins(), MAX_BINS_PER_AXIS);
    }

    #[test]
    fn edges_round_trip_text() {
        let axis = AxisSpec::new("MAP", "kPa", vec![20.0, 30.5, 40.0]);
        assert_eq!(axis.edges_text(), "20, 30.5, 40");
        assert_eq!(
            AxisSpec::parse_edges("40, 20 30.5;40"),
            Some(vec![20.0, 30.5, 40.0])
        );
        assert_eq!(AxisSpec::parse_edges("40"), None);
        assert_eq!(AxisSpec::parse_edges("abc"), None);
        assert_eq!(axis.header(), "MAP (kPa)");
    }

    #[test]
    fn from_data_snaps_to_step_and_caps_bins() {
        let rpm: Vec<f64> = (0..1000).map(|i| 1100.0 + i as f64 * 4.0).collect();
        let axis = AxisSpec::from_data("RPM", "", &rpm, 500.0, &[0.0, 8000.0]);
        assert_eq!(axis.edges[0], 1000.0);
        assert_eq!(*axis.edges.last().unwrap(), 5500.0);
        assert!(axis.bins() <= MAX_BINS_PER_AXIS);
        let flat = vec![50.0; 10];
        let axis = AxisSpec::from_data("MAP", "kPa", &flat, 10.0, &[0.0, 100.0]);
        assert_eq!(axis.edges, vec![0.0, 100.0]);
        let fine: Vec<f64> = (0..10000).map(|i| i as f64).collect();
        let axis = AxisSpec::from_data("x", "", &fine, 1.0, &[0.0, 1.0]);
        assert!(axis.bins() <= MAX_BINS_PER_AXIS);
    }

    #[test]
    fn confidence_tiers() {
        let rule = ConfidenceRule::default();
        assert_eq!(
            CellStats::from_samples(vec![], rule).confidence,
            Confidence::Empty
        );
        assert_eq!(
            CellStats::from_samples(vec![100.0, 110.0], rule).confidence,
            Confidence::Low
        );
        assert_eq!(
            CellStats::from_samples(vec![100.0, 110.0, 105.0], rule).confidence,
            Confidence::Medium
        );
        let tight: Vec<f64> = (0..8).map(|i| 100.0 + i as f64).collect();
        assert_eq!(
            CellStats::from_samples(tight, rule).confidence,
            Confidence::High
        );
        let wide: Vec<f64> = vec![10.0, 100.0, 200.0, 300.0, 400.0, 500.0, 600.0, 700.0];
        assert_eq!(
            CellStats::from_samples(wide, rule).confidence,
            Confidence::Low
        );
    }

    #[test]
    fn grid_build_and_coverage() {
        let x = AxisSpec::new("RPM", "", vec![1000.0, 2000.0, 3000.0]);
        let y = AxisSpec::new("MAP", "kPa", vec![30.0, 50.0, 70.0]);
        let points = vec![
            (1500.0, 40.0, 100.0),
            (1500.0, 40.0, 120.0),
            (1500.0, 40.0, 110.0),
            (2500.0, 60.0, 80.0),
            (9999.0, 40.0, 1.0), // out of axis
            (1500.0, 40.0, f64::NAN),
        ];
        let grid = TableGrid::build(x, y, points, ConfidenceRule::default());
        assert_eq!(grid.rows(), 2);
        assert_eq!(grid.cols(), 2);
        let c = grid.cell(0, 0).unwrap();
        assert_eq!(c.count, 3);
        assert_eq!(c.median, 110.0);
        assert_eq!(grid.cell(1, 1).unwrap().count, 1);
        assert_eq!(grid.coverage(), (2, 0));
        assert_eq!(grid.value_range(), Some((80.0, 110.0)));
    }

    #[test]
    fn breakpoint_axis_centres_bins_on_breakpoints() {
        let a = AxisSpec::from_breakpoints("RPM", "", &[1000.0, 2000.0, 4000.0]).unwrap();
        assert_eq!(a.edges, vec![500.0, 1500.0, 3000.0, 5000.0]);
        assert_eq!(a.bins(), 3);
        assert_eq!(a.label_value(2), 4000.0);
        // Nearest breakpoint wins; a midpoint goes to the upper bin (lower-edge inclusive).
        assert_eq!(a.bin_index(1400.0), Some(0));
        assert_eq!(a.bin_index(1500.0), Some(1));
        assert_eq!(a.bin_index(3100.0), Some(2));
        // Open outer edges clamp like the ECU lookup.
        assert_eq!(a.bin_index(-50.0), Some(0));
        assert_eq!(a.bin_index(9000.0), Some(2));
        assert_eq!(a.bin_index(f64::NAN), None);
    }

    #[test]
    fn breakpoint_axis_accepts_descending_and_refuses_bad_input() {
        let a = AxisSpec::from_breakpoints("MAP", "kPa", &[200.0, 100.0, 50.0]).unwrap();
        assert_eq!(a.breakpoints, vec![50.0, 100.0, 200.0]);
        assert!(AxisSpec::from_breakpoints("x", "", &[1.0]).is_err());
        assert!(AxisSpec::from_breakpoints("x", "", &[1.0, 2.0, 1.0]).is_err());
        assert!(AxisSpec::from_breakpoints("x", "", &[1.0, f64::INFINITY]).is_err());
        let many: Vec<f64> = (0..=MAX_BINS_PER_AXIS).map(|i| i as f64).collect();
        assert!(AxisSpec::from_breakpoints("x", "", &many).is_err());
        let max: Vec<f64> = (0..MAX_BINS_PER_AXIS).map(|i| i as f64).collect();
        assert_eq!(
            AxisSpec::from_breakpoints("x", "", &max).unwrap().bins(),
            MAX_BINS_PER_AXIS
        );
    }

    #[test]
    fn edge_axes_stay_closed_and_label_by_lower_edge() {
        let a = AxisSpec::new("x", "", vec![0.0, 10.0, 20.0]);
        assert!(!a.open_ends);
        assert_eq!(a.bin_index(25.0), None);
        assert_eq!(a.label_value(1), 10.0);
    }
}

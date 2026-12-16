//! Strict parser for a fuel (or any) table pasted from ECU software, and the writer that puts
//! a changed table back in the same layout.
//!
//! A table copied out of NSP, PCLink or TunerStudio comes back through this module when the user
//! pastes a corrected table into the ECU, so it refuses anything it cannot read exactly instead
//! of guessing (design `docs/plans/2026-12-12-fuel-correction.md`, PR A):
//!
//! - a row whose width differs from the others, or a cell that is not a number, is an error
//!   naming the row and column (the old histogram paste dropped such cells, shifting the rest of
//!   the row left);
//! - the decimal mark is detected (`.` or `,`) and kept, so `0,95` is 0.95, not 95;
//! - the axes must be there: a first row of column breakpoints (with or without a corner cell)
//!   and a first column of row breakpoints, each strictly ascending or descending;
//! - axis order, separators, line ending, corner text and each value's decimal places are kept,
//!   so [`PastedGrid::render`] with unchanged values gives back the pasted text.
//!
//! Orientation is the user's choice ([`PastedGrid::transpose`]): by default the column axis is X
//! (RPM) and the row axis is Y (load), which is how NSP, PCLink and TunerStudio show a fuel
//! table; Link and Haltech allow the axes to be swapped.

use super::binning::MAX_BINS_PER_AXIS;

/// Standard atmosphere in kPa, the offset between absolute and gauge pressure.
pub const STANDARD_ATMOSPHERE_KPA: f64 = 101.325;

/// The field separator of the pasted text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldSep {
    Tab,
    Semicolon,
    Comma,
    /// One or more spaces. Written back as a tab.
    Whitespace,
}

impl FieldSep {
    fn as_str(self) -> &'static str {
        match self {
            Self::Tab | Self::Whitespace => "\t",
            Self::Semicolon => ";",
            Self::Comma => ",",
        }
    }
}

/// Everything needed to write a table back in the layout it was pasted in.
#[derive(Clone, Debug, PartialEq)]
pub struct PasteFormat {
    pub sep: FieldSep,
    /// `.` or `,`.
    pub decimal: char,
    pub crlf: bool,
    pub trailing_newline: bool,
    /// Every line ended with a separator (an empty last cell).
    pub trailing_sep: bool,
    /// The corner cell's text, when the axis row had one.
    pub corner: Option<String>,
    /// Axis cells as pasted.
    pub x_text: Vec<String>,
    pub y_text: Vec<String>,
    /// Decimal places of each value as pasted (`None` for exponent notation).
    pub decimals: Vec<Vec<Option<usize>>>,
    /// Each value's text as pasted; an unchanged value is written back exactly so.
    pub cells: Vec<Vec<String>>,
}

/// A table as pasted: values in pasted row and column order, with its axes.
#[derive(Clone, Debug, PartialEq)]
pub struct PastedGrid {
    /// The first row's breakpoints, left to right as pasted.
    pub col_breakpoints: Vec<f64>,
    /// The first column's breakpoints, top to bottom as pasted.
    pub row_breakpoints: Vec<f64>,
    /// `values[row][col]` in pasted order.
    pub values: Vec<Vec<f64>>,
    pub format: PasteFormat,
    /// Use the row axis as X and the column axis as Y.
    pub transpose: bool,
    /// The tune table this grid was built from (`crate::tune`), `None` for a paste.
    pub tune_table: Option<String>,
}

/// What a pasted axis is in, relative to the logged channel it is binned against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AxisUnitMap {
    /// The pasted breakpoints are in the log channel's unit.
    #[default]
    Same,
    /// Pasted absolute kPa, log in gauge kPa (Haltech `Manifold Pressure` in UltraLog).
    KpaAbsToGauge,
    /// Pasted gauge kPa, log in absolute kPa.
    KpaGaugeToAbs,
    /// Pasted psi, log in kPa with the same reference (both gauge or both absolute).
    PsiToKpa,
    /// Pasted bar, log in kPa with the same reference.
    BarToKpa,
}

impl AxisUnitMap {
    pub const ALL: [AxisUnitMap; 5] = [
        AxisUnitMap::Same,
        AxisUnitMap::KpaAbsToGauge,
        AxisUnitMap::KpaGaugeToAbs,
        AxisUnitMap::PsiToKpa,
        AxisUnitMap::BarToKpa,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Same => "Same unit as the log",
            Self::KpaAbsToGauge => "kPa absolute → log kPa gauge",
            Self::KpaGaugeToAbs => "kPa gauge → log kPa absolute",
            Self::PsiToKpa => "psi → log kPa",
            Self::BarToKpa => "bar → log kPa",
        }
    }

    /// Convert a pasted breakpoint into the log channel's unit.
    pub fn apply(self, v: f64) -> f64 {
        match self {
            Self::Same => v,
            Self::KpaAbsToGauge => v - STANDARD_ATMOSPHERE_KPA,
            Self::KpaGaugeToAbs => v + STANDARD_ATMOSPHERE_KPA,
            Self::PsiToKpa => v * 6.894_757,
            Self::BarToKpa => v * 100.0,
        }
    }

    /// Suggest a gauge / absolute mapping when the pasted breakpoints and the logged data are
    /// plainly on different pressure references. `None` when nothing looks wrong.
    ///
    /// UltraLog shows Haltech `Manifold Pressure` as gauge kPa (`x/10 - 101.3`), so a running
    /// engine's MAP median is below zero, while an ECU table axis in absolute kPa starts above
    /// zero. The reverse (a table that goes below zero against a log that never does) suggests
    /// the opposite mapping.
    pub fn suggest(breakpoints: &[f64], data: &[f64]) -> Option<Self> {
        let bp_min = breakpoints.iter().copied().fold(f64::INFINITY, f64::min);
        let median = super::stats::median(data)?;
        let data_min = super::stats::percentile(data, 1.0)?;
        if !bp_min.is_finite() {
            return None;
        }
        let candidate = if bp_min >= 0.0 && median < 0.0 {
            Self::KpaAbsToGauge
        } else if bp_min < 0.0 && data_min >= 0.0 && median > 50.0 {
            Self::KpaGaugeToAbs
        } else {
            return None;
        };
        // Only when the map plainly fits the data better. RPM breakpoints against a gauge MAP
        // log (a load axis across the top) pass the sign test but not this one.
        let outside = |bps: &[f64]| {
            super::AxisSpec::from_breakpoints("", "", bps)
                .map(|a| fraction_outside(&a, data))
                .unwrap_or(1.0)
        };
        let mapped: Vec<f64> = breakpoints.iter().map(|&b| candidate.apply(b)).collect();
        (outside(&mapped) + 0.2 < outside(breakpoints)).then_some(candidate)
    }
}

/// Parse a table copied from ECU software. See the module docs for what is refused.
pub fn parse_table(text: &str) -> Result<PastedGrid, String> {
    let text = text.trim_start_matches('\u{FEFF}');
    let crlf = text.contains("\r\n");
    let trailing_newline = text.ends_with('\n');
    let mut lines: Vec<&str> = text.lines().collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if lines.len() < 3 {
        return Err("Paste a table with its axes: an axis row and at least two rows".to_string());
    }
    if let Some(i) = lines.iter().position(|l| l.trim().is_empty()) {
        return Err(format!("Line {} is empty", i + 1));
    }

    let has = |c: char| lines.iter().any(|l| l.contains(c));
    let sep = if has('\t') {
        FieldSep::Tab
    } else if has(';') {
        FieldSep::Semicolon
    } else if has(',') && (has('.') || !lines.iter().any(|l| l.trim().contains(' '))) {
        FieldSep::Comma
    } else {
        FieldSep::Whitespace
    };

    let split = |line: &str| -> Vec<String> {
        match sep {
            FieldSep::Whitespace => line.split_whitespace().map(str::to_string).collect(),
            _ => line
                .split(sep.as_str())
                .map(|c| c.trim().to_string())
                .collect(),
        }
    };
    let mut rows: Vec<Vec<String>> = lines.iter().map(|l| split(l)).collect();

    // An empty last cell on every line is a trailing separator, not a column.
    let trailing_sep = sep != FieldSep::Whitespace
        && rows
            .iter()
            .all(|r| r.len() > 1 && r.last().is_some_and(String::is_empty));
    if trailing_sep {
        for r in &mut rows {
            r.pop();
        }
    }

    let decimal = if sep == FieldSep::Comma {
        '.'
    } else {
        // The corner cell is text (`Fuel Tbl.`), not a number: leave it out.
        let has_corner = rows[0].len() == rows.get(1).map_or(0, Vec::len);
        let any = |c: char| {
            rows.iter()
                .enumerate()
                .flat_map(|(i, r)| r.iter().skip(usize::from(i == 0 && has_corner)))
                .any(|cell| cell.contains(c))
        };
        match (any('.'), any(',')) {
            (true, true) => {
                return Err(
                    "The table mixes '.' and ',' as decimal marks; copy it again".to_string(),
                );
            }
            (false, true) => ',',
            _ => '.',
        }
    };
    let number = |cell: &str| -> Option<f64> {
        let s = if decimal == ',' {
            cell.replace(',', ".")
        } else {
            cell.to_string()
        };
        s.parse::<f64>().ok().filter(|v| v.is_finite())
    };

    let width = rows[1].len();
    for (i, r) in rows.iter().enumerate().skip(1) {
        if r.len() != width {
            return Err(format!(
                "Row {} has {} cells but row 2 has {}; the table must be rectangular",
                i + 1,
                r.len(),
                width
            ));
        }
    }
    if width < 3 {
        return Err("The table needs at least two columns besides the row axis".to_string());
    }

    // Axis row: with a corner cell (same width as the data rows, first cell empty or text) or
    // without (one cell shorter).
    let head = &rows[0];
    let (corner, x_text): (Option<String>, Vec<String>) = if head.len() == width {
        if number(&head[0]).is_some() {
            return Err(
                "No axes found: the first row and column must be the table's \
                 breakpoints, with an empty or text corner cell. Copy the table with its axes"
                    .to_string(),
            );
        }
        (Some(head[0].clone()), head[1..].to_vec())
    } else if head.len() + 1 == width {
        (None, head.clone())
    } else {
        return Err(format!(
            "The axis row has {} cells but the table rows have {}",
            head.len(),
            width
        ));
    };

    let col_breakpoints = x_text
        .iter()
        .enumerate()
        .map(|(c, cell)| {
            number(cell)
                .ok_or_else(|| format!("Column breakpoint {} ('{}') is not a number", c + 1, cell))
        })
        .collect::<Result<Vec<f64>, String>>()?;

    let mut row_breakpoints = Vec::with_capacity(rows.len() - 1);
    let mut y_text = Vec::with_capacity(rows.len() - 1);
    let mut values = Vec::with_capacity(rows.len() - 1);
    let mut decimals = Vec::with_capacity(rows.len() - 1);
    let mut cells = Vec::with_capacity(rows.len() - 1);
    for (i, r) in rows.iter().enumerate().skip(1) {
        let y = number(&r[0])
            .ok_or_else(|| format!("Row {} breakpoint ('{}') is not a number", i + 1, r[0]))?;
        row_breakpoints.push(y);
        y_text.push(r[0].clone());
        let mut row = Vec::with_capacity(width - 1);
        let mut dec = Vec::with_capacity(width - 1);
        for (c, cell) in r.iter().enumerate().skip(1) {
            let v = number(cell).ok_or_else(|| {
                format!(
                    "Row {}, column {} ('{}') is not a number",
                    i + 1,
                    c + 1,
                    cell
                )
            })?;
            row.push(v);
            dec.push(decimal_places(cell, decimal));
        }
        values.push(row);
        decimals.push(dec);
        cells.push(r[1..].to_vec());
    }

    refuse_thousands_separators(&x_text, &y_text, &cells, decimal)?;

    check_axis("column", &col_breakpoints)?;
    check_axis("row", &row_breakpoints)?;

    Ok(PastedGrid {
        col_breakpoints,
        row_breakpoints,
        values,
        format: PasteFormat {
            sep,
            decimal,
            crlf,
            trailing_newline,
            trailing_sep,
            corner,
            x_text,
            y_text,
            decimals,
            cells,
        },
        transpose: false,
        tune_table: None,
    })
}

/// Refuse a table whose axes may use a thousands separator: every axis cell with the decimal mark
/// has exactly three digits after it and a non-zero whole part (`1,000`, `2.500`), and no value
/// uses the mark. Read as decimals such an axis is 1, 2, 3 and every sample would clamp into the
/// last cell.
fn refuse_thousands_separators(
    x_text: &[String],
    y_text: &[String],
    cells: &[Vec<String>],
    decimal: char,
) -> Result<(), String> {
    let marked: Vec<&String> = x_text
        .iter()
        .chain(y_text)
        .filter(|c| c.contains(decimal))
        .collect();
    if marked.is_empty() || cells.iter().flatten().any(|c| c.contains(decimal)) {
        return Ok(());
    }
    let grouped = marked.iter().all(|c| {
        c.split_once(decimal).is_some_and(|(whole, frac)| {
            let whole = whole.trim_start_matches(['-', '+']);
            frac.len() == 3
                && frac.chars().all(|ch| ch.is_ascii_digit())
                && !whole.is_empty()
                && whole.chars().all(|ch| ch.is_ascii_digit())
                && !whole.trim_start_matches('0').is_empty()
        })
    });
    if grouped {
        return Err(format!(
            "An axis value such as '{}' may use '{decimal}' as a thousands separator. Copy the \
             table again without digit grouping",
            marked[0]
        ));
    }
    Ok(())
}

fn check_axis(name: &str, bps: &[f64]) -> Result<(), String> {
    if bps.len() < 2 {
        return Err(format!("The {name} axis needs at least two breakpoints"));
    }
    if bps.len() > MAX_BINS_PER_AXIS {
        return Err(format!(
            "The {name} axis has {} breakpoints; UltraLog supports at most {}",
            bps.len(),
            MAX_BINS_PER_AXIS
        ));
    }
    let up = bps.windows(2).all(|w| w[1] > w[0]);
    let down = bps.windows(2).all(|w| w[1] < w[0]);
    if !up && !down {
        return Err(format!(
            "The {name} axis is not in strictly ascending or descending order"
        ));
    }
    Ok(())
}

fn decimal_places(cell: &str, decimal: char) -> Option<usize> {
    if cell.contains(['e', 'E']) {
        return None;
    }
    Some(cell.split_once(decimal).map_or(0, |(_, frac)| frac.len()))
}

/// Format a value with the given decimal places and mark; never `-0`.
fn format_value(v: f64, decimals: Option<usize>, decimal: char) -> String {
    let mut s = match decimals {
        Some(d) => format!("{v:.d$}"),
        None => format!("{v}"),
    };
    if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') {
        s.remove(0);
    }
    if decimal == ',' {
        s = s.replace('.', ",");
    }
    s
}

/// Map an ascending bin index onto a pasted axis index.
fn pasted_index(bps: &[f64], ascending_index: usize) -> usize {
    if bps.len() >= 2 && bps[1] < bps[0] {
        bps.len() - 1 - ascending_index
    } else {
        ascending_index
    }
}

impl PastedGrid {
    /// X breakpoints as pasted (column axis, or row axis when transposed).
    pub fn x_breakpoints(&self) -> &[f64] {
        if self.transpose {
            &self.row_breakpoints
        } else {
            &self.col_breakpoints
        }
    }

    /// Y breakpoints as pasted.
    pub fn y_breakpoints(&self) -> &[f64] {
        if self.transpose {
            &self.col_breakpoints
        } else {
            &self.row_breakpoints
        }
    }

    /// X breakpoint text as pasted, in ascending breakpoint order.
    pub fn x_labels_ascending(&self) -> Vec<String> {
        let (text, bps) = if self.transpose {
            (&self.format.y_text, &self.row_breakpoints)
        } else {
            (&self.format.x_text, &self.col_breakpoints)
        };
        (0..bps.len())
            .map(|k| text[pasted_index(bps, k)].clone())
            .collect()
    }

    /// Y breakpoint text as pasted, in ascending breakpoint order.
    pub fn y_labels_ascending(&self) -> Vec<String> {
        let (text, bps) = if self.transpose {
            (&self.format.x_text, &self.col_breakpoints)
        } else {
            (&self.format.y_text, &self.row_breakpoints)
        };
        (0..bps.len())
            .map(|k| text[pasted_index(bps, k)].clone())
            .collect()
    }

    /// `(cols, rows)` of the X × Y grid.
    pub fn size(&self) -> (usize, usize) {
        (self.x_breakpoints().len(), self.y_breakpoints().len())
    }

    /// Pasted `(row, col)` of the cell at ascending X bin `xi` and ascending Y bin `yi`.
    fn pasted_cell(&self, xi: usize, yi: usize) -> (usize, usize) {
        if self.transpose {
            (
                pasted_index(&self.row_breakpoints, xi),
                pasted_index(&self.col_breakpoints, yi),
            )
        } else {
            (
                pasted_index(&self.row_breakpoints, yi),
                pasted_index(&self.col_breakpoints, xi),
            )
        }
    }

    /// The value at ascending X bin `xi` and ascending Y bin `yi`.
    pub fn value(&self, xi: usize, yi: usize) -> f64 {
        let (r, c) = self.pasted_cell(xi, yi);
        self.values[r][c]
    }

    /// The values as `[y][x]`, both ascending (the histogram's grid order).
    pub fn ascending_grid(&self) -> Vec<Vec<f64>> {
        let (cols, rows) = self.size();
        (0..rows)
            .map(|y| (0..cols).map(|x| self.value(x, y)).collect())
            .collect()
    }

    /// The values only, in pasted row and column order, tab-separated: what TunerStudio's table
    /// editor takes on paste (tune design Q2). Values as in [`Self::render`].
    pub fn render_values(&self, f: impl Fn(usize, usize, f64) -> f64) -> String {
        let full = self.render(f);
        let eol = if self.format.crlf { "\r\n" } else { "\n" };
        let sep = self.format.sep.as_str();
        let mut out: Vec<String> = Vec::new();
        for line in full.split(eol).skip(1).filter(|l| !l.is_empty()) {
            let cells: Vec<&str> = line.split(sep).skip(1).filter(|c| !c.is_empty()).collect();
            out.push(cells.join("\t"));
        }
        out.join("\n") + "\n"
    }

    /// Write the table back in its pasted layout, with each value replaced by `f(xi, yi, old)`
    /// (ascending bin indices). Axes, corner, separators, decimal mark, decimal places and line
    /// endings are kept, so `render(|_, _, v| v)` gives back the pasted text.
    pub fn render(&self, f: impl Fn(usize, usize, f64) -> f64) -> String {
        let fmt = &self.format;
        let sep = fmt.sep.as_str();
        let eol = if fmt.crlf { "\r\n" } else { "\n" };
        let mut lines: Vec<String> = Vec::with_capacity(self.values.len() + 1);
        // A changed value gets the table's largest decimal places, so a cell pasted as `100`
        // beside `99.5` is not rounded to a whole number.
        let places = fmt
            .decimals
            .iter()
            .flatten()
            .flatten()
            .copied()
            .max()
            .unwrap_or(2);

        let mut head: Vec<String> = Vec::new();
        if let Some(corner) = &fmt.corner {
            head.push(corner.clone());
        }
        head.extend(fmt.x_text.iter().cloned());
        lines.push(head.join(sep));

        // Inverse of `pasted_cell`: pasted (row, col) -> ascending (xi, yi).
        let asc = |bps: &[f64], pasted: usize| pasted_index(bps, pasted);
        for (r, row) in self.values.iter().enumerate() {
            let mut cells = Vec::with_capacity(row.len() + 1);
            cells.push(fmt.y_text[r].clone());
            for (c, &old) in row.iter().enumerate() {
                let (xi, yi) = if self.transpose {
                    (asc(&self.row_breakpoints, r), asc(&self.col_breakpoints, c))
                } else {
                    (asc(&self.col_breakpoints, c), asc(&self.row_breakpoints, r))
                };
                let new = f(xi, yi, old);
                let text = if new == old {
                    fmt.cells[r][c].clone()
                } else {
                    format_value(new, Some(places), fmt.decimal)
                };
                cells.push(text);
            }
            lines.push(cells.join(sep));
        }
        let mut out = String::new();
        for (i, line) in lines.iter().enumerate() {
            out.push_str(line);
            if fmt.trailing_sep {
                out.push_str(sep);
            }
            if i + 1 < lines.len() || fmt.trailing_newline {
                out.push_str(eol);
            }
        }
        out
    }
}

/// Fraction of finite `data` outside the axis's outer edges (half a step beyond the first and
/// last breakpoint). A large fraction means the pasted axis does not match the logged channel,
/// most often a gauge / absolute pressure mix-up.
pub fn fraction_outside(axis: &super::AxisSpec, data: &[f64]) -> f64 {
    let (Some(&lo), Some(&hi)) = (axis.edges.first(), axis.edges.last()) else {
        return 0.0;
    };
    let (mut outside, mut total) = (0usize, 0usize);
    for &v in data.iter().filter(|v| v.is_finite()) {
        total += 1;
        if v < lo || v > hi {
            outside += 1;
        }
    }
    if total == 0 {
        0.0
    } else {
        outside as f64 / total as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NSP-style: tab separated, corner text, RPM across, MAP down ascending.
    const NSP: &str = "kPa\\RPM\t1000\t2000\t3000\n\
                       50\t40.5\t42.0\t44.25\n\
                       100\t60.0\t62.5\t65.00\n";

    /// TunerStudio-style: load descending (high load on top), no corner, no trailing newline.
    const TS: &str = "\t500\t1500\t2500\n200\t90\t95\t99\n100\t60\t62\t64\n30\t20\t21\t22";

    #[test]
    fn round_trips_byte_identical() {
        for text in [
            NSP,
            TS,
            "\t1000\t2000\r\n50\t1.0\t2.0\r\n100\t3.0\t4.0\r\n",
            "1000;2000;3000\n50;0,95;0,975;1,00\n100;0,90;0,92;0,945\n",
            "x\t1\t2\t\n10\t1.5\t2.5\t\n20\t3.5\t4.5\t\n",
        ] {
            let g = parse_table(text).unwrap();
            assert_eq!(g.render(|_, _, v| v), text, "round trip of {text:?}");
        }
    }

    #[test]
    fn axes_and_values_in_ascending_order() {
        let g = parse_table(NSP).unwrap();
        assert_eq!(g.x_breakpoints(), &[1000.0, 2000.0, 3000.0]);
        assert_eq!(g.y_breakpoints(), &[50.0, 100.0]);
        assert_eq!(g.value(2, 1), 65.0);

        let t = parse_table(TS).unwrap();
        assert_eq!(t.y_breakpoints(), &[200.0, 100.0, 30.0]);
        // Ascending Y bin 0 is the 30 kPa row, which TunerStudio pasted last.
        assert_eq!(t.value(0, 0), 20.0);
        assert_eq!(t.value(2, 2), 99.0);
        assert_eq!(t.y_labels_ascending(), vec!["30", "100", "200"]);
        assert_eq!(
            t.ascending_grid(),
            vec![
                vec![20.0, 21.0, 22.0],
                vec![60.0, 62.0, 64.0],
                vec![90.0, 95.0, 99.0]
            ]
        );
    }

    #[test]
    fn decimal_comma_is_read_and_written_back() {
        let text = "1000;2000\n50;0,95;0,975\n100;0,90;0,92\n";
        let g = parse_table(text).unwrap();
        assert_eq!(g.format.decimal, ',');
        assert_eq!(g.value(0, 0), 0.95);
        let out = g.render(|_, _, v| v * 2.0);
        assert_eq!(out, "1000;2000\n50;1,900;1,950\n100;1,800;1,840\n");
    }

    #[test]
    fn render_maps_changes_to_the_pasted_cell() {
        let g = parse_table(TS).unwrap();
        // Change only ascending (x=0, y=0): the 500 rpm / 30 kPa cell, pasted last row.
        let out = g.render(|x, y, v| if (x, y) == (0, 0) { 25.0 } else { v });
        assert_eq!(
            out,
            "\t500\t1500\t2500\n200\t90\t95\t99\n100\t60\t62\t64\n30\t25\t21\t22"
        );
    }

    #[test]
    fn transpose_swaps_axes_but_not_layout() {
        let mut g = parse_table(NSP).unwrap();
        g.transpose = true;
        assert_eq!(g.x_breakpoints(), &[50.0, 100.0]);
        assert_eq!(g.y_breakpoints(), &[1000.0, 2000.0, 3000.0]);
        assert_eq!(g.size(), (2, 3));
        // x = 100 kPa (ascending 1), y = 3000 rpm (ascending 2).
        assert_eq!(g.value(1, 2), 65.0);
        let out = g.render(|x, y, v| if (x, y) == (1, 2) { 70.0 } else { v });
        assert!(out.contains("100\t60.0\t62.5\t70.00"));
    }

    #[test]
    fn refuses_what_it_cannot_read_exactly() {
        let err = |t: &str| parse_table(t).unwrap_err();
        assert!(err("\t1\t2\n10\t1\t2\n20\t1\n").contains("Row 3"));
        assert!(err("\t1\t2\n10\t1\tx\n20\t1\t2\n").contains("column 3"));
        assert!(err("1\t2\t3\n10\t1\t2\n20\t1\t2\n").contains("No axes"));
        assert!(err("\t1\t3\t2\n10\t1\t2\t3\n20\t1\t2\t3\n").contains("order"));
        assert!(err("\t1.5\t2\n10\t1,5\t2\n20\t1\t2\n").contains("decimal"));
        assert!(err("\t1\t2\n10\t1\t2\n").contains("two rows"));
        assert!(err("\t1\t2\n10\t1\t2\n\n20\t1\t2\n").contains("empty"));
        let wide: String = (0..=MAX_BINS_PER_AXIS)
            .map(|i| format!("\t{i}"))
            .collect::<String>();
        let row: String = (0..=MAX_BINS_PER_AXIS).map(|_| "\t1").collect();
        assert!(err(&format!("{wide}\n1{row}\n2{row}\n")).contains("at most"));
    }

    #[test]
    fn whitespace_and_comma_separated_tables() {
        let g = parse_table("rpm 1000 2000\n50 1.5 2.5\n100 3.5 4.5\n").unwrap();
        assert_eq!(g.format.sep, FieldSep::Whitespace);
        assert_eq!(g.value(1, 1), 4.5);
        let c = parse_table(",1000,2000\n50,1.5,2.5\n100,3.5,4.5\n").unwrap();
        assert_eq!(c.format.sep, FieldSep::Comma);
        assert_eq!(
            c.render(|_, _, v| v),
            ",1000,2000\n50,1.5,2.5\n100,3.5,4.5\n"
        );
    }

    #[test]
    fn negative_zero_is_not_written() {
        assert_eq!(format_value(-0.001, Some(1), '.'), "0.0");
        assert_eq!(format_value(-1.25, Some(1), ','), "-1,2");
    }

    #[test]
    fn unit_map_suggestion_and_coverage() {
        let gauge_log = [-60.0, -40.0, -20.0, 10.0, 80.0];
        let abs_axis = [20.0, 60.0, 100.0, 200.0];
        assert_eq!(
            AxisUnitMap::suggest(&abs_axis, &gauge_log),
            Some(AxisUnitMap::KpaAbsToGauge)
        );
        assert_eq!(AxisUnitMap::suggest(&abs_axis, &[40.0, 90.0, 180.0]), None);
        assert_eq!(
            AxisUnitMap::suggest(&[-80.0, 0.0, 100.0], &[40.0, 90.0, 180.0]),
            Some(AxisUnitMap::KpaGaugeToAbs)
        );
        assert!((AxisUnitMap::KpaAbsToGauge.apply(101.325)).abs() < 1e-9);
        assert!((AxisUnitMap::PsiToKpa.apply(1.0) - 6.894_757).abs() < 1e-9);

        let axis = super::super::AxisSpec::from_breakpoints("MAP", "kPa", &abs_axis).unwrap();
        assert_eq!(fraction_outside(&axis, &gauge_log), 0.6);
    }

    #[test]
    fn rpm_breakpoints_never_get_a_pressure_map() {
        // A load axis across the top leaves RPM on the rows: same sign test, no better fit.
        let gauge_log = [-60.0, -40.0, -20.0, 10.0, 80.0];
        assert_eq!(
            AxisUnitMap::suggest(&[500.0, 1000.0, 2000.0, 4000.0, 7000.0], &gauge_log),
            None
        );
    }

    #[test]
    fn thousands_separators_are_refused() {
        let err = |t: &str| parse_table(t).unwrap_err();
        assert!(
            err("\t1,000\t2,000\t3,000\n30\t20\t22\t24\n60\t30\t32\t34\n").contains("thousands")
        );
        assert!(err("\t1.000\t2.000\n30\t20\t22\n60\t30\t32\n").contains("thousands"));
        // Real three-place decimals stay: a zero whole part, or values that use the mark.
        assert!(parse_table("\t0,850\t0,900\n30\t20\t22\n60\t30\t32\n").is_ok());
        assert!(parse_table("\t1,000\t2,000\n30\t20,5\t22\n60\t30\t32\n").is_ok());
        // A text corner with a dot does not count as a decimal mark.
        assert!(parse_table("Fuel Tbl.\t1000\t2000\n30\t20,5\t22\n60\t30\t32\n").is_ok());
    }

    #[test]
    fn changed_cells_use_the_tables_decimal_places() {
        let g = parse_table("\t1000\t2000\n30\t100\t99.5\n60\t1e2\t+5\n").unwrap();
        // Unchanged cells keep their text; a changed one gets one decimal place.
        assert_eq!(
            g.render(|x, y, v| if (x, y) == (0, 0) { 97.34 } else { v }),
            "\t1000\t2000\n30\t97.3\t99.5\n60\t1e2\t+5\n"
        );
    }
}

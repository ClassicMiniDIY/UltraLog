//! Generic delimited-text fallback parser.
//!
//! This is the last step of text format detection. It runs only when no named
//! parser claims the file, and it replaced the old "default to Haltech" branch,
//! which turned any unknown text file into an empty Haltech log or a cryptic
//! Haltech error.
//!
//! What it accepts:
//! - comma, semicolon, tab or pipe delimited text (sniffed, not assumed)
//! - a header row of column names, found within the first `MAX_HEADER_SEARCH`
//!   lines, so a short preamble (banner, export date, tune name) is skipped
//! - an optional units row directly under the header
//! - data rows where at least half of the fields are numbers
//!
//! Load-bearing behaviors:
//!
//! - **The time column is chosen by name first.** A column named `time`,
//!   `timestamp`, `elapsed`, `seconds`, ... (unit suffix ignored) wins. Only when
//!   no column has a time name does the first strictly increasing numeric column
//!   become the axis, and [`GenericMeta::time_column_by_name`] records that.
//!   No numeric time column at all is an error, never a silent row index.
//! - **The time unit is read, then assumed seconds.** A unit in the header
//!   (`Time (ms)`, `Time [s]`) or the units row wins; `HH:MM:SS(.fff)` clocks are
//!   seconds since midnight. Otherwise the unit is assumed to be seconds and
//!   [`GenericMeta::time_unit_assumed`] is set, so a caller can tell the user.
//!   This is the issue #80 / #95 bug class: never hard-code milliseconds.
//! - **Times are forced monotonic and start at zero.** A backwards step (a
//!   concatenated session, a clock wrap) adds an offset so the axis continues
//!   from the last row. Computed-channel time-shift lookups binary-search
//!   `times`.
//! - **Blank and non-numeric fields carry the last value forward** (0.0 before
//!   the first), the same rule as the Haltech, ECUMaster and MSL parsers, so
//!   columns keep alignment. A column with no number anywhere is dropped.
//! - **Known tune and project files are refused by name.** Users drop tune
//!   files into a log viewer. [`identify_non_log`] names the format so the error
//!   says "this is a tune, export a log instead" rather than a parse failure.

use serde::Serialize;
use std::borrow::Cow;
use std::error::Error;

use super::types::{Channel, Log, Meta, Parseable, Value};

/// How many leading lines may be searched for the header row.
const MAX_HEADER_SEARCH: usize = 50;

/// How many lines after the header are sampled to score a header candidate.
const SCORE_WINDOW: usize = 20;

/// Minimum number of numeric data rows a header candidate needs.
const MIN_DATA_ROWS: usize = 2;

/// Candidate delimiters, in tie-break order.
const DELIMITERS: &[char] = &[',', ';', '\t', '|'];

/// Header names (lowercased, unit suffix removed) that mark a time column.
const TIME_NAMES: &[&str] = &[
    "time",
    "timestamp",
    "time stamp",
    "elapsed",
    "elapsed time",
    "elapsed_time",
    "log time",
    "logtime",
    "seconds",
    "secs",
    "sec",
    "t",
    "zeit",
    "tiempo",
];

/// Generic log metadata.
#[derive(Clone, Debug, Default, Serialize)]
pub struct GenericMeta {
    /// Delimiter that was detected, as a display string ("," ";" "tab" "|")
    pub delimiter: String,
    /// Preamble lines found ahead of the header row
    pub preamble: Vec<String>,
    /// Name of the column used as the time axis
    pub time_column: String,
    /// True when the time column was picked by its name, false when it was the
    /// first strictly increasing numeric column
    pub time_column_by_name: bool,
    /// True when no time unit was found and seconds were assumed
    pub time_unit_assumed: bool,
    /// Whether a units row was found under the header
    pub has_units_row: bool,
    /// Columns dropped because they held no numeric value
    pub dropped_columns: Vec<String>,
}

/// A channel from a generic delimited log.
#[derive(Clone, Debug, Default, Serialize)]
pub struct GenericChannel {
    /// Column name with any `(unit)` / `[unit]` suffix removed
    pub name: String,
    /// Unit from the units row or the header suffix, else empty
    pub unit: String,
}

impl GenericChannel {
    /// Get the display unit
    pub fn unit(&self) -> &str {
        &self.unit
    }
}

/// Generic delimited-text parser.
pub struct Generic;

/// A file that is recognisably not a log. The message names the format.
pub fn identify_non_log(contents: &str) -> Option<&'static str> {
    let head: String = contents.chars().take(4096).collect();
    let trimmed = head.trim_start();
    let lower = trimmed.to_lowercase();

    if lower.contains("<msq") {
        return Some(
            "This is a TunerStudio tune file (.msq), not a log. \
             Record a datalog in TunerStudio and open the .msl or .mlg file instead.",
        );
    }
    if lower.contains("<maxxecusettingsfile") {
        return Some(
            "This is a MaxxECU tune file (.MaxxECU-save), not a log. \
             UltraLog cannot read MaxxECU logs yet. Please send a sample log through \
             a GitHub issue so support can be added.",
        );
    }
    if trimmed.starts_with("DTAMAPVER") {
        return Some(
            "This is a DTAfast map file, not a log. Save a log from DTASwin as text \
             and open that file instead.",
        );
    }
    if trimmed.starts_with("mapBins=") || lower.contains("\nrpmbins=") {
        return Some(
            "This is a MegaJolt configuration file (.mjlj), not a log. Open the \
             MJLJ_Log_*.csv file that the configurator writes instead.",
        );
    }
    if lower.starts_with("<?xml") || lower.starts_with("<!doctype") || lower.starts_with("<html") {
        return Some(
            "This is an XML or HTML document, not a log. If it is a tune or project \
             file, export a datalog as CSV from the ECU software instead.",
        );
    }
    None
}

/// Lines longer than this are never a header or data row candidate. A binary
/// file decoded as lossy text can have multi-megabyte "lines".
const MAX_LINE_LEN: usize = 64 * 1024;

/// Split one line on `delim`, honouring double-quoted fields. Fields borrow
/// from the line unless they were quoted, so a large file is not copied into
/// one `String` per cell.
fn split_fields(line: &str, delim: char) -> Vec<Cow<'_, str>> {
    if !line.contains('"') {
        return line.split(delim).map(|f| Cow::Borrowed(f.trim())).collect();
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if in_quotes && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => in_quotes = !in_quotes,
            c if c == delim && !in_quotes => {
                out.push(Cow::Owned(cur.trim().to_string()));
                cur.clear();
            }
            c => cur.push(c),
        }
    }
    out.push(Cow::Owned(cur.trim().to_string()));
    out
}

/// Parse a number, accepting a decimal comma when the delimiter is not a comma.
fn parse_number(field: &str, delim: char) -> Option<f64> {
    let f = field.trim();
    if f.is_empty() {
        return None;
    }
    if let Ok(v) = f.parse::<f64>() {
        return v.is_finite().then_some(v);
    }
    if delim != ','
        && f.matches(',').count() == 1
        && !f.contains('.')
        && let Ok(v) = f.replace(',', ".").parse::<f64>()
    {
        return v.is_finite().then_some(v);
    }
    None
}

/// Parse `HH:MM:SS(.fff)` or `MM:SS(.fff)` into seconds.
fn parse_clock(field: &str) -> Option<f64> {
    let parts: Vec<&str> = field.trim().split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let mut secs = 0.0;
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return None;
        }
        let v: f64 = p.parse().ok()?;
        // Only the last part may carry a fraction
        if i + 1 < parts.len() && p.contains('.') {
            return None;
        }
        secs = secs * 60.0 + v;
    }
    Some(secs)
}

/// Split `"Name (unit)"` or `"Name [unit]"` into name and unit.
fn split_name_unit(header: &str) -> (String, String) {
    let h = header.trim();
    for (open, close) in [('(', ')'), ('[', ']')] {
        if h.ends_with(close)
            && let Some(start) = h.rfind(open)
            && start > 0
        {
            let name = h[..start].trim().to_string();
            let unit = h[start + 1..h.len() - 1].trim().to_string();
            // `Lambda (Bank 1)` or `Speed (2)` is part of the name, not a unit
            let unit_like = !unit.is_empty()
                && unit.chars().count() <= 12
                && !unit.contains(char::is_whitespace)
                && !unit.chars().all(|c| c.is_ascii_digit());
            if !name.is_empty() && unit_like {
                return (name, unit);
            }
        }
    }
    (h.to_string(), String::new())
}

/// How a time unit converts to seconds: `seconds = value * mul / div`.
/// Two integers rather than one factor, because `0.3 - 0.1` in seconds is not
/// `0.2` while `(300 - 100) / 1000` is.
fn time_unit_scale(unit: &str) -> Option<(f64, f64)> {
    match unit.trim().to_lowercase().as_str() {
        "s" | "sec" | "secs" | "second" | "seconds" => Some((1.0, 1.0)),
        "ms" | "msec" | "msecs" | "millisecond" | "milliseconds" => Some((1.0, 1e3)),
        "us" | "µs" | "usec" | "microsecond" | "microseconds" => Some((1.0, 1e6)),
        "min" | "mins" | "minute" | "minutes" => Some((60.0, 1.0)),
        _ => None,
    }
}

/// Common unit spellings, lowercased, for recognising a units row.
const KNOWN_UNITS: &[&str] = &[
    "s", "sec", "secs", "seconds", "ms", "msec", "us", "min", "rpm", "kpa", "psi", "psig", "bar",
    "mbar", "hpa", "inhg", "%", "v", "mv", "a", "ma", "c", "f", "k", "degc", "degf", "deg", "°",
    "°c", "°f", "afr", "lambda", "λ", "km/h", "kmh", "kph", "mph", "m/s", "m/s2", "m/s²", "g",
    "hz", "l/h", "lph", "cc/min", "g/s", "mm", "m", "km", "mi", "nm", "lbft", "ft", "raw", "bool",
    "#", "-",
];

/// Whether a units-row cell looks like a unit: empty, a known spelling, or a
/// short token with a unit character in it (`%`, `/`, `°`).
fn looks_like_unit(cell: &str) -> bool {
    let c = cell.trim().to_lowercase();
    c.is_empty()
        || KNOWN_UNITS.contains(&c.as_str())
        || (c.chars().count() <= 10 && c.contains(['%', '/', '°']))
}

/// A units row: no time-named cell (that is a header), and at least half of
/// its non-empty cells look like units.
fn is_units_row(fields: &[Cow<str>]) -> bool {
    if fields
        .iter()
        .any(|f| is_time_name(split_name_unit(f).0.as_str()))
    {
        return false;
    }
    let non_empty: Vec<&Cow<str>> = fields.iter().filter(|f| !f.is_empty()).collect();
    if non_empty.is_empty() {
        return true;
    }
    let unitish = non_empty.iter().filter(|f| looks_like_unit(f)).count();
    unitish * 2 >= non_empty.len()
}

fn is_data_row(fields: &[Cow<str>], k: usize, delim: char) -> bool {
    fits(fields, k) && numeric_share(fields, delim) >= 0.5
}

fn is_time_name(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    TIME_NAMES.contains(&n.as_str())
}

/// The chosen header layout.
struct Layout {
    delim: char,
    header_idx: usize,
    has_units_row: bool,
}

/// Lines with line endings stripped. Empty lines are kept so indices match.
fn lines_of(contents: &str) -> Vec<&str> {
    contents.lines().map(|l| l.trim_end_matches('\r')).collect()
}

fn numeric_share(fields: &[Cow<str>], delim: char) -> f64 {
    if fields.is_empty() {
        return 0.0;
    }
    let n = fields
        .iter()
        .filter(|f| parse_number(f, delim).is_some() || parse_clock(f).is_some())
        .count();
    n as f64 / fields.len() as f64
}

/// A row "fits" a header with `k` fields when it has `k` fields, or `k + 1`
/// with an empty last one (a trailing delimiter).
fn fits(fields: &[Cow<str>], k: usize) -> bool {
    fields.len() == k || (fields.len() == k + 1 && fields[k].is_empty())
}

/// Find the delimiter and header row that explain the most numeric rows.
fn find_layout(lines: &[&str]) -> Option<Layout> {
    let mut best: Option<(usize, Layout)> = None;

    for &delim in DELIMITERS {
        for h in 0..lines.len().min(MAX_HEADER_SEARCH) {
            if lines[h].len() > MAX_LINE_LEN {
                continue;
            }
            let header = split_fields(lines[h], delim);
            let k = header.len();
            if k < 2 || header.iter().all(|f| f.is_empty()) {
                continue;
            }
            // A header is mostly names: at most a third of its fields numeric.
            if numeric_share(&header, delim) > 1.0 / 3.0 {
                continue;
            }

            // Optional units row: same width, mostly non-numeric
            let mut start = h + 1;
            let mut has_units = false;
            if let Some(next) = lines.get(h + 1) {
                let f = split_fields(next, delim);
                if fits(&f, k) && numeric_share(&f, delim) <= 1.0 / 3.0 && is_units_row(&f) {
                    // Only a units row if the row after it is data
                    if let Some(after) = lines.get(h + 2) {
                        let a = split_fields(after, delim);
                        if is_data_row(&a, k, delim) {
                            start = h + 2;
                            has_units = true;
                        }
                    }
                }
            }

            // The header (or its units row) is followed directly by data. A
            // preamble line with the header's width is followed by the header,
            // so it is not mistaken for one.
            match lines.get(start) {
                Some(l)
                    if l.len() <= MAX_LINE_LEN
                        && is_data_row(&split_fields(l, delim), k, delim) => {}
                _ => continue,
            }

            let score = lines
                .iter()
                .skip(start)
                .take(SCORE_WINDOW)
                .filter(|l| {
                    l.len() <= MAX_LINE_LEN && is_data_row(&split_fields(l, delim), k, delim)
                })
                .count();

            if score >= MIN_DATA_ROWS {
                // Prefer more data rows, then more columns
                let rank = score * 1000 + k;
                if best.as_ref().is_none_or(|(r, _)| rank > *r) {
                    best = Some((
                        rank,
                        Layout {
                            delim,
                            header_idx: h,
                            has_units_row: has_units,
                        },
                    ));
                }
                // The first header that works for this delimiter is the one
                break;
            }
        }
    }

    best.map(|(_, l)| l)
}

impl Generic {
    /// The fallback accepts anything; it is the last step of detection. This
    /// only reports whether `parse` would find a layout, for tests and tools.
    pub fn detect(contents: &str) -> bool {
        identify_non_log(contents).is_none() && find_layout(&lines_of(contents)).is_some()
    }
}

impl Parseable for Generic {
    fn parse(&self, contents: &str) -> Result<Log, Box<dyn Error>> {
        if let Some(msg) = identify_non_log(contents) {
            return Err(msg.into());
        }

        let lines = lines_of(contents);
        let layout = find_layout(&lines).ok_or(
            "UltraLog does not recognise this file. It is not a supported ECU log, and it is \
             not a delimited text log either: no header row followed by numeric data rows \
             was found. If this is a log from your ECU software, please open a GitHub issue \
             and attach a sample so support can be added.",
        )?;
        let delim = layout.delim;

        let header = split_fields(lines[layout.header_idx], delim);
        let k = header.len();
        let units_row: Vec<Cow<str>> = if layout.has_units_row {
            split_fields(lines[layout.header_idx + 1], delim)
        } else {
            Vec::new()
        };
        let data_start = layout.header_idx + 1 + usize::from(layout.has_units_row);

        // Column names and units
        let mut names = Vec::with_capacity(k);
        let mut units = Vec::with_capacity(k);
        for (i, h) in header.iter().enumerate() {
            let (name, header_unit) = split_name_unit(h);
            let name = if name.is_empty() {
                format!("Column {}", i + 1)
            } else {
                name
            };
            let unit = units_row
                .get(i)
                .filter(|u| !u.is_empty())
                .map(|u| u.to_string())
                .unwrap_or(header_unit);
            names.push(name);
            units.push(unit);
        }

        // Data rows: rows that fit the header and are mostly numeric. Other rows
        // (a repeated header, a MARK line, a footer) are skipped. Only line
        // references are kept; each pass splits again, which is cheaper than
        // holding every cell of a 100 MB file at once.
        let rows: Vec<&str> = lines[data_start..]
            .iter()
            .copied()
            .filter(|l| l.len() <= MAX_LINE_LEN && is_data_row(&split_fields(l, delim), k, delim))
            .collect();
        if rows.len() < MIN_DATA_ROWS {
            return Err("The file has a header row but fewer than two numeric data rows.".into());
        }

        // Which columns hold numbers, and which hold clock times (judged on the
        // first 50 rows), in one pass
        let mut any_number = vec![false; k];
        let mut any_value = vec![false; k];
        let mut clock_ok = vec![true; k];
        for (i, l) in rows.iter().enumerate() {
            let f = split_fields(l, delim);
            for c in 0..k {
                if f[c].is_empty() {
                    continue;
                }
                any_value[c] = true;
                let is_num = parse_number(&f[c], delim).is_some();
                any_number[c] |= is_num;
                if i < 50 && (is_num || parse_clock(&f[c]).is_none()) {
                    clock_ok[c] = false;
                }
            }
        }
        let is_clock: Vec<bool> = (0..k).map(|c| clock_ok[c] && any_value[c]).collect();
        let is_numeric: Vec<bool> = (0..k).map(|c| is_clock[c] || any_number[c]).collect();

        let value_at = |f: &[Cow<str>], c: usize| -> Option<f64> {
            if is_clock[c] {
                parse_clock(&f[c])
            } else {
                parse_number(&f[c], delim)
            }
        };

        // Time column: by name, else the first strictly increasing numeric column
        let by_name = (0..k).find(|&c| is_numeric[c] && is_time_name(&names[c]));
        let time_col = by_name.or_else(|| {
            let mut increasing = is_numeric.clone();
            let mut prev: Vec<Option<f64>> = vec![None; k];
            for l in &rows {
                let f = split_fields(l, delim);
                for c in 0..k {
                    if !increasing[c] {
                        continue;
                    }
                    match (value_at(&f, c), prev[c]) {
                        (Some(v), Some(p)) if v > p => prev[c] = Some(v),
                        (Some(v), None) => prev[c] = Some(v),
                        _ => increasing[c] = false,
                    }
                }
                if !increasing.iter().any(|&b| b) {
                    break;
                }
            }
            (0..k).find(|&c| increasing[c])
        });
        let Some(time_col) = time_col else {
            return Err(format!(
                "UltraLog found a {} table with columns ({}), but no time column. It needs a \
                 numeric column named Time (or Timestamp, Elapsed, ...) or a column that \
                 increases on every row.",
                delimiter_name(delim),
                names.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
            )
            .into());
        };

        // Time scale
        let ((mul, div), unit_assumed) = if is_clock[time_col] {
            ((1.0, 1.0), false)
        } else if let Some(s) = time_unit_scale(&units[time_col]) {
            (s, false)
        } else {
            ((1.0, 1.0), true)
        };

        // Channels: every numeric column except time
        let mut dropped = Vec::new();
        let mut cols = Vec::new();
        let mut channels = Vec::new();
        let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for c in 0..k {
            if c == time_col {
                continue;
            }
            if !is_numeric[c] {
                dropped.push(names[c].clone());
                continue;
            }
            let count = seen.entry(names[c].to_lowercase()).or_insert(0);
            *count += 1;
            let name = if *count == 1 {
                names[c].clone()
            } else {
                format!("{} ({})", names[c], count)
            };
            cols.push(c);
            channels.push(Channel::Generic(GenericChannel {
                name,
                unit: units[c].clone(),
            }));
        }
        if channels.is_empty() {
            return Err("The file has a time column but no other numeric columns.".into());
        }

        // Times and values in one pass. Times are forced monotonic in the
        // file's own unit, then re-based to zero and converted to seconds.
        // Values carry the last value through blanks. A row with no time value
        // is skipped.
        let mut times = Vec::with_capacity(rows.len());
        let mut data = Vec::with_capacity(rows.len());
        let mut offset = 0.0;
        let mut prev_raw: Option<f64> = None;
        let mut last_t = f64::NEG_INFINITY;
        let mut last = vec![0.0; cols.len()];
        for l in &rows {
            let f = split_fields(l, delim);
            let Some(raw) = value_at(&f, time_col) else {
                continue;
            };
            if let Some(p) = prev_raw
                && raw < p
            {
                if is_clock[time_col] && p - raw > 43_200.0 {
                    // A clock passing midnight: the real step is forward
                    offset += 86_400.0;
                } else {
                    // Continue from the last row instead of stepping back
                    offset += p - raw;
                }
            }
            prev_raw = Some(raw);
            last_t = (raw + offset).max(last_t);
            times.push(last_t);

            let row: Vec<Value> = cols
                .iter()
                .enumerate()
                .map(|(j, &c)| {
                    if let Some(v) = value_at(&f, c) {
                        last[j] = v;
                    }
                    Value::Float(last[j])
                })
                .collect();
            data.push(row);
        }
        if times.len() < MIN_DATA_ROWS {
            return Err("The time column has fewer than two numeric values.".into());
        }
        let t0 = times[0];
        for t in &mut times {
            *t = (*t - t0) * mul / div;
        }

        let meta = GenericMeta {
            delimiter: delimiter_name(delim).to_string(),
            preamble: lines[..layout.header_idx]
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.to_string())
                .collect(),
            time_column: names[time_col].clone(),
            time_column_by_name: by_name.is_some(),
            time_unit_assumed: unit_assumed,
            has_units_row: layout.has_units_row,
            dropped_columns: dropped,
        };

        let n_channels = channels.len();
        Ok(Log {
            meta: Meta::Generic(meta),
            channels,
            times,
            columns: crate::parsers::types::ColumnStore::from_rows(n_channels, data),
        })
    }
}

fn delimiter_name(delim: char) -> &'static str {
    match delim {
        ',' => "comma-separated",
        ';' => "semicolon-separated",
        '\t' => "tab-separated",
        '|' => "pipe-separated",
        _ => "delimited",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(log: &Log) -> &GenericMeta {
        match &log.meta {
            Meta::Generic(m) => m,
            _ => panic!("not a generic log"),
        }
    }

    #[test]
    fn parses_simple_time_first_csv() {
        let log = Generic
            .parse("Time,RPM,MAP\n0.0,1000,40\n0.1,1100,42\n0.2,1200,\n")
            .unwrap();
        assert_eq!(log.channels.len(), 2);
        assert_eq!(log.times, vec![0.0, 0.1, 0.2]);
        // Blank MAP carries the last value
        assert_eq!(log.value(2, 1).unwrap(), 42.0);
        assert!(meta(&log).time_unit_assumed);
        assert!(meta(&log).time_column_by_name);
    }

    #[test]
    fn reads_time_unit_from_header_and_units_row() {
        let log = Generic.parse("Time (ms);RPM\n0;1000\n500;1100\n").unwrap();
        assert_eq!(log.times, vec![0.0, 0.5]);
        assert!(!meta(&log).time_unit_assumed);

        let log = Generic
            .parse("Timestamp\tRPM\nms\trpm\n100\t1\n300\t2\n")
            .unwrap();
        assert_eq!(log.times, vec![0.0, 0.2]);
        assert!(meta(&log).has_units_row);
        assert_eq!(log.channels[0].unit(), "rpm");
    }

    #[test]
    fn skips_preamble_and_drops_text_columns() {
        let content = "Export of DL\nTune: race.bin\nFrame,Speed,Gear,MIL\n0,10,1,OFF\n1,12,1,OFF\n2,14,2,ON\n";
        let log = Generic.parse(content).unwrap();
        let m = meta(&log);
        assert_eq!(m.preamble.len(), 2);
        assert_eq!(m.time_column, "Frame");
        assert!(!m.time_column_by_name);
        assert_eq!(m.dropped_columns, vec!["MIL".to_string()]);
        assert_eq!(log.channels.len(), 2);
    }

    #[test]
    fn clock_time_column_and_decimal_comma() {
        let log = Generic
            .parse("Time;AFR\n10:00:00.5;14,7\n10:00:01.0;14,5\n")
            .unwrap();
        assert_eq!(log.times, vec![0.0, 0.5]);
        assert_eq!(log.value(0, 0).unwrap(), 14.7);
    }

    #[test]
    fn same_width_preamble_is_not_the_header() {
        let log = Generic
            .parse("Log Date,2026-05-11,\nTime,RPM,MAP\n0.0,1000,40\n0.1,1100,41\n")
            .unwrap();
        assert_eq!(meta(&log).time_column, "Time");
        assert_eq!(log.channels[0].name(), "RPM");
        assert!(!meta(&log).has_units_row);
    }

    #[test]
    fn bracketed_words_stay_in_the_name() {
        let log = Generic
            .parse("Time,Lambda (Bank 1),Lambda (Bank 2),MAP (kPa)\n0,1,1,40\n1,1,1,41\n")
            .unwrap();
        assert_eq!(log.channels[0].name(), "Lambda (Bank 1)");
        assert_eq!(log.channels[1].name(), "Lambda (Bank 2)");
        assert_eq!(log.channels[2].name(), "MAP");
        assert_eq!(log.channels[2].unit(), "kPa");
    }

    #[test]
    fn clock_column_crossing_midnight_steps_forward() {
        let log = Generic
            .parse("RPM,Time\n5,23:59:59\n3,00:00:00\n4,00:00:01\n")
            .unwrap();
        assert_eq!(log.times, vec![0.0, 1.0, 2.0]);
        assert_eq!(meta(&log).time_column, "Time");
    }

    #[test]
    fn negative_start_times_are_rebased() {
        let log = Generic.parse("Time,RPM\n-2,1\n-1,2\n0,3\n").unwrap();
        assert_eq!(log.times, vec![0.0, 1.0, 2.0]);
    }

    #[test]
    fn backwards_time_is_forced_monotonic() {
        let log = Generic.parse("Time,RPM\n5,1\n6,2\n0,3\n1,4\n").unwrap();
        assert!(log.times.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(log.times.len(), 4);
    }

    #[test]
    fn no_time_column_is_a_clear_error() {
        let err = Generic.parse("A,B\n1,5\n1,4\n1,3\n").unwrap_err();
        assert!(err.to_string().contains("no time column"), "{err}");
    }

    #[test]
    fn non_delimited_text_is_refused() {
        let err = Generic
            .parse("hello world\nthis is not a log\n")
            .unwrap_err();
        assert!(err.to_string().contains("does not recognise"), "{err}");
        assert!(Generic.parse("").is_err());
    }

    #[test]
    fn tune_files_are_named() {
        assert!(
            identify_non_log("<?xml version=\"1.0\"?>\n<msq xmlns=\"x\">")
                .unwrap()
                .contains(".msq")
        );
        assert!(
            identify_non_log("DTAMAPVER50.0\nname")
                .unwrap()
                .contains("DTAfast")
        );
        assert!(
            identify_non_log("mapBins=1,2,3\nrpmBins=1,2,3\n")
                .unwrap()
                .contains("MegaJolt")
        );
        assert!(
            identify_non_log("<?xml version=\"1.0\"?>\n<MaxxECUSettingsFile>")
                .unwrap()
                .contains("MaxxECU")
        );
        assert!(identify_non_log("Time,RPM\n0,1\n").is_none());
    }

    #[test]
    fn duplicate_names_are_disambiguated() {
        let log = Generic.parse("Time,Speed,Speed\n0,1,2\n1,3,4\n").unwrap();
        assert_eq!(log.channels[0].name(), "Speed");
        assert_eq!(log.channels[1].name(), "Speed (2)");
    }
}

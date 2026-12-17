//! CSV export of channel data: a `Time (s)` column plus one column per channel.
//!
//! `UltraLogApp::write_channels_csv` (`src/ui/export.rs`) gathers the Log Viewer's selected
//! channels, names them as the legend does and converts to display units. This module only
//! turns rows and columns into CSV text, so it has no app state and is tested on its own.

use std::borrow::Cow;
use std::io::Write;
use std::ops::Range;

/// Which rows the Log Viewer's CSV export writes. Remembered in `ExportChoice::csv_range`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CsvRange {
    /// Every record of the tab's log.
    #[default]
    Full,
    /// The records inside the chart's visible time range (the range the PDF/PNG export uses).
    Visible,
}

/// A value getter for one column: `(row, tab_time)` to the display value, `None` for an
/// empty cell. `row` indexes the time column; `tab_time` is that row's time on the tab axis.
pub type CellFn<'a> = Box<dyn Fn(usize, f64) -> Option<f64> + 'a>;

/// One channel column: header text and a getter. Values are read and converted per cell, so
/// an export never copies a channel.
pub struct CsvColumn<'a> {
    pub header: String,
    pub cell: CellFn<'a>,
}

/// `name (unit)`, or the bare name when the channel has no unit.
pub fn channel_header(name: &str, unit: &str) -> String {
    if unit.is_empty() {
        name.to_string()
    } else {
        format!("{name} ({unit})")
    }
}

/// Quote a field (RFC 4180) when it holds a comma, double quote or line break.
fn escape_field(field: &str) -> Cow<'_, str> {
    if field.contains([',', '"', '\n', '\r']) {
        Cow::Owned(format!("\"{}\"", field.replace('"', "\"\"")))
    } else {
        Cow::Borrowed(field)
    }
}

/// Headers come from log files and custom names, and a spreadsheet runs a cell that starts
/// with `=`, `+`, `-`, `@`, a tab or a carriage return as a formula. An apostrophe makes it
/// text. Values are numbers we format ourselves, so only headers need this.
pub(crate) fn sanitize_header(header: &str) -> Cow<'_, str> {
    if header.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        Cow::Owned(format!("'{header}"))
    } else {
        Cow::Borrowed(header)
    }
}

/// Up to 6 decimals with trailing zeros trimmed, so whole-number channels (RPM, gear) stay
/// clean. A non-finite value is an empty cell, not `NaN`.
pub fn format_value(value: f64) -> String {
    let mut s = String::new();
    push_value(&mut s, value);
    s
}

/// `format_value` appended to `buf`, so a row is built without an allocation per cell.
fn push_value(buf: &mut String, value: f64) {
    use std::fmt::Write as _;
    if !value.is_finite() {
        return;
    }
    let start = buf.len();
    let _ = write!(buf, "{value:.6}");
    if buf[start..].contains('.') {
        let cell = buf[start..]
            .trim_end_matches('0')
            .trim_end_matches('.')
            .len();
        buf.truncate(start + cell);
    }
    if &buf[start..] == "-0" {
        buf.truncate(start);
        buf.push('0');
    }
}

/// A header cell, quoted and safe to open in a spreadsheet.
pub fn header_field(name: &str) -> String {
    escape_field(&sanitize_header(name)).to_string()
}

/// Write the CSV to `out`: a UTF-8 BOM (Excel otherwise reads `°C` and `λ` as ANSI), the
/// header row, then one row per index in `rows`, with `times[row]` in the first column.
pub fn write_csv<W: Write>(
    out: &mut W,
    times: &[f64],
    rows: Range<usize>,
    columns: &[CsvColumn],
) -> std::io::Result<()> {
    out.write_all("\u{FEFF}".as_bytes())?;
    write!(out, "Time (s)")?;
    for col in columns {
        write!(out, ",{}", escape_field(&sanitize_header(&col.header)))?;
    }
    out.write_all(b"\r\n")?;

    let rows = rows.start.min(times.len())..rows.end.min(times.len());
    let mut line = String::with_capacity(16 * (columns.len() + 1));
    for row in rows {
        line.clear();
        let time = times[row];
        push_value(&mut line, time);
        for col in columns {
            line.push(',');
            if let Some(value) = (col.cell)(row, time) {
                push_value(&mut line, value);
            }
        }
        line.push_str("\r\n");
        out.write_all(line.as_bytes())?;
    }
    Ok(())
}

/// The rows of a sorted `times` inside `t0..=t1`.
pub fn rows_in_range(times: &[f64], t0: f64, t1: f64) -> Range<usize> {
    let start = times.partition_point(|&t| t < t0);
    let end = times.partition_point(|&t| t <= t1).max(start);
    start..end
}

/// Write a whole file through a temp file beside it, so that a failed write does not damage a
/// file the user chose to replace.
pub fn write_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let result = std::fs::File::create(&tmp)
        .and_then(|mut file| {
            std::io::Write::write_all(&mut file, text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column<'a>(header: &str, data: &'a [f64]) -> CsvColumn<'a> {
        CsvColumn {
            header: header.to_string(),
            cell: Box::new(move |row, _| data.get(row).copied()),
        }
    }

    fn csv_string(times: &[f64], rows: Range<usize>, columns: &[CsvColumn]) -> String {
        let mut buf = Vec::new();
        write_csv(&mut buf, times, rows, columns).unwrap();
        let text = String::from_utf8(buf).unwrap();
        text.strip_prefix('\u{FEFF}')
            .expect("starts with a BOM")
            .replace("\r\n", "\n")
    }

    #[test]
    fn basic_output() {
        let columns = [
            column("RPM", &[1000.0, 1500.0, 2000.0]),
            column("Boost (psi)", &[0.5, 1.25, 2.0]),
        ];
        let csv = csv_string(&[0.0, 0.1, 0.2], 0..3, &columns);
        assert_eq!(
            csv,
            "Time (s),RPM,Boost (psi)\n0,1000,0.5\n0.1,1500,1.25\n0.2,2000,2\n"
        );
    }

    #[test]
    fn rows_are_crlf_terminated() {
        let mut buf = Vec::new();
        write_csv(&mut buf, &[0.0], 0..1, &[column("A", &[1.0])]).unwrap();
        assert_eq!(buf, "\u{FEFF}Time (s),A\r\n0,1\r\n".as_bytes());
    }

    #[test]
    fn range_rows_are_inclusive() {
        let times = [0.0, 1.0, 2.0, 3.0, 4.0];
        assert_eq!(rows_in_range(&times, 1.0, 3.0), 1..4);
        assert_eq!(rows_in_range(&times, 0.5, 2.5), 1..3);
        assert_eq!(rows_in_range(&times, 5.0, 6.0), 5..5);
        assert_eq!(rows_in_range(&times, 3.0, 1.0), 3..3);
        let csv = csv_string(&times, 1..4, &[column("RPM", &[1.0, 2.0, 3.0, 4.0, 5.0])]);
        assert_eq!(csv, "Time (s),RPM\n1,2\n2,3\n3,4\n");
    }

    #[test]
    fn rows_past_the_end_are_ignored() {
        let csv = csv_string(&[0.0, 1.0], 1..9, &[column("A", &[1.0, 2.0])]);
        assert_eq!(csv, "Time (s),A\n1,2\n");
    }

    #[test]
    fn headers_are_quoted() {
        let columns = [
            column("Lambda, Bank 1", &[1.0]),
            column("Inj \"A\" Duty", &[50.0]),
        ];
        let csv = csv_string(&[0.0], 0..1, &columns);
        assert_eq!(
            csv,
            "Time (s),\"Lambda, Bank 1\",\"Inj \"\"A\"\" Duty\"\n0,1,50\n"
        );
    }

    #[test]
    fn formula_headers_are_neutralized() {
        let columns = [
            column("=SUM(A1:A9)", &[1.0]),
            column("+Boost", &[2.0]),
            column("-Trim", &[3.0]),
            column("@RPM", &[4.0]),
            column("\tTab", &[5.0]),
        ];
        let csv = csv_string(&[0.0], 0..1, &columns);
        assert_eq!(
            csv,
            "Time (s),'=SUM(A1:A9),'+Boost,'-Trim,'@RPM,'\tTab\n0,1,2,3,4,5\n"
        );
    }

    #[test]
    fn the_getter_gets_row_and_time() {
        let columns = [CsvColumn {
            header: "T".into(),
            cell: Box::new(|row, t| Some(row as f64 * 100.0 + t)),
        }];
        let csv = csv_string(&[0.5, 1.5], 0..2, &columns);
        assert_eq!(csv, "Time (s),T\n0.5,0.5\n1.5,101.5\n");
    }

    #[test]
    fn missing_and_non_finite_values_are_empty_cells() {
        let columns = [
            column("A", &[1.0]),
            column("B", &[f64::NAN, f64::INFINITY, 1.5]),
        ];
        let csv = csv_string(&[0.0, 1.0, 2.0], 0..3, &columns);
        assert_eq!(csv, "Time (s),A,B\n0,1,\n1,,\n2,,1.5\n");
    }

    #[test]
    fn empty_range_writes_the_header_only() {
        let csv = csv_string(&[], 0..0, &[column("RPM", &[])]);
        assert_eq!(csv, "Time (s),RPM\n");
    }

    #[test]
    fn value_formatting() {
        assert_eq!(format_value(20.000000000000057), "20");
        assert_eq!(format_value(0.123456789), "0.123457");
        assert_eq!(format_value(-0.0000001), "0");
        assert_eq!(format_value(6500.0), "6500");
        assert_eq!(format_value(-12.5), "-12.5");
        assert_eq!(format_value(f64::NAN), "");
    }

    /// Rough write speed on a large log: `cargo test --release --lib csv_write_speed --
    /// --ignored --nocapture`.
    #[test]
    #[ignore]
    fn csv_write_speed() {
        let n = 3_000_000;
        let times: Vec<f64> = (0..n).map(|i| i as f64 * 0.01).collect();
        let data: Vec<f64> = (0..n).map(|i| (i % 7000) as f64 * 1.37).collect();
        let columns: Vec<_> = (0..10).map(|i| column(&format!("C{i}"), &data)).collect();
        let start = std::time::Instant::now();
        let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::sink());
        write_csv(&mut out, &times, 0..n, &columns).unwrap();
        eprintln!("{n} rows x 10 columns: {:?}", start.elapsed());
    }

    #[test]
    fn header_formatting() {
        assert_eq!(channel_header("Coolant Temp", "°F"), "Coolant Temp (°F)");
        assert_eq!(channel_header("Gear", ""), "Gear");
    }
}

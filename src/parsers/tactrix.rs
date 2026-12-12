//! Tactrix OpenPort 2.0 standalone (SD card) log parser (issue #132).
//!
//! With a `logcfg.txt` in the root of its microSD card, the OpenPort 2.0 logs
//! ECU parameters without a laptop and writes one `logNNNN.csv` per session.
//! The layout is fixed by the logger; the channel list is whatever the
//! `logcfg.txt` asked for:
//!
//! ```text
//! sample,time,RPM,APP,TP,...,ECT,IAT,VSS,BARO,HIDET_SW
//! 0,60.300,0,0,9.41176,...
//! ```
//!
//! - `sample` is a row counter. It is not data and is not kept as a channel.
//! - `time` is seconds since the logger powered up, with millisecond digits.
//!   It is rebased to start at 0, like every other parser.
//! - The other columns are the `paramname`s from `logcfg.txt`, already scaled
//!   by the config's own expressions, so the file carries no units. Units are
//!   inferred only for the standard Mazda MZR parameter names (MX-5 NC and
//!   similar), checked against the issue #132 log. Any other name has no unit.
//!
//! Until 3.4.0 no parser claimed this layout and the time column was not read
//! (issue #132). From 3.4.0 the generic fallback read it, but as an assumed
//! unit, and kept `sample` as a channel.

use serde::Serialize;
use std::error::Error;

use super::types::{Channel, Log, Meta, Parseable, Value};

/// Tactrix standalone log metadata
#[derive(Clone, Debug, Default, Serialize)]
pub struct TactrixMeta {
    /// Logger time of the first row, in seconds since the logger powered up
    pub start_time_s: f64,
    pub channel_count: usize,
    pub data_points: usize,
    /// Data rows that could not be read (wrong width, or no sample/time) and were skipped
    pub skipped_rows: usize,
}

/// Tactrix channel: a `logcfg.txt` parameter name
#[derive(Clone, Debug, Default, Serialize)]
pub struct TactrixChannel {
    pub name: String,
    pub unit: String,
}

impl TactrixChannel {
    pub fn from_header(header: &str) -> Self {
        let name = header.trim().to_string();
        let unit = infer_unit(&name).to_string();
        Self { name, unit }
    }

    pub fn unit(&self) -> &str {
        &self.unit
    }
}

/// Units for the standard Mazda MZR `logcfg.txt` parameter names. Spellings are the
/// ones `UnitPreferences` converts (`°C`, `kPa`, `km/h`, `λ`) or keeps as they are.
/// Every value range was checked against the issue #132 log (an MX-5 NC): ECT 95 at
/// warm idle, BARO 101, VSS up to 109, LAMBDA_ACT about 1. The temperature and
/// pressure units are then checked against the data (`plausible`).
fn infer_unit(name: &str) -> &'static str {
    let upper = name.to_ascii_uppercase();
    // A name that states its unit (`VSS_MPH`, `ECT_F`, `BARO_PSI`) wins over the
    // standard one: the user's logcfg.txt scaled that parameter on purpose.
    if let Some((base, suffix)) = upper.rsplit_once('_') {
        let stated = match (base, suffix) {
            ("VSS", "MPH") => Some("mph"),
            ("VSS", "KPH" | "KMH") => Some("km/h"),
            ("ECT" | "IAT", "F" | "DEGF") => Some("°F"),
            ("ECT" | "IAT", "C" | "DEGC") => Some("°C"),
            ("MAP" | "BARO", "PSI") => Some("psi"),
            ("MAP" | "BARO", "KPA") => Some("kPa"),
            _ => None,
        };
        if let Some(unit) = stated {
            return unit;
        }
    }
    match upper.as_str() {
        "RPM" => "rpm",
        "APP" | "TP" | "FT_SHORT" | "FT_LONG" => "%",
        "ETC_DSD_DEG" | "ETC_ACT_DEG" | "SPARKADV" | "KNOCKR" | "VCT_ACT" => "°",
        "MAF" => "g/s",
        "MAP" | "BARO" => "kPa",
        "LAMBDA_ACT" | "LAMBDA_CMD" => "λ",
        "FUEL_PW" => "ms",
        "ECT" | "IAT" => "°C",
        "VSS" => "km/h",
        _ => "",
    }
}

/// Whether a column's values fit the unit `infer_unit` gave it. The user's `logcfg.txt`
/// can scale ECT to °F or BARO to psi, and a wrong `°C` / `kPa` label would make the
/// unit preferences convert the value a second time, so a column that does not fit
/// loses its unit instead.
fn plausible(unit: &str, name: &str, values: impl Iterator<Item = f64>) -> bool {
    let max = values.fold(f64::NEG_INFINITY, f64::max);
    match (unit, name.to_ascii_uppercase().as_str()) {
        // A warm engine in °F reads about 190-220
        ("°C", _) => max <= 150.0,
        // Sea level is 101 kPa; psi (14.7) and inHg (29.9) are far below
        ("kPa", "BARO") => (60.0..=110.0).contains(&max),
        // Key-on or full throttle reaches near barometric pressure
        ("kPa", _) => (60.0..=400.0).contains(&max),
        _ => true,
    }
}

/// The logger writes `time` with exactly three decimals (`60.300`). Requiring that in
/// detection keeps a DIY `sample,time` log with integer milliseconds out: it falls
/// through to the generic fallback, which marks the unit as assumed and offers the
/// s | ms switch.
fn is_logger_time(cell: &str) -> bool {
    let Some((whole, frac)) = cell.split_once('.') else {
        return false;
    };
    !whole.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && frac.len() == 3
        && frac.bytes().all(|b| b.is_ascii_digit())
}

/// Header fields, without a trailing empty field (a line that ends in `,`).
fn header_fields(header: &str) -> Vec<&str> {
    let mut fields: Vec<&str> = header.split(',').map(str::trim).collect();
    while fields.last().is_some_and(|f| f.is_empty()) {
        fields.pop();
    }
    fields
}

/// Tactrix OpenPort 2.0 standalone log parser
pub struct Tactrix;

impl Tactrix {
    /// A header whose first two fields are exactly `sample` and `time`, at least one
    /// parameter after them, and a first data row with an integer sample and a time
    /// with three decimals. That is what the logger writes; no other supported format
    /// starts so.
    pub fn detect(contents: &str) -> bool {
        let mut lines = contents.lines().filter(|l| !l.trim().is_empty());
        let Some(header) = lines.next() else {
            return false;
        };
        let fields = header_fields(header);
        if fields.len() < 3
            || !fields[0].eq_ignore_ascii_case("sample")
            || !fields[1].eq_ignore_ascii_case("time")
        {
            return false;
        }
        let Some(row) = lines.next() else {
            return false;
        };
        let mut cells = row.split(',').map(str::trim);
        let sample_ok = cells.next().is_some_and(|s| s.parse::<u64>().is_ok());
        let time_ok = cells.next().is_some_and(is_logger_time);
        sample_ok && time_ok
    }
}

impl Parseable for Tactrix {
    fn parse(&self, file_contents: &str) -> Result<Log, Box<dyn Error>> {
        let mut lines = file_contents.lines().filter(|l| !l.trim().is_empty());
        let header = lines.next().ok_or("Empty file: no header found")?;
        let names = header_fields(header);
        if names.len() < 3 {
            return Err("Tactrix log has no parameter columns after sample and time".into());
        }
        let width = names.len();
        // A name listed twice in logcfg.txt gets a counter, so a lookup by name
        // always finds one channel.
        let mut seen = std::collections::HashMap::<String, usize>::new();
        let mut channels: Vec<TactrixChannel> = names[2..]
            .iter()
            .map(|n| {
                let mut c = TactrixChannel::from_header(n);
                let count = seen.entry(c.name.to_ascii_lowercase()).or_insert(0);
                *count += 1;
                if *count > 1 {
                    c.name = format!("{} ({})", c.name, count);
                }
                c
            })
            .collect();

        let estimated = file_contents.len() / (width * 6).max(1);
        let mut times: Vec<f64> = Vec::with_capacity(estimated);
        let mut store =
            crate::parsers::types::ColumnStore::with_capacity(channels.len(), estimated);
        // Blank or unreadable cells carry the last value forward (0.0 before the
        // first), so a column never shifts; same rule as the Haltech and MSL parsers.
        let mut last: Vec<f64> = vec![0.0; width - 2];
        let mut skipped_rows = 0usize;

        let mut start: Option<f64> = None;
        let mut offset = 0.0;
        let mut prev_raw: Option<f64> = None;
        let mut last_step: f64 = 0.0;

        for line in lines {
            let mut cells: Vec<&str> = line.split(',').map(str::trim).collect();
            if cells.len() > width && cells[width..].iter().all(|c| c.is_empty()) {
                cells.truncate(width); // trailing comma
            }
            // A repeated header (logger restarted into the same file) or a cut-off
            // last line has the wrong width or no numbers: skip it.
            if cells.len() != width || cells[0].parse::<u64>().is_err() {
                skipped_rows += 1;
                continue;
            }
            let Ok(raw) = cells[1].parse::<f64>() else {
                skipped_rows += 1;
                continue;
            };
            if !raw.is_finite() {
                skipped_rows += 1;
                continue;
            }

            // Keep `times` strictly increasing: computed-channel time shifts
            // binary-search it. A repeated time or a step back of 1 s or less is
            // jitter, and the row is dropped. A bigger step back (the logger clock
            // restarted) continues from the last row at the last step.
            if let Some(prev) = prev_raw {
                let step = raw - prev;
                if (-1.0..=0.0).contains(&step) {
                    skipped_rows += 1;
                    continue;
                } else if step < 0.0 {
                    offset += prev - raw + last_step.max(0.001);
                } else {
                    last_step = step;
                }
            }
            prev_raw = Some(raw);
            let t0 = *start.get_or_insert(raw);
            // The file has millisecond digits; round off the float noise of the
            // subtraction (60.450 - 60.300 is 0.15000000000000568).
            let t = ((raw - t0 + offset) * 1e6).round() / 1e6;

            let row: Vec<Value> = cells[2..]
                .iter()
                .zip(last.iter_mut())
                .map(|(cell, last)| {
                    if let Ok(v) = cell.parse::<f64>()
                        && v.is_finite()
                    {
                        *last = v;
                    }
                    Value::Float(*last)
                })
                .collect();
            times.push(t);
            store.push_value_row(&row);
        }

        if store.is_empty() {
            return Err("Tactrix log has a header but no data rows".into());
        }

        for (i, c) in channels.iter_mut().enumerate() {
            if !c.unit.is_empty()
                && !plausible(
                    &c.unit,
                    &c.name,
                    store.column(i).unwrap_or_default().iter().copied(),
                )
            {
                c.unit.clear();
            }
        }
        let channels: Vec<Channel> = channels.into_iter().map(Channel::Tactrix).collect();

        store.finish();
        Ok(Log {
            meta: Meta::Tactrix(TactrixMeta {
                start_time_s: start.unwrap_or(0.0),
                channel_count: channels.len(),
                data_points: store.len(),
                skipped_rows,
            }),
            channels,
            times,
            columns: store,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "sample,time,RPM,ECT,MYPARAM\n\
                          0,60.300,0,0,1\n\
                          1,60.450,262.75,65,\n\
                          2,60.600,1229.75,65,3\n";

    #[test]
    fn detects_only_the_sample_time_pair() {
        assert!(Tactrix::detect(SAMPLE));
        assert!(Tactrix::detect("Sample, Time ,RPM,\n0,1.500,800,\n"));
        // A DIY log with integer milliseconds stays with the generic fallback,
        // which marks the unit as assumed and offers the s | ms switch
        assert!(!Tactrix::detect(
            "sample,time,RPM\n0,1000,800\n1,1150,810\n"
        ));
        assert!(!Tactrix::detect("sample,time,RPM\n0,1.5,800\n"));
        assert!(!Tactrix::detect("time,sample,RPM\n0,1,800\n"));
        assert!(!Tactrix::detect("sample,time\n0,1\n"), "no parameters");
        assert!(!Tactrix::detect("sample,time,RPM\n"), "no data row");
        assert!(!Tactrix::detect("sample,time,RPM\nx,1,800\n"));
        assert!(!Tactrix::detect("Time,RPM\n0,800\n"));
    }

    #[test]
    fn reads_time_in_seconds_from_zero_and_drops_the_sample_counter() {
        let log = Tactrix.parse(SAMPLE).unwrap();
        assert_eq!(log.times, vec![0.0, 0.15, 0.3]);
        let names: Vec<String> = log.channels.iter().map(|c| c.name()).collect();
        assert_eq!(names, ["RPM", "ECT", "MYPARAM"]);
        assert_eq!(log.channels[0].unit(), "rpm");
        assert_eq!(log.channels[1].unit(), "°C");
        assert_eq!(log.channels[2].unit(), "", "unknown names get no unit");
        let Meta::Tactrix(meta) = &log.meta else {
            panic!("wrong meta");
        };
        assert_eq!(meta.start_time_s, 60.3);
        assert_eq!(meta.skipped_rows, 0);
    }

    #[test]
    fn a_blank_cell_carries_the_last_value() {
        let log = Tactrix.parse(SAMPLE).unwrap();
        let myparam: Vec<f64> = log.get_channel_data(2);
        assert_eq!(myparam, vec![1.0, 1.0, 3.0]);
    }

    #[test]
    fn a_clock_restart_keeps_time_increasing() {
        let log = Tactrix
            .parse("sample,time,RPM\n0,10.0,1\n1,10.5,2\n2,0.2,3\n3,0.7,4\n")
            .unwrap();
        assert_eq!(log.times, vec![0.0, 0.5, 1.0, 1.5]);
    }

    #[test]
    fn bad_rows_are_skipped_and_counted() {
        let log = Tactrix
            .parse("sample,time,RPM\n0,1.0,1\nsample,time,RPM\n1,1.5\n2,2.0,3\n")
            .unwrap();
        assert_eq!(log.times, vec![0.0, 1.0]);
        let Meta::Tactrix(meta) = &log.meta else {
            panic!("wrong meta");
        };
        assert_eq!(meta.skipped_rows, 2);
        assert!(Tactrix.parse("sample,time,RPM\n").is_err());
    }

    #[test]
    fn a_repeated_time_is_dropped_not_shifted() {
        let log = Tactrix
            .parse("sample,time,RPM\n0,1.000,1\n1,1.150,2\n2,1.150,3\n3,1.300,4\n")
            .unwrap();
        assert_eq!(log.times, vec![0.0, 0.15, 0.3]);
        assert_eq!(log.get_channel_data(0), vec![1.0, 2.0, 4.0]);
    }

    #[test]
    fn trailing_commas_and_repeated_names_load() {
        let log = Tactrix
            .parse("sample,time,RPM,RPM,\n0,1.000,800,801,\n1,1.150,810,811,\n")
            .unwrap();
        let names: Vec<String> = log.channels.iter().map(|c| c.name()).collect();
        assert_eq!(names, ["RPM", "RPM (2)"]);
        assert_eq!(log.times.len(), 2);
    }

    #[test]
    fn a_unit_that_does_not_fit_the_values_is_dropped() {
        // ECT scaled to °F and BARO to psi by the user's logcfg.txt
        let log = Tactrix
            .parse("sample,time,ECT,BARO,IAT,LAMBDA_ACT\n0,1.000,195,14.7,30,1.0\n")
            .unwrap();
        let units: Vec<&str> = log.channels.iter().map(|c| c.unit()).collect();
        assert_eq!(units, ["", "", "°C", "λ"]);
    }

    #[test]
    fn a_unit_in_the_name_wins() {
        let log = Tactrix
            .parse("sample,time,VSS_MPH,ECT_F,BARO_PSI,VSS\n0,1.000,60,195,14.7,97\n")
            .unwrap();
        let units: Vec<&str> = log.channels.iter().map(|c| c.unit()).collect();
        assert_eq!(units, ["mph", "°F", "psi", "km/h"]);
    }
}

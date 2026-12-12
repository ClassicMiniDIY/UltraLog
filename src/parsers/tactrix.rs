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
/// ones `UnitPreferences` converts (`°C`, `kPa`, `km/h`). Every value range was
/// checked against the issue #132 log (an MX-5 NC): ECT 95 at warm idle, BARO 101,
/// VSS up to 109, LAMBDA_ACT about 1.
fn infer_unit(name: &str) -> &'static str {
    match name.to_ascii_uppercase().as_str() {
        "RPM" => "rpm",
        "APP" | "TP" | "FT_SHORT" | "FT_LONG" => "%",
        "ETC_DSD_DEG" | "ETC_ACT_DEG" | "SPARKADV" | "KNOCKR" | "VCT_ACT" => "°",
        "MAF" => "g/s",
        "MAP" | "BARO" => "kPa",
        "LAMBDA_ACT" | "LAMBDA_CMD" => "lambda",
        "FUEL_PW" => "ms",
        "ECT" | "IAT" => "°C",
        "VSS" => "km/h",
        _ => "",
    }
}

/// Tactrix OpenPort 2.0 standalone log parser
pub struct Tactrix;

impl Tactrix {
    /// A header whose first two fields are exactly `sample` and `time`, at least one
    /// parameter after them, and a first data row with an integer sample and a numeric
    /// time. The pair is what the logger writes; no other supported format starts so.
    pub fn detect(contents: &str) -> bool {
        let mut lines = contents.lines().filter(|l| !l.trim().is_empty());
        let Some(header) = lines.next() else {
            return false;
        };
        let fields: Vec<&str> = header.split(',').map(str::trim).collect();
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
        let time_ok = cells.next().is_some_and(|t| t.parse::<f64>().is_ok());
        sample_ok && time_ok
    }
}

impl Parseable for Tactrix {
    fn parse(&self, file_contents: &str) -> Result<Log, Box<dyn Error>> {
        let mut lines = file_contents.lines().filter(|l| !l.trim().is_empty());
        let header = lines.next().ok_or("Empty file: no header found")?;
        let names: Vec<&str> = header.split(',').map(str::trim).collect();
        if names.len() < 3 {
            return Err("Tactrix log has no parameter columns after sample and time".into());
        }
        let width = names.len();
        let channels: Vec<Channel> = names[2..]
            .iter()
            .map(|n| Channel::Tactrix(TactrixChannel::from_header(n)))
            .collect();

        let estimated = file_contents.len() / (width * 6).max(1);
        let mut times: Vec<f64> = Vec::with_capacity(estimated);
        let mut data: Vec<Vec<Value>> = Vec::with_capacity(estimated);
        // Blank or unreadable cells carry the last value forward (0.0 before the
        // first), so a column never shifts; same rule as the Haltech and MSL parsers.
        let mut last: Vec<f64> = vec![0.0; width - 2];
        let mut skipped_rows = 0usize;

        let mut start: Option<f64> = None;
        let mut offset = 0.0;
        let mut prev_raw: Option<f64> = None;
        let mut last_step = 0.0;

        for line in lines {
            let cells: Vec<&str> = line.split(',').map(str::trim).collect();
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

            // Keep `times` increasing: computed-channel time shifts binary-search it.
            // A step back (the logger clock restarted) continues from the last row
            // at the last step instead of being written through.
            if let Some(prev) = prev_raw {
                let step = raw - prev;
                if step <= 0.0 {
                    offset += prev - raw + last_step;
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
            data.push(row);
        }

        if data.is_empty() {
            return Err("Tactrix log has a header but no data rows".into());
        }

        Ok(Log {
            meta: Meta::Tactrix(TactrixMeta {
                start_time_s: start.unwrap_or(0.0),
                channel_count: channels.len(),
                data_points: data.len(),
                skipped_rows,
            }),
            channels,
            times,
            data,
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
        assert!(Tactrix::detect("Sample, Time ,RPM\n0,1.5,800\n"));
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
}

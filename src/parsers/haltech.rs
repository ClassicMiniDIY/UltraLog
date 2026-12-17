use regex::Regex;
use serde::Serialize;
use std::error::Error;
use std::str::FromStr;
use std::sync::LazyLock;
use strum::{AsRefStr, EnumString};

/// Pre-compiled regex for detecting data rows (timestamp pattern)
static TIMESTAMP_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{1,2}:\d{2}:\d{2}").expect("Invalid timestamp regex"));

use super::par_lines;
use super::types::{Channel, ColumnStore, Filled, Log, Meta, Parseable};
use crate::analysis::tables::events::is_invalid_sample;

/// Haltech channel types - comprehensive list from actual log files
#[derive(AsRefStr, Clone, Debug, EnumString, Serialize, Default)]
pub enum ChannelType {
    AFR,
    AbsPressure,
    Acceleration,
    Angle,
    AngularVelocity,
    BatteryVoltage,
    BoostToFuelFlowRate,
    ByteCount,
    Current,
    #[strum(serialize = "Current_uA_as_mA")]
    CurrentMicroampsAsMilliamps,
    #[strum(serialize = "Current_mA_as_A")]
    CurrentMilliampsAsAmps,
    Decibel,
    Density,
    DrivenDistance,
    EngineSpeed,
    EngineVolume,
    Flow,
    Frequency,
    #[strum(serialize = "FuelEcomony")]
    FuelEconomy,
    FuelVolume,
    Gear,
    GearRatio,
    InjFuelVolume,
    MassOverTime,
    #[strum(serialize = "MassPerCyl")]
    MassPerCylinder,
    Mileage,
    PercentPerEngineCycle,
    PercentPerLambda,
    #[strum(serialize = "PercentPerRpm")]
    PercentPerRPM,
    Percentage,
    Pressure,
    PulsesPerLongDistance,
    Ratio,
    #[default]
    Raw,
    Resistance,
    Speed,
    Stoichiometry,
    Temperature,
    #[strum(serialize = "Time_us")]
    TimeMicroseconds,
    #[strum(serialize = "TimeUsAsUs")]
    TimeMicrosecondsAsMicroseconds,
    #[strum(serialize = "Time_ms_as_s")]
    TimeMillisecondsAsSeconds,
    #[strum(serialize = "Time_ms")]
    TimeMilliseconds,
    #[strum(serialize = "Time_s")]
    TimeSeconds,
}

impl ChannelType {
    /// Convert raw value to human-readable unit based on Haltech CAN protocol spec
    /// Reference: <https://support.haltech.com/portal/en/kb/articles/haltech-can-ecu-broadcast-protocol>
    pub fn convert_value(&self, raw: f64) -> f64 {
        match self {
            // RPM: y = x (no conversion)
            ChannelType::EngineSpeed => raw,

            // Absolute Pressure: y = x/10 (kPa absolute)
            ChannelType::AbsPressure => raw / 10.0,

            // Gauge Pressure: y = x/10 - 101.3 (kPa gauge, subtract atmospheric)
            // Used for: Coolant Pressure, Fuel Pressure, Oil Pressure, Wastegate Pressure
            ChannelType::Pressure => raw / 10.0 - 101.3,

            // Percentage: y = x/10
            ChannelType::Percentage
            | ChannelType::PercentPerEngineCycle
            | ChannelType::PercentPerLambda
            | ChannelType::PercentPerRPM => raw / 10.0,

            // Angle: y = x/10 (degrees)
            ChannelType::Angle => raw / 10.0,

            // Battery Voltage: y = x/1000 (Volts)
            // Note: CSV export uses millivolts, not the CAN protocol's decavolts
            ChannelType::BatteryVoltage => raw / 1000.0,

            // Temperature: y = x/10 (Kelvin)
            // To convert to Celsius: subtract 273.15 after
            ChannelType::Temperature => raw / 10.0,

            // Speed: y = x/10 (km/h)
            ChannelType::Speed => raw / 10.0,

            // Lambda/AFR: y = x/1000 (λ)
            ChannelType::AFR => raw / 1000.0,

            // Knock Level (Decibel): y = x/100 (dB)
            ChannelType::Decibel => raw / 100.0,

            // Injection Time (microseconds): y = x/1000 (convert to ms)
            ChannelType::TimeMicroseconds => raw / 1000.0,

            // Time in microseconds displayed as microseconds (no conversion)
            ChannelType::TimeMicrosecondsAsMicroseconds => raw,

            // Time milliseconds: y = x (ms)
            ChannelType::TimeMilliseconds => raw,

            // Time milliseconds as seconds: y = x/1000
            ChannelType::TimeMillisecondsAsSeconds => raw / 1000.0,

            // Time seconds: y = x
            ChannelType::TimeSeconds => raw,

            // Acceleration: y = x/10 (m/s²)
            ChannelType::Acceleration => raw / 10.0,

            // Angular velocity: y = x/10 (deg/s)
            ChannelType::AngularVelocity => raw / 10.0,

            // Current types
            ChannelType::Current => raw / 1000.0, // mA to A
            ChannelType::CurrentMicroampsAsMilliamps => raw / 1000.0, // μA to mA
            ChannelType::CurrentMilliampsAsAmps => raw / 1000.0, // mA to A

            // Density: y = x/10 (g/m³)
            ChannelType::Density => raw / 10.0,

            // Flow: y = x (cc/min)
            ChannelType::Flow => raw,

            // Frequency: y = x (Hz)
            ChannelType::Frequency => raw,

            // Fuel Economy: y = x/10
            ChannelType::FuelEconomy => raw / 10.0,

            // Fuel Volume: y = x/10 (L)
            ChannelType::FuelVolume => raw / 10.0,

            // Gear: y = x (no conversion)
            ChannelType::Gear => raw,

            // Gear Ratio: y = x/100
            ChannelType::GearRatio => raw / 100.0,

            // Ratio: y = x/100
            ChannelType::Ratio => raw / 100.0,

            // Resistance: y = x (Ohms)
            ChannelType::Resistance => raw,

            // Stoichiometry: y = x/100
            ChannelType::Stoichiometry => raw / 100.0,

            // Driven distance: NSP logs whole metres, shown in km. Checked on the
            // Odometer channel, whose rate matches Vehicle Speed (km/h x10) exactly.
            ChannelType::DrivenDistance => raw / 1000.0,

            // Mileage (fuel consumption): y = x, scale not verified against a log
            ChannelType::Mileage => raw,

            // Volume types
            ChannelType::EngineVolume | ChannelType::InjFuelVolume => raw,

            // Mass types
            ChannelType::MassOverTime | ChannelType::MassPerCylinder => raw,

            // Other specialized types
            ChannelType::BoostToFuelFlowRate => raw,
            ChannelType::ByteCount => raw,
            ChannelType::PulsesPerLongDistance => raw,

            // Raw/Unknown: no conversion
            ChannelType::Raw => raw,
        }
    }

    /// Get the display unit string for this channel type
    pub fn unit(&self) -> &'static str {
        match self {
            ChannelType::EngineSpeed => "RPM",
            ChannelType::AbsPressure => "kPa",
            ChannelType::Pressure => "kPa",
            ChannelType::Percentage
            | ChannelType::PercentPerEngineCycle
            | ChannelType::PercentPerLambda
            | ChannelType::PercentPerRPM => "%",
            ChannelType::Angle => "°",
            ChannelType::BatteryVoltage => "V",
            ChannelType::Temperature => "K",
            ChannelType::Speed => "km/h",
            ChannelType::AFR => "λ",
            ChannelType::Decibel => "dB",
            ChannelType::TimeMicroseconds => "ms",
            ChannelType::TimeMicrosecondsAsMicroseconds => "μs",
            ChannelType::TimeMilliseconds => "ms",
            ChannelType::TimeMillisecondsAsSeconds => "s",
            ChannelType::TimeSeconds => "s",
            ChannelType::Acceleration => "m/s²",
            ChannelType::AngularVelocity => "°/s",
            ChannelType::Current | ChannelType::CurrentMilliampsAsAmps => "A",
            ChannelType::CurrentMicroampsAsMilliamps => "mA",
            ChannelType::Density => "g/m³",
            ChannelType::Flow => "cc/min",
            ChannelType::Frequency => "Hz",
            ChannelType::FuelEconomy => "L/100km",
            ChannelType::FuelVolume => "L",
            ChannelType::Gear => "",
            ChannelType::GearRatio | ChannelType::Ratio => "",
            ChannelType::Resistance => "Ω",
            ChannelType::Stoichiometry => "",
            ChannelType::DrivenDistance => "km",
            // Fuel consumption per volume, not a distance: no label, so the unit
            // preferences do not convert it as km. Scale not verified against a log.
            ChannelType::Mileage => "",
            ChannelType::EngineVolume | ChannelType::InjFuelVolume => "cc",
            ChannelType::MassOverTime => "g/s",
            ChannelType::MassPerCylinder => "mg",
            _ => "",
        }
    }
}

/// Haltech log file metadata
#[derive(Clone, Debug, Default, Serialize)]
pub struct HaltechMeta {
    pub data_log_version: String,
    pub software: String,
    pub software_version: String,
    pub download_date_time: String,
    pub log_source: String,
    pub log_number: String,
    pub log_date_time: String,
}

/// Haltech channel definition
#[derive(Clone, Debug, Default, Serialize)]
pub struct HaltechChannel {
    pub name: String,
    pub id: String,
    pub r#type: ChannelType,
    pub display_min: Option<f64>,
    pub display_max: Option<f64>,
}

impl HaltechChannel {
    /// Get the display unit for this channel
    pub fn unit(&self) -> &'static str {
        self.r#type.unit()
    }
}

/// Haltech log file parser
pub struct Haltech;

impl Haltech {
    /// Parse timestamp from HH:MM:SS.mmm format to seconds
    fn parse_timestamp(timestamp: &str) -> Option<f64> {
        // Format: "HH:MM:SS.mmm" e.g., "14:15:46.000"
        let parts: Vec<&str> = timestamp.split(':').collect();
        if parts.len() != 3 {
            return None;
        }

        let hours: f64 = parts[0].parse().ok()?;
        let minutes: f64 = parts[1].parse().ok()?;

        // Seconds may include milliseconds
        let seconds: f64 = parts[2].parse().ok()?;

        Some(hours * 3600.0 + minutes * 60.0 + seconds)
    }

    /// Whether the content is a Haltech NSP/ESP CSV export.
    ///
    /// Haltech used to be the default of text detection, so it never needed a
    /// `detect()`. Since the generic fallback took that place, a Haltech file
    /// must be recognised on its own: the `%DataLog%` marker near the top, or
    /// the `Channel :` / `Type :` definition block for an export without it.
    pub fn detect(contents: &str) -> bool {
        // `Key : Value` with any spacing round the colon, as the parser's own
        // regex accepts
        fn is_key(line: &str, key: &str) -> bool {
            line.strip_prefix(key)
                .is_some_and(|rest| rest.trim_start().starts_with(':'))
        }

        let mut saw_channel = false;
        // Blank lines are skipped, so they do not count toward the limits
        let lines = contents.lines().map(str::trim).filter(|l| !l.is_empty());
        for (i, line) in lines.take(60).enumerate() {
            if i < 5 && line == "%DataLog%" {
                return true;
            }
            if is_key(line, "Channel") {
                saw_channel = true;
            } else if saw_channel && is_key(line, "Type") {
                return true;
            }
        }
        false
    }

    /// Check if a line looks like a data row (starts with timestamp)
    fn is_data_row(line: &str) -> bool {
        // Data rows start with HH:MM:SS pattern - uses pre-compiled static regex
        TIMESTAMP_REGEX.is_match(line)
    }
}

impl Parseable for Haltech {
    fn parse(&self, file_contents: &str) -> Result<Log, Box<dyn Error>> {
        let mut meta = HaltechMeta::default();
        let mut channels: Vec<Channel> = Vec::with_capacity(50); // Typical log has ~20-50 channels

        // Regex for key-value pairs like "Key : Value"
        let kv_regex =
            Regex::new(r"^(?<name>[^:]+?)\s*:\s*(?<value>.+)$").expect("Failed to compile regex");

        let mut current_channel = HaltechChannel::default();
        let mut data_lines: Vec<&str> = Vec::new();

        // Phase 1: Parse metadata and channels, collect data lines
        for line in file_contents.lines() {
            let line = line.trim();

            // Skip empty lines and header marker
            if line.is_empty() || line == "%DataLog%" {
                continue;
            }

            // Check if this is a data row
            if Self::is_data_row(line) {
                // Push any pending channel before collecting data lines
                if !current_channel.name.is_empty() {
                    channels.push(Channel::Haltech(current_channel));
                    current_channel = HaltechChannel::default();
                }

                // Collect data line for parallel processing
                data_lines.push(line);
                continue;
            }

            // A later `Log :` line starts another recording. It goes through the data lines to
            // keep its place between the rows.
            if !data_lines.is_empty()
                && line
                    .strip_prefix("Log")
                    .is_some_and(|rest| rest.trim_start().starts_with(':'))
            {
                data_lines.push(line);
                continue;
            }

            // Not in data section yet - parse metadata and channel definitions
            if data_lines.is_empty()
                && let Some(captures) = kv_regex.captures(line)
            {
                let name = captures["name"].trim();
                let value = captures["value"].trim().to_string();

                match name {
                    "DataLogVersion" => meta.data_log_version = value,
                    "Software" => meta.software = value,
                    "SoftwareVersion" => meta.software_version = value,
                    "DownloadDateTime" | "DownloadDate/Time" => meta.download_date_time = value,
                    "Log Source" => meta.log_source = value,
                    "Log Number" => meta.log_number = value,
                    "Log" => meta.log_date_time = value,
                    // "Channel" key indicates start of a new channel definition
                    "Channel" => {
                        if !current_channel.name.is_empty() {
                            channels.push(Channel::Haltech(current_channel));
                        }
                        current_channel = HaltechChannel::default();
                        current_channel.name = value;
                    }
                    "ID" => current_channel.id = value,
                    "Type" => {
                        if let Ok(channel_type) = ChannelType::from_str(&value) {
                            current_channel.r#type = channel_type;
                        } else {
                            tracing::warn!("Unknown channel type: {}", value);
                            current_channel.r#type = ChannelType::Raw;
                        }
                    }
                    "DisplayMaxMin" => {
                        let values: Vec<&str> = value.split(',').collect();
                        if values.len() >= 2 {
                            current_channel.display_max = values[0].trim().parse().ok();
                            current_channel.display_min = values[1].trim().parse().ok();
                        }
                    }
                    _ => {}
                }
            }
        }

        // Phase 2: parse the data rows in parallel chunks and write them into
        // the columns in file order (`par_lines`). Unparseable fields (blank,
        // "N/A", text gears) and NSP's "no reading" sentinels are `None` and
        // take the last known value for that column (0.0 before the first
        // valid sample), matching the ECUMaster parser.
        let channel_count = channels.len();
        let mut times: Vec<f64> = Vec::with_capacity(data_lines.len());
        let mut store = ColumnStore::with_capacity(channel_count, data_lines.len());
        let mut last_values: Vec<f64> = vec![0.0; channel_count];
        let mut row: Vec<f64> = Vec::with_capacity(channel_count + 1);
        // First timestamp is the base for relative times.
        let mut first_timestamp: Option<f64> = None;
        // Timestamps are wall-clock time-of-day, so a session crossing
        // midnight wraps from ~86400 back to 0. Accumulate a 24h offset
        // on each backwards jump (>1s guard skips timestamp jitter) to
        // keep `times` monotonic — computed-channel time-shift lookups
        // binary-search this vector and require sorted order.
        let mut prev_raw = f64::NEG_INFINITY;
        let mut day_offset = 0.0_f64;
        // Per channel, the first record of the running "no reading" stretch
        let mut no_reading: Vec<Option<usize>> = vec![None; channel_count];

        par_lines::parse_lines(
            &data_lines,
            channel_count + 1,
            |line, out: &mut Vec<Option<f64>>| {
                if line.starts_with("Log") {
                    return Some(NEW_RECORDING);
                }
                let mut parts = line.split(',');
                let timestamp_secs = Self::parse_timestamp(parts.next()?.trim())?;
                let start = out.len();
                // Apply the unit conversion of the channel at each position
                for (idx, v) in parts.enumerate() {
                    out.push(v.trim().parse::<f64>().ok().and_then(|raw_value| {
                        // NSP writes an i32 sentinel family (-2147483617, ...)
                        // for "no reading". Scaled by the channel conversion it
                        // becomes a plausible-looking huge number (lambda / 1000
                        // gave a -31,568,009 AFR minimum), so treat it like a
                        // blank field and let the last known value fill it.
                        if is_invalid_sample(raw_value) {
                            // Text such as "NaN" is a blank; only the sentinel says "no reading"
                            return raw_value.is_finite().then_some(NO_READING);
                        }
                        Some(match channels.get(idx) {
                            Some(Channel::Haltech(ch)) => ch.r#type.convert_value(raw_value),
                            _ => raw_value,
                        })
                    }));
                }
                (out.len() > start).then_some(timestamp_secs)
            },
            |timestamp, values| {
                if timestamp == NEW_RECORDING {
                    for (channel, slot) in no_reading.iter_mut().enumerate() {
                        keep_filled(&mut store, &times, channel, slot.take());
                    }
                    if !times.is_empty() {
                        store.start_recording();
                    }
                    return;
                }
                let first = *first_timestamp.get_or_insert(timestamp);
                if timestamp + 1.0 < prev_raw {
                    day_offset += 86_400.0;
                }
                prev_raw = timestamp;

                // Fill every field, so a later row sees this row's values even
                // when this row is too short to keep.
                let kept = channel_count == 0 || values.len() >= channel_count;
                row.clear();
                for (idx, value) in values.iter().enumerate() {
                    row.push(match *value {
                        Some(v) if v.is_nan() => {
                            if kept && let Some(slot) = no_reading.get_mut(idx) {
                                slot.get_or_insert(times.len());
                            }
                            last_values.get(idx).copied().unwrap_or(0.0)
                        }
                        Some(v) => {
                            if let Some(slot) = no_reading.get_mut(idx) {
                                keep_filled(&mut store, &times, idx, slot.take());
                            }
                            if let Some(slot) = last_values.get_mut(idx) {
                                *slot = v;
                            }
                            v
                        }
                        None => last_values.get(idx).copied().unwrap_or(0.0),
                    });
                }

                // Data integrity: drop a row with fewer values than channels.
                if kept {
                    times.push(timestamp + day_offset - first);
                    store.push_row(&row);
                }
            },
        );
        for (channel, slot) in no_reading.into_iter().enumerate() {
            keep_filled(&mut store, &times, channel, slot);
        }
        store.finish();

        tracing::info!(
            "Parsed Haltech log: {} channels, {} data points",
            channels.len(),
            store.len()
        );

        Ok(Log {
            meta: Meta::Haltech(meta),
            channels,
            times,
            columns: store,
        })
    }
}

/// What the row parser returns for a field with NSP's "no reading" code. No channel converts to it.
const NO_READING: f64 = f64::NAN;
/// The timestamp of a line that starts another recording.
const NEW_RECORDING: f64 = f64::NEG_INFINITY;
/// Shorter "no reading" stretches are not kept: one log has the code on 99 % of the wideband
/// rows, between slow readings.
const MIN_FILLED_S: f64 = 1.0;

/// Keep the "no reading" stretch that started at `first` and ends with the last pushed record.
fn keep_filled(store: &mut ColumnStore, times: &[f64], channel: usize, first: Option<usize>) {
    if let Some(first) = first
        && let Some(last) = times.len().checked_sub(1)
        && first <= last
        && times[last] - times[first] >= MIN_FILLED_S
    {
        store.add_filled(Filled {
            channel,
            first,
            last,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_timestamp() {
        assert_eq!(Haltech::parse_timestamp("00:00:00.000"), Some(0.0));
        assert_eq!(Haltech::parse_timestamp("00:01:00.000"), Some(60.0));
        assert_eq!(Haltech::parse_timestamp("01:00:00.000"), Some(3600.0));
        assert_eq!(Haltech::parse_timestamp("14:15:46.000"), Some(51346.0));
        assert_eq!(Haltech::parse_timestamp("14:15:46.500"), Some(51346.5));
    }

    #[test]
    fn test_parse_haltech_log() {
        let sample = r#"%DataLog%
DataLogVersion : 1.1
Software : Haltech NSP
SoftwareVersion : 999.999.999.999
DownloadDateTime : 20250718 04:09:48
Channel : RPM
ID : 384
Type : EngineSpeed
DisplayMaxMin : 20000,0
Channel : Manifold Pressure
ID : 224
Type : Pressure
DisplayMaxMin : 4013,13
Log Source : 20
Log Number : 1118
Log : 20250718 02:15:46
14:15:46.000,5000,1013
14:15:46.020,5100,1020
14:15:46.040,5200,1030
"#;

        let parser = Haltech;
        let log = parser.parse(sample).unwrap();

        assert_eq!(log.channels.len(), 2);
        assert_eq!(log.channels[0].name(), "RPM");
        assert_eq!(log.channels[1].name(), "Manifold Pressure");
        assert_eq!(log.times.len(), 3);
        assert_eq!(log.record_count(), 3);

        // Check relative timestamps (now stored as f64)
        assert!((log.times[0] - 0.0).abs() < 0.001);
        assert!((log.times[1] - 0.020).abs() < 0.001);
        assert!((log.times[2] - 0.040).abs() < 0.001);

        // Check unit conversions are applied
        // RPM: y = x (no conversion) - raw 5000 -> 5000 RPM
        assert_eq!(log.value(0, 0).unwrap(), 5000.0);

        // Pressure: y = x/10 - 101.3 (gauge kPa) - raw 1013 -> 0.0 kPa
        let pressure_value = log.value(0, 1).unwrap();
        assert!(
            (pressure_value - 0.0).abs() < 0.01,
            "Expected ~0.0, got {}",
            pressure_value
        );

        // Check units
        assert_eq!(log.channels[0].unit(), "RPM");
        assert_eq!(log.channels[1].unit(), "kPa");
    }

    #[test]
    fn carried_values_and_midnight_cross_parse_chunks() {
        // Over two chunks of the parallel parse (512 lines each for this
        // width): a short row at the end of chunk 1 is dropped but still sets
        // the last value, which fills a blank in the first row of chunk 2, and
        // the clock passes midnight at the start of chunk 3.
        let mut text = String::from(
            "%DataLog%\nDataLogVersion : 1.1\nSoftware : Haltech NSP\n\
             Channel : A\nID : 1\nType : Raw\nChannel : B\nID : 2\nType : Raw\n\
             Log : 20251211 23:59:49\n",
        );
        let rows = 1100;
        for r in 0..rows {
            // Row 1024 is 00:00:00.000
            let ms = (86_400_000 - 10_240 + r * 10) % 86_400_000;
            let (h, m, sec, milli) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
            let fields = match r {
                511 => "42".to_string(),
                512 => ",7".to_string(),
                _ => format!("{r},{}", r * 2),
            };
            text.push_str(&format!("{h:02}:{m:02}:{sec:02}.{milli:03},{fields}\n"));
        }
        let log = Haltech.parse(&text).unwrap();
        assert_eq!(log.record_count(), rows - 1, "the short row is dropped");
        assert_eq!(log.columns.dropped_values(), 0);
        // File row 512 is record 511: its blank A carries the dropped row's 42.
        assert_eq!(log.value(511, 0), Some(42.0));
        assert_eq!(log.value(511, 1), Some(7.0));
        assert_eq!(log.value(510, 0), Some(510.0));
        // Times run on through the dropped row and through midnight.
        for (i, w) in log.times.windows(2).enumerate() {
            let step = w[1] - w[0];
            let expected = if i == 510 { 0.02 } else { 0.01 };
            assert!((step - expected).abs() < 1e-6, "step {i}: {step}");
        }
    }

    #[test]
    fn no_reading_sentinel_carries_last_value() {
        // NSP writes -2147483617 when the wideband has no reading. Scaled as
        // lambda it showed up as a -2,147,483.6 λ minimum on the channel card.
        let sample = r#"%DataLog%
DataLogVersion : 1.1
Software : Haltech NSP
Channel : Wideband O2 Overall
ID : 1
Type : AFR
DisplayMaxMin : 2000,0
Log : 20250718 02:15:46
14:15:46.000,-2147483617
14:15:46.020,980
14:15:46.040,-2147483637
14:15:46.060,1010
"#;
        let log = Haltech.parse(sample).unwrap();
        let lambda: Vec<f64> = log.get_channel_data(0);
        // Before the first reading the column reads 0.0, then holds 0.98.
        assert_eq!(lambda, vec![0.0, 0.98, 0.98, 1.01]);
    }

    #[test]
    fn test_channel_type_conversions() {
        // RPM: no conversion
        assert_eq!(ChannelType::EngineSpeed.convert_value(5000.0), 5000.0);

        // Absolute Pressure: y = x/10
        assert_eq!(ChannelType::AbsPressure.convert_value(1013.0), 101.3);

        // Gauge Pressure: y = x/10 - 101.3
        assert!((ChannelType::Pressure.convert_value(1013.0) - 0.0).abs() < 0.01);
        assert!((ChannelType::Pressure.convert_value(2013.0) - 100.0).abs() < 0.01);

        // Percentage: y = x/10
        assert_eq!(ChannelType::Percentage.convert_value(500.0), 50.0);
        assert_eq!(ChannelType::Percentage.convert_value(1000.0), 100.0);

        // Angle: y = x/10
        assert_eq!(ChannelType::Angle.convert_value(150.0), 15.0);
        assert_eq!(ChannelType::Angle.convert_value(-300.0), -30.0);

        // Battery Voltage: y = x/1000 (CSV uses millivolts)
        assert_eq!(ChannelType::BatteryVoltage.convert_value(14000.0), 14.0);

        // Temperature: y = x/10 (Kelvin)
        assert_eq!(ChannelType::Temperature.convert_value(2931.0), 293.1);

        // Speed: y = x/10
        assert_eq!(ChannelType::Speed.convert_value(1200.0), 120.0);

        // Lambda/AFR: y = x/1000
        assert_eq!(ChannelType::AFR.convert_value(1000.0), 1.0);
        assert_eq!(ChannelType::AFR.convert_value(850.0), 0.85);

        // Knock dB: y = x/100
        assert_eq!(ChannelType::Decibel.convert_value(2500.0), 25.0);

        // Time microseconds to ms: y = x/1000
        assert_eq!(ChannelType::TimeMicroseconds.convert_value(5000.0), 5.0);
    }

    #[test]
    fn test_is_data_row() {
        assert!(Haltech::is_data_row("14:15:46.000,5000,1013"));
        assert!(Haltech::is_data_row("0:00:00.000,100,200"));
        assert!(!Haltech::is_data_row("Channel : RPM"));
        assert!(!Haltech::is_data_row("ID : 384"));
        assert!(!Haltech::is_data_row("%DataLog%"));
    }

    #[test]
    fn test_recordings_and_filled_readings() {
        let sentinel = "-2147483617";
        let mut csv = String::from(
            "%DataLog%\nDataLogVersion : 1.1\n\nChannel : RPM\nID : 1\nType : EngineSpeed\n\n\
             Channel : Lambda\nID : 2\nType : AFR\n\nLog Source : 20\nLog : 1\n",
        );
        // Blank cells do not end the stretch; the join does
        for (i, cell) in ["900", sentinel, "", sentinel, sentinel].iter().enumerate() {
            csv += &format!("10:00:0{i}.000,1000,{cell}\n");
        }
        csv += &format!("Log : 2\n10:01:00.000,1000,{sentinel}\n10:01:02.000,1000,{sentinel}\n");
        csv += &format!("10:01:03.000,1000,950\n10:01:03.500,1000,{sentinel}\n");
        let log = Haltech.parse(&csv).unwrap();
        assert_eq!(log.columns.recordings(), [0..5, 5..9]);
        let filled: Vec<_> = log
            .columns
            .filled()
            .iter()
            .map(|f| (f.channel, f.first, f.last))
            .collect();
        // The last stretch is one record long
        assert_eq!(filled, [(1, 1, 4), (1, 5, 6)]);
        let lambda = log.channel(1).unwrap();
        assert!(lambda[..7].iter().all(|v| *v == lambda[0]));
    }
}

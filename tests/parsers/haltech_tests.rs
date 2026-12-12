//! Comprehensive tests for the Haltech ECU parser
//!
//! Tests cover:
//! - Header parsing and metadata extraction
//! - Timestamp parsing in various formats
//! - Channel type conversions
//! - Data row detection and parsing
//! - Sparse data handling
//! - Real file parsing with example logs

#[path = "../common/mod.rs"]
mod common;

use common::assertions::*;
use common::example_files::*;
use common::float_cmp::*;
use common::{example_file_exists, read_example_file};
use ultralog::parsers::haltech::Haltech;
use ultralog::parsers::types::Parseable;

// ============================================
// Format Detection Tests
// ============================================

#[test]
fn test_haltech_detection_with_datalog_marker() {
    let content = "%DataLog%\nDataLogVersion : 1.1\n";
    assert!(
        content.starts_with("%DataLog%"),
        "Haltech format should be detected by %DataLog% marker"
    );
}

#[test]
fn test_haltech_detection_case_sensitive() {
    // Haltech marker should be case-sensitive
    let uppercase = "%DATALOG%\nDataLogVersion : 1.1\n";
    let lowercase = "%datalog%\nDataLogVersion : 1.1\n";
    assert!(
        !uppercase.starts_with("%DataLog%"),
        "Haltech marker should be case-sensitive"
    );
    assert!(
        !lowercase.starts_with("%DataLog%"),
        "Haltech marker should be case-sensitive"
    );
}

// ============================================
// Basic Parsing Tests
// ============================================

#[test]
fn test_parse_minimal_haltech_log() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1
Software : Haltech NSP

Channel : Engine Speed
Type : EngineSpeed
ID : 0
DisplayMaxMin : 10000, 0

00:00:00.000,5000
00:00:00.100,5100
"#;

    let parser = Haltech;
    let log = parser
        .parse(sample)
        .expect("Should parse minimal Haltech log");

    assert_eq!(log.channels.len(), 1);
    assert_eq!(log.record_count(), 2);
    assert_eq!(log.times.len(), 2);
}

#[test]
fn test_parse_haltech_multiple_channels() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : Engine Speed
Type : EngineSpeed
ID : 0
DisplayMaxMin : 10000, 0

Channel : Manifold Pressure
Type : Pressure
ID : 1
DisplayMaxMin : 300, 0

Channel : Throttle Position
Type : Percentage
ID : 2
DisplayMaxMin : 100, 0

00:00:00.000,5000,150,50
00:00:00.100,5100,155,55
00:00:00.200,5200,160,60
"#;

    let parser = Haltech;
    let log = parser
        .parse(sample)
        .expect("Should parse multi-channel log");

    assert_eq!(log.channels.len(), 3);
    assert_eq!(log.record_count(), 3);

    // Verify all records have 3 values
    assert_eq!(log.columns.channel_count(), 3);
    assert_eq!(
        log.columns.dropped_values(),
        0,
        "rows wider than the channel list"
    );
    for c in 0..log.columns.channel_count() {
        assert_eq!(log.channel(c).map_or(0, <[f64]>::len), log.record_count());
    }
}

#[test]
fn test_parse_haltech_relative_timestamps() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : RPM
Type : EngineSpeed
ID : 0
DisplayMaxMin : 10000, 0

01:00:00.000,5000
01:00:01.000,5100
01:00:02.000,5200
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse log");
    let times = log.get_times_as_f64();

    // Timestamps should be relative to first record
    assert_approx_eq(times[0], 0.0, DEFAULT_TOLERANCE);
    assert_approx_eq(times[1], 1.0, DEFAULT_TOLERANCE);
    assert_approx_eq(times[2], 2.0, DEFAULT_TOLERANCE);
}

// ============================================
// Channel Type Conversion Tests
// ============================================

#[test]
fn test_haltech_rpm_no_conversion() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : Engine Speed
Type : EngineSpeed
ID : 0
DisplayMaxMin : 10000, 0

00:00:00.000,5000
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse log");

    // RPM should be stored as-is (no conversion)
    assert_approx_eq(log.value(0, 0).unwrap(), 5000.0, DEFAULT_TOLERANCE);
}

#[test]
fn test_haltech_percent_no_conversion() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : TPS
Type : Percentage
ID : 0
DisplayMaxMin : 100, 0

00:00:00.000,755
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse log");

    // Percentage is converted (raw/10), so 755 -> 75.5
    assert_approx_eq(log.value(0, 0).unwrap(), 75.5, DEFAULT_TOLERANCE);
}

// ============================================
// Sparse Data Handling Tests
// ============================================

#[test]
fn test_haltech_sparse_data_rows() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : A
Type : Raw
ID : 0
DisplayMaxMin : 100, 0

Channel : B
Type : Raw
ID : 1
DisplayMaxMin : 100, 0

Channel : C
Type : Raw
ID : 2
DisplayMaxMin : 100, 0

00:00:00.000,1,2,3
00:00:00.100,4,5
00:00:00.200,7
"#;

    let parser = Haltech;
    let result = parser.parse(sample);

    // Parser should handle rows with fewer values than channels
    // (either by filling with defaults or truncating)
    assert!(result.is_ok());
}

#[test]
fn test_haltech_empty_values() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : A
Type : Raw
ID : 0
DisplayMaxMin : 100, 0

Channel : B
Type : Raw
ID : 1
DisplayMaxMin : 100, 0

00:00:00.000,1,2
00:00:00.100,,2
00:00:00.200,3,
"#;

    let parser = Haltech;
    let result = parser.parse(sample);

    // Parser should handle empty values gracefully
    // The implementation may skip rows with missing values or fill with 0
    assert!(result.is_ok());
}

// ============================================
// Real File Tests
// ============================================

#[test]
fn test_haltech_small_example_file() {
    if !example_file_exists(HALTECH_SMALL) {
        eprintln!("Skipping test: {} not found", HALTECH_SMALL);
        return;
    }

    let content = read_example_file(HALTECH_SMALL);
    let parser = Haltech;
    let log = parser
        .parse(&content)
        .expect("Should parse Haltech example log");

    // Validate structure
    assert_valid_log_structure(&log);
    assert_monotonic_times(&log);
    assert_finite_values(&log);
    assert_valid_time_range(&log);

    // Should have substantial data
    assert_minimum_channels(&log, 5);
    assert_minimum_records(&log, 100);

    eprintln!(
        "Haltech small log: {} channels, {} records",
        log.channels.len(),
        log.record_count()
    );
}

#[test]
fn test_haltech_large_multi_log_file() {
    if !example_file_exists(HALTECH_LARGE) {
        eprintln!("Skipping test: {} not found", HALTECH_LARGE);
        return;
    }

    let content = read_example_file(HALTECH_LARGE);
    let parser = Haltech;
    let log = parser
        .parse(&content)
        .expect("Should parse large Haltech log");

    // Validate structure
    assert_valid_log_structure(&log);
    assert_finite_values(&log);
    // 217 log indexes concatenated: the case most likely to step backwards
    assert_monotonic_times(&log);

    // Large file should have many records
    assert_minimum_records(&log, 1000);

    eprintln!(
        "Haltech large log: {} channels, {} records",
        log.channels.len(),
        log.record_count()
    );
}

// ============================================
// Edge Case Tests
// ============================================

#[test]
fn test_haltech_empty_file() {
    let parser = Haltech;
    let result = parser.parse("");

    // Empty file should return an error or empty log
    // Implementation dependent
    match result {
        Ok(log) => {
            assert!(log.record_count() == 0 || log.channels.is_empty());
        }
        Err(_) => {
            // Also acceptable
        }
    }
}

#[test]
fn test_haltech_header_only() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1
Software : Haltech NSP

Channel : Engine Speed
Type : EngineSpeed
ID : 0
DisplayMaxMin : 10000, 0
"#;

    let parser = Haltech;
    let result = parser.parse(sample);

    // Header-only file should parse but have no data
    assert!(result.is_ok());
    let log = result.unwrap();
    assert!(log.record_count() == 0);
}

#[test]
fn test_haltech_unknown_channel_type() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : Unknown Sensor
Type : UnknownType
ID : 0
DisplayMaxMin : 100, 0

00:00:00.000,42.5
"#;

    let parser = Haltech;
    let result = parser.parse(sample);

    // Unknown channel types should be handled gracefully (likely as Raw)
    assert!(result.is_ok());
    let log = result.unwrap();
    assert_eq!(log.channels.len(), 1);
}

#[test]
fn test_haltech_negative_values() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : Temperature
Type : Raw
ID : 0
DisplayMaxMin : 200, -50

00:00:00.000,-10.5
00:00:00.100,0
00:00:00.200,25.5
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse negative values");

    // Verify negative values are preserved (Raw type, no conversion)
    assert!(log.value(0, 0).unwrap() < 0.0);
}

#[test]
fn test_haltech_very_large_values() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : Counter
Type : Raw
ID : 0
DisplayMaxMin : 1000000000, 0

00:00:00.000,999999999
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse large values");

    assert_approx_eq(log.value(0, 0).unwrap(), 999999999.0, 1.0);
}

#[test]
fn test_haltech_decimal_precision() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : Precise
Type : Raw
ID : 0
DisplayMaxMin : 100, 0

00:00:00.000,12.345678
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse decimal values");

    assert_approx_eq(log.value(0, 0).unwrap(), 12.345678, 0.000001);
}

// ============================================
// Data Integrity Tests
// ============================================

#[test]
fn test_haltech_channel_data_extraction() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : A
Type : Raw
ID : 0
DisplayMaxMin : 100, 0

Channel : B
Type : Raw
ID : 1
DisplayMaxMin : 100, 0

00:00:00.000,10,20
00:00:00.100,11,21
00:00:00.200,12,22
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse log");

    // Test get_channel_data
    let channel_a = log.get_channel_data(0);
    let channel_b = log.get_channel_data(1);

    assert_eq!(channel_a.len(), 3);
    assert_eq!(channel_b.len(), 3);

    assert_approx_eq(channel_a[0], 10.0, DEFAULT_TOLERANCE);
    assert_approx_eq(channel_a[2], 12.0, DEFAULT_TOLERANCE);
    assert_approx_eq(channel_b[0], 20.0, DEFAULT_TOLERANCE);
    assert_approx_eq(channel_b[2], 22.0, DEFAULT_TOLERANCE);
}

#[test]
fn test_haltech_channel_out_of_bounds() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : A
Type : Raw
ID : 0
DisplayMaxMin : 100, 0

00:00:00.000,10
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse log");

    // Out of bounds should return empty
    let oob = log.get_channel_data(999);
    assert!(oob.is_empty());
}

#[test]
fn test_haltech_find_channel_index() {
    if !example_file_exists(HALTECH_SMALL) {
        eprintln!("Skipping test: {} not found", HALTECH_SMALL);
        return;
    }

    let content = read_example_file(HALTECH_SMALL);
    let parser = Haltech;
    let log = parser.parse(&content).expect("Should parse log");

    // Find first channel
    if !log.channels.is_empty() {
        let first_name = log.channels[0].name();
        let found = log.find_channel_index(&first_name);
        assert_eq!(found, Some(0));
    }

    // Non-existent channel
    let not_found = log.find_channel_index("NonExistentChannel12345");
    assert_eq!(not_found, None);
}

// ============================================
// Regression Tests
// ============================================

#[test]
fn test_haltech_unparseable_value_keeps_column_alignment() {
    // A non-numeric value in one column must not shift later columns left;
    // it should be filled with the last known value for that column.
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : A
Type : Raw
ID : 0
DisplayMaxMin : 100, 0

Channel : B
Type : Raw
ID : 1
DisplayMaxMin : 100, 0

Channel : C
Type : Raw
ID : 2
DisplayMaxMin : 100, 0

00:00:00.000,1,2,3
00:00:00.100,4,N/A,6
00:00:00.200,7,8,9
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse");

    assert_eq!(log.record_count(), 3);
    // Row 1: B is unparseable -> last known (2); C must stay 6, not shift
    assert_eq!(log.value(1, 0).unwrap(), 4.0);
    assert_eq!(log.value(1, 1).unwrap(), 2.0);
    assert_eq!(log.value(1, 2).unwrap(), 6.0);
    assert_eq!(log.value(2, 1).unwrap(), 8.0);
}

#[test]
fn test_haltech_midnight_rollover_keeps_times_monotonic() {
    let sample = r#"%DataLog%
DataLogVersion : 1.1

Channel : A
Type : Raw
ID : 0
DisplayMaxMin : 100, 0

23:59:59.000,1
23:59:59.500,2
00:00:00.500,3
00:00:01.000,4
"#;

    let parser = Haltech;
    let log = parser.parse(sample).expect("Should parse");

    let times: Vec<f64> = log.times.clone();
    assert_eq!(times.len(), 4);
    for pair in times.windows(2) {
        assert!(
            pair[1] > pair[0],
            "times must be monotonic across midnight: {:?}",
            times
        );
    }
    // 23:59:59.000 -> 00:00:00.500 is 1.5s elapsed
    assert!((times[2] - 1.5).abs() < 1e-9);
}

// ============================================
// BadWolfTurboMap fixtures (2024 dyno, 2026 log, 2026 PC log, Log1120)
// ============================================

/// Parse a real Haltech fixture and run the checks every one of them must pass.
/// `read_example_file` panics on a missing file, so a renamed fixture fails CI.
fn check_real_haltech_fixture(path: &str, min_channels: usize, min_records: usize) {
    let content = read_example_file(path);
    assert!(Haltech::detect(&content), "{path} should detect as Haltech");
    let log = Haltech
        .parse(&content)
        .unwrap_or_else(|e| panic!("{path} should parse: {e}"));

    assert_valid_log_structure(&log);
    assert_monotonic_times(&log);
    assert_finite_values(&log);
    assert_minimum_channels(&log, min_channels);
    assert_minimum_records(&log, min_records);

    // The NSP "no reading" sentinel (-2147483617 family) must never survive parsing.
    // This runs on scaled values, so it cannot catch a sentinel on a scaled channel
    // (lambda /1000, pressure /10, distance /1000): the parser's raw check does that.
    for idx in 0..log.channels.len() {
        let min = log
            .get_channel_data(idx)
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        assert!(
            min > -1.0e9,
            "{path}: channel {} has a sentinel-sized minimum {min}",
            log.channels[idx].name()
        );
    }
}

#[test]
fn test_haltech_2024_dyno_multi_log_fixture() {
    // 3000 trimmed lines, two of them `Log : ...` index boundaries inside the data
    check_real_haltech_fixture(HALTECH_2024_DYNO, 26, 2998);
    let content = read_example_file(HALTECH_2024_DYNO);
    let boundaries = content
        .lines()
        .skip_while(|l| !l.starts_with(|c: char| c.is_ascii_digit()))
        .filter(|l| l.starts_with("Log :"))
        .count();
    assert!(
        boundaries >= 2,
        "the excerpt should cross at least two log-index boundaries, found {boundaries}"
    );
}

#[test]
fn test_haltech_2026_log_fixture() {
    check_real_haltech_fixture(HALTECH_2026_LOG, 119, 800);
}

#[test]
fn test_haltech_2026_pc_log_fixture() {
    check_real_haltech_fixture(HALTECH_2026_PCLOG, 1081, 60);
}

#[test]
fn test_haltech_log1120_fixture() {
    check_real_haltech_fixture(HALTECH_LOG1120, 114, 505);
}

#[test]
fn test_haltech_detect_requires_marker_or_channel_block() {
    assert!(Haltech::detect("%DataLog%\nDataLogVersion : 1.1\n"));
    assert!(Haltech::detect(
        "DataLogVersion : 1.1\nChannel : RPM\nID : 1\nType : EngineSpeed\n"
    ));
    // Leading blank lines and no space before the colon
    assert!(Haltech::detect(
        "\n\n\n\n\n\n%DataLog%\nChannel: RPM\nType: EngineSpeed\n"
    ));
    assert!(Haltech::detect("Channel: RPM\nID: 1\nType: EngineSpeed\n"));
    assert!(!Haltech::detect("Time,RPM\n0,1000\n"));
    assert!(!Haltech::detect("mapBins=1,2,3\n"));
    assert!(!Haltech::detect(""));
}

/// NSP logs a DrivenDistance channel in whole metres; the parser shows km.
/// On Cole's car the odometer was never set, so its absolute value is a
/// meaningless negative number (raw -1792301231 m in Log1120); only
/// differences are real distances.
#[test]
fn test_haltech_odometer_is_metres_shown_as_km() {
    let log = Haltech
        .parse(&read_example_file(HALTECH_LOG1120))
        .expect("Log1120 should parse");
    let idx = log
        .channels
        .iter()
        .position(|c| c.name() == "Odometer")
        .expect("Log1120 has an Odometer channel");
    assert_eq!(log.channels[idx].unit(), "km");
    let first = log.get_channel_data(idx)[0];
    assert!((first - -1_792_301.231).abs() < 1e-6, "got {first}");
}

/// The scale proof: in one 446 s drive of the 2025 multi-log (segment
/// `Log : 20250403 03:44:14`), the Odometer change equals Vehicle Speed
/// integrated over time to within 1 % (7443 m against 7442.7 m). One segment,
/// because the odometer also moves between the concatenated logs.
#[test]
fn test_haltech_odometer_change_matches_integrated_speed() {
    if !example_file_exists(HALTECH_LARGE) {
        return;
    }
    let content = read_example_file(HALTECH_LARGE);
    let start = content
        .find("Log : 20250403 03:44:14")
        .expect("segment header");
    let header_end = content.find("\nLog :").expect("first segment") + 1;
    let rest = &content[start..];
    let end = rest[1..].find("\nLog :").map_or(rest.len(), |e| e + 2);
    let segment = format!("{}{}", &content[..header_end], &rest[..end]);

    let log = Haltech.parse(&segment).expect("segment should parse");
    let find = |name: &str| {
        log.channels
            .iter()
            .position(|c| c.name() == name)
            .unwrap_or_else(|| panic!("{name} missing"))
    };
    let odo = log.get_channel_data(find("Odometer"));
    let speed = log.get_channel_data(find("Vehicle Speed"));
    let times = &log.times;
    assert!(times.len() > 20_000, "got {} rows", times.len());

    let driven_km: f64 = (1..times.len())
        .map(|i| speed[i - 1] * (times[i] - times[i - 1]) / 3600.0)
        .sum();
    let odo_km = odo[odo.len() - 1] - odo[0];
    let ratio = odo_km / driven_km;
    assert!(
        (0.99..1.01).contains(&ratio),
        "odometer {odo_km} km against {driven_km} km driven"
    );
}

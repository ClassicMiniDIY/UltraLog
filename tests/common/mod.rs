//! Common test utilities shared across all test modules
//!
//! This module provides helper functions for reading example files,
//! creating test fixtures, and other common testing operations.

// This module is compiled into each integration test binary separately, and
// every binary uses only a subset of these helpers. Without this, each binary
// reports the helpers it happens not to use as dead code.
#![allow(dead_code)]

use std::path::Path;

/// Helper function to read a text file, panicking with a clear message if not found.
/// This ensures CI catches missing example files instead of silently skipping tests.
pub fn read_example_file(file_path: &str) -> String {
    std::fs::read_to_string(file_path)
        .unwrap_or_else(|e| panic!("Failed to read example file '{}': {}", file_path, e))
}

/// Helper function to read a binary file, panicking with a clear message if not found.
pub fn read_example_binary(file_path: &str) -> Vec<u8> {
    std::fs::read(file_path)
        .unwrap_or_else(|e| panic!("Failed to read example file '{}': {}", file_path, e))
}

/// Helper function to quote channel names that contain spaces for use in formulas
pub fn quote_if_needed(name: &str) -> String {
    if name.contains(' ') {
        format!("\"{}\"", name)
    } else {
        name.to_string()
    }
}

/// Check if an example file exists (useful for conditional tests)
pub fn example_file_exists(file_path: &str) -> bool {
    Path::new(file_path).exists()
}

/// Get the absolute path to an example file
pub fn get_example_file_path(file_path: &str) -> String {
    file_path.to_string()
}

/// Example log file paths for each ECU type
pub mod example_files {
    // Haltech example files
    pub const HALTECH_SMALL: &str = "exampleLogs/haltech/2025-07-18_0215pm_Log1118.csv";
    pub const HALTECH_LARGE: &str = "exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv";

    // Trimmed Haltech Nexus R3 fixtures from BadWolfTurboMap (Cole's car), see CLAUDE.md
    // "Test Data". Header block kept whole; data rows trimmed.
    /// Oldest log in the source repo (2024-04-16), a dyno multi-log (Logs 162-222):
    /// 3000 rows centred on the 6981 RPM peak.
    pub const HALTECH_2024_DYNO: &str =
        "exampleLogs/haltech/2024-04-16_0525pm_Logs162to222_excerpt.csv";
    /// Newest log (2026-05-11, 119 channels), a bench wheel-speed test with the engine
    /// off: 800 rows centred on the Undriven Wheel Speed peak.
    pub const HALTECH_2026_LOG: &str = "exampleLogs/haltech/2026-05-11_1243pm_Log1386_excerpt.csv";
    /// A PC (laptop) log with 1081 channels: the first 60 rows.
    pub const HALTECH_2026_PCLOG: &str = "exampleLogs/haltech/PCLog_2026-05-11_1248pm_excerpt.csv";
    /// The smallest log in the source repo, whole (505 rows).
    pub const HALTECH_LOG1120: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    /// Files that are not logs (tunes, a native Haltech archive). Each must be refused
    /// with an error, never loaded as an empty log.
    pub const NOT_A_LOG_HLGZIP: &str = "exampleLogs/not-a-log/2025-07-18_0221pm_Log1120.hlgzip";
    pub const NOT_A_LOG_MSQ: &str = "exampleLogs/not-a-log/BaseSpeeduinoMegaSquirt.msq";
    pub const NOT_A_LOG_MJLJ: &str = "exampleLogs/not-a-log/BaseMegaJolt.mjlj";
    pub const NOT_A_LOG_DTA_MAP: &str = "exampleLogs/not-a-log/BadWolfTurbo.map";
    pub const NOT_A_LOG_MAXXECU: &str =
        "exampleLogs/not-a-log/MaxxECUBaseMini_excerpt.MaxxECU-save";

    // ECUMaster example files
    pub const ECUMASTER_STANDARD: &str = "exampleLogs/ecumaster/2025_1218_1903.csv";
    pub const ECUMASTER_LARGE: &str = "exampleLogs/ecumaster/Largest.csv";

    // Speeduino example files
    pub const SPEEDUINO_MLG: &str = "exampleLogs/speeduino/speeduino.mlg";

    // rusEFI example files (same parser as Speeduino)
    pub const RUSEFI_MLG: &str = "exampleLogs/rusefi/rusefilog.mlg";
    pub const RUSEFI_LOG1: &str = "exampleLogs/rusefi/Log1.mlg";

    // AiM example files
    pub const AIM_GENERIC: &str = "exampleLogs/aim/BMW_THill 5mi_Generic testing_a_1033.xrk";
    pub const AIM_RACE_1: &str = "exampleLogs/aim/BMW_THill 5mi_BY_Race_a_1441.xrk";
    pub const AIM_RACE_2: &str = "exampleLogs/aim/BMW_THill 5mi_BY_Race_a_1448.xrk";

    // Link ECU example files
    pub const LINK_SMALL: &str = "exampleLogs/link/ECU Log 2024-02-8 3;56;20 pm.llg5";
    pub const LINK_MEDIUM: &str = "exampleLogs/link/ECU Log 2024-03-14 2;04;31 pm.llg5";
    pub const LINK_LARGE: &str = "exampleLogs/link/ECU Log 2024-03-22 11;20;32 am.llg5";
    pub const LINK_STANDARD: &str = "exampleLogs/link/linklog.llg";

    // RomRaider example files
    // Note the directory's capital R: macOS resolves either casing, but
    // Linux CI is case-sensitive and a lowercase path silently skips every
    // guarded test that uses it.
    pub const ROMRAIDER_EUROPEAN: &str = "exampleLogs/RomRaider/romraiderlog_20251031_170713.csv";

    /// OBDLink (iOS) export from issue #80. Declares `Time (sec)`, unlike
    /// RomRaider's own `Time (msec)`, and carries a UTF-8 BOM plus a leading
    /// `# StartTime = ...` comment line.
    pub const OBDLINK_SECONDS: &str = "exampleLogs/obdlink/CSVLog_20260811_131143.csv";

    // Emerald ECU example files
    pub const EMERALD_IDLE_REV: &str = "exampleLogs/emerald/EM Log MG ZS Turbo idle and rev.lg1";
    pub const EMERALD_SHORT_DRIVE: &str = "exampleLogs/emerald/EM Log MG ZS Turbo short drive.lg1";
    pub const EMERALD_DIFF_CHANNELS: &str =
        "exampleLogs/emerald/EM Log MG ZS Turbo short drive back diff channels.lg1";

    // MHD Tuning example files
    pub const MHD_N55_PULL: &str = "exampleLogs/mhd/mhd-n55-pull.csv";

    /// RaceChrono CSV v3 session excerpt (user-contributed track session,
    /// trimmed to 100 pit-lane rows, 100 rows straddling the genuine
    /// fragment 0 -> 1 boundary where `elapsed_time` resets to zero, and
    /// 200 mid-session rows on lap 29, so the fixture covers blank-heavy
    /// records, fully-populated records, and the fragment reset).
    pub const RACECHRONO_V3_EXCERPT: &str =
        "exampleLogs/racechrono/session_massa_finalese_v3_excerpt.csv";

    /// TunerStudio MSL (legacy ASCII) excerpt from issue #86: a RealDash
    /// session logging a Speeduino over Bluetooth, trimmed to the first
    /// 2000 data rows so the fixture keeps the leading rows where the GPS
    /// has no fix yet and the `GPS Date`/`GPS Time` fields are blank.
    pub const MSL_REALDASH_EXCERPT: &str = "exampleLogs/msl/realdash_speeduino_excerpt.msl";

    // Torque Pro trackLog files
    pub const TORQUE_SYNTHETIC_TWO_SESSIONS: &str =
        "exampleLogs/torque/trackLog_synthetic_two_sessions.csv";

    // Tactrix OpenPort 2.0 standalone SD log (issue #132, MX-5 NC; first 600 rows)
    pub const TACTRIX_ISSUE_132: &str = "exampleLogs/tactrix/log0105_issue132_excerpt.csv";
    pub const TORQUE_HEADER_ONLY_ISSUE_97: &str =
        "exampleLogs/torque/trackLog_header_only_issue97.csv";

    // Woolich Racing Tuned example files
    pub const WOOLICH_STANDARD: &str = "exampleLogs/woolich/Woolich.csv";
}

/// Test data generators for synthetic tests
pub mod synthetic {
    use ultralog::parsers::types::Value;

    /// Create a simple data matrix with linear values
    pub fn linear_data(channels: usize, records: usize) -> Vec<Vec<Value>> {
        (0..records)
            .map(|r| {
                (0..channels)
                    .map(|c| Value::Float((r * channels + c) as f64))
                    .collect()
            })
            .collect()
    }

    /// Create a time array with uniform spacing
    pub fn uniform_times(count: usize, interval: f64) -> Vec<f64> {
        (0..count).map(|i| i as f64 * interval).collect()
    }

    /// Create a simple Haltech-style CSV header
    pub fn haltech_header() -> &'static str {
        "%DataLog%\nDataLogVersion : 1.1\n"
    }

    /// Create a simple RomRaider-style CSV header
    pub fn romraider_header(columns: &[&str]) -> String {
        format!("Time (msec),{}\n", columns.join(","))
    }

    /// Create an ECUMaster-style CSV header with semicolon delimiter
    pub fn ecumaster_header(columns: &[&str]) -> String {
        format!("TIME;{}\n", columns.join(";"))
    }
}

/// Assertion helpers for common test patterns
pub mod assertions {
    use ultralog::parsers::types::Log;

    /// Assert that a log has valid structure (channels, times, data all present and aligned)
    pub fn assert_valid_log_structure(log: &Log) {
        assert!(!log.channels.is_empty(), "Log should have channels");
        assert!(!log.times.is_empty(), "Log should have timestamps");
        assert!(log.record_count() > 0, "Log should have data records");

        assert_eq!(
            log.times.len(),
            log.record_count(),
            "Times and data should have same length"
        );

        let channel_count = log.channels.len();
        assert_eq!(log.columns.channel_count(), channel_count);
        assert_eq!(
            log.columns.dropped_values(),
            0,
            "rows wider than the channel list"
        );
        for c in 0..log.columns.channel_count() {
            assert_eq!(
                log.channel(c).map_or(0, <[f64]>::len),
                log.record_count(),
                "column {c} should have a value for every record"
            );
        }
    }

    /// Assert that all timestamps are monotonically increasing
    pub fn assert_monotonic_times(log: &Log) {
        let times = log.get_times_as_f64();
        for (i, window) in times.windows(2).enumerate() {
            assert!(
                window[1] >= window[0],
                "Timestamps at index {} should be monotonically increasing: {} >= {}",
                i,
                window[1],
                window[0]
            );
        }
    }

    /// Assert that all data values are finite (not NaN or Infinity)
    pub fn assert_finite_values(log: &Log) {
        for col_idx in 0..log.columns.channel_count() {
            for (row_idx, &f) in log.channel(col_idx).unwrap_or(&[]).iter().enumerate() {
                assert!(
                    f.is_finite(),
                    "Value at row {}, col {} should be finite, got {}",
                    row_idx,
                    col_idx,
                    f
                );
            }
        }
    }

    /// Assert that a log has at least the minimum expected records
    pub fn assert_minimum_records(log: &Log, min_records: usize) {
        assert!(
            log.record_count() >= min_records,
            "Expected at least {} records, got {}",
            min_records,
            log.record_count()
        );
    }

    /// Assert that a log has at least the minimum expected channels
    pub fn assert_minimum_channels(log: &Log, min_channels: usize) {
        assert!(
            log.channels.len() >= min_channels,
            "Expected at least {} channels, got {}",
            min_channels,
            log.channels.len()
        );
    }

    /// Assert that time range is valid (first timestamp non-negative, last >= first)
    pub fn assert_valid_time_range(log: &Log) {
        let times = log.get_times_as_f64();
        if !times.is_empty() {
            assert!(
                times[0] >= 0.0,
                "First timestamp should be non-negative, got {}",
                times[0]
            );
            let last = times.last().unwrap();
            assert!(
                *last >= times[0],
                "Last timestamp {} should be >= first timestamp {}",
                last,
                times[0]
            );
        }
    }
}

/// Float comparison helpers for testing
pub mod float_cmp {
    /// Check if two floats are approximately equal within a tolerance
    pub fn approx_eq(a: f64, b: f64, tolerance: f64) -> bool {
        (a - b).abs() < tolerance
    }

    /// Assert that two floats are approximately equal
    pub fn assert_approx_eq(a: f64, b: f64, tolerance: f64) {
        assert!(
            approx_eq(a, b, tolerance),
            "Values not approximately equal: {} vs {} (tolerance: {})",
            a,
            b,
            tolerance
        );
    }

    /// Default tolerance for float comparisons (0.0001)
    pub const DEFAULT_TOLERANCE: f64 = 0.0001;
}

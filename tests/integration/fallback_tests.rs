//! Generic fallback, wrong-file handling and the full detection path.
//!
//! These go through `UltraLogApp::load_file_sync`, the real loader: binary
//! sniffing, text normalization and the whole detection chain, ending in the
//! generic delimited-text fallback that replaced the old Haltech default.

#[path = "../common/mod.rs"]
mod common;

use common::assertions::*;
use common::example_files::*;
use std::path::PathBuf;
use ultralog::app::UltraLogApp;
use ultralog::parsers::generic::GenericMeta;
use ultralog::parsers::types::{EcuType, Meta};
use ultralog::state::{LoadResult, LoadedFile, TimeUnit};

fn load(path: &str) -> Result<LoadedFile, String> {
    match UltraLogApp::load_file_sync(PathBuf::from(path)) {
        LoadResult::Success(f) => Ok(*f),
        LoadResult::Error(e) => Err(e),
    }
}

/// Write `contents` to a fresh temp file with `name` and load it.
fn load_text(name: &str, contents: &str) -> Result<LoadedFile, String> {
    let dir = std::env::temp_dir().join(format!(
        "ultralog-fallback-{}-{}",
        std::process::id(),
        name.replace('.', "_")
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, contents).unwrap();
    let r = load(path.to_str().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
    r
}

fn generic_meta(file: &LoadedFile) -> &GenericMeta {
    match &file.log.meta {
        Meta::Generic(m) => m,
        _ => panic!("expected a generic log, got {:?}", file.ecu_type),
    }
}

// ============================================
// Every fixture resolves to the format it resolved to before the fallback
// ============================================

#[test]
fn test_fixtures_keep_their_detected_format() {
    let cases: &[(&str, EcuType)] = &[
        (HALTECH_SMALL, EcuType::Haltech),
        (HALTECH_2024_DYNO, EcuType::Haltech),
        (HALTECH_2026_LOG, EcuType::Haltech),
        (HALTECH_2026_PCLOG, EcuType::Haltech),
        (HALTECH_LOG1120, EcuType::Haltech),
        (ECUMASTER_STANDARD, EcuType::EcuMaster),
        (ROMRAIDER_EUROPEAN, EcuType::RomRaider),
        (
            "exampleLogs/obdlink/CSVLog_20260811_131143.csv",
            EcuType::RomRaider,
        ),
        (
            "exampleLogs/motorsportElectronics/ME442-V2B-PNP_2026_10_20_16_44_06.csv",
            EcuType::MotorsportElectronics,
        ),
        (
            "exampleLogs/dynamicEFI/20251006_0834_toWorkNewCap.csv",
            EcuType::DynamicEfi,
        ),
        (
            "exampleLogs/bluedriver/DataLog-Jan_16_2026_3-00-09-PM.csv",
            EcuType::BlueDriver,
        ),
        ("exampleLogs/locomotive/115292475.csv", EcuType::Locomotive),
        ("exampleLogs/woolich/Woolich.csv", EcuType::Woolich),
        ("exampleLogs/megasquirt/10.92.csv", EcuType::MegaSquirt),
        (
            "exampleLogs/HondaTuningStudio/10.9 (1).csv",
            EcuType::MegaSquirt,
        ),
        (
            "exampleLogs/msl/realdash_speeduino_excerpt.msl",
            EcuType::Msl,
        ),
        ("exampleLogs/mhd/mhd-n55-pull.csv", EcuType::Mhd),
        (
            "exampleLogs/racechrono/session_massa_finalese_v3_excerpt.csv",
            EcuType::RaceChrono,
        ),
        (
            "exampleLogs/torque/trackLog_synthetic_two_sessions.csv",
            EcuType::TorquePro,
        ),
        (TACTRIX_ISSUE_132, EcuType::Tactrix),
        (SPEEDUINO_MLG, EcuType::Speeduino),
        (LINK_STANDARD, EcuType::Link),
        (AIM_GENERIC, EcuType::Aim),
    ];
    for (path, expected) in cases {
        let file = load(path).unwrap_or_else(|e| panic!("{path} should load: {e}"));
        assert_eq!(file.ecu_type, *expected, "{path}");
    }
}

// ============================================
// Wrong files are refused, never loaded as empty logs
// ============================================

#[test]
fn test_tune_files_are_refused_with_a_named_format() {
    let cases = [
        (NOT_A_LOG_MSQ, "TunerStudio tune"),
        (NOT_A_LOG_MJLJ, "MegaJolt"),
        (NOT_A_LOG_DTA_MAP, "DTAfast"),
        (NOT_A_LOG_MAXXECU, "MaxxECU tune"),
    ];
    for (path, expected) in cases {
        let err = match load(path) {
            Err(e) => e,
            Ok(f) => panic!(
                "{path} loaded as {:?} with {} channels",
                f.ecu_type,
                f.log.channels.len()
            ),
        };
        assert!(err.contains(expected), "{path}: {err}");
        assert!(err.contains("not a log"), "{path}: {err}");
    }
}

#[test]
fn test_hlgzip_is_refused_with_export_instructions() {
    let err = load(NOT_A_LOG_HLGZIP).err().expect(".hlgzip must not load");
    assert!(err.contains(".hlgzip"), "{err}");
    assert!(err.contains("export it as CSV"), "{err}");
}

#[test]
fn test_unsupported_binary_logs_are_refused() {
    // Native ECUMaster logs (no parser): these fell through to the Haltech default
    // and loaded as empty Haltech logs before the generic fallback.
    for path in [
        "exampleLogs/ecumaster/220kpa.emublog",
        "exampleLogs/ecumaster/20250414_0857_06.emuprolog.gz",
    ] {
        let err = load(path)
            .err()
            .unwrap_or_else(|| panic!("{path} must not load"));
        assert!(err.contains("does not recognise"), "{path}: {err}");
    }
}

// ============================================
// The generic fallback itself
// ============================================

#[test]
fn test_generic_fallback_loads_unknown_semicolon_log() {
    // Not claimed by any named parser: semicolon, a preamble, no `TIME;` first column
    let csv = "Exported by SomeLogger 2.1\n\
               Timestamp [ms];RPM;MAP [kPa];Loop\n\
               0;900;35;OPEN\n\
               100;950;36;OPEN\n\
               200;;38;CLOSED\n\
               300;1200;40;CLOSED\n";
    let file = load_text("unknown.csv", csv).expect("should load through the fallback");
    assert_eq!(file.ecu_type, EcuType::Generic);
    assert_valid_log_structure(&file.log);
    assert_monotonic_times(&file.log);
    assert_eq!(file.log.times, vec![0.0, 0.1, 0.2, 0.3]);
    assert_eq!(
        file.log.channels.len(),
        2,
        "Loop holds only text and is dropped"
    );
    assert_eq!(file.log.channels[1].unit(), "kPa");
    // The blank RPM carries the last value
    assert_eq!(file.log.value(2, 0).unwrap(), 950.0);

    let meta = generic_meta(&file);
    assert_eq!(meta.time_column, "Timestamp");
    assert!(!meta.time_unit_assumed);
    assert_eq!(meta.preamble.len(), 1);
}

#[test]
fn test_generic_fallback_without_time_column_errors_clearly() {
    let err = load_text("notime.csv", "Load;Advance\n10;20\n10;18\n10;24\n")
        .err()
        .expect("must not load");
    assert!(err.contains("no time column"), "{err}");
}

#[test]
fn test_plain_text_is_refused() {
    let err = load_text(
        "notes.txt",
        "Remember to check the plugs.\nAnd the timing.\n",
    )
    .err()
    .expect("must not load");
    assert!(err.contains("does not recognise"), "{err}");
}

// ============================================
// The assumed time unit is recorded for the UI
// ============================================

#[test]
fn test_assumed_time_unit_is_recorded() {
    // Generic fallback, unit named nowhere: seconds assumed
    let file = load_text("generic_bare.csv", "Zeit;Drehzahl\n0;900\n1;950\n").unwrap();
    assert_eq!(file.ecu_type, EcuType::Generic);
    assert_eq!(file.assumed_time_unit, Some(TimeUnit::Seconds));

    // Generic fallback with the unit in the header: nothing assumed
    let file = load_text("generic_ms.csv", "Zeit [ms];Drehzahl\n0;900\n100;950\n").unwrap();
    assert_eq!(file.assumed_time_unit, None);

    // RomRaider catch-all, bare `Time`: milliseconds assumed
    let file = load_text("bare_time.csv", "Time,RPM\n0,900\n100,950\n").unwrap();
    assert_eq!(file.ecu_type, EcuType::RomRaider);
    assert_eq!(file.assumed_time_unit, Some(TimeUnit::Milliseconds));

    // A real RomRaider export names msec
    let file = load(ROMRAIDER_EUROPEAN).unwrap();
    assert_eq!(file.assumed_time_unit, None);
}

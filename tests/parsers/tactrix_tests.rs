//! Tactrix OpenPort 2.0 standalone log tests (issue #132)
//!
//! The fixture is the first 600 rows of the issue #132 reporter's `log0105.csv`
//! (an MX-5 NC), loaded through the real loader so detection order is covered.

#[path = "../common/mod.rs"]
mod common;

use common::example_files::*;
use common::read_example_file;
use std::path::PathBuf;
use ultralog::app::UltraLogApp;
use ultralog::parsers::types::{EcuType, Meta};
use ultralog::parsers::{
    BlueDriver, DynamicEfi, EcuMaster, Locomotive, MegaSquirt, MotorsportElectronics, Msl,
    RaceChrono, RomRaider, Tactrix, Torque, Woolich,
};
use ultralog::state::LoadResult;

#[test]
fn test_tactrix_fixture_is_claimed_by_tactrix_only() {
    let contents = read_example_file(TACTRIX_ISSUE_132);
    assert!(Tactrix::detect(&contents));
    assert!(!RaceChrono::detect(&contents));
    assert!(!Torque::detect(&contents));
    assert!(!MegaSquirt::detect(&contents));
    assert!(!Msl::detect(&contents));
    assert!(!EcuMaster::detect(&contents));
    assert!(!BlueDriver::detect(&contents));
    assert!(!MotorsportElectronics::detect(&contents));
    assert!(!RomRaider::detect(&contents));
    assert!(!Locomotive::detect(&contents));
    assert!(!DynamicEfi::detect(&contents));
    assert!(!Woolich::detect(&contents));
}

#[test]
fn test_tactrix_issue_132_log_reads_its_time_column() {
    let file = match UltraLogApp::load_file_sync(PathBuf::from(TACTRIX_ISSUE_132)) {
        LoadResult::Success(f) => *f,
        LoadResult::Error(e) => panic!("should load: {e}"),
    };
    assert_eq!(file.ecu_type, EcuType::Tactrix);
    // The file states seconds; nothing is assumed, so the user gets no warning
    assert_eq!(file.assumed_time_unit, None);

    // 600 rows at the logger's 0.15 s step, rebased from 60.300 s to 0
    let times = &file.log.times;
    assert_eq!(times.len(), 600);
    assert_eq!(times[0], 0.0);
    assert_eq!(times[1], 0.15);
    assert_eq!(*times.last().unwrap(), 89.85);
    assert!(times.windows(2).all(|w| w[1] > w[0]));

    let names: Vec<String> = file.log.channels.iter().map(|c| c.name()).collect();
    assert_eq!(names.len(), 22);
    assert!(!names.iter().any(|n| n == "sample" || n == "time"));
    assert_eq!(names[0], "RPM");
    assert_eq!(names.last().unwrap(), "HIDET_SW");

    let unit = |name: &str| {
        let idx = names.iter().position(|n| n == name).unwrap();
        file.log.channels[idx].unit().to_string()
    };
    assert_eq!(unit("RPM"), "rpm");
    assert_eq!(unit("ECT"), "°C");
    assert_eq!(unit("MAP"), "kPa");
    assert_eq!(unit("VSS"), "km/h");
    assert_eq!(unit("LAMBDA_ACT"), "λ");
    assert_eq!(unit("BARO"), "kPa");
    assert_eq!(unit("FUELSYS"), "");

    // Row 10 (time 61.800) is the first with engine speed
    let rpm = file.log.get_channel_data(0);
    assert_eq!(rpm[9], 0.0);
    assert_eq!(rpm[10], 262.75);

    let Meta::Tactrix(meta) = &file.log.meta else {
        panic!("expected Tactrix meta");
    };
    assert_eq!(meta.start_time_s, 60.3);
    assert_eq!(meta.skipped_rows, 0);
}

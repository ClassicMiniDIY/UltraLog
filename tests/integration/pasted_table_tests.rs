//! A fuel table pasted with absolute-kPa breakpoints against a real Haltech log, whose
//! `Manifold Pressure` UltraLog shows as gauge kPa (`x/10 - 101.3`). Without the unit map most of
//! the log would bin against the wrong rows (design `docs/plans/2026-12-12-fuel-correction.md`).

use std::path::PathBuf;
use ultralog::analysis::tables::AxisSpec;
use ultralog::analysis::tables::paste::{AxisUnitMap, fraction_outside, parse_table};
use ultralog::app::UltraLogApp;
use ultralog::state::LoadResult;

const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

#[test]
fn absolute_kpa_table_on_a_haltech_gauge_map_log() {
    let LoadResult::Success(file) = UltraLogApp::load_file_sync(PathBuf::from(HALTECH)) else {
        panic!("fixture did not load");
    };
    let idx = file
        .log
        .channels
        .iter()
        .position(|c| c.name() == "Manifold Pressure")
        .expect("Manifold Pressure channel");
    let map = file.log.get_channel_data(idx);

    // A 4 x 6 NSP-style table: RPM across, absolute kPa down.
    let table = "kPa\\RPM\t1000\t2000\t3000\t4000\n\
                 30\t20\t22\t24\t26\n\
                 60\t30\t32\t34\t36\n\
                 100\t40\t42\t44\t46\n\
                 150\t50\t52\t54\t56\n\
                 200\t60\t62\t64\t66\n\
                 250\t70\t72\t74\t76\n";
    let grid = parse_table(table).unwrap();

    let suggested = AxisUnitMap::suggest(grid.y_breakpoints(), &map);
    assert_eq!(suggested, Some(AxisUnitMap::KpaAbsToGauge));

    let raw = AxisSpec::from_breakpoints("MAP", "kPa", grid.y_breakpoints()).unwrap();
    let mapped: Vec<f64> = grid
        .y_breakpoints()
        .iter()
        .map(|&v| AxisUnitMap::KpaAbsToGauge.apply(v))
        .collect();
    let mapped = AxisSpec::from_breakpoints("MAP", "kPa", &mapped).unwrap();
    let before = fraction_outside(&raw, &map);
    let after = fraction_outside(&mapped, &map);
    assert!(before > 0.3, "unmapped axis should look wrong: {before}");
    assert!(after < 0.05, "mapped axis should cover the log: {after}");
}

//! Laps on a start/finish line in the GPS fixtures (`docs/plans/2026-12-16-lap-delta-and-sectors.md`).
//! No fixture has a real track session (the AiM parser does not read GPS); these pin what the
//! synthetic GPS logs give.

use ultralog::app::UltraLogApp;
use ultralog::lap_timing::{LapKind, Track, auto_gate, laps};
use ultralog::laps::{GpsCoordSpec, sanitize_gps_track};
use ultralog::state::{LoadResult, LoadedFile};

fn load(path: &str) -> LoadedFile {
    let LoadResult::Success(file) =
        UltraLogApp::load_file_sync(format!("exampleLogs/{path}").into())
    else {
        panic!("{path} does not load");
    };
    *file
}

fn track(file: &LoadedFile) -> Option<Track> {
    let names: Vec<String> = file
        .log
        .channels
        .iter()
        .map(|c| c.name().to_lowercase())
        .collect();
    let lat = names.iter().position(|n| n.contains("latitude"))?;
    let lon = names.iter().position(|n| n.contains("longitude"))?;
    let mut la = file.log.channel(lat)?.to_vec();
    let mut lo = file.log.channel(lon)?.to_vec();
    GpsCoordSpec::detect(&la, &lo).normalize_in_place(&mut la, &mut lo);
    sanitize_gps_track(&mut la, &mut lo, &file.log.times);
    let segments = file.log.columns.recordings();
    Track::new(&la, &lo, &file.log.times, &segments, None)
}

#[test]
fn the_mlg_gps_loop_gives_18_equal_laps_on_the_automatic_line() {
    let file = load("megasquirt/2026-04-12_12.49.36_gps.mlg");
    let track = track(&file).expect("GPS");
    let gate = auto_gate(&track).expect("a line");
    let table = laps(&track, &gate, &[]);
    let full: Vec<_> = table.full_laps().collect();
    // The log starts just past where the line goes, so 18 full laps fit in it, not 19
    assert_eq!(full.len(), 18);
    // The generator drives 35 s laps with ±0.5 m of noise per record: the circle gate gave
    // 34.93 / 35.07 s, the line gives each lap within 0.05 s
    for lap in &full {
        assert!((lap.time_s - 35.0).abs() < 0.05, "{}", lap.time_s);
    }
    assert_eq!(table.laps.first().unwrap().kind, LapKind::Out);
    assert_eq!(table.laps.last().unwrap().kind, LapKind::In);
}

#[test]
fn the_torque_restart_is_never_crossed() {
    let file = load("torque/trackLog_synthetic_two_sessions.csv");
    let track = track(&file).expect("GPS");
    assert_eq!(track.runs.len(), 2, "the 30 s restart cuts the log");
    if let Some(gate) = auto_gate(&track) {
        for lap in laps(&track, &gate, &[]).full_laps() {
            let run = &track.runs[lap.run];
            assert!(lap.start_t >= run[0].t && lap.end_t <= run[run.len() - 1].t);
        }
    }
}

#[test]
fn the_racechrono_pit_lane_excerpt_has_no_line() {
    let file = load("racechrono/session_massa_finalese_v3_excerpt.csv");
    let track = track(&file).expect("GPS");
    assert!(auto_gate(&track).is_none());
}

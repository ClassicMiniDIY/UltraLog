//! The frequency view on real logs (`docs/plans/2026-12-16-frequency-view.md`).

use ultralog::analysis::spectrum::{Refusal, check_range, spectrum};
use ultralog::app::UltraLogApp;
use ultralog::state::{LoadResult, LoadedFile};

fn load(path: &str) -> LoadedFile {
    let LoadResult::Success(file) =
        UltraLogApp::load_file_sync(format!("exampleLogs/{path}").into())
    else {
        panic!("{path} does not load");
    };
    *file
}

fn channel(file: &LoadedFile, name: &str) -> usize {
    file.log
        .channels
        .iter()
        .position(|c| c.name() == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

#[test]
fn a_range_across_a_haltech_log_join_is_refused_and_one_side_is_not() {
    let file = load("haltech/2024-04-16_0525pm_Logs162to222_excerpt.csv");
    let times = &file.log.times;
    let recordings = file.log.columns.recordings();
    assert!(recordings.len() >= 2, "the excerpt crosses Log : lines");
    let rpm = channel(&file, "RPM");
    let join = recordings[1].start;
    let refused = check_range(
        times,
        &recordings,
        file.log.columns.filled(),
        Some(rpm),
        0..times.len(),
    );
    assert!(
        matches!(refused, Err(Refusal::Join(_)) | Err(Refusal::Gap(_))),
        "{refused:?}"
    );
    // The first recording alone
    let side = 0..join;
    assert_eq!(
        check_range(
            times,
            &recordings,
            file.log.columns.filled(),
            Some(rpm),
            side.clone()
        ),
        Ok(())
    );
    let values = file.log.channel(rpm).unwrap();
    let s = spectrum(&times[side.clone()], &values[side], |v| v).expect("a spectrum");
    println!(
        "Haltech RPM: {} points at {:.1} Hz, peaks {:?}, held above {:?}",
        s.points,
        1.0 / s.dt,
        s.peaks,
        s.held_above
    );
    assert!(s.points >= 64);
    assert!(s.amps.iter().all(|a| a.is_finite()));
}

#[test]
fn emerald_tied_timestamps_still_give_a_spectrum() {
    let file = load("emerald/EM Log MG ZS Turbo boost run.lg1");
    let times = &file.log.times;
    let rpm = file
        .log
        .channels
        .iter()
        .position(|c| c.name().to_lowercase().contains("rpm"))
        .expect("RPM");
    let values = file.log.channel(rpm).unwrap();
    let n = times.len().min(600);
    let s = spectrum(&times[..n], &values[..n], |v| v);
    assert!(s.is_ok(), "{:?}", s.err());
}

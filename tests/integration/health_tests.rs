//! The health report on real logs. The numbers were worked out apart from this code.

use ultralog::analysis::health::{Check, Finding, Kind, Reason, Report, run};
use ultralog::analysis::tables::channel_map::ChannelRole;
use ultralog::app::UltraLogApp;
use ultralog::state::{LoadResult, LoadedFile};

fn load(path: &str) -> Box<LoadedFile> {
    match UltraLogApp::load_file_sync(format!("exampleLogs/{path}").into()) {
        LoadResult::Success(file) => file,
        LoadResult::Error(e) => panic!("{path}: {e}"),
    }
}

fn report(file: &LoadedFile) -> Report {
    run(
        file,
        &Default::default(),
        &Default::default(),
        &Default::default(),
    )
}

/// The places, total seconds and start time of the first places of a finding.
fn summary(file: &LoadedFile, r: &Report, kind: Kind) -> (usize, f64, Vec<f64>) {
    let f: &Finding = r
        .findings
        .iter()
        .find(|f| f.kind == kind)
        .unwrap_or_else(|| panic!("no {kind:?}: {:?}", r.findings));
    let starts = f.places.iter().map(|p| file.log.times[p.first]);
    (f.places.len(), f.total_s, starts.collect())
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.1
}

fn checks(r: &Report) -> Vec<Kind> {
    let found = r.findings.iter().map(|f| f.kind);
    found.filter(|k| !k.is_note()).collect()
}

#[test]
fn haltech_multi_log() {
    let file = load("haltech/2025-03-06_0937pm_Logs658to874.csv");
    let columns = &file.log.columns;
    let recordings = columns.recordings();
    assert_eq!(recordings.len(), 217);
    assert_eq!((recordings[0].start, recordings[1].start), (0, 13930));
    let wideband = file
        .log
        .channels
        .iter()
        .position(|c| c.name() == "Wideband O2 1");
    let filled: Vec<_> = columns
        .filled()
        .iter()
        .filter(|f| Some(f.channel) == wideband)
        .collect();
    assert_eq!(filled.len(), 86);

    let r = report(&file);
    let (n, total, starts) = summary(&file, &r, Kind::LeanOfTarget);
    assert_eq!(n, 31);
    assert!(near(total, 28.9), "{total}");
    for (a, b) in starts.iter().zip([522.0, 747.5, 823.2, 1110.6]) {
        assert!(near(*a, b), "{a} {b}");
    }
    let (_, total, starts) = summary(&file, &r, Kind::FuelPressureLow);
    assert!((total - 542.0).abs() < 1.0, "{total}");
    assert!(near(starts[0], 3194.8));
    let (n, _, starts) = summary(&file, &r, Kind::LampOn);
    assert_eq!(n, 3);
    for (a, b) in starts.iter().zip([945.9, 2272.6, 2468.8]) {
        assert!(near(*a, b), "{a} {b}");
    }
    let (n, _, starts) = summary(&file, &r, Kind::NoReadingAtStart);
    assert_eq!(n, 6);
    assert!(near(starts[0], 471.9));
    // The coolant jumps at the joins, and the trigger errors come at 0 RPM
    assert_eq!(
        checks(&r),
        [Kind::LeanOfTarget, Kind::FuelPressureLow, Kind::LampOn]
    );
    assert!(r.not_run.is_empty(), "{:?}", r.not_run);
}

#[test]
fn speeduino_drive_is_lean_under_load() {
    let file = load("megasquirt/2026-04-12_12.49.36.mlg");
    let r = report(&file);
    let (n, total, starts) = summary(&file, &r, Kind::LeanOfTarget);
    assert_eq!(n, 27);
    assert!(near(total, 51.1) && near(starts[0], 281.5));
    assert_eq!(checks(&r), [Kind::LeanOfTarget]);
}

#[test]
fn trigger_errors_while_cranking() {
    for (path, errors) in [("rusefi/Log1.mlg", 53.0), ("speeduino/speeduino.mlg", 87.0)] {
        let file = load(path);
        let r = report(&file);
        assert_eq!(checks(&r), [Kind::TriggerErrorsCranking], "{path}");
        assert_eq!(r.findings[0].worst, errors, "{path}");
    }
}

#[test]
fn mhd_knock_on_one_cylinder_and_a_still_lambda() {
    let file = load("mhd/mhd-n55-pull.csv");
    let r = report(&file);
    assert_eq!(checks(&r), [Kind::KnockRetard]);
    assert_eq!(r.findings[0].channel.as_deref(), Some("Cyl2 Timing Cor"));
    let still = r.findings.iter().find(|f| f.kind == Kind::LambdaStill);
    assert_eq!(
        still.and_then(|f| f.channel.as_deref()),
        Some("Lambda bank 1")
    );
}

#[test]
fn false_ones_of_the_draft_stay_away() {
    for path in [
        "rusefi/rusefilog.mlg",
        "dynamicEFI/20251006_0834_toWorkNewCap.csv",
        "emerald/EM Log MG ZS Turbo short drive.lg1",
        "woolich/Woolich.csv",
    ] {
        let r = report(&load(path));
        assert_eq!(checks(&r), [], "{path}");
    }
    let r = report(&load("emerald/EM Log MG ZS Turbo short drive.lg1"));
    let battery = r.not_run.iter().find(|(c, _)| *c == Check::Battery);
    assert!(matches!(battery, Some((_, Reason::Implausible(_)))));
    // `Fuel Lambda Mod` is a multiplier and `O2 Val` a voltage
    for path in [
        "ME221_2026_04_12_11_59_52.csv",
        "ME221_2025_12_22_13_13_40.csv",
    ] {
        let r = report(&load(&format!("motorsportElectronics/{path}")));
        assert!(r.findings.is_empty(), "{path}: {:?}", r.findings);
        let lambda = r.channels.get(&ChannelRole::Lambda).map(String::as_str);
        assert_eq!(lambda, Some("WBO2 Curr. AFR"), "{path}");
    }
}

#[test]
fn a_locomotive_has_no_injector_duty_and_no_gaps() {
    // `AIDCLV` goes to 984, and more than half of the records repeat the time before
    let r = report(&load("locomotive/115292475.csv"));
    assert!(r.findings.is_empty(), "{:?}", r.findings);
    let duty = r.not_run.iter().find(|(c, _)| *c == Check::Duty);
    assert!(matches!(duty, Some((_, Reason::Implausible(n))) if n == "AIDCLV"));
}

#[test]
fn engine_speed_without_a_signal_does_not_say_the_engine_stands() {
    let r = report(&load("aim/BMW_THill 5mi_BY_Race_a_1441.xrk"));
    assert_eq!(r.not_run.len(), Check::ALL.len());
    for (check, why) in &r.not_run {
        assert!(
            matches!(why, Reason::Constant(n) if n == "EngRPM"),
            "{check:?}: {why:?}"
        );
    }
}

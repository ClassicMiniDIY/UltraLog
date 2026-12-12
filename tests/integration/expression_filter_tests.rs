//! Expression filters (3.6.0) on real logs: the presets resolve and evaluate, and a filter on the
//! Fuel Correction run drops exactly the samples it is false for.

use std::path::PathBuf;
use ultralog::analysis::tables::fuel_correction::{FuelCorrectionGenerator, prefer_channels};
use ultralog::analysis::tables::{GeneratorContext, RejectReason, TableAnalyzer, suggest_mapping};
use ultralog::app::UltraLogApp;
use ultralog::expression::filter::{evaluate_filter, presets};
use ultralog::state::{LoadResult, LoadedFile};

const HALTECH: &str = "exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv";

fn load(path: &str) -> LoadedFile {
    match UltraLogApp::load_file_sync(PathBuf::from(path)) {
        LoadResult::Success(f) => *f,
        LoadResult::Error(e) => panic!("{path}: {e}"),
    }
}

#[test]
fn haltech_presets_resolve_and_evaluate() {
    let file = load(HALTECH);
    let list = presets(&file.log);
    let keys: Vec<_> = list.iter().map(|p| p.key).collect();
    assert_eq!(
        keys,
        [
            "preset_steady_throttle",
            "preset_no_fuel_cut",
            "preset_engine_warm",
            "preset_closed_loop",
            "preset_open_loop"
        ]
    );
    let n = file.log.times.len();
    for p in &list {
        let keep = evaluate_filter(&p.formula, &file.log).unwrap();
        let kept = keep.iter().filter(|k| **k).count();
        println!("{:<24} {:<48} keeps {kept} of {n}", p.key, p.formula);
        assert!(kept > 0 && kept < n, "{} must split the log", p.formula);
    }
    // Haltech coolant is Kelvin, so "warm" is written in K.
    let warm = list.iter().find(|p| p.key == "preset_engine_warm").unwrap();
    assert!(warm.formula.ends_with("> 343.15"), "{}", warm.formula);
    // Closed and open loop partition the log.
    let closed = evaluate_filter(&list[3].formula, &file.log).unwrap();
    let open = evaluate_filter(&list[4].formula, &file.log).unwrap();
    assert!(closed.iter().zip(&open).all(|(c, o)| c != o));
}

#[test]
fn speeduino_presets_resolve() {
    let file = load("exampleLogs/speeduino/speeduino.mlg");
    for p in presets(&file.log) {
        println!("{:<24} {}", p.key, p.formula);
        evaluate_filter(&p.formula, &file.log).unwrap();
    }
}

#[test]
fn a_closed_loop_filter_on_the_haltech_fuel_run() {
    let file = load(HALTECH);
    let generator = FuelCorrectionGenerator::default();
    let mut mapping = suggest_mapping(&file.log, &generator.roles(), None).mapping;
    prefer_channels(&file.log, &mut mapping);
    let axes = generator.default_axes(&file.log, &mapping);
    let run = |keep: Option<&[bool]>| {
        let ctx = GeneratorContext {
            keep,
            ..Default::default()
        };
        generator
            .analyze(&file.log, &file.name, &mapping, &axes, &ctx)
            .unwrap()
    };
    let (_, full) = run(None);
    let keep = evaluate_filter("\"O2 Control State\" == 0", &file.log).unwrap();
    let (events, report) = run(Some(&keep));
    let filtered = report.sample_rejects[&RejectReason::Filtered];
    println!(
        "closed loop only: {} filtered, {} of {} used before, {} after",
        filtered, full.samples_used, full.samples_running, report.samples_used
    );
    assert!(filtered > 0);
    assert!(report.samples_used <= full.samples_used);
    assert_eq!(report.samples_running, full.samples_running);
    // Every sample used is one the filter kept.
    for e in events.iter().filter(|e| e.accepted()) {
        let i = file.log.times.partition_point(|&t| t < e.time);
        assert!(keep[i.min(keep.len() - 1)], "event at {} s", e.time);
    }
}

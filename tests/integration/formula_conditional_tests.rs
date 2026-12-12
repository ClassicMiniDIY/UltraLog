//! Conditional formulas (3.6.0) on real logs: each formula's result must equal the same
//! condition computed directly in Rust over the loaded columns.

use std::path::PathBuf;
use ultralog::app::UltraLogApp;
use ultralog::expression::{
    build_channel_bindings, evaluate_all_records, extract_channel_references,
};
use ultralog::state::{LoadResult, LoadedFile};

fn load(path: &str) -> LoadedFile {
    match UltraLogApp::load_file_sync(PathBuf::from(path)) {
        LoadResult::Success(f) => *f,
        LoadResult::Error(e) => panic!("{path}: {e}"),
    }
}

fn column(file: &LoadedFile, name: &str) -> Vec<f64> {
    let i = file
        .log
        .channels
        .iter()
        .position(|c| c.name() == name)
        .unwrap_or_else(|| panic!("no channel {name}"));
    file.log.channel(i).unwrap().to_vec()
}

fn eval(file: &LoadedFile, formula: &str) -> Vec<f64> {
    let names: Vec<String> = file.log.channels.iter().map(|c| c.name()).collect();
    let refs = extract_channel_references(formula);
    let bindings = build_channel_bindings(&refs, &names).unwrap();
    evaluate_all_records(formula, &bindings, &file.log.columns, &file.log.times).unwrap()
}

#[test]
fn haltech_conditions_match_a_direct_computation() {
    let file = load("exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv");
    let rpm = column(&file, "RPM");
    let tps = column(&file, "Throttle Position");
    let clt = column(&file, "Coolant Temperature");
    let lambda = column(&file, "Wideband O2 1");
    let target = column(&file, "Target Lambda");

    let got = eval(
        &file,
        "RPM > 2500 && \"Throttle Position\" >= 20 || !(\"Coolant Temperature\" > 340)",
    );
    let want: Vec<f64> = (0..rpm.len())
        .map(|i| {
            f64::from(u8::from(
                (rpm[i] > 2500.0 && tps[i] >= 20.0) || clt[i] <= 340.0,
            ))
        })
        .collect();
    assert_eq!(got, want);
    let n = got.iter().filter(|v| **v == 1.0).count();
    println!("haltech: {n} of {} records true", got.len());
    assert!(n > 0 && n < got.len(), "the condition must split the log");

    let got = eval(
        &file,
        "if(\"Wideband O2 1\" != \"Target Lambda\", \"Wideband O2 1\" / \"Target Lambda\", 1)",
    );
    for i in 0..got.len() {
        let want = if lambda[i] != target[i] {
            lambda[i] / target[i]
        } else {
            1.0
        };
        let want = if want.is_finite() { want } else { 0.0 };
        assert_eq!(got[i], want, "record {i}");
    }

    // A time shift beside a comparison operator.
    let got = eval(&file, "RPM[-1]<RPM");
    for i in 1..got.len() {
        assert_eq!(
            got[i],
            f64::from(u8::from(rpm[i - 1] < rpm[i])),
            "record {i}"
        );
    }
}

#[test]
fn speeduino_conditions_match_a_direct_computation() {
    let file = load("exampleLogs/speeduino/speeduino.mlg");
    let afr = column(&file, "AFR");
    let clt = column(&file, "CLT");
    let got = eval(&file, "if(AFR >= 14.7 && !(CLT < 0), AFR - 14.7, -1)");
    for i in 0..got.len() {
        let want = if afr[i] >= 14.7 && clt[i] >= 0.0 {
            afr[i] - 14.7
        } else {
            -1.0
        };
        assert!(
            (got[i] - want).abs() < 1e-12,
            "record {i}: {} vs {want}",
            got[i]
        );
    }
}

//! The Fuel Correction generator on real logs: the channels it suggests, the trim it folds, what
//! its gates reject and the corrections it gives. Run with `--nocapture` to see the report.

use std::path::PathBuf;
use ultralog::analysis::tables::binning::Confidence;
use ultralog::analysis::tables::fuel_correction::{FuelCorrectionGenerator, measure};
use ultralog::analysis::tables::{
    ChannelRole, GeneratorContext, GeneratorKind, TableAccumulator, TableAnalyzer, suggest_mapping,
};
use ultralog::app::UltraLogApp;
use ultralog::state::LoadResult;

fn run_on(path: &str) -> (TableAccumulator, ultralog::analysis::tables::RunReport) {
    run_with(path, &[])
}

/// Run with the suggested mapping, then `overrides` (role, channel name) on top.
fn run_with(
    path: &str,
    overrides: &[(ChannelRole, &str)],
) -> (TableAccumulator, ultralog::analysis::tables::RunReport) {
    let LoadResult::Success(file) = UltraLogApp::load_file_sync(PathBuf::from(path)) else {
        panic!("{path} did not load");
    };
    let generator = FuelCorrectionGenerator::default();
    let suggestion = suggest_mapping(&file.log, &generator.roles(), None);
    let mut mapping = suggestion.mapping;
    ultralog::analysis::tables::fuel_correction::prefer_channels(&file.log, &mut mapping);
    for (role, name) in overrides {
        mapping.set(*role, Some((*name).to_string()));
    }
    eprintln!("== {path}");
    for spec in generator.roles() {
        eprintln!("  {:<28} {:?}", spec.role.label(), mapping.get(spec.role));
    }
    let axes = generator.default_axes(&file.log, &mapping);
    let (events, report) = generator
        .analyze(
            &file.log,
            &file.name,
            &mapping,
            &axes,
            &GeneratorContext::default(),
        )
        .expect("analysis runs");
    eprintln!("  {}", report.summary());
    if let Some(s) = report.sample_summary() {
        eprintln!("  {s}");
    }
    for w in &report.warnings {
        eprintln!("  note: {w}");
    }
    let mut acc = TableAccumulator::new(GeneratorKind::FuelCorrection, axes, generator.measures());
    acc.add_log(1, &file.name, events, report.clone());
    let grid = acc.grid(measure::CORRECTION);
    let trim = acc.grid(measure::TRIM);
    for r in (0..grid.rows()).rev() {
        let mut line = format!("  {:>7.1} |", grid.y_axis.label_value(r));
        for c in 0..grid.cols() {
            let cell = grid.cell(r, c).unwrap();
            line.push_str(&if cell.is_empty() {
                "        .".to_string()
            } else {
                let tier = match cell.confidence {
                    Confidence::High => 'H',
                    Confidence::Medium => 'M',
                    _ => 'l',
                };
                format!(
                    " {:+5.1}{tier}{:<2}",
                    cell.median,
                    (trim.cell(r, c).unwrap().median.round() as i64).clamp(-9, 9)
                )
            });
        }
        eprintln!("{line}");
    }
    let header: String = (0..grid.cols())
        .map(|c| format!(" {:>8.0}", grid.x_axis.label_value(c)))
        .collect();
    eprintln!("          |{header}");
    (acc, report)
}

/// The 224k-row multi-log: Haltech closed loop with a STFT.
#[test]
fn haltech_multi_log() {
    let (acc, report) = run_on("exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv");
    assert!(report.accepted > 20, "{}", report.summary());
    let grid = acc.grid(measure::CORRECTION);
    for r in 0..grid.rows() {
        for c in 0..grid.cols() {
            let cell = grid.cell(r, c).unwrap();
            if matches!(cell.confidence, Confidence::Medium | Confidence::High) {
                assert!(cell.median.abs() < 30.0, "({r},{c}) {}", cell.median);
            }
        }
    }
    // Haltech's STFT adds fuel when positive; in this log it is pegged at -10 % in rich cells,
    // which once fooled a spread-only sign test into the other convention.
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("positive adds fuel") && w.contains("follows the lambda")),
        "{:?}",
        report.warnings
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("read as a percent")),
        "the Haltech STFT is a percentage: {:?}",
        report.warnings
    );
}

#[test]
fn haltech_short_log() {
    let (_, report) = run_on("exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv");
    assert!(report.samples_running > 0);
}

/// The Speeduino fixture is a bench log: RPM never leaves 0, so the suggestion leaves RPM
/// unmapped (plausibility veto) and, mapped by hand, no sample counts as running.
#[test]
fn speeduino_mlg() {
    let (_, report) = run_with(
        "exampleLogs/speeduino/speeduino.mlg",
        &[
            (ChannelRole::Rpm, "RPM"),
            (ChannelRole::Lambda, "Lambda"),
            (ChannelRole::LambdaTarget, "Lambda Target"),
        ],
    );
    assert_eq!(report.accepted, 0);
}

/// The rusEFI fixtures have no wideband (`Lambda` reads 0), so every running sample is
/// refused as invalid lambda, and the total correction is not folded.
#[test]
fn rusefi_mlg() {
    let (_, report) = run_with(
        "exampleLogs/rusefi/rusefilog.mlg",
        &[
            (ChannelRole::Lambda, "Lambda"),
            (ChannelRole::LambdaTarget, "Fuel: target lambda"),
        ],
    );
    assert!(report.samples_running > 0);
    assert_eq!(report.accepted, 0);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("total correction"))
    );
}

#[test]
fn mapping_on_haltech() {
    let LoadResult::Success(file) = UltraLogApp::load_file_sync(PathBuf::from(
        "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv",
    )) else {
        panic!("fixture did not load");
    };
    let m = suggest_mapping(&file.log, &FuelCorrectionGenerator::default().roles(), None).mapping;
    assert_eq!(m.get(ChannelRole::Lambda), Some("Wideband O2 1"));
    assert_eq!(m.get(ChannelRole::LambdaTarget), Some("Target Lambda"));
    assert_eq!(
        m.get(ChannelRole::ClosedLoopState),
        Some("O2 Control Bank 1 Short Term Fuel Trim")
    );
    // Haltech logs only an ignition long-term trim; it must not be folded as fuel.
    assert_eq!(m.get(ChannelRole::LongTermTrim), None);
}

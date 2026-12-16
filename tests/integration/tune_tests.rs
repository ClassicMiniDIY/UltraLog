//! Tunes in real logs (`docs/plans/2026-12-16-open-a-tune-file.md`): the tune TunerStudio writes
//! into an MLG, its tables as pasted grids, and Fuel Correction binned on them.

use ultralog::analysis::tables::channel_map::{LoadKind, suggest_mapping};
use ultralog::analysis::tables::fuel_correction::{self as fc, PastedLayout};
use ultralog::analysis::tables::paste::parse_table;
use ultralog::analysis::tables::{GeneratorContext, GeneratorKind};
use ultralog::app::UltraLogApp;
use ultralog::state::{LoadResult, LoadedFile};
use ultralog::tune::{TableKind, TableLoad, TuneSource};

fn load(path: &str) -> LoadedFile {
    let LoadResult::Success(file) =
        UltraLogApp::load_file_sync(format!("exampleLogs/{path}").into())
    else {
        panic!("{path} does not load");
    };
    *file
}

#[test]
fn mlg_logs_carry_their_tune() {
    for (path, sig) in [
        ("megasquirt/2026-04-12_12.49.36.mlg", "speeduino 202501"),
        ("megasquirt/2026-04-12_12.49.36_gps.mlg", "speeduino 202501"),
        (
            "rusefi/Log1.mlg",
            "rusEFI master.2024.07.04.uaefi.1448555430",
        ),
    ] {
        let f = load(path);
        let tune = f.tune().unwrap_or_else(|| panic!("{path} has no tune"));
        assert_eq!(tune.source, TuneSource::Log);
        assert_eq!(tune.signature, sig, "{path}");
    }
    assert!(load("speeduino/speeduino.mlg").tune().is_none());
    // A CSV log has none either
    assert!(load("megasquirt/10.92.csv").tune().is_none());
}

#[test]
fn a_tune_table_is_the_same_as_the_table_pasted() {
    let f = load("megasquirt/2026-04-12_12.49.36.mlg");
    let tune = f.tune().unwrap();
    let ve = tune
        .tables()
        .into_iter()
        .find(|t| t.kind == TableKind::Fuel)
        .unwrap();
    let from_tune = tune.grid(&ve).unwrap();
    let pasted = parse_table(&tune.table_text(&ve).unwrap()).unwrap();
    assert_eq!(from_tune.ascending_grid(), pasted.ascending_grid());
    assert_eq!(from_tune.x_breakpoints(), pasted.x_breakpoints());
    assert_eq!(from_tune.y_breakpoints(), pasted.y_breakpoints());
    assert_eq!(from_tune.tune_table.as_deref(), Some("veTable 16×16 %"));

    // Values only, highest load first, as TunerStudio pastes: no axis cells
    let values = from_tune.render_values(|_, _, v| v);
    let lines: Vec<&str> = values.lines().collect();
    assert_eq!(lines.len(), 16);
    assert!(
        lines.iter().all(|l| l.split('\t').count() == 16),
        "{values}"
    );
    let (_, rows) = from_tune.size();
    let top: Vec<f64> = lines[0].split('\t').map(|v| v.parse().unwrap()).collect();
    let highest: Vec<f64> = (0..16).map(|x| from_tune.value(x, rows - 1)).collect();
    assert_eq!(top, highest);
}

#[test]
fn fuel_correction_bins_on_the_tune_table() {
    let f = load("megasquirt/2026-04-12_12.49.36.mlg");
    let tune = f.tune().unwrap();
    let ve = &tune.tables()[0];
    assert_eq!(ve.load, TableLoad::Map);
    let grid = tune.grid(ve).unwrap();
    let axes = fc::pasted_axes(&grid, LoadKind::Map, PastedLayout::default()).unwrap();
    assert_eq!((axes.0.bins(), axes.1.bins()), (16, 16));
    let g = GeneratorKind::FuelCorrection.create();
    let mapping = suggest_mapping(&f.log, &g.roles(), None).mapping;
    // The run either bins or refuses with a reason; it never panics on tune axes
    let _ = g.analyze(
        &f.log,
        &f.name,
        &mapping,
        &axes,
        &GeneratorContext::default(),
    );
}

#[test]
fn the_ignition_table_of_a_tps_tune_is_over_tps() {
    let f = load("megasquirt/2026-04-12_12.49.36.mlg");
    let ign = f
        .tune()
        .unwrap()
        .tables()
        .into_iter()
        .find(|t| t.kind == TableKind::Ignition)
        .unwrap();
    assert_eq!(ign.load, TableLoad::Tps);
}

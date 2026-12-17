//! Knock Map on real logs (`docs/plans/2026-12-16-knock-map.md`). Only three example logs hold
//! knock that changes: the DynamicEFI log (a counter that jumps while the engine stalls), the
//! MHD pull (per-cylinder timing corrections) and none of the Haltech logs.

use ultralog::analysis::tables::channel_map::{ChannelRole, suggest_mapping};
use ultralog::analysis::tables::{
    GeneratorContext, GeneratorKind, RejectReason, TableAccumulator, TableEvent,
};
use ultralog::app::UltraLogApp;
use ultralog::state::LoadResult;

fn run(path: &str) -> (Vec<TableEvent>, TableAccumulator, Vec<String>) {
    let LoadResult::Success(file) =
        UltraLogApp::load_file_sync(format!("exampleLogs/{path}").into())
    else {
        panic!("{path} does not load");
    };
    let g = GeneratorKind::KnockMap.create();
    let mapping = suggest_mapping(&file.log, &g.roles(), None).mapping;
    let axes = g.default_axes(&file.log, &mapping);
    let (mut events, report) = g
        .analyze(
            &file.log,
            path,
            &mapping,
            &axes,
            &GeneratorContext::default(),
        )
        .unwrap();
    for e in &mut events {
        e.log_id = 1;
    }
    let warnings = report.warnings.clone();
    let mut acc = TableAccumulator::new(GeneratorKind::KnockMap, axes, g.measures());
    acc.add_log(1, path, events.clone(), report);
    (events, acc, warnings)
}

#[test]
fn the_counter_that_jumps_at_a_stall_gives_no_knock() {
    let (events, acc, _) = run("dynamicEFI/20251006_0834_toWorkNewCap.csv");
    assert_eq!(events.len(), 4);
    assert!(
        events
            .iter()
            .all(|e| e.reject == Some(RejectReason::NotRunning))
    );
    let total: f64 = events.iter().map(|e| e.values[0]).sum();
    assert_eq!(total, 2502.0, "the whole count is at the stall");
    assert_eq!(acc.accepted_count(), 0);
}

#[test]
fn per_cylinder_corrections_are_read_together() {
    let path = "mhd/mhd-n55-pull.csv";
    let LoadResult::Success(file) =
        UltraLogApp::load_file_sync(format!("exampleLogs/{path}").into())
    else {
        panic!();
    };
    let g = GeneratorKind::KnockMap.create();
    let mapping = suggest_mapping(&file.log, &g.roles(), None).mapping;
    // The suggestion is cylinder 1, which never moves; cylinders 2-6 hold the knock
    assert_eq!(
        mapping.get(ChannelRole::KnockRetard),
        Some("Cyl1 Timing Cor")
    );

    let (events, acc, _) = run(path);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].reject, None);
    // Cylinder 2's -3.3° is the worst
    assert_eq!(events[0].values, vec![1.0, 3.3]);
    let worst = acc.grid(1);
    let filled: Vec<f64> = worst
        .cells
        .iter()
        .flatten()
        .filter(|c| !c.is_empty())
        .map(|c| c.median)
        .collect();
    assert_eq!(filled, [3.3]);
}

#[test]
fn a_haltech_log_without_knock_has_an_empty_map() {
    let (events, _, warnings) = run("haltech/2025-03-06_0937pm_Logs658to874.csv");
    assert!(events.is_empty());
    assert_eq!(warnings.len(), 1, "the correction channel never changes");
}

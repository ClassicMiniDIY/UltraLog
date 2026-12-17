//! Starter views on real logs (docs/plans/2026-12-16-starter-views.md): the views each log is
//! offered and their channels, one log per format. The wrong choices the first draft made
//! (a calibration resistance as lambda, a throttle target as the lambda target, a still sensor)
//! must stay away.

use std::collections::{BTreeMap, HashMap};

use ultralog::app::UltraLogApp;
use ultralog::starter_views::find_views;
use ultralog::state::LoadResult;

fn views(path: &str) -> Vec<String> {
    let LoadResult::Success(file) =
        UltraLogApp::load_file_sync(format!("exampleLogs/{path}").into())
    else {
        panic!("{path} does not load");
    };
    find_views(&file.log, &HashMap::new(), &BTreeMap::new())
        .iter()
        .map(|v| {
            let plots: Vec<String> = v
                .plots
                .iter()
                .map(|p| format!("{}[{}]", p.title, p.channels.join(", ")))
                .collect();
            format!("{:?}: {}", v.kind, plots.join(" "))
        })
        .collect()
}

#[test]
fn each_format_gets_the_views_it_has_channels_for() {
    let expected: &[(&str, &[&str])] = &[
        (
            "haltech/2025-03-06_0937pm_Logs658to874.csv",
            &[
                "Overview: engine[RPM, Vehicle Speed] throttle[Drive By Wire Accelerator Pedal Position] load[Manifold Pressure] mixture[Wideband O2 1, Target Lambda]",
                "Fuel: mixture[Wideband O2 1, Target Lambda] trims[O2 Control Bank 1 Short Term Fuel Trim] injectors[Injector 1 On Time, Injection Stage 1 Outputs Highest Duty Cycle] engine[RPM, Manifold Pressure]",
                "Boost: boost[Manifold Pressure, Boost Control Target Pressure (Corrected)] boost_output[Boost Control Output] engine[RPM, Drive By Wire Accelerator Pedal Position]",
                "Ignition: timing[Ignition Angle] engine[RPM, Manifold Pressure]",
                "Temperatures: temperatures[Coolant Temperature, Oil Temperature, Intake Air Temperature] pressures[Oil Pressure, Fuel Pressure] battery[Device Battery Voltage] engine[RPM]",
            ],
        ),
        ("haltech/PCLog_2026-05-11_1248pm_excerpt.csv", &[]),
        ("haltech/2026-05-11_1243pm_Log1386_excerpt.csv", &[]),
        (
            "megasquirt/2026-04-12_12.49.36.mlg",
            &[
                "Overview: engine[RPM] throttle[TPS] load[MAP] mixture[AFR, Lambda Target]",
                "Fuel: mixture[AFR, Lambda Target] injectors[PW, Duty Cycle] engine[RPM, MAP]",
                "Ignition: timing[Advance _Current] engine[RPM, MAP]",
                "Temperatures: temperatures[CLT, IAT] battery[Battery V] engine[RPM]",
            ],
        ),
        (
            "mhd/mhd-n55-pull.csv",
            &[
                "Overview: engine[RPM] throttle[Accel Ped. Pos.] mixture[Lambda bank 2]",
                "Fuel: mixture[Lambda bank 2] trims[STFT 2] engine[RPM]",
                "Boost: boost[Boost target] boost_output[WGDC After PID] engine[RPM, Accel Ped. Pos.]",
                "Ignition: knock[Cyl2 Timing Cor] engine[RPM]",
                "Temperatures: temperatures[Coolant, IAT] engine[RPM]",
            ],
        ),
        (
            "racechrono/session_massa_finalese_v3_excerpt.csv",
            &["Track: speed[speed (gps)] g[lateral_acc, longitudinal_acc] engine[rpm]"],
        ),
        (
            "aim/BMW_THill 5mi_BY_Race_a_1441.xrk",
            &["Track: driver[BrakePedal] g[LateralAcc, InlineAcc]"],
        ),
        (
            "tactrix/log0105_issue132_excerpt.csv",
            &[
                "Overview: engine[RPM, VSS] throttle[TP] load[MAP] mixture[LAMBDA_ACT, LAMBDA_CMD]",
                "Fuel: mixture[LAMBDA_ACT, LAMBDA_CMD] engine[RPM, MAP]",
                "Temperatures: temperatures[ECT, IAT] engine[RPM]",
            ],
        ),
        (
            "motorsportElectronics/ME442-V2B-PNP_2026_10_20_16_44_06.csv",
            &[
                "Overview: engine[RPM] load[MAP] mixture[Lambda Ext. AFR]",
                "Fuel: mixture[Lambda Ext. AFR] engine[RPM, MAP]",
                "Boost: boost[MAP] engine[RPM]",
                "Temperatures: temperatures[Coolant Temp.] engine[RPM]",
            ],
        ),
        (
            "motorsportElectronics/ME221_2025_12_22_13_13_40.csv",
            &[
                "Overview: engine[RPM] load[MAP] mixture[WBO2 Curr. AFR]",
                "Fuel: mixture[WBO2 Curr. AFR] injectors[Base PW, Injector duty] engine[RPM, MAP]",
            ],
        ),
        (
            "obdlink/CSVLog_20260811_131143.csv",
            &[
                "Fuel: mixture[O2 sensor lambda wide range (current probe)] engine[Engine RPM]",
                "Ignition: timing[Ignition timing advance for #1 cylinder] knock[Knocking Retard] engine[Engine RPM]",
            ],
        ),
        ("ecumaster/Largest.csv", &[]),
        (
            "link/ECU Log 2024-02-8 3;56;20 pm.llg5",
            &[
                "Overview: engine[Engine Speed] throttle[TPS (Main)] load[MAP]",
                "Ignition: timing[Ignition Angle] engine[Engine Speed, MAP]",
                "Temperatures: temperatures[ECT, IAT] battery[Batt Voltage] engine[Engine Speed]",
            ],
        ),
        (
            "emerald/EM Log MG ZS Turbo boost run.lg1",
            &[
                "Overview: engine[RPM] throttle[TPS] load[MAP] mixture[AFR]",
                "Fuel: mixture[AFR] injectors[Inj Duration] engine[RPM, MAP]",
                "Boost: boost[MAP] engine[RPM, TPS]",
                "Ignition: timing[Ignition Advance] engine[RPM, MAP]",
            ],
        ),
        (
            "rusefi/rusefilog.mlg",
            &[
                "Overview: engine[RPM, Vehicle Speed] throttle[Throttle pedal position] load[MAP]",
                "Boost: boost[MAP] boost_output[Boost: Output] engine[RPM, Throttle pedal position]",
                "Ignition: timing[Timing: ignition] engine[RPM, MAP]",
                "Temperatures: temperatures[CLT, IAT] battery[VBatt] engine[RPM]",
            ],
        ),
        (
            "msl/realdash_speeduino_excerpt.msl",
            &[
                "Overview: engine[RPM, GPS Speed (KM/H)] throttle[TPS] load[MAP] mixture[AFR]",
                "Fuel: mixture[AFR] injectors[PW] engine[RPM, MAP]",
                "Ignition: timing[SPK: Spark Advance] engine[RPM, MAP]",
                "Temperatures: temperatures[CLT, MAT] battery[Batt V] engine[RPM]",
            ],
        ),
        (
            "torque/trackLog_synthetic_two_sessions.csv",
            &[
                "Overview: engine[Engine RPM, GPS Speed] throttle[Throttle Position(Manifold)]",
                "Ignition: timing[Timing Advance] engine[Engine RPM]",
                "Temperatures: temperatures[Engine Coolant Temperature, Intake Air Temperature] engine[Engine RPM]",
                "Track: speed[GPS Speed] driver[Throttle Position(Manifold)] g[G(x), G(y)] engine[Engine RPM]",
            ],
        ),
    ];
    for (path, want) in expected {
        assert_eq!(views(path), *want, "{path}");
    }
}

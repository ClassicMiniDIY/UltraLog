//! Parse one log file and print what UltraLog makes of it.
//!
//! Detection and parsing go through `UltraLogApp::load_file_sync`, the same
//! path the app's loader thread uses, so this tool reports exactly the format
//! and channels the app would show. It sends no analytics: those fire in the
//! loader thread, not in `load_file_sync`.

use std::env;
use std::path::PathBuf;

use ultralog::app::UltraLogApp;
use ultralog::state::LoadResult;

fn main() {
    // Get file path from command line or use default
    let args: Vec<String> = env::args().collect();
    let path = if args.len() > 1 {
        &args[1]
    } else {
        "exampleLogs/haltech/2025-07-18_0215pm_Log1118.csv"
    };

    println!("Reading file: {}", path);
    let file = match UltraLogApp::load_file_sync(PathBuf::from(path)) {
        LoadResult::Success(file) => file,
        LoadResult::Error(e) => {
            eprintln!("Load error: {}", e);
            std::process::exit(1);
        }
    };
    let ecu_type = file.ecu_type;
    let log = &file.log;
    if let Some(unit) = file.assumed_time_unit {
        println!(
            "Note: the file names no time unit; time was read as {}",
            unit.label()
        );
    }

    println!("\n=== Parse Results ===");
    println!("ECU Type: {}", ecu_type.name());
    println!("Channels: {}", log.channels.len());
    println!("Data points: {}", log.record_count());
    println!(
        "Time range: {:.3} to {:.3} seconds",
        log.times.first().unwrap_or(&0.0),
        log.times.last().unwrap_or(&0.0)
    );

    println!("\n=== First 15 Channels (with units) ===");
    for (i, channel) in log.channels.iter().take(15).enumerate() {
        let unit = channel.unit();
        let unit_str = if unit.is_empty() {
            String::new()
        } else {
            format!(" [{}]", unit)
        };
        println!(
            "  {:2}. {} ({}){}",
            i + 1,
            channel.name(),
            channel.type_name(),
            unit_str
        );
    }

    if log.channels.len() > 15 {
        println!("  ... and {} more channels", log.channels.len() - 15);
    }

    println!("\n=== Sample Data (first 5 rows, first 8 channels) ===");
    // Print channel headers
    let header: Vec<String> = log
        .channels
        .iter()
        .take(8)
        .map(|c| {
            let name = c.name();
            let short_name = if name.len() > 12 { &name[..12] } else { &name };
            format!("{:>12}", short_name)
        })
        .collect();
    println!("  Time      | {}", header.join(" | "));
    println!("  ----------+-{}", ["-------------"; 8].join("-+-"));

    for (record, time) in log.times.iter().enumerate().take(5) {
        let values: Vec<String> = log
            .channels
            .iter()
            .enumerate()
            .take(8)
            .filter_map(|(i, c)| log.value(record, i).map(|v| (v, c)))
            .map(|(val, c)| {
                let unit = c.unit();
                if unit.is_empty() {
                    format!("{:>12.2}", val)
                } else {
                    format!("{:>9.2} {:<2}", val, unit)
                }
            })
            .collect();
        println!("  {:>8}s | {}", time, values.join(" | "));
    }

    // Show some key channels with values
    println!("\n=== Key Channel Values (first data point) ===");
    if log.record_count() > 0 {
        for (i, channel) in log.channels.iter().enumerate() {
            let name = channel.name().to_lowercase();
            // Show specific interesting channels
            if (name.contains("rpm")
                || name.contains("tps")
                || name.contains("throttle")
                || name.contains("map")
                || name.contains("manifold")
                || name.contains("battery")
                || name.contains("voltage")
                || name.contains("lambda")
                || name.contains("afr")
                || name.contains("oil")
                || name.contains("fuel")
                || name.contains("ignition")
                || name.contains("angle")
                || name.contains("speed")
                || name.contains("temp"))
                && let Some(value) = log.value(0, i)
            {
                let unit = channel.unit();
                println!("  {}: {:.2} {}", channel.name(), value, unit);
            }
        }
    }

    println!("\n=== Success! Parser working correctly ===");
}

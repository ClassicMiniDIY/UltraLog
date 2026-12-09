use std::env;
use std::fs;
use std::path::Path;

// Import from the library
use ultralog::parsers::{
    BlueDriver, EcuMaster, EcuType, Emerald, Generic, Haltech, Link, Locomotive, MegaSquirt, Mhd,
    Msl, Parseable, RaceChrono, Speeduino, Torque, Woolich, strip_leading_comment_lines,
};

use encoding_rs::{UTF_16BE, UTF_16LE};

fn main() {
    // Get file path from command line or use default
    let args: Vec<String> = env::args().collect();
    let path = if args.len() > 1 {
        &args[1]
    } else {
        "exampleLogs/haltech/2025-07-18_0215pm_Log1118.csv"
    };

    println!("Reading file: {}", path);
    let binary_data = fs::read(path).expect("Failed to read file");
    println!("File size: {} bytes", binary_data.len());

    // Auto-detect file format - try binary formats first
    let (ecu_type, log) = if Speeduino::detect(&binary_data) {
        println!("\nDetected: Speeduino/rusEFI MLG format");
        println!("Parsing Speeduino/rusEFI log...");
        match Speeduino::parse_binary(&binary_data) {
            Ok(log) => (EcuType::Speeduino, log),
            Err(e) => {
                eprintln!("Parse error: {}", e);
                std::process::exit(1);
            }
        }
    } else if Link::detect(&binary_data) {
        println!("\nDetected: Link ECU LLG format");
        println!("Parsing Link ECU log...");
        match Link::parse_binary(&binary_data) {
            Ok(log) => (EcuType::Link, log),
            Err(e) => {
                eprintln!("Parse error: {}", e);
                std::process::exit(1);
            }
        }
    } else if Emerald::is_emerald_path(Path::new(path)) && Emerald::detect(&binary_data) {
        println!("\nDetected: Emerald ECU LG1/LG2 format");
        println!("Parsing Emerald ECU log...");
        match Emerald::parse_file(Path::new(path)) {
            Ok(log) => (EcuType::Emerald, log),
            Err(e) => {
                eprintln!("Parse error: {}", e);
                std::process::exit(1);
            }
        }
    } else {
        // Try text-based formats with proper encoding detection
        let contents = if binary_data.len() >= 2 {
            if binary_data[0] == 0xFF && binary_data[1] == 0xFE {
                // UTF-16 LE BOM detected
                let (decoded, _, _) = UTF_16LE.decode(&binary_data);
                decoded.into_owned()
            } else if binary_data[0] == 0xFE && binary_data[1] == 0xFF {
                // UTF-16 BE BOM detected
                let (decoded, _, _) = UTF_16BE.decode(&binary_data);
                decoded.into_owned()
            } else {
                // No UTF-16 BOM, try UTF-8
                match std::str::from_utf8(&binary_data) {
                    Ok(c) => c.to_string(),
                    Err(_) => String::from_utf8_lossy(&binary_data).to_string(),
                }
            }
        } else {
            // File too small
            match std::str::from_utf8(&binary_data) {
                Ok(c) => c.to_string(),
                Err(_) => String::from_utf8_lossy(&binary_data).to_string(),
            }
        };

        // Mirror the normalization the app does before format detection:
        // strip a UTF-8 BOM, then drop any leading '#' comment block. MHD is
        // the exception — its fingerprint lives in that comment block, so it
        // keeps the raw text.
        let contents = contents.trim_start_matches('\u{FEFF}').to_string();
        let is_mhd = Mhd::detect(&contents);
        let contents = if is_mhd {
            contents
        } else {
            strip_leading_comment_lines(&contents).to_string()
        };

        if is_mhd {
            println!("\nDetected: MHD Tuning format");
            println!("Parsing MHD Tuning log...");
            let parser = Mhd;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::Mhd, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else if RaceChrono::detect(&contents) {
            println!("\nDetected: RaceChrono CSV format");
            println!("Parsing RaceChrono session export...");
            let parser = RaceChrono;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::RaceChrono, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else if Torque::detect(&contents) {
            println!("\nDetected: Torque Pro trackLog format");
            println!("Parsing Torque Pro log...");
            let parser = Torque;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::TorquePro, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else if MegaSquirt::detect(&contents) {
            println!("\nDetected: MegaSquirt format");
            println!("Parsing MegaSquirt log...");
            let parser = MegaSquirt;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::MegaSquirt, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else if EcuMaster::detect(&contents) {
            println!("\nDetected: ECUMaster format");
            println!("Parsing ECUMaster log...");
            let parser = EcuMaster;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::EcuMaster, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else if Msl::detect(&contents) {
            println!("\nDetected: TunerStudio MSL format");
            println!("Parsing MSL log...");
            let parser = Msl;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::Msl, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else if BlueDriver::detect(&contents) {
            println!("\nDetected: BlueDriver OBD-II format");
            println!("Parsing BlueDriver log...");
            let parser = BlueDriver;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::BlueDriver, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else if Locomotive::detect(&contents) {
            println!("\nDetected: Locomotive format");
            println!("Parsing Locomotive log...");
            let parser = Locomotive;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::Locomotive, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else if Woolich::detect(&contents) {
            println!("\nDetected: Woolich Racing Tuned format");
            println!("Parsing Woolich log...");
            let parser = Woolich;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::Woolich, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else if Haltech::detect(&contents) {
            println!("\nDetected: Haltech format");
            println!("Parsing Haltech log...");
            let parser = Haltech;
            match parser.parse(&contents) {
                Ok(log) => (EcuType::Haltech, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        } else {
            println!("\nNo named format matched: trying generic delimited text...");
            match Generic.parse(&contents) {
                Ok(log) => (EcuType::Generic, log),
                Err(e) => {
                    eprintln!("Parse error: {}", e);
                    std::process::exit(1);
                }
            }
        }
    };

    println!("\n=== Parse Results ===");
    println!("ECU Type: {}", ecu_type.name());
    println!("Channels: {}", log.channels.len());
    println!("Data points: {}", log.data.len());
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

    for (time, row) in log.times.iter().zip(log.data.iter()).take(5) {
        let values: Vec<String> = row
            .iter()
            .zip(log.channels.iter())
            .take(8)
            .map(|(v, c)| {
                let val = v.as_f64();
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
    if let Some(first_row) = log.data.first() {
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
                && let Some(value) = first_row.get(i)
            {
                let unit = channel.unit();
                println!("  {}: {:.2} {}", channel.name(), value.as_f64(), unit);
            }
        }
    }

    println!("\n=== Success! Parser working correctly ===");
}

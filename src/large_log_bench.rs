//! Frame-time harness for very large logs (research option 1, P0).
//!
//! Generates a wide CSV in the system temp directory (never in the repo), loads
//! it through `UltraLogApp::load_file_sync`, selects channels and times headless
//! frames of the three per-frame views that touch whole columns: the
//! selected-channel cards, the chart and the histogram. Ignored by default:
//!
//! ```bash
//! cargo test --release --lib large_log_bench -- --ignored --nocapture
//! ```
//!
//! `ULTRALOG_BENCH_ROWS` (default 830,000) and `ULTRALOG_BENCH_CHANNELS`
//! (default 100) size the file; the defaults are about 500 MB, the size the
//! 2026-12-10 large-log research used. `ULTRALOG_BENCH_FRAMES` (default 20)
//! sets the timed frames per view.

use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::app::UltraLogApp;
use crate::state::{ActiveTool, LoadResult, Tab};

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Write `rows` x `channels` of smooth, distinct data at 100 Hz. Returns the path.
fn generate_csv(rows: usize, channels: usize) -> PathBuf {
    let path = std::env::temp_dir().join(format!("ultralog_bench_{rows}x{channels}.csv"));
    if path.exists() {
        return path;
    }
    let tmp = path.with_extension("csv.part");
    let mut w = BufWriter::with_capacity(1 << 20, std::fs::File::create(&tmp).unwrap());
    write!(w, "Time (s)").unwrap();
    for c in 0..channels {
        write!(w, ",Channel {c:03}").unwrap();
    }
    writeln!(w).unwrap();
    for r in 0..rows {
        let t = r as f64 * 0.01;
        write!(w, "{t:.2}").unwrap();
        for c in 0..channels {
            let v = 1000.0 * ((t * 0.05 * (c + 1) as f64).sin() + 1.0) + c as f64;
            write!(w, ",{v:.2}").unwrap();
        }
        writeln!(w).unwrap();
    }
    w.flush().unwrap();
    drop(w);
    std::fs::rename(&tmp, &path).unwrap();
    path
}

/// Run `frames` headless frames of `view` and return the per-frame times.
fn time_frames(
    ctx: &egui::Context,
    app: &mut UltraLogApp,
    frames: usize,
    mut view: impl FnMut(&mut UltraLogApp, &mut egui::Ui),
) -> Vec<Duration> {
    let mut times = Vec::with_capacity(frames);
    for _ in 0..frames {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 1000.0),
            )),
            ..Default::default()
        };
        let start = Instant::now();
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| view(app, ui));
        });
        times.push(start.elapsed());
        out.textures_delta.clear();
    }
    times
}

fn report(label: &str, first: Duration, mut steady: Vec<Duration>) {
    steady.sort();
    let median = steady[steady.len() / 2];
    let max = *steady.last().unwrap();
    eprintln!(
        "{label:<18} first {:>9.2} ms   median {:>8.3} ms   max {:>8.3} ms",
        first.as_secs_f64() * 1e3,
        median.as_secs_f64() * 1e3,
        max.as_secs_f64() * 1e3,
    );
}

#[test]
#[ignore = "benchmark: generates and loads a ~500 MB CSV; run explicitly with --ignored"]
fn bench_large_log_frames() {
    let rows = env_usize("ULTRALOG_BENCH_ROWS", 830_000);
    let channels = env_usize("ULTRALOG_BENCH_CHANNELS", 100);
    let frames = env_usize("ULTRALOG_BENCH_FRAMES", 20).max(1);

    let t0 = Instant::now();
    let path = generate_csv(rows, channels);
    let size_mb = std::fs::metadata(&path).unwrap().len() as f64 / 1e6;
    eprintln!(
        "file {} ({size_mb:.0} MB) ready in {:.1} s",
        path.display(),
        t0.elapsed().as_secs_f64()
    );

    let t0 = Instant::now();
    let file = match UltraLogApp::load_file_sync(path) {
        LoadResult::Success(f) => f,
        LoadResult::Error(e) => panic!("load failed: {e}"),
    };
    eprintln!(
        "loaded {} records x {} channels ({:?}) in {:.1} s",
        file.log.times.len(),
        file.log.channels.len(),
        file.ecu_type,
        t0.elapsed().as_secs_f64()
    );

    let mut app = UltraLogApp::default();
    let range = (
        *file.log.times.first().unwrap(),
        *file.log.times.last().unwrap(),
    );
    app.files.push(*file);
    let mut tab = Tab::new(0, "bench.csv".to_string());
    tab.time_range = Some(range);
    tab.cursor_time = Some(range.0);
    tab.cursor_record = Some(0);
    app.tabs.push(tab);
    app.active_tab = Some(0);
    app.update_time_range();
    for c in 0..8.min(channels) {
        app.add_channel(0, c * channels.max(8) / 8);
    }
    {
        let cfg = &mut app.tabs[0].histogram_state.config;
        cfg.x_channel = Some(0);
        cfg.y_channel = Some(1.min(channels - 1));
        cfg.z_channel = Some(2.min(channels - 1));
        cfg.mode = crate::state::HistogramMode::AverageZ;
    }

    let ctx = egui::Context::default();
    app.sync_fonts(&ctx);
    app.sync_theme(&ctx);
    eprintln!("8 channels selected, {frames} timed frames per view");

    let mut first = time_frames(&ctx, &mut app, 1, |app, ui| {
        app.render_selected_channels(ui)
    });
    let steady = time_frames(&ctx, &mut app, frames, |app, ui| {
        app.render_selected_channels(ui)
    });
    report("channel cards", first.remove(0), steady);

    app.active_tool = ActiveTool::LogViewer;
    let mut first = time_frames(&ctx, &mut app, 1, |app, ui| app.render_chart(ui));
    let steady = time_frames(&ctx, &mut app, frames, |app, ui| app.render_chart(ui));
    report("chart", first.remove(0), steady);

    app.active_tool = ActiveTool::Histogram;
    let mut first = time_frames(&ctx, &mut app, 1, |app, ui| app.render_histogram_view(ui));
    let steady = time_frames(&ctx, &mut app, frames, |app, ui| {
        app.render_histogram_view(ui)
    });
    report("histogram", first.remove(0), steady);
}

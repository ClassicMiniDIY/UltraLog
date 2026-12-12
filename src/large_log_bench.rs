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
//! sets the timed frames per view. `ULTRALOG_BENCH_FORMAT=haltech` writes a
//! Haltech NSP export of the same size instead of the generic `Time,...` CSV,
//! to measure the chunked parallel Haltech parse. `ULTRALOG_BENCH_FILE=<path>`
//! loads an existing log instead of generating one (the binary formats).

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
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

/// Heap accounting for the lib test binary: live bytes and their high-water
/// mark. The OS figures below are not enough on their own: macOS compresses
/// idle pages (smooth bench data compresses well, so the physical footprint
/// understates the store), and RSS counts the parse-time mmap of the file.
struct CountingAlloc;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let now = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            if new_size >= layout.size() {
                let now = LIVE.fetch_add(new_size - layout.size(), Ordering::Relaxed) + new_size
                    - layout.size();
                PEAK.fetch_max(now, Ordering::Relaxed);
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        p
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

/// Restart the heap high-water mark from the current live bytes.
fn reset_heap_peak() {
    PEAK.store(LIVE.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// OS memory in MB: (resident now, max resident). Max resident counts mapped
/// file pages, so during a load it includes the mmap of the file.
fn os_memory_mb() -> Option<(f64, f64)> {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
        }
        // rusage_info_v4: a 16-byte uuid, then u64 fields; index 6 after the
        // uuid is ri_resident_size.
        let mut buf = [0u64; 2 + 64];
        let rc = unsafe { proc_pid_rusage(std::process::id() as i32, 4, buf.as_mut_ptr()) };
        if rc != 0 {
            return None;
        }
        let mut ru = std::mem::MaybeUninit::<[i64; 32]>::zeroed();
        unsafe extern "C" {
            fn getrusage(who: i32, usage: *mut [i64; 32]) -> i32;
        }
        // struct rusage: two timevals (4 x i64 on macOS), then ru_maxrss in bytes.
        let maxrss = if unsafe { getrusage(0, ru.as_mut_ptr()) } == 0 {
            let ru = unsafe { ru.assume_init() };
            ru[4] as f64
        } else {
            0.0
        };
        Some((buf[2 + 6] as f64 / 1e6, maxrss / 1e6))
    }
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let field = |name: &str| -> Option<f64> {
            let line = status.lines().find(|l| l.starts_with(name))?;
            let kb: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
            Some(kb / 1e3)
        };
        Some((field("VmRSS:")?, field("VmHWM:")?))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

fn report_memory(label: &str) {
    let mb = |v: usize| v as f64 / 1e6;
    let heap = format!(
        "heap {:>7.0} MB (peak {:>7.0})",
        mb(LIVE.load(Ordering::Relaxed)),
        mb(PEAK.load(Ordering::Relaxed))
    );
    match os_memory_mb() {
        Some((rss, max)) => {
            eprintln!("memory {label:<20} {heap}   rss {rss:>7.0} MB (max {max:>7.0})")
        }
        None => eprintln!("memory {label:<20} {heap}"),
    }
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

/// Write `rows` x `channels` as a Haltech NSP export at 100 Hz (raw integer
/// values, a mix of channel types so the conversions run). Returns the path.
fn generate_haltech(rows: usize, channels: usize) -> PathBuf {
    const TYPES: [&str; 4] = ["Raw", "Percentage", "Pressure", "Lambda"];
    let path = std::env::temp_dir().join(format!("ultralog_bench_haltech_{rows}x{channels}.csv"));
    if path.exists() {
        return path;
    }
    let tmp = path.with_extension("csv.part");
    let mut w = BufWriter::with_capacity(1 << 20, std::fs::File::create(&tmp).unwrap());
    writeln!(w, "%DataLog%\nDataLogVersion : 1.1\nSoftware : Haltech NSP").unwrap();
    for c in 0..channels {
        let ty = TYPES[c % TYPES.len()];
        writeln!(w, "Channel : Channel {c:03}\nID : {c}\nType : {ty}").unwrap();
        writeln!(w, "DisplayMaxMin : 32000,-32000").unwrap();
    }
    writeln!(w, "Log : 20251212 10:00:00").unwrap();
    for r in 0..rows {
        let ms = 36_000_000 + r as u64 * 10;
        let (h, m, sec, milli) = (
            ms / 3_600_000 % 24,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000,
        );
        write!(w, "{h:02}:{m:02}:{sec:02}.{milli:03}").unwrap();
        let t = r as f64 * 0.01;
        for c in 0..channels {
            let v = (1000.0 * ((t * 0.05 * (c + 1) as f64).sin() + 1.0)) as i64 + c as i64;
            write!(w, ",{v}").unwrap();
        }
        writeln!(w).unwrap();
    }
    w.flush().unwrap();
    drop(w);
    std::fs::rename(&tmp, &path).unwrap();
    path
}

#[test]
#[ignore = "benchmark: generates and loads a ~500 MB CSV; run explicitly with --ignored"]
fn bench_large_log_frames() {
    let rows = env_usize("ULTRALOG_BENCH_ROWS", 830_000);
    let channels = env_usize("ULTRALOG_BENCH_CHANNELS", 100);
    let frames = env_usize("ULTRALOG_BENCH_FRAMES", 20).max(1);

    let t0 = Instant::now();
    let path = match std::env::var("ULTRALOG_BENCH_FILE") {
        Ok(file) => PathBuf::from(file),
        Err(_) => match std::env::var("ULTRALOG_BENCH_FORMAT").as_deref() {
            Ok("haltech") => generate_haltech(rows, channels),
            _ => generate_csv(rows, channels),
        },
    };
    let size_mb = std::fs::metadata(&path).unwrap().len() as f64 / 1e6;
    eprintln!(
        "file {} ({size_mb:.0} MB) ready in {:.1} s",
        path.display(),
        t0.elapsed().as_secs_f64()
    );

    reset_heap_peak();
    report_memory("before load");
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

    report_memory("after load");
    reset_heap_peak();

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
    report_memory("after channel cards");

    app.active_tool = ActiveTool::LogViewer;
    let mut first = time_frames(&ctx, &mut app, 1, |app, ui| app.render_chart(ui));
    let steady = time_frames(&ctx, &mut app, frames, |app, ui| app.render_chart(ui));
    report("chart", first.remove(0), steady);
    report_memory("after chart");

    app.active_tool = ActiveTool::Histogram;
    let mut first = time_frames(&ctx, &mut app, 1, |app, ui| app.render_histogram_view(ui));
    let steady = time_frames(&ctx, &mut app, frames, |app, ui| {
        app.render_histogram_view(ui)
    });
    report("histogram", first.remove(0), steady);
    report_memory("after all views");
}

//! Core application state types and constants.
//!
//! This module contains the fundamental data structures used throughout
//! the application, including loaded files, selected channels, and color palettes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::analysis::tables::GeneratorKind;
use crate::colormap::Colormap;
use crate::laps::{GpsCoordSpec, LapInfo};
use crate::parsers::{Channel, EcuType, Log};
use crate::ui::theme::Tokens;
use eframe::egui::Color32;

// ============================================================================
// Constants
// ============================================================================

/// Maximum number of channels that can be selected simultaneously (in single-plot mode)
pub const MAX_CHANNELS: usize = 10;

/// Maximum number of channels per plot area in stacked mode
pub const MAX_CHANNELS_PER_PLOT: usize = 10;
/// The most plot areas a tab holds in stacked mode.
pub const MAX_PLOT_AREAS: usize = 10;

/// Maximum total channels across all plots in stacked mode (6 plots × 10 channels)
pub const MAX_TOTAL_CHANNELS: usize = 60;

/// Minimum height for a plot area in pixels (stacked mode)
pub const MIN_PLOT_HEIGHT: f32 = 100.0;

/// Height of plot area header (title, controls) in pixels (stacked mode)
pub const PLOT_AREA_HEADER_HEIGHT: f32 = 35.0;

/// Height of resize handle between plots in pixels (stacked mode)
pub const PLOT_RESIZE_HANDLE_HEIGHT: f32 = 8.0;

/// Maximum points to render in chart (for performance via LTTB downsampling)
pub const MAX_CHART_POINTS: usize = 2000;

/// Supported log file extensions (used in file dialogs)
pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "csv", "log", "txt", "msl", "mlg", "llg", "llg5", "xrk", "drk", "lg1", "lg2",
];

// ============================================================================
// Core Types
// ============================================================================

/// The lowest colour slot that no selected channel uses. Slots are unbounded: past the palette
/// `theme::series` repeats the colours with a dashed, then dotted stroke, so a stacked view with
/// many channels never puts two identical lines on screen.
pub fn next_color_index(selected: &[SelectedChannel]) -> usize {
    let used: std::collections::HashSet<usize> = selected.iter().map(|c| c.color_index).collect();
    (0..).find(|i| !used.contains(i)).unwrap_or(0)
}

/// Source of [`LoadedFile::load_id`] nonces.
static NEXT_LOAD_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A time unit the app may have to guess for a log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeUnit {
    Seconds,
    Milliseconds,
}

impl TimeUnit {
    /// The other unit, for the switch.
    pub fn other(self) -> Self {
        match self {
            TimeUnit::Seconds => TimeUnit::Milliseconds,
            TimeUnit::Milliseconds => TimeUnit::Seconds,
        }
    }

    /// Short label: `s` or `ms`.
    pub fn label(self) -> &'static str {
        match self {
            TimeUnit::Seconds => "s",
            TimeUnit::Milliseconds => "ms",
        }
    }

    /// The time unit a parser assumed because the file named none, if any.
    /// The generic fallback assumes seconds; the RomRaider catch-all assumes
    /// milliseconds for a bare `Time` header (issues #80 and #95).
    pub fn assumed_by(meta: &crate::parsers::types::Meta) -> Option<Self> {
        use crate::parsers::types::Meta;
        match meta {
            Meta::Generic(m) if m.time_unit_assumed => Some(TimeUnit::Seconds),
            Meta::RomRaider(m) if m.time_unit_assumed => Some(TimeUnit::Milliseconds),
            _ => None,
        }
    }
}

/// Represents a loaded log file with its parsed data
#[derive(Clone)]
pub struct LoadedFile {
    /// Path to the original file
    pub path: PathBuf,
    /// Display name for the file
    pub name: String,
    /// Type of ECU that generated this log
    pub ecu_type: EcuType,
    /// Parsed log data
    pub log: Log,
    /// Cached flag for each channel: true if channel has non-zero data
    /// Computed once on load for UI performance
    pub channels_with_data: Vec<bool>,
    /// Per-load nonce, unique for the lifetime of the process. Session
    /// state that must survive tabs closing (the table generators'
    /// accumulated events) keys on this rather than on the file index,
    /// which shifts when an earlier file is removed, or on the bare file
    /// name, which every rusEFI install shares (`Log1.mlg`).
    pub load_id: u64,
    /// The time unit `log.times` was read in when the file named none, so the
    /// user can be told and can switch it (`UltraLogApp::set_assumed_time_unit`).
    /// `None` when the file stated its unit. Changes when the user switches.
    pub assumed_time_unit: Option<TimeUnit>,
    /// Identifies the log by content (`markers::content_id`), so its saved markers are found
    /// again after a rename. `None` for a log that was not read from disk.
    pub content_id: Option<String>,
    /// The health report; `None` until the checks have run.
    pub health: Option<crate::analysis::health::Report>,
    /// A tune the user opened for this log (`.msq`). Used instead of the tune in the log.
    pub opened_tune: Option<std::sync::Arc<crate::tune::Tune>>,
}

impl LoadedFile {
    /// The tune for this log: one the user opened, else the one in the log (tune design T1).
    pub fn tune(&self) -> Option<&std::sync::Arc<crate::tune::Tune>> {
        self.opened_tune.as_ref().or(match &self.log.meta {
            crate::parsers::types::Meta::Speeduino(m) => m.tune.as_ref(),
            _ => None,
        })
    }

    /// Create a new LoadedFile, computing channel data flags
    pub fn new(path: PathBuf, name: String, ecu_type: EcuType, log: Log) -> Self {
        // Pre-compute which channels have data (any non-zero values). Runs on
        // the loader thread and borrows each column, so nothing is copied.
        let channels_with_data: Vec<bool> = (0..log.channels.len())
            .map(|idx| {
                log.channel(idx)
                    .is_some_and(|data| data.iter().any(|&v| v.abs() > 0.0001))
            })
            .collect();
        let assumed_time_unit = TimeUnit::assumed_by(&log.meta);

        Self {
            path,
            name,
            ecu_type,
            assumed_time_unit,
            log,
            channels_with_data,
            content_id: None,
            health: None,
            opened_tune: None,
            load_id: NEXT_LOAD_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// Check if a channel has meaningful data (cached)
    #[inline]
    pub fn channel_has_data(&self, channel_index: usize) -> bool {
        self.channels_with_data
            .get(channel_index)
            .copied()
            .unwrap_or(false)
    }

    /// Borrow a regular channel's f64 data without copying. The log is stored
    /// column-major, so this is a direct borrow of `log.columns`.
    #[inline]
    pub fn get_channel_column(&self, channel_index: usize) -> Option<&[f64]> {
        self.log.channel(channel_index)
    }
}

/// A channel selected for visualization on the chart
#[derive(Clone)]
pub struct SelectedChannel {
    /// Index of the file this channel belongs to
    pub file_index: usize,
    /// Index of the channel within the file
    pub channel_index: usize,
    /// The channel data itself
    pub channel: Channel,
    /// Index into the color palette for this channel's line
    pub color_index: usize,
}

/// Result from background file loading operation
pub enum LoadResult {
    Success(Box<LoadedFile>),
    Error(String),
}

/// Who asked for a load. Only a log the user opened gets the Overview starter view: MCP
/// callers set their own view, and a compared log joins another tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadOrigin {
    Gui,
    Mcp,
    Compare,
}

/// Current state of file loading
pub enum LoadingState {
    /// No loading in progress
    Idle,
    /// Loading a file (contains filename being loaded)
    Loading(String),
}

/// A file that did not load. It keeps a card at the top of the Files panel until it is
/// dismissed, retried or loaded (E2): a toast alone is gone before the reason is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedLoad {
    /// The file name, for the card's title.
    pub name: String,
    /// The loader's own message.
    pub reason: String,
    pub path: std::path::PathBuf,
}

impl FailedLoad {
    /// Where *Report issue* goes. The address holds nothing about the file: the user decides
    /// what to put in the report.
    pub const REPORT_URL: &'static str = "https://github.com/ClassicMiniDIY/UltraLog/issues/new";

    /// The text *Copy details* puts on the clipboard, ready to paste into a report.
    pub fn details(&self) -> String {
        format!(
            "UltraLog {}\nFile: {}\nReason: {}",
            env!("CARGO_PKG_VERSION"),
            self.name,
            self.reason
        )
    }
}

/// Type of toast notification (determines color)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastType {
    /// Informational message (blue)
    #[default]
    Info,
    /// Success message (green)
    Success,
    /// Warning message (amber)
    Warning,
    /// Error message (red)
    Error,
}

impl ToastType {
    /// The status colour of this toast type (border and, from Phase 4, its icon).
    pub fn accent(&self, t: &Tokens) -> Color32 {
        match self {
            ToastType::Info => t.info,
            ToastType::Success => t.success,
            ToastType::Warning => t.warning,
            ToastType::Error => t.danger,
        }
    }

    /// The soft status fill behind the toast text. Info has no soft token of its own; it uses
    /// `cyan_soft`, the fill behind cyan (Night Drive's info colour).
    pub fn fill(&self, t: &Tokens) -> Color32 {
        match self {
            ToastType::Info => t.cyan_soft,
            ToastType::Success => t.success_soft,
            ToastType::Warning => t.warning_soft,
            ToastType::Error => t.danger_soft,
        }
    }
}

/// What the button on a toast does (E1). A toast with an action takes clicks inside its own
/// rectangle; one without is not interactable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToastAction {
    /// Restore the undo slot with this id. Dead once the slot is cleared or replaced, and
    /// `UltraLogApp::clear_undo` then takes it off the toast.
    Undo(u64),
    /// Switch the tab with this id to stacked plots (E6).
    UseStackedPlots(u64),
    /// Open the Files panel, where the failed load of this path keeps its card (E2). The
    /// toast goes when the card does.
    ShowFiles(std::path::PathBuf),
}

/// One message in the toast queue.
#[derive(Clone, Debug)]
pub struct Toast {
    /// Identity of the toast, for its `Area` and for taking it down.
    pub id: u64,
    pub message: String,
    pub kind: ToastType,
    /// When it was put up; its time on screen counts from here.
    pub shown: std::time::Instant,
    pub action: Option<ToastAction>,
    /// The call site that raised it. The next error from the same place replaces a sticky one.
    pub source: &'static std::panic::Location<'static>,
    /// Height it was drawn at in the last frame, to stack the ones above it.
    pub height: f32,
}

impl Toast {
    /// Most toasts shown at once; a fourth takes the oldest one down.
    pub const MAX_SHOWN: usize = 3;
    const BASE: std::time::Duration = std::time::Duration::from_secs(3);
    const PER_CHAR: std::time::Duration = std::time::Duration::from_millis(40);
    const LONGEST: std::time::Duration = std::time::Duration::from_secs(10);

    /// An error stays until it is dismissed, replaced by the next error from the same place, or
    /// pushed out by newer toasts.
    pub fn sticky(&self) -> bool {
        self.kind == ToastType::Error
    }

    /// How long the toast stays: 3 s and 40 ms per character, at most 10 s; 10 s with an
    /// action. `None` for a sticky one.
    pub fn lifetime(&self) -> Option<std::time::Duration> {
        if self.sticky() {
            None
        } else if self.action.is_some() {
            Some(Self::LONGEST)
        } else {
            let chars = self.message.chars().count() as u32;
            Some((Self::BASE + Self::PER_CHAR * chars).min(Self::LONGEST))
        }
    }

    /// Whether the pointer can act on it: it has a button, or a dismiss button.
    pub fn interactable(&self) -> bool {
        self.action.is_some() || self.sticky()
    }
}

/// Minimum and maximum of a channel's finite values, with the record index of each.
///
/// Held in `UltraLogApp::minmax_cache` so the channel cards and the chart's y scale
/// read it instead of scanning the whole column every frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChannelExtrema {
    pub min: f64,
    pub max: f64,
    /// Record of the first occurrence of `min`.
    pub min_index: usize,
    /// Record of the last occurrence of `max`.
    pub max_index: usize,
}

impl ChannelExtrema {
    /// One pass over `data`. NaN and infinite values are skipped; `None` when no value
    /// is finite. Ties keep the first minimum and the last maximum, the same records
    /// `Iterator::min_by` / `max_by` pick, which is what the cards used before.
    pub fn of(data: &[f64]) -> Option<Self> {
        let mut found: Option<Self> = None;
        for (i, &v) in data.iter().enumerate() {
            if !v.is_finite() {
                continue;
            }
            match &mut found {
                None => {
                    found = Some(Self {
                        min: v,
                        max: v,
                        min_index: i,
                        max_index: i,
                    })
                }
                Some(e) => {
                    if v < e.min {
                        e.min = v;
                        e.min_index = i;
                    }
                    if v >= e.max {
                        e.max = v;
                        e.max_index = i;
                    }
                }
            }
        }
        found
    }
}

/// Cache key for downsampled data, uniquely identifying a channel's data
#[derive(Hash, Eq, PartialEq, Clone)]
pub struct CacheKey {
    pub file_index: usize,
    pub channel_index: usize,
    /// Plot area ID (0 in single-plot mode, or actual ID in stacked mode)
    pub plot_area_id: usize,
}

/// Cached downsampled chart points per (file_index, channel_index,
/// plot_area_id), tagged with the viewport key they were computed for.
/// Keyed per plot area so a channel shown in two stacked plots with
/// different viewports doesn't evict its own entry every frame.
pub type DownsampleCache =
    std::collections::HashMap<(usize, usize, usize), (DownsampleViewKey, Vec<[f64; 2]>)>;

/// Which binned scatter grid a cache entry holds: file, X, Y and the Z channel (if any).
/// Channel data is immutable once a file is loaded, so an entry only needs rebuilding when the
/// selection changes. The Z statistic and colour range are applied at draw time, not here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScatterCacheKey {
    pub file: usize,
    pub x: usize,
    pub y: usize,
    pub z: Option<usize>,
}

/// Binned scatter grids (or why one could not be built), keyed by [`ScatterCacheKey`].
/// Indices, not identities: cleared on file removal and on computed-channel removal (see the
/// Chart/Scatter Cache Invalidation Contract in CLAUDE.md).
pub type ScatterHistogramCache = std::collections::HashMap<
    ScatterCacheKey,
    Result<crate::analysis::scatter::ScatterGrid, crate::analysis::scatter::ScatterError>,
>;

/// Entries kept in [`ScatterHistogramCache`] before it is cleared. A 512² grid with Z
/// statistics is about 5 MiB, and each tab shows two plots.
pub const SCATTER_CACHE_MAX_ENTRIES: usize = 8;

/// Everything the histogram's binned grid depends on besides the data itself.
/// Floats are keyed by their bits, so any edit to a range or filter is a new key.
#[derive(Hash, Eq, PartialEq, Clone, Debug)]
pub struct HistogramCacheKey {
    pub file: usize,
    pub x: usize,
    pub y: usize,
    /// `None` in Hit Count mode, which bins no Z channel.
    pub z: Option<usize>,
    pub cols: usize,
    pub rows: usize,
    pub custom_x: Option<(u64, u64)>,
    pub custom_y: Option<(u64, u64)>,
    /// Enabled sample filters only, in order: (channel, min bits, max bits).
    pub filters: Vec<(usize, Option<u64>, Option<u64>)>,
    /// Breakpoint axes' edges (bits), when the histogram bins on a pasted table's axes.
    pub axes: Option<(Vec<u64>, Vec<u64>)>,
    /// The active expression filter's formula.
    pub expression: Option<String>,
}

impl HistogramCacheKey {
    pub fn new(
        file: usize,
        x: usize,
        y: usize,
        z: Option<usize>,
        (cols, rows): (usize, usize),
        config: &HistogramConfig,
    ) -> Self {
        let range_bits = |r: Option<(f64, f64)>| r.map(|(lo, hi)| (lo.to_bits(), hi.to_bits()));
        Self {
            file,
            x,
            y,
            z,
            cols,
            rows,
            custom_x: range_bits(config.custom_x_range),
            custom_y: range_bits(config.custom_y_range),
            filters: config
                .sample_filters
                .iter()
                .filter(|f| f.enabled)
                .map(|f| {
                    (
                        f.channel_idx,
                        f.min_value.map(f64::to_bits),
                        f.max_value.map(f64::to_bits),
                    )
                })
                .collect(),
            axes: match config.breakpoint_axes() {
                Some(Ok((x, y))) => Some((
                    x.edges.iter().map(|e| e.to_bits()).collect(),
                    y.edges.iter().map(|e| e.to_bits()).collect(),
                )),
                // A failed axis must not share the uniform grid's key.
                Some(Err(_)) => Some((Vec::new(), Vec::new())),
                None => None,
            },
            expression: config
                .expression_filter
                .is_active()
                .then(|| config.expression_filter.formula.clone()),
        }
    }
}

/// Binned histogram grids, so an idle histogram frame does no per-sample work.
/// Shared (`Arc`) so a frame can hold one while it borrows the app mutably.
pub type HistogramGridCache = std::collections::HashMap<
    HistogramCacheKey,
    std::sync::Arc<crate::ui::histogram::HistogramBins>,
>;

/// Entries kept in [`HistogramGridCache`] before it is cleared. A 100x100 grid is
/// about 400 KiB with its Z statistics.
pub const HISTOGRAM_CACHE_MAX_ENTRIES: usize = 16;

/// Identifies which viewport a cached set of downsampled chart points was
/// computed for. The bucketed downsampler anchors bucket boundaries at
/// multiples of `bucket_size` from t=0, so its output is fully determined
/// by the first bucket index and the bucket width.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DownsampleViewKey {
    /// Full-range LTTB downsample (no viewport bounds available)
    Full,
    /// Anchored min/max-per-bucket downsample over a padded viewport
    Bucketed {
        /// Index of the first bucket (floor of viewport start / bucket size)
        k_lo: i64,
        /// Bit pattern of the f64 bucket width (bitwise-comparable)
        bucket_bits: u64,
    },
}

// ============================================================================
// Tool/View Types
// ============================================================================

/// A group of tools in the tool row and the View menu (4.2.0, C1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolGroup {
    /// Look at the data: Log Viewer, Scatter Plot, Histogram
    View,
    /// What the log says about the car: Health, Pulls
    Check,
    /// Tables to take back to the ECU software
    Tune,
}

impl ToolGroup {
    pub const ALL: [ToolGroup; 3] = [ToolGroup::View, ToolGroup::Check, ToolGroup::Tune];

    /// The i18n key of the group's name.
    pub fn label_key(self) -> &'static str {
        match self {
            ToolGroup::View => "tools.group.view",
            ToolGroup::Check => "tools.group.check",
            ToolGroup::Tune => "tools.group.tune",
        }
    }

    /// The group's name in the user's language.
    pub fn label(self) -> String {
        rust_i18n::t!(self.label_key()).to_string()
    }

    /// The group's tools, in tool-row order.
    pub fn tools(self) -> impl Iterator<Item = ActiveTool> {
        ActiveTool::GROUPED
            .into_iter()
            .filter(move |t| t.group() == self)
    }
}

/// The currently active tool/view in the application
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ActiveTool {
    /// Standard log viewer with time-series chart
    #[default]
    LogViewer,
    /// Scatter plot view for comparing two variables with color coding
    ScatterPlot,
    /// Histogram view for 2D distribution analysis
    Histogram,
    /// Lambda delay table generator (RPM x load)
    LambdaDelay,
    /// Acceleration enrichment table generator (RPM x TPS rate)
    AccelEnrich,
    /// Fuel correction table on the tune's own breakpoints (RPM x load)
    FuelCorrection,
    /// Full-throttle pulls on one RPM axis, with estimated wheel power
    Pulls,
    /// What the checks found in the log
    Health,
    /// Knock events over RPM x load (a table generator)
    KnockMap,
}

impl ActiveTool {
    /// Every tool, in tool-switcher / menu / shortcut order (Cmd+1..9).
    pub const ALL: [ActiveTool; 9] = [
        ActiveTool::LogViewer,
        ActiveTool::ScatterPlot,
        ActiveTool::Histogram,
        ActiveTool::LambdaDelay,
        ActiveTool::AccelEnrich,
        ActiveTool::FuelCorrection,
        ActiveTool::Pulls,
        ActiveTool::Health,
        ActiveTool::KnockMap,
    ];

    /// Every tool in the order the tool row and the View menu draw it: by group, and inside a
    /// group by how often it is used. Shortcuts keep the [`ALL`](Self::ALL) order.
    pub const GROUPED: [ActiveTool; 9] = [
        ActiveTool::LogViewer,
        ActiveTool::ScatterPlot,
        ActiveTool::Histogram,
        ActiveTool::Health,
        ActiveTool::Pulls,
        ActiveTool::FuelCorrection,
        ActiveTool::KnockMap,
        ActiveTool::LambdaDelay,
        ActiveTool::AccelEnrich,
    ];

    /// The group the tool row puts this tool in.
    pub fn group(self) -> ToolGroup {
        match self {
            ActiveTool::LogViewer | ActiveTool::ScatterPlot | ActiveTool::Histogram => {
                ToolGroup::View
            }
            ActiveTool::Health | ActiveTool::Pulls => ToolGroup::Check,
            ActiveTool::FuelCorrection
            | ActiveTool::KnockMap
            | ActiveTool::LambdaDelay
            | ActiveTool::AccelEnrich => ToolGroup::Tune,
        }
    }

    /// The digit of this tool's shortcut (Cmd/Ctrl+1..9): its place in [`ALL`](Self::ALL).
    pub fn shortcut_digit(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0) + 1
    }

    /// The i18n key of the tool's name.
    pub fn label_key(self) -> &'static str {
        match self {
            ActiveTool::LogViewer => "tools.log_viewer",
            ActiveTool::ScatterPlot => "tools.scatter_plots",
            ActiveTool::Histogram => "tools.histogram",
            ActiveTool::LambdaDelay => "tools.lambda_delay",
            ActiveTool::AccelEnrich => "tools.accel_enrich",
            ActiveTool::FuelCorrection => "tools.fuel_correction",
            ActiveTool::Pulls => "tools.pulls",
            ActiveTool::Health => "tools.health",
            ActiveTool::KnockMap => "tools.knock_map",
        }
    }

    /// The tool's name in the user's language.
    pub fn label(self) -> String {
        rust_i18n::t!(self.label_key()).to_string()
    }

    /// The tool's fixed English name, for analytics
    pub fn name(&self) -> &'static str {
        match self {
            ActiveTool::LogViewer => "Log Viewer",
            ActiveTool::ScatterPlot => "Scatter Plots",
            ActiveTool::Histogram => "Histogram",
            ActiveTool::LambdaDelay => "Lambda Delay",
            ActiveTool::AccelEnrich => "Accel Enrichment",
            ActiveTool::FuelCorrection => "Fuel Correction",
            ActiveTool::Pulls => "Pulls",
            ActiveTool::Health => "Health",
            ActiveTool::KnockMap => "Knock Map",
        }
    }

    /// The table generator behind this tool, if it is one.
    ///
    /// Table tools share one code path (`src/ui/table_generator.rs`), so the
    /// match sites that only care whether the active tool is a table use this
    /// instead of listing both variants.
    pub fn generator_kind(self) -> Option<GeneratorKind> {
        match self {
            ActiveTool::LambdaDelay => Some(GeneratorKind::LambdaDelay),
            ActiveTool::AccelEnrich => Some(GeneratorKind::AccelEnrich),
            ActiveTool::FuelCorrection => Some(GeneratorKind::FuelCorrection),
            ActiveTool::KnockMap => Some(GeneratorKind::KnockMap),
            _ => None,
        }
    }

    /// The tool that hosts a table generator.
    pub fn for_generator(kind: GeneratorKind) -> ActiveTool {
        match kind {
            GeneratorKind::LambdaDelay => ActiveTool::LambdaDelay,
            GeneratorKind::AccelEnrich => ActiveTool::AccelEnrich,
            GeneratorKind::FuelCorrection => ActiveTool::FuelCorrection,
            GeneratorKind::KnockMap => ActiveTool::KnockMap,
        }
    }
}

/// The currently active side panel in the activity bar
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ActivePanel {
    /// Files panel - file management, loading, file list
    #[default]
    Files,
    /// Tool Properties panel - dynamic panel showing controls for the current tool
    /// (channels for Log Viewer, histogram controls for Histogram, scatter plot controls for Scatter Plot)
    ToolProperties,
    /// Tools panel - analysis tools, computed channels, export
    Tools,
    /// Settings panel - all preferences consolidated
    Settings,
}

impl ActivePanel {
    /// The rail's panels, top to bottom; Settings is pinned to the bottom.
    pub const ALL: [ActivePanel; 4] = [
        ActivePanel::Files,
        ActivePanel::ToolProperties,
        ActivePanel::Tools,
        ActivePanel::Settings,
    ];

    /// The i18n key of the panel's name. The second panel holds the active tool's own
    /// controls: "Channels" in the Log Viewer, "Setup" in every other tool (4.2.0, C2).
    /// The third panel is "Analyze". The variant names are the older ones.
    pub fn label_key(self, tool: ActiveTool) -> &'static str {
        match self {
            ActivePanel::Files => "panel.files",
            ActivePanel::ToolProperties if tool == ActiveTool::LogViewer => "panel.channels",
            ActivePanel::ToolProperties => "panel.setup",
            ActivePanel::Tools => "panel.analyze",
            ActivePanel::Settings => "panel.settings",
        }
    }

    /// The panel's name in the user's language.
    pub fn label(self, tool: ActiveTool) -> String {
        rust_i18n::t!(self.label_key(tool)).to_string()
    }

    /// The Phosphor icon for this panel (activity rail)
    pub fn icon(&self) -> &'static str {
        use egui_phosphor::regular as icon;
        match self {
            ActivePanel::Files => icon::FOLDER_SIMPLE,
            ActivePanel::ToolProperties => icon::SLIDERS_HORIZONTAL,
            ActivePanel::Tools => icon::FLASK,
            ActivePanel::Settings => icon::GEAR_SIX,
        }
    }
}

/// Font scale preference for UI elements
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, serde::Serialize, serde::Deserialize)]
pub enum FontScale {
    /// Smaller fonts (0.85x)
    Small,
    /// Default size (1.0x)
    #[default]
    Medium,
    /// Larger fonts (1.2x)
    Large,
    /// Extra large fonts (1.4x)
    ExtraLarge,
}

impl FontScale {
    /// Get the multiplier for this font scale
    pub fn multiplier(&self) -> f32 {
        match self {
            FontScale::Small => 0.85,
            FontScale::Medium => 1.0,
            FontScale::Large => 1.2,
            FontScale::ExtraLarge => 1.4,
        }
    }
}

/// A selected point on a heatmap
#[derive(Clone, Default)]
pub struct SelectedHeatmapPoint {
    /// X axis value
    pub x_value: f64,
    /// Y axis value
    pub y_value: f64,
    /// Hit count at this point
    pub hits: u32,
    /// The cell's Z statistic and how many Z samples it summarises, when the plot is coloured
    /// by a Z channel and the cell holds one.
    pub z: Option<(f32, u32)>,
    /// The range of X and of Y the cell holds, and whether it is the last cell of each axis
    /// (which holds its upper edge too). For the legend and *Show in log*.
    pub x_cell: (f64, f64),
    pub y_cell: (f64, f64),
    pub last_cell: (bool, bool),
    pub first_cell: (bool, bool),
}

/// What colours a scatter plot's cells (issue #114).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScatterZ {
    /// Sample count per cell (log scale).
    #[default]
    Hits,
    /// A statistic of another channel's samples in each cell.
    Channel {
        index: usize,
        stat: crate::analysis::scatter::ZStat,
    },
}

impl ScatterZ {
    /// The Z channel index, if the plot is coloured by a channel.
    pub fn channel(&self) -> Option<usize> {
        match self {
            ScatterZ::Hits => None,
            ScatterZ::Channel { index, .. } => Some(*index),
        }
    }
}

/// Configuration for a single scatter plot panel
#[derive(Clone, Default)]
pub struct ScatterPlotConfig {
    /// File index for the data source
    pub file_index: Option<usize>,
    /// Channel index for X axis
    pub x_channel: Option<usize>,
    /// Channel index for Y axis
    pub y_channel: Option<usize>,
    /// What colours the cells: hit count or a Z channel statistic
    pub z: ScatterZ,
    /// Fixed colour range for a Z channel. `None` = auto from the populated cells
    pub z_range: Option<(f64, f64)>,
    /// Currently selected point (persisted on click)
    pub selected_point: Option<SelectedHeatmapPoint>,
}

impl ScatterPlotConfig {
    /// Fix the channel indices after the channel at `removed` (a computed channel of this
    /// plot's file) is deleted: a selection of that channel is cleared (Z falls back to Hits)
    /// and later indices shift down one, so the plot never silently shows another channel.
    pub fn remap_after_channel_removed(&mut self, removed: usize) {
        let remap = |idx: Option<usize>| match idx {
            Some(i) if i == removed => None,
            Some(i) if i > removed => Some(i - 1),
            other => other,
        };
        let before = (self.x_channel, self.y_channel, self.z);
        self.x_channel = remap(self.x_channel);
        self.y_channel = remap(self.y_channel);
        if let ScatterZ::Channel { index, stat } = self.z {
            self.z = match remap(Some(index)) {
                Some(index) => ScatterZ::Channel { index, stat },
                None => {
                    self.z_range = None;
                    ScatterZ::Hits
                }
            };
        }
        if (self.x_channel, self.y_channel, self.z) != before {
            self.selected_point = None;
        }
    }
}

/// State for the scatter plot view (dual plots)
#[derive(Clone, Default)]
pub struct ScatterPlotState {
    /// Configuration for the left scatter plot
    pub left: ScatterPlotConfig,
    /// Configuration for the right scatter plot
    pub right: ScatterPlotConfig,
}

// ============================================================================
// Histogram Types
// ============================================================================

/// Display mode for histogram cell values. Serialized in histogram templates
/// (`histogram_templates.json`); the names are part of that file format.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistogramMode {
    /// Show average Z-channel value in cells
    #[default]
    AverageZ,
    /// Show hit count (number of data points) in cells
    HitCount,
}

/// Grid size options for histogram. Serialized in histogram templates as `"16"`, `"32"`,
/// `"64"`; the names are part of that file format.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, serde::Serialize, serde::Deserialize)]
pub enum HistogramGridSize {
    /// 16x16 grid
    #[serde(rename = "16")]
    Size16,
    /// 32x32 grid
    #[default]
    #[serde(rename = "32")]
    Size32,
    /// 64x64 grid
    #[serde(rename = "64")]
    Size64,
}

impl HistogramGridSize {
    /// Get the numeric size value
    pub fn size(&self) -> usize {
        match self {
            HistogramGridSize::Size16 => 16,
            HistogramGridSize::Size32 => 32,
            HistogramGridSize::Size64 => 64,
        }
    }

    /// Get display name
    pub fn name(&self) -> &'static str {
        match self {
            HistogramGridSize::Size16 => "16x16",
            HistogramGridSize::Size32 => "32x32",
            HistogramGridSize::Size64 => "64x64",
        }
    }
}

/// Statistics for a selected histogram cell
#[derive(Clone, Default)]
pub struct SelectedHistogramCell {
    /// X bin index
    pub x_bin: usize,
    /// Y bin index
    pub y_bin: usize,
    /// X axis value range (min, max) for this cell
    pub x_range: (f64, f64),
    /// Y axis value range (min, max) for this cell
    pub y_range: (f64, f64),
    /// Number of data points in cell
    pub hit_count: u32,
    /// Sum of weights (for weighted averaging)
    pub cell_weight: f64,
    /// Variance of Z values
    pub variance: f64,
    /// Standard deviation of Z values
    pub std_dev: f64,
    /// Minimum Z value in cell
    pub minimum: f64,
    /// Mean Z value in cell
    pub mean: f64,
    /// Maximum Z value in cell
    pub maximum: f64,
}

/// Filter configuration for excluding samples based on channel value ranges
#[derive(Clone)]
pub struct SampleFilter {
    /// Channel index to filter on
    pub channel_idx: usize,
    /// Display name for the channel (cached for UI)
    pub channel_name: String,
    /// Minimum value (samples below this are excluded)
    pub min_value: Option<f64>,
    /// Maximum value (samples above this are excluded)
    pub max_value: Option<f64>,
    /// Whether this filter is currently enabled
    pub enabled: bool,
}

impl SampleFilter {
    /// Create a new sample filter
    pub fn new(channel_idx: usize, channel_name: String) -> Self {
        Self {
            channel_idx,
            channel_name,
            min_value: None,
            max_value: None,
            enabled: true,
        }
    }
}

/// A table pasted from ECU software for comparison operations. Parsed strictly by
/// [`crate::analysis::tables::paste::parse_table`], which keeps the pasted layout so a result can
/// be copied back in the same form.
#[derive(Clone)]
pub struct PastedTable {
    pub grid: crate::analysis::tables::paste::PastedGrid,
}

/// Operation to apply between histogram and pasted table
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum TableOperation {
    #[default]
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl TableOperation {
    /// Get the display symbol for this operation
    pub fn symbol(&self) -> &'static str {
        match self {
            TableOperation::Add => "+",
            TableOperation::Subtract => "-",
            TableOperation::Multiply => "×",
            TableOperation::Divide => "÷",
        }
    }

    /// Apply the operation to two values
    pub fn apply(&self, histogram_val: f64, table_val: f64) -> f64 {
        match self {
            TableOperation::Add => histogram_val + table_val,
            TableOperation::Subtract => histogram_val - table_val,
            TableOperation::Multiply => histogram_val * table_val,
            TableOperation::Divide => {
                if table_val.abs() < f64::EPSILON {
                    0.0
                } else {
                    histogram_val / table_val
                }
            }
        }
    }
}

/// Configuration for the histogram view
#[derive(Clone, Default)]
pub struct HistogramConfig {
    /// Channel index for X axis
    pub x_channel: Option<usize>,
    /// Channel index for Y axis
    pub y_channel: Option<usize>,
    /// Channel index for Z axis (value to average)
    pub z_channel: Option<usize>,
    /// Display mode (average Z vs hit count)
    pub mode: HistogramMode,
    /// Grid size (legacy enum, use custom grid if set)
    pub grid_size: HistogramGridSize,
    /// Custom grid columns (X axis bins). 0 = use grid_size enum
    pub custom_grid_columns: usize,
    /// Custom grid rows (Y axis bins). 0 = use grid_size enum
    pub custom_grid_rows: usize,
    /// Currently selected cell (for statistics display)
    pub selected_cell: Option<SelectedHistogramCell>,
    /// Minimum hits filter - cells with fewer hits are grayed out
    pub min_hits_filter: u32,
    /// Custom X axis range. None = auto from data
    pub custom_x_range: Option<(f64, f64)>,
    /// Custom Y axis range. None = auto from data
    pub custom_y_range: Option<(f64, f64)>,
    /// Sample filters - all must pass for sample to be included (AND logic)
    pub sample_filters: Vec<SampleFilter>,
    /// A formula filter, ANDed with `sample_filters`. An invalid formula filters nothing (its
    /// error shows under the field). It names channels, not indices, so no remap is needed.
    pub expression_filter: crate::expression::filter::ExpressionFilter,
    /// Pasted table for comparison operations
    pub pasted_table: Option<PastedTable>,
    /// Operation to apply between histogram and pasted table
    pub table_operation: TableOperation,
    /// Whether to show the side-by-side comparison view
    pub show_comparison_view: bool,
    /// Bin on the pasted table's breakpoints (one cell per breakpoint, design D1) instead of a
    /// uniform grid that the table is resampled onto. On by default after a paste.
    pub table_axes: bool,
    /// What the pasted Y breakpoints are in, relative to the Y channel (gauge vs absolute).
    pub y_unit_map: crate::analysis::tables::paste::AxisUnitMap,
}

impl HistogramConfig {
    /// Get the effective grid size as (columns, rows).
    /// Each dimension is its own custom value when set (above 0), else the `grid_size`
    /// preset: a change to only Columns or only Rows takes effect (until 4.2.0 both had to
    /// be set, so the first edit of either field did nothing).
    pub fn effective_grid_size(&self) -> (usize, usize) {
        if let Some(Ok((x, y))) = self.breakpoint_axes() {
            return (x.bins(), y.bins());
        }
        let preset = self.grid_size.size();
        let side = |custom: usize| {
            if custom > 0 {
                custom.clamp(4, 256)
            } else {
                preset
            }
        };
        (side(self.custom_grid_columns), side(self.custom_grid_rows))
    }

    /// The pasted table's breakpoints as `(x, y)` axes, the Y breakpoints mapped into the Y
    /// channel's unit by [`Self::y_unit_map`]. `None` when no table is pasted or
    /// [`Self::table_axes`] is off.
    pub fn breakpoint_axes(
        &self,
    ) -> Option<
        Result<
            (
                crate::analysis::tables::AxisSpec,
                crate::analysis::tables::AxisSpec,
            ),
            String,
        >,
    > {
        use crate::analysis::tables::AxisSpec;
        if !self.table_axes {
            return None;
        }
        let grid = &self.pasted_table.as_ref()?.grid;
        let y: Vec<f64> = grid
            .y_breakpoints()
            .iter()
            .map(|&v| self.y_unit_map.apply(v))
            .collect();
        Some(
            AxisSpec::from_breakpoints("X", "", grid.x_breakpoints())
                .and_then(|x| AxisSpec::from_breakpoints("Y", "", &y).map(|y| (x, y))),
        )
    }

    /// Fix the channel indices after the channel at `removed` (a computed channel of the
    /// tab's file) is deleted: an axis on that channel is cleared, a sample filter on it is
    /// dropped, and later indices shift down one, so the histogram never silently bins
    /// another channel. Same rule as `ScatterPlotConfig::remap_after_channel_removed`.
    pub fn remap_after_channel_removed(&mut self, removed: usize) {
        let remap = |idx: Option<usize>| match idx {
            Some(i) if i == removed => None,
            Some(i) if i > removed => Some(i - 1),
            other => other,
        };
        let before = (self.x_channel, self.y_channel, self.z_channel);
        self.x_channel = remap(self.x_channel);
        self.y_channel = remap(self.y_channel);
        self.z_channel = remap(self.z_channel);
        let filters_before = self.sample_filters.len();
        self.sample_filters
            .retain_mut(|f| match remap(Some(f.channel_idx)) {
                Some(i) => {
                    f.channel_idx = i;
                    true
                }
                None => false,
            });
        if (self.x_channel, self.y_channel, self.z_channel) != before
            || self.sample_filters.len() != filters_before
        {
            // The selected cell's statistics came from the old grid
            self.selected_cell = None;
        }
    }
}

/// State for the histogram view
#[derive(Clone, Default)]
pub struct HistogramState {
    /// Histogram configuration
    pub config: HistogramConfig,
    /// What the last paste or *From tune* did, shown under the Paste button until the next
    /// attempt (E3). Session-only.
    pub paste_notice: Option<PasteNotice>,
}

/// The result of an attempt to paste a table, kept where the paste was made (E3): an error
/// stays readable for as long as it takes to fix the table, and a good paste says what is next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasteNotice {
    pub status: crate::ui::components::Status,
    pub lead: String,
    pub rest: String,
}

impl PasteNotice {
    pub fn error(lead: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            status: crate::ui::components::Status::Danger,
            lead: lead.into(),
            rest: reason.into(),
        }
    }

    /// A paste that was read. `warning` is something the user must check (a suggested unit
    /// map); without one, `next` says what to do now.
    pub fn pasted(lead: impl Into<String>, warning: Option<String>, next: String) -> Self {
        Self {
            status: if warning.is_some() {
                crate::ui::components::Status::Warning
            } else {
                crate::ui::components::Status::Success
            },
            lead: lead.into(),
            rest: warning.unwrap_or(next),
        }
    }

    /// Whether the table was refused.
    pub fn failed(&self) -> bool {
        self.status == crate::ui::components::Status::Danger
    }
}

// ============================================================================
// Plot Area Types (for Stacked Plot Mode)
// ============================================================================

/// Represents a single plot area in stacked mode
#[derive(Clone)]
pub struct PlotArea {
    /// Unique identifier for this plot area
    pub id: usize,
    /// User-defined name for the plot area
    pub name: String,
    /// Indices into Tab::selected_channels that belong to this plot
    pub channel_indices: Vec<usize>,
    /// Absolute height in pixels for this plot
    pub height_pixels: f32,
    /// Whether this plot area is collapsed (minimized)
    pub collapsed: bool,
    /// *Same scale*: channels with the same display unit share one range (starter views, S1)
    pub same_scale: bool,
}

impl PlotArea {
    /// The name a plot gets when the user gives none: "Plot 1" in the UI language at the
    /// time it is made. The name is then stored (also in a saved layout) and is the user's
    /// to change, so a later change of language does not rename a plot.
    pub fn default_name(number: usize) -> String {
        rust_i18n::t!("chart.plot_name", number = number).to_string()
    }

    /// Create a new plot area with default settings
    pub fn new(id: usize, name: String) -> Self {
        Self {
            id,
            name,
            channel_indices: Vec::new(),
            height_pixels: 300.0, // Default to 300px height
            collapsed: false,
            same_scale: false,
        }
    }
}

// ============================================================================
// Data Panel + Track Map Types
// ============================================================================

/// Identifier for a satellite/map tile provider.
///
/// New variants slot in here without touching the trait wiring; see
/// `crate::tiles` for the runtime provider trait.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub enum TileProviderId {
    #[default]
    EsriWorldImagery,
    OpenStreetMap,
}

impl TileProviderId {
    /// The name saved in `UserSettings::tile_notice_seen`. Never change one: the user would
    /// be asked again.
    pub fn key(self) -> &'static str {
        match self {
            Self::EsriWorldImagery => "esri_world_imagery",
            Self::OpenStreetMap => "openstreetmap",
        }
    }

    /// The provider's own name, not translated.
    pub fn label(self) -> &'static str {
        match self {
            Self::EsriWorldImagery => "Esri World Imagery",
            Self::OpenStreetMap => "OpenStreetMap",
        }
    }
}

/// Pan + zoom state for the track map. Independent of the chosen projection.
#[derive(Debug, Clone, Copy)]
pub struct MapView {
    /// User pan offset (screen pixels) on top of the auto-fit transform.
    pub pan_px: eframe::egui::Vec2,
    /// Multiplicative zoom relative to the auto-fit baseline. 1.0 = fit.
    pub zoom: f32,
}

impl Default for MapView {
    fn default() -> Self {
        Self {
            pan_px: eframe::egui::Vec2::ZERO,
            zoom: 1.0,
        }
    }
}

/// Cached projection of a single GPS track. Rebuilt when the source file
/// changes or the lat/lon channel binding changes; per-segment color cache
/// is invalidated on `(color_channel, color_min, color_max, colormap)` change.
#[derive(Debug, Clone)]
pub struct TrackCache {
    pub file_index: usize,
    pub lat_idx: usize,
    pub lon_idx: usize,
    /// How the source channels encode coordinates. The cached geometry is
    /// already normalized to decimal degrees; this is kept so single raw
    /// channel reads (e.g. the hover tooltip) can be converted the same way.
    pub coord_spec: GpsCoordSpec,
    /// Local meters projection (equirectangular) used in the no-tiles path.
    pub points_m: std::sync::Arc<[eframe::egui::Vec2]>,
    /// Web Mercator offsets at zoom 0 relative to the track bbox center.
    /// Keeping local offsets avoids precision loss at high tile zoom levels.
    pub mercator_offsets_z0: std::sync::Arc<[eframe::egui::Vec2]>,
    /// Record indices used for rendering. Large logs are reduced to a bounded
    /// number of points.
    pub render_indices: std::sync::Arc<[usize]>,
    /// Contiguous valid-track segment for each entry in `render_indices`.
    /// Different IDs prevent decimation from joining points across GPS gaps.
    pub render_segments: std::sync::Arc<[Option<u32>]>,
    pub bbox_min: eframe::egui::Vec2,
    pub bbox_max: eframe::egui::Vec2,
    /// (west, east, south, north) in continuous degrees. West/east may fall
    /// outside the conventional longitude range for antimeridian tracks.
    pub lonlat_bbox: (f64, f64, f64, f64),
    /// Per-segment color, lazily populated on first paint after coloring
    /// inputs change.
    pub color_cache: Option<std::sync::Arc<[eframe::egui::Color32]>>,
    /// Snapshot of the color inputs for the cached colors. When this no
    /// longer matches the active selection, the cache is invalidated.
    pub color_signature: Option<ColorSignature>,
    /// Effective min/max values used by `color_cache` and its legend.
    pub color_range: Option<(f64, f64)>,
    /// The local projection's anchor (latitude, longitude) and metres per degree (latitude,
    /// longitude), and the Mercator centre at zoom 0: what any position (the lap lines) needs
    /// to be drawn.
    pub anchor: (f64, f64),
    pub m_per_deg: (f64, f64),
    pub mercator_center: (f64, f64),
}

/// Identity tuple for a `color_cache` so we can detect staleness without
/// recomputing the colors themselves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorSignature {
    pub channel: Option<(usize, usize)>,
    pub data_address: usize,
    pub data_length: usize,
    pub colormap: Colormap,
    /// `UltraLogApp::theme_generation` when the colours were built: the cache holds `Color32`s,
    /// so a theme change (Color blind mode, High contrast) must rebuild it.
    pub theme_generation: u64,
    pub requested_min: Option<f64>,
    pub requested_max: Option<f64>,
}

/// Per-tab state for the Track Map widget.
#[derive(Debug, Clone)]
pub struct TrackMapState {
    pub enabled: bool,
    /// The channel of the tab's own file (log A) that colours the polyline: a channel
    /// index, the computed channels after the log's. `None` means a single solid color.
    /// Until 4.2.0 this was a slot of `Tab.selected_channels`, so only a plotted channel
    /// could colour the track (D-10).
    pub color_channel: Option<usize>,
    pub colormap: Colormap,
    pub color_min: Option<f64>,
    pub color_max: Option<f64>,
    pub view: MapView,
    /// Cached GPS channel lookup for this tab. Interior mutability keeps
    /// availability checks cheap even though the widget registry uses `&self`.
    pub gps_channels: std::cell::Cell<Option<GpsChannelCache>>,
    pub cache: Option<TrackCache>,
    pub laps: Vec<LapInfo>,
    /// The circle gate's laps from the cache build, shown again when the log has no line.
    pub circle_laps: Vec<LapInfo>,
    /// `None` means show all laps.
    pub selected_lap: Option<usize>,
    pub tiles_enabled: bool,
    pub tile_provider: TileProviderId,
    /// Tile alpha (0.0..=1.0). 1.0 = fully opaque; lower values let the
    /// background colour bleed through so the coloured polyline pops.
    pub tile_opacity: f32,
    /// When true, decoded tiles are converted to greyscale before upload -
    /// useful when the tile colours fight the data overlay (e.g. green map
    /// vs viridis polyline).
    pub tile_grayscale: bool,
    /// The lap line being dragged: 0 the start/finish line, 1.. a split
    pub line_drag: Option<usize>,
    /// Where the lap lines' handles were drawn last frame, for a drag to start on
    pub line_handles: Vec<(usize, eframe::egui::Pos2)>,
    /// The record under the pointer: a preview, drawn as a ring. A click makes it the
    /// cursor; the hover alone does not (F9).
    pub preview_record: Option<usize>,
    /// How long the "drag the line" hint has been on screen, in seconds.
    pub hint_shown_s: f32,
    /// A lap asked for by the Laps window (position among the full laps), chosen once the
    /// map has its track and laps: a first draw resets `selected_lap`.
    pub pending_lap: Option<usize>,
}

impl Default for TrackMapState {
    fn default() -> Self {
        Self {
            enabled: true,
            color_channel: None,
            colormap: Colormap::default(),
            color_min: None,
            color_max: None,
            view: MapView::default(),
            gps_channels: std::cell::Cell::new(None),
            cache: None,
            laps: Vec::new(),
            circle_laps: Vec::new(),
            selected_lap: None,
            tiles_enabled: false,
            tile_provider: TileProviderId::default(),
            tile_opacity: 1.0,
            tile_grayscale: false,
            line_drag: None,
            line_handles: Vec::new(),
            preview_record: None,
            hint_shown_s: 0.0,
            pending_lap: None,
        }
    }
}

/// Identity of a cached GPS channel lookup.
///
/// This used to carry the adapter-spec generation too, because a background refresh from
/// `openecualliance.org` could replace the channel metadata mid-session and invalidate a
/// resolution. The specs are immutable now, so the file index alone identifies the lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpsChannelCache {
    pub file_index: usize,
    pub channels: Option<(usize, usize)>,
}

impl TrackMapState {
    /// A computed channel of the tab's file was removed: later channel indices shift down.
    pub(crate) fn remap_color_after_channel_removed(&mut self, removed_index: usize) {
        match self.color_channel {
            Some(index) if index == removed_index => self.clear_color_channel(),
            Some(index) if index > removed_index => {
                self.color_channel = Some(index - 1);
            }
            _ => {}
        }
    }

    /// Put back a "Color by" slot and range taken before a view change (undo). The colour
    /// cache is dropped, because the slot may name another channel now.
    pub(crate) fn restore_color(
        &mut self,
        channel: Option<usize>,
        min: Option<f64>,
        max: Option<f64>,
    ) {
        self.clear_color_channel();
        self.color_channel = channel;
        self.color_min = min;
        self.color_max = max;
    }

    pub(crate) fn clear_color_channel(&mut self) {
        self.color_channel = None;
        self.color_min = None;
        self.color_max = None;
        if let Some(cache) = self.cache.as_mut() {
            cache.color_cache = None;
            cache.color_signature = None;
            cache.color_range = None;
        }
    }
}

/// Per-tab state for the right-side data panel that hosts widgets.
#[derive(Debug, Clone)]
pub struct DataPanelState {
    /// Master visibility toggle for the panel.
    pub visible: bool,
    /// Width of the panel as a fraction of the available central area.
    pub split_fraction: f32,
    pub track_map: TrackMapState,
    // future widgets go here: g_sensor, gauges, camera, ...
}

impl Default for DataPanelState {
    fn default() -> Self {
        Self {
            visible: true,
            split_fraction: 0.4,
            track_map: TrackMapState::default(),
        }
    }
}

// ============================================================================
// Tab Types
// ============================================================================

/// A tab representing a single log file's view state
#[derive(Clone)]
pub struct Tab {
    /// Stable identity used for persistent UI state.
    pub id: u64,
    /// Index of the file this tab displays
    pub file_index: usize,
    /// Display name for the tab (usually filename)
    pub name: String,
    /// Channels selected for visualization in this tab
    pub selected_channels: Vec<SelectedChannel>,
    /// Channel search/filter text for this tab
    pub channel_search: String,
    /// Current cursor position in seconds for this tab
    pub cursor_time: Option<f64>,
    /// Current data record index at cursor position
    pub cursor_record: Option<usize>,
    /// Whether user has interacted with chart zoom/pan
    pub chart_interacted: bool,
    /// Time range for this tab's log file (min, max)
    pub time_range: Option<(f64, f64)>,
    /// Scatter plot state for this tab (dual heatmaps)
    pub scatter_plot_state: ScatterPlotState,
    /// Histogram state for this tab
    pub histogram_state: HistogramState,
    /// Right-side data panel (track map + future widgets) state
    pub data_panel_state: DataPanelState,
    /// Request to jump the view to a specific time (used for min/max jump buttons)
    pub jump_to_time: Option<f64>,
    /// The range the channel cards show statistics for (Shift+drag), in tab time. Session-only.
    pub stats_range: Option<(f64, f64)>,
    /// Find by condition.
    pub find: crate::find::FindState,
    /// Plot areas for stacked mode (ordered top to bottom)
    pub plot_areas: Vec<PlotArea>,
    /// The other logs this tab compares against (issue #98; up to [`MAX_COMPARE_LOGS`], item 11
    /// of the 4.0 roadmap), in the order they were added.
    pub others: Vec<CompareLog>,
    /// "Align at cursor" waiting for the click on a compared log's matching point.
    pub align: Option<AlignPick>,
    /// The channel list shows this compared file's channels (the A | B | C switch); `None` is A.
    pub list_file: Option<usize>,
    /// Whether stacked plot mode is enabled
    pub stacked_mode: bool,
    /// Next available plot area ID (for unique identification)
    pub next_plot_area_id: usize,
    /// *Same scale* in single-plot mode. Its own switch, which a change of plot mode does not
    /// touch (S1).
    pub single_same_scale: bool,
    /// The part of the log the chart shows, in tab time: the one source for linked stacked
    /// plots, the export and *Range stats*. With `independent_time` it is the first open
    /// plot's range. `None` until the chart has drawn.
    pub x_bounds: Option<(f64, f64)>,
    /// Stacked plots pan and zoom each on its own.
    pub independent_time: bool,
    /// The user panned away while the view follows the cursor. Playback does not clear it;
    /// the Follow toggle, a new Play, a scrub, a step and a jump do.
    pub follow_paused: bool,
    /// The cursor time the view last followed (bits). The view moves only when the cursor
    /// is somewhere else, so a click on the chart does not move it.
    pub follow_seen: Option<u64>,
    /// The time under the pointer on the Track Map, set by the map and drawn by the chart
    /// as a dashed line in the same frame. Not the cursor.
    pub map_preview_time: Option<f64>,
    /// The stacked plot a click on a channel adds to (`PlotArea::id`).
    pub active_plot: Option<usize>,
}

impl Tab {
    /// Create a new tab for a file
    pub fn new(file_index: usize, name: String) -> Self {
        // Initialize scatter plot state with this tab's file index
        let mut scatter_plot_state = ScatterPlotState::default();
        scatter_plot_state.left.file_index = Some(file_index);
        scatter_plot_state.right.file_index = Some(file_index);

        // Initialize with a single default plot area
        let default_plot = PlotArea::new(0, PlotArea::default_name(1));

        Self {
            id: NEXT_TAB_ID.fetch_add(1, Ordering::Relaxed),
            file_index,
            name,
            selected_channels: Vec::new(),
            channel_search: String::new(),
            cursor_time: None,
            cursor_record: None,
            chart_interacted: false,
            time_range: None,
            scatter_plot_state,
            histogram_state: HistogramState::default(),
            data_panel_state: DataPanelState::default(),
            jump_to_time: None,
            stats_range: None,
            find: crate::find::FindState::default(),
            plot_areas: vec![default_plot],
            others: Vec::new(),
            align: None,
            list_file: None,
            stacked_mode: false,
            next_plot_area_id: 1,
            single_same_scale: false,
            x_bounds: None,
            independent_time: false,
            follow_paused: false,
            follow_seen: None,
            map_preview_time: None,
            active_plot: None,
        }
    }

    /// Whether channels from `file_index` may be selected in this tab: the tab's own file
    /// (log A) or one of the files it compares against.
    pub fn accepts_file(&self, file_index: usize) -> bool {
        file_index == self.file_index || self.other(file_index).is_some()
    }

    /// The first compared file (tests written for two logs).
    #[cfg(test)]
    pub(crate) fn compare_file(&self) -> Option<usize> {
        self.compare_files().next()
    }

    /// The first other member of a channel's group (tests written for two logs).
    #[cfg(test)]
    pub(crate) fn partner(&self, idx: usize) -> Option<usize> {
        self.group_mates(idx).next()
    }

    /// Whether the tab compares logs.
    pub fn is_comparing(&self) -> bool {
        !self.others.is_empty()
    }

    /// The files the tab compares against, in the order they were added.
    pub fn compare_files(&self) -> impl Iterator<Item = usize> + '_ {
        self.others.iter().map(|o| o.file_index)
    }

    /// The compared log for `file_index`.
    pub fn other(&self, file_index: usize) -> Option<&CompareLog> {
        self.others.iter().find(|o| o.file_index == file_index)
    }

    pub fn other_mut(&mut self, file_index: usize) -> Option<&mut CompareLog> {
        self.others.iter_mut().find(|o| o.file_index == file_index)
    }

    /// The compared file with `role`.
    pub fn file_of_role(&self, role: LogRole) -> Option<usize> {
        if role == LogRole::A {
            return Some(self.file_index);
        }
        self.others
            .iter()
            .find(|o| o.role == role)
            .map(|o| o.file_index)
    }

    /// The letter a file takes in this tab: A for its own file and any file it does not compare.
    pub fn role_of_file(&self, file_index: usize) -> LogRole {
        self.other(file_index).map_or(LogRole::A, |o| o.role)
    }

    /// The letter the next compared log takes: the lowest free one (letters are kept while a
    /// log is open, so removing B leaves C as C). `None` when the tab is full.
    pub fn next_role(&self) -> Option<LogRole> {
        [LogRole::B, LogRole::C]
            .into_iter()
            .find(|r| self.others.iter().all(|o| o.role != *r))
            .filter(|_| self.others.len() < MAX_COMPARE_LOGS)
    }

    /// Seconds added to a compared log's times to place them on the tab's time axis (0 for
    /// log A).
    pub fn time_offset(&self, file_index: usize) -> f64 {
        self.other(file_index).map_or(0.0, |o| o.offset_s)
    }

    /// Which log a selected channel comes from.
    pub fn log_role(&self, channel: &SelectedChannel) -> LogRole {
        self.role_of_file(channel.file_index)
    }

    /// The other members of a channel's compare group: the channels of other logs with the
    /// same colour slot (D5 with more than two logs).
    pub fn group_mates(&self, idx: usize) -> impl Iterator<Item = usize> + '_ {
        let channel = self.selected_channels.get(idx);
        (0..self.selected_channels.len()).filter(move |&i| {
            i != idx && channel.is_some_and(|c| self.is_mate(c, &self.selected_channels[i]))
        })
    }

    /// [`Tab::group_mates`] for a channel given by value (the chart works on copies).
    pub fn group_mates_of<'a>(
        &'a self,
        channel: &'a SelectedChannel,
    ) -> impl Iterator<Item = &'a SelectedChannel> + 'a {
        self.selected_channels
            .iter()
            .filter(move |other| self.is_mate(channel, other))
    }

    /// The roles present in a channel's group, itself included.
    pub fn group_roles(&self, idx: usize) -> Vec<LogRole> {
        let mut roles: Vec<LogRole> = std::iter::once(idx)
            .chain(self.group_mates(idx))
            .filter_map(|i| self.selected_channels.get(i))
            .map(|c| self.log_role(c))
            .collect();
        roles.sort_unstable();
        roles.dedup();
        roles
    }

    fn is_mate(&self, a: &SelectedChannel, b: &SelectedChannel) -> bool {
        self.is_comparing()
            && a.color_index == b.color_index
            && self.log_role(a) != self.log_role(b)
    }

    /// How many units the channels at `indices` use against the channel caps: a compare group
    /// counts as one (rule R2), so units are the distinct colour slots while comparing.
    pub fn channel_units(&self, indices: &[usize]) -> usize {
        let channels = indices
            .iter()
            .filter_map(|&i| self.selected_channels.get(i));
        if !self.is_comparing() {
            return channels.count();
        }
        let mut slots: Vec<usize> = channels.map(|c| c.color_index).collect();
        slots.sort_unstable();
        slots.dedup();
        slots.len()
    }

    /// Units used by all selected channels.
    pub fn total_channel_units(&self) -> usize {
        let all: Vec<usize> = (0..self.selected_channels.len()).collect();
        self.channel_units(&all)
    }

    /// What counts against `MAX_TOTAL_CHANNELS`: units, but every series while three logs are
    /// compared, so the most lines a tab draws stays what two logs allow.
    pub fn total_cap_units(&self) -> usize {
        if self.others.len() > 1 {
            self.selected_channels.len()
        } else {
            self.total_channel_units()
        }
    }

    /// Stop comparing against `file_index`: its channels leave the tab, and a pick or list
    /// switch on it is reset.
    pub fn remove_other(&mut self, file_index: usize) {
        if self.other(file_index).is_none() {
            return;
        }
        self.remove_channels_of_file(file_index);
        self.others.retain(|o| o.file_index != file_index);
        if self
            .align
            .as_ref()
            .is_some_and(|a| a.file_index == file_index)
        {
            self.align = None;
        }
        if self.list_file == Some(file_index) {
            self.list_file = None;
        }
    }

    /// Whether the plot area with `plot_id` can take another unit.
    pub fn plot_has_capacity(&self, plot_id: usize) -> bool {
        self.plot_areas
            .iter()
            .find(|p| p.id == plot_id)
            .is_some_and(|p| self.channel_units(&p.channel_indices) < MAX_CHANNELS_PER_PLOT)
    }

    /// Put every selected channel that is in no plot area into one (F1): its compare group's
    /// plot, else the first plot with room, else a new plot. Called on the switch to stacked
    /// plots, where a channel in no area would have a card and no line.
    pub fn place_unplaced_channels(&mut self) {
        if self.plot_areas.is_empty() {
            self.plot_areas
                .push(PlotArea::new(0, PlotArea::default_name(1)));
            self.next_plot_area_id = self.next_plot_area_id.max(1);
        }
        for idx in 0..self.selected_channels.len() {
            if self
                .plot_areas
                .iter()
                .any(|p| p.channel_indices.contains(&idx))
            {
                continue;
            }
            let mates: Vec<usize> = self.group_mates(idx).collect();
            let with_mate = self
                .plot_areas
                .iter()
                .position(|p| p.channel_indices.iter().any(|i| mates.contains(i)));
            let with_room = || {
                self.plot_areas
                    .iter()
                    .position(|p| self.plot_has_capacity(p.id))
            };
            let place = match with_mate.or_else(with_room) {
                Some(place) => place,
                None if self.plot_areas.len() < MAX_PLOT_AREAS => {
                    let id = self.next_plot_area_id;
                    self.next_plot_area_id += 1;
                    self.plot_areas
                        .push(PlotArea::new(id, PlotArea::default_name(id + 1)));
                    self.plot_areas.len() - 1
                }
                // Every plot is full and there is no room for another: over the cap in the
                // last plot is better than a channel that is not drawn
                None => self.plot_areas.len() - 1,
            };
            self.plot_areas[place].channel_indices.push(idx);
        }
    }

    /// Remove the selected channel at `idx`, keeping plot areas and the track map's colour slot
    /// pointing at the right channels. The one removal path for any tab.
    pub fn remove_selected_channel(&mut self, idx: usize) {
        if idx >= self.selected_channels.len() {
            return;
        }
        for plot in &mut self.plot_areas {
            plot.channel_indices.retain(|&i| i != idx);
            for i in &mut plot.channel_indices {
                if *i > idx {
                    *i -= 1;
                }
            }
        }
        self.selected_channels.remove(idx);
    }

    /// Remove every selected channel from `file_index`, highest index first.
    pub fn remove_channels_of_file(&mut self, file_index: usize) {
        for idx in (0..self.selected_channels.len()).rev() {
            if self.selected_channels[idx].file_index == file_index {
                self.remove_selected_channel(idx);
            }
        }
    }

    /// Update this tab after file `index` was removed from the app's file list: drop its
    /// channels, stop comparing against it, and shift every file index above it down by one.
    /// Runs on every tab, whatever its own file, because log B can be any file.
    pub fn remap_after_file_removed(&mut self, index: usize) {
        self.remove_channels_of_file(index);
        self.remove_other(index);
        let shift = |f: &mut usize| {
            if *f > index {
                *f -= 1;
            }
        };
        shift(&mut self.file_index);
        for o in &mut self.others {
            shift(&mut o.file_index);
        }
        if let Some(a) = self.align.as_mut() {
            shift(&mut a.file_index);
        }
        if let Some(f) = self.list_file.as_mut() {
            shift(f);
        }
        for channel in &mut self.selected_channels {
            shift(&mut channel.file_index);
        }
        // The scatter plots name their file too; a stale one bins another file's channels
        for plot in [
            &mut self.scatter_plot_state.left,
            &mut self.scatter_plot_state.right,
        ] {
            match plot.file_index {
                Some(f) if f == index => plot.file_index = None,
                Some(ref mut f) => shift(f),
                None => {}
            }
        }
    }
}

/// The most logs a tab compares against besides its own (roadmap 4.0 item 11, Q1): three logs
/// in all, one per stroke (solid, dashed, dotted).
pub const MAX_COMPARE_LOGS: usize = 2;

/// Which log a selected channel comes from while its tab compares logs (issue #98). A compared
/// log keeps its letter while it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogRole {
    /// The tab's own file.
    A,
    /// The first compared file (dashed).
    B,
    /// The second compared file (dotted).
    C,
}

impl LogRole {
    pub fn letter(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }
}

/// A log a tab compares against (`docs/plans/2026-10-25-log-compare.md`,
/// `docs/plans/2026-12-16-compare-more-logs.md`). Tab time is log A's time; this log's sample
/// at file time `t` sits at `t + offset_s`.
#[derive(Clone, Debug, PartialEq)]
pub struct CompareLog {
    pub file_index: usize,
    /// Seconds added to this log's times to place them on the tab's time axis.
    pub offset_s: f64,
    /// B or C, kept while the log is open.
    pub role: LogRole,
}

impl CompareLog {
    pub fn new(file_index: usize, role: LogRole) -> Self {
        Self {
            file_index,
            offset_s: 0.0,
            role,
        }
    }
}

/// "Align at cursor" waiting for the click on `file_index`'s matching point.
#[derive(Clone, Debug, PartialEq)]
pub struct AlignPick {
    pub file_index: usize,
    /// The cursor time when the pick started: the log-A event the log is lined up with. Kept
    /// apart from the live cursor, which playback or track-map hover can move before the click.
    pub target: Option<f64>,
}

/// The record at file time `t`: the nearest sample, the same rule as the tab cursor record, the
/// record counter and the track-map dot; or `None` outside the log's span (rule R4), so a log
/// never reports a value where it has no data.
pub fn record_at(times: &[f64], t: f64) -> Option<usize> {
    let (&first, &last) = (times.first()?, times.last()?);
    if !(first..=last).contains(&t) {
        return None;
    }
    nearest_record(times, t)
}

/// `range` cut to `bounds`; `None` when nothing is left or there is no data.
pub fn clamp_range(range: (f64, f64), bounds: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let (t0, t1) = bounds?;
    let (a, b) = (range.0.max(t0), range.1.min(t1));
    (b > a).then_some((a, b))
}

/// The log-A record an arrow key moves the cursor to, `step` records from `current`. Outside log
/// A's span (the tab range can be wider while comparing) the first step enters the span on the
/// near edge and a step away from it does nothing, so the cursor never jumps the wrong way.
pub fn arrow_step(
    times: &[f64],
    cursor_time: Option<f64>,
    current: usize,
    step: isize,
) -> Option<usize> {
    let (&first, &last) = (times.first()?, times.last()?);
    let last_idx = times.len() - 1;
    match cursor_time {
        Some(t) if t < first => (step > 0).then_some(0),
        Some(t) if t > last => (step < 0).then_some(last_idx),
        _ => Some(current.saturating_add_signed(step).min(last_idx)),
    }
}

/// The record nearest to `t` (clamped to the log's ends). The cursor record of log A.
pub fn nearest_record(times: &[f64], t: f64) -> Option<usize> {
    if times.is_empty() {
        return None;
    }
    let i = times.partition_point(|&x| x < t).min(times.len() - 1);
    if i > 0 && (times[i] - t).abs() > (times[i - 1] - t).abs() {
        Some(i - 1)
    } else {
        Some(i)
    }
}

/// The tab time range: log A's range joined with log B's range shifted by `offset_s`.
pub fn union_range(
    a: Option<(f64, f64)>,
    b: Option<(f64, f64)>,
    offset_s: f64,
) -> Option<(f64, f64)> {
    let b = b.map(|(b0, b1)| (b0 + offset_s, b1 + offset_s));
    match (a, b) {
        (Some((a0, a1)), Some((b0, b1))) => Some((a0.min(b0), a1.max(b1))),
        (a, None) => a,
        (None, b) => b,
    }
}

static NEXT_TAB_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(test)]
mod tests {
    use super::{
        CompareLog, HistogramConfig, HistogramGridSize, LogRole, PlotArea, SelectedChannel, Tab,
        TrackMapState, arrow_step, nearest_record, record_at, union_range,
    };
    use crate::parsers::Channel;
    use crate::parsers::aim::AimChannel;

    /// D4: Columns and Rows resolve separately.
    #[test]
    fn histogram_grid_size_takes_one_custom_dimension() {
        let mut config = HistogramConfig {
            grid_size: HistogramGridSize::Size32,
            ..Default::default()
        };
        assert_eq!(config.effective_grid_size(), (32, 32));
        config.custom_grid_columns = 20;
        assert_eq!(config.effective_grid_size(), (20, 32));
        config.custom_grid_columns = 0;
        config.custom_grid_rows = 12;
        assert_eq!(config.effective_grid_size(), (32, 12));
        config.custom_grid_columns = 300;
        config.custom_grid_rows = 1;
        assert_eq!(config.effective_grid_size(), (256, 4));
    }

    fn channel(file_index: usize, channel_index: usize, color_index: usize) -> SelectedChannel {
        SelectedChannel {
            file_index,
            channel_index,
            channel: Channel::Aim(AimChannel {
                name: format!("ch{channel_index}"),
                unit: String::new(),
            }),
            color_index,
        }
    }

    /// Tab on file 0 comparing against file 1: A0 (slot 0), B0 (slot 0, its pair), A1 (slot 1),
    /// B-only (slot 2).
    fn comparing_tab() -> Tab {
        let mut tab = Tab::new(0, "a".to_string());
        tab.others = vec![CompareLog::new(1, LogRole::B)];
        tab.selected_channels = vec![
            channel(0, 0, 0),
            channel(1, 0, 0),
            channel(0, 1, 1),
            channel(1, 5, 2),
        ];
        tab.plot_areas[0].channel_indices = vec![0, 1, 2, 3];
        tab
    }

    #[test]
    fn letters_are_kept_and_reused_and_groups_count_once() {
        let mut tab = Tab::new(0, "a".to_string());
        assert_eq!(tab.next_role(), Some(LogRole::B));
        tab.others.push(CompareLog::new(1, LogRole::B));
        tab.others
            .push(CompareLog::new(2, tab.next_role().unwrap()));
        assert_eq!(tab.role_of_file(2), LogRole::C);
        assert_eq!(tab.next_role(), None, "three logs at most");
        // One group over three logs, and a C channel alone
        tab.selected_channels = vec![
            channel(0, 0, 0),
            channel(1, 0, 0),
            channel(2, 0, 0),
            channel(2, 1, 1),
        ];
        assert_eq!(tab.group_mates(0).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(tab.group_roles(1), vec![LogRole::A, LogRole::B, LogRole::C]);
        assert_eq!(tab.total_channel_units(), 2);
        assert_eq!(
            tab.total_cap_units(),
            4,
            "the total cap counts lines with three logs"
        );
        // Removing B keeps C's letter; the next log takes B again
        tab.remove_other(1);
        assert_eq!(tab.role_of_file(2), LogRole::C);
        assert_eq!(tab.selected_channels.len(), 3);
        assert_eq!(tab.next_role(), Some(LogRole::B));
    }

    #[test]
    fn a_removed_file_before_between_or_after_the_compared_ones_keeps_them_right() {
        let mut tab = Tab::new(1, "a".to_string());
        tab.others = vec![
            CompareLog::new(3, LogRole::B),
            CompareLog::new(5, LogRole::C),
        ];
        tab.align = Some(super::AlignPick {
            file_index: 5,
            target: Some(1.0),
        });
        tab.list_file = Some(3);
        tab.remap_after_file_removed(0);
        assert_eq!(
            (tab.file_index, tab.compare_files().collect::<Vec<_>>()),
            (0, vec![2, 4])
        );
        assert_eq!(tab.align.as_ref().unwrap().file_index, 4);
        assert_eq!(tab.list_file, Some(2));
        tab.remap_after_file_removed(2);
        assert_eq!(tab.compare_files().collect::<Vec<_>>(), vec![3]);
        assert_eq!(tab.role_of_file(3), LogRole::C);
        assert_eq!(tab.list_file, None, "the list switch leaves a closed log");
        assert!(tab.align.is_some());
        tab.remap_after_file_removed(3);
        assert!(!tab.is_comparing() && tab.align.is_none());
    }

    #[test]
    fn record_at_is_none_outside_the_span() {
        let times = [1.0, 2.0, 3.0];
        assert_eq!(record_at(&times, 0.99), None);
        assert_eq!(record_at(&times, 1.0), Some(0));
        assert_eq!(record_at(&times, 2.4), Some(1));
        assert_eq!(record_at(&times, 2.6), Some(2));
        assert_eq!(record_at(&times, 3.0), Some(2));
        assert_eq!(record_at(&times, 3.01), None);
        assert_eq!(record_at(&[], 1.0), None);
    }

    #[test]
    fn arrow_steps_enter_log_a_from_the_near_edge() {
        let times = [0.0, 1.0, 2.0];
        // Inside the span: plain steps, clamped.
        assert_eq!(arrow_step(&times, Some(1.0), 1, -1), Some(0));
        assert_eq!(arrow_step(&times, Some(1.0), 1, 10), Some(2));
        assert_eq!(arrow_step(&times, Some(1.0), 1, -10), Some(0));
        // Before log A (cursor at -2 with a negative log B offset): Right enters, Left stays.
        assert_eq!(arrow_step(&times, Some(-2.0), 0, 1), Some(0));
        assert_eq!(arrow_step(&times, Some(-2.0), 0, -1), None);
        // After log A: Left enters at the last record, Right stays.
        assert_eq!(arrow_step(&times, Some(5.0), 2, -1), Some(2));
        assert_eq!(arrow_step(&times, Some(5.0), 2, 1), None);
    }

    #[test]
    fn nearest_record_clamps_to_the_ends() {
        let times = [1.0, 2.0, 3.0];
        assert_eq!(nearest_record(&times, -5.0), Some(0));
        assert_eq!(nearest_record(&times, 1.4), Some(0));
        assert_eq!(nearest_record(&times, 1.6), Some(1));
        assert_eq!(nearest_record(&times, 9.0), Some(2));
        assert_eq!(nearest_record(&[], 1.0), None);
    }

    #[test]
    fn union_range_shifts_log_b() {
        assert_eq!(
            union_range(Some((0.0, 10.0)), Some((0.0, 8.0)), -3.0),
            Some((-3.0, 10.0))
        );
        assert_eq!(
            union_range(Some((0.0, 10.0)), Some((0.0, 8.0)), 5.0),
            Some((0.0, 13.0))
        );
        assert_eq!(union_range(Some((0.0, 1.0)), None, 5.0), Some((0.0, 1.0)));
        assert_eq!(union_range(None, Some((0.0, 1.0)), 2.0), Some((2.0, 3.0)));
    }

    #[test]
    fn log_roles_partners_and_offset() {
        let mut tab = comparing_tab();
        tab.others[0].offset_s = 1.5;
        assert_eq!(tab.log_role(&tab.selected_channels[0]), LogRole::A);
        assert_eq!(tab.log_role(&tab.selected_channels[1]), LogRole::B);
        assert_eq!(tab.partner(0), Some(1));
        assert_eq!(tab.partner(1), Some(0));
        assert_eq!(tab.partner(2), None);
        assert_eq!(tab.partner(3), None);
        assert_eq!(tab.time_offset(1), 1.5);
        assert_eq!(tab.time_offset(0), 0.0);
        assert!(tab.accepts_file(0) && tab.accepts_file(1) && !tab.accepts_file(2));
    }

    #[test]
    fn a_pair_counts_as_one_unit() {
        let tab = comparing_tab();
        // A0+B0 pair = 1, A1 = 1, B-only = 1.
        assert_eq!(tab.total_channel_units(), 3);
        // A B channel whose partner is in another plot counts on its own.
        assert_eq!(tab.channel_units(&[1, 3]), 2);

        // Ten pairs fill a plot; the eleventh unit does not fit.
        let mut full = Tab::new(0, "a".to_string());
        full.others = vec![CompareLog::new(1, LogRole::B)];
        for slot in 0..10 {
            full.selected_channels.push(channel(0, slot, slot));
            full.selected_channels.push(channel(1, slot, slot));
        }
        full.plot_areas[0].channel_indices = (0..20).collect();
        assert_eq!(full.total_channel_units(), 10);
        assert!(!full.plot_has_capacity(0));
        full.remove_selected_channel(19);
        assert!(!full.plot_has_capacity(0), "B removed: still 10 A units");
        full.remove_selected_channel(18);
        assert!(full.plot_has_capacity(0));
    }

    #[test]
    fn removing_a_channel_shifts_plot_areas_in_any_tab() {
        let mut tab = comparing_tab();
        tab.stacked_mode = true;
        tab.plot_areas = vec![PlotArea::new(0, "P1".into()), PlotArea::new(1, "P2".into())];
        tab.plot_areas[0].channel_indices = vec![0, 1];
        tab.plot_areas[1].channel_indices = vec![2, 3];
        tab.data_panel_state.track_map.color_channel = Some(3);

        tab.remove_channels_of_file(1);

        assert_eq!(tab.selected_channels.len(), 2);
        assert_eq!(tab.plot_areas[0].channel_indices, vec![0]);
        assert_eq!(tab.plot_areas[1].channel_indices, vec![1]);
        // The colour is a channel of log A, not a plotted slot: it stays
        assert_eq!(tab.data_panel_state.track_map.color_channel, Some(3));
    }

    #[test]
    fn remap_after_file_removed_shifts_the_scatter_file() {
        let mut tab = Tab::new(2, "c".to_string());
        assert_eq!(tab.scatter_plot_state.left.file_index, Some(2));
        tab.remap_after_file_removed(0);
        assert_eq!(tab.file_index, 1);
        assert_eq!(tab.scatter_plot_state.left.file_index, Some(1));
        assert_eq!(tab.scatter_plot_state.right.file_index, Some(1));
    }

    #[test]
    fn remap_after_file_removed_handles_b_below_and_above_a() {
        // B (file 0) below A (file 2); remove file 1, which neither uses.
        let mut tab = Tab::new(2, "a".to_string());
        tab.others = vec![CompareLog::new(0, LogRole::B)];
        tab.selected_channels = vec![channel(2, 0, 0), channel(0, 0, 0)];
        tab.plot_areas[0].channel_indices = vec![0, 1];
        tab.remap_after_file_removed(1);
        assert_eq!(tab.file_index, 1);
        assert_eq!(tab.compare_file(), Some(0));
        assert_eq!(tab.selected_channels[0].file_index, 1);
        assert_eq!(tab.selected_channels[1].file_index, 0);

        // B (file 3) above A (file 0); remove file 1: only B shifts.
        let mut tab = Tab::new(0, "a".to_string());
        tab.others = vec![CompareLog::new(3, LogRole::B)];
        tab.selected_channels = vec![channel(0, 0, 0), channel(3, 0, 0)];
        tab.plot_areas[0].channel_indices = vec![0, 1];
        tab.remap_after_file_removed(1);
        assert_eq!(tab.file_index, 0);
        assert_eq!(tab.compare_file(), Some(2));
        assert_eq!(tab.selected_channels[1].file_index, 2);

        // Removing log B itself drops its channels and stops comparing.
        tab.remap_after_file_removed(2);
        assert!(tab.others.is_empty());
        assert_eq!(tab.selected_channels.len(), 1);
        assert_eq!(tab.plot_areas[0].channel_indices, vec![0]);
    }

    #[test]
    fn track_map_colour_follows_computed_channel_removals() {
        let mut state = TrackMapState {
            color_channel: Some(3),
            color_min: Some(1.0),
            color_max: Some(2.0),
            ..TrackMapState::default()
        };

        state.remap_color_after_channel_removed(1);
        assert_eq!(state.color_channel, Some(2));
        assert_eq!(state.color_min, Some(1.0));
        assert_eq!(state.color_max, Some(2.0));

        state.remap_color_after_channel_removed(2);
        assert_eq!(state.color_channel, None);
        assert_eq!(state.color_min, None);
        assert_eq!(state.color_max, None);
    }

    #[test]
    fn tabs_receive_distinct_persistent_ids() {
        let first = Tab::new(0, "first".to_string());
        let second = Tab::new(0, "second".to_string());

        assert_ne!(first.id, second.id);
    }

    #[test]
    fn histogram_remap_clears_the_removed_channel_and_shifts_later_ones() {
        use super::{HistogramConfig, SampleFilter, SelectedHistogramCell};
        let filter = |channel_idx| SampleFilter {
            channel_idx,
            channel_name: String::new(),
            min_value: Some(1.0),
            max_value: None,
            enabled: true,
        };
        // Channels 0..3 are raw; 3, 4 and 5 are computed. Channel 4 is removed.
        let mut config = HistogramConfig {
            x_channel: Some(3),
            y_channel: Some(5),
            z_channel: Some(4),
            sample_filters: vec![filter(0), filter(4), filter(5)],
            selected_cell: Some(SelectedHistogramCell::default()),
            ..Default::default()
        };
        config.remap_after_channel_removed(4);

        assert_eq!(config.x_channel, Some(3), "earlier index unchanged");
        assert_eq!(config.y_channel, Some(4), "later index shifts down");
        assert_eq!(config.z_channel, None, "the removed channel is cleared");
        let filtered: Vec<usize> = config
            .sample_filters
            .iter()
            .map(|f| f.channel_idx)
            .collect();
        assert_eq!(
            filtered,
            vec![0, 4],
            "its filter is dropped, a later one shifts"
        );
        assert!(config.selected_cell.is_none());

        // Removing a channel the histogram does not use keeps the selected cell
        let mut config = HistogramConfig {
            x_channel: Some(0),
            y_channel: Some(1),
            selected_cell: Some(SelectedHistogramCell::default()),
            ..Default::default()
        };
        config.remap_after_channel_removed(4);
        assert!(config.selected_cell.is_some());
    }
}

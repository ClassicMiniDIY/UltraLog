//! IPC command and response types for GUI-MCP communication

use std::collections::{BTreeMap, HashMap};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default number of samples returned by the data-bearing commands
/// (`GetChannelData`, `EvaluateFormula`) when the caller does not ask for a
/// specific count.
///
/// This matches the chart's own LTTB budget in `src/ui/chart.rs`: 2000 points
/// is enough to see every feature of a trace and costs ~55 KB of compact JSON.
pub const DEFAULT_MAX_POINTS: usize = 2000;

/// Hard ceiling on the caller-supplied `max_points`.
///
/// Streamable-HTTP MCP clients drop any single SSE event larger than 1 MiB
/// (`DEFAULT_MAX_EVENT_SIZE_BYTES` in the reference client), and the drop is
/// silent: the caller never receives a result *or* an error, it just hangs
/// (issue #88). 10,000 samples is ~275 KB of compact JSON, which leaves ample
/// headroom under that limit for the surrounding envelope.
pub const MAX_POINTS_LIMIT: usize = 10_000;

/// Maximum number of peaks returned by `FindPeaks`.
///
/// Peak counts grow with the noise in a channel, not with anything the caller
/// controls, so this is capped for the same reason as `MAX_POINTS_LIMIT`. The
/// most prominent peaks are kept.
pub const MAX_PEAKS: usize = 500;

/// Clamp a caller-supplied sample budget into the supported range.
pub fn resolve_max_points(requested: Option<usize>) -> usize {
    requested
        .unwrap_or(DEFAULT_MAX_POINTS)
        .clamp(1, MAX_POINTS_LIMIT)
}

/// Places `find_places` returns by default, and at most.
pub const DEFAULT_MAX_PLACES: usize = 200;
pub const MAX_PLACES_LIMIT: usize = 500;

/// Channels one `get_range_stats` call reads at most.
pub const MAX_RANGE_STATS_CHANNELS: usize = 50;

/// Files one `run_table_generator` call reads at most (each takes under 0.15 s on a 224k-row
/// log, measured in step 1, so a call stays near 1 s).
pub const MAX_TABLE_FILES: usize = 8;
/// Events `run_table_generator` returns by default with `include_events`, and at most.
pub const DEFAULT_MAX_EVENTS: usize = 200;
pub const MAX_EVENTS_LIMIT: usize = 1000;
/// Histogram cells per axis at most over MCP (as the table generators, `MAX_BINS_PER_AXIS`).
pub const MAX_HISTOGRAM_BINS: usize = 64;

/// A caller's cap for a list, clamped into `1..=max`.
pub fn resolve_cap(requested: Option<usize>, default: usize, max: usize) -> usize {
    requested.unwrap_or(default).clamp(1, max)
}

/// A list cut to a cap. `total` and `truncated` say what was cut: a bare cut list reads as
/// complete, and a caller counting events would believe it (see `MAX_PEAKS`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Capped<T> {
    pub items: Vec<T>,
    pub total: usize,
    pub truncated: bool,
}

impl<T> Capped<T> {
    /// The first `cap` items, in the order given.
    pub fn first(mut items: Vec<T>, cap: usize) -> Self {
        let total = items.len();
        items.truncate(cap);
        Self {
            items,
            total,
            truncated: total > cap,
        }
    }
}

/// The bytes a response takes on the wire, serialized as `json_result` does (compact).
pub fn response_bytes<T: Serialize>(data: &T) -> usize {
    serde_json::to_string(data).map_or(usize::MAX, |s| s.len())
}

/// For tests of a tool's largest response: it must pass the MCP byte guard.
#[cfg(test)]
pub(crate) fn assert_response_fits<T: Serialize>(what: &str, data: &T) {
    let bytes = response_bytes(data);
    let limit = crate::mcp::server::MAX_RESPONSE_BYTES;
    assert!(
        bytes <= limit,
        "{what}: {bytes} bytes, over the {limit} byte guard"
    );
}

/// Commands that can be sent from the MCP server to the GUI
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum IpcCommand {
    /// Ping to check if the GUI is running
    Ping,

    /// Get the current state of the application
    GetState,

    /// Load a log file
    LoadFile { path: String },

    /// Close a loaded file
    CloseFile { file_id: String },

    /// Re-read the times of a file whose time unit was assumed (`"s"` or
    /// `"ms"`). Same rescale as the Files panel switch.
    SetTimeUnit { file_id: String, unit: String },

    /// List all channels in a loaded file
    ListChannels { file_id: String },

    /// Get data for a specific channel
    GetChannelData {
        file_id: String,
        channel_name: String,
        /// Optional time range (start, end) in seconds
        time_range: Option<(f64, f64)>,
        /// Maximum number of samples to return. Defaults to
        /// [`DEFAULT_MAX_POINTS`] and is clamped to [`MAX_POINTS_LIMIT`].
        #[serde(default)]
        max_points: Option<usize>,
    },

    /// Get statistics for a channel
    GetChannelStats {
        file_id: String,
        channel_name: String,
        /// Optional time range for stats calculation
        time_range: Option<(f64, f64)>,
    },

    /// Select a channel to display on the chart
    SelectChannel {
        file_id: String,
        channel_name: String,
    },

    /// Deselect a channel from the chart
    DeselectChannel {
        file_id: String,
        channel_name: String,
    },

    /// Deselect all channels
    DeselectAllChannels,

    /// Create a computed channel
    CreateComputedChannel {
        name: String,
        formula: String,
        unit: String,
        description: Option<String>,
    },

    /// Delete a computed channel
    DeleteComputedChannel { name: String },

    /// List all computed channel templates
    ListComputedChannels,

    /// Evaluate a formula without creating a permanent channel
    EvaluateFormula {
        file_id: String,
        formula: String,
        /// Optional time range
        time_range: Option<(f64, f64)>,
        /// Maximum number of samples to return. Defaults to
        /// [`DEFAULT_MAX_POINTS`] and is clamped to [`MAX_POINTS_LIMIT`].
        #[serde(default)]
        max_points: Option<usize>,
    },

    /// Set the visible time range on the chart
    SetTimeRange { start: f64, end: f64 },

    /// Set the cursor position
    SetCursor { time: f64 },

    /// Start playback
    Play { speed: Option<f64> },

    /// Pause playback
    Pause,

    /// Stop playback and reset cursor
    Stop,

    /// Get values at the current cursor position
    GetCursorValues { file_id: String },

    /// List the markers of a file
    ListMarkers { file_id: String },

    /// Add a marker at a time, or on a range when `end_time` is given
    AddMarker {
        file_id: String,
        /// Seconds in the file's own time
        time: f64,
        #[serde(default)]
        end_time: Option<f64>,
        text: String,
    },

    /// Delete one marker
    DeleteMarker { file_id: String, marker_id: String },

    /// Full-throttle pulls of a file
    FindPulls { file_id: String },

    /// What the health checks found in a file
    GetHealthReport {
        file_id: String,
        limits: Option<HealthLimitsParam>,
    },

    /// Laps and sector times of a file on its start/finish line
    GetLaps { file_id: String },

    /// The power curve of one pull, numbered from 1
    GetPullCurve { file_id: String, pull: usize },

    /// The places in a file where a formula is true
    FindPlaces {
        file_id: String,
        formula: String,
        start_time: Option<f64>,
        end_time: Option<f64>,
        max_places: Option<usize>,
    },

    /// Min, mean, max and change of channels over a time range (file time)
    GetRangeStats {
        file_id: String,
        channels: Vec<String>,
        start_time: f64,
        end_time: f64,
    },

    /// The amplitude spectrum of one channel over a time range (file time)
    GetSpectrum {
        file_id: String,
        channel_name: String,
        start_time: f64,
        end_time: f64,
        max_points: Option<usize>,
    },

    /// The tune of a file (in the log, or an opened .msq) and its tables
    GetTune { file_id: String },

    /// One table of the file's tune
    GetTuneTable {
        file_id: String,
        table: String,
        as_lambda: bool,
    },

    /// Read a TunerStudio .msq and attach it to a file for this session
    AttachTune { file_id: String, path: String },

    /// Run a table generator over files, headless unless `show` is set
    RunTableGenerator(Box<TableRunParams>),

    /// Bin a 2-D histogram of a file, headless
    GetHistogram(Box<HistogramParams>),

    /// The saved cars
    ListVehicles,

    /// Add a car or change one
    SaveVehicle(Box<SaveVehicleParams>),

    /// Delete a car
    DeleteVehicle { vehicle: String, confirm: bool },

    /// Change what was chosen for a log's pulls
    SetPullSetup(Box<PullSetupParams>),

    /// Place a log's start/finish line, or put it back where UltraLog places it
    SetLapLine(Box<LapLineParams>),

    /// Set the number of sectors, or move one split
    SetLapSectors(Box<LapSectorsParams>),

    /// The lap the delta is measured against
    SetReferenceLap {
        file_id: String,
        lap: Option<usize>,
        compare_file_id: Option<String>,
    },

    /// Make or remove the lap channels
    ShowLapDelta { file_id: String, show: bool },

    /// Save the log's line, splits and best lap's path as a track
    SaveTrack {
        file_id: String,
        name: String,
        replace: bool,
    },

    /// A channel of two laps over distance, and the delta
    GetLapOverlay(Box<LapOverlayParams>),

    /// Change a marker's text
    EditMarker {
        file_id: String,
        marker_id: String,
        text: String,
    },

    /// Mark the places where a formula is true
    MarkPlaces {
        file_id: String,
        formula: String,
        text: Option<String>,
        start_time: Option<f64>,
        end_time: Option<f64>,
    },

    /// Choose the channels the health checks read
    SetHealthPicks {
        file_id: String,
        channels: BTreeMap<String, String>,
    },

    /// The starter views a file's log has channels for
    ListStarterViews { file_id: String },

    /// Replace the plots of a file's tab with a starter view
    ApplyStarterView { file_id: String, view: String },

    /// Turn Same scale on or off in a file's tab: one stacked plot, every plot, or single mode
    SetSameScale {
        file_id: String,
        plot: Option<usize>,
        on: bool,
    },

    /// Add or remove a compared log in a file's tab, or set its offset
    CompareLogs {
        file_id: String,
        compare_file_id: String,
        action: String,
        offset_s: Option<f64>,
    },

    /// Switch the app to a tool
    SetActiveTool { tool: String },

    /// Open the Frequency window on a channel over a range of a file
    ShowSpectrum {
        file_id: String,
        channel_name: String,
        start_time: f64,
        end_time: f64,
    },

    /// Find peaks in a channel
    FindPeaks {
        file_id: String,
        channel_name: String,
        /// Minimum prominence for peak detection
        min_prominence: Option<f64>,
    },

    /// Correlate two channels
    CorrelateChannels {
        file_id: String,
        channel_a: String,
        channel_b: String,
    },

    /// Switch to scatter plot view
    ShowScatterPlot {
        file_id: String,
        x_channel: String,
        y_channel: String,
        /// Channel that colours the cells (issue #114). `None` colours by hit count.
        #[serde(default)]
        z_channel: Option<String>,
        /// Statistic of the Z samples in each cell: `mean` (default), `min` or `max`.
        #[serde(default)]
        z_stat: Option<String>,
    },

    /// Switch back to time series chart view
    ShowChart,
}

/// Responses from the GUI to the MCP server
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", content = "data")]
pub enum IpcResponse {
    /// Successful response with optional data
    Ok(Option<ResponseData>),

    /// Error response
    Error { message: String },
}

/// Data that can be returned in a successful response
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "value")]
pub enum ResponseData {
    /// Simple acknowledgment
    Ack,

    /// Pong response
    Pong,

    /// Application state
    State(AppState),

    /// File was loaded successfully
    FileLoaded(FileInfo),

    /// List of channels
    Channels(Vec<ChannelInfo>),

    /// Channel time series data.
    ///
    /// `times`/`values` may be downsampled; `total_samples` is always the
    /// number of records the series was drawn from.
    ChannelData {
        times: Vec<f64>,
        values: Vec<f64>,
        #[serde(default)]
        total_samples: usize,
        #[serde(default)]
        downsampled: bool,
    },

    /// Channel statistics
    Stats(ChannelStats),

    /// Formula evaluation result.
    ///
    /// `times`/`values` may be downsampled; `stats` is always computed over
    /// the full series, and `total_samples` is its length.
    FormulaResult {
        times: Vec<f64>,
        values: Vec<f64>,
        stats: ChannelStats,
        #[serde(default)]
        total_samples: usize,
        #[serde(default)]
        downsampled: bool,
    },

    /// Values at cursor position
    CursorValues(Vec<CursorValue>),

    /// Markers of a file, in time order
    Markers(Vec<MarkerInfo>),

    /// Full-throttle pulls of a file, in time order
    Pulls(PullsInfo),

    /// The health report of a file
    Health(HealthInfo),

    /// Laps of a file
    Laps(LapsInfo),

    /// The power curve of one pull
    PullCurve(PullCurveInfo),

    /// Places where a formula is true
    Places(PlacesInfo),

    /// Statistics of channels over a range
    RangeStats(Vec<RangeStatsInfo>),

    /// A spectrum, or why there is none
    Spectrum(Box<SpectrumInfo>),

    /// A file's tune
    Tune(TuneInfo),

    /// One table of a tune
    TuneTable(TuneTableInfo),

    /// A table generator run
    TableRun(Box<TableRunInfo>),

    /// A histogram grid
    Histogram(Box<HistogramInfo>),

    /// The saved cars
    Vehicles(Vec<VehicleInfo>),

    /// A car after a change
    Vehicle(VehicleInfo),

    /// A deleted car
    VehicleDeleted(VehicleDeletedInfo),

    /// A lap overlay
    LapOverlay(Box<LapOverlayInfo>),

    /// What marking places did
    PlacesMarked(PlacesMarkedInfo),

    /// A saved track
    TrackSaved(TrackSavedInfo),

    /// Starter views of a file
    StarterViews(Vec<StarterViewInfo>),

    /// What applying a layout or view did
    ViewApplied(ViewAppliedInfo),

    /// A tab's plots and compared logs
    Tab(TabInfo),

    /// List of computed channel templates
    ComputedChannels(Vec<ComputedChannelInfo>),

    /// Peak detection results.
    ///
    /// `peaks` is capped at [`MAX_PEAKS`]; `total_peaks` is how many the
    /// detector actually found, and `truncated` says whether the cap bit.
    Peaks {
        peaks: Vec<Peak>,
        #[serde(default)]
        total_peaks: usize,
        #[serde(default)]
        truncated: bool,
    },

    /// Correlation result
    Correlation {
        coefficient: f64,
        interpretation: String,
    },
}

/// Current application state
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppState {
    /// List of loaded files
    pub files: Vec<FileInfo>,
    /// Currently active file ID
    pub active_file: Option<String>,
    /// Currently selected channels
    pub selected_channels: Vec<SelectedChannelInfo>,
    /// Current cursor time
    pub cursor_time: Option<f64>,
    /// Visible time range
    pub visible_time_range: Option<(f64, f64)>,
    /// Whether playback is active
    pub is_playing: bool,
    /// Current view mode: the active tool's id (as set_active_tool takes it)
    pub view_mode: String,
    /// Every open tab: its plots and compared logs
    #[serde(default)]
    pub tabs: Vec<TabInfo>,
}

/// Information about a loaded file
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileInfo {
    /// Unique identifier for the file
    pub id: String,
    /// File path
    pub path: String,
    /// File name (for display)
    pub name: String,
    /// ECU type detected
    pub ecu_type: String,
    /// Number of channels
    pub channel_count: usize,
    /// Number of data records
    pub record_count: usize,
    /// Total duration in seconds
    pub duration: f64,
    /// Sample rate (records per second)
    pub sample_rate: f64,
    /// `"s"` or `"ms"` when the file named no time unit and the parser
    /// guessed this one, so `duration` and every time may be 1000x off.
    /// `None` when the file states its unit. Correct a wrong guess with
    /// `SetTimeUnit`.
    #[serde(default)]
    pub time_unit_assumed: Option<String>,
    /// `"log"` when TunerStudio wrote the tune into the log, `"file"` for an opened .msq,
    /// `None` without a tune (see get_tune)
    #[serde(default)]
    pub tune: Option<String>,
}

/// Information about a channel
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelInfo {
    /// Channel name
    pub name: String,
    /// Channel unit
    pub unit: String,
    /// Channel type/category
    pub channel_type: String,
    /// Whether this is a computed channel
    pub is_computed: bool,
    /// Min value in the data
    pub min_value: Option<f64>,
    /// Max value in the data
    pub max_value: Option<f64>,
}

/// Information about a selected channel on the chart
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectedChannelInfo {
    /// File ID
    pub file_id: String,
    /// Channel name
    pub channel_name: String,
    /// Display color (hex)
    pub color: String,
}

/// Channel statistics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelStats {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub std_dev: f64,
    pub median: f64,
    /// Number of samples
    pub count: usize,
    /// Time of minimum value
    pub min_time: f64,
    /// Time of maximum value
    pub max_time: f64,
    /// Last value minus first value; `None` without values
    #[serde(default)]
    pub change: Option<f64>,
}

/// Value at cursor position
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CursorValue {
    pub channel_name: String,
    pub value: f64,
    pub unit: String,
}

/// A marker on a log
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkerInfo {
    pub id: String,
    /// Seconds in the file's own time
    pub time: f64,
    /// The end of a range marker
    pub end_time: Option<f64>,
    pub text: String,
}

/// The health report of a log. A check that could not run says nothing about the engine
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthInfo {
    pub findings: Vec<HealthFinding>,
    /// Checks that ran and found nothing
    pub nothing_found: Vec<String>,
    pub could_not_run: Vec<HealthNotRun>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthFinding {
    pub id: String,
    pub title: String,
    /// A remark, not something to look into
    pub note_only: bool,
    pub channel: Option<String>,
    /// The worst value of all places, in `unit`
    pub worst: Option<f64>,
    pub limit: Option<f64>,
    /// The unit health works in (°C, λ, %, V, degrees, s, Hz), whatever the display units are
    pub unit: Option<String>,
    /// The unit the screen shows instead, when it differs
    pub display_unit: Option<String>,
    pub total_seconds: f64,
    pub total_places: usize,
    /// In time order; only the first ones when there are many
    pub places: Vec<HealthPlace>,
}

/// Times are in the file's own time
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthPlace {
    pub start_time: f64,
    pub end_time: f64,
    pub worst: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthNotRun {
    pub check: String,
    /// A stable id of the reason
    pub reason_id: String,
    /// The reason in English
    pub reason: String,
}

/// The full-throttle pulls of a log
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullsInfo {
    pub pulls: Vec<PullInfo>,
    /// What counted as full throttle. None when the log has no throttle channel: pulls are then
    /// found by RPM alone
    pub full_throttle: Option<f64>,
    /// The highest throttle held, when the log has no full-throttle running
    pub highest_throttle: Option<f64>,
    /// The saved car chosen for this log. Without one there is no power
    pub car: Option<String>,
    /// A problem reading the saved choices of this log
    pub load_problem: Option<String>,
}

/// One full-throttle pull. Times are in the file's own time
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullInfo {
    /// From 1, for get_pull_curve
    pub number: usize,
    pub start_time: f64,
    pub end_time: f64,
    pub rpm_from: f64,
    pub rpm_to: f64,
    /// A measured gear (A, B, ...) or a gear of the car
    pub gear: Option<String>,
    pub kmh_per_1000_rpm: Option<f64>,
    /// A stable id of why the pull has no power: too_short, slip, no_ratio, no_car
    pub no_power_id: Option<String>,
    /// Why the pull has no power, in English
    pub no_power: Option<String>,
    pub peak_power: Option<PullPeak>,
    pub peak_torque: Option<PullPeak>,
}

/// A peak at the wheels, estimated
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullPeak {
    /// In `unit`: W for power, N·m for torque
    pub value: f64,
    pub unit: String,
    /// The same value in the unit the screen shows (hp or kW, lb·ft or N·m)
    pub display_value: f64,
    pub display_unit: String,
    pub rpm: f64,
    /// The peak is at the end of the pull, so the engine's own peak can be higher
    pub at_end_of_pull: bool,
}

/// One place where a formula is true: consecutive records, both ends included
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaceInfo {
    pub start_time: f64,
    pub end_time: f64,
    pub duration: f64,
    pub first_record: usize,
    pub last_record: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacesInfo {
    pub formula: String,
    /// In order of time
    pub places: Capped<PlaceInfo>,
    /// Records in the searched range where the formula is true
    pub records_true: usize,
    /// Records in the searched range
    pub records_searched: usize,
}

/// One channel over a range, in the log's own unit
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RangeStatsInfo {
    pub channel: String,
    pub unit: String,
    pub min: Option<f64>,
    pub mean: Option<f64>,
    pub max: Option<f64>,
    /// Last value minus first value
    pub change: Option<f64>,
    /// Finite samples in the range
    pub samples: usize,
    pub min_time: Option<f64>,
    pub min_record: Option<usize>,
    pub max_time: Option<f64>,
    pub max_record: Option<usize>,
    /// Why there are no figures (no channel, not one value per record, no finite sample)
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpectrumPeak {
    pub frequency_hz: f64,
    pub period_s: f64,
    pub amplitude: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpectrumInfo {
    pub channel: String,
    /// The unit of the amplitudes: the log's own unit of the channel
    pub unit: String,
    pub start_time: f64,
    pub end_time: f64,
    /// Why there is no spectrum: a stable id and English text
    pub refusal_id: Option<String>,
    pub refusal: Option<String>,
    /// Up to three peaks, largest first
    pub peaks: Vec<SpectrumPeak>,
    /// The smallest frequency difference the range can tell apart
    pub resolution_hz: Option<f64>,
    /// The highest frequency of the resampled grid
    pub nyquist_hz: Option<f64>,
    /// Above this frequency the channel may be held values (it updates slower than the grid)
    pub held_above_hz: Option<f64>,
    /// Frequency and amplitude, the largest amplitude of each bucket so a narrow peak survives
    pub frequencies_hz: Vec<f64>,
    pub amplitudes: Vec<f64>,
    pub downsampled: bool,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuneTableSummary {
    /// The constant name in the tune (veTable, afrTable1, ...)
    pub name: String,
    /// fuel, target or ignition
    pub kind: String,
    /// The channel the ECU looks the table up with on its load axis: MAP, TPS or the tune's name
    pub load: String,
    pub rpm_points: usize,
    pub load_points: usize,
    pub units: String,
    /// Set when this entry is an AFR target read as lambda: the stoichiometric ratio divided by
    pub as_lambda: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuneInfo {
    pub has_tune: bool,
    /// log (TunerStudio wrote it into the MLG: the tune the ECU ran) or file (an opened .msq)
    pub source: Option<String>,
    pub path: Option<String>,
    /// Speeduino, rusEFI or MegaSquirt; none when the table names are not known
    pub family: Option<String>,
    pub signature: Option<String>,
    pub firmware: Option<String>,
    pub write_date: Option<String>,
    pub stoich: Option<f64>,
    pub tables: Vec<TuneTableSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuneTableInfo {
    pub name: String,
    pub units: String,
    pub load: String,
    pub as_lambda: Option<f64>,
    /// RPM breakpoints, left to right
    pub rpm_axis: Vec<f64>,
    /// Load breakpoints, highest first, as TunerStudio shows them
    pub load_axis: Vec<f64>,
    /// One row per load breakpoint, in `load_axis` order
    pub values: Vec<Vec<f64>>,
}

/// Input of `run_table_generator` (also the MCP tool's parameters).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct TableRunParams {
    #[schemars(description = "lambda_delay, accel_enrich, fuel_correction or knock_map")]
    pub generator: String,
    #[schemars(
        description = "IDs of the loaded files to read (at most 8). Events from all of them go into one table on the first file's axes. A file whose axes are on another basis (another load, another unit, gauge against absolute pressure) is left out: its error starts with axes_basis_differs"
    )]
    pub file_ids: Vec<String>,
    #[schemars(
        description = "Optional role id -> channel name, for roles the suggestion got wrong (role ids are in the response). Each file keeps the suggestion for any role not named here, or whose channel it does not have"
    )]
    #[serde(default)]
    pub mapping: Option<HashMap<String, String>>,
    #[schemars(description = "Optional load axis: map or tps. Default: the suggestion")]
    #[serde(default)]
    pub load: Option<String>,
    #[schemars(
        description = "Optional generator parameters by key (the response lists every key and the value used)"
    )]
    #[serde(default)]
    pub params: Option<HashMap<String, serde_json::Value>>,
    #[schemars(
        description = "Fuel Correction and Knock Map: bin on this table of the first file's tune (from get_tune, e.g. veTable), one cell per breakpoint"
    )]
    #[serde(default)]
    pub axes_from_tune: Option<String>,
    #[schemars(
        description = "Fuel Correction and Knock Map: bin on the breakpoints of a table pasted as text from ECU software (tab or comma separated, axes in the first row and column)"
    )]
    #[serde(default)]
    pub pasted_table: Option<String>,
    #[schemars(description = "For pasted_table: load runs across the top. Default: guessed")]
    #[serde(default)]
    pub load_across_top: Option<bool>,
    #[schemars(
        description = "For a tune or pasted table: what its load breakpoints are in, relative to the load channel. auto (default: suggested from the data, as a paste does), same, kpa_abs_to_gauge, kpa_gauge_to_abs, psi_to_kpa or bar_to_kpa"
    )]
    #[serde(default)]
    pub load_unit_map: Option<String>,
    #[schemars(
        description = "Optional X (RPM) cell edges, ascending, instead of the generator's default"
    )]
    #[serde(default)]
    pub x_edges: Option<Vec<f64>>,
    #[schemars(
        description = "Optional Y cell edges, ascending, instead of the generator's default"
    )]
    #[serde(default)]
    pub y_edges: Option<Vec<f64>>,
    #[schemars(
        description = "Accel Enrichment and Fuel Correction: the lambda delay to use. gui (default: the Lambda Delay table in the app, if it has one), run (a Lambda Delay run on the same files), or none (a delay from RPM)"
    )]
    #[serde(default)]
    pub delay_table: Option<String>,
    #[schemars(
        description = "Fuel Correction: a formula; only samples where it is true are used. An invalid formula is an error"
    )]
    #[serde(default)]
    pub filter: Option<String>,
    #[schemars(
        description = "The measure to return (key from the response's measures). Default: the first"
    )]
    #[serde(default)]
    pub measure: Option<String>,
    #[schemars(description = "Return the events (accepted and rejected) with their measure value")]
    #[serde(default)]
    pub include_events: bool,
    #[schemars(description = "Most events to return (default 200, max 1000), in time order")]
    #[serde(default)]
    pub max_events: Option<usize>,
    #[schemars(
        description = "Also show this table in the app's tool, replacing the table there. Default false: the app is not changed"
    )]
    #[serde(default)]
    pub show: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextWithId {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeasureInfo {
    pub key: String,
    pub label: String,
    pub unit: String,
    /// How a cell combines its events: median, sum or max
    pub aggregate: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleMappingInfo {
    pub role: String,
    pub label: String,
    pub required: bool,
    pub channel: Option<String>,
    /// The suggestion's score for the chosen channel (higher is surer); none when named by the caller
    pub score: Option<i32>,
    /// The two best candidates were within 10 points: worth confirming
    pub tie: bool,
    pub from_caller: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRunInfo {
    pub file_id: String,
    pub name: String,
    pub mapping: Vec<RoleMappingInfo>,
    pub load: String,
    /// Why this file gave no events (the other files still count)
    pub error: Option<String>,
    pub events_found: usize,
    pub accepted: usize,
    /// Rejected events by reason id
    pub rejected: BTreeMap<String, usize>,
    /// Generators that gate each sample (Fuel Correction): running samples, used samples, and
    /// rejected samples by the first gate they failed
    pub samples_running: usize,
    pub samples_used: usize,
    pub sample_rejects: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
    pub filter: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxisInfo {
    pub label: String,
    pub unit: String,
    /// Cell edges, ascending; cell `i` is `edges[i]` to `edges[i + 1]`
    pub edges: Vec<f64>,
    /// The table breakpoints, one per cell, when the axis came from a table
    pub breakpoints: Vec<f64>,
    /// Values beyond the outer edges count toward the outer cells (as an ECU clamps a lookup)
    pub open_ends: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellFlagInfo {
    pub row: usize,
    pub col: usize,
    /// large_correction, removes_fuel_at_rich_target, high_injector_duty, low_fuel_pressure
    pub flags: Vec<String>,
}

/// One measure of a table, row-major: row r is Y cell r (lowest first), column c is X cell c.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableGridInfo {
    pub x_axis: AxisInfo,
    pub y_axis: AxisInfo,
    pub rows: usize,
    pub cols: usize,
    /// The cell value (median, sum or max), null for an empty cell
    pub values: Vec<Option<f64>>,
    /// Median absolute deviation of the cell's events, null for an empty cell or a sum / max
    pub mad: Vec<Option<f64>>,
    pub counts: Vec<usize>,
    /// empty, low, medium or high. Low cells are not used for a table (exports leave them blank)
    pub confidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableEventInfo {
    pub file_id: String,
    pub time: f64,
    pub rpm: f64,
    pub axis_value: f64,
    pub value: Option<f64>,
    pub reject: Option<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableRunInfo {
    pub generator: String,
    pub measure: MeasureInfo,
    pub measures: Vec<MeasureInfo>,
    /// `default` (from the first file's data), `edges` (given), `tune:<table>` or `pasted`
    pub axes_source: String,
    /// The load-axis unit map used for a tune or pasted table
    pub load_unit_map: Option<String>,
    /// gui, run or none: where the lambda delay came from (Accel Enrichment, Fuel Correction)
    pub delay_table: Option<String>,
    pub params: BTreeMap<String, String>,
    pub files: Vec<FileRunInfo>,
    pub grid: TableGridInfo,
    /// Fuel Correction cells a tuner should look at before using their value
    pub flagged_cells: Vec<CellFlagInfo>,
    pub events: Option<Capped<TableEventInfo>>,
    pub warnings: Vec<TextWithId>,
    pub shown: bool,
    pub computation_time_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct HistogramFilterParam {
    #[schemars(description = "Channel name")]
    pub channel: String,
    #[schemars(description = "Keep samples at or above this value")]
    #[serde(default)]
    pub min: Option<f64>,
    #[schemars(description = "Keep samples at or below this value")]
    #[serde(default)]
    pub max: Option<f64>,
}

/// Input of `get_histogram` (also the MCP tool's parameters).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct HistogramParams {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "X channel (log or computed)")]
    pub x: String,
    #[schemars(description = "Y channel (log or computed)")]
    pub y: String,
    #[schemars(description = "Optional Z channel: each cell then holds a statistic of Z")]
    #[serde(default)]
    pub z: Option<String>,
    #[schemars(description = "mean (default with z), min, max, or hits (default without z)")]
    #[serde(default)]
    pub stat: Option<String>,
    #[schemars(description = "Cells across X (4 to 64, default 32)")]
    #[serde(default)]
    pub columns: Option<usize>,
    #[schemars(description = "Cells up Y (4 to 64, default 32)")]
    #[serde(default)]
    pub rows: Option<usize>,
    #[schemars(
        description = "Optional [min, max] of X; samples outside are left out. Default: the data's range"
    )]
    #[serde(default)]
    pub x_range: Option<[f64; 2]>,
    #[schemars(
        description = "Optional [min, max] of Y; samples outside are left out. Default: the data's range"
    )]
    #[serde(default)]
    pub y_range: Option<[f64; 2]>,
    #[schemars(description = "Optional range filters, all must pass")]
    #[serde(default)]
    pub filters: Vec<HistogramFilterParam>,
    #[schemars(
        description = "Optional formula filter: only samples where it is true. An invalid formula is an error"
    )]
    #[serde(default)]
    pub filter: Option<String>,
    #[schemars(description = "Cells with fewer samples are left empty (default 1)")]
    #[serde(default)]
    pub min_hits: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistogramInfo {
    pub x_channel: String,
    pub x_unit: String,
    pub y_channel: String,
    pub y_unit: String,
    pub z_channel: Option<String>,
    pub z_unit: Option<String>,
    pub stat: String,
    pub rows: usize,
    pub cols: usize,
    /// Cell edges, ascending
    pub x_edges: Vec<f64>,
    pub y_edges: Vec<f64>,
    /// Row-major: row r is Y cell r (lowest first). Null for a cell under min_hits
    pub values: Vec<Option<f64>>,
    pub hits: Vec<u32>,
    /// Samples that landed in a cell
    pub samples: usize,
    pub records: usize,
    pub filter: Option<String>,
}

/// Health limits to check with, in the stored units; a field left out keeps the app's limit.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct HealthLimitsParam {
    /// % lean of the lambda target
    pub lean_pct: Option<f64>,
    /// % injector duty
    pub duty_pct: Option<f64>,
    /// % below the usual fuel pressure
    pub fuel_pressure_pct: Option<f64>,
    /// Degrees of knock retard
    pub knock_deg: Option<f64>,
    /// Coolant °C
    pub coolant_c: Option<f64>,
    /// Battery volts, low
    pub battery_low_v: Option<f64>,
    /// Battery volts, high
    pub battery_high_v: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GearInfo {
    pub id: String,
    pub name: String,
    /// km/h per 1000 RPM
    pub kmh_per_1000: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleInfo {
    pub id: String,
    pub name: String,
    /// With driver and fuel; 0 gives no power
    pub mass_kg: f64,
    /// Drag coefficient × frontal area; 0 leaves out air drag
    pub cda_m2: f64,
    /// Rolling resistance coefficient
    pub crr: f64,
    /// Engine, flywheel and clutch inertia, kg·m²
    pub inertia: f64,
    /// Drivetrain loss %; 0 gives no crank figure
    pub loss_pct: f64,
    pub gears: Vec<GearInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleDeletedInfo {
    pub deleted: String,
    /// Logs whose pull settings named the car (they now have no car)
    pub logs: Vec<String>,
}

/// One gear: `kmh_per_1000`, or the gearbox (`gear_ratio`, `final_drive`,
/// `tyre_circumference_mm`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GearParam {
    /// Name, e.g. "3". Default: the lowest number not in use
    pub name: Option<String>,
    /// km/h per 1000 RPM (0.5 to 200)
    pub kmh_per_1000: Option<f64>,
    /// Gearbox ratio of this gear (0.1 to 20)
    pub gear_ratio: Option<f64>,
    /// Final drive ratio (0.1 to 20)
    pub final_drive: Option<f64>,
    /// Tyre rolling circumference in mm (500 to 5000)
    pub tyre_circumference_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SaveVehicleParams {
    /// The id of the car to change (from list_vehicles). Leave out to add a car or to find it
    /// by name
    pub id: Option<String>,
    pub name: String,
    /// With driver and fuel, kg (0 to 60000)
    pub mass_kg: Option<f64>,
    /// Drag coefficient × frontal area, m² (0 to 20)
    pub cda_m2: Option<f64>,
    /// Rolling resistance coefficient (0 to 0.2; default 0.015)
    pub crr: Option<f64>,
    /// Engine, flywheel and clutch inertia, kg·m² (0 to 5; default 0.10)
    pub inertia: Option<f64>,
    /// Drivetrain loss % (0 to 50)
    pub loss_pct: Option<f64>,
    /// Every gear of the car, lowest first; replaces the gears when given. A gear with the
    /// name of a gear the car has keeps its id, so pulls set to it stay set
    pub gears: Option<Vec<GearParam>>,
    /// Change the car with this name when no id is given; without it a name in use is refused
    #[serde(default)]
    pub replace: bool,
}

/// Outside air for SAE correction.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WeatherParam {
    /// kPa (50 to 110)
    pub pressure_kpa: f64,
    /// °C (-40 to 60)
    pub temperature_c: f64,
    /// % (0 to 100)
    pub humidity_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PullGearParam {
    /// Pull number from find_pulls
    pub pull: usize,
    /// Gear id or name of the log's car; empty to let UltraLog find the gear
    pub gear: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct PullSetupParams {
    pub file_id: String,
    /// Car id or name from list_vehicles; empty for none
    pub vehicle: Option<String>,
    /// Unit of a speed channel that states none: kmh, mph or auto
    pub speed_unit: Option<String>,
    /// Channel per role (rpm, accelerator_pedal, tps, vehicle_speed, gear, fuel_cut,
    /// cut_active, barometer); an empty name means none
    pub channels: Option<BTreeMap<String, String>>,
    /// Full throttle in the throttle channel's unit (0 to 1000)
    pub full_throttle: Option<f64>,
    /// true: UltraLog finds full throttle itself again
    #[serde(default)]
    pub full_throttle_auto: bool,
    /// Outside air
    pub weather: Option<WeatherParam>,
    /// true: forget the outside air (and SAE correction)
    #[serde(default)]
    pub clear_weather: bool,
    /// Correct to SAE J1349 (needs weather)
    pub sae: Option<bool>,
    /// A gear per pull
    pub gears: Option<Vec<PullGearParam>>,
    /// less, normal or more (for every log)
    pub smoothing: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct LapLineParams {
    pub file_id: String,
    /// Latitude of a point on the track, decimal degrees
    pub lat: Option<f64>,
    /// Longitude of a point on the track, decimal degrees
    pub lon: Option<f64>,
    /// Or a time of the log, seconds
    pub time: Option<f64>,
    /// true: UltraLog places the line itself again
    #[serde(default)]
    pub auto: bool,
    /// A saved track's name: its line and splits
    pub track: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct LapSectorsParams {
    pub file_id: String,
    /// Sectors (1 to 10); the best lap is cut into equal sectors
    pub sectors: Option<usize>,
    /// The split to move (0 is the first split after the line)
    pub split: Option<usize>,
    /// Where to move it: latitude, longitude, or a time
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub time: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LapOverlayParams {
    pub file_id: String,
    /// A log channel (not computed)
    pub channel_name: String,
    /// Lap number of the first lap
    pub lap: usize,
    /// Lap number of the second lap: distance is along its path
    pub against: usize,
    /// Points per series (default 2000, at most 10000)
    pub max_points: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlaySeries {
    /// Metres along the second lap
    pub distance_m: Vec<f64>,
    pub values: Vec<f64>,
    pub total_samples: usize,
    pub downsampled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LapOverlayInfo {
    pub channel: String,
    /// The log's own unit
    pub unit: String,
    pub lap: usize,
    pub against: usize,
    pub lap_time_s: f64,
    pub against_time_s: f64,
    pub lap_values: OverlaySeries,
    pub against_values: OverlaySeries,
    /// Seconds the first lap is behind the second at each place (negative: ahead)
    pub delta_s: OverlaySeries,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacesMarkedInfo {
    pub places: usize,
    pub added: usize,
    /// Already marked with the same text
    pub already_marked: usize,
    /// Over the 100 per call or 500 per log
    pub over_limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackSavedInfo {
    pub name: String,
    pub replaced: bool,
    pub splits: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StarterPlotInfo {
    pub title: String,
    /// Raw channel names
    pub channels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StarterViewInfo {
    /// overview, fuel, boost, ignition, temperatures or track
    pub id: String,
    pub name: String,
    pub plots: Vec<StarterPlotInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewAppliedInfo {
    /// Channels added (a compared log's partners not counted)
    pub added: usize,
    /// Channels of the view the log does not have
    pub missing: Vec<String>,
    /// Channels left out because a plot or the tab was full
    pub over_capacity: usize,
    pub tab: TabInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlotInfo {
    /// Index for set_same_scale
    pub index: usize,
    pub name: String,
    pub same_scale: bool,
    pub channels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompareInfo {
    pub file_id: String,
    pub name: String,
    /// B or C (the tab's own file is A)
    pub role: String,
    /// Seconds added to this log's times to place them on the tab's time axis
    pub offset_s: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabInfo {
    /// The tab's own file (log A)
    pub file_id: String,
    pub stacked: bool,
    /// Single mode's Same scale (stacked plots have their own)
    pub same_scale: bool,
    /// Stacked mode: the plots, top first
    pub plots: Vec<PlotInfo>,
    pub compared: Vec<CompareInfo>,
    /// The range selected for statistics and the Frequency window, in tab time
    pub stats_range: Option<(f64, f64)>,
}

/// Estimated power (W) and torque (N·m) at the wheels, in 50 RPM steps
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullCurveInfo {
    pub number: usize,
    pub rpm: Vec<f64>,
    pub wheel_power: Vec<f64>,
    pub power_unit: String,
    pub torque: Vec<f64>,
    pub torque_unit: String,
    /// The power unit the screen shows, and its value of 1 W
    pub display_power_unit: String,
    pub display_power_per_watt: f64,
    /// The torque unit the screen shows, and its value of 1 N·m
    pub display_torque_unit: String,
    pub display_torque_per_newton_metre: f64,
    /// What the figures depend on
    pub notes: Vec<String>,
}

/// Information about a computed channel template
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputedChannelInfo {
    pub id: String,
    pub name: String,
    pub formula: String,
    pub unit: String,
    pub description: String,
}

/// A detected peak in the data
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Peak {
    pub time: f64,
    pub value: f64,
    pub prominence: f64,
}

impl IpcResponse {
    /// Create a simple OK response
    pub fn ok() -> Self {
        Self::Ok(Some(ResponseData::Ack))
    }

    /// Create an OK response with data
    pub fn ok_with_data(data: ResponseData) -> Self {
        Self::Ok(Some(data))
    }

    /// Create an error response
    pub fn error(message: impl Into<String>) -> Self {
        Self::Error {
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capped_lists_say_what_was_cut() {
        let c = Capped::first((0..10).collect::<Vec<_>>(), 3);
        assert_eq!((c.items, c.total, c.truncated), (vec![0, 1, 2], 10, true));
        let c = Capped::first(vec![1, 2], 3);
        assert_eq!((c.items.len(), c.total, c.truncated), (2, 2, false));
        assert_eq!(resolve_cap(None, 200, 500), 200);
        assert_eq!(resolve_cap(Some(0), 200, 500), 1);
        assert_eq!(resolve_cap(Some(9999), 200, 500), 500);
    }

    /// Step 1 timing (R12): Fuel Correction on the 224k-row Haltech log and the largest
    /// spectrum the view accepts, run the way an MCP handler would on the GUI thread.
    /// `cargo test --release --lib mcp_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn mcp_timing() {
        use crate::analysis::tables::{
            GeneratorContext, GeneratorKind, channel_map::suggest_mapping, fuel_correction,
        };
        use std::time::Instant;
        let path = "exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv";
        let crate::state::LoadResult::Success(file) =
            crate::app::UltraLogApp::load_file_sync(std::path::PathBuf::from(path))
        else {
            panic!("{path} does not load");
        };
        let log = &file.log;
        for kind in [
            GeneratorKind::LambdaDelay,
            GeneratorKind::AccelEnrich,
            GeneratorKind::FuelCorrection,
            GeneratorKind::KnockMap,
        ] {
            let generator = kind.create();
            let start = Instant::now();
            let mut mapping = suggest_mapping(log, &generator.roles(), None).mapping;
            if kind == GeneratorKind::FuelCorrection {
                fuel_correction::prefer_channels(log, &mut mapping);
            }
            let axes = generator.default_axes(log, &mapping);
            let ctx = GeneratorContext {
                delay_table: None,
                keep: None,
            };
            let result = generator.analyze(log, "x", &mapping, &axes, &ctx);
            println!(
                "{:?}: {} records, {:.0} ms, {}",
                kind,
                log.record_count(),
                start.elapsed().as_secs_f64() * 1000.0,
                match &result {
                    Ok((events, _)) => format!("{} events", events.len()),
                    Err(e) => format!("error {e:?}"),
                }
            );
        }
        let n = crate::analysis::spectrum::MAX_POINTS - 1000;
        let times: Vec<f64> = (0..n).map(|i| i as f64 * 0.001).collect();
        let values: Vec<f64> = times
            .iter()
            .map(|t| (t * 2.0 * std::f64::consts::PI * 1.5).sin())
            .collect();
        let start = Instant::now();
        let spectrum = crate::analysis::spectrum::spectrum(&times, &values, |v| v);
        println!(
            "spectrum: {n} samples, {:.0} ms, ok = {}",
            start.elapsed().as_secs_f64() * 1000.0,
            spectrum.is_ok()
        );
    }

    /// The largest 4.0.0 responses on the biggest Haltech fixture pass the byte guard.
    #[test]
    fn health_and_pulls_responses_fit_the_guard() {
        let mut app = crate::app::UltraLogApp::default();
        let path = "exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv";
        let crate::state::LoadResult::Success(file) =
            crate::app::UltraLogApp::load_file_sync(std::path::PathBuf::from(path))
        else {
            panic!("{path} does not load");
        };
        app.files.push(*file);
        assert_response_fits("health", &app.health_info(0, None).unwrap());
        let pulls = app.pulls_info(0);
        assert_response_fits("pulls", &pulls);
        if !pulls.pulls.is_empty() {
            // Without a car the curve is an error, which is small
            let _ = app.pull_curve_info(0, 1);
        }
    }

    // ========================================================================
    // IPC Command Serialization Tests
    // ========================================================================

    #[test]
    fn test_ping_command_roundtrip() {
        let cmd = IpcCommand::Ping;
        let json = serde_json::to_string(&cmd).unwrap();
        let parsed: IpcCommand = serde_json::from_str(&json).unwrap();
        assert!(matches!(parsed, IpcCommand::Ping));
    }

    #[test]
    fn test_get_state_command_roundtrip() {
        let cmd = IpcCommand::GetState;
        let json = serde_json::to_string(&cmd).unwrap();
        let parsed: IpcCommand = serde_json::from_str(&json).unwrap();
        assert!(matches!(parsed, IpcCommand::GetState));
    }

    #[test]
    fn test_load_file_command_roundtrip() {
        let cmd = IpcCommand::LoadFile {
            path: "/path/to/file.csv".to_string(),
        };
        let json = serde_json::to_string(&cmd).unwrap();
        let parsed: IpcCommand = serde_json::from_str(&json).unwrap();
        if let IpcCommand::LoadFile { path } = parsed {
            assert_eq!(path, "/path/to/file.csv");
        } else {
            panic!("Expected LoadFile command");
        }
    }

    #[test]
    fn test_get_channel_data_with_time_range() {
        let cmd = IpcCommand::GetChannelData {
            file_id: "0".to_string(),
            channel_name: "RPM".to_string(),
            time_range: Some((10.0, 20.0)),
            max_points: Some(500),
        };
        let json = serde_json::to_string(&cmd).unwrap();
        let parsed: IpcCommand = serde_json::from_str(&json).unwrap();
        if let IpcCommand::GetChannelData {
            file_id,
            channel_name,
            time_range,
            max_points,
        } = parsed
        {
            assert_eq!(file_id, "0");
            assert_eq!(channel_name, "RPM");
            assert_eq!(time_range, Some((10.0, 20.0)));
            assert_eq!(max_points, Some(500));
        } else {
            panic!("Expected GetChannelData command");
        }
    }

    #[test]
    fn test_get_channel_data_without_time_range() {
        let cmd = IpcCommand::GetChannelData {
            file_id: "0".to_string(),
            channel_name: "Boost".to_string(),
            time_range: None,
            max_points: None,
        };
        let json = serde_json::to_string(&cmd).unwrap();
        let parsed: IpcCommand = serde_json::from_str(&json).unwrap();
        if let IpcCommand::GetChannelData {
            file_id,
            channel_name,
            time_range,
            max_points,
        } = parsed
        {
            assert_eq!(file_id, "0");
            assert_eq!(channel_name, "Boost");
            assert!(time_range.is_none());
            assert!(max_points.is_none());
        } else {
            panic!("Expected GetChannelData command");
        }
    }

    #[test]
    fn test_create_computed_channel_command() {
        let cmd = IpcCommand::CreateComputedChannel {
            name: "Boost PSI".to_string(),
            formula: "Manifold_Pressure_kPa / 6.895".to_string(),
            unit: "PSI".to_string(),
            description: Some("Boost in PSI".to_string()),
        };
        let json = serde_json::to_string(&cmd).unwrap();
        let parsed: IpcCommand = serde_json::from_str(&json).unwrap();
        if let IpcCommand::CreateComputedChannel {
            name,
            formula,
            unit,
            description,
        } = parsed
        {
            assert_eq!(name, "Boost PSI");
            assert_eq!(formula, "Manifold_Pressure_kPa / 6.895");
            assert_eq!(unit, "PSI");
            assert_eq!(description, Some("Boost in PSI".to_string()));
        } else {
            panic!("Expected CreateComputedChannel command");
        }
    }

    #[test]
    fn test_play_command_with_speed() {
        let cmd = IpcCommand::Play { speed: Some(2.0) };
        let json = serde_json::to_string(&cmd).unwrap();
        let parsed: IpcCommand = serde_json::from_str(&json).unwrap();
        if let IpcCommand::Play { speed } = parsed {
            assert_eq!(speed, Some(2.0));
        } else {
            panic!("Expected Play command");
        }
    }

    #[test]
    fn test_find_peaks_command() {
        let cmd = IpcCommand::FindPeaks {
            file_id: "0".to_string(),
            channel_name: "RPM".to_string(),
            min_prominence: Some(100.0),
        };
        let json = serde_json::to_string(&cmd).unwrap();
        let parsed: IpcCommand = serde_json::from_str(&json).unwrap();
        if let IpcCommand::FindPeaks {
            file_id,
            channel_name,
            min_prominence,
        } = parsed
        {
            assert_eq!(file_id, "0");
            assert_eq!(channel_name, "RPM");
            assert_eq!(min_prominence, Some(100.0));
        } else {
            panic!("Expected FindPeaks command");
        }
    }

    // ========================================================================
    // IPC Response Serialization Tests
    // ========================================================================

    #[test]
    fn test_ok_response_roundtrip() {
        let resp = IpcResponse::ok();
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: IpcResponse = serde_json::from_str(&json).unwrap();
        assert!(matches!(parsed, IpcResponse::Ok(Some(ResponseData::Ack))));
    }

    #[test]
    fn test_error_response_roundtrip() {
        let resp = IpcResponse::error("Something went wrong");
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: IpcResponse = serde_json::from_str(&json).unwrap();
        if let IpcResponse::Error { message } = parsed {
            assert_eq!(message, "Something went wrong");
        } else {
            panic!("Expected Error response");
        }
    }

    #[test]
    fn test_pong_response_roundtrip() {
        let resp = IpcResponse::ok_with_data(ResponseData::Pong);
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: IpcResponse = serde_json::from_str(&json).unwrap();
        assert!(matches!(parsed, IpcResponse::Ok(Some(ResponseData::Pong))));
    }

    #[test]
    fn test_channel_data_response_roundtrip() {
        let resp = IpcResponse::ok_with_data(ResponseData::ChannelData {
            times: vec![0.0, 0.1, 0.2, 0.3],
            values: vec![1000.0, 1500.0, 2000.0, 2500.0],
            total_samples: 4,
            downsampled: false,
        });
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: IpcResponse = serde_json::from_str(&json).unwrap();
        if let IpcResponse::Ok(Some(ResponseData::ChannelData {
            times,
            values,
            total_samples,
            downsampled,
        })) = parsed
        {
            assert_eq!(times, vec![0.0, 0.1, 0.2, 0.3]);
            assert_eq!(values, vec![1000.0, 1500.0, 2000.0, 2500.0]);
            assert_eq!(total_samples, 4);
            assert!(!downsampled);
        } else {
            panic!("Expected ChannelData response");
        }
    }

    #[test]
    fn test_stats_response_roundtrip() {
        let stats = ChannelStats {
            min: 800.0,
            max: 7500.0,
            mean: 3500.0,
            std_dev: 1200.0,
            median: 3200.0,
            count: 1000,
            min_time: 5.2,
            max_time: 42.8,
            change: None,
        };
        let resp = IpcResponse::ok_with_data(ResponseData::Stats(stats));
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: IpcResponse = serde_json::from_str(&json).unwrap();
        if let IpcResponse::Ok(Some(ResponseData::Stats(s))) = parsed {
            assert_eq!(s.min, 800.0);
            assert_eq!(s.max, 7500.0);
            assert_eq!(s.mean, 3500.0);
            assert_eq!(s.count, 1000);
        } else {
            panic!("Expected Stats response");
        }
    }

    #[test]
    fn test_app_state_response_roundtrip() {
        let state = AppState {
            files: vec![FileInfo {
                id: "0".to_string(),
                path: "/path/to/log.csv".to_string(),
                name: "log.csv".to_string(),
                ecu_type: "Haltech".to_string(),
                channel_count: 50,
                record_count: 10000,
                duration: 120.5,
                sample_rate: 100.0,
                time_unit_assumed: Some("ms".to_string()),
                tune: None,
            }],
            active_file: Some("0".to_string()),
            selected_channels: vec![SelectedChannelInfo {
                file_id: "0".to_string(),
                channel_name: "RPM".to_string(),
                color: "#FF0000".to_string(),
            }],
            cursor_time: Some(15.5),
            visible_time_range: Some((10.0, 30.0)),
            is_playing: false,
            view_mode: "chart".to_string(),
            tabs: Vec::new(),
        };
        let resp = IpcResponse::ok_with_data(ResponseData::State(state));
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: IpcResponse = serde_json::from_str(&json).unwrap();
        if let IpcResponse::Ok(Some(ResponseData::State(s))) = parsed {
            assert_eq!(s.files.len(), 1);
            assert_eq!(s.files[0].name, "log.csv");
            assert_eq!(s.selected_channels.len(), 1);
            assert_eq!(s.cursor_time, Some(15.5));
            assert!(!s.is_playing);
        } else {
            panic!("Expected State response");
        }
    }

    #[test]
    fn test_correlation_response_roundtrip() {
        let resp = IpcResponse::ok_with_data(ResponseData::Correlation {
            coefficient: 0.87,
            interpretation: "Strong positive correlation".to_string(),
        });
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: IpcResponse = serde_json::from_str(&json).unwrap();
        if let IpcResponse::Ok(Some(ResponseData::Correlation {
            coefficient,
            interpretation,
        })) = parsed
        {
            assert!((coefficient - 0.87).abs() < 0.001);
            assert_eq!(interpretation, "Strong positive correlation");
        } else {
            panic!("Expected Correlation response");
        }
    }

    #[test]
    fn test_peaks_response_roundtrip() {
        let peaks = vec![
            Peak {
                time: 10.5,
                value: 7200.0,
                prominence: 500.0,
            },
            Peak {
                time: 25.3,
                value: 7500.0,
                prominence: 800.0,
            },
        ];
        let resp = IpcResponse::ok_with_data(ResponseData::Peaks {
            peaks,
            total_peaks: 2,
            truncated: false,
        });
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: IpcResponse = serde_json::from_str(&json).unwrap();
        if let IpcResponse::Ok(Some(ResponseData::Peaks {
            peaks: p,
            total_peaks,
            truncated,
        })) = parsed
        {
            assert_eq!(p.len(), 2);
            assert_eq!(p[0].time, 10.5);
            assert_eq!(p[1].value, 7500.0);
            assert_eq!(total_peaks, 2);
            assert!(!truncated);
        } else {
            panic!("Expected Peaks response");
        }
    }

    #[test]
    fn test_truncated_peaks_response_reports_the_true_total() {
        // A truncated list must not be indistinguishable from a complete one:
        // a caller counting events off `peaks.len()` alone would read exactly
        // MAX_PEAKS and believe the channel had no more.
        let peaks: Vec<Peak> = (0..MAX_PEAKS)
            .map(|i| Peak {
                time: i as f64,
                value: 1000.0 + i as f64,
                prominence: 50.0,
            })
            .collect();
        let resp = IpcResponse::ok_with_data(ResponseData::Peaks {
            peaks,
            total_peaks: 41_337,
            truncated: true,
        });
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: IpcResponse = serde_json::from_str(&json).unwrap();
        let IpcResponse::Ok(Some(ResponseData::Peaks {
            peaks,
            total_peaks,
            truncated,
        })) = parsed
        else {
            panic!("Expected Peaks response");
        };
        assert_eq!(peaks.len(), MAX_PEAKS);
        assert_eq!(total_peaks, 41_337);
        assert!(truncated);
    }

    // ========================================================================
    // JSON Format Compatibility Tests
    // ========================================================================

    #[test]
    fn test_command_json_format_is_stable() {
        // Ensure the JSON format is what MCP clients expect
        let cmd = IpcCommand::LoadFile {
            path: "/test.csv".to_string(),
        };
        let json = serde_json::to_string(&cmd).unwrap();
        // Should use tagged enum format
        assert!(json.contains("\"type\":\"LoadFile\""));
        assert!(json.contains("\"payload\""));
        assert!(json.contains("\"/test.csv\""));
    }

    #[test]
    fn test_response_json_format_is_stable() {
        // Ensure the JSON format is what MCP clients expect
        let resp = IpcResponse::ok();
        let json = serde_json::to_string(&resp).unwrap();
        // Should use tagged enum format
        assert!(json.contains("\"status\":\"Ok\""));

        let err = IpcResponse::error("test error");
        let json = serde_json::to_string(&err).unwrap();
        assert!(json.contains("\"status\":\"Error\""));
        assert!(json.contains("\"test error\""));
    }

    #[test]
    fn test_command_can_be_parsed_from_external_json() {
        // Test parsing JSON that might come from an external MCP client.
        // `max_points` is absent here on purpose: it is `#[serde(default)]`, so
        // a payload written before the sample budget existed still parses.
        let json = r#"{"type":"GetChannelData","payload":{"file_id":"0","channel_name":"RPM","time_range":[0.0,10.0]}}"#;
        let cmd: IpcCommand = serde_json::from_str(json).unwrap();
        if let IpcCommand::GetChannelData {
            file_id,
            channel_name,
            time_range,
            max_points,
        } = cmd
        {
            assert_eq!(file_id, "0");
            assert_eq!(channel_name, "RPM");
            assert_eq!(time_range, Some((0.0, 10.0)));
            assert!(max_points.is_none(), "Omitted max_points must default");
        } else {
            panic!("Expected GetChannelData command");
        }
    }

    #[test]
    fn test_resolve_max_points_clamps_into_supported_range() {
        assert_eq!(resolve_max_points(None), DEFAULT_MAX_POINTS);
        assert_eq!(resolve_max_points(Some(750)), 750);
        assert_eq!(resolve_max_points(Some(0)), 1, "Zero would return no data");
        assert_eq!(resolve_max_points(Some(usize::MAX)), MAX_POINTS_LIMIT);
        assert_eq!(resolve_max_points(Some(MAX_POINTS_LIMIT)), MAX_POINTS_LIMIT);
    }
}

/// The laps of a log for MCP `get_laps`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LapsInfo {
    /// Where the line comes from: `auto`, `user`, a saved track's name, or `none`
    pub line: String,
    pub laps: Vec<LapRow>,
    pub best_lap: Option<usize>,
    pub theoretical_best_s: Option<f64>,
    /// Laps the logger itself counted, when the log has a lap number channel
    pub logger_laps: Option<usize>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LapRow {
    /// `out`, `full` or `in`
    pub kind: String,
    /// 1, 2, ... for full laps; 0 for out and in laps
    pub number: usize,
    pub start_s: f64,
    pub time_s: f64,
    pub sectors_s: Vec<Option<f64>>,
    /// The car stopped during the lap; never the best lap
    pub stopped: bool,
}

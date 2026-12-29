//! Main application module for UltraLog.
//!
//! This module contains the core application state and the main eframe::App
//! implementation. UI rendering is delegated to the `ui` submodules.

use eframe::egui;
use encoding_rs::{UTF_16BE, UTF_16LE};
use memmap2::Mmap;
use rust_i18n::t;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use crate::analysis::{AnalysisResult, AnalyzerRegistry};
use crate::analytics;
use crate::computed::{ComputedChannel, ComputedChannelLibrary, FormulaEditorState};
use crate::i18n::Language;
use crate::ipc::IpcServer;
use crate::layouts::{ApplyReport, LayoutChannel, LayoutPlot, PlotLayout, PlotLayoutLibrary};
use crate::mcp::{DEFAULT_MCP_PORT, McpServerHandle, start_mcp_server};
use crate::parsers::{
    Aim, BlueDriver, DynamicEfi, EcuMaster, EcuType, Emerald, Generic, Haltech, Link, Locomotive,
    MegaSquirt, Mhd, MotorsportElectronics, Msl, Parseable, RaceChrono, RomRaider, Speeduino,
    Tactrix, Torque, Woolich,
};
use crate::settings::UserSettings;
use crate::state::{
    ActivePanel, ActiveTool, CacheKey, ChannelExtrema, DownsampleCache, FontScale, LoadOrigin,
    LoadResult, LoadedFile, LoadingState, LogRole, MAX_CHANNELS, MAX_CHANNELS_PER_PLOT,
    MAX_PLOT_AREAS, MAX_TOTAL_CHANNELS, MIN_PLOT_HEIGHT, PlotArea, ScatterHistogramCache,
    ScatterPlotConfig, ScatterPlotState, SelectedChannel, Tab, TileProviderId, Toast, ToastAction,
    ToastType,
};
use crate::ui::table_generator::TableGeneratorState;
use crate::ui::undo::{TabView, UndoSnapshot};
use crate::units::UnitPreferences;
use crate::updater::{DownloadResult, UpdateCheckResult, UpdateState};

// ============================================================================
// Main Application State
// ============================================================================

/// Main application state for UltraLog
pub struct UltraLogApp {
    /// List of loaded log files
    pub(crate) files: Vec<LoadedFile>,
    /// Currently selected file index (matches active tab's file)
    pub(crate) selected_file: Option<usize>,
    /// The toast queue, oldest first (E1). Read it in tests through `last_toast`.
    pub(crate) toasts: std::collections::VecDeque<crate::state::Toast>,
    next_toast_id: u64,
    /// Files that did not load, oldest first (E2). Session-only.
    pub(crate) failed_loads: Vec<crate::state::FailedLoad>,
    /// The undo slot (see `ui::undo`).
    pub(crate) undo: Option<crate::ui::undo::PendingUndo>,
    pub(crate) next_undo_id: u64,
    /// Tunes dropped together with a log: (the log, the tune). Each is attached when its log
    /// has loaded, never to another one (tune T7).
    pending_tunes: Vec<(PathBuf, PathBuf)>,
    /// File names of dropped tunes that went to no log, until the warning is shown
    /// (`report_tunes_not_attached`).
    tunes_not_attached: Vec<String>,
    /// Channel for receiving loaded files from background thread
    load_receiver: Option<Receiver<LoadResult>>,
    /// Files queued to load once the current background load finishes.
    /// Starting a second load while one is in flight would drop the first
    /// receiver and silently lose its result.
    pending_loads: Vec<PathBuf>,
    /// Files loaded since the load queue was last empty: the loading tab's "2 of 4".
    load_batch_done: usize,
    /// The files the user opened last, newest first (`UserSettings::recent_files`).
    pub(crate) recent_files: Vec<PathBuf>,
    /// Which recent files are gone, as a worker thread last found them.
    pub(crate) recent_missing: crate::ui::empty_state::MissingFiles,
    /// How the tool row was drawn last frame (tabs, or one menu per group when narrow).
    pub(crate) tool_row_layout: Option<crate::ui::tool_switcher::RowLayout>,
    /// Help → Keyboard shortcuts is open
    pub(crate) show_shortcuts: bool,
    /// Help → What moved is open (`ui::what_moved`).
    pub(crate) show_what_moved: bool,
    /// Follow: the view goes with the cursor in this frame (`begin_follow_frame`)
    pub(crate) follow_now: bool,
    /// Playback was running in the last chart frame (a new Play ends a Follow pause)
    pub(crate) was_playing: bool,
    /// The tab whose chart was drawn last, and whether this frame is its first
    pub(crate) chart_drawn_tab: Option<u64>,
    pub(crate) chart_fresh_tab: bool,
    /// Where the plots start, below the chart toolbar (screen y)
    pub(crate) chart_top: f32,
    /// *Select range*: the next drag on a plot selects a range without Shift
    pub(crate) range_armed: bool,
    /// The last closed tab, for *Reopen closed tab*. It is outside `tabs`, so nothing remaps
    /// it: it is dropped when a file is removed, a computed channel is removed or a time
    /// unit is switched.
    pub(crate) closed_tab: Option<Box<Tab>>,
    /// Right-click on a plot: the time under the pointer, for the menu's items
    pub(crate) plot_menu_time: Option<f64>,
    /// *Start range here* was chosen at this time; *End range here* closes the range
    /// With the id of its tab: it is in that tab's time.
    pub(crate) range_anchor: Option<(u64, f64)>,
    /// The range the plots show in this frame (`zoom_to_range` taken at the frame's start)
    pub(crate) zoom_now: Option<(f64, f64)>,
    /// The Follow button asked for the view to go to the cursor in the next frame
    pub(crate) follow_request: bool,
    /// What a log the user opens shows first (Settings → Logs)
    pub(crate) open_with: crate::settings::OpenWith,
    /// Starred channels, by the log's own channel name
    pub(crate) favourite_channels: std::collections::BTreeSet<String>,
    /// One-line channel cards
    pub(crate) compact_cards: bool,
    /// Logs of the load batch in progress that opened with the Overview view, and the
    /// channels and the view before of the last one (for the one toast at the end)
    pub(crate) overview_batch: Vec<(u64, usize, u64)>,
    /// Edit > Find was clicked: the find box takes the focus on the next frame
    pub(crate) pending_find_focus: bool,
    /// The text in the Settings panel's filter box
    pub(crate) settings_filter: String,
    /// Side-panel sections the user opened or closed (`components::Section`). Saved.
    pub(crate) open_sections: crate::ui::components::SectionStates,
    /// Loads asked for through MCP: they are not listed as recent, because no MCP tool may
    /// change `UserSettings`.
    pub(crate) loads_not_recent: Vec<PathBuf>,
    /// The file the background load is reading, if any.
    loading_path: Option<PathBuf>,
    /// "Open file…" requests from a tab's Compare row: (path, `Tab::id`). When that file
    /// finishes loading, it becomes log B of that tab (if the tab is still open).
    pending_compare: Vec<(PathBuf, u64)>,
    /// Current loading state
    pub(crate) loading_state: LoadingState,
    /// Min/max of each channel's finite values with their records, for the chart's
    /// y scale and the channel cards. `None` is cached for a non-empty channel with no
    /// finite value. Keyed by index: see the cache invalidation contract in CLAUDE.md.
    pub(crate) minmax_cache: HashMap<CacheKey, Option<ChannelExtrema>>,
    /// Last X-axis bounds shown by each plot area. Used to slice raw data to
    /// the visible viewport before LTTB-downsampling, so chart detail scales
    /// with zoom level instead of being fixed at MAX_CHART_POINTS over the
    /// full log range. Keyed by plot_area_id (0 in single-plot mode).
    pub(crate) chart_last_x_bounds: HashMap<usize, (f64, f64)>,
    /// Range statistics per channel and range. Keyed by index: clear it wherever
    /// `downsample_cache` is cleared.
    pub(crate) range_stats_cache:
        HashMap<crate::ui::range_stats::RangeStatsKey, Option<crate::range_stats::RangeStats>>,
    /// A Shift+drag range selection in progress.
    pub(crate) range_drag: Option<crate::ui::range_stats::RangeDrag>,
    /// Markers per log, keyed by content (`ui::markers`).
    pub(crate) markers: HashMap<String, crate::markers::MarkerLibrary>,
    /// Where markers are saved. `None` (the default, and every test) keeps them in memory.
    pub(crate) markers_dir: Option<PathBuf>,
    pub(crate) marker_edit: Option<crate::ui::markers::MarkerEdit>,
    /// The last markers deleted and the log they were on, for undo.
    pub(crate) deleted_markers: Option<(String, Vec<crate::markers::Marker>)>,
    pub(crate) pending_marker_import: Option<crate::ui::markers::PendingImport>,
    /// Request to show exactly this range on every plot at the next frame.
    pub(crate) zoom_to_range: Option<(f64, f64)>,
    /// Cached downsampled chart points per (file_index, channel_index),
    /// tagged with the viewport key they were computed for. Avoids re-running
    /// the O(samples) downsample every frame; recomputed only when the
    /// quantized viewport changes. Must be cleared whenever underlying
    /// channel data changes (file removal, computed-channel edits).
    pub(crate) downsample_cache: DownsampleCache,
    /// Cached scatter-plot heatmap histograms. Cleared on file removal.
    pub(crate) scatter_histogram_cache: ScatterHistogramCache,
    /// Binned histogram grids (`HistogramCacheKey` -> bins). Keyed by channel index:
    /// cleared wherever `scatter_histogram_cache` is (cache invalidation contract).
    pub(crate) histogram_grid_cache: crate::state::HistogramGridCache,
    /// Current cursor position in seconds (timeline feature)
    pub(crate) cursor_time: Option<f64>,
    /// Total time range across all loaded files (min, max)
    pub(crate) time_range: Option<(f64, f64)>,
    /// Current data record index at cursor position
    pub(crate) cursor_record: Option<usize>,
    // === View Options ===
    /// When true, keep cursor centered and pan graph during scrubbing
    pub(crate) cursor_tracking: bool,
    /// Visible time window width in seconds (for cursor tracking mode).
    /// This is the user-set value bound to the Window slider in Settings —
    /// transient zoom interactions don't touch it.
    pub(crate) view_window_seconds: f64,
    /// Live render width used by the chart in cursor-tracking mode. Starts
    /// at `view_window_seconds` and is updated by zoom interactions
    /// (pinch, cmd+wheel, scroll-to-zoom) without persisting back to the
    /// slider; the slider write-path resets it back to the new setting.
    pub(crate) current_view_window: f64,
    // === Playback ===
    /// Whether playback is active
    pub(crate) is_playing: bool,
    /// Last frame time for calculating delta
    pub(crate) last_frame_time: Option<std::time::Instant>,
    /// Playback speed multiplier (1.0 = real-time)
    pub(crate) playback_speed: f64,
    // === Accessibility ===
    /// When true, use colorblind-friendly color palette
    pub(crate) color_blind_mode: bool,
    /// Ultra intensity, 0..=100 (35 = Night Drive)
    pub(crate) ultra_intensity: u8,
    /// High contrast theme; locks the intensity effects off
    pub(crate) high_contrast: bool,
    // === Export ===
    /// ExportDialog choices, remembered across sessions.
    pub(crate) export_choice: crate::ui::export_sheet::ExportChoice,
    pub(crate) show_export_dialog: bool,
    pub(crate) show_about: bool,
    // === Theme ===
    /// Live Night Drive tokens, rebuilt by `sync_theme` when a theme setting changes.
    pub(crate) tokens: crate::ui::theme::Tokens,
    /// Settings the current `tokens` were built from (`None` until the first install).
    applied_theme: Option<crate::ui::theme::ThemeSettings>,
    /// Incremented on every theme install; caches of derived colours key on it.
    pub(crate) theme_generation: u64,
    /// Font scale the installed text styles were built for (`None` until the first install).
    applied_font_scale: Option<FontScale>,
    /// Language the installed fonts were built for; only `ja` / `zh-CN` load a system CJK font.
    applied_font_language: Option<crate::i18n::Language>,
    /// When true, normalize field names to standard names
    pub(crate) field_normalization: bool,
    // === Chart View State ===
    /// Initial view window in seconds (shown before user interacts with chart)
    pub(crate) initial_view_seconds: f64,
    /// When true, scroll wheel zooms chart directly instead of panning
    pub(crate) scroll_to_zoom: bool,
    /// When true, draw the chart background grid
    pub(crate) show_grid: bool,
    /// When true, the chart shows a line and a value box at the mouse pointer
    pub(crate) hover_readout: bool,
    /// Grid line opacity (0..=255) used as the alpha of the base grid color
    pub(crate) grid_opacity: u8,
    // === Unit Preferences ===
    /// User preferences for display units
    pub(crate) unit_preferences: UnitPreferences,
    /// User preference for UI font size scaling
    pub(crate) font_scale: FontScale,
    // === Custom Field Normalization ===
    /// Custom user-defined field name mappings (source name -> normalized name)
    pub(crate) custom_normalizations: HashMap<String, String>,
    /// Whether to show the normalization editor window
    pub(crate) show_normalization_editor: bool,
    /// Channel names form: give the "Show as" field the focus on the next draw
    pub(crate) norm_editor_focus_target: bool,
    /// Channel names form: the channel's name in the log
    pub(crate) norm_editor_custom_source: String,
    /// Channel names form: the name to show
    pub(crate) norm_editor_custom_target: String,
    // === Tool/View Selection ===
    /// Currently active tool/view
    pub(crate) active_tool: ActiveTool,
    // === Panel Selection ===
    /// Currently active side panel (activity bar selection)
    pub(crate) active_panel: ActivePanel,
    // === Tab Management ===
    /// Open tabs (one per log file being viewed)
    pub(crate) tabs: Vec<Tab>,
    /// Index of the currently active tab
    pub(crate) active_tab: Option<usize>,
    // === Auto-Update ===
    /// Current state of the update checker
    pub(crate) update_state: UpdateState,
    /// Receiver for update check results from background thread
    update_check_receiver: Option<Receiver<UpdateCheckResult>>,
    /// Receiver for download results from background thread
    update_download_receiver: Option<Receiver<DownloadResult>>,
    /// Whether to show the update available dialog
    pub(crate) show_update_dialog: bool,
    /// User preference: check for updates on startup
    pub(crate) auto_check_updates: bool,
    /// Whether the startup check has been performed
    startup_check_done: bool,
    /// The running update check was asked for by the user, so its result is reported
    /// whatever it is (the startup check reports only an available update).
    update_check_manual: bool,
    /// Set to true when the app should exit for an update to be applied
    pub(crate) should_exit_for_update: bool,
    // === Computed Channels ===
    /// Global library of computed channel templates
    pub(crate) computed_library: ComputedChannelLibrary,
    /// Computed channels applied per file (file_index -> `Vec<ComputedChannel>`)
    pub(crate) file_computed_channels: HashMap<usize, Vec<ComputedChannel>>,
    /// Whether to show the computed channels manager dialog
    pub(crate) show_computed_channels_manager: bool,
    /// Search filter for computed channels library
    pub(crate) computed_channels_search: String,
    /// Whether to show the computed channels help popup
    pub(crate) show_computed_channels_help: bool,
    /// State for the formula editor dialog
    pub(crate) formula_editor_state: FormulaEditorState,
    // === Analysis System ===
    /// Registry of available analyzers
    pub(crate) analyzer_registry: AnalyzerRegistry,
    /// Results from running analyzers (stored per file)
    pub(crate) analysis_results: HashMap<usize, Vec<AnalysisResult>>,
    /// Whether to show the analysis panel
    pub(crate) show_analysis_panel: bool,
    /// Selected category in analysis panel (None = show all)
    pub(crate) analysis_selected_category: Option<String>,
    /// The analyzer whose card is open in the Analysis window (id). One at a time.
    pub(crate) analysis_open_card: Option<String>,
    // === Plot Layouts (issue #124) ===
    /// Saved plot layouts, written to `plot_layouts.json` on every change. In memory until
    /// `new` loads it, so tests never touch the user's file.
    pub(crate) plot_layouts: PlotLayoutLibrary,
    /// Layout picked in the Plot layouts section
    pub(crate) selected_plot_layout: Option<String>,
    /// Name field of the Plot layouts section
    pub(crate) plot_layout_name: String,
    /// Layout whose Delete was clicked once; a second click deletes it
    pub(crate) confirm_delete_layout: Option<String>,
    /// Saved histogram templates (issue #154). In memory under `default()`, like
    /// `plot_layouts`; only `new` loads the file.
    pub(crate) histogram_templates: crate::histogram_templates::HistogramTemplateLibrary,
    /// The Pulls tool: saved cars, pulls per log, what is ticked
    pub(crate) pulls: crate::ui::pulls::PullsState,
    /// The review bar above the chart, after *Show in the Log Viewer* from Health or Pulls.
    pub(crate) review: Option<crate::ui::review::Review>,
    /// A widget had the keyboard focus when the last frame's shortcuts were read.
    focus_last_frame: bool,
    /// Lap timing per log, saved tracks and the Laps window (lap delta design, D9)
    pub(crate) laps: crate::ui::laps::LapsState,
    /// The frequency window (roadmap item 13)
    pub(crate) spectrum: crate::ui::spectrum::SpectrumState,
    /// The Health tool: limits, channel picks per log
    pub(crate) health: crate::ui::health::HealthState,
    /// Starter views of the open logs (`crate::starter_views`)
    pub(crate) starter: crate::ui::starter_views::StarterViewsState,
    /// Power and torque units of the Pulls tool
    pub(crate) power_unit: crate::units::PowerUnit,
    /// The template picked in the Histogram's Templates section.
    pub(crate) selected_histogram_template: Option<String>,
    /// Text of the Histogram's template name field.
    pub(crate) histogram_template_name: String,
    /// The template whose Delete was clicked once and waits for the second click.
    pub(crate) confirm_delete_histogram_template: Option<String>,
    /// Table generator window state (lambda delay / accel enrichment tables)
    pub(crate) table_generator: TableGeneratorState,
    // === Track Map / Data Panel Preferences ===
    // Live copies of persisted preferences, synced back into UserSettings
    // by eframe::App::save (see the Settings Persistence Contract in
    // CLAUDE.md - every field here appears in three places).
    /// Default tile provider for the Track Map widget
    pub(crate) tile_provider: TileProviderId,
    /// Soft cap for the on-disk tile cache, in MB
    pub(crate) tile_cache_max_mb: u32,
    /// Whether the satellite/map tile background was last enabled
    pub(crate) tiles_enabled: bool,
    /// Tile overlay opacity (0.1..=1.0)
    pub(crate) tile_opacity: f32,
    /// Whether tiles render in grayscale
    pub(crate) tile_grayscale: bool,
    /// Whether the one-time tile privacy notice has been shown
    /// Tile providers whose notice the user confirmed (`TileProviderId::key`); see
    /// `tiles_allowed`
    pub(crate) tile_notice_seen: Vec<String>,
    /// Widget IDs the user has hidden from the data panel
    pub(crate) hidden_widgets: HashSet<String>,
    /// One-time hints the user has seen, by id (`UserSettings::hints_seen`).
    pub(crate) hints_seen: Vec<String>,
    // === Internationalization ===
    /// User settings (persisted to disk)
    pub(crate) user_settings: UserSettings,
    /// Current language selection
    pub(crate) language: Language,
    // === MCP Integration ===
    /// IPC server for MCP integration (allows Claude to control the app)
    ipc_server: Option<IpcServer>,
    /// MCP HTTP server handle (embedded server for Claude Desktop connection)
    mcp_server: Option<McpServerHandle>,
}

impl Default for UltraLogApp {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            selected_file: None,
            toasts: std::collections::VecDeque::new(),
            next_toast_id: 0,
            failed_loads: Vec::new(),
            undo: None,
            next_undo_id: 0,
            pending_tunes: Vec::new(),
            tunes_not_attached: Vec::new(),
            load_receiver: None,
            pending_loads: Vec::new(),
            load_batch_done: 0,
            recent_files: Vec::new(),
            recent_missing: Default::default(),
            tool_row_layout: None,
            show_shortcuts: false,
            show_what_moved: false,
            follow_now: false,
            was_playing: false,
            chart_drawn_tab: None,
            chart_fresh_tab: false,
            chart_top: 0.0,
            range_armed: false,
            closed_tab: None,
            plot_menu_time: None,
            range_anchor: None,
            zoom_now: None,
            follow_request: false,
            open_with: Default::default(),
            favourite_channels: Default::default(),
            compact_cards: true,
            overview_batch: Vec::new(),
            pending_find_focus: false,
            settings_filter: String::new(),
            open_sections: Default::default(),
            loads_not_recent: Vec::new(),
            loading_path: None,
            pending_compare: Vec::new(),
            loading_state: LoadingState::Idle,
            minmax_cache: HashMap::new(),
            chart_last_x_bounds: HashMap::new(),
            range_stats_cache: HashMap::new(),
            markers: HashMap::new(),
            markers_dir: None,
            marker_edit: None,
            deleted_markers: None,
            pending_marker_import: None,
            range_drag: None,
            zoom_to_range: None,
            downsample_cache: DownsampleCache::new(),
            scatter_histogram_cache: ScatterHistogramCache::new(),
            histogram_grid_cache: crate::state::HistogramGridCache::new(),
            cursor_time: None,
            time_range: None,
            cursor_record: None,
            cursor_tracking: true,
            view_window_seconds: 30.0, // Default 30 second window
            current_view_window: 30.0,
            is_playing: false,
            last_frame_time: None,
            playback_speed: 1.0,
            color_blind_mode: false,
            ultra_intensity: crate::ui::theme::DEFAULT_INTENSITY as u8,
            high_contrast: false,
            export_choice: Default::default(),
            show_export_dialog: false,
            show_about: false,
            tokens: crate::ui::theme::tokens_at(crate::ui::theme::ThemeSettings::default()),
            applied_theme: None,
            theme_generation: 0,
            applied_font_scale: None,
            applied_font_language: None,
            field_normalization: true, // Enabled by default for better readability
            initial_view_seconds: 60.0, // Start with 60 second view
            scroll_to_zoom: false,
            show_grid: true,
            hover_readout: true,
            grid_opacity: 255,
            unit_preferences: UnitPreferences::default(),
            font_scale: FontScale::default(),
            custom_normalizations: HashMap::new(),
            show_normalization_editor: false,
            norm_editor_focus_target: false,
            norm_editor_custom_source: String::new(),
            norm_editor_custom_target: String::new(),
            active_tool: ActiveTool::default(),
            active_panel: ActivePanel::default(),
            tabs: Vec::new(),
            active_tab: None,
            update_state: UpdateState::default(),
            update_check_receiver: None,
            update_download_receiver: None,
            show_update_dialog: false,
            auto_check_updates: true, // Enabled by default
            startup_check_done: false,
            update_check_manual: false,
            should_exit_for_update: false,
            computed_library: ComputedChannelLibrary::load(),
            file_computed_channels: HashMap::new(),
            show_computed_channels_manager: false,
            computed_channels_search: String::new(),
            show_computed_channels_help: false,
            formula_editor_state: FormulaEditorState::default(),
            analyzer_registry: AnalyzerRegistry::new(),
            analysis_results: HashMap::new(),
            show_analysis_panel: false,
            analysis_selected_category: None,
            analysis_open_card: None,
            plot_layouts: PlotLayoutLibrary::default(),
            selected_plot_layout: None,
            plot_layout_name: String::new(),
            confirm_delete_layout: None,
            histogram_templates: Default::default(),
            pulls: Default::default(),
            review: None,
            focus_last_frame: false,
            laps: Default::default(),
            spectrum: Default::default(),
            health: Default::default(),
            starter: Default::default(),
            power_unit: Default::default(),
            selected_histogram_template: None,
            histogram_template_name: String::new(),
            confirm_delete_histogram_template: None,
            table_generator: TableGeneratorState::default(),
            tile_provider: TileProviderId::default(),
            tile_cache_max_mb: 256,
            tiles_enabled: false,
            tile_opacity: 1.0,
            tile_grayscale: false,
            tile_notice_seen: Vec::new(),
            hidden_widgets: HashSet::new(),
            hints_seen: Vec::new(),
            user_settings: UserSettings::default(),
            language: Language::default(),
            ipc_server: None,
            mcp_server: None,
        }
    }
}

impl UltraLogApp {
    /// Create a new UltraLogApp instance
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Fonts and the Night Drive theme are installed by `sync_fonts` / `sync_theme`,
        // before the first frame below.

        // Before anything below can write to the config folder: did an earlier launch use it?
        let existing_install = UserSettings::get_config_dir()
            .is_some_and(|dir| crate::ui::what_moved::is_existing_install(&dir))
            || crate::ui::what_moved::has_traces_elsewhere();

        // Load user settings and set locale
        let user_settings = UserSettings::load();
        rust_i18n::set_locale(user_settings.language.locale_code());

        let mut app = Self {
            user_settings: user_settings.clone(),
            language: user_settings.language,
            scroll_to_zoom: user_settings.scroll_to_zoom,
            show_grid: user_settings.show_grid,
            hover_readout: user_settings.hover_readout,
            open_with: user_settings.open_with,
            favourite_channels: user_settings.favourite_channels.clone(),
            compact_cards: user_settings.compact_cards,
            recent_files: user_settings.recent_files.clone(),
            grid_opacity: user_settings.grid_opacity,
            unit_preferences: user_settings.unit_preferences.clone(),
            font_scale: user_settings.font_scale,
            color_blind_mode: user_settings.color_blind_mode,
            ultra_intensity: user_settings.ultra_intensity.min(100),
            high_contrast: user_settings.high_contrast,
            export_choice: user_settings.export,
            field_normalization: user_settings.field_normalization,
            cursor_tracking: user_settings.cursor_tracking,
            auto_check_updates: user_settings.auto_check_updates,
            custom_normalizations: user_settings.custom_normalizations.clone(),
            tile_provider: user_settings.tile_provider,
            tile_cache_max_mb: user_settings.tile_cache_max_mb,
            tiles_enabled: user_settings.tiles_enabled,
            tile_opacity: user_settings.tile_opacity,
            tile_grayscale: user_settings.tile_grayscale,
            tile_notice_seen: user_settings.tile_notices(),
            hidden_widgets: user_settings.hidden_widgets.clone(),
            hints_seen: user_settings.hints_seen.clone(),
            open_sections: user_settings.open_sections.clone(),
            // A value outside the slider's range (a hand-edited file) would break the zoom
            view_window_seconds: user_settings.follow_window(),
            current_view_window: user_settings.follow_window(),
            plot_layouts: PlotLayoutLibrary::load(),
            markers_dir: UserSettings::get_config_dir().map(|d| d.join("markers")),
            histogram_templates: crate::histogram_templates::HistogramTemplateLibrary::load(),
            pulls: crate::ui::pulls::PullsState::load(),
            review: None,
            focus_last_frame: false,
            laps: crate::ui::laps::LapsState::load(),
            spectrum: Default::default(),
            health: crate::ui::health::HealthState::new(
                user_settings.health_auto,
                user_settings.health_limits,
            ),
            power_unit: user_settings.power_unit,
            ..Self::default()
        };
        crate::ui::components::section::load_states(&cc.egui_ctx, &app.open_sections);

        // Start the IPC server for MCP integration. Commands wake the GUI
        // via request_repaint instead of a fixed polling interval.
        let mut ipc_port = crate::ipc::DEFAULT_IPC_PORT;
        let repaint_ctx = cc.egui_ctx.clone();
        match IpcServer::start_with_repaint(std::sync::Arc::new(move || {
            repaint_ctx.request_repaint()
        })) {
            Ok(server) => {
                ipc_port = server.port();
                tracing::info!("MCP IPC server started on port {}", ipc_port);
                app.ipc_server = Some(server);
            }
            Err(e) => {
                tracing::warn!("Failed to start MCP IPC server: {}", e);
            }
        }

        // Start the MCP HTTP server (embedded, for Claude Desktop connection)
        if app.ipc_server.is_some() {
            match start_mcp_server(DEFAULT_MCP_PORT, ipc_port) {
                Ok(handle) => {
                    tracing::info!(
                        "MCP HTTP server started at {} (port {} = 5-2-4-5-3, I5 firing order tribute)",
                        handle.url(),
                        handle.port()
                    );
                    app.mcp_server = Some(handle);
                }
                Err(e) => {
                    tracing::warn!("Failed to start MCP HTTP server: {}", e);
                }
            }
        }

        if let Some(warning) = app.plot_layouts.take_load_warning() {
            app.show_toast_warning(&t!("layouts.load_problem", details = warning));
        }
        if let Some(warning) = app.histogram_templates.take_load_warning() {
            app.show_toast_warning(&t!("histogram_templates.load_problem", details = warning));
        }
        if let Some(warning) = app.pulls.vehicles.take_load_warning() {
            app.show_toast_warning(&t!("pulls.load_problem", details = warning));
        }

        app.settle_what_moved(existing_install);
        app.sync_fonts(&cc.egui_ctx);
        app.sync_theme(&cc.egui_ctx);
        app
    }

    // ========================================================================
    // Color and Unit Helpers
    // ========================================================================

    /// Colour and stroke of the series in `color_index`. Color blind mode and High contrast use
    /// the eight Okabe-Ito colours; see `theme::series`.
    pub fn series_style(
        &self,
        color_index: usize,
    ) -> (egui::Color32, crate::ui::theme::SeriesStroke) {
        crate::ui::theme::series(
            &self.tokens,
            color_index,
            self.color_blind_mode || self.high_contrast,
        )
    }

    /// Colour and stroke of a selected channel in the active tab: [`Self::series_style`], or
    /// `theme::compare_series` while the tab compares two logs (log B dashed).
    pub fn channel_style(
        &self,
        selected: &SelectedChannel,
    ) -> (egui::Color32, crate::ui::theme::SeriesStroke) {
        match self.active_tab.map(|idx| &self.tabs[idx]) {
            Some(tab) if tab.is_comparing() => crate::ui::theme::compare_series(
                &self.tokens,
                selected.color_index,
                self.color_blind_mode || self.high_contrast,
                tab.log_role(selected),
            ),
            _ => self.series_style(selected.color_index),
        }
    }

    /// The log letter of a selected channel while the active tab compares logs.
    pub fn log_tag(&self, selected: &SelectedChannel) -> Option<&'static str> {
        let tab = &self.tabs[self.active_tab?];
        tab.is_comparing().then(|| tab.log_role(selected).letter())
    }

    /// The y range a channel is scaled to: its own min/max, or the union over its compare
    /// group (rule R1), so a group is drawn on one scale and a higher peak looks higher.
    pub fn pair_y_range(&mut self, selected: &SelectedChannel) -> Option<(f64, f64)> {
        let mut range = self.get_channel_min_max(selected.file_index, selected.channel_index)?;
        let mates: Vec<(usize, usize)> = self
            .active_tab
            .map(|idx| {
                self.tabs[idx]
                    .group_mates_of(selected)
                    .map(|p| (p.file_index, p.channel_index))
                    .collect()
            })
            .unwrap_or_default();
        for (file, channel) in mates {
            if let Some((lo, hi)) = self.get_channel_min_max(file, channel) {
                range = (range.0.min(lo), range.1.max(hi));
            }
        }
        Some(range)
    }

    /// Get a scaled font size based on user's font scale preference
    #[inline]
    pub fn scaled_font(&self, base_size: f32) -> f32 {
        (base_size * self.font_scale.multiplier()).round()
    }

    /// The theme settings implied by the live preference fields.
    fn theme_settings(&self) -> crate::ui::theme::ThemeSettings {
        crate::ui::theme::ThemeSettings {
            intensity: f32::from(self.ultra_intensity),
            color_blind: self.color_blind_mode,
            high_contrast: self.high_contrast,
        }
    }

    /// Rebuild and install the tokens when a theme setting changed. Runs every frame, so a
    /// setting toggled anywhere takes effect on the next frame without its own hook.
    pub(crate) fn sync_theme(&mut self, ctx: &egui::Context) {
        let settings = self.theme_settings();
        if self.applied_theme == Some(settings) && self.applied_font_scale == Some(self.font_scale)
        {
            return;
        }
        self.tokens = crate::ui::theme::tokens_at(settings);
        crate::ui::theme::install(ctx, &self.tokens, self.font_scale.multiplier());
        self.applied_theme = Some(settings);
        self.applied_font_scale = Some(self.font_scale);
        self.theme_generation = self.theme_generation.wrapping_add(1);
    }

    /// Reinstall the font families when the language changes (a CJK locale adds a system font).
    pub(crate) fn sync_fonts(&mut self, ctx: &egui::Context) {
        if self.applied_font_language == Some(self.language) {
            return;
        }
        crate::ui::fonts::install(ctx, self.language);
        self.applied_font_language = Some(self.language);
    }

    /// An app with these example logs open, one tab each, the first active (tests only).
    #[cfg(test)]
    pub(crate) fn with_logs(paths: &[&str]) -> Self {
        let mut app = Self::default();
        for path in paths {
            let LoadResult::Success(file) = Self::load_file_sync(PathBuf::from(path)) else {
                panic!("{path} does not load");
            };
            let index = app.files.len();
            let name = file.name.clone();
            app.files.push(*file);
            app.tabs.push(Tab::new(index, name));
            app.update_tab_time_range(index);
        }
        app.selected_file = (!app.files.is_empty()).then_some(0);
        app.active_tab = (!app.tabs.is_empty()).then_some(0);
        app
    }

    // ========================================================================
    // File Loading
    // ========================================================================

    /// Keep a failed load as a card in the Files panel and say so in a toast that opens the
    /// panel. One card per path: a second failure of the same file replaces the first.
    pub(crate) fn note_failed_load(&mut self, path: PathBuf, reason: String) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        self.drop_failed_load(&path);
        // The reason may quote a sibling file with its folder (Emerald's .lg2): the name is
        // enough, and *Copy details* is meant for a public report
        let reason = match path.parent().map(|p| p.to_string_lossy().to_string()) {
            Some(folder) if !folder.is_empty() => reason
                .replace(&format!("{folder}{}", std::path::MAIN_SEPARATOR), "")
                .replace(&format!("{folder}/"), ""),
            _ => reason,
        };
        self.show_toast_action(
            &t!(
                "files.load_failed",
                name = name.as_str(),
                reason = reason.as_str()
            ),
            ToastType::Error,
            ToastAction::ShowFiles(path.clone()),
        );
        self.failed_loads
            .push(crate::state::FailedLoad { name, reason, path });
    }

    /// Take the card of this path down, and the toast that pointed at it.
    pub(crate) fn drop_failed_load(&mut self, path: &std::path::Path) {
        self.failed_loads.retain(|f| f.path != path);
        let action = Some(ToastAction::ShowFiles(path.to_path_buf()));
        self.toasts.retain(|t| t.action != action);
    }

    /// The load in progress for the loading tab (A5): file name, its place in the batch and
    /// the size of the batch (1 and 1 for a single file).
    pub(crate) fn load_progress(&self) -> Option<(String, usize, usize)> {
        let LoadingState::Loading(name) = &self.loading_state else {
            return None;
        };
        let at = self.load_batch_done + 1;
        Some((name.clone(), at, at + self.pending_loads.len()))
    }

    /// *Retry* on a failed-load card: the card goes and the file is loaded again.
    pub(crate) fn retry_failed_load(&mut self, index: usize) {
        if index < self.failed_loads.len() {
            let failed = self.failed_loads.remove(index);
            self.start_loading_file(failed.path);
        }
    }

    /// Start loading a file the user asked for. It is listed as recent when it has loaded,
    /// also when MCP asked for the same file first.
    pub fn start_loading_file(&mut self, path: PathBuf) {
        self.loads_not_recent.retain(|p| *p != path);
        self.begin_load(path);
    }

    /// MCP `load_file`: load a file without listing it as recent (no MCP tool may change
    /// `UserSettings`). A file the user is already loading stays the user's.
    pub(crate) fn start_loading_file_unlisted(&mut self, path: PathBuf) {
        let users = self.loading_path.as_ref() == Some(&path) || self.pending_loads.contains(&path);
        if !users && !self.loads_not_recent.contains(&path) {
            self.loads_not_recent.push(path.clone());
        }
        self.begin_load(path.clone());
        // Refused at once (already open): nothing will come back to clear the mark
        if self.loading_path.as_ref() != Some(&path) && !self.pending_loads.contains(&path) {
            self.loads_not_recent.retain(|p| *p != path);
        }
    }

    /// Who asked for the load of `path` that is finishing. MCP loads carry the
    /// `loads_not_recent` mark and a compare open waits in `pending_compare`, so the queue
    /// needs no second field.
    fn load_origin(&self, path: &Path) -> LoadOrigin {
        if self.loads_not_recent.iter().any(|p| p == path) {
            LoadOrigin::Mcp
        } else if self.pending_compare.iter().any(|(p, _)| p == path) {
            LoadOrigin::Compare
        } else {
            LoadOrigin::Gui
        }
    }

    /// A log the user opened starts on the Overview starter view (Q2), when the setting
    /// asks for it and the log has one. The toast waits for the end of the load batch.
    fn open_with_overview(&mut self, tab_idx: usize) {
        if self.open_with != crate::settings::OpenWith::Overview {
            return;
        }
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        if !tab.selected_channels.is_empty() {
            return;
        }
        let tab_id = tab.id;
        let kind = crate::starter_views::ViewKind::Overview;
        if let Some(report) = self.apply_starter_view_to(tab_idx, kind, |id| {
            t!(format!("views.plot.{id}")).to_string()
        }) && report.added > 0
        {
            let mark = crate::ui::undo::tab_mark(&self.tabs[tab_idx]);
            self.overview_batch.push((tab_id, report.added, mark));
        }
    }

    /// One toast for the logs of a batch that opened on Overview. One log: its channel
    /// count and Undo (back to the empty chart). Several: the count of logs, no Undo.
    fn report_overview_batch(&mut self) {
        let batch = std::mem::take(&mut self.overview_batch);
        match batch.as_slice() {
            [] => {}
            [(tab_id, added, mark)] => {
                let message = t!("views.opened", count = added).to_string();
                // The batch can end long after the view went on (a slow second file that
                // then fails). A tab the user changed meanwhile gets no Undo: it would take
                // their changes with it.
                let unchanged = |tab: &&Tab| crate::ui::undo::tab_mark(tab) == *mark;
                let tab = self.tabs.iter().find(|t| t.id == *tab_id);
                let empty = tab.filter(unchanged).map(|tab| {
                    let mut blank = Tab::new(tab.file_index, tab.name.clone());
                    blank.id = tab.id;
                    crate::ui::undo::UndoSnapshot::TabView(Box::new(crate::ui::undo::TabView::of(
                        &blank,
                    )))
                });
                match empty {
                    Some(empty) => self.toast_with_undo(&message, ToastType::Success, empty),
                    None => self.show_toast_success(&message),
                }
            }
            many => self.show_toast_success(&t!("views.opened_many", count = many.len())),
        }
    }

    /// Start loading a file in the background, or queue it behind the load in progress.
    fn begin_load(&mut self, path: PathBuf) {
        // A new attempt takes the old card down; a new failure puts a new one up
        self.drop_failed_load(&path);
        // Check for duplicate
        if self.files.iter().any(|f| f.path == path) {
            self.show_toast_warning(&t!("toast.file_already_loaded"));
            return;
        }

        // A load is already in flight — queue this one instead of
        // overwriting the receiver (which would lose the first result).
        if self.load_receiver.is_some() {
            if self.loading_path.as_ref() != Some(&path) && !self.pending_loads.contains(&path) {
                self.pending_loads.push(path);
            }
            return;
        }

        let filename = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Unknown".to_string());

        self.loading_state = LoadingState::Loading(filename.clone());
        self.loading_path = Some(path.clone());

        let (sender, receiver): (Sender<LoadResult>, Receiver<LoadResult>) = channel();
        self.load_receiver = Some(receiver);

        let checks = self.health.auto.then(|| {
            (
                self.health.dir.clone(),
                self.health.limits,
                self.custom_normalizations.clone(),
            )
        });

        // Spawn background thread for loading
        thread::spawn(move || {
            let mut result = Self::load_file_sync(path.clone());
            if let (LoadResult::Success(file), Some((dir, limits, custom))) = (&mut result, checks)
            {
                crate::ui::health::check_loaded(file, dir.as_ref(), &limits, &custom);
            }
            if matches!(result, LoadResult::Error(_)) {
                // Extension, magic bytes and size only; see analytics.rs
                analytics::track_file_load_failed(&path);
            }
            let _ = sender.send(result);
        });
    }

    /// Synchronously load a file (runs in background thread)
    /// Uses memory-mapped files for large files (>10MB) for better performance.
    pub fn load_file_sync(path: PathBuf) -> LoadResult {
        // Use memory mapping for large files (>10MB) to reduce memory pressure
        const MMAP_THRESHOLD: u64 = 10 * 1024 * 1024;

        // Get file metadata to check size
        let file_size = match fs::metadata(&path) {
            Ok(meta) => meta.len(),
            Err(e) => return LoadResult::Error(format!("Failed to read file metadata: {}", e)),
        };

        // Link .llg files are now supported via the Link parser
        // No need to reject them early - let the parser handle detection

        // Load file data - use mmap for large files, regular read for small files
        let (log, ecu_type) = if file_size > MMAP_THRESHOLD {
            // Use memory-mapped file for large files
            match Self::load_with_mmap(&path) {
                Ok(result) => result,
                Err(e) => return e,
            }
        } else {
            // Use regular file read for small files
            match Self::load_with_read(&path) {
                Ok(result) => result,
                Err(e) => return e,
            }
        };

        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Unknown".to_string());

        // An Emerald log opened through its .lg2 holds only the channel list there: two drives
        // with the same setup would share one id. The data is in the .lg1.
        let id_path = if ecu_type == EcuType::Emerald {
            path.with_extension("lg1")
        } else {
            path.clone()
        };
        let content_id = crate::markers::content_id(&id_path)
            .inspect_err(|e| tracing::warn!("No content id, markers are not kept: {e}"))
            .ok();
        let mut file = LoadedFile::new(path, name, ecu_type, log);
        file.content_id = content_id;
        LoadResult::Success(Box::new(file))
    }

    /// Load file using memory-mapped I/O for better performance with large files
    fn load_with_mmap(path: &PathBuf) -> Result<(crate::parsers::Log, EcuType), LoadResult> {
        let file = match File::open(path) {
            Ok(f) => f,
            Err(e) => return Err(LoadResult::Error(format!("Failed to open file: {}", e))),
        };

        // SAFETY: The file is opened read-only and we don't modify it.
        // The mapping is dropped after parsing completes.
        let mmap = match unsafe { Mmap::map(&file) } {
            Ok(m) => m,
            Err(e) => {
                return Err(LoadResult::Error(format!(
                    "Failed to memory-map file: {}",
                    e
                )));
            }
        };

        Self::parse_binary_data(&mmap, path)
    }

    /// Load file using regular file read (for smaller files)
    fn load_with_read(path: &PathBuf) -> Result<(crate::parsers::Log, EcuType), LoadResult> {
        let binary_data = match fs::read(path) {
            Ok(d) => d,
            Err(e) => return Err(LoadResult::Error(format!("Failed to read file: {}", e))),
        };

        Self::parse_binary_data(&binary_data, path)
    }

    /// Parse binary data and detect file format
    fn parse_binary_data(
        binary_data: &[u8],
        path: &PathBuf,
    ) -> Result<(crate::parsers::Log, EcuType), LoadResult> {
        // Check for Haltech HEPS format (.hlgzip) - proprietary compressed format
        if binary_data.len() >= 4 && &binary_data[0..4] == b"HEPS" {
            return Err(LoadResult::Error(
                "This is a Haltech .hlgzip file which uses proprietary compression.\n\n\
                To use this log in UltraLog, please export it as CSV from Haltech's ESP or NSP software:\n\
                1. Open the .hlgzip file in Haltech ESP/NSP\n\
                2. Go to File → Export → CSV\n\
                3. Load the exported .csv file in UltraLog"
                    .to_string(),
            ));
        }

        // Check for AEM .daq format - proprietary format (starts with "EMERALD")
        if binary_data.len() >= 7 && &binary_data[0..7] == b"EMERALD" {
            return Err(LoadResult::Error(
                "This is an AEM .daq file which uses a proprietary format.\n\n\
                To use this log in UltraLog, please export it as CSV from AEM's software:\n\
                1. Open the .daq file in AEMdata or AEM Pro\n\
                2. Go to File → Export → CSV\n\
                3. Load the exported .csv file in UltraLog"
                    .to_string(),
            ));
        }

        // Check for AIM XRK format - parse using pure Rust implementation
        if Aim::detect(binary_data) {
            match Aim::parse_bytes(binary_data) {
                Ok(l) => return Ok((l, EcuType::Aim)),
                Err(e) => {
                    return Err(LoadResult::Error(format!(
                        "Failed to parse AIM XRK file: {}",
                        e
                    )));
                }
            }
        }

        // Auto-detect file format and parse
        if Speeduino::detect(binary_data) {
            // Speeduino/rusEFI MLG format detected (binary)
            match Speeduino::parse_binary(binary_data) {
                Ok(l) => Ok((l, EcuType::Speeduino)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse Speeduino/rusEFI MLG file: {}",
                    e
                ))),
            }
        } else if Link::detect(binary_data) {
            // Link ECU LLG format detected (binary)
            match Link::parse_binary(binary_data) {
                Ok(l) => Ok((l, EcuType::Link)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse Link ECU LLG file: {}",
                    e
                ))),
            }
        } else if Emerald::is_emerald_path(path)
            && (Emerald::detect(binary_data) || Emerald::detect_lg2(binary_data))
        {
            // Emerald ECU LG1/LG2 format detected
            match Emerald::parse_file(path) {
                Ok(l) => Ok((l, EcuType::Emerald)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse Emerald ECU file: {}",
                    e
                ))),
            }
        } else {
            // Try parsing as text-based formats
            // For mmap, we use from_utf8 which doesn't copy the data
            let contents = match std::str::from_utf8(binary_data) {
                Ok(c) => c,
                Err(_) => {
                    // Fall back to lossy conversion for files with encoding issues
                    return Self::parse_text_lossy(binary_data, path);
                }
            };

            Self::parse_text_content(contents)
        }
    }

    /// Parse text content after UTF-8 validation.
    ///
    /// Normalizes two things every text parser would otherwise have to handle
    /// itself before handing off to format detection:
    /// - a leading UTF-8 BOM, which Windows and mobile exporters prepend
    /// - a leading block of `#`-prefixed comment lines, which tools such as
    ///   MHD Tuning and OBDLink write ahead of the real CSV header row
    ///
    /// MHD detection runs against the raw text because its fingerprint lives
    /// in that comment block.
    fn parse_text_content(contents: &str) -> Result<(crate::parsers::Log, EcuType), LoadResult> {
        let contents = contents.trim_start_matches('\u{FEFF}');

        if Mhd::detect(contents) {
            // MHD Tuning CSV export detected
            let parser = Mhd;
            return match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::Mhd)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse MHD Tuning file: {}",
                    e
                ))),
            };
        }

        Self::dispatch_text_content(crate::parsers::strip_leading_comment_lines(contents))
    }

    /// Run the text format detection chain against normalized content.
    fn dispatch_text_content(contents: &str) -> Result<(crate::parsers::Log, EcuType), LoadResult> {
        if RaceChrono::detect(contents) {
            // RaceChrono CSV session export detected (banner + Format marker)
            let parser = RaceChrono;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::RaceChrono)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse RaceChrono file: {}",
                    e
                ))),
            }
        } else if Torque::detect(contents) {
            // Torque Pro trackLog detected ("GPS Time, Device Time" header).
            // No other detector claims it; without this it falls through to
            // the Haltech default and fails.
            let parser = Torque;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::TorquePro)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse Torque Pro file: {}",
                    e
                ))),
            }
        } else if MegaSquirt::detect(contents) {
            // MegaSquirt TunerStudio datalog detected
            let parser = MegaSquirt;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::MegaSquirt)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse MegaSquirt file: {}",
                    e
                ))),
            }
        } else if Msl::detect(contents) {
            // TunerStudio MSL (legacy ASCII) datalog detected — tab-delimited
            // with a units row under the header. RealDash writes this format
            // when logging a Speeduino over Bluetooth.
            let parser = Msl;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::Msl)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse TunerStudio MSL file: {}",
                    e
                ))),
            }
        } else if EcuMaster::detect(contents) {
            // ECUMaster format detected
            let parser = EcuMaster;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::EcuMaster)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse ECUMaster file: {}",
                    e
                ))),
            }
        } else if BlueDriver::detect(contents) {
            // BlueDriver OBD-II format detected
            let parser = BlueDriver;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::BlueDriver)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse BlueDriver file: {}",
                    e
                ))),
            }
        } else if MotorsportElectronics::detect(contents) {
            // Motorsport Electronics (ME221/ME442) format detected.
            // Must run before RomRaider: both share a leading "Time" column
            // but ME Tuner exports time in seconds while RomRaider uses ms.
            let parser = MotorsportElectronics;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::MotorsportElectronics)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse Motorsport Electronics file: {}",
                    e
                ))),
            }
        } else if RomRaider::detect(contents) {
            // RomRaider format detected
            let parser = RomRaider;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::RomRaider)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse RomRaider file: {}",
                    e
                ))),
            }
        } else if Locomotive::detect(contents) {
            // Locomotive format detected
            let parser = Locomotive;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::Locomotive)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse Locomotive file: {}",
                    e
                ))),
            }
        } else if DynamicEfi::detect(contents) {
            // DynamicEFI EBL WhatsUp format detected
            let parser = DynamicEfi;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::DynamicEfi)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse DynamicEFI file: {}",
                    e
                ))),
            }
        } else if Tactrix::detect(contents) {
            // Tactrix OpenPort 2.0 standalone (SD card) log: `sample,time,...`
            // (issue #132). Before this the generic fallback read it, with an
            // assumed time unit and the sample counter as a channel.
            let parser = Tactrix;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::Tactrix)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse Tactrix log: {}",
                    e
                ))),
            }
        } else if Woolich::detect(contents) {
            // Woolich Racing Tuned CSV format detected
            let parser = Woolich;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::Woolich)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse Woolich file: {}",
                    e
                ))),
            }
        } else if Haltech::detect(contents) {
            // Haltech NSP/ESP CSV export (`%DataLog%` marker or channel block).
            // Until the generic fallback below existed, Haltech was the default
            // for any text no detector claimed.
            let parser = Haltech;
            match parser.parse(contents) {
                Ok(l) => Ok((l, EcuType::Haltech)),
                Err(e) => Err(LoadResult::Error(format!(
                    "Failed to parse Haltech file: {}",
                    e
                ))),
            }
        } else {
            // Last step: generic delimited text. Its errors already say what
            // was wrong (no header, no time column, a tune file), so they are
            // passed through without a "Failed to parse" prefix.
            match Generic.parse(contents) {
                Ok(l) => Ok((l, EcuType::Generic)),
                Err(e) => Err(LoadResult::Error(e.to_string())),
            }
        }
    }

    /// Parse text with proper encoding detection (UTF-16, UTF-8 with BOM, etc.)
    fn parse_text_lossy(
        binary_data: &[u8],
        _path: &PathBuf,
    ) -> Result<(crate::parsers::Log, EcuType), LoadResult> {
        // Check for UTF-16 BOM markers
        let contents = if binary_data.len() >= 2 {
            if binary_data[0] == 0xFF && binary_data[1] == 0xFE {
                // UTF-16 LE BOM detected
                let (decoded, _, had_errors) = UTF_16LE.decode(binary_data);
                if had_errors {
                    return Err(LoadResult::Error(
                        "File appears to be UTF-16 LE but has decoding errors".to_string(),
                    ));
                }
                decoded.into_owned()
            } else if binary_data[0] == 0xFE && binary_data[1] == 0xFF {
                // UTF-16 BE BOM detected
                let (decoded, _, had_errors) = UTF_16BE.decode(binary_data);
                if had_errors {
                    return Err(LoadResult::Error(
                        "File appears to be UTF-16 BE but has decoding errors".to_string(),
                    ));
                }
                decoded.into_owned()
            } else {
                // No UTF-16 BOM, fall back to UTF-8 lossy conversion
                String::from_utf8_lossy(binary_data).into_owned()
            }
        } else {
            // File too small for BOM check
            String::from_utf8_lossy(binary_data).into_owned()
        };

        Self::parse_text_content(&contents)
    }

    /// The tune that was dropped with this log and waits for it to load, if any.
    fn take_pending_tune(&mut self, log: &std::path::Path) -> Option<PathBuf> {
        let at = self.pending_tunes.iter().position(|(l, _)| l == log)?;
        Some(self.pending_tunes.remove(at).1)
    }

    /// Check for completed background loads
    fn check_loading_complete(&mut self) {
        if let Some(receiver) = &self.load_receiver {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                // The loader thread died (e.g. a parser panic) without
                // sending a result — surface an error instead of spinning
                // in the Loading state forever.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    LoadResult::Error("File loading failed unexpectedly".to_string())
                }
            };
            match result {
                LoadResult::Success(file) => {
                    let file_index = self.files.len();
                    let file_name = file.name.clone();

                    // Track file load for analytics
                    let ecu_type_str = format!("{:?}", file.ecu_type);
                    let file_size = std::fs::metadata(&file.path).map(|m| m.len()).unwrap_or(0);
                    analytics::track_file_loaded(&ecu_type_str, file_size);

                    // Compute time range for this file
                    let times = file.log.get_times_as_f64();
                    let file_time_range =
                        if let (Some(&first), Some(&last)) = (times.first(), times.last()) {
                            Some((first, last))
                        } else {
                            None
                        };

                    self.files.push(*file);
                    self.selected_file = Some(file_index);
                    self.update_time_range();

                    // Create a new tab for this file with its time range
                    let mut tab = Tab::new(file_index, file_name);
                    tab.time_range = file_time_range;
                    // Initialize cursor to start of file
                    if let Some((min_time, _)) = file_time_range {
                        tab.cursor_time = Some(min_time);
                        tab.cursor_record = Some(0);
                    }
                    self.tabs.push(tab);
                    self.active_tab = Some(self.tabs.len() - 1);
                    match self.files[file_index].assumed_time_unit {
                        // The file named no time unit: say which one was used and where
                        // to switch it, instead of the plain success toast.
                        Some(unit) => self.show_toast_warning(&t!(
                            "toast.time_unit_assumed",
                            unit = t!(time_unit_key(unit))
                        )),
                        None => self.show_toast_success(&t!("toast.file_loaded")),
                    }

                    // Switch to Channels panel so user can select channels
                    self.open_panel(ActivePanel::ToolProperties);

                    self.load_markers(file_index);
                    // After the load toast, so the tune's own toast (or its error) is seen
                    let path = self.files[file_index].path.clone();
                    if self.load_origin(&path) == LoadOrigin::Gui {
                        self.open_with_overview(self.tabs.len() - 1);
                    }
                    self.finish_compare_request(file_index);
                    match self.loads_not_recent.iter().position(|p| *p == path) {
                        Some(at) => {
                            self.loads_not_recent.remove(at);
                        }
                        None => self.note_recent_file(&path),
                    }
                    if let Some(tune) = self.take_pending_tune(&path) {
                        self.attach_tune(file_index, tune);
                    }
                }
                LoadResult::Error(e) => {
                    if let Some(path) = self.loading_path.clone() {
                        self.take_pending_tune(&path);
                        self.loads_not_recent.retain(|p| *p != path);
                    }
                    match self.loading_path.clone() {
                        Some(path) => {
                            self.pending_compare.retain(|(p, _)| *p != path);
                            self.note_failed_load(path, e);
                        }
                        None => self.show_toast_error(&t!("toast.error", error = e)),
                    }
                }
            }
            self.loading_path = None;
            self.load_receiver = None;
            self.loading_state = LoadingState::Idle;
            self.load_batch_done += 1;
            if self.pending_loads.is_empty() {
                self.load_batch_done = 0;
                self.report_overview_batch();
                self.report_tunes_not_attached();
            }

            // Start the next queued load, if any
            if !self.pending_loads.is_empty() {
                let next = self.pending_loads.remove(0);
                self.begin_load(next);
            }
        }
    }

    // ========================================================================
    // Time Range and Cursor
    // ========================================================================

    /// Update the total time range based on all loaded files
    pub(crate) fn update_time_range(&mut self) {
        let mut min_time = f64::INFINITY;
        let mut max_time = f64::NEG_INFINITY;

        for file in &self.files {
            let times = file.log.get_times_as_f64();
            if let (Some(&first), Some(&last)) = (times.first(), times.last()) {
                min_time = min_time.min(first);
                max_time = max_time.max(last);
            }
        }

        if min_time <= max_time {
            self.time_range = Some((min_time, max_time));
            // Set cursor to start if not already set
            if self.cursor_time.is_none() {
                self.cursor_time = Some(min_time);
                self.cursor_record = Some(0);
            }
        } else {
            self.time_range = None;
            self.cursor_time = None;
            self.cursor_record = None;
        }
    }

    /// Find the record index closest to the given time in the active tab's file
    pub fn find_record_at_time(&self, time: f64) -> Option<usize> {
        // The record is stored on the active tab and read against that tab's
        // file, so it must come from the same time axis. Searching the first
        // loaded file gave "Record 13101 of 10020" once two logs were open.
        let file_index = self
            .active_tab
            .map(|idx| self.tabs[idx].file_index)
            .unwrap_or(0);
        let file = self.files.get(file_index)?;
        crate::state::nearest_record(file.log.get_times_as_f64(), time)
    }

    /// The record of `file_index` at tab time `tab_time` in the active tab: the last sample at
    /// or before it, after removing log B's offset, or `None` outside that log's span (R4).
    pub fn record_at(&self, file_index: usize, tab_time: f64) -> Option<usize> {
        let offset = self
            .active_tab
            .map_or(0.0, |idx| self.tabs[idx].time_offset(file_index));
        let file = self.files.get(file_index)?;
        crate::state::record_at(file.log.get_times_as_f64(), tab_time - offset)
    }

    /// The tab cursor (time, log-A record) for a sample of `file_index` at `record` / `time` in
    /// that file's own time. Log B's sample moves onto the tab axis by its offset, and the record
    /// becomes log A's record there, which is what the tab cursor holds.
    pub fn cursor_for_file_sample(
        &self,
        file_index: usize,
        record: usize,
        time: f64,
    ) -> (f64, usize) {
        match self.active_tab.map(|idx| &self.tabs[idx]) {
            Some(tab) if file_index != tab.file_index => {
                let tab_time = time + tab.time_offset(file_index);
                (tab_time, self.find_record_at_time(tab_time).unwrap_or(0))
            }
            _ => (time, record),
        }
    }

    /// The time span of one file, in its own time.
    fn file_time_range(&self, file_index: usize) -> Option<(f64, f64)> {
        let times = self.files.get(file_index)?.log.get_times_as_f64();
        Some((*times.first()?, *times.last()?))
    }

    /// Recompute a tab's time range: log A's span joined with log B's shifted span. Clamps the
    /// tab cursor into the new range. Call after any change to the compare file or offset.
    pub fn update_tab_time_range(&mut self, tab_idx: usize) {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        let mut range = self.file_time_range(tab.file_index);
        for o in &tab.others {
            range =
                crate::state::union_range(range, self.file_time_range(o.file_index), o.offset_s);
        }
        let a_file = tab.file_index;

        let tab = &mut self.tabs[tab_idx];
        tab.time_range = range;
        tab.stats_range = tab
            .stats_range
            .and_then(|r| crate::state::clamp_range(r, range));
        if let (Some((t0, t1)), Some(cursor)) = (range, tab.cursor_time) {
            let clamped = cursor.clamp(t0, t1);
            if clamped != cursor {
                tab.cursor_time = Some(clamped);
                tab.cursor_record = self
                    .files
                    .get(a_file)
                    .and_then(|f| crate::state::nearest_record(f.log.get_times_as_f64(), clamped));
            }
        }
    }

    /// Switch the time unit of a log whose file named none (`LoadedFile::assumed_time_unit`).
    ///
    /// Rescales `log.times` by 1000 in place, no reload, and then refreshes
    /// everything that depends on the time axis:
    /// - computed channels whose formula has a time shift (`RPM@-0.1s`) or a window function are
    ///   evaluated again; index shifts and plain formulas do not depend on time;
    /// - the file's analysis results and its events in the table generators
    ///   are dropped, since their delays and windows were measured in the old unit;
    /// - the downsample and min/max caches and the remembered chart bounds are
    ///   cleared, and every tab showing the file (as log A or B) gets its time
    ///   range recomputed, its cursor moved to the same record, and its initial
    ///   zoom back.
    ///
    /// Returns false (and changes nothing) when the file stated its unit or is
    /// already in `unit`.
    pub fn set_assumed_time_unit(
        &mut self,
        file_index: usize,
        unit: crate::state::TimeUnit,
    ) -> bool {
        use crate::state::TimeUnit;

        match self.files.get(file_index).and_then(|f| f.assumed_time_unit) {
            Some(current) if current != unit => {}
            _ => return false,
        }
        // A snapshot holds times-dependent state; a refused switch above keeps the slot
        self.clear_undo();
        self.closed_tab = None;
        // In the old unit
        self.range_anchor = None;
        let Some(file) = self.files.get_mut(file_index) else {
            return false;
        };
        match file.assumed_time_unit {
            Some(current) if current != unit => {}
            _ => return false,
        }
        // Values read as one unit, re-read as the other. A round trip is exact
        // to within 1 ulp, which no display or lookup can see.
        for t in &mut file.log.times {
            *t = match unit {
                TimeUnit::Milliseconds => *t / 1000.0,
                TimeUnit::Seconds => *t * 1000.0,
            };
        }
        file.assumed_time_unit = Some(unit);
        let load_id = file.load_id;

        self.refresh_time_dependent_computed_channels(file_index);
        // Lap times and the delta are times: worked out again, the line kept
        self.laps_times_changed(file_index);
        self.analysis_results.remove(&file_index);
        for acc in self.table_generator.accumulators.values_mut() {
            acc.remove_log(load_id);
        }
        for kind in crate::analysis::tables::GeneratorKind::ALL {
            self.table_emptied(kind);
        }
        self.pulls.forget(load_id);
        self.drop_review_of(load_id, None);
        self.starter.forget(load_id);
        if self.files[file_index].health.is_some() {
            self.refresh_health(file_index);
        }
        // The run report counts events that were just dropped
        self.table_generator.last_report.clear();

        self.downsample_cache.clear();

        self.spectrum.clear();
        self.range_stats_cache.clear();
        self.minmax_cache.clear();
        // Re-evaluated computed channels can be scatter axes
        self.scatter_histogram_cache.clear();
        self.histogram_grid_cache.clear();
        self.chart_last_x_bounds.clear();
        // The visible range is in the old unit
        for tab in &mut self.tabs {
            if tab.accepts_file(file_index) {
                tab.x_bounds = None;
            }
        }

        for tab_idx in 0..self.tabs.len() {
            let tab = &self.tabs[tab_idx];
            let is_a = tab.file_index == file_index;
            if !tab.accepts_file(file_index) {
                continue;
            }
            let tab = &mut self.tabs[tab_idx];
            tab.chart_interacted = false;
            tab.jump_to_time = None;
            // Its ends are times in the old unit
            tab.stats_range = None;
            // The formula may depend on time (`@-0.2s`, `rate`): search again
            tab.find.result = None;
            // An offset aligns two events, one in each log; no scale factor keeps that
            // alignment, so it starts again at 0: every offset when log A changed, else only
            // the rescaled log's.
            for o in &mut tab.others {
                if is_a || o.file_index == file_index {
                    o.offset_s = 0.0;
                }
            }
            if is_a
                || tab
                    .align
                    .as_ref()
                    .is_some_and(|a| a.file_index == file_index)
            {
                tab.align = None;
            }
            if is_a {
                // Lap durations and the jump filter of the cleaned track used the old times
                let map = &mut tab.data_panel_state.track_map;
                map.cache = None;
                map.laps.clear();
                map.selected_lap = None;
            }
            if is_a && let Some(record) = tab.cursor_record {
                tab.cursor_time = self.files[file_index].log.times.get(record).copied();
            }
            self.update_tab_time_range(tab_idx);
        }
        self.update_time_range();
        // An open formula editor shows a preview made on the old time axis
        if self.formula_editor_state.is_open {
            self.validate_current_formula();
        }
        true
    }

    /// Evaluate again every computed channel of `file_index` whose formula
    /// uses a time shift (`@-0.1s`) or a window function (`rate`), after the file's time axis changed. A
    /// formula that now fails keeps no data and records the error.
    fn refresh_time_dependent_computed_channels(&mut self, file_index: usize) {
        use crate::expression::{evaluate_for_log, formula_depends_on_time};

        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let Some(channels) = self.file_computed_channels.get_mut(&file_index) else {
            return;
        };
        for computed in channels.iter_mut() {
            let formula = &computed.template.formula;
            if !formula_depends_on_time(formula) {
                continue;
            }
            match evaluate_for_log(formula, &computed.channel_bindings, &file.log) {
                Ok(values) => {
                    computed.cached_data = Some(values);
                    computed.error = None;
                }
                Err(e) => {
                    computed.cached_data = None;
                    computed.error = Some(e);
                }
            }
        }
    }

    /// Make `file_index` the tab's only compared log (`None` stops comparing). The channels of
    /// the logs it replaces leave the tab first; the offset starts at 0.
    /// Returns whether the compared logs changed.
    pub fn set_compare_file(&mut self, tab_idx: usize, file_index: Option<usize>) -> bool {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return false;
        };
        if file_index.is_some_and(|f| f == tab.file_index || f >= self.files.len()) {
            return false;
        }
        let current: Vec<usize> = tab.compare_files().collect();
        if current == file_index.into_iter().collect::<Vec<_>>() {
            return false;
        }
        let tab = &mut self.tabs[tab_idx];
        for f in current {
            if Some(f) != file_index {
                tab.remove_other(f);
            }
        }
        if let Some(f) = file_index
            && tab.other(f).is_none()
        {
            tab.others
                .push(crate::state::CompareLog::new(f, LogRole::B));
        }
        self.update_tab_time_range(tab_idx);
        true
    }

    /// Add `file_index` to the logs the tab compares against. Refused for the tab's own file,
    /// a file already compared, or a full tab. Returns whether it was added.
    pub fn add_compare_file(&mut self, tab_idx: usize, file_index: usize) -> bool {
        if file_index >= self.files.len() {
            return false;
        }
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return false;
        };
        if file_index == tab.file_index || tab.other(file_index).is_some() {
            return false;
        }
        let Some(role) = tab.next_role() else {
            return false;
        };
        tab.others
            .push(crate::state::CompareLog::new(file_index, role));
        self.update_tab_time_range(tab_idx);
        true
    }

    /// Stop comparing the tab against `file_index`.
    pub fn remove_compare_file(&mut self, tab_idx: usize, file_index: usize) {
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            tab.remove_other(file_index);
            self.update_tab_time_range(tab_idx);
        }
    }

    /// Start "Align at cursor" for compared log `file_index`: the next chart click marks its
    /// point that matches the cursor's event in log A. Needs a cursor.
    pub fn start_alignment(&mut self, tab_idx: usize, file_index: usize) {
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return;
        };
        let Some(target) = tab.cursor_time else {
            return;
        };
        if tab.other(file_index).is_none() {
            return;
        }
        tab.align = Some(crate::state::AlignPick {
            file_index,
            target: Some(target),
        });
        // Playback would move the cursor away from the event before the second click.
        self.is_playing = false;
        self.last_frame_time = None;
    }

    /// Leave "Align at cursor" without changing an offset.
    pub fn cancel_alignment(&mut self, tab_idx: usize) {
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            tab.align = None;
        }
    }

    /// Leave "Align at cursor" on every tab but the active one, so a tab or tool switch never
    /// leaves a pending pick that turns the next chart click into an offset change.
    fn cancel_alignment_elsewhere(&mut self) {
        let active = self.active_tab;
        let on_chart = self.active_tool == ActiveTool::LogViewer;
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            if tab.align.is_some() && (Some(idx) != active || !on_chart) {
                tab.align = None;
            }
        }
    }

    /// Finish "Align at cursor" with the chart click at tab time `clicked`: the picked log's
    /// offset changes so that its point under the click moves under the cursor.
    pub fn finish_alignment(&mut self, tab_idx: usize, clicked: f64) {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        let Some(pick) = tab.align.as_ref() else {
            return;
        };
        let file = pick.file_index;
        let Some(target) = pick.target.or(tab.cursor_time) else {
            return;
        };
        let offset = tab.time_offset(file) + (target - clicked);
        self.cancel_alignment(tab_idx);
        self.set_compare_offset(tab_idx, file, offset);
    }

    /// [`Self::set_compare_offset`] for the tab's first compared log (tests written for two
    /// logs).
    #[cfg(test)]
    pub(crate) fn set_b_offset(&mut self, tab_idx: usize, offset_s: f64) {
        if let Some(b) = self.tabs[tab_idx].compare_file() {
            self.set_compare_offset(tab_idx, b, offset_s);
        }
    }

    /// [`Self::start_alignment`] for the tab's first compared log.
    #[cfg(test)]
    pub(crate) fn start_b_alignment(&mut self, tab_idx: usize) {
        if let Some(b) = self.tabs[tab_idx].compare_file() {
            self.start_alignment(tab_idx, b);
        }
    }

    /// Whether the active tab waits for the "Align at cursor" click.
    pub fn picking_alignment(&self) -> bool {
        self.active_tab
            .is_some_and(|idx| self.tabs[idx].align.is_some())
    }

    /// Set a compared log's time offset in a tab and recompute its range.
    pub fn set_compare_offset(&mut self, tab_idx: usize, file_index: usize, offset_s: f64) {
        if !offset_s.is_finite() {
            return;
        }
        let Some(other) = self
            .tabs
            .get_mut(tab_idx)
            .and_then(|t| t.other_mut(file_index))
        else {
            return;
        };
        other.offset_s = offset_s;
        self.update_tab_time_range(tab_idx);
    }

    /// Get value at a specific record index for a channel (handles computed channels)
    pub fn get_value_at_record(
        &self,
        file_index: usize,
        channel_index: usize,
        record: usize,
    ) -> Option<f64> {
        if file_index >= self.files.len() {
            return None;
        }

        let file = &self.files[file_index];
        let regular_count = file.log.channels.len();

        if channel_index < regular_count {
            // Regular channel
            return file.log.value(record, channel_index);
        } else {
            // Computed channel
            let computed_idx = channel_index - regular_count;
            if let Some(computed_channels) = self.file_computed_channels.get(&file_index)
                && let Some(computed) = computed_channels.get(computed_idx)
                && let Some(cached_data) = &computed.cached_data
                && record < cached_data.len()
            {
                return Some(cached_data[record]);
            }
        }
        None
    }

    /// Get all data for a channel (handles computed channels)
    pub fn get_channel_data(&self, file_index: usize, channel_index: usize) -> Vec<f64> {
        if file_index >= self.files.len() {
            return Vec::new();
        }

        let file = &self.files[file_index];
        let regular_count = file.log.channels.len();

        if channel_index < regular_count {
            // Regular channel
            file.log.get_channel_data(channel_index)
        } else {
            // Computed channel
            let computed_idx = channel_index - regular_count;
            if let Some(computed_channels) = self.file_computed_channels.get(&file_index)
                && let Some(computed) = computed_channels.get(computed_idx)
                && let Some(cached_data) = &computed.cached_data
            {
                return cached_data.clone();
            }
            Vec::new()
        }
    }

    /// Borrow channel data without copying. Returns an empty slice for invalid
    /// indices or computed channels that haven't been evaluated yet. Used in
    /// per-frame chart paths where cloning the full channel would be wasteful.
    pub fn get_channel_data_ref(&self, file_index: usize, channel_index: usize) -> &[f64] {
        let Some(file) = self.files.get(file_index) else {
            return &[];
        };
        let regular_count = file.log.channels.len();
        if channel_index < regular_count {
            file.get_channel_column(channel_index).unwrap_or(&[])
        } else {
            let computed_idx = channel_index - regular_count;
            self.file_computed_channels
                .get(&file_index)
                .and_then(|c| c.get(computed_idx))
                .and_then(|c| c.cached_data.as_deref())
                .unwrap_or(&[])
        }
    }

    /// Get the display name of a channel by index (handles both regular and computed channels)
    pub fn get_channel_name(&self, file_index: usize, channel_index: usize) -> String {
        if file_index >= self.files.len() {
            return "Unknown".to_string();
        }

        let file = &self.files[file_index];
        let regular_count = file.log.channels.len();

        if channel_index < regular_count {
            file.log.channels[channel_index].name()
        } else {
            let computed_idx = channel_index - regular_count;
            self.file_computed_channels
                .get(&file_index)
                .and_then(|c| c.get(computed_idx))
                .map(|c| c.template.name.clone())
                .unwrap_or_else(|| "Unknown".to_string())
        }
    }

    /// Min and max of a channel's finite values (cached, handles computed channels).
    pub fn get_channel_min_max(
        &mut self,
        file_index: usize,
        channel_index: usize,
    ) -> Option<(f64, f64)> {
        self.get_channel_extrema(file_index, channel_index)
            .map(|e| (e.min, e.max))
    }

    /// Min and max of a channel's finite values with the record of each, cached in
    /// `minmax_cache` so per-frame callers never scan the column again.
    pub fn get_channel_extrema(
        &mut self,
        file_index: usize,
        channel_index: usize,
    ) -> Option<ChannelExtrema> {
        if file_index >= self.files.len() {
            return None;
        }
        let cache_key = CacheKey {
            file_index,
            channel_index,
            plot_area_id: 0, // Min/max cache is plot-independent
        };
        if let Some(&cached) = self.minmax_cache.get(&cache_key) {
            return cached;
        }

        // Scoped to release the borrow before mutating the cache below.
        let extrema = {
            let data = self.get_channel_data_ref(file_index, channel_index);
            // An empty slice is an index with no data yet (an unevaluated computed
            // channel): cheap to check again, and never cached.
            if data.is_empty() {
                return None;
            }
            ChannelExtrema::of(data)
        };
        self.minmax_cache.insert(cache_key, extrema);
        extrema
    }

    // ========================================================================
    // File and Channel Management
    // ========================================================================

    /// Remove a loaded file
    pub fn remove_file(&mut self, index: usize) {
        if index < self.files.len() {
            // An undo snapshot holds file indices of the old numbering
            self.clear_undo();
            // A marker note being typed may belong to this file
            self.commit_marker_edit();
            // Find and close the tab for this file
            if let Some(tab_idx) = self.tabs.iter().position(|t| t.file_index == index) {
                self.close_tab(tab_idx);
            }

            // Clear minmax cache entries for this file and update indices
            let mut new_minmax_cache = HashMap::new();
            for (key, value) in self.minmax_cache.drain() {
                if key.file_index == index {
                    continue;
                } else if key.file_index > index {
                    new_minmax_cache.insert(
                        CacheKey {
                            file_index: key.file_index - 1,
                            channel_index: key.channel_index,
                            plot_area_id: key.plot_area_id,
                        },
                        value,
                    );
                } else {
                    new_minmax_cache.insert(key, value);
                }
            }
            self.minmax_cache = new_minmax_cache;

            // Reset viewport-bounds memory so the next frame after a file is
            // removed picks fresh bounds from whatever data remains.
            self.chart_last_x_bounds.clear();
            // A closed tab holds file indices of the old numbering (and may be this file's)
            self.closed_tab = None;

            // File indices shift, so cached downsampled points and scatter
            // histograms are stale.
            self.downsample_cache.clear();
            self.spectrum.clear();
            self.range_stats_cache.clear();
            self.scatter_histogram_cache.clear();
            self.histogram_grid_cache.clear();

            // Clear computed channels for this file and update indices
            self.file_computed_channels.remove(&index);
            let mut new_computed_channels = HashMap::new();
            for (key, value) in self.file_computed_channels.drain() {
                if key > index {
                    new_computed_channels.insert(key - 1, value);
                } else {
                    new_computed_channels.insert(key, value);
                }
            }
            self.file_computed_channels = new_computed_channels;

            // Clear analysis results for this file and update indices
            self.analysis_results.remove(&index);
            let mut new_analysis_results = HashMap::new();
            for (key, value) in self.analysis_results.drain() {
                if key > index {
                    new_analysis_results.insert(key - 1, value);
                } else {
                    new_analysis_results.insert(key, value);
                }
            }
            self.analysis_results = new_analysis_results;

            // Every tab, whatever its own file: log B can be any file, so a tab whose own file
            // comes before `index` can still hold channels of a file after it.
            for tab in &mut self.tabs {
                tab.remap_after_file_removed(index);
            }

            let removed = self.files.remove(index);
            self.pulls.forget(removed.load_id);
            self.drop_review_of(removed.load_id, None);
            self.laps.forget_file(removed.load_id);
            self.refresh_logs_referencing(removed.load_id);
            self.health.forget(removed.load_id);
            self.starter.forget(removed.load_id);
            for tab_idx in 0..self.tabs.len() {
                self.update_tab_time_range(tab_idx);
            }

            // Reconcile selected_file from the active tab (close_tab may have set it
            // using pre-removal file indices, so re-derive from the active tab).
            if let Some(tab_idx) = self.active_tab {
                self.selected_file = Some(self.tabs[tab_idx].file_index);
            } else {
                self.selected_file = None;
            }

            // Update time range after file removal
            self.update_time_range();
        }
    }

    /// Add a channel to the active tab's selection
    pub fn add_channel(&mut self, file_index: usize, channel_index: usize) {
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return;
        };

        let tab = &self.tabs[tab_idx];

        // Only the tab's file (log A) or its comparison file (log B)
        if !tab.accepts_file(file_index) {
            self.show_toast_warning(&t!("toast.channel_from_active_tab"));
            return;
        }

        // A log-B channel that joins an unpaired log-A channel costs nothing (R2), and goes
        // into its partner's plot area whatever plot is chosen here.
        let free = self.joins_a_pair(tab_idx, file_index, channel_index);

        // Check if stacked mode is enabled
        if tab.stacked_mode {
            // In stacked mode, add to first plot with capacity
            let plot_with_capacity = tab
                .plot_areas
                .iter()
                .find(|p| free || tab.plot_has_capacity(p.id))
                .map(|p| p.id);
            if let Some(plot_id) = plot_with_capacity {
                self.add_channel_to_plot(file_index, channel_index, plot_id);
            } else {
                self.show_toast_warning(&t!("toast.plots_full", max = MAX_CHANNELS_PER_PLOT));
            }
            return;
        }

        // Single-plot mode logic (original). A compare pair counts as one channel (R2).
        if !free && tab.total_channel_units() >= MAX_CHANNELS {
            self.show_chart_full(&Self::plot_full_text());
            return;
        }

        // Check for duplicate
        if tab
            .selected_channels
            .iter()
            .any(|c| c.file_index == file_index && c.channel_index == channel_index)
        {
            self.show_toast_warning(&t!("toast.channel_already_selected"));
            return;
        }

        // In single mode a new channel goes to no plot area (F1); the switch to stacked plots
        // places it (`Tab::place_unplaced_channels`). A compare mate still joins its group's
        // area inside `insert_channel`.
        self.insert_channel(tab_idx, file_index, channel_index, None);
    }

    /// E6: what a full single plot says, with the next step in it.
    pub(crate) fn plot_full_text() -> String {
        Self::plot_full_text_in(&rust_i18n::locale())
    }

    /// [`Self::plot_full_text`] in a given language (MCP answers are English).
    pub(crate) fn plot_full_text_in(locale: &str) -> String {
        t!(
            "toast.plot_full",
            locale = locale,
            max = MAX_CHANNELS,
            total = MAX_TOTAL_CHANNELS
        )
        .to_string()
    }

    /// Say why a channel did not go on the chart. When the reason is the single plot's cap,
    /// the toast carries a *Use stacked plots* button (E6); any other reason is a plain
    /// warning.
    #[track_caller]
    pub(crate) fn show_chart_full(&mut self, reason: &str) {
        let full_single_plot = self.active_tab.and_then(|i| {
            let tab = &self.tabs[i];
            (!tab.stacked_mode && tab.total_channel_units() >= MAX_CHANNELS).then_some(tab.id)
        });
        // Only for that cap: "already on the chart" has nothing stacked plots would fix
        let full_single_plot = full_single_plot.filter(|_| reason == Self::plot_full_text());
        match full_single_plot {
            Some(tab_id) => self.show_toast_action(
                reason,
                ToastType::Warning,
                ToastAction::UseStackedPlots(tab_id),
            ),
            None => self.show_toast_warning(reason),
        }
    }

    /// Where the next computed channel of the tab is drawn: the plot area index (`None` in
    /// single mode before any plot area exists), or why the chart cannot take it. The same
    /// plot choice and caps as a log channel (`add_channel`); a computed channel is never
    /// part of a compare group, so it always costs one unit.
    pub(crate) fn computed_chart_place(&self, tab_idx: usize) -> Result<Option<usize>, String> {
        self.computed_chart_place_in(tab_idx, &rust_i18n::locale())
    }

    /// [`Self::computed_chart_place`] with the reason in a given language: an MCP handler
    /// passes `i18n::MCP_LOCALE`, because MCP text is English whatever the UI language is.
    pub(crate) fn computed_chart_place_in(
        &self,
        tab_idx: usize,
        locale: &str,
    ) -> Result<Option<usize>, String> {
        let tab = &self.tabs[tab_idx];
        if tab.stacked_mode {
            if tab.total_cap_units() >= MAX_TOTAL_CHANNELS {
                return Err(t!(
                    "toast.total_full",
                    locale = locale,
                    max = MAX_TOTAL_CHANNELS
                )
                .to_string());
            }
            return tab
                .plot_areas
                .iter()
                .position(|p| tab.plot_has_capacity(p.id))
                .map(Some)
                .ok_or_else(|| {
                    t!(
                        "toast.plots_full",
                        locale = locale,
                        max = MAX_CHANNELS_PER_PLOT
                    )
                    .to_string()
                });
        }
        if tab.total_channel_units() >= MAX_CHANNELS {
            return Err(Self::plot_full_text_in(locale));
        }
        Ok(None)
    }

    /// Put computed channel `computed_idx` of `file_idx` on the active tab's chart: the one
    /// path for the computed-channel manager, the Analysis window, the lap delta and MCP.
    /// The channel goes into a plot area, so it also draws in stacked mode (until 4.2.0 two
    /// of the three callers only selected it, and a stacked chart never drew it).
    pub(crate) fn add_computed_to_chart(
        &mut self,
        file_idx: usize,
        computed_idx: usize,
    ) -> Result<(), String> {
        self.add_computed_to_plot(file_idx, computed_idx, None)
    }

    /// [`Self::add_computed_to_chart`] with a refusal in a given language (MCP: English).
    pub(crate) fn add_computed_to_chart_in(
        &mut self,
        file_idx: usize,
        computed_idx: usize,
        locale: &str,
    ) -> Result<(), String> {
        self.add_computed_to_plot_in(file_idx, computed_idx, None, locale)
    }

    /// [`Self::add_computed_to_chart`] with the plot the user works in (`prefer`, a plot
    /// area id): the Channels list sends a clicked channel to the active plot. The plot is
    /// used when the tab is stacked and it has room; else the usual first plot with room.
    pub(crate) fn add_computed_to_plot(
        &mut self,
        file_idx: usize,
        computed_idx: usize,
        prefer: Option<usize>,
    ) -> Result<(), String> {
        self.add_computed_to_plot_in(file_idx, computed_idx, prefer, &rust_i18n::locale())
    }

    fn add_computed_to_plot_in(
        &mut self,
        file_idx: usize,
        computed_idx: usize,
        prefer: Option<usize>,
        locale: &str,
    ) -> Result<(), String> {
        let tab_idx = self
            .active_tab
            .ok_or_else(|| t!("toast.no_active_tab", locale = locale).to_string())?;
        if self.tabs[tab_idx].file_index != file_idx {
            return Err(t!("toast.channel_from_active_tab", locale = locale).to_string());
        }
        let computed = self
            .file_computed_channels
            .get(&file_idx)
            .and_then(|list| list.get(computed_idx))
            .ok_or("Channel not found")?;
        let channel =
            crate::parsers::Channel::Computed(crate::parsers::types::ComputedChannelInfo {
                name: computed.name().to_string(),
                formula: computed.formula().to_string(),
                unit: computed.unit().to_string(),
            });
        // A virtual index: the log's channel count + the computed channel's place
        let channel_index = self.files[file_idx].log.channels.len() + computed_idx;
        if self.tabs[tab_idx]
            .selected_channels
            .iter()
            .any(|c| c.file_index == file_idx && c.channel_index == channel_index)
        {
            return Err(t!("toast.channel_already_on_chart", locale = locale).to_string());
        }
        let mut plot = self.computed_chart_place_in(tab_idx, locale)?;
        let tab = &self.tabs[tab_idx];
        if let Some(id) = prefer.filter(|&id| tab.stacked_mode && tab.plot_has_capacity(id))
            && let Some(at) = tab.plot_areas.iter().position(|p| p.id == id)
        {
            plot = Some(at);
        }
        let color_index = self.new_color_index(tab_idx);
        let tab = &mut self.tabs[tab_idx];
        tab.selected_channels.push(SelectedChannel {
            file_index: file_idx,
            channel_index,
            channel,
            color_index,
        });
        let new_idx = tab.selected_channels.len() - 1;
        if let Some(area) = plot.and_then(|p| tab.plot_areas.get_mut(p)) {
            area.channel_indices.push(new_idx);
        }
        Ok(())
    }

    /// Remove a channel from the active tab's selection
    pub fn remove_channel(&mut self, index: usize) {
        // remove_channel_from_plot handles both stacked and single-plot modes
        self.remove_channel_from_plot(index);
    }

    /// Get the selected channels for the active tab
    pub fn get_selected_channels(&self) -> &[SelectedChannel] {
        if let Some(tab_idx) = self.active_tab {
            &self.tabs[tab_idx].selected_channels
        } else {
            &[]
        }
    }

    /// Get the channel search string for the active tab
    pub fn get_channel_search(&self) -> &str {
        if let Some(tab_idx) = self.active_tab {
            &self.tabs[tab_idx].channel_search
        } else {
            ""
        }
    }

    /// Set the channel search string for the active tab
    pub fn set_channel_search(&mut self, search: String) {
        if let Some(tab_idx) = self.active_tab {
            self.tabs[tab_idx].channel_search = search;
        }
    }

    // ============================================================================
    // Stacked Plot Area Management
    // ============================================================================

    /// Switch the tab with this id to stacked plots (the action on the "plot is full" toast,
    /// E6). Does nothing when the tab is gone or already stacked.
    pub(crate) fn use_stacked_plots(&mut self, tab_id: u64) {
        let Some(tab_idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        if self.tabs[tab_idx].stacked_mode {
            return;
        }
        let front = self.active_tab.replace(tab_idx);
        self.toggle_stacked_mode();
        self.active_tab = front;
    }

    /// Toggle stacked plot mode for the active tab
    pub fn toggle_stacked_mode(&mut self) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };

        let tab = &mut self.tabs[tab_idx];
        if tab.stacked_mode {
            // To the single plot. The plot areas are kept (F1): until 4.2.0 the switch put
            // every channel in the first plot and deleted the others, so a look at the single
            // plot cost the user their stacked view.
            let units = tab.total_channel_units();
            if units > MAX_CHANNELS {
                self.show_toast_warning(&t!(
                    "toast.single_too_many",
                    max = MAX_CHANNELS,
                    count = units
                ));
                return;
            }
            tab.stacked_mode = false;
            self.show_toast_success(&t!("toast.single_mode"));
        } else {
            tab.stacked_mode = true;
            tab.place_unplaced_channels();
            self.show_toast_success(&t!("toast.stacked_mode"));
        }
    }

    /// Give selected channel `idx` of the active tab palette slot `slot` (the card's Colour
    /// menu). A compare group is the channels with one slot, so the whole group moves, and
    /// channels that had `slot` take the old one: two groups never end up in one slot.
    pub(crate) fn set_channel_colour(&mut self, idx: usize, slot: usize) {
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get_mut(i)) else {
            return;
        };
        let Some(old) = tab.selected_channels.get(idx).map(|c| c.color_index) else {
            return;
        };
        if old == slot {
            return;
        }
        for channel in &mut tab.selected_channels {
            if channel.color_index == old {
                channel.color_index = slot;
            } else if channel.color_index == slot {
                channel.color_index = old;
            }
        }
    }

    /// A channel clicked in the Channels panel: in stacked mode it goes to the active plot
    /// (D-7), else where `add_channel` puts it. `add_channel` keeps its own rule (the first
    /// plot with room) because MCP `select_channel` calls it.
    pub(crate) fn add_channel_from_list(&mut self, file_index: usize, channel_index: usize) {
        let active = self.active_tab.and_then(|i| {
            let tab = &self.tabs[i];
            tab.stacked_mode
                .then_some(tab.active_plot)
                .flatten()
                .filter(|id| tab.plot_areas.iter().any(|p| p.id == *id))
        });
        match active {
            Some(plot) => self.add_channel_to_plot(file_index, channel_index, plot),
            None => self.add_channel(file_index, channel_index),
        }
    }

    /// Create a new plot area in the active tab
    pub fn create_plot_area(&mut self, name: String) {
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return;
        };

        let tab = &mut self.tabs[tab_idx];

        // Limit number of plot areas (reasonable maximum)
        if tab.plot_areas.len() >= MAX_PLOT_AREAS {
            self.show_toast_warning(&t!("toast.plot_areas_max"));
            return;
        }

        let new_id = tab.next_plot_area_id;
        tab.next_plot_area_id += 1;

        let new_plot = PlotArea::new(new_id, name);

        // No need to redistribute heights - each plot has its own independent pixel height

        tab.plot_areas.push(new_plot);
        self.show_toast_success(&t!("toast.plot_area_created"));
    }

    /// Put log channels of `file_index` in a new plot area of their own with *Same scale* on
    /// (S4), so a plot the user built is not changed. `false` when the tab has no room for
    /// another plot.
    pub(crate) fn add_channels_in_new_plot(
        &mut self,
        tab_idx: usize,
        file_index: usize,
        channels: &[usize],
        name: String,
    ) -> bool {
        let adds: usize = if self.tabs[tab_idx].others.len() > 1 {
            channels
                .iter()
                .map(|&c| self.lines_added(tab_idx, file_index, c))
                .sum()
        } else {
            channels.len()
        };
        let tab = &mut self.tabs[tab_idx];
        if tab.plot_areas.len() >= MAX_PLOT_AREAS
            || tab.total_cap_units() + adds > MAX_TOTAL_CHANNELS
        {
            return false;
        }
        let mut area = PlotArea::new(tab.next_plot_area_id, name);
        area.same_scale = true;
        tab.next_plot_area_id += 1;
        tab.plot_areas.push(area);
        let plot_idx = tab.plot_areas.len() - 1;
        for &channel in channels {
            self.insert_channel(tab_idx, file_index, channel, Some(plot_idx));
        }
        true
    }

    /// Put log channels `missing` of `file_index` in the plot that already shows one of
    /// `shown` (same file) and turn *Same scale* on there (S4), so a value and its target share
    /// one range when one of them was on the chart before. `false` when none of `shown` is in a
    /// plot.
    pub(crate) fn add_channels_beside(
        &mut self,
        tab_idx: usize,
        file_index: usize,
        shown: &[usize],
        missing: &[usize],
    ) -> bool {
        let tab = &self.tabs[tab_idx];
        let Some(plot_idx) = tab
            .selected_channels
            .iter()
            .enumerate()
            .filter(|(_, c)| c.file_index == file_index && shown.contains(&c.channel_index))
            .find_map(|(i, _)| plot_of(tab, i))
        else {
            return false;
        };
        self.tabs[tab_idx].plot_areas[plot_idx].same_scale = true;
        for &channel in missing {
            self.insert_channel(tab_idx, file_index, channel, Some(plot_idx));
        }
        true
    }

    /// Delete a plot area and remove its channels
    pub fn delete_plot_area(&mut self, plot_area_id: usize) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };

        let tab = &mut self.tabs[tab_idx];

        // Can't delete if it's the only plot
        if tab.plot_areas.len() <= 1 {
            self.show_toast_warning(&t!("toast.plot_area_last"));
            return;
        }

        // Find plot area index
        let plot_idx = tab.plot_areas.iter().position(|p| p.id == plot_area_id);
        if plot_idx.is_none() {
            return;
        }
        let before = UndoSnapshot::TabView(Box::new(TabView::of(tab)));

        let plot_idx = plot_idx.unwrap();
        let plot = &tab.plot_areas[plot_idx];

        // Remove all channels in this plot (in reverse order to maintain indices)
        let mut indices_to_remove: Vec<usize> = plot.channel_indices.clone();
        indices_to_remove.sort_by(|a, b| b.cmp(a)); // Sort descending

        for idx in indices_to_remove {
            if idx < tab.selected_channels.len() {
                tab.selected_channels.remove(idx);
            }
        }

        // Update all plot areas' channel indices (shift down for removed channels)
        let removed_indices: std::collections::HashSet<usize> =
            plot.channel_indices.iter().copied().collect();

        for other_plot in &mut tab.plot_areas {
            if other_plot.id != plot_area_id {
                // Remove indices that were in the deleted plot
                other_plot
                    .channel_indices
                    .retain(|idx| !removed_indices.contains(idx));

                // Shift indices down for channels after the removed ones
                for idx in &mut other_plot.channel_indices {
                    let shift_amount = removed_indices.iter().filter(|&&r| r < *idx).count();
                    *idx -= shift_amount;
                }
            }
        }

        // Remove the plot area
        tab.plot_areas.remove(plot_idx);

        // No need to redistribute heights - each plot maintains its own pixel height

        self.toast_with_undo(&t!("toast.plot_removed"), ToastType::Success, before);
    }

    /// Add a channel to a specific plot area (stacked mode)
    pub fn add_channel_to_plot(
        &mut self,
        file_index: usize,
        channel_index: usize,
        plot_area_id: usize,
    ) {
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return;
        };

        let tab = &self.tabs[tab_idx];

        // Only the tab's file (log A) or its comparison file (log B)
        if !tab.accepts_file(file_index) {
            self.show_toast_warning(&t!("toast.channel_from_active_tab"));
            return;
        }

        // A channel that joins a compare group costs no plot unit (R2).
        let free = self.joins_a_pair(tab_idx, file_index, channel_index);

        // Check total channel limit (a compare group counts as one with one compared log, R2;
        // every line counts with two)
        if self.over_total_cap(tab_idx, file_index, channel_index, MAX_TOTAL_CHANNELS) {
            self.show_toast_warning(&t!("toast.total_full", max = MAX_TOTAL_CHANNELS));
            return;
        }

        // Find the plot area
        let plot_idx = tab.plot_areas.iter().position(|p| p.id == plot_area_id);
        if plot_idx.is_none() {
            self.show_toast_error(&t!("toast.plot_area_not_found"));
            return;
        }

        let plot = &tab.plot_areas[plot_idx.unwrap()];

        // Check plot area capacity
        if !free && !tab.plot_has_capacity(plot_area_id) {
            self.show_toast_warning(&t!(
                "toast.plot_area_full",
                name = plot.name.clone(),
                max = MAX_CHANNELS_PER_PLOT
            ));
            return;
        }

        // Check for duplicate
        if tab
            .selected_channels
            .iter()
            .any(|c| c.file_index == file_index && c.channel_index == channel_index)
        {
            self.show_toast_warning(&t!("toast.channel_already_selected"));
            return;
        }

        self.insert_channel(tab_idx, file_index, channel_index, plot_idx);
    }

    /// Push a checked, not-yet-selected log channel into a tab, in plot area `plot_idx`. While
    /// the tab compares logs (D5): a channel whose name matches a selected channel of another
    /// log, in a group with no member from this log, joins that group (same colour slot, same
    /// plot area); a log-A channel brings the matches of every compared log along.
    fn insert_channel(
        &mut self,
        tab_idx: usize,
        file_index: usize,
        channel_index: usize,
        plot_idx: Option<usize>,
    ) {
        // Log channels only: a computed channel has its own path
        let Some(channel) = self.files[file_index]
            .log
            .channels
            .get(channel_index)
            .cloned()
        else {
            return;
        };
        let role = self.tabs[tab_idx].role_of_file(file_index);
        let mate = if self.tabs[tab_idx].is_comparing() {
            self.group_without(tab_idx, role, &channel.name())
        } else {
            None
        };
        let tab = &self.tabs[tab_idx];
        let color_index = match mate {
            Some(m) => tab.selected_channels[m].color_index,
            None => self.new_color_index(tab_idx),
        };
        let plot_idx = mate.and_then(|m| plot_of(tab, m)).or(plot_idx);

        let tab = &mut self.tabs[tab_idx];
        tab.selected_channels.push(SelectedChannel {
            file_index,
            channel_index,
            channel,
            color_index,
        });
        let new_idx = tab.selected_channels.len() - 1;
        if let Some(plot) = plot_idx.and_then(|i| tab.plot_areas.get_mut(i)) {
            plot.channel_indices.push(new_idx);
        }
        if role == LogRole::A {
            self.fill_group(tab_idx, new_idx);
        }

        // Track channel selection for analytics
        analytics::track_channel_selected(self.tabs[tab_idx].selected_channels.len());
    }

    /// Whether adding log channel `channel_index` of `file_index` joins an existing compare
    /// group: it then costs no channel unit (R2).
    fn joins_a_pair(&self, tab_idx: usize, file_index: usize, channel_index: usize) -> bool {
        let tab = &self.tabs[tab_idx];
        tab.is_comparing()
            && self
                .files
                .get(file_index)
                .and_then(|f| f.log.channels.get(channel_index))
                .is_some_and(|c| {
                    self.group_without(tab_idx, tab.role_of_file(file_index), &c.name())
                        .is_some()
                })
    }

    /// The lines a pick of log channel `channel_index` of `file_index` adds: itself, and for a
    /// log-A channel the match of every compared log `fill_group` can bring along (an upper
    /// bound: a match already selected is counted too).
    fn lines_added(&self, tab_idx: usize, file_index: usize, channel_index: usize) -> usize {
        let tab = &self.tabs[tab_idx];
        if tab.role_of_file(file_index) != LogRole::A {
            return 1;
        }
        let Some(name) = self
            .files
            .get(file_index)
            .and_then(|f| f.log.channels.get(channel_index))
            .map(|c| c.name())
        else {
            return 1;
        };
        1 + tab
            .others
            .iter()
            .filter(|o| self.matching_channel(o.file_index, &name).is_some())
            .count()
    }

    /// Whether picking a log channel would pass the total cap. With two compared logs every
    /// line counts, joins included; otherwise a group is one unit and joining one is free (R2).
    fn over_total_cap(
        &self,
        tab_idx: usize,
        file_index: usize,
        channel_index: usize,
        cap: usize,
    ) -> bool {
        let tab = &self.tabs[tab_idx];
        if tab.others.len() > 1 {
            tab.total_cap_units() + self.lines_added(tab_idx, file_index, channel_index) > cap
        } else {
            !self.joins_a_pair(tab_idx, file_index, channel_index)
                && tab.total_channel_units() >= cap
        }
    }

    /// The name two logs' channels are matched on: the normalized display name (when field
    /// normalization is on), case-insensitive, so `Engine Speed` pairs with `RPM`.
    fn pair_key(&self, name: &str) -> String {
        let name = if self.field_normalization {
            crate::normalize::normalize_channel_name_with_custom(
                name,
                Some(&self.custom_normalizations),
            )
        } else {
            name.to_string()
        };
        name.to_lowercase()
    }

    /// The first log channel of `file_index` that pairs with `name`. Log channels only:
    /// computed channels are not paired (R3).
    fn matching_channel(&self, file_index: usize, name: &str) -> Option<usize> {
        let key = self.pair_key(name);
        self.files
            .get(file_index)?
            .log
            .channels
            .iter()
            .position(|c| self.pair_key(&c.name()) == key)
    }

    /// A selected log channel of another log than `role` that pairs with `name`, in a group with
    /// no member from `role`: a channel of `role` with that name would join its group.
    fn group_without(&self, tab_idx: usize, role: LogRole, name: &str) -> Option<usize> {
        let tab = &self.tabs[tab_idx];
        let key = self.pair_key(name);
        (0..tab.selected_channels.len()).find(|&i| {
            let c = &tab.selected_channels[i];
            tab.log_role(c) != role
                && !c.channel.is_computed()
                && self.pair_key(&c.channel.name()) == key
                && !tab.group_roles(i).contains(&role)
        })
    }

    /// Give the log channel at `idx` a member from every compared log its group lacks: a
    /// selected channel of that log with the same name, alone in its group, takes the slot;
    /// otherwise the log's matching channel is added beside it. No match leaves the group
    /// without that log (its card says so).
    fn fill_group(&mut self, tab_idx: usize, idx: usize) {
        let tab = &self.tabs[tab_idx];
        let Some(first) = tab.selected_channels.get(idx) else {
            return;
        };
        if first.channel.is_computed() {
            return;
        }
        let (name, color_index) = (first.channel.name(), first.color_index);
        let others: Vec<(usize, LogRole)> =
            tab.others.iter().map(|o| (o.file_index, o.role)).collect();
        for (file, role) in others {
            let tab = &self.tabs[tab_idx];
            if tab.group_roles(idx).contains(&role) {
                continue;
            }
            let key = self.pair_key(&name);
            let alone = (0..tab.selected_channels.len()).find(|&i| {
                let c = &tab.selected_channels[i];
                c.file_index == file
                    && !c.channel.is_computed()
                    && self.pair_key(&c.channel.name()) == key
                    && tab.group_mates(i).next().is_none()
            });
            if let Some(i) = alone {
                self.tabs[tab_idx].selected_channels[i].color_index = color_index;
                continue;
            }
            let Some(channel) = self.matching_channel(file, &name) else {
                continue;
            };
            let tab = &mut self.tabs[tab_idx];
            if tab
                .selected_channels
                .iter()
                .any(|c| c.file_index == file && c.channel_index == channel)
            {
                continue;
            }
            let plot_idx = plot_of(tab, idx);
            tab.selected_channels.push(SelectedChannel {
                file_index: file,
                channel_index: channel,
                channel: self.files[file].log.channels[channel].clone(),
                color_index,
            });
            let new_idx = tab.selected_channels.len() - 1;
            if let Some(plot) = plot_idx.and_then(|i| tab.plot_areas.get_mut(i)) {
                plot.channel_indices.push(new_idx);
            }
        }
    }

    /// Fill the group of every selected log-A channel (after a log is added).
    pub fn pair_selected_channels(&mut self, tab_idx: usize) {
        let count = self
            .tabs
            .get(tab_idx)
            .map_or(0, |t| t.selected_channels.len());
        for a_idx in 0..count {
            if self.tabs[tab_idx].log_role(&self.tabs[tab_idx].selected_channels[a_idx])
                == LogRole::A
            {
                self.fill_group(tab_idx, a_idx);
            }
        }
    }

    /// A colour slot for a new channel that is not half of a pair. While comparing, it also
    /// skips slots whose palette colour is already on screen (the palette is 8 in Color blind
    /// mode), so an unpaired line never looks like the other half of a pair.
    fn new_color_index(&self, tab_idx: usize) -> usize {
        let tab = &self.tabs[tab_idx];
        if !tab.is_comparing() {
            return crate::state::next_color_index(&tab.selected_channels);
        }
        let distinct = if self.color_blind_mode || self.high_contrast {
            8
        } else {
            10
        };
        let used: HashSet<usize> = tab
            .selected_channels
            .iter()
            .map(|c| c.color_index)
            .collect();
        let colours: HashSet<usize> = used.iter().map(|i| i % distinct).collect();
        (0..distinct)
            .find(|i| !used.contains(i) && !colours.contains(i))
            .unwrap_or_else(|| crate::state::next_color_index(&tab.selected_channels))
    }

    /// Remove a selected channel and its whole compare group from the active tab.
    pub fn remove_pair(&mut self, idx: usize) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };
        let tab = &mut self.tabs[tab_idx];
        let mut doomed = vec![idx];
        doomed.extend(tab.group_mates(idx).collect::<Vec<_>>());
        doomed.sort_unstable_by(|a, b| b.cmp(a));
        for i in doomed {
            tab.remove_selected_channel(i);
        }
    }

    /// Make `file_index` the tab's only compared log and pair the channels already selected.
    /// Choosing the current log again changes nothing, so a half the user removed stays removed.
    pub fn choose_compare_file(&mut self, tab_idx: usize, file_index: Option<usize>) {
        if self.set_compare_file(tab_idx, file_index) && file_index.is_some() {
            self.pair_selected_channels(tab_idx);
        }
    }

    /// Add a compared log from the Compare row and fill the groups of the channels already
    /// selected. A full tab says so.
    pub fn add_compare_log(&mut self, tab_idx: usize, file_index: usize) {
        if self.add_compare_file(tab_idx, file_index) {
            self.pair_selected_channels(tab_idx);
        } else if self
            .tabs
            .get(tab_idx)
            .is_some_and(|t| t.next_role().is_none())
        {
            self.show_toast_warning(&t!(
                "compare.full",
                max = crate::state::MAX_COMPARE_LOGS + 1
            ));
        }
    }

    /// "Open file…" in a tab's Compare row: a file already loaded is added at once; otherwise
    /// it loads, and is added to that tab when it finishes.
    pub fn open_compare_file(&mut self, tab_idx: usize, path: PathBuf) {
        if let Some(file_index) = self.files.iter().position(|f| f.path == path) {
            self.add_compare_log(tab_idx, file_index);
            return;
        }
        let tab_id = self.tabs[tab_idx].id;
        // One request per open, not per tab: a tab may wait for two files
        self.pending_compare
            .retain(|(p, id)| !(*id == tab_id && *p == path));
        self.pending_compare.push((path.clone(), tab_id));
        self.start_loading_file(path);
    }

    /// After a load: if a tab asked for this file as log B, set it there and make that tab
    /// active again (the load made the new file's own tab active). A closed tab's request is
    /// dropped.
    fn finish_compare_request(&mut self, file_index: usize) {
        let path = &self.files[file_index].path;
        let Some(pos) = self.pending_compare.iter().position(|(p, _)| p == path) else {
            return;
        };
        let (_, tab_id) = self.pending_compare.remove(pos);
        if let Some(tab_idx) = self.tabs.iter().position(|t| t.id == tab_id) {
            // Over the cap the file stays in its own tab only, and the toast says so
            self.add_compare_log(tab_idx, file_index);
            self.active_tab = Some(tab_idx);
            self.selected_file = Some(self.tabs[tab_idx].file_index);
        }
    }

    /// Remove a channel from a plot area and from selected channels
    pub fn remove_channel_from_plot(&mut self, channel_idx: usize) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };

        self.tabs[tab_idx].remove_selected_channel(channel_idx);
    }

    /// Move a channel from one plot area to another
    pub fn move_channel_to_plot(&mut self, channel_idx: usize, target_plot_id: usize) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };

        let tab = &mut self.tabs[tab_idx];

        // Find current plot containing this channel
        let current_plot_idx = tab
            .plot_areas
            .iter()
            .position(|p| p.channel_indices.contains(&channel_idx));

        // Find target plot
        let target_plot_idx = tab.plot_areas.iter().position(|p| p.id == target_plot_id);

        if current_plot_idx.is_none() || target_plot_idx.is_none() {
            return;
        }

        let current_idx = current_plot_idx.unwrap();
        let target_idx = target_plot_idx.unwrap();

        if current_idx == target_idx {
            return; // Already in target plot
        }

        // A compare group moves as one unit (R2): moving one member moves the group, and
        // joining a member already in the target plot costs nothing.
        let mates: Vec<usize> = tab.group_mates(channel_idx).collect();
        let joins_partner = mates
            .iter()
            .any(|p| tab.plot_areas[target_idx].channel_indices.contains(p));
        if !joins_partner && !tab.plot_has_capacity(target_plot_id) {
            let name = tab.plot_areas[target_idx].name.clone();
            self.show_toast_warning(&t!(
                "toast.plot_area_full",
                name = name,
                max = MAX_CHANNELS_PER_PLOT
            ));
            return;
        }

        let moving: Vec<usize> = std::iter::once(channel_idx).chain(mates).collect();
        for plot in &mut tab.plot_areas {
            plot.channel_indices.retain(|idx| !moving.contains(idx));
        }
        tab.plot_areas[target_idx].channel_indices.extend(moving);
    }

    /// Adjust plot heights after resize drag
    pub fn adjust_plot_heights(&mut self, plot_idx: usize, delta_pixels: f32) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };

        let plot_count = self.tabs[tab_idx].plot_areas.len();

        if plot_idx >= plot_count {
            return; // Invalid plot index
        }

        // Adjust only the current plot's height (independent of others)
        let current_height = self.tabs[tab_idx].plot_areas[plot_idx].height_pixels;
        let new_height = (current_height + delta_pixels).max(MIN_PLOT_HEIGHT);

        self.tabs[tab_idx].plot_areas[plot_idx].height_pixels = new_height;

        // No need to adjust other plots - each plot has independent height
    }

    // ============================================================================
    // Plot Layouts (issue #124, docs/plans/2026-12-08-plot-layouts.md)
    // ============================================================================

    /// The tab's view as a layout called `name`: plot mode, plot areas, and the log-A channels
    /// by name (log B follows from pairing, D8). Single-plot mode records every selected log-A
    /// channel, since that mode draws them all whatever plot area they are in.
    pub(crate) fn capture_plot_layout(&self, tab_idx: usize, name: &str) -> PlotLayout {
        let tab = &self.tabs[tab_idx];
        let entry = |idx: usize| {
            let c = tab.selected_channels.get(idx)?;
            (tab.log_role(c) == LogRole::A).then(|| LayoutChannel {
                name: c.channel.name(),
                computed: c.channel.is_computed(),
            })
        };
        let plots = if tab.stacked_mode {
            tab.plot_areas
                .iter()
                .map(|p| LayoutPlot {
                    name: p.name.clone(),
                    height_px: p.height_pixels,
                    collapsed: p.collapsed,
                    channels: p.channel_indices.iter().filter_map(|&i| entry(i)).collect(),
                    same_scale: p.same_scale,
                })
                .collect()
        } else {
            let first = tab.plot_areas.first();
            vec![LayoutPlot {
                name: first.map_or_else(|| PlotArea::default_name(1), |p| p.name.clone()),
                height_px: first.map_or(300.0, |p| p.height_pixels),
                collapsed: false,
                channels: (0..tab.selected_channels.len()).filter_map(entry).collect(),
                same_scale: tab.single_same_scale,
            }]
        };
        PlotLayout {
            name: name.to_string(),
            stacked: tab.stacked_mode,
            plots,
        }
    }

    /// Save the active tab's view as layout `name`, replacing a layout of that name (D8).
    /// Returns `true` once the layout is in the library (even if writing the file failed).
    pub fn save_plot_layout(&mut self, name: &str) -> bool {
        let name = name.trim();
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return false;
        };
        if name.is_empty() {
            self.show_toast_warning(&t!("layouts.name_required"));
            return false;
        }
        let layout = self.capture_plot_layout(tab_idx, name);
        if layout.channel_count() == 0 {
            self.show_toast_warning(&t!("layouts.nothing_to_save"));
            return false;
        }
        self.plot_layouts.refresh();
        let replaced = self.plot_layouts.upsert(layout);
        self.selected_plot_layout = Some(name.to_string());
        if let Err(e) = self.plot_layouts.save() {
            self.show_toast_error(&t!("layouts.save_failed", error = e));
        } else if replaced {
            self.show_toast_success(&t!("layouts.replaced", name = name));
        } else {
            self.show_toast_success(&t!("layouts.saved", name = name));
        }
        true
    }

    /// Delete the saved layout `name`.
    pub fn delete_plot_layout(&mut self, name: &str) {
        self.plot_layouts.refresh();
        if !self.plot_layouts.remove(name) {
            return;
        }
        if self.selected_plot_layout.as_deref() == Some(name) {
            self.selected_plot_layout = None;
        }
        if let Err(e) = self.plot_layouts.save() {
            self.show_toast_error(&t!("layouts.save_failed", error = e));
        } else {
            self.show_toast_success(&t!("layouts.deleted", name = name));
        }
    }

    /// Apply the saved layout `name` to the active tab and say what matched (D7).
    pub fn apply_saved_plot_layout(&mut self, name: &str) {
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return;
        };
        let Some(layout) = self.plot_layouts.find(name).cloned() else {
            return;
        };
        let before = self.view_snapshot(tab_idx);
        let report = self.apply_plot_layout(tab_idx, &layout);
        // An entry that named an already-added channel is not a channel the log lacks.
        let total = layout.channel_count() - report.duplicates;
        let mut message = t!(
            "layouts.applied",
            name = name,
            added = report.added,
            total = total
        )
        .to_string();
        if !report.missing.is_empty() {
            const SHOWN: usize = 5;
            let mut names = report.missing[..report.missing.len().min(SHOWN)].join(", ");
            if report.missing.len() > SHOWN {
                names.push_str(&format!(", +{}", report.missing.len() - SHOWN));
            }
            message.push(' ');
            message.push_str(&t!("layouts.missing", names = names));
        }
        if report.over_capacity > 0 {
            message.push(' ');
            message.push_str(&t!("layouts.over_capacity", count = report.over_capacity));
        }
        let kind = if report.added == total {
            ToastType::Success
        } else {
            ToastType::Warning
        };
        match before {
            Some(before) => self.toast_with_undo(&message, kind, before),
            None => self.show_toast_with_type(&message, kind),
        }
    }

    /// Replace tab `tab_idx`'s channels, plot areas and plot mode with `layout` (D5). Channel
    /// names resolve against the tab's own file (D4); log-B partners are re-added by
    /// `insert_channel` as usual. The caps of D6 apply.
    pub(crate) fn apply_plot_layout(&mut self, tab_idx: usize, layout: &PlotLayout) -> ApplyReport {
        let mut report = ApplyReport::default();
        let file_index = self.tabs[tab_idx].file_index;

        // Single-plot mode has one plot area holding every channel.
        let plots: Vec<LayoutPlot> = if layout.stacked {
            layout.plots.iter().take(MAX_PLOT_AREAS).cloned().collect()
        } else {
            let first = layout.plots.first();
            vec![LayoutPlot {
                name: first.map_or_else(String::new, |p| p.name.clone()),
                height_px: first.map_or(300.0, |p| p.height_px),
                collapsed: false,
                channels: layout
                    .plots
                    .iter()
                    .flat_map(|p| p.channels.iter().cloned())
                    .collect(),
                same_scale: first.is_some_and(|p| p.same_scale),
            }]
        };
        report.over_capacity += layout
            .plots
            .iter()
            .skip(MAX_PLOT_AREAS)
            .filter(|_| layout.stacked)
            .map(|p| p.channels.len())
            .sum::<usize>();

        let tab = &mut self.tabs[tab_idx];
        for idx in (0..tab.selected_channels.len()).rev() {
            tab.remove_selected_channel(idx);
        }
        tab.stacked_mode = layout.stacked;
        tab.plot_areas = plots
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let name = if p.name.trim().is_empty() {
                    PlotArea::default_name(i + 1)
                } else {
                    p.name.clone()
                };
                let mut area = PlotArea::new(i, name);
                if p.height_px.is_finite() {
                    area.height_pixels = p.height_px.max(MIN_PLOT_HEIGHT);
                }
                area.collapsed = layout.stacked && p.collapsed;
                area.same_scale = layout.stacked && p.same_scale;
                area
            })
            .collect();
        if !layout.stacked {
            tab.single_same_scale = plots.first().is_some_and(|p| p.same_scale);
        }
        if tab.plot_areas.is_empty() {
            tab.plot_areas
                .push(PlotArea::new(0, PlotArea::default_name(1)));
        }
        tab.next_plot_area_id = tab.plot_areas.len();

        let total_cap = if layout.stacked {
            MAX_TOTAL_CHANNELS
        } else {
            MAX_CHANNELS
        };
        for (plot_idx, plot) in plots.iter().enumerate() {
            for entry in &plot.channels {
                let resolved = if entry.computed {
                    self.resolve_layout_computed(file_index, &entry.name)
                } else {
                    self.resolve_layout_channel(file_index, &entry.name)
                };
                let Some(channel_index) = resolved else {
                    report.missing.push(entry.name.clone());
                    continue;
                };
                let tab = &self.tabs[tab_idx];
                if tab
                    .selected_channels
                    .iter()
                    .any(|c| c.file_index == file_index && c.channel_index == channel_index)
                {
                    report.duplicates += 1; // two entries name this channel
                    continue;
                }
                if tab.channel_units(&tab.plot_areas[plot_idx].channel_indices)
                    >= MAX_CHANNELS_PER_PLOT
                    || if layout.stacked {
                        self.over_total_cap(tab_idx, file_index, channel_index, total_cap)
                    } else {
                        tab.total_channel_units() >= total_cap
                    }
                {
                    report.over_capacity += 1;
                    continue;
                }
                if entry.computed {
                    self.insert_computed_channel(tab_idx, file_index, channel_index, plot_idx);
                } else {
                    self.insert_channel(tab_idx, file_index, channel_index, Some(plot_idx));
                }
                report.added += 1;
            }
        }
        report
    }

    /// The log channel of `file_index` a layout entry called `name` means (D4): exact name,
    /// then case-insensitive, then the same `pair_key` (normalized display name).
    pub(crate) fn resolve_layout_channel(&self, file_index: usize, name: &str) -> Option<usize> {
        let channels = &self.files.get(file_index)?.log.channels;
        let names: Vec<String> = channels.iter().map(|c| c.name()).collect();
        let lower = name.to_lowercase();
        names
            .iter()
            .position(|n| n == name)
            .or_else(|| names.iter().position(|n| n.to_lowercase() == lower))
            .or_else(|| self.matching_channel(file_index, name))
    }

    /// The virtual channel index of the computed channel called `name` already applied to
    /// `file_index`. Layouts never create computed channels (D4).
    pub(crate) fn resolve_layout_computed(&self, file_index: usize, name: &str) -> Option<usize> {
        let regular = self.files.get(file_index)?.log.channels.len();
        self.file_computed_channels
            .get(&file_index)?
            .iter()
            .position(|c| c.template.name == name)
            .map(|i| regular + i)
    }

    /// Push the computed channel at virtual index `channel_index` into plot area `plot_idx`.
    /// Computed channels are never paired (R3).
    fn insert_computed_channel(
        &mut self,
        tab_idx: usize,
        file_index: usize,
        channel_index: usize,
        plot_idx: usize,
    ) {
        let regular = self.files[file_index].log.channels.len();
        let Some(computed) = self
            .file_computed_channels
            .get(&file_index)
            .and_then(|c| c.get(channel_index - regular))
        else {
            return;
        };
        let channel =
            crate::parsers::Channel::Computed(crate::parsers::types::ComputedChannelInfo {
                name: computed.template.name.clone(),
                formula: computed.template.formula.clone(),
                unit: computed.template.unit.clone(),
            });
        let color_index = self.new_color_index(tab_idx);
        let tab = &mut self.tabs[tab_idx];
        tab.selected_channels.push(SelectedChannel {
            file_index,
            channel_index,
            channel,
            color_index,
        });
        let new_idx = tab.selected_channels.len() - 1;
        if let Some(plot) = tab.plot_areas.get_mut(plot_idx) {
            plot.channel_indices.push(new_idx);
        }
    }

    // ============================================================================

    /// Switch to a tab for the given file, creating one if it doesn't exist
    pub fn switch_to_file_tab(&mut self, file_index: usize) {
        // Check if a tab already exists for this file
        if let Some(tab_idx) = self.tabs.iter().position(|t| t.file_index == file_index) {
            self.active_tab = Some(tab_idx);
            self.selected_file = Some(file_index);
        } else {
            // Create a new tab for this file
            let file_name = self.files[file_index].name.clone();
            let tab = Tab::new(file_index, file_name);
            self.tabs.push(tab);
            self.active_tab = Some(self.tabs.len() - 1);
            self.selected_file = Some(file_index);
        }
    }

    /// Close a tab by index
    pub fn close_tab(&mut self, tab_index: usize) {
        if tab_index >= self.tabs.len() {
            return;
        }

        // Kept for View → Reopen closed tab (F5): the log stays loaded, so the view can
        // come back. One tab only.
        self.closed_tab = Some(Box::new(self.tabs.remove(tab_index)));
        self.settle_undo();

        // Adjust active_tab if needed
        if self.tabs.is_empty() {
            self.active_tab = None;
            self.selected_file = None;
        } else if let Some(active) = self.active_tab {
            if active >= self.tabs.len() {
                self.active_tab = Some(self.tabs.len() - 1);
            } else if active > tab_index {
                self.active_tab = Some(active - 1);
            }
            // Update selected_file to match the new active tab
            if let Some(tab_idx) = self.active_tab {
                self.selected_file = Some(self.tabs[tab_idx].file_index);
            }
        }
    }

    /// View → Reopen closed tab (Cmd/Ctrl+Shift+W): the last closed tab with its channels,
    /// plots and cursor, while its log is still loaded and has no tab of its own.
    pub fn reopen_closed_tab(&mut self) {
        let Some(tab) = self.closed_tab.take() else {
            return;
        };
        // `closed_tab` is dropped wherever file or channel indices change, so its indices
        // are good; a log that got a new tab meanwhile keeps that one
        if tab.file_index >= self.files.len()
            || self.tabs.iter().any(|t| t.file_index == tab.file_index)
        {
            return;
        }
        self.selected_file = Some(tab.file_index);
        self.tabs.push(*tab);
        self.active_tab = Some(self.tabs.len() - 1);
    }

    /// Whether *Reopen closed tab* has a tab to bring back.
    pub(crate) fn can_reopen_tab(&self) -> bool {
        self.closed_tab.as_ref().is_some_and(|tab| {
            tab.file_index < self.files.len()
                && !self.tabs.iter().any(|t| t.file_index == tab.file_index)
        })
    }

    /// Switch the active tool. The single entry point for the tool switcher,
    /// menu radios, and Cmd+1..5, so analytics and table-tool selection
    /// reset stay in one place.
    pub fn set_active_tool(&mut self, tool: ActiveTool) {
        if self.active_tool == tool {
            return;
        }
        self.active_tool = tool;
        // A tool without a timeline cannot show or stop a playback (C5)
        if !self.timeline_visible() {
            self.stop_playback();
        }
        self.table_generator.clear_selection();
        self.cancel_alignment_elsewhere();
        analytics::track_tool_switched(tool.name());
    }

    /// Show a side panel. Every door to a panel goes through here: the rail, the View menu,
    /// the shortcuts and the *Open setup* buttons (C3).
    pub fn open_panel(&mut self, panel: crate::state::ActivePanel) {
        self.active_panel = panel;
    }

    /// Why View → Track Map cannot open the map, or `None` when it can (C4).
    pub(crate) fn track_map_block(&self) -> Option<String> {
        if self.active_tab.is_none() {
            Some(rust_i18n::t!("tools.needs_log").to_string())
        } else if !self.data_panel_has_content() {
            Some(rust_i18n::t!("track_map.needs_gps").to_string())
        } else {
            None
        }
    }

    /// Whether the Track Map is on screen in the active tab.
    pub(crate) fn track_map_shown(&self) -> bool {
        self.active_tool == ActiveTool::LogViewer
            && self.data_panel_should_show()
            && !self.hidden_widgets.contains("track_map")
    }

    /// View → Track Map: show the map beside the chart, or hide it.
    pub(crate) fn toggle_track_map(&mut self) {
        let Some(tab_idx) = self.active_tab else {
            return;
        };
        if self.track_map_block().is_some() {
            return;
        }
        if self.track_map_shown() {
            self.tabs[tab_idx].data_panel_state.visible = false;
        } else {
            // The map is beside the Log Viewer's chart
            self.set_active_tool(ActiveTool::LogViewer);
            self.hidden_widgets.remove("track_map");
            self.tabs[tab_idx].data_panel_state.visible = true;
        }
    }

    /// Get the cursor time for the active tab
    pub fn get_cursor_time(&self) -> Option<f64> {
        self.active_tab.and_then(|idx| self.tabs[idx].cursor_time)
    }

    /// Set the cursor time for the active tab
    pub fn set_cursor_time(&mut self, time: Option<f64>) {
        if let Some(tab_idx) = self.active_tab {
            self.tabs[tab_idx].cursor_time = time;
        }
    }

    /// Get the cursor record for the active tab
    pub fn get_cursor_record(&self) -> Option<usize> {
        self.active_tab.and_then(|idx| self.tabs[idx].cursor_record)
    }

    /// Set the cursor record for the active tab
    pub fn set_cursor_record(&mut self, record: Option<usize>) {
        if let Some(tab_idx) = self.active_tab {
            self.tabs[tab_idx].cursor_record = record;
        }
    }

    /// Get the time range for the active tab
    pub fn get_time_range(&self) -> Option<(f64, f64)> {
        self.active_tab.and_then(|idx| self.tabs[idx].time_range)
    }

    /// Set the time range for the active tab
    pub fn set_time_range(&mut self, range: Option<(f64, f64)>) {
        if let Some(tab_idx) = self.active_tab {
            self.tabs[tab_idx].time_range = range;
        }
    }

    /// Get whether the chart has been interacted with for the active tab
    pub fn get_chart_interacted(&self) -> bool {
        self.active_tab
            .map(|idx| self.tabs[idx].chart_interacted)
            .unwrap_or(false)
    }

    /// Set the chart interacted state for the active tab
    pub fn set_chart_interacted(&mut self, interacted: bool) {
        if let Some(tab_idx) = self.active_tab {
            self.tabs[tab_idx].chart_interacted = interacted;
        }
    }

    /// Get the pending jump-to-time request for the active tab
    pub fn get_jump_to_time(&self) -> Option<f64> {
        self.active_tab.and_then(|idx| self.tabs[idx].jump_to_time)
    }

    /// Set a jump-to-time request for the active tab (chart will center on this time)
    pub fn set_jump_to_time(&mut self, time: Option<f64>) {
        if let Some(tab_idx) = self.active_tab {
            self.tabs[tab_idx].jump_to_time = time;
        }
    }

    /// Clear the jump-to-time request for the active tab
    pub fn clear_jump_to_time(&mut self) {
        if let Some(tab_idx) = self.active_tab {
            self.tabs[tab_idx].jump_to_time = None;
        }
    }

    /// Get the scatter plot state for the active tab
    pub fn get_scatter_plot_state(&self) -> Option<&ScatterPlotState> {
        self.active_tab
            .map(|idx| &self.tabs[idx].scatter_plot_state)
    }

    /// Get mutable scatter plot state for the active tab
    pub fn get_scatter_plot_state_mut(&mut self) -> Option<&mut ScatterPlotState> {
        self.active_tab
            .map(|idx| &mut self.tabs[idx].scatter_plot_state)
    }

    /// Get the left scatter plot config for the active tab
    pub fn get_scatter_left(&self) -> Option<&ScatterPlotConfig> {
        self.active_tab
            .map(|idx| &self.tabs[idx].scatter_plot_state.left)
    }

    /// Get mutable left scatter plot config for the active tab
    pub fn get_scatter_left_mut(&mut self) -> Option<&mut ScatterPlotConfig> {
        self.active_tab
            .map(|idx| &mut self.tabs[idx].scatter_plot_state.left)
    }

    /// Get the right scatter plot config for the active tab
    pub fn get_scatter_right(&self) -> Option<&ScatterPlotConfig> {
        self.active_tab
            .map(|idx| &self.tabs[idx].scatter_plot_state.right)
    }

    /// Get mutable right scatter plot config for the active tab
    pub fn get_scatter_right_mut(&mut self) -> Option<&mut ScatterPlotConfig> {
        self.active_tab
            .map(|idx| &mut self.tabs[idx].scatter_plot_state.right)
    }

    // ========================================================================
    // Computed Channels
    // ========================================================================

    /// Get the list of available channel names for the active file
    pub fn get_available_channel_names(&self) -> Vec<String> {
        if let Some(tab_idx) = self.active_tab {
            let file_idx = self.tabs[tab_idx].file_index;
            if file_idx < self.files.len() {
                return self.files[file_idx]
                    .log
                    .channels
                    .iter()
                    .map(|c| c.name())
                    .collect();
            }
        }
        Vec::new()
    }

    /// Get computed channels for the active file
    pub fn get_file_computed_channels(&self) -> &[ComputedChannel] {
        if let Some(tab_idx) = self.active_tab {
            let file_idx = self.tabs[tab_idx].file_index;
            if let Some(channels) = self.file_computed_channels.get(&file_idx) {
                return channels;
            }
        }
        &[]
    }

    /// Get mutable computed channels for the active file
    pub fn get_file_computed_channels_mut(&mut self) -> Option<&mut Vec<ComputedChannel>> {
        if let Some(tab_idx) = self.active_tab {
            let file_idx = self.tabs[tab_idx].file_index;
            return self.file_computed_channels.get_mut(&file_idx);
        }
        None
    }

    /// Add a computed channel to the active file
    pub fn add_computed_channel(&mut self, computed: ComputedChannel) {
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return;
        };

        let file_idx = self.tabs[tab_idx].file_index;
        self.file_computed_channels
            .entry(file_idx)
            .or_default()
            .push(computed);
    }

    /// After computed channel `computed_idx` of file `file_idx` is removed, fix every scatter
    /// plot and histogram that reads that file (its channel indices shift down one past the
    /// removed one).
    pub(crate) fn remap_selections_after_computed_removed(
        &mut self,
        file_idx: usize,
        computed_idx: usize,
    ) {
        // An undo snapshot holds channel indices of the old numbering
        self.clear_undo();
        self.closed_tab = None;
        let Some(file) = self.files.get(file_idx) else {
            return;
        };
        let removed = file.log.channels.len() + computed_idx;
        for tab in &mut self.tabs {
            let tab_file = tab.file_index;
            for config in [
                &mut tab.scatter_plot_state.left,
                &mut tab.scatter_plot_state.right,
            ] {
                if config.file_index.unwrap_or(tab_file) == file_idx {
                    config.remap_after_channel_removed(removed);
                }
            }
            // The histogram always reads the tab's own file (log A)
            if tab_file == file_idx {
                tab.histogram_state
                    .config
                    .remap_after_channel_removed(removed);
                // So does the Track Map's colour
                tab.data_panel_state
                    .track_map
                    .remap_color_after_channel_removed(removed);
            }
        }
    }

    /// Remove a computed channel from the active file
    pub fn remove_computed_channel(&mut self, index: usize) {
        if let Some(tab_idx) = self.active_tab {
            let file_idx = self.tabs[tab_idx].file_index;
            // A lap channel: the three go together, as *Hide delta* takes them away
            if self
                .file_computed_channels
                .get(&file_idx)
                .and_then(|c| c.get(index))
                .is_some_and(|c| matches!(c.source, crate::computed::ComputedSource::Lap(_)))
            {
                // Taking the channels away cannot be refused
                let _ = self.set_lap_channels(file_idx, false);
                return;
            }
            // One core for every removal: it also takes the channel off every tab's chart
            // and shifts the later computed channels' selections down one
            self.remove_file_computed_channel(file_idx, index);
        }
    }

    /// Save the computed channel library to disk
    pub fn save_computed_library(&mut self) {
        if let Err(e) = self.computed_library.save() {
            self.show_toast_error(&t!("toast.library_save_failed", error = e));
        } else {
            self.show_toast_success(&t!("toast.library_saved"));
        }
    }

    // ========================================================================
    // Auto-Update System
    // ========================================================================

    /// Check for updates because the user asked (menu, Settings, About). Its result is
    /// always reported, also "up to date" and a failure.
    pub fn start_update_check(&mut self) {
        self.start_update_check_with(true, crate::updater::check_for_updates);
    }

    /// Start an update check in the background. `manual` is a check the user asked for; the
    /// startup check reports only an available update.
    fn start_update_check_with(
        &mut self,
        manual: bool,
        check: impl FnOnce() -> UpdateCheckResult + Send + 'static,
    ) {
        // A manual request while the startup check runs makes that check report
        self.update_check_manual |= manual;

        // Don't start if already checking or downloading
        if matches!(
            self.update_state,
            UpdateState::Checking | UpdateState::Downloading
        ) {
            return;
        }

        self.update_state = UpdateState::Checking;

        let (sender, receiver) = channel();
        self.update_check_receiver = Some(receiver);

        thread::spawn(move || {
            let _ = sender.send(check());
        });
    }

    /// Start downloading update in background
    pub fn start_update_download(&mut self, url: String) {
        self.update_state = UpdateState::Downloading;

        let (sender, receiver) = channel();
        self.update_download_receiver = Some(receiver);

        thread::spawn(move || {
            let result = crate::updater::download_update(&url);
            let _ = sender.send(result);
        });
    }

    /// Check for completed update operations
    fn check_update_complete(&mut self) {
        // Check for update check completion
        if let Some(receiver) = &self.update_check_receiver
            && let Ok(result) = receiver.try_recv()
        {
            match result {
                UpdateCheckResult::UpdateAvailable(info) => {
                    self.update_state = UpdateState::UpdateAvailable(info);
                    self.show_update_dialog = true;
                    analytics::track_update_checked(true);
                }
                UpdateCheckResult::UpToDate => {
                    self.update_state = UpdateState::Idle;
                    analytics::track_update_checked(false);
                    // Only show toast for manual checks (not startup)
                    if self.update_check_manual {
                        self.show_toast_success(&t!("toast.up_to_date"));
                    }
                }
                UpdateCheckResult::Error(e) => {
                    self.update_state = UpdateState::Error(e.clone());
                    // Only show error toast for manual checks
                    if self.update_check_manual {
                        self.show_toast_error(&t!("toast.update_check_failed", error = &e));
                    }
                }
            }
            self.update_check_receiver = None;
            self.update_check_manual = false;
            self.startup_check_done = true;
        }

        // Check for download completion
        if let Some(receiver) = &self.update_download_receiver
            && let Ok(result) = receiver.try_recv()
        {
            match result {
                DownloadResult::Success(path) => {
                    self.update_state = UpdateState::ReadyToInstall(path);
                    self.show_toast_success(&t!("toast.update_downloaded"));
                }
                DownloadResult::Error(e) => {
                    self.update_state = UpdateState::Error(e.clone());
                    self.show_toast_error(&t!("toast.download_failed", error = &e));
                }
            }
            self.update_download_receiver = None;
        }
    }

    /// Check for updates on startup (runs once)
    fn check_startup_update(&mut self) {
        if !self.startup_check_done && self.auto_check_updates {
            self.start_update_check_with(false, crate::updater::check_for_updates);
        }
    }

    // ========================================================================
    // Toast Notifications
    // ========================================================================

    /// Show a toast message with a specific type
    #[track_caller]
    pub fn show_toast_with_type(&mut self, message: &str, toast_type: ToastType) {
        self.push_toast(message, toast_type, None, std::panic::Location::caller());
    }

    /// Show a toast with a button (E1). It stays 10 s and takes clicks inside its own
    /// rectangle only.
    #[track_caller]
    pub(crate) fn show_toast_action(
        &mut self,
        message: &str,
        toast_type: ToastType,
        action: ToastAction,
    ) {
        self.push_toast(
            message,
            toast_type,
            Some(action),
            std::panic::Location::caller(),
        );
    }

    /// Put a toast at the end of the queue (the bottom of the stack).
    ///
    /// The same message is not shown twice: the older copy goes. An error also replaces the
    /// sticky error its own call site raised before. Over [`Toast::MAX_SHOWN`], the oldest toast
    /// that is not sticky goes, or the oldest when all are.
    fn push_toast(
        &mut self,
        message: &str,
        kind: ToastType,
        action: Option<ToastAction>,
        source: &'static std::panic::Location<'static>,
    ) {
        self.toasts.retain(|t| {
            let same_text = t.kind == kind && t.message == message;
            let same_error = kind == ToastType::Error && t.sticky() && t.source == source;
            !(same_text || same_error)
        });
        while self.toasts.len() >= Toast::MAX_SHOWN {
            let oldest = self.toasts.iter().position(|t| !t.sticky()).unwrap_or(0);
            self.toasts.remove(oldest);
        }
        self.next_toast_id += 1;
        self.toasts.push_back(Toast {
            id: self.next_toast_id,
            message: message.to_string(),
            kind,
            shown: std::time::Instant::now(),
            action,
            source,
            height: 0.0,
        });
    }

    /// Take one toast down.
    pub(crate) fn dismiss_toast(&mut self, id: u64) {
        self.toasts.retain(|t| t.id != id);
    }

    /// The newest toast: its text and type.
    #[cfg(test)]
    pub(crate) fn last_toast(&self) -> Option<(&str, ToastType)> {
        self.toasts.back().map(|t| (t.message.as_str(), t.kind))
    }

    /// Show an info toast (blue) - default for general messages
    #[track_caller]
    pub fn show_toast(&mut self, message: &str) {
        self.show_toast_with_type(message, ToastType::Info);
    }

    /// Show a success toast (green)
    #[track_caller]
    pub fn show_toast_success(&mut self, message: &str) {
        self.show_toast_with_type(message, ToastType::Success);
    }

    /// Show a warning toast (amber)
    #[track_caller]
    pub fn show_toast_warning(&mut self, message: &str) {
        self.show_toast_with_type(message, ToastType::Warning);
    }

    /// Show an error toast (red)
    #[track_caller]
    pub fn show_toast_error(&mut self, message: &str) {
        self.show_toast_with_type(message, ToastType::Error);
    }

    // ========================================================================
    // Drag and Drop
    // ========================================================================

    /// Handle file drops
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped_files: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        self.accept_dropped_files(dropped_files);
    }

    /// Open what was dropped on the window. Never refused: a drop during a load joins the
    /// load queue (`start_loading_file`), so no file is ignored without a message.
    pub(crate) fn accept_dropped_files(&mut self, dropped_files: Vec<PathBuf>) {
        if dropped_files.is_empty() {
            return;
        }
        // A tune never reaches the log loader (so it is not a failed load): it is told
        // apart by its first bytes and attached to a log (tune design T7)
        let (tunes, logs): (Vec<PathBuf>, Vec<PathBuf>) =
            dropped_files.into_iter().partition(|p| is_tune_file(p));
        // A tune with the file name of a log is that log's (`run1.msq` with `run1.mlg`).
        // Logs of the drop come first (in the tune's own folder before another), then the
        // logs that load or wait, then the open ones. Each log takes one tune per drop
        let stem = |p: &std::path::Path| p.file_stem().map(|s| s.to_string_lossy().to_lowercase());
        let mut known: Vec<PathBuf> = logs.clone();
        known.extend(self.loading_path.iter().cloned());
        known.extend(self.pending_loads.iter().cloned());
        known.extend(self.files.iter().map(|f| f.path.clone()));
        let mut taken: Vec<PathBuf> = Vec::new();
        let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut unpaired: Vec<PathBuf> = Vec::new();
        for tune in tunes {
            let fits = |log: &&PathBuf| {
                !taken.contains(log) && stem(log).is_some() && stem(log) == stem(&tune)
            };
            let own = known
                .iter()
                .find(|log| fits(log) && log.parent() == tune.parent())
                .or_else(|| known.iter().find(fits))
                .cloned();
            match own {
                Some(log) => {
                    taken.push(log.clone());
                    pairs.push((log, tune));
                }
                None => unpaired.push(tune),
            }
        }
        if unpaired.len() == 1 {
            // One tune without a log of its name goes to the first log of the drop that has
            // no tune. Dropped by itself while a log loads it is for that log (the newest
            // one dropped), not for the tab that happens to be in front
            let loading = self
                .load_receiver
                .is_some()
                .then(|| self.pending_loads.last().or(self.loading_path.as_ref()))
                .flatten()
                .cloned();
            let free = logs.iter().find(|log| !taken.contains(log)).cloned();
            match free.or(if logs.is_empty() { loading } else { None }) {
                Some(log) => pairs.push((log, unpaired.remove(0))),
                None if logs.is_empty() && pairs.is_empty() => {
                    self.open_tune_file(unpaired.remove(0))
                }
                // Every log of the drop has its tune already
                None => {}
            }
        }
        // Which log a tune is for cannot be known when two or more have no log of their
        // name, and a wrong tune is not a visible fault: they are named, never guessed
        self.tunes_not_attached.extend(unpaired.iter().map(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        }));
        for (log, tune) in pairs {
            // The log is open already: attach now, it will not load again
            match self.files.iter().position(|f| f.path == log) {
                Some(i) => self.attach_tune(i, tune),
                None => {
                    // One tune per waiting log; a new drop for the same log replaces it
                    self.pending_tunes.retain(|(l, _)| *l != log);
                    self.pending_tunes.push((log, tune));
                }
            }
        }
        // First file loads immediately; the rest queue behind it
        for path in logs {
            self.start_loading_file(path);
        }
        // With a load on its way the warning waits for the end of the batch, or the load
        // and attach toasts push it out before it is read
        if self.load_receiver.is_none() {
            self.report_tunes_not_attached();
        }
    }

    /// Name the dropped tunes that went to no log. Called after the toasts of the drop or
    /// of its load batch, so it is the newest.
    fn report_tunes_not_attached(&mut self) {
        if self.tunes_not_attached.is_empty() {
            return;
        }
        let names = std::mem::take(&mut self.tunes_not_attached).join(", ");
        self.show_toast_warning(&t!("toast.tunes_not_attached", names = names));
    }

    /// Whether the timeline (transport and scrubber) is on screen: a log with a time range in
    /// a tool that has a cursor. The playback keys follow this, so they act only where the
    /// user can see the result.
    pub(crate) fn timeline_visible(&self) -> bool {
        self.get_time_range().is_some()
            && self.active_tool != ActiveTool::ScatterPlot
            && self.active_tool.generator_kind().is_none()
    }

    /// Stop playback and reset the frame timer
    fn stop_playback(&mut self) {
        self.is_playing = false;
        self.last_frame_time = None;
    }

    // ========================================================================
    // Keyboard Shortcuts
    // ========================================================================

    /// Handle keyboard shortcuts
    pub(crate) fn handle_keyboard_shortcuts(&mut self, ctx: &egui::Context) {
        use crate::ui::shortcuts::Shortcut;
        let pressed = |shortcut: Shortcut| ctx.input(|i| shortcut.pressed(i));
        // egui gives up the focus on Escape before this runs, so "a field had the focus"
        // is read from the frame before
        let focus_now = ctx.memory(|m| m.focused().is_some());
        let had_focus = std::mem::replace(&mut self.focus_last_frame, focus_now);

        // ⌘F - Find by condition; ⌘G / ⇧⌘G - next / previous place. Before the focus check:
        // the find box keeps the focus after Enter, and a text field uses neither key.
        if pressed(Shortcut::Find) {
            self.focus_find(ctx);
            return;
        }
        if pressed(Shortcut::FindNext) {
            self.find_step(true);
            return;
        }
        if pressed(Shortcut::FindPrevious) {
            self.find_step(false);
            return;
        }

        // Don't handle shortcuts when a text field or other widget has keyboard focus
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }

        // ⌘Z - Undo the last undoable action (plot delete, layout or starter view, ...).
        // Below the focus check: in a text field ⌘Z is the field's own undo.
        if pressed(Shortcut::Undo) {
            self.undo_last();
            return;
        }

        // ? - the shortcuts window
        if pressed(Shortcut::Help) {
            self.show_shortcuts = !self.show_shortcuts;
            return;
        }

        // M - Add a marker at the cursor or on the selected range
        if self.active_tool == ActiveTool::LogViewer && pressed(Shortcut::AddMarker) {
            self.add_marker_here();
            return;
        }

        // ⌘O - Open file
        if pressed(Shortcut::Open) {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(t!("files.filter_logs"), crate::state::SUPPORTED_EXTENSIONS)
                .pick_file()
            {
                self.start_loading_file(path);
            }
            return;
        }

        // ⌘W - Close current tab
        if pressed(Shortcut::ReopenTab) {
            self.reopen_closed_tab();
            return;
        }

        if pressed(Shortcut::CloseTab) {
            if let Some(tab_idx) = self.active_tab {
                self.close_tab(tab_idx);
            }
            return;
        }

        // ⌘1..9 - Switch tool. The digits follow `ActiveTool::ALL`, not the grouped row.
        if let Some(tool) = ActiveTool::ALL
            .into_iter()
            .find(|tool| pressed(Shortcut::Tool(*tool)))
        {
            self.set_active_tool(tool);
            return;
        }

        // ⌘⇧F/C/T and ⌘, - Switch panels
        if let Some(panel) = crate::state::ActivePanel::ALL
            .into_iter()
            .find(|panel| pressed(Shortcut::Panel(*panel)))
        {
            self.open_panel(panel);
            return;
        }

        // ⌘E - open the ExportDialog for the current view, or say why it cannot export.
        // Above the playback check: every tool that exports has this key.
        if pressed(Shortcut::Export) {
            self.request_export();
            return;
        }

        // Escape - stop playback, in any tool
        if pressed(Shortcut::StopPlayback) {
            // While nothing plays, Escape closes the review bar (G5)
            // and nothing else on screen takes the key: a window, a popup, a range being
            // selected or an alignment pick. (A text field never gets here: see above.)
            let window_open = ctx.memory(|m| {
                m.areas()
                    .visible_layer_ids()
                    .iter()
                    .any(|l| l.order == egui::Order::Middle)
            });
            let taken = window_open
                || had_focus
                || egui::Popup::is_any_open(ctx)
                || self.range_armed
                || self.range_anchor.is_some()
                || self.picking_alignment();
            if !self.is_playing && !taken && self.review_shown() {
                self.review = None;
            }
            self.stop_playback();
            return;
        }

        ctx.input(|i| {
            let shift = i.modifiers.shift;

            // Playback and cursor keys need the timeline on screen, not a selected channel:
            // the Histogram and Health show it with no Log Viewer channel, and Space must
            // not start a playback that a tool without a timeline cannot show or stop.
            if !self.timeline_visible() {
                return;
            }

            // Arrow Left - step one record backward (Shift = 10 records)
            if i.key_pressed(Shortcut::StepBack.keys().logical_key) {
                self.stop_playback();
                if let Some(tab_idx) = self.active_tab {
                    let file_index = self.tabs[tab_idx].file_index;
                    if file_index < self.files.len() {
                        let times = self.files[file_index].log.get_times_as_f64();
                        let current = self.get_cursor_record().unwrap_or(0);
                        let step = if shift { -10 } else { -1 };
                        if let Some(new_record) =
                            crate::state::arrow_step(times, self.get_cursor_time(), current, step)
                        {
                            self.set_cursor_time(Some(times[new_record]));
                            self.set_cursor_record(Some(new_record));
                        }
                    }
                }
                return;
            }

            // Arrow Right - step one record forward (Shift = 10 records)
            if i.key_pressed(Shortcut::StepForward.keys().logical_key) {
                self.stop_playback();
                if let Some(tab_idx) = self.active_tab {
                    let file_index = self.tabs[tab_idx].file_index;
                    if file_index < self.files.len() {
                        let times = self.files[file_index].log.get_times_as_f64();
                        let current = self.get_cursor_record().unwrap_or(0);
                        let step = if shift { 10 } else { 1 };
                        if let Some(new_record) =
                            crate::state::arrow_step(times, self.get_cursor_time(), current, step)
                        {
                            self.set_cursor_time(Some(times[new_record]));
                            self.set_cursor_record(Some(new_record));
                        }
                    }
                }
                return;
            }

            // Home - jump to start of log
            if i.key_pressed(Shortcut::Start.keys().logical_key) {
                self.stop_playback();
                if let Some((min, _)) = self.get_time_range() {
                    self.set_cursor_time(Some(min));
                    let record = self.find_record_at_time(min);
                    self.set_cursor_record(record);
                }
                return;
            }

            // End - jump to end of log
            if i.key_pressed(Shortcut::End.keys().logical_key) {
                self.stop_playback();
                if let Some((_, max)) = self.get_time_range() {
                    self.set_cursor_time(Some(max));
                    let record = self.find_record_at_time(max);
                    self.set_cursor_record(record);
                }
                return;
            }

            // Spacebar to toggle play/pause
            if i.key_pressed(Shortcut::PlayPause.keys().logical_key) {
                self.is_playing = !self.is_playing;
                if self.is_playing {
                    // Reset frame time when starting playback
                    self.last_frame_time = Some(std::time::Instant::now());
                    // Initialize cursor if not set
                    if self.get_cursor_time().is_none()
                        && let Some((min, _)) = self.get_time_range()
                    {
                        self.set_cursor_time(Some(min));
                        let record = self.find_record_at_time(min);
                        self.set_cursor_record(record);
                    }
                }
            }
        });
    }

    // ========================================================================
    // MCP Integration
    // ========================================================================

    /// Process pending IPC commands from the MCP server
    fn process_ipc_commands(&mut self, ctx: &egui::Context) {
        // Collect commands first to avoid borrowing issues
        let mut pending_commands = Vec::new();

        if let Some(server) = &self.ipc_server {
            // Collect up to 10 commands per frame to avoid blocking the UI
            for _ in 0..10 {
                let Some(cmd) = server.poll_command() else {
                    break;
                };
                pending_commands.push(cmd);
            }
        }

        // If we hit the batch cap, more commands may be queued; their arrival
        // repaints may have coalesced into this frame, so schedule another.
        if pending_commands.len() == 10 {
            ctx.request_repaint();
        }

        // Now process the collected commands
        for (command, response_sender) in pending_commands {
            let response = self.handle_ipc_command(command);
            let _ = response_sender.send(response);
        }
    }
}

// ============================================================================
// eframe::App Implementation
// ============================================================================

impl eframe::App for UltraLogApp {
    /// Called by eframe on the auto-save interval (~30s) and at shutdown.
    /// Syncs live preference fields into UserSettings and persists on change,
    /// so toggles made anywhere in the UI survive a restart.
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        self.save_marker_draft();
        let settings = UserSettings {
            version: self.user_settings.version,
            language: self.language,
            scroll_to_zoom: self.scroll_to_zoom,
            show_grid: self.show_grid,
            hover_readout: self.hover_readout,
            recent_files: self.recent_files.clone(),
            grid_opacity: self.grid_opacity,
            unit_preferences: self.unit_preferences.clone(),
            font_scale: self.font_scale,
            color_blind_mode: self.color_blind_mode,
            ultra_intensity: self.ultra_intensity,
            high_contrast: self.high_contrast,
            export: self.export_choice,
            power_unit: self.power_unit,
            health_auto: self.health.auto,
            health_limits: self.health.limits,
            field_normalization: self.field_normalization,
            cursor_tracking: self.cursor_tracking,
            auto_check_updates: self.auto_check_updates,
            custom_normalizations: self.custom_normalizations.clone(),
            tile_provider: self.tile_provider,
            tile_cache_max_mb: self.tile_cache_max_mb,
            tiles_enabled: self.tiles_enabled,
            tile_opacity: self.tile_opacity,
            tile_grayscale: self.tile_grayscale,
            tile_privacy_notice_seen: !self.tile_notice_seen.is_empty(),
            tile_notice_seen: self.tile_notice_seen.clone(),
            hidden_widgets: self.hidden_widgets.clone(),
            hints_seen: self.hints_seen.clone(),
            open_sections: self.open_sections.clone(),
            view_window_seconds: self.view_window_seconds,
            open_with: self.open_with,
            favourite_channels: self.favourite_channels.clone(),
            compact_cards: self.compact_cards,
        };
        if settings != self.user_settings {
            self.user_settings = settings;
            if let Err(e) = self.user_settings.save() {
                tracing::warn!("Failed to save settings: {}", e);
            }
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Exit if update installation requires it (updater script is waiting)
        if self.should_exit_for_update {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        self.cancel_alignment_elsewhere();
        self.check_marker_edit();
        self.settle_find_focus(ctx);
        // A section opened or closed last frame: keep it for the next save
        if let Some(states) = crate::ui::components::section::take_changed(ctx) {
            self.open_sections = states;
        }

        // Rebuild fonts and theme if the language, font scale or a theme setting changed
        self.sync_fonts(ctx);
        self.sync_theme(ctx);
        self.settle_undo();
        let button_down = ctx.input(|i| i.pointer.any_down());
        self.settle_pull_changes(button_down);
        self.settle_health_limits(button_down);

        // Check for updates on startup (runs once)
        self.check_startup_update();

        // Check for completed update operations
        self.check_update_complete();

        // Check for completed background loads
        self.check_loading_complete();

        // Handle file drops
        self.handle_dropped_files(ctx);

        // Update playback (advances cursor if playing)
        self.update_playback(ctx);

        // Handle keyboard shortcuts
        self.handle_keyboard_shortcuts(ctx);

        // Handle IPC commands from MCP server
        self.process_ipc_commands(ctx);

        // Tile workers can finish while the map widget is not being rendered.
        // Drain their responses here and invalidate obsolete requests whenever
        // the active view no longer displays the tile layer.
        crate::ui::widgets::track_map::maintain_tile_source(ctx, self);

        // Request repaint while loading or updating (for spinner animation)
        if matches!(self.loading_state, LoadingState::Loading(_))
            || matches!(
                self.update_state,
                UpdateState::Checking | UpdateState::Downloading
            )
        {
            ctx.request_repaint();
        }

        self.render_drop_overlay(ctx);

        // Toast notifications
        self.render_toast(ctx);

        // Modal windows
        self.render_normalization_editor(ctx);
        self.render_update_dialog(ctx);
        self.render_computed_channels_manager(ctx);
        self.render_export_dialog(ctx);
        self.render_about_window(ctx);
        self.render_formula_editor(ctx);
        self.render_analysis_panel(ctx);
        self.render_laps_window(ctx);
        self.render_lap_overlay(ctx);
        self.render_spectrum_window(ctx);
        self.render_shortcuts_window(ctx);
        self.render_what_moved_window(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let _side_panel_width = self.render_root(ui);
    }
}

impl UltraLogApp {
    /// The whole window's UI (menu bar, tool switcher, panels, central view). `eframe::App::ui`
    /// only calls this, so a test can run real frames without an `eframe::Frame`. Returns the
    /// side panel's width, which `side_panel_width_tests` checks.
    pub(crate) fn render_root(&mut self, ui: &mut egui::Ui) -> f32 {
        // Menu bar at top with padding
        let menu_frame = egui::Frame::NONE
            .fill(self.tokens.bg_void)
            .inner_margin(egui::Margin {
                left: 10,
                right: 10,
                top: 8,
                bottom: 8,
            });

        egui::Panel::top("menu_bar")
            .frame(menu_frame)
            .show(ui, |ui| {
                self.render_menu_bar(ui);
            });

        // Tool switcher panel (pill tabs)
        // High contrast separates surfaces by borders, not by shade.
        let hc_outline = if self.high_contrast {
            egui::Stroke::new(1.0, self.tokens.line)
        } else {
            egui::Stroke::NONE
        };
        let tool_switcher_frame = egui::Frame::NONE
            .fill(self.tokens.bg_panel)
            .stroke(hc_outline)
            .inner_margin(egui::Margin::symmetric(12, 0));

        egui::Panel::top("tool_switcher")
            .frame(tool_switcher_frame)
            .show(ui, |ui| {
                self.render_tool_switcher(ui);
            });

        let panel_frame = egui::Frame::NONE
            .fill(self.tokens.bg_panel)
            .stroke(hc_outline)
            .inner_margin(egui::Margin::symmetric(10, 10));

        // Activity bar (far left, narrow icon strip)
        let activity_bar_frame = egui::Frame::NONE
            .fill(self.tokens.bg_panel)
            .stroke(hc_outline);

        egui::Panel::left("activity_bar")
            .exact_size(crate::ui::activity_bar::ACTIVITY_BAR_WIDTH)
            .resizable(false)
            .frame(activity_bar_frame)
            .show(ui, |ui| {
                self.render_activity_bar(ui);
            });

        // Side panel (context-sensitive based on activity bar selection)
        let side_panel_width = egui::Panel::left("side_panel")
            .default_size(crate::ui::side_panel::SIDE_PANEL_WIDTH)
            .min_size(crate::ui::side_panel::SIDE_PANEL_MIN_WIDTH)
            // A cap, so a row that is too wide for the panel can never push the chart off the
            // window (it did in 3.6.1 at the Large font sizes; see `side_panel_width_tests`).
            .max_size(
                (ui.available_width() * crate::ui::side_panel::SIDE_PANEL_MAX_FRACTION)
                    .max(crate::ui::side_panel::SIDE_PANEL_MIN_WIDTH),
            )
            .resizable(true)
            .frame(panel_frame)
            .show(ui, |ui| {
                self.render_side_panel(ui);
            })
            .response
            .rect
            .width();

        // Bottom panel for timeline scrubber (visible in LogViewer and Histogram modes)
        let show_timeline = self.timeline_visible();

        if show_timeline {
            egui::Panel::bottom("timeline_panel")
                .resizable(false)
                .min_size(60.0)
                .show(ui, |ui| {
                    ui.add_space(5.0);
                    self.render_record_indicator(ui);
                    ui.add_space(crate::ui::theme::tokens::space::SPACE_1);
                    self.render_timeline_scrubber(ui);
                    ui.add_space(5.0);
                });
        }

        // Main content area - render based on active tool
        let central_frame = egui::Frame::central_panel(ui.style()).fill(self.tokens.bg_base);
        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ui, |ui| {
                if self.shows_no_file() {
                    // The tab bar holds the loading tab
                    self.render_tab_bar(ui);
                    self.render_no_file(ui);
                    return;
                }
                // The file tabs, in every tool (C5): the active tab is the log a tool reads
                self.render_tab_bar(ui);
                match self.active_tool {
                    ActiveTool::LogViewer => {
                        // Selected channels below tabs
                        ui.add_space(10.0);
                        self.render_selected_channels(ui);

                        ui.add_space(10.0);
                        ui.separator();

                        // Right-side data panel (track map + future widgets).
                        // - When the user has it expanded -> render the full
                        //   panel carved out before the chart.
                        // - When collapsed but there's content available ->
                        //   render a thin rail with an expand affordance so
                        //   the panel is discoverable. The rail itself is
                        //   the only entry point; the previous "Show data
                        //   panel" checkbox was removed.
                        if self.data_panel_should_show() {
                            let avail_w = ui.available_width();
                            let tab_idx = self
                                .active_tab
                                .expect("a visible data panel requires an active tab");
                            let tab_id = self.tabs[tab_idx].id;
                            let frac = self.tabs[tab_idx]
                                .data_panel_state
                                .split_fraction
                                .clamp(0.2, 0.7);
                            let max_panel_w = (avail_w * 0.7).max(260.0);
                            let panel_w = (avail_w * frac).clamp(260.0, max_panel_w);
                            let panel = egui::Panel::right(("ultralog_data_panel", tab_id))
                                .resizable(true)
                                .default_size(panel_w)
                                .min_size(260.0)
                                .max_size(max_panel_w)
                                .show(ui, |ui| {
                                    self.render_data_panel(ui);
                                });
                            if avail_w > 0.0 {
                                self.tabs[tab_idx].data_panel_state.split_fraction =
                                    (panel.response.rect.width() / avail_w).clamp(0.2, 0.7);
                            }
                        } else if self.data_panel_has_content() {
                            self.render_data_panel_rail(ui);
                        }

                        // Chart takes remaining space
                        self.render_chart(ui);
                    }
                    ActiveTool::ScatterPlot => {
                        ui.add_space(10.0);
                        self.render_scatter_plot_view(ui);
                    }
                    ActiveTool::Histogram => {
                        ui.add_space(10.0);
                        self.render_histogram_view(ui);
                    }
                    ActiveTool::LambdaDelay
                    | ActiveTool::AccelEnrich
                    | ActiveTool::FuelCorrection
                    | ActiveTool::KnockMap => {
                        ui.add_space(10.0);
                        self.render_table_tool_view(ui);
                    }
                    ActiveTool::Pulls => self.render_pulls_view(ui),
                    ActiveTool::Health => self.render_health_view(ui),
                }
            });

        // One focus ring for every control, after everything else has laid out.
        crate::ui::theme::paint::keyboard_focus_ring(ui.ctx(), &self.tokens, self.high_contrast);
        side_panel_width
    }
}

/// The plot area holding the tab's selected channel `idx`, by position in `plot_areas`.
fn plot_of(tab: &Tab, idx: usize) -> Option<usize> {
    tab.plot_areas
        .iter()
        .position(|p| p.channel_indices.contains(&idx))
}

/// The i18n key naming a time unit in prose ("milliseconds").
pub(crate) fn time_unit_key(unit: crate::state::TimeUnit) -> &'static str {
    match unit {
        crate::state::TimeUnit::Seconds => "files.time_unit_seconds",
        crate::state::TimeUnit::Milliseconds => "files.time_unit_milliseconds",
    }
}

/// Whether a file is a TunerStudio tune, by its first 4 KB (tune design T7).
fn is_tune_file(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4096];
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let n = f.read(&mut head).unwrap_or(0);
    crate::tune::looks_like_tune(&head[..n])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_with_times(name: &str, times: Vec<f64>) -> LoadedFile {
        use crate::parsers::aim::AimChannel;
        use crate::parsers::types::Meta;
        use crate::parsers::{Channel, ColumnStore, Log, Value};
        let log = Log {
            meta: Meta::Empty,
            channels: vec![Channel::Aim(AimChannel {
                name: "RPM".to_string(),
                unit: String::new(),
            })],
            columns: ColumnStore::from(
                times
                    .iter()
                    .map(|_| vec![Value::Float(0.0)])
                    .collect::<Vec<_>>(),
            ),
            times,
        };
        LoadedFile::new(PathBuf::from(name), name.to_string(), EcuType::Aim, log)
    }

    /// A generic-CSV file whose time column named no unit (seconds assumed),
    /// one RPM channel equal to the record index.
    fn file_with_assumed_seconds(name: &str, times: Vec<f64>) -> LoadedFile {
        use crate::parsers::generic::{GenericChannel, GenericMeta};
        use crate::parsers::types::Meta;
        use crate::parsers::{Channel, ColumnStore, Log, Value};
        let log = Log {
            meta: Meta::Generic(GenericMeta {
                time_unit_assumed: true,
                ..Default::default()
            }),
            channels: vec![Channel::Generic(GenericChannel {
                name: "RPM".to_string(),
                unit: String::new(),
            })],
            columns: ColumnStore::from(
                (0..times.len())
                    .map(|i| vec![Value::Float(i as f64)])
                    .collect::<Vec<_>>(),
            ),
            times,
        };
        LoadedFile::new(PathBuf::from(name), name.to_string(), EcuType::Generic, log)
    }

    #[test]
    fn m_adds_a_marker_and_the_note_starts_empty() {
        let mut app = UltraLogApp::default();
        app.files.push(file_with_assumed_seconds(
            "a.csv",
            (0..50).map(f64::from).collect(),
        ));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.set_cursor_time(Some(7.0));
        app.set_cursor_record(Some(7));

        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        let run = |app: &mut UltraLogApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.check_marker_edit();
                app.handle_keyboard_shortcuts(ui.ctx());
                app.render_tool_properties_panel_content(ui);
            });
            out.textures_delta.clear();
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let text = |s: &str| egui::Event::Text(s.to_string());

        run(&mut app, vec![key(egui::Key::M), text("m")]);
        assert_eq!(app.markers(0).len(), 1);
        assert_eq!((app.markers(0)[0].first, app.markers(0)[0].last), (7, None));
        assert_eq!(app.marker_edit.as_ref().unwrap().text, "");
        run(&mut app, vec![]);
        // Letters go to the note now, an M included
        run(&mut app, vec![key(egui::Key::M), text("m")]);
        run(&mut app, vec![text("isfire")]);
        run(&mut app, vec![key(egui::Key::Enter)]);
        run(&mut app, vec![]);
        assert_eq!(app.markers(0).len(), 1);
        assert_eq!(app.markers(0)[0].text, "misfire");
        assert!(app.marker_edit.is_none());

        // With a range selected it marks the range; leaving the panel saves the note
        app.set_stats_range(Some((9.5, 20.0)));
        run(&mut app, vec![key(egui::Key::M), text("m")]);
        run(&mut app, vec![]);
        run(&mut app, vec![text("pull")]);
        app.check_marker_edit();
        app.check_marker_edit();
        let m = &app.markers(0)[1];
        assert_eq!((m.first, m.last, m.text.as_str()), (10, Some(20), "pull"));

        // A time-unit switch moves no marker off its record
        app.set_assumed_time_unit(0, crate::state::TimeUnit::Milliseconds);
        app.change_markers(0, |_, _| ());
        assert_eq!(app.markers(0)[1].first, 10);
        assert_eq!(app.markers(0)[1].time, 10.0);

        // Delete all, undo
        let ids: Vec<String> = app.markers(0).iter().map(|m| m.id.clone()).collect();
        assert_eq!(app.delete_markers(0, &ids, true), 2);
        assert_eq!(app.delete_markers(0, &ids, false), 0);
        assert!(app.markers(0).is_empty());
        let (_, removed) = app.deleted_markers.take().unwrap();
        app.add_markers(0, removed);
        assert_eq!(app.markers(0).len(), 2);
    }

    #[test]
    fn a_note_out_of_view_in_a_long_list_can_be_typed() {
        let mut app = UltraLogApp::default();
        app.files
            .push(file_with_times("a.csv", (0..400).map(f64::from).collect()));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        let new = (0..300).map(|i| {
            let text = if i % 2 == 0 { "knock" } else { "" };
            crate::markers::Marker::new(&app.files[0], i, None, text).unwrap()
        });
        let new: Vec<_> = new.collect();
        app.add_markers(0, new);
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        let run = |app: &mut UltraLogApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.check_marker_edit();
                app.render_tool_properties_panel_content(ui);
            });
            out.textures_delta.clear();
        };
        for _ in 0..4 {
            run(&mut app, vec![]);
        }

        let id = app.markers(0)[290].id.clone();
        app.edit_marker(0, &id);
        for _ in 0..3 {
            run(&mut app, vec![]);
        }
        run(&mut app, vec![egui::Event::Text("!".into())]);
        assert!(app.marker_edit.as_ref().unwrap().text.contains('!'));
    }

    #[test]
    fn markers_are_saved_by_content_and_a_bad_file_is_kept() {
        let dir = std::env::temp_dir().join(format!("ultralog-markers-{}", uuid::Uuid::new_v4()));
        let open = |name: &str| {
            let mut app = UltraLogApp {
                markers_dir: Some(dir.clone()),
                ..Default::default()
            };
            let mut file = file_with_times(name, (0..50).map(f64::from).collect());
            file.content_id = Some("50-abc".to_string());
            app.files.push(file);
            app.load_markers(0);
            app
        };
        let mut app = open("a.csv");
        let marker = crate::markers::Marker::new(&app.files[0], 5, None, "knock").unwrap();
        app.add_markers(0, vec![marker]);

        let mut renamed = open("renamed.csv");
        assert_eq!(renamed.markers(0).len(), 1);
        assert_eq!(renamed.markers(0)[0].text, "knock");
        // Two running copies: the second save keeps the first one's marker
        let other = crate::markers::Marker::new(&app.files[0], 9, None, "lean").unwrap();
        app.add_markers(0, vec![other]);
        renamed.change_markers(0, |items, _| items[0].text = "ping".into());
        assert_eq!(open("a.csv").markers(0).len(), 2);

        // An exported file comes back to the same log at once, to another log after a yes
        let saved = dir.join("50-abc.json");
        let mut fresh = open("a.csv");
        fresh.change_markers(0, |items, _| items.clear());
        app.change_markers(0, |_, _| ());
        let export = dir.join("export.json");
        let third = crate::markers::Marker::new(&app.files[0], 3, None, "x").unwrap();
        app.add_markers(0, vec![third]);
        std::fs::copy(&saved, &export).unwrap();
        fresh.change_markers(0, |items, _| items.clear());
        fresh.import_markers(0, &export);
        assert_eq!(fresh.markers(0).len(), 1);
        fresh.import_markers(0, &export);
        assert_eq!(fresh.markers(0).len(), 1, "a second import doubles nothing");
        fresh.files[0].content_id = Some("other".to_string());
        fresh.import_markers(0, &export);
        assert!(fresh.markers(0).is_empty());
        assert!(fresh.pending_marker_import.is_some());

        // A failed save: the change stays in memory and goes out with the next save
        let mut full = open("a.csv");
        let before = full.markers(0).len();
        assert!(before > 0);
        // A directory where the temporary file goes makes the write fail
        let block = saved.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::create_dir(&block).unwrap();
        let m = |r| crate::markers::Marker::new(&file_with_times("x", vec![0.0; 50]), r, None, "");
        full.add_markers(0, vec![m(30).unwrap()]);
        std::fs::remove_dir(&block).unwrap();
        assert_eq!(open("a.csv").markers(0).len(), before);
        full.add_markers(0, vec![m(31).unwrap()]);
        assert_eq!(full.markers(0).len(), before + 2);
        assert_eq!(open("a.csv").markers(0).len(), before + 2);

        // A newer UltraLog writes the file while this one has it open
        let mut old = open("a.csv");
        let v2 = r#"{"version": 2, "markers": [], "future": 1}"#;
        std::fs::write(&saved, v2).unwrap();
        old.add_markers(0, vec![m(40).unwrap()]);
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), v2);

        // Closing the file keeps the note being typed
        std::fs::write(&saved, r#"{"markers": []}"#).unwrap();
        let mut closing = open("a.csv");
        closing.add_markers(0, vec![m(3).unwrap()]);
        let id = closing.markers(0)[0].id.clone();
        closing.edit_marker(0, &id);
        closing.marker_edit.as_mut().unwrap().text = "typed".into();
        closing.remove_file(0);
        assert_eq!(open("a.csv").markers(0)[0].text, "typed");
        let nan = file_with_times("nan", vec![f64::NAN]);
        assert!(crate::markers::Marker::new(&nan, 0, None, "").is_none());

        std::fs::write(&saved, "not json").unwrap();
        let mut bad = open("a.csv");
        assert!(bad.markers(0).is_empty());
        bad.change_markers(0, |_, _| ());
        let backup = std::fs::read_to_string(dir.join("50-abc.json.bak")).unwrap();
        assert_eq!(backup, "not json");

        let newer = r#"{"version": 9, "markers": [], "future": 1}"#;
        std::fs::write(&saved, newer).unwrap();
        let mut newer_app = open("a.csv");
        let m = crate::markers::Marker::new(&newer_app.files[0], 1, None, "").unwrap();
        newer_app.add_markers(0, vec![m]);
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), newer);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn find_shortcuts_work_while_a_text_field_has_the_focus() {
        let mut app = UltraLogApp::default();
        app.files.push(file_with_assumed_seconds(
            "a.csv",
            (0..5).map(f64::from).collect(),
        ));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.set_cursor_time(Some(0.0));
        app.set_cursor_record(Some(0));
        app.tabs[0].find.result = Some(Ok(vec![crate::find::Place { first: 3, last: 4 }]));
        app.tabs[0].find.formula = "x".to_string();
        app.active_tool = ActiveTool::Histogram;

        let ctx = egui::Context::default();
        let mut text = String::new();
        let mut press = |app: &mut UltraLogApp, key| {
            let input = egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::COMMAND),
                    egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::COMMAND,
                    },
                ],
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.text_edit_singleline(&mut text).request_focus();
                app.handle_keyboard_shortcuts(ui.ctx());
            });
            out.textures_delta.clear();
        };
        press(&mut app, egui::Key::G);
        assert_eq!(app.get_cursor_record(), Some(3));
        press(&mut app, egui::Key::F);
        assert!(app.active_tool == ActiveTool::LogViewer);
    }

    #[test]
    fn switching_the_assumed_time_unit_rescales_and_refreshes() {
        use crate::computed::{ComputedChannel, ComputedChannelTemplate};
        use crate::state::TimeUnit;

        let mut app = UltraLogApp::default();
        // 0..2000 read as seconds; really milliseconds
        app.files.push(file_with_assumed_seconds(
            "a.csv",
            (0..5).map(|i| i as f64 * 500.0).collect(),
        ));
        assert_eq!(app.files[0].assumed_time_unit, Some(TimeUnit::Seconds));
        let mut tab = Tab::new(0, "a.csv".to_string());
        tab.cursor_record = Some(2);
        tab.cursor_time = Some(1000.0);
        tab.chart_interacted = true;
        app.tabs.push(tab);
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.update_time_range();

        // A time-shifted formula (value 0.5 s earlier) and a plain one
        let mut shifted = ComputedChannel::from_template(ComputedChannelTemplate::new(
            "lag".into(),
            "RPM@-0.5s".into(),
            String::new(),
            String::new(),
        ));
        shifted.channel_bindings.insert("RPM".into(), 0);
        shifted.cached_data = Some(vec![0.0; 5]);
        app.add_computed_channel(shifted);
        let mut slope = ComputedChannel::from_template(ComputedChannelTemplate::new(
            "slope".into(),
            "rate(RPM, 1)".into(),
            String::new(),
            String::new(),
        ));
        slope.channel_bindings.insert("RPM".into(), 0);
        slope.cached_data = Some(vec![0.0; 5]);
        app.add_computed_channel(slope);
        app.tabs[0].stats_range = Some((500.0, 1000.0));
        app.chart_last_x_bounds.insert(0, (0.0, 60.0));

        assert!(app.set_assumed_time_unit(0, TimeUnit::Milliseconds));

        let file = &app.files[0];
        assert_eq!(file.log.times, vec![0.0, 0.5, 1.0, 1.5, 2.0]);
        assert_eq!(file.assumed_time_unit, Some(TimeUnit::Milliseconds));
        let tab = &app.tabs[0];
        assert_eq!(tab.time_range, Some((0.0, 2.0)));
        assert_eq!(tab.cursor_time, Some(1.0), "cursor stays on record 2");
        assert!(!tab.chart_interacted, "initial zoom comes back");
        assert_eq!(app.time_range, Some((0.0, 2.0)));
        assert!(app.downsample_cache.is_empty());
        assert!(app.chart_last_x_bounds.is_empty());
        // RPM@-0.5s now reads the previous record (0.5 s apart), not record 0 (500 s)
        let lag = &app.file_computed_channels[&0][0];
        assert_eq!(
            lag.cached_data.as_deref(),
            Some(&[0.0, 0.0, 1.0, 2.0, 3.0][..])
        );
        // A window function depends on time as well: 1 rpm per 0.5 s is 2 rpm/s, not 0.002
        let slope = app.file_computed_channels[&0][1].cached_data.as_deref();
        assert!(slope.unwrap().iter().all(|v| (v - 2.0).abs() < 1e-9));
        assert_eq!(app.stats_range(), None, "its ends were in the old unit");

        // Same unit again: nothing to do. Switching back restores the times exactly.
        assert!(!app.set_assumed_time_unit(0, TimeUnit::Milliseconds));
        assert!(app.set_assumed_time_unit(0, TimeUnit::Seconds));
        assert_eq!(
            app.files[0].log.times,
            vec![0.0, 500.0, 1000.0, 1500.0, 2000.0]
        );
    }

    #[test]
    fn switching_log_b_resets_the_compare_offset_and_the_switched_log_a_drops_its_track() {
        use crate::state::{ScatterCacheKey, TimeUnit};

        let mut app = UltraLogApp::default();
        app.files
            .push(file_with_times("a.csv", vec![0.0, 1.0, 2.0]));
        app.files.push(file_with_assumed_seconds(
            "b.csv",
            vec![0.0, 1000.0, 2000.0],
        ));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.tabs.push(Tab::new(1, "b.csv".to_string()));
        app.active_tab = Some(0);
        assert!(app.set_compare_file(0, Some(1)));
        app.set_b_offset(0, 1500.0);
        app.tabs[1].data_panel_state.track_map.selected_lap = Some(0);
        let key = ScatterCacheKey {
            file: 1,
            x: 0,
            y: 0,
            z: None,
        };
        let grid = app.build_scatter_grid(1, 0, 0, None, 8);
        app.scatter_histogram_cache.insert(key, grid);

        assert!(app.set_assumed_time_unit(1, TimeUnit::Milliseconds));

        // Tab 0 compares with b: its offset no longer holds, and its range is A ∪ B again
        let compare = &app.tabs[0].others[0];
        assert_eq!(compare.offset_s, 0.0);
        assert_eq!(app.tabs[0].time_range, Some((0.0, 2.0)));
        // Tab 1 shows b as log A: its laps were measured in the old unit
        assert_eq!(app.tabs[1].data_panel_state.track_map.selected_lap, None);
        assert!(app.tabs[1].data_panel_state.track_map.cache.is_none());
        assert!(app.scatter_histogram_cache.is_empty());
    }

    #[test]
    fn a_file_that_named_its_time_unit_cannot_be_switched() {
        use crate::state::TimeUnit;
        let mut app = UltraLogApp::default();
        app.files.push(file_with_times("a.csv", vec![0.0, 1.0]));
        assert_eq!(app.files[0].assumed_time_unit, None);
        assert!(!app.set_assumed_time_unit(0, TimeUnit::Milliseconds));
        assert_eq!(app.files[0].log.times, vec![0.0, 1.0]);
        assert!(!app.set_assumed_time_unit(7, TimeUnit::Seconds));
    }

    #[test]
    fn removing_a_computed_channel_clears_scatter_grids_and_remaps_scatter_and_histogram() {
        use crate::analysis::scatter::ZStat;
        use crate::computed::{ComputedChannel, ComputedChannelTemplate};
        use crate::state::{ScatterCacheKey, ScatterZ};

        let mut app = UltraLogApp::default();
        app.files.push(file_with_times(
            "a.csv",
            (0..10).map(|i| i as f64).collect(),
        ));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        for name in ["first", "second"] {
            let mut c = ComputedChannel::from_template(ComputedChannelTemplate::new(
                name.into(),
                "RPM".into(),
                String::new(),
                String::new(),
            ));
            c.cached_data = Some(vec![0.0; 10]);
            app.add_computed_channel(c);
        }
        // Channel 0 is RPM; computed channels are 1 ("first") and 2 ("second").
        let left = &mut app.tabs[0].scatter_plot_state.left;
        left.x_channel = Some(0);
        left.y_channel = Some(2);
        left.z = ScatterZ::Channel {
            index: 1,
            stat: ZStat::Max,
        };
        let key = ScatterCacheKey {
            file: 0,
            x: 0,
            y: 2,
            z: Some(1),
        };
        let grid = app.build_scatter_grid(0, 0, 2, Some(1), 8);
        app.scatter_histogram_cache.insert(key, grid);
        let histogram = &mut app.tabs[0].histogram_state.config;
        histogram.x_channel = Some(1);
        histogram.y_channel = Some(2);

        app.remove_computed_channel(0);

        let histogram = &app.tabs[0].histogram_state.config;
        assert_eq!(
            histogram.x_channel, None,
            "the removed histogram axis is cleared"
        );
        assert_eq!(
            histogram.y_channel,
            Some(1),
            "\"second\" moved down to index 1"
        );

        assert!(app.scatter_histogram_cache.is_empty());
        let left = &app.tabs[0].scatter_plot_state.left;
        assert_eq!(left.y_channel, Some(1), "\"second\" moved down to index 1");
        assert_eq!(
            left.z,
            ScatterZ::Hits,
            "the removed Z channel falls back to hits"
        );
    }

    #[test]
    fn find_record_at_time_uses_the_active_tabs_file() {
        let mut app = UltraLogApp::default();
        // File 0 samples at 100 Hz, file 1 at 10 Hz, so the same time maps to
        // different record indices in each.
        app.files.push(file_with_times(
            "fast.csv",
            (0..2000).map(|i| i as f64 * 0.01).collect(),
        ));
        app.files.push(file_with_times(
            "slow.csv",
            (0..200).map(|i| i as f64 * 0.1).collect(),
        ));
        app.tabs.push(Tab::new(0, "fast.csv".to_string()));
        app.tabs.push(Tab::new(1, "slow.csv".to_string()));

        app.active_tab = Some(1);
        assert_eq!(app.find_record_at_time(10.0), Some(100));

        app.active_tab = Some(0);
        assert_eq!(app.find_record_at_time(10.0), Some(1000));
    }

    /// Files 0..3 at 10 Hz: 0..=10 s, 0..=8 s, 0..=5 s. Tab 0 shows file 0.
    fn app_with_three_files() -> UltraLogApp {
        let mut app = UltraLogApp::default();
        for (name, end) in [("a.csv", 100), ("b.csv", 80), ("c.csv", 50)] {
            app.files.push(file_with_times(
                name,
                (0..=end).map(|i| i as f64 * 0.1).collect(),
            ));
        }
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app
    }

    #[test]
    fn compare_offset_moves_log_b_on_the_tab_axis() {
        let mut app = app_with_three_files();
        app.set_compare_file(0, Some(1));
        app.set_b_offset(0, -3.0);

        assert_eq!(app.tabs[0].time_range, Some((-3.0, 10.0)));
        // Tab time 2.0 is file time 5.0 in log B.
        assert_eq!(app.record_at(1, 2.0), Some(50));
        // Before log A starts and after log B ends there is no value (R4).
        assert_eq!(app.record_at(0, -1.0), None);
        assert_eq!(app.record_at(1, 5.5), None);
        assert_eq!(app.record_at(0, 5.5), Some(55));
    }

    #[test]
    fn compare_offset_clamps_the_cursor() {
        let mut app = app_with_three_files();
        app.set_compare_file(0, Some(1));
        app.set_b_offset(0, 6.0); // range 0..14
        app.tabs[0].cursor_time = Some(13.0);
        app.set_b_offset(0, 0.0); // range 0..10
        assert_eq!(app.tabs[0].cursor_time, Some(10.0));
        assert_eq!(app.tabs[0].cursor_record, Some(100));
    }

    #[test]
    fn add_channel_accepts_log_b_only() {
        let mut app = app_with_three_files();
        app.add_channel(1, 0);
        assert!(app.tabs[0].selected_channels.is_empty(), "no compare yet");

        app.set_compare_file(0, Some(1));
        app.add_channel(0, 0);
        app.add_channel(1, 0);
        app.add_channel(2, 0);
        let files: Vec<usize> = app.tabs[0]
            .selected_channels
            .iter()
            .map(|c| c.file_index)
            .collect();
        assert_eq!(files, vec![0, 1]);
        assert!(app.tabs[0].plot_areas[0].channel_indices.is_empty());
        // Single mode: the channels are in no plot area until the tab goes to stacked plots
        app.tabs[0].place_unplaced_channels();
        assert_eq!(app.tabs[0].plot_areas[0].channel_indices, vec![0, 1]);
    }

    #[test]
    fn changing_log_b_drops_the_old_b_channels() {
        let mut app = app_with_three_files();
        app.set_compare_file(0, Some(1));
        app.add_channel(0, 0);
        app.add_channel(1, 0);
        app.set_b_offset(0, 2.0);

        app.set_compare_file(0, Some(2));
        assert_eq!(app.tabs[0].selected_channels.len(), 1);
        assert_eq!(app.tabs[0].others[0].offset_s, 0.0);
        assert_eq!(app.tabs[0].time_range, Some((0.0, 10.0)));

        // The tab's own file cannot be log B.
        app.set_compare_file(0, Some(0));
        assert_eq!(app.tabs[0].compare_file(), Some(2));
        app.set_compare_file(0, None);
        assert!(app.tabs[0].others.is_empty());
    }

    #[test]
    fn remove_file_remaps_log_b_in_other_tabs() {
        // Tab 0: A = file 0, B = file 2. Tab 1: A = file 2, B = file 0.
        let mut app = app_with_three_files();
        app.tabs.push(Tab::new(1, "b.csv".to_string()));
        app.tabs.push(Tab::new(2, "c.csv".to_string()));
        app.set_compare_file(0, Some(2));
        app.add_channel(0, 0);
        app.add_channel(2, 0);
        app.active_tab = Some(2);
        app.set_compare_file(2, Some(0));
        app.add_channel(2, 0);
        app.add_channel(0, 0);

        // Remove file 1: tab 1 closes, both B links shift without losing channels.
        app.remove_file(1);
        assert_eq!(app.tabs.len(), 2);
        let (t0, t1) = (&app.tabs[0], &app.tabs[1]);
        assert_eq!((t0.file_index, t0.compare_file()), (0, Some(1)));
        assert_eq!((t1.file_index, t1.compare_file()), (1, Some(0)));
        assert_eq!(
            t0.selected_channels
                .iter()
                .map(|c| c.file_index)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert_eq!(
            t1.selected_channels
                .iter()
                .map(|c| c.file_index)
                .collect::<Vec<_>>(),
            vec![1, 0]
        );

        // Remove file 0: its tab closes, and the other tab stops comparing against it.
        app.remove_file(0);
        assert_eq!(app.tabs.len(), 1);
        let t = &app.tabs[0];
        assert_eq!((t.file_index, t.compare_file()), (0, None));
        assert_eq!(t.selected_channels.len(), 1);
        assert!(t.plot_areas[0].channel_indices.is_empty(), "single mode");
        assert_eq!(t.time_range, Some((0.0, 5.0)));
    }

    /// A log with named channels at 10 Hz over 0..=1 s, every value 1.0.
    fn file_with_channels(name: &str, channels: &[&str]) -> LoadedFile {
        use crate::parsers::aim::AimChannel;
        use crate::parsers::types::Meta;
        use crate::parsers::{Channel, ColumnStore, Log, Value};
        let times: Vec<f64> = (0..=10).map(|i| i as f64 * 0.1).collect();
        let log = Log {
            meta: Meta::Empty,
            channels: channels
                .iter()
                .map(|n| {
                    Channel::Aim(AimChannel {
                        name: n.to_string(),
                        unit: String::new(),
                    })
                })
                .collect(),
            columns: ColumnStore::from(
                times
                    .iter()
                    .map(|_| vec![Value::Float(1.0); channels.len()])
                    .collect::<Vec<_>>(),
            ),
            times,
        };
        LoadedFile::new(PathBuf::from(name), name.to_string(), EcuType::Aim, log)
    }

    /// Tab 0: log A has RPM, Boost, IAT; log B has engine/rpm (normalizes to RPM), Boost, EGT.
    fn pairing_app() -> UltraLogApp {
        let mut app = UltraLogApp {
            field_normalization: true,
            ..Default::default()
        };
        app.files
            .push(file_with_channels("a.csv", &["RPM", "Boost", "IAT"]));
        app.files
            .push(file_with_channels("b.csv", &["engine/rpm", "Boost", "EGT"]));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app
    }

    fn areas(app: &UltraLogApp) -> Vec<Vec<usize>> {
        app.tabs[0]
            .plot_areas
            .iter()
            .map(|p| p.channel_indices.clone())
            .collect()
    }

    /// F1: a look at the single plot does not cost the stacked view.
    #[test]
    fn single_mode_keeps_the_stacked_plots() {
        let mut app = pairing_app();
        app.toggle_stacked_mode();
        app.create_plot_area("P2".to_string());
        let p2 = app.tabs[0].plot_areas[1].id;
        app.add_channel(0, 0);
        app.add_channel_to_plot(0, 1, p2);
        assert_eq!(areas(&app), vec![vec![0], vec![1]]);

        app.toggle_stacked_mode();
        assert!(!app.tabs[0].stacked_mode);
        assert_eq!(areas(&app), vec![vec![0], vec![1]], "the plots are kept");

        // A channel added in single mode is in no plot; one removed leaves its plot
        app.add_channel(0, 2);
        assert_eq!(areas(&app), vec![vec![0], vec![1]]);
        app.remove_channel(0);
        assert_eq!(areas(&app), vec![vec![], vec![0]]);

        // Back to stacked: only the channel without a plot is placed
        app.toggle_stacked_mode();
        assert!(app.tabs[0].stacked_mode);
        assert_eq!(areas(&app), vec![vec![1], vec![0]]);
    }

    #[test]
    fn a_switch_to_single_with_too_many_channels_is_refused() {
        let names: Vec<String> = (0..12).map(|i| format!("Ch{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = UltraLogApp::default();
        app.files.push(file_with_channels("a.csv", &names));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.update_tab_time_range(0);
        app.toggle_stacked_mode();
        app.create_plot_area("P2".to_string());
        let p2 = app.tabs[0].plot_areas[1].id;
        for channel in 0..12 {
            if channel < 6 {
                app.add_channel(0, channel);
            } else {
                app.add_channel_to_plot(0, channel, p2);
            }
        }
        let before = areas(&app);
        app.toggle_stacked_mode();
        assert!(app.tabs[0].stacked_mode, "12 channels do not fit one plot");
        assert_eq!(areas(&app), before);
        let (toast, _) = app.last_toast().expect("the reason is given");
        assert!(toast.contains("12") && toast.contains("10"), "{toast}");
    }

    /// D-7: a channel clicked in the list goes to the active plot; MCP's path does not change.
    #[test]
    fn a_colour_pick_moves_the_group_and_swaps_with_the_slot_in_use() {
        let mut app = pairing_app();
        app.choose_compare_file(0, Some(1));
        app.add_channel(0, 0); // RPM, with its log-B mate
        app.add_channel(0, 1); // Boost, with its mate
        let slots = |app: &UltraLogApp| -> Vec<usize> {
            app.tabs[0]
                .selected_channels
                .iter()
                .map(|c| c.color_index)
                .collect()
        };
        let before = slots(&app);
        assert_eq!(before[0], before[1], "a group is one slot");
        assert_ne!(before[0], before[2]);

        // A free slot: the whole group takes it
        app.set_channel_colour(0, 7);
        let after = slots(&app);
        assert_eq!((after[0], after[1]), (7, 7));
        assert_eq!(&after[2..], &before[2..]);

        // The slot of another group: the two groups swap, they never merge
        app.set_channel_colour(2, 7);
        let swapped = slots(&app);
        assert_eq!((swapped[2], swapped[3]), (7, 7));
        assert_eq!((swapped[0], swapped[1]), (before[2], before[2]));
    }

    /// F5: a closed tab comes back with its view while its log is loaded.
    #[test]
    fn a_closed_tab_reopens_with_its_view() {
        let mut app = pairing_app();
        app.files.push(file_with_channels("c.csv", &["RPM"]));
        app.tabs.push(Tab::new(2, "c.csv".to_string()));
        app.add_channel(0, 0);
        app.add_channel(0, 2);
        app.set_cursor_time(Some(0.5));
        assert!(!app.can_reopen_tab());

        app.close_tab(0);
        assert_eq!(app.tabs.len(), 1);
        assert!(app.can_reopen_tab());
        app.reopen_closed_tab();
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, Some(1));
        let tab = &app.tabs[1];
        assert_eq!((tab.file_index, tab.selected_channels.len()), (0, 2));
        assert_eq!(tab.cursor_time, Some(0.5));
        assert!(!app.can_reopen_tab(), "one tab, once");

        // A removed file drops the kept tab: its indices are of the old numbering
        app.active_tab = Some(1);
        app.close_tab(1);
        assert!(app.can_reopen_tab());
        app.remove_file(1);
        assert!(!app.can_reopen_tab());
        app.reopen_closed_tab();
        assert_eq!(app.tabs.len(), 1);

        // A log that has a tab again keeps that tab
        let mut app = pairing_app();
        app.close_tab(0);
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        assert!(!app.can_reopen_tab());
        app.reopen_closed_tab();
        assert_eq!(app.tabs.len(), 1);
    }

    #[test]
    fn a_clicked_channel_goes_to_the_active_plot() {
        let mut app = pairing_app();
        app.toggle_stacked_mode();
        app.create_plot_area("P2".to_string());
        let p2 = app.tabs[0].plot_areas[1].id;

        app.add_channel_from_list(0, 0);
        assert_eq!(
            areas(&app),
            vec![vec![0], vec![]],
            "no active plot: the first"
        );
        app.tabs[0].active_plot = Some(p2);
        app.add_channel_from_list(0, 1);
        assert_eq!(areas(&app), vec![vec![0], vec![1]]);
        // `add_channel` is what MCP select_channel calls: the first plot with room
        app.add_channel(0, 2);
        assert_eq!(areas(&app), vec![vec![0, 2], vec![1]]);

        // A plot that is gone is not a target
        app.remove_channel(2);
        app.tabs[0].active_plot = Some(99);
        app.add_channel_from_list(0, 2);
        assert_eq!(areas(&app), vec![vec![0, 2], vec![1]]);

        // In single mode the active plot has no effect
        app.remove_channel(2);
        app.tabs[0].active_plot = Some(p2);
        app.toggle_stacked_mode();
        app.add_channel_from_list(0, 2);
        assert_eq!(areas(&app), vec![vec![0], vec![1]]);
    }

    fn picked(app: &UltraLogApp) -> Vec<(usize, usize, usize)> {
        app.tabs[0]
            .selected_channels
            .iter()
            .map(|c| (c.file_index, c.channel_index, c.color_index))
            .collect()
    }

    fn three_log_app() -> UltraLogApp {
        let mut app = pairing_app();
        app.files
            .push(file_with_channels("c.csv", &["RPM", "Boost", "Knock"]));
        app
    }

    #[test]
    fn an_a_channel_brings_its_match_from_every_compared_log() {
        let mut app = three_log_app();
        app.add_compare_log(0, 1);
        app.add_compare_log(0, 2);
        app.add_channel(0, 1); // Boost
        let tab = &app.tabs[0];
        assert_eq!(tab.selected_channels.len(), 3);
        assert!(
            tab.selected_channels
                .iter()
                .all(|c| c.color_index == tab.selected_channels[0].color_index)
        );
        assert_eq!(tab.total_channel_units(), 1);
        // IAT is only in A: its card says which logs it is not in
        app.add_channel(0, 2);
        let tab = &app.tabs[0];
        assert_eq!(tab.group_roles(3), vec![LogRole::A]);
    }

    #[test]
    fn a_b_and_a_c_channel_group_without_a_and_share_one_range() {
        let mut app = three_log_app();
        app.add_compare_log(0, 1);
        app.add_compare_log(0, 2);
        app.add_channel(1, 1); // B Boost
        app.add_channel(2, 1); // C Boost joins it
        let tab = &app.tabs[0];
        assert_eq!(tab.selected_channels.len(), 2);
        assert_eq!(
            tab.selected_channels[0].color_index,
            tab.selected_channels[1].color_index
        );
        // A's Boost joins the same group, it does not add second copies
        app.add_channel(0, 1);
        let tab = &app.tabs[0];
        assert_eq!(tab.selected_channels.len(), 3);
        assert_eq!(tab.group_roles(2), vec![LogRole::A, LogRole::B, LogRole::C]);
        let c = app.tabs[0].selected_channels[1].clone();
        assert_eq!(app.pair_y_range(&c), Some((1.0, 1.0)));
    }

    #[test]
    fn the_tab_range_covers_every_shifted_log_and_a_time_switch_resets_only_its_log() {
        let mut app = three_log_app();
        app.add_compare_log(0, 1);
        app.add_compare_log(0, 2);
        app.set_compare_offset(0, 1, -2.0);
        app.set_compare_offset(0, 2, 3.0);
        assert_eq!(app.tabs[0].time_range, Some((-2.0, 4.0)));
        app.files[2].assumed_time_unit = Some(crate::state::TimeUnit::Seconds);
        assert!(app.set_assumed_time_unit(2, crate::state::TimeUnit::Milliseconds));
        assert_eq!(app.tabs[0].time_offset(1), -2.0, "log B keeps its offset");
        assert_eq!(app.tabs[0].time_offset(2), 0.0);
        // A fourth log is refused
        app.files.push(file_with_channels("d.csv", &["RPM"]));
        app.add_compare_log(0, 3);
        assert_eq!(app.tabs[0].others.len(), 2);
    }

    #[test]
    fn with_three_logs_the_total_cap_counts_every_line() {
        let mut app = three_log_app();
        app.add_compare_log(0, 1);
        app.add_compare_log(0, 2);
        app.tabs[0].stacked_mode = true;
        // An A pick brings B and C: three lines
        app.add_channel(0, 1);
        assert_eq!(app.tabs[0].total_cap_units(), 3);
        assert_eq!(app.lines_added(0, 0, 1), 3);
        assert_eq!(app.lines_added(0, 1, 1), 1);
        // A join is not free any more with two compared logs
        assert!(app.over_total_cap(0, 2, 2, 3));
        assert!(!app.over_total_cap(0, 2, 2, 4));
        // An A pick that brings two matches needs room for all three
        assert!(app.over_total_cap(0, 0, 0, 5));
        assert!(!app.over_total_cap(0, 0, 0, 6));
    }

    #[test]
    fn align_at_cursor_moves_only_the_picked_log() {
        let mut app = three_log_app();
        app.add_compare_log(0, 1);
        app.add_compare_log(0, 2);
        app.tabs[0].cursor_time = Some(0.5);
        app.start_alignment(0, 2);
        assert!(app.picking_alignment());
        app.finish_alignment(0, 0.2);
        assert_eq!(app.tabs[0].time_offset(1), 0.0);
        assert!((app.tabs[0].time_offset(2) - 0.3).abs() < 1e-9);
    }

    #[test]
    fn two_open_requests_from_one_tab_both_finish() {
        let mut app = pairing_app();
        let asking = app.tabs[0].id;
        app.pending_compare.push((PathBuf::from("b.csv"), asking));
        app.pending_compare.push((PathBuf::from("c.csv"), asking));
        app.files.push(file_with_channels("c.csv", &["RPM"]));
        app.finish_compare_request(1);
        app.finish_compare_request(2);
        assert_eq!(app.tabs[0].others.len(), 2);
        assert!(app.pending_compare.is_empty());
    }

    #[test]
    fn choosing_log_b_pairs_selected_channels_by_normalized_name() {
        let mut app = pairing_app();
        app.add_channel(0, 0); // RPM
        app.add_channel(0, 2); // IAT: not in B
        app.choose_compare_file(0, Some(1));
        // RPM pairs with engine/rpm in RPM's colour slot; IAT stays alone.
        assert_eq!(picked(&app), vec![(0, 0, 0), (0, 2, 1), (1, 0, 0)]);
        assert_eq!(app.tabs[0].partner(0), Some(2));
        assert_eq!(app.tabs[0].partner(1), None);
        // Single mode: the channels are in no plot area until the tab goes to stacked plots
        app.tabs[0].place_unplaced_channels();
        assert_eq!(app.tabs[0].plot_areas[0].channel_indices, vec![0, 1, 2]);
    }

    #[test]
    fn adding_a_channel_while_comparing_adds_its_partner() {
        let mut app = pairing_app();
        app.choose_compare_file(0, Some(1));
        app.add_channel(0, 1); // Boost brings B's Boost along
        assert_eq!(picked(&app), vec![(0, 1, 0), (1, 1, 0)]);

        // A B-only channel gets a free colour that is on screen nowhere else.
        app.add_channel(1, 2); // EGT
        assert_eq!(picked(&app)[2], (1, 2, 1));

        // A B channel added first is joined by its A match later, in the A colour.
        app.add_channel(1, 0); // engine/rpm alone: slot 2
        assert_eq!(picked(&app)[3], (1, 0, 2));
        app.add_channel(0, 0); // RPM takes slot 3 and recolours its B partner
        let rpm_slot = picked(&app)[4].2;
        assert_eq!(picked(&app)[3].2, rpm_slot);
        assert_eq!(app.tabs[0].partner(4), Some(3));
    }

    #[test]
    fn remove_pair_removes_both_halves() {
        let mut app = pairing_app();
        app.choose_compare_file(0, Some(1));
        app.add_channel(0, 1);
        app.add_channel(0, 0);
        app.remove_pair(0);
        assert_eq!(picked(&app), vec![(0, 0, 1), (1, 0, 1)]);
        // Single mode: the channels are in no plot area until the tab goes to stacked plots
        app.tabs[0].place_unplaced_channels();
        assert_eq!(app.tabs[0].plot_areas[0].channel_indices, vec![0, 1]);
    }

    #[test]
    fn paired_b_joins_its_partners_plot_in_stacked_mode() {
        let mut app = pairing_app();
        app.toggle_stacked_mode();
        app.create_plot_area("P2".to_string());
        app.choose_compare_file(0, Some(1));
        let p2 = app.tabs[0].plot_areas[1].id;
        app.add_channel_to_plot(0, 1, p2);
        assert_eq!(app.tabs[0].plot_areas[1].channel_indices, vec![0, 1]);
        assert!(app.tabs[0].plot_areas[0].channel_indices.is_empty());
    }

    #[test]
    fn ten_pairs_fit_in_single_mode() {
        let names: Vec<String> = (0..11).map(|i| format!("ch{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = UltraLogApp::default();
        app.files.push(file_with_channels("a.csv", &names));
        app.files.push(file_with_channels("b.csv", &names));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.choose_compare_file(0, Some(1));
        for i in 0..11 {
            app.add_channel(0, i);
        }
        assert_eq!(app.tabs[0].selected_channels.len(), 20);
        assert_eq!(app.tabs[0].total_channel_units(), 10);
    }

    #[test]
    fn a_log_b_card_jump_lands_on_the_tab_axis() {
        let mut app = pairing_app();
        app.choose_compare_file(0, Some(1));
        app.set_b_offset(0, 0.5);
        // B's sample 3 is at file time 0.3: tab time 0.8, log A record 8.
        let (t, r) = app.cursor_for_file_sample(1, 3, 0.3);
        assert!((t - 0.8).abs() < 1e-9);
        assert_eq!(r, 8);
        // Log A's own samples pass through.
        assert_eq!(app.cursor_for_file_sample(0, 3, 0.3), (0.3, 3));
    }

    #[test]
    fn a_compare_open_request_returns_to_the_asking_tab() {
        let mut app = pairing_app();
        app.files.push(file_with_channels("c.csv", &["RPM"]));
        app.tabs.push(Tab::new(2, "c.csv".to_string()));
        let asking = app.tabs[0].id;
        app.pending_compare.push((PathBuf::from("c.csv"), asking));
        app.active_tab = Some(1); // the load made the new file's tab active
        app.finish_compare_request(2);
        assert_eq!(app.active_tab, Some(0));
        assert_eq!(app.tabs[0].compare_file(), Some(2));
        assert!(app.pending_compare.is_empty());

        // A request from a tab that has closed is dropped.
        app.pending_compare.push((PathBuf::from("b.csv"), 9_999));
        app.finish_compare_request(1);
        assert!(app.pending_compare.is_empty());
        assert_eq!(app.tabs[0].compare_file(), Some(2));

        // A file already loaded is added at once, as log C (log B keeps its letter)
        app.open_compare_file(0, PathBuf::from("b.csv"));
        assert_eq!(app.tabs[0].role_of_file(2), LogRole::B);
        assert_eq!(app.tabs[0].role_of_file(1), LogRole::C);
    }

    #[test]
    fn align_at_cursor_moves_log_bs_point_under_the_cursor() {
        let mut app = app_with_three_files();
        app.set_compare_file(0, Some(1));
        app.set_b_offset(0, 1.0);

        // No cursor: nothing to align to.
        app.tabs[0].cursor_time = None;
        app.start_b_alignment(0);
        assert!(!app.picking_alignment());

        // Cursor on log A's event at 4.0; log B's matching event is drawn at 6.5.
        app.tabs[0].cursor_time = Some(4.0);
        app.start_b_alignment(0);
        assert!(app.picking_alignment());
        app.finish_alignment(0, 6.5);
        assert!(!app.picking_alignment());
        // B's event was at file time 5.5 (6.5 - 1.0); now 5.5 + offset == 4.0.
        let offset = app.tabs[0].others[0].offset_s;
        assert!((offset - (-1.5)).abs() < 1e-9);
        assert_eq!(app.tabs[0].time_range, Some((-1.5, 10.0)));

        // Cancel leaves the offset alone.
        app.start_b_alignment(0);
        app.cancel_alignment(0);
        assert!(!app.picking_alignment());
        assert!((app.tabs[0].others[0].offset_s + 1.5).abs() < 1e-9);
    }

    #[test]
    fn a_non_finite_offset_is_ignored() {
        let mut app = app_with_three_files();
        app.set_compare_file(0, Some(1));
        app.set_b_offset(0, 2.0);
        app.set_b_offset(0, f64::NAN);
        app.set_b_offset(0, f64::INFINITY);
        assert_eq!(app.tabs[0].others[0].offset_s, 2.0);
    }

    #[test]
    fn align_uses_the_cursor_from_when_it_started() {
        let mut app = app_with_three_files();
        app.set_compare_file(0, Some(1));
        app.tabs[0].cursor_time = Some(4.0);
        app.is_playing = true;
        app.start_b_alignment(0);
        assert!(!app.is_playing, "starting a pick stops playback");
        // The live cursor moves (track-map hover) before the click on log B.
        app.tabs[0].cursor_time = Some(6.0);
        app.finish_alignment(0, 6.5);
        let offset = app.tabs[0].others[0].offset_s;
        assert!(
            (offset + 2.5).abs() < 1e-9,
            "lined up with 4.0, not 6.0: {offset}"
        );
    }

    #[test]
    fn a_tool_or_tab_switch_cancels_a_pending_pick() {
        let mut app = app_with_three_files();
        app.set_compare_file(0, Some(1));
        app.tabs[0].cursor_time = Some(4.0);
        app.start_b_alignment(0);
        app.set_active_tool(ActiveTool::ScatterPlot);
        assert!(!app.tabs[0].align.is_some());

        app.set_active_tool(ActiveTool::LogViewer);
        app.start_b_alignment(0);
        app.tabs.push(Tab::new(2, "c.csv".to_string()));
        app.active_tab = Some(1);
        app.cancel_alignment_elsewhere();
        assert!(!app.tabs[0].align.is_some());
    }

    #[test]
    fn choosing_the_same_log_b_again_keeps_a_removed_half_removed() {
        let mut app = pairing_app();
        app.choose_compare_file(0, Some(1));
        app.add_channel(0, 1); // Boost pair
        app.remove_channel(1); // drop B's Boost
        app.choose_compare_file(0, Some(1));
        assert_eq!(picked(&app), vec![(0, 1, 0)]);
    }

    #[test]
    fn re_adding_a_b_half_at_the_cap_is_free() {
        let names: Vec<String> = (0..10).map(|i| format!("ch{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = UltraLogApp::default();
        app.files.push(file_with_channels("a.csv", &names));
        app.files.push(file_with_channels("b.csv", &names));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.choose_compare_file(0, Some(1));
        for i in 0..10 {
            app.add_channel(0, i);
        }
        assert_eq!(app.tabs[0].total_channel_units(), 10);
        // Drop B's ch3, then check it again in the B list: it rejoins its pair at no cost.
        let b3 = app.tabs[0]
            .selected_channels
            .iter()
            .position(|c| c.file_index == 1 && c.channel_index == 3)
            .unwrap();
        app.remove_channel(b3);
        app.add_channel(1, 3);
        assert_eq!(app.tabs[0].selected_channels.len(), 20);
        assert_eq!(app.tabs[0].total_channel_units(), 10);
    }

    #[test]
    fn moving_one_half_moves_the_pair() {
        let mut app = pairing_app();
        app.toggle_stacked_mode();
        app.create_plot_area("P2".to_string());
        app.choose_compare_file(0, Some(1));
        app.add_channel(0, 1); // Boost pair in plot 1
        let p2 = app.tabs[0].plot_areas[1].id;
        app.move_channel_to_plot(0, p2);
        assert!(app.tabs[0].plot_areas[0].channel_indices.is_empty());
        assert_eq!(app.tabs[0].plot_areas[1].channel_indices, vec![0, 1]);
    }

    #[test]
    fn me442_custom_channel_log_dispatches_to_motorsport_electronics() {
        // Issue #95: a bare "Time" column with no ME221 fingerprint columns
        // fell through to the RomRaider catch-all, which read it as ms.
        let contents = "Time, Marker, RPM, MAP, Coolant Temp., Lambda Ext. AFR\r\n\
                        0.11,0,1004.00,35.70,59.00,12.04\r\n\
                        1878.42,0,0.00,66.93,103.00,12.96\r\n";
        let Ok((log, ecu)) = UltraLogApp::parse_text_content(contents) else {
            panic!("ME442 log should parse");
        };
        assert!(matches!(ecu, EcuType::MotorsportElectronics));
        assert!((log.times[1] - 1878.31).abs() < 1e-6);
    }

    #[test]
    fn me442_issue_95_fixture_dispatches_to_motorsport_electronics() {
        // The real file through the whole chain, so a parser added ahead of
        // Motorsport Electronics cannot claim it without this failing.
        let path = "exampleLogs/motorsportElectronics/ME442-V2B-PNP_2026_10_20_16_44_06.csv";
        let contents = std::fs::read_to_string(path).expect("issue #95 fixture is bundled");
        let Ok((log, ecu)) = UltraLogApp::parse_text_content(&contents) else {
            panic!("ME442 fixture should parse");
        };
        assert!(matches!(ecu, EcuType::MotorsportElectronics));
        assert_eq!(log.times.len(), 17_140);
        assert!((log.times.last().unwrap() - 1878.31).abs() < 1e-6);
    }

    // === Plot layouts (issue #124) ===

    fn names_in_plot(app: &UltraLogApp, tab: usize, plot: usize) -> Vec<String> {
        let t = &app.tabs[tab];
        t.plot_areas[plot]
            .channel_indices
            .iter()
            .map(|&i| t.selected_channels[i].channel.name())
            .collect()
    }

    #[test]
    fn a_layout_applies_to_another_log_by_name() {
        let mut app = pairing_app();
        app.toggle_stacked_mode();
        app.create_plot_area("Boost".to_string());
        let p2 = app.tabs[0].plot_areas[1].id;
        app.add_channel_to_plot(0, 0, 0); // RPM
        app.add_channel_to_plot(0, 1, p2); // Boost
        app.tabs[0].plot_areas[1].height_pixels = 180.0;
        app.tabs[0].plot_areas[1].collapsed = true;
        let layout = app.capture_plot_layout(0, "pull");

        // File 1 spells RPM `engine/rpm`; normalization maps both to RPM (D4).
        app.tabs.push(Tab::new(1, "b.csv".to_string()));
        let report = app.apply_plot_layout(1, &layout);

        assert_eq!(report.added, 2);
        assert!(report.missing.is_empty());
        let tab = &app.tabs[1];
        assert!(tab.stacked_mode);
        assert_eq!(tab.plot_areas.len(), 2);
        assert_eq!(tab.plot_areas[1].name, "Boost");
        assert_eq!(tab.plot_areas[1].height_pixels, 180.0);
        assert!(tab.plot_areas[1].collapsed);
        assert_eq!(tab.next_plot_area_id, 2);
        assert_eq!(names_in_plot(&app, 1, 0), ["engine/rpm"]);
        assert_eq!(names_in_plot(&app, 1, 1), ["Boost"]);
    }

    #[test]
    fn applying_replaces_the_view_and_reports_missing_channels() {
        let mut app = pairing_app();
        app.add_channel(0, 2); // IAT, which log B does not have
        app.add_channel(0, 1); // Boost
        let layout = app.capture_plot_layout(0, "single");
        assert!(!layout.stacked);

        app.tabs.push(Tab::new(1, "b.csv".to_string()));
        app.tabs[1].stacked_mode = true;
        app.active_tab = Some(1);
        app.add_channel(1, 2); // EGT: applying clears it
        let report = app.apply_plot_layout(1, &layout);

        assert_eq!(report.added, 1);
        assert_eq!(report.missing, ["IAT"]);
        assert!(!app.tabs[1].stacked_mode);
        assert_eq!(app.tabs[1].plot_areas.len(), 1);
        assert_eq!(names_in_plot(&app, 1, 0), ["Boost"]);
    }

    #[test]
    fn names_match_case_insensitively() {
        let mut app = pairing_app();
        app.field_normalization = false;
        let layout = PlotLayout {
            name: "x".into(),
            stacked: false,
            plots: vec![LayoutPlot {
                name: String::new(),
                height_px: f32::NAN,
                collapsed: true,
                channels: vec![LayoutChannel {
                    name: "boost".into(),
                    computed: false,
                }],
                same_scale: false,
            }],
        };
        let report = app.apply_plot_layout(0, &layout);
        assert_eq!(report.added, 1);
        let plot = &app.tabs[0].plot_areas[0];
        assert_eq!(plot.name, "Plot 1", "a blank name gets the default");
        assert_eq!(
            plot.height_pixels, 300.0,
            "a non-finite height keeps the default"
        );
        assert!(!plot.collapsed, "single-plot mode is never collapsed");
    }

    #[test]
    fn a_layout_keeps_log_a_only_and_pairs_again_on_apply() {
        let mut app = pairing_app();
        app.choose_compare_file(0, Some(1));
        app.add_channel(0, 0); // RPM brings engine/rpm from log B
        assert_eq!(app.tabs[0].selected_channels.len(), 2);
        let layout = app.capture_plot_layout(0, "cmp");
        assert_eq!(layout.channel_count(), 1, "log B follows from pairing (D8)");

        let report = app.apply_plot_layout(0, &layout);
        assert_eq!(report.added, 1);
        let tab = &app.tabs[0];
        assert_eq!(tab.selected_channels.len(), 2);
        assert_eq!(tab.partner(0), Some(1));
        assert_eq!(tab.compare_file(), Some(1), "log B stays chosen (D5)");
    }

    #[test]
    fn apply_respects_the_channel_caps() {
        let names: Vec<String> = (0..12).map(|i| format!("ch{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = UltraLogApp::default();
        app.files.push(file_with_channels("a.csv", &refs));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        let mut channels: Vec<LayoutChannel> = names
            .iter()
            .map(|n| LayoutChannel {
                name: n.clone(),
                computed: false,
            })
            .collect();
        channels.push(channels[0].clone()); // a repeated name is skipped, not counted
        let layout = PlotLayout {
            name: "big".into(),
            stacked: false,
            plots: vec![LayoutPlot {
                name: "Plot 1".into(),
                height_px: 300.0,
                collapsed: false,
                channels,
                same_scale: false,
            }],
        };
        let report = app.apply_plot_layout(0, &layout);
        assert_eq!(report.added, MAX_CHANNELS);
        assert_eq!(report.over_capacity, 2);
        assert_eq!(report.duplicates, 1);
        assert_eq!(app.tabs[0].selected_channels.len(), MAX_CHANNELS);
    }

    #[test]
    fn computed_entries_resolve_only_to_applied_computed_channels() {
        use crate::computed::{ComputedChannel, ComputedChannelTemplate};
        let mut app = pairing_app();
        let layout = PlotLayout {
            name: "c".into(),
            stacked: true,
            plots: vec![LayoutPlot {
                name: "P".into(),
                height_px: 300.0,
                collapsed: false,
                channels: vec![LayoutChannel {
                    name: "Boost psi".into(),
                    computed: true,
                }],
                same_scale: false,
            }],
        };
        assert_eq!(app.apply_plot_layout(0, &layout).missing, ["Boost psi"]);

        let mut c = ComputedChannel::from_template(ComputedChannelTemplate::new(
            "Boost psi".into(),
            "Boost * 0.145".into(),
            "psi".into(),
            String::new(),
        ));
        c.cached_data = Some(vec![0.0; 11]);
        app.add_computed_channel(c);
        let report = app.apply_plot_layout(0, &layout);
        assert_eq!(report.added, 1);
        let selected = &app.tabs[0].selected_channels[0];
        assert!(selected.channel.is_computed());
        assert_eq!(
            selected.channel_index, 3,
            "virtual index past the 3 log channels"
        );
        assert_eq!(app.tabs[0].plot_areas[0].channel_indices, vec![0]);

        let saved = app.capture_plot_layout(0, "again");
        assert!(saved.plots[0].channels[0].computed);
    }

    #[test]
    fn saving_refuses_an_empty_view_and_replaces_by_name() {
        let mut app = pairing_app();
        assert!(!app.save_plot_layout("empty"), "no channels selected");
        app.add_channel(0, 0);
        assert!(!app.save_plot_layout("   "), "blank name");
        assert!(app.save_plot_layout(" pull "));
        app.add_channel(0, 1);
        assert!(app.save_plot_layout("pull"));
        assert_eq!(app.plot_layouts.items.len(), 1);
        assert_eq!(
            app.plot_layouts.items[0].name, "pull",
            "the name is trimmed"
        );
        assert_eq!(app.plot_layouts.items[0].channel_count(), 2);
        assert_eq!(app.selected_plot_layout.as_deref(), Some("pull"));

        app.delete_plot_layout("pull");
        assert!(app.plot_layouts.items.is_empty());
        assert_eq!(app.selected_plot_layout, None);
    }

    #[test]
    fn channel_extrema_skip_non_finite_and_keep_first_min_last_max() {
        let e = ChannelExtrema::of(&[
            f64::NAN,
            3.0,
            1.0,
            f64::INFINITY,
            1.0,
            3.0,
            f64::NEG_INFINITY,
        ])
        .unwrap();
        assert_eq!((e.min, e.min_index), (1.0, 2));
        assert_eq!((e.max, e.max_index), (3.0, 5));
        assert_eq!(ChannelExtrema::of(&[f64::NAN, f64::INFINITY]), None);
        assert_eq!(ChannelExtrema::of(&[]), None);
    }

    /// RPM is the record index, so the max record and value are `len - 1`.
    fn computed(name: &str, data: Vec<f64>) -> crate::computed::ComputedChannel {
        use crate::computed::{ComputedChannel, ComputedChannelTemplate};
        let mut c = ComputedChannel::from_template(ComputedChannelTemplate::new(
            name.into(),
            "RPM".into(),
            String::new(),
            String::new(),
        ));
        c.cached_data = Some(data);
        c
    }

    #[test]
    fn extrema_cache_follows_file_removal() {
        let mut app = UltraLogApp::default();
        app.files.push(file_with_assumed_seconds(
            "a.csv",
            (0..5).map(f64::from).collect(),
        ));
        app.files.push(file_with_assumed_seconds(
            "b.csv",
            (0..10).map(f64::from).collect(),
        ));
        assert_eq!(app.get_channel_extrema(0, 0).unwrap().max, 4.0);
        assert_eq!(app.get_channel_extrema(1, 0).unwrap().max_index, 9);

        app.remove_file(0);

        // b.csv is file 0 now; its cached entry moved with it, a.csv's is gone.
        assert_eq!(app.minmax_cache.len(), 1);
        let e = app.get_channel_extrema(0, 0).unwrap();
        assert_eq!((e.max, e.max_index), (9.0, 9));
    }

    #[test]
    fn extrema_cache_is_cleared_when_a_computed_channel_is_removed() {
        let mut app = UltraLogApp::default();
        app.files
            .push(file_with_times("a.csv", (0..4).map(f64::from).collect()));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.add_computed_channel(computed("first", vec![1.0, 2.0, 3.0, 4.0]));
        app.add_computed_channel(computed("second", vec![-8.0, 0.0, 0.0, 9.0]));
        assert_eq!(app.get_channel_min_max(0, 1), Some((1.0, 4.0)));
        assert_eq!(app.get_channel_min_max(0, 2), Some((-8.0, 9.0)));
        app.add_channel(0, 0);
        let mut first = app.tabs[0].selected_channels[0].clone();
        first.channel_index = 1;
        app.channel_range_stats(&first, (0.0, 3.0));
        assert!(!app.range_stats_cache.is_empty());

        app.remove_computed_channel(0);
        assert!(app.range_stats_cache.is_empty());

        // "second" is channel 1 now; a stale entry would still say 1..4.
        assert_eq!(app.get_channel_min_max(0, 1), Some((-8.0, 9.0)));
        assert_eq!(app.get_channel_min_max(0, 2), None);
    }

    #[test]
    fn extrema_cache_is_cleared_by_a_time_unit_switch() {
        use crate::state::TimeUnit;
        let mut app = UltraLogApp::default();
        app.files.push(file_with_assumed_seconds(
            "a.csv",
            (0..5).map(f64::from).collect(),
        ));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.get_channel_extrema(0, 0);
        assert!(!app.minmax_cache.is_empty());

        assert!(app.set_assumed_time_unit(0, TimeUnit::Milliseconds));
        assert!(app.minmax_cache.is_empty());
    }
}

#[cfg(test)]
mod side_panel_width_tests {
    //! The side panel must keep the width it has. A 3.6.1 report from Windows: every mouse move
    //! or arrow key moved the Log Viewer to the right until it left the window. At the Large and
    //! Extra large font sizes the Plot layouts name row was a little wider than the panel, the
    //! panel grew to fit it, and the next frame filled the new width again.
    use super::*;

    const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    /// Widest the side panel may settle at, from its 280 px default. The table tools' role grid
    /// (label, a combo of at least 120 px, a warning icon) needs about 320-400 px; the other
    /// tools fit the default to within a few pixels.
    fn max_settled_width(tool: ActiveTool) -> f32 {
        if tool.generator_kind().is_some() {
            420.0
        } else {
            300.0
        }
    }

    /// Side panel widths over `frames` frames, each with a pointer move and an arrow key.
    fn widths(
        font_scale: FontScale,
        ppp: f32,
        panel: ActivePanel,
        tool: ActiveTool,
        frames: usize,
    ) -> Vec<f32> {
        let mut app = UltraLogApp {
            font_scale,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(ppp);
        app.sync_fonts(&ctx);
        app.sync_theme(&ctx);

        let LoadResult::Success(file) = UltraLogApp::load_file_sync(PathBuf::from(HALTECH)) else {
            panic!("fixture did not load");
        };
        let times = file.log.get_times_as_f64().to_vec();
        let name = file.name.clone();
        app.files.push(*file);
        let mut tab = Tab::new(0, name);
        tab.time_range = Some((times[0], times[times.len() - 1]));
        tab.cursor_time = Some(times[0]);
        tab.cursor_record = Some(0);
        app.tabs.push(tab);
        app.active_tab = Some(0);
        app.selected_file = Some(0);
        app.update_time_range();
        app.active_panel = panel;
        app.active_tool = tool;

        (0..frames)
            .map(|i| {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1712.0, 690.0) / ppp,
                    )),
                    ..Default::default()
                };
                input
                    .viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .native_pixels_per_point = Some(ppp);
                input.events.push(egui::Event::PointerMoved(egui::pos2(
                    700.0 + i as f32,
                    300.0,
                )));
                input.events.push(egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                });
                let mut width = 0.0;
                let mut out = ctx.run_ui(input, |ui| width = app.render_root(ui));
                out.textures_delta.clear();
                width
            })
            .collect()
    }

    #[test]
    fn side_panel_does_not_grow_on_repaint() {
        // Steve's laptop: 1712 x 720 physical pixels, tried at 100 % and 150 % scaling.
        for (font_scale, ppp) in [
            FontScale::Small,
            FontScale::Medium,
            FontScale::Large,
            FontScale::ExtraLarge,
        ]
        .into_iter()
        .flat_map(|f| [1.0, 1.25, 1.5].map(|p| (f, p)))
        {
            for panel in [
                ActivePanel::Files,
                ActivePanel::ToolProperties,
                ActivePanel::Tools,
                ActivePanel::Settings,
            ] {
                for tool in ActiveTool::ALL {
                    let w = widths(font_scale, ppp, panel, tool, 12);
                    let label = format!("{font_scale:?} @{ppp} {} {}", panel as u8, tool as u8);
                    // A row may widen the panel on the first frames; after that it is fixed.
                    assert!(
                        (w[11] - w[3]).abs() < 0.5,
                        "{label}: side panel kept growing: {w:?}"
                    );
                    // And it stays near its default: a row that is too wide must not open it
                    // to the 60 % cap either (egui keeps the wider width after a tool switch).
                    assert!(
                        w[11] < max_settled_width(tool),
                        "{label}: side panel opened at {}: {w:?}",
                        w[11]
                    );
                }
            }
        }
    }
}

/// Tests for the trust fixes of 4.2.0 (`docs/plans/2026-12-27-ux-audit.md`, D1-D16) that act
/// on the app as a whole.
#[cfg(test)]
mod trust_fix_tests {
    use super::*;

    const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    /// One frame with these key presses.
    fn press(app: &mut UltraLogApp, keys: &[(egui::Key, egui::Modifiers)]) {
        let ctx = egui::Context::default();
        let mut events = vec![egui::Event::ModifiersChanged(
            keys.first().map(|k| k.1).unwrap_or_default(),
        )];
        events.extend(keys.iter().map(|&(key, modifiers)| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }));
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.handle_keyboard_shortcuts(ui.ctx()));
        out.textures_delta.clear();
    }

    const NONE: egui::Modifiers = egui::Modifiers::NONE;

    /// D6: the cursor keys work wherever the timeline shows, with no Log Viewer channel.
    #[test]
    fn cursor_keys_need_a_timeline_not_a_selected_channel() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        assert!(app.get_selected_channels().is_empty());
        for tool in [
            ActiveTool::LogViewer,
            ActiveTool::Histogram,
            ActiveTool::Health,
        ] {
            app.active_tool = tool;
            assert!(app.timeline_visible(), "{tool:?}");
            app.set_cursor_time(None);
            app.set_cursor_record(Some(0));
            press(&mut app, &[(egui::Key::ArrowRight, NONE)]);
            assert_eq!(app.get_cursor_record(), Some(1), "{tool:?}");
            press(&mut app, &[(egui::Key::End, NONE)]);
            let last = app.files[0].log.times.len() - 1;
            assert_eq!(app.get_cursor_record(), Some(last), "{tool:?}");
            press(&mut app, &[(egui::Key::Space, NONE)]);
            assert!(app.is_playing, "{tool:?}");
            press(&mut app, &[(egui::Key::Escape, NONE)]);
            assert!(!app.is_playing, "{tool:?}");
        }
    }

    /// D6: a tool without a timeline starts no playback and moves no cursor.
    #[test]
    fn playback_keys_do_nothing_without_a_timeline() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        app.add_channel(0, 0);
        for tool in [ActiveTool::ScatterPlot, ActiveTool::FuelCorrection] {
            app.active_tool = tool;
            assert!(!app.timeline_visible(), "{tool:?}");
            app.set_cursor_record(Some(5));
            press(
                &mut app,
                &[(egui::Key::Space, NONE), (egui::Key::ArrowRight, NONE)],
            );
            assert!(!app.is_playing, "{tool:?}");
            assert_eq!(app.get_cursor_record(), Some(5), "{tool:?}");
        }
        // Escape still stops a playback started elsewhere
        app.is_playing = true;
        press(&mut app, &[(egui::Key::Escape, NONE)]);
        assert!(!app.is_playing);
    }

    /// D6: Cmd+E reaches every tool that exports, with no Log Viewer channel selected.
    #[test]
    fn cmd_e_opens_the_export_in_a_tool_without_selected_channels() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        app.active_tool = ActiveTool::Histogram;
        app.tabs[0].histogram_state.config.x_channel = Some(0);
        app.tabs[0].histogram_state.config.y_channel = Some(1);
        press(&mut app, &[(egui::Key::E, egui::Modifiers::COMMAND)]);
        assert!(app.show_export_dialog);

        // And says why when the tool has nothing to export
        app.show_export_dialog = false;
        app.active_tool = ActiveTool::Health;
        press(&mut app, &[(egui::Key::E, egui::Modifiers::COMMAND)]);
        assert!(!app.show_export_dialog);
        assert!(app.last_toast().is_some());
    }

    /// Run the load queue to its end.
    fn finish_loads(app: &mut UltraLogApp) {
        let start = std::time::Instant::now();
        while app.load_receiver.is_some() {
            app.check_loading_complete();
            assert!(start.elapsed().as_secs() < 60, "the loads did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn example(path: &str) -> PathBuf {
        std::env::current_dir().unwrap().join(path)
    }

    /// A3: a file the user opened is listed as recent when it has loaded; a failed load and a
    /// load asked for through MCP are not. A5: the loading tab counts the batch.
    #[test]
    fn recent_files_and_the_loading_count() {
        const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";
        let mut app = UltraLogApp::default();
        assert_eq!(app.load_progress(), None);
        let (log, second, bad) = (
            example(HALTECH),
            example("exampleLogs/speeduino/speeduino.mlg"),
            example("exampleLogs/not-a-log/BaseMegaJolt.mjlj"),
        );
        app.accept_dropped_files(vec![log.clone(), bad.clone(), second.clone()]);
        let (name, at, total) = app.load_progress().expect("a load runs");
        assert_eq!(
            (name.as_str(), at, total),
            ("2025-07-18_0221pm_Log1120.csv", 1, 3)
        );
        // One done: the second of three
        let start = std::time::Instant::now();
        while app.files.is_empty() {
            app.check_loading_complete();
            assert!(start.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if let Some((_, at, total)) = app.load_progress() {
            assert_eq!((at, total), (2, 3));
        }
        finish_loads(&mut app);
        assert_eq!(app.load_progress(), None);
        assert_eq!(app.files.len(), 2);
        // Newest first; the refused file is not listed
        assert_eq!(app.recent_files, vec![second.clone(), log.clone()]);

        // The next batch counts from one again
        app.remove_file(0);
        app.start_loading_file(log.clone());
        assert_eq!(app.load_progress().map(|p| (p.1, p.2)), Some((1, 1)));
        finish_loads(&mut app);
        assert_eq!(app.recent_files, vec![log.clone(), second.clone()]);

        // MCP load_file: loaded, not listed
        let mut app = UltraLogApp::default();
        let response = app.handle_ipc_command(crate::ipc::commands::IpcCommand::LoadFile {
            path: log.to_string_lossy().to_string(),
        });
        assert!(matches!(response, crate::ipc::commands::IpcResponse::Ok(_)));
        finish_loads(&mut app);
        assert_eq!(app.files.len(), 1);
        assert!(app.recent_files.is_empty() && app.loads_not_recent.is_empty());

        // MCP asks twice, then for a file that is open: no mark is left behind, so the
        // file is listed when the user opens it later
        let load = |app: &mut UltraLogApp| {
            app.handle_ipc_command(crate::ipc::commands::IpcCommand::LoadFile {
                path: second.to_string_lossy().to_string(),
            })
        };
        load(&mut app);
        load(&mut app);
        finish_loads(&mut app);
        load(&mut app);
        assert!(app.recent_files.is_empty() && app.loads_not_recent.is_empty());
        app.remove_file(1);
        app.start_loading_file(second.clone());
        finish_loads(&mut app);
        assert_eq!(app.recent_files, vec![second.clone()]);

        // The user's load of a file stays the user's when MCP asks for it meanwhile, and
        // a file MCP queued becomes the user's when the user opens it
        let mut app = UltraLogApp::default();
        app.start_loading_file(log.clone());
        app.start_loading_file_unlisted(log.clone());
        app.start_loading_file_unlisted(second.clone());
        app.start_loading_file(second.clone());
        finish_loads(&mut app);
        assert_eq!(app.recent_files, vec![second.clone(), log.clone()]);
        assert!(app.loads_not_recent.is_empty());
    }

    /// Q2: a log the user opens starts on the Overview view, with one toast and an Undo back
    /// to the empty chart. A log opened through MCP starts empty, and so does every log when
    /// the setting says so.
    #[test]
    fn a_log_the_user_opens_starts_on_overview() {
        let log = example(HALTECH);
        let mut app = UltraLogApp::default();
        app.start_loading_file(log.clone());
        finish_loads(&mut app);
        assert!(!app.tabs[0].selected_channels.is_empty());
        assert!(app.tabs[0].stacked_mode);
        let toast = app
            .toasts
            .iter()
            .find(|t| matches!(t.action, Some(ToastAction::Undo(_))))
            .expect("a toast with Undo");
        assert!(toast.message.starts_with("Overview: "), "{}", toast.message);
        let action = toast.action.clone().unwrap();
        app.run_toast_action(action);
        assert!(app.tabs[0].selected_channels.is_empty());

        // Through MCP: no view
        let mut app = UltraLogApp::default();
        app.handle_ipc_command(crate::ipc::commands::IpcCommand::LoadFile {
            path: log.to_string_lossy().to_string(),
        });
        finish_loads(&mut app);
        assert_eq!(app.files.len(), 1);
        assert!(app.tabs[0].selected_channels.is_empty());

        // Setting: empty chart
        let mut app = UltraLogApp {
            open_with: crate::settings::OpenWith::Empty,
            ..Default::default()
        };
        app.start_loading_file(log.clone());
        finish_loads(&mut app);
        assert!(app.tabs[0].selected_channels.is_empty());

        // Two logs in one batch: one toast for both, without Undo
        let mut app = UltraLogApp::default();
        app.start_loading_file(log);
        app.start_loading_file(example("exampleLogs/rusefi/rusefilog.mlg"));
        finish_loads(&mut app);
        assert!(app.tabs.iter().all(|t| !t.selected_channels.is_empty()));
        assert!(app.toasts.iter().any(|t| t.message.contains("2 logs")));
        assert!(app.toasts.iter().all(|t| t.action.is_none()));
    }

    /// A settings file from a newer build with a value this build does not know still loads.
    /// Review of PR E: the Overview toast offers Undo only for a tab the user has not
    /// changed since the view went on (the batch can end much later).
    #[test]
    fn the_overview_undo_is_not_offered_for_a_tab_changed_meanwhile() {
        for edit in [false, true] {
            let mut app = UltraLogApp::with_logs(&[HALTECH]);
            app.active_tab = Some(0);
            app.open_with_overview(0);
            assert_eq!(app.overview_batch.len(), 1);
            if edit {
                app.remove_channel(0);
            }
            app.report_overview_batch();
            let toast = app.toasts.back().expect("a toast");
            assert_eq!(toast.action.is_some(), !edit, "edit {edit}");
            assert_eq!(app.undo.is_some(), !edit);
        }
    }

    #[test]
    fn an_unknown_open_with_value_does_not_reset_the_settings() {
        let json = r#"{"open_with":"something_new","show_grid":false}"#;
        let settings: crate::settings::UserSettings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.open_with, crate::settings::OpenWith::Empty);
        assert!(!settings.show_grid);
    }

    /// A path serde cannot write is not listed: it would stop every setting from saving.
    #[cfg(unix)]
    #[test]
    fn a_recent_file_with_a_name_that_is_not_utf8_is_not_listed() {
        use std::os::unix::ffi::OsStrExt;
        let mut app = UltraLogApp::default();
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(b"/logs/caf\xe9.csv"));
        app.note_recent_file(&path);
        assert!(app.recent_files.is_empty());
        app.note_recent_file(std::path::Path::new("/logs/ok.csv"));
        let settings = crate::settings::UserSettings {
            recent_files: app.recent_files.clone(),
            ..Default::default()
        };
        assert!(serde_json::to_string(&settings).is_ok());
    }

    /// The recent list is a persisted preference: a settings file from before it has none.
    #[test]
    fn recent_files_are_saved_in_the_settings() {
        let old: crate::settings::UserSettings = serde_json::from_str("{}").unwrap();
        assert!(old.recent_files.is_empty());
        let settings = crate::settings::UserSettings {
            recent_files: vec![PathBuf::from("/logs/a.csv")],
            ..Default::default()
        };
        let text = serde_json::to_string(&settings).unwrap();
        let back: crate::settings::UserSettings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.recent_files, settings.recent_files);
    }

    /// E2: a file that does not load keeps a card with the reason; one card per path; Retry
    /// takes the card down and loads again; the toast opens the Files panel.
    #[test]
    fn a_failed_load_keeps_a_card() {
        let tune = example("exampleLogs/not-a-log/BaseMegaJolt.mjlj");
        let mut app = UltraLogApp::default();
        app.start_loading_file(tune.clone());
        finish_loads(&mut app);
        assert!(app.files.is_empty());
        assert_eq!(app.failed_loads.len(), 1);
        let card = app.failed_loads[0].clone();
        assert_eq!(card.name, "BaseMegaJolt.mjlj");
        assert_eq!(card.path, tune);
        assert!(!card.reason.is_empty());
        let toast = app.toasts.back().expect("a toast");
        assert_eq!(toast.kind, ToastType::Error);
        assert_eq!(toast.action, Some(ToastAction::ShowFiles(tune.clone())));
        assert!(toast.message.contains(&card.reason));

        // The details name the file, never its folder
        let details = card.details();
        assert!(details.contains("BaseMegaJolt.mjlj") && details.contains(&card.reason));
        assert!(!details.contains("not-a-log"));
        assert!(!crate::state::FailedLoad::REPORT_URL.contains('?'));

        // A reason that quotes a sibling file loses the folder (Emerald's missing .lg2)
        let lg1 = std::path::PathBuf::from("/home/someone/logs/run.lg1");
        app.note_failed_load(
            lg1.clone(),
            "Cannot read LG2 file '/home/someone/logs/run.lg2': not found".to_string(),
        );
        let quoted = app.failed_loads.last().unwrap();
        assert_eq!(quoted.reason, "Cannot read LG2 file 'run.lg2': not found");
        assert!(!quoted.details().contains("someone"));
        assert!(!app.toasts.back().unwrap().message.contains("someone"));
        // Dismissed: its toast goes with the card, the other card stays
        app.drop_failed_load(&lg1);
        assert_eq!(app.failed_loads.len(), 1);
        assert!(app.toasts.iter().all(|t| !t.message.contains("run.lg1")));

        // Retry: the card and its toast go while the load runs, and one card comes back
        app.retry_failed_load(0);
        assert!(app.failed_loads.is_empty());
        assert!(app.toasts.iter().all(|t| t.action.is_none()));
        finish_loads(&mut app);
        assert_eq!(app.failed_loads, [card]);

        // A good file leaves the card alone
        app.start_loading_file(example("exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv"));
        finish_loads(&mut app);
        assert_eq!(app.files.len(), 1);
        assert_eq!(app.failed_loads.len(), 1);
    }

    /// E6: a full single plot says what to do, and its button switches to stacked plots.
    #[test]
    fn a_full_plot_offers_stacked_plots() {
        let mut app =
            UltraLogApp::with_logs(&["exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv"]);
        for channel in 0..MAX_CHANNELS {
            app.add_channel(0, channel);
        }
        assert_eq!(app.tabs[0].selected_channels.len(), MAX_CHANNELS);
        app.toasts.clear();
        app.add_channel(0, MAX_CHANNELS);
        assert_eq!(app.tabs[0].selected_channels.len(), MAX_CHANNELS);
        let toast = app.toasts.back().cloned().expect("a toast");
        assert_eq!(toast.message, UltraLogApp::plot_full_text());
        assert!(toast.message.contains("10") && toast.message.contains("60"));
        let action = toast.action.expect("a button");
        assert_eq!(action, ToastAction::UseStackedPlots(app.tabs[0].id));
        // A reason that is not the cap gets no button, on the same full single plot
        app.show_chart_full("another reason");
        assert_eq!(app.toasts.back().unwrap().action, None);

        app.run_toast_action(action.clone());
        assert!(app.tabs[0].stacked_mode);
        assert_eq!(app.tabs[0].selected_channels.len(), MAX_CHANNELS);
        // Pressed again (or for a closed tab) it changes nothing
        app.run_toast_action(action);
        assert!(app.tabs[0].stacked_mode);
        app.run_toast_action(ToastAction::UseStackedPlots(u64::MAX));
    }

    /// Cmd+Z restores the undo slot; with no slot it does nothing.
    #[test]
    fn cmd_z_undoes_the_last_action() {
        let mut app =
            UltraLogApp::with_logs(&["exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv"]);
        app.custom_normalizations
            .insert("a".to_string(), "b".to_string());
        app.reset_name_mappings();
        assert!(app.custom_normalizations.is_empty());
        press(&mut app, &[(egui::Key::Z, egui::Modifiers::COMMAND)]);
        assert_eq!(app.custom_normalizations.len(), 1);
        press(&mut app, &[(egui::Key::Z, egui::Modifiers::COMMAND)]);
        assert_eq!(app.custom_normalizations.len(), 1);
    }

    /// D8: a drop during a load, or right after another drop, is queued, not ignored.
    #[test]
    fn a_second_drop_during_a_load_also_loads() {
        let mut app = UltraLogApp::default();
        app.accept_dropped_files(vec![example(HALTECH)]);
        assert!(matches!(app.loading_state, LoadingState::Loading(_)));
        // Less than a second later, while the first still loads
        app.accept_dropped_files(vec![example("exampleLogs/speeduino/speeduino.mlg")]);
        // The same file again adds nothing
        app.accept_dropped_files(vec![example(HALTECH)]);
        finish_loads(&mut app);
        let names: Vec<&str> = app.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            ["2025-07-18_0221pm_Log1120.csv", "speeduino.mlg"],
            "both drops loaded, once each"
        );
    }

    /// D8: two log + tune pairs dropped one after the other both attach; the second tune
    /// does not replace the first while its log waits.
    #[test]
    fn two_dropped_log_and_tune_pairs_both_attach() {
        let tune = example("exampleLogs/not-a-log/BaseSpeeduinoMegaSquirt.msq");
        let logs = [
            example("exampleLogs/megasquirt/2026-04-12_12.49.36.mlg"),
            example("exampleLogs/megasquirt/2026-04-12_12.49.36_gps.mlg"),
        ];
        let mut app = UltraLogApp::default();
        app.accept_dropped_files(vec![logs[0].clone(), tune.clone()]);
        app.accept_dropped_files(vec![tune.clone(), logs[1].clone()]);
        assert_eq!(app.pending_tunes.len(), 2);
        finish_loads(&mut app);
        assert_eq!(app.files.len(), 2);
        assert!(app.pending_tunes.is_empty());
        for file in &app.files {
            assert!(file.opened_tune.is_some(), "{}", file.name);
        }
    }

    /// Several tunes in one drop: each goes to the log with its file name, one more to the
    /// log that is left, and a tune with no log is named in a warning. Until 4.2.0 only the
    /// first tune was used and the others were dropped with no message.
    #[test]
    fn each_dropped_tune_goes_to_its_own_log() {
        let dir = std::env::temp_dir().join(format!("ultralog-tunes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let copy = |from: &str, to: &str| {
            let path = dir.join(to);
            std::fs::copy(from, &path).unwrap();
            path
        };
        const TUNE: &str = "exampleLogs/not-a-log/BaseSpeeduinoMegaSquirt.msq";
        let run1 = copy("exampleLogs/megasquirt/2026-04-12_12.49.36.mlg", "run1.mlg");
        let run2 = copy(
            "exampleLogs/megasquirt/2026-04-12_12.49.36_gps.mlg",
            "run2.mlg",
        );
        // The tunes come first and in the other order: the name decides, not the order
        let tune2 = copy(TUNE, "RUN2.msq");
        let tune1 = copy(TUNE, "run1.msq");
        let other = copy(TUNE, "other.msq");
        let extra = copy(TUNE, "extra.msq");

        let mut app = UltraLogApp::default();
        app.accept_dropped_files(vec![
            tune2.clone(),
            other.clone(),
            tune1.clone(),
            extra.clone(),
            run1.clone(),
            run2.clone(),
        ]);
        let waiting = |app: &UltraLogApp, log: &PathBuf| {
            app.pending_tunes
                .iter()
                .find(|(l, _)| l == log)
                .map(|(_, t)| t.clone())
        };
        assert_eq!(waiting(&app, &run1), Some(tune1.clone()));
        assert_eq!(waiting(&app, &run2), Some(tune2.clone()));
        // The two others are named, not attached: after the loads, so the load and attach
        // toasts do not push the warning out before it is read
        assert!(app.toasts.is_empty(), "the warning waits for the batch");
        finish_loads(&mut app);
        assert!(app.files.iter().all(|f| f.opened_tune.is_some()));
        let named = |app: &UltraLogApp| {
            let (toast, kind) = app.last_toast().expect("a warning");
            assert!(kind == ToastType::Warning, "{toast}");
            toast.to_string()
        };
        let toast = named(&app);
        assert!(
            toast.contains("other.msq") && toast.contains("extra.msq"),
            "{toast}"
        );

        // Tunes only, both logs open and run2 in front: each tune still goes to the log of
        // its name, and the attach toast names the tune
        for file in &mut app.files {
            file.opened_tune = None;
        }
        app.toasts.clear();
        app.active_tab = app
            .tabs
            .iter()
            .position(|t| app.files[t.file_index].path == run2);
        app.accept_dropped_files(vec![tune1.clone(), tune2.clone(), other.clone()]);
        let tune_of = |app: &UltraLogApp, log: &PathBuf| {
            let file = app.files.iter().find(|f| &f.path == log).unwrap();
            match &file.opened_tune.as_ref().expect("a tune").source {
                crate::tune::TuneSource::File(path) => path.clone(),
                _ => panic!("not an opened tune"),
            }
        };
        assert_eq!(tune_of(&app, &run1), tune1);
        assert_eq!(tune_of(&app, &run2), tune2);
        // The third has no log of its name and is not put on the tab in front
        assert!(named(&app).contains("other.msq"));
        assert!(app.toasts.iter().any(|t| t.message.contains("run1.msq")));

        // Two tunes with no log of their name and one log: neither is guessed
        let mut app = UltraLogApp::default();
        app.accept_dropped_files(vec![other.clone(), extra.clone(), run1.clone()]);
        assert!(app.pending_tunes.is_empty());
        finish_loads(&mut app);
        assert!(app.files[0].opened_tune.is_none());
        assert!(named(&app).contains("extra.msq"));

        // The same name in two folders: a tune goes to the log beside it
        let sub = dir.join("b");
        std::fs::create_dir_all(&sub).unwrap();
        let run1_b = sub.join("run1.mlg");
        std::fs::copy(&run2, &run1_b).unwrap();
        let tune_b = sub.join("run1.msq");
        std::fs::copy(TUNE, &tune_b).unwrap();
        let mut app = UltraLogApp::default();
        app.accept_dropped_files(vec![
            run1.clone(),
            run1_b.clone(),
            tune_b.clone(),
            tune1.clone(),
        ]);
        assert_eq!(waiting(&app, &run1_b), Some(tune_b));
        assert_eq!(waiting(&app, &run1), Some(tune1.clone()));

        // One tune with another name and one log without a tune: as before, it is that log's
        let mut app = UltraLogApp::default();
        app.accept_dropped_files(vec![other.clone(), run1.clone()]);
        assert_eq!(waiting(&app, &run1), Some(other));
        assert!(app.toasts.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A tune dropped by itself while a log loads goes to that log, not to the open tab.
    #[test]
    fn a_tune_dropped_during_a_load_waits_for_that_log() {
        let tune = example("exampleLogs/not-a-log/BaseSpeeduinoMegaSquirt.msq");
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        let log = example("exampleLogs/megasquirt/2026-04-12_12.49.36.mlg");
        app.accept_dropped_files(vec![log.clone()]);
        assert!(app.load_receiver.is_some());
        app.accept_dropped_files(vec![tune]);
        assert_eq!(app.pending_tunes.len(), 1);
        assert_eq!(app.pending_tunes[0].0, log);
        finish_loads(&mut app);
        assert!(app.files[0].opened_tune.is_none(), "not the open log");
        assert!(app.files[1].opened_tune.is_some());
    }

    /// Run an update check with a fixed answer to its end; the toast it left, if any.
    fn update_check(app: &mut UltraLogApp, manual: bool) -> Option<String> {
        app.toasts.clear();
        app.start_update_check_with(manual, || UpdateCheckResult::UpToDate);
        let start = std::time::Instant::now();
        while app.update_check_receiver.is_some() {
            app.check_update_complete();
            assert!(start.elapsed().as_secs() < 10);
            std::thread::yield_now();
        }
        app.toasts.pop_back().map(|t| t.message)
    }

    /// D9: a manual check answers when startup checks are off (no startup check has run).
    #[test]
    fn a_manual_update_check_always_reports() {
        let mut app = UltraLogApp {
            auto_check_updates: false,
            ..Default::default()
        };
        assert!(!app.startup_check_done);
        assert_eq!(
            update_check(&mut app, true),
            Some(t!("toast.up_to_date").to_string())
        );
        // The startup check stays silent when there is nothing new, before and after
        assert_eq!(update_check(&mut app, false), None);
        let mut app = UltraLogApp::default();
        assert_eq!(update_check(&mut app, false), None);
    }

    /// A computed channel of file 0 with one value per record.
    fn push_computed(app: &mut UltraLogApp, name: &str) -> usize {
        let template = crate::computed::ComputedChannelTemplate::new(
            name.to_string(),
            "1".to_string(),
            String::new(),
            String::new(),
        );
        let mut channel = crate::computed::ComputedChannel::from_template(template);
        channel.cached_data = Some(vec![1.0; app.files[0].log.times.len()]);
        let list = app.file_computed_channels.entry(0).or_default();
        list.push(channel);
        list.len() - 1
    }

    /// D3: a computed channel added in stacked mode is in a plot area, so it is drawn.
    #[test]
    fn a_computed_channel_added_in_stacked_mode_is_in_a_plot() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        app.add_channel(0, 0);
        app.toggle_stacked_mode();
        let computed = push_computed(&mut app, "Mine");
        app.add_computed_channel_to_chart(computed);
        let tab = &app.tabs[0];
        let selected = tab.selected_channels.len() - 1;
        assert_eq!(tab.selected_channels[selected].channel.name(), "Mine");
        assert!(
            tab.plot_areas
                .iter()
                .any(|p| p.channel_indices.contains(&selected)),
            "the channel is selected but in no plot area"
        );
        // A second add is refused, and adds no second line
        assert_eq!(
            app.add_computed_to_chart(0, computed),
            Err(t!("toast.channel_already_on_chart").to_string())
        );
        assert_eq!(app.tabs[0].selected_channels.len(), 2);
    }

    /// D3: the stacked limit applies to computed channels (a full plot, not 10 in all), and
    /// a refused add says why.
    #[test]
    fn computed_channels_use_the_plot_caps() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        app.toggle_stacked_mode();
        for i in 0..crate::state::MAX_CHANNELS_PER_PLOT {
            let c = push_computed(&mut app, &format!("C{i}"));
            app.add_computed_to_chart(0, c).unwrap();
        }
        let c = push_computed(&mut app, "One more");
        assert!(
            app.add_computed_to_chart(0, c).is_err(),
            "the one plot is full"
        );
        app.create_plot_area("Plot 2".to_string());
        app.add_computed_to_chart(0, c).unwrap();
        let tab = &app.tabs[0];
        assert_eq!(
            tab.plot_areas[1].channel_indices,
            [crate::state::MAX_CHANNELS_PER_PLOT]
        );
    }
}

#[cfg(test)]
mod shell_tests {
    //! 4.2.0 shell and navigation (plan section 7): tool groups, panel names, shortcuts, the
    //! tab bar in every tool, Settings sections.
    use super::*;
    use crate::state::{ActivePanel, ToolGroup};
    use crate::ui::shortcuts::Shortcut;
    use crate::ui::tool_switcher::RowLayout;

    const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    fn ctx_for(app: &mut UltraLogApp) -> egui::Context {
        let ctx = egui::Context::default();
        app.sync_fonts(&ctx);
        app.sync_theme(&ctx);
        ctx
    }

    /// One frame of the whole window at `width`, with the key handler, as `logic` + `ui` run.
    fn frame(app: &mut UltraLogApp, ctx: &egui::Context, width: f32, keys: &[Shortcut]) {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 700.0),
            )),
            ..Default::default()
        };
        for shortcut in keys {
            let keys = shortcut.keys();
            let mut modifiers = keys.modifiers;
            // What a real key event carries on this platform
            if modifiers.command {
                if cfg!(target_os = "macos") {
                    modifiers.mac_cmd = true;
                } else {
                    modifiers.ctrl = true;
                }
            }
            input.events.push(egui::Event::ModifiersChanged(modifiers));
            input.events.push(egui::Event::Key {
                key: keys.logical_key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
            // And let go: egui marks a press of a key that is still down as a repeat
            input.events.push(egui::Event::Key {
                key: keys.logical_key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            });
        }
        if keys.is_empty() {
            input
                .events
                .push(egui::Event::ModifiersChanged(Default::default()));
        }
        let mut out = ctx.run_ui(input, |ui| {
            app.handle_keyboard_shortcuts(ui.ctx());
            app.render_root(ui);
        });
        out.textures_delta.clear();
    }

    /// Edit > Find: the click's own frame cannot give the field the focus (egui gives it up
    /// when the pointer is elsewhere), so it is asked for on the frame after.
    #[test]
    fn find_from_the_menu_puts_the_text_cursor_in_the_find_box() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        let ctx = ctx_for(&mut app);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 700.0));
        let at = egui::pos2(1000.0, 400.0);
        let run = |app: &mut UltraLogApp, events: Vec<egui::Event>, menu: bool| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.settle_find_focus(ui.ctx());
                if menu {
                    app.focus_find_next_frame(ui.ctx());
                }
                app.render_root(ui);
            });
            out.textures_delta.clear();
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(&mut app, vec![egui::Event::PointerMoved(at)], false);
        run(&mut app, vec![button(true)], false);
        // The frame of the click on the menu item
        run(&mut app, vec![button(false)], true);
        assert!(app.pending_find_focus);
        run(&mut app, vec![], false);
        run(&mut app, vec![], false);
        assert!(!app.pending_find_focus);
        assert!(app.active_panel == ActivePanel::ToolProperties);
        let field = UltraLogApp::find_field_id(app.tabs[0].id);
        assert_eq!(ctx.memory(|m| m.focused()), Some(field));
    }

    #[test]
    fn every_tool_is_in_one_group_and_the_groups_are_whole() {
        let mut grouped = ActiveTool::GROUPED.to_vec();
        for tool in ActiveTool::ALL {
            assert_eq!(
                grouped.iter().filter(|t| **t == tool).count(),
                1,
                "{tool:?}"
            );
        }
        // A group's tools are next to each other, in View, Check, Tune order
        grouped.dedup_by_key(|t| t.group());
        assert_eq!(
            grouped.iter().map(|t| t.group()).collect::<Vec<_>>(),
            ToolGroup::ALL
        );
        assert_eq!(ToolGroup::View.tools().next(), Some(ActiveTool::LogViewer));
        assert_eq!(ToolGroup::Check.tools().count(), 2);
        assert_eq!(ToolGroup::Tune.tools().count(), 4);
        // The shortcut digits did not move with the row
        assert_eq!(ActiveTool::LambdaDelay.shortcut_digit(), 4);
        assert_eq!(ActiveTool::KnockMap.shortcut_digit(), 9);
    }

    #[test]
    fn the_tool_row_is_tabs_when_wide_and_one_menu_per_group_when_narrow() {
        let mut app = UltraLogApp::default();
        let ctx = ctx_for(&mut app);
        frame(&mut app, &ctx, 1700.0, &[]);
        assert_eq!(app.tool_row_layout, Some(RowLayout::Tabs));
        frame(&mut app, &ctx, 700.0, &[]);
        assert_eq!(app.tool_row_layout, Some(RowLayout::Menus));
        // The narrow row keeps every tool reachable by its key
        frame(
            &mut app,
            &ctx,
            700.0,
            &[Shortcut::Tool(ActiveTool::KnockMap)],
        );
        assert_eq!(app.active_tool, ActiveTool::KnockMap);
    }

    #[test]
    fn the_second_panel_is_channels_in_the_log_viewer_and_setup_elsewhere() {
        rust_i18n::set_locale("en");
        let panel = ActivePanel::ToolProperties;
        assert_eq!(panel.label(ActiveTool::LogViewer), "Channels");
        for tool in ActiveTool::ALL.into_iter().skip(1) {
            assert_eq!(panel.label(tool), "Setup", "{tool:?}");
        }
        assert_eq!(ActivePanel::Tools.label(ActiveTool::Pulls), "Analyze");
        assert_ne!(ActivePanel::Tools.icon(), ActiveTool::AccelEnrich.icon());
    }

    #[test]
    fn the_keys_reach_their_actions_through_a_real_frame() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        let ctx = ctx_for(&mut app);
        frame(
            &mut app,
            &ctx,
            1400.0,
            &[Shortcut::Tool(ActiveTool::LambdaDelay)],
        );
        assert_eq!(app.active_tool, ActiveTool::LambdaDelay);
        frame(
            &mut app,
            &ctx,
            1400.0,
            &[Shortcut::Panel(ActivePanel::Tools)],
        );
        assert!(app.active_panel == ActivePanel::Tools);
        frame(
            &mut app,
            &ctx,
            1400.0,
            &[Shortcut::Panel(ActivePanel::Settings)],
        );
        assert!(app.active_panel == ActivePanel::Settings);
        frame(
            &mut app,
            &ctx,
            1400.0,
            &[Shortcut::Panel(ActivePanel::Files)],
        );
        assert!(app.active_panel == ActivePanel::Files);
        // Cmd+F is Find, not the Files panel
        frame(&mut app, &ctx, 1400.0, &[Shortcut::Find]);
        assert_eq!(app.active_tool, ActiveTool::LogViewer);
        assert!(app.active_panel == ActivePanel::ToolProperties);
    }

    #[test]
    fn the_question_mark_opens_the_shortcuts_window() {
        let mut app = UltraLogApp::default();
        let ctx = ctx_for(&mut app);
        frame(&mut app, &ctx, 1400.0, &[Shortcut::Help]);
        assert!(app.show_shortcuts);
        // The window draws (a frame with it open), and the key closes it again
        frame(&mut app, &ctx, 1400.0, &[]);
        app.render_shortcuts_window(&ctx);
        frame(&mut app, &ctx, 1400.0, &[Shortcut::Help]);
        assert!(!app.show_shortcuts);
    }

    /// C5: a tool without a timeline cannot show or stop a playback.
    #[test]
    fn playback_stops_on_a_switch_to_a_tool_without_a_timeline() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        assert!(app.timeline_visible());
        app.is_playing = true;
        app.set_active_tool(ActiveTool::Histogram);
        assert!(app.is_playing, "the Histogram has the timeline");
        app.set_active_tool(ActiveTool::ScatterPlot);
        assert!(!app.is_playing);
        app.set_active_tool(ActiveTool::LogViewer);
        app.is_playing = true;
        app.set_active_tool(ActiveTool::Pulls);
        assert!(app.is_playing, "Pulls has the timeline today");
        app.set_active_tool(ActiveTool::FuelCorrection);
        assert!(!app.is_playing);
    }

    /// C5: every tool draws with a log open and with none, at both row layouts.
    #[test]
    fn every_tool_draws_with_the_tab_bar() {
        for logs in [&[][..], &[HALTECH][..]] {
            let mut app = UltraLogApp::with_logs(logs);
            let ctx = ctx_for(&mut app);
            for tool in ActiveTool::ALL {
                app.set_active_tool(tool);
                for panel in ActivePanel::ALL {
                    app.open_panel(panel);
                    frame(&mut app, &ctx, 1400.0, &[]);
                    frame(&mut app, &ctx, 760.0, &[]);
                }
            }
        }
    }

    /// C4: View → Track Map says why it cannot open, and never opens on a log with no GPS.
    #[test]
    fn the_track_map_door_gives_its_reason() {
        rust_i18n::set_locale("en");
        let app = UltraLogApp::default();
        assert_eq!(
            app.track_map_block(),
            Some(t!("tools.needs_log").to_string())
        );
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        assert_eq!(
            app.track_map_block(),
            Some(t!("track_map.needs_gps").to_string())
        );
        app.toggle_track_map();
        assert!(!app.track_map_shown());

        let mut app = crate::ui::laps::tests::app_with_circuit(2, None);
        assert_eq!(app.track_map_block(), None);
        app.tabs[0].data_panel_state.visible = false;
        app.set_active_tool(ActiveTool::Histogram);
        app.hidden_widgets.insert("track_map".to_string());
        app.toggle_track_map();
        assert!(app.track_map_shown());
        assert_eq!(app.active_tool, ActiveTool::LogViewer);
        app.toggle_track_map();
        assert!(!app.track_map_shown());
        // With one widget the panel has the widget's name
        assert_eq!(app.data_panel_title(), t!("track_map.title"));
    }

    /// B4: the sections are saved by id, the follow window is saved, and a file from before
    /// 4.2.0 opens with the defaults.
    #[test]
    fn section_states_and_the_follow_window_are_saved() {
        let old: crate::settings::UserSettings = serde_json::from_str("{}").unwrap();
        assert!(old.open_sections.is_empty());
        assert_eq!(old.view_window_seconds, 30.0);
        let settings = crate::settings::UserSettings {
            open_sections: [("settings.units".to_string(), false)].into(),
            view_window_seconds: 12.5,
            ..Default::default()
        };
        let text = serde_json::to_string(&settings).unwrap();
        let back: crate::settings::UserSettings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.open_sections, settings.open_sections);
        assert_eq!(back.follow_window(), 12.5);
        // A value outside the slider's range cannot reach the chart
        let wide = crate::settings::UserSettings {
            view_window_seconds: 9000.0,
            ..Default::default()
        };
        assert_eq!(wide.follow_window(), 120.0);
    }

    #[test]
    fn the_settings_filter_keeps_only_matching_sections() {
        use crate::ui::settings_panel::{SettingsSection, section_matches};
        rust_i18n::set_locale("en");
        let words = vec!["Temperature".to_string(), "Pressure".to_string()];
        assert!(section_matches("", "Units", &words));
        assert!(section_matches("press", "Units", &words));
        assert!(section_matches("unit", "Units", &words));
        assert!(!section_matches("grid", "Units", &words));
        // Ids are saved: these never change
        let ids: Vec<&str> = SettingsSection::ALL.iter().map(|s| s.id()).collect();
        assert_eq!(
            ids,
            [
                "settings.units",
                "settings.chart",
                "settings.appearance",
                "settings.accessibility",
                "settings.channel_names",
                "settings.logs",
                "settings.updates",
                "settings.language"
            ]
        );
        // The panel draws with a filter that matches one section and with one that matches none
        let mut app = UltraLogApp::default();
        let ctx = ctx_for(&mut app);
        app.open_panel(ActivePanel::Settings);
        for text in ["", "grid", "no such setting"] {
            app.settings_filter = text.to_string();
            frame(&mut app, &ctx, 1400.0, &[]);
        }
        assert!(app.open_sections.is_empty(), "drawing saves nothing");
    }
}

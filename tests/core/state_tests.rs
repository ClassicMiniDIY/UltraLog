//! Comprehensive tests for core state types
//!
//! Tests cover:
//! - LoadedFile initialization and channel data detection
//! - Tab state management
//! - ToastType colors
//! - Constants and palettes
//! - ActiveTool enum

use std::path::PathBuf;
use ultralog::analysis::scatter::ZStat;
use ultralog::parsers::Channel;
use ultralog::parsers::haltech::{ChannelType, HaltechChannel};
use ultralog::parsers::types::{ColumnStore, EcuType, Log, Value};
use ultralog::state::{
    ActiveTool, CacheKey, HistogramConfig, HistogramGridSize, HistogramMode, HistogramState,
    LoadResult, LoadedFile, LoadingState, MAX_CHANNELS, MAX_CHART_POINTS, SUPPORTED_EXTENSIONS,
    ScatterPlotConfig, ScatterPlotState, ScatterZ, SelectedChannel, SelectedHeatmapPoint,
    SelectedHistogramCell, Tab, ToastType, next_color_index,
};
use ultralog::ui::theme::tokens as ultralog_theme;

// ============================================
// Constant Tests
// ============================================

// These assert intentional bounds on compile-time constants; clippy flags them
// as constant-valued, but they are guardrails against future edits to state.rs.
#[allow(clippy::assertions_on_constants)]
#[test]
fn test_max_channels_reasonable() {
    assert!(MAX_CHANNELS >= 1, "Should allow at least 1 channel");
    assert!(MAX_CHANNELS <= 20, "Should not allow too many channels");
    assert_eq!(MAX_CHANNELS, 10, "Expected 10 max channels");
}

#[allow(clippy::assertions_on_constants)]
#[test]
fn test_max_chart_points_reasonable() {
    assert!(
        MAX_CHART_POINTS >= 100,
        "Should have minimum points for visualization"
    );
    assert!(MAX_CHART_POINTS <= 10000, "Should not have too many points");
    assert_eq!(MAX_CHART_POINTS, 2000, "Expected 2000 max chart points");
}

#[test]
fn test_supported_extensions_not_empty() {
    assert!(
        !SUPPORTED_EXTENSIONS.is_empty(),
        "Should have supported extensions"
    );
}

#[test]
fn test_supported_extensions_contains_common() {
    assert!(SUPPORTED_EXTENSIONS.contains(&"csv"), "Should support CSV");
    assert!(SUPPORTED_EXTENSIONS.contains(&"mlg"), "Should support MLG");
    assert!(SUPPORTED_EXTENSIONS.contains(&"xrk"), "Should support XRK");
    assert!(SUPPORTED_EXTENSIONS.contains(&"llg"), "Should support LLG");
}

// ============================================
// Color Palette Tests
// ============================================

fn channel_with_color(color_index: usize) -> SelectedChannel {
    SelectedChannel {
        file_index: 0,
        channel_index: color_index,
        channel: Channel::Haltech(HaltechChannel {
            name: format!("ch{color_index}"),
            id: String::new(),
            r#type: ChannelType::Raw,
            display_min: None,
            display_max: None,
        }),
        color_index,
    }
}

#[test]
fn test_next_color_index_fills_the_lowest_gap() {
    let selected: Vec<_> = [0, 1, 3].into_iter().map(channel_with_color).collect();
    assert_eq!(next_color_index(&selected), 2);
}

#[test]
fn test_next_color_index_continues_past_the_palette() {
    // Stacked mode allows 60 channels; slots keep counting so the theme can repeat colours
    // with a dashed or dotted stroke instead of reusing slot 0.
    let selected: Vec<_> = (0..12).map(channel_with_color).collect();
    assert_eq!(next_color_index(&selected), 12);
    assert_eq!(next_color_index(&[]), 0);
}

// ============================================
// ToastType Tests
// ============================================

#[test]
fn test_toast_type_default() {
    let toast = ToastType::default();
    assert!(matches!(toast, ToastType::Info));
}

const TOAST_TYPES: [ToastType; 4] = [
    ToastType::Info,
    ToastType::Success,
    ToastType::Warning,
    ToastType::Error,
];

fn relative_luminance(c: eframe::egui::Color32) -> f32 {
    let lin = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn contrast(a: eframe::egui::Color32, b: eframe::egui::Color32) -> f32 {
    let (x, y) = (relative_luminance(a), relative_luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn test_toast_type_colors_are_distinct_in_every_app_theme() {
    for t in [
        ultralog_theme::NIGHT,
        ultralog_theme::CVD,
        ultralog_theme::HC,
    ] {
        for (i, a) in TOAST_TYPES.iter().enumerate() {
            for b in &TOAST_TYPES[i + 1..] {
                assert_ne!(a.accent(&t), b.accent(&t));
                assert_ne!(a.fill(&t), b.fill(&t));
            }
        }
    }
}

#[test]
fn test_toast_text_is_readable_on_its_fill() {
    for t in [
        ultralog_theme::NIGHT,
        ultralog_theme::CVD,
        ultralog_theme::HC,
    ] {
        for toast in TOAST_TYPES {
            let ratio = contrast(t.ink, toast.fill(&t));
            assert!(ratio >= 4.5, "{toast:?}: {ratio:.2}");
        }
    }
}

#[test]
fn test_toast_type_copy() {
    let toast1 = ToastType::Success;
    let toast2 = toast1;
    assert!(matches!(toast2, ToastType::Success));
}

// ============================================
// ActiveTool Tests
// ============================================

#[test]
fn test_active_tool_default() {
    let tool = ActiveTool::default();
    assert!(matches!(tool, ActiveTool::LogViewer));
}

#[test]
fn test_active_tool_names() {
    assert_eq!(ActiveTool::LogViewer.name(), "Log Viewer");
    assert_eq!(ActiveTool::ScatterPlot.name(), "Scatter Plots");
    assert_eq!(ActiveTool::Histogram.name(), "Histogram");
    assert_eq!(ActiveTool::LambdaDelay.name(), "Lambda Delay");
    assert_eq!(ActiveTool::AccelEnrich.name(), "Accel Enrichment");
    assert_eq!(ActiveTool::FuelCorrection.name(), "Fuel Correction");
    assert_eq!(ActiveTool::Pulls.name(), "Pulls");
    assert_eq!(ActiveTool::Health.name(), "Health");
    assert_eq!(ActiveTool::KnockMap.name(), "Knock Map");
}

#[test]
fn test_active_tool_all_is_shortcut_order() {
    // Cmd+1..9 index into this array; the existing tools must not move.
    assert_eq!(ActiveTool::ALL.len(), 9);
    assert!(ActiveTool::ALL[0] == ActiveTool::LogViewer);
    assert!(ActiveTool::ALL[1] == ActiveTool::ScatterPlot);
    assert!(ActiveTool::ALL[2] == ActiveTool::Histogram);
    assert!(ActiveTool::ALL[3] == ActiveTool::LambdaDelay);
    assert!(ActiveTool::ALL[4] == ActiveTool::AccelEnrich);
    assert!(ActiveTool::ALL[5] == ActiveTool::FuelCorrection);
    assert!(ActiveTool::ALL[6] == ActiveTool::Pulls);
    assert!(ActiveTool::ALL[7] == ActiveTool::Health);
    assert!(ActiveTool::ALL[8] == ActiveTool::KnockMap);
}

#[test]
fn test_active_tool_generator_kind_round_trips() {
    use ultralog::analysis::tables::GeneratorKind;
    for tool in ActiveTool::ALL {
        match tool.generator_kind() {
            Some(kind) => assert!(ActiveTool::for_generator(kind) == tool),
            None => assert!(matches!(
                tool,
                ActiveTool::LogViewer
                    | ActiveTool::ScatterPlot
                    | ActiveTool::Histogram
                    | ActiveTool::Pulls
                    | ActiveTool::Health
            )),
        }
    }
    assert!(ActiveTool::LambdaDelay.generator_kind() == Some(GeneratorKind::LambdaDelay));
    assert!(ActiveTool::AccelEnrich.generator_kind() == Some(GeneratorKind::AccelEnrich));
}

#[test]
fn test_active_tool_equality() {
    // Use pattern matching since ActiveTool doesn't implement Debug
    assert!(ActiveTool::LogViewer == ActiveTool::LogViewer);
    assert!(ActiveTool::ScatterPlot == ActiveTool::ScatterPlot);
    assert!(ActiveTool::Histogram == ActiveTool::Histogram);
    assert!(ActiveTool::LogViewer != ActiveTool::ScatterPlot);
    assert!(ActiveTool::LogViewer != ActiveTool::Histogram);
    assert!(ActiveTool::ScatterPlot != ActiveTool::Histogram);
}

#[test]
fn test_active_tool_copy() {
    let tool1 = ActiveTool::ScatterPlot;
    let tool2 = tool1;
    assert!(tool1 == tool2);
}

// ============================================
// CacheKey Tests
// ============================================

#[test]
fn test_cache_key_equality() {
    let key1 = CacheKey {
        file_index: 0,
        channel_index: 1,
        plot_area_id: 0,
    };
    let key2 = CacheKey {
        file_index: 0,
        channel_index: 1,
        plot_area_id: 0,
    };
    let key3 = CacheKey {
        file_index: 0,
        channel_index: 2,
        plot_area_id: 0,
    };

    // Use direct comparison since CacheKey doesn't implement Debug
    assert!(key1 == key2);
    assert!(key1 != key3);
}

#[test]
fn test_cache_key_hash() {
    use std::collections::HashSet;

    let mut set = HashSet::new();
    let key1 = CacheKey {
        file_index: 0,
        channel_index: 1,
        plot_area_id: 0,
    };
    let key2 = CacheKey {
        file_index: 0,
        channel_index: 2,
        plot_area_id: 0,
    };

    set.insert(key1.clone());
    set.insert(key2);

    assert_eq!(set.len(), 2);
    assert!(set.contains(&key1));
}

#[test]
fn test_cache_key_clone() {
    let key1 = CacheKey {
        file_index: 5,
        channel_index: 10,
        plot_area_id: 0,
    };
    let key2 = key1.clone();

    assert!(key1 == key2);
}

// ============================================
// LoadingState Tests
// ============================================

#[test]
fn test_loading_state_idle() {
    let state = LoadingState::Idle;
    assert!(matches!(state, LoadingState::Idle));
}

#[test]
fn test_loading_state_loading() {
    let state = LoadingState::Loading("test.csv".to_string());
    if let LoadingState::Loading(name) = state {
        assert_eq!(name, "test.csv");
    } else {
        panic!("Expected Loading state");
    }
}

// ============================================
// LoadResult Tests
// ============================================

#[test]
fn test_load_result_error() {
    let result = LoadResult::Error("File not found".to_string());
    if let LoadResult::Error(msg) = result {
        assert_eq!(msg, "File not found");
    } else {
        panic!("Expected Error result");
    }
}

// ============================================
// ScatterPlotConfig Tests
// ============================================

#[test]
fn test_scatter_plot_config_default() {
    let config = ScatterPlotConfig::default();

    assert!(config.file_index.is_none());
    assert!(config.x_channel.is_none());
    assert!(config.y_channel.is_none());
    assert_eq!(config.z, ScatterZ::Hits);
    assert!(config.z_range.is_none());
    assert!(config.selected_point.is_none());
}

#[test]
fn test_scatter_plot_config_with_values() {
    let config = ScatterPlotConfig {
        file_index: Some(0),
        x_channel: Some(1),
        y_channel: Some(2),
        z: ScatterZ::Channel {
            index: 3,
            stat: ZStat::Max,
        },
        ..Default::default()
    };

    assert_eq!(config.file_index, Some(0));
    assert_eq!(config.x_channel, Some(1));
    assert_eq!(config.y_channel, Some(2));
    assert_eq!(config.z.channel(), Some(3));
}

#[test]
fn test_scatter_plot_config_remap_after_channel_removed() {
    let mut config = ScatterPlotConfig {
        x_channel: Some(1),
        y_channel: Some(6),
        z: ScatterZ::Channel {
            index: 5,
            stat: ZStat::Min,
        },
        z_range: Some((10.0, 16.0)),
        selected_point: Some(SelectedHeatmapPoint::default()),
        ..Default::default()
    };

    // Removing channel 4 shifts the later selections down one.
    config.remap_after_channel_removed(4);
    assert_eq!(config.x_channel, Some(1));
    assert_eq!(config.y_channel, Some(5));
    assert_eq!(
        config.z,
        ScatterZ::Channel {
            index: 4,
            stat: ZStat::Min
        }
    );
    assert_eq!(config.z_range, Some((10.0, 16.0)));
    assert!(config.selected_point.is_none());

    // Removing the Z channel itself falls back to hit count and drops its range.
    config.remap_after_channel_removed(4);
    assert_eq!(config.z, ScatterZ::Hits);
    assert!(config.z_range.is_none());
    assert_eq!(config.y_channel, Some(4));
}

// ============================================
// ScatterPlotState Tests
// ============================================

#[test]
fn test_scatter_plot_state_default() {
    let state = ScatterPlotState::default();

    assert!(state.left.file_index.is_none());
    assert!(state.right.file_index.is_none());
}

#[test]
fn test_scatter_plot_state_clone() {
    let mut state = ScatterPlotState::default();
    state.left.x_channel = Some(5);
    state.right.y_channel = Some(10);

    let cloned = state.clone();

    assert_eq!(cloned.left.x_channel, Some(5));
    assert_eq!(cloned.right.y_channel, Some(10));
}

// ============================================
// SelectedHeatmapPoint Tests
// ============================================

#[test]
fn test_selected_heatmap_point_default() {
    let point = SelectedHeatmapPoint::default();

    assert_eq!(point.x_value, 0.0);
    assert_eq!(point.y_value, 0.0);
    assert_eq!(point.hits, 0);
}

#[test]
fn test_selected_heatmap_point_clone() {
    let point = SelectedHeatmapPoint {
        x_value: 1.5,
        y_value: 2.5,
        hits: 100,
        z: Some((14.7, 3)),
        x_cell: (1.0, 2.0),
        y_cell: (2.0, 3.0),
        last_cell: (false, false),
        first_cell: (false, false),
    };

    let cloned = point.clone();

    assert_eq!(cloned.x_value, 1.5);
    assert_eq!(cloned.y_value, 2.5);
    assert_eq!(cloned.hits, 100);
    assert_eq!(cloned.z, Some((14.7, 3)));
}

// ============================================
// Tab Tests
// ============================================

#[test]
fn test_tab_new() {
    let tab = Tab::new(0, "test.csv".to_string());

    assert_eq!(tab.file_index, 0);
    assert_eq!(tab.name, "test.csv");
    assert!(tab.selected_channels.is_empty());
    assert!(tab.channel_search.is_empty());
    assert!(tab.cursor_time.is_none());
    assert!(tab.cursor_record.is_none());
    assert!(!tab.chart_interacted);
    assert!(tab.time_range.is_none());
    assert!(tab.jump_to_time.is_none());
}

#[test]
fn test_tab_scatter_plot_initialization() {
    let tab = Tab::new(5, "test.csv".to_string());

    // Scatter plot state should be initialized with this tab's file index
    assert_eq!(tab.scatter_plot_state.left.file_index, Some(5));
    assert_eq!(tab.scatter_plot_state.right.file_index, Some(5));
}

#[test]
fn test_tab_clone() {
    let mut tab = Tab::new(0, "test.csv".to_string());
    tab.cursor_time = Some(10.5);
    tab.chart_interacted = true;

    let cloned = tab.clone();

    assert_eq!(cloned.file_index, 0);
    assert_eq!(cloned.cursor_time, Some(10.5));
    assert!(cloned.chart_interacted);
}

// ============================================
// SelectedChannel Tests
// ============================================

#[test]
fn test_selected_channel_clone() {
    let channel = Channel::Haltech(HaltechChannel {
        name: "Engine Speed".to_string(),
        id: "0".to_string(),
        r#type: ChannelType::EngineSpeed,
        display_min: Some(0.0),
        display_max: Some(10000.0),
    });

    let selected = SelectedChannel {
        file_index: 0,
        channel_index: 1,
        channel: channel.clone(),
        color_index: 2,
    };

    let cloned = selected.clone();

    assert_eq!(cloned.file_index, 0);
    assert_eq!(cloned.channel_index, 1);
    assert_eq!(cloned.color_index, 2);
}

// ============================================
// LoadedFile Tests
// ============================================

fn create_test_log() -> Log {
    Log {
        meta: ultralog::parsers::types::Meta::Empty,
        channels: vec![
            Channel::Haltech(HaltechChannel {
                name: "Engine Speed".to_string(),
                id: "0".to_string(),
                r#type: ChannelType::EngineSpeed,
                display_min: Some(0.0),
                display_max: Some(10000.0),
            }),
            Channel::Haltech(HaltechChannel {
                name: "TPS".to_string(),
                id: "1".to_string(),
                r#type: ChannelType::Percentage,
                display_min: Some(0.0),
                display_max: Some(100.0),
            }),
        ],
        times: vec![0.0, 0.1, 0.2],
        columns: ColumnStore::from(vec![
            vec![Value::Float(5000.0), Value::Float(50.0)],
            vec![Value::Float(5100.0), Value::Float(0.0)],
            vec![Value::Float(0.0), Value::Float(0.0)],
        ]),
    }
}

#[test]
fn test_loaded_file_new() {
    let log = create_test_log();
    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    assert_eq!(file.path, PathBuf::from("/test/path.csv"));
    assert_eq!(file.name, "path.csv");
    assert!(matches!(file.ecu_type, EcuType::Haltech));
    assert_eq!(file.log.channels.len(), 2);
}

#[test]
fn test_loaded_file_channels_with_data() {
    let log = create_test_log();
    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    // First channel has non-zero values (5000, 5100)
    assert!(file.channels_with_data[0]);

    // Second channel has some non-zero values (50.0 in first row)
    assert!(file.channels_with_data[1]);
}

#[test]
fn test_loaded_file_channel_has_data() {
    let log = create_test_log();
    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    assert!(file.channel_has_data(0));
    assert!(file.channel_has_data(1));

    // Out of bounds
    assert!(!file.channel_has_data(999));
}

#[test]
fn test_loaded_file_all_zero_channel() {
    let log = Log {
        meta: ultralog::parsers::types::Meta::Empty,
        channels: vec![Channel::Haltech(HaltechChannel {
            name: "Zero Channel".to_string(),
            id: "0".to_string(),
            r#type: ChannelType::Raw,
            display_min: Some(0.0),
            display_max: Some(100.0),
        })],
        times: vec![0.0, 0.1, 0.2],
        columns: ColumnStore::from(vec![
            vec![Value::Float(0.0)],
            vec![Value::Float(0.0)],
            vec![Value::Float(0.0)],
        ]),
    };

    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    // All-zero channel should be marked as having no data
    assert!(!file.channel_has_data(0));
}

#[test]
fn test_loaded_file_near_zero_channel() {
    // Values very close to zero should be considered as no data
    let log = Log {
        meta: ultralog::parsers::types::Meta::Empty,
        channels: vec![Channel::Haltech(HaltechChannel {
            name: "Near Zero".to_string(),
            id: "0".to_string(),
            r#type: ChannelType::Raw,
            display_min: Some(0.0),
            display_max: Some(100.0),
        })],
        times: vec![0.0, 0.1],
        columns: ColumnStore::from(vec![
            vec![Value::Float(0.00001)], // Below threshold
            vec![Value::Float(0.00002)], // Below threshold
        ]),
    };

    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    // Values below 0.0001 threshold should be considered as no data
    assert!(!file.channel_has_data(0));
}

#[test]
fn test_loaded_file_clone() {
    let log = create_test_log();
    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    let cloned = file.clone();

    assert_eq!(cloned.path, file.path);
    assert_eq!(cloned.name, file.name);
    assert_eq!(cloned.channels_with_data, file.channels_with_data);
}

#[test]
fn test_loaded_file_get_channel_column_returns_data() {
    let log = create_test_log();
    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    // Channel 0: Engine Speed values 5000, 5100, 0
    let col0 = file.get_channel_column(0).expect("channel 0 column");
    assert_eq!(col0, &[5000.0, 5100.0, 0.0]);

    // Channel 1: TPS values 50, 0, 0
    let col1 = file.get_channel_column(1).expect("channel 1 column");
    assert_eq!(col1, &[50.0, 0.0, 0.0]);
}

#[test]
fn test_loaded_file_get_channel_column_out_of_bounds() {
    let log = create_test_log();
    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    assert!(file.get_channel_column(999).is_none());
}

#[test]
fn test_loaded_file_get_channel_column_idempotent() {
    // Second call should return the same lazily-built columns and produce
    // identical slices — exercises the OnceLock memoization path.
    let log = create_test_log();
    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    let first = file.get_channel_column(0).unwrap().to_vec();
    let second = file.get_channel_column(0).unwrap().to_vec();
    assert_eq!(first, second);
}

#[test]
fn test_loaded_file_get_channel_column_empty_log() {
    let log = Log {
        meta: ultralog::parsers::types::Meta::Empty,
        channels: vec![],
        times: vec![],
        columns: ColumnStore::from(vec![]),
    };
    let file = LoadedFile::new(
        PathBuf::from("/test/path.csv"),
        "path.csv".to_string(),
        EcuType::Haltech,
        log,
    );

    assert!(file.get_channel_column(0).is_none());
}

// ============================================
// HistogramMode Tests
// ============================================

#[test]
fn test_histogram_mode_default() {
    let mode = HistogramMode::default();
    assert!(matches!(mode, HistogramMode::AverageZ));
}

#[test]
fn test_histogram_mode_variants() {
    let average_z = HistogramMode::AverageZ;
    let hit_count = HistogramMode::HitCount;

    assert!(matches!(average_z, HistogramMode::AverageZ));
    assert!(matches!(hit_count, HistogramMode::HitCount));
}

#[test]
fn test_histogram_mode_equality() {
    assert!(HistogramMode::AverageZ == HistogramMode::AverageZ);
    assert!(HistogramMode::HitCount == HistogramMode::HitCount);
    assert!(HistogramMode::AverageZ != HistogramMode::HitCount);
}

#[test]
fn test_histogram_mode_copy() {
    let mode1 = HistogramMode::HitCount;
    let mode2 = mode1;
    assert!(mode1 == mode2);
}

// ============================================
// HistogramGridSize Tests
// ============================================

#[test]
fn test_histogram_grid_size_default() {
    let size = HistogramGridSize::default();
    // Default should be 32x32
    assert!(matches!(size, HistogramGridSize::Size32));
}

#[test]
fn test_histogram_grid_size_values() {
    assert_eq!(HistogramGridSize::Size16.size(), 16);
    assert_eq!(HistogramGridSize::Size32.size(), 32);
    assert_eq!(HistogramGridSize::Size64.size(), 64);
}

#[test]
fn test_histogram_grid_size_names() {
    assert_eq!(HistogramGridSize::Size16.name(), "16x16");
    assert_eq!(HistogramGridSize::Size32.name(), "32x32");
    assert_eq!(HistogramGridSize::Size64.name(), "64x64");
}

#[test]
fn test_histogram_grid_size_equality() {
    assert!(HistogramGridSize::Size16 == HistogramGridSize::Size16);
    assert!(HistogramGridSize::Size32 == HistogramGridSize::Size32);
    assert!(HistogramGridSize::Size64 == HistogramGridSize::Size64);
    assert!(HistogramGridSize::Size16 != HistogramGridSize::Size32);
    assert!(HistogramGridSize::Size32 != HistogramGridSize::Size64);
}

#[test]
fn test_histogram_grid_size_copy() {
    let size1 = HistogramGridSize::Size64;
    let size2 = size1;
    assert!(size1 == size2);
}

// ============================================
// SelectedHistogramCell Tests
// ============================================

#[test]
fn test_selected_histogram_cell_default() {
    let cell = SelectedHistogramCell::default();

    assert_eq!(cell.x_bin, 0);
    assert_eq!(cell.y_bin, 0);
    assert_eq!(cell.x_range, (0.0, 0.0));
    assert_eq!(cell.y_range, (0.0, 0.0));
    assert_eq!(cell.hit_count, 0);
    assert_eq!(cell.cell_weight, 0.0);
    assert_eq!(cell.variance, 0.0);
    assert_eq!(cell.std_dev, 0.0);
    assert_eq!(cell.minimum, 0.0);
    assert_eq!(cell.mean, 0.0);
    assert_eq!(cell.maximum, 0.0);
}

#[test]
fn test_selected_histogram_cell_with_values() {
    let cell = SelectedHistogramCell {
        x_bin: 5,
        y_bin: 10,
        x_range: (100.0, 200.0),
        y_range: (50.0, 75.0),
        hit_count: 42,
        cell_weight: 1234.56,
        variance: 12.5,
        std_dev: 3.54,
        minimum: 10.0,
        mean: 29.4,
        maximum: 50.0,
    };

    assert_eq!(cell.x_bin, 5);
    assert_eq!(cell.y_bin, 10);
    assert_eq!(cell.x_range, (100.0, 200.0));
    assert_eq!(cell.y_range, (50.0, 75.0));
    assert_eq!(cell.hit_count, 42);
    assert_eq!(cell.cell_weight, 1234.56);
    assert_eq!(cell.variance, 12.5);
    assert_eq!(cell.std_dev, 3.54);
    assert_eq!(cell.minimum, 10.0);
    assert_eq!(cell.mean, 29.4);
    assert_eq!(cell.maximum, 50.0);
}

#[test]
fn test_selected_histogram_cell_clone() {
    let cell = SelectedHistogramCell {
        x_bin: 3,
        y_bin: 7,
        x_range: (0.0, 100.0),
        y_range: (0.0, 50.0),
        hit_count: 100,
        cell_weight: 500.0,
        variance: 25.0,
        std_dev: 5.0,
        minimum: 5.0,
        mean: 25.0,
        maximum: 45.0,
    };

    let cloned = cell.clone();

    assert_eq!(cloned.x_bin, cell.x_bin);
    assert_eq!(cloned.y_bin, cell.y_bin);
    assert_eq!(cloned.x_range, cell.x_range);
    assert_eq!(cloned.y_range, cell.y_range);
    assert_eq!(cloned.hit_count, cell.hit_count);
    assert_eq!(cloned.cell_weight, cell.cell_weight);
    assert_eq!(cloned.variance, cell.variance);
    assert_eq!(cloned.std_dev, cell.std_dev);
    assert_eq!(cloned.minimum, cell.minimum);
    assert_eq!(cloned.mean, cell.mean);
    assert_eq!(cloned.maximum, cell.maximum);
}

// ============================================
// HistogramConfig Tests
// ============================================

#[test]
fn test_histogram_config_default() {
    let config = HistogramConfig::default();

    assert!(config.x_channel.is_none());
    assert!(config.y_channel.is_none());
    assert!(config.z_channel.is_none());
    assert!(matches!(config.mode, HistogramMode::AverageZ));
    assert!(matches!(config.grid_size, HistogramGridSize::Size32));
    assert!(config.selected_cell.is_none());
}

#[test]
fn test_histogram_config_with_values() {
    let config = HistogramConfig {
        x_channel: Some(0),
        y_channel: Some(1),
        z_channel: Some(2),
        mode: HistogramMode::HitCount,
        grid_size: HistogramGridSize::Size64,
        selected_cell: Some(SelectedHistogramCell::default()),
        ..Default::default()
    };

    assert_eq!(config.x_channel, Some(0));
    assert_eq!(config.y_channel, Some(1));
    assert_eq!(config.z_channel, Some(2));
    assert!(matches!(config.mode, HistogramMode::HitCount));
    assert!(matches!(config.grid_size, HistogramGridSize::Size64));
    assert!(config.selected_cell.is_some());
}

#[test]
fn test_histogram_config_clone() {
    let config = HistogramConfig {
        x_channel: Some(5),
        y_channel: Some(10),
        mode: HistogramMode::HitCount,
        ..Default::default()
    };

    let cloned = config.clone();

    assert_eq!(cloned.x_channel, Some(5));
    assert_eq!(cloned.y_channel, Some(10));
    assert!(matches!(cloned.mode, HistogramMode::HitCount));
}

// ============================================
// HistogramState Tests
// ============================================

#[test]
fn test_histogram_state_default() {
    let state = HistogramState::default();

    assert!(state.config.x_channel.is_none());
    assert!(state.config.y_channel.is_none());
    assert!(state.config.z_channel.is_none());
}

#[test]
fn test_histogram_state_clone() {
    let mut state = HistogramState::default();
    state.config.x_channel = Some(1);
    state.config.y_channel = Some(2);
    state.config.z_channel = Some(3);
    state.config.mode = HistogramMode::HitCount;
    state.config.grid_size = HistogramGridSize::Size16;

    let cloned = state.clone();

    assert_eq!(cloned.config.x_channel, Some(1));
    assert_eq!(cloned.config.y_channel, Some(2));
    assert_eq!(cloned.config.z_channel, Some(3));
    assert!(matches!(cloned.config.mode, HistogramMode::HitCount));
    assert!(matches!(cloned.config.grid_size, HistogramGridSize::Size16));
}

// ============================================
// Tab Histogram State Tests
// ============================================

#[test]
fn test_tab_histogram_state_initialization() {
    let tab = Tab::new(0, "test.csv".to_string());

    // Histogram state should be initialized with defaults
    assert!(tab.histogram_state.config.x_channel.is_none());
    assert!(tab.histogram_state.config.y_channel.is_none());
    assert!(tab.histogram_state.config.z_channel.is_none());
    assert!(matches!(
        tab.histogram_state.config.mode,
        HistogramMode::AverageZ
    ));
    assert!(matches!(
        tab.histogram_state.config.grid_size,
        HistogramGridSize::Size32
    ));
    assert!(tab.histogram_state.config.selected_cell.is_none());
}

#[test]
fn test_tab_histogram_state_persists_across_clone() {
    let mut tab = Tab::new(0, "test.csv".to_string());
    tab.histogram_state.config.x_channel = Some(5);
    tab.histogram_state.config.y_channel = Some(10);
    tab.histogram_state.config.z_channel = Some(15);
    tab.histogram_state.config.mode = HistogramMode::HitCount;
    tab.histogram_state.config.grid_size = HistogramGridSize::Size64;

    let cloned = tab.clone();

    assert_eq!(cloned.histogram_state.config.x_channel, Some(5));
    assert_eq!(cloned.histogram_state.config.y_channel, Some(10));
    assert_eq!(cloned.histogram_state.config.z_channel, Some(15));
    assert!(matches!(
        cloned.histogram_state.config.mode,
        HistogramMode::HitCount
    ));
    assert!(matches!(
        cloned.histogram_state.config.grid_size,
        HistogramGridSize::Size64
    ));
}

#[test]
fn test_tab_histogram_selected_cell_persists() {
    let mut tab = Tab::new(0, "test.csv".to_string());

    let selected = SelectedHistogramCell {
        x_bin: 8,
        y_bin: 12,
        x_range: (0.0, 500.0),
        y_range: (0.0, 100.0),
        hit_count: 50,
        cell_weight: 250.0,
        variance: 10.0,
        std_dev: 3.16,
        minimum: 2.0,
        mean: 5.0,
        maximum: 10.0,
    };

    tab.histogram_state.config.selected_cell = Some(selected);

    let cloned = tab.clone();

    assert!(cloned.histogram_state.config.selected_cell.is_some());
    let cloned_cell = cloned.histogram_state.config.selected_cell.unwrap();
    assert_eq!(cloned_cell.x_bin, 8);
    assert_eq!(cloned_cell.y_bin, 12);
    assert_eq!(cloned_cell.hit_count, 50);
}

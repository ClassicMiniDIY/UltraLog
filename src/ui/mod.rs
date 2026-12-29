//! UI rendering modules for the UltraLog application.
//!
//! This module organizes the various UI components into logical submodules:
//!
//! ## New Activity Bar Architecture
//! - `activity_bar` - VS Code-style vertical icon strip for panel navigation
//! - `side_panel` - Container that routes to the appropriate panel
//! - `files_panel` - File management, loading, and file list
//! - `channels_panel` - Channel selection (works in all modes)
//! - `tools_panel` - Analysis tools, computed channels, export
//! - `settings_panel` - Consolidated settings (display, units, normalization, updates)
//!
//! ## Core UI Components
//! - `channels` - Legacy channel selection (being replaced by channels_panel)
//! - `chart` - Main chart rendering and legends
//! - `timeline` - Timeline scrubber and playback controls
//! - `menu` - Menu bar (File, Edit, View, Help)
//! - `toast` - Toast notification system
//! - `export` - Chart export functionality (PNG, PDF)
//! - `normalization_editor` - Field normalization customization window
//! - `tool_switcher` - Tool mode selection (Log Viewer, Scatter Plot, Histogram)
//! - `scatter_plot` - Scatter plot visualization view
//! - `histogram` - Histogram visualization view
//! - `tab_bar` - Chrome-style tabs for managing multiple log files
//! - `update_dialog` - Auto-update dialog window
//! - `analysis_panel` - Signal analysis tools window
//! - `computed_channels_manager` - Computed channels library manager
//! - `formula_editor` - Formula creation and editing

// New activity bar architecture
pub mod about_window;
pub mod activity_bar;
pub mod clipboard;
pub mod components;
pub mod data_panel;
pub mod files_panel;
pub mod fonts;
pub mod settings_panel;
pub mod shortcuts;
pub mod side_panel;
pub mod tool_properties_panel;
pub mod tools_panel;
pub mod widgets;

// Core UI components
pub mod analysis_panel;
pub mod channel_list;
pub mod channels;
pub mod chart;
pub mod computed_channels_manager;
pub mod empty_state;
pub mod export;
pub mod export_dialog;
pub mod export_sheet;
pub mod expression_filter;
pub mod find;
pub mod formula_editor;
pub mod formula_syntax;
pub mod health;
pub mod heatmap;
pub mod histogram;
pub mod lap_overlay;
pub mod laps;
pub mod markers;
pub mod menu;
pub mod normalization_editor;
pub mod plot_style;
pub mod pulls;
pub mod range_stats;
pub mod review;
pub mod scatter_plot;
pub mod spectrum;
pub mod starter_views;
pub mod tab_bar;
pub mod table_block;
pub mod table_export;
pub mod table_generator;
pub mod theme;
pub mod timeline;
pub mod toast;
pub mod tool_starters;
pub mod tool_switcher;
pub mod tune;
pub mod undo;
pub mod update_dialog;
pub mod what_moved;

#[cfg(test)]
mod i18n_gate;

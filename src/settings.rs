//! User settings persistence.
//!
//! This module handles loading and saving user preferences across sessions.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::i18n::Language;
use crate::state::{FontScale, TileProviderId};
use crate::ui::export_sheet::ExportChoice;
use crate::units::UnitPreferences;

/// User settings that persist across sessions
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserSettings {
    /// Settings file version for migration support
    #[serde(default = "default_version")]
    pub version: u32,
    /// Selected language
    #[serde(default)]
    pub language: Language,
    /// When true, scroll wheel zooms chart directly instead of panning
    #[serde(default)]
    pub scroll_to_zoom: bool,
    /// When true, draw the chart background grid
    #[serde(default = "default_show_grid")]
    pub show_grid: bool,
    /// When true, the chart shows a line and a value box at the mouse pointer (issue #98).
    /// On by default, also for settings files from before it existed.
    #[serde(default = "default_hover_readout")]
    pub hover_readout: bool,
    /// The files the user opened last, newest first (File → Open recent, the empty state).
    /// Paths stay on this machine: they are never sent to analytics.
    #[serde(default)]
    pub recent_files: Vec<std::path::PathBuf>,
    /// Grid line opacity, 0..=255. Modulates the base grid color's alpha
    /// before egui_plot's distance-based fade
    #[serde(default = "default_grid_opacity")]
    pub grid_opacity: u8,
    /// Display unit selections (temperature, pressure, speed, ...)
    #[serde(default)]
    pub unit_preferences: UnitPreferences,
    /// UI font scale
    #[serde(default)]
    pub font_scale: FontScale,
    /// Use the colorblind-friendly chart palette
    #[serde(default)]
    pub color_blind_mode: bool,
    /// Ultra intensity, 0..=100: how much neon the chrome wears (0 = Stealth, the default).
    /// Never changes data colours or text contrast. The serde default comes from
    /// `theme::DEFAULT_INTENSITY`, so a settings file from before 3.0.0 opens at the same
    /// level as a new install.
    #[serde(default = "default_ultra_intensity")]
    pub ultra_intensity: u8,
    /// High contrast theme: true black grounds, AAA text, intensity effects locked off.
    #[serde(default)]
    pub high_contrast: bool,
    /// ExportDialog choices: last format, last theme per format (PDF, Paper by default), and the
    /// Log Viewer's CSV flag and range.
    #[serde(default)]
    pub export: ExportChoice,
    /// Power and torque units of the Pulls tool
    #[serde(default)]
    pub power_unit: crate::units::PowerUnit,
    /// Run the health checks on every log when it opens
    #[serde(default = "default_true")]
    pub health_auto: bool,
    /// Limits of the health checks, in °C, V, % and degrees
    #[serde(default)]
    pub health_limits: crate::analysis::health::Limits,
    /// Normalize ECU-specific channel names to standardized names
    #[serde(default = "default_true")]
    pub field_normalization: bool,
    /// Keep the chart view locked to the cursor during playback
    #[serde(default = "default_true")]
    pub cursor_tracking: bool,
    /// Check for updates on startup
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// User-defined channel-name normalization mappings (source -> display)
    #[serde(default)]
    pub custom_normalizations: HashMap<String, String>,
    /// Default tile provider for the Track Map widget. Persisted so users
    /// don't have to re-pick after every restart.
    #[serde(default)]
    pub tile_provider: TileProviderId,
    /// Soft cap for the on-disk tile cache, in MB.
    #[serde(default = "default_tile_cache_max_mb")]
    pub tile_cache_max_mb: u32,
    /// Default for `TrackMapState::tiles_enabled`: remember whether the
    /// satellite background was last shown so the next session starts the
    /// same way.
    #[serde(default)]
    pub tiles_enabled: bool,
    /// Default for `TrackMapState::tile_opacity` (0.1..=1.0).
    #[serde(default = "default_tile_opacity")]
    pub tile_opacity: f32,
    /// Default for `TrackMapState::tile_grayscale`.
    #[serde(default)]
    pub tile_grayscale: bool,
    /// Set of widget IDs the user has explicitly hidden from the data
    /// panel. The user choice wins over `is_available()`: a hidden
    /// widget stays hidden even after a file with matching data is
    /// opened. The user re-adds it via the panel header's "+" button.
    #[serde(default)]
    pub hidden_widgets: HashSet<String>,
    /// One-time hints the user has seen, by id (`lap_line_drag`). Never rename an id.
    #[serde(default)]
    pub hints_seen: Vec<String>,
    /// Side-panel sections the user opened (true) or closed (false), by section id
    /// (`components::Section`). A section that is not here follows its own default.
    #[serde(default)]
    pub open_sections: std::collections::BTreeMap<String, bool>,
    /// Seconds of log the chart shows while it follows the cursor (Settings → Chart).
    /// Until 4.2.0 it went back to 30 s on every start.
    #[serde(default = "default_view_window_seconds")]
    pub view_window_seconds: f64,
    /// What a log opened by the user shows first (Settings → Logs).
    #[serde(default)]
    pub open_with: OpenWith,
    /// Channels the user starred, by the log's own channel name. They are listed first in
    /// the Channels panel of every log that has them.
    #[serde(default)]
    pub favourite_channels: std::collections::BTreeSet<String>,
    /// Channel cards as one line (colour, name, remove). Off gives the cards of 4.1 and
    /// before, with min and max on every card.
    #[serde(default = "default_true")]
    pub compact_cards: bool,
    /// Whether the one-time "map tiles are downloaded from a third-party
    /// provider" notice has been shown. Set the first time the user
    /// enables the tile background.
    #[serde(default)]
    pub tile_privacy_notice_seen: bool,
    /// The tile providers (`TileProviderId::key`) whose notice the user confirmed. No tile is
    /// requested from a provider that is not in this list (D11). Until 4.2.0 the notice was a
    /// toast after the first requests had gone out, kept in `tile_privacy_notice_seen`; that
    /// flag is still written (true when this list is not empty) for an older build.
    #[serde(default)]
    pub tile_notice_seen: Vec<String>,
}

fn default_version() -> u32 {
    1
}

fn default_ultra_intensity() -> u8 {
    crate::ui::theme::DEFAULT_INTENSITY as u8
}

fn default_show_grid() -> bool {
    true
}

fn default_hover_readout() -> bool {
    true
}

fn default_grid_opacity() -> u8 {
    255
}

fn default_true() -> bool {
    true
}

fn default_tile_cache_max_mb() -> u32 {
    256
}

fn default_tile_opacity() -> f32 {
    1.0
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            version: 1,
            language: Language::default(),
            scroll_to_zoom: false,
            show_grid: default_show_grid(),
            hover_readout: default_hover_readout(),
            recent_files: Vec::new(),
            grid_opacity: default_grid_opacity(),
            unit_preferences: UnitPreferences::default(),
            font_scale: FontScale::default(),
            color_blind_mode: false,
            ultra_intensity: default_ultra_intensity(),
            high_contrast: false,
            export: ExportChoice::default(),
            power_unit: Default::default(),
            health_auto: default_true(),
            health_limits: Default::default(),
            field_normalization: default_true(),
            cursor_tracking: default_true(),
            auto_check_updates: default_true(),
            custom_normalizations: HashMap::new(),
            tile_provider: TileProviderId::default(),
            tile_cache_max_mb: default_tile_cache_max_mb(),
            tiles_enabled: false,
            tile_opacity: default_tile_opacity(),
            tile_grayscale: false,
            hidden_widgets: HashSet::new(),
            hints_seen: Vec::new(),
            open_sections: Default::default(),
            view_window_seconds: default_view_window_seconds(),
            open_with: OpenWith::default(),
            favourite_channels: Default::default(),
            compact_cards: default_true(),
            tile_privacy_notice_seen: false,
            tile_notice_seen: Vec::new(),
        }
    }
}

/// What a log the user opens shows first.
///
/// A value this build does not know (written by a newer one) reads as `Empty`: an unknown
/// variant would otherwise fail the whole settings file and reset every preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenWith {
    /// The Overview starter view, when the log has one.
    #[default]
    Overview,
    /// An empty chart with the starter view buttons, as before 4.2.0.
    #[serde(other)]
    Empty,
}

/// The follow window of a new install, and of a settings file from before 4.2.0.
pub fn default_view_window_seconds() -> f64 {
    30.0
}

impl UserSettings {
    /// The saved follow window, inside the slider's range (5 to 120 s).
    pub fn follow_window(&self) -> f64 {
        if self.view_window_seconds.is_finite() {
            self.view_window_seconds.clamp(5.0, 120.0)
        } else {
            default_view_window_seconds()
        }
    }

    /// The providers whose tile notice counts as confirmed. A settings file from before
    /// 4.2.0 has only the one flag: the user saw the notice for the provider they then used,
    /// so it covers the saved provider and no other.
    pub fn tile_notices(&self) -> Vec<String> {
        if self.tile_notice_seen.is_empty() && self.tile_privacy_notice_seen {
            vec![self.tile_provider.key().to_string()]
        } else {
            self.tile_notice_seen.clone()
        }
    }

    /// Get the config directory path for UltraLog
    pub fn get_config_dir() -> Option<PathBuf> {
        #[cfg(target_os = "macos")]
        {
            dirs::data_dir().map(|p| p.join("UltraLog"))
        }
        #[cfg(target_os = "windows")]
        {
            dirs::config_dir().map(|p| p.join("UltraLog"))
        }
        #[cfg(target_os = "linux")]
        {
            dirs::config_dir().map(|p| p.join("ultralog"))
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            dirs::config_dir().map(|p| p.join("ultralog"))
        }
    }

    /// Get the path to the settings JSON file
    pub fn get_settings_path() -> Option<PathBuf> {
        Self::get_config_dir().map(|p| p.join("settings.json"))
    }

    /// Load settings from disk
    pub fn load() -> Self {
        let path = match Self::get_settings_path() {
            Some(p) => p,
            None => return Self::default(),
        };

        if !path.exists() {
            return Self::default();
        }

        match std::fs::read_to_string(&path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Save settings to disk
    pub fn save(&self) -> Result<(), String> {
        let path = Self::get_settings_path()
            .ok_or_else(|| "Could not determine config directory".to_string())?;

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {}", e))?;
        }

        let content = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize settings: {}", e))?;

        std::fs::write(&path, content)
            .map_err(|e| format!("Failed to write settings file: {}", e))?;

        Ok(())
    }
}

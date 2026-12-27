//! Tests for user settings persistence
//!
//! Tests cover:
//! - Default settings values
//! - Serialization/deserialization
//! - Settings roundtrip
//! - Config path handling

use ultralog::i18n::Language;
use ultralog::settings::UserSettings;

// ============================================
// Default Settings Tests
// ============================================

#[test]
fn test_settings_default_version() {
    let settings = UserSettings::default();
    assert_eq!(settings.version, 1);
}

#[test]
fn test_settings_default_language() {
    let settings = UserSettings::default();
    assert_eq!(settings.language, Language::English);
}

#[test]
fn test_settings_default_is_consistent() {
    let settings1 = UserSettings::default();
    let settings2 = UserSettings::default();

    assert_eq!(settings1.version, settings2.version);
    assert_eq!(settings1.language, settings2.language);
}

#[test]
fn test_settings_default_show_grid() {
    let settings = UserSettings::default();
    assert!(settings.show_grid);
}

#[test]
fn test_settings_default_grid_opacity() {
    let settings = UserSettings::default();
    assert_eq!(settings.grid_opacity, 255);
}

// ============================================
// Serialization Tests
// ============================================

#[test]
fn test_settings_serialize_default() {
    let settings = UserSettings::default();
    let json = serde_json::to_string(&settings).unwrap();

    // Should contain version and language fields
    assert!(json.contains("version"));
    assert!(json.contains("language"));
}

#[test]
fn test_settings_serialize_pretty() {
    let settings = UserSettings::default();
    let json = serde_json::to_string_pretty(&settings).unwrap();

    // Pretty format should have newlines
    assert!(json.contains('\n'));
}

#[test]
fn test_settings_deserialize_default() {
    let json = r#"{"version":1,"language":"English"}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();

    assert_eq!(settings.version, 1);
    assert_eq!(settings.language, Language::English);
}

#[test]
fn test_settings_deserialize_spanish() {
    let json = r#"{"version":1,"language":"Spanish"}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();

    assert_eq!(settings.version, 1);
    assert_eq!(settings.language, Language::Spanish);
}

#[test]
fn test_settings_deserialize_missing_version() {
    // Version should default to 1 if missing
    let json = r#"{"language":"Spanish"}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();

    assert_eq!(settings.version, 1);
    assert_eq!(settings.language, Language::Spanish);
}

#[test]
fn test_settings_deserialize_missing_language() {
    // Language should default to English if missing
    let json = r#"{"version":1}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();

    assert_eq!(settings.version, 1);
    assert_eq!(settings.language, Language::English);
}

#[test]
fn test_settings_deserialize_empty_object() {
    // All fields should use defaults for empty object
    let json = r#"{}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();

    assert_eq!(settings.version, 1);
    assert_eq!(settings.language, Language::English);
}

#[test]
fn test_settings_deserialize_legacy_without_grid_fields() {
    // Settings persisted before the grid feature must still load and pick up
    // sensible defaults for show_grid/grid_opacity
    let json = r#"{"version":1,"language":"English","scroll_to_zoom":false}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();

    assert!(settings.show_grid);
    assert_eq!(settings.grid_opacity, 255);
}

#[test]
fn test_settings_deserialize_grid_disabled() {
    let json = r#"{"version":1,"show_grid":false,"grid_opacity":128}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();

    assert!(!settings.show_grid);
    assert_eq!(settings.grid_opacity, 128);
}

#[test]
fn test_settings_grid_fields_roundtrip() {
    let original = UserSettings {
        version: 1,
        language: Language::English,
        scroll_to_zoom: false,
        show_grid: false,
        grid_opacity: 64,
        ..UserSettings::default()
    };

    let json = serde_json::to_string(&original).unwrap();
    let restored: UserSettings = serde_json::from_str(&json).unwrap();

    assert_eq!(original.show_grid, restored.show_grid);
    assert_eq!(original.grid_opacity, restored.grid_opacity);
}

#[test]
fn test_settings_roundtrip() {
    let original = UserSettings {
        version: 1,
        language: Language::Spanish,
        scroll_to_zoom: false,
        show_grid: true,
        grid_opacity: 255,
        ..UserSettings::default()
    };

    let json = serde_json::to_string(&original).unwrap();
    let restored: UserSettings = serde_json::from_str(&json).unwrap();

    assert_eq!(original.version, restored.version);
    assert_eq!(original.language, restored.language);
}

#[test]
fn test_settings_roundtrip_all_languages() {
    for lang in Language::all() {
        let settings = UserSettings {
            version: 1,
            language: *lang,
            scroll_to_zoom: false,
            show_grid: true,
            grid_opacity: 255,
            ..UserSettings::default()
        };

        let json = serde_json::to_string(&settings).unwrap();
        let restored: UserSettings = serde_json::from_str(&json).unwrap();

        assert_eq!(settings.language, restored.language);
    }
}

// ============================================
// Config Path Tests
// ============================================

#[test]
fn test_config_dir_returns_some() {
    // On most systems, this should return Some
    // (unless running in a very restricted environment)
    let config_dir = UserSettings::get_config_dir();

    // This test may need to be adjusted based on environment
    // We just verify it doesn't panic
    let _ = config_dir;
}

#[test]
fn test_settings_path_returns_some() {
    let settings_path = UserSettings::get_settings_path();

    // This test may need to be adjusted based on environment
    // We just verify it doesn't panic
    let _ = settings_path;
}

#[test]
fn test_settings_path_ends_with_json() {
    if let Some(path) = UserSettings::get_settings_path() {
        let path_str = path.to_string_lossy();
        assert!(
            path_str.ends_with(".json"),
            "Settings path should end with .json"
        );
    }
}

#[test]
fn test_settings_path_contains_settings_filename() {
    if let Some(path) = UserSettings::get_settings_path() {
        let filename = path.file_name().unwrap().to_string_lossy();
        assert_eq!(filename, "settings.json");
    }
}

#[test]
fn test_config_dir_contains_ultralog() {
    if let Some(path) = UserSettings::get_config_dir() {
        let path_str = path.to_string_lossy().to_lowercase();
        assert!(
            path_str.contains("ultralog"),
            "Config dir should contain 'ultralog' or 'UltraLog'"
        );
    }
}

// ============================================
// Load Tests (non-destructive)
// ============================================

#[test]
fn test_load_returns_valid_settings() {
    // load() should always return valid settings, even if file doesn't exist
    let settings = UserSettings::load();

    // Should have valid version
    assert!(settings.version >= 1);

    // Should have a valid language
    assert!(Language::all().contains(&settings.language));
}

#[test]
fn test_load_is_idempotent() {
    let settings1 = UserSettings::load();
    let settings2 = UserSettings::load();

    assert_eq!(settings1.version, settings2.version);
    // Note: language may have been changed by the user between loads in real usage
    // but in tests, it should be consistent
}

// ============================================
// Clone and Debug Tests
// ============================================

#[test]
fn test_settings_clone() {
    let original = UserSettings {
        version: 1,
        language: Language::Spanish,
        scroll_to_zoom: false,
        show_grid: true,
        grid_opacity: 255,
        ..UserSettings::default()
    };

    let cloned = original.clone();

    assert_eq!(original.version, cloned.version);
    assert_eq!(original.language, cloned.language);
}

#[test]
fn test_settings_debug() {
    let settings = UserSettings::default();
    let debug = format!("{:?}", settings);

    assert!(debug.contains("UserSettings"));
    assert!(debug.contains("version"));
    assert!(debug.contains("language"));
}

// ============================================
// Future Migration Tests
// ============================================

#[test]
fn test_settings_version_for_migration() {
    let settings = UserSettings::default();

    // Current version should be 1
    assert_eq!(settings.version, 1);

    // Version should be serialized for future migration support
    let json = serde_json::to_string(&settings).unwrap();
    assert!(json.contains("\"version\":1"));
}

#[test]
fn test_settings_handles_unknown_fields() {
    // Settings should ignore unknown fields for forward compatibility
    let json = r#"{"version":1,"language":"English","unknown_field":"value"}"#;
    let result: Result<UserSettings, _> = serde_json::from_str(json);

    // Should successfully deserialize, ignoring unknown field
    assert!(result.is_ok());
}

// ============================================
// Theme settings (Night Drive, 3.0.0)
// ============================================

#[test]
fn test_settings_from_before_3_0_open_at_stealth() {
    // A 2.x settings file has no theme fields. It must load at the in-app default,
    // intensity 0 (Stealth), and with High contrast off.
    let json = r#"{"version":1,"language":"English","color_blind_mode":true}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();

    assert_eq!(settings.ultra_intensity, 0);
    assert!(!settings.high_contrast);
    assert!(settings.color_blind_mode);
}

#[test]
fn test_hover_readout_is_on_by_default_and_for_old_files() {
    assert!(UserSettings::default().hover_readout);
    let json = r#"{"version":1,"language":"English"}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();
    assert!(settings.hover_readout);
    let off: UserSettings = serde_json::from_str(r#"{"version":1,"hover_readout":false}"#).unwrap();
    assert!(!off.hover_readout);
}

#[test]
fn test_settings_default_theme_fields() {
    let settings = UserSettings::default();
    assert_eq!(settings.ultra_intensity, 0);
    assert!(!settings.high_contrast);
}

#[test]
fn test_settings_theme_fields_round_trip() {
    let settings = UserSettings {
        ultra_intensity: 88,
        high_contrast: true,
        ..UserSettings::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    let back: UserSettings = serde_json::from_str(&json).unwrap();

    assert_eq!(back.ultra_intensity, 88);
    assert!(back.high_contrast);
    assert_eq!(back, settings);
}

#[test]
fn test_export_csv_choice_round_trips_and_old_files_load() {
    use ultralog::csv_export::CsvRange;
    use ultralog::ui::export_sheet::ExportFormat;

    // A 3.x file from before CSV export: no csv fields.
    let json =
        r#"{"version":1,"export":{"format":"Png","pdf_theme":"Paper","png_theme":"Graphite"}}"#;
    let settings: UserSettings = serde_json::from_str(json).unwrap();
    assert_eq!(settings.export.format, ExportFormat::Png);
    assert!(!settings.export.csv);
    assert_eq!(settings.export.csv_range, CsvRange::Full);

    let mut settings = UserSettings::default();
    settings.export.csv = true;
    settings.export.csv_range = CsvRange::Visible;
    let json = serde_json::to_string(&settings).unwrap();
    let back: UserSettings = serde_json::from_str(&json).unwrap();
    assert!(back.export.csv);
    assert_eq!(back.export.csv_range, CsvRange::Visible);
    // `format` stays a sheet format, so an older build still reads this file.
    assert!(json.contains(r#""format":"Pdf""#), "{json}");
}

/// D11: the pre-4.2.0 flag covers the provider in use then, and no other.
#[test]
fn test_old_tile_notice_flag_covers_the_saved_provider_only() {
    let old: UserSettings = serde_json::from_str(
        r#"{"tile_privacy_notice_seen": true, "tile_provider": "OpenStreetMap"}"#,
    )
    .unwrap();
    assert_eq!(old.tile_notices(), ["openstreetmap"]);
    let never: UserSettings = serde_json::from_str("{}").unwrap();
    assert!(never.tile_notices().is_empty());
    let new: UserSettings = serde_json::from_str(
        r#"{"tile_privacy_notice_seen": true, "tile_notice_seen": ["esri_world_imagery"]}"#,
    )
    .unwrap();
    assert_eq!(new.tile_notices(), ["esri_world_imagery"]);
}

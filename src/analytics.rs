//! Analytics module for UltraLog using PostHog.
//!
//! This module provides anonymous usage analytics to help improve UltraLog.
//! All data is anonymous - we only track feature usage, not personal information.

use serde::Serialize;
use std::collections::HashMap;
use std::sync::{OnceLock, mpsc};
use uuid::Uuid;

/// PostHog API key for UltraLog analytics
const POSTHOG_API_KEY: &str = "phc_jrZkZhkhoHXknLz7djnuBR8s4tl9mZnR00UAWVl2GHO";

/// PostHog API endpoint
const POSTHOG_API_URL: &str = "https://us.i.posthog.com/capture/";

/// Application version for tracking
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Global distinct ID for this session
static DISTINCT_ID: OnceLock<String> = OnceLock::new();

/// Channel sender for the analytics background thread
static EVENT_SENDER: OnceLock<mpsc::Sender<AnalyticsEvent>> = OnceLock::new();

/// Event structure for PostHog API
#[derive(Serialize, Clone)]
struct AnalyticsEvent {
    api_key: &'static str,
    event: String,
    distinct_id: String,
    properties: HashMap<String, serde_json::Value>,
}

/// Get or generate the session's distinct ID
fn get_distinct_id() -> String {
    DISTINCT_ID
        .get_or_init(|| Uuid::new_v4().to_string())
        .clone()
}

/// Initialize the analytics background thread
fn get_sender() -> &'static mpsc::Sender<AnalyticsEvent> {
    EVENT_SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<AnalyticsEvent>();

        // Spawn a long-lived background thread that processes events
        std::thread::spawn(move || {
            // Process events as they arrive
            while let Ok(event) = rx.recv() {
                // Send to PostHog via HTTP POST - ignore errors
                let _ = ureq::post(POSTHOG_API_URL)
                    .header("Content-Type", "application/json")
                    .send_json(&event);
            }
        });

        tx
    })
}

/// Get the current platform as a string
fn get_platform() -> &'static str {
    #[cfg(target_os = "windows")]
    return "windows";

    #[cfg(target_os = "macos")]
    return "macos";

    #[cfg(target_os = "linux")]
    return "linux";

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    return "unknown";
}

/// Create a base event with common properties
fn create_event(event_name: &str) -> AnalyticsEvent {
    let mut properties = HashMap::new();
    properties.insert(
        "app_version".to_string(),
        serde_json::Value::String(APP_VERSION.to_string()),
    );
    properties.insert(
        "platform".to_string(),
        serde_json::Value::String(get_platform().to_string()),
    );

    AnalyticsEvent {
        api_key: POSTHOG_API_KEY,
        event: event_name.to_string(),
        distinct_id: get_distinct_id(),
        properties,
    }
}

/// Capture an event (fire and forget - errors are silently ignored)
fn capture_event(event: AnalyticsEvent) {
    // A unit test drives the real app paths (loads, channel picks, update checks): none of
    // that is a user's action, so nothing is sent
    if cfg!(test) {
        return;
    }
    // Send event to background thread for processing
    if let Some(sender) = EVENT_SENDER.get() {
        let _ = sender.send(event);
    } else {
        // Initialize on first use and send
        let _ = get_sender().send(event);
    }
}

/// Track when a channel is selected
pub fn track_channel_selected(channel_count: usize) {
    let mut event = create_event("channel_selected");

    event.properties.insert(
        "total_channels".to_string(),
        serde_json::json!(channel_count),
    );

    capture_event(event);
}

// ============================================================================
// Public Analytics Functions
// ============================================================================

/// Track application startup
pub fn track_app_started() {
    let event = create_event("app_started");
    capture_event(event);
}

/// Track when a log file is loaded
pub fn track_file_loaded(ecu_type: &str, file_size_bytes: u64) {
    let mut event = create_event("file_loaded");

    event.properties.insert(
        "ecu_type".to_string(),
        serde_json::Value::String(ecu_type.to_string()),
    );
    event.properties.insert(
        "file_size_kb".to_string(),
        serde_json::json!(file_size_bytes / 1024),
    );

    capture_event(event);
}

/// Track chart export (PNG or PDF)
pub fn track_export(format: &str) {
    let mut event = create_event("chart_exported");

    event.properties.insert(
        "format".to_string(),
        serde_json::Value::String(format.to_string()),
    );

    capture_event(event);
}

/// Track tool/view switch
pub fn track_tool_switched(tool_name: &str) {
    let mut event = create_event("tool_switched");

    event.properties.insert(
        "tool".to_string(),
        serde_json::Value::String(tool_name.to_string()),
    );

    capture_event(event);
}

/// Track playback usage
pub fn track_playback_started(speed: f64) {
    let mut event = create_event("playback_started");

    event
        .properties
        .insert("speed".to_string(), serde_json::json!(speed));

    capture_event(event);
}

/// Track update check
pub fn track_update_checked(update_available: bool) {
    let mut event = create_event("update_checked");

    event.properties.insert(
        "update_available".to_string(),
        serde_json::json!(update_available),
    );

    capture_event(event);
}

/// Track a change of the Ultra intensity slider (sent when the drag ends, not per frame)
pub fn track_ultra_intensity_changed(intensity: u8) {
    let mut event = create_event("ultra_intensity_changed");

    event
        .properties
        .insert("intensity".to_string(), serde_json::json!(intensity));

    capture_event(event);
}

/// Track toggling the High contrast theme
pub fn track_high_contrast_toggled(enabled: bool) {
    let mut event = create_event("high_contrast_toggled");

    event
        .properties
        .insert("enabled".to_string(), serde_json::json!(enabled));

    capture_event(event);
}

/// Track colorblind mode toggle
pub fn track_colorblind_mode_toggled(enabled: bool) {
    let mut event = create_event("colorblind_mode_toggled");

    event
        .properties
        .insert("enabled".to_string(), serde_json::json!(enabled));

    capture_event(event);
}

// ============================================================================
// Failed loads
// ============================================================================

/// How many leading bytes of a file that failed to load are reported.
pub const MAGIC_BYTES_LEN: usize = 8;

/// Reduce a file extension to something safe to report: lowercase ASCII
/// letters, digits, `-` and `_`, at most 12 characters. Anything else could
/// carry part of a file name, so it becomes `other`. No extension is `none`.
pub fn sanitize_extension(path: &std::path::Path) -> String {
    let Some(ext) = path.extension() else {
        return "none".to_string();
    };
    let ext = ext.to_string_lossy().to_lowercase();
    if !ext.is_empty()
        && ext.len() <= 12
        && ext
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        ext
    } else {
        "other".to_string()
    }
}

/// Hex of the leading bytes of a binary file, or a fixed word for text.
///
/// The first bytes of a text file are the start of the user's own data (a VIN
/// column, a name in a preamble), so text is reported only as `text` or
/// `utf16-text`. Binary files keep their hex: that is the format's magic number.
pub fn magic_summary(magic: &[u8]) -> String {
    if magic.is_empty() {
        return "empty".to_string();
    }
    if magic.starts_with(&[0xFF, 0xFE]) || magic.starts_with(&[0xFE, 0xFF]) {
        return "utf16-text".to_string();
    }
    let body = magic.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(magic);
    // A multi-byte character may be cut off at the end of the sample
    let valid = match std::str::from_utf8(body) {
        Ok(s) => Some(s),
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&body[..e.valid_up_to()]).ok(),
        Err(_) => None,
    };
    if let Some(text) = valid
        && text
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
    {
        return "text".to_string();
    }
    magic.iter().map(|b| format!("{b:02x}")).collect()
}

/// The properties of a `file_load_failed` event, apart from the common ones.
///
/// Only three things are sent: the sanitized extension, the first
/// [`MAGIC_BYTES_LEN`] bytes as lowercase hex for a binary file (the format's
/// magic number, so unsupported formats can be counted) or `text` for text
/// (see [`magic_summary`]), and the size in KB. Never the path,
/// the file name, the error message or any other content.
pub fn file_load_failed_properties(
    extension: &str,
    magic: &[u8],
    file_size_bytes: u64,
) -> HashMap<String, serde_json::Value> {
    let magic_hex = magic_summary(&magic[..magic.len().min(MAGIC_BYTES_LEN)]);
    let mut props = HashMap::new();
    props.insert(
        "extension".to_string(),
        serde_json::Value::String(extension.to_string()),
    );
    props.insert(
        "magic_hex".to_string(),
        serde_json::Value::String(magic_hex),
    );
    props.insert(
        "file_size_kb".to_string(),
        serde_json::json!(file_size_bytes / 1024),
    );
    props
}

/// Track a file that UltraLog could not load.
///
/// Reads only the first [`MAGIC_BYTES_LEN`] bytes of the file. Call it from the
/// loader thread, not the UI thread. See [`file_load_failed_properties`] for
/// exactly what is sent.
pub fn track_file_load_failed(path: &std::path::Path) {
    use std::io::Read;

    let mut magic = [0u8; MAGIC_BYTES_LEN];
    let read = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut magic))
        .unwrap_or(0);
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);

    let mut event = create_event("file_load_failed");
    event.properties.extend(file_load_failed_properties(
        &sanitize_extension(path),
        &magic[..read],
        size,
    ));
    capture_event(event);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn failed_load_payload_has_no_path_or_name() {
        let props = file_load_failed_properties("daq", b"EMERALD\x00extra", 2048);
        let mut keys: Vec<&str> = props.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["extension", "file_size_kb", "magic_hex"]);
        assert_eq!(props["magic_hex"], "454d4552414c4400");
        assert_eq!(props["extension"], "daq");
        assert_eq!(props["file_size_kb"], 2);
    }

    #[test]
    fn text_files_send_no_content() {
        assert_eq!(magic_summary(b"VIN,WBA3"), "text");
        assert_eq!(magic_summary(b"\xEF\xBB\xBFTime,R"), "text");
        assert_eq!(magic_summary("Zeit;Dré".as_bytes()), "text");
        assert_eq!(magic_summary(&"Zeit;Dré".as_bytes()[..7]), "text");
        assert_eq!(magic_summary(b"\xFF\xFET\x00i\x00m\x00"), "utf16-text");
        assert_eq!(magic_summary(b"HEPS\x01\x00\x00\x00"), "4845505301000000");
        assert_eq!(magic_summary(b""), "empty");
    }

    #[test]
    fn extension_is_sanitized() {
        assert_eq!(sanitize_extension(Path::new("/x/My Log.CSV")), "csv");
        assert_eq!(
            sanitize_extension(Path::new("/x/a.MaxxECU-save")),
            "maxxecu-save"
        );
        assert_eq!(sanitize_extension(Path::new("/x/noext")), "none");
        assert_eq!(sanitize_extension(Path::new("/x/a.my secret car")), "other");
        assert_eq!(
            sanitize_extension(Path::new("/x/a.averyveryverylongext")),
            "other"
        );
    }
}

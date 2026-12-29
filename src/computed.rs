//! Computed channels functionality
//!
//! This module provides the ability to create virtual channels from mathematical
//! expressions over existing log data, with time-shifting capabilities and a
//! global reusable template library.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// A template for a computed channel stored in the global library
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComputedChannelTemplate {
    /// Unique identifier (UUID)
    pub id: String,
    /// Display name for the computed channel
    pub name: String,
    /// The formula expression (e.g., "RPM * 0.5 + Boost")
    pub formula: String,
    /// Unit to display (user-specified)
    pub unit: String,
    /// Optional description for user reference
    #[serde(default)]
    pub description: String,
    /// Created timestamp (unix seconds)
    pub created_at: u64,
    /// Last modified timestamp (unix seconds)
    pub modified_at: u64,
    /// Whether this is a built-in template (vs user-created)
    #[serde(default)]
    pub is_builtin: bool,
    /// Category for grouping (e.g., "Rate", "Engine", "Anomaly", "Smoothing")
    #[serde(default)]
    pub category: String,
}

impl ComputedChannelTemplate {
    /// Create a new template with generated ID and timestamps
    pub fn new(name: String, formula: String, unit: String, description: String) -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            formula,
            unit,
            description,
            created_at: now,
            modified_at: now,
            is_builtin: false,
            category: String::new(),
        }
    }

    /// Create a built-in template with category
    pub fn builtin(
        name: &str,
        formula: &str,
        unit: &str,
        category: &str,
        description: &str,
    ) -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_string(),
            formula: formula.to_string(),
            unit: unit.to_string(),
            description: description.to_string(),
            created_at: now,
            modified_at: now,
            is_builtin: true,
            category: category.to_string(),
        }
    }

    /// Update the modified timestamp
    pub fn touch(&mut self) {
        self.modified_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
    }
}

/// Where a computed channel's values come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComputedSource {
    /// Evaluated from its formula
    #[default]
    Formula,
    /// An analysis result; the formula is a placeholder
    Analysis,
    /// A lap channel, made and re-made by the lap timing (`src/ui/laps.rs`); the formula is a
    /// placeholder
    Lap(LapChannel),
}

/// The three lap channels (lap delta design, D5). Their names are fixed (plot layouts and MCP
/// find them by name), not translated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LapChannel {
    Delta,
    Distance,
    Number,
}

impl LapChannel {
    pub const ALL: [LapChannel; 3] = [Self::Delta, Self::Distance, Self::Number];

    pub fn name(self) -> &'static str {
        match self {
            Self::Delta => "Lap delta",
            Self::Distance => "Lap distance",
            Self::Number => "Lap number",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Delta => "s",
            Self::Distance => "m",
            Self::Number => "",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Self::Delta => "_lap_delta",
            Self::Distance => "_lap_distance",
            Self::Number => "_lap_number",
        }
    }
}

/// A computed channel instantiated for a specific log file
#[derive(Clone, Debug)]
pub struct ComputedChannel {
    /// The template this channel was created from
    pub template: ComputedChannelTemplate,
    /// Resolved channel name -> index mappings for this file
    pub channel_bindings: HashMap<String, usize>,
    /// Cached computed values (computed on first access)
    pub cached_data: Option<Vec<f64>>,
    /// Any errors from binding or evaluation
    pub error: Option<String>,
    /// Where the values come from. Only `Formula` channels are ever evaluated.
    pub source: ComputedSource,
}

impl ComputedChannel {
    /// Create a new computed channel from a template
    pub fn from_template(template: ComputedChannelTemplate) -> Self {
        Self {
            template,
            channel_bindings: HashMap::new(),
            cached_data: None,
            error: None,
            source: ComputedSource::Formula,
        }
    }

    /// Get the display name
    pub fn name(&self) -> &str {
        &self.template.name
    }

    /// Get the formula
    pub fn formula(&self) -> &str {
        &self.template.formula
    }

    /// Get the unit
    pub fn unit(&self) -> &str {
        &self.template.unit
    }

    /// Check if this channel has been evaluated successfully
    pub fn is_valid(&self) -> bool {
        self.error.is_none() && self.cached_data.is_some()
    }

    /// Clear cached data (forces re-evaluation)
    pub fn invalidate_cache(&mut self) {
        self.cached_data = None;
    }
}

/// Time shift specification for channel references in formulas
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TimeShift {
    /// No time shift - use current record value
    #[default]
    None,
    /// Index offset: e.g., RPM[-1] for previous sample, RPM[+2] for 2 samples ahead
    IndexOffset(i32),
    /// Time offset in seconds: e.g., RPM@-0.1s for value 100ms ago
    TimeOffset(f64),
}

/// A reference to a channel in a formula expression
#[derive(Clone, Debug)]
pub struct ChannelReference {
    /// Channel name as written in formula
    pub name: String,
    /// Time shift type
    pub time_shift: TimeShift,
    /// The full match string from the formula (for replacement)
    pub full_match: String,
}

/// The global library of computed channel templates
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ComputedChannelLibrary {
    /// Library format version (for future migrations)
    #[serde(default)]
    pub version: u32,
    /// The stored templates
    #[serde(default)]
    pub templates: Vec<ComputedChannelTemplate>,
}

impl ComputedChannelLibrary {
    /// Current library format version
    pub const CURRENT_VERSION: u32 = 1;

    /// Create a new empty library
    pub fn new() -> Self {
        Self {
            version: Self::CURRENT_VERSION,
            templates: Vec::new(),
        }
    }

    /// Add a template to the library
    pub fn add_template(&mut self, template: ComputedChannelTemplate) {
        self.templates.push(template);
    }

    /// Remove a template by ID
    pub fn remove_template(&mut self, id: &str) -> Option<ComputedChannelTemplate> {
        if let Some(pos) = self.templates.iter().position(|t| t.id == id) {
            Some(self.templates.remove(pos))
        } else {
            None
        }
    }

    /// Find a template by ID
    pub fn find_template(&self, id: &str) -> Option<&ComputedChannelTemplate> {
        self.templates.iter().find(|t| t.id == id)
    }

    /// Find a template by ID (mutable)
    pub fn find_template_mut(&mut self, id: &str) -> Option<&mut ComputedChannelTemplate> {
        self.templates.iter_mut().find(|t| t.id == id)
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

    /// Get the path to the library JSON file
    pub fn get_library_path() -> Option<PathBuf> {
        Self::get_config_dir().map(|p| p.join("computed_channels.json"))
    }

    /// Load the library from disk, seeding with built-ins if empty
    pub fn load() -> Self {
        let path = match Self::get_library_path() {
            Some(p) => p,
            None => {
                tracing::warn!(
                    "Could not determine config directory for computed channels library"
                );
                return Self::new_with_builtins();
            }
        };

        if !path.exists() {
            tracing::info!("Computed channels library not found, seeding with built-in templates");
            let library = Self::new_with_builtins();
            // Save the seeded library
            if let Err(e) = library.save() {
                tracing::warn!("Failed to save initial library: {}", e);
            }
            return library;
        }

        match std::fs::read_to_string(&path) {
            Ok(content) => match serde_json::from_str::<Self>(&content) {
                Ok(library) => {
                    // If existing library is empty, seed with built-ins
                    if library.templates.is_empty() {
                        tracing::info!("Library empty, seeding with built-in templates");
                        let seeded = Self::new_with_builtins();
                        if let Err(e) = seeded.save() {
                            tracing::warn!("Failed to save seeded library: {}", e);
                        }
                        return seeded;
                    }
                    tracing::info!("Loaded computed channels library from {:?}", path);
                    library
                }
                Err(e) => {
                    tracing::error!("Failed to parse computed channels library: {}", e);
                    Self::new_with_builtins()
                }
            },
            Err(e) => {
                tracing::error!("Failed to read computed channels library: {}", e);
                Self::new_with_builtins()
            }
        }
    }

    /// Create a new library pre-seeded with built-in templates
    pub fn new_with_builtins() -> Self {
        Self {
            version: Self::CURRENT_VERSION,
            templates: get_builtin_templates(),
        }
    }

    /// Save the library to disk
    pub fn save(&self) -> Result<(), String> {
        // The path is the user's own library. Unit tests create and delete templates through
        // the app's real paths, so they must not write it.
        if cfg!(test) {
            return Ok(());
        }
        let path = Self::get_library_path()
            .ok_or_else(|| "Could not determine config directory".to_string())?;

        // Ensure the directory exists
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {}", e))?;
        }

        let content = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize library: {}", e))?;

        std::fs::write(&path, content)
            .map_err(|e| format!("Failed to write library file: {}", e))?;

        tracing::info!("Saved computed channels library to {:?}", path);
        Ok(())
    }
}

/// Get the default built-in templates for quick computed channels
pub fn get_builtin_templates() -> Vec<ComputedChannelTemplate> {
    vec![
        // Rate of Change templates
        ComputedChannelTemplate::builtin(
            "RPM Delta",
            "RPM - RPM[-1]",
            "RPM/sample",
            "Rate",
            "RPM change between consecutive samples",
        ),
        ComputedChannelTemplate::builtin(
            "TPS Rate",
            "(TPS - TPS@-0.1s) * 10",
            "%/s",
            "Rate",
            "Throttle position rate of change per second",
        ),
        ComputedChannelTemplate::builtin(
            "Boost Rate",
            "(MAP - MAP@-0.1s) * 10",
            "kPa/s",
            "Rate",
            "Boost/MAP pressure rate of change per second",
        ),
        // Engine Calculations
        ComputedChannelTemplate::builtin(
            "AFR Deviation",
            "(AFR - 14.7) / 14.7 * 100",
            "%",
            "Engine",
            "Percent deviation from stoichiometric AFR (14.7)",
        ),
        ComputedChannelTemplate::builtin(
            "Lambda",
            "AFR / 14.7",
            "λ",
            "Engine",
            "Lambda value calculated from AFR",
        ),
        ComputedChannelTemplate::builtin(
            "Load Estimate",
            "MAP / 101.325 * 100",
            "%",
            "Engine",
            "Engine load estimate from MAP (% of atmospheric)",
        ),
        // Smoothing
        ComputedChannelTemplate::builtin(
            "RPM Smoothed",
            "(RPM + RPM[-1] + RPM[-2]) / 3",
            "RPM",
            "Smoothing",
            "3-sample moving average of RPM",
        ),
        // Z-Score / Statistical Outlier Detection
        ComputedChannelTemplate::builtin(
            "RPM Z-Score",
            "(RPM - _mean_RPM) / _stdev_RPM",
            "σ",
            "Anomaly",
            "Z-score of RPM (values > 3 or < -3 are statistical outliers)",
        ),
        ComputedChannelTemplate::builtin(
            "AFR Z-Score",
            "(AFR - _mean_AFR) / _stdev_AFR",
            "σ",
            "Anomaly",
            "Z-score of AFR (values > 3 or < -3 are statistical outliers)",
        ),
        ComputedChannelTemplate::builtin(
            "MAP Z-Score",
            "(MAP - _mean_MAP) / _stdev_MAP",
            "σ",
            "Anomaly",
            "Z-score of MAP (values > 3 or < -3 are statistical outliers)",
        ),
    ]
}

/// State for the formula editor dialog
#[derive(Clone, Debug, Default)]
pub struct FormulaEditorState {
    /// Template ID being edited (None = creating new)
    pub editing_template_id: Option<String>,
    /// Name input field
    pub name: String,
    /// Formula input field
    pub formula: String,
    /// Description input field
    pub description: String,
    /// Unit input field
    pub unit: String,
    /// Validation error message
    pub validation_error: Option<String>,
    /// The formula's result over the whole log
    pub preview: Option<FormulaPreview>,
    /// The formula text and the log (`load_id`) the validation and preview were made for.
    /// The editor checks again when either differs, so an opened template is checked at once.
    pub checked: Option<(String, Option<u64>)>,
    /// The formula field's caret or selection (characters, ends in any order) from the last
    /// frame the field had the focus. egui drops a selection when the field loses the focus,
    /// which a click on an insert button causes, so the buttons read this copy.
    pub caret: Option<(usize, usize)>,
    /// Channels the formula names that the open log does not have (every one, with no log).
    /// The formula can be saved to the library; it cannot go on this log's chart.
    pub missing_channels: Vec<String>,
    /// Whether the dialog is open
    pub is_open: bool,
}

/// What a formula gives over every record of a log: the editor's preview. Until 4.2.0 the
/// preview was the first 100 records, so a log that starts with the engine off showed
/// "0.00 / 0.00 / 0.00" for a formula that was right.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormulaPreview {
    /// Records the formula was worked out for
    pub records: usize,
    pub min: f64,
    pub mean: f64,
    pub max: f64,
    /// The first values, as an example
    pub first: Vec<f64>,
}

impl FormulaPreview {
    /// Values shown as an example.
    pub const FIRST: usize = 5;

    /// `None` when there is no finite value.
    pub fn of(values: &[f64]) -> Option<Self> {
        let (mut min, mut max, mut sum, mut count) = (f64::INFINITY, f64::NEG_INFINITY, 0.0, 0);
        for value in values.iter().copied().filter(|v| v.is_finite()) {
            min = min.min(value);
            max = max.max(value);
            sum += value;
            count += 1;
        }
        (count > 0).then(|| Self {
            records: values.len(),
            min,
            mean: sum / count as f64,
            max,
            first: values.iter().copied().take(Self::FIRST).collect(),
        })
    }
}

/// A Quick Create pattern with `{channel}` replaced by a reference to `channel`, quoted when
/// the name needs it. `None` for a name with a `"`, which no formula can reference.
pub fn quick_formula(pattern: &str, channel: &str) -> Option<String> {
    let reference = crate::expression::filter::channel_ref(channel)?;
    Some(pattern.replace("{channel}", &reference))
}

impl FormulaEditorState {
    /// Open the editor for creating a new template
    pub fn open_new(&mut self) {
        self.editing_template_id = None;
        self.name = String::new();
        self.formula = String::new();
        self.description = String::new();
        self.unit = String::new();
        self.validation_error = None;
        self.preview = None;
        self.checked = None;
        self.caret = None;
        self.missing_channels.clear();
        self.is_open = true;
    }

    /// Open the editor for editing an existing template
    pub fn open_edit(&mut self, template: &ComputedChannelTemplate) {
        self.editing_template_id = Some(template.id.clone());
        self.name = template.name.clone();
        self.formula = template.formula.clone();
        self.description = template.description.clone();
        self.unit = template.unit.clone();
        self.validation_error = None;
        self.preview = None;
        self.checked = None;
        self.caret = None;
        self.missing_channels.clear();
        self.is_open = true;
    }

    /// Open the editor on a Quick Create pattern with its channel filled in. `pattern` marks
    /// the channel with `{channel}`; until 4.2.0 the editor opened on that literal text
    /// (D15). `false`, and nothing opens, when no formula can name the channel.
    pub fn open_quick(
        &mut self,
        name: &str,
        pattern: &str,
        channel: &str,
        unit: &str,
        description: &str,
    ) -> bool {
        let Some(formula) = quick_formula(pattern, channel) else {
            return false;
        };
        self.open_with_pattern(&format!("{channel} {name}"), &formula, unit, description);
        true
    }

    /// Open the editor with a pre-filled formula
    pub fn open_with_pattern(&mut self, name: &str, formula: &str, unit: &str, description: &str) {
        self.editing_template_id = None;
        self.name = name.to_string();
        self.formula = formula.to_string();
        self.unit = unit.to_string();
        self.description = description.to_string();
        self.validation_error = None;
        self.preview = None;
        self.checked = None;
        self.caret = None;
        self.missing_channels.clear();
        self.is_open = true;
    }

    /// Close the editor
    pub fn close(&mut self) {
        self.is_open = false;
        self.editing_template_id = None;
        self.validation_error = None;
        self.preview = None;
        self.checked = None;
        self.caret = None;
        self.missing_channels.clear();
    }

    /// Check if we're editing an existing template
    pub fn is_editing(&self) -> bool {
        self.editing_template_id.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_template_creation() {
        let template = ComputedChannelTemplate::new(
            "Test Channel".to_string(),
            "RPM * 2".to_string(),
            "RPM".to_string(),
            "A test channel".to_string(),
        );

        assert_eq!(template.name, "Test Channel");
        assert_eq!(template.formula, "RPM * 2");
        assert_eq!(template.unit, "RPM");
        assert!(!template.id.is_empty());
        assert!(template.created_at > 0);
    }

    #[test]
    fn test_library_operations() {
        let mut library = ComputedChannelLibrary::new();

        let template = ComputedChannelTemplate::new(
            "Test".to_string(),
            "A + B".to_string(),
            "unit".to_string(),
            String::new(),
        );
        let id = template.id.clone();

        library.add_template(template);
        assert_eq!(library.templates.len(), 1);

        assert!(library.find_template(&id).is_some());
        assert!(library.find_template("nonexistent").is_none());

        let removed = library.remove_template(&id);
        assert!(removed.is_some());
        assert!(library.templates.is_empty());
    }

    #[test]
    fn test_time_shift() {
        assert_eq!(TimeShift::default(), TimeShift::None);

        let index_shift = TimeShift::IndexOffset(-1);
        let time_shift = TimeShift::TimeOffset(-0.1);

        assert_ne!(index_shift, time_shift);
    }

    #[test]
    fn test_computed_channel() {
        let template = ComputedChannelTemplate::new(
            "Test".to_string(),
            "RPM".to_string(),
            "RPM".to_string(),
            String::new(),
        );

        let mut channel = ComputedChannel::from_template(template);
        assert!(!channel.is_valid());
        assert_eq!(channel.name(), "Test");

        channel.cached_data = Some(vec![1.0, 2.0, 3.0]);
        assert!(channel.is_valid());

        channel.invalidate_cache();
        assert!(!channel.is_valid());
    }
}

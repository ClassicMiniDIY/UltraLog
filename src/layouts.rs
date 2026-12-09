//! Saved plot layouts (issue #124).
//!
//! A [`PlotLayout`] records a Log Viewer view: the plot mode, each plot area's name, height and
//! collapsed state, and the channels in each plot **by name**, so a layout saved on one log can
//! be applied to another. The library is global and lives in `plot_layouts.json` beside the
//! computed-channel library. Design: `docs/plans/2026-12-08-plot-layouts.md`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::settings::UserSettings;

/// One channel in a saved plot area.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutChannel {
    /// The channel name as the log (or the computed-channel template) spells it.
    pub name: String,
    /// A computed channel: resolves only to a computed channel already applied to the file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub computed: bool,
}

/// One saved plot area.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutPlot {
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_height")]
    pub height_px: f32,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub channels: Vec<LayoutChannel>,
}

fn default_height() -> f32 {
    300.0
}

/// A saved Log Viewer view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlotLayout {
    pub name: String,
    /// Stacked plot mode; `false` is single-plot mode with one plot area.
    #[serde(default)]
    pub stacked: bool,
    #[serde(default)]
    pub plots: Vec<LayoutPlot>,
}

impl PlotLayout {
    /// Number of channel entries across all plots.
    pub fn channel_count(&self) -> usize {
        self.plots.iter().map(|p| p.channels.len()).sum()
    }
}

/// The global list of saved layouts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlotLayoutLibrary {
    #[serde(default = "current_version")]
    pub version: u32,
    #[serde(default)]
    pub layouts: Vec<PlotLayout>,
    /// Where `save` writes. `None` (the default, and every test) keeps the library in memory.
    #[serde(skip)]
    path: Option<PathBuf>,
}

fn current_version() -> u32 {
    PlotLayoutLibrary::CURRENT_VERSION
}

impl PlotLayoutLibrary {
    pub const CURRENT_VERSION: u32 = 1;

    /// Path of the library file in the UltraLog config directory.
    pub fn default_path() -> Option<PathBuf> {
        UserSettings::get_config_dir().map(|p| p.join("plot_layouts.json"))
    }

    /// Load the library from the config directory. A missing or unreadable file gives an empty
    /// library that still saves to that path.
    pub fn load() -> Self {
        match Self::default_path() {
            Some(path) => Self::load_from(path),
            None => {
                tracing::warn!("Could not determine config directory for plot layouts");
                Self::default()
            }
        }
    }

    /// Load the library from `path`; later saves go to the same path.
    pub fn load_from(path: PathBuf) -> Self {
        let mut library = match std::fs::read_to_string(&path) {
            Ok(content) => match serde_json::from_str::<Self>(&content) {
                Ok(library) => library,
                Err(e) => {
                    // Keep the bad file: saving over it would destroy the user's layouts.
                    tracing::error!("Failed to parse plot layouts {:?}: {}", path, e);
                    let backup = path.with_extension("json.bak");
                    if let Err(e) = std::fs::copy(&path, &backup) {
                        tracing::warn!("Could not back up plot layouts: {}", e);
                    }
                    Self::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                tracing::error!("Failed to read plot layouts {:?}: {}", path, e);
                Self::default()
            }
        };
        library.version = Self::CURRENT_VERSION;
        library.path = Some(path);
        library
    }

    /// Write the library to its path. In-memory libraries do nothing.
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {e}"))?;
        }
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize plot layouts: {e}"))?;
        // Write a temporary file and rename it, so a crash mid-write cannot truncate the
        // library.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, content).map_err(|e| format!("Failed to write plot layouts: {e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("Failed to write plot layouts: {e}"))?;
        Ok(())
    }

    /// The layout called `name`, if any.
    pub fn find(&self, name: &str) -> Option<&PlotLayout> {
        self.layouts.iter().find(|l| l.name == name)
    }

    /// Add `layout`, replacing one with the same name in place. Returns `true` if it replaced.
    pub fn upsert(&mut self, layout: PlotLayout) -> bool {
        if let Some(existing) = self.layouts.iter_mut().find(|l| l.name == layout.name) {
            *existing = layout;
            true
        } else {
            self.layouts.push(layout);
            false
        }
    }

    /// Remove the layout called `name`. Returns `true` if one was removed.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.layouts.len();
        self.layouts.retain(|l| l.name != name);
        self.layouts.len() != before
    }
}

/// What applying a layout did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApplyReport {
    /// Channels added from the layout (log-B partners not counted).
    pub added: usize,
    /// Layout entries the log does not have, in layout order.
    pub missing: Vec<String>,
    /// Entries skipped because a plot or the tab was full.
    pub over_capacity: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(name: &str) -> PlotLayout {
        PlotLayout {
            name: name.into(),
            stacked: true,
            plots: vec![LayoutPlot {
                name: "Plot 1".into(),
                height_px: 250.0,
                collapsed: false,
                channels: vec![
                    LayoutChannel {
                        name: "RPM".into(),
                        computed: false,
                    },
                    LayoutChannel {
                        name: "AFR error".into(),
                        computed: true,
                    },
                ],
            }],
        }
    }

    #[test]
    fn upsert_replaces_by_name_in_place() {
        let mut lib = PlotLayoutLibrary::default();
        assert!(!lib.upsert(layout("a")));
        assert!(!lib.upsert(layout("b")));
        let mut changed = layout("a");
        changed.stacked = false;
        assert!(lib.upsert(changed));
        let names: Vec<&str> = lib.layouts.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        assert!(!lib.find("a").unwrap().stacked);
        assert!(lib.remove("a"));
        assert!(!lib.remove("a"));
    }

    #[test]
    fn in_memory_library_does_not_write() {
        let mut lib = PlotLayoutLibrary::default();
        lib.upsert(layout("a"));
        assert_eq!(lib.save(), Ok(()));
    }

    #[test]
    fn round_trips_through_a_file() {
        let dir = std::env::temp_dir().join(format!("ultralog-layouts-{}", uuid::Uuid::new_v4()));
        let path = dir.join("plot_layouts.json");
        let mut lib = PlotLayoutLibrary::load_from(path.clone());
        assert!(lib.layouts.is_empty(), "a missing file is an empty library");
        lib.upsert(layout("a"));
        lib.save().unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("\"computed\": false"),
            "false is the default and is not written"
        );
        let loaded = PlotLayoutLibrary::load_from(path.clone());
        assert_eq!(loaded.layouts, vec![layout("a")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_corrupt_file_is_backed_up_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("ultralog-layouts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plot_layouts.json");
        std::fs::write(&path, "{ not json").unwrap();
        let lib = PlotLayoutLibrary::load_from(path.clone());
        assert!(lib.layouts.is_empty());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("json.bak")).unwrap(),
            "{ not json"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_fields_take_defaults() {
        let lib: PlotLayoutLibrary = serde_json::from_str(
            r#"{"layouts":[{"name":"x","plots":[{"channels":[{"name":"RPM"}]}]}]}"#,
        )
        .unwrap();
        let plot = &lib.layouts[0].plots[0];
        assert_eq!(lib.version, 1);
        assert!(!lib.layouts[0].stacked);
        assert_eq!(plot.height_px, 300.0);
        assert!(!plot.channels[0].computed);
    }
}

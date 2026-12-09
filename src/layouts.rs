//! Saved plot layouts (issue #124).
//!
//! A [`PlotLayout`] records a Log Viewer view: the plot mode, each plot area's name, height and
//! collapsed state, and the channels in each plot **by name**, so a layout saved on one log can
//! be applied to another. The library is global and lives in `plot_layouts.json` beside the
//! computed-channel library. Design: `docs/plans/2026-12-08-plot-layouts.md`.

use std::io::Write;
use std::path::{Path, PathBuf};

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
    /// Why `save` must not write: the file could not be read and no backup could be made, or a
    /// newer UltraLog wrote it (saving would drop fields this version does not know).
    #[serde(skip)]
    read_only: Option<String>,
    /// A problem found by `load`, for the app to show once.
    #[serde(skip)]
    load_warning: Option<String>,
}

fn current_version() -> u32 {
    PlotLayoutLibrary::CURRENT_VERSION
}

/// How reading the library file went.
enum Read {
    Missing,
    Parsed(PlotLayoutLibrary),
    /// The file exists but could not be read or parsed.
    Failed(String),
}

impl PlotLayoutLibrary {
    pub const CURRENT_VERSION: u32 = 1;

    /// Path of the library file in the UltraLog config directory.
    pub fn default_path() -> Option<PathBuf> {
        UserSettings::get_config_dir().map(|p| p.join("plot_layouts.json"))
    }

    /// Load the library from the config directory.
    pub fn load() -> Self {
        match Self::default_path() {
            Some(path) => Self::load_from(path),
            None => {
                tracing::warn!("Could not determine config directory for plot layouts");
                Self::default()
            }
        }
    }

    fn read(path: &Path) -> Read {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Missing,
            Err(e) => return Read::Failed(e.to_string()),
        };
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => return Read::Failed("the file is not UTF-8 text".to_string()),
        };
        // Editors that write a UTF-8 BOM would otherwise make the whole file unreadable.
        match serde_json::from_str::<Self>(text.trim_start_matches('\u{FEFF}')) {
            Ok(library) => Read::Parsed(library),
            Err(e) => Read::Failed(e.to_string()),
        }
    }

    /// Load the library from `path`; later saves go to the same path.
    ///
    /// A file that exists but cannot be read is never written over silently: it is copied to
    /// `plot_layouts.json.bak` first, and if even that fails the library refuses to save. A file
    /// from a newer version loads but is not saved, so its unknown fields survive.
    pub fn load_from(path: PathBuf) -> Self {
        let mut library = match Self::read(&path) {
            Read::Missing => Self::default(),
            Read::Parsed(mut library) => {
                if library.version > Self::CURRENT_VERSION {
                    let why = format!(
                        "{} was written by a newer UltraLog (format {}); update UltraLog to change layouts",
                        path.display(),
                        library.version
                    );
                    tracing::warn!("{why}");
                    library.read_only = Some(why.clone());
                    library.load_warning = Some(why);
                }
                library
            }
            Read::Failed(e) => {
                tracing::error!("Failed to read plot layouts {:?}: {}", path, e);
                let backup = path.with_extension("json.bak");
                let mut library = Self::default();
                match std::fs::copy(&path, &backup) {
                    Ok(_) => {
                        library.load_warning = Some(format!(
                            "Could not read {} ({e}). A copy is at {}.",
                            path.display(),
                            backup.display()
                        ));
                    }
                    Err(copy_err) => {
                        let why = format!(
                            "Could not read {} ({e}) or back it up ({copy_err}); layouts are not saved until it is fixed",
                            path.display()
                        );
                        library.read_only = Some(why.clone());
                        library.load_warning = Some(why);
                    }
                }
                library
            }
        };
        if library.read_only.is_none() {
            library.version = Self::CURRENT_VERSION;
        }
        library.path = Some(path);
        library
    }

    /// The problem `load` found, once.
    pub fn take_load_warning(&mut self) -> Option<String> {
        self.load_warning.take()
    }

    /// Re-read the file before a change, so a save from a second running UltraLog is not lost.
    /// Keeps the in-memory list when the file is missing or unreadable.
    pub fn refresh(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        if self.read_only.is_some() {
            return;
        }
        if let Read::Parsed(disk) = Self::read(path)
            && disk.version <= Self::CURRENT_VERSION
        {
            self.layouts = disk.layouts;
        }
    }

    /// Write the library to its path. In-memory libraries do nothing.
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(why) = &self.read_only {
            return Err(why.clone());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {e}"))?;
        }
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize plot layouts: {e}"))?;
        // Write a temporary file, flush it to disk, then rename it over the library, so neither
        // a crash nor a power loss can leave a truncated file. The name is per process so two
        // running copies of UltraLog never rename each other's half-written file.
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let write = || -> std::io::Result<()> {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
            std::fs::rename(&tmp, path)
        };
        write().map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("Failed to write plot layouts: {e}")
        })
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
    /// Entries skipped because an earlier entry already resolved to the same channel (two names
    /// for one channel, e.g. `Engine Speed` and `RPM` on a log that has only `RPM`).
    pub duplicates: usize,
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

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ultralog-layouts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_corrupt_file_is_backed_up_and_reported() {
        let dir = temp_dir();
        let path = dir.join("plot_layouts.json");
        std::fs::write(&path, "{ not json").unwrap();
        let mut lib = PlotLayoutLibrary::load_from(path.clone());
        assert!(lib.layouts.is_empty());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("json.bak")).unwrap(),
            "{ not json"
        );
        assert!(
            lib.take_load_warning()
                .unwrap()
                .contains("plot_layouts.json.bak")
        );
        assert_eq!(lib.take_load_warning(), None, "shown once");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_non_utf8_file_is_backed_up_too() {
        let dir = temp_dir();
        let path = dir.join("plot_layouts.json");
        // UTF-16 LE with BOM, as Notepad's "Unicode" writes it.
        std::fs::write(&path, [0xFF, 0xFE, b'{', 0, b'}', 0]).unwrap();
        let mut lib = PlotLayoutLibrary::load_from(path.clone());
        assert!(path.with_extension("json.bak").exists());
        assert!(lib.take_load_warning().is_some());
        assert_eq!(
            lib.save(),
            Ok(()),
            "the backup holds the data, so saving is allowed"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_utf8_bom_is_accepted() {
        let dir = temp_dir();
        let path = dir.join("plot_layouts.json");
        std::fs::write(&path, "\u{FEFF}{\"layouts\":[{\"name\":\"a\"}]}").unwrap();
        let mut lib = PlotLayoutLibrary::load_from(path);
        assert_eq!(lib.layouts.len(), 1);
        assert_eq!(lib.take_load_warning(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_newer_file_is_never_saved_over() {
        let dir = temp_dir();
        let path = dir.join("plot_layouts.json");
        let original = r#"{"version":2,"layouts":[{"name":"a","future":true}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut lib = PlotLayoutLibrary::load_from(path.clone());
        assert_eq!(lib.layouts.len(), 1);
        assert!(lib.take_load_warning().is_some());
        lib.upsert(layout("b"));
        assert!(lib.save().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refresh_picks_up_another_instances_save() {
        let dir = temp_dir();
        let path = dir.join("plot_layouts.json");
        let mut first = PlotLayoutLibrary::load_from(path.clone());
        let mut second = PlotLayoutLibrary::load_from(path.clone());
        first.upsert(layout("boost"));
        first.save().unwrap();

        second.refresh();
        second.upsert(layout("fuel"));
        second.save().unwrap();

        let names: Vec<String> = PlotLayoutLibrary::load_from(path)
            .layouts
            .into_iter()
            .map(|l| l.name)
            .collect();
        assert_eq!(names, ["boost", "fuel"]);
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .to_string_lossy()
                    .ends_with(".tmp")
            })
            .count();
        assert_eq!(leftovers, 0);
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

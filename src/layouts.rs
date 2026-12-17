//! Saved plot layouts (issue #124).
//!
//! A [`PlotLayout`] records a Log Viewer view: the plot mode, each plot area's name, height and
//! collapsed state, and the channels in each plot **by name**, so a layout saved on one log can
//! be applied to another. The library is global and lives in `plot_layouts.json` beside the
//! computed-channel library; the file handling is [`JsonLibrary`]. Design: `docs/plans/2026-12-08-plot-layouts.md`.

use serde::{Deserialize, Serialize};

use crate::json_library::{JsonLibrary, LibraryItem};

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
    /// *Same scale*: channels with the same display unit share one range (format version 2).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_scale: bool,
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

/// The global list of saved layouts, in `plot_layouts.json` (list key `layouts`). Version 2
/// (4.0.0) adds `same_scale` to a plot. 4.0.0 reads version 1; an older build reads version 2
/// read-only, because serde would drop the new field when it saved.
pub type PlotLayoutLibrary = JsonLibrary<PlotLayout>;

impl LibraryItem for PlotLayout {
    const FILE_NAME: &'static str = "plot_layouts.json";
    const LIST_KEY: &'static str = "layouts";
    const CURRENT_VERSION: u32 = 2;
    const WHAT: &'static str = "layouts";

    fn name(&self) -> &str {
        &self.name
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
    use std::path::PathBuf;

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
                same_scale: false,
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
        let names: Vec<&str> = lib.items.iter().map(|l| l.name.as_str()).collect();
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
        assert!(lib.items.is_empty(), "a missing file is an empty library");
        lib.upsert(layout("a"));
        lib.save().unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("\"computed\": false"),
            "false is the default and is not written"
        );
        let loaded = PlotLayoutLibrary::load_from(path.clone());
        assert_eq!(loaded.items, vec![layout("a")]);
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
        assert!(lib.items.is_empty());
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
        assert_eq!(lib.items.len(), 1);
        assert_eq!(lib.take_load_warning(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_newer_file_is_never_saved_over() {
        let dir = temp_dir();
        let path = dir.join("plot_layouts.json");
        let original = r#"{"version":3,"layouts":[{"name":"a","future":true}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut lib = PlotLayoutLibrary::load_from(path.clone());
        assert_eq!(lib.items.len(), 1);
        assert!(lib.take_load_warning().is_some());
        lib.upsert(layout("b"));
        assert!(lib.save().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_version_1_file_loads_and_same_scale_survives_a_save() {
        let dir = temp_dir();
        let path = dir.join("plot_layouts.json");
        std::fs::write(
            &path,
            r#"{"version":1,"layouts":[{"name":"a","stacked":true,"plots":[{"name":"P"}]}]}"#,
        )
        .unwrap();
        let mut lib = PlotLayoutLibrary::load_from(path.clone());
        assert_eq!(lib.take_load_warning(), None);
        assert!(!lib.items[0].plots[0].same_scale);
        let mut on = layout("b");
        on.plots[0].same_scale = true;
        lib.upsert(on.clone());
        lib.save().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"version\": 2"), "{text}");
        let loaded = PlotLayoutLibrary::load_from(path);
        assert_eq!(loaded.find("b"), Some(&on));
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
            .items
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
        let lib = PlotLayoutLibrary::parse(
            r#"{"layouts":[{"name":"x","plots":[{"channels":[{"name":"RPM"}]}]}]}"#,
        )
        .unwrap();
        let plot = &lib.items[0].plots[0];
        assert_eq!(lib.version, 1);
        assert!(!lib.items[0].stacked);
        assert_eq!(plot.height_px, 300.0);
        assert!(!plot.channels[0].computed);
    }
}

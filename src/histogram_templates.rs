//! Saved histogram templates (issue #154).
//!
//! A [`HistogramTemplate`] records a Histogram setup: the X, Y and Z channels **by name**, the
//! cell mode, grid, Data Range, minimum hits, sample filters and formula filter, so a setup made
//! on one log can be applied to the next. The pasted table is not part of a template: it is the
//! user's tune and changes as they tune (D4). The library is global and lives in
//! `histogram_templates.json`; the file handling is [`JsonLibrary`]. Design:
//! `docs/plans/2026-12-13-histogram-templates.md`.

use serde::{Deserialize, Serialize};

use crate::app::UltraLogApp;
use crate::json_library::{JsonLibrary, LibraryItem};
use crate::layouts::LayoutChannel;
use crate::state::{HistogramGridSize, HistogramMode, SampleFilter};

/// One saved sample filter: the channel by name and its range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateFilter {
    pub channel: LayoutChannel,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// A saved Histogram setup (D3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistogramTemplate {
    pub name: String,
    #[serde(default)]
    pub x: Option<LayoutChannel>,
    #[serde(default)]
    pub y: Option<LayoutChannel>,
    #[serde(default)]
    pub z: Option<LayoutChannel>,
    #[serde(default)]
    pub mode: HistogramMode,
    #[serde(default)]
    pub grid: HistogramGridSize,
    /// Custom grid columns and rows; 0 means the `grid` preset.
    #[serde(default)]
    pub custom_columns: usize,
    #[serde(default)]
    pub custom_rows: usize,
    /// X and Y Data Range in raw channel units, as `HistogramConfig` stores them.
    #[serde(default)]
    pub x_range: Option<(f64, f64)>,
    #[serde(default)]
    pub y_range: Option<(f64, f64)>,
    #[serde(default)]
    pub min_hits: u32,
    #[serde(default)]
    pub sample_filters: Vec<TemplateFilter>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub formula_filter: String,
    #[serde(default = "default_true")]
    pub formula_filter_enabled: bool,
}

impl HistogramTemplate {
    /// Channel entries in the template: the axes and the sample filters.
    pub fn channel_count(&self) -> usize {
        [&self.x, &self.y, &self.z]
            .iter()
            .filter(|c| c.is_some())
            .count()
            + self.sample_filters.len()
    }
}

impl LibraryItem for HistogramTemplate {
    const FILE_NAME: &'static str = "histogram_templates.json";
    const LIST_KEY: &'static str = "templates";
    const CURRENT_VERSION: u32 = 1;
    const WHAT: &'static str = "histogram templates";

    fn name(&self) -> &str {
        &self.name
    }
}

/// The global list of saved histogram templates, in `histogram_templates.json`.
pub type HistogramTemplateLibrary = JsonLibrary<HistogramTemplate>;

/// What applying a template did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TemplateApplyReport {
    /// Channel entries (axes and filters) that resolved in the log.
    pub matched: usize,
    /// Channel entries in the template.
    pub total: usize,
    /// Entries the log does not have, in template order (X, Y, Z, then filters).
    pub missing: Vec<String>,
}

/// A range that can be applied: finite and with min below max.
fn valid_range(range: Option<(f64, f64)>) -> Option<(f64, f64)> {
    range.filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && lo < hi)
}

impl UltraLogApp {
    /// The template entry for channel `idx` of `file_index` (a log channel or, past the log's
    /// channels, a computed one by template name).
    fn template_channel(&self, file_index: usize, idx: usize) -> Option<LayoutChannel> {
        let file = self.files.get(file_index)?;
        let regular = file.log.channels.len();
        if idx < regular {
            return Some(LayoutChannel {
                name: file.log.channels[idx].name(),
                computed: false,
            });
        }
        let computed = self
            .file_computed_channels
            .get(&file_index)?
            .get(idx - regular)?;
        Some(LayoutChannel {
            name: computed.template.name.clone(),
            computed: true,
        })
    }

    /// The channel index a template entry means in `file_index` (plot layouts D4).
    fn resolve_template_channel(&self, file_index: usize, entry: &LayoutChannel) -> Option<usize> {
        if entry.computed {
            self.resolve_layout_computed(file_index, &entry.name)
        } else {
            self.resolve_layout_channel(file_index, &entry.name)
        }
    }

    /// The label the histogram's channel pickers show for channel `idx` of `file_index`, kept
    /// in `SampleFilter::channel_name`.
    fn histogram_channel_label(&self, file_index: usize, idx: usize) -> String {
        let Some(file) = self.files.get(file_index) else {
            return String::new();
        };
        let regular = file.log.channels.len();
        if idx < regular {
            let name = file.log.channels[idx].name();
            if self.field_normalization {
                crate::normalize::normalize_channel_name_with_custom(
                    &name,
                    Some(&self.custom_normalizations),
                )
            } else {
                name
            }
        } else {
            self.file_computed_channels
                .get(&file_index)
                .and_then(|c| c.get(idx - regular))
                .map(|c| crate::ui::histogram::computed_channel_label(&c.template.name))
                .unwrap_or_default()
        }
    }

    /// Tab `tab_idx`'s histogram setup as a template called `name` (D3, D8).
    pub(crate) fn capture_histogram_template(
        &self,
        tab_idx: usize,
        name: &str,
    ) -> HistogramTemplate {
        let tab = &self.tabs[tab_idx];
        let file = tab.file_index;
        let config = &tab.histogram_state.config;
        let channel = |idx: Option<usize>| idx.and_then(|i| self.template_channel(file, i));
        HistogramTemplate {
            name: name.to_string(),
            x: channel(config.x_channel),
            y: channel(config.y_channel),
            z: channel(config.z_channel),
            mode: config.mode,
            grid: config.grid_size,
            custom_columns: config.custom_grid_columns,
            custom_rows: config.custom_grid_rows,
            // JSON has no infinity: serde_json writes it as null, which then fails to load and
            // takes the whole file with it. Save only what apply would accept.
            x_range: valid_range(config.custom_x_range),
            y_range: valid_range(config.custom_y_range),
            min_hits: config.min_hits_filter,
            sample_filters: config
                .sample_filters
                .iter()
                .filter_map(|f| {
                    Some(TemplateFilter {
                        channel: self.template_channel(file, f.channel_idx)?,
                        min: f.min_value.filter(|v| v.is_finite()),
                        max: f.max_value.filter(|v| v.is_finite()),
                        enabled: f.enabled,
                    })
                })
                .collect(),
            formula_filter: config.expression_filter.formula.clone(),
            formula_filter_enabled: config.expression_filter.enabled,
        }
    }

    /// Replace tab `tab_idx`'s histogram setup with `template` (D6). Channels resolve against
    /// the tab's own file (D5); an axis that does not resolve is left empty and a filter that
    /// does not resolve is dropped. The pasted table and its settings are kept (D4).
    pub(crate) fn apply_histogram_template(
        &mut self,
        tab_idx: usize,
        template: &HistogramTemplate,
    ) -> TemplateApplyReport {
        let file = self.tabs[tab_idx].file_index;
        let mut report = TemplateApplyReport {
            total: template.channel_count(),
            ..Default::default()
        };
        let mut resolve = |entry: &LayoutChannel| {
            let hit = self.resolve_template_channel(file, entry);
            match hit {
                Some(_) => report.matched += 1,
                None => report.missing.push(entry.name.clone()),
            }
            hit
        };
        let x = template.x.as_ref().and_then(&mut resolve);
        let y = template.y.as_ref().and_then(&mut resolve);
        let z = template.z.as_ref().and_then(&mut resolve);
        let filters: Vec<SampleFilter> = template
            .sample_filters
            .iter()
            .filter_map(|f| {
                let idx = resolve(&f.channel)?;
                Some(SampleFilter {
                    channel_idx: idx,
                    channel_name: String::new(),
                    min_value: f.min.filter(|v| v.is_finite()),
                    max_value: f.max.filter(|v| v.is_finite()),
                    enabled: f.enabled,
                })
            })
            .collect();
        let filters: Vec<SampleFilter> = filters
            .into_iter()
            .map(|mut f| {
                f.channel_name = self.histogram_channel_label(file, f.channel_idx);
                f
            })
            .collect();

        let config = &mut self.tabs[tab_idx].histogram_state.config;
        let y_changed = config.y_channel != y;
        config.x_channel = x;
        config.y_channel = y;
        config.z_channel = z;
        config.mode = template.mode;
        config.grid_size = template.grid;
        config.custom_grid_columns = template.custom_columns;
        config.custom_grid_rows = template.custom_rows;
        config.custom_x_range = valid_range(template.x_range);
        config.custom_y_range = valid_range(template.y_range);
        config.min_hits_filter = template.min_hits;
        config.sample_filters = filters;
        config.expression_filter.formula = template.formula_filter.clone();
        config.expression_filter.enabled = template.formula_filter_enabled;
        config.selected_cell = None;
        // A pasted table stays; its gauge/absolute map follows the Y channel, as on a pick.
        if y_changed && config.pasted_table.is_some() {
            self.resuggest_y_unit_map(tab_idx);
        }
        report
    }

    /// Save the active tab's histogram setup as template `name`, replacing one of that name
    /// (D8). Returns `true` once the template is in the library (even if writing failed).
    pub fn save_histogram_template(&mut self, name: &str) -> bool {
        let name = name.trim();
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return false;
        };
        if name.is_empty() {
            self.show_toast_warning(&t!("histogram_templates.name_required"));
            return false;
        }
        let template = self.capture_histogram_template(tab_idx, name);
        if template.x.is_none() || template.y.is_none() {
            self.show_toast_warning(&t!("histogram_templates.nothing_to_save"));
            return false;
        }
        self.histogram_templates.refresh();
        let replaced = self.histogram_templates.upsert(template);
        self.selected_histogram_template = Some(name.to_string());
        if let Err(e) = self.histogram_templates.save() {
            self.show_toast_error(&t!("histogram_templates.save_failed", error = e));
        } else if replaced {
            self.show_toast_success(&t!("histogram_templates.replaced", name = name));
        } else {
            self.show_toast_success(&t!("histogram_templates.saved", name = name));
        }
        true
    }

    /// Delete the saved histogram template `name`.
    pub fn delete_histogram_template(&mut self, name: &str) {
        self.histogram_templates.refresh();
        if !self.histogram_templates.remove(name) {
            return;
        }
        if self.selected_histogram_template.as_deref() == Some(name) {
            self.selected_histogram_template = None;
        }
        if let Err(e) = self.histogram_templates.save() {
            self.show_toast_error(&t!("histogram_templates.save_failed", error = e));
        } else {
            self.show_toast_success(&t!("histogram_templates.deleted", name = name));
        }
    }

    /// Apply the saved template `name` to the active tab and say what matched (D7).
    pub fn apply_saved_histogram_template(&mut self, name: &str) {
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return;
        };
        let Some(template) = self.histogram_templates.find(name).cloned() else {
            return;
        };
        let report = self.apply_histogram_template(tab_idx, &template);
        let mut message = t!(
            "histogram_templates.applied",
            name = name,
            matched = report.matched,
            total = report.total
        )
        .to_string();
        if !report.missing.is_empty() {
            const SHOWN: usize = 5;
            let mut names = report.missing[..report.missing.len().min(SHOWN)].join(", ");
            if report.missing.len() > SHOWN {
                names.push_str(&format!(", +{}", report.missing.len() - SHOWN));
            }
            message.push(' ');
            message.push_str(&t!("histogram_templates.missing", names = names));
            self.show_toast_warning(&message);
        } else {
            self.show_toast_success(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::types::Meta;
    use crate::parsers::{Channel, EcuType, Log, Value};
    use crate::state::{LoadedFile, Tab};
    use std::path::PathBuf;

    /// A log whose channels are named `names` (AiM channels, no unit), 4 records each.
    fn file(names: &[&str]) -> LoadedFile {
        use crate::parsers::aim::AimChannel;
        let log = Log {
            meta: Meta::Empty,
            channels: names
                .iter()
                .map(|n| {
                    Channel::Aim(AimChannel {
                        name: n.to_string(),
                        unit: String::new(),
                    })
                })
                .collect(),
            columns: (0..4)
                .map(|r| names.iter().map(|_| Value::Float(r as f64)).collect())
                .collect::<Vec<Vec<Value>>>()
                .into(),
            times: vec![0.0, 1.0, 2.0, 3.0],
        };
        LoadedFile::new(PathBuf::from("x"), "x".into(), EcuType::Aim, log)
    }

    /// An app with one tab per file.
    fn app(files: Vec<LoadedFile>) -> UltraLogApp {
        let mut app = UltraLogApp::default();
        for (i, f) in files.into_iter().enumerate() {
            app.files.push(f);
            app.tabs.push(Tab::new(i, format!("log{i}")));
        }
        app.active_tab = Some(0);
        app
    }

    /// The reporter's setup: AFR over RPM × MAP with fixed ranges and a TPS filter.
    fn afr_setup(app: &mut UltraLogApp) {
        let c = &mut app.tabs[0].histogram_state.config;
        c.x_channel = Some(0);
        c.y_channel = Some(1);
        c.z_channel = Some(2);
        c.mode = HistogramMode::AverageZ;
        c.grid_size = HistogramGridSize::Size16;
        c.custom_grid_columns = 12;
        c.custom_grid_rows = 10;
        c.custom_x_range = Some((500.0, 7000.0));
        c.custom_y_range = Some((20.0, 200.0));
        c.min_hits_filter = 3;
        let mut f = SampleFilter::new(3, "TPS".into());
        f.min_value = Some(5.0);
        c.sample_filters = vec![f];
        c.expression_filter = crate::expression::filter::ExpressionFilter::new("CLT > 70");
    }

    #[test]
    fn capture_then_apply_on_another_log_restores_the_setup() {
        let mut app = app(vec![
            file(&["RPM", "MAP", "AFR", "TPS", "CLT"]),
            // Same names in another order: indices differ, names match.
            file(&["CLT", "TPS", "AFR", "MAP", "RPM"]),
        ]);
        afr_setup(&mut app);
        let template = app.capture_histogram_template(0, "AFR target");
        assert_eq!(template.x.as_ref().unwrap().name, "RPM");
        assert_eq!(template.sample_filters[0].channel.name, "TPS");

        let report = app.apply_histogram_template(1, &template);
        assert_eq!(
            report,
            TemplateApplyReport {
                matched: 4,
                total: 4,
                missing: vec![]
            }
        );
        let c = &app.tabs[1].histogram_state.config;
        assert_eq!(
            (c.x_channel, c.y_channel, c.z_channel),
            (Some(4), Some(3), Some(2))
        );
        assert_eq!(c.grid_size, HistogramGridSize::Size16);
        assert_eq!((c.custom_grid_columns, c.custom_grid_rows), (12, 10));
        assert_eq!(c.custom_x_range, Some((500.0, 7000.0)));
        assert_eq!(c.custom_y_range, Some((20.0, 200.0)));
        assert_eq!(c.min_hits_filter, 3);
        assert_eq!(c.sample_filters.len(), 1);
        assert_eq!(c.sample_filters[0].channel_idx, 1);
        assert_eq!(c.sample_filters[0].channel_name, "TPS");
        assert_eq!(c.sample_filters[0].min_value, Some(5.0));
        assert_eq!(c.expression_filter.formula, "CLT > 70");
        assert!(c.expression_filter.enabled);
    }

    #[test]
    fn a_missing_channel_is_left_empty_and_reported() {
        let mut app = app(vec![
            file(&["RPM", "MAP", "AFR", "TPS"]),
            file(&["RPM", "AFR"]),
        ]);
        afr_setup(&mut app);
        let template = app.capture_histogram_template(0, "t");
        let report = app.apply_histogram_template(1, &template);
        assert_eq!(report.matched, 2);
        assert_eq!(report.missing, ["MAP", "TPS"]);
        let c = &app.tabs[1].histogram_state.config;
        assert_eq!(
            (c.x_channel, c.y_channel, c.z_channel),
            (Some(0), None, Some(1))
        );
        assert!(
            c.sample_filters.is_empty(),
            "a filter on a missing channel is dropped"
        );
        assert_eq!(
            c.custom_x_range,
            Some((500.0, 7000.0)),
            "the rest still applies"
        );
    }

    #[test]
    fn non_finite_values_are_not_saved() {
        let mut app = app(vec![file(&["RPM", "MAP"])]);
        let c = &mut app.tabs[0].histogram_state.config;
        c.x_channel = Some(0);
        c.y_channel = Some(1);
        c.custom_x_range = Some((500.0, f64::INFINITY));
        let mut f = SampleFilter::new(1, "MAP".into());
        f.min_value = Some(f64::INFINITY);
        c.sample_filters = vec![f];
        let template = app.capture_histogram_template(0, "t");
        assert_eq!(template.x_range, None);
        assert_eq!(template.sample_filters[0].min, None);
        let mut lib = HistogramTemplateLibrary::default();
        lib.upsert(template);
        let text = serde_json::to_string(&lib).unwrap();
        assert!(
            HistogramTemplateLibrary::parse(&text).is_ok(),
            "the file reads back: {text}"
        );
    }

    #[test]
    fn names_resolve_case_insensitively() {
        let mut app = app(vec![file(&["RPM", "MAP"]), file(&["rpm", "Map"])]);
        let c = &mut app.tabs[0].histogram_state.config;
        c.x_channel = Some(0);
        c.y_channel = Some(1);
        let template = app.capture_histogram_template(0, "t");
        assert!(
            app.apply_histogram_template(1, &template)
                .missing
                .is_empty()
        );
        let c = &app.tabs[1].histogram_state.config;
        assert_eq!((c.x_channel, c.y_channel), (Some(0), Some(1)));
    }

    #[test]
    fn an_invalid_range_is_not_applied() {
        let mut app = app(vec![file(&["RPM", "MAP"])]);
        let template = HistogramTemplate {
            x_range: Some((10.0, 5.0)),
            y_range: Some((f64::NAN, 1.0)),
            ..HistogramTemplateLibrary::parse(r#"{"templates":[{"name":"t"}]}"#)
                .unwrap()
                .items[0]
                .clone()
        };
        app.apply_histogram_template(0, &template);
        let c = &app.tabs[0].histogram_state.config;
        assert_eq!((c.custom_x_range, c.custom_y_range), (None, None));
    }

    #[test]
    fn apply_keeps_a_pasted_table() {
        use crate::analysis::tables::paste::parse_table;
        let mut app = app(vec![file(&["RPM", "MAP"])]);
        let grid = parse_table("\t1000\t2000\n50\t1\t2\n100\t3\t4\n").unwrap();
        app.tabs[0].histogram_state.config.pasted_table = Some(crate::state::PastedTable { grid });
        app.tabs[0].histogram_state.config.table_axes = true;
        let template = HistogramTemplateLibrary::parse(
            r#"{"templates":[{"name":"t","x":{"name":"RPM"},"y":{"name":"MAP"}}]}"#,
        )
        .unwrap()
        .items[0]
            .clone();
        app.apply_histogram_template(0, &template);
        let c = &app.tabs[0].histogram_state.config;
        assert!(c.pasted_table.is_some());
        assert!(c.table_axes);
    }

    #[test]
    fn save_needs_x_and_y() {
        let mut app = app(vec![file(&["RPM", "MAP"])]);
        assert!(!app.save_histogram_template("empty"));
        assert!(app.histogram_templates.items.is_empty());
        let c = &mut app.tabs[0].histogram_state.config;
        c.x_channel = Some(0);
        c.y_channel = Some(1);
        assert!(app.save_histogram_template(" AFR "));
        assert_eq!(app.histogram_templates.names(), ["AFR"]);
        assert_eq!(app.selected_histogram_template.as_deref(), Some("AFR"));
        app.delete_histogram_template("AFR");
        assert!(app.histogram_templates.items.is_empty());
    }

    #[test]
    fn file_format_round_trips() {
        let dir = std::env::temp_dir().join(format!("ultralog-hist-{}", uuid::Uuid::new_v4()));
        let path = dir.join("histogram_templates.json");
        let mut app = app(vec![file(&["RPM", "MAP", "AFR", "TPS"])]);
        afr_setup(&mut app);
        let template = app.capture_histogram_template(0, "AFR target");
        let mut lib = HistogramTemplateLibrary::load_from(path.clone());
        lib.upsert(template.clone());
        lib.save().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"templates\""));
        assert!(text.contains("\"mode\": \"average_z\""));
        assert!(text.contains("\"grid\": \"16\""));
        assert_eq!(
            HistogramTemplateLibrary::load_from(path).items,
            vec![template]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_fields_take_defaults() {
        let lib = HistogramTemplateLibrary::parse(r#"{"templates":[{"name":"x"}]}"#).unwrap();
        let t = &lib.items[0];
        assert_eq!(lib.version, 1);
        assert_eq!(t.mode, HistogramMode::AverageZ);
        assert_eq!(t.grid, HistogramGridSize::Size32);
        assert!(t.x.is_none() && t.sample_filters.is_empty());
        assert!(t.formula_filter_enabled);
    }

    /// Every locale has the same `histogram_templates.*` keys as English. The section widget
    /// builds its keys at runtime, and rust-i18n falls back to English silently.
    #[test]
    fn every_locale_has_the_template_strings() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("i18n");
        let keys = |file: &std::path::Path| -> Vec<String> {
            let text = std::fs::read_to_string(file).unwrap();
            let yaml: serde_norway::Value = serde_norway::from_str(&text).unwrap();
            let mut keys: Vec<String> = yaml["histogram_templates"]
                .as_mapping()
                .unwrap_or_else(|| panic!("{} has no histogram_templates", file.display()))
                .keys()
                .map(|k| k.as_str().unwrap().to_string())
                .collect();
            keys.sort();
            keys
        };
        let english = keys(&dir.join("en.yaml"));
        assert_eq!(english.len(), 19);
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            assert_eq!(keys(&path), english, "{}", path.display());
        }
    }
}

//! First steps and cell links for the Histogram and the Scatter Plot (4.2.0, PR F).
//!
//! - **Starter buttons (A2):** with no axes picked, the view offers ready-made setups from the
//!   log's channel roles. A button is shown only when its channels resolve.
//! - **Show in log (G4):** a selected cell becomes a Find condition in the Log Viewer.

use std::collections::HashMap;

use eframe::egui;
use rust_i18n::t;

use crate::analysis::tables::ChannelRole;
use crate::app::UltraLogApp;
use crate::state::{ActiveTool, HistogramMode, ToastType};
use crate::ui::components::{self, Kind};
use crate::ui::undo::UndoSnapshot;

/// The channels the starter buttons use, by index in the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ToolRoles {
    pub rpm: Option<usize>,
    pub map: Option<usize>,
    pub lambda: Option<usize>,
    pub ignition: Option<usize>,
}

/// A ready-made Histogram setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistogramStarter {
    /// Mean lambda per cell of RPM × MAP.
    Lambda,
    /// Samples per cell of RPM × MAP: where the engine spent its time.
    Time,
    /// Mean ignition timing per cell of RPM × MAP.
    Ignition,
}

impl HistogramStarter {
    const ALL: [Self; 3] = [Self::Lambda, Self::Time, Self::Ignition];

    fn label(self) -> String {
        match self {
            Self::Lambda => t!("starters.histogram_lambda"),
            Self::Time => t!("starters.histogram_time"),
            Self::Ignition => t!("starters.histogram_ignition"),
        }
        .to_string()
    }

    /// X, Y and Z, or `None` when the log lacks one of them.
    fn channels(self, roles: &ToolRoles) -> Option<(usize, usize, Option<usize>)> {
        let (x, y) = (roles.rpm?, roles.map?);
        Some(match self {
            Self::Lambda => (x, y, Some(roles.lambda?)),
            Self::Time => (x, y, None),
            Self::Ignition => (x, y, Some(roles.ignition?)),
        })
    }
}

/// A ready-made Scatter Plot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScatterStarter {
    LambdaRpm,
    MapRpm,
}

impl ScatterStarter {
    const ALL: [Self; 2] = [Self::LambdaRpm, Self::MapRpm];

    fn label(self) -> String {
        match self {
            Self::LambdaRpm => t!("starters.scatter_lambda"),
            Self::MapRpm => t!("starters.scatter_map"),
        }
        .to_string()
    }

    /// X and Y, or `None` when the log lacks one of them.
    fn channels(self, roles: &ToolRoles) -> Option<(usize, usize)> {
        Some(match self {
            Self::LambdaRpm => (roles.rpm?, roles.lambda?),
            Self::MapRpm => (roles.rpm?, roles.map?),
        })
    }
}

/// One side of a cell: a channel and the part of its range the cell holds. An open end
/// (`None`) is the outer cell of a pasted table's axis, which takes everything beyond it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CellSide {
    pub channel: usize,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    /// The last cell of a uniform axis holds its upper edge too.
    pub hi_inclusive: bool,
}

/// A number as a formula holds it: the shortest text that reads back as the same value. A
/// rounded edge left the samples at a channel's minimum or maximum out of the outer cells.
fn number(v: f64) -> String {
    if v == 0.0 {
        "0".to_string()
    } else {
        format!("{v}")
    }
}

impl UltraLogApp {
    /// The channels of the starter buttons, found as the starter views find theirs and kept
    /// with them (dropped by `StarterViewsState::forget`).
    pub(crate) fn tool_roles(&mut self, file_index: usize) -> ToolRoles {
        let Some(file) = self.files.get(file_index) else {
            return ToolRoles::default();
        };
        let load_id = file.load_id;
        if let Some(roles) = self.starter.roles.get(&load_id) {
            return *roles;
        }
        let picks = self.health_setup(file_index).channels;
        let file = &self.files[file_index];
        let wanted = [
            ChannelRole::Rpm,
            ChannelRole::Map,
            ChannelRole::Lambda,
            ChannelRole::IgnitionTiming,
        ];
        let found: HashMap<ChannelRole, usize> = crate::starter_views::find_roles(
            &file.log,
            &self.custom_normalizations,
            &picks,
            &wanted,
        );
        let roles = ToolRoles {
            rpm: found.get(&ChannelRole::Rpm).copied(),
            map: found.get(&ChannelRole::Map).copied(),
            lambda: found.get(&ChannelRole::Lambda).copied(),
            ignition: found.get(&ChannelRole::IgnitionTiming).copied(),
        };
        self.starter.roles.insert(load_id, roles);
        roles
    }

    /// Set the Histogram of a tab up from a starter. `false` when the log lacks a channel.
    pub(crate) fn apply_histogram_starter(
        &mut self,
        tab_idx: usize,
        starter: HistogramStarter,
    ) -> bool {
        let file_index = self.tabs[tab_idx].file_index;
        let roles = self.tool_roles(file_index);
        let Some((x, y, z)) = starter.channels(&roles) else {
            return false;
        };
        let config = &mut self.tabs[tab_idx].histogram_state.config;
        config.x_channel = Some(x);
        config.y_channel = Some(y);
        match z {
            Some(z) => {
                config.z_channel = Some(z);
                config.mode = HistogramMode::AverageZ;
            }
            None => config.mode = HistogramMode::HitCount,
        }
        config.selected_cell = None;
        // A new Y channel can need another unit map for a pasted table's load axis
        if config.pasted_table.is_some() {
            self.resuggest_y_unit_map(tab_idx);
        }
        true
    }

    /// Set one of a tab's scatter plots up from a starter. `false` when the log lacks a
    /// channel.
    pub(crate) fn apply_scatter_starter(
        &mut self,
        tab_idx: usize,
        is_left: bool,
        starter: ScatterStarter,
    ) -> bool {
        let file_index = self.tabs[tab_idx].file_index;
        let roles = self.tool_roles(file_index);
        let Some((x, y)) = starter.channels(&roles) else {
            return false;
        };
        let state = &mut self.tabs[tab_idx].scatter_plot_state;
        let config = if is_left {
            &mut state.left
        } else {
            &mut state.right
        };
        config.x_channel = Some(x);
        config.y_channel = Some(y);
        config.selected_point = None;
        true
    }

    /// The Histogram with no axes picked: the starters the log has channels for.
    pub(crate) fn render_histogram_start(&mut self, ui: &mut egui::Ui, tab_idx: usize) {
        let roles = self.tool_roles(self.tabs[tab_idx].file_index);
        let starters: Vec<HistogramStarter> = HistogramStarter::ALL
            .into_iter()
            .filter(|s| s.channels(&roles).is_some())
            .collect();
        let mut picked = None;
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.label(
                egui::RichText::new(t!("starters.histogram_title"))
                    .heading()
                    .color(self.tokens.ink_subtle),
            );
            ui.add_space(8.0);
            if !starters.is_empty() {
                ui.label(
                    egui::RichText::new(t!("starters.or_start"))
                        .small()
                        .color(self.tokens.ink_subtle),
                );
                ui.add_space(4.0);
            }
            for starter in &starters {
                if components::button(ui, Kind::Secondary, None, starter.label()).clicked() {
                    picked = Some(*starter);
                }
            }
            ui.add_space(8.0);
            self.open_setup_button(ui);
        });
        if let Some(starter) = picked {
            self.apply_histogram_starter(tab_idx, starter);
        }
    }

    /// A scatter plot with no axes picked: the starters the log has channels for.
    pub(crate) fn render_scatter_start(
        &mut self,
        ui: &mut egui::Ui,
        tab_idx: usize,
        is_left: bool,
    ) {
        let roles = self.tool_roles(self.tabs[tab_idx].file_index);
        let starters: Vec<ScatterStarter> = ScatterStarter::ALL
            .into_iter()
            .filter(|s| s.channels(&roles).is_some())
            .collect();
        let mut picked = None;
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.label(
                egui::RichText::new(t!("scatter.select_axes"))
                    .heading()
                    .color(self.tokens.ink_subtle),
            );
            ui.add_space(8.0);
            ui.push_id(("scatter_start", is_left), |ui| {
                for starter in &starters {
                    if components::button(ui, Kind::Secondary, None, starter.label()).clicked() {
                        picked = Some(*starter);
                    }
                }
            });
        });
        if let Some(starter) = picked {
            self.apply_scatter_starter(tab_idx, is_left, starter);
        }
    }

    /// A cell's side as text: `RPM 2000 – 2500`, `MAP ≥ 180 kPa`.
    pub(crate) fn cell_side_text(&self, file_index: usize, side: &CellSide) -> String {
        let name = self.export_channel_name(file_index, side.channel);
        let unit = self.channel_unit(file_index, side.channel);
        let unit = if unit.is_empty() {
            String::new()
        } else {
            format!(" {unit}")
        };
        let places = crate::units::precision_for(
            unit.trim(),
            match (side.lo, side.hi) {
                (Some(lo), Some(hi)) => Some((hi - lo).abs() * 20.0),
                _ => None,
            },
        );
        let n = |v: f64| format!("{v:.places$}");
        match (side.lo, side.hi) {
            (Some(lo), Some(hi)) => format!("{name} {} \u{2013} {}{unit}", n(lo), n(hi)),
            (Some(lo), None) => format!("{name} \u{2265} {}{unit}", n(lo)),
            (None, Some(hi)) => format!("{name} < {}{unit}", n(hi)),
            (None, None) => name,
        }
    }

    /// The Find condition that is true for the records of a cell, or why there is none: a
    /// Find formula sees only the log's own channels.
    pub(crate) fn cell_condition(
        &self,
        file_index: usize,
        sides: &[CellSide],
    ) -> Result<String, String> {
        let file = self.files.get(file_index).ok_or_else(String::new)?;
        let mut parts = Vec::new();
        for side in sides {
            let Some(channel) = file.log.channels.get(side.channel) else {
                return Err(t!("cells.computed").to_string());
            };
            let Some(name) = crate::expression::filter::channel_ref(&channel.name()) else {
                return Err(t!("cells.unnamed", channel = channel.name()).to_string());
            };
            if let Some(lo) = side.lo {
                parts.push(format!("{name} >= {}", number(lo)));
            }
            if let Some(hi) = side.hi {
                let op = if side.hi_inclusive { "<=" } else { "<" };
                parts.push(format!("{name} {op} {}", number(hi)));
            }
        }
        if parts.is_empty() {
            return Err(t!("cells.no_range").to_string());
        }
        Ok(parts.join(" && "))
    }

    /// The Histogram's enabled sample filters as Find conditions, so *Show in log* finds the
    /// records the cell counted and no others. `Err` is the reason there is none: a filter on
    /// a computed channel, which a Find formula cannot read. Read on every frame a cell is selected: it scans
    /// one column at most (a computed Z), and evaluates nothing.
    pub(crate) fn histogram_filter_conditions(
        &self,
        tab_idx: usize,
    ) -> Result<Vec<String>, String> {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return Ok(Vec::new());
        };
        let file = self.files.get(tab.file_index).ok_or_else(String::new)?;
        let mut parts = Vec::new();
        for filter in &tab.histogram_state.config.sample_filters {
            if !filter.enabled {
                continue;
            }
            let Some(channel) = file.log.channels.get(filter.channel_idx) else {
                return Err(t!(
                    "cells.filter_computed",
                    channel = filter.channel_name.as_str()
                )
                .to_string());
            };
            let Some(name) = crate::expression::filter::channel_ref(&channel.name()) else {
                return Err(t!("cells.unnamed", channel = channel.name()).to_string());
            };
            if let Some(min) = filter.min_value {
                parts.push(format!("{name} >= {}", number(min)));
            }
            if let Some(max) = filter.max_value {
                parts.push(format!("{name} <= {}", number(max)));
            }
            // A filter with no limit still drops a record with no reading of its channel
            if filter.min_value.is_none() && filter.max_value.is_none() {
                parts.push(format!("{name} == {name}"));
            }
        }
        // In Average Z mode a record with no Z reading is in no cell
        let config = &tab.histogram_state.config;
        if config.mode == crate::state::HistogramMode::AverageZ
            && let Some(z) = config.z_channel
        {
            match file.log.channels.get(z) {
                Some(channel) => {
                    let Some(name) = crate::expression::filter::channel_ref(&channel.name()) else {
                        return Err(t!("cells.unnamed", channel = channel.name()).to_string());
                    };
                    parts.push(format!("{name} == {name}"));
                }
                // A computed Z cannot be named in the condition. It is no fault while every
                // record has a value (a formula's result always has; a lap channel has not)
                None => {
                    let values = self.get_channel_data_ref(tab.file_index, z);
                    if values.iter().any(|v| !v.is_finite()) {
                        return Err(t!("cells.z_computed").to_string());
                    }
                }
            }
        }
        Ok(parts)
    }

    /// The whole Find condition of a Histogram cell: the cell's ranges, the sample filters
    /// and the formula filter when it is on and valid (an invalid one filters nothing in the
    /// view either). It evaluates the formula filter once, so call it on the click only.
    pub(crate) fn histogram_cell_formula(
        &self,
        tab_idx: usize,
        cell: &str,
    ) -> Result<String, String> {
        let mut parts = vec![cell.to_string()];
        parts.extend(self.histogram_filter_conditions(tab_idx)?);
        if self.histogram_filter_mask(tab_idx).is_some() {
            let formula = &self.tabs[tab_idx]
                .histogram_state
                .config
                .expression_filter
                .formula;
            parts.push(format!("({})", formula.trim()));
        }
        Ok(parts.join(" && "))
    }

    /// Put `formula` in the tab's Find box, go to the Log Viewer and to the first place. The
    /// formula it replaces goes to the undo slot.
    pub(crate) fn show_cell_in_log(
        &mut self,
        ctx: &egui::Context,
        tab_idx: usize,
        formula: String,
    ) {
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return;
        };
        let before = UndoSnapshot::FindFormula {
            tab_id: tab.id,
            formula: std::mem::take(&mut tab.find.formula),
        };
        tab.find.formula = formula;
        tab.find.result = None;
        self.active_tab = Some(tab_idx);
        self.set_active_tool(ActiveTool::LogViewer);
        crate::ui::components::section::open(ctx, "log.find");
        self.find_step(true);
        let places = self.tabs[tab_idx].find.places().len();
        let message = t!("cells.shown", count = places);
        match before {
            UndoSnapshot::FindFormula { ref formula, .. } if formula.trim().is_empty() => {
                self.show_toast_with_type(&message, ToastType::Success)
            }
            before => self.toast_with_undo(&message, ToastType::Success, before),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    #[test]
    fn numbers_keep_their_digits_and_lose_their_zeros() {
        assert_eq!(number(2000.0), "2000");
        assert_eq!(number(0.85), "0.85");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(-12.5), "-12.5");
        let third = 1.0_f64 / 3.0;
        assert_eq!(number(third).parse::<f64>().unwrap(), third);
    }

    #[test]
    fn a_cell_is_a_find_condition_on_the_logs_own_channels() {
        let app = UltraLogApp::with_logs(&[HALTECH]);
        let n = app.files[0].log.channels.len();
        let name = |i: usize| {
            crate::expression::filter::channel_ref(&app.files[0].log.channels[i].name()).unwrap()
        };
        let inner = CellSide {
            channel: 0,
            lo: Some(1000.0),
            hi: Some(1500.0),
            hi_inclusive: false,
        };
        let last = CellSide {
            channel: 1,
            lo: Some(80.0),
            hi: Some(100.0),
            hi_inclusive: true,
        };
        assert_eq!(
            app.cell_condition(0, &[inner, last]).unwrap(),
            format!(
                "{0} >= 1000 && {0} < 1500 && {1} >= 80 && {1} <= 100",
                name(0),
                name(1)
            )
        );
        // The outer cell of a pasted axis has one side only
        let open = CellSide {
            channel: 0,
            lo: Some(7000.0),
            hi: None,
            hi_inclusive: false,
        };
        assert_eq!(
            app.cell_condition(0, &[open]).unwrap(),
            format!("{} >= 7000", name(0))
        );
        // A computed channel is not visible to a Find formula
        let computed = CellSide {
            channel: n,
            ..inner
        };
        assert!(app.cell_condition(0, &[inner, computed]).is_err());
    }

    #[test]
    fn show_in_log_sets_find_and_undo_brings_the_old_formula_back() {
        let ctx = egui::Context::default();
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        app.active_tab = Some(0);
        app.active_tool = ActiveTool::Histogram;
        let (lo, hi) = app.get_channel_min_max(0, 0).unwrap();
        let side = CellSide {
            channel: 0,
            lo: Some(lo),
            hi: Some(hi),
            hi_inclusive: true,
        };
        let formula = app.cell_condition(0, &[side]).unwrap();

        // No formula before: nothing to undo
        app.show_cell_in_log(&ctx, 0, formula.clone());
        assert_eq!(app.active_tool, ActiveTool::LogViewer);
        assert_eq!(app.tabs[0].find.formula, formula);
        assert!(!app.tabs[0].find.places().is_empty());
        assert!(!app.can_undo());

        // The user's own formula is replaced, and Undo brings it back
        app.tabs[0].find.formula = "1 > 2".to_string();
        app.tabs[0].find.result = None;
        app.show_cell_in_log(&ctx, 0, formula.clone());
        assert!(app.can_undo());
        app.undo_last();
        assert_eq!(app.tabs[0].find.formula, "1 > 2");
        assert!(app.tabs[0].find.result.is_none());

        // A later edit of the formula drops the slot
        app.show_cell_in_log(&ctx, 0, formula);
        app.tabs[0].find.formula.push_str(" && 1");
        app.settle_undo();
        assert!(!app.can_undo());
    }

    /// *Show in log* finds the records the cell counted: the sample filters and the formula
    /// filter are part of the condition. Until 4.2.0 it used the X and Y ranges only.
    #[test]
    fn a_histogram_cell_condition_holds_the_filters() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        app.active_tab = Some(0);
        let name = |i: usize| {
            crate::expression::filter::channel_ref(&app.files[0].log.channels[i].name()).unwrap()
        };
        let (x, f, z) = (name(0), name(1), name(2));
        let (lo, hi) = app.get_channel_min_max(0, 1).unwrap();
        let mid = (lo + hi) / 2.0;
        let expression = format!("{x} == {x}");
        let config = &mut app.tabs[0].histogram_state.config;
        let mut filter = crate::state::SampleFilter::new(1, "Filter".to_string());
        filter.min_value = Some(mid);
        config.sample_filters.push(filter);
        // A filter that is off adds nothing
        let mut off = crate::state::SampleFilter::new(0, "Off".to_string());
        off.enabled = false;
        config.sample_filters.push(off);
        config.expression_filter = crate::expression::filter::ExpressionFilter::new(&expression);

        let cell = format!("{x} >= 0");
        let formula = app.histogram_cell_formula(0, &cell).unwrap();
        assert_eq!(
            formula,
            format!("{cell} && {f} >= {} && ({expression})", number(mid))
        );
        // The same records as a count by hand
        let log = &app.files[0].log;
        let kept = crate::expression::filter::evaluate_filter(&formula, log).unwrap();
        let (c0, c1) = (log.channel(0).unwrap(), log.channel(1).unwrap());
        let by_hand = (0..log.record_count())
            .filter(|&i| c0[i] >= 0.0 && c1[i] >= mid)
            .count();
        assert!(by_hand > 0 && by_hand < log.record_count());
        assert_eq!(kept.iter().filter(|&&k| k).count(), by_hand);

        // An invalid formula filter filters nothing in the view, so it is left out
        app.tabs[0].histogram_state.config.expression_filter.formula = "((".to_string();
        let formula = app.histogram_cell_formula(0, &cell).unwrap();
        assert_eq!(formula, format!("{cell} && {f} >= {}", number(mid)));

        // Average Z: a record with no Z reading is in no cell, so Z joins the condition
        let config = &mut app.tabs[0].histogram_state.config;
        config.mode = crate::state::HistogramMode::AverageZ;
        config.z_channel = Some(2);
        let formula = app.histogram_cell_formula(0, &cell).unwrap();
        assert!(formula.ends_with(&format!(" && {z} == {z}")), "{formula}");
        app.tabs[0].histogram_state.config.mode = crate::state::HistogramMode::HitCount;

        // A filter on a computed channel cannot be a Find condition: the reason is given
        let n = app.files[0].log.channels.len();
        let computed = crate::state::SampleFilter::new(n, "Computed".to_string());
        app.tabs[0]
            .histogram_state
            .config
            .sample_filters
            .push(computed);
        assert!(app.histogram_filter_conditions(0).is_err());
        assert!(app.histogram_cell_formula(0, &cell).is_err());
    }

    /// The condition against the bins themselves: for every non-empty cell the Find count
    /// is the cell's hit count, in Average Z mode on a Z channel with missing readings
    /// (BlueDriver writes NaN for a blank field) and with a sample filter on.
    #[test]
    fn find_counts_the_records_a_histogram_cell_counted() {
        const BLUEDRIVER: &str = "exampleLogs/bluedriver";
        // The first log, by name, with a missing reading. The folder's own order differs per
        // file system, and not every BlueDriver fixture has a blank field
        let mut paths: Vec<_> = std::fs::read_dir(BLUEDRIVER)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "csv"))
            .collect();
        paths.sort();
        let mut app = paths
            .iter()
            .map(|p| UltraLogApp::with_logs(&[p.to_str().unwrap()]))
            .find(|app| {
                let log = &app.files[0].log;
                (0..log.channels.len())
                    .any(|i| log.channel(i).unwrap().iter().any(|v| !v.is_finite()))
            })
            .expect("a BlueDriver log with a missing reading");
        app.active_tab = Some(0);
        let log = &app.files[0].log;
        // Z: the channel with the most missing readings; X and Y: two others with a range
        let missing = |i: usize| {
            log.channel(i)
                .unwrap()
                .iter()
                .filter(|v| !v.is_finite())
                .count()
        };
        let n = log.channels.len();
        let z = (0..n).max_by_key(|&i| missing(i)).unwrap();
        assert!(missing(z) > 0, "the fixture has no missing reading");
        let ranged: Vec<usize> = (0..n)
            .filter(|&i| i != z)
            .filter(|&i| {
                app.get_channel_min_max(0, i)
                    .is_some_and(|(lo, hi)| hi > lo)
            })
            .take(3)
            .collect();
        let (x, y, f) = (ranged[0], ranged[1], ranged[2]);
        let (lo, hi) = app.get_channel_min_max(0, f).unwrap();
        let config = &mut app.tabs[0].histogram_state.config;
        config.x_channel = Some(x);
        config.y_channel = Some(y);
        config.z_channel = Some(z);
        config.mode = crate::state::HistogramMode::AverageZ;
        let mut filter = crate::state::SampleFilter::new(f, "Filter".to_string());
        filter.min_value = Some(lo + (hi - lo) * 0.1);
        config.sample_filters.push(filter);

        let bins = app.histogram_bins(0).expect("bins");
        let (x_axis, y_axis) = (&bins.x_axis, &bins.y_axis);
        let mut cells = 0;
        for (row, hits) in bins.hit_counts.iter().enumerate() {
            for (col, &count) in hits.iter().enumerate() {
                if count == 0 {
                    continue;
                }
                // An Auto range, as the view makes the sides: the outer cells are open
                let side = |channel: usize, axis: &crate::ui::histogram::HistAxis, bin: usize| {
                    let crate::ui::histogram::HistAxis::Uniform { min, range, n, .. } = axis else {
                        panic!("an Auto range is a uniform axis");
                    };
                    let edge = |k: usize| min + range * k as f64 / *n as f64;
                    CellSide {
                        channel,
                        lo: (bin != 0).then(|| edge(bin)),
                        hi: (bin + 1 != *n).then(|| edge(bin + 1)),
                        hi_inclusive: false,
                    }
                };
                let sides = [side(x, x_axis, col), side(y, y_axis, row)];
                let cell = app.cell_condition(0, &sides).unwrap();
                let formula = app.histogram_cell_formula(0, &cell).unwrap();
                let kept = crate::expression::filter::evaluate_filter(&formula, &app.files[0].log)
                    .unwrap();
                let found = kept.iter().filter(|&&k| k).count();
                assert_eq!(found as u64, count as u64, "cell {col},{row}: {formula}");
                cells += 1;
            }
        }
        assert!(cells > 3, "only {cells} cells had data");
    }

    /// A2, G4: the empty Histogram and Scatter Plot draw their starters, and a started
    /// Histogram draws a selected cell with its ranges.
    #[test]
    fn the_starters_and_a_selected_cell_draw() {
        let ctx = egui::Context::default();
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        crate::ui::fonts::install(&ctx, crate::i18n::Language::English);
        crate::ui::theme::install(&ctx, &app.tokens, 1.0);
        app.active_tab = Some(0);
        app.selected_file = Some(0);
        let frame = |app: &mut UltraLogApp| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.render_histogram_start(ui, 0);
                app.render_scatter_start(ui, 0, true);
                app.render_histogram_view(ui);
                app.render_histogram_controls(ui);
            });
            out.textures_delta.clear();
        };
        frame(&mut app);
        assert!(app.apply_histogram_starter(0, HistogramStarter::Time));
        frame(&mut app);
        let config = &mut app.tabs[0].histogram_state.config;
        config.selected_cell = Some(crate::state::SelectedHistogramCell {
            x_bin: 0,
            y_bin: 0,
            x_range: (0.0, 500.0),
            y_range: (-100.0, -80.0),
            hit_count: 3,
            cell_weight: 0.0,
            variance: 0.0,
            std_dev: 0.0,
            minimum: 0.0,
            mean: 0.0,
            maximum: 0.0,
        });
        frame(&mut app);
        // A sample filter starts from its channel's range, and a change clears the cell
        let x = app.tabs[0].histogram_state.config.x_channel.unwrap();
        let name = app.get_channel_name(0, x);
        app.tabs[0]
            .histogram_state
            .config
            .sample_filters
            .push(crate::state::SampleFilter::new(x, name));
        frame(&mut app);
    }

    #[test]
    fn a_starter_is_offered_only_when_its_channels_resolve() {
        let mut app = UltraLogApp::with_logs(&[HALTECH]);
        app.active_tab = Some(0);
        let roles = app.tool_roles(0);
        assert!(roles.rpm.is_some());
        let none = ToolRoles::default();
        for starter in HistogramStarter::ALL {
            assert!(starter.channels(&none).is_none());
            assert_eq!(
                app.apply_histogram_starter(0, starter),
                starter.channels(&roles).is_some()
            );
        }
        for starter in ScatterStarter::ALL {
            assert!(starter.channels(&none).is_none());
            assert_eq!(
                app.apply_scatter_starter(0, true, starter),
                starter.channels(&roles).is_some()
            );
        }
        if let Some((x, y, _)) = HistogramStarter::Time.channels(&roles) {
            app.apply_histogram_starter(0, HistogramStarter::Time);
            let config = &app.tabs[0].histogram_state.config;
            assert_eq!((config.x_channel, config.y_channel), (Some(x), Some(y)));
            assert_eq!(config.mode, HistogramMode::HitCount);
        }
    }
}

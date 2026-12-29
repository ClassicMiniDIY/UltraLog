//! Starter views in the Log Viewer: the buttons on the empty chart and in Tool Properties.
//! The views themselves are found by `crate::starter_views`; design
//! `docs/plans/2026-12-16-starter-views.md`.

use std::collections::HashMap;

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::starter_views::{StarterView, ViewKind, find_views};
use crate::state::{MIN_PLOT_HEIGHT, ToastType};
use crate::ui::components::{self, Kind, icon};

/// Height of a plot's header, spacing and resize handle in stacked mode, for sharing the chart.
const PLOT_CHROME_PX: f32 = 45.0;

#[derive(Default)]
pub struct StarterViewsState {
    /// The views of each open log, by `load_id`, worked out when first needed (V6).
    pub(crate) views: HashMap<u64, Vec<StarterView>>,
    /// The channels of the Histogram and Scatter Plot starter buttons, kept the same way.
    pub(crate) roles: HashMap<u64, crate::ui::tool_starters::ToolRoles>,
    /// Height of the chart area at the last frame, so the plots of a view can share it.
    pub(crate) chart_height: f32,
}

impl StarterViewsState {
    /// Drop a log's views: it closed, or its picks, field names or times changed.
    pub(crate) fn forget(&mut self, load_id: u64) {
        self.views.remove(&load_id);
        self.roles.remove(&load_id);
    }
}

pub(crate) fn view_name(kind: ViewKind) -> String {
    t!(format!("views.{}", kind.id())).to_string()
}

fn view_icon(kind: ViewKind) -> &'static str {
    match kind {
        ViewKind::Overview => icon::SQUARES_FOUR,
        ViewKind::Fuel => icon::GAS_PUMP,
        ViewKind::Boost => icon::GAUGE,
        ViewKind::Ignition => icon::LIGHTNING,
        ViewKind::Temperatures => icon::THERMOMETER,
        ViewKind::Track => icon::FLAG_CHECKERED,
    }
}

impl UltraLogApp {
    /// The starter views of a log (V6: worked out once, kept until `forget`).
    pub(crate) fn starter_views(&mut self, file_index: usize) -> Vec<StarterView> {
        let Some(file) = self.files.get(file_index) else {
            return Vec::new();
        };
        let load_id = file.load_id;
        if let Some(views) = self.starter.views.get(&load_id) {
            return views.clone();
        }
        let picks = self.health_setup(file_index).channels;
        let file = &self.files[file_index];
        let views = find_views(&file.log, &self.custom_normalizations, &picks);
        self.starter.views.insert(load_id, views.clone());
        views
    }

    /// Replace the active tab's plots with a starter view (V1). Log B stays and its partners come
    /// back; the plots share the height of the chart.
    pub(crate) fn apply_starter_view(&mut self, kind: ViewKind) {
        let Some(tab_idx) = self.active_tab else {
            self.show_toast_warning(&t!("toast.no_active_tab"));
            return;
        };
        let before = self.view_snapshot(tab_idx);
        let Some(report) = self.apply_starter_view_to(tab_idx, kind, |id| {
            t!(format!("views.plot.{id}")).to_string()
        }) else {
            return;
        };
        let message = t!(
            "views.applied",
            name = view_name(kind),
            count = report.added
        );
        let (message, kind) = if report.over_capacity > 0 {
            let over = t!("layouts.over_capacity", count = report.over_capacity);
            (format!("{message} {over}"), ToastType::Warning)
        } else {
            (message.to_string(), ToastType::Success)
        };
        match before {
            Some(before) => self.toast_with_undo(&message, kind, before),
            None => self.show_toast_with_type(&message, kind),
        }
    }

    /// Replace a tab's plots with a starter view of its log, the plots named by `title` from
    /// their title id (the GUI's language, or English for MCP, R17). `None` when the log has no
    /// such view.
    pub(crate) fn apply_starter_view_to(
        &mut self,
        tab_idx: usize,
        kind: ViewKind,
        title: impl Fn(&str) -> String,
    ) -> Option<crate::layouts::ApplyReport> {
        let file_index = self.tabs.get(tab_idx)?.file_index;
        let view = self
            .starter_views(file_index)
            .into_iter()
            .find(|v| v.kind == kind)?;
        let plots = view.plots.len().max(1) as f32;
        let chart = if self.starter.chart_height > 0.0 {
            self.starter.chart_height
        } else {
            600.0
        };
        let height = (chart / plots - PLOT_CHROME_PX).max(MIN_PLOT_HEIGHT);
        let layout = view.layout(height, title);
        Some(self.apply_plot_layout(tab_idx, &layout))
    }

    /// One button per starter view of the active tab's log. Returns `false` when the log has
    /// none (V5).
    pub(crate) fn render_starter_view_buttons(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(tab_idx) = self.active_tab else {
            return false;
        };
        let file_index = self.tabs[tab_idx].file_index;
        let views = self.starter_views(file_index);
        if views.is_empty() {
            return false;
        }
        let mut chosen = None;
        for view in &views {
            let tip = view
                .plots
                .iter()
                .map(|p| p.channels.join(", "))
                .collect::<Vec<_>>()
                .join("\n");
            if components::button(
                ui,
                Kind::Secondary,
                Some(view_icon(view.kind)),
                view_name(view.kind),
            )
            .on_hover_text(tip)
            .clicked()
            {
                chosen = Some(view.kind);
            }
        }
        if let Some(kind) = chosen {
            self.apply_starter_view(kind);
        }
        true
    }

    /// The empty chart: the usual text, and the starter views below it (V2: nothing opens by
    /// itself).
    pub(crate) fn render_empty_chart(&mut self, ui: &mut egui::Ui) {
        let height = ui.available_height();
        let has_views = self
            .active_tab
            .is_some_and(|i| !self.starter_views(self.tabs[i].file_index).is_empty());
        if !has_views {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new(t!("chart.select_channels"))
                        .heading()
                        .color(self.tokens.ink_subtle),
                );
            });
            return;
        }
        ui.vertical_centered(|ui| {
            ui.add_space((height * 0.25).max(16.0));
            ui.label(
                egui::RichText::new(t!("chart.select_channels"))
                    .heading()
                    .color(self.tokens.ink_subtle),
            );
            ui.add_space(12.0);
            ui.label(egui::RichText::new(t!("views.or_start_with")).color(self.tokens.ink_muted));
            ui.add_space(8.0);
            self.render_starter_view_buttons(ui);
        });
    }

    /// The Starter views section of the Log Viewer's Tool Properties.
    pub(crate) fn render_starter_views_section(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new(t!("views.hint"))
                .small()
                .color(self.tokens.ink_subtle),
        );
        ui.add_space(4.0);
        let any = ui
            .horizontal_wrapped(|ui| self.render_starter_view_buttons(ui))
            .inner;
        if !any {
            ui.label(
                egui::RichText::new(t!("views.none"))
                    .small()
                    .color(self.tokens.ink_subtle),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::state::{LoadResult, Tab};

    fn app_with(paths: &[&str]) -> UltraLogApp {
        let mut app = UltraLogApp::default();
        for path in paths {
            let LoadResult::Success(file) = UltraLogApp::load_file_sync(PathBuf::from(path)) else {
                panic!("{path} does not load");
            };
            let index = app.files.len();
            let mut tab = Tab::new(index, file.name.clone());
            let times = file.log.get_times_as_f64();
            tab.time_range = Some((times[0], times[times.len() - 1]));
            app.files.push(*file);
            app.tabs.push(tab);
        }
        app.selected_file = Some(0);
        app.active_tab = Some(0);
        app
    }

    const HALTECH: &str = "exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv";

    /// Records where the lines of `a` and `b` are in the other order than their values, of
    /// those that differ by more than 2 % between 0.6 and 1.6 lambda.
    fn wrong_order(app: &mut UltraLogApp, same: bool) -> (usize, usize) {
        let channels = app.tabs[0].selected_channels[..2].to_vec();
        let scales = app.plot_scales(&channels, same);
        let a = app
            .get_channel_data_ref(0, channels[0].channel_index)
            .to_vec();
        let b = app
            .get_channel_data_ref(0, channels[1].channel_index)
            .to_vec();
        let prefs = app.unit_preferences.clone();
        let (mut wrong, mut compared) = (0, 0);
        for (&x, &y) in a.iter().zip(&b) {
            let usable = |v: f64| (0.6..=1.6).contains(&v);
            if !usable(x) || !usable(y) || (x / y - 1.0).abs() < 0.02 {
                continue;
            }
            compared += 1;
            let (lx, ly) = (scales[0].place(&prefs, x), scales[1].place(&prefs, y));
            if (x > y) != (lx > ly) {
                wrong += 1;
            }
        }
        (wrong, compared)
    }

    #[test]
    fn the_fuel_view_draws_lambda_and_its_target_in_the_right_order() {
        let mut app = app_with(&[HALTECH]);
        app.apply_starter_view(ViewKind::Fuel);
        let tab = &app.tabs[0];
        assert!(tab.stacked_mode);
        assert!(tab.plot_areas.iter().all(|p| p.same_scale));
        let names: Vec<String> = tab.plot_areas[0]
            .channel_indices
            .iter()
            .map(|&i| tab.selected_channels[i].channel.name())
            .collect();
        assert_eq!(names, ["Wideband O2 1", "Target Lambda"]);

        // Each on its own range, a third of the compared records are drawn the wrong way round
        let (wrong, compared) = wrong_order(&mut app, false);
        assert!(compared > 100_000, "{compared}");
        assert!(wrong * 4 > compared, "{wrong} of {compared}");
        // On one scale, none
        assert_eq!(wrong_order(&mut app, true), (0, compared));

        // The export draws them as the screen does (S6)
        let channels = app.tabs[0].selected_channels.clone();
        let screen = app.plot_scales(&channels[..2], true);
        assert_eq!(app.export_scales(&channels)[..2], screen[..]);
    }

    #[test]
    fn a_view_keeps_log_b_and_its_partners() {
        let mut app = app_with(&[
            "exampleLogs/haltech/2025-07-18_0215pm_Log1118.csv",
            "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv",
        ]);
        assert!(app.set_compare_file(0, Some(1)));
        app.apply_starter_view(ViewKind::Overview);
        let tab = &app.tabs[0];
        let a = tab
            .selected_channels
            .iter()
            .filter(|c| c.file_index == 0)
            .count();
        let b = tab
            .selected_channels
            .iter()
            .filter(|c| c.file_index == 1)
            .count();
        assert!(a >= 5, "{a}");
        assert_eq!(a, b, "every log-A channel has its log-B partner");
        assert_eq!(tab.compare_file(), Some(1));
    }

    #[test]
    fn health_puts_a_value_and_its_target_in_a_plot_of_their_own() {
        let mut app = app_with(&[HALTECH]);
        let log = &app.files[0].log;
        let index = |name: &str| log.channels.iter().position(|c| c.name() == name).unwrap();
        let (rpm, lambda, target) = (index("RPM"), index("Wideband O2 1"), index("Target Lambda"));
        // The user's own stacked plot holds RPM
        app.toggle_stacked_mode();
        app.add_channel(0, rpm);
        app.show_range_in_log(0, (10.0, 12.0), 0, &[lambda, target], 2.0, true);
        let tab = &app.tabs[0];
        assert_eq!(tab.plot_areas.len(), 2);
        assert!(
            !tab.plot_areas[0].same_scale,
            "the user's plot is not changed"
        );
        assert!(tab.plot_areas[1].same_scale);
        assert_eq!(tab.plot_areas[1].channel_indices.len(), 2);

        // The value is already in the user's plot: the target joins it, on one scale
        let mut app = app_with(&[HALTECH]);
        app.toggle_stacked_mode();
        app.add_channel(0, rpm);
        app.add_channel(0, lambda);
        app.show_range_in_log(0, (10.0, 12.0), 0, &[lambda, target], 2.0, true);
        let tab = &app.tabs[0];
        assert_eq!(tab.plot_areas.len(), 1);
        assert!(tab.plot_areas[0].same_scale);
        let names: Vec<String> = tab.plot_areas[0]
            .channel_indices
            .iter()
            .map(|&i| tab.selected_channels[i].channel.name())
            .collect();
        assert_eq!(names, ["RPM", "Wideband O2 1", "Target Lambda"]);

        // Single-plot mode: the switch goes on only on an empty chart
        let mut app = app_with(&[HALTECH]);
        app.show_range_in_log(0, (10.0, 12.0), 0, &[lambda, target], 2.0, true);
        assert!(app.tabs[0].single_same_scale);
        let mut app = app_with(&[HALTECH]);
        app.add_channel(0, rpm);
        app.show_range_in_log(0, (10.0, 12.0), 0, &[lambda, target], 2.0, true);
        assert!(!app.tabs[0].single_same_scale);
    }

    #[test]
    fn views_are_worked_out_again_after_a_pick() {
        let mut app = app_with(&[HALTECH]);
        let before = app.starter_views(0);
        assert!(before.iter().any(|v| v.kind == ViewKind::Fuel));
        app.change_health_setup(0, |s| {
            s.channels.insert(
                crate::analysis::tables::channel_map::ChannelRole::Lambda,
                String::new(),
            );
        });
        let after = app.starter_views(0);
        assert!(!after.iter().any(|v| v.kind == ViewKind::Fuel));
    }
}

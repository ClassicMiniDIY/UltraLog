//! MCP view tools (P4 of `docs/plans/2026-12-17-mcp-parity.md`): they change what the app
//! shows, through the same functions as the GUI. Each acts on the file's own tab and brings it
//! to the front, as `select_channel` does.

use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::i18n::MCP_LOCALE;
use crate::starter_views::ViewKind;
use crate::state::{ActiveTool, MAX_COMPARE_LOGS};

use super::commands::*;

/// The id of a tool, as `get_state` (`view_mode`) and `set_active_tool` use it.
pub(crate) fn tool_id(tool: ActiveTool) -> &'static str {
    match tool {
        ActiveTool::LogViewer => "chart",
        ActiveTool::ScatterPlot => "scatter",
        ActiveTool::Histogram => "histogram",
        ActiveTool::LambdaDelay => "lambda_delay",
        ActiveTool::AccelEnrich => "accel_enrich",
        ActiveTool::FuelCorrection => "fuel_correction",
        ActiveTool::Pulls => "pulls",
        ActiveTool::Health => "health",
        ActiveTool::KnockMap => "knock_map",
    }
}

impl UltraLogApp {
    /// Bring the file's tab to the front (made when it has none) and return its index.
    pub(crate) fn front_tab(&mut self, file_id: &str) -> Result<usize, String> {
        let file = self.file_index(file_id)?;
        self.switch_to_file_tab(file);
        let tab = self.active_tab.ok_or("The file has no tab")?;
        if self.tabs[tab].time_range.is_none() {
            self.update_tab_time_range(tab);
        }
        Ok(tab)
    }

    pub(crate) fn tab_info(&self, tab_idx: usize) -> TabInfo {
        let tab = &self.tabs[tab_idx];
        let name = |i: usize| {
            tab.selected_channels
                .get(i)
                .map(|c| {
                    let n = self.get_channel_name(c.file_index, c.channel_index);
                    match tab.other(c.file_index) {
                        Some(o) => format!("{} · {n}", o.role.letter()),
                        None => n,
                    }
                })
                .unwrap_or_default()
        };
        TabInfo {
            file_id: tab.file_index.to_string(),
            stacked: tab.stacked_mode,
            same_scale: tab.single_same_scale,
            plots: if tab.stacked_mode {
                tab.plot_areas
                    .iter()
                    .enumerate()
                    .map(|(index, p)| PlotInfo {
                        index,
                        name: p.name.clone(),
                        same_scale: p.same_scale,
                        channels: p.channel_indices.iter().map(|&i| name(i)).collect(),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            compared: tab
                .others
                .iter()
                .map(|o| CompareInfo {
                    file_id: o.file_index.to_string(),
                    name: self
                        .files
                        .get(o.file_index)
                        .map(|f| f.name.clone())
                        .unwrap_or_default(),
                    role: o.role.letter().to_string(),
                    offset_s: o.offset_s,
                })
                .collect(),
            stats_range: tab.stats_range,
        }
    }

    pub(crate) fn starter_views_info(
        &mut self,
        file_id: &str,
    ) -> Result<Vec<StarterViewInfo>, String> {
        let file = self.file_index(file_id)?;
        Ok(self
            .starter_views(file)
            .into_iter()
            .map(|v| StarterViewInfo {
                id: v.kind.id().to_string(),
                name: t!(format!("views.{}", v.kind.id()), locale = MCP_LOCALE).to_string(),
                plots: v
                    .plots
                    .iter()
                    .map(|p| StarterPlotInfo {
                        title: t!(format!("views.plot.{}", p.title), locale = MCP_LOCALE)
                            .to_string(),
                        channels: p.channels.clone(),
                    })
                    .collect(),
            })
            .collect())
    }

    pub(crate) fn apply_starter_view_info(
        &mut self,
        file_id: &str,
        view: &str,
    ) -> Result<ViewAppliedInfo, String> {
        let kind = ViewKind::ALL
            .into_iter()
            .find(|k| k.id() == view)
            .ok_or_else(|| {
                format!(
                    "Unknown view {view}: use overview, fuel, boost, ignition, temperatures or track"
                )
            })?;
        // Refused before the screen changes
        let file = self.file_index(file_id)?;
        if !self.starter_views(file).iter().any(|v| v.kind == kind) {
            return Err(format!(
                "The log has no channels for the {view} view. Call list_starter_views"
            ));
        }
        let tab = self.front_tab(file_id)?;
        self.set_active_tool(ActiveTool::LogViewer);
        let report = self
            .apply_starter_view_to(tab, kind, |id| {
                t!(format!("views.plot.{id}"), locale = MCP_LOCALE).to_string()
            })
            .ok_or_else(|| {
                format!("The log has no channels for the {view} view. Call list_starter_views")
            })?;
        Ok(ViewAppliedInfo {
            added: report.added,
            missing: report.missing,
            over_capacity: report.over_capacity,
            tab: self.tab_info(tab),
        })
    }

    pub(crate) fn set_same_scale_info(
        &mut self,
        file_id: &str,
        plot: Option<usize>,
        on: bool,
    ) -> Result<TabInfo, String> {
        let tab_idx = self.front_tab(file_id)?;
        let tab = &mut self.tabs[tab_idx];
        if tab.stacked_mode {
            match plot {
                Some(i) => {
                    let n = tab.plot_areas.len();
                    tab.plot_areas
                        .get_mut(i)
                        .ok_or_else(|| format!("No plot {i}: the tab has {n} (from 0)"))?
                        .same_scale = on;
                }
                None => tab.plot_areas.iter_mut().for_each(|p| p.same_scale = on),
            }
        } else {
            if plot.is_some_and(|i| i > 0) {
                return Err("The tab is in single mode: it has one plot, 0".to_string());
            }
            tab.single_same_scale = on;
        }
        Ok(self.tab_info(tab_idx))
    }

    pub(crate) fn compare_logs_info(
        &mut self,
        file_id: &str,
        compare_file_id: &str,
        action: &str,
        offset_s: Option<f64>,
    ) -> Result<TabInfo, String> {
        let other = self.file_index(compare_file_id)?;
        let own = self.file_index(file_id)?;
        // Every check before the screen changes: the file's tab, if it has one yet
        let existing = self.tabs.iter().find(|t| t.file_index == own);
        let compares = existing.is_some_and(|t| t.other(other).is_some());
        if offset_s.is_some_and(|o| !o.is_finite()) {
            return Err("offset_s must be a finite number of seconds".to_string());
        }
        match action {
            "add" if own == other => {
                return Err("A log cannot be compared with itself".to_string());
            }
            "add" if !compares && existing.is_some_and(|t| t.next_role().is_none()) => {
                return Err(format!(
                    "The tab already compares {MAX_COMPARE_LOGS} logs. Remove one first"
                ));
            }
            "remove" if !compares => {
                return Err("The tab does not compare that log".to_string());
            }
            "offset" if !compares => {
                return Err("The tab does not compare that log. Add it first".to_string());
            }
            "offset" if offset_s.is_none() => return Err("offset needs offset_s".to_string()),
            "add" | "remove" | "offset" => {}
            _ => {
                return Err(format!(
                    "Unknown action {action}: use add, remove or offset"
                ));
            }
        }
        let tab = self.front_tab(file_id)?;
        match action {
            "add" => {
                if self.tabs[tab].other(other).is_none() && !self.add_compare_file(tab, other) {
                    return Err(format!(
                        "The tab already compares {MAX_COMPARE_LOGS} logs. Remove one first"
                    ));
                }
                if let Some(o) = offset_s {
                    self.set_compare_offset(tab, other, o);
                }
            }
            "remove" => self.remove_compare_file(tab, other),
            _ => {
                if let Some(o) = offset_s {
                    self.set_compare_offset(tab, other, o);
                }
            }
        }
        Ok(self.tab_info(tab))
    }

    pub(crate) fn set_active_tool_info(&mut self, tool: &str) -> Result<(), String> {
        let found = ActiveTool::ALL
            .into_iter()
            .find(|t| tool_id(*t) == tool)
            .ok_or_else(|| {
                let ids: Vec<&str> = ActiveTool::ALL.into_iter().map(tool_id).collect();
                format!("Unknown tool {tool}. Tools: {ids:?}")
            })?;
        self.set_active_tool(found);
        Ok(())
    }

    /// Select the channel in the file's tab (the window lists selected channels only), set the
    /// range in tab time and open the window on the channel (R11).
    pub(crate) fn show_spectrum_info(
        &mut self,
        file_id: &str,
        channel_name: &str,
        start_time: f64,
        end_time: f64,
    ) -> Result<TabInfo, String> {
        if !(start_time.is_finite() && end_time.is_finite() && start_time < end_time) {
            return Err("start_time must be before end_time".to_string());
        }
        let file = self.file_index(file_id)?;
        let (channel, _, _) = self
            .channel_by_name(file, channel_name)
            .ok_or_else(|| format!("Channel not found: {channel_name}"))?;
        let tab = self.front_tab(file_id)?;
        self.set_active_tool(ActiveTool::LogViewer);
        let selected = |app: &UltraLogApp| {
            app.tabs[tab]
                .selected_channels
                .iter()
                .any(|c| c.file_index == file && c.channel_index == channel)
        };
        if !selected(self) {
            let log_channels = self.files[file].log.channels.len();
            if channel < log_channels {
                self.add_channel(file, channel);
            } else {
                self.add_computed_channel_to_chart(channel - log_channels);
            }
            if !selected(self) {
                return Err("The channel could not be added to the chart (it is full)".to_string());
            }
        }
        // The tab's own file: tab time is file time
        self.set_stats_range(Some((start_time, end_time)));
        self.open_spectrum(file, channel);
        Ok(self.tab_info(tab))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::state::LoadResult;

    const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0215pm_Log1118.csv";
    const HALTECH_2: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    fn app_with(paths: &[&str]) -> UltraLogApp {
        let mut app = UltraLogApp::default();
        for path in paths {
            let LoadResult::Success(file) = UltraLogApp::load_file_sync(PathBuf::from(path)) else {
                panic!("{path} does not load");
            };
            app.files.push(*file);
        }
        app
    }

    #[test]
    fn starter_views_list_and_apply_in_english() {
        let mut app = app_with(&[HALTECH]);
        let views = app.starter_views_info("0").unwrap();
        let overview = views.iter().find(|v| v.id == "overview").expect("overview");
        assert!(overview.name.is_ascii());
        let applied = app.apply_starter_view_info("0", "overview").unwrap();
        assert!(applied.added > 0);
        assert!(applied.tab.stacked);
        assert_eq!(applied.tab.plots.len(), overview.plots.len());
        assert!(applied.tab.plots.iter().all(|p| p.same_scale));
        assert_eq!(applied.tab.plots[0].name, overview.plots[0].title);
        assert!(app.active_tool == ActiveTool::LogViewer);
        assert!(app.apply_starter_view_info("0", "dyno").is_err());
        // A refused call leaves the screen as it was
        app.set_active_tool(ActiveTool::Histogram);
        assert!(app.apply_starter_view_info("0", "track").is_err());
        assert!(app.active_tool == ActiveTool::Histogram);
        app.set_active_tool(ActiveTool::LogViewer);

        let one = app.set_same_scale_info("0", Some(0), false).unwrap();
        assert!(!one.plots[0].same_scale);
        assert!(one.plots.iter().skip(1).all(|p| p.same_scale));
        let all = app.set_same_scale_info("0", None, false).unwrap();
        assert!(all.plots.iter().all(|p| !p.same_scale));
        assert!(app.set_same_scale_info("0", Some(99), true).is_err());
    }

    #[test]
    fn compare_logs_adds_offsets_and_removes() {
        let mut app = app_with(&[HALTECH, HALTECH_2]);
        let tab = app.compare_logs_info("0", "1", "add", Some(2.5)).unwrap();
        assert_eq!(tab.compared.len(), 1);
        assert_eq!(
            (tab.compared[0].role.as_str(), tab.compared[0].offset_s),
            ("B", 2.5)
        );
        // Adding again keeps it and only moves the offset
        let tab = app.compare_logs_info("0", "1", "add", Some(-1.0)).unwrap();
        assert_eq!((tab.compared.len(), tab.compared[0].offset_s), (1, -1.0));
        let tab = app
            .compare_logs_info("0", "1", "offset", Some(4.0))
            .unwrap();
        assert_eq!(tab.compared[0].offset_s, 4.0);
        assert!(app.compare_logs_info("0", "0", "add", None).is_err());
        assert!(app.compare_logs_info("0", "1", "offset", None).is_err());
        assert!(app.compare_logs_info("0", "1", "swap", None).is_err());
        // Refused before the tab changes: file 1 has no tab yet
        let tabs = app.tabs.len();
        assert!(app.compare_logs_info("1", "0", "remove", None).is_err());
        assert_eq!(app.tabs.len(), tabs);
        let state_tabs: Vec<TabInfo> = (0..app.tabs.len()).map(|t| app.tab_info(t)).collect();
        assert_eq!(state_tabs[0].compared[0].file_id, "1");
        let tab = app.compare_logs_info("0", "1", "remove", None).unwrap();
        assert!(tab.compared.is_empty());
        assert!(app.compare_logs_info("0", "1", "remove", None).is_err());
    }

    #[test]
    fn tools_switch_by_id() {
        let mut app = app_with(&[HALTECH]);
        for tool in ActiveTool::ALL {
            app.set_active_tool_info(tool_id(tool)).unwrap();
            assert!(app.active_tool == tool);
        }
        assert!(app.set_active_tool_info("dyno").is_err());
    }

    #[test]
    fn show_spectrum_selects_the_channel_sets_the_range_and_opens() {
        let mut app = app_with(&[HALTECH]);
        let tab = app.show_spectrum_info("0", "rpm", 2.0, 8.0).unwrap();
        assert_eq!(tab.stats_range, Some((2.0, 8.0)));
        assert!(app.spectrum.open);
        let rpm = app.channel_by_name(0, "RPM").unwrap().0;
        assert_eq!(
            app.get_selected_channels()
                .iter()
                .filter(|c| c.channel_index == rpm)
                .count(),
            1
        );
        // Again: the channel is not added twice
        app.show_spectrum_info("0", "RPM", 3.0, 4.0).unwrap();
        assert_eq!(app.get_selected_channels().len(), 1);
        assert!(app.show_spectrum_info("0", "Nope", 3.0, 4.0).is_err());
        assert!(app.show_spectrum_info("0", "RPM", 4.0, 3.0).is_err());
    }
}

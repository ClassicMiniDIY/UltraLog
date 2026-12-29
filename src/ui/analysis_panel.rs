//! Analysis Panel UI.
//!
//! Provides a window for users to run analysis algorithms on the active log file,
//! including signal processing filters and statistical analyzers.
//! Category tabs filter the list. Each analyzer is a card that is closed to its name and one
//! line on what it is for; one card is open at a time (B5). The open card has its channels
//! (the shared picker), its numbers under *Advanced* with their units, and the one primary
//! button of the window. Until 4.2.0 every card was open with every parameter, about forty
//! controls on one screen.

use eframe::egui;
use rust_i18n::t;

use crate::analysis::{AnalysisResult, Analyzer, AnalyzerConfig};
use crate::app::UltraLogApp;
use crate::computed::{ComputedChannel, ComputedChannelTemplate};
use crate::ui::channel_list::ChannelList;
use crate::ui::components::{self, ChannelPicker, Kind, Picked, Section, Status, icon};
use crate::ui::theme::tokens::{radius, space, stroke};

/// Info about an analyzer for display (avoids borrow issues)
struct AnalyzerInfo {
    id: String,
    name: String,
    description: String,
    category: String,
    config: AnalyzerConfig,
}

/// Parameter definition for UI rendering
#[derive(Clone)]
struct ParamDef {
    key: String,
    label: String,
    param_type: ParamType,
    /// Tooltip with helpful information about expected channel types
    tooltip: Option<String>,
}

#[derive(Clone)]
enum ParamType {
    Channel, // Channel selector dropdown
    Integer { min: i32, max: i32 },
    Float { min: f64, max: f64 },
    Boolean,
}

/// Category IDs for the tab bar (must match analyzer.category())
const CATEGORY_IDS: &[&str] = &["all", "Filters", "Statistics", "AFR", "Derived"];

impl UltraLogApp {
    /// Render the analysis panel window
    pub fn render_analysis_panel(&mut self, ctx: &egui::Context) {
        if !self.show_analysis_panel {
            return;
        }

        let mut open = true;

        let window_response = components::window(t!("analysis.window_title"))
            // First open is centered; egui's default (0, 0) put the title bar
            // over the menu bar. The user can still drag it, and egui keeps
            // the moved position after that.
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .open(&mut open)
            .resizable(true)
            .default_width(550.0)
            .default_height(550.0)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                // Check if we have a file loaded
                let has_file = self.selected_file.is_some() && !self.files.is_empty();

                if !has_file {
                    ui.vertical_centered(|ui| {
                        ui.add_space(40.0);
                        ui.label(
                            egui::RichText::new(t!("analysis.no_file_loaded"))
                                .color(self.tokens.ink_subtle)
                                .heading(),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(t!("analysis.load_file_help"))
                                .color(self.tokens.ink_subtle)
                                .small(),
                        );
                        ui.add_space(40.0);
                    });
                } else {
                    // Category tabs at the top
                    self.render_category_tabs(ui);

                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);

                    // Main content
                    self.render_analyzer_list(ui);
                }
            });

        components::finish_window(
            ctx,
            window_response.as_ref().map(|r| &r.response),
            &mut open,
        );
        if !open {
            self.show_analysis_panel = false;
        }
    }

    /// Render the category filter tabs
    fn render_category_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for category_id in CATEGORY_IDS {
                let is_selected = match &self.analysis_selected_category {
                    None => *category_id == "all",
                    Some(cat) => cat == *category_id,
                };

                // Get translated category name
                let display_name = match *category_id {
                    "all" => t!("analysis.category_all"),
                    "Filters" => t!("analysis.category_filters"),
                    "Statistics" => t!("analysis.category_statistics"),
                    "AFR" => t!("analysis.category_afr"),
                    "Derived" => t!("analysis.category_derived"),
                    _ => std::borrow::Cow::Borrowed(*category_id),
                };

                let text = egui::RichText::new(display_name.as_ref());
                let text = if is_selected {
                    text.strong()
                } else {
                    text.color(self.tokens.ink_muted)
                };

                let btn = egui::Button::new(text)
                    .fill(if is_selected {
                        self.tokens.bg_active
                    } else {
                        egui::Color32::TRANSPARENT
                    })
                    .corner_radius(4.0);

                if ui.add(btn).clicked() {
                    if *category_id == "all" {
                        self.analysis_selected_category = None;
                    } else {
                        self.analysis_selected_category = Some(category_id.to_string());
                    }
                }
            }
        });
    }

    /// Render the list of available analyzers
    fn render_analyzer_list(&mut self, ui: &mut egui::Ui) {
        // The file's channels as the picker shows them, with the log's own name of each
        let channels = self
            .selected_file
            .map(|file_idx| AnalysisChannels::of(self, file_idx))
            .unwrap_or_default();

        // Collect analyzer info upfront to avoid borrow issues
        let analyzer_infos: Vec<AnalyzerInfo> = self
            .analyzer_registry
            .all()
            .iter()
            .map(|a| AnalyzerInfo {
                id: a.id().to_string(),
                name: a.name().to_string(),
                description: a.description().to_string(),
                category: a.category().to_string(),
                config: a.get_config(),
            })
            .collect();

        // Filter by selected category
        let filtered_infos: Vec<&AnalyzerInfo> = analyzer_infos
            .iter()
            .filter(|info| match &self.analysis_selected_category {
                None => true, // Show all
                Some(cat) => info.category == *cat,
            })
            .collect();

        // Track actions to perform after rendering
        let mut analyzer_to_run: Option<String> = None;
        let mut analyzer_to_run_and_chart: Option<String> = None;
        let mut config_updates: Vec<(String, AnalyzerConfig)> = Vec::new();
        let mut result_to_add: Option<usize> = None;
        let mut result_to_remove: Option<usize> = None;
        let mut card_to_toggle: Option<String> = None;

        egui::ScrollArea::vertical()
            .id_salt("analysis_panel_scroll")
            .show(ui, |ui| {
                // Results section - always visible at top if there are results
                if let Some(file_idx) = self.selected_file
                    && let Some(results) = self.analysis_results.get(&file_idx)
                    && !results.is_empty()
                {
                    // Results header with count
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(t!(
                                "analysis.results_count",
                                count = results.len()
                            ))
                            .strong()
                            .heading(),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button(t!("analysis.clear_all"))
                                .on_hover_text(t!("analysis.remove_all_tooltip"))
                                .clicked()
                            {
                                // Mark for clearing
                                result_to_remove = Some(usize::MAX);
                            }
                        });
                    });

                    ui.add_space(4.0);

                    // Result cards
                    for (i, result) in results.iter().enumerate() {
                        if let Some(action) =
                            Self::render_analysis_result_with_actions(ui, result, i)
                        {
                            match action {
                                ResultAction::AddToChart => result_to_add = Some(i),
                                ResultAction::Remove => result_to_remove = Some(i),
                            }
                        }
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);
                }

                // Analyzers section header
                let category_label = match &self.analysis_selected_category {
                    None => t!("analysis.all_tools").to_string(),
                    Some(cat) => {
                        // Translate the category name
                        match cat.as_str() {
                            "Filters" => t!("analysis.category_filters").to_string(),
                            "Statistics" => t!("analysis.category_statistics").to_string(),
                            "AFR" => t!("analysis.category_afr").to_string(),
                            "Derived" => t!("analysis.category_derived").to_string(),
                            _ => cat.clone(),
                        }
                    }
                };

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} ({})",
                            category_label,
                            filtered_infos.len()
                        ))
                        .strong()
                        .heading(),
                    );
                });

                ui.add_space(4.0);

                if filtered_infos.is_empty() {
                    ui.label(
                        egui::RichText::new(t!("analysis.no_analyzers"))
                            .color(self.tokens.ink_subtle),
                    );
                } else {
                    // Render analyzer cards
                    for info in filtered_infos {
                        let open = self.analysis_open_card.as_deref() == Some(info.id.as_str());
                        let (action, config) =
                            Self::render_analyzer_card_with_config(ui, info, &channels, open);
                        // A changed config goes to the registry before a run reads it
                        if let Some(config) = config {
                            config_updates.push((info.id.clone(), config));
                        }
                        if let Some(action) = action {
                            let id = info.id.clone();
                            match action {
                                AnalyzerAction::Toggle => {
                                    card_to_toggle = Some(id);
                                }
                                AnalyzerAction::Run => {
                                    analyzer_to_run = Some(id);
                                }
                                AnalyzerAction::RunAndChart => {
                                    analyzer_to_run_and_chart = Some(id);
                                }
                            }
                        }
                    }
                }
            });

        // Handle deferred actions
        if let Some(id) = card_to_toggle {
            self.toggle_analysis_card(&id);
        }

        // Apply config updates
        for (id, config) in config_updates {
            if let Some(analyzer) = self.analyzer_registry.find_by_id_mut(&id) {
                analyzer.set_config(&config);
            }
        }

        // Run analyzer (just run, don't add to chart)
        if let Some(id) = analyzer_to_run {
            self.run_analyzer(&id);
        }

        // Run analyzer AND add to chart immediately
        if let Some(id) = analyzer_to_run_and_chart {
            self.run_analyzer_and_chart(&id);
        }

        // Add result to chart
        if let Some(idx) = result_to_add {
            self.add_analysis_result_to_chart(idx);
        }

        // Remove result(s)
        if let Some(idx) = result_to_remove
            && let Some(file_idx) = self.selected_file
            && let Some(results) = self.analysis_results.get_mut(&file_idx)
        {
            if idx == usize::MAX {
                // Clear all
                results.clear();
            } else if idx < results.len() {
                results.remove(idx);
            }
        }
    }

    /// Open an analyzer's card, or close it when it is the open one. One card is open at a
    /// time, so the window has one primary button.
    pub(crate) fn toggle_analysis_card(&mut self, id: &str) {
        self.analysis_open_card = match self.analysis_open_card.as_deref() {
            Some(open) if open == id => None,
            _ => Some(id.to_string()),
        };
    }

    /// Render a single analyzer card. Closed: the name and one line on what it is for.
    /// Open: the description, the channels, the numbers under *Advanced* and the buttons.
    /// Returns the action that was triggered, and the config when the card changed it. The
    /// two are separate, so a change is kept also in a frame with a click.
    fn render_analyzer_card_with_config(
        ui: &mut egui::Ui,
        info: &AnalyzerInfo,
        channels: &AnalysisChannels,
        open: bool,
    ) -> (Option<AnalyzerAction>, Option<AnalyzerConfig>) {
        let mut action: Option<AnalyzerAction> = None;
        let mut changed: Option<AnalyzerConfig> = None;
        let t = crate::ui::theme::current(ui.ctx());
        let mut new_config = info.config.clone();
        let param_defs = get_analyzer_params(&info.id);

        egui::Frame::NONE
            .fill(t.bg_raised)
            .stroke(egui::Stroke::new(
                stroke::STROKE_HAIRLINE,
                if open { t.line_control } else { t.line },
            ))
            .corner_radius(egui::CornerRadius::same(radius::RADIUS_MD))
            .inner_margin(egui::Margin::same(space::SPACE_3 as i8))
            .outer_margin(egui::Margin::symmetric(0, 2))
            .show(ui, |ui| {
                // The header is the whole first block: a click opens or closes the card
                let header = ui
                    .scope(|ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(if open {
                                    icon::CARET_DOWN
                                } else {
                                    icon::CARET_RIGHT
                                })
                                .color(t.ink_muted),
                            );
                            ui.label(egui::RichText::new(&info.name).strong().color(t.ink));
                        });
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(purpose(&info.id, &info.description))
                                    .small()
                                    .color(t.ink_subtle),
                            )
                            .truncate(),
                        );
                    })
                    .response;
                let header = ui
                    .interact(
                        header.rect,
                        ui.scope_id().with(("analysis_card", info.id.as_str())),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if header.clicked() {
                    action = Some(AnalyzerAction::Toggle);
                }
                if !open {
                    return;
                }

                ui.add_space(space::SPACE_2);
                ui.label(
                    egui::RichText::new(&info.description)
                        .color(t.ink_muted)
                        .small(),
                );
                ui.add_space(space::SPACE_2);

                let mut config_changed = false;

                // The channels: what the user must look at before a run
                egui::Grid::new(("analysis_channels", info.id.as_str()))
                    .num_columns(2)
                    .spacing([space::SPACE_2, space::SPACE_1])
                    .show(ui, |ui| {
                        for param in param_defs
                            .iter()
                            .filter(|p| matches!(p.param_type, ParamType::Channel))
                        {
                            let label = ui.label(
                                egui::RichText::new(&param.label)
                                    .color(t.ink_subtle)
                                    .small(),
                            );
                            if let Some(tooltip) = &param.tooltip {
                                label.on_hover_text(tooltip);
                            }
                            let value = new_config
                                .parameters
                                .get(&param.key)
                                .cloned()
                                .unwrap_or_default();
                            let at = channels.position(&value);
                            // A default such as "AFR" is the name the app shows: store the
                            // log's own name, which is what the analyzer reads
                            if let Some(at) = at
                                && channels.raw[at] != value
                            {
                                new_config
                                    .parameters
                                    .insert(param.key.clone(), channels.raw[at].clone());
                                config_changed = true;
                            }
                            let mut picker = ChannelPicker::new(
                                (info.id.as_str(), param.key.as_str()),
                                &channels.list.options,
                                at,
                            )
                            .placeholder(t!("analysis.pick_channel"))
                            .width(220.0);
                            if at.is_none() && !value.is_empty() {
                                picker = picker.stored(value);
                            }
                            if let Some(Picked::Channel(picked)) = picker.show(ui) {
                                new_config
                                    .parameters
                                    .insert(param.key.clone(), channels.raw[picked].clone());
                                config_changed = true;
                            }
                            ui.end_row();
                        }
                    });

                // The numbers have working defaults, so they are one step away
                let numbers: Vec<&ParamDef> = param_defs
                    .iter()
                    .filter(|p| !matches!(p.param_type, ParamType::Channel))
                    .collect();
                if !numbers.is_empty() {
                    ui.add_space(space::SPACE_1);
                    let summary = numbers
                        .iter()
                        .map(|p| format!("{} {}", p.label, param_text(&info.id, p, &new_config)))
                        .collect::<Vec<_>>()
                        .join(" \u{00B7} ");
                    Section::new("analysis.advanced", t!("analysis.advanced"))
                        .summary(summary)
                        .show(ui, |ui| {
                            egui::Grid::new(("analysis_numbers", info.id.as_str()))
                                .num_columns(2)
                                .spacing([space::SPACE_2, space::SPACE_1])
                                .show(ui, |ui| {
                                    for param in &numbers {
                                        let label = ui.label(
                                            egui::RichText::new(&param.label)
                                                .color(t.ink_subtle)
                                                .small(),
                                        );
                                        if let Some(tooltip) = &param.tooltip {
                                            label.on_hover_text(tooltip);
                                        }
                                        if number_param(ui, &info.id, param, &mut new_config) {
                                            config_changed = true;
                                        }
                                        ui.end_row();
                                    }
                                });
                        });
                }

                ui.add_space(space::SPACE_2);

                // Why the run is off, on the screen, and the two buttons
                let block = missing_channel(&new_config, &param_defs, channels);
                if let Some(reason) = &block {
                    ui.label(
                        egui::RichText::new(format!("{} {reason}", Status::Warning.icon()))
                            .small()
                            .color(t.ink_muted),
                    );
                    ui.add_space(space::SPACE_1);
                }
                // A fixed height: `with_layout` alone takes all the height that is left, which
                // put a blank gap between the card's content and its buttons
                let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
                let layout = egui::Layout::right_to_left(egui::Align::Center);
                ui.allocate_ui_with_layout(row, layout, |ui| {
                    let reason = block.clone().unwrap_or_default();
                    // "Run & Chart" (primary): the result goes on the chart at once
                    if components::disabled_reason(ui, block.is_none(), reason.as_str(), |ui| {
                        components::button(ui, Kind::Primary, None, t!("analysis.run_and_chart"))
                    })
                    .on_hover_text(t!("analysis.run_add_tooltip"))
                    .clicked()
                    {
                        action = Some(AnalyzerAction::RunAndChart);
                    }
                    // "Run": the result is listed, for the chart later
                    if components::disabled_reason(ui, block.is_none(), reason.as_str(), |ui| {
                        components::button(ui, Kind::Secondary, None, t!("analysis.run"))
                    })
                    .on_hover_text(t!("analysis.run_tooltip"))
                    .clicked()
                    {
                        action = Some(AnalyzerAction::Run);
                    }
                });

                if config_changed {
                    changed = Some(new_config.clone());
                }
            });

        (action, changed)
    }

    /// Render an analysis result with Add to Chart and Remove buttons
    fn render_analysis_result_with_actions(
        ui: &mut egui::Ui,
        result: &AnalysisResult,
        _index: usize,
    ) -> Option<ResultAction> {
        let mut action: Option<ResultAction> = None;
        let t = crate::ui::theme::current(ui.ctx());

        egui::Frame::NONE
            .fill(t.bg_raised)
            .corner_radius(6)
            .inner_margin(8.0)
            .outer_margin(egui::Margin::symmetric(0, 2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(&result.name).strong());
                            if !result.unit.is_empty() {
                                ui.label(
                                    egui::RichText::new(format!("({})", result.unit))
                                        .color(t.ink_subtle)
                                        .small(),
                                );
                            }
                        });

                        // Show basic stats about the result
                        if !result.values.is_empty() {
                            let min = result.values.iter().cloned().fold(f64::INFINITY, f64::min);
                            let max = result
                                .values
                                .iter()
                                .cloned()
                                .fold(f64::NEG_INFINITY, f64::max);
                            let mean: f64 =
                                result.values.iter().sum::<f64>() / result.values.len() as f64;

                            ui.label(
                                egui::RichText::new(format!(
                                    "Min: {:.2}  Max: {:.2}  Mean: {:.2}  ({} pts)",
                                    min,
                                    max,
                                    mean,
                                    result.values.len()
                                ))
                                .color(t.ink_subtle)
                                .small(),
                            );
                        }
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Remove button
                        if ui
                            .small_button("x")
                            .on_hover_text(t!("analysis.remove_result_tooltip"))
                            .clicked()
                        {
                            action = Some(ResultAction::Remove);
                        }

                        ui.add_space(4.0);

                        // Add to chart button
                        if ui
                            .button(t!("analysis.add_chart"))
                            .on_hover_text(t!("analysis.add_to_chart_result"))
                            .clicked()
                        {
                            action = Some(ResultAction::AddToChart);
                        }
                    });
                });
            });

        action
    }

    /// Add an analysis result to the chart as a computed channel
    fn add_analysis_result_to_chart(&mut self, result_index: usize) {
        let file_idx = match self.selected_file {
            Some(idx) => idx,
            None => return,
        };

        let tab_idx = match self.active_tab {
            Some(idx) => idx,
            None => return,
        };

        // Get the result
        let result = match self.analysis_results.get(&file_idx) {
            Some(results) => match results.get(result_index) {
                Some(r) => r.clone(),
                None => return,
            },
            None => return,
        };

        // The chart must be this file's and have room, checked before the computed channel
        // is made: a refused add must not leave a new channel behind on every click.
        if self.tabs[tab_idx].file_index != file_idx {
            self.show_toast_warning(&t!("toast.channel_from_active_tab"));
            return;
        }
        if let Err(reason) = self.computed_chart_place(tab_idx) {
            self.show_chart_full(&reason);
            return;
        }

        // Create a computed channel from the result
        let template = ComputedChannelTemplate::new(
            result.name.clone(),
            format!("_analysis_result_{}", result_index), // Placeholder formula
            result.unit.clone(),
            format!("Analysis result: {}", result.metadata.algorithm),
        );

        let mut computed = ComputedChannel::from_template(template);
        computed.cached_data = Some(result.values.clone());
        computed.source = crate::computed::ComputedSource::Analysis;

        // Add to file's computed channels, then to the chart on the shared path
        let computed_channels = self.file_computed_channels.entry(file_idx).or_default();
        computed_channels.push(computed);
        let computed_idx = computed_channels.len() - 1;
        match self.add_computed_to_chart(file_idx, computed_idx) {
            Ok(()) => self.show_toast_success(&t!("toast.added_to_chart", name = result.name)),
            Err(reason) => self.show_chart_full(&reason),
        }
    }

    /// Run an analyzer by its ID
    fn run_analyzer(&mut self, analyzer_id: &str) {
        let file_idx = match self.selected_file {
            Some(idx) => idx,
            None => {
                self.show_toast_error(&t!("toast.no_file_selected"));
                return;
            }
        };

        // Get the log data
        let log = match self.files.get(file_idx) {
            Some(file) => &file.log,
            None => {
                self.show_toast_error(&t!("toast.file_not_found"));
                return;
            }
        };

        // Find and run the analyzer
        // We need to clone the analyzer to avoid borrow issues
        let analyzer_clone: Option<Box<dyn Analyzer>> = self
            .analyzer_registry
            .find_by_id(analyzer_id)
            .map(|a| a.clone_box());

        if let Some(analyzer) = analyzer_clone {
            match analyzer.analyze(log) {
                Ok(result) => {
                    let result_name = result.name.clone();
                    self.analysis_results
                        .entry(file_idx)
                        .or_default()
                        .push(result);
                    self.show_toast_success(&t!("toast.analysis_complete", name = result_name));
                }
                Err(e) => {
                    self.show_toast_error(&t!("toast.analysis_failed", error = e.to_string()));
                }
            }
        } else {
            self.show_toast_error(&t!("toast.analyzer_not_found", id = analyzer_id));
        }
    }

    /// Run an analyzer and immediately add the result to the chart
    fn run_analyzer_and_chart(&mut self, analyzer_id: &str) {
        let file_idx = match self.selected_file {
            Some(idx) => idx,
            None => {
                self.show_toast_error(&t!("toast.no_file_selected"));
                return;
            }
        };

        // Get the log data
        let log = match self.files.get(file_idx) {
            Some(file) => &file.log,
            None => {
                self.show_toast_error(&t!("toast.file_not_found"));
                return;
            }
        };

        // Find and run the analyzer
        let analyzer_clone: Option<Box<dyn Analyzer>> = self
            .analyzer_registry
            .find_by_id(analyzer_id)
            .map(|a| a.clone_box());

        if let Some(analyzer) = analyzer_clone {
            match analyzer.analyze(log) {
                Ok(result) => {
                    let result_name = result.name.clone();

                    // Add to results
                    self.analysis_results
                        .entry(file_idx)
                        .or_default()
                        .push(result);

                    // Get the index of the result we just added
                    let result_idx = self
                        .analysis_results
                        .get(&file_idx)
                        .map(|r| r.len().saturating_sub(1))
                        .unwrap_or(0);

                    // Immediately add to chart; it reports the add or the refusal itself
                    let _ = result_name;
                    self.add_analysis_result_to_chart(result_idx);
                }
                Err(e) => {
                    self.show_toast_error(&t!("toast.analysis_failed", error = e.to_string()));
                }
            }
        } else {
            self.show_toast_error(&t!("toast.analyzer_not_found", id = analyzer_id));
        }
    }
}

/// Actions that can be triggered by analyzer card
enum AnalyzerAction {
    /// Open the card, or close it when it is open
    Toggle,
    Run,
    RunAndChart,
}

/// Actions for analysis results
enum ResultAction {
    AddToChart,
    Remove,
}

/// Get parameter definitions for a specific analyzer
fn get_analyzer_params(analyzer_id: &str) -> Vec<ParamDef> {
    match analyzer_id {
        // ============== Filters ==============
        "moving_average" => vec![
            ParamDef {
                key: "channel".to_string(),
                label: "Channel:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Any numeric channel to smooth".to_string()),
            },
            ParamDef {
                key: "window_size".to_string(),
                label: "Window:".to_string(),
                param_type: ParamType::Integer { min: 2, max: 100 },
                tooltip: Some("Number of samples to average (larger = smoother)".to_string()),
            },
        ],
        "exponential_moving_average" => vec![
            ParamDef {
                key: "channel".to_string(),
                label: "Channel:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Any numeric channel to smooth".to_string()),
            },
            ParamDef {
                key: "alpha".to_string(),
                label: "Alpha:".to_string(),
                param_type: ParamType::Float { min: 0.01, max: 1.0 },
                tooltip: Some("Smoothing factor: 0.1 = very smooth, 0.5 = moderate, 0.9 = responsive".to_string()),
            },
        ],
        "median_filter" => vec![
            ParamDef {
                key: "channel".to_string(),
                label: "Channel:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Channel with spike noise to remove".to_string()),
            },
            ParamDef {
                key: "window_size".to_string(),
                label: "Window:".to_string(),
                param_type: ParamType::Integer { min: 3, max: 51 },
                tooltip: Some("Must be odd number. Larger = removes wider spikes".to_string()),
            },
        ],
        "butterworth_lowpass" => vec![
            ParamDef {
                key: "channel".to_string(),
                label: "Channel:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Channel to filter. Common: RPM, MAP, TPS, AFR, Knock".to_string()),
            },
            ParamDef {
                key: "cutoff_normalized".to_string(),
                label: "Cutoff:".to_string(),
                param_type: ParamType::Float { min: 0.01, max: 0.49 },
                tooltip: Some("Normalized cutoff (0-0.5). 0.1 = 10% of sample rate. Lower = more smoothing".to_string()),
            },
            ParamDef {
                key: "order".to_string(),
                label: "Order:".to_string(),
                param_type: ParamType::Integer { min: 1, max: 8 },
                tooltip: Some("Filter order (1-8). Higher = sharper cutoff but more ringing. 2-4 recommended".to_string()),
            },
        ],
        "butterworth_highpass" => vec![
            ParamDef {
                key: "channel".to_string(),
                label: "Channel:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Channel to remove DC/drift from. Common: Knock sensor, vibration data".to_string()),
            },
            ParamDef {
                key: "cutoff_normalized".to_string(),
                label: "Cutoff:".to_string(),
                param_type: ParamType::Float { min: 0.01, max: 0.49 },
                tooltip: Some("Normalized cutoff (0-0.5). Frequencies below this are removed".to_string()),
            },
            ParamDef {
                key: "order".to_string(),
                label: "Order:".to_string(),
                param_type: ParamType::Integer { min: 1, max: 8 },
                tooltip: Some("Filter order (1-8). Higher = sharper cutoff. 2-4 recommended".to_string()),
            },
        ],

        // ============== Statistics ==============
        "descriptive_stats" => vec![ParamDef {
            key: "channel".to_string(),
            label: "Channel:".to_string(),
            param_type: ParamType::Channel,
            tooltip: Some("Any channel to compute min/max/mean/stdev statistics".to_string()),
        }],
        "correlation" => vec![
            ParamDef {
                key: "channel_x".to_string(),
                label: "Channel X:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("First channel (e.g., RPM, TPS, MAP)".to_string()),
            },
            ParamDef {
                key: "channel_y".to_string(),
                label: "Channel Y:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Second channel to correlate (e.g., AFR, Fuel Trim)".to_string()),
            },
        ],
        "rate_of_change" => vec![
            ParamDef {
                key: "channel".to_string(),
                label: "Channel:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Channel to differentiate. Common: RPM (acceleration), TPS (throttle rate)".to_string()),
            },
            ParamDef {
                key: "time_based".to_string(),
                label: "Per second:".to_string(),
                param_type: ParamType::Boolean,
                tooltip: Some("If checked, rate is per second. Otherwise, per sample".to_string()),
            },
        ],

        // ============== AFR Analysis ==============
        "fuel_trim_drift" => vec![
            ParamDef {
                key: "channel".to_string(),
                label: "Fuel Trim:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Fuel trim channel. Common names: LTFT, STFT, Long Term FT, Short Term FT, Fuel Trim, FT Bank1".to_string()),
            },
            ParamDef {
                key: "k".to_string(),
                label: "Sensitivity (k):".to_string(),
                param_type: ParamType::Float { min: 0.1, max: 10.0 },
                tooltip: Some("CUSUM slack parameter. Lower = more sensitive to small drifts. Default 2.5".to_string()),
            },
            ParamDef {
                key: "h".to_string(),
                label: "Threshold (h):".to_string(),
                param_type: ParamType::Float { min: 1.0, max: 100.0 },
                tooltip: Some("Detection threshold. Lower = faster detection, more false alarms. Default 20".to_string()),
            },
            ParamDef {
                key: "baseline_pct".to_string(),
                label: "Baseline:".to_string(),
                param_type: ParamType::Float { min: 1.0, max: 50.0 },
                tooltip: Some("% of data from start to use as baseline. Default 10%".to_string()),
            },
        ],
        "rich_lean_zone" => vec![
            ParamDef {
                key: "channel".to_string(),
                label: "AFR/Lambda:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("AFR or Lambda channel. Auto-detects unit type. Common: AFR, Lambda, Wideband O2, O2".to_string()),
            },
            ParamDef {
                key: "target".to_string(),
                label: "Target:".to_string(),
                param_type: ParamType::Float { min: 0.0, max: 20.0 },
                tooltip: Some("Target value. Set to 0 for auto-detect (AFR: 14.7, Lambda: 1.0). Or set manually.".to_string()),
            },
            ParamDef {
                key: "rich_threshold".to_string(),
                label: "Rich threshold:".to_string(),
                param_type: ParamType::Float { min: 0.0, max: 3.0 },
                tooltip: Some("Set to 0 for auto-detect (AFR: 0.5, Lambda: 0.03). Rich = below (target - threshold)".to_string()),
            },
            ParamDef {
                key: "lean_threshold".to_string(),
                label: "Lean threshold:".to_string(),
                param_type: ParamType::Float { min: 0.0, max: 3.0 },
                tooltip: Some("Set to 0 for auto-detect (AFR: 0.5, Lambda: 0.03). Lean = above (target + threshold)".to_string()),
            },
        ],
        "afr_deviation" => vec![
            ParamDef {
                key: "channel".to_string(),
                label: "AFR/Lambda:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("AFR or Lambda channel. Auto-detects unit type. Common: AFR, Lambda, Wideband O2, O2".to_string()),
            },
            ParamDef {
                key: "target".to_string(),
                label: "Target:".to_string(),
                param_type: ParamType::Float { min: 0.0, max: 20.0 },
                tooltip: Some("Target value. Set to 0 for auto-detect (AFR: 14.7, Lambda: 1.0). Or set manually.".to_string()),
            },
        ],

        // ============== Derived Calculations ==============
        "volumetric_efficiency" => vec![
            ParamDef {
                key: "rpm_channel".to_string(),
                label: "RPM:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Engine RPM channel. Common names: RPM, Engine Speed, Engine RPM".to_string()),
            },
            ParamDef {
                key: "map_channel".to_string(),
                label: "MAP (kPa):".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Manifold Absolute Pressure in kPa. Common names: MAP, Manifold Pressure, Boost".to_string()),
            },
            ParamDef {
                key: "iat_channel".to_string(),
                label: "IAT:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Intake Air Temp in °C. Common names: IAT, Intake Temp, Air Temp, ACT".to_string()),
            },
            ParamDef {
                key: "displacement_l".to_string(),
                label: "Displacement:".to_string(),
                param_type: ParamType::Float { min: 0.1, max: 10.0 },
                tooltip: Some("Engine displacement in liters. E.g., 2.0, 3.5, 5.7".to_string()),
            },
            ParamDef {
                key: "is_iat_kelvin".to_string(),
                label: "IAT in Kelvin:".to_string(),
                param_type: ParamType::Boolean,
                tooltip: Some("Check if your IAT channel is already in Kelvin (rare). Usually °C.".to_string()),
            },
        ],
        "injector_duty_cycle" => vec![
            ParamDef {
                key: "pulse_width_channel".to_string(),
                label: "Pulse Width (ms):".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Injector pulse width in milliseconds. Common names: IPW, Inj PW, Pulse Width, Fuel PW, Inj DC".to_string()),
            },
            ParamDef {
                key: "rpm_channel".to_string(),
                label: "RPM:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Engine RPM channel. Common names: RPM, Engine Speed, Engine RPM".to_string()),
            },
        ],
        "lambda_calculator" => vec![
            ParamDef {
                key: "afr_channel".to_string(),
                label: "AFR Channel:".to_string(),
                param_type: ParamType::Channel,
                tooltip: Some("Air-Fuel Ratio channel. Common names: AFR, O2, Wideband, A/F Ratio".to_string()),
            },
            ParamDef {
                key: "stoich_afr".to_string(),
                label: "Stoich AFR:".to_string(),
                param_type: ParamType::Float { min: 5.0, max: 20.0 },
                tooltip: Some("Stoichiometric AFR for your fuel. Gasoline: 14.7, E85: 9.8, E10: 14.1, Methanol: 6.4".to_string()),
            },
        ],

        _ => vec![],
    }
}

/// The channels of the analysed file for the pickers, with the log's own name of each
/// option: an analyzer reads a channel by that name.
#[derive(Default)]
struct AnalysisChannels {
    list: ChannelList,
    /// `raw[i]` is the log's own name of `list.options[i]`
    raw: Vec<String>,
}

impl AnalysisChannels {
    fn of(app: &UltraLogApp, file_idx: usize) -> Self {
        let list = app.channel_list(file_idx, false);
        let raw = match app.files.get(file_idx) {
            Some(file) => list
                .indices
                .iter()
                .map(|&i| file.log.channels[i].name())
                .collect(),
            None => Vec::new(),
        };
        Self { list, raw }
    }

    /// The option a configured name means: the log's own name first, then the name the app
    /// shows (an analyzer's default such as "AFR" is a standard name). Case is ignored.
    fn position(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        self.raw
            .iter()
            .position(|raw| raw.eq_ignore_ascii_case(name))
            .or_else(|| {
                self.list
                    .options
                    .iter()
                    .position(|option| option.name.eq_ignore_ascii_case(name))
            })
    }
}

/// One line on what an analyzer is for, shown on its closed card. A new analyzer without a
/// line of its own gets the first sentence of its description.
fn purpose(id: &str, description: &str) -> String {
    let key = format!("analysis.purpose.{id}");
    let text = t!(key.as_str());
    if text == key {
        let end = description.find(". ").map_or(description.len(), |i| i + 1);
        description[..end].to_string()
    } else {
        text.to_string()
    }
}

/// The unit shown after a number, by analyzer and parameter. `None` for a count with no
/// unit (a filter order) and for the drift limits, which are in the picked trim channel's
/// own unit (percent in one log, a multiplier in another).
fn param_unit(analyzer_id: &str, key: &str) -> Option<String> {
    let unit = match (analyzer_id, key) {
        (_, "window_size") => t!("analysis.unit.samples").to_string(),
        (_, "cutoff_normalized") => t!("analysis.unit.of_sample_rate").to_string(),
        (_, "baseline_pct") => "%".to_string(),
        (_, "target" | "rich_threshold" | "lean_threshold") => {
            t!("analysis.unit.afr_or_lambda").to_string()
        }
        (_, "displacement_l") => "L".to_string(),
        (_, "stoich_afr") => "AFR".to_string(),
        _ => return None,
    };
    Some(unit)
}

/// A number or switch as text, for the closed *Advanced* line.
fn param_text(analyzer_id: &str, param: &ParamDef, config: &AnalyzerConfig) -> String {
    let stored = config.parameters.get(&param.key);
    let value = match &param.param_type {
        ParamType::Integer { min, .. } => stored
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(*min)
            .to_string(),
        ParamType::Float { min, .. } => {
            let value = stored.and_then(|s| s.parse::<f64>().ok()).unwrap_or(*min);
            format!("{value:.2}")
        }
        ParamType::Boolean => {
            if stored.and_then(|s| s.parse().ok()).unwrap_or(false) {
                t!("analysis.switch_on").to_string()
            } else {
                t!("analysis.switch_off").to_string()
            }
        }
        ParamType::Channel => stored.cloned().unwrap_or_default(),
    };
    match param_unit(analyzer_id, &param.key) {
        Some(unit) => format!("{value} {unit}"),
        None => value,
    }
}

/// The control of one number or switch. Returns whether the value changed.
fn number_param(
    ui: &mut egui::Ui,
    analyzer_id: &str,
    param: &ParamDef,
    config: &mut AnalyzerConfig,
) -> bool {
    let unit = param_unit(analyzer_id, &param.key)
        .map(|unit| format!(" {unit}"))
        .unwrap_or_default();
    let stored = config.parameters.get(&param.key);
    let changed = match &param.param_type {
        ParamType::Integer { min, max } => {
            let mut value: i32 = stored.and_then(|s| s.parse().ok()).unwrap_or(*min);
            let response = ui.add(
                egui::DragValue::new(&mut value)
                    .range(*min..=*max)
                    .speed(1)
                    .suffix(unit),
            );
            response.changed().then(|| value.to_string())
        }
        ParamType::Float { min, max } => {
            let mut value: f64 = stored.and_then(|s| s.parse().ok()).unwrap_or(*min);
            let response = ui.add(
                egui::DragValue::new(&mut value)
                    .range(*min..=*max)
                    .speed(0.01)
                    .fixed_decimals(2)
                    .suffix(unit),
            );
            response.changed().then(|| value.to_string())
        }
        ParamType::Boolean => {
            let mut value: bool = stored.and_then(|s| s.parse().ok()).unwrap_or(false);
            ui.checkbox(&mut value, "")
                .changed()
                .then(|| value.to_string())
        }
        ParamType::Channel => None,
    };
    match changed {
        Some(value) => {
            config.parameters.insert(param.key.clone(), value);
            true
        }
        None => false,
    }
}

/// Why an analyzer cannot run on this log: the first of its channels that is not picked, or
/// that the log does not have. `None` when every channel resolves. Until 4.2.0 a channel
/// that was not picked passed, and the run then failed with the analyzer's own error.
fn missing_channel(
    config: &AnalyzerConfig,
    param_defs: &[ParamDef],
    channels: &AnalysisChannels,
) -> Option<String> {
    for param in param_defs {
        if !matches!(param.param_type, ParamType::Channel) {
            continue;
        }
        let role = param.label.trim_end_matches(':');
        match config.parameters.get(&param.key).map(String::as_str) {
            None | Some("") => {
                return Some(t!("analysis.needs_channel", role = role).to_string());
            }
            Some(name) if channels.position(name).is_none() => {
                return Some(t!("analysis.channel_missing", name = name, role = role).to_string());
            }
            Some(_) => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    fn config(pairs: &[(&str, &str)]) -> AnalyzerConfig {
        AnalyzerConfig {
            id: "test".into(),
            name: "Test".into(),
            parameters: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn one_card_is_open_at_a_time() {
        let mut app = UltraLogApp::default();
        assert_eq!(app.analysis_open_card, None);
        app.toggle_analysis_card("moving_average");
        assert_eq!(app.analysis_open_card.as_deref(), Some("moving_average"));
        app.toggle_analysis_card("correlation");
        assert_eq!(app.analysis_open_card.as_deref(), Some("correlation"));
        app.toggle_analysis_card("correlation");
        assert_eq!(app.analysis_open_card, None);
    }

    #[test]
    fn every_analyzer_has_a_purpose_line_and_parameters() {
        let app = UltraLogApp::default();
        for analyzer in app.analyzer_registry.all() {
            let id = analyzer.id();
            let key = format!("analysis.purpose.{id}");
            assert_ne!(t!(key.as_str()), key, "no purpose line for {id}");
            assert!(
                !get_analyzer_params(id).is_empty(),
                "no parameters for {id}"
            );
        }
    }

    #[test]
    fn a_new_analyzer_gets_the_first_sentence_as_its_purpose() {
        assert_eq!(
            purpose("not_an_analyzer", "Does one thing. And then more."),
            "Does one thing."
        );
        assert_eq!(purpose("not_an_analyzer", "No full stop"), "No full stop");
    }

    #[test]
    fn a_run_is_blocked_until_every_channel_is_in_the_log() {
        let app = UltraLogApp::with_logs(&[LOG]);
        let channels = AnalysisChannels::of(&app, 0);
        let raw = channels.raw[0].clone();
        let params = get_analyzer_params("correlation");

        // Nothing picked: the first channel is named
        let block = missing_channel(&config(&[]), &params, &channels).unwrap();
        assert_eq!(block, t!("analysis.needs_channel", role = "Channel X"));
        // One picked, one that this log does not have
        let block = missing_channel(
            &config(&[("channel_x", &raw), ("channel_y", "No Such Channel")]),
            &params,
            &channels,
        )
        .unwrap();
        assert_eq!(
            block,
            t!(
                "analysis.channel_missing",
                name = "No Such Channel",
                role = "Channel Y"
            )
        );
        // Both in the log, in any case
        let upper = raw.to_uppercase();
        assert_eq!(
            missing_channel(
                &config(&[("channel_x", &raw), ("channel_y", &upper)]),
                &params,
                &channels
            ),
            None
        );
    }

    #[test]
    fn a_shown_name_resolves_to_the_logs_own_name() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        app.field_normalization = true;
        app.custom_normalizations.insert(
            app.files[0].log.channels[0].name().to_lowercase(),
            "My Name".into(),
        );
        let channels = AnalysisChannels::of(&app, 0);
        let at = channels.position("my name").unwrap();
        assert_eq!(channels.raw[at], app.files[0].log.channels[0].name());
        assert_eq!(channels.position(""), None);
    }

    #[test]
    fn numbers_carry_their_units() {
        let params = get_analyzer_params("moving_average");
        let window = params.iter().find(|p| p.key == "window_size").unwrap();
        let text = param_text("moving_average", window, &config(&[("window_size", "7")]));
        assert_eq!(text, format!("7 {}", t!("analysis.unit.samples")));
        assert_eq!(param_unit("fuel_trim_drift", "k"), None);
        assert_eq!(
            param_unit("volumetric_efficiency", "displacement_l").as_deref(),
            Some("L")
        );
        // A filter order is a count without a unit
        assert_eq!(param_unit("butterworth_lowpass", "order"), None);
    }

    #[test]
    fn the_window_draws_closed_and_with_a_card_open() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        app.selected_file = Some(0);
        app.show_analysis_panel = true;
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        for open in [None, Some("volumetric_efficiency"), Some("correlation")] {
            app.analysis_open_card = open.map(str::to_string);
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    app.render_analysis_panel(ui.ctx())
                });
                out.textures_delta.clear();
            }
        }
        assert!(app.show_analysis_panel);
    }
}

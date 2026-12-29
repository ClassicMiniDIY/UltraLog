//! Menu bar UI components (File, Edit, View, Help menus and the theme menu).
//!
//! Every item with a keyboard shortcut shows it at its right edge, in the platform's own
//! form, from `ui::shortcuts`. A disabled item gives its reason on hover.

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::state::{ActivePanel, ActiveTool, LoadingState, ToolGroup};
use crate::ui::components::icon;
use crate::ui::shortcuts::{self, Shortcut};
use crate::ui::theme;

/// Width of the theme menu, enough for the four stop names under the slider.
const THEME_MENU_WIDTH: f32 = 280.0;

impl UltraLogApp {
    /// Render the application menu bar
    pub fn render_menu_bar(&mut self, ui: &mut egui::Ui) {
        // Pre-compute scaled font sizes for use in closures

        egui::MenuBar::new().ui(ui, |ui| {
            // File menu
            ui.menu_button(t!("menu.file"), |ui| {
                ui.set_min_width(180.0);

                let is_loading = matches!(self.loading_state, LoadingState::Loading(_));

                // Open file option
                if ui
                    .add_enabled(
                        !is_loading,
                        shortcuts::menu_button(t!("menu.open_log_file"), Shortcut::Open),
                    )
                    .clicked()
                {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(t!("files.filter_logs"), crate::state::SUPPORTED_EXTENSIONS)
                        .pick_file()
                    {
                        self.start_loading_file(path);
                    }
                    ui.close();
                }

                // Open recent (A3)
                ui.add_enabled_ui(!self.recent_files.is_empty(), |ui| {
                    ui.menu_button(t!("menu.open_recent"), |ui| {
                        ui.set_min_width(260.0);
                        self.render_recent_files(ui, true);
                    })
                    .response
                    .on_disabled_hover_text(t!("recent.none"));
                });

                // Attach a TunerStudio tune to the active tab's log (tune design T7)
                if ui
                    .add_enabled(
                        self.active_tab.is_some(),
                        egui::Button::new(t!("tune.open")),
                    )
                    .clicked()
                {
                    self.open_tune_dialog();
                    ui.close();
                }

                // Compare the active tab with another log (issue #98)
                if let Some(tab_idx) = self.active_tab {
                    ui.add_enabled_ui(!is_loading, |ui| {
                        ui.menu_button(t!("compare.compare_with"), |ui| {
                            let tab = &self.tabs[tab_idx];
                            let tab_file = tab.file_index;
                            let can_add = tab.next_role().is_some();
                            let comparing = tab.is_comparing();
                            // A compared log shows its letter; picking it again stops comparing
                            // with it, picking another file adds it
                            let rows: Vec<(usize, String, Option<&'static str>)> = self
                                .files
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| *i != tab_file)
                                .map(|(i, f)| {
                                    (i, f.name.clone(), tab.other(i).map(|o| o.role.letter()))
                                })
                                .collect();
                            let mut toggle: Option<(usize, bool)> = None;
                            for (i, name, letter) in rows {
                                let label = match letter {
                                    Some(l) => format!("{l} · {name}"),
                                    None => name,
                                };
                                let on = letter.is_some();
                                if ui
                                    .add_enabled(on || can_add, egui::Button::selectable(on, label))
                                    .clicked()
                                {
                                    toggle = Some((i, on));
                                }
                            }
                            ui.separator();
                            if ui
                                .add_enabled(can_add, egui::Button::new(t!("compare.open_file")))
                                .clicked()
                            {
                                ui.close();
                                self.pick_compare_file(tab_idx);
                            }
                            if comparing && ui.button(t!("compare.stop")).clicked() {
                                self.choose_compare_file(tab_idx, None);
                                ui.close();
                            }
                            if let Some((file, on)) = toggle {
                                if on {
                                    self.remove_compare_file(tab_idx, file);
                                } else {
                                    self.add_compare_log(tab_idx, file);
                                }
                                self.set_active_tool(ActiveTool::LogViewer);
                                ui.close();
                            }
                        });
                    });
                }

                ui.separator();

                // Close current tab
                let has_tabs = !self.tabs.is_empty();
                if ui
                    .add_enabled(
                        has_tabs,
                        shortcuts::menu_button(t!("menu.close_tab"), Shortcut::CloseTab),
                    )
                    .on_disabled_hover_text(t!("tools.needs_log"))
                    .clicked()
                {
                    if let Some(tab_idx) = self.active_tab {
                        self.close_tab(tab_idx);
                    }
                    ui.close();
                }

                ui.separator();

                // Export opens the ExportDialog for the active tool
                let available = self.export_availability();
                let export = ui.add_enabled(
                    available.is_ok(),
                    shortcuts::menu_button(t!("menu.export_ellipsis"), Shortcut::Export),
                );
                let export = match available {
                    Ok(()) => export,
                    Err(block) => export.on_disabled_hover_text(block.text()),
                };
                if export.clicked() {
                    self.show_export_dialog = true;
                    ui.close();
                }
            });

            // Edit menu: the actions that until 4.2.0 had a key and no menu item
            ui.menu_button(t!("menu.edit"), |ui| {
                ui.set_min_width(220.0);
                let has_tab = self.active_tab.is_some();
                let needs_log = t!("tools.needs_log");

                if ui
                    .add_enabled(
                        self.undo.is_some(),
                        shortcuts::menu_button(t!("menu.undo"), Shortcut::Undo),
                    )
                    .on_disabled_hover_text(t!("menu.nothing_to_undo"))
                    .clicked()
                {
                    self.undo_last();
                    ui.close();
                }

                ui.separator();

                if ui
                    .add_enabled(
                        has_tab,
                        shortcuts::menu_button(t!("menu.find"), Shortcut::Find),
                    )
                    .on_disabled_hover_text(needs_log.clone())
                    .clicked()
                {
                    // The field takes the focus on the next frame (see focus_find_next_frame)
                    ui.close();
                    self.focus_find_next_frame(ui.ctx());
                }
                let has_formula = self
                    .active_tab
                    .and_then(|i| self.tabs.get(i))
                    .is_some_and(|tab| !tab.find.formula.trim().is_empty());
                let no_formula = if has_tab {
                    t!("menu.find_first")
                } else {
                    needs_log.clone()
                };
                for (key, shortcut, forward) in [
                    ("menu.find_next", Shortcut::FindNext, true),
                    ("menu.find_previous", Shortcut::FindPrevious, false),
                ] {
                    if ui
                        .add_enabled(has_formula, shortcuts::menu_button(t!(key), shortcut))
                        .on_disabled_hover_text(no_formula.clone())
                        .clicked()
                    {
                        self.set_active_tool(ActiveTool::LogViewer);
                        self.find_step(forward);
                        ui.close();
                    }
                }

                ui.separator();

                if ui
                    .add_enabled(
                        has_tab,
                        shortcuts::menu_button(t!("menu.add_marker"), Shortcut::AddMarker),
                    )
                    .on_disabled_hover_text(needs_log)
                    .clicked()
                {
                    self.set_active_tool(ActiveTool::LogViewer);
                    self.add_marker_here();
                    ui.close();
                }
            });

            // View menu - tools by group, panels, the Track Map and the Laps window
            ui.menu_button(t!("menu.view"), |ui| {
                ui.set_min_width(240.0);
                let subtle = self.tokens.ink_subtle;
                let heading = |ui: &mut egui::Ui, text: String| {
                    ui.label(
                        egui::RichText::new(text.to_uppercase())
                            .text_style(crate::ui::fonts::text_style(
                                crate::ui::fonts::style::OVERLINE,
                            ))
                            .color(subtle),
                    );
                };

                // Tools, under the tool row's three headings
                for (g, group) in ToolGroup::ALL.into_iter().enumerate() {
                    if g > 0 {
                        ui.add_space(crate::ui::theme::tokens::space::SPACE_1);
                    }
                    heading(ui, group.label());
                    for tool in group.tools() {
                        if ui
                            .add(
                                egui::Button::selectable(self.active_tool == tool, tool.label())
                                    .shortcut_text(Shortcut::Tool(tool).text()),
                            )
                            .on_hover_text(crate::ui::tool_switcher::tool_tooltip(tool))
                            .clicked()
                        {
                            self.set_active_tool(tool);
                            ui.close();
                        }
                    }
                }

                ui.separator();

                // Panel navigation
                heading(ui, t!("menu.side_panel").to_string());
                for panel in ActivePanel::ALL {
                    if ui
                        .add(
                            egui::Button::selectable(
                                self.active_panel == panel,
                                panel.label(self.active_tool),
                            )
                            .shortcut_text(Shortcut::Panel(panel).text()),
                        )
                        .clicked()
                    {
                        self.open_panel(panel);
                        ui.close();
                    }
                }

                ui.separator();

                // Track Map (C4) and Laps (D-6)
                let map = self.track_map_block();
                let map_item = ui.add_enabled(
                    map.is_none(),
                    egui::Button::selectable(self.track_map_shown(), t!("track_map.title")),
                );
                let map_item = match map {
                    Some(reason) => map_item.on_disabled_hover_text(reason),
                    None => map_item,
                };
                if map_item.clicked() {
                    self.toggle_track_map();
                    ui.close();
                }
                if ui
                    .add_enabled(
                        self.can_reopen_tab(),
                        shortcuts::menu_button(t!("menu.reopen_tab"), Shortcut::ReopenTab),
                    )
                    .on_disabled_hover_text(t!("menu.reopen_tab_none"))
                    .clicked()
                {
                    self.reopen_closed_tab();
                    ui.close();
                }
                if ui
                    .add_enabled(
                        self.active_tab.is_some(),
                        egui::Button::selectable(self.laps.open, t!("laps.title")),
                    )
                    .on_disabled_hover_text(t!("tools.needs_log"))
                    .clicked()
                {
                    self.laps.open = !self.laps.open;
                    ui.close();
                }

                ui.separator();

                // Chart grid toggle
                let old_show_grid = self.show_grid;
                ui.checkbox(
                    &mut self.show_grid,
                    egui::RichText::new(t!("menu.show_grid")).text_style(egui::TextStyle::Body),
                );
                if self.show_grid != old_show_grid {
                    self.user_settings.show_grid = self.show_grid;
                    if let Err(e) = self.user_settings.save() {
                        self.show_toast_error(&t!("toast.failed_to_save", error = e));
                    }
                }
            });

            // Help menu
            ui.menu_button(t!("menu.help"), |ui| {
                ui.set_min_width(200.0);

                if shortcuts::menu_item(ui, t!("menu.keyboard_shortcuts"), Shortcut::Help).clicked()
                {
                    self.show_shortcuts = true;
                    ui.close();
                }

                if ui.button(t!("menu.what_moved")).clicked() {
                    self.show_what_moved = true;
                    ui.close();
                }

                if ui.button(t!("menu.documentation")).clicked() {
                    let _ = open::that("https://github.com/ClassicMiniDIY/UltraLog/wiki");
                    ui.close();
                }

                if ui.button(t!("menu.report_issue")).clicked() {
                    let _ = open::that("https://github.com/ClassicMiniDIY/UltraLog/issues");
                    ui.close();
                }

                ui.separator();

                if ui.button(t!("menu.support_development")).clicked() {
                    let _ = open::that("https://github.com/sponsors/ClassicMiniDIY");
                    ui.close();
                }

                ui.separator();

                // Check for Updates
                let is_checking = matches!(
                    self.update_state,
                    crate::updater::UpdateState::Checking
                        | crate::updater::UpdateState::Downloading
                );
                let button_text = if is_checking {
                    t!("menu.checking_for_updates")
                } else {
                    t!("menu.check_for_updates")
                };

                if ui
                    .add_enabled(!is_checking, egui::Button::new(button_text))
                    .clicked()
                {
                    self.start_update_check();
                    ui.close();
                }

                ui.separator();

                if ui.button(t!("menu.about")).clicked() {
                    self.show_about = true;
                    ui.close();
                }

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(t!(
                            "menu.version",
                            version = env!("CARGO_PKG_VERSION")
                        ))
                        .color(self.tokens.ink_subtle),
                    );
                });
            });

            // Theme menu: the Ultra intensity control from Settings → Display, labelled with
            // the current level. Clicks inside must not close it, or the slider and the stop
            // labels could not be used.
            let theme_label = format!(
                "{} {}",
                icon::MOON_STARS,
                theme::intensity_name(self.ultra_intensity)
            );
            egui::containers::menu::MenuButton::new(theme_label)
                .config(
                    egui::containers::menu::MenuConfig::find(ui)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                )
                .ui(ui, |ui| {
                    ui.set_width(THEME_MENU_WIDTH);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    self.render_intensity_control(ui);
                });
        });
    }
}

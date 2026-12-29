//! Files panel - file management, loading, and file list.
//!
//! The empty state is the DropZone (`design/design-system/components/DropZone/README.md`): a
//! dashed `line_control` border on `bg_panel` with the perspective floor rising from the bottom
//! edge, a Saira italic title, one primary "Select a file" and the extensions in mono. While a
//! file is dragged over the window the border goes solid `cyan` on `cyan_soft`.

use eframe::egui::{self, Align2, CornerRadius, FontId, Rect, RichText, Stroke, StrokeKind};
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::state::{FailedLoad, LoadingState, SUPPORTED_EXTENSIONS, TimeUnit};
use crate::ui::components::{self, Kind, Status, icon};
use crate::ui::fonts::{self, style};
use crate::ui::theme::{
    paint,
    tokens::{radius, space, stroke},
};

impl UltraLogApp {
    /// Render the files panel content (called from side_panel.rs)
    pub fn render_files_panel_content(&mut self, ui: &mut egui::Ui) {
        // Show loading indicator
        if let LoadingState::Loading(filename) = &self.loading_state {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t!("files.loading", filename = filename));
            });
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
        }

        self.render_failed_loads(ui);

        let is_loading = matches!(self.loading_state, LoadingState::Loading(_));

        // File list (if any files loaded)
        if !self.files.is_empty() {
            self.render_file_list(ui);

            ui.add_space(10.0);

            // Add more files button
            ui.add_enabled_ui(!is_loading, |ui| {
                self.render_add_file_button(ui);
            });
        } else if self.shows_no_file() {
            // The central panel shows the drop target; a second one here would only repeat it
            ui.label(RichText::new(t!("files.none_open")).color(self.tokens.ink_muted));
        } else if !is_loading {
            self.render_drop_zone_card(ui);
        }
    }

    /// One card per file that did not load (E2): the name, the loader's reason and what to
    /// do next. A card stays until it is dismissed or the file is tried again.
    fn render_failed_loads(&mut self, ui: &mut egui::Ui) {
        enum Act {
            Retry,
            Copy,
            Report,
            Dismiss,
        }
        let mut act = None;
        for (index, failed) in self.failed_loads.iter().enumerate() {
            let lead = t!("files.failed.title", name = failed.name.as_str());
            ui.push_id(("failed_load", index), |ui| {
                components::notice_inline(ui, Status::Danger, &lead, &failed.reason, |ui| {
                    let sm = |ui: &mut egui::Ui, kind, glyph, key: &str| {
                        components::button_sm(ui, kind, Some(glyph), t!(key)).clicked()
                    };
                    if sm(
                        ui,
                        Kind::Secondary,
                        icon::ARROW_CLOCKWISE,
                        "files.failed.retry",
                    ) {
                        act = Some((index, Act::Retry));
                    }
                    if sm(ui, Kind::Ghost, icon::COPY, "files.failed.copy") {
                        act = Some((index, Act::Copy));
                    }
                    if components::button_sm(
                        ui,
                        Kind::Ghost,
                        Some(icon::ARROW_SQUARE_OUT),
                        t!("files.failed.report"),
                    )
                    .on_hover_text(t!("files.failed.report_hint"))
                    .clicked()
                    {
                        act = Some((index, Act::Report));
                    }
                    if sm(ui, Kind::Ghost, icon::X, "files.failed.dismiss") {
                        act = Some((index, Act::Dismiss));
                    }
                });
            });
            ui.add_space(space::SPACE_2);
        }
        match act {
            Some((index, Act::Retry)) => self.retry_failed_load(index),
            Some((index, Act::Copy)) => {
                let details = self.failed_loads[index].details();
                self.copy_text_noting(details, &t!("files.failed.copied"));
            }
            Some((_, Act::Report)) => {
                let _ = open::that(FailedLoad::REPORT_URL);
            }
            Some((index, Act::Dismiss)) => {
                let path = self.failed_loads[index].path.clone();
                self.drop_failed_load(&path);
            }
            None => {}
        }
    }

    /// Render the list of loaded files
    fn render_file_list(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        let mut file_to_remove: Option<usize> = None;
        let mut file_to_switch: Option<usize> = None;
        let mut time_unit_change: Option<(usize, TimeUnit)> = None;

        // Collect file info upfront to avoid borrow issues
        let file_info: Vec<(String, bool, &'static str, String, usize, usize)> = self
            .files
            .iter()
            .enumerate()
            .map(|(i, file)| {
                (
                    file.name.clone(),
                    self.selected_file == Some(i),
                    file.ecu_type.short_code(),
                    file.ecu_type.name().to_string(),
                    file.log.channels.len(),
                    file.log.record_count(),
                )
            })
            .collect();
        let assumed_units: Vec<Option<TimeUnit>> =
            self.files.iter().map(|f| f.assumed_time_unit).collect();
        let health_lines: Vec<Option<(components::Status, String)>> = self
            .files
            .iter()
            .map(|f| f.health.as_ref().map(crate::ui::health::card_line))
            .collect();
        let mut health_to_open: Option<usize> = None;
        // Laps (D-6): what is already worked out, never worked out for the card
        let laps_lines: Vec<Option<String>> = (0..self.files.len())
            .map(|i| self.laps_line(i).map(|line| line.text()))
            .collect();
        let mut laps_to_open: Option<usize> = None;
        let tune_lines: Vec<Option<(String, String, bool)>> = self
            .files
            .iter()
            .map(|f| f.tune().map(|tune| crate::ui::tune::card_line(f, tune)))
            .collect();
        let mut tune_to_detach: Option<usize> = None;

        ui.label(
            RichText::new(t!("files.loaded_files", count = file_info.len()))
                .text_style(fonts::text_style(style::LABEL))
                .color(t.ink_muted),
        );
        ui.add_space(space::SPACE_1);

        for (i, (file_name, is_selected, code, ecu_name, channel_count, data_count)) in
            file_info.iter().enumerate()
        {
            let assumed_unit = assumed_units[i];
            let border = if *is_selected { t.cyan } else { t.line };
            egui::Frame::NONE
                .fill(if *is_selected {
                    t.bg_active
                } else {
                    t.bg_raised
                })
                .stroke(Stroke::new(stroke::STROKE_HAIRLINE, border))
                .corner_radius(CornerRadius::same(radius::RADIUS_MD))
                .inner_margin(egui::Margin::symmetric(
                    space::SPACE_3 as i8,
                    space::SPACE_2 as i8,
                ))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        components::ecu_badge(ui, code).on_hover_text(ecu_name.as_str());
                        let response = ui.add(
                            egui::Label::new(RichText::new(file_name).color(if *is_selected {
                                t.ink
                            } else {
                                t.ink_muted
                            }))
                            .truncate()
                            .sense(egui::Sense::click()),
                        );
                        if response.clicked() {
                            file_to_switch = Some(i);
                        }
                        if response.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if components::icon_button(ui, icon::X, t!("files.unload")).clicked() {
                                file_to_remove = Some(i);
                            }
                        });
                    });

                    ui.label(
                        RichText::new(t!(
                            "files.file_info",
                            ecu = ecu_name,
                            channels = channel_count,
                            points = data_count
                        ))
                        .text_style(fonts::text_style(style::DATA_SM))
                        .color(t.ink_subtle),
                    );

                    // What the health checks found: the only sign of them outside the tool
                    if let Some((status, text)) = &health_lines[i] {
                        let color = match status {
                            components::Status::Warning => t.warning,
                            _ => t.ink_subtle,
                        };
                        let line = RichText::new(format!("{} {text}", status.icon()))
                            .text_style(fonts::text_style(style::DATA_SM))
                            .color(color);
                        let response = ui
                            .add(
                                egui::Label::new(line)
                                    .truncate()
                                    .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t!("health.open"));
                        if response.clicked() {
                            health_to_open = Some(i);
                        }
                    }

                    // Laps of a log with GPS: a door to the Laps window
                    if let Some(text) = &laps_lines[i] {
                        let line = RichText::new(format!("{} {text}", icon::FLAG_CHECKERED))
                            .text_style(fonts::text_style(style::DATA_SM))
                            .color(t.ink_subtle);
                        let response = ui
                            .add(
                                egui::Label::new(line)
                                    .truncate()
                                    .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(t!("laps.open_hint"));
                        if response.clicked() {
                            laps_to_open = Some(i);
                        }
                    }

                    // The tune in use (tune design T1): in the log, or opened by the user
                    if let Some((text, hover, opened)) = &tune_lines[i] {
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text)
                                        .text_style(fonts::text_style(style::DATA_SM))
                                        .color(t.ink_subtle),
                                )
                                .truncate(),
                            )
                            .on_hover_text(hover);
                            if *opened && ui.small_button(t!("tune.detach")).clicked() {
                                tune_to_detach = Some(i);
                            }
                        });
                    }

                    // The file named no time unit: say which one was used and let the user
                    // switch it (issue #80 / #95 class: a duration off by 1000x).
                    if let Some(unit) = assumed_unit {
                        ui.add_space(space::SPACE_1);
                        // Status is icon + words, never colour alone
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(components::Status::Warning.icon()).color(t.warning),
                            );
                            ui.label(
                                RichText::new(t!(
                                    "files.time_unit_note",
                                    unit = t!(crate::app::time_unit_key(unit))
                                ))
                                .text_style(fonts::text_style(style::DATA_SM))
                                .color(t.ink_muted),
                            );
                        });
                        let mut picked = unit;
                        let response = ui
                            .scope(|ui| {
                                components::segmented(
                                    ui,
                                    &mut picked,
                                    &[
                                        (TimeUnit::Seconds, TimeUnit::Seconds.label()),
                                        (TimeUnit::Milliseconds, TimeUnit::Milliseconds.label()),
                                    ],
                                )
                            })
                            .response;
                        response.on_hover_text(t!("files.time_unit_switch"));
                        if picked != unit {
                            time_unit_change = Some((i, picked));
                        }
                    }
                });

            ui.add_space(space::SPACE_1);
        }

        if let Some((index, unit)) = time_unit_change {
            self.set_assumed_time_unit(index, unit);
        }

        if let Some(index) = tune_to_detach {
            self.files[index].opened_tune = None;
        }
        if let Some(index) = laps_to_open {
            self.open_laps(index);
        }
        if let Some(index) = health_to_open {
            self.open_health(index);
        }

        // Handle deferred file switching
        if let Some(index) = file_to_switch {
            self.switch_to_file_tab(index);
        }

        if let Some(index) = file_to_remove {
            self.remove_file(index);
        }
    }

    /// Render the "Add File" button
    fn render_add_file_button(&mut self, ui: &mut egui::Ui) {
        if components::button(ui, Kind::Secondary, Some(icon::PLUS), t!("files.add_file")).clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter(t!("files.filter_logs"), crate::state::SUPPORTED_EXTENSIONS)
                .pick_file()
        {
            self.start_loading_file(path);
        }
    }

    /// Render the drop zone card for when no files are loaded
    pub(crate) fn render_drop_zone_card(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        let dragging = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());

        ui.add_space(space::SPACE_3);
        let frame = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(
            space::SPACE_4 as i8,
            space::SPACE_6 as i8,
        ));
        // Reserve slots so the fill and the floor paint under the content.
        let fill_slot = ui.painter().add(egui::Shape::Noop);
        let floor_slot = ui.painter().add(egui::Shape::Noop);
        let response = frame
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    // Upload mark: cyan ring with the upload icon
                    let size = 44.0;
                    let (mark, _) =
                        ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                    ui.painter().circle_stroke(
                        mark.center(),
                        size / 2.0 - 1.0,
                        Stroke::new(1.5, t.cyan),
                    );
                    ui.painter().text(
                        mark.center(),
                        Align2::CENTER_CENTER,
                        icon::UPLOAD_SIMPLE,
                        FontId::proportional(20.0),
                        t.cyan,
                    );

                    ui.add_space(space::SPACE_2);
                    ui.label(
                        RichText::new(t!("files.drop_file_here"))
                            .text_style(fonts::text_style(style::TITLE))
                            .family(egui::FontFamily::Name(fonts::DISPLAY_BOLD_ITALIC.into()))
                            .color(t.ink),
                    );
                    ui.add_space(space::SPACE_2);

                    if components::button(
                        ui,
                        Kind::Primary,
                        Some(icon::UPLOAD_SIMPLE),
                        t!("files.select_file"),
                    )
                    .clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter(t!("files.filter_logs"), crate::state::SUPPORTED_EXTENSIONS)
                            .pick_file()
                    {
                        self.start_loading_file(path);
                    }

                    ui.add_space(space::SPACE_3);
                    let extensions_text = SUPPORTED_EXTENSIONS
                        .iter()
                        .map(|ext| ext.to_uppercase())
                        .collect::<Vec<_>>()
                        .join(" \u{00B7} ");
                    ui.label(
                        RichText::new(extensions_text)
                            .text_style(fonts::text_style(style::DATA_SM))
                            .color(t.ink_subtle),
                    );
                });
            })
            .response;

        let rect = response.rect;
        let corner = CornerRadius::same(radius::RADIUS_LG);
        ui.painter().set(
            fill_slot,
            egui::Shape::rect_filled(
                rect,
                corner,
                if dragging { t.cyan_soft } else { t.bg_panel },
            ),
        );
        let floor = Rect::from_min_max(
            egui::pos2(rect.left() + 1.0, rect.top() + rect.height() * 0.62),
            rect.right_bottom() - egui::vec2(1.0, 1.0),
        );
        ui.painter().set(
            floor_slot,
            egui::Shape::Vec(paint::floor(floor, t.grid_floor)),
        );

        if dragging {
            ui.painter().rect_stroke(
                rect,
                corner,
                Stroke::new(stroke::STROKE_INDICATOR, t.cyan),
                StrokeKind::Inside,
            );
        } else {
            paint::dashed_rect(
                ui.painter(),
                rect.shrink(0.5),
                f32::from(radius::RADIUS_LG),
                Stroke::new(stroke::STROKE_HAIRLINE, t.line_control),
                4.0,
            );
        }
    }
}

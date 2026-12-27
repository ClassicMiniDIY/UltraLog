//! Update dialog window UI.
//!
//! Displays update information and provides download/install options.

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::ui::components;
use crate::updater::{InstallResult, UpdateInfo, UpdateState};

impl UltraLogApp {
    /// Render the update available dialog window
    pub fn render_update_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_update_dialog {
            return;
        }

        let mut open = true;
        let mut should_close = false;

        let window_response = components::window(t!("update.update_available"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_width(420.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| match &self.update_state {
                UpdateState::UpdateAvailable(info) => {
                    let info_clone = info.clone();
                    self.render_update_available(ui, info_clone, &mut should_close);
                }
                UpdateState::Downloading => {
                    self.render_downloading(ui);
                }
                UpdateState::ReadyToInstall(path) => {
                    let path_clone = path.clone();
                    self.render_ready_to_install(ui, &path_clone, &mut should_close);
                }
                UpdateState::Error(e) => {
                    let error = e.clone();
                    self.render_update_error(ui, &error, &mut should_close);
                }
                _ => {}
            });

        components::finish_window(
            ctx,
            window_response.as_ref().map(|r| &r.response),
            &mut open,
        );
        if !open || should_close {
            self.show_update_dialog = false;
            // Reset state if user dismissed without updating
            if matches!(self.update_state, UpdateState::UpdateAvailable(_)) {
                self.update_state = UpdateState::Idle;
            }
        }
    }

    fn render_update_available(
        &mut self,
        ui: &mut egui::Ui,
        info: UpdateInfo,
        should_close: &mut bool,
    ) {
        ui.vertical_centered(|ui| {
            ui.add_space(10.0);

            ui.label(
                egui::RichText::new(t!("update.new_version_available"))
                    .text_style(crate::ui::fonts::text_style(crate::ui::fonts::style::TITLE))
                    .strong(),
            );

            ui.add_space(15.0);

            // Version comparison
            ui.horizontal(|ui| {
                ui.label(t!("update.current_version"));
                ui.label(egui::RichText::new(&info.current_version).color(self.tokens.ink_muted));
            });

            ui.horizontal(|ui| {
                ui.label(t!("update.new_version"));
                ui.label(
                    egui::RichText::new(&info.new_version)
                        .color(self.tokens.success)
                        .strong(),
                );
            });

            ui.add_space(10.0);

            // A winget install updates through winget: swapping the file in place makes
            // `winget upgrade` refuse the package as modified (packaging/winget/README.md).
            let winget = crate::updater::installed_by_winget();

            // Download size (a winget copy downloads nothing here)
            if !winget {
                let size_mb = info.download_size as f64 / (1024.0 * 1024.0);
                ui.label(
                    egui::RichText::new(t!(
                        "update.download_size",
                        size = format!("{:.1}", size_mb)
                    ))
                    .color(self.tokens.ink_subtle),
                );
            }

            ui.add_space(10.0);

            // Release notes (scrollable, collapsible)
            if let Some(notes) = &info.release_notes {
                egui::CollapsingHeader::new(t!("update.release_notes"))
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(150.0)
                            .show(ui, |ui| {
                                ui.label(notes);
                            });
                    });
            }

            ui.add_space(15.0);

            // Action buttons
            if winget {
                ui.label(t!("update.winget_installed"));
                ui.add_space(5.0);
                ui.label(
                    egui::RichText::new(crate::updater::winget_upgrade_command())
                        .monospace()
                        .strong(),
                );
                ui.add_space(10.0);
            }

            ui.horizontal(|ui| {
                if winget {
                    if ui.button(t!("update.copy_command")).clicked() {
                        self.copy_text_noting(
                            crate::updater::winget_upgrade_command(),
                            &t!("update.command_copied"),
                        );
                    }
                } else if ui.button(t!("update.download_install")).clicked() {
                    self.start_update_download(info.download_url.clone());
                }

                if ui.button(t!("update.view_on_github")).clicked() {
                    let _ = open::that(&info.release_page_url);
                }

                if ui.button(t!("update.later")).clicked() {
                    *should_close = true;
                }
            });

            ui.add_space(10.0);
        });
    }

    fn render_downloading(&self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(20.0);

            ui.label(egui::RichText::new(t!("update.downloading")).heading());

            ui.add_space(15.0);

            ui.spinner();

            ui.add_space(15.0);

            ui.label(egui::RichText::new(t!("update.please_wait")).color(self.tokens.ink_subtle));

            ui.add_space(20.0);
        });
    }

    fn render_ready_to_install(
        &mut self,
        ui: &mut egui::Ui,
        path: &std::path::Path,
        should_close: &mut bool,
    ) {
        ui.vertical_centered(|ui| {
            ui.add_space(20.0);

            ui.label(
                egui::RichText::new(format!(
                    "{} {}",
                    crate::ui::components::Status::Success.icon(),
                    t!("update.download_complete")
                ))
                .heading()
                .color(self.tokens.success),
            );

            ui.add_space(15.0);

            ui.label(t!("update.install_instructions"));

            #[cfg(target_os = "windows")]
            ui.label(
                egui::RichText::new(t!("update.windows_restart")).color(self.tokens.ink_subtle),
            );

            #[cfg(target_os = "macos")]
            ui.label(egui::RichText::new(t!("update.macos_dmg")).color(self.tokens.ink_subtle));

            #[cfg(target_os = "linux")]
            ui.label(egui::RichText::new(t!("update.linux_restart")).color(self.tokens.ink_subtle));

            ui.add_space(15.0);

            ui.horizontal(|ui| {
                if ui.button(t!("update.install_now")).clicked() {
                    match crate::updater::install_update(path) {
                        InstallResult::ReadyToRestart { message } => {
                            self.show_toast_success(&message);
                            *should_close = true;
                            self.update_state = UpdateState::Idle;
                            // Request app exit so the updater script can run
                            self.should_exit_for_update = true;
                        }
                        InstallResult::ManualInstallRequired { message } => {
                            self.show_toast_success(&message);
                            *should_close = true;
                            self.update_state = UpdateState::Idle;
                        }
                        InstallResult::Error(e) => {
                            self.show_toast_error(&e);
                        }
                    }
                }

                if ui.button(t!("update.install_later")).clicked() {
                    self.show_toast(&t!("update.update_saved"));
                    *should_close = true;
                    self.update_state = UpdateState::Idle;
                }
            });

            ui.add_space(20.0);
        });
    }

    fn render_update_error(&mut self, ui: &mut egui::Ui, error: &str, should_close: &mut bool) {
        ui.vertical_centered(|ui| {
            ui.add_space(20.0);

            ui.label(
                egui::RichText::new(format!(
                    "{} {}",
                    crate::ui::components::Status::Danger.icon(),
                    t!("update.update_error")
                ))
                .heading()
                .color(self.tokens.danger),
            );

            ui.add_space(15.0);

            ui.label(error);

            ui.add_space(15.0);

            if ui.button(t!("update.close")).clicked() {
                *should_close = true;
                self.update_state = UpdateState::Idle;
            }

            ui.add_space(20.0);
        });
    }
}

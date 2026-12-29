//! Empty states (A1), recent files (A3) and the drop overlay (A4).
//!
//! `render_no_file` is what every tool shows while no log is open: the drop target, *Select a
//! file*, the recent files, one line on the tool and the ECUs UltraLog reads. `needs_setup` is
//! the second kind, for a tool that has a log but cannot draw yet: the steps to take.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, RichText};
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::state::ActiveTool;
use crate::ui::components::{self, Kind, icon};
use crate::ui::fonts::{self, style};
use crate::ui::theme::{
    self,
    tokens::{radius, space, stroke},
};

/// The most recent files kept.
pub const MAX_RECENT_FILES: usize = 10;
/// Width of the empty state's column (px).
const COLUMN_WIDTH: f32 = 520.0;

/// The ECUs and loggers UltraLog reads, as the user knows them. Brand names: not translated.
const ECU_NAMES: [&str; 17] = [
    "Haltech",
    "ECUMaster",
    "Link",
    "AiM",
    "Speeduino",
    "rusEFI",
    "MegaSquirt",
    "Emerald",
    "RomRaider",
    "MHD",
    "ME Tuner",
    "RaceChrono",
    "Torque Pro",
    "Tactrix",
    "Woolich",
    "BlueDriver",
    "DynamicEFI",
];

/// The locale key of the one line that says what a tool is for.
pub(crate) fn tool_line_key(tool: ActiveTool) -> &'static str {
    match tool {
        ActiveTool::LogViewer => "empty.tool.log_viewer",
        ActiveTool::ScatterPlot => "empty.tool.scatter",
        ActiveTool::Histogram => "empty.tool.histogram",
        ActiveTool::LambdaDelay => "empty.tool.lambda_delay",
        ActiveTool::AccelEnrich => "empty.tool.accel_enrich",
        ActiveTool::FuelCorrection => "empty.tool.fuel_correction",
        ActiveTool::Pulls => "empty.tool.pulls",
        ActiveTool::Health => "empty.tool.health",
        ActiveTool::KnockMap => "empty.tool.knock_map",
    }
}

/// One step of [`needs_setup`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupStep {
    pub done: bool,
    pub text: String,
}

impl SetupStep {
    pub fn new(done: bool, text: impl Into<String>) -> Self {
        Self {
            done,
            text: text.into(),
        }
    }
}

/// The empty state of a tool that has a log but is not set up: a title and the steps, each
/// ticked when it is done. The first step that is not done is the one to take now.
pub fn needs_setup(ui: &mut egui::Ui, title: &str, steps: &[SetupStep]) {
    let t = theme::current(ui.ctx());
    let next = steps.iter().position(|s| !s.done);
    ui.vertical_centered(|ui| {
        ui.add_space(space::SPACE_6);
        ui.label(RichText::new(title).heading().color(t.ink));
        ui.add_space(space::SPACE_2);
        for (i, step) in steps.iter().enumerate() {
            let (mark, color) = if step.done {
                (icon::CHECK_CIRCLE.to_string(), t.ink_subtle)
            } else if next == Some(i) {
                (format!("{}.", i + 1), t.ink)
            } else {
                (format!("{}.", i + 1), t.ink_muted)
            };
            ui.label(RichText::new(format!("{mark} {}", step.text)).color(color));
        }
    });
}

/// Which recent files are missing. The check runs on a worker thread: a file on a network
/// drive that does not answer can block `exists()` for seconds, and the empty state is the
/// first screen of the app.
#[derive(Clone, Default)]
pub struct MissingFiles {
    found: std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>,
    busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    checked: Option<(std::time::Instant, Vec<PathBuf>)>,
}

impl MissingFiles {
    /// How long a result is used before the files are looked at again.
    const EVERY: std::time::Duration = std::time::Duration::from_secs(3);

    /// Start a check when the last one is old or was for another list.
    fn refresh(&mut self, files: &[PathBuf], ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        let fresh = self
            .checked
            .as_ref()
            .is_some_and(|(at, list)| at.elapsed() < Self::EVERY && list == files);
        if fresh || self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        self.checked = Some((std::time::Instant::now(), files.to_vec()));
        let (found, busy, files, ctx) = (
            self.found.clone(),
            self.busy.clone(),
            files.to_vec(),
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let missing: Vec<PathBuf> = files.into_iter().filter(|p| !p.exists()).collect();
            if let Ok(mut found) = found.lock() {
                *found = missing;
            }
            busy.store(false, Ordering::Release);
            ctx.request_repaint();
        });
    }

    fn is_missing(&self, path: &Path) -> bool {
        self.found
            .lock()
            .is_ok_and(|found| found.iter().any(|p| p == path))
    }
}

/// What a click in a recent-files list asks for.
enum RecentAction {
    Open(PathBuf),
    Remove(PathBuf),
    Clear,
}

impl UltraLogApp {
    /// Put a file at the top of the recent list. Called when a file the user opened has
    /// loaded; a file opened through MCP is not listed (`loads_not_recent`).
    pub(crate) fn note_recent_file(&mut self, path: &Path) {
        // serde refuses a path that is not UTF-8, and one such entry would stop every
        // preference from being saved (a Latin-1 file name on Linux)
        if path.to_str().is_none() {
            return;
        }
        self.recent_files.retain(|p| p != path);
        self.recent_files.insert(0, path.to_path_buf());
        self.recent_files.truncate(MAX_RECENT_FILES);
    }

    pub(crate) fn remove_recent_file(&mut self, path: &Path) {
        self.recent_files.retain(|p| p != path);
    }

    /// No log is open and the tool has nothing of its own to show: the central panel shows
    /// [`render_no_file`](Self::render_no_file). A table tool keeps its table after the logs
    /// close, so it is not empty then.
    pub(crate) fn shows_no_file(&self) -> bool {
        self.files.is_empty()
            && !self
                .active_tool
                .generator_kind()
                .is_some_and(|kind| self.table_generator.table(kind).is_some())
    }

    /// The empty state with no log open (A1).
    pub(crate) fn render_no_file(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        let tool = self.active_tool;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = ui.available_width().min(COLUMN_WIDTH);
                let pad = ((ui.available_width() - width) / 2.0).max(0.0);
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.add_space(space::SPACE_6);
                        self.render_drop_zone_card(ui);
                        ui.add_space(space::SPACE_3);
                        ui.label(
                            RichText::new(format!(
                                "{} · {}",
                                tool.label(),
                                t!(tool_line_key(tool))
                            ))
                            .color(t.ink_muted),
                        );
                        if !self.recent_files.is_empty() {
                            ui.add_space(space::SPACE_4);
                            ui.label(RichText::new(t!("recent.title")).strong().color(t.ink));
                            ui.add_space(space::SPACE_1);
                            self.render_recent_files(ui, false);
                        }
                        ui.add_space(space::SPACE_4);
                        ui.label(
                            RichText::new(format!(
                                "{} {} · {}",
                                t!("empty.reads"),
                                ECU_NAMES.join(" · "),
                                t!("empty.any_csv")
                            ))
                            .small()
                            .color(t.ink_subtle),
                        );
                        ui.add_space(space::SPACE_6);
                    });
                });
            });
    }

    /// The recent files as rows, with *Clear* under them. Used by the empty state and by
    /// File → Open recent (`in_menu`: a pick closes the menu). A file that is gone is greyed
    /// and can only be removed.
    pub(crate) fn render_recent_files(&mut self, ui: &mut egui::Ui, in_menu: bool) {
        let t = self.tokens;
        let mut action = None;
        self.recent_missing.refresh(&self.recent_files, ui.ctx());
        for path in &self.recent_files {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string_lossy().to_string());
            let folder = path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let exists = !self.recent_missing.is_missing(path);
            ui.horizontal(|ui| {
                let row = egui::Button::new(RichText::new(&name).color(if exists {
                    t.ink
                } else {
                    t.ink_subtle
                }))
                .frame_when_inactive(false)
                .truncate();
                let response = ui
                    .add_enabled(exists, row)
                    .on_hover_text(path.to_string_lossy())
                    .on_disabled_hover_text(t!("recent.missing", folder = folder.as_str()));
                if response.clicked() {
                    action = Some(RecentAction::Open(path.clone()));
                }
                if !exists
                    && components::button_sm(ui, Kind::Ghost, Some(icon::X), t!("recent.remove"))
                        .clicked()
                {
                    action = Some(RecentAction::Remove(path.clone()));
                }
            });
        }
        ui.add_space(space::SPACE_1);
        if components::button_sm(ui, Kind::Ghost, Some(icon::TRASH), t!("recent.clear")).clicked() {
            action = Some(RecentAction::Clear);
        }
        match action {
            Some(RecentAction::Open(path)) => {
                if in_menu {
                    ui.close();
                }
                self.start_loading_file(path);
            }
            Some(RecentAction::Remove(path)) => self.remove_recent_file(&path),
            Some(RecentAction::Clear) => {
                if in_menu {
                    ui.close();
                }
                self.recent_files.clear();
            }
            None => {}
        }
    }

    /// "Drop to open" over the whole window while a file is dragged over it (A4).
    pub(crate) fn render_drop_overlay(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.raw.hovered_files.is_empty()) {
            return;
        }
        let t = self.tokens;
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("drop_overlay"))
            .order(egui::Order::Foreground)
            .interactable(false)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let painter = ui.painter();
                painter.rect_filled(screen, 0, t.bg_void.gamma_multiply(0.82));
                painter.rect_stroke(
                    screen.shrink(space::SPACE_3),
                    egui::CornerRadius::same(radius::RADIUS_LG),
                    egui::Stroke::new(stroke::STROKE_INDICATOR, t.cyan),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    screen.center() - egui::vec2(0.0, 26.0),
                    Align2::CENTER_CENTER,
                    icon::UPLOAD_SIMPLE,
                    egui::FontId::proportional(40.0),
                    t.cyan,
                );
                painter.text(
                    screen.center() + egui::vec2(0.0, 22.0),
                    Align2::CENTER_CENTER,
                    t!("empty.drop_to_open"),
                    fonts::text_style(style::TITLE).resolve(ui.style()),
                    t.ink,
                );
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recent_list_is_newest_first_without_repeats_and_capped() {
        let mut app = UltraLogApp::default();
        for i in 0..(MAX_RECENT_FILES + 3) {
            app.note_recent_file(Path::new(&format!("/logs/{i}.csv")));
        }
        assert_eq!(app.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(app.recent_files[0], Path::new("/logs/12.csv"));
        // Opened again: it moves to the top, it is not listed twice
        app.note_recent_file(Path::new("/logs/5.csv"));
        assert_eq!(app.recent_files[0], Path::new("/logs/5.csv"));
        assert_eq!(app.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(
            app.recent_files
                .iter()
                .filter(|p| p.as_path() == Path::new("/logs/5.csv"))
                .count(),
            1
        );
        app.remove_recent_file(Path::new("/logs/5.csv"));
        assert_eq!(app.recent_files.len(), MAX_RECENT_FILES - 1);
    }

    /// Every tool has its line, in every state of the app the empty state can be drawn in.
    #[test]
    fn every_tool_has_an_empty_state() {
        let ctx = egui::Context::default();
        let mut app = UltraLogApp::default();
        crate::ui::fonts::install(&ctx, crate::i18n::Language::English);
        theme::install(&ctx, &app.tokens, 1.0);
        app.note_recent_file(Path::new("/gone/log.csv"));
        for tool in ActiveTool::ALL {
            let line = t!(tool_line_key(tool));
            assert!(!line.starts_with("empty."), "{tool:?} has no line");
            app.active_tool = tool;
            assert!(app.shows_no_file());
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.render_no_file(ui);
                app.render_drop_overlay(ui.ctx());
                needs_setup(
                    ui,
                    "Histogram",
                    &[
                        SetupStep::new(true, "Pick X"),
                        SetupStep::new(false, "Pick Y"),
                    ],
                );
            });
            out.textures_delta.clear();
        }
        // The missing file is still listed: only the user removes it
        assert_eq!(app.recent_files.len(), 1);
    }
}

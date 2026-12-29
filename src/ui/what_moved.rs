//! Help → What moved: the controls that have a new place in 4.2.0.
//!
//! 4.2.0 moved many controls and removed none. An install that used an older version sees
//! this window once, on its first launch of 4.2.0; a new install never sees it unasked.
//! Help → What moved opens it again.
//!
//! "Seen" is the id `HINT` in `UserSettings::hints_seen`. Whether the install is an
//! existing one is decided by `is_existing_install`, before this launch writes anything:
//! `UserSettings::load` gives defaults for a missing file and for a corrupt one alike, so
//! the loaded settings are not proof.

use std::path::Path;

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::ui::components::{self, Kind};
use crate::ui::theme::tokens::space;

/// The id in `UserSettings::hints_seen`. Saved: never rename it.
pub(crate) const HINT: &str = "what_moved_4_2";

/// Width of the window, and the height its rows need at the default text size.
const WIDTH: f32 = 460.0;
const ROWS_HEIGHT: f32 = 420.0;

/// The rows of the window, in order: `what_moved.<id>` is the heading and
/// `what_moved.<id>_text` the text.
const ROWS: [&str; 9] = [
    "tools",
    "panels",
    "channels",
    "follow",
    "overview",
    "cards",
    "laps",
    "shortcuts",
    "recent",
];

/// Files and folders UltraLog writes in its config folder. One of them there means an
/// earlier launch used this folder. `settings.json` alone is not enough: it is written only
/// when a setting differs from its default, so a user who never changed one has none.
const TRACES: [&str; 11] = [
    "settings.json",
    "app.ron",
    "computed_channels.json",
    "plot_layouts.json",
    "histogram_templates.json",
    "vehicles.json",
    "tracks.json",
    "markers",
    "pulls",
    "health",
    "tiles",
];

/// Whether an earlier UltraLog used this config folder. Call it before this launch writes
/// there.
pub(crate) fn is_existing_install(config_dir: &Path) -> bool {
    TRACES.iter().any(|name| config_dir.join(name).exists())
}

/// Traces outside the config folder. eframe keeps `app.ron` (the window's place) in its own
/// storage folder, which is the config folder only on macOS, and writes it at every exit, so
/// it is the one file every earlier launch left. **The file, not its folder:** eframe makes
/// the folder before `UltraLogApp::new` runs. On Linux the tile cache is under the data
/// folder too.
pub(crate) fn has_traces_elsewhere() -> bool {
    let app_ron = eframe::storage_dir("UltraLog").map(|dir| dir.join("app.ron"));
    let tiles = crate::tiles::tiles_cache_root();
    [app_ron, tiles]
        .into_iter()
        .flatten()
        .any(|path| path.exists())
}

impl UltraLogApp {
    /// Decide at startup whether to show the window, and mark it seen either way: an
    /// existing install sees it once, a new install has nothing that moved.
    pub(crate) fn settle_what_moved(&mut self, existing_install: bool) {
        if self.hints_seen.iter().any(|h| h == HINT) {
            return;
        }
        self.hints_seen.push(HINT.to_string());
        self.show_what_moved = existing_install;
    }

    /// The What moved window.
    pub(crate) fn render_what_moved_window(&mut self, ctx: &egui::Context) {
        if !self.show_what_moved {
            return;
        }
        let t = self.tokens;
        let mut open = true;
        let mut close = false;
        let centre = ctx.content_rect().center();
        let response = components::window(t!("what_moved.title"))
            .id(egui::Id::unique("ultralog_what_moved_window"))
            .open(&mut open)
            .default_width(WIDTH)
            // Nobody asked for this window: open it in the middle, not over the menu bar
            .default_pos(centre - egui::vec2(WIDTH, ROWS_HEIGHT + 120.0) / 2.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(t!("what_moved.intro")).color(t.ink));
                ui.add_space(space::SPACE_2);
                // Without a least height the window grows a step per frame as it opens
                let height = (ctx.content_rect().height() * 0.6).min(ROWS_HEIGHT);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height)
                    .show(ui, |ui| {
                        for id in ROWS {
                            ui.add_space(space::SPACE_2);
                            ui.label(
                                egui::RichText::new(t!(format!("what_moved.{id}")))
                                    .strong()
                                    .color(t.ink),
                            );
                            ui.label(
                                egui::RichText::new(t!(format!("what_moved.{id}_text")))
                                    .color(t.ink_muted),
                            );
                        }
                    });
                ui.add_space(space::SPACE_3);
                ui.separator();
                ui.add_space(space::SPACE_1);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(t!("what_moved.reopen"))
                            .small()
                            .color(t.ink_subtle),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if components::button(ui, Kind::Primary, None, t!("what_moved.close"))
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
            });
        components::finish_window(ctx, response.as_ref().map(|r| &r.response), &mut open);
        self.show_what_moved = open && !close;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_existing_install_sees_the_window_once() {
        let mut app = UltraLogApp::default();
        app.settle_what_moved(true);
        assert!(app.show_what_moved);
        assert!(app.hints_seen.iter().any(|h| h == HINT));
        // The next launch: the hint is saved, so nothing opens
        app.show_what_moved = false;
        app.settle_what_moved(true);
        assert!(!app.show_what_moved);
    }

    #[test]
    fn a_new_install_never_sees_it_unasked() {
        let mut app = UltraLogApp::default();
        app.settle_what_moved(false);
        assert!(!app.show_what_moved);
        // Marked seen, so the second launch (which has a settings file) stays quiet
        app.settle_what_moved(true);
        assert!(!app.show_what_moved);
    }

    #[test]
    fn an_install_is_existing_by_what_is_in_its_folder() {
        let dir = std::env::temp_dir().join(format!("ultralog_what_moved_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // No folder, and an empty one: a new install
        assert!(!is_existing_install(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_existing_install(&dir));
        // A corrupt settings file is still proof of an earlier launch
        std::fs::write(dir.join("settings.json"), "{ not json").unwrap();
        assert!(is_existing_install(&dir));
        std::fs::remove_file(dir.join("settings.json")).unwrap();
        // So is a library with no settings file
        std::fs::write(dir.join("plot_layouts.json"), "{}").unwrap();
        assert!(is_existing_install(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_row_has_its_two_texts_and_the_window_draws() {
        for id in ROWS {
            for key in [format!("what_moved.{id}"), format!("what_moved.{id}_text")] {
                assert_ne!(t!(key.as_str()), key, "no text for {key}");
            }
        }
        let mut app = UltraLogApp::default();
        app.show_what_moved = true;
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.render_what_moved_window(ui.ctx())
        });
        out.textures_delta.clear();
        assert!(app.show_what_moved);
    }
}

//! The Copy menu (G2): one *Copy* button, and a row per thing that can be copied.
//!
//! Each row has a title and one line that says what is copied and where it is pasted. A tool
//! with several copies (table, result, correction, corrected table) had a button for each,
//! with the difference only in a tooltip.

use eframe::egui::{self, Response, RichText, Ui, text::LayoutJob};
use rust_i18n::t;

use super::{Kind, button_sm, icon};
use crate::ui::theme;

/// Width of the open menu (px): a row's second line wraps at it.
const MENU_WIDTH: f32 = 320.0;

/// The inside of an open Copy menu.
pub struct CopyMenu<'u> {
    ui: &'u mut Ui,
}

impl CopyMenu<'_> {
    /// A row. Returns `true` in the frame it is clicked; the menu then closes.
    pub fn row(&mut self, title: &str, hint: &str) -> bool {
        self.row_if(true, "", title, hint)
    }

    /// A row that cannot be used now says why (`reason`) on hover.
    pub fn row_if(&mut self, enabled: bool, reason: &str, title: &str, hint: &str) -> bool {
        let t = theme::current(self.ui.ctx());
        let style = self.ui.style();
        let body = egui::TextStyle::Body.resolve(style);
        let small = egui::TextStyle::Small.resolve(style);
        let (ink, muted) = if enabled {
            (t.ink, t.ink_muted)
        } else {
            (t.ink_subtle, t.ink_subtle)
        };
        let mut job = LayoutJob::default();
        job.append(title, 0.0, egui::TextFormat::simple(body, ink));
        job.append("\n", 0.0, egui::TextFormat::simple(small.clone(), muted));
        job.append(hint, 0.0, egui::TextFormat::simple(small, muted));
        let button = egui::Button::new(job).frame_when_inactive(false).wrap();
        let response = self
            .ui
            .add_enabled(enabled, button)
            .on_disabled_hover_text(reason);
        let clicked = response.clicked();
        if clicked {
            self.ui.close();
        }
        clicked
    }

    /// Controls that change what the rows under them copy (Apply %, Include flagged cells).
    pub fn controls<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> R {
        self.ui.add_space(2.0);
        let inner = self.ui.horizontal_wrapped(add).inner;
        self.ui.add_space(2.0);
        inner
    }

    pub fn separator(&mut self) {
        self.ui.separator();
    }
}

/// The *Copy* button. `add` draws the rows; it runs only while the menu is open.
pub fn copy_menu(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    add: impl FnOnce(&mut CopyMenu<'_>),
) -> Response {
    let label = format!("{} {}", t!("copy_menu.button"), icon::CARET_DOWN);
    let response = button_sm(ui, Kind::Secondary, Some(icon::COPY), label);
    egui::Popup::menu(&response)
        .id(egui::Id::unique(("copy_menu", id_salt)))
        .width(MENU_WIDTH)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_max_width(MENU_WIDTH);
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                add(&mut CopyMenu { ui });
            });
        });
    response
}

/// A plain line of small text in a menu (a heading over a group of rows).
pub fn copy_menu_heading(menu: &mut CopyMenu<'_>, text: &str) {
    let t = theme::current(menu.ui.ctx());
    menu.ui
        .label(RichText::new(text).small().color(t.ink_subtle));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows are built only while the menu is open, and an unclicked row returns false.
    #[test]
    fn rows_run_only_while_the_menu_is_open() {
        let ctx = egui::Context::default();
        let frame = |open: bool| {
            let mut built = 0;
            let mut clicked = false;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                if open {
                    egui::Popup::open_id(ui.ctx(), egui::Id::unique(("copy_menu", "t")));
                }
                copy_menu(ui, "t", |menu| {
                    built += 1;
                    clicked |= menu.row("Table", "The grid as shown.");
                    clicked |= menu.row_if(false, "Paste a table first", "Result", "The result.");
                });
            });
            out.textures_delta.clear();
            (built, clicked)
        };
        assert_eq!(frame(false), (0, false));
        assert_eq!(frame(true), (1, false));
        assert_eq!(frame(false), (1, false));
    }
}

//! Toast notifications: a short queue in the bottom right corner (E1).
//!
//! Newest at the bottom, at most `Toast::MAX_SHOWN`. A plain toast is not interactable, so it
//! never takes Esc or a click from the window under it. A toast with a button, and an error
//! (which stays until it is dismissed), takes clicks inside its own rectangle only.

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::state::{ActivePanel, ToastAction, ToastType};
use crate::ui::components::{self, Kind, Status, icon};
use crate::ui::theme::tokens::{radius, space};

/// Distance from the window edge, and the gap between two toasts.
const MARGIN: f32 = 20.0;
const GAP: f32 = 8.0;
/// The widest a toast's text gets before it wraps.
const TEXT_WIDTH: f32 = 360.0;

/// What the user did to a toast in this frame.
enum Clicked {
    Dismiss(u64),
    Action(u64, ToastAction),
}

impl ToastAction {
    /// The text on the button.
    pub fn label(&self) -> String {
        match self {
            ToastAction::Undo(_) => t!("toast.action.undo"),
            ToastAction::UseStackedPlots(_) => t!("toast.action.use_stacked"),
            ToastAction::ShowFiles(_) => t!("toast.action.show_files"),
        }
        .to_string()
    }
}

impl UltraLogApp {
    /// Draw the toast queue and act on a click.
    pub fn render_toast(&mut self, ctx: &egui::Context) {
        self.toasts
            .retain(|toast| toast.lifetime().is_none_or(|l| toast.shown.elapsed() < l));
        if self.toasts.is_empty() {
            return;
        }
        // Wake up to take the next toast down even if nothing else repaints.
        if let Some(wait) = self
            .toasts
            .iter()
            .filter_map(|toast| Some(toast.lifetime()?.saturating_sub(toast.shown.elapsed())))
            .min()
        {
            ctx.request_repaint_after(wait);
        }

        let t = self.tokens;
        let shadow = ctx.global_style().visuals.popup_shadow;
        let mut clicked = None;
        let mut offset = MARGIN;
        let mut unmeasured = false;

        // Newest first: it sits at the bottom, the older ones stack above it.
        for toast in self.toasts.iter_mut().rev() {
            let fill = toast.kind.fill(&t);
            let accent = toast.kind.accent(&t);
            let status = match toast.kind {
                ToastType::Info => Status::Info,
                ToastType::Success => Status::Success,
                ToastType::Warning => Status::Warning,
                ToastType::Error => Status::Danger,
            };
            let shown = egui::Area::new(egui::Id::unique(("toast", toast.id)))
                .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-MARGIN, -offset))
                .order(egui::Order::Tooltip)
                .interactable(toast.interactable())
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(fill)
                        .stroke(egui::Stroke::new(1.0, accent))
                        .corner_radius(radius::RADIUS_MD)
                        .inner_margin(egui::Margin::symmetric(16, 12))
                        .shadow(shadow)
                        .show(ui, |ui| {
                            ui.horizontal_top(|ui| {
                                ui.label(egui::RichText::new(status.icon()).color(accent));
                                // A column of fixed width, or the label in this row never
                                // wraps and a long reason runs across the whole window
                                ui.allocate_ui_with_layout(
                                    egui::vec2(TEXT_WIDTH, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_max_width(TEXT_WIDTH);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&toast.message)
                                                    .color(t.ink)
                                                    .text_style(egui::TextStyle::Body),
                                            )
                                            .wrap(),
                                        );
                                    },
                                );
                                if let Some(action) = &toast.action {
                                    ui.add_space(space::SPACE_2);
                                    if components::button_sm(
                                        ui,
                                        Kind::Secondary,
                                        None,
                                        action.label(),
                                    )
                                    .clicked()
                                    {
                                        clicked = Some(Clicked::Action(toast.id, action.clone()));
                                    }
                                }
                                if toast.interactable()
                                    && components::icon_button(
                                        ui,
                                        icon::X,
                                        t!("toast.action.dismiss"),
                                    )
                                    .clicked()
                                {
                                    clicked = Some(Clicked::Dismiss(toast.id));
                                }
                            });
                        });
                });
            if toast.height <= 0.0 {
                unmeasured = true;
            }
            toast.height = shown.response.rect.height();
            offset += toast.height + GAP;
        }
        if unmeasured {
            // A new toast had no height yet, so the ones above it were placed too low.
            ctx.request_repaint();
        }

        match clicked {
            Some(Clicked::Dismiss(id)) => self.dismiss_toast(id),
            Some(Clicked::Action(id, action)) => {
                self.dismiss_toast(id);
                self.run_toast_action(action);
            }
            None => {}
        }
    }

    /// Do what a toast's button stands for.
    pub(crate) fn run_toast_action(&mut self, action: ToastAction) {
        match action {
            ToastAction::Undo(id) => self.undo(id),
            ToastAction::UseStackedPlots(tab_id) => self.use_stacked_plots(tab_id),
            ToastAction::ShowFiles(_) => self.active_panel = ActivePanel::Files,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn app() -> UltraLogApp {
        UltraLogApp::default()
    }

    /// E1: a second toast does not replace the first; the newest is last (drawn at the bottom).
    #[test]
    fn toasts_queue_and_the_newest_is_last() {
        let mut app = app();
        app.show_toast("one");
        app.show_toast_success("two");
        let texts: Vec<_> = app.toasts.iter().map(|t| t.message.as_str()).collect();
        assert_eq!(texts, ["one", "two"]);
        assert_eq!(app.last_toast(), Some(("two", ToastType::Success)));
    }

    /// E1: at most three; the oldest plain toast goes first, an error stays.
    #[test]
    fn a_fourth_toast_takes_the_oldest_plain_one_down() {
        let mut app = app();
        app.show_toast_error("failed");
        app.show_toast("a");
        app.show_toast("b");
        app.show_toast("c");
        let texts: Vec<_> = app.toasts.iter().map(|t| t.message.as_str()).collect();
        assert_eq!(texts, ["failed", "b", "c"]);

        // All sticky: the oldest goes
        let mut app = self::app();
        app.show_toast_error("e1");
        app.show_toast_error("e2");
        app.show_toast_error("e3");
        app.show_toast_error("e4");
        let texts: Vec<_> = app.toasts.iter().map(|t| t.message.as_str()).collect();
        assert_eq!(texts, ["e2", "e3", "e4"]);
    }

    /// E1: the same message is shown once, and the next error from one call site replaces the
    /// error that site raised before.
    #[test]
    fn a_repeat_and_the_next_error_of_one_source_replace() {
        let mut app = app();
        app.show_toast("same");
        app.show_toast("same");
        assert_eq!(app.toasts.len(), 1);

        let mut app = self::app();
        for text in ["first failure", "second failure"] {
            app.show_toast_error(text);
        }
        let texts: Vec<_> = app.toasts.iter().map(|t| t.message.as_str()).collect();
        assert_eq!(texts, ["second failure"]);
        // Another call site is another source
        app.show_toast_error("elsewhere");
        assert_eq!(app.toasts.len(), 2);
    }

    /// E1: 3 s and 40 ms per character, at most 10 s; 10 s with a button; an error has no end.
    #[test]
    fn time_on_screen_follows_the_length() {
        let mut app = app();
        app.show_toast("12345");
        assert_eq!(
            app.toasts[0].lifetime(),
            Some(Duration::from_millis(3000 + 5 * 40))
        );
        app.show_toast(&"x".repeat(500));
        assert_eq!(app.toasts[1].lifetime(), Some(Duration::from_secs(10)));
        app.show_toast_action("short", ToastType::Info, ToastAction::ShowFiles("a".into()));
        assert_eq!(app.toasts[2].lifetime(), Some(Duration::from_secs(10)));
        assert!(app.toasts[2].interactable());
        assert!(!app.toasts[0].interactable());

        let mut app = self::app();
        app.show_toast_error("failed");
        assert_eq!(app.toasts[0].lifetime(), None);
        assert!(app.toasts[0].interactable(), "an error can be dismissed");
    }

    /// E1: an expired toast goes on the next frame, an error does not; the button acts.
    #[test]
    fn expiry_dismiss_and_the_action() {
        let mut app = app();
        app.show_toast("old");
        app.show_toast_error("failed");
        app.toasts[0].shown -= Duration::from_secs(60);
        app.toasts[1].shown -= Duration::from_secs(60);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.render_toast(ui.ctx());
        });
        out.textures_delta.clear();
        assert_eq!(app.last_toast(), Some(("failed", ToastType::Error)));
        assert_eq!(app.toasts.len(), 1);
        assert!(app.toasts[0].height > 0.0, "the drawn height is kept");

        let id = app.toasts[0].id;
        app.dismiss_toast(id);
        assert!(app.toasts.is_empty());

        app.active_panel = ActivePanel::Settings;
        app.run_toast_action(ToastAction::ShowFiles("a".into()));
        assert!(app.active_panel == ActivePanel::Files);
    }
    /// A long message wraps: the toast stays narrow and grows down.
    #[test]
    fn a_long_message_wraps() {
        let mut app = app();
        app.show_toast("short");
        app.show_toast_error(&"A long reason that names the file and what to do next. ".repeat(6));
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.render_toast(ui.ctx());
            });
            out.textures_delta.clear();
        }
        let (short, long) = (app.toasts[0].height, app.toasts[1].height);
        assert!(long > short * 2.0, "{long} against {short}");
        let width = ctx
            .memory(|m| m.area_rect(egui::Id::unique(("toast", app.toasts[1].id))))
            .expect("the toast was drawn")
            .width();
        assert!(width < 560.0, "{width}");
    }
}

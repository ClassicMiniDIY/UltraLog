//! The review bar (G5): after *Show in the Log Viewer* from Health or Pulls, a bar above the
//! chart steps through the other places of the same finding (or the other pulls of the log)
//! and goes back to the tool it came from. Before it, ten places were ten round trips.
//!
//! The bar holds no list of its own: a step calls the same `show_finding_in_log` /
//! `show_pull_in_log` the tool's button calls, so the view, the range and the channels are
//! the tool's. It is dropped when the report or the pulls it points into are made again.

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::state::ActiveTool;
use crate::ui::components::{self, Kind, icon};
use crate::ui::theme::tokens::{radius, space};

/// What the bar steps through.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Review {
    /// The tool the user came from: Health or Pulls.
    pub source: ActiveTool,
    pub load_id: u64,
    pub title: String,
    /// Health: the finding's position in the report. Not used for Pulls.
    pub finding: usize,
    pub at: usize,
    pub count: usize,
}

impl UltraLogApp {
    /// Drop the bar when it points into this log (and, with `source`, came from that tool):
    /// the report or the pulls were made again, or the log is gone.
    pub(crate) fn drop_review_of(&mut self, load_id: u64, source: Option<ActiveTool>) {
        if self
            .review
            .as_ref()
            .is_some_and(|r| r.load_id == load_id && source.is_none_or(|s| s == r.source))
        {
            self.review = None;
        }
    }

    fn review_file(&self) -> Option<usize> {
        let load_id = self.review.as_ref()?.load_id;
        self.files.iter().position(|f| f.load_id == load_id)
    }

    /// Whether the bar is on screen: the Log Viewer shows the log it points into.
    pub(crate) fn review_shown(&self) -> bool {
        let file = self.review_file();
        self.active_tool == ActiveTool::LogViewer
            && file.is_some()
            && self.active_tab.map(|t| self.tabs[t].file_index) == file
    }

    /// Go to the next or the previous place, round the ends.
    pub(crate) fn review_step(&mut self, forward: bool) {
        let (Some(review), Some(file)) = (self.review.clone(), self.review_file()) else {
            return;
        };
        if review.count == 0 {
            return;
        }
        let at = if forward {
            (review.at + 1) % review.count
        } else {
            (review.at + review.count - 1) % review.count
        };
        match review.source {
            ActiveTool::Health => self.show_finding_in_log(file, review.finding, at),
            _ => self.show_pull_in_log(file, at),
        }
    }

    /// Back to the tool the bar came from, on the same log.
    pub(crate) fn review_back(&mut self) {
        let file = self.review_file();
        let (Some(review), Some(file)) = (self.review.take(), file) else {
            return;
        };
        self.switch_to_file_tab(file);
        self.set_active_tool(review.source);
    }

    /// Above the chart toolbar: "Lean under load · 3 of 31 ‹ › · Back to Health ×".
    pub(crate) fn render_review_bar(&mut self, ui: &mut egui::Ui) {
        if !self.review_shown() {
            return;
        }
        let Some(review) = self.review.clone() else {
            return;
        };
        enum Do {
            Step(bool),
            Back,
            Close,
        }
        let t = self.tokens;
        let mut action = None;
        egui::Frame::NONE
            .fill(t.bg_raised)
            .corner_radius(radius::RADIUS_MD)
            .inner_margin(egui::Margin::symmetric(
                space::SPACE_3 as i8,
                space::SPACE_1 as i8,
            ))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(&review.title).strong());
                    let place = t!("review.of", at = review.at + 1, count = review.count);
                    ui.label(egui::RichText::new(place).monospace().color(t.ink_muted));
                    if review.count > 1 {
                        if components::icon_button(ui, icon::CARET_LEFT, t!("find.previous"))
                            .clicked()
                        {
                            action = Some(Do::Step(false));
                        }
                        if components::icon_button(ui, icon::CARET_RIGHT, t!("find.next")).clicked()
                        {
                            action = Some(Do::Step(true));
                        }
                    }
                    let back = t!("review.back", tool = review.source.label());
                    if components::button_sm(ui, Kind::Secondary, None, back).clicked() {
                        action = Some(Do::Back);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if components::icon_button(ui, icon::X, t!("review.close")).clicked() {
                            action = Some(Do::Close);
                        }
                    });
                });
            });
        ui.add_space(space::SPACE_1);
        match action {
            Some(Do::Step(forward)) => self.review_step(forward),
            Some(Do::Back) => self.review_back(),
            Some(Do::Close) => self.review = None,
            None => {}
        }
    }
}

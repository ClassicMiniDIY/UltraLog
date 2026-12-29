//! Find by condition in the Log Viewer: the box in Tool Properties and the marks on the plots.
//! The search itself is in [`crate::find`].

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::expression::filter::evaluate_filter;
use crate::find::{self, place_at};
use crate::state::Tab;
use crate::ui::components::{self, Kind, icon};
use crate::ui::expression_filter;
use crate::ui::fonts::{self, style};
use crate::ui::formula_syntax;
use crate::ui::theme::tokens::stroke;

/// The tab's cursor as a record of its own log, or `None` when the cursor is outside that log (log
/// B reaches further). `Tab::cursor_record` alone is clamped to the nearest end there.
pub(super) fn cursor_record(tab: &Tab, times: &[f64]) -> Option<usize> {
    crate::state::record_at(times, tab.cursor_time?)?;
    tab.cursor_record
}

impl UltraLogApp {
    pub(crate) fn find_field_id(tab_id: u64) -> egui::Id {
        egui::Id::unique(("find_formula", tab_id))
    }

    /// Show the find box and put the text cursor in it (Cmd/Ctrl+F).
    pub fn focus_find(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get(i)) else {
            return;
        };
        let id = Self::find_field_id(tab.id);
        self.set_active_tool(crate::state::ActiveTool::LogViewer);
        self.open_panel(crate::state::ActivePanel::ToolProperties);
        // The field is in a section that may be closed
        components::section::open(ctx, "log.find");
        ctx.memory_mut(|m| m.request_focus(id));
    }

    /// Find from a menu: the focus is asked for on the next frame. egui gives up the focus of
    /// a field the pointer is not on in a frame with a click, so a request made in the menu
    /// click's own frame is lost and the next key typed goes to the shortcuts.
    pub fn focus_find_next_frame(&mut self, ctx: &egui::Context) {
        self.pending_find_focus = true;
        ctx.request_repaint();
    }

    /// Once per frame, before the panels are drawn: give the find box the focus a menu asked for.
    pub(crate) fn settle_find_focus(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.pending_find_focus) {
            self.focus_find(ctx);
        }
    }

    /// Go to the next or previous place where the active tab's formula is true. Searches first
    /// when the formula has no result yet.
    pub fn find_step(&mut self, forward: bool) {
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get_mut(i)) else {
            return;
        };
        let Some(file) = self.files.get(tab.file_index) else {
            return;
        };
        if tab.find.formula.trim().is_empty() {
            return;
        }
        let record = cursor_record(tab, &file.log.times);
        let new_search = tab.find.result.is_none();
        if new_search {
            tab.find.result =
                Some(evaluate_filter(&tab.find.formula, &file.log).map(|h| find::places(&h)));
        }
        let places = tab.find.places();
        // A new search may stay where the cursor is; a step must move.
        let here = record.filter(|&r| new_search && place_at(places, r).is_some());
        let Some(record) =
            here.or_else(|| find::step(places, record, forward).map(|i| places[i].first))
        else {
            return;
        };
        let Some(&time) = file.log.times.get(record) else {
            return;
        };
        self.set_cursor_time(Some(time));
        self.set_cursor_record(Some(record));
        self.set_jump_to_time(Some(time));
        self.is_playing = false;
        self.last_frame_time = None;
    }

    /// The find box in Tool Properties.
    pub(super) fn render_find(&mut self, ui: &mut egui::Ui, tab_idx: usize) {
        let t = self.tokens;
        let tab = &mut self.tabs[tab_idx];
        let Some(file) = self.files.get(tab.file_index) else {
            return;
        };
        let mut step = None;

        let font = fonts::text_style(style::DATA).resolve(ui.style());
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
            let job = formula_syntax::layout(text.as_str(), font.clone(), &t, f32::INFINITY);
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let field = ui
            .add(
                egui::TextEdit::singleline(&mut tab.find.formula)
                    .id(Self::find_field_id(tab.id))
                    .hint_text(t!("find.hint"))
                    .desired_width(ui.available_width())
                    .font(fonts::text_style(style::DATA))
                    .layouter(&mut layouter),
            )
            .on_hover_text(t!("find.tooltip"));
        if field.changed() {
            tab.find.result = None;
        }
        // Enter searches, then steps; the field keeps the focus so Enter can be pressed again.
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            step = Some(!ui.input(|i| i.modifiers.shift));
            field.request_focus();
        }

        let at_record = cursor_record(tab, file.log.get_times_as_f64());
        let mut show_stats = None;
        let mut mark_all = false;
        ui.horizontal_wrapped(|ui| {
            let ready = !tab.find.formula.trim().is_empty();
            ui.add_enabled_ui(ready, |ui| {
                if components::icon_button(ui, icon::CARET_LEFT, t!("find.previous"))
                    .on_disabled_hover_text(t!("find.needs_condition"))
                    .clicked()
                {
                    step = Some(false);
                }
                if components::icon_button(ui, icon::CARET_RIGHT, t!("find.next"))
                    .on_disabled_hover_text(t!("find.needs_condition"))
                    .clicked()
                {
                    step = Some(true);
                }
            });
            if let Some(formula) = expression_filter::presets_menu(ui, "find", file) {
                tab.find.formula = formula;
                tab.find.result = None;
                step = Some(true);
            }
            let times = file.log.get_times_as_f64();
            let places = tab.find.places();
            if let Some(i) = at_record.and_then(|r| place_at(places, r))
                && let (Some(&a), Some(&b)) =
                    (times.get(places[i].first), times.get(places[i].last))
                && b > a
                && components::button_sm(ui, Kind::Ghost, None, t!("range.button"))
                    .on_hover_text(t!("find.stats_tooltip"))
                    .clicked()
            {
                show_stats = Some((a, b));
            }
            mark_all = !places.is_empty()
                && components::button_sm(ui, Kind::Ghost, None, t!("markers.mark_all"))
                    .on_hover_text(t!("markers.mark_all_tooltip"))
                    .clicked();
        });
        let (text, color) = match &tab.find.result {
            None => (String::new(), t.ink_subtle),
            Some(Err(e)) => (e.clone(), t.danger),
            Some(Ok(p)) if p.is_empty() => (t!("find.none").to_string(), t.ink_muted),
            Some(Ok(p)) => {
                let at = at_record.and_then(|r| place_at(p, r));
                let text = match at {
                    Some(i) => t!("find.position", index = i + 1, count = p.len()),
                    None => t!("find.count", count = p.len()),
                };
                (text.to_string(), t.ink_muted)
            }
        };
        if !text.is_empty() {
            ui.label(egui::RichText::new(text).small().color(color));
        }
        // H5: a condition compares with the log's own values, not the display units
        let mut units: Vec<String> = Vec::new();
        for reference in crate::expression::extract_channel_references(&tab.find.formula) {
            let channel = file
                .log
                .channels
                .iter()
                .find(|c| c.name().eq_ignore_ascii_case(&reference.name));
            if let Some(channel) = channel
                && !channel.unit().is_empty()
            {
                let line = format!("{}: {}", channel.name(), channel.unit());
                if !units.contains(&line) {
                    units.push(line);
                }
            }
        }
        if !units.is_empty() {
            ui.label(
                egui::RichText::new(t!("find.log_units", units = units.join(" \u{00B7} ")))
                    .small()
                    .color(t.ink_subtle),
            );
        }
        if tab.is_comparing() {
            ui.label(
                egui::RichText::new(t!("find.searches_a"))
                    .small()
                    .color(t.ink_subtle),
            );
        }

        if mark_all {
            self.mark_found_places();
        }
        if let Some(range) = show_stats {
            self.set_stats_range(Some(range));
        }
        if let Some(forward) = step {
            self.find_step(forward);
        }
    }

    /// Mark the places found along the top edge of a plot.
    pub(super) fn paint_find_places(&self, ui: &egui::Ui, transform: &egui_plot::PlotTransform) {
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get(i)) else {
            return;
        };
        let places = tab.find.places();
        let Some(file) = self
            .files
            .get(tab.file_index)
            .filter(|_| !places.is_empty())
        else {
            return;
        };
        let frame = *transform.frame();
        let bounds = transform.bounds();
        let view = (bounds.min()[0], bounds.max()[0]);
        let seconds_per_point = (view.1 - view.0) / f64::from(frame.width().max(1.0));
        let x = |t: f64| {
            transform
                .position_from_point(&egui_plot::PlotPoint::new(t, 0.0))
                .x
        };
        let painter = ui.painter().with_clip_rect(frame.intersect(ui.clip_rect()));
        for span in find::visible_spans(places, &file.log.times, view, seconds_per_point) {
            let (a, b) = (x(*span.start()), x(*span.end()));
            let mark = egui::Rect::from_x_y_ranges(
                // One record has no width; keep it visible
                a..=b.max(a + stroke::STROKE_INDICATOR),
                frame.top()..=frame.top() + 2.0 * stroke::STROKE_INDICATOR,
            );
            painter.rect_filled(mark, 0.0, self.tokens.cyan);
        }
    }
}

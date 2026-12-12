//! The expression-filter editor shared by the Histogram and Fuel Correction tools (3.6.0): an
//! on/off box, a syntax-coloured formula field, its error in red and a presets menu.

use eframe::egui;
use rust_i18n::t;

use crate::expression::filter::{ExpressionFilter, presets};
use crate::expression::validate_formula;
use crate::parsers::types::Log;
use crate::ui::fonts::{self, style};
use crate::ui::formula_syntax;
use crate::ui::theme;

/// Draw the editor for `filter` against `log`. Returns `true` when the filter changed.
///
/// The error shown here is a compile-time check (unknown channel, parse error); it is cheap
/// enough for every frame. Presets are built only while their menu is open, because the
/// suggestion scans channel medians.
pub fn editor(ui: &mut egui::Ui, id_salt: &str, filter: &mut ExpressionFilter, log: &Log) -> bool {
    let t = theme::current(ui.ctx());
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= ui
            .checkbox(&mut filter.enabled, t!("filter.expression"))
            .on_hover_text(t!("filter.expression_hint"))
            .changed();
        egui::ComboBox::from_id_salt((id_salt, "filter_presets"))
            .selected_text(t!("filter.presets"))
            .show_ui(ui, |ui| {
                let list = presets(log);
                if list.is_empty() {
                    ui.label(t!("filter.no_presets"));
                }
                for p in list {
                    if ui
                        .selectable_label(false, t!(format!("filter.{}", p.key)))
                        .on_hover_text(&p.formula)
                        .clicked()
                    {
                        filter.formula = p.formula;
                        filter.enabled = true;
                        changed = true;
                    }
                }
            });
    });
    let data_font = fonts::text_style(style::DATA).resolve(ui.style());
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
        let job = formula_syntax::layout(text.as_str(), data_font.clone(), &t, wrap_width);
        ui.fonts_mut(|f| f.layout_job(job))
    };
    changed |= ui
        .add(
            egui::TextEdit::multiline(&mut filter.formula)
                .id_salt((id_salt, "filter_formula"))
                .hint_text(t!("filter.formula_hint"))
                .desired_width(ui.available_width())
                .desired_rows(1)
                .font(fonts::text_style(style::DATA))
                .layouter(&mut layouter),
        )
        .changed();
    if filter.is_active()
        && let Err(e) = check(&filter.formula, log)
    {
        ui.label(egui::RichText::new(e).color(t.danger).small());
    }
    changed
}

/// The compile-time check the editor shows.
pub fn check(formula: &str, log: &Log) -> Result<(), String> {
    let names: Vec<String> = log.channels.iter().map(|c| c.name()).collect();
    validate_formula(formula, &names)
}

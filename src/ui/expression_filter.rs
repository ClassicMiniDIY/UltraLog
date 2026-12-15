//! The expression-filter editor shared by the Histogram and Fuel Correction tools (3.6.0): an
//! on/off box, a syntax-coloured formula field, its error in red and a presets menu.

use eframe::egui;
use rust_i18n::t;

use std::sync::Arc;

use crate::expression::filter::{ExpressionFilter, FilterPreset, presets};
use crate::expression::validate_for_log;
use crate::parsers::types::Log;
use crate::state::LoadedFile;
use crate::ui::fonts::{self, style};
use crate::ui::formula_syntax;
use crate::ui::theme;

/// Draw the editor for `filter` against `file`'s log. Returns `true` when the filter changed.
///
/// The error shown here is a compile-time check (unknown channel, parse error); it is cheap
/// enough for every frame. Presets scan channel medians, so they are built once per log when the
/// menu first opens and kept in egui temp memory (the popup body runs every frame it is open).
pub fn editor(
    ui: &mut egui::Ui,
    id_salt: &str,
    filter: &mut ExpressionFilter,
    file: &LoadedFile,
) -> bool {
    let t = theme::current(ui.ctx());
    let log = &file.log;
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= ui
            .checkbox(&mut filter.enabled, t!("filter.expression"))
            .on_hover_text(t!("filter.expression_hint"))
            .changed();
        if let Some(formula) = presets_menu(ui, id_salt, file) {
            filter.formula = formula;
            filter.enabled = true;
            changed = true;
        }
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

/// The presets menu for `file`'s log. Returns the formula of the preset picked.
pub fn presets_menu(ui: &mut egui::Ui, id_salt: &str, file: &LoadedFile) -> Option<String> {
    let mut picked = None;
    egui::ComboBox::from_id_salt((id_salt, "filter_presets"))
        .selected_text(t!("filter.presets"))
        .show_ui(ui, |ui| {
            let list = cached_presets(ui.ctx(), id_salt, file);
            if list.is_empty() {
                ui.label(t!("filter.no_presets"));
            }
            for p in list.iter() {
                if ui
                    .selectable_label(false, t!(format!("filter.{}", p.key)))
                    .on_hover_text(&p.formula)
                    .clicked()
                {
                    picked = Some(p.formula.clone());
                }
            }
        });
    picked
}

/// The presets for `file`, computed once per load (keyed on `load_id`, the per-load nonce) and
/// editor.
fn cached_presets(ctx: &egui::Context, id_salt: &str, file: &LoadedFile) -> Arc<Vec<FilterPreset>> {
    let id = egui::Id::unique((id_salt, "filter_presets_cache"));
    if let Some((k, list)) = ctx.data(|d| d.get_temp::<(u64, Arc<Vec<FilterPreset>>)>(id))
        && k == file.load_id
    {
        return list;
    }
    let list = Arc::new(presets(&file.log));
    ctx.data_mut(|d| d.insert_temp(id, (file.load_id, Arc::clone(&list))));
    list
}

/// The compile-time check the editor shows.
pub fn check(formula: &str, log: &Log) -> Result<(), String> {
    validate_for_log(formula, log)
}

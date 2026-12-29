//! The ECU table block (G3): where a tool gets its table from.
//!
//! One block for Histogram, Fuel Correction and Knock Map: *Paste*, *From tune*, *Clear*, the
//! result of the last paste, the source line, and the layout (*Load across the top*, the load
//! axis unit). It only draws and reports: parsing and rendering stay with the tool (Pasted
//! Table Contract), and the tool applies what `Head` and `layout` return.

use eframe::egui;
use rust_i18n::t;

use crate::analysis::tables::paste::AxisUnitMap;
use crate::state::PasteNotice;
use crate::tune::{TableKind, Tune, TuneTable};
use crate::ui::components::{self, Kind, icon};
use crate::ui::theme;

/// What the head of the block shows.
pub(crate) struct Block<'a> {
    /// The heading ("Fuel table", "Table").
    pub title: String,
    /// The Paste button's label and hover text. `None`: the tool takes a tune table only.
    pub paste: Option<(String, String)>,
    pub tune: Option<&'a Tune>,
    pub kinds: &'a [TableKind],
    /// The result of the last paste, kept until the next attempt.
    pub notice: Option<&'a PasteNotice>,
    /// The table in use ("16 × 12 table pasted", "From tune: veTable"). `None`: no table.
    pub source: Option<String>,
    /// What the tool does while it has no table.
    pub empty: String,
}

/// What the user did in the head this frame.
#[derive(Default)]
pub(crate) struct Head {
    pub paste: bool,
    pub from_tune: Option<TuneTable>,
    pub clear: bool,
}

impl Block<'_> {
    /// Heading, buttons, paste result and source line. `refuse` gives the reason a tune table
    /// cannot be used here.
    pub fn show(self, ui: &mut egui::Ui, refuse: impl Fn(&TuneTable) -> Option<String>) -> Head {
        let t = theme::current(ui.ctx());
        let mut head = Head::default();
        ui.label(egui::RichText::new(&self.title).strong());
        ui.horizontal_wrapped(|ui| {
            if let Some((label, hint)) = &self.paste
                && hover_if(
                    components::button_sm(ui, Kind::Secondary, Some(icon::CLIPBOARD_TEXT), label),
                    hint,
                )
                .clicked()
            {
                head.paste = true;
            }
            head.from_tune = crate::ui::tune::from_tune_menu(ui, self.tune, self.kinds, refuse);
            if self.source.is_some()
                && components::button_sm(ui, Kind::Ghost, Some(icon::X), t!("table_block.clear"))
                    .clicked()
            {
                head.clear = true;
            }
        });
        if let Some(notice) = self.notice {
            ui.add_space(4.0);
            crate::ui::histogram::paste_notice(ui, notice);
            ui.add_space(4.0);
        }
        let line = self.source.as_deref().unwrap_or(&self.empty);
        if !line.is_empty() {
            ui.label(egui::RichText::new(line).small().color(t.ink_subtle));
        }
        head
    }
}

/// The source line of a table: the tune table's name, or the size of the paste.
pub(crate) fn source_line(tune_table: Option<&str>, cols: usize, rows: usize) -> String {
    match tune_table {
        Some(table) => t!("tune.used", table = table).to_string(),
        None => t!("table_block.pasted", cols = cols, rows = rows).to_string(),
    }
}

/// The layout controls of a table in use: *Load across the top* and the load axis unit.
/// Returns whether either changed.
pub(crate) fn layout(
    ui: &mut egui::Ui,
    id_salt: &str,
    load_across_top: &mut bool,
    load_map: &mut AxisUnitMap,
) -> bool {
    let before = (*load_across_top, *load_map);
    components::checkbox(ui, load_across_top, t!("table_block.load_across_top"));
    ui.horizontal(|ui| {
        ui.label(t!("table_block.load_unit"));
        egui::ComboBox::from_id_salt((id_salt, "load_unit_map"))
            .selected_text(unit_map_label(*load_map))
            .show_ui(ui, |ui| {
                for map in AxisUnitMap::ALL {
                    ui.selectable_value(load_map, map, unit_map_label(map));
                }
            });
    });
    before != (*load_across_top, *load_map)
}

/// The response with a tooltip, when there is text for one (an empty tooltip draws a box).
fn hover_if(response: egui::Response, hint: &str) -> egui::Response {
    if hint.is_empty() {
        response
    } else {
        response.on_hover_text(hint)
    }
}

/// The locale key of a load unit map's name.
fn unit_map_key(map: AxisUnitMap) -> &'static str {
    match map {
        AxisUnitMap::Same => "table_block.unit_map.same",
        AxisUnitMap::KpaAbsToGauge => "table_block.unit_map.kpa_abs_to_gauge",
        AxisUnitMap::KpaGaugeToAbs => "table_block.unit_map.kpa_gauge_to_abs",
        AxisUnitMap::PsiToKpa => "table_block.unit_map.psi_to_kpa",
        AxisUnitMap::BarToKpa => "table_block.unit_map.bar_to_kpa",
    }
}

/// A load unit map's name as the screen shows it. `AxisUnitMap::label` stays English.
pub(crate) fn unit_map_label(map: AxisUnitMap) -> String {
    crate::ui::channel_list::shown_or(unit_map_key(map), map.label())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_unit_map_has_its_name_in_the_locale_file() {
        for map in AxisUnitMap::ALL {
            assert_eq!(t!(unit_map_key(map), locale = "en"), map.label());
        }
    }

    #[test]
    fn the_source_line_names_the_tune_table_or_the_size() {
        assert!(source_line(Some("veTable"), 16, 12).contains("veTable"));
        let pasted = source_line(None, 16, 12);
        assert!(pasted.contains("16") && pasted.contains("12"));
    }

    /// Clear shows only while a table is in use, and nothing is reported without a click.
    #[test]
    fn the_head_reports_nothing_without_a_click() {
        let ctx = egui::Context::default();
        let tokens = theme::tokens_at(theme::ThemeSettings::default());
        theme::install(&ctx, &tokens, 1.0);
        for source in [None, Some("16 × 12 table pasted".to_string())] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let head = Block {
                    title: "Fuel table".into(),
                    paste: Some(("Paste".into(), "hint".into())),
                    tune: None,
                    kinds: &[TableKind::Fuel],
                    notice: None,
                    source: source.clone(),
                    empty: "No table".into(),
                }
                .show(ui, |_| None);
                assert!(!head.paste && !head.clear && head.from_tune.is_none());
                let (mut top, mut map) = (false, AxisUnitMap::ALL[0]);
                assert!(!layout(ui, "t", &mut top, &mut map));
            });
            out.textures_delta.clear();
        }
    }
}

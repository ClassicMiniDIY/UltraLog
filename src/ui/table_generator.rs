//! Table generator tools: lambda delay (#4) and acceleration enrichment (#3)
//! tables mined from the loaded logs.
//!
//! Each generator is an `ActiveTool` (`ActiveTool::LambdaDelay`,
//! `ActiveTool::AccelEnrich`), split the way Histogram is:
//!
//! - **Tool Properties panel** (`render_table_tool_properties`) - channel roles
//!   (auto-suggested, a warning icon on ambiguity), load axis, axes, parameters, and
//!   *Run / Add current file*.
//! - **Central panel** (`render_table_tool_view`) - Viridis heatmap with value
//!   text and a count badge coloured by confidence; hover for the cell tooltip;
//!   click for the event inspector with jump-to-time; toolbar for removing
//!   logs, measure, unit, export. With no accepted events it shows the run
//!   report's rejection breakdown so threshold tuning is guided.
//!
//! State is **app-level, not per-tab**: the accumulators are multi-log by
//! design, so switching tabs only changes which file *Run* reads.

use std::collections::HashMap;

use eframe::egui;
use rust_i18n::t;

use crate::analysis::tables::binning::{Aggregate, Confidence};
use crate::analysis::tables::channel_map::Candidate;
use crate::analysis::tables::export::{DelayUnit, ExportOptions, to_clipboard_tsv, to_csv};
use crate::analysis::tables::fuel_correction::{self as fc, ApplyOptions, CellFlags, PastedLayout};
use crate::analysis::tables::paste::{AxisUnitMap, PastedGrid, parse_table};
use crate::analysis::tables::{
    AxisBasis, AxisSpec, BasisDifference, ChannelMapping, ChannelRole, GeneratorContext,
    GeneratorKind, LoadKind, MeasureSpec, RejectReason, RoleSpec, RunReport, TableAccumulator,
    TableAnalyzer, TableEvent, TableParam, TableParamKind, mapped_column, suggest_mapping,
};
use crate::analytics;
use crate::app::UltraLogApp;
use crate::state::PasteNotice;
use crate::ui::channel_list::{role_hint, role_label, shown_or};
use crate::ui::components::{self, Kind, Status, icon};
use crate::ui::fonts::{self, style};
use crate::ui::heatmap::{self, BadgeStyle, MapKind};
use crate::ui::table_block::unit_map_label;
use crate::ui::theme::tokens::space;

/// Per-generator setup that is re-derived per log.
#[derive(Clone)]
struct MappingState {
    /// Load nonce of the file the mapping was suggested for.
    load_id: u64,
    mapping: ChannelMapping,
    ambiguous: Vec<ChannelRole>,
    candidates: HashMap<ChannelRole, Vec<Candidate>>,
    axes: (AxisSpec, AxisSpec),
    x_text: String,
    y_text: String,
    /// The log's [`AxisBasis`] under this mapping, with the inputs it was made from. Made
    /// when they change (`ensure_table_basis`), never per frame: it copies and sorts a column.
    basis: Option<(BasisKey, AxisBasis)>,
    /// `axes` were taken from the table, not made from this log. Clearing the table gives
    /// the log its own axes back.
    table_axes: bool,
}

/// What an [`AxisBasis`] depends on: the log, the load kind and the channels behind the axes.
type BasisKey = (u64, LoadKind, [Option<String>; 4]);

fn basis_key(load_id: u64, mapping: &ChannelMapping) -> BasisKey {
    let name = |role| mapping.get(role).map(str::to_string);
    (
        load_id,
        mapping.load_kind,
        [
            name(ChannelRole::Rpm),
            name(ChannelRole::Map),
            name(ChannelRole::Tps),
            name(ChannelRole::TpsRate),
        ],
    )
}

/// What *Run* does with the current file and setup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TableRun {
    /// No table yet (or an empty one): the run starts it.
    First,
    /// The file joins the table.
    Add,
    /// The file is in the table: its events are replaced.
    Rerun,
    /// The file cannot join the table, so the run starts a new one and the logs in `drops`
    /// leave it.
    StartNew {
        reason: NewTableReason,
        drops: Vec<String>,
    },
}

/// Why a run starts a new table and does not add to the one shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NewTableReason {
    /// The axes in the setup are not the table's (edited, re-made, or from another paste).
    Axes,
    /// The file's load, a channel unit or the pressure reference is not the table's.
    Basis(BasisDifference),
}

impl NewTableReason {
    /// The reason as the user reads it under the Run button.
    pub(crate) fn text(&self) -> String {
        let reference = |gauge: bool| {
            if gauge {
                t!("table_gen.reference_gauge")
            } else {
                t!("table_gen.reference_absolute")
            }
        };
        match self {
            Self::Axes => t!("table_gen.new_table_axes"),
            Self::Basis(BasisDifference::Load(table, log)) => t!(
                "table_gen.new_table_load",
                table = table.as_str(),
                log = log.as_str()
            ),
            Self::Basis(BasisDifference::Unit(axis, table, log)) => t!(
                "table_gen.new_table_unit",
                axis = axis.as_str(),
                table = unit_or_none(table),
                log = unit_or_none(log)
            ),
            Self::Basis(BasisDifference::Reference(table_gauge)) => t!(
                "table_gen.new_table_reference",
                table = reference(*table_gauge),
                log = reference(!*table_gauge)
            ),
        }
        .to_string()
    }
}

fn unit_or_none(unit: &str) -> String {
    if unit.is_empty() {
        t!("table_gen.no_unit").to_string()
    } else {
        unit.to_string()
    }
}

/// The fuel table pasted into the Fuel Correction tool, and how the correction is applied to it.
#[derive(Default)]
pub struct FuelPaste {
    pub grid: Option<PastedGrid>,
    /// The tune table the grid came from and its values, so a run on a log whose tune holds
    /// another table is warned about (tune design T6). `None` for a paste.
    pub tune_values: Option<(&'static str, Vec<f64>)>,
    pub layout: PastedLayout,
    pub apply: ApplyOptions,
    /// What the last paste or *From tune* did, shown under the Paste button until the next
    /// attempt (E3).
    pub notice: Option<crate::state::PasteNotice>,
}

/// All table-generator window state, held on `UltraLogApp`.
pub struct TableGeneratorState {
    generators: HashMap<GeneratorKind, Box<dyn TableAnalyzer>>,
    mappings: HashMap<GeneratorKind, MappingState>,
    pub accumulators: HashMap<GeneratorKind, TableAccumulator>,
    /// What each accumulator's axes mean (load kind, channel units, gauge or absolute), from
    /// the log that started it. A later log joins the table only on the same basis (D1).
    basis: HashMap<GeneratorKind, AxisBasis>,
    pub(crate) last_report: HashMap<GeneratorKind, RunReport>,
    last_error: HashMap<GeneratorKind, String>,
    measure: HashMap<GeneratorKind, usize>,
    selected_cell: Option<(usize, usize)>,
    pub export: ExportOptions,
    show_warnings: bool,
    /// The setup each log was last run with, by generator and load id (E4): a mark of the
    /// mapping, axes, parameters and filter. A setup that differs offers a re-run.
    run_marks: HashMap<(GeneratorKind, u64), u64>,
    /// Fuel Correction's measure was set to *Measured lambda* by a run with no target, not
    /// by the user: a run with a target sets it back.
    auto_measure: bool,
    pub(crate) fuel: FuelPaste,
    /// Fuel Correction's expression filter (session-only). An invalid one blocks the run.
    pub(crate) fuel_filter: crate::expression::filter::ExpressionFilter,
}

impl Default for TableGeneratorState {
    fn default() -> Self {
        let generators = GeneratorKind::ALL
            .into_iter()
            .map(|k| (k, k.create()))
            .collect();
        Self {
            generators,
            mappings: HashMap::new(),
            accumulators: HashMap::new(),
            basis: HashMap::new(),
            last_report: HashMap::new(),
            last_error: HashMap::new(),
            measure: HashMap::new(),
            selected_cell: None,
            export: ExportOptions::default(),
            show_warnings: false,
            run_marks: HashMap::new(),
            auto_measure: false,
            fuel: FuelPaste::default(),
            fuel_filter: Default::default(),
        }
    }
}

impl TableGeneratorState {
    /// Status line for the tools panel, e.g. `2 logs, 14 events`.
    pub fn status(&self, kind: GeneratorKind) -> Option<String> {
        let acc = self.accumulators.get(&kind)?;
        if acc.logs.is_empty() {
            return None;
        }
        Some(
            t!(
                "table_gen.status",
                logs = acc.logs.len(),
                events = acc.accepted_count()
            )
            .to_string(),
        )
    }

    fn generator(&self, kind: GeneratorKind) -> &dyn TableAnalyzer {
        self.generators[&kind].as_ref()
    }

    /// Selected measure for `kind`, clamped to the accumulator's measure list.
    pub fn measure_index(&self, kind: GeneratorKind) -> usize {
        let n = self
            .accumulators
            .get(&kind)
            .map(|a| a.measures.len())
            .unwrap_or(1);
        self.measure
            .get(&kind)
            .copied()
            .unwrap_or(0)
            .min(n.saturating_sub(1))
    }

    /// The accumulator for `kind` when it holds at least one log.
    pub fn table(&self, kind: GeneratorKind) -> Option<&TableAccumulator> {
        self.accumulators.get(&kind).filter(|a| !a.logs.is_empty())
    }

    /// Forget the selected cell (called when the active tool changes).
    pub fn clear_selection(&mut self) {
        self.selected_cell = None;
    }
}

/// Confidence as a badge fill style (filled high, outlined medium, dashed low), never a hue.
fn badge_style(c: Confidence) -> BadgeStyle {
    match c {
        Confidence::High => BadgeStyle::High,
        Confidence::Medium => BadgeStyle::Medium,
        _ => BadgeStyle::Low,
    }
}

/// Roles of which a run needs at least one (H1). The generators refuse a log without them;
/// the setup says so before the run.
pub(crate) fn role_groups(kind: GeneratorKind, load: LoadKind) -> Vec<Vec<ChannelRole>> {
    let mut groups = Vec::new();
    match kind {
        GeneratorKind::KnockMap => {
            groups.push(vec![ChannelRole::KnockCount, ChannelRole::KnockRetard])
        }
        GeneratorKind::AccelEnrich => groups.push(vec![
            ChannelRole::Tps,
            ChannelRole::TpsRate,
            ChannelRole::Map,
        ]),
        _ => {}
    }
    if kind != GeneratorKind::AccelEnrich {
        groups.push(vec![match load {
            LoadKind::Map => ChannelRole::Map,
            LoadKind::Tps => ChannelRole::Tps,
        }]);
    }
    groups
}

/// Help text of a measure: what the number is and how to read it.
fn measure_tip(kind: GeneratorKind, measure: &MeasureSpec) -> String {
    t!(format!(
        "table_gen.measure_tip.{}.{}",
        kind.id(),
        measure.key
    ))
    .to_string()
}

/// Help text of a reject reason: what it means and what to log or change.
fn reject_tip(reason: RejectReason) -> String {
    t!(format!("table_gen.reject_tip.{}", reason.id())).to_string()
}

// The names below are drawn in the user's language. The functions they fall back to
// (`name()`, `label()`, `MeasureSpec::label`) stay English: MCP, CSV and the tests read them
// (Language Contract).

fn generator_name_key(kind: GeneratorKind) -> String {
    format!("table_gen.name.{}", kind.id())
}

fn generator_description_key(kind: GeneratorKind) -> String {
    format!("table_gen.desc.{}", kind.id())
}

/// A table generator's name as the screen shows it; `english` is its `name()`.
pub(crate) fn generator_name(kind: GeneratorKind, english: &str) -> String {
    shown_or(&generator_name_key(kind), english)
}

/// A table generator's description as the screen shows it; `english` is its `description()`.
fn generator_description(kind: GeneratorKind, english: &str) -> String {
    shown_or(&generator_description_key(kind), english)
}

fn measure_key(kind: GeneratorKind, measure: &MeasureSpec) -> String {
    format!("table_gen.measure.{}.{}", kind.id(), measure.key)
}

/// A measure's name as the screen and the export sheet show it.
pub(crate) fn measure_label(kind: GeneratorKind, measure: &MeasureSpec) -> String {
    shown_or(&measure_key(kind, measure), measure.label)
}

fn param_key(kind: GeneratorKind, param: &TableParam, part: &str) -> String {
    format!("table_gen.param.{}.{}.{part}", kind.id(), param.key)
}

/// A parameter's name in the Parameters section. The values of a choice are not translated:
/// they are the stored setting.
fn param_label(kind: GeneratorKind, param: &TableParam) -> String {
    shown_or(&param_key(kind, param, "label"), param.label)
}

/// A parameter's help text.
fn param_tip(kind: GeneratorKind, param: &TableParam) -> String {
    shown_or(&param_key(kind, param, "tip"), param.tooltip)
}

fn reject_key(reason: RejectReason) -> String {
    format!("table_gen.reject.{}", reason.id())
}

/// A reject reason's name as the screen shows it.
fn reject_label(reason: RejectReason) -> String {
    shown_or(&reject_key(reason), reason.label())
}

fn confidence_key(confidence: Confidence) -> &'static str {
    match confidence {
        Confidence::Empty => "table_gen.confidence.empty",
        Confidence::Low => "table_gen.confidence.low",
        Confidence::Medium => "table_gen.confidence.medium",
        Confidence::High => "table_gen.confidence.high",
    }
}

/// A confidence tier's name as the screen shows it.
fn confidence_label(confidence: Confidence) -> String {
    shown_or(confidence_key(confidence), confidence.label())
}

/// The locale key of a delay unit's name. `None`: the name is a unit symbol (ms), which is
/// the same in every language.
fn delay_unit_key(unit: DelayUnit) -> Option<&'static str> {
    match unit {
        DelayUnit::Milliseconds => None,
        DelayUnit::EngineCycles => Some("table_gen.delay_unit.engine_cycles"),
        DelayUnit::IgnitionEvents => Some("table_gen.delay_unit.ignition_events"),
    }
}

/// A delay unit's name as the screen and the export sheet show it.
pub(crate) fn delay_unit_label(unit: DelayUnit) -> String {
    match delay_unit_key(unit) {
        Some(key) => shown_or(key, unit.label()),
        None => unit.label().to_string(),
    }
}

fn fmt_value(v: f64, decimals: usize) -> String {
    if v.is_finite() {
        format!("{v:.decimals$}")
    } else {
        "–".to_string()
    }
}

impl UltraLogApp {
    /// Central-panel view for a table tool: results, or the empty state.
    pub fn render_table_tool_view(&mut self, ui: &mut egui::Ui) {
        let Some(kind) = self.active_tool.generator_kind() else {
            return;
        };
        let has_table = self.table_generator.table(kind).is_some();
        let file_index = self.selected_file.filter(|&i| i < self.files.len());

        if !has_table {
            ui.vertical_centered(|ui| {
                ui.add_space(30.0);
                if file_index.is_none() {
                    ui.label(
                        egui::RichText::new(t!("analysis.no_file_loaded"))
                            .color(self.tokens.ink_subtle)
                            .heading(),
                    );
                    ui.label(
                        egui::RichText::new(t!("analysis.load_file_help"))
                            .color(self.tokens.ink_subtle)
                            .small(),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(generator_description(
                            kind,
                            self.table_generator.generator(kind).description(),
                        ))
                        .color(self.tokens.ink_subtle)
                        .text_style(egui::TextStyle::Body),
                    );
                    ui.add_space(8.0);
                    if let Some(fi) = file_index {
                        self.render_table_first_run(ui, kind, fi);
                    }
                    self.open_setup_button(ui);
                    if let Some(report) = self.table_generator.last_report.get(&kind) {
                        ui.add_space(12.0);
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {}: {}",
                                crate::ui::components::Status::Warning.icon(),
                                report.log_name,
                                report.summary()
                            ))
                            .color(self.tokens.warning),
                        );
                        for w in &report.warnings {
                            ui.label(
                                egui::RichText::new(format!("• {w}"))
                                    .small()
                                    .color(self.tokens.ink_subtle),
                            );
                        }
                    }
                    if let Some(err) = self.table_generator.last_error.get(&kind) {
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {err}",
                                crate::ui::components::Status::Danger.icon()
                            ))
                            .color(self.tokens.danger),
                        );
                    }
                }
                ui.add_space(30.0);
            });
            return;
        }

        egui::ScrollArea::vertical()
            .id_salt(format!("table_tool_view_{}", kind.id()))
            .show(ui, |ui| {
                self.render_table_results(ui, kind);
            });
    }

    /// Tool Properties panel content for a table tool: the setup controls.
    pub fn render_table_tool_properties(&mut self, ui: &mut egui::Ui) {
        let Some(kind) = self.active_tool.generator_kind() else {
            return;
        };

        ui.label(
            egui::RichText::new(generator_name(
                kind,
                self.table_generator.generator(kind).name(),
            ))
            .heading()
            .strong(),
        );
        ui.label(
            egui::RichText::new(generator_description(
                kind,
                self.table_generator.generator(kind).description(),
            ))
            .small()
            .color(self.tokens.ink_subtle),
        );
        ui.add_space(8.0);

        let file_index = self.selected_file.filter(|&i| i < self.files.len());
        let Some(fi) = file_index else {
            ui.label(
                egui::RichText::new(t!("table_gen.load_file_hint"))
                    .small()
                    .color(self.tokens.ink_subtle),
            );
            return;
        };
        self.ensure_table_mapping(kind, fi);

        // Step 3 stays at the bottom of the panel: the steps above scroll in the height it
        // leaves (its height is last frame's)
        let run_id = egui::Id::unique("table_run_height");
        let run_height: f32 = ui.ctx().data(|d| d.get_temp(run_id)).unwrap_or(90.0);
        let room = (ui.available_height() - run_height - 8.0).max(120.0);
        egui::ScrollArea::vertical()
            .id_salt(format!("table_tool_props_{}", kind.id()))
            .max_height(room)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.render_table_setup(ui, kind, fi);
            });
        let run = ui.scope(|ui| self.render_table_run(ui, kind, fi));
        let height = run.response.rect.height();
        ui.ctx().data_mut(|d| d.insert_temp(run_id, height));
    }

    /// Why *Run* cannot start, or `None` (H1): a required role, one of a group of roles, the
    /// load channel, or the axes.
    pub(crate) fn table_run_block(&self, kind: GeneratorKind) -> Option<String> {
        let state = self.table_generator.mappings.get(&kind)?;
        let roles = self.table_generator.generators[&kind].roles();
        let missing = state.mapping.missing_required(&roles);
        if !missing.is_empty() {
            let names: Vec<String> = missing.iter().map(|r| role_label(*r)).collect();
            return Some(t!("table_gen.missing_roles", roles = names.join(", ")).to_string());
        }
        for group in role_groups(kind, state.mapping.load_kind) {
            if group.iter().any(|r| state.mapping.is_mapped(*r)) {
                continue;
            }
            let names: Vec<String> = group.iter().map(|r| role_label(*r)).collect();
            return Some(if names.len() == 1 {
                t!("table_gen.need_load", role = names[0].as_str()).to_string()
            } else {
                t!("table_gen.need_one_of", roles = names.join(", ")).to_string()
            });
        }
        if !(state.axes.0.is_valid() && state.axes.1.is_valid()) {
            return Some(t!("table_gen.run_needs_axes").to_string());
        }
        None
    }

    /// A mark of everything a run reads from the setup (E4).
    fn table_setup_mark(&self, kind: GeneratorKind) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let state = self.table_generator.mappings.get(&kind)?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut roles: Vec<(String, &String)> = state
            .mapping
            .assignments
            .iter()
            .map(|(role, name)| (format!("{role:?}"), name))
            .collect();
        roles.sort();
        roles.hash(&mut h);
        format!("{:?}", state.mapping.load_kind).hash(&mut h);
        state.axes.0.edges_text().hash(&mut h);
        state.axes.1.edges_text().hash(&mut h);
        let mut params: Vec<(String, String)> = self.table_generator.generators[&kind]
            .get_config()
            .parameters
            .into_iter()
            .collect();
        params.sort();
        params.hash(&mut h);
        if kind == GeneratorKind::FuelCorrection {
            let filter = &self.table_generator.fuel_filter;
            filter
                .is_active()
                .then(|| filter.formula.trim().to_string())
                .hash(&mut h);
        }
        // These two take their sensor delay from the session's Lambda Delay table
        if matches!(
            kind,
            GeneratorKind::AccelEnrich | GeneratorKind::FuelCorrection
        ) && let Some(delay) = self.table_generator.table(GeneratorKind::LambdaDelay)
        {
            let logs: Vec<u64> = delay.logs.iter().map(|l| l.id).collect();
            (logs, delay.accepted_count()).hash(&mut h);
            delay.axes.0.edges_text().hash(&mut h);
            delay.axes.1.edges_text().hash(&mut h);
        }
        Some(h.finish())
    }

    /// Whether the setup differs from the one this log's events in the table were run with.
    pub(crate) fn table_setup_changed(&self, kind: GeneratorKind, file_index: usize) -> bool {
        let load_id = self.files[file_index].load_id;
        // The mapping may still be another log's (it is made for the log the Setup shows)
        if self
            .table_generator
            .mappings
            .get(&kind)
            .is_none_or(|m| m.load_id != load_id)
        {
            return false;
        }
        let in_table = self
            .table_generator
            .table(kind)
            .is_some_and(|acc| acc.logs.iter().any(|l| l.id == load_id));
        let ran = self.table_generator.run_marks.get(&(kind, load_id));
        in_table && ran.is_some() && ran.copied() != self.table_setup_mark(kind)
    }

    /// The centre of a table tool before its first run (A2): the channels found and one
    /// primary button.
    fn render_table_first_run(
        &mut self,
        ui: &mut egui::Ui,
        kind: GeneratorKind,
        file_index: usize,
    ) {
        self.ensure_table_mapping(kind, file_index);
        let roles = self.table_generator.generators[&kind].roles();
        let missing: Vec<String> = self
            .table_generator
            .mappings
            .get(&kind)
            .map(|state| {
                roles
                    .iter()
                    .filter(|spec| !state.mapping.is_mapped(spec.role))
                    .map(|spec| role_label(spec.role))
                    .collect()
            })
            .unwrap_or_default();
        ui.label(
            egui::RichText::new(t!(
                "table_gen.channels_found",
                found = roles.len() - missing.len(),
                total = roles.len()
            ))
            .color(self.tokens.ink_muted),
        );
        if !missing.is_empty() {
            ui.label(
                egui::RichText::new(t!("table_gen.channels_missing", roles = missing.join(", ")))
                    .small()
                    .color(self.tokens.ink_subtle),
            );
        }
        ui.add_space(8.0);
        let block = self.table_run_block(kind);
        let label = t!(
            "table_gen.run_on",
            file = self.files[file_index].name.as_str()
        );
        let run = components::disabled_reason(
            ui,
            block.is_none(),
            block.clone().unwrap_or_default(),
            |ui| components::button(ui, Kind::Primary, None, label.as_ref()),
        );
        if run.clicked() {
            self.run_table_generator(kind, file_index);
        }
        if let Some(reason) = block {
            ui.label(
                egui::RichText::new(format!(
                    "{} {reason}",
                    crate::ui::components::Status::Danger.icon()
                ))
                .small()
                .color(self.tokens.danger),
            );
        }
        ui.add_space(4.0);
    }

    /// Step 3 of the setup, pinned at the bottom of the panel: the log, *Run* with the reason
    /// it is off, and what the run does to the table.
    fn render_table_run(&mut self, ui: &mut egui::Ui, kind: GeneratorKind, file_index: usize) {
        ui.separator();
        ui.label(egui::RichText::new(t!("table_gen.step_run")).strong());
        ui.label(
            egui::RichText::new(self.files[file_index].name.as_str())
                .small()
                .color(self.tokens.ink_subtle),
        );
        let block = self.table_run_block(kind);
        let plan = self.table_run_plan(kind, file_index);
        let label = match &plan {
            TableRun::First => t!("table_gen.run"),
            TableRun::Add => t!("table_gen.add_file"),
            TableRun::Rerun => t!("table_gen.rerun"),
            TableRun::StartNew { .. } => t!("table_gen.start_new"),
        };
        let run = components::disabled_reason(
            ui,
            block.is_none(),
            block.clone().unwrap_or_default(),
            |ui| components::button(ui, Kind::Primary, None, label.as_ref()),
        );
        if run.clicked() {
            self.run_table_generator(kind, file_index);
        }
        let note = |ui: &mut egui::Ui, status: crate::ui::components::Status, text: &str| {
            let color = match status {
                crate::ui::components::Status::Danger => self.tokens.danger,
                _ => self.tokens.warning,
            };
            ui.label(
                egui::RichText::new(format!("{} {text}", status.icon()))
                    .small()
                    .color(color),
            );
        };
        if let Some(reason) = &block {
            note(ui, crate::ui::components::Status::Danger, reason);
        }
        if matches!(plan, TableRun::Rerun) && self.table_setup_changed(kind, file_index) {
            note(
                ui,
                crate::ui::components::Status::Warning,
                &t!("table_gen.setup_changed"),
            );
        }
        // Why this run does not add to the table, and what the new table leaves out
        if let TableRun::StartNew { reason, drops } = &plan {
            let mut text = reason.text();
            if !drops.is_empty() {
                text.push(' ');
                text.push_str(&t!("table_gen.new_table_drops", logs = drops.join(", ")));
            }
            note(ui, crate::ui::components::Status::Warning, &text);
        }
        if let Some(err) = self.table_generator.last_error.get(&kind) {
            note(ui, crate::ui::components::Status::Danger, err);
        }
    }

    /// Make sure a mapping exists for the current generator and file,
    /// re-suggesting when the file changed.
    fn ensure_table_mapping(&mut self, kind: GeneratorKind, file_index: usize) {
        let load_id = self.files[file_index].load_id;
        if self
            .table_generator
            .mappings
            .get(&kind)
            .is_some_and(|m| m.load_id == load_id)
        {
            return;
        }
        self.suggest_table_mapping(kind, file_index, true);
    }

    fn suggest_table_mapping(
        &mut self,
        kind: GeneratorKind,
        file_index: usize,
        keep_overrides: bool,
    ) {
        let prev = keep_overrides
            .then(|| self.table_generator.mappings.get(&kind))
            .flatten()
            .map(|m| m.mapping.clone());
        let suggestion = self.mapping_for(kind, file_index, prev.as_ref());
        let mapping = suggestion.mapping;
        let file = &self.files[file_index];
        let generator = &self.table_generator.generators[&kind];
        // While a table exists, a log on the same basis is set up on the table's axes, so
        // *Add* adds. Axes made from this log's own data would differ and replace the table.
        let own = generator.default_axes(&file.log, &mapping);
        let basis = AxisBasis::of(&file.log, &mapping, &own.1);
        let from_table = self.table_axes_for(kind, &basis);
        let table_axes = from_table.is_some();
        let axes = from_table.unwrap_or(own);
        let state = MappingState {
            load_id: file.load_id,
            x_text: axes.0.edges_text(),
            y_text: axes.1.edges_text(),
            basis: Some((basis_key(file.load_id, &mapping), basis)),
            table_axes,
            mapping,
            ambiguous: suggestion.ambiguous,
            candidates: suggestion.candidates,
            axes,
        };
        self.table_generator.mappings.insert(kind, state);
        if kind == GeneratorKind::FuelCorrection && self.table_generator.fuel.grid.is_some() {
            self.resuggest_fuel_load_map(file_index);
        }
    }

    /// The axes of `kind`'s table, when it holds a log and was run on `basis`.
    fn table_axes_for(
        &self,
        kind: GeneratorKind,
        basis: &AxisBasis,
    ) -> Option<(AxisSpec, AxisSpec)> {
        let acc = self.table_generator.accumulators.get(&kind)?;
        let same = self.table_generator.basis.get(&kind) == Some(basis);
        (!acc.logs.is_empty() && same).then(|| acc.axes.clone())
    }

    /// Make the mapping's [`AxisBasis`] again when the file, the load kind or a channel behind
    /// an axis changed since it was made.
    fn ensure_table_basis(&mut self, kind: GeneratorKind, file_index: usize) {
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let tg = &mut self.table_generator;
        let Some(state) = tg.mappings.get_mut(&kind) else {
            return;
        };
        let key = basis_key(file.load_id, &state.mapping);
        if state.basis.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let own = tg.generators[&kind].default_axes(&file.log, &state.mapping);
        let basis = AxisBasis::of(&file.log, &state.mapping, &own.1);
        state.basis = Some((key, basis));
    }

    /// What *Run* does now for `file_index`: start, add, re-run, or start a new table with the
    /// reason and the logs that leave it. A file joins a table only on the table's own axes
    /// and on the same basis (what the Y axis is, channel units, gauge or absolute), so no log
    /// is binned on axes in another unit and no multi-log table is replaced by a button that
    /// says "Add" (D1).
    pub(crate) fn table_run_plan(&mut self, kind: GeneratorKind, file_index: usize) -> TableRun {
        self.ensure_table_basis(kind, file_index);
        let tg = &self.table_generator;
        let Some(acc) = tg.accumulators.get(&kind).filter(|a| !a.logs.is_empty()) else {
            return TableRun::First;
        };
        let (Some(state), Some(file)) = (tg.mappings.get(&kind), self.files.get(file_index)) else {
            return TableRun::First;
        };
        // The basis first: a MAP / TPS switch also changes the axes, and "another load" is
        // the reason the user can act on. A table with no recorded basis is not trusted.
        let reason = match (tg.basis.get(&kind), &state.basis) {
            (Some(table), Some((_, log))) => match table.difference(log) {
                Some(d) => Some(NewTableReason::Basis(d)),
                None => (acc.axes != state.axes).then_some(NewTableReason::Axes),
            },
            _ => Some(NewTableReason::Axes),
        };
        match reason {
            Some(reason) => TableRun::StartNew {
                reason,
                drops: acc
                    .logs
                    .iter()
                    .filter(|l| l.id != file.load_id)
                    .map(|l| l.name.clone())
                    .collect(),
            },
            None if acc.contains_log(file.load_id) => TableRun::Rerun,
            None => TableRun::Add,
        }
    }

    /// The table of `kind` holds no log any more (cleared, its last log removed or closed):
    /// forget its basis, and give a mapping that was set up on the table's axes the axes of
    /// its own log again. A pasted fuel table keeps its axes.
    pub(crate) fn table_emptied(&mut self, kind: GeneratorKind) {
        let tg = &mut self.table_generator;
        if tg
            .accumulators
            .get(&kind)
            .is_some_and(|a| !a.logs.is_empty())
        {
            return;
        }
        tg.basis.remove(&kind);
        let pasted = kind == GeneratorKind::FuelCorrection && tg.fuel.grid.is_some();
        let Some(state) = tg.mappings.get_mut(&kind) else {
            return;
        };
        if !std::mem::take(&mut state.table_axes) || pasted {
            return;
        }
        if let Some(file) = self.files.iter().find(|f| f.load_id == state.load_id) {
            state.axes = tg.generators[&kind].default_axes(&file.log, &state.mapping);
            state.x_text = state.axes.0.edges_text();
            state.y_text = state.axes.1.edges_text();
        }
    }

    /// Put the Fuel Correction mapping on the pasted table's axes. An axis the table cannot
    /// give (fewer than two breakpoints after the unit map) is reported, not guessed.
    fn apply_fuel_axes(&mut self) {
        let kind = GeneratorKind::FuelCorrection;
        let Some(grid) = self.table_generator.fuel.grid.as_ref() else {
            return;
        };
        let layout = self.table_generator.fuel.layout;
        let Some(state) = self.table_generator.mappings.get_mut(&kind) else {
            return;
        };
        match fc::pasted_axes(grid, state.mapping.load_kind, layout) {
            Ok(axes) => {
                state.x_text = axes.0.edges_text();
                state.y_text = axes.1.edges_text();
                state.axes = axes;
                self.table_generator.last_error.remove(&kind);
            }
            Err(e) => {
                self.table_generator
                    .last_error
                    .insert(kind, format!("{}: {e}", t!("fuel.bad_axes")));
            }
        }
    }

    /// Suggest the load-axis unit map again for the pasted table's load breakpoints against the
    /// mapped load channel, then put the tool on the table's axes. Runs after a paste, a change
    /// of layout, of MAP / TPS, or of the load channel (same rule as the histogram's paste); a
    /// map the user picks by hand is kept until one of those changes.
    fn resuggest_fuel_load_map(&mut self, file_index: usize) -> Option<AxisUnitMap> {
        let fuel = &self.table_generator.fuel;
        let grid = fuel.grid.as_ref()?;
        let load_bps = if fuel.layout.load_across_top {
            grid.x_breakpoints()
        } else {
            grid.y_breakpoints()
        };
        let suggestion = self
            .table_generator
            .mappings
            .get(&GeneratorKind::FuelCorrection)
            .and_then(|m| {
                mapped_column(
                    &self.files[file_index].log,
                    &m.mapping,
                    m.mapping.load_kind.role(),
                )
                .ok()
                .flatten()
            })
            .and_then(|load| AxisUnitMap::suggest(load_bps, &load));
        self.table_generator.fuel.layout.load_map = suggestion.unwrap_or_default();
        self.apply_fuel_axes();
        suggestion
    }

    /// Paste a fuel table from the clipboard (strict parse), guess its layout and the load
    /// axis unit, and put the tool on its breakpoints.
    fn paste_fuel_table(&mut self, file_index: usize) {
        let text = arboard::Clipboard::new()
            .ok()
            .and_then(|mut c| c.get_text().ok());
        self.paste_fuel_text(file_index, text.as_deref());
    }

    /// Read `text` as the fuel table and leave the result under the Paste button (E3). A
    /// refused table changes nothing else. `None` is a clipboard with no text.
    pub(crate) fn paste_fuel_text(&mut self, file_index: usize, text: Option<&str>) {
        let failed = t!("fuel.paste_failed");
        let grid = match text.map(parse_table) {
            Some(Ok(g)) => g,
            Some(Err(e)) => {
                self.table_generator.fuel.notice = Some(PasteNotice::error(failed, e.to_string()));
                return;
            }
            None => {
                self.table_generator.fuel.notice =
                    Some(PasteNotice::error(failed, t!("fuel.clipboard_empty")));
                return;
            }
        };
        self.table_generator.fuel.layout.load_across_top = fc::guess_load_across_top(&grid);
        let (cols, rows) = grid.size();
        self.table_generator.fuel.grid = Some(grid);
        self.table_generator.fuel.tune_values = None;
        let suggestion = self.resuggest_fuel_load_map(file_index);
        self.table_generator.selected_cell = None;
        let lead = match &suggestion {
            Some(map) => t!(
                "fuel.pasted_with_map",
                cols = cols,
                rows = rows,
                map = unit_map_label(*map)
            ),
            None => t!("fuel.pasted", cols = cols, rows = rows),
        };
        self.table_generator.fuel.notice = Some(PasteNotice {
            status: if suggestion.is_some() {
                Status::Warning
            } else {
                Status::Success
            },
            lead: lead.to_string(),
            rest: String::new(),
        });
    }

    /// Use a table of the log's tune as the fuel table: the same strict parse as a paste, with
    /// the layout known (load down the side, T3) instead of guessed.
    fn fuel_table_from_tune(&mut self, file_index: usize, table: &crate::tune::TuneTable) {
        let Some(tune) = self.files[file_index].tune().cloned() else {
            return;
        };
        let grid = match tune.grid(table) {
            Ok(g) => g,
            Err(e) => {
                self.table_generator.fuel.notice =
                    Some(PasteNotice::error(t!("fuel.paste_failed"), e.to_string()));
                return;
            }
        };
        let label = grid.tune_table.clone().unwrap_or_default();
        self.table_generator.fuel.layout.load_across_top = false;
        self.table_generator.fuel.grid = Some(grid);
        self.table_generator.fuel.tune_values = tune
            .table_values(table.name)
            .map(|v| (table.name, v.to_vec()));
        let suggestion = self.resuggest_fuel_load_map(file_index);
        self.table_generator.selected_cell = None;
        let taken = t!("tune.taken", table = label);
        self.table_generator.fuel.notice = Some(PasteNotice::pasted(
            taken,
            suggestion.map(unit_map_label),
            String::new(),
        ));
    }

    /// Put the Knock Map on an ignition table's breakpoints: RPM across, load down (Q7).
    fn knock_axes_from_tune(&mut self, file_index: usize, table: &crate::tune::TuneTable) {
        let kind = GeneratorKind::KnockMap;
        let Some(tune) = self.files[file_index].tune().cloned() else {
            return;
        };
        let Some(state) = self.table_generator.mappings.get_mut(&kind) else {
            return;
        };
        let axes = tune.grid(table).and_then(|grid| {
            fc::pasted_axes(&grid, state.mapping.load_kind, fc::PastedLayout::default())
        });
        match axes {
            Ok(axes) => {
                state.x_text = axes.0.edges_text();
                state.y_text = axes.1.edges_text();
                state.axes = axes;
                self.table_generator.last_error.remove(&kind);
                let label = table.label();
                self.show_toast_success(&t!("tune.used", table = label));
            }
            Err(e) => self.show_toast_error(&format!("{}: {e}", t!("tune.bad_axes"))),
        }
    }

    fn render_table_setup(&mut self, ui: &mut egui::Ui, kind: GeneratorKind, file_index: usize) {
        let channel_options = self.name_list(file_index, false);
        let roles = self.table_generator.generators[&kind].roles();
        let tokens = self.tokens;
        let Some(state) = self.table_generator.mappings.get_mut(&kind) else {
            return;
        };

        // --- 1 Channels ---------------------------------------------------
        // Shown: the roles a run needs, the roles of a "one of" group, a role with two
        // close candidates, and Fuel Correction's target (no target, no correction). The
        // others are found by themselves in most logs and sit in a closed section.
        let groups = role_groups(kind, state.mapping.load_kind);
        let unmet: Vec<ChannelRole> = groups
            .iter()
            .filter(|g| !g.iter().any(|r| state.mapping.is_mapped(*r)))
            .flatten()
            .copied()
            .collect();
        let no_target = kind == GeneratorKind::FuelCorrection
            && !state.mapping.is_mapped(ChannelRole::LambdaTarget);
        let shown = |spec: &RoleSpec, state: &MappingState| {
            spec.required
                || groups.iter().flatten().any(|r| *r == spec.role)
                || state.ambiguous.contains(&spec.role)
                || (kind == GeneratorKind::FuelCorrection && spec.role == ChannelRole::LambdaTarget)
        };
        let (main, optional): (Vec<&RoleSpec>, Vec<&RoleSpec>) =
            roles.iter().partition(|spec| shown(spec, state));
        let optional_found = optional
            .iter()
            .filter(|spec| state.mapping.is_mapped(spec.role))
            .count();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(t!("table_gen.step_channels")).strong());
            if ui.small_button(t!("table_gen.auto_detect")).clicked() {
                // Handled below (needs &mut self).
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::unique("table_gen_redetect"), true));
            }
        });
        let mut role_row = |ui: &mut egui::Ui, spec: &RoleSpec| {
            {
                let label = if spec.required {
                    format!("{} *", role_label(spec.role))
                } else {
                    role_label(spec.role)
                };
                ui.label(label).on_hover_text(role_hint(spec.role));
                let current = state.mapping.get(spec.role).map(str::to_string);
                let mut changed: Option<Option<String>> = None;
                let mut chosen = current.clone();
                // A long channel name would otherwise widen the side panel
                let width = (ui.available_width() - 40.0).clamp(120.0, 320.0);
                if crate::ui::channel_list::pick_name_made(
                    ui,
                    ("table_gen_role", kind.id(), spec.role),
                    &channel_options,
                    &mut chosen,
                    &t!("table_gen.none"),
                    Some(width),
                    || {
                        state
                            .candidates
                            .get(&spec.role)
                            .map(|c| c.iter().map(|c| c.channel.clone()).collect())
                            .unwrap_or_default()
                    },
                ) {
                    changed = Some(chosen);
                }
                if let Some(new) = changed {
                    if matches!(spec.role, ChannelRole::Map | ChannelRole::Tps) {
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(egui::Id::unique("fuel_resuggest"), true));
                    }
                    state.mapping.set(spec.role, new);
                    state.ambiguous.retain(|r| *r != spec.role);
                }
                let mapped = state.mapping.is_mapped(spec.role);
                if state.ambiguous.contains(&spec.role) {
                    ui.label(egui::RichText::new(icon::WARNING).color(tokens.warning))
                        .on_hover_text(t!("table_gen.ambiguous_hint"));
                } else if spec.required && !mapped {
                    ui.label(egui::RichText::new(icon::WARNING_OCTAGON).color(tokens.danger))
                        .on_hover_text(t!("table_gen.required_hint"));
                } else if unmet.contains(&spec.role) {
                    ui.label(egui::RichText::new(icon::WARNING_OCTAGON).color(tokens.danger))
                        .on_hover_text(t!("table_gen.group_hint"));
                } else if no_target && spec.role == ChannelRole::LambdaTarget {
                    ui.label(egui::RichText::new(icon::WARNING).color(tokens.warning))
                        .on_hover_text(t!("table_gen.no_target"));
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        };
        egui::Grid::new(format!("table_gen_roles_{}", kind.id()))
            .num_columns(3)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                for spec in &main {
                    role_row(ui, spec);
                }
            });
        if no_target {
            ui.label(
                egui::RichText::new(format!(
                    "{} {}",
                    crate::ui::components::Status::Warning.icon(),
                    t!("table_gen.no_target")
                ))
                .small()
                .color(tokens.warning),
            );
        }
        if !optional.is_empty() {
            let found = optional_found;
            components::Section::new("table.optional", t!("table_gen.optional_channels"))
                .summary(t!(
                    "table_gen.optional_summary",
                    found = found,
                    total = optional.len()
                ))
                .default_open(false)
                .show(ui, |ui| {
                    egui::Grid::new(format!("table_gen_optional_{}", kind.id()))
                        .num_columns(3)
                        .spacing([8.0, 4.0])
                        .show(ui, |ui| {
                            for spec in &optional {
                                role_row(ui, spec);
                            }
                        });
                });
        }

        if matches!(
            kind,
            GeneratorKind::LambdaDelay | GeneratorKind::FuelCorrection | GeneratorKind::KnockMap
        ) {
            ui.horizontal(|ui| {
                ui.label(t!("table_gen.load_axis"));
                let mut lk = state.mapping.load_kind;
                ui.selectable_value(&mut lk, LoadKind::Map, LoadKind::Map.label());
                ui.selectable_value(&mut lk, LoadKind::Tps, LoadKind::Tps.label());
                if lk != state.mapping.load_kind {
                    state.mapping.load_kind = lk;
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::unique("fuel_resuggest"), true));
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::unique("table_gen_reaxis"), true));
                }
            });
        }

        // --- Fuel table (Fuel Correction only) -------------------------------
        let fuel_pasted =
            kind == GeneratorKind::FuelCorrection && self.table_generator.fuel.grid.is_some();
        ui.add_space(8.0);
        ui.label(egui::RichText::new(t!("table_gen.step_table")).strong());
        if kind == GeneratorKind::FuelCorrection {
            let tool_load = state.mapping.load_kind.label();
            let fuel = &mut self.table_generator.fuel;
            let source = fuel.grid.as_ref().map(|grid| {
                let (cols, rows) = grid.size();
                crate::ui::table_block::source_line(grid.tune_table.as_deref(), cols, rows)
            });
            let head = crate::ui::table_block::Block {
                title: t!("fuel.table").to_string(),
                paste: Some((
                    t!("fuel.paste").to_string(),
                    t!("fuel.paste_hint").to_string(),
                )),
                tune: self.files[file_index].tune().map(|t| t.as_ref()),
                kinds: &[crate::tune::TableKind::Fuel],
                notice: fuel.notice.as_ref(),
                source,
                empty: t!("fuel.no_table").to_string(),
            }
            .show(ui, |t| crate::ui::tune::load_refusal(t, tool_load));
            if head.paste {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::unique("fuel_paste"), true));
            }
            if let Some(table) = head.from_tune {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::unique("fuel_from_tune"), Some(table)));
            }
            if head.clear {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::unique("fuel_clear"), true));
            }
            if fuel.grid.is_some() {
                let mut layout = fuel.layout;
                crate::ui::table_block::layout(
                    ui,
                    "fuel",
                    &mut layout.load_across_top,
                    &mut layout.load_map,
                );
                if layout.load_across_top != fuel.layout.load_across_top {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::unique("fuel_resuggest"), true));
                }
                if layout != fuel.layout {
                    fuel.layout = layout;
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::unique("table_gen_reaxis"), true));
                }
            }
        }

        // The Knock Map on the ignition table's breakpoints (tune design Q7)
        if kind == GeneratorKind::KnockMap {
            ui.add_space(6.0);
            let tool_load = state.mapping.load_kind.label();
            let head = crate::ui::table_block::Block {
                title: t!("table_block.ignition_title").to_string(),
                paste: None,
                tune: self.files[file_index].tune().map(|t| t.as_ref()),
                kinds: &[crate::tune::TableKind::Ignition],
                notice: None,
                source: None,
                empty: t!("table_block.ignition_empty").to_string(),
            }
            .show(ui, |t| crate::ui::tune::load_refusal(t, tool_load));
            if let Some(table) = head.from_tune {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::unique("knock_from_tune"), Some(table)));
            }
        }

        // --- Axes ---------------------------------------------------------
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(t!("table_gen.axes")).color(tokens.ink_muted));
            if ui.small_button(t!("table_gen.reset_axes")).clicked() {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::unique("table_gen_reaxis"), true));
            }
        });
        if fuel_pasted {
            ui.label(
                egui::RichText::new(t!(
                    "fuel.axes_from_table",
                    x = state.axes.0.bins(),
                    y = state.axes.1.bins()
                ))
                .small()
                .color(self.tokens.ink_subtle),
            );
        }
        for (i, (text, axis)) in [
            (&mut state.x_text, &mut state.axes.0),
            (&mut state.y_text, &mut state.axes.1),
        ]
        .into_iter()
        .enumerate()
        .filter(|_| !fuel_pasted)
        {
            let valid = AxisSpec::parse_edges(text.as_str()).is_some();
            ui.horizontal(|ui| {
                ui.label(axis.header());
                ui.label(if valid {
                    egui::RichText::new(t!("table_gen.bins", n = axis.bins()))
                        .small()
                        .color(self.tokens.ink_subtle)
                } else {
                    egui::RichText::new(format!(
                        "{} {}",
                        crate::ui::components::Status::Danger.icon(),
                        t!("table_gen.invalid_axis")
                    ))
                    .small()
                    .color(self.tokens.danger)
                });
            });
            let resp = ui.add(
                egui::TextEdit::singleline(text)
                    .id_salt(format!("table_gen_axis_{}_{}", kind.id(), i))
                    .desired_width(f32::INFINITY),
            );
            if resp.changed()
                && let Some(edges) = AxisSpec::parse_edges(text.as_str())
            {
                *axis = AxisSpec::new(axis.label.clone(), axis.unit.clone(), edges);
            }
        }

        // --- Advanced: formula filter and parameters -------------------------
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(t!("table_gen.advanced"))
                .small()
                .color(tokens.ink_subtle),
        );
        if kind == GeneratorKind::FuelCorrection {
            let active = self.table_generator.fuel_filter.is_active();
            let summary = if active {
                self.table_generator.fuel_filter.formula.trim().to_string()
            } else {
                t!("table_gen.filter_off").to_string()
            };
            components::Section::new("table.filter", t!("table_gen.filter"))
                .summary(summary)
                .default_open(false)
                .show(ui, |ui| {
                    crate::ui::expression_filter::editor(
                        ui,
                        "fuel_correction",
                        &mut self.table_generator.fuel_filter,
                        &self.files[file_index],
                    );
                });
        }
        let generator = self
            .table_generator
            .generators
            .get_mut(&kind)
            .expect("generator registered");
        // A dot on the closed section says a parameter is not at its default
        let defaults = kind.create().get_config();
        let changed_params = generator.get_config().parameters != defaults.parameters;
        let summary = if changed_params {
            format!("\u{25CF} {}", t!("table_gen.params_changed"))
        } else {
            t!("table_gen.params_default").to_string()
        };
        components::Section::new("table.params", t!("table_gen.parameters"))
            .summary(summary)
            .default_open(false)
            .show(ui, |ui| {
                if changed_params
                    && components::button_sm(ui, Kind::Ghost, None, t!("table_gen.reset_params"))
                        .clicked()
                {
                    generator.set_config(&defaults);
                }
                let mut config = generator.get_config();
                let mut changed = false;
                egui::Grid::new(format!("table_gen_params_{}", kind.id()))
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        for p in generator.params() {
                            ui.label(param_label(kind, &p))
                                .on_hover_text(param_tip(kind, &p));
                            match p.kind {
                                TableParamKind::Float { min, max, speed } => {
                                    let mut v: f64 = config
                                        .parameters
                                        .get(p.key)
                                        .and_then(|s| s.parse().ok())
                                        .unwrap_or(min);
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut v)
                                                .range(min..=max)
                                                .speed(speed),
                                        )
                                        .changed()
                                    {
                                        config.parameters.insert(p.key.to_string(), v.to_string());
                                        changed = true;
                                    }
                                }
                                TableParamKind::Integer { min, max } => {
                                    let mut v: i64 = config
                                        .parameters
                                        .get(p.key)
                                        .and_then(|s| s.parse().ok())
                                        .unwrap_or(min);
                                    if ui
                                        .add(egui::DragValue::new(&mut v).range(min..=max))
                                        .changed()
                                    {
                                        config.parameters.insert(p.key.to_string(), v.to_string());
                                        changed = true;
                                    }
                                }
                                TableParamKind::Choice(choices) => {
                                    let current =
                                        config.parameters.get(p.key).cloned().unwrap_or_default();
                                    egui::ComboBox::from_id_salt(format!(
                                        "table_gen_param_{}_{}",
                                        kind.id(),
                                        p.key
                                    ))
                                    .selected_text(current.clone())
                                    .show_ui(ui, |ui| {
                                        for c in choices {
                                            if ui.selectable_label(current == *c, *c).clicked() {
                                                config
                                                    .parameters
                                                    .insert(p.key.to_string(), c.to_string());
                                                changed = true;
                                            }
                                        }
                                    });
                                }
                            }
                            ui.end_row();
                        }
                    });
                if changed {
                    generator.set_config(&config);
                }
            });

        // Deferred actions that need `&mut self` outside the borrows above.
        let redetect = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("table_gen_redetect")))
            .unwrap_or(false);
        let reaxis = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("table_gen_reaxis")))
            .unwrap_or(false);
        let fuel_paste = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("fuel_paste")))
            .unwrap_or(false);
        let fuel_clear = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("fuel_clear")))
            .unwrap_or(false);
        let fuel_resuggest = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("fuel_resuggest")))
            .unwrap_or(false);
        let fuel_from_tune = ui
            .ctx()
            .data_mut(|d| {
                d.remove_temp::<Option<crate::tune::TuneTable>>(egui::Id::unique("fuel_from_tune"))
            })
            .flatten();
        if let Some(table) = fuel_from_tune {
            self.fuel_table_from_tune(file_index, &table);
        } else if fuel_paste {
            self.paste_fuel_table(file_index);
        } else if fuel_clear {
            self.table_generator.fuel.notice = None;
            self.table_generator.fuel.grid = None;
            self.table_generator.fuel.tune_values = None;
            self.table_generator.last_error.remove(&kind);
            if let Some(state) = self.table_generator.mappings.get_mut(&kind) {
                let generator = &self.table_generator.generators[&kind];
                state.axes = generator.default_axes(&self.files[file_index].log, &state.mapping);
                state.x_text = state.axes.0.edges_text();
                state.y_text = state.axes.1.edges_text();
            }
        }
        let knock_from_tune = ui
            .ctx()
            .data_mut(|d| {
                d.remove_temp::<Option<crate::tune::TuneTable>>(egui::Id::unique("knock_from_tune"))
            })
            .flatten();
        if let Some(table) = knock_from_tune {
            self.knock_axes_from_tune(file_index, &table);
        }
        if redetect {
            self.suggest_table_mapping(kind, file_index, false);
        } else if fuel_resuggest && fuel_pasted {
            self.resuggest_fuel_load_map(file_index);
        } else if reaxis && fuel_pasted {
            self.apply_fuel_axes();
        } else if reaxis && let Some(state) = self.table_generator.mappings.get_mut(&kind) {
            let generator = &self.table_generator.generators[&kind];
            state.axes = generator.default_axes(&self.files[file_index].log, &state.mapping);
            state.x_text = state.axes.0.edges_text();
            state.y_text = state.axes.1.edges_text();
        }
    }

    /// Run the current generator on `file_index` and fold the events into the accumulator
    /// when [`Self::table_run_plan`] says the file joins it; else the run starts a new table.
    /// Axes and their basis are frozen when the accumulator is created.
    pub(crate) fn run_table_generator(&mut self, kind: GeneratorKind, file_index: usize) {
        // First: it also makes the mapping's basis, which the clone below carries
        let axes_match = matches!(
            self.table_run_plan(kind, file_index),
            TableRun::Add | TableRun::Rerun
        );
        let Some(state) = self.table_generator.mappings.get(&kind).cloned() else {
            return;
        };
        let file = &self.files[file_index];
        let delay_grid = if matches!(
            kind,
            GeneratorKind::AccelEnrich | GeneratorKind::FuelCorrection
        ) {
            self.table_generator
                .accumulators
                .get(&GeneratorKind::LambdaDelay)
                .filter(|a| !a.is_empty())
                .map(|a| a.grid(0))
        } else {
            None
        };
        let filter = &self.table_generator.fuel_filter;
        let filter = (kind == GeneratorKind::FuelCorrection && filter.is_active())
            .then(|| filter.formula.clone());
        let tune_values = (kind == GeneratorKind::FuelCorrection)
            .then_some(self.table_generator.fuel.tune_values.as_ref())
            .flatten()
            .map(|(n, v)| (*n, v.as_slice()));
        let generator = self.table_generator.generators[&kind].as_ref();
        let result = self.run_generator(
            generator,
            kind,
            file_index,
            &state.mapping,
            &state.axes,
            delay_grid.as_ref(),
            filter.as_deref(),
            tune_values,
            &rust_i18n::locale(),
        );
        match result {
            Ok((events, mut report)) => {
                // One table, one filter: say so when this run's filter differs from a log
                // already in the table (the earlier events keep the filter they were run with).
                if axes_match
                    && let Some(acc) = self.table_generator.accumulators.get(&kind)
                    && acc.logs.iter().any(|l| l.report.filter != report.filter)
                {
                    let mixed = t!(
                        "filter.mixed",
                        filter = report.filter.as_deref().unwrap_or("none")
                    )
                    .to_string();
                    report.attention.push(mixed.clone());
                    report.warnings.push(mixed);
                }
                // Without a target the correction measures are empty: show what there is
                let no_target = kind == GeneratorKind::FuelCorrection
                    && !state.mapping.is_mapped(ChannelRole::LambdaTarget);
                if no_target {
                    report
                        .attention
                        .push(t!("table_gen.no_target_after").to_string());
                }
                let mark = self.table_setup_mark(kind);
                let (load_id, name) = (file.load_id, file.name.clone());
                let measures = self.table_generator.generators[&kind].measures();
                let acc = if axes_match {
                    self.table_generator
                        .accumulators
                        .get_mut(&kind)
                        .expect("checked")
                } else {
                    if let Some((_, basis)) = &state.basis {
                        self.table_generator.basis.insert(kind, basis.clone());
                    }
                    self.table_generator.accumulators.insert(
                        kind,
                        TableAccumulator::new(kind, state.axes.clone(), measures),
                    );
                    self.table_generator
                        .accumulators
                        .get_mut(&kind)
                        .expect("just inserted")
                };
                let summary = report.summary();
                let measured = acc.measures.iter().position(|m| m.key == "measured_lambda");
                acc.add_log(load_id, &name, events, report.clone());
                let only_log = acc.logs.len() == 1;
                if let Some(mark) = mark {
                    self.table_generator.run_marks.insert((kind, load_id), mark);
                }
                // With no target the correction measures are empty: show measured lambda
                // in their place, and go back to the correction when a later run has one.
                // A measure the user picked that has data is left alone.
                let shown = self
                    .table_generator
                    .measure
                    .get(&kind)
                    .copied()
                    .unwrap_or(0);
                if no_target
                    && let Some(measured) = measured
                    && shown < measured
                    && only_log
                {
                    self.table_generator.measure.insert(kind, measured);
                    self.table_generator.auto_measure = true;
                } else if kind == GeneratorKind::FuelCorrection
                    && !no_target
                    && self.table_generator.auto_measure
                {
                    self.table_generator.auto_measure = false;
                    if Some(shown) == measured {
                        self.table_generator.measure.insert(kind, 0);
                    }
                }
                self.table_generator.last_report.insert(kind, report);
                self.table_generator.last_error.remove(&kind);
                self.table_generator.selected_cell = None;
                self.show_toast(&summary);
            }
            Err(RunError::Filter(msg)) => {
                self.table_generator.last_error.insert(kind, msg.clone());
                self.show_toast_warning(&msg);
            }
            Err(RunError::Analysis(e)) => {
                self.table_generator.last_error.insert(kind, e.clone());
                self.show_toast_error(&e);
            }
        }
    }

    /// The suggested mapping of `kind`'s roles for a file (Fuel Correction's channel preferences
    /// included). Names in `keep` stay where the file has a channel of that exact name, and its
    /// load kind is kept (P6: the GUI and MCP `run_table_generator`).
    pub(crate) fn mapping_for(
        &self,
        kind: GeneratorKind,
        file_index: usize,
        keep: Option<&ChannelMapping>,
    ) -> crate::analysis::tables::channel_map::Suggestion {
        let file = &self.files[file_index];
        let generator = &self.table_generator.generators[&kind];
        let mut suggestion = suggest_mapping(
            &file.log,
            &generator.roles(),
            Some(&self.custom_normalizations),
        );
        if kind == GeneratorKind::FuelCorrection {
            fc::prefer_channels(&file.log, &mut suggestion.mapping);
        }
        if let Some(prev) = keep {
            let names: Vec<String> = file.log.channels.iter().map(|c| c.name()).collect();
            for (role, name) in &prev.assignments {
                if names.iter().any(|n| n == name) {
                    suggestion.mapping.assignments.insert(*role, name.clone());
                }
            }
            suggestion.mapping.load_kind = prev.load_kind;
        }
        suggestion
    }

    /// Run a generator over one file: the Fuel Correction filter (an invalid formula blocks the
    /// run), the run itself, and the tune warning (T6). Events carry the file's load id. The
    /// caller folds them into an accumulator (P6: the GUI *Run* and MCP).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_generator(
        &self,
        generator: &dyn TableAnalyzer,
        kind: GeneratorKind,
        file_index: usize,
        mapping: &ChannelMapping,
        axes: &(AxisSpec, AxisSpec),
        delay_table: Option<&crate::analysis::tables::TableGrid>,
        filter: Option<&str>,
        tune_values: Option<(&str, &[f64])>,
        locale: &str,
    ) -> Result<(Vec<TableEvent>, RunReport), RunError> {
        let file = &self.files[file_index];
        let keep = match filter.filter(|_| kind == GeneratorKind::FuelCorrection) {
            Some(formula) => Some(
                crate::expression::filter::evaluate_filter(formula, &file.log).map_err(|e| {
                    RunError::Filter(t!("filter.blocked", locale = locale, error = e).to_string())
                })?,
            ),
            None => None,
        };
        let ctx = GeneratorContext {
            delay_table,
            keep: keep.as_deref(),
        };
        let (mut events, mut report) = generator
            .analyze(&file.log, &file.name, mapping, axes, &ctx)
            .map_err(|e| RunError::Analysis(e.to_string()))?;
        report.filter = keep
            .is_some()
            .then(|| filter.unwrap_or("").trim().to_string());
        // A table from one log's tune, run on a log whose tune holds another (T6)
        if let Some((name, values)) = tune_values
            && let Some(own) = file.tune().and_then(|t| t.table_values(name))
            && own != values
        {
            let other = t!("tune.other_tune", locale = locale, table = name).to_string();
            report.attention.push(other.clone());
            report.warnings.push(other);
        }
        for e in &mut events {
            e.log_id = file.load_id;
        }
        Ok((events, report))
    }
}

impl UltraLogApp {
    /// A copy of the GUI's generator of `kind`, with the parameters the user set.
    pub(crate) fn generator_for(&self, kind: GeneratorKind) -> Box<dyn TableAnalyzer> {
        self.table_generator.generators[&kind].clone_box()
    }

    /// The GUI's Lambda Delay table, when it has events (the delay Accel Enrichment and Fuel
    /// Correction use).
    pub(crate) fn gui_delay_table(&self) -> Option<crate::analysis::tables::TableGrid> {
        self.table_generator
            .accumulators
            .get(&GeneratorKind::LambdaDelay)
            .filter(|a| !a.is_empty())
            .map(|a| a.grid(0))
    }

    /// Put a table made elsewhere (MCP `run_table_generator` with `show`, Q2) into the tool:
    /// its accumulator, the first file's mapping and the axes, the shown measure and, for a
    /// Fuel Correction on a table, that table. Switches to the tool and the first file's tab.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show_table_run(
        &mut self,
        kind: GeneratorKind,
        file_index: usize,
        suggestion: crate::analysis::tables::channel_map::Suggestion,
        acc: TableAccumulator,
        report: Option<RunReport>,
        measure: usize,
        fuel: Option<FuelTable>,
        filter: Option<&str>,
    ) {
        let axes = acc.axes.clone();
        let file = &self.files[file_index];
        let own =
            self.table_generator.generators[&kind].default_axes(&file.log, &suggestion.mapping);
        let basis = AxisBasis::of(&file.log, &suggestion.mapping, &own.1);
        let key = basis_key(file.load_id, &suggestion.mapping);
        self.table_generator.basis.insert(kind, basis.clone());
        self.table_generator.mappings.insert(
            kind,
            MappingState {
                load_id: self.files[file_index].load_id,
                x_text: axes.0.edges_text(),
                y_text: axes.1.edges_text(),
                basis: Some((key, basis)),
                table_axes: false,
                mapping: suggestion.mapping,
                ambiguous: suggestion.ambiguous,
                candidates: suggestion.candidates,
                axes,
            },
        );
        self.table_generator.accumulators.insert(kind, acc);
        // The table was not run with the GUI's setup: no mark says it was
        self.table_generator
            .run_marks
            .retain(|(k, _), _| *k != kind);
        match report {
            Some(r) => self.table_generator.last_report.insert(kind, r),
            None => self.table_generator.last_report.remove(&kind),
        };
        self.table_generator.last_error.remove(&kind);
        self.table_generator.measure.insert(kind, measure);
        // The fuel table and filter the run used, or none: a GUI paste or filter left in place
        // would not match the table shown (Copy corrected table refuses, T6 and mixed-filter
        // warnings on the next Run)
        if kind == GeneratorKind::FuelCorrection {
            match fuel {
                Some((grid, layout, tune_values)) => {
                    self.table_generator.fuel.grid = Some(grid);
                    self.table_generator.fuel.layout = layout;
                    self.table_generator.fuel.tune_values = tune_values;
                }
                None => {
                    self.table_generator.fuel.grid = None;
                    self.table_generator.fuel.tune_values = None;
                }
            }
            // A notice describes a paste; this table did not come from one
            self.table_generator.fuel.notice = None;
            match filter {
                Some(f) => {
                    self.table_generator.fuel_filter =
                        crate::expression::filter::ExpressionFilter::new(f)
                }
                None => self.table_generator.fuel_filter.enabled = false,
            }
        }
        if let Some(tab) = self.tabs.iter().position(|t| t.file_index == file_index) {
            self.active_tab = Some(tab);
            self.selected_file = Some(file_index);
        }
        if let Some(tool) = crate::state::ActiveTool::ALL
            .into_iter()
            .find(|t| t.generator_kind() == Some(kind))
        {
            self.set_active_tool(tool);
        }
        self.table_generator.selected_cell = None;
    }
}

/// A fuel table to show: the grid, its layout and, from a tune, the table's name and values.
pub(crate) type FuelTable = (PastedGrid, PastedLayout, Option<(&'static str, Vec<f64>)>);

/// Why a generator run gave no table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RunError {
    /// The Fuel Correction filter does not evaluate (the GUI shows it as a warning).
    Filter(String),
    /// The generator refused the log.
    Analysis(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::Filter(m) | RunError::Analysis(m) => f.write_str(m),
        }
    }
}

impl UltraLogApp {
    fn render_table_results(&mut self, ui: &mut egui::Ui, kind: GeneratorKind) {
        let Some(acc) = self.table_generator.accumulators.get(&kind) else {
            return;
        };
        if acc.logs.is_empty() {
            return;
        }
        let measures = acc.measures.clone();
        let measure_idx = self.table_generator.measure_index(kind);
        let grid = acc.grid(measure_idx);
        let logs: Vec<(u64, String)> = acc.logs.iter().map(|l| (l.id, l.name.clone())).collect();
        let accepted = acc.accepted_count();
        let reports: Vec<RunReport> = acc.logs.iter().map(|l| l.report.clone()).collect();
        let is_fuel = kind == GeneratorKind::FuelCorrection;
        let flags = is_fuel.then(|| fc::grid_flags(acc));

        // --- Header: measure, Copy, Export and the rest in one row (B6) ---------
        let mut rerun = false;
        let mut export_image = false;
        let mut remove_log: Option<u64> = None;
        let mut reset = false;
        let mut export_csv = false;
        let mut copy = false;
        let mut copy_correction = false;
        let mut copy_corrected = false;
        let mut copy_with_axes = false;
        let from_tune = self
            .table_generator
            .fuel
            .grid
            .as_ref()
            .is_some_and(|g| g.tune_table.is_some());
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt(format!("table_gen_measure_{}", kind.id()))
                .selected_text(format!(
                    "{} ({})",
                    measure_label(kind, &measures[measure_idx]),
                    measures[measure_idx].unit
                ))
                .show_ui(ui, |ui| {
                    for (i, m) in measures.iter().enumerate() {
                        if ui
                            .selectable_label(
                                i == measure_idx,
                                format!("{} ({})", measure_label(kind, m), m.unit),
                            )
                            .on_hover_text(measure_tip(kind, m))
                            .clicked()
                        {
                            self.table_generator.measure.insert(kind, i);
                        }
                    }
                })
                .response
                .on_hover_text(measure_tip(kind, &measures[measure_idx]));
            let has_grid = self.table_generator.fuel.grid.is_some();
            components::copy_menu(ui, ("table_copy", kind.id()), |menu| {
                if menu.row(&t!("copy_menu.values"), &t!("table_gen.copy_hint")) {
                    copy = true;
                }
                if !is_fuel {
                    return;
                }
                menu.separator();
                // Above the two copies they change
                components::copy_menu_heading(menu, &t!("copy_menu.affects"));
                let apply = &mut self.table_generator.fuel.apply;
                menu.controls(|ui| {
                    let mut pct = apply.fraction * 100.0;
                    ui.label(t!("fuel.apply_fraction"));
                    // Stored as pct / 100, which does not round-trip for every value (7,
                    // 28.5): number_field keeps the typed text intact (issue #152).
                    if components::number_field(
                        ui,
                        egui::DragValue::new(&mut pct)
                            .range(0.0..=100.0)
                            .speed(1.0)
                            .suffix(" %"),
                    )
                    .on_hover_text(t!("fuel.apply_fraction_hint"))
                    .changed()
                    {
                        apply.fraction = pct / 100.0;
                    }
                    ui.checkbox(&mut apply.include_flagged, t!("fuel.include_flagged"))
                        .on_hover_text(t!("fuel.include_flagged_hint"));
                });
                if menu.row(
                    &t!("copy_menu.correction"),
                    &t!("fuel.copy_correction_hint"),
                ) {
                    copy_correction = true;
                }
                let corrected_hint = if from_tune {
                    t!("tune.copy_values_hint")
                } else {
                    t!("fuel.copy_corrected_hint")
                };
                if menu.row_if(
                    has_grid,
                    &t!("fuel.copy_corrected_needs_table"),
                    &t!("copy_menu.corrected"),
                    &corrected_hint,
                ) {
                    copy_corrected = true;
                }
                if from_tune
                    && menu.row(
                        &t!("copy_menu.corrected_with_axes"),
                        &t!("fuel.copy_corrected_hint"),
                    )
                {
                    copy_with_axes = true;
                }
            });
            ui.menu_button(t!("table_gen.export"), |ui| {
                if ui.button(t!("table_gen.export_csv")).clicked() {
                    export_csv = true;
                    ui.close();
                }
                if ui.button(t!("table_gen.export_image")).clicked() {
                    export_image = true;
                    ui.close();
                }
            });
            if kind == GeneratorKind::LambdaDelay {
                egui::ComboBox::from_id_salt("table_gen_delay_unit")
                    .selected_text(delay_unit_label(self.table_generator.export.delay_unit))
                    .show_ui(ui, |ui| {
                        for u in DelayUnit::ALL {
                            ui.selectable_value(
                                &mut self.table_generator.export.delay_unit,
                                u,
                                delay_unit_label(u),
                            );
                        }
                    });
                if self.table_generator.export.delay_unit == DelayUnit::IgnitionEvents {
                    ui.label(t!("table_gen.cylinders"));
                    ui.add(
                        egui::DragValue::new(&mut self.table_generator.export.cylinders)
                            .range(1..=16),
                    );
                }
            }
            // The menu stays open on a click inside it: Reset needs two clicks, and the menu
            // of egui closes on the first (the arm was then lost with the click that opened
            // the menu again)
            let more = ui
                .button(icon::DOTS_THREE)
                .on_hover_text(t!("table_gen.more"));
            egui::Popup::menu(&more)
                .id(egui::Id::unique(("table_more", kind.id())))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    if kind != GeneratorKind::KnockMap {
                        ui.checkbox(
                            &mut self.table_generator.export.exclude_low,
                            t!("table_gen.exclude_low"),
                        )
                        .on_hover_text(t!("table_gen.exclude_low_hint"));
                        ui.separator();
                    }
                    ui.label(
                        egui::RichText::new(t!("table_gen.remove_log"))
                            .small()
                            .color(self.tokens.ink_subtle),
                    );
                    for (id, name) in &logs {
                        if ui.button(name).clicked() {
                            remove_log = Some(*id);
                            ui.close();
                        }
                    }
                    ui.separator();
                    // The table can hold many logs and has no undo: two clicks (F4)
                    if components::confirm_button(
                        ui,
                        ("table_reset", kind.id()),
                        Kind::Ghost,
                        None,
                        t!("table_gen.reset"),
                        t!("table_gen.reset_confirm", count = logs.len()),
                    ) {
                        reset = true;
                        ui.close();
                    }
                });
        });
        // --- One status line; the breakdown is in Details ----------------------
        let (filled, _high) = grid.coverage();
        let mut status = t!(
            "table_gen.status_line",
            events = accepted,
            logs = logs.len(),
            filled = filled,
            total = grid.rows() * grid.cols()
        )
        .to_string();
        let running: usize = reports.iter().map(|r| r.samples_running).sum();
        if running > 0 {
            let used: usize = reports.iter().map(|r| r.samples_used).sum();
            let pct = format!("{:.0}", 100.0 * used as f64 / running as f64);
            status.push_str(" \u{00B7} ");
            status.push_str(&t!("table_gen.status_samples", pct = pct));
        }
        ui.label(
            egui::RichText::new(status)
                .small()
                .color(self.tokens.ink_subtle),
        );
        // The largest reject reason, with what to do about it (H3)
        let mut rejects: std::collections::BTreeMap<RejectReason, usize> = Default::default();
        for r in &reports {
            // A generator that gates per sample (Fuel Correction) rejects most of its data
            // there; its event rejects are only the visits that were too short
            let source = if r.samples_running > 0 {
                &r.sample_rejects
            } else {
                &r.rejected
            };
            for (reason, n) in source {
                *rejects.entry(*reason).or_insert(0) += n;
            }
        }
        if let Some((reason, _)) = rejects.iter().max_by_key(|(_, n)| **n) {
            ui.label(
                egui::RichText::new(t!(
                    "table_gen.most_rejected",
                    reason = reject_label(*reason),
                    tip = reject_tip(*reason)
                ))
                .small()
                .color(self.tokens.ink_subtle),
            );
        }
        // The setup is not the one this log was run with (E4)
        // The mapping is one per generator and is the Setup panel's: make it this log's
        // before it is compared or run (it could still be another tab's log's). A run that
        // would start a new table is the Setup panel's to offer: it names the logs that go.
        let active = self.selected_file.filter(|&i| i < self.files.len());
        if let Some(fi) = active {
            self.ensure_table_mapping(kind, fi);
        }
        if let Some(fi) = active
            && self.table_setup_changed(kind, fi)
        {
            let plan = self.table_run_plan(kind, fi);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "{} {}",
                        crate::ui::components::Status::Warning.icon(),
                        t!("table_gen.setup_changed")
                    ))
                    .small()
                    .color(self.tokens.warning),
                );
                if plan != TableRun::Rerun {
                    self.open_setup_button(ui);
                    return;
                }
                let block = self.table_run_block(kind);
                if components::disabled_reason(
                    ui,
                    block.is_none(),
                    block.unwrap_or_default(),
                    |ui| {
                        components::button_sm(
                            ui,
                            Kind::Secondary,
                            None,
                            t!("table_gen.rerun_short"),
                        )
                    },
                )
                .clicked()
                {
                    rerun = true;
                }
            });
        }
        if let Some(flags) = &flags {
            let n = flags.iter().flatten().filter(|f| f.any()).count();
            if n > 0 {
                ui.label(
                    egui::RichText::new(format!(
                        "{} {}",
                        crate::ui::components::Status::Warning.icon(),
                        t!("fuel.flagged_cells", n = n)
                    ))
                    .small()
                    .color(self.tokens.warning),
                );
            }
        }
        // Notes the user has to act on stay open, above the grid
        let mut attention: Vec<&String> = Vec::new();
        for note in reports.iter().flat_map(|r| &r.attention) {
            if !attention.contains(&note) {
                attention.push(note);
            }
        }
        for note in &attention {
            components::notice_inline(ui, crate::ui::components::Status::Warning, note, "", |_| {});
        }
        let warnings: Vec<&String> = reports
            .iter()
            .flat_map(|r| r.warnings.iter())
            .filter(|w| !attention.contains(w))
            .collect();
        egui::CollapsingHeader::new(egui::RichText::new(t!("table_gen.details")).small())
            .id_salt(("table_details", kind.id()))
            .default_open(self.table_generator.show_warnings)
            .show(ui, |ui| {
                for r in &reports {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(format!(
                                "{}: {}",
                                r.log_name,
                                t!("table_gen.events_found", count = r.candidates)
                            ))
                            .small(),
                        );
                        // Each reason says what it means when the pointer is on it (H2)
                        let mut parts: Vec<(usize, RejectReason)> =
                            r.rejected.iter().map(|(reason, n)| (*n, *reason)).collect();
                        parts.sort_by_key(|p| std::cmp::Reverse(p.0));
                        for (n, reason) in parts {
                            ui.label(
                                egui::RichText::new(format!("{n} {}", reject_label(reason)))
                                    .small()
                                    .underline()
                                    .color(self.tokens.ink_muted),
                            )
                            .on_hover_text(reject_tip(reason));
                        }
                    });
                    if r.samples_running > 0 {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let pct = |n: usize| 100.0 * n as f64 / r.samples_running as f64;
                            ui.label(
                                egui::RichText::new(t!(
                                    "table_gen.status_samples",
                                    pct = format!("{:.0}", pct(r.samples_used))
                                ))
                                .small()
                                .color(self.tokens.ink_subtle),
                            );
                            let mut parts: Vec<(usize, RejectReason)> = r
                                .sample_rejects
                                .iter()
                                .map(|(reason, n)| (*n, *reason))
                                .collect();
                            parts.sort_by_key(|p| std::cmp::Reverse(p.0));
                            for (n, reason) in parts {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{:.0} % {}",
                                        pct(n),
                                        reject_label(reason)
                                    ))
                                    .small()
                                    .underline()
                                    .color(self.tokens.ink_subtle),
                                )
                                .on_hover_text(reject_tip(reason));
                            }
                        });
                    }
                }
                for w in &warnings {
                    ui.label(
                        egui::RichText::new(format!("\u{2022} {w}"))
                            .small()
                            .color(self.tokens.ink_subtle),
                    );
                }
            });

        // --- Heatmap --------------------------------------------------------
        ui.add_space(4.0);
        let decimals = measures[measure_idx].decimals;
        // A sum or maximum per cell (Knock Map): no median, spread or confidence tiers
        let by_events = measures[measure_idx].aggregate() != Aggregate::Median;
        if accepted == 0 {
            ui.label(
                egui::RichText::new(format!(
                    "{} {}",
                    crate::ui::components::Status::Warning.icon(),
                    t!("table_gen.no_events")
                ))
                .color(self.tokens.warning),
            );
        } else {
            let measure = measures[measure_idx];
            let title = measure_label(kind, &measure);
            self.render_table_heatmap(ui, &grid, &measure, &title, flags.as_deref());
        }

        // --- Inspector ------------------------------------------------------
        if let Some((row, col)) = self.table_generator.selected_cell
            && let Some(cell) = grid.cell(row, col)
        {
            ui.add_space(6.0);
            let acc = &self.table_generator.accumulators[&kind];
            let events: Vec<_> = acc.events_in_cell(row, col).into_iter().cloned().collect();
            let x = format!(
                "{} {}",
                grid.x_axis.label,
                fmt_value(grid.x_axis.label_value(col), 0)
            );
            let y = format!(
                "{} {}",
                grid.y_axis.label,
                fmt_value(grid.y_axis.label_value(row), 0)
            );
            let title = if by_events {
                t!(
                    "table_gen.cell_title_events",
                    x = x,
                    y = y,
                    n = cell.count,
                    measure = measure_label(kind, &measures[measure_idx]),
                    value = fmt_value(cell.median, decimals)
                )
            } else {
                t!(
                    "table_gen.cell_title",
                    x = x,
                    y = y,
                    n = cell.count,
                    median = fmt_value(cell.median, decimals),
                    mad = fmt_value(cell.mad, decimals.max(1)),
                    confidence = confidence_label(cell.confidence)
                )
            };
            ui.label(egui::RichText::new(title).strong());
            if let Some(f) = flags.as_ref().and_then(|f| f.get(row)?.get(col))
                && f.any()
            {
                for reason in f.reasons() {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {reason}",
                            crate::ui::components::Status::Warning.icon()
                        ))
                        .small()
                        .color(self.tokens.warning),
                    );
                }
                ui.label(
                    egui::RichText::new(t!("fuel.flag_kept"))
                        .small()
                        .color(self.tokens.ink_subtle),
                );
            }
            let mut jump: Option<(u64, f64)> = None;
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .id_salt("table_gen_inspector")
                .show(ui, |ui| {
                    egui::Grid::new("table_gen_inspector_grid")
                        .striped(true)
                        .num_columns(5)
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(t!("table_gen.col_time"))
                                    .small()
                                    .strong(),
                            );
                            ui.label(
                                egui::RichText::new(t!("table_gen.col_log"))
                                    .small()
                                    .strong(),
                            );
                            ui.label(
                                egui::RichText::new(measure_label(kind, &measures[measure_idx]))
                                    .small()
                                    .strong(),
                            );
                            ui.label(
                                egui::RichText::new(t!("table_gen.col_note"))
                                    .small()
                                    .strong(),
                            );
                            ui.label("");
                            ui.end_row();
                            for e in &events {
                                ui.label(egui::RichText::new(format!("{:.2} s", e.time)).small());
                                ui.label(egui::RichText::new(&e.log_name).small());
                                ui.label(
                                    egui::RichText::new(fmt_value(e.value(measure_idx), decimals))
                                        .small(),
                                );
                                ui.label(
                                    egui::RichText::new(&e.note)
                                        .small()
                                        .color(self.tokens.ink_subtle),
                                );
                                let loaded = self.files.iter().any(|f| f.load_id == e.log_id);
                                if components::disabled_reason(
                                    ui,
                                    loaded,
                                    t!("table_gen.jump_closed"),
                                    |ui| ui.add(egui::Button::new(t!("table_gen.jump")).small()),
                                )
                                .clicked()
                                {
                                    jump = Some((e.log_id, e.time));
                                }
                                ui.end_row();
                            }
                        });
                });
            if let Some((log_id, time)) = jump {
                self.jump_to_table_event(log_id, time);
            }
        }

        // --- Deferred actions ---------------------------------------------
        if let Some(id) = remove_log
            && let Some(acc) = self.table_generator.accumulators.get_mut(&kind)
        {
            acc.remove_log(id);
            self.table_generator.selected_cell = None;
            self.table_emptied(kind);
        }
        if reset {
            if let Some(acc) = self.table_generator.accumulators.get_mut(&kind) {
                acc.reset();
            }
            self.table_generator.last_report.remove(&kind);
            self.table_generator
                .run_marks
                .retain(|(k, _), _| *k != kind);
            self.table_generator.selected_cell = None;
            self.table_emptied(kind);
        }
        if export_csv {
            self.export_table_csv(kind);
        }
        if export_image {
            self.request_export();
        }
        if rerun
            && let Some(fi) = active
            && self.table_run_plan(kind, fi) == TableRun::Rerun
        {
            self.run_table_generator(kind, fi);
        }
        if copy_correction {
            let (tsv, stats) = fc::correction_tsv(
                &self.table_generator.accumulators[&kind],
                !self.table_generator.export.exclude_low,
                self.table_generator.fuel.apply,
            );
            let copied = t!(
                "fuel.correction_copied",
                cells = stats.changed,
                flagged = stats.flagged_kept
            );
            self.copy_text_noting(tsv, &copied);
        }
        if (copy_corrected || copy_with_axes)
            && let Some(grid) = self.table_generator.fuel.grid.as_ref()
        {
            let acc = &self.table_generator.accumulators[&kind];
            let load = acc_load_kind(&self.table_generator, kind);
            match fc::corrected_table_as(
                acc,
                grid,
                load,
                self.table_generator.fuel.layout,
                self.table_generator.fuel.apply,
                from_tune && !copy_with_axes,
            ) {
                Ok((text, stats)) => {
                    let copied = t!(
                        "fuel.corrected_copied",
                        changed = stats.changed,
                        flagged = stats.flagged_kept,
                        low = stats.low_kept
                    );
                    self.copy_text_noting(text, &copied);
                }
                Err(e) => self.show_toast_error(&e),
            }
        }
        if copy {
            let acc = &self.table_generator.accumulators[&kind];
            let tsv = to_clipboard_tsv(acc, measure_idx, &self.table_generator.export);
            self.copy_text(tsv);
        }
    }

    /// Put text on the clipboard with the usual toasts.
    fn copy_text(&mut self, text: String) {
        self.copy_text_noting(text, &t!("table_gen.copied"));
    }

    fn render_table_heatmap(
        &mut self,
        ui: &mut egui::Ui,
        grid: &crate::analysis::tables::TableGrid,
        measure: &MeasureSpec,
        title: &str,
        flags: Option<&[Vec<CellFlags>]>,
    ) {
        let decimals = measure.decimals;
        let rich_lean = measure.lean_is_positive();
        // A sum or maximum per cell (Knock Map): no median, spread or confidence tiers
        let by_events = measure.aggregate() != Aggregate::Median;
        let rows = grid.rows();
        let cols = grid.cols();
        if rows == 0 || cols == 0 {
            return;
        }
        let label_w = 64.0;
        let label_h = 22.0;
        let avail = ui.available_width().max(200.0);
        let cell_w = ((avail - label_w) / cols as f32).clamp(28.0, 110.0);
        let cell_h = (cell_w * 0.55).clamp(20.0, 40.0);
        let size = egui::vec2(
            label_w + cell_w * cols as f32,
            label_h + cell_h * rows as f32 + 18.0,
        );
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        let t = self.tokens;
        let painter = ui.painter_at(rect);
        let font = egui::FontId::monospace((cell_h * 0.42).clamp(9.0, 13.0));
        let small = egui::FontId::monospace(9.0);
        let badge_font = egui::FontId::monospace(8.0);
        let text_color = t.plot_axis;
        let (lo, hi) = grid.value_range().unwrap_or((0.0, 1.0));
        // Signed values around zero (corrections, deviations) use the diverging map centred on
        // zero; magnitudes (dead time, t63) use the sequential map.
        let kind = if lo < 0.0 && hi > 0.0 {
            MapKind::Diverging
        } else {
            MapKind::Sequential
        };
        let span = lo.abs().max(hi.abs()).max(f64::EPSILON);
        let range = if (hi - lo).abs() < f64::EPSILON {
            1.0
        } else {
            hi - lo
        };
        let normalize = |v: f64| -> f32 {
            match kind {
                MapKind::Diverging => (0.5 + v / (2.0 * span)) as f32,
                MapKind::Sequential => ((v - lo) / range) as f32,
            }
        };
        let origin = rect.min + egui::vec2(label_w, label_h);
        let hover = response.hover_pos();
        let mut hovered: Option<(usize, usize)> = None;

        // Column headers (X axis lower edges) and axis title.
        for c in 0..cols {
            let x = origin.x + cell_w * (c as f32 + 0.5);
            painter.text(
                egui::pos2(x, rect.min.y + label_h * 0.5),
                egui::Align2::CENTER_CENTER,
                fmt_value(grid.x_axis.label_value(c), 0),
                small.clone(),
                text_color,
            );
        }
        painter.text(
            egui::pos2(origin.x + cell_w * cols as f32 * 0.5, rect.max.y - 8.0),
            egui::Align2::CENTER_CENTER,
            grid.x_axis.header().to_uppercase(),
            fonts::text_style(style::OVERLINE).resolve(ui.style()),
            t.ink_muted,
        );
        painter.text(
            egui::pos2(rect.min.x + 2.0, rect.min.y + label_h * 0.5),
            egui::Align2::LEFT_CENTER,
            grid.y_axis.header().to_uppercase(),
            fonts::text_style(style::OVERLINE).resolve(ui.style()),
            t.ink_muted,
        );

        // Rows are drawn top-down with the highest Y bin at the top, the way
        // ECU tables are laid out.
        for r in 0..rows {
            let draw_row = rows - 1 - r;
            let y = origin.y + cell_h * draw_row as f32;
            painter.text(
                egui::pos2(rect.min.x + label_w - 6.0, y + cell_h * 0.5),
                egui::Align2::RIGHT_CENTER,
                fmt_value(grid.y_axis.label_value(r), 0),
                small.clone(),
                text_color,
            );
            for c in 0..cols {
                let cell_rect = egui::Rect::from_min_size(
                    egui::pos2(origin.x + cell_w * c as f32, y),
                    egui::vec2(cell_w, cell_h),
                );
                let Some(cell) = grid.cell(r, c) else {
                    continue;
                };
                if let Some(h) = hover
                    && cell_rect.contains(h)
                {
                    hovered = Some((r, c));
                }
                let inner = cell_rect.shrink(1.0);
                if cell.is_empty() {
                    heatmap::empty_cell(&painter, inner, &t);
                    continue;
                }
                heatmap::cell(
                    &painter,
                    inner,
                    &t,
                    kind,
                    normalize(cell.median),
                    Some(&fmt_value(cell.median, decimals)),
                    &font,
                );
                heatmap::count_badge(
                    &painter,
                    inner.right_top() + egui::vec2(-1.0, 1.0),
                    cell.count,
                    badge_style(cell.confidence),
                    &t,
                    &badge_font,
                );
                if flags
                    .and_then(|f| f.get(r)?.get(c))
                    .is_some_and(CellFlags::any)
                {
                    painter.text(
                        inner.left_top() + egui::vec2(2.0, 1.0),
                        egui::Align2::LEFT_TOP,
                        icon::WARNING,
                        badge_font.clone(),
                        t.warning,
                    );
                }
                if self.table_generator.selected_cell == Some((r, c)) {
                    heatmap::selected_ring(&painter, inner, &t);
                }
            }
        }

        // ColorScale with the real range, and what the badge styles mean
        ui.add_space(space::SPACE_2);
        let (min_label, max_label) = match kind {
            MapKind::Diverging => (
                format!("\u{2212}{}", fmt_value(span, decimals)),
                format!("+{}", fmt_value(span, decimals)),
            ),
            MapKind::Sequential => (fmt_value(lo, decimals), fmt_value(hi, decimals)),
        };
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                heatmap::color_scale(ui, kind, title, &min_label, &max_label, rich_lean);
            });
            if by_events {
                return;
            }
            ui.add_space(space::SPACE_6);
            let (legend, _) = ui.allocate_exact_size(egui::vec2(330.0, 18.0), egui::Sense::hover());
            let p = ui.painter();
            let mut x = legend.left();
            let label_font = egui::TextStyle::Small.resolve(ui.style());
            for (count, style_, word) in [
                (12, Some(BadgeStyle::High), t!("table_gen.legend_high")),
                (3, Some(BadgeStyle::Medium), t!("table_gen.legend_medium")),
                (1, Some(BadgeStyle::Low), t!("table_gen.legend_low")),
                (0, None, t!("table_gen.legend_empty")),
            ] {
                let swatch = egui::Rect::from_min_size(
                    egui::pos2(x, legend.top() + 2.0),
                    egui::vec2(16.0, 13.0),
                );
                match style_ {
                    Some(st) => {
                        heatmap::count_badge(p, swatch.right_top(), count, st, &t, &badge_font)
                    }
                    None => heatmap::empty_cell(p, swatch, &t),
                }
                let g = p.layout_no_wrap(word.to_string(), label_font.clone(), t.ink_muted);
                let w = g.size().x;
                p.galley(
                    egui::pos2(swatch.right() + 5.0, legend.top() + 2.0),
                    g,
                    t.ink_muted,
                );
                x = swatch.right() + 5.0 + w + space::SPACE_4;
            }
        });

        if let Some((r, c)) = hovered {
            if response.clicked() {
                self.table_generator.selected_cell =
                    if self.table_generator.selected_cell == Some((r, c)) {
                        None
                    } else {
                        Some((r, c))
                    };
            }
            if let Some(cell) = grid.cell(r, c) {
                let text = if cell.is_empty() {
                    t!("table_gen.empty_cell").to_string()
                } else if by_events {
                    t!(
                        "table_gen.cell_tooltip_events",
                        measure = title,
                        value = fmt_value(cell.median, decimals),
                        n = cell.count
                    )
                    .to_string()
                } else {
                    t!(
                        "table_gen.cell_tooltip",
                        median = fmt_value(cell.median, decimals),
                        mad = fmt_value(cell.mad, decimals.max(1)),
                        n = cell.count,
                        confidence = confidence_label(cell.confidence)
                    )
                    .to_string()
                };
                response.clone().on_hover_text(text);
            }
        }
    }

    /// Activate the tab showing the event's log and jump the chart to its time.
    fn jump_to_table_event(&mut self, log_id: u64, time: f64) {
        let Some(file_index) = self.files.iter().position(|f| f.load_id == log_id) else {
            self.show_toast_warning(&t!("table_gen.log_unloaded"));
            return;
        };
        {
            // Reopens the tab if it was closed with Cmd+W; the file is still loaded.
            self.switch_to_file_tab(file_index);
            self.set_active_tool(crate::state::ActiveTool::LogViewer);
            // Same sequence as the min/max jump buttons in channels.rs. The
            // record is looked up on the event's own file, not `files.first()`
            // as `find_record_at_time` does.
            let times = self.files[file_index].log.get_times_as_f64();
            let record = times
                .partition_point(|&t| t < time)
                .min(times.len().saturating_sub(1));
            self.set_cursor_time(Some(time));
            self.set_cursor_record(Some(record));
            self.set_jump_to_time(Some(time));
            self.is_playing = false;
            self.last_frame_time = None;
        }
    }

    fn export_table_csv(&mut self, kind: GeneratorKind) {
        let Some(acc) = self.table_generator.accumulators.get(&kind) else {
            return;
        };
        let measure_idx = self.table_generator.measure_index(kind);
        let generated = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        let csv = to_csv(acc, measure_idx, &self.table_generator.export, &generated);
        let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .set_file_name(format!("ultralog_{}.csv", kind.id()))
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, csv) {
            Ok(()) => {
                analytics::track_export(kind.id());
                self.show_toast_success(&t!(
                    "table_gen.exported",
                    path = path.display().to_string()
                ));
            }
            Err(e) => self.show_toast_error(&format!("{}: {e}", t!("table_gen.export_failed"))),
        }
    }
}

/// The load kind the table was run with: the current mapping's (the accumulator keeps axes, and
/// `corrected_table` refuses when they no longer match the pasted table).
fn acc_load_kind(state: &TableGeneratorState, kind: GeneratorKind) -> LoadKind {
    state
        .mappings
        .get(&kind)
        .map_or(LoadKind::Map, |m| m.mapping.load_kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tables::AxisSpec;

    const LOG_A: &str = "exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv";
    const LOG_B: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    /// Show the tool's setup for a file, as the Setup panel does each frame, then press Run.
    fn run_on(app: &mut UltraLogApp, kind: GeneratorKind, file: usize) {
        app.ensure_table_mapping(kind, file);
        app.run_table_generator(kind, file);
    }

    /// H2: every measure and every reject reason has its help text.
    #[test]
    fn every_measure_and_reject_reason_has_a_tip() {
        for kind in GeneratorKind::ALL {
            for measure in kind.create().measures() {
                let tip = measure_tip(kind, &measure);
                assert!(!tip.starts_with("table_gen."), "{kind:?} {}", measure.key);
            }
        }
        let mut ids = std::collections::BTreeSet::new();
        for reason in RejectReason::ALL {
            assert!(!reject_tip(reason).starts_with("table_gen."), "{reason:?}");
            ids.insert(reason.id());
        }
        assert_eq!(ids.len(), RejectReason::ALL.len());
        assert_eq!(RejectReason::AeKindMismatch.id(), "ae_kind_mismatch");
    }

    /// English users see what the English functions return, and every generator, measure,
    /// reject reason, confidence tier and delay unit has its text in the locale file.
    #[test]
    fn every_table_label_is_in_the_locale_file() {
        let en = |key: &str| t!(key, locale = "en").to_string();
        for kind in GeneratorKind::ALL {
            let generator = kind.create();
            assert_eq!(en(&generator_name_key(kind)), generator.name());
            assert_eq!(
                en(&generator_description_key(kind)),
                generator.description()
            );
            for measure in generator.measures() {
                let key = measure_key(kind, &measure);
                assert_eq!(en(&key), measure.label, "{key}");
            }
            for param in generator.params() {
                let key = param_key(kind, &param, "label");
                assert_eq!(en(&key), param.label, "{key}");
                let key = param_key(kind, &param, "tip");
                assert_eq!(en(&key), param.tooltip, "{key}");
            }
        }
        for reason in RejectReason::ALL {
            let key = reject_key(reason);
            assert_eq!(en(&key), reason.label(), "{key}");
        }
        for confidence in [
            Confidence::Empty,
            Confidence::Low,
            Confidence::Medium,
            Confidence::High,
        ] {
            assert_eq!(en(confidence_key(confidence)), confidence.label());
        }
        for unit in DelayUnit::ALL {
            match delay_unit_key(unit) {
                Some(key) => assert_eq!(en(key), unit.label()),
                None => assert_eq!(delay_unit_label(unit), "ms"),
            }
        }
    }

    /// H1: a run that the generator would refuse is stopped before it, with the reason.
    #[test]
    fn a_run_without_a_needed_channel_is_blocked_with_the_reason() {
        let mut app = UltraLogApp::with_logs(&[LOG_B]);
        for kind in GeneratorKind::ALL {
            app.ensure_table_mapping(kind, 0);
            let load = app.table_generator.mappings[&kind].mapping.load_kind;
            for group in role_groups(kind, load) {
                let saved = app.table_generator.mappings[&kind].mapping.clone();
                let state = app.table_generator.mappings.get_mut(&kind).unwrap();
                // A required role may be in a group too (none is, today): only the group counts
                for role in &group {
                    state.mapping.set(*role, None);
                }
                let block = app.table_run_block(kind);
                assert!(block.is_some(), "{kind:?} ran without {group:?}");
                let block = block.unwrap();
                assert!(
                    group.iter().any(|r| block.contains(&role_label(*r))),
                    "{kind:?}: {block}"
                );
                // One of the group is enough
                let state = app.table_generator.mappings.get_mut(&kind).unwrap();
                state.mapping.set(group[0], Some("anything".to_string()));
                let after = app.table_run_block(kind);
                assert!(
                    after.is_none_or(|b| !group.iter().any(|r| b.contains(&role_label(*r)))),
                    "{kind:?} {group:?}"
                );
                app.table_generator.mappings.get_mut(&kind).unwrap().mapping = saved;
            }
        }
        // The Knock Map names both of its knock channels
        let kind = GeneratorKind::KnockMap;
        let state = app.table_generator.mappings.get_mut(&kind).unwrap();
        state.mapping.set(ChannelRole::KnockCount, None);
        state.mapping.set(ChannelRole::KnockRetard, None);
        let block = app.table_run_block(kind).unwrap();
        assert!(
            block.contains(&role_label(ChannelRole::KnockCount)),
            "{block}"
        );
        assert!(
            block.contains(&role_label(ChannelRole::KnockRetard)),
            "{block}"
        );
    }

    /// E4: a setup that is not the one a log was run with is reported, and a re-run clears it.
    #[test]
    fn a_changed_setup_is_reported_until_the_log_is_run_again() {
        let kind = GeneratorKind::LambdaDelay;
        let mut app = UltraLogApp::with_logs(&[LOG_A]);
        app.ensure_table_mapping(kind, 0);
        assert!(!app.table_setup_changed(kind, 0), "nothing was run yet");
        app.run_table_generator(kind, 0);
        assert!(app.table_generator.table(kind).is_some());
        assert!(!app.table_setup_changed(kind, 0));

        // A parameter
        let generator = app.table_generator.generators.get_mut(&kind).unwrap();
        let mut config = generator.get_config();
        let (key, value) = config
            .parameters
            .iter()
            .find_map(|(k, v)| v.parse::<f64>().ok().map(|v| (k.clone(), v)))
            .expect("a numeric parameter");
        config
            .parameters
            .insert(key, (value * 1.5 + 1.0).to_string());
        generator.set_config(&config);
        assert!(app.table_setup_changed(kind, 0));
        app.run_table_generator(kind, 0);
        assert!(!app.table_setup_changed(kind, 0));

        // A channel
        let state = app.table_generator.mappings.get_mut(&kind).unwrap();
        state
            .mapping
            .set(ChannelRole::Clutch, Some("other".to_string()));
        assert!(app.table_setup_changed(kind, 0));
    }

    /// H1: Fuel Correction without a target says so above the grid and shows what it has.
    #[test]
    fn fuel_correction_without_a_target_shows_measured_lambda_and_says_why() {
        let kind = GeneratorKind::FuelCorrection;
        let mut app = UltraLogApp::with_logs(&[LOG_A]);
        app.ensure_table_mapping(kind, 0);
        let state = app.table_generator.mappings.get_mut(&kind).unwrap();
        state.mapping.set(ChannelRole::LambdaTarget, None);
        assert!(
            app.table_run_block(kind).is_none(),
            "a run is still allowed"
        );
        app.run_table_generator(kind, 0);
        let acc = app.table_generator.table(kind).expect("a table");
        let shown = acc.measures[app.table_generator.measure_index(kind)].key;
        assert_eq!(shown, "measured_lambda");
        assert_eq!(acc.logs[0].report.attention.len(), 1);
    }

    /// Review of PR F: the mapping is one per generator. While it is another log's, this
    /// log's setup is not reported as changed (and is not run with the other's channels).
    #[test]
    fn another_logs_mapping_is_not_a_changed_setup() {
        let kind = GeneratorKind::LambdaDelay;
        let mut app = UltraLogApp::with_logs(&[LOG_A, LOG_B]);
        run_on(&mut app, kind, 0);
        assert!(!app.table_setup_changed(kind, 0));
        // The Setup panel showed the other log
        app.table_generator.mappings.get_mut(&kind).unwrap().load_id = app.files[1].load_id;
        let state = app.table_generator.mappings.get_mut(&kind).unwrap();
        state
            .mapping
            .set(ChannelRole::Clutch, Some("other".to_string()));
        assert!(!app.table_setup_changed(kind, 0));
        // Back on this log the mapping is made again, and it is the one of the run
        app.ensure_table_mapping(kind, 0);
        assert!(!app.table_setup_changed(kind, 0));
    }

    /// Review of PR F: a table shown from MCP was not run with the GUI's setup.
    #[test]
    fn a_table_put_in_from_outside_has_no_run_mark() {
        let kind = GeneratorKind::LambdaDelay;
        let mut app = UltraLogApp::with_logs(&[LOG_A]);
        run_on(&mut app, kind, 0);
        let acc = app.table_generator.accumulators.remove(&kind).unwrap();
        let suggestion = app.mapping_for(kind, 0, None);
        app.show_table_run(kind, 0, suggestion, acc, None, 0, None, None);
        assert!(app.table_generator.run_marks.is_empty());
        assert!(!app.table_setup_changed(kind, 0));
    }

    /// Review of PR F: the measure goes back to the correction when a target is mapped.
    #[test]
    fn the_measure_returns_to_the_correction_when_a_target_is_mapped() {
        let kind = GeneratorKind::FuelCorrection;
        let mut app = UltraLogApp::with_logs(&[LOG_A]);
        app.ensure_table_mapping(kind, 0);
        let target = app.table_generator.mappings[&kind]
            .mapping
            .get(ChannelRole::LambdaTarget)
            .map(str::to_string);
        let Some(target) = target else {
            return;
        };
        let state = app.table_generator.mappings.get_mut(&kind).unwrap();
        state.mapping.set(ChannelRole::LambdaTarget, None);
        app.run_table_generator(kind, 0);
        assert_ne!(app.table_generator.measure_index(kind), 0);
        let state = app.table_generator.mappings.get_mut(&kind).unwrap();
        state.mapping.set(ChannelRole::LambdaTarget, Some(target));
        app.run_table_generator(kind, 0);
        assert_eq!(app.table_generator.measure_index(kind), 0);
    }

    /// B2, B6: the setup with its pinned Run, the first-run centre and the results header
    /// draw for every table tool.
    #[test]
    fn the_setup_and_the_results_draw_for_every_table_tool() {
        let ctx = egui::Context::default();
        let mut app = UltraLogApp::with_logs(&[LOG_A]);
        crate::ui::fonts::install(&ctx, crate::i18n::Language::English);
        crate::ui::theme::install(&ctx, &app.tokens, 1.0);
        app.active_tab = Some(0);
        app.selected_file = Some(0);
        let frame = |app: &mut UltraLogApp| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.render_table_tool_properties(ui);
                app.render_table_tool_view(ui);
            });
            out.textures_delta.clear();
        };
        for tool in crate::state::ActiveTool::ALL {
            let Some(kind) = tool.generator_kind() else {
                continue;
            };
            app.active_tool = tool;
            frame(&mut app);
            frame(&mut app);
            if app.table_run_block(kind).is_none() {
                app.run_table_generator(kind, 0);
                frame(&mut app);
                frame(&mut app);
            }
        }
        assert!(
            app.table_generator
                .table(GeneratorKind::LambdaDelay)
                .is_some()
        );
    }

    /// D1: a second, like log is added to the table. It used to get axes made from its own
    /// data, which differ, so the "Add" button replaced the table.
    #[test]
    fn a_like_log_is_added_to_the_table_on_the_tables_axes() {
        let kind = GeneratorKind::LambdaDelay;
        let mut app = UltraLogApp::with_logs(&[LOG_A, LOG_B]);
        app.ensure_table_mapping(kind, 0);
        assert_eq!(app.table_run_plan(kind, 0), TableRun::First);
        app.run_table_generator(kind, 0);
        let axes = app.table_generator.accumulators[&kind].axes.clone();
        assert_eq!(app.table_run_plan(kind, 0), TableRun::Rerun);

        // The other log's own data gives other axes
        let own = {
            let state = &app.table_generator.mappings[&kind];
            app.table_generator.generators[&kind].default_axes(&app.files[1].log, &state.mapping)
        };
        assert_ne!(own, axes, "the fixture logs must differ in range");

        app.ensure_table_mapping(kind, 1);
        assert_eq!(app.table_generator.mappings[&kind].axes, axes);
        assert_eq!(app.table_run_plan(kind, 1), TableRun::Add);
        app.run_table_generator(kind, 1);
        let acc = &app.table_generator.accumulators[&kind];
        assert_eq!(acc.axes, axes);
        let names: Vec<&str> = acc.logs.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names.len(), 2, "both logs are in the table: {names:?}");

        // Back on the first log: still the table's axes, and a re-run keeps both
        run_on(&mut app, kind, 0);
        assert_eq!(app.table_generator.accumulators[&kind].logs.len(), 2);
    }

    /// D1: after an axis edit, or on another load, the button says what it does: it starts a
    /// new table, with the reason and the logs that leave it.
    #[test]
    fn a_log_that_cannot_join_starts_a_new_table_and_says_so() {
        let kind = GeneratorKind::LambdaDelay;
        let mut app = UltraLogApp::with_logs(&[LOG_A, LOG_B]);
        run_on(&mut app, kind, 0);
        run_on(&mut app, kind, 1);
        let first = app.files[0].name.clone();

        // An edited axis: not the table's
        let state = app.table_generator.mappings.get_mut(&kind).unwrap();
        let mut edges = state.axes.0.edges.clone();
        edges.push(edges.last().unwrap() + 500.0);
        state.axes.0 = AxisSpec::new("RPM", "", edges);
        assert_eq!(
            app.table_run_plan(kind, 1),
            TableRun::StartNew {
                reason: NewTableReason::Axes,
                drops: vec![first.clone()],
            }
        );

        // The table's axes again, but the load is now throttle: never binned on MAP edges
        let table_axes = app.table_generator.accumulators[&kind].axes.clone();
        let state = app.table_generator.mappings.get_mut(&kind).unwrap();
        state.axes = table_axes;
        state.mapping.load_kind = LoadKind::Tps;
        let plan = app.table_run_plan(kind, 1);
        let TableRun::StartNew { reason, drops } = &plan else {
            panic!("{plan:?}");
        };
        assert_eq!(
            *reason,
            NewTableReason::Basis(BasisDifference::Load("MAP".into(), "TPS".into()))
        );
        assert_eq!(*drops, [first]);
        assert!(reason.text().contains("TPS"), "{}", reason.text());

        // The run then holds this log only, on the new basis
        app.run_table_generator(kind, 1);
        let acc = &app.table_generator.accumulators[&kind];
        assert_eq!(acc.logs.len(), 1);
        assert_eq!(app.table_generator.basis[&kind].y_label, "TPS");

        // Clear table: the basis goes, and the next run is a first run again
        app.table_generator
            .accumulators
            .get_mut(&kind)
            .unwrap()
            .reset();
        app.table_emptied(kind);
        assert!(!app.table_generator.basis.contains_key(&kind));
        assert_eq!(app.table_run_plan(kind, 1), TableRun::First);
    }

    /// D1: a log in another unit or pressure reference is refused with the reason.
    #[test]
    fn another_unit_or_reference_is_a_difference() {
        let table = AxisBasis {
            y_label: "MAP".into(),
            rpm_unit: "rpm".into(),
            load_unit: "kpa".into(),
            gauge: true,
        };
        assert_eq!(table.difference(&table.clone()), None);
        let psi = AxisBasis {
            load_unit: "psi".into(),
            ..table.clone()
        };
        assert_eq!(
            table.difference(&psi),
            Some(BasisDifference::Unit(
                "MAP".into(),
                "kpa".into(),
                "psi".into()
            ))
        );
        let absolute = AxisBasis {
            gauge: false,
            ..table.clone()
        };
        let reason = NewTableReason::Basis(table.difference(&absolute).unwrap());
        assert_eq!(
            reason,
            NewTableReason::Basis(BasisDifference::Reference(true))
        );
        let text = reason.text();
        assert!(
            text.contains("gauge") && text.contains("absolute"),
            "{text}"
        );

        // Accel Enrichment's Y axis is a rate: a MAP-rate log never joins a TPS-rate table,
        // and the load's unit and reference do not count there
        let tps_rate = AxisBasis {
            y_label: "TPS rate".into(),
            load_unit: String::new(),
            gauge: false,
            ..table.clone()
        };
        let map_rate = AxisBasis {
            y_label: "MAP rate".into(),
            ..tps_rate.clone()
        };
        assert_eq!(
            tps_rate.difference(&map_rate),
            Some(BasisDifference::Load("TPS rate".into(), "MAP rate".into()))
        );
    }

    /// D1: with a table cleared, a log that was set up on the table's axes gets its own
    /// axes back, and Accel Enrichment's basis is its rate axis, not the load.
    #[test]
    fn a_cleared_table_gives_the_log_its_own_axes_back() {
        let kind = GeneratorKind::LambdaDelay;
        let mut app = UltraLogApp::with_logs(&[LOG_A, LOG_B]);
        run_on(&mut app, kind, 0);
        let table = app.table_generator.accumulators[&kind].axes.clone();
        app.ensure_table_mapping(kind, 1);
        assert_eq!(app.table_generator.mappings[&kind].axes, table);
        app.table_generator
            .accumulators
            .get_mut(&kind)
            .unwrap()
            .reset();
        app.table_emptied(kind);
        let state = &app.table_generator.mappings[&kind];
        let own =
            app.table_generator.generators[&kind].default_axes(&app.files[1].log, &state.mapping);
        assert_eq!(state.axes, own);
        assert_ne!(own, table);

        let accel = GeneratorKind::AccelEnrich;
        app.ensure_table_mapping(accel, 0);
        let (_, basis) = app.table_generator.mappings[&accel].basis.clone().unwrap();
        assert!(basis.y_label.ends_with("rate"), "{basis:?}");
        assert_eq!(basis.load_unit, "");
        assert!(!basis.gauge);
    }

    #[test]
    fn measure_index_clamps_to_the_accumulator() {
        let mut state = TableGeneratorState::default();
        let kind = GeneratorKind::LambdaDelay;
        // No accumulator yet: whatever is stored, the index is 0.
        state.measure.insert(kind, 7);
        assert_eq!(state.measure_index(kind), 0);
        let x = AxisSpec::new("RPM", "rpm", vec![1000.0, 2000.0]);
        let y = AxisSpec::new("MAP", "kPa", vec![30.0, 50.0]);
        let measures = vec![
            MeasureSpec {
                key: "a",
                label: "a",
                unit: "ms",
                decimals: 0,
            },
            MeasureSpec {
                key: "b",
                label: "b",
                unit: "ms",
                decimals: 0,
            },
        ];
        state
            .accumulators
            .insert(kind, TableAccumulator::new(kind, (x, y), measures));
        assert_eq!(state.measure_index(kind), 1);
        state.measure.insert(kind, 0);
        assert_eq!(state.measure_index(kind), 0);
    }

    #[test]
    fn clear_selection_forgets_the_cell() {
        let mut state = TableGeneratorState {
            selected_cell: Some((1, 2)),
            ..Default::default()
        };
        state.clear_selection();
        assert_eq!(state.selected_cell, None);
    }
    /// E3: Fuel Correction reports a paste under its button; a refused table changes nothing.
    #[test]
    fn a_fuel_paste_reports_under_the_button() {
        let mut app = UltraLogApp::with_logs(&[LOG_B]);
        app.paste_fuel_text(0, Some("1\t2\n3"));
        let refused = app.table_generator.fuel.notice.clone().unwrap();
        assert!(refused.failed() && !refused.rest.is_empty());
        assert!(app.table_generator.fuel.grid.is_none());

        app.paste_fuel_text(0, None);
        assert!(app.table_generator.fuel.notice.as_ref().unwrap().failed());
        assert!(app.toasts.is_empty());

        let table = "\t1000\t2000\t3000\n40\t45.0\t47.5\t50.0\n60\t52.0\t55.0\t58.5";
        app.paste_fuel_text(0, Some(table));
        let pasted = app.table_generator.fuel.notice.clone().unwrap();
        assert!(!pasted.failed());
        assert!(pasted.lead.contains("3 × 2"), "{}", pasted.lead);
        assert!(app.table_generator.fuel.grid.is_some());
    }
}

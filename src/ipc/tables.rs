//! MCP `run_table_generator` and `get_histogram` (P2 of `docs/plans/2026-12-17-mcp-parity.md`).
//!
//! Both run headless on the GUI's own code paths (`mapping_for`, `run_generator`,
//! `histogram_bins_for`), so a table or grid from MCP is the one the user would get. Nothing in
//! the app changes unless `show` is set.

use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

use crate::analysis::tables::binning::{Aggregate, Confidence};
use crate::analysis::tables::channel_map::Suggestion;
use crate::analysis::tables::fuel_correction::{self as fc, PastedLayout};
use crate::analysis::tables::paste::{AxisUnitMap, parse_table};
use crate::analysis::tables::{
    AxisBasis, AxisSpec, BasisDifference, ChannelMapping, ChannelRole, GeneratorKind, LoadKind,
    RejectReason, TableAccumulator, TableAnalyzer, TableGrid, mapped_column,
};
use crate::app::UltraLogApp;
use crate::i18n::MCP_LOCALE;
use crate::state::{HistogramConfig, HistogramMode, SampleFilter};
use crate::ui::histogram::HistAxis;
use crate::ui::table_generator::{FuelTable, RunError};

use super::commands::*;

/// A stable id from a Rust variant name: `LambdaTarget` -> `lambda_target`.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn role_id(role: ChannelRole) -> String {
    snake(&format!("{role:?}"))
}

fn reject_id(r: RejectReason) -> String {
    snake(&format!("{r:?}"))
}

fn map_id(m: AxisUnitMap) -> &'static str {
    match m {
        AxisUnitMap::Same => "same",
        AxisUnitMap::KpaAbsToGauge => "kpa_abs_to_gauge",
        AxisUnitMap::KpaGaugeToAbs => "kpa_gauge_to_abs",
        AxisUnitMap::PsiToKpa => "psi_to_kpa",
        AxisUnitMap::BarToKpa => "bar_to_kpa",
    }
}

fn parse_map(id: &str) -> Option<AxisUnitMap> {
    [
        AxisUnitMap::Same,
        AxisUnitMap::KpaAbsToGauge,
        AxisUnitMap::KpaGaugeToAbs,
        AxisUnitMap::PsiToKpa,
        AxisUnitMap::BarToKpa,
    ]
    .into_iter()
    .find(|m| map_id(*m) == id)
}

fn warn(id: &str, text: impl Into<String>) -> TextWithId {
    TextWithId {
        id: id.to_string(),
        text: text.into(),
    }
}

/// Why a file is not binned into a table that was started on another [`AxisBasis`]: the
/// axes hold bare numbers, so a psi log on kPa edges or a gauge log on absolute ones lands
/// in the wrong cells with no error. The GUI starts a new table for such a log
/// (`table_run_plan`); one MCP call builds one table, so the file is left out with this text.
fn basis_refusal(difference: &BasisDifference) -> String {
    let unit = |u: &str| {
        if u.is_empty() {
            "no unit".to_string()
        } else {
            u.to_string()
        }
    };
    let reference = |gauge: bool| if gauge { "gauge" } else { "absolute" };
    let what = match difference {
        BasisDifference::Load(table, log) => {
            format!("its Y axis is {log} and the table's is {table}")
        }
        BasisDifference::Unit(axis, table, log) => format!(
            "its {axis} channel is in {} and the table's is in {}",
            unit(log),
            unit(table)
        ),
        BasisDifference::Reference(table_gauge) => format!(
            "its manifold pressure is {} and the table's is {}",
            reference(!*table_gauge),
            reference(*table_gauge)
        ),
    };
    format!(
        "axes_basis_differs: not binned, because {what}. The table's axes come from the first \
         file. Run this file in its own call."
    )
}

fn axis_info(a: &AxisSpec) -> AxisInfo {
    AxisInfo {
        label: a.label.clone(),
        unit: a.unit.clone(),
        edges: a.edges.clone(),
        breakpoints: a.breakpoints.clone(),
        open_ends: a.open_ends,
    }
}

fn grid_info(grid: &TableGrid, aggregate: Aggregate) -> TableGridInfo {
    let cells: Vec<_> = grid.cells.iter().flatten().collect();
    TableGridInfo {
        x_axis: axis_info(&grid.x_axis),
        y_axis: axis_info(&grid.y_axis),
        rows: grid.rows(),
        cols: grid.cols(),
        values: cells
            .iter()
            .map(|c| (c.count > 0 && c.median.is_finite()).then_some(c.median))
            .collect(),
        mad: cells
            .iter()
            .map(|c| {
                (c.count > 0 && aggregate == Aggregate::Median && c.mad.is_finite())
                    .then_some(c.mad)
            })
            .collect(),
        counts: cells.iter().map(|c| c.count).collect(),
        confidence: cells
            .iter()
            .map(|c| {
                match c.confidence {
                    Confidence::Empty => "empty",
                    Confidence::Low => "low",
                    Confidence::Medium => "medium",
                    Confidence::High => "high",
                }
                .to_string()
            })
            .collect(),
    }
}

/// The axes a run bins on, and what they came from.
struct RunAxes {
    axes: (AxisSpec, AxisSpec),
    source: String,
    load_map: Option<AxisUnitMap>,
    /// Fuel Correction on a table: the table, its layout and the tune values (for `show`).
    fuel: Option<FuelTable>,
}

impl UltraLogApp {
    /// Each file's mapping: the suggestion, with the caller's names (matched case-insensitively
    /// to a channel of that file) and load kind put over it.
    fn run_mapping(
        &self,
        kind: GeneratorKind,
        file_index: usize,
        overrides: &HashMap<ChannelRole, String>,
        load: Option<LoadKind>,
    ) -> (Suggestion, Vec<ChannelRole>) {
        let mut suggestion = self.mapping_for(kind, file_index, None);
        let mut from_caller = Vec::new();
        let channels = &self.files[file_index].log.channels;
        for (role, name) in overrides {
            if let Some(c) = channels
                .iter()
                .find(|c| c.name().eq_ignore_ascii_case(name))
            {
                suggestion.mapping.assignments.insert(*role, c.name());
                from_caller.push(*role);
            }
        }
        if let Some(load) = load {
            suggestion.mapping.load_kind = load;
        }
        (suggestion, from_caller)
    }

    fn run_axes(
        &self,
        p: &TableRunParams,
        kind: GeneratorKind,
        generator: &dyn TableAnalyzer,
        file_index: usize,
        mapping: &ChannelMapping,
    ) -> Result<RunAxes, String> {
        let on_table = p.axes_from_tune.is_some() || p.pasted_table.is_some();
        if on_table
            && !matches!(
                kind,
                GeneratorKind::FuelCorrection | GeneratorKind::KnockMap
            )
        {
            return Err(
                "axes_from_tune and pasted_table are for fuel_correction and knock_map".to_string(),
            );
        }
        if p.axes_from_tune.is_some() && p.pasted_table.is_some() {
            return Err("Give axes_from_tune or pasted_table, not both".to_string());
        }
        let log = &self.files[file_index].log;
        if on_table {
            let (grid, source, tune_values, across_top) = if let Some(name) = &p.axes_from_tune {
                let tune = self.files[file_index]
                    .tune()
                    .ok_or("The first file has no tune. Attach a .msq with attach_tune")?;
                let table = tune
                    .tables()
                    .into_iter()
                    .find(|t| t.name.eq_ignore_ascii_case(name) && t.as_lambda.is_none())
                    .ok_or_else(|| format!("The tune has no table {name}. Call get_tune"))?;
                let grid = tune.grid(&table)?;
                let values = tune
                    .table_values(table.name)
                    .map(|v| (table.name, v.to_vec()));
                (grid, format!("tune:{}", table.name), values, false)
            } else {
                let grid = parse_table(p.pasted_table.as_deref().unwrap_or_default())?;
                let across = p
                    .load_across_top
                    .unwrap_or_else(|| fc::guess_load_across_top(&grid));
                (grid, "pasted".to_string(), None, across)
            };
            let bps = if across_top {
                grid.x_breakpoints()
            } else {
                grid.y_breakpoints()
            };
            let load_map = match p.load_unit_map.as_deref().unwrap_or("auto") {
                "auto" => mapped_column(log, mapping, mapping.load_kind.role())
                    .ok()
                    .flatten()
                    .and_then(|col| AxisUnitMap::suggest(bps, &col))
                    .unwrap_or_default(),
                id => parse_map(id).ok_or_else(|| {
                    format!(
                        "Unknown load_unit_map {id}: use auto, same, kpa_abs_to_gauge, \
                         kpa_gauge_to_abs, psi_to_kpa or bar_to_kpa"
                    )
                })?,
            };
            let layout = PastedLayout {
                load_map,
                load_across_top: across_top,
            };
            let axes = fc::pasted_axes(&grid, mapping.load_kind, layout)?;
            let fuel =
                (kind == GeneratorKind::FuelCorrection).then_some((grid, layout, tune_values));
            return Ok(RunAxes {
                axes,
                source,
                load_map: Some(load_map),
                fuel,
            });
        }
        let mut axes = generator.default_axes(log, mapping);
        let mut source = "default".to_string();
        for (given, axis) in [(&p.x_edges, &mut axes.0), (&p.y_edges, &mut axes.1)] {
            if let Some(edges) = given {
                let spec = AxisSpec::new(axis.label.clone(), axis.unit.clone(), edges.clone());
                if !spec.is_valid() || spec.edges.len() != edges.len() {
                    return Err(format!(
                        "Edges must be at least two different finite numbers, ascending, at most {} cells",
                        crate::analysis::tables::binning::MAX_BINS_PER_AXIS
                    ));
                }
                *axis = spec;
                source = "edges".to_string();
            }
        }
        Ok(RunAxes {
            axes,
            source,
            load_map: None,
            fuel: None,
        })
    }

    /// MCP `run_table_generator` (R3).
    pub(crate) fn table_run_info(&mut self, p: &TableRunParams) -> Result<TableRunInfo, String> {
        let start = Instant::now();
        let kind = GeneratorKind::from_id(&p.generator).ok_or_else(|| {
            format!(
                "Unknown generator {}: use lambda_delay, accel_enrich, fuel_correction or knock_map",
                p.generator
            )
        })?;
        if p.file_ids.is_empty() {
            return Err("Name at least one file".to_string());
        }
        if p.file_ids.len() > MAX_TABLE_FILES {
            return Err(format!("At most {MAX_TABLE_FILES} files per call"));
        }
        let mut files: Vec<usize> = Vec::new();
        for id in &p.file_ids {
            let i = self.file_index(id)?;
            if !files.contains(&i) {
                files.push(i);
            }
        }
        let uses_delay = matches!(
            kind,
            GeneratorKind::AccelEnrich | GeneratorKind::FuelCorrection
        );
        let filter = p.filter.as_deref().map(str::trim).filter(|f| !f.is_empty());
        if filter.is_some() && kind != GeneratorKind::FuelCorrection {
            return Err("filter is for fuel_correction".to_string());
        }

        // Parameters: the GUI's generator, with the caller's values put over it
        let mut generator = self.generator_for(kind);
        if let Some(params) = &p.params {
            let mut config = generator.get_config();
            for (key, value) in params {
                if !config.parameters.contains_key(key) {
                    let mut keys: Vec<&String> = config.parameters.keys().collect();
                    keys.sort();
                    return Err(format!("Unknown parameter {key}. Parameters: {keys:?}"));
                }
                let text = match value {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                config.parameters.insert(key.clone(), text);
            }
            generator.set_config(&config);
        }
        let roles = generator.roles();

        // Mapping overrides by role id
        let mut overrides = HashMap::new();
        for (id, channel) in p.mapping.iter().flatten() {
            let role = roles.iter().map(|r| r.role).find(|r| role_id(*r) == *id);
            let Some(role) = role else {
                let ids: Vec<String> = roles.iter().map(|r| role_id(r.role)).collect();
                return Err(format!(
                    "Unknown role {id} for {}. Roles: {ids:?}",
                    p.generator
                ));
            };
            // A name no file has is a typo: refused, not run on the suggestion
            let known = files.iter().any(|&f| {
                self.files[f]
                    .log
                    .channels
                    .iter()
                    .any(|c| c.name().eq_ignore_ascii_case(channel.trim()))
            });
            if !known {
                return Err(format!(
                    "No file has a channel {channel} (role {id}). Call list_channels"
                ));
            }
            overrides.insert(role, channel.trim().to_string());
        }
        let load = match p.load.as_deref() {
            None => None,
            Some("map") => Some(LoadKind::Map),
            Some("tps") => Some(LoadKind::Tps),
            Some(other) => return Err(format!("Unknown load {other}: use map or tps")),
        };
        let mappings: Vec<(Suggestion, Vec<ChannelRole>)> = files
            .iter()
            .map(|&f| self.run_mapping(kind, f, &overrides, load))
            .collect();

        let run_axes = self.run_axes(
            p,
            kind,
            generator.as_ref(),
            files[0],
            &mappings[0].0.mapping,
        )?;
        let mut warnings = Vec::new();
        if run_axes.source == "default" && files.len() > 1 {
            warnings.push(warn(
                "axes_from_first_file",
                "The axes come from the first file's data and are used for every file",
            ));
        }

        // The lambda delay (Accel Enrichment, Fuel Correction)
        let (delay, delay_used) = if uses_delay {
            match p.delay_table.as_deref().unwrap_or("gui") {
                "gui" => match self.gui_delay_table() {
                    Some(g) => (Some(g), "gui"),
                    None => {
                        warnings.push(warn(
                            "no_gui_delay_table",
                            "The app has no Lambda Delay table, so the delay comes from RPM",
                        ));
                        (None, "none")
                    }
                },
                "run" => {
                    let (grid, skipped) = self.delay_run(&files)?;
                    if !skipped.is_empty() {
                        warnings.push(warn(
                            "delay_run_skipped",
                            format!(
                                "Not in the Lambda Delay run, because their axes are on \
                                 another basis than the first file's: {}",
                                skipped.join(", ")
                            ),
                        ));
                    }
                    (Some(grid), "run")
                }
                "none" => (None, "none"),
                other => return Err(format!("Unknown delay_table {other}: use gui, run or none")),
            }
        } else {
            if p.delay_table.is_some() {
                return Err("delay_table is for accel_enrich and fuel_correction".to_string());
            }
            (None, "")
        };

        // The basis of the table is the first file's (its axes are). A file on another basis
        // is left out with the reason, never binned on axes in another unit
        let basis_of = |app: &Self, k: usize| {
            app.file_basis(generator.as_ref(), files[k], &mappings[k].0.mapping)
        };
        let table_basis = (files.len() > 1).then(|| basis_of(self, 0)).flatten();

        // Run each file into one accumulator
        let mut acc = TableAccumulator::new(kind, run_axes.axes.clone(), generator.measures());
        let tune_values = run_axes
            .fuel
            .as_ref()
            .and_then(|f| f.2.as_ref())
            .map(|(n, v)| (*n, v.as_slice()));
        let mut file_infos = Vec::new();
        let mut last_report = None;
        for (k, &fi) in files.iter().enumerate() {
            let (suggestion, from_caller) = &mappings[k];
            let mapping = &suggestion.mapping;
            let refusal = table_basis
                .as_ref()
                .filter(|_| k > 0)
                .and_then(|table| table.difference(&basis_of(self, k)?));
            let result = match &refusal {
                Some(difference) => Err(RunError::Analysis(basis_refusal(difference))),
                None => self.run_generator(
                    generator.as_ref(),
                    kind,
                    fi,
                    mapping,
                    &run_axes.axes,
                    delay.as_ref(),
                    filter,
                    tune_values,
                    MCP_LOCALE,
                ),
            };
            let file = &self.files[fi];
            let mut info = FileRunInfo {
                file_id: fi.to_string(),
                name: file.name.clone(),
                mapping: roles
                    .iter()
                    .map(|r| {
                        let channel = mapping.get(r.role).map(str::to_string);
                        let caller = from_caller.contains(&r.role);
                        let score = (!caller)
                            .then(|| {
                                suggestion.candidates.get(&r.role).and_then(|cs| {
                                    cs.iter()
                                        .find(|c| Some(&c.channel) == channel.as_ref())
                                        .map(|c| c.score)
                                })
                            })
                            .flatten();
                        RoleMappingInfo {
                            role: role_id(r.role),
                            label: r.role.label().to_string(),
                            required: r.required,
                            channel,
                            score,
                            tie: !caller && suggestion.ambiguous.contains(&r.role),
                            from_caller: caller,
                        }
                    })
                    .collect(),
                load: mapping.load_kind.label().to_string(),
                error: None,
                events_found: 0,
                accepted: 0,
                rejected: BTreeMap::new(),
                samples_running: 0,
                samples_used: 0,
                sample_rejects: BTreeMap::new(),
                warnings: Vec::new(),
                filter: None,
            };
            match result {
                Ok((events, report)) => {
                    info.events_found = report.candidates;
                    info.accepted = report.accepted;
                    info.rejected = report
                        .rejected
                        .iter()
                        .map(|(r, n)| (reject_id(*r), *n))
                        .collect();
                    info.samples_running = report.samples_running;
                    info.samples_used = report.samples_used;
                    info.sample_rejects = report
                        .sample_rejects
                        .iter()
                        .map(|(r, n)| (reject_id(*r), *n))
                        .collect();
                    info.warnings = report.warnings.clone();
                    info.filter = report.filter.clone();
                    acc.add_log(file.load_id, &file.name, events, report.clone());
                    last_report = Some(report);
                }
                // An invalid filter is the caller's error, whatever the file
                Err(RunError::Filter(e)) => return Err(e),
                Err(RunError::Analysis(e)) => info.error = Some(e),
            }
            file_infos.push(info);
        }
        if acc.logs.is_empty() {
            let why: Vec<String> = file_infos
                .iter()
                .filter_map(|f| f.error.as_ref().map(|e| format!("{}: {e}", f.name)))
                .collect();
            return Err(format!("No file gave a table. {}", why.join("; ")));
        }

        // The measure
        let measures: Vec<MeasureInfo> = acc
            .measures
            .iter()
            .map(|m| MeasureInfo {
                key: m.key.to_string(),
                label: m.label.to_string(),
                unit: m.unit.to_string(),
                aggregate: match m.aggregate() {
                    Aggregate::Median => "median",
                    Aggregate::Sum => "sum",
                    Aggregate::Max => "max",
                }
                .to_string(),
            })
            .collect();
        let m = match &p.measure {
            None => 0,
            Some(key) => measures.iter().position(|x| x.key == *key).ok_or_else(|| {
                let keys: Vec<&str> = measures.iter().map(|x| x.key.as_str()).collect();
                format!("Unknown measure {key}. Measures: {keys:?}")
            })?,
        };
        let grid = acc.grid(m);
        let grid_out = grid_info(&grid, acc.measures[m].aggregate());
        let flagged_cells = if kind == GeneratorKind::FuelCorrection {
            fc::grid_flags(&acc)
                .iter()
                .enumerate()
                .flat_map(|(row, cols)| {
                    cols.iter()
                        .enumerate()
                        .filter(|(_, f)| f.any())
                        .map(move |(col, f)| {
                            let mut flags = Vec::new();
                            for (on, id) in [
                                (f.large, "large_correction"),
                                (f.leans_rich_target, "removes_fuel_at_rich_target"),
                                (f.high_duty, "high_injector_duty"),
                                (f.low_fuel_pressure, "low_fuel_pressure"),
                            ] {
                                if on {
                                    flags.push(id.to_string());
                                }
                            }
                            CellFlagInfo { row, col, flags }
                        })
                })
                .collect()
        } else {
            Vec::new()
        };
        let events = p.include_events.then(|| {
            let mut list: Vec<TableEventInfo> = acc
                .events
                .iter()
                .map(|e| TableEventInfo {
                    file_id: files
                        .iter()
                        .find(|&&f| self.files[f].load_id == e.log_id)
                        .map(|f| f.to_string())
                        .unwrap_or_default(),
                    time: e.time,
                    rpm: e.rpm,
                    axis_value: e.axis_value,
                    value: Some(e.value(m)).filter(|v| v.is_finite()),
                    reject: e.reject.map(reject_id),
                    note: e.note.clone(),
                })
                .collect();
            list.sort_by(|a, b| a.file_id.cmp(&b.file_id).then(a.time.total_cmp(&b.time)));
            Capped::first(
                list,
                resolve_cap(p.max_events, DEFAULT_MAX_EVENTS, MAX_EVENTS_LIMIT),
            )
        });
        let mut params: BTreeMap<String, String> =
            generator.get_config().parameters.into_iter().collect();
        params.retain(|_, v| !v.is_empty());

        let info = TableRunInfo {
            generator: kind.id().to_string(),
            measure: measures[m].clone(),
            measures,
            axes_source: run_axes.source.clone(),
            load_unit_map: run_axes.load_map.map(|m| map_id(m).to_string()),
            delay_table: uses_delay.then(|| delay_used.to_string()),
            params,
            files: file_infos,
            grid: grid_out,
            flagged_cells,
            events,
            warnings,
            shown: p.show,
            computation_time_ms: start.elapsed().as_millis() as u64,
        };
        if p.show {
            let suggestion = mappings.into_iter().next().map(|m| m.0).unwrap_or_default();
            self.show_table_run(
                kind,
                files[0],
                suggestion,
                acc,
                last_report,
                m,
                run_axes.fuel,
                filter,
            );
        }
        Ok(info)
    }

    /// A Lambda Delay table from the same files, on the first file's default axes
    /// (`delay_table: run`).
    /// The basis of a file's axes under `mapping`, or `None` when RPM or the load is not
    /// mapped: an empty unit would read as "another unit", and the generator's own refusal
    /// ("Missing required channel") is the answer the caller can act on.
    fn file_basis(
        &self,
        generator: &dyn TableAnalyzer,
        file: usize,
        mapping: &ChannelMapping,
    ) -> Option<AxisBasis> {
        let mapped = |role| mapping.get(role).is_some();
        if !mapped(ChannelRole::Rpm) || !mapped(mapping.load_kind.role()) {
            return None;
        }
        let log = &self.files[file].log;
        Some(AxisBasis::of(
            log,
            mapping,
            &generator.default_axes(log, mapping).1,
        ))
    }

    /// The Lambda Delay table of `files` on the first file's axes, and the names of the
    /// files left out because their basis is another (the same rule as the main run).
    fn delay_run(&self, files: &[usize]) -> Result<(TableGrid, Vec<String>), String> {
        let kind = GeneratorKind::LambdaDelay;
        let generator = self.generator_for(kind);
        let first = self.mapping_for(kind, files[0], None).mapping;
        let axes = generator.default_axes(&self.files[files[0]].log, &first);
        let table_basis = self.file_basis(generator.as_ref(), files[0], &first);
        let mut acc = TableAccumulator::new(kind, axes.clone(), generator.measures());
        let mut skipped = Vec::new();
        for &f in files {
            let mapping = self.mapping_for(kind, f, None).mapping;
            let differs = table_basis.as_ref().is_some_and(|table| {
                self.file_basis(generator.as_ref(), f, &mapping)
                    .is_some_and(|own| table.difference(&own).is_some())
            });
            if differs {
                skipped.push(self.files[f].name.clone());
                continue;
            }
            if let Ok((events, report)) = self.run_generator(
                generator.as_ref(),
                kind,
                f,
                &mapping,
                &axes,
                None,
                None,
                None,
                MCP_LOCALE,
            ) {
                acc.add_log(self.files[f].load_id, &self.files[f].name, events, report);
            }
        }
        if acc.is_empty() {
            return Err(
                "delay_table run: Lambda Delay found no events in these files. Use gui or none"
                    .to_string(),
            );
        }
        Ok((acc.grid(0), skipped))
    }

    /// MCP `get_histogram` (R10): the GUI's binning, with an invalid formula an error.
    pub(crate) fn histogram_info(&self, p: &HistogramParams) -> Result<HistogramInfo, String> {
        let fi = self.file_index(&p.file_id)?;
        let channel = |name: &str| {
            self.channel_by_name(fi, name)
                .ok_or_else(|| format!("Channel not found: {name}"))
        };
        let (xi, x_name, x_unit) = channel(&p.x)?;
        let (yi, y_name, y_unit) = channel(&p.y)?;
        let z = p.z.as_deref().map(channel).transpose()?;
        let stat = p
            .stat
            .clone()
            .unwrap_or_else(|| if z.is_some() { "mean" } else { "hits" }.to_string());
        if !matches!(stat.as_str(), "mean" | "min" | "max" | "hits") {
            return Err(format!("Unknown stat {stat}: use mean, min, max or hits"));
        }
        if stat != "hits" && z.is_none() {
            return Err(format!("stat {stat} needs a z channel"));
        }
        let size = |n: Option<usize>| {
            let n = n.unwrap_or(32);
            if (4..=MAX_HISTOGRAM_BINS).contains(&n) {
                Ok(n)
            } else {
                Err(format!(
                    "columns and rows must be 4 to {MAX_HISTOGRAM_BINS}"
                ))
            }
        };
        let range = |r: Option<[f64; 2]>| match r {
            Some([lo, hi]) if lo.is_finite() && hi.is_finite() && lo < hi => Ok(Some((lo, hi))),
            Some(_) => Err("A range must be [min, max] with min < max".to_string()),
            None => Ok(None),
        };
        let mut filters = Vec::new();
        for f in &p.filters {
            let (ci, name, _) = channel(&f.channel)?;
            let mut sf = SampleFilter::new(ci, name);
            sf.min_value = f.min;
            sf.max_value = f.max;
            filters.push(sf);
        }
        let config = HistogramConfig {
            x_channel: Some(xi),
            y_channel: Some(yi),
            z_channel: z.as_ref().map(|z| z.0),
            mode: if stat == "hits" {
                HistogramMode::HitCount
            } else {
                HistogramMode::AverageZ
            },
            custom_grid_columns: size(p.columns)?,
            custom_grid_rows: size(p.rows)?,
            custom_x_range: range(p.x_range)?,
            custom_y_range: range(p.y_range)?,
            sample_filters: filters,
            ..Default::default()
        };
        let keep = match p.filter.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            Some(formula) => Some(crate::expression::filter::evaluate_filter(
                formula,
                &self.files[fi].log,
            )?),
            None => None,
        };
        let bins = self.histogram_bins_for(fi, &config, keep.as_deref())?;
        let min_hits = p.min_hits.unwrap_or(1).max(1);
        let mut values = Vec::new();
        let mut hits = Vec::new();
        for (r, row) in bins.hit_counts.iter().enumerate() {
            for (c, &h) in row.iter().enumerate() {
                hits.push(h);
                values.push((h >= min_hits).then(|| match stat.as_str() {
                    "hits" => h as f64,
                    "min" => bins.z_mins[r][c],
                    "max" => bins.z_maxs[r][c],
                    _ => bins.z_sums[r][c] / h as f64,
                }));
            }
        }
        let edges = |a: &HistAxis| match a {
            HistAxis::Uniform { min, range, n, .. } => (0..=*n)
                .map(|i| min + range * i as f64 / *n as f64)
                .collect(),
            HistAxis::Breakpoints { axis, .. } => axis.edges.clone(),
        };
        Ok(HistogramInfo {
            x_channel: x_name,
            x_unit,
            y_channel: y_name,
            y_unit,
            z_channel: z.as_ref().map(|z| z.1.clone()),
            z_unit: z.map(|z| z.2),
            stat,
            rows: bins.y_axis.n(),
            cols: bins.x_axis.n(),
            x_edges: edges(&bins.x_axis),
            y_edges: edges(&bins.y_axis),
            values,
            hits,
            samples: bins.samples,
            records: self.files[fi].log.record_count(),
            filter: keep.is_some().then(|| p.filter.clone().unwrap_or_default()),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::analysis::tables::GeneratorContext;
    use crate::state::{ActiveTool, LoadResult};

    const HALTECH: &str = "exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv";
    const RUSEFI: &str = "exampleLogs/rusefi/rusefilog.mlg";
    /// 1,300 rows with a wideband and its target: quick in a debug build.
    const SHORT: &str = "exampleLogs/haltech/2025-07-18_0215pm_Log1118.csv";

    fn app_with(paths: &[&str]) -> UltraLogApp {
        let mut app = UltraLogApp::default();
        for path in paths {
            let LoadResult::Success(file) = UltraLogApp::load_file_sync(PathBuf::from(path)) else {
                panic!("{path} does not load");
            };
            app.files.push(*file);
        }
        app
    }

    fn params(generator: &str, files: &[&str]) -> TableRunParams {
        TableRunParams {
            generator: generator.to_string(),
            file_ids: files.iter().map(|f| f.to_string()).collect(),
            ..Default::default()
        }
    }

    /// The MCP run gives the events a direct run of the generator gives, changes nothing in the
    /// app, and its largest answer fits the guard.
    #[test]
    fn fuel_correction_runs_headless_like_the_generator() {
        let mut app = app_with(&[HALTECH]);
        let info = app
            .table_run_info(&params("fuel_correction", &["0"]))
            .unwrap();
        assert!(app.table_generator.accumulators.is_empty());
        assert!(!info.shown);
        assert_eq!(info.delay_table.as_deref(), Some("none"));
        assert!(info.warnings.iter().any(|w| w.id == "no_gui_delay_table"));

        // Parity with a direct run on the same mapping and axes
        let kind = GeneratorKind::FuelCorrection;
        let generator = kind.create();
        let mapping = app.mapping_for(kind, 0, None).mapping;
        let log = &app.files[0].log;
        let axes = generator.default_axes(log, &mapping);
        let ctx = GeneratorContext {
            delay_table: None,
            keep: None,
        };
        let (events, report) = generator.analyze(log, "x", &mapping, &axes, &ctx).unwrap();
        let file = &info.files[0];
        assert_eq!(file.events_found, report.candidates);
        assert_eq!(
            file.accepted,
            events.iter().filter(|e| e.accepted()).count()
        );
        assert_eq!(file.samples_used, report.samples_used);
        assert!(file.samples_running > 0);
        assert!(
            file.sample_rejects
                .keys()
                .all(|k| k.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        );
        let rpm = file.mapping.iter().find(|r| r.role == "rpm").unwrap();
        assert!(rpm.channel.is_some() && rpm.required);

        let g = &info.grid;
        assert_eq!((g.rows, g.cols), (axes.1.bins(), axes.0.bins()));
        assert_eq!(g.values.len(), g.rows * g.cols);
        assert_eq!(g.counts.iter().sum::<usize>(), file.accepted);
        crate::ipc::commands::assert_response_fits("fuel correction", &info);

        // Every measure, with events, on 64 x 64 cells
        let mut big = params("fuel_correction", &["0"]);
        big.x_edges = Some((0..=64).map(|i| 500.0 + 125.0 * i as f64).collect());
        big.y_edges = Some((0..=64).map(|i| -100.0 + 5.0 * i as f64).collect());
        big.include_events = true;
        big.max_events = Some(MAX_EVENTS_LIMIT);
        // The first and the last measure: the arrays have the same length for every measure
        for m in [&info.measures[0], info.measures.last().unwrap()] {
            big.measure = Some(m.key.clone());
            let r = app.table_run_info(&big).unwrap();
            assert_eq!((r.grid.rows, r.grid.cols), (64, 64));
            assert_eq!(r.axes_source, "edges");
            crate::ipc::commands::assert_response_fits(&m.key, &r);
        }
    }

    #[test]
    fn bad_input_is_refused_with_the_choices() {
        let mut app = app_with(&[SHORT]);
        let mut p = params("fuel_correction", &["0"]);
        p.filter = Some("RPM >".into());
        assert!(app.table_run_info(&p).is_err());
        let mut p = params("fuel_correction", &["0"]);
        p.mapping = Some([("nope".to_string(), "RPM".to_string())].into());
        assert!(app.table_run_info(&p).unwrap_err().contains("rpm"));
        // A typo in a channel name is refused, not run on the suggestion
        let mut p = params("fuel_correction", &["0"]);
        p.mapping = Some([("lambda".to_string(), "Wideband O2 Overal".to_string())].into());
        assert!(app.table_run_info(&p).unwrap_err().contains("Overal"));
        // An empty filter is no filter
        let mut p = params("fuel_correction", &["0"]);
        p.filter = Some("  ".into());
        assert!(app.table_run_info(&p).is_ok());
        let mut p = params("fuel_correction", &["0"]);
        p.params = Some([("nope".to_string(), serde_json::json!(1))].into());
        assert!(app.table_run_info(&p).unwrap_err().contains("warmup_s"));
        let mut p = params("lambda_delay", &["0"]);
        p.measure = Some("nope".into());
        assert!(app.table_run_info(&p).is_err());
        let mut p = params("lambda_delay", &["0"]);
        p.axes_from_tune = Some("veTable".into());
        assert!(app.table_run_info(&p).is_err());
        let mut p = params("knock_map", &["0"]);
        p.delay_table = Some("run".into());
        assert!(app.table_run_info(&p).is_err());
        assert!(app.table_run_info(&params("dyno", &["0"])).is_err());
        assert!(app.table_run_info(&params("knock_map", &[])).is_err());
    }

    #[test]
    fn a_caller_mapping_and_params_are_used_and_reported() {
        let mut app = app_with(&[SHORT]);
        let mut p = params("fuel_correction", &["0"]);
        p.params = Some([("warmup_s".to_string(), serde_json::json!(60.0))].into());
        p.load = Some("tps".into());
        let info = app.table_run_info(&p).unwrap();
        assert_eq!(info.params.get("warmup_s").map(String::as_str), Some("60"));
        assert_eq!(info.files[0].load, LoadKind::Tps.label());
        // The GUI's own generator keeps its parameters
        let gui = app
            .generator_for(GeneratorKind::FuelCorrection)
            .get_config();
        assert_ne!(
            gui.parameters.get("warmup_s").map(String::as_str),
            Some("60")
        );
    }

    /// A log on another basis than the table's is left out with the reason: until 4.2.0 it
    /// was binned on the first file's axes. The MegaSquirt log gives a table when it runs
    /// alone, so it is a log that used to land in the wrong cells.
    #[test]
    fn a_file_on_another_basis_is_not_binned() {
        const MEGASQUIRT: &str = "exampleLogs/megasquirt/10.92.csv";
        const SPEEDUINO: &str = "exampleLogs/speeduino/speeduino.mlg";
        let mut app = app_with(&[SHORT, MEGASQUIRT, SHORT, SPEEDUINO]);
        let alone = app
            .table_run_info(&params("fuel_correction", &["1"]))
            .unwrap();
        assert!(
            alone.files[0].accepted > 0,
            "the MegaSquirt log gives a table"
        );

        let info = app
            .table_run_info(&params("fuel_correction", &["0", "1", "2", "3"]))
            .unwrap();
        let error = info.files[1].error.as_deref().expect("it is refused");
        assert!(error.starts_with("axes_basis_differs"), "{error}");
        assert_eq!(info.files[1].accepted, 0);
        // The files on the table's basis are binned as before
        assert!(info.files[0].error.is_none() && info.files[2].error.is_none());
        let first = app
            .table_run_info(&params("fuel_correction", &["0"]))
            .unwrap();
        assert_eq!(info.files[0].accepted, first.files[0].accepted);
        // A log with no RPM channel gets the generator's own refusal, which the caller can
        // act on, not "another unit"
        let error = info.files[3].error.as_deref().expect("it is refused");
        assert!(!error.contains("axes_basis_differs"), "{error}");

        // delay_table "run" leaves the same file out of the delay table, and says so
        let mut run = params("fuel_correction", &["0", "1"]);
        run.delay_table = Some("run".into());
        let info = app.table_run_info(&run).unwrap();
        let skipped = info
            .warnings
            .iter()
            .find(|w| w.id == "delay_run_skipped")
            .expect("the skipped file is named");
        assert!(skipped.text.contains("10.92.csv"), "{}", skipped.text);
    }

    #[test]
    fn every_basis_difference_names_both_sides() {
        let load = basis_refusal(&BasisDifference::Load("MAP".into(), "TPS".into()));
        assert!(load.contains("TPS") && load.contains("MAP"), "{load}");
        let unit = basis_refusal(&BasisDifference::Unit(
            "MAP".into(),
            "kpa".into(),
            String::new(),
        ));
        assert!(unit.contains("no unit") && unit.contains("kpa"), "{unit}");
        let reference = basis_refusal(&BasisDifference::Reference(true));
        assert!(
            reference.contains("is absolute and the table's is gauge"),
            "{reference}"
        );
    }

    #[test]
    fn show_puts_the_table_in_the_tool() {
        let mut app = app_with(&[SHORT]);
        let mut tab = crate::state::Tab::new(0, "x".into());
        tab.time_range = Some((0.0, 1.0));
        app.tabs.push(tab);
        let mut p = params("lambda_delay", &["0"]);
        p.show = true;
        p.measure = Some(
            app.generator_for(GeneratorKind::LambdaDelay).measures()[1]
                .key
                .into(),
        );
        let info = app.table_run_info(&p).unwrap();
        assert!(info.shown);
        assert!(app.active_tool == ActiveTool::LambdaDelay);
        // A GUI fuel paste and filter do not stay under a table MCP shows without them
        app.table_generator.fuel.grid = Some(
            crate::analysis::tables::paste::parse_table(" \t1000\t2000\n50\t1\t2\n100\t3\t4")
                .unwrap(),
        );
        app.table_generator.fuel_filter =
            crate::expression::filter::ExpressionFilter::new("RPM > 1");
        let mut fc = params("fuel_correction", &["0"]);
        fc.show = true;
        app.table_run_info(&fc).unwrap();
        assert!(app.table_generator.fuel.grid.is_none());
        assert!(!app.table_generator.fuel_filter.is_active());
        let acc = app
            .table_generator
            .table(GeneratorKind::LambdaDelay)
            .unwrap();
        assert_eq!(acc.accepted_count(), info.files[0].accepted);
        assert_eq!(
            app.table_generator
                .measure_index(GeneratorKind::LambdaDelay),
            1
        );
        // Now the GUI has a delay table, and Accel Enrichment uses it
        let ae = app.table_run_info(&params("accel_enrich", &["0"])).unwrap();
        assert_eq!(ae.delay_table.as_deref(), Some("gui"));
        let mut run = params("fuel_correction", &["0"]);
        run.delay_table = Some("run".into());
        assert_eq!(
            app.table_run_info(&run).unwrap().delay_table.as_deref(),
            Some("run")
        );
    }

    #[test]
    fn knock_map_bins_on_the_tunes_ignition_table() {
        let mut app = app_with(&[RUSEFI]);
        let tune = app.files[0].tune().unwrap().clone();
        let table = tune
            .tables()
            .into_iter()
            .find(|t| t.name == "ignitionTable")
            .unwrap();
        let mut p = params("knock_map", &["0"]);
        p.axes_from_tune = Some("ignitiontable".into());
        p.load = Some(
            if table.load.label() == "TPS" {
                "tps"
            } else {
                "map"
            }
            .into(),
        );
        // This log has no knock channel; any channel tests the axes, which is what this is about
        p.mapping = Some([("knock_retard".to_string(), "RPM".to_string())].into());
        let info = app.table_run_info(&p).unwrap();
        assert_eq!(info.axes_source, "tune:ignitionTable");
        assert_eq!((info.grid.cols, info.grid.rows), table.size);
        assert_eq!(info.grid.x_axis.breakpoints.len(), table.size.0);
        assert!(info.load_unit_map.is_some());
    }

    #[test]
    fn histogram_bins_like_the_view_and_refuses_a_bad_formula() {
        let app = app_with(&[HALTECH]);
        let names: Vec<String> = app.files[0].log.channels.iter().map(|c| c.name()).collect();
        let rpm = names.iter().find(|n| n.as_str() == "RPM").unwrap().clone();
        let map = names
            .iter()
            .find(|n| n.contains("Manifold Pressure"))
            .unwrap()
            .clone();
        let mut p = HistogramParams {
            file_id: "0".into(),
            x: rpm.clone(),
            y: map.clone(),
            ..Default::default()
        };
        let hits = app.histogram_info(&p).unwrap();
        assert_eq!((hits.stat.as_str(), hits.rows, hits.cols), ("hits", 32, 32));
        assert_eq!(
            hits.hits.iter().map(|h| *h as usize).sum::<usize>(),
            hits.samples
        );
        assert_eq!(hits.x_edges.len(), 33);

        // The same config through the GUI path gives the same cells
        let config = HistogramConfig {
            x_channel: app.channel_by_name(0, &rpm).map(|c| c.0),
            y_channel: app.channel_by_name(0, &map).map(|c| c.0),
            mode: HistogramMode::HitCount,
            custom_grid_columns: 32,
            custom_grid_rows: 32,
            ..Default::default()
        };
        let gui = app.histogram_bins_for(0, &config, None).unwrap();
        let flat: Vec<u32> = gui.hit_counts.into_iter().flatten().collect();
        assert_eq!(flat, hits.hits);

        p.z = Some("rpm".into());
        p.columns = Some(64);
        p.rows = Some(64);
        p.filter = Some("RPM > 2000".into());
        p.min_hits = Some(3);
        let mean = app.histogram_info(&p).unwrap();
        assert_eq!(mean.stat, "mean");
        assert!(mean.samples < hits.samples);
        assert!(
            mean.values
                .iter()
                .zip(&mean.hits)
                .all(|(v, h)| v.is_some() == (*h >= 3))
        );
        assert!(mean.values.iter().flatten().all(|v| *v > 2000.0));
        crate::ipc::commands::assert_response_fits("histogram", &mean);

        p.filter = Some("RPM >".into());
        assert!(app.histogram_info(&p).is_err());
        p.filter = None;
        p.columns = Some(65);
        assert!(app.histogram_info(&p).is_err());
        p.columns = None;
        p.stat = Some("max".into());
        p.z = None;
        assert!(app.histogram_info(&p).is_err());
    }
}

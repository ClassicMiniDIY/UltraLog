//! Expression parsing and evaluation engine for computed channels
//!
//! This module handles parsing mathematical formulas that reference channel data,
//! including support for time-shifted values (both index-based and time-based),
//! and pre-computed channel statistics for anomaly detection.
//!
//! Formulas are compiled once by the built-in `engine` module (which replaced
//! the unmaintained `meval` crate while preserving its grammar exactly) and then
//! evaluated per record against a slice of variable values, so evaluating a
//! formula across a large log does no per-record parsing or allocation.
//!
//! `smooth`, `rate` and `accel_hp` need neighbouring records: their arguments are evaluated over
//! the whole log first (`window`), in time windows measured in seconds. The power functions read
//! a speed channel in the log's own unit, so production code goes through the `_for_log`
//! functions, which know the units.

mod engine;
pub mod filter;
pub(crate) mod window;

use crate::computed::{ChannelReference, TimeShift};
use crate::parsers::types::{ColumnStore, Log};
use engine::{CompiledExpr, SeriesFunc, SpeedUnit};
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

/// Pre-computed statistics for a channel, used for anomaly detection formulas
#[derive(Clone, Debug, Default)]
pub struct ChannelStatistics {
    /// Arithmetic mean of all values
    pub mean: f64,
    /// Standard deviation of all values
    pub stdev: f64,
    /// Minimum value
    pub min: f64,
    /// Maximum value
    pub max: f64,
    /// Range (max - min)
    pub range: f64,
}

/// Compute statistics for a single channel
pub fn compute_channel_statistics(channel_idx: usize, columns: &ColumnStore) -> ChannelStatistics {
    let Some(column) = columns.column(channel_idx) else {
        return ChannelStatistics::default();
    };

    let values: Vec<f64> = column.iter().copied().filter(|v| v.is_finite()).collect();

    if values.is_empty() {
        return ChannelStatistics::default();
    }

    let n = values.len() as f64;
    let sum: f64 = values.iter().sum();
    let mean = sum / n;

    let variance: f64 = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
    let stdev = variance.sqrt();

    let min = values.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);

    ChannelStatistics {
        mean,
        stdev,
        min,
        max,
        range: max - min,
    }
}

/// Compute statistics for all channels in a log
pub fn compute_all_channel_statistics(
    channel_names: &[String],
    columns: &ColumnStore,
) -> HashMap<String, ChannelStatistics> {
    let mut stats = HashMap::new();
    for (idx, name) in channel_names.iter().enumerate() {
        stats.insert(name.clone(), compute_channel_statistics(idx, columns));
    }
    stats
}

/// Regex for parsing quoted channel references with optional time shifts
/// Pattern: "Channel Name" (anything in quotes) with optional time shift
static QUOTED_CHANNEL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""([^"]+)"(?:\[([+-]?\d+)\]|@([+-]?\d+\.?\d*)s)?"#).expect("Invalid regex pattern")
});

/// Regex for parsing unquoted channel references with optional time shifts
/// Pattern: ChannelName (identifier-like) with optional time shift
static UNQUOTED_CHANNEL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([a-zA-Z_][a-zA-Z0-9_]*)(?:\[([+-]?\d+)\]|@([+-]?\d+\.?\d*)s)?"#)
        .expect("Invalid regex pattern")
});

/// Function and constant names reserved by the expression engine; these are
/// never treated as channel names. (Channels with these exact names can still
/// be referenced by quoting them.)
const RESERVED_NAMES: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "sinh", "cosh", "tanh", "asinh", "acosh",
    "atanh", "sqrt", "abs", "exp", "ln", "log", "log2", "log10", "floor", "ceil", "round", "trunc",
    "fract", "signum", "max", "min", "pow", "pi", "e", "tau", "phi", "if",
];

/// Whether `name` is a function or constant name, which the channel regex never takes as a
/// channel (case-insensitive).
pub(crate) fn is_reserved_name(name: &str) -> bool {
    RESERVED_NAMES.contains(&name.to_lowercase().as_str())
}

/// Prefixes for statistical variables that should not be treated as channel names
const STATS_PREFIXES: &[&str] = &["_mean_", "_stdev_", "_min_", "_max_", "_range_"];

/// Whether a formula references statistical variables
/// (`_mean_*`, `_stdev_*`, `_min_*`, `_max_*`, `_range_*`) and therefore needs
/// pre-computed channel statistics to evaluate.
pub fn formula_uses_statistics(formula: &str) -> bool {
    STATS_PREFIXES.iter().any(|p| formula.contains(p))
}

/// Extract all channel references from a formula
pub fn extract_channel_references(formula: &str) -> Vec<ChannelReference> {
    let mut references = Vec::new();
    // Byte spans of every quoted reference. Kept per match: `formula.find` returned only the
    // first copy, so a quoted name used twice had its second copy split into channel words.
    let mut quoted_spans: Vec<std::ops::Range<usize>> = Vec::new();

    // First, extract quoted channel names (these take precedence)
    for caps in QUOTED_CHANNEL_REGEX.captures_iter(formula) {
        quoted_spans.push(caps.get(0).unwrap().range());
        let name = caps.get(1).unwrap().as_str().to_string();
        let index_shift = caps.get(2).map(|m| m.as_str());
        let time_shift_str = caps.get(3).map(|m| m.as_str());
        let full_match = caps.get(0).unwrap().as_str().to_string();

        let time_shift = parse_time_shift(index_shift, time_shift_str);

        references.push(ChannelReference {
            name,
            time_shift,
            full_match,
        });
    }

    // Then extract unquoted channel names
    for caps in UNQUOTED_CHANNEL_REGEX.captures_iter(formula) {
        let name = caps.get(1).unwrap().as_str().to_string();
        let index_shift = caps.get(2).map(|m| m.as_str());
        let time_shift_str = caps.get(3).map(|m| m.as_str());
        let full_match = caps.get(0).unwrap().as_str().to_string();

        // Skip reserved names (engine functions/constants)
        if RESERVED_NAMES.contains(&name.to_lowercase().as_str()) {
            continue;
        }

        // Window and power functions are functions only where a '(' follows (the tokenizer's
        // rule), so a channel with the same name still works without quotes.
        if engine::is_call_only(&full_match)
            && formula[caps.get(0).unwrap().end()..]
                .trim_start()
                .starts_with('(')
        {
            continue;
        }

        // Skip statistical variable references (e.g., _mean_RPM, _stdev_AFR)
        if STATS_PREFIXES.iter().any(|p| full_match.starts_with(p)) {
            continue;
        }

        let start_pos = caps.get(0).unwrap().start();

        // Skip the exponent fragment of a scientific-notation literal (the
        // "e2" in "1e2"): an identifier of the form e<digits> immediately
        // preceded by a digit or '.' is part of a number, not a channel.
        let is_exponent_fragment = {
            let mut name_chars = name.chars();
            matches!(name_chars.next(), Some('e' | 'E'))
                && name_chars.all(|c| c.is_ascii_digit())
                && formula[..start_pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_digit() || c == '.')
        };
        if is_exponent_fragment {
            continue;
        }

        // Skip if this position is inside a quoted reference
        let is_inside_quoted = quoted_spans.iter().any(|span| span.contains(&start_pos));

        if is_inside_quoted {
            continue;
        }

        let time_shift = parse_time_shift(index_shift, time_shift_str);

        references.push(ChannelReference {
            name,
            time_shift,
            full_match,
        });
    }

    // Deduplicate by full_match
    references.sort_by_key(|r| std::cmp::Reverse(r.full_match.len())); // Sort by length descending
    let mut seen = std::collections::HashSet::new();
    references.retain(|r| seen.insert(r.full_match.clone()));

    references
}

/// Helper to parse time shift from capture groups
fn parse_time_shift(index_shift: Option<&str>, time_shift_str: Option<&str>) -> TimeShift {
    if let Some(idx_str) = index_shift {
        match idx_str.parse::<i32>() {
            Ok(offset) => TimeShift::IndexOffset(offset),
            Err(_) => TimeShift::None,
        }
    } else if let Some(time_str) = time_shift_str {
        match time_str.parse::<f64>() {
            Ok(offset) => TimeShift::TimeOffset(offset),
            Err(_) => TimeShift::None,
        }
    } else {
        TimeShift::None
    }
}

/// Metres per second in one `unit` of speed, or `None` when `unit` is not a speed.
pub(crate) fn speed_unit_to_mps(unit: &str) -> Option<f64> {
    Some(match unit.trim().to_lowercase().as_str() {
        "km/h" | "kmh" | "kph" | "kmph" | "km/hr" => engine::KMH,
        "mph" | "mi/h" | "mi/hr" => 0.44704,
        "m/s" | "mps" => 1.0,
        "ft/s" | "fps" => 0.3048,
        "kn" | "kt" | "kts" | "knot" | "knots" => 1852.0 / 3600.0,
        _ => return None,
    })
}

/// The channel names of a log, in channel order.
pub fn channel_names(log: &Log) -> Vec<String> {
    log.channels.iter().map(|c| c.name()).collect()
}

/// [`validate_formula`] against a log: also checks that a channel given to a power function is
/// a speed.
pub fn validate_for_log(formula: &str, log: &Log) -> Result<(), String> {
    let names = channel_names(log);
    validate_formula(formula, &names)?;
    let refs = extract_channel_references(formula);
    let bindings = build_channel_bindings(&refs, &names)?;
    compile_for_units(formula, &refs, &bindings, Some(log)).map(|_| ())
}

/// Whether the result depends on the log's time axis: an `@` time shift or a window function.
pub fn formula_depends_on_time(formula: &str) -> bool {
    let refs = extract_channel_references(formula);
    refs.iter()
        .any(|r| matches!(r.time_shift, TimeShift::TimeOffset(_)))
        || compile_formula(formula, &refs).is_ok_and(|c| !c.series().is_empty())
}

/// Validate a formula for syntax errors and channel availability. It knows no units; use
/// [`validate_for_log`] where there is a log.
pub fn validate_formula(formula: &str, available_channels: &[String]) -> Result<(), String> {
    if formula.trim().is_empty() {
        return Err("Formula cannot be empty".to_string());
    }

    // Extract channel references
    let refs = extract_channel_references(formula);

    // Check that all referenced channels exist
    let missing: Vec<_> = refs
        .iter()
        .filter(|r| {
            !available_channels
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&r.name))
        })
        .map(|r| r.name.clone())
        .collect();

    if !missing.is_empty() {
        return Err(format!("Unknown channels: {}", missing.join(", ")));
    }

    // Compile the formula and check that every variable it uses resolves to
    // either a channel reference or a statistical variable.
    let compiled = compile_formula(formula, &refs)?;

    let ref_names: std::collections::HashSet<String> = refs
        .iter()
        .map(|r| sanitize_var_name(&r.full_match))
        .collect();

    // Dummy statistics for every available channel (mirrors evaluation-time
    // injection so stats-based formulas validate).
    let mut stat_names = std::collections::HashSet::new();
    for channel in available_channels {
        let safe_name = sanitize_var_name(channel);
        for prefix in STATS_PREFIXES {
            stat_names.insert(format!("{prefix}{safe_name}"));
        }
    }

    for var_name in compiled.var_names() {
        if !ref_names.contains(var_name) && !stat_names.contains(var_name) {
            return Err(format!("Evaluation error: unknown variable '{var_name}'"));
        }
    }

    Ok(())
}

/// Compile a formula: replace channel references with sanitized variable
/// names, then parse with the expression engine. For checks only: it takes every speed as km/h.
fn compile_formula(formula: &str, refs: &[ChannelReference]) -> Result<CompiledExpr, String> {
    let prepared = prepare_formula(formula, refs);
    CompiledExpr::parse_with(&prepared, &|_| SpeedUnit::Mps(engine::KMH))
        .map_err(|e| format!("Parse error: {e}"))
}

/// Compile for evaluation. A power function reads a plain speed channel in the log's own unit;
/// a channel with no speed unit is an error, because a guess would give a wrong power with no
/// sign of it.
fn compile_for_units(
    formula: &str,
    refs: &[ChannelReference],
    bindings: &HashMap<String, usize>,
    log: Option<&Log>,
) -> Result<CompiledExpr, String> {
    let speed_unit = |var: &str| {
        // A statistic of a channel (`_mean_Speed`) has the channel's unit
        let channel = match STATS_PREFIXES.iter().find_map(|p| var.strip_prefix(p)) {
            Some(name) => log.and_then(|log| {
                log.channels
                    .iter()
                    .find(|c| sanitize_var_name(&c.name()) == name)
            }),
            None => refs
                .iter()
                .find(|r| sanitize_var_name(&r.full_match) == var)
                .and_then(|r| bindings.get(&r.name))
                .and_then(|&i| log?.channels.get(i)),
        };
        let name = channel.map_or_else(|| var.to_string(), |c| c.name());
        let unit = channel.map_or("", |c| c.unit());
        match speed_unit_to_mps(unit) {
            Some(mps) => SpeedUnit::Mps(mps),
            None if unit.trim().is_empty() => SpeedUnit::Unknown(format!(
                "the log gives no unit for '{name}'. Write the speed in km/h: \"{name}\" * 1 \
                 if it is km/h, \"{name}\" * 1.609344 if it is mph"
            )),
            None => SpeedUnit::Unknown(format!("'{name}' is in {unit}, which is not a speed")),
        }
    };
    let prepared = prepare_formula(formula, refs);
    CompiledExpr::parse_with(&prepared, &speed_unit).map_err(|e| format!("Parse error: {e}"))
}

/// Prepare a formula for the engine by replacing channel references with
/// sanitized variable names
fn prepare_formula(formula: &str, refs: &[ChannelReference]) -> String {
    let mut result = formula.to_string();

    // Sort refs by length (longest first) to avoid partial replacements
    let mut sorted_refs: Vec<_> = refs.iter().collect();
    sorted_refs.sort_by_key(|r| std::cmp::Reverse(r.full_match.len()));

    for r in sorted_refs {
        let var_name = sanitize_var_name(&r.full_match);
        result = result.replace(&r.full_match, &var_name);
    }

    result
}

/// Sanitize a channel reference into a valid engine variable name.
/// Encodes special characters distinctly to avoid collisions
/// (e.g., `RPM[-1]` vs `RPM[+1]` must produce different names).
fn sanitize_var_name(full_match: &str) -> String {
    let mut sanitized = String::with_capacity(full_match.len());
    for c in full_match.chars() {
        if c.is_alphanumeric() {
            sanitized.push(c);
        } else {
            // Encode special chars distinctly to prevent collisions
            match c {
                '+' => sanitized.push_str("_plus_"),
                '-' => sanitized.push_str("_neg_"),
                '[' => sanitized.push_str("_lb_"),
                ']' => sanitized.push_str("_rb_"),
                '@' => sanitized.push_str("_at_"),
                '.' => sanitized.push_str("_dot_"),
                '"' => sanitized.push_str("_q_"),
                _ => sanitized.push('_'),
            }
        }
    }

    if sanitized
        .chars()
        .next()
        .map(|c| c.is_numeric())
        .unwrap_or(true)
    {
        format!("v_{}", sanitized)
    } else {
        sanitized
    }
}

/// Build channel bindings from references to file channel indices
pub fn build_channel_bindings(
    refs: &[ChannelReference],
    available_channels: &[String],
) -> Result<HashMap<String, usize>, String> {
    let mut bindings = HashMap::new();

    for r in refs {
        // Find channel index (case-insensitive match)
        let idx = available_channels
            .iter()
            .position(|c| c.eq_ignore_ascii_case(&r.name))
            .ok_or_else(|| format!("Channel not found: {}", r.name))?;

        bindings.insert(r.name.clone(), idx);
    }

    Ok(bindings)
}

/// Where a compiled variable slot gets its value from during evaluation.
enum SlotSource<'a> {
    /// A channel reference: read from the log with an optional time shift.
    Channel {
        channel_index: usize,
        time_shift: &'a TimeShift,
    },
    /// A constant for the whole evaluation (statistical variables).
    Constant(f64),
}

/// Resolve every variable slot of a compiled formula to its value source.
fn resolve_slots<'a>(
    compiled: &CompiledExpr,
    refs: &'a [ChannelReference],
    bindings: &HashMap<String, usize>,
    stat_values: &HashMap<String, f64>,
) -> Result<Vec<SlotSource<'a>>, String> {
    let ref_by_var: HashMap<String, &ChannelReference> = refs
        .iter()
        .map(|r| (sanitize_var_name(&r.full_match), r))
        .collect();

    compiled
        .var_names()
        .iter()
        .map(|var_name| {
            if let Some(r) = ref_by_var.get(var_name) {
                let channel_index = bindings.get(&r.name).copied().ok_or_else(|| {
                    format!("Evaluation error: no binding for channel '{}'", r.name)
                })?;
                Ok(SlotSource::Channel {
                    channel_index,
                    time_shift: &r.time_shift,
                })
            } else if let Some(value) = stat_values.get(var_name) {
                Ok(SlotSource::Constant(*value))
            } else {
                Err(format!("Evaluation error: unknown variable '{var_name}'"))
            }
        })
        .collect()
}

/// Build the map of statistical variable names to their values
/// (`_mean_ChannelName`, `_stdev_ChannelName`, ...).
fn build_stat_values(statistics: &HashMap<String, ChannelStatistics>) -> HashMap<String, f64> {
    let mut values = HashMap::with_capacity(statistics.len() * STATS_PREFIXES.len());
    for (channel_name, channel_stats) in statistics {
        let safe_name = sanitize_var_name(channel_name);
        values.insert(format!("_mean_{safe_name}"), channel_stats.mean);
        values.insert(format!("_stdev_{safe_name}"), channel_stats.stdev);
        values.insert(format!("_min_{safe_name}"), channel_stats.min);
        values.insert(format!("_max_{safe_name}"), channel_stats.max);
        values.insert(format!("_range_{safe_name}"), channel_stats.range);
    }
    values
}

/// Evaluate a formula for all records in the log
///
/// If the formula uses statistical variables (`_mean_ChannelName`, ...), use
/// [`evaluate_all_records_with_stats`] and provide the statistics.
pub fn evaluate_all_records(
    formula: &str,
    bindings: &HashMap<String, usize>,
    columns: &ColumnStore,
    times: &[f64],
) -> Result<Vec<f64>, String> {
    evaluate_all_records_with_stats(formula, bindings, columns, times, None)
}

/// Evaluate a formula for all records in the log with optional pre-computed statistics
///
/// If `statistics` is provided, injects statistical variables for each channel:
/// - `_mean_ChannelName`, `_stdev_ChannelName`, `_min_ChannelName`, `_max_ChannelName`, `_range_ChannelName`
///
/// It knows no units, so a power function on a plain channel is an error here; use
/// [`evaluate_for_log`] where there is a log.
pub fn evaluate_all_records_with_stats(
    formula: &str,
    bindings: &HashMap<String, usize>,
    columns: &ColumnStore,
    times: &[f64],
    statistics: Option<&HashMap<String, ChannelStatistics>>,
) -> Result<Vec<f64>, String> {
    evaluate(formula, bindings, columns, times, statistics, None)
}

/// Evaluate a formula for every record of `log`, with the channel statistics it needs. The one
/// entry point for the app: it knows the channels' units.
pub fn evaluate_for_log(
    formula: &str,
    bindings: &HashMap<String, usize>,
    log: &Log,
) -> Result<Vec<f64>, String> {
    let statistics = formula_uses_statistics(formula)
        .then(|| compute_all_channel_statistics(&channel_names(log), &log.columns));
    evaluate(
        formula,
        bindings,
        &log.columns,
        &log.times,
        statistics.as_ref(),
        Some(log),
    )
}

fn evaluate(
    formula: &str,
    bindings: &HashMap<String, usize>,
    columns: &ColumnStore,
    times: &[f64],
    statistics: Option<&HashMap<String, ChannelStatistics>>,
    log: Option<&Log>,
) -> Result<Vec<f64>, String> {
    if columns.is_empty() {
        return Ok(Vec::new());
    }

    let refs = extract_channel_references(formula);

    // Compile once; per-record evaluation only fills the variable slots.
    let compiled = compile_for_units(formula, &refs, bindings, log)?;
    let stat_values = statistics.map(build_stat_values).unwrap_or_default();
    let slots = resolve_slots(&compiled, &refs, bindings, &stat_values)?;

    let mut values = vec![0.0_f64; slots.len()];
    // Statistical variables are constant across records; fill them once.
    for (slot, value) in slots.iter().zip(values.iter_mut()) {
        if let SlotSource::Constant(c) = slot {
            *value = *c;
        }
    }

    let num_records = columns.len();
    let mut results = Vec::with_capacity(num_records);
    let mut stack = Vec::new();

    let fill = |record_idx: usize, values: &mut [f64]| {
        for (slot, value) in slots.iter().zip(values.iter_mut()) {
            if let SlotSource::Channel {
                channel_index,
                time_shift,
            } = slot
            {
                *value = get_shifted_value(record_idx, time_shift, *channel_index, columns, times);
            }
        }
    };

    // Window functions first: each call's argument over the whole log, then the window over that
    // column. A NaN in the log or from the argument stays NaN here, so the window leaves it out. (A
    // cell that a ragged log does not have reads 0, as in any formula.)
    let mut series: Vec<Vec<f64>> = Vec::with_capacity(compiled.series().len());
    let mut series_now: Vec<f64> = Vec::with_capacity(compiled.series().len());
    if !compiled.series().is_empty() {
        window::check_times(times, num_records)?;
    }
    for call in compiled.series() {
        let mut arg = Vec::with_capacity(num_records);
        for record_idx in 0..num_records {
            fill(record_idx, &mut values);
            series_now.clear();
            series_now.extend(series.iter().map(|c| c[record_idx]));
            arg.push(call.eval_arg(&values, &series_now, &mut stack));
        }
        series.push(match call.func {
            SeriesFunc::Smooth => window::smooth(times, &arg, call.seconds),
            SeriesFunc::Rate => window::rate(times, &arg, call.seconds),
        });
    }

    for record_idx in 0..num_records {
        fill(record_idx, &mut values);
        series_now.clear();
        series_now.extend(series.iter().map(|c| c[record_idx]));

        let result = compiled.eval_with_stack(&values, &series_now, &mut stack);
        // Handle NaN and infinity
        if result.is_finite() {
            results.push(result);
        } else {
            results.push(0.0);
        }
    }

    Ok(results)
}

/// Get a channel value with time shift applied
fn get_shifted_value(
    record_index: usize,
    time_shift: &TimeShift,
    channel_index: usize,
    columns: &ColumnStore,
    times: &[f64],
) -> f64 {
    let target_idx = match time_shift {
        TimeShift::None => record_index,

        TimeShift::IndexOffset(offset) => {
            let target = record_index as i64 + *offset as i64;
            target.clamp(0, columns.len().saturating_sub(1) as i64) as usize
        }

        TimeShift::TimeOffset(seconds) => {
            let current_time = times.get(record_index).copied().unwrap_or(0.0);
            let target_time = current_time + seconds;
            find_record_at_time(times, target_time)
        }
    };

    columns.value(target_idx, channel_index).unwrap_or(0.0)
}

/// Find the record index closest to a given time using binary search
fn find_record_at_time(times: &[f64], target_time: f64) -> usize {
    if times.is_empty() {
        return 0;
    }

    // Clamp to valid time range
    let clamped_time = target_time.clamp(
        *times.first().unwrap_or(&0.0),
        *times.last().unwrap_or(&0.0),
    );

    // Binary search for closest time
    match times.binary_search_by(|t| {
        t.partial_cmp(&clamped_time)
            .unwrap_or(std::cmp::Ordering::Equal)
    }) {
        Ok(idx) => idx,
        Err(idx) => {
            // idx is where we'd insert to maintain order
            if idx == 0 {
                0
            } else if idx >= times.len() {
                times.len() - 1
            } else {
                // Check which neighbor is closer
                let prev_diff = (times[idx - 1] - clamped_time).abs();
                let next_diff = (times[idx] - clamped_time).abs();
                if prev_diff <= next_diff { idx - 1 } else { idx }
            }
        }
    }
}

/// The first `count` values of a formula over `log`, for the formula editor.
pub fn preview_for_log(
    formula: &str,
    bindings: &HashMap<String, usize>,
    log: &Log,
    count: usize,
) -> Result<Vec<f64>, String> {
    let mut values = evaluate_for_log(formula, bindings, log)?;
    values.truncate(count);
    Ok(values)
}

/// Generate preview values for a formula (first N values)
pub fn generate_preview(
    formula: &str,
    bindings: &HashMap<String, usize>,
    columns: &ColumnStore,
    times: &[f64],
    count: usize,
) -> Result<Vec<f64>, String> {
    let all_values = evaluate_all_records(formula, bindings, columns, times)?;
    Ok(all_values.into_iter().take(count).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::types::Value;

    /// A store from rows, as wide as the widest row.
    fn store(rows: Vec<Vec<Value>>) -> ColumnStore {
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        ColumnStore::from_rows(width, rows)
    }

    #[test]
    fn test_extract_simple_reference() {
        let refs = extract_channel_references("RPM * 2");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].name, "RPM");
        assert_eq!(refs[0].time_shift, TimeShift::None);
    }

    #[test]
    fn test_extract_quoted_reference() {
        let refs = extract_channel_references("\"Manifold Pressure\" + 10");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].name, "Manifold Pressure");
    }

    #[test]
    fn test_extract_index_offset() {
        let refs = extract_channel_references("RPM[-1]");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].name, "RPM");
        assert_eq!(refs[0].time_shift, TimeShift::IndexOffset(-1));
    }

    #[test]
    fn test_extract_time_offset() {
        let refs = extract_channel_references("RPM@-0.1s");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].name, "RPM");
        assert_eq!(refs[0].time_shift, TimeShift::TimeOffset(-0.1));
    }

    #[test]
    fn test_extract_multiple_references() {
        let refs = extract_channel_references("RPM + Boost * 2");
        assert_eq!(refs.len(), 2);
    }

    #[test]
    fn test_skip_reserved_names() {
        let refs = extract_channel_references("sin(RPM) + cos(Boost)");
        // Should find RPM and Boost, but not sin and cos
        assert_eq!(refs.len(), 2);
        assert!(refs.iter().all(|r| r.name != "sin" && r.name != "cos"));
    }

    #[test]
    fn test_repeated_quoted_name_stays_one_channel() {
        let f = "if(\"Wideband O2 1\" != 0, \"Wideband O2 1\" / 2, 1)";
        let refs = extract_channel_references(f);
        let names: Vec<_> = refs.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Wideband O2 1"]);
        let channels = vec!["Wideband O2 1".to_string()];
        assert!(validate_formula(f, &channels).is_ok());
        assert!(validate_formula("\"Wideband O2 1\" - \"Wideband O2 1\"", &channels).is_ok());
    }

    #[test]
    fn test_if_is_not_a_channel() {
        let refs = extract_channel_references("if(RPM > 3000, AFR, 0)");
        let names: Vec<_> = refs.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["RPM", "AFR"]);
        let channels = vec!["RPM".to_string(), "AFR".to_string()];
        assert!(validate_formula("if(RPM > 3000, AFR, 0)", &channels).is_ok());
    }

    #[test]
    fn test_comparisons_keep_time_shifts() {
        // `<` / `>` next to a shift must not end up inside the reference.
        let refs = extract_channel_references("RPM[-1] > RPM");
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].full_match, "RPM[-1]");
        let refs = extract_channel_references("\"Target Lambda\"@-0.1s < 1");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].name, "Target Lambda");
        assert_eq!(refs[0].full_match, "\"Target Lambda\"@-0.1s");
        let channels = vec!["RPM".to_string(), "Target Lambda".to_string()];
        assert!(validate_formula("RPM[-1]>RPM", &channels).is_ok());
        assert!(validate_formula("\"Target Lambda\"@-0.1s<1", &channels).is_ok());
        assert!(validate_formula("RPM < 1 < 2", &channels).is_err());
    }

    #[test]
    fn test_evaluate_conditional_filter() {
        let data = store(vec![
            vec![Value::Float(10.0), Value::Float(1000.0)],
            vec![Value::Float(12.0), Value::Float(4000.0)],
            vec![Value::Float(12.5), Value::Float(4100.0)],
        ]);
        let times = vec![0.0, 0.1, 0.2];
        let mut bindings = HashMap::new();
        bindings.insert("TPS".to_string(), 0);
        bindings.insert("RPM".to_string(), 1);
        let steady = "abs(TPS - TPS[-1]) < 2 && RPM > 3000";
        let r = evaluate_all_records(steady, &bindings, &data, &times).unwrap();
        // Record 0: TPS[-1] clamps to itself (delta 0) but RPM is low.
        assert_eq!(r, [0.0, 0.0, 1.0]);
        let r = evaluate_all_records("if(RPM[-1] < RPM, 1, -1)", &bindings, &data, &times).unwrap();
        assert_eq!(r, [-1.0, 1.0, 1.0]);
    }

    #[test]
    fn test_validate_valid_formula() {
        let channels = vec!["RPM".to_string(), "Boost".to_string()];
        let result = validate_formula("RPM + Boost", &channels);
        assert!(result.is_ok());
    }

    #[test]
    fn test_validate_missing_channel() {
        let channels = vec!["RPM".to_string()];
        let result = validate_formula("RPM + MissingChannel", &channels);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Unknown channels"));
    }

    #[test]
    fn test_validate_empty_formula() {
        let channels = vec!["RPM".to_string()];
        let result = validate_formula("", &channels);
        assert!(result.is_err());
    }

    #[test]
    fn test_validate_stats_formula() {
        let channels = vec!["RPM".to_string()];
        let result = validate_formula("(RPM - _mean_RPM) / _stdev_RPM", &channels);
        assert!(result.is_ok());
    }

    #[test]
    fn test_extract_skips_scientific_notation_exponents() {
        // "e2" in "1e2" is an exponent, not a channel.
        assert!(extract_channel_references("RPM * 1e2").len() == 1);
        assert!(extract_channel_references("2E10 + 1.5e3").is_empty());
        // ...but a genuine channel named like an exponent is still extracted
        // when it does not directly follow a digit.
        let refs = extract_channel_references("RPM + e2");
        assert!(refs.iter().any(|r| r.name == "e2"));
    }

    #[test]
    fn test_validate_scientific_notation() {
        let channels = vec!["RPM".to_string()];
        assert!(validate_formula("RPM * 1e2", &channels).is_ok());
        assert!(validate_formula("RPM * 1.5E-3 + 2e10", &channels).is_ok());
    }

    #[test]
    fn test_evaluate_missing_binding_errors() {
        let data = store(vec![vec![Value::Float(1.0)]]);
        let times = vec![0.0];
        // Bindings intentionally empty: the referenced channel is unresolved.
        let bindings = HashMap::new();

        let result = evaluate_all_records("RPM * 2", &bindings, &data, &times);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("no binding"));
    }

    #[test]
    fn test_validate_variadic_min_max() {
        let channels = vec!["RPM".to_string(), "Boost".to_string(), "TPS".to_string()];
        assert!(validate_formula("min(RPM, Boost, TPS)", &channels).is_ok());
        assert!(validate_formula("max(RPM, Boost, TPS, 100)", &channels).is_ok());
    }

    #[test]
    fn test_evaluate_simple() {
        let data = store(vec![
            vec![Value::Float(1000.0), Value::Float(10.0)],
            vec![Value::Float(2000.0), Value::Float(20.0)],
            vec![Value::Float(3000.0), Value::Float(30.0)],
        ]);
        let times = vec![0.0, 0.1, 0.2];
        let mut bindings = HashMap::new();
        bindings.insert("RPM".to_string(), 0);
        bindings.insert("Boost".to_string(), 1);

        let result = evaluate_all_records("RPM + Boost", &bindings, &data, &times).unwrap();
        assert_eq!(result.len(), 3);
        assert_eq!(result[0], 1010.0);
        assert_eq!(result[1], 2020.0);
        assert_eq!(result[2], 3030.0);
    }

    #[test]
    fn test_evaluate_with_index_offset() {
        let data = store(vec![
            vec![Value::Float(1000.0)],
            vec![Value::Float(2000.0)],
            vec![Value::Float(3000.0)],
        ]);
        let times = vec![0.0, 0.1, 0.2];
        let mut bindings = HashMap::new();
        bindings.insert("RPM".to_string(), 0);

        // RPM - RPM[-1] should give the change from previous sample
        let result = evaluate_all_records("RPM - RPM[-1]", &bindings, &data, &times).unwrap();
        assert_eq!(result.len(), 3);
        // First record: 1000 - 1000 (clamped to 0) = 0
        assert_eq!(result[0], 0.0);
        // Second record: 2000 - 1000 = 1000
        assert_eq!(result[1], 1000.0);
        // Third record: 3000 - 2000 = 1000
        assert_eq!(result[2], 1000.0);
    }

    #[test]
    fn test_evaluate_with_stats() {
        let data = store(vec![
            vec![Value::Float(1.0)],
            vec![Value::Float(2.0)],
            vec![Value::Float(3.0)],
        ]);
        let times = vec![0.0, 0.1, 0.2];
        let mut bindings = HashMap::new();
        bindings.insert("RPM".to_string(), 0);

        let channels = vec!["RPM".to_string()];
        let statistics = compute_all_channel_statistics(&channels, &data);

        let result = evaluate_all_records_with_stats(
            "RPM - _mean_RPM",
            &bindings,
            &data,
            &times,
            Some(&statistics),
        )
        .unwrap();
        assert_eq!(result.len(), 3);
        assert!((result[0] - (-1.0)).abs() < 1e-12);
        assert!((result[1] - 0.0).abs() < 1e-12);
        assert!((result[2] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn test_evaluate_stats_formula_without_statistics_errors() {
        let data = store(vec![vec![Value::Float(1.0)]]);
        let times = vec![0.0];
        let mut bindings = HashMap::new();
        bindings.insert("RPM".to_string(), 0);

        // Statistical variables require statistics to be provided; previously
        // (with meval) this silently produced all zeros.
        let result = evaluate_all_records("RPM - _mean_RPM", &bindings, &data, &times);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("_mean_RPM"));
    }

    #[test]
    fn test_find_record_at_time() {
        let times = vec![0.0, 0.1, 0.2, 0.3, 0.4];

        assert_eq!(find_record_at_time(&times, 0.0), 0);
        assert_eq!(find_record_at_time(&times, 0.1), 1);
        assert_eq!(find_record_at_time(&times, 0.15), 1); // Closer to 0.1
        assert_eq!(find_record_at_time(&times, 0.16), 2); // Closer to 0.2
        assert_eq!(find_record_at_time(&times, -1.0), 0); // Clamped
        assert_eq!(find_record_at_time(&times, 10.0), 4); // Clamped
    }
}

#[cfg(test)]
mod window_function_tests {
    use super::*;
    use crate::parsers::generic::Generic;
    use crate::parsers::types::Parseable;

    /// A 20 Hz log: `speed` rises by 2 m/s every second from 10 m/s, written in `unit`.
    fn accelerating(unit: &str, per_mps: f64) -> Log {
        let header = if unit.is_empty() {
            "Speed".to_string()
        } else {
            format!("Speed ({unit})")
        };
        let mut csv = format!("Time (s),{header},rate,RPM\n");
        for i in 0..200 {
            let t = i as f64 / 20.0;
            let mps = 10.0 + 2.0 * t;
            csv.push_str(&format!("{t:.3},{:.9},{i},3000\n", mps * per_mps));
        }
        Generic.parse(&csv).unwrap()
    }

    fn eval(formula: &str, log: &Log) -> Result<Vec<f64>, String> {
        validate_for_log(formula, log)?;
        let refs = extract_channel_references(formula);
        let bindings = build_channel_bindings(&refs, &channel_names(log))?;
        evaluate_for_log(formula, &bindings, log)
    }

    #[test]
    fn power_is_the_same_whatever_unit_the_log_uses() {
        for (unit, per_mps) in [
            ("km/h", 3.6),
            ("mph", 1.0 / 0.44704),
            ("m/s", 1.0),
            ("kph", 3.6),
        ] {
            let log = accelerating(unit, per_mps);
            for speed in ["Speed", "smooth(Speed, 0.2)"] {
                let accel = eval(&format!("accel_hp({speed}, 700, 0.5)"), &log).unwrap();
                let aero = eval(&format!("aero_hp({speed}, 0.5, 1.4)"), &log).unwrap();
                let roll = eval(&format!("roll_hp({speed}, 700, 0.015)"), &log).unwrap();
                // Record 100: t = 5 s, v = 20 m/s, a = 2 m/s².
                let near = |got: f64, watts: f64| {
                    let want = watts / 745.7;
                    assert!((got - want).abs() < want * 1e-3, "{unit}: {got} vs {want}");
                };
                near(accel[100], 700.0 * 2.0 * 20.0);
                near(aero[100], 0.5 * 1.225 * 0.5 * 1.4 * 8000.0);
                near(roll[100], 0.015 * 700.0 * 9.80665 * 20.0);
            }
        }
    }

    #[test]
    fn a_speed_with_no_unit_is_refused_and_an_expression_is_kmh() {
        let log = accelerating("", 3.6);
        assert!(
            eval("accel_hp(Speed, 700, 0.5)", &log)
                .unwrap_err()
                .contains("no unit")
        );
        let hp = eval("accel_hp(Speed * 1, 700, 0.5)", &log).unwrap();
        assert!((hp[100] - 28_000.0 / 745.7).abs() < 0.05);
        let log = accelerating("rpm", 1.0);
        assert!(
            eval("roll_hp(Speed, 700, 0.015)", &log)
                .unwrap_err()
                .contains("not a speed")
        );
        // rate and smooth take any unit.
        assert!((eval("rate(Speed, 0.5)", &log).unwrap()[100] - 2.0).abs() < 1e-6);
    }

    #[test]
    fn math_on_a_speed_that_is_not_kmh_is_never_guessed() {
        let log = accelerating("mph", 1.0 / 0.44704);
        let want = eval("roll_hp(Speed, 700, 0.015)", &log).unwrap()[100];
        let got = |f: &str| eval(f, &log).map(|v| v[100]);
        // Math that keeps the unit: still mph
        for speed in [
            "abs(Speed)",
            "max(Speed, 0)",
            "if(RPM > 0, Speed, 0)",
            "smooth(max(Speed, 0), 0.2)",
            // Converted by hand, either way
            "Speed * 1.609344",
            "Speed / 0.621371",
            "(Speed + Speed) / 2 * 1.609",
        ] {
            let hp = got(&format!("roll_hp({speed}, 700, 0.015)")).unwrap();
            assert!((hp / want - 1.0).abs() < 1e-3, "{speed}: {hp} vs {want}");
        }
        // Math that may change it: refused, with the factor to use
        for speed in [
            "(Speed + Speed) / 2",
            "Speed * 2",
            "smooth(Speed, 1) * 2",
            // The factor, but the wrong way round
            "Speed / 1.609344",
            "Speed * 0.621371",
        ] {
            let e = got(&format!("roll_hp({speed}, 700, 0.015)")).unwrap_err();
            assert!(e.contains("1.609344"), "{speed}: {e}");
        }
        let mean = got("roll_hp(_mean_Speed, 700, 0.015)").unwrap();
        assert!((mean / want - 1.0).abs() < 0.01, "{mean} vs {want}");
        // A km/h log takes any math
        let log = accelerating("km/h", 3.6);
        assert!(eval("roll_hp((Speed + Speed) / 2, 700, 0.015)", &log).is_ok());
    }

    #[test]
    fn pounds_convert_to_kilograms() {
        let log = accelerating("km/h", 3.6);
        let kg = eval("accel_hp(Speed, 453.59237, 0.5)", &log).unwrap();
        let lb = eval("accel_hp(Speed, lb(1000), 0.5)", &log).unwrap();
        assert!((kg[50] - lb[50]).abs() < 1e-9);
    }

    #[test]
    fn a_channel_named_like_a_function_still_works() {
        let log = accelerating("km/h", 3.6);
        assert_eq!(eval("rate + 1", &log).unwrap()[10], 11.0);
        assert_eq!(eval("\"rate\" + 1", &log).unwrap()[10], 11.0);
        assert_eq!(eval("rate[-1]", &log).unwrap()[10], 9.0);
        // The channel inside the function of the same name: 20 counts a second.
        assert!((eval("rate (rate, 0.5)", &log).unwrap()[100] - 20.0).abs() < 1e-6);
        assert!(
            eval("Rate(RPM, 1)", &log)
                .unwrap_err()
                .contains("unknown function 'Rate'")
        );
    }

    #[test]
    fn calls_nest_and_mix_with_the_rest_of_a_formula() {
        let log = accelerating("m/s", 1.0);
        let v = eval(
            "if(rate(smooth(Speed * 2, 0.3), 0.5) > 3, 1, 0) + max(smooth(RPM, 1), 5) / 3000",
            &log,
        )
        .unwrap();
        assert!((v[100] - 2.0).abs() < 1e-9);
        // A window over a value that is 1/0 at one record leaves that record out.
        let v = eval("smooth(1 / (rate - 100), 0.2)", &log).unwrap();
        assert!(v[100].abs() < 1e-9, "{}", v[100]);
    }

    #[test]
    fn bad_windows_are_errors() {
        let log = accelerating("m/s", 1.0);
        for f in [
            "smooth(RPM, Speed)",
            "smooth(RPM, 0)",
            "smooth(RPM, -1)",
            "smooth(RPM)",
            "rate(RPM, 1, 2)",
            "smooth(RPM, 0.5)[-1]",
            "smooth(RPM, smooth(1, 1))",
        ] {
            assert!(eval(f, &log).is_err(), "{f}");
        }
        assert!(eval("smooth(RPM, 1 / 4)", &log).is_ok());
    }

    #[test]
    fn window_functions_depend_on_time() {
        assert!(formula_depends_on_time("rate(RPM, 0.5)"));
        assert!(formula_depends_on_time("accel_hp(Speed, 700, 0.5)"));
        assert!(formula_depends_on_time("RPM@-0.1s"));
        assert!(!formula_depends_on_time("roll_hp(Speed, 700, 0.015)"));
        assert!(!formula_depends_on_time("rate + RPM[-1]"));
    }
}

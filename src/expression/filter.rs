//! Expression filters (3.6.0): a formula that keeps a record when it is true.
//!
//! A filter is a computed-channel formula read as a condition: a record is kept when the
//! formula's value is non-zero. `evaluate_all_records*` already writes a NaN or infinite result
//! as 0.0, and the engine's NaN rules make a missing reading fail a bare condition, so a record
//! whose condition cannot be decided is dropped. Filters read the log's own channels (computed
//! channels are not visible to a formula), and a time shift at the log edges reads the first or
//! last sample (`TPS@-0.2s` is the first sample for the first 0.2 s), which is harmless here.

use super::{
    build_channel_bindings, compute_all_channel_statistics, evaluate_all_records_with_stats,
    extract_channel_references, formula_uses_statistics, validate_formula,
};
use crate::analysis::tables::channel_map::{ChannelRole, RoleSpec, suggest_mapping};
use crate::parsers::types::Log;

/// A formula filter beside the range filters, ANDed with them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExpressionFilter {
    pub formula: String,
    pub enabled: bool,
}

impl ExpressionFilter {
    pub fn new(formula: impl Into<String>) -> Self {
        Self {
            formula: formula.into(),
            enabled: true,
        }
    }

    /// Enabled and not blank.
    pub fn is_active(&self) -> bool {
        self.enabled && !self.formula.trim().is_empty()
    }
}

/// Evaluate `formula` over every record of `log`: `true` keeps the record.
///
/// An error names the problem (unknown channel, parse error). The callers decide what an error
/// means: the histogram filters nothing and shows it, the Fuel Correction run refuses to start.
pub fn evaluate_filter(formula: &str, log: &Log) -> Result<Vec<bool>, String> {
    let names: Vec<String> = log.channels.iter().map(|c| c.name()).collect();
    validate_formula(formula, &names)?;
    let refs = extract_channel_references(formula);
    let bindings = build_channel_bindings(&refs, &names)?;
    let statistics = formula_uses_statistics(formula)
        .then(|| compute_all_channel_statistics(&names, &log.columns));
    let values = evaluate_all_records_with_stats(
        formula,
        &bindings,
        &log.columns,
        &log.times,
        statistics.as_ref(),
    )?;
    if values.len() != log.times.len() {
        return Err(format!(
            "the filter gives {} values for {} records",
            values.len(),
            log.times.len()
        ));
    }
    Ok(values.into_iter().map(|v| v != 0.0).collect())
}

/// A preset the UI offers when its channels are in the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterPreset {
    /// Locale key under `filter.` for the button label.
    pub key: &'static str,
    pub formula: String,
}

/// A channel reference for a formula: bare when it is a plain identifier that is not a function
/// or constant name (a channel called `e` or `max` must be quoted), else quoted. `None` for a
/// name with a `"`, which no formula can reference.
pub fn channel_ref(name: &str) -> Option<String> {
    if name.contains('"') {
        return None;
    }
    let mut chars = name.chars();
    let plain = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain && !super::is_reserved_name(name) {
        Some(name.to_string())
    } else {
        Some(format!("\"{name}\""))
    }
}

/// A coolant threshold of `celsius` written in the channel's own unit.
fn coolant_threshold(unit: &str, celsius: f64) -> f64 {
    match unit.trim().trim_start_matches('°').to_lowercase().as_str() {
        "k" | "kelvin" => celsius + 273.15,
        "f" | "fahrenheit" | "degf" => celsius * 1.8 + 32.0,
        _ => celsius,
    }
}

/// Presets for `log`, in display order. A preset appears only when its channel resolves: the
/// throttle, fuel-cut and coolant channels through the table generators' auto-suggestion, and
/// Haltech's `O2 Control State` by name. That channel is a bitmask of the reasons closed loop is
/// inhibited, so 0 is closed loop active (checked on the 224k-row multi-log: the STFT is
/// non-zero in 99 % of the samples at state 0 and exactly 0 at every other state).
pub fn presets(log: &Log) -> Vec<FilterPreset> {
    let specs = [
        RoleSpec::optional(ChannelRole::Tps),
        RoleSpec::optional(ChannelRole::FuelCut),
        RoleSpec::optional(ChannelRole::CoolantTemp),
    ];
    let mapping = suggest_mapping(log, &specs, None).mapping;
    let mut out = Vec::new();
    if let Some(r) = mapping.get(ChannelRole::Tps).and_then(channel_ref) {
        out.push(FilterPreset {
            key: "preset_steady_throttle",
            formula: format!("abs({r} - {r}@-0.2s) < 2"),
        });
    }
    if let Some(r) = mapping.get(ChannelRole::FuelCut).and_then(channel_ref) {
        out.push(FilterPreset {
            key: "preset_no_fuel_cut",
            formula: format!("{r} == 0"),
        });
    }
    if let Some(clt) = mapping.get(ChannelRole::CoolantTemp)
        && let Some(r) = channel_ref(clt)
    {
        let unit = log
            .channels
            .iter()
            .find(|c| c.name() == clt)
            .map(|c| c.unit().to_string())
            .unwrap_or_default();
        let t = coolant_threshold(&unit, 70.0);
        out.push(FilterPreset {
            key: "preset_engine_warm",
            formula: format!("{r} > {}", format_number(t)),
        });
    }
    if let Some(r) = log
        .channels
        .iter()
        .map(|c| c.name())
        .find(|n| n.eq_ignore_ascii_case("O2 Control State"))
        .and_then(|n| channel_ref(&n))
    {
        out.push(FilterPreset {
            key: "preset_closed_loop",
            formula: format!("{r} == 0"),
        });
        out.push(FilterPreset {
            key: "preset_open_loop",
            formula: format!("{r} != 0"),
        });
    }
    out
}

/// A number with no trailing zeros (`343.15`, `70`).
fn format_number(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tables::synthetic::SyntheticLog;

    #[test]
    fn keeps_records_where_the_formula_is_true() {
        let mut s = SyntheticLog::new(10.0, 1.0);
        let rpm: Vec<f64> = (0..10).map(|i| f64::from(i) * 1000.0).collect();
        s.add("RPM", rpm);
        let keep = evaluate_filter("RPM >= 3000 && RPM < 6000", &s.log).unwrap();
        let kept: Vec<usize> = (0..keep.len()).filter(|&i| keep[i]).collect();
        assert_eq!(kept, [3, 4, 5]);
    }

    #[test]
    fn invalid_formulas_are_errors() {
        let mut s = SyntheticLog::new(10.0, 1.0);
        s.add("RPM", vec![0.0; 10]);
        assert!(
            evaluate_filter("Boost > 1", &s.log)
                .unwrap_err()
                .contains("Boost")
        );
        assert!(evaluate_filter("RPM > ", &s.log).is_err());
        assert!(evaluate_filter("RPM < 1 < 2", &s.log).is_err());
    }

    #[test]
    fn nan_drops_the_record_either_way() {
        let mut s = SyntheticLog::new(10.0, 0.3);
        s.add("X", vec![f64::NAN, 1.0, 0.0]);
        assert_eq!(evaluate_filter("X", &s.log).unwrap(), [false, true, false]);
        assert_eq!(evaluate_filter("!X", &s.log).unwrap(), [false, false, true]);
    }

    #[test]
    fn channel_refs_quote_names_with_spaces() {
        assert_eq!(channel_ref("RPM").unwrap(), "RPM");
        assert_eq!(
            channel_ref("Throttle Position").unwrap(),
            "\"Throttle Position\""
        );
        assert_eq!(channel_ref("2Step").unwrap(), "\"2Step\"");
        // Reserved names read the constant or function unless quoted.
        assert_eq!(channel_ref("e").unwrap(), "\"e\"");
        assert_eq!(channel_ref("MAX").unwrap(), "\"MAX\"");
        assert_eq!(channel_ref("say \"hi\""), None);
    }

    #[test]
    fn coolant_preset_uses_the_channel_unit() {
        assert_eq!(format_number(coolant_threshold("K", 70.0)), "343.15");
        assert_eq!(format_number(coolant_threshold("°F", 70.0)), "158");
        assert_eq!(format_number(coolant_threshold("°C", 70.0)), "70");
    }
}

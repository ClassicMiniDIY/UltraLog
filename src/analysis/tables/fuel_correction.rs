//! Fuel Correction table (3.6.0): the fuel change per cell that would have put measured lambda
//! on target, taken from steady-state samples only.
//!
//! Design: `docs/plans/2026-12-12-fuel-correction.md`, section 4. In short:
//!
//! - **Per sample** at time `t`, with `d` the lambda transport delay:
//!   `correction = (λm(t + d) / λt(t)) × trim(t)`, where `trim` is the short-term × long-term
//!   trim multiplier the ECU applied. Lean (λm > λt) gives > 1: more fuel. It is exact for tables
//!   whose delivered fuel is proportional to the table value (VE, effective pulse width).
//! - **Gates** reject transients, cuts, enrichments and bad lambda per sample; the run report
//!   counts every rejection by reason, so the user can see what to fix.
//! - **Visits, not samples.** A continuous stay of kept samples in one cell, at least
//!   `min_visit_s` and 3 lambda updates long, is one [`TableEvent`]. The cell value is the median
//!   of visit medians, so one long cruise is one vote.
//! - **Confidence** comes from visits, total dwell and the absolute MAD of the correction
//!   ([`absolute_rule`]), the same tier for every measure.
//! - **Trim** scale (multiplier, percent, percent of base) is detected from the unit and the data
//!   range, never from the median alone; an ambiguous trim is not folded. The sign is the one
//!   that gives the lower within-cell spread.
//! - **Lean-out protection** ([`cell_flags`], [`corrected_value`]): a large correction, fuel
//!   removed at a rich target, high injector duty or low fuel pressure leaves the cell at its
//!   original value in the corrected table. Values are shown, never clamped.

use std::collections::HashMap;

use super::binning::{AbsoluteRule, CellStats, Confidence};
use super::channel_map::{ChannelMapping, ChannelRole, LoadKind, RoleSpec};
use super::events::mask_invalid;
use super::paste::{AxisUnitMap, PastedGrid};
use super::stats::{effective_update_interval, mad, median, median_interval, percentile};
use super::{
    AxisSpec, GeneratorContext, MeasureSpec, RejectReason, RunReport, TableAccumulator,
    TableAnalyzer, TableEvent, TableParam, TableParamKind, mapped_column, param_f64,
    required_column,
};
use crate::analysis::afr::{FuelMixtureUnit, STOICH_AFR_GASOLINE, detect_fuel_mixture_unit};
use crate::analysis::{AnalysisError, AnalyzerConfig};
use crate::parsers::types::Log;

pub const ID: &str = "fuel_correction";

/// Measure indices into [`TableEvent::values`].
pub mod measure {
    pub const CORRECTION: usize = 0;
    pub const LAMBDA_ERROR: usize = 1;
    pub const MEASURED: usize = 2;
    pub const TARGET: usize = 3;
    pub const TRIM: usize = 4;
    pub const DWELL: usize = 5;
    pub const DELAY: usize = 6;
    pub const DUTY: usize = 7;
    pub const FUEL_PRESSURE_DEFICIT: usize = 8;
}

/// Lambda outside this band is not a usable wideband reading.
const LAMBDA_VALID: (f64, f64) = (0.6, 1.35);
/// Window for the computed rates.
const RATE_WINDOW_S: f64 = 0.1;
/// Lambda that has not changed for this long is a flat (not ready) sensor.
const FLAT_SENSOR_S: f64 = 2.0;
/// Below this RPM the engine is not running.
const RUNNING_RPM: f64 = 300.0;
/// Smallest trim multiplier used, after the sign.
const MIN_TRIM_MULT: f64 = 0.1;
/// Samples needed before the trim sign is read from the data.
const MIN_SIGN_SAMPLES: usize = 200;
/// |r| between trim and lambda error that decides the sign.
const MIN_SIGN_CORRELATION: f64 = 0.1;
/// Relative difference in within-cell spread that decides the sign when the correlation does not.
const MIN_SPREAD_MARGIN: f64 = 0.2;
/// Standard atmosphere, for gauge MAP.
const ATMOSPHERE_KPA: f64 = 101.325;

/// Lean-out protection thresholds (design 4.8).
pub const FLAG_MAX_CORRECTION_PCT: f64 = 15.0;
pub const FLAG_RICH_TARGET: f64 = 0.90;
pub const FLAG_MAX_DUTY_PCT: f64 = 85.0;
pub const FLAG_MAX_FUEL_PRESSURE_DEFICIT_PCT: f64 = 5.0;

/// The confidence rule of design 4.8.
pub fn absolute_rule() -> AbsoluteRule {
    AbsoluteRule {
        primary_measure: measure::CORRECTION,
        dwell_measure: Some(measure::DWELL),
        min_count: 3,
        min_dwell_s: 2.0,
        low_mad: 3.0,
        good_count: 6,
        good_dwell_s: 5.0,
        high_mad: 1.5,
    }
}

/// Channel names this tool prefers over the shared suggestion (design 4.2). Haltech logs both a
/// `Transient Throttle Load Derivative` (which the shared hints pick for ECU AE, and which is a
/// rate, not the enrichment) and the enrichment itself.
const PREFERRED_AE: &[&str] = &["transient throttle fuel peak synchronous output"];

/// Apply this tool's own channel preferences to a suggested mapping. Call it on a fresh
/// suggestion only, so a channel the user chose is kept.
pub fn prefer_channels(log: &Log, mapping: &mut ChannelMapping) {
    if let Some(c) = log
        .channels
        .iter()
        .find(|c| PREFERRED_AE.contains(&c.name().to_lowercase().as_str()))
    {
        mapping.set(ChannelRole::AeActive, Some(c.name()));
    }
}

/// How a trim channel encodes its correction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrimScale {
    /// 1.00 = no change (0.6..1.5).
    Multiplier,
    /// 0 = no change, ±percent.
    Percent,
    /// 100 = no change (Speeduino `Gego`, 60..150).
    PercentOfBase,
}

impl TrimScale {
    pub fn label(self) -> &'static str {
        match self {
            Self::Multiplier => "multiplier",
            Self::Percent => "percent",
            Self::PercentOfBase => "percent of base",
        }
    }

    /// The fractional change a reading stands for (+0.05 = 5 % more fuel, before the sign).
    pub fn delta(self, v: f64) -> f64 {
        match self {
            Self::Multiplier => v - 1.0,
            Self::Percent => v / 100.0,
            Self::PercentOfBase => v / 100.0 - 1.0,
        }
    }
}

/// Detect a trim channel's scale from its unit and the p1-p99 range of its data. `Err` with the
/// reason when the evidence does not decide it: folding a trim on a guess could apply +5 % as ×5.
pub fn detect_trim_scale(unit: &str, values: &[f64]) -> Result<TrimScale, String> {
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let (Some(p1), Some(p99), Some(med)) = (
        percentile(&finite, 1.0),
        percentile(&finite, 99.0),
        median(&finite),
    ) else {
        return Err("the trim channel has no readings".to_string());
    };
    let unit = unit.trim().to_lowercase();
    let percent_unit = unit == "%" || unit.contains("percent");
    if p1 == 0.0 && p99 == 0.0 {
        // Never moved: any scale gives no change.
        return Ok(TrimScale::Percent);
    }
    if (60.0..=150.0).contains(&p1) && (60.0..=150.0).contains(&p99) && med > 50.0 {
        return Ok(TrimScale::PercentOfBase);
    }
    if percent_unit && p1 >= -100.0 && p99 <= 100.0 {
        return Ok(TrimScale::Percent);
    }
    if p1 >= 0.6 && p99 <= 1.5 && (0.8..=1.2).contains(&med) {
        return Ok(TrimScale::Multiplier);
    }
    if (p1 < 0.0 || p99 > 1.5) && p1 >= -50.0 && p99 <= 50.0 {
        return Ok(TrimScale::Percent);
    }
    Err(format!(
        "the trim channel's range ({p1:.2} to {p99:.2}) does not say whether it is a multiplier \
         or a percentage; set the trim scale by hand"
    ))
}

/// Per-cell lean-out flags (design 4.8).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellFlags {
    /// |correction| above [`FLAG_MAX_CORRECTION_PCT`].
    pub large: bool,
    /// Removes fuel where the target is richer than [`FLAG_RICH_TARGET`].
    pub leans_rich_target: bool,
    /// Injector duty above [`FLAG_MAX_DUTY_PCT`] in a visit.
    pub high_duty: bool,
    /// Fuel pressure more than [`FLAG_MAX_FUEL_PRESSURE_DEFICIT_PCT`] below expected in a visit.
    pub low_fuel_pressure: bool,
}

impl CellFlags {
    pub fn any(&self) -> bool {
        self.large || self.leans_rich_target || self.high_duty || self.low_fuel_pressure
    }

    /// Short reasons, for the inspector and tooltips.
    pub fn reasons(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.large {
            out.push("correction above 15 %: check wideband, injector data, fuel pressure");
        }
        if self.leans_rich_target {
            out.push("removes fuel at a rich target (below 0.90 λ)");
        }
        if self.high_duty {
            out.push("injector duty above 85 %: more table value cannot add fuel");
        }
        if self.low_fuel_pressure {
            out.push("fuel pressure more than 5 % below expected");
        }
        out
    }
}

/// The lean-out flags of one cell, from its correction median and its accepted visits.
pub fn cell_flags(correction_median: f64, visits: &[&TableEvent]) -> CellFlags {
    let max_of = |m: usize| {
        visits
            .iter()
            .map(|e| e.value(m))
            .filter(|v| v.is_finite())
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let min_target = visits
        .iter()
        .map(|e| e.value(measure::TARGET))
        .filter(|v| v.is_finite())
        .fold(f64::INFINITY, f64::min);
    CellFlags {
        large: correction_median.abs() > FLAG_MAX_CORRECTION_PCT,
        leans_rich_target: correction_median < 0.0 && min_target < FLAG_RICH_TARGET,
        high_duty: max_of(measure::DUTY) > FLAG_MAX_DUTY_PCT,
        low_fuel_pressure: max_of(measure::FUEL_PRESSURE_DEFICIT)
            > FLAG_MAX_FUEL_PRESSURE_DEFICIT_PCT,
    }
}

/// How the correction is applied to a pasted table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApplyOptions {
    /// 1.0 applies the whole correction.
    pub fraction: f64,
    /// Copy flagged cells too (off by default).
    pub include_flagged: bool,
}

impl Default for ApplyOptions {
    fn default() -> Self {
        Self {
            fraction: 1.0,
            include_flagged: false,
        }
    }
}

/// The corrected table value for one cell: `original × (1 + fraction × correction)` for a Medium
/// or High cell without flags, else the original. Empty and Low cells always keep the original.
pub fn corrected_value(
    original: f64,
    correction: Option<&CellStats>,
    flags: CellFlags,
    opts: ApplyOptions,
) -> f64 {
    match correction {
        Some(c)
            if matches!(c.confidence, Confidence::Medium | Confidence::High)
                && c.median.is_finite()
                && (opts.include_flagged || !flags.any()) =>
        {
            original * (1.0 + opts.fraction * c.median / 100.0)
        }
        _ => original,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FuelCorrectionGenerator {
    /// Delay when no session Lambda Delay cell covers the sample: `k / rpm`, clamped.
    pub delay_k_ms_rpm: f64,
    pub delay_min_ms: f64,
    pub delay_max_ms: f64,
    /// Seconds after the engine starts before samples count (sensor and engine warm-up).
    pub warmup_s: f64,
    /// Throttle rate limit (%/s).
    pub max_tps_rate: f64,
    /// MAP rate limit, as a fraction of absolute MAP per second.
    pub max_map_rate_frac: f64,
    /// Target lambda rate limit (λ/s).
    pub max_target_rate: f64,
    /// RPM drop within 0.2 s that marks a gear shift.
    pub shift_drop_rpm: f64,
    /// RPM rise rate (rpm/s) that marks a shift or wheelspin.
    pub max_rpm_rise_rate: f64,
    /// Hold-off after a rate or shift gate fails (s).
    pub settle_s: f64,
    /// Hold-off after fuel cut (s).
    pub fuel_cut_hold_s: f64,
    /// Hold-off after a limiter / launch cut (s).
    pub cut_hold_s: f64,
    /// Hold-off after ECU accel enrichment (s).
    pub ae_hold_s: f64,
    /// Minimum coolant temperature (°C).
    pub min_coolant_temp: f64,
    /// Pulse width below this fraction of its running median is the non-linear region.
    pub low_pw_frac: f64,
    /// Shortest visit (s).
    pub min_visit_s: f64,
    /// Wideband display stoich, to convert AFR to lambda.
    pub display_stoich: f64,
    /// Trim scale: Auto, Multiplier, Percent, Percent of base, Ignore.
    pub trim_scale: String,
    /// Trim sign: Auto, Positive = more fuel, Negative = more fuel.
    pub trim_sign: String,
}

pub const TRIM_SCALE_CHOICES: &[&str] =
    &["Auto", "Multiplier", "Percent", "Percent of base", "Ignore"];
pub const TRIM_SIGN_CHOICES: &[&str] = &["Auto", "Positive adds fuel", "Negative adds fuel"];

impl Default for FuelCorrectionGenerator {
    fn default() -> Self {
        Self {
            delay_k_ms_rpm: 750_000.0,
            delay_min_ms: 80.0,
            delay_max_ms: 600.0,
            warmup_s: 20.0,
            max_tps_rate: 15.0,
            max_map_rate_frac: 0.30,
            max_target_rate: 0.1,
            shift_drop_rpm: 300.0,
            max_rpm_rise_rate: 3000.0,
            settle_s: 0.3,
            fuel_cut_hold_s: 1.0,
            cut_hold_s: 0.5,
            ae_hold_s: 0.3,
            min_coolant_temp: 70.0,
            low_pw_frac: 0.15,
            min_visit_s: 0.3,
            display_stoich: STOICH_AFR_GASOLINE,
            trim_scale: "Auto".to_string(),
            trim_sign: "Auto".to_string(),
        }
    }
}

/// Rate of change over `window_s` (units per second), `NaN` where either end is missing.
fn rate(times: &[f64], values: &[f64], window_s: f64) -> Vec<f64> {
    let mut out = Vec::with_capacity(values.len());
    let mut j = 0usize;
    for i in 0..values.len() {
        while j < i && times[i] - times[j] > window_s {
            j += 1;
        }
        let k = if j == i { i.saturating_sub(1) } else { j };
        let dt = times[i] - times[k];
        out.push(if dt > 0.0 {
            (values[i] - values[k]) / dt
        } else {
            0.0
        });
    }
    out
}

/// Value `window_s` before each sample (`NaN` before the log starts).
fn lagged(times: &[f64], values: &[f64], window_s: f64) -> Vec<f64> {
    let mut out = Vec::with_capacity(values.len());
    let mut j = 0usize;
    for i in 0..values.len() {
        while j < i && times[j + 1] <= times[i] - window_s {
            j += 1;
        }
        out.push(if times[i] - times[j] >= window_s * 0.999 {
            values[j]
        } else {
            f64::NAN
        });
    }
    out
}

/// A temperature in °C from a channel in `unit` (K, °F, else °C).
pub(crate) fn to_celsius(unit: &str, v: f64) -> f64 {
    let u = unit.trim().trim_start_matches('°').to_lowercase();
    match u.as_str() {
        "k" | "kelvin" => v - 273.15,
        "f" | "fahrenheit" | "degf" => (v - 32.0) / 1.8,
        _ => v,
    }
}

/// Pearson correlation of `(x, y)` pairs, 0 when either does not vary.
fn pearson(pairs: &[(f64, f64)]) -> f64 {
    let n = pairs.len() as f64;
    let (mx, my) = pairs
        .iter()
        .fold((0.0, 0.0), |(a, b), (x, y)| (a + x / n, b + y / n));
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (x, y) in pairs {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx).powi(2);
        syy += (y - my).powi(2);
    }
    if sxx <= 0.0 || syy <= 0.0 {
        0.0
    } else {
        sxy / (sxx * syy).sqrt()
    }
}

/// A mixture channel converted to lambda, with its detected unit.
pub(crate) fn to_lambda(raw: &[f64], stoich: f64) -> (Vec<f64>, FuelMixtureUnit) {
    let masked = mask_invalid(raw, None);
    let finite: Vec<f64> = masked.iter().copied().filter(|v| v.is_finite()).collect();
    let unit = detect_fuel_mixture_unit(&finite);
    let out = masked
        .iter()
        .map(|&v| match unit {
            FuelMixtureUnit::Lambda => v,
            FuelMixtureUnit::Afr => v / stoich,
        })
        .collect();
    (out, unit)
}

/// One standard atmosphere in a pressure unit as a log writes it: psi, bar, else kPa.
pub fn atmosphere_in(unit: &str) -> f64 {
    let unit = unit.to_lowercase();
    if unit.contains("psi") {
        14.696
    } else if unit == "bar" {
        1.013_25
    } else {
        ATMOSPHERE_KPA
    }
}

/// Whether a manifold pressure column reads gauge (Haltech) and not absolute: its 5th
/// percentile is more than 5 % of an atmosphere below zero.
pub fn reads_gauge(map: &[f64], unit: &str) -> bool {
    percentile(map, 5.0).is_some_and(|p5| p5 < -0.05 * atmosphere_in(unit))
}

pub(crate) fn channel_unit(log: &Log, mapping: &ChannelMapping, role: ChannelRole) -> String {
    mapping
        .get(role)
        .and_then(|name| log.channels.iter().find(|c| c.name() == name))
        .map(|c| c.unit().to_string())
        .unwrap_or_default()
}

/// One sample that passed every gate.
struct Kept {
    i: usize,
    col: usize,
    row: usize,
    lambda: f64,
    /// Index of the lambda reading used (`t + delay`).
    lambda_idx: usize,
    target: f64,
    /// Trim deltas before the sign: short-term + long-term product terms.
    trim: (f64, f64),
    delay_ms: f64,
    duty: f64,
    fp_deficit_pct: f64,
}

impl Kept {
    /// Each trim's multiplier, clamped to at least 0.1 after the sign: a +100 % trim read as
    /// "negative adds fuel" would otherwise zero the correction (or flip its sign).
    fn trim_mult(&self, sign: f64) -> f64 {
        (1.0 + sign * self.trim.0).max(MIN_TRIM_MULT)
            * (1.0 + sign * self.trim.1).max(MIN_TRIM_MULT)
    }

    fn correction(&self, sign: f64) -> f64 {
        self.lambda / self.target * self.trim_mult(sign)
    }
}

impl FuelCorrectionGenerator {
    fn trim_override(&self) -> Option<Option<TrimScale>> {
        match self.trim_scale.as_str() {
            "Multiplier" => Some(Some(TrimScale::Multiplier)),
            "Percent" => Some(Some(TrimScale::Percent)),
            "Percent of base" => Some(Some(TrimScale::PercentOfBase)),
            "Ignore" => Some(None),
            _ => None,
        }
    }

    /// A trim role's per-sample delta (before the sign), or zeros when unmapped / not folded.
    fn trim_deltas(
        &self,
        log: &Log,
        mapping: &ChannelMapping,
        role: ChannelRole,
        warnings: &mut Vec<String>,
    ) -> Result<Option<Vec<f64>>, AnalysisError> {
        let Some(raw) = mapped_column(log, mapping, role)? else {
            return Ok(None);
        };
        // rusEFI's `Fuel: Total correction` multiplies in the CLT, IAT and other corrections,
        // which stay applied after the table changes: folding it would move the table by them.
        if let Some(name) = mapping.get(role)
            && name.to_lowercase().contains("total")
        {
            warnings.push(format!(
                "{} not folded in: '{name}' is a total correction (it includes temperature and \
                 other corrections). Map the closed-loop trim alone",
                role.label()
            ));
            return Ok(None);
        }
        let raw = mask_invalid(&raw, None);
        let scale = match self.trim_override() {
            Some(Some(s)) => s,
            Some(None) => {
                warnings.push(format!(
                    "{} not folded in (trim scale: Ignore)",
                    role.label()
                ));
                return Ok(None);
            }
            None => match detect_trim_scale(&channel_unit(log, mapping, role), &raw) {
                Ok(s) => s,
                Err(e) => {
                    warnings.push(format!("{} not folded in: {e}", role.label()));
                    return Ok(None);
                }
            },
        };
        warnings.push(format!("{} read as a {}", role.label(), scale.label()));
        Ok(Some(
            raw.iter()
                .map(|&v| if v.is_finite() { scale.delta(v) } else { 0.0 })
                .collect(),
        ))
    }
}

impl TableAnalyzer for FuelCorrectionGenerator {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Fuel Correction Table"
    }

    fn description(&self) -> &'static str {
        "Suggests the fuel change per cell that would have put measured lambda on target, from \
         steady-state samples only, with the ECU's own trims folded in."
    }

    fn roles(&self) -> Vec<RoleSpec> {
        vec![
            RoleSpec::required(ChannelRole::Rpm),
            RoleSpec::optional(ChannelRole::Map),
            RoleSpec::optional(ChannelRole::Tps),
            RoleSpec::required(ChannelRole::Lambda),
            RoleSpec::optional(ChannelRole::LambdaTarget),
            RoleSpec::optional(ChannelRole::ClosedLoopState),
            RoleSpec::optional(ChannelRole::LongTermTrim),
            RoleSpec::optional(ChannelRole::TpsRate),
            RoleSpec::optional(ChannelRole::FuelCut),
            RoleSpec::optional(ChannelRole::CutActive),
            RoleSpec::optional(ChannelRole::AeActive),
            RoleSpec::optional(ChannelRole::PulseWidth),
            RoleSpec::optional(ChannelRole::InjectorDuty),
            RoleSpec::optional(ChannelRole::FuelPressure),
            RoleSpec::optional(ChannelRole::FuelPressureExpected),
            RoleSpec::optional(ChannelRole::CoolantTemp),
            RoleSpec::optional(ChannelRole::Clutch),
        ]
    }

    fn measures(&self) -> Vec<MeasureSpec> {
        vec![
            MeasureSpec {
                key: "correction_pct",
                label: "Suggested correction",
                unit: "%",
                decimals: 1,
            },
            MeasureSpec {
                key: "lambda_error",
                label: "Lambda error",
                unit: "λ",
                decimals: 3,
            },
            MeasureSpec {
                key: "measured_lambda",
                label: "Measured lambda",
                unit: "λ",
                decimals: 3,
            },
            MeasureSpec {
                key: "target_lambda",
                label: "Target lambda",
                unit: "λ",
                decimals: 3,
            },
            MeasureSpec {
                key: "trim_pct",
                label: "ECU trim",
                unit: "%",
                decimals: 1,
            },
            MeasureSpec {
                key: "dwell_s",
                label: "Dwell",
                unit: "s",
                decimals: 1,
            },
            MeasureSpec {
                key: "delay_used_ms",
                label: "Delay compensation",
                unit: "ms",
                decimals: 0,
            },
            MeasureSpec {
                key: "duty_max_pct",
                label: "Injector duty (max)",
                unit: "%",
                decimals: 0,
            },
            MeasureSpec {
                key: "fuel_pressure_deficit_pct",
                label: "Fuel pressure below expected",
                unit: "%",
                decimals: 1,
            },
        ]
    }

    fn default_axes(&self, log: &Log, mapping: &ChannelMapping) -> (AxisSpec, AxisSpec) {
        let rpm = mapped_column(log, mapping, ChannelRole::Rpm)
            .ok()
            .flatten()
            .map(|v| mask_invalid(&v, Some((0.0, 20_000.0))))
            .unwrap_or_default();
        let fallback_rpm: Vec<f64> = (1..=16).map(|i| i as f64 * 500.0).collect();
        let x = AxisSpec::from_data("RPM", "", &rpm, 500.0, &fallback_rpm);
        let kind = mapping.load_kind;
        let load = mapped_column(log, mapping, kind.role())
            .ok()
            .flatten()
            .map(|v| mask_invalid(&v, None))
            .unwrap_or_default();
        let (step, fallback): (f64, Vec<f64>) = match kind {
            LoadKind::Map => (10.0, (0..=20).map(|i| i as f64 * 10.0).collect()),
            LoadKind::Tps => (10.0, (0..=10).map(|i| i as f64 * 10.0).collect()),
        };
        let y = AxisSpec::from_data(kind.label(), kind.unit(), &load, step, &fallback);
        (x, y)
    }

    fn analyze(
        &self,
        log: &Log,
        log_name: &str,
        mapping: &ChannelMapping,
        axes: &(AxisSpec, AxisSpec),
        ctx: &GeneratorContext<'_>,
    ) -> Result<(Vec<TableEvent>, RunReport), AnalysisError> {
        let started = std::time::Instant::now();
        let times = &log.times;
        let n = times.len();
        if n < 10 {
            return Err(AnalysisError::InsufficientData { needed: 10, got: n });
        }
        let dt = median_interval(times).ok_or_else(|| {
            AnalysisError::ComputationError("log has no usable time axis".to_string())
        })?;
        let mut warnings = Vec::new();
        if let Some(k) = ctx.keep
            && k.len() != n
        {
            return Err(AnalysisError::ComputationError(format!(
                "the filter mask has {} entries for {n} records",
                k.len()
            )));
        }

        let rpm = mask_invalid(
            &required_column(log, mapping, ChannelRole::Rpm)?,
            Some((0.0, 20_000.0)),
        );
        let load_role = mapping.load_kind.role();
        let load = mask_invalid(&required_column(log, mapping, load_role)?, None);
        let (lambda, lambda_unit) = to_lambda(
            &required_column(log, mapping, ChannelRole::Lambda)?,
            self.display_stoich,
        );
        let target = match mapped_column(log, mapping, ChannelRole::LambdaTarget)? {
            Some(t) => {
                let (t, unit) = to_lambda(&t, self.display_stoich);
                if unit != lambda_unit {
                    warnings.push(format!(
                        "Lambda is in {} and the target in {}: the display stoich ({}) does not \
                         cancel out, so it must match the wideband's setting",
                        lambda_unit.unit_name(),
                        unit.unit_name(),
                        self.display_stoich
                    ));
                }
                Some(t)
            }
            None => {
                warnings.push(
                    "No lambda target mapped: measured lambda only, no correction. A fixed \
                     target would read every rich boost cell as too rich"
                        .to_string(),
                );
                None
            }
        };

        // Trims, folded in (scale detected, sign chosen below).
        let stft = self.trim_deltas(log, mapping, ChannelRole::ClosedLoopState, &mut warnings)?;
        let ltft = self.trim_deltas(log, mapping, ChannelRole::LongTermTrim, &mut warnings)?;

        // Rate signals.
        let tps_rate: Option<Vec<f64>> = match mapped_column(log, mapping, ChannelRole::Tps)? {
            Some(tps) => Some(rate(
                times,
                &mask_invalid(&tps, Some((-5.0, 105.0))),
                RATE_WINDOW_S,
            )),
            None => {
                mapped_column(log, mapping, ChannelRole::TpsRate)?.map(|r| mask_invalid(&r, None))
            }
        };
        let map = mapped_column(log, mapping, ChannelRole::Map)?
            .map(|m| mask_invalid(&m, Some((-110.0, 600.0))));
        // Gauge MAP (Haltech) gets one atmosphere added for the relative-rate test, in the
        // channel's own unit.
        let map_unit = channel_unit(log, mapping, ChannelRole::Map);
        let atmosphere = atmosphere_in(&map_unit);
        let map_gauge = map.as_ref().is_some_and(|m| reads_gauge(m, &map_unit));
        let map_rate = map.as_ref().map(|m| rate(times, m, RATE_WINDOW_S));
        let rpm_rate = rate(times, &rpm, RATE_WINDOW_S);
        let rpm_lag = lagged(times, &rpm, 0.2);
        let target_rate = target.as_ref().map(|t| rate(times, t, 0.2));

        let flag = |role: ChannelRole| -> Result<Option<Vec<f64>>, AnalysisError> {
            Ok(mapped_column(log, mapping, role)?.map(|v| mask_invalid(&v, None)))
        };
        let fuel_cut = flag(ChannelRole::FuelCut)?;
        let cut = flag(ChannelRole::CutActive)?;
        let clutch = flag(ChannelRole::Clutch)?;
        // In °C whatever the log's unit: Haltech stores Kelvin, so a cold engine read 293.
        let coolant_unit = channel_unit(log, mapping, ChannelRole::CoolantTemp);
        let coolant = flag(ChannelRole::CoolantTemp)?.map(|v| {
            v.into_iter()
                .map(|x| to_celsius(&coolant_unit, x))
                .collect::<Vec<_>>()
        });
        let duty = flag(ChannelRole::InjectorDuty)?;
        let fuel_pressure = flag(ChannelRole::FuelPressure)?;
        let fuel_pressure_expected = flag(ChannelRole::FuelPressureExpected)?;
        // A load derivative is not an activity flag, and the rate gates already cover it.
        let ae = match mapping.get(ChannelRole::AeActive) {
            Some(name) if name.to_lowercase().contains("derivative") => {
                warnings.push(format!(
                    "'{name}' is a derivative, not the ECU's AE output: the AE gate is off (the \
                     rate gates cover tip-ins)"
                ));
                None
            }
            _ => flag(ChannelRole::AeActive)?,
        };
        // Speeduino / MegaSquirt log AE as a percentage that idles at 100.
        let ae_threshold = ae.as_ref().and_then(|a| median(a)).map_or(0.5, |m| {
            if (90.0..=110.0).contains(&m) {
                m + 0.5
            } else {
                0.5
            }
        });
        let pw = flag(ChannelRole::PulseWidth)?;
        let pw_floor = pw.as_ref().and_then(|p| {
            let running: Vec<f64> = p
                .iter()
                .zip(&rpm)
                .filter(|(v, r)| v.is_finite() && **r > RUNNING_RPM)
                .map(|(v, _)| *v)
                .collect();
            median(&running).map(|m| m * self.low_pw_frac)
        });
        // The Lambda Delay table's own load: its Y axis is labelled with its `LoadKind`.
        let tps_for_delay = || {
            mapped_column(log, mapping, ChannelRole::Tps)
                .ok()
                .flatten()
                .map(|t| mask_invalid(&t, Some((-5.0, 105.0))))
        };
        let load_for_delay = match ctx.delay_table {
            Some(g) if g.y_axis.label == LoadKind::Tps.label() => tps_for_delay(),
            Some(_) => map.clone(),
            None => None,
        };

        // When the lambda reading last changed value, per sample.
        let mut last_update = vec![f64::NAN; n];
        {
            let mut last: Option<(f64, f64)> = None;
            for i in 0..n {
                let v = lambda[i];
                if v.is_finite() && last.is_none_or(|(prev, _)| prev != v) {
                    last = Some((v, times[i]));
                }
                if let Some((_, t)) = last {
                    last_update[i] = t;
                }
            }
        }
        let update_limit =
            effective_update_interval(times, &lambda).map_or(0.5, |u| (2.0 * u).max(0.2));

        // Delay per sample: a confident Lambda Delay cell, else k / rpm, clamped.
        let delay_at = |i: usize| -> f64 {
            if let (Some(grid), Some(l)) = (ctx.delay_table, &load_for_delay)
                && let (Some(c), Some(r)) =
                    (grid.x_axis.bin_index(rpm[i]), grid.y_axis.bin_index(l[i]))
                && let Some(cell) = grid.cell(r, c)
                && matches!(cell.confidence, Confidence::Medium | Confidence::High)
            {
                return cell.median;
            }
            (self.delay_k_ms_rpm / rpm[i]).clamp(self.delay_min_ms, self.delay_max_ms)
        };
        if ctx.delay_table.is_none() {
            warnings.push(format!(
                "No Lambda Delay table in this session: delay {:.0} ms × 1000 rpm / RPM, {:.0}-{:.0} ms",
                self.delay_k_ms_rpm / 1000.0,
                self.delay_min_ms,
                self.delay_max_ms
            ));
        }

        let mut report = RunReport {
            log_name: log_name.to_string(),
            ..Default::default()
        };
        let mut kept: Vec<Kept> = Vec::new();
        let mut run_start = f64::NAN;
        let mut last_unsteady = f64::NEG_INFINITY;
        let mut last_shift = f64::NEG_INFINITY;
        let mut last_fuel_cut = f64::NEG_INFINITY;
        let mut last_cut = f64::NEG_INFINITY;
        let mut last_ae = f64::NEG_INFINITY;
        let at = |v: &Option<Vec<f64>>, i: usize| v.as_ref().map_or(f64::NAN, |v| v[i]);
        // An unmapped or unreadable trim is no trim. The clamp is in `Kept::trim_mult`, after
        // the sign (`NaN.max(x)` is `x`, so a clamp here once turned "no trim" into -90 %).
        let trim_at = |v: &Option<Vec<f64>>, i: usize| {
            let d = at(v, i);
            if d.is_finite() { d } else { 0.0 }
        };

        for i in 0..n {
            let t = times[i];
            // NaN RPM counts as not running.
            if rpm[i].is_nan() || rpm[i] <= RUNNING_RPM {
                run_start = f64::NAN;
                continue;
            }
            if run_start.is_nan() || (i > 0 && t - times[i - 1] > 2.0) {
                run_start = t;
            }
            report.samples_running += 1;

            // Event state first, so hold-offs run whatever rejects this sample.
            if at(&fuel_cut, i) > 0.5 {
                last_fuel_cut = t;
            }
            if at(&cut, i) > 0.5 {
                last_cut = t;
            }
            if at(&ae, i) > ae_threshold {
                last_ae = t;
            }
            let shift =
                rpm[i] - rpm_lag[i] < -self.shift_drop_rpm || rpm_rate[i] > self.max_rpm_rise_rate;
            if shift {
                last_shift = t;
            }
            let abs_map = at(&map, i) + if map_gauge { atmosphere } else { 0.0 };
            let unsteady = at(&tps_rate, i).abs() > self.max_tps_rate
                || at(&map_rate, i).abs() > self.max_map_rate_frac * abs_map.max(0.2 * atmosphere)
                || at(&target_rate, i).abs() > self.max_target_rate;
            if unsteady {
                last_unsteady = t;
            }

            let reject = (|| {
                if ctx.keep.is_some_and(|k| !k[i]) {
                    return Some(RejectReason::Filtered);
                }
                if t - run_start < self.warmup_s {
                    return Some(RejectReason::SensorNotReady);
                }
                if at(&coolant, i) < self.min_coolant_temp {
                    return Some(RejectReason::ColdEngine);
                }
                if at(&clutch, i) > 0.5 {
                    return Some(RejectReason::Clutch);
                }
                if t - last_fuel_cut < self.fuel_cut_hold_s {
                    return Some(RejectReason::FuelCut);
                }
                if t - last_cut < self.cut_hold_s {
                    return Some(RejectReason::CutActive);
                }
                if t - last_shift < self.settle_s {
                    return Some(RejectReason::GearShift);
                }
                if t - last_unsteady < self.settle_s {
                    return Some(RejectReason::Unsteady);
                }
                if t - last_ae < self.ae_hold_s {
                    return Some(RejectReason::AeActive);
                }
                if let Some(floor) = pw_floor
                    && at(&pw, i) < floor
                {
                    return Some(RejectReason::LowPw);
                }
                None
            })();
            if let Some(r) = reject {
                *report.sample_rejects.entry(r).or_insert(0) += 1;
                continue;
            }

            let delay_ms = delay_at(i);
            let t_lambda = t + delay_ms / 1000.0;
            let reject = (|| {
                if t_lambda > times[n - 1] {
                    return Err(RejectReason::InvalidSamples);
                }
                let j = times.partition_point(|&x| x <= t_lambda).saturating_sub(1);
                let lm = lambda[j];
                if !(LAMBDA_VALID.0..=LAMBDA_VALID.1).contains(&lm) {
                    return Err(RejectReason::InvalidSamples);
                }
                let since = t_lambda - last_update[j];
                if since > FLAT_SENSOR_S {
                    return Err(RejectReason::SensorNotReady);
                }
                if since > update_limit {
                    return Err(RejectReason::InvalidSamples);
                }
                let lt = at(&target, i);
                if target.is_some() && !(LAMBDA_VALID.0..=LAMBDA_VALID.1).contains(&lt) {
                    return Err(RejectReason::InvalidSamples);
                }
                let (Some(col), Some(row)) = (axes.0.bin_index(rpm[i]), axes.1.bin_index(load[i]))
                else {
                    return Err(RejectReason::OutOfAxis);
                };
                let fp = at(&fuel_pressure, i);
                let fpe = at(&fuel_pressure_expected, i);
                Ok(Kept {
                    i,
                    col,
                    row,
                    lambda: lm,
                    lambda_idx: j,
                    target: lt,
                    trim: (trim_at(&stft, i), trim_at(&ltft, i)),
                    delay_ms,
                    duty: at(&duty, i),
                    fp_deficit_pct: if fpe.abs() > 1e-6 {
                        (fpe - fp) / fpe.abs() * 100.0
                    } else {
                        f64::NAN
                    },
                })
            })();
            match reject {
                Ok(k) => {
                    report.samples_used += 1;
                    kept.push(k);
                }
                Err(r) => *report.sample_rejects.entry(r).or_insert(0) += 1,
            }
        }

        // Trim sign (design 4.3). First the controller's own direction: a closed-loop trim
        // moves to cancel the lambda error, so where "positive adds fuel" it is positive where
        // the engine runs lean and negative where it runs rich, also when it is pegged at its
        // limit. Only when that is weak, the sign that gives tighter cells. A real Haltech log
        // (STFT pegged at -10 % in rich cells) defeats the spread test alone.
        let has_trim = kept.iter().any(|k| k.trim != (0.0, 0.0));
        let direction = || -> Option<(f64, usize)> {
            let pairs: Vec<(f64, f64)> = kept
                .iter()
                .filter(|k| k.trim != (0.0, 0.0))
                .map(|k| (k.trim.0 + k.trim.1, k.lambda / k.target - 1.0))
                .filter(|(a, b)| a.is_finite() && b.is_finite())
                .collect();
            (pairs.len() >= MIN_SIGN_SAMPLES).then(|| (pearson(&pairs), pairs.len()))
        };
        let spread = |sign: f64| -> Option<f64> {
            let mut cells: HashMap<(usize, usize), Vec<f64>> = HashMap::new();
            for k in &kept {
                cells
                    .entry((k.row, k.col))
                    .or_default()
                    .push(k.correction(sign));
            }
            // Relative spread: a constant trim scales a cell's spread with its median, and an
            // absolute MAD would then favour the sign that shrinks the values.
            let spreads: Vec<f64> = cells
                .values()
                .filter(|v| v.len() >= 50)
                .filter_map(|v| Some(mad(v)? / median(v)?.abs().max(1e-9)))
                .collect();
            median(&spreads)
        };
        let name = |s: f64| if s > 0.0 { "positive" } else { "negative" };
        let sign = match self.trim_sign.as_str() {
            "Positive adds fuel" => 1.0,
            "Negative adds fuel" => -1.0,
            _ if !has_trim || target.is_none() => 1.0,
            _ => match (direction(), spread(1.0), spread(-1.0)) {
                (Some((r, n)), _, _) if r.abs() >= MIN_SIGN_CORRELATION => {
                    let s = r.signum();
                    warnings.push(format!(
                        "Trim sign detected: {} adds fuel (the trim follows the lambda error, \
                         r = {r:+.2} over {n} samples)",
                        name(s)
                    ));
                    s
                }
                (_, Some(p), Some(m)) if (p - m).abs() > MIN_SPREAD_MARGIN * p.max(m) => {
                    let s = if m < p { -1.0 } else { 1.0 };
                    warnings.push(format!(
                        "Trim sign detected: {} adds fuel (within-cell spread {:.2} % vs {:.2} %)",
                        name(s),
                        100.0 * p.min(m),
                        100.0 * p.max(m)
                    ));
                    s
                }
                _ => {
                    warnings.push(
                        "Trim sign not decided by the data: positive adds fuel assumed. Set the \
                         trim sign by hand if the ECU uses the other convention"
                            .to_string(),
                    );
                    1.0
                }
            },
        };

        // Visits: continuous runs of kept samples in one cell.
        let mut events = Vec::new();
        let mut start = 0usize;
        while start < kept.len() {
            let mut end = start + 1;
            while end < kept.len()
                && kept[end].i == kept[end - 1].i + 1
                && (kept[end].row, kept[end].col) == (kept[start].row, kept[start].col)
            {
                end += 1;
            }
            let visit = &kept[start..end];
            start = end;

            let first = &visit[0];
            let last = &visit[visit.len() - 1];
            let dwell = times[last.i] - times[first.i] + dt;
            let mut updates = 1;
            for w in visit.windows(2) {
                if lambda[w[1].lambda_idx] != lambda[w[0].lambda_idx] {
                    updates += 1;
                }
            }
            let col_of = |f: &dyn Fn(&Kept) -> f64| -> Vec<f64> { visit.iter().map(f).collect() };
            let med = |v: Vec<f64>| median(&v).unwrap_or(f64::NAN);
            let measured = med(col_of(&|k| k.lambda));
            let (correction, error, target_med) = if target.is_some() {
                (
                    (med(col_of(&|k| k.correction(sign))) - 1.0) * 100.0,
                    med(col_of(&|k| k.lambda - k.target)),
                    med(col_of(&|k| k.target)),
                )
            } else {
                (f64::NAN, f64::NAN, f64::NAN)
            };
            let duty_max = visit
                .iter()
                .map(|k| k.duty)
                .filter(|v| v.is_finite())
                .fold(f64::NAN, f64::max);
            let values = vec![
                correction,
                error,
                measured,
                target_med,
                (med(col_of(&|k| k.trim_mult(sign))) - 1.0) * 100.0,
                dwell,
                med(col_of(&|k| k.delay_ms)),
                duty_max,
                med(col_of(&|k| k.fp_deficit_pct)),
            ];
            let reject =
                (dwell < self.min_visit_s || updates < 3).then_some(RejectReason::TooShort);
            events.push(TableEvent {
                log_id: 0,
                log_name: log_name.to_string(),
                time: times[first.i],
                rpm: med(col_of(&|k| rpm[k.i])),
                axis_value: med(col_of(&|k| load[k.i])),
                values,
                quality: 1.0,
                reject,
                note: format!("{} samples, {updates} lambda updates", visit.len()),
            });
        }

        let counts = RunReport::from_events(log_name, &events);
        report.candidates = counts.candidates;
        report.accepted = counts.accepted;
        report.rejected = counts.rejected;
        warnings.insert(
            0,
            format!("Lambda channel detected as {}", lambda_unit.unit_name()),
        );
        report.warnings = warnings;
        report.computation_time_ms = started.elapsed().as_millis() as u64;
        Ok((events, report))
    }

    fn params(&self) -> Vec<TableParam> {
        let float = |key, label, tooltip, min, max, speed| TableParam {
            key,
            label,
            tooltip,
            kind: TableParamKind::Float { min, max, speed },
        };
        vec![
            TableParam {
                key: "trim_scale",
                label: "Trim scale",
                tooltip: "How the trim channels encode their correction. Auto reads the unit and range, and does not fold a trim it cannot decide.",
                kind: TableParamKind::Choice(TRIM_SCALE_CHOICES),
            },
            TableParam {
                key: "trim_sign",
                label: "Trim sign",
                tooltip: "Which trim sign adds fuel. Auto keeps the sign that gives the tighter cells.",
                kind: TableParamKind::Choice(TRIM_SIGN_CHOICES),
            },
            float(
                "display_stoich",
                "Wideband display stoich",
                "The AFR the wideband shows at lambda 1 (14.7 for gasoline display, whatever the fuel).",
                5.0,
                20.0,
                0.1,
            ),
            float(
                "max_tps_rate",
                "Max throttle rate (%/s)",
                "Samples with faster throttle movement, and 0.3 s after, are rejected.",
                1.0,
                200.0,
                1.0,
            ),
            float(
                "max_map_rate_frac",
                "Max MAP rate (× abs MAP / s)",
                "Samples with faster MAP change, as a fraction of absolute MAP per second, are rejected.",
                0.05,
                2.0,
                0.01,
            ),
            float(
                "shift_drop_rpm",
                "Shift: RPM drop in 0.2 s",
                "An RPM drop this large marks a gear change.",
                50.0,
                2000.0,
                10.0,
            ),
            float(
                "max_rpm_rise_rate",
                "Max RPM rise (rpm/s)",
                "A faster rise marks a shift or wheelspin. A steady pull passes.",
                500.0,
                20000.0,
                50.0,
            ),
            float(
                "settle_s",
                "Settle after transient (s)",
                "Hold-off after a rate or shift gate fails.",
                0.0,
                3.0,
                0.05,
            ),
            float(
                "warmup_s",
                "Engine running before use (s)",
                "Wideband and engine warm-up after a start.",
                0.0,
                300.0,
                1.0,
            ),
            float(
                "min_coolant_temp",
                "Min coolant (°C)",
                "Colder samples are rejected (warm-up enrichment is not in the table).",
                -40.0,
                120.0,
                1.0,
            ),
            float(
                "min_visit_s",
                "Shortest visit (s)",
                "A stay in one cell shorter than this does not count.",
                0.05,
                5.0,
                0.05,
            ),
            float(
                "delay_k_ms_rpm",
                "Delay k (ms × rpm)",
                "Delay without a Lambda Delay table: k / RPM.",
                0.0,
                3_000_000.0,
                1000.0,
            ),
            float(
                "delay_min_ms",
                "Delay min (ms)",
                "Lower clamp of the RPM-scaled delay.",
                0.0,
                2000.0,
                5.0,
            ),
            float(
                "delay_max_ms",
                "Delay max (ms)",
                "Upper clamp of the RPM-scaled delay.",
                0.0,
                3000.0,
                5.0,
            ),
        ]
    }

    fn get_config(&self) -> AnalyzerConfig {
        let mut p = HashMap::new();
        for (k, v) in self.float_params() {
            p.insert(k.to_string(), v.to_string());
        }
        p.insert("trim_scale".into(), self.trim_scale.clone());
        p.insert("trim_sign".into(), self.trim_sign.clone());
        AnalyzerConfig {
            id: ID.to_string(),
            name: self.name().to_string(),
            parameters: p,
        }
    }

    fn set_config(&mut self, config: &AnalyzerConfig) {
        macro_rules! set {
            ($($f:ident),*) => { $( self.$f = param_f64(config, stringify!($f), self.$f); )* };
        }
        set!(
            delay_k_ms_rpm,
            delay_min_ms,
            delay_max_ms,
            warmup_s,
            max_tps_rate,
            max_map_rate_frac,
            max_target_rate,
            shift_drop_rpm,
            max_rpm_rise_rate,
            settle_s,
            fuel_cut_hold_s,
            cut_hold_s,
            ae_hold_s,
            min_coolant_temp,
            low_pw_frac,
            min_visit_s,
            display_stoich
        );
        if let Some(v) = config.parameters.get("trim_scale")
            && TRIM_SCALE_CHOICES.contains(&v.as_str())
        {
            self.trim_scale = v.clone();
        }
        if let Some(v) = config.parameters.get("trim_sign")
            && TRIM_SIGN_CHOICES.contains(&v.as_str())
        {
            self.trim_sign = v.clone();
        }
    }

    fn clone_box(&self) -> Box<dyn TableAnalyzer> {
        Box::new(self.clone())
    }
}

impl FuelCorrectionGenerator {
    fn float_params(&self) -> [(&'static str, f64); 17] {
        [
            ("delay_k_ms_rpm", self.delay_k_ms_rpm),
            ("delay_min_ms", self.delay_min_ms),
            ("delay_max_ms", self.delay_max_ms),
            ("warmup_s", self.warmup_s),
            ("max_tps_rate", self.max_tps_rate),
            ("max_map_rate_frac", self.max_map_rate_frac),
            ("max_target_rate", self.max_target_rate),
            ("shift_drop_rpm", self.shift_drop_rpm),
            ("max_rpm_rise_rate", self.max_rpm_rise_rate),
            ("settle_s", self.settle_s),
            ("fuel_cut_hold_s", self.fuel_cut_hold_s),
            ("cut_hold_s", self.cut_hold_s),
            ("ae_hold_s", self.ae_hold_s),
            ("min_coolant_temp", self.min_coolant_temp),
            ("low_pw_frac", self.low_pw_frac),
            ("min_visit_s", self.min_visit_s),
            ("display_stoich", self.display_stoich),
        ]
    }
}

/// How a pasted fuel table lies against the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PastedLayout {
    /// The load breakpoints' unit relative to the log's load channel.
    pub load_map: AxisUnitMap,
    /// Load runs across the top and RPM down the side (most tables are the other way round).
    pub load_across_top: bool,
}

impl PastedLayout {
    /// `(rpm_index, load_index)` of a pasted cell `(xi, yi)`.
    fn cell(self, xi: usize, yi: usize) -> (usize, usize) {
        if self.load_across_top {
            (yi, xi)
        } else {
            (xi, yi)
        }
    }
}

/// Whether a pasted table looks like it has load across the top: its row breakpoints reach
/// engine speeds and its column breakpoints do not.
pub fn guess_load_across_top(grid: &PastedGrid) -> bool {
    let max = |v: &[f64]| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    max(grid.y_breakpoints()) >= 2000.0 && max(grid.x_breakpoints()) < 1000.0
}

/// The table axes `(RPM, load)` for a pasted fuel table, with the load breakpoints mapped into
/// the log's unit (gauge / absolute, psi, bar).
pub fn pasted_axes(
    grid: &PastedGrid,
    load: LoadKind,
    layout: PastedLayout,
) -> Result<(AxisSpec, AxisSpec), String> {
    let (rpm, load_bps) = if layout.load_across_top {
        (grid.y_breakpoints(), grid.x_breakpoints())
    } else {
        (grid.x_breakpoints(), grid.y_breakpoints())
    };
    let x = AxisSpec::from_breakpoints("RPM", "", rpm)?;
    let ys: Vec<f64> = load_bps.iter().map(|&v| layout.load_map.apply(v)).collect();
    let y = AxisSpec::from_breakpoints(load.label(), load.unit(), &ys)?;
    Ok((x, y))
}

/// Counts from building a corrected table, for the toast.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CopyStats {
    pub changed: usize,
    /// Medium / High cells left at the original value because they are flagged.
    pub flagged_kept: usize,
    /// Cells with visits left at the original value because confidence is Low.
    pub low_kept: usize,
}

/// Per-cell flags of an accumulator, `[row][col]`, from the correction measure. One pass over
/// the events (this runs every frame the tool is shown).
pub fn grid_flags(acc: &TableAccumulator) -> Vec<Vec<CellFlags>> {
    let grid = acc.grid(measure::CORRECTION);
    let mut visits: Vec<Vec<Vec<&TableEvent>>> = vec![vec![Vec::new(); grid.cols()]; grid.rows()];
    for e in acc.accepted() {
        if let (Some(c), Some(r)) = (
            acc.axes.0.bin_index(e.rpm),
            acc.axes.1.bin_index(e.axis_value),
        ) && let Some(cell) = visits.get_mut(r).and_then(|row| row.get_mut(c))
        {
            cell.push(e);
        }
    }
    (0..grid.rows())
        .map(|r| {
            (0..grid.cols())
                .map(|c| match grid.cell(r, c) {
                    Some(cell) if !cell.is_empty() => cell_flags(cell.median, &visits[r][c]),
                    _ => CellFlags::default(),
                })
                .collect()
        })
        .collect()
}

/// The pasted table with the correction applied (design 4.8), written in the pasted layout.
/// `Err` when the accumulator was not built on this table's axes (re-run after a new paste, a
/// swap of axes or a new load unit).
pub fn corrected_table(
    acc: &TableAccumulator,
    grid: &PastedGrid,
    load: LoadKind,
    layout: PastedLayout,
    opts: ApplyOptions,
) -> Result<(String, CopyStats), String> {
    corrected_table_as(acc, grid, load, layout, opts, false)
}

/// [`corrected_table`], or with `values_only` the values without axes, as TunerStudio's table
/// editor pastes them (tune design Q2).
pub fn corrected_table_as(
    acc: &TableAccumulator,
    grid: &PastedGrid,
    load: LoadKind,
    layout: PastedLayout,
    opts: ApplyOptions,
    values_only: bool,
) -> Result<(String, CopyStats), String> {
    let axes = pasted_axes(grid, load, layout)?;
    if acc.axes != axes {
        return Err(
            "The table was run on other axes. Run again after pasting, swapping axes or changing \
             the load unit"
                .to_string(),
        );
    }
    let correction = acc.grid(measure::CORRECTION);
    let flags = grid_flags(acc);
    let mut stats = CopyStats::default();
    // Count once per cell (render may call the closure once per cell).
    let (cols, rows) = grid.size();
    for yi in 0..rows {
        for xi in 0..cols {
            let (c, r) = layout.cell(xi, yi);
            match correction.cell(r, c).map(|c| c.confidence) {
                Some(Confidence::Low) => stats.low_kept += 1,
                Some(Confidence::Medium | Confidence::High) => {
                    if flags[r][c].any() && !opts.include_flagged {
                        stats.flagged_kept += 1;
                    } else {
                        stats.changed += 1;
                    }
                }
                _ => {}
            }
        }
    }
    let cell = |xi: usize, yi: usize, old: f64| {
        let (c, r) = layout.cell(xi, yi);
        corrected_value(old, correction.cell(r, c), flags[r][c], opts)
    };
    let text = if values_only {
        grid.render_values(cell)
    } else {
        grid.render(cell)
    };
    Ok((text, stats))
}

/// The correction as multipliers on the table's breakpoints (TSV, highest load first), blank for
/// Empty cells and, unless `include_low`, Low cells. The multiplier is `1 + fraction ×
/// correction`, and a cell flagged for lean-out risk is written as 1.000 unless
/// `opts.include_flagged`: the same *Apply %* and *Include flagged cells* as *Copy corrected
/// table* ([`corrected_value`]). Until 4.2.0 this copy ignored both and wrote the full
/// multiplier for flagged cells.
pub fn correction_tsv(
    acc: &TableAccumulator,
    include_low: bool,
    opts: ApplyOptions,
) -> (String, CopyStats) {
    let grid = acc.grid(measure::CORRECTION);
    let flags = grid_flags(acc);
    let mut stats = CopyStats::default();
    let label = |a: &AxisSpec, i: usize| {
        let v = a.label_value(i);
        if (v - v.round()).abs() < 1e-9 {
            format!("{}", v.round() as i64)
        } else {
            format!("{v:.2}")
        }
    };
    let mut out = String::new();
    for c in 0..grid.cols() {
        out.push('\t');
        out.push_str(&label(&grid.x_axis, c));
    }
    out.push('\n');
    for r in (0..grid.rows()).rev() {
        out.push_str(&label(&grid.y_axis, r));
        for (c, flag) in flags[r].iter().enumerate().take(grid.cols()) {
            out.push('\t');
            let Some(cell) = grid.cell(r, c).filter(|cell| !cell.is_empty()) else {
                continue;
            };
            if cell.confidence == Confidence::Low && !include_low {
                stats.low_kept += 1;
                continue;
            }
            let multiplier = if flag.any() && !opts.include_flagged {
                stats.flagged_kept += 1;
                1.0
            } else {
                stats.changed += 1;
                1.0 + opts.fraction * cell.median / 100.0
            };
            out.push_str(&format!("{multiplier:.3}"));
        }
        out.push('\n');
    }
    (out, stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tables::GeneratorKind;
    use crate::analysis::tables::binning::TableGrid;
    use crate::analysis::tables::paste::parse_table;
    use crate::analysis::tables::synthetic::{SyntheticLog, Xorshift};

    const RPMS: [f64; 3] = [1500.0, 2500.0, 3500.0];
    const MAPS: [f64; 2] = [40.0, 80.0];

    /// The fuel the engine is short of per cell (λ ratio measured / target with no trim):
    /// 8 % lean at the higher load, on target below.
    fn lean_ratio(map: f64) -> f64 {
        if map >= 60.0 { 1.08 } else { 1.0 }
    }

    fn target_of(map: f64) -> f64 {
        if map >= 60.0 { 0.85 } else { 1.0 }
    }

    struct Drive {
        log: SyntheticLog,
    }

    /// A drive: 25 s idle (warm-up), then `reps` passes over the six cells, each a 1 s ramp and
    /// a `hold_s` hold. `trim(rep)` is the ECU's trim in percent (positive adds fuel) during that
    /// pass; the logged STFT is `trim_sign × trim`. Measured lambda is the target × the cell's
    /// lean ratio ÷ (1 + `trim_effect` × trim), delayed by the RPM-scaled transport delay and
    /// sampled at 20 Hz with noise.
    fn drive(
        reps: usize,
        hold_s: f64,
        trim: impl Fn(usize) -> f64,
        trim_sign: f64,
        trim_effect: f64,
        seed: u64,
    ) -> Drive {
        drive_with(reps, hold_s, trim, trim_sign, trim_effect, seed, 0.0)
    }

    /// As [`drive`]; with `gain > 0` the trim is a closed-loop integrator instead of `trim`:
    /// each sample it moves by `gain` × the lambda error (percent per unit error), clamped to
    /// ±15 %, the way an ECU's STFT chases the target.
    fn drive_with(
        reps: usize,
        hold_s: f64,
        trim: impl Fn(usize) -> f64,
        trim_sign: f64,
        trim_effect: f64,
        seed: u64,
        gain: f64,
    ) -> Drive {
        let rate = 50.0;
        let cell_s = 1.0 + hold_s;
        let duration = 25.0 + reps as f64 * 6.0 * cell_s;
        let mut log = SyntheticLog::new(rate, duration);
        let n = log.times.len();
        let mut rpm = vec![0.0; n];
        let mut map = vec![0.0; n];
        let mut trim_v = vec![0.0; n];
        for i in 0..n {
            let t = log.times[i];
            if t < 25.0 {
                rpm[i] = 900.0;
                map[i] = 30.0;
                continue;
            }
            let k = ((t - 25.0) / cell_s) as usize;
            let in_cell = (t - 25.0) - k as f64 * cell_s;
            let rep = k / 6;
            let target_cell = |k: usize| (RPMS[k % 3], MAPS[(k / 3) % 2]);
            let (r1, m1) = target_cell(k);
            let (r0, m0) = if k == 0 {
                (900.0, 30.0)
            } else {
                target_cell(k - 1)
            };
            let f = in_cell.min(1.0);
            rpm[i] = r0 + (r1 - r0) * f;
            map[i] = m0 + (m1 - m0) * f;
            trim_v[i] = trim(rep);
        }
        let mut noise = Xorshift::new(seed ^ 0x5eed);
        if gain > 0.0 && trim_effect > 0.0 {
            let mut trim = 0.0f64;
            for i in 0..n {
                let t = target_of(map[i]);
                let lambda = t * lean_ratio(map[i]) / (1.0 + trim / 100.0);
                let err = lambda / t - 1.0 + 0.01 * noise.normal();
                trim = (trim + gain * err).clamp(-15.0, 15.0);
                trim_v[i] = trim;
            }
        }
        let truth: Vec<f64> = (0..n)
            .map(|i| {
                target_of(map[i]) * lean_ratio(map[i]) / (1.0 + trim_effect * trim_v[i] / 100.0)
            })
            .collect(); // Transport delay: the sensor sees the mixture from `750 / rpm` s earlier.
        let delayed: Vec<f64> = (0..n)
            .map(|i| {
                let d = (0.75 * 1000.0 / rpm[i]).clamp(0.08, 0.6);
                let j = ((log.times[i] - d) * rate).round().max(0.0) as usize;
                truth[j.min(n - 1)]
            })
            .collect();
        let mut rng = Xorshift::new(seed);
        let lambda = log.sample_and_hold(&delayed, 20.0, 0.004, &mut rng);
        let target: Vec<f64> = map.iter().map(|&m| target_of(m)).collect();
        log.add("RPM", rpm);
        log.add("MAP", map);
        log.add("Lambda", lambda);
        log.add("Target", target);
        log.add("STFT", trim_v.iter().map(|v| trim_sign * v).collect());
        Drive { log }
    }

    fn mapping(with_trim: bool, with_target: bool) -> ChannelMapping {
        let mut m = ChannelMapping::default();
        m.set(ChannelRole::Rpm, Some("RPM".into()));
        m.set(ChannelRole::Map, Some("MAP".into()));
        m.set(ChannelRole::Lambda, Some("Lambda".into()));
        if with_target {
            m.set(ChannelRole::LambdaTarget, Some("Target".into()));
        }
        if with_trim {
            m.set(ChannelRole::ClosedLoopState, Some("STFT".into()));
        }
        m
    }

    fn axes() -> (AxisSpec, AxisSpec) {
        (
            AxisSpec::from_breakpoints("RPM", "", &[1500.0, 2500.0, 3500.0]).unwrap(),
            AxisSpec::from_breakpoints("MAP", "kPa", &[40.0, 80.0]).unwrap(),
        )
    }

    fn run(
        d: &Drive,
        gen_: &FuelCorrectionGenerator,
        m: &ChannelMapping,
    ) -> (TableAccumulator, RunReport) {
        let (events, report) = gen_
            .analyze(
                &d.log.log,
                "synthetic",
                m,
                &axes(),
                &GeneratorContext::default(),
            )
            .expect("analysis runs");
        let mut acc = TableAccumulator::new(GeneratorKind::FuelCorrection, axes(), gen_.measures());
        acc.add_log(1, "synthetic", events, report.clone());
        (acc, report)
    }

    fn assert_cells(grid: &TableGrid, low: f64, high: f64, tol: f64) {
        for c in 0..3 {
            for (r, want) in [(0, low), (1, high)] {
                let cell = grid.cell(r, c).unwrap();
                assert!(
                    (cell.median - want).abs() < tol,
                    "cell ({r},{c}): {} want {want}",
                    cell.median
                );
            }
        }
    }

    #[test]
    fn recovers_a_lean_region_at_high_confidence() {
        let d = drive(8, 5.0, |_| 0.0, 1.0, 0.0, 1);
        let (acc, report) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(false, true),
        );
        let grid = acc.grid(measure::CORRECTION);
        assert_cells(&grid, 0.0, 8.0, 0.8);
        for c in 0..3 {
            for r in 0..2 {
                let cell = grid.cell(r, c).unwrap();
                // One event per visit. The idle before the first pass sits below the outer
                // breakpoints and clamps into (0, 0), as the ECU's lookup does.
                let want = if (r, c) == (0, 0) { 9 } else { 8 };
                assert_eq!(cell.count, want, "cell ({r},{c})");
                assert_eq!(cell.confidence, Confidence::High, "cell ({r},{c})");
            }
        }
        // Every measure shares the correction's confidence.
        let measured = acc.grid(measure::MEASURED);
        assert_eq!(measured.cell(1, 1).unwrap().confidence, Confidence::High);
        // Warm-up and ramps were rejected and counted.
        assert!(report.sample_rejects[&RejectReason::SensorNotReady] > 0);
        assert!(report.samples_used > 0 && report.samples_used < report.samples_running);
    }

    #[test]
    fn transients_do_not_move_the_result() {
        let mut d = drive(6, 5.0, |_| 0.0, 1.0, 0.0, 2);
        // A lean spike during every ramp: the gates must keep it out.
        let map = d.log.column("MAP");
        let mut lambda = d.log.column("Lambda");
        for i in 1..map.len() {
            if (map[i] - map[i - 1]).abs() > 1e-9 {
                for l in lambda.iter_mut().skip(i).take(5) {
                    *l = 1.3;
                }
            }
        }
        d.log.replace("Lambda", lambda);
        let (acc, report) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(false, true),
        );
        assert_cells(&acc.grid(measure::CORRECTION), 0.0, 8.0, 0.8);
        assert!(report.sample_rejects[&RejectReason::Unsteady] > 0);
    }

    #[test]
    fn trim_is_folded_into_the_correction() {
        // 8 % lean even with the ECU adding 5 %: the table is 13.4 % short.
        let d = drive(6, 5.0, |_| 5.0, 1.0, 0.0, 3);
        let (acc, _) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(true, true),
        );
        assert_cells(&acc.grid(measure::CORRECTION), 5.0, 13.4, 0.8);
        let trim = acc.grid(measure::TRIM);
        assert!((trim.cell(0, 0).unwrap().median - 5.0).abs() < 0.01);
    }

    #[test]
    fn trim_sign_is_detected_from_the_data() {
        // A closed-loop STFT chasing the target, logged with negative = more fuel: the trim
        // follows the lambda error with the opposite sign, and the correction comes out right.
        let d = drive_with(8, 5.0, |_| 0.0, -1.0, 1.0, 4, 0.5);
        let (acc, report) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(true, true),
        );
        assert_cells(&acc.grid(measure::CORRECTION), 0.0, 8.0, 1.0);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("negative adds fuel") && w.contains("follows the lambda")),
            "{:?}",
            report.warnings
        );
        // The usual convention is found too.
        let d = drive_with(8, 5.0, |_| 0.0, 1.0, 1.0, 4, 0.5);
        let (acc, report) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(true, true),
        );
        assert_cells(&acc.grid(measure::CORRECTION), 0.0, 8.0, 1.0);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("positive adds fuel")),
            "{:?}",
            report.warnings
        );
        // Forcing the wrong sign gives a different (wrong) answer.
        let wrong = FuelCorrectionGenerator {
            trim_sign: "Negative adds fuel".into(),
            ..Default::default()
        };
        let (acc, _) = run(&d, &wrong, &mapping(true, true));
        let cell = acc.grid(measure::CORRECTION).cell(1, 1).cloned().unwrap();
        assert!((cell.median - 8.0).abs() > 3.0, "{}", cell.median);
    }

    #[test]
    fn a_constant_trim_leaves_the_sign_to_the_convention() {
        let d = drive(4, 5.0, |_| 5.0, 1.0, 0.0, 10);
        let (_, report) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(true, true),
        );
        assert!(
            report.warnings.iter().any(|w| w.contains("not decided")),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn one_long_visit_cannot_reach_high() {
        let d = drive(1, 60.0, |_| 0.0, 1.0, 0.0, 5);
        let (acc, _) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(false, true),
        );
        let cell = acc.grid(measure::CORRECTION).cell(1, 1).cloned().unwrap();
        assert_eq!(cell.count, 1);
        assert_eq!(cell.confidence, Confidence::Low);
        assert!((cell.median - 8.0).abs() < 0.8);
    }

    #[test]
    fn no_target_gives_no_correction() {
        let d = drive(3, 5.0, |_| 0.0, 1.0, 0.0, 6);
        let (acc, report) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(false, false),
        );
        let grid = acc.grid(measure::CORRECTION);
        assert!(
            grid.value_range().is_none(),
            "no correction without a target"
        );
        let measured = acc.grid(measure::MEASURED);
        assert!((measured.cell(1, 1).unwrap().median - 0.85 * 1.08).abs() < 0.01);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("No lambda target"))
        );
    }

    #[test]
    fn fuel_cut_and_its_hold_off_are_rejected() {
        let mut d = drive(3, 5.0, |_| 0.0, 1.0, 0.0, 7);
        let n = d.log.times.len();
        let cut: Vec<f64> = d
            .log
            .times
            .iter()
            .map(|&t| f64::from((60.0..62.0).contains(&t)))
            .collect();
        assert_eq!(cut.len(), n);
        d.log.add("DFCO", cut);
        let mut m = mapping(false, true);
        m.set(ChannelRole::FuelCut, Some("DFCO".into()));
        let (_, report) = run(&d, &FuelCorrectionGenerator::default(), &m);
        // 2 s of cut plus the 1 s hold-off at 50 Hz, less what other gates took first.
        let cut = report.sample_rejects[&RejectReason::FuelCut];
        assert!((100..=150).contains(&cut), "{cut}");
    }

    #[test]
    fn coolant_in_kelvin_is_gated_as_celsius() {
        use crate::parsers::types::Channel;
        let mut d = drive(3, 5.0, |_| 0.0, 1.0, 0.0, 11);
        // Haltech stores Kelvin: 40 °C for the first 60 s, then 90 °C.
        let clt: Vec<f64> = d
            .log
            .times
            .iter()
            .map(|&t| if t < 60.0 { 313.15 } else { 363.15 })
            .collect();
        d.log.add("CLT", clt);
        if let Some(Channel::Speeduino(c)) = d.log.log.channels.last_mut() {
            c.unit = "K".into();
        }
        let mut m = mapping(false, true);
        m.set(ChannelRole::CoolantTemp, Some("CLT".into()));
        let (_, report) = run(&d, &FuelCorrectionGenerator::default(), &m);
        let cold = report.sample_rejects[&RejectReason::ColdEngine];
        // 20 s to 60 s at 50 Hz, less the samples the warm-up gate takes first.
        assert!((1900..=2000).contains(&cold), "{cold}");
        assert!((to_celsius("°F", 212.0) - 100.0).abs() < 1e-9);
        assert_eq!(to_celsius("°C", 85.0), 85.0);
    }

    #[test]
    fn the_expression_filter_mask_rejects_samples_as_filtered() {
        let d = drive(8, 5.0, |_| 0.0, 1.0, 0.0, 21);
        let m = mapping(false, true);
        let g = FuelCorrectionGenerator::default();
        let (all, full) = run(&d, &g, &m);
        let n = d.log.times.len();
        // Keep the first half of the log only.
        let keep: Vec<bool> = (0..n).map(|i| i < n / 2).collect();
        let ctx = GeneratorContext {
            keep: Some(&keep),
            ..Default::default()
        };
        let (events, report) = g
            .analyze(&d.log.log, "synthetic", &m, &axes(), &ctx)
            .unwrap();
        let filtered = report.sample_rejects[&RejectReason::Filtered];
        let running_in_second_half = full.samples_running / 2;
        assert!(
            filtered.abs_diff(running_in_second_half) < full.samples_running / 20,
            "{filtered} vs {running_in_second_half}"
        );
        assert!(events.iter().all(|e| e.time < d.log.times[n / 2]));
        let accepted = events.iter().filter(|e| e.accepted()).count();
        assert!(
            accepted > 0 && accepted < all.accepted_count(),
            "{accepted}"
        );
        // A mask that is not one entry per record is an error, not a panic.
        let short = vec![true; n - 1];
        let ctx = GeneratorContext {
            keep: Some(&short),
            ..Default::default()
        };
        assert!(
            g.analyze(&d.log.log, "synthetic", &m, &axes(), &ctx)
                .is_err()
        );
    }

    #[test]
    fn trim_multiplier_is_clamped_after_the_sign() {
        let k = Kept {
            i: 0,
            col: 0,
            row: 0,
            lambda: 1.0,
            lambda_idx: 0,
            target: 1.0,
            trim: (1.0, 0.0),
            delay_ms: 0.0,
            duty: f64::NAN,
            fp_deficit_pct: f64::NAN,
        };
        assert!((k.trim_mult(1.0) - 2.0).abs() < 1e-12);
        assert!(
            (k.trim_mult(-1.0) - MIN_TRIM_MULT).abs() < 1e-12,
            "never 0 or negative"
        );
    }

    #[test]
    fn low_cells_keep_the_pasted_value_in_the_copy() {
        // One pass: every cell is Low, so the copy is the pasted table unchanged.
        let d = drive(1, 5.0, |_| 0.0, 1.0, 0.0, 12);
        let (acc, _) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(false, true),
        );
        let text = "\t1500\t2500\t3500\n80\t50.0\t60.0\t70.0\n40\t30.0\t40.0\t50.0\n";
        let grid = parse_table(text).unwrap();
        let (out, s) = corrected_table(
            &acc,
            &grid,
            LoadKind::Map,
            PastedLayout::default(),
            ApplyOptions::default(),
        )
        .unwrap();
        assert_eq!(out, text);
        assert_eq!(s.changed, 0);
        assert!(s.low_kept >= 6, "{s:?}");
    }

    #[test]
    fn without_a_target_measured_lambda_keeps_its_own_tier() {
        let d = drive(8, 5.0, |_| 0.0, 1.0, 0.0, 13);
        let (acc, _) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(false, false),
        );
        let cell = acc.grid(measure::MEASURED).cell(1, 1).cloned().unwrap();
        assert!(!cell.is_empty());
        assert_ne!(cell.confidence, Confidence::Empty);
    }

    #[test]
    fn trim_scale_detection() {
        let pct: Vec<f64> = (-80..=80).map(|v| v as f64 / 10.0).collect();
        assert_eq!(detect_trim_scale("%", &pct), Ok(TrimScale::Percent));
        assert_eq!(detect_trim_scale("", &pct), Ok(TrimScale::Percent));
        let mult: Vec<f64> = (90..=110).map(|v| v as f64 / 100.0).collect();
        assert_eq!(detect_trim_scale("", &mult), Ok(TrimScale::Multiplier));
        let base: Vec<f64> = (90..=115).map(f64::from).collect();
        assert_eq!(detect_trim_scale("%", &base), Ok(TrimScale::PercentOfBase));
        assert_eq!(detect_trim_scale("", &[0.0; 10]), Ok(TrimScale::Percent));
        // 0.2..1.0 with no unit: neither a plausible multiplier nor a plausible percentage.
        let odd: Vec<f64> = (2..=10).map(|v| v as f64 / 10.0).collect();
        assert!(detect_trim_scale("", &odd).is_err());
        assert!((TrimScale::PercentOfBase.delta(105.0) - 0.05).abs() < 1e-12);
        assert!((TrimScale::Multiplier.delta(0.95) + 0.05).abs() < 1e-12);
    }

    fn stats(median: f64, confidence: Confidence) -> CellStats {
        CellStats {
            samples: vec![median],
            median,
            mad: 0.0,
            count: 6,
            confidence,
        }
    }

    #[test]
    fn lean_out_protection_keeps_the_original() {
        let opts = ApplyOptions::default();
        let ok = stats(8.0, Confidence::High);
        assert!((corrected_value(50.0, Some(&ok), CellFlags::default(), opts) - 54.0).abs() < 1e-9);
        let half = ApplyOptions {
            fraction: 0.5,
            ..opts
        };
        assert!((corrected_value(50.0, Some(&ok), CellFlags::default(), half) - 52.0).abs() < 1e-9);
        let flagged = CellFlags {
            large: true,
            ..Default::default()
        };
        assert_eq!(corrected_value(50.0, Some(&ok), flagged, opts), 50.0);
        let include = ApplyOptions {
            include_flagged: true,
            ..opts
        };
        assert!((corrected_value(50.0, Some(&ok), flagged, include) - 54.0).abs() < 1e-9);
        let low = stats(8.0, Confidence::Low);
        assert_eq!(
            corrected_value(50.0, Some(&low), CellFlags::default(), include),
            50.0
        );
        assert_eq!(
            corrected_value(50.0, None, CellFlags::default(), opts),
            50.0
        );
    }

    fn event(values: Vec<f64>) -> TableEvent {
        TableEvent {
            log_id: 1,
            log_name: String::new(),
            time: 0.0,
            rpm: 2500.0,
            axis_value: 80.0,
            values,
            quality: 1.0,
            reject: None,
            note: String::new(),
        }
    }

    #[test]
    fn cell_flags_follow_the_thresholds() {
        let v = |target: f64, duty: f64, fp: f64| {
            let mut v = vec![f64::NAN; 9];
            v[measure::TARGET] = target;
            v[measure::DUTY] = duty;
            v[measure::FUEL_PRESSURE_DEFICIT] = fp;
            event(v)
        };
        let calm = v(1.0, 40.0, 1.0);
        assert!(!cell_flags(5.0, &[&calm]).any());
        assert!(cell_flags(16.0, &[&calm]).large);
        let rich = v(0.82, 40.0, 1.0);
        assert!(cell_flags(-3.0, &[&rich]).leans_rich_target);
        assert!(
            !cell_flags(3.0, &[&rich]).leans_rich_target,
            "adding fuel is safe"
        );
        assert!(cell_flags(2.0, &[&v(1.0, 90.0, 0.0)]).high_duty);
        assert!(cell_flags(2.0, &[&v(1.0, 40.0, 7.0)]).low_fuel_pressure);
        // Unlogged duty / pressure never flags.
        assert!(!cell_flags(2.0, &[&v(1.0, f64::NAN, f64::NAN)]).any());
    }

    #[test]
    fn corrected_table_keeps_the_pasted_layout() {
        let d = drive(8, 5.0, |_| 0.0, 1.0, 0.0, 8);
        let (acc, _) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(false, true),
        );
        // Load down the side, highest first, as ECU software shows it.
        let text = "\t1500\t2500\t3500\r\n80\t50.0\t60.0\t70.0\r\n40\t30.0\t40.0\t50.0\r\n";
        let grid = parse_table(text).unwrap();
        assert!(!guess_load_across_top(&grid));
        let layout = PastedLayout::default();
        let (out, s) =
            corrected_table(&acc, &grid, LoadKind::Map, layout, ApplyOptions::default()).unwrap();
        assert_eq!(s.changed, 6);
        let lines: Vec<&str> = out.split("\r\n").collect();
        assert_eq!(lines[0], "\t1500\t2500\t3500");
        let row80: Vec<f64> = lines[1]
            .split('\t')
            .skip(1)
            .map(|v| v.parse().unwrap())
            .collect();
        for (got, base) in row80.iter().zip([50.0, 60.0, 70.0]) {
            assert!((got / base - 1.08).abs() < 0.01, "{got} vs {base}");
        }
        let row40: Vec<f64> = lines[2]
            .split('\t')
            .skip(1)
            .map(|v| v.parse().unwrap())
            .collect();
        for (got, base) in row40.iter().zip([30.0, 40.0, 50.0]) {
            assert!((got / base - 1.0).abs() < 0.01, "{got} vs {base}");
        }

        // The same table with load across the top gives the same numbers, transposed.
        let t = "\t40\t80\n1500\t30.0\t50.0\n2500\t40.0\t60.0\n3500\t50.0\t70.0\n";
        let tg = parse_table(t).unwrap();
        assert!(guess_load_across_top(&tg));
        let layout = PastedLayout {
            load_across_top: true,
            ..Default::default()
        };
        let (out_t, _) =
            corrected_table(&acc, &tg, LoadKind::Map, layout, ApplyOptions::default()).unwrap();
        let first: Vec<f64> = out_t
            .lines()
            .nth(1)
            .unwrap()
            .split('\t')
            .skip(1)
            .map(|v| v.parse().unwrap())
            .collect();
        assert!((first[0] - row40[0]).abs() < 1e-9 && (first[1] - row80[0]).abs() < 1e-9);

        // A table on other breakpoints is refused, not resampled.
        let other = parse_table("\t1000\t2000\n40\t1\t2\n80\t3\t4\n").unwrap();
        assert!(
            corrected_table(
                &acc,
                &other,
                LoadKind::Map,
                PastedLayout::default(),
                ApplyOptions::default()
            )
            .is_err()
        );
    }

    #[test]
    fn correction_tsv_is_multipliers_highest_load_first() {
        let d = drive(8, 5.0, |_| 0.0, 1.0, 0.0, 9);
        let (acc, _) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(false, true),
        );
        let (tsv, stats) = correction_tsv(&acc, false, ApplyOptions::default());
        assert_eq!(stats.flagged_kept, 0);
        let lines: Vec<&str> = tsv.lines().collect();
        assert_eq!(lines[0], "\t1500\t2500\t3500");
        assert!(lines[1].starts_with("80\t1.08"), "{tsv}");
        assert!(
            lines[2].starts_with("40\t1.00") || lines[2].starts_with("40\t0.99"),
            "{tsv}"
        );
    }

    /// D2: *Copy correction* applies *Apply %* and keeps a flagged cell at 1.000 unless
    /// *Include flagged cells* is on.
    #[test]
    fn correction_tsv_applies_the_fraction_and_keeps_flagged_cells() {
        // A logged trim of -12 % that does nothing to lambda: the correction is about -5 % at
        // the 80 kPa cells, whose target is richer than 0.90 (flagged: removing fuel there)
        let d = drive(8, 5.0, |_| -12.0, 1.0, 0.0, 9);
        let (acc, _) = run(
            &d,
            &FuelCorrectionGenerator::default(),
            &mapping(true, true),
        );
        let flags = grid_flags(&acc);
        let grid = acc.grid(measure::CORRECTION);
        let flagged = flags.iter().flatten().filter(|f| f.any()).count();
        assert!(flagged > 0, "the drive must give a flagged cell");
        let cells = |tsv: &str| -> Vec<Vec<String>> {
            tsv.lines()
                .skip(1)
                .map(|l| l.split('\t').skip(1).map(str::to_string).collect())
                .collect()
        };
        // Row 0 of the text is the highest load
        let top = grid.rows() - 1;
        let col = (0..grid.cols()).find(|&c| flags[top][c].any()).unwrap();
        let median = grid.cell(top, col).unwrap().median;
        assert!(median < -1.0, "{median}");

        let (tsv, stats) = correction_tsv(&acc, true, ApplyOptions::default());
        assert_eq!(cells(&tsv)[0][col], "1.000", "{tsv}");
        assert_eq!(stats.flagged_kept, flagged);

        let include = ApplyOptions {
            include_flagged: true,
            ..Default::default()
        };
        let (tsv, stats) = correction_tsv(&acc, true, include);
        assert_eq!(cells(&tsv)[0][col], format!("{:.3}", 1.0 + median / 100.0));
        assert_eq!(stats.flagged_kept, 0);

        let half = ApplyOptions {
            fraction: 0.5,
            include_flagged: true,
        };
        let (tsv, _) = correction_tsv(&acc, true, half);
        assert_eq!(
            cells(&tsv)[0][col],
            format!("{:.3}", 1.0 + 0.5 * median / 100.0)
        );
    }

    #[test]
    fn config_round_trips() {
        let g = FuelCorrectionGenerator {
            max_tps_rate: 22.0,
            trim_scale: "Percent".into(),
            trim_sign: "Negative adds fuel".into(),
            ..Default::default()
        };
        let mut h = FuelCorrectionGenerator::default();
        h.set_config(&g.get_config());
        assert_eq!(g, h);
    }
}

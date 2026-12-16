//! *Same scale* (starter views, S1-S6): in a plot with the switch on, channels with the same
//! display unit share one range, so a measured value and its target are drawn in the right
//! order. The chart and the chart export both use [`scales`].
//!
//! The chart scales every channel to 0..1 by its own range. The shared range is worked out in
//! the display unit (S2), because two raw units can have one display unit (AFR and λ, K and
//! °C). Lambda and AFR count as one unit; a lambda channel without a usable unit is read by its
//! name, then its values. The shared lambda range is cut to 0.6..1.6 λ (S3), and a value
//! outside runs along the edge of the plot.

use std::collections::HashMap;

use crate::analysis::tables::channel_map::{ChannelRole, name_fit};
use crate::analysis::tables::stats::median;
use crate::units::UnitPreferences;

const STOICH: f64 = 14.7;
/// The shared lambda range is cut to this (S3), the range the health report calls usable.
pub const LAMBDA_RANGE: (f64, f64) = (0.6, 1.6);

/// How a value is converted before it is scaled.
#[derive(Clone, Debug, PartialEq)]
pub enum Conversion {
    /// The value as the log has it.
    Raw,
    /// Into the display unit, from this source unit.
    Unit(String),
    /// Into lambda, by dividing by this (1 for lambda, 14.7 for AFR).
    Lambda(f64),
}

/// How one channel is drawn on the chart's 0..1 axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Scale {
    pub lo: f64,
    pub hi: f64,
    pub conversion: Conversion,
    /// Keep the line inside the plot: a value outside the range runs along the edge.
    pub clamp: bool,
}

impl Scale {
    /// The channel's own range, as the chart has always drawn it.
    pub fn own(range: (f64, f64)) -> Self {
        Self {
            lo: range.0,
            hi: range.1,
            conversion: Conversion::Raw,
            clamp: false,
        }
    }

    fn convert(&self, prefs: &UnitPreferences, v: f64) -> f64 {
        match &self.conversion {
            Conversion::Raw => v,
            Conversion::Unit(unit) => prefs.convert_value(v, unit).0,
            Conversion::Lambda(divisor) => v / divisor,
        }
    }

    /// `v` (raw) on the 0..1 axis. A constant channel sits at mid-height. `NaN` (no value)
    /// stays `NaN`, so the line breaks there.
    pub fn place(&self, prefs: &UnitPreferences, v: f64) -> f64 {
        if v.is_nan() {
            return f64::NAN;
        }
        let range = (self.hi - self.lo).abs();
        if range < f64::EPSILON {
            return 0.5;
        }
        let y = (self.convert(prefs, v) - self.lo) / (self.hi - self.lo);
        if self.clamp { y.clamp(0.0, 1.0) } else { y }
    }
}

/// One channel of a plot as [`scales`] sees it.
pub struct Member<'a> {
    pub name: &'a str,
    pub unit: &'a str,
    /// Raw min and max (a compare pair's union, R1); `None` for an empty channel.
    pub range: Option<(f64, f64)>,
    pub values: &'a [f64],
}

/// What a lambda or AFR channel is divided by to give lambda; `None` when it is not one.
pub fn lambda_divisor(name: &str, unit: &str, values: &[f64]) -> Option<f64> {
    let unit = unit.trim().to_lowercase();
    match unit.as_str() {
        "λ" | "lambda" | "lam" => return Some(1.0),
        "afr" | "a/f" | ":1" | "afr:1" => return Some(STOICH),
        // A unit that says nothing about the mixture: the Speeduino-type log gives AFR the
        // unit `O2`, and its target none.
        "" | "o2" | "ratio" => {}
        _ => return None,
    }
    let lambda_name =
        name_fit(ChannelRole::Lambda, name) > 0 || name_fit(ChannelRole::LambdaTarget, name) > 40;
    if !lambda_name {
        return None;
    }
    let m = sampled_median(values)?;
    let lower = name.to_lowercase();
    let divisor = if lower.contains("afr") || lower.contains("a/f") {
        STOICH
    } else if lower.contains("lambda") || lower.contains('λ') {
        1.0
    } else if m > 5.0 {
        STOICH
    } else {
        1.0
    };
    // The name alone is not enough: a computed `Lambda Delta` or a `Lambda 1 Temp` has no unit
    // either, and would press the real lambda flat.
    (0.4..=6.0).contains(&(m / divisor)).then_some(divisor)
}

/// The median of every 1 in `step` values, so a long log costs little on every frame.
fn sampled_median(values: &[f64]) -> Option<f64> {
    let step = (values.len() / 4000).max(1);
    let sample: Vec<f64> = values
        .iter()
        .step_by(step)
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    median(&sample)
}

/// The scale of each member. With `same` off, or for a member alone in its unit, it is the
/// member's own range, so nothing changes for plots without the switch.
pub fn scales(members: &[Member], same: bool, prefs: &UnitPreferences) -> Vec<Scale> {
    let own: Vec<Scale> = members
        .iter()
        .map(|m| Scale::own(m.range.unwrap_or((0.0, 1.0))))
        .collect();
    if !same {
        return own;
    }
    // The unit each member is drawn in, and how it gets there.
    let keyed: Vec<Option<(String, Conversion)>> = members
        .iter()
        .map(|m| {
            if let Some(divisor) = lambda_divisor(m.name, m.unit, m.values) {
                return Some(("λ".to_string(), Conversion::Lambda(divisor)));
            }
            let unit = m.unit.trim();
            if unit.is_empty() {
                return None;
            }
            let display = prefs.convert_value(0.0, unit).1.to_string();
            Some((display, Conversion::Unit(unit.to_string())))
        })
        .collect();
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, key) in keyed.iter().enumerate() {
        if let Some((unit, _)) = key
            && members[i].range.is_some()
        {
            groups.entry(unit.as_str()).or_default().push(i);
        }
    }
    let mut out = own;
    for (unit, idx) in groups {
        if idx.len() < 2 {
            continue;
        }
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &i in &idx {
            let (Some((_, conversion)), Some((a, b))) = (&keyed[i], members[i].range) else {
                continue;
            };
            let probe = Scale {
                lo: 0.0,
                hi: 1.0,
                conversion: conversion.clone(),
                clamp: false,
            };
            // Converting both ends works for every conversion the app has: each is monotone
            // over the values a log holds (L/100km to mpg turns the order round).
            for v in [probe.convert(prefs, a), probe.convert(prefs, b)] {
                if v.is_finite() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        if lo > hi {
            continue;
        }
        // Cut only a group that reads like petrol lambda: an E85 or methanol car logging true
        // AFR reads far below 0.6 when divided by 14.7, and the cut would flatten all of it.
        let medians: Vec<f64> = idx
            .iter()
            .filter_map(|&i| match &keyed[i] {
                Some((_, Conversion::Lambda(d))) => {
                    sampled_median(members[i].values).map(|m| m / d)
                }
                _ => None,
            })
            .collect();
        let petrol = median(&medians).is_some_and(|m| (0.7..=1.4).contains(&m));
        if unit == "λ" && petrol {
            let (a, b) = LAMBDA_RANGE;
            (lo, hi) = (lo.max(a), hi.min(b));
            if lo >= hi {
                (lo, hi) = LAMBDA_RANGE;
            }
        }
        for &i in &idx {
            if let Some((_, conversion)) = &keyed[i] {
                out[i] = Scale {
                    lo,
                    hi,
                    conversion: conversion.clone(),
                    clamp: true,
                };
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::TemperatureUnit;

    fn member<'a>(name: &'a str, unit: &'a str, values: &'a [f64]) -> Member<'a> {
        let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        Member {
            name,
            unit,
            range: Some((lo, hi)),
            values,
        }
    }

    /// The order of two lines at each point matches the order of the values.
    fn order_kept(a: &[f64], b: &[f64], sa: &Scale, sb: &Scale, p: &UnitPreferences) -> bool {
        a.iter().zip(b).all(|(&x, &y)| {
            let (lx, ly) = (sa.place(p, x), sb.place(p, y));
            let (vx, vy) = (sa.convert(p, x), sb.convert(p, y));
            (vx - vy).abs() < 1e-9 || (vx > vy) == (lx > ly) || lx == ly
        })
    }

    #[test]
    fn off_draws_each_channel_on_its_own_range() {
        let p = UnitPreferences::default();
        let a = [0.8, 1.2];
        let b = [0.9, 1.0];
        let m = [member("Lambda", "λ", &a), member("Target Lambda", "λ", &b)];
        let s = scales(&m, false, &p);
        assert_eq!(s[0], Scale::own((0.8, 1.2)));
        assert_eq!(s[1], Scale::own((0.9, 1.0)));
    }

    #[test]
    fn lambda_and_its_target_share_one_range() {
        let p = UnitPreferences::default();
        // Measured 0.94 (13.8 AFR) is leaner than the target 0.83 (12.2 AFR); own ranges drew
        // the target above it.
        let measured = [0.7, 0.94, 1.2, 4.98];
        let target = [0.75, 0.83, 1.0, 1.0];
        let m = [
            member("Wideband O2 1", "λ", &measured),
            member("Target Lambda", "λ", &target),
        ];
        let own = scales(&m, false, &p);
        assert!(own[0].place(&p, 0.94) < own[1].place(&p, 0.83));
        let s = scales(&m, true, &p);
        assert_eq!((s[0].lo, s[0].hi), (0.7, 1.6), "cut to 1.6 at the top");
        assert_eq!(
            s[0],
            Scale {
                conversion: Conversion::Lambda(1.0),
                ..s[1].clone()
            }
        );
        assert!(s[0].place(&p, 0.94) > s[1].place(&p, 0.83));
        assert_eq!(s[0].place(&p, 4.98), 1.0, "free air runs along the edge");
        assert!(order_kept(&measured, &target, &s[0], &s[1], &p));
    }

    #[test]
    fn afr_and_lambda_meet_in_lambda() {
        let p = UnitPreferences::default();
        // The Speeduino-type log: AFR with the unit `O2`, its target in lambda with no unit
        let afr = [10.4, 13.0, 14.7, 17.9];
        let target = [0.85, 0.9, 1.0, 1.03];
        let m = [
            member("AFR", "O2", &afr),
            member("Lambda Target", "", &target),
        ];
        let s = scales(&m, true, &p);
        assert_eq!(s[0].conversion, Conversion::Lambda(STOICH));
        assert_eq!(s[1].conversion, Conversion::Lambda(1.0));
        assert!(order_kept(&afr, &target, &s[0], &s[1], &p));
        // 14.7 AFR and 1.0 lambda are drawn at one height
        assert!((s[0].place(&p, 14.7) - s[1].place(&p, 1.0)).abs() < 1e-12);
    }

    #[test]
    fn kelvin_and_celsius_meet_in_the_display_unit() {
        for unit in [TemperatureUnit::Celsius, TemperatureUnit::Fahrenheit] {
            let p = UnitPreferences {
                temperature: unit,
                ..Default::default()
            };
            let coolant_k = [353.15, 363.15, 373.15]; // 80, 90, 100 °C
            let air_c = [20.0, 40.0, 95.0];
            let m = [
                member("Coolant Temperature", "K", &coolant_k),
                member("Intake Air Temperature", "°C", &air_c),
            ];
            let s = scales(&m, true, &p);
            // 95 °C air sits between 90 and 100 °C coolant
            let air = s[1].place(&p, 95.0);
            assert!(s[0].place(&p, 363.15) < air && air < s[0].place(&p, 373.15));
            assert!(order_kept(&coolant_k, &air_c, &s[0], &s[1], &p));
        }
    }

    #[test]
    fn different_units_and_a_channel_alone_keep_their_own_range() {
        let p = UnitPreferences::default();
        let rpm = [900.0, 6000.0];
        let speed = [0.0, 120.0];
        let duty = [5.0, 60.0];
        let m = [
            member("RPM", "RPM", &rpm),
            member("Vehicle Speed", "km/h", &speed),
            member("Injector Duty", "", &duty),
        ];
        let s = scales(&m, true, &p);
        assert_eq!(s[0], Scale::own((900.0, 6000.0)));
        assert_eq!(s[1], Scale::own((0.0, 120.0)));
        assert_eq!(s[2], Scale::own((5.0, 60.0)));
    }

    #[test]
    fn a_unitless_channel_needs_lambda_values_too() {
        assert_eq!(lambda_divisor("Lambda Delta", "", &[-0.1, 0.0, 0.1]), None);
        assert_eq!(
            lambda_divisor("Lambda 1 Temp", "", &[700.0, 750.0, 800.0]),
            None
        );
        assert_eq!(lambda_divisor("Lambda 1", "", &[0.8, 0.9, 1.1]), Some(1.0));
    }

    #[test]
    fn true_afr_on_e85_is_not_cut_to_petrol_lambda() {
        let p = UnitPreferences::default();
        let afr = [6.0, 7.0, 8.0, 9.8];
        let target = [7.0, 7.5, 9.0, 9.8];
        let m = [
            member("AFR", "AFR", &afr),
            member("AFR Target", "AFR", &target),
        ];
        let s = scales(&m, true, &p);
        assert!((s[0].lo - 6.0 / STOICH).abs() < 1e-12, "not cut at 0.6");
        assert!(s[0].place(&p, 7.0) > 0.0 && s[0].place(&p, 7.0) < 1.0);
        assert!(order_kept(&afr, &target, &s[0], &s[1], &p));
    }

    #[test]
    fn a_voltage_or_a_throttle_target_is_not_lambda() {
        assert_eq!(lambda_divisor("O2 Sensor", "V", &[0.1, 0.9]), None);
        assert_eq!(
            lambda_divisor("E-Throttle 1 Target", "", &[10.0, 20.0]),
            None
        );
        assert_eq!(lambda_divisor("O2", "", &[13.0, 14.7, 15.0]), Some(STOICH));
        assert_eq!(lambda_divisor("O2", "", &[0.9, 1.0, 1.1]), Some(1.0));
    }
}

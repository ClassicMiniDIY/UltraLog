//! Pull finder and virtual dyno: full-throttle pulls in a log, and the wheel power they needed.
//! Design: `docs/plans/2026-12-15-pull-finder-virtual-dyno.md`. No UI here; see `ui::pulls`.
//!
//! Power comes from RPM and one speed-to-RPM ratio per gear. The speed channel only gives that
//! ratio: in real logs it updates far less often than RPM (2 Hz against 20 Hz in a Haltech dyno
//! session), and its slope is then mostly noise.

use super::tables::events::mask_invalid;
use super::tables::stats::{median, update_instants};
use crate::expression::window::{rate, smooth};

/// The channels of one log. Every slice has one value per time.
#[derive(Clone, Copy, Default)]
pub struct PullChannels<'a> {
    pub times: &'a [f64],
    pub rpm: &'a [f64],
    pub throttle: Option<&'a [f64]>,
    pub speed: Option<&'a [f64]>,
    /// Metres per second in one unit of `speed`.
    pub speed_to_mps: f64,
    pub gear: Option<&'a [f64]>,
    /// Fuel or ignition cut; anything but 0 is a cut.
    pub cuts: [Option<&'a [f64]>; 2],
}

/// One full-throttle pull.
#[derive(Clone, Debug, PartialEq)]
pub struct Pull {
    /// First and last record.
    pub first: usize,
    pub last: usize,
    pub start: f64,
    pub end: f64,
    pub rpm_from: f64,
    pub rpm_to: f64,
    /// Speed per engine speed in metres per radian, of this pull alone.
    pub ratio: Option<f64>,
    /// Index into [`Found::gears`].
    pub gear: Option<usize>,
    /// The most common value of the log's own gear channel. Shown, never used.
    pub logged_gear: Option<i64>,
    /// The ratio is not steady, so the pull gives no power.
    pub slip: bool,
}

/// Pulls of one log.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub pulls: Vec<Pull>,
    /// Metres per radian of each gear, lowest gear first: the median of its steady pulls.
    pub gears: Vec<f64>,
    /// The throttle that counted as full; `None` when the log has no throttle channel.
    pub threshold: Option<f64>,
    /// The highest throttle held, when it is too low for full-throttle running.
    pub never_full: Option<f64>,
    /// The highest throttle held; `None` when the log has no throttle channel.
    pub top_throttle: Option<f64>,
    /// The longest run that looked like a pull and was not kept, because it was too short or
    /// gained too little RPM: its seconds and the RPM it gained. "No pull found" says so.
    pub longest_rejected: Option<(f64, f64)>,
}

/// The least a run must last (seconds) and gain (RPM) to be a pull.
pub fn pull_minimums(has_throttle: bool) -> (f64, f64) {
    let gain = if has_throttle {
        MIN_GAIN
    } else {
        MIN_GAIN_NO_THROTTLE
    };
    (MIN_S, gain)
}

const HELD_S: f64 = 0.5;
const MIN_FULL: f64 = 60.0;
const MIN_RPM: f64 = 1000.0;
const MIN_RISE: f64 = 50.0;
const MIN_S: f64 = 1.5;
const MIN_GAIN: f64 = 800.0;
const MIN_GAIN_NO_THROTTLE: f64 = 1500.0;
/// Throttle still opening: no power from this much of the start.
const OPENING_S: f64 = 0.3;
const SAME_GEAR: f64 = 0.04;
const MAX_DRIFT: f64 = 0.03;
const MAX_PART_OFF: f64 = 0.05;
/// One speed reading further off than this is slip.
const MAX_ONE_OFF: f64 = 0.08;
/// RPM rising this many times faster than usual in the pull is wheelspin or clutch slip.
const MAX_JUMP: f64 = 6.0;

/// The highest level `values` stays at or above for [`HELD_S`].
fn highest_held(times: &[f64], values: &[f64]) -> Option<f64> {
    let finite = values.iter().copied().filter(|v| v.is_finite());
    let (mut lo, mut hi) = finite.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    if lo > hi {
        return None;
    }
    let held = |level: f64| {
        let mut since = None;
        times.iter().zip(values).any(|(&t, &v)| {
            if v >= level {
                t - *since.get_or_insert(t) >= HELD_S
            } else {
                since = None;
                false
            }
        })
    };
    if held(hi) {
        return Some(hi);
    }
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if held(mid) { lo = mid } else { hi = mid }
    }
    Some(lo)
}

/// Median of each value and its neighbours: a one-sample spike disappears.
fn despike(values: &[f64]) -> Vec<f64> {
    let n = values.len();
    (0..n)
        .map(|i| {
            let (a, b, c) = (
                values[i.saturating_sub(1)],
                values[i],
                values[(i + 1).min(n - 1)],
            );
            a.max(b).min(a.min(b).max(c))
        })
        .collect()
}

/// A throttle written as 0 to 1 instead of percent.
fn is_fraction(throttle: &[f64]) -> bool {
    let finite = throttle.iter().copied().filter(|v| v.is_finite());
    let (lo, hi) = finite.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    hi <= 1.05 && hi - lo >= 0.4
}

/// The usual time step. Steps of 0 are left out: a fast log with coarse times repeats them.
fn time_step(times: &[f64]) -> Option<f64> {
    let steps: Vec<f64> = times
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|d| *d > 0.0)
        .collect();
    median(&steps)
}

/// Find the pulls. `threshold` overrides what counts as full throttle.
pub fn find_pulls(ch: &PullChannels, threshold: Option<f64>) -> Found {
    let n = ch.times.len();
    let mut found = Found::default();
    let Some(dt) = time_step(ch.times) else {
        return found;
    };
    if ch.rpm.len() != n || !ch.times.is_sorted() {
        return found;
    }
    let rpm = despike(&mask_invalid(ch.rpm, Some((0.0, 30_000.0))));
    let throttle = ch
        .throttle
        .filter(|v| v.len() == n)
        .map(|v| mask_invalid(v, None));
    if let Some(throttle) = &throttle {
        let held = highest_held(ch.times, throttle);
        found.top_throttle = held;
        found.threshold = threshold.or(held.map(|h| 0.9 * h));
        let full = if is_fraction(throttle) {
            0.01 * MIN_FULL
        } else {
            MIN_FULL
        };
        if threshold.is_none() && held.is_none_or(|h| h < full) {
            found.never_full = Some(held.unwrap_or(0.0));
            return found;
        }
    }
    // A cut channel that is not 0 most of the time is a setting, not a cut
    let cuts: Vec<&[f64]> = ch
        .cuts
        .iter()
        .flatten()
        .copied()
        .filter(|c| c.len() == n && median(c) == Some(0.0))
        .collect();

    let slope = rate(ch.times, &rpm, 0.5_f64.max(3.0 * dt));
    let running = |i: usize| {
        rpm[i] > MIN_RPM
            && slope[i] > MIN_RISE
            && throttle
                .as_ref()
                .zip(found.threshold)
                .is_none_or(|(t, level)| t[i] >= level)
            && cuts.iter().all(|c| c[i] == 0.0)
    };
    let bridge = 0.15_f64.max(1.5 * dt);
    let min_gain = if throttle.is_some() {
        MIN_GAIN
    } else {
        MIN_GAIN_NO_THROTTLE
    };
    let mut pulls = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    for i in 0..=n {
        if i < n && running(i) {
            match &mut run {
                // A gap in the log itself is never bridged
                Some((_, last))
                    if ch.times[i] - ch.times[*last] <= bridge + dt
                        && ch.times[i] - ch.times[i - 1] <= bridge + dt =>
                {
                    *last = i;
                    continue;
                }
                _ => {}
            }
        } else if i < n {
            continue;
        }
        if let Some((a, b)) = run.take() {
            let b = before_jump(ch.times, &rpm, dt, a, b);
            // The smoothed slope starts early and ends late: keep lowest to highest RPM
            let by_rpm = |x: &usize, y: &usize| rpm[*x].total_cmp(&rpm[*y]);
            let last = (a..=b).filter(|k| rpm[*k].is_finite()).max_by(by_rpm);
            let first = last.and_then(|l| (a..=l).filter(|k| rpm[*k].is_finite()).min_by(by_rpm));
            let size = first
                .zip(last)
                .map(|(f, l)| (ch.times[l] - ch.times[f], rpm[l] - rpm[f]));
            if let Some((seconds, gain)) = size
                && (seconds < MIN_S || gain < min_gain)
                && found.longest_rejected.is_none_or(|(s, _)| seconds > s)
            {
                found.longest_rejected = Some((seconds, gain));
            }
            if let (Some(first), Some(last)) = (first, last)
                && ch.times[last] - ch.times[first] >= MIN_S
                && rpm[last] - rpm[first] >= min_gain
            {
                pulls.push(Pull {
                    first,
                    last,
                    start: ch.times[first],
                    end: ch.times[last],
                    rpm_from: rpm[first],
                    rpm_to: rpm[last],
                    ratio: None,
                    gear: None,
                    logged_gear: ch
                        .gear
                        .filter(|g| g.len() == n)
                        .and_then(|g| most_common(&g[first..=last])),
                    slip: false,
                });
            }
        }
        if i < n {
            run = Some((i, i));
        }
    }
    found.pulls = pulls;
    find_gears(ch, &rpm, &mut found);
    found
}

/// The last record of the run `a..=b` before RPM jumps away from the car: wheelspin or a slipping
/// clutch. It can start and end between two readings of a slow speed channel, so the ratio alone
/// does not show it.
fn before_jump(times: &[f64], rpm: &[f64], dt: f64, a: usize, b: usize) -> usize {
    let window = 0.2_f64.max(3.0 * dt);
    let slope = rate(&times[a..=b], &rpm[a..=b], window);
    let Some(usual) = median(&slope) else {
        return b;
    };
    match slope.iter().position(|s| *s > MAX_JUMP * usual) {
        // The window saw the jump half its width before it came
        Some(k) => {
            let start = times[a + k] - dt;
            (a..=a + k).rev().find(|i| times[*i] <= start).unwrap_or(a)
        }
        None => b,
    }
}

fn most_common(values: &[f64]) -> Option<i64> {
    let mut counts = std::collections::BTreeMap::new();
    for v in values.iter().filter(|v| v.is_finite()) {
        *counts.entry(v.round() as i64).or_insert(0usize) += 1;
    }
    counts.into_iter().max_by_key(|(_, c)| *c).map(|(g, _)| g)
}

/// Speed over engine speed (metres per radian) wherever the speed channel updates in a pull, with
/// the speed taken to be `lag` seconds late.
fn ratios(ch: &PullChannels, rpm: &[f64], speed: &[f64], pull: &Pull, lag: f64) -> Vec<f64> {
    let first = update_instants(&speed[pull.first..=pull.last]);
    first
        .into_iter()
        .map(|k| k + pull.first)
        // The first record is not an update, only where the pull starts
        .filter(|&i| i > pull.first && ch.times[i] - lag >= pull.start)
        .filter_map(|i| {
            let engine = interpolate(ch.times, rpm, ch.times[i] - lag)? * RPM_TO_RAD;
            let r = speed[i] * ch.speed_to_mps / engine;
            (r.is_finite() && r > 0.0).then_some(r)
        })
        .collect()
}

pub const RPM_TO_RAD: f64 = std::f64::consts::PI / 30.0;

fn interpolate(times: &[f64], values: &[f64], t: f64) -> Option<f64> {
    let i = times.partition_point(|x| *x < t);
    if i == 0 {
        return (times.first() == Some(&t)).then(|| values[0]);
    }
    let (b, a) = (*times.get(i)?, times[i - 1]);
    let f = (t - a) / (b - a);
    Some(values[i - 1] + f * (values[i] - values[i - 1]))
}

/// Start, middle and end of a pull's ratios, as medians of thirds.
fn thirds(r: &[f64]) -> Option<[f64; 3]> {
    if r.len() < 4 {
        return None;
    }
    let n = r.len();
    let part = |a: usize, b: usize| median(&r[a..b]);
    let cut = n.div_ceil(3);
    Some([part(0, cut)?, part(n / 3, n - n / 3)?, part(n - cut, n)?])
}

/// Give each pull its ratio, gear and slip mark.
fn find_gears(ch: &PullChannels, rpm: &[f64], found: &mut Found) {
    let Some(speed) = ch.speed.filter(|s| s.len() == ch.times.len()) else {
        return;
    };
    let speed = mask_invalid(speed, None);
    // A speed channel that averages or filters is late, and reads low by acceleration × delay:
    // 12 % in first gear at a quarter second. The delay is one value for the log, the one that
    // makes the ratio most steady within the pulls.
    let spread = |lag: f64| {
        let drifts: Vec<f64> = found
            .pulls
            .iter()
            .filter_map(|p| {
                let [a, b, c] = thirds(&ratios(ch, rpm, &speed, p, lag))?;
                Some((c - a).abs() / b)
            })
            .collect();
        median(&drifts)
    };
    let mut lag = 0.0;
    let mut best = f64::MAX;
    for step in 0..=20 {
        let candidate = f64::from(step) * 0.05;
        if let Some(s) = spread(candidate)
            // A longer delay needs a clearly better fit
            && s < best - 0.001
        {
            (best, lag) = (s, candidate);
        }
    }
    for p in &mut found.pulls {
        let r = ratios(ch, rpm, &speed, p, lag);
        let Some([a, b, c]) = thirds(&r) else {
            continue;
        };
        p.ratio = median(&r);
        let worst = [a, b, c]
            .into_iter()
            .map(|x| (x / p.ratio.unwrap_or(b) - 1.0).abs())
            .fold(0.0, f64::max);
        let one = r.iter().map(|x| (x / b - 1.0).abs()).fold(0.0, f64::max);
        p.slip = (c - a).abs() / b > MAX_DRIFT || worst > MAX_PART_OFF || one > MAX_ONE_OFF;
    }

    // Gears from the steady pulls: neighbours in ratio order that are within 4 %
    let mut steady: Vec<f64> = found
        .pulls
        .iter()
        .filter(|p| !p.slip)
        .filter_map(|p| p.ratio)
        .collect();
    steady.sort_by(f64::total_cmp);
    let mut groups: Vec<Vec<f64>> = Vec::new();
    for r in steady {
        match groups.last_mut() {
            Some(g) if r / g[0] - 1.0 <= SAME_GEAR => g.push(r),
            _ => groups.push(vec![r]),
        }
    }
    found.gears = groups.iter().filter_map(|g| median(g)).collect();
    for p in &mut found.pulls {
        p.gear = p.ratio.and_then(|r| {
            let off = |g: &f64| (r / g - 1.0).abs();
            let (i, g) = found
                .gears
                .iter()
                .enumerate()
                .min_by(|a, b| off(a.1).total_cmp(&off(b.1)))?;
            // A slipping pull has a low ratio, so it may be further off
            (off(g) <= if p.slip { 2.0 * SAME_GEAR } else { SAME_GEAR }).then_some(i)
        });
    }
}

// ---- Power -----------------------------------------------------------------------------------

/// How much RPM one point of the power curve is fitted over. The same for every pull on a chart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Smoothing {
    Less,
    #[default]
    Normal,
    More,
}

impl Smoothing {
    pub const ALL: [Self; 3] = [Self::Less, Self::Normal, Self::More];

    pub fn span_rpm(self) -> f64 {
        match self {
            Self::Less => 700.0,
            Self::Normal => 1200.0,
            Self::More => 1800.0,
        }
    }
}

/// Outside air. Pressure in kPa, temperature in °C, humidity in %.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Weather {
    pub pressure_kpa: f64,
    pub temperature_c: f64,
    pub humidity_pct: f64,
}

impl Weather {
    /// Vapour pressure in kPa (Magnus).
    fn vapour(self) -> f64 {
        let t = self.temperature_c;
        self.humidity_pct / 100.0 * 0.61094 * (17.625 * t / (t + 243.04)).exp()
    }

    /// Air density in kg/m³.
    pub fn density(self) -> f64 {
        let kelvin = self.temperature_c + 273.15;
        let dry = self.pressure_kpa - self.vapour();
        1000.0 * (dry / (287.05 * kelvin) + self.vapour() / (461.5 * kelvin))
    }

    /// SAE J1349: to 99 kPa dry air at 25 °C.
    pub fn sae_factor(self) -> f64 {
        let dry = self.pressure_kpa - self.vapour();
        let kelvin = self.temperature_c + 273.15;
        1.18 * (99.0 / dry) * (kelvin / 298.15).sqrt() - 0.18
    }
}

/// The car's part of the calculation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Physics {
    pub mass_kg: f64,
    /// Drag area; 0 leaves out air drag.
    pub cda_m2: f64,
    pub crr: f64,
    /// Engine, flywheel and clutch inertia in kg·m².
    pub inertia: f64,
    pub weather: Option<Weather>,
    /// Multiply by the SAE J1349 factor of `weather`.
    pub sae: bool,
}

/// Wheels, tyres and shafts, as a part of the car's mass.
const ROTATING: f64 = 1.04;
const DEFAULT_DENSITY: f64 = 1.2;
const GRAVITY: f64 = 9.80665;

impl Physics {
    /// Wheel power in watts at `omega` rad/s rising by `alpha` rad/s², with `ratio` m/rad.
    pub fn watts(&self, ratio: f64, omega: f64, alpha: f64) -> f64 {
        let (v, a) = (ratio * omega, ratio * alpha);
        let mass = self.mass_kg * ROTATING + self.inertia / (ratio * ratio);
        let density = self.weather.map_or(DEFAULT_DENSITY, Weather::density);
        let drag = 0.5 * density * self.cda_m2 * v * v;
        let rolling = self.crr * self.mass_kg * GRAVITY;
        let correction = match self.weather {
            Some(w) if self.sae => w.sae_factor(),
            _ => 1.0,
        };
        (mass * a + drag + rolling) * v * correction
    }
}

/// One point of a power curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvePoint {
    pub rpm: f64,
    /// Estimated wheel power.
    pub watts: f64,
    /// Near the start or end of the pull, where the fit has data on one side only.
    pub edge: bool,
}

impl CurvePoint {
    /// Torque at engine speed in N·m.
    pub fn torque(self) -> f64 {
        self.watts / (self.rpm * RPM_TO_RAD)
    }
}

/// Why a pull has no power curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoPower {
    /// Less than two fitting windows of RPM, or too few RPM readings.
    TooShort,
    Slip,
    NoRatio,
    NoMass,
}

/// RPM step of a curve.
pub const STEP_RPM: f64 = 50.0;

/// Wheel power over RPM, in [`STEP_RPM`] steps.
pub fn power_curve(
    ch: &PullChannels,
    pull: &Pull,
    ratio: f64,
    physics: &Physics,
    smoothing: Smoothing,
) -> Result<Vec<CurvePoint>, NoPower> {
    // A hand-edited cars file can hold a gear of 0 km/h per 1000: inertia / ratio² is infinite
    if !(ratio.is_finite() && ratio > 0.0) {
        return Err(NoPower::NoRatio);
    }
    let rpm = despike(&mask_invalid(
        &ch.rpm[pull.first..=pull.last],
        Some((0.0, 30_000.0)),
    ));
    // Only where RPM really updates: held copies are not new readings
    let readings: Vec<(f64, f64)> = update_instants(&rpm)
        .into_iter()
        .map(|i| (ch.times[pull.first + i], rpm[i]))
        .filter(|(t, _)| *t >= pull.start + OPENING_S)
        .collect();
    let times: Vec<f64> = readings.iter().map(|r| r.0).collect();
    let values: Vec<f64> = readings.iter().map(|r| r.1).collect();
    let n = readings.len();
    let span = smoothing.span_rpm();
    if n < 2 * MIN_READINGS || values[n - 1] - values[0] < 2.0 * span {
        return Err(NoPower::TooShort);
    }
    // RPM noise must not decide where a window ends
    let level = smooth(&times, &values, 0.2);

    let mut points: Vec<CurvePoint> = Vec::new();
    // A 1000 Hz log does not need a fit at every reading
    for i in (0..n).step_by((n / 400).max(1)) {
        let (mut lo, mut hi) = (i, i);
        while lo > 0 && level[i] - level[lo - 1] <= span / 2.0 {
            lo -= 1;
        }
        while hi + 1 < n && level[hi + 1] - level[i] <= span / 2.0 {
            hi += 1;
        }
        let edge = lo == 0 || hi + 1 == n;
        while hi - lo + 1 < MIN_READINGS {
            lo = lo.saturating_sub(1);
            hi = (hi + 1).min(n - 1);
        }
        let Some((value, slope)) = quadratic(&times[lo..=hi], &values[lo..=hi], times[i]) else {
            continue;
        };
        if points.last().is_none_or(|p| value > p.rpm) {
            points.push(CurvePoint {
                rpm: value,
                watts: physics.watts(ratio, value * RPM_TO_RAD, slope * RPM_TO_RAD),
                edge,
            });
        }
    }
    let curve = to_steps(&points);
    if curve.len() < 2 {
        return Err(NoPower::TooShort);
    }
    Ok(curve)
}

const MIN_READINGS: usize = 5;

fn to_steps(points: &[CurvePoint]) -> Vec<CurvePoint> {
    points
        .windows(2)
        .flat_map(|w| {
            let (a, b) = (w[0], w[1]);
            let from = (a.rpm / STEP_RPM).ceil() as i64;
            let to = (b.rpm / STEP_RPM).ceil() as i64;
            (from..to).map(move |k| {
                let rpm = k as f64 * STEP_RPM;
                let f = (rpm - a.rpm) / (b.rpm - a.rpm);
                CurvePoint {
                    rpm,
                    watts: a.watts + f * (b.watts - a.watts),
                    edge: a.edge || b.edge,
                }
            })
        })
        .collect()
}

/// Least-squares quadratic through the readings: its value and slope at `at`. A straight line
/// (what `rate` fits) cuts the top off a power curve over a window wide enough for the noise.
fn quadratic(times: &[f64], values: &[f64], at: f64) -> Option<(f64, f64)> {
    let scale = (times.last()? - times.first()?).max(1e-9);
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    // Sums of x^0..x^4 and of y·x^0..x^2, with x in windows and y about its mean
    let (mut s, mut b) = ([0.0; 5], [0.0; 3]);
    for (&t, &v) in times.iter().zip(values) {
        let x = (t - at) / scale;
        let mut power = 1.0;
        for (k, sum) in s.iter_mut().enumerate() {
            *sum += power;
            if k < 3 {
                b[k] += power * (v - mean);
            }
            power *= x;
        }
    }
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let m = [[s[0], s[1], s[2]], [s[1], s[2], s[3]], [s[2], s[3], s[4]]];
    let d = det(m);
    if d.abs() < 1e-9 {
        return None;
    }
    let solve = |col: usize| {
        let mut with = m;
        for row in 0..3 {
            with[row][col] = b[row];
        }
        det(with) / d
    };
    Some((mean + solve(0), solve(1) / scale))
}

/// The highest power and the highest torque of a curve.
pub fn peaks(curve: &[CurvePoint]) -> Option<(CurvePoint, CurvePoint)> {
    let top =
        |f: fn(CurvePoint) -> f64| curve.iter().copied().max_by(|a, b| f(*a).total_cmp(&f(*b)));
    Some((top(|p| p.watts)?, top(CurvePoint::torque)?))
}

/// A channel over RPM for one pull: one point each time RPM reaches a new high.
pub fn over_rpm(ch: &PullChannels, pull: &Pull, values: &[f64]) -> Vec<[f64; 2]> {
    if values.len() != ch.times.len() {
        return Vec::new();
    }
    let range = pull.first..=pull.last;
    let rpm = despike(&mask_invalid(&ch.rpm[range.clone()], Some((0.0, 30_000.0))));
    let rpm = smooth(&ch.times[range.clone()], &rpm, 0.2);
    let mut top = f64::MIN;
    rpm.iter()
        .zip(&values[range])
        .filter(|(r, v)| {
            let new = v.is_finite() && **r > top;
            if new {
                top = **r;
            }
            new
        })
        .map(|(r, v)| [*r, *v])
        .collect()
}

/// Air pressure in kPa, whatever its unit: the ranges of kPa, mbar, bar, psi and inHg at the
/// heights people drive at do not overlap.
pub(crate) fn to_kpa(value: f64) -> Option<f64> {
    let per_unit = match value {
        v if (60.0..=110.0).contains(&v) => 1.0,
        v if (600.0..=1100.0).contains(&v) => 0.1,
        v if (0.6..=1.1).contains(&v) => 100.0,
        v if (8.7..=16.0).contains(&v) => 6.894_757,
        v if (17.7..=32.5).contains(&v) => 3.386_389,
        _ => return None,
    };
    Some(value * per_unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tables::synthetic::{SyntheticLog, Xorshift};

    const KMH: f64 = 1.0 / 3.6;

    fn car() -> Physics {
        Physics {
            mass_kg: 900.0,
            cda_m2: 0.6,
            crr: 0.015,
            inertia: 0.1,
            weather: None,
            sae: false,
        }
    }

    /// Wheel power of the simulated engine in watts: peaks near 6000 RPM.
    fn engine(rpm: f64) -> f64 {
        let x = (rpm - 6000.0) / 6000.0;
        75_000.0 * (1.0 - x * x * 1.6)
    }

    /// RPM every `1 / hz` s of a pull from 2500 to 7000 RPM that starts at 5 s, for a car with
    /// the given ratio. Throttle is 100 % during the pull; RPM falls after it.
    fn simulate(hz: f64, ratio: f64, seconds: f64) -> SyntheticLog {
        let mut s = SyntheticLog::new(hz, seconds);
        let (p, dt) = (car(), 0.0005);
        let (mut rpm, mut t) = (2500.0, 0.0);
        let (mut rpms, mut tps) = (Vec::new(), Vec::new());
        let mut done = false;
        for &at in &s.times {
            while t < at {
                t += dt;
                if t > 5.0 && !done {
                    let omega = rpm * RPM_TO_RAD;
                    // Watts are linear in the acceleration
                    let (none, one) = (p.watts(ratio, omega, 0.0), p.watts(ratio, omega, 1.0));
                    rpm += (engine(rpm) - none) / (one - none) / RPM_TO_RAD * dt;
                    done = rpm >= 7000.0;
                } else if done && rpm > 1500.0 {
                    rpm -= 1500.0 * dt;
                }
            }
            rpms.push(rpm);
            tps.push(if t > 5.0 && !done { 100.0 } else { 12.0 });
        }
        let speed = rpms.iter().map(|r| r * RPM_TO_RAD * ratio / KMH).collect();
        s.add("RPM", rpms);
        s.add("TPS", tps);
        s.add("Speed", speed);
        s
    }

    fn find(s: &SyntheticLog) -> Found {
        let (rpm, tps, speed) = (s.column("RPM"), s.column("TPS"), s.column("Speed"));
        find_pulls(&channels(s, &rpm, &tps, &speed), None)
    }

    fn channels<'a>(
        s: &'a SyntheticLog,
        rpm: &'a [f64],
        tps: &'a [f64],
        speed: &'a [f64],
    ) -> PullChannels<'a> {
        PullChannels {
            times: &s.times,
            rpm,
            throttle: Some(tps),
            speed: Some(speed),
            speed_to_mps: KMH,
            ..Default::default()
        }
    }

    fn curve(s: &SyntheticLog, pull: &Pull, ratio: f64) -> Vec<CurvePoint> {
        let (rpm, tps, speed) = (s.column("RPM"), s.column("TPS"), s.column("Speed"));
        power_curve(
            &channels(s, &rpm, &tps, &speed),
            pull,
            ratio,
            &car(),
            Smoothing::Normal,
        )
        .unwrap()
    }

    #[test]
    fn power_is_within_4_percent_at_any_log_rate() {
        for hz in [3.0, 8.0, 20.0, 50.0, 500.0] {
            let s = simulate(hz, 0.055, 40.0);
            let found = find(&s);
            assert_eq!(found.pulls.len(), 1, "{hz} Hz");
            let points = curve(&s, &found.pulls[0], 0.055);
            let middle: Vec<_> = points.iter().filter(|p| !p.edge).collect();
            assert!(middle.len() > 20, "{hz} Hz: {} points", middle.len());
            for p in middle {
                let off = (p.watts - engine(p.rpm)).abs() / 75_000.0;
                assert!(off < 0.04, "{hz} Hz, {} RPM: off by {off}", p.rpm);
            }
        }
    }

    #[test]
    fn power_survives_rpm_noise() {
        let mut s = simulate(20.0, 0.055, 40.0);
        let mut rng = Xorshift::new(7);
        let noisy: Vec<f64> = s
            .column("RPM")
            .iter()
            .map(|r| (r + 8.0 * rng.normal()).round())
            .collect();
        s.replace("RPM", noisy);
        let found = find(&s);
        let points = curve(&s, &found.pulls[0], 0.055);
        let off: Vec<f64> = points
            .iter()
            .filter(|p| !p.edge)
            .map(|p| (p.watts - engine(p.rpm)).abs() / 75_000.0)
            .collect();
        assert!(off.iter().sum::<f64>() / (off.len() as f64) < 0.03);
    }

    #[test]
    fn a_late_slow_speed_channel_gives_the_right_ratio() {
        let mut s = simulate(20.0, 0.055, 40.0);
        let truth = s.column("Speed");
        // 0.4 s late, 2 readings a second
        let late: Vec<f64> = (0..truth.len())
            .map(|i| truth[(i / 10 * 10usize).saturating_sub(8)])
            .collect();
        s.replace("Speed", late);
        let found = find(&s);
        assert!(!found.pulls[0].slip, "{:?}", found.pulls);
        assert!(
            (found.gears[0] / 0.055 - 1.0).abs() < 0.01,
            "{:?}",
            found.gears
        );
    }

    #[test]
    fn first_and_fourth_gear_show_the_same_power() {
        for ratio in [0.02, 0.055] {
            let s = simulate(50.0, ratio, 40.0);
            let found = find(&s);
            let points = curve(&s, &found.pulls[0], ratio);
            let at = points.iter().find(|p| p.rpm == 5000.0).unwrap();
            assert!((at.watts / engine(5000.0) - 1.0).abs() < 0.04, "{ratio}");
        }
    }

    #[test]
    fn growing_slip_is_flagged_and_steady_ratio_is_not() {
        let mut s = simulate(20.0, 0.055, 40.0);
        assert!(!find(&s).pulls[0].slip);
        let (rpm, speed) = (s.column("RPM"), s.column("Speed"));
        let slipping = rpm
            .iter()
            .zip(&speed)
            .map(|(r, v)| v * (1.0 - 0.06 * ((r - 2500.0) / 4500.0).clamp(0.0, 1.0)))
            .collect();
        s.replace("Speed", slipping);
        let found = find(&s);
        assert!(found.pulls[0].slip);
        // Nothing steady, so no gear either
        assert!(found.gears.is_empty());
    }

    #[test]
    fn a_pull_ends_where_the_wheels_spin() {
        let mut s = simulate(20.0, 0.055, 40.0);
        let mut rpm = s.column("RPM");
        let at = rpm.iter().position(|r| *r > 5000.0).unwrap();
        for (k, r) in rpm[at..at + 8].iter_mut().enumerate() {
            *r += [600.0, 1300.0, 1600.0, 1700.0, 1500.0, 1000.0, 500.0, 200.0][k];
        }
        s.replace("RPM", rpm);
        let found = find(&s);
        let last = found.pulls[0].rpm_to;
        assert!((4600.0..=5050.0).contains(&last), "{last}");
    }

    #[test]
    fn a_lift_and_a_cut_end_a_pull_and_a_missing_sample_does_not() {
        // One sample of a 3 Hz log without full throttle
        let mut s = simulate(3.0, 0.055, 40.0);
        let mut tps = s.column("TPS");
        let first = tps.iter().position(|t| *t > 50.0).unwrap();
        tps[first + 8] = f64::NAN;
        s.replace("TPS", tps);
        assert_eq!(find(&s).pulls.len(), 1);

        // Half a second off the throttle
        let mut s = simulate(20.0, 0.055, 40.0);
        let whole = find(&s).pulls[0].clone();
        let mut tps = s.column("TPS");
        let middle = whole.first.midpoint(whole.last);
        tps[middle..middle + 10].fill(20.0);
        s.replace("TPS", tps);
        let parts = find(&s).pulls;
        assert!(
            parts
                .iter()
                .all(|p| p.last < middle || p.first >= middle + 10)
        );
        assert!(!parts.is_empty());

        // A cut
        let s = simulate(20.0, 0.055, 40.0);
        let mut cut = vec![0.0; s.times.len()];
        cut[middle..middle + 10].fill(1.0);
        let (rpm, tps, speed) = (s.column("RPM"), s.column("TPS"), s.column("Speed"));
        let mut ch = channels(&s, &rpm, &tps, &speed);
        ch.cuts[0] = Some(&cut);
        let cut_pulls = find_pulls(&ch, None).pulls;
        assert!(
            cut_pulls
                .iter()
                .all(|p| p.last < middle || p.first >= middle + 10)
        );
        // A setting that is never 0 is not a cut
        let setting = vec![7000.0; s.times.len()];
        ch.cuts[0] = Some(&setting);
        assert_eq!(find_pulls(&ch, None).pulls, vec![whole]);
    }

    #[test]
    fn one_short_pull_in_an_hour_is_found() {
        let s = simulate(20.0, 0.03, 3600.0);
        let found = find(&s);
        assert_eq!(found.pulls.len(), 1);
        assert_eq!(found.threshold.map(f64::round), Some(90.0));
    }

    /// H1: "no pull found" can say what the scan saw.
    #[test]
    fn a_run_that_is_too_short_is_remembered() {
        // 20 Hz for 10 s; full throttle and +500 RPM for 1 s, from second 4
        let times: Vec<f64> = (0..200).map(|i| i as f64 * 0.05).collect();
        let rpm: Vec<f64> = times
            .iter()
            .map(|t| 2000.0 + 500.0 * (t - 4.0).clamp(0.0, 1.0))
            .collect();
        let tps: Vec<f64> = times
            .iter()
            .map(|t| if (4.0..=5.0).contains(t) { 100.0 } else { 20.0 })
            .collect();
        let ch = PullChannels {
            times: &times,
            rpm: &rpm,
            throttle: Some(&tps),
            speed: None,
            speed_to_mps: 1.0,
            gear: None,
            cuts: [None, None],
        };
        let found = find_pulls(&ch, None);
        assert!(found.pulls.is_empty());
        assert_eq!(found.top_throttle.map(f64::round), Some(100.0));
        let (seconds, gain) = found.longest_rejected.expect("the short run");
        let (need_s, need_gain) = pull_minimums(true);
        assert!(seconds > 0.3 && gain > 100.0, "{seconds} s, {gain} RPM");
        assert!(seconds < need_s || gain < need_gain);
        // A log with a pull keeps what it saw of the throttle too
        let s = simulate(20.0, 0.03, 3600.0);
        assert_eq!(find(&s).top_throttle.map(f64::round), Some(100.0));
    }

    #[test]
    fn a_log_without_full_throttle_says_so() {
        let mut s = simulate(20.0, 0.055, 40.0);
        s.scale("TPS", 0.4);
        let found = find(&s);
        assert!(found.pulls.is_empty());
        assert_eq!(found.never_full.map(f64::round), Some(40.0));
        // A typed threshold finds it
        let (rpm, tps, speed) = (s.column("RPM"), s.column("TPS"), s.column("Speed"));
        let by_hand = find_pulls(&channels(&s, &rpm, &tps, &speed), Some(35.0));
        assert_eq!(by_hand.pulls.len(), 1);
    }

    #[test]
    fn a_short_pull_gives_no_power() {
        let s = simulate(20.0, 0.055, 40.0);
        let mut pull = find(&s).pulls[0].clone();
        pull.last = pull.first.midpoint(pull.last) - 20;
        let (rpm, tps, speed) = (s.column("RPM"), s.column("TPS"), s.column("Speed"));
        let ch = channels(&s, &rpm, &tps, &speed);
        assert_eq!(
            power_curve(&ch, &pull, 0.055, &car(), Smoothing::More),
            Err(NoPower::TooShort)
        );
    }

    #[test]
    fn coarse_times_and_a_throttle_of_0_to_1_are_read() {
        let mut s = simulate(20.0, 0.055, 40.0);
        s.times
            .iter_mut()
            .for_each(|t| *t = (*t * 10.0).floor() / 10.0);
        s.scale("TPS", 0.01);
        let found = find(&s);
        assert_eq!(found.pulls.len(), 1);
        let points = curve(&s, &found.pulls[0], 0.055);
        let at = points.iter().find(|p| p.rpm == 5000.0).unwrap();
        assert!((at.watts / engine(5000.0) - 1.0).abs() < 0.05, "{at:?}");
    }

    #[test]
    fn the_power_formula_gives_figures_worked_out_by_hand() {
        // 100 km/h and 2 m/s² in a gear of 0.055 m/rad:
        // mass 900 × 1.04 + 0.1 / 0.055² = 969.06 kg, so 1938.1 N to accelerate,
        // 0.015 × 900 × 9.80665 = 132.4 N rolling, 0.5 × 1.2 × 0.6 × 27.778² = 277.8 N drag
        let v = 100.0 / 3.6;
        let watts = car().watts(0.055, v / 0.055, 2.0 / 0.055);
        assert!((watts - 2348.3 * v).abs() < 10.0, "{watts}");
    }

    #[test]
    fn weather_figures() {
        let standard = Weather {
            pressure_kpa: 99.0,
            temperature_c: 25.0,
            humidity_pct: 0.0,
        };
        assert!((standard.sae_factor() - 1.0).abs() < 1e-9);
        assert!((standard.density() - 1.157).abs() < 0.001);
        let hot = Weather {
            temperature_c: 55.0,
            ..standard
        };
        assert!((hot.sae_factor() - 1.058).abs() < 0.001);
        // Humid air is lighter and makes less power
        let humid = Weather {
            humidity_pct: 100.0,
            ..standard
        };
        assert!(humid.density() < standard.density());
        assert!(humid.sae_factor() > standard.sae_factor());
    }

    #[test]
    fn damaged_input_does_not_panic() {
        let nan = vec![f64::NAN; 40];
        let times: Vec<f64> = (0..40).map(|i| i as f64 * 0.1).collect();
        for (t, rpm) in [(&times[..], &nan[..]), (&[], &[]), (&times[..5], &nan[..])] {
            let ch = PullChannels {
                times: t,
                rpm,
                throttle: Some(&nan),
                ..Default::default()
            };
            assert!(find_pulls(&ch, None).pulls.is_empty());
        }
    }
}

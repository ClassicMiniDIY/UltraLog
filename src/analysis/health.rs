//! The log health report: checks that run on every log after it opens.
//!
//! A finding is evidence (channel, limit, worst value, places), never a verdict on the engine. A
//! check that has no usable channel says so, because "nothing found" and "not looked at" are not
//! the same. Design: `docs/plans/2026-12-15-log-health-report.md` (H1-H6, U1-U3, C1-C10).

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use serde::{Deserialize, Serialize};

use super::pulls::to_kpa;
use super::tables::channel_map::{ChannelRole, name_candidates};
use super::tables::fuel_correction::{to_celsius, to_lambda};
use super::tables::stats::{effective_update_interval, median, percentile};
use crate::find::{Place, places};
use crate::json_library::{JsonLibrary, LibraryItem};
use crate::parsers::types::{Log, Meta};
use crate::state::LoadedFile;

const STOICH: f64 = 14.7;
const ATMOSPHERE_KPA: f64 = 101.325;
/// The engine runs above this, or above half its idle speed.
const CRANKING_RPM: f64 = 400.0;
const LOAD_RPM: f64 = 1500.0;
/// Under load: MAP as a share of the outside pressure, or pedal / throttle in %.
const LOAD_MAP: f64 = 0.9;
const LOAD_THROTTLE: f64 = 70.0;
/// The load must last this long before its lambda counts.
const LOAD_HOLD_S: f64 = 0.5;
/// Leaner than this is a sensor out of range, not a mixture.
const LAMBDA_MAX: f64 = 1.6;
const LAMBDA_OFF_SCALE: f64 = 2.0;
pub const LEAN_WITHOUT_TARGET: f64 = 1.05;
/// A coolant this many °C under the limit is a note, and a battery this many V above its limit.
pub const COOLANT_WARM: f64 = 5.0;
pub const BATTERY_LOWISH: f64 = 0.5;
/// Middle lambda under load above this: diesel or lean-burn.
const LEAN_BURN: f64 = 1.1;
/// A lambda that stays within this is not a working sensor.
const LAMBDA_STILL: f64 = 0.006;

/// The limits the user can change, in these units whatever the display units are.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// % above the target.
    pub lean_pct: f64,
    pub duty_pct: f64,
    /// % below the usual pressure.
    pub fuel_pressure_pct: f64,
    pub knock_deg: f64,
    pub coolant_c: f64,
    pub battery_low_v: f64,
    pub battery_high_v: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            lean_pct: 10.0,
            duty_pct: 85.0,
            fuel_pressure_pct: 10.0,
            knock_deg: 3.0,
            coolant_c: 110.0,
            battery_low_v: 12.0,
            battery_high_v: 15.5,
        }
    }
}

/// The channels picked by hand for one log; an empty name means none.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HealthSetup {
    pub name: String,
    pub channels: BTreeMap<ChannelRole, String>,
}

impl LibraryItem for HealthSetup {
    const FILE_NAME: &'static str = "health.json";
    const LIST_KEY: &'static str = "setup";
    const CURRENT_VERSION: u32 = 1;
    const WHAT: &'static str = "health report settings";

    fn name(&self) -> &str {
        &self.name
    }
}

pub type HealthSetupFile = JsonLibrary<HealthSetup>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Check {
    Lean,
    Duty,
    FuelPressure,
    Knock,
    Coolant,
    Battery,
    Trigger,
    Sensor,
    Lamp,
}

impl Check {
    pub const ALL: [Check; 9] = [
        Check::Lean,
        Check::Duty,
        Check::FuelPressure,
        Check::Knock,
        Check::Coolant,
        Check::Battery,
        Check::Trigger,
        Check::Sensor,
        Check::Lamp,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Check::Lean => "lean_under_load",
            Check::Duty => "injector_duty",
            Check::FuelPressure => "fuel_pressure",
            Check::Knock => "knock",
            Check::Coolant => "coolant",
            Check::Battery => "battery",
            Check::Trigger => "trigger_errors",
            Check::Sensor => "sensor_reading",
            Check::Lamp => "warning_lamp",
        }
    }
}

/// The channels the report reads, in the order of the pickers.
pub const ROLES: [ChannelRole; 18] = [
    ChannelRole::Rpm,
    ChannelRole::Map,
    ChannelRole::AcceleratorPedal,
    ChannelRole::Tps,
    ChannelRole::Barometer,
    ChannelRole::Lambda,
    ChannelRole::LambdaTarget,
    ChannelRole::FuelCut,
    ChannelRole::CutActive,
    ChannelRole::InjectorDuty,
    ChannelRole::FuelPressure,
    ChannelRole::FuelPressureExpected,
    ChannelRole::CoolantTemp,
    ChannelRole::Battery,
    ChannelRole::KnockCount,
    ChannelRole::KnockRetard,
    ChannelRole::TriggerErrors,
    ChannelRole::WarningLamp,
];

/// What was found. The value in [`Finding::worst`] depends on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// % leaner than the target.
    LeanOfTarget,
    /// Lambda, for a log without a target.
    Lean,
    /// %
    Duty,
    /// % below the usual pressure.
    FuelPressureLow,
    /// Knock events counted by the ECU.
    KnockCounted,
    /// Degrees taken out.
    KnockRetard,
    /// °C
    CoolantHot,
    CoolantWarm,
    /// V
    BatteryLow,
    BatteryLowish,
    BatteryHigh,
    /// Errors counted with the engine running, and while cranking.
    TriggerErrors,
    TriggerErrorsCranking,
    /// Seconds of the longest stretch.
    NoReading,
    /// A wideband at the start of a recording: it may still be warming up.
    NoReadingAtStart,
    LampOn,
    /// Seconds of the longest gap.
    Gaps,
    /// Number of recordings.
    Recordings,
    TimeUnitAssumed,
    /// Seconds in all.
    LambdaOffScale,
    LambdaStill,
    /// Readings per second.
    LambdaSlow,
}

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Kind::LeanOfTarget => "lean_target",
            Kind::Lean => "lean",
            Kind::Duty => "duty",
            Kind::FuelPressureLow => "fuel_pressure",
            Kind::KnockCounted => "knock_count",
            Kind::KnockRetard => "knock_retard",
            Kind::CoolantHot => "coolant_hot",
            Kind::CoolantWarm => "coolant_warm",
            Kind::BatteryLow => "battery_low",
            Kind::BatteryLowish => "battery_lowish",
            Kind::BatteryHigh => "battery_high",
            Kind::TriggerErrors => "trigger",
            Kind::TriggerErrorsCranking => "trigger_cranking",
            Kind::NoReading => "no_reading",
            Kind::NoReadingAtStart => "no_reading_start",
            Kind::LampOn => "lamp",
            Kind::Gaps => "gaps",
            Kind::Recordings => "recordings",
            Kind::TimeUnitAssumed => "time_unit",
            Kind::LambdaOffScale => "lambda_off_scale",
            Kind::LambdaStill => "lambda_still",
            Kind::LambdaSlow => "lambda_slow",
        }
    }

    /// The check it belongs to; `None` for a remark on the log itself.
    pub fn check(self) -> Option<Check> {
        Some(match self {
            Kind::LeanOfTarget | Kind::Lean => Check::Lean,
            Kind::Duty => Check::Duty,
            Kind::FuelPressureLow => Check::FuelPressure,
            Kind::KnockCounted | Kind::KnockRetard => Check::Knock,
            Kind::CoolantHot | Kind::CoolantWarm => Check::Coolant,
            Kind::BatteryLow | Kind::BatteryLowish | Kind::BatteryHigh => Check::Battery,
            Kind::TriggerErrors | Kind::TriggerErrorsCranking => Check::Trigger,
            Kind::NoReading | Kind::NoReadingAtStart => Check::Sensor,
            Kind::LampOn => Check::Lamp,
            _ => return None,
        })
    }

    /// Shown in the report only, not counted on the file card.
    pub fn is_note(self) -> bool {
        self.check().is_none()
            || matches!(
                self,
                Kind::CoolantWarm | Kind::BatteryLowish | Kind::NoReadingAtStart
            )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub kind: Kind,
    pub channel: Option<String>,
    /// Where, in time order. Empty for a remark on the whole log.
    pub places: Vec<Place>,
    /// The worst value of every place.
    pub values: Vec<f64>,
    pub worst: f64,
    /// Seconds of all places together.
    pub total_s: f64,
    /// The channels to look at.
    pub shown: Vec<String>,
}

/// Why a check could not run.
#[derive(Clone, Debug, PartialEq)]
pub enum Reason {
    NoChannel(ChannelRole),
    /// One value for the whole log.
    Constant(String),
    /// The values do not fit what the channel should hold.
    Implausible(String),
    LambdaStill(String),
    NeverRunning,
    NeverUnderLoad,
    LeanBurn,
    /// Measured and expected fuel pressure are too far apart all the time.
    OffsetTooLarge,
    /// The file does not say where a sensor had no reading.
    FormatHasNoMarks,
}

impl Reason {
    /// A stable id, for MCP.
    pub fn id(&self) -> &'static str {
        match self {
            Self::NoChannel(_) => "no_channel",
            Self::Constant(_) => "constant",
            Self::Implausible(_) => "implausible",
            Self::LambdaStill(_) => "lambda_still",
            Self::NeverRunning => "never_running",
            Self::NeverUnderLoad => "never_under_load",
            Self::LeanBurn => "lean_burn",
            Self::OffsetTooLarge => "offset_too_large",
            Self::FormatHasNoMarks => "format_has_no_marks",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Checks first, notes after them.
    pub findings: Vec<Finding>,
    /// Checks that ran.
    pub ran: Vec<Check>,
    pub not_run: Vec<(Check, Reason)>,
    /// The channel used for each role; the first one where several are read.
    pub channels: BTreeMap<ChannelRole, String>,
}

impl Report {
    /// Findings that count on the file card.
    pub fn to_check(&self) -> usize {
        self.findings.iter().filter(|f| !f.kind.is_note()).count()
    }
}

/// A channel as the checks see it.
#[derive(Clone)]
struct Column<'a> {
    name: String,
    index: usize,
    unit: String,
    values: &'a [f64],
}

/// The log with what all checks need.
struct Ctx<'a> {
    log: &'a Log,
    times: &'a [f64],
    custom: &'a HashMap<String, String>,
    setup: &'a HealthSetup,
    recordings: Vec<Range<usize>>,
    /// The recordings, cut at gaps as well.
    segments: Vec<Range<usize>>,
    /// Seconds the engine has been running at each record; below 0 when it is not. Infinite in a
    /// recording that starts with a running engine.
    running: Vec<f64>,
    rpm: Vec<f64>,
}

impl<'a> Ctx<'a> {
    /// The channels for a role: the user's pick, else those that fit by name. Columns that are
    /// not one value per record are left out.
    fn named(&self, role: ChannelRole) -> Vec<Column<'a>> {
        let names: Vec<String> = match self.setup.channels.get(&role) {
            Some(name) if name.is_empty() => return Vec::new(),
            Some(name) if self.log.channels.iter().any(|c| c.name() == *name) => {
                vec![name.clone()]
            }
            _ => name_candidates(self.log, role, Some(self.custom))
                .into_iter()
                .map(|c| c.channel)
                .collect(),
        };
        names
            .into_iter()
            .filter_map(|name| {
                let index = self.log.channels.iter().position(|c| c.name() == name)?;
                let values = self.log.channel(index)?;
                (values.len() == self.times.len()).then(|| Column {
                    unit: self.log.channels[index].unit().trim().to_string(),
                    name,
                    index,
                    values,
                })
            })
            .collect()
    }

    /// The best channel for a role whose values `fit`, or why there is none.
    fn best(
        &self,
        role: ChannelRole,
        fit: impl Fn(&Column<'a>) -> Result<(), Reason>,
    ) -> Result<Column<'a>, Reason> {
        let mut why = Reason::NoChannel(role);
        for (i, c) in self.named(role).into_iter().enumerate() {
            let result = if constant(c.values) {
                Err(Reason::Constant(c.name.clone()))
            } else {
                fit(&c)
            };
            match result {
                Ok(()) => return Ok(c),
                Err(e) if i == 0 => why = e,
                Err(_) => {}
            }
        }
        Err(why)
    }

    /// Runs of `hit` that last `min_s`, not across a recording's end or a gap.
    fn runs(&self, min_s: f64, hit: impl Fn(usize) -> bool) -> Vec<Place> {
        let mut out = Vec::new();
        for s in &self.segments {
            let hits: Vec<bool> = s.clone().map(&hit).collect();
            out.extend(
                places(&hits)
                    .into_iter()
                    .map(|p| Place {
                        first: p.first + s.start,
                        last: p.last + s.start,
                    })
                    .filter(|p| self.seconds(p) >= min_s),
            );
        }
        out
    }

    /// Whether `hit` has been true for `seconds` at each record.
    fn held(&self, seconds: f64, hit: impl Fn(usize) -> bool) -> Vec<bool> {
        let mut out = vec![false; self.times.len()];
        for s in &self.segments {
            let mut since = None;
            for i in s.clone() {
                if hit(i) {
                    let from = *since.get_or_insert(self.times[i]);
                    out[i] = self.times[i] - from >= seconds;
                } else {
                    since = None;
                }
            }
        }
        out
    }

    fn seconds(&self, p: &Place) -> f64 {
        self.times[p.last] - self.times[p.first]
    }

    /// A finding on `channel`, or `None` without a place. `value` is larger when worse.
    fn finding(
        &self,
        kind: Kind,
        channel: &str,
        places: Vec<Place>,
        value: impl Fn(usize) -> f64,
        shown: &[&str],
    ) -> Option<Finding> {
        let values: Vec<f64> = places
            .iter()
            .map(|p| {
                (p.first..=p.last)
                    .map(&value)
                    .filter(|v| v.is_finite())
                    .fold(f64::NEG_INFINITY, f64::max)
            })
            .collect();
        self.with_values(kind, channel, places, values, shown)
    }

    fn with_values(
        &self,
        kind: Kind,
        channel: &str,
        places: Vec<Place>,
        values: Vec<f64>,
        shown: &[&str],
    ) -> Option<Finding> {
        let worst = values.iter().copied().reduce(f64::max)?;
        let mut list = vec![channel.to_string()];
        list.extend(shown.iter().map(|s| s.to_string()));
        list.dedup();
        Some(Finding {
            kind,
            channel: Some(channel.to_string()),
            total_s: places.iter().map(|p| self.seconds(p)).sum(),
            places,
            values,
            worst,
            shown: list,
        })
    }

    /// The places where a counter goes up, as far as `counts` says so, with the size of the rise.
    /// Rises within a second are one place.
    fn rises(&self, counter: &[f64], counts: impl Fn(usize) -> bool) -> (Vec<Place>, Vec<f64>) {
        let (mut at, mut size): (Vec<Place>, Vec<f64>) = Default::default();
        for s in &self.segments {
            let before = at.len();
            for i in s.clone().skip(1) {
                let rise = counter[i] - counter[i - 1];
                if rise <= 0.0 || !rise.is_finite() || !counts(i) {
                    continue;
                }
                match (at.len() > before).then(|| at.last_mut()).flatten() {
                    Some(p) if self.times[i] - self.times[p.last] <= 1.0 => {
                        p.last = i;
                        *size.last_mut().expect("one size per place") += rise;
                    }
                    _ => {
                        at.push(Place { first: i, last: i });
                        size.push(rise);
                    }
                }
            }
        }
        (at, size)
    }
}

fn constant(values: &[f64]) -> bool {
    let mut finite = values.iter().filter(|v| v.is_finite());
    let first = finite.next();
    first.is_none_or(|f| finite.all(|v| v == f))
}

fn fits(c: &Column, ok: bool) -> Result<(), Reason> {
    if ok {
        Ok(())
    } else {
        Err(Reason::Implausible(c.name.clone()))
    }
}

/// Seconds the engine has been running at each record (U1).
fn running_time(times: &[f64], rpm: &[f64], segments: &[Range<usize>]) -> Vec<f64> {
    let turning: Vec<f64> = rpm.iter().copied().filter(|r| *r > CRANKING_RPM).collect();
    let idle = percentile(&turning, 10.0).unwrap_or(0.0);
    // Half of the idle speed, but a log of one fast run has no idle in it
    let limit = CRANKING_RPM.max((0.5 * idle).min(700.0));
    let mut out = vec![-1.0; rpm.len()];
    for s in segments {
        let mut since = None;
        for i in s.clone() {
            if rpm[i] > limit {
                let start = if i == s.start {
                    f64::NEG_INFINITY
                } else {
                    times[i]
                };
                out[i] = times[i] - *since.get_or_insert(start);
            } else {
                since = None;
            }
        }
    }
    out
}

/// Cut the recordings at gaps: longer than a second and than five usual intervals.
pub(crate) fn cut_at_gaps(
    times: &[f64],
    recordings: &[Range<usize>],
) -> (Vec<Range<usize>>, Vec<Place>) {
    // Some loggers write several records with the same time
    let steps: Vec<f64> = times
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|s| *s > 0.0)
        .collect();
    let limit = (5.0 * median(&steps).unwrap_or(0.0)).max(1.0);
    let (mut segments, mut gaps) = (Vec::new(), Vec::new());
    for r in recordings {
        let mut start = r.start;
        for i in r.start + 1..r.end {
            if times[i] - times[i - 1] > limit {
                gaps.push(Place {
                    first: i - 1,
                    last: i,
                });
                segments.push(start..i);
                start = i;
            }
        }
        segments.push(start..r.end);
    }
    (segments, gaps)
}

/// MAP in absolute kPa, from kPa, psi, bar, mbar or inHg, gauge or absolute.
fn absolute_kpa(c: &Column) -> Option<Vec<f64>> {
    let scale = match c.unit.to_lowercase().as_str() {
        "mbar" | "hpa" => 0.1,
        "bar" => 100.0,
        u if u.contains("psi") => 6.894_757,
        u if u.contains("inhg") => 3.386_389,
        _ => 1.0,
    };
    let low = percentile(c.values, 5.0)? * scale;
    let high = percentile(c.values, 99.0)? * scale;
    // A vacuum below zero: gauge pressure
    let offset = if low < -0.05 * ATMOSPHERE_KPA {
        ATMOSPHERE_KPA
    } else {
        0.0
    };
    ((5.0..=600.0).contains(&(high + offset)))
        .then(|| c.values.iter().map(|v| v * scale + offset).collect())
}

/// Throttle or pedal in %, also when the log has it from 0 to 1.
fn percent_open(c: &Column) -> Option<Vec<f64>> {
    let high = percentile(c.values, 99.9)?;
    let scale = if high <= 1.1 && c.unit != "%" {
        100.0
    } else {
        1.0
    };
    (high * scale <= 130.0).then(|| c.values.iter().map(|v| v * scale).collect())
}

/// Lambda from a lambda or AFR channel. AFR always becomes lambda with the same number, so a
/// comparison of two channels does not depend on the fuel.
fn lambda(values: &[f64]) -> Vec<f64> {
    to_lambda(values, STOICH).0
}

/// Run every check on a log.
pub fn run(
    file: &LoadedFile,
    setup: &HealthSetup,
    limits: &Limits,
    custom: &HashMap<String, String>,
) -> Report {
    let log = &file.log;
    let times = log.get_times_as_f64();
    let recordings = log.columns.recordings();
    let (segments, gaps) = cut_at_gaps(times, &recordings);
    let mut ctx = Ctx {
        log,
        times,
        custom,
        setup,
        recordings,
        segments,
        running: vec![-1.0; times.len()],
        rpm: vec![0.0; times.len()],
    };
    let mut report = Report::default();
    if times.is_empty() {
        return report;
    }

    // A log of a cranking engine has no usual engine speed in it
    let turns =
        |c: &Column| percentile(c.values, 99.0).is_some_and(|v| (50.0..30_000.0).contains(&v));
    let candidates = ctx.named(ChannelRole::Rpm);
    let rpm = candidates.iter().find(|c| turns(c)).cloned();
    let rpm_name = rpm.as_ref().map(|c| c.name.clone());
    if let Some(c) = &rpm {
        ctx.rpm = c.values.to_vec();
        ctx.running = running_time(times, c.values, &ctx.segments);
        report.channels.insert(ChannelRole::Rpm, c.name.clone());
    }
    // A channel that stays at 0 may have no signal, so it does not say that the engine stands
    let rpm_is_still = (rpm.is_none() && candidates.iter().all(|c| constant(c.values)))
        .then(|| candidates.first().map(|c| c.name.clone()))
        .flatten();
    let has_run = ctx.running.iter().any(|r| *r >= 0.0);
    let rpm_shown = rpm_name.as_deref().unwrap_or_default();

    let mut lambda_used = None;
    let mut notes = Vec::new();
    for check in Check::ALL {
        let outcome = if candidates.is_empty() {
            Err(Reason::NoChannel(ChannelRole::Rpm))
        } else if let Some(name) = &rpm_is_still {
            Err(Reason::Constant(name.clone()))
        } else if rpm.is_none() || (!has_run && check != Check::Trigger) {
            Err(Reason::NeverRunning)
        } else {
            match check {
                Check::Lean => lean(&ctx, limits, &mut report.channels, rpm_shown),
                Check::Duty => duty(&ctx, limits, &mut report.channels, rpm_shown),
                Check::FuelPressure => fuel_pressure(&ctx, limits, &mut report.channels),
                Check::Knock => knock(&ctx, limits, &mut report.channels, rpm_shown),
                Check::Coolant => coolant(&ctx, limits, &mut report.channels, rpm_shown),
                Check::Battery => battery(&ctx, limits, &mut report.channels, rpm_shown),
                Check::Trigger => trigger(&ctx, &mut report.channels, rpm_shown),
                Check::Sensor => sensor(&ctx, rpm_shown),
                Check::Lamp => lamp(&ctx, &mut report.channels, rpm_shown),
            }
        };
        match outcome {
            Ok(found) => {
                report.ran.push(check);
                let (note, finding): (Vec<_>, Vec<_>) =
                    found.into_iter().partition(|f| f.kind.is_note());
                report.findings.extend(finding);
                notes.extend(note);
            }
            Err(reason) => report.not_run.push((check, reason)),
        }
        if check == Check::Lean {
            lambda_used = report.channels.get(&ChannelRole::Lambda).cloned();
        }
    }
    notes.extend(about_the_log(&ctx, file, gaps, lambda_used));
    report.findings.extend(notes);
    // Also name the channel of a check that could not use it
    for role in ROLES {
        // These three say nothing when their values do not fit, so they are only named when used
        let helper = matches!(
            role,
            ChannelRole::FuelCut | ChannelRole::CutActive | ChannelRole::Barometer
        );
        if !helper
            && !report.channels.contains_key(&role)
            && let Some(c) = ctx.named(role).first()
        {
            report.channels.insert(role, c.name.clone());
        }
    }
    report
}

type Outcome = Result<Vec<Finding>, Reason>;
type Used = BTreeMap<ChannelRole, String>;

/// A lambda sensor that moves, in lambda.
fn working_lambda<'a>(ctx: &Ctx<'a>) -> Result<(Column<'a>, Vec<f64>), Reason> {
    let c = ctx.best(ChannelRole::Lambda, |c| {
        match lambda_test(c.values, &c.unit) {
            LambdaTest::Works => Ok(()),
            LambdaTest::Implausible => Err(Reason::Implausible(c.name.clone())),
            LambdaTest::Still => Err(Reason::LambdaStill(c.name.clone())),
        }
    })?;
    let l = lambda(c.values);
    Ok((c, l))
}

/// What the values of a lambda channel say about the sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LambdaTest {
    /// A lambda or AFR reading that moves.
    Works,
    /// Not lambda or AFR: a voltage, or a median outside 0.4 to 6 lambda.
    Implausible,
    /// Lambda that hardly moves: a sensor that is not ready or not connected.
    Still,
}

/// The test of a working lambda sensor, shared by the health report and the starter views.
pub fn lambda_test(values: &[f64], unit: &str) -> LambdaTest {
    let l = lambda(values);
    let mid = median(&l).filter(|_| !matches!(unit.trim(), "V" | "v" | "mV"));
    if !mid.is_some_and(|m| (0.4..=6.0).contains(&m)) {
        return LambdaTest::Implausible;
    }
    let span = percentile(&l, 98.0).zip(percentile(&l, 2.0));
    if span.is_some_and(|(a, b)| a - b < LAMBDA_STILL) {
        return LambdaTest::Still;
    }
    LambdaTest::Works
}

/// Records where the file had no reading for a channel.
fn filled(ctx: &Ctx, channel: usize) -> Vec<bool> {
    let mut out = vec![false; ctx.times.len()];
    for f in ctx.log.columns.filled() {
        if f.channel == channel {
            out[f.first..=f.last].fill(true);
        }
    }
    out
}

/// Where the engine is under load (U2), before the hold time.
fn under_load(ctx: &Ctx, used: &mut Used) -> Result<Vec<bool>, Reason> {
    let map = ctx
        .named(ChannelRole::Map)
        .into_iter()
        .filter(|c| !constant(c.values))
        .find_map(|c| absolute_kpa(&c).map(|v| (c.name, v)));
    let outside = ctx
        .named(ChannelRole::Barometer)
        .iter()
        .find_map(|c| to_kpa(median(c.values)?).map(|k| (c.name.clone(), k)));
    let open = [ChannelRole::AcceleratorPedal, ChannelRole::Tps]
        .into_iter()
        .find_map(|role| {
            ctx.named(role)
                .into_iter()
                .filter(|c| !constant(c.values))
                .find_map(|c| percent_open(&c).map(|v| (role, c.name, v)))
        });
    if map.is_none() && open.is_none() {
        return Err(Reason::NoChannel(ChannelRole::Map));
    }
    let mut cuts = Vec::new();
    for role in [ChannelRole::FuelCut, ChannelRole::CutActive] {
        // A setting that is never 0 is not a cut
        let c = ctx
            .named(role)
            .into_iter()
            .find(|c| median(c.values) == Some(0.0));
        if let Some(c) = c {
            used.insert(role, c.name.clone());
            cuts.push(c.values);
        }
    }
    let limit = LOAD_MAP * outside.as_ref().map_or(ATMOSPHERE_KPA, |(_, k)| *k);
    if let Some((name, _)) = &map {
        used.insert(ChannelRole::Map, name.clone());
    }
    if let Some((name, _)) = outside {
        used.insert(ChannelRole::Barometer, name);
    }
    if let Some((role, name, _)) = &open {
        used.insert(*role, name.clone());
    }
    Ok((0..ctx.times.len())
        .map(|i| {
            ctx.rpm[i] > LOAD_RPM
                && (map.as_ref().is_some_and(|(_, v)| v[i] >= limit)
                    || open.as_ref().is_some_and(|(_, _, v)| v[i] >= LOAD_THROTTLE))
                && cuts.iter().all(|c| c[i] == 0.0)
        })
        .collect())
}

fn lean(ctx: &Ctx, limits: &Limits, used: &mut Used, rpm: &str) -> Outcome {
    let (c, l) = working_lambda(ctx)?;
    used.insert(ChannelRole::Lambda, c.name.clone());
    let target = ctx
        .named(ChannelRole::LambdaTarget)
        .into_iter()
        .map(|t| (lambda(t.values), t.name))
        .find(|(v, _)| median(v).is_some_and(|m| (0.4..=1.6).contains(&m)));
    let load = under_load(ctx, used)?;
    let load = ctx.held(LOAD_HOLD_S, |i| load[i]);
    if !load.iter().any(|x| *x) {
        return Err(Reason::NeverUnderLoad);
    }
    let no_reading = filled(ctx, c.index);
    let usable = |i: usize| load[i] && !no_reading[i] && l[i] <= LAMBDA_MAX;
    if let Some((target, name)) = target {
        used.insert(ChannelRole::LambdaTarget, name.clone());
        let over = |i: usize| (l[i] / target[i] - 1.0) * 100.0;
        let hit = |i: usize| usable(i) && target[i] > 0.4 && over(i) > limits.lean_pct;
        let found = ctx.finding(
            Kind::LeanOfTarget,
            &c.name,
            ctx.runs(0.5, hit),
            over,
            &[&name, rpm],
        );
        return Ok(found.into_iter().collect());
    }
    let loaded: Vec<f64> = (0..l.len()).filter(|i| usable(*i)).map(|i| l[i]).collect();
    if median(&loaded).is_none_or(|m| m > LEAN_BURN) {
        return Err(Reason::LeanBurn);
    }
    let found = ctx.finding(
        Kind::Lean,
        &c.name,
        ctx.runs(0.5, |i| usable(i) && l[i] > LEAN_WITHOUT_TARGET),
        |i| l[i],
        &[rpm],
    );
    Ok(found.into_iter().collect())
}

fn duty(ctx: &Ctx, limits: &Limits, used: &mut Used, rpm: &str) -> Outcome {
    let c = ctx.best(ChannelRole::InjectorDuty, |c| {
        // Over 100 % is real (an injector that cannot close), far over it is not a duty
        let high = percentile(c.values, 99.9);
        let ok = median(c.values).is_some_and(|m| (0.0..=100.0).contains(&m));
        fits(c, ok && high.is_some_and(|h| h <= 200.0))
    })?;
    used.insert(ChannelRole::InjectorDuty, c.name.clone());
    let hit = |i: usize| ctx.running[i] >= 0.0 && c.values[i] > limits.duty_pct;
    let found = ctx.finding(
        Kind::Duty,
        &c.name,
        ctx.runs(0.1, hit),
        |i| c.values[i],
        &[rpm],
    );
    Ok(found.into_iter().collect())
}

fn fuel_pressure(ctx: &Ctx, limits: &Limits, used: &mut Used) -> Outcome {
    let c = ctx.best(ChannelRole::FuelPressure, |_| Ok(()))?;
    // A fixed expected pressure is a real one
    let e = ctx
        .named(ChannelRole::FuelPressureExpected)
        .into_iter()
        .find(|e| median(e.values).is_some_and(|m| m > 0.0))
        .ok_or(Reason::NoChannel(ChannelRole::FuelPressureExpected))?;
    let running: Vec<usize> = (0..ctx.times.len())
        .filter(|i| ctx.running[*i] >= 2.0)
        .collect();
    let diff: Vec<f64> = running
        .iter()
        .map(|i| c.values[*i] - e.values[*i])
        .collect();
    let expected: Vec<f64> = running.iter().map(|i| e.values[*i]).collect();
    let (Some(usual), Some(level)) = (median(&diff), median(&expected)) else {
        return Err(Reason::NeverRunning);
    };
    if usual.abs() > 0.2 * level {
        return Err(Reason::OffsetTooLarge);
    }
    used.insert(ChannelRole::FuelPressure, c.name.clone());
    used.insert(ChannelRole::FuelPressureExpected, e.name.clone());
    let below = |i: usize| (e.values[i] + usual - c.values[i]) / e.values[i] * 100.0;
    let hit = |i: usize| {
        ctx.running[i] >= 2.0 && e.values[i] > 0.0 && below(i) > limits.fuel_pressure_pct
    };
    let found = ctx.finding(
        Kind::FuelPressureLow,
        &c.name,
        ctx.runs(1.0, hit),
        below,
        &[&e.name],
    );
    Ok(found.into_iter().collect())
}

fn knock(ctx: &Ctx, limits: &Limits, used: &mut Used, rpm: &str) -> Outcome {
    let counters = ctx.named(ChannelRole::KnockCount);
    let retards = ctx.named(ChannelRole::KnockRetard);
    if counters.is_empty() && retards.is_empty() {
        return Err(Reason::NoChannel(ChannelRole::KnockCount));
    }
    // The sensor also hears an engine that stops: one ECU counts 2,500 while it stalls
    let mut steady = vec![false; ctx.times.len()];
    for s in &ctx.segments {
        let mut stop = f64::INFINITY;
        for i in s.clone().rev() {
            if ctx.running[i] < 0.0 {
                stop = ctx.times[i];
            }
            steady[i] = ctx.running[i] >= 1.0 && stop - ctx.times[i] > 2.0;
        }
    }
    let mut found = Vec::new();
    for c in &counters {
        used.entry(ChannelRole::KnockCount)
            .or_insert_with(|| c.name.clone());
        let (at, size) = ctx.rises(c.values, |i| steady[i]);
        found.extend(ctx.with_values(Kind::KnockCounted, &c.name, at, size, &[rpm]));
    }
    for c in &retards {
        used.entry(ChannelRole::KnockRetard)
            .or_insert_with(|| c.name.clone());
        // "Retard" is an amount, written with either sign. A correction is negative when it
        // takes timing out.
        let name = c.name.to_lowercase();
        let amount = name.contains("retard") || name.contains("knockr");
        let out = |i: usize| {
            if amount {
                c.values[i].abs()
            } else {
                -c.values[i]
            }
        };
        // A value that never changes is a setting
        if constant(c.values) {
            continue;
        }
        let hit = |i: usize| steady[i] && out(i) > limits.knock_deg;
        found.extend(ctx.finding(Kind::KnockRetard, &c.name, ctx.runs(0.0, hit), out, &[rpm]));
    }
    Ok(found)
}

fn coolant(ctx: &Ctx, limits: &Limits, used: &mut Used, rpm: &str) -> Outcome {
    let celsius = |c: &Column, v: f64| to_celsius(&c.unit, v);
    let c = ctx.best(ChannelRole::CoolantTemp, |c| {
        let mid = median(c.values).map(|m| celsius(c, m));
        fits(c, mid.is_some_and(|m| (-40.0..=130.0).contains(&m)))
    })?;
    used.insert(ChannelRole::CoolantTemp, c.name.clone());
    let above = |limit: f64| {
        ctx.runs(3.0, |i| {
            ctx.running[i] >= 60.0 && celsius(&c, c.values[i]) > limit
        })
    };
    let value = |i: usize| celsius(&c, c.values[i]);
    let hot = ctx.finding(
        Kind::CoolantHot,
        &c.name,
        above(limits.coolant_c),
        value,
        &[rpm],
    );
    let found = hot.or_else(|| {
        ctx.finding(
            Kind::CoolantWarm,
            &c.name,
            above(limits.coolant_c - COOLANT_WARM),
            value,
            &[rpm],
        )
    });
    Ok(found.into_iter().collect())
}

fn battery(ctx: &Ctx, limits: &Limits, used: &mut Used, rpm: &str) -> Outcome {
    let c = ctx.best(ChannelRole::Battery, |c| {
        let volts = c.unit.is_empty() || c.unit.to_lowercase().starts_with('v');
        let mid = median(c.values);
        fits(c, volts && mid.is_some_and(|m| (9.0..=16.0).contains(&m)))
    })?;
    used.insert(ChannelRole::Battery, c.name.clone());
    let v = c.values;
    let below = |limit: f64| ctx.runs(1.0, |i| ctx.running[i] >= 5.0 && v[i] < limit);
    // The lowest voltage is the worst one
    let lowest = |f: Option<Finding>| {
        f.map(|mut f| {
            f.values.iter_mut().for_each(|x| *x = -*x);
            f.worst = -f.worst;
            f
        })
    };
    let low = |kind, limit| lowest(ctx.finding(kind, &c.name, below(limit), |i| -v[i], &[rpm]));
    let mut found: Vec<Finding> = low(Kind::BatteryLow, limits.battery_low_v)
        .or_else(|| low(Kind::BatteryLowish, limits.battery_low_v + BATTERY_LOWISH))
        .into_iter()
        .collect();
    let high = ctx.runs(1.0, |i| {
        ctx.running[i] >= 5.0 && v[i] > limits.battery_high_v
    });
    found.extend(ctx.finding(Kind::BatteryHigh, &c.name, high, |i| v[i], &[rpm]));
    Ok(found)
}

fn trigger(ctx: &Ctx, used: &mut Used, rpm: &str) -> Outcome {
    let counters = ctx.named(ChannelRole::TriggerErrors);
    let first = counters
        .first()
        .ok_or(Reason::NoChannel(ChannelRole::TriggerErrors))?;
    used.insert(ChannelRole::TriggerErrors, first.name.clone());
    let mut found = Vec::new();
    for c in &counters {
        // A sync loss can make RPM jump for a moment, so running means for 2 seconds
        let runs = |i: usize| ctx.running[i] >= 2.0;
        for (kind, at_speed) in [
            (Kind::TriggerErrors, true),
            (Kind::TriggerErrorsCranking, false),
        ] {
            let (at, size) = ctx.rises(c.values, |i| ctx.rpm[i] > 0.0 && runs(i) == at_speed);
            found.extend(ctx.with_values(kind, &c.name, at, size, &[rpm]));
        }
    }
    Ok(found)
}

/// Sensors that lost their reading. Only Haltech files say so.
fn sensor(ctx: &Ctx, rpm: &str) -> Outcome {
    if !matches!(ctx.log.meta, Meta::Haltech(_)) {
        return Err(Reason::FormatHasNoMarks);
    }
    let lambda_channels: Vec<usize> = ctx
        .named(ChannelRole::Lambda)
        .iter()
        .map(|c| c.index)
        .collect();
    let starts: Vec<usize> = ctx.recordings.iter().map(|r| r.start).collect();
    let mut found = Vec::new();
    for (index, channel) in ctx.log.channels.iter().enumerate() {
        let name = channel.name();
        let lower = name.to_lowercase();
        let is_lambda = lambda_channels.contains(&index);
        // The mean of sensors that are in the log themselves
        if is_lambda && lambda_channels.len() > 1 && lower.contains("overall") {
            continue;
        }
        let is_sensor = is_lambda
            || [
                "temperature",
                "pressure",
                "throttle position",
                "pedal position",
            ]
            .iter()
            .any(|k| lower.contains(k));
        let Some(values) = ctx.log.channel(index) else {
            continue;
        };
        let own: Vec<_> = ctx
            .log
            .columns
            .filled()
            .iter()
            .filter(|f| f.channel == index)
            .collect();
        let records: usize = own.iter().map(|f| f.last + 1 - f.first).sum();
        // No reading in nearly the whole log: there is no such sensor on this car
        if !is_sensor || own.is_empty() || records * 10 > ctx.times.len() * 9 {
            continue;
        }
        let usual = effective_update_interval(ctx.times, values).unwrap_or(0.0);
        let in_lambda = if is_lambda {
            lambda(values)
        } else {
            Vec::new()
        };
        let (mut lost, mut at_start) = (Vec::new(), Vec::new());
        for f in own {
            let begins = starts.binary_search(&f.first).is_ok();
            if is_lambda && !begins && in_lambda[f.first - 1] > LAMBDA_OFF_SCALE {
                continue;
            }
            let hit = |i: usize| (f.first..=f.last).contains(&i) && ctx.running[i] >= 0.0;
            let stretch = ctx.runs((10.0 * usual).max(1.0), hit);
            if is_lambda && begins {
                at_start.extend(stretch);
            } else {
                lost.extend(stretch);
            }
        }
        for (kind, at) in [(Kind::NoReading, lost), (Kind::NoReadingAtStart, at_start)] {
            let seconds = at.iter().map(|p| ctx.seconds(p)).collect();
            found.extend(ctx.with_values(kind, &name, at, seconds, &[rpm]));
        }
    }
    Ok(found)
}

fn lamp(ctx: &Ctx, used: &mut Used, rpm: &str) -> Outcome {
    let lamps = ctx.named(ChannelRole::WarningLamp);
    let first = lamps
        .first()
        .ok_or(Reason::NoChannel(ChannelRole::WarningLamp))?;
    used.insert(ChannelRole::WarningLamp, first.name.clone());
    let mut found = Vec::new();
    for c in &lamps {
        // The lamp is on before the engine starts, and goes out when it runs
        let on = ctx.runs(0.0, |i| ctx.running[i] >= 2.0 && c.values[i] > 0.0);
        found.extend(ctx.finding(Kind::LampOn, &c.name, on, |i| c.values[i], &[rpm]));
    }
    Ok(found)
}

/// Remarks on the log itself (C10).
fn about_the_log(
    ctx: &Ctx,
    file: &LoadedFile,
    gaps: Vec<Place>,
    lambda_used: Option<String>,
) -> Vec<Finding> {
    let remark = |kind, worst| Finding {
        kind,
        channel: None,
        places: Vec::new(),
        values: Vec::new(),
        worst,
        total_s: 0.0,
        shown: Vec::new(),
    };
    let mut out = Vec::new();
    if file.assumed_time_unit.is_some() {
        out.push(remark(Kind::TimeUnitAssumed, 0.0));
    }
    if !gaps.is_empty() {
        let values: Vec<f64> = gaps.iter().map(|p| ctx.seconds(p)).collect();
        out.push(Finding {
            total_s: values.iter().sum(),
            values: values.clone(),
            places: gaps,
            ..remark(Kind::Gaps, values.iter().copied().fold(0.0, f64::max))
        });
    }
    if ctx.recordings.len() > 1 {
        out.push(remark(Kind::Recordings, ctx.recordings.len() as f64));
    }
    for c in ctx.named(ChannelRole::Lambda) {
        let l = lambda(c.values);
        if lambda_used.as_ref() == Some(&c.name) {
            let off = ctx.runs(0.5, |i| ctx.running[i] >= 0.0 && l[i] > LAMBDA_OFF_SCALE);
            let seconds = off.iter().map(|p| ctx.seconds(p)).collect();
            out.extend(ctx.with_values(Kind::LambdaOffScale, &c.name, off, seconds, &[]));
            let interval = effective_update_interval(ctx.times, c.values);
            if let Some(slow) = interval.filter(|s| *s > 0.5) {
                out.push(Finding {
                    channel: Some(c.name),
                    ..remark(Kind::LambdaSlow, 1.0 / slow)
                });
            }
        } else if !constant(c.values)
            && percentile(&l, 98.0)
                .zip(percentile(&l, 2.0))
                .is_some_and(|(a, b)| a - b < LAMBDA_STILL)
            && median(&l).is_some_and(|m| (0.4..=1.6).contains(&m))
        {
            out.push(Finding {
                channel: Some(c.name),
                ..remark(Kind::LambdaStill, 0.0)
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tables::synthetic::SyntheticLog;
    use crate::parsers::haltech::HaltechMeta;
    use crate::parsers::types::{EcuType, Filled};

    const HZ: f64 = 10.0;

    /// A log of 120 s at 10 Hz whose engine starts at 10 s and then turns at 3000 RPM.
    fn driving() -> SyntheticLog {
        let mut s = SyntheticLog::new(HZ, 120.0);
        let rpm = s.times.iter().map(|t| if *t < 10.0 { 0.0 } else { 3000.0 });
        s.add("RPM", rpm.collect());
        s
    }

    /// A channel that is `usual` and goes to `there` from `from` for `seconds`.
    fn add(s: &mut SyntheticLog, name: &str, usual: f64, there: f64, from: f64, seconds: f64) {
        let inside = |t: f64| t > from - 0.01 && t < from + seconds + 0.01;
        let values = s
            .times
            .iter()
            .map(|t| if inside(*t) { there } else { usual });
        s.add(name, values.collect());
    }

    fn check(s: &SyntheticLog) -> Report {
        check_with(s, &HealthSetup::default())
    }

    fn check_with(s: &SyntheticLog, setup: &HealthSetup) -> Report {
        let file = LoadedFile::new("x".into(), "x".into(), EcuType::Unknown, s.log.clone());
        run(&file, setup, &Limits::default(), &HashMap::new())
    }

    fn of(r: &Report, kind: Kind) -> Option<&Finding> {
        r.findings.iter().find(|f| f.kind == kind)
    }

    fn reason(r: &Report, check: Check) -> Option<&Reason> {
        r.not_run.iter().find(|(c, _)| *c == check).map(|(_, r)| r)
    }

    /// 20 s of full throttle from 50 s, with lambda at `l` from `from` for `seconds`.
    fn pull(l: f64, from: f64, seconds: f64, target: bool) -> SyntheticLog {
        let mut s = driving();
        add(&mut s, "TPS", 15.0, 100.0, 50.0, 20.0);
        add(&mut s, "Lambda", 0.9, l, from, seconds);
        // A working sensor moves a little
        let i = s.index_of("Lambda");
        let moving: Vec<f64> = s.column("Lambda");
        let moving = moving.iter().enumerate();
        let moving = moving.map(|(i, v)| v + if i % 2 == 0 { 0.004 } else { -0.004 });
        let mut columns: Vec<Vec<f64>> = (0..s.log.channels.len())
            .map(|c| s.log.get_channel_data(c))
            .collect();
        columns[i] = moving.collect();
        s.log.columns = crate::parsers::types::ColumnStore::from_columns(s.times.len(), columns);
        if target {
            let n = s.times.len();
            s.add("Lambda Target", vec![0.9; n]);
        }
        s
    }

    #[test]
    fn lean_needs_load_time_and_more_than_the_limit() {
        // 11.5 % above the target
        let r = check(&pull(1.0035, 55.0, 1.0, true));
        let f = of(&r, Kind::LeanOfTarget).expect("lean");
        assert_eq!(f.places.len(), 1);
        assert!((f.worst - 11.9).abs() < 0.2, "{}", f.worst);
        assert_eq!(r.to_check(), 1);
        for (l, from, seconds) in [
            (0.98, 55.0, 1.0), // 9 %
            (1.1, 55.0, 0.3),  // too short
            (1.1, 30.0, 5.0),  // no load
            (1.1, 50.0, 0.8),  // the load has just come
            (3.0, 55.0, 5.0),  // out of range
        ] {
            let r = check(&pull(l, from, seconds, true));
            assert!(of(&r, Kind::LeanOfTarget).is_none(), "{l} {from} {seconds}");
            assert!(r.ran.contains(&Check::Lean));
        }
    }

    #[test]
    fn lean_without_a_target_and_during_a_cut() {
        let s = pull(1.1, 55.0, 1.0, false);
        assert!(of(&check(&s), Kind::Lean).is_some());
        assert!(of(&check(&pull(1.03, 55.0, 1.0, false)), Kind::Lean).is_none());

        let mut cut = pull(1.1, 55.0, 1.0, false);
        add(&mut cut, "Fuel Cut", 0.0, 1.0, 54.9, 1.2);
        assert!(of(&check(&cut), Kind::Lean).is_none());

        // A diesel is lean all the time
        let r = check(&pull(1.3, 0.0, 120.0, false));
        assert_eq!(reason(&r, Check::Lean), Some(&Reason::LeanBurn));
    }

    #[test]
    fn duty_and_coolant_and_battery_limits() {
        let mut s = driving();
        add(&mut s, "Injector Duty", 40.0, 86.0, 50.0, 0.1);
        add(&mut s, "Coolant Temperature", 90.0, 111.0, 80.0, 3.0);
        add(&mut s, "Battery Voltage", 14.0, 11.9, 30.0, 1.0);
        let r = check(&s);
        assert_eq!(of(&r, Kind::Duty).unwrap().worst, 86.0);
        assert_eq!(of(&r, Kind::CoolantHot).unwrap().worst, 111.0);
        assert_eq!(of(&r, Kind::BatteryLow).unwrap().worst, 11.9);
        assert_eq!(r.to_check(), 3);

        let mut s = driving();
        add(&mut s, "Injector Duty", 40.0, 85.0, 50.0, 5.0);
        // Warm only, and in the first minute
        add(&mut s, "Coolant Temperature", 90.0, 107.0, 80.0, 3.0);
        add(&mut s, "Battery Voltage", 14.0, 12.3, 30.0, 1.0);
        let r = check(&s);
        assert!(of(&r, Kind::Duty).is_none());
        assert!(of(&r, Kind::CoolantWarm).is_some());
        assert!(of(&r, Kind::BatteryLowish).is_some());
        assert_eq!(r.to_check(), 0);

        let mut s = driving();
        // Before the engine has run for a minute, and the starter's draw
        add(&mut s, "Coolant Temperature", 90.0, 115.0, 20.0, 10.0);
        add(&mut s, "Battery Voltage", 14.0, 10.0, 0.0, 12.0);
        let r = check(&s);
        assert!(r.findings.is_empty(), "{:?}", r.findings);
        let mut s = driving();
        add(&mut s, "Battery Voltage", 14.0, 15.8, 30.0, 1.0);
        assert_eq!(of(&check(&s), Kind::BatteryHigh).unwrap().worst, 15.8);
    }

    #[test]
    fn a_recording_that_starts_running_counts_from_its_start() {
        let mut s = SyntheticLog::new(HZ, 20.0);
        let n = s.times.len();
        s.add("RPM", vec![3000.0; n]);
        add(&mut s, "Coolant Temperature", 90.0, 115.0, 1.0, 4.0);
        assert!(of(&check(&s), Kind::CoolantHot).is_some());
    }

    #[test]
    fn fuel_pressure_is_compared_after_the_usual_difference() {
        let log = |measured: f64, low: f64, seconds: f64| {
            let mut s = driving();
            add(&mut s, "Fuel Pressure", measured, low, 60.0, seconds);
            let n = s.times.len();
            s.add("Fuel Pressure Expected", vec![300.0; n]);
            check(&s)
        };
        // Always 30 below: that is the sensor
        assert!(of(&log(270.0, 245.0, 5.0), Kind::FuelPressureLow).is_none());
        let r = log(270.0, 210.0, 1.0);
        assert_eq!(of(&r, Kind::FuelPressureLow).unwrap().worst, 20.0);
        assert!(of(&log(270.0, 210.0, 0.8), Kind::FuelPressureLow).is_none());
        let r = log(200.0, 100.0, 5.0);
        assert_eq!(
            reason(&r, Check::FuelPressure),
            Some(&Reason::OffsetTooLarge)
        );
    }

    /// A counter that is `before`, and `after` from `at`.
    fn add_step(s: &mut SyntheticLog, name: &str, before: f64, after: f64, at: f64) {
        add(s, name, before, after, at, 1000.0);
    }

    #[test]
    fn counters_count_only_what_rises() {
        let mut s = driving();
        add_step(&mut s, "Knock Count", 5.0, 8.0, 40.0);
        add_step(&mut s, "Trigger Error Count", 2.0, 3.0, 40.0);
        let r = check(&s);
        assert_eq!(of(&r, Kind::KnockCounted).unwrap().worst, 3.0);
        assert_eq!(of(&r, Kind::TriggerErrors).unwrap().worst, 1.0);

        // The join between two recordings is not a rise
        let mut s = driving();
        let mut store = crate::parsers::types::ColumnStore::with_capacity(0, 0);
        add_step(&mut s, "Knock Count", 5.0, 8.0, 40.0);
        std::mem::swap(&mut store, &mut s.log.columns);
        let mut joined = crate::parsers::types::ColumnStore::with_capacity(2, store.len());
        for i in 0..store.len() {
            if i == 400 {
                joined.start_recording();
            }
            joined.push_row(&[store.value(i, 0).unwrap(), store.value(i, 1).unwrap()]);
        }
        s.log.columns = joined;
        let r = check(&s);
        assert!(of(&r, Kind::KnockCounted).is_none());
        assert_eq!(of(&r, Kind::Recordings).unwrap().worst, 2.0);

        // Standing still, and an engine that stops
        let mut s = driving();
        add_step(&mut s, "Trigger Error Count", 0.0, 3.0, 5.0);
        assert!(of(&check(&s), Kind::TriggerErrors).is_none());
        assert!(of(&check(&s), Kind::TriggerErrorsCranking).is_none());
        let mut s = SyntheticLog::new(HZ, 60.0);
        add(&mut s, "RPM", 700.0, 0.0, 40.0, 100.0);
        add_step(&mut s, "Knock Count", 0.0, 2500.0, 39.0);
        assert!(of(&check(&s), Kind::KnockCounted).is_none());
    }

    #[test]
    fn knock_retard_reads_either_sign() {
        for (name, value, found) in [
            ("Knock Retard", 3.5, true),
            ("Knock Retard", -3.5, true),
            ("Knock Retard", 3.0, false),
            ("Cyl2 Timing Cor", -3.3, true),
            ("Cyl2 Timing Cor", 3.3, false),
        ] {
            let mut s = driving();
            add(&mut s, name, 0.0, value, 50.0, 0.2);
            let r = check(&s);
            assert_eq!(of(&r, Kind::KnockRetard).is_some(), found, "{name} {value}");
        }
    }

    #[test]
    fn a_sensor_that_lost_its_reading() {
        let lost = |first: usize, last: usize, before: f64, name: &str| {
            let mut s = driving();
            let n = s.times.len();
            let wave = (0..n).map(|i| if i % 20 < 10 { before } else { before + 0.1 });
            s.add(name, wave.collect());
            s.log.columns.add_filled(Filled {
                channel: 1,
                first,
                last,
            });
            s.log.meta = Meta::Haltech(HaltechMeta::default());
            check(&s)
        };
        let oil = "Engine Oil Pressure";
        let r = lost(500, 700, 300.0, oil);
        assert_eq!(of(&r, Kind::NoReading).unwrap().places[0].first, 500);
        // Ten usual intervals of 1 s
        assert!(of(&lost(500, 590, 300.0, oil), Kind::NoReading).is_none());
        // Only where the engine runs
        assert!(of(&lost(0, 99, 300.0, oil), Kind::NoReading).is_none());
        assert!(of(&lost(500, 700, 0.9, "Wideband O2 1"), Kind::NoReading).is_some());
        let r = lost(500, 700, 2.4, "Wideband O2 1");
        assert!(of(&r, Kind::NoReading).is_none());
        assert!(of(&r, Kind::LambdaOffScale).is_some());

        let mut s = driving();
        let n = s.times.len();
        s.add(oil, vec![300.0; n]);
        assert_eq!(
            reason(&check(&s), Check::Sensor),
            Some(&Reason::FormatHasNoMarks)
        );
    }

    #[test]
    fn says_why_a_check_did_not_run() {
        let mut s = driving();
        let n = s.times.len();
        s.add("Battery Voltage", vec![12.0; n]);
        s.add("Coolant Temperature", vec![f64::NAN; n]);
        add(&mut s, "Battery V", 23.0, 24.0, 50.0, 5.0);
        let r = check(&s);
        assert!(r.ran.contains(&Check::Battery) || reason(&r, Check::Battery).is_some());
        assert!(matches!(
            reason(&r, Check::Coolant),
            Some(Reason::Constant(_))
        ));
        assert_eq!(
            reason(&r, Check::Lean),
            Some(&Reason::NoChannel(ChannelRole::Lambda))
        );
        assert_eq!(r.ran.len() + r.not_run.len(), Check::ALL.len());
        assert!(r.findings.is_empty());

        let mut s = SyntheticLog::new(HZ, 10.0);
        let n = s.times.len();
        s.add("RPM", vec![0.0; n]);
        let r = check(&s);
        let still = Reason::Constant("RPM".into());
        assert!(r.not_run.len() == Check::ALL.len() && r.not_run.iter().all(|(_, r)| *r == still));

        let mut s = SyntheticLog::new(HZ, 10.0);
        s.add("RPM", (0..n).map(|i| (i % 40) as f64).collect());
        let r = check(&s);
        assert!(r.not_run.iter().all(|(_, r)| *r == Reason::NeverRunning));
        let empty = SyntheticLog::new(HZ, 0.0);
        assert_eq!(check(&empty), Report::default());
    }

    #[test]
    fn a_channel_picked_by_hand_is_used() {
        let mut s = driving();
        add(&mut s, "Some Voltage", 14.0, 11.0, 50.0, 5.0);
        assert!(of(&check(&s), Kind::BatteryLow).is_none());
        let mut setup = HealthSetup::default();
        setup
            .channels
            .insert(ChannelRole::Battery, "Some Voltage".into());
        assert!(of(&check_with(&s, &setup), Kind::BatteryLow).is_some());
        setup.channels.insert(ChannelRole::Battery, String::new());
        assert_eq!(
            reason(&check_with(&s, &setup), Check::Battery),
            Some(&Reason::NoChannel(ChannelRole::Battery))
        );
    }

    #[test]
    fn warning_lamp_is_normal_before_the_engine_runs() {
        let mut s = driving();
        add(&mut s, "Check Engine Light", 0.0, 1.0, 0.0, 11.0);
        assert!(of(&check(&s), Kind::LampOn).is_none());
        let mut s = driving();
        add(&mut s, "Check Engine Light", 0.0, 1.0, 50.0, 3.0);
        assert_eq!(of(&check(&s), Kind::LampOn).unwrap().places.len(), 1);
    }
}

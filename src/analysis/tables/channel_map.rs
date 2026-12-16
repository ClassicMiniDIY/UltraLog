//! Channel roles and auto-suggested channel mapping for the table generators.
//!
//! A generator does not ask for channel *names*; it asks for channel *roles*
//! (engine speed, load, injector pulse width, ...). The user maps a log's
//! channels onto those roles once, and [`suggest_mapping`] pre-fills that
//! mapping by scoring every channel in three tiers:
//!
//! 1. the existing normalization system resolves the name to the role's
//!    canonical name (score 100),
//! 2. OpenECU Alliance spec metadata puts the channel in a category/unit
//!    consistent with the role (score 60),
//! 3. name heuristics such as `on time`, `pulse width`, `dfco` (score 40),
//!
//! and then vetoes candidates whose data is implausible for the role (an
//! "RPM" channel whose median is 3 is not engine speed). Names containing
//! `overall` / `avg` / `average` lose 10 points so a per-bank sensor wins a
//! tie: averaging sensors with different transport delays smears the very
//! rise time the lambda delay generator measures.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::stats::median;
use crate::adapters::ChannelCategory;
use crate::normalize::{get_spec_metadata, normalize_channel_name_with_custom};
use crate::parsers::types::Log;

/// Semantic role a mapped channel plays in a generator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
pub enum ChannelRole {
    Rpm,
    /// Manifold absolute pressure (kPa). Load axis for lambda delay and the
    /// fallback tip-in trigger for accel enrichment.
    Map,
    /// Throttle position (%). Load axis alternative and the primary tip-in
    /// source for accel enrichment.
    Tps,
    /// Injector pulse width (ms / us) or duty cycle (%). Steps are relative,
    /// so the unit does not matter.
    PulseWidth,
    /// Wideband lambda or AFR; the unit is auto-detected from the data.
    Lambda,
    /// Commanded lambda / AFR target.
    LambdaTarget,
    /// Native throttle rate-of-change channel (Haltech `Throttle Position
    /// Derivative`, Speeduino `TPS DOT`). Preferred over a computed derivative
    /// because the ECU computes it at tick rate rather than log rate.
    TpsRate,
    /// Deceleration fuel cut flag.
    FuelCut,
    /// Closed-loop O2 correction / state. Movement here during an event means
    /// the ECU, not the tuner, changed the fuelling.
    ClosedLoopState,
    CoolantTemp,
    /// Clutch switch state.
    Clutch,
    /// ECU acceleration-enrichment activity (Haltech `Transient Throttle Load
    /// Derivative`, rusEFI `Fuel: TPS AE Active`, Speeduino `Accel Enrich`).
    AeActive,
    /// Long-term fuel trim, folded into the fuel correction with the short-term trim.
    LongTermTrim,
    /// Ignition / fuel cut from a limiter, launch control, flat shift or traction control.
    CutActive,
    /// Highest injector duty cycle (%).
    InjectorDuty,
    /// Measured fuel pressure.
    FuelPressure,
    /// The ECU's expected fuel pressure, compared with [`Self::FuelPressure`].
    FuelPressureExpected,
    /// Accelerator pedal, before the throttle plate when a log has both (pull finder)
    AcceleratorPedal,
    /// Road speed, best from a driven wheel (pull finder)
    VehicleSpeed,
    /// Gear number (pull finder)
    Gear,
    /// Outside air pressure (pull finder)
    Barometer,
    /// Battery or ECU supply voltage (health report)
    Battery,
    /// The ECU's count of knock events (health report)
    KnockCount,
    /// Timing the ECU takes out for knock (health report)
    KnockRetard,
    /// Trigger or sync error counter (health report)
    TriggerErrors,
    /// Check-engine lamp or engine-protection severity (health report)
    WarningLamp,
    /// Ignition advance (starter views). New roles go at the end: the derived `Ord` orders the
    /// keys of saved health picks.
    IgnitionTiming,
    /// Intake or manifold air temperature (starter views)
    IntakeAirTemp,
    /// Boost control target pressure (starter views)
    BoostTarget,
    /// Boost control (wastegate) output (starter views)
    BoostOutput,
    /// Oil pressure (starter views)
    OilPressure,
    /// Oil temperature (starter views)
    OilTemp,
    /// Lateral acceleration (starter views)
    LateralG,
    /// Longitudinal acceleration (starter views)
    LongitudinalG,
    /// Brake pressure or pedal switch (starter views)
    Brake,
    /// Short-term fuel trim, by a name that says so (starter views). `ClosedLoopState` also takes
    /// O2 control states, which are flags.
    ShortTermTrim,
}

impl ChannelRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rpm => "Engine speed",
            Self::Map => "Manifold pressure",
            Self::Tps => "Throttle position",
            Self::PulseWidth => "Injector pulse width",
            Self::Lambda => "Lambda / AFR",
            Self::LambdaTarget => "Lambda / AFR target",
            Self::TpsRate => "Throttle rate",
            Self::FuelCut => "Fuel cut flag",
            Self::ClosedLoopState => "Closed-loop correction",
            Self::CoolantTemp => "Coolant temperature",
            Self::Clutch => "Clutch state",
            Self::AeActive => "ECU accel enrichment",
            Self::LongTermTrim => "Long-term fuel trim",
            Self::CutActive => "Limiter / launch cut",
            Self::InjectorDuty => "Injector duty",
            Self::FuelPressure => "Fuel pressure",
            Self::FuelPressureExpected => "Expected fuel pressure",
            Self::AcceleratorPedal => "Accelerator pedal",
            Self::VehicleSpeed => "Vehicle speed",
            Self::Gear => "Gear",
            Self::Barometer => "Air pressure",
            Self::Battery => "Battery voltage",
            Self::KnockCount => "Knock count",
            Self::KnockRetard => "Knock retard",
            Self::TriggerErrors => "Trigger errors",
            Self::WarningLamp => "Warning lamp",
            Self::IgnitionTiming => "Ignition timing",
            Self::IntakeAirTemp => "Intake air temperature",
            Self::BoostTarget => "Boost target",
            Self::BoostOutput => "Boost control output",
            Self::OilPressure => "Oil pressure",
            Self::OilTemp => "Oil temperature",
            Self::LateralG => "Lateral acceleration",
            Self::LongitudinalG => "Longitudinal acceleration",
            Self::Brake => "Brake",
            Self::ShortTermTrim => "Short-term fuel trim",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Rpm => "Engine RPM.",
            Self::Map => "Manifold absolute pressure in kPa.",
            Self::Tps => "Throttle position in percent.",
            Self::PulseWidth => {
                "Injector on-time (ms or us) or duty cycle (%). Only relative steps are used."
            }
            Self::Lambda => {
                "Wideband lambda (~1.0) or AFR (~14.7). Prefer a single sensor over an averaged channel."
            }
            Self::LambdaTarget => {
                "Commanded lambda or AFR. Optional: excursions are measured against it instead of the pre-event baseline."
            }
            Self::TpsRate => {
                "Native throttle derivative in %/s if the ECU logs one. Optional: computed from throttle position otherwise."
            }
            Self::FuelCut => {
                "Deceleration fuel cut / DFCO flag. Optional: events during fuel cut are rejected."
            }
            Self::ClosedLoopState => {
                "Short-term trim, EGO correction or O2 control state. Optional: events where it moves are rejected."
            }
            Self::CoolantTemp => "Coolant temperature. Optional: cold-engine events are rejected.",
            Self::Clutch => "Clutch switch. Optional: events with the clutch in are rejected.",
            Self::AeActive => {
                "ECU accel-enrichment activity. Optional: suggestions become 'additional to' the ECU's current value."
            }
            Self::LongTermTrim => {
                "Long-term fuel trim. Optional: folded into the correction with the short-term trim."
            }
            Self::CutActive => {
                "Cut from a rev limiter, launch, flat shift or traction control. Optional: samples during a cut are rejected."
            }
            Self::InjectorDuty => {
                "Highest injector duty cycle (%). Optional: cells above 85 % are flagged, not copied."
            }
            Self::FuelPressure => {
                "Measured fuel pressure. Optional: with the expected pressure, cells with low fuel pressure are flagged."
            }
            Self::FuelPressureExpected => {
                "The ECU's expected fuel pressure. Optional: compared with the measured fuel pressure."
            }
            Self::AcceleratorPedal => {
                "Accelerator pedal position. Used before the throttle plate, which the ECU can close while the pedal is down."
            }
            Self::VehicleSpeed => "Road speed. A driven wheel is best: it turns with the engine.",
            Self::Gear => "The log's own gear channel. Shown only.",
            Self::Barometer => "Outside air pressure.",
            Self::Battery => "Battery or ECU supply voltage.",
            Self::KnockCount => "The ECU's counter of knock events. Not the noise level.",
            Self::KnockRetard => "Timing the ECU takes out because of knock, in degrees.",
            Self::TriggerErrors => "Counter of trigger or sync errors.",
            Self::WarningLamp => "Check-engine lamp or engine-protection severity.",
            Self::IgnitionTiming => "Ignition advance in degrees.",
            Self::IntakeAirTemp => "Air temperature in the intake or manifold.",
            Self::BoostTarget => "The boost pressure the ECU aims for.",
            Self::BoostOutput => "Boost control solenoid or wastegate output.",
            Self::OilPressure => "Engine oil pressure.",
            Self::OilTemp => "Engine oil temperature.",
            Self::LateralG => "Sideways acceleration.",
            Self::LongitudinalG => "Acceleration and braking along the car.",
            Self::Brake => "Brake pressure or brake pedal switch.",
            Self::ShortTermTrim => "Short-term fuel trim.",
        }
    }

    /// Canonical normalized names that identify this role outright.
    fn canonical_names(self) -> &'static [&'static str] {
        match self {
            Self::Rpm => &["RPM"],
            Self::Map => &["MAP"],
            Self::Tps => &["TPS"],
            Self::PulseWidth => &["Pulse Width", "Duty Cycle"],
            Self::Lambda => &[
                "AFR",
                "AFR Channel 1",
                "AFR Channel 2",
                "Lambda",
                "Lambda 1",
                "Lambda 2",
                "O2",
            ],
            Self::LambdaTarget => &["AFR Target", "Lambda Target"],
            Self::TpsRate => &["TPS Rate"],
            Self::FuelCut => &[],
            Self::ClosedLoopState => &[],
            Self::CoolantTemp => &["Coolant Temp"],
            Self::Clutch => &[],
            Self::AeActive => &[],
            Self::LongTermTrim
            | Self::CutActive
            | Self::InjectorDuty
            | Self::FuelPressure
            | Self::FuelPressureExpected
            | Self::Battery
            | Self::KnockCount
            | Self::KnockRetard
            | Self::TriggerErrors
            | Self::WarningLamp
            | Self::IgnitionTiming
            | Self::IntakeAirTemp
            | Self::BoostTarget
            | Self::BoostOutput
            | Self::OilPressure
            | Self::OilTemp
            | Self::LateralG
            | Self::LongitudinalG
            | Self::Brake
            | Self::ShortTermTrim
            | Self::Gear => &[],
            Self::AcceleratorPedal => &["Accelerator Pedal"],
            Self::VehicleSpeed => &["Vehicle Speed"],
            Self::Barometer => &["Barometric Pressure"],
        }
    }

    /// Lower-case substrings that identify the role more specifically than
    /// [`name_hints`](Self::name_hints); they score 50 so `dfcoActive` beats
    /// `DFCO: Timing retard` and `Short Term Fuel Trim` beats `O2 Control
    /// Bank 1 Output`.
    fn strong_hints(self) -> &'static [&'static str] {
        match self {
            Self::LambdaTarget => &["target lambda", "lambda target", "afr target", "target afr"],
            Self::TpsRate => &["tps dot", "tpsdot", "throttle position derivative"],
            Self::FuelCut => &["dfcoactive", "decel cut state", "dfco"],
            Self::ClosedLoopState => &["short term fuel trim", "stft", "gego", "total correction"],
            Self::Clutch => &["clutch state", "clutch switch"],
            Self::AeActive => &[
                "transient throttle load derivative",
                "tps ae active",
                "accel enrich",
            ],
            Self::LongTermTrim => &["long term fuel trim", "ltft"],
            Self::CutActive => &["cut percentage"],
            Self::InjectorDuty => &["highest duty cycle", "injector duty"],
            Self::FuelPressureExpected => &["fuel pressure expected", "expected fuel pressure"],
            Self::VehicleSpeed => &["driven wheel", "vehicle speed", "vss"],
            Self::AcceleratorPedal => &["accelerator pedal position"],
            Self::Battery => &["battery v", "vbatt", "bat volt", "batt volt"],
            Self::IgnitionTiming => &[
                "ignition angle",
                "ignition advance",
                "spark advance",
                "timing advance",
                "timing: ignition",
                "ignition timing",
                "advance _current",
            ],
            Self::IntakeAirTemp => &[
                "intake air temp",
                "inlet air temp",
                "manifold air temp",
                "air temp",
            ],
            Self::BoostTarget => &[
                "boost control target pressure (corrected)",
                "boost target",
                "target boost",
            ],
            Self::BoostOutput => &[
                "boost control output",
                "wgdc after pid",
                "boost: output",
                "wastegate duty",
            ],
            Self::OilPressure => &["oil pressure", "oil press"],
            Self::OilTemp => &["oil temp"],
            Self::LateralG => &["lateral", "lat acc", "latacc"],
            Self::LongitudinalG => &["longitudinal", "inlineacc", "inline acc"],
            Self::Brake => &["brake pressure", "brake pedal", "brakepedal", "brake press"],
            Self::ShortTermTrim => &["short term fuel trim", "stft", "short term trim"],
            _ => &[],
        }
    }

    /// Lower-case substrings that suggest this role by name alone.
    fn name_hints(self) -> &'static [&'static str] {
        match self {
            Self::Rpm => &["engine speed", "rpm"],
            Self::Map => &["manifold pressure", "map"],
            Self::Tps => &["throttle position", "tps", "throttle pos"],
            Self::PulseWidth => &[
                "pulse width",
                "pulsewidth",
                "on time",
                "injection time",
                "inj pw",
                "effective pw",
                "actual pw",
                "inj duration",
                "duty cycle",
                "base pw",
            ],
            Self::Lambda => &["lambda", "wideband", "afr", "air/fuel", "air fuel", "o2"],
            Self::LambdaTarget => &["target"],
            Self::TpsRate => &[
                "tps dot",
                "tpsdot",
                "throttle position derivative",
                "tps delta",
                "tps rate",
            ],
            Self::FuelCut => &["dfco", "decel cut", "fuel cut", "overrun cut", "decel fuel"],
            Self::ClosedLoopState => &[
                "o2 control",
                "short term fuel trim",
                "stft",
                "gego",
                "ego correction",
                "total correction",
                "closed loop",
                "lambda correction",
                "o2 correction",
            ],
            Self::CoolantTemp => &["coolant", "clt", "engine temp"],
            Self::Clutch => &["clutch"],
            Self::AeActive => &[
                "transient throttle load derivative",
                "transient throttle enrichment load derivative",
                "tps ae active",
                "accel enrich",
                "acceleration enrichment",
                "ae active",
            ],
            Self::LongTermTrim => &["long term fuel trim", "ltft", "long term trim"],
            Self::CutActive => &[
                "cut percentage",
                "launch",
                "flat shift",
                "traction",
                "rev limit",
                "limiter",
            ],
            Self::InjectorDuty => &["duty cycle", "injector duty", "inj duty", "idc"],
            Self::FuelPressure => &["fuel pressure", "fuel press"],
            Self::FuelPressureExpected => &["fuel pressure expected", "expected fuel pressure"],
            Self::AcceleratorPedal => &["pedal", "accel ped", "accel. ped", "accelerator pos"],
            Self::VehicleSpeed => &["speed", "vss", "gps_speed"],
            Self::Gear => &["gear"],
            Self::Barometer => &["baro", "atmospheric", "ambient pressure"],
            Self::Battery => &[
                "batt",
                "bat volt",
                "control module voltage",
                "voltage (control module)",
            ],
            Self::KnockCount => &["knock count"],
            // MHD logs one `Cyl2 Timing Cor` per cylinder
            Self::KnockRetard => &[
                "knock retard",
                "knocking retard",
                "knock correction",
                "knock control bank",
                "adv. knock",
                "cyl1 timing cor",
                "cyl2 timing cor",
                "cyl3 timing cor",
                "cyl4 timing cor",
                "cyl5 timing cor",
                "cyl6 timing cor",
                "cyl7 timing cor",
                "cyl8 timing cor",
            ],
            Self::TriggerErrors => &[
                "trigger error count",
                "trigger system error count",
                "sync loss",
                "syncloss",
                "sync error count",
            ],
            Self::IgnitionTiming => &["ignition angle", "ignition advance", "spark advance"],
            Self::IntakeAirTemp => &["intake air", "air temp"],
            Self::BoostTarget => &["boost control target"],
            Self::BoostOutput => &["wgdc", "boost control duty"],
            Self::OilPressure => &["oil pressure", "oil press"],
            Self::OilTemp => &["oil temp"],
            Self::LateralG => &["lateral"],
            Self::LongitudinalG => &["longitudinal"],
            Self::Brake => &["brake"],
            Self::ShortTermTrim => &["short term fuel trim", "stft"],
            Self::WarningLamp => &[
                "check engine",
                "engine protection severity",
                "malfunction indicator",
            ],
        }
    }

    /// Whole names, lower-case, that are too short to look for inside other names.
    fn exact_names(self) -> &'static [&'static str] {
        match self {
            Self::Lambda => &["a/f ratio", "wb"],
            Self::LambdaTarget => &["lambda_cmd"],
            Self::CoolantTemp => &["ect", "cts"],
            Self::InjectorDuty => &["dc%"],
            Self::KnockCount => &["knkct"],
            Self::KnockRetard => &["knockr"],
            Self::WarningLamp => &["mil"],
            Self::IgnitionTiming => &["advance", "ign adv"],
            Self::IntakeAirTemp => &["iat", "mat", "intake air temp."],
            Self::LateralG => &["g(x)"],
            Self::LongitudinalG => &["g(y)"],
            _ => &[],
        }
    }

    /// Lower-case substrings that disqualify a name for this role even when a
    /// hint matched (e.g. `Target Lambda` must not become the lambda sensor).
    fn name_vetoes(self) -> &'static [&'static str] {
        match self {
            Self::Rpm => &[
                "target",
                "limit",
                "error",
                "derivative",
                "driveshaft",
                "sampling",
                "rpm/s",
                "accel",
                "max",
                "min",
                "idle",
            ],
            Self::Map => &[
                "derivative",
                "target",
                "predicted",
                "fallback",
                "raw",
                "mapxrpm",
                "sensor seems",
                "error",
                "max",
                "min",
                "baro",
                "delta",
            ],
            Self::Tps => &[
                "derivative",
                "dot",
                "delta",
                "target",
                "error",
                "raw",
                "adc",
                "accumulator",
                "split",
                "status",
                "cal",
                "pedal",
                "rate",
                "2",
                "sub",
                "ae",
            ],
            Self::PulseWidth => &[
                "dead time",
                "adder",
                "growth",
                "staging",
                "target",
                "duty cycle _",
                "peak",
                "add fuel",
                "pw2",
                "pw3",
                "pw4",
                "highest",
                "short pulse",
            ],
            Self::Lambda => &[
                "target",
                "status",
                "error",
                "correction",
                "control",
                "raw",
                "time since",
                "heater",
                "trim",
                "delay",
                "good",
                "ready",
                "protect",
                // ME221 `Fuel Lambda Mod` is a fuel multiplier. Not `mod` alone: "Mode", "Module"
                "lambda mod",
                // rusEFI `afrTableYAxis` is the load axis of the AFR table
                "axis",
                // ME221 `O2 Val` is the sensor's voltage; `WBO2 Curr. AFR` is the reading
                "o2 val",
                // Sensor voltage (a 0-1 V narrowband reads higher when richer),
                // so a "... Sensor Voltage" channel is not lambda.
                "volt",
            ],
            Self::LambdaTarget => &[
                "error", "airmass", "airflow", "boost", "idle", "rpm", "cam", "angle", "position",
                "gear", "ratio",
            ],
            Self::TpsRate => &["max", "enrichment"],
            Self::FuelCut => &["retard", "timing"],
            Self::ClosedLoopState => &["long term", "ltft", "target", "error", "boost", "idle"],
            Self::CoolantTemp => &[
                "gauge", "raw", "target", "error", "output", "head", "cht", "cylinder",
            ],
            Self::Clutch => &[],
            Self::AeActive => &[
                "max",
                "reset",
                "below threshold",
                "too short",
                "fractional",
                "peak",
                "start load",
                "add fuel",
            ],
            // Haltech logs `Knock Control Bank 1 Long Term Trim` (ignition) beside the fuel
            // trims, and rusEFI `LTFT correcting` / `LTFT learning` (0/1 flags).
            Self::LongTermTrim => &[
                "idle",
                "boost",
                "target",
                "error",
                "knock",
                "ignition",
                "spark",
                "timing",
                "correcting",
                "learning",
            ],
            Self::CutActive => &["function", "rpm", "target", "speed", "timing", "table"],
            Self::InjectorDuty => &["boost", "idle", "solenoid", "pump", "fan", "stage 2", "vvt"],
            Self::FuelPressure => &["expected", "target", "error", "differential", "raw"],
            Self::FuelPressureExpected => &["error", "raw"],
            Self::AcceleratorPedal => &[
                "brake",
                "clutch",
                "raw",
                "volt",
                "error",
                "rate",
                "derivative",
                "status",
                "sensor",
                "cal",
                "split",
                "accumulator",
                "adc",
            ],
            Self::VehicleSpeed => &[
                "engine",
                "idle",
                "fan",
                "speedometer",
                "undriven",
                "non-driven",
                "cruise",
                "limit",
                "target",
                "launch",
                "turbo",
                "shaft",
                "pump",
                "error",
                "diff",
                "slip",
                "raw",
                "derivative",
                "rate",
                "cam",
                "max",
                "min",
                "wind",
                "site",
                "ratio",
                "status",
                "accuracy",
                "cal",
                "corr",
                "density",
                "alternator",
            ],
            Self::Gear => &[
                "ratio", "shift", "cut", "target", "time", "oil", "temp", "max", "min", "volt",
                "raw", "status", "error", "detect", "corr", "retard", "torque", "boost", "box",
            ],
            Self::Barometer => &["mult", "corr", "raw", "volt", "error", "comp", "status"],
            Self::Battery => &[
                "raw",
                "corr",
                "derivative",
                "low",
                "temp",
                "current",
                "charge",
                "minimum",
                "maximum",
                "light",
                "status",
                "hybrid",
            ],
            Self::KnockCount => &["threshold", "window", "reset"],
            // Haltech `Knock Control Bank 1 Long Term Trim` is the learned trim, not the knock
            // the ECU reacts to now
            Self::KnockRetard => &[
                "long term",
                "max",
                "limit",
                "threshold",
                "table",
                "fuel",
                "dfco",
                "decel",
                "iat",
                "clt",
                "idle",
                "rate",
                "window",
                "duration",
                "state",
                "enable",
                "active",
                "gain",
            ],
            Self::TriggerErrors => &["can ", "reset", "limit", "threshold"],
            Self::WarningLamp => &["limiting", "reset", "enable", "threshold"],
            Self::IgnitionTiming => &[
                "base", "cranking", "retard", "knock", "mod", "table", "error", "corr", "trim",
                "target", "dwell", "limit", "launch", "cut",
            ],
            Self::IntakeAirTemp => &[
                "estimat",
                "radiator",
                "corr",
                "trim",
                "bias",
                "error",
                "raw",
                "mod",
                "add",
                "sensor",
                "calculated",
                "target",
                "coolant",
                "volt",
            ],
            Self::BoostTarget => &["error", "clamp", "gear", "duty", "(id ", "offset", "table"],
            Self::BoostOutput => &["error", "target", "base", "table", "max", "min"],
            Self::OilPressure => &[
                "gauge", "minimum", "light", "warning", "target", "error", "raw", "volt", "switch",
            ],
            Self::OilTemp => &[
                "gauge", "raw", "volt", "error", "target", "light", "warning", "trans", "gearbox",
                "diff",
            ],
            Self::LateralG | Self::LongitudinalG => &["raw", "offset", "cal", "error"],
            Self::Brake => &[
                "temp", "fan", "light", "error", "raw", "volt", "fluid", "booster", "bias",
            ],
            Self::ShortTermTrim => &[
                "long term",
                "target",
                "error",
                "idle",
                "boost",
                "knock",
                "limit",
                "max",
                "min",
            ],
        }
    }

    /// Spec categories consistent with the role, and whether that alone is
    /// enough (it is not for ambiguous categories like `Fuel`).
    fn spec_categories(self) -> &'static [ChannelCategory] {
        match self {
            Self::Rpm => &[ChannelCategory::Engine],
            Self::Map => &[ChannelCategory::Pressure],
            Self::Tps => &[ChannelCategory::DriverInput, ChannelCategory::Position],
            Self::PulseWidth => &[ChannelCategory::Fuel],
            Self::Lambda => &[ChannelCategory::Fuel],
            Self::LambdaTarget => &[ChannelCategory::Fuel],
            Self::TpsRate => &[ChannelCategory::DriverInput],
            Self::CoolantTemp => &[ChannelCategory::Temperature],
            Self::ClosedLoopState => &[ChannelCategory::Correction],
            Self::LongTermTrim => &[ChannelCategory::Correction],
            Self::FuelPressure | Self::FuelPressureExpected | Self::Barometer => {
                &[ChannelCategory::Pressure]
            }
            Self::VehicleSpeed => &[ChannelCategory::Speed],
            Self::AcceleratorPedal => &[ChannelCategory::DriverInput],
            Self::FuelCut
            | Self::Clutch
            | Self::AeActive
            | Self::CutActive
            | Self::InjectorDuty
            | Self::Battery
            | Self::KnockCount
            | Self::KnockRetard
            | Self::TriggerErrors
            | Self::WarningLamp
            | Self::IgnitionTiming
            | Self::IntakeAirTemp
            | Self::BoostTarget
            | Self::BoostOutput
            | Self::OilPressure
            | Self::OilTemp
            | Self::LateralG
            | Self::LongitudinalG
            | Self::Brake
            | Self::ShortTermTrim
            | Self::Gear => &[],
        }
    }

    /// Whether the median of the channel data is plausible for the role.
    /// `None` when the role has no plausibility band.
    fn plausible(self, med: f64) -> Option<bool> {
        match self {
            Self::Rpm => Some((300.0..=12_000.0).contains(&med)),
            // Haltech logs gauge pressure (negative at vacuum); accept it.
            Self::Map => Some((-100.0..=400.0).contains(&med) && med != 0.0),
            Self::Tps => Some((0.0..=100.0).contains(&med)),
            Self::PulseWidth => Some(med > 0.0 && med < 100_000.0),
            Self::Lambda | Self::LambdaTarget => {
                Some((0.5..=1.6).contains(&med) || (7.0..=24.0).contains(&med))
            }
            Self::CoolantTemp => Some((-40.0..=400.0).contains(&med)),
            Self::InjectorDuty => Some((0.0..=100.0).contains(&med)),
            _ => None,
        }
    }
}

/// Which channel supplies the load axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum LoadKind {
    #[default]
    Map,
    Tps,
}

impl LoadKind {
    pub fn role(self) -> ChannelRole {
        match self {
            Self::Map => ChannelRole::Map,
            Self::Tps => ChannelRole::Tps,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Map => "MAP",
            Self::Tps => "TPS",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Map => "kPa",
            Self::Tps => "%",
        }
    }
}

/// A role a generator wants mapped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleSpec {
    pub role: ChannelRole,
    pub required: bool,
}

impl RoleSpec {
    pub const fn required(role: ChannelRole) -> Self {
        Self {
            role,
            required: true,
        }
    }

    pub const fn optional(role: ChannelRole) -> Self {
        Self {
            role,
            required: false,
        }
    }
}

/// The user's channel assignment for one run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChannelMapping {
    /// Role -> raw channel name as it appears in the log.
    pub assignments: HashMap<ChannelRole, String>,
    pub load_kind: LoadKind,
}

impl ChannelMapping {
    pub fn get(&self, role: ChannelRole) -> Option<&str> {
        self.assignments.get(&role).map(String::as_str)
    }

    pub fn set(&mut self, role: ChannelRole, name: Option<String>) {
        match name {
            Some(n) if !n.is_empty() => {
                self.assignments.insert(role, n);
            }
            _ => {
                self.assignments.remove(&role);
            }
        }
    }

    pub fn is_mapped(&self, role: ChannelRole) -> bool {
        self.assignments.contains_key(&role)
    }

    /// Roles from `specs` that are required but unmapped.
    pub fn missing_required(&self, specs: &[RoleSpec]) -> Vec<ChannelRole> {
        specs
            .iter()
            .filter(|s| s.required && !self.is_mapped(s.role))
            .map(|s| s.role)
            .collect()
    }
}

/// One scored candidate for a role.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub channel: String,
    pub score: i32,
}

/// Result of [`suggest_mapping`].
#[derive(Clone, Debug, Default)]
pub struct Suggestion {
    pub mapping: ChannelMapping,
    /// Roles where the top two candidates were within 10 points of each
    /// other; the UI flags these for the user to confirm.
    pub ambiguous: Vec<ChannelRole>,
    /// All candidates with a positive score, best first, per role.
    pub candidates: HashMap<ChannelRole, Vec<Candidate>>,
}

fn name_score(role: ChannelRole, raw_name: &str, custom: Option<&HashMap<String, String>>) -> i32 {
    let lower = raw_name.to_lowercase();
    if role.name_vetoes().iter().any(|v| lower.contains(v)) {
        return 0;
    }
    let normalized = normalize_channel_name_with_custom(raw_name, custom);
    let mut score = 0;
    if role
        .canonical_names()
        .iter()
        .any(|c| c.eq_ignore_ascii_case(&normalized))
    {
        // Duty cycle works for step detection but a true pulse width is the
        // better channel when both are logged.
        score = if normalized.eq_ignore_ascii_case("Duty Cycle") {
            90
        } else {
            100
        };
    } else if role.strong_hints().iter().any(|h| lower.contains(h))
        || role.exact_names().contains(&lower.trim())
    {
        score = 50;
    } else if let Some(meta) = get_spec_metadata(raw_name)
        && role.spec_categories().contains(&meta.category)
        && role.name_hints().iter().any(|h| lower.contains(h))
    {
        score = 60;
    } else if role.name_hints().iter().any(|h| lower.contains(h)) {
        score = 40;
    }
    if score > 0
        && (lower.contains("overall") || lower.contains("avg") || lower.contains("average"))
    {
        score -= 10;
    }
    score
}

/// How well a name fits a role (0: not at all), by name alone, without custom field names.
pub fn name_fit(role: ChannelRole, raw_name: &str) -> i32 {
    name_score(role, raw_name, None)
}

/// The channels whose name fits a role, best first, whatever their values are.
pub fn name_candidates(
    log: &Log,
    role: ChannelRole,
    custom: Option<&HashMap<String, String>>,
) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = log
        .channels
        .iter()
        .map(|c| c.name())
        .map(|channel| Candidate {
            score: name_score(role, &channel, custom),
            channel,
        })
        .filter(|c| c.score > 0)
        .collect();
    found.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.channel.cmp(&b.channel))
    });
    found
}

/// Score every channel in `log` for each role in `specs` and pick the best.
pub fn suggest_mapping(
    log: &Log,
    specs: &[RoleSpec],
    custom: Option<&HashMap<String, String>>,
) -> Suggestion {
    let mut suggestion = Suggestion::default();
    let names: Vec<String> = log.channels.iter().map(|c| c.name()).collect();
    let mut median_cache: HashMap<usize, Option<f64>> = HashMap::new();

    for spec in specs {
        let role = spec.role;
        let mut candidates: Vec<Candidate> = Vec::new();
        for (idx, name) in names.iter().enumerate() {
            let mut score = name_score(role, name, custom);
            if score == 0 {
                continue;
            }
            if role.plausible(0.0).is_some() {
                let med = *median_cache
                    .entry(idx)
                    .or_insert_with(|| median(&log.get_channel_data(idx)));
                match med {
                    Some(m) if role.plausible(m) == Some(true) => {}
                    _ => score = 0,
                }
            }
            if score > 0 {
                candidates.push(Candidate {
                    channel: name.clone(),
                    score,
                });
            }
        }
        candidates.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.channel.cmp(&b.channel))
        });
        if let Some(best) = candidates.first() {
            suggestion
                .mapping
                .assignments
                .insert(role, best.channel.clone());
            if let Some(second) = candidates.get(1)
                && best.score - second.score < 10
            {
                suggestion.ambiguous.push(role);
            }
        }
        if !candidates.is_empty() {
            suggestion.candidates.insert(role, candidates);
        }
    }

    suggestion.mapping.load_kind = if suggestion.mapping.is_mapped(ChannelRole::Map) {
        LoadKind::Map
    } else {
        LoadKind::Tps
    };
    suggestion
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulls_roles_take_the_cars_speed_and_the_pedal() {
        let score = |role, name| name_score(role, name, None);
        use ChannelRole::{AcceleratorPedal, Barometer, Gear, VehicleSpeed};
        for name in ["Vehicle Speed", "Driven Wheel Speed", "GPS Speed", "VSS"] {
            assert!(score(VehicleSpeed, name) >= 40, "{name}");
        }
        for name in ["Engine Speed", "Turbo Speed", "Fan Speed", "Speed Limit"] {
            assert_eq!(score(VehicleSpeed, name), 0, "{name}");
        }
        for name in [
            "Accelerator Pedal Position",
            "Throttle pedal position",
            "Accel. Pedal",
        ] {
            assert!(score(AcceleratorPedal, name) >= 40, "{name}");
        }
        for name in ["Accelerator Pump", "Accel Enrichment", "Throttle Position"] {
            assert_eq!(score(AcceleratorPedal, name), 0, "{name}");
        }
        assert!(score(Gear, "Gear") >= 40);
        assert!(score(Barometer, "Barometric Pressure") >= 40);
        assert_eq!(score(Barometer, "Fuel: Barometric pressure mult"), 0);
    }

    #[test]
    fn name_scores_prefer_canonical_and_penalise_averages() {
        assert_eq!(name_score(ChannelRole::Rpm, "RPM", None), 100);
        assert_eq!(name_score(ChannelRole::Rpm, "Target RPM", None), 0);
        assert_eq!(name_score(ChannelRole::Lambda, "Wideband O2 1", None), 100);
        assert_eq!(
            name_score(ChannelRole::Lambda, "Wideband O2 Overall", None),
            90
        );
        assert_eq!(name_score(ChannelRole::Lambda, "Target Lambda", None), 0);
        assert_eq!(
            name_score(ChannelRole::Lambda, "O2 Sensor Voltage", None),
            0
        );
        assert!(name_score(ChannelRole::PulseWidth, "Injector 1 On Time", None) >= 40);
        assert_eq!(
            name_score(ChannelRole::PulseWidth, "Injection Stage 1 Dead Time", None),
            0
        );
        assert!(name_score(ChannelRole::TpsRate, "TPS DOT", None) >= 40);
        assert_eq!(name_score(ChannelRole::FuelCut, "dfcoActive", None), 50);
        assert_eq!(
            name_score(ChannelRole::FuelCut, "DFCO: Timing retard", None),
            0
        );
        assert_eq!(
            name_score(ChannelRole::FuelCut, "Decel Cut State", None),
            50
        );
        assert_eq!(
            name_score(
                ChannelRole::ClosedLoopState,
                "O2 Control Bank 1 Short Term Fuel Trim",
                None
            ),
            50
        );
        assert_eq!(
            name_score(
                ChannelRole::ClosedLoopState,
                "O2 Control Bank 1 Target",
                None
            ),
            0
        );
        assert_eq!(
            name_score(ChannelRole::Lambda, "lambdaCurrentlyGood", None),
            0
        );
        assert_eq!(name_score(ChannelRole::PulseWidth, "Duty Cycle", None), 90);
        assert!(name_score(ChannelRole::AeActive, "Fuel: TPS AE Active", None) >= 40);
        assert_eq!(
            name_score(ChannelRole::AeActive, "Fuel: TPS AE: reset time", None),
            0
        );
    }

    #[test]
    fn mapping_missing_required() {
        let mut m = ChannelMapping::default();
        let specs = [
            RoleSpec::required(ChannelRole::Rpm),
            RoleSpec::optional(ChannelRole::Clutch),
        ];
        assert_eq!(m.missing_required(&specs), vec![ChannelRole::Rpm]);
        m.set(ChannelRole::Rpm, Some("RPM".into()));
        assert!(m.missing_required(&specs).is_empty());
        m.set(ChannelRole::Rpm, None);
        assert!(!m.is_mapped(ChannelRole::Rpm));
    }
}

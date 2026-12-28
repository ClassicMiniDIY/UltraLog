//! Starter views: ready-made stacked plots chosen from the channels a log has.
//! Design: `docs/plans/2026-12-16-starter-views.md` (C1-C6, V1-V6).
//!
//! A view names roles, not channels (C1). [`find_views`] looks the roles up in one log and
//! returns only the views that log has channels for, with the channels by raw name, so the
//! result applies through the plot layout path (`UltraLogApp::apply_plot_layout`).

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::analysis::health::{LambdaTest, lambda_test};
use crate::analysis::tables::channel_map::{ChannelRole, name_candidates};
use crate::analysis::tables::stats::percentile;
use crate::layouts::{LayoutChannel, LayoutPlot, PlotLayout};
use crate::parsers::types::Log;

/// The starter views, in the order they are offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ViewKind {
    Overview,
    Fuel,
    Boost,
    Ignition,
    Temperatures,
    Track,
}

impl ViewKind {
    pub const ALL: [ViewKind; 6] = [
        ViewKind::Overview,
        ViewKind::Fuel,
        ViewKind::Boost,
        ViewKind::Ignition,
        ViewKind::Temperatures,
        ViewKind::Track,
    ];

    /// The id under `views.` in the locale files.
    pub fn id(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Fuel => "fuel",
            Self::Boost => "boost",
            Self::Ignition => "ignition",
            Self::Temperatures => "temperatures",
            Self::Track => "track",
        }
    }
}

/// One plot of a view: the id of its title under `views.plot.` and its channels by raw name.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewPlot {
    pub title: &'static str,
    pub channels: Vec<String>,
}

/// A view this log has channels for. Plots without channels are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct StarterView {
    pub kind: ViewKind,
    pub plots: Vec<ViewPlot>,
}

impl StarterView {
    /// The view as a stacked plot layout with *Same scale* on in every plot. `title` gives
    /// each plot its name from its title id.
    pub fn layout(&self, height_px: f32, title: impl Fn(&str) -> String) -> PlotLayout {
        PlotLayout {
            name: self.kind.id().to_string(),
            stacked: true,
            plots: self
                .plots
                .iter()
                .map(|p| LayoutPlot {
                    name: title(p.title),
                    height_px,
                    collapsed: false,
                    channels: p
                        .channels
                        .iter()
                        .map(|name| LayoutChannel {
                            name: name.clone(),
                            computed: false,
                        })
                        .collect(),
                    same_scale: true,
                })
                .collect(),
        }
    }

    pub fn channel_count(&self) -> usize {
        self.plots.iter().map(|p| p.channels.len()).sum()
    }
}

/// MAP above this many kPa absolute counts as boost (V3).
const BOOST_KPA: f64 = 110.0;
/// ... for this long ...
const BOOST_HOLD_S: f64 = 0.5;
/// ... with the engine above this speed.
const BOOST_RPM: f64 = 1500.0;
const ATMOSPHERE_KPA: f64 = 101.325;

/// Looks up roles in one log, each once.
struct Finder<'a> {
    log: &'a Log,
    custom: &'a HashMap<String, String>,
    picks: &'a BTreeMap<ChannelRole, String>,
    found: HashMap<ChannelRole, Option<usize>>,
}

impl<'a> Finder<'a> {
    fn values(&self, index: usize) -> Option<&'a [f64]> {
        self.log
            .channel(index)
            .filter(|v| v.len() == self.log.times.len() && !v.is_empty())
    }

    fn get(&mut self, role: ChannelRole) -> Option<usize> {
        if let Some(found) = self.found.get(&role) {
            return *found;
        }
        let found = self.lookup(role);
        self.found.insert(role, found);
        found
    }

    fn lookup(&mut self, role: ChannelRole) -> Option<usize> {
        let position = |name: &str| self.log.channels.iter().position(|c| c.name() == name);
        // C6: the user's pick in Health counts, also the pick None.
        match self.picks.get(&role) {
            Some(name) if name.is_empty() => return None,
            Some(name) => {
                if let Some(index) = position(name) {
                    return self.values(index).map(|_| index);
                }
            }
            None => {}
        }
        let mut candidates = name_candidates(self.log, role, Some(self.custom));
        // C3: the word "target" alone does not make a lambda target.
        if role == ChannelRole::LambdaTarget {
            candidates.retain(|c| c.score > 40);
        }
        // C2: only the best name; another only when its name fits equally well.
        let top = candidates.first()?.score;
        candidates
            .iter()
            .take_while(|c| c.score == top)
            .filter_map(|c| position(&c.channel))
            .find(|&index| {
                let Some(values) = self.values(index) else {
                    return false;
                };
                if constant(values) {
                    return false;
                }
                let unit = self.log.channels[index].unit();
                match role {
                    // C5
                    ChannelRole::Lambda => lambda_test(values, unit) == LambdaTest::Works,
                    ChannelRole::LambdaTarget => {
                        lambda_test(values, unit) != LambdaTest::Implausible
                    }
                    _ => true,
                }
            })
    }

    /// V3: MAP above 110 kPa absolute for half a second with the engine above 1500 RPM.
    fn boosted(&mut self) -> bool {
        let Some(map) = self.get(ChannelRole::Map) else {
            return false;
        };
        let rpm = self.get(ChannelRole::Rpm).and_then(|i| self.values(i));
        let times = &self.log.times;
        let Some(values) = self.values(map) else {
            return false;
        };
        let Some(kpa) = absolute_kpa(values, self.log.channels[map].unit()) else {
            return false;
        };
        let mut start: Option<f64> = None;
        for (i, &p) in kpa.iter().enumerate() {
            let engine = rpm.is_none_or(|r| r[i] > BOOST_RPM);
            if p > BOOST_KPA && engine {
                let from = *start.get_or_insert(times[i]);
                if times[i] - from >= BOOST_HOLD_S {
                    return true;
                }
            } else {
                start = None;
            }
        }
        false
    }
}

fn constant(values: &[f64]) -> bool {
    let mut finite = values.iter().filter(|v| v.is_finite());
    let first = finite.next();
    first.is_none_or(|f| finite.all(|v| v == f))
}

/// MAP in kPa absolute. A log whose MAP is mostly below -5 kPa at its 5th percentile is gauge
/// (Haltech) and gets one atmosphere added. `None` for a unit that is not a pressure.
fn absolute_kpa(values: &[f64], unit: &str) -> Option<Vec<f64>> {
    // The units the Health report reads too (`health::absolute_kpa`), so the two agree
    let factor = match unit.trim().to_lowercase().as_str() {
        "kpa" | "" => 1.0,
        "bar" => 100.0,
        "mbar" | "hpa" => 0.1,
        u if u.contains("psi") => 6.894_757,
        u if u.contains("inhg") => 3.386_389,
        _ => return None,
    };
    let kpa: Vec<f64> = values.iter().map(|v| v * factor).collect();
    let gauge = percentile(&kpa, 5.0)? < -5.0;
    Some(if gauge {
        kpa.iter().map(|v| v + ATMOSPHERE_KPA).collect()
    } else {
        kpa
    })
}

/// A plot's title id and the channels found for its roles.
type PlotRoles = (&'static str, Vec<Option<usize>>);

/// The views `log` has channels for, in [`ViewKind::ALL`] order. `picks` are the user's
/// channel picks from the health report (C6): an empty name means none.
/// The channel of each role in `roles`, found as the starter views find theirs (C2: the best
/// name only, a Health pick first). For the starter buttons of the Histogram and the Scatter
/// Plot.
pub fn find_roles(
    log: &Log,
    custom: &HashMap<String, String>,
    picks: &BTreeMap<ChannelRole, String>,
    roles: &[ChannelRole],
) -> HashMap<ChannelRole, usize> {
    let mut f = Finder {
        log,
        custom,
        picks,
        found: HashMap::new(),
    };
    roles
        .iter()
        .filter_map(|role| f.get(*role).map(|index| (*role, index)))
        .collect()
}

pub fn find_views(
    log: &Log,
    custom: &HashMap<String, String>,
    picks: &BTreeMap<ChannelRole, String>,
) -> Vec<StarterView> {
    use ChannelRole as R;
    let mut f = Finder {
        log,
        custom,
        picks,
        found: HashMap::new(),
    };
    let rpm = f.get(R::Rpm);
    let speed = f.get(R::VehicleSpeed);
    let throttle = f.get(R::AcceleratorPedal).or_else(|| f.get(R::Tps));
    let map = f.get(R::Map);
    let lambda = f.get(R::Lambda);
    // C3: a target only beside a measured lambda
    let target = lambda
        .and_then(|_| f.get(R::LambdaTarget))
        .filter(|t| Some(*t) != lambda);
    let boost_target = f.get(R::BoostTarget);
    let ignition = f.get(R::IgnitionTiming);
    let knock = [f.get(R::KnockRetard), f.get(R::KnockCount)];
    let lateral = f.get(R::LateralG);
    let longitudinal = f.get(R::LongitudinalG);
    let temps = [
        f.get(R::CoolantTemp),
        f.get(R::OilTemp),
        f.get(R::IntakeAirTemp),
    ];
    let pressures = [f.get(R::OilPressure), f.get(R::FuelPressure)];

    let mut views = Vec::new();
    for kind in ViewKind::ALL {
        let (offered, plots): (bool, Vec<PlotRoles>) = match kind {
            ViewKind::Overview => (
                [rpm, speed, throttle, map, lambda].iter().flatten().count() >= 3,
                vec![
                    ("engine", vec![rpm, speed]),
                    ("throttle", vec![throttle]),
                    ("load", vec![map]),
                    ("mixture", vec![lambda, target]),
                ],
            ),
            ViewKind::Fuel => (
                lambda.is_some() && (rpm.is_some() || map.is_some()),
                vec![
                    ("mixture", vec![lambda, target]),
                    (
                        "trims",
                        vec![f.get(R::ShortTermTrim), f.get(R::LongTermTrim)],
                    ),
                    (
                        "injectors",
                        vec![f.get(R::PulseWidth), f.get(R::InjectorDuty)],
                    ),
                    ("engine", vec![rpm, map]),
                ],
            ),
            ViewKind::Boost => (
                // A boost target alone counts only in a log without MAP (V3).
                if map.is_some() {
                    f.boosted()
                } else {
                    boost_target.is_some()
                },
                vec![
                    ("boost", vec![map, boost_target]),
                    ("boost_output", vec![f.get(R::BoostOutput)]),
                    ("engine", vec![rpm, throttle]),
                ],
            ),
            ViewKind::Ignition => (
                ignition.is_some() || knock.iter().any(Option::is_some),
                vec![
                    ("timing", vec![ignition]),
                    ("knock", knock.to_vec()),
                    ("engine", vec![rpm, map]),
                ],
            ),
            ViewKind::Temperatures => (
                temps.iter().chain(&pressures).any(Option::is_some),
                vec![
                    ("temperatures", temps.to_vec()),
                    ("pressures", pressures.to_vec()),
                    ("battery", vec![f.get(R::Battery)]),
                    ("engine", vec![rpm]),
                ],
            ),
            ViewKind::Track => (
                lateral.is_some() || longitudinal.is_some(),
                vec![
                    ("speed", vec![speed, f.get(R::Gear)]),
                    ("driver", vec![throttle, f.get(R::Brake)]),
                    ("g", vec![lateral, longitudinal]),
                    ("engine", vec![rpm]),
                ],
            ),
        };
        if !offered {
            continue;
        }
        // C4: a channel is in a view once.
        let mut used = HashSet::new();
        let plots: Vec<ViewPlot> = plots
            .into_iter()
            .map(|(title, channels)| ViewPlot {
                title,
                channels: channels
                    .into_iter()
                    .flatten()
                    .filter(|i| used.insert(*i))
                    .map(|i| log.channels[i].name())
                    .collect(),
            })
            .filter(|p| !p.channels.is_empty())
            .collect();
        if !plots.is_empty() {
            views.push(StarterView { kind, plots });
        }
    }
    views
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tables::synthetic::SyntheticLog;

    /// 60 s at 10 Hz: an engine that idles, then pulls with boost for 2 s.
    fn drive() -> SyntheticLog {
        let mut s = SyntheticLog::new(10.0, 60.0);
        let n = s.times.len();
        let wave =
            |i: usize, lo: f64, hi: f64| lo + (hi - lo) * ((i as f64 * 0.05).sin() * 0.5 + 0.5);
        s.add("RPM", (0..n).map(|i| wave(i, 900.0, 6000.0)).collect());
        s.add("TPS", (0..n).map(|i| wave(i, 0.0, 100.0)).collect());
        s.add("MAP", (0..n).map(|i| wave(i, 30.0, 100.0)).collect());
        s.add("Lambda 1", (0..n).map(|i| wave(i, 0.8, 1.1)).collect());
        s.add(
            "Target Lambda",
            (0..n).map(|i| wave(i, 0.85, 1.0)).collect(),
        );
        s.add(
            "Coolant Temp",
            (0..n).map(|i| 80.0 + i as f64 * 0.01).collect(),
        );
        s
    }

    fn views(s: &SyntheticLog) -> Vec<StarterView> {
        find_views(&s.log, &HashMap::new(), &BTreeMap::new())
    }

    fn kinds(v: &[StarterView]) -> Vec<ViewKind> {
        v.iter().map(|v| v.kind).collect()
    }

    fn view(v: &[StarterView], kind: ViewKind) -> Vec<Vec<String>> {
        v.iter()
            .find(|v| v.kind == kind)
            .map(|v| v.plots.iter().map(|p| p.channels.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn offers_the_views_the_log_has_channels_for() {
        let s = drive();
        let v = views(&s);
        assert_eq!(
            kinds(&v),
            [ViewKind::Overview, ViewKind::Fuel, ViewKind::Temperatures]
        );
        assert_eq!(
            view(&v, ViewKind::Overview),
            [
                vec!["RPM"],
                vec!["TPS"],
                vec!["MAP"],
                vec!["Lambda 1", "Target Lambda"]
            ]
        );
        assert_eq!(
            view(&v, ViewKind::Fuel),
            [vec!["Lambda 1", "Target Lambda"], vec!["RPM", "MAP"]]
        );
    }

    #[test]
    fn boost_needs_boost() {
        let mut s = drive();
        let n = s.times.len();
        // 1 s at 150 kPa while the engine idles: not boost
        let mut map: Vec<f64> = s.column("MAP");
        let rpm = s.column("RPM");
        let idle = (0..n).find(|&i| rpm[i] < 1500.0).unwrap();
        for v in map.iter_mut().skip(idle).take(10) {
            *v = 150.0;
        }
        s.replace("MAP", map.clone());
        assert!(!kinds(&views(&s)).contains(&ViewKind::Boost));
        // 1 s at 150 kPa at 5000 RPM: boost
        let pull = (0..n).find(|&i| rpm[i] > 5000.0).unwrap();
        for v in map.iter_mut().skip(pull).take(10) {
            *v = 150.0;
        }
        let mut fast = rpm.clone();
        for v in fast.iter_mut().skip(pull).take(10) {
            *v = 5000.0;
        }
        s.replace("MAP", map);
        s.replace("RPM", fast);
        assert!(kinds(&views(&s)).contains(&ViewKind::Boost));
    }

    #[test]
    fn leaves_out_constant_channels_and_weaker_names() {
        let mut s = drive();
        // The real lambda is constant (not connected); `O2 Sensor Raw` must not stand in for it.
        s.replace("Lambda 1", vec![0.0; s.times.len()]);
        let n = s.times.len();
        s.add(
            "O2 Feedback",
            (0..n).map(|i| 0.9 + i as f64 * 1e-3).collect(),
        );
        let v = views(&s);
        assert!(!kinds(&v).contains(&ViewKind::Fuel));
        assert_eq!(view(&v, ViewKind::Overview).last().unwrap(), &vec!["MAP"]);
    }

    #[test]
    fn a_target_needs_a_lambda_name_and_a_measured_lambda() {
        let mut s = SyntheticLog::new(10.0, 60.0);
        let n = s.times.len();
        let wave = |i: usize| (i as f64 * 0.05).sin();
        s.add("RPM", (0..n).map(|i| 3000.0 + 1000.0 * wave(i)).collect());
        s.add("MAP", (0..n).map(|i| 60.0 + 20.0 * wave(i)).collect());
        s.add("TPS", (0..n).map(|i| 50.0 + 20.0 * wave(i)).collect());
        s.add("Lambda", (0..n).map(|i| 1.0 + 0.1 * wave(i)).collect());
        s.add(
            "E-Throttle 1 Target",
            (0..n).map(|i| 1.0 + 0.1 * wave(i)).collect(),
        );
        let v = views(&s);
        assert_eq!(view(&v, ViewKind::Fuel)[0], vec!["Lambda"]);
    }

    #[test]
    fn a_pick_in_health_counts_also_none() {
        let s = drive();
        let mut picks = BTreeMap::new();
        picks.insert(ChannelRole::LambdaTarget, String::new());
        picks.insert(ChannelRole::Rpm, "TPS".to_string());
        let v = find_views(&s.log, &HashMap::new(), &picks);
        // TPS is RPM now, so the throttle plot drops it (C4)
        assert_eq!(
            view(&v, ViewKind::Overview),
            [vec!["TPS"], vec!["MAP"], vec!["Lambda 1"]]
        );
    }

    #[test]
    fn the_layout_turns_same_scale_on() {
        let v = views(&drive());
        let layout = v[0].layout(200.0, |id| id.to_uppercase());
        assert!(layout.stacked);
        assert!(layout.plots.iter().all(|p| p.same_scale));
        assert_eq!(layout.plots[0].name, "ENGINE");
        assert_eq!(layout.channel_count(), v[0].channel_count());
    }

    #[test]
    fn absolute_pressure_from_gauge_and_other_units() {
        assert_eq!(
            absolute_kpa(&[-60.0, -50.0, 20.0], "kPa").unwrap()[2],
            121.325
        );
        assert_eq!(
            absolute_kpa(&[40.0, 100.0, 150.0], "kPa").unwrap()[2],
            150.0
        );
        assert!((absolute_kpa(&[10.0, 14.7, 20.0], "psi").unwrap()[1] - 101.35).abs() < 0.1);
        assert!(absolute_kpa(&[1.0], "V").is_none());
        assert!((absolute_kpa(&[1013.0], "hPa").unwrap()[0] - 101.3).abs() < 0.01);
        assert!((absolute_kpa(&[29.92], "inHg").unwrap()[0] - 101.32).abs() < 0.1);
    }
}

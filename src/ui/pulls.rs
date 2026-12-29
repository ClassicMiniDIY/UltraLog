//! The Pulls tool: full-throttle pulls of every open log on one RPM axis, with estimated wheel
//! power. The finding and the power formula are in [`crate::analysis::pulls`], saved cars in
//! [`crate::vehicles`].

use crate::i18n::MCP_LOCALE;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use eframe::egui;
use egui_plot::{Line, LineStyle, Plot, PlotPoints};
use rust_i18n::t;

use crate::analysis::pulls::{
    self, CurvePoint, Found, NoPower, Physics, Pull, PullChannels, Smoothing, Weather, to_kpa,
};
use crate::analysis::tables::channel_map::{
    ChannelMapping, ChannelRole, RoleSpec, suggest_mapping,
};
use crate::app::UltraLogApp;
use crate::markers::Marker;
use crate::state::{ActiveTool, LoadedFile};
use crate::ui::components::{self, Kind, Status, icon};
use crate::ui::export_sheet::{
    Body, ChartAxes, ChartModel, ExtraLine, SeriesModel, Sheet, nice_step,
};
use crate::ui::plot_style::{self, PlotStyle, SeriesRow};
use crate::ui::theme;
use crate::ui::theme::tokens::space;
use crate::units::PowerUnit;
use crate::vehicles::{
    GearPick, KMH_PER_1000, PullSetup, PullSetupFile, Vehicle, VehicleLibrary,
    kmh_per_1000_from_gearing,
};

/// Pulls drawn at one time.
pub const MAX_TICKED: usize = 8;
/// A measured ratio this near a gear of the car is that gear. Neighbouring gears are 20 % or
/// more apart, and an uncalibrated speed sensor is some % off.
const CAR_GEAR: f64 = 0.08;

/// The channels the tool reads.
const ROLES: [ChannelRole; 8] = [
    ChannelRole::Rpm,
    ChannelRole::AcceleratorPedal,
    ChannelRole::Tps,
    ChannelRole::VehicleSpeed,
    ChannelRole::Gear,
    ChannelRole::FuelCut,
    ChannelRole::CutActive,
    ChannelRole::Barometer,
];

/// The pulls of one open log.
struct LogPulls {
    file: PullSetupFile,
    /// Changed in memory and not written yet (see `PullsState::hold`).
    pending: bool,
    mapping: ChannelMapping,
    found: Found,
    /// Scanned but not yet drawn in the Pulls view: the view ticks its default pull and shows
    /// the load problem then, so a scan from MCP changes nothing on the screen (P5).
    unseen: bool,
    /// A problem reading the saved choices, kept for the view and for MCP.
    load_warning: Option<String>,
    /// The channel the lower plot shows while the user has picked none: boost, else lambda.
    auto_channel: Option<String>,
    /// `auto_channel` is boost (else lambda).
    auto_boost: bool,
}

impl LogPulls {
    fn setup(&self) -> PullSetup {
        self.file.items.first().cloned().unwrap_or_default()
    }
}

/// A pull drawn on the plots, with its colour.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ticked {
    load_id: u64,
    pull: usize,
    slot: usize,
}

/// Wheel power, or crank power when the car has a drivetrain loss.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum At {
    #[default]
    Wheel,
    Crank,
}

/// Why a log gives no gear ratio for a pull (H1). "Gear needed" meant all three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RatioCause {
    /// No speed channel is mapped.
    NoSpeed,
    /// The speed channel states no unit and the user has chosen none.
    NoUnit,
    /// Speed and RPM did not hold one ratio during the pull.
    NotSteady,
}

/// One pull with everything that is shown of it.
#[derive(Clone, Debug)]
pub(crate) struct PullView {
    pub load_id: u64,
    pub file_index: usize,
    pub index: usize,
    /// `#3`, with the log's name when several logs have pulls on the chart.
    pub label: String,
    pub pull: Pull,
    pub gear: Option<String>,
    pub kmh_per_1000: Option<f64>,
    pub curve: Result<Vec<CurvePoint>, NoPower>,
    /// The compared channel over RPM, in the display unit.
    pub channel: Vec<[f64; 2]>,
    /// Why this log gives no gear ratio, when it gives none.
    cause: RatioCause,
    /// The values the power was worked out with.
    physics: Option<Physics>,
    loss_pct: f64,
    slot: Option<usize>,
}

#[derive(Default)]
pub struct PullsState {
    pub(crate) vehicles: VehicleLibrary,
    /// Where the choices per log are kept; `None` in tests.
    pub(crate) dir: Option<PathBuf>,
    logs: HashMap<u64, LogPulls>,
    ticked: Vec<Ticked>,
    smoothing: Smoothing,
    at: At,
    /// A custom normalization changed: map every scanned log again.
    pub(crate) stale: bool,
    /// The channel on the lower plot, when the user picked one (or picked none).
    channel: Option<String>,
    /// The user used the compared-channel picker. Until then each log shows its
    /// `LogPulls::auto_channel`.
    channel_picked: bool,
    /// The car chosen last in this session: offered on a log that has none (H7).
    last_car: Option<String>,
    /// The weight typed in the setup card before a car exists, in kg.
    new_mass_kg: f64,
    /// The mouse button is down: a dragged number changes on every frame, and is written once
    /// when the button is released.
    hold: bool,
    vehicles_pending: bool,
    /// Gear ratio, final drive and tyre circumference (mm) of the calculator.
    gearing: [f64; 3],
    view: Option<(String, Rc<Vec<PullView>>)>,
}

impl PullsState {
    /// With the saved cars.
    pub fn load() -> Self {
        let mut vehicles = VehicleLibrary::load();
        // Ids made up on load change on every read: put them on disk now, or the next refresh
        // makes new ones and the first edit (and any car chosen before it) is lost
        if VehicleLibrary::default_path().is_some_and(|p| crate::vehicles::ids_missing(&p))
            && let Err(e) = vehicles.save()
        {
            tracing::warn!("Could not save the ids of the cars: {e}");
        }
        Self {
            vehicles,
            dir: crate::settings::UserSettings::get_config_dir().map(|d| d.join("pulls")),
            ..Self::default()
        }
    }

    /// The car chosen for a log.
    fn car(&self, setup: &PullSetup) -> Option<&Vehicle> {
        let id = setup.vehicle.as_deref()?;
        self.vehicles.items.iter().find(|c| c.id == id)
    }

    /// Drop what is known of a log: it was closed, or its time axis changed.
    pub(crate) fn forget(&mut self, load_id: u64) {
        self.logs.remove(&load_id);
        self.ticked.retain(|t| t.load_id != load_id);
        self.view = None;
    }

    fn tick(&mut self, load_id: u64, pull: usize, on: bool) -> bool {
        self.ticked
            .retain(|t| (t.load_id, t.pull) != (load_id, pull));
        if on {
            let free = (0..MAX_TICKED).find(|s| self.ticked.iter().all(|t| t.slot != *s));
            let Some(slot) = free else {
                return false;
            };
            self.ticked.push(Ticked {
                load_id,
                pull,
                slot,
            });
        }
        true
    }
}

/// Map the channels: the user's picks first, then the suggestion, without channels that are
/// always 0.
fn map_channels(
    file: &LoadedFile,
    setup: &PullSetup,
    custom: &HashMap<String, String>,
) -> ChannelMapping {
    let roles: Vec<RoleSpec> = ROLES.iter().map(|r| RoleSpec::optional(*r)).collect();
    let suggestion = suggest_mapping(&file.log, &roles, Some(custom));
    let mut mapping = suggestion.mapping;
    let alive = |name: &str| {
        column(file, name).is_some_and(|v| v.iter().any(|x| x.is_finite() && *x != 0.0))
    };
    for role in [
        ChannelRole::AcceleratorPedal,
        ChannelRole::Tps,
        ChannelRole::VehicleSpeed,
        ChannelRole::Barometer,
    ] {
        let names = suggestion.candidates.get(&role);
        let names: Vec<&str> = names
            .into_iter()
            .flatten()
            .map(|c| c.channel.as_str())
            .collect();
        let driven = |n: &&&str| n.to_lowercase().contains("driven");
        let best = names
            .iter()
            .filter(driven)
            .chain(names.iter())
            .find(|n| alive(n));
        mapping.set(role, best.map(|n| n.to_string()));
    }
    for (role, name) in &setup.channels {
        if name.is_empty() || column(file, name).is_some() {
            mapping.set(*role, Some(name.clone()));
        }
    }
    mapping
}

fn column<'a>(file: &'a LoadedFile, name: &str) -> Option<&'a [f64]> {
    let i = file.log.channels.iter().position(|c| c.name() == name)?;
    file.log.channel(i)
}

fn speed_to_mps(file: &LoadedFile, name: &str, setup: &PullSetup) -> Option<f64> {
    let channel = file.log.channels.iter().find(|c| c.name() == name)?;
    crate::expression::speed_unit_to_mps(channel.unit()).or(setup.speed_unit_mps)
}

fn pull_channels<'a>(
    file: &'a LoadedFile,
    mapping: &ChannelMapping,
    setup: &PullSetup,
) -> PullChannels<'a> {
    let get = |role| column(file, mapping.get(role)?);
    let to_mps = mapping
        .get(ChannelRole::VehicleSpeed)
        .and_then(|n| speed_to_mps(file, n, setup));
    PullChannels {
        times: file.log.get_times_as_f64(),
        rpm: get(ChannelRole::Rpm).unwrap_or(&[]),
        throttle: get(ChannelRole::AcceleratorPedal).or_else(|| get(ChannelRole::Tps)),
        // Without a unit the speed gives no ratio: a guess would give a wrong power
        speed: to_mps.and_then(|_| get(ChannelRole::VehicleSpeed)),
        speed_to_mps: to_mps.unwrap_or(1.0),
        gear: get(ChannelRole::Gear),
        cuts: [get(ChannelRole::FuelCut), get(ChannelRole::CutActive)],
    }
}

/// The gear and ratio (km/h per 1000 RPM) the power of a pull is worked out with: the gear
/// picked by hand, else the car's gear nearest to the measured ratio, else that ratio.
fn gear_of(
    pull: &Pull,
    found: &Found,
    setup: &PullSetup,
    car: Option<&Vehicle>,
) -> (Option<String>, Option<f64>) {
    let gears = car.map_or(&[][..], |c| &c.gears);
    let picked = setup
        .gears
        .iter()
        .find(|p| (pull.first..=pull.last).contains(&p.record))
        .and_then(|p| gears.iter().find(|g| g.id == p.gear));
    if let Some(g) = picked {
        return (Some(g.name.clone()), Some(g.kmh_per_1000));
    }
    let Some(measured) = pull.gear.and_then(|g| found.gears.get(g)) else {
        return (None, None);
    };
    let measured = measured * KMH_PER_1000;
    let off = |g: &&crate::vehicles::Gear| (g.kmh_per_1000 / measured - 1.0).abs();
    let nearest = gears
        .iter()
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .filter(|g| off(g) <= CAR_GEAR);
    match nearest {
        Some(g) => (Some(g.name.clone()), Some(g.kmh_per_1000)),
        None => (gear_letter(pull.gear), Some(measured)),
    }
}

/// A measured gear: A, B, ... from the lowest.
fn gear_letter(gear: Option<usize>) -> Option<String> {
    gear.map(|g| char::from(b'A' + (g % 26) as u8).to_string())
}

impl UltraLogApp {
    /// What the armed *Delete* of a car says: the open logs whose setup uses the car, so the
    /// user sees what the delete takes away (F8). Logs that are not open are not known here.
    pub(crate) fn delete_car_confirm_text(&self, id: &str) -> String {
        const SHOWN: usize = 3;
        let users: Vec<&str> = self
            .files
            .iter()
            .filter(|f| {
                self.pulls
                    .logs
                    .get(&f.load_id)
                    .is_some_and(|l| l.setup().vehicle.as_deref() == Some(id))
            })
            .map(|f| f.name.as_str())
            .collect();
        if users.is_empty() {
            return t!("layouts.confirm_delete").to_string();
        }
        let mut names = users[..users.len().min(SHOWN)].join(", ");
        if users.len() > SHOWN {
            names.push_str(&format!(", +{}", users.len() - SHOWN));
        }
        t!("pulls.delete_car_used", logs = names).to_string()
    }

    /// Find the pulls of every open log that has none yet.
    pub(crate) fn find_all_pulls(&mut self) {
        for file_index in 0..self.files.len() {
            let file = &self.files[file_index];
            if self.pulls.logs.contains_key(&file.load_id) {
                continue;
            }
            let mut saved = match (&self.pulls.dir, &file.content_id) {
                (Some(dir), Some(id)) => PullSetupFile::load_from(dir.join(format!("{id}.json"))),
                _ => PullSetupFile::default(),
            };
            let warning = saved.take_load_warning();
            if saved.items.is_empty() {
                saved.items.push(PullSetup::default());
            }
            let load_id = file.load_id;
            self.pulls.logs.insert(
                load_id,
                LogPulls {
                    file: saved,
                    pending: false,
                    mapping: ChannelMapping::default(),
                    found: Found::default(),
                    unseen: true,
                    load_warning: warning,
                    auto_channel: None,
                    auto_boost: false,
                },
            );
            self.rescan_pulls(file_index);
        }
    }

    /// The Pulls view draws logs it has not drawn before: their load problems are shown, and
    /// with nothing ticked the longest pull of the first such log is ticked, so there is
    /// something to look at.
    pub(crate) fn settle_new_pulls(&mut self) {
        self.find_all_pulls();
        for file_index in 0..self.files.len() {
            let load_id = self.files[file_index].load_id;
            let Some(log) = self.pulls.logs.get_mut(&load_id) else {
                continue;
            };
            if !std::mem::take(&mut log.unseen) {
                continue;
            }
            let warning = log.load_warning.clone();
            let longest = log
                .found
                .pulls
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.slip)
                .max_by(|a, b| {
                    let gain = |p: &Pull| p.rpm_to - p.rpm_from;
                    gain(a.1).total_cmp(&gain(b.1))
                })
                .map(|(i, _)| i);
            if let Some(details) = warning {
                self.show_toast_warning(&t!("pulls.load_problem", details = details));
            }
            if let (true, Some(i)) = (self.pulls.ticked.is_empty(), longest) {
                self.pulls.tick(load_id, i, true);
            }
        }
    }

    /// Map the channels of every scanned log again, after a custom normalization changed.
    pub(crate) fn rescan_all_pulls(&mut self) {
        for i in 0..self.files.len() {
            self.rescan_pulls(i);
        }
    }

    /// Map the channels and find the pulls of one log again.
    fn rescan_pulls(&mut self, file_index: usize) {
        let file = &self.files[file_index];
        let Some(log) = self.pulls.logs.get_mut(&file.load_id) else {
            return;
        };
        let setup = log.setup();
        log.mapping = map_channels(file, &setup, &self.custom_normalizations);
        // What to show over RPM while there is no power: boost, else lambda (A2)
        let wanted = [ChannelRole::Map, ChannelRole::Lambda];
        let roles = crate::starter_views::find_roles(
            &file.log,
            &self.custom_normalizations,
            &std::collections::BTreeMap::new(),
            &wanted,
        );
        let rescanned = file.load_id;
        log.auto_boost = roles.contains_key(&ChannelRole::Map);
        log.auto_channel = wanted
            .iter()
            .find_map(|r| roles.get(r))
            .and_then(|i| file.log.channels.get(*i))
            .map(|c| c.name());
        // The cause of a missing ratio is read from the mapping made above
        self.pulls.view = None;
        let channels = pull_channels(file, &log.mapping, &setup);
        let found = pulls::find_pulls(&channels, setup.full_throttle);
        // Ticks stay on pulls that are still there
        let (old, load_id) = (&log.found.pulls, file.load_id);
        self.pulls.ticked.retain_mut(|t| {
            if t.load_id != load_id {
                return true;
            }
            let Some(was) = old.get(t.pull) else {
                return false;
            };
            let now = |p: &Pull| p.first <= was.last && p.last >= was.first;
            let at = found.pulls.iter().position(now);
            t.pull = at.unwrap_or(0);
            at.is_some()
        });
        // Two pulls can have become one
        let mut seen = std::collections::HashSet::new();
        self.pulls
            .ticked
            .retain(|t| seen.insert((t.load_id, t.pull)));
        log.found = found;
        // The bar counts the pulls of the scan before
        self.drop_review_of(rescanned, Some(ActiveTool::Pulls));
    }

    /// Change what was chosen for a log, and save it.
    pub(crate) fn change_pull_setup(
        &mut self,
        file_index: usize,
        rescan: bool,
        change: impl FnOnce(&mut PullSetup),
    ) {
        let load_id = self.files[file_index].load_id;
        let name = self.files[file_index].name.clone();
        let Some(log) = self.pulls.logs.get_mut(&load_id) else {
            return;
        };
        if !log.pending {
            log.file.refresh();
        }
        if log.file.items.is_empty() {
            log.file.items.push(PullSetup::default());
        }
        change(&mut log.file.items[0]);
        log.file.items[0].name = name;
        log.pending = true;
        if rescan {
            self.rescan_pulls(file_index);
        }
        if !self.pulls.hold {
            self.save_pull_setup(file_index);
        }
    }

    fn save_pull_setup(&mut self, file_index: usize) {
        let file = &self.files[file_index];
        let (load_id, content_id) = (file.load_id, file.content_id.clone());
        let Some(log) = self.pulls.logs.get_mut(&load_id) else {
            return;
        };
        log.pending = false;
        if let Err(details) = log.file.save() {
            self.show_toast_error(&t!("pulls.save_failed", details = details));
        }
        // The same log open a second time has the same choices
        for i in 0..self.files.len() {
            let other = &self.files[i];
            if content_id.is_none() || other.load_id == load_id || other.content_id != content_id {
                continue;
            }
            if let Some(log) = self.pulls.logs.get_mut(&other.load_id) {
                log.file.refresh();
                self.rescan_pulls(i);
            }
        }
    }

    fn save_vehicles(&mut self) {
        self.pulls.vehicles_pending = false;
        if let Err(details) = self.pulls.vehicles.save() {
            self.show_toast_error(&t!("pulls.save_failed", details = details));
        }
    }

    /// Once per frame: write what a drag changed when the mouse button is up again.
    pub(crate) fn settle_pull_changes(&mut self, button_down: bool) {
        self.pulls.hold = button_down;
        if button_down {
            return;
        }
        if self.pulls.vehicles_pending {
            self.save_vehicles();
        }
        if std::mem::take(&mut self.pulls.stale) {
            self.rescan_all_pulls();
        }
        for i in 0..self.files.len() {
            let log = self.pulls.logs.get(&self.files[i].load_id);
            if log.is_some_and(|l| l.pending) {
                self.save_pull_setup(i);
            }
        }
    }

    /// Change the saved cars, and save them.
    pub(crate) fn change_vehicles(&mut self, change: impl FnOnce(&mut Vec<Vehicle>)) {
        if !self.pulls.vehicles_pending {
            self.pulls.vehicles.refresh();
        }
        change(&mut self.pulls.vehicles.items);
        self.pulls.vehicles_pending = true;
        if !self.pulls.hold {
            self.save_vehicles();
        }
    }

    /// Every pull of every open log, with its power. Worked out again only when an input changed.
    pub(crate) fn pull_views(&mut self) -> Rc<Vec<PullView>> {
        self.find_all_pulls();
        let setups: Vec<(u64, PullSetup)> = self
            .files
            .iter()
            .filter_map(|f| Some((f.load_id, self.pulls.logs.get(&f.load_id)?.setup())))
            .collect();
        let state = &self.pulls;
        // A computed channel can be recalculated in place, so its size and ends are in the key
        let compared: Vec<_> = (0..self.files.len())
            .filter_map(|f| {
                let data = self.get_channel_data_ref(f, self.pull_channel_index(f)?);
                Some((f, data.as_ptr() as usize, data.len()))
            })
            .collect();
        let key = format!(
            "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
            state.vehicles.items,
            setups,
            state.ticked,
            state.smoothing,
            state.channel,
            state.channel_picked,
            compared,
            self.unit_preferences
        );
        if let Some((k, view)) = &state.view
            && *k == key
        {
            return view.clone();
        }
        let view = Rc::new(self.build_pull_views());
        self.pulls.view = Some((key, view.clone()));
        view
    }

    /// The channel a log shows on the lower plot: the user's pick, else boost or lambda.
    fn pull_channel_name(&self, file_index: usize) -> Option<String> {
        if self.pulls.channel_picked {
            return self.pulls.channel.clone();
        }
        let file = self.files.get(file_index)?;
        let log = self.pulls.logs.get(&file.load_id)?;
        // One plot has one axis and one title: when a ticked log has boost, a log with
        // lambda only shows nothing there, never lambda on a kPa axis
        let boost = self.pulls.ticked.iter().any(|t| {
            self.pulls
                .logs
                .get(&t.load_id)
                .is_some_and(|l| l.auto_boost && l.auto_channel.is_some())
        });
        if boost && !log.auto_boost {
            return None;
        }
        log.auto_channel.clone()
    }

    fn pull_channel_index(&self, file_index: usize) -> Option<usize> {
        let name = self.pull_channel_name(file_index)?;
        self.resolve_layout_channel(file_index, &name)
            .or_else(|| self.resolve_layout_computed(file_index, &name))
    }

    /// Why a log gives no gear ratio.
    fn ratio_cause(&self, file_index: usize) -> RatioCause {
        let file = &self.files[file_index];
        let Some(log) = self.pulls.logs.get(&file.load_id) else {
            return RatioCause::NoSpeed;
        };
        match log.mapping.get(ChannelRole::VehicleSpeed) {
            None => RatioCause::NoSpeed,
            Some(name) if speed_to_mps(file, name, &log.setup()).is_none() => RatioCause::NoUnit,
            Some(_) => RatioCause::NotSteady,
        }
    }

    fn build_pull_views(&self) -> Vec<PullView> {
        let state = &self.pulls;
        let mut logs: Vec<u64> = state.ticked.iter().map(|t| t.load_id).collect();
        logs.sort_unstable();
        logs.dedup();
        let mut views = Vec::new();
        for (file_index, file) in self.files.iter().enumerate() {
            let Some(log) = state.logs.get(&file.load_id) else {
                continue;
            };
            let setup = log.setup();
            let car = state.car(&setup);
            let channels = pull_channels(file, &log.mapping, &setup);
            let physics = car.map(|c| Physics {
                mass_kg: c.mass_kg,
                cda_m2: c.cda_m2,
                crr: c.crr,
                inertia: c.inertia,
                weather: setup.weather,
                sae: setup.sae,
            });
            let compared = self.pull_channel_index(file_index);
            let cause = self.ratio_cause(file_index);
            for (index, pull) in log.found.pulls.iter().enumerate() {
                let (gear, kmh) = gear_of(pull, &log.found, &setup, car);
                let curve = match (physics, kmh) {
                    _ if pull.slip => Err(NoPower::Slip),
                    (Some(p), _) if p.mass_kg <= 0.0 => Err(NoPower::NoMass),
                    (None, _) => Err(NoPower::NoMass),
                    (_, None) => Err(NoPower::NoRatio),
                    (Some(p), Some(kmh)) => {
                        pulls::power_curve(&channels, pull, kmh / KMH_PER_1000, &p, state.smoothing)
                    }
                };
                let slot = state
                    .ticked
                    .iter()
                    .find(|t| (t.load_id, t.pull) == (file.load_id, index))
                    .map(|t| t.slot);
                let channel = match (slot, compared) {
                    (Some(_), Some(c)) => {
                        let unit = self.channel_unit(file_index, c);
                        pulls::over_rpm(&channels, pull, self.get_channel_data_ref(file_index, c))
                            .into_iter()
                            .map(|[r, v]| [r, self.unit_preferences.convert_value(v, &unit).0])
                            .collect()
                    }
                    _ => Vec::new(),
                };
                let number = format!("#{}", index + 1);
                views.push(PullView {
                    load_id: file.load_id,
                    file_index,
                    index,
                    label: if logs.len() > 1 {
                        format!("{number} {}", file.name)
                    } else {
                        number
                    },
                    pull: pull.clone(),
                    gear,
                    kmh_per_1000: kmh,
                    curve,
                    channel,
                    cause,
                    physics,
                    loss_pct: car.map_or(0.0, |c| c.loss_pct),
                    slot,
                });
            }
        }
        views
    }

    pub(crate) fn channel_unit(&self, file_index: usize, channel: usize) -> String {
        let channels = &self.files[file_index].log.channels;
        match channels.get(channel) {
            Some(c) => c.unit().to_string(),
            None => self
                .file_computed_channels
                .get(&file_index)
                .and_then(|c| c.get(channel - channels.len()))
                .map_or_else(String::new, |c| c.template.unit.clone()),
        }
    }

    /// Whether there is a chart to export.
    pub(crate) fn has_pulls_chart(&self) -> bool {
        !self.pulls.ticked.is_empty()
    }

    /// Crank figures are shown: asked for, and every ticked pull's car has a loss.
    fn pulls_at_crank(&self, views: &[PullView]) -> bool {
        let mut ticked = views.iter().filter(|v| v.slot.is_some()).peekable();
        self.pulls.at == At::Crank && ticked.peek().is_some() && ticked.all(|v| v.loss_pct > 0.0)
    }

    /// Power (or torque) of a point in the chosen unit, at the wheels or the crank.
    fn shown(&self, v: &PullView, p: CurvePoint, torque: bool, crank: bool) -> f64 {
        let scale = if crank {
            1.0 / (1.0 - v.loss_pct / 100.0)
        } else {
            1.0
        };
        if torque {
            self.power_unit.from_newton_metres(p.torque() * scale)
        } else {
            self.power_unit.from_watts(p.watts * scale)
        }
    }

    /// `82 hp @ 6,050`, with a note when the peak is at the end of the pull.
    fn peak_text(&self, v: &PullView, torque: bool, crank: bool) -> Option<(String, bool)> {
        let (power, tq) = pulls::peaks(v.curve.as_ref().ok()?)?;
        let p = if torque { tq } else { power };
        let unit = if torque {
            self.power_unit.torque_symbol()
        } else {
            self.power_unit.power_symbol()
        };
        Some((
            format!(
                "{:.0} {unit} @ {}",
                self.shown(v, p, torque, crank),
                thousands(p.rpm)
            ),
            p.edge,
        ))
    }

    // ---- Central view ------------------------------------------------------------------------

    pub(crate) fn render_pulls_view(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        if self.files.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(30.0);
                ui.label(
                    egui::RichText::new(t!("analysis.no_file_loaded"))
                        .color(t.ink_subtle)
                        .heading(),
                );
            });
            return;
        }
        self.settle_new_pulls();
        let views = self.pull_views();
        let crank = self.pulls_at_crank(&views);

        self.render_pull_list(ui, &views, crank);
        ui.add_space(space::SPACE_2);

        let ticked: Vec<&PullView> = views.iter().filter(|v| v.slot.is_some()).collect();
        if ticked.is_empty() {
            ui.label(egui::RichText::new(t!("pulls.tick_hint")).color(t.ink_subtle));
            return;
        }
        // Two runs are only comparable when they were worked out the same way
        let powered: Vec<_> = ticked.iter().filter(|v| v.curve.is_ok()).collect();
        if powered.iter().any(|v| differs(powered[0], v)) {
            components::notice(ui, Status::Warning, "", &t!("pulls.different_values"));
        }
        let has_power = !powered.is_empty();
        let has_channel = ticked.iter().any(|v| !v.channel.is_empty());
        if !has_power {
            let first = ticked[0];
            let why = first.curve.as_ref().err().copied();
            // Weight, gear and speed unit are what the user can give: a card with each one's
            // state and its fix (A2, H1). A pull that slips or is too short has no fix here.
            if matches!(why, Some(NoPower::NoMass | NoPower::NoRatio)) {
                self.render_pull_setup_card(ui, first.file_index, first.kmh_per_1000.is_some());
            } else if let Some(e) = why {
                let text = no_power(e, first.cause, self.pulls.smoothing, &rust_i18n::locale());
                components::notice(ui, Status::Info, "", &text);
            }
        }
        let left = (ui.available_height() - 52.0).max(160.0);
        let upper = if has_channel { left * 0.6 } else { left };
        if has_power {
            self.render_pull_plot(ui, &ticked, crank, true, upper);
        }
        if has_channel {
            let height = if has_power { left - upper - 24.0 } else { left };
            self.render_pull_plot(ui, &ticked, crank, false, height);
        }
        if has_power {
            ui.label(
                egui::RichText::new(format!("{} {}", icon::INFO, t!("pulls.validity")))
                    .small()
                    .color(t.ink_subtle),
            )
            .on_hover_text(t!("pulls.validity_hint"));
        }
    }

    fn render_pull_list(&mut self, ui: &mut egui::Ui, views: &Rc<Vec<PullView>>, crank: bool) {
        enum Action {
            Tick(u64, usize, bool),
            Gear(usize, usize, Option<String>),
            Show(usize, usize),
            Mark(usize, Option<usize>),
            Car(usize, Option<String>),
            CarAll(String),
            Threshold(usize, Option<f64>),
        }
        let t = self.tokens;
        let mut action = None;
        let mut open_setup = false;
        let speed_symbol = self.unit_preferences.speed.symbol();
        let max_height = (ui.available_height() * 0.36).max(120.0);
        egui::ScrollArea::both()
            .id_salt("pull_list")
            .max_height(max_height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (file_index, file) in self.files.iter().enumerate() {
                    let Some(log) = self.pulls.logs.get(&file.load_id) else {
                        continue;
                    };
                    let own: Vec<&PullView> = views
                        .iter()
                        .filter(|v| v.file_index == file_index)
                        .collect();
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(&file.name).strong());
                        let text = if let Some(top) = log.found.never_full {
                            t!("pulls.never_full", value = format!("{top:.0}")).to_string()
                        } else if log.mapping.get(ChannelRole::Rpm).is_none() {
                            t!("pulls.no_rpm").to_string()
                        } else if own.is_empty() {
                            none_found_text(&log.found)
                        } else {
                            t!("pulls.count", count = own.len()).to_string()
                        };
                        ui.label(egui::RichText::new(text).small().color(t.ink_subtle));
                        // The message names the side panel: a door to it (C3)
                        if log.found.never_full.is_none()
                            && log.mapping.get(ChannelRole::Rpm).is_none()
                            && self.active_panel != crate::state::ActivePanel::ToolProperties
                            && components::button_sm(
                                ui,
                                components::Kind::Ghost,
                                Some(crate::state::ActivePanel::ToolProperties.icon()),
                                t!("panel.open_setup"),
                            )
                            .clicked()
                        {
                            open_setup = true;
                        }
                        if !own.is_empty() && log.found.threshold.is_none() {
                            components::status_badge(ui, Status::Warning, &t!("pulls.no_throttle"));
                        }
                        if !own.is_empty()
                            && components::button_sm(
                                ui,
                                Kind::Ghost,
                                Some(icon::FLAG),
                                t!("pulls.mark_all"),
                            )
                            .clicked()
                        {
                            action = Some(Action::Mark(file_index, None));
                        }
                        // No pull: the level that counts as full throttle is the one thing
                        // the user can change, so it is here and not only in Setup (H1)
                        // It stays while a level is set by hand, or it would go from under
                        // the pointer at the first dragged level that finds a pull
                        if (own.is_empty() || log.setup().full_throttle.is_some())
                            && let Some(level) = threshold_control(ui, &t, &log.setup(), &log.found)
                        {
                            action = Some(Action::Threshold(file_index, level));
                        }
                    });
                    if own.is_empty() {
                        continue;
                    }
                    let setup = log.setup();
                    let car = self.pulls.car(&setup);
                    // The car of this log, on its own row (H7)
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(t!("pulls.car"))
                                .small()
                                .color(t.ink_subtle),
                        );
                        let current = car.map(|c| c.id.clone());
                        let mut chosen = current.clone();
                        egui::ComboBox::from_id_salt(("pull_row_car", file.load_id))
                            .selected_text(
                                car.map_or_else(|| t!("pulls.no_car").into(), |c| c.name.clone()),
                            )
                            .width(180.0)
                            .truncate()
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut chosen, None, t!("pulls.no_car"));
                                for c in &self.pulls.vehicles.items {
                                    ui.selectable_value(&mut chosen, Some(c.id.clone()), &c.name);
                                }
                            });
                        if chosen != current {
                            action = Some(Action::Car(file_index, chosen));
                        }
                        let last =
                            self.pulls.last_car.as_ref().and_then(|id| {
                                self.pulls.vehicles.items.iter().find(|c| c.id == *id)
                            });
                        match (car, last) {
                            // Offered, never applied: no power value is guessed
                            (None, Some(last)) => {
                                let label = t!("pulls.use_car", name = last.name.as_str());
                                if components::button_sm(ui, Kind::Secondary, None, label).clicked()
                                {
                                    action = Some(Action::Car(file_index, Some(last.id.clone())));
                                }
                            }
                            (Some(car), _) => {
                                let others = self.files.iter().any(|f| {
                                    self.pulls.logs.get(&f.load_id).is_some_and(|l| {
                                        l.setup().vehicle.as_deref() != Some(car.id.as_str())
                                    })
                                });
                                if others
                                    && components::button_sm(
                                        ui,
                                        Kind::Ghost,
                                        None,
                                        t!("pulls.car_for_all"),
                                    )
                                    .clicked()
                                {
                                    action = Some(Action::CarAll(car.id.clone()));
                                }
                            }
                            _ => {}
                        }
                    });
                    egui::Grid::new(("pull_grid", file.load_id))
                        .num_columns(9)
                        .striped(true)
                        .spacing([space::SPACE_4, space::SPACE_1])
                        .show(ui, |ui| {
                            let titles = [
                                t!("pulls.col_pull").to_string(),
                                t!("pulls.col_start").to_string(),
                                "RPM".to_string(),
                                t!("pulls.col_time").to_string(),
                                t!("pulls.col_gear", unit = speed_symbol).to_string(),
                                t!("pulls.col_power").to_string(),
                                t!("pulls.col_torque").to_string(),
                            ];
                            for title in titles {
                                ui.label(egui::RichText::new(title).small().color(t.ink_subtle));
                            }
                            ui.end_row();
                            for v in own {
                                ui.horizontal(|ui| {
                                    let mut on = v.slot.is_some();
                                    if components::checkbox(
                                        ui,
                                        &mut on,
                                        format!("#{}", v.index + 1),
                                    )
                                    .changed()
                                    {
                                        action = Some(Action::Tick(v.load_id, v.index, on));
                                    }
                                    if let Some(slot) = v.slot {
                                        let (rect, _) = ui.allocate_exact_size(
                                            egui::vec2(16.0, 12.0),
                                            egui::Sense::hover(),
                                        );
                                        let (color, stroke) = theme::series(
                                            &t,
                                            slot,
                                            self.color_blind_mode || self.high_contrast,
                                        );
                                        plot_style::swatch(
                                            ui.painter(),
                                            rect.left_center(),
                                            16.0,
                                            color,
                                            stroke,
                                        );
                                    }
                                });
                                ui.monospace(Self::format_time(v.pull.start));
                                ui.monospace(format!(
                                    "{} \u{2192} {}",
                                    thousands(v.pull.rpm_from),
                                    thousands(v.pull.rpm_to)
                                ));
                                ui.monospace(format!("{:.1} s", v.pull.end - v.pull.start));
                                if let Some(pick) = self.gear_cell(ui, v, &setup, car) {
                                    action = Some(Action::Gear(
                                        file_index,
                                        v.pull.first.midpoint(v.pull.last),
                                        pick,
                                    ));
                                }
                                match &v.curve {
                                    Ok(_) => {
                                        for torque in [false, true] {
                                            let Some((text, edge)) =
                                                self.peak_text(v, torque, crank)
                                            else {
                                                ui.label("");
                                                continue;
                                            };
                                            let label = ui.monospace(format!(
                                                "{text}{}",
                                                if edge { " *" } else { "" }
                                            ));
                                            if edge {
                                                label.on_hover_text(t!("pulls.peak_at_end"));
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let (status, word) = match e {
                                            NoPower::Slip => (Status::Warning, t!("pulls.slip")),
                                            NoPower::TooShort => {
                                                (Status::Info, t!("pulls.too_short"))
                                            }
                                            NoPower::NoRatio => (
                                                Status::Info,
                                                match v.cause {
                                                    RatioCause::NoSpeed => {
                                                        t!("pulls.needs_speed")
                                                    }
                                                    RatioCause::NoUnit => {
                                                        t!("pulls.needs_speed_unit")
                                                    }
                                                    RatioCause::NotSteady => {
                                                        t!("pulls.needs_gear")
                                                    }
                                                },
                                            ),
                                            NoPower::NoMass => {
                                                (Status::Info, t!("pulls.needs_car"))
                                            }
                                        };
                                        components::status_badge(ui, status, &word).on_hover_text(
                                            no_power(
                                                *e,
                                                v.cause,
                                                self.pulls.smoothing,
                                                &rust_i18n::locale(),
                                            ),
                                        );
                                        ui.label("");
                                    }
                                }
                                let show = components::icon_button(
                                    ui,
                                    icon::WAVEFORM,
                                    t!("pulls.show_in_log"),
                                );
                                if show.clicked() {
                                    action = Some(Action::Show(file_index, v.index));
                                }
                                let mark =
                                    components::icon_button(ui, icon::FLAG, t!("pulls.mark"));
                                if mark.clicked() {
                                    action = Some(Action::Mark(file_index, Some(v.index)));
                                }
                                ui.end_row();
                            }
                        });
                }
            });
        if open_setup {
            self.open_panel(crate::state::ActivePanel::ToolProperties);
        }
        match action {
            Some(Action::Tick(load_id, pull, on)) => {
                if !self.pulls.tick(load_id, pull, on) {
                    self.show_toast_warning(&t!("pulls.too_many", max = MAX_TICKED));
                }
            }
            Some(Action::Gear(file_index, record, gear)) => {
                let pull = views
                    .iter()
                    .find(|v| {
                        v.file_index == file_index && (v.pull.first..=v.pull.last).contains(&record)
                    })
                    .map(|v| v.pull.first..=v.pull.last);
                self.change_pull_setup(file_index, false, |s| {
                    if let Some(range) = pull {
                        s.gears.retain(|g| !range.contains(&g.record));
                    }
                    s.gears.extend(gear.map(|gear| GearPick { record, gear }));
                });
            }
            Some(Action::Show(file_index, pull)) => self.show_pull_in_log(file_index, pull),
            Some(Action::Mark(file_index, pull)) => self.mark_pulls(file_index, pull),
            Some(Action::Car(file_index, car)) => self.choose_pull_car(file_index, car),
            Some(Action::CarAll(car)) => {
                for file_index in 0..self.files.len() {
                    self.choose_pull_car(file_index, Some(car.clone()));
                }
            }
            Some(Action::Threshold(file_index, level)) => {
                self.change_pull_setup(file_index, true, |s| s.full_throttle = level);
            }
            None => {}
        }
    }

    /// Choose the car of a log (or none). The car is then the one offered on other logs.
    pub(crate) fn choose_pull_car(&mut self, file_index: usize, car: Option<String>) {
        if self.pull_setup(file_index).vehicle == car {
            return;
        }
        if car.is_some() {
            self.pulls.last_car = car.clone();
        }
        self.change_pull_setup(file_index, false, |s| s.vehicle = car);
    }

    /// Make a car with this weight and choose it for the log.
    fn create_pull_car(&mut self, file_index: usize, mass_kg: f64) {
        let names = self.pulls.vehicles.names();
        let word = t!("pulls.car").to_string();
        let name = (1..)
            .map(|n: usize| format!("{word} {n}"))
            .find(|n| !names.contains(n))
            .unwrap_or(word);
        let mut car = Vehicle::new(name);
        car.mass_kg = mass_kg;
        let id = car.id.clone();
        self.change_vehicles(|cars| cars.push(car));
        self.choose_pull_car(file_index, Some(id));
    }

    /// In the plot area while a log gives no power: what power needs (weight, a gear ratio,
    /// the speed's unit), the state of each and its fix. Nothing here guesses a value
    /// (Pulls Contract): the weight is the user's, the unit is the user's choice.
    fn render_pull_setup_card(&mut self, ui: &mut egui::Ui, file_index: usize, has_ratio: bool) {
        enum Fix {
            Create(f64),
            Mass(String, f64),
            Car(String),
            Unit(f64),
            Gears(String, Vec<f64>),
            Setup,
        }
        let t = self.tokens;
        let file = &self.files[file_index];
        let Some(log) = self.pulls.logs.get(&file.load_id) else {
            return;
        };
        let setup = log.setup();
        let car = self.pulls.car(&setup).cloned();
        let cause = self.ratio_cause(file_index);
        let speed = log
            .mapping
            .get(ChannelRole::VehicleSpeed)
            .map(str::to_owned);
        let stated = speed.as_deref().and_then(|n| {
            let channel = file.log.channels.iter().find(|c| c.name() == n)?;
            crate::expression::speed_unit_to_mps(channel.unit()).map(|_| channel.unit().to_string())
        });
        let measured: Vec<f64> = log.found.gears.iter().map(|g| g * KMH_PER_1000).collect();
        let mut fix = None;
        let mut draft = self.pulls.new_mass_kg;
        let line = |ui: &mut egui::Ui, ok: bool, text: String| {
            let status = if ok { Status::Success } else { Status::Warning };
            ui.label(egui::RichText::new(status.icon()).color(status.color(&t)));
            ui.label(text);
        };
        egui::Frame::NONE
            .fill(t.bg_raised)
            .corner_radius(crate::ui::theme::tokens::radius::RADIUS_MD)
            .inner_margin(egui::Margin::same(space::SPACE_3 as i8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(egui::RichText::new(t!("pulls.card_title")).strong());
                ui.label(
                    egui::RichText::new(t!("pulls.card_hint"))
                        .small()
                        .color(t.ink_subtle),
                );
                ui.add_space(space::SPACE_1);
                // 1 Weight
                ui.horizontal_wrapped(|ui| match &car {
                    Some(c) if c.mass_kg > 0.0 => {
                        let mass = format!("{} kg", thousands(c.mass_kg));
                        line(
                            ui,
                            true,
                            t!("pulls.card_weight_ok", mass = mass, car = c.name.as_str()).into(),
                        );
                    }
                    Some(c) => {
                        line(
                            ui,
                            false,
                            t!("pulls.card_weight_missing", car = c.name.as_str()).into(),
                        );
                        // Kept as a draft until the pointer is up and the field has lost
                        // the focus: the first dragged kilogram would end the line
                        mass_fields(ui, &mut draft);
                        let busy = ui.input(|i| i.pointer.any_down())
                            || ui.memory(|m| m.focused().is_some());
                        if draft > 0.0 && !busy {
                            fix = Some(Fix::Mass(c.id.clone(), draft));
                        }
                    }
                    None => {
                        line(ui, false, t!("pulls.card_weight").into());
                        mass_fields(ui, &mut draft);
                        let create = components::disabled_reason(
                            ui,
                            draft > 0.0,
                            t!("pulls.card_weight_first"),
                            |ui| {
                                components::button_sm(
                                    ui,
                                    Kind::Primary,
                                    Some(icon::PLUS),
                                    t!("pulls.create_car"),
                                )
                            },
                        );
                        if create.clicked() {
                            fix = Some(Fix::Create(draft));
                        }
                        if !self.pulls.vehicles.items.is_empty() {
                            let mut chosen: Option<String> = None;
                            egui::ComboBox::from_id_salt("pull_card_car")
                                .selected_text(t!("pulls.card_choose_car"))
                                .show_ui(ui, |ui| {
                                    for c in &self.pulls.vehicles.items {
                                        ui.selectable_value(
                                            &mut chosen,
                                            Some(c.id.clone()),
                                            &c.name,
                                        );
                                    }
                                });
                            if let Some(id) = chosen {
                                fix = Some(Fix::Car(id));
                            }
                        }
                    }
                });
                // 2 Gear
                ui.horizontal_wrapped(|ui| {
                    if has_ratio {
                        line(ui, true, t!("pulls.card_gear_ok").into());
                        return;
                    }
                    let text = match cause {
                        RatioCause::NoSpeed => t!("pulls.card_gear_no_speed"),
                        RatioCause::NoUnit => t!("pulls.card_gear_no_unit"),
                        RatioCause::NotSteady => t!("pulls.card_gear_not_steady"),
                    };
                    line(ui, false, text.into());
                    let new: Vec<f64> = measured
                        .iter()
                        .copied()
                        .filter(|m| {
                            !car.iter()
                                .flat_map(|c| &c.gears)
                                .any(|g| (g.kmh_per_1000 / m - 1.0).abs() <= CAR_GEAR)
                        })
                        .collect();
                    if let (Some(c), false) = (&car, new.is_empty()) {
                        let label = t!("pulls.add_measured", count = new.len());
                        if components::button_sm(ui, Kind::Secondary, Some(icon::PLUS), label)
                            .on_hover_text(t!("pulls.add_measured_hint"))
                            .clicked()
                        {
                            fix = Some(Fix::Gears(c.id.clone(), new));
                        }
                    } else if cause != RatioCause::NoUnit
                        && components::button_sm(
                            ui,
                            Kind::Secondary,
                            Some(crate::state::ActivePanel::ToolProperties.icon()),
                            t!("panel.open_setup"),
                        )
                        .clicked()
                    {
                        fix = Some(Fix::Setup);
                    }
                });
                // 3 Speed unit
                ui.horizontal_wrapped(|ui| match (&speed, &stated, setup.speed_unit_mps) {
                    (None, _, _) => {
                        line(ui, false, t!("pulls.card_unit_no_speed").into());
                        if components::button_sm(
                            ui,
                            Kind::Secondary,
                            Some(crate::state::ActivePanel::ToolProperties.icon()),
                            t!("panel.open_setup"),
                        )
                        .clicked()
                        {
                            fix = Some(Fix::Setup);
                        }
                    }
                    (Some(_), Some(unit), _) => {
                        line(
                            ui,
                            true,
                            t!("pulls.card_unit_stated", unit = unit.as_str()).into(),
                        );
                    }
                    (Some(name), None, chosen) => {
                        let text = match chosen {
                            Some(_) => t!("pulls.card_unit_chosen", channel = name.as_str()),
                            None => t!("pulls.card_unit_unknown", channel = name.as_str()),
                        };
                        line(ui, chosen.is_some(), text.into());
                        let mut unit = chosen;
                        components::segmented(
                            ui,
                            &mut unit,
                            &[(Some(KMH_MPS), "km/h"), (Some(MPH_MPS), "mph")],
                        );
                        if let (true, Some(u)) = (unit != chosen, unit) {
                            fix = Some(Fix::Unit(u));
                        }
                    }
                });
            });
        self.pulls.new_mass_kg = draft;
        match fix {
            Some(Fix::Create(mass)) => {
                self.create_pull_car(file_index, mass);
                self.pulls.new_mass_kg = 0.0;
            }
            Some(Fix::Mass(id, mass)) => {
                self.pulls.new_mass_kg = 0.0;
                self.change_vehicles(|cars| {
                    if let Some(c) = cars.iter_mut().find(|c| c.id == id) {
                        c.mass_kg = mass;
                    }
                })
            }
            Some(Fix::Car(id)) => self.choose_pull_car(file_index, Some(id)),
            Some(Fix::Unit(unit)) => {
                self.change_pull_setup(file_index, true, |s| s.speed_unit_mps = Some(unit));
            }
            Some(Fix::Gears(id, gears)) => self.change_vehicles(|cars| {
                if let Some(c) = cars.iter_mut().find(|c| c.id == id) {
                    for g in gears {
                        c.add_gear(g);
                    }
                }
            }),
            Some(Fix::Setup) => self.open_panel(crate::state::ActivePanel::ToolProperties),
            None => {}
        }
    }

    /// The gear of a pull; a choice of the car's gears when it has any. `Some(None)` means the
    /// user went back to the measured gear.
    fn gear_cell(
        &self,
        ui: &mut egui::Ui,
        v: &PullView,
        setup: &PullSetup,
        car: Option<&Vehicle>,
    ) -> Option<Option<String>> {
        let speed = self.unit_preferences.speed;
        let ratio = v.kmh_per_1000.or(v.pull.ratio.map(|r| r * KMH_PER_1000));
        let mut text = v.gear.clone().unwrap_or_else(|| "\u{2013}".to_string());
        if let Some(r) = ratio {
            text.push_str(&format!(" \u{00B7} {:.1}", speed.convert_from_kmh(r)));
        }
        let mut pick = None;
        let response = match car.filter(|c| !c.gears.is_empty()) {
            Some(car) => {
                let picked = setup
                    .gears
                    .iter()
                    .find(|g| (v.pull.first..=v.pull.last).contains(&g.record))
                    .map(|g| &g.gear);
                egui::ComboBox::from_id_salt(("pull_gear", v.load_id, v.pull.first))
                    .selected_text(text)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(picked.is_none(), t!("pulls.gear_auto"))
                            .clicked()
                        {
                            pick = Some(None);
                        }
                        for g in &car.gears {
                            let on = picked == Some(&g.id);
                            let label = format!(
                                "{} \u{00B7} {:.1}",
                                g.name,
                                speed.convert_from_kmh(g.kmh_per_1000)
                            );
                            if ui.selectable_label(on, label).clicked() {
                                pick = Some(Some(g.id.clone()));
                            }
                        }
                    })
                    .response
            }
            None => ui.monospace(text),
        };
        let mut hover = t!("pulls.gear_hint", unit = speed.symbol()).to_string();
        if let Some(g) = v.pull.logged_gear.filter(|g| *g > 0) {
            hover.push('\n');
            hover.push_str(&t!("pulls.logged_gear", gear = g));
        }
        response.on_hover_text(hover);
        pick
    }

    fn render_pull_plot(
        &self,
        ui: &mut egui::Ui,
        ticked: &[&PullView],
        crank: bool,
        power: bool,
        height: f32,
    ) {
        let t = self.tokens;
        let cvd_like = self.color_blind_mode || self.high_contrast;
        let title = if power {
            self.power_title(ticked, crank)
        } else {
            self.compared_title(ticked)
        };
        ui.label(egui::RichText::new(title).small().color(t.ink_muted));

        let mut rows = Vec::new();
        let grid = self.show_grid;
        let plot = Plot::new(("pulls_plot", power))
            .height(height)
            .link_axis(egui::Id::unique("pulls_rpm"), [true, false])
            .show_grid([grid, grid])
            // One width on both plots, so that their RPM axes line up
            .y_axis_min_width(60.0)
            .show_crosshair(false)
            .show_x(false)
            .show_y(false)
            .allow_scroll([true, false])
            .allow_drag([true, false])
            .allow_zoom([true, false]);
        let response = super::chart::with_plot_bg(ui, t.plot_bg, |ui| {
            plot.show(ui, |plot_ui| {
                let at = plot_ui.pointer_coordinate().map(|p| p.x);
                for v in ticked {
                    let (color, stroke) = theme::series(&t, v.slot.unwrap_or(0), cvd_like);
                    let mut row = |name: String, value: Option<String>| {
                        rows.push(SeriesRow {
                            name,
                            tag: None,
                            value,
                            color,
                            stroke,
                        });
                    };
                    if !power {
                        if !v.channel.is_empty() {
                            plot_ui.line(
                                Line::new(&v.label, PlotPoints::from(v.channel.clone()))
                                    .color(color)
                                    .width(1.8),
                            );
                            let value = at.and_then(|x| value_at(&v.channel, x));
                            row(v.label.clone(), value.map(|y| format!("{y:.2}")));
                        }
                        continue;
                    }
                    let Ok(curve) = &v.curve else {
                        continue;
                    };
                    let mut values = Vec::new();
                    for torque in [false, true] {
                        let points: Vec<[f64; 2]> = curve
                            .iter()
                            .map(|p| [p.rpm, self.shown(v, *p, torque, crank)])
                            .collect();
                        for (range, edge) in parts(curve) {
                            let style = if edge {
                                LineStyle::Dashed { length: 6.0 }
                            } else {
                                LineStyle::Solid
                            };
                            plot_ui.line(
                                Line::new(&v.label, PlotPoints::from(points[range].to_vec()))
                                    .color(color)
                                    .width(if torque { 1.0 } else { 2.2 })
                                    .style(style),
                            );
                        }
                        values.push(at.and_then(|x| value_at(&points, x)));
                    }
                    let text = match values[..] {
                        [Some(p), Some(q)] => Some(format!(
                            "{p:.0} {}  {q:.0} {}",
                            self.power_unit.power_symbol(),
                            self.power_unit.torque_symbol()
                        )),
                        _ => None,
                    };
                    row(v.label.clone(), text);
                }
                at
            })
        });
        if let (Some(rpm), Some(pointer)) = (response.inner, response.response.hover_pos()) {
            let style = PlotStyle {
                tokens: &t,
                cvd_like,
                solo: None,
            };
            plot_style::hover_readout(
                ui,
                response.response.rect,
                &style,
                &rows,
                &format!("{} RPM", thousands(rpm)),
                pointer,
            );
        }
    }

    /// What the power plot shows, in words: it is an estimate, at the wheels or the crank, and
    /// what it leaves out.
    fn power_title(&self, ticked: &[&PullView], crank: bool) -> String {
        let mut title = if crank {
            t!("pulls.title_crank")
        } else {
            t!("pulls.title_wheel")
        }
        .to_string();
        title = format!(
            "{title} ({}, {})",
            self.power_unit.power_symbol(),
            self.power_unit.torque_symbol()
        );
        title = format!("{title} \u{00B7} {}", t!("pulls.lines"));
        let physics = || {
            ticked
                .iter()
                .filter(|v| v.curve.is_ok())
                .filter_map(|v| v.physics)
        };
        if physics().any(|p| p.cda_m2 <= 0.0) {
            title = format!("{title} \u{00B7} {}", t!("pulls.no_drag"));
        }
        if physics().any(|p| p.sae && p.weather.is_some()) {
            title = format!("{title} \u{00B7} SAE J1349");
        }
        title
    }

    fn compared_title(&self, ticked: &[&PullView]) -> String {
        let shown = ticked.iter().find(|v| !v.channel.is_empty());
        let name = shown
            .and_then(|v| self.pull_channel_name(v.file_index))
            .unwrap_or_default();
        let unit = shown.and_then(|v| {
            let unit = self.channel_unit(v.file_index, self.pull_channel_index(v.file_index)?);
            let shown = self.unit_preferences.convert_value(0.0, &unit).1;
            (!shown.is_empty()).then(|| shown.to_string())
        });
        match unit {
            Some(unit) => format!("{name} ({unit})"),
            None => name,
        }
    }

    /// Open the log at a pull, with the pull selected for the range statistics.
    pub(crate) fn show_pull_in_log(&mut self, file_index: usize, pull: usize) {
        let Some((range, first, shown)) = self.files.get(file_index).and_then(|f| {
            let log = self.pulls.logs.get(&f.load_id)?;
            let p = log.found.pulls.get(pull)?;
            let names = [
                log.mapping.get(ChannelRole::Rpm).map(str::to_owned),
                self.pull_channel_name(file_index),
            ];
            // The channels the pull was seen with, for a chart that is still empty
            let shown: Vec<usize> = names
                .iter()
                .flatten()
                .filter_map(|n| f.log.channels.iter().position(|c| c.name() == *n))
                .collect();
            Some(((p.start, p.end), p.first, shown))
        }) else {
            return;
        };
        self.switch_to_file_tab(file_index);
        let shown = if self.get_selected_channels().is_empty() {
            shown
        } else {
            Vec::new()
        };
        self.show_range_in_log(file_index, range, first, &shown, 0.0, false);
        let file = &self.files[file_index];
        let count = self
            .pulls
            .logs
            .get(&file.load_id)
            .map_or(0, |l| l.found.pulls.len());
        self.review = Some(crate::ui::review::Review {
            source: ActiveTool::Pulls,
            load_id: file.load_id,
            title: t!("pulls.review_title").to_string(),
            finding: 0,
            at: pull,
            count,
        });
    }

    /// Open a log in the Log Viewer at a range that starts at record `first`, with the given
    /// channels on the chart and at least `min_margin` seconds on both sides. With
    /// `same_scale` (a value and its target, S4) in stacked mode, the channels not shown yet
    /// join the plot that already shows one of them and *Same scale* goes on there; when none
    /// is shown they get a new plot of their own with the switch on. In single-plot mode the
    /// switch is turned on only when the chart was empty.
    pub(crate) fn show_range_in_log(
        &mut self,
        file_index: usize,
        range: (f64, f64),
        first: usize,
        channels: &[usize],
        min_margin: f64,
        same_scale: bool,
    ) {
        self.switch_to_file_tab(file_index);
        self.set_active_tool(ActiveTool::LogViewer);
        let missing: Vec<usize> = channels
            .iter()
            .copied()
            .filter(|&channel| {
                !self
                    .get_selected_channels()
                    .iter()
                    .any(|c| (c.file_index, c.channel_index) == (file_index, channel))
            })
            .collect();
        let placed = match self.active_tab {
            Some(tab_idx) if same_scale && !missing.is_empty() => {
                if self.tabs[tab_idx].stacked_mode {
                    // One of them is on the chart already: join its plot, or the value and
                    // its target would be on two plots with two ranges.
                    let shown: Vec<usize> = channels
                        .iter()
                        .copied()
                        .filter(|c| !missing.contains(c))
                        .collect();
                    self.add_channels_beside(tab_idx, file_index, &shown, &missing) || {
                        let name = self.files[file_index].log.channels[missing[0]].name();
                        self.add_channels_in_new_plot(tab_idx, file_index, &missing, name)
                    }
                } else {
                    if self.tabs[tab_idx].selected_channels.is_empty() {
                        self.tabs[tab_idx].single_same_scale = true;
                    }
                    false
                }
            }
            _ => false,
        };
        if !placed {
            for &channel in &missing {
                self.add_channel(file_index, channel);
            }
        }
        self.set_stats_range((range.1 > range.0).then_some(range));
        self.set_cursor_time(Some(range.0));
        self.set_cursor_record(Some(first));
        self.is_playing = false;
        self.last_frame_time = None;
        // Always: until 4.2.0 this was skipped while the view followed the cursor, and the
        // user was sent to a view that did not show the pull
        let margin = (0.1 * (range.1 - range.0)).max(min_margin);
        self.zoom_to((range.0 - margin, range.1 + margin));
    }

    /// Put a range marker on one pull, or on every pull of a log.
    pub(crate) fn mark_pulls(&mut self, file_index: usize, pull: Option<usize>) {
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let Some(log) = self.pulls.logs.get(&file.load_id) else {
            return;
        };
        let existing = self.markers(file_index);
        let wanted: Vec<Marker> = log
            .found
            .pulls
            .iter()
            .enumerate()
            .filter(|(i, _)| pull.is_none_or(|p| p == *i))
            .filter_map(|(i, p)| {
                let text = t!(
                    "pulls.marker_text",
                    number = i + 1,
                    from = format!("{:.0}", p.rpm_from),
                    to = format!("{:.0}", p.rpm_to)
                );
                Marker::new(file, p.first, Some(p.last), &text)
            })
            // A second click adds nothing
            .filter(|m| {
                !existing
                    .iter()
                    .any(|e| (e.first, e.last) == (m.first, m.last))
            })
            .collect();
        if wanted.is_empty() {
            return;
        }
        let count = wanted.len();
        if self.add_markers(file_index, wanted) == count {
            self.show_toast_success(&t!("markers.marked", count = count, total = count));
        }
    }

    // ---- Exports and MCP ---------------------------------------------------------------------

    /// The ticked pulls as an ExportSheet: power on top, the compared channel below.
    pub(super) fn pulls_sheet(&self) -> Result<Sheet, Box<dyn std::error::Error>> {
        let views = self.build_pull_views();
        let ticked: Vec<&PullView> = views.iter().filter(|v| v.slot.is_some()).collect();
        let crank = self.pulls_at_crank(&views);
        let powered: Vec<&PullView> = ticked.iter().copied().filter(|v| v.curve.is_ok()).collect();
        let compared: Vec<&PullView> = ticked
            .iter()
            .copied()
            .filter(|v| !v.channel.is_empty())
            .collect();

        // A pull without power has a line on the lower chart only: no points here, but a name in
        // the legend, which comes from this chart
        let mut curves = Vec::new();
        for v in &ticked {
            if v.curve.is_err() && v.channel.is_empty() {
                continue;
            }
            let curve: &[CurvePoint] = v.curve.as_deref().unwrap_or_default();
            let line = |torque| -> Vec<[f64; 2]> {
                curve
                    .iter()
                    .map(|p| [p.rpm, self.shown(v, *p, torque, crank)])
                    .collect()
            };
            let mut lines = Vec::new();
            for torque in [false, true] {
                let points = line(torque);
                for (range, dashed) in parts(curve) {
                    lines.push(ExtraLine {
                        points: points[range].to_vec(),
                        width: if torque { 0.7 } else { 1.6 },
                        dashed,
                    });
                }
            }
            curves.push((*v, lines));
        }
        let traces: Vec<(&PullView, Vec<ExtraLine>)> = compared
            .iter()
            .map(|v| {
                let line = ExtraLine {
                    points: v.channel.clone(),
                    width: 1.2,
                    dashed: false,
                };
                (*v, vec![line])
            })
            .collect();
        // One RPM axis for both charts
        let rpm = curves
            .iter()
            .chain(&traces)
            .flat_map(|(_, lines)| lines)
            .flat_map(|l| &l.points)
            .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[0]), b.max(p[0])));
        if rpm.0 >= rpm.1 {
            let why = ticked.first().and_then(|v| v.curve.as_ref().err());
            return Err(why
                .map_or(t!("pulls.tick_hint").into(), |e| {
                    no_power(
                        *e,
                        ticked[0].cause,
                        self.pulls.smoothing,
                        &rust_i18n::locale(),
                    )
                })
                .into());
        }
        let chart = |title: String, lines: Vec<(&PullView, Vec<ExtraLine>)>, power: bool| {
            let name = |v: &PullView| {
                let peak = |torque| self.peak_text(v, torque, crank).map(|p| p.0);
                match (power, peak(false), peak(true)) {
                    (true, Some(p), Some(q)) => format!("{} \u{00B7} {p} \u{00B7} {q}", v.label),
                    _ => v.label.clone(),
                }
            };
            chart_model(
                title,
                lines
                    .into_iter()
                    .map(|(v, extra)| (name(v), v.slot.unwrap_or(0), extra))
                    .collect(),
                rpm,
                power,
            )
        };
        let has_power = !powered.is_empty();
        let mut upper = has_power.then(|| chart(self.power_title(&ticked, crank), curves, true));
        let lower =
            (!traces.is_empty()).then(|| chart(self.compared_title(&ticked), traces, false));
        let body = match (upper.take(), lower) {
            (Some(mut upper), lower) => {
                upper.lower = lower.map(Box::new);
                upper
            }
            (None, Some(lower)) => lower,
            (None, None) => return Err(t!("pulls.tick_hint").into()),
        };

        let mut files: Vec<&str> = ticked
            .iter()
            .map(|v| self.files[v.file_index].name.as_str())
            .collect();
        files.dedup();
        // The sheet has room for three lines. The logs are in the legend when there are several.
        let mut meta = Vec::new();
        if has_power {
            let mut notes = self.pull_notes(&powered, &rust_i18n::locale());
            let smoothing = notes.pop();
            let rest = notes.split_off(notes.len().min(1));
            meta.extend(notes);
            meta.extend((!rest.is_empty()).then(|| rest.join(" | ")));
            meta.extend(smoothing);
        }
        Ok(Sheet {
            title: files.first().copied().unwrap_or_default().to_string(),
            meta,
            body: Body::Chart(body),
        })
    }

    fn car_name(&self, file_index: usize) -> Option<String> {
        let car = self.pulls.car(&self.pull_setup(file_index))?;
        Some(car.name.clone())
    }

    /// What the power figures depend on, for an export: one line per car, then the smoothing.
    fn pull_notes(&self, powered: &[&PullView], locale: &str) -> Vec<String> {
        let mut notes = Vec::new();
        for v in powered {
            let Some(p) = v.physics else { continue };
            let car = self.car_name(v.file_index).unwrap_or_default();
            let mut note = format!("{car} \u{00B7} {:.0} kg", p.mass_kg);
            if p.cda_m2 > 0.0 {
                note.push_str(&format!(" \u{00B7} CdA {:.2} m²", p.cda_m2));
            }
            if let (true, Some(w)) = (p.sae, p.weather) {
                note.push_str(&format!(" \u{00B7} SAE J1349 ×{:.3}", w.sae_factor()));
            }
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        let smoothing = match self.pulls.smoothing {
            Smoothing::Less => t!("pulls.less", locale = locale),
            Smoothing::Normal => t!("pulls.normal", locale = locale),
            Smoothing::More => t!("pulls.more", locale = locale),
        };
        notes.push(format!(
            "{}: {smoothing}",
            t!("pulls.smoothing", locale = locale)
        ));
        notes
    }

    /// Write the ticked pulls as a CSV file the user picks: one row per 50 RPM.
    pub(super) fn export_pulls_csv(&mut self) {
        let text = match self.pulls_csv() {
            Some(text) => text,
            None => {
                self.show_toast_error(&t!(
                    "toast.export_failed",
                    error = t!("pulls.tick_hint").to_string()
                ));
                return;
            }
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .set_file_name("ultralog_pulls.csv")
            .save_file()
        else {
            return;
        };
        match crate::csv_export::write_file(&path, &text) {
            Ok(()) => {
                crate::analytics::track_export("pulls_csv");
                self.show_toast_success(&t!("toast.export_csv_success"));
            }
            Err(e) => self.show_toast_error(&t!("toast.export_failed", error = e.to_string())),
        }
    }

    fn pulls_csv(&self) -> Option<String> {
        let views = self.build_pull_views();
        let crank = self.pulls_at_crank(&views);
        let at = if crank { "crank" } else { "wheel" };
        let mut columns: Vec<(String, Vec<[f64; 2]>)> = Vec::new();
        for v in views.iter().filter(|v| v.slot.is_some()) {
            if let Ok(curve) = &v.curve {
                let (p, q) = (
                    self.power_unit.power_symbol(),
                    self.power_unit.torque_symbol(),
                );
                for (torque, name) in [(false, "power"), (true, "torque")] {
                    columns.push((
                        format!(
                            "{} estimated {at} {name} ({})",
                            v.label,
                            if torque { q } else { p }
                        ),
                        curve
                            .iter()
                            .map(|c| [c.rpm, self.shown(v, *c, torque, crank)])
                            .collect(),
                    ));
                }
            }
            if !v.channel.is_empty() {
                let title = self.compared_title(&[v]);
                columns.push((format!("{} {title}", v.label), v.channel.clone()));
            }
        }
        let ends = columns.iter().flat_map(|(_, p)| [p.first(), p.last()]);
        let (lo, hi) = ends
            .flatten()
            .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[0]), b.max(p[0])));
        if lo > hi {
            return None;
        }
        let mut out = String::from("\u{FEFF}RPM");
        for (name, _) in &columns {
            out.push(',');
            out.push_str(&crate::csv_export::header_field(name));
        }
        out.push_str("\r\n");
        let step = pulls::STEP_RPM;
        for k in (lo / step).ceil() as i64..=(hi / step).floor() as i64 {
            let rpm = k as f64 * step;
            out.push_str(&format!("{rpm:.0}"));
            for (_, points) in &columns {
                out.push(',');
                if let Some(v) = value_at(points, rpm) {
                    out.push_str(&crate::csv_export::format_value(v));
                }
            }
            out.push_str("\r\n");
        }
        Some(out)
    }

    /// The pulls of a log for MCP: English text, power in W and torque in N·m (P1, Q5, Q6).
    pub(crate) fn pulls_info(&mut self, file_index: usize) -> crate::ipc::commands::PullsInfo {
        use crate::ipc::commands::{PullInfo, PullPeak, PullsInfo};
        let views = self.pull_views();
        let log = self
            .files
            .get(file_index)
            .and_then(|f| self.pulls.logs.get(&f.load_id));
        let found = log.map(|l| (l.found.threshold, l.found.never_full));
        let unit = self.power_unit;
        let peak = |p: CurvePoint, torque: bool| {
            let (value, si, display_value, display_unit) = if torque {
                let nm = p.torque();
                (
                    nm,
                    "N\u{00B7}m",
                    unit.from_newton_metres(nm),
                    unit.torque_symbol(),
                )
            } else {
                (p.watts, "W", unit.from_watts(p.watts), unit.power_symbol())
            };
            PullPeak {
                value,
                unit: si.to_string(),
                display_value,
                display_unit: display_unit.to_string(),
                rpm: p.rpm,
                at_end_of_pull: p.edge,
            }
        };
        PullsInfo {
            pulls: views
                .iter()
                .filter(|v| v.file_index == file_index)
                .map(|v| {
                    let peaks = v.curve.as_ref().ok().and_then(|c| pulls::peaks(c));
                    let why = v.curve.as_ref().err().copied();
                    PullInfo {
                        number: v.index + 1,
                        start_time: v.pull.start,
                        end_time: v.pull.end,
                        rpm_from: v.pull.rpm_from,
                        rpm_to: v.pull.rpm_to,
                        gear: v.gear.clone(),
                        kmh_per_1000_rpm: v.kmh_per_1000,
                        no_power_id: why.map(|w| no_power_id(w).to_string()),
                        no_power: why
                            .map(|w| no_power(w, v.cause, self.pulls.smoothing, MCP_LOCALE)),
                        peak_power: peaks.map(|p| peak(p.0, false)),
                        peak_torque: peaks.map(|p| peak(p.1, true)),
                    }
                })
                .collect(),
            full_throttle: found.and_then(|f| f.0),
            highest_throttle: found.and_then(|f| f.1),
            car: self.car_name(file_index),
            load_problem: log.and_then(|l| l.load_warning.clone()),
        }
    }

    pub(crate) fn pull_curve_info(
        &mut self,
        file_index: usize,
        number: usize,
    ) -> Result<crate::ipc::commands::PullCurveInfo, String> {
        let views = self.pull_views();
        let v = views
            .iter()
            .find(|v| v.file_index == file_index && v.index + 1 == number)
            .ok_or_else(|| format!("The log has no pull {number}. Call find_pulls first"))?;
        let curve = v
            .curve
            .as_ref()
            .map_err(|e| no_power(*e, v.cause, self.pulls.smoothing, MCP_LOCALE))?;
        let mut notes = vec![
            "Estimated at the wheels, from the car's weight and acceleration".to_string(),
            t!("pulls.validity", locale = MCP_LOCALE).to_string(),
        ];
        if v.physics.is_some_and(|p| p.cda_m2 <= 0.0) {
            notes.push(t!("pulls.no_drag", locale = MCP_LOCALE).to_string());
        }
        notes.extend(self.pull_notes(&[v], MCP_LOCALE));
        let unit = self.power_unit;
        Ok(crate::ipc::commands::PullCurveInfo {
            number,
            rpm: curve.iter().map(|p| p.rpm).collect(),
            wheel_power: curve.iter().map(|p| p.watts).collect(),
            power_unit: "W".to_string(),
            torque: curve.iter().map(|p| p.torque()).collect(),
            torque_unit: "N\u{00B7}m".to_string(),
            display_power_unit: unit.power_symbol().to_string(),
            display_power_per_watt: unit.from_watts(1.0),
            display_torque_unit: unit.torque_symbol().to_string(),
            display_torque_per_newton_metre: unit.from_newton_metres(1.0),
            notes,
        })
    }

    // ---- MCP setup (P3) ------------------------------------------------------------------------

    pub(crate) fn vehicles_info(&mut self) -> Vec<crate::ipc::commands::VehicleInfo> {
        if !self.pulls.vehicles_pending {
            self.pulls.vehicles.refresh();
        }
        self.pulls.vehicles.items.iter().map(vehicle_info).collect()
    }

    /// A car by id, else by name.
    fn vehicle_id(&self, key: &str) -> Option<String> {
        let cars = &self.pulls.vehicles.items;
        cars.iter()
            .find(|c| c.id == key)
            .or_else(|| cars.iter().find(|c| c.name == key))
            .map(|c| c.id.clone())
    }

    pub(crate) fn save_vehicle_info(
        &mut self,
        p: &crate::ipc::commands::SaveVehicleParams,
    ) -> Result<crate::ipc::commands::VehicleInfo, String> {
        let name = p.name.trim().to_string();
        if name.is_empty() {
            return Err("A car needs a name".to_string());
        }
        let check = |what: &str, v: Option<f64>, lo: f64, hi: f64| -> Result<(), String> {
            match v {
                Some(v) if !(v.is_finite() && (lo..=hi).contains(&v)) => {
                    Err(format!("{what} {v} is outside {lo} to {hi}"))
                }
                _ => Ok(()),
            }
        };
        check("mass_kg", p.mass_kg, 0.0, 60_000.0)?;
        check("cda_m2", p.cda_m2, 0.0, 20.0)?;
        check("crr", p.crr, 0.0, 0.2)?;
        check("inertia", p.inertia, 0.0, 5.0)?;
        check("loss_pct", p.loss_pct, 0.0, 50.0)?;
        let mut gears: Vec<(Option<String>, f64)> = Vec::new();
        for (i, g) in p.gears.iter().flatten().enumerate() {
            let kmh = match (
                g.kmh_per_1000,
                g.gear_ratio,
                g.final_drive,
                g.tyre_circumference_mm,
            ) {
                (Some(k), None, None, None) => k,
                (None, Some(r), Some(f), Some(c)) => {
                    check("gear_ratio", Some(r), 0.1, 20.0)?;
                    check("final_drive", Some(f), 0.1, 20.0)?;
                    check("tyre_circumference_mm", Some(c), 500.0, 5000.0)?;
                    crate::vehicles::kmh_per_1000_from_gearing(r, f, c)
                }
                _ => {
                    return Err(format!(
                        "Gear {}: give kmh_per_1000, or gear_ratio, final_drive and \
                         tyre_circumference_mm",
                        i + 1
                    ));
                }
            };
            check("kmh_per_1000", Some(kmh), 0.5, 200.0)?;
            gears.push((g.name.clone().filter(|n| !n.trim().is_empty()), kmh));
        }
        if !self.pulls.vehicles_pending {
            self.pulls.vehicles.refresh();
        }
        let cars = &self.pulls.vehicles.items;
        let by_name = cars.iter().find(|c| c.name == name).map(|c| c.id.clone());
        let target = match &p.id {
            Some(id) => {
                if !cars.iter().any(|c| c.id == *id) {
                    return Err(format!("No car with id {id}. Call list_vehicles"));
                }
                if by_name.as_ref().is_some_and(|other| other != id) {
                    return Err(format!("Another car is named {name}"));
                }
                Some(id.clone())
            }
            None if by_name.is_some() && !p.replace => {
                return Err(format!(
                    "A car named {name} exists. Pass its id, or replace: true to change it"
                ));
            }
            None => by_name,
        };
        let mut car = match &target {
            Some(id) => cars.iter().find(|c| c.id == *id).cloned().expect("found"),
            None => Vehicle::new(name.clone()),
        };
        car.name = name;
        car.mass_kg = p.mass_kg.unwrap_or(car.mass_kg);
        car.cda_m2 = p.cda_m2.unwrap_or(car.cda_m2);
        car.crr = p.crr.unwrap_or(car.crr);
        car.inertia = p.inertia.unwrap_or(car.inertia);
        car.loss_pct = p.loss_pct.unwrap_or(car.loss_pct);
        if p.gears.is_some() {
            let old = std::mem::take(&mut car.gears);
            for (name, kmh) in gears {
                match name.and_then(|n| old.iter().find(|g| g.name == n.trim()).cloned()) {
                    // Same name: same id, so the pulls set to it stay set
                    Some(mut g) => {
                        g.kmh_per_1000 = kmh;
                        car.gears.push(g);
                    }
                    None => {
                        car.add_gear(kmh);
                        if let Some(n) = p
                            .gears
                            .iter()
                            .flatten()
                            .nth(car.gears.len() - 1)
                            .and_then(|g| g.name.clone())
                            .filter(|n| !n.trim().is_empty())
                        {
                            car.gears.last_mut().expect("added").name = n.trim().to_string();
                        }
                    }
                }
            }
        }
        let mut names: Vec<&str> = car.gears.iter().map(|g| g.name.as_str()).collect();
        names.sort_unstable();
        if let Some(w) = names.windows(2).find(|w| w[0] == w[1]) {
            return Err(format!(
                "Two gears are named {}: give each its own name",
                w[0]
            ));
        }
        let info = vehicle_info(&car);
        self.change_vehicles(|cars| match cars.iter_mut().find(|c| c.id == car.id) {
            Some(c) => *c = car,
            None => cars.push(car),
        });
        Ok(info)
    }

    pub(crate) fn delete_vehicle_info(
        &mut self,
        key: &str,
        confirm: bool,
    ) -> Result<crate::ipc::commands::VehicleDeletedInfo, String> {
        if !self.pulls.vehicles_pending {
            self.pulls.vehicles.refresh();
        }
        let id = self
            .vehicle_id(key)
            .ok_or_else(|| format!("No car {key}. Call list_vehicles"))?;
        if !confirm {
            return Err("Deleting a car cannot be undone: pass confirm: true".to_string());
        }
        let name = self
            .pulls
            .vehicles
            .items
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        // The logs whose settings name the car: the saved ones, and the open ones not saved yet
        let mut logs: Vec<String> = Vec::new();
        if let Some(Ok(dir)) = self.pulls.dir.as_ref().map(std::fs::read_dir) {
            for entry in dir.flatten() {
                // Only the settings files, read without `load_from`: that copies an unreadable
                // file to a `.bak`, and a read for a list must write nothing
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(file) = PullSetupFile::parse(&text) else {
                    continue;
                };
                if let Some(s) = file.items.first()
                    && s.vehicle.as_deref() == Some(id.as_str())
                {
                    logs.push(s.name.clone());
                }
            }
        }
        for f in &self.files {
            if let Some(l) = self.pulls.logs.get(&f.load_id)
                && l.setup().vehicle.as_deref() == Some(id.as_str())
                && !logs.contains(&f.name)
            {
                logs.push(f.name.clone());
            }
        }
        logs.sort();
        self.change_vehicles(|cars| cars.retain(|c| c.id != id));
        Ok(crate::ipc::commands::VehicleDeletedInfo {
            deleted: name,
            logs,
        })
    }

    /// Change what was chosen for a log's pulls, through `change_pull_setup` (R8). Every input is
    /// checked first, so a refused call changes nothing.
    pub(crate) fn set_pull_setup_info(
        &mut self,
        p: &crate::ipc::commands::PullSetupParams,
    ) -> Result<crate::ipc::commands::PullsInfo, String> {
        let file_index = self.file_index(&p.file_id)?;
        self.find_all_pulls();
        if !self.pulls.vehicles_pending {
            self.pulls.vehicles.refresh();
        }
        let vehicle = match p.vehicle.as_deref().map(str::trim) {
            None => None,
            Some("") => Some(None),
            Some(key) => {
                Some(Some(self.vehicle_id(key).ok_or_else(|| {
                    format!("No car {key}. Call list_vehicles")
                })?))
            }
        };
        let speed = match p.speed_unit.as_deref() {
            None => None,
            Some("kmh" | "km/h") => Some(Some(1.0 / 3.6)),
            Some("mph") => Some(Some(0.44704)),
            Some("auto") => Some(None),
            Some(u) => return Err(format!("Unknown speed unit {u}: use kmh, mph or auto")),
        };
        let names: Vec<String> = self.files[file_index]
            .log
            .channels
            .iter()
            .map(|c| c.name())
            .collect();
        let mut channels = Vec::new();
        for (role, name) in p.channels.iter().flatten() {
            let r = ROLES
                .into_iter()
                .find(|r| crate::ipc::tables::role_id(*r) == *role)
                .ok_or_else(|| {
                    let ids: Vec<String> =
                        ROLES.into_iter().map(crate::ipc::tables::role_id).collect();
                    format!("Unknown role {role}. Roles: {ids:?}")
                })?;
            let name = if name.trim().is_empty() {
                String::new()
            } else {
                names
                    .iter()
                    .find(|n| n.eq_ignore_ascii_case(name.trim()))
                    .cloned()
                    .ok_or_else(|| format!("The log has no channel {name}"))?
            };
            channels.push((r, name));
        }
        if p.full_throttle.is_some() && p.full_throttle_auto {
            return Err("Give full_throttle or full_throttle_auto, not both".to_string());
        }
        if let Some(v) = p.full_throttle
            && !(0.0..=1000.0).contains(&v)
        {
            return Err(format!("full_throttle {v} is outside 0 to 1000"));
        }
        let weather = match (&p.weather, p.clear_weather) {
            (Some(_), true) => return Err("Give weather or clear_weather, not both".to_string()),
            (Some(w), false) => {
                for (what, v, lo, hi) in [
                    ("pressure_kpa", w.pressure_kpa, 50.0, 110.0),
                    ("temperature_c", w.temperature_c, -40.0, 60.0),
                    ("humidity_pct", w.humidity_pct, 0.0, 100.0),
                ] {
                    if !(lo..=hi).contains(&v) {
                        return Err(format!("{what} {v} is outside {lo} to {hi}"));
                    }
                }
                Some(Some(pulls::Weather {
                    pressure_kpa: w.pressure_kpa,
                    temperature_c: w.temperature_c,
                    humidity_pct: w.humidity_pct,
                }))
            }
            (None, true) => Some(None),
            (None, false) => None,
        };
        let smoothing = match p.smoothing.as_deref() {
            None => None,
            Some("less") => Some(Smoothing::Less),
            Some("normal") => Some(Smoothing::Normal),
            Some("more") => Some(Smoothing::More),
            Some(s) => return Err(format!("Unknown smoothing {s}: use less, normal or more")),
        };
        // Gears: a pull number now, stored by record (pulls renumber on a rescan)
        let mut picks: Vec<(std::ops::RangeInclusive<usize>, usize, Option<String>)> = Vec::new();
        if let Some(gears) = &p.gears {
            let setup = self.pull_setup(file_index);
            let car_id = match &vehicle {
                Some(v) => v.clone(),
                None => setup.vehicle.clone(),
            };
            let car = car_id
                .as_ref()
                .and_then(|id| self.pulls.vehicles.items.iter().find(|c| c.id == *id))
                .cloned();
            let views = self.pull_views();
            for g in gears {
                let v = views
                    .iter()
                    .find(|v| v.file_index == file_index && v.index + 1 == g.pull)
                    .ok_or_else(|| format!("The log has no pull {}. Call find_pulls", g.pull))?;
                let gear = if g.gear.trim().is_empty() {
                    None
                } else {
                    let car = car.as_ref().ok_or("Choose a car with gears first")?;
                    let found = car
                        .gears
                        .iter()
                        .find(|x| x.id == g.gear)
                        .or_else(|| car.gears.iter().find(|x| x.name == g.gear.trim()))
                        .ok_or_else(|| format!("The car has no gear {}", g.gear))?;
                    Some(found.id.clone())
                };
                picks.push((
                    v.pull.first..=v.pull.last,
                    v.pull.first.midpoint(v.pull.last),
                    gear,
                ));
            }
        }
        let rescan = !channels.is_empty()
            || speed.is_some()
            || p.full_throttle.is_some()
            || p.full_throttle_auto;
        let (full, auto) = (p.full_throttle, p.full_throttle_auto);
        let sae = p.sae;
        self.change_pull_setup(file_index, rescan, |s| {
            if let Some(v) = vehicle {
                s.vehicle = v;
            }
            if let Some(u) = speed {
                s.speed_unit_mps = u;
            }
            s.channels.extend(channels);
            if full.is_some() {
                s.full_throttle = full;
            }
            if auto {
                s.full_throttle = None;
            }
            if let Some(w) = weather {
                s.weather = w;
            }
            if let Some(on) = sae {
                s.sae = on;
            }
            if s.weather.is_none() {
                s.sae = false;
            }
            for (range, record, gear) in picks {
                s.gears.retain(|g| !range.contains(&g.record));
                s.gears.extend(gear.map(|gear| GearPick { record, gear }));
            }
        });
        if let Some(sm) = smoothing {
            self.pulls.smoothing = sm;
        }
        Ok(self.pulls_info(file_index))
    }

    // ---- Tool Properties ---------------------------------------------------------------------

    pub(crate) fn render_pulls_properties(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        ui.label(egui::RichText::new(t!("pulls.name")).heading().strong());
        ui.label(
            egui::RichText::new(t!("pulls.description"))
                .small()
                .color(t.ink_subtle),
        );
        ui.add_space(space::SPACE_2);
        let Some(file_index) = self.selected_file.filter(|i| *i < self.files.len()) else {
            ui.label(
                egui::RichText::new(t!("pulls.load_file_hint"))
                    .small()
                    .color(t.ink_subtle),
            );
            return;
        };
        self.settle_new_pulls();
        ui.label(
            egui::RichText::new(t!(
                "table_gen.setup_header",
                file = self.files[file_index].name.as_str()
            ))
            .small()
            .color(t.ink_subtle),
        );
        egui::ScrollArea::vertical()
            .id_salt("pulls_properties")
            .show(ui, |ui| {
                self.render_pull_car(ui, file_index);
                self.render_pull_display(ui, file_index);
                self.render_pull_weather(ui, file_index);
                self.render_pull_channels(ui, file_index);
            });
    }

    #[cfg(test)]
    pub(crate) fn pull_setup_of(&self, file_index: usize) -> PullSetup {
        self.pull_setup(file_index)
    }

    fn pull_setup(&self, file_index: usize) -> PullSetup {
        self.files
            .get(file_index)
            .and_then(|f| self.pulls.logs.get(&f.load_id))
            .map(LogPulls::setup)
            .unwrap_or_default()
    }

    fn render_pull_car(&mut self, ui: &mut egui::Ui, file_index: usize) {
        let t = self.tokens;
        section(ui, &t!("pulls.car"));
        let car = self.pulls.car(&self.pull_setup(file_index)).cloned();
        let names = self.pulls.vehicles.names();
        let current = car.as_ref().map(|c| c.id.clone());
        let mut chosen = current.clone();
        egui::ComboBox::from_id_salt("pull_car")
            .selected_text(
                car.as_ref()
                    .map_or_else(|| t!("pulls.no_car").into(), |c| c.name.clone()),
            )
            .width(ui.available_width() - space::SPACE_2)
            .truncate()
            .show_ui(ui, |ui| {
                for c in &self.pulls.vehicles.items {
                    ui.selectable_value(&mut chosen, Some(c.id.clone()), &c.name);
                }
            });
        if chosen != current {
            self.choose_pull_car(file_index, chosen.clone());
        }
        ui.horizontal(|ui| {
            if components::button_sm(ui, Kind::Secondary, Some(icon::PLUS), t!("pulls.new_car"))
                .clicked()
            {
                self.create_pull_car(file_index, 0.0);
            }
            if let Some(id) = &current {
                // Two clicks: it is permanent. The second label names the open logs that use
                // the car (F8).
                let confirm = self.delete_car_confirm_text(id);
                if components::confirm_button(
                    ui,
                    ("delete_car", id),
                    Kind::Ghost,
                    Some(icon::TRASH),
                    t!("layouts.delete"),
                    confirm,
                ) {
                    self.change_vehicles(|cars| cars.retain(|c| c.id != *id));
                }
            }
        });
        let Some(car) = car else {
            ui.label(
                egui::RichText::new(t!("pulls.car_hint"))
                    .small()
                    .color(t.ink_subtle),
            );
            return;
        };
        let mut edited = car.clone();

        let width = ui.available_width() - space::SPACE_2;
        if let Some(name) = name_field(ui, &car.id, &car.name, width)
            && !names.contains(&name)
        {
            edited.name = name;
        }

        egui::Grid::new("pull_car_values")
            .num_columns(2)
            .spacing([space::SPACE_3, space::SPACE_1])
            .show(ui, |ui| {
                ui.label(t!("pulls.mass"))
                    .on_hover_text(t!("pulls.mass_hint"));
                ui.horizontal(|ui| {
                    mass_fields(ui, &mut edited.mass_kg);
                });
                ui.end_row();
            });
        // Values most users leave alone (B3); the summary gives the two that matter most
        let advanced = format!(
            "CdA {:.2} m² \u{00B7} {} {:.0} %",
            edited.cda_m2,
            t!("pulls.loss"),
            edited.loss_pct
        );
        components::Section::new("pulls.advanced", t!("pulls.advanced"))
            .summary(advanced)
            .show(ui, |ui| {
                egui::Grid::new("pull_car_advanced")
                    .num_columns(2)
                    .spacing([space::SPACE_3, space::SPACE_1])
                    .show(ui, |ui| {
                        ui.label(t!("pulls.cda"))
                            .on_hover_text(t!("pulls.cda_hint"));
                        number(ui, &mut edited.cda_m2, 0.0..=20.0, 2, " m²");
                        ui.end_row();
                        ui.label(t!("pulls.crr"))
                            .on_hover_text(t!("pulls.crr_hint"));
                        number(ui, &mut edited.crr, 0.0..=0.2, 3, "");
                        ui.end_row();
                        ui.label(t!("pulls.inertia"))
                            .on_hover_text(t!("pulls.inertia_hint"));
                        number(ui, &mut edited.inertia, 0.0..=5.0, 3, " kg\u{00B7}m²");
                        ui.end_row();
                        ui.label(t!("pulls.loss"))
                            .on_hover_text(t!("pulls.loss_hint"));
                        number(ui, &mut edited.loss_pct, 0.0..=50.0, 1, " %");
                        ui.end_row();
                    });
            });

        let speed = self.unit_preferences.speed;
        let per_kmh = speed.convert_from_kmh(1.0);
        ui.add_space(space::SPACE_2);
        ui.label(t!("pulls.gears", unit = speed.symbol()))
            .on_hover_text(t!("pulls.gears_hint"));
        let mut remove = None;
        for (i, gear) in edited.gears.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                if let Some(name) = name_field(ui, &gear.id, &gear.name, 40.0) {
                    gear.name = name;
                }
                let mut shown = gear.kmh_per_1000 * per_kmh;
                if number(ui, &mut shown, 0.5..=200.0, 2, "") {
                    gear.kmh_per_1000 = shown / per_kmh;
                }
                if components::icon_button(ui, icon::TRASH, t!("layouts.delete")).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            edited.gears.remove(i);
        }
        // Gears the log shows and the car does not have yet
        let load_id = self.files[file_index].load_id;
        let measured: Vec<f64> = self.pulls.logs.get(&load_id).map_or(Vec::new(), |l| {
            l.found
                .gears
                .iter()
                .map(|g| g * KMH_PER_1000)
                .filter(|m| {
                    let near =
                        |g: &crate::vehicles::Gear| (g.kmh_per_1000 / m - 1.0).abs() <= CAR_GEAR;
                    !edited.gears.iter().any(near)
                })
                .collect()
        });
        if !measured.is_empty()
            && components::button_sm(
                ui,
                Kind::Secondary,
                Some(icon::PLUS),
                t!("pulls.add_measured", count = measured.len()),
            )
            .on_hover_text(t!("pulls.add_measured_hint"))
            .clicked()
        {
            for m in measured {
                edited.add_gear(m);
            }
        }
        egui::CollapsingHeader::new(t!("pulls.calculator"))
            .id_salt("pull_gearing")
            .show(ui, |ui| {
                if self.pulls.gearing == [0.0; 3] {
                    self.pulls.gearing = [1.0, 3.44, 1500.0];
                }
                let g = &mut self.pulls.gearing;
                egui::Grid::new("pull_gearing_values")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label(t!("pulls.gear_ratio"));
                        number(ui, &mut g[0], 0.1..=20.0, 3, "");
                        ui.end_row();
                        ui.label(t!("pulls.final_drive"));
                        number(ui, &mut g[1], 0.1..=20.0, 3, "");
                        ui.end_row();
                        ui.label(t!("pulls.tyre"))
                            .on_hover_text(t!("pulls.tyre_hint"));
                        number(ui, &mut g[2], 500.0..=5000.0, 0, " mm");
                        ui.end_row();
                    });
                let kmh = kmh_per_1000_from_gearing(g[0], g[1], g[2]);
                let label = t!(
                    "pulls.add_gear",
                    value = format!("{:.2}", kmh * per_kmh),
                    unit = speed.symbol()
                );
                if components::button_sm(ui, Kind::Secondary, Some(icon::PLUS), label).clicked() {
                    edited.add_gear(kmh);
                }
            });

        if edited != car {
            self.change_vehicles(|cars| {
                // Nothing to do when a second UltraLog has just deleted it
                if let Some(c) = cars.iter_mut().find(|c| c.id == edited.id) {
                    *c = edited;
                }
            });
        }
    }

    fn render_pull_display(&mut self, ui: &mut egui::Ui, file_index: usize) {
        let t = self.tokens;
        section(ui, &t!("pulls.display"));
        components::segmented(
            ui,
            &mut self.power_unit,
            &[
                (PowerUnit::Hp, "hp \u{00B7} lb\u{00B7}ft"),
                (PowerUnit::Kw, "kW \u{00B7} N\u{00B7}m"),
            ],
        );
        let setup = self.pull_setup(file_index);
        let has_loss = self.pulls.car(&setup).is_some_and(|c| c.loss_pct > 0.0);
        if has_loss {
            components::segmented(
                ui,
                &mut self.pulls.at,
                &[
                    (At::Wheel, &t!("pulls.at_wheels")),
                    (At::Crank, &t!("pulls.at_crank")),
                ],
            );
        }
        ui.label(t!("pulls.smoothing"))
            .on_hover_text(t!("pulls.smoothing_hint"));
        components::segmented(
            ui,
            &mut self.pulls.smoothing,
            &[
                (Smoothing::Less, &t!("pulls.less")),
                (Smoothing::Normal, &t!("pulls.normal")),
                (Smoothing::More, &t!("pulls.more")),
            ],
        );
        ui.add_space(space::SPACE_1);
        ui.label(t!("pulls.compare_channel"));
        let options = self.name_list(file_index, true);
        let before = self.pull_channel_name(file_index);
        let mut chosen = before.clone();
        channel_picker(ui, "pull_compare", &options, &mut chosen, Vec::new);
        let chosen = chosen.filter(|c| !c.is_empty());
        if chosen != before {
            self.pulls.channel = chosen;
            self.pulls.channel_picked = true;
        }

        ui.add_space(space::SPACE_1);
        let load_id = self.files[file_index].load_id;
        let setup = self.pull_setup(file_index);
        let full = self.pulls.logs.get(&load_id).and_then(|l| {
            ui.horizontal(|ui| threshold_control(ui, &t, &setup, &l.found))
                .inner
        });
        if let Some(full) = full {
            self.change_pull_setup(file_index, true, |s| s.full_throttle = full);
        }
    }

    fn render_pull_weather(&mut self, ui: &mut egui::Ui, file_index: usize) {
        let t = self.tokens;
        let setup = self.pull_setup(file_index);
        let (mut on, mut sae) = (setup.weather.is_some(), setup.sae);
        let mut weather = setup.weather;
        let summary = match (weather, sae) {
            (None, _) => t!("pulls.weather_off").to_string(),
            (Some(w), false) => format!("{:.1} kPa", w.pressure_kpa),
            (Some(w), true) => format!("{:.1} kPa \u{00B7} SAE J1349", w.pressure_kpa),
        };
        ui.add_space(space::SPACE_2);
        components::Section::new("pulls.weather", t!("pulls.weather"))
            .summary(summary)
            .show(ui, |ui| {
                components::checkbox(ui, &mut on, t!("pulls.use_weather"))
                    .on_hover_text(t!("pulls.use_weather_hint"));
                if on && weather.is_none() {
                    let file = &self.files[file_index];
                    let logged = self
                        .pulls
                        .logs
                        .get(&file.load_id)
                        .and_then(|l| column(file, l.mapping.get(ChannelRole::Barometer)?))
                        .and_then(crate::analysis::tables::stats::median)
                        .and_then(to_kpa);
                    weather = Some(Weather {
                        pressure_kpa: logged.unwrap_or(101.3),
                        temperature_c: 20.0,
                        humidity_pct: 50.0,
                    });
                }
                if !on {
                    weather = None;
                    sae = false;
                }
                if let Some(w) = &mut weather {
                    let unit = self.unit_preferences.temperature;
                    let zero = unit.convert_from_celsius(0.0);
                    let per_degree = unit.convert_from_celsius(1.0) - zero;
                    egui::Grid::new("pull_weather")
                        .num_columns(2)
                        .spacing([space::SPACE_3, space::SPACE_1])
                        .show(ui, |ui| {
                            ui.label(t!("pulls.pressure"));
                            number(ui, &mut w.pressure_kpa, 50.0..=110.0, 1, " kPa");
                            ui.end_row();
                            ui.label(t!("pulls.temperature"))
                                .on_hover_text(t!("pulls.temperature_hint"));
                            let mut shown = w.temperature_c * per_degree + zero;
                            let range = -40.0 * per_degree + zero..=60.0 * per_degree + zero;
                            if number(ui, &mut shown, range, 1, &format!(" {}", unit.symbol())) {
                                w.temperature_c = (shown - zero) / per_degree;
                            }
                            ui.end_row();
                            ui.label(t!("pulls.humidity"));
                            number(ui, &mut w.humidity_pct, 0.0..=100.0, 0, " %");
                            ui.end_row();
                        });
                    components::checkbox(ui, &mut sae, t!("pulls.sae"));
                    if sae {
                        ui.label(
                            egui::RichText::new(t!("pulls.sae_note"))
                                .small()
                                .color(t.warning),
                        );
                    }
                }
            });
        if (weather, sae) != (setup.weather, setup.sae) {
            self.change_pull_setup(file_index, false, |s| (s.weather, s.sae) = (weather, sae));
        }
    }

    fn render_pull_channels(&mut self, ui: &mut egui::Ui, file_index: usize) {
        let file = &self.files[file_index];
        let Some(log) = self.pulls.logs.get(&file.load_id) else {
            return;
        };
        let setup = log.setup();
        let mapping = log.mapping.clone();
        // A speed without a unit is not used until the user says what it is
        let speed = mapping.get(ChannelRole::VehicleSpeed);
        let unit_unknown =
            speed.is_some_and(|n| speed_to_mps(file, n, &PullSetup::default()).is_none());
        let options = self.name_list(file_index, false);
        let custom = &self.custom_normalizations;
        let mut changed: Option<(ChannelRole, String)> = None;
        let mut unit = setup.speed_unit_mps;

        let found = ROLES.iter().filter(|r| mapping.get(**r).is_some()).count();
        let summary = t!("pulls.channels_summary", found = found, total = ROLES.len());
        // Open by itself while something the tool needs is missing (B3)
        let missing = mapping.get(ChannelRole::Rpm).is_none() || (unit_unknown && unit.is_none());
        components::Section::new("pulls.channels", t!("pulls.channels"))
            .summary(summary)
            .force_open(missing)
            .show(ui, |ui| {
                for role in ROLES {
                    ui.label(
                        egui::RichText::new(crate::ui::channel_list::role_label(role)).small(),
                    )
                    .on_hover_text(crate::ui::channel_list::role_hint(role));
                    let mut chosen = mapping.get(role).map(str::to_string);
                    let before = chosen.clone();
                    channel_picker(ui, role.label(), &options, &mut chosen, || {
                        candidate_names(&file.log, role, custom)
                    });
                    if chosen != before {
                        changed = Some((role, chosen.unwrap_or_default()));
                    }
                    if role == ChannelRole::VehicleSpeed && unit_unknown {
                        // A wrapped label: a notice would widen the side panel
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {}",
                                icon::WARNING,
                                t!("pulls.speed_unit")
                            ))
                            .small()
                            .color(self.tokens.warning),
                        );
                        components::segmented(
                            ui,
                            &mut unit,
                            &[(Some(KMH_MPS), "km/h"), (Some(MPH_MPS), "mph")],
                        );
                    }
                }
            });
        if changed.is_some() || unit != setup.speed_unit_mps {
            self.change_pull_setup(file_index, true, |s| {
                s.speed_unit_mps = unit;
                s.channels.extend(changed);
            });
        }
    }
}

/// A chart over RPM with one labelled value scale. Power starts at 0.
fn chart_model(
    title: String,
    series: Vec<(String, usize, Vec<ExtraLine>)>,
    rpm: (f64, f64),
    from_zero: bool,
) -> ChartModel {
    let (mut lo, mut hi) = series
        .iter()
        .flat_map(|s| &s.2)
        .flat_map(|l| &l.points)
        .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])));
    if from_zero {
        lo = lo.min(0.0);
    }
    let margin = if hi > lo { 0.05 * (hi - lo) } else { 1.0 };
    hi += margin;
    if lo < 0.0 || !from_zero {
        lo -= margin;
    }
    let scale = |v: f64| (v - lo) / (hi - lo);
    let step = nice_step(hi - lo, 6.0);
    let decimals = (-step.log10().floor()).max(0.0) as usize;
    let y_ticks = ((lo / step).ceil() as i64..=(hi / step).floor() as i64)
        .map(|k| k as f64 * step)
        .map(|v| (scale(v), format!("{v:.decimals$}")))
        .collect();
    ChartModel {
        series: series
            .into_iter()
            .map(|(name, color_index, mut extra)| {
                for p in extra.iter_mut().flat_map(|l| &mut l.points) {
                    p[1] = scale(p[1]);
                }
                SeriesModel {
                    name,
                    unit: String::new(),
                    color_index,
                    log: None,
                    points: Vec::new(),
                    extra,
                }
            })
            .collect(),
        t0: rpm.0,
        t1: rpm.1,
        markers: Vec::new(),
        axes: Some(ChartAxes { title, y_ticks }),
        lower: None,
    }
}

/// Metres per second in 1 km/h and in 1 mph: the two units a speed without a unit can be.
const KMH_MPS: f64 = 1.0 / 3.6;
const MPH_MPS: f64 = 0.44704;

/// A weight in kg and in lb; either field changes the kg value. True when it changed.
fn mass_fields(ui: &mut egui::Ui, mass_kg: &mut f64) -> bool {
    const LB: f64 = 0.453_592_37;
    let mut changed = number(ui, mass_kg, 0.0..=60_000.0, 0, " kg");
    let mut lb = *mass_kg / LB;
    if number(ui, &mut lb, 0.0..=130_000.0, 0, " lb") {
        *mass_kg = lb * LB;
        changed = true;
    }
    changed
}

/// What counts as full throttle: found by UltraLog, or typed. Returns the new choice when
/// it changed (`None` inside is "automatic"). Draws nothing for a log with no throttle.
fn threshold_control(
    ui: &mut egui::Ui,
    t: &theme::Tokens,
    setup: &PullSetup,
    found: &Found,
) -> Option<Option<f64>> {
    let auto = found.threshold.or(found.never_full)?;
    let mut by_hand = setup.full_throttle.is_some();
    let mut level = setup.full_throttle.unwrap_or(auto);
    components::checkbox(ui, &mut by_hand, t!("pulls.full_throttle"))
        .on_hover_text(t!("pulls.full_throttle_hint"));
    if by_hand {
        number(ui, &mut level, 0.0..=1000.0, 1, "");
    } else {
        ui.label(
            egui::RichText::new(format!("\u{2265} {auto:.0}"))
                .monospace()
                .color(t.ink_subtle),
        );
    }
    let full = by_hand.then_some(level);
    (full != setup.full_throttle).then_some(full)
}

/// "No full-throttle pull found", with what the scan saw (H1): the highest throttle held
/// and the longest run that was not kept, beside what a pull needs.
fn none_found_text(found: &Found) -> String {
    let mut text = t!("pulls.none_found").to_string();
    if let Some(top) = found.top_throttle {
        text.push_str(&format!(
            " \u{00B7} {}",
            // A throttle logged as 0 to 1 would read "1"
            t!(
                "pulls.seen_throttle",
                value = if top <= 1.05 {
                    format!("{top:.2}")
                } else {
                    format!("{top:.0}")
                }
            )
        ));
    }
    if let Some((seconds, gain)) = found.longest_rejected {
        let (need_s, need_gain) = pulls::pull_minimums(found.threshold.is_some());
        text.push_str(&format!(
            " \u{00B7} {}",
            t!(
                "pulls.seen_run",
                seconds = format!("{seconds:.1}"),
                gain = format!("{gain:.0}"),
                need_s = format!("{need_s:.1}"),
                need_gain = format!("{need_gain:.0}")
            )
        ));
    }
    text
}

pub(super) fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(space::SPACE_3);
    ui.label(egui::RichText::new(title).heading().strong());
}

/// A name typed in a buffer, so that it changes once and not at every letter. Returns the new
/// name when the field is left.
fn name_field(ui: &mut egui::Ui, id: &str, current: &str, width: f32) -> Option<String> {
    let id = egui::Id::unique(("pulls_name", id));
    let mut name: String = ui
        .data(|d| d.get_temp(id))
        .unwrap_or_else(|| current.to_string());
    let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(width));
    if field.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        let name = name.trim();
        return (!name.is_empty() && name != current).then(|| name.to_string());
    }
    if field.changed() {
        ui.data_mut(|d| d.insert_temp(id, name));
    }
    None
}

/// A number the user types; true when it changed.
pub(super) fn number(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    decimals: usize,
    suffix: &str,
) -> bool {
    let field = egui::DragValue::new(value)
        .range(range)
        .speed(10f64.powi(-(decimals as i32)))
        .max_decimals(decimals)
        .suffix(suffix)
        // A value saved outside the range is shown as it is
        .clamp_existing_to_range(false);
    components::number_field(ui, field).changed()
}

/// The channels whose names fit a role, best first: the picker's *Suggested* group.
pub(super) fn candidate_names(
    log: &crate::parsers::types::Log,
    role: ChannelRole,
    custom: &HashMap<String, String>,
) -> Vec<String> {
    crate::analysis::tables::channel_map::name_candidates(log, role, Some(custom))
        .into_iter()
        .take(5)
        .map(|c| c.channel)
        .collect()
}

/// A channel from the picker. `None` means none. `suggest` gives the candidates for this
/// pick and is called only while the list is open.
pub(super) fn channel_picker(
    ui: &mut egui::Ui,
    id: &str,
    options: &[components::ChannelOption],
    chosen: &mut Option<String>,
    suggest: impl FnOnce() -> Vec<String>,
) {
    let width = ui.available_width() - space::SPACE_2;
    crate::ui::channel_list::pick_name(
        ui,
        ("pull_channel", id),
        options,
        chosen,
        &t!("pulls.none"),
        Some(width),
        suggest,
    );
}

/// Whether the power of two pulls was worked out with different values: another weight, or
/// another ratio for what must be the same gear (one measured in each log).
fn differs(a: &PullView, b: &PullView) -> bool {
    let ratio = match (a.kmh_per_1000, b.kmh_per_1000) {
        (Some(a), Some(b)) => (a / b - 1.0).abs(),
        _ => 0.0,
    };
    (a.physics, a.loss_pct) != (b.physics, b.loss_pct) || (1e-9..=CAR_GEAR).contains(&ratio)
}

/// Why a pull has no power, as a sentence.
fn no_power(why: NoPower, cause: RatioCause, smoothing: Smoothing, locale: &str) -> String {
    match why {
        // "Choose less smoothing" is no help at the least smoothing (D16)
        NoPower::TooShort if smoothing == Smoothing::Less => {
            t!("pulls.too_short_least_hint", locale = locale)
        }
        NoPower::TooShort => t!("pulls.too_short_hint", locale = locale),
        NoPower::Slip => t!("pulls.slip_hint", locale = locale),
        NoPower::NoRatio => match cause {
            RatioCause::NoSpeed => t!("pulls.needs_speed_hint", locale = locale),
            RatioCause::NoUnit => t!("pulls.needs_speed_unit_hint", locale = locale),
            RatioCause::NotSteady => t!("pulls.needs_gear_hint", locale = locale),
        },
        NoPower::NoMass => t!("pulls.needs_car_hint", locale = locale),
    }
    .to_string()
}

/// A stable id of why a pull has no power, for MCP.
fn no_power_id(why: NoPower) -> &'static str {
    match why {
        NoPower::TooShort => "too_short",
        NoPower::Slip => "slip",
        NoPower::NoRatio => "no_ratio",
        NoPower::NoMass => "no_car",
    }
}

/// Runs of a curve that are drawn solid or, near the ends of the pull, dashed. Neighbours share
/// a point, so the line has no gap.
pub(crate) fn parts(curve: &[CurvePoint]) -> Vec<(std::ops::Range<usize>, bool)> {
    let mut out: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
    for (i, w) in curve.windows(2).enumerate() {
        let edge = w[0].edge || w[1].edge;
        match out.last_mut() {
            Some((range, e)) if *e == edge => range.end = i + 2,
            _ => out.push((i..i + 2, edge)),
        }
    }
    out
}

/// The value of a curve at `x`, between its points; `None` outside it.
pub(crate) fn value_at(points: &[[f64; 2]], x: f64) -> Option<f64> {
    let i = points.partition_point(|p| p[0] < x);
    let b = points.get(i)?;
    if b[0] == x {
        return Some(b[1]);
    }
    let a = points.get(i.checked_sub(1)?)?;
    Some(a[1] + (x - a[0]) / (b[0] - a[0]) * (b[1] - a[1]))
}

/// `6,050`
fn thousands(v: f64) -> String {
    let v = v.round() as i64;
    if v >= 1000 {
        format!("{},{:03}", v / 1000, v % 1000)
    } else {
        v.to_string()
    }
}

fn vehicle_info(c: &Vehicle) -> crate::ipc::commands::VehicleInfo {
    crate::ipc::commands::VehicleInfo {
        id: c.id.clone(),
        name: c.name.clone(),
        mass_kg: c.mass_kg,
        cda_m2: c.cda_m2,
        crr: c.crr,
        inertia: c.inertia,
        loss_pct: c.loss_pct,
        gears: c
            .gears
            .iter()
            .map(|g| crate::ipc::commands::GearInfo {
                id: g.id.clone(),
                name: g.name.clone(),
                kmh_per_1000: g.kmh_per_1000,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::LoadResult;

    fn app_with(paths: &[&str]) -> UltraLogApp {
        let mut app = UltraLogApp::default();
        for path in paths {
            let LoadResult::Success(file) = UltraLogApp::load_file_sync(PathBuf::from(path)) else {
                panic!("{path} does not load");
            };
            let index = app.files.len();
            let mut tab = crate::state::Tab::new(index, file.name.clone());
            let times = file.log.get_times_as_f64();
            tab.time_range = Some((times[0], times[times.len() - 1]));
            app.files.push(*file);
            app.tabs.push(tab);
            app.selected_file = Some(index);
            app.active_tab = Some(index);
        }
        app
    }

    fn with_car(app: &mut UltraLogApp, mass_kg: f64, gears: &[f64]) {
        app.find_all_pulls();
        let mut car = Vehicle::new("Mini".into());
        car.mass_kg = mass_kg;
        car.cda_m2 = 0.6;
        for g in gears {
            car.add_gear(*g);
        }
        let id = car.id.clone();
        app.change_vehicles(|cars| cars.push(car));
        for i in 0..app.files.len() {
            app.change_pull_setup(i, false, |s| s.vehicle = Some(id.clone()));
        }
    }

    const RUSEFI: &str = "exampleLogs/rusefi/rusefilog.mlg";
    const HALTECH: &str = "exampleLogs/haltech/2025-03-06_0937pm_Logs658to874.csv";
    const BOOST_RUN: &str = "exampleLogs/emerald/EM Log MG ZS Turbo boost run.lg1";

    #[test]
    fn real_logs_give_the_known_pulls() {
        for (path, count) in [
            (RUSEFI, 1),
            (BOOST_RUN, 4),
            (HALTECH, 0),
            ("exampleLogs/haltech/2025-07-18_0215pm_Log1118.csv", 0),
            ("exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv", 0),
            ("exampleLogs/emerald/EM Log K3 idle.lg1", 0),
            ("exampleLogs/mhd/mhd-n55-pull.csv", 1),
        ] {
            let mut app = app_with(&[path]);
            let views = app.pull_views();
            let log = &app.pulls.logs[&app.files[0].load_id];
            println!("{path}\n  {:?}", log.mapping.assignments);
            for v in views.iter() {
                println!("  {:?}", v.pull);
            }
            assert_eq!(views.len(), count, "{path}");
        }
    }

    #[test]
    fn a_typed_threshold_finds_part_throttle_runs() {
        // Two runs at 73-87 % pedal, in a log whose pedal reached 86 % for half a second
        let mut app = app_with(&[HALTECH]);
        app.find_all_pulls();
        app.change_pull_setup(0, true, |s| s.full_throttle = Some(70.0));
        let views = app.pull_views();
        assert!(
            views
                .iter()
                .any(|v| (2763.0..2766.0).contains(&v.pull.start))
        );
        assert!(views.iter().all(|v| v.kmh_per_1000.is_some()), "{views:?}");
    }

    #[test]
    fn power_needs_a_car_and_scales_with_its_mass() {
        let mut app = app_with(&[RUSEFI]);
        assert_eq!(app.pull_views()[0].curve, Err(NoPower::NoMass));
        with_car(&mut app, 900.0, &[]);
        let peak = |app: &mut UltraLogApp| {
            let views = app.pull_views();
            pulls::peaks(views[0].curve.as_ref().unwrap())
                .unwrap()
                .0
                .watts
        };
        let light = peak(&mut app);
        assert!((250_000.0..500_000.0).contains(&light), "{light}");
        app.change_vehicles(|cars| cars[0].mass_kg = 1800.0);
        let heavy = peak(&mut app);
        assert!((1.6..2.0).contains(&(heavy / light)), "{}", heavy / light);
    }

    #[test]
    fn a_log_without_speed_needs_the_gear_picked() {
        let mut app = app_with(&[BOOST_RUN]);
        with_car(&mut app, 1200.0, &[20.0]);
        assert!(
            app.pull_views()
                .iter()
                .all(|v| v.curve == Err(NoPower::NoRatio))
        );
        let pull = app.pull_views()[1].pull.clone();
        let gear = app.pulls.vehicles.items[0].gears[0].id.clone();
        app.change_pull_setup(0, false, |s| {
            s.gears.push(GearPick {
                record: pull.first.midpoint(pull.last),
                gear,
            });
        });
        let views = app.pull_views();
        assert!(views[1].curve.is_ok());
        assert_eq!(views[1].gear.as_deref(), Some("1"));
        assert_eq!(views[0].curve, Err(NoPower::NoRatio));

        // Another gear that gets the name of the deleted one is not the picked gear
        app.change_vehicles(|cars| {
            cars[0].gears.clear();
            cars[0].add_gear(40.0);
        });
        assert_eq!(app.pull_views()[1].curve, Err(NoPower::NoRatio));
    }

    #[test]
    fn the_cars_own_ratio_is_used_when_it_is_near() {
        let mut app = app_with(&[RUSEFI]);
        app.find_all_pulls();
        let measured = app.pull_views()[0].kmh_per_1000.unwrap();
        with_car(&mut app, 900.0, &[measured * 0.5, measured * 1.05]);
        let view = app.pull_views()[0].clone();
        assert_eq!(view.gear.as_deref(), Some("2"));
        assert!((view.kmh_per_1000.unwrap() / measured - 1.05).abs() < 1e-9);
    }

    #[test]
    fn choices_are_saved_by_content_and_come_back() {
        let dir = std::env::temp_dir().join(format!("ultralog_pulls_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = app_with(&[RUSEFI]);
        app.pulls.dir = Some(dir.clone());
        app.find_all_pulls();
        app.change_pull_setup(0, true, |s| s.full_throttle = Some(70.0));
        let mut again = app_with(&[RUSEFI]);
        again.pulls.dir = Some(dir.clone());
        again.find_all_pulls();
        assert_eq!(again.pull_setup(0).full_throttle, Some(70.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renamed_car_keeps_its_logs_and_a_deleted_one_is_not_replaced() {
        let mut app = app_with(&[RUSEFI]);
        with_car(&mut app, 900.0, &[]);
        app.change_vehicles(|cars| cars[0].name = "Cooper".into());
        assert!(app.pull_views()[0].curve.is_ok());
        assert_eq!(app.car_name(0).as_deref(), Some("Cooper"));
        app.change_vehicles(|cars| {
            cars.clear();
            let mut other = Vehicle::new("Cooper".into());
            other.mass_kg = 2000.0;
            cars.push(other);
        });
        assert_eq!(app.pull_views()[0].curve, Err(NoPower::NoMass));
    }

    #[test]
    fn a_drag_is_written_once_when_the_button_is_up() {
        let dir = std::env::temp_dir().join(format!("ultralog_drag_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // The same log twice: both copies have the same choices
        let mut app = app_with(&[RUSEFI, RUSEFI]);
        app.pulls.dir = Some(dir.clone());
        app.find_all_pulls();
        app.settle_pull_changes(true);
        for level in [60.0, 65.0, 70.0] {
            app.change_pull_setup(0, true, |s| s.full_throttle = Some(level));
        }
        assert_eq!(app.pull_setup(0).full_throttle, Some(70.0));
        assert!(std::fs::read_dir(&dir).map_or(0, |d| d.count()) == 0);
        app.settle_pull_changes(false);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(app.pull_setup(1).full_throttle, Some(70.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_a_log_drops_its_pulls_and_ticks() {
        let mut app = app_with(&[RUSEFI, BOOST_RUN]);
        app.pull_views();
        let first = app.files[0].load_id;
        let second = app.files[1].load_id;
        assert!(app.pulls.tick(second, 2, true));
        app.remove_file(0);
        assert!(!app.pulls.logs.contains_key(&first));
        assert_eq!(app.pulls.ticked.len(), 1);
        let views = app.pull_views();
        assert_eq!(views.iter().filter(|v| v.slot.is_some()).count(), 1);
        assert!(views.iter().all(|v| v.file_index == 0));
    }

    #[test]
    fn eight_pulls_are_the_limit() {
        let mut state = PullsState::default();
        for i in 0..MAX_TICKED {
            assert!(state.tick(1, i, true));
        }
        assert!(!state.tick(1, 99, true));
        // A freed colour is used again
        state.tick(1, 3, false);
        assert!(state.tick(1, 99, true));
        assert_eq!(state.ticked.last().unwrap().slot, 3);
    }

    #[test]
    fn exports_carry_the_car_and_the_curves() {
        let mut app = app_with(&[RUSEFI]);
        with_car(&mut app, 900.0, &[]);
        app.pulls.channel = Some("MAP".into());
        app.pulls.channel_picked = true;
        // The view ticks the default pull when it first draws the log
        app.settle_new_pulls();
        let views = app.pull_views();
        let sheet = app.pulls_sheet().unwrap();
        assert!(
            sheet.meta.iter().any(|m| m.contains("900 kg")),
            "{:?}",
            sheet.meta
        );
        let Body::Chart(chart) = &sheet.body else {
            panic!("not a chart");
        };
        assert!(chart.axes.as_ref().unwrap().y_ticks.len() >= 3);
        for p in chart.series[0].extra.iter().flat_map(|l| &l.points) {
            assert!((0.0..=1.0).contains(&p[1]), "{p:?}");
        }
        assert!(sheet.meta.len() <= 3);
        let csv = app.pulls_csv().unwrap();
        let mut lines = csv.lines();
        let header = lines.next().unwrap();
        assert!(header.contains("estimated wheel power (hp)"), "{header}");
        let first: f64 = lines
            .next()
            .unwrap()
            .split(',')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(first % 50.0, 0.0);
        assert!(views[0].curve.is_ok());
        if let Ok(dir) = std::env::var("EXPORT_SHEET_DUMP") {
            use crate::ui::export_sheet::{render_pdf, render_png};
            use crate::ui::theme::ExportTheme;
            let png = render_png(&sheet, ExportTheme::Paper);
            png.save(format!("{dir}/pulls.png")).unwrap();
            std::fs::write(
                format!("{dir}/pulls.pdf"),
                render_pdf(&sheet, ExportTheme::Graphite),
            )
            .unwrap();
        }
    }

    #[test]
    fn mark_all_adds_each_pull_once() {
        let mut app = app_with(&[BOOST_RUN]);
        app.find_all_pulls();
        app.mark_pulls(0, None);
        app.mark_pulls(0, None);
        assert_eq!(app.markers(0).len(), 4);
        app.show_pull_in_log(0, 1);
        assert!(app.active_tool == ActiveTool::LogViewer);
        assert!(app.stats_range().is_some());
        // An empty chart gets the RPM and the channel the pull was seen with (boost, else
        // lambda), and the cursor goes to the pull
        assert_eq!(app.get_selected_channels().len(), 2);
        let start = app.pulls.logs[&app.files[0].load_id].found.pulls[1].first;
        assert_eq!(app.get_cursor_record(), Some(start));
    }

    /// D16: the hint for a short pull does not say "choose less smoothing" at Less.
    #[test]
    fn a_short_pull_hint_fits_the_smoothing() {
        let at = |s| no_power(NoPower::TooShort, RatioCause::NotSteady, s, "en");
        assert!(at(Smoothing::Normal).contains("less smoothing"));
        assert!(at(Smoothing::More).contains("less smoothing"));
        let least = at(Smoothing::Less);
        assert!(!least.contains("Choose less smoothing"), "{least}");
        assert_ne!(least, at(Smoothing::Normal));
        // Without a file the panel does not talk about tables
        assert!(!t!("pulls.load_file_hint", locale = "en").contains("table"));
    }

    #[test]
    fn mcp_lists_pulls_and_says_why_there_is_no_power() {
        let mut app = app_with(&[RUSEFI]);
        let info = app.pulls_info(0);
        assert_eq!(info.pulls.len(), 1);
        assert!(info.pulls[0].no_power.is_some());
        assert!(app.pull_curve_info(0, 1).is_err());
        assert!(
            app.pull_curve_info(0, 2)
                .unwrap_err()
                .contains("find_pulls")
        );
        with_car(&mut app, 900.0, &[]);
        let curve = app.pull_curve_info(0, 1).unwrap();
        assert_eq!(curve.rpm.len(), curve.wheel_power.len());
        assert!(curve.notes.iter().any(|n| n.contains("900 kg")));
    }

    /// A scan from MCP ticks nothing; the view ticks its default pull when it first draws the
    /// log (P5).
    #[test]
    fn mcp_scan_ticks_nothing_and_the_view_still_ticks_later() {
        let mut app = app_with(&[RUSEFI]);
        let info = app.pulls_info(0);
        assert_eq!(info.pulls.len(), 1);
        assert!(app.pulls.ticked.is_empty());
        app.settle_new_pulls();
        assert_eq!(app.pulls.ticked.len(), 1);
        // Only once: unticking stays unticked
        let id = app.files[0].load_id;
        app.pulls.tick(id, 0, false);
        app.settle_new_pulls();
        assert!(app.pulls.ticked.is_empty());
    }

    /// MCP power is in W and torque in N·m whatever the display unit is (Q6), with ids (Q5).
    #[test]
    fn mcp_pulls_are_si_with_display_units_beside() {
        let mut app = app_with(&[RUSEFI]);
        app.power_unit = crate::units::PowerUnit::Hp;
        let info = app.pulls_info(0);
        assert_eq!(info.pulls[0].no_power_id.as_deref(), Some("no_car"));
        with_car(&mut app, 900.0, &[]);
        let info = app.pulls_info(0);
        let peak = info.pulls[0].peak_power.as_ref().expect("a peak");
        assert_eq!(
            (peak.unit.as_str(), peak.display_unit.as_str()),
            ("W", "hp")
        );
        assert!((peak.display_value - peak.value / 745.699_872).abs() < 1e-9);
        let curve = app.pull_curve_info(0, 1).unwrap();
        assert_eq!(curve.power_unit, "W");
        assert_eq!(curve.torque_unit, "N\u{00B7}m");
        assert!((curve.display_power_per_watt - 1.0 / 745.699_872).abs() < 1e-12);
    }

    /// H1: "Gear needed" was three causes. A log with no speed channel says that.
    #[test]
    fn a_missing_ratio_names_its_cause() {
        let mut app = app_with(&[BOOST_RUN]);
        with_car(&mut app, 1200.0, &[]);
        let views = app.pull_views();
        assert!(!views.is_empty());
        assert!(views.iter().all(|v| v.curve == Err(NoPower::NoRatio)));
        assert!(views.iter().all(|v| v.cause == RatioCause::NoSpeed));
        let text = |cause| no_power(NoPower::NoRatio, cause, Smoothing::Normal, "en");
        let all = [
            text(RatioCause::NoSpeed),
            text(RatioCause::NoUnit),
            text(RatioCause::NotSteady),
        ];
        assert!(all[0] != all[1] && all[1] != all[2] && all[0] != all[2]);
        assert!(all.iter().all(|t| !t.starts_with("pulls.")));
        // MCP keeps its one id
        assert_eq!(no_power_id(NoPower::NoRatio), "no_ratio");
    }

    /// A2: with no car there is still something to look at: boost or lambda over RPM. The
    /// user's own pick, also "none", wins.
    #[test]
    fn without_a_pick_the_lower_plot_shows_boost_or_lambda() {
        let mut app = app_with(&["exampleLogs/mhd/mhd-n55-pull.csv"]);
        app.settle_new_pulls();
        let name = app.pull_channel_name(0).expect("boost or lambda");
        let views = app.pull_views();
        let ticked: Vec<_> = views.iter().filter(|v| v.slot.is_some()).collect();
        assert!(!ticked.is_empty());
        assert!(ticked.iter().all(|v| v.curve.is_err()), "no car, no power");
        assert!(ticked.iter().any(|v| !v.channel.is_empty()), "{name}");

        app.pulls.channel = None;
        app.pulls.channel_picked = true;
        assert_eq!(app.pull_channel_name(0), None);
        assert!(app.pull_views().iter().all(|v| v.channel.is_empty()));
    }

    /// The lower plot has one axis: boost of one log and lambda of another never share it.
    #[test]
    fn the_default_channel_is_one_kind_for_all_ticked_logs() {
        let log = "exampleLogs/mhd/mhd-n55-pull.csv";
        let mut app = app_with(&[log, log]);
        app.settle_new_pulls();
        app.find_all_pulls();
        let ids: Vec<u64> = app.files.iter().map(|f| f.load_id).collect();
        // The first log's default is boost, the second's is lambda
        app.pulls.logs.get_mut(&ids[0]).unwrap().auto_boost = true;
        let second = app.pulls.logs.get_mut(&ids[1]).unwrap();
        second.auto_boost = false;
        let lambda = second.auto_channel.clone();
        assert!(lambda.is_some());
        app.pulls.ticked.clear();
        assert_eq!(
            app.pull_channel_name(1),
            lambda,
            "alone, it shows its lambda"
        );
        app.pulls.ticked = ids
            .iter()
            .enumerate()
            .map(|(slot, &load_id)| Ticked {
                load_id,
                pull: 0,
                slot,
            })
            .collect();
        assert!(app.pull_channel_name(0).is_some());
        assert_eq!(app.pull_channel_name(1), None);
        // With only the lambda log ticked, its lambda is the plot
        app.pulls.ticked.remove(0);
        assert_eq!(app.pull_channel_name(1), lambda);
    }

    /// A2, H7: the card's *Create car* makes a car with the typed weight for this log only;
    /// the next log is offered that car and does not get it by itself.
    #[test]
    fn a_car_made_for_one_log_is_offered_to_the_next_and_not_applied() {
        let mut app = app_with(&[RUSEFI, BOOST_RUN]);
        app.find_all_pulls();
        app.create_pull_car(0, 1100.0);
        let car = app.pulls.vehicles.items[0].clone();
        assert_eq!(car.mass_kg, 1100.0);
        assert_eq!(app.pull_setup(0).vehicle.as_deref(), Some(car.id.as_str()));
        assert_eq!(app.pull_setup(1).vehicle, None);
        assert_eq!(app.pulls.last_car.as_deref(), Some(car.id.as_str()));
        // *Use this car for all open logs*
        for i in 0..app.files.len() {
            app.choose_pull_car(i, Some(car.id.clone()));
        }
        assert_eq!(app.pull_setup(1).vehicle.as_deref(), Some(car.id.as_str()));
        // Choosing "no car" keeps the offer
        app.choose_pull_car(1, None);
        assert_eq!(app.pulls.last_car.as_deref(), Some(car.id.as_str()));
    }

    #[test]
    fn no_pull_found_says_what_the_scan_saw() {
        let found = Found {
            threshold: Some(90.0),
            top_throttle: Some(100.0),
            longest_rejected: Some((0.9, 350.0)),
            ..Found::default()
        };
        let text = none_found_text(&found);
        for part in ["100", "0.9", "350", "1.5", "800"] {
            assert!(text.contains(part), "{text}");
        }
        assert_eq!(
            none_found_text(&Found::default()),
            t!("pulls.none_found").to_string()
        );
    }

    /// A2: the setup card draws for each state: no car, a car with no weight, no gear.
    #[test]
    fn the_setup_card_draws_in_each_state() {
        let ctx = egui::Context::default();
        let frames = |app: &mut UltraLogApp| {
            app.sync_theme(&ctx);
            app.sync_fonts(&ctx);
            for _ in 0..2 {
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    app.render_pulls_view(ui);
                    app.render_pulls_properties(ui);
                });
                out.textures_delta.clear();
            }
        };
        let mut app = app_with(&[BOOST_RUN, HALTECH]);
        app.set_active_tool(ActiveTool::Pulls);
        frames(&mut app);
        assert!(app.pulls.vehicles.items.is_empty(), "drawing makes no car");
        app.create_pull_car(0, 0.0);
        frames(&mut app);
        app.change_vehicles(|cars| cars[0].mass_kg = 1000.0);
        frames(&mut app);
        assert_eq!(app.pulls.vehicles.items[0].mass_kg, 1000.0);
        assert!(app.pulls.vehicles.items[0].gears.is_empty());
    }

    #[test]
    fn the_view_and_the_panel_draw() {
        let mut app = app_with(&[RUSEFI, BOOST_RUN]);
        with_car(&mut app, 900.0, &[20.0]);
        app.set_active_tool(ActiveTool::Pulls);
        app.change_vehicles(|cars| cars[0].loss_pct = 15.0);
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        for _ in 0..3 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                app.render_pulls_view(ui);
                app.render_pulls_properties(ui);
            });
            out.textures_delta.clear();
        }
        // Drawing changes nothing that is saved
        assert_eq!(app.pulls.vehicles.items[0].mass_kg, 900.0);
        assert_eq!(app.pulls.vehicles.items[0].gears.len(), 1);
    }

    #[test]
    fn helpers() {
        assert_eq!(thousands(6049.6), "6,050");
        assert_eq!(thousands(999.0), "999");
        assert_eq!(value_at(&[[0.0, 1.0], [2.0, 3.0]], 1.0), Some(2.0));
        assert_eq!(value_at(&[[0.0, 1.0], [2.0, 3.0]], 2.1), None);
        assert!((to_kpa(14.7).unwrap() - 101.35).abs() < 0.01);
        assert!((to_kpa(1013.0).unwrap() - 101.3).abs() < 0.01);
        assert_eq!(to_kpa(0.0), None);
        let p = |edge| CurvePoint {
            rpm: 0.0,
            watts: 0.0,
            edge,
        };
        let curve = [p(true), p(true), p(false), p(false), p(true)];
        assert_eq!(
            parts(&curve),
            vec![(0..3, true), (2..4, false), (3..5, true)]
        );
    }
    /// F8: the armed *Delete* of a car names the open logs that use it.
    #[test]
    fn the_armed_car_delete_names_the_logs_that_use_it() {
        let mut app = app_with(&[RUSEFI]);
        with_car(&mut app, 700.0, &[3.6, 2.2]);
        let id = app.pulls.vehicles.items[0].id.clone();
        let text = app.delete_car_confirm_text(&id);
        assert!(text.contains(&app.files[0].name), "{text}");

        // A car no open log uses gets the plain second label
        let mut spare = Vehicle::new("Spare".into());
        spare.mass_kg = 800.0;
        let spare_id = spare.id.clone();
        app.change_vehicles(|cars| cars.push(spare));
        assert_eq!(
            app.delete_car_confirm_text(&spare_id),
            t!("layouts.confirm_delete")
        );
    }
}

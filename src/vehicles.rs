//! Cars for the Pulls tool, and what was chosen for each log.
//!
//! Cars are global, in `vehicles.json`. The choices of a log are in
//! `{config_dir}/pulls/<content id>.json`, found by the log's content like its markers. They are
//! not in the marker file, because that is also what users export and share. Design:
//! `docs/plans/2026-12-15-pull-finder-virtual-dyno.md` (D6, D7).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::analysis::pulls::{RPM_TO_RAD, Weather};
use crate::analysis::tables::channel_map::ChannelRole;
use crate::json_library::{JsonLibrary, LibraryItem};

/// One gear: road speed in km/h per 1000 RPM.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gear {
    /// What a pick refers to: names can be changed and used again.
    #[serde(default = "new_id")]
    pub id: String,
    pub name: String,
    pub kmh_per_1000: f64,
}

impl Gear {
    /// Metres per radian of engine turn.
    pub fn ratio(&self) -> f64 {
        self.kmh_per_1000 / KMH_PER_1000
    }
}

/// km/h per 1000 RPM in one metre per radian.
pub const KMH_PER_1000: f64 = 1000.0 * RPM_TO_RAD * 3.6;

/// km/h per 1000 RPM from the gearbox: overall ratio and tyre circumference in mm.
pub fn kmh_per_1000_from_gearing(gear: f64, final_drive: f64, circumference_mm: f64) -> f64 {
    1000.0 * 60.0 / (gear * final_drive) * circumference_mm / 1e6
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Vehicle {
    /// What a log refers to, so a renamed car keeps its logs and a deleted one is not replaced
    /// by a later car of the same name.
    #[serde(default = "new_id")]
    pub id: String,
    pub name: String,
    /// With driver and fuel. 0 until the user types it, and then there is no power.
    #[serde(default)]
    pub mass_kg: f64,
    /// Drag coefficient × frontal area. 0 leaves out air drag.
    #[serde(default)]
    pub cda_m2: f64,
    #[serde(default = "default_crr")]
    pub crr: f64,
    /// Engine, flywheel and clutch inertia in kg·m².
    #[serde(default = "default_inertia")]
    pub inertia: f64,
    /// Drivetrain loss in %. 0 gives no crank figure: no log can tell the loss.
    #[serde(default)]
    pub loss_pct: f64,
    #[serde(default)]
    pub gears: Vec<Gear>,
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn default_crr() -> f64 {
    0.015
}

fn default_inertia() -> f64 {
    0.10
}

impl Vehicle {
    pub fn new(name: String) -> Self {
        Self {
            id: new_id(),
            name,
            mass_kg: 0.0,
            cda_m2: 0.0,
            crr: default_crr(),
            inertia: default_inertia(),
            loss_pct: 0.0,
            gears: Vec::new(),
        }
    }

    /// Add a gear under the lowest number not in use.
    pub fn add_gear(&mut self, kmh_per_1000: f64) {
        let name = (1..)
            .map(|n: usize| n.to_string())
            .find(|n| self.gears.iter().all(|g| g.name != *n))
            .unwrap_or_default();
        self.gears.push(Gear {
            id: new_id(),
            name,
            kmh_per_1000,
        });
    }
}

impl LibraryItem for Vehicle {
    const FILE_NAME: &'static str = "vehicles.json";
    const LIST_KEY: &'static str = "vehicles";
    const CURRENT_VERSION: u32 = 1;
    const WHAT: &'static str = "cars";

    fn name(&self) -> &str {
        &self.name
    }
}

pub type VehicleLibrary = JsonLibrary<Vehicle>;

/// True when the cars file at `path` has a car or a gear without an `id` (a file written by
/// hand): [`new_id`] fills those in on every read.
pub fn ids_missing(path: &std::path::Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{FEFF}'))
    else {
        return false;
    };
    let no_id = |v: &serde_json::Value| v.get("id").is_none();
    value
        .get(<Vehicle as LibraryItem>::LIST_KEY)
        .and_then(|v| v.as_array())
        .is_some_and(|cars| {
            cars.iter().any(|car| {
                no_id(car)
                    || car
                        .get("gears")
                        .and_then(|g| g.as_array())
                        .is_some_and(|g| g.iter().any(no_id))
            })
        })
}

/// A gear picked by hand for one pull. The pull is the one that holds `record`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GearPick {
    pub record: usize,
    /// [`Gear::id`]
    pub gear: String,
}

/// What the user chose for one log.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PullSetup {
    pub name: String,
    /// [`Vehicle::id`]
    pub vehicle: Option<String>,
    /// Channels picked by hand; an empty name means none.
    pub channels: BTreeMap<ChannelRole, String>,
    /// Metres per second in one unit of a speed channel that states no unit.
    pub speed_unit_mps: Option<f64>,
    /// What counts as full throttle, in the throttle channel's unit.
    pub full_throttle: Option<f64>,
    pub gears: Vec<GearPick>,
    /// Outside air, when the user typed it.
    pub weather: Option<Weather>,
    /// Correct to SAE J1349.
    pub sae: bool,
}

impl LibraryItem for PullSetup {
    const FILE_NAME: &'static str = "pulls.json";
    const LIST_KEY: &'static str = "setup";
    const CURRENT_VERSION: u32 = 1;
    const WHAT: &'static str = "pull settings";

    fn name(&self) -> &str {
        &self.name
    }
}

pub type PullSetupFile = JsonLibrary<PullSetup>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gearing_gives_the_usual_mini_figures() {
        // 3.44 final drive, 165/70R10 (1,400 mm round), direct top gear
        let top = kmh_per_1000_from_gearing(1.0, 3.44, 1400.0);
        assert!((top - 24.42).abs() < 0.01, "{top}");
        let g = Gear {
            id: new_id(),
            name: "4".into(),
            kmh_per_1000: 36.0,
        };
        // 36 km/h is 10 m/s at 1000 RPM = 104.72 rad/s
        assert!((g.ratio() - 10.0 / 104.719_755).abs() < 1e-9);
    }

    #[test]
    fn a_new_gear_takes_the_free_number() {
        let mut v = Vehicle::new("Mini".into());
        v.add_gear(7.0);
        v.add_gear(11.0);
        v.gears.remove(0);
        v.add_gear(8.0);
        let names: Vec<&str> = v.gears.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["2", "1"]);
        assert_ne!(v.gears[0].id, v.gears[1].id);
    }

    #[test]
    fn a_car_with_only_a_name_loads_with_the_defaults() {
        let lib = VehicleLibrary::parse(r#"{"version":1,"vehicles":[{"name":"A"}]}"#).unwrap();
        let expected = Vehicle {
            id: lib.items[0].id.clone(),
            ..Vehicle::new("A".into())
        };
        assert_eq!(lib.items, vec![expected]);
    }
}

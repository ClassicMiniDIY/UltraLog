//! MCP setup tools that are glue over GUI functions (P3 of
//! `docs/plans/2026-12-17-mcp-parity.md`): markers and health picks. The cars, pull settings and
//! lap setup live beside their GUI code in `ui::pulls`, `ui::laps` and `ui::lap_overlay`.

use std::collections::BTreeMap;

use crate::analysis::health::ROLES;
use crate::app::UltraLogApp;

use super::commands::*;
use super::tables::role_id;

impl UltraLogApp {
    pub(crate) fn edit_marker_info(
        &mut self,
        file_id: &str,
        marker_id: &str,
        text: &str,
    ) -> Result<Vec<MarkerInfo>, String> {
        let file = self.file_index(file_id)?;
        if !self.markers(file).iter().any(|m| m.id == marker_id) {
            return Err(format!("No marker with ID {marker_id}. Call list_markers"));
        }
        if self.marker_note_open(marker_id) {
            return Err(
                "The user is typing this marker's note in UltraLog. Try again when it is closed"
                    .to_string(),
            );
        }
        let text = crate::markers::clean_text(text);
        self.change_markers(file, |items, _| {
            if let Some(m) = items.iter_mut().find(|m| m.id == marker_id) {
                m.text = text;
            }
        });
        Ok(self.marker_infos(file))
    }

    pub(crate) fn mark_places_info(
        &mut self,
        file_id: &str,
        formula: &str,
        text: Option<&str>,
        start_time: Option<f64>,
        end_time: Option<f64>,
    ) -> Result<PlacesMarkedInfo, String> {
        let found =
            self.find_places_info(file_id, formula, start_time, end_time, Some(usize::MAX))?;
        let file = self.file_index(file_id)?;
        let places: Vec<crate::find::Place> = found
            .places
            .items
            .iter()
            .map(|p| crate::find::Place {
                first: p.first_record,
                last: p.last_record,
            })
            .collect();
        let mut info = self.mark_places(file, &places, text.unwrap_or(formula));
        // Places past the find cap were not offered, so they are over the limit too
        info.over_limit += found.places.total - places.len();
        info.places = found.places.total;
        Ok(info)
    }

    pub(crate) fn set_health_picks_info(
        &mut self,
        file_id: &str,
        channels: &BTreeMap<String, String>,
    ) -> Result<HealthInfo, String> {
        let file = self.file_index(file_id)?;
        let names: Vec<String> = self.files[file]
            .log
            .channels
            .iter()
            .map(|c| c.name())
            .collect();
        let mut picks = Vec::new();
        for (role, name) in channels {
            let r = ROLES
                .into_iter()
                .find(|r| role_id(*r) == *role)
                .ok_or_else(|| {
                    let ids: Vec<String> = ROLES.into_iter().map(role_id).collect();
                    format!("Unknown role {role}. Roles: {ids:?}")
                })?;
            // An empty name means none; "auto" gives the role back to UltraLog's own pick
            let name = if name.trim().eq_ignore_ascii_case("auto") {
                None
            } else if name.trim().is_empty() {
                Some(String::new())
            } else {
                Some(
                    names
                        .iter()
                        .find(|n| n.eq_ignore_ascii_case(name.trim()))
                        .cloned()
                        .ok_or_else(|| format!("The log has no channel {name}"))?,
                )
            };
            picks.push((r, name));
        }
        self.change_health_setup(file, |s| {
            for (role, name) in picks {
                match name {
                    Some(n) => s.channels.insert(role, n),
                    None => s.channels.remove(&role),
                };
            }
        });
        self.health_info(file, None)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::state::{LoadResult, Tab};
    use crate::ui::laps::tests::app_with_circuit;

    const BOOST_RUN: &str = "exampleLogs/emerald/EM Log MG ZS Turbo boost run.lg1";
    const HALTECH: &str = "exampleLogs/haltech/2025-07-18_0215pm_Log1118.csv";

    fn app_with(path: &str) -> UltraLogApp {
        let mut app = UltraLogApp::default();
        let LoadResult::Success(file) = UltraLogApp::load_file_sync(PathBuf::from(path)) else {
            panic!("{path} does not load");
        };
        app.tabs.push(Tab::new(0, file.name.clone()));
        app.files.push(*file);
        app.active_tab = Some(0);
        app
    }

    fn car(name: &str) -> SaveVehicleParams {
        SaveVehicleParams {
            id: None,
            name: name.to_string(),
            mass_kg: Some(1300.0),
            cda_m2: Some(0.65),
            crr: None,
            inertia: None,
            loss_pct: None,
            gears: Some(vec![
                GearParam {
                    name: Some("3".into()),
                    kmh_per_1000: Some(33.0),
                    gear_ratio: None,
                    final_drive: None,
                    tyre_circumference_mm: None,
                },
                GearParam {
                    name: None,
                    kmh_per_1000: None,
                    gear_ratio: Some(1.0),
                    final_drive: Some(3.9),
                    tyre_circumference_mm: Some(1900.0),
                },
            ]),
            replace: false,
        }
    }

    #[test]
    fn cars_are_added_changed_and_deleted_with_their_checks() {
        let mut app = UltraLogApp::default();
        let saved = app.save_vehicle_info(&car("ZS")).unwrap();
        assert_eq!(saved.gears.len(), 2);
        assert_eq!(saved.gears[0].name, "3");
        let from_gearing = crate::vehicles::kmh_per_1000_from_gearing(1.0, 3.9, 1900.0);
        assert!((saved.gears[1].kmh_per_1000 - from_gearing).abs() < 1e-9);
        assert!((saved.crr - 0.015).abs() < 1e-12);

        // A name in use needs replace; the gear named 3 keeps its id
        assert!(app.save_vehicle_info(&car("ZS")).is_err());
        let mut again = car("ZS");
        again.replace = true;
        again.gears.as_mut().unwrap()[0].kmh_per_1000 = Some(34.0);
        let changed = app.save_vehicle_info(&again).unwrap();
        assert_eq!(changed.id, saved.id);
        assert_eq!(changed.gears[0].id, saved.gears[0].id);
        assert_eq!(changed.gears[0].kmh_per_1000, 34.0);
        assert_eq!(app.vehicles_info().len(), 1);

        let mut bad = car("Heavy");
        bad.mass_kg = Some(70_000.0);
        assert!(app.save_vehicle_info(&bad).is_err());
        let mut half = car("Half");
        half.gears.as_mut().unwrap()[1].final_drive = None;
        assert!(app.save_vehicle_info(&half).is_err());
        assert_eq!(app.vehicles_info().len(), 1);

        let mut twice = car("Twice");
        twice.gears.as_mut().unwrap()[1].name = Some("3".into());
        assert!(
            app.save_vehicle_info(&twice)
                .unwrap_err()
                .contains("named 3")
        );

        // Listing the logs that name the car writes nothing, whatever is in the folder
        let dir = std::env::temp_dir().join(format!("ultralog-pulls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.json"), "not json").unwrap();
        std::fs::write(dir.join("a.json.bak"), "not json").unwrap();
        app.pulls.dir = Some(dir.clone());
        let before = std::fs::read_dir(&dir).unwrap().count();
        assert!(app.delete_vehicle_info("ZS", false).is_err());
        let deleted = app.delete_vehicle_info(&saved.id, true).unwrap();
        assert_eq!(deleted.deleted, "ZS");
        assert!(app.vehicles_info().is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pull_setup_takes_a_car_a_gear_per_pull_and_refuses_bad_input() {
        let mut app = app_with(BOOST_RUN);
        let saved = app.save_vehicle_info(&car("ZS")).unwrap();
        let info = app
            .set_pull_setup_info(&PullSetupParams {
                file_id: "0".into(),
                vehicle: Some("ZS".into()),
                gears: Some(vec![PullGearParam {
                    pull: 1,
                    gear: "3".into(),
                }]),
                weather: Some(WeatherParam {
                    pressure_kpa: 100.0,
                    temperature_c: 20.0,
                    humidity_pct: 50.0,
                }),
                sae: Some(true),
                smoothing: Some("more".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(info.car.as_deref(), Some("ZS"));
        assert_eq!(info.pulls[0].gear.as_deref(), Some("3"));
        assert_eq!(info.pulls[0].kmh_per_1000_rpm, Some(33.0));
        let setup = app.pull_setup_of(0);
        assert_eq!(setup.vehicle.as_deref(), Some(saved.id.as_str()));
        assert!(setup.sae);

        for bad in [
            PullSetupParams {
                vehicle: Some("Nope".into()),
                ..Default::default()
            },
            PullSetupParams {
                speed_unit: Some("knots".into()),
                ..Default::default()
            },
            PullSetupParams {
                gears: Some(vec![PullGearParam {
                    pull: 99,
                    gear: "3".into(),
                }]),
                ..Default::default()
            },
            PullSetupParams {
                channels: Some([("rpm".to_string(), "Nope".to_string())].into()),
                ..Default::default()
            },
            PullSetupParams {
                full_throttle: Some(50.0),
                full_throttle_auto: true,
                ..Default::default()
            },
        ] {
            let p = PullSetupParams {
                file_id: "0".into(),
                ..bad
            };
            assert!(app.set_pull_setup_info(&p).is_err(), "{p:?}");
        }
        // Nothing changed by the refused calls
        assert_eq!(app.pull_setup_of(0), setup);

        let cleared = app
            .set_pull_setup_info(&PullSetupParams {
                file_id: "0".into(),
                clear_weather: true,
                ..Default::default()
            })
            .unwrap();
        assert!(cleared.pulls.len() >= 4);
        let setup = app.pull_setup_of(0);
        assert!(setup.weather.is_none() && !setup.sae);
    }

    #[test]
    fn lap_line_sectors_reference_delta_track_and_overlay() {
        let mut app = app_with_circuit(3, Some(2));
        let auto = app.laps_info(0);
        assert_eq!(auto.line, "auto");
        let t = app.files[0].log.get_times_as_f64()[400];
        let user = app
            .set_lap_line_info(&LapLineParams {
                file_id: "0".into(),
                time: Some(t),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(user.line, "user");
        // A point far from the track is refused, not moved to the track's nearest end
        let far = app.set_lap_line_info(&LapLineParams {
            file_id: "0".into(),
            lat: Some(10.0),
            lon: Some(10.0),
            ..Default::default()
        });
        assert!(far.unwrap_err().contains("from the track"));
        assert!(user.laps.iter().any(|l| l.kind == "full"));
        assert!(
            app.set_lap_line_info(&LapLineParams {
                file_id: "0".into(),
                time: Some(t),
                auto: true,
                ..Default::default()
            })
            .is_err()
        );

        let five = app
            .set_lap_sectors_info(&LapSectorsParams {
                file_id: "0".into(),
                sectors: Some(5),
                ..Default::default()
            })
            .unwrap();
        let full = five.laps.iter().find(|l| l.kind == "full").unwrap();
        assert_eq!(full.sectors_s.len(), 5);
        assert!(
            app.set_lap_sectors_info(&LapSectorsParams {
                file_id: "0".into(),
                sectors: Some(11),
                ..Default::default()
            })
            .is_err()
        );

        let number = full.number;
        app.set_reference_lap_info("0", Some(number), None).unwrap();
        assert!(app.set_reference_lap_info("0", Some(99), None).is_err());
        let shown = app.show_lap_delta_info("0", true).unwrap();
        assert!(!shown.laps.is_empty());
        assert!(app.lap_channels_shown(0));
        app.show_lap_delta_info("0", false).unwrap();
        assert!(!app.lap_channels_shown(0));

        let saved = app.save_track_info("0", "Stadium", false).unwrap();
        assert_eq!((saved.replaced, saved.splits), (false, 4));
        assert!(app.save_track_info("0", "Stadium", false).is_err());
        assert!(app.save_track_info("0", "Stadium", true).unwrap().replaced);

        let fulls: Vec<usize> = five
            .laps
            .iter()
            .filter(|l| l.kind == "full")
            .map(|l| l.number)
            .collect();
        assert!(fulls.len() >= 2);
        let overlay = app
            .lap_overlay_info(&LapOverlayParams {
                file_id: "0".into(),
                channel_name: "latitude".into(),
                lap: fulls[0],
                against: fulls[1],
                max_points: Some(100),
            })
            .unwrap();
        assert!(overlay.lap_values.values.len() <= 100);
        assert!(overlay.delta_s.values.iter().all(|v| v.is_finite()));
        assert!(overlay.lap_values.distance_m.iter().all(|d| d.is_finite()));
        assert!(
            app.laps.overlay.channel.is_none(),
            "the window is not touched"
        );
        super::super::commands::assert_response_fits("lap overlay", &overlay);
    }

    #[test]
    fn places_are_marked_once_and_markers_edited() {
        let mut app = app_with(HALTECH);
        let first = app
            .mark_places_info("0", "RPM > 3000", Some("high"), None, None)
            .unwrap();
        assert!(first.places > 0);
        assert_eq!(first.added, first.places.min(100));
        let again = app
            .mark_places_info("0", "RPM > 3000", Some("high"), None, None)
            .unwrap();
        assert_eq!((again.added, again.already_marked), (0, first.added));
        assert!(
            app.mark_places_info("0", "RPM >", None, None, None)
                .is_err()
        );

        let id = app.markers(0)[0].id.clone();
        let list = app.edit_marker_info("0", &id, "boost\nspike").unwrap();
        assert_eq!(
            list.iter().find(|m| m.id == id).unwrap().text,
            "boost spike"
        );
        assert!(app.edit_marker_info("0", "nope", "x").is_err());
        app.edit_marker(0, &id);
        assert!(app.edit_marker_info("0", &id, "x").is_err());
    }

    #[test]
    fn health_picks_and_limits() {
        let mut app = app_with(HALTECH);
        let before = app.health_info(0, None).unwrap();
        let strict = app
            .health_info(
                0,
                Some(&HealthLimitsParam {
                    coolant_c: Some(50.0),
                    battery_low_v: Some(14.9),
                    ..Default::default()
                }),
            )
            .unwrap();
        assert!(strict.findings.len() > before.findings.len());
        // The app keeps its own report and limits
        assert_eq!(
            app.health_info(0, None).unwrap().findings.len(),
            before.findings.len()
        );
        let bad = HealthLimitsParam {
            coolant_c: Some(500.0),
            ..Default::default()
        };
        assert!(app.health_info(0, Some(&bad)).is_err());

        let none: BTreeMap<String, String> = [("coolant_temp".to_string(), String::new())].into();
        let info = app.set_health_picks_info("0", &none).unwrap();
        assert!(info.could_not_run.iter().any(|c| c.check == "coolant"));
        let auto: BTreeMap<String, String> =
            [("coolant_temp".to_string(), "auto".to_string())].into();
        let info = app.set_health_picks_info("0", &auto).unwrap();
        assert!(!info.could_not_run.iter().any(|c| c.check == "coolant"));
        let bad: BTreeMap<String, String> = [("oil".to_string(), "RPM".to_string())].into();
        assert!(app.set_health_picks_info("0", &bad).is_err());
    }
}

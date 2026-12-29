//! Lap timing in the app: the start/finish line, splits and laps of each log, the lap channels,
//! saved tracks and the Laps window. The pure core is `crate::lap_timing`. Design:
//! `docs/plans/2026-12-16-lap-delta-and-sectors.md` (D5, D7-D10).
//!
//! - State is per log, keyed by `load_id` (D9), never by file index or tab.
//! - The lap channels are computed channels with `ComputedSource::Lap`. They are re-made in place
//!   (same index) and every channel-indexed cache is cleared then (D5); remove + add would drop
//!   them from their plots.
//! - Saved tracks (`tracks.json`) are offered when a log's path fits one, never applied silently.

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui;
use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::app::UltraLogApp;
use crate::computed::{ComputedChannel, ComputedChannelTemplate, ComputedSource, LapChannel};
use crate::ipc::commands::{LapRow, LapsInfo};
use crate::json_library::{JsonLibrary, LibraryItem};
use crate::lap_timing::{self, Gate, Lap, LapKind, LapTable, RefPath, Track};
use crate::ui::components::{self, Kind, Status, icon};

/// A track saved by the user: its line, splits and path (D10).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedTrack {
    pub name: String,
    pub line: Gate,
    #[serde(default)]
    pub splits: Vec<Gate>,
    /// The reference lap's path, one point per 10 m, (latitude, longitude)
    #[serde(default)]
    pub path: Vec<(f64, f64)>,
}

impl LibraryItem for SavedTrack {
    const FILE_NAME: &'static str = "tracks.json";
    const LIST_KEY: &'static str = "tracks";
    const CURRENT_VERSION: u32 = 1;
    const WHAT: &'static str = "tracks";

    fn name(&self) -> &str {
        &self.name
    }
}

pub type TrackLibrary = JsonLibrary<SavedTrack>;

/// The lap the delta is measured against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reference {
    /// The best lap of the log
    #[default]
    Best,
    /// A full lap of the log, by number
    Lap(usize),
    /// A full lap of another log (log B of a compare tab), by its `load_id` and lap number
    Other { load_id: u64, number: usize },
}

/// The laps of one log.
#[derive(Clone, Debug, Default)]
pub struct LogLaps {
    /// `None`: no GPS, or fewer than two fixes
    pub track: Option<Arc<Track>>,
    pub gate: Option<Gate>,
    /// The line was placed by UltraLog, not by the user or a saved track
    pub gate_auto: bool,
    pub splits: Vec<Gate>,
    /// Sectors asked for (1 to 10)
    pub sectors: usize,
    pub table: LapTable,
    pub reference: Reference,
    /// The saved track in use
    pub saved_track: Option<String>,
    /// The saved track this log's line and splits came from, after one of them was moved:
    /// shown as "modified" until *Save track* or the track is used again (H8).
    pub modified_track: Option<String>,
    /// A saved track that fits this log, not applied yet
    pub offer: Option<String>,
    /// Laps the logger itself counted, when the log has a lap number channel
    pub logger_laps: Option<usize>,
    /// Name typed for *Save track* on this log. Per log: one shared field put the last typed
    /// name on a log from another circuit, where one click replaced that track (D10).
    pub save_name: String,
    /// A split was placed by hand or came from a saved track. A new sector count places the
    /// splits evenly again, so the Laps window asks first (F6).
    pub splits_moved: bool,
    /// The sector count the user asked for while `splits_moved`, waiting for the answer.
    pub pending_sectors: Option<usize>,
}

/// Lap timing state of the app.
#[derive(Debug, Default)]
pub struct LapsState {
    pub logs: HashMap<u64, LogLaps>,
    pub tracks: TrackLibrary,
    /// The Laps window is open
    pub open: bool,
    /// Latitude and longitude channels the user chose for a log whose channel names UltraLog
    /// does not know (D-6), by `load_id`. Log-channel indices. Session only.
    pub gps_picks: HashMap<u64, (usize, usize)>,
    /// The pickers of the Laps window before both are chosen, by `load_id`
    gps_draft: HashMap<u64, (Option<usize>, Option<usize>)>,
    /// Whether a log has GPS channels by name, by `load_id`: the file card asks every frame
    has_gps: HashMap<u64, bool>,
    /// The saved track being renamed in the Laps window: (its name, the text typed)
    pub rename: Option<(String, String)>,
    /// The lap overlay window
    pub overlay: super::lap_overlay::OverlayState,
    /// The compared logs' laps for the reference list, made once per change of their inputs
    others_cache: Option<(OthersKey, Vec<OtherLogLaps>)>,
}

/// What the compared logs' laps were worked out from.
#[derive(Clone, Debug, PartialEq)]
struct OthersKey {
    load_id: u64,
    gate: Gate,
    splits: Vec<Gate>,
    /// Each compared log's load_id and letter
    others: Vec<(u64, crate::state::LogRole)>,
}

/// The full laps of one compared log on log A's line.
#[derive(Clone, Debug)]
pub(crate) struct OtherLogLaps {
    pub load_id: u64,
    pub role: crate::state::LogRole,
    /// Lap numbers and times
    pub laps: Vec<(usize, f64)>,
}

pub const MAX_SECTORS: usize = 10;
/// How far from the driven track an MCP lat/lon for a line or split may be.
const MAX_POINT_OFF_TRACK_M: f64 = 50.0;

/// Why a track was not saved.
#[derive(Debug)]
pub(crate) enum SaveTrackError {
    NoName,
    /// A track has this name and `replace` was not given
    Exists,
    NoLine,
    NoLap,
    Save(String),
}
const DEFAULT_SECTORS: usize = 3;

impl LapsState {
    /// With the saved tracks.
    pub fn load() -> Self {
        Self {
            tracks: TrackLibrary::load(),
            ..Self::default()
        }
    }

    /// Drop a log's laps (file closed, or its time axis changed).
    pub fn forget(&mut self, load_id: u64) {
        self.logs.remove(&load_id);
        // The compared logs' laps may include this log's
        self.others_cache = None;
    }

    /// Drop everything kept for a closed log.
    pub fn forget_file(&mut self, load_id: u64) {
        self.forget(load_id);
        self.gps_picks.remove(&load_id);
        self.gps_draft.remove(&load_id);
        self.has_gps.remove(&load_id);
    }
}

/// What the file card says about a log's laps (D-6).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LapsLine {
    /// The log has GPS channels and its laps were not needed yet: nothing is worked out for
    /// the card alone
    NotWorkedOut,
    /// Worked out: full laps, the best lap's time, the saved track in use, and a saved
    /// track that fits and is not applied
    Laps {
        count: usize,
        best_s: Option<f64>,
        track: Option<String>,
        fits: Option<String>,
    },
}

impl LapsLine {
    pub(crate) fn text(&self) -> String {
        match self {
            LapsLine::NotWorkedOut => t!("laps.card_open").to_string(),
            LapsLine::Laps {
                count,
                best_s,
                track,
                fits,
            } => {
                // "0 laps" reads as a fault; a road drive just has a track
                let mut parts = vec![if *count == 0 {
                    t!("laps.card_open").to_string()
                } else {
                    t!("laps.card_laps", count = count).to_string()
                }];
                if let Some(best) = best_s {
                    parts.push(
                        t!("laps.card_best", time = crate::laps::fmt_mmssms(*best)).to_string(),
                    );
                }
                if let Some(name) = track {
                    parts.push(t!("laps.card_track", name = name).to_string());
                } else if let Some(name) = fits {
                    parts.push(t!("laps.card_fits", name = name).to_string());
                }
                parts.join(" · ")
            }
        }
    }
}

/// The fixes of a file's GPS channels, in `frame` (or its own).
fn gps_track(
    app: &UltraLogApp,
    file_idx: usize,
    frame: Option<lap_timing::Frame>,
) -> Option<Track> {
    let file = app.files.get(file_idx)?;
    let (lat_i, lon_i) = app.gps_channels_of(file_idx)?;
    let mut lats = app.get_channel_data_ref(file_idx, lat_i).to_vec();
    let mut lons = app.get_channel_data_ref(file_idx, lon_i).to_vec();
    let times = file.log.get_times_as_f64();
    let spec = crate::laps::GpsCoordSpec::detect(&lats, &lons);
    spec.normalize_in_place(&mut lats, &mut lons);
    crate::laps::sanitize_gps_track(&mut lats, &mut lons, times);
    let segments = crate::analysis::health::cut_at_gaps(times, &file.log.columns.recordings()).0;
    Track::new(&lats, &lons, times, &segments, frame)
}

/// Laps counted by the logger itself: distinct positive values of a lap number channel
/// (RaceChrono `lap_number`).
fn logger_lap_count(app: &UltraLogApp, file_idx: usize) -> Option<usize> {
    let file = app.files.get(file_idx)?;
    let i = file.log.channels.iter().position(|c| {
        let n = c.name().to_lowercase();
        n == "lap_number" || n == "lap number" || n == "lap"
    })?;
    let mut seen: Vec<i64> = file
        .log
        .channel(i)?
        .iter()
        .filter(|v| v.is_finite() && **v > 0.0)
        .map(|v| v.round() as i64)
        .collect();
    seen.sort_unstable();
    seen.dedup();
    Some(seen.len())
}

/// The best lap or full lap `number` of a table, as a path.
fn path_of(track: &Track, table: &LapTable, which: Option<usize>) -> Option<RefPath> {
    let lap = match which {
        None => &table.laps[table.best?],
        Some(n) => table.lap(n)?,
    };
    RefPath::from_lap(track, lap)
}

impl UltraLogApp {
    /// The latitude and longitude channels of a file: the user's pick (D-6), else by name.
    pub(crate) fn gps_channels_of(&self, file_idx: usize) -> Option<(usize, usize)> {
        let file = self.files.get(file_idx)?;
        let count = file.log.channels.len();
        self.laps
            .gps_picks
            .get(&file.load_id)
            .copied()
            .filter(|(lat, lon)| *lat < count && *lon < count)
            .or_else(|| crate::ui::widgets::track_map::find_gps_channels(&file.log.channels))
    }

    /// Use these two log channels as the file's latitude and longitude. The laps are worked
    /// out again and every tab's Track Map finds the channels on its next frame.
    pub(crate) fn set_gps_channels(&mut self, file_idx: usize, lat: usize, lon: usize) {
        let Some(file) = self.files.get(file_idx) else {
            return;
        };
        let (load_id, count) = (file.load_id, file.log.channels.len());
        if lat >= count || lon >= count || lat == lon {
            return;
        }
        self.laps.gps_picks.insert(load_id, (lat, lon));
        self.gps_channels_changed(file_idx, load_id);
    }

    /// Go back to the latitude and longitude channels UltraLog finds by name.
    pub(crate) fn clear_gps_channels(&mut self, file_idx: usize) {
        let Some(load_id) = self.files.get(file_idx).map(|f| f.load_id) else {
            return;
        };
        if self.laps.gps_picks.remove(&load_id).is_some() {
            self.gps_channels_changed(file_idx, load_id);
        }
    }

    /// A log's GPS channels changed: its track is another track, so the line, the splits and
    /// the laps start again. The lap channels are re-made in place, here and in every log
    /// whose reference lap is in this one.
    fn gps_channels_changed(&mut self, file_idx: usize, load_id: u64) {
        self.laps.gps_draft.remove(&load_id);
        self.laps.has_gps.remove(&load_id);
        self.laps.forget(load_id);
        for tab in &self.tabs {
            tab.data_panel_state.track_map.gps_channels.set(None);
        }
        self.ensure_laps(file_idx);
        self.refresh_lap_channels(file_idx);
        self.refresh_logs_referencing(load_id);
    }

    /// The file card's line about a log's laps, or `None` for a log with no GPS channels.
    /// Never works the laps out: that waits until the Laps window, the Track Map or MCP
    /// needs them.
    pub(crate) fn laps_line(&mut self, file_idx: usize) -> Option<LapsLine> {
        let load_id = self.files.get(file_idx)?.load_id;
        if let Some(log) = self.laps.logs.get(&load_id) {
            log.track.as_ref()?;
            let count = log.table.full_laps().count();
            return Some(LapsLine::Laps {
                count,
                best_s: log.table.best.map(|b| log.table.laps[b].time_s),
                track: log.saved_track.clone(),
                fits: log.offer.clone(),
            });
        }
        let known = match self.laps.has_gps.get(&load_id) {
            Some(known) => *known,
            None => {
                let known = self.gps_channels_of(file_idx).is_some();
                self.laps.has_gps.insert(load_id, known);
                known
            }
        };
        known.then_some(LapsLine::NotWorkedOut)
    }

    /// Open the Laps window on a file's own tab.
    pub(crate) fn open_laps(&mut self, file_idx: usize) {
        self.switch_to_file_tab(file_idx);
        self.laps.open = true;
    }

    /// Latitude and longitude pickers, for a log where UltraLog found no GPS channels by
    /// name or where the channels it found give no track (D-6).
    fn gps_pickers(&mut self, ui: &mut egui::Ui, file_idx: usize) {
        let Some(load_id) = self.files.get(file_idx).map(|f| f.load_id) else {
            return;
        };
        // The channels in use are looked up once per log, not on every frame
        let mut draft = match self.laps.gps_draft.get(&load_id) {
            Some(draft) => *draft,
            None => {
                let found = self.gps_channels_of(file_idx);
                let draft = (found.map(|f| f.0), found.map(|f| f.1));
                self.laps.gps_draft.insert(load_id, draft);
                draft
            }
        };
        let picked = self.laps.gps_picks.get(&load_id).copied();
        let list = self.channel_list(file_idx, false);
        ui.label(egui::RichText::new(t!("laps.pick_gps")).weak());
        egui::Grid::new(("laps_gps_pickers", load_id))
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(t!("laps.latitude"));
                if let Some(pick) = list.pick(ui, |p| p, ("laps_gps_lat", load_id), draft.0) {
                    draft.0 = pick;
                }
                ui.end_row();
                ui.label(t!("laps.longitude"));
                if let Some(pick) = list.pick(ui, |p| p, ("laps_gps_lon", load_id), draft.1) {
                    draft.1 = pick;
                }
                ui.end_row();
            });
        self.laps.gps_draft.insert(load_id, draft);
        // Nothing changes until the button: one picker changed and the other not yet is a
        // pair that can give a track, and a wrong track is not a visible fault
        let ready = match draft {
            (Some(lat), Some(lon)) if lat != lon && picked != Some((lat, lon)) => Some((lat, lon)),
            _ => None,
        };
        let (mut apply, mut by_name) = (false, false);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(ready.is_some(), |ui| {
                apply =
                    components::button_sm(ui, Kind::Secondary, None, t!("laps.use_gps")).clicked();
            });
            if picked.is_some() {
                by_name =
                    components::button_sm(ui, Kind::Ghost, None, t!("laps.gps_by_name")).clicked();
            }
        });
        if let (true, Some((lat, lon))) = (apply, ready) {
            self.set_gps_channels(file_idx, lat, lon);
        } else if by_name {
            self.clear_gps_channels(file_idx);
        }
    }

    fn file_of_load(&self, load_id: u64) -> Option<usize> {
        self.files.iter().position(|f| f.load_id == load_id)
    }

    /// The laps of a file, worked out on first use: a saved track that fits is offered, and the
    /// line is placed automatically (D2).
    pub(crate) fn ensure_laps(&mut self, file_idx: usize) -> Option<&LogLaps> {
        let load_id = self.files.get(file_idx)?.load_id;
        if !self.laps.logs.contains_key(&load_id) {
            let track = gps_track(self, file_idx, None).map(Arc::new);
            let mut log = LogLaps {
                sectors: DEFAULT_SECTORS,
                logger_laps: logger_lap_count(self, file_idx),
                ..LogLaps::default()
            };
            if let Some(track) = &track {
                log.offer = self
                    .laps
                    .tracks
                    .items
                    .iter()
                    .map(|t| (t, lap_timing::path_match(track, &t.path)))
                    .filter(|(_, share)| *share >= lap_timing::MATCH_SHARE)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(t, _)| t.name.clone());
                log.gate = lap_timing::auto_gate(track);
                log.gate_auto = log.gate.is_some();
            }
            log.track = track;
            self.laps.logs.insert(load_id, log);
            self.recompute_laps(file_idx, true);
        }
        self.laps.logs.get(&load_id)
    }

    /// The laps of a file if they were worked out, without working them out.
    pub(crate) fn laps_of(&self, file_idx: usize) -> Option<&LogLaps> {
        self.laps.logs.get(&self.files.get(file_idx)?.load_id)
    }

    fn laps_mut(&mut self, file_idx: usize) -> Option<&mut LogLaps> {
        let load_id = self.files.get(file_idx)?.load_id;
        self.laps.logs.get_mut(&load_id)
    }

    /// Lap table again after the line, the splits or the reference changed. `resplit` cuts the
    /// best lap into `sectors` equal sectors first. The lap channels are re-made in place.
    pub(crate) fn recompute_laps(&mut self, file_idx: usize, resplit: bool) {
        let Some(log) = self.laps_mut(file_idx) else {
            return;
        };
        match (log.track.clone(), log.gate) {
            (Some(track), Some(gate)) => {
                if resplit {
                    log.splits_moved = false;
                    log.pending_sectors = None;
                    let plain = lap_timing::laps(&track, &gate, &[]);
                    log.splits = path_of(&track, &plain, None)
                        .map(|r| r.even_splits(&track.frame, log.sectors))
                        .unwrap_or_default();
                }
                // A moved line or split must not leave a split searched for out of order
                log.splits = lap_timing::order_splits(&track, &gate, &log.splits);
                log.table = lap_timing::laps(&track, &gate, &log.splits);
            }
            _ => log.table = LapTable::default(),
        }
        let reference = log.reference;
        let gone = match reference {
            Reference::Lap(n) => log.table.lap(n).is_none(),
            // Gone with its log, or its lap gone from the moved line
            Reference::Other { .. } => self.reference_path(file_idx).is_none(),
            Reference::Best => false,
        };
        if gone && let Some(log) = self.laps_mut(file_idx) {
            log.reference = Reference::Best;
        }
        self.refresh_lap_channels(file_idx);
    }

    /// The reference lap's path in the frame of the file's own track.
    fn reference_path(&self, file_idx: usize) -> Option<RefPath> {
        let log = self.laps_of(file_idx)?;
        let track = log.track.as_ref()?;
        match log.reference {
            Reference::Best => path_of(track, &log.table, None),
            Reference::Lap(n) => path_of(track, &log.table, Some(n)),
            Reference::Other { load_id, number } => {
                // Log B on log A's frame and line (D8), so the two meet by place
                let other = self.file_of_load(load_id)?;
                let b = gps_track(self, other, Some(track.frame))?;
                let table = lap_timing::laps(&b, &log.gate?, &log.splits);
                path_of(&b, &table, Some(number))
            }
        }
    }

    /// The full laps of every log compared with `file_idx` (in the active tab, else the first
    /// tab showing it), on log A's line. Cached on the inputs, so an open reference list does
    /// not rebuild every compared log's track each frame.
    pub(crate) fn other_log_laps(&mut self, file_idx: usize) -> Vec<OtherLogLaps> {
        let active = self.active_tab.map(|t| &self.tabs[t]);
        let Some(tab) = active
            .filter(|t| t.file_index == file_idx)
            .or_else(|| self.tabs.iter().find(|t| t.file_index == file_idx))
        else {
            return Vec::new();
        };
        let others: Vec<(usize, crate::state::LogRole)> =
            tab.others.iter().map(|o| (o.file_index, o.role)).collect();
        let Some(log) = self.laps_of(file_idx) else {
            return Vec::new();
        };
        let (Some(track), Some(gate)) = (log.track.clone(), log.gate) else {
            return Vec::new();
        };
        let key = OthersKey {
            load_id: self.files[file_idx].load_id,
            gate,
            splits: log.splits.clone(),
            others: others
                .iter()
                .filter_map(|(f, r)| Some((self.files.get(*f)?.load_id, *r)))
                .collect(),
        };
        if let Some((k, v)) = &self.laps.others_cache
            && *k == key
        {
            return v.clone();
        }
        let splits = key.splits.clone();
        let mut out = Vec::new();
        for (other, role) in others {
            let Some(b) = gps_track(self, other, Some(track.frame)) else {
                continue;
            };
            let table = lap_timing::laps(&b, &gate, &splits);
            out.push(OtherLogLaps {
                load_id: self.files[other].load_id,
                role,
                laps: table.full_laps().map(|l| (l.number, l.time_s)).collect(),
            });
        }
        out.sort_by_key(|o| o.role);
        self.laps.others_cache = Some((key, out.clone()));
        out
    }

    /// How the reference list names the log with `load_id` beside log A `file_idx`: its letter
    /// in the tab showing `file_idx` (the active one first) while it is compared there, else
    /// its file name (it stays a reference after it leaves the compare).
    fn letter_of_load(&self, file_idx: usize, load_id: u64) -> String {
        let Some(file) = self.file_of_load(load_id) else {
            return "?".to_string();
        };
        let tab = self
            .active_tab
            .map(|t| &self.tabs[t])
            .filter(|t| t.file_index == file_idx)
            .or_else(|| self.tabs.iter().find(|t| t.file_index == file_idx));
        match tab.and_then(|t| t.other(file)) {
            Some(o) => o.role.letter().to_string(),
            None => self.files[file].name.clone(),
        }
    }

    /// Whether the file has its lap channels.
    pub(crate) fn lap_channels_shown(&self, file_idx: usize) -> bool {
        self.file_computed_channels
            .get(&file_idx)
            .is_some_and(|c| c.iter().any(|c| matches!(c.source, ComputedSource::Lap(_))))
    }

    /// Re-make the file's lap channels, when it has them.
    pub(crate) fn refresh_lap_channels(&mut self, file_idx: usize) {
        if self.lap_channels_shown(file_idx) {
            self.write_lap_channels(file_idx);
        }
    }

    /// Write the three lap channels of a file, in place when they exist, and clear every
    /// channel-indexed cache. Returns the channel index of `Lap delta`.
    fn write_lap_channels(&mut self, file_idx: usize) -> Option<usize> {
        let file = self.files.get(file_idx)?;
        let times = file.log.get_times_as_f64();
        let base = file.log.channels.len();
        let cols = match self.laps_of(file_idx) {
            Some(LogLaps {
                track: Some(track),
                table,
                ..
            }) => {
                let reference = self.reference_path(file_idx);
                lap_timing::lap_columns(times, track, table, reference.as_ref())
            }
            _ => lap_timing::LapColumns {
                delta: vec![f64::NAN; times.len()],
                distance: vec![f64::NAN; times.len()],
                number: vec![f64::NAN; times.len()],
            },
        };
        let list = self.file_computed_channels.entry(file_idx).or_default();
        let mut delta_at = None;
        for kind in LapChannel::ALL {
            let data = match kind {
                LapChannel::Delta => cols.delta.clone(),
                LapChannel::Distance => cols.distance.clone(),
                LapChannel::Number => cols.number.clone(),
            };
            let at = match list
                .iter()
                .position(|c| c.source == ComputedSource::Lap(kind))
            {
                Some(i) => {
                    list[i].cached_data = Some(data);
                    i
                }
                None => {
                    let mut c = ComputedChannel::from_template(ComputedChannelTemplate::new(
                        kind.name().to_string(),
                        kind.placeholder().to_string(),
                        kind.unit().to_string(),
                        String::new(),
                    ));
                    c.cached_data = Some(data);
                    c.source = ComputedSource::Lap(kind);
                    list.push(c);
                    list.len() - 1
                }
            };
            if kind == LapChannel::Delta {
                delta_at = Some(base + at);
            }
        }
        self.downsample_cache.clear();
        self.spectrum.clear();
        self.range_stats_cache.clear();
        self.minmax_cache.clear();
        self.scatter_histogram_cache.clear();
        self.histogram_grid_cache.clear();
        delta_at
    }

    /// Whether the file's lap delta channel is selected in the tab.
    fn lap_delta_plotted(&self, file_idx: usize, tab_idx: usize) -> bool {
        let base = self.files.get(file_idx).map_or(0, |f| f.log.channels.len());
        let delta = self.file_computed_channels.get(&file_idx).and_then(|list| {
            list.iter()
                .position(|c| matches!(c.source, ComputedSource::Lap(LapChannel::Delta)))
        });
        delta.is_some_and(|d| {
            self.tabs[tab_idx]
                .selected_channels
                .iter()
                .any(|c| c.file_index == file_idx && c.channel_index == base + d)
        })
    }

    /// Add the lap channels to a file and `Lap delta` to the active tab when it shows the file;
    /// or take all three away. When the chart has no room for the delta, nothing is added and
    /// the error is the reason (D12: it used to add the channels, plot nothing and say
    /// nothing, and the button changed to *Hide delta*).
    pub(crate) fn set_lap_channels(&mut self, file_idx: usize, show: bool) -> Result<(), String> {
        self.set_lap_channels_in(file_idx, show, &rust_i18n::locale())
    }

    /// [`Self::set_lap_channels`] with the refusal in a given language (MCP: English).
    pub(crate) fn set_lap_channels_in(
        &mut self,
        file_idx: usize,
        show: bool,
        locale: &str,
    ) -> Result<(), String> {
        if show {
            let base = self.files.get(file_idx).map_or(0, |f| f.log.channels.len());
            let tab_idx = self
                .active_tab
                .filter(|&t| self.tabs[t].file_index == file_idx);
            // Room on the chart is checked before the channels are written
            let to_plot = tab_idx.filter(|&t| !self.lap_delta_plotted(file_idx, t));
            if let Some(tab_idx) = to_plot {
                self.computed_chart_place_in(tab_idx, locale)?;
            }
            let Some(channel_index) = self.write_lap_channels(file_idx) else {
                return Ok(());
            };
            if to_plot.is_some() {
                self.add_computed_to_chart_in(file_idx, channel_index - base, locale)?;
            }
        } else {
            while let Some(i) = self.file_computed_channels.get(&file_idx).and_then(|list| {
                list.iter()
                    .rposition(|c| matches!(c.source, ComputedSource::Lap(_)))
            }) {
                self.remove_file_computed_channel(file_idx, i);
            }
        }
        Ok(())
    }

    /// Remove computed channel `computed_idx` of a file everywhere: from every tab's selection
    /// (later computed channels of the file shift down one), from scatter plots and histograms,
    /// and from the caches.
    pub(crate) fn remove_file_computed_channel(&mut self, file_idx: usize, computed_idx: usize) {
        let Some(list) = self.file_computed_channels.get_mut(&file_idx) else {
            return;
        };
        if computed_idx >= list.len() {
            return;
        }
        list.remove(computed_idx);
        let removed = self.files[file_idx].log.channels.len() + computed_idx;
        for tab in &mut self.tabs {
            for i in (0..tab.selected_channels.len()).rev() {
                let c = &tab.selected_channels[i];
                if c.file_index != file_idx {
                    continue;
                }
                if c.channel_index == removed {
                    tab.remove_selected_channel(i);
                } else if c.channel_index > removed {
                    tab.selected_channels[i].channel_index -= 1;
                }
            }
        }
        self.remap_selections_after_computed_removed(file_idx, computed_idx);
        self.downsample_cache.clear();
        self.spectrum.clear();
        self.range_stats_cache.clear();
        self.minmax_cache.clear();
        self.scatter_histogram_cache.clear();
        self.histogram_grid_cache.clear();
    }

    /// A file's time axis changed (assumed-time-unit switch): work its laps out again, keeping
    /// the line, the splits and the reference, and re-make its lap channels.
    pub(crate) fn laps_times_changed(&mut self, file_idx: usize) {
        // The compared logs' laps key on load_ids, which a switch keeps
        self.laps.others_cache = None;
        let Some(load_id) = self.files.get(file_idx).map(|f| f.load_id) else {
            return;
        };
        let Some(old) = self.laps.logs.remove(&load_id) else {
            self.refresh_lap_channels(file_idx);
            return;
        };
        let mut log = LogLaps {
            track: gps_track(self, file_idx, None).map(Arc::new),
            ..old
        };
        // A line UltraLog placed (or could not place) on the old times is placed again: a wrong
        // unit guess at load can leave a log with no line
        let replace = log.gate_auto || log.gate.is_none();
        if replace {
            log.gate = log.track.as_deref().and_then(lap_timing::auto_gate);
            log.gate_auto = log.gate.is_some();
        }
        self.laps.logs.insert(load_id, log);
        self.recompute_laps(file_idx, replace);
        self.refresh_logs_referencing(load_id);
    }

    /// Re-make the lap channels of every log whose reference lap is in log `load_id` (its times
    /// changed or it was closed; a closed log's reference falls back to the best lap).
    pub(crate) fn refresh_logs_referencing(&mut self, load_id: u64) {
        let users: Vec<u64> = self
            .laps
            .logs
            .iter()
            .filter(
                |(_, l)| matches!(l.reference, Reference::Other { load_id: b, .. } if b == load_id),
            )
            .map(|(id, _)| *id)
            .collect();
        for id in users {
            if let Some(file_idx) = self.file_of_load(id) {
                self.recompute_laps(file_idx, false);
            }
        }
    }

    /// Set the start/finish line by hand, or put it back where UltraLog places it (`None`).
    pub(crate) fn set_lap_gate(&mut self, file_idx: usize, gate: Option<Gate>) {
        let Some(log) = self.laps_mut(file_idx) else {
            return;
        };
        match gate {
            Some(g) => {
                log.gate = Some(g);
                log.gate_auto = false;
                if let Some(name) = log.saved_track.take() {
                    log.modified_track = Some(name.clone());
                    if log.save_name.is_empty() {
                        log.save_name = name;
                    }
                }
            }
            None => {
                log.gate = log.track.as_deref().and_then(lap_timing::auto_gate);
                log.gate_auto = log.gate.is_some();
                log.saved_track = None;
                log.modified_track = None;
            }
        }
        self.recompute_laps(file_idx, gate.is_none());
    }

    /// Put the start/finish line at the cursor's position, square to the track there.
    pub(crate) fn set_lap_gate_at_cursor(&mut self, file_idx: usize) {
        let record = self
            .active_tab
            .filter(|&t| self.tabs[t].file_index == file_idx)
            .and_then(|t| self.tabs[t].cursor_record);
        let gate = record.and_then(|r| {
            let track = self.laps_of(file_idx)?.track.clone()?;
            track.gate_at_record(r, lap_timing::DEFAULT_WIDTH_M)
        });
        match gate {
            Some(g) => self.set_lap_gate(file_idx, Some(g)),
            None => self.show_toast_warning(&t!("laps.no_cursor")),
        }
    }

    /// Move split `i` (dragged on the map).
    pub(crate) fn set_lap_split(&mut self, file_idx: usize, i: usize, gate: Gate) {
        let Some(log) = self.laps_mut(file_idx) else {
            return;
        };
        if let Some(s) = log.splits.get_mut(i) {
            *s = gate;
            log.splits_moved = true;
            if let Some(name) = log.saved_track.take() {
                log.modified_track = Some(name.clone());
                if log.save_name.is_empty() {
                    log.save_name = name;
                }
            }
            self.recompute_laps(file_idx, false);
        }
    }

    pub(crate) fn set_lap_sectors(&mut self, file_idx: usize, n: usize) {
        let Some(log) = self.laps_mut(file_idx) else {
            return;
        };
        log.sectors = n.clamp(1, MAX_SECTORS);
        log.pending_sectors = None;
        // New even splits are not the saved track's
        if let Some(name) = log.saved_track.take() {
            log.modified_track = Some(name.clone());
            if log.save_name.is_empty() {
                log.save_name = name;
            }
        }
        self.recompute_laps(file_idx, true);
    }

    /// The Laps window's sector count field. Splits placed by hand would be replaced by even
    /// ones, so that change waits for an answer; with even splits it is made at once.
    pub(crate) fn request_lap_sectors(&mut self, file_idx: usize, n: usize) {
        let Some(log) = self.laps_mut(file_idx) else {
            return;
        };
        if log.splits_moved && !log.splits.is_empty() {
            log.pending_sectors = Some(n.clamp(1, MAX_SECTORS));
        } else {
            self.set_lap_sectors(file_idx, n);
        }
    }

    /// *Keep my splits*: drop the waiting sector count.
    pub(crate) fn keep_lap_splits(&mut self, file_idx: usize) {
        if let Some(log) = self.laps_mut(file_idx) {
            log.pending_sectors = None;
        }
    }

    pub(crate) fn set_lap_reference(&mut self, file_idx: usize, reference: Reference) {
        let Some(log) = self.laps_mut(file_idx) else {
            return;
        };
        log.reference = reference;
        self.refresh_lap_channels(file_idx);
    }

    /// Use a saved track's line and splits for a file.
    pub(crate) fn use_saved_track(&mut self, file_idx: usize, name: &str) {
        let Some(saved) = self.laps.tracks.find(name).cloned() else {
            return;
        };
        let Some(log) = self.laps_mut(file_idx) else {
            return;
        };
        log.gate = Some(saved.line);
        log.gate_auto = false;
        log.splits = saved.splits.clone();
        log.sectors = saved.splits.len() + 1;
        log.splits_moved = !log.splits.is_empty();
        log.pending_sectors = None;
        log.saved_track = Some(saved.name.clone());
        log.modified_track = None;
        log.offer = None;
        // The field shows the track in use, not a name typed for the one before
        log.save_name.clear();
        self.recompute_laps(file_idx, false);
    }

    /// Save the file's line, splits and the best lap's path as a track (*Save track*).
    /// `replace` is the user's second click on *Replace*: without it a name in use is
    /// refused, also when another UltraLog saved it after this one read the list.
    pub(crate) fn save_track(&mut self, file_idx: usize, name: &str, replace: bool) {
        match self.save_track_as(file_idx, name, replace, false) {
            Ok(_) => {
                // The field follows the track in use again
                if let Some(log) = self.laps_mut(file_idx) {
                    log.save_name.clear();
                }
                self.show_toast_success(&t!("laps.track_saved", name = name.trim()))
            }
            Err(SaveTrackError::NoLap) => self.show_toast_warning(&t!("laps.no_lap_to_save")),
            Err(SaveTrackError::Save(e)) => {
                self.show_toast_error(&t!("laps.track_save_failed", error = e))
            }
            Err(SaveTrackError::Exists) => {
                self.show_toast_warning(&t!("laps.track_name_in_use", name = name.trim()))
            }
            Err(_) => {}
        }
    }

    /// Save a track, for *Save track* and MCP `save_track`. `replace` allows a name in use;
    /// `need_lap` refuses when the log has no full lap, where the GUI keeps the path already
    /// saved under the name. Returns whether a track was replaced.
    pub(crate) fn save_track_as(
        &mut self,
        file_idx: usize,
        name: &str,
        replace: bool,
        need_lap: bool,
    ) -> Result<bool, SaveTrackError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(SaveTrackError::NoName);
        }
        self.laps.tracks.refresh();
        let exists = self.laps.tracks.find(name).is_some();
        if exists && !replace {
            return Err(SaveTrackError::Exists);
        }
        let log = self.laps_of(file_idx).ok_or(SaveTrackError::NoLine)?;
        let (Some(track), Some(line)) = (log.track.as_ref(), log.gate) else {
            return Err(SaveTrackError::NoLine);
        };
        // No counting lap: keep the path saved under this name, never overwrite it with nothing
        let path = match path_of(track, &log.table, None) {
            Some(r) => r.thinned(&track.frame, lap_timing::PATH_STEP_M),
            None if need_lap => return Err(SaveTrackError::NoLap),
            None => match self.laps.tracks.items.iter().find(|t| t.name == name) {
                Some(t) if t.path.len() >= 2 => t.path.clone(),
                _ => return Err(SaveTrackError::NoLap),
            },
        };
        let saved = SavedTrack {
            name: name.to_string(),
            line,
            splits: log.splits.clone(),
            path,
        };
        self.laps.tracks.upsert(saved);
        self.laps.tracks.save().map_err(SaveTrackError::Save)?;
        if let Some(log) = self.laps_mut(file_idx) {
            log.saved_track = Some(name.to_string());
            log.modified_track = None;
            log.offer = None;
        }
        Ok(exists)
    }

    // ---- MCP setup (P3) ------------------------------------------------------------------------

    /// A point of the log's track: latitude and longitude, or a time. The line goes square to
    /// the track at the nearest point.
    fn gate_from(
        &mut self,
        file_idx: usize,
        lat: Option<f64>,
        lon: Option<f64>,
        time: Option<f64>,
    ) -> Result<Gate, String> {
        let log = self.ensure_laps(file_idx).ok_or("The file is not loaded")?;
        let track = log
            .track
            .clone()
            .ok_or("The log has no GPS latitude and longitude channels")?;
        let gate = match (lat, lon, time) {
            (Some(lat), Some(lon), None) => {
                if !((-90.0..=90.0).contains(&lat) && (-180.0..=360.0).contains(&lon)) {
                    return Err("lat or lon is not a position in degrees".to_string());
                }
                let p = track.frame.to_m(lat, lon);
                let gate = track.gate_near(p, lap_timing::DEFAULT_WIDTH_M);
                // The nearest point of a track far away is not where the caller meant
                if let Some(g) = gate {
                    let at = track.frame.to_m(g.lat, g.lon);
                    let off = (at[0] - p[0]).hypot(at[1] - p[1]);
                    if off > MAX_POINT_OFF_TRACK_M {
                        return Err(format!(
                            "The point is {off:.0} m from the track (at most \
                             {MAX_POINT_OFF_TRACK_M:.0} m)"
                        ));
                    }
                }
                gate
            }
            (None, None, Some(t)) => {
                let times = self.files[file_idx].log.get_times_as_f64();
                let record =
                    crate::state::record_at(times, t).ok_or("The time is outside the log")?;
                track.gate_at_record(record, lap_timing::DEFAULT_WIDTH_M)
            }
            _ => return Err("Give lat and lon, or time".to_string()),
        };
        gate.ok_or_else(|| "No line fits there: the track has no movement near it".to_string())
    }

    pub(crate) fn set_lap_line_info(
        &mut self,
        p: &crate::ipc::commands::LapLineParams,
    ) -> Result<LapsInfo, String> {
        let file_idx = self.file_index(&p.file_id)?;
        let point = p.lat.is_some() || p.lon.is_some() || p.time.is_some();
        match (point, p.auto, &p.track) {
            (true, false, None) => {
                let gate = self.gate_from(file_idx, p.lat, p.lon, p.time)?;
                self.set_lap_gate(file_idx, Some(gate));
            }
            (false, true, None) => {
                self.ensure_laps(file_idx);
                self.set_lap_gate(file_idx, None);
            }
            (false, false, Some(name)) => {
                self.ensure_laps(file_idx);
                self.laps.tracks.refresh();
                if self.laps.tracks.find(name).is_none() {
                    let names = self.laps.tracks.names();
                    return Err(format!("No saved track {name}. Saved tracks: {names:?}"));
                }
                self.use_saved_track(file_idx, name);
            }
            _ => return Err("Give one of: lat and lon, time, auto: true, or track".to_string()),
        }
        Ok(self.laps_info(file_idx))
    }

    pub(crate) fn set_lap_sectors_info(
        &mut self,
        p: &crate::ipc::commands::LapSectorsParams,
    ) -> Result<LapsInfo, String> {
        let file_idx = self.file_index(&p.file_id)?;
        let log = self.ensure_laps(file_idx).ok_or("The file is not loaded")?;
        if log.gate.is_none() {
            return Err("The log has no start/finish line. Call set_lap_line".to_string());
        }
        let splits = log.splits.len();
        match (p.sectors, p.split) {
            (Some(n), None) => {
                if !(1..=MAX_SECTORS).contains(&n) {
                    return Err(format!("sectors must be 1 to {MAX_SECTORS}"));
                }
                self.set_lap_sectors(file_idx, n);
            }
            (None, Some(i)) => {
                if i >= splits {
                    return Err(format!("No split {i}: the log has {splits} (from 0)"));
                }
                let gate = self.gate_from(file_idx, p.lat, p.lon, p.time)?;
                self.set_lap_split(file_idx, i, gate);
            }
            _ => return Err("Give sectors, or split with lat and lon or time".to_string()),
        }
        Ok(self.laps_info(file_idx))
    }

    pub(crate) fn set_reference_lap_info(
        &mut self,
        file_id: &str,
        lap: Option<usize>,
        compare_file_id: Option<&str>,
    ) -> Result<LapsInfo, String> {
        let file_idx = self.file_index(file_id)?;
        let log = self
            .ensure_laps(file_idx)
            .ok_or("The file is not loaded")?
            .clone();
        let reference = match (lap, compare_file_id) {
            (None, None) => Reference::Best,
            (Some(n), None) => {
                if log.table.lap(n).is_none() {
                    return Err(format!(
                        "Lap {n} is not a full lap of the log. Call get_laps"
                    ));
                }
                Reference::Lap(n)
            }
            (Some(n), Some(other)) => {
                let other = self.file_index(other)?;
                let load_id = self.files[other].load_id;
                // The compared logs' laps on this log's line (R15)
                self.front_tab(file_id)?;
                let laps = self.other_log_laps(file_idx);
                let found = laps.iter().find(|o| o.load_id == load_id).ok_or(
                    "That log is not compared in this log's tab, or has no lap on its line. \
                     Call compare_logs first",
                )?;
                if !found.laps.iter().any(|(num, _)| *num == n) {
                    let nums: Vec<usize> = found.laps.iter().map(|l| l.0).collect();
                    return Err(format!("That log has no full lap {n}. Its laps: {nums:?}"));
                }
                Reference::Other { load_id, number: n }
            }
            (None, Some(_)) => return Err("Give the lap number of the compared log".to_string()),
        };
        self.set_lap_reference(file_idx, reference);
        Ok(self.laps_info(file_idx))
    }

    pub(crate) fn show_lap_delta_info(
        &mut self,
        file_id: &str,
        show: bool,
    ) -> Result<LapsInfo, String> {
        let file_idx = self.file_index(file_id)?;
        let log = self.ensure_laps(file_idx).ok_or("The file is not loaded")?;
        if show && log.table.best.is_none() {
            return Err("The log has no full lap to measure the delta against".to_string());
        }
        // Room is checked before the tab is fronted: a refused call changes nothing
        if show
            && let Some(tab_idx) = self.tabs.iter().position(|t| t.file_index == file_idx)
            && !self.lap_delta_plotted(file_idx, tab_idx)
        {
            self.computed_chart_place_in(tab_idx, crate::i18n::MCP_LOCALE)?;
        }
        self.front_tab(file_id)?;
        self.set_lap_channels_in(file_idx, show, crate::i18n::MCP_LOCALE)?;
        Ok(self.laps_info(file_idx))
    }

    pub(crate) fn save_track_info(
        &mut self,
        file_id: &str,
        name: &str,
        replace: bool,
    ) -> Result<crate::ipc::commands::TrackSavedInfo, String> {
        let file_idx = self.file_index(file_id)?;
        self.ensure_laps(file_idx);
        let replaced = self
            .save_track_as(file_idx, name, replace, true)
            .map_err(|e| match e {
                SaveTrackError::NoName => "A track needs a name".to_string(),
                SaveTrackError::Exists => {
                    format!("A track named {} exists. Pass replace: true", name.trim())
                }
                SaveTrackError::NoLine => "The log has no start/finish line".to_string(),
                SaveTrackError::NoLap => "The log has no full lap to save the path of".to_string(),
                SaveTrackError::Save(e) => format!("The track was not saved: {e}"),
            })?;
        let splits = self.laps_of(file_idx).map_or(0, |l| l.splits.len());
        Ok(crate::ipc::commands::TrackSavedInfo {
            name: name.trim().to_string(),
            replaced,
            splits,
        })
    }

    /// The Laps window, for the active tab's log.
    pub(crate) fn render_laps_window(&mut self, ctx: &egui::Context) {
        if !self.laps.open {
            return;
        }
        let Some(file_idx) = self.active_tab.map(|t| self.tabs[t].file_index) else {
            return;
        };
        self.ensure_laps(file_idx);
        let mut open = true;
        let response = components::window(t!("laps.title"))
            .id(egui::Id::unique("ultralog_laps_window"))
            .open(&mut open)
            .default_width(560.0)
            .resizable(true)
            .show(ctx, |ui| self.laps_window_body(ui, file_idx));
        components::finish_window(ctx, response.as_ref().map(|r| &r.response), &mut open);
        self.laps.open = open;
    }

    fn laps_window_body(&mut self, ui: &mut egui::Ui, file_idx: usize) {
        self.laps_window_log(ui, file_idx);
        // A pick stays changeable while its track is in use: a wrong pair can give a track
        let picked = self.files.get(file_idx).is_some_and(|f| {
            self.laps.gps_picks.contains_key(&f.load_id)
                && self.laps_of(file_idx).is_some_and(|l| l.track.is_some())
        });
        if picked {
            ui.separator();
            self.gps_pickers(ui, file_idx);
        }
        self.saved_tracks_section(ui);
    }

    /// Every saved track, with Rename and Delete. Until 4.2.0 no screen could do either.
    fn saved_tracks_section(&mut self, ui: &mut egui::Ui) {
        let names = self.laps.tracks.names();
        if names.is_empty() {
            return;
        }
        ui.add_space(crate::ui::theme::tokens::space::SPACE_2);
        let mut rename: Option<(String, String)> = None;
        let mut delete: Option<String> = None;
        let mut editing = self.laps.rename.take();
        egui::CollapsingHeader::new(t!("laps.saved_tracks", count = names.len()))
            .id_salt("laps_saved_tracks")
            .default_open(false)
            .show(ui, |ui| {
                for name in &names {
                    ui.horizontal_wrapped(|ui| {
                        if let Some((_, text)) = editing.as_mut().filter(|(old, _)| old == name) {
                            let field = ui.add(
                                egui::TextEdit::singleline(text)
                                    .hint_text(t!("laps.track_name"))
                                    .desired_width(180.0),
                            );
                            let enter =
                                field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let ok = components::button_sm(
                                ui,
                                Kind::Secondary,
                                None,
                                t!("laps.rename_ok"),
                            )
                            .clicked();
                            let cancel =
                                components::button_sm(ui, Kind::Ghost, None, t!("laps.cancel"))
                                    .clicked();
                            if ok || enter {
                                rename = Some((name.clone(), text.clone()));
                            } else if cancel {
                                rename = Some((name.clone(), name.clone()));
                            }
                            return;
                        }
                        ui.label(format!("{} {name}", icon::FLAG));
                        if components::button_sm(ui, Kind::Ghost, None, t!("laps.rename")).clicked()
                        {
                            editing = Some((name.clone(), name.clone()));
                        }
                        if components::confirm_button(
                            ui,
                            ("delete_track", name),
                            Kind::Ghost,
                            Some(icon::TRASH),
                            t!("laps.delete_track"),
                            t!("laps.delete_track_confirm"),
                        ) {
                            delete = Some(name.clone());
                        }
                    });
                }
            });
        self.laps.rename = editing;
        if let Some((old, new)) = rename {
            self.laps.rename = None;
            if old != new.trim() {
                match self.rename_saved_track(&old, &new) {
                    Ok(()) => self.show_toast_success(&t!("laps.track_renamed", name = new.trim())),
                    Err(e) => {
                        // Keep the field open on the typed text
                        self.laps.rename = Some((old, new));
                        self.show_toast_warning(&e);
                    }
                }
            }
        }
        if let Some(name) = delete {
            match self.delete_saved_track(&name) {
                Ok(()) => self.show_toast_success(&t!("laps.track_deleted", name = name)),
                Err(e) => self.show_toast_error(&e),
            }
        }
    }

    /// Give a saved track another name. Refused when the name is empty or in use: a rename
    /// never replaces another track.
    pub(crate) fn rename_saved_track(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err(t!("laps.save_track_needs_name").to_string());
        }
        self.laps.tracks.refresh();
        if new != old && self.laps.tracks.find(new).is_some() {
            return Err(t!("laps.track_name_in_use", name = new).to_string());
        }
        let mut track = self
            .laps
            .tracks
            .find(old)
            .cloned()
            .ok_or_else(|| t!("laps.track_not_found", name = old).to_string())?;
        track.name = new.to_string();
        let before = self.laps.tracks.items.clone();
        if let Some(slot) = self.laps.tracks.items.iter_mut().find(|t| t.name == old) {
            *slot = track;
        }
        if let Err(e) = self.laps.tracks.save() {
            // Not saved: the list is as it was, so the screen and the file agree
            self.laps.tracks.items = before;
            return Err(t!("laps.track_save_failed", error = e).to_string());
        }
        for log in self.laps.logs.values_mut() {
            for slot in [
                &mut log.saved_track,
                &mut log.offer,
                &mut log.modified_track,
            ] {
                if slot.as_deref() == Some(old) {
                    *slot = Some(new.to_string());
                }
            }
            if log.save_name == old {
                log.save_name = new.to_string();
            }
        }
        Ok(())
    }

    /// Delete a saved track. A log that uses it keeps its line and splits, as placed by hand.
    pub(crate) fn delete_saved_track(&mut self, name: &str) -> Result<(), String> {
        self.laps.tracks.refresh();
        let before = self.laps.tracks.items.clone();
        if !self.laps.tracks.remove(name) {
            return Err(t!("laps.track_not_found", name = name).to_string());
        }
        if let Err(e) = self.laps.tracks.save() {
            self.laps.tracks.items = before;
            return Err(t!("laps.track_save_failed", error = e).to_string());
        }
        for log in self.laps.logs.values_mut() {
            for slot in [
                &mut log.saved_track,
                &mut log.offer,
                &mut log.modified_track,
            ] {
                if slot.as_deref() == Some(name) {
                    *slot = None;
                }
            }
        }
        Ok(())
    }

    fn laps_window_log(&mut self, ui: &mut egui::Ui, file_idx: usize) {
        let Some(log) = self.laps_of(file_idx).cloned() else {
            return;
        };
        if log.track.is_none() {
            ui.label(t!("laps.no_gps"));
            self.gps_pickers(ui, file_idx);
            return;
        }
        if log.gate.is_none() {
            ui.label(t!("laps.no_line"));
            ui.label(egui::RichText::new(t!("laps.no_line_hint")).weak());
            if components::button_sm(
                ui,
                Kind::Secondary,
                Some(icon::FLAG),
                t!("laps.line_at_cursor"),
            )
            .on_hover_text(t!("laps.line_at_cursor_hint"))
            .clicked()
            {
                self.set_lap_gate_at_cursor(file_idx);
            }
            return;
        }

        // Where the line comes from
        ui.horizontal_wrapped(|ui| {
            if let Some(name) = &log.saved_track {
                ui.label(format!("{} {}", icon::FLAG, t!("laps.track", name = name)));
            } else if log.gate_auto {
                ui.label(
                    egui::RichText::new(format!("{} {}", icon::INFO, t!("laps.line_auto"))).weak(),
                );
            } else if let Some(name) = &log.modified_track {
                // The saved track is not what this log uses any more, and nothing said so
                ui.label(format!("{} {}", icon::FLAG, t!("laps.track", name = name)));
                components::status_badge(
                    ui,
                    components::Status::Warning,
                    &t!("laps.track_modified"),
                )
                .on_hover_text(t!("laps.track_modified_hint", name = name));
            } else {
                ui.label(format!("{} {}", icon::FLAG, t!("laps.line_moved")));
            }
            if components::button_sm(ui, Kind::Ghost, Some(icon::FLAG), t!("laps.line_at_cursor"))
                .on_hover_text(t!("laps.line_at_cursor_hint"))
                .clicked()
            {
                self.set_lap_gate_at_cursor(file_idx);
            }
            if !log.gate_auto
                && components::button_sm(
                    ui,
                    Kind::Ghost,
                    Some(icon::ARROWS_CLOCKWISE),
                    t!("laps.place_again"),
                )
                .clicked()
            {
                self.set_lap_gate(file_idx, None);
            }
        });
        if let Some(name) = &log.offer {
            ui.horizontal_wrapped(|ui| {
                ui.label(t!("laps.offer", name = name));
                if components::button_sm(
                    ui,
                    Kind::Secondary,
                    Some(icon::FLAG),
                    t!("laps.use_track", name = name),
                )
                .clicked()
                {
                    self.use_saved_track(file_idx, name);
                }
            });
        }

        ui.horizontal_wrapped(|ui| {
            ui.label(t!("laps.sectors"));
            let shown = log.pending_sectors.unwrap_or(log.sectors);
            let mut n = shown;
            if ui
                .add(egui::DragValue::new(&mut n).range(1..=MAX_SECTORS))
                .changed()
                && n != shown
            {
                if n == log.sectors {
                    self.keep_lap_splits(file_idx);
                } else {
                    self.request_lap_sectors(file_idx, n);
                }
            }
            ui.separator();
            ui.label(t!("laps.reference"));
            self.reference_combo(ui, file_idx, &log);
            ui.separator();
            let shown = self.lap_channels_shown(file_idx);
            let label = if shown {
                t!("laps.hide_delta")
            } else {
                t!("laps.show_delta")
            };
            if components::button_sm(ui, Kind::Secondary, Some(icon::TIMER), label)
                .on_hover_text(t!("laps.delta_hint"))
                .clicked()
                && let Err(reason) = self.set_lap_channels(file_idx, !shown)
            {
                self.show_chart_full(&reason);
            }
        });

        // Below the row, never above it: a widget drawn before the field would change the
        // field's id and end the drag or the typing that asked for the count
        if let Some(n) = log.pending_sectors {
            let mut answer = None;
            components::notice_inline(
                ui,
                Status::Warning,
                &t!("laps.resplit_lead"),
                &t!("laps.resplit_rest"),
                |ui| {
                    let confirm = t!("laps.resplit_confirm", count = n);
                    if components::button_sm(ui, Kind::Danger, None, confirm).clicked() {
                        answer = Some(true);
                    }
                    if components::button_sm(ui, Kind::Ghost, None, t!("laps.resplit_keep"))
                        .clicked()
                    {
                        answer = Some(false);
                    }
                },
            );
            match answer {
                Some(true) => self.set_lap_sectors(file_idx, n),
                Some(false) => self.keep_lap_splits(file_idx),
                None => {}
            }
        }

        ui.horizontal_wrapped(|ui| {
            let mut name = if log.save_name.is_empty() {
                log.saved_track.clone().unwrap_or_default()
            } else {
                log.save_name.clone()
            };
            let edited = ui
                .add(
                    egui::TextEdit::singleline(&mut name)
                        .hint_text(t!("laps.track_name"))
                        .desired_width(180.0),
                )
                .changed();
            let trimmed = name.trim().to_string();
            // A name in use is a replace, and says so: two steps, never one click
            let in_use = self.laps.tracks.find(&trimmed).is_some();
            let save = if in_use {
                components::confirm_button(
                    ui,
                    ("replace_track", file_idx),
                    Kind::Secondary,
                    None,
                    t!("laps.replace_track", name = trimmed.as_str()),
                    t!("laps.replace_track_confirm", name = trimmed.as_str()),
                )
            } else {
                ui.add_enabled(
                    !trimmed.is_empty(),
                    egui::Button::new(t!("laps.save_track")),
                )
                .on_hover_text(t!("laps.save_track_hint"))
                .on_disabled_hover_text(t!("laps.save_track_needs_name"))
                .clicked()
            };
            // Only what the user typed is kept: the track's own name is shown, not stored,
            // so the field follows a track applied from elsewhere (MCP, *Use track*)
            if edited && let Some(log) = self.laps_mut(file_idx) {
                log.save_name = name;
            }
            if save {
                self.save_track(file_idx, &trimmed, in_use);
            }
        });

        if let Some(n) = log.logger_laps {
            let ours = log.table.full_laps().count();
            if n != ours {
                ui.label(
                    egui::RichText::new(t!("laps.logger_count", logger = n, ours = ours)).weak(),
                );
            }
        }
        ui.separator();
        if log.table.full_laps().next().is_some()
            && components::button_sm(
                ui,
                Kind::Secondary,
                Some(icon::CHART_LINE),
                t!("laps.overlay_open"),
            )
            .on_hover_text(t!("laps.overlay_open_hint"))
            .clicked()
        {
            self.open_lap_overlay();
        }
        self.lap_table(ui, file_idx, &log);
    }

    fn reference_combo(&mut self, ui: &mut egui::Ui, file_idx: usize, log: &LogLaps) {
        fn text(r: Reference, letter: &str) -> String {
            match r {
                Reference::Best => t!("laps.ref_best").to_string(),
                Reference::Lap(n) => t!("laps.lap_n", n = n).to_string(),
                Reference::Other { number, .. } => {
                    t!("laps.ref_other", log = letter, n = number).to_string()
                }
            }
        }
        let current = match log.reference {
            Reference::Other { load_id, .. } => self.letter_of_load(file_idx, load_id),
            _ => String::new(),
        };
        let mut chosen = None;
        egui::ComboBox::from_id_salt(("laps_reference", file_idx))
            .selected_text(text(log.reference, &current))
            .show_ui(ui, |ui| {
                // The compared logs' laps are worked out only while the list is open (cached)
                let others = self.other_log_laps(file_idx);
                let mut pick = |ui: &mut egui::Ui, r: Reference, label: String| {
                    if ui.selectable_label(log.reference == r, label).clicked() {
                        chosen = Some(r);
                    }
                };
                pick(ui, Reference::Best, text(Reference::Best, ""));
                for lap in log.table.full_laps() {
                    let r = Reference::Lap(lap.number);
                    pick(
                        ui,
                        r,
                        format!("{} · {}", text(r, ""), crate::laps::fmt_mmssms(lap.time_s)),
                    );
                }
                for other in &others {
                    for (number, time) in &other.laps {
                        let r = Reference::Other {
                            load_id: other.load_id,
                            number: *number,
                        };
                        pick(
                            ui,
                            r,
                            format!(
                                "{} · {}",
                                text(r, other.role.letter()),
                                crate::laps::fmt_mmssms(*time)
                            ),
                        );
                    }
                }
            });
        if let Some(r) = chosen {
            self.set_lap_reference(file_idx, r);
        }
    }

    fn lap_table(&mut self, ui: &mut egui::Ui, file_idx: usize, log: &LogLaps) {
        let table = &log.table;
        let n_sectors = log.splits.len() + 1;
        let best_time = table.best.map(|b| table.laps[b].time_s);
        let mut pick: Option<usize> = None;
        egui::ScrollArea::both().max_height(360.0).show(ui, |ui| {
            egui::Grid::new(("laps_table", file_idx))
                .striped(true)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    ui.strong(t!("laps.col_lap"));
                    ui.strong(t!("laps.col_time"));
                    ui.strong(t!("laps.col_gap"));
                    if n_sectors > 1 {
                        for s in 1..=n_sectors {
                            ui.strong(t!("laps.col_sector", n = s));
                        }
                    }
                    ui.strong("");
                    ui.end_row();

                    for (i, lap) in table.laps.iter().enumerate() {
                        let name = match lap.kind {
                            LapKind::Out => t!("laps.out_lap").to_string(),
                            LapKind::In => t!("laps.in_lap").to_string(),
                            LapKind::Full => lap.number.to_string(),
                        };
                        if lap.kind == LapKind::Full {
                            if ui
                                .link(name)
                                .on_hover_text(t!("laps.show_on_map"))
                                .clicked()
                            {
                                pick = Some(lap.number);
                            }
                        } else {
                            ui.label(egui::RichText::new(name).weak());
                        }
                        let time = crate::laps::fmt_mmssms(lap.time_s);
                        if lap.kind == LapKind::Full {
                            ui.monospace(time);
                        } else {
                            ui.label(egui::RichText::new(time).monospace().weak());
                        }
                        match (lap.kind, best_time) {
                            (LapKind::Full, Some(b)) => {
                                ui.monospace(format!("{:+.3}", lap.time_s - b));
                            }
                            _ => {
                                ui.label("");
                            }
                        }
                        if n_sectors > 1 {
                            for s in 0..n_sectors {
                                sector_cell(
                                    ui,
                                    lap,
                                    s,
                                    table.best_sectors.get(s) == Some(&Some(i)),
                                );
                            }
                        }
                        let mut notes = Vec::new();
                        if Some(i) == table.best {
                            notes.push(format!("{} {}", icon::STAR, t!("laps.best")));
                        }
                        if lap.stopped && lap.kind == LapKind::Full {
                            notes.push(format!("{} {}", icon::STOP, t!("laps.stopped")));
                        }
                        if log.reference == Reference::Lap(lap.number) && lap.kind == LapKind::Full
                        {
                            notes.push(t!("laps.reference_mark").to_string());
                        }
                        ui.label(notes.join("  "));
                        ui.end_row();
                    }

                    if let Some(theory) = table.theoretical {
                        ui.label(egui::RichText::new(t!("laps.theoretical")).weak());
                        ui.monospace(crate::laps::fmt_mmssms(theory));
                        match best_time {
                            Some(b) => ui.monospace(format!("{:+.3}", theory - b)),
                            None => ui.label(""),
                        };
                        ui.end_row();
                    }
                });
        });
        if n_sectors > 1 {
            ui.label(
                egui::RichText::new(format!("{} {}", icon::STAR, t!("laps.best_sector_legend")))
                    .weak(),
            );
        }
        if let Some(number) = pick {
            self.show_lap_on_map(file_idx, number);
        }
    }

    /// Select a lap in the Track Map of the tab showing the file, and put the cursor at its
    /// start. The map is brought on screen: until 4.2.0 the link did nothing to see when the
    /// map was hidden or another tool was open (F6).
    pub(crate) fn show_lap_on_map(&mut self, file_idx: usize, number: usize) {
        let Some(log) = self.laps_of(file_idx) else {
            return;
        };
        let full: Vec<&Lap> = log.table.full_laps().collect();
        let Some(pos) = full.iter().position(|l| l.number == number) else {
            return;
        };
        let (record, time) = (full[pos].start_record, full[pos].start_t);
        self.switch_to_file_tab(file_idx);
        if let Some(tab_idx) = self.active_tab
            && self.tabs[tab_idx].file_index == file_idx
        {
            self.set_active_tool(crate::state::ActiveTool::LogViewer);
            self.hidden_widgets.remove("track_map");
            let tab = &mut self.tabs[tab_idx];
            tab.data_panel_state.visible = true;
            tab.data_panel_state.track_map.selected_lap = Some(pos);
            tab.data_panel_state.track_map.pending_lap = Some(pos);
            tab.cursor_record = Some(record);
            tab.cursor_time = Some(time);
            self.is_playing = false;
        }
    }
}

fn sector_cell(ui: &mut egui::Ui, lap: &Lap, s: usize, best: bool) {
    match lap.sectors.get(s).copied().flatten() {
        Some(time) if best => {
            ui.label(egui::RichText::new(format!("{} {time:.3}", icon::STAR)).monospace());
        }
        Some(time) => {
            ui.monospace(format!("{time:.3}"));
        }
        None => {
            ui.label("–");
        }
    }
}

impl UltraLogApp {
    pub(crate) fn laps_info(&mut self, file_idx: usize) -> LapsInfo {
        let mut notes = Vec::new();
        let Some(log) = self.ensure_laps(file_idx).cloned() else {
            return LapsInfo {
                line: "none".into(),
                laps: Vec::new(),
                best_lap: None,
                theoretical_best_s: None,
                logger_laps: None,
                notes,
            };
        };
        if log.track.is_none() {
            notes.push("The log has no GPS latitude and longitude channels.".into());
        } else if log.gate.is_none() {
            notes.push(
                "No start/finish line: the car never comes back to the same place in the same \
                 direction (a road drive, a single pull or an out-and-back course)."
                    .into(),
            );
        }
        if log.gate_auto {
            notes.push(
                "The line was placed automatically, at the first place the car comes back to; it \
                 may not be the circuit's real start/finish line, so lap times start there."
                    .into(),
            );
        }
        let line = match (&log.saved_track, log.gate_auto, log.gate.is_some()) {
            (Some(name), _, _) => name.clone(),
            (None, true, _) => "auto".into(),
            (None, false, true) => "user".into(),
            _ => "none".into(),
        };
        LapsInfo {
            line,
            laps: log
                .table
                .laps
                .iter()
                .map(|l| LapRow {
                    kind: match l.kind {
                        LapKind::Out => "out",
                        LapKind::Full => "full",
                        LapKind::In => "in",
                    }
                    .into(),
                    number: l.number,
                    start_s: l.start_t,
                    time_s: l.time_s,
                    sectors_s: l.sectors.clone(),
                    stopped: l.stopped,
                })
                .collect(),
            best_lap: log.table.best.map(|b| log.table.laps[b].number),
            theoretical_best_s: log.table.theoretical,
            logger_laps: log.logger_laps,
            notes,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::lap_timing::tests::{circuit, start_gate};
    use crate::parsers::Channel;
    use crate::parsers::generic::{GenericChannel, GenericMeta};
    use crate::parsers::types::{EcuType, Log, Meta};
    use crate::parsers::{ColumnStore, Value};
    use crate::state::{LoadedFile, Tab};

    /// A stadium circuit (GPS 10 Hz in 100 Hz) as a generic log whose time unit was assumed.
    fn circuit_file(laps: usize, slow_lap: Option<i64>) -> LoadedFile {
        let c = circuit(laps, 10.0, 100.0, slow_lap);
        let channel = |name: &str| {
            Channel::Generic(GenericChannel {
                name: name.to_string(),
                unit: String::new(),
            })
        };
        let log = Log {
            meta: Meta::Generic(GenericMeta {
                time_unit_assumed: true,
                ..Default::default()
            }),
            channels: vec![channel("Latitude"), channel("Longitude")],
            columns: ColumnStore::from(
                c.lats
                    .iter()
                    .zip(&c.lons)
                    .map(|(la, lo)| vec![Value::Float(*la), Value::Float(*lo)])
                    .collect::<Vec<_>>(),
            ),
            times: c.times,
        };
        LoadedFile::new("c.csv".into(), "c.csv".into(), EcuType::Generic, log)
    }

    pub(crate) fn app_with_circuit(laps: usize, slow_lap: Option<i64>) -> UltraLogApp {
        let mut app = UltraLogApp::default();
        app.files.push(circuit_file(laps, slow_lap));
        app.tabs.push(Tab::new(0, "c.csv".to_string()));
        app.active_tab = Some(0);
        app
    }

    /// D-6: the file card never works the laps out; it reports what is there.
    #[test]
    fn the_card_line_reports_laps_without_working_them_out() {
        rust_i18n::set_locale("en");
        let mut app = app_with_circuit(3, None);
        assert_eq!(app.laps_line(0), Some(LapsLine::NotWorkedOut));
        assert!(app.laps_of(0).is_none(), "the card worked the laps out");
        app.ensure_laps(0);
        let Some(LapsLine::Laps {
            count,
            best_s,
            track,
            fits,
        }) = app.laps_line(0)
        else {
            panic!("no laps line");
        };
        assert_eq!(count, app.laps_of(0).unwrap().table.full_laps().count());
        assert!(count >= 2 && best_s.is_some());
        assert_eq!((track, fits), (None, None));
        let text = app.laps_line(0).unwrap().text();
        assert!(
            text.starts_with(&format!("Laps: {count} · best ")),
            "{text}"
        );

        app.save_track(0, "Stadium", true);
        let text = app.laps_line(0).unwrap().text();
        assert!(text.ends_with("track Stadium"), "{text}");
        app.open_laps(0);
        assert!(app.laps.open);
    }

    /// D-6: a log whose GPS channels have names UltraLog does not know gets its track from
    /// the two channels the user picks.
    #[test]
    fn picked_gps_channels_give_a_log_its_laps() {
        let mut app = app_with_circuit(3, None);
        for (i, name) in ["Pos N", "Pos E"].into_iter().enumerate() {
            app.files[0].log.channels[i] = Channel::Generic(GenericChannel {
                name: name.to_string(),
                unit: String::new(),
            });
        }
        assert_eq!(app.gps_channels_of(0), None);
        assert_eq!(app.laps_line(0), None);
        assert!(app.ensure_laps(0).unwrap().track.is_none());
        assert!(crate::ui::widgets::track_map::detect_gps_channels(&app).is_none());

        // The same channel twice, or one the log does not have, is refused
        app.set_gps_channels(0, 0, 0);
        app.set_gps_channels(0, 0, 7);
        assert_eq!(app.gps_channels_of(0), None);

        app.set_gps_channels(0, 0, 1);
        assert_eq!(app.gps_channels_of(0), Some((0, 1)));
        let log = app.laps_of(0).unwrap();
        assert!(log.track.is_some() && log.table.full_laps().count() >= 2);
        // The Track Map of the tab finds them too
        assert_eq!(
            crate::ui::widgets::track_map::detect_gps_channels(&app),
            Some((0, 1))
        );
        assert!(matches!(app.laps_line(0), Some(LapsLine::Laps { .. })));

        // A pick can be changed while its track is in use: a wrong pair (here the two
        // swapped) gives another track, and the lap channels are re-made in place
        app.set_lap_channels(0, true).unwrap();
        let channels = app.file_computed_channels[&0].len();
        app.set_gps_channels(0, 1, 0);
        assert_eq!(app.gps_channels_of(0), Some((1, 0)));
        assert_eq!(app.file_computed_channels[&0].len(), channels);
        // And taken back: the log has no GPS channels by name
        app.clear_gps_channels(0);
        assert_eq!(app.gps_channels_of(0), None);
        assert!(app.laps_of(0).unwrap().track.is_none());
        assert_eq!(app.laps_line(0), None);
        assert_eq!(app.file_computed_channels[&0].len(), channels);
        app.set_gps_channels(0, 0, 1);

        // Closing the log drops the pick
        let load_id = app.files[0].load_id;
        app.laps.forget_file(load_id);
        assert!(app.laps.gps_picks.is_empty());
    }

    /// The card of a log with no full lap still names the saved track it fits: that is the
    /// log where applying the saved line helps most.
    #[test]
    fn the_card_names_a_fitting_track_when_there_is_no_lap() {
        let line = LapsLine::Laps {
            count: 0,
            best_s: None,
            track: None,
            fits: Some("Massa".to_string()),
        };
        assert!(line.text().contains("Massa"), "{}", line.text());
        let one = LapsLine::Laps {
            count: 1,
            best_s: Some(61.5),
            track: None,
            fits: None,
        };
        assert!(!one.text().contains("1 laps"), "{}", one.text());
    }

    #[test]
    fn laps_are_found_and_the_delta_is_made_in_place() {
        let mut app = app_with_circuit(3, Some(2));
        let log = app.ensure_laps(0).unwrap().clone();
        assert!(log.gate_auto);
        assert!(log.table.full_laps().count() >= 2);
        assert_eq!(log.splits.len(), 2);

        app.tabs[0].stacked_mode = true;
        app.set_lap_channels(0, true).unwrap();
        // Drawn in a plot, not only listed as a card
        let shown = app.tabs[0].selected_channels.len() - 1;
        assert!(
            app.tabs[0]
                .plot_areas
                .iter()
                .any(|p| p.channel_indices.contains(&shown))
        );
        let base = app.files[0].log.channels.len();
        let delta_idx = app.tabs[0]
            .selected_channels
            .iter()
            .find(|c| c.channel_index >= base)
            .unwrap()
            .channel_index;
        let before = app.get_channel_data_ref(0, delta_idx).to_vec();
        assert_eq!(before.len(), app.files[0].log.times.len());
        assert!(before.iter().any(|v| v.is_finite()));
        assert!(before.iter().any(|v| v.is_nan()));

        // A new reference: same index, still selected, new values
        let other = log
            .table
            .full_laps()
            .map(|l| l.number)
            .find(|n| Some(*n) != log.table.best.map(|b| log.table.laps[b].number))
            .unwrap();
        app.set_lap_reference(0, Reference::Lap(other));
        let after = app.get_channel_data_ref(0, delta_idx).to_vec();
        assert_eq!(app.file_computed_channels[&0].len(), 3);
        assert!(
            app.tabs[0]
                .selected_channels
                .iter()
                .any(|c| c.channel_index == delta_idx)
        );
        assert_ne!(
            before.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            after.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );

        // Hidden: all three gone, from the file and the tab
        app.set_lap_channels(0, false).unwrap();
        assert!(app.file_computed_channels[&0].is_empty());
        assert!(
            app.tabs[0]
                .selected_channels
                .iter()
                .all(|c| c.channel_index < base)
        );
    }

    /// D12: with the chart full, *Show delta* adds nothing and gives the reason; the lap
    /// channels are not made, so the button still says *Show delta*.
    #[test]
    fn show_delta_on_a_full_chart_is_refused_with_the_reason() {
        let mut app = app_with_circuit(3, Some(1));
        app.ensure_laps(0);
        let log_channels = app.files[0].log.channels.len();
        // Fill the single plot with computed channels (the log has too few of its own)
        for i in 0..crate::state::MAX_CHANNELS {
            let template = crate::computed::ComputedChannelTemplate::new(
                format!("C{i}"),
                "1".to_string(),
                String::new(),
                String::new(),
            );
            let mut channel = crate::computed::ComputedChannel::from_template(template);
            channel.cached_data = Some(vec![0.0; app.files[0].log.times.len()]);
            app.file_computed_channels
                .entry(0)
                .or_default()
                .push(channel);
            app.add_computed_to_chart(0, i).unwrap();
        }
        assert_eq!(
            app.tabs[0].selected_channels.len(),
            crate::state::MAX_CHANNELS
        );

        let refused = app.set_lap_channels(0, true);
        assert_eq!(refused, Err(UltraLogApp::plot_full_text()));
        assert!(
            !app.lap_channels_shown(0),
            "the button still says Show delta"
        );
        assert_eq!(
            app.tabs[0].selected_channels.len(),
            crate::state::MAX_CHANNELS
        );
        assert_eq!(
            app.file_computed_channels[&0].len(),
            crate::state::MAX_CHANNELS
        );

        // With room it is added; the switch to stacked plots puts it in a plot area
        app.remove_channel(0);
        app.set_lap_channels(0, true).unwrap();
        assert!(app.lap_channels_shown(0));
        let delta = app.tabs[0].selected_channels.len() - 1;
        assert!(app.tabs[0].selected_channels[delta].channel_index >= log_channels);
        app.tabs[0].place_unplaced_channels();
        assert!(
            app.tabs[0]
                .plot_areas
                .iter()
                .any(|p| p.channel_indices.contains(&delta))
        );
    }

    #[test]
    fn a_time_unit_switch_keeps_the_line_and_fixes_the_delta() {
        let mut app = app_with_circuit(2, None);
        app.ensure_laps(0);
        app.set_lap_gate(
            0,
            Some(start_gate(&crate::lap_timing::Frame::new(39.538, -122.331))),
        );
        let gate = app.laps_of(0).unwrap().gate;
        let lap_s = app.laps_of(0).unwrap().table.lap(1).unwrap().time_s;
        app.set_lap_channels(0, true).unwrap();
        // Read as milliseconds, every "lap" is 35 ms long: no laps and no stale delta
        assert!(app.set_assumed_time_unit(0, crate::state::TimeUnit::Milliseconds));
        let base = app.files[0].log.channels.len();
        assert_eq!(app.laps_of(0).unwrap().gate, gate);
        assert_eq!(app.laps_of(0).unwrap().table.full_laps().count(), 0);
        assert!(app.get_channel_data_ref(0, base).iter().all(|v| v.is_nan()));
        // Back to seconds: the same laps on the same line
        assert!(app.set_assumed_time_unit(0, crate::state::TimeUnit::Seconds));
        let log = app.laps_of(0).unwrap();
        assert_eq!(log.gate, gate);
        assert!((log.table.lap(1).unwrap().time_s - lap_s).abs() < 1e-6);
        let delta = app.get_channel_data_ref(0, base);
        assert!(delta.iter().any(|v| v.is_finite()));
        assert!(
            delta
                .iter()
                .filter(|v| v.is_finite())
                .all(|v| v.abs() < 0.02)
        );
    }

    #[test]
    fn a_saved_track_is_offered_to_the_next_log_of_the_same_track() {
        let mut app = app_with_circuit(2, None);
        app.ensure_laps(0);
        app.save_track(0, "Stadium", true);
        assert_eq!(app.laps.tracks.items.len(), 1);
        assert_eq!(
            app.laps_of(0).unwrap().saved_track.as_deref(),
            Some("Stadium")
        );
        app.files.push(circuit_file(3, None));
        let offered = app.ensure_laps(1).unwrap().offer.clone();
        assert_eq!(offered.as_deref(), Some("Stadium"));
        app.use_saved_track(1, "Stadium");
        let log = app.laps_of(1).unwrap();
        assert_eq!(log.saved_track.as_deref(), Some("Stadium"));
        assert!(log.table.full_laps().count() >= 2);
    }

    /// D10: the Save track name belongs to its log. One shared field put the name typed on
    /// one log on a log from another circuit, where one click replaced that track.
    #[test]
    fn the_save_track_name_is_per_log() {
        let mut app = app_with_circuit(2, None);
        app.files.push(circuit_file(3, None));
        app.ensure_laps(0);
        app.ensure_laps(1);
        app.save_track(0, "Stadium", true);
        // A moved line on log 0 puts its track name back in log 0's field only
        let gate = app.laps_of(0).unwrap().gate.unwrap();
        app.set_lap_gate(0, Some(gate));
        assert_eq!(app.laps_of(0).unwrap().save_name, "Stadium");
        assert_eq!(app.laps_of(1).unwrap().save_name, "");
        // A save clears the typed name, so the field follows the track in use
        app.save_track(0, "Stadium", true);
        assert_eq!(app.laps_of(0).unwrap().save_name, "");

        // A name in use is refused without the second click, and nothing is replaced
        let saved = app
            .laps
            .tracks
            .find("Stadium")
            .map(|t| (t.line, t.path.clone()));
        app.toasts.clear();
        app.save_track(1, "Stadium", false);
        assert_eq!(
            app.laps
                .tracks
                .find("Stadium")
                .map(|t| (t.line, t.path.clone())),
            saved
        );
        assert!(app.last_toast().is_some());
        assert_eq!(app.laps_of(1).unwrap().saved_track, None);
        // A track applied from elsewhere clears a name typed before
        app.laps_mut(1).unwrap().save_name = "Typed".to_string();
        app.use_saved_track(1, "Stadium");
        assert_eq!(app.laps_of(1).unwrap().save_name, "");
    }

    /// D10: saved tracks can be renamed and deleted, and a rename never replaces a track.
    /// H8: a saved track whose line was moved reads "modified" until it is saved or used
    /// again.
    #[test]
    fn a_moved_line_marks_the_saved_track_as_modified() {
        let mut app = app_with_circuit(3, None);
        app.ensure_laps(0);
        app.save_track(0, "Stadium", true);
        assert_eq!(app.laps_of(0).unwrap().modified_track, None);

        let line = app.laps_of(0).unwrap().gate.unwrap();
        app.set_lap_gate(0, Some(line));
        let log = app.laps_of(0).unwrap();
        assert_eq!(log.saved_track, None);
        assert_eq!(log.modified_track.as_deref(), Some("Stadium"));

        app.rename_saved_track("Stadium", "Ring").unwrap();
        assert_eq!(
            app.laps_of(0).unwrap().modified_track.as_deref(),
            Some("Ring")
        );
        app.save_track(0, "Ring", true);
        let log = app.laps_of(0).unwrap();
        assert_eq!(log.saved_track.as_deref(), Some("Ring"));
        assert_eq!(log.modified_track, None);

        app.set_lap_gate(0, Some(line));
        app.use_saved_track(0, "Ring");
        assert_eq!(app.laps_of(0).unwrap().modified_track, None);
        app.set_lap_gate(0, Some(line));
        app.set_lap_gate(0, None);
        assert_eq!(app.laps_of(0).unwrap().modified_track, None);

        // New even splits are a change too
        app.use_saved_track(0, "Ring");
        app.set_lap_sectors(0, 3);
        let log = app.laps_of(0).unwrap();
        assert_eq!(log.saved_track, None);
        assert_eq!(log.modified_track.as_deref(), Some("Ring"));
    }

    /// F6: the lap link brings the Track Map on screen from another tool.
    #[test]
    fn show_lap_on_map_opens_the_map_in_the_log_viewer() {
        let mut app = app_with_circuit(3, None);
        app.ensure_laps(0);
        app.set_active_tool(crate::state::ActiveTool::Histogram);
        app.hidden_widgets.insert("track_map".to_string());
        app.tabs[0].data_panel_state.visible = false;
        let lap = app.laps_of(0).unwrap().table.full_laps().nth(1).unwrap();
        let (number, record) = (lap.number, lap.start_record);

        app.show_lap_on_map(0, number);
        assert!(app.active_tool == crate::state::ActiveTool::LogViewer);
        assert!(!app.hidden_widgets.contains("track_map"));
        assert!(app.tabs[0].data_panel_state.visible);
        assert_eq!(app.tabs[0].data_panel_state.track_map.selected_lap, Some(1));
        assert_eq!(app.tabs[0].cursor_record, Some(record));

        // The map's first draw builds its track and laps; the lap asked for is still chosen
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                use crate::ui::widgets::DataWidget;
                crate::ui::widgets::track_map::TrackMapWidget.render(ui, &mut app);
            });
            out.textures_delta.clear();
        }
        let map = &app.tabs[0].data_panel_state.track_map;
        assert!(map.cache.is_some());
        assert_eq!(map.selected_lap, Some(1));
        assert_eq!(map.pending_lap, None);
    }

    #[test]
    fn saved_tracks_rename_and_delete() {
        let mut app = app_with_circuit(2, None);
        app.ensure_laps(0);
        app.save_track(0, "Stadium", true);
        app.save_track(0, "Other", true);
        assert_eq!(app.laps.tracks.items.len(), 2);

        // A name in use, or no name, is refused and changes nothing
        assert!(app.rename_saved_track("Stadium", "Other").is_err());
        assert!(app.rename_saved_track("Stadium", "  ").is_err());
        assert!(app.rename_saved_track("Missing", "New").is_err());
        assert_eq!(app.laps.tracks.names().len(), 2);
        assert!(app.laps.tracks.find("Stadium").is_some());

        // The log that uses the track follows the new name
        assert_eq!(
            app.laps_of(0).unwrap().saved_track.as_deref(),
            Some("Other")
        );
        app.rename_saved_track("Other", " Ring ").unwrap();
        assert!(app.laps.tracks.find("Other").is_none());
        assert_eq!(app.laps.tracks.find("Ring").unwrap().name, "Ring");
        assert_eq!(app.laps_of(0).unwrap().saved_track.as_deref(), Some("Ring"));

        // Delete: the log keeps its line, without a track name
        let gate = app.laps_of(0).unwrap().gate;
        app.delete_saved_track("Ring").unwrap();
        assert!(app.laps.tracks.find("Ring").is_none());
        let log = app.laps_of(0).unwrap();
        assert_eq!(log.saved_track, None);
        assert_eq!(log.gate, gate);
        assert!(app.delete_saved_track("Ring").is_err());
        assert_eq!(app.laps.tracks.items.len(), 1);
    }

    #[test]
    fn mcp_laps_info_lists_laps_and_notes() {
        let mut app = app_with_circuit(2, None);
        let info = app.laps_info(0);
        assert_eq!(info.line, "auto");
        assert!(info.laps.iter().any(|l| l.kind == "full"));
        assert!(!info.notes.is_empty());
        assert!(info.best_lap.is_some());
    }
    /// F6: with a split placed by hand, a new sector count waits for an answer; with even
    /// splits it is made at once.
    #[test]
    fn a_sector_count_asks_before_it_drops_moved_splits() {
        let mut app = app_with_circuit(3, Some(2));
        let log = app.ensure_laps(0).unwrap().clone();
        assert!(!log.splits_moved);
        assert_eq!(log.sectors, 3);

        // Even splits: nothing to lose
        app.request_lap_sectors(0, 4);
        let log = app.laps_of(0).unwrap().clone();
        assert_eq!(
            (log.sectors, log.splits.len(), log.pending_sectors),
            (4, 3, None)
        );

        // A moved split
        let moved = log.splits[0];
        app.set_lap_split(0, 1, moved);
        let placed = app.laps_of(0).unwrap().splits.clone();
        assert!(app.laps_of(0).unwrap().splits_moved);
        app.request_lap_sectors(0, 2);
        let log = app.laps_of(0).unwrap().clone();
        assert_eq!(log.pending_sectors, Some(2));
        assert_eq!(
            (log.sectors, &log.splits),
            (4, &placed),
            "nothing changed yet"
        );

        // Keep: the request goes, the splits stay
        app.keep_lap_splits(0);
        let log = app.laps_of(0).unwrap().clone();
        assert_eq!((log.pending_sectors, &log.splits), (None, &placed));

        // Confirm: even splits again, and the next change needs no answer
        app.request_lap_sectors(0, 2);
        app.set_lap_sectors(0, 2);
        let log = app.laps_of(0).unwrap().clone();
        assert_eq!((log.sectors, log.splits.len()), (2, 1));
        assert!(!log.splits_moved && log.pending_sectors.is_none());
        app.request_lap_sectors(0, 3);
        assert_eq!(app.laps_of(0).unwrap().sectors, 3);

        // Splits placed again while a count waits: the question is no longer true
        let moved = app.laps_of(0).unwrap().splits[0];
        app.set_lap_split(0, 1, moved);
        app.request_lap_sectors(0, 2);
        assert_eq!(app.laps_of(0).unwrap().pending_sectors, Some(2));
        app.recompute_laps(0, true);
        let log = app.laps_of(0).unwrap();
        assert!(!log.splits_moved && log.pending_sectors.is_none());
    }
}

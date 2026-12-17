//! Lap timing on a start/finish line: crossings, laps, sectors and the delta to a reference lap.
//!
//! Design: `docs/plans/2026-12-16-lap-delta-and-sectors.md` (D1-D10). Everything here is pure:
//! it takes GPS positions in decimal degrees (already through `GpsCoordSpec` and
//! `sanitize_gps_track`), the log's times and its segments (recordings cut at gaps), and works in
//! a local `f64` frame in metres. The old circle gate (`laps::detect_laps`) stays as the Track
//! Map's fallback when no line is found.
//!
//! - **Fixes, not samples (D3).** A GPS updates at 1-25 Hz inside a log of up to 500 Hz and holds
//!   its value; a fix is the first record of each new position.
//! - **A line crossing, interpolated (D1).** A lap ends where the segment between two fixes
//!   crosses the line in its direction, at most 60° off square, 20 s and 300 m after the last
//!   crossing, never across a segment boundary. The time is a cubic Hermite in the speeds at both
//!   fixes (from neighbouring fixes), so a 1 Hz log under braking is not timed at the chord's
//!   average speed.
//! - **Delta by place (D4).** A lap's fixes are projected onto the reference lap's segments with a
//!   forward-only search in a window, so a hairpin cannot snap to the other leg. Off the path the
//!   delta is `NaN` until the car is back on it.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::ops::Range;

const EARTH_RADIUS_M: f64 = 6_378_137.0;
/// Width of a line placed by UltraLog.
pub const DEFAULT_WIDTH_M: f64 = 30.0;
/// A lap is at least this long in time and in distance (D1).
const MIN_LAP_S: f64 = 20.0;
const MIN_LAP_M: f64 = 300.0;
/// cos 60°: a crossing more than 60° off the line's normal is not a lap.
const CROSS_COS: f64 = 0.5;
/// The automatic line (D2).
const AUTO_NEAR_M: f64 = 15.0;
const AUTO_HEADING_COS: f64 = std::f64::consts::FRAC_1_SQRT_2;
const AUTO_MIN_SPEED: f64 = 20.0 / 3.6;
/// A stop: under 5 km/h for 5 s (D7).
const STOP_SPEED: f64 = 5.0 / 3.6;
const STOP_S: f64 = 5.0;
/// The delta search (D4).
const WINDOW_M: f64 = 150.0;
const OFF_PATH_M: f64 = 30.0;
const BACK_ON_M: f64 = 15.0;
/// A saved track matches a log when this share of its fixes is this close to the saved path (D10).
pub const MATCH_SHARE: f64 = 0.8;
const MATCH_NEAR_M: f64 = 20.0;
/// The saved path keeps one point per this many metres.
pub const PATH_STEP_M: f64 = 10.0;

type P = [f64; 2];

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn lerp(a: P, b: P, f: f64) -> P {
    [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
}
fn unit(a: P) -> Option<P> {
    let l = len(a);
    (l > 1e-9).then(|| [a[0] / l, a[1] / l])
}

/// Distance from `q` to the segment `a`-`b`, and the fraction along it of the nearest point.
fn to_segment(q: P, a: P, b: P) -> (f64, f64) {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let f = if l2 > 0.0 {
        (dot(sub(q, a), ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (len(sub(q, lerp(a, b, f))), f)
}

/// A local equirectangular frame in metres (x east, y north), anchored at one point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    lat0: f64,
    lon0: f64,
    kx: f64,
    ky: f64,
}

impl Frame {
    pub fn new(lat0: f64, lon0: f64) -> Self {
        let ky = EARTH_RADIUS_M * PI / 180.0;
        Self {
            lat0,
            lon0,
            kx: ky * lat0.to_radians().cos(),
            ky,
        }
    }

    pub fn to_m(&self, lat: f64, lon: f64) -> P {
        [
            crate::laps::longitude_delta_degrees(self.lon0, lon) * self.kx,
            (lat - self.lat0) * self.ky,
        ]
    }

    pub fn to_deg(&self, p: P) -> (f64, f64) {
        let lon = self.lon0 + p[0] / self.kx;
        let lon = (lon + 180.0).rem_euclid(360.0) - 180.0;
        (self.lat0 + p[1] / self.ky, lon)
    }
}

/// A line across the track: its centre, the direction of travel it counts (degrees clockwise
/// from north) and its width. Stored in degrees so it applies to every log of the track.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub lat: f64,
    pub lon: f64,
    pub heading_deg: f64,
    pub width_m: f64,
}

/// A gate in a frame: centre, unit direction of travel, unit direction along the line.
#[derive(Clone, Copy, Debug)]
struct GateM {
    c: P,
    h: P,
    l: P,
    half: f64,
}

impl Gate {
    /// A line at `p` (frame metres), square to the direction `dir`.
    pub fn at(frame: &Frame, p: P, dir: P, width_m: f64) -> Option<Gate> {
        let d = unit(dir)?;
        let (lat, lon) = frame.to_deg(p);
        Some(Gate {
            lat,
            lon,
            heading_deg: d[0].atan2(d[1]).to_degrees().rem_euclid(360.0),
            width_m,
        })
    }

    fn in_frame(&self, frame: &Frame) -> GateM {
        let th = self.heading_deg.to_radians();
        let h = [th.sin(), th.cos()];
        GateM {
            c: frame.to_m(self.lat, self.lon),
            h,
            l: [h[1], -h[0]],
            half: self.width_m.max(1.0) / 2.0,
        }
    }

    /// The two ends of the line in the frame, for drawing.
    pub fn ends(&self, frame: &Frame) -> (P, P) {
        let g = self.in_frame(frame);
        (
            [g.c[0] - g.l[0] * g.half, g.c[1] - g.l[1] * g.half],
            [g.c[0] + g.l[0] * g.half, g.c[1] + g.l[1] * g.half],
        )
    }

    /// Distance between two gates' centres in metres.
    pub fn distance_m(&self, other: &Gate) -> f64 {
        let f = Frame::new(self.lat, self.lon);
        len(f.to_m(other.lat, other.lon))
    }
}

/// One GPS fix: the first record of a new position.
#[derive(Clone, Copy, Debug)]
pub struct Fix {
    pub record: usize,
    pub t: f64,
    pub p: P,
    /// Distance driven since the start of the run (m).
    pub d: f64,
    /// Speed from the neighbouring fixes (m/s).
    pub v: f64,
}

/// The fixes of a log in one frame, one run per segment (a recording cut at gaps).
#[derive(Clone, Debug)]
pub struct Track {
    pub frame: Frame,
    pub runs: Vec<Vec<Fix>>,
}

impl Track {
    /// The fixes of a log. `frame` is the frame to use (a reference lap of log B uses log A's);
    /// `None` anchors one at the first fix. `None` when the log has fewer than two fixes.
    pub fn new(
        lats: &[f64],
        lons: &[f64],
        times: &[f64],
        segments: &[Range<usize>],
        frame: Option<Frame>,
    ) -> Option<Track> {
        let n = lats.len().min(lons.len()).min(times.len());
        let valid = |i: usize| crate::laps::is_valid_gps_point(lats[i], lons[i]);
        let frame = match frame {
            Some(f) => f,
            None => {
                let i = (0..n).find(|&i| valid(i))?;
                Frame::new(lats[i], lons[i])
            }
        };
        let mut runs = Vec::new();
        for seg in segments {
            let mut run: Vec<Fix> = Vec::new();
            let mut last: Option<(f64, f64)> = None;
            for i in seg.start.min(n)..seg.end.min(n) {
                if !valid(i) || !times[i].is_finite() {
                    continue;
                }
                let pos = (lats[i], lons[i]);
                if last == Some(pos) {
                    continue;
                }
                last = Some(pos);
                let p = frame.to_m(pos.0, pos.1);
                if let Some(prev) = run.last()
                    && times[i] <= prev.t
                {
                    continue;
                }
                let d = run.last().map_or(0.0, |prev| prev.d + len(sub(p, prev.p)));
                run.push(Fix {
                    record: i,
                    t: times[i],
                    p,
                    d,
                    v: f64::NAN,
                });
            }
            for k in 0..run.len() {
                let a = run[k.saturating_sub(1)];
                let b = run[(k + 1).min(run.len() - 1)];
                if b.t > a.t {
                    run[k].v = (b.d - a.d) / (b.t - a.t);
                }
            }
            if run.len() >= 2 {
                runs.push(run);
            }
        }
        (!runs.is_empty()).then_some(Track { frame, runs })
    }

    fn fix_count(&self) -> usize {
        self.runs.iter().map(Vec::len).sum()
    }

    /// A line at the car's position at `record` (the last fix at or before it), square to its
    /// direction of travel there.
    pub fn gate_at_record(&self, record: usize, width_m: f64) -> Option<Gate> {
        // The last run that starts at or before the record
        let run = self.runs.iter().rev().find(|r| r[0].record <= record)?;
        let i = run.partition_point(|f| f.record <= record) - 1;
        let (a, b) = (run[i.saturating_sub(1)], run[(i + 1).min(run.len() - 1)]);
        Gate::at(&self.frame, run[i].p, sub(b.p, a.p), width_m)
    }

    /// The line UltraLog would put at the point of the track nearest `p`, square to the track
    /// there. Used when the user drags a line.
    pub fn gate_near(&self, p: P, width_m: f64) -> Option<Gate> {
        let mut best: Option<(f64, P, P)> = None;
        for run in &self.runs {
            for w in run.windows(2) {
                let (dist, f) = to_segment(p, w[0].p, w[1].p);
                if best.is_none_or(|b| dist < b.0) {
                    best = Some((dist, lerp(w[0].p, w[1].p, f), sub(w[1].p, w[0].p)));
                }
            }
        }
        let (_, at, dir) = best?;
        Gate::at(&self.frame, at, dir, width_m)
    }
}

/// Where a run crosses a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    pub run: usize,
    /// The fix before the crossing.
    pub fix: usize,
    pub t: f64,
    /// Distance driven since the start of the run (m).
    pub d: f64,
    pub p: P,
}

/// The time at a fraction `frac` of the chord between two fixes: a cubic Hermite in the speeds
/// at both ends, limited so the curve keeps moving forward; linear when a speed is unknown.
fn time_along(a: &Fix, b: &Fix, frac: f64) -> f64 {
    let dt = b.t - a.t;
    let l = len(sub(b.p, a.p));
    if !(a.v.is_finite() && b.v.is_finite()) || l <= 0.0 || dt <= 0.0 {
        return a.t + frac * dt;
    }
    // Slopes in chord lengths per unit time fraction; 0..3 keeps the cubic monotone
    let m0 = (a.v * dt / l).clamp(0.0, 3.0);
    let m1 = (b.v * dt / l).clamp(0.0, 3.0);
    let pos = |s: f64| {
        let (s2, s3) = (s * s, s * s * s);
        (s3 - 2.0 * s2 + s) * m0 + (-2.0 * s3 + 3.0 * s2) + (s3 - s2) * m1
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if pos(mid) < frac {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    a.t + 0.5 * (lo + hi) * dt
}

fn cross(g: &GateM, a: &Fix, b: &Fix) -> Option<(f64, P)> {
    let s0 = dot(sub(a.p, g.c), g.h);
    let s1 = dot(sub(b.p, g.c), g.h);
    if !(s0 < 0.0 && s1 >= 0.0) {
        return None;
    }
    let dir = unit(sub(b.p, a.p))?;
    if dot(dir, g.h) < CROSS_COS {
        return None;
    }
    let frac = -s0 / (s1 - s0);
    let q = lerp(a.p, b.p, frac);
    (dot(sub(q, g.c), g.l).abs() <= g.half).then_some((frac, q))
}

/// Every crossing of `gate` in its direction, in time order. No lap rules applied.
pub fn crossings(track: &Track, gate: &Gate) -> Vec<Crossing> {
    let g = gate.in_frame(&track.frame);
    let mut out = Vec::new();
    for (r, run) in track.runs.iter().enumerate() {
        for (i, w) in run.windows(2).enumerate() {
            if let Some((frac, p)) = cross(&g, &w[0], &w[1]) {
                out.push(Crossing {
                    run: r,
                    fix: i,
                    t: time_along(&w[0], &w[1], frac),
                    d: w[0].d + frac * (w[1].d - w[0].d),
                    p,
                });
            }
        }
    }
    out
}

/// What part of a run a lap is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LapKind {
    /// Before the first crossing of a run
    Out,
    Full,
    /// After the last crossing of a run
    In,
}

/// One lap, or an out lap or in lap.
#[derive(Clone, Debug)]
pub struct Lap {
    pub kind: LapKind,
    /// 1, 2, ... for full laps in the log; 0 for out and in laps.
    pub number: usize,
    pub run: usize,
    pub start_t: f64,
    pub end_t: f64,
    pub start_d: f64,
    pub end_d: f64,
    pub start_p: P,
    pub end_p: P,
    pub start_record: usize,
    pub end_record: usize,
    pub time_s: f64,
    /// Sector times; `None` where a split was not crossed. Empty for out and in laps.
    pub sectors: Vec<Option<f64>>,
    /// The car stopped during the lap (under 5 km/h for 5 s): never the best lap.
    pub stopped: bool,
}

impl Lap {
    /// Whether the lap can be the best lap or give a best sector.
    pub fn counts(&self) -> bool {
        self.kind == LapKind::Full && !self.stopped
    }
}

/// The laps of a log on one line and its splits.
#[derive(Clone, Debug, Default)]
pub struct LapTable {
    pub laps: Vec<Lap>,
    /// Index in `laps` of the best lap.
    pub best: Option<usize>,
    /// Per sector, the index in `laps` of the lap with the best time.
    pub best_sectors: Vec<Option<usize>>,
    /// The sum of the best sectors, when every sector has one.
    pub theoretical: Option<f64>,
}

impl LapTable {
    pub fn full_laps(&self) -> impl Iterator<Item = &Lap> {
        self.laps.iter().filter(|l| l.kind == LapKind::Full)
    }

    /// The full lap with this number.
    pub fn lap(&self, number: usize) -> Option<&Lap> {
        self.full_laps().find(|l| l.number == number)
    }
}

fn stopped(run: &[Fix], t0: f64, t1: f64) -> bool {
    let mut still = 0.0;
    for w in run.windows(2) {
        if w[1].t <= t0 || w[0].t >= t1 {
            continue;
        }
        let dt = w[1].t - w[0].t;
        if dt > 0.0 && (w[1].d - w[0].d) / dt < STOP_SPEED {
            still += dt;
            if still >= STOP_S {
                return true;
            }
        } else {
            still = 0.0;
        }
    }
    false
}

/// Crossings that count as lap ends: in order, at least 20 s and 300 m after the last one of the
/// same run.
fn lap_crossings(track: &Track, gate: &Gate) -> Vec<Crossing> {
    let mut kept: Vec<Crossing> = Vec::new();
    for c in crossings(track, gate) {
        if let Some(prev) = kept.last()
            && prev.run == c.run
            && (c.t - prev.t < MIN_LAP_S || c.d - prev.d < MIN_LAP_M)
        {
            continue;
        }
        kept.push(c);
    }
    kept
}

/// The laps of `track` on `gate`, with a sector per split (`splits` in track order).
pub fn laps(track: &Track, gate: &Gate, splits: &[Gate]) -> LapTable {
    let ends = lap_crossings(track, gate);
    let split_crossings: Vec<Vec<Crossing>> = splits.iter().map(|s| crossings(track, s)).collect();
    let mut table = LapTable::default();
    let mut number = 0;
    for (r, run) in track.runs.iter().enumerate() {
        let here: Vec<&Crossing> = ends.iter().filter(|c| c.run == r).collect();
        let (Some(first), Some(last)) = (here.first(), here.last()) else {
            continue;
        };
        let (start, end) = (run[0], run[run.len() - 1]);
        let mk = |kind, number, a: (f64, f64, P, usize), b: (f64, f64, P, usize)| Lap {
            kind,
            number,
            run: r,
            start_t: a.0,
            end_t: b.0,
            start_d: a.1,
            end_d: b.1,
            start_p: a.2,
            end_p: b.2,
            start_record: a.3,
            end_record: b.3,
            time_s: b.0 - a.0,
            sectors: Vec::new(),
            stopped: stopped(run, a.0, b.0),
        };
        let at = |c: &Crossing| (c.t, c.d, c.p, run[c.fix + 1].record);
        if first.t > start.t {
            table.laps.push(mk(
                LapKind::Out,
                0,
                (start.t, start.d, start.p, start.record),
                at(first),
            ));
        }
        for w in here.windows(2) {
            number += 1;
            let mut lap = mk(LapKind::Full, number, at(w[0]), at(w[1]));
            let mut prev = w[0].t;
            let mut missing = false;
            for sc in &split_crossings {
                let hit = sc
                    .iter()
                    .find(|c| c.run == r && c.t > prev && c.t < w[1].t)
                    .filter(|_| !missing);
                match hit {
                    Some(c) => {
                        lap.sectors.push(Some(c.t - prev));
                        prev = c.t;
                    }
                    None => {
                        lap.sectors.push(None);
                        missing = true;
                    }
                }
            }
            lap.sectors.push((!missing).then_some(w[1].t - prev));
            table.laps.push(lap);
        }
        if end.t > last.t {
            table.laps.push(mk(
                LapKind::In,
                0,
                at(last),
                (end.t, end.d, end.p, end.record),
            ));
        }
    }

    table.best = table
        .laps
        .iter()
        .enumerate()
        .filter(|(_, l)| l.counts())
        .min_by(|a, b| a.1.time_s.total_cmp(&b.1.time_s))
        .map(|(i, _)| i);
    let n_sectors = splits.len() + 1;
    table.best_sectors = (0..n_sectors)
        .map(|s| {
            table
                .laps
                .iter()
                .enumerate()
                .filter(|(_, l)| l.counts())
                .filter_map(|(i, l)| l.sectors.get(s).copied().flatten().map(|t| (i, t)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        })
        .collect();
    if n_sectors > 1 {
        table.theoretical = table
            .best_sectors
            .iter()
            .enumerate()
            .map(|(s, b)| b.and_then(|i| table.laps[i].sectors[s]))
            .sum::<Option<f64>>();
    }
    table
}

/// The splits in the order a lap crosses them after the line, so moving the line or a split never
/// leaves a split searched for before the one it follows. A split no lap crosses goes last.
pub fn order_splits(track: &Track, gate: &Gate, splits: &[Gate]) -> Vec<Gate> {
    let plain = laps(track, gate, &[]);
    let Some(lap) = plain
        .best
        .map(|b| &plain.laps[b])
        .or_else(|| plain.full_laps().next())
    else {
        return splits.to_vec();
    };
    let mut keyed: Vec<(f64, Gate)> = splits
        .iter()
        .map(|s| {
            let t = crossings(track, s)
                .into_iter()
                .find(|c| c.run == lap.run && c.t > lap.start_t && c.t < lap.end_t)
                .map_or(f64::INFINITY, |c| c.t);
            (t, *s)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    keyed.into_iter().map(|(_, s)| s).collect()
}

/// Whether much of a lap is driven twice in opposite directions (out and back on one road, as
/// on a hill climb's return): such a loop is not a circuit lap.
fn doubles_back(track: &Track, lap: &Lap) -> bool {
    let run = &track.runs[lap.run];
    let fixes: Vec<&Fix> = run
        .iter()
        .filter(|f| f.t >= lap.start_t && f.t <= lap.end_t)
        .collect();
    if fixes.len() < 3 {
        return false;
    }
    let grid = SegGrid::new(fixes.windows(2).map(|w| (w[0].p, w[1].p)).collect());
    let (mut back, mut total) = (0.0, 0.0);
    for w in fixes.windows(2) {
        let step = w[1].d - w[0].d;
        total += step;
        let Some(dir) = unit(sub(w[1].p, w[0].p)) else {
            continue;
        };
        let found = grid.near(w[0].p, AUTO_NEAR_M).any(|k| {
            let (a, b) = grid.segs[k];
            let (dist, _) = to_segment(w[0].p, a, b);
            dist <= AUTO_NEAR_M
                && (fixes[k].t - w[0].t).abs() >= MIN_LAP_S
                && unit(sub(b, a)).is_some_and(|d| dot(d, dir) < -AUTO_HEADING_COS)
        });
        if found {
            back += step;
        }
    }
    total > 0.0 && back / total > 0.3
}

/// A grid of segments for nearness queries.
struct SegGrid {
    cell: f64,
    segs: Vec<(P, P)>,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl SegGrid {
    const CELL_M: f64 = 30.0;

    fn new(segs: Vec<(P, P)>) -> Self {
        let mut g = SegGrid {
            cell: Self::CELL_M,
            segs: Vec::new(),
            cells: HashMap::new(),
        };
        for (a, b) in segs {
            g.push(a, b);
        }
        g
    }

    fn key(&self, x: f64, y: f64) -> (i64, i64) {
        (
            (x / self.cell).floor() as i64,
            (y / self.cell).floor() as i64,
        )
    }

    fn push(&mut self, a: P, b: P) {
        let k = self.segs.len();
        self.segs.push((a, b));
        let (x0, y0) = self.key(a[0].min(b[0]), a[1].min(b[1]));
        let (x1, y1) = self.key(a[0].max(b[0]), a[1].max(b[1]));
        // A segment over a gap or a jump can be long; do not fill thousands of cells for it
        if (x1 - x0 + 1) * (y1 - y0 + 1) > 400 {
            return;
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                self.cells.entry((x, y)).or_default().push(k);
            }
        }
    }

    /// Segments in the cells within `r` of `p` (a superset; test the distance).
    fn near(&self, p: P, r: f64) -> impl Iterator<Item = usize> + '_ {
        let (x0, y0) = self.key(p[0] - r, p[1] - r);
        let (x1, y1) = self.key(p[0] + r, p[1] + r);
        let mut out: Vec<usize> = (x0..=x1)
            .flat_map(|x| (y0..=y1).map(move |y| (x, y)))
            .filter_map(|c| self.cells.get(&c))
            .flatten()
            .copied()
            .collect();
        out.sort_unstable();
        out.dedup();
        out.into_iter()
    }
}

/// The line UltraLog places (D2): at the first place the car comes back to, moving, in the same
/// direction, after 20 s and 300 m, square to the direction of travel. `None` for a road drive, a
/// pull, a car parked in the pits, or a course driven out and back (no lap is a circuit lap).
pub fn auto_gate(track: &Track) -> Option<Gate> {
    // Every fix in time order with a distance that runs on across runs
    let mut all: Vec<(Fix, bool)> = Vec::with_capacity(track.fix_count());
    let mut offset = 0.0;
    for run in &track.runs {
        for (k, f) in run.iter().enumerate() {
            let mut f = *f;
            f.d += offset;
            all.push((f, k + 1 < run.len()));
        }
        offset = all.last().map_or(0.0, |f| f.0.d);
    }
    let mut grid = SegGrid::new(Vec::new());
    let mut seg_from: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut tried: Vec<P> = Vec::new();
    for q in 1..all.len().saturating_sub(1) {
        let (fq, has_next) = all[q];
        // Segments that ended 20 s and 300 m before this fix may be come back to
        while next + 1 < all.len()
            && all[next + 1].0.t <= fq.t - MIN_LAP_S
            && all[next + 1].0.d <= fq.d - MIN_LAP_M
        {
            if all[next].1 {
                grid.push(all[next].0.p, all[next + 1].0.p);
                seg_from.push(next);
            }
            next += 1;
        }
        let moving = fq.v >= AUTO_MIN_SPEED;
        if !has_next || !moving || !all[q - 1].1 {
            continue;
        }
        let Some(dir) = unit(sub(all[q + 1].0.p, all[q - 1].0.p)) else {
            continue;
        };
        let hit = grid.near(fq.p, AUTO_NEAR_M).any(|k| {
            let (a, b) = grid.segs[k];
            let (fa, fb) = (all[seg_from[k]].0, all[seg_from[k] + 1].0);
            let speed = (fb.d - fa.d) / (fb.t - fa.t).max(1e-9);
            to_segment(fq.p, a, b).0 <= AUTO_NEAR_M
                && speed >= AUTO_MIN_SPEED
                && unit(sub(b, a)).is_some_and(|d| dot(d, dir) >= AUTO_HEADING_COS)
        });
        if !hit || tried.iter().any(|t| len(sub(*t, fq.p)) < 2.0 * MIN_LAP_M) {
            continue;
        }
        let gate = Gate::at(&track.frame, fq.p, dir, DEFAULT_WIDTH_M)?;
        let table = laps(track, &gate, &[]);
        if table
            .full_laps()
            .any(|l| l.counts() && !doubles_back(track, l))
        {
            return Some(gate);
        }
        // An out-and-back or a queue: try the next place far from this one, a few times
        tried.push(fq.p);
        if tried.len() >= 5 {
            return None;
        }
    }
    None
}

/// The path of the reference lap, in the frame of the track it came from.
#[derive(Clone, Debug)]
pub struct RefPath {
    pts: Vec<P>,
    /// Time since the start of the lap at each point.
    tau: Vec<f64>,
    /// Distance along the lap at each point.
    dist: Vec<f64>,
    pub time_s: f64,
    pub length_m: f64,
}

impl RefPath {
    /// The path of `lap` (a full lap of `track`).
    pub fn from_lap(track: &Track, lap: &Lap) -> Option<RefPath> {
        let run = track.runs.get(lap.run)?;
        let mut pts = vec![lap.start_p];
        let mut tau = vec![0.0];
        let mut dist = vec![0.0];
        for f in run.iter().filter(|f| f.t > lap.start_t && f.t < lap.end_t) {
            pts.push(f.p);
            tau.push(f.t - lap.start_t);
            dist.push(f.d - lap.start_d);
        }
        pts.push(lap.end_p);
        tau.push(lap.time_s);
        dist.push(lap.end_d - lap.start_d);
        let length_m = *dist.last()?;
        (pts.len() >= 2 && length_m > 0.0).then_some(RefPath {
            pts,
            tau,
            dist,
            time_s: lap.time_s,
            length_m,
        })
    }

    /// The nearest point on segments `from..` within `max_d` of distance, as (segment, fraction,
    /// distance off the path).
    fn search(&self, q: P, from: usize, until_d: f64, dir: Option<P>) -> Option<(usize, f64, f64)> {
        let mut best: Option<(usize, f64, f64)> = None;
        for k in from..self.pts.len() - 1 {
            if self.dist[k] > until_d {
                break;
            }
            let (a, b) = (self.pts[k], self.pts[k + 1]);
            if let Some(d) = dir
                && unit(sub(b, a)).is_some_and(|s| dot(s, d) < CROSS_COS)
            {
                continue;
            }
            let (off, f) = to_segment(q, a, b);
            if best.is_none_or(|b| off < b.2) {
                best = Some((k, f, off));
            }
        }
        best
    }

    fn at(&self, k: usize, f: f64) -> (f64, f64) {
        (
            self.tau[k] + f * (self.tau[k + 1] - self.tau[k]),
            (self.dist[k] + f * (self.dist[k + 1] - self.dist[k])).clamp(0.0, self.length_m),
        )
    }

    /// Points every `step_m` metres along the path, in degrees, for a saved track.
    pub fn thinned(&self, frame: &Frame, step_m: f64) -> Vec<(f64, f64)> {
        let mut out = vec![frame.to_deg(self.pts[0])];
        let mut next = step_m;
        for k in 0..self.pts.len() - 1 {
            let (d0, d1) = (self.dist[k], self.dist[k + 1]);
            while next <= d1 && d1 > d0 {
                out.push(frame.to_deg(lerp(self.pts[k], self.pts[k + 1], (next - d0) / (d1 - d0))));
                next += step_m;
            }
        }
        out
    }

    /// `n - 1` splits that cut the lap into `n` sectors of equal distance.
    pub fn even_splits(&self, frame: &Frame, n: usize) -> Vec<Gate> {
        (1..n.max(1))
            .filter_map(|i| {
                let target = self.length_m * i as f64 / n as f64;
                let k = self.dist.windows(2).position(|w| w[1] >= target)?;
                let (d0, d1) = (self.dist[k], self.dist[k + 1]);
                let f = if d1 > d0 {
                    (target - d0) / (d1 - d0)
                } else {
                    0.0
                };
                let (a, b) = (self.pts[k], self.pts[k + 1]);
                Gate::at(frame, lerp(a, b, f), sub(b, a), DEFAULT_WIDTH_M)
            })
            .collect()
    }
}

/// Time gained or lost along one lap: at each point, seconds behind (+) or ahead (-) of the
/// reference at the same place, and the distance along the reference.
#[derive(Clone, Debug, Default)]
pub struct LapSeries {
    pub t: Vec<f64>,
    pub delta: Vec<f64>,
    pub dist: Vec<f64>,
}

/// The delta of `lap` (a full lap of `track`) to `reference` (in the same frame).
pub fn delta_series(track: &Track, lap: &Lap, reference: &RefPath) -> LapSeries {
    let mut s = LapSeries::default();
    s.t.push(lap.start_t);
    s.delta.push(0.0);
    s.dist.push(0.0);
    let run = &track.runs[lap.run];
    let inside: Vec<usize> = (0..run.len())
        .filter(|&k| run[k].t > lap.start_t && run[k].t < lap.end_t)
        .collect();
    let (mut seg, mut last_d, mut lost) = (0usize, 0.0f64, false);
    for &k in &inside {
        let f = run[k];
        let dir = unit(sub(
            run[(k + 1).min(run.len() - 1)].p,
            run[k.saturating_sub(1)].p,
        ));
        let found = if lost {
            reference
                .search(f.p, 0, f64::INFINITY, dir)
                .filter(|m| m.2 <= BACK_ON_M)
        } else {
            reference
                .search(f.p, seg, last_d + WINDOW_M, None)
                .filter(|m| m.2 <= OFF_PATH_M)
        };
        s.t.push(f.t);
        match found {
            Some((k2, frac, _)) => {
                let (tau, d) = reference.at(k2, frac);
                seg = k2;
                last_d = d;
                lost = false;
                s.delta.push(f.t - lap.start_t - tau);
                s.dist.push(d);
            }
            None => {
                lost = true;
                s.delta.push(f64::NAN);
                s.dist.push(f64::NAN);
            }
        }
    }
    s.t.push(lap.end_t);
    s.delta.push(lap.time_s - reference.time_s);
    s.dist.push(reference.length_m);
    s
}

/// The three lap channels, one value per record; `NaN` outside full laps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LapColumns {
    pub delta: Vec<f64>,
    pub distance: Vec<f64>,
    pub number: Vec<f64>,
}

/// Interpolate `series` in time at each record of `times` inside the lap.
fn fill(times: &[f64], lap: &Lap, series: &LapSeries, cols: &mut LapColumns) {
    let first = times.partition_point(|&t| t < lap.start_t);
    let mut j = 0;
    for (r, &t) in times.iter().enumerate().skip(first) {
        if t > lap.end_t {
            break;
        }
        let (delta, dist) = interp(series, t, &mut j);
        cols.delta[r] = delta;
        cols.distance[r] = dist;
        cols.number[r] = lap.number as f64;
    }
}

/// One lap over the reference lap's distance: for each record of the lap, the distance along
/// the reference at the same place, a channel's value and the delta. Two laps traced against the
/// same reference share their X axis (the lap overlay); `NaN` distance where the car was off the
/// reference path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LapTrace {
    pub record: Vec<usize>,
    pub dist: Vec<f64>,
    pub value: Vec<f64>,
    pub delta: Vec<f64>,
}

impl LapTrace {
    /// The record nearest distance `d` (the overlay's click puts the cursor there).
    pub fn record_at(&self, d: f64) -> Option<usize> {
        self.dist
            .iter()
            .enumerate()
            .filter(|(_, x)| x.is_finite())
            .min_by(|a, b| (a.1 - d).abs().total_cmp(&(b.1 - d).abs()))
            .map(|(i, _)| self.record[i])
    }
}

/// Trace `lap` (a full lap of `track`) against `reference`, with `values` (one per record).
pub fn lap_trace(
    times: &[f64],
    values: &[f64],
    track: &Track,
    lap: &Lap,
    reference: &RefPath,
) -> LapTrace {
    let series = delta_series(track, lap, reference);
    let mut out = LapTrace::default();
    let first = times.partition_point(|&t| t < lap.start_t);
    let mut j = 0;
    for (r, &t) in times.iter().enumerate().skip(first) {
        if t > lap.end_t {
            break;
        }
        let (delta, dist) = interp(&series, t, &mut j);
        out.record.push(r);
        out.dist.push(dist);
        out.delta.push(delta);
        out.value.push(values.get(r).copied().unwrap_or(f64::NAN));
    }
    out
}

/// The delta and distance of `series` at time `t`; `j` moves forward between calls.
fn interp(series: &LapSeries, t: f64, j: &mut usize) -> (f64, f64) {
    while *j + 2 < series.t.len() && series.t[*j + 1] < t {
        *j += 1;
    }
    let k = *j;
    let (t0, t1) = (series.t[k], series.t[k + 1]);
    let f = if t1 > t0 {
        ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (
        series.delta[k] + f * (series.delta[k + 1] - series.delta[k]),
        series.dist[k] + f * (series.dist[k + 1] - series.dist[k]),
    )
}

/// The lap channels of a log: every full lap of `table` against `reference`.
pub fn lap_columns(
    times: &[f64],
    track: &Track,
    table: &LapTable,
    reference: Option<&RefPath>,
) -> LapColumns {
    let n = times.len();
    let mut cols = LapColumns {
        delta: vec![f64::NAN; n],
        distance: vec![f64::NAN; n],
        number: vec![f64::NAN; n],
    };
    for lap in table.full_laps() {
        let series = match reference {
            Some(r) => delta_series(track, lap, r),
            None => LapSeries {
                t: vec![lap.start_t, lap.end_t],
                delta: vec![f64::NAN; 2],
                dist: vec![f64::NAN; 2],
            },
        };
        fill(times, lap, &series, &mut cols);
    }
    cols
}

/// The share of a log's fixes within 20 m of a saved path (degrees), 0..1.
pub fn path_match(track: &Track, path: &[(f64, f64)]) -> f64 {
    if path.len() < 2 {
        return 0.0;
    }
    let pts: Vec<P> = path
        .iter()
        .map(|&(la, lo)| track.frame.to_m(la, lo))
        .collect();
    let grid = SegGrid::new(pts.windows(2).map(|w| (w[0], w[1])).collect());
    let (mut near, mut total) = (0usize, 0usize);
    for f in track.runs.iter().flatten() {
        total += 1;
        if grid.near(f.p, MATCH_NEAR_M).any(|k| {
            let (a, b) = grid.segs[k];
            to_segment(f.p, a, b).0 <= MATCH_NEAR_M
        }) {
            near += 1;
        }
    }
    if total == 0 {
        0.0
    } else {
        near as f64 / total as f64
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
pub(crate) mod tests {
    use super::*;

    /// A stadium circuit: two 400 m straights joined by two half circles of 60 m. The start line
    /// is in the middle of the first straight (s = 0), heading east.
    pub(crate) struct Circuit {
        pub lats: Vec<f64>,
        pub lons: Vec<f64>,
        pub times: Vec<f64>,
        /// True times the car crossed s = k * length
        pub truth: Vec<f64>,
        pub frame: Frame,
    }

    const STRAIGHT: f64 = 400.0;
    const RADIUS: f64 = 60.0;

    pub(crate) fn length() -> f64 {
        2.0 * STRAIGHT + 2.0 * PI * RADIUS
    }

    /// Position on the circuit at path distance `s` (metres, any value).
    pub(crate) fn position(s: f64) -> P {
        let l = length();
        let mut s = s.rem_euclid(l);
        let half = STRAIGHT / 2.0;
        // Bottom straight: from x=-200 to x=200 at y=0, starting at x=0
        if s < half {
            return [s, 0.0];
        }
        s -= half;
        let arc = PI * RADIUS;
        if s < arc {
            let a = -PI / 2.0 + s / RADIUS;
            return [half + RADIUS * a.cos(), RADIUS + RADIUS * a.sin()];
        }
        s -= arc;
        if s < STRAIGHT {
            return [half - s, 2.0 * RADIUS];
        }
        s -= STRAIGHT;
        if s < arc {
            let a = PI / 2.0 + s / RADIUS;
            return [-half + RADIUS * a.cos(), RADIUS + RADIUS * a.sin()];
        }
        s -= arc;
        [-half + s, 0.0]
    }

    /// Speed at path distance `s` on lap `lap` (0 is the out lap).
    fn speed(s: f64, lap: i64, slow_lap: Option<i64>) -> f64 {
        let l = length();
        let local = s.rem_euclid(l);
        let half = STRAIGHT / 2.0;
        let in_corner = (half..half + PI * RADIUS).contains(&local)
            || (half + PI * RADIUS + STRAIGHT..l - half).contains(&local);
        let mut v = if in_corner { 20.0 } else { 40.0 };
        // The slow lap loses about 0.5 s in the first corner
        if Some(lap) == slow_lap && (half..half + PI * RADIUS).contains(&local) {
            v = 20.0 * PI * RADIUS / (PI * RADIUS + 0.5 * 20.0);
        }
        v
    }

    /// The car starts 200 m before the line, drives `laps` laps and 150 m more.
    pub(crate) fn circuit(laps: usize, gps_hz: f64, log_hz: f64, slow_lap: Option<i64>) -> Circuit {
        let l = length();
        let frame = Frame::new(39.538, -122.331);
        let dt = 1e-4;
        let (mut s, mut t) = (-200.0_f64, 0.0_f64);
        let end_s = laps as f64 * l + 150.0;
        let mut truth = Vec::new();
        let mut gps: Vec<(f64, f64, f64)> = Vec::new();
        let mut next_gps = 0.0;
        let mut next_mark = 0.0;
        while s < end_s {
            if t >= next_gps {
                let (la, lo) = frame.to_deg(position(s));
                gps.push((t, la, lo));
                next_gps += 1.0 / gps_hz;
            }
            let lap = (s / l).floor() as i64 + 1;
            let v = speed(s, lap, slow_lap);
            let s2 = s + v * dt;
            if s < next_mark && s2 >= next_mark {
                truth.push(t + (next_mark - s) / v);
                next_mark += l;
            }
            s = s2;
            t += dt;
        }
        let (mut lats, mut lons, mut times) = (Vec::new(), Vec::new(), Vec::new());
        let mut g = 0;
        let mut rt = 0.0;
        while rt < t {
            while g + 1 < gps.len() && gps[g + 1].0 <= rt {
                g += 1;
            }
            lats.push(gps[g].1);
            lons.push(gps[g].2);
            times.push(rt);
            rt += 1.0 / log_hz;
        }
        Circuit {
            lats,
            lons,
            times,
            truth,
            frame,
        }
    }

    pub(crate) fn start_gate(frame: &Frame) -> Gate {
        Gate::at(frame, [0.0, 0.0], [1.0, 0.0], DEFAULT_WIDTH_M).unwrap()
    }

    fn track_of(c: &Circuit) -> Track {
        Track::new(
            &c.lats,
            &c.lons,
            &c.times,
            &[0..c.times.len()],
            Some(c.frame),
        )
        .unwrap()
    }

    #[test]
    fn frame_round_trips() {
        let f = Frame::new(39.5, -122.3);
        let (la, lo) = f.to_deg([123.0, -45.0]);
        let p = f.to_m(la, lo);
        assert!((p[0] - 123.0).abs() < 1e-6 && (p[1] + 45.0).abs() < 1e-6);
    }

    #[test]
    fn lap_times_at_10_hz_are_within_10_ms() {
        let c = circuit(5, 10.0, 100.0, None);
        let track = track_of(&c);
        let table = laps(&track, &start_gate(&c.frame), &[]);
        let full: Vec<&Lap> = table.full_laps().collect();
        assert_eq!(full.len(), 5);
        for (i, lap) in full.iter().enumerate() {
            let truth = c.truth[i + 1] - c.truth[i];
            assert!(
                (lap.time_s - truth).abs() < 0.01,
                "lap {} {} vs {}",
                i + 1,
                lap.time_s,
                truth
            );
        }
        assert_eq!(table.laps.first().unwrap().kind, LapKind::Out);
        assert_eq!(table.laps.last().unwrap().kind, LapKind::In);
    }

    #[test]
    fn lap_times_at_1_hz_are_within_a_tenth() {
        let c = circuit(4, 1.0, 100.0, None);
        let track = track_of(&c);
        let table = laps(&track, &start_gate(&c.frame), &[]);
        let full: Vec<&Lap> = table.full_laps().collect();
        assert_eq!(full.len(), 4);
        for (i, lap) in full.iter().enumerate() {
            let truth = c.truth[i + 1] - c.truth[i];
            assert!(
                (lap.time_s - truth).abs() < 0.1,
                "{} vs {truth}",
                lap.time_s
            );
        }
    }

    #[test]
    fn a_slow_corner_shows_in_the_delta_and_stays() {
        let c = circuit(3, 10.0, 100.0, Some(2));
        let track = track_of(&c);
        let table = laps(&track, &start_gate(&c.frame), &[]);
        let best = &table.laps[table.best.unwrap()];
        assert_ne!(best.number, 2);
        let reference = RefPath::from_lap(&track, best).unwrap();
        let slow = table.lap(2).unwrap();
        assert!((slow.time_s - best.time_s - 0.5).abs() < 0.05);
        let s = delta_series(&track, slow, &reference);
        let at = |d: f64| {
            let k = s.dist.iter().position(|&x| x >= d).unwrap();
            s.delta[k]
        };
        // Before the corner: level; after it, 0.5 s behind until the line
        assert!(at(100.0).abs() < 0.02, "{}", at(100.0));
        let after = 200.0 + PI * RADIUS + 50.0;
        assert!((at(after) - 0.5).abs() < 0.05, "{}", at(after));
        assert!((at(length() - 50.0) - 0.5).abs() < 0.05);
        assert!((s.delta.last().unwrap() - (slow.time_s - best.time_s)).abs() < 1e-9);
        // The reference against itself is zero everywhere
        let own = delta_series(&track, best, &reference);
        assert!(own.delta.iter().all(|d| d.abs() < 1e-6));
    }

    #[test]
    fn equal_sectors_add_up_and_the_theoretical_best_is_no_slower() {
        let c = circuit(3, 10.0, 100.0, Some(2));
        let track = track_of(&c);
        let gate = start_gate(&c.frame);
        let first = laps(&track, &gate, &[]);
        let reference = RefPath::from_lap(&track, &first.laps[first.best.unwrap()]).unwrap();
        let splits = reference.even_splits(&track.frame, 3);
        assert_eq!(splits.len(), 2);
        let table = laps(&track, &gate, &splits);
        for lap in table.full_laps() {
            let sum: f64 = lap.sectors.iter().map(|s| s.unwrap()).sum();
            assert!((sum - lap.time_s).abs() < 1e-9);
        }
        let best = table.laps[table.best.unwrap()].time_s;
        assert!(table.theoretical.unwrap() <= best + 1e-9);
        // The slow lap loses its time in sector 1 only
        let slow = table.lap(2).unwrap();
        let fast = table.lap(1).unwrap();
        assert!(slow.sectors[0].unwrap() - fast.sectors[0].unwrap() > 0.4);
        assert!((slow.sectors[2].unwrap() - fast.sectors[2].unwrap()).abs() < 0.03);
    }

    #[test]
    fn the_automatic_line_finds_the_laps() {
        let c = circuit(4, 10.0, 100.0, None);
        let track = track_of(&c);
        let gate = auto_gate(&track).expect("a line");
        let table = laps(&track, &gate, &[]);
        let full: Vec<&Lap> = table.full_laps().collect();
        assert!(full.len() >= 3, "{}", full.len());
        let first = full[0].time_s;
        assert!(full.iter().all(|l| (l.time_s - first).abs() < 0.01));
    }

    #[test]
    fn no_line_on_a_drive_that_never_comes_back() {
        let frame = Frame::new(39.5, -122.3);
        let n = 3000;
        let (mut lats, mut lons, mut times) = (vec![], vec![], vec![]);
        for i in 0..n {
            let t = i as f64 * 0.1;
            let (la, lo) = frame.to_deg([t * 30.0, (t * 0.05).sin() * 200.0]);
            lats.push(la);
            lons.push(lo);
            times.push(t);
        }
        let track = Track::new(&lats, &lons, &times, &[0..n], None).unwrap();
        assert!(auto_gate(&track).is_none());
    }

    #[test]
    fn no_line_when_parked_in_the_pits() {
        let frame = Frame::new(39.5, -122.3);
        let (mut lats, mut lons, mut times) = (vec![], vec![], vec![]);
        // GPS drift of a parked car for 60 s
        for i in 0..600 {
            let t = i as f64 * 0.1;
            let (la, lo) = frame.to_deg([(t * 1.7).sin() * 3.0, (t * 1.3).cos() * 3.0]);
            lats.push(la);
            lons.push(lo);
            times.push(t);
        }
        let track = Track::new(&lats, &lons, &times, &[0..600], None).unwrap();
        assert!(auto_gate(&track).is_none());
    }

    #[test]
    fn no_laps_on_an_out_and_back_hill_climb() {
        // Three runs up a 1.5 km road and back down it, the same way each time
        let frame = Frame::new(39.5, -122.3);
        let road = |s: f64| [s, (s / 150.0).sin() * 40.0];
        let (mut lats, mut lons, mut times) = (vec![], vec![], vec![]);
        let mut t = 0.0;
        for _ in 0..3 {
            for dir in [1.0, -1.0] {
                for k in 0..=300 {
                    let s = if dir > 0.0 {
                        k as f64 * 5.0
                    } else {
                        1500.0 - k as f64 * 5.0
                    };
                    let (la, lo) = frame.to_deg(road(s));
                    lats.push(la);
                    lons.push(lo);
                    times.push(t);
                    t += 0.2;
                }
            }
        }
        let n = times.len();
        let track = Track::new(&lats, &lons, &times, &[0..n], None).unwrap();
        assert!(auto_gate(&track).is_none());
    }

    #[test]
    fn a_crossing_more_than_60_degrees_off_square_is_not_counted() {
        let frame = Frame::new(39.5, -122.3);
        let gate = Gate::at(&frame, [0.0, 0.0], [0.0, 1.0], DEFAULT_WIDTH_M)
            .unwrap()
            .in_frame(&frame);
        let fix = |x: f64, y: f64| Fix {
            record: 0,
            t: 0.0,
            p: [x, y],
            d: 0.0,
            v: f64::NAN,
        };
        let at = |deg: f64| {
            let (s, c) = deg.to_radians().sin_cos();
            cross(&gate, &fix(-s * 5.0, -c * 5.0), &fix(s * 5.0, c * 5.0))
        };
        assert!(at(0.0).is_some());
        assert!(at(50.0).is_some());
        assert!(at(70.0).is_none());
        // Against the line's direction
        assert!(at(180.0).is_none());
    }

    #[test]
    fn a_figure_eight_gives_one_lap_per_eight() {
        // A lemniscate of 150 m: the legs cross at the origin 90° apart, heading north-east and
        // north-west. The line is square to the first leg; the second leg does not count.
        let frame = Frame::new(39.5, -122.3);
        let (mut lats, mut lons, mut times) = (vec![], vec![], vec![]);
        let period = 40.0;
        let mut t = 0.0;
        while t < 4.5 * period {
            let a = 2.0 * PI * t / period;
            let (la, lo) = frame.to_deg([150.0 * a.sin(), 150.0 * a.sin() * a.cos()]);
            lats.push(la);
            lons.push(lo);
            times.push(t);
            t += 0.1;
        }
        let n = times.len();
        let track = Track::new(&lats, &lons, &times, &[0..n], None).unwrap();
        let gate = Gate::at(&frame, [0.0, 0.0], [1.0, 1.0], DEFAULT_WIDTH_M).unwrap();
        let table = laps(&track, &gate, &[]);
        // The log starts on the line: crossings at 40, 80, 120 and 160 s
        assert_eq!(table.full_laps().count(), 3);
        for lap in table.full_laps() {
            assert!((lap.time_s - period).abs() < 0.05, "{}", lap.time_s);
        }
        // The automatic line is not put where the legs cross (20 s apart, 90° apart)
        let auto = auto_gate(&track).expect("a line");
        let found = laps(&track, &auto, &[]);
        assert!(found.full_laps().count() >= 2);
        assert!(found.full_laps().all(|l| (l.time_s - period).abs() < 0.05));
    }

    #[test]
    fn no_lap_across_a_gap() {
        let c = circuit(3, 10.0, 100.0, None);
        let n = c.times.len();
        let cut = n / 2;
        let track =
            Track::new(&c.lats, &c.lons, &c.times, &[0..cut, cut..n], Some(c.frame)).unwrap();
        let table = laps(&track, &start_gate(&c.frame), &[]);
        let whole = laps(&track_of(&c), &start_gate(&c.frame), &[]);
        assert_eq!(table.full_laps().count() + 1, whole.full_laps().count());
    }

    #[test]
    fn a_spin_off_the_path_is_nan_and_the_delta_comes_back() {
        let c = circuit(2, 10.0, 100.0, None);
        let mut lats = c.lats.clone();
        let mut lons = c.lons.clone();
        // During lap 2, 60 m off the track for two seconds on the back straight
        let t0 = c.truth[1] + 20.0;
        for (i, &t) in c.times.iter().enumerate() {
            if t >= t0 && t < t0 + 2.0 {
                let p = c.frame.to_m(lats[i], lons[i]);
                let (la, lo) = c.frame.to_deg([p[0], p[1] + 60.0]);
                lats[i] = la;
                lons[i] = lo;
            }
        }
        let n = c.times.len();
        let track = Track::new(&lats, &lons, &c.times, &[0..n], Some(c.frame)).unwrap();
        let table = laps(&track, &start_gate(&c.frame), &[]);
        let reference = RefPath::from_lap(&track, table.lap(1).unwrap()).unwrap();
        let s = delta_series(&track, table.lap(2).unwrap(), &reference);
        let k_off = s.t.iter().position(|&t| t > t0 + 0.5).unwrap();
        assert!(s.delta[k_off].is_nan());
        let k_back = s.t.iter().position(|&t| t > t0 + 4.0).unwrap();
        assert!(s.delta[k_back].abs() < 0.05, "{}", s.delta[k_back]);
    }

    #[test]
    fn lap_columns_are_nan_outside_full_laps() {
        let c = circuit(2, 10.0, 100.0, None);
        let track = track_of(&c);
        let table = laps(&track, &start_gate(&c.frame), &[]);
        let reference = RefPath::from_lap(&track, table.lap(1).unwrap()).unwrap();
        let cols = lap_columns(&c.times, &track, &table, Some(&reference));
        assert_eq!(cols.delta.len(), c.times.len());
        assert!(cols.delta[0].is_nan() && cols.number[0].is_nan());
        assert!(cols.delta.last().unwrap().is_nan());
        let mid = c
            .times
            .iter()
            .position(|&t| t > (c.truth[1] + c.truth[2]) / 2.0)
            .unwrap();
        assert_eq!(cols.number[mid], 2.0);
        assert!(cols.delta[mid].abs() < 0.02);
        assert!(cols.distance[mid] > 0.0 && cols.distance[mid] < length());
    }

    #[test]
    fn a_saved_path_matches_its_own_track_only() {
        let c = circuit(2, 10.0, 100.0, None);
        let track = track_of(&c);
        let table = laps(&track, &start_gate(&c.frame), &[]);
        let reference = RefPath::from_lap(&track, table.lap(1).unwrap()).unwrap();
        let path = reference.thinned(&track.frame, PATH_STEP_M);
        assert!(path.len() as f64 > length() / PATH_STEP_M - 2.0);
        assert!(path_match(&track, &path) >= MATCH_SHARE);
        // The same shape 5 km north does not match
        let far: Vec<(f64, f64)> = path.iter().map(|&(la, lo)| (la + 0.045, lo)).collect();
        assert!(path_match(&track, &far) < 0.01);
    }

    #[test]
    fn splits_are_put_in_lap_order_after_the_line_moves() {
        let c = circuit(3, 10.0, 100.0, None);
        let track = track_of(&c);
        let gate = start_gate(&c.frame);
        let first = laps(&track, &gate, &[]);
        let reference = RefPath::from_lap(&track, &first.laps[first.best.unwrap()]).unwrap();
        let splits = reference.even_splits(&track.frame, 3);
        // The line moved to the middle of the back straight: split 2 now comes first
        let moved = Gate::at(
            &c.frame,
            position(length() / 2.0),
            [-1.0, 0.0],
            DEFAULT_WIDTH_M,
        )
        .unwrap();
        let unordered = laps(&track, &moved, &splits);
        assert!(
            unordered
                .full_laps()
                .all(|l| l.sectors.iter().any(Option::is_none))
        );
        let ordered = laps(&track, &moved, &order_splits(&track, &moved, &splits));
        assert!(ordered.full_laps().count() >= 2);
        assert!(
            ordered
                .full_laps()
                .all(|l| l.sectors.iter().all(Option::is_some))
        );
        assert!(ordered.theoretical.is_some());
    }

    #[test]
    fn a_line_at_a_record_is_square_to_the_track_there() {
        let c = circuit(2, 10.0, 100.0, None);
        let track = track_of(&c);
        let r = c.times.iter().position(|&t| t > c.truth[1] + 2.0).unwrap();
        let gate = track.gate_at_record(r, DEFAULT_WIDTH_M).unwrap();
        // On the start straight, heading east
        assert!(
            (gate.heading_deg - 90.0).abs() < 1.0,
            "{}",
            gate.heading_deg
        );
        assert_eq!(laps(&track, &gate, &[]).full_laps().count(), 2);
    }

    #[test]
    fn two_laps_traced_on_one_reference_meet_by_place() {
        let c = circuit(3, 10.0, 100.0, Some(2));
        let track = track_of(&c);
        let table = laps(&track, &start_gate(&c.frame), &[]);
        let fast = table.lap(1).unwrap();
        let slow = table.lap(2).unwrap();
        let reference = RefPath::from_lap(&track, fast).unwrap();
        // The value is the record's own time, so a slower lap reads later at the same place
        let a = lap_trace(&c.times, &c.times, &track, slow, &reference);
        let b = lap_trace(&c.times, &c.times, &track, fast, &reference);
        assert!(
            b.delta
                .iter()
                .filter(|d| d.is_finite())
                .all(|d| d.abs() < 0.02)
        );
        let end = *a.delta.last().unwrap();
        assert!((end - (slow.time_s - fast.time_s)).abs() < 0.02, "{end}");
        // Distance runs 0..length on both, forward
        for t in [&a, &b] {
            assert!(t.dist[0].abs() < 1.0);
            assert!((t.dist.last().unwrap() - reference.length_m).abs() < 2.0);
            assert!(t.dist.windows(2).all(|w| w[1] >= w[0] - 0.5));
        }
        // Half way round, the slow lap's record is the slow lap's, at the same place
        let half = reference.length_m / 2.0;
        let r = a.record_at(half).unwrap();
        assert!(c.times[r] > slow.start_t && c.times[r] < slow.end_t);
    }

    #[test]
    fn a_held_gps_value_is_one_fix() {
        let c = circuit(1, 10.0, 100.0, None);
        let track = track_of(&c);
        let fixes = track.runs[0].len();
        // 10 Hz inside 100 Hz
        let expected = (c.times.last().unwrap() * 10.0) as usize;
        assert!(fixes.abs_diff(expected) <= 2, "{fixes} vs {expected}");
    }
}

//! Amplitude spectrum of one channel over a time range (4.0.0, roadmap item 13).
//!
//! Design: `docs/plans/2026-12-16-frequency-view.md` (F1-F8). The samples of the range are
//! tie-averaged, converted, resampled to a uniform grid, detrended, Hann-windowed and zero padded
//! to at least four times their number; peaks are refined by parabolic interpolation on the log
//! magnitude, so a sine between bins still reads within about 2 %.

use std::ops::Range;

use super::health::cut_at_gaps;
use super::tables::stats::{effective_update_interval, median};
use crate::parsers::types::Filled;

/// Fewest grid points a spectrum is made from.
pub const MIN_POINTS: usize = 64;
/// Most grid points (before padding): about 4 min at 1 kHz.
pub const MAX_POINTS: usize = 1 << 18;
/// Peaks marked on the spectrum.
const MAX_PEAKS: usize = 3;
/// A peak must be this many times the median amplitude of the shown band.
const PEAK_FLOOR: f64 = 4.0;
/// A peak must be this fraction of the largest: Hann's first sidelobe is 0.027 of its peak.
const PEAK_FRACTION: f64 = 0.05;
/// Peaks are at least this many resolutions apart: Hann's first sidelobe is 1.25 away.
const PEAK_SEPARATION: f64 = 1.5;

/// Why no spectrum is drawn. Times are in the file's own time.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// Fewer finite samples than two, or a channel that is not one value per record.
    NoData,
    /// The range gives fewer than [`MIN_POINTS`] grid points.
    TooFew(usize),
    /// The range gives more than [`MAX_POINTS`] grid points.
    TooMany(usize),
    /// The range crosses the start of another recording.
    Join(f64),
    /// The range crosses a time gap.
    Gap(f64),
    /// The range crosses a stretch where the file had no reading and the last value was held.
    Filled(f64),
    /// The channel does not change in the range.
    Constant,
}

impl Refusal {
    /// A stable id, for MCP.
    pub fn id(&self) -> &'static str {
        match self {
            Refusal::NoData => "no_data",
            Refusal::TooFew(_) => "too_few_points",
            Refusal::TooMany(_) => "too_many_points",
            Refusal::Join(_) => "recording_join",
            Refusal::Gap(_) => "time_gap",
            Refusal::Filled(_) => "filled_values",
            Refusal::Constant => "constant",
        }
    }

    /// The file time the refusal is at, for a join, a gap or a filled stretch.
    pub fn time(&self) -> Option<f64> {
        match self {
            Refusal::Join(t) | Refusal::Gap(t) | Refusal::Filled(t) => Some(*t),
            _ => None,
        }
    }
}

/// A marked peak.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Peak {
    pub freq: f64,
    pub amp: f64,
}

/// The amplitude spectrum of a range.
#[derive(Clone, Debug)]
pub struct Spectrum {
    /// Amplitude per bin, bins 0..=N/2 of the padded transform, in the channel's unit.
    pub amps: Vec<f64>,
    /// Bin width in hertz (of the padded transform).
    pub df: f64,
    /// Smallest frequency difference the range can resolve (about 2 / T with a Hann window).
    pub resolution: f64,
    /// Grid interval in seconds.
    pub dt: f64,
    /// Grid points before padding.
    pub points: usize,
    /// Half the channel's estimated update rate, when it updates slower than the grid: above
    /// it the spectrum may be steps of held values.
    pub held_above: Option<f64>,
    /// Up to three peaks, largest first.
    pub peaks: Vec<Peak>,
}

impl Spectrum {
    /// The highest frequency of the grid (Nyquist).
    pub fn nyquist(&self) -> f64 {
        0.5 / self.dt
    }

    /// Frequency and amplitude at the spacing of the unpadded transform (1/T), for a copy.
    pub fn bins(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        let step = ((1.0 / (self.points as f64 * self.dt)) / self.df)
            .floor()
            .max(1.0) as usize;
        (0..self.amps.len())
            .step_by(step)
            .map(move |k| [k as f64 * self.df, self.amps[k]])
    }

    /// The amplitude at `freq`, from the nearest bin.
    pub fn amp_at(&self, freq: f64) -> Option<f64> {
        let k = (freq / self.df).round();
        (k >= 0.0)
            .then(|| self.amps.get(k as usize).copied())
            .flatten()
    }

    /// At most `max` points for drawing: the largest amplitude of each bucket of bins, so a
    /// narrow peak survives.
    pub fn display_points(&self, max: usize) -> Vec<[f64; 2]> {
        let n = self.amps.len();
        let per = n.div_ceil(max.max(1)).max(1);
        (0..n)
            .step_by(per)
            .map(|start| {
                let end = (start + per).min(n);
                let (k, a) = (start..end)
                    .map(|k| (k, self.amps[k]))
                    .fold((start, f64::MIN), |b, c| if c.1 > b.1 { c } else { b });
                [k as f64 * self.df, a]
            })
            .collect()
    }
}

/// Refuse a record range `lo..hi` that crosses a recording join, a time gap (the Health rule) or
/// a filled stretch of `channel`.
pub fn check_range(
    times: &[f64],
    recordings: &[Range<usize>],
    filled: &[Filled],
    channel: Option<usize>,
    records: Range<usize>,
) -> Result<(), Refusal> {
    let (lo, hi) = (records.start, records.end);
    if let Some(r) = recordings.iter().find(|r| r.start > lo && r.start < hi) {
        return Err(Refusal::Join(times[r.start]));
    }
    let (_, gaps) = cut_at_gaps(times, recordings);
    if let Some(g) = gaps.iter().find(|g| g.first >= lo && g.last < hi) {
        return Err(Refusal::Gap(times[g.first]));
    }
    if let Some(f) = filled
        .iter()
        .find(|f| Some(f.channel) == channel && f.first < hi && f.last >= lo)
    {
        return Err(Refusal::Filled(times[f.first.max(lo)]));
    }
    Ok(())
}

/// Whether `convert` is affine (a scale and an offset) near the values: then an amplitude in the
/// converted unit is meaningful. A reciprocal (L/100km to mpg) is not.
pub fn is_affine(convert: impl Fn(f64) -> f64, near: f64) -> bool {
    let step = near.abs().max(1.0);
    let (a, b, c) = (
        convert(near),
        convert(near + step),
        convert(near + 2.0 * step),
    );
    let (d1, d2) = (b - a, c - b);
    d1.is_finite() && d2.is_finite() && (d1 - d2).abs() <= 1e-9 * d1.abs().max(d2.abs()).max(1e-12)
}

/// The spectrum of the samples `times`/`values` (one range, file time, sorted), after
/// converting each finite value with `convert`.
pub fn spectrum(
    times: &[f64],
    values: &[f64],
    convert: impl Fn(f64) -> f64,
) -> Result<Spectrum, Refusal> {
    if times.len() != values.len() {
        return Err(Refusal::NoData);
    }
    // Finite samples, ties averaged into one (Emerald repeats timestamps)
    let (mut t, mut raw): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
    let mut count = 0.0;
    for (&ti, &vi) in times.iter().zip(values) {
        if !vi.is_finite() || !ti.is_finite() {
            continue;
        }
        if t.last() == Some(&ti) {
            let last = raw.last_mut().expect("paired with t");
            count += 1.0;
            *last += (vi - *last) / count;
        } else {
            t.push(ti);
            raw.push(vi);
            count = 1.0;
        }
    }
    if t.len() < 2 {
        return Err(Refusal::NoData);
    }
    // A few readings spread over the range make a straight grid, not a spectrum
    if t.len() < MIN_POINTS {
        return Err(Refusal::TooFew(t.len()));
    }
    let update = effective_update_interval(&t, &raw);
    let v: Vec<f64> = raw.iter().map(|&x| convert(x)).collect();
    let (lo, hi) = v
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), &x| (l.min(x), h.max(x)));
    if hi <= lo || hi.is_nan() || lo.is_nan() {
        return Err(Refusal::Constant);
    }
    let steps: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    let dt = median(&steps).filter(|d| *d > 0.0).ok_or(Refusal::NoData)?;
    let span = t[t.len() - 1] - t[0];
    let n = (span / dt).floor() as usize + 1;
    if n < MIN_POINTS {
        return Err(Refusal::TooFew(n));
    }
    if n > MAX_POINTS {
        return Err(Refusal::TooMany(n));
    }

    // Linear interpolation onto the grid
    let mut grid = Vec::with_capacity(n);
    let mut j = 0;
    for i in 0..n {
        let x = t[0] + i as f64 * dt;
        while j + 2 < t.len() && t[j + 1] < x {
            j += 1;
        }
        let (t0, t1) = (t[j], t[j + 1]);
        let f = ((x - t0) / (t1 - t0)).clamp(0.0, 1.0);
        grid.push(v[j] + (v[j + 1] - v[j]) * f);
    }

    detrend(&mut grid);

    // Hann window, padded to at least 4× the points
    let size = (4 * n).next_power_of_two();
    let denom = (n - 1) as f64;
    let mut sum_w = 0.0;
    let mut buf: Vec<(f64, f64)> = vec![(0.0, 0.0); size];
    for (i, g) in grid.iter().enumerate() {
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / denom).cos();
        sum_w += w;
        buf[i].0 = g * w;
    }
    fft(&mut buf);
    let amps: Vec<f64> = buf[..=size / 2]
        .iter()
        .map(|(re, im)| 2.0 * re.hypot(*im) / sum_w)
        .collect();

    let df = 1.0 / (size as f64 * dt);
    let resolution = 2.0 / (n as f64 * dt);
    let held_above = update.filter(|u| *u > 1.5 * dt).map(|u| 0.5 / u);
    // Peaks in the held band are images of the steps, not oscillations
    let peak_bins = held_above.map_or(amps.len(), |hz| ((hz / df) as usize + 1).min(amps.len()));
    let peaks = find_peaks(&amps[..peak_bins], df, resolution);
    Ok(Spectrum {
        amps,
        df,
        resolution,
        dt,
        points: n,
        held_above,
        peaks,
    })
}

/// Remove the least-squares line, so drift does not fill the low bins.
fn detrend(y: &mut [f64]) {
    let n = y.len() as f64;
    let mx = (n - 1.0) / 2.0;
    let my = y.iter().sum::<f64>() / n;
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (i, v) in y.iter().enumerate() {
        let dx = i as f64 - mx;
        sxy += dx * (v - my);
        sxx += dx * dx;
    }
    let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    for (i, v) in y.iter_mut().enumerate() {
        *v -= my + slope * (i as f64 - mx);
    }
}

/// The largest local maxima above the noise floor, at least `resolution` apart, refined by
/// parabolic interpolation on the log magnitude. Bins below `resolution` are left out.
fn find_peaks(amps: &[f64], df: f64, resolution: f64) -> Vec<Peak> {
    let k_min = ((resolution / df).ceil() as usize).max(1);
    if amps.len() < k_min + 3 {
        return Vec::new();
    }
    let floor = median(&amps[k_min..]).unwrap_or(0.0) * PEAK_FLOOR;
    let mut candidates: Vec<Peak> = (k_min..amps.len() - 1)
        .filter(|&k| amps[k] > amps[k - 1] && amps[k] >= amps[k + 1] && amps[k] > floor)
        .map(|k| {
            let (a, b, c) = (
                amps[k - 1].max(1e-300).ln(),
                amps[k].max(1e-300).ln(),
                amps[k + 1].max(1e-300).ln(),
            );
            let den = a - 2.0 * b + c;
            let p = if den.abs() > 1e-12 {
                (0.5 * (a - c) / den).clamp(-0.5, 0.5)
            } else {
                0.0
            };
            Peak {
                freq: (k as f64 + p) * df,
                amp: (b - 0.25 * (a - c) * p).exp(),
            }
        })
        .collect();
    candidates.sort_by(|x, y| y.amp.total_cmp(&x.amp));
    let largest = candidates.first().map_or(0.0, |p| p.amp);
    let mut out: Vec<Peak> = Vec::new();
    for c in candidates {
        if c.amp < PEAK_FRACTION * largest {
            break;
        }
        if out
            .iter()
            .all(|p| (p.freq - c.freq).abs() >= PEAK_SEPARATION * resolution)
        {
            out.push(c);
            if out.len() == MAX_PEAKS {
                break;
            }
        }
    }
    out
}

/// In-place iterative radix-2 FFT; `buf.len()` must be a power of two.
fn fft(buf: &mut [(f64, f64)]) {
    let n = buf.len();
    debug_assert!(n.is_power_of_two());
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            buf.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f64::consts::TAU / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (ar, ai) = buf[start + k];
                let (br, bi) = buf[start + k + len / 2];
                let (tr, ti) = (br * cr - bi * ci, br * ci + bi * cr);
                buf[start + k] = (ar + tr, ai + ti);
                buf[start + k + len / 2] = (ar - tr, ai - ti);
                let next = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = next;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn sine(freq: f64, amp: f64, rate: f64, secs: f64) -> (Vec<f64>, Vec<f64>) {
        let n = (rate * secs) as usize;
        let t: Vec<f64> = (0..n).map(|i| i as f64 / rate).collect();
        let v = t
            .iter()
            .map(|x| 3.0 + amp * (std::f64::consts::TAU * freq * x).sin())
            .collect();
        (t, v)
    }

    fn top(s: &Spectrum) -> Peak {
        s.peaks[0]
    }

    #[test]
    fn fft_of_an_impulse_is_flat() {
        let mut buf = vec![(0.0, 0.0); 8];
        buf[0] = (1.0, 0.0);
        fft(&mut buf);
        assert!(
            buf.iter()
                .all(|(r, i)| (r - 1.0).abs() < 1e-12 && i.abs() < 1e-12)
        );
    }

    #[test]
    fn a_sine_on_or_between_bins_reads_its_frequency_and_amplitude() {
        for f in [2.5, 2.37, 7.91] {
            let (t, v) = sine(f, 1.5, 100.0, 20.0);
            let s = spectrum(&t, &v, |x| x).unwrap();
            let p = top(&s);
            assert!((p.freq - f).abs() < s.resolution / 10.0, "{f}: {p:?}");
            assert!((p.amp - 1.5).abs() < 0.03, "{f}: {p:?}");
        }
    }

    #[test]
    fn a_clean_sine_has_one_peak_not_its_sidelobes() {
        let (t, v) = sine(2.37, 1.5, 100.0, 20.0);
        let s = spectrum(&t, &v, |x| x).unwrap();
        assert_eq!(s.peaks.len(), 1, "{:?}", s.peaks);
        // Two real sines are both found
        let v2: Vec<f64> = t
            .iter()
            .zip(&v)
            .map(|(x, y)| y + 0.5 * (std::f64::consts::TAU * 6.1 * x).sin())
            .collect();
        let s = spectrum(&t, &v2, |x| x).unwrap();
        assert_eq!(s.peaks.len(), 2, "{:?}", s.peaks);
        assert!((s.peaks[1].freq - 6.1).abs() < 0.02);
    }

    #[test]
    fn a_mostly_missing_channel_is_refused() {
        let (t, mut v) = sine(2.0, 1.0, 100.0, 10.0);
        for (i, x) in v.iter_mut().enumerate() {
            if i % 100 != 0 {
                *x = f64::NAN;
            }
        }
        assert_eq!(spectrum(&t, &v, |x| x).unwrap_err(), Refusal::TooFew(10));
    }

    #[test]
    fn jittered_and_tied_times_find_the_same_peak() {
        let (t, v) = sine(4.2, 1.0, 100.0, 15.0);
        // Jitter ±20 % of the interval, a fixed pattern
        let tj: Vec<f64> = t
            .iter()
            .enumerate()
            .map(|(i, x)| x + 0.002 * [(0.0), 1.0, -1.0, 0.5, -0.5][i % 5])
            .collect();
        let vj: Vec<f64> = tj
            .iter()
            .map(|x| 3.0 + (std::f64::consts::TAU * 4.2 * x).sin())
            .collect();
        let p = top(&spectrum(&tj, &vj, |x| x).unwrap());
        assert!((p.freq - 4.2).abs() < 0.02, "{p:?}");
        // Every third timestamp repeated (Emerald-like)
        let mut tt = t.clone();
        for i in (2..tt.len()).step_by(3) {
            tt[i] = tt[i - 1];
        }
        let p = top(&spectrum(&tt, &v, |x| x).unwrap());
        assert!((p.freq - 4.2).abs() < 0.05, "{p:?}");
    }

    #[test]
    fn drift_does_not_make_a_low_peak() {
        let (t, v) = sine(3.0, 0.5, 100.0, 20.0);
        let ramp: Vec<f64> = t.iter().zip(&v).map(|(x, y)| y + 4.0 * x).collect();
        let s = spectrum(&t, &ramp, |x| x).unwrap();
        assert!((top(&s).freq - 3.0).abs() < 0.02, "{:?}", s.peaks);
    }

    #[test]
    fn a_held_channel_marks_the_band_above_half_its_update_rate() {
        // 10 Hz updates inside a 100 Hz log
        let (t, v) = sine(1.0, 1.0, 100.0, 20.0);
        let held: Vec<f64> = v.iter().enumerate().map(|(i, _)| v[i - i % 10]).collect();
        let s = spectrum(&t, &held, |x| x).unwrap();
        assert!((s.held_above.unwrap() - 5.0).abs() < 1e-6);
        // The hold images at 9 and 11 Hz are not marked
        assert!(s.peaks.iter().all(|p| p.freq <= 5.0), "{:?}", s.peaks);
        // A channel that updates every row has no mark
        assert_eq!(spectrum(&t, &v, |x| x).unwrap().held_above, None);
    }

    #[test]
    fn conversion_scales_the_amplitude() {
        let (t, v) = sine(2.0, 1.0, 50.0, 20.0);
        let p = top(&spectrum(&t, &v, |x| x * 1.8 + 32.0).unwrap());
        assert!((p.amp - 1.8).abs() < 0.04, "{p:?}");
        assert!(is_affine(|x| x * 1.8 + 32.0, 90.0));
        assert!(!is_affine(|x| 235.214 / x, 8.0));
    }

    #[test]
    fn refusals() {
        let (t, v) = sine(2.0, 1.0, 100.0, 0.3);
        assert!(matches!(
            spectrum(&t, &v, |x| x),
            Err(Refusal::TooFew(29..=30))
        ));
        let (t, _) = sine(2.0, 1.0, 100.0, 5.0);
        let flat = vec![1.0; t.len()];
        assert_eq!(spectrum(&t, &flat, |x| x).unwrap_err(), Refusal::Constant);
        assert_eq!(spectrum(&t, &[1.0], |x| x).unwrap_err(), Refusal::NoData);
        let (t, v) = sine(2.0, 1.0, 1000.0, 300.0);
        assert!(matches!(spectrum(&t, &v, |x| x), Err(Refusal::TooMany(_))));
    }

    #[test]
    fn a_range_across_a_join_a_gap_or_a_filled_stretch_is_refused() {
        let mut times: Vec<f64> = (0..200).map(|i| i as f64 * 0.1).collect();
        for t in times.iter_mut().skip(150) {
            *t += 30.0; // a 30 s gap before record 150
        }
        let recordings = vec![0..100, 100..200];
        assert_eq!(
            check_range(&times, &recordings, &[], Some(0), 50..120),
            Err(Refusal::Join(times[100]))
        );
        assert_eq!(
            check_range(&times, &[0..200], &[], Some(0), 120..180),
            Err(Refusal::Gap(times[149]))
        );
        let filled = [Filled {
            channel: 2,
            first: 20,
            last: 40,
        }];
        assert_eq!(
            check_range(&times, &[0..200], &filled, Some(2), 0..100),
            Err(Refusal::Filled(times[20]))
        );
        assert_eq!(
            check_range(&times, &[0..200], &filled, Some(1), 0..100),
            Ok(())
        );
        assert_eq!(
            check_range(&times, &recordings, &[], Some(0), 10..90),
            Ok(())
        );
    }

    #[test]
    fn display_points_keep_a_narrow_peak() {
        let (t, v) = sine(12.34, 1.0, 200.0, 60.0);
        let s = spectrum(&t, &v, |x| x).unwrap();
        let pts = s.display_points(500);
        assert!(pts.len() <= 500);
        let max = pts.iter().map(|p| p[1]).fold(0.0, f64::max);
        assert!(max > 0.9, "{max}");
    }
}

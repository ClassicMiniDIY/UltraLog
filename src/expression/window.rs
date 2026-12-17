//! Centred time-window functions over a whole column: the engine behind `smooth`, `rate` and
//! `accel_hp` in formulas.
//!
//! - A window of `seconds` at time `t` covers `t - seconds/2 ..= t + seconds/2`, so it adds no
//!   lag and its result does not depend on the log rate.
//! - NaN and infinite samples are left out. A window with no finite sample gives NaN.
//! - One sliding pass: O(records) whatever the window. The running sums are measured from an
//!   origin that moves with the window and are rebuilt there, because sums over absolute times
//!   (10,000 s into a log) cancel and lose most of the digits a slope needs.
//!
//! `times` must be non-decreasing ([`check_times`]); equal timestamps are valid.

/// Slack on the window edges, so a 0.2 s window at 10 Hz always holds the same samples although
/// `0.1 + 0.2` is not exactly `0.3`.
const EDGE_SLACK_S: f64 = 1e-9;

/// The sums are rebuilt when the window centre is this many windows past their origin.
const REBUILD_WINDOWS: f64 = 4.0;

/// Window functions need one time per value, in order.
pub fn check_times(times: &[f64], records: usize) -> Result<(), String> {
    if times.len() != records {
        return Err(format!(
            "the log has {} times for {records} records, so a time window cannot be used",
            times.len()
        ));
    }
    if !times.is_sorted() {
        return Err(
            "the log's times are not in order, so a time window cannot be used".to_string(),
        );
    }
    Ok(())
}

/// Running sums over the finite samples of a window, relative to (`t0`, `x0`).
#[derive(Default)]
struct Sums {
    t0: f64,
    x0: f64,
    n: usize,
    t: f64,
    x: f64,
    tt: f64,
    tx: f64,
    /// Digits lost from `x` and `tx` (Neumaier), so one huge spike does not leave an error behind
    /// when it leaves the window.
    lost_x: f64,
    lost_tx: f64,
}

fn add_exact(sum: &mut f64, lost: &mut f64, v: f64) {
    let next = *sum + v;
    *lost += if sum.abs() >= v.abs() {
        (*sum - next) + v
    } else {
        (v - next) + *sum
    };
    *sum = next;
}

impl Sums {
    fn at(t0: f64, x0: f64) -> Self {
        Self {
            t0,
            x0,
            ..Self::default()
        }
    }

    fn add(&mut self, t: f64, x: f64) {
        if x.is_finite() {
            let (t, x) = (t - self.t0, x - self.x0);
            self.n += 1;
            self.t += t;
            add_exact(&mut self.x, &mut self.lost_x, x);
            self.tt += t * t;
            add_exact(&mut self.tx, &mut self.lost_tx, t * x);
        }
    }

    fn remove(&mut self, t: f64, x: f64) {
        if x.is_finite() {
            let (t, x) = (t - self.t0, x - self.x0);
            self.n -= 1;
            self.t -= t;
            add_exact(&mut self.x, &mut self.lost_x, -x);
            self.tt -= t * t;
            add_exact(&mut self.tx, &mut self.lost_tx, -(t * x));
        }
    }

    fn mean(&self) -> f64 {
        if self.n == 0 {
            f64::NAN
        } else {
            self.x0 + (self.x + self.lost_x) / self.n as f64
        }
    }

    /// Least-squares slope; `None` when the samples do not have two different times.
    fn slope(&self, seconds: f64) -> Option<f64> {
        if self.n < 2 {
            return None;
        }
        let n = self.n as f64;
        let den = self.tt - self.t * self.t / n;
        (den > 1e-9 * seconds * seconds)
            .then(|| (self.tx + self.lost_tx - self.t * (self.x + self.lost_x) / n) / den)
    }
}

/// Call `f(record, sums)` with the window sums of every record, in order.
fn slide(times: &[f64], values: &[f64], seconds: f64, mut f: impl FnMut(usize, &Sums)) {
    let half = seconds / 2.0 + EDGE_SLACK_S;
    let (mut lo, mut hi) = (0, 0);
    let mut sums = Sums::default();
    for (i, &t) in times.iter().enumerate() {
        let old_lo = lo;
        while times[lo] < t - half {
            lo += 1;
        }
        let old_hi = hi;
        while hi < times.len() && times[hi] <= t + half {
            hi += 1;
        }
        if i == 0 || lo >= old_hi || t - sums.t0 > REBUILD_WINDOWS * seconds {
            // The smallest value, never a spike: an origin of 1e17 would round the others away
            let x0 = values[lo..hi]
                .iter()
                .copied()
                .filter(|v| v.is_finite())
                .min_by(|a, b| a.abs().total_cmp(&b.abs()));
            sums = Sums::at(t, x0.unwrap_or(0.0));
            for k in lo..hi {
                sums.add(times[k], values[k]);
            }
        } else {
            for k in old_lo..lo {
                sums.remove(times[k], values[k]);
            }
            for k in old_hi..hi {
                sums.add(times[k], values[k]);
            }
        }
        f(i, &sums);
    }
}

/// Mean of the finite samples in the window around each record.
pub fn smooth(times: &[f64], values: &[f64], seconds: f64) -> Vec<f64> {
    let mut out = Vec::with_capacity(values.len());
    slide(times, values, seconds, |_, sums| out.push(sums.mean()));
    out
}

/// Slope per second, least squares over the window around each record.
///
/// When the window holds a reading but not two different times (a window shorter than the sample
/// interval), it widens to the nearest readings before and after: a slope of 0 there would look
/// like a real answer.
pub fn rate(times: &[f64], values: &[f64], seconds: f64) -> Vec<f64> {
    // Finite records in order, built on the first record that has to widen.
    let mut finite: Option<Vec<usize>> = None;
    let mut out = Vec::with_capacity(values.len());
    slide(times, values, seconds, |i, sums| {
        if sums.n == 0 {
            out.push(f64::NAN);
            return;
        }
        if let Some(slope) = sums.slope(seconds) {
            out.push(slope);
            return;
        }
        let finite = finite.get_or_insert_with(|| {
            (0..values.len())
                .filter(|&k| values[k].is_finite())
                .collect()
        });
        let t = times[i];
        let before = finite.partition_point(|&k| times[k] < t);
        let after = finite.partition_point(|&k| times[k] <= t);
        let own = (before < after).then(|| finite[before]);
        let prev = before.checked_sub(1).map(|k| finite[k]).or(own);
        let next = finite.get(after).copied().or(own);
        out.push(match (prev, next) {
            (Some(a), Some(b)) if times[b] > times[a] => {
                (values[b] - values[a]) / (times[b] - times[a])
            }
            _ => f64::NAN,
        });
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_hz(hz: f64, seconds: f64, start: f64) -> Vec<f64> {
        (0..(hz * seconds) as usize)
            .map(|i| start + i as f64 / hz)
            .collect()
    }

    fn assert_all_near(got: &[f64], want: f64, tol: f64) {
        for (i, v) in got.iter().enumerate() {
            assert!((v - want).abs() <= tol, "record {i}: {v}, want {want}");
        }
    }

    #[test]
    fn rate_of_a_line_is_its_slope_at_any_log_rate() {
        for hz in [10.0, 100.0, 1000.0] {
            for start in [0.0, 50_000.0] {
                let times = at_hz(hz, 20.0, start);
                let values: Vec<f64> = times.iter().map(|t| 3.5 * t - 7.0).collect();
                for window in [0.05, 0.5, 3.0] {
                    assert_all_near(&rate(&times, &values, window), 3.5, 1e-5);
                }
            }
        }
    }

    #[test]
    fn rate_handles_uneven_steps_ties_and_gaps() {
        let times = [0.0, 0.1, 0.1, 0.35, 0.4, 90.0, 90.1, 90.1, 91.0];
        let values: Vec<f64> = times.iter().map(|t| 2.0 * t).collect();
        assert_all_near(&rate(&times, &values, 0.3), 2.0, 1e-9);
        assert_all_near(&rate(&times, &values, 0.001), 2.0, 1e-9);
    }

    #[test]
    fn smooth_is_centred() {
        let times = at_hz(10.0, 3.0, 0.0);
        let line: Vec<f64> = times.iter().map(|t| 4.0 * t).collect();
        let s = smooth(&times, &line, 0.6);
        // Away from the edges a centred mean of a line is the line: no lag.
        for i in 3..times.len() - 3 {
            assert!((s[i] - line[i]).abs() < 1e-9);
        }
        // At an edge it uses the samples that exist: t = 0.0 .. 0.3.
        assert!((s[0] - 0.6).abs() < 1e-9);
        assert_all_near(&smooth(&times, &vec![14.7; times.len()], 0.6), 14.7, 1e-12);
    }

    #[test]
    fn missing_samples_are_left_out_of_the_window() {
        let times = at_hz(10.0, 0.5, 0.0);
        let values = [1.0, f64::NAN, 3.0, f64::INFINITY, 5.0];
        let s = smooth(&times, &values, 0.2);
        assert_eq!(s, vec![1.0, 2.0, 3.0, 4.0, 5.0]);
        assert!(smooth(&times, &[f64::NAN; 5], 0.2)[2].is_nan());
        assert!(rate(&times, &[f64::NAN; 5], 0.2)[2].is_nan());
        // One reading only: no slope exists, and 0 would be an invented one.
        let single = [f64::NAN, f64::NAN, 3.0, f64::NAN, f64::NAN];
        assert!(rate(&times, &single, 0.2)[2].is_nan());
    }

    #[test]
    fn matches_a_direct_sum() {
        let times: Vec<f64> = (0..4000)
            .map(|i| 12_000.0 + i as f64 * 0.013 + (i % 3) as f64 * 0.004)
            .collect();
        let values: Vec<f64> = (0..4000)
            .map(|i| 3000.0 + 900.0 * (i as f64 * 0.05).sin())
            .collect();
        let (s, r) = (smooth(&times, &values, 0.25), rate(&times, &values, 0.25));
        for i in (0..4000).step_by(37) {
            let inside: Vec<usize> = (0..4000)
                .filter(|&k| (times[k] - times[i]).abs() <= 0.125 + 1e-9)
                .collect();
            let n = inside.len() as f64;
            let mx = inside.iter().map(|&k| values[k]).sum::<f64>() / n;
            let mt = inside.iter().map(|&k| times[k]).sum::<f64>() / n;
            let num: f64 = inside
                .iter()
                .map(|&k| (times[k] - mt) * (values[k] - mx))
                .sum();
            let den: f64 = inside.iter().map(|&k| (times[k] - mt).powi(2)).sum();
            assert!((s[i] - mx).abs() < 1e-6, "smooth at {i}");
            assert!((r[i] - num / den).abs() < 1e-4, "rate at {i}");
        }
    }

    #[test]
    fn refuses_times_it_cannot_use() {
        assert!(check_times(&[0.0, 1.0, 1.0], 3).is_ok());
        assert!(check_times(&[], 0).is_ok());
        assert!(check_times(&[0.0, 2.0, 1.0], 3).is_err());
        assert!(check_times(&[0.0, 1.0], 3).is_err());
    }

    #[test]
    fn a_huge_spike_leaves_no_error_behind() {
        let times: Vec<f64> = (0..400).map(|i| i as f64 * 0.01).collect();
        let clean: Vec<f64> = times.iter().map(|t| 3.0 + 0.5 * (9.0 * t).sin()).collect();
        for at in [0, 50, 60] {
            let mut spiked = clean.clone();
            spiked[at] = 1e17;
            for f in [smooth, rate] {
                let (a, b) = (f(&times, &clean, 0.1), f(&times, &spiked, 0.1));
                for i in at + 6..400 {
                    assert!((a[i] - b[i]).abs() < 1e-6, "{at} {i}: {} {}", a[i], b[i]);
                }
            }
        }
    }
}

//! Statistics of one channel over a time range (the Log Viewer's Shift+drag selection).

/// What the channel cards show for a range, in display units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeStats {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    /// Last value minus first value.
    pub change: f64,
    /// Record of the first occurrence of `min`.
    pub min_index: usize,
    /// Record of the last occurrence of `max`.
    pub max_index: usize,
    /// Finite samples in the range.
    pub samples: usize,
}

/// Statistics of `values` at `times` in `t0..=t1`, in the unit `convert` gives.
///
/// Min and max are taken over converted samples: fuel economy (L/100km to mpg) is a reciprocal,
/// so the raw minimum is the displayed maximum. The mean is the raw mean, converted: a mean of
/// mpg values is not the economy over the range, and fuel cut would pull it to 0.
///
/// `None` when no sample in the range is finite, or when the column is not one value per time.
pub fn range_stats(
    times: &[f64],
    values: &[f64],
    t0: f64,
    t1: f64,
    convert: impl Fn(f64) -> f64,
) -> Option<RangeStats> {
    if times.len() != values.len() {
        return None;
    }
    let lo = times.partition_point(|&t| t < t0);
    let hi = times.partition_point(|&t| t <= t1);
    let mut stats: Option<RangeStats> = None;
    let (mut first, mut last, mut sum) = (0.0, 0.0, 0.0);
    for (i, &raw) in values.iter().enumerate().take(hi).skip(lo) {
        if !raw.is_finite() {
            continue;
        }
        let v = convert(raw);
        sum += raw;
        last = v;
        match &mut stats {
            None => {
                first = v;
                stats = Some(RangeStats {
                    min: v,
                    max: v,
                    mean: 0.0,
                    change: 0.0,
                    min_index: i,
                    max_index: i,
                    samples: 1,
                });
            }
            Some(s) => {
                s.samples += 1;
                if v < s.min {
                    (s.min, s.min_index) = (v, i);
                }
                if v >= s.max {
                    (s.max, s.max_index) = (v, i);
                }
            }
        }
    }
    stats.map(|s| RangeStats {
        mean: convert(sum / s.samples as f64),
        change: last - first,
        ..s
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMES: [f64; 6] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];

    #[test]
    fn known_values_with_inclusive_ends() {
        let s = range_stats(&TIMES, &[9.0, 4.0, 1.0, 7.0, 6.0, 9.0], 1.0, 4.0, |v| v).unwrap();
        assert_eq!((s.min, s.max, s.mean, s.change), (1.0, 7.0, 4.5, 2.0));
        assert_eq!((s.min_index, s.max_index, s.samples), (2, 3, 4));
    }

    #[test]
    fn missing_samples_are_skipped() {
        let values = [1.0, f64::NAN, 3.0, f64::INFINITY, 5.0, 100.0];
        let s = range_stats(&TIMES, &values, 0.0, 4.0, |v| v).unwrap();
        assert_eq!((s.min, s.max, s.mean, s.samples), (1.0, 5.0, 3.0, 3));
        assert_eq!(range_stats(&TIMES, &values, 1.0, 1.5, |v| v), None);
        assert_eq!(range_stats(&TIMES, &values, 6.0, 9.0, |v| v), None);
        assert_eq!(range_stats(&TIMES, &values[..5], 0.0, 4.0, |v| v), None);
    }

    #[test]
    fn a_reciprocal_unit_orders_min_and_max_and_averages_the_raw_values() {
        // L/100km with fuel cut (0), shown in US mpg, where 0 L/100km shows as 0.
        let mpg = |v: f64| if v > 0.0 { 235.215 / v } else { 0.0 };
        let s = range_stats(&TIMES, &[5.0, 10.0, 20.0, 5.0, 10.0, 10.0], 0.0, 5.0, mpg).unwrap();
        assert!(s.min < s.max);
        assert_eq!((s.min_index, s.max_index), (2, 3));
        assert!((s.mean - 235.215 / 10.0).abs() < 1e-9);
        let cut = range_stats(&TIMES, &[10.0, 0.0, 10.0, 0.0, 10.0, 0.0], 0.0, 5.0, mpg).unwrap();
        assert!((cut.mean - 235.215 / 5.0).abs() < 1e-9);
    }
}

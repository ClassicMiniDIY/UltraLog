//! Find by condition: the places in a log where a formula is true, for the Log Viewer.

use std::ops::RangeInclusive;

/// The find box of one tab. Session-only. It searches the tab's own file (log A).
#[derive(Clone, Debug, Default)]
pub struct FindState {
    pub formula: String,
    /// Result of the last search, dropped when the formula or the log's time axis changes.
    pub result: Option<Result<Vec<Place>, String>>,
}

impl FindState {
    /// The places found, empty without a successful search.
    pub fn places(&self) -> &[Place] {
        match &self.result {
            Some(Ok(places)) => places,
            _ => &[],
        }
    }
}

/// Consecutive records where the condition is true (both ends included).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub first: usize,
    pub last: usize,
}

/// The runs of `true`, in order.
pub fn places(hits: &[bool]) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    for (i, _) in hits.iter().enumerate().filter(|(_, hit)| **hit) {
        match out.last_mut() {
            Some(p) if p.last + 1 == i => p.last = i,
            _ => out.push(Place { first: i, last: i }),
        }
    }
    out
}

/// The place that holds `record`.
pub fn place_at(places: &[Place], record: usize) -> Option<usize> {
    let i = places.partition_point(|p| p.last < record);
    places
        .get(i)
        .is_some_and(|p| p.first <= record)
        .then_some(i)
}

/// The place to go to from `record`: the next one that starts after it, or the last one that
/// starts before it. Past the end it starts again from the other end.
pub fn step(places: &[Place], record: usize, forward: bool) -> Option<usize> {
    let last = places.len().checked_sub(1)?;
    Some(if forward {
        let i = places.partition_point(|p| p.first <= record);
        if i > last { 0 } else { i }
    } else {
        places
            .partition_point(|p| p.first < record)
            .checked_sub(1)
            .unwrap_or(last)
    })
}

/// The places to draw for a view of `times` in `t0..=t1`, as time spans. Places closer than
/// `gap` seconds are joined, so a noisy condition costs at most one span per pixel.
pub fn visible_spans(
    places: &[Place],
    times: &[f64],
    (t0, t1): (f64, f64),
    gap: f64,
) -> Vec<RangeInclusive<f64>> {
    let time = |i: usize| times.get(i).copied().unwrap_or(f64::INFINITY);
    let from = places.partition_point(|p| time(p.last) < t0);
    let mut out: Vec<RangeInclusive<f64>> = Vec::new();
    for p in &places[from..] {
        let (a, b) = (time(p.first), time(p.last));
        if a > t1 {
            break;
        }
        match out.last_mut() {
            Some(span) if a - *span.end() < gap => *span = *span.start()..=b,
            _ => out.push(a..=b),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(first: usize, last: usize) -> Place {
        Place { first, last }
    }

    #[test]
    fn runs_are_found_at_both_ends() {
        let hits = [true, true, false, true, false, false, true];
        assert_eq!(places(&hits), [p(0, 1), p(3, 3), p(6, 6)]);
        assert_eq!(places(&[false; 3]), []);
        assert_eq!(places(&[]), []);
    }

    #[test]
    fn stepping_wraps_and_never_stays() {
        let all = [p(2, 4), p(8, 9)];
        assert_eq!(step(&all, 0, true), Some(0));
        assert_eq!(step(&all, 2, true), Some(1));
        assert_eq!(step(&all, 8, true), Some(0));
        assert_eq!(step(&all, 8, false), Some(0));
        assert_eq!(step(&all, 2, false), Some(1));
        // From inside a place, back goes to its start
        assert_eq!(step(&all, 9, false), Some(1));
        assert_eq!(step(&[], 5, true), None);
        assert_eq!(place_at(&all, 3), Some(0));
        assert_eq!(place_at(&all, 5), None);
        assert_eq!(place_at(&all, 10), None);
    }

    #[test]
    fn spans_join_below_a_pixel_and_stay_in_view() {
        let times: Vec<f64> = (0..100).map(f64::from).collect();
        let all = [p(0, 1), p(10, 12), p(13, 14), p(30, 31), p(90, 95)];
        assert_eq!(
            visible_spans(&all, &times, (5.0, 40.0), 2.0),
            [10.0..=14.0, 30.0..=31.0]
        );
        // A place longer than the view still shows
        assert_eq!(
            visible_spans(&all, &times, (92.0, 93.0), 0.1),
            [90.0..=95.0]
        );
    }
}

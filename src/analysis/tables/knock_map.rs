//! Knock map (roadmap item 8, `docs/plans/2026-12-16-knock-map.md`).
//!
//! Knock events over RPM × load, with the knocks counted and the worst retard per cell.
//!
//! - **Events, not samples (K1).** With a knock counter mapped, every record where the counter
//!   rises is one event and its value is the rise. Without one, every run of the retard above the
//!   threshold is one event, placed at its peak. With both, the counter decides the events and the
//!   retard gives the worst value in the window after each.
//! - **Per-cylinder channels are read together (K2).** The mapped channel and the channels whose
//!   name is the same apart from its digits (`Cyl1 Timing Cor` .. `Cyl6 Timing Cor`) are one:
//!   rises are summed, the retard is the worst cylinder.
//! - **Sign as the Health check (K3).** A name with *retard* is an amount, either sign; any other
//!   correction is negative when it takes timing out. A constant channel is a setting.
//! - **Only with the engine running (K4).** An event in the first second after a start or in the
//!   2 s before a stop is rejected: one ECU counts 2,500 while it stalls.

use std::collections::HashMap;
use std::ops::Range;

use super::channel_map::{ChannelMapping, ChannelRole, LoadKind, RoleSpec};
use super::events::mask_invalid;
use super::{
    AxisSpec, GeneratorContext, MeasureSpec, RejectReason, RunReport, TableAnalyzer, TableEvent,
    TableParam, TableParamKind, mapped_column, param_f64, required_column,
};
use crate::analysis::{AnalysisError, AnalyzerConfig, timed_analyze};
use crate::parsers::types::Log;

pub const ID: &str = "knock_map";

/// Measure keys; `MeasureSpec::aggregate` sums the first and takes the maximum of the second.
pub const KNOCKS: &str = "knocks";
pub const WORST_RETARD: &str = "worst_retard";

/// RPM above which the engine counts as running.
const RUNNING_RPM: f64 = 400.0;
/// An event this soon after a start is not used.
const AFTER_START_S: f64 = 1.0;
/// An event this soon before a stop is not used.
const BEFORE_STOP_S: f64 = 2.0;

#[derive(Clone, Debug, PartialEq)]
pub struct KnockMapGenerator {
    /// Retard (degrees) above which a run counts as a knock event when no counter is mapped.
    pub threshold_deg: f64,
    /// With a counter, the worst retard is read over this many seconds from the event.
    pub retard_window_s: f64,
}

impl Default for KnockMapGenerator {
    fn default() -> Self {
        Self {
            threshold_deg: 0.5,
            retard_window_s: 1.0,
        }
    }
}

impl KnockMapGenerator {
    pub fn measures_list() -> Vec<MeasureSpec> {
        vec![
            MeasureSpec {
                key: KNOCKS,
                label: "Knocks",
                unit: "",
                decimals: 0,
            },
            MeasureSpec {
                key: WORST_RETARD,
                label: "Worst retard",
                unit: "°",
                decimals: 1,
            },
        ]
    }
}

/// The channel named `name` and the channels whose name is the same apart from its digits and
/// whose unit is the same (K2), each as a column as long as `times`.
fn family(log: &Log, name: &str) -> Vec<(String, Vec<f64>)> {
    fn key(name: &str) -> String {
        let mut out = String::new();
        for ch in name.chars() {
            if ch.is_ascii_digit() {
                if !out.ends_with('#') {
                    out.push('#');
                }
            } else {
                out.push(ch);
            }
        }
        out.to_lowercase()
    }
    let Some(own) = log.channels.iter().position(|c| c.name() == name) else {
        return Vec::new();
    };
    let own_key = key(name);
    let unit = log.channels[own].unit();
    let n = log.times.len();
    log.channels
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            *i == own || (own_key.contains('#') && key(&c.name()) == own_key && c.unit() == unit)
        })
        .filter_map(|(i, c)| {
            let values = log.channel(i)?;
            // ECU "no reading" sentinels become NaN before any math
            (values.len() == n).then(|| (c.name(), mask_invalid(values, None)))
        })
        .collect()
}

fn constant(values: &[f64]) -> bool {
    let mut finite = values.iter().filter(|v| v.is_finite());
    let Some(first) = finite.next() else {
        return true;
    };
    finite.all(|v| v == first)
}

/// Timing taken out per record, the worst channel of the family (K2, K3). `None` when every
/// channel is constant.
fn retard_series(family: &[(String, Vec<f64>)], n: usize) -> Option<Vec<f64>> {
    let mut out = vec![f64::NAN; n];
    let mut any = false;
    for (name, values) in family {
        if constant(values) {
            continue;
        }
        any = true;
        let lower = name.to_lowercase();
        let amount = lower.contains("retard") || lower.contains("knockr");
        for (o, &v) in out.iter_mut().zip(values) {
            let taken = if amount { v.abs() } else { -v };
            if taken.is_finite() {
                // Timing added is not knock; `f64::max` ignores the NaN the series starts with
                *o = o.max(taken.max(0.0));
            }
        }
    }
    any.then_some(out)
}

/// The counter rise per record, summed over the family. A fall is a reset, not an event, and
/// nothing is compared across the join of two recordings: the knocks counted while logging was
/// stopped are not in any cell. Segments are recordings cut at gaps in time.
fn rises(family: &[(String, Vec<f64>)], segments: &[Range<usize>], n: usize) -> Vec<f64> {
    let mut out = vec![0.0; n];
    for (_, values) in family {
        for seg in segments {
            for i in seg.start + 1..seg.end {
                let d = values[i] - values[i - 1];
                if d.is_finite() && d > 0.0 {
                    out[i] += d;
                }
            }
        }
    }
    out
}

/// Whether the engine has run for at least [`AFTER_START_S`] and will not stop within
/// [`BEFORE_STOP_S`] (K4), per recording. A recording that begins or ends with the engine
/// running has no start or stop there. A masked RPM sample keeps the state before it.
fn running(times: &[f64], rpm: &[f64], segments: &[Range<usize>]) -> Vec<bool> {
    let mut ok = vec![false; times.len()];
    for seg in segments {
        let mut on = Vec::with_capacity(seg.len());
        let mut last = false;
        for &r in &rpm[seg.clone()] {
            if !r.is_nan() {
                last = r > RUNNING_RPM;
            }
            on.push(last);
        }
        let mut started = if on.first() == Some(&true) {
            f64::NEG_INFINITY
        } else {
            f64::NAN
        };
        for (k, i) in seg.clone().enumerate() {
            if on[k] {
                if started.is_nan() {
                    started = times[i];
                }
                ok[i] = times[i] - started >= AFTER_START_S;
            } else {
                started = f64::NAN;
            }
        }
        let mut stop = f64::INFINITY;
        for (k, i) in seg.clone().enumerate().rev() {
            if !on[k] {
                stop = times[i];
            }
            ok[i] = ok[i] && stop - times[i] > BEFORE_STOP_S;
        }
    }
    ok
}

impl TableAnalyzer for KnockMapGenerator {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Knock Map"
    }

    fn description(&self) -> &'static str {
        "Where the engine knocked: the knocks the ECU counted and the most timing it took out, \
         per RPM and load cell."
    }

    fn roles(&self) -> Vec<RoleSpec> {
        vec![
            RoleSpec::required(ChannelRole::Rpm),
            RoleSpec::optional(ChannelRole::Map),
            RoleSpec::optional(ChannelRole::Tps),
            RoleSpec::optional(ChannelRole::KnockCount),
            RoleSpec::optional(ChannelRole::KnockRetard),
        ]
    }

    fn measures(&self) -> Vec<MeasureSpec> {
        Self::measures_list()
    }

    fn default_axes(&self, log: &Log, mapping: &ChannelMapping) -> (AxisSpec, AxisSpec) {
        let rpm = mapped_column(log, mapping, ChannelRole::Rpm)
            .ok()
            .flatten()
            .map(|v| mask_invalid(&v, Some((0.0, 20_000.0))))
            .unwrap_or_default();
        let fallback_rpm: Vec<f64> = (1..=16).map(|i| i as f64 * 500.0).collect();
        let x = AxisSpec::from_data("RPM", "", &rpm, 500.0, &fallback_rpm);
        let y = match mapping.load_kind {
            LoadKind::Map => {
                let map = mapped_column(log, mapping, ChannelRole::Map)
                    .ok()
                    .flatten()
                    .map(|v| mask_invalid(&v, Some((-110.0, 600.0))))
                    .unwrap_or_default();
                let fallback: Vec<f64> = (0..=15).map(|i| i as f64 * 20.0).collect();
                AxisSpec::from_data("MAP", "kPa", &map, 20.0, &fallback)
            }
            LoadKind::Tps => {
                let tps = mapped_column(log, mapping, ChannelRole::Tps)
                    .ok()
                    .flatten()
                    .map(|v| mask_invalid(&v, Some((0.0, 100.0))))
                    .unwrap_or_default();
                let fallback: Vec<f64> = (0..=10).map(|i| i as f64 * 10.0).collect();
                AxisSpec::from_data("TPS", "%", &tps, 10.0, &fallback)
            }
        };
        (x, y)
    }

    fn analyze(
        &self,
        log: &Log,
        log_name: &str,
        mapping: &ChannelMapping,
        axes: &(AxisSpec, AxisSpec),
        _ctx: &GeneratorContext<'_>,
    ) -> Result<(Vec<TableEvent>, RunReport), AnalysisError> {
        let times = &log.times;
        let n = times.len();
        if n < 2 {
            return Err(AnalysisError::InsufficientData { needed: 2, got: n });
        }
        let rpm = mask_invalid(
            &required_column(log, mapping, ChannelRole::Rpm)?,
            Some((0.0, 20_000.0)),
        );
        let load = match mapping.load_kind {
            LoadKind::Map => mask_invalid(
                &required_column(log, mapping, ChannelRole::Map)?,
                Some((-110.0, 600.0)),
            ),
            LoadKind::Tps => mask_invalid(
                &required_column(log, mapping, ChannelRole::Tps)?,
                Some((0.0, 100.0)),
            ),
        };
        let counter = mapping
            .get(ChannelRole::KnockCount)
            .map(|name| family(log, name));
        let retard_family = mapping
            .get(ChannelRole::KnockRetard)
            .map(|name| family(log, name));
        if counter.is_none() && retard_family.is_none() {
            return Err(AnalysisError::MissingChannel(
                "Knock count or Knock retard".to_string(),
            ));
        }
        for (role, fam) in [
            (ChannelRole::KnockCount, &counter),
            (ChannelRole::KnockRetard, &retard_family),
        ] {
            if fam.as_ref().is_some_and(Vec::is_empty) {
                return Err(AnalysisError::MissingChannel(
                    mapping.get(role).unwrap_or_default().to_string(),
                ));
            }
        }
        let retard = retard_family.as_ref().and_then(|f| retard_series(f, n));
        // The recordings, cut at gaps in time as the Health report cuts them
        let segments = crate::analysis::health::cut_at_gaps(times, &log.columns.recordings()).0;
        let ok = running(times, &rpm, &segments);
        // The end (exclusive) of the recording each record is in
        let mut segment_end = vec![n; n];
        for seg in &segments {
            segment_end[seg.clone()].fill(seg.end);
        }

        let (events, elapsed) = timed_analyze(|| {
            let mut events = Vec::new();
            let mut push = |i: usize, knocks: f64, worst: f64, note: String| {
                let (r, l) = (rpm[i], load[i]);
                let reject = if !ok[i] {
                    Some(RejectReason::NotRunning)
                } else if !r.is_finite() || !l.is_finite() {
                    Some(RejectReason::InvalidSamples)
                } else if axes.0.bin_index(r).is_none() || axes.1.bin_index(l).is_none() {
                    Some(RejectReason::OutOfAxis)
                } else {
                    None
                };
                events.push(TableEvent {
                    log_id: 0,
                    log_name: log_name.to_string(),
                    time: times[i],
                    rpm: r,
                    axis_value: l,
                    values: vec![knocks, worst],
                    quality: 1.0,
                    reject,
                    note,
                });
            };
            match &counter {
                Some(fam) => {
                    let rise = rises(fam, &segments, n);
                    for i in 1..n {
                        if rise[i] <= 0.0 {
                            continue;
                        }
                        let worst = retard.as_ref().map_or(f64::NAN, |ret| {
                            let end = times[i] + self.retard_window_s;
                            (i..segment_end[i])
                                .take_while(|&j| times[j] <= end)
                                .map(|j| ret[j])
                                .filter(|v| v.is_finite())
                                .fold(f64::NAN, f64::max)
                        });
                        push(i, rise[i], worst, format!("counter +{}", rise[i]));
                    }
                }
                None => {
                    let ret = retard.as_deref().unwrap_or(&[]);
                    let above = |i: usize| ret[i] > self.threshold_deg;
                    // A run never goes past the end of its recording
                    for seg in segments.iter().filter(|_| !ret.is_empty()) {
                        let mut i = seg.start;
                        while i < seg.end {
                            if !above(i) {
                                i += 1;
                                continue;
                            }
                            let start = i;
                            let mut peak = i;
                            while i < seg.end && above(i) {
                                if ret[i] > ret[peak] {
                                    peak = i;
                                }
                                i += 1;
                            }
                            let span = times[i - 1] - times[start];
                            push(
                                peak,
                                1.0,
                                ret[peak],
                                format!("retard {:.1}° for {span:.2} s", ret[peak]),
                            );
                        }
                    }
                }
            }
            events
        });
        let mut report = RunReport::from_events(log_name, &events);
        report.computation_time_ms = elapsed;
        if counter.is_some() && retard_family.is_some() && retard.is_none() {
            report
                .warnings
                .push("The knock retard channel never changes; worst retard is blank.".into());
        }
        if counter.is_none() && retard.is_none() {
            report
                .warnings
                .push("The knock retard channel never changes, so no knock is found.".into());
        }
        Ok((events, report))
    }

    fn params(&self) -> Vec<TableParam> {
        vec![
            TableParam {
                key: "threshold_deg",
                label: "Retard threshold (°)",
                tooltip: "Without a knock counter, a run of retard above this is one knock event.",
                kind: TableParamKind::Float {
                    min: 0.0,
                    max: 10.0,
                    speed: 0.1,
                },
            },
            TableParam {
                key: "retard_window_s",
                label: "Retard window (s)",
                tooltip: "With a knock counter, the worst retard is read over this long from each event.",
                kind: TableParamKind::Float {
                    min: 0.1,
                    max: 5.0,
                    speed: 0.1,
                },
            },
        ]
    }

    fn get_config(&self) -> AnalyzerConfig {
        let mut p = HashMap::new();
        p.insert("threshold_deg".into(), self.threshold_deg.to_string());
        p.insert("retard_window_s".into(), self.retard_window_s.to_string());
        AnalyzerConfig {
            id: ID.to_string(),
            name: self.name().to_string(),
            parameters: p,
        }
    }

    fn set_config(&mut self, config: &AnalyzerConfig) {
        self.threshold_deg = param_f64(config, "threshold_deg", self.threshold_deg).max(0.0);
        self.retard_window_s = param_f64(config, "retard_window_s", self.retard_window_s).max(0.0);
    }

    fn clone_box(&self) -> Box<dyn TableAnalyzer> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tables::synthetic::SyntheticLog;
    use crate::analysis::tables::{GeneratorKind, TableAccumulator};

    fn axes() -> (AxisSpec, AxisSpec) {
        (
            AxisSpec::new("RPM", "", vec![0.0, 2000.0, 4000.0, 6000.0]),
            AxisSpec::new("MAP", "kPa", vec![0.0, 100.0, 200.0]),
        )
    }

    fn mapping(roles: &[(ChannelRole, &str)]) -> ChannelMapping {
        let mut m = ChannelMapping::default();
        for (role, name) in roles {
            m.set(*role, Some(name.to_string()));
        }
        m
    }

    /// 60 s at 10 Hz: 3000 RPM and 150 kPa from 10 s, 5000 RPM from 30 s.
    fn log() -> SyntheticLog {
        let mut s = SyntheticLog::new(10.0, 60.0);
        let n = s.times.len();
        let rpm: Vec<f64> = s
            .times
            .iter()
            .map(|&t| if t < 30.0 { 3000.0 } else { 5000.0 })
            .collect();
        s.add("RPM", rpm);
        s.add("MAP", vec![150.0; n]);
        s
    }

    fn run(
        s: &SyntheticLog,
        roles: &[(ChannelRole, &str)],
    ) -> (Vec<TableEvent>, RunReport, TableAccumulator) {
        let mut roles = roles.to_vec();
        roles.extend([(ChannelRole::Rpm, "RPM"), (ChannelRole::Map, "MAP")]);
        let g = KnockMapGenerator::default();
        let (mut events, report) = g
            .analyze(
                &s.log,
                "x",
                &mapping(&roles),
                &axes(),
                &GeneratorContext::default(),
            )
            .unwrap();
        for e in &mut events {
            e.log_id = 1;
        }
        let mut acc = TableAccumulator::new(GeneratorKind::KnockMap, axes(), g.measures());
        acc.add_log(1, "x", events.clone(), report.clone());
        (events, report, acc)
    }

    #[test]
    fn a_counter_sums_its_rises_and_ignores_a_reset() {
        let mut s = log();
        // +2 at 15 s, +1 at 20 s, a reset to 0 at 25 s, +4 at 40 s
        let count: Vec<f64> = s
            .times
            .iter()
            .map(|&t| match t {
                t if t < 15.0 => 0.0,
                t if t < 20.0 => 2.0,
                t if t < 25.0 => 3.0,
                t if t < 40.0 => 0.0,
                _ => 4.0,
            })
            .collect();
        s.add("Knock Count", count);
        let (events, _, acc) = run(&s, &[(ChannelRole::KnockCount, "Knock Count")]);
        assert_eq!(events.len(), 3);
        let knocks = acc.grid(0);
        assert_eq!(knocks.cell(1, 1).unwrap().median, 3.0, "3000 RPM, 150 kPa");
        assert_eq!(knocks.cell(1, 2).unwrap().median, 4.0, "5000 RPM");
        assert!(knocks.cell(0, 0).unwrap().is_empty());
        // No retard channel: the worst retard is blank
        assert!(acc.grid(1).cell(1, 1).unwrap().is_empty());
    }

    #[test]
    fn retard_runs_are_events_and_the_worst_cylinder_counts() {
        let mut s = log();
        let n = s.times.len();
        let mut cyl1 = vec![0.0; n];
        let mut cyl2 = vec![0.0; n];
        // One run on cylinder 1 (peak -2.0), one on cylinder 2 (peak -3.5)
        for (i, &t) in s.times.iter().enumerate() {
            if (15.0..15.5).contains(&t) {
                cyl1[i] = if t < 15.2 { -1.0 } else { -2.0 };
            }
            if (35.0..36.0).contains(&t) {
                cyl2[i] = -3.5;
            }
        }
        s.add("Cyl1 Timing Cor", cyl1);
        s.add("Cyl2 Timing Cor", cyl2);
        let (events, _, acc) = run(&s, &[(ChannelRole::KnockRetard, "Cyl1 Timing Cor")]);
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(acc.grid(1).cell(1, 1).unwrap().median, 2.0);
        assert_eq!(acc.grid(1).cell(1, 2).unwrap().median, 3.5);
        assert_eq!(acc.grid(0).cell(1, 2).unwrap().median, 1.0);
    }

    #[test]
    fn a_counter_reads_the_worst_retard_after_each_event() {
        let mut s = log();
        let count: Vec<f64> = s.times.iter().map(|&t| (t >= 15.0) as u8 as f64).collect();
        let retard: Vec<f64> = s
            .times
            .iter()
            .map(|&t| if (15.3..16.0).contains(&t) { 4.0 } else { 0.0 })
            .collect();
        s.add("Knock Count", count);
        s.add("Knock Retard", retard);
        let (events, _, _) = run(
            &s,
            &[
                (ChannelRole::KnockCount, "Knock Count"),
                (ChannelRole::KnockRetard, "Knock Retard"),
            ],
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].values, vec![1.0, 4.0]);
    }

    #[test]
    fn knock_at_a_stall_is_not_used() {
        let mut s = log();
        // The engine stops at 50 s, and the counter jumps by 2500 just before
        let rpm: Vec<f64> = s
            .times
            .iter()
            .map(|&t| if t < 50.0 { 3000.0 } else { 0.0 })
            .collect();
        s.replace("RPM", rpm);
        let count: Vec<f64> = s
            .times
            .iter()
            .map(|&t| if t < 49.0 { 0.0 } else { 2500.0 })
            .collect();
        s.add("Knock Count", count);
        let (events, report, acc) = run(&s, &[(ChannelRole::KnockCount, "Knock Count")]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].reject, Some(RejectReason::NotRunning));
        assert_eq!(
            report.summary(),
            "1 events found · 1 rejected: 1 engine not running"
        );
        assert!(acc.grid(0).cell(1, 1).unwrap().is_empty());
    }

    #[test]
    fn a_log_that_starts_mid_pull_keeps_its_first_second() {
        let mut s = log();
        let retard: Vec<f64> = s
            .times
            .iter()
            .map(|&t| if (0.3..0.6).contains(&t) { 3.0 } else { 0.0 })
            .collect();
        s.add("Knock Retard", retard);
        let (events, _, _) = run(&s, &[(ChannelRole::KnockRetard, "Knock Retard")]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].reject, None);
    }

    #[test]
    fn a_sentinel_is_not_knock() {
        let mut s = log();
        let n = s.times.len();
        let mut cor = vec![0.0; n];
        cor[300] = -2147483617.0;
        cor[400] = -2.0;
        s.add("Knock Correction", cor);
        let (events, _, _) = run(&s, &[(ChannelRole::KnockRetard, "Knock Correction")]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].values, vec![1.0, 2.0]);
    }

    #[test]
    fn nothing_is_counted_across_a_recording_join() {
        let mut s = log();
        let count: Vec<f64> = s
            .times
            .iter()
            .map(|&t| match t {
                t if t < 15.0 => 0.0,
                t if t < 30.0 => 1.0,
                _ => 40.0,
            })
            .collect();
        s.add("Knock Count", count);
        // Logging stops for 100 s at 30 s (record 300)
        for t in &mut s.log.times[300..] {
            *t += 100.0;
        }
        let (events, _, acc) = run(&s, &[(ChannelRole::KnockCount, "Knock Count")]);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(acc.grid(0).cell(1, 1).unwrap().median, 1.0);
    }

    #[test]
    fn a_constant_retard_is_a_setting() {
        let mut s = log();
        let n = s.times.len();
        s.add("Knock Retard", vec![5.0; n]);
        let (events, report, _) = run(&s, &[(ChannelRole::KnockRetard, "Knock Retard")]);
        assert!(events.is_empty());
        assert_eq!(report.warnings.len(), 1);
    }
}

//! The Health tool: what the checks of [`crate::analysis::health`] found in a log, which checks
//! found nothing, and which could not run.

use crate::i18n::MCP_LOCALE;
use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui;
use rust_i18n::t;

use crate::analysis::health::{
    self, Check, Finding, HealthSetup, HealthSetupFile, Kind, Limits, ROLES, Reason, Report,
};
use crate::analysis::tables::channel_map::ChannelRole;
use crate::app::UltraLogApp;
use crate::markers::Marker;
use crate::state::{ActiveTool, LoadedFile};
use crate::ui::components::{self, Kind as Button, Status, icon};
use crate::ui::markers::MAX_MARK_ALL;
use crate::ui::pulls::{candidate_names, channel_picker, number, section};
use crate::ui::theme::tokens::space;

/// Places of one finding in an MCP answer.
const MAX_PLACES_LISTED: usize = 100;

pub struct HealthState {
    /// Check every log when it opens.
    pub(crate) auto: bool,
    pub(crate) limits: Limits,
    /// Where the channel picks per log are kept; `None` in tests.
    pub(crate) dir: Option<PathBuf>,
    /// The picks of the open logs.
    setups: HashMap<u64, HealthSetupFile>,
    /// The place shown of each finding, by log and position in the report.
    place: HashMap<(u64, usize), usize>,
    /// A limit changed, and the reports are from before.
    pub(super) stale: bool,
    /// *Change limit* on a finding: the row of the Limits section to show, and the time
    /// (`InputState::time`) it was asked for, and whether it was scrolled into view yet.
    /// The row is marked for a short time.
    focus_limit: Option<(LimitRow, f64, bool)>,
}

/// A row of the Limits section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LimitRow {
    Lean,
    Duty,
    FuelPressure,
    Knock,
    Coolant,
    BatteryLow,
    BatteryHigh,
}

impl LimitRow {
    fn id(self) -> &'static str {
        match self {
            Self::Lean => "lean",
            Self::Duty => "duty",
            Self::FuelPressure => "fuel_pressure",
            Self::Knock => "knock",
            Self::Coolant => "coolant",
            Self::BatteryLow => "battery_low",
            Self::BatteryHigh => "battery_high",
        }
    }

    /// The row that holds the limit a finding went over. `None` for a finding with no
    /// limit of the user's (lean without a target is a fixed 1.05 λ).
    pub(crate) fn of(kind: Kind) -> Option<Self> {
        Some(match kind {
            Kind::LeanOfTarget => Self::Lean,
            Kind::Duty => Self::Duty,
            Kind::FuelPressureLow => Self::FuelPressure,
            Kind::KnockRetard => Self::Knock,
            Kind::CoolantHot | Kind::CoolantWarm => Self::Coolant,
            Kind::BatteryLow | Kind::BatteryLowish => Self::BatteryLow,
            Kind::BatteryHigh => Self::BatteryHigh,
            _ => return None,
        })
    }
}

/// How long *Change limit* keeps its row marked, in seconds.
const FOCUS_S: f64 = 2.5;

impl Default for HealthState {
    fn default() -> Self {
        Self {
            auto: true,
            limits: Limits::default(),
            dir: None,
            setups: HashMap::new(),
            place: HashMap::new(),
            stale: false,
            focus_limit: None,
        }
    }
}

impl HealthState {
    pub fn new(auto: bool, limits: Limits) -> Self {
        Self {
            auto,
            limits,
            dir: crate::settings::UserSettings::get_config_dir().map(|d| d.join("health")),
            ..Self::default()
        }
    }

    pub(crate) fn forget(&mut self, load_id: u64) {
        self.setups.remove(&load_id);
        self.place.retain(|(id, _), _| *id != load_id);
    }
}

/// The saved picks of a log.
fn read_setup(dir: Option<&PathBuf>, file: &LoadedFile) -> HealthSetupFile {
    match (dir, &file.content_id) {
        (Some(dir), Some(id)) => HealthSetupFile::load_from(dir.join(format!("{id}.json"))),
        _ => HealthSetupFile::default(),
    }
}

/// Check a log that has just been read. Runs on the loading thread.
pub(crate) fn check_loaded(
    file: &mut LoadedFile,
    dir: Option<&PathBuf>,
    limits: &Limits,
    custom: &HashMap<String, String>,
) {
    let saved = read_setup(dir, file);
    let setup = saved.items.first().cloned().unwrap_or_default();
    file.health = Some(health::run(file, &setup, limits, custom));
}

fn title(kind: Kind) -> String {
    title_in(kind, &rust_i18n::locale())
}

fn title_in(kind: Kind, locale: &str) -> String {
    t!(format!("health.found.{}", kind.id()), locale = locale).to_string()
}

fn check_name(check: Check) -> String {
    t!(format!("health.check.{}", check.id())).to_string()
}

fn reason_text(reason: &Reason) -> String {
    reason_text_in(reason, &rust_i18n::locale())
}

/// The text of a reason in one language; MCP asks for English (P1).
fn reason_text_in(reason: &Reason, locale: &str) -> String {
    match reason {
        Reason::NoChannel(role) => {
            t!(
                "health.reason.no_channel",
                locale = locale,
                what = crate::ui::channel_list::role_label_in(*role, locale)
            )
        }
        Reason::Constant(c) => t!("health.reason.constant", locale = locale, channel = c),
        Reason::Implausible(c) => t!("health.reason.implausible", locale = locale, channel = c),
        Reason::LambdaStill(c) => t!("health.reason.still", locale = locale, channel = c),
        Reason::NeverRunning => t!("health.reason.never_running", locale = locale),
        Reason::NeverUnderLoad => t!("health.reason.never_under_load", locale = locale),
        Reason::LeanBurn => t!("health.reason.lean_burn", locale = locale),
        Reason::OffsetTooLarge => t!("health.reason.offset", locale = locale),
        Reason::FormatHasNoMarks => t!("health.reason.no_marks", locale = locale),
    }
    .to_string()
}

/// The unit a finding's value is stored in, its decimals, and whether the display unit can
/// differ. Health works in °C, λ, %, V and degrees whatever the display units are.
fn stored_unit(kind: Kind) -> Option<(&'static str, usize, bool)> {
    Some(match kind {
        Kind::LeanOfTarget | Kind::Duty | Kind::FuelPressureLow => ("%", 0, false),
        Kind::Lean => ("λ", 2, true),
        Kind::KnockRetard => ("°", 1, false),
        Kind::CoolantHot | Kind::CoolantWarm => ("°C", 0, true),
        Kind::BatteryLow | Kind::BatteryLowish | Kind::BatteryHigh => ("V", 1, false),
        Kind::NoReading | Kind::NoReadingAtStart | Kind::Gaps | Kind::LambdaOffScale => {
            ("s", 1, false)
        }
        Kind::KnockCounted
        | Kind::TriggerErrors
        | Kind::TriggerErrorsCranking
        | Kind::Recordings => ("", 0, false),
        // Readings per second
        Kind::LambdaSlow => ("Hz", 1, false),
        Kind::LampOn | Kind::TimeUnitAssumed | Kind::LambdaStill => return None,
    })
}

/// The checks that could not run, with the checks of one reason together.
fn not_run_lines(report: &Report) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (check, reason) in &report.not_run {
        let (name, why) = (check_name(*check), reason_text(reason));
        match out.iter_mut().find(|(_, w)| *w == why) {
            Some((names, _)) => *names = format!("{names}, {name}"),
            None => out.push((name, why)),
        }
    }
    out
}

/// Checks that ran and have no finding, notes included.
fn nothing_found(report: &Report) -> Vec<Check> {
    let found = |c: &Check| report.findings.iter().any(|f| f.kind.check() == Some(*c));
    report.ran.iter().copied().filter(|c| !found(c)).collect()
}

impl UltraLogApp {
    /// A value of a finding in the user's units.
    fn health_value(&self, kind: Kind, value: f64) -> Option<(f64, String, usize)> {
        let (unit, decimals, convert) = stored_unit(kind)?;
        if kind == Kind::LambdaSlow {
            return Some((value, t!("health.per_second").into(), decimals));
        }
        if !convert {
            return Some((value, unit.to_string(), decimals));
        }
        let (v, u) = self.unit_preferences.convert_value(value, unit);
        Some((v, u.to_string(), decimals))
    }

    /// The unit the screen shows for a finding, when it is not the stored one.
    fn health_display_unit(&self, kind: Kind) -> Option<String> {
        let (unit, _, convert) = stored_unit(kind)?;
        let shown = self.unit_preferences.convert_value(1.0, unit).1;
        (convert && shown != unit).then(|| shown.to_string())
    }

    fn health_number(&self, kind: Kind, value: f64) -> Option<String> {
        let (v, unit, decimals) = self.health_value(kind, value)?;
        Some(format!("{v:.decimals$} {unit}").trim_end().to_string())
    }

    /// The limit a finding went over.
    fn health_limit(&self, kind: Kind) -> Option<f64> {
        limit_of(&self.health.limits, kind)
    }

    /// The figures of a finding in one line.
    fn health_details(&self, f: &Finding) -> String {
        let mut parts = Vec::new();
        parts.extend(f.channel.clone());
        let counted = matches!(
            f.kind,
            Kind::KnockCounted | Kind::TriggerErrors | Kind::TriggerErrorsCranking
        );
        if counted {
            let sum: f64 = f.values.iter().sum();
            parts.push(t!("health.counted", count = format!("{sum:.0}")).into());
        } else if f.kind == Kind::Recordings {
            let count = format!("{:.0}", f.worst);
            parts.push(t!("health.recordings_count", count = count).into());
        } else if let Some(worst) = self.health_number(f.kind, f.worst) {
            let limit = self.health_limit(f.kind);
            parts.push(match limit.and_then(|l| self.health_number(f.kind, l)) {
                Some(limit) => t!("health.worst_limit", value = worst, limit = limit).into(),
                // One number is the whole remark
                None if f.places.is_empty() => worst,
                None => t!("health.worst", value = worst).into(),
            });
        }
        if !f.places.is_empty() {
            parts.push(t!("health.places", count = f.places.len()).into());
        }
        if f.total_s > 0.0 && !counted {
            parts.push(t!("health.total", seconds = format!("{:.1}", f.total_s)).into());
        }
        parts.join(" · ")
    }

    // ---- The reports ---------------------------------------------------------------------------

    pub(crate) fn health_setup(&mut self, file_index: usize) -> HealthSetup {
        let file = &self.files[file_index];
        let load_id = file.load_id;
        if !self.health.setups.contains_key(&load_id) {
            let mut saved = read_setup(self.health.dir.as_ref(), file);
            let warning = saved.take_load_warning();
            self.health.setups.insert(load_id, saved);
            if let Some(details) = warning {
                self.show_toast_warning(&t!("health.load_problem", details = details));
            }
        }
        let saved = &self.health.setups[&load_id];
        saved.items.first().cloned().unwrap_or_default()
    }

    /// Run the checks on a log again.
    pub(crate) fn refresh_health(&mut self, file_index: usize) {
        let setup = self.health_setup(file_index);
        let file = &self.files[file_index];
        let (limits, custom) = (&self.health.limits, &self.custom_normalizations);
        let report = health::run(file, &setup, limits, custom);
        let load_id = file.load_id;
        self.health.place.retain(|(id, _), _| *id != load_id);
        // The bar counts the places of the report before
        self.drop_review_of(load_id, Some(ActiveTool::Health));
        // Picks and field names choose the starter views too (V6)
        self.starter.forget(load_id);
        self.files[file_index].health = Some(report);
    }

    /// The report of a log, worked out now if it has none.
    pub(crate) fn health_report(&mut self, file_index: usize) -> Option<&Report> {
        if self.files.get(file_index)?.health.is_none() {
            self.refresh_health(file_index);
        }
        self.files[file_index].health.as_ref()
    }

    /// Once per frame: a changed limit counts when the mouse button is up, not while a number is
    /// dragged.
    pub(crate) fn settle_health_limits(&mut self, button_down: bool) {
        if button_down || !std::mem::take(&mut self.health.stale) {
            return;
        }
        for i in 0..self.files.len() {
            if self.files[i].health.is_some() {
                self.refresh_health(i);
            }
        }
    }

    /// Change the channel picks of a log, save them and check the log again.
    pub(crate) fn change_health_setup(
        &mut self,
        file_index: usize,
        change: impl FnOnce(&mut HealthSetup),
    ) {
        self.health_setup(file_index);
        let file = &self.files[file_index];
        let (load_id, content_id) = (file.load_id, file.content_id.clone());
        let saved = self.health.setups.get_mut(&load_id).expect("just read");
        saved.refresh();
        if saved.items.is_empty() {
            saved.items.push(HealthSetup::default());
        }
        change(&mut saved.items[0]);
        saved.items[0].name = file.name.clone();
        if let Err(details) = saved.save() {
            self.show_toast_error(&t!("pulls.save_failed", details = details));
        }
        self.refresh_health(file_index);
        // The same log open a second time has the same picks
        for i in 0..self.files.len() {
            let other = &self.files[i];
            if content_id.is_some() && other.load_id != load_id && other.content_id == content_id {
                self.health.setups.remove(&other.load_id);
                self.refresh_health(i);
            }
        }
    }

    // ---- Actions -------------------------------------------------------------------------------

    /// Open the log at one place of a finding, with the channels the check read.
    pub(crate) fn show_finding_in_log(&mut self, file_index: usize, finding: usize, place: usize) {
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let found = file.health.as_ref().and_then(|r| r.findings.get(finding));
        let Some((f, p)) = found.and_then(|f| Some((f, *f.places.get(place)?))) else {
            return;
        };
        let channels = &file.log.channels;
        let shown: Vec<usize> = f
            .shown
            .iter()
            .filter_map(|n| channels.iter().position(|c| c.name() == *n))
            .collect();
        let range = (file.log.times[p.first], file.log.times[p.last]);
        // A value and its target (lean: lambda and its target; fuel pressure and the expected
        // one) are shown on one scale (S4).
        let names: Vec<String> = shown.iter().map(|&i| channels[i].name()).collect();
        let members: Vec<crate::same_scale::Member> = shown
            .iter()
            .zip(&names)
            .map(|(&i, name)| {
                let values = file.log.channel(i).unwrap_or(&[]);
                crate::same_scale::Member {
                    name,
                    unit: channels[i].unit(),
                    range: crate::analysis::tables::binning::finite_bounds(values),
                    values,
                }
            })
            .collect();
        let together = crate::same_scale::scales(&members, true, &self.unit_preferences)
            .iter()
            .any(|s| s.clamp);
        let review = crate::ui::review::Review {
            source: ActiveTool::Health,
            load_id: file.load_id,
            title: title(f.kind),
            finding,
            at: place,
            count: f.places.len(),
        };
        self.show_range_in_log(file_index, range, p.first, &shown, 2.0, together);
        // The report shows the same place when the user goes back to it
        self.health.place.insert((review.load_id, finding), place);
        self.review = Some(review);
    }

    /// Put a range marker on the places of a finding.
    pub(crate) fn mark_finding(&mut self, file_index: usize, finding: usize) {
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let found = file.health.as_ref().and_then(|r| r.findings.get(finding));
        let Some(f) = found else {
            return;
        };
        let existing = self.markers(file_index);
        let total = f.places.len();
        let new: Vec<Marker> = f
            .places
            .iter()
            .zip(&f.values)
            .take(MAX_MARK_ALL)
            .filter_map(|(p, v)| {
                let text = match self.health_number(f.kind, *v) {
                    Some(v) => format!("{}: {v}", title(f.kind)),
                    None => title(f.kind),
                };
                Marker::new(file, p.first, Some(p.last), &text)
            })
            // A second click adds nothing
            .filter(|m| {
                !existing
                    .iter()
                    .any(|e| (e.first, e.last, &e.text) == (m.first, m.last, &m.text))
            })
            .collect();
        let wanted = new.len();
        if self.add_markers(file_index, new) == wanted {
            let marked = total.min(MAX_MARK_ALL);
            self.show_toast_success(&t!("markers.marked", count = marked, total = total));
        }
    }

    /// The report as plain text, for a forum post or an email.
    pub(crate) fn health_text(&self, file_index: usize) -> Option<String> {
        let file = self.files.get(file_index)?;
        let report = file.health.as_ref()?;
        let mut lines = vec![
            format!("{}: {}", t!("health.name"), file.name),
            t!("health.to_check", count = report.to_check()).into(),
            String::new(),
        ];
        for f in &report.findings {
            let word = if f.kind.is_note() {
                t!("health.note")
            } else {
                t!("health.check_word")
            };
            let details = self.health_details(f);
            let mut line = format!("[{word}] {}", title(f.kind));
            if !details.is_empty() {
                line += &format!(": {details}");
            }
            if let Some(p) = f.places.first() {
                let at = Self::format_time(file.log.times[p.first]);
                line += &format!(" · {}", t!("health.first_at", time = at));
            }
            lines.push(line);
        }
        let fine: Vec<String> = nothing_found(report).into_iter().map(check_name).collect();
        if !fine.is_empty() {
            lines.push(format!(
                "{}: {}",
                t!("health.nothing_found"),
                fine.join(", ")
            ));
        }
        for (names, why) in not_run_lines(report) {
            lines.push(format!("{}: {names} ({why})", t!("health.not_run")));
        }
        lines.push(String::new());
        lines.push(t!("health.disclaimer").into());
        Some(lines.join("\n"))
    }

    /// The report for MCP: English text, values in the stored units (P1, Q5, Q6).
    /// The report for MCP. With `limits` the checks run again with those limits over the app's
    /// own, and the result is not kept (R1): the screen keeps its report.
    pub(crate) fn health_info(
        &mut self,
        file_index: usize,
        limits: Option<&crate::ipc::commands::HealthLimitsParam>,
    ) -> Result<crate::ipc::commands::HealthInfo, String> {
        use crate::ipc::commands::{HealthFinding, HealthInfo, HealthNotRun, HealthPlace};
        let mut used = self.health.limits;
        let own;
        let report = if let Some(p) = limits {
            for (field, value, range) in [
                (&mut used.lean_pct, p.lean_pct, 0.0..=100.0),
                (&mut used.duty_pct, p.duty_pct, 0.0..=100.0),
                (
                    &mut used.fuel_pressure_pct,
                    p.fuel_pressure_pct,
                    0.0..=100.0,
                ),
                (&mut used.knock_deg, p.knock_deg, 0.0..=30.0),
                (&mut used.coolant_c, p.coolant_c, 50.0..=150.0),
                (&mut used.battery_low_v, p.battery_low_v, 5.0..=20.0),
                (&mut used.battery_high_v, p.battery_high_v, 5.0..=20.0),
            ] {
                if let Some(v) = value {
                    if !range.contains(&v) {
                        return Err(format!(
                            "A limit of {v} is outside {} to {}",
                            range.start(),
                            range.end()
                        ));
                    }
                    *field = v;
                }
            }
            if used.battery_low_v >= used.battery_high_v {
                return Err("battery_low_v must be below battery_high_v".to_string());
            }
            let setup = self.health_setup(file_index);
            own = health::run(
                &self.files[file_index],
                &setup,
                &used,
                &self.custom_normalizations,
            );
            &own
        } else {
            self.health_report(file_index);
            own = self.files[file_index].health.clone().unwrap_or_default();
            &own
        };
        let file = &self.files[file_index];
        let stored = |kind| stored_unit(kind).map(|u| u.0);
        Ok(HealthInfo {
            findings: report
                .findings
                .iter()
                .map(|f| HealthFinding {
                    id: f.kind.id().to_string(),
                    title: title_in(f.kind, MCP_LOCALE),
                    note_only: f.kind.is_note(),
                    channel: f.channel.clone(),
                    worst: stored(f.kind).map(|_| f.worst),
                    limit: stored(f.kind).and(limit_of(&used, f.kind)),
                    unit: stored(f.kind).filter(|u| !u.is_empty()).map(str::to_string),
                    display_unit: self.health_display_unit(f.kind),
                    total_seconds: f.total_s,
                    total_places: f.places.len(),
                    places: f
                        .places
                        .iter()
                        .zip(&f.values)
                        .take(MAX_PLACES_LISTED)
                        .map(|(p, v)| HealthPlace {
                            start_time: file.log.times[p.first],
                            end_time: file.log.times[p.last],
                            worst: stored(f.kind).map(|_| *v),
                        })
                        .collect(),
                })
                .collect(),
            nothing_found: nothing_found(report)
                .into_iter()
                .map(|c| c.id().to_string())
                .collect(),
            could_not_run: report
                .not_run
                .iter()
                .map(|(c, r)| HealthNotRun {
                    check: c.id().to_string(),
                    reason_id: r.id().to_string(),
                    reason: reason_text_in(r, MCP_LOCALE),
                })
                .collect(),
        })
    }

    // ---- Central view --------------------------------------------------------------------------

    pub(crate) fn render_health_view(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        let Some(file_index) = self.selected_file.filter(|i| *i < self.files.len()) else {
            ui.vertical_centered(|ui| {
                ui.add_space(30.0);
                ui.label(
                    egui::RichText::new(t!("analysis.no_file_loaded"))
                        .color(t.ink_subtle)
                        .heading(),
                );
            });
            return;
        };
        // Every compared log has a report of its own, in letter order
        let compared: Vec<usize> = self
            .active_tab
            .and_then(|i| self.tabs.get(i))
            .filter(|tab| tab.file_index == file_index)
            .map(|tab| {
                let mut others: Vec<_> =
                    tab.others.iter().map(|o| (o.role, o.file_index)).collect();
                others.sort();
                others.into_iter().map(|o| o.1).collect()
            })
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt("health_view")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.render_health_report(ui, file_index);
                let count = self.files.len();
                for other in compared.into_iter().filter(|o| *o < count) {
                    ui.add_space(space::SPACE_6);
                    self.render_health_report(ui, other);
                }
            });
    }

    fn render_health_report(&mut self, ui: &mut egui::Ui, file_index: usize) {
        enum Action {
            Place(usize, usize),
            Show(usize, usize),
            Mark(usize),
            Copy,
            Limit(LimitRow),
        }
        let t = self.tokens;
        if self.health_report(file_index).is_none() {
            return;
        }
        let mut action = None;
        let mut open_setup = false;
        let file = &self.files[file_index];
        let Some(report) = &file.health else {
            return;
        };
        ui.add_space(space::SPACE_3);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(&file.name).heading().strong());
            let (status, text) = card_line(report);
            ui.label(
                egui::RichText::new(format!("{} {text}", status.icon())).color(status.color(&t)),
            );
            let copy =
                components::button_sm(ui, Button::Secondary, Some(icon::COPY), t!("health.copy"));
            if copy.clicked() {
                action = Some(Action::Copy);
            }
        });
        ui.add_space(space::SPACE_2);

        for (i, f) in report.findings.iter().enumerate() {
            let (status, word) = if f.kind.is_note() {
                (Status::Info, t!("health.note"))
            } else {
                (Status::Warning, t!("health.check_word"))
            };
            egui::Frame::NONE
                .fill(t.bg_raised)
                .corner_radius(crate::ui::theme::tokens::radius::RADIUS_MD)
                .inner_margin(egui::Margin::symmetric(
                    space::SPACE_3 as i8,
                    space::SPACE_2 as i8,
                ))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    // The hint was a hover on the title with no sign that it was there (H4)
                    let hint = t!(format!("health.hint.{}", f.kind.id()));
                    let hint_id = egui::Id::unique(("health_hint", file.load_id, i));
                    let mut hint_open = ui.data(|d| d.get_temp(hint_id).unwrap_or(false));
                    ui.horizontal_wrapped(|ui| {
                        components::status_badge(ui, status, &word);
                        ui.label(egui::RichText::new(title(f.kind)).strong())
                            .on_hover_text(hint.as_ref());
                        let what = components::button_sm(
                            ui,
                            Button::Ghost,
                            Some(icon::INFO),
                            t!("health.what_this_means"),
                        );
                        if what.clicked() {
                            hint_open = !hint_open;
                            ui.data_mut(|d| d.insert_temp(hint_id, hint_open));
                        }
                        if let Some(row) = LimitRow::of(f.kind) {
                            let change = components::button_sm(
                                ui,
                                Button::Ghost,
                                None,
                                t!("health.change_limit"),
                            );
                            if change
                                .on_hover_text(t!("health.change_limit_tip"))
                                .clicked()
                            {
                                action = Some(Action::Limit(row));
                            }
                        }
                    });
                    let details = self.health_details(f);
                    if !details.is_empty() {
                        ui.label(egui::RichText::new(details).color(t.ink_muted));
                    }
                    if hint_open {
                        ui.label(egui::RichText::new(hint).small().color(t.ink_subtle));
                    }
                    if f.places.is_empty() {
                        return;
                    }
                    let last = f.places.len() - 1;
                    let at = self.health.place.get(&(file.load_id, i));
                    let at = at.copied().unwrap_or(0).min(last);
                    ui.horizontal_wrapped(|ui| {
                        if last > 0 {
                            let back =
                                components::icon_button(ui, icon::CARET_LEFT, t!("find.previous"));
                            if back.clicked() {
                                action = Some(Action::Place(i, at.checked_sub(1).unwrap_or(last)));
                            }
                        }
                        let time = Self::format_time(file.log.times[f.places[at].first]);
                        let mut text = format!("{} / {} · {time}", at + 1, last + 1);
                        let value = f.values.get(at).copied();
                        if let Some(v) = value.and_then(|v| self.health_number(f.kind, v)) {
                            text += &format!(" · {v}");
                        }
                        ui.label(egui::RichText::new(text).monospace());
                        if last > 0 {
                            let next =
                                components::icon_button(ui, icon::CARET_RIGHT, t!("find.next"));
                            if next.clicked() {
                                action =
                                    Some(Action::Place(i, if at == last { 0 } else { at + 1 }));
                            }
                        }
                        let show = components::button_sm(
                            ui,
                            Button::Secondary,
                            Some(icon::WAVEFORM),
                            t!("pulls.show_in_log"),
                        );
                        if show.clicked() {
                            action = Some(Action::Show(i, at));
                        }
                        let mark = components::button_sm(
                            ui,
                            Button::Ghost,
                            Some(icon::FLAG),
                            t!("pulls.mark_all"),
                        );
                        if mark.clicked() {
                            action = Some(Action::Mark(i));
                        }
                    });
                });
            ui.add_space(space::SPACE_2);
        }

        let fine: Vec<String> = nothing_found(report).into_iter().map(check_name).collect();
        if !fine.is_empty() {
            section(ui, &t!("health.nothing_found"));
            for name in fine {
                ui.label(
                    egui::RichText::new(format!("{} {name}", Status::Success.icon()))
                        .color(t.ink_muted),
                );
            }
        }
        let not_run = not_run_lines(report);
        if !not_run.is_empty() {
            section(ui, &t!("health.not_run"));
            for (names, why) in not_run {
                ui.label(egui::RichText::new(format!("{names}: {why}")).color(t.ink_muted));
            }
            ui.label(
                egui::RichText::new(t!("health.not_run_hint"))
                    .small()
                    .color(t.ink_subtle),
            );
            // The hint names the side panel: a door to it (C3)
            if self.active_panel != crate::state::ActivePanel::ToolProperties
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
        }
        ui.add_space(space::SPACE_3);
        ui.label(
            egui::RichText::new(format!("{} {}", icon::INFO, t!("health.disclaimer")))
                .small()
                .color(t.ink_subtle),
        );

        let load_id = file.load_id;
        if open_setup {
            // The hint is about channels: their section is closed until it is asked for
            components::section::open(ui.ctx(), "health.channels");
            self.open_panel(crate::state::ActivePanel::ToolProperties);
        }
        match action {
            Some(Action::Limit(row)) => {
                components::section::open(ui.ctx(), "health.limits");
                self.open_panel(crate::state::ActivePanel::ToolProperties);
                self.health.focus_limit = Some((row, ui.input(|i| i.time), false));
            }
            Some(Action::Place(finding, place)) => {
                self.health.place.insert((load_id, finding), place);
            }
            Some(Action::Show(finding, place)) => {
                self.show_finding_in_log(file_index, finding, place);
            }
            Some(Action::Mark(finding)) => self.mark_finding(file_index, finding),
            Some(Action::Copy) => {
                if let Some(text) = self.health_text(file_index) {
                    self.copy_text_noting(text, &t!("health.copied"));
                }
            }
            None => {}
        }
    }

    // ---- Tool Properties -----------------------------------------------------------------------

    pub(crate) fn render_health_properties(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        ui.label(egui::RichText::new(t!("health.name")).heading().strong());
        ui.label(
            egui::RichText::new(t!("health.description"))
                .small()
                .color(t.ink_subtle),
        );
        ui.add_space(space::SPACE_2);
        egui::ScrollArea::vertical()
            .id_salt("health_properties")
            .show(ui, |ui| {
                self.render_health_limits(ui);
                let selected = self.selected_file.filter(|i| *i < self.files.len());
                if let Some(file_index) = selected {
                    self.render_health_channels(ui, file_index);
                }
            });
    }

    fn render_health_limits(&mut self, ui: &mut egui::Ui) {
        // *Change limit* marks its row for a short time, and brings it into view once
        let now = ui.input(|i| i.time);
        let focus = self.health.focus_limit.filter(|f| now - f.1 < FOCUS_S);
        self.health.focus_limit = focus.map(|(row, at, _)| (row, at, true));
        if focus.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        }
        let summary = if self.health.limits != Limits::default() {
            t!("health.limits_changed")
        } else {
            t!("health.limits_default")
        };
        ui.add_space(space::SPACE_2);
        let (row, scroll) = (focus.map(|f| f.0), focus.is_some_and(|f| !f.2));
        let limits = components::Section::new("health.limits", t!("health.limits"))
            .summary(summary)
            .default_open(true)
            .force_open(focus.is_some())
            .show(ui, |ui| self.health_limit_rows(ui, row, scroll));
        if let Some(l) = limits
            && l != self.health.limits
        {
            self.health.limits = l;
            self.health.stale = true;
        }
    }

    /// The rows of the Limits section. Returns the limits as the rows leave them.
    fn health_limit_rows(
        &mut self,
        ui: &mut egui::Ui,
        focus: Option<LimitRow>,
        scroll: bool,
    ) -> Limits {
        let t = self.tokens;
        ui.label(
            egui::RichText::new(t!("health.limits_hint"))
                .small()
                .color(t.ink_subtle),
        );
        // Stored in °C whatever is shown: every temperature unit is linear in it
        let shown = |c: f64| self.unit_preferences.convert_value(c, "°C");
        let (zero, unit) = shown(0.0);
        let step = (shown(100.0).0 - zero) / 100.0;
        let unit = format!(" {unit}");
        let mut l = self.health.limits;
        let mut coolant = zero + step * l.coolant_c;
        // Each row says what its number is a limit of (H4: "Lean under load 5 %" of what)
        let mut row =
            |at: LimitRow, label: &str, value: &mut f64, range, decimals, suffix: &str| {
                let tip = t!(format!("health.limit_tip.{}", at.id()));
                let inner = ui.horizontal(|ui| {
                    let changed = number(ui, value, range, decimals, suffix);
                    ui.label(egui::RichText::new(label).small())
                        .on_hover_text(tip.as_ref());
                    changed
                });
                if focus == Some(at) {
                    let rect = inner.response.rect.expand(2.0);
                    ui.painter().rect_stroke(
                        rect,
                        crate::ui::theme::tokens::radius::RADIUS_SM,
                        egui::Stroke::new(1.5, t.warning),
                        egui::StrokeKind::Outside,
                    );
                    if scroll {
                        ui.scroll_to_rect(rect, Some(egui::Align::Center));
                    }
                }
                inner.inner
            };
        let check = |c: Check| check_name(c);
        row(
            LimitRow::Lean,
            &check(Check::Lean),
            &mut l.lean_pct,
            1.0..=50.0,
            0,
            " %",
        );
        row(
            LimitRow::Duty,
            &check(Check::Duty),
            &mut l.duty_pct,
            50.0..=100.0,
            0,
            " %",
        );
        let fuel = check(Check::FuelPressure);
        row(
            LimitRow::FuelPressure,
            &fuel,
            &mut l.fuel_pressure_pct,
            1.0..=50.0,
            0,
            " %",
        );
        row(
            LimitRow::Knock,
            &check(Check::Knock),
            &mut l.knock_deg,
            0.1..=20.0,
            1,
            "°",
        );
        let range = zero + step * 60.0..=zero + step * 150.0;
        if row(
            LimitRow::Coolant,
            &check(Check::Coolant),
            &mut coolant,
            range,
            0,
            &unit,
        ) {
            l.coolant_c = (coolant - zero) / step;
        }
        let low = t!("health.battery_low");
        row(
            LimitRow::BatteryLow,
            &low,
            &mut l.battery_low_v,
            6.0..=14.0,
            1,
            " V",
        );
        let high = t!("health.battery_high");
        row(
            LimitRow::BatteryHigh,
            &high,
            &mut l.battery_high_v,
            13.0..=20.0,
            1,
            " V",
        );
        if l != Limits::default() {
            let reset = components::button_sm(ui, Button::Ghost, None, t!("health.reset_limits"));
            if reset.clicked() {
                l = Limits::default();
            }
        }
        l
    }

    fn render_health_channels(&mut self, ui: &mut egui::Ui, file_index: usize) {
        let t = self.tokens;
        let setup = self.health_setup(file_index);
        let Some(used) = self.health_report(file_index).map(|r| r.channels.clone()) else {
            return;
        };
        let options = self.name_list(file_index, false);
        // 18 pickers, closed until asked for (B3). The summary says how many were found.
        let found = ROLES.iter().filter(|r| used.contains_key(r)).count();
        let summary = t!(
            "health.channels_summary",
            total = ROLES.len(),
            found = found
        );
        let mut changed: Option<(ChannelRole, String)> = None;
        let mut automatic = false;
        ui.add_space(space::SPACE_2);
        components::Section::new("health.channels", t!("pulls.channels"))
            .summary(summary)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(t!("health.channels_hint"))
                        .small()
                        .color(t.ink_subtle),
                );
                for role in ROLES {
                    ui.label(
                        egui::RichText::new(crate::ui::channel_list::role_label(role)).small(),
                    )
                    .on_hover_text(crate::ui::channel_list::role_hint(role));
                    // A pick that could not be used is still shown as the pick
                    let mut chosen = setup.channels.get(&role).or(used.get(&role)).cloned();
                    let before = chosen.clone();
                    channel_picker(ui, role.label(), &options, &mut chosen, || {
                        candidate_names(
                            &self.files[file_index].log,
                            role,
                            &self.custom_normalizations,
                        )
                    });
                    if chosen != before {
                        changed = Some((role, chosen.unwrap_or_default()));
                    }
                }
                if !setup.channels.is_empty() {
                    let auto = components::button_sm(
                        ui,
                        Button::Ghost,
                        None,
                        t!("health.automatic_channels"),
                    );
                    automatic = auto.clicked();
                }
            });
        if let Some((role, name)) = changed {
            self.change_health_setup(file_index, |s| {
                s.channels.insert(role, name);
            });
        }
        if automatic {
            self.change_health_setup(file_index, |s| s.channels.clear());
        }
    }
}

/// What the file card says about a report.
pub(crate) fn card_line(report: &Report) -> (Status, String) {
    match (report.to_check(), report.ran.len()) {
        (0, 0) => (Status::Info, t!("health.none_ran").into()),
        (0, ran) => (Status::Info, t!("health.card_clean", count = ran).into()),
        (n, _) => (Status::Warning, t!("health.to_check", count = n).into()),
    }
}

impl UltraLogApp {
    /// Open the report of a log, from its file card.
    pub(crate) fn open_health(&mut self, file_index: usize) {
        self.switch_to_file_tab(file_index);
        self.set_active_tool(ActiveTool::Health);
    }
}

/// The limit a finding went over, under these limits.
fn limit_of(l: &Limits, kind: Kind) -> Option<f64> {
    Some(match kind {
        Kind::LeanOfTarget => l.lean_pct,
        Kind::Lean => health::LEAN_WITHOUT_TARGET,
        Kind::Duty => l.duty_pct,
        Kind::FuelPressureLow => l.fuel_pressure_pct,
        Kind::KnockRetard => l.knock_deg,
        Kind::CoolantHot => l.coolant_c,
        Kind::CoolantWarm => l.coolant_c - health::COOLANT_WARM,
        Kind::BatteryLow => l.battery_low_v,
        Kind::BatteryLowish => l.battery_low_v + health::BATTERY_LOWISH,
        Kind::BatteryHigh => l.battery_high_v,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tables::synthetic::SyntheticLog;
    use crate::parsers::types::EcuType;
    use crate::state::Tab;

    /// An app with one log: the battery is at 11.5 V in two places.
    fn app() -> UltraLogApp {
        let mut s = SyntheticLog::new(10.0, 60.0);
        let n = s.times.len();
        s.add("RPM", vec![3000.0; n]);
        let low = |i: usize| (100..120).contains(&i) || (300..340).contains(&i);
        let volts = (0..n).map(|i| if low(i) { 11.5 } else { 14.0 });
        s.add("Battery Voltage", volts.collect());
        let mut app = UltraLogApp::default();
        let file = LoadedFile::new("x.csv".into(), "x.csv".into(), EcuType::Unknown, s.log);
        app.files.push(file);
        let mut tab = Tab::new(0, "x.csv".into());
        tab.time_range = Some((0.0, 59.9));
        app.tabs.push(tab);
        app.active_tab = Some(0);
        app.selected_file = Some(0);
        app
    }

    #[test]
    fn report_follows_limits_and_picks() {
        let mut app = app();
        assert!(app.files[0].health.is_none());
        assert_eq!(app.health_report(0).unwrap().to_check(), 1);
        assert_eq!(
            card_line(app.files[0].health.as_ref().unwrap()).0,
            Status::Warning
        );

        app.health.limits.battery_low_v = 11.0;
        app.health.stale = true;
        app.settle_health_limits(true);
        assert_eq!(
            app.health_report(0).unwrap().to_check(),
            1,
            "still dragging"
        );
        app.settle_health_limits(false);
        assert_eq!(app.health_report(0).unwrap().to_check(), 0);

        app.health.limits = Limits::default();
        app.change_health_setup(0, |s| {
            s.channels.insert(ChannelRole::Battery, String::new());
        });
        let report = app.health_report(0).unwrap();
        assert!(report.not_run.iter().any(|(c, _)| *c == Check::Battery));
        app.health.forget(app.files[0].load_id);
        assert!(app.health.setups.is_empty());
    }

    #[test]
    fn shows_and_marks_the_places() {
        let mut app = app();
        app.health_report(0);
        app.show_finding_in_log(0, 0, 1);
        assert!(app.active_tool == ActiveTool::LogViewer);
        let shown: Vec<_> = app
            .get_selected_channels()
            .iter()
            .map(|c| c.channel_index)
            .collect();
        assert_eq!(shown, [1, 0]);
        assert_eq!(app.tabs[0].stats_range, Some((30.0, 33.9)));
        assert_eq!(app.get_cursor_record(), Some(300));
        // Again adds no channel twice
        app.show_finding_in_log(0, 0, 0);
        assert_eq!(app.get_selected_channels().len(), 2);

        app.mark_finding(0, 0);
        app.mark_finding(0, 0);
        assert_eq!(app.markers(0).len(), 2);
        assert!(app.markers(0)[0].text.contains("11.5 V"));
    }

    /// G5: after *Show in the Log Viewer* a bar steps through the other places and goes
    /// back to the report, which then shows the place the user stopped at.
    #[test]
    fn the_review_bar_steps_through_the_places_and_goes_back() {
        let mut app = app();
        app.health_report(0);
        let load_id = app.files[0].load_id;
        app.show_finding_in_log(0, 0, 1);
        let review = app.review.clone().expect("a review bar");
        assert_eq!((review.at, review.count), (1, 2));
        assert!(review.source == ActiveTool::Health);
        assert!(app.review_shown());
        assert_eq!(app.get_cursor_record(), Some(300));

        // Round the end, to the first place
        app.review_step(true);
        assert_eq!(app.review.as_ref().map(|r| r.at), Some(0));
        assert_ne!(app.get_cursor_record(), Some(300));
        assert_eq!(app.health.place.get(&(load_id, 0)), Some(&0));
        app.review_step(false);
        assert_eq!(app.review.as_ref().map(|r| r.at), Some(1));

        // The bar draws, and is not on screen in another tool
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        let mut out = ctx.run_ui(Default::default(), |ui| app.render_review_bar(ui));
        out.textures_delta.clear();
        app.set_active_tool(ActiveTool::Histogram);
        assert!(!app.review_shown());
        app.set_active_tool(ActiveTool::LogViewer);

        app.review_back();
        assert!(app.active_tool == ActiveTool::Health);
        assert!(app.review.is_none());

        // Escape closes the bar, but not when it is for something else on screen
        let escape = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        };
        app.show_finding_in_log(0, 0, 0);
        app.range_armed = true;
        let mut out = ctx.run_ui(escape(), |ui| app.handle_keyboard_shortcuts(ui.ctx()));
        out.textures_delta.clear();
        assert!(app.review.is_some(), "Escape was for Select range");
        app.range_armed = false;
        let mut out = ctx.run_ui(escape(), |ui| app.handle_keyboard_shortcuts(ui.ctx()));
        out.textures_delta.clear();
        assert!(app.review.is_none());

        // A report made again has other places: the bar goes
        app.show_finding_in_log(0, 0, 0);
        assert!(app.review.is_some());
        app.refresh_health(0);
        assert!(app.review.is_none());
    }

    /// H4, B3: the report and the Setup draw with a hint open and a limit asked for, and
    /// *Change limit* marks its row once.
    #[test]
    fn the_report_and_the_setup_draw_and_change_limit_marks_its_row() {
        let mut app = app();
        app.health_report(0);
        app.set_active_tool(ActiveTool::Health);
        let ctx = egui::Context::default();
        app.sync_theme(&ctx);
        app.sync_fonts(&ctx);
        app.health.focus_limit = Some((LimitRow::BatteryLow, 0.0, false));
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                app.render_health_view(ui);
                app.render_health_properties(ui);
            });
            out.textures_delta.clear();
        }
        assert_eq!(
            app.health.focus_limit,
            Some((LimitRow::BatteryLow, 0.0, true))
        );
        assert_eq!(
            app.health.limits,
            Limits::default(),
            "drawing changes no limit"
        );
        // Every finding with a limit of the user's has its row, and every row its text
        assert_eq!(
            LimitRow::of(Kind::BatteryLowish),
            Some(LimitRow::BatteryLow)
        );
        assert_eq!(LimitRow::of(Kind::CoolantWarm), Some(LimitRow::Coolant));
        assert_eq!(LimitRow::of(Kind::Lean), None);
        for row in [
            LimitRow::Lean,
            LimitRow::Duty,
            LimitRow::FuelPressure,
            LimitRow::Knock,
            LimitRow::Coolant,
            LimitRow::BatteryLow,
            LimitRow::BatteryHigh,
        ] {
            let key = format!("health.limit_tip.{}", row.id());
            assert_ne!(t!(key.as_str()).to_string(), key);
        }
    }

    #[test]
    fn text_and_mcp_say_what_did_not_run() {
        let mut app = app();
        let info = app.health_info(0, None).unwrap();
        assert_eq!(info.findings[0].id, "battery_low");
        assert_eq!(
            (info.findings[0].worst, info.findings[0].limit),
            (Some(11.5), Some(12.0))
        );
        assert_eq!(info.findings[0].total_places, 2);
        assert_eq!(info.could_not_run.len(), 8);
        let text = app.health_text(0).unwrap();
        for part in ["11.5 V", "12.0 V", "Lambda / AFR", "Places: 2"] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }

    /// MCP gets English text with ids, and values in the units health works in (P1, Q5, Q6).
    #[test]
    fn mcp_is_english_with_ids_and_stored_units() {
        let mut app = app();
        app.unit_preferences.temperature = crate::units::TemperatureUnit::Fahrenheit;
        let info = app.health_info(0, None).unwrap();
        let f = &info.findings[0];
        assert_eq!(f.title, title_in(Kind::BatteryLow, "en"));
        assert_ne!(
            title_in(Kind::BatteryLow, "de"),
            title_in(Kind::BatteryLow, "en")
        );
        assert_eq!(
            (f.unit.as_deref(), f.display_unit.as_deref()),
            (Some("V"), None)
        );
        for not_run in &info.could_not_run {
            assert!(!not_run.reason_id.is_empty());
        }
        let lambda = info
            .could_not_run
            .iter()
            .find(|n| n.reason_id == "no_channel")
            .expect("a check without its channel");
        assert!(lambda.reason.is_ascii() || lambda.reason.contains('/'));
        // Coolant stays in °C for MCP while the screen shows °F
        assert_eq!(stored_unit(Kind::CoolantHot).map(|u| u.0), Some("°C"));
        assert_eq!(
            app.health_display_unit(Kind::CoolantHot).as_deref(),
            Some("°F")
        );
        assert_eq!(stored_unit(Kind::LambdaSlow).map(|u| u.0), Some("Hz"));
    }

    /// Every text the tool can ask for exists, also the ones with a name put together.
    #[test]
    fn every_text_exists() {
        let mut ids: Vec<String> = Check::ALL
            .iter()
            .map(|c| format!("check.{}", c.id()))
            .collect();
        for kind in [
            Kind::LeanOfTarget,
            Kind::Lean,
            Kind::Duty,
            Kind::FuelPressureLow,
            Kind::KnockCounted,
            Kind::KnockRetard,
            Kind::CoolantHot,
            Kind::CoolantWarm,
            Kind::BatteryLow,
            Kind::BatteryLowish,
            Kind::BatteryHigh,
            Kind::TriggerErrors,
            Kind::TriggerErrorsCranking,
            Kind::NoReading,
            Kind::NoReadingAtStart,
            Kind::LampOn,
            Kind::Gaps,
            Kind::Recordings,
            Kind::TimeUnitAssumed,
            Kind::LambdaOffScale,
            Kind::LambdaStill,
            Kind::LambdaSlow,
        ] {
            ids.push(format!("found.{}", kind.id()));
            ids.push(format!("hint.{}", kind.id()));
        }
        for id in ids {
            let key = format!("health.{id}");
            assert!(!t!(key.as_str(), locale = "en").contains(&key), "{key}");
        }
    }
}

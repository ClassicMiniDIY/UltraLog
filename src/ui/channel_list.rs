//! The channels of a file as picker options (G1).
//!
//! A tool stores a channel as an index or as a name; the picker returns a position in the
//! list. `ChannelList` holds both, so each call site maps one to the other in one line.

use rust_i18n::t;

use crate::analysis::tables::ChannelRole;
use crate::app::UltraLogApp;
use crate::normalize::sort_channels_by_priority;
use crate::ui::components::{ChannelOption, ChannelPicker, Picked};

/// The channels of one file in list order, with the channel index of each option.
#[derive(Clone, Debug, Default)]
pub(crate) struct ChannelList {
    pub options: Vec<ChannelOption>,
    /// `indices[i]` is the channel index of `options[i]`. Computed channels follow the log's.
    pub indices: Vec<usize>,
}

impl ChannelList {
    /// The option that holds this channel index.
    pub fn position(&self, channel: Option<usize>) -> Option<usize> {
        let channel = channel?;
        self.indices.iter().position(|&i| i == channel)
    }

    /// A picker over this list for a tool that stores a channel index. Returns
    /// `Some(None)` for the "none" row and `Some(Some(index))` for a channel.
    pub fn pick(
        &self,
        ui: &mut eframe::egui::Ui,
        picker: impl FnOnce(ChannelPicker<'_>) -> ChannelPicker<'_>,
        id_salt: impl std::hash::Hash + std::fmt::Debug,
        current: Option<usize>,
    ) -> Option<Option<usize>> {
        let base = ChannelPicker::new(id_salt, &self.options, self.position(current));
        match picker(base).show(ui)? {
            Picked::None => Some(None),
            Picked::Channel(i) => Some(Some(self.indices[i])),
        }
    }
}

/// A picker for a tool that stores a channel by the file's own name. `none` is the label
/// of the row that clears the pick. `suggest` gives the tool's candidates, best first; it is
/// called only while the popup is open, so it may cost something. Returns whether `chosen`
/// changed.
pub(crate) fn pick_name(
    ui: &mut eframe::egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug + Copy,
    options: &[ChannelOption],
    chosen: &mut Option<String>,
    none: &str,
    width: Option<f32>,
    suggest: impl FnOnce() -> Vec<String>,
) -> bool {
    let before = chosen.clone();
    pick_name_made(ui, id_salt, options, chosen, none, width, suggest) && *chosen != before
}

/// [`pick_name`], but returns whether a row was picked at all: true also for the row that
/// is already chosen (a tool may take that as "the user confirmed this channel").
pub(crate) fn pick_name_made(
    ui: &mut eframe::egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug + Copy,
    options: &[ChannelOption],
    chosen: &mut Option<String>,
    none: &str,
    width: Option<f32>,
    suggest: impl FnOnce() -> Vec<String>,
) -> bool {
    let position = |name: &str| options.iter().position(|o| o.name == name);
    let current = chosen.as_deref().and_then(position);
    let mut picker = ChannelPicker::new(id_salt, options, current).none(none);
    if let (None, Some(name)) = (current, chosen.as_deref().filter(|n| !n.is_empty())) {
        // A pick this log does not have (Pulls keeps one name for every open log)
        picker = picker.stored(name);
    }
    if let Some(width) = width {
        picker = picker.width(width);
    }
    let open = eframe::egui::Popup::is_id_open(ui.ctx(), picker.popup_id());
    let suggested: Vec<usize> = if open {
        suggest().iter().filter_map(|n| position(n)).collect()
    } else {
        Vec::new()
    };
    let picked = match picker.suggested(&suggested).show(ui) {
        Some(Picked::None) => None,
        Some(Picked::Channel(i)) => Some(options[i].name.clone()),
        None => return false,
    };
    *chosen = picked;
    true
}

impl UltraLogApp {
    /// The channels of a file for a tool that stores them by the file's own name: file
    /// order, the file's names, then the computed channels when `computed`.
    pub(crate) fn name_list(&self, file_idx: usize, computed: bool) -> Vec<ChannelOption> {
        let Some(file) = self.files.get(file_idx) else {
            return Vec::new();
        };
        let mut options: Vec<ChannelOption> = file
            .log
            .channels
            .iter()
            .map(|c| ChannelOption::new(c.name()).unit(c.unit()))
            .collect();
        if computed && let Some(extra) = self.file_computed_channels.get(&file_idx) {
            options.extend(extra.iter().map(|c| {
                ChannelOption::new(c.template.name.clone())
                    .unit(c.template.unit.clone())
                    .computed(true)
            }));
        }
        options
    }

    /// The channels of a file for a picker: the log's channels with the names the app shows
    /// (normalized ones first, then by name), then its computed channels when `computed`.
    pub(crate) fn channel_list(&self, file_idx: usize, computed: bool) -> ChannelList {
        let Some(file) = self.files.get(file_idx) else {
            return ChannelList::default();
        };
        let channels = &file.log.channels;
        let sorted = sort_channels_by_priority(
            channels.len(),
            |i| channels[i].name(),
            self.field_normalization,
            Some(&self.custom_normalizations),
        );
        let mut list = ChannelList::default();
        for (index, name, _) in sorted {
            let channel = &channels[index];
            list.options.push(
                ChannelOption::new(name)
                    .unit(channel.unit())
                    .raw(channel.name()),
            );
            list.indices.push(index);
        }
        if computed && let Some(extra) = self.file_computed_channels.get(&file_idx) {
            for (i, channel) in extra.iter().enumerate() {
                list.options.push(
                    ChannelOption::new(channel.template.name.clone())
                        .unit(channel.template.unit.clone())
                        .computed(true),
                );
                list.indices.push(channels.len() + i);
            }
        }
        list
    }
}

/// The text of `key` in `locale`, or `fallback` when no locale file has the key (rust-i18n
/// gives the key back then). For labels whose English text is a function outside `src/ui/`
/// that MCP, data exports and tests read: the screen shows the translation, the function
/// stays English (Language Contract).
pub(crate) fn text_or(key: &str, locale: &str, fallback: &str) -> String {
    let text = t!(key, locale = locale);
    if text == key {
        fallback.to_string()
    } else {
        text.to_string()
    }
}

/// [`text_or`] in the user's language.
pub(crate) fn shown_or(key: &str, fallback: &str) -> String {
    text_or(key, &rust_i18n::locale(), fallback)
}

/// The id of each role in the locale keys `role.<id>.label` and `role.<id>.hint`. The match
/// has no wildcard, so a new role does not compile until it has an id here; the tests then
/// ask for its two texts. The ids are the ones MCP gives (`ipc::tables::role_id`).
macro_rules! role_ids {
    ($($variant:ident => $id:literal,)*) => {
        pub(crate) fn role_id(role: ChannelRole) -> &'static str {
            match role {
                $(ChannelRole::$variant => $id,)*
            }
        }

        /// Every role, for the tests.
        #[cfg(test)]
        pub(crate) const ALL_ROLES: &[ChannelRole] = &[$(ChannelRole::$variant,)*];
    };
}

role_ids! {
    Rpm => "rpm",
    Map => "map",
    Tps => "tps",
    PulseWidth => "pulse_width",
    Lambda => "lambda",
    LambdaTarget => "lambda_target",
    TpsRate => "tps_rate",
    FuelCut => "fuel_cut",
    ClosedLoopState => "closed_loop_state",
    CoolantTemp => "coolant_temp",
    Clutch => "clutch",
    AeActive => "ae_active",
    LongTermTrim => "long_term_trim",
    CutActive => "cut_active",
    InjectorDuty => "injector_duty",
    FuelPressure => "fuel_pressure",
    FuelPressureExpected => "fuel_pressure_expected",
    AcceleratorPedal => "accelerator_pedal",
    VehicleSpeed => "vehicle_speed",
    Gear => "gear",
    Barometer => "barometer",
    Battery => "battery",
    KnockCount => "knock_count",
    KnockRetard => "knock_retard",
    TriggerErrors => "trigger_errors",
    WarningLamp => "warning_lamp",
    IgnitionTiming => "ignition_timing",
    IntakeAirTemp => "intake_air_temp",
    BoostTarget => "boost_target",
    BoostOutput => "boost_output",
    OilPressure => "oil_pressure",
    OilTemp => "oil_temp",
    LateralG => "lateral_g",
    LongitudinalG => "longitudinal_g",
    Brake => "brake",
    ShortTermTrim => "short_term_trim",
}

/// A role's name as the screen shows it. `ChannelRole::label` stays English for MCP.
pub(crate) fn role_label(role: ChannelRole) -> String {
    role_label_in(role, &rust_i18n::locale())
}

/// A role's name in one language (MCP text asks for English).
pub(crate) fn role_label_in(role: ChannelRole, locale: &str) -> String {
    let key = format!("role.{}.label", role_id(role));
    text_or(&key, locale, role.label())
}

/// A role's help text as the screen shows it.
pub(crate) fn role_hint(role: ChannelRole) -> String {
    let key = format!("role.{}.hint", role_id(role));
    shown_or(&key, role.hint())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// English users see what `label()` and `hint()` return, and every role has both texts.
    #[test]
    fn every_role_has_its_label_and_hint_in_the_locale_file() {
        let mut ids = std::collections::BTreeSet::new();
        for &role in ALL_ROLES {
            let id = role_id(role);
            assert!(ids.insert(id), "{id} is the id of two roles");
            assert_eq!(id, crate::ipc::tables::role_id(role), "{role:?}");
            let label = format!("role.{id}.label");
            assert_eq!(t!(label.as_str(), locale = "en"), role.label(), "{label}");
            let hint = format!("role.{id}.hint");
            assert_eq!(t!(hint.as_str(), locale = "en"), role.hint(), "{hint}");
            assert_eq!(role_label_in(role, "en"), role.label());
        }
    }

    #[test]
    fn a_text_without_a_key_is_the_fallback() {
        assert_eq!(
            text_or("role.no_such_role.label", "en", "Fallback"),
            "Fallback"
        );
    }

    const LOG: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    #[test]
    fn the_list_maps_options_to_channel_indices() {
        let app = UltraLogApp::with_logs(&[LOG]);
        let list = app.channel_list(0, true);
        let count = app.files[0].log.channels.len();
        assert_eq!(list.options.len(), count);
        assert_eq!(list.indices.len(), count);
        // Every channel is there once
        let mut seen = list.indices.clone();
        seen.sort_unstable();
        assert_eq!(seen, (0..count).collect::<Vec<_>>());
        // Position and name agree with the index
        let at = list.position(Some(5)).unwrap();
        assert_eq!(list.indices[at], 5);
        assert_eq!(list.position(None), None);
        assert_eq!(list.position(Some(count + 7)), None);
        assert!(app.channel_list(9, true).options.is_empty());
    }
}

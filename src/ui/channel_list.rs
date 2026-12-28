//! The channels of a file as picker options (G1).
//!
//! A tool stores a channel as an index or as a name; the picker returns a position in the
//! list. `ChannelList` holds both, so each call site maps one to the other in one line.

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

#[cfg(test)]
mod tests {
    use super::*;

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

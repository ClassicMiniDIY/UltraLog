//! The undo slot (F2, F3, F7): one snapshot of what the last undoable action replaced.
//!
//! Undo puts the snapshot back, so anything done to the same object after the action would be
//! lost. To keep that from happening unseen, the slot is dropped as soon as the object changes
//! again (`UltraLogApp::settle_undo` compares a mark of the object's state every frame), and
//! the toast then loses its button: no Undo button is ever dead.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::computed::ComputedChannelTemplate;
use crate::state::{PlotArea, SelectedChannel, Tab, ToastAction, ToastType};

/// A tab's Log Viewer view: what a plot layout, a starter view or a plot delete replaces.
pub(crate) struct TabView {
    /// `Tab::id`, never the tab's index: tabs close and move.
    tab_id: u64,
    selected_channels: Vec<SelectedChannel>,
    plot_areas: Vec<PlotArea>,
    stacked_mode: bool,
    next_plot_area_id: usize,
    single_same_scale: bool,
    /// The Track Map's "Color by" slot and range, which index `selected_channels`.
    color: (Option<usize>, Option<f64>, Option<f64>),
}

impl TabView {
    pub(crate) fn of(tab: &Tab) -> Self {
        let map = &tab.data_panel_state.track_map;
        Self {
            tab_id: tab.id,
            selected_channels: tab.selected_channels.clone(),
            plot_areas: tab.plot_areas.clone(),
            stacked_mode: tab.stacked_mode,
            next_plot_area_id: tab.next_plot_area_id,
            single_same_scale: tab.single_same_scale,
            color: (map.color_channel, map.color_min, map.color_max),
        }
    }

    fn restore(self, tab: &mut Tab) {
        tab.selected_channels = self.selected_channels;
        tab.plot_areas = self.plot_areas;
        tab.stacked_mode = self.stacked_mode;
        tab.next_plot_area_id = self.next_plot_area_id;
        tab.single_same_scale = self.single_same_scale;
        let (channel, min, max) = self.color;
        tab.data_panel_state
            .track_map
            .restore_color(channel, min, max);
    }
}

/// What the slot can put back.
pub(crate) enum UndoSnapshot {
    /// Plot delete, apply starter view, apply layout.
    TabView(Box<TabView>),
    /// A computed-channel template deleted from the library, and where it was in the list.
    ComputedTemplate {
        index: usize,
        template: Box<ComputedChannelTemplate>,
    },
    /// The custom name mappings before *Reset to defaults*.
    NameMappings(HashMap<String, String>),
    /// A tab's Find condition before *Show in log* replaced it (Histogram, Scatter Plot).
    FindFormula { tab_id: u64, formula: String },
}

/// The slot.
pub(crate) struct PendingUndo {
    id: u64,
    snapshot: UndoSnapshot,
    /// The mark of the object right after the action. A different mark later means it was
    /// edited again.
    mark: u64,
}

pub(crate) fn tab_mark(tab: &Tab) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        tab.id,
        tab.file_index,
        tab.stacked_mode,
        tab.single_same_scale,
    )
        .hash(&mut h);
    for c in &tab.selected_channels {
        (c.file_index, c.channel_index, c.color_index).hash(&mut h);
    }
    for p in &tab.plot_areas {
        (p.id, &p.name, p.collapsed, p.same_scale, &p.channel_indices).hash(&mut h);
        p.height_pixels.to_bits().hash(&mut h);
    }
    // Everything `TabView` restores is in the mark, or Undo would drop a later edit of it
    let map = &tab.data_panel_state.track_map;
    (
        map.color_channel,
        map.color_min.map(f64::to_bits),
        map.color_max.map(f64::to_bits),
    )
        .hash(&mut h);
    for o in &tab.others {
        (o.file_index, o.role).hash(&mut h);
    }
    h.finish()
}

impl UltraLogApp {
    /// The mark of the object a snapshot belongs to, as it is now. `None` when the object is
    /// gone (the tab was closed).
    fn undo_mark(&self, snapshot: &UndoSnapshot) -> Option<u64> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        match snapshot {
            UndoSnapshot::TabView(view) => {
                return self.tabs.iter().find(|t| t.id == view.tab_id).map(tab_mark);
            }
            UndoSnapshot::ComputedTemplate { .. } => {
                for template in &self.computed_library.templates {
                    (&template.id, &template.name, &template.formula).hash(&mut h);
                }
            }
            UndoSnapshot::NameMappings(_) => {
                let mut pairs: Vec<_> = self.custom_normalizations.iter().collect();
                pairs.sort();
                pairs.hash(&mut h);
            }
            UndoSnapshot::FindFormula { tab_id, .. } => {
                let tab = self.tabs.iter().find(|t| t.id == *tab_id)?;
                tab.find.formula.hash(&mut h);
            }
        }
        Some(h.finish())
    }

    /// Keep `snapshot` (taken before the action) as the one thing Undo restores. Call it after
    /// the action, and put the returned action on the toast that reports the action.
    ///
    /// It replaces an older slot, whose toast loses its button.
    pub(crate) fn set_undo(&mut self, snapshot: UndoSnapshot) -> Option<ToastAction> {
        self.clear_undo();
        let mark = self.undo_mark(&snapshot)?;
        self.next_undo_id += 1;
        let id = self.next_undo_id;
        self.undo = Some(PendingUndo { id, snapshot, mark });
        Some(ToastAction::Undo(id))
    }

    /// Report an action with a toast that offers Undo for it (10 s). `snapshot` is the state
    /// from before the action.
    #[track_caller]
    pub(crate) fn toast_with_undo(
        &mut self,
        message: &str,
        kind: ToastType,
        snapshot: UndoSnapshot,
    ) {
        match self.set_undo(snapshot) {
            Some(action) => self.show_toast_action(message, kind, action),
            None => self.show_toast_with_type(message, kind),
        }
    }

    /// A snapshot of tab `tab_idx`'s Log Viewer view, when it shows any channel: a view with
    /// no channel has nothing an Undo could bring back.
    pub(crate) fn view_snapshot(&self, tab_idx: usize) -> Option<UndoSnapshot> {
        let tab = self.tabs.get(tab_idx)?;
        (!tab.selected_channels.is_empty())
            .then(|| UndoSnapshot::TabView(Box::new(TabView::of(tab))))
    }

    /// Drop the slot and take the Undo button off its toast.
    ///
    /// Snapshots hold file and channel indices and times in the file's unit. Call this from
    /// anything that removes a file or a computed channel or rescales a log's times.
    pub(crate) fn clear_undo(&mut self) {
        if self.undo.take().is_some() {
            for toast in &mut self.toasts {
                if matches!(toast.action, Some(ToastAction::Undo(_))) {
                    toast.action = None;
                }
            }
        }
    }

    /// Once per frame: drop the slot when its object was edited again or is gone.
    pub(crate) fn settle_undo(&mut self) {
        if let Some(pending) = &self.undo
            && self.undo_mark(&pending.snapshot) != Some(pending.mark)
        {
            self.clear_undo();
        }
    }

    /// Whether Undo has something to restore.
    #[cfg(test)]
    pub(crate) fn can_undo(&self) -> bool {
        self.undo.is_some()
    }

    /// Cmd+Z: restore the slot, if there is one.
    pub(crate) fn undo_last(&mut self) {
        self.settle_undo();
        if let Some(id) = self.undo.as_ref().map(|u| u.id) {
            self.undo(id);
        }
    }

    /// Restore slot `id`. A stale id (the slot was replaced) does nothing.
    pub(crate) fn undo(&mut self, id: u64) {
        self.settle_undo();
        if self.undo.as_ref().map(|u| u.id) != Some(id) {
            return;
        }
        let Some(pending) = self.undo.take() else {
            return;
        };
        // The toast that offered this goes, whether its button or Cmd+Z did it.
        self.toasts
            .retain(|t| t.action != Some(ToastAction::Undo(id)));
        match pending.snapshot {
            UndoSnapshot::TabView(view) => {
                let Some(at) = self.tabs.iter().position(|t| t.id == view.tab_id) else {
                    return;
                };
                view.restore(&mut self.tabs[at]);
                // The slot can belong to a tab that is not in front (Cmd+Z after a tab
                // switch): show the tab that changed
                self.active_tab = Some(at);
                self.selected_file = Some(self.tabs[at].file_index);
            }
            UndoSnapshot::ComputedTemplate { index, template } => {
                let at = index.min(self.computed_library.templates.len());
                self.computed_library.templates.insert(at, *template);
                if let Err(e) = self.computed_library.save() {
                    self.show_toast_error(&t!("toast.library_save_failed", error = e));
                    return;
                }
            }
            UndoSnapshot::NameMappings(mappings) => {
                self.custom_normalizations = mappings;
                self.health.stale = true;
                self.pulls.stale = true;
            }
            UndoSnapshot::FindFormula { tab_id, formula } => {
                let Some(at) = self.tabs.iter().position(|t| t.id == tab_id) else {
                    return;
                };
                self.tabs[at].find.formula = formula;
                self.tabs[at].find.result = None;
                self.active_tab = Some(at);
                self.selected_file = Some(self.tabs[at].file_index);
            }
        }
        self.show_toast(&t!("toast.undone"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ToastType;

    const LOG: &str = "exampleLogs/haltech/2025-07-18_0221pm_Log1120.csv";

    /// A stacked view: channels 0 and 1 in "Plot 1", channels 2 and 3 in a second plot.
    fn stacked() -> UltraLogApp {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        app.toggle_stacked_mode();
        app.create_plot_area("Second".to_string());
        let ids: Vec<usize> = app.tabs[0].plot_areas.iter().map(|p| p.id).collect();
        for (channel, plot) in [(0, ids[0]), (1, ids[0]), (2, ids[1]), (3, ids[1])] {
            app.add_channel_to_plot(0, channel, plot);
        }
        assert_eq!(app.tabs[0].selected_channels.len(), 4);
        app.toasts.clear();
        app
    }

    /// Channels as (channel, colour slot), plots as (name, channel slots).
    type View = (Vec<(usize, usize)>, Vec<(String, Vec<usize>)>);

    fn view(app: &UltraLogApp) -> View {
        let tab = &app.tabs[0];
        (
            tab.selected_channels
                .iter()
                .map(|c| (c.channel_index, c.color_index))
                .collect(),
            tab.plot_areas
                .iter()
                .map(|p| (p.name.clone(), p.channel_indices.clone()))
                .collect(),
        )
    }

    fn undo_button(app: &UltraLogApp) -> bool {
        app.toasts
            .iter()
            .any(|t| matches!(t.action, Some(ToastAction::Undo(_))))
    }

    /// F2: a deleted plot comes back with its channels, colours and place.
    #[test]
    fn a_deleted_plot_comes_back() {
        let mut app = stacked();
        let before = view(&app);
        let second = app.tabs[0].plot_areas[1].id;
        app.delete_plot_area(second);
        assert_eq!(app.tabs[0].selected_channels.len(), 2);
        assert!(undo_button(&app), "the toast offers Undo");

        app.settle_undo();
        assert!(app.can_undo(), "nothing changed since, so the slot stays");
        app.undo_last();
        assert_eq!(view(&app), before);
        assert!(!app.can_undo());
        assert!(!undo_button(&app), "the toast that offered it is gone");
        assert_eq!(app.last_toast().map(|t| t.1), Some(ToastType::Info));
    }

    /// An edit of the same view after the action drops the slot, and the toast loses its
    /// button: Undo would throw that edit away.
    #[test]
    fn a_later_edit_of_the_view_drops_the_slot() {
        let mut app = stacked();
        let second = app.tabs[0].plot_areas[1].id;
        app.delete_plot_area(second);
        app.add_channel(0, 5);
        app.settle_undo();
        assert!(!app.can_undo());
        assert!(!undo_button(&app));
        let after = view(&app);
        app.undo_last();
        assert_eq!(view(&app), after, "Cmd+Z with no slot changes nothing");
    }

    /// Undo restores plot heights and the Track Map colour, so an edit of either drops the slot
    /// too: a restore would lose it.
    #[test]
    fn a_resize_or_a_colour_pick_drops_the_slot() {
        let deleted = || {
            let mut app = stacked();
            let second = app.tabs[0].plot_areas[1].id;
            app.delete_plot_area(second);
            app.settle_undo();
            assert!(app.can_undo());
            app
        };

        let mut app = deleted();
        app.tabs[0].plot_areas[0].height_pixels += 40.0;
        app.settle_undo();
        assert!(!app.can_undo() && !undo_button(&app));

        let mut app = deleted();
        app.tabs[0].data_panel_state.track_map.color_min = Some(1.0);
        app.settle_undo();
        assert!(!app.can_undo());
    }

    /// F3: a starter view over an existing view can be undone; over an empty view there is
    /// nothing to bring back, so no Undo is offered.
    #[test]
    fn a_starter_view_can_be_undone() {
        let mut app = UltraLogApp::with_logs(&[LOG]);
        let kind = app.starter_views(0).first().map(|v| v.kind);
        let Some(kind) = kind else {
            panic!("the fixture has a starter view");
        };
        app.apply_starter_view(kind);
        assert!(!undo_button(&app), "the view was empty before");

        let mut app = stacked();
        let before = view(&app);
        let stacked_before = app.tabs[0].stacked_mode;
        app.apply_starter_view(kind);
        assert_ne!(view(&app), before);
        assert!(undo_button(&app));
        app.undo_last();
        assert_eq!(view(&app), before);
        assert_eq!(app.tabs[0].stacked_mode, stacked_before);
    }

    /// The next undoable action takes the slot, and the older toast loses its button.
    #[test]
    fn one_slot_and_no_dead_button() {
        let mut app = stacked();
        let second = app.tabs[0].plot_areas[1].id;
        app.delete_plot_area(second);
        let first = app.undo.as_ref().map(|u| u.id);

        app.custom_normalizations
            .insert("a".to_string(), "b".to_string());
        app.reset_name_mappings();
        assert!(app.custom_normalizations.is_empty());
        let buttons = app
            .toasts
            .iter()
            .filter(|t| matches!(t.action, Some(ToastAction::Undo(_))))
            .count();
        assert_eq!(buttons, 1, "only the newest toast keeps Undo");
        assert_ne!(app.undo.as_ref().map(|u| u.id), first);

        // The old id does nothing; the slot restores the mappings
        app.undo(first.unwrap());
        assert!(app.custom_normalizations.is_empty());
        app.undo_last();
        assert_eq!(app.custom_normalizations.len(), 1);
        assert_eq!(
            app.tabs[0].selected_channels.len(),
            2,
            "the plot stays deleted"
        );
    }

    /// F7: a deleted template goes back to its place in the library.
    #[test]
    fn a_deleted_template_comes_back_in_place() {
        let mut app = UltraLogApp::default();
        // Not the library `default()` read from this machine
        app.computed_library = crate::computed::ComputedChannelLibrary::new_with_builtins();
        let ids: Vec<String> = app
            .computed_library
            .templates
            .iter()
            .map(|t| t.id.clone())
            .collect();
        assert!(ids.len() > 2);
        app.delete_computed_template(&ids[1]);
        assert_eq!(app.computed_library.templates.len(), ids.len() - 1);
        assert!(undo_button(&app));
        app.undo_last();
        let after: Vec<String> = app
            .computed_library
            .templates
            .iter()
            .map(|t| t.id.clone())
            .collect();
        assert_eq!(after, ids);

        // A template added after the delete is an edit of the library: the slot goes
        app.delete_computed_template(&ids[1]);
        let mut extra = app.computed_library.templates[0].clone();
        extra.id = "extra".to_string();
        app.computed_library.templates.push(extra);
        app.settle_undo();
        assert!(!app.can_undo());
    }

    /// Snapshots hold file and channel indices: closing the tab, removing a file or a computed
    /// channel, and the time-unit switch all drop the slot.
    #[test]
    fn index_changes_drop_the_slot() {
        let slot = || {
            let mut app = stacked();
            let second = app.tabs[0].plot_areas[1].id;
            app.delete_plot_area(second);
            assert!(app.can_undo());
            app
        };

        let mut app = slot();
        app.close_tab(0);
        assert!(!app.can_undo());

        let mut app = slot();
        app.remove_file(0);
        assert!(!app.can_undo());

        let mut app = slot();
        app.remap_selections_after_computed_removed(0, 0);
        assert!(!app.can_undo());

        // A refused switch (the log states its unit) keeps the slot
        let mut app = slot();
        assert!(!app.set_assumed_time_unit(0, crate::state::TimeUnit::Milliseconds));
        assert!(app.can_undo());
        app.files[0].assumed_time_unit = Some(crate::state::TimeUnit::Seconds);
        assert!(app.set_assumed_time_unit(0, crate::state::TimeUnit::Milliseconds));
        assert!(!app.can_undo());
    }
}

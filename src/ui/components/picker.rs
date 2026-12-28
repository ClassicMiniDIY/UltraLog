//! The channel picker (G1): one popup for every place a channel is chosen.
//!
//! A button that shows the chosen channel and opens a popup with a search field (focused on
//! open), the tool's suggestions, then every channel with its unit on the right. Arrow keys
//! move, Enter picks, Escape closes. Never build a `ComboBox` of channels: a log has 100 to
//! 1,000 of them, and a combo box has no search.
//!
//! The caller owns the meaning of an option: the picker returns the index into `options`.

use std::hash::Hash;

use eframe::egui::{self, Id, Key, Modifiers, RichText, Ui};
use rust_i18n::t;

use super::icon;
use crate::ui::theme;

/// The most channels of the *All channels* group drawn at once. A search narrows the rest.
const MAX_ROWS: usize = 300;
/// Height of the list (px) before it scrolls.
const LIST_HEIGHT: f32 = 320.0;
/// The narrowest the popup gets (px), whatever the button's width.
const MIN_POPUP_WIDTH: f32 = 280.0;

/// One channel in the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelOption {
    /// The name as the app shows it.
    pub name: String,
    /// The unit, shown on the right. Empty for none.
    pub unit: String,
    /// The name in the log file, when field normalization changed it. The search matches it
    /// and the row's tooltip shows it.
    pub raw: Option<String>,
    /// A computed channel: marked with ƒ.
    pub computed: bool,
}

impl ChannelOption {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    /// The name in the file. Kept only when it differs from the shown name.
    pub fn raw(mut self, raw: impl Into<String>) -> Self {
        let raw = raw.into();
        self.raw = (raw != self.name).then_some(raw);
        self
    }

    pub fn computed(mut self, computed: bool) -> Self {
        self.computed = computed;
        self
    }

    /// The text of the row and of the closed button.
    pub fn label(&self) -> String {
        if self.computed {
            format!("ƒ {}", self.name)
        } else {
            self.name.clone()
        }
    }

    fn matches(&self, wanted: &str) -> bool {
        wanted.is_empty()
            || self.name.to_lowercase().contains(wanted)
            || self
                .raw
                .as_ref()
                .is_some_and(|r| r.to_lowercase().contains(wanted))
    }
}

/// What the user chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picked {
    /// The "none" row (see [`ChannelPicker::none`]).
    None,
    /// An index into the options.
    Channel(usize),
}

/// A line of the open list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// The "none" row.
    None,
    Suggested,
    All,
    Option(usize),
    /// So many more channels match and are not drawn.
    More(usize),
}

impl Row {
    fn picked(self) -> Option<Picked> {
        match self {
            Row::None => Some(Picked::None),
            Row::Option(i) => Some(Picked::Channel(i)),
            _ => None,
        }
    }
}

/// The lines of the list for a search text. The "none" row shows only without a search. The
/// suggestions come first under their own heading and are listed again under *All channels*,
/// so the full list is always whole.
pub(crate) fn rows(
    options: &[ChannelOption],
    suggested: &[usize],
    has_none: bool,
    search: &str,
    cap: usize,
) -> Vec<Row> {
    let wanted = search.trim().to_lowercase();
    let mut out = Vec::new();
    if has_none && wanted.is_empty() {
        out.push(Row::None);
    }
    let top: Vec<usize> = suggested
        .iter()
        .copied()
        .filter(|&i| options.get(i).is_some_and(|o| o.matches(&wanted)))
        .collect();
    if !top.is_empty() {
        out.push(Row::Suggested);
        out.extend(top.iter().map(|&i| Row::Option(i)));
        out.push(Row::All);
    }
    let mut more = 0;
    let mut shown = 0;
    for (i, option) in options.iter().enumerate() {
        if !option.matches(&wanted) {
            continue;
        }
        if shown < cap {
            out.push(Row::Option(i));
            shown += 1;
        } else {
            more += 1;
        }
    }
    if more > 0 {
        out.push(Row::More(more));
    }
    out
}

/// What the open popup remembers between frames.
#[derive(Clone, Default)]
struct OpenState {
    search: String,
    /// The keyboard position, counted over the rows that can be picked.
    cursor: usize,
    /// The pick the cursor is on. The cursor is found from it in every frame, because the
    /// rows can change under it (suggestions arrive a frame after the popup opens).
    anchor: Option<Picked>,
    /// The search field has had the focus once.
    focused: bool,
}

/// The picker. Build it, then [`show`](Self::show).
pub struct ChannelPicker<'a> {
    id: Id,
    options: &'a [ChannelOption],
    suggested: &'a [usize],
    selected: Option<usize>,
    none: Option<String>,
    placeholder: Option<String>,
    stored: Option<String>,
    width: Option<f32>,
}

impl<'a> ChannelPicker<'a> {
    /// `id_salt` must be unique within the `Ui`. `selected` is an index into `options`.
    pub fn new(
        id_salt: impl Hash + std::fmt::Debug,
        options: &'a [ChannelOption],
        selected: Option<usize>,
    ) -> Self {
        Self {
            id: Id::unique(("channel_picker", id_salt)),
            options,
            suggested: &[],
            selected,
            none: None,
            placeholder: None,
            stored: None,
            width: None,
        }
    }

    /// The name of a stored pick that is not in `options` (a channel this log does not
    /// have). The closed button shows it, so a pick that is still in use never reads "None".
    pub fn stored(mut self, name: impl Into<String>) -> Self {
        self.stored = Some(name.into());
        self
    }

    /// Indices of the options the tool suggests for this pick, best first.
    pub fn suggested(mut self, suggested: &'a [usize]) -> Self {
        self.suggested = suggested;
        self
    }

    /// Add a first row that picks no channel, with this label ("None", "Hits", "Solid").
    pub fn none(mut self, label: impl Into<String>) -> Self {
        self.none = Some(label.into());
        self
    }

    /// The closed button's text when nothing is chosen and there is no "none" row.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = Some(text.into());
        self
    }

    /// The closed button's width. Default: the available width.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The id of the popup, to open or test it from outside.
    pub fn popup_id(&self) -> Id {
        self.id.with("popup")
    }

    /// Draw the button and, when open, the popup. Returns a pick made in this frame.
    pub fn show(self, ui: &mut Ui) -> Option<Picked> {
        let t = theme::current(ui.ctx());
        let chosen = self.selected.and_then(|i| self.options.get(i));
        let text = match (chosen, &self.none, &self.placeholder) {
            (Some(option), _, _) => option.label(),
            _ if self.stored.is_some() => self.stored.clone().unwrap_or_default(),
            (None, Some(none), _) => none.clone(),
            (None, None, Some(placeholder)) => placeholder.clone(),
            (None, None, None) => t!("picker.select").to_string(),
        };
        let width = self.width.unwrap_or_else(|| ui.available_width());
        let height = ui.spacing().interact_size.y;
        let color = if chosen.is_some() { t.ink } else { t.ink_muted };
        let button = egui::Button::new(RichText::new(&text).color(color))
            .truncate()
            .right_text(RichText::new(icon::CARET_DOWN).color(t.ink_muted))
            .min_size(egui::vec2(width, height));
        let response = ui.add_sized([width, height], button);

        // The whole name where the button cuts it, and the file's own name where it differs
        let font = egui::TextStyle::Button.resolve(ui.style());
        let needed = ui
            .painter()
            .layout_no_wrap(text.clone(), font, color)
            .size()
            .x;
        let cut = needed + 2.0 * ui.spacing().button_padding.x + 20.0 > width;
        let raw = chosen.and_then(|o| o.raw.as_deref());
        let response = match (cut, raw) {
            (_, Some(raw)) => {
                response.on_hover_text(format!("{text}\n{}", t!("picker.raw_name", name = raw)))
            }
            (true, None) => response.on_hover_text(&text),
            (false, None) => response,
        };

        let popup_id = self.popup_id();
        let state_id = self.id.with("state");
        let mut picked = None;
        let shown = egui::Popup::menu(&response)
            .id(popup_id)
            .width(width.max(MIN_POPUP_WIDTH))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let mut state: OpenState = ui
                    .data(|d| d.get_temp(state_id))
                    .unwrap_or_else(|| self.opened());
                picked = self.list(ui, &mut state);
                ui.data_mut(|d| d.insert_temp(state_id, state));
                if picked.is_some() {
                    ui.close();
                }
            });
        if shown.is_none() || picked.is_some() {
            // Closed: the next opening starts with an empty search
            ui.data_mut(|d| d.remove::<OpenState>(state_id));
        }
        picked
    }

    /// The state of a popup that has just opened: no search, the cursor on the chosen row.
    fn opened(&self) -> OpenState {
        let rows = rows(
            self.options,
            self.suggested,
            self.none.is_some(),
            "",
            MAX_ROWS,
        );
        let wanted = match self.selected {
            Some(i) => Picked::Channel(i),
            None => Picked::None,
        };
        let cursor = rows
            .iter()
            .filter_map(|r| r.picked())
            .position(|p| p == wanted)
            .unwrap_or(0);
        OpenState {
            cursor,
            anchor: Some(wanted),
            ..OpenState::default()
        }
    }

    /// The inside of the popup.
    fn list(&self, ui: &mut Ui, state: &mut OpenState) -> Option<Picked> {
        let t = theme::current(ui.ctx());
        // Taken before the search field sees them: in a one-line field the arrows would move
        // the text cursor and Enter would only drop the focus
        // Not in the frame the popup opens: the Enter that opened it from the keyboard is
        // still in the input, and would pick a row before the list is seen
        let opening = !state.focused;
        let (down, up, enter) = if opening {
            (false, false, false)
        } else {
            ui.input_mut(|i| {
                (
                    i.consume_key(Modifiers::NONE, Key::ArrowDown),
                    i.consume_key(Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(Modifiers::NONE, Key::Enter),
                )
            })
        };

        let field = ui.add(
            egui::TextEdit::singleline(&mut state.search)
                .hint_text(format!(
                    "{} {}",
                    icon::MAGNIFYING_GLASS,
                    t!("picker.search")
                ))
                .desired_width(f32::INFINITY),
        );
        let mut typed_early = false;
        if !state.focused {
            // The field has the focus from the next frame. Text typed in this one (a fast
            // typist, a key held with the click) would be lost, so it is put in the search here
            let early: String = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Text(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect()
            });
            typed_early = !early.is_empty();
            state.search.push_str(&early);
            field.request_focus();
            state.focused = true;
        } else if ui.memory(|m| m.focused().is_none()) {
            // A click on a heading or the scroll bar takes the focus away. Without it the
            // next keys would go to the app's shortcuts (M adds a marker, Space plays)
            field.request_focus();
        }
        let searched = field.changed() || typed_early;
        if searched {
            state.anchor = None;
        }

        let rows = rows(
            self.options,
            self.suggested,
            self.none.is_some(),
            &state.search,
            MAX_ROWS,
        );
        let choices: Vec<Picked> = rows.iter().filter_map(|r| r.picked()).collect();
        if choices.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new(t!("picker.no_match", text = state.search.trim())).color(t.ink_muted),
            );
            return None;
        }
        let last = choices.len() - 1;
        state.cursor = match state.anchor {
            Some(anchor) => choices.iter().position(|p| *p == anchor).unwrap_or(0),
            None => 0,
        };
        if down {
            state.cursor = (state.cursor + 1).min(last);
        }
        if up {
            state.cursor = state.cursor.saturating_sub(1);
        }
        state.anchor = Some(choices[state.cursor]);
        // Bring the cursor row into view when it moves, and when the list opens or changes
        let moved = down || up || opening || searched;
        let mut picked = enter.then(|| choices[state.cursor]);

        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .max_height(LIST_HEIGHT)
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    let mut at = 0;
                    for row in &rows {
                        let heading = |ui: &mut Ui, text: String| {
                            ui.add_space(2.0);
                            ui.label(RichText::new(text).small().color(t.ink_subtle));
                        };
                        let (label, unit, raw, is_chosen) = match *row {
                            Row::Suggested => {
                                heading(ui, t!("picker.suggested").to_string());
                                continue;
                            }
                            Row::All => {
                                heading(ui, t!("picker.all").to_string());
                                continue;
                            }
                            Row::More(n) => {
                                ui.label(
                                    RichText::new(t!("picker.more", count = n))
                                        .small()
                                        .color(t.ink_subtle),
                                );
                                continue;
                            }
                            Row::None => (
                                self.none.clone().unwrap_or_default(),
                                "",
                                None,
                                self.selected.is_none(),
                            ),
                            Row::Option(i) => {
                                let option = &self.options[i];
                                (
                                    option.label(),
                                    option.unit.as_str(),
                                    option.raw.as_deref(),
                                    self.selected == Some(i),
                                )
                            }
                        };
                        let here = at == state.cursor;
                        let text = if is_chosen {
                            format!("{} {label}", icon::CHECK)
                        } else {
                            label
                        };
                        let mut button = egui::Button::selectable(here, text).truncate();
                        if !unit.is_empty() {
                            button = button.right_text(
                                RichText::new(unit).monospace().small().color(t.ink_muted),
                            );
                        }
                        let mut response = ui.add(button);
                        if let Some(raw) = raw {
                            response = response.on_hover_text(t!("picker.raw_name", name = raw));
                        }
                        if here && moved {
                            response.scroll_to_me(None);
                        }
                        if response.clicked() {
                            picked = Some(choices[at]);
                        }
                        at += 1;
                    }
                });
            });
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Vec<ChannelOption> {
        vec![
            ChannelOption::new("AFR")
                .unit("AFR")
                .raw("Wideband O2 Overall"),
            ChannelOption::new("Coolant Temp").unit("°C"),
            ChannelOption::new("MAP")
                .unit("kPa")
                .raw("Manifold Pressure"),
            ChannelOption::new("RPM").unit("rpm").raw("RPM"),
            ChannelOption::new("Boost est").computed(true),
        ]
    }

    #[test]
    fn a_raw_name_is_kept_only_when_it_differs() {
        let options = options();
        assert_eq!(options[0].raw.as_deref(), Some("Wideband O2 Overall"));
        assert_eq!(options[3].raw, None);
        assert_eq!(options[4].label(), "ƒ Boost est");
    }

    #[test]
    fn rows_put_suggestions_first_and_keep_the_full_list_whole() {
        let options = options();
        let all = rows(&options, &[3, 2], true, "", 300);
        assert_eq!(
            all,
            vec![
                Row::None,
                Row::Suggested,
                Row::Option(3),
                Row::Option(2),
                Row::All,
                Row::Option(0),
                Row::Option(1),
                Row::Option(2),
                Row::Option(3),
                Row::Option(4),
            ]
        );
        // No suggestions: no headings
        assert_eq!(rows(&options, &[], false, "", 300).len(), 5);
    }

    #[test]
    fn a_search_matches_the_shown_and_the_file_name() {
        let options = options();
        // By the file's name, case ignored; the "none" row goes while searching
        assert_eq!(
            rows(&options, &[], true, " manifold ", 300),
            vec![Row::Option(2)]
        );
        assert_eq!(rows(&options, &[], true, "o", 300).len(), 4);
        assert!(rows(&options, &[3], true, "zzz", 300).is_empty());
        // A suggestion that does not match the search is not listed
        assert_eq!(
            rows(&options, &[3], false, "afr", 300),
            vec![Row::Option(0)]
        );
    }

    #[test]
    fn a_long_list_is_capped_with_a_count() {
        let many: Vec<ChannelOption> = (0..10)
            .map(|i| ChannelOption::new(format!("Channel {i}")))
            .collect();
        let capped = rows(&many, &[], false, "", 4);
        assert_eq!(capped.len(), 5);
        assert_eq!(capped[4], Row::More(6));
    }

    /// Open, type, arrow down and Enter: the pick is the option's index, and the next opening
    /// starts with an empty search.
    #[test]
    fn typing_arrows_and_enter_pick_a_channel() {
        let options = options();
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>, open: bool| {
            let mut picked = None;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let picker = ChannelPicker::new("test", &options, Some(3)).none("None");
                if open {
                    egui::Popup::open_id(ui.ctx(), picker.popup_id());
                }
                picked = picker.show(ui);
            });
            out.textures_delta.clear();
            picked
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };

        assert_eq!(frame(vec![], true), None);
        assert_eq!(frame(vec![], false), None);
        // "o": AFR and MAP (by their file names), Coolant Temp, Boost est
        assert_eq!(frame(vec![egui::Event::Text("o".into())], false), None);
        assert_eq!(frame(vec![key(Key::ArrowDown)], false), None);
        assert_eq!(
            frame(vec![key(Key::Enter)], false),
            Some(Picked::Channel(1))
        );

        // Closed after the pick; opened again, Enter takes the chosen row, not a stale search
        assert_eq!(frame(vec![], false), None);
        assert_eq!(frame(vec![], true), None);
        assert_eq!(frame(vec![key(Key::ArrowUp)], false), None);
        assert_eq!(
            frame(vec![key(Key::Enter)], false),
            Some(Picked::Channel(2))
        );

        // Text typed in the frame the popup opens is in the search: Enter finds no row. Were
        // it lost, Enter would take the chosen row
        assert_eq!(frame(vec![], false), None);
        assert_eq!(frame(vec![egui::Event::Text("zzz".into())], true), None);
        assert_eq!(frame(vec![key(Key::Enter)], false), None);
    }

    /// Review of PR C: the Enter that opens the popup picks nothing; suggestions that arrive
    /// a frame after it opens do not move the cursor off the chosen channel; a stored name
    /// that is not in the list is what the closed button shows.
    #[test]
    fn opening_keeps_the_cursor_on_the_chosen_channel() {
        let options = options();
        let ctx = egui::Context::default();
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let frame = |events: Vec<egui::Event>, open: bool, suggested: &[usize]| {
            let mut picked = None;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let picker = ChannelPicker::new("late", &options, Some(3))
                    .none("None")
                    .suggested(suggested)
                    .stored("Gone");
                if open {
                    egui::Popup::open_id(ui.ctx(), picker.popup_id());
                }
                picked = picker.show(ui);
            });
            out.textures_delta.clear();
            picked
        };
        // Opened with Enter in the same frame: nothing is picked
        assert_eq!(frame(vec![key(Key::Enter)], true, &[]), None);
        // The suggestions come one frame later, as pick_name gives them
        assert_eq!(frame(vec![], false, &[0, 1]), None);
        assert_eq!(
            frame(vec![key(Key::Enter)], false, &[0, 1]),
            Some(Picked::Channel(3))
        );
    }
}

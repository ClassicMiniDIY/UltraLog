//! Keyboard shortcuts: one table for the menus, the tooltips and Help → Keyboard shortcuts.
//!
//! A shortcut's keys are written once, in [`Shortcut::keys`]. The menu items, the rail and tool
//! tooltips, the transport tooltips and the shortcuts window all read [`Shortcut::text`], so the
//! text on screen is the platform's own (`⌘⇧F` on macOS, `Ctrl+Shift+F` elsewhere) and cannot
//! differ from one place to the next. `UltraLogApp::handle_keyboard_shortcuts` tests the same
//! keys through [`Shortcut::pressed`].

use eframe::egui::{self, Key, KeyboardShortcut, ModifierNames, Modifiers};
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::state::{ActivePanel, ActiveTool};
use crate::ui::components;
use crate::ui::fonts::{self, style};
use crate::ui::theme::tokens::space;

/// An action with a keyboard shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Open,
    CloseTab,
    ReopenTab,
    Export,
    Undo,
    Find,
    FindNext,
    FindPrevious,
    AddMarker,
    /// Switch to a tool: its digit is its place in `ActiveTool::ALL`
    Tool(ActiveTool),
    /// Show a side panel
    Panel(ActivePanel),
    PlayPause,
    StopPlayback,
    StepBack,
    StepForward,
    StepBack10,
    StepForward10,
    Start,
    End,
    /// The shortcuts window itself
    Help,
}

const DIGITS: [Key; 9] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
];

const CMD_SHIFT: Modifiers = Modifiers {
    alt: false,
    ctrl: false,
    shift: true,
    mac_cmd: false,
    command: true,
};

impl Shortcut {
    /// The keys of this shortcut. `Modifiers::COMMAND` is ⌘ on macOS and Ctrl elsewhere.
    pub fn keys(self) -> KeyboardShortcut {
        let cmd = Modifiers::COMMAND;
        let none = Modifiers::NONE;
        let (modifiers, key) = match self {
            Shortcut::Open => (cmd, Key::O),
            Shortcut::CloseTab => (cmd, Key::W),
            Shortcut::ReopenTab => (CMD_SHIFT, Key::W),
            Shortcut::Export => (cmd, Key::E),
            Shortcut::Undo => (cmd, Key::Z),
            Shortcut::Find => (cmd, Key::F),
            Shortcut::FindNext => (cmd, Key::G),
            Shortcut::FindPrevious => (CMD_SHIFT, Key::G),
            Shortcut::AddMarker => (none, Key::M),
            Shortcut::Tool(tool) => (cmd, DIGITS[(tool.shortcut_digit() - 1).min(8)]),
            Shortcut::Panel(ActivePanel::Files) => (CMD_SHIFT, Key::F),
            Shortcut::Panel(ActivePanel::ToolProperties) => (CMD_SHIFT, Key::C),
            Shortcut::Panel(ActivePanel::Tools) => (CMD_SHIFT, Key::T),
            Shortcut::Panel(ActivePanel::Settings) => (cmd, Key::Comma),
            Shortcut::PlayPause => (none, Key::Space),
            Shortcut::StopPlayback => (none, Key::Escape),
            Shortcut::StepBack => (none, Key::ArrowLeft),
            Shortcut::StepForward => (none, Key::ArrowRight),
            Shortcut::StepBack10 => (Modifiers::SHIFT, Key::ArrowLeft),
            Shortcut::StepForward10 => (Modifiers::SHIFT, Key::ArrowRight),
            Shortcut::Start => (none, Key::Home),
            Shortcut::End => (none, Key::End),
            Shortcut::Help => (Modifiers::SHIFT, Key::Questionmark),
        };
        KeyboardShortcut::new(modifiers, key)
    }

    /// The shortcut as this platform writes it.
    pub fn text(self) -> String {
        format_keys(self.keys(), cfg!(target_os = "macos"))
    }

    /// Whether the shortcut's key went down this frame with exactly its modifiers
    /// (Cmd/Ctrl, Shift and Alt are compared; nothing is consumed).
    pub fn pressed(self, input: &egui::InputState) -> bool {
        let keys = self.keys();
        let m = input.modifiers;
        let down = if self == Shortcut::Help {
            // A held `?` must not open and close the window on every repeat
            input.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key, pressed: true, repeat: false, .. }
                    if *key == keys.logical_key)
            })
        } else {
            input.key_pressed(keys.logical_key)
        };
        down && m.command == keys.modifiers.command
            && m.alt == keys.modifiers.alt
            // On macOS Ctrl is not the command key: Ctrl+M is not M
            && (m.command || !m.ctrl)
            // `?` is Shift+/ on most layouts and its own key on others
            && (m.shift == keys.modifiers.shift || self == Shortcut::Help)
    }
}

/// Keys as text: symbols on macOS (`⌘⇧F`), names joined by `+` elsewhere (`Ctrl+Shift+F`).
pub fn format_keys(keys: KeyboardShortcut, mac: bool) -> String {
    if keys.logical_key == Key::Questionmark {
        return "?".to_string();
    }
    if mac {
        keys.format(&ModifierNames::SYMBOLS, true)
    } else if keys.logical_key == Key::Comma {
        // The key's name is "Comma"; the menus of other apps write the character
        format!("{}+,", ModifierNames::NAMES.format(&keys.modifiers, false))
    } else {
        keys.format(&ModifierNames::NAMES, false)
    }
}

/// A tooltip line with its shortcut: "Play · Space".
pub fn with_keys(label: impl std::fmt::Display, shortcut: Shortcut) -> String {
    format!("{label} · {}", shortcut.text())
}

/// A menu item with its shortcut at the right edge.
pub fn menu_item(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    shortcut: Shortcut,
) -> egui::Response {
    ui.add(menu_button(label, shortcut))
}

/// The button [`menu_item`] adds, for a caller that needs `add_enabled`.
pub fn menu_button<'a>(label: impl Into<String>, shortcut: Shortcut) -> egui::Button<'a> {
    egui::Button::new(label.into()).shortcut_text(shortcut.text())
}

/// One row of the shortcuts window: what it does, and the keys or the mouse gesture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub action: String,
    pub keys: String,
}

/// The rows of the shortcuts window, grouped as the menus are, then playback and the mouse.
pub fn groups() -> Vec<(String, Vec<Row>)> {
    let key = |action: String, shortcut: Shortcut| Row {
        action,
        keys: shortcut.text(),
    };
    let tr = |k: &str| t!(k).to_string();
    let mut view: Vec<Row> = ActiveTool::GROUPED
        .into_iter()
        .map(|tool| key(tool.label(), Shortcut::Tool(tool)))
        .collect();
    view.extend([
        key(tr("panel.files"), Shortcut::Panel(ActivePanel::Files)),
        key(
            tr("shortcuts.channels_or_setup"),
            Shortcut::Panel(ActivePanel::ToolProperties),
        ),
        key(tr("panel.analyze"), Shortcut::Panel(ActivePanel::Tools)),
        key(tr("panel.settings"), Shortcut::Panel(ActivePanel::Settings)),
    ]);
    let mouse = |action: &str, gesture: &str| Row {
        action: tr(action),
        keys: tr(gesture),
    };
    vec![
        (
            tr("menu.file"),
            vec![
                key(tr("shortcuts.open"), Shortcut::Open),
                key(tr("menu.close_tab"), Shortcut::CloseTab),
                key(tr("menu.reopen_tab"), Shortcut::ReopenTab),
                key(tr("menu.export"), Shortcut::Export),
            ],
        ),
        (
            tr("menu.edit"),
            vec![
                key(tr("menu.undo"), Shortcut::Undo),
                key(tr("menu.find"), Shortcut::Find),
                key(tr("menu.find_next"), Shortcut::FindNext),
                key(tr("menu.find_previous"), Shortcut::FindPrevious),
                key(tr("menu.add_marker"), Shortcut::AddMarker),
            ],
        ),
        (tr("menu.view"), view),
        (
            tr("shortcuts.playback"),
            vec![
                key(tr("shortcuts.play_pause"), Shortcut::PlayPause),
                key(tr("shortcuts.stop_playback"), Shortcut::StopPlayback),
                Row {
                    action: tr("shortcuts.step"),
                    keys: format!(
                        "{} {}",
                        Shortcut::StepBack.text(),
                        Shortcut::StepForward.text()
                    ),
                },
                Row {
                    action: tr("shortcuts.step_10"),
                    keys: format!(
                        "{} {}",
                        Shortcut::StepBack10.text(),
                        Shortcut::StepForward10.text()
                    ),
                },
                Row {
                    action: tr("shortcuts.start_end"),
                    keys: format!("{} {}", Shortcut::Start.text(), Shortcut::End.text()),
                },
            ],
        ),
        (
            tr("shortcuts.mouse"),
            vec![
                mouse("shortcuts.mouse_cursor", "shortcuts.click"),
                mouse("shortcuts.mouse_range", "shortcuts.shift_drag"),
                mouse("shortcuts.mouse_clear_range", "shortcuts.shift_click"),
            ],
        ),
        (
            tr("menu.help"),
            vec![key(tr("menu.keyboard_shortcuts"), Shortcut::Help)],
        ),
    ]
}

impl UltraLogApp {
    /// Help → Keyboard shortcuts (also `?`): every shortcut and mouse gesture in one window.
    pub(crate) fn render_shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let t = self.tokens;
        let mut open = true;
        let response = components::window(t!("menu.keyboard_shortcuts"))
            .id(egui::Id::unique("ultralog_shortcuts_window"))
            .open(&mut open)
            .default_width(420.0)
            .resizable(false)
            .show(ctx, |ui| {
                // Without a least height the window opens three rows tall
                let height = ctx.content_rect().height() * 0.7;
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height)
                    .show(ui, |ui| {
                        for (i, (title, rows)) in groups().into_iter().enumerate() {
                            if i > 0 {
                                ui.add_space(space::SPACE_3);
                            }
                            ui.label(
                                egui::RichText::new(title.to_uppercase())
                                    .text_style(fonts::text_style(style::OVERLINE))
                                    .color(t.ink_subtle),
                            );
                            egui::Grid::new(("shortcut_rows", i))
                                .num_columns(2)
                                .min_col_width(220.0)
                                .spacing([space::SPACE_4, space::SPACE_1])
                                .show(ui, |ui| {
                                    for row in rows {
                                        ui.label(row.action);
                                        ui.label(
                                            egui::RichText::new(row.keys)
                                                .text_style(fonts::text_style(style::DATA_SM))
                                                .color(t.ink_muted),
                                        );
                                        ui.end_row();
                                    }
                                });
                        }
                    });
            });
        components::finish_window(ctx, response.as_ref().map(|r| &r.response), &mut open);
        self.show_shortcuts = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shortcut the app has, for the tests below.
    fn all() -> Vec<Shortcut> {
        let mut all = vec![
            Shortcut::Open,
            Shortcut::CloseTab,
            Shortcut::ReopenTab,
            Shortcut::Export,
            Shortcut::Undo,
            Shortcut::Find,
            Shortcut::FindNext,
            Shortcut::FindPrevious,
            Shortcut::AddMarker,
            Shortcut::PlayPause,
            Shortcut::StopPlayback,
            Shortcut::StepBack,
            Shortcut::StepForward,
            Shortcut::StepBack10,
            Shortcut::StepForward10,
            Shortcut::Start,
            Shortcut::End,
            Shortcut::Help,
        ];
        all.extend(ActiveTool::ALL.map(Shortcut::Tool));
        all.extend(ActivePanel::ALL.map(Shortcut::Panel));
        all
    }

    #[test]
    fn no_two_shortcuts_share_their_keys() {
        let all = all();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.keys(), b.keys(), "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn tool_shortcuts_keep_the_order_of_all() {
        // The row is grouped (4.2.0), the digits are not: Cmd+4 is still Lambda Delay
        for (i, tool) in ActiveTool::ALL.into_iter().enumerate() {
            assert_eq!(Shortcut::Tool(tool).keys().logical_key, DIGITS[i]);
        }
        assert_eq!(
            format_keys(Shortcut::Tool(ActiveTool::LambdaDelay).keys(), false),
            "Ctrl+4"
        );
    }

    #[test]
    fn text_is_the_platforms_own() {
        let find = Shortcut::Panel(ActivePanel::Files).keys();
        assert_eq!(format_keys(find, true), "⇧⌘F");
        assert_eq!(format_keys(find, false), "Ctrl+Shift+F");
        assert_eq!(format_keys(Shortcut::Help.keys(), true), "?");
        assert_eq!(format_keys(Shortcut::PlayPause.keys(), false), "Space");
        assert_eq!(
            format_keys(Shortcut::Panel(ActivePanel::Settings).keys(), false),
            "Ctrl+,"
        );
    }

    #[test]
    fn the_window_lists_every_shortcut() {
        rust_i18n::set_locale("en");
        let text: String = groups()
            .into_iter()
            .flat_map(|(_, rows)| rows)
            .map(|r| r.keys)
            .collect::<Vec<_>>()
            .join("\n");
        for shortcut in all() {
            assert!(
                text.contains(&shortcut.text()),
                "{shortcut:?} ({}) is not in the window",
                shortcut.text()
            );
        }
    }
}

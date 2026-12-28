//! Section: a part of a side panel that closes to one line (4.2.0, plan section 7).
//!
//! A closed section shows its title and a summary of what is inside, so the user can see the
//! state of a panel without opening every part of it. The user's choice is kept per section id
//! and saved in `UserSettings::open_sections`; a section the user never touched follows its
//! `default_open`, so a later release can change a default without a migration.
//!
//! The states live in egui temp data, because a component has no app reference:
//! `UltraLogApp::new` puts the saved map there with [`load_states`], and `logic` copies it back
//! with [`take_changed`] after a click.

use std::collections::BTreeMap;

use eframe::egui::{self, RichText, Ui};

use super::icon;
use crate::ui::theme;

/// Open (true) or closed (false) per section id, for the sections the user has clicked.
pub type SectionStates = BTreeMap<String, bool>;

#[derive(Clone, Default)]
struct Store {
    states: SectionStates,
    changed: bool,
}

fn store_id() -> egui::Id {
    egui::Id::unique("ultralog_section_states")
}

/// Put the saved states in the context. Call once at startup.
pub fn load_states(ctx: &egui::Context, states: &SectionStates) {
    ctx.data_mut(|d| {
        d.insert_temp(
            store_id(),
            Store {
                states: states.clone(),
                changed: false,
            },
        );
    });
}

/// The states, when the user opened or closed a section since the last call.
pub fn take_changed(ctx: &egui::Context) -> Option<SectionStates> {
    ctx.data_mut(|d| {
        let store = d.get_temp_mut_or_default::<Store>(store_id());
        if !store.changed {
            return None;
        }
        store.changed = false;
        Some(store.states.clone())
    })
}

/// Whether a section is open: the user's choice, else its default.
pub fn is_open(ctx: &egui::Context, id: &str, default_open: bool) -> bool {
    ctx.data(|d| d.get_temp::<Store>(store_id()))
        .and_then(|store| store.states.get(id).copied())
        .unwrap_or(default_open)
}

/// Open a section because something in it was asked for (Cmd+F and the Find field). It
/// counts as the user's choice and is saved.
pub fn open(ctx: &egui::Context, id: &str) {
    if !is_open(ctx, id, false) {
        set_open(ctx, id, true);
    }
}

fn set_open(ctx: &egui::Context, id: &str, open: bool) {
    ctx.data_mut(|d| {
        let store = d.get_temp_mut_or_default::<Store>(store_id());
        store.states.insert(id.to_string(), open);
        store.changed = true;
    });
}

/// A collapsing part of a side panel. `id` is a stable name such as `settings.units`: it is
/// saved, so never rename one.
pub struct Section<'a> {
    id: &'a str,
    title: String,
    icon: Option<&'a str>,
    summary: Option<String>,
    default_open: bool,
    force_open: bool,
}

impl<'a> Section<'a> {
    pub fn new(id: &'a str, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            icon: None,
            summary: None,
            default_open: false,
            force_open: false,
        }
    }

    /// A Phosphor icon before the title.
    pub fn icon(mut self, icon: &'a str) -> Self {
        self.icon = Some(icon);
        self
    }

    /// One line shown under the title while the section is closed.
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    /// Open until the user closes it.
    pub fn default_open(mut self, open: bool) -> Self {
        self.default_open = open;
        self
    }

    /// Draw it open whatever the saved state is (a filter matched it). The header then does
    /// not change the saved state.
    pub fn force_open(mut self, force: bool) -> Self {
        self.force_open = force;
        self
    }

    /// Draw the header and, when open, the body. Returns the body's value.
    pub fn show<R>(self, ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let t = theme::current(ui.ctx());
        let saved = is_open(ui.ctx(), self.id, self.default_open);
        let open = saved || self.force_open;
        let caret = if open {
            icon::CARET_DOWN
        } else {
            icon::CARET_RIGHT
        };
        let title = match self.icon {
            Some(icon) => format!("{caret}  {icon} {}", self.title),
            None => format!("{caret}  {}", self.title),
        };
        let header = ui
            .add(
                egui::Button::new(RichText::new(title).heading().strong())
                    .frame(false)
                    .truncate(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if header.clicked() && !self.force_open {
            set_open(ui.ctx(), self.id, !saved);
        }
        if !open {
            if let Some(summary) = self.summary.filter(|s| !s.is_empty()) {
                ui.indent(("section_summary", self.id), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(summary).small().color(t.ink_subtle))
                            .truncate(),
                    );
                });
            }
            return None;
        }
        Some(ui.indent(("section_body", self.id), |ui| body(ui)).inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> egui::Context {
        let ctx = egui::Context::default();
        let tokens = theme::tokens_at(theme::ThemeSettings::default());
        theme::install(&ctx, &tokens, 1.0);
        ctx
    }

    fn frame(ctx: &egui::Context, section: impl Fn(&mut Ui) -> Option<()>) -> bool {
        let mut drawn = false;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            drawn = section(ui).is_some();
        });
        out.textures_delta.clear();
        drawn
    }

    #[test]
    fn a_section_follows_its_default_until_the_user_chooses() {
        let ctx = ctx();
        assert!(frame(&ctx, |ui| Section::new("a", "A")
            .default_open(true)
            .show(ui, |_| ())));
        assert!(!frame(&ctx, |ui| Section::new("b", "B").show(ui, |_| ())));
        assert_eq!(take_changed(&ctx), None, "drawing changes nothing");

        set_open(&ctx, "a", false);
        assert!(!frame(&ctx, |ui| Section::new("a", "A")
            .default_open(true)
            .show(ui, |_| ())));
        let saved = take_changed(&ctx).expect("a click is reported once");
        assert_eq!(saved.get("a"), Some(&false));
        assert_eq!(take_changed(&ctx), None);
    }

    #[test]
    fn saved_states_come_back_and_a_filter_opens_without_saving() {
        let ctx = ctx();
        load_states(&ctx, &SectionStates::from([("a".to_string(), false)]));
        assert!(!is_open(&ctx, "a", true));
        // Forced open: drawn, and the saved state stays closed
        assert!(frame(&ctx, |ui| Section::new("a", "A")
            .default_open(true)
            .force_open(true)
            .show(ui, |_| ())));
        assert!(!is_open(&ctx, "a", true));
        assert_eq!(take_changed(&ctx), None);
    }
}

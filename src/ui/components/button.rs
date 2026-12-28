//! Button variants (`design/design-system/components/Button/README.md`).
//!
//! - **primary**: `cyan` fill, `on_cyan` label, glow on hover. One per view.
//! - **secondary**: `bg_raised` with a `line_control` border. Everything else.
//! - **ghost**: no frame until hovered. Low-weight actions beside a primary.
//! - **danger**: outlined in `danger`, never filled. Removes data the user loaded.
//!
//! Secondary and ghost take their colours from `Visuals`; primary and danger set them here.

use eframe::egui::{self, Color32, CornerRadius, Response, RichText, Shape, Stroke, Ui, Vec2};

use crate::ui::theme::{self, paint, tokens::radius};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// Regular button height (px).
const HEIGHT: f32 = 32.0;
/// `sm` button height for dense rows (px).
const HEIGHT_SM: f32 = 24.0;
/// Icon button size (px).
const ICON_SIZE: f32 = 28.0;

/// A button of `kind` with an optional leading Phosphor icon. Disable it by wrapping the call
/// in `ui.add_enabled_ui`.
pub fn button(ui: &mut Ui, kind: Kind, icon: Option<&str>, label: impl Into<String>) -> Response {
    show(ui, kind, icon, label.into(), HEIGHT)
}

/// The `sm` (24px) size for dense rows: library items, results toolbars.
pub fn button_sm(
    ui: &mut Ui,
    kind: Kind,
    icon: Option<&str>,
    label: impl Into<String>,
) -> Response {
    show(ui, kind, icon, label.into(), HEIGHT_SM)
}

/// A 28px square ghost button holding one icon. `hover_text` names the action.
pub fn icon_button(ui: &mut Ui, icon: &str, hover_text: impl Into<String>) -> Response {
    let t = theme::current(ui.ctx());
    ui.add(
        egui::Button::new(RichText::new(icon).size(16.0).color(t.ink_muted))
            .frame_when_inactive(false)
            .corner_radius(CornerRadius::same(radius::RADIUS_MD))
            .min_size(Vec2::splat(ICON_SIZE)),
    )
    .on_hover_text(hover_text.into())
}

/// Seconds an armed [`confirm_button`] waits for its second click.
const CONFIRM_SECONDS: f64 = 4.0;
/// Seconds after arming in which a click does not confirm: the second half of a double-click
/// is not an answer.
const CONFIRM_GUARD_SECONDS: f64 = 0.4;

/// Draw a control enabled or not; when it is not, pointing at it says why (E5).
///
/// egui never shows `on_hover_text` on a disabled widget, so a disabled control with no
/// `on_disabled_hover_text` is a dead end. Use this for every control that can be disabled.
/// The enabled hover text, if any, is the caller's: chain `.on_hover_text(..)` on the result.
pub fn disabled_reason(
    ui: &mut Ui,
    enabled: bool,
    reason: impl Into<egui::WidgetText>,
    add: impl FnOnce(&mut Ui) -> Response,
) -> Response {
    ui.add_enabled_ui(enabled, add)
        .inner
        .on_disabled_hover_text(reason)
}

/// A two-step button for an action that discards work and has no undo: the first click arms
/// it (danger outline, `confirm` as its label), a second click within 4 s is the action.
/// It disarms by itself, and at once when the pointer clicks anywhere else. Returns `true`
/// on the confirming click only.
///
/// `id_salt` tells buttons with the same label apart (one per row of a list).
pub fn confirm_button(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    kind: Kind,
    icon: Option<&str>,
    label: impl Into<String>,
    confirm: impl Into<String>,
) -> bool {
    let id = ui.make_persistent_id(("confirm_button", id_salt));
    let now = ui.input(|i| i.time);
    let armed_at = ui.data(|d| d.get_temp::<f64>(id));
    let armed = armed_at.is_some_and(|at| now - at < CONFIRM_SECONDS);
    let response = if armed {
        show(ui, Kind::Danger, icon, confirm.into(), HEIGHT_SM)
    } else {
        show(ui, kind, icon, label.into(), HEIGHT_SM)
    };
    if armed {
        let guarded = armed_at.is_some_and(|at| now - at < CONFIRM_GUARD_SECONDS);
        if response.clicked() && guarded {
            return false;
        }
        if response.clicked() {
            ui.data_mut(|d| d.remove_temp::<f64>(id));
            return true;
        }
        // A click anywhere else is a "no"
        if ui.input(|i| i.pointer.any_click()) {
            ui.data_mut(|d| d.remove_temp::<f64>(id));
        } else if let Some(at) = armed_at {
            // Draw the plain label again when the time is up
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(
                    (at + CONFIRM_SECONDS - now).max(0.0) + 0.05,
                ));
        }
    } else if response.clicked() {
        ui.data_mut(|d| d.insert_temp(id, now));
    } else if armed_at.is_some() {
        ui.data_mut(|d| d.remove_temp::<f64>(id));
    }
    false
}

fn show(ui: &mut Ui, kind: Kind, icon: Option<&str>, label: String, height: f32) -> Response {
    let t = theme::current(ui.ctx());
    let text = match icon {
        Some(icon) => format!("{icon}  {label}"),
        None => label,
    };
    let text = RichText::new(text).text_style(egui::TextStyle::Button);
    let corner = CornerRadius::same(radius::RADIUS_MD);
    // Reserve a slot under the button so the hover glow paints behind it.
    let glow_slot = ui.painter().add(Shape::Noop);

    let button = match kind {
        Kind::Primary => egui::Button::new(text.color(t.on_cyan)).fill(t.cyan),
        Kind::Secondary => egui::Button::new(text.color(t.ink)),
        Kind::Ghost => egui::Button::new(text.color(t.ink_muted)).frame_when_inactive(false),
        Kind::Danger => egui::Button::new(text.color(t.danger))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, t.danger)),
    };
    let response = ui.add(
        button
            .corner_radius(corner)
            .min_size(Vec2::new(0.0, height)),
    );

    if kind == Kind::Primary
        && response.hovered()
        && ui.is_enabled()
        && let Some(glow) = paint::glow(&t, response.rect, radius::RADIUS_MD, t.cyan)
    {
        ui.painter().set(glow_slot, glow);
    }
    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame at `time` with a full click at `click` (press and release), if any. Returns
    /// the button's rect and whether it confirmed.
    fn frame(ctx: &egui::Context, time: f64, click: Option<egui::Pos2>) -> (egui::Rect, bool) {
        let mut events = Vec::new();
        if let Some(pos) = click {
            events.push(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        let input = egui::RawInput {
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut result = (egui::Rect::NOTHING, false);
        let mut out = ctx.run_ui(input, |ui| {
            let before = ui.cursor().min;
            let confirmed = confirm_button(ui, "t", Kind::Secondary, None, "Delete", "Really?");
            result = (
                egui::Rect::from_min_size(before, egui::vec2(40.0, HEIGHT_SM)),
                confirmed,
            );
        });
        out.textures_delta.clear();
        result
    }

    #[test]
    fn confirm_button_needs_two_clicks_in_time() {
        let ctx = egui::Context::default();
        let (rect, _) = frame(&ctx, 0.0, None);
        let at = rect.center();
        // One click arms, it does not act; nor does the second half of a double-click
        assert!(!frame(&ctx, 1.0, Some(at)).1);
        assert!(!frame(&ctx, 1.1, Some(at)).1);
        // The second click acts
        assert!(frame(&ctx, 2.0, Some(at)).1);
        // And it is disarmed again
        assert!(!frame(&ctx, 3.0, Some(at)).1);
        // Too late: the next click only arms again
        assert!(!frame(&ctx, 3.0 + CONFIRM_SECONDS + 1.0, Some(at)).1);
        // A click elsewhere disarms
        assert!(!frame(&ctx, 20.0, Some(egui::pos2(900.0, 500.0))).1);
        assert!(!frame(&ctx, 21.0, Some(at)).1);
        assert!(frame(&ctx, 22.0, Some(at)).1);
    }
    /// E5: a disabled control takes no click; the enabled one does.
    #[test]
    fn disabled_reason_blocks_the_click() {
        let click_at = |enabled: bool| {
            let ctx = egui::Context::default();
            let mut clicked = false;
            let mut rect = egui::Rect::NOTHING;
            for step in 0..3 {
                let events = match (step, rect.is_positive()) {
                    (1, true) => vec![
                        egui::Event::PointerMoved(rect.center()),
                        egui::Event::PointerButton {
                            pos: rect.center(),
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    (2, true) => vec![egui::Event::PointerButton {
                        pos: rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    _ => Vec::new(),
                };
                let input = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let response = disabled_reason(ui, enabled, "why not", |ui| {
                        button_sm(ui, Kind::Secondary, None, "Run")
                    });
                    rect = response.rect;
                    assert_eq!(response.enabled(), enabled);
                    clicked |= response.clicked();
                });
                out.textures_delta.clear();
            }
            clicked
        };
        assert!(click_at(true));
        assert!(!click_at(false));
    }
}

//! Form controls: Segmented, Checkbox and the Ultra intensity Slider
//! (`design/design-system/components/{Segmented,Checkbox,Slider,IntensityControl}/README.md`).

use eframe::egui::{
    self, Align2, CornerRadius, FontId, Mesh, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    pos2, vec2,
};

use crate::ui::components::icon;
use crate::ui::fonts::{self, style};
use crate::ui::theme::{
    self,
    tokens::{radius, space, stroke},
};

/// A number field for one bound of a min/max range. Typed text is committed on Enter or when
/// the field loses focus, never per keystroke; dragging still updates live.
///
/// Use it wherever the caller rejects or clamps the value against the other bound. egui's
/// `DragValue` sets the value on every keystroke by default, and when the caller then refuses
/// it (typing `8000` into Max passes `8` first, which is below Min), egui sees a value it did
/// not write, takes the typed text as stale, and swaps the old value back into the field under
/// the cursor. The rest of the typing then lands inside the old number (issue #152).
pub fn range_bound_field(ui: &mut Ui, value: &mut f64, speed: f64) -> Response {
    ui.add(
        egui::DragValue::new(value)
            .speed(speed)
            .update_while_editing(false),
    )
}

/// A mutually exclusive choice of 2-5 short options shown at once. The active segment is
/// `cyan_soft` with `cyan` text and a 1px cyan inset; the others `ink_muted` on `bg_field`.
/// Returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let t = theme::current(ui.ctx());
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut changed = false;
    egui::Frame::NONE
        .fill(t.bg_field)
        .stroke(Stroke::new(stroke::STROKE_HAIRLINE, t.line_control))
        .corner_radius(CornerRadius::same(radius::RADIUS_SM))
        .inner_margin(egui::Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (option, label) in options {
                    let active = *value == *option;
                    let galley =
                        ui.painter()
                            .layout_no_wrap((*label).to_owned(), font.clone(), t.ink);
                    let size = vec2(
                        galley.size().x + 2.0 * space::SPACE_3,
                        galley.size().y + space::SPACE_2,
                    );
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    let corner = CornerRadius::same(radius::RADIUS_SM - 1);
                    let color = if active {
                        ui.painter().rect(
                            rect,
                            corner,
                            t.cyan_soft,
                            Stroke::new(stroke::STROKE_HAIRLINE, t.cyan),
                            StrokeKind::Inside,
                        );
                        t.cyan
                    } else if response.hovered() {
                        ui.painter().rect_filled(rect, corner, t.bg_hover);
                        t.ink
                    } else {
                        t.ink_muted
                    };
                    ui.painter()
                        .galley(rect.center() - galley.size() / 2.0, galley, color);
                    if response.clicked() && !active {
                        *value = *option;
                        changed = true;
                    }
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
            });
        });
    changed
}

/// A 16px checkbox: `line_control` border on `bg_field`; checked fills `cyan` with an `on_cyan`
/// check. The label is `ink`, 13px. The whole row is the hit area.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, label: impl Into<String>) -> Response {
    let t = theme::current(ui.ctx());
    let enabled = ui.is_enabled();
    let font = fonts::text_style(style::LABEL).resolve(ui.style());
    let text_color = if enabled { t.ink } else { t.ink_disabled };
    let galley = ui.painter().layout_no_wrap(label.into(), font, text_color);
    let box_size = 16.0;
    let size = vec2(
        box_size + space::SPACE_2 + galley.size().x,
        galley.size().y.max(box_size) + 2.0,
    );
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    let boxr = Rect::from_min_size(
        pos2(rect.left(), rect.center().y - box_size / 2.0),
        vec2(box_size, box_size),
    );
    let corner = CornerRadius::same(radius::RADIUS_XS + 1);
    let painter = ui.painter();
    if *checked {
        painter.rect_filled(boxr, corner, if enabled { t.cyan } else { t.ink_disabled });
        painter.text(
            boxr.center(),
            Align2::CENTER_CENTER,
            icon::CHECK,
            FontId::proportional(12.0),
            t.on_cyan,
        );
    } else {
        let border = if response.hovered() && enabled {
            t.ink_muted
        } else {
            t.line_control
        };
        painter.rect(
            boxr,
            corner,
            t.bg_field,
            Stroke::new(stroke::STROKE_HAIRLINE, border),
            StrokeKind::Inside,
        );
    }
    painter.galley(
        pos2(
            boxr.right() + space::SPACE_2,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        text_color,
    );
    if response.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// The Ultra intensity track: 0..=100 on a 4px track that previews the dial, grey
/// `line_control` into the sunset `redline_*` stops, with a 14px `ink` thumb ringed in `cyan`.
/// Arrow keys step by 1 when focused. Returns the response (`changed()` on any change).
pub fn intensity_slider(ui: &mut Ui, value: &mut u8, width: f32) -> Response {
    let t = theme::current(ui.ctx());
    let enabled = ui.is_enabled();
    let thumb = 14.0;
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(width, thumb + 6.0), Sense::click_and_drag());
    let track = Rect::from_min_max(
        pos2(rect.left() + thumb / 2.0, rect.center().y - 2.0),
        pos2(rect.right() - thumb / 2.0, rect.center().y + 2.0),
    );

    let old = *value;
    if enabled {
        if let Some(p) = response.interact_pointer_pos()
            && (response.dragged() || response.clicked())
        {
            let k = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
            *value = (k * 100.0).round() as u8;
        }
        if response.has_focus() {
            // Keep Left/Right for the slider; otherwise egui also moves focus with them.
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                )
            });
            let (left, right) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowLeft),
                    i.key_pressed(egui::Key::ArrowRight),
                )
            });
            if left {
                *value = value.saturating_sub(1);
            }
            if right {
                *value = (*value + 1).min(100);
            }
        }
    }
    if *value != old {
        response.mark_changed();
    }

    let painter = ui.painter();
    // Track: line_control up to the cyan stop, then the sunset.
    let stops = [
        (0.0, t.line_control),
        (0.35, t.redline_0),
        (0.6, t.redline_1),
        (0.8, t.redline_2),
        (0.92, t.redline_3),
        (1.0, t.redline_4),
    ];
    let mut mesh = Mesh::default();
    for (k, color) in stops {
        let color = if enabled { color } else { t.ink_disabled };
        let x = track.left() + track.width() * k;
        mesh.colored_vertex(Pos2::new(x, track.top()), color);
        mesh.colored_vertex(Pos2::new(x, track.bottom()), color);
    }
    for i in 0..(stops.len() as u32 - 1) {
        let a = i * 2;
        mesh.add_triangle(a, a + 1, a + 2);
        mesh.add_triangle(a + 1, a + 3, a + 2);
    }
    painter.add(egui::Shape::mesh(mesh));

    let x = track.left() + track.width() * f32::from(*value) / 100.0;
    let center = pos2(x, rect.center().y);
    painter.circle(
        center,
        thumb / 2.0,
        if enabled { t.ink } else { t.ink_disabled },
        Stroke::new(
            stroke::STROKE_INDICATOR,
            if enabled { t.cyan } else { t.line_control },
        ),
    );
    if response.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    fn key(k: egui::Key) -> egui::Event {
        egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// One frame with `events`; returns the slider's value and whether it has focus.
    fn frame(ctx: &egui::Context, value: &mut u8, events: Vec<egui::Event>, focus: bool) -> bool {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut focused = false;
        let mut output = ctx.run_ui(input, |ui| {
            let r = intensity_slider(ui, value, 200.0);
            if focus {
                r.request_focus();
            }
            focused = r.has_focus();
        });
        output.textures_delta.clear();
        focused
    }

    /// One frame of a Min / Max pair that keeps a new range only when max > min, as the
    /// histogram's Data Range does. Returns the centre of the Max field.
    fn range_frame(ctx: &egui::Context, range: &mut (f64, f64), events: Vec<egui::Event>) -> Pos2 {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut max_centre = Pos2::ZERO;
        let mut output = ctx.run_ui(input, |ui| {
            let (mut lo, mut hi) = *range;
            ui.horizontal(|ui| {
                range_bound_field(ui, &mut lo, 1.0);
                max_centre = range_bound_field(ui, &mut hi, 1.0).rect.center();
            });
            if hi > lo {
                *range = (lo, hi);
            }
        });
        output.textures_delta.clear();
        max_centre
    }

    fn click(at: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn typing_a_range_max_digit_by_digit_is_not_merged_with_the_old_value() {
        // Issue #152: Max 7000 selected, the user types 8000. With per-keystroke commits the
        // first digit (8 < Min 1000) was refused and the old 7000 came back under the cursor.
        let ctx = egui::Context::default();
        let mut range = (1000.0, 7000.0);
        let at = range_frame(&ctx, &mut range, vec![]);
        // A click (no drag) on a DragValue starts text editing with the whole value selected.
        range_frame(
            &ctx,
            &mut range,
            vec![egui::Event::PointerMoved(at), click(at, true)],
        );
        range_frame(&ctx, &mut range, vec![click(at, false)]);
        range_frame(&ctx, &mut range, vec![]);
        for digit in ["8", "0", "0", "0"] {
            range_frame(&ctx, &mut range, vec![egui::Event::Text(digit.into())]);
            assert_eq!(range, (1000.0, 7000.0), "nothing commits while typing");
        }
        range_frame(&ctx, &mut range, vec![key(egui::Key::Enter)]);
        range_frame(&ctx, &mut range, vec![]);
        assert_eq!(range, (1000.0, 8000.0));
    }

    #[test]
    fn arrow_keys_step_the_focused_slider_and_keep_focus() {
        let ctx = egui::Context::default();
        let mut value = 35u8;
        frame(&ctx, &mut value, vec![], true);
        assert!(frame(&ctx, &mut value, vec![], false), "slider took focus");
        frame(&ctx, &mut value, vec![key(egui::Key::ArrowRight)], false);
        assert_eq!(value, 36);
        assert!(
            frame(&ctx, &mut value, vec![key(egui::Key::ArrowRight)], false),
            "Right keeps focus"
        );
        assert_eq!(value, 37);
        frame(&ctx, &mut value, vec![key(egui::Key::ArrowLeft)], false);
        assert_eq!(value, 36);
    }

    #[test]
    fn arrow_right_right_after_focus_still_steps() {
        let ctx = egui::Context::default();
        let mut value = 35u8;
        frame(&ctx, &mut value, vec![], true);
        let still = frame(&ctx, &mut value, vec![key(egui::Key::ArrowRight)], false);
        assert_eq!(value, 36);
        assert!(
            frame(&ctx, &mut value, vec![], false) || !still,
            "focus after the first Right"
        );
    }
}

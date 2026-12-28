//! ModeNav: the top-level workspace switch (`design/design-system/components/ModeNav/README.md`).
//!
//! Overline type (Saira 600, uppercase, 0.08em) with a 16px icon. The active mode is `cyan` with
//! a 2px cyan bar on the bottom edge carrying `glow-cyan`, the only glow in the chrome besides
//! the primary button hover.
//!
//! Since 4.2.0 the tools are in three groups (View, Check, Tune), each with a quiet label and a
//! hairline between groups. A row that does not fit becomes one menu button per group. The
//! shortcuts keep the `ActiveTool::ALL` order; the tooltip gives each tool's shortcut.

use eframe::egui::{
    self, Align, CornerRadius, Rect, Sense, TextFormat, pos2, text::LayoutJob, vec2,
};
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::state::{ActiveTool, ToolGroup};
use crate::ui::components::icon;
use crate::ui::fonts::{self, style};
use crate::ui::shortcuts::Shortcut;
use crate::ui::theme::{
    paint,
    tokens::{space, stroke},
};

/// Height of the mode nav row (px); the active bar sits on its bottom edge.
pub const MODE_NAV_HEIGHT: f32 = 40.0;

/// Width of the line between two groups (px)
const SEPARATOR_WIDTH: f32 = 1.0;
/// Narrowest a group's menu opens (px)
const GROUP_MENU_WIDTH: f32 = 220.0;

impl ActiveTool {
    /// The Phosphor icon for this mode.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            ActiveTool::LogViewer => icon::WAVEFORM,
            ActiveTool::ScatterPlot => icon::CHART_SCATTER,
            ActiveTool::Histogram => icon::GRID_FOUR,
            ActiveTool::LambdaDelay => icon::TIMER,
            ActiveTool::AccelEnrich => icon::CHART_LINE_UP,
            ActiveTool::FuelCorrection => icon::GAS_PUMP,
            ActiveTool::Pulls => icon::GAUGE,
            ActiveTool::Health => icon::HEARTBEAT,
            ActiveTool::KnockMap => icon::WAVE_SAWTOOTH,
        }
    }
}

/// What one frame of the tool row drew, for tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowLayout {
    /// Every tool has its own tab
    Tabs,
    /// The row was too narrow: one menu button per group
    Menus,
}

/// The tooltip of a tool: what it shows, and its shortcut.
pub(crate) fn tool_tooltip(tool: ActiveTool) -> String {
    let line = t!(crate::ui::empty_state::tool_line_key(tool)).to_string();
    let mut chars = line.chars();
    let line = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
        None => line,
    };
    crate::ui::shortcuts::with_keys(line, Shortcut::Tool(tool))
}

impl UltraLogApp {
    /// Render the mode nav: the tools by group (View, Check, Tune), each group with its label
    /// and a separator. When the tabs do not fit, each group is one menu button.
    pub fn render_tool_switcher(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        let overline = fonts::text_style(style::OVERLINE).resolve(ui.style());
        let icon_font = egui::FontId::proportional((overline.size * 16.0 / 11.0).round());
        let spacing = space::SPACE_4;

        let tab_job = |tool: Option<ActiveTool>, label: &str, caret: bool, color| {
            let mut job = LayoutJob::default();
            let base = TextFormat {
                color,
                valign: Align::Center,
                ..Default::default()
            };
            let mut lead = 0.0;
            if let Some(tool) = tool {
                job.append(
                    tool.icon(),
                    0.0,
                    TextFormat {
                        font_id: icon_font.clone(),
                        ..base.clone()
                    },
                );
                lead = space::SPACE_2;
            }
            job.append(
                label,
                lead,
                TextFormat {
                    font_id: overline.clone(),
                    extra_letter_spacing: overline.size * 0.08,
                    ..base.clone()
                },
            );
            if caret {
                job.append(
                    icon::CARET_DOWN,
                    space::SPACE_1,
                    TextFormat {
                        font_id: overline.clone(),
                        ..base
                    },
                );
            }
            job
        };
        let width_of = |ui: &egui::Ui, job: LayoutJob| {
            ui.painter().layout_job(job).size().x + 2.0 * space::SPACE_2
        };
        let group_label = |group: ToolGroup| group.label().to_uppercase();
        let group_job = |group: ToolGroup| tab_job(None, &group_label(group), false, t.ink_subtle);

        // Width of the full row: per group its label and tabs, and a separator between groups
        let labels: Vec<(ActiveTool, String)> = ActiveTool::GROUPED
            .into_iter()
            .map(|tool| (tool, tool.label().to_uppercase()))
            .collect();
        let mut full = 0.0;
        for (g, group) in ToolGroup::ALL.into_iter().enumerate() {
            if g > 0 {
                full += spacing + SEPARATOR_WIDTH + spacing;
            }
            full += ui.painter().layout_job(group_job(group)).size().x;
            for (tool, label) in labels.iter().filter(|(tool, _)| tool.group() == group) {
                full += spacing + width_of(ui, tab_job(Some(*tool), label, false, t.ink_muted));
            }
        }
        let layout = if full <= ui.available_width() {
            RowLayout::Tabs
        } else {
            RowLayout::Menus
        };
        self.tool_row_layout = Some(layout);

        let mut pick: Option<ActiveTool> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = spacing;
            for (g, group) in ToolGroup::ALL.into_iter().enumerate() {
                if g > 0 {
                    let (rect, _) = ui.allocate_exact_size(
                        vec2(SEPARATOR_WIDTH, MODE_NAV_HEIGHT),
                        Sense::hover(),
                    );
                    ui.painter().vline(
                        rect.center().x,
                        rect.shrink2(vec2(0.0, space::SPACE_3)).y_range(),
                        egui::Stroke::new(stroke::STROKE_HAIRLINE, t.line),
                    );
                }
                match layout {
                    RowLayout::Tabs => {
                        // The group label: quiet, not a control
                        let galley = ui.painter().layout_job(group_job(group));
                        let (rect, _) = ui.allocate_exact_size(
                            vec2(galley.size().x, MODE_NAV_HEIGHT),
                            Sense::hover(),
                        );
                        ui.painter().galley(
                            pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
                            galley,
                            t.ink_subtle,
                        );
                        for (tool, label) in labels.iter().filter(|(tool, _)| tool.group() == group)
                        {
                            let selected = self.active_tool == *tool;
                            let response = self.tool_tab(ui, selected, |color| {
                                tab_job(Some(*tool), label, false, color)
                            });
                            if response.clicked() {
                                pick = Some(*tool);
                            }
                            response.on_hover_text(tool_tooltip(*tool));
                        }
                    }
                    RowLayout::Menus => {
                        // One button per group. It names the active tool when that is in the
                        // group, so the row still says where the user is.
                        let active =
                            (self.active_tool.group() == group).then_some(self.active_tool);
                        let label = match active {
                            Some(tool) => tool.label().to_uppercase(),
                            None => group_label(group),
                        };
                        let response = self.tool_tab(ui, active.is_some(), |color| {
                            tab_job(active, &label, true, color)
                        });
                        egui::Popup::menu(&response)
                            .id(egui::Id::unique(("tool_group_menu", g)))
                            .show(|ui| {
                                ui.set_min_width(GROUP_MENU_WIDTH);
                                ui.label(
                                    egui::RichText::new(group_label(group))
                                        .text_style(fonts::text_style(style::OVERLINE))
                                        .color(t.ink_subtle),
                                );
                                for tool in group.tools() {
                                    let item = ui
                                        .add(
                                            egui::Button::selectable(
                                                self.active_tool == tool,
                                                format!("{}  {}", tool.icon(), tool.label()),
                                            )
                                            .shortcut_text(Shortcut::Tool(tool).text()),
                                        )
                                        .on_hover_text(tool_tooltip(tool));
                                    if item.clicked() {
                                        pick = Some(tool);
                                        ui.close();
                                    }
                                }
                            });
                        response.on_hover_text(group.label());
                    }
                }
            }
        });
        if let Some(tool) = pick {
            self.set_active_tool(tool);
        }
    }

    /// One tab of the row: text from `job` in the state's colour, and the cyan bar when
    /// selected.
    fn tool_tab(
        &self,
        ui: &mut egui::Ui,
        selected: bool,
        job: impl Fn(egui::Color32) -> LayoutJob,
    ) -> egui::Response {
        let t = self.tokens;
        let width = ui.painter().layout_job(job(t.ink_muted)).size().x;
        let (rect, response) = ui.allocate_exact_size(
            vec2(width + 2.0 * space::SPACE_2, MODE_NAV_HEIGHT),
            Sense::click(),
        );
        let color = if selected {
            t.cyan
        } else if response.hovered() {
            t.ink
        } else {
            t.ink_muted
        };
        let galley = ui.painter().layout_job(job(color));
        let text_pos = pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(text_pos, galley, color);

        if selected {
            let bar = Rect::from_min_max(
                pos2(rect.left(), rect.bottom() - stroke::STROKE_INDICATOR),
                rect.right_bottom(),
            );
            if let Some(glow) = paint::glow(&t, bar, 0, t.cyan) {
                ui.painter().add(glow);
            }
            ui.painter().rect_filled(bar, CornerRadius::ZERO, t.cyan);
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        response
    }
}

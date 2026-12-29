//! Channel selection and display UI components.

use eframe::egui;

use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::normalize::normalize_channel_name_with_custom;
use crate::ui::components::{self, icon};
use crate::ui::fonts::{self, style};
use crate::ui::plot_style;
use crate::ui::theme::{
    SeriesStroke,
    tokens::{radius, space, stroke},
};

impl UltraLogApp {
    /// Render selected channel cards
    pub fn render_selected_channels(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        // Compact cards (Q7): one line per channel. The values at the cursor are in the
        // plot's legend; min and max are in the card's hover card and its menu.
        let compact = self.compact_cards;
        if !compact {
            ui.label(
                egui::RichText::new(t!("channels.selected_title"))
                    .text_style(fonts::text_style(style::TITLE))
                    .color(t.ink),
            );
            ui.separator();
        }
        self.render_range_bar(ui);

        let use_normalization = self.field_normalization;

        // Get selected channels from the active tab
        let selected_channels = self.get_selected_channels().to_vec();

        // Pre-compute all display data to avoid borrow conflicts in closure
        /// One value line on a card. `jump` is the record and its time in the channel's own log.
        struct StatRow {
            label: std::borrow::Cow<'static, str>,
            value: String,
            jump: Option<(usize, f64)>,
            hint: &'static str,
        }
        struct ChannelCardData {
            color: egui::Color32,
            stroke: SeriesStroke,
            unit: String,
            display_name: String,
            is_computed: bool,
            rows: Vec<StatRow>,
            file_index: usize,
            /// "A" / "B" while the tab compares two logs.
            tag: Option<&'static str>,
            /// Log B's file name, shown under the name on B cards.
            source: Option<String>,
            /// A log-A card with no partner while comparing ("not in B").
            /// Compared logs this channel's group has no member from ("not in B, C")
            not_in: Vec<&'static str>,
            has_partner: bool,
            /// The palette slot, for the Colour menu
            slot: usize,
        }
        /// What a card's menu asks for; applied after the cards are drawn.
        enum CardAction {
            Colour(usize, usize),
            Move(usize, usize),
            /// Open the Channel names form on this channel
            Rename(usize),
        }

        // Cached min/max per card; fills the cache on first sight of a channel.
        let extrema: Vec<_> = selected_channels
            .iter()
            .map(|s| self.get_channel_extrema(s.file_index, s.channel_index))
            .collect();
        // Over the selected range, in display units. Without a range only fuel economy needs
        // them: its conversion is a reciprocal, so the raw minimum is the displayed maximum.
        let range = self.stats_range();
        let range_values: Vec<_> = selected_channels
            .iter()
            .map(|s| {
                let whole = || {
                    (s.channel.unit() == "L/100km").then_some((f64::NEG_INFINITY, f64::INFINITY))
                };
                range.or_else(whole).map(|r| self.channel_range_stats(s, r))
            })
            .collect();

        let tab = self.active_tab.map(|idx| &self.tabs[idx]);

        let mut channel_cards: Vec<ChannelCardData> = Vec::with_capacity(selected_channels.len());

        for (idx, selected) in selected_channels.iter().enumerate() {
            let (color32, series_stroke) = self.channel_style(selected);
            let tag = self.log_tag(selected);
            let has_partner = tab.is_some_and(|t| t.group_mates(idx).next().is_some());
            let source = tag
                .filter(|t| *t != "A")
                .and_then(|_| self.files.get(selected.file_index).map(|f| f.name.clone()));
            let not_in: Vec<&'static str> = match tab {
                Some(t) if tag == Some("A") && !selected.channel.is_computed() => {
                    let have = t.group_roles(idx);
                    t.others
                        .iter()
                        .filter(|o| !have.contains(&o.role))
                        .map(|o| o.role.letter())
                        .collect()
                }
                _ => Vec::new(),
            };
            let mut card_unit = String::new();

            // Get display name
            let channel_name = selected.channel.name();
            let display_name = if use_normalization {
                normalize_channel_name_with_custom(&channel_name, Some(&self.custom_normalizations))
            } else {
                channel_name
            };

            let times = self
                .files
                .get(selected.file_index)
                .map_or(&[][..], |f| f.log.get_times_as_f64());
            let row = |label, value: String, record: Option<usize>, hint| StatRow {
                label,
                value,
                jump: record.and_then(|r| Some((r, *times.get(r)?))),
                hint,
            };
            const TO_MIN: &str = "channels.jump_min";
            const TO_MAX: &str = "channels.jump_max";
            let places = self.value_places(selected);
            let mut rows = Vec::new();
            if let Some((stats, unit)) = &range_values[idx] {
                card_unit = unit.clone();
                // A channel with no sample in the range shows a dash, never 0
                let text =
                    |v: Option<f64>| v.map_or("\u{2013}".to_string(), |v| format!("{v:.places$}"));
                let at =
                    |f: fn(&crate::range_stats::RangeStats) -> f64| text(stats.as_ref().map(f));
                let min = row(
                    t!("channels.min"),
                    at(|s| s.min),
                    stats.map(|s| s.min_index),
                    TO_MIN,
                );
                let max = row(
                    t!("channels.max"),
                    at(|s| s.max),
                    stats.map(|s| s.max_index),
                    TO_MAX,
                );
                if range.is_some() {
                    let mean = row(t!("range.mean"), at(|s| s.mean), None, "");
                    let change = row(t!("range.change"), at(|s| s.change), None, "");
                    rows.extend([min, mean, max, change]);
                } else if stats.is_some() {
                    rows.extend([min, max]);
                }
            } else if let Some(e) = extrema[idx] {
                // Min/max with record indices, from the cache (no per-frame column scan)
                let source_unit = selected.channel.unit();
                let (min, unit) = self.unit_preferences.convert_value(e.min, source_unit);
                let (max, _) = self.unit_preferences.convert_value(e.max, source_unit);
                card_unit = unit.to_string();
                rows.push(row(
                    t!("channels.min"),
                    format!("{min:.places$}"),
                    Some(e.min_index),
                    TO_MIN,
                ));
                rows.push(row(
                    t!("channels.max"),
                    format!("{max:.places$}"),
                    Some(e.max_index),
                    TO_MAX,
                ));
            }

            channel_cards.push(ChannelCardData {
                color: color32,
                stroke: series_stroke,
                unit: card_unit,
                display_name,
                is_computed: selected.channel.is_computed(),
                rows,
                file_index: selected.file_index,
                tag,
                source,
                not_in,
                has_partner,
                slot: selected.color_index,
            });
        }
        // The plots a channel can move to (stacked mode with more than one plot)
        let plots: Vec<(usize, String)> = match tab {
            Some(t) if t.stacked_mode && t.plot_areas.len() > 1 => t
                .plot_areas
                .iter()
                .map(|p| (p.id, p.name.clone()))
                .collect(),
            _ => Vec::new(),
        };
        let palette: Vec<egui::Color32> =
            (0..crate::ui::theme::series_count(self.color_blind_mode || self.high_contrast))
                .map(|slot| self.series_style(slot).0)
                .collect();
        let mut card_action: Option<CardAction> = None;
        // On a compact card the values show while a range is selected
        let show_rows = !compact || range.is_some();

        let mut channel_to_remove: Option<usize> = None;
        let mut pair_to_remove: Option<usize> = None;
        // (file, record in that file, time in that file's own time)
        let mut jump_to: Option<(usize, usize, f64)> = None;

        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal_top(|ui| {
                for (i, card) in channel_cards.iter().enumerate() {
                    let frame = egui::Frame::NONE
                        .fill(t.bg_raised)
                        .stroke(egui::Stroke::new(stroke::STROKE_HAIRLINE, t.line))
                        .corner_radius(egui::CornerRadius::same(radius::RADIUS_MD))
                        .inner_margin(if compact {
                            egui::Margin {
                                left: 8,
                                right: 2,
                                top: 4,
                                bottom: 2,
                            }
                        } else {
                            egui::Margin {
                                left: 12,
                                right: 6,
                                top: 10,
                                bottom: 8,
                            }
                        })
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    // Series swatch: the line glyph, dashed when the line is
                                    let (sw, _) = ui.allocate_exact_size(
                                        egui::vec2(14.0, 14.0),
                                        egui::Sense::hover(),
                                    );
                                    plot_style::swatch(
                                        ui.painter(),
                                        sw.left_center(),
                                        sw.width(),
                                        card.color,
                                        card.stroke,
                                    );
                                    if card.is_computed {
                                        ui.label(
                                            egui::RichText::new("\u{0192}")
                                                .family(egui::FontFamily::Name(
                                                    fonts::DISPLAY_BOLD_ITALIC.into(),
                                                ))
                                                .color(t.magenta),
                                        )
                                        .on_hover_text(t!("channels.computed_badge"));
                                    }
                                    if let Some(tag) = card.tag {
                                        ui.label(
                                            egui::RichText::new(tag)
                                                .text_style(fonts::text_style(style::DATA))
                                                .color(t.ink_muted),
                                        )
                                        .on_hover_text(
                                            card.source.as_deref().unwrap_or(&card.display_name),
                                        );
                                    }
                                    let name = ui.label(
                                        egui::RichText::new(&card.display_name)
                                            .text_style(if compact {
                                                egui::TextStyle::Body
                                            } else {
                                                egui::TextStyle::Heading
                                            })
                                            .color(t.ink),
                                    );
                                    // The hover card: what the compact card leaves out
                                    if !show_rows && !card.rows.is_empty() {
                                        name.on_hover_ui(|ui| {
                                            for stat in &card.rows {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        egui::RichText::new(stat.label.as_ref())
                                                            .text_style(fonts::text_style(
                                                                style::LABEL,
                                                            ))
                                                            .color(t.ink_subtle),
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "{} {}",
                                                            stat.value, card.unit
                                                        ))
                                                        .text_style(egui::TextStyle::Monospace)
                                                        .color(t.ink),
                                                    );
                                                });
                                            }
                                        });
                                    }
                                    ui.add_space(if compact {
                                        space::SPACE_1
                                    } else {
                                        space::SPACE_4
                                    });
                                    // The card's menu: Colour, Move to plot, the jumps, Remove
                                    ui.menu_button(
                                        egui::RichText::new(icon::DOTS_THREE).color(t.ink_muted),
                                        |ui| {
                                            ui.menu_button(t!("channels.colour"), |ui| {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.set_max_width(5.0 * 26.0);
                                                    for (slot, &colour) in
                                                        palette.iter().enumerate()
                                                    {
                                                        let (rect, response) = ui
                                                            .allocate_exact_size(
                                                                egui::vec2(20.0, 20.0),
                                                                egui::Sense::click(),
                                                            );
                                                        ui.painter().rect_filled(
                                                            rect.shrink(2.0),
                                                            egui::CornerRadius::same(
                                                                radius::RADIUS_XS,
                                                            ),
                                                            colour,
                                                        );
                                                        if slot == card.slot || response.hovered() {
                                                            ui.painter().rect_stroke(
                                                                rect,
                                                                egui::CornerRadius::same(
                                                                    radius::RADIUS_XS + 1,
                                                                ),
                                                                egui::Stroke::new(
                                                                    stroke::STROKE_HAIRLINE,
                                                                    t.ink,
                                                                ),
                                                                egui::StrokeKind::Inside,
                                                            );
                                                        }
                                                        if response.clicked() {
                                                            card_action =
                                                                Some(CardAction::Colour(i, slot));
                                                            ui.close();
                                                        }
                                                    }
                                                });
                                            });
                                            if !plots.is_empty() {
                                                ui.menu_button(t!("channels.move_to_plot"), |ui| {
                                                    for (plot, name) in &plots {
                                                        if ui.button(name).clicked() {
                                                            card_action =
                                                                Some(CardAction::Move(i, *plot));
                                                            ui.close();
                                                        }
                                                    }
                                                });
                                            }
                                            if !card.is_computed
                                                && ui.button(t!("channels.rename")).clicked()
                                            {
                                                card_action = Some(CardAction::Rename(i));
                                                ui.close();
                                            }
                                            for stat in &card.rows {
                                                if let Some((record, time)) = stat.jump
                                                    && ui.button(t!(stat.hint)).clicked()
                                                {
                                                    jump_to = Some((card.file_index, record, time));
                                                    ui.close();
                                                }
                                            }
                                            ui.separator();
                                            if card.has_partner
                                                && ui.button(t!("compare.remove_group")).clicked()
                                            {
                                                pair_to_remove = Some(i);
                                                ui.close();
                                            }
                                            if ui.button(t!("channels.remove")).clicked() {
                                                channel_to_remove = Some(i);
                                                ui.close();
                                            }
                                        },
                                    );
                                    if !compact
                                        && card.has_partner
                                        && components::icon_button(
                                            ui,
                                            icon::TRASH,
                                            t!("compare.remove_group"),
                                        )
                                        .clicked()
                                    {
                                        pair_to_remove = Some(i);
                                    }
                                    if components::icon_button(ui, icon::X, t!("channels.remove"))
                                        .clicked()
                                    {
                                        channel_to_remove = Some(i);
                                    }
                                });
                                if let Some(source) = &card.source {
                                    ui.label(
                                        egui::RichText::new(source)
                                            .text_style(fonts::text_style(style::DATA_SM))
                                            .color(t.ink_subtle),
                                    );
                                } else if !card.not_in.is_empty() {
                                    ui.label(
                                        egui::RichText::new(t!(
                                            "compare.not_in",
                                            logs = card.not_in.join(", ")
                                        ))
                                        .text_style(fonts::text_style(style::DATA_SM))
                                        .color(t.ink_subtle),
                                    );
                                }

                                for stat in card.rows.iter().filter(|_| show_rows) {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(stat.label.as_ref())
                                                .text_style(fonts::text_style(style::LABEL))
                                                .color(t.ink_subtle),
                                        );
                                        ui.label(
                                            egui::RichText::new(&stat.value)
                                                .text_style(egui::TextStyle::Monospace)
                                                .color(t.ink),
                                        );
                                        if !card.unit.is_empty() {
                                            ui.label(
                                                egui::RichText::new(&card.unit)
                                                    .text_style(fonts::text_style(style::DATA_SM))
                                                    .color(t.ink_subtle),
                                            );
                                        }
                                        if let Some((record, time)) = stat.jump
                                            && components::icon_button(
                                                ui,
                                                icon::CARET_RIGHT,
                                                t!(stat.hint),
                                            )
                                            .clicked()
                                        {
                                            jump_to = Some((card.file_index, record, time));
                                        }
                                    });
                                }
                            });
                        });

                    // 2px series strip along the top edge
                    let r = frame.response.rect;
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            r.left_top(),
                            egui::vec2(r.width(), stroke::STROKE_INDICATOR),
                        ),
                        egui::CornerRadius {
                            nw: radius::RADIUS_MD,
                            ne: radius::RADIUS_MD,
                            sw: 0,
                            se: 0,
                        },
                        card.color,
                    );

                    ui.add_space(space::SPACE_1);
                }
            });
        });

        // Handle jump to min/max
        if let Some((file_index, record, time)) = jump_to {
            let (time, record) = self.cursor_for_file_sample(file_index, record, time);
            self.set_cursor_time(Some(time));
            self.set_cursor_record(Some(record));
            // Request the chart to center on this time
            self.set_jump_to_time(Some(time));
            // Stop playback when jumping
            self.is_playing = false;
            self.last_frame_time = None;
        }

        match card_action {
            Some(CardAction::Colour(index, slot)) => self.set_channel_colour(index, slot),
            Some(CardAction::Move(index, plot)) => self.move_channel_to_plot(index, plot),
            Some(CardAction::Rename(index)) => {
                let raw = self.active_tab.and_then(|t| {
                    let selected = self.tabs[t].selected_channels.get(index)?;
                    let file = self.files.get(selected.file_index)?;
                    Some(file.log.channels.get(selected.channel_index)?.name())
                });
                if let Some(raw) = raw {
                    self.open_channel_names_for(&raw);
                }
            }
            None => {}
        }
        if let Some(index) = pair_to_remove {
            self.remove_pair(index);
        } else if let Some(index) = channel_to_remove {
            self.remove_channel(index);
        }

        if selected_channels.is_empty() {
            ui.label(
                egui::RichText::new(t!("channels.click_to_add"))
                    .italics()
                    .color(t.ink_subtle),
            );
        }
    }
}

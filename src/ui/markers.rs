//! Markers in the Log Viewer: the list in Tool Properties, the flags on the plots, and the
//! changes to the saved markers. The data and the file format are in [`crate::markers`].

use std::borrow::Cow;
use std::path::Path;

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::markers::{self, MAX_MARKERS, MAX_TEXT, Marker, MarkerLibrary};
use crate::state::LoadedFile;
use crate::ui::components::{self, Kind, Status, icon};
use crate::ui::fonts::{self, style};
use crate::ui::theme::tokens::{radius, space, stroke};

/// The marker whose text is being typed.
pub struct MarkerEdit {
    /// The log it belongs to ([`marker_key`]).
    key: String,
    id: String,
    pub(crate) text: String,
    /// Give the field the keyboard focus when it is next drawn.
    focus: bool,
    /// The field was drawn since the last frame started.
    drawn: bool,
}

/// A marker file from another log, waiting for a yes.
pub struct PendingImport {
    key: String,
    library: MarkerLibrary,
}

/// Largest marker file read on import. A full one is about 200 KB.
const MAX_IMPORT_BYTES: u64 = 4 * 1024 * 1024;
/// Places turned into markers by one *Mark all*.
pub(crate) const MAX_MARK_ALL: usize = 100;

/// Where a file's markers are kept in memory: by content, so two copies of a log share them.
fn marker_key(file: &LoadedFile) -> Cow<'_, str> {
    match &file.content_id {
        Some(id) => Cow::Borrowed(id),
        None => Cow::Owned(format!("load-{}", file.load_id)),
    }
}

impl UltraLogApp {
    /// The markers of a file, in time order.
    pub fn markers(&self, file_index: usize) -> &[Marker] {
        self.files
            .get(file_index)
            .and_then(|f| self.markers.get(marker_key(f).as_ref()))
            .map_or(&[], |library| &library.items)
    }

    /// Read a file's saved markers, after it has loaded.
    pub(crate) fn load_markers(&mut self, file_index: usize) {
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let (Some(dir), Some(id)) = (&self.markers_dir, &file.content_id) else {
            return;
        };
        // Another copy of the log may have them open already.
        let mut library = match self.markers.remove(id) {
            Some(mut library) => {
                library.refresh();
                library
            }
            None => MarkerLibrary::load_from(dir.join(format!("{id}.json"))),
        };
        markers::fit_to_log(&mut library, file);
        let warning = library.take_load_warning();
        self.markers.insert(id.clone(), library);
        if let Some(details) = warning {
            self.show_toast_warning(&t!("markers.load_problem", details = details));
        }
    }

    /// Change a file's markers and save them. A failed save shows an error and keeps the change
    /// in memory.
    pub(crate) fn change_markers<R>(
        &mut self,
        file_index: usize,
        change: impl FnOnce(&mut Vec<Marker>, &LoadedFile) -> R,
    ) -> Option<R> {
        let file = self.files.get(file_index)?;
        let library = self
            .markers
            .entry(marker_key(file).into_owned())
            .or_default();
        library.refresh();
        markers::fit_to_log(library, file);
        let result = change(&mut library.items, file);
        markers::tidy(&mut library.items);
        markers::describe_log(library, file);
        if let Err(details) = library.save() {
            self.show_toast_error(&t!("markers.save_failed", details = details));
        }
        Some(result)
    }

    /// Add markers to a file, up to the limit. Returns how many were added; says so when the
    /// limit stopped some.
    pub(crate) fn add_markers(&mut self, file_index: usize, new: Vec<Marker>) -> usize {
        let wanted = new.len();
        let added = self.add_markers_quiet(file_index, new);
        if added < wanted {
            self.show_toast_warning(&t!("markers.limit", max = MAX_MARKERS));
        }
        added
    }

    /// Add markers up to the limit, with no toast. Returns how many were added.
    fn add_markers_quiet(&mut self, file_index: usize, new: Vec<Marker>) -> usize {
        let wanted = new.len();
        self.change_markers(file_index, |items, _| {
            let room = MAX_MARKERS.saturating_sub(items.len());
            items.extend(new.into_iter().take(room));
            wanted.min(room)
        })
        .unwrap_or(0)
    }

    /// Mark places with `text`: the first `MAX_MARK_ALL`, leaving out a place already marked
    /// with the same text (*Mark all* and MCP `mark_places`).
    pub(crate) fn mark_places(
        &mut self,
        file_index: usize,
        places: &[crate::find::Place],
        text: &str,
    ) -> crate::ipc::commands::PlacesMarkedInfo {
        let Some(file) = self.files.get(file_index) else {
            return crate::ipc::commands::PlacesMarkedInfo {
                places: 0,
                added: 0,
                already_marked: 0,
                over_limit: 0,
            };
        };
        let existing = self.markers(file_index);
        let tried: Vec<Marker> = places
            .iter()
            .take(MAX_MARK_ALL)
            .filter_map(|p| Marker::new(file, p.first, Some(p.last), text))
            .collect();
        let tried_count = tried.len();
        let new: Vec<Marker> = tried
            .into_iter()
            // A second click adds nothing
            .filter(|m| {
                !existing
                    .iter()
                    .any(|e| (e.first, e.last, &e.text) == (m.first, m.last, &m.text))
            })
            .collect();
        let already_marked = tried_count - new.len();
        let added = self.add_markers_quiet(file_index, new);
        // Over a limit: past the first MAX_MARK_ALL, or no room under MAX_MARKERS. A place
        // `Marker::new` refuses (a time that is not finite) is neither
        crate::ipc::commands::PlacesMarkedInfo {
            places: places.len(),
            added,
            already_marked,
            over_limit: places.len().saturating_sub(MAX_MARK_ALL)
                + (tried_count - already_marked - added),
        }
    }

    /// *Add marker* (M): the selected statistics range, or else the cursor. Opens its text field.
    pub fn add_marker_here(&mut self) {
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get(i)) else {
            return;
        };
        let file_index = tab.file_index;
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let times = file.log.get_times_as_f64();
        let range = tab.stats_range.and_then(|(a, b)| {
            let first = times.partition_point(|t| *t < a);
            let last = times.partition_point(|t| *t <= b).checked_sub(1)?;
            (last >= first).then_some((first, Some(last)))
        });
        let place = range.or_else(|| Some((super::find::cursor_record(tab, times)?, None)));
        self.add_marker_place(place);
    }

    /// *Add marker here* (right-click on a plot): a point marker at tab time `time`.
    pub(crate) fn add_marker_at(&mut self, time: f64) {
        let record = self.find_record_at_time(time);
        self.add_marker_place(record.map(|r| (r, None)));
    }

    /// Add a marker on log A at these records and open its text field.
    fn add_marker_place(&mut self, place: Option<(usize, Option<usize>)>) {
        let Some(file_index) = self
            .active_tab
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.file_index)
        else {
            return;
        };
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let Some(marker) = place.and_then(|(first, last)| Marker::new(file, first, last, ""))
        else {
            self.show_toast_warning(&t!("markers.no_cursor"));
            return;
        };
        self.commit_marker_edit();
        let id = marker.id.clone();
        if self.add_markers(file_index, vec![marker]) == 1 {
            self.open_panel(crate::state::ActivePanel::ToolProperties);
            self.edit_marker(file_index, &id);
        }
    }

    /// True while the GUI has this marker's note open: its draft would overwrite an edit (R13).
    pub(crate) fn marker_note_open(&self, id: &str) -> bool {
        self.marker_edit.as_ref().is_some_and(|e| e.id == id)
    }

    pub(crate) fn edit_marker(&mut self, file_index: usize, id: &str) {
        self.commit_marker_edit();
        let text = self.markers(file_index).iter().find(|m| m.id == id);
        let (Some(text), Some(file)) = (text.map(|m| m.text.clone()), self.files.get(file_index))
        else {
            return;
        };
        self.marker_edit = Some(MarkerEdit {
            key: marker_key(file).into_owned(),
            id: id.to_string(),
            text,
            focus: true,
            drawn: false,
        });
    }

    /// Save the text being typed and close the field.
    pub(crate) fn commit_marker_edit(&mut self) {
        self.save_marker_draft();
        self.marker_edit = None;
    }

    /// Save the text being typed and keep the field open.
    pub(crate) fn save_marker_draft(&mut self) {
        let Some(edit) = &self.marker_edit else {
            return;
        };
        let (id, text) = (edit.id.clone(), markers::clean_text(&edit.text));
        let Some(file_index) = self.files.iter().position(|f| marker_key(f) == edit.key) else {
            return;
        };
        let changed = |m: &Marker| m.id == id && m.text != text;
        if self.markers(file_index).iter().any(changed) {
            self.change_markers(file_index, |items, _| {
                if let Some(m) = items.iter_mut().find(|m| m.id == id) {
                    m.text = text;
                }
            });
        }
    }

    /// Call once at the start of a frame: a field that is no longer on screen (other tab, other
    /// panel) saves its text.
    pub(crate) fn check_marker_edit(&mut self) {
        match &mut self.marker_edit {
            Some(edit) if edit.drawn || edit.focus => edit.drawn = false,
            Some(_) => self.commit_marker_edit(),
            None => {}
        }
    }

    /// Delete markers by id. Returns how many were there. `undo` is false for a delete over MCP,
    /// which must not replace what the user can bring back.
    pub(crate) fn delete_markers(
        &mut self,
        file_index: usize,
        ids: &[String],
        undo: bool,
    ) -> usize {
        let removed = self
            .change_markers(file_index, |items, _| {
                let (gone, keep) = std::mem::take(items)
                    .into_iter()
                    .partition::<Vec<_>, _>(|m| ids.contains(&m.id));
                *items = keep;
                gone
            })
            .unwrap_or_default();
        let count = removed.len();
        if undo
            && count > 0
            && let Some(file) = self.files.get(file_index)
        {
            self.deleted_markers = Some((marker_key(file).into_owned(), removed));
        }
        count
    }

    /// Turn the places found by the active tab's search into markers.
    pub(super) fn mark_found_places(&mut self) {
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get(i)) else {
            return;
        };
        let file_index = tab.file_index;
        let places = tab.find.places().to_vec();
        let formula = tab.find.formula.clone();
        let total = places.len();
        let info = self.mark_places(file_index, &places, &formula);
        // Some had no room under MAX_MARKERS
        if info.over_limit > total.saturating_sub(MAX_MARK_ALL) {
            self.show_toast_warning(&t!("markers.limit", max = MAX_MARKERS));
        } else {
            let marked = total.min(MAX_MARK_ALL);
            self.show_toast_success(&t!("markers.marked", count = marked, total = total));
        }
    }

    fn go_to_marker(&mut self, file_index: usize, id: &str, jump: bool) {
        let Some(m) = self.markers(file_index).iter().find(|m| m.id == id) else {
            return;
        };
        let record = m.first;
        let Some(&time) = self.files[file_index].log.times.get(record) else {
            return;
        };
        let (time, record) = self.cursor_for_file_sample(file_index, record, time);
        self.set_cursor_time(Some(time));
        self.set_cursor_record(Some(record));
        if jump {
            self.set_jump_to_time(Some(time));
        }
        self.is_playing = false;
        self.last_frame_time = None;
    }

    // ---- Export and import -------------------------------------------------------------------

    fn export_markers(&mut self, file_index: usize) {
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let mut library = MarkerLibrary::default();
        library.items = self.markers(file_index).to_vec();
        markers::describe_log(&mut library, file);
        let Some(path) = rfd::FileDialog::new()
            .add_filter("UltraLog markers", &["json"])
            .set_file_name(format!("{}.ultralog-markers.json", file.name))
            .save_file()
        else {
            return;
        };
        match library.write_to(&path) {
            Ok(()) => self.show_toast_success(&t!("markers.exported", count = library.items.len())),
            Err(e) => self.show_toast_error(&t!("markers.save_failed", details = e)),
        }
    }

    /// Read a marker file. One from another log waits for a yes in the Markers section.
    pub(crate) fn import_markers(&mut self, file_index: usize, path: &Path) {
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let too_large = std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_IMPORT_BYTES);
        let text = if too_large {
            Err("the file is too large for a marker file".to_string())
        } else {
            std::fs::read_to_string(path).map_err(|e| e.to_string())
        };
        let read = text
            .and_then(|text| MarkerLibrary::parse(&text))
            .and_then(|library| {
                use crate::json_library::LibraryItem;
                if library.version > Marker::CURRENT_VERSION {
                    Err("the file is from a newer UltraLog".to_string())
                } else if library.items.is_empty() {
                    Err("the file has no markers".to_string())
                } else {
                    Ok(library)
                }
            });
        match read {
            Err(e) => self.show_toast_error(&t!("markers.import_failed", details = e)),
            Ok(library) if markers::is_from(&library, file) => {
                self.add_imported(file_index, library);
            }
            Ok(library) => {
                self.pending_marker_import = Some(PendingImport {
                    key: marker_key(file).into_owned(),
                    library,
                });
            }
        }
    }

    /// Add the markers of a file. A marker that is here already (same id) is replaced, so a file
    /// that comes back with edited notes does not double them.
    fn add_imported(&mut self, file_index: usize, mut library: MarkerLibrary) {
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let total = library.items.len();
        let new = if markers::is_from(&library, file) {
            markers::fit_to_log(&mut library, file);
            library.items
        } else {
            markers::fit_to_other_log(&library.items, file)
        };
        let outside = total - new.len();
        let wanted = new.len();
        let added = self
            .change_markers(file_index, |items, _| {
                let mut added = 0;
                for m in new {
                    if let Some(old) = items.iter_mut().find(|o| o.id == m.id) {
                        *old = m;
                    } else if items.len() < MAX_MARKERS {
                        items.push(m);
                    } else {
                        continue;
                    }
                    added += 1;
                }
                added
            })
            .unwrap_or(0);
        if added < wanted {
            self.show_toast_warning(&t!("markers.limit", max = MAX_MARKERS));
        } else if outside > 0 {
            self.show_toast_warning(&t!(
                "markers.imported_some",
                count = added,
                skipped = outside
            ));
        } else {
            self.show_toast_success(&t!("markers.imported", count = added));
        }
    }

    // ---- Tool Properties ---------------------------------------------------------------------

    /// The *Markers* section: the markers of the tab's own log.
    pub(super) fn render_markers(&mut self, ui: &mut egui::Ui, tab_idx: usize) {
        let t = self.tokens;
        let file_index = self.tabs[tab_idx].file_index;
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let key = marker_key(file).into_owned();
        let count = self.markers(file_index).len();

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(t!("markers.title")).heading().strong());
            if count > 0 {
                ui.label(
                    egui::RichText::new(count.to_string())
                        .small()
                        .color(t.ink_subtle),
                );
            }
        });
        ui.add_space(4.0);

        ui.horizontal_wrapped(|ui| {
            if components::button_sm(
                ui,
                Kind::Secondary,
                Some(icon::FLAG_PENNANT),
                t!("markers.add"),
            )
            .on_hover_text(t!("markers.add_tooltip"))
            .clicked()
            {
                self.add_marker_here();
            }
            if components::button_sm(ui, Kind::Ghost, None, t!("markers.import")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("UltraLog markers", &["json"])
                    .pick_file()
            {
                self.import_markers(file_index, &path);
            }
            if count > 0 {
                if components::button_sm(ui, Kind::Ghost, None, t!("markers.export")).clicked() {
                    self.export_markers(file_index);
                }
                if components::button_sm(ui, Kind::Ghost, None, t!("markers.delete_all")).clicked()
                {
                    let ids: Vec<String> = self
                        .markers(file_index)
                        .iter()
                        .map(|m| m.id.clone())
                        .collect();
                    self.delete_markers(file_index, &ids, true);
                }
            }
            let can_undo = self
                .deleted_markers
                .as_ref()
                .is_some_and(|(k, _)| *k == key);
            if can_undo
                && components::button_sm(ui, Kind::Ghost, None, t!("markers.undo")).clicked()
                && let Some((_, removed)) = self.deleted_markers.take()
            {
                self.add_markers(file_index, removed);
            }
        });

        if let Some(pending) = self.pending_marker_import.as_ref().filter(|p| p.key == key) {
            let name = markers::log_name(&pending.library).unwrap_or("?");
            let name = markers::clean_text(name);
            components::notice(
                ui,
                Status::Warning,
                &t!("markers.other_log", name = name),
                "",
            );
            ui.horizontal(|ui| {
                if components::button_sm(ui, Kind::Secondary, None, t!("markers.import_anyway"))
                    .clicked()
                    && let Some(p) = self.pending_marker_import.take()
                {
                    self.add_imported(file_index, p.library);
                }
                if components::button_sm(ui, Kind::Ghost, None, t!("compare.align_cancel"))
                    .clicked()
                {
                    self.pending_marker_import = None;
                }
            });
        }

        if self.markers(file_index).is_empty() {
            ui.label(
                egui::RichText::new(t!("markers.empty"))
                    .small()
                    .color(t.ink_subtle),
            );
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt(("markers", self.tabs[tab_idx].id))
            .max_height(220.0)
            .show(ui, |ui| self.render_marker_rows(ui, file_index, &key));
    }

    fn render_marker_rows(&mut self, ui: &mut egui::Ui, file_index: usize, key: &str) {
        enum Action {
            Jump(String),
            Edit(String),
            Delete(String),
            Stats((f64, f64)),
            Commit,
            Cancel,
        }
        let t = self.tokens;
        let mut action = None;
        // Taken out while the rows borrow the markers.
        let mut edit = self.marker_edit.take();
        let times = self.files[file_index].log.get_times_as_f64();
        // Heights of a row without and with text, measured as rows are drawn. A row out of view
        // is skipped with its height, so 500 markers cost what the visible ones cost.
        let heights_id = ui.scope_id().with("row_heights");
        let mut heights: [f32; 2] = ui.data(|d| d.get_temp(heights_id)).unwrap_or_default();
        for m in self.markers(file_index) {
            let Some((start, end)) = m.span(times) else {
                continue;
            };
            let editing = edit.as_ref().is_some_and(|e| e.id == m.id && e.key == key);
            let top = ui.cursor().min;
            let height = &mut heights[usize::from(!m.text.is_empty())];
            if !editing && *height > 0.0 {
                let row = egui::Rect::from_min_size(top, egui::vec2(1.0, *height));
                if !ui.is_rect_visible(row) {
                    ui.add_space(*height);
                    // The id the row would have used, or the rows after it change theirs and
                    // a note being typed loses the focus
                    ui.skip_ahead_auto_ids(1);
                    continue;
                }
            }
            ui.push_id(&m.id, |ui| {
                ui.horizontal(|ui| {
                    let label = match end {
                        Some(e) => {
                            format!("{} – {}", Self::format_time(start), Self::format_time(e))
                        }
                        None => Self::format_time(start),
                    };
                    let time = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(label)
                                    .text_style(fonts::text_style(style::DATA_SM))
                                    .color(t.ink_muted),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text(t!("markers.jump"));
                    if time.clicked() {
                        action = Some(Action::Jump(m.id.clone()));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if components::icon_button(ui, icon::X, t!("markers.delete")).clicked() {
                            action = Some(Action::Delete(m.id.clone()));
                        }
                        if components::icon_button(ui, icon::PENCIL_SIMPLE, t!("markers.edit"))
                            .clicked()
                        {
                            action = Some(Action::Edit(m.id.clone()));
                        }
                        if let Some(e) = end
                            && components::icon_button(ui, icon::CHART_BAR, t!("range.button"))
                                .clicked()
                        {
                            action = Some(Action::Stats((start, e)));
                        }
                        if components::icon_button(ui, icon::CARET_RIGHT, t!("markers.jump"))
                            .clicked()
                        {
                            action = Some(Action::Jump(m.id.clone()));
                        }
                    });
                });
                match edit.as_mut().filter(|e| e.id == m.id && e.key == key) {
                    Some(edit) => {
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut edit.text)
                                .hint_text(t!("markers.text_hint"))
                                .char_limit(MAX_TEXT)
                                .desired_width(ui.available_width()),
                        );
                        edit.drawn = true;
                        if edit.focus {
                            // After the field is drawn, so it does not take the M that
                            // added the marker as its first letter.
                            edit.focus = false;
                            field.request_focus();
                            field.scroll_to_me(None);
                        } else if !field.has_focus() {
                            let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                            action.get_or_insert(if escape {
                                Action::Cancel
                            } else {
                                Action::Commit
                            });
                        }
                    }
                    None if !m.text.is_empty() => {
                        ui.add(
                            egui::Label::new(egui::RichText::new(&m.text).color(t.ink)).truncate(),
                        );
                    }
                    None => {}
                }
            });
            ui.add_space(space::SPACE_1);
            if !editing {
                *height = ui.cursor().top() - top.y;
            }
        }
        ui.data_mut(|d| d.insert_temp(heights_id, heights));
        self.marker_edit = edit;
        // Any action on a row first saves the text that was being typed.
        match action {
            Some(Action::Cancel) => self.marker_edit = None,
            Some(Action::Commit) => self.commit_marker_edit(),
            Some(Action::Jump(id)) => self.go_to_marker(file_index, &id, true),
            Some(Action::Edit(id)) => self.edit_marker(file_index, &id),
            Some(Action::Delete(id)) => {
                self.commit_marker_edit();
                self.delete_markers(file_index, &[id], true);
            }
            Some(Action::Stats(range)) => self.set_stats_range(Some(range)),
            None => {}
        }
    }

    // ---- Plots -------------------------------------------------------------------------------

    /// Draw the flags and bands of log A's and log B's markers on one plot. A click on a flag
    /// moves the cursor to it.
    pub(super) fn paint_markers(
        &mut self,
        ui: &egui::Ui,
        transform: &egui_plot::PlotTransform,
        plot_area_id: usize,
    ) {
        struct Flag<'a> {
            x: f32,
            end: Option<f32>,
            file_index: usize,
            marker: &'a Marker,
            /// The compared log's letter; `None` for log A
            log_b: Option<&'static str>,
            times: (f64, Option<f64>),
        }
        let Some(tab) = self.active_tab.and_then(|i| self.tabs.get(i)) else {
            return;
        };

        let frame = *transform.frame();
        let x_at = |time: f64| {
            transform
                .position_from_point(&egui_plot::PlotPoint::new(time, 0.0))
                .x
        };
        let mut flags = Vec::new();
        let logs: Vec<(usize, Option<&'static str>)> = std::iter::once((tab.file_index, None))
            .chain(
                tab.others
                    .iter()
                    .map(|o| (o.file_index, Some(o.role.letter()))),
            )
            .collect();
        for (file_index, is_b) in logs {
            let Some(file) = self.files.get(file_index) else {
                continue;
            };
            let offset = tab.time_offset(file_index);
            for marker in self.markers(file_index) {
                let Some((start, end)) = marker.span(&file.log.times) else {
                    continue;
                };
                let times = (start + offset, end.map(|e| e + offset));
                let (x, end) = (x_at(times.0), times.1.map(x_at));
                if x > frame.right() || end.unwrap_or(x) < frame.left() {
                    continue;
                }
                flags.push(Flag {
                    x,
                    end,
                    file_index,
                    marker,
                    log_b: is_b,
                    times,
                });
            }
        }
        if flags.is_empty() {
            return;
        }
        flags.sort_by(|a, b| a.x.total_cmp(&b.x));

        let t = self.tokens;
        let painter = ui.painter().with_clip_rect(frame.intersect(ui.clip_rect()));
        let line = egui::Stroke::new(stroke::STROKE_HAIRLINE, t.ink_subtle);
        let font = fonts::text_style(style::DATA_SM).resolve(ui.style());
        // Below the marks of the search, which use the top edge
        let top = frame.top() + 3.0 * stroke::STROKE_INDICATOR;
        let flag_size = egui::vec2(10.0, 10.0);
        // Shift+drag and Align at cursor have the plot to themselves.
        let clickable = !self.selecting_range(ui) && !self.picking_alignment();
        let mut clicked = None;
        let mut text_end = f32::NEG_INFINITY;
        for (i, f) in flags.iter().enumerate() {
            if let Some(end) = f.end {
                let band = egui::Rect::from_x_y_ranges(f.x..=end, frame.y_range());
                painter.rect_filled(band, 0.0, t.ink.gamma_multiply(0.06));
                painter.vline(end, frame.y_range(), line);
            }
            painter.vline(f.x, frame.y_range(), line);
            if f.x < frame.left() {
                continue;
            }
            let flag = egui::Rect::from_min_size(egui::pos2(f.x, top), flag_size);
            painter.add(egui::Shape::convex_polygon(
                vec![flag.left_top(), flag.right_center(), flag.left_bottom()],
                t.ink,
                egui::Stroke::NONE,
            ));

            let text = match (f.log_b, f.marker.text.is_empty()) {
                (Some(l), true) => l.to_string(),
                (Some(l), false) => format!("{l} · {}", f.marker.text),
                (None, _) => f.marker.text.clone(),
            };
            let text_x = flag.right() + 3.0;
            // A flag at the same place does not take the room; the first text there is drawn
            let next = flags[i + 1..]
                .iter()
                .find(|n| n.x > flag.right())
                .map_or(frame.right(), |n| n.x);
            let room = (next - text_x - 6.0).min(180.0);
            if !text.is_empty()
                && text_x > text_end
                && room >= if f.marker.text.is_empty() { 10.0 } else { 40.0 }
            {
                let mut job =
                    egui::text::LayoutJob::simple_singleline(text.clone(), font.clone(), t.ink);
                job.wrap = egui::text::TextWrapping::truncate_at_width(room);
                let galley = painter.layout_job(job);
                text_end = text_x + galley.size().x;
                let at = egui::pos2(text_x, flag.center().y - galley.size().y / 2.0);
                painter.rect_filled(
                    egui::Rect::from_min_size(at, galley.size()).expand(2.0),
                    radius::RADIUS_XS,
                    t.plot_legend_bg,
                );
                painter.galley(at, galley, t.ink);
            }

            if clickable {
                let id = ui
                    .scope_id()
                    .with(("marker", plot_area_id, f.log_b, &f.marker.id));
                let response = ui
                    .interact(flag.expand(3.0).intersect(frame), id, egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_ui(|ui| {
                        let time = match f.times {
                            (a, Some(b)) => {
                                format!("{} – {}", Self::format_time(a), Self::format_time(b))
                            }
                            (a, None) => Self::format_time(a),
                        };
                        ui.label(egui::RichText::new(time).text_style(egui::TextStyle::Monospace));
                        if !text.is_empty() {
                            ui.label(text.as_str());
                        }
                    });
                if response.clicked() {
                    clicked = Some((f.file_index, f.marker.id.clone()));
                }
            }
        }
        if let Some((file_index, id)) = clicked {
            self.go_to_marker(file_index, &id, false);
        }
    }
}

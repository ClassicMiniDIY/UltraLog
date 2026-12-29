//! Tune tables in the tools (tune design T3-T7): the *From tune* menu, opening and attaching a
//! `.msq`, and the file card line.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use rust_i18n::t;

use crate::app::UltraLogApp;
use crate::tune::{TableKind, TableLoad, Tune, TuneSource, TuneTable};
use crate::ui::components::icon;

/// The *From tune* menu: the tune's tables of `kinds`. `refuse` gives the reason a table cannot be
/// used here (shown on hover, the entry disabled). Returns the table picked this frame.
pub fn from_tune_menu(
    ui: &mut egui::Ui,
    tune: Option<&Tune>,
    kinds: &[TableKind],
    refuse: impl Fn(&TuneTable) -> Option<String>,
) -> Option<TuneTable> {
    let label = format!("{} {}", icon::FILE_TEXT, t!("tune.from_tune"));
    let Some(tune) = tune else {
        ui.add_enabled(false, egui::Button::new(label))
            .on_disabled_hover_text(t!("tune.no_tune"));
        return None;
    };
    let tables: Vec<TuneTable> = tune
        .tables()
        .into_iter()
        .filter(|t| kinds.contains(&t.kind))
        .collect();
    if tables.is_empty() {
        ui.add_enabled(false, egui::Button::new(label))
            .on_disabled_hover_text(t!("tune.no_tables"));
        return None;
    }
    let mut picked = None;
    ui.menu_button(label, |ui| {
        ui.label(
            egui::RichText::new(tune.describe())
                .small()
                .color(ui.visuals().weak_text_color()),
        );
        for table in &tables {
            let text = format!("{} · {}", table.label(), table.load.label());
            match refuse(table) {
                Some(reason) => {
                    ui.add_enabled(false, egui::Button::new(text))
                        .on_disabled_hover_text(reason);
                }
                None => {
                    if ui.button(text).clicked() {
                        picked = Some(table.clone());
                        ui.close();
                    }
                }
            }
        }
    })
    .response
    .on_hover_text(t!("tune.from_tune_hint"));
    picked
}

/// Why a table cannot be binned against a tool whose load is `tool_load` ("MAP" or "TPS"), or
/// `None` when it can (T5).
pub fn load_refusal(table: &TuneTable, tool_load: &str) -> Option<String> {
    match &table.load {
        TableLoad::Other(load) => Some(t!("tune.load_other", load = load).to_string()),
        l if l.label() != tool_load => Some(t!("tune.load_mismatch", load = l.label()).to_string()),
        _ => None,
    }
}

impl UltraLogApp {
    /// Read an `.msq` and attach it to the active tab's log (T7). With no log open it is refused.
    pub fn open_tune_file(&mut self, path: PathBuf) {
        let Some(file_index) = self
            .active_tab
            .and_then(|t| self.tabs.get(t))
            .map(|t| t.file_index)
        else {
            self.show_toast_error(&t!("tune.open_log_first"));
            return;
        };
        self.attach_tune(file_index, path);
    }

    /// Read an `.msq` and attach it to a log, with a toast either way.
    pub fn attach_tune(&mut self, file_index: usize, path: PathBuf) {
        if file_index >= self.files.len() {
            return;
        }
        if let Err(e) = self.attach_tune_from(file_index, path) {
            self.show_toast_error(&format!("{}: {e}", t!("tune.open_failed")));
        }
    }

    /// Read an `.msq` and attach it to a log; the error says why not (MCP `attach_tune`, R18).
    pub(crate) fn attach_tune_from(
        &mut self,
        file_index: usize,
        path: PathBuf,
    ) -> Result<(), String> {
        if file_index >= self.files.len() {
            return Err(format!("Invalid file ID: {file_index}"));
        }
        let tune = std::fs::metadata(&path)
            .map_err(|e| e.to_string())
            .and_then(|m| {
                if m.len() as usize > crate::tune::MAX_TUNE_BYTES {
                    Err("The file is too large to be a TunerStudio tune".to_string())
                } else {
                    std::fs::read(&path).map_err(|e| e.to_string())
                }
            })
            .and_then(|bytes| Tune::parse(&bytes, TuneSource::File(path.clone())))?;
        let file = &mut self.files[file_index];
        file.opened_tune = Some(Arc::new(tune));
        let name = file.name.clone();
        let tune = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.show_toast_success(&t!("tune.attached_file", tune = tune, log = name));
        Ok(())
    }

    /// The *Open tune…* dialog.
    pub fn open_tune_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(t!("tune.file_filter"), &["msq"])
            .pick_file()
        {
            self.open_tune_file(path);
        }
    }
}

/// The file card line for a log's tune: text, hover (the tune's own write date) and whether the
/// user opened it (so it can be detached).
pub fn card_line(file: &crate::state::LoadedFile, tune: &Tune) -> (String, String, bool) {
    let text = match tune.source {
        TuneSource::Log => t!("tune.in_log", tune = tune.describe()),
        TuneSource::File(_) => t!("tune.opened", tune = tune.describe()),
    };
    (
        format!("{} {text}", icon::FILE_TEXT),
        tune.write_date.clone(),
        file.opened_tune.is_some(),
    )
}

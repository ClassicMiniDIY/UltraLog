//! A named list of items kept in one JSON file in the config directory: plot layouts
//! (`plot_layouts.json`, issue #124) and histogram templates (`histogram_templates.json`,
//! issue #154).
//!
//! The file is written at once on every change and is never lost: an unreadable file is backed
//! up before anything is written over it, a file from a newer format version is read-only, a
//! change re-reads the file first so a second running UltraLog's save is merged, and writes go
//! through a per-process temp file, `sync_all` and a rename. Designs:
//! `docs/plans/2026-12-08-plot-layouts.md` (D2a) and `docs/plans/2026-12-13-histogram-templates.md`.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde::ser::SerializeMap;

use crate::settings::UserSettings;

/// One kind of item a [`JsonLibrary`] holds.
pub trait LibraryItem: Clone + Serialize + DeserializeOwned {
    /// File name in the config directory.
    const FILE_NAME: &'static str;
    /// JSON key of the item list. Fixed for the life of the format: older files use it.
    const LIST_KEY: &'static str;
    /// Format version this build writes.
    const CURRENT_VERSION: u32;
    /// The items in plain words, for messages ("layouts").
    const WHAT: &'static str;

    /// The name the item is saved, found and replaced under.
    fn name(&self) -> &str;
}

/// The saved items of one kind.
#[derive(Debug, Clone)]
pub struct JsonLibrary<T: LibraryItem> {
    pub version: u32,
    pub items: Vec<T>,
    /// The other fields of the file, written back as they were read.
    pub header: serde_json::Map<String, serde_json::Value>,
    /// Where `save` writes. `None` (the default, and every test) keeps the library in memory.
    path: Option<PathBuf>,
    /// Why `save` must not write: the file could not be read and no backup could be made, or a
    /// newer UltraLog wrote it (saving would drop fields this version does not know).
    read_only: Option<String>,
    /// A problem found by `load`, for the app to show once.
    load_warning: Option<String>,
    /// The last save failed, so the list in memory is newer than the file.
    unsaved: bool,
}

impl<T: LibraryItem> Default for JsonLibrary<T> {
    fn default() -> Self {
        Self {
            version: T::CURRENT_VERSION,
            items: Vec::new(),
            header: serde_json::Map::new(),
            path: None,
            read_only: None,
            load_warning: None,
            unsaved: false,
        }
    }
}

/// `{"version": n, <header fields>, "<LIST_KEY>": [...]}`, in that order.
impl<T: LibraryItem> Serialize for JsonLibrary<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_map(Some(2 + self.header.len()))?;
        s.serialize_entry("version", &self.version)?;
        for (key, value) in &self.header {
            s.serialize_entry(key, value)?;
        }
        s.serialize_entry(T::LIST_KEY, &self.items)?;
        s.end()
    }
}

/// How reading the library file went.
enum Read<T: LibraryItem> {
    Missing,
    Parsed(JsonLibrary<T>),
    /// The file exists but could not be read or parsed.
    Failed(String),
}

impl<T: LibraryItem> JsonLibrary<T> {
    /// Path of the library file in the UltraLog config directory.
    pub fn default_path() -> Option<PathBuf> {
        UserSettings::get_config_dir().map(|p| p.join(T::FILE_NAME))
    }

    /// Load the library from the config directory.
    pub fn load() -> Self {
        match Self::default_path() {
            Some(path) => Self::load_from(path),
            None => {
                tracing::warn!("Could not determine config directory for {}", T::WHAT);
                Self::default()
            }
        }
    }

    /// Parse library JSON. Unknown fields are ignored and missing ones default; a missing
    /// version is version 1, the first format.
    pub fn parse(text: &str) -> Result<Self, String> {
        // Editors that write a UTF-8 BOM would otherwise make the whole file unreadable.
        let value: serde_json::Value =
            serde_json::from_str(text.trim_start_matches('\u{FEFF}')).map_err(|e| e.to_string())?;
        let serde_json::Value::Object(mut map) = value else {
            return Err("the file is not a JSON object".to_string());
        };
        let version = match map.remove("version") {
            None | Some(serde_json::Value::Null) => 1,
            Some(v) => serde_json::from_value::<u32>(v).map_err(|e| format!("version: {e}"))?,
        };
        let items = match map.remove(T::LIST_KEY) {
            None | Some(serde_json::Value::Null) => Vec::new(),
            Some(v) => {
                serde_json::from_value::<Vec<T>>(v).map_err(|e| format!("{}: {e}", T::LIST_KEY))?
            }
        };
        Ok(Self {
            version,
            items,
            header: map,
            ..Self::default()
        })
    }

    fn read(path: &Path) -> Read<T> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Missing,
            Err(e) => return Read::Failed(e.to_string()),
        };
        let Ok(text) = String::from_utf8(bytes) else {
            return Read::Failed("the file is not UTF-8 text".to_string());
        };
        match Self::parse(&text) {
            Ok(library) => Read::Parsed(library),
            Err(e) => Read::Failed(e),
        }
    }

    /// Load the library from `path`; later saves go to the same path.
    ///
    /// A file that exists but cannot be read is never written over silently: it is copied to
    /// `<file>.json.bak` first, and if even that fails the library refuses to save. A file from
    /// a newer version loads but is not saved, so its unknown fields survive.
    pub fn load_from(path: PathBuf) -> Self {
        let mut library = match Self::read(&path) {
            Read::Missing => Self::default(),
            Read::Parsed(mut library) => {
                if library.version > T::CURRENT_VERSION {
                    let why = Self::newer_version(&path, library.version);
                    tracing::warn!("{why}");
                    library.read_only = Some(why.clone());
                    library.load_warning = Some(why);
                }
                library
            }
            Read::Failed(e) => {
                tracing::error!("Failed to read {} {:?}: {}", T::WHAT, path, e);
                let backup = path.with_extension("json.bak");
                let mut library = Self::default();
                match std::fs::copy(&path, &backup) {
                    Ok(_) => {
                        library.load_warning = Some(format!(
                            "Could not read {} ({e}). A copy is at {}.",
                            path.display(),
                            backup.display()
                        ));
                    }
                    Err(copy_err) => {
                        let why = format!(
                            "Could not read {} ({e}) or back it up ({copy_err}); {} are not saved until it is fixed",
                            path.display(),
                            T::WHAT
                        );
                        library.read_only = Some(why.clone());
                        library.load_warning = Some(why);
                    }
                }
                library
            }
        };
        if library.read_only.is_none() {
            library.version = T::CURRENT_VERSION;
        }
        library.path = Some(path);
        library
    }

    /// The problem `load` found, once.
    pub fn take_load_warning(&mut self) -> Option<String> {
        self.load_warning.take()
    }

    fn newer_version(path: &Path, version: u32) -> String {
        format!(
            "{} was written by a newer UltraLog (format {version}); update UltraLog to change {}",
            path.display(),
            T::WHAT
        )
    }

    /// Re-read the file before a change, so a save from a second running UltraLog is not lost.
    /// Keeps the in-memory list when the file is missing or unreadable, and when the last save
    /// failed. A file that a newer UltraLog has written since is not saved over.
    pub fn refresh(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        if self.read_only.is_some() {
            return;
        }
        if let Read::Parsed(disk) = Self::read(path) {
            if disk.version > T::CURRENT_VERSION {
                self.read_only = Some(Self::newer_version(path, disk.version));
            }
            if self.unsaved {
                return;
            }
            self.items = disk.items;
            self.header = disk.header;
        }
    }

    /// Write the library to its path. In-memory libraries do nothing.
    pub fn save(&mut self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(why) = &self.read_only {
            return Err(why.clone());
        }
        let result = self.write_to(path);
        self.unsaved = result.is_err();
        result
    }

    /// Write the library to any path (an export), with the same crash safety as [`Self::save`].
    pub fn write_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {e}"))?;
        }
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize {}: {e}", T::WHAT))?;
        // Write a temporary file, flush it to disk, then rename it over the library, so neither
        // a crash nor a power loss can leave a truncated file. The name is per process so two
        // running copies of UltraLog never rename each other's half-written file.
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let write = || -> std::io::Result<()> {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
            std::fs::rename(&tmp, path)
        };
        write().map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("Failed to write {}: {e}", T::WHAT)
        })
    }

    /// The item called `name`, if any.
    pub fn find(&self, name: &str) -> Option<&T> {
        self.items.iter().find(|l| l.name() == name)
    }

    /// Add `item`, replacing one with the same name in place. Returns `true` if it replaced.
    pub fn upsert(&mut self, item: T) -> bool {
        if let Some(existing) = self.items.iter_mut().find(|l| l.name() == item.name()) {
            *existing = item;
            true
        } else {
            self.items.push(item);
            false
        }
    }

    /// Remove the item called `name`. Returns `true` if one was removed.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|l| l.name() != name);
        self.items.len() != before
    }

    /// The item names, in saved order.
    pub fn names(&self) -> Vec<String> {
        self.items.iter().map(|i| i.name().to_string()).collect()
    }
}

//! Markers and notes: named points and ranges on a log, kept for the next time it opens.
//! Design: `docs/plans/2026-12-15-markers-and-notes.md`. The app side is in [`crate::ui::markers`].
//!
//! The markers of one log are a [`JsonLibrary`] in `{config_dir}/markers/<content id>.json`, so a
//! renamed or moved log keeps them. An exported marker file has the same format.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::json_library::{JsonLibrary, LibraryItem};
use crate::state::{LoadedFile, TimeUnit, nearest_record, record_at};

/// Longest marker text, in characters.
pub const MAX_TEXT: usize = 200;
/// Most markers on one log.
pub const MAX_MARKERS: usize = 500;

/// A named point (`last` is `None`) or range of records.
///
/// The record numbers are the position. The times are only used when the log no longer has the
/// number of records it had when the marker was saved, or for a marker from another log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    #[serde(default)]
    pub id: String,
    pub first: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<usize>,
    /// Time of `first` as the parser read it, before any time-unit switch.
    #[serde(default)]
    pub time: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<f64>,
    #[serde(default)]
    pub text: String,
}

/// The markers of one log, or an exported marker file.
pub type MarkerLibrary = JsonLibrary<Marker>;

impl LibraryItem for Marker {
    const FILE_NAME: &'static str = "markers.json";
    const LIST_KEY: &'static str = "markers";
    const CURRENT_VERSION: u32 = 1;
    const WHAT: &'static str = "markers";

    fn name(&self) -> &str {
        &self.id
    }
}

impl Marker {
    /// A marker on `first..=last` of `file`, or `None` when the log has no such record or the
    /// record has no usable time (JSON cannot hold NaN, and the file would not load again).
    pub fn new(file: &LoadedFile, first: usize, last: Option<usize>, text: &str) -> Option<Self> {
        let times = file.log.get_times_as_f64();
        let scale = parsed_time_scale(file);
        let time = |i: usize| times.get(i).map(|t| t * scale).filter(|t| t.is_finite());
        let last = last.filter(|l| *l > first);
        Some(Self {
            id: new_id(),
            first,
            last,
            time: time(first)?,
            end_time: match last {
                Some(l) => Some(time(l)?),
                None => None,
            },
            text: clean_text(text),
        })
    }

    /// Start and end in the log's current time. A point has no end.
    pub fn span(&self, times: &[f64]) -> Option<(f64, Option<f64>)> {
        let start = *times.get(self.first)?;
        Some((start, self.last.and_then(|l| times.get(l).copied())))
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// One line, no control characters, at most [`MAX_TEXT`] characters.
pub fn clean_text(text: &str) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    line.trim().chars().take(MAX_TEXT).collect()
}

/// Factor from the log's current times to the times the parser read. It is 1 unless the user
/// switched an assumed time unit, which is not kept for the next load.
fn parsed_time_scale(file: &LoadedFile) -> f64 {
    match (TimeUnit::assumed_by(&file.log.meta), file.assumed_time_unit) {
        (Some(TimeUnit::Seconds), Some(TimeUnit::Milliseconds)) => 1000.0,
        (Some(TimeUnit::Milliseconds), Some(TimeUnit::Seconds)) => 0.001,
        _ => 1.0,
    }
}

const RECORDS: &str = "records";
const LOG_NAME: &str = "log";
const LOG_ID: &str = "log_id";

/// Write which log the markers belong to into the file header.
pub fn describe_log(library: &mut MarkerLibrary, file: &LoadedFile) {
    let header = &mut library.header;
    header.insert(RECORDS.into(), file.log.record_count().into());
    header.insert(LOG_NAME.into(), file.name.clone().into());
    if let Some(id) = &file.content_id {
        header.insert(LOG_ID.into(), id.clone().into());
    }
}

/// The name of the log a marker file was made from.
pub fn log_name(library: &MarkerLibrary) -> Option<&str> {
    library.header.get(LOG_NAME)?.as_str()
}

/// Whether a marker file was made from `file`.
pub fn is_from(library: &MarkerLibrary, file: &LoadedFile) -> bool {
    let id = library.header.get(LOG_ID).and_then(|v| v.as_str());
    id.is_some() && id == file.content_id.as_deref()
}

/// Put the markers on the records of their own log. When the number of records changed since the
/// file was saved (a later version reads the log differently) the times decide.
pub fn fit_to_log(library: &mut MarkerLibrary, file: &LoadedFile) {
    let times = file.log.get_times_as_f64();
    let Some(end) = times.len().checked_sub(1) else {
        return;
    };
    let saved = library.header.get(RECORDS).and_then(|v| v.as_u64());
    let moved = saved.is_some_and(|n| n != times.len() as u64);
    let scale = parsed_time_scale(file);
    let place = |record: usize, time: Option<f64>| {
        if moved && let Some(t) = time {
            nearest_record(times, t / scale).unwrap_or(0)
        } else {
            record.min(end)
        }
    };
    for m in &mut library.items {
        m.first = place(m.first, Some(m.time));
        m.last = m
            .last
            .map(|l| place(l, m.end_time))
            .filter(|l| *l > m.first);
        if m.last.is_none() {
            m.end_time = None;
        }
        m.text = clean_text(&m.text);
    }
    tidy(&mut library.items);
    library.header.insert(RECORDS.into(), times.len().into());
}

/// Markers of another log, placed on `file` by time. Those outside its span are left out.
pub fn fit_to_other_log(items: &[Marker], file: &LoadedFile) -> Vec<Marker> {
    let times = file.log.get_times_as_f64();
    let scale = parsed_time_scale(file);
    let at = |t: f64| record_at(times, t / scale);
    items
        .iter()
        .filter_map(|m| {
            let first = at(m.time)?;
            // Keep the id, so importing the same file twice replaces instead of doubling
            Marker::new(file, first, m.end_time.and_then(at), &m.text).map(|mut new| {
                new.id = m.id.clone();
                new
            })
        })
        .collect()
}

/// Time order, and one marker per id.
pub fn tidy(items: &mut [Marker]) {
    let mut seen = std::collections::HashSet::new();
    for m in items.iter_mut() {
        if m.id.is_empty() || !seen.insert(m.id.clone()) {
            m.id = new_id();
        }
    }
    items.sort_by_key(|m| (m.first, m.last));
}

/// Bytes read at each end of a log for its content id.
const END_BYTES: u64 = 64 * 1024;
/// Blocks read between the ends, and the size of each.
const BLOCKS: u64 = 64;
const BLOCK_BYTES: u64 = 4 * 1024;

/// An id for a log's content: its size and a hash of both ends and of evenly spaced blocks
/// between them, so a 2 GB log costs about 400 KB of reading.
pub fn content_id(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut hash = FNV_OFFSET;
    let mut buf = Vec::new();
    let mut read = |start: u64, len: u64| -> std::io::Result<()> {
        buf.clear();
        file.seek(SeekFrom::Start(start))?;
        file.by_ref().take(len).read_to_end(&mut buf)?;
        hash = fnv1a(hash, &buf);
        Ok(())
    };
    if size <= 2 * END_BYTES + BLOCKS * BLOCK_BYTES {
        read(0, size)?;
    } else {
        read(0, END_BYTES)?;
        for i in 1..=BLOCKS {
            read(size / (BLOCKS + 1) * i, BLOCK_BYTES)?;
        }
        read(size - END_BYTES, END_BYTES)?;
    }
    Ok(format!("{size}-{hash:032x}"))
}

/// 128-bit FNV-1a. It only has to tell a user's own logs apart, not resist an attacker, and it
/// must give the same value in every version of UltraLog.
const FNV_OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
const FNV_PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

fn fnv1a(hash: u128, bytes: &[u8]) -> u128 {
    bytes
        .iter()
        .fold(hash, |h, b| (h ^ u128::from(*b)).wrapping_mul(FNV_PRIME))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tables::synthetic::SyntheticLog;
    use crate::parsers::types::EcuType;

    /// 10 Hz for 10 s.
    fn file() -> LoadedFile {
        let log = SyntheticLog::new(10.0, 10.0).log;
        let mut f = LoadedFile::new("a.csv".into(), "a.csv".into(), EcuType::Aim, log);
        f.content_id = Some("1-a".into());
        f
    }

    #[test]
    fn hash_is_fnv1a_128() {
        // Published test vector. A change here would lose every saved marker.
        assert_eq!(
            fnv1a(FNV_OFFSET, b"a"),
            0xd228_cb69_6f1a_8caf_7891_2b70_4e4a_8964
        );
    }

    #[test]
    fn content_id_follows_the_content_not_the_name() {
        let dir = std::env::temp_dir().join(format!("ultralog-markers-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            content_id(&path).unwrap()
        };
        let big: Vec<u8> = (0..2_000_000u32).map(|i| (i % 251) as u8).collect();
        let a = write("a.csv", &big);
        assert_eq!(a, write("renamed.csv", &big));
        let mut other = big.clone();
        // A different middle: 100 KB changed, equal size and ends
        other[900_000..1_000_000].fill(7);
        assert_ne!(a, write("b.csv", &other));
        assert_ne!(write("c.csv", b""), write("d.csv", b"x"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_changed_record_count_places_markers_by_time() {
        let f = file();
        let mut lib = MarkerLibrary::default();
        lib.items
            .push(Marker::new(&f, 20, Some(40), "pull").unwrap());
        describe_log(&mut lib, &f);

        // Same count: the record number decides, even against a different time
        let mut same = lib.clone();
        same.items[0].time = 9.0;
        fit_to_log(&mut same, &f);
        assert_eq!((same.items[0].first, same.items[0].last), (20, Some(40)));

        // Half the records
        let mut half = file();
        half.log = SyntheticLog::new(5.0, 10.0).log;
        fit_to_log(&mut lib, &half);
        assert_eq!((lib.items[0].first, lib.items[0].last), (10, Some(20)));
        assert_eq!(lib.header["records"], half.log.record_count());
    }

    #[test]
    fn another_logs_markers_outside_the_span_are_left_out() {
        let f = file();
        let mut inside = Marker::new(&f, 30, None, "ok").unwrap();
        inside.time = 3.0;
        let mut outside = inside.clone();
        outside.time = 500.0;
        let got = fit_to_other_log(&[inside, outside], &f);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].first, 30);
    }

    #[test]
    fn a_damaged_file_gives_usable_markers() {
        let f = file();
        let json = r#"{"markers":[
            {"first":99999,"text":"a\nb\u0007"},
            {"id":"x","first":5,"last":2},{"id":"x","first":1}]}"#;
        let mut lib = MarkerLibrary::parse(json).unwrap();
        fit_to_log(&mut lib, &f);
        let firsts: Vec<_> = lib.items.iter().map(|m| (m.first, m.last)).collect();
        assert_eq!(
            firsts,
            [(1, None), (5, None), (f.log.record_count() - 1, None)]
        );
        assert_eq!(lib.items[2].text, "a b");
        assert_ne!(lib.items[0].id, lib.items[1].id);
        assert_eq!(clean_text(&"é".repeat(300)).chars().count(), MAX_TEXT);
    }
}

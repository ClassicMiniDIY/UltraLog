use serde::Serialize;
use std::error::Error;

use super::aim::{AimChannel, AimMeta};
use super::bluedriver::{BlueDriverChannel, BlueDriverMeta};
use super::dynamicefi::{DynamicEfiChannel, DynamicEfiMeta};
use super::ecumaster::{EcuMasterChannel, EcuMasterMeta};
use super::emerald::{EmeraldChannel, EmeraldMeta};
use super::generic::{GenericChannel, GenericMeta};
use super::haltech::{HaltechChannel, HaltechMeta};
use super::link::{LinkChannel, LinkMeta};
use super::locomotive::{LocomotiveChannel, LocomotiveMeta};
use super::megasquirt::{MegaSquirtChannel, MegaSquirtMeta};
use super::mhd::{MhdChannel, MhdMeta};
use super::motorsport_electronics::{MotorsportElectronicsChannel, MotorsportElectronicsMeta};
use super::msl::{MslChannel, MslMeta};
use super::racechrono::{RaceChronoChannel, RaceChronoMeta};
use super::romraider::{RomRaiderChannel, RomRaiderMeta};
use super::speeduino::{SpeeduinoChannel, SpeeduinoMeta};
use super::tactrix::{TactrixChannel, TactrixMeta};
use super::torque::{TorqueChannel, TorqueMeta};
use super::woolich::{WoolichChannel, WoolichMeta};
use crate::adapters::{ChannelCategory, ChannelMetadata, get_channel_metadata};

/// Metadata enum supporting different ECU formats
#[derive(Clone, Debug, Serialize, Default)]
pub enum Meta {
    Aim(AimMeta),
    BlueDriver(BlueDriverMeta),
    DynamicEfi(DynamicEfiMeta),
    Tactrix(TactrixMeta),
    Emerald(EmeraldMeta),
    Generic(GenericMeta),
    Haltech(HaltechMeta),
    EcuMaster(EcuMasterMeta),
    Link(LinkMeta),
    Locomotive(LocomotiveMeta),
    MegaSquirt(MegaSquirtMeta),
    Mhd(MhdMeta),
    MotorsportElectronics(MotorsportElectronicsMeta),
    Msl(MslMeta),
    RaceChrono(RaceChronoMeta),
    RomRaider(RomRaiderMeta),
    Speeduino(SpeeduinoMeta),
    Torque(TorqueMeta),
    Woolich(WoolichMeta),
    #[default]
    Empty,
}

/// Information for a computed channel
#[derive(Clone, Debug, serde::Serialize)]
pub struct ComputedChannelInfo {
    /// Display name for the channel
    pub name: String,
    /// The formula expression
    pub formula: String,
    /// Unit to display
    pub unit: String,
}

/// Channel enum supporting different ECU formats
#[derive(Clone, Debug)]
pub enum Channel {
    Aim(AimChannel),
    BlueDriver(BlueDriverChannel),
    DynamicEfi(DynamicEfiChannel),
    Tactrix(TactrixChannel),
    Emerald(EmeraldChannel),
    Generic(GenericChannel),
    Haltech(HaltechChannel),
    EcuMaster(EcuMasterChannel),
    Link(LinkChannel),
    Locomotive(LocomotiveChannel),
    MegaSquirt(MegaSquirtChannel),
    Mhd(MhdChannel),
    MotorsportElectronics(MotorsportElectronicsChannel),
    Msl(MslChannel),
    RaceChrono(RaceChronoChannel),
    RomRaider(RomRaiderChannel),
    Speeduino(SpeeduinoChannel),
    Torque(TorqueChannel),
    Woolich(WoolichChannel),
    /// A computed/virtual channel derived from a formula
    Computed(ComputedChannelInfo),
}

impl Serialize for Channel {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Channel::Aim(a) => a.serialize(serializer),
            Channel::BlueDriver(b) => b.serialize(serializer),
            Channel::DynamicEfi(d) => d.serialize(serializer),
            Channel::Tactrix(t) => t.serialize(serializer),
            Channel::Emerald(e) => e.serialize(serializer),
            Channel::Generic(g) => g.serialize(serializer),
            Channel::Haltech(h) => h.serialize(serializer),
            Channel::EcuMaster(e) => e.serialize(serializer),
            Channel::Link(l) => l.serialize(serializer),
            Channel::Locomotive(l) => l.serialize(serializer),
            Channel::MegaSquirt(m) => m.serialize(serializer),
            Channel::Mhd(m) => m.serialize(serializer),
            Channel::MotorsportElectronics(m) => m.serialize(serializer),
            Channel::Msl(m) => m.serialize(serializer),
            Channel::RaceChrono(r) => r.serialize(serializer),
            Channel::RomRaider(r) => r.serialize(serializer),
            Channel::Speeduino(s) => s.serialize(serializer),
            Channel::Torque(t) => t.serialize(serializer),
            Channel::Woolich(w) => w.serialize(serializer),
            Channel::Computed(c) => c.serialize(serializer),
        }
    }
}

impl Channel {
    pub fn name(&self) -> String {
        match self {
            Channel::Aim(a) => a.name.clone(),
            Channel::BlueDriver(b) => b.name.clone(),
            Channel::DynamicEfi(d) => d.name.clone(),
            Channel::Tactrix(t) => t.name.clone(),
            Channel::Emerald(e) => e.name.clone(),
            Channel::Generic(g) => g.name.clone(),
            Channel::Haltech(h) => h.name.clone(),
            Channel::EcuMaster(e) => e.name.clone(),
            Channel::Link(l) => l.name.clone(),
            Channel::Locomotive(l) => l.name.clone(),
            Channel::MegaSquirt(m) => m.name.clone(),
            Channel::Mhd(m) => m.name.clone(),
            Channel::MotorsportElectronics(m) => m.name.clone(),
            Channel::Msl(m) => m.name.clone(),
            Channel::RaceChrono(r) => r.name.clone(),
            Channel::RomRaider(r) => r.name.clone(),
            Channel::Speeduino(s) => s.name.clone(),
            Channel::Torque(t) => t.name.clone(),
            Channel::Woolich(w) => w.name.clone(),
            Channel::Computed(c) => c.name.clone(),
        }
    }

    #[allow(dead_code)]
    pub fn id(&self) -> String {
        match self {
            Channel::Aim(a) => a.name.clone(),
            Channel::BlueDriver(b) => b.name.clone(),
            Channel::DynamicEfi(d) => d.name.clone(),
            Channel::Tactrix(t) => t.name.clone(),
            Channel::Emerald(e) => e.channel_id.to_string(),
            Channel::Generic(g) => g.name.clone(),
            Channel::Haltech(h) => h.id.clone(),
            Channel::EcuMaster(e) => e.path.clone(),
            Channel::Link(l) => l.channel_id.to_string(),
            Channel::Locomotive(l) => l.name.clone(),
            Channel::MegaSquirt(m) => m.name.clone(),
            Channel::Mhd(m) => m.name.clone(),
            Channel::MotorsportElectronics(m) => m.name.clone(),
            Channel::Msl(m) => m.name.clone(),
            Channel::RaceChrono(r) => r.name.clone(),
            Channel::RomRaider(r) => r.name.clone(),
            Channel::Speeduino(s) => s.name.clone(),
            Channel::Torque(t) => t.name.clone(),
            Channel::Woolich(w) => w.name.clone(),
            Channel::Computed(c) => format!("computed_{}", c.name),
        }
    }

    pub fn type_name(&self) -> String {
        match self {
            Channel::Aim(_) => "AIM".to_string(),
            Channel::BlueDriver(_) => "BlueDriver".to_string(),
            Channel::DynamicEfi(_) => "DynamicEFI".to_string(),
            Channel::Tactrix(_) => "Tactrix".to_string(),
            Channel::Emerald(_) => "Emerald".to_string(),
            Channel::Generic(_) => "Generic".to_string(),
            Channel::Haltech(h) => h.r#type.as_ref().to_string(),
            Channel::EcuMaster(e) => e.path.clone(),
            Channel::Link(_) => "Link".to_string(),
            Channel::Locomotive(_) => "Locomotive".to_string(),
            Channel::MegaSquirt(_) => "MegaSquirt".to_string(),
            Channel::Mhd(_) => "MHD".to_string(),
            Channel::MotorsportElectronics(_) => "Motorsport Electronics".to_string(),
            Channel::Msl(_) => "MSL".to_string(),
            Channel::RaceChrono(_) => "RaceChrono".to_string(),
            Channel::RomRaider(_) => "RomRaider".to_string(),
            Channel::Speeduino(_) => "Speeduino/rusEFI".to_string(),
            Channel::Torque(_) => "Torque Pro".to_string(),
            Channel::Woolich(_) => "Woolich".to_string(),
            Channel::Computed(_) => "Computed".to_string(),
        }
    }

    /// Get minimum display value for the channel.
    /// Falls back to OpenECU Alliance spec metadata if parser doesn't provide min.
    pub fn display_min(&self) -> Option<f64> {
        // First check parser-specific min
        let parser_min = match self {
            Channel::Aim(_) => None,
            Channel::BlueDriver(_) => None,
            Channel::DynamicEfi(_) => None,
            Channel::Tactrix(_) => None,
            Channel::Emerald(_) => None,
            Channel::Generic(_) => None,
            Channel::Haltech(h) => h.display_min,
            Channel::EcuMaster(_) => None,
            Channel::Link(_) => None,
            Channel::Locomotive(_) => None,
            Channel::MegaSquirt(_) => None,
            Channel::Mhd(_) => None,
            Channel::MotorsportElectronics(_) => None,
            Channel::Msl(_) => None,
            Channel::RaceChrono(_) => None,
            Channel::RomRaider(_) => None,
            Channel::Speeduino(_) => None,
            Channel::Torque(_) => None,
            Channel::Woolich(_) => None,
            Channel::Computed(_) => None,
        };

        // Fall back to spec metadata if parser doesn't provide min
        parser_min.or_else(|| self.spec_metadata().and_then(|m| m.min))
    }

    /// Get maximum display value for the channel.
    /// Falls back to OpenECU Alliance spec metadata if parser doesn't provide max.
    pub fn display_max(&self) -> Option<f64> {
        // First check parser-specific max
        let parser_max = match self {
            Channel::Aim(_) => None,
            Channel::BlueDriver(_) => None,
            Channel::DynamicEfi(_) => None,
            Channel::Tactrix(_) => None,
            Channel::Emerald(_) => None,
            Channel::Generic(_) => None,
            Channel::Haltech(h) => h.display_max,
            Channel::EcuMaster(_) => None,
            Channel::Link(_) => None,
            Channel::Locomotive(_) => None,
            Channel::MegaSquirt(_) => None,
            Channel::Mhd(_) => None,
            Channel::MotorsportElectronics(_) => None,
            Channel::Msl(_) => None,
            Channel::RaceChrono(_) => None,
            Channel::RomRaider(_) => None,
            Channel::Speeduino(_) => None,
            Channel::Torque(_) => None,
            Channel::Woolich(_) => None,
            Channel::Computed(_) => None,
        };

        // Fall back to spec metadata if parser doesn't provide max
        parser_max.or_else(|| self.spec_metadata().and_then(|m| m.max))
    }

    /// Get display precision (decimal places) from spec metadata.
    pub fn precision(&self) -> Option<u32> {
        self.spec_metadata().and_then(|m| m.precision)
    }

    /// Get channel category from spec metadata.
    pub fn category(&self) -> Option<ChannelCategory> {
        self.spec_metadata().map(|m| m.category)
    }

    /// Get OpenECU Alliance spec metadata for this channel (if available).
    pub fn spec_metadata(&self) -> Option<ChannelMetadata> {
        get_channel_metadata(&self.name())
    }

    pub fn unit(&self) -> &str {
        match self {
            Channel::Aim(a) => a.unit(),
            Channel::BlueDriver(b) => &b.unit,
            Channel::DynamicEfi(d) => d.unit(),
            Channel::Tactrix(t) => t.unit(),
            Channel::Emerald(e) => e.unit(),
            Channel::Generic(g) => g.unit(),
            Channel::Haltech(h) => h.unit(),
            Channel::EcuMaster(e) => e.unit(),
            Channel::Link(l) => l.unit(),
            Channel::Locomotive(l) => l.unit(),
            Channel::MegaSquirt(m) => m.unit(),
            Channel::Mhd(m) => &m.unit,
            Channel::MotorsportElectronics(m) => m.unit(),
            Channel::Msl(m) => m.unit(),
            Channel::RaceChrono(r) => &r.unit,
            Channel::RomRaider(r) => r.unit(),
            Channel::Speeduino(s) => s.unit(),
            Channel::Torque(t) => &t.unit,
            Channel::Woolich(w) => w.unit(),
            Channel::Computed(c) => &c.unit,
        }
    }

    /// Check if this is a computed channel
    pub fn is_computed(&self) -> bool {
        matches!(self, Channel::Computed(_))
    }
}

/// Optimized value storage - all ECU log data is stored as f64
/// This uses 8 bytes per value instead of 16 bytes with the previous enum
#[derive(Clone, Copy, Debug, Default)]
pub struct Value(f64);

impl Value {
    /// Create a new Value from an f64
    /// Note: Named 'Float' to maintain API compatibility with previous enum variant
    #[inline]
    #[allow(non_snake_case)]
    pub fn Float(value: f64) -> Self {
        Self(value)
    }

    /// Convert value to f64 for charting
    #[inline]
    pub fn as_f64(&self) -> f64 {
        self.0
    }
}

impl Serialize for Value {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_f64(self.0)
    }
}

/// Column-major sample storage: one `Vec<f64>` per channel.
///
/// This is the only copy of a log's values. Readers borrow a whole channel
/// with [`ColumnStore::column`]; nothing transposes rows.
///
/// **Ragged rows.** [`ColumnStore::push_row`] writes `row[i]` to column `i` for
/// every `i` the row has, so a row shorter than the channel count leaves the
/// later columns one value short. That is the same result the old row store
/// gave through `Log::get_channel_data` (a `filter_map` over rows), so a
/// ragged log stays *misaligned*: `column(i).len()` can be less than
/// [`ColumnStore::len`] (and `times.len()`), and every consumer that pairs a
/// column with `times` must check the lengths (`channel_series`,
/// `tables::mapped_column`, the chart). Values past the channel count are
/// dropped; no channel could read them.
#[derive(Clone, Debug, Default)]
pub struct ColumnStore {
    columns: Vec<Vec<f64>>,
    /// Number of rows pushed (records), whatever their width.
    records: usize,
    /// Values dropped because a row was wider than the channel count. Always
    /// 0 for a correct parser; tests assert it, since the old row store kept
    /// such values and its per-row width checks caught them.
    dropped_values: usize,
    /// First record of each recording, in order, when the file holds several. Empty when the
    /// parser knows of only one.
    recordings: Vec<usize>,
    /// Stretches where the file says "no reading" and the parser repeated the last value.
    filled: Vec<Filled>,
}

/// Records `first..=last` of a channel hold a repeated value: the file had no reading there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filled {
    pub channel: usize,
    pub first: usize,
    pub last: usize,
}

/// Number of lines in `text` (newlines + 1): the capacity text parsers give
/// [`ColumnStore::with_capacity`]. An upper bound on the data rows.
pub fn line_count(text: &str) -> usize {
    text.bytes().filter(|&b| b == b'\n').count() + 1
}

impl ColumnStore {
    /// An empty store with `channels` columns.
    pub fn new(channels: usize) -> Self {
        Self::with_capacity(channels, 0)
    }

    /// An empty store with room for `records` values in every column. The
    /// reserve is `channels × records × 8` bytes and is committed on Windows,
    /// so `records` must be a close upper bound such as [`line_count`] or the
    /// bytes left over the smallest possible record, never a count the file
    /// states about itself or a bytes-per-row guess. Call
    /// [`ColumnStore::finish`] after the last row.
    pub fn with_capacity(channels: usize, records: usize) -> Self {
        Self {
            columns: (0..channels).map(|_| Vec::with_capacity(records)).collect(),
            ..Self::default()
        }
    }

    /// Build a store from row-major rows, freeing each row as it is copied.
    /// For tests and small fixtures only: the allocated peak is the rows plus
    /// the columns, and freed rows return to the allocator, not the OS. No
    /// parser uses it; a parser calls [`ColumnStore::push_row`] per record.
    pub fn from_rows(channels: usize, rows: Vec<Vec<Value>>) -> Self {
        let mut store = Self::with_capacity(channels, rows.len());
        for row in rows {
            store.push_value_row(&row);
        }
        store.finish();
        store
    }

    /// Build a store from whole columns. `records` is the record count; a
    /// column shorter than it is ragged (see the type docs), a longer one is
    /// cut to it.
    pub fn from_columns(records: usize, columns: Vec<Vec<f64>>) -> Self {
        let mut store = Self {
            columns: Vec::with_capacity(columns.len()),
            records,
            ..Self::default()
        };
        for column in columns {
            store.push_column(column);
        }
        store
    }

    /// Append a whole channel (synthetic logs, analysis output). Cut to the
    /// record count if longer.
    pub fn push_column(&mut self, mut column: Vec<f64>) {
        column.truncate(self.records);
        self.columns.push(column);
    }

    /// Append one record.
    #[inline]
    pub fn push_row(&mut self, row: &[f64]) {
        for (column, &v) in self.columns.iter_mut().zip(row) {
            column.push(v);
        }
        self.dropped_values += row.len().saturating_sub(self.columns.len());
        self.records += 1;
    }

    /// Append one record of [`Value`]s.
    #[inline]
    pub fn push_value_row(&mut self, row: &[Value]) {
        for (column, v) in self.columns.iter_mut().zip(row) {
            column.push(v.as_f64());
        }
        self.dropped_values += row.len().saturating_sub(self.columns.len());
        self.records += 1;
    }

    /// The owned column, for tests that build ragged logs by hand.
    #[cfg(test)]
    pub(crate) fn column_vec_mut(&mut self, channel: usize) -> Option<&mut Vec<f64>> {
        self.columns.get_mut(channel)
    }

    /// The next record is the first of a new recording.
    pub fn start_recording(&mut self) {
        if self.recordings.last() != Some(&self.records) {
            self.recordings.push(self.records);
        }
    }

    /// The recordings of the log as record ranges: the whole log when the parser marked none.
    /// Nothing may be compared across their ends.
    pub fn recordings(&self) -> Vec<std::ops::Range<usize>> {
        let mut starts: Vec<usize> = self.recordings.clone();
        starts.retain(|s| *s < self.records);
        if starts.first() != Some(&0) && self.records > 0 {
            starts.insert(0, 0);
        }
        let ends = starts.iter().skip(1).copied().chain([self.records]);
        starts.iter().zip(ends).map(|(a, b)| *a..b).collect()
    }

    pub fn add_filled(&mut self, filled: Filled) {
        self.filled.push(filled);
    }

    pub fn filled(&self) -> &[Filled] {
        &self.filled
    }

    /// Release spare capacity once the last row is pushed.
    pub fn finish(&mut self) {
        for column in &mut self.columns {
            column.shrink_to_fit();
        }
    }

    /// Number of records (rows pushed).
    #[inline]
    pub fn len(&self) -> usize {
        self.records
    }

    /// True when no record has been pushed.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.records == 0
    }

    /// Values dropped because a row was wider than the channel count (see
    /// the field docs). Parser tests assert this is 0.
    #[inline]
    pub fn dropped_values(&self) -> usize {
        self.dropped_values
    }

    /// Number of columns.
    #[inline]
    pub fn channel_count(&self) -> usize {
        self.columns.len()
    }

    /// Borrow one channel's values. Shorter than [`ColumnStore::len`] only
    /// for a ragged log (see the type docs).
    #[inline]
    pub fn column(&self, channel: usize) -> Option<&[f64]> {
        self.columns.get(channel).map(Vec::as_slice)
    }

    /// Mutably borrow one channel's values (synthetic logs, tests).
    #[inline]
    pub fn column_mut(&mut self, channel: usize) -> Option<&mut [f64]> {
        self.columns.get_mut(channel).map(Vec::as_mut_slice)
    }

    /// The value of `channel` at `record`, or `None` past the column's end.
    /// For a ragged log this is position `record` in the column, not the
    /// value that sat in row `record` of the file.
    #[inline]
    pub fn value(&self, record: usize, channel: usize) -> Option<f64> {
        self.columns.get(channel)?.get(record).copied()
    }

    /// Bytes of sample data held, by length (not capacity).
    pub fn data_bytes(&self) -> usize {
        self.columns
            .iter()
            .map(|c| c.len() * std::mem::size_of::<f64>())
            .sum()
    }
}

/// Rows to columns, as wide as the widest row. For tests and fixtures only
/// (see [`ColumnStore::from_rows`]).
impl From<Vec<Vec<Value>>> for ColumnStore {
    fn from(rows: Vec<Vec<Value>>) -> Self {
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        Self::from_rows(width, rows)
    }
}

/// Parsed log file structure
#[derive(Clone, Debug, Default)]
pub struct Log {
    #[allow(dead_code)]
    pub meta: Meta,
    pub channels: Vec<Channel>,
    /// Time values stored directly as f64 (seconds) for efficiency
    pub times: Vec<f64>,
    /// Sample values, one column per entry of `channels`.
    pub columns: ColumnStore,
}

impl Log {
    /// Borrow a channel's values without copying.
    #[inline]
    pub fn channel(&self, channel_index: usize) -> Option<&[f64]> {
        self.columns.column(channel_index)
    }

    /// Number of records in the log.
    #[inline]
    pub fn record_count(&self) -> usize {
        self.columns.len()
    }

    /// One value, or `None` past the column's end (see [`ColumnStore::value`]).
    #[inline]
    pub fn value(&self, record: usize, channel_index: usize) -> Option<f64> {
        self.columns.value(record, channel_index)
    }

    /// Owned copy of a channel's values. Prefer [`Log::channel`], which
    /// borrows. Empty for an unknown channel.
    pub fn get_channel_data(&self, channel_index: usize) -> Vec<f64> {
        self.channel(channel_index)
            .map(<[f64]>::to_vec)
            .unwrap_or_default()
    }

    /// Get time values as f64 slice (seconds) - no parsing needed, stored directly
    pub fn get_times_as_f64(&self) -> &[f64] {
        &self.times
    }

    /// Find channel index by name
    #[allow(dead_code)]
    pub fn find_channel_index(&self, name: &str) -> Option<usize> {
        self.channels.iter().position(|c| c.name() == name)
    }
}

/// Trait for log file parsers
pub trait Parseable {
    fn parse(&self, data: &str) -> Result<Log, Box<dyn Error>>;
}

/// Supported ECU types
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[allow(dead_code)]
pub enum EcuType {
    #[default]
    Haltech,
    Aim,
    BlueDriver,
    DynamicEfi,
    Tactrix,
    Emerald,
    EcuMaster,
    /// A delimited text log no named parser claimed (generic fallback)
    Generic,
    MegaSquirt,
    Mhd,
    MotorsportElectronics,
    Msl,
    RaceChrono,
    Aem,
    MaxxEcu,
    MotEc,
    Link,
    Locomotive,
    RomRaider,
    Speeduino,
    TorquePro,
    Woolich,
    Unknown,
}

impl EcuType {
    pub fn name(&self) -> &'static str {
        match self {
            EcuType::Haltech => "Haltech",
            EcuType::Aim => "AIM",
            EcuType::BlueDriver => "BlueDriver",
            EcuType::DynamicEfi => "DynamicEFI",
            EcuType::Tactrix => "Tactrix OpenPort",
            EcuType::Emerald => "Emerald",
            EcuType::Generic => "Generic CSV",
            EcuType::EcuMaster => "ECUMaster",
            EcuType::MegaSquirt => "MegaSquirt",
            EcuType::Mhd => "MHD",
            EcuType::MotorsportElectronics => "Motorsport Electronics",
            EcuType::Msl => "TunerStudio MSL",
            EcuType::RaceChrono => "RaceChrono",
            EcuType::Aem => "AEM",
            EcuType::MaxxEcu => "MaxxECU",
            EcuType::MotEc => "MoTeC",
            EcuType::Link => "Link",
            EcuType::Locomotive => "Locomotive",
            EcuType::RomRaider => "RomRaider",
            EcuType::Speeduino => "Speeduino/rusEFI",
            EcuType::TorquePro => "Torque Pro",
            EcuType::Woolich => "Woolich",
            EcuType::Unknown => "Unknown",
        }
    }

    /// The short source code shown in file tabs (`ecu` badge), at most three letters.
    pub fn short_code(&self) -> &'static str {
        match self {
            EcuType::Haltech => "HAL",
            EcuType::Aim => "AIM",
            EcuType::BlueDriver => "BLU",
            EcuType::DynamicEfi => "DEF",
            EcuType::Tactrix => "TAC",
            EcuType::Emerald => "EMR",
            EcuType::Generic => "CSV",
            EcuType::EcuMaster => "EMU",
            EcuType::MegaSquirt => "MS",
            EcuType::Mhd => "MHD",
            EcuType::MotorsportElectronics => "ME",
            EcuType::Msl => "MSL",
            EcuType::RaceChrono => "RCH",
            EcuType::Aem => "AEM",
            EcuType::MaxxEcu => "MAX",
            EcuType::MotEc => "MTC",
            EcuType::Link => "LNK",
            EcuType::Locomotive => "LOC",
            EcuType::RomRaider => "ROM",
            // Speeduino and rusEFI share the MLG format and this variant: name the format.
            EcuType::Speeduino => "MLG",
            EcuType::TorquePro => "TRQ",
            EcuType::Woolich => "WRT",
            EcuType::Unknown => "LOG",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(r: &[&[f64]]) -> Vec<Vec<Value>> {
        r.iter()
            .map(|row| row.iter().map(|&v| Value::Float(v)).collect())
            .collect()
    }

    #[test]
    fn column_store_transposes_rows() {
        let store = ColumnStore::from_rows(2, rows(&[&[1.0, 10.0], &[2.0, 20.0], &[3.0, 30.0]]));
        assert_eq!(store.len(), 3);
        assert_eq!(store.channel_count(), 2);
        assert_eq!(store.column(0), Some(&[1.0, 2.0, 3.0][..]));
        assert_eq!(store.column(1), Some(&[10.0, 20.0, 30.0][..]));
        assert_eq!(store.value(2, 1), Some(30.0));
        assert_eq!(store.value(3, 0), None);
        assert_eq!(store.column(2), None);
        assert_eq!(store.data_bytes(), 6 * 8);
    }

    #[test]
    fn column_store_keeps_the_ragged_row_behaviour() {
        // Row 1 lacks channel 1, as the old row store's filter_map dropped it.
        let store = ColumnStore::from_rows(2, rows(&[&[1.0, 10.0], &[2.0], &[3.0, 30.0, 99.0]]));
        assert_eq!(store.len(), 3);
        assert_eq!(store.column(0), Some(&[1.0, 2.0, 3.0][..]));
        // One short, and misaligned from record 1 on.
        assert_eq!(store.column(1), Some(&[10.0, 30.0][..]));
        // The extra value past the channel count is dropped, and counted.
        assert_eq!(store.channel_count(), 2);
        assert_eq!(store.dropped_values(), 1);
    }

    #[test]
    fn column_store_empty_and_whole_columns() {
        let empty = ColumnStore::new(3);
        assert!(empty.is_empty());
        assert_eq!(empty.column(0), Some(&[][..]));

        let mut store = ColumnStore::from_columns(2, vec![vec![1.0, 2.0, 3.0]]);
        store.push_column(vec![5.0]);
        assert_eq!(store.len(), 2);
        assert_eq!(
            store.column(0),
            Some(&[1.0, 2.0][..]),
            "cut to the record count"
        );
        assert_eq!(
            store.column(1),
            Some(&[5.0][..]),
            "short column stays ragged"
        );
        store.column_mut(1).unwrap()[0] = 6.0;
        assert_eq!(store.value(0, 1), Some(6.0));
    }

    #[test]
    fn column_store_from_rows_is_as_wide_as_the_widest_row() {
        let store: ColumnStore = rows(&[&[1.0], &[2.0, 3.0]]).into();
        assert_eq!(store.channel_count(), 2);
        assert_eq!(store.column(1), Some(&[3.0][..]));
    }

    #[test]
    fn log_accessors_read_columns() {
        let log = Log {
            times: vec![0.0, 0.1],
            columns: rows(&[&[1.0, 10.0], &[2.0, 20.0]]).into(),
            ..Default::default()
        };
        assert_eq!(log.record_count(), 2);
        assert_eq!(log.channel(1), Some(&[10.0, 20.0][..]));
        assert_eq!(log.value(1, 0), Some(2.0));
        assert_eq!(log.get_channel_data(0), vec![1.0, 2.0]);
        assert!(log.get_channel_data(5).is_empty());
    }

    // ============================================
    // Value Tests
    // ============================================

    #[test]
    fn test_value_creation() {
        let val = Value::Float(42.5);
        assert_eq!(val.as_f64(), 42.5);
    }

    #[test]
    fn test_value_zero() {
        let val = Value::Float(0.0);
        assert_eq!(val.as_f64(), 0.0);
    }

    #[test]
    fn test_value_negative() {
        let val = Value::Float(-273.15);
        assert_eq!(val.as_f64(), -273.15);
    }

    #[test]
    fn test_value_large() {
        let val = Value::Float(1_000_000.0);
        assert_eq!(val.as_f64(), 1_000_000.0);
    }

    #[test]
    fn test_value_small() {
        let val = Value::Float(0.000001);
        assert!((val.as_f64() - 0.000001).abs() < 1e-10);
    }

    #[test]
    fn test_value_default() {
        let val = Value::default();
        assert_eq!(val.as_f64(), 0.0);
    }

    #[test]
    fn test_value_copy() {
        let val1 = Value::Float(100.0);
        let val2 = val1; // Copy
        assert_eq!(val1.as_f64(), val2.as_f64());
    }

    #[test]
    fn test_value_clone() {
        let val1 = Value::Float(100.0);
        #[allow(clippy::clone_on_copy)]
        let val2 = val1.clone(); // Testing Clone trait specifically
        assert_eq!(val1.as_f64(), val2.as_f64());
    }

    // ============================================
    // Log Tests
    // ============================================

    #[test]
    fn test_log_default() {
        let log = Log::default();
        assert!(log.channels.is_empty());
        assert!(log.times.is_empty());
        assert!(log.record_count() == 0);
    }

    #[test]
    fn test_log_get_channel_data() {
        let log = Log {
            meta: Meta::Empty,
            channels: vec![],
            times: vec![0.0, 1.0, 2.0],
            columns: ColumnStore::from(vec![
                vec![Value::Float(100.0), Value::Float(200.0)],
                vec![Value::Float(110.0), Value::Float(210.0)],
                vec![Value::Float(120.0), Value::Float(220.0)],
            ]),
        };

        let channel0 = log.get_channel_data(0);
        assert_eq!(channel0, vec![100.0, 110.0, 120.0]);

        let channel1 = log.get_channel_data(1);
        assert_eq!(channel1, vec![200.0, 210.0, 220.0]);
    }

    #[test]
    fn test_log_get_channel_data_out_of_bounds() {
        let log = Log {
            meta: Meta::Empty,
            channels: vec![],
            times: vec![0.0, 1.0],
            columns: ColumnStore::from(vec![vec![Value::Float(100.0)], vec![Value::Float(110.0)]]),
        };

        // Out of bounds should return empty
        let channel_oob = log.get_channel_data(5);
        assert!(channel_oob.is_empty());
    }

    #[test]
    fn test_log_get_times_as_f64() {
        let log = Log {
            meta: Meta::Empty,
            channels: vec![],
            times: vec![0.0, 0.5, 1.0, 1.5, 2.0],
            columns: ColumnStore::from(vec![]),
        };

        let times = log.get_times_as_f64();
        assert_eq!(times.len(), 5);
        assert_eq!(times[0], 0.0);
        assert_eq!(times[2], 1.0);
        assert_eq!(times[4], 2.0);
    }

    #[test]
    fn test_log_find_channel_index() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        let log = Log {
            meta: Meta::Empty,
            channels: vec![
                Channel::Haltech(HaltechChannel {
                    name: "RPM".to_string(),
                    id: "1".to_string(),
                    r#type: ChannelType::EngineSpeed,
                    display_min: None,
                    display_max: None,
                }),
                Channel::Haltech(HaltechChannel {
                    name: "Manifold Pressure".to_string(),
                    id: "2".to_string(),
                    r#type: ChannelType::Pressure,
                    display_min: None,
                    display_max: None,
                }),
                Channel::Haltech(HaltechChannel {
                    name: "Coolant Temp".to_string(),
                    id: "3".to_string(),
                    r#type: ChannelType::Temperature,
                    display_min: None,
                    display_max: None,
                }),
            ],
            times: vec![],
            columns: ColumnStore::default(),
        };

        assert_eq!(log.find_channel_index("RPM"), Some(0));
        assert_eq!(log.find_channel_index("Manifold Pressure"), Some(1));
        assert_eq!(log.find_channel_index("Coolant Temp"), Some(2));
        assert_eq!(log.find_channel_index("Not Found"), None);
    }

    // ============================================
    // Channel Tests
    // ============================================

    #[test]
    fn test_channel_name_haltech() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        let channel = Channel::Haltech(HaltechChannel {
            name: "Engine RPM".to_string(),
            id: "123".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        assert_eq!(channel.name(), "Engine RPM");
    }

    #[test]
    fn test_channel_id_haltech() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        let channel = Channel::Haltech(HaltechChannel {
            name: "Engine RPM".to_string(),
            id: "123".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        assert_eq!(channel.id(), "123");
    }

    #[test]
    fn test_channel_type_name_haltech() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        let channel = Channel::Haltech(HaltechChannel {
            name: "Engine RPM".to_string(),
            id: "123".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        assert_eq!(channel.type_name(), "EngineSpeed");
    }

    #[test]
    fn test_channel_display_min_max_haltech() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        // Channel with explicit parser-provided bounds uses those
        let channel_with_bounds = Channel::Haltech(HaltechChannel {
            name: "RPM".to_string(),
            id: "1".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: Some(0.0),
            display_max: Some(10000.0),
        });

        assert_eq!(channel_with_bounds.display_min(), Some(0.0));
        assert_eq!(channel_with_bounds.display_max(), Some(10000.0));

        // Channel without parser-provided bounds falls back to spec metadata
        // "RPM" matches spec source_names, so it gets spec-defined min/max
        let channel_with_spec_bounds = Channel::Haltech(HaltechChannel {
            name: "RPM".to_string(),
            id: "1".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        // Spec provides min/max for RPM
        assert!(channel_with_spec_bounds.display_min().is_some());
        assert!(channel_with_spec_bounds.display_max().is_some());

        // Channel with name not in specs has no fallback
        let channel_no_spec = Channel::Haltech(HaltechChannel {
            name: "Custom Proprietary Sensor XYZ".to_string(),
            id: "999".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        assert_eq!(channel_no_spec.display_min(), None);
        assert_eq!(channel_no_spec.display_max(), None);
    }

    #[test]
    fn test_channel_unit_haltech() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        let rpm_channel = Channel::Haltech(HaltechChannel {
            name: "RPM".to_string(),
            id: "1".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });
        assert_eq!(rpm_channel.unit(), "RPM");

        let temp_channel = Channel::Haltech(HaltechChannel {
            name: "Coolant".to_string(),
            id: "2".to_string(),
            r#type: ChannelType::Temperature,
            display_min: None,
            display_max: None,
        });
        assert_eq!(temp_channel.unit(), "K");

        let pressure_channel = Channel::Haltech(HaltechChannel {
            name: "MAP".to_string(),
            id: "3".to_string(),
            r#type: ChannelType::Pressure,
            display_min: None,
            display_max: None,
        });
        assert_eq!(pressure_channel.unit(), "kPa");
    }

    // ============================================
    // EcuType Tests
    // ============================================

    #[test]
    fn test_ecu_type_names() {
        assert_eq!(EcuType::Haltech.name(), "Haltech");
        assert_eq!(EcuType::EcuMaster.name(), "ECUMaster");
        assert_eq!(EcuType::MegaSquirt.name(), "MegaSquirt");
        assert_eq!(EcuType::Aem.name(), "AEM");
        assert_eq!(EcuType::MaxxEcu.name(), "MaxxECU");
        assert_eq!(EcuType::MotEc.name(), "MoTeC");
        assert_eq!(EcuType::Link.name(), "Link");
        assert_eq!(EcuType::RomRaider.name(), "RomRaider");
        assert_eq!(EcuType::Speeduino.name(), "Speeduino/rusEFI");
        assert_eq!(EcuType::Woolich.name(), "Woolich");
        assert_eq!(EcuType::Unknown.name(), "Unknown");
    }

    #[test]
    fn test_ecu_type_default() {
        let default = EcuType::default();
        assert_eq!(default, EcuType::Haltech);
    }

    #[test]
    fn test_ecu_type_equality() {
        assert_eq!(EcuType::Haltech, EcuType::Haltech);
        assert_ne!(EcuType::Haltech, EcuType::EcuMaster);
    }

    #[test]
    fn test_ecu_type_copy() {
        let ecu1 = EcuType::Speeduino;
        let ecu2 = ecu1; // Copy
        assert_eq!(ecu1, ecu2);
    }

    // ============================================
    // Meta Tests
    // ============================================

    #[test]
    fn test_meta_default() {
        let meta = Meta::default();
        assert!(matches!(meta, Meta::Empty));
    }

    #[test]
    fn test_meta_clone() {
        let meta = Meta::Empty;
        let meta_clone = meta.clone();
        assert!(matches!(meta_clone, Meta::Empty));
    }

    // ============================================
    // Spec Metadata Tests
    // ============================================

    #[test]
    fn test_channel_spec_metadata_lookup() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        // Create a channel with a name that matches a spec source_name
        let channel = Channel::Haltech(HaltechChannel {
            name: "Engine RPM".to_string(),
            id: "1".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        // Should find spec metadata for "Engine RPM"
        let metadata = channel.spec_metadata();
        assert!(
            metadata.is_some(),
            "Should find spec metadata for Engine RPM"
        );
        let meta = metadata.unwrap();
        assert_eq!(meta.canonical_id, "rpm");
        assert_eq!(meta.unit, "rpm");
    }

    #[test]
    fn test_channel_display_min_fallback_to_spec() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        // Channel without parser-provided min should fall back to spec
        let channel = Channel::Haltech(HaltechChannel {
            name: "Engine RPM".to_string(),
            id: "1".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        // Spec defines min: 0 for rpm
        let min = channel.display_min();
        assert!(min.is_some(), "Should get min from spec metadata");
        assert_eq!(min.unwrap(), 0.0);
    }

    #[test]
    fn test_channel_display_max_fallback_to_spec() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        // Channel without parser-provided max should fall back to spec
        let channel = Channel::Haltech(HaltechChannel {
            name: "Engine RPM".to_string(),
            id: "1".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        // Spec defines max for rpm (varies by adapter, but should be > 0)
        let max = channel.display_max();
        assert!(max.is_some(), "Should get max from spec metadata");
        assert!(max.unwrap() > 0.0, "Max should be positive");
    }

    #[test]
    fn test_channel_parser_min_overrides_spec() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        // Channel with parser-provided min should use that over spec
        let channel = Channel::Haltech(HaltechChannel {
            name: "Engine RPM".to_string(),
            id: "1".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: Some(500.0), // Parser provides custom min
            display_max: None,
        });

        let min = channel.display_min();
        assert!(min.is_some());
        assert_eq!(min.unwrap(), 500.0, "Parser min should override spec min");
    }

    #[test]
    fn test_channel_precision_from_spec() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        let channel = Channel::Haltech(HaltechChannel {
            name: "Engine RPM".to_string(),
            id: "1".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        // RPM typically has precision of 0 (no decimal places)
        let precision = channel.precision();
        assert!(precision.is_some(), "Should get precision from spec");
        assert_eq!(precision.unwrap(), 0, "RPM should have 0 decimal places");
    }

    #[test]
    fn test_channel_category_from_spec() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        let channel = Channel::Haltech(HaltechChannel {
            name: "Engine RPM".to_string(),
            id: "1".to_string(),
            r#type: ChannelType::EngineSpeed,
            display_min: None,
            display_max: None,
        });

        let category = channel.category();
        assert!(category.is_some(), "Should get category from spec");
        assert_eq!(category.unwrap(), ChannelCategory::Engine);
    }

    #[test]
    fn test_channel_no_spec_metadata_for_unknown() {
        use super::super::haltech::{ChannelType, HaltechChannel};

        // Channel with unknown name should not have spec metadata
        let channel = Channel::Haltech(HaltechChannel {
            name: "My Custom Unknown Channel XYZ123".to_string(),
            id: "999".to_string(),
            r#type: ChannelType::Decibel, // Use any type, name won't match spec
            display_min: None,
            display_max: None,
        });

        assert!(channel.spec_metadata().is_none());
        assert!(channel.display_min().is_none());
        assert!(channel.display_max().is_none());
        assert!(channel.precision().is_none());
        assert!(channel.category().is_none());
    }
}

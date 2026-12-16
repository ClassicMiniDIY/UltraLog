//! Speeduino/rusEFI MegaLogViewer (.mlg) binary format parser
//!
//! Speeduino and rusEFI both use the MegaLogViewer binary format for data logging.
//! Format structure based on mlg-converter reference:
//! - Header: "MLVLG" (6 bytes including version byte)
//! - Format version (int16) and metadata
//! - Field definitions (55 bytes for v1, 89 bytes for v2)
//! - Binary data records (block type + timestamp + field values)

use serde::Serialize;
use std::error::Error;

use super::types::{ColumnStore, Log, Parseable, Value};

/// MLG field data types (from mlg-converter)
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
enum FieldType {
    U08 = 0,
    S08 = 1,
    U16 = 2,
    S16 = 3,
    U32 = 4,
    S32 = 5,
    S64 = 6,
    F32 = 7,
    U08Bitfield = 10,
    U16Bitfield = 11,
    U32Bitfield = 12,
}

impl FieldType {
    fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::U08),
            1 => Some(Self::S08),
            2 => Some(Self::U16),
            3 => Some(Self::S16),
            4 => Some(Self::U32),
            5 => Some(Self::S32),
            6 => Some(Self::S64),
            7 => Some(Self::F32),
            // The MLG specification writes bitfield type IDs in hexadecimal
            // (0x10..=0x12). Accept the old decimal interpretation as well so
            // logs produced by earlier tools remain readable.
            10 | 0x10 => Some(Self::U08Bitfield),
            11 | 0x11 => Some(Self::U16Bitfield),
            12 | 0x12 => Some(Self::U32Bitfield),
            _ => None,
        }
    }

    fn byte_size(&self) -> usize {
        match self {
            Self::U08 | Self::S08 | Self::U08Bitfield => 1,
            Self::U16 | Self::S16 | Self::U16Bitfield => 2,
            Self::U32 | Self::S32 | Self::F32 | Self::U32Bitfield => 4,
            Self::S64 => 8,
        }
    }
}

/// Speeduino field metadata
#[derive(Clone, Debug, Serialize)]
pub struct SpeeduinoChannel {
    pub name: String,
    pub unit: String,
    pub scale: f32,
    pub transform: f32,
    pub field_type: u8,
}

impl SpeeduinoChannel {
    pub fn unit(&self) -> &str {
        &self.unit
    }
}

/// Speeduino log metadata
#[derive(Clone, Debug, Serialize, Default)]
pub struct SpeeduinoMeta {
    pub version: String,
    pub capture_date: String,
    /// The tune TunerStudio wrote into the info block: the one the ECU ran (tune design T1).
    #[serde(skip)]
    pub tune: Option<std::sync::Arc<crate::tune::Tune>>,
}

/// Speeduino parser for MegaLogViewer binary format
pub struct Speeduino;

impl Speeduino {
    /// Detect if data is Speeduino MegaLogViewer format
    pub fn detect(data: &[u8]) -> bool {
        data.len() >= 5 && &data[0..5] == b"MLVLG"
    }

    /// Parse MegaLogViewer binary format (based on mlg-converter reference)
    pub fn parse_binary(data: &[u8]) -> Result<Log, Box<dyn Error>> {
        let mut offset = 0;

        // Read file format (6 bytes: "MLVLG" + 1 extra byte)
        if data.len() < 6 || &data[0..5] != b"MLVLG" {
            return Err("Invalid MLG file header".into());
        }
        // Header requires at least 22 bytes (v1): 6 (magic) + 2 (version) + 4 (timestamp)
        // + 2 (info_data_start) + 4 (data_begin) + 2 (record_length) + 2 (num_fields)
        if data.len() < 22 {
            return Err("MLG file header truncated".into());
        }
        offset += 6;

        // Read format version (int16, big-endian like DataView default)
        let format_version = i16::from_be_bytes([data[offset], data[offset + 1]]);
        offset += 2;

        let is_v2 = format_version == 2;
        let field_length = if is_v2 { 89 } else { 55 };

        // v2 headers are 2 bytes longer (info_data_start is int32, not int16)
        if is_v2 && data.len() < 24 {
            return Err("MLG v2 file header truncated".into());
        }

        tracing::debug!(
            "MLG format version: {}, field_length: {}",
            format_version,
            field_length
        );

        // Read timestamp (int32, big-endian)
        offset += 4;

        // Read info_data_start (int16 for v1, int32 for v2, big-endian)
        let info_data_start = if is_v2 {
            u32::from_be_bytes([
                data[offset],
                data[offset + 1],
                data[offset + 2],
                data[offset + 3],
            ]) as usize
        } else {
            u16::from_be_bytes([data[offset], data[offset + 1]]) as usize
        };
        offset += if is_v2 { 4 } else { 2 };

        // Read data_begin_index (int32, big-endian)
        let data_begin_index = u32::from_be_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]) as usize;
        offset += 4;

        // Read record_length (int16, big-endian)
        offset += 2;

        // Read num_logger_fields (int16, big-endian)
        let num_fields = u16::from_be_bytes([data[offset], data[offset + 1]]) as usize;
        offset += 2;

        tracing::debug!(
            "DEBUG: num_fields: {}, data_begin_index: {}",
            num_fields,
            data_begin_index
        );

        // Validate bounds before parsing
        if data_begin_index > data.len() {
            return Err(format!(
                "data_begin_index {} exceeds file size {}",
                data_begin_index,
                data.len()
            )
            .into());
        }
        // rusEFI logs can legitimately contain more than 1000 fields. Bound
        // the count by the available descriptor table, not an arbitrary cap.
        // The u16 field count and fixed descriptor size keep this arithmetic
        // within usize on supported 32-bit and 64-bit targets.
        let fields_end = offset + num_fields * field_length;
        if fields_end > data_begin_index {
            return Err(format!(
                "Field definitions end at {} beyond data_begin_index {} ({} fields)",
                fields_end, data_begin_index, num_fields
            )
            .into());
        }

        // Parse field definitions
        let mut channels = Vec::new();
        for i in 0..num_fields {
            if offset + field_length > data.len() {
                return Err(format!(
                    "Not enough data for field {} at offset {} (need {}, have {})",
                    i,
                    offset,
                    field_length,
                    data.len() - offset
                )
                .into());
            }
            // Read type (1 byte)
            let field_type = data[offset];
            offset += 1;

            // Read name (34 bytes)
            let name_bytes = &data[offset..offset + 34];
            let name = String::from_utf8_lossy(name_bytes)
                .trim_end_matches('\0')
                .trim()
                .to_string();
            offset += 34;

            // Read units (10 bytes)
            let units_bytes = &data[offset..offset + 10];
            let unit = String::from_utf8_lossy(units_bytes)
                .trim_end_matches('\0')
                .trim()
                .to_string();
            offset += 10;

            // Read display_style (1 byte)
            offset += 1;

            let (scale, transform) = if field_type < 10 {
                // Scalar field
                let scale = f32::from_be_bytes([
                    data[offset],
                    data[offset + 1],
                    data[offset + 2],
                    data[offset + 3],
                ]);
                offset += 4;

                let transform = f32::from_be_bytes([
                    data[offset],
                    data[offset + 1],
                    data[offset + 2],
                    data[offset + 3],
                ]);
                offset += 4;

                // Skip digits (1 byte)
                offset += 1;

                // Skip category if v2 (34 bytes)
                if is_v2 {
                    offset += 34;
                }

                (scale, transform)
            } else {
                // Bitfield - skip remaining bytes
                offset += field_length - 46; // Already read 46 bytes
                (1.0, 0.0)
            };

            channels.push(SpeeduinoChannel {
                name,
                unit,
                scale,
                transform,
                field_type,
            });
        }

        tracing::debug!("DEBUG: Parsed {} channels", channels.len());
        for (idx, ch) in channels.iter().enumerate() {
            tracing::debug!(
                "  [{}] {} ({}) type={} scale={} transform={}",
                idx,
                ch.name,
                ch.unit,
                ch.field_type,
                ch.scale,
                ch.transform
            );
        }

        // Extract metadata from info section
        let mut meta = SpeeduinoMeta::default();
        if info_data_start < data_begin_index && data_begin_index < data.len() {
            let info_bytes = &data[info_data_start..data_begin_index];
            meta.tune = crate::tune::Tune::from_mlg_info(info_bytes).map(std::sync::Arc::new);
            let info_str = String::from_utf8_lossy(info_bytes);

            if let Some(version_start) = info_str.find("speeduino")
                && let Some(version_end) = info_str[version_start..].find('"')
            {
                meta.version = info_str[version_start..version_start + version_end].to_string();
            }
            if let Some(date_start) = info_str.find("Capture Date:")
                && let Some(date_end) = info_str[date_start..].find('"')
            {
                meta.capture_date = info_str[date_start..date_start + date_end].to_string();
            }
        }

        // Parse data blocks
        offset = data_begin_index;
        // A data record is 4 header bytes (block type, counter, u16 timestamp),
        // the fields and a CRC byte, so remaining bytes / record size is an
        // upper bound on the records (marker blocks only make it smaller).
        // `required_bytes` is the exact size the record loop reads.
        let mut required_bytes = 0;
        for channel in &channels {
            if let Some(field_type) = FieldType::from_u8(channel.field_type) {
                required_bytes += field_type.byte_size();
            }
        }
        required_bytes += 1; // Add CRC byte
        // The capacity counts every field as at least one byte: an unknown field
        // type adds nothing to `required_bytes` (the loop rejects it at the first
        // data record), and would otherwise let a corrupt header reserve
        // gigabytes. So the reserve never exceeds 8 bytes a byte of data.
        let min_record_bytes = 4 + required_bytes.max(channels.len() + 1);
        let remaining_data = data.len().saturating_sub(data_begin_index);
        let estimated_records = remaining_data / min_record_bytes;
        let channel_count = channels.len();
        let mut times: Vec<f64> = Vec::with_capacity(estimated_records);
        let mut store = ColumnStore::with_capacity(channel_count, estimated_records);
        let mut row: Vec<f64> = Vec::with_capacity(channel_count);

        // Track u16 timestamp wraparound. Per the EFI Analytics MLG Binary
        // Log Format spec, each tick is 10 µs, so the u16 wraps every
        // 65536 × 10 µs = 0.65536 s of wall-clock time.
        const MLG_TICK_SECONDS: f64 = 1e-5;
        const MLG_WRAP_TICKS: f64 = 65_536.0;
        let mut prev_raw_timestamp: u16 = 0;
        let mut wrap_count: u64 = 0;
        // A drop > 30000 raw ticks (= 0.3 s) is far above the per-record
        // increment at any realistic ECU sample rate (20–1000 Hz), so it
        // reliably distinguishes a real u16 wraparound from sample jitter.
        const WRAP_THRESHOLD: u16 = 30000;

        while offset + 4 <= data.len() {
            // Read block type (1 byte)
            let block_type = data[offset];
            offset += 1;

            // Skip counter (1 byte)
            offset += 1;

            // Read timestamp (uint16, big-endian)
            if offset + 2 > data.len() {
                break;
            }
            let raw_timestamp = u16::from_be_bytes([data[offset], data[offset + 1]]);
            offset += 2;

            // Detect wraparound: if current timestamp is much smaller than previous, it wrapped
            if raw_timestamp < prev_raw_timestamp
                && (prev_raw_timestamp - raw_timestamp) > WRAP_THRESHOLD
            {
                wrap_count += 1;
            }
            prev_raw_timestamp = raw_timestamp;

            // Calculate actual timestamp with wraparound compensation
            let timestamp =
                (raw_timestamp as f64 + wrap_count as f64 * MLG_WRAP_TICKS) * MLG_TICK_SECONDS;

            if block_type == 0 {
                // Data record: `required_bytes` covers every field and the CRC.
                // Check if we have enough data for this record BEFORE adding timestamp
                if offset + required_bytes > data.len() {
                    tracing::debug!(
                        "DEBUG: Not enough data for complete record at offset {} (need {}, have {})",
                        offset,
                        required_bytes,
                        data.len() - offset
                    );
                    break;
                }

                // Now it's safe to add the timestamp and read the record
                row.clear();

                for channel in &channels {
                    if let Some(field_type) = FieldType::from_u8(channel.field_type) {
                        let value = match field_type {
                            FieldType::U08 => {
                                let v = data[offset] as f64;
                                offset += 1;
                                // Formula: (value + transform) * scale
                                Value::Float((v + channel.transform as f64) * channel.scale as f64)
                            }
                            FieldType::S08 => {
                                let v = data[offset] as i8 as f64;
                                offset += 1;
                                Value::Float((v + channel.transform as f64) * channel.scale as f64)
                            }
                            FieldType::U16 => {
                                let v = u16::from_be_bytes([data[offset], data[offset + 1]]) as f64;
                                offset += 2;
                                Value::Float((v + channel.transform as f64) * channel.scale as f64)
                            }
                            FieldType::S16 => {
                                let v = i16::from_be_bytes([data[offset], data[offset + 1]]) as f64;
                                offset += 2;
                                Value::Float((v + channel.transform as f64) * channel.scale as f64)
                            }
                            FieldType::U32 => {
                                let v = u32::from_be_bytes([
                                    data[offset],
                                    data[offset + 1],
                                    data[offset + 2],
                                    data[offset + 3],
                                ]) as f64;
                                offset += 4;
                                Value::Float((v + channel.transform as f64) * channel.scale as f64)
                            }
                            FieldType::S32 => {
                                let v = i32::from_be_bytes([
                                    data[offset],
                                    data[offset + 1],
                                    data[offset + 2],
                                    data[offset + 3],
                                ]) as f64;
                                offset += 4;
                                Value::Float((v + channel.transform as f64) * channel.scale as f64)
                            }
                            FieldType::F32 => {
                                let v = f32::from_be_bytes([
                                    data[offset],
                                    data[offset + 1],
                                    data[offset + 2],
                                    data[offset + 3],
                                ]) as f64;
                                offset += 4;
                                Value::Float((v + channel.transform as f64) * channel.scale as f64)
                            }
                            FieldType::S64 => {
                                let v = i64::from_be_bytes([
                                    data[offset],
                                    data[offset + 1],
                                    data[offset + 2],
                                    data[offset + 3],
                                    data[offset + 4],
                                    data[offset + 5],
                                    data[offset + 6],
                                    data[offset + 7],
                                ]) as f64;
                                offset += 8;
                                Value::Float((v + channel.transform as f64) * channel.scale as f64)
                            }
                            FieldType::U08Bitfield
                            | FieldType::U16Bitfield
                            | FieldType::U32Bitfield => {
                                offset += field_type.byte_size();
                                Value::Float(0.0) // Bitfields not fully supported yet
                            }
                        };
                        row.push(value.as_f64());
                    } else {
                        return Err(format!("Unknown field type: {}", channel.field_type).into());
                    }
                }

                // Only add the timestamp and record together to ensure they stay in sync
                times.push(timestamp);
                store.push_row(&row);

                // Skip CRC (1 byte)
                offset += 1;
            } else if block_type == 1 {
                // Marker record - skip marker message (50 bytes)
                if offset + 50 > data.len() {
                    tracing::debug!(
                        "DEBUG: Not enough data for marker block at offset {} (need 50, have {})",
                        offset,
                        data.len() - offset
                    );
                    break;
                }
                offset += 50;
            } else {
                tracing::debug!(
                    "DEBUG: Unknown block type {} at offset {}",
                    block_type,
                    offset - 3
                );
                break; // Unknown block type
            }
        }

        store.finish();
        tracing::debug!("DEBUG: Parsed {} data records", store.len());
        tracing::debug!("DEBUG: Times vector length: {}", times.len());

        // Debug: Check if timestamps are monotonically increasing
        if times.len() > 1 {
            tracing::debug!("DEBUG: Timestamp analysis:");
            let mut non_monotonic_count = 0;
            let mut prev_time: f64 = 0.0;
            for (i, &t) in times.iter().enumerate() {
                if i > 0 && t < prev_time {
                    non_monotonic_count += 1;
                    if non_monotonic_count <= 5 {
                        tracing::debug!(
                            "  Non-monotonic at index {}: {} -> {} (delta: {:.3})",
                            i,
                            prev_time,
                            t,
                            t - prev_time
                        );
                    }
                }
                prev_time = t;
            }
            if non_monotonic_count > 0 {
                tracing::debug!("  Total non-monotonic jumps: {}", non_monotonic_count);
            } else {
                tracing::debug!("  All timestamps are monotonically increasing");
            }

            // Print first 10 and last 5 timestamps
            tracing::debug!("DEBUG: First 10 timestamps:");
            for (i, t) in times.iter().take(10).enumerate() {
                tracing::debug!("  [{}] {}", i, t);
            }
            if times.len() > 15 {
                tracing::debug!("DEBUG: Last 5 timestamps:");
                for (i, t) in times.iter().skip(times.len() - 5).enumerate() {
                    tracing::debug!("  [{}] {}", times.len() - 5 + i, t);
                }
            }
        }

        // Debug: Show first few records to verify data structure
        for (record, time) in times.iter().enumerate().take(store.len().min(2)) {
            tracing::debug!("DEBUG: Record {} (time={}):", record, time);
            for (idx, channel) in channels.iter().enumerate() {
                let val = store.value(record, idx).unwrap_or(0.0);
                tracing::debug!("  [{}] {} = {:.3}", idx, channel.name, val);
            }
        }

        // Validate that times and data match
        if times.len() != store.len() {
            return Err(format!(
                "Data integrity error: {} timestamps but {} data records",
                times.len(),
                store.len()
            )
            .into());
        }

        Ok(Log {
            meta: super::types::Meta::Speeduino(meta),
            channels: channels
                .into_iter()
                .map(super::types::Channel::Speeduino)
                .collect(),
            times,
            columns: store,
        })
    }
}

impl Parseable for Speeduino {
    fn parse(&self, _data: &str) -> Result<Log, Box<dyn Error>> {
        // This method is for text-based parsing
        // Speeduino/rusEFI uses binary MLG format, so this will return an error
        Err("Speeduino/rusEFI MLG files are binary format. Use parse_binary() instead.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ============================================
    // FieldType Tests
    // ============================================

    #[test]
    fn test_field_type_from_u8() {
        assert!(matches!(FieldType::from_u8(0), Some(FieldType::U08)));
        assert!(matches!(FieldType::from_u8(1), Some(FieldType::S08)));
        assert!(matches!(FieldType::from_u8(2), Some(FieldType::U16)));
        assert!(matches!(FieldType::from_u8(3), Some(FieldType::S16)));
        assert!(matches!(FieldType::from_u8(4), Some(FieldType::U32)));
        assert!(matches!(FieldType::from_u8(5), Some(FieldType::S32)));
        assert!(matches!(FieldType::from_u8(6), Some(FieldType::S64)));
        assert!(matches!(FieldType::from_u8(7), Some(FieldType::F32)));
        assert!(matches!(
            FieldType::from_u8(10),
            Some(FieldType::U08Bitfield)
        ));
        assert!(matches!(
            FieldType::from_u8(11),
            Some(FieldType::U16Bitfield)
        ));
        assert!(matches!(
            FieldType::from_u8(12),
            Some(FieldType::U32Bitfield)
        ));
        assert!(matches!(
            FieldType::from_u8(0x10),
            Some(FieldType::U08Bitfield)
        ));
        assert!(matches!(
            FieldType::from_u8(0x11),
            Some(FieldType::U16Bitfield)
        ));
        assert!(matches!(
            FieldType::from_u8(0x12),
            Some(FieldType::U32Bitfield)
        ));
        // Invalid types
        assert!(FieldType::from_u8(8).is_none());
        assert!(FieldType::from_u8(9).is_none());
        assert!(FieldType::from_u8(13).is_none());
        assert!(FieldType::from_u8(19).is_none());
        assert!(FieldType::from_u8(255).is_none());
    }

    #[test]
    fn test_field_type_byte_size() {
        assert_eq!(FieldType::U08.byte_size(), 1);
        assert_eq!(FieldType::S08.byte_size(), 1);
        assert_eq!(FieldType::U08Bitfield.byte_size(), 1);
        assert_eq!(FieldType::U16.byte_size(), 2);
        assert_eq!(FieldType::S16.byte_size(), 2);
        assert_eq!(FieldType::U16Bitfield.byte_size(), 2);
        assert_eq!(FieldType::U32.byte_size(), 4);
        assert_eq!(FieldType::S32.byte_size(), 4);
        assert_eq!(FieldType::F32.byte_size(), 4);
        assert_eq!(FieldType::U32Bitfield.byte_size(), 4);
        assert_eq!(FieldType::S64.byte_size(), 8);
    }

    // ============================================
    // Detection Tests
    // ============================================

    #[test]
    fn test_detect_valid_mlg_header() {
        let valid_header = b"MLVLG\x00\x00\x01";
        assert!(Speeduino::detect(valid_header));
    }

    #[test]
    fn test_detect_invalid_header() {
        // Wrong magic bytes
        assert!(!Speeduino::detect(b"WRONG"));
        assert!(!Speeduino::detect(b"MLV"));
        assert!(!Speeduino::detect(b""));
        // Too short
        assert!(!Speeduino::detect(b"MLVL"));
        // Completely different format
        assert!(!Speeduino::detect(b"DataLog"));
        assert!(!Speeduino::detect(b"%DataLog%"));
    }

    #[test]
    fn test_detect_exact_header_length() {
        // Exactly 5 bytes with correct header should work
        assert!(Speeduino::detect(b"MLVLG"));
    }

    // ============================================
    // SpeeduinoChannel Tests
    // ============================================

    #[test]
    fn test_speeduino_channel_unit() {
        let channel = SpeeduinoChannel {
            name: "RPM".to_string(),
            unit: "rpm".to_string(),
            scale: 1.0,
            transform: 0.0,
            field_type: 2,
        };
        assert_eq!(channel.unit(), "rpm");
    }

    // ============================================
    // Binary Parsing Error Tests
    // ============================================

    fn make_many_field_log(version: u16, num_fields: u16) -> Vec<u8> {
        let header_length = if version == 2 { 24 } else { 22 };
        let field_length = if version == 2 { 89 } else { 55 };
        let data_begin = header_length + usize::from(num_fields) * field_length;
        let mut data = Vec::new();
        data.extend_from_slice(b"MLVLG\0");
        data.extend_from_slice(&version.to_be_bytes());
        data.extend_from_slice(&0_u32.to_be_bytes());
        if version == 2 {
            data.extend_from_slice(&(data_begin as u32).to_be_bytes());
        } else {
            data.extend_from_slice(&(data_begin as u16).to_be_bytes());
        }
        data.extend_from_slice(&(data_begin as u32).to_be_bytes());
        data.extend_from_slice(&num_fields.to_be_bytes()); // One U08 byte per field
        data.extend_from_slice(&num_fields.to_be_bytes());
        for i in 0..num_fields {
            let mut field = vec![0; field_length];
            let name = format!("Channel {i}");
            field[1..1 + name.len()].copy_from_slice(name.as_bytes());
            field[46..50].copy_from_slice(&1.0_f32.to_be_bytes());
            data.extend_from_slice(&field);
        }
        for timestamp in [1000_u16, 2000] {
            data.extend_from_slice(&[0, 0]); // Data block and counter
            data.extend_from_slice(&timestamp.to_be_bytes());
            data.extend((0..num_fields).map(|i| (i % 256) as u8));
            data.push(0); // CRC (not validated by the parser)
        }
        data
    }

    #[test]
    fn test_parse_more_than_1000_fields() {
        // Issue #100: real rusEFI logs have 1096 fields. Synthetic data keeps
        // private customer logs out of the regression suite.
        for version in [1, 2] {
            let data = make_many_field_log(version, 1096);
            let log =
                Speeduino::parse_binary(&data).expect("Should accept valid large field tables");
            assert_eq!(log.channels.len(), 1096);
            assert_eq!(log.channels[1095].name(), "Channel 1095");
            assert_eq!(log.times.len(), 2);
            assert!((log.times[0] - 0.01).abs() < 1e-12);
            assert!((log.times[1] - 0.02).abs() < 1e-12);
            assert_eq!(log.record_count(), 2);
            assert_eq!(log.columns.channel_count(), 1096);
            assert_eq!(
                log.columns.dropped_values(),
                0,
                "rows wider than the channel list"
            );
            for record in 0..log.record_count() {
                for i in 0..1096 {
                    assert_eq!(log.value(record, i), Some((i % 256) as f64));
                }
            }
        }
    }

    #[test]
    fn unknown_field_types_are_an_error_without_a_huge_reserve() {
        // An unknown type adds no bytes to the record size, so before the
        // review fix the capacity divided megabytes of data by 5 bytes a record
        // and reserved channels × that × 8 (12 GB here), aborting on Windows.
        let mut data = make_many_field_log(2, 2000);
        let (header_length, field_length) = (24, 89);
        for i in 0..2000 {
            data[header_length + i * field_length] = 99; // type byte
        }
        data.extend(std::iter::repeat_n(0_u8, 4 << 20));
        let err = Speeduino::parse_binary(&data).expect_err("unknown field type");
        assert!(err.to_string().contains("Unknown field type"), "{err}");
    }

    #[test]
    fn test_parse_binary_invalid_header() {
        let invalid_data = b"NOT_MLG_FORMAT";
        let result = Speeduino::parse_binary(invalid_data);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("Invalid MLG file header")
        );
    }

    #[test]
    fn test_parse_binary_too_short() {
        // Valid header but truncated
        let short_data = b"MLVLG";
        let result = Speeduino::parse_binary(short_data);
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_binary_field_definitions_exceed_data_start() {
        // A large count with no room for its descriptors must still fail.
        let mut data = Vec::new();
        data.extend_from_slice(b"MLVLG\x00"); // Header (6 bytes)
        data.extend_from_slice(&1_i16.to_be_bytes()); // Format version
        data.extend_from_slice(&0_i32.to_be_bytes()); // Timestamp
        data.extend_from_slice(&100_u16.to_be_bytes()); // info_data_start
        data.extend_from_slice(&200_u32.to_be_bytes()); // data_begin_index
        data.extend_from_slice(&10_u16.to_be_bytes()); // record_length
        data.extend_from_slice(&5000_u16.to_be_bytes()); // num_fields
        data.resize(200, 0); // data_begin_index is within the file

        let result = Speeduino::parse_binary(&data);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("Field definitions end at")
        );
    }

    #[test]
    fn test_parse_binary_data_start_exceeds_file_size() {
        for version in [1, 2] {
            let mut data = make_many_field_log(version, 1096);
            let data_begin_offset = if version == 2 { 16 } else { 14 };
            let beyond_end = data.len() as u32 + 1;
            data[data_begin_offset..data_begin_offset + 4]
                .copy_from_slice(&beyond_end.to_be_bytes());
            let error = Speeduino::parse_binary(&data).unwrap_err();
            assert!(error.to_string().contains("exceeds file size"));
        }
    }

    #[test]
    fn test_parse_binary_field_table_overlaps_data() {
        for version in [1, 2] {
            let mut data = make_many_field_log(version, 1096);
            let data_begin_offset = if version == 2 { 16 } else { 14 };
            let data_begin = u32::from_be_bytes(
                data[data_begin_offset..data_begin_offset + 4]
                    .try_into()
                    .unwrap(),
            );
            data[data_begin_offset..data_begin_offset + 4]
                .copy_from_slice(&(data_begin - 1).to_be_bytes());
            let error = Speeduino::parse_binary(&data).unwrap_err();
            assert!(error.to_string().contains("Field definitions end at"));
        }
    }

    // ============================================
    // Text Parser Error Test
    // ============================================

    #[test]
    fn test_text_parser_returns_error() {
        let parser = Speeduino;
        let result = parser.parse("some text data");
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("binary format"));
    }

    // ============================================
    // Integration Test with Example File
    // ============================================

    #[test]
    fn test_parse_speeduino_example_file() {
        // Read the example Speeduino MLG file
        let file_path = "exampleLogs/speeduino/speeduino.mlg";
        let data = match std::fs::read(file_path) {
            Ok(d) => d,
            Err(_) => {
                // Skip test if example file is not available
                tracing::debug!("Skipping test: {} not found", file_path);
                return;
            }
        };

        // Verify detection
        assert!(Speeduino::detect(&data), "Should detect as MLG format");

        // Parse the file
        let log = Speeduino::parse_binary(&data).expect("Should parse successfully");

        // Verify basic structure
        assert!(!log.channels.is_empty(), "Should have channels");
        assert!(!log.times.is_empty(), "Should have timestamps");
        assert!(log.record_count() > 0, "Should have data records");

        // Verify data integrity
        assert_eq!(
            log.times.len(),
            log.record_count(),
            "Times and data should have same length"
        );

        // Verify all records have correct channel count
        let channel_count = log.channels.len();
        assert_eq!(log.columns.channel_count(), channel_count);
        assert_eq!(
            log.columns.dropped_values(),
            0,
            "rows wider than the channel list"
        );
        for c in 0..log.columns.channel_count() {
            assert_eq!(
                log.channel(c).map_or(0, <[f64]>::len),
                log.record_count(),
                "column {c} should have a value for every record"
            );
        }

        // Verify timestamps are monotonically increasing (after wraparound handling)
        for window in log.times.windows(2) {
            assert!(
                window[1] >= window[0],
                "Timestamps should be monotonically increasing"
            );
        }

        // Print some debug info
        tracing::debug!("Parsed {} channels", log.channels.len());
        tracing::debug!("Parsed {} data records", log.record_count());
        if !log.times.is_empty() {
            tracing::debug!(
                "Time range: {:.3}s to {:.3}s",
                log.times[0],
                log.times[log.times.len() - 1]
            );
        }
    }

    #[test]
    fn test_parse_rusefi_example_file() {
        // Read the example rusEFI MLG file
        let file_path = "exampleLogs/rusefi/rusefilog.mlg";
        let data = match std::fs::read(file_path) {
            Ok(d) => d,
            Err(_) => {
                // Skip test if example file is not available
                tracing::debug!("Skipping test: {} not found", file_path);
                return;
            }
        };

        // Verify detection
        assert!(Speeduino::detect(&data), "Should detect as MLG format");

        // Parse the file
        let log = Speeduino::parse_binary(&data).expect("Should parse successfully");

        // Verify basic structure
        assert!(!log.channels.is_empty(), "Should have channels");
        assert!(!log.times.is_empty(), "Should have timestamps");
        assert!(log.record_count() > 0, "Should have data records");

        // Verify data integrity
        assert_eq!(
            log.times.len(),
            log.record_count(),
            "Times and data should have same length"
        );

        // Verify channel names are parsed correctly (not empty/garbage)
        for channel in &log.channels {
            let name = channel.name();
            assert!(!name.is_empty(), "Channel name should not be empty");
            // Check that name contains printable characters
            assert!(
                name.chars().all(|c| c.is_ascii_graphic() || c == ' '),
                "Channel name should contain valid characters: {}",
                name
            );
        }

        tracing::debug!("Parsed {} channels from rusEFI log", log.channels.len());
        tracing::debug!("Parsed {} data records", log.record_count());
    }

    #[test]
    fn test_mlg_timestamp_scale() {
        // Regression guard for the 10 µs/bit timestamp unit. A previous
        // version of the parser treated the u16 tick as milliseconds, which
        // multiplied wall-clock time by ~100×. The bounds below are wide
        // enough to allow any realistic ECU sample rate (1 ms .. 1 s per
        // record) and tight enough to fail loudly on a ×10 or ×100 drift.
        for file_path in [
            "exampleLogs/rusefi/rusefilog.mlg",
            "exampleLogs/rusefi/Log1.mlg",
            "exampleLogs/speeduino/speeduino.mlg",
        ] {
            let data = match std::fs::read(file_path) {
                Ok(d) => d,
                Err(_) => {
                    tracing::debug!("Skipping {}: file not found", file_path);
                    continue;
                }
            };

            let log = Speeduino::parse_binary(&data)
                .unwrap_or_else(|e| panic!("parse {}: {}", file_path, e));
            assert!(
                log.times.len() > 1,
                "{}: expected multiple records",
                file_path
            );

            let total = *log.times.last().unwrap() - log.times[0];
            let avg_dt = total / (log.times.len() - 1) as f64;
            assert!(
                (1e-3..=1.0).contains(&avg_dt),
                "{}: average sample interval {:.6}s outside 1ms..1s — units regression?",
                file_path,
                avg_dt
            );
            tracing::debug!(
                "{}: {} records, total {:.3}s, avg dt {:.4}s",
                file_path,
                log.times.len(),
                total,
                avg_dt
            );
        }
    }
}

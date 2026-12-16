//! TunerStudio tunes (`.msq`): the fuel, target and ignition tables of Speeduino, rusEFI and
//! MegaSquirt, so the Histogram and Fuel Correction can take a table from the tune instead of a
//! paste. Design: `docs/plans/2026-12-16-open-a-tune-file.md` (T1-T9).
//!
//! Read only (T9). Tables are found by constant name per firmware family (T2); the firmware `.ini`
//! is not read. A table becomes a [`PastedGrid`] through the same strict parser a paste goes
//! through (T3), so every check a paste gets, a tune table gets too.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::analysis::tables::paste::{PastedGrid, parse_table};

/// Real tunes are under 1 MB.
pub const MAX_TUNE_BYTES: usize = 20 * 1024 * 1024;

/// Where a tune came from.
#[derive(Clone, Debug, PartialEq)]
pub enum TuneSource {
    /// Written by TunerStudio into the MLG log itself: the tune the ECU ran (T1).
    Log,
    /// An `.msq` the user opened.
    File(PathBuf),
}

/// The firmware families whose table names UltraLog knows (T2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Speeduino,
    RusEfi,
    MegaSquirt,
}

impl Family {
    pub fn label(self) -> &'static str {
        match self {
            Family::Speeduino => "Speeduino",
            Family::RusEfi => "rusEFI",
            Family::MegaSquirt => "MegaSquirt",
        }
    }
}

/// What a table holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TableKind {
    Fuel,
    Target,
    Ignition,
}

/// The channel the ECU looks a table up with on its load axis (T5).
#[derive(Clone, Debug, PartialEq)]
pub enum TableLoad {
    Map,
    Tps,
    /// Any other load (%baro, alpha-N blends, MAF, an override), as the tune names it.
    Other(String),
}

/// One `<constant>` of the tune.
#[derive(Clone, Debug)]
struct Constant {
    rows: usize,
    cols: usize,
    digits: Option<usize>,
    units: Option<String>,
    /// The numbers, row-major, row 0 first; empty for a text value.
    values: Vec<f64>,
    /// The value of a quoted (text) constant, without the quotes.
    text: Option<String>,
}

/// A table of the tune that a tool can use.
#[derive(Clone, Debug, PartialEq)]
pub struct TuneTable {
    pub kind: TableKind,
    /// The constant name in the tune (`veTable`, `afrTable1`, ...).
    pub name: &'static str,
    pub units: String,
    pub load: TableLoad,
    /// Columns (RPM) × rows (load).
    pub size: (usize, usize),
    /// Read as λ: an AFR table divided by the tune's stoichiometric ratio (T4).
    pub as_lambda: Option<f64>,
}

impl TuneTable {
    /// "veTable 16×16 %" or "afrTable 16×16 as λ (÷ 14.7)".
    pub fn label(&self) -> String {
        let (c, r) = self.size;
        match self.as_lambda {
            Some(s) => format!("{} {c}×{r} as λ (÷ {s})", self.name),
            None if self.units.is_empty() => format!("{} {c}×{r}", self.name),
            None => format!("{} {c}×{r} {}", self.name, self.units),
        }
    }
}

impl TableLoad {
    pub fn label(&self) -> &str {
        match self {
            TableLoad::Map => "MAP",
            TableLoad::Tps => "TPS",
            TableLoad::Other(s) => s,
        }
    }
}

/// A parsed tune.
#[derive(Clone, Debug)]
pub struct Tune {
    pub source: TuneSource,
    /// `versionInfo` `signature` (`speeduino 202501`, `rusEFI master.2025.09.28...`).
    pub signature: String,
    /// `versionInfo` `firmwareInfo`.
    pub firmware: String,
    /// `bibliography` `writeDate` as written (Java date text; never compared, T8).
    pub write_date: String,
    pub family: Option<Family>,
    constants: HashMap<String, Constant>,
}

struct Spec {
    kind: TableKind,
    z: &'static str,
    x: &'static str,
    y: &'static str,
}

const fn spec(kind: TableKind, z: &'static str, x: &'static str, y: &'static str) -> Spec {
    Spec { kind, z, x, y }
}

/// Table, RPM axis and load axis names per family, each checked in a real tune (T2).
fn specs(family: Family) -> &'static [Spec] {
    use TableKind::*;
    const SPEEDUINO: &[Spec] = &[
        spec(Fuel, "veTable", "rpmBins", "fuelLoadBins"),
        spec(Target, "afrTable", "rpmBinsAFR", "loadBinsAFR"),
        spec(Target, "lambdaTable", "rpmBinsAFR", "loadBinsAFR"),
        spec(Ignition, "advTable1", "rpmBins2", "mapBins1"),
    ];
    const RUSEFI: &[Spec] = &[
        spec(Fuel, "veTable", "veRpmBins", "veLoadBins"),
        spec(Target, "lambdaTable", "lambdaRpmBins", "lambdaLoadBins"),
        spec(
            Ignition,
            "ignitionTable",
            "ignitionRpmBins",
            "ignitionLoadBins",
        ),
    ];
    const MEGASQUIRT: &[Spec] = &[
        spec(Fuel, "veTable1", "frpm_table1", "fmap_table1"),
        spec(Target, "afrTable1", "arpm_table1", "amap_table1"),
        spec(Ignition, "advanceTable1", "srpm_table1", "smap_table1"),
    ];
    match family {
        Family::Speeduino => SPEEDUINO,
        Family::RusEfi => RUSEFI,
        Family::MegaSquirt => MEGASQUIRT,
    }
}

impl Tune {
    /// Parse an `.msq` file's bytes. Refuses a file over [`MAX_TUNE_BYTES`] or one that is not a
    /// TunerStudio tune.
    pub fn parse(bytes: &[u8], source: TuneSource) -> Result<Tune, String> {
        if bytes.len() > MAX_TUNE_BYTES {
            return Err("The file is too large to be a TunerStudio tune".into());
        }
        let text = decode(bytes);
        let doc = roxmltree::Document::parse(&text)
            .map_err(|e| format!("This is not a TunerStudio tune (.msq): {e}"))?;
        let root = doc.root_element();
        if root.tag_name().name() != "msq" {
            return Err("This is not a TunerStudio tune (.msq)".into());
        }
        let mut tune = Tune {
            source,
            signature: String::new(),
            firmware: String::new(),
            write_date: String::new(),
            family: None,
            constants: HashMap::new(),
        };
        for node in root.descendants().filter(|n| n.is_element()) {
            match node.tag_name().name() {
                "versionInfo" => {
                    tune.signature = node.attribute("signature").unwrap_or("").trim().into();
                    tune.firmware = node.attribute("firmwareInfo").unwrap_or("").trim().into();
                }
                "bibliography" => {
                    tune.write_date = node.attribute("writeDate").unwrap_or("").trim().into();
                }
                "constant" => {
                    let Some(name) = node.attribute("name") else {
                        continue;
                    };
                    let body = node.text().unwrap_or("").trim();
                    let number = |a: &str| node.attribute(a).and_then(|v| v.parse::<usize>().ok());
                    let mut c = Constant {
                        rows: number("rows").unwrap_or(1),
                        cols: number("cols").unwrap_or(1),
                        // A crafted `digits` must not build gigabyte strings
                        digits: number("digits").map(|d| d.min(6)),
                        units: node.attribute("units").map(str::to_string),
                        values: Vec::new(),
                        text: None,
                    };
                    // A quoted body is one value, spaces and all (T8)
                    if let Some(s) = body.strip_prefix('"') {
                        c.text = Some(s.strip_suffix('"').unwrap_or(s).to_string());
                    } else {
                        let parsed: Option<Vec<f64>> =
                            body.split_whitespace().map(|v| v.parse().ok()).collect();
                        match parsed {
                            Some(v) => c.values = v,
                            None => c.text = Some(body.to_string()),
                        }
                    }
                    // The first definition wins, as a later page repeats nothing we read
                    tune.constants.entry(name.to_string()).or_insert(c);
                }
                _ => {}
            }
        }
        tune.family = tune.find_family();
        Ok(tune)
    }

    /// The tune TunerStudio writes into an MLG log's info block, if there is one (T1).
    pub fn from_mlg_info(info: &[u8]) -> Option<Tune> {
        let start = find(info, b"<msq")?;
        let end = find(&info[start..], b"</msq>")? + start + b"</msq>".len();
        // Keep the XML declaration in front of it for the encoding
        let decl = info[..start]
            .windows(5)
            .rposition(|w| w == b"<?xml")
            .filter(|&d| start - d < 200)
            .unwrap_or(start);
        Tune::parse(&info[decl..end], TuneSource::Log).ok()
    }

    /// The family by the signature, else the first whose fuel table is in the tune. The base
    /// `.msq` in `exampleLogs/not-a-log` says `Speeduino+202207` but uses MegaSquirt names.
    fn find_family(&self) -> Option<Family> {
        let sig = format!("{} {}", self.signature, self.firmware).to_lowercase();
        let by_sig = if sig.contains("rusefi") {
            Some(Family::RusEfi)
        } else if sig.contains("speeduino") {
            Some(Family::Speeduino)
        } else if sig.contains("ms3") || sig.contains("ms2") || sig.contains("ms1") {
            Some(Family::MegaSquirt)
        } else {
            None
        };
        let has_fuel = |f: Family| self.resolve(&specs(f)[0]).is_some();
        by_sig.filter(|&f| has_fuel(f)).or_else(|| {
            [Family::Speeduino, Family::RusEfi, Family::MegaSquirt]
                .into_iter()
                .find(|&f| has_fuel(f))
        })
    }

    fn text(&self, name: &str) -> Option<&str> {
        self.constants.get(name)?.text.as_deref()
    }

    fn number(&self, name: &str) -> Option<f64> {
        let c = self.constants.get(name)?;
        (c.values.len() == 1).then(|| c.values[0])
    }

    /// The constants of a spec when all three are there with sizes that fit.
    fn resolve(&self, s: &Spec) -> Option<(&Constant, &Constant, &Constant)> {
        let (z, x, y) = (
            self.constants.get(s.z)?,
            self.constants.get(s.x)?,
            self.constants.get(s.y)?,
        );
        let fits = z.rows.checked_mul(z.cols) == Some(z.values.len())
            && z.rows > 1
            && z.cols > 1
            && x.values.len() == z.cols
            && y.values.len() == z.rows;
        fits.then_some((z, x, y))
    }

    /// The ratio an AFR target table divides by to read as λ (T4). rusEFI shows `lambdaTable`
    /// as AFR at a fixed 14.7 whatever `stoichRatioPrimary` says (its 12.5 put a boosted
    /// engine's targets at λ 1.15); the others state theirs as `stoich`.
    pub fn stoich(&self) -> Option<f64> {
        if self.family == Some(Family::RusEfi) {
            return Some(14.7);
        }
        ["stoich"]
            .iter()
            .find_map(|n| self.number(n))
            .filter(|s| (5.0..20.0).contains(s))
    }

    /// The load a table is looked up with, from the tune's own settings (T5).
    fn load(&self, family: Family, kind: TableKind) -> TableLoad {
        let by_name = |v: Option<&str>, map: &[&str], tps: &[&str]| match v {
            Some(v) if map.contains(&v) => TableLoad::Map,
            Some(v) if tps.contains(&v) => TableLoad::Tps,
            Some(v) => TableLoad::Other(v.to_string()),
            None => TableLoad::Other("unknown".into()),
        };
        match family {
            Family::Speeduino => {
                let name = if kind == TableKind::Ignition {
                    "ignAlgorithm"
                } else {
                    "algorithm"
                };
                by_name(self.text(name), &["MAP"], &["TPS"])
            }
            Family::RusEfi => {
                let over = match kind {
                    TableKind::Fuel => "veOverrideMode",
                    TableKind::Target => "afrOverrideMode",
                    TableKind::Ignition => "ignOverrideMode",
                };
                match self.text(over) {
                    Some(o) if o != "None" => by_name(Some(o), &["MAP"], &["TPS"]),
                    _ => by_name(self.text("fuelAlgorithm"), &["Speed Density"], &["Alpha-N"]),
                }
            }
            Family::MegaSquirt => {
                let (main, second) = match kind {
                    TableKind::Ignition => ("IgnAlgorithm", "IgnAlgorithm2"),
                    _ => ("algorithm", "algorithm2"),
                };
                if kind == TableKind::Target
                    && self
                        .text("afrload")
                        .is_some_and(|v| !v.starts_with("Use primary load"))
                {
                    return TableLoad::Other(self.text("afrload").unwrap_or("").into());
                }
                match self.text(second) {
                    Some(v) if v != "Disabled" => TableLoad::Other(format!("blend with {v}")),
                    _ => by_name(self.text(main), &["Speed Density"], &["Alpha-N"]),
                }
            }
        }
    }

    /// The tables a tool can use, in the family's order. An AFR target is offered a second time as
    /// λ when the tune states a stoichiometric ratio.
    pub fn tables(&self) -> Vec<TuneTable> {
        let Some(family) = self.family else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for s in specs(family) {
            let Some((z, _, _)) = self.resolve(s) else {
                continue;
            };
            let units = z.units.clone().unwrap_or_default();
            let table = TuneTable {
                kind: s.kind,
                name: s.z,
                units: units.clone(),
                load: self.load(family, s.kind),
                size: (z.cols, z.rows),
                as_lambda: None,
            };
            out.push(table.clone());
            if s.kind == TableKind::Target
                && units.to_lowercase().contains("afr")
                && let Some(st) = self.stoich()
            {
                out.push(TuneTable {
                    as_lambda: Some(st),
                    ..table
                });
            }
        }
        out
    }

    /// The table as tab-separated text in TunerStudio's layout: RPM across the top, highest load
    /// in the first row, numbers to the constant's `digits` (T3).
    pub fn table_text(&self, table: &TuneTable) -> Option<String> {
        let family = self.family?;
        let s = specs(family).iter().find(|s| s.z == table.name)?;
        let (z, x, y) = self.resolve(s)?;
        let fmt = |v: f64, d: Option<usize>| format!("{:.*}", d.unwrap_or(2), v);
        let (z_digits, z_scale) = match table.as_lambda {
            Some(st) => (Some(3), 1.0 / st),
            None => (z.digits, 1.0),
        };
        let mut out = String::new();
        let head: Vec<String> = x.values.iter().map(|&v| fmt(v, x.digits)).collect();
        out.push('\t');
        out.push_str(&head.join("\t"));
        out.push('\n');
        for r in (0..z.rows).rev() {
            out.push_str(&fmt(y.values[r], y.digits));
            for c in 0..z.cols {
                out.push('\t');
                out.push_str(&fmt(z.values[r * z.cols + c] * z_scale, z_digits));
            }
            out.push('\n');
        }
        Some(out)
    }

    /// The table as a [`PastedGrid`], through the strict paste parser, marked with where it came
    /// from. Refused like a paste when an axis is not strictly ascending.
    pub fn grid(&self, table: &TuneTable) -> Result<PastedGrid, String> {
        let text = self
            .table_text(table)
            .ok_or_else(|| format!("{} is not in this tune", table.name))?;
        let mut grid = parse_table(&text)?;
        grid.tune_table = Some(table.label());
        Ok(grid)
    }

    /// A short name for the file card: "rusEFI master.2025.09.28" or the file name.
    pub fn describe(&self) -> String {
        let fw = if self.signature.is_empty() {
            self.family
                .map(Family::label)
                .unwrap_or("TunerStudio")
                .to_string()
        } else {
            self.signature.clone()
        };
        match &self.source {
            TuneSource::Log => fw,
            TuneSource::File(p) => format!(
                "{} ({fw})",
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
        }
    }

    /// The numbers of a table, for comparing two tunes (T6).
    pub fn table_values(&self, name: &str) -> Option<&[f64]> {
        Some(&self.constants.get(name)?.values)
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Decode by the XML declaration's encoding (TunerStudio writes ISO-8859-1), else UTF-8.
fn decode(bytes: &[u8]) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_lowercase();
    let label = head
        .split("encoding=")
        .nth(1)
        .and_then(|s| s.trim_start_matches(['"', '\'']).split(['"', '\'']).next())
        .map(str::to_string);
    let encoding = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(bytes).0.into_owned()
}

/// True when the first bytes of a file are a TunerStudio tune, so a drop or *Open tune…* can tell
/// it apart from a log without reading the whole file (T7).
pub fn looks_like_tune(head: &[u8]) -> bool {
    // An MLG log carries an `<msq>` in its info block, often inside the first 4 KB: a tune
    // file starts with XML, a log never does
    let head = String::from_utf8_lossy(&head[..head.len().min(4096)]).to_lowercase();
    let start = head.trim_start_matches('\u{FEFF}').trim_start();
    (start.starts_with("<?xml") || start.starts_with("<msq")) && head.contains("<msq")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &str) -> Vec<u8> {
        std::fs::read(format!("{}/{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn mlg_tune(path: &str) -> Option<Tune> {
        Tune::from_mlg_info(&read(path))
    }

    #[test]
    fn base_tune_uses_megasquirt_names() {
        let t = Tune::parse(
            &read("exampleLogs/not-a-log/BaseSpeeduinoMegaSquirt.msq"),
            TuneSource::Log,
        )
        .unwrap();
        assert_eq!(t.family, Some(Family::MegaSquirt));
        let tables = t.tables();
        let names: Vec<_> = tables.iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            ["veTable1", "afrTable1", "afrTable1", "advanceTable1"]
        );
        assert_eq!(tables[0].load, TableLoad::Map);
        assert_eq!(tables[2].as_lambda, Some(14.7));
        assert_eq!(t.text("afrload"), Some("Use primary load (Algorithm)"));
        let g = t.grid(&tables[0]).unwrap();
        assert_eq!(g.size(), (16, 16));
        // Row 0 of the tune is the lowest load, so its first value is the lowest-load cell
        assert_eq!(g.value(0, 0), 26.0);
        // Highest load in the first row, as TunerStudio shows it
        assert_eq!(g.y_breakpoints().first(), Some(&400.0));
        assert_eq!(g.y_breakpoints().last(), Some(&30.0));
        assert_eq!(g.x_breakpoints().first(), Some(&500.0));
    }

    #[test]
    fn speeduino_tune_in_the_log() {
        let t = mlg_tune("exampleLogs/megasquirt/2026-04-12_12.49.36.mlg").unwrap();
        assert_eq!(t.family, Some(Family::Speeduino));
        assert_eq!(t.signature, "speeduino 202501");
        let tables = t.tables();
        let ign = tables
            .iter()
            .find(|t| t.kind == TableKind::Ignition)
            .unwrap();
        assert_eq!(ign.load, TableLoad::Tps);
        let fuel = &tables[0];
        assert_eq!((fuel.name, &fuel.load), ("veTable", &TableLoad::Map));
        // digits="0" while the tune text says 35.0: written as whole numbers
        let text = t.table_text(fuel).unwrap();
        assert!(!text.lines().nth(1).unwrap().contains(".0"), "{text}");
        for table in &tables {
            t.grid(table).unwrap();
        }
    }

    #[test]
    fn rusefi_tunes_in_the_log() {
        for p in [
            "exampleLogs/rusefi/Log1.mlg",
            "exampleLogs/rusefi/rusefilog.mlg",
        ] {
            let t = mlg_tune(p).unwrap();
            assert_eq!(t.family, Some(Family::RusEfi), "{p}");
            let tables = t.tables();
            let names: Vec<_> = tables.iter().map(|t| t.name).collect();
            assert!(
                names.contains(&"veTable") && names.contains(&"ignitionTable"),
                "{names:?}"
            );
            assert!(
                tables.iter().all(|t| t.load == TableLoad::Map),
                "{tables:?}"
            );
            for table in &tables {
                t.grid(table).unwrap();
            }
        }
    }

    #[test]
    fn a_log_without_a_tune() {
        assert!(mlg_tune("exampleLogs/speeduino/speeduino.mlg").is_none());
    }

    #[test]
    fn refusals() {
        assert!(Tune::parse(b"not xml", TuneSource::Log).is_err());
        assert!(Tune::parse(b"<?xml version=\"1.0\"?><other/>", TuneSource::Log).is_err());
        let wrong = br#"<msq><versionInfo signature="speeduino 1"/>
            <constant name="veTable" rows="2" cols="2">1 2 3</constant>
            <constant name="rpmBins" rows="2" cols="1">1000 2000</constant>
            <constant name="fuelLoadBins" rows="2" cols="1">30 60</constant></msq>"#;
        let t = Tune::parse(wrong, TuneSource::Log).unwrap();
        assert!(
            t.tables().is_empty(),
            "a wrong value count leaves the table out"
        );
        let flat = br#"<msq><versionInfo signature="speeduino 1"/>
            <constant name="veTable" rows="2" cols="2" digits="0">1 2 3 4</constant>
            <constant name="rpmBins" rows="2" cols="1">1000 1000</constant>
            <constant name="fuelLoadBins" rows="2" cols="1">30 60</constant>
            <constant name="algorithm">"Speed Density"</constant></msq>"#;
        let t = Tune::parse(flat, TuneSource::Log).unwrap();
        let table = &t.tables()[0];
        assert_eq!(table.load, TableLoad::Other("Speed Density".into()));
        assert!(
            t.grid(table).is_err(),
            "an axis that does not rise is refused"
        );
    }

    #[test]
    fn a_tune_is_recognised_by_its_head() {
        assert!(looks_like_tune(
            b"<?xml version=\"1.0\"?>\n<msq xmlns=\"x\">"
        ));
        assert!(!looks_like_tune(b"Time,RPM\n0,800\n"));
        // An MLG whose info block holds the tune is a log, not a tune
        let mlg = read("exampleLogs/megasquirt/2026-04-12_12.49.36.mlg");
        let mut head = mlg[..24].to_vec();
        head.extend_from_slice(b"<?xml version=\"1.0\"?><msq>");
        assert!(!looks_like_tune(&head));
        assert!(looks_like_tune(
            b"\xEF\xBB\xBF  <?xml version=\"1.0\"?>\n<msq>"
        ));
    }
}

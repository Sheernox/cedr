//! The shared price catalog. A model is priced by the row for its own version, else by its
//! family's nearest older version, so a new release of a known family is priced before the table
//! lists it (docs/monitor.md, Pricing).
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Price {
    #[serde(rename = "match")]
    pub prefix: String,
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write5m: f64,
    pub cache_write1h: f64,
    #[serde(default)]
    pub long_prompt: Option<LongPrompt>,
}

impl Price {
    /// Apply Monitor's base rates to input, 5m and 1h writes, cache reads and output.
    pub(crate) fn token_cost(&self, tokens: [i64; 5]) -> f64 {
        tokens
            .into_iter()
            .zip([
                self.input,
                self.cache_write5m,
                self.cache_write1h,
                self.cache_read,
                self.output,
            ])
            .map(|(n, rate)| n as f64 / 1e6 * rate)
            .sum()
    }
}

/// Request-level premium; aggregate session tokens cannot select this tier.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LongPrompt {
    pub above_input_tokens: u64,
    pub multiplier: f64,
}

/// How a model found its price.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// A row for the model's own version.
    Exact,
    /// Another version of the model's family, an estimate until the table lists the model.
    Family,
}

/// A model id split around its first version: "gpt-6.1-sol" is ("gpt-", [6, 1], "-sol") and
/// "claude-fable-5-1-20261101" is ("claude-fable-", [5, 1], "-20261101"). Versions are digit runs
/// joined by `.` or `-` that start a `-` separated word; a run of eight digits or more is a date,
/// not part of the version. An id without one is (id, [], "").
fn split(id: &str) -> (&str, Vec<u64>, &str) {
    let b = id.as_bytes();
    let Some(start) = (0..b.len()).find(|&i| b[i].is_ascii_digit() && (i == 0 || b[i - 1] == b'-'))
    else {
        return (id, Vec::new(), "");
    };
    let (mut version, mut end, mut i) = (Vec::new(), start, start);
    loop {
        let digits = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if digits >= 8 {
            break;
        }
        version.push(id[i..i + digits].parse().unwrap_or(u64::MAX));
        end = i + digits;
        match (b.get(end), b.get(end + 1)) {
            (Some(b'.' | b'-'), Some(c)) if c.is_ascii_digit() => i = end + 1,
            _ => break,
        }
    }
    (&id[..start], version, &id[end..])
}

/// The format version this build reads. A table with another `version` is refused, so a future
/// format never breaks an older cedr: it keeps its last good table instead.
pub const FORMAT: u64 = 1;
/// The largest table accepted, in bytes.
pub const MAX_BYTES: usize = 1024 * 1024;
const MAX_ROWS: usize = 2000;
/// Above any list price per million tokens; a larger rate is a broken table, not a price.
const MAX_RATE: f64 = 10_000.0;

/// A validated price table: the embedded one, or one fetched at runtime (docs/monitor.md, Pricing).
#[derive(Debug)]
pub struct Catalog {
    checked: chrono::NaiveDate,
    models: Vec<Price>,
}

impl Catalog {
    /// Parses and checks a table: its format version, its `checked` date, and every row's match and
    /// rates. Unknown keys are ignored, so a later version can add optional fields.
    pub fn parse(bytes: &[u8]) -> Result<Catalog, String> {
        #[derive(Deserialize)]
        struct Doc {
            version: u64,
            checked: String,
            models: Vec<Price>,
        }
        if bytes.len() > MAX_BYTES {
            return Err(format!("over {MAX_BYTES} bytes"));
        }
        let doc: Doc =
            serde_json::from_slice(bytes).map_err(|e| format!("not a price table: {e}"))?;
        if doc.version != FORMAT {
            return Err(format!("format version {} is not {FORMAT}", doc.version));
        }
        let checked = chrono::NaiveDate::parse_from_str(&doc.checked, "%Y-%m-%d")
            .map_err(|_| format!("checked {:?} is not a YYYY-MM-DD date", doc.checked))?;
        if doc.models.is_empty() || doc.models.len() > MAX_ROWS {
            return Err(format!(
                "{} rows, expected 1 to {MAX_ROWS}",
                doc.models.len()
            ));
        }
        let mut seen = std::collections::HashSet::new();
        for p in &doc.models {
            if p.prefix.is_empty() || p.prefix.len() > 200 || !seen.insert(p.prefix.as_str()) {
                return Err(format!(
                    "row match {:?} is empty, too long or repeated",
                    p.prefix
                ));
            }
            let rates = [
                p.input,
                p.output,
                p.cache_read,
                p.cache_write5m,
                p.cache_write1h,
            ];
            if !rates
                .iter()
                .all(|r| r.is_finite() && (0.0..=MAX_RATE).contains(r))
            {
                return Err(format!(
                    "row {:?} has a rate outside 0 to {MAX_RATE}",
                    p.prefix
                ));
            }
            if let Some(l) = &p.long_prompt
                && !(l.multiplier.is_finite() && (1.0..=100.0).contains(&l.multiplier))
            {
                return Err(format!(
                    "row {:?} has a longPrompt multiplier outside 1 to 100",
                    p.prefix
                ));
            }
        }
        Ok(Catalog {
            checked,
            models: doc.models,
        })
    }

    /// The table built into this binary.
    pub fn embedded() -> Catalog {
        Catalog::parse(include_bytes!("../prices.json")).expect("embedded price catalog")
    }

    /// The date the table's prices were last checked against the vendors' lists.
    pub fn checked(&self) -> chrono::NaiveDate {
        self.checked
    }

    /// The price of `model`, and whether it is the model's own row. An exact row matches the id as
    /// a prefix and names the same version (or none), and the longest wins. Otherwise a row of the
    /// same family (the id's words around the version, with any suffix the row has) and an older
    /// version stands in: the most specific suffix first, then the newest version. A version older
    /// than every row, or of an unknown family, is unpriced.
    pub fn price(&self, model: &str) -> Option<(&Price, Basis)> {
        let rows = &self.models;
        let (stem, version, rest) = split(model);
        let exact = rows
            .iter()
            .filter(|p| model.starts_with(&p.prefix))
            .filter(|p| {
                let v = split(&p.prefix).1;
                v.is_empty() || v == version
            })
            .max_by_key(|p| p.prefix.len());
        if let Some(p) = exact {
            return Some((p, Basis::Exact));
        }
        if version.is_empty() {
            return None;
        }
        rows.iter()
            .filter_map(|p| {
                let (s, v, r) = split(&p.prefix);
                (s == stem && !v.is_empty() && v < version && rest.starts_with(r)).then_some((
                    r.len(),
                    v,
                    p,
                ))
            })
            .max_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)))
            .map(|(_, _, p)| (p, Basis::Family))
    }
}

/// Where the table in use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Built into this binary.
    Embedded,
    /// A fetched table read from the local cache, last confirmed current at `at`.
    Cached { at: chrono::DateTime<chrono::Utc> },
    /// Fetched, or confirmed unchanged, by this process.
    Fetched,
}

/// The table a process prices with, where it came from, and why a newer one could not be used.
#[derive(Debug)]
pub struct Table {
    pub catalog: Catalog,
    pub source: Source,
    pub warning: Option<String>,
}

static LOADER: OnceLock<fn() -> Table> = OnceLock::new();
static TABLE: OnceLock<Table> = OnceLock::new();

/// Sets how the process loads its table on the first price lookup. Without a loader the embedded
/// table is used, so library callers and tests never reach the network. Only the first call counts.
pub fn set_loader(load: fn() -> Table) {
    let _ = LOADER.set(load);
}

static EMBEDDED: OnceLock<Table> = OnceLock::new();
thread_local! {
    static NO_LOAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn embedded_table() -> Table {
    Table {
        catalog: Catalog::embedded(),
        source: Source::Embedded,
        warning: None,
    }
}

/// The process's table, loaded once on first use. Inside [`without_loading`], a table not yet
/// loaded is the embedded one, and nothing is loaded.
pub fn table() -> &'static Table {
    if let Some(t) = TABLE.get() {
        return t;
    }
    if NO_LOAD.with(|n| n.get()) {
        return EMBEDDED.get_or_init(embedded_table);
    }
    TABLE.get_or_init(|| match LOADER.get() {
        Some(load) => load(),
        None => embedded_table(),
    })
}

/// Runs `f` with lookups that never run the loader, for diagnostics that must not reach the
/// network: they use the table already loaded, else the embedded one.
pub fn without_loading<T>(f: impl FnOnce() -> T) -> T {
    let before = NO_LOAD.with(|n| n.replace(true));
    let out = f();
    NO_LOAD.with(|n| n.set(before));
    out
}

/// The price of `model` from the process's table; see [`Catalog::price`].
pub fn price(model: &str) -> Option<(&'static Price, Basis)> {
    table().catalog.price(model)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn priced(model: &str) -> Option<(&str, Basis)> {
        price(model).map(|(p, basis)| (p.prefix.as_str(), basis))
    }
    #[test]
    fn exact_rows_win_by_longest_prefix_of_the_same_version() {
        assert_eq!(
            priced("muse-spark-1.3-contributor-trial"),
            Some(("muse-spark-1.3-contributor", Basis::Exact))
        );
        assert_eq!(
            priced("claude-opus-5-5-20261101"),
            Some(("claude-opus-5-5", Basis::Exact)),
            "a date suffix is the same version"
        );
        assert_eq!(priced("grok-4.7-build"), Some(("grok-4.7", Basis::Exact)));
        assert_eq!(priced("unknown"), None);
    }
    #[test]
    fn a_new_version_of_a_known_family_takes_its_newest_older_row() {
        // A shorter version's row ("claude-opus-5") is not the price of a later point release.
        assert_eq!(
            priced("claude-opus-5-6"),
            Some(("claude-opus-5-5", Basis::Family))
        );
        assert_eq!(
            priced("claude-fable-5-3[1m]"),
            Some(("claude-fable-5-2", Basis::Family))
        );
        assert_eq!(priced("gpt-6.3-sol"), Some(("gpt-6.2-sol", Basis::Family)));
        assert_eq!(
            priced("muse-spark-1.4-contributor"),
            Some(("muse-spark-1.3-contributor", Basis::Family)),
            "the most specific suffix first"
        );
        assert_eq!(priced("gpt-7-nova"), None, "an unknown family");
        assert_eq!(priced("claude-opus-3"), None, "older than every row");
    }
    fn table(models: &str) -> Result<Catalog, String> {
        Catalog::parse(
            format!(r#"{{"version":1,"checked":"2026-12-08","models":[{models}]}}"#).as_bytes(),
        )
    }
    const ROW: &str = r#"{"match":"gemini-4-argon","input":3,"output":18,"cacheRead":0.3,"cacheWrite5m":3,"cacheWrite1h":3}"#;
    #[test]
    fn a_fetched_table_prices_by_the_same_rules() {
        let c = table(&format!(
            "{ROW},{}",
            ROW.replace("4-argon", "4.1-argon").replace(":3,", ":4,")
        ))
        .unwrap();
        let (p, basis) = c.price("gemini-4.1-argon-preview").unwrap();
        assert_eq!(
            (p.prefix.as_str(), p.input, basis),
            ("gemini-4.1-argon", 4.0, Basis::Exact)
        );
        let (p, basis) = c.price("gemini-4.2-argon").unwrap();
        assert_eq!(
            (p.prefix.as_str(), basis),
            ("gemini-4.1-argon", Basis::Family)
        );
        assert!(
            c.price("claude-opus-5-5").is_none(),
            "only the fetched rows price"
        );
        assert_eq!(c.checked().to_string(), "2026-12-08");
    }
    #[test]
    fn broken_tables_are_refused() {
        let refused = |doc: &str| Catalog::parse(doc.as_bytes()).unwrap_err();
        assert!(
            refused(&format!(
                r#"{{"version":2,"checked":"2026-12-08","models":[{ROW}]}}"#
            ))
            .contains("format version 2")
        );
        assert!(
            refused(&format!(
                r#"{{"version":1,"checked":"Dec 8","models":[{ROW}]}}"#
            ))
            .contains("checked")
        );
        assert!(refused(r#"{"version":1,"checked":"2026-12-08","models":[]}"#).contains("0 rows"));
        assert!(refused("<html>").contains("not a price table"));
        assert!(
            table(&ROW.replace(":18,", ":-1,"))
                .unwrap_err()
                .contains("rate outside")
        );
        assert!(
            table(&ROW.replace(":18,", ":1e9,"))
                .unwrap_err()
                .contains("rate outside")
        );
        assert!(
            table(&format!("{ROW},{ROW}"))
                .unwrap_err()
                .contains("repeated")
        );
        assert!(
            table(&ROW.replace("gemini-4-argon", ""))
                .unwrap_err()
                .contains("empty")
        );
        assert!(
            table(&ROW.replace(r#""input":3,"#, "")).is_err(),
            "a missing rate"
        );
        let long = ROW.replace(
            '}',
            r#","longPrompt":{"aboveInputTokens":1,"multiplier":0}}"#,
        );
        assert!(table(&long).unwrap_err().contains("multiplier"));
    }
    #[test]
    fn unknown_keys_are_ignored_for_later_additions() {
        let row = ROW.replace('}', r#","batch":0.5}"#);
        assert!(
            Catalog::parse(
                format!(r#"{{"version":1,"checked":"2026-12-08","note":"x","models":[{row}]}}"#)
                    .as_bytes()
            )
            .is_ok()
        );
    }
}

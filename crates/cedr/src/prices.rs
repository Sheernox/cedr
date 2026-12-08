//! The runtime price table (docs/monitor.md, Pricing): fetched from the repository's `main` branch
//! at most daily, cached under `$XDG_CACHE_HOME/cedr`, and never in the way of a command. Any
//! failure falls back to the last good cache, then to the table built into the binary.

use cedr_monitor::pricing::{Catalog, MAX_BYTES, Source, Table};
use chrono::{DateTime, Duration as Age, Utc};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The published table. Old releases fetch this path, so the file must stay at it.
const URL: &str =
    "https://raw.githubusercontent.com/Sheernox/cedr/main/crates/cedr-monitor/prices.json";
/// How long a fetched table is used before it is checked again.
const TTL: Age = Age::hours(24);
/// How long after a failed fetch the next one is tried, so an offline machine pays the timeout
/// at most hourly.
const RETRY: Age = Age::hours(1);
/// A fetch happens inside a pricing command, so it gets a short deadline and no retries.
const TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const OPT_OUT: &str = "CEDR_NO_PRICE_FETCH";

/// Makes the first price lookup in this process load the runtime table.
pub(crate) fn install() {
    cedr_monitor::pricing::set_loader(load);
}

fn load() -> Table {
    if crate::settings::env_set(OPT_OUT) {
        return embedded(None);
    }
    resolve(Utc::now(), &cache_path(), |etag| {
        let url = match std::env::var("CEDR_PRICES_URL") {
            Ok(url) if !url.is_empty() => crate::net::checked_base(&url)?,
            _ => URL.to_string(),
        };
        fetch(&url, etag)
    })
}

pub(crate) fn cache_path() -> PathBuf {
    cedr_route::config::xdg_dir("XDG_CACHE_HOME", ".cache")
        .join("cedr")
        .join("prices.json")
}

/// A reply to a fetch; `NotModified` answers a request that sent the cached ETag.
pub(crate) enum Reply {
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
    NotModified,
}

fn fetch(url: &str, etag: Option<&str>) -> Result<Reply, String> {
    let client = crate::net::client(TIMEOUT)?;
    let mut request = client.get(url);
    if let Some(etag) = etag {
        request = request.header(reqwest::header::IF_NONE_MATCH, etag);
    }
    let response = request.send().map_err(crate::net::error)?;
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(Reply::NotModified);
    }
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let mut bytes = Vec::new();
    response
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(Reply::Body { bytes, etag })
}

/// The cache file: when the table was last confirmed current, the last failed attempt and its
/// error, the ETag to revalidate with, and the table itself (absent until a fetch succeeds).
#[derive(Default)]
struct Cache {
    checked_at: Option<DateTime<Utc>>,
    tried_at: Option<DateTime<Utc>>,
    error: Option<String>,
    etag: Option<String>,
    table: Option<Value>,
}

impl Cache {
    fn read(path: &Path) -> Cache {
        let Some(v) = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            return Cache::default();
        };
        let time = |k: &str| {
            v[k].as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.with_timezone(&Utc))
        };
        let text = |k: &str| v[k].as_str().map(str::to_string);
        Cache {
            checked_at: time("checkedAt"),
            tried_at: time("triedAt"),
            error: text("error"),
            etag: text("etag"),
            table: Some(v["table"].clone()).filter(|t| t.is_object()),
        }
    }

    /// The cached table, when it is still valid by this build's rules.
    fn catalog(&self) -> Option<Catalog> {
        let bytes = serde_json::to_vec(self.table.as_ref()?).ok()?;
        Catalog::parse(&bytes).ok()
    }

    /// Written to a temporary file and renamed, so a reader never sees half a cache. A cache that
    /// cannot be written only costs a fetch next time.
    fn write(&self, path: &Path) {
        let time = |t: Option<DateTime<Utc>>| t.map(|t| t.to_rfc3339());
        let body = json!({
            "checkedAt": time(self.checked_at),
            "triedAt": time(self.tried_at),
            "error": self.error,
            "etag": self.etag,
            "table": self.table,
        });
        let Some(dir) = path.parent() else { return };
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        if std::fs::write(&tmp, body.to_string()).is_ok() && std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

fn embedded(warning: Option<String>) -> Table {
    Table {
        catalog: Catalog::embedded(),
        source: Source::Embedded,
        warning,
    }
}

/// The table to price with: a cache confirmed within the TTL, else what a fetch returns, else the
/// last good cache, else the embedded table. A table older (by `checked`) than the embedded one
/// loses to it, so a long-offline cache never undoes a newer release. A refused or failed fetch
/// never replaces a good cached table; it only records the attempt.
pub(crate) fn resolve(
    now: DateTime<Utc>,
    path: &Path,
    get: impl FnOnce(Option<&str>) -> Result<Reply, String>,
) -> Table {
    let mut cache = Cache::read(path);
    let cached = cache.catalog();
    let within = |t: Option<DateTime<Utc>>, age: Age| t.is_some_and(|t| t <= now && now - t < age);
    let (catalog, source, warning) = if cached.is_some()
        && (within(cache.checked_at, TTL) || within(cache.tried_at, RETRY))
        || cached.is_none() && within(cache.tried_at, RETRY)
    {
        let at = cache.checked_at.unwrap_or(now);
        (cached, Source::Cached { at }, None)
    } else {
        let etag = cached.as_ref().and(cache.etag.clone());
        let outcome = get(etag.as_deref()).and_then(|reply| match reply {
            Reply::NotModified => cached
                .as_ref()
                .map(|_| None)
                .ok_or_else(|| "HTTP 304 without a cached table".to_string()),
            Reply::Body { bytes, etag } => {
                let catalog =
                    Catalog::parse(&bytes).map_err(|e| format!("refused the table: {e}"))?;
                let table = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                Ok(Some((catalog, table, etag)))
            }
        });
        match outcome {
            Ok(fresh) => {
                cache.checked_at = Some(now);
                cache.tried_at = None;
                cache.error = None;
                let catalog = match fresh {
                    Some((catalog, table, etag)) => {
                        cache.table = Some(table);
                        cache.etag = etag;
                        Some(catalog)
                    }
                    None => cached,
                };
                cache.write(path);
                (catalog, Source::Fetched, None)
            }
            Err(e) => {
                let warning = format!("price table fetch failed: {e}");
                cache.tried_at = Some(now);
                cache.error = Some(warning.clone());
                cache.write(path);
                let at = cache.checked_at.unwrap_or(now);
                (cached, Source::Cached { at }, Some(warning))
            }
        }
    };
    let built_in = Catalog::embedded();
    match catalog {
        Some(catalog) if catalog.checked() >= built_in.checked() => Table {
            catalog,
            source,
            warning,
        },
        _ => Table {
            catalog: built_in,
            source: Source::Embedded,
            warning,
        },
    }
}

/// `monitor.prices` for doctor, from the cache file alone: doctor never fetches.
pub(crate) fn doctor_status() -> (&'static str, String, &'static str) {
    const FIX: &str = "Check the network; a priced command fetches again within the hour";
    let built_in = Catalog::embedded().checked();
    if crate::settings::env_set(OPT_OUT) {
        return (
            "ok",
            format!("built-in table checked {built_in}; fetching is off ({OPT_OUT})"),
            "",
        );
    }
    let path = cache_path();
    let cache = Cache::read(&path);
    let stamp = |t: DateTime<Utc>| t.format("%Y-%m-%d %H:%M UTC").to_string();
    let base = match (cache.catalog(), cache.checked_at) {
        (Some(c), Some(at)) if c.checked() >= built_in => format!(
            "fetched table checked {}, last fetched {} ({})",
            c.checked(),
            stamp(at),
            path.display()
        ),
        (Some(c), _) => format!(
            "built-in table checked {built_in}; the cached one is older ({})",
            c.checked()
        ),
        _ => format!("built-in table checked {built_in}; no table fetched yet"),
    };
    match cache.error {
        Some(e) => ("warn", format!("{base}; {e}"), FIX),
        None => ("ok", base, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(checked: &str, input: f64) -> Vec<u8> {
        format!(
            r#"{{"version":1,"checked":"{checked}","models":[{{"match":"test-model-1","input":{input},"output":1,"cacheRead":0,"cacheWrite5m":0,"cacheWrite1h":0}}]}}"#
        )
        .into_bytes()
    }
    fn body(bytes: Vec<u8>) -> Result<Reply, String> {
        Ok(Reply::Body {
            bytes,
            etag: Some("\"v1\"".into()),
        })
    }
    fn input(t: &Table) -> Option<f64> {
        t.catalog.price("test-model-1").map(|(p, _)| p.input)
    }
    fn at(h: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2099-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
            + Age::hours(h)
    }
    const NEW: &str = "2099-01-01";

    #[test]
    fn falls_back_from_fetch_to_cache_to_embedded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prices.json");
        let t = resolve(at(0), &path, |_| Err("offline".into()));
        assert_eq!((t.source, input(&t)), (Source::Embedded, None));
        assert!(t.warning.unwrap().contains("offline"));
        // The failure is recorded, so the next command within the hour does not try again.
        let t = resolve(at(0) + Age::minutes(30), &path, |_| panic!("no fetch"));
        assert_eq!(t.source, Source::Embedded);

        let t = resolve(at(2), &path, |etag| {
            assert_eq!(etag, None, "no table to revalidate yet");
            body(doc(NEW, 7.0))
        });
        assert_eq!(
            (t.source, input(&t), t.warning),
            (Source::Fetched, Some(7.0), None)
        );

        let t = resolve(at(30), &path, |_| Err("offline".into()));
        assert_eq!(t.source, Source::Cached { at: at(2) });
        assert_eq!(
            input(&t),
            Some(7.0),
            "the stale cache beats the embedded table"
        );
        assert!(t.warning.is_some());
    }

    #[test]
    fn a_bad_payload_never_replaces_a_good_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prices.json");
        resolve(at(0), &path, |_| body(doc(NEW, 7.0)));
        let version_2 = String::from_utf8(doc(NEW, 7.0))
            .unwrap()
            .replace(r#""version":1"#, r#""version":2"#);
        for (h, bad) in [
            (25, doc(NEW, -1.0)),
            (27, b"<html>".to_vec()),
            (29, version_2.into_bytes()),
        ] {
            let t = resolve(at(h), &path, |_| body(bad.clone()));
            assert_eq!(input(&t), Some(7.0));
            assert!(t.warning.unwrap().contains("refused the table"));
        }
        assert!(Cache::read(&path).catalog().is_some());
    }

    #[test]
    fn the_ttl_decides_between_cache_and_revalidation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prices.json");
        resolve(at(0), &path, |_| body(doc(NEW, 7.0)));
        let t = resolve(at(23), &path, |_| panic!("fresh cache"));
        assert_eq!(t.source, Source::Cached { at: at(0) });
        let t = resolve(at(25), &path, |etag| {
            assert_eq!(etag, Some("\"v1\""));
            Ok(Reply::NotModified)
        });
        assert_eq!((t.source, input(&t)), (Source::Fetched, Some(7.0)));
        // A 304 restarts the TTL.
        let t = resolve(at(48), &path, |_| panic!("revalidated at 25h"));
        assert_eq!(t.source, Source::Cached { at: at(25) });
        // A cache stamped in the future is not trusted as fresh.
        let t = resolve(at(-10), &path, |_| body(doc(NEW, 8.0)));
        assert_eq!(input(&t), Some(8.0));
    }

    #[test]
    fn an_older_fetched_table_loses_to_the_embedded_one() {
        let dir = tempfile::tempdir().unwrap();
        let t = resolve(at(0), &dir.path().join("prices.json"), |_| {
            body(doc("2000-01-01", 7.0))
        });
        assert_eq!((t.source, input(&t)), (Source::Embedded, None));
    }
}

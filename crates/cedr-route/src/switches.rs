//! Whole products switched off, on this machine or for the organization (docs/switches.md).
//!
//! A product is on unless one of them says off, so switching it on in one place never overrides the
//! other. This machine's choice lives in `cli.toml`. The organization's comes from the app and is
//! read again when a command that depends on it runs: a cached "on" from yesterday would start the
//! very council someone switched off this morning.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{Sync, xdg_dir};
use crate::error::{Error, Result, io_err, parse_err};

/// How long a read of the organization's switches counts, whether or not it succeeded.
const FRESH: chrono::Duration = chrono::Duration::seconds(60);
/// The longest a pick waits for the app before it goes by what it last heard.
const TIMEOUT: Duration = Duration::from_secs(2);

/// The products agents start by themselves, or that spend money when they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Product {
    Route,
    Council,
    Compare,
    Bench,
}

impl Product {
    pub const ALL: [Product; 4] = [
        Product::Route,
        Product::Council,
        Product::Compare,
        Product::Bench,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Product::Route => "route",
            Product::Council => "council",
            Product::Compare => "compare",
            Product::Bench => "bench",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Product::Route => "Route",
            Product::Council => "Council",
            Product::Compare => "Compare",
            Product::Bench => "Bench",
        }
    }

    fn parse(name: &str) -> Option<Product> {
        Product::ALL.into_iter().find(|p| p.as_str() == name)
    }
}

/// What is switched off, and where.
#[derive(Debug, Clone, Default)]
pub struct Switches {
    pub machine: BTreeSet<Product>,
    /// The organization `[sync]` names and what it has off; none without `[sync]`.
    pub org: Option<(String, BTreeSet<Product>)>,
}

impl Switches {
    pub fn is_off(&self, product: Product) -> bool {
        self.machine.contains(&product) || self.org_off(product).is_some()
    }

    /// The organization that has the product off.
    pub fn org_off(&self, product: Product) -> Option<&str> {
        self.org
            .as_ref()
            .filter(|(_, off)| off.contains(&product))
            .map(|(org, _)| org.as_str())
    }

    /// Why the product does nothing, or none while it is on. It names no command that switches the
    /// product back on: an agent reads this, and that choice is the person's.
    pub fn reason(&self, product: Product) -> Option<String> {
        let mut places = Vec::new();
        if self.machine.contains(&product) {
            places.push("on this machine".to_string());
        }
        if let Some(org) = self.org_off(product) {
            places.push(format!("for {org}"));
        }
        (!places.is_empty()).then(|| {
            format!(
                "{} is switched off {}",
                product.title(),
                places.join(" and ")
            )
        })
    }
}

/// The file `cedr switch` writes: `[switches]` in the CLI's own settings.
pub fn machine_path() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config")
        .join("cedr")
        .join("cli.toml")
}

/// This machine's switches. A file that cannot be read is an error, since going on would run what the
/// person may have switched off. A product this version does not know is left to the one that does.
fn read_machine(path: &Path) -> Result<BTreeSet<Product>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(e) => return Err(io_err(path)(e)),
    };
    let doc: toml::Table = toml::from_str(&text).map_err(|e| parse_err(path, e.message()))?;
    let Some(section) = doc.get("switches") else {
        return Ok(BTreeSet::new());
    };
    let section = section
        .as_table()
        .ok_or_else(|| parse_err(path, "switches must be a table"))?;
    let mut off = BTreeSet::new();
    for (name, value) in section {
        let on = value
            .as_bool()
            .ok_or_else(|| parse_err(path, format!("switches.{name} must be true or false")))?;
        if let (Some(product), false) = (Product::parse(name), on) {
            off.insert(product);
        }
    }
    Ok(off)
}

/// The last answer from the app, for the org and URL it came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Cached {
    org: String,
    url: String,
    off: Vec<String>,
    /// When the app was last asked, answered or not.
    asked: String,
}

impl Cached {
    fn read(path: &Path, sync: &Sync) -> Option<Cached> {
        let cached: Cached = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        (cached.org == sync.org && cached.url == sync.url()).then_some(cached)
    }

    fn due(&self, now: DateTime<Utc>) -> bool {
        DateTime::parse_from_rfc3339(&self.asked).map_or(true, |at| {
            let age = now - at.with_timezone(&Utc);
            // A time ahead of the clock means the clock moved back.
            age >= FRESH || age < -FRESH
        })
    }

    fn write(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io_err(dir))?;
        }
        // MCP calls run side by side in one process, so each write needs a file of its own.
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let write = WRITES.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("tmp.{}.{write}", std::process::id()));
        std::fs::write(
            &tmp,
            serde_json::to_string(self).expect("switches serialize"),
        )
        .map_err(io_err(&tmp))?;
        std::fs::rename(&tmp, path).map_err(io_err(path))
    }

    fn products(&self) -> BTreeSet<Product> {
        self.off.iter().filter_map(|p| Product::parse(p)).collect()
    }
}

fn cache_path() -> PathBuf {
    xdg_dir("XDG_STATE_HOME", ".local/state")
        .join("cedr")
        .join("org-switches.json")
}

/// When to ask the app for the organization's switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// When the last answer is a minute old, and never with `[sync] auto = false`.
    WhenDue,
    /// Now: the person asked.
    Now,
    /// Not at all, for commands that promise to stay off the network.
    Never,
}

/// Every switch that applies here, and a warning when the app could not be asked. An unanswered
/// request keeps the last answer and is not repeated for a minute, so an offline machine still picks.
pub fn load(sync: Option<&Sync>, ask: Ask) -> Result<(Switches, Option<String>)> {
    let machine = read_machine(&machine_path())?;
    let Some(sync) = sync else {
        return Ok((Switches { machine, org: None }, None));
    };
    let path = cache_path();
    let now = Utc::now();
    let mut cached = Cached::read(&path, sync);
    let wanted = match ask {
        Ask::Now => true,
        Ask::Never => false,
        Ask::WhenDue => sync.auto && cached.as_ref().is_none_or(|c| c.due(now)),
    };
    let mut warning = None;
    if wanted && let Ok(key) = crate::sync::api_key() {
        let known = cached.take().map(|c| c.off).unwrap_or_default();
        let off = match crate::sync::get_switches(sync, &key, TIMEOUT) {
            Ok(off) => off.unwrap_or_default(),
            Err(e) => {
                warning = Some(format!(
                    "{}'s switches were not read, so the last known ones apply: {e}",
                    sync.org
                ));
                known
            }
        };
        let answer = Cached {
            org: sync.org.clone(),
            url: sync.url().to_string(),
            off,
            asked: now.to_rfc3339_opts(SecondsFormat::Secs, true),
        };
        answer.write(&path)?;
        cached = Some(answer);
    }
    let off = cached.map(|c| c.products()).unwrap_or_default();
    Ok((
        Switches {
            machine,
            org: Some((sync.org.clone(), off)),
        },
        warning,
    ))
}

/// Refuses a run that would spend money while its product is off. Without a routes file there is no
/// organization to ask, and only this machine's switches apply; the same goes, with a warning, for
/// one that cannot be read, since a run needs nothing else from it.
pub fn check_run(product: Product) -> Result<()> {
    let sync = match crate::config::machine_path(None) {
        Ok(path) => match crate::config::load_local(&path) {
            Ok(config) => config.sync,
            Err(e) => {
                eprintln!("cedr: only this machine's switches were checked: {e}");
                None
            }
        },
        Err(_) => None,
    };
    let (switches, warning) = load(sync.as_ref(), Ask::WhenDue)?;
    if let Some(w) = warning {
        eprintln!("cedr: {w}");
    }
    match switches.reason(product) {
        Some(reason) => Err(Error::Usage(format!("{reason}, so nothing was started"))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(text: &str) -> Result<BTreeSet<Product>> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.toml");
        std::fs::write(&path, text).unwrap();
        read_machine(&path)
    }

    #[test]
    fn a_machine_file_switches_off_only_what_it_says_and_a_broken_one_is_an_error() {
        let off = machine(
            "telemetry = false\n[switches]\ncouncil = false\nroute = true\nfuture = false\n",
        );
        assert_eq!(off.unwrap(), BTreeSet::from([Product::Council]));
        assert!(machine("telemetry = true\n").unwrap().is_empty());
        for broken in [
            "switches = 1\n",
            "[switches]\ncouncil = \"off\"\n",
            "[switches\n",
        ] {
            assert!(machine(broken).is_err(), "{broken}");
        }
    }

    #[test]
    fn the_reason_names_every_place_that_has_it_off() {
        let s = Switches {
            machine: BTreeSet::from([Product::Council]),
            org: Some((
                "acme".into(),
                BTreeSet::from([Product::Council, Product::Route]),
            )),
        };
        assert_eq!(
            s.reason(Product::Council).unwrap(),
            "Council is switched off on this machine and for acme"
        );
        assert_eq!(
            s.reason(Product::Route).unwrap(),
            "Route is switched off for acme"
        );
        assert_eq!(s.reason(Product::Bench), None);
    }

    #[test]
    fn an_answer_is_asked_again_after_a_minute_or_a_clock_change() {
        let now = Utc::now();
        let asked = |ago: i64| Cached {
            org: "acme".into(),
            url: String::new(),
            off: Vec::new(),
            asked: (now - chrono::Duration::seconds(ago)).to_rfc3339(),
        };
        assert!(!asked(30).due(now));
        assert!(asked(61).due(now));
        assert!(asked(-3600).due(now));
    }

    #[test]
    fn answers_written_side_by_side_never_fail_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("org-switches.json");
        let answer = Cached {
            org: "acme".into(),
            url: "https://api.example/v1".into(),
            off: vec!["council".into()],
            asked: "2026-12-25T00:00:00Z".into(),
        };
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| (0..50).for_each(|_| answer.write(&path).unwrap()));
            }
        });
        let kept: Cached = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(kept.products(), BTreeSet::from([Product::Council]));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

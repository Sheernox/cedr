//! Plan-window projection uses elapsed wall time, never a fabricated usage rate.
use crate::{Result, store::Store};
use chrono::Utc;
use serde_json::{Value, json};
use std::path::PathBuf;
pub fn project(mut v: Value, now: i64) -> Value {
    let used = v["percent"].as_f64();
    let reset = v["resetsAt"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp());
    let minutes = v["windowMinutes"].as_f64();
    let elapsed = reset
        .zip(minutes)
        .filter(|(_, m)| *m > 0.0)
        .map(|(r, m)| ((now as f64 - r as f64 + m * 60.0) / (m * 60.0)).clamp(0.0, 1.0));
    let projection = used
        .zip(elapsed)
        .filter(|(u, e)| *u > 0.0 && *e >= 0.03 && reset.is_some_and(|r| r > now))
        .map(|(u, e)| u / e);
    let outlook = match (used, elapsed, projection) {
        (Some(u), _, _) if u >= 100.0 => "at limit",
        (Some(0.0), _, _) => "idle",
        (_, _, Some(p)) if p >= 100.0 => "limit risk",
        (_, _, Some(p)) if p >= 70.0 => "tight",
        (_, _, Some(_)) => "on track",
        (Some(_), Some(e), _) if e < 0.03 => "early",
        _ => "unknown",
    };
    let runout = used
        .zip(elapsed)
        .zip(minutes)
        .zip(reset)
        .filter(|(((u, e), _), r)| *u > 0.0 && *e >= 0.03 && *r > now)
        .and_then(|(((u, e), m), r)| {
            let at = r as f64 - m * 60.0 + m * 60.0 * e * 100.0 / u;
            (at < r as f64).then(|| crate::report::stamp(at as i64))
        });
    v["elapsedShare"] = json!(elapsed);
    v["projectedPercent"] = json!(projection);
    v["runsOutAt"] = json!(runout);
    v["outlook"] = json!(outlook);
    v
}
/// Stores each plan's current readings: what T3 Code last read for the plans it runs first, then
/// each vendor's own reader for the plans T3 Code gave no current reading.
pub fn refresh(db: &Store) -> Vec<String> {
    let (t3, errors) = refresh_cached(db);
    refresh_rest(db, errors, &|h| from_t3(&t3, h))
}

/// T3 Code's default instance ids, under the harness names Monitor reports.
const T3_DEFAULTS: [(&str, &str); 5] = [
    ("claude", "claudeAgent"),
    ("codex", "codex"),
    ("muse", "muse"),
    ("grok", "grok"),
    ("antigravity", "antigravity"),
];

/// This machine's routes, which name the plans it has beyond one per vendor. None without a routes
/// file; one that cannot be loaded is a warning, and Monitor reads the defaults alone.
fn machine_routes(errors: &mut Vec<String>) -> Option<cedr_route::config::Config> {
    let path = cedr_route::config::machine_path(None).ok()?;
    match cedr_route::config::load(&path) {
        Ok(loaded) => Some(loaded.config),
        Err(e) => {
            errors.push(format!(
                "routes not read, so only each vendor's default plan is: {e}"
            ));
            None
        }
    }
}

/// The T3 Code instances to read, as (harness, instance): the defaults, with a route harness's own
/// `t3` id in place of its default, then every other plan harness in the routes under its id, read
/// from its `t3` id (default the harness id), as Route reads it. An instance is read once, under
/// the first harness to claim it, so a setup with one plan per vendor reads exactly the defaults.
fn t3_instances(routes: Option<&cedr_route::config::Config>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = T3_DEFAULTS
        .iter()
        .map(|(h, i)| {
            let own = routes
                .and_then(|c| c.harnesses.get(*h))
                .and_then(|c| c.t3.as_deref());
            (h.to_string(), own.unwrap_or(i).to_string())
        })
        .collect();
    let plans = routes
        .into_iter()
        .flat_map(|c| &c.harnesses)
        .filter(|(id, h)| {
            h.billing == cedr_route::config::Billing::Plan
                && !T3_DEFAULTS.iter().any(|(d, _)| d == id)
        });
    for (id, h) in plans {
        let instance = h.t3.as_deref().unwrap_or(id);
        if !out.iter().any(|(_, i)| i == instance) {
            out.push((id.clone(), instance.to_string()));
        }
    }
    out
}

/// Pairs Claude harnesses with their usage cache files for the fallback to T3 Code readings.
/// Include the default `claude` plan beside explicit accounts even if no source names it.
fn claude_plans(routes: Option<&cedr_route::config::Config>) -> Vec<(String, Option<PathBuf>)> {
    let mut sources: Vec<(String, Option<&std::path::Path>)> = routes
        .into_iter()
        .flat_map(|c| &c.readings)
        .filter_map(|s| match s {
            cedr_route::config::ReadingsSource::ClaudeStatusline {
                harness,
                config_dir,
            } => Some((harness.clone(), config_dir.as_deref())),
            _ => None,
        })
        .collect();
    if sources.iter().all(|(h, d)| h != "claude" && d.is_some()) {
        sources.push(("claude".into(), None));
    }
    let dirs: Vec<_> = sources.iter().map(|(_, d)| *d).collect();
    sources
        .iter()
        .map(|(h, _)| h.clone())
        .zip(cedr_route::readers::claude_cache_files(&dirs))
        .collect()
}

/// Updates the store using only cached sources, without contacting agents or vendors.
pub fn refresh_cached(db: &Store) -> (Value, Vec<String>) {
    let mut errors = vec![];
    let routes = machine_routes(&mut errors);
    let instances = t3_instances(routes.as_ref());
    let harnesses: Vec<cedr_route::readers::T3Harness> = instances
        .iter()
        .map(|(harness, instance)| cedr_route::readers::T3Harness {
            harness,
            instance,
            effort_option: None,
        })
        .collect();
    let (t3, warnings) =
        cedr_route::readers::t3(&cedr_route::t3::caches(), &harnesses, Utc::now(), |_| 600);
    errors.extend(warnings);
    if db.readings(&t3).is_err() {
        errors.push("cannot save T3 Code readings".into());
    }
    for (harness, cache) in claude_plans(routes.as_ref()) {
        if !from_t3(&t3, &harness) {
            claude(db, &harness, cache.as_deref(), &mut errors);
        }
    }
    (t3, errors)
}

/// Stores a Claude plan's status line capture and its usage cache, each as its own reading.
fn claude(db: &Store, harness: &str, cache: Option<&std::path::Path>, errors: &mut Vec<String>) {
    let path = cedr_route::readers::statusline_path(harness);
    if let Ok(b) = std::fs::read(path) {
        match serde_json::from_slice::<Value>(&b) {
            Ok(v) => {
                if db.readings(&v).is_err() {
                    errors.push(format!("cannot save {harness} readings"));
                }
            }
            Err(_) => errors.push(format!("invalid {harness} capture")),
        }
    }
    // Hosts that run Claude Code through its SDK have no status line, only its own usage cache.
    let Some(cache) = cache else { return };
    match cedr_route::readers::claude_usage(harness, cache) {
        Ok(Some(v)) => {
            if db.readings(&v).is_err() {
                errors.push(format!("cannot save {harness} readings"));
            }
        }
        Ok(None) => {}
        Err(_) => errors.push(format!("{harness}: Claude Code's usage cache unreadable")),
    }
}

fn from_t3(t3: &Value, harness: &str) -> bool {
    t3["harnesses"]
        .as_array()
        .is_some_and(|entries| entries.iter().any(|e| e["harness"] == harness))
}

/// The vendor readers for Codex, Muse and Grok, for those T3 Code did not cover.
fn refresh_rest(
    db: &Store,
    mut errors: Vec<String>,
    from_t3: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    for (h, command, reader) in [
        (
            "codex",
            "codex",
            cedr_route::readers::codex
                as fn(&str, std::time::Duration) -> std::result::Result<Value, String>,
        ),
        ("muse", "muse", cedr_route::readers::muse),
        ("grok", "grok", cedr_route::readers::grok),
    ] {
        if from_t3(h) {
            continue;
        }
        let installed = std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|p| p.join(command).is_file()));
        if !installed {
            continue;
        }
        match reader(h, std::time::Duration::from_secs(10)) {
            Ok(v) => {
                if db.readings(&v).is_err() {
                    errors.push(format!("cannot store {h} readings"));
                }
            }
            Err(_) => errors.push(format!("{h} readings unavailable")),
        }
    }
    errors
}
pub fn report(db: &Store) -> Result<Value> {
    let mut q=db.db.prepare("SELECT data FROM readings r WHERE at=(SELECT max(at) FROM readings x WHERE x.harness=r.harness AND x.window=r.window) ORDER BY harness,window")?;
    let rows = q
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|r| {
            let mut v = project(serde_json::from_str(&r?)?, Utc::now().timestamp());
            v["burnPerHour"] = json!(burn(&history(db, &v)?));
            Ok(v)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!(rows))
}

fn resets_at(v: &Value) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(v["resetsAt"].as_str()?).ok()
}

/// A window's recent readings, newest first.
fn history(db: &Store, row: &Value) -> Result<Vec<Value>> {
    let mut q = db.db.prepare_cached(
        "SELECT data FROM readings WHERE harness=? AND window=? ORDER BY at DESC LIMIT 400",
    )?;
    q.query_map(
        rusqlite::params![row["harness"].as_str(), row["window"].as_str()],
        |r| r.get::<_, String>(0),
    )?
    .map(|r| Ok(serde_json::from_str(&r?)?))
    .collect()
}

/// Percentage points an hour, measured between the readings of the hour up to the newest one. None
/// when they span under five minutes: a rate from two close readings says nothing. The walk back
/// stops where the window reset in between: use was higher, or the older reading's reset time has
/// passed. Reset times are not compared with each other, since some vendors' move by seconds.
fn burn(newest_first: &[Value]) -> Option<f64> {
    let point = |v: &Value| {
        let at = chrono::DateTime::parse_from_rfc3339(v["at"].as_str()?).ok()?;
        Some((at.timestamp(), v["percent"].as_f64()?))
    };
    let newest = point(newest_first.first()?)?;
    let mut oldest = newest;
    for v in &newest_first[1..] {
        let Some((at, percent)) = point(v) else {
            break;
        };
        let reset = resets_at(v).is_some_and(|t| t.timestamp() <= newest.0);
        if newest.0 - at > 3600 || percent > oldest.1 || reset {
            break;
        }
        oldest = (at, percent);
    }
    let seconds = newest.0 - oldest.0;
    (seconds >= 300).then(|| (newest.1 - oldest.1) * 3600.0 / seconds as f64)
}

/// Decides when `cedr monitor limits --watch --notify` speaks: once as a window reaches 90%, once
/// at its limit, and again only after it reset.
#[derive(Default)]
pub struct Alerts(std::collections::HashMap<(String, String), Told>);

/// The level last seen for a window, and when that cycle ends.
#[derive(Default)]
struct Told {
    level: u8,
    resets: Option<i64>,
}

/// One notification's text.
#[derive(Debug, PartialEq, Eq)]
pub struct Alert {
    pub title: String,
    pub body: String,
}

impl Alerts {
    pub fn due(&mut self, rows: &Value, now: i64) -> Vec<Alert> {
        let mut out = Vec::new();
        for r in rows.as_array().into_iter().flatten() {
            let (Some(harness), Some(window), Some(percent)) = (
                r["harness"].as_str(),
                r["window"].as_str(),
                r["percent"].as_f64(),
            ) else {
                continue;
            };
            let reset = resets_at(r);
            let level = match percent {
                // The reading is from before the reset.
                _ if reset.is_some_and(|t| t.timestamp() <= now) => 0,
                p if p >= 100.0 => 2,
                p if p >= 90.0 => 1,
                _ => 0,
            };
            let told = self
                .0
                .entry((harness.to_owned(), window.to_owned()))
                .or_default();
            // The cycle it spoke about is over, even if no low reading was seen in between.
            if told.resets.is_some_and(|t| t <= now) {
                told.level = 0;
            }
            if level > told.level {
                // Window ids can come from a feed.
                let plain = |s: &str| {
                    s.chars()
                        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
                        .take(64)
                        .collect::<String>()
                };
                let harness = plain(harness);
                out.push(Alert {
                    title: if level == 2 {
                        format!("{harness} is at its limit")
                    } else {
                        // Rounding up would call 99.6% the limit.
                        format!("{harness} is at {:.0}%", percent.floor())
                    },
                    body: match reset {
                        Some(t) => format!(
                            "{} resets {}",
                            plain(window),
                            t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
                        ),
                        None => plain(window),
                    },
                });
            }
            *told = Told {
                level,
                resets: reset.map(|t| t.timestamp()),
            };
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn burn_measures_one_window_cycle_over_at_most_an_hour() {
        let rows = |points: &[(i64, f64)]| -> Vec<Value> {
            points
                .iter()
                .map(|(minute, percent)| {
                    json!({"at": crate::report::stamp(1_800_000_000 + minute * 60), "percent": percent})
                })
                .collect()
        };
        // Older than an hour, so the first reading does not count.
        assert_eq!(burn(&rows(&[(90, 30.0), (60, 24.0), (0, 0.0)])), Some(12.0));
        // The window reset between 80% and 2%.
        assert_eq!(burn(&rows(&[(40, 6.0), (20, 2.0), (10, 80.0)])), Some(12.0));
        assert_eq!(burn(&rows(&[(30, 5.0), (0, 5.0)])), Some(0.0));
        assert_eq!(burn(&rows(&[(4, 9.0), (0, 1.0)])), None);
        assert_eq!(burn(&rows(&[(4, 9.0)])), None);
        assert_eq!(burn(&[]), None);
        // The new cycle already passed the old one's 10%.
        let mut reset = rows(&[(40, 20.0), (30, 18.0), (10, 10.0)]);
        reset[2]["resetsAt"] = json!(crate::report::stamp(1_800_000_000 + 20 * 60));
        assert_eq!(burn(&reset), Some(12.0));
    }
    #[test]
    fn alerts_fire_once_per_level_and_again_after_a_reset() {
        let mut alerts = Alerts::default();
        let mut titles = |percent: f64, reset: i64| {
            let rows = json!([{"harness": "codex", "window": "primary<b>", "percent": percent,
                "resetsAt": crate::report::stamp(reset)}]);
            let due = alerts.due(&rows, 1000);
            assert!(due.iter().all(|a| a.body.starts_with("primaryb resets ")));
            due.into_iter().map(|a| a.title).collect::<Vec<_>>()
        };
        assert!(titles(89.9, 2000).is_empty());
        assert_eq!(titles(90.0, 2000), ["codex is at 90%"]);
        assert!(titles(99.6, 2000).is_empty());
        assert_eq!(titles(100.0, 2000), ["codex is at its limit"]);
        assert!(titles(100.0, 2000).is_empty());
        // The same reading after its reset says nothing about the new window.
        assert!(titles(100.0, 1000).is_empty());
        assert_eq!(titles(95.0, 3000), ["codex is at 95%"]);
    }
    #[test]
    fn alerts_fire_again_when_the_next_cycle_is_already_high() {
        let mut alerts = Alerts::default();
        let mut count = |reset: i64, now: i64| {
            let rows = json!([{"harness": "codex", "window": "primary", "percent": 95,
                "resetsAt": crate::report::stamp(reset)}]);
            alerts.due(&rows, now).len()
        };
        assert_eq!(count(2000, 1000), 1);
        // The same cycle, whose reset time a vendor reports a second later.
        assert_eq!(count(2001, 1100), 0);
        assert_eq!(count(5000, 2100), 1);
    }
    #[test]
    fn boundaries() {
        let v = json!({"percent":50,"resetsAt":"1970-01-01T01:40:00Z","windowMinutes":100});
        assert_eq!(project(v.clone(), 100)["outlook"], "early");
        assert_eq!(project(v.clone(), 3000)["outlook"], "limit risk");
        assert_eq!(project(v.clone(), 4500)["outlook"], "on track");
        assert!(
            project(v.clone(), 3000)["runsOutAt"].is_null(),
            "run-out at reset is not exhaustion within the window"
        );
        let mut low = v.clone();
        low["percent"] = json!(4);
        assert!(project(low, 1800)["runsOutAt"].is_null());
        assert!(project(v, 2400)["runsOutAt"].is_string());
    }
}

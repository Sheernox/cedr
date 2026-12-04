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

/// The Claude plans to read without T3 Code, as (harness, Claude Code config file whose usage
/// cache it reads, if any): the routes' `claude-statusline` sources, plus `claude` with the config
/// this process sees while no source names `claude` and every source has its own `config_dir`,
/// so the default plan Monitor always read stays read beside other accounts.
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
        .map(|r| Ok(project(serde_json::from_str(&r?)?, Utc::now().timestamp())))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!(rows))
}
#[cfg(test)]
mod tests {
    use super::*;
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

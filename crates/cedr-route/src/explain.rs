//! `cedr route pools --explain`: which source each plan's reading came from and how old it is
//! (docs/route.md, Where a reading came from). It names kinds and ages only: no URL, command, path
//! or account, so the output can be shared.
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;

use crate::config::Billing;
use crate::pick::Context;
use crate::pool::{State, is_stale, model_windows, pool, window_state};
use crate::readings::{Served, SourceReport};

#[derive(Debug, Serialize)]
pub struct Explanation {
    /// The readings sources in config order, which is the order they win in.
    pub sources: Vec<SourceReport>,
    pub plans: Vec<PlanRow>,
}

#[derive(Debug, Serialize)]
pub struct PlanRow {
    pub harness: String,
    pub state: State,
    pub summary: String,
    /// The kind of the source that supplied the reading; null without one.
    pub source: Option<&'static str>,
    pub served: Option<Served>,
    pub fetched_at: Option<String>,
    pub age_seconds: Option<i64>,
    /// How old a reading may be before the plan is unknown.
    pub fresh_seconds: i64,
    /// The source reported that it could not read the plan.
    pub error: bool,
    pub windows: Vec<WindowRow>,
    /// Windows the config expects that the reading lacks.
    pub missing: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct WindowRow {
    pub window: String,
    /// The model family the window is limited to; null for a shared window.
    pub family: Option<String>,
    /// The part of the source that supplied it, when that has several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reader: Option<&'static str>,
    pub percent: Option<f64>,
    pub resets_at: Option<String>,
    pub fetched_at: Option<String>,
    pub age_seconds: Option<i64>,
    pub state: State,
    /// Why the window's state is unknown.
    pub reason: Option<&'static str>,
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl Context<'_> {
    pub fn explain(&self) -> Explanation {
        Explanation {
            sources: self.readings.sources.clone(),
            plans: self
                .config
                .harnesses
                .keys()
                .map(|h| self.explain_plan(h))
                .collect(),
        }
    }

    fn explain_plan(&self, harness: &str) -> PlanRow {
        let limits = self.config.limits(Some(harness), None);
        let p = pool(harness, "", self.readings, self.config, self.now);
        let entry = self.readings.entries.get(harness);
        let origin = self.readings.origins.get(harness);
        let families = model_windows(harness, self.readings, self.config);
        let age = |at: DateTime<Utc>| (self.now - at).num_seconds();
        let windows: Vec<WindowRow> = entry
            .into_iter()
            .flat_map(|e| e.windows.iter().map(move |w| (e, w)))
            .map(|(e, w)| {
                let at = w.fetched_at.or(e.fetched_at);
                let stale = at.is_none_or(|at| is_stale(at, self.now, &limits));
                let (state, reason) = window_state(w, stale, self.now, &limits);
                WindowRow {
                    window: w.id.clone(),
                    family: families
                        .iter()
                        .find(|(id, _)| *id == w.id)
                        .map(|(_, f)| f.to_string()),
                    reader: origin.and_then(|o| o.windows.get(&w.id).copied()),
                    percent: w.percent,
                    resets_at: w.resets_at.map(stamp),
                    fetched_at: at.map(stamp),
                    age_seconds: at.map(age),
                    state,
                    reason,
                }
            })
            .collect();
        let config = &self.config.harnesses[harness];
        let mut missing: Vec<String> = config
            .expect
            .iter()
            .map(String::as_str)
            .chain(families.iter().map(|(id, _)| *id))
            .filter(|id| {
                config.billing == Billing::Plan && !windows.iter().any(|w| w.window == *id)
            })
            .map(str::to_owned)
            .collect();
        missing.sort();
        missing.dedup();
        PlanRow {
            harness: harness.to_owned(),
            state: p.state,
            summary: p.summary,
            source: origin.map(|o| o.source),
            served: origin.map(|o| o.served),
            fetched_at: entry.and_then(|e| e.fetched_at).map(stamp),
            age_seconds: entry.and_then(|e| e.fetched_at).map(age),
            fresh_seconds: limits.fresh_seconds,
            error: entry.is_some_and(|e| e.error),
            windows,
            missing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::readings::{SourceResult, collect};
    use serde_json::json;

    #[test]
    fn names_the_winning_source_and_why_a_window_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let now = Utc::now();
        let ago = |s| stamp(now - chrono::Duration::seconds(s));
        let soon = stamp(now + chrono::Duration::hours(2));
        let write = |name: &str, doc: serde_json::Value| {
            std::fs::write(dir.path().join(name), doc.to_string()).unwrap();
        };
        write(
            "private-first.json",
            json!({"harnesses": [{"harness": "codex", "fetchedAt": ago(30), "windows": [
                {"id": "primary", "kind": "weekly", "percent": 87, "resetsAt": soon},
                {"id": "old", "kind": "weekly", "percent": 10, "resetsAt": soon, "fetchedAt": ago(4000)},
                {"id": "done", "kind": "session", "percent": 10, "resetsAt": ago(5)}]}]}),
        );
        write(
            "private-second.json",
            json!({"harnesses": [{"harness": "codex", "fetchedAt": ago(1), "windows": []},
                {"harness": "claude", "error": "private detail"}]}),
        );
        let config = Config::parse(
            r#"version = 1
[harnesses.claude]
[harnesses.codex]
expect = ["primary", "secondary"]
[harnesses.muse]
[[readings]]
kind = "file"
path = "private-first.json"
[[readings]]
kind = "file"
path = "private-second.json"
[[readings]]
kind = "file"
path = "private-missing.json"
"#,
            std::path::Path::new("t.toml"),
        )
        .unwrap();
        let (readings, _) = collect(&config, dir.path(), now);
        let context = Context {
            config: &config,
            rules: "",
            readings: &readings,
            now,
            warnings: &[],
            accounts: None,
        };
        let e = context.explain();
        let results: Vec<_> = e
            .sources
            .iter()
            .map(|s| (s.result, s.supplied.join(",")))
            .collect();
        assert_eq!(
            results,
            [
                (SourceResult::Read, "codex".to_string()),
                (SourceResult::Read, "claude".to_string()),
                (SourceResult::Failed, String::new()),
            ]
        );
        let plan = |h: &str| e.plans.iter().find(|p| p.harness == h).unwrap();
        let codex = plan("codex");
        assert_eq!(codex.source, Some("file"));
        assert_eq!(codex.age_seconds, Some(30));
        assert_eq!(codex.missing, ["secondary"]);
        let windows: Vec<_> = codex.windows.iter().map(|w| (w.state, w.reason)).collect();
        assert_eq!(
            windows,
            [
                (State::Conserve, None),
                (State::Unknown, Some("stale")),
                (State::Unknown, Some("past its reset")),
            ]
        );
        assert!(plan("claude").error);
        assert_eq!(plan("muse").source, None);
        assert!(!serde_json::to_string(&e).unwrap().contains("private"));
    }
}

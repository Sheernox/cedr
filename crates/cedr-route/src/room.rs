//! Whether a pick would delegate now, and when a full plan should have room again
//! (docs/route.md, Waiting for a plan).

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Serialize, Serializer};

use crate::config::{Candidate, Route};
use crate::error::Result;
use crate::pick::{Context, Size};
use crate::pool::{State, frees_at, pool_with};

#[derive(Debug, Clone, Serialize)]
pub struct Room {
    pub route: String,
    /// A pick would delegate now; a council needs its quorum.
    pub ready: bool,
    /// What a pick would delegate to now.
    pub targets: Vec<String>,
    /// The plans that could take the work later.
    pub waiting: Vec<Waiting>,
    /// When the next plan (for a council, the one that completes the quorum) is due to have room;
    /// none when no reading says.
    #[serde(serialize_with = "stamp")]
    pub next: Option<DateTime<Utc>>,
    /// Why there is no room, when no wait would help either.
    pub reason: Option<String>,
    /// The route needs a grant no delegate and not the orchestrator holds (docs/route.md, Grants).
    pub stop: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Waiting {
    pub target: String,
    /// The plan's state, or `cooling`.
    pub state: &'static str,
    #[serde(serialize_with = "stamp")]
    pub until: Option<DateTime<Utc>>,
}

fn stamp<S: Serializer>(at: &Option<DateTime<Utc>>, s: S) -> std::result::Result<S::Ok, S::Error> {
    at.map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true))
        .serialize(s)
}

impl Context<'_> {
    pub fn room(&self, route_id: &str, size: Size, avoid: &[String]) -> Result<Room> {
        let pick = self.pick(route_id, size, avoid)?;
        let route = &self.config.routes[route_id];
        let needed = if route.council {
            route.quorum().max(1)
        } else {
            1
        };
        let mut room = Room {
            route: route_id.to_string(),
            ready: pick.delegates.len() >= needed,
            targets: pick.delegates.iter().map(|d| d.target.clone()).collect(),
            waiting: Vec::new(),
            next: None,
            reason: None,
            stop: false,
        };
        if room.ready {
            return Ok(room);
        }
        if route.enabled && pick.off.is_none() {
            for c in route
                .candidates
                .iter()
                .take_while(|c| c.target != "self")
                .filter(|c| c.takes_size(size))
            {
                for plan in self.full_plans(c, route, size, avoid) {
                    if !room.waiting.iter().any(|w| w.target == plan.target) {
                        room.waiting.push(plan);
                    }
                }
            }
        }
        // The picker itself says who would take the work then: only it knows which seats share a
        // plan, and which of them the plan can fill.
        let enough = |freed: &dyn Fn(&Waiting) -> bool| -> Result<bool> {
            let mut readings = self.readings.clone();
            for w in room.waiting.iter().filter(|w| freed(w)) {
                let (harness, _) = w.target.split_once('/').expect("built from a target");
                readings.rested.insert(harness.to_string());
                if w.state != "cooling" {
                    readings.freed.insert(w.target.clone(), size);
                }
            }
            let then = Context {
                readings: &readings,
                ..*self
            };
            Ok(then.pick(route_id, size, avoid)?.delegates.len() >= needed)
        };
        if !enough(&|_| true)? {
            room.stop = pick.stop;
            room.reason = Some(match pick.reason {
                Some(reason) => reason,
                None => format!(
                    "{} of the {needed} members a quorum needs: {}",
                    room.targets.len(),
                    pick.skipped.join(", ")
                ),
            });
            return Ok(room);
        }
        let mut times: Vec<_> = room.waiting.iter().filter_map(|w| w.until).collect();
        times.sort_unstable();
        times.dedup();
        for at in times {
            if enough(&|w| w.until.is_some_and(|until| until <= at))? {
                room.next = Some(at);
                break;
            }
        }
        Ok(room)
    }

    /// The candidate's plans that refuse the work only for now: full, unread or resting. One that is
    /// paused, avoided, ungranted, excluded or not on this machine takes a person to change.
    fn full_plans(
        &self,
        c: &Candidate,
        route: &Route,
        size: Size,
        avoid: &[String],
    ) -> Vec<Waiting> {
        let (own, name) = c.target.split_once('/').expect("validated target");
        let required = c.requires.as_deref().unwrap_or_default();
        std::iter::once(own)
            .chain(c.share.iter().flatten().map(String::as_str))
            .filter(|h| !avoid.iter().any(|a| a == h) && !self.config.paused(h))
            .filter(|h| self.config.missing_grant(h, required).is_none())
            .filter_map(|harness| {
                let (model, _) = self.resolve_for(harness, name, size)?;
                if self.config.excludes(harness, name, &model) {
                    return None;
                }
                let t = self.config.limits(Some(harness), Some(route));
                let state =
                    pool_with(harness, &model, self.readings, self.config, self.now, &t).state;
                let rest = self
                    .accounts
                    .and_then(|a| a.cooling_until(harness, self.now));
                let full = !t.takes(state, size);
                if state == State::Absent || (!full && rest.is_none()) {
                    return None;
                }
                let resets = full.then(|| {
                    frees_at(
                        harness,
                        &model,
                        self.readings,
                        self.config,
                        self.now,
                        &t,
                        size,
                    )
                });
                Some(Waiting {
                    target: format!("{harness}/{model}"),
                    state: if full { state.as_str() } else { "cooling" },
                    until: match resets {
                        None => rest,
                        Some(resets) => resets.map(|r| rest.map_or(r, |rest| r.max(rest))),
                    },
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::{Value, json};

    use super::*;
    use crate::accounts::Inputs;
    use crate::config::Config;
    use crate::readings::Readings;

    fn now() -> DateTime<Utc> {
        "2026-10-29T02:00:00Z".parse().unwrap()
    }

    fn room(routes: &str, size: Size, avoid: &[&str], plans: &[(&str, Value)]) -> Room {
        room_with(routes, size, avoid, plans, &Inputs::default())
    }

    fn room_with(
        routes: &str,
        size: Size,
        avoid: &[&str],
        plans: &[(&str, Value)],
        accounts: &Inputs,
    ) -> Room {
        let text = format!(
            "version = 1\n[harnesses.claude]\nexpect = [\"five_hour\", \"seven_day\"]\nmodels = [\"opus\"]\n\
             [harnesses.codex]\nmodels = [\"sol\"]\n[harnesses.grok]\nmodels = [\"grok\"]\n{routes}"
        );
        let config = Config::parse(&text, Path::new("t.toml")).unwrap();
        let harnesses: Vec<Value> = plans
            .iter()
            .map(|(h, windows)| {
                json!({"harness": h, "fetchedAt": "2026-10-29T01:59:00Z", "windows": windows})
            })
            .collect();
        let mut readings = Readings::default();
        readings.merge(&config, &json!({"harnesses": harnesses}));
        readings.fill_models(&config);
        let avoid: Vec<String> = avoid.iter().map(|a| a.to_string()).collect();
        Context {
            config: &config,
            rules: "r",
            readings: &readings,
            now: now(),
            warnings: &[],
            accounts: Some(accounts),
        }
        .room("r", size, &avoid)
        .unwrap()
    }

    fn week(percent: f64, day: u32) -> Value {
        json!([{"id": "seven_day", "kind": "weekly", "percent": percent,
                "resetsAt": format!("2026-11-{day:02}T00:00:00Z")}])
    }

    fn day(day: u32) -> Option<DateTime<Utc>> {
        Some(format!("2026-11-{day:02}T00:00:00Z").parse().unwrap())
    }

    const ROUTE: &str = "[routes.r]\ncandidates = [{ target = \"claude/opus\" }, { target = \"codex/sol\" }, { target = \"self\" }]\n";

    #[test]
    fn a_plan_has_room_once_every_window_that_refuses_the_work_resets() {
        let claude = json!([
            {"id": "five_hour", "kind": "session", "percent": 100, "resetsAt": "2026-10-29T05:00:00Z"},
            {"id": "seven_day", "kind": "weekly", "percent": 99, "resetsAt": "2026-11-04T00:00:00Z"}
        ]);
        let r = room(
            ROUTE,
            Size::Medium,
            &[],
            &[("claude", claude.clone()), ("codex", week(99.0, 6))],
        );
        assert!(!r.ready);
        let until: Vec<_> = r.waiting.iter().map(|w| w.until).collect();
        assert_eq!((until, r.next), (vec![day(4), day(6)], day(4)));
        let r = room(
            ROUTE,
            Size::Medium,
            &["claude"],
            &[("claude", claude), ("codex", week(99.0, 6))],
        );
        assert_eq!((r.waiting.len(), r.next), (1, day(6)));
        let r = room(
            ROUTE,
            Size::Medium,
            &[],
            &[("claude", week(99.0, 4)), ("codex", week(5.0, 6))],
        );
        assert!(r.ready && r.waiting.is_empty() && r.next.is_none());
        assert_eq!(r.targets, ["codex/sol"]);
    }

    #[test]
    fn an_unread_plan_is_waited_for_without_a_time() {
        let route = format!("[thresholds]\nunknown_sizes = []\n{ROUTE}");
        let r = room(&route, Size::Medium, &[], &[("codex", week(99.0, 6))]);
        assert_eq!((r.waiting[0].state, r.waiting[0].until), ("unknown", None));
        assert_eq!(r.next, day(6));
    }

    #[test]
    fn a_council_waits_for_the_member_that_completes_its_quorum() {
        let route = "[routes.r]\ncouncil = true\nquorum = 3\ncandidates = [{ target = \"claude/opus\" }, { target = \"codex/sol\" }, { target = \"grok/grok\" }]\n";
        let claude = json!([
            {"id": "five_hour", "kind": "session", "percent": 1, "resetsAt": "2026-10-29T05:00:00Z"},
            {"id": "seven_day", "kind": "weekly", "percent": 99, "resetsAt": "2026-11-04T00:00:00Z"}
        ]);
        let r = room(
            route,
            Size::Medium,
            &[],
            &[
                ("claude", claude.clone()),
                ("codex", week(99.0, 6)),
                ("grok", week(1.0, 9)),
            ],
        );
        assert_eq!((r.ready, r.next), (false, day(6)));
        assert_eq!(r.targets, ["grok/grok"]);
        let r = room(
            route,
            Size::Medium,
            &["codex"],
            &[("claude", claude), ("grok", week(1.0, 9))],
        );
        assert_eq!(
            r.reason.as_deref(),
            Some("1 of the 3 members a quorum needs: claude=out, codex=avoided")
        );
    }

    #[test]
    fn a_council_counts_a_shared_plan_for_one_seat() {
        let route = |second: &str| {
            format!(
                "[harnesses.claude-b]\naccount = \"claude\"\nmodels = [\"opus\"]\n\
                 [routes.r]\ncouncil = true\nquorum = 2\ncandidates = [{{ target = \"claude/opus\", share = [\"claude-b\"] }}, {{ target = \"{second}\" }}]\n"
            )
        };
        // The second seat owns the plan the first one shares, so it can never fill both.
        let r = room(
            &route("claude-b/opus"),
            Size::Medium,
            &["claude"],
            &[("claude-b", week(99.0, 6))],
        );
        assert!(!r.ready && r.next.is_none());
        assert!(r.reason.is_some(), "{r:?}");
        // The first seat is filled through the shared plan, so its own plan's reset adds nobody.
        let plans = [
            ("claude", week(99.0, 4)),
            ("claude-b", week(1.0, 6)),
            ("codex", week(99.0, 8)),
        ];
        let r = room(&route("codex/sol"), Size::Medium, &[], &plans);
        assert_eq!(r.targets, ["claude-b/opus"]);
        assert_eq!(r.next, day(8));
        let r = room(&route("codex/sol"), Size::Medium, &["codex"], &plans);
        assert!(r.reason.is_some(), "{r:?}");
    }

    /// The seat of the plan that rests goes to that plan only while its use is still known; without
    /// it, the shared plan ranks first and the other seat stays empty.
    #[test]
    fn a_plan_keeps_its_use_when_its_rest_ends() {
        let route = "[harnesses.claude-b]\naccount = \"claude\"\nmodels = [\"opus\"]\n\
                     [harnesses.claude-c]\naccount = \"claude\"\nmodels = [\"opus\"]\nenabled = false\n\
                     [routes.r]\ncouncil = true\nquorum = 2\ncandidates = [{ target = \"claude/opus\", share = [\"claude-b\"] }, { target = \"claude-c/opus\", share = [\"claude-b\"] }]\n";
        let claude = json!([
            {"id": "five_hour", "kind": "session", "percent": 5, "resetsAt": "2026-10-29T05:00:00Z"},
            {"id": "seven_day", "kind": "weekly", "percent": 5, "resetsAt": "2026-11-04T00:00:00Z"}
        ]);
        let mut accounts = Inputs::default();
        accounts.cooling.insert("claude".into(), day(1).unwrap());
        let r = room_with(
            route,
            Size::Medium,
            &[],
            &[("claude", claude), ("claude-b", week(10.0, 6))],
            &accounts,
        );
        assert_eq!((r.reason.as_deref(), r.next), (None, day(1)));
    }

    /// Small work may use a plan that is saving its week, but such a plan still ranks after one
    /// with room, so the shared plan takes the first seat and the second stays empty.
    #[test]
    fn a_reset_leaves_the_windows_that_took_the_work_as_they_are() {
        let route = "[harnesses.claude-b]\naccount = \"claude\"\nmodels = [\"opus\"]\n\
                     [harnesses.claude-c]\naccount = \"claude\"\nmodels = [\"opus\"]\nenabled = false\n\
                     [thresholds]\nconserve_sizes = [\"small\"]\n\
                     [routes.r]\ncouncil = true\nquorum = 2\ncandidates = [{ target = \"claude/opus\", share = [\"claude-b\"] }, { target = \"claude-c/opus\", share = [\"claude-b\"] }]\n";
        let next = |week_used: f64| {
            let claude = json!([
                {"id": "five_hour", "kind": "session", "percent": 100, "resetsAt": "2026-10-29T05:00:00Z"},
                {"id": "seven_day", "kind": "weekly", "percent": week_used, "resetsAt": "2026-11-04T00:00:00Z"}
            ]);
            let plans = [("claude", claude), ("claude-b", week(10.0, 6))];
            room(route, Size::Small, &[], &plans).next
        };
        assert_eq!(next(5.0), Some("2026-10-29T05:00:00Z".parse().unwrap()));
        assert_eq!(next(85.0), None);
    }

    #[test]
    fn work_no_plan_will_ever_take_is_not_waited_for() {
        for (routes, reason) in [
            (
                "[routes.r]\ncandidates = [{ target = \"self\" }]\n",
                "orchestrator-only route",
            ),
            (
                "[routes.r]\nenabled = false\ncandidates = [{ target = \"codex/sol\" }]\n",
                "disabled",
            ),
            (
                "[routes.r]\ncandidates = [{ target = \"codex/sol\", sizes = [\"small\"] }]\n",
                "no candidate for large work",
            ),
        ] {
            let r = room(routes, Size::Large, &[], &[("codex", week(99.0, 6))]);
            assert!(!r.ready && r.waiting.is_empty());
            assert_eq!(r.reason.as_deref(), Some(reason));
        }
    }
}

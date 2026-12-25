//! Which account of a vendor a pick uses: the local cooldowns and session bindings, and the
//! recent picks that round-robin and weighted read (docs/route.md, Accounts).
//!
//! Everything here is this machine's own state under `$XDG_STATE_HOME/cedr/`. It is never synced:
//! a rest or a binding says what happened on one machine, and shared routes only choose the rules.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{Config, xdg_dir};
use crate::error::{Error, Result, io_err, parse_err};
use crate::pick::{Pick, Size};

/// The longest a session key can be, so a key never needs more than a line of state.
pub const MAX_SESSION_KEY: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Binding {
    harness: String,
    until: String,
}

/// The state file: harnesses resting until a time, and per session key the account it keeps in
/// each group.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    cooling: BTreeMap<String, String>,
    #[serde(default)]
    bindings: BTreeMap<String, BTreeMap<String, Binding>>,
}

fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl State {
    fn read(path: &Path) -> Result<State> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| {
                parse_err(
                    path,
                    format!("{e}; delete the file to reset cooldowns and session bindings"),
                )
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(io_err(path)(e)),
        }
    }

    /// Drops what has ended, so the file holds only what still matters.
    fn prune(&mut self, now: DateTime<Utc>) {
        self.cooling
            .retain(|_, until| parse_time(until).is_some_and(|t| t > now));
        for groups in self.bindings.values_mut() {
            groups.retain(|_, b| parse_time(&b.until).is_some_and(|t| t > now));
        }
        self.bindings.retain(|_, groups| !groups.is_empty());
    }

    /// Replaces the file in one rename, so a concurrent reader never sees half a write.
    fn write(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io_err(dir))?;
        }
        let tmp = path.with_extension("json.tmp");
        let body = serde_json::to_string_pretty(self).expect("state serializes");
        std::fs::write(&tmp, body).map_err(io_err(&tmp))?;
        std::fs::rename(&tmp, path).map_err(io_err(path))
    }
}

/// The account state file under `$XDG_STATE_HOME/cedr/`.
pub fn state_path() -> PathBuf {
    xdg_dir("XDG_STATE_HOME", ".local/state")
        .join("cedr")
        .join("route-accounts.json")
}

/// Serializes writers of the state file, so two picks never overwrite each other's rest.
fn lock(path: &Path) -> Result<std::fs::File> {
    let lock = path.with_extension("lock");
    if let Some(dir) = lock.parent() {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock)
        .map_err(io_err(&lock))?;
    file.lock().map_err(io_err(&lock))?;
    Ok(file)
}

/// What a pick knows about this machine's accounts. Empty when no account key is set.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    pub(crate) cooling: BTreeMap<String, DateTime<Utc>>,
    bindings: BTreeMap<String, BTreeMap<String, (String, DateTime<Utc>)>>,
    picks: Vec<(DateTime<Utc>, String, Size)>,
}

impl Inputs {
    /// Reads only what the config uses: the state file when cooldown or affinity is on, the pick
    /// history when a group is round-robin or weighted. A feature switched off ignores what an
    /// earlier setting left in the file.
    pub fn load(
        config: &Config,
        history: &Path,
        state: &Path,
        now: DateTime<Utc>,
    ) -> Result<Inputs> {
        let mut inputs = Inputs::default();
        if config.uses_account_state() {
            let state = State::read(state)?;
            if !config.accounts.cooldown.is_off() {
                inputs.cooling = state
                    .cooling
                    .iter()
                    .filter_map(|(h, until)| Some((h.clone(), parse_time(until)?)))
                    .filter(|(_, until)| *until > now)
                    .collect();
            }
            if !config.accounts.affinity.is_off() {
                for (key, groups) in &state.bindings {
                    for (group, b) in groups {
                        if let Some(until) = parse_time(&b.until).filter(|u| *u > now) {
                            inputs
                                .bindings
                                .entry(key.clone())
                                .or_default()
                                .insert(group.clone(), (b.harness.clone(), until));
                        }
                    }
                }
            }
        }
        if config.uses_history() {
            inputs.picks = crate::history::pick_times(history)?;
        }
        Ok(inputs)
    }

    /// Reads the pick history whatever the strategy, to show what a counting one would see.
    pub fn read_picks(&mut self, history: &Path) -> Result<()> {
        self.picks = crate::history::pick_times(history)?;
        Ok(())
    }

    /// When the harness's rest ends, if it is resting at `now`.
    pub fn cooling_until(&self, harness: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.cooling.get(harness).copied().filter(|t| *t > now)
    }

    /// The harness a session key keeps in a group at `now`.
    pub fn bound(&self, key: &str, group: &str, now: DateTime<Utc>) -> Option<&str> {
        let (harness, until) = self.bindings.get(key)?.get(group)?;
        (*until > now).then_some(harness.as_str())
    }

    /// When the harness was last picked on this machine, with its place in the history as the
    /// tie-break: history keeps whole seconds, and picks made within one second must still take
    /// turns.
    pub fn last_pick(&self, harness: &str) -> Option<(DateTime<Utc>, usize)> {
        self.picks
            .iter()
            .enumerate()
            .filter(|(_, (_, h, _))| h == harness)
            .map(|(i, (at, ..))| (*at, i))
            .max()
    }

    /// Picks of the harness in the `over` before `now`, each counting what `units` gives its size.
    pub fn picks_over(
        &self,
        harness: &str,
        now: DateTime<Utc>,
        over: Duration,
        units: impl Fn(Size) -> u32,
    ) -> u32 {
        let since = now - over;
        self.picks
            .iter()
            .filter(|(at, h, _)| h == harness && *at > since && *at <= now)
            .map(|(_, _, size)| units(*size))
            .sum()
    }
}

/// A session key: one line of at most [`MAX_SESSION_KEY`] characters.
pub fn check_session_key(key: &str) -> Result<()> {
    if key.is_empty() || key.chars().count() > MAX_SESSION_KEY || key.chars().any(char::is_control)
    {
        return Err(Error::Usage(format!(
            "session key must be 1 to {MAX_SESSION_KEY} characters on one line"
        )));
    }
    Ok(())
}

/// Records what a finished pick sets: a rest for every harness it named in `avoid`, and the
/// account a session key stays on. Does nothing when neither cooldown nor affinity is on.
pub fn settle(
    config: &Config,
    state: &Path,
    pick: &Pick,
    avoid: &[String],
    session: Option<&str>,
    now: DateTime<Utc>,
) -> Result<()> {
    let accounts = &config.accounts;
    let rests: Vec<&String> = avoid
        .iter()
        .filter(|h| !accounts.cooldown.is_off() && config.harnesses.contains_key(*h))
        .collect();
    let binds = session.filter(|_| !accounts.affinity.is_off() && !pick.council);
    if rests.is_empty() && binds.is_none() {
        return Ok(());
    }
    let _guard = lock(state)?;
    let mut doc = State::read(state)?;
    doc.prune(now);
    let ends = |span: crate::config::Span| {
        now.checked_add_signed(span.duration())
            .unwrap_or(DateTime::<Utc>::MAX_UTC)
    };
    for harness in rests {
        doc.cooling
            .insert(harness.clone(), stamp(ends(accounts.cooldown)));
    }
    if let Some(key) = binds {
        for d in &pick.delegates {
            let group = config.group_of(&d.harness).to_owned();
            let groups = doc.bindings.entry(key.to_owned()).or_default();
            // The window runs from the first pick, so a kept binding is not extended.
            if groups.get(&group).is_none_or(|b| b.harness != d.harness) {
                groups.insert(
                    group,
                    Binding {
                        harness: d.harness.clone(),
                        until: stamp(ends(accounts.affinity)),
                    },
                );
            }
        }
    }
    doc.write(state)
}

/// Ends a harness's rest early. Returns whether it was resting.
pub fn uncool(state: &Path, harness: &str, now: DateTime<Utc>) -> Result<bool> {
    let _guard = lock(state)?;
    let mut doc = State::read(state)?;
    doc.prune(now);
    let was = doc.cooling.remove(harness).is_some();
    if was {
        doc.write(state)?;
    }
    Ok(was)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Grant, Strategy};
    use crate::history;
    use crate::pick::Context;
    use crate::readings::Readings;
    use serde_json::json;

    fn now() -> DateTime<Utc> {
        parse_time("2026-10-29T02:00:00Z").unwrap()
    }

    fn minutes(n: i64) -> Duration {
        Duration::minutes(n)
    }

    /// Three Claude accounts in one group, and a Codex plan in its own. `extra` holds the
    /// `[accounts]` tables and per-harness keys the case under test sets.
    fn config(accounts: &str, claude: &str, claude_b: &str, claude_c: &str) -> Config {
        let text = format!(
            r#"version = 1
{accounts}
[harnesses.claude]
{claude}
[harnesses.claude-b]
account = "claude"
{claude_b}
[harnesses.claude-c]
account = "claude"
{claude_c}
[harnesses.codex]

[routes.r]
candidates = [
  {{ target = "claude/sonnet", tier = 1 }},
  {{ target = "claude-b/sonnet", tier = 1 }},
  {{ target = "claude-c/sonnet", tier = 1 }},
]
[routes.mixed]
candidates = [
  {{ target = "claude/sonnet", tier = 1 }},
  {{ target = "claude-b/sonnet", tier = 1 }},
  {{ target = "claude-c/sonnet", tier = 1 }},
  {{ target = "codex/sol", tier = 1 }},
]
[routes.council]
council = true
candidates = [
  {{ target = "claude/opus" }},
  {{ target = "claude-b/opus" }},
]
"#
        );
        Config::parse(&text, Path::new("t.toml")).unwrap()
    }

    /// Readings with each plan's weekly use, in the order claude, claude-b, claude-c, codex.
    fn readings(config: &Config, used: [f64; 4]) -> Readings {
        readings_at(config, used, now())
    }

    /// The same readings, fetched a minute before `at`, so they are fresh for a pick then.
    fn readings_at(config: &Config, used: [f64; 4], at: DateTime<Utc>) -> Readings {
        let fetched = stamp(at - minutes(1));
        let window = |harness: &str, percent: f64| {
            json!({"harness": harness, "fetchedAt": fetched, "windows": [
                {"id": "weekly", "kind": "weekly", "percent": percent, "resetsAt": "2026-11-04T00:00:00Z"}]})
        };
        let claude = ["claude-opus-5-5", "claude-sonnet-5-5"];
        let mut r = Readings::default();
        r.merge(
            config,
            &json!({
                "harnesses": [
                    window("claude", used[0]),
                    window("claude-b", used[1]),
                    window("claude-c", used[2]),
                    window("codex", used[3]),
                ],
                "models": {"claude": claude, "claude-b": claude, "claude-c": claude, "codex": ["gpt-6.1-sol"]}
            }),
        );
        r
    }

    fn pick_with(
        config: &Config,
        r: &Readings,
        inputs: Option<&Inputs>,
        route: &str,
        size: Size,
        session: Option<&str>,
    ) -> Pick {
        let ctx = Context {
            config,
            rules: "abc1234",
            readings: r,
            now: now(),
            warnings: &[],
            accounts: inputs,
        };
        ctx.pick_session(route, size, &[], session).unwrap()
    }

    fn chosen(p: &Pick) -> (&str, &str) {
        let d = &p.delegates[0];
        (d.harness.as_str(), d.reason.as_str())
    }

    #[test]
    fn fill_first_takes_the_highest_priority_ready_account() {
        let c = config(
            "[accounts]\nstrategy = \"fill-first\"",
            "priority = 0",
            "priority = 5",
            "priority = 1",
        );
        let r = readings(&c, [10.0, 40.0, 10.0, 0.0]);
        let p = pick_with(&c, &r, None, "r", Size::Medium, None);
        assert_eq!(chosen(&p), ("claude-b", "balanced:40% (fill-first claude)"));

        // The top priority is out, so the next ready account takes over.
        let r = readings(&c, [10.0, 95.0, 20.0, 0.0]);
        let p = pick_with(&c, &r, None, "r", Size::Medium, None);
        assert_eq!(
            chosen(&p),
            ("claude-c", "fallback:claude-b=out (fill-first claude)")
        );
    }

    #[test]
    fn fill_first_breaks_a_priority_tie_by_candidate_order() {
        let c = config("[accounts]\nstrategy = \"fill-first\"", "", "", "");
        let r = readings(&c, [60.0, 10.0, 10.0, 0.0]);
        let p = pick_with(&c, &r, None, "r", Size::Medium, None);
        assert_eq!(chosen(&p).0, "claude");
    }

    #[test]
    fn fill_first_falls_back_to_the_best_ranked_when_none_is_ready() {
        let c = config(
            "[accounts]\nstrategy = \"fill-first\"",
            "priority = 9",
            "",
            "",
        );
        // All three conserve; a small pick still takes them, and the least used wins.
        let r = readings(&c, [88.0, 86.0, 87.0, 0.0]);
        let p = pick_with(&c, &r, None, "r", Size::Small, None);
        assert_eq!(chosen(&p), ("claude-b", "balanced:86% (fill-first claude)"));
    }

    #[test]
    fn round_robin_takes_the_account_picked_least_recently() {
        let c = config("[accounts]\nstrategy = \"round-robin\"", "", "", "");
        let r = readings(&c, [10.0, 10.0, 10.0, 0.0]);
        let picked =
            |harness: &str, ago: i64| (now() - minutes(ago), harness.to_string(), Size::Medium);
        let inputs = |picks: Vec<(DateTime<Utc>, String, Size)>| Inputs {
            picks,
            ..Inputs::default()
        };
        // claude-c was never picked, so it is the least recent.
        let some = inputs(vec![picked("claude", 5), picked("claude-b", 30)]);
        let p = pick_with(&c, &r, Some(&some), "r", Size::Medium, None);
        assert_eq!(
            chosen(&p),
            ("claude-c", "balanced:10% (round-robin claude)")
        );

        // An account's latest pick counts, not its first.
        let all = inputs(vec![
            picked("claude", 5),
            picked("claude-b", 30),
            picked("claude-c", 15),
            picked("claude-b", 2),
        ]);
        let p = pick_with(&c, &r, Some(&all), "r", Size::Medium, None);
        assert_eq!(chosen(&p).0, "claude-c");
    }

    #[test]
    fn round_robin_takes_turns_within_one_second() {
        let c = config("[accounts]\nstrategy = \"round-robin\"", "", "", "");
        let r = readings(&c, [10.0, 10.0, 10.0, 0.0]);
        // Every account was picked in the same second; the history's order says claude-b went first.
        let same = now() - minutes(1);
        let inputs = Inputs {
            picks: ["claude-b", "claude", "claude-c"]
                .map(|h| (same, h.to_string(), Size::Medium))
                .to_vec(),
            ..Inputs::default()
        };
        let p = pick_with(&c, &r, Some(&inputs), "r", Size::Medium, None);
        assert_eq!(chosen(&p).0, "claude-b");
    }

    #[test]
    fn history_on_disk_rotates_round_robin_through_every_account() {
        let c = config("[accounts]\nstrategy = \"round-robin\"", "", "", "");
        let r = readings(&c, [10.0, 10.0, 10.0, 0.0]);
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("history.jsonl");
        let state = dir.path().join("accounts.json");
        let mut order = Vec::new();
        for step in 0..4 {
            let inputs = Inputs::load(&c, &log, &state, now()).unwrap();
            let p = pick_with(&c, &r, Some(&inputs), "r", Size::Medium, None);
            order.push(p.delegates[0].harness.clone());
            history::record_pick(&log, &p, Size::Medium, now() - minutes(10 - step)).unwrap();
        }
        assert_eq!(order, ["claude", "claude-b", "claude-c", "claude"]);
    }

    #[test]
    fn weighted_takes_the_lowest_picks_per_weight_over_a_day() {
        let c = config(
            "[accounts]\nstrategy = \"weighted\"",
            "weight = 1",
            "weight = 3",
            "weight = 1",
        );
        let r = readings(&c, [10.0, 10.0, 10.0, 0.0]);
        let at =
            |harness: &str, ago: i64| (now() - minutes(ago), harness.to_string(), Size::Medium);
        let mut picks = vec![at("claude", 60), at("claude", 61)];
        picks.extend((0..3).map(|i| at("claude-b", 70 + i)));
        picks.extend([at("claude-c", 80), at("claude-c", 81)]);
        // Picks older than a day do not count against an account.
        picks.extend((0..9).map(|i| at("claude-c", 25 * 60 + i)));
        let inputs = Inputs {
            picks,
            ..Inputs::default()
        };
        // Per weight: claude 2, claude-b 1, claude-c 2.
        let p = pick_with(&c, &r, Some(&inputs), "r", Size::Medium, None);
        assert_eq!(chosen(&p), ("claude-b", "balanced:10% (weighted claude)"));
    }

    #[test]
    fn weighted_breaks_a_tie_by_rank() {
        let c = config("[accounts]\nstrategy = \"weighted\"", "", "", "");
        let r = readings(&c, [30.0, 20.0, 10.0, 0.0]);
        let p = pick_with(&c, &r, Some(&Inputs::default()), "r", Size::Medium, None);
        assert_eq!(chosen(&p), ("claude-c", "balanced:10% (weighted claude)"));
    }

    #[test]
    fn weigh_by_and_weigh_over_change_what_weighted_counts() {
        let at = |harness: &str, ago: i64, size: Size| (now() - minutes(ago), harness.into(), size);
        // claude took three small tasks, claude-b one large one, and claude-c two a while ago.
        let inputs = Inputs {
            picks: vec![
                at("claude", 10, Size::Small),
                at("claude", 11, Size::Small),
                at("claude", 12, Size::Small),
                at("claude-b", 10, Size::Large),
                at("claude-c", 300, Size::Large),
                at("claude-c", 301, Size::Large),
            ],
            ..Inputs::default()
        };
        let pick = |extra: &str, used: [f64; 4]| {
            let c = config(
                &format!("[accounts]\nstrategy = \"weighted\"\n{extra}"),
                "weight = 2",
                "",
                "",
            );
            let r = readings(&c, used);
            let p = pick_with(&c, &r, Some(&inputs), "r", Size::Medium, None);
            p.delegates[0].harness.clone()
        };
        let even = [10.0; 4];
        // Picks per weight: claude 1.5, claude-b 1, claude-c 2.
        assert_eq!(pick("", even), "claude-b");
        // Units per weight: claude 1.5, claude-b 9, claude-c 18.
        assert_eq!(pick("weigh_by = \"size\"", even), "claude");
        // claude-c's picks fall outside two hours.
        assert_eq!(pick("weigh_over = \"2h\"", even), "claude-c");
        // Use per weight: claude 20, claude-b 25, claude-c 30.
        let used = [40.0, 25.0, 30.0, 0.0];
        assert_eq!(pick("weigh_by = \"use\"", used), "claude");
        // A group's own setting wins over the default.
        let group = "weigh_by = \"use\"\n[accounts.groups.claude]\nweigh_by = \"picks\"";
        assert_eq!(pick(group, used), "claude-b");
    }

    #[test]
    fn headroom_counts_the_plan_size_and_takes_the_most_room() {
        // Room before the weekly stop at 90: claude 40 x 20, claude-b 80 x 1, claude-c 60 x 5.
        let c = config(
            "[accounts]\nstrategy = \"headroom\"",
            "weight = 20",
            "",
            "weight = 5",
        );
        let r = readings(&c, [50.0, 10.0, 30.0, 0.0]);
        let p = pick_with(&c, &r, None, "r", Size::Medium, None);
        assert_eq!(chosen(&p).0, "claude");
        assert!(chosen(&p).1.ends_with("(headroom claude)"));
        // A plan that is not ready is out of it, however big.
        let r = readings(&c, [95.0, 10.0, 30.0, 0.0]);
        let p = pick_with(&c, &r, None, "r", Size::Medium, None);
        assert_eq!(chosen(&p).0, "claude-c");
    }

    #[test]
    fn soonest_reset_uses_the_week_that_ends_first() {
        let c = config("[accounts]\nstrategy = \"soonest-reset\"", "", "", "");
        let fetched = stamp(now() - minutes(1));
        let plan = |harness: &str, session: &str, week: Option<&str>, percent: f64| {
            json!({"harness": harness, "fetchedAt": fetched, "windows": [
                {"id": "five_hour", "kind": "session", "percent": 1.0, "resetsAt": session},
                {"id": "seven_day", "kind": "weekly", "percent": percent, "resetsAt": week}]})
        };
        let pick = |b_percent: f64| {
            let mut r = Readings::default();
            r.merge(&c, &json!({
                "harnesses": [
                    // Its session ends first, but only a week's leftover is lost for days.
                    plan("claude", "2026-10-29T02:10:00Z", Some("2026-11-04T00:00:00Z"), 5.0),
                    plan("claude-b", "2026-10-29T06:00:00Z", Some("2026-10-30T00:00:00Z"), b_percent),
                    plan("claude-c", "2026-10-29T06:00:00Z", Some("2026-11-02T00:00:00Z"), 5.0),
                ],
                "models": {"claude": ["claude-sonnet-5-5"], "claude-b": ["claude-sonnet-5-5"], "claude-c": ["claude-sonnet-5-5"]}
            }));
            let p = pick_with(&c, &r, None, "r", Size::Medium, None);
            p.delegates[0].harness.clone()
        };
        assert_eq!(pick(60.0), "claude-b");
        // Once that plan reaches its stop, the next week to end takes over.
        assert_eq!(pick(90.0), "claude-c");
    }

    #[test]
    fn a_look_back_outside_a_minute_to_thirty_days_is_refused() {
        for (table, bad) in [("[accounts]", "0"), ("[accounts.groups.claude]", "721h")] {
            let text =
                format!("version = 1\n[harnesses.claude]\n{table}\nweigh_over = \"{bad}\"\n");
            let err = Config::parse(&text, Path::new("t.toml")).unwrap_err();
            assert!(err.to_string().contains("weigh_over must be"), "{err}");
        }
    }

    #[test]
    fn a_group_strategy_overrides_the_default_and_leaves_other_groups_alone() {
        let c = config(
            "[accounts]\nstrategy = \"round-robin\"\n[accounts.groups.claude]\nstrategy = \"fill-first\"",
            "priority = 1",
            "",
            "",
        );
        assert_eq!(c.strategy_of("claude"), Strategy::FillFirst);
        assert_eq!(c.strategy_of("codex"), Strategy::RoundRobin);
        // fill-first picks claude (10%); codex, in its own group, still competes on use and
        // wins, and a group that lost the tier leaves no suffix on the winner's reason.
        let r = readings(&c, [10.0, 5.0, 5.0, 2.0]);
        let p = pick_with(&c, &r, None, "mixed", Size::Medium, None);
        assert_eq!(chosen(&p), ("codex", "balanced:2%<claude=10%"));
    }

    #[test]
    fn paused_excluded_and_cooling_accounts_are_skipped() {
        let c = config(
            "[accounts]\ncooldown = \"15m\"",
            "",
            "enabled = false",
            "exclude_models = [\"sonnet\"]",
        );
        let r = readings(&c, [10.0, 10.0, 10.0, 0.0]);
        let p = pick_with(&c, &r, None, "r", Size::Medium, None);
        assert_eq!(p.skipped, ["claude-b=paused", "claude-c=excluded"]);
        assert_eq!(p.delegates[0].harness, "claude");

        let resting = Inputs {
            cooling: BTreeMap::from([("claude".to_string(), now() + minutes(5))]),
            ..Inputs::default()
        };
        let p = pick_with(&c, &r, Some(&resting), "r", Size::Medium, None);
        assert_eq!(
            p.skipped,
            ["claude=cooling", "claude-b=paused", "claude-c=excluded"]
        );
        assert_eq!(
            p.reason.as_deref(),
            Some("no eligible delegate: claude=cooling, claude-b=paused, claude-c=excluded")
        );

        let rested = Inputs {
            cooling: BTreeMap::from([("claude".to_string(), now() - minutes(1))]),
            ..Inputs::default()
        };
        let p = pick_with(&c, &r, Some(&rested), "r", Size::Medium, None);
        assert_eq!(p.delegates[0].harness, "claude");
    }

    #[test]
    fn exclude_models_matches_a_family_an_id_or_the_target_name() {
        let c = config(
            "",
            "exclude_models = [\"claude-sonnet-5-5\"]",
            "exclude_models = [\"opus\"]",
            "",
        );
        assert!(c.excludes("claude", "sonnet", "claude-sonnet-5-5"));
        assert!(c.excludes("claude-b", "opus", "claude-opus-5-5"));
        assert!(!c.excludes("claude-b", "sonnet", "claude-sonnet-5-5"));
        assert!(!c.excludes("claude-c", "sonnet", "claude-sonnet-5-5"));
    }

    #[test]
    fn a_council_skips_paused_and_cooling_members() {
        let c = config("", "", "enabled = false", "");
        let r = readings(&c, [10.0, 10.0, 10.0, 0.0]);
        let p = pick_with(&c, &r, None, "council", Size::Medium, None);
        assert_eq!(p.skipped, ["claude-b=paused"]);
        assert_eq!(p.delegates.len(), 1);
    }

    #[test]
    fn avoid_sets_a_cooldown_that_uncool_clears() {
        let c = config("[accounts]\ncooldown = \"15m\"", "", "", "");
        let r = readings(&c, [10.0, 10.0, 10.0, 0.0]);
        let dir = tempfile::tempdir().unwrap();
        let (log, state) = (dir.path().join("h.jsonl"), dir.path().join("accounts.json"));
        let avoid = vec!["claude-b".to_string(), "not-a-harness".to_string()];
        let p = pick_with(&c, &r, None, "r", Size::Medium, None);
        settle(&c, &state, &p, &avoid, None, now()).unwrap();

        let inputs = Inputs::load(&c, &log, &state, now()).unwrap();
        assert_eq!(
            inputs.cooling_until("claude-b", now()),
            Some(now() + minutes(15))
        );
        assert_eq!(inputs.cooling_until("not-a-harness", now()), None);
        let p = pick_with(&c, &r, Some(&inputs), "r", Size::Medium, None);
        assert_eq!(p.skipped, ["claude-b=cooling"]);

        // The rest ends by itself.
        let later = now() + minutes(16);
        let inputs = Inputs::load(&c, &log, &state, later).unwrap();
        assert_eq!(inputs.cooling_until("claude-b", later), None);

        assert!(uncool(&state, "claude-b", now()).unwrap());
        assert!(!uncool(&state, "claude-b", now()).unwrap());
        let inputs = Inputs::load(&c, &log, &state, now()).unwrap();
        assert_eq!(inputs.cooling_until("claude-b", now()), None);
    }

    #[test]
    fn no_cooldown_writes_no_state_and_a_rest_left_behind_is_ignored() {
        let on = config("[accounts]\ncooldown = \"15m\"", "", "", "");
        let off = config("", "", "", "");
        let r = readings(&off, [10.0, 10.0, 10.0, 0.0]);
        let dir = tempfile::tempdir().unwrap();
        let (log, state) = (dir.path().join("h.jsonl"), dir.path().join("accounts.json"));
        let p = pick_with(&off, &r, None, "r", Size::Medium, None);
        let avoid = vec!["claude".to_string()];
        settle(&off, &state, &p, &avoid, Some("s"), now()).unwrap();
        assert!(!state.exists());

        settle(&on, &state, &p, &avoid, None, now()).unwrap();
        assert!(state.exists());
        let inputs = Inputs::load(&off, &log, &state, now()).unwrap();
        assert_eq!(inputs.cooling_until("claude", now()), None);
    }

    fn affinity_config() -> Config {
        config(
            "[accounts]\naffinity = \"30m\"\nstrategy = \"fill-first\"",
            "priority = 0",
            "priority = 5",
            "priority = 1",
        )
    }

    #[test]
    fn affinity_keeps_an_account_over_the_strategy_and_rebinds_when_it_is_ineligible() {
        let c = affinity_config();
        let dir = tempfile::tempdir().unwrap();
        let (log, state) = (dir.path().join("h.jsonl"), dir.path().join("accounts.json"));
        let pick = |used: [f64; 4], size, key: &str, at: DateTime<Utc>| {
            let r = readings_at(&c, used, at);
            let inputs = Inputs::load(&c, &log, &state, at).unwrap();
            let ctx = Context {
                config: &c,
                rules: "abc1234",
                readings: &r,
                now: at,
                warnings: &[],
                accounts: Some(&inputs),
            };
            let p = ctx.pick_session("r", size, &[], Some(key)).unwrap();
            settle(&c, &state, &p, &[], Some(key), at).unwrap();
            p
        };
        let t = now();

        let p = pick([10.0; 4], Size::Medium, "s1", t);
        assert_eq!(chosen(&p), ("claude-b", "balanced:10% (fill-first claude)"));

        // claude-b conserves: fill-first would now take a ready account, but the session stays.
        let p = pick([10.0, 88.0, 10.0, 0.0], Size::Small, "s1", t + minutes(20));
        assert_eq!(chosen(&p), ("claude-b", "balanced:88% (affinity)"));
        // Another session has no binding and follows the strategy.
        let p = pick([10.0, 88.0, 10.0, 0.0], Size::Small, "s2", t + minutes(20));
        assert_eq!(chosen(&p), ("claude-c", "balanced:10% (fill-first claude)"));

        // A kept binding does not extend its window: it has ended 31 minutes after the first pick.
        let p = pick([10.0; 4], Size::Medium, "s1", t + minutes(31));
        assert_eq!(chosen(&p), ("claude-b", "balanced:10% (fill-first claude)"));

        // The bound account went out, so the session picks as usual and binds to that pick.
        let p = pick([10.0, 95.0, 10.0, 0.0], Size::Medium, "s3", t);
        assert_eq!(chosen(&p).0, "claude-c");
        let p = pick([10.0, 10.0, 10.0, 0.0], Size::Medium, "s3", t + minutes(1));
        assert_eq!(chosen(&p), ("claude-c", "balanced:10% (affinity)"));
    }

    /// Work that needs a grant goes only to accounts holding it: the grant check runs before a
    /// group is narrowed, so neither the strategy nor a session binding can choose an account
    /// without the access.
    #[test]
    fn gated_work_never_reaches_an_ungranted_account() {
        let mut c = config(
            "[accounts]\naffinity = \"30m\"\nstrategy = \"fill-first\"\n[machine]\ngrants = { \"claude-c\" = [\"cyber.defense\"] }",
            "priority = 0",
            "priority = 5",
            "priority = 1",
        );
        let dir = tempfile::tempdir().unwrap();
        let (log, state) = (dir.path().join("h.jsonl"), dir.path().join("accounts.json"));
        let r = readings(&c, [10.0; 4]);

        // Ungated, fill-first takes the top priority and the session binds to it.
        let p = pick_with(&c, &r, None, "r", Size::Medium, Some("s"));
        assert_eq!(chosen(&p).0, "claude-b");
        settle(&c, &state, &p, &[], Some("s"), now()).unwrap();

        for candidate in &mut c.routes.get_mut("r").unwrap().candidates {
            candidate.requires = Some(vec![Grant::Defense]);
        }
        let inputs = Inputs::load(&c, &log, &state, now()).unwrap();
        assert_eq!(inputs.bound("s", "claude", now()), Some("claude-b"));
        let p = pick_with(&c, &r, Some(&inputs), "r", Size::Medium, Some("s"));
        assert_eq!(
            chosen(&p),
            (
                "claude-c",
                "fallback:claude=ungranted:cyber.defense,claude-b=ungranted:cyber.defense"
            )
        );
    }

    #[test]
    fn affinity_off_ignores_a_binding_and_a_bad_key_is_refused() {
        let on = affinity_config();
        let off = config(
            "[accounts]\nstrategy = \"fill-first\"",
            "",
            "priority = 5",
            "",
        );
        let dir = tempfile::tempdir().unwrap();
        let (log, state) = (dir.path().join("h.jsonl"), dir.path().join("accounts.json"));
        let r = readings(&on, [10.0; 4]);
        let p = pick_with(&on, &r, None, "r", Size::Medium, Some("s"));
        settle(&on, &state, &p, &[], Some("s"), now()).unwrap();
        let loaded = Inputs::load(&on, &log, &state, now()).unwrap();
        assert_eq!(loaded.bound("s", "claude", now()), Some("claude-b"));
        let loaded = Inputs::load(&off, &log, &state, now()).unwrap();
        assert_eq!(loaded.bound("s", "claude", now()), None);

        assert!(check_session_key("session-1").is_ok());
        assert!(check_session_key("").is_err());
        assert!(check_session_key("a\nb").is_err());
        assert!(check_session_key(&"x".repeat(MAX_SESSION_KEY + 1)).is_err());
    }

    #[test]
    fn a_file_without_account_keys_picks_exactly_as_before() {
        let plain = config("", "", "", "");
        let r = readings(&plain, [40.0, 20.0, 30.0, 10.0]);
        // A rest and a binding left by an earlier configuration, and a history of picks, must
        // change nothing once the keys are gone.
        let dir = tempfile::tempdir().unwrap();
        let (log, state) = (dir.path().join("h.jsonl"), dir.path().join("accounts.json"));
        let earlier = config(
            "[accounts]\ncooldown = \"15m\"\naffinity = \"30m\"",
            "",
            "",
            "",
        );
        let p = pick_with(&earlier, &r, None, "r", Size::Medium, None);
        let avoid = vec!["claude-b".to_string()];
        settle(&earlier, &state, &p, &avoid, Some("s"), now()).unwrap();
        history::record_pick(&log, &p, Size::Medium, now() - minutes(1)).unwrap();
        let loaded = Inputs::load(&plain, &log, &state, now()).unwrap();

        let tags = |p: &Pick| {
            p.delegates
                .iter()
                .map(|d| (d.target.clone(), d.reason.clone()))
                .collect::<Vec<_>>()
        };
        for route in ["r", "mixed"] {
            let before = tags(&pick_with(&plain, &r, None, route, Size::Medium, None));
            let after = tags(&pick_with(
                &plain,
                &r,
                Some(&loaded),
                route,
                Size::Medium,
                Some("s"),
            ));
            assert_eq!(before, after);
        }
        let p = pick_with(&plain, &r, Some(&loaded), "mixed", Size::Medium, Some("s"));
        assert_eq!(
            chosen(&p),
            ("codex", "balanced:10%<claude-b=20%,claude-c=30%,claude=40%")
        );
        assert!(p.skipped.is_empty());
    }

    fn parse(text: &str) -> std::result::Result<Config, String> {
        Config::parse(text, Path::new("routes.toml")).map_err(|e| e.to_string())
    }

    #[test]
    fn account_keys_are_validated() {
        let base = "version = 1\n[harnesses.claude]\n[harnesses.work]\n";
        let bad = |extra: &str| parse(&format!("{base}{extra}")).unwrap_err();
        let err = parse(&format!("{base}[harnesses.other]\naccount = \"nope\"\n")).unwrap_err();
        assert!(
            err.contains("harnesses.other.account \"nope\" must name a defined harness"),
            "{err}"
        );
        for weight in ["0", "1001", "-3"] {
            let err = parse(&format!("{base}[harnesses.other]\nweight = {weight}\n")).unwrap_err();
            assert!(err.contains("between 1 and 1000"), "{err}");
        }
        let err = bad("[harnesses.other]\npriority = \"high\"\n");
        assert!(
            err.contains("line 5") && err.contains("expected i64"),
            "{err}"
        );
        assert!(bad("[harnesses.other]\npriority = 1.5\n").contains("expected i64"));
        assert!(bad("[harnesses.other]\nexclude_models = [\"\"]\n").contains("exclude_models"));
        for span in ["15", "1.5h", "-5m", "m", "2d", "", " 5m", "5 m"] {
            let err = bad(&format!("[accounts]\ncooldown = \"{span}\"\n"));
            assert!(
                err.contains("0 or a whole number with m or h"),
                "{span:?}: {err}"
            );
            assert!(bad(&format!("[accounts]\naffinity = \"{span}\"\n")).contains("m or h"));
        }
        assert!(bad("[accounts]\nstrategy = \"random\"\n").contains("unknown variant `random`"));
        assert!(bad("[accounts]\nunknown = 1\n").contains("unknown"));
        let err = bad("[accounts.groups.ghost]\nstrategy = \"weighted\"\n");
        assert!(
            err.contains("accounts.groups.ghost is not the account group of any harness"),
            "{err}"
        );

        let ok = parse(&format!(
            "{base}[harnesses.pro]\naccount = \"claude\"\nenabled = false\npriority = -2\nweight = 1000\nexclude_models = [\"opus\"]\n\
             [accounts]\nstrategy = \"weighted\"\ncooldown = \"2h\"\naffinity = \"0\"\n[accounts.groups.claude]\nstrategy = \"fill-first\"\n"
        ))
        .unwrap();
        assert_eq!(ok.group_of("pro"), "claude");
        assert_eq!(ok.group_of("work"), "work");
        assert_eq!(ok.accounts.cooldown.duration(), Duration::hours(2));
        assert!(ok.accounts.affinity.is_off());
        assert_eq!(ok.harnesses["work"].weight, 1);
        assert!(ok.harnesses["work"].enabled);
    }

    #[test]
    fn shared_routes_may_set_account_keys() {
        let text = "version = 1\n[accounts]\ncooldown = \"15m\"\n[harnesses.claude]\n\
                    [harnesses.pro]\naccount = \"claude\"\nenabled = false\npriority = 2\nweight = 3\nexclude_models = [\"opus\"]\n";
        assert!(crate::config::parse_shared(text, Path::new("shared.toml")).is_ok());
    }
}

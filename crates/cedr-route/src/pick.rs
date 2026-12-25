//! The pick, manual tags, pool rows and route listings (docs/route.md, Pick and Route tag).

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::accounts::Inputs;
use crate::config::{Candidate, Config, Grant, LimitRow, Preview, Route, Strategy, WeighBy};
use crate::error::{Error, Result};
use crate::pool::{Pool, State, pool, pool_with, resolve, round_pct, versions};
use crate::readings::Readings;
use crate::switches::Product;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub const ALL: [Size; 3] = [Size::Small, Size::Medium, Size::Large];

    pub fn as_str(self) -> &'static str {
        match self {
            Size::Small => "small",
            Size::Medium => "medium",
            Size::Large => "large",
        }
    }

    /// What a pick of this size counts under `weigh_by = "size"` (docs/route.md, Accounts).
    pub fn units(self) -> u32 {
        match self {
            Size::Small => 1,
            Size::Medium => 3,
            Size::Large => 9,
        }
    }

    pub fn parse(s: &str) -> Result<Size> {
        match s {
            "small" => Ok(Size::Small),
            "medium" => Ok(Size::Medium),
            "large" => Ok(Size::Large),
            _ => Err(Error::Usage(format!(
                "size {s:?} is not small, medium or large"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct T3Target {
    #[serde(rename = "providerInstanceId")]
    pub provider_instance_id: String,
    pub model: String,
    pub options: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Delegate {
    pub requires: Vec<Grant>,
    /// The modes the target turns on: those asked for that the harness and model offer.
    pub modes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spare_for: Option<String>,
    pub id: String,
    pub target: String,
    pub harness: String,
    pub model: String,
    pub effort: String,
    pub state: State,
    pub reason: String,
    /// The model is a version the last evaluation did not list (docs/route.md, Preview versions).
    pub preview: bool,
    pub summary: String,
    pub tag: String,
    pub prefix: String,
    pub t3: T3Target,
}

/// How one account group shares its work (docs/route.md, Accounts).
#[derive(Debug, Clone, Serialize)]
pub struct GroupView {
    pub group: String,
    pub strategy: &'static str,
    pub weigh_by: &'static str,
    pub weigh_over: String,
    pub accounts: Vec<AccountView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountView {
    pub harness: String,
    pub paused: bool,
    pub state: State,
    #[serde(rename = "use")]
    pub usage: Option<f64>,
    /// Percent points left before the plan's nearest stop.
    pub room: Option<f64>,
    pub resets_at: Option<String>,
    pub priority: i64,
    pub weight: i64,
    /// Its weight as a percent of the group's plans that are not paused.
    pub share_pct: i64,
    /// What `weighted` has counted for it on this machine, in picks or size units.
    pub picks: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Pick {
    pub stop: bool,
    pub run: Option<String>,
    #[serde(skip)]
    pub judges: Option<String>,
    #[serde(skip)]
    pub escalates: Option<String>,
    pub route: String,
    pub work: String,
    pub role: String,
    pub rules: String,
    pub orchestrator: Option<String>,
    pub delegates: Vec<Delegate>,
    pub skipped: Vec<String>,
    pub reason: Option<String>,
    /// The product a person switched off, which is why there is no delegate (docs/switches.md).
    pub off: Option<Product>,
    /// A cascade route's judge and escalation; none when the work is kept.
    pub cascade: Option<Cascade>,
    /// Stale evaluation and failed readings sources, so an orchestrator sees them too.
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub council: bool,
}

/// Where a cascade's draft goes to be judged, and where work the judge escalates goes.
#[derive(Debug, Clone, Serialize)]
pub struct Cascade {
    pub judge: String,
    /// None: the orchestrator takes escalated work.
    pub escalate: Option<String>,
}

/// Everything a pick reads, so the CLI and the MCP server share one call.
pub struct Context<'a> {
    pub config: &'a Config,
    pub rules: &'a str,
    pub readings: &'a Readings,
    pub now: DateTime<Utc>,
    /// Copied into every pick so the caller cannot drop them.
    pub warnings: &'a [String],
    /// This machine's cooldowns, session bindings and recent picks (docs/route.md, Accounts);
    /// none behaves as an empty state.
    pub accounts: Option<&'a Inputs>,
}

/// Vendor identity for Council diversity. Plan aliases can explicitly name their vendor group.
pub fn vendor<'a>(config: &'a Config, harness: &'a str) -> &'a str {
    config
        .harnesses
        .get(harness)
        .and_then(|h| h.account.as_deref())
        .unwrap_or_else(|| harness.strip_suffix("-api").unwrap_or(harness))
}

/// A fresh pick id: `p-` and 12 lowercase hex characters.
pub fn new_id() -> String {
    let mut bytes = [0u8; 6];
    // The OS random source only fails on broken systems; a clock-derived id is still unique enough
    // to link a verdict to its pick.
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = Utc::now().timestamp_nanos_opt().unwrap_or_default();
        bytes.copy_from_slice(&nanos.to_le_bytes()[..6]);
    }
    format!(
        "p-{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

/// An eligible candidate in a tier, with its resolved model and pool.
struct Choice<'a> {
    requires: &'a [Grant],
    /// Modes the candidate asks for (docs/route.md, Modes).
    modes: &'a [String],
    harness: &'a str,
    model: String,
    /// `model` is a version the last evaluation did not list.
    preview: bool,
    effort: &'a str,
    pool: Pool,
    /// An API-key harness: ready, but after the tier's ready plans, so plan headroom is used first.
    api: bool,
}

impl Choice<'_> {
    /// Sort key for the least used plan; an unknown use sorts last and is shown as `?`.
    fn usage_key(&self) -> f64 {
        self.pool.usage.unwrap_or(1000.0)
    }

    /// Order within a tier: ready plans, then API keys, then plans by worsening state; then least used.
    fn rank(&self) -> (u8, f64) {
        let group = match (self.pool.state, self.api) {
            (State::Ready, false) => 0,
            (State::Ready, true) => 1,
            (State::Unknown, _) => 2,
            (State::Conserve, _) => 3,
            (State::Out, _) => 4,
            (State::Absent, _) => 5,
        };
        (group, if self.api { 0.0 } else { self.usage_key() })
    }

    /// The use shown in a balanced reason: `key` for an API key, `?` when unknown.
    fn shown(&self) -> String {
        match (self.api, self.pool.usage) {
            (true, _) => "key".to_string(),
            (false, Some(u)) => format!("{}%", round_pct(u)),
            (false, None) => "?".to_string(),
        }
    }
}

impl Context<'_> {
    /// A route's `requires` the orchestrator does not hold, which turns keeping the work into a stop.
    fn orchestrator_lacks(&self, route: &crate::config::Route) -> bool {
        route.requires.as_ref().is_some_and(|required| {
            self.config
                .orchestrator
                .as_ref()
                .is_none_or(|o| self.config.missing_grant(&o.harness, required).is_some())
        })
    }

    fn is_api(&self, harness: &str) -> bool {
        self.config
            .harnesses
            .get(harness)
            .is_some_and(|h| h.billing == crate::config::Billing::Api)
    }

    fn orchestrator(&self) -> Option<String> {
        let o = self.config.orchestrator.as_ref()?;
        let model = resolve(&o.harness, &o.model, self.readings).unwrap_or_else(|| o.model.clone());
        Some(pool(&o.harness, &model, self.readings, self.config, self.now).summary)
    }

    fn delegate(
        &self,
        route: &str,
        c: &Choice,
        reason: &str,
        orch: Option<&str>,
    ) -> Result<Delegate> {
        let (harness, model, p) = (c.harness, c.model.as_str(), &c.pool);
        let h = &self.config.harnesses[harness];
        // The model's own effort option, when a source lists it: an effort it does not offer
        // becomes the nearest it does, and the option id comes from it when the routes name none.
        let offered = self
            .readings
            .efforts
            .get(harness)
            .and_then(|m| m.get(model));
        let effort = match offered {
            Some(o) if !c.effort.is_empty() => {
                crate::t3::clamp_effort(c.effort, &o.values).unwrap_or(c.effort)
            }
            _ => c.effort,
        };
        let effort_option = h
            .effort_option
            .as_deref()
            .or(offered.map(|o| o.option.as_str()));
        let id = new_id();
        let target = format!("{harness}/{model}");
        let orch_part = orch.map(|o| format!("; {o}")).unwrap_or_default();
        let mut reason = reason.to_string();
        if c.preview {
            reason.push_str(" (preview)");
        }
        if effort != c.effort {
            reason.push_str(&format!(" ({} not offered)", c.effort));
        }
        let mut options = Map::new();
        if let Some(opt) = effort_option.filter(|_| !effort.is_empty()) {
            options.insert(opt.to_string(), Value::String(effort.to_string()));
        }
        // A mode turns on when the harness defines it and the model offers every option it sets;
        // a model no source lists options for is taken to offer them (docs/route.md, Modes).
        let listed = self
            .readings
            .options
            .get(harness)
            .and_then(|m| m.get(model));
        let mut modes = Vec::new();
        for mode in c.modes {
            let set = h
                .mode_options
                .get(mode)
                .filter(|set| listed.is_none_or(|ids| set.keys().all(|k| ids.contains(k))));
            match set {
                Some(set) => {
                    for (k, v) in set {
                        options.insert(k.clone(), v.to_json());
                    }
                    modes.push(mode.clone());
                }
                None => reason.push_str(&format!(" ({mode} not offered)")),
            }
        }
        // A granted pick runs under the vendor's access program, as the harness names it (docs/route.md, Grants).
        for g in c.requires {
            for (k, v) in h.grant_options.get(g).into_iter().flatten() {
                options.insert(k.clone(), Value::String(v.clone()));
            }
        }
        let mut effort_part = if effort.is_empty() {
            String::new()
        } else {
            format!(" {effort}")
        };
        for m in &modes {
            effort_part.push_str(&format!(" +{m}"));
        }
        Ok(Delegate {
            requires: c.requires.to_vec(),
            modes,
            spare_for: None,
            tag: format!(
                "[route {route} -> {target}{effort_part} | {reason} | {}{orch_part} | rules {} | pick {id}]",
                p.summary, self.rules
            ),
            id,
            target,
            harness: harness.to_string(),
            model: model.to_string(),
            effort: effort.to_string(),
            state: p.state,
            reason,
            preview: c.preview,
            summary: p.summary.clone(),
            prefix: h.brief_prefix.clone(),
            t3: T3Target {
                provider_instance_id: h.t3.clone().unwrap_or_else(|| harness.to_string()),
                model: model.to_string(),
                options,
            },
        })
    }

    /// The model a route target resolves to for a pick of `size`, and whether it is a preview
    /// version: one `[evaluation] models` does not list, held back to the newest listed version
    /// except for small trial picks or when the harness offers no listed version.
    pub(crate) fn resolve_for(
        &self,
        harness: &str,
        name: &str,
        size: Size,
    ) -> Option<(String, bool)> {
        let all = versions(harness, name, self.readings)?;
        let newest = all.first()?.clone();
        let mode = match &self.config.evaluation {
            Some(ev) if !ev.models.is_empty() => ev.preview,
            _ => Preview::Use,
        };
        if mode == Preview::Use || newest == name || self.config.evaluated(harness, &newest) {
            return Some((newest, false));
        }
        if mode == Preview::Trial && size == Size::Small {
            return Some((newest, true));
        }
        Some(
            match all.into_iter().find(|m| self.config.evaluated(harness, m)) {
                Some(held) => (held, false),
                None => (newest, true),
            },
        )
    }

    /// Walks the route's tiers in order. In a tier, eligible candidates compete: the best state
    /// wins, then the least used plan right now, so equally suited models spread work across every
    /// plan. `self` ends the walk with the orchestrator keeping the work. A council takes every
    /// eligible member.
    pub fn pick(&self, route_id: &str, size: Size, avoid: &[String]) -> Result<Pick> {
        self.pick_session(route_id, size, avoid, None)
    }

    /// `pick` for a session: with `[accounts] affinity` set, a key that picked recently keeps the
    /// account it started on.
    pub fn pick_session(
        &self,
        route_id: &str,
        size: Size,
        avoid: &[String],
        session: Option<&str>,
    ) -> Result<Pick> {
        let route = self.config.routes.get(route_id).ok_or_else(|| {
            let known: Vec<&str> = self.config.routes.keys().map(String::as_str).collect();
            Error::Usage(format!(
                "unknown route {route_id:?}; routes: {}",
                known.join(", ")
            ))
        })?;
        let orch = self.orchestrator();
        let mut result = Pick {
            stop: false,
            route: route_id.to_string(),
            work: route.work.clone(),
            role: route.role.clone(),
            rules: self.rules.to_string(),
            orchestrator: orch.clone(),
            delegates: Vec::new(),
            skipped: Vec::new(),
            reason: None,
            off: None,
            run: route
                .judge
                .as_ref()
                .map(|_| new_id().replacen("p-", "r-", 1)),
            judges: None,
            escalates: None,
            cascade: None,
            warnings: self.warnings.to_vec(),
            council: route.council,
        };
        let off = self.config.switched_off(route);
        if off.is_some() || !route.enabled {
            // Switching a route off must not let an orchestrator without its grants keep the work.
            result.stop = self.orchestrator_lacks(route);
            result.off = off.as_ref().map(|(product, _)| *product);
            let why = off.map_or_else(|| "disabled".to_string(), |(_, why)| why);
            result.reason = Some(if result.stop {
                format!("{why}; the orchestrator lacks the grants this work needs")
            } else {
                why
            });
            result.run = None;
            return Ok(result);
        }
        if route.council {
            return self.council_pick(result, route, size, avoid);
        }
        let mut size_limited = false;
        for group in tiers(&route.candidates) {
            if group[0].target == "self" {
                break;
            }
            let group: Vec<&Candidate> = group.iter().filter(|c| c.takes_size(size)).collect();
            size_limited |= group.is_empty();
            let mut options: Vec<Choice> = Vec::new();
            for c in &group {
                let (harness, name) = c.target.split_once('/').expect("validated target");
                if avoid.iter().any(|a| a == harness) {
                    result.skipped.push(format!("{harness}=avoided"));
                    continue;
                }
                if let Some(why) = self.resting(harness) {
                    result.skipped.push(format!("{harness}={why}"));
                    continue;
                }
                let required = c.requires.as_deref().unwrap_or_default();
                if let Some(g) = self.config.missing_grant(harness, required) {
                    result.skipped.push(format!("{harness}=ungranted:{g}"));
                    continue;
                }
                let Some((model, preview)) = self.resolve_for(harness, name, size) else {
                    result.skipped.push(format!("{harness}=unresolved"));
                    continue;
                };
                if self.config.excludes(harness, name, &model) {
                    result.skipped.push(format!("{harness}=excluded"));
                    continue;
                }
                let limits = self.config.limits(Some(harness), Some(route));
                let p = pool_with(
                    harness,
                    &model,
                    self.readings,
                    self.config,
                    self.now,
                    &limits,
                );
                if limits.takes(p.state, size) {
                    options.push(Choice {
                        requires: required,
                        modes: c.modes.as_deref().unwrap_or_default(),
                        harness,
                        model,
                        preview,
                        effort: &c.effort,
                        pool: p,
                        api: self.is_api(harness),
                    });
                } else {
                    result
                        .skipped
                        .push(format!("{harness}={}", p.state.as_str()));
                }
            }
            if options.is_empty() {
                continue;
            }
            let notes = self.narrow(&mut options, session);
            options.sort_by(|a, b| {
                let (ga, ua) = a.rank();
                let (gb, ub) = b.rank();
                ga.cmp(&gb).then(ua.total_cmp(&ub))
            });
            let mut reason = if !result.skipped.is_empty() {
                format!("fallback:{}", result.skipped.join(","))
            } else if group.len() > 1 {
                let others: Vec<String> = options[1..]
                    .iter()
                    .map(|o| format!("{}={}", o.harness, o.shown()))
                    .collect();
                let tail = if others.is_empty() {
                    String::new()
                } else {
                    format!("<{}", others.join(","))
                };
                format!("balanced:{}{tail}", options[0].shown())
            } else {
                "primary".to_string()
            };
            if let Some(note) = notes.get(options[0].harness) {
                reason.push_str(note);
            }
            result.delegates.push(self.delegate(
                route_id,
                &options[0],
                &reason,
                orch.as_deref(),
            )?);
            break;
        }
        if result.delegates.is_empty() {
            // Kept work records no pick, so a run would name nothing.
            result.run = None;
            result.stop = self.orchestrator_lacks(route);
            result.reason = Some(if result.stop {
                format!("no granted delegate: {}", result.skipped.join(", "))
            } else if !result.skipped.is_empty() {
                format!("no eligible delegate: {}", result.skipped.join(", "))
            } else if size_limited {
                format!("no candidate for {} work", size.as_str())
            } else {
                "orchestrator-only route".to_string()
            });
        } else if let Some(judge) = &route.judge {
            result.cascade = Some(Cascade {
                judge: judge.clone(),
                escalate: route.escalate.clone(),
            });
        }
        Ok(result)
    }

    /// Why a harness sits out every pick regardless of model: paused in the config, or resting
    /// after a pick named it in `avoid` (docs/route.md, Accounts).
    fn resting(&self, harness: &str) -> Option<&'static str> {
        if self.config.paused(harness) {
            return Some("paused");
        }
        let cooling = self
            .accounts
            .is_some_and(|a| a.cooling_until(harness, self.now).is_some());
        (cooling && !self.readings.rested.contains(harness)).then_some("cooling")
    }

    /// Narrows each account group's eligible harnesses to one, by the session's binding or else
    /// the group's strategy, before the tier is ranked across groups. Returns the reason suffix
    /// for each harness a narrowing chose.
    fn narrow(&self, options: &mut Vec<Choice>, session: Option<&str>) -> BTreeMap<String, String> {
        let empty = Inputs::default();
        let inputs = self.accounts.unwrap_or(&empty);
        let mut groups: Vec<&str> = Vec::new();
        for o in options.iter() {
            let group = self.config.group_of(o.harness);
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
        let mut notes = BTreeMap::new();
        for group in groups {
            let mut members: Vec<&str> = Vec::new();
            for o in options
                .iter()
                .filter(|o| self.config.group_of(o.harness) == group)
            {
                if !members.contains(&o.harness) {
                    members.push(o.harness);
                }
            }
            let bound = session
                .and_then(|key| inputs.bound(key, group, self.now))
                .filter(|h| members.contains(h));
            let strategy = self.config.strategy_of(group);
            let (keep, note) = match bound {
                Some(h) => (h, " (affinity)".to_string()),
                None if members.len() < 2 || strategy == Strategy::Balanced => continue,
                None => (
                    self.by_strategy(options, &members, group, strategy, inputs),
                    format!(" ({} {group})", strategy.as_str()),
                ),
            };
            let keep = keep.to_string();
            options.retain(|o| self.config.group_of(o.harness) != group || o.harness == keep);
            notes.insert(keep, note);
        }
        notes
    }

    /// The group's harness a strategy chooses; the best ranked when none is ready.
    fn by_strategy<'c>(
        &self,
        options: &[Choice<'c>],
        members: &[&'c str],
        group: &str,
        strategy: Strategy,
        inputs: &Inputs,
    ) -> &'c str {
        let best = |h: &str| {
            options
                .iter()
                .filter(|o| o.harness == h)
                .map(|o| o.rank())
                .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
                .expect("a member has a choice")
        };
        let ready: Vec<&'c str> = members
            .iter()
            .copied()
            .filter(|h| {
                options
                    .iter()
                    .any(|o| o.harness == *h && o.pool.state == State::Ready)
            })
            .collect();
        let by_rank = |pool: &[&'c str]| {
            pool.iter()
                .copied()
                .min_by(|a, b| {
                    let (ga, ua) = best(a);
                    let (gb, ub) = best(b);
                    ga.cmp(&gb).then(ua.total_cmp(&ub))
                })
                .expect("pool is not empty")
        };
        if ready.is_empty() {
            return by_rank(members);
        }
        let priority = |h: &str| self.config.harnesses.get(h).map_or(0, |h| h.priority);
        let weight = |h: &str| {
            self.config
                .harnesses
                .get(h)
                .map_or(1.0, |h| h.weight as f64)
        };
        // The pool of the harness's best ranked candidate, which is the one a pick would take.
        let pool_of = |h: &str| {
            &options
                .iter()
                .filter(|o| o.harness == h && o.pool.state == State::Ready)
                .min_by(|a, b| a.rank().1.total_cmp(&b.rank().1))
                .expect("a ready member has a ready choice")
                .pool
        };
        let lowest = |score: &dyn Fn(&str) -> f64| {
            let least = ready
                .iter()
                .map(|h| score(h))
                .min_by(f64::total_cmp)
                .expect("ready is not empty");
            let tied: Vec<&'c str> = ready
                .iter()
                .copied()
                .filter(|h| score(h) == least)
                .collect();
            by_rank(&tied)
        };
        match strategy {
            Strategy::Balanced => by_rank(&ready),
            Strategy::FillFirst => ready
                .iter()
                .copied()
                .reduce(|top, h| if priority(h) > priority(top) { h } else { top })
                .expect("ready is not empty"),
            Strategy::RoundRobin => ready
                .iter()
                .copied()
                .min_by_key(|h| inputs.last_pick(h))
                .expect("ready is not empty"),
            Strategy::Weighted => {
                let over = self.config.weigh_over(group).duration();
                let weigh_by = self.config.weigh_by(group);
                lowest(&|h| {
                    let done = match weigh_by {
                        WeighBy::Picks => f64::from(inputs.picks_over(h, self.now, over, |_| 1)),
                        WeighBy::Size => {
                            f64::from(inputs.picks_over(h, self.now, over, Size::units))
                        }
                        // An API key has no plan to use up, so it comes after every plan.
                        WeighBy::Use => pool_of(h).usage.unwrap_or(f64::INFINITY),
                    };
                    done / weight(h)
                })
            }
            Strategy::Headroom => {
                lowest(&|h| -pool_of(h).room.map_or(f64::NEG_INFINITY, |r| r * weight(h)))
            }
            Strategy::SoonestReset => lowest(&|h| {
                pool_of(h)
                    .resets_at
                    .map_or(f64::INFINITY, |at| at.timestamp() as f64)
            }),
        }
    }

    /// Each account group with two or more plans, or only `only`, as its strategy sees it now.
    pub fn account_groups(&self, only: Option<&str>) -> Result<Vec<GroupView>> {
        let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for h in self.config.harnesses.keys() {
            groups.entry(self.config.group_of(h)).or_default().push(h);
        }
        if let Some(name) = only.filter(|g| !groups.contains_key(g)) {
            return Err(Error::Usage(format!("unknown account group {name:?}")));
        }
        let empty = Inputs::default();
        let inputs = self.accounts.unwrap_or(&empty);
        Ok(groups
            .into_iter()
            .filter(|(g, members)| only.map_or(members.len() > 1, |o| o == *g))
            .map(|(group, members)| {
                let (by, over) = (self.config.weigh_by(group), self.config.weigh_over(group));
                let units = |s: Size| if by == WeighBy::Size { s.units() } else { 1 };
                let weight = |h: &str| self.config.harnesses[h].weight;
                // A paused plan takes no share, so the others split what it would have had.
                let total: i64 = members
                    .iter()
                    .filter(|h| !self.config.paused(h))
                    .map(|h| weight(h))
                    .sum();
                GroupView {
                    group: group.to_string(),
                    strategy: self.config.strategy_of(group).as_str(),
                    weigh_by: by.as_str(),
                    weigh_over: over.to_string(),
                    accounts: members
                        .into_iter()
                        .map(|h| {
                            let p = pool(h, "", self.readings, self.config, self.now);
                            let paused = self.config.paused(h);
                            AccountView {
                                harness: h.to_string(),
                                paused,
                                state: p.state,
                                usage: p.usage,
                                room: p.room,
                                resets_at: p
                                    .resets_at
                                    .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
                                priority: self.config.harnesses[h].priority,
                                weight: weight(h),
                                share_pct: if paused {
                                    0
                                } else {
                                    round_pct(weight(h) as f64 * 100.0 / total as f64)
                                },
                                picks: inputs.picks_over(h, self.now, over.duration(), units),
                            }
                        })
                        .collect(),
                }
            })
            .collect())
    }

    /// A tag for a model the user named: no routing decision, but the same record of pool state.
    /// A named version is kept; a family name gets its newest version.
    pub fn manual(&self, target: &str, effort: &str) -> Result<Pick> {
        let (harness, name) = target
            .split_once('/')
            .filter(|(h, n)| !n.is_empty() && self.config.harnesses.contains_key(*h))
            .ok_or_else(|| {
                Error::Usage(format!(
                    "{target:?} is not <harness>/<model> with a defined harness"
                ))
            })?;
        let offered = self
            .readings
            .models
            .get(harness)
            .is_some_and(|m| !m.is_empty());
        let model = match resolve(harness, name, self.readings) {
            Some(m) => m,
            None if offered => {
                return Err(Error::Usage(format!(
                    "{harness} offers no model matching {name:?}; check the harness's model list"
                )));
            }
            None => name.to_string(),
        };
        let orch = self.orchestrator();
        let choice = Choice {
            harness,
            requires: &[],
            modes: &[],
            pool: pool(harness, &model, self.readings, self.config, self.now),
            model,
            preview: false,
            effort,
            api: self.is_api(harness),
        };
        let delegate = self.delegate("manual", &choice, "user-named", orch.as_deref())?;
        Ok(Pick {
            stop: false,
            route: "manual".into(),
            work: String::new(),
            role: "general".into(),
            rules: self.rules.to_string(),
            orchestrator: orch,
            delegates: vec![delegate],
            skipped: Vec::new(),
            reason: None,
            off: None,
            run: None,
            judges: None,
            escalates: None,
            cascade: None,
            warnings: self.warnings.to_vec(),
            council: false,
        })
    }

    /// Council vacancies preserve candidate order; spares prefer a vendor not already seated.
    fn council_pick(
        &self,
        mut result: Pick,
        route: &Route,
        size: Size,
        avoid: &[String],
    ) -> Result<Pick> {
        let mut vacancies = Vec::new();
        for c in route
            .candidates
            .iter()
            .take_while(|c| c.target != "self")
            .filter(|c| !c.spare && c.takes_size(size))
        {
            match self.council_delegate(c, &result, route, size, avoid) {
                Ok(d) => result.delegates.push(d),
                Err(reason) => {
                    result.skipped.push(reason);
                    vacancies.push(c.target.clone());
                }
            }
        }
        let count = match route.spares.unwrap_or_default() {
            crate::config::Spares::All => vacancies.len(),
            crate::config::Spares::Quorum => vacancies
                .len()
                .min(route.quorum().saturating_sub(result.delegates.len())),
        };
        let mut spares: Vec<_> = route.candidates.iter().filter(|c| c.spare).collect();
        for vacancy in vacancies.into_iter().take(count) {
            while !spares.is_empty() {
                let index = spares
                    .iter()
                    .position(|c| {
                        let h = c.target.split_once('/').expect("validated").0;
                        let spare_vendor = vendor(self.config, h);
                        !result
                            .delegates
                            .iter()
                            .any(|d| vendor(self.config, &d.harness) == spare_vendor)
                    })
                    .unwrap_or(0);
                let c = spares.remove(index);
                if !c.takes_size(size) {
                    continue;
                }
                match self.council_delegate(c, &result, route, size, avoid) {
                    Ok(mut d) => {
                        d.spare_for = Some(vacancy.clone());
                        result.delegates.push(d);
                        break;
                    }
                    Err(reason) => result.skipped.push(reason),
                }
            }
        }
        if result.delegates.is_empty() {
            result.reason = Some(if route.candidates.iter().all(|c| c.target == "self") {
                "orchestrator-only route".to_string()
            } else {
                format!("no eligible delegate: {}", result.skipped.join(", "))
            });
        }
        Ok(result)
    }

    /// Fills one seat: its own plan, or with `share` the plan its account group's strategy and rank
    /// choose among the eligible ones. Errs with every plan's reason when none can take it.
    fn council_delegate(
        &self,
        c: &Candidate,
        result: &Pick,
        route: &Route,
        size: Size,
        avoid: &[String],
    ) -> std::result::Result<Delegate, String> {
        let (seat, name) = c.target.split_once('/').expect("validated");
        let mut options = Vec::new();
        let mut skipped = Vec::new();
        for harness in std::iter::once(seat).chain(c.share.iter().flatten().map(String::as_str)) {
            // A shared plan that another seat runs, or names as its own, on this model would review
            // the change twice.
            let model = self.resolve_for(harness, name, size).map(|(m, _)| m);
            let seated = result
                .delegates
                .iter()
                .any(|d| d.harness == harness && Some(&d.model) == model.as_ref());
            let claimed = route.candidates.iter().any(|o| {
                !std::ptr::eq(o, c)
                    && o.target.split_once('/').is_some_and(|(oh, on)| {
                        oh == harness && self.resolve_for(oh, on, size).map(|(m, _)| m) == model
                    })
            });
            if harness != seat && model.is_some() && (seated || claimed) {
                skipped.push(format!("{harness}=seated"));
                continue;
            }
            match self.council_choice(c, harness, name, route, size, avoid) {
                Ok(choice) => options.push(choice),
                Err(why) => skipped.push(why),
            }
        }
        if options.is_empty() {
            return Err(skipped.join(","));
        }
        let notes = self.narrow(&mut options, None);
        options.sort_by(|a, b| {
            let (ga, ua) = a.rank();
            let (gb, ub) = b.rank();
            ga.cmp(&gb).then(ua.total_cmp(&ub))
        });
        let choice = &options[0];
        let mut reason = if skipped.is_empty() {
            "council".to_string()
        } else {
            format!("council:fallback:{}", skipped.join(","))
        };
        if let Some(note) = notes.get(choice.harness) {
            reason.push_str(note);
        }
        self.delegate(
            &result.route,
            choice,
            &reason,
            result.orchestrator.as_deref(),
        )
        .map_err(|e| e.to_string())
    }

    /// Whether `harness` can take seat `c` at this size, and as what.
    fn council_choice<'c>(
        &self,
        c: &'c Candidate,
        harness: &'c str,
        name: &str,
        route: &Route,
        size: Size,
        avoid: &[String],
    ) -> std::result::Result<Choice<'c>, String> {
        if avoid.iter().any(|a| a == harness) {
            return Err(format!("{harness}=avoided"));
        }
        if let Some(why) = self.resting(harness) {
            return Err(format!("{harness}={why}"));
        }
        let required = c.requires.as_deref().unwrap_or_default();
        if let Some(g) = self.config.missing_grant(harness, required) {
            return Err(format!("{harness}=ungranted:{g}"));
        }
        let (model, preview) = self
            .resolve_for(harness, name, size)
            .ok_or_else(|| format!("{harness}=unresolved"))?;
        if self.config.excludes(harness, name, &model) {
            return Err(format!("{harness}=excluded"));
        }
        let limits = self.config.limits(Some(harness), Some(route));
        let p = pool_with(
            harness,
            &model,
            self.readings,
            self.config,
            self.now,
            &limits,
        );
        if !limits.takes(p.state, size) {
            return Err(format!("{harness}={}", p.state.as_str()));
        }
        Ok(Choice {
            harness,
            model,
            preview,
            effort: &c.effort,
            requires: required,
            modes: c.modes.as_deref().unwrap_or_default(),
            pool: p,
            api: self.is_api(harness),
        })
    }

    /// Named members retain configured effort but have no spare replacements.
    pub fn council_members(
        &self,
        route_id: &str,
        size: Size,
        avoid: &[String],
        members: &[String],
    ) -> Result<Pick> {
        let mut config = self.config.clone();
        let route = config
            .routes
            .get_mut(route_id)
            .ok_or_else(|| Error::Usage(format!("unknown route {route_id:?}")))?;
        let mut candidates = Vec::new();
        for target in members {
            let (h, m) = target
                .split_once('/')
                .filter(|(h, m)| self.config.harnesses.contains_key(*h) && !m.is_empty())
                .ok_or_else(|| {
                    Error::Usage(format!("{target:?} is not <defined harness>/<model>"))
                })?;
            // The harness's own seat wins; a seat that shares with it is the fallback, so
            // the member keeps that seat's effort, grants and modes.
            let same_model = |c: &&Candidate| {
                self.resolve_for(h, c.target.split_once('/').expect("validated").1, size)
                    .zip(self.resolve_for(h, m, size))
                    .is_some_and(|(a, b)| a.0 == b.0)
            };
            let (effort, requires, modes) = route
                .candidates
                .iter()
                .find(|c| {
                    c.target == *target || (c.target.starts_with(&format!("{h}/")) && same_model(c))
                })
                .or_else(|| {
                    route
                        .candidates
                        .iter()
                        .find(|c| c.share.iter().flatten().any(|s| s == h) && same_model(c))
                })
                .map(|c| (c.effort.clone(), c.requires.clone(), c.modes.clone()))
                .unwrap_or_default();
            if !candidates.iter().any(|c: &Candidate| c.target == *target) {
                candidates.push(Candidate {
                    target: target.clone(),
                    effort,
                    requires,
                    modes,
                    tier: None,
                    sizes: None,
                    spare: false,
                    share: None,
                });
            }
        }
        route.candidates = candidates;
        Context {
            config: &config,
            rules: self.rules,
            readings: self.readings,
            now: self.now,
            warnings: self.warnings,
            accounts: self.accounts,
        }
        .pick(route_id, size, avoid)
    }

    /// What a route would do at each size right now and why, without recording anything.
    pub fn show(&self, route_id: &str) -> Result<RouteView> {
        let picks = Size::ALL
            .iter()
            .map(|&size| {
                let p = self.pick(route_id, size, &[])?;
                Ok(SizePick {
                    size,
                    targets: p.delegates.iter().map(|d| d.target.clone()).collect(),
                    reason: p
                        .delegates
                        .first()
                        .map(|d| d.reason.clone())
                        .or(p.reason)
                        .unwrap_or_default(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let route = &self.config.routes[route_id];
        let candidates = route
            .candidates
            .iter()
            .map(|c| self.candidate_view(route, c))
            .collect();
        Ok(RouteView {
            requires: route.requires.clone().unwrap_or_default(),
            id: route_id.to_string(),
            work: route.work.clone(),
            enabled: route.enabled,
            council: route.council,
            role: route.role.clone(),
            rules: self.rules.to_string(),
            picks,
            candidates,
        })
    }

    fn candidate_view(&self, route: &Route, c: &Candidate) -> CandidateView {
        let mut view = CandidateView {
            requires: c.requires.clone().unwrap_or_default(),
            granted: true,
            target: c.target.clone(),
            effort: c.effort.clone(),
            modes: c.modes.clone().unwrap_or_default(),
            tier: c.tier,
            sizes: c.sizes.clone(),
            share: c.share.clone().unwrap_or_default(),
            model: None,
            state: None,
            summary: None,
            takes: Vec::new(),
            thresholds: Vec::new(),
        };
        let Some((harness, name)) = c.target.split_once('/') else {
            return view;
        };
        let limits = self.config.limits(Some(harness), Some(route));
        view.thresholds = limits.rows();
        view.granted = self.config.missing_grant(harness, &view.requires).is_none();
        let Some((model, _)) = self.resolve_for(harness, name, Size::Medium) else {
            return view;
        };
        let p = pool_with(
            harness,
            &model,
            self.readings,
            self.config,
            self.now,
            &limits,
        );
        // A preview version can make one size resolve to another model, with other windows.
        view.takes = Size::ALL
            .into_iter()
            .filter(|&s| {
                view.granted
                    && c.takes_size(s)
                    && self.resolve_for(harness, name, s).is_some_and(|(m, _)| {
                        let here =
                            pool_with(harness, &m, self.readings, self.config, self.now, &limits);
                        limits.takes(here.state, s)
                    })
            })
            .collect();
        view.model = Some(model);
        view.state = Some(p.state);
        view.summary = Some(p.summary);
        view
    }

    /// The model ids each harness offers, from the readings and the config's own lists.
    pub fn models(&self) -> Vec<ModelRow> {
        self.config
            .harnesses
            .keys()
            .map(|harness| ModelRow {
                harness: harness.clone(),
                models: self
                    .readings
                    .models
                    .get(harness)
                    .cloned()
                    .unwrap_or_default(),
            })
            .collect()
    }

    /// Each harness's shared windows, then one row per model window a route uses, whose state
    /// includes that window as a pick for its models would.
    pub fn pools(&self) -> Vec<PoolRow> {
        let routed: Vec<String> = self
            .config
            .routes
            .values()
            .flat_map(|r| r.candidates.iter().flat_map(Candidate::targets))
            .collect();
        let mut rows = Vec::new();
        for harness in self.config.harnesses.keys() {
            let mut families: Vec<&str> =
                crate::pool::model_windows(harness, self.readings, self.config)
                    .into_iter()
                    .map(|(_, f)| f)
                    .filter(|f| {
                        routed.iter().any(|t| {
                            // A family name ("opus") stands for every offered version, any of
                            // which a pick may use (an evaluation can hold back the newest).
                            t.split_once('/').is_some_and(|(h, m)| {
                                h == harness
                                    && (crate::pool::in_family(m, f)
                                        || crate::pool::versions(harness, m, self.readings)
                                            .is_some_and(|ids| {
                                                ids.iter().any(|id| crate::pool::in_family(id, f))
                                            }))
                            })
                        })
                    })
                    .collect();
            families.sort_unstable();
            families.dedup();
            for family in std::iter::once("").chain(families) {
                let p = pool(harness, family, self.readings, self.config, self.now);
                rows.push(PoolRow {
                    harness: harness.clone(),
                    family: family.to_string(),
                    state: p.state,
                    summary: p.summary,
                    usage: p.usage.map(|u| (u * 10.0).round() / 10.0),
                    cooling_until: self
                        .accounts
                        .and_then(|a| a.cooling_until(harness, self.now))
                        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
                });
            }
        }
        rows
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolRow {
    pub harness: String,
    pub family: String,
    pub state: State,
    pub summary: String,
    #[serde(rename = "use")]
    pub usage: Option<f64>,
    /// When the harness's rest after an `avoid` ends; written only while it is resting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cooling_until: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelRow {
    pub harness: String,
    pub models: Vec<String>,
}

/// `cedr route show`: docs/route.md, Commands.
#[derive(Debug, Clone, Serialize)]
pub struct RouteView {
    pub requires: Vec<Grant>,
    pub id: String,
    pub work: String,
    pub enabled: bool,
    pub council: bool,
    pub role: String,
    pub rules: String,
    pub picks: Vec<SizePick>,
    pub candidates: Vec<CandidateView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SizePick {
    pub size: Size,
    /// Empty when the work is kept.
    pub targets: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateView {
    pub requires: Vec<Grant>,
    pub granted: bool,
    pub target: String,
    pub effort: String,
    /// The modes it asks for; empty when it names none.
    pub modes: Vec<String>,
    pub tier: Option<i64>,
    pub sizes: Option<Vec<Size>>,
    /// The plans that may take this council seat instead; empty when it names none.
    pub share: Vec<String>,
    pub model: Option<String>,
    pub state: Option<State>,
    pub summary: Option<String>,
    /// The sizes it would accept now.
    pub takes: Vec<Size>,
    pub thresholds: Vec<LimitRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteRow {
    pub requires: Vec<Grant>,
    pub id: String,
    pub work: String,
    pub enabled: bool,
    pub council: bool,
    pub role: String,
    pub tiers: Vec<Vec<String>>,
    pub judge: Option<String>,
    pub escalate: Option<String>,
}

/// Consecutive candidates sharing a `tier` value form one group; a candidate without one stands alone.
pub fn tiers(candidates: &[Candidate]) -> Vec<&[Candidate]> {
    let mut groups: Vec<&[Candidate]> = Vec::new();
    let mut start = 0;
    for i in 1..=candidates.len() {
        let joins = i < candidates.len()
            && candidates[i].tier.is_some()
            && candidates[i].tier == candidates[i - 1].tier;
        if !joins {
            groups.push(&candidates[start..i]);
            start = i;
        }
    }
    groups
}

pub fn grant_names(grants: &[Grant]) -> String {
    grants
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Routes with their tier chains, sorted by id.
pub fn list(config: &Config) -> Vec<RouteRow> {
    config
        .routes
        .iter()
        .map(|(id, r): (&String, &Route)| RouteRow {
            requires: r.requires.clone().unwrap_or_default(),
            id: id.clone(),
            work: r.work.clone(),
            enabled: r.enabled,
            council: r.council,
            role: r.role.clone(),
            tiers: tiers(&r.candidates)
                .into_iter()
                .map(|g| {
                    g.iter()
                        .map(|c| match &c.requires {
                            Some(req) => format!("{} [requires {}]", c.target, grant_names(req)),
                            None => c.target.clone(),
                        })
                        .collect()
                })
                .collect(),
            judge: r.judge.clone(),
            escalate: r.escalate.clone(),
        })
        .collect()
}

/// A warning when the last evaluation is older than `stale_days` or not a date. Without `last` there
/// is nothing to age: a file can carry only the evaluated models for the preview gate.
pub fn stale_evaluation(config: &Config, now: DateTime<Utc>) -> Option<String> {
    let ev = config.evaluation.as_ref()?;
    let last = chrono::NaiveDate::parse_from_str(ev.last.as_deref()?, "%Y-%m-%d").ok();
    let Some(last) = last else {
        return Some(
            "routes.toml has no valid [evaluation] last date; re-run the route evaluation".into(),
        );
    };
    let age = (now.date_naive() - last).num_days();
    (age > ev.stale_days).then(|| format!("the route evaluation is {age} days old; re-run it"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    const CONFIG: &str = r#"version = 1
[orchestrator]
harness = "claude"
model = "opus"
[harnesses.claude]
expect = ["five_hour", "seven_day"]
effort_option = "effort"
t3 = "claudeAgent"
[harnesses.codex]
expect = ["primary"]
effort_option = "reasoningEffort"
[harnesses.antigravity]
brief_prefix = "Load the workstation-rules skill first"

[routes."review.code"]
role = "review"
candidates = [
  { target = "codex/sol", effort = "high", tier = 1 },
  { target = "claude/sonnet", effort = "high", tier = 1 },
  { target = "antigravity/argon-high", tier = 2 },
  { target = "self" },
]
[routes.council]
council = true
candidates = [
  { target = "codex/sol", effort = "high" },
  { target = "claude/opus", effort = "high" },
  { target = "antigravity/argon-high" },
]
[routes.design]
candidates = [{ target = "self" }]
[routes.off]
enabled = false
candidates = [{ target = "codex/sol" }]
"#;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-10-29T02:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn setup(codex: f64, claude_week: f64, argon_fresh: bool) -> (Config, Readings) {
        let config = Config::parse(CONFIG, Path::new("t.toml")).unwrap();
        let mut r = Readings::default();
        let argon_at = if argon_fresh {
            "2026-10-29T01:59:00Z"
        } else {
            "2026-10-29T01:00:00Z"
        };
        r.merge(&config, &json!({
            "harnesses": [
                {"harness": "codex", "fetchedAt": "2026-10-29T01:59:00Z", "windows": [
                    {"id": "primary", "kind": "weekly", "percent": codex, "resetsAt": "2026-11-04T00:00:00Z"}]},
                {"harness": "claude", "fetchedAt": "2026-10-29T01:59:00Z", "windows": [
                    {"id": "five_hour", "kind": "session", "percent": 5, "resetsAt": "2026-10-29T05:00:00Z"},
                    {"id": "seven_day", "kind": "weekly", "percent": claude_week, "resetsAt": "2026-11-02T00:00:00Z"}]},
                {"harness": "antigravity", "fetchedAt": argon_at, "windows": [
                    {"id": "weekly", "kind": "weekly", "percent": 3, "resetsAt": "2026-11-02T00:00:00Z"}]}
            ],
            "models": {
                "codex": ["gpt-6.1-sol", "gpt-6-sol"],
                "claude": ["claude-opus-5-5", "claude-sonnet-5-5"],
                "antigravity": ["gemini-4-argon-high"]
            }
        }));
        (config, r)
    }

    fn pick(config: &Config, r: &Readings, route: &str, size: Size, avoid: &[&str]) -> Pick {
        let ctx = Context {
            config,
            rules: "abc1234",
            readings: r,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        let avoid: Vec<String> = avoid.iter().map(|s| s.to_string()).collect();
        ctx.pick(route, size, &avoid).unwrap()
    }

    #[test]
    fn balances_a_tier_toward_the_least_used_plan() {
        let (c, r) = setup(40.0, 20.0, true);
        let p = pick(&c, &r, "review.code", Size::Medium, &[]);
        let d = &p.delegates[0];
        assert_eq!(
            (d.target.as_str(), d.reason.as_str()),
            ("claude/claude-sonnet-5-5", "balanced:20%<codex=40%")
        );
        assert_eq!(d.t3.provider_instance_id, "claudeAgent");
        assert_eq!(
            d.t3.options,
            json!({"effort": "high"}).as_object().unwrap().clone()
        );
        assert!(d.tag.starts_with(
            "[route review.code -> claude/claude-sonnet-5-5 high | balanced:20%<codex=40% | claude s5% w20%; claude s5% w20% | rules abc1234 | pick p-"
        ), "{}", d.tag);
    }

    #[test]
    fn falls_back_to_the_next_tier_and_names_what_was_skipped() {
        let (c, r) = setup(95.0, 91.0, true);
        let p = pick(&c, &r, "review.code", Size::Medium, &[]);
        let d = &p.delegates[0];
        assert_eq!(
            (d.target.as_str(), d.reason.as_str()),
            (
                "antigravity/gemini-4-argon-high",
                "fallback:codex=out,claude=out"
            )
        );
        assert_eq!(d.prefix, "Load the workstation-rules skill first");
        assert!(d.t3.options.is_empty());
    }

    #[test]
    fn unknown_pools_take_medium_work_but_not_large() {
        let (c, r) = setup(95.0, 91.0, false);
        assert_eq!(
            pick(&c, &r, "review.code", Size::Medium, &[]).delegates[0].harness,
            "antigravity"
        );
        let large = pick(&c, &r, "review.code", Size::Large, &[]);
        assert!(large.delegates.is_empty());
        assert_eq!(
            large.reason.as_deref(),
            Some("no eligible delegate: codex=out, claude=out, antigravity=unknown")
        );
    }

    #[test]
    fn conserve_pools_take_only_small_work() {
        let (c, r) = setup(87.0, 95.0, true);
        assert_eq!(
            pick(&c, &r, "review.code", Size::Small, &[]).delegates[0].harness,
            "codex"
        );
        assert_eq!(
            pick(&c, &r, "review.code", Size::Medium, &[]).delegates[0].harness,
            "antigravity"
        );
    }

    #[test]
    fn avoided_harnesses_are_skipped() {
        let (c, r) = setup(10.0, 20.0, true);
        let d = &pick(&c, &r, "review.code", Size::Medium, &["claude"]).delegates[0];
        assert_eq!(
            (d.harness.as_str(), d.reason.as_str()),
            ("codex", "fallback:claude=avoided")
        );
    }

    #[test]
    fn councils_take_every_eligible_member_and_report_the_rest() {
        let (c, r) = setup(10.0, 95.0, true);
        let p = pick(&c, &r, "council", Size::Medium, &[]);
        let got: Vec<&str> = p.delegates.iter().map(|d| d.harness.as_str()).collect();
        assert_eq!(got, ["codex", "antigravity"]);
        assert_eq!(p.skipped, ["claude=out"]);
        assert!(p.delegates.iter().all(|d| d.reason == "council"));
        assert_ne!(p.delegates[0].id, p.delegates[1].id);
    }

    #[test]
    fn disabled_and_orchestrator_only_routes_keep_the_work() {
        let (c, r) = setup(10.0, 20.0, true);
        assert_eq!(
            pick(&c, &r, "off", Size::Medium, &[]).reason.as_deref(),
            Some("disabled")
        );
        assert_eq!(
            pick(&c, &r, "design", Size::Medium, &[]).reason.as_deref(),
            Some("orchestrator-only route")
        );
    }

    #[test]
    fn an_effort_the_model_does_not_offer_becomes_the_nearest_it_does() {
        let (c, mut r) = setup(10.0, 20.0, true);
        r.merge(
            &c,
            &json!({"efforts": {
                "codex": {"gpt-6.1-sol": {"option": "reasoningEffort", "values": ["low", "medium", "high", "xhigh"]}},
                "antigravity": {"gemini-4-argon-high": {"option": "effort", "values": ["low", "high"]}}}}),
        );
        let ctx = Context {
            config: &c,
            rules: "abc1234",
            readings: &r,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        let d = &ctx.manual("codex/gpt-6.1-sol", "max").unwrap().delegates[0];
        assert_eq!(d.effort, "xhigh");
        assert_eq!(
            d.t3.options,
            json!({"reasoningEffort": "xhigh"})
                .as_object()
                .cloned()
                .unwrap()
        );
        assert!(d.reason.ends_with("(max not offered)"), "{}", d.reason);
        assert!(
            d.tag
                .starts_with("[route manual -> codex/gpt-6.1-sol xhigh |"),
            "{}",
            d.tag
        );
        // A harness whose routes name no effort option takes the model's own.
        let d = &ctx
            .manual("antigravity/gemini-4-argon-high", "high")
            .unwrap()
            .delegates[0];
        assert_eq!(
            d.t3.options,
            json!({"effort": "high"}).as_object().cloned().unwrap()
        );
        // A model no source lists efforts for keeps the effort as given.
        assert_eq!(
            ctx.manual("codex/gpt-6-sol", "max").unwrap().delegates[0].effort,
            "max"
        );
    }

    #[test]
    fn a_mode_turns_on_only_where_the_model_offers_its_options() {
        let text = CONFIG.replace(
            "t3 = \"claudeAgent\"\n",
            "t3 = \"claudeAgent\"\nmode_options = { ultracode = { ultracode = true } }\n",
        ) + "[routes.deep]\ncandidates = [{ target = \"claude/opus\", effort = \"max\", modes = [\"ultracode\"] }]\n";
        let config = Config::parse(&text, Path::new("t.toml")).unwrap();
        let (_, base) = setup(10.0, 20.0, true);
        let delegate =
            |r: &Readings| pick(&config, r, "deep", Size::Medium, &[]).delegates[0].clone();

        // No source lists the model's options, so the mode is taken as offered.
        let d = delegate(&base);
        assert_eq!(d.modes, ["ultracode"]);
        assert_eq!(
            d.t3.options,
            json!({"effort": "max", "ultracode": true})
                .as_object()
                .cloned()
                .unwrap()
        );
        assert!(
            d.tag.contains("-> claude/claude-opus-5-5 max +ultracode |"),
            "{}",
            d.tag
        );

        let mut offered = base.clone();
        offered.merge(&config, &json!({"options": {"claude": {"claude-opus-5-5": ["effort", "ultracode", "fastMode"]}}}));
        assert_eq!(delegate(&offered).modes, ["ultracode"]);

        let mut lacking = base.clone();
        lacking.merge(
            &config,
            &json!({"options": {"claude": {"claude-opus-5-5": ["effort"]}}}),
        );
        let d = delegate(&lacking);
        assert!(d.modes.is_empty());
        assert_eq!(
            d.t3.options,
            json!({"effort": "max"}).as_object().cloned().unwrap()
        );
        assert!(
            d.reason.ends_with("(ultracode not offered)"),
            "{}",
            d.reason
        );

        // A model that lists no options at all offers no modes either.
        let mut none = base.clone();
        none.merge(
            &config,
            &json!({"options": {"claude": {"claude-opus-5-5": []}}}),
        );
        assert!(delegate(&none).modes.is_empty());
    }

    #[test]
    fn manual_keeps_named_versions_and_rejects_unknown_models() {
        let (c, r) = setup(10.0, 20.0, true);
        let ctx = Context {
            config: &c,
            rules: "abc1234",
            readings: &r,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        assert_eq!(
            ctx.manual("codex/gpt-6-sol", "").unwrap().delegates[0].model,
            "gpt-6-sol"
        );
        assert_eq!(
            ctx.manual("codex/sol", "low").unwrap().delegates[0].model,
            "gpt-6.1-sol"
        );
        assert!(ctx.manual("codex/astra", "").is_err());
        assert!(ctx.manual("grok/x", "").is_err());
    }

    #[test]
    fn api_keys_come_after_ready_plans_but_before_unknown_ones() {
        let text = CONFIG.replace(
            "[harnesses.antigravity]",
            "[harnesses.codex-api]\nbilling = \"api\"\neffort_option = \"reasoningEffort\"\nmodels = [\"gpt-6.1-sol\"]\n[harnesses.antigravity]",
        ).replace(
            "  { target = \"claude/sonnet\", effort = \"high\", tier = 1 },\n  { target = \"antigravity",
            "  { target = \"claude/sonnet\", effort = \"high\", tier = 1 },\n  { target = \"codex-api/sol\", effort = \"high\", tier = 1 },\n  { target = \"antigravity",
        );
        let pick_with = |codex: f64, claude: f64, fresh: bool| {
            let (_, base) = setup(codex, claude, fresh);
            let config = Config::parse(&text, Path::new("t.toml")).unwrap();
            let mut r = base.clone();
            r.fill_models(&config);
            if !fresh {
                r.entries.get_mut("claude").unwrap().fetched_at = None;
            }
            pick(&config, &r, "review.code", Size::Medium, &[]).delegates[0].clone()
        };
        let d = pick_with(40.0, 20.0, true);
        assert_eq!(
            (d.harness.as_str(), d.reason.as_str()),
            ("claude", "balanced:20%<codex=40%,codex-api=key")
        );
        let d = pick_with(95.0, 95.0, true);
        assert_eq!(
            (d.harness.as_str(), d.reason.as_str(), d.summary.as_str()),
            (
                "codex-api",
                "fallback:codex=out,claude=out",
                "codex-api api key"
            )
        );
        let d = pick_with(95.0, 20.0, false);
        assert_eq!(
            d.harness, "codex-api",
            "a key beats a plan whose state is unknown"
        );
    }

    #[test]
    fn an_evaluation_without_a_last_date_is_never_stale() {
        let now = Utc::now();
        let with = |ev: &str| {
            Config::parse(
                &format!("version = 1\n[evaluation]\n{ev}"),
                Path::new("t.toml"),
            )
            .unwrap()
        };
        assert_eq!(
            stale_evaluation(&with("models = [\"codex/gpt-6.1-sol\"]\n"), now),
            None
        );
        assert!(stale_evaluation(&with("last = \"soon\"\n"), now).is_some());
    }

    /// Codex offers gpt-6.2-sol, gpt-6.1-sol and gpt-6-sol; the evaluation lists only gpt-6.1-sol.
    fn preview_setup(mode: &str, listed: &str) -> (Config, Readings) {
        let text = CONFIG.replace(
            "[orchestrator]",
            &format!("[evaluation]\nmodels = [{listed}]\npreview = \"{mode}\"\n[orchestrator]"),
        );
        let config = Config::parse(&text, Path::new("t.toml")).unwrap();
        let (_, mut r) = setup(10.0, 95.0, true);
        r.models.insert(
            "codex".into(),
            vec![
                "gpt-6.2-sol".into(),
                "gpt-6.1-sol".into(),
                "gpt-6-sol".into(),
            ],
        );
        (config, r)
    }

    fn picked(c: &Config, r: &Readings, size: Size) -> (String, bool, String) {
        let d = pick(c, r, "review.code", size, &[]).delegates[0].clone();
        (d.model, d.preview, d.reason)
    }

    #[test]
    fn trial_holds_preview_versions_back_except_for_small_picks() {
        let (c, r) = preview_setup("trial", "\"codex/gpt-6.1-sol\"");
        assert_eq!(
            picked(&c, &r, Size::Medium),
            ("gpt-6.1-sol".into(), false, "fallback:claude=out".into())
        );
        assert_eq!(
            picked(&c, &r, Size::Small),
            (
                "gpt-6.2-sol".into(),
                true,
                "fallback:claude=out (preview)".into()
            )
        );
    }

    #[test]
    fn hold_and_use_never_and_always_take_the_newest() {
        let (c, r) = preview_setup("hold", "\"codex/gpt-6.1-sol\"");
        assert_eq!(picked(&c, &r, Size::Small).0, "gpt-6.1-sol");
        let (c, r) = preview_setup("use", "\"codex/gpt-6.1-sol\"");
        assert_eq!(
            picked(&c, &r, Size::Medium),
            ("gpt-6.2-sol".into(), false, "fallback:claude=out".into())
        );
    }

    #[test]
    fn a_family_with_no_listed_version_uses_its_preview_for_every_size() {
        let (c, r) = preview_setup("hold", "\"claude/claude-opus-5-5\"");
        assert_eq!(
            picked(&c, &r, Size::Large),
            (
                "gpt-6.2-sol".into(),
                true,
                "fallback:claude=out (preview)".into()
            )
        );
    }

    #[test]
    fn evaluated_entries_match_harness_aliases() {
        let text = CONFIG.replace(
            "t3 = \"claudeAgent\"",
            "t3 = \"claudeAgent\"\naliases = [\"claudeAgent\"]",
        );
        let c = Config::parse(
            &text.replace(
                "[orchestrator]",
                "[evaluation]\nmodels = [\"claudeAgent/claude-sonnet-5-5\"]\n[orchestrator]",
            ),
            Path::new("t.toml"),
        )
        .unwrap();
        let (_, mut r) = setup(95.0, 10.0, true);
        r.models.insert(
            "claude".into(),
            vec!["claude-sonnet-5-6".into(), "claude-sonnet-5-5".into()],
        );
        let d = &pick(&c, &r, "review.code", Size::Medium, &[]).delegates[0];
        assert_eq!((d.model.as_str(), d.preview), ("claude-sonnet-5-5", false));
    }

    #[test]
    fn an_exact_id_in_a_route_is_never_in_preview() {
        let (_, r) = preview_setup("hold", "\"codex/gpt-6.1-sol\"");
        let text = CONFIG
            .replace("codex/sol\", effort = \"high\", tier = 1", "codex/gpt-6.2-sol\", effort = \"high\", tier = 1")
            .replace("[orchestrator]", "[evaluation]\nmodels = [\"codex/gpt-6.1-sol\"]\npreview = \"hold\"\n[orchestrator]");
        let exact = Config::parse(&text, Path::new("t.toml")).unwrap();
        assert_eq!(
            picked(&exact, &r, Size::Large),
            ("gpt-6.2-sol".into(), false, "fallback:claude=out".into())
        );
    }

    #[test]
    fn cascade_routes_name_their_judge_and_escalation() {
        let text = format!(
            "{CONFIG}[routes.impl]\njudge = \"review.code\"\ncandidates = [{{ target = \"codex/sol\" }}, {{ target = \"self\" }}]\n"
        );
        let c = Config::parse(&text, Path::new("t.toml")).unwrap();
        let (_, r) = setup(10.0, 20.0, true);
        let p = pick(&c, &r, "impl", Size::Medium, &[]);
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(
            v["cascade"],
            json!({"judge": "review.code", "escalate": null})
        );
        assert_eq!(v["delegates"][0]["preview"], json!(false));
        let kept = pick(&c, &r, "impl", Size::Medium, &["codex"]);
        assert!(kept.delegates.is_empty() && kept.cascade.is_none() && kept.run.is_none());
        assert!(
            pick(&c, &r, "review.code", Size::Medium, &[])
                .cascade
                .is_none()
        );
    }

    #[test]
    fn untiered_candidates_stand_alone() {
        let (c, _) = setup(0.0, 0.0, true);
        let groups: Vec<usize> = tiers(&c.routes["review.code"].candidates)
            .iter()
            .map(|g| g.len())
            .collect();
        assert_eq!(groups, [2, 1, 1]);
        assert_eq!(tiers(&c.routes["council"].candidates).len(), 3);
    }

    #[test]
    fn a_route_can_use_all_of_one_plan_and_leave_room_on_another() {
        let text = r#"version = 1
[harnesses.codex]
expect = ["primary"]
[harnesses.muse]
expect = ["weekly"]
[routes."review.council"]
council = true
quorum = 1
candidates = [{ target = "codex/sol" }, { target = "muse/wonder" }]
[routes."review.council".harness_thresholds.codex]
weekly_conserve = 95
weekly_out = 98
[routes."review.council".harness_thresholds.muse]
weekly_conserve = 40
weekly_out = 50
"#;
        let config = Config::parse(text, Path::new("t.toml")).unwrap();
        let mut readings = Readings::default();
        readings.merge(&config, &json!({
            "harnesses": [
                {"harness": "codex", "fetchedAt": "2026-10-29T01:59:00Z", "windows": [
                    {"id": "primary", "kind": "weekly", "percent": 92, "resetsAt": "2026-11-02T00:00:00Z"}]},
                {"harness": "muse", "fetchedAt": "2026-10-29T01:59:00Z", "windows": [
                    {"id": "weekly", "kind": "weekly", "percent": 60, "resetsAt": "2026-11-02T00:00:00Z"}]}],
            "models": {"codex": ["gpt-6-sol"], "muse": ["muse-wonder-1"]}
        }));
        let c = Context {
            config: &config,
            rules: "x",
            readings: &readings,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        let pick = c.pick("review.council", Size::Large, &[]).unwrap();
        let chosen: Vec<&str> = pick.delegates.iter().map(|d| d.harness.as_str()).collect();
        assert_eq!(
            chosen,
            ["codex"],
            "muse is past its stop at 60%, codex not yet at 92%"
        );
    }

    #[test]
    fn route_thresholds_and_sizes_shape_the_pick() {
        let text = r#"version = 1
[harnesses.codex]
expect = ["primary"]
[thresholds]
conserve_sizes = []
unknown_sizes = []
[routes.tight]
candidates = [{ target = "codex/sol" }]
[routes.tight.thresholds]
weekly_conserve = 30
[routes.open]
candidates = [{ target = "codex/sol" }]
[routes.open.thresholds]
weekly_conserve = 30
conserve_sizes = ["large"]
[routes.gated]
candidates = [
  { target = "codex/luna", sizes = ["small"] },
  { target = "codex/sol", sizes = ["large"] },
  { target = "self" },
]
"#;
        let config = Config::parse(text, Path::new("t.toml")).unwrap();
        let reading = |percent: Value| {
            let mut r = Readings::default();
            r.merge(&config, &json!({
                "harnesses": [{"harness": "codex", "fetchedAt": "2026-10-29T01:59:00Z", "windows": [
                    {"id": "primary", "kind": "weekly", "percent": percent, "resetsAt": "2026-11-02T00:00:00Z"}]}],
                "models": {"codex": ["gpt-6-sol", "gpt-6-luna"]}
            }));
            r
        };
        let used = reading(json!(40));
        let ctx = |r| Context {
            config: &config,
            rules: "x",
            readings: r,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        let c = ctx(&used);
        let reason = |route, size| c.pick(route, size, &[]).unwrap().reason;
        assert_eq!(
            reason("tight", Size::Small).as_deref(),
            Some("no eligible delegate: codex=conserve")
        );
        assert_eq!(c.pick("open", Size::Large, &[]).unwrap().delegates.len(), 1);
        assert!(reason("open", Size::Small).is_some());
        // Unknown takes nothing here, so a plan with no reading is passed over at every size.
        let none = Readings {
            models: used.models.clone(),
            ..Readings::default()
        };
        assert!(
            ctx(&none)
                .pick("tight", Size::Small, &[])
                .unwrap()
                .delegates
                .is_empty()
        );

        let gated = |size| c.pick("gated", size, &[]).unwrap();
        assert_eq!(gated(Size::Small).delegates[0].target, "codex/gpt-6-luna");
        assert_eq!(gated(Size::Small).delegates[0].reason, "primary");
        assert_eq!(gated(Size::Large).delegates[0].target, "codex/gpt-6-sol");
        assert_eq!(
            gated(Size::Large).delegates[0].reason,
            "primary",
            "a size limit is not a fallback"
        );
        assert_eq!(
            gated(Size::Medium).reason.as_deref(),
            Some("no candidate for medium work")
        );
    }

    #[test]
    fn show_judges_each_size_on_the_model_that_size_resolves_to() {
        let text = r#"version = 1
[evaluation]
models = ["a/gpt-6-sol"]
[harnesses.a]
[model_windows.held]
harness = "a"
model = "gpt-6-sol"
[routes.r]
candidates = [{ target = "a/sol" }]
"#;
        let config = Config::parse(text, Path::new("t.toml")).unwrap();
        let mut r = Readings::default();
        r.merge(&config, &json!({
            "harnesses": [{"harness": "a", "fetchedAt": "2026-10-29T01:59:00Z", "windows": [
                {"id": "held", "kind": "weekly", "percent": 95, "resetsAt": "2026-11-02T00:00:00Z"}]}],
            "models": {"a": ["gpt-6-sol", "gpt-6.1-sol"]}
        }));
        let ctx = Context {
            config: &config,
            rules: "x",
            readings: &r,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        let v = ctx.show("r").unwrap();
        assert_eq!(v.picks[0].targets, ["a/gpt-6.1-sol"]);
        assert_eq!(v.candidates[0].takes, [Size::Small]);
        assert_eq!(
            v.candidates[0].state,
            Some(State::Out),
            "state is what a medium pick sees"
        );
    }
    #[test]
    fn spares_fill_each_vacancy_reason_but_not_size_opt_outs() {
        for reason in [
            "avoided",
            "ungranted",
            "unresolved",
            "absent",
            "not installed",
            "conserve",
            "out",
            "unknown",
            "size",
        ] {
            let (mut c, mut r) = setup(10.0, 20.0, true);
            let route = c.routes.get_mut("council").unwrap();
            route.quorum = Some(1);
            route.candidates[2].spare = true;
            let mut avoid = vec![];
            match reason {
                "avoided" => avoid.push("claude"),
                "ungranted" => route.candidates[1].requires = Some(vec![Grant::Defense]),
                "unresolved" => route.candidates[1].target = "claude/missing".into(),
                "absent" | "not installed" => {
                    r.absent.insert("claude".into(), reason.into());
                }
                "conserve" => {
                    let (_, new) = setup(10.0, 87.0, true);
                    r = new;
                }
                "out" => {
                    let (_, new) = setup(10.0, 95.0, true);
                    r = new;
                }
                "unknown" => {
                    r.entries.remove("claude");
                    route.thresholds.unknown_sizes = Some(vec![]);
                }
                "size" => route.candidates[1].sizes = Some(vec![Size::Large]),
                _ => unreachable!(),
            }
            let p = pick(&c, &r, "council", Size::Medium, &avoid);
            assert_eq!(
                p.delegates.len(),
                if reason == "size" { 1 } else { 2 },
                "{reason}"
            );
            if reason != "size" {
                assert_eq!(p.delegates[1].harness, "antigravity");
                assert_eq!(
                    p.delegates[1].spare_for.as_deref(),
                    Some(if reason == "unresolved" {
                        "claude/missing"
                    } else {
                        "claude/opus"
                    })
                );
            }
        }
    }

    #[test]
    fn spare_fill_policy_vendor_preference_and_size_limits() {
        let (mut c, r) = setup(10.0, 95.0, true);
        let route = c.routes.get_mut("council").unwrap();
        route.quorum = Some(1);
        route.candidates[2].spare = true;
        let mut same = route.candidates[0].clone();
        same.target = "codex/gpt-6-sol".into();
        same.spare = true;
        route.candidates.insert(2, same);
        let p = pick(&c, &r, "council", Size::Medium, &[]);
        assert_eq!(
            p.delegates[1].harness, "antigravity",
            "prefer a new vendor over listed order"
        );
        c.routes.get_mut("council").unwrap().spares = Some(crate::config::Spares::Quorum);
        assert_eq!(
            pick(&c, &r, "council", Size::Medium, &[]).delegates.len(),
            1
        );
        let route = c.routes.get_mut("council").unwrap();
        route.spares = Some(crate::config::Spares::All);
        route.candidates[3].sizes = Some(vec![Size::Small]);
        assert_eq!(
            pick(&c, &r, "council", Size::Medium, &[]).delegates[1].harness,
            "codex"
        );
    }

    #[test]
    fn named_members_keep_effort_and_never_run_spares() {
        let (mut c, r) = setup(10.0, 95.0, true);
        c.routes.get_mut("council").unwrap().candidates[2].spare = true;
        let ctx = Context {
            config: &c,
            rules: "x",
            readings: &r,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        let plan = crate::council::plan_members(
            &ctx,
            "council",
            Size::Medium,
            &[],
            &[
                "codex/sol".into(),
                "claude/opus".into(),
                "codex/gpt-6-sol".into(),
            ],
        )
        .unwrap();
        assert_eq!(plan.pick.delegates.len(), 2);
        assert_eq!(plan.pick.delegates[0].effort, "high");
        assert_eq!(plan.pick.delegates[1].effort, "");
        assert!(plan.pick.delegates.iter().all(|d| d.spare_for.is_none()));
        assert_eq!(plan.pick.skipped, ["claude=out"]);
        assert!(
            ctx.council_members("council", Size::Medium, &[], &["unknown/model".into()])
                .is_err()
        );
        assert_eq!(plan.quorum, 2);
        assert!(plan.pick.warnings.iter().any(|w| w
            == "quorum 2 can be reached by codex alone; different vendors miss different things"));
    }

    /// A council whose Claude seat may also go to a second Claude plan, `claude-2` at 10% weekly.
    fn shared_seat(claude_week: f64) -> (Config, Readings) {
        let (mut c, mut r) = setup(10.0, claude_week, true);
        let mut second = c.harnesses["claude"].clone();
        second.account = Some("claude".into());
        c.harnesses.insert("claude-2".into(), second);
        r.merge(&c, &json!({
            "harnesses": [{"harness": "claude-2", "fetchedAt": "2026-10-29T01:59:00Z", "windows": [
                {"id": "five_hour", "kind": "session", "percent": 5, "resetsAt": "2026-10-29T05:00:00Z"},
                {"id": "seven_day", "kind": "weekly", "percent": 10, "resetsAt": "2026-11-02T00:00:00Z"}]}],
            "models": {"claude-2": ["claude-opus-5-5"]}
        }));
        c.routes.get_mut("council").unwrap().candidates[1].share = Some(vec!["claude-2".into()]);
        (c, r)
    }

    #[test]
    fn a_shared_seat_goes_to_the_plan_its_group_chooses_and_falls_back_before_a_spare() {
        let seat = |p: &Pick| {
            let d = p
                .delegates
                .iter()
                .find(|d| d.target.contains("opus"))
                .expect("claude seat");
            (d.harness.clone(), d.reason.clone())
        };
        // Both ready: balanced takes the less used plan.
        let (mut c, r) = shared_seat(20.0);
        let p = pick(&c, &r, "council", Size::Medium, &[]);
        assert_eq!(seat(&p), ("claude-2".into(), "council".into()));
        // A group strategy decides between ready plans, as on a route.
        c.accounts.strategy = Strategy::FillFirst;
        c.harnesses.get_mut("claude").unwrap().priority = 1;
        let p = pick(&c, &r, "council", Size::Medium, &[]);
        assert_eq!(
            seat(&p),
            ("claude".into(), "council (fill-first claude)".into())
        );
        // The main plan is out: the shared plan keeps the seat instead of leaving a vacancy.
        let (c, r) = shared_seat(100.0);
        let p = pick(&c, &r, "council", Size::Medium, &[]);
        let (harness, reason) = seat(&p);
        assert_eq!(harness, "claude-2");
        assert!(reason.starts_with("council:fallback:claude="), "{reason}");
        assert!(p.skipped.is_empty(), "{:?}", p.skipped);
        // A plan another seat names on the same model never takes this one too.
        let (mut c2, r2) = shared_seat(100.0);
        let mut own = c2.routes["council"].candidates[1].clone();
        own.target = "claude-2/opus".into();
        own.share = None;
        c2.routes.get_mut("council").unwrap().candidates.push(own);
        let p2 = pick(&c2, &r2, "council", Size::Medium, &[]);
        let opus: Vec<&str> = p2
            .delegates
            .iter()
            .filter(|d| d.target.contains("opus"))
            .map(|d| d.harness.as_str())
            .collect();
        assert_eq!(opus, ["claude-2"], "{:?}", p2.skipped);
        // Naming a shared plan keeps the seat's effort, as naming its own plan does.
        let ctx = Context {
            config: &c,
            rules: "x",
            readings: &r,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        let named = ctx
            .council_members("council", Size::Medium, &[], &["claude-2/opus".into()])
            .unwrap();
        assert_eq!(named.delegates[0].effort, "high");
        // A plan with its own seat keeps that seat's settings, even listed after a sharer.
        let own = c2.routes.get_mut("council").unwrap().candidates.last_mut();
        own.expect("own seat").effort = "low".into();
        let ctx2 = Context {
            config: &c2,
            rules: "x",
            readings: &r2,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        let named = ctx2
            .council_members("council", Size::Medium, &[], &["claude-2/opus".into()])
            .unwrap();
        assert_eq!(named.delegates[0].effort, "low");
        // No plan can take it: one vacancy naming every plan's reason.
        let p = pick(&c, &r, "council", Size::Medium, &["claude-2"]);
        assert!(p.delegates.iter().all(|d| !d.target.contains("opus")));
        assert_eq!(p.skipped.len(), 1);
        assert!(
            p.skipped[0].ends_with(",claude-2=avoided"),
            "{:?}",
            p.skipped
        );
    }

    #[test]
    fn api_and_account_members_share_a_vendor_and_spares_pair_in_vacancy_order() {
        let (mut c, r) = setup(10.0, 20.0, true);
        c.harnesses
            .insert("codex-api".into(), c.harnesses["codex"].clone());
        let mut r = r;
        r.models
            .insert("codex-api".into(), r.models["codex"].clone());
        let mut work = c.harnesses["codex"].clone();
        work.account = Some("codex".into());
        c.harnesses.insert("codex-work".into(), work);
        r.models
            .insert("codex-work".into(), r.models["codex"].clone());
        let route = c.routes.get_mut("council").unwrap();
        let mut spare = route.candidates[0].clone();
        spare.spare = true;
        spare.target = "codex-api/sol".into();
        route.candidates.push(spare);
        route.candidates[2].spare = true;
        let p = pick(&c, &r, "council", Size::Medium, &["codex", "claude"]);
        assert_eq!(p.delegates.len(), 2);
        assert_eq!(p.delegates[0].spare_for.as_deref(), Some("codex/sol"));
        assert_eq!(p.delegates[1].spare_for.as_deref(), Some("claude/opus"));
        let route = c.routes.get_mut("council").unwrap();
        let mut work = route.candidates[0].clone();
        work.spare = true;
        work.target = "codex-work/sol".into();
        route.candidates.insert(2, work);
        let p = pick(&c, &r, "council", Size::Medium, &["claude"]);
        assert_eq!(p.delegates[1].harness, "antigravity");

        let ctx = Context {
            config: &c,
            rules: "x",
            readings: &r,
            now: now(),
            warnings: &[],
            accounts: None,
        };
        for second in ["codex-api/sol", "codex-work/sol"] {
            let plan = crate::council::plan_members(
                &ctx,
                "council",
                Size::Medium,
                &[],
                &["codex/sol".into(), second.into()],
            )
            .unwrap();
            assert!(
                plan.pick
                    .warnings
                    .iter()
                    .any(|w| w.contains("quorum 2 can be reached by codex alone")),
                "{second}"
            );
        }
    }
}

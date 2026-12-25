//! Local pick history, verdicts and stats (docs/route.md, History and verdicts).
//!
//! One JSON object per line, appended with a single write so concurrent pickers never interleave
//! records. History holds routing metadata only: no briefs, prompts, code or credentials.

use std::collections::{BTreeMap, HashMap};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{Config, xdg_dir};
use crate::council::{Gate, Merged, Next, Severity};
use crate::error::{Error, Result, io_err};
use crate::pick::{Pick, Size};

pub const MAX_NOTE: usize = 120;
/// Fewer verdicts than this for a route and model is too few to move a route.
pub const PROVISIONAL_BELOW: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Accepted,
    Reworked,
    Redone,
    Rejected,
    Refused,
}

impl Verdict {
    pub fn parse(s: &str) -> Result<Verdict> {
        match s {
            "accepted" => Ok(Verdict::Accepted),
            "reworked" => Ok(Verdict::Reworked),
            "redone" => Ok(Verdict::Redone),
            "rejected" => Ok(Verdict::Rejected),
            "refused" => Ok(Verdict::Refused),
            _ => Err(Error::Usage(format!(
                "verdict {s:?} is not accepted, reworked, redone, rejected or refused"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Record {
    Pick {
        id: String,
        at: String,
        route: String,
        rules: String,
        target: String,
        effort: String,
        reason: String,
        state: String,
        size: String,
        /// Written only when the target was a preview version.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        preview: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        judges: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        escalates: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spare_for: Option<String>,
        /// A council member's pick, which tells its run from a cascade's.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        council: bool,
    },
    Council {
        id: String,
        at: String,
        route: Option<String>,
        run: Option<String>,
        round: u32,
        rounds: Option<u32>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        scores: BTreeMap<String, f64>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        spares: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stalled: bool,
        gate: Gate,
        next: Next,
        quorum: usize,
        block: Severity,
        reviewers: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        declined: Vec<String>,
        groups: BTreeMap<Severity, usize>,
        findings: BTreeMap<String, usize>,
    },
    Verdict {
        id: String,
        at: String,
        verdict: Verdict,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
}

/// The history file under `$XDG_STATE_HOME/cedr/`.
pub fn default_path() -> PathBuf {
    xdg_dir("XDG_STATE_HOME", ".local/state")
        .join("cedr")
        .join("route-history.jsonl")
}

fn stamp(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn append(path: &Path, records: &[Record]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    let mut body = String::new();
    for r in records {
        body.push_str(&serde_json::to_string(r).expect("records serialize"));
        body.push('\n');
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(io_err(path))?;
    file.write_all(body.as_bytes()).map_err(io_err(path))
}

fn read(path: &Path) -> Result<Vec<Record>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(path)(e)),
    };
    // A torn or foreign line is skipped rather than failing every later stats call.
    Ok(text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect())
}

/// Records every delegate of a pick.
pub fn record_pick(path: &Path, pick: &Pick, size: Size, now: DateTime<Utc>) -> Result<()> {
    let records: Vec<Record> = pick
        .delegates
        .iter()
        .map(|d| Record::Pick {
            id: d.id.clone(),
            at: stamp(now),
            route: pick.route.clone(),
            rules: pick.rules.clone(),
            target: d.target.clone(),
            effort: d.effort.clone(),
            reason: d.reason.clone(),
            state: d.state.as_str().to_string(),
            size: size.as_str().to_string(),
            preview: d.preview,
            run: pick.run.clone(),
            judges: pick.judges.clone(),
            escalates: pick.escalates.clone(),
            spare_for: d.spare_for.clone(),
            council: pick.council,
        })
        .collect();
    if records.is_empty() {
        return Ok(());
    }
    append(path, &records)
}

/// When each recorded pick was made, the harness it chose and the work's size, for the account strategies that
/// look at this machine's recent use (docs/route.md, Accounts).
pub fn pick_times(path: &Path) -> Result<Vec<(DateTime<Utc>, String, Size)>> {
    Ok(read(path)?
        .into_iter()
        .filter_map(|r| match r {
            Record::Pick {
                at, target, size, ..
            } => {
                let at = DateTime::parse_from_rfc3339(&at).ok()?.with_timezone(&Utc);
                let harness = target.split_once('/')?.0.to_owned();
                Some((at, harness, Size::parse(&size).unwrap_or(Size::Medium)))
            }
            _ => None,
        })
        .collect())
}

/// Optional metadata written with a manual verdict.
#[derive(Default)]
pub struct VerdictDetails<'a> {
    pub task: Option<&'a str>,
    pub note: Option<&'a str>,
    pub session: Option<String>,
}

fn find_pick<'a>(records: &'a [Record], path: &Path, id: &str) -> Result<&'a str> {
    records
        .iter()
        .find_map(|r| match r {
            Record::Pick { id: p, target, .. } if p == id => Some(target.as_str()),
            _ => None,
        })
        .ok_or_else(|| Error::Usage(format!("no recorded pick {id:?} in {}", path.display())))
}

/// Returns the recorded harness/model, including for picks from older configurations.
pub fn pick_target(path: &Path, id: &str) -> Result<String> {
    find_pick(&read(path)?, path, id).map(str::to_owned)
}

/// Serializes verdict writers without blocking history readers or unrelated pick writes.
fn lock_verdicts(path: &Path) -> Result<std::fs::File> {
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

fn verdict_record(
    id: &str,
    verdict: Verdict,
    details: VerdictDetails<'_>,
    now: DateTime<Utc>,
) -> Result<Record> {
    if let Some(n) = details.note
        && (n.chars().count() > MAX_NOTE || n.contains(['\n', '\r']))
    {
        return Err(Error::Usage(format!(
            "a note is one line of at most {MAX_NOTE} characters"
        )));
    }
    Ok(Record::Verdict {
        id: id.to_string(),
        at: stamp(now),
        verdict,
        task: details.task.map(str::to_string),
        note: details.note.map(str::to_string),
        session: details.session,
    })
}

/// Records a verdict on a recorded pick; a later verdict for the same pick replaces the earlier one.
pub fn record_verdict(
    path: &Path,
    id: &str,
    verdict: Verdict,
    details: VerdictDetails<'_>,
    now: DateTime<Utc>,
) -> Result<()> {
    let record = verdict_record(id, verdict, details, now)?;
    let _lock = lock_verdicts(path)?;
    find_pick(&read(path)?, path, id)?;
    append(path, &[record])
}

fn has_verdict(records: &[Record], id: &str) -> bool {
    records
        .iter()
        .any(|record| matches!(record, Record::Verdict { id: pick, .. } if pick == id))
}

/// Records a measured verdict only if another writer has not already judged the pick.
pub fn record_verdict_if_unjudged(
    path: &Path,
    id: &str,
    verdict: Verdict,
    note: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    let _lock = lock_verdicts(path)?;
    let records = read(path)?;
    find_pick(&records, path, id)?;
    if has_verdict(&records, id) {
        return Ok(false);
    }
    let details = VerdictDetails {
        note: Some(note),
        ..Default::default()
    };
    append(path, &[verdict_record(id, verdict, details, now)?])?;
    Ok(true)
}

/// Validates a cascade link against the current config and inherits the draft's run.
pub fn link_pick(
    path: &Path,
    config: &Config,
    pick: &mut Pick,
    judges: Option<&str>,
    escalates: Option<&str>,
) -> Result<()> {
    if judges.is_some() && escalates.is_some() {
        return Err(Error::Usage(
            "judges and escalates are mutually exclusive".into(),
        ));
    }
    let Some(id) = judges.or(escalates) else {
        return Ok(());
    };
    let records = read(path)?;
    let draft = records
        .iter()
        .find_map(|r| match r {
            Record::Pick {
                id: p, route, run, ..
            } if p == id => Some((route, run)),
            _ => None,
        })
        .ok_or_else(|| Error::Usage(format!("no recorded pick {id:?}")))?;
    let route = config.routes.get(draft.0);
    let expected = route.and_then(|r| {
        if judges.is_some() {
            r.judge.as_ref()
        } else {
            r.escalate.as_ref()
        }
    });
    if expected != Some(&pick.route) {
        return Err(Error::Usage(format!(
            "{} is not the draft route's {}",
            pick.route,
            if judges.is_some() {
                "judge"
            } else {
                "escalate"
            }
        )));
    }
    pick.run = draft.1.clone();
    pick.judges = judges.map(str::to_string);
    pick.escalates = escalates.map(str::to_string);
    Ok(())
}

/// Refuses a named run absent from this machine, including merges with recording disabled.
pub fn validate_run(path: &Path, run: Option<&str>) -> Result<()> {
    if let Some(run) = run {
        let known = read(path)?.iter().any(|r| matches!(r, Record::Pick {run: Some(r), ..} | Record::Council {run: Some(r), ..} if r == run));
        if !known {
            return Err(Error::Usage(format!("no recorded run {run:?}")));
        }
    }
    Ok(())
}

/// Recover the plan's spare assignments even when reviewers returned plain text.
pub fn merge_spares(path: &Path, merged: &mut Merged, run: Option<&str>) -> Result<()> {
    validate_run(path, run)?;
    if let Some(run) = run {
        for record in read(path)? {
            if let Record::Pick {
                run: Some(r),
                target,
                spare_for: Some(member),
                ..
            } = record
                && r == run
            {
                merged.spares.entry(target).or_insert(member);
            }
        }
    }
    Ok(())
}

/// Records counts only; reports and claims never enter the history file.
pub fn record_council(
    path: &Path,
    merged: &mut Merged,
    route: Option<&str>,
    run: Option<&str>,
    now: DateTime<Utc>,
) -> Result<()> {
    record_council_with_author(path, merged, route, run, None, now)
}

/// Records the merge and any first verdict on its author pick in the same append.
pub fn record_council_with_author(
    path: &Path,
    merged: &mut Merged,
    route: Option<&str>,
    run: Option<&str>,
    author_pick: Option<&str>,
    now: DateTime<Utc>,
) -> Result<()> {
    merge_spares(path, merged, run)?;
    append_council(path, merged, route, run, author_pick, now)
}

/// A freshly generated plan can have no eligible picks. In that case its initial gate creates
/// the run in history, so future merges naming it still use the normal validation.
pub fn record_council_plan(
    path: &Path,
    merged: &mut Merged,
    plan: &crate::council::Plan,
    now: DateTime<Utc>,
) -> Result<()> {
    let route = Some(plan.pick.route.as_str());
    let run = plan.pick.run.as_deref();
    if plan.pick.delegates.is_empty() {
        append_council(path, merged, route, run, None, now)
    } else {
        record_council(path, merged, route, run, now)
    }
}

fn append_council(
    path: &Path,
    merged: &mut Merged,
    route: Option<&str>,
    run: Option<&str>,
    author_pick: Option<&str>,
    now: DateTime<Utc>,
) -> Result<()> {
    let id = crate::pick::new_id().replacen("p-", "c-", 1);
    let mut groups = BTreeMap::from([
        (Severity::P0, 0),
        (Severity::P1, 0),
        (Severity::P2, 0),
        (Severity::P3, 0),
    ]);
    let mut findings: BTreeMap<String, usize> =
        merged.reviewers.iter().map(|r| (r.clone(), 0)).collect();
    for g in &merged.groups {
        *groups.get_mut(&g.severity).expect("all severities") += 1;
        for f in &g.findings {
            *findings.entry(f.member.clone()).or_default() += 1;
        }
    }
    let mut new = vec![Record::Council {
        id: id.clone(),
        at: stamp(now),
        route: route.map(str::to_string),
        run: run.map(str::to_string),
        round: merged.round,
        rounds: merged.rounds,
        scores: merged
            .scores
            .iter()
            .filter_map(|(m, s)| s.map(|s| (m.clone(), s)))
            .collect(),
        spares: merged.spares.clone(),
        stalled: merged.stalled,
        gate: merged.gate,
        next: merged.next,
        quorum: merged.quorum,
        block: merged.block,
        reviewers: merged.reviewers.clone(),
        declined: merged.declined.keys().cloned().collect(),
        groups,
        findings,
    }];
    let _lock = author_pick.map(|_| lock_verdicts(path)).transpose()?;
    if let Some(author) = author_pick {
        let records = read(path)?;
        find_pick(&records, path, author)?;
        if !has_verdict(&records, author)
            && let Some(verdict) = council_verdict(merged)
        {
            let note = format!("council {}", run.unwrap_or(&id));
            let details = VerdictDetails {
                note: Some(&note),
                ..Default::default()
            };
            new.push(verdict_record(author, verdict, details, now)?);
        }
    }
    append(path, &new)?;

    merged.id = Some(id);
    Ok(())
}

fn council_verdict(merged: &Merged) -> Option<Verdict> {
    match merged.gate {
        Gate::Pass if merged.round > 1 => Some(Verdict::Reworked),
        Gate::Pass => Some(Verdict::Accepted),
        Gate::Block if merged.rounds.is_some_and(|rounds| merged.round > rounds) => {
            Some(Verdict::Rejected)
        }
        _ => None,
    }
}

/// Parses the inclusive UTC date boundary used by both stats commands.
pub fn since_date(since: Option<&str>) -> Result<Option<String>> {
    since
        .map(|s| {
            chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .filter(|d| d.format("%Y-%m-%d").to_string() == s)
                .map(|_| format!("{s}T00:00:00Z"))
                .ok_or_else(|| Error::Usage("since must be YYYY-MM-DD".into()))
        })
        .transpose()
}

fn included(at: &str, since: Option<&str>) -> bool {
    since.is_none_or(|s| at >= s)
}

fn latest_verdicts(records: &[Record]) -> HashMap<&str, &Record> {
    let mut latest: HashMap<&str, &Record> = HashMap::new();
    for r in records {
        if let Record::Verdict { id, at, .. } = r {
            let replace = match latest.get(id.as_str()) {
                Some(Record::Verdict { at: old, .. }) => at >= old,
                _ => true,
            };
            if replace {
                latest.insert(id.as_str(), r);
            }
        }
    }
    latest
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct StatRow {
    pub route: String,
    pub target: String,
    pub preview: bool,
    pub picks: usize,
    pub accepted: usize,
    pub reworked: usize,
    pub redone: usize,
    pub rejected: usize,
    pub refused: usize,
    pub verdicts: usize,
    pub accepted_pct: Option<f64>,
    pub median_minutes: Option<f64>,
    pub provisional: bool,
    pub judged: Option<usize>,
    pub escalated: Option<usize>,
    pub matched_picks: usize,
    pub tokens: Option<i64>,
    pub cost_usd: Option<f64>,
    pub cost_per_accepted_usd: Option<f64>,
}

#[derive(Debug, Default)]
pub struct SessionUsage {
    pub tokens: i64,
    pub cost_usd: f64,
}

/// Picks grouped by route, target and preview status, with latest verdict latency and usage.
pub fn stats(
    path: &Path,
    route: Option<&str>,
    since: Option<&str>,
    config: &Config,
    mut session_usage: impl FnMut(&str, Option<&str>, i64, i64) -> Result<Option<SessionUsage>>,
) -> Result<Vec<StatRow>> {
    let since = since_date(since)?;
    let records = read(path)?;
    let latest = latest_verdicts(&records);
    let judged: std::collections::HashSet<&str> = records
        .iter()
        .filter_map(|r| match r {
            Record::Pick {
                judges: Some(id), ..
            } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let escalated: std::collections::HashSet<&str> = records
        .iter()
        .filter_map(|r| match r {
            Record::Pick {
                escalates: Some(id),
                ..
            } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut rows: BTreeMap<_, (StatRow, Vec<f64>, usize)> = BTreeMap::new();
    for r in &records {
        let Record::Pick {
            id,
            at,
            route: rid,
            target,
            preview,
            ..
        } = r
        else {
            continue;
        };
        if route.is_some_and(|r| r != rid) || !included(at, since.as_deref()) {
            continue;
        }
        let cascade = config.routes.get(rid).is_some_and(|r| r.judge.is_some());
        let (row, minutes, matched_accepted) = rows
            .entry((rid.clone(), target.clone(), *preview))
            .or_insert_with(|| {
                (
                    StatRow {
                        route: rid.clone(),
                        target: target.clone(),
                        preview: *preview,
                        judged: cascade.then_some(0),
                        escalated: cascade.then_some(0),
                        ..Default::default()
                    },
                    Vec::new(),
                    0,
                )
            });
        row.picks += 1;
        if let Some(n) = &mut row.judged {
            *n += usize::from(judged.contains(id.as_str()));
        }
        if let Some(n) = &mut row.escalated {
            *n += usize::from(escalated.contains(id.as_str()));
        }
        if let Some(Record::Verdict {
            verdict,
            session,
            at: end,
            ..
        }) = latest.get(id.as_str())
        {
            match verdict {
                Verdict::Accepted => row.accepted += 1,
                Verdict::Reworked => row.reworked += 1,
                Verdict::Redone => row.redone += 1,
                Verdict::Rejected => row.rejected += 1,
                Verdict::Refused => row.refused += 1,
            }
            row.verdicts += 1;
            if let (Ok(start), Ok(end)) = (
                DateTime::parse_from_rfc3339(at),
                DateTime::parse_from_rfc3339(end),
            ) {
                minutes.push((end - start).num_milliseconds() as f64 / 60000.0);
                if let Some(usage) = session_usage(
                    target,
                    session.as_deref(),
                    start.timestamp(),
                    end.timestamp(),
                )? {
                    row.matched_picks += 1;
                    *row.tokens.get_or_insert(0) += usage.tokens;
                    *row.cost_usd.get_or_insert(0.0) += usage.cost_usd;
                    *matched_accepted +=
                        usize::from(matches!(verdict, Verdict::Accepted | Verdict::Reworked));
                }
            }
        }
    }
    Ok(rows
        .into_values()
        .map(|(mut r, mut minutes, matched_accepted)| {
            r.cost_per_accepted_usd = r
                .cost_usd
                .filter(|_| matched_accepted > 0)
                .map(|cost| cost / matched_accepted as f64);
            r.accepted_pct = (r.verdicts > 0)
                .then(|| (r.accepted as f64 * 1000.0 / r.verdicts as f64).round() / 10.0);
            minutes.sort_by(f64::total_cmp);
            let n = minutes.len();
            r.median_minutes = (n > 0)
                .then(|| ((minutes[(n - 1) / 2] + minutes[n / 2]) / 2.0 * 10.0).round() / 10.0);
            r.provisional = r.verdicts < PROVISIONAL_BELOW;
            r
        })
        .collect())
}

/// Latest pick and council records, with verdicts folded into their picks.
pub fn history(
    path: &Path,
    route: Option<&str>,
    limit: usize,
    unjudged: bool,
) -> Result<Vec<serde_json::Value>> {
    if limit > 500 {
        return Err(Error::Usage("history limit must be at most 500".into()));
    }
    let records = read(path)?;
    let latest = latest_verdicts(&records);
    let mut entries = Vec::new();
    for r in &records {
        let (at, rid) = match r {
            Record::Pick { id, at, route, .. }
                if !unjudged || !latest.contains_key(id.as_str()) =>
            {
                (at, Some(route.as_str()))
            }
            Record::Council { at, route, .. } if !unjudged => (at, route.as_deref()),
            _ => continue,
        };
        if route.is_some() && route != rid {
            continue;
        }
        let mut v = serde_json::to_value(r).expect("record serializes");
        if let Record::Pick { id, .. } = r {
            let verdict = latest
                .get(id.as_str())
                .map(|r| {
                    let mut v = serde_json::to_value(r).expect("record serializes");
                    v.as_object_mut().expect("object").remove("type");
                    v.as_object_mut().expect("object").remove("id");
                    v
                })
                .unwrap_or(serde_json::Value::Null);
            v["verdict"] = verdict;
        }
        entries.push((at, v));
    }
    entries.reverse();
    entries.sort_by(|a, b| b.0.cmp(a.0));
    Ok(entries.into_iter().take(limit).map(|(_, v)| v).collect())
}

#[derive(Debug, Serialize)]
pub struct PendingPick {
    pub id: String,
    pub route: String,
    pub target: String,
    pub at: String,
}

/// Filter out verdicts and council records before limiting, so busy histories still show pending work.
pub fn pending_picks(path: &Path, limit: usize) -> Result<Vec<PendingPick>> {
    let records = read(path)?;
    let latest = latest_verdicts(&records);
    let mut picks: Vec<_> = records
        .iter()
        .rev()
        .filter_map(|record| match record {
            Record::Pick {
                id,
                route,
                target,
                at,
                ..
            } if !latest.contains_key(id.as_str()) => Some((id, route, target, at)),
            _ => None,
        })
        .collect();
    picks.sort_by(|a, b| b.3.cmp(a.3));
    Ok(picks
        .into_iter()
        .take(limit)
        .map(|(id, route, target, at)| PendingPick {
            id: id.clone(),
            route: route.clone(),
            target: target.clone(),
            at: at.clone(),
        })
        .collect())
}

#[derive(Debug, Default, Serialize)]
pub struct CouncilStatRow {
    pub route: Option<String>,
    pub merges: usize,
    pub pass: usize,
    pub block: usize,
    pub incomplete: usize,
    pub revised: usize,
    pub passed_after_revision: usize,
    pub blocking_findings_per_merge: f64,
    /// Merges recorded without a run, which `runs` cannot count.
    pub unlinked_merges: usize,
    pub runs: CouncilRuns,
}

/// How far council runs got: one run is a plan with every merge of it, however many revisions.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct CouncilRuns {
    pub planned: usize,
    pub merged: usize,
    /// Runs with a merge that had its quorum.
    pub quorum: usize,
    /// The last merge's gate, for runs with nothing left to do.
    pub passed: usize,
    pub blocked: usize,
    pub incomplete: usize,
    /// The last merge asks for a revision.
    pub revising: usize,
    /// No merge yet.
    pub waiting: usize,
}

/// What the history holds of one council run.
struct Run<'a> {
    route: Option<&'a str>,
    started: &'a str,
    /// Its picks are marked as a council's.
    council: bool,
    picks: usize,
    quorum: bool,
    last: Option<(&'a str, Gate, Next)>,
}

/// Every council run by its id, from its plan's picks and its merges. A cascade's picks share a run
/// too, but are not a plan. Plans recorded before picks were marked `council` are told from a
/// cascade by a merge or a second member, since a cascade starts from one draft.
fn council_runs(records: &[Record]) -> HashMap<&str, Run<'_>> {
    let mut runs: HashMap<&str, Run<'_>> = HashMap::new();
    for r in records {
        let (run, at, route) = match r {
            Record::Pick {
                run: Some(run),
                at,
                route,
                judges: None,
                escalates: None,
                ..
            } => (run, at, Some(route.as_str())),
            Record::Council {
                run: Some(run),
                at,
                route,
                ..
            } => (run, at, route.as_deref()),
            _ => continue,
        };
        let entry = runs.entry(run).or_insert(Run {
            route,
            started: at,
            council: false,
            picks: 0,
            quorum: false,
            last: None,
        });
        if at.as_str() < entry.started {
            entry.started = at;
        }
        if let Record::Pick { council, .. } = r {
            entry.council |= *council;
            entry.picks += 1;
        }
        if let Record::Council {
            gate,
            next,
            quorum,
            reviewers,
            ..
        } = r
        {
            entry.quorum |= reviewers.len() >= *quorum;
            if entry.last.is_none_or(|(last, ..)| at.as_str() >= last) {
                entry.last = Some((at, *gate, *next));
            }
        }
    }
    runs.retain(|_, run| run.council || run.last.is_some() || run.picks > 1);
    runs
}

/// Merge totals, revision outcomes and run progress, grouped by route.
pub fn council_stats(
    path: &Path,
    route: Option<&str>,
    since: Option<&str>,
) -> Result<Vec<CouncilStatRow>> {
    let since = since_date(since)?;
    let records = read(path)?;
    type RunOutcomes<'a> = HashMap<&'a str, (bool, &'a str, Gate)>;
    let mut rows: BTreeMap<_, (CouncilStatRow, usize, RunOutcomes<'_>)> = BTreeMap::new();
    for r in &records {
        let Record::Council {
            at,
            route: rid,
            run,
            round,
            gate,
            groups,
            block,
            ..
        } = r
        else {
            continue;
        };
        if route.is_some() && route != rid.as_deref() || !included(at, since.as_deref()) {
            continue;
        }
        let (row, blocking, runs) = rows.entry(rid.clone()).or_insert_with(|| {
            (
                CouncilStatRow {
                    route: rid.clone(),
                    ..Default::default()
                },
                0,
                HashMap::new(),
            )
        });
        row.merges += 1;
        match gate {
            Gate::Pass => row.pass += 1,
            Gate::Block => row.block += 1,
            Gate::Incomplete => row.incomplete += 1,
        }
        *blocking += groups
            .iter()
            .filter(|(s, _)| *s <= block)
            .map(|(_, n)| n)
            .sum::<usize>();
        if run.is_none() {
            row.unlinked_merges += 1;
        }
        if let Some(run) = run {
            let entry = runs.entry(run.as_str()).or_insert((false, at, *gate));
            entry.0 |= *round >= 2;
            if at.as_str() >= entry.1 {
                entry.1 = at;
                entry.2 = *gate;
            }
        }
    }
    // A run counts from the day it started, so a period's outcomes add up to the runs it planned.
    for run in council_runs(&records).into_values() {
        if route.is_some() && route != run.route || !included(run.started, since.as_deref()) {
            continue;
        }
        let rid = run.route.map(str::to_owned);
        let (row, ..) = rows.entry(rid.clone()).or_insert_with(|| {
            let row = CouncilStatRow {
                route: rid,
                ..Default::default()
            };
            (row, 0, HashMap::new())
        });
        let counts = &mut row.runs;
        counts.planned += 1;
        counts.merged += usize::from(run.last.is_some());
        counts.quorum += usize::from(run.quorum);
        *match run.last {
            None => &mut counts.waiting,
            Some((_, _, Next::Revise)) => &mut counts.revising,
            Some((_, Gate::Pass, _)) => &mut counts.passed,
            Some((_, Gate::Block, _)) => &mut counts.blocked,
            Some((_, Gate::Incomplete, _)) => &mut counts.incomplete,
        } += 1;
    }
    Ok(rows
        .into_values()
        .map(|(mut row, blocking, runs)| {
            row.revised = runs.values().filter(|r| r.0).count();
            row.passed_after_revision = runs.values().filter(|r| r.0 && r.2 == Gate::Pass).count();
            row.blocking_findings_per_merge =
                (blocking as f64 / row.merges.max(1) as f64 * 10.0).round() / 10.0;
            row
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick::{Delegate, T3Target};
    use crate::pool::State;

    fn stats(
        path: &Path,
        route: Option<&str>,
        since: Option<&str>,
        config: &Config,
    ) -> Result<Vec<StatRow>> {
        super::stats(path, route, since, config, |_, _, _, _| Ok(None))
    }

    fn test_config() -> Config {
        Config::parse("version = 1", Path::new("test")).unwrap()
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-10-29T02:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn pick(ids: &[&str], target: &str) -> Pick {
        Pick {
            stop: false,
            route: "review.code".into(),
            work: String::new(),
            role: "review".into(),
            rules: "abc1234".into(),
            orchestrator: None,
            skipped: Vec::new(),
            reason: None,
            off: None,
            run: None,
            judges: None,
            escalates: None,
            cascade: None,
            warnings: Vec::new(),
            council: false,
            delegates: ids
                .iter()
                .map(|id| Delegate {
                    requires: Vec::new(),
                    modes: Vec::new(),
                    spare_for: None,
                    id: id.to_string(),
                    target: target.into(),
                    harness: "codex".into(),
                    model: "gpt-6.1-sol".into(),
                    effort: "high".into(),
                    state: State::Ready,
                    reason: "primary".into(),
                    preview: target.ends_with("gpt-6.2-sol"),
                    summary: String::new(),
                    tag: String::new(),
                    prefix: String::new(),
                    t3: T3Target {
                        provider_instance_id: "codex".into(),
                        model: "gpt-6.1-sol".into(),
                        options: Default::default(),
                    },
                })
                .collect(),
        }
    }

    #[test]
    fn stats_split_preview_measure_median_and_count_distinct_cascade_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let config = Config::parse(
            include_str!("../../../fixtures/route/routes.toml"),
            Path::new("fixture"),
        )
        .unwrap();
        let mut p = pick(&["a", "b", "c"], "codex/sol");
        p.route = "impl".into();
        p.run = Some("r-draft".into());
        record_pick(&path, &p, Size::Small, now()).unwrap();
        for (id, minutes) in [("a", 2), ("b", 8), ("c", 5)] {
            record_verdict(
                &path,
                id,
                Verdict::Accepted,
                VerdictDetails::default(),
                now() + chrono::Duration::minutes(minutes),
            )
            .unwrap();
        }
        // The latest verdict is chosen by time, even if an older synced line follows it.
        record_verdict(
            &path,
            "a",
            Verdict::Rejected,
            VerdictDetails::default(),
            now() + chrono::Duration::minutes(1),
        )
        .unwrap();
        let mut preview = p.clone();
        preview.delegates.truncate(1);
        preview.delegates[0].id = "preview".into();
        preview.delegates[0].preview = true;
        record_pick(
            &path,
            &preview,
            Size::Small,
            now() + chrono::Duration::days(1),
        )
        .unwrap();
        let mut judge = pick(&["judge1", "judge2"], "codex/sol");
        judge.judges = Some("a".into());
        judge.escalates = Some("b".into());
        record_pick(&path, &judge, Size::Small, now()).unwrap();
        let rows = stats(&path, Some("impl"), None, &config).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (
                rows[0].picks,
                rows[0].accepted,
                rows[0].median_minutes,
                rows[0].judged,
                rows[0].escalated
            ),
            (3, 3, Some(5.0), Some(1), Some(1))
        );
        assert!(rows[1].preview);
        assert_eq!(rows[1].median_minutes, None);
        let rows = stats(&path, Some("impl"), Some("2026-10-30"), &config).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].preview);
        assert!(stats(&path, None, Some("2026-02-30"), &config).is_err());
    }

    #[test]
    fn council_runs_show_how_far_each_plan_got() {
        use crate::council::{self, Report, Settings};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let record = |run: &str, ids: &[&str], council, judges: Option<&str>, at| {
            let mut p = pick(ids, "codex/sol");
            p.run = Some(run.into());
            p.council = council;
            p.judges = judges.map(Into::into);
            record_pick(&path, &p, Size::Small, at).unwrap();
        };
        let day = chrono::Duration::days(1);
        // Plans from before picks were marked: one has a merge, the other two members.
        record("r-old", &["p-o"], false, None, now() - day);
        record("r-waiting", &["p-w1", "p-w2"], false, None, now());
        for run in ["r-revising", "r-short"] {
            record(run, &[run], true, None, now());
        }
        // A cascade's draft and its judge share a run that no council planned.
        record("r-cascade", &["p-draft"], false, None, now());
        record("r-cascade", &["p-judge"], false, Some("p-draft"), now());
        let merge = |run: Option<&str>, members: usize, blocks: bool| {
            let reports: Vec<_> = (0..members)
                .map(|m| {
                    let findings = if blocks {
                        serde_json::json!([{"file": "a.rs", "line": 1, "severity": "P1", "claim": "c"}])
                    } else {
                        serde_json::json!([])
                    };
                    let report = serde_json::json!({"member": format!("m{m}"), "findings": findings});
                    Report::from_json(report, None).unwrap()
                })
                .collect();
            let settings = Settings {
                quorum: 2,
                block: Severity::P1,
                rounds: Some(1),
                round: 1,
                strict: false,
            };
            let mut merged = council::merge(&reports, settings);
            record_council(&path, &mut merged, Some("review.code"), run, now()).unwrap();
        };
        merge(Some("r-old"), 2, false);
        merge(Some("r-revising"), 2, true);
        merge(Some("r-short"), 1, false);
        merge(None, 2, false);
        let row = |since| {
            council_stats(&path, Some("review.code"), since)
                .unwrap()
                .remove(0)
        };
        let all = CouncilRuns {
            planned: 4,
            merged: 3,
            quorum: 2,
            passed: 1,
            blocked: 0,
            incomplete: 1,
            revising: 1,
            waiting: 1,
        };
        assert_eq!(row(None).runs, all);
        assert_eq!((row(None).merges, row(None).unlinked_merges), (4, 1));
        // The old run started before the period, so its later merge does not add an outcome.
        let since = (now()).format("%Y-%m-%d").to_string();
        assert_eq!(
            row(Some(&since)).runs,
            CouncilRuns {
                planned: 3,
                merged: 2,
                quorum: 1,
                passed: 0,
                ..all
            }
        );
    }

    #[test]
    fn council_counts_revisions_latest_gates_and_blocking_groups() {
        use crate::council::{self, Report, Settings};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut p = pick(&["draft"], "codex/sol");
        p.run = Some("r-plan".into());
        record_pick(&path, &p, Size::Small, now()).unwrap();
        let reports = vec![Report::from_json(serde_json::json!({"member":"a","findings":[{"file":"private.rs","line":1,"severity":"P1","claim":"private claim"},{"file":"other.rs","line":10,"severity":"P3","claim":"advisory"}]}),None).unwrap(),Report {declined:None,spare_for:None,member:"b".into(),pick:None,score:None,findings:vec![],ended:true}];
        let settings = Settings {
            quorum: 2,
            block: Severity::P1,
            rounds: Some(1),
            round: 1,
            strict: false,
        };
        let mut first = council::merge(&reports, settings);
        assert!(record_council(&path, &mut first, None, Some("unknown"), now()).is_err());
        record_council(&path, &mut first, Some("review"), Some("r-plan"), now()).unwrap();
        let clean = vec![
            Report {
                declined: None,
                spare_for: None,
                member: "a".into(),
                pick: None,
                score: None,
                findings: vec![],
                ended: true,
            },
            Report {
                declined: None,
                spare_for: None,
                member: "b".into(),
                pick: None,
                score: None,
                findings: vec![],
                ended: true,
            },
        ];
        let mut second = council::merge(
            &clean,
            Settings {
                round: 2,
                ..settings
            },
        );
        record_council(
            &path,
            &mut second,
            Some("review"),
            Some("r-plan"),
            now() + chrono::Duration::minutes(2),
        )
        .unwrap();
        let rows = council_stats(&path, None, None).unwrap();
        let r = &rows[0];
        assert_eq!(
            (
                r.merges,
                r.pass,
                r.block,
                r.incomplete,
                r.revised,
                r.passed_after_revision
            ),
            (2, 1, 1, 0, 1, 1)
        );
        assert_eq!(r.blocking_findings_per_merge, 0.5);
        // Two merges of one plan are one passed run, counted on the route that planned it.
        let planned = rows
            .iter()
            .find(|r| r.route.as_deref() == Some("review.code"));
        assert_eq!(
            planned.unwrap().runs,
            CouncilRuns {
                planned: 1,
                merged: 1,
                quorum: 1,
                passed: 1,
                ..Default::default()
            }
        );
        assert!(
            council_stats(&path, None, Some("2026-10-30"))
                .unwrap()
                .is_empty()
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("private"));
        let record: serde_json::Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
        assert_eq!(record["findings"], serde_json::json!({"a":2,"b":0}));
        assert_eq!(
            record["groups"],
            serde_json::json!({"P0":0,"P1":1,"P2":0,"P3":1})
        );
        let h = history(&path, None, 2, false).unwrap();
        assert_eq!(h[0]["id"], second.id.unwrap());
        assert_eq!(h[1]["id"], first.id.unwrap());
        assert_eq!(
            history(&path, Some("review.code"), 20, false)
                .unwrap()
                .len(),
            1
        );
        assert!(history(&path, None, 501, false).is_err());
        assert!(history(&path, None, 0, false).unwrap().is_empty());
    }

    #[test]
    fn history_joins_latest_verdict_and_orders_by_record_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        record_pick(
            &path,
            &pick(&["new"], "codex/sol"),
            Size::Small,
            now() + chrono::Duration::days(1),
        )
        .unwrap();
        record_pick(&path, &pick(&["old"], "codex/sol"), Size::Small, now()).unwrap();
        record_verdict(
            &path,
            "old",
            Verdict::Accepted,
            VerdictDetails {
                task: Some("task"),
                ..Default::default()
            },
            now() + chrono::Duration::days(2),
        )
        .unwrap();
        let h = history(&path, None, 20, false).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(h[0]["id"], "new");
        assert!(h[0]["verdict"].is_null());
        assert_eq!(h[1]["verdict"]["verdict"], "accepted");
        assert_eq!(h[1]["verdict"]["task"], "task");
        assert!(h[1]["verdict"].get("id").is_none());
        assert!(h[1]["verdict"].get("type").is_none());
        assert_eq!(history(&path, None, 1, false).unwrap().len(), 1);
    }

    #[test]
    fn competing_automatic_verdicts_preserve_the_first_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        record_pick(&path, &pick(&["p-1"], "codex/sol"), Size::Small, now()).unwrap();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                record_verdict_if_unjudged(&path, "p-1", Verdict::Accepted, "compare c-a", now())
                    .unwrap()
            });
            let second = scope.spawn(|| {
                record_verdict_if_unjudged(&path, "p-1", Verdict::Rejected, "compare c-b", now())
                    .unwrap()
            });
            assert_ne!(first.join().unwrap(), second.join().unwrap());
        });
        assert_eq!(
            read(&path)
                .unwrap()
                .iter()
                .filter(|r| matches!(r, Record::Verdict { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn preview_is_written_only_when_true() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h.jsonl");
        record_pick(
            &path,
            &pick(&["p-1"], "codex/gpt-6.1-sol"),
            Size::Small,
            now(),
        )
        .unwrap();
        record_pick(
            &path,
            &pick(&["p-2"], "codex/gpt-6.2-sol"),
            Size::Small,
            now(),
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(!lines[0].contains("preview"), "{}", lines[0]);
        assert!(
            lines[1].ends_with(r#""size":"small","preview":true}"#),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn the_latest_verdict_counts_and_unjudged_picks_stay_out_of_the_rate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h.jsonl");
        record_pick(
            &path,
            &pick(&["p-1", "p-2", "p-3"], "codex/gpt-6.1-sol"),
            Size::Medium,
            now(),
        )
        .unwrap();
        record_verdict(
            &path,
            "p-1",
            Verdict::Rejected,
            VerdictDetails::default(),
            now(),
        )
        .unwrap();
        record_verdict(
            &path,
            "p-1",
            Verdict::Accepted,
            VerdictDetails {
                task: Some("task-1"),
                note: Some("fine"),
                session: None,
            },
            now(),
        )
        .unwrap();
        record_verdict(
            &path,
            "p-2",
            Verdict::Reworked,
            VerdictDetails::default(),
            now(),
        )
        .unwrap();
        let rows = stats(&path, None, None, &test_config()).unwrap();
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(
            (r.picks, r.accepted, r.reworked, r.rejected, r.verdicts),
            (3, 1, 1, 0, 2)
        );
        assert_eq!(r.accepted_pct, Some(50.0));
        assert!(r.provisional);
    }

    #[test]
    fn verdicts_need_a_recorded_pick_and_a_one_line_note() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h.jsonl");
        record_pick(&path, &pick(&["p-1"], "codex/x"), Size::Small, now()).unwrap();
        assert!(
            record_verdict(
                &path,
                "p-9",
                Verdict::Accepted,
                VerdictDetails::default(),
                now()
            )
            .is_err()
        );
        assert!(
            record_verdict(
                &path,
                "p-1",
                Verdict::Accepted,
                VerdictDetails {
                    note: Some("a\nb"),
                    ..Default::default()
                },
                now()
            )
            .is_err()
        );
        let long = "x".repeat(MAX_NOTE + 1);
        assert!(
            record_verdict(
                &path,
                "p-1",
                Verdict::Accepted,
                VerdictDetails {
                    note: Some(&long),
                    ..Default::default()
                },
                now()
            )
            .is_err()
        );
    }

    #[test]
    fn stats_skip_torn_lines_and_filter_by_route() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h.jsonl");
        record_pick(&path, &pick(&["p-1"], "codex/x"), Size::Small, now()).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"type\":\"pi")
            .unwrap();
        assert_eq!(
            stats(&path, Some("review.code"), None, &test_config())
                .unwrap()
                .len(),
            1
        );
        assert!(
            stats(&path, Some("other"), None, &test_config())
                .unwrap()
                .is_empty()
        );
    }
}

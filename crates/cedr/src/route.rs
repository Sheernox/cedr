//! `cedr route ...`: pick, tag, list, verdicts and stats over `cedr-route` (docs/route.md, Commands).
//! Exit codes: 0 delegate to the printed target, 1 keep the work, 2 usage, config or I/O failure.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cedr_route::config::Span;
use cedr_route::edit::{self, Scope};
use cedr_route::history::{self, Verdict};
use cedr_route::pick::{self, Pick, Size};
use cedr_route::readers;
use cedr_route::readings::{MAX_BYTES, parse_doc, read_limited};
use cedr_route::room::Room;
use cedr_route::session::{Overrides, Session};
use cedr_route::sync::Pulled;
use cedr_route::{Error, Result};
use chrono::Utc;
use clap::{Args, Subcommand, ValueEnum};
use serde_json::Value;

#[derive(Clone, Copy, ValueEnum)]
pub enum PickFormat {
    Text,
    Json,
    T3,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ListFormat {
    Text,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum SizeArg {
    Small,
    Medium,
    Large,
}

impl From<SizeArg> for Size {
    fn from(s: SizeArg) -> Size {
        match s {
            SizeArg::Small => Size::Small,
            SizeArg::Medium => Size::Medium,
            SizeArg::Large => Size::Large,
        }
    }
}

#[derive(Args)]
pub struct ConfigArg {
    /// routes.toml to use instead of the usual search
    #[arg(long, global = true)]
    config: Option<PathBuf>,
}

impl ConfigArg {
    pub fn path(&self) -> Option<&Path> {
        self.config.as_deref()
    }
}

#[derive(Args)]
pub struct WaitArgs {
    route: String,
    #[arg(long, value_enum, default_value_t = SizeArg::Medium)]
    size: SizeArg,
    /// Harness to leave out of the wait; repeatable. Unlike a pick's, it starts no rest
    #[arg(long)]
    avoid: Vec<String>,
    /// Say whether there is room, and when there should be, without waiting
    #[arg(long, conflicts_with_all = ["timeout", "interval"])]
    check: bool,
    /// Give up after this long, e.g. 30m or 2h (default: wait until there is room)
    #[arg(long, value_name = "TIME", value_parser = wait_limit)]
    timeout: Option<Span>,
    /// Seconds between readings
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..=3600))]
    interval: u64,
    #[arg(long, value_enum, default_value_t = ListFormat::Text)]
    format: ListFormat,
    /// Readings JSON replacing the configured sources, read again each time (`-` for stdin, with --check)
    #[arg(long)]
    readings: Option<PathBuf>,
    /// {"<harness>": [model ids]} replacing the model lists (`-` for stdin, with --check)
    #[arg(long)]
    models: Option<PathBuf>,
}

fn wait_limit(text: &str) -> std::result::Result<Span, String> {
    match Span::parse(text) {
        Ok(span) if !span.is_off() => Ok(span),
        _ => Err("must be a whole number with m or h, like 30m or 2h".into()),
    }
}

#[derive(Args)]
pub struct SourceArgs {
    /// Readings JSON replacing the configured sources (`-` for stdin)
    #[arg(long)]
    pub readings: Option<PathBuf>,
    /// {"<harness>": [model ids]} replacing the model lists (`-` for stdin)
    #[arg(long)]
    pub models: Option<PathBuf>,
    /// Do not record the pick in the local history
    #[arg(long)]
    pub no_record: bool,
}

#[derive(Subcommand)]
pub enum RouteCommand {
    /// Show the grants declared for each harness on this machine
    Grants {
        #[arg(long, value_enum, default_value_t = ListFormat::Text)]
        format: ListFormat,
    },
    /// Declare a grant in the trusted machine file
    Grant {
        harness: String,
        /// Account capability (cyber.defense or cyber.offense)
        grant: cedr_route::config::Grant,
    },
    /// Remove a grant from the trusted machine file
    Revoke {
        harness: String,
        /// Account capability (cyber.defense or cyber.offense)
        grant: cedr_route::config::Grant,
    },
    /// Generate starter routes for the agents on this machine
    Init(crate::route_init::Args),
    /// Choose the harness and model for a route
    Pick {
        route: String,
        #[arg(long, value_enum, default_value_t = SizeArg::Medium)]
        size: SizeArg,
        /// Harness to skip (it just failed on a limit or capacity); repeatable
        #[arg(long)]
        avoid: Vec<String>,
        /// Keep this session's picks on the account the first one chose, while `[accounts] affinity` allows
        #[arg(long, value_name = "KEY")]
        session_key: Option<String>,
        /// Pick a judge for the recorded draft pick P (this route must be the draft route's judge)
        #[arg(long, value_name = "P", conflicts_with = "escalates")]
        judges: Option<String>,
        /// Pick where draft pick P escalates after its judge said ESCALATE (this route must be the
        /// draft route's escalate)
        #[arg(long, value_name = "P")]
        escalates: Option<String>,
        #[arg(long, value_enum, default_value_t = PickFormat::Text)]
        format: PickFormat,
        #[command(flatten)]
        sources: SourceArgs,
    },
    /// Wait until a pick for the route would delegate, then exit 0
    Wait(WaitArgs),
    /// End a harness's rest after `--avoid` early
    Uncool {
        /// A harness defined in the routes
        harness: String,
    },
    /// Tag a model the user named, without routing
    Manual {
        /// <harness>/<model>, a family name or an exact id
        target: String,
        #[arg(long, default_value = "")]
        effort: String,
        #[arg(long, value_enum, default_value_t = PickFormat::Text)]
        format: PickFormat,
        #[command(flatten)]
        sources: SourceArgs,
    },
    /// State of every harness's plan
    Pools {
        /// Show which source each reading came from, its age and any missing window
        #[arg(long)]
        explain: bool,
        #[arg(long, value_enum, default_value_t = ListFormat::Text)]
        format: ListFormat,
        /// Readings JSON replacing the configured sources (`-` for stdin)
        #[arg(long)]
        readings: Option<PathBuf>,
    },
    /// Routes and their tier chains
    List,
    /// What a route would pick at each size now, and each candidate's state and thresholds
    Show {
        route: String,
        #[arg(long, value_enum, default_value_t = ListFormat::Text)]
        format: ListFormat,
        /// Readings JSON replacing the configured sources (`-` for stdin)
        #[arg(long)]
        readings: Option<PathBuf>,
        /// {"<harness>": [model ids]} replacing the model lists (`-` for stdin)
        #[arg(long)]
        models: Option<PathBuf>,
    },
    /// The model ids each harness offers
    Models {
        #[arg(long, value_enum, default_value_t = ListFormat::Text)]
        format: ListFormat,
        /// Readings JSON replacing the configured sources (`-` for stdin)
        #[arg(long)]
        readings: Option<PathBuf>,
        /// {"<harness>": [model ids]} replacing the model lists (`-` for stdin)
        #[arg(long)]
        models: Option<PathBuf>,
    },
    /// Show or change plan thresholds, for every plan or for one plan or route
    Thresholds {
        /// Only this plan; with --route, only this plan on that route
        #[arg(long)]
        harness: Option<String>,
        /// Only this route
        #[arg(long)]
        route: Option<String>,
        /// Set a threshold, e.g. weekly_conserve=70 or unknown_sizes=small; repeatable
        #[arg(long, value_name = "KEY=VALUE")]
        set: Vec<String>,
        /// Fall back to the next layer for this threshold; repeatable
        #[arg(long, value_name = "KEY")]
        unset: Vec<String>,
        /// Output when only showing
        #[arg(long, value_enum, default_value_t = ListFormat::Text)]
        format: ListFormat,
    },
    /// Add a candidate to a route, or update the one with that target
    Add {
        route: String,
        /// self, or <harness>/<model> with a family name or an exact id
        target: String,
        #[arg(long)]
        effort: Option<String>,
        /// Candidates in a row with the same tier compete on plan use
        #[arg(long)]
        tier: Option<i64>,
        /// Only this work, e.g. small,medium
        #[arg(long, value_enum, value_delimiter = ',')]
        sizes: Vec<SizeArg>,
        /// Modes the harness defines, e.g. ultracode; an empty value removes them
        #[arg(long, value_delimiter = ',')]
        modes: Option<Vec<String>>,
        /// Position in the route, from 1; default before a final self, or last
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        at: Option<u32>,
    },
    /// Remove a candidate from a route
    Remove { route: String, target: String },
    /// Turn a route on
    Enable { route: String },
    /// Turn a route off, so its work is always kept
    Disable { route: String },
    /// How each group of accounts shares its work; with options, change it
    Accounts(AccountsArgs),
    /// Record a verdict on a pick
    Verdict {
        id: String,
        #[arg(value_parser = ["accepted", "reworked", "redone", "rejected", "refused"])]
        verdict: String,
        /// The orchestrator's task id for the delegated work
        #[arg(long)]
        task: Option<String>,
        /// One line, at most 120 characters
        #[arg(long)]
        note: Option<String>,
        /// Monitor session id (s- plus 12 hex digits) or the harness's native id
        #[arg(long, value_name = "ID")]
        session: Option<String>,
    },
    /// Picks, verdicts and matched Monitor usage per route and model
    Stats {
        /// Count picks made on or after this day (YYYY-MM-DD, UTC)
        #[arg(long, value_name = "YYYY-MM-DD")]
        since: Option<String>,
        /// Only this route
        #[arg(long)]
        route: Option<String>,
        #[arg(long, value_enum, default_value_t = ListFormat::Text)]
        format: ListFormat,
    },
    /// Latest picks and council results
    History {
        /// Only this route
        #[arg(long)]
        route: Option<String>,
        /// Only picks without a verdict
        #[arg(long)]
        unjudged: bool,
        /// Records to show, newest first (at most 500)
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long, value_enum, default_value_t = ListFormat::Text)]
        format: ListFormat,
    },
    /// Convert a legacy routing.toml to routes.toml
    Import { path: PathBuf },
    /// Claude Code status line: capture plan usage for the claude-statusline reader
    Statusline {
        /// The harness to capture for (default: inferred from CLAUDE_CONFIG_DIR)
        #[arg(long)]
        harness: Option<String>,
        /// Your own status line command, run with the same input; its output is printed instead
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// Push history, pull the org's shared routes and send this machine's snapshot to the cedr.dev app
    Sync {
        /// Only send history; do not pull routes or send the snapshot
        #[arg(long, conflicts_with = "pull_only")]
        push_only: bool,
        /// Only pull the org's shared routes
        #[arg(long)]
        pull_only: bool,
        /// Print only errors (background syncs)
        #[arg(long)]
        quiet: bool,
    },
}

#[derive(clap::Args)]
pub struct AccountsArgs {
    /// Only this account group; a strategy set without one is the default for every group
    #[arg(long)]
    group: Option<String>,
    #[arg(long, value_parser = ["balanced", "fill-first", "round-robin", "weighted", "headroom", "soonest-reset"])]
    strategy: Option<String>,
    /// What weighted counts against each weight
    #[arg(long, value_parser = ["picks", "size", "use"])]
    weigh_by: Option<String>,
    /// How far back weighted counts picks, from 1m to 720h
    #[arg(long, value_name = "SPAN")]
    weigh_over: Option<String>,
    /// An account's share under weighted, or plan size under headroom, 1 to 1000; repeatable
    #[arg(long, value_name = "HARNESS=N", value_parser = harness_number)]
    weight: Vec<(String, i64)>,
    /// An account's place under fill-first, higher first; repeatable
    #[arg(long, value_name = "HARNESS=N", value_parser = harness_number, allow_hyphen_values = true)]
    priority: Vec<(String, i64)>,
    #[arg(long, value_enum, default_value_t = ListFormat::Text)]
    format: ListFormat,
}

fn harness_number(text: &str) -> std::result::Result<(String, i64), String> {
    let bad = || format!("{text:?} is not <harness>=<whole number>");
    let (harness, n) = text.split_once('=').ok_or_else(bad)?;
    Ok((harness.to_string(), n.parse().map_err(|_| bad())?))
}

/// `route accounts`: the groups as a pick sees them now, or an edit to how they share.
fn accounts(args: &AccountsArgs, config: Option<&Path>) -> Result<ExitCode> {
    let edit = edit::AccountsEdit {
        group: args.group.as_deref(),
        strategy: args.strategy.as_deref(),
        weigh_by: args.weigh_by.as_deref(),
        weigh_over: args.weigh_over.as_deref(),
        weights: &args.weight,
        priorities: &args.priority,
    };
    if let Some(change) = edit.describe() {
        return apply_edit(config, &change, |text| edit::set_accounts(text, &edit));
    }
    let mut session = open(config, None, None)?;
    session.accounts.read_picks(&history::default_path())?;
    let groups = session.context().account_groups(args.group.as_deref())?;
    match args.format {
        ListFormat::Json => println!(
            "{}",
            serde_json::to_string_pretty(&groups).expect("groups serialize")
        ),
        ListFormat::Text => {
            for g in &groups {
                let weighing = if g.strategy == "weighted" {
                    format!(" by {} over {}", g.weigh_by, g.weigh_over)
                } else {
                    String::new()
                };
                println!("{}: {}{weighing}", g.group, g.strategy);
                for a in &g.accounts {
                    println!(
                        "  {} {}{} weight {} ({}%) priority {} picks {}{}",
                        a.harness,
                        a.state.as_str(),
                        if a.paused { ", paused" } else { "" },
                        a.weight,
                        a.share_pct,
                        a.priority,
                        a.picks,
                        a.resets_at
                            .as_ref()
                            .map(|at| format!(" resets {at}"))
                            .unwrap_or_default()
                    );
                }
            }
            if groups.is_empty() {
                println!("No account group has two plans; see docs/route.md, Accounts");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Edits the routes.toml in use and reports the change (docs/route.md, Editing).
fn apply_edit(
    config: Option<&Path>,
    change: &str,
    f: impl FnOnce(&str) -> Result<String>,
) -> Result<ExitCode> {
    let path = cedr_route::config::locate(config, &cwd()?)?;
    let applied = edit::apply(&path.path, f)?;
    println!(
        "{}: {change} (rules {} -> {})",
        applied.path.display(),
        applied.old_rules,
        applied.new_rules
    );
    Ok(ExitCode::SUCCESS)
}

fn print_view(v: &pick::RouteView) {
    println!(
        "{} {} rules {}{}",
        v.id,
        if v.enabled { "on" } else { "off" },
        v.rules,
        if v.work.is_empty() {
            String::new()
        } else {
            format!(" | {}", v.work)
        }
    );
    if !v.requires.is_empty() {
        println!("  requires {}", pick::grant_names(&v.requires));
    }
    for p in &v.picks {
        let to = if p.reason.starts_with("no granted delegate:") {
            "stop".to_string()
        } else if p.targets.is_empty() {
            "keep".to_string()
        } else {
            p.targets.join(", ")
        };
        println!("  {:6} -> {to} ({})", p.size.as_str(), p.reason);
    }
    for c in &v.candidates {
        let mut line = format!("  {}", c.target);
        if let Some(m) = &c.model {
            line.push_str(&format!(" = {m}"));
        }
        if !c.effort.is_empty() {
            line.push_str(&format!(" {}", c.effort));
        }
        if let Some(t) = c.tier {
            line.push_str(&format!(" tier {t}"));
        }
        if !c.share.is_empty() {
            line.push_str(&format!(" shared with {}", c.share.join(",")));
        }
        if let Some(sizes) = &c.sizes {
            let names: Vec<&str> = sizes.iter().map(|s| s.as_str()).collect();
            line.push_str(&format!(" only {}", names.join(",")));
        }
        if !c.requires.is_empty() {
            line.push_str(&format!(
                " [requires {}; granted {}]",
                pick::grant_names(&c.requires),
                c.granted
            ));
        }
        println!("{line}");
        if let (Some(state), Some(summary)) = (c.state, &c.summary) {
            let takes: Vec<&str> = c.takes.iter().map(|s| s.as_str()).collect();
            println!(
                "    {} | {summary} | takes {}",
                state.as_str(),
                if takes.is_empty() {
                    "nothing".to_string()
                } else {
                    takes.join(",")
                }
            );
        }
        let changed: Vec<String> = c
            .thresholds
            .iter()
            .filter(|r| r.from != "default")
            .map(|r| format!("{}={} ({})", r.key, r.value, r.from))
            .collect();
        if !changed.is_empty() {
            println!("    {}", changed.join(" "));
        }
    }
}

/// A JSON object from a file or stdin (`-`), refused past the readings size cap.
pub(crate) fn read_json(path: &Path) -> Result<Value> {
    let io = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    let bytes = if path == Path::new("-") {
        read_limited(std::io::stdin().lock(), MAX_BYTES).map_err(io)?
    } else {
        read_limited(std::fs::File::open(path).map_err(io)?, MAX_BYTES).map_err(io)?
    };
    parse_doc(&bytes).map_err(|message| Error::Parse {
        path: path.to_path_buf(),
        message,
    })
}

pub(crate) fn cwd() -> Result<PathBuf> {
    std::env::current_dir().map_err(|source| Error::Io {
        path: PathBuf::from("."),
        source,
    })
}

pub(crate) fn open(
    config: Option<&Path>,
    readings: Option<&Path>,
    models: Option<&Path>,
) -> Result<Session> {
    let overrides = Overrides {
        readings: readings.map(read_json).transpose()?,
        models: models.map(read_json).transpose()?,
    };
    let session = Session::open(config, &cwd()?, overrides)?;
    for w in &session.warnings {
        eprintln!("cedr: {w}");
    }
    Ok(session)
}

/// `route wait`: reads the plans again until a pick would delegate. Only the first read can fail the
/// command, so a passing problem does not end a wait of hours.
fn wait(args: &WaitArgs, config: Option<&Path>) -> Result<ExitCode> {
    let stdin = |p: &Option<PathBuf>| p.as_deref() == Some(Path::new("-"));
    if !args.check && (stdin(&args.readings) || stdin(&args.models)) {
        return Err(Error::Usage(
            "stdin can be read only once; give a file, or add --check".into(),
        ));
    }
    // A shorter one would ask every agent for its usage without pause; a file costs nothing.
    if args.interval < 10 && args.readings.is_none() {
        return Err(Error::Usage("--interval must be at least 10".into()));
    }
    let deadline = args.timeout.map(|t| Utc::now() + t.duration());
    let mut session = open(config, args.readings.as_deref(), args.models.as_deref())?;
    let mut told = None;
    loop {
        let room = session
            .context()
            .room(&args.route, args.size.into(), &args.avoid)?;
        let left = deadline.map(|d| d - Utc::now());
        let timed_out = left.is_some_and(|l| l <= chrono::Duration::zero());
        if room.ready || room.reason.is_some() || args.check || timed_out {
            return Ok(print_room(&room, args.format, timed_out && !args.check));
        }
        let status = waiting_for(&room, session.now);
        let key: Vec<_> = room.waiting.iter().map(|w| (w.state, w.until)).collect();
        if told.as_ref() != Some(&key) {
            eprintln!("cedr: waiting for {}: {status}", room.route);
            told = Some(key);
        }
        let pause = std::time::Duration::from_secs(args.interval);
        std::thread::sleep(match left.and_then(|l| l.to_std().ok()) {
            Some(left) => pause.min(left),
            None => pause,
        });
        let overrides = || -> Result<Overrides> {
            Ok(Overrides {
                readings: args.readings.as_deref().map(read_json).transpose()?,
                models: args.models.as_deref().map(read_json).transpose()?,
            })
        };
        match overrides().and_then(|o| Session::open(config, &cwd()?, o)) {
            Ok(read) => session = read,
            Err(e) => {
                eprintln!("cedr: plans not read again, still waiting: {e}");
                // The previous readings age on, so an old one cannot pass for room.
                session.now = Utc::now();
            }
        }
    }
}

/// `codex/gpt-6.1-sol=out, claude/claude-opus-5-5=conserve; room expected 2026-11-06 14:30 (in 1h42m)`
fn waiting_for(room: &Room, now: chrono::DateTime<Utc>) -> String {
    let plans: Vec<String> = room
        .waiting
        .iter()
        .map(|w| format!("{}={}", w.target, w.state))
        .collect();
    let next = match room.next {
        Some(at) => format!(
            "room expected {} (in {})",
            at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M"),
            cedr_monitor::limits::duration((at - now).num_seconds())
        ),
        None => "no reading says when".to_string(),
    };
    format!("{}; {next}", plans.join(", "))
}

fn print_room(room: &Room, format: ListFormat, timed_out: bool) -> ExitCode {
    if let ListFormat::Json = format {
        println!(
            "{}",
            serde_json::to_string_pretty(room).expect("room serializes")
        );
    } else if room.ready {
        println!("ready: {} -> {}", room.route, room.targets.join(", "));
    } else if let Some(reason) = &room.reason {
        let word = if room.stop { "stop" } else { "no room" };
        println!("{word}: {} ({reason}); waiting will not help", room.route);
    } else {
        let word = if timed_out { "timed out" } else { "full" };
        println!("{word}: {}: {}", room.route, waiting_for(room, Utc::now()));
    }
    match (room.ready, room.stop) {
        (true, _) => ExitCode::SUCCESS,
        (false, true) => ExitCode::from(4),
        (false, false) => ExitCode::from(1),
    }
}

/// The T3 target object, spaced the way Python's `json.dumps` prints it so Python tooling sees identical text.
fn t3_json(d: &pick::Delegate) -> String {
    let q = |s: &str| serde_json::to_string(s).expect("string serializes");
    let options: Vec<String> =
        d.t3.options
            .iter()
            .map(|(k, v)| format!("{}: {}", q(k), v))
            .collect();
    format!(
        "{{\"providerInstanceId\": {}, \"model\": {}, \"options\": {{{}}}}}",
        q(&d.t3.provider_instance_id),
        q(&d.t3.model),
        options.join(", ")
    )
}

pub(crate) fn print_pick(p: &Pick, format: PickFormat) -> ExitCode {
    if let PickFormat::Json = format {
        println!(
            "{}",
            serde_json::to_string_pretty(p).expect("pick serializes")
        );
    } else if p.stop {
        println!(
            "stop: {} ({}); ask the user before doing this work",
            p.route,
            p.reason.as_deref().unwrap_or_default()
        );
    } else if p.delegates.is_empty() {
        let orch = p
            .orchestrator
            .as_ref()
            .map(|o| format!("; {o}"))
            .unwrap_or_default();
        println!(
            "keep: {} ({}){orch}",
            p.route,
            p.reason.as_deref().unwrap_or("")
        );
    } else {
        for d in &p.delegates {
            println!("{}", d.tag);
            match format {
                PickFormat::T3 => println!("  delegate_task role={} target={}", p.role, t3_json(d)),
                _ => println!("  {} role={}", d.target, p.role),
            }
            if let Some(member) = &d.spare_for {
                println!("  spare for {member}");
            }
            if !d.prefix.is_empty() {
                println!("  brief starts: {}", d.prefix);
            }
        }
        if let Some(c) = &p.cascade {
            println!(
                "  cascade: judge {}, escalate {}",
                c.judge,
                c.escalate.as_deref().unwrap_or("self")
            );
        }
        if p.council && !p.skipped.is_empty() {
            println!(
                "absent (report, never substitute): {}",
                p.skipped.join(", ")
            );
        }
    }
    if p.stop {
        ExitCode::from(4)
    } else if p.delegates.is_empty() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

pub(crate) fn record(
    p: &Pick,
    size: Size,
    sources: &SourceArgs,
    config: Option<&Path>,
) -> Result<()> {
    if sources.no_record {
        return Ok(());
    }
    history::record_pick(&history::default_path(), p, size, Utc::now())?;
    auto_sync(config);
    Ok(())
}

/// Records what a pick sets in the local account state: the rest of each avoided harness and the
/// account a session key keeps (docs/route.md, Accounts). Shared so the CLI and MCP agree.
pub(crate) fn settle_accounts(
    session: &Session,
    p: &Pick,
    avoid: &[String],
    key: Option<&str>,
) -> Result<()> {
    cedr_route::accounts::settle(
        &session.loaded.config,
        &cedr_route::accounts::state_path(),
        p,
        avoid,
        key,
        session.now,
    )
}

/// Ends a harness's rest early (docs/route.md, Accounts); shared so the CLI and MCP refuse the same
/// unknown harness. Returns whether it was resting.
pub(crate) fn uncool(config: Option<&Path>, harness: &str) -> Result<bool> {
    let loaded = Session::config_only(config, &cwd()?)?;
    if !loaded.config.harnesses.contains_key(harness) {
        return Err(Error::Usage(format!(
            "unknown harness {harness:?}; harnesses: {}",
            loaded
                .config
                .harnesses
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    cedr_route::accounts::uncool(&cedr_route::accounts::state_path(), harness, Utc::now())
}

/// CLI and MCP share normalization so neither can write a native session id to history.
pub(crate) fn record_verdict(
    id: &str,
    verdict: &str,
    task: Option<&str>,
    note: Option<&str>,
    session: Option<&str>,
) -> Result<()> {
    let path = history::default_path();
    let verdict = Verdict::parse(verdict)?;
    let session = session
        .map(|id_or_native| {
            let target = history::pick_target(&path, id)?;
            let (harness, _) = target.split_once('/').ok_or_else(|| {
                Error::Usage("the recorded pick has no harness for a Monitor session".into())
            })?;
            if id_or_native.trim().is_empty() {
                return Err(Error::Usage("session id must not be empty".into()));
            }
            let stored = id_or_native
                .strip_prefix("s-")
                .is_some_and(|hex| hex.len() == 12 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
            Ok(if stored {
                id_or_native.to_ascii_lowercase()
            } else {
                cedr_monitor::session_id(harness, id_or_native)
            })
        })
        .transpose()?;
    history::record_verdict(
        &path,
        id,
        verdict,
        history::VerdictDetails {
            task,
            note,
            session,
        },
        Utc::now(),
    )
}

/// Bridge local Route history and Monitor's read-only usage store for both CLI and MCP.
pub(crate) fn stats(
    route: Option<&str>,
    since: Option<&str>,
    config: &cedr_route::config::Config,
) -> Result<Vec<history::StatRow>> {
    let path = cedr_monitor::store::path();
    let monitor_error = |error| Error::Parse {
        path: path.clone(),
        message: format!("could not read Monitor usage: {error}"),
    };
    let db = cedr_monitor::store::Store::open_read_only(&path).map_err(monitor_error)?;
    history::stats(
        &history::default_path(),
        route,
        since,
        config,
        |target, session, start, end| {
            let (Some(db), Some((harness, model))) = (&db, target.split_once('/')) else {
                return Ok(None);
            };
            cedr_monitor::report::route_usage(db, harness, model, session, start, end)
                .map_err(monitor_error)
        },
    )
}

fn print_usage(rows: &[history::StatRow]) {
    println!(
        "\n{:<16} {:<32} {:>13} {:>12} {:>12} {:>21}",
        "route", "target", "matched_picks", "tokens", "cost_usd", "cost_per_accepted_usd"
    );
    let cost = |value: Option<f64>| value.map_or_else(|| "-".into(), |n| format!("{n:.6}"));
    for row in rows.iter().filter(|row| row.matched_picks > 0) {
        let target = format!(
            "{}{}",
            row.target,
            if row.preview { " (preview)" } else { "" }
        );
        println!(
            "{:<16} {:<32} {:>13} {:>12} {:>12} {:>21}",
            row.route,
            target,
            row.matched_picks,
            row.tokens.map_or_else(|| "-".into(), |n| n.to_string()),
            cost(row.cost_usd),
            cost(row.cost_per_accepted_usd),
        );
    }
}

/// Starts a background sync when one is due and the config in use has `[sync]` with `auto` on
/// (docs/route.md, Sync). The throttle comes first, so a status line render costs one stat until
/// a sync is due. It never fails the caller: a problem starting it goes to the sync log, which the
/// next manual `cedr route sync` shows.
pub(crate) fn auto_sync(config: Option<&Path>) {
    let start = || -> Result<()> {
        if !cedr_route::sync::auto_now()? {
            return Ok(());
        }
        // No routes.toml (a status line outside any setup) means nothing to sync, and a broken one
        // is reported by the command that reads it, not once per status line render here.
        let Ok(path) = cedr_route::config::machine_path(config) else {
            return Ok(());
        };
        let Ok(local) = cedr_route::config::load_local(&path) else {
            return Ok(());
        };
        if !local.sync.is_some_and(|s| s.auto) {
            return Ok(());
        }
        let exe = std::env::current_exe().map_err(|e| {
            Error::Config(format!(
                "sync background: cannot find the cedr program ({e})"
            ))
        })?;
        cedr_route::sync::auto_start(&exe, &path)
    };
    if let Err(e) = start() {
        write_sync_log(&e.to_string());
    }
}

/// Leaves a background sync's error for the next manual run; failing that, stderr is all there is.
fn write_sync_log(message: &str) {
    let path = cedr_route::sync::log_path();
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, format!("{message}\n")));
    if let Err(e) = written {
        eprintln!("cedr: {message} (and cannot write {}: {e})", path.display());
    }
}

fn age(seconds: i64) -> String {
    match seconds {
        ..0 => "in the future".into(),
        0..60 => format!("{seconds}s ago"),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86400 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86400),
    }
}

fn explain_text(e: &cedr_route::explain::Explanation) -> String {
    use cedr_route::readings::{Served, SourceResult};
    use std::fmt::Write;
    // Window ids and families can come from a feed.
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>();
    let mut out = String::new();
    for p in &e.plans {
        let _ = writeln!(out, "{:8} {}", p.state.as_str(), clean(&p.summary));
        if let Some(source) = p.source {
            let how = match p.served {
                Some(Served::Cached) => " (cached)",
                Some(Served::Fallback) => " (last cached copy; its read failed)",
                _ => "",
            };
            let read = p.age_seconds.map_or("read at an unknown time".into(), |s| {
                format!("read {}", age(s))
            });
            let error = if p.error {
                "; it reported an error"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "  from {source}{how}, {read}, usable for {}s{error}",
                p.fresh_seconds
            );
        }
        for w in &p.windows {
            let family = w.family.as_ref().map(|f| format!(" {} only", clean(f)));
            let percent = w.percent.map_or("?".into(), |n| format!("{n:.0}%"));
            let reason = w.reason.map(|r| format!(" ({r})"));
            let reader = w.reader.map(|r| format!(", {r}"));
            let read = w.age_seconds.map(|s| format!(", {}", age(s)));
            let _ = writeln!(
                out,
                "  {}{} {percent} {}{}{}{}",
                clean(&w.window),
                family.unwrap_or_default(),
                w.state.as_str(),
                reason.unwrap_or_default(),
                reader.unwrap_or_default(),
                read.unwrap_or_default()
            );
        }
        if !p.missing.is_empty() {
            let _ = writeln!(out, "  missing {}", clean(&p.missing.join(", ")));
        }
    }
    let _ = writeln!(out, "Sources, first to last:");
    for (i, s) in e.sources.iter().enumerate() {
        let supplied = s.supplied.join(", ");
        let result = match (s.result, supplied.is_empty()) {
            (SourceResult::Covered, _) => "not read: an earlier source has its plan".into(),
            (SourceResult::Failed, _) => "failed".into(),
            (_, true) => "read, but supplied no plan".into(),
            (_, false) => format!("supplied {supplied}"),
        };
        let _ = writeln!(out, "  {} {:18} {result}", i + 1, s.source);
    }
    if e.sources.is_empty() {
        let _ = writeln!(out, "  none configured");
    }
    out
}

pub fn run(command: RouteCommand, config: &ConfigArg) -> Result<ExitCode> {
    let config = config.config.as_deref();
    match command {
        RouteCommand::Grants { format } => {
            let loaded = Session::config_only(config, &cwd()?)?;
            for warning in loaded.warnings {
                eprintln!("cedr: {warning}");
            }
            let rows = loaded.config.grant_rows();
            match format {
                ListFormat::Json => println!(
                    "{}",
                    serde_json::to_string_pretty(&rows).expect("grants serialize")
                ),
                ListFormat::Text => {
                    for row in rows {
                        println!(
                            "{} {}",
                            row.harness,
                            if row.grants.is_empty() {
                                "none".into()
                            } else {
                                pick::grant_names(&row.grants)
                            }
                        );
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::Grant { ref harness, grant }
        | RouteCommand::Revoke { ref harness, grant } => {
            let add = matches!(command, RouteCommand::Grant { .. });
            let path = cedr_route::config::machine_path(config)?;
            edit::change_grant(&path, harness, grant, add)?;
            println!(
                "{}: {harness} {} {grant}",
                path.display(),
                if add { "granted" } else { "revoked" }
            );
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::Init(args) => crate::route_init::run(args, config),
        RouteCommand::Pick {
            route,
            size,
            avoid,
            session_key,
            judges,
            escalates,
            format,
            sources,
        } => {
            if let Some(key) = &session_key {
                cedr_route::accounts::check_session_key(key)?;
            }
            let session = open(
                config,
                sources.readings.as_deref(),
                sources.models.as_deref(),
            )?;
            crate::telemetry::count("route_routes", session.loaded.config.routes.len());
            let mut p = session.context().pick_session(
                &route,
                size.into(),
                &avoid,
                session_key.as_deref(),
            )?;
            history::link_pick(
                &history::default_path(),
                &session.loaded.config,
                &mut p,
                judges.as_deref(),
                escalates.as_deref(),
            )?;
            record(&p, size.into(), &sources, config)?;
            if !sources.no_record {
                settle_accounts(&session, &p, &avoid, session_key.as_deref())?;
            }
            Ok(print_pick(&p, format))
        }
        RouteCommand::Accounts(args) => accounts(&args, config),
        RouteCommand::Wait(args) => wait(&args, config),
        RouteCommand::Uncool { harness } => {
            let was = uncool(config, &harness)?;
            println!(
                "{harness}: {}",
                if was { "rest ended" } else { "not resting" }
            );
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::Manual {
            target,
            effort,
            format,
            sources,
        } => {
            let session = open(
                config,
                sources.readings.as_deref(),
                sources.models.as_deref(),
            )?;
            let p = session.context().manual(&target, &effort)?;
            record(&p, Size::Medium, &sources, config)?;
            Ok(print_pick(&p, format))
        }
        RouteCommand::Pools {
            explain,
            format,
            readings,
        } => {
            let session = open(config, readings.as_deref(), None)?;
            if explain {
                let e = session.context().explain();
                match format {
                    ListFormat::Json => println!(
                        "{}",
                        serde_json::to_string_pretty(&e).expect("explanation serializes")
                    ),
                    ListFormat::Text => print!("{}", explain_text(&e)),
                }
                return Ok(ExitCode::SUCCESS);
            }
            let rows = session.context().pools();
            match format {
                ListFormat::Json => println!(
                    "{}",
                    serde_json::to_string_pretty(&rows).expect("rows serialize")
                ),
                ListFormat::Text => {
                    for r in rows {
                        let family = if r.family.is_empty() {
                            String::new()
                        } else {
                            format!(" ({} models)", r.family)
                        };
                        let rest = r
                            .cooling_until
                            .as_deref()
                            .map(|until| format!(" (cooling until {until})"))
                            .unwrap_or_default();
                        println!("{:8} {}{family}{rest}", r.state.as_str(), r.summary);
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::List => {
            let loaded = Session::config_only(config, &cwd()?)?;
            for r in pick::list(&loaded.config) {
                let chain: Vec<String> = r.tiers.iter().map(|t| t.join(" = ")).collect();
                let requires = if r.requires.is_empty() {
                    String::new()
                } else {
                    format!(" requires {}", pick::grant_names(&r.requires))
                };
                let cascade = r
                    .judge
                    .as_ref()
                    .map(|j| {
                        format!(
                            " | judge {j} -> {}",
                            r.escalate.as_deref().unwrap_or("self")
                        )
                    })
                    .unwrap_or_default();
                println!(
                    "{:16} {} {}{requires}{cascade}",
                    r.id,
                    if r.enabled { "on " } else { "off" },
                    chain.join(" > ")
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::Show {
            route,
            format,
            readings,
            models,
        } => {
            let session = open(config, readings.as_deref(), models.as_deref())?;
            let view = session.context().show(&route)?;
            match format {
                ListFormat::Json => println!(
                    "{}",
                    serde_json::to_string_pretty(&view).expect("view serializes")
                ),
                ListFormat::Text => print_view(&view),
            }
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::Models {
            format,
            readings,
            models,
        } => {
            let session = open(config, readings.as_deref(), models.as_deref())?;
            let rows = session.context().models();
            match format {
                ListFormat::Json => println!(
                    "{}",
                    serde_json::to_string_pretty(&rows).expect("rows serialize")
                ),
                ListFormat::Text => {
                    for r in rows {
                        println!("{:16} {}", r.harness, r.models.join(" "));
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::Thresholds {
            harness,
            route,
            set,
            unset,
            format,
        } => {
            let scope = match (&harness, &route) {
                (Some(h), Some(r)) => Scope::RouteHarness(r, h),
                (Some(h), None) => Scope::Harness(h),
                (None, Some(r)) => Scope::Route(r),
                (None, None) => Scope::All,
            };
            if set.is_empty() && unset.is_empty() {
                let loaded = Session::config_only(config, &cwd()?)?;
                let rows = edit::scope_limits(&loaded.config, &scope)?.rows();
                match format {
                    ListFormat::Json => println!(
                        "{}",
                        serde_json::to_string_pretty(&rows).expect("rows serialize")
                    ),
                    ListFormat::Text => {
                        for r in rows {
                            println!("{:18} {} ({})", r.key, r.value, r.from);
                        }
                    }
                }
                return Ok(ExitCode::SUCCESS);
            }
            let change = "thresholds changed";
            apply_edit(config, change, |text| {
                edit::set_thresholds(text, &scope, &set, &unset)
            })
        }
        RouteCommand::Add {
            route,
            target,
            effort,
            tier,
            sizes,
            modes,
            at,
        } => {
            let new = edit::CandidateEdit {
                target: &target,
                effort: effort.as_deref(),
                tier,
                sizes: (!sizes.is_empty()).then(|| sizes.into_iter().map(Size::from).collect()),
                modes: modes.map(|m| m.into_iter().filter(|m| !m.is_empty()).collect()),
                at: at.map(|n| n as usize - 1),
            };
            let change = format!("{route} has candidate {target}");
            apply_edit(config, &change, |text| {
                edit::add_candidate(text, &route, &new)
            })
        }
        RouteCommand::Remove { route, target } => {
            let change = format!("{route} no longer has candidate {target}");
            apply_edit(config, &change, |text| {
                edit::remove_candidate(text, &route, &target)
            })
        }
        RouteCommand::Enable { route } => apply_edit(config, &format!("{route} on"), |text| {
            edit::set_enabled(text, &route, true)
        }),
        RouteCommand::Disable { route } => apply_edit(config, &format!("{route} off"), |text| {
            edit::set_enabled(text, &route, false)
        }),
        RouteCommand::Verdict {
            id,
            verdict,
            task,
            note,
            session,
        } => {
            record_verdict(
                &id,
                &verdict,
                task.as_deref(),
                note.as_deref(),
                session.as_deref(),
            )?;
            println!("recorded {verdict} for {id}");
            auto_sync(config);
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::Stats {
            route,
            since,
            format,
        } => {
            let loaded = Session::config_only(config, &cwd()?)?;
            let rows = stats(route.as_deref(), since.as_deref(), &loaded.config)?;
            match format {
                ListFormat::Json => println!(
                    "{}",
                    serde_json::to_string_pretty(&rows).expect("rows serialize")
                ),
                ListFormat::Text => {
                    // Every column has a fixed width, so the header sits over its values.
                    let row = |cells: [&str; 12], mark: &str| {
                        println!(
                            "{:16} {:32} {:>5} {:>8} {:>8} {:>6} {:>8} {:>7} {:>9} {:>14} {:>6} {:>9}{mark}",
                            cells[0],
                            cells[1],
                            cells[2],
                            cells[3],
                            cells[4],
                            cells[5],
                            cells[6],
                            cells[7],
                            cells[8],
                            cells[9],
                            cells[10],
                            cells[11],
                        )
                    };
                    row(
                        [
                            "route",
                            "target",
                            "picks",
                            "accepted",
                            "reworked",
                            "redone",
                            "rejected",
                            "refused",
                            "accepted%",
                            "median_minutes",
                            "judged",
                            "escalated",
                        ],
                        "",
                    );
                    let dash = |v: Option<String>| v.unwrap_or_else(|| "-".into());
                    for r in &rows {
                        let target =
                            format!("{}{}", r.target, if r.preview { " (preview)" } else { "" });
                        let counts = [
                            r.picks, r.accepted, r.reworked, r.redone, r.rejected, r.refused,
                        ]
                        .map(|n| n.to_string());
                        let pct = dash(r.accepted_pct.map(|p| format!("{p:.1}")));
                        let median = dash(r.median_minutes.map(|n| format!("{n:.1}")));
                        let judged = dash(r.judged.map(|n| n.to_string()));
                        let escalated = dash(r.escalated.map(|n| n.to_string()));
                        row(
                            [
                                &r.route, &target, &counts[0], &counts[1], &counts[2], &counts[3],
                                &counts[4], &counts[5], &pct, &median, &judged, &escalated,
                            ],
                            if r.provisional { " (provisional)" } else { "" },
                        );
                    }
                    if rows.iter().any(|row| row.matched_picks > 0) {
                        print_usage(&rows);
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::Import { path } => {
            let text = std::fs::read_to_string(&path).map_err(|source| Error::Io {
                path: path.clone(),
                source,
            })?;
            print!("{}", cedr_route::import::convert(&text, &path)?);
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::History {
            route,
            limit,
            unjudged,
            format,
        } => {
            let rows =
                history::history(&history::default_path(), route.as_deref(), limit, unjudged)?;
            match format {
                ListFormat::Json => println!(
                    "{}",
                    serde_json::to_string_pretty(&rows).expect("rows serialize")
                ),
                ListFormat::Text => {
                    for r in rows {
                        let text = |key: &str| r[key].as_str().unwrap_or("-");
                        if r["type"] == "pick" {
                            println!(
                                "{} {} -> {} {} {} {}",
                                text("at"),
                                text("route"),
                                text("target"),
                                text("effort"),
                                r["verdict"]["verdict"].as_str().unwrap_or("-"),
                                text("id")
                            );
                        } else {
                            println!(
                                "{} {} council {} review {} of {} {}",
                                text("at"),
                                text("route"),
                                text("gate"),
                                r["round"],
                                // `rounds` counts revisions, so the last review is one more.
                                r["rounds"]
                                    .as_u64()
                                    .map(|n| (n + 1).to_string())
                                    .unwrap_or_else(|| "unlimited".into()),
                                text("id")
                            );
                        }
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        RouteCommand::Statusline { harness, command } => {
            let harness = harness.or_else(|| statusline_default_harness(config));
            let code = statusline(harness.as_deref(), &command);
            if harness.is_some() {
                auto_sync(config);
            }
            Ok(code)
        }
        RouteCommand::Sync {
            push_only,
            pull_only,
            quiet,
        } => {
            if !quiet {
                // A background run's failure surfaces here, once.
                let log = cedr_route::sync::log_path();
                if let Ok(text) = std::fs::read_to_string(&log) {
                    eprintln!("cedr: the last background sync failed: {}", text.trim());
                    let _ = std::fs::remove_file(&log);
                }
            }
            let Some(_lock) = cedr_route::sync::lock()? else {
                return if quiet {
                    Ok(ExitCode::SUCCESS)
                } else {
                    Err(Error::Config("another sync is running".into()))
                };
            };
            let result = sync(config, !pull_only, !push_only, quiet);
            match (&result, quiet) {
                (Err(e), true) => write_sync_log(&e.to_string()),
                (Ok(Some(warning)), true) => write_sync_log(warning),
                (Ok(None), true) => {
                    let _ = std::fs::remove_file(cedr_route::sync::log_path());
                }
                (Ok(Some(warning)), false) => eprintln!("cedr: {warning}"),
                _ => {}
            }
            result.map(|_| ExitCode::SUCCESS)
        }
    }
}

/// An alternate account needs a machine source to attribute its capture.
fn statusline_default_harness(config: Option<&Path>) -> Option<String> {
    let Some(dir) = readers::claude_config_dir().filter(|d| !readers::is_default_claude_dir(d))
    else {
        return Some("claude".into());
    };
    let path = cedr_route::config::machine_path(config).ok()?;
    let local = cedr_route::config::load_local(&path)
        .inspect_err(|e| eprintln!("cedr: cannot match the Claude account to machine routes ({e})"))
        .ok()?;
    readers::claude_harness_for_dir(&local, &dir).map(str::to_owned)
}

/// Captures Claude Code's status line input for the `claude-statusline` reader. A status line must
/// never fail or go blank, so problems are reported on stderr and the line is still printed.
fn statusline(capture: Option<&str>, command: &[String]) -> ExitCode {
    let harness = capture.unwrap_or("claude");
    let input = read_limited(std::io::stdin().lock(), MAX_BYTES).unwrap_or_default();
    let doc = serde_json::from_slice::<Value>(&input)
        .ok()
        .and_then(|v| readers::from_statusline(&v, harness, Utc::now()));
    if let (Some(harness), Some(d)) = (capture, &doc) {
        if let Err(e) = readers::save_capture(&readers::statusline_path(harness), d) {
            eprintln!("cedr: cannot save the {harness} reading ({e})");
        }
        let result = cedr_monitor::store::Store::open(&cedr_monitor::store::path())
            .and_then(|db| db.readings(d));
        if let Err(e) = result {
            eprintln!("cedr: cannot record monitor readings ({e})");
        }
        if let Err(e) = cedr_monitor::push::auto_start() {
            eprintln!("cedr: cannot start monitor push ({e})");
        }
    }
    let Some((program, args)) = command.split_first() else {
        println!("{}", readers::statusline_text(harness, doc.as_ref()));
        return ExitCode::SUCCESS;
    };
    let run = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                // A command that ignores its input closes the pipe early; that is not an error.
                let _ = stdin.write_all(&input);
            }
            child.wait_with_output()
        });
    match run {
        Ok(out) if out.status.success() && !out.stdout.is_empty() => {
            let _ = std::io::stdout().write_all(&out.stdout);
        }
        Ok(out) => {
            eprintln!(
                "cedr: status line command {program} exited with {} and printed {} bytes; showing Cedr's line",
                out.status,
                out.stdout.len()
            );
            println!("{}", readers::statusline_text(harness, doc.as_ref()));
        }
        Err(e) => {
            eprintln!("cedr: status line command {program} failed ({e})");
            println!("{}", readers::statusline_text(harness, doc.as_ref()));
        }
    }
    ExitCode::SUCCESS
}

/// Push, pull, then the machine snapshot. The snapshot is the app's view of this machine, not the
/// sync itself: its failure comes back as a warning and never fails the sync.
fn sync(config: Option<&Path>, push: bool, pull: bool, quiet: bool) -> Result<Option<String>> {
    let local = cedr_route::config::load_local(&cedr_route::config::machine_path(config)?)?;
    let settings = local.sync.ok_or_else(|| {
        Error::Config("routes.toml has no [sync] section naming the organization".into())
    })?;
    let key = cedr_route::sync::api_key()?;
    let say = |line: String| {
        if !quiet {
            println!("{line}");
        }
    };
    if push {
        let pushed = cedr_route::sync::push(&settings, &key, &history::default_path())?;
        say(format!(
            "pushed {} records to {} ({} skipped)",
            pushed.accepted, settings.org, pushed.skipped
        ));
    }
    if pull {
        match cedr_route::sync::pull(&settings, &key)? {
            Pulled::Routes {
                path,
                rules,
                updated_at,
                updated_by,
            } => say(format!(
                "pulled the shared routes of {} to {} (rules {rules}, updated {updated_at} by {updated_by})",
                settings.org,
                path.display()
            )),
            Pulled::None => say(format!("{} has no shared routes", settings.org)),
            Pulled::NotOnPlan => say(format!(
                "{}'s plan does not include saved routes (Pro and up)",
                settings.org
            )),
        }
    }
    if pull {
        let (switches, unread) =
            cedr_route::switches::load(Some(&settings), cedr_route::switches::Ask::Now)?;
        for product in cedr_route::switches::Product::ALL {
            if switches.org_off(product).is_some() {
                say(format!(
                    "{} is switched off for {}",
                    product.title(),
                    settings.org
                ));
            }
        }
        // The routes were pulled, so an unread switch is worth saying but not failing.
        if let Some(w) = unread.filter(|_| !quiet) {
            eprintln!("cedr: {w}");
        }
    }
    if !push {
        return Ok(None);
    }
    // The snapshot follows the pull, so it reports the routes this machine now uses.
    let org_routes = cedr_route::config::org_routes_path(&settings.org);
    if settings.routes == cedr_route::config::RoutesFrom::Org && !org_routes.exists() {
        say(format!(
            "no plan state sent: {} shares no routes for this machine to report on",
            settings.org
        ));
        return Ok(None);
    }
    let sent = open(config, None, None)
        .and_then(|session| cedr_route::sync::snapshot(&session, &settings))
        .and_then(|snapshot| {
            cedr_route::sync::send_machine(&settings, &key, &snapshot)?;
            Ok(snapshot)
        });
    match sent {
        Ok(snapshot) => {
            say(format!(
                "sent this machine's plan state to {} as {}",
                settings.org,
                snapshot["name"].as_str().unwrap_or_default()
            ));
            Ok(None)
        }
        Err(e) => Ok(Some(format!(
            "history synced, but the plan state was not sent: {e}"
        ))),
    }
}

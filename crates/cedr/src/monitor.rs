//! Monitor commands collect local counts before presenting or sending them.
use cedr_monitor::{self as monitor, Result, report::Options};
use cedr_route::config::Sync;
use clap::{Args, Subcommand};
use serde_json::Value;
use std::{
    io::{ErrorKind, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::Duration,
};
#[derive(Args)]
pub struct MonitorArgs {
    #[command(subcommand)]
    command: Option<MonitorCommand>,
    #[command(flatten)]
    report: ReportArgs,
}
#[derive(Args, Default)]
pub struct ReportArgs {
    /// Start of the report: 7d, 30d or a YYYY-MM-DD date; default 7d
    #[arg(long)]
    since: Option<String>,
    /// End of the report, exclusive: a YYYY-MM-DD date; default now
    #[arg(long)]
    until: Option<String>,
    /// One row per value of this; default model
    #[arg(long,value_parser=["harness","model","project","day","hour","session","effort"])]
    by: Option<String>,
    /// Only this agent (claude, codex, gemini, copilot, opencode, muse, antigravity, grok)
    #[arg(long)]
    harness: Option<String>,
    /// Only this project, as the report names it
    #[arg(long)]
    project: Option<String>,
    /// Count days and hours in UTC instead of local time
    #[arg(long)]
    utc: bool,
    /// json prints the report for scripts and agents
    #[arg(long,default_value="text",value_parser=["text","json"])]
    format: String,
}
#[derive(Subcommand)]
enum MonitorCommand {
    /// Collect and report usage, API-equivalent cost and what each agent's logs could not measure (the default)
    Report(ReportArgs),
    /// The costliest sessions
    Sessions {
        /// Start: 7d, 30d or a YYYY-MM-DD date
        #[arg(long, default_value = "7d")]
        since: String,
        /// How many sessions to list
        #[arg(long, default_value_t = 15)]
        limit: usize,
        /// json prints them for scripts and agents
        #[arg(long,default_value="text",value_parser=["text","json"])]
        format: String,
    },
    /// Each plan window's use, burn rate, reset, projection and outlook
    Limits {
        /// Refresh until stopped with Ctrl-C; json prints one line per refresh
        #[arg(long)]
        watch: bool,
        /// Seconds between refreshes
        #[arg(long, value_name = "SECONDS", default_value_t = 60, requires = "watch",
              value_parser = clap::value_parser!(u64).range(10..=3600))]
        interval: u64,
        /// Send a desktop notification when a window reaches 90% and its limit (Linux and macOS)
        #[arg(long, requires = "watch")]
        notify: bool,
        /// Show the readings already on this machine: no log collection, and no agent is asked
        #[arg(long, conflicts_with = "watch")]
        cached: bool,
        /// Print one line with each plan's fullest window, for a prompt or a status bar
        #[arg(long, conflicts_with_all = ["watch", "format"])]
        compact: bool,
        /// json prints them for scripts and agents
        #[arg(long,default_value="text",value_parser=["text","json"])]
        format: String,
    },
    /// What Monitor found for each agent on this machine, and why one has no data
    Sources {
        /// json prints them for scripts and agents
        #[arg(long,default_value="text",value_parser=["text","json"])]
        format: String,
    },
    /// Send hourly counts and plan readings to your cedr.dev organization
    Push {
        /// Organization ID; overrides monitor.toml and [sync] org, and reads no routes config
        #[arg(long)]
        org: Option<String>,
        /// routes.toml whose [sync] settings to use instead of the usual search
        #[arg(long)]
        config: Option<PathBuf>,
        /// Print nothing on success (for timers and background runs)
        #[arg(long)]
        quiet: bool,
        /// Send everything in the local store, not just what changed since the last push
        #[arg(long)]
        full: bool,
        /// Where this org's usage starts: all (the default), now (only new usage), YYYY-MM-DD or an RFC 3339 time.
        /// Saved, so scheduled, automatic and --full pushes keep to it until changed
        #[arg(long)]
        start: Option<String>,
        /// Print what a push would send and change nothing: no request, and no push time or start saved
        #[arg(long)]
        dry_run: bool,
        /// json prints the dry run or the reply for scripts and agents
        #[arg(long,default_value="text",value_parser=["text","json"])]
        format: String,
    },
    /// Install or remove a per-user timer that pushes on a schedule
    Schedule {
        /// Minutes between pushes
        #[arg(long, default_value_t = 60)]
        every: u32,
        /// Remove the timer instead of installing it
        #[arg(long)]
        remove: bool,
    },
    /// Delete the local usage store; logs remain available for recollection
    Reset,
}
impl MonitorArgs {
    /// Run by a prompt or a status bar on every render, like `route statusline`: no usage event and
    /// no update check.
    pub(crate) fn prompt(&self) -> bool {
        matches!(
            self.command,
            Some(MonitorCommand::Limits { cached: true, .. })
        )
    }
}
pub fn run(a: MonitorArgs) -> std::result::Result<ExitCode, String> {
    execute(a)
        .map(|()| ExitCode::SUCCESS)
        .map_err(|e| format!("monitor: {e}"))
}
fn execute(a: MonitorArgs) -> Result<()> {
    match a.command {
        Some(MonitorCommand::Reset) => {
            let path = monitor::store::path();
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            println!("Monitor store removed");
        }
        Some(MonitorCommand::Schedule { every, remove }) => schedule(every, remove, false)?,
        Some(MonitorCommand::Limits {
            watch: true,
            interval,
            notify,
            format,
            ..
        }) => watch_limits(interval, notify, format == "json")?,
        Some(MonitorCommand::Limits {
            cached: true,
            compact,
            format,
            ..
        }) => {
            let (rows, warnings) = cached_limits()?;
            // A prompt has no room for them, and `cedr monitor limits` repeats them.
            for w in warnings.iter().filter(|_| !compact) {
                eprintln!("cedr: {w}");
            }
            print_limits(&rows, compact, &format);
        }
        command => {
            // A push settles its lock, organization and key before collecting, so a machine with nowhere to send
            // counts says so at once instead of after reading every log.
            let mut push_target = None;
            let mut _push_lock = None;
            if let Some(MonitorCommand::Push {
                org,
                config,
                quiet,
                dry_run,
                ..
            }) = &command
            {
                // A dry run changes nothing, so it needs neither the lock nor a key; it says what is missing instead.
                if *dry_run {
                    push_target = Some((
                        dry_run_target(org.as_deref(), config.as_deref())?,
                        String::new(),
                    ));
                } else {
                    let Some(lock) = cedr_route::sync::monitor_lock()? else {
                        if *quiet {
                            return Ok(());
                        }
                        return Err("another monitor push is running".into());
                    };
                    _push_lock = Some(lock);
                    let c = monitor::config::Config::load()?;
                    push_target = Some((
                        monitor::push::settings(org.as_deref(), config.as_deref(), &c)?,
                        cedr_route::sync::api_key()?,
                    ));
                }
            }
            let db = monitor::collect()?;
            if let Ok(sources) = db.source_values() {
                let found = sources.iter().filter(|s| s["state"] == "ok").count();
                crate::telemetry::count("monitor_agents", found);
            }
            match command {
                None | Some(MonitorCommand::Report(_)) => {
                    let r = match command {
                        Some(MonitorCommand::Report(r)) => r,
                        _ => a.report,
                    };
                    let v = monitor::report::report(
                        &db,
                        Options {
                            since: r.since.as_deref(),
                            until: r.until.as_deref(),
                            by: r.by.as_deref(),
                            harness: r.harness.as_deref(),
                            project: r.project.as_deref(),
                            utc: r.utc,
                        },
                    )?;
                    print_report(&v, &r.format);
                }
                Some(MonitorCommand::Sources { format }) => {
                    print_rows(&serde_json::json!(db.source_values()?), &format)
                }
                Some(MonitorCommand::Sessions {
                    since,
                    limit,
                    format,
                }) => print_rows(&monitor::report::sessions(&db, &since, limit)?, &format),
                Some(MonitorCommand::Limits {
                    compact, format, ..
                }) => {
                    for e in monitor::limits::refresh(&db) {
                        eprintln!("cedr: {e}");
                    }
                    print_limits(&monitor::limits::report(&db)?, compact, &format);
                }
                Some(MonitorCommand::Push {
                    org,
                    config,
                    quiet,
                    full,
                    start,
                    dry_run,
                    format,
                }) => {
                    let start = start
                        .as_deref()
                        .map(monitor::push::parse_start)
                        .transpose()?;
                    let (sync, key) = push_target.take().expect("resolved before collecting");
                    if dry_run {
                        let v = dry_run_value(&db, &sync, full, start)?;
                        if format == "json" {
                            println!("{}", serde_json::to_string_pretty(&v)?);
                        } else {
                            print!("{}", dry_run_text(&v));
                        }
                        return Ok(());
                    }
                    let machine_config = if org.is_some() && config.is_none() {
                        None
                    } else {
                        config
                            .clone()
                            .or_else(|| cedr_route::config::machine_path(None).ok())
                    };
                    let v = monitor::push::send(
                        &db,
                        &sync,
                        &key,
                        full,
                        start,
                        machine_config.as_deref(),
                    )?;
                    if quiet {
                        // Timers and background runs read the exit code only.
                    } else if format == "json" {
                        println!("{}", serde_json::to_string_pretty(&v)?);
                    } else {
                        println!("accepted {} rows, skipped {}", v["accepted"], v["skipped"]);
                        if v["defaulted"] == true {
                            println!(
                                "sent all local usage history (no --start chosen); it cannot be taken back, but `--start now` stops sending older usage"
                            );
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    Ok(())
}
fn print_limits(rows: &Value, compact: bool, format: &str) {
    if compact {
        let now = chrono::Utc::now().timestamp();
        println!("{}", monitor::limits::compact(rows, now));
    } else {
        print_rows(rows, format);
    }
}

/// `monitor limits --cached`, which a prompt may run on every render: a store busy with a collection
/// is read as it is instead of waited for.
fn cached_limits() -> Result<(Value, Vec<String>)> {
    use monitor::store::{Store, path};
    let wait = Duration::from_millis(100);
    let refreshed = Store::open_within(&path(), wait).map(|db| {
        let (_, warnings) = monitor::limits::refresh_cached(&db);
        (db, warnings)
    });
    let (db, warnings) = match refreshed {
        Ok(read) => read,
        Err(e) => {
            let db = Store::open_read_only(&path())?.ok_or(e)?;
            db.db.busy_timeout(wait)?;
            (db, Vec::new())
        }
    };
    Ok((monitor::limits::report(&db)?, warnings))
}

fn read_limits() -> Result<(Value, Vec<String>)> {
    let db = monitor::collect()?;
    let warnings = monitor::limits::refresh(&db);
    Ok((monitor::limits::report(&db)?, warnings))
}

/// `monitor limits --watch` (docs/monitor.md, Commands). Only the first read can fail the command: a
/// busy store or an agent that is updating should not end a view left open for hours.
fn watch_limits(interval: u64, notify: bool, json: bool) -> Result<()> {
    if notify {
        notifier()?;
    }
    let mut alerts = monitor::limits::Alerts::default();
    let redraw = !json && std::io::stdout().is_terminal();
    let mut last = None;
    loop {
        let (rows, mut warnings) = match (read_limits(), &last) {
            (Ok(read), _) => read,
            (Err(e), None) => return Err(e),
            (Err(e), Some(rows)) => (
                Value::clone(rows),
                vec![format!("not refreshed, showing the previous readings: {e}")],
            ),
        };
        if notify {
            for alert in alerts.due(&rows, chrono::Utc::now().timestamp()) {
                if let Err(e) = send_notification(&alert) {
                    warnings.push(format!("notification not sent: {e}"));
                }
            }
        }
        if redraw {
            // Home, then clear to the end, so the view stays in place.
            print!("\x1b[H\x1b[2J");
        }
        if json {
            println!("{rows}");
        } else {
            println!(
                "Plan limits at {}, every {interval}s (Ctrl-C stops)",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
            );
            print_rows(&rows, "text");
            if rows.as_array().is_none_or(Vec::is_empty) {
                println!("No plan readings yet; cedr doctor --product route,monitor says why");
            }
        }
        std::io::stdout().flush()?;
        for w in warnings {
            eprintln!("cedr: {w}");
        }
        last = Some(rows);
        std::thread::sleep(Duration::from_secs(interval));
    }
}

/// The program that shows a desktop notification here.
fn notifier() -> Result<&'static str> {
    let program = match std::env::consts::OS {
        "linux" => "notify-send",
        "macos" => "osascript",
        os => return Err(format!("--notify is not supported on {os}").into()),
    };
    if !cedr_route::machine::installed(program) {
        return Err(format!("--notify needs {program} on PATH").into());
    }
    Ok(program)
}

fn send_notification(alert: &monitor::limits::Alert) -> Result<()> {
    let program = notifier()?;
    let mut cmd = Command::new(program);
    if program == "osascript" {
        // The text goes in as arguments, never as script.
        for line in [
            "on run argv",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "end run",
        ] {
            cmd.args(["-e", line]);
        }
    } else {
        cmd.args(["--app-name=cedr", "--"]);
    }
    cmd.args([&alert.title, &alert.body]);
    if !cedr_compare::exec::run_cleanup(cmd, Duration::from_secs(10))?.succeeded() {
        return Err(format!("{program} failed").into());
    }
    Ok(())
}

/// Where `monitor push` would send, refusing a destination it could not send to. Shared with the MCP tool.
pub(crate) fn dry_run_target(org: Option<&str>, config: Option<&Path>) -> Result<Sync> {
    let c = monitor::config::Config::load()?;
    let sync = monitor::push::settings(org, config, &c)?;
    cedr_route::sync::validate_url(sync.url())?;
    Ok(sync)
}

/// `monitor push --dry-run` as JSON (docs/monitor.md, Push), plus what a real push would still need. Changes nothing
/// beyond collecting logs into the local store. Shared with the MCP tool.
pub(crate) fn dry_run_value(
    db: &monitor::store::Store,
    sync: &Sync,
    full: bool,
    start: Option<i64>,
) -> Result<Value> {
    let state = cedr_route::config::xdg_dir("XDG_STATE_HOME", ".local/state")
        .join("cedr/monitor-push.json");
    let mut v = monitor::push::dry_run(db, sync, full, start, &state)?;
    let missing: Vec<String> = cedr_route::sync::api_key()
        .err()
        .map(|e| e.to_string())
        .into_iter()
        .collect();
    v["missing"] = serde_json::json!(missing);
    Ok(v)
}

/// The dry run for people (docs/monitor.md, Push). Project labels come from local logs, so they are cleaned before
/// they reach the terminal.
fn dry_run_text(v: &Value) -> String {
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>();
    let text = |key: &str| v[key].as_str().map_or("none".into(), clean);
    let mut out = format!(
        "monitor push dry run: nothing sent, nothing saved\n  to        {} (organization {})\n",
        text("url"),
        text("org")
    );
    out.push_str(&format!(
        "  upload    {}\n",
        match (v["initial"] == true, v["full"] == true) {
            (true, _) =>
                "initial: no push to this organization has been accepted from this machine",
            (false, true) => "full: everything from the start, again",
            (false, false) => "since the last accepted push, with a 2-hour overlap",
        }
    ));
    let start = &v["start"];
    let from = match start["source"].as_str() {
        Some("flag") => "--start",
        Some("saved") => "saved by an earlier push",
        _ => "the default, since no start was chosen",
    };
    out.push_str(&format!(
        "  start     {} ({from})\n",
        start["at"]
            .as_str()
            .map_or("everything in the store".into(), |at| format!("from {at}"))
    ));
    match (v["first_hour"].as_str(), v["last_hour"].as_str()) {
        (Some(first), Some(last)) => {
            out.push_str(&format!("  hours     {first} to {last} (UTC)\n"))
        }
        _ => out.push_str("  hours     none\n"),
    }
    let by_harness = v["harnesses"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(h, n)| format!("{} {n}", clean(h)))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    out.push_str(&format!(
        "  rows      {}{}\n",
        v["rows"],
        if by_harness.is_empty() {
            String::new()
        } else {
            format!(": {by_harness}")
        }
    ));
    let projects = v["projects"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(clean)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "none".into());
    out.push_str(&format!("  projects  {projects}\n"));
    out.push_str(&format!("  readings  {} plan readings\n", v["readings"]));
    for missing in v["missing"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "  missing   {}\n",
            clean(missing.as_str().unwrap_or_default())
        ));
    }
    out
}
fn display(v: &Value) -> String {
    match v {
        Value::Null => "unknown".into(),
        Value::String(s) => chrono::DateTime::parse_from_rfc3339(s)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M %:z")
                    .to_string()
            })
            .unwrap_or_else(|_| s.clone()),
        Value::Number(n) if n.as_u64().is_some() => {
            let raw = n.to_string();
            let parts = raw
                .as_bytes()
                .rchunks(3)
                .map(|b| std::str::from_utf8(b).expect("number"))
                .collect::<Vec<_>>();
            parts.into_iter().rev().collect::<Vec<_>>().join(",")
        }
        _ => v.to_string(),
    }
}
fn print_report(v: &Value, format: &str) {
    if format == "json" {
        println!("{}", serde_json::to_string_pretty(v).expect("JSON"));
        return;
    }
    println!("API-equivalent cost estimates; active time is estimated");
    println!(
        "{:<32} {:>10} {:>10} {:>12} {:>12}",
        "Group", "Responses", "Sessions", "Tokens", "Cost"
    );
    for g in std::iter::once(&v["totals"]).chain(v["groups"].as_array().into_iter().flatten()) {
        let tokens = [
            "input",
            "cacheRead",
            "cacheWrite5m",
            "cacheWrite1h",
            "output",
        ]
        .iter()
        .filter_map(|k| g[k].as_i64())
        .sum::<i64>();
        println!(
            "{:<32} {:>10} {:>10} {:>12} {:>12}",
            display(&g["key"]),
            display(&g["responses"]),
            display(&g["sessions"]),
            display(&serde_json::json!(tokens)),
            format!("${:.2}", g["costUsd"].as_f64().unwrap_or(0.0))
        );
    }
    for g in v["groups"].as_array().into_iter().flatten() {
        println!("{}:", display(&g["key"]));
        for keys in [
            [
                "input",
                "cacheWrite5m",
                "cacheWrite1h",
                "cacheRead",
                "output",
                "reasoning",
            ]
            .as_slice(),
            [
                "cacheHitRate",
                "netCacheSavingUsd",
                "toolCalls",
                "toolErrors",
                "apiErrors",
                "compactions",
                "activeMs",
                "meanWallMs",
            ]
            .as_slice(),
        ] {
            println!(
                "  {}",
                keys.iter()
                    .map(|k| format!(
                        "{k}={}",
                        if *k == "netCacheSavingUsd" {
                            g[k].as_f64()
                                .map(|n| format!("${n:.2}"))
                                .unwrap_or_else(|| "unknown".into())
                        } else {
                            display(&g[k])
                        }
                    ))
                    .collect::<Vec<_>>()
                    .join("  ")
            );
        }
    }
    let t = &v["totals"];
    if let Some(responses) = t["responses"].as_f64().filter(|n| *n > 0.0) {
        let errors = t["apiErrors"].as_f64().unwrap_or(0.0);
        println!(
            "{:<24} {:.2}% (event heuristic)",
            "Error-free share",
            (100.0 * (1.0 - errors / responses)).max(0.0)
        );
    }

    for k in [
        "input",
        "cacheWrite5m",
        "cacheWrite1h",
        "cacheRead",
        "output",
        "reasoning",
        "cacheHitRate",
        "netCacheSavingUsd",
        "toolCalls",
        "toolErrors",
        "apiErrors",
        "compactions",
        "activeMs",
        "meanWallMs",
    ] {
        let value = if k == "netCacheSavingUsd" {
            t[k].as_f64()
                .map(|n| format!("${n:.2}"))
                .unwrap_or_else(|| "unknown".into())
        } else {
            display(&t[k])
        };
        println!("{k:<24} {value}");
    }
    for (harness, c) in v["coverage"].as_object().into_iter().flatten() {
        if c["complete"] != false {
            continue;
        }
        let mut line = format!("Coverage {harness}: {} sessions with usage", c["sessions"]);
        if let Some(n) = c["unfinished"].as_i64().filter(|n| *n > 0) {
            line.push_str(&format!(", {n} without final usage"));
        }
        if let Some(n) = c["malformed"].as_i64().filter(|n| *n > 0) {
            line.push_str(&format!(", {n} malformed records skipped"));
        }
        if let Some(reason) = c["reason"].as_str() {
            line.push_str(&format!("; not read: {reason}"));
        }
        println!("{line}");
    }
    if v["unpriced"].as_array().is_some_and(|a| !a.is_empty()) {
        println!("Unpriced: {}", v["unpriced"]);
    }
    if let Some(m) = v["familyPriced"].as_object().filter(|m| !m.is_empty()) {
        let pairs: Vec<String> = m
            .iter()
            .map(|(model, row)| format!("{model} as {}", row.as_str().unwrap_or("")))
            .collect();
        println!("Priced by family (estimate): {}", pairs.join(", "));
    }
}
fn money(v: &Value) -> String {
    v.as_f64()
        .map(|n| format!("${n:.2}"))
        .unwrap_or_else(|| "unknown".into())
}
fn print_rows(v: &Value, format: &str) {
    if format == "json" {
        println!("{}", serde_json::to_string_pretty(v).expect("JSON"));
        return;
    }
    let rows = v.as_array().map(Vec::as_slice).unwrap_or_default();
    if rows.first().is_some_and(|r| r.get("files").is_some()) {
        println!(
            "{:<14} {:<13} {:>7} {:>12} {:>10}",
            "Harness", "State", "Files", "Responses", "Malformed"
        );
        for r in rows {
            println!(
                "{:<14} {:<13} {:>7} {:>12} {:>10}",
                display(&r["harness"]),
                display(&r["state"]),
                display(&r["files"]),
                display(&r["responses"]),
                display(&r["malformed"])
            );
            if !r["first"].is_null() {
                println!("  {} to {}", display(&r["first"]), display(&r["last"]));
            }
            if !r["message"].is_null() {
                println!("  {}", display(&r["message"]));
            }
        }
    } else if rows.first().is_some_and(|r| r.get("percent").is_some()) {
        println!(
            "{:<12} {:<26} {:>8} {:>12} {:<12}",
            "Harness", "Window", "Used %", "Projected %", "Outlook"
        );
        for r in rows {
            let percent = |k: &str| {
                r[k].as_f64()
                    .map(|n| format!("{n:.2}"))
                    .unwrap_or_else(|| "unknown".into())
            };
            println!(
                "{:<12} {:<26} {:>8} {:>12} {:<12}",
                display(&r["harness"]),
                display(&r["window"]),
                percent("percent"),
                percent("projectedPercent"),
                match (r["state"].as_str(), r["outlook"].as_str()) {
                    (Some("reset"), _) => "reset, awaiting a reading".into(),
                    (Some("stale"), Some("at limit")) => "at limit (stale)".into(),
                    (Some("stale"), _) => "stale".into(),
                    _ => display(&r["outlook"]),
                }
            );
            println!(
                "  read={} reset={} elapsed={} burn={} runout={}",
                r["ageSeconds"].as_i64().map_or("unknown".into(), |s| {
                    format!("{} ago", monitor::limits::duration(s))
                }),
                display(&r["resetsAt"]),
                r["elapsedShare"]
                    .as_f64()
                    .map(|share| format!("{:.0}%", share * 100.0))
                    .unwrap_or_else(|| "unknown".into()),
                r["burnPerHour"]
                    .as_f64()
                    .map(|n| format!("{n:.1}%/h"))
                    .unwrap_or_else(|| "unknown".into()),
                display(&r["runsOutAt"])
            );
        }
    } else {
        println!(
            "{:<14} {:<24} {:>10} {:>14} {:>12}",
            "Harness", "Project", "Responses", "Tokens", "Cost"
        );
        for r in rows {
            println!(
                "{:<14} {:<24} {:>10} {:>14} {:>12}",
                display(&r["harness"]),
                display(&r["project"]),
                display(&r["responses"]),
                display(&r["tokens"]),
                money(&r["costUsd"])
            );
            println!(
                "  {} {} to {} models={}",
                display(&r["session"]),
                display(&r["first"]),
                display(&r["last"]),
                display(&r["models"])
            );
        }
    }
}
fn checked(c: &mut Command) -> Result<()> {
    let status = c.status()?;
    if !status.success() {
        return Err(format!("scheduler command failed ({status})").into());
    }
    Ok(())
}
fn schedule_home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| "home directory unavailable".into())
}

/// An existing generated file is enough to keep a user's configuration. Windows also stores
/// the installed task independently of the XML used to register it.
pub fn schedule_exists() -> Result<bool> {
    let files = monitor::schedule::files(std::env::consts::OS, "cedr", 60)?;
    let home = schedule_home()?;
    for file in files {
        let path = home.join(file.relative);
        match std::fs::symlink_metadata(&path) {
            Ok(_) => return Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", path.display()).into()),
        }
    }
    if cfg!(windows) {
        let mut cmd = Command::new("schtasks");
        cmd.args(["/Query", "/TN", "cedr monitor"]);
        return Ok(cedr_compare::exec::run_cleanup(cmd, Duration::from_secs(10))?.succeeded());
    }
    Ok(false)
}

pub fn schedule_new() -> Result<()> {
    schedule(60, false, true)
}

fn write_schedule_file(path: &Path, contents: &str, only_new: bool) -> Result<()> {
    let parent = path.parent().ok_or("missing schedule directory")?;
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(parent)?;
        if only_new {
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            file.write_all(contents.as_bytes())?;
            file.persist_noclobber(path)?;
        } else {
            std::fs::write(path, contents)?;
        }
        Ok(())
    };
    write().map_err(|e| format!("{}: {e}", path.display()).into())
}

fn schedule(every: u32, remove: bool, only_new: bool) -> Result<()> {
    let os = std::env::consts::OS;
    let exe = std::env::current_exe()?;
    let files = monitor::schedule::files(os, &exe.to_string_lossy(), every)?;
    let home = schedule_home()?;
    if remove {
        match os {
            "linux" => checked(Command::new("systemctl").args([
                "--user",
                "disable",
                "--now",
                "cedr-monitor.timer",
            ]))?,
            "macos" => checked(
                Command::new("launchctl")
                    .arg("unload")
                    .arg(home.join(&files[0].relative)),
            )?,
            "windows" => {
                checked(Command::new("schtasks").args(["/Delete", "/TN", "cedr monitor", "/F"]))?
            }
            _ => {}
        }
        for f in files {
            let path = home.join(f.relative);
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            println!("removed {}", path.display());
        }
        return Ok(());
    }

    let mut written = Vec::new();
    let install = (|| -> Result<()> {
        for f in &files {
            let path = home.join(&f.relative);
            write_schedule_file(&path, &f.contents, only_new)?;
            if !only_new {
                println!("wrote {}", path.display());
            }
            written.push(path);
        }
        start_schedule(os, &written[0], only_new)
    })();
    // A failed first-time install should be retryable without mistaking these files for a timer.
    if only_new && install.is_err() {
        for path in written {
            if let Err(e) = std::fs::remove_file(&path) {
                eprintln!("cedr: could not clean up {}: {e}", path.display());
            }
        }
    }
    install
}

fn start_schedule(os: &str, first_file: &Path, only_new: bool) -> Result<()> {
    let run = |cmd: &mut Command| {
        if only_new {
            cmd.stdin(Stdio::null()).stdout(Stdio::null());
        }
        checked(cmd)
    };
    let check = match os {
        "linux" => {
            run(Command::new("systemctl").args(["--user", "daemon-reload"]))?;
            run(Command::new("systemctl").args([
                "--user",
                "enable",
                "--now",
                "cedr-monitor.timer",
            ]))?;
            "systemctl --user status cedr-monitor.timer"
        }
        "macos" => {
            run(Command::new("launchctl").arg("load").arg(first_file))?;
            "launchctl list dev.cedr.monitor"
        }
        "windows" => {
            let mut cmd = Command::new("schtasks");
            cmd.args(["/Create", "/TN", "cedr monitor", "/XML"])
                .arg(first_file);
            if !only_new {
                cmd.arg("/F");
            }
            run(&mut cmd)?;
            // Task Scheduler keeps its own copy; the XML was only the way in.
            if let Err(e) = std::fs::remove_file(first_file) {
                eprintln!(
                    "cedr: warning: could not remove {}: {e}",
                    first_file.display()
                );
            }
            "schtasks /Query /TN \"cedr monitor\""
        }
        _ => unreachable!("schedule files require a supported platform"),
    };
    if !only_new {
        println!("Check: {check}");
    }
    Ok(())
}

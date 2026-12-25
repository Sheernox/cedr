//! `cedr council ...`: plan a multi-vendor review and merge the members' reports into one gate
//! (docs/council.md). Exit codes: plan 0 quorum reachable, 3 below it, 1 no member; merge 0 pass,
//! 1 block, 3 incomplete; 2 usage, config or I/O failure.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cedr_route::council::{self, Gate, Merged, Next, Report};
use cedr_route::readings::{MAX_BYTES, read_limited};
use cedr_route::session::Session;
use cedr_route::{Error, Result};
use clap::Subcommand;
use serde_json::Value;

use crate::route::{self, PickFormat, SizeArg, SourceArgs, cwd, open, print_pick, record};

mod runner;

const PROCEDURE: &str = include_str!("council-skill.md");

pub(crate) fn procedure(security: bool) -> String {
    let mut text = PROCEDURE.to_owned();
    if security {
        text.push_str("\n## Security review\n\nCheck authentication and authorization, injection, secrets and credentials, cryptography, server-side request forgery, deserialization, path handling, dependency and supply-chain changes, and data exposure in logs and errors. Every finding needs an exploit scenario a reader could follow: the preconditions, the steps an attacker takes and the impact. Append its CWE when one fits (` - CWE-<n>`). Find and explain weaknesses in the change; do not write working exploits.\n");
    }
    text
}

#[derive(Subcommand)]
pub enum CouncilCommand {
    /// Print the Council procedure as Markdown
    Skill {
        /// Add a security review checklist
        #[arg(long, value_parser = ["security"])]
        focus: Option<String>,
    },
    /// Name the members to start for a council route
    Plan {
        route: String,
        #[arg(long, value_enum, default_value_t = SizeArg::Medium)]
        size: SizeArg,
        /// Harness to skip; repeatable
        #[arg(long)]
        avoid: Vec<String>,
        /// Plan exactly these members, without spare replacements; repeatable
        #[arg(long)]
        member: Vec<String>,
        #[arg(long, value_enum, default_value_t = PickFormat::Text)]
        format: PickFormat,
        #[command(flatten)]
        sources: SourceArgs,
    },
    /// Start read-only reviewers and merge their reports
    Run(runner::Args),
    /// Recorded council outcomes per route
    Stats {
        /// Only this council route
        #[arg(long)]
        route: Option<String>,
        /// Count merges on or after this day (YYYY-MM-DD, UTC)
        #[arg(long, value_name = "YYYY-MM-DD")]
        since: Option<String>,
        #[arg(long, value_enum, default_value_t = route::ListFormat::Text)]
        format: route::ListFormat,
    },
    /// Merge the members' reports and decide the gate
    Merge {
        /// <path> (JSON) or <member>=<path> (text or JSON); `-` reads stdin
        #[arg(required = true)]
        reports: Vec<String>,
        /// Council route whose quorum and blocking severity apply
        #[arg(long)]
        route: Option<String>,
        /// The run id `council plan` printed, so the result joins that plan in history
        #[arg(long)]
        run: Option<String>,
        /// Route pick whose unjudged work gets a verdict from the final gate
        #[arg(long, value_name = "ID", conflicts_with = "no_record")]
        author_pick: Option<String>,
        /// Do not record the result in the local history (merges record by default)
        #[arg(long)]
        no_record: bool,
        /// Quorum to use instead of the route's (default 2)
        #[arg(long)]
        quorum: Option<usize>,
        /// Least severe finding that blocks, instead of the route's (default P1)
        #[arg(long, value_parser = ["P0", "P1", "P2", "P3"])]
        block: Option<String>,
        /// Revision rounds instead of the route's (default 1); the last review is rounds + 1
        #[arg(long)]
        rounds: Option<u32>,
        /// The review being merged: 1 for the first, 2 after one revision, at most rounds + 1
        #[arg(long)]
        round: Option<u32>,
        /// JSON output of the previous round
        #[arg(long)]
        previous: Option<PathBuf>,
        /// Text reports must end with the line "End of review." to count towards the quorum (also
        /// on when the route sets strict = true)
        #[arg(long)]
        strict: bool,
        #[arg(long, value_enum, default_value_t = MergeFormat::Text)]
        format: MergeFormat,
    },
}

/// Merge output: the gate summary, its JSON, only the author's revision brief, GitHub
/// annotations, SARIF 2.1.0, or a GitLab Code Quality report. The gate exit code never changes.
#[derive(Clone, Copy, clap::ValueEnum)]
pub enum MergeFormat {
    Text,
    Json,
    Brief,
    Github,
    Sarif,
    Gitlab,
}

/// One SARIF/GitLab/GitHub finding per merged group, at the group's file and lowest line.
/// P0 and P1 are errors, P2 a warning and P3 a note; the members are named in the message so
/// no reporter is lost when groups collapse several findings into one result.
fn council_findings(m: &Merged) -> Vec<cedr_core::report::OutputFinding> {
    use cedr_core::report::{GitlabSeverity, OutputFinding, OutputLevel};
    use cedr_route::council::Severity;
    m.groups
        .iter()
        .map(|g| {
            let (level, gitlab_severity) = match g.severity {
                Severity::P0 => (OutputLevel::Error, GitlabSeverity::Blocker),
                Severity::P1 => (OutputLevel::Error, GitlabSeverity::Critical),
                Severity::P2 => (OutputLevel::Warning, GitlabSeverity::Major),
                Severity::P3 => (OutputLevel::Note, GitlabSeverity::Minor),
            };
            let severity = format!("{:?}", g.severity);
            let message = if g.members.is_empty() {
                g.headline().to_string()
            } else {
                format!("{} (reported by {})", g.headline(), g.members.join(", "))
            };
            OutputFinding {
                tags: g
                    .findings
                    .iter()
                    .filter_map(|f| f.cwe.clone())
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect(),
                rule_description: format!("Council review finding ({severity})"),
                rule_id: severity,
                level,
                gitlab_severity,
                message,
                path: g.file.clone(),
                line: (g.line > 0).then_some(g.line),
            }
        })
        .collect()
}

/// One report argument: a JSON report, or text whose member the argument names. An argument that is
/// an existing file is a path even if it contains `=`.
fn read_report(arg: &str) -> Result<Report> {
    let (member, path) = if arg == "-" || Path::new(arg).exists() {
        (None, PathBuf::from(arg))
    } else {
        match arg.split_once('=') {
            Some((m, p)) if !m.is_empty() => (Some(m), PathBuf::from(p)),
            _ => (None, PathBuf::from(arg)),
        }
    };
    let io = |source| Error::Io {
        path: path.clone(),
        source,
    };
    let bytes = if path == Path::new("-") {
        read_limited(std::io::stdin().lock(), MAX_BYTES).map_err(io)?
    } else {
        read_limited(std::fs::File::open(&path).map_err(io)?, MAX_BYTES).map_err(io)?
    };
    if bytes.len() > MAX_BYTES {
        return Err(Error::Usage(format!(
            "{}: report exceeds {MAX_BYTES} bytes",
            path.display()
        )));
    }
    // Anything shaped like JSON must parse as a report: a truncated JSON review read as text would
    // lose its findings and could pass the gate.
    let looks_json = bytes
        .iter()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|b| matches!(b, b'{' | b'['));
    if looks_json {
        let doc: Value = serde_json::from_slice(&bytes).map_err(|e| Error::Parse {
            path: path.clone(),
            message: format!("not a valid JSON report ({e})"),
        })?;
        return Report::from_json(doc, member);
    }
    let member = member.ok_or_else(|| {
        Error::Usage(format!(
            "{}: a text report needs <member>=<path>",
            path.display()
        ))
    })?;
    let text = String::from_utf8(bytes)
        .map_err(|_| Error::Usage(format!("{}: report is not UTF-8 text", path.display())))?;
    Report::from_text(&text, member).map_err(|e| Error::Parse {
        path: path.clone(),
        message: e.to_string(),
    })
}

fn read_previous(path: &Path) -> Result<Value> {
    let file = std::fs::File::open(path).map_err(|source| Error::Io {
        path: path.into(),
        source,
    })?;
    serde_json::from_reader(std::io::BufReader::new(file)).map_err(|e| Error::Parse {
        path: path.into(),
        message: format!("invalid previous merge: {e}"),
    })
}

pub fn print_merged(m: &Merged, format: MergeFormat) {
    match format {
        MergeFormat::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(m).expect("merge serializes")
            );
            return;
        }
        MergeFormat::Github => {
            // The annotation title names the severity and the reporting members.
            let mut findings = council_findings(m);
            for (f, g) in findings.iter_mut().zip(&m.groups) {
                if !g.members.is_empty() {
                    f.rule_id = format!("{} ({})", f.rule_id, g.members.join(", "));
                }
            }
            print!("{}", cedr_core::report::github(&findings));
            return;
        }
        MergeFormat::Sarif => {
            println!(
                "{}",
                cedr_core::report::sarif(&council_findings(m), env!("CARGO_PKG_VERSION"))
            );
            return;
        }
        MergeFormat::Gitlab => {
            println!("{}", cedr_core::report::gitlab(&council_findings(m)));
            return;
        }
        MergeFormat::Brief => {
            match &m.brief {
                Some(b) => print!("{b}"),
                None => eprintln!("cedr: no revision brief: the council's next step is done"),
            }
            return;
        }
        MergeFormat::Text => {}
    }
    println!(
        "council: {} ({} of quorum {} reviewed, {:?} and above block: {})",
        m.gate.as_str(),
        m.reviewers.len(),
        m.quorum,
        m.block,
        m.reviewers.join(", ")
    );
    if m.scores.values().any(Option::is_some) {
        let scores: Vec<String> = m
            .scores
            .iter()
            .map(|(member, score)| match score {
                Some(s) => format!("{member} {s}/10"),
                None => format!("{member} no score"),
            })
            .collect();
        println!("scores: {}", scores.join(", "));
    }
    for member in &m.incomplete_reports {
        println!(
            "incomplete report: {member} did not end with \"{}\", so it may be cut off and does not count; retrieve its report again",
            council::END_MARKER
        );
    }
    for (member, reason) in &m.declined {
        println!("declined: {member} ({reason})");
    }
    for g in &m.groups {
        println!(
            "{:?} {}:{} [{}] {}{}",
            g.severity,
            g.file,
            g.line,
            g.members.join(", "),
            g.headline(),
            g.findings
                .iter()
                .min_by_key(|f| f.severity)
                .and_then(|f| f.cwe.as_deref())
                .map(|s| format!(" {s}"))
                .unwrap_or_default()
        );
        if g.findings.len() > 1 {
            for f in &g.findings {
                println!("  {} {:?} :{} {}", f.member, f.severity, f.line, f.claim);
            }
        }
    }
    match m.next {
        Next::Revise => println!(
            "next: revise (revision {} of {}): give the author the revision brief (--format brief), then review again with --round {}",
            m.round,
            m.rounds
                .map(|n| n.to_string())
                .unwrap_or_else(|| "unlimited".into()),
            m.round.saturating_add(1)
        ),
        Next::Done if m.stalled => println!(
            "next: done (stalled: the same blocking findings returned, so this goes to a person)"
        ),
        Next::Done => println!("next: done"),
    }
}

pub fn gate_code(gate: Gate) -> ExitCode {
    match gate {
        Gate::Pass => ExitCode::SUCCESS,
        Gate::Block => ExitCode::from(1),
        Gate::Incomplete => ExitCode::from(3),
    }
}

pub fn run(command: CouncilCommand, config: &route::ConfigArg) -> Result<ExitCode> {
    let config = config.path();
    match command {
        CouncilCommand::Skill { focus } => {
            print!("{}", procedure(focus.is_some()));
            Ok(ExitCode::SUCCESS)
        }
        CouncilCommand::Run(args) => runner::run(args, config),
        CouncilCommand::Stats {
            route,
            since,
            format,
        } => {
            let rows = cedr_route::history::council_stats(
                &cedr_route::history::default_path(),
                route.as_deref(),
                since.as_deref(),
            )?;
            match format {
                route::ListFormat::Json => println!(
                    "{}",
                    serde_json::to_string_pretty(&rows).expect("rows serialize")
                ),
                route::ListFormat::Text => {
                    for r in rows {
                        println!(
                            "{} merges {} pass {} block {} incomplete {} revised_runs {} passed_after_revision_runs {} blocking_findings_per_merge {:.1}",
                            r.route.as_deref().unwrap_or("-"),
                            r.merges,
                            r.pass,
                            r.block,
                            r.incomplete,
                            r.revised,
                            r.passed_after_revision,
                            r.blocking_findings_per_merge
                        );
                        let n = &r.runs;
                        println!(
                            "  runs planned {} merged {} quorum {} passed {} blocked {} incomplete {} revising {} waiting {} unlinked_merges {}",
                            n.planned,
                            n.merged,
                            n.quorum,
                            n.passed,
                            n.blocked,
                            n.incomplete,
                            n.revising,
                            n.waiting,
                            r.unlinked_merges
                        );
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }

        CouncilCommand::Plan {
            route,
            size,
            avoid,
            member,
            format,
            sources,
        } => {
            let session = open(
                config,
                sources.readings.as_deref(),
                sources.models.as_deref(),
            )?;
            let plan =
                council::plan_members(&session.context(), &route, size.into(), &avoid, &member)?;
            record(&plan.pick, size.into(), &sources, config)?;
            // A member passed over in `avoid` rests as it does after a route pick (docs/route.md, Accounts).
            if !sources.no_record {
                crate::route::settle_accounts(&session, &plan.pick, &avoid, None)?;
            }
            if let PickFormat::Json = format {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&plan).expect("plan serializes")
                );
            } else {
                // The plan's own readiness decides the exit code below, not the pick's.
                let _ = print_pick(&plan.pick, format);
                if plan.pick.off.is_some() {
                    return Ok(ExitCode::from(1));
                }
                for warning in plan.pick.warnings.iter().skip(session.warnings.len()) {
                    println!("warning: {warning}");
                }
                println!(
                    "quorum {}: {} eligible, run {}",
                    plan.quorum,
                    plan.pick.delegates.len(),
                    plan.pick.run.as_deref().expect("plan run")
                );
                if plan.strict {
                    println!(
                        "strict: ask each member to end its reply with the line \"{}\"",
                        council::END_MARKER
                    );
                }
            }
            Ok(match (plan.pick.delegates.len(), plan.quorum_reachable) {
                (0, _) => ExitCode::from(1),
                (_, true) => ExitCode::SUCCESS,
                (_, false) => ExitCode::from(3),
            })
        }
        CouncilCommand::Merge {
            reports,
            route,
            run,
            author_pick,
            no_record,
            quorum,
            block,
            rounds,
            round,
            previous,
            strict,
            format,
        } => {
            let block = block.as_deref().and_then(council::Severity::parse);
            let settings = council::settings(
                quorum,
                block,
                rounds,
                round,
                strict,
                route.as_deref(),
                || Ok(Session::config_only(config, &cwd()?)?.config),
            )?;
            let reports = reports
                .iter()
                .map(|a| read_report(a))
                .collect::<Result<Vec<_>>>()?;
            let mut merged = council::merge(&reports, settings);
            council::apply_previous(
                &mut merged,
                previous.as_deref().map(read_previous).transpose()?,
            )?;
            let path = cedr_route::history::default_path();
            if no_record {
                cedr_route::history::merge_spares(&path, &mut merged, run.as_deref())?;
            } else {
                cedr_route::history::record_council_with_author(
                    &path,
                    &mut merged,
                    route.as_deref(),
                    run.as_deref(),
                    author_pick.as_deref(),
                    chrono::Utc::now(),
                )?;
                route::auto_sync(config);
            }
            print_merged(&merged, format);
            Ok(gate_code(merged.gate))
        }
    }
}

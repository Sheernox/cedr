//! Read-only diagnostics. No collectors, sync jobs or package servers are started.
use cedr_route::config::{self, Sync};
use cedr_route::machine::installed;
use clap::{Args as ClapArgs, ValueEnum};
use serde::Serialize;
use serde_json::{Value, json};
mod mcp;
pub use mcp::{MCP_AGENTS, McpAgent, McpRegistration, McpRepair, run_mcp};

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};
#[derive(ClapArgs)]
pub struct Args {
    /// Repository root
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Check only these products
    #[arg(long, value_enum, value_delimiter = ',')]
    product: Vec<Product>,
    /// Also check what the products' uploads need: API key, organization and last push
    #[arg(long, requires = "product")]
    push: bool,
    /// Text or JSON diagnostics
    #[arg(long,value_enum,default_value_t=crate::Format::Text)]
    format: crate::Format,
}
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, ValueEnum, serde::Deserialize, rmcp::schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
#[schemars(crate = "rmcp::schemars")]
pub enum Product {
    Route,
    Council,
    Guard,
    Sync,
    Monitor,
    Compare,
    Mcp,
}

/// Which checks to run: everything, or some products and what they depend on (docs/doctor.md,
/// One product).
#[derive(Clone, Default)]
pub struct Scope {
    pub products: Vec<Product>,
    pub push: bool,
}

/// Checks that matter only once a product sends to the hosted app.
const HOSTED: [&str; 4] = [
    "route.sync",
    "monitor.push",
    "monitor.schedule",
    "compare.push",
];

impl Scope {
    fn all(&self) -> bool {
        self.products.is_empty()
    }

    fn has(&self, products: &[Product]) -> bool {
        self.all() || products.iter().any(|p| self.products.contains(p))
    }

    fn account(&self) -> bool {
        self.all() || self.push
    }

    /// Whether a check of a section that ran belongs in the answer.
    fn keeps(&self, id: &str) -> bool {
        self.account() || !HOSTED.contains(&id)
    }
}

#[derive(Serialize)]
pub struct Check {
    id: String,
    area: String,
    state: String,
    message: String,
    fix: Option<String>,
}
fn add(out: &mut Vec<Check>, id: &str, state: &str, message: impl Into<String>, fix: &str) {
    out.push(Check {
        id: id.into(),
        area: match id.split('.').next().unwrap_or(id) {
            "key" | "org" => "account",
            s => s,
        }
        .into(),
        state: state.into(),
        message: message.into(),
        fix: if state == "ok" || fix.is_empty() {
            None
        } else {
            Some(fix.into())
        },
    });
}
fn grant_check(out: &mut Vec<Check>, loaded: &config::Loaded) {
    let cfg = &loaded.config;
    let mut facts = Vec::new();
    let mut warnings: Vec<_> = loaded
        .warnings
        .iter()
        .filter(|w| w.starts_with("ignored repository grant "))
        .cloned()
        .collect();
    for row in cfg
        .grant_rows()
        .into_iter()
        .filter(|r| !r.grants.is_empty())
    {
        let names = cedr_route::pick::grant_names(&row.grants);
        facts.push(format!("{} {names}", row.harness));
        let instance = cfg.harnesses[row.harness]
            .t3
            .as_deref()
            .unwrap_or(row.harness);
        match cedr_route::t3::read(&cedr_route::t3::caches(), instance) {
            Ok(Some(provider)) if instance == "claudeAgent" || provider.driver == "claudeAgent" => {
                let models = provider.offered();
                if !models.is_empty()
                    && !models
                        .iter()
                        .any(|m| cedr_route::pool::in_family(m, "mythos"))
                {
                    warnings.push(format!(
                        "{} declares {names}; cached models list no mythos family",
                        row.harness
                    ));
                }
            }
            Ok(Some(provider)) if instance == "codex" || provider.driver == "codex" => {
                let offered = provider.efforts(Some("cyberAccessProgram"));
                if !offered.is_empty() {
                    for grant in row.grants {
                        if let Some(program) = cfg.harnesses[row.harness]
                            .grant_options
                            .get(&grant)
                            .and_then(|opts| opts.get("cyberAccessProgram"))
                            && !offered
                                .iter()
                                .any(|(_, option)| option.values.contains(program))
                        {
                            warnings.push(format!("{} declares {grant}; no cached model offers its configured cyberAccessProgram", row.harness));
                        }
                    }
                }
            }
            Err(e) => warnings.push(e),
            _ => {}
        }
    }
    for (id, route) in cfg.routes.iter().filter(|(_, r)| r.enabled) {
        let mut needs = route
            .candidates
            .iter()
            .filter_map(|c| Some((c.target.split_once('/')?.0, c.requires.as_deref()?)))
            .peekable();
        if needs.peek().is_some() && needs.all(|(h, req)| cfg.missing_grant(h, req).is_some()) {
            warnings.push(format!("{id}: every candidate requiring a grant lacks one"));
        } else if route.candidates.iter().all(|c| c.requires.is_none())
            && let Some(req) = &route.requires
            && cfg
                .orchestrator
                .as_ref()
                .is_none_or(|o| cfg.missing_grant(&o.harness, req).is_some())
        {
            warnings.push(format!(
                "{id}: keeping work requires {}",
                cedr_route::pick::grant_names(req)
            ));
        }
    }
    if facts.is_empty() {
        facts.push("no grants declared".into());
    }
    let state = if warnings.is_empty() { "ok" } else { "warn" };
    facts.extend(warnings);
    add(
        out,
        "route.grants",
        state,
        facts.join("; "),
        "Review machine grants and the account's offered models",
    );
}

/// Doctor never fetches the price table: checks that price models (Compare's plan) use the table
/// already loaded, else the embedded one.
pub fn checks(root: &Path, scope: &Scope) -> Vec<Check> {
    cedr_monitor::pricing::without_loading(|| checks_offline(root, scope))
}

/// What is switched off, from what this machine already knows: doctor asks the app only what its
/// contract lists.
fn switches_check() -> Check {
    use cedr_route::switches::{Ask, Product};
    let mut out = Vec::new();
    match crate::switch::current(Ask::Never) {
        Ok(s) => {
            let off: Vec<_> = Product::ALL
                .into_iter()
                .filter_map(|p| s.reason(p))
                .collect();
            let message = if off.is_empty() {
                "every product is switched on".into()
            } else {
                off.join("; ")
            };
            add(&mut out, "cli.switches", "ok", message, "");
        }
        Err(e) => add(
            &mut out,
            "cli.switches",
            "fail",
            e,
            "Fix the file; until then picks, councils and runs refuse to start",
        ),
    }
    out.remove(0)
}

type Loaded = cedr_route::Result<config::Loaded>;
type MonitorConfig = cedr_monitor::Result<cedr_monitor::config::Config>;

fn checks_offline(root: &Path, scope: &Scope) -> Vec<Check> {
    let routes = cedr_route::session::Session::config_only(None, root);
    let monitor = cedr_monitor::config::Config::load();
    let account = Account::load(&monitor, scope);
    let mut out = vec![];
    if scope.account() {
        out.extend(account_checks(&account, scope));
    }
    if scope.all() {
        out.push(version_check(&account));
        out.push(switches_check());
    }
    if scope.has(&[Product::Route, Product::Council]) {
        out.extend(route_checks(&routes));
    }
    if scope.has(&[Product::Mcp]) {
        out.extend(mcp_checks(root));
    }
    if scope.has(&[Product::Monitor]) {
        out.extend(monitor_checks(&monitor, &account));
    }
    if scope.has(&[Product::Sync]) {
        out.extend(sync_checks(root, &account));
    }
    if scope.has(&[Product::Guard]) {
        out.extend(guard_checks(root));
    }
    if scope.has(&[Product::Compare]) {
        crate::compare::doctor_checks(root, |id, state, message, fix| {
            add(&mut out, id, state, message, fix)
        });
    }
    out.retain(|c| scope.keeps(&c.id));
    out.sort_by_key(|c| {
        ORDER
            .iter()
            .position(|id| *id == c.id || *id == c.area)
            .unwrap_or(ORDER.len())
    });
    out
}

/// The key, organization and account behind every upload. `me` is the only request, and only when
/// the account is in scope.
struct Account {
    org: Option<String>,
    key: cedr_route::Result<String>,
    no_key: bool,
    settings: Sync,
    me: Option<cedr_route::Result<Value>>,
}

impl Account {
    fn load(monitor: &MonitorConfig, scope: &Scope) -> Account {
        let machine = config::machine_path(None).and_then(|p| config::load_local(&p));
        let org = monitor
            .as_ref()
            .ok()
            .and_then(|c| c.org.clone())
            .or_else(|| {
                machine
                    .as_ref()
                    .ok()
                    .and_then(|c| c.sync.as_ref().map(|s| s.org.clone()))
            });
        let key_path = config::xdg_dir("XDG_CONFIG_HOME", ".config").join("cedr/api-key");
        let key = cedr_route::sync::api_key().and_then(|key| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if std::env::var("CEDR_API_KEY")
                    .ok()
                    .is_none_or(|s| s.trim().is_empty())
                    && std::fs::metadata(&key_path)
                        .is_ok_and(|m| m.permissions().mode() & 0o777 != 0o600)
                {
                    return Err(cedr_route::Error::Usage(
                        "API key file requires mode 600".into(),
                    ));
                }
            }
            if key.is_empty() {
                return Err(cedr_route::Error::Usage("API key is empty".into()));
            }
            Ok(key)
        });
        // No key at all is a failure only when something here needs the hosted app (an org for Monitor
        // pushes or Route sync); a key that exists but is broken always is.
        let no_key = std::env::var("CEDR_API_KEY")
            .ok()
            .is_none_or(|s| s.trim().is_empty())
            && std::fs::symlink_metadata(&key_path)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        let settings = Sync {
            org: org.clone().unwrap_or_default(),
            routes: Default::default(),
            url: monitor
                .as_ref()
                .ok()
                .and_then(|c| c.url.clone())
                .or_else(|| {
                    machine
                        .as_ref()
                        .ok()
                        .and_then(|c| c.sync.as_ref().and_then(|s| s.url.clone()))
                }),
            auto: false,
        };
        // Online diagnostics require a successful account check; offline tests omit a key or use a loopback API.
        let me = key
            .as_ref()
            .ok()
            .filter(|_| scope.account())
            .map(|k| cedr_route::sync::get_me(&settings, k));
        Account {
            org,
            key,
            no_key,
            settings,
            me,
        }
    }

    fn signed_in(&self) -> bool {
        matches!(self.me, Some(Ok(_)))
    }
}

fn version_check(account: &Account) -> Check {
    let mut out = vec![];
    add(
        &mut out,
        "cli.version",
        "skip",
        format!(
            "{}; release lookup unavailable offline",
            env!("CARGO_PKG_VERSION")
        ),
        "Compare cedr --version with the latest release",
    );
    if account.signed_in()
        && let Ok(release) = cedr_route::sync::doctor_release(&account.settings)
    {
        let tag = release["tag_name"].as_str().unwrap_or("");
        let parts = |s: &str| {
            s.trim_start_matches('v')
                .split('.')
                .map(str::parse::<u64>)
                .collect::<Result<Vec<_>, _>>()
                .ok()
        };
        if let (Some(latest), Some(current)) = (parts(tag), parts(env!("CARGO_PKG_VERSION"))) {
            let newer = latest > current;
            if let Some(check) = out.iter_mut().find(|c| c.id == "cli.version") {
                check.state = if newer { "warn" } else { "ok" }.into();
                check.message = format!(
                    "{}; latest {}",
                    env!("CARGO_PKG_VERSION"),
                    crate::common::clip(tag, 64)
                );
                check.fix = if newer {
                    Some("Run cedr update".into())
                } else {
                    None
                };
            }
        }
    }
    if let Some(error) = crate::update::last_error()
        && let Some(check) = out.iter_mut().find(|c| c.id == "cli.version")
    {
        check.state = "warn".into();
        check.message = format!(
            "{}; the last automatic update failed: {error}",
            check.message
        );
        check.fix = Some("Run cedr update".into());
    }
    out.remove(0)
}

fn account_checks(account: &Account, scope: &Scope) -> Vec<Check> {
    let Account {
        org,
        key,
        no_key,
        me,
        ..
    } = account;
    let no_key = *no_key;
    let optional = no_key && org.is_none() && !scope.push;
    let mut out = vec![];
    let (state, message) = match key {
        Ok(_) => ("ok", "API key configured".to_string()),
        Err(_) if no_key && scope.push => ("fail", "no API key, which a push needs".to_string()),
        Err(_) if optional => (
            "skip",
            "no API key; none needed without an org in monitor.toml or routes.toml [sync]"
                .to_string(),
        ),
        Err(_) if no_key => (
            "fail",
            "no API key, but an organization is configured for the hosted app".to_string(),
        ),
        Err(e) => ("fail", format!("API key unusable: {e}")),
    };
    add(
        &mut out,
        "key.present",
        state,
        message,
        if state == "skip" {
            ""
        } else {
            "Set CEDR_API_KEY or save ~/.config/cedr/api-key with mode 600"
        },
    );
    match me {
        Some(Ok(v)) => {
            let owner = v["user"]["name"]
                .as_str()
                .or(v["name"].as_str())
                .unwrap_or("account owner");
            add(
                &mut out,
                "key.valid",
                "ok",
                format!("key belongs to {}", crate::common::clip(owner, 128)),
                "",
            );
            match org {
                Some(id) => {
                    let member = v["organizations"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|o| o["id"].as_str() == Some(id)));
                    add(
                        &mut out,
                        "org.member",
                        if member { "ok" } else { "fail" },
                        if member {
                            "organization membership confirmed"
                        } else {
                            "configured organization is absent from account memberships"
                        },
                        "Choose an organization listed in your account",
                    );
                }
                None => add(
                    &mut out,
                    "org.member",
                    if scope.push { "warn" } else { "skip" },
                    "no organization configured",
                    "Set org in monitor.toml or routes.toml [sync]",
                ),
            }
        }
        Some(Err(error)) => {
            let rejected = error.to_string().contains("HTTP 4");
            add(
                &mut out,
                "key.valid",
                if rejected { "fail" } else { "skip" },
                if rejected {
                    "API key rejected"
                } else {
                    "key check unavailable offline"
                },
                "Check connectivity and the API key",
            );
            add(
                &mut out,
                "org.member",
                "skip",
                "account unavailable",
                "Verify the API key first",
            );
        }
        None => {
            add(
                &mut out,
                "key.valid",
                "skip",
                "no key",
                if optional { "" } else { "Configure an API key" },
            );
            add(
                &mut out,
                "org.member",
                "skip",
                "no key",
                if optional { "" } else { "Configure an API key" },
            );
        }
    }
    out
}

fn route_checks(routes: &Loaded) -> Vec<Check> {
    let mut out = vec![];
    match routes {
        Ok(loaded) => {
            let c = &loaded.config;
            grant_check(&mut out, loaded);
            add(
                &mut out,
                "route.config",
                if loaded.warnings.is_empty() {
                    "ok"
                } else {
                    "warn"
                },
                std::iter::once(loaded.path.display().to_string())
                    .chain(loaded.warnings.iter().cloned())
                    .collect::<Vec<_>>()
                    .join("; "),
                "Move repository machine settings to the user routes.toml or explicitly select a trusted file with --config; point [orchestrator] at a harness the routes define",
            );
            // The readings and machine checks a pick builds, so doctor and picks agree on which
            // harnesses are stale: absent ones and ones a feed already covers are not. The account
            // probes are left out: a harness with its own built-in reader is never stale, and
            // doctor starts no agent programs.
            let mut feeds = c.clone();
            feeds.readings.retain(|s| {
                !matches!(
                    s,
                    config::ReadingsSource::Codex { .. }
                        | config::ReadingsSource::Muse { .. }
                        | config::ReadingsSource::Grok { .. }
                )
            });
            let (mut readings, _) =
                cedr_route::readings::collect(&feeds, &loaded.readings_dir, chrono::Utc::now());
            let (absent, _) = cedr_route::machine::absent(c);
            readings.absent = absent.clone();
            let stale = cedr_route::machine::stale(c, &readings);
            let mut missing = absent.keys().cloned().collect::<Vec<_>>();
            missing.sort();
            // T3 Code keeps current readings for every plan it runs; a machine running it reads
            // those first (docs/route.md, Built-in readers).
            let no_t3 = cedr_route::t3::caches().is_dir()
                && !c
                    .readings
                    .iter()
                    .any(|s| matches!(s, config::ReadingsSource::T3));
            let mut message = format!(
                "absent harnesses: [{}]; stale readers: [{}]",
                missing.join(", "),
                stale
                    .iter()
                    .map(|s| s.harness.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            if no_t3 {
                message.push_str("; T3 Code runs on this machine but no readings source reads it");
            }
            add(
                &mut out,
                "route.readers",
                if absent.is_empty() && stale.is_empty() && !no_t3 {
                    "ok"
                } else {
                    "warn"
                },
                message,
                "Install missing harnesses and configure their usage readers; with T3 Code, add [[readings]] kind = \"t3\" as the first source in the user routes.toml",
            );
            add(
                &mut out,
                "route.orchestrator",
                if c.orchestrator.is_some() {
                    "ok"
                } else {
                    "warn"
                },
                match &c.orchestrator {
                    Some(o) => format!("{}/{}", o.harness, o.model),
                    None => "no orchestrator set: route tags leave out the delegating plan's use"
                        .to_string(),
                },
                "Add [orchestrator] with the harness and model that delegate to this machine's routes.toml",
            );
            // Route targets that the model lists (T3 Code's, a feed's or the config's own) do not
            // offer, and present harnesses that list no models at all, whose targets then resolve to
            // nothing (docs/route.md, Model resolution): a pick of them is a routing error, not a
            // fallback.
            readings.fill_models(c);
            let routed: Vec<String> = c
                .routes
                .values()
                .filter(|r| r.enabled)
                .flat_map(|r| r.candidates.iter().flat_map(|cand| cand.targets()))
                .collect();
            let targets: Vec<(&str, &str)> = routed
                .iter()
                .filter_map(|t| t.split_once('/'))
                .filter(|(h, _)| !readings.absent.contains_key(*h))
                .collect();
            let listed = |h: &str| readings.models.get(h).is_some_and(|m| !m.is_empty());
            // The codex reader lists its models at pick time; doctor does not start it.
            let reader_lists = |h: &str| {
                c.readings.iter().any(
                    |s| matches!(s, config::ReadingsSource::Codex { harness, .. } if harness == h),
                )
            };
            let mut unlisted: Vec<&str> = targets
                .iter()
                .map(|(h, _)| *h)
                .filter(|h| !listed(h) && !reader_lists(h))
                .collect();
            unlisted.sort();
            unlisted.dedup();
            let mut missing_targets: Vec<String> = targets
                .iter()
                .filter(|(h, m)| listed(h) && cedr_route::pool::resolve(h, m, &readings).is_none())
                .map(|(h, m)| format!("{h}/{m}"))
                .collect();
            missing_targets.sort();
            missing_targets.dedup();
            // An effort off the ladder is passed on as written (docs/route.md, Model options), so
            // it is a typo unless the model's readings offer it.
            let mut efforts: Vec<String> = c
                .routes
                .iter()
                .filter(|(_, r)| r.enabled)
                .flat_map(|(id, r)| r.candidates.iter().map(move |cand| (id, cand)))
                .filter(|(_, cand)| {
                    !cand.effort.is_empty()
                        && !cedr_route::t3::EFFORT_LADDER.contains(&cand.effort.as_str())
                })
                .filter(|(_, cand)| {
                    let Some((h, m)) = cand.target.split_once('/') else {
                        return false;
                    };
                    if readings.absent.contains_key(h) {
                        return false;
                    }
                    let Some(id) = cedr_route::pool::resolve(h, m, &readings) else {
                        return false;
                    };
                    let offered = readings.efforts.get(h).and_then(|models| models.get(&id));
                    // A Codex account reader may supply custom efforts only when a pick starts it.
                    if reader_lists(h) && offered.is_none() {
                        return false;
                    }
                    !offered.is_some_and(|e| e.values.contains(&cand.effort))
                })
                .map(|(id, cand)| format!("{id} {}={}", cand.target, cand.effort))
                .collect();
            efforts.sort();
            efforts.dedup();
            let mut problems = vec![];
            if !unlisted.is_empty() {
                problems.push(format!(
                    "harnesses with no model list: [{}]",
                    unlisted.join(", ")
                ));
            }
            if !missing_targets.is_empty() {
                problems.push(format!(
                    "targets no offered model matches: [{}]",
                    missing_targets.join(", ")
                ));
            }
            if !efforts.is_empty() {
                problems.push(format!(
                    "efforts off the ladder that no model reading offers: [{}]",
                    efforts.join(", ")
                ));
            }
            add(
                &mut out,
                "route.targets",
                if problems.is_empty() { "ok" } else { "warn" },
                if problems.is_empty() {
                    "every route target matches an offered model".to_string()
                } else {
                    problems.join("; ")
                },
                "Add models = [\"<model id>\", ...] to each listed [harnesses.<id>] in routes.toml, or configure a readings source that lists models (kind = \"t3\" under T3 Code); point the targets at models the harness offers (cedr route models lists them); use an effort from minimal, low, medium, high, xhigh, max, ultra, ultrathink, persistent unless the model offers your own",
            );
        }
        Err(error) => {
            add(
                &mut out,
                "route.grants",
                "skip",
                "no routes config",
                "Configure Route first",
            );
            add(
                &mut out,
                "route.config",
                "warn",
                format!("Route configuration unavailable: {error}"),
                "Create or repair routes.toml",
            );
            add(
                &mut out,
                "route.readers",
                "skip",
                "no routes config",
                "Configure Route first",
            );
            add(
                &mut out,
                "route.targets",
                "skip",
                "no routes config",
                "Configure Route first",
            );
            add(
                &mut out,
                "route.orchestrator",
                "skip",
                "no routes config",
                "Configure Route first",
            );
        }
    }
    let home = PathBuf::from(
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .unwrap_or_default(),
    );
    let (state, message) = claude_readings(routes.as_ref().ok(), &home);
    add(
        &mut out,
        "route.statusline",
        state,
        message,
        "Configure Claude statusLine.command to run cedr route statusline (with --harness for a harness other than claude), or run Claude Code signed in to a Pro or Max plan; give each Claude harness's claude-statusline source the config_dir its account uses; without Claude on this machine, add claude to [machine] skip",
    );
    let sync_error = std::fs::metadata(cedr_route::sync::log_path()).is_ok_and(|m| m.len() > 0);
    add(
        &mut out,
        "route.sync",
        if sync_error { "warn" } else { "ok" },
        if sync_error {
            "last background sync failed"
        } else {
            "no background sync error"
        },
        "Run cedr route sync",
    );
    out
}

fn mcp_checks(root: &Path) -> Vec<Check> {
    let mut out = vec![];
    for &agent in MCP_AGENTS {
        let (state, message, fix) = match agent.registration(root) {
            McpRegistration::Absent => ("skip", "harness absent".into(), String::new()),
            McpRegistration::Registered => {
                ("ok", "cedr MCP registration found".into(), String::new())
            }
            McpRegistration::Missing => (
                "warn",
                "cedr MCP registration missing".into(),
                agent.repair().instructions(),
            ),
            McpRegistration::Unreadable(message) => (
                "warn",
                message,
                "Check the existing MCP configuration".into(),
            ),
        };
        add(
            &mut out,
            &format!("mcp.{}", agent.name()),
            state,
            message,
            &fix,
        );
    }
    out
}

fn monitor_checks(monitor: &MonitorConfig, account: &Account) -> Vec<Check> {
    let Account { org, settings, .. } = account;
    let mut out = vec![];
    add(
        &mut out,
        "monitor.config",
        if monitor.is_ok() { "ok" } else { "fail" },
        if monitor.is_ok() {
            "monitor configuration parses"
        } else {
            "monitor configuration invalid"
        },
        "Repair ~/.config/cedr/monitor.toml",
    );
    let snapshot = cedr_monitor::store::Store::source_snapshot(&cedr_monitor::store::path()).ok();
    if let Ok(config) = monitor {
        for harness in cedr_monitor::HARNESSES {
            let present = match cedr_monitor::sources::present(harness, config) {
                Ok(present) => present,
                Err(_) => {
                    add(
                        &mut out,
                        "monitor.sources",
                        "fail",
                        format!("{harness}: cannot discover source directories"),
                        "Repair source paths in monitor.toml",
                    );
                    continue;
                }
            };
            let saved = snapshot
                .as_ref()
                .and_then(|a| a.iter().find(|s| s["harness"] == *harness));
            if let Some(saved) = saved {
                let state = match saved["state"].as_str() {
                    Some("ok") if saved["malformed"].as_u64().unwrap_or(0) == 0 => "ok",
                    Some("error") => "fail",
                    Some("absent" | "unsupported") if !present => "skip",
                    _ => "warn",
                };
                add(
                    &mut out,
                    "monitor.sources",
                    state,
                    if state == "skip" {
                        format!("{harness}: not on this machine")
                    } else {
                        format!(
                            "{harness}: {} files, {} malformed",
                            saved["files"].as_u64().unwrap_or(0),
                            saved["malformed"].as_u64().unwrap_or(0)
                        )
                    },
                    "Run cedr monitor sources to inspect collection health",
                );
                continue;
            }
            match cedr_monitor::sources::files(harness, config) {
                Ok(files) => add(
                    &mut out,
                    "monitor.sources",
                    if !files.is_empty() {
                        "ok"
                    } else if !present {
                        "skip"
                    } else {
                        "warn"
                    },
                    if files.is_empty() && !present {
                        format!("{harness}: not on this machine")
                    } else {
                        format!("{harness}: {} source files", files.len())
                    },
                    "Run cedr monitor sources to inspect collection health",
                ),
                Err(_) => add(
                    &mut out,
                    "monitor.sources",
                    "fail",
                    format!("{harness}: cannot discover source files"),
                    "Repair source paths in monitor.toml",
                ),
            }
        }
    }
    let state = config::xdg_dir("XDG_STATE_HOME", ".local/state").join("cedr");
    let watermark = state.join("monitor-push.json");
    let last_push = std::fs::read(&watermark)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|v| {
            v[cedr_monitor::digest(&format!("{}:{}", settings.org, settings.url()))].as_i64()
        });
    let age = last_push.map(|at| chrono::Utc::now().timestamp().saturating_sub(at));
    let error = std::fs::metadata(state.join("monitor-push.log")).is_ok_and(|m| m.len() > 0);
    add(
        &mut out,
        "monitor.push",
        if org.is_none() {
            "skip"
        } else if error || age.is_none_or(|a| a > 86400) {
            "warn"
        } else {
            "ok"
        },
        if error {
            "last background push failed".into()
        } else if let Some(age) = age {
            format!("last successful push {} hours ago", age / 3600)
        } else {
            "no push watermark".into()
        },
        if org.is_none() {
            ""
        } else {
            "Run cedr monitor push"
        },
    );
    let schedule = crate::monitor::schedule_exists().unwrap_or(false);
    add(
        &mut out,
        "monitor.schedule",
        if org.is_none() {
            "skip"
        } else if schedule {
            "ok"
        } else {
            "warn"
        },
        if org.is_none() {
            "no organization configured; a push timer is optional"
        } else if schedule {
            "push timer installed"
        } else {
            "push timer absent"
        },
        if org.is_none() {
            ""
        } else {
            "Run cedr monitor schedule"
        },
    );
    let (state, message, fix) = crate::prices::doctor_status();
    add(&mut out, "monitor.prices", state, message, fix);
    out
}

fn sync_checks(root: &Path, account: &Account) -> Vec<Check> {
    let Account {
        org, key, settings, ..
    } = account;
    let mut out = vec![];
    let repo = root.ancestors().any(|p| p.join(".git").exists()) || root.join(".cedr").exists();
    let config = cedr_sync::load_config(root);
    add(
        &mut out,
        "sync.config",
        if !repo {
            "skip"
        } else if config.is_ok() {
            "ok"
        } else {
            "warn"
        },
        if config.is_ok() {
            "Sync configuration parses"
        } else {
            "Sync configuration absent or invalid"
        },
        "Run cedr sync init or repair .cedr/sync.toml",
    );
    if config.is_ok() {
        let r = cedr_sync::check(root);
        let edited = r
            .findings
            .iter()
            .filter(|f| f.rule == cedr_core::finding::Rule::Cs002)
            .count();
        add(
            &mut out,
            "sync.check",
            if r.is_empty() { "ok" } else { "fail" },
            if edited == 0 {
                format!("{} Sync findings", r.findings.len())
            } else {
                format!(
                    "{} Sync findings, {edited} of them generated files edited by hand (CS002)",
                    r.findings.len()
                )
            },
            if edited == 0 {
                "Run cedr sync check, then cedr sync"
            } else {
                "Run cedr sync check to see which files; copy their edits into the .cedr/ sources it names (rules in .cedr/rules/, AGENTS.md from .cedr/rules/10-agents.md) and run cedr sync, or run cedr sync --force to discard the edits"
            },
        );
    } else {
        add(
            &mut out,
            "sync.check",
            "skip",
            "no Sync configuration",
            "Run cedr sync init",
        );
    }
    add_shadowed(&mut out, root, config.is_ok());
    match cedr_sync::org::load(root) {
        Ok(Some(v)) => {
            let current = v["version"].as_u64().unwrap_or(0);
            let remote = if account.signed_in() && org.is_some() {
                key.as_ref()
                    .ok()
                    .map(|k| cedr_route::sync::get_sync_rules(settings, k))
            } else {
                None
            };
            match remote {
                Some(Ok(cedr_route::sync::SyncRules::Rules(new))) => {
                    let newer = new["version"].as_u64().is_some_and(|n| n > current);
                    add(
                        &mut out,
                        "sync.rules",
                        if newer { "warn" } else { "ok" },
                        if newer {
                            "newer organization rules are available"
                        } else {
                            "vendored rules are current"
                        },
                        "Run cedr sync pull",
                    );
                }
                Some(Ok(cedr_route::sync::SyncRules::None)) => add(
                    &mut out,
                    "sync.rules",
                    "warn",
                    "organization no longer publishes rules",
                    "Run cedr sync pull",
                ),
                _ => add(
                    &mut out,
                    "sync.rules",
                    "skip",
                    "vendored rules hash matches; freshness unavailable offline or without a matching plan",
                    "Run cedr sync pull when connected",
                ),
            }
        }
        Ok(None) => add(
            &mut out,
            "sync.rules",
            "skip",
            "no vendored org rules",
            "Run cedr sync pull",
        ),
        Err(_) => add(
            &mut out,
            "sync.rules",
            "fail",
            "vendored org rules hash mismatch",
            "Run cedr sync pull",
        ),
    }
    out
}

fn guard_checks(root: &Path) -> Vec<Check> {
    let mut out = vec![];
    if root.join(".cedr/guard.lock").is_file() {
        match cedr_core::verify::verify(root) {
            Ok(v) => add(
                &mut out,
                "guard.lock",
                if v.report.has_errors() {
                    "fail"
                } else if v.report.is_empty() {
                    "ok"
                } else {
                    "warn"
                },
                format!("{} Guard findings", v.report.findings.len()),
                "Run cedr guard verify and review changes before cedr guard lock",
            ),
            Err(_) => add(
                &mut out,
                "guard.lock",
                "fail",
                "Guard verification failed",
                "Run cedr guard verify",
            ),
        }
    } else {
        add(
            &mut out,
            "guard.lock",
            "warn",
            ".cedr/guard.lock missing",
            "Run cedr guard lock",
        );
    }
    out
}

const ORDER: [&str; 26] = [
    "cli.version",
    "cli.switches",
    "key.present",
    "key.valid",
    "org.member",
    "route.config",
    "route.readers",
    "route.orchestrator",
    "route.targets",
    "route.grants",
    "route.statusline",
    "route.sync",
    "mcp",
    "monitor.config",
    "monitor.sources",
    "monitor.push",
    "monitor.schedule",
    "monitor.prices",
    "sync.config",
    "sync.check",
    "sync.shadowed",
    "sync.rules",
    "guard.lock",
    "compare.budget",
    "compare.push",
    "compare.suite",
];

/// The checks that failed, once each: `monitor.sources` and `compare.suite` repeat.
fn failed(checks: &[Check]) -> Vec<&str> {
    let mut ids: Vec<&str> = checks
        .iter()
        .filter(|c| c.state == "fail")
        .map(|c| c.id.as_str())
        .collect();
    ids.dedup();
    ids
}
fn report(checks: &[Check]) -> Value {
    json!({"checks": checks, "failed": failed(checks)})
}
pub fn value(root: &Path, scope: &Scope) -> Value {
    report(&checks(root, scope))
}
pub fn summary(checks: &[Check]) -> String {
    let count = |state| checks.iter().filter(|c| c.state == state).count();
    let failed = failed(checks);
    let names = if failed.is_empty() {
        String::new()
    } else {
        format!(" ({})", failed.join(", "))
    };
    format!(
        "{} ok, {} warnings, {} failures{names}",
        count("ok"),
        count("warn"),
        count("fail"),
    )
}

pub fn run(args: Args) -> Result<ExitCode, String> {
    if !args.path.is_dir() {
        return Err("doctor: repository path must be a directory".into());
    }
    let scope = Scope {
        products: args.product,
        push: args.push,
    };
    let checks = checks(&args.path, &scope);
    let failures = checks.iter().filter(|c| c.state == "fail").count();
    crate::telemetry::count("doctor_fail", failures);
    crate::telemetry::count(
        "doctor_warn",
        checks.iter().filter(|c| c.state == "warn").count(),
    );
    match args.format {
        crate::Format::Json => println!("{}", report(&checks)),
        crate::Format::Text => {
            for c in &checks {
                println!("{} {}: {}", c.state, c.id, c.message);
                if let Some(fix) = &c.fix {
                    println!("  {fix}");
                }
            }
            println!("cedr: {}", summary(&checks));
        }
    }
    Ok(crate::exit(failures > 0))
}

/// The agent each T3 Code driver is, under Sync's target names, and whether it reads the shared
/// `.agents/skills/` folder (docs/sync.md, the target table), which Sync writes whatever the targets.
fn sync_target(driver: &str) -> Option<(&'static str, bool)> {
    Some(match driver {
        "claudeAgent" => ("claude", false),
        "codex" => ("codex", true),
        "grok" => ("grok", false),
        "antigravity" => ("antigravity", true),
        "cursor" => ("cursor", true),
        "opencode" => ("opencode", true),
        _ => return None,
    })
}

/// `sync.shadowed`: skills Sync writes into this repo that an agent T3 Code runs also loads from
/// elsewhere under the same name (its user folder, a bundle), so which copy it uses is unclear.
/// T3 Code lists only what agents load outside a repo, so this is the overlap it can show.
fn add_shadowed(out: &mut Vec<Check>, root: &Path, configured: bool) {
    const FIX: &str =
        "Rename the repo skill in .cedr/skills or remove the other copy, then run cedr sync";
    let dir = cedr_route::t3::caches();
    let targets = cedr_sync::load_config(root)
        .map(|c| c.targets)
        .unwrap_or_default();
    let repo: Vec<String> = std::fs::read_dir(root.join(".cedr/skills"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("SKILL.md").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    if !configured || repo.is_empty() || !dir.is_dir() {
        add(
            out,
            "sync.shadowed",
            "skip",
            "no Sync skills, or no T3 Code on this machine",
            FIX,
        );
        return;
    }
    let mut shadowed = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".json").map(str::to_string))
        .collect();
    files.sort();
    for instance in files.iter().take(32) {
        let Ok(Some(p)) = cedr_route::t3::read(&dir, instance) else {
            continue;
        };
        let Some((target, shared)) = sync_target(&p.driver) else {
            continue;
        };
        let written = shared || targets.iter().any(|t| t == target);
        if !p.enabled || !written {
            continue;
        }
        let mut names: Vec<String> = p
            .skills()
            .into_iter()
            .filter(|s| repo.contains(&s.name))
            .map(|s| format!("{} ({})", s.name, s.scope))
            .collect();
        names.sort();
        names.dedup();
        if !names.is_empty() {
            shadowed.push(format!("{target}: {}", names.join(", ")));
        }
    }
    add(
        out,
        "sync.shadowed",
        if shadowed.is_empty() { "ok" } else { "warn" },
        if shadowed.is_empty() {
            "no agent loads another skill under a Sync skill's name".to_string()
        } else {
            format!(
                "agents also load these Sync skill names from elsewhere: {}",
                shadowed.join("; ")
            )
        },
        FIX,
    );
}

/// `route.statusline`: whether each Claude plan has a reading: `claude`, every harness a
/// `claude-statusline` source names, and every plan harness T3 Code runs as Claude. With one, the
/// message is that plan's; with several, each present one's, by harness.
fn claude_readings(routes: Option<&config::Loaded>, home: &Path) -> (&'static str, String) {
    let cfg = routes.map(|l| &l.config);
    let sources: Vec<(&str, Option<&Path>)> = cfg
        .into_iter()
        .flat_map(|c| &c.readings)
        .filter_map(|s| match s {
            config::ReadingsSource::ClaudeStatusline {
                harness,
                config_dir,
            } => Some((harness.as_str(), config_dir.as_deref())),
            _ => None,
        })
        .collect();
    let files = cedr_route::readers::claude_cache_files(
        &sources.iter().map(|(_, d)| *d).collect::<Vec<_>>(),
    );
    let t3_source = cfg.is_some_and(|c| {
        c.readings
            .iter()
            .any(|s| matches!(s, config::ReadingsSource::T3))
    });
    let instance = |h: &str| {
        cfg.and_then(|c| c.harnesses.get(h))
            .and_then(|h| h.t3.clone())
            .unwrap_or_else(|| h.to_string())
    };
    let mut harnesses = vec!["claude".to_string()];
    let t3_claude = cfg
        .into_iter()
        .flat_map(|c| &c.harnesses)
        .filter(|(id, h)| {
            h.billing == config::Billing::Plan
                && cedr_route::t3::read(&cedr_route::t3::caches(), &instance(id))
                    .is_ok_and(|p| p.is_some_and(|p| p.driver == "claudeAgent"))
        });
    for h in sources
        .iter()
        .map(|(h, _)| h.to_string())
        .chain(t3_claude.map(|(id, _)| id.clone()))
    {
        if !harnesses.contains(&h) {
            harnesses.push(h);
        }
    }
    let absent = cfg.map(|c| cedr_route::machine::absent(c).0);
    let mut results = Vec::new();
    for h in &harnesses {
        let source = sources.iter().position(|(s, _)| s == h);
        let dir = source.and_then(|i| sources[i].1);
        // T3 Code runs Claude Code from a provider profile with no program on PATH; Route's machine
        // check counts that as present, so this check does too.
        let defined = cfg.is_some_and(|c| c.harnesses.contains_key(h.as_str()))
            && !absent.as_ref().is_some_and(|a| a.contains_key(h.as_str()));
        let present = defined || (h == "claude" && installed("claude"));
        let settings_dir = dir
            .map(Path::to_path_buf)
            .unwrap_or_else(|| home.join(".claude"));
        let statusline = std::fs::read(settings_dir.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .is_some_and(|v| {
                v["statusLine"]["command"].as_str().is_some_and(|s| {
                    s.contains("cedr route statusline")
                        && statusline_harness(s).or_else(|| {
                            if cedr_route::readers::is_default_claude_dir(&settings_dir) {
                                Some("claude")
                            } else {
                                cfg.and_then(|c| {
                                    cedr_route::readers::claude_harness_for_dir(c, &settings_dir)
                                })
                            }
                        }) == Some(h.as_str())
                })
            });
        // T3 Code's own reading of Claude comes first when the routes read it.
        let from_t3 = present
            && t3_source
            && cfg.is_some_and(|c| {
                let instance = instance(h);
                cedr_route::readers::t3(
                    &cedr_route::t3::caches(),
                    &[cedr_route::readers::T3Harness {
                        harness: h,
                        instance: &instance,
                        effort_option: None,
                    }],
                    chrono::Utc::now(),
                    |h| c.limits(Some(h), None).fresh_seconds,
                )
                .0["harnesses"]
                    .as_array()
                    .is_some_and(|e| !e.is_empty())
            });
        // Claude Code run through its SDK (T3 Code and other orchestrators) renders no status
        // line, so its own usage cache is the reading there. The file Route would read, else the
        // default account file when this process uses it, to say why it is not read.
        let assigned = source.and_then(|i| files[i].clone());
        let file = assigned.clone().or_else(|| {
            dir.is_none()
                .then(cedr_route::readers::claude_default_cache)
                .flatten()
        });
        let cache = match file {
            Some(f) if present && !statusline && !from_t3 => {
                cedr_route::readers::claude_usage(h, &f)
            }
            _ => Ok(None),
        };
        let shared = sources.iter().filter(|(_, d)| d.is_none()).count();
        let (state, message) = match (present, statusline, &cache) {
            (false, _, _) => ("skip", "harness absent".to_string()),
            _ if from_t3 => ("ok", "readings come from T3 Code".to_string()),
            (true, true, _) => ("ok", "status line configured".to_string()),
            (true, false, Err(e)) => (
                "warn",
                format!("Claude Code's usage cache cannot be read ({e})"),
            ),
            (true, false, Ok(Some(_))) if source.is_none() => (
                "warn",
                format!(
                    "no status line, and Claude Code's usage cache is read only through a claude-statusline readings source, which the routes do not have for {h}"
                ),
            ),
            (true, false, Ok(Some(_))) if assigned.is_none() => (
                "warn",
                format!(
                    "no status line, and Claude Code's usage cache is read only with one claude-statusline readings source without a config_dir (the routes have {shared})"
                ),
            ),
            (true, false, Ok(Some(_))) => (
                "ok",
                "no status line; readings come from Claude Code's usage cache".to_string(),
            ),
            (true, false, Ok(None)) => (
                "warn",
                "Claude has no plan reading: no status line runs cedr route statusline (hosts that run Claude Code through its SDK show none), and Claude Code has not cached its plan usage yet".to_string(),
            ),
        };
        results.push((h.as_str(), state, message));
    }
    if let [(_, state, message)] = results.as_slice() {
        return (state, message.clone());
    }
    let shown: Vec<_> = results.iter().filter(|r| r.1 != "skip").collect();
    if shown.is_empty() {
        return ("skip", "harness absent".to_string());
    }
    let state = if shown.iter().any(|r| r.1 == "warn") {
        "warn"
    } else {
        "ok"
    };
    let message = shown
        .iter()
        .map(|(h, _, m)| format!("{h}: {m}"))
        .collect::<Vec<_>>()
        .join("; ");
    (state, message)
}

/// The command's explicit harness, before any arguments to the wrapped command.
fn statusline_harness(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    while let Some(w) = words.next() {
        if w == "--" {
            break;
        }
        if w == "--harness" {
            return Some(words.next().unwrap_or(""));
        }
        if let Some(h) = w.strip_prefix("--harness=") {
            return Some(h);
        }
    }
    None
}

#[cfg(test)]
mod statusline_tests {
    #[test]
    fn a_status_line_captures_for_its_exact_harness() {
        use super::statusline_harness as h;
        assert_eq!(h("cedr route statusline"), None);
        assert_eq!(h("cedr route statusline -- other --harness work"), None);
        assert_eq!(
            h("cedr route statusline --harness claude_work"),
            Some("claude_work")
        );
        assert_eq!(
            h("cedr route statusline --harness=work -- other"),
            Some("work")
        );
    }
}

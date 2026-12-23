//! `cedr guard verify`: compares the repo with its lock without touching the network.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::discovery::{self, Client};
use crate::finding::{Finding, Report, Rule, Severity};
use crate::hooks::{self, Hook};
use crate::lock;
use crate::source::{Source, public_source};
use crate::{Result, skill};

pub struct Verification {
    pub report: Report,
    /// Skill directories skipped because they link outside the repo.
    pub skipped: Vec<String>,
}

pub fn verify(root: &Path) -> Result<Verification> {
    verify_with(root, false)
}

/// Verify without rewriting pins. Strict verification requires an explicit type marker.
pub fn verify_with(root: &Path, require_typed_pins: bool) -> Result<Verification> {
    let (lock, lock_file) = lock::read_lock(root)?;
    let ws = discovery::discover(root)?;
    let mut findings = Vec::new();
    let error = |rule, path: &str, line, message: String| {
        Finding::new(rule, Severity::Error, path, line, message)
    };

    let current_skills: BTreeMap<&str, &discovery::SkillDir> =
        ws.skills.iter().map(|s| (s.path.as_str(), s)).collect();
    for entry in &lock.skill {
        if !entry.typed {
            let severity = if require_typed_pins {
                Severity::Error
            } else {
                Severity::Warning
            };
            findings.push(Finding::new(
                Rule::Cv006,
                severity,
                &entry.path,
                None,
                format!(
                    "legacy untyped skill pin for \"{}\". From the repo root, run `cedr guard lock` and review `git diff -- .cedr/guard.lock .cedr/surfaces/`",
                    entry.name
                ),
            ));
        }
        match current_skills.get(entry.path.as_str()) {
            None => findings.push(error(
                Rule::Cv003,
                &entry.path,
                None,
                format!("skill \"{}\" was removed since it was pinned", entry.name),
            )),
            Some(dir) => {
                let matches = skill::content_hash(&dir.real_path)? == entry.content
                    || (!entry.typed
                        && skill::legacy_content_hash(&dir.real_path)? == entry.content);
                if !matches {
                    findings.push(error(
                        Rule::Cv001,
                        &entry.path,
                        None,
                        format!(
                            "skill \"{}\" content changed since it was pinned",
                            entry.name
                        ),
                    ));
                }
            }
        }
    }
    for dir in &ws.skills {
        if !lock.skill.iter().any(|e| e.path == dir.path) {
            findings.push(error(
                Rule::Cv002,
                &dir.path,
                None,
                format!(
                    "skill \"{}\" was added and is not in {lock_file}",
                    dir.dir_name
                ),
            ));
        }
    }

    findings.extend(match hooks::discover(root) {
        Ok(hooks) if lock.hooks_pinned => hook_findings(&lock, lock_file, &hooks),
        Ok(hooks) if hooks.is_empty() => Vec::new(),
        Err(e) if lock.hooks_pinned => return Err(e),
        // Every lock written before hooks were pinned is here: say so without failing its CI.
        _ => vec![Finding::new(
            Rule::Cv007,
            Severity::Warning,
            lock_file,
            None,
            "this repo has agent hooks the lock does not cover; run `cedr guard lock` to pin them",
        )],
    });
    findings.extend(mcp_findings(&lock, lock_file, &ws.servers, |_, _| true));
    Ok(Verification {
        report: Report::new(findings),
        skipped: ws.skipped,
    })
}

/// Hooks have no names, so entries are paired by what they share: first all of it, then all but
/// their scripts, then only their file and event. What is left was added or removed.
fn hook_findings(lock: &lock::Lock, lock_file: &str, hooks: &[Hook]) -> Vec<Finding> {
    let mut pinned: Vec<&lock::HookEntry> = lock.hook.iter().collect();
    let mut current: Vec<&Hook> = hooks.iter().collect();
    let mut findings = Vec::new();
    let mut pair = |same: &dyn Fn(&lock::HookEntry, &Hook) -> bool,
                    changed: Option<(Rule, &str)>| {
        current.retain(|hook| {
            let Some(at) = pinned.iter().position(|e| same(e, hook)) else {
                return true;
            };
            pinned.remove(at);
            if let Some((rule, what)) = changed {
                findings.push(Finding::new(
                    rule,
                    Severity::Error,
                    &hook.path,
                    hook.line,
                    format!("{what} the {} since it was pinned", hook.label()),
                ));
            }
            false
        });
    };
    let place = |e: &lock::HookEntry, h: &Hook| {
        (e.client, &e.path, &e.event) == (h.client, &h.path, &h.event)
    };
    let entry = |e: &lock::HookEntry, h: &Hook| {
        place(e, h) && (&e.matcher, &e.content) == (&h.matcher, &h.content)
    };
    pair(&|e, h| entry(e, h) && e.scripts == h.scripts, None);
    pair(&entry, Some((Rule::Cv001, "a script changed for")));
    pair(&place, Some((Rule::Cv005, "the config changed for")));
    for hook in current {
        findings.push(Finding::new(
            Rule::Cv002,
            Severity::Error,
            &hook.path,
            hook.line,
            format!("a {} was added and is not in {lock_file}", hook.label()),
        ));
    }
    for e in pinned {
        findings.push(Finding::new(
            Rule::Cv003,
            Severity::Error,
            &e.path,
            None,
            format!(
                "a {} hook ({}) was removed since it was pinned",
                e.event,
                e.client.as_str()
            ),
        ));
    }
    findings
}

/// Compare the chosen server keys so Sync can reuse the pin rules for just the entries it wrote.
pub fn mcp_findings(
    lock: &lock::Lock,
    lock_file: &str,
    servers: &[discovery::Server],
    selected: impl Fn(Client, &str) -> bool,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let error = |rule, path: &str, line, message: String| {
        Finding::new(rule, Severity::Error, path, line, message)
    };
    let current_servers: BTreeMap<(Client, &str), &discovery::Server> = servers
        .iter()
        .map(|s| ((s.client, s.name.as_str()), s))
        .collect();
    let pinned: BTreeSet<_> = lock
        .mcp
        .iter()
        .map(|e| (e.client, e.name.as_str()))
        .collect();
    for entry in lock.mcp.iter().filter(|e| selected(e.client, &e.name)) {
        let label = format!("MCP server \"{}\" ({})", entry.name, entry.client.as_str());
        let Some(server) = current_servers.get(&(entry.client, entry.name.as_str())) else {
            findings.push(error(
                Rule::Cv003,
                lock_file,
                None,
                format!("{label} was removed since it was pinned"),
            ));
            continue;
        };
        if entry.launch != server.launch_hash() {
            findings.push(error(
                Rule::Cv005,
                &server.config_path,
                server.line,
                format!("{label} launch changed since it was pinned"),
            ));
        }
        let current = server.source();
        // An unpinned entry is recorded at the version it resolved to, while
        // the config still names none; it matches while both stay unpinned
        // and name the same package.
        let unchanged = match entry.source.parse::<Source>() {
            Ok(pinned) if !entry.pinned && !current.pinned() => {
                pinned.identity() == current.identity()
            }
            Ok(pinned) => pinned.locked() == current.locked(),
            Err(_) => false,
        };
        if !unchanged {
            findings.push(error(
                Rule::Cv004,
                &server.config_path,
                server.line,
                format!(
                    "{label} source changed: {} -> {}",
                    public_source(&entry.source),
                    public_source(&current.to_string())
                ),
            ));
        }
    }
    for server in servers.iter().filter(|s| selected(s.client, &s.name)) {
        if !pinned.contains(&(server.client, server.name.as_str())) {
            findings.push(error(
                Rule::Cv002,
                &server.config_path,
                server.line,
                format!(
                    "MCP server \"{}\" ({}) was added and is not in {lock_file}",
                    server.name,
                    server.client.as_str()
                ),
            ));
        }
    }
    findings
}

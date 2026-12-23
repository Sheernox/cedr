//! `cedr sync install-hook`: a plain git pre-commit hook (docs/sync.md, Pre-commit).
use clap::Args as ClapArgs;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

#[derive(ClapArgs)]
pub struct Args {
    /// Repository root, or a directory in it
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Remove the hook this command installed
    #[arg(long)]
    remove: bool,
}

const MARKER: &str = "# Managed by cedr: `cedr sync install-hook` rewrites this file, and `cedr sync install-hook --remove` deletes it.";
/// What a hook someone already has needs, to run the same checks.
const CHECKS: &str = "cedr sync check && cedr guard verify";

/// A missing cedr skips the checks: GUI clients often run hooks without the shell's PATH, and CI
/// still checks.
fn script() -> String {
    format!(
        r#"#!/bin/sh
{MARKER}
if ! command -v cedr >/dev/null 2>&1; then
  echo "cedr is not on PATH: skipped the pre-commit checks" >&2
  exit 0
fi
root=$(git rev-parse --show-toplevel) || exit 1
if [ -f "$root/.cedr/sync.toml" ]; then
  cedr sync check "$root" || exit 1
fi
if [ -f "$root/.cedr/guard.lock" ]; then
  cedr guard verify "$root" || exit 1
fi
"#
    )
}

/// One git answer without its line end; none when git exits non-zero.
fn git(root: &Path, args: &[&str]) -> Result<Option<String>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("sync install-hook: cannot run git: {e}"))?;
    let text = String::from_utf8(out.stdout)
        .map_err(|_| "sync install-hook: git named a path that is not UTF-8")?;
    Ok(out
        .status
        .success()
        .then(|| text.trim_end_matches(['\r', '\n']).to_string()))
}

pub fn run(args: &Args) -> Result<ExitCode, String> {
    // The hook checks the repository root, wherever this runs.
    let root = git(&args.path, &["rev-parse", "--show-toplevel"])?
        .map(PathBuf::from)
        .ok_or("sync install-hook: not a git repository")?;
    let hooks = git(&root, &["rev-parse", "--git-path", "hooks"])?
        .ok_or("sync install-hook: git named no hooks directory")?;
    // git answers relative to the directory it ran in.
    let hook = root.join(hooks).join("pre-commit");
    let shown = hook.display();
    let existing = match fs::symlink_metadata(&hook) {
        Ok(m) if m.is_file() => {
            Some(fs::read(&hook).map_err(|e| format!("sync install-hook: {shown}: {e}"))?)
        }
        // A link or directory is someone else's setup.
        Ok(_) => Some(Vec::new()),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(format!("sync install-hook: {shown}: {e}")),
    };
    let ours = existing
        .as_ref()
        .is_some_and(|b| String::from_utf8_lossy(b).lines().any(|l| l == MARKER));
    if args.remove {
        if existing.is_none() {
            println!("no pre-commit hook at {shown}");
        } else if ours {
            fs::remove_file(&hook).map_err(|e| format!("sync install-hook: {shown}: {e}"))?;
            println!("removed {shown}");
        } else {
            eprintln!("cedr: {shown} was not installed by cedr, so it is kept");
            return Ok(ExitCode::from(1));
        }
        return Ok(ExitCode::SUCCESS);
    }
    // Another tool owns a configured hooks directory, and one set globally serves every repository.
    if git(&root, &["config", "--get", "core.hooksPath"])?.is_some_and(|p| !p.is_empty()) {
        eprintln!(
            "cedr: core.hooksPath is set, so another tool manages this repository's hooks; add `{CHECKS}` to its pre-commit hook"
        );
        return Ok(ExitCode::from(1));
    }
    if existing.is_some() && !ours {
        eprintln!("cedr: {shown} already exists; add `{CHECKS}` to it");
        return Ok(ExitCode::from(1));
    }
    let script = script();
    if existing.as_deref() == Some(script.as_bytes()) {
        println!("already installed: {shown}");
        return Ok(ExitCode::SUCCESS);
    }
    write(&hook, &script).map_err(|e| format!("sync install-hook: {shown}: {e}"))?;
    println!("wrote {shown}");
    let cedr = root.join(".cedr");
    if !cedr.join("sync.toml").is_file() && !cedr.join("guard.lock").is_file() {
        println!("nothing to check yet: run cedr sync init or cedr guard lock");
    }
    Ok(ExitCode::SUCCESS)
}

fn write(hook: &Path, script: &str) -> std::io::Result<()> {
    let dir = hook.parent().expect("a hook is in a directory");
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(script.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    file.persist(hook)?;
    Ok(())
}

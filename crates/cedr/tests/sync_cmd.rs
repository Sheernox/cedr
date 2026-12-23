//! Sync regression tests use fixture repos and local-only HTTP mocks.
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_cedr"))
}
fn run(root: &Path, args: &[&str]) -> Output {
    binary().args(args).arg(root).output().unwrap()
}
fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.path().is_dir() {
            copy(&e.path(), &to.join(e.file_name()));
        } else {
            fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}
fn fixture() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    copy(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sync/source"),
        d.path(),
    );
    d
}
#[test]
fn every_target_matches_golden_and_is_deterministic() {
    let d = fixture();
    let p = cedr_sync::plan(d.path()).unwrap();
    assert!(cedr_sync::apply(d.path(), &p, false).unwrap());
    let expected = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sync/expected");
    for f in &p.files {
        let owned = cedr_sync::emit::owned_entry(&f.path)
            .expect("emitter output must be an allowed lock path");
        let entry = &p.lock.files[&f.path];
        assert_eq!(owned.target, entry.target);
        assert_eq!(owned.keys.is_empty(), entry.keys.is_empty());
        assert!(
            entry
                .keys
                .iter()
                .all(|key| owned.keys.contains(&key.as_str()))
        );
        let b = fs::read(d.path().join(&f.path)).unwrap();
        assert_eq!(b, fs::read(expected.join(&f.path)).unwrap(), "{}", f.path);
    }
    let p2 = cedr_sync::plan(d.path()).unwrap();
    assert!(p2.report.is_empty(), "{}", p2.report.to_text());
    assert!(p2.files.iter().all(|f| f.diff.is_empty()));
    let first = fs::read(d.path().join(".cedr/sync.lock")).unwrap();
    assert!(cedr_sync::apply(d.path(), &p2, false).unwrap());
    assert_eq!(first, fs::read(d.path().join(".cedr/sync.lock")).unwrap());
}
#[test]
fn sync_warns_only_for_written_mcp_entries_and_check_keeps_pin_drift_advisory() {
    let d = fixture();
    let root = d.path();
    let source = root.join(".cedr/sync.toml");
    let config = fs::read_to_string(&source).unwrap();
    // Antigravity omits servers with interpolated env or headers.
    fs::write(
        &source,
        config
            .lines()
            .filter(|line| !line.starts_with("env = ") && !line.starts_with("headers = "))
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let first = run(root, &["sync"]);
    assert!(first.status.success());
    assert!(
        first.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let lock = run(root, &["guard", "lock", "--offline"]);
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let lock_path = root.join(".cedr/guard.lock");
    let pins = fs::read(&lock_path).unwrap();

    // This server is outside Sync's outputs. Check sees it, but a compile should not blame it on its writes.
    fs::write(
        root.join(".github/mcp.json"),
        r#"{"mcpServers":{"unmanaged":{"command":"test-mcp"}}}"#,
    )
    .unwrap();
    let config = fs::read_to_string(&source).unwrap();
    fs::write(&source, config.replace("shell:npm", "shell:pnpm")).unwrap();
    let permissions = run(root, &["sync"]);
    assert!(permissions.status.success());
    assert!(String::from_utf8_lossy(&permissions.stdout).contains("wrote .grok/config.toml"));
    assert!(
        permissions.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&permissions.stderr)
    );

    let config = fs::read_to_string(&source).unwrap();
    let (start, rest) = config.split_once("[mcp.docs]\n").unwrap();
    let (_, end) = rest.split_once("[permissions]").unwrap();
    fs::write(
        &source,
        format!("{start}[mcp.added]\ncommand = \"added-mcp\"\n[permissions]{end}")
            .replace("example-mcp@1.2.3", "example-mcp@1.2.4"),
    )
    .unwrap();
    let preview = run(root, &["sync", "--dry-run"]);
    assert!(preview.status.success() && preview.stderr.is_empty());

    let applied = run(root, &["sync"]);
    assert!(applied.status.success());
    let warnings = String::from_utf8_lossy(&applied.stderr);
    for client in [
        "antigravity",
        "claude",
        "codex",
        "copilot",
        "cursor",
        "gemini",
        "opencode",
        "grok",
    ] {
        assert!(
            warnings.contains(&format!("MCP server \"local\" ({client}) launch changed")),
            "{warnings}"
        );
        assert!(
            warnings.contains(&format!("MCP server \"docs\" ({client}) was removed")),
            "{warnings}"
        );
        assert!(
            warnings.contains(&format!("MCP server \"added\" ({client}) was added")),
            "{warnings}"
        );
    }
    assert!(warnings.contains("Run cedr guard lock"));
    assert!(!warnings.contains("unmanaged"));
    assert_eq!(fs::read(&lock_path).unwrap(), pins);
    let repeat = run(root, &["sync"]);
    assert!(repeat.status.success() && repeat.stderr.is_empty());

    for format in ["text", "json", "github"] {
        let check = run(root, &["sync", "check", "--format", format]);
        assert_eq!(check.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&check.stdout);
        assert!(
            stdout.contains("Run cedr guard lock") && stdout.contains("unmanaged"),
            "{stdout}"
        );
        if format == "json" {
            let report: Value = serde_json::from_str(&stdout).unwrap();
            let findings = report["findings"].as_array().unwrap();
            assert!(findings.iter().all(|f| f["severity"] == "warning"));
            assert!(findings.iter().any(|f| f["rule"] == "CV003"));
        } else if format == "github" {
            assert!(stdout.contains("::warning "));
            assert!(!stdout.contains("::error "));
        }
    }

    let relock = run(root, &["guard", "lock", "--offline"]);
    assert!(relock.status.success());
    let current = run(root, &["sync", "check", "--format", "json"]);
    assert_eq!(current.status.code(), Some(0));
    assert_eq!(
        serde_json::from_slice::<Value>(&current.stdout).unwrap()["findings"],
        json!([])
    );
}

#[test]
fn reports_source_drift_edits_missing_and_invalid_config() {
    let d = fixture();
    let p = cedr_sync::plan(d.path()).unwrap();
    cedr_sync::apply(d.path(), &p, false).unwrap();
    fs::write(
        d.path().join(".cedr/rules/10-style.md"),
        "Use narrower types.\n",
    )
    .unwrap();
    assert!(cedr_sync::check(d.path()).to_text().contains("CS001"));
    fs::write(d.path().join("AGENTS.md"), "hand edit\n").unwrap();
    assert!(cedr_sync::check(d.path()).to_text().contains("CS002"));
    assert!(!cedr_sync::apply(d.path(), &cedr_sync::plan(d.path()).unwrap(), false).unwrap());
    // The refusal says where the edit belongs and what --force loses; drifted files are not refused.
    let o = run(d.path(), &["sync"]);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&o.stderr),
        "refused AGENTS.md: edited by hand since the last cedr sync; copy the edits into .cedr/rules/10-agents.md and run cedr sync, or run cedr sync --force to discard them\n"
    );
    fs::remove_file(d.path().join("AGENTS.md")).unwrap();
    assert!(cedr_sync::check(d.path()).to_text().contains("CS003"));
    fs::write(d.path().join(".cedr/sync.toml"), "version=2").unwrap();
    assert!(cedr_sync::check(d.path()).to_text().contains("CS004"));
}
#[test]
fn sync_check_sarif_and_gitlab_report_drift() {
    let d = fixture();
    let p = cedr_sync::plan(d.path()).unwrap();
    cedr_sync::apply(d.path(), &p, false).unwrap();
    fs::write(
        d.path().join(".cedr/rules/10-style.md"),
        "Use narrower types.\n",
    )
    .unwrap();
    for format in ["sarif", "gitlab"] {
        let out = run(d.path(), &["sync", "check", "--format", format]);
        assert_eq!(out.status.code(), Some(1), "{format}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let found = if format == "sarif" {
            assert_eq!(doc["runs"][0]["tool"]["driver"]["name"], "cedr");
            doc["runs"][0]["results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["ruleId"] == "CS001" && r["level"] == "error")
        } else {
            doc.as_array().unwrap().iter().any(|e| {
                e["check_name"] == "CS001"
                    && e["severity"] == "major"
                    && e["fingerprint"].as_str().is_some_and(|f| f.len() == 64)
            })
        };
        assert!(found, "{format}: {doc}");
    }
    // Clean check passes in both formats.
    fs::write(
        d.path().join(".cedr/rules/10-style.md"),
        "Use precise types.\n",
    )
    .ok();
    let p = cedr_sync::plan(d.path()).unwrap();
    cedr_sync::apply(d.path(), &p, false).unwrap();
    let clean = run(d.path(), &["sync", "check", "--format", "gitlab"]);
    assert_eq!(
        clean.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&clean.stdout)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&clean.stdout).unwrap(),
        json!([])
    );
}

#[test]
fn merge_preserves_foreign_keys_order_and_toml_comments() {
    let d = fixture();
    fs::create_dir_all(d.path().join(".codex")).unwrap();
    fs::write(
        d.path().join(".codex/config.toml"),
        "# retained\nsandbox_mode = 'workspace-write'\n",
    )
    .unwrap();
    fs::write(d.path().join(".mcp.json"), "{\"z\":1,\"a\":2}\n").unwrap();
    let p = cedr_sync::plan(d.path()).unwrap();
    cedr_sync::apply(d.path(), &p, false).unwrap();
    let b = fs::read_to_string(d.path().join(".mcp.json")).unwrap();
    assert!(b.find('z').unwrap() < b.find('a').unwrap());
    assert!(
        fs::read_to_string(d.path().join(".codex/config.toml"))
            .unwrap()
            .starts_with("# retained\nsandbox_mode = 'workspace-write'")
    );
    let mut v: Value = serde_json::from_str(&b).unwrap();
    v["foreign"] = json!(true);
    fs::write(
        d.path().join(".mcp.json"),
        serde_json::to_string(&v).unwrap(),
    )
    .unwrap();
    assert!(cedr_sync::check(d.path()).is_empty());
    fs::write(
        d.path().join(".cedr/sync.toml"),
        "version=1\ntargets=['agents']\n",
    )
    .unwrap();
    fs::remove_file(d.path().join(".cedr/rules/30-claude.md")).unwrap();
    let p = cedr_sync::plan(d.path()).unwrap();
    cedr_sync::apply(d.path(), &p, false).unwrap();
    let v: Value = serde_json::from_slice(&fs::read(d.path().join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(v, json!({"z":1,"a":2,"foreign":true}));
}
#[test]
fn refuses_unmanaged_markdown_and_init_adopts_existing_files() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::write(r.join("AGENTS.md"), "Project instructions.\n").unwrap();
    fs::write(r.join("CLAUDE.md"), "Claude instructions.\n").unwrap();
    fs::create_dir_all(r.join(".claude")).unwrap();
    fs::create_dir_all(r.join(".cursor")).unwrap();
    fs::write(r.join(".mcp.json"),r#"{"mcpServers":{"local":{"command":"npx","args":["example@1.2.3"],"env":{"TOKEN":"sk-example"}}}}"#).unwrap();
    fs::write(
        r.join(".cursor/mcp.json"),
        r#"{"mcpServers":{"local":{"command":"other"}}}"#,
    )
    .unwrap();
    fs::write(
        r.join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Bash(npm test)","Read(src/**)"]}}"#,
    )
    .unwrap();
    let notes = cedr_sync::import::init(r, None).unwrap();
    assert!(notes.iter().any(|s| s.contains("set variable TOKEN")));
    assert!(notes.iter().any(|s| s.contains("different launch")));
    let c = cedr_sync::load_config(r).unwrap();
    assert_eq!(c.mcp["local"].env["TOKEN"], "${TOKEN}");
    assert!(c.permissions.allow.contains(&"shell:npm test".into()));
    let p = cedr_sync::plan(r).unwrap();
    assert!(p.files.iter().all(|f| !f.diff.contains("sk-example")));
    assert!(cedr_sync::apply(r, &p, false).unwrap());
    assert!(cedr_sync::check(r).is_empty());
    let d = fixture();
    fs::write(d.path().join("AGENTS.md"), "unmanaged\n").unwrap();
    fs::write(d.path().join("CLAUDE.md"), "unmanaged\n").unwrap();
    let p = cedr_sync::plan(d.path()).unwrap();
    assert!(!cedr_sync::apply(d.path(), &p, false).unwrap());
    assert_eq!(
        String::from_utf8_lossy(&run(d.path(), &["sync"]).stderr),
        "refused AGENTS.md: not written by cedr sync; move its content into .cedr/rules/10-agents.md and run cedr sync, or run cedr sync --force to replace it and lose that content\n\
         refused CLAUDE.md: not written by cedr sync; move its content into .cedr/rules/ and run cedr sync, or run cedr sync --force to replace it and lose that content\n"
    );
    assert!(cedr_sync::apply(d.path(), &p, true).unwrap());
}
#[test]
fn canonical_org_hash_matches_javascript_fixture() {
    let v: Value = serde_json::from_str(include_str!("../../../fixtures/sync/hash.json")).unwrap();
    assert_eq!(cedr_sync::org::policy_hash(&v["input"]), v["expected"]);
}
fn org(root: &Path) -> Value {
    let mut v = json!({"org":"org-fixture","version":7,"instructions":"Organization instructions.\n","deny":["read:.env"],"banned":["npm:example-*"],"targets":["unknown-required"],"checks":{"unrestrictedShell":false,"pinnedServers":true},"skills":[{"name":"policy","files":[{"path":"SKILL.md","content":"---\nname: policy\ndescription: Required policy\n---\nReview.\n"}]}]});
    v["hash"] = json!(cedr_sync::org::policy_hash(&v));
    fs::write(
        root.join(".cedr/org-rules.json"),
        serde_json::to_vec(&v).unwrap(),
    )
    .unwrap();
    v
}
#[test]
fn org_policy_applies_and_reports_every_check() {
    let d = fixture();
    let config = d.path().join(".cedr/sync.toml");
    let text = fs::read_to_string(&config)
        .unwrap()
        .replace("example-mcp@1.2.3", "example-mcp")
        .replace("\"shell:npm\"", "\"shell:*\"");
    fs::write(config, text).unwrap();
    org(d.path());
    let p = cedr_sync::plan(d.path()).unwrap();
    let findings = p.report.to_text();
    for code in ["CS101", "CS102", "CS103", "CS104", "CS105"] {
        assert!(findings.contains(code), "{findings}");
    }
    assert!(!p.config.mcp.contains_key("local"));
    assert!(cedr_sync::apply(d.path(), &p, false).unwrap());
    assert!(
        fs::read_to_string(d.path().join("AGENTS.md"))
            .unwrap()
            .contains("Organization instructions")
    );
    let mut v = org(d.path());
    v["instructions"] = json!("changed");
    fs::write(
        d.path().join(".cedr/org-rules.json"),
        serde_json::to_vec(&v).unwrap(),
    )
    .unwrap();
    assert!(cedr_sync::plan(d.path()).is_err());
}
#[test]
fn dry_run_writes_nothing_and_cli_check_formats_findings() {
    let d = fixture();
    let out = binary()
        .args(["sync", "--dry-run"])
        .arg(d.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("@@"));
    assert!(!d.path().join("AGENTS.md").exists());
    let out = binary()
        .args(["sync", "check", "--format", "json"])
        .arg(d.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(!v["findings"].as_array().unwrap().is_empty());
    let out = run(d.path(), &["sync"]);
    assert!(out.status.success());
}
#[cfg(unix)]
#[test]
fn refuses_symlinks_in_sources_and_destinations() {
    use std::os::unix::fs::symlink;
    let d = fixture();
    symlink("/tmp", d.path().join(".claude")).unwrap();
    assert!(cedr_sync::plan(d.path()).is_err());
    let d = fixture();
    symlink("/tmp", d.path().join(".cedr/skills/review/link")).unwrap();
    assert!(cedr_sync::plan(d.path()).is_err());
}

/// A single local request, recording headers privately and asserting only nonsecret fields.
fn mock(status: u16, body: Value) -> (String, std::thread::JoinHandle<Value>) {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut bytes = vec![];
        let mut buf = [0; 4096];
        let mut end = None;
        let mut length = 0;
        loop {
            let n = socket.read(&mut buf).unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&buf[..n]);
            if end.is_none()
                && let Some(i) = bytes.windows(4).position(|b| b == b"\r\n\r\n")
            {
                end = Some(i + 4);
                let headers = String::from_utf8_lossy(&bytes[..i]);
                length = headers
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|s| s.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
            }
            if end.is_some_and(|i| bytes.len() >= i + length) {
                break;
            }
        }
        let start = String::from_utf8_lossy(&bytes)
            .lines()
            .next()
            .unwrap()
            .to_string();
        let value = if length == 0 {
            json!({})
        } else {
            serde_json::from_slice(&bytes[end.unwrap()..end.unwrap() + length]).unwrap()
        };
        let text = body.to_string();
        write!(socket,"HTTP/1.1 {status} reply\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{text}",text.len()).unwrap();
        json!({"request":start,"body":value})
    });
    (url, task)
}
fn online(root: &Path, url: &str, sub: &str) -> Output {
    let config = root.join("routes.toml");
    fs::write(
        &config,
        format!("version=1\n[sync]\norg='org-fixture'\nurl={url:?}\n"),
    )
    .unwrap();
    binary()
        .args(["sync", sub])
        .arg(root)
        .arg("--config")
        .arg(config)
        .env("CEDR_API_KEY", "test-key")
        .output()
        .unwrap()
}
#[test]
fn pull_handles_200_404_and_403_and_preserves_rules_on_failure() {
    let d = fixture();
    let policy = org(d.path());
    let (url, task) = mock(200, policy.clone());
    let out = online(d.path(), &url, "pull");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        task.join().unwrap()["request"],
        "GET /v1/sync/rules?org=org-fixture HTTP/1.1"
    );
    let before = fs::read(d.path().join(".cedr/org-rules.json")).unwrap();
    let (url, task) = mock(403, json!({"error":"plan_required"}));
    let out = online(d.path(), &url, "pull");
    assert!(out.status.success());
    task.join().unwrap();
    assert_eq!(
        before,
        fs::read(d.path().join(".cedr/org-rules.json")).unwrap()
    );
    let (url, task) = mock(403, json!({"error":"not_a_member"}));
    let out = online(d.path(), &url, "pull");
    assert_eq!(out.status.code(), Some(2));
    task.join().unwrap();
    assert_eq!(
        before,
        fs::read(d.path().join(".cedr/org-rules.json")).unwrap()
    );
    let (url, task) = mock(404, json!({"error":"no_rules"}));
    let out = online(d.path(), &url, "pull");
    assert!(out.status.success());
    task.join().unwrap();
    assert!(!d.path().join(".cedr/org-rules.json").exists());
}
#[test]
fn sync_push_has_exact_body_fields_and_newer_policy_hint() {
    let d = fixture();
    org(d.path());
    let p = cedr_sync::plan(d.path()).unwrap();
    cedr_sync::apply(d.path(), &p, false).unwrap();
    let (url, task) = mock(200, json!({"ok":true,"rules":{"version":8}}));
    let out = online(d.path(), &url, "push");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .contains("org rules v8 are available: run cedr sync pull")
    );
    let request = task.join().unwrap();
    assert_eq!(request["request"], "PUT /v1/sync/repo HTTP/1.1");
    let body = &request["body"];
    let mut keys: Vec<_> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        vec![
            "at", "cli", "commit", "counts", "files", "findings", "org", "repo", "rules", "targets"
        ]
    );
    assert_eq!(body["rules"]["version"], 7);
    assert!(
        body["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["state"] == "ok")
    );
    assert!(!body.to_string().contains("Organization instructions"));
    assert!(!body.to_string().contains("Bearer"));
}
#[test]
fn strict_sources_and_skill_size_fail_without_echoing_secret_values() {
    for text in [
        "version=2\ntargets=['agents']",
        "version=1\ntargets=[]",
        "version=1\ntargets=['agents','agents']",
        "version=1\ntargets=['unknown']",
        "version=1\ntargets=['agents']\nunknown='private-value'",
        "version=1\ntargets=['agents']\n[mcp.local]\ncommand='tool'\nurl='https://example.com'",
        "version=1\ntargets=['agents']\n[mcp.local]\ncommand='tool'\nenv={TOKEN='sk-private-value'}",
    ] {
        let e = cedr_sync::config::Config::parse(text).unwrap_err();
        assert!(!e.contains("private-value"));
    }
    let d = fixture();
    fs::write(
        d.path().join(".cedr/skills/review/large.bin"),
        vec![0; 1024 * 1024 + 1],
    )
    .unwrap();
    assert!(cedr_sync::plan(d.path()).is_err());
}
#[test]
fn copies_empty_and_binary_files_and_reports_binary_edits() {
    let d = fixture();
    let file = d.path().join(".cedr/skills/review/data.bin");
    fs::write(&file, [0xff, 0xfe]).unwrap();
    fs::write(d.path().join(".cedr/skills/review/empty"), []).unwrap();
    let p = cedr_sync::plan(d.path()).unwrap();
    assert!(cedr_sync::apply(d.path(), &p, false).unwrap());
    assert!(cedr_sync::check(d.path()).is_empty());
    fs::write(file, [0xfe, 0xff]).unwrap();
    let p = cedr_sync::plan(d.path()).unwrap();
    assert!(cedr_sync::apply(d.path(), &p, false).unwrap());
    assert_eq!(
        fs::read(d.path().join(".agents/skills/review/data.bin")).unwrap(),
        [0xfe, 0xff]
    );
}
#[test]
fn diffs_never_print_url_queries() {
    let d = fixture();
    let file = d.path().join(".cedr/sync.toml");
    let text = fs::read_to_string(&file).unwrap().replace(
        "https://example.com/mcp",
        "https://example.com/mcp?token=private-query",
    );
    fs::write(file, text).unwrap();
    fs::write(
        d.path().join(".cedr/rules/10-style.md"),
        "See https://example.com/docs?token=private-query\n",
    )
    .unwrap();
    let p = cedr_sync::plan(d.path()).unwrap();
    assert!(p.files.iter().all(|f| !f.diff.contains("private-query")));
}
#[test]
fn import_reports_mixed_native_execpolicy_entries() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join(".codex/rules")).unwrap();
    fs::write(d.path().join(".codex/rules/cedr.rules"),"prefix_rule(pattern = [\"git\",\"status\"], decision = \"allow\")\nprefix_rule(pattern = [\"git\",\"push\"], decision = \"prompt\")\n").unwrap();
    let notes = cedr_sync::import::init(d.path(), None).unwrap();
    assert!(
        notes
            .iter()
            .any(|s| s.contains("execpolicy rules: no translation"))
    );
    assert!(
        cedr_sync::load_config(d.path())
            .unwrap()
            .permissions
            .allow
            .contains(&"shell:git status".into())
    );
}
#[test]
fn a_repo_without_permissions_or_hooks_gets_no_empty_settings_files() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join(".cedr/rules")).unwrap();
    fs::write(d.path().join(".cedr/rules/10-tests.md"), "Run the tests.\n").unwrap();
    fs::write(
        d.path().join(".cedr/sync.toml"),
        "version = 1\ntargets = [\"agents\", \"claude\", \"cursor\", \"codex\"]\n\n[mcp.docs]\nurl = \"https://mcp.example.com/mcp\"\n",
    )
    .unwrap();
    let out = run(d.path(), &["sync"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for absent in [
        ".claude/settings.json",
        ".cursor/cli.json",
        ".cursor/hooks.json",
        ".codex/hooks.json",
        ".codex/rules/cedr.rules",
    ] {
        assert!(
            !d.path().join(absent).exists(),
            "{absent} was written with nothing in it"
        );
    }
    assert!(d.path().join(".mcp.json").exists());
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(!printed.contains("not supported by agents"), "{printed}");
    assert!(run(d.path(), &["sync", "check"]).status.success());
}
#[test]
fn servers_with_only_the_agents_target_are_reported_once() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join(".cedr")).unwrap();
    fs::write(
        d.path().join(".cedr/sync.toml"),
        "version = 1\ntargets = [\"agents\"]\n\n[mcp.docs]\nurl = \"https://mcp.example.com/mcp\"\n",
    )
    .unwrap();
    let out = run(d.path(), &["sync"]);
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(all.matches("reach no agent").count(), 1, "{all}");
}
/// A repo that writes for Grok and for agents whose files Grok also reads.
fn grok_repo(targets: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join(".cedr/rules")).unwrap();
    fs::write(
        d.path().join(".cedr/sync.toml"),
        format!(
            r#"version = 1
targets = [{targets}]
[mcp.local]
command = "npx"
args = ["-y", "example-mcp@1.2.3"]
env = {{ API_KEY = "${{API_KEY}}" }}
[mcp.docs]
url = "https://example.com/mcp"
headers = {{ Authorization = "Bearer ${{DOCS_TOKEN}}" }}
[permissions]
allow = ["fetch:example.com", "mcp:docs", "mcp:local/ping", "read:src/**", "shell:*", "shell:npm test"]
deny = ["edit:private/**", "read:.env", "shell:rm -rf"]
[[hooks]]
event = "before-shell"
command = "bin/check.sh"
[[hooks]]
event = "after-edit"
command = "npm run format"
"#
        ),
    )
    .unwrap();
    for (name, text) in [
        ("10-scoped", "---\npaths: [\"src/**\"]\n---\nScoped.\n"),
        (
            "20-claude",
            "---\nagents: [\"claude\"]\n---\nClaude only.\n",
        ),
    ] {
        fs::write(d.path().join(format!(".cedr/rules/{name}.md")), text).unwrap();
    }
    d
}
#[test]
fn grok_gets_each_rule_once_and_is_told_what_else_it_reads() {
    let d = grok_repo(r#""agents", "claude", "cursor", "grok""#);
    for (name, text) in [
        (
            "30-both",
            "---\nagents: [\"claude\", \"grok\"]\n---\nBoth.\n",
        ),
        ("40-grok", "---\nagents: [\"grok\"]\n---\nGrok only.\n"),
        (
            "50-grok-scoped",
            "---\nagents: [\"grok\"]\npaths: [\"a/**\", \"b/**\"]\n---\nScoped to grok.\n",
        ),
    ] {
        fs::write(d.path().join(format!(".cedr/rules/{name}.md")), text).unwrap();
    }
    let p = cedr_sync::plan(d.path()).unwrap();
    cedr_sync::apply(d.path(), &p, false).unwrap();
    let exists = |path: &str| d.path().join(path).exists();
    // Grok always reads CLAUDE.md, so a second copy under .grok/rules would load the rule twice.
    assert!(
        fs::read_to_string(d.path().join("CLAUDE.md"))
            .unwrap()
            .contains("Both.")
    );
    assert!(!exists(".grok/rules/30-both.md"));
    assert!(exists(".grok/rules/40-grok.md"));
    assert!(
        fs::read_to_string(d.path().join(".grok/rules/50-grok-scoped.md"))
            .unwrap()
            .contains("## When working in a/**, b/**\n\nScoped to grok.")
    );
    // Grok reads `*.md` in `.cursor/rules/`, so Cursor's `.mdc` files must stay out of its way.
    assert!(!exists(".cursor/rules/10-scoped.md") && exists(".cursor/rules/10-scoped.mdc"));
    let noted = |text: &str| p.notes.iter().any(|n| n.contains(text));
    assert!(noted(
        "rule 10-scoped: Grok also loads .claude/rules/10-scoped.md"
    ));
    assert!(noted("rule 20-claude: Grok also reads CLAUDE.md"));
    assert!(!noted("rule 30-both"));
    assert!(noted("grok --trust"));
    // Without a claude target there is nothing to warn about, and the rule has its own file.
    let solo = grok_repo(r#""agents", "grok""#);
    fs::remove_file(solo.path().join(".cedr/rules/20-claude.md")).unwrap();
    let p = cedr_sync::plan(solo.path()).unwrap();
    assert!(
        !p.notes.iter().any(|n| n.starts_with("rule ")),
        "{:?}",
        p.notes
    );
}
#[test]
fn grok_files_survive_an_import_with_nothing_lost_and_a_path_hook_still_reaches_the_repo_root() {
    let d = grok_repo(r#""agents", "grok""#);
    fs::remove_file(d.path().join(".cedr/rules/20-claude.md")).unwrap();
    let before = cedr_sync::load_config(d.path()).unwrap();
    let p = cedr_sync::plan(d.path()).unwrap();
    cedr_sync::apply(d.path(), &p, false).unwrap();
    let hooks: Value =
        serde_json::from_slice(&fs::read(d.path().join(".grok/hooks/cedr.json")).unwrap()).unwrap();
    assert_eq!(
        hooks["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        "../../bin/check.sh"
    );
    assert_eq!(
        hooks["hooks"]["PostToolUse"][0]["hooks"][0]["command"],
        "npm run format"
    );
    let config: toml::Value =
        toml::from_str(&fs::read_to_string(d.path().join(".grok/config.toml")).unwrap()).unwrap();
    assert_eq!(
        config["mcp_servers"]["docs"]["headers"]["Authorization"].as_str(),
        Some("Bearer ${DOCS_TOKEN}")
    );
    fs::remove_dir_all(d.path().join(".cedr")).unwrap();
    fs::remove_file(d.path().join("AGENTS.md")).unwrap();
    cedr_sync::import::init(d.path(), None).unwrap();
    let after = cedr_sync::load_config(d.path()).unwrap();
    assert!(after.targets.iter().any(|t| t == "grok"));
    assert_eq!(after.permissions.allow, before.permissions.allow);
    assert_eq!(after.permissions.deny, before.permissions.deny);
    assert_eq!(after.mcp["local"].env["API_KEY"], "${API_KEY}");
    assert_eq!(
        after.mcp["docs"].headers["Authorization"],
        "Bearer ${DOCS_TOKEN}"
    );
    let commands: Vec<_> = after
        .hooks
        .iter()
        .map(|h| (h.event.as_str(), h.command.as_str()))
        .collect();
    assert_eq!(
        commands,
        [
            ("before-shell", "bin/check.sh"),
            ("after-edit", "npm run format")
        ]
    );
}
#[test]
fn grok_import_reports_rules_it_cannot_translate() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join(".grok/rules")).unwrap();
    fs::write(d.path().join(".grok/rules/mine.md"), "Be brief.\n").unwrap();
    fs::write(
        d.path().join(".grok/config.toml"),
        "[permission]\nallow = [\"Bash(git *)\"]\nask = [\"Edit(a)\"]\nrules = [{ action = \"ask\", tool = \"read\", pattern = \"x\" }, { action = \"allow\", tool = \"grep\" }]\n",
    )
    .unwrap();
    let notes = cedr_sync::import::init(d.path(), None).unwrap();
    assert_eq!(
        notes,
        [
            ".grok/config.toml: permission.ask: no translation",
            ".grok/config.toml: permission.rules: no translation",
            ".grok/config.toml: permission.rules: no translation",
        ]
    );
    let c = cedr_sync::load_config(d.path()).unwrap();
    assert_eq!(c.permissions.allow, ["shell:git"]);
    assert!(c.targets.iter().any(|t| t == "grok"));
    let rule = fs::read_to_string(d.path().join(".cedr/rules/50-grok-mine.md")).unwrap();
    assert!(rule.contains("Be brief.") && rule.contains("grok"));
}
#[test]
fn a_grok_hook_with_arguments_keeps_its_path_through_an_import() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join(".grok/hooks")).unwrap();
    fs::write(
        d.path().join(".grok/hooks/mine.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"../../bin/a.sh --fast"},{"type":"command","command":"../../bin/b.sh"}]}]}}"#,
    )
    .unwrap();
    cedr_sync::import::init(d.path(), None).unwrap();
    let commands: Vec<_> = cedr_sync::load_config(d.path())
        .unwrap()
        .hooks
        .into_iter()
        .map(|h| h.command)
        .collect();
    assert_eq!(commands, ["../../bin/a.sh --fast", "bin/b.sh"]);
}
#[test]
fn a_server_grok_cannot_namespace_is_left_out_and_named() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join(".cedr")).unwrap();
    fs::write(
        d.path().join(".cedr/sync.toml"),
        "version = 1\ntargets = [\"grok\"]\n[mcp.ok-name]\nurl = \"https://a.example\"\n[mcp.1digit]\nurl = \"https://b.example\"\n[mcp.has__two]\nurl = \"https://c.example\"\n",
    )
    .unwrap();
    let p = cedr_sync::plan(d.path()).unwrap();
    cedr_sync::apply(d.path(), &p, false).unwrap();
    let config = fs::read_to_string(d.path().join(".grok/config.toml")).unwrap();
    assert!(
        config.contains("ok-name") && !config.contains("1digit") && !config.contains("has__two")
    );
    assert!(
        p.notes
            .iter()
            .any(|n| n == "mcp.1digit: not supported by grok")
    );
}
#[cfg(unix)]
#[test]
fn a_claude_or_gemini_link_to_agents_md_is_imported_once_and_left_alone() {
    use std::os::unix::fs::symlink;
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::write(r.join("AGENTS.md"), "Shared instructions.\n").unwrap();
    symlink("AGENTS.md", r.join("CLAUDE.md")).unwrap();
    symlink("./AGENTS.md", r.join("GEMINI.md")).unwrap();
    let o = binary().args(["sync", "init"]).arg(r).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let c = cedr_sync::load_config(r).unwrap();
    assert_eq!(c.targets, ["agents", "claude", "gemini"]);
    let rules: Vec<_> = fs::read_dir(r.join(".cedr/rules"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(rules, ["10-agents.md"], "the links add no duplicate rules");
    let links = || {
        (
            fs::read_link(r.join("CLAUDE.md")).unwrap(),
            fs::read_link(r.join("GEMINI.md")).unwrap(),
        )
    };
    let before = links();
    for args in [&["sync"][..], &["sync", "check"]] {
        let o = run(r, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    assert_eq!(links(), before);
    assert!(
        fs::read_to_string(r.join("AGENTS.md"))
            .unwrap()
            .contains("Shared instructions.")
    );
    // A rule only Claude reads needs a CLAUDE.md of its own: refuse, and say how to convert.
    fs::write(
        r.join(".cedr/rules/20-claude.md"),
        "---\nagents: [claude]\n---\nClaude only.\n",
    )
    .unwrap();
    let o = run(r, &["sync"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains(
            "CLAUDE.md is a link to AGENTS.md, but rules scoped to claude need a CLAUDE.md of their own; remove the link (rm CLAUDE.md) and run cedr sync"
        ),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(run(r, &["sync", "check"]).status.code(), Some(1));
    assert_eq!(links(), before);
}

#[cfg(unix)]
#[test]
fn other_instruction_links_are_refused_with_a_way_out() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("AGENTS.md"), "Elsewhere.\n").unwrap();
    type Setup = fn(&Path, &Path);
    let cases: [(&str, Setup); 4] = [
        ("outside", |r, o| {
            fs::write(r.join("AGENTS.md"), "Here.\n").unwrap();
            symlink(o.join("AGENTS.md"), r.join("CLAUDE.md")).unwrap();
        }),
        ("dangling", |r, _| {
            symlink("AGENTS.md", r.join("CLAUDE.md")).unwrap()
        }),
        ("chained", |r, _| {
            fs::write(r.join("AGENTS.md"), "Here.\n").unwrap();
            symlink("AGENTS.md", r.join("GEMINI.md")).unwrap();
            symlink("GEMINI.md", r.join("CLAUDE.md")).unwrap();
        }),
        ("linked AGENTS.md", |r, _| {
            fs::write(r.join("RULES.md"), "Here.\n").unwrap();
            symlink("RULES.md", r.join("AGENTS.md")).unwrap();
            symlink("AGENTS.md", r.join("CLAUDE.md")).unwrap();
        }),
    ];
    for (name, setup) in cases {
        let d = tempfile::tempdir().unwrap();
        setup(d.path(), outside.path());
        let o = binary()
            .args(["sync", "init"])
            .arg(d.path())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{name}: {err}");
        assert!(err.contains("symlink refused"), "{name}: {err}");
        assert!(
            err.contains("replace it with a regular file"),
            "{name}: {err}"
        );
        assert!(!d.path().join(".cedr").exists(), "{name}: nothing written");
    }
}
#[test]
fn claude_colon_star_permissions_import_as_plain_prefixes() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::create_dir_all(r.join(".claude")).unwrap();
    fs::write(
        r.join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Bash(git:*)","Bash(git commit:*)","Bash(ls *)","Bash(npm test)"],"deny":["Bash(rm:*)"]}}"#,
    )
    .unwrap();
    let targets = ["claude", "codex", "copilot", "opencode", "grok"];
    cedr_sync::import::init(r, Some(targets.map(String::from).to_vec())).unwrap();
    let c = cedr_sync::load_config(r).unwrap();
    assert_eq!(
        c.permissions.allow,
        [
            "shell:git",
            "shell:git commit",
            "shell:ls",
            "shell:npm test"
        ]
    );
    assert_eq!(c.permissions.deny, ["shell:rm"]);
    let p = cedr_sync::plan(r).unwrap();
    assert!(cedr_sync::apply(r, &p, true).unwrap());
    let read = |path: &str| fs::read_to_string(r.join(path)).unwrap();
    let claude: Value = serde_json::from_str(&read(".claude/settings.json")).unwrap();
    assert_eq!(
        claude["permissions"]["deny"],
        json!(["Bash(rm *)", "Bash(rm)"])
    );
    assert!(
        claude["permissions"]["allow"]
            .as_array()
            .unwrap()
            .contains(&json!("Bash(git *)"))
    );
    assert!(!read(".claude/settings.json").contains(":*"));
    let codex = read(".codex/rules/cedr.rules");
    assert!(
        codex.contains("prefix_rule(pattern = [\"git\"], decision = \"allow\")"),
        "{codex}"
    );
    assert!(
        codex.contains("prefix_rule(pattern = [\"rm\"], decision = \"forbidden\")"),
        "{codex}"
    );
    assert!(read(".vscode/settings.json").contains("\"rm\": false"));
    assert!(read("opencode.json").contains("\"rm *\": \"deny\""));
    assert!(read(".grok/config.toml").contains("pattern = \"rm *\""));
}

#[cfg(unix)]
#[test]
fn generated_instruction_files_can_become_shared_links() {
    use std::os::unix::fs::symlink;
    for (agent, path) in [("claude", "CLAUDE.md"), ("gemini", "GEMINI.md")] {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join(".cedr/rules")).unwrap();
        fs::write(
            r.join(".cedr/sync.toml"),
            format!("version=1\ntargets=['agents','{agent}']\n"),
        )
        .unwrap();
        fs::write(r.join(".cedr/rules/10-agents.md"), "Shared rules.\n").unwrap();
        let scoped = r.join(".cedr/rules/20-own.md");
        fs::write(
            &scoped,
            format!("---\nagents: [{agent}]\n---\nOwn rules.\n"),
        )
        .unwrap();
        assert!(cedr_sync::apply(r, &cedr_sync::plan(r).unwrap(), false).unwrap());
        fs::remove_file(scoped).unwrap();
        fs::remove_file(r.join(path)).unwrap();
        symlink("AGENTS.md", r.join(path)).unwrap();
        let before = cedr_sync::check(r);
        assert!(
            !before
                .findings
                .iter()
                .any(|f| f.rule == cedr_core::finding::Rule::Cs004),
            "{}",
            before.to_text()
        );
        assert!(cedr_sync::apply(r, &cedr_sync::plan(r).unwrap(), false).unwrap());
        assert!(cedr_sync::check(r).is_empty());
        assert_eq!(fs::read_link(r.join(path)).unwrap(), Path::new("AGENTS.md"));
        let lock: Value =
            serde_json::from_slice(&fs::read(r.join(".cedr/sync.lock")).unwrap()).unwrap();
        assert!(lock["files"].get(path).is_none());
    }
}

#[cfg(unix)]
#[test]
fn sync_preserves_modes_and_new_files_follow_the_child_umask() {
    use std::os::unix::{fs::PermissionsExt, process::CommandExt};
    let d = fixture();
    let r = d.path();
    fs::write(r.join("AGENTS.md"), "old rules\n").unwrap();
    fs::set_permissions(r.join("AGENTS.md"), fs::Permissions::from_mode(0o640)).unwrap();
    for mask in [0o022, 0o077] {
        let settings = r.join(".claude/settings.json");
        if settings.exists() {
            fs::remove_file(&settings).unwrap();
        }
        let mut command = binary();
        command
            .args(["sync", "--force"])
            .arg(r)
            .env("CEDR_TELEMETRY", "0")
            .env("CEDR_NO_AUTO_UPDATE", "1");
        // Set the mask only in the child: changing it in the test process would race other tests.
        unsafe {
            command.pre_exec(move || {
                libc::umask(mask);
                Ok(())
            });
        }
        let out = command.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            fs::metadata(r.join("AGENTS.md"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o640
        );
        assert_eq!(
            fs::metadata(settings).unwrap().permissions().mode() & 0o777,
            0o666 & !mask
        );
    }
}
#[cfg(unix)]
#[test]
fn install_hook_stops_drifted_commits_and_keeps_other_hooks() {
    let d = fixture();
    let root = d.path();
    let bin = Path::new(env!("CARGO_BIN_EXE_cedr")).parent().unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let git = |args: &[&str]| {
        Command::new("git")
            .current_dir(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .env("PATH", &path)
            .env("HOME", root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("XDG_CONFIG_HOME")
            .output()
            .unwrap()
    };
    let hook = |args: &[&str]| {
        binary()
            .args(["sync", "install-hook"])
            .args(args)
            .arg(root)
            .env("HOME", root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("XDG_CONFIG_HOME")
            .output()
            .unwrap()
    };
    assert_eq!(hook(&[]).status.code(), Some(2), "not a git repository");
    assert!(git(&["init", "-q"]).status.success());
    assert!(run(root, &["sync"]).status.success());
    assert!(hook(&[]).status.success());
    assert!(String::from_utf8_lossy(&hook(&[]).stdout).starts_with("already installed"));

    git(&["add", "-A"]);
    let commit = git(&["commit", "-qm", "clean"]);
    assert!(commit.status.success(), "{commit:?}");
    fs::write(root.join("AGENTS.md"), "edited by hand\n").unwrap();
    assert!(!git(&["commit", "-qam", "drifted"]).status.success());
    assert!(hook(&["--remove"]).status.success());
    assert!(git(&["commit", "-qam", "drifted"]).status.success());

    let file = root.join(".git/hooks/pre-commit");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "#!/bin/sh\nmake lint\n").unwrap();
    for args in [&[][..], &["--remove"]] {
        assert_eq!(hook(args).status.code(), Some(1));
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), "#!/bin/sh\nmake lint\n");
    fs::remove_file(&file).unwrap();
    git(&["config", "core.hooksPath", ".husky"]);
    assert_eq!(hook(&[]).status.code(), Some(1));
    assert!(!root.join(".husky").exists());
}

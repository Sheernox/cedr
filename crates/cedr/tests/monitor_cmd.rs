//! Monitor subprocesses use isolated synthetic homes and never need network access.
mod common;
use std::process::Command;
#[test]
fn empty_sources_and_json_report() {
    let d = tempfile::tempdir().unwrap();
    for args in [
        vec!["monitor", "sources", "--format", "json"],
        vec!["monitor", "--since", "7d", "--format", "json"],
        vec!["monitor", "report", "--by", "day", "--format", "json"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_cedr"))
            .args(&args)
            .env("HOME", d.path())
            .env("XDG_STATE_HOME", d.path().join("state"))
            .env("XDG_CONFIG_HOME", d.path().join("config"))
            .env("XDG_DATA_HOME", d.path().join("data"))
            .env("CLAUDE_CONFIG_DIR", d.path().join("claude"))
            .env("CODEX_HOME", d.path().join("codex"))
            .env("COPILOT_HOME", d.path().join("copilot"))
            .env("OPENCODE_DB", d.path().join("missing.db"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        if args[1] == "sources" {
            assert!(
                v.as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["harness"] == "cursor" && r["state"] == "unsupported")
            );
        } else {
            assert!(v["groups"].as_array().unwrap().is_empty());
        }
    }
}
#[test]
fn text_reports_name_only_harnesses_whose_coverage_is_incomplete() {
    let d = tempfile::tempdir().unwrap();
    let copilot = d.path().join("copilot/session-state/open");
    std::fs::create_dir_all(&copilot).unwrap();
    std::fs::write(
        copilot.join("events.jsonl"),
        r#"{"type": "session.start", "timestamp": "2026-10-30T10:00:00Z", "data": {"sessionId": "open", "context": {"cwd": "/work/project"}}}
"#,
    )
    .unwrap();
    let claude = d.path().join("claude/projects/p");
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/monitor/claude.jsonl"
        ),
        claude.join("s.jsonl"),
    )
    .unwrap();
    let report = |format: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_cedr"))
            .args(["monitor", "--since", "2026-10-01", "--format", format])
            .env("HOME", d.path())
            .env("XDG_STATE_HOME", d.path().join("state"))
            .env("XDG_CONFIG_HOME", d.path().join("config"))
            .env("XDG_DATA_HOME", d.path().join("data"))
            .env("CLAUDE_CONFIG_DIR", d.path().join("claude"))
            .env("CODEX_HOME", d.path().join("codex"))
            .env("COPILOT_HOME", d.path().join("copilot"))
            .env("OPENCODE_DB", d.path().join("missing.db"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let text = report("text");
    assert!(
        text.contains("Coverage copilot: 0 sessions with usage, 1 without final usage\n"),
        "{text}"
    );
    assert!(!text.contains("Coverage claude"), "{text}");
    let json: serde_json::Value = serde_json::from_str(&report("json")).unwrap();
    assert_eq!(json["coverage"]["copilot"]["unfinished"], 1);
    assert_eq!(json["coverage"]["claude"]["complete"], true);
}
#[test]
fn a_push_with_nowhere_to_send_fails_before_reading_any_log() {
    let d = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_cedr"))
        .args(["monitor", "push", "--quiet"])
        .current_dir(d.path())
        .env("HOME", d.path())
        .env("XDG_STATE_HOME", d.path().join("state"))
        .env("XDG_CONFIG_HOME", d.path().join("config"))
        .env("XDG_DATA_HOME", d.path().join("data"))
        .env_remove("CEDR_API_KEY")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no organization"));
    assert!(
        !d.path().join("state/cedr/monitor.sqlite").exists(),
        "collected logs before finding there was nowhere to send them"
    );
}
#[test]
fn a_dry_run_needs_a_destination_but_no_key_and_saves_nothing() {
    let d = tempfile::tempdir().unwrap();
    let cedr = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cedr"))
            .args(args)
            .current_dir(d.path())
            .env("HOME", d.path())
            .env("XDG_STATE_HOME", d.path().join("state"))
            .env("XDG_CONFIG_HOME", d.path().join("config"))
            .env("XDG_DATA_HOME", d.path().join("data"))
            .env("CLAUDE_CONFIG_DIR", d.path().join("claude"))
            .env("CODEX_HOME", d.path().join("codex"))
            .env("COPILOT_HOME", d.path().join("copilot"))
            .env("OPENCODE_DB", d.path().join("missing.db"))
            .env_remove("CEDR_API_KEY")
            .output()
            .unwrap()
    };
    let nowhere = cedr(&["monitor", "push", "--dry-run"]);
    assert_eq!(nowhere.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&nowhere.stderr).contains("no organization"));

    let out = cedr(&[
        "monitor",
        "push",
        "--dry-run",
        "--org",
        "acme",
        "--start",
        "now",
        "--format",
        "json",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["org"], "acme");
    assert_eq!(v["initial"], true);
    assert_eq!(v["start"]["source"], "flag");
    assert_eq!(v["rows"], 0);
    assert!(
        v["missing"][0].as_str().unwrap().contains("no API key"),
        "{v}"
    );

    let text = cedr(&["monitor", "push", "--dry-run", "--org", "acme"]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("nothing sent, nothing saved"), "{text}");
    assert!(
        text.contains("everything in the store (the default, since no start was chosen)"),
        "{text}"
    );
    for saved in ["monitor-push.json", "monitor-start.json"] {
        assert!(!d.path().join("state/cedr").join(saved).exists(), "{saved}");
    }
}
#[test]
fn limits_include_claude_codes_usage_cache_without_a_status_line() {
    let d = tempfile::tempdir().unwrap();
    let claude = d.path().join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    let now = chrono::Utc::now();
    let cache = serde_json::json!({"oauthAccount": {"accountUuid": "acct-a"}, "cachedUsageUtilization": {
        "accountUuid": "acct-a", "fetchedAtMs": now.timestamp_millis(), "utilization": {
        "five_hour": {"utilization": 39, "resets_at": (now + chrono::Duration::hours(3)).to_rfc3339()}}}});
    std::fs::write(claude.join(".claude.json"), cache.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_cedr"))
        .args(["monitor", "limits", "--format", "json"])
        .env("HOME", d.path())
        .env("PATH", "")
        .env("XDG_STATE_HOME", d.path().join("state"))
        .env("XDG_CONFIG_HOME", d.path().join("config"))
        .env("XDG_DATA_HOME", d.path().join("data"))
        .env("CLAUDE_CONFIG_DIR", &claude)
        // T3 Code's caches would supply Claude first; HOME holds none.
        .env_remove("T3CODE_HOME")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.to_string().contains(r#""harness":"claude""#), "{v}");
    assert!(v.to_string().contains(r#""percent":39.0"#), "{v}");
}

#[test]
fn limits_text_rounds_elapsed_share_but_json_keeps_number() {
    let scratch = common::Scratch::new(20.0, 40.0);
    let db =
        cedr_monitor::store::Store::open(&scratch.dir.path().join("state/cedr/monitor.sqlite"))
            .unwrap();
    let now = chrono::Utc::now();
    db.db.execute("INSERT INTO readings(harness,window,at,data) VALUES(?1,?2,?3,?4)", [
        "test".to_string(), "window".to_string(), now.to_rfc3339(), serde_json::json!({"harness":"test","window":"window","percent":4,"windowMinutes":300,"resetsAt":(now + chrono::Duration::minutes(207)).to_rfc3339()}).to_string()
    ]).unwrap();
    let run = |format| {
        scratch
            .command(&["monitor", "limits", "--format", format])
            .env("HOME", scratch.dir.path())
            .env("CODEX_HOME", scratch.dir.path().join("codex"))
            .env("COPILOT_HOME", scratch.dir.path().join("copilot"))
            .env("GROK_HOME", scratch.dir.path().join("grok"))
            .env("OPENCODE_DB", scratch.dir.path().join("missing.db"))
            .env("PATH", scratch.dir.path().join("empty-bin"))
            .output()
            .unwrap()
    };
    let text = run("text");
    assert!(
        text.status.success(),
        "{}",
        String::from_utf8_lossy(&text.stderr)
    );
    assert!(
        common::stdout(&text).contains("elapsed=31%"),
        "{}",
        common::stdout(&text)
    );
    let out = run("json");
    assert!(out.status.success());
    let rows: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["harness"] == "test")
        .unwrap();
    assert!((row["elapsedShare"].as_f64().unwrap() - 0.31).abs() < 0.001);
    assert!(row["runsOutAt"].is_null());
}

#[test]
fn limits_read_t3_code_first_including_antigravity() {
    let d = tempfile::tempdir().unwrap();
    let now = chrono::Utc::now();
    let later = (now + chrono::Duration::hours(3)).to_rfc3339();
    let claude = d.path().join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    let cache = serde_json::json!({"oauthAccount": {"accountUuid": "acct-a"}, "cachedUsageUtilization": {
        "accountUuid": "acct-a", "fetchedAtMs": now.timestamp_millis(), "utilization": {
        "five_hour": {"utilization": 39, "resets_at": later}}}});
    std::fs::write(claude.join(".claude.json"), cache.to_string()).unwrap();
    let caches = d.path().join(".t3/caches");
    std::fs::create_dir_all(&caches).unwrap();
    for (instance, id, percent) in [
        ("claudeAgent", "five_hour", 8),
        ("antigravity", "gemini-weekly", 17),
    ] {
        let doc = serde_json::json!({"driver": instance, "enabled": true, "usageLimits": {
            "checkedAt": now.to_rfc3339(), "windows": [
                {"id": id, "kind": "session", "usedPercent": percent, "resetsAt": later, "windowDurationMins": 300}]}});
        std::fs::write(caches.join(format!("{instance}.json")), doc.to_string()).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_cedr"))
        .args(["monitor", "limits", "--format", "json"])
        .env("HOME", d.path())
        .env("PATH", "")
        .env("XDG_STATE_HOME", d.path().join("state"))
        .env("XDG_CONFIG_HOME", d.path().join("config"))
        .env("XDG_DATA_HOME", d.path().join("data"))
        .env("CLAUDE_CONFIG_DIR", &claude)
        .env_remove("T3CODE_HOME")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows: Vec<(&str, &str, f64)> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["harness"].as_str().unwrap(),
                r["window"].as_str().unwrap(),
                r["percent"].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("antigravity", "gemini-weekly", 17.0),
            ("claude", "five_hour", 8.0)
        ]
    );
}

#[test]
fn limits_read_every_plan_the_routes_name_as_its_own_harness() {
    let d = tempfile::tempdir().unwrap();
    let now = chrono::Utc::now();
    let later = (now + chrono::Duration::hours(3)).to_rfc3339();
    let caches = d.path().join(".t3/caches");
    std::fs::create_dir_all(&caches).unwrap();
    for (instance, percent) in [("claudeAgent", 8), ("claudeAgent_work", 21)] {
        let doc = serde_json::json!({"driver": "claudeAgent", "enabled": true, "usageLimits": {
            "checkedAt": now.to_rfc3339(), "windows": [
                {"id": "five_hour", "kind": "session", "usedPercent": percent, "resetsAt": later, "windowDurationMins": 300}]}});
        std::fs::write(caches.join(format!("{instance}.json")), doc.to_string()).unwrap();
    }
    // A third account outside T3 Code, read from its own Claude config directory.
    let home_dir = d.path().join("claude-home");
    std::fs::create_dir_all(&home_dir).unwrap();
    let cache = serde_json::json!({"oauthAccount": {"accountUuid": "acct-h"}, "cachedUsageUtilization": {
        "accountUuid": "acct-h", "fetchedAtMs": now.timestamp_millis(), "utilization": {
        "five_hour": {"utilization": 33, "resets_at": later}}}});
    std::fs::write(home_dir.join(".claude.json"), cache.to_string()).unwrap();
    let config = d.path().join("config/cedr");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("routes.toml"),
        format!(
            "version = 1\n[harnesses.claude]\n[harnesses.claude_work]\nt3 = \"claudeAgent_work\"\n[harnesses.claude_home]\n[[readings]]\nkind = \"t3\"\n[[readings]]\nkind = \"claude-statusline\"\nharness = \"claude_home\"\nconfig_dir = {:?}\n",
            home_dir.display().to_string()
        ),
    )
    .unwrap();
    let run = |state: &str| -> Vec<(String, f64)> {
        let out = Command::new(env!("CARGO_BIN_EXE_cedr"))
            .args(["monitor", "limits", "--format", "json"])
            .env("HOME", d.path())
            .env("PATH", "")
            .env("XDG_STATE_HOME", d.path().join(state))
            .env("XDG_CONFIG_HOME", d.path().join("config"))
            .env("XDG_DATA_HOME", d.path().join("data"))
            .env_remove("CEDR_ROUTES")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("T3CODE_HOME")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .map(|r| {
                assert_ne!(r["outlook"], "unknown", "{r}");
                (
                    r["harness"].as_str().unwrap().to_string(),
                    r["percent"].as_f64().unwrap(),
                )
            })
            .collect()
    };
    let expect = |claude: f64| {
        vec![
            ("claude".to_string(), claude),
            ("claude_home".to_string(), 33.0),
            ("claude_work".to_string(), 21.0),
        ]
    };
    assert_eq!(run("state"), expect(8.0));
    // Without T3 Code's reading, the default plan still comes from the cache this process sees.
    std::fs::remove_file(caches.join("claudeAgent.json")).unwrap();
    let own = cache
        .to_string()
        .replace("acct-h", "acct-p")
        .replace(":33", ":44");
    std::fs::write(d.path().join(".claude.json"), own).unwrap();
    assert_eq!(run("state-2"), expect(44.0));
}
#[test]
fn reports_price_with_the_fetched_table_and_cache_it() {
    use std::io::{Read, Write};
    let d = tempfile::tempdir().unwrap();
    let claude = d.path().join("claude/projects/p");
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/monitor/claude.jsonl"
        ),
        claude.join("s.jsonl"),
    )
    .unwrap();
    // One price row with every rate at 1000, so the fetched table visibly prices the report.
    let table = r#"{"version":1,"checked":"2999-01-01","models":[{"match":"claude-opus-5-5","input":1000,"output":1000,"cacheRead":1000,"cacheWrite5m":1000,"cacheWrite1h":1000}]}"#;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/prices.json", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = [0; 4096];
        let _ = s.read(&mut buf).unwrap();
        write!(
            s,
            "HTTP/1.1 200 OK\r\nETag: \"t1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{table}",
            table.len()
        )
        .unwrap();
    });
    let cedr = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_cedr"))
            .args(args)
            .env("HOME", d.path())
            .env("XDG_STATE_HOME", d.path().join("state"))
            .env("XDG_CACHE_HOME", d.path().join("cache"))
            .env("XDG_CONFIG_HOME", d.path().join("config"))
            .env("XDG_DATA_HOME", d.path().join("data"))
            .env("CLAUDE_CONFIG_DIR", d.path().join("claude"))
            .env("CODEX_HOME", d.path().join("codex"))
            .env("COPILOT_HOME", d.path().join("copilot"))
            .env("OPENCODE_DB", d.path().join("missing.db"))
            .env("CEDR_NO_PRICE_FETCH", "0")
            .env("CEDR_PRICES_URL", &url)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let report = || cedr(&["monitor", "--since", "2026-10-01", "--format", "json"]);
    let tokens = |v: &serde_json::Value| {
        [
            "input",
            "cacheWrite5m",
            "cacheWrite1h",
            "cacheRead",
            "output",
        ]
        .iter()
        .map(|k| v["totals"][k].as_i64().unwrap_or(0))
        .sum::<i64>() as f64
    };
    let v = report();
    server.join().unwrap();
    let cost = v["totals"]["costUsd"].as_f64().unwrap();
    assert!((cost - tokens(&v) / 1e6 * 1000.0).abs() < 1e-6, "{v}");
    let cache: serde_json::Value =
        serde_json::from_slice(&std::fs::read(d.path().join("cache/cedr/prices.json")).unwrap())
            .unwrap();
    assert_eq!(cache["etag"], "\"t1\"");
    // The cache is fresh, so the next report reads it without the server.
    assert_eq!(report()["totals"]["costUsd"].as_f64(), Some(cost));
    let doctor = cedr(&["doctor", "--format", "json"]);
    let check = doctor["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "monitor.prices")
        .unwrap();
    assert_eq!(check["state"], "ok");
    assert!(
        check["message"]
            .as_str()
            .unwrap()
            .starts_with("fetched table checked 2999-01-01"),
        "{check}"
    );
}
/// The watch loop never ends by itself: each printed line is the signal that a refresh finished.
#[cfg(target_os = "linux")]
#[test]
fn watched_limits_print_a_line_per_refresh_and_notify_once() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    let s = common::Scratch::new(0.0, 0.0);
    let bin = s.dir.path().join("bin");
    let captures = s.dir.path().join("state/cedr/readings");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&captures).unwrap();
    let now = chrono::Utc::now();
    let capture = serde_json::json!({"harnesses": [{"harness": "claude", "fetchedAt": now.to_rfc3339(),
        "windows": [{"id": "five_hour", "kind": "session", "percent": 93.0,
                     "resetsAt": (now + chrono::Duration::hours(1)).to_rfc3339()}]}]});
    std::fs::write(captures.join("claude.json"), capture.to_string()).unwrap();
    let watch = |args: &[&str]| {
        let mut c = s.command(&["monitor", "limits", "--watch"]);
        c.args(args).env("PATH", &bin).env("CEDR_TELEMETRY", "0");
        c
    };
    // No notifier on PATH: refused before the loop starts.
    let out = watch(&["--notify"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("notify-send"));

    let log = s.dir.path().join("notified");
    let notifier = bin.join("notify-send");
    std::fs::write(
        &notifier,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&notifier, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut child = watch(&["--notify", "--interval", "10", "--format", "json"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    let rows: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(rows[0]["percent"], 93.0);
    assert!(rows[0]["burnPerHour"].is_null());
    let sent = std::fs::read_to_string(&log).unwrap();
    assert!(
        sent.starts_with("--app-name=cedr -- claude is at 93% five_hour resets "),
        "{sent}"
    );
    assert_eq!(sent.lines().count(), 1);
}

/// A prompt runs this on every render, so it must not collect, record an event or wait for a store
/// another cedr is writing to.
#[test]
fn cached_limits_fit_a_prompt() {
    let s = common::Scratch::new(0.0, 0.0);
    let state = s.dir.path().join("state/cedr");
    std::fs::create_dir_all(state.join("readings")).unwrap();
    let now = chrono::Utc::now();
    let capture = |percent: f64| {
        let v = serde_json::json!({"harnesses": [{"harness": "claude", "fetchedAt": now.to_rfc3339(),
            "windows": [{"id": "five_hour", "kind": "session", "percent": percent,
                         "resetsAt": (now + chrono::Duration::minutes(90)).to_rfc3339()}]}]});
        std::fs::write(state.join("readings/claude.json"), v.to_string()).unwrap();
    };
    let line = || {
        let out = s
            .command(&["monitor", "limits", "--cached", "--compact"])
            .env("PATH", "")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert!(out.stderr.is_empty(), "{out:?}");
        common::stdout(&out)
    };
    capture(62.4);
    let first = line();
    assert!(first.starts_with("claude 5h 62% (1h"), "{first}");
    assert!(!state.join("telemetry.jsonl").exists());
    let db = cedr_monitor::store::Store::open(&state.join("monitor.sqlite")).unwrap();
    assert!(db.source_values().unwrap().is_empty(), "collected logs");
    db.db.execute_batch("BEGIN IMMEDIATE").unwrap();
    capture(70.0);
    let started = std::time::Instant::now();
    assert!(line().starts_with("claude 5h 62% (1h"));
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

//! `cedr council plan` exit codes and `cedr council merge` over text and JSON reports, and the
//! status line capture the claude-statusline reader depends on.

mod common;

use std::io::Write;
use std::process::Stdio;

use common::{Scratch, config, stdout};
use serde_json::{Value, json};

#[test]
fn a_plan_below_quorum_exits_3_and_still_names_the_members() {
    let s = Scratch::new(10.0, 95.0);
    let cfg = config().display().to_string();
    let readings = s.readings();
    let o = s.cedr(&[
        "council",
        "plan",
        "council",
        "--config",
        &cfg,
        "--readings",
        &readings,
        "--format",
        "json",
    ]);
    assert_eq!(
        o.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let plan: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(
        (plan["quorum"].as_u64(), plan["quorum_reachable"].as_bool()),
        (Some(2), Some(false))
    );
    assert_eq!(plan["delegates"][0]["harness"], "codex");
    let ok = Scratch::new(10.0, 20.0);
    let r = ok.readings();
    assert_eq!(
        ok.cedr(&[
            "council",
            "plan",
            "council",
            "--config",
            &cfg,
            "--readings",
            &r
        ])
        .status
        .code(),
        Some(0)
    );
    let not = ok.cedr(&[
        "council",
        "plan",
        "review.code",
        "--config",
        &cfg,
        "--readings",
        &r,
    ]);
    assert_eq!(not.status.code(), Some(2));
}

/// Three members, one for large work only, and the council's own weekly stop at 30%.
const TUNED: &str = r#"version = 1
[harnesses.codex]
expect = ["primary"]
[harnesses.claude]
expect = ["five_hour", "seven_day"]
aliases = ["claudeAgent"]
[routes.tuned]
work = "review"
council = true
quorum = 2
[routes.tuned.thresholds]
weekly_out = 30
[[routes.tuned.candidates]]
target = "codex/gpt-6.1-sol"
[[routes.tuned.candidates]]
target = "claude/claude-opus-5-5"
[[routes.tuned.candidates]]
target = "codex/gpt-6-sol"
sizes = ["large"]
"#;

#[test]
fn a_council_plans_members_by_work_size_under_its_own_limits() {
    let plan = |s: &Scratch, size: &str| -> (Option<i32>, Vec<String>) {
        let path = s.dir.path().join("tuned.toml");
        std::fs::write(&path, TUNED).unwrap();
        let (cfg, readings) = (path.display().to_string(), s.readings());
        let o = s.cedr(&[
            "council",
            "plan",
            "tuned",
            "--config",
            &cfg,
            "--readings",
            &readings,
            "--size",
            size,
            "--format",
            "json",
        ]);
        let v: Value = serde_json::from_slice(&o.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&o.stderr)));
        let targets = v["delegates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["model"].as_str().unwrap().to_string())
            .collect();
        (o.status.code(), targets)
    };
    let room = Scratch::new(10.0, 20.0);
    assert_eq!(
        plan(&room, "small").1.len(),
        2,
        "the large-only member sits out"
    );
    assert_eq!(plan(&room, "large").1.len(), 3);
    let (code, members) = plan(&Scratch::new(10.0, 40.0), "small");
    assert_eq!(code, Some(3), "claude is past the council's own stop");
    assert_eq!(members.len(), 1);
}

#[test]
fn merge_reads_text_and_json_reports_and_blocks_on_p1() {
    let s = Scratch::new(10.0, 20.0);
    let dir = s.dir.path();
    std::fs::write(
        dir.join("codex.txt"),
        "Findings:\n- `src/a.rs:12` - **P1** - reads until EOF - endless stdin\n- `src/b.rs:3` - **P3** - naming\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("claude.json"),
        json!({"member": "claude/opus", "findings": [{"file": "src/a.rs", "line": 10, "severity": "P2", "claim": "unbounded read"}]}).to_string(),
    )
    .unwrap();
    let codex = format!("codex/sol={}", dir.join("codex.txt").display());
    let claude = dir.join("claude.json").display().to_string();
    let o = s.cedr(&["council", "merge", &codex, &claude]);
    assert_eq!(
        o.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out = stdout(&o);
    assert!(
        out.starts_with(
            "council: block (2 of quorum 2 reviewed, P1 and above block: claude/opus, codex/sol)\n"
        ),
        "{out}"
    );
    assert!(
        out.contains("P1 src/a.rs:10 [claude/opus, codex/sol] reads until EOF\n"),
        "{out}"
    );
    assert!(
        out.contains("  claude/opus P2 :10 unbounded read\n"),
        "{out}"
    );
}

#[test]
fn merge_sarif_gitlab_and_github_cover_every_severity() {
    let s = Scratch::new(10.0, 20.0);
    let dir = s.dir.path();
    std::fs::write(
        dir.join("a.json"),
        json!({"member": "codex/sol", "findings": [
            {"file": "src/a.rs", "line": 10, "severity": "P0", "claim": "data loss", "cwe": "CWE-20"},
            {"file": "src/b.rs", "line": 20, "severity": "P2", "claim": "slow path"},
        ]})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("b.json"),
        json!({"member": "claude/opus", "findings": [
            {"file": "src/c.rs", "line": 30, "severity": "P1", "claim": "wrong result"},
            {"file": "src/d.rs", "line": 40, "severity": "P3", "claim": "naming"},
        ]})
        .to_string(),
    )
    .unwrap();
    let a = dir.join("a.json").display().to_string();
    let b = dir.join("b.json").display().to_string();
    let merge = |format: &str| {
        s.cedr(&[
            "council",
            "merge",
            &a,
            &b,
            "--no-record",
            "--format",
            format,
        ])
    };

    let sarif_out = merge("sarif");
    assert_eq!(sarif_out.status.code(), Some(1), "gate still blocks");
    let sarif: Value = serde_json::from_slice(&sarif_out.stdout).unwrap();
    assert_eq!(sarif["runs"][0]["tool"]["driver"]["name"], "cedr");
    let by_rule: std::collections::BTreeMap<String, String> = sarif["runs"][0]["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["ruleId"].as_str().unwrap().into(),
                r["level"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        by_rule,
        std::collections::BTreeMap::from([
            ("P0".to_string(), "error".to_string()),
            ("P1".to_string(), "error".to_string()),
            ("P2".to_string(), "warning".to_string()),
            ("P3".to_string(), "note".to_string()),
        ])
    );
    let first = &sarif["runs"][0]["results"][0];
    assert_eq!(first["properties"]["tags"], json!(["CWE-20"]));
    assert_eq!(
        first["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "src/a.rs"
    );
    assert_eq!(
        first["locations"][0]["physicalLocation"]["region"]["startLine"],
        10
    );
    assert!(
        first["message"]["text"]
            .as_str()
            .unwrap()
            .contains("codex/sol")
    );

    let gitlab_out = merge("gitlab");
    assert_eq!(gitlab_out.status.code(), Some(1));
    let gitlab: Value = serde_json::from_slice(&gitlab_out.stdout).unwrap();
    assert!(
        gitlab[0]["description"]
            .as_str()
            .unwrap()
            .contains("CWE-20")
    );
    let sevs: std::collections::BTreeMap<String, String> = gitlab
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["check_name"].as_str().unwrap().into(),
                e["severity"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        sevs,
        std::collections::BTreeMap::from([
            ("P0".to_string(), "blocker".to_string()),
            ("P1".to_string(), "critical".to_string()),
            ("P2".to_string(), "major".to_string()),
            ("P3".to_string(), "minor".to_string()),
        ])
    );
    assert!(
        gitlab
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["fingerprint"].as_str().is_some_and(|f| f.len() == 64))
    );

    let github_out = merge("github");
    assert_eq!(github_out.status.code(), Some(1));
    let github = stdout(&github_out);
    assert!(
        github.contains("::error file=src/a.rs,line=10,title=P0 (codex/sol)::"),
        "{github}"
    );
    assert!(
        github.contains("::warning file=src/b.rs,line=20"),
        "{github}"
    );
    assert!(
        github.contains("::notice file=src/d.rs,line=40"),
        "{github}"
    );
}

#[test]
fn merge_without_quorum_is_incomplete_and_text_needs_a_member() {
    let s = Scratch::new(10.0, 20.0);
    let path = s.dir.path().join("clean.json");
    std::fs::write(
        &path,
        json!({"member": "codex/sol", "findings": []}).to_string(),
    )
    .unwrap();
    let p = path.display().to_string();
    let cfg = config().display().to_string();
    assert_eq!(
        s.cedr(&[
            "council", "merge", &p, "--route", "council", "--config", &cfg
        ])
        .status
        .code(),
        Some(3)
    );
    assert_eq!(
        s.cedr(&["council", "merge", &p, "--quorum", "1"])
            .status
            .code(),
        Some(0)
    );
    let text = s.dir.path().join("r.txt");
    std::fs::write(&text, "src/a.rs:1 - P3 - x\n").unwrap();
    let o = s.cedr(&["council", "merge", &text.display().to_string()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("needs <member>=<path>"));
    // A failed reply never counts toward the quorum.
    let failed = s.dir.path().join("failed.md");
    std::fs::write(&failed, "Error: rate limited\n").unwrap();
    let ok = format!("b={}", text.display());
    let o = s.cedr(&[
        "council",
        "merge",
        &format!("a={}", failed.display()),
        &ok,
        "--quorum",
        "2",
    ]);
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains(&format!("{}: no findings", failed.display())),
        "{err}"
    );
    std::fs::write(&failed, "Checked it.\n`src/a.rs:3` - P1\n").unwrap();
    let err = String::from_utf8_lossy(
        &s.cedr(&["council", "merge", &format!("a={}", failed.display())])
            .stderr,
    )
    .into_owned();
    assert!(
        err.contains(&format!(
            "{}: line 2: cannot read this finding",
            failed.display()
        )),
        "{err}"
    );
}

#[test]
fn a_strict_merge_names_a_report_without_the_end_marker_and_stays_incomplete() {
    let s = Scratch::new(10.0, 20.0);
    let dir = s.dir.path();
    std::fs::write(
        dir.join("a.md"),
        "No findings.\nScore: 8/10\nEnd of review.\n",
    )
    .unwrap();
    std::fs::write(dir.join("b.md"), "src/a.rs:4 - P3 - naming\n").unwrap();
    let a = format!("codex/sol={}", dir.join("a.md").display());
    let b = format!("claude/opus={}", dir.join("b.md").display());
    let merge = |extra: &[&str]| {
        let mut args = vec!["council", "merge", a.as_str(), b.as_str(), "--no-record"];
        args.extend(extra);
        s.cedr(&args)
    };
    assert_eq!(merge(&[]).status.code(), Some(0), "not strict: unchanged");
    let o = merge(&["--strict"]);
    assert_eq!(
        o.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out = stdout(&o);
    assert!(
        out.starts_with("council: incomplete (1 of quorum 2 reviewed"),
        "{out}"
    );
    assert!(
        out.contains("incomplete report: claude/opus did not end with \"End of review.\", so it may be cut off and does not count; retrieve its report again"),
        "{out}"
    );
    let v: Value =
        serde_json::from_slice(&merge(&["--strict", "--format", "json"]).stdout).unwrap();
    assert_eq!(v["incomplete_reports"], json!(["claude/opus"]));
    assert_eq!(v["reviewers"], json!(["codex/sol"]));

    // A strict route asks for the marker in its plan and applies it to merges without the flag.
    let strict = std::fs::read_to_string(config()).unwrap().replacen(
        "council = true\n",
        "council = true\nstrict = true\n",
        1,
    );
    let cfg = dir.join("strict.toml");
    std::fs::write(&cfg, strict).unwrap();
    let cfg = cfg.display().to_string();
    let readings = s.readings();
    let plan = s.cedr(&[
        "council",
        "plan",
        "council",
        "--config",
        &cfg,
        "--readings",
        &readings,
    ]);
    assert!(
        stdout(&plan)
            .contains("strict: ask each member to end its reply with the line \"End of review.\""),
        "{}",
        stdout(&plan)
    );
    assert_eq!(
        merge(&["--route", "council", "--config", &cfg])
            .status
            .code(),
        Some(3)
    );
}

#[test]
fn the_status_line_captures_rate_limits_and_can_wrap_another_command() {
    let s = Scratch::new(10.0, 20.0);
    let input = json!({"model": {"id": "claude-opus-5-5"}, "rate_limits": {
        "five_hour": {"used_percentage": 23.5, "resets_at": 4102444800i64},
        "seven_day": {"used_percentage": 41.2, "resets_at": 4102444800i64}}})
    .to_string();
    let run = |mut command: std::process::Command| {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let own = run(s.command(&["route", "statusline"]));
    assert_eq!(stdout(&own), "claude s24% w41%\n");
    let saved: Value = serde_json::from_slice(
        &std::fs::read(s.dir.path().join("state/cedr/readings/claude.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["harnesses"][0]["windows"][1]["id"], "seven_day");
    let failing = run(s.command(&[
        "route",
        "statusline",
        "--",
        "sh",
        "-c",
        "cat >/dev/null; exit 1",
    ]));
    assert_eq!(
        stdout(&failing),
        "claude s24% w41%\n",
        "a failing command falls back to Cedr's line"
    );
    let wrapped = run(s.command(&["route", "statusline", "--", "sh", "-c", "wc -c | tr -d ' '"]));
    assert_eq!(
        stdout(&wrapped).trim(),
        input.len().to_string(),
        "the wrapped command gets the same input"
    );

    let work = s.dir.path().join("claude-work");
    std::fs::create_dir(&work).unwrap();
    let routes = s.dir.path().join("config/cedr/routes.toml");
    std::fs::create_dir_all(routes.parent().unwrap()).unwrap();
    std::fs::write(
        &routes,
        format!(
            "version = 1\n[harnesses.work]\n[[readings]]\nkind = \"claude-statusline\"\nharness = \"work\"\nconfig_dir = {:?}\n",
            work.to_str().unwrap()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    let work = {
        let link = s.dir.path().join("claude-link");
        std::os::unix::fs::symlink(&work, &link).unwrap();
        link
    };
    let reading_dir = s.dir.path().join("state/cedr/readings");
    let default_reading = reading_dir.join("claude.json");
    std::fs::remove_file(&default_reading).unwrap();
    let mut account = s.command(&["route", "statusline"]);
    account.env("CLAUDE_CONFIG_DIR", &work);
    let out = run(account);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "work s24% w41%\n");
    assert!(reading_dir.join("work.json").is_file());
    assert!(!default_reading.exists());

    let state = s.dir.path().join("unlisted-state");
    let mut unlisted = s.command(&["route", "statusline"]);
    unlisted
        .env("CLAUDE_CONFIG_DIR", s.dir.path().join("claude-unlisted"))
        .env("XDG_STATE_HOME", &state);
    let out = run(unlisted);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "claude s24% w41%\n");
    assert!(!state.join("cedr/readings").exists());
    assert!(!state.join("cedr/monitor.sqlite").exists());

    let mut explicit = s.command(&["route", "statusline", "--harness", "claude"]);
    explicit.env("CLAUDE_CONFIG_DIR", &work);
    let out = run(explicit);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "claude s24% w41%\n");
    assert!(default_reading.is_file());
}

#[test]
fn a_truncated_json_report_is_an_error_even_with_a_member() {
    let s = Scratch::new(10.0, 20.0);
    let path = s.dir.path().join("cut.json");
    std::fs::write(&path, r#"{"member": "codex", "findings": [{"file": "a.rs", "line": 1, "severity": "P1", "claim": "x"#).unwrap();
    let arg = format!("codex={}", path.display());
    let o = s.cedr(&["council", "merge", &arg, "--quorum", "1"]);
    assert_eq!(o.status.code(), Some(2), "{}", stdout(&o));
    assert!(String::from_utf8_lossy(&o.stderr).contains("not a valid JSON report"));
}

#[test]
fn a_blocked_merge_prints_the_revision_brief_until_the_rounds_run_out() {
    let s = Scratch::new(10.0, 20.0);
    let path = s.dir.path().join("r.txt");
    std::fs::write(&path, "src/a.rs:12 - P1 - reads until EOF\n").unwrap();
    let arg = format!("codex/sol={}", path.display());
    let text = s.cedr(&["council", "merge", &arg, "--quorum", "1"]);
    assert!(stdout(&text).ends_with(
        "next: revise (revision 1 of 1): give the author the revision brief (--format brief), then review again with --round 2\n"
    ), "{}", stdout(&text));
    let brief = s.cedr(&[
        "council", "merge", &arg, "--quorum", "1", "--format", "brief",
    ]);
    assert_eq!(brief.status.code(), Some(1));
    assert!(stdout(&brief).starts_with("# Council revision brief (revision 1 of 1)\n"));
    assert!(
        stdout(&brief)
            .ends_with("## P1 src/a.rs:12 (codex/sol)\n- codex/sol P1 :12 reads until EOF\n")
    );
    let last = s.cedr(&["council", "merge", &arg, "--quorum", "1", "--round", "2"]);
    assert_eq!(last.status.code(), Some(1));
    assert!(stdout(&last).ends_with("next: done\n"));
}

#[test]
fn author_picks_receive_only_final_council_verdicts() {
    let s = Scratch::new(10.0, 20.0);
    let pass = s.dir.path().join("pass.json");
    let block = s.dir.path().join("block.json");
    std::fs::write(&pass, r#"{"member":"reviewer","findings":[]}"#).unwrap();
    std::fs::write(&block, r#"{"member":"reviewer","findings":[{"file":"src/a.rs","line":1,"severity":"P1","claim":"broken"}]}"#).unwrap();
    let record_pick = || {
        let pick: Value =
            serde_json::from_slice(&s.pick("review.code", &["--format", "json"]).stdout).unwrap();
        pick["delegates"][0]["id"].as_str().unwrap().to_string()
    };
    let accepted = record_pick();
    let reworked = record_pick();
    let rejected = record_pick();
    let revise = record_pick();
    let incomplete = record_pick();
    let manual = record_pick();
    assert!(
        s.cedr(&["route", "verdict", &manual, "redone"])
            .status
            .success()
    );

    let mut expected = Vec::new();
    for (pick, report, round, quorum, code, verdict) in [
        (&accepted, &pass, "1", "1", 0, Some("accepted")),
        (&reworked, &block, "1", "1", 1, None),
        (&reworked, &pass, "2", "1", 0, Some("reworked")),
        (&rejected, &block, "2", "1", 1, Some("rejected")),
        (&revise, &block, "1", "1", 1, None),
        (&incomplete, &pass, "1", "2", 3, None),
        (&manual, &pass, "1", "1", 0, None),
    ] {
        let out = s.cedr(&[
            "council",
            "merge",
            report.to_str().unwrap(),
            "--author-pick",
            pick,
            "--round",
            round,
            "--quorum",
            quorum,
            "--format",
            "json",
        ]);
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        if let Some(verdict) = verdict {
            let body: Value = serde_json::from_slice(&out.stdout).unwrap();
            expected.push((
                pick,
                verdict,
                format!("council {}", body["id"].as_str().unwrap()),
            ));
        }
    }
    let history: Vec<Value> =
        serde_json::from_slice(&s.cedr(&["route", "history", "--format", "json"]).stdout).unwrap();
    let verdict = |id: &str| &history.iter().find(|r| r["id"] == id).unwrap()["verdict"];
    for (pick, outcome, note) in expected {
        assert_eq!(verdict(pick)["verdict"], outcome);
        assert_eq!(verdict(pick)["note"], note);
    }
    assert_eq!(verdict(&manual)["verdict"], "redone");
    assert!(verdict(&manual)["note"].is_null());

    let pending: Vec<Value> = serde_json::from_slice(
        &s.cedr(&[
            "route",
            "history",
            "--unjudged",
            "--route",
            "review.code",
            "--format",
            "json",
        ])
        .stdout,
    )
    .unwrap();
    assert_eq!(
        pending
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [incomplete.as_str(), revise.as_str()]
    );
    assert!(pending.iter().all(|r| r["verdict"].is_null()));
    let limited = stdout(&s.cedr(&["route", "history", "--unjudged", "--limit", "1"]));
    assert_eq!(limited.lines().count(), 1);
    assert!(limited.trim_end().ends_with(&incomplete));
}

#[test]
fn plan_shares_run_and_merge_records_counts_or_opts_out() {
    let s = Scratch::new(10.0, 20.0);
    let cfg = config().display().to_string();
    let readings = s.readings();
    let plan = s.cedr(&[
        "council",
        "plan",
        "council",
        "--config",
        &cfg,
        "--readings",
        &readings,
        "--format",
        "json",
    ]);
    let p: Value = serde_json::from_slice(&plan.stdout).unwrap();
    let run = p["run"].as_str().unwrap();
    let path = s.dir.path().join("state/cedr/route-history.jsonl");
    let records: Vec<Value> = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|r| r["run"] == run));
    let report = s.dir.path().join("report.json");
    std::fs::write(
        &report,
        json!({"member":"codex/sol","findings":[]}).to_string(),
    )
    .unwrap();
    let report = report.display().to_string();
    let o = s.cedr(&[
        "council", "merge", &report, "--run", run, "--quorum", "1", "--format", "json",
    ]);
    assert_eq!(o.status.code(), Some(0));
    let merge: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(merge["id"].as_str().unwrap().starts_with("c-"));
    let history: Value = serde_json::from_slice(
        &s.cedr(&["route", "history", "--limit", "1", "--format", "json"])
            .stdout,
    )
    .unwrap();
    assert_eq!(history[0]["id"], merge["id"]);
    assert_eq!(history[0]["run"], run);
    assert!(history[0]["route"].is_null());
    assert_eq!(history[0]["findings"], json!({"codex/sol":0}));
    let text = stdout(&s.cedr(&["route", "history", "--limit", "1"]));
    assert!(
        text.ends_with(&format!(
            " - council pass review 1 of 2 {}\n",
            merge["id"].as_str().unwrap()
        )),
        "{text}"
    );
    let before = std::fs::read(&path).unwrap();
    let past = s.cedr(&[
        "council", "merge", &report, "--run", run, "--quorum", "1", "--round", "3",
    ]);
    assert_eq!(past.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&past.stderr)
            .contains("round 3 is past the last review (2) for rounds = 1")
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let o = s.cedr(&[
        "council",
        "merge",
        &report,
        "--no-record",
        "--format",
        "json",
    ]);
    let merge: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(merge["id"].is_null());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        s.cedr(&["council", "merge", &report, "--run", "r-unknown"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        s.cedr(&[
            "council",
            "merge",
            &report,
            "--run",
            "r-unknown",
            "--no-record"
        ])
        .status
        .code(),
        Some(2)
    );
    let stats: Value =
        serde_json::from_slice(&s.cedr(&["council", "stats", "--format", "json"]).stdout).unwrap();
    assert_eq!(stats[0]["merges"], 1);
    assert_eq!(stats[0]["pass"], 1);
    assert_eq!(
        s.cedr(&["council", "stats", "--since", "invalid"])
            .status
            .code(),
        Some(2)
    );
    let text = stdout(&s.cedr(&[
        "council",
        "plan",
        "council",
        "--config",
        &cfg,
        "--readings",
        &readings,
    ]));
    assert!(text.contains("quorum 2: 2 eligible, run r-"));
}

#[test]
fn scores_show_beside_the_gate_and_never_decide_it() {
    let s = Scratch::new(10.0, 20.0);
    let a = s.dir.path().join("a.txt");
    let b = s.dir.path().join("b.txt");
    std::fs::write(&a, "Looks fine.\n\n**Score:** 8.5/10\n").unwrap();
    std::fs::write(&b, "src/a.rs:1 - P3 - a nit\n").unwrap();
    let (a, b) = (format!("a={}", a.display()), format!("b={}", b.display()));
    let both = s.cedr(&["council", "merge", "--no-record", "--quorum", "2", &a, &b]);
    assert_eq!(both.status.code(), Some(0), "{}", stdout(&both));
    assert!(
        stdout(&both).contains("scores: a 8.5/10, b no score\n"),
        "{}",
        stdout(&both)
    );

    let low = s.dir.path().join("low.json");
    std::fs::write(&low, r#"{"member":"c","score":0,"findings":[]}"#).unwrap();
    let low = low.display().to_string();
    let passes = s.cedr(&["council", "merge", "--no-record", "--quorum", "1", &low]);
    assert_eq!(passes.status.code(), Some(0), "a low score does not block");

    let high = s.dir.path().join("high.json");
    std::fs::write(&high, r#"{"member":"d","score":11,"findings":[]}"#).unwrap();
    let high = high.display().to_string();
    let refused = s.cedr(&["council", "merge", "--no-record", "--quorum", "1", &high]);
    assert_eq!(refused.status.code(), Some(2));
}

#[test]
fn unlimited_merges_stop_on_previous_locations_and_record_only_metadata() {
    let s = Scratch::new(10.0, 95.0);
    let cfg = s.dir.path().join("unlimited.toml");
    std::fs::write(
        &cfg,
        TUNED.replace(
            "council = true",
            "council = true\nrounds = \"unlimited\"\nfixes = \"ask\"\nadvisory = \"follow-up\"",
        ),
    )
    .unwrap();
    let report = s.dir.path().join("review.md");
    std::fs::write(
        &report,
        "src/secret.rs:20 - P1 - secret claim\nScore: 7/10\n",
    )
    .unwrap();
    let arg = format!("codex/sol={}", report.display());
    let cfg = cfg.to_str().unwrap();
    let base = [
        "council", "merge", &arg, "--route", "tuned", "--config", cfg,
    ];
    let run = |extra: &[&str]| {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        s.cedr(&args)
    };
    assert!(stdout(&run(&[])).contains("revision 1 of unlimited"));
    assert!(stdout(&run(&["--format", "brief"])).contains("(revision 1 of unlimited)"));
    let first = run(&["--format", "json"]);
    assert_eq!(first.status.code(), Some(1));
    let first: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert!(first["rounds"].is_null());
    assert_eq!(first["next"], "revise");
    assert_eq!(first["stalled"], false);
    assert_eq!(run(&["--round", "2"]).status.code(), Some(2));
    let previous = s.dir.path().join("previous.json");
    std::fs::write(&previous, first.to_string()).unwrap();
    let extra = ["--round", "2", "--previous", previous.to_str().unwrap()];
    assert!(stdout(&run(&extra)).contains(
        "next: done (stalled: the same blocking findings returned, so this goes to a person)"
    ));
    let mut extra = extra.to_vec();
    extra.extend_from_slice(&["--format", "json"]);
    let stalled: Value = serde_json::from_slice(&run(&extra).stdout).unwrap();
    assert_eq!(stalled["stalled"], true);
    assert!(stalled.get("brief").is_none());
    let history =
        std::fs::read_to_string(s.dir.path().join("state/cedr/route-history.jsonl")).unwrap();
    assert!(
        !history.contains("secret.rs")
            && !history.contains("secret claim")
            && !history.contains("\"line\"")
    );
    let record: Value = serde_json::from_str(history.lines().last().unwrap()).unwrap();
    assert_eq!(record["scores"]["codex/sol"], 7.0);
    assert_eq!(record["stalled"], true);
    assert!(record["rounds"].is_null());
}

#[test]
fn plans_record_spares_and_merge_recovers_them_without_report_fields() {
    let s = Scratch::new(10.0, 95.0);
    let cfg = s.dir.path().join("spares.toml");
    std::fs::write(&cfg, TUNED.replace("sizes = [\"large\"]", "spare = true")).unwrap();
    let cfg = cfg.to_str().unwrap();
    let readings = s.readings();
    let base = [
        "council",
        "plan",
        "tuned",
        "--config",
        cfg,
        "--readings",
        &readings,
    ];
    let run = |extra: &[&str]| {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        s.cedr(&args)
    };
    for format in ["text", "t3"] {
        let o = run(&["--format", format]);
        assert_eq!(o.status.code(), Some(0));
        let text = stdout(&o);
        assert!(text.contains("  spare for claude/claude-opus-5-5"));
        assert!(text.contains(
            "quorum 2 can be reached by codex alone; different vendors miss different things"
        ));
    }
    let plan: Value = serde_json::from_slice(&run(&["--format", "json"]).stdout).unwrap();
    assert_eq!(plan["fixes"], "agent");
    assert_eq!(plan["advisory"], "apply");
    let report = s.dir.path().join("clean.json");
    std::fs::write(
        &report,
        json!({"member":"codex/gpt-6-sol","findings":[]}).to_string(),
    )
    .unwrap();
    let o = s.cedr(&[
        "council",
        "merge",
        report.to_str().unwrap(),
        "--run",
        plan["run"].as_str().unwrap(),
        "--format",
        "json",
    ]);
    let merged: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(
        merged["spares"]["codex/gpt-6-sol"],
        "claude/claude-opus-5-5"
    );
    assert_eq!(run(&["--member", "unknown/model"]).status.code(), Some(2));
    assert_eq!(run(&["--member", "claude/opus"]).status.code(), Some(1));
}

#[test]
fn council_skill_prints_the_procedure_verbatim() {
    let s = Scratch::new(0.0, 0.0);
    let o = s.cedr(&["council", "skill"]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(stdout(&o), include_str!("../src/council-skill.md"));
}

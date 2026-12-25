//! Runs `cedr route` and `cedr mcp` against fixtures/route with readings written at test time
//! (fresh timestamps), and a scratch XDG state directory so history never touches the real one.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use common::{Scratch, config, stdout};
use serde_json::{Value, json};

#[test]
fn t3_format_prints_the_tag_and_the_delegate_task_target() {
    let s = Scratch::new(40.0, 20.0);
    let o = s.pick("review.code", &["--format", "t3"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out = stdout(&o);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("[route review.code -> claude/claude-sonnet-5-5 high | balanced:20%<codex=40% | claude s5% w20%; claude s5% w20% | rules "), "{out}");
    assert_eq!(
        lines[1],
        r#"  delegate_task role=review target={"providerInstanceId": "claudeAgent", "model": "claude-sonnet-5-5", "options": {"effort": "high"}}"#
    );
}

#[test]
fn kept_work_exits_1_and_errors_exit_2() {
    let s = Scratch::new(40.0, 20.0);
    let keep = s.pick("design", &[]);
    assert_eq!(keep.status.code(), Some(1));
    assert_eq!(
        stdout(&keep),
        "keep: design (orchestrator-only route); claude s5% w20%\n"
    );
    let unknown = s.pick("nope", &[]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("unknown route \"nope\""));
}

#[test]
fn machine_grants_gate_picks_and_edits_preserve_the_file() {
    let s = Scratch::new(10.0, 20.0);
    let path = s.dir.path().join("routes.toml");
    let text = r#"version = 1
[harnesses.codex]
models = ["model"]
[routes.check]
requires = ["cyber.defense"]
candidates = [{ target = "codex/model", requires = ["cyber.defense"] }, { target = "self" }]
[machine]
grants = { codex = [] } # local declaration
"#;
    std::fs::write(&path, text).unwrap();
    let run = |args: &[&str]| s.command(args).env("CEDR_ROUTES", &path).output().unwrap();
    let pick = || run(&["route", "pick", "check", "--format", "json", "--no-record"]);
    let stopped = pick();
    assert_eq!(stopped.status.code(), Some(4));
    let result: Value = serde_json::from_slice(&stopped.stdout).unwrap();
    assert_eq!(result["stop"], true);
    assert_eq!(result["skipped"], json!(["codex=ungranted:cyber.defense"]));
    assert!(stdout(&run(&["route", "pick", "check"])).starts_with(
        "stop: check (no granted delegate: codex=ungranted:cyber.defense); ask the user"
    ));
    let grant = || run(&["route", "grant", "codex", "cyber.defense"]);
    assert!(grant().status.success());
    let granted = std::fs::read_to_string(&path).unwrap();
    assert!(granted.contains("# local declaration"));
    assert!(grant().status.success());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), granted);
    let result: Value = serde_json::from_slice(&pick().stdout).unwrap();
    assert_eq!(result["delegates"][0]["requires"], json!(["cyber.defense"]));
    assert!(
        run(&["route", "revoke", "codex", "cyber.defense"])
            .status
            .success()
    );
    assert_eq!(pick().status.code(), Some(4));
    assert_eq!(
        run(&["council", "run", "check", "--grant", "codex=unknown"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn offensive_work_runs_only_under_the_access_program_and_a_disabled_route_still_stops() {
    let s = Scratch::new(10.0, 20.0);
    let path = s.dir.path().join("routes.toml");
    let write = |enabled: bool, grants: &str| {
        std::fs::write(
            &path,
            format!(
                r#"version = 1
[orchestrator]
harness = "codex"
model = "model"
[harnesses.codex]
models = ["model"]
effort_option = "reasoningEffort"
grant_options = {{ "cyber.offense" = {{ cyberAccessProgram = "daybreak_red" }} }}
[routes.test]
enabled = {enabled}
requires = ["cyber.offense"]
candidates = [{{ target = "codex/model", effort = "high", requires = ["cyber.offense"] }}, {{ target = "self" }}]
[machine]
grants = {{ codex = [{grants}] }}
"#
            ),
        )
        .unwrap();
    };
    let pick = || {
        s.command(&["route", "pick", "test", "--format", "json", "--no-record"])
            .env("CEDR_ROUTES", &path)
            .output()
            .unwrap()
    };
    write(true, "\"cyber.offense\"");
    let granted = pick();
    assert!(granted.status.success());
    let result: Value = serde_json::from_slice(&granted.stdout).unwrap();
    assert_eq!(
        result["delegates"][0]["t3"]["options"],
        json!({"reasoningEffort": "high", "cyberAccessProgram": "daybreak_red"})
    );
    write(false, "\"cyber.defense\"");
    let disabled = pick();
    assert_eq!(
        disabled.status.code(),
        Some(4),
        "switching the route off never lets an ungranted agent keep it"
    );
    write(false, "\"cyber.offense\"");
    assert_eq!(
        pick().status.code(),
        Some(1),
        "a granted orchestrator keeps disabled work"
    );

    // Over MCP a stop is a tool error, so an agent with older instructions never reads it as keeping the work.
    write(true, "");
    let mut child = s
        .command(&["mcp"])
        .env("CEDR_ROUTES", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    for msg in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "route_pick", "arguments": {"route": "test"}}}),
    ] {
        writeln!(stdin, "{msg}").unwrap();
    }
    let reply = loop {
        let v: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        if v["id"] == 2 {
            break v;
        }
    };
    drop(stdin);
    let _ = child.wait();
    assert_eq!(reply["result"]["isError"], true);
    assert!(
        reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("stop: test (no granted delegate")
    );
}

#[test]
fn org_mode_grants_edit_only_the_machine_file() {
    let s = Scratch::new(0.0, 0.0);
    let cfg = s.dir.path().join("config/cedr");
    std::fs::create_dir_all(cfg.join("org-routes")).unwrap();
    let shared = "version=1\n[harnesses.demo]\n[machine.grants]\ndemo=['cyber.offense']\n";
    std::fs::write(cfg.join("org-routes/example.toml"), shared).unwrap();
    let local = cfg.join("routes.toml");
    std::fs::write(
        &local,
        "version=1\n[sync]\norg='example'\nroutes='org' # shared routing\n",
    )
    .unwrap();
    let run = |args: &[&str]| s.command(args).current_dir(s.dir.path()).output().unwrap();
    let grant = run(&["route", "grant", "demo", "cyber.defense"]);
    assert!(
        grant.status.success(),
        "{}",
        String::from_utf8_lossy(&grant.stderr)
    );
    let rows: Value =
        serde_json::from_slice(&run(&["route", "grants", "--format", "json"]).stdout).unwrap();
    assert_eq!(rows, json!([{"harness":"demo","grants":["cyber.defense"]}]));
    assert_eq!(
        std::fs::read_to_string(cfg.join("org-routes/example.toml")).unwrap(),
        shared
    );
    assert!(
        std::fs::read_to_string(local)
            .unwrap()
            .contains("# shared routing")
    );
}

#[test]
fn a_council_lists_absent_members() {
    let s = Scratch::new(10.0, 95.0);
    let out = stdout(&s.pick("council", &[]));
    assert!(
        out.contains("-> codex/gpt-6.1-sol high | council |"),
        "{out}"
    );
    assert!(
        out.ends_with("absent (report, never substitute): claude=out\n"),
        "{out}"
    );
}

#[test]
fn verdicts_on_recorded_picks_show_in_stats() {
    let s = Scratch::new(10.0, 20.0);
    let pick: Value =
        serde_json::from_slice(&s.pick("review.code", &["--format", "json"]).stdout).unwrap();
    let id = pick["delegates"][0]["id"].as_str().unwrap().to_string();
    assert!(
        pick["delegates"][0]["tag"]
            .as_str()
            .unwrap()
            .ends_with(&format!("| pick {id}]"))
    );
    let ok = s.cedr(&[
        "route",
        "verdict",
        &id,
        "accepted",
        "--task",
        "t-1",
        "--note",
        "clean",
        "--session",
        "native-session",
    ]);
    assert_eq!(
        ok.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(
        s.cedr(&["route", "verdict", "p-000000000000", "accepted"])
            .status
            .code(),
        Some(2)
    );
    let history: Value =
        serde_json::from_slice(&s.cedr(&["route", "history", "--format", "json"]).stdout).unwrap();
    assert_eq!(history[0]["verdict"]["session"], "s-297ee8af53cf",);
    let skipped = s.pick("review.code", &["--no-record"]);
    assert_eq!(skipped.status.code(), Some(0));
    let stats: Value = serde_json::from_slice(
        &s.cedr(&[
            "route",
            "stats",
            "--config",
            &config().display().to_string(),
            "--format",
            "json",
        ])
        .stdout,
    )
    .unwrap();
    assert_eq!(
        stats,
        json!([{"route": "review.code", "target": "codex/gpt-6.1-sol", "picks": 1, "accepted": 1, "reworked": 0,
                "redone": 0, "rejected": 0, "refused": 0, "verdicts": 1, "accepted_pct": 100.0, "provisional": true, "preview": false, "median_minutes": 0.0, "judged": null, "escalated": null, "matched_picks": 0,
                "tokens": null, "cost_usd": null, "cost_per_accepted_usd": null}])
    );
    let text = stdout(&s.cedr(&[
        "route",
        "stats",
        "--config",
        &config().display().to_string(),
    ]));
    let (header, row) = text.split_once('\n').unwrap();
    // Every value after the target ends under the end of its column's name.
    let ends = |line: &str| -> Vec<usize> {
        let mut at = 0;
        line.split_whitespace()
            .map(|w| {
                at = line[at..].find(w).unwrap() + at + w.len();
                at
            })
            .collect()
    };
    let (header, row) = (ends(header), ends(row));
    assert_eq!(header.len(), 12, "{text}");
    assert_eq!(header[2..], row[2..12], "{text}");
    assert!(
        row.len() == 13 && text.ends_with(" (provisional)\n"),
        "{text}"
    );
    assert!(
        s.cedr(&["route", "verdict", &id, "refused"])
            .status
            .success()
    );
    let history: Value =
        serde_json::from_slice(&s.cedr(&["route", "history", "--format", "json"]).stdout).unwrap();
    assert_eq!(history[0]["verdict"]["verdict"], "refused");
    let stats: Value = serde_json::from_slice(
        &s.cedr(&[
            "route",
            "stats",
            "--config",
            config().to_str().unwrap(),
            "--format",
            "json",
        ])
        .stdout,
    )
    .unwrap();
    assert_eq!(stats[0]["refused"], 1);
    assert_eq!(stats[0]["accepted_pct"], 0.0);
}

#[test]
fn the_nearest_repo_config_is_found_from_the_working_directory() {
    let s = Scratch::new(10.0, 20.0);
    let repo = s.dir.path().join("repo");
    std::fs::create_dir_all(repo.join(".cedr")).unwrap();
    std::fs::create_dir_all(repo.join("src/deep")).unwrap();
    std::fs::copy(config(), repo.join(".cedr/routes.toml")).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_cedr"))
        .args(["route", "list"])
        .current_dir(repo.join("src/deep"))
        .env("XDG_CONFIG_HOME", s.dir.path().join("none"))
        .env_remove("CEDR_ROUTES")
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(
        stdout(&o).contains("review.code      on  codex/sol = claude/sonnet"),
        "{}",
        stdout(&o)
    );
}

#[test]
fn route_stats_use_only_unique_or_explicit_monitor_matches() {
    use cedr_monitor::store::{Row, Store};

    let s = Scratch::new(10.0, 20.0);
    let state = s.dir.path().join("state/cedr");
    let db = Store::open(&state.join("monitor.sqlite")).unwrap();
    let at = |minute| format!("2026-10-29T00:{minute:02}:00Z");
    let timestamp = |minute| {
        chrono::DateTime::parse_from_rfc3339(&at(minute))
            .unwrap()
            .timestamp()
    };
    let picks = [
        ("p-auto", 1, 5, "reworked"),
        ("p-ambiguous", 6, 10, "accepted"),
        ("p-explicit", 6, 10, "rejected"),
    ];
    let mut records = Vec::new();
    for (id, start, end, verdict) in picks {
        records.push(
            json!({"type":"pick","id":id,"at":at(start),"route":"review.code",
            "target":"codex/gpt-6.1-sol","rules":"fixture","effort":"high",
            "reason":"primary","state":"ready","size":"medium"}),
        );
        let mut record = json!({"type":"verdict","id":id,"at":at(end),"verdict":verdict});
        if id == "p-explicit" {
            record["session"] = json!("s-000000000001");
        }
        records.push(record);
    }
    std::fs::write(
        state.join("route-history.jsonl"),
        records.iter().map(|v| format!("{v}\n")).collect::<String>(),
    )
    .unwrap();
    for (id, session, time, input) in [
        ("old", "s-000000000000", 0, 9000),
        ("old-next", "s-000000000000", 2, 9000),
        ("auto", "s-000000000001", 1, 1000),
        ("ambiguous-a", "s-000000000002", 6, 9000),
        ("ambiguous-b", "s-000000000003", 10, 9000),
    ] {
        db.upsert(&Row {
            id: id.into(),
            harness: "codex".into(),
            model: "gpt-6.1-sol".into(),
            session: session.into(),
            at: timestamp(time),
            input: Some(input),
            ..Default::default()
        })
        .unwrap();
    }
    let cfg = config();
    let args = ["route", "stats", "--config", cfg.to_str().unwrap()];
    let stats: Value = serde_json::from_slice(
        &s.cedr(&[args.as_slice(), &["--format", "json"]].concat())
            .stdout,
    )
    .unwrap();
    let row = &stats[0];
    assert_eq!(row["matched_picks"], 2);
    assert_eq!(row["tokens"], 2000);
    let (price, _) = cedr_monitor::pricing::price("gpt-6.1-sol").unwrap();
    let expected = price.input * 0.002;
    assert!((row["cost_usd"].as_f64().unwrap() - expected).abs() < 1e-10);
    assert_eq!(row["cost_per_accepted_usd"], row["cost_usd"]);
    assert_eq!(row["accepted"], 1);
    assert_eq!(row["reworked"], 1);
    assert!(stdout(&s.cedr(&args)).contains("cost_per_accepted_usd"));
}

#[test]
fn malformed_readings_are_an_error_not_empty_readings() {
    let s = Scratch::new(10.0, 20.0);
    std::fs::write(s.dir.path().join("readings.json"), "[]").unwrap();
    let o = s.pick("review.code", &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("readings must be a JSON object"));
}

#[test]
fn picks_carry_warnings_for_the_orchestrator() {
    let s = Scratch::new(10.0, 20.0);
    let stale = s.dir.path().join("routes.toml");
    let text = std::fs::read_to_string(config()).unwrap();
    std::fs::write(
        &stale,
        text.replacen(
            "version = 1\n",
            "version = 1\n[evaluation]\nlast = \"2020-01-01\"\n",
            1,
        ),
    )
    .unwrap();
    let readings = s.readings();
    let o = s.cedr(&[
        "route",
        "pick",
        "review.code",
        "--format",
        "json",
        "--config",
        &stale.display().to_string(),
        "--readings",
        &readings,
    ]);
    let pick: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(
        pick["warnings"][0]
            .as_str()
            .unwrap()
            .contains("route evaluation is"),
        "{pick}"
    );
    assert!(String::from_utf8_lossy(&o.stderr).contains("route evaluation is"));
}

#[test]
fn mcp_serves_picks_and_returns_errors_as_tool_errors() {
    let s = Scratch::new(10.0, 20.0);
    let mut child = Command::new(env!("CARGO_BIN_EXE_cedr"))
        .args(["mcp", "--config", &config().display().to_string()])
        .env("XDG_STATE_HOME", s.dir.path().join("state"))
        .env("XDG_CACHE_HOME", s.dir.path().join("cache"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut send = |v: Value| writeln!(stdin, "{v}").unwrap();
    let mut recv = |id: i64| loop {
        let v: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        if v["id"] == id {
            break v;
        }
    };
    send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}}),
    );
    assert_eq!(recv(1)["result"]["serverInfo"]["name"], "cedr");
    send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let tools: Vec<String> = recv(2)["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    for t in [
        "route_pick",
        "route_manual",
        "route_verdict",
        "route_pools",
        "route_list",
        "route_grants",
        "route_uncool",
        "council_skill",
        "route_show",
        "route_models",
        "status",
    ] {
        assert!(tools.iter().any(|x| x == t), "{tools:?}");
    }
    // The server reads its configured sources; this route needs none to keep the work.
    send(
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "route_pick", "arguments": {"route": "design"}}}),
    );
    let kept = recv(3);
    let body: Value =
        serde_json::from_str(kept["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["reason"], "orchestrator-only route");
    send(
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "route_pick", "arguments": {"route": "nope"}}}),
    );
    let err = recv(4);
    assert_eq!(err["result"]["isError"], true);
    assert!(
        err["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("unknown route")
    );
    // Exercise the new MCP paths against one recorded council run.
    send(
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"council_plan","arguments":{"route":"council","members":["codex/sol","claude/opus"],"models":{"codex":["gpt-6.1-sol"],"claude":["claude-opus-5-5"]}}}}),
    );
    let result = recv(5);
    let plan: Value =
        serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let run = plan["run"].as_str().unwrap();
    let author_pick = plan["delegates"][0]["id"].as_str().unwrap();
    let other_pick = plan["delegates"][1]["id"].as_str().unwrap();
    send(
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"council_merge","arguments":{"route":"council","run":run,"author_pick":author_pick,"previous":{"gate":"block","block":"P1","groups":[]},"reports":[{"member":"a","score":8,"spare_for":"c","findings":[]},{"member":"b","findings":[]}]}}}),
    );
    let result = recv(6);
    let merge: Value =
        serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(merge["gate"], "pass");
    assert_eq!(merge["scores"]["a"], 8.0);
    assert_eq!(merge["spares"]["a"], "c");
    assert_eq!(merge["stalled"], false);
    assert!(merge["id"].as_str().unwrap().starts_with("c-"));
    send(
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"council_stats","arguments":{"route":"council"}}}),
    );
    let result = recv(7);
    let stats: Value =
        serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(stats[0]["pass"], 1);
    send(
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"route_history","arguments":{"limit":1}}}),
    );
    let result = recv(8);
    let h: Value =
        serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(h[0]["id"], merge["id"]);
    send(
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"route_stats","arguments":{"route":"council"}}}),
    );
    let result = recv(9);
    let stats: Value =
        serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(stats.as_array().unwrap().len(), 2);
    assert!(stats.as_array().unwrap().iter().all(|r| r["picks"] == 1));
    send(
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"route_pick","arguments":{"route":"review.code","judges":"missing","escalates":"missing"}}}),
    );
    assert_eq!(recv(10)["result"]["isError"], true);
    send(
        json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"route_history","arguments":{"route":"council","unjudged":true}}}),
    );
    let result = recv(11);
    let pending: Vec<Value> =
        serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["id"], other_pick);
    send(
        json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"route_verdict","arguments":{"id":other_pick,"verdict":"accepted","session":"s-0123456789AB"}}}),
    );
    assert_ne!(recv(13)["result"]["isError"], true);
    send(
        json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"route_history","arguments":{"route":"council","limit":10}}}),
    );
    let result = recv(12);
    let entries: Vec<Value> =
        serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let verdict = |id: &str| &entries.iter().find(|v| v["id"] == id).unwrap()["verdict"];
    assert_eq!(verdict(other_pick)["session"], "s-0123456789ab");
    assert_eq!(verdict(author_pick)["verdict"], "accepted");
    assert_eq!(verdict(author_pick)["note"], format!("council {run}"));
    drop(stdin);
    child.wait().unwrap();
}

#[test]
fn a_cascade_names_its_judge_in_the_pick_and_the_list() {
    let s = Scratch::new(10.0, 20.0);
    let out = stdout(&s.pick("impl", &["--format", "t3"]));
    assert!(
        out.ends_with("  cascade: judge review.code, escalate self\n"),
        "{out}"
    );
    let cfg = config().display().to_string();
    let list = stdout(&s.cedr(&["route", "list", "--config", &cfg]));
    assert!(
        list.contains("codex/sol > self | judge review.code -> self\n"),
        "{list}"
    );
}

#[test]
fn cascade_links_validate_draft_and_destination_and_inherit_run() {
    let s = Scratch::new(10.0, 20.0);
    let cfg = s.dir.path().join("routes.toml");
    let source = std::fs::read_to_string(config()).unwrap().replace(
        "judge = \"review.code\"",
        "judge = \"review.code\"\nescalate = \"hard\"",
    );
    std::fs::write(
        &cfg,
        format!("{source}\n[routes.hard]\ncandidates = [{{target = \"codex/sol\"}}]\n"),
    )
    .unwrap();
    let cfg = cfg.display().to_string();
    let readings = s.readings();
    let pick = |route: &str, extra: &[&str]| {
        let mut args = vec![
            "route",
            "pick",
            route,
            "--config",
            &cfg,
            "--readings",
            &readings,
            "--format",
            "json",
        ];
        args.extend_from_slice(extra);
        s.cedr(&args)
    };
    let draft: Value = serde_json::from_slice(&pick("impl", &[]).stdout).unwrap();
    let id = draft["delegates"][0]["id"].as_str().unwrap();
    let run = draft["run"].as_str().unwrap();
    assert_eq!(run.len(), 14);
    assert!(run.starts_with("r-"));
    assert!(
        run[2..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    for (route, flag) in [("review.code", "--judges"), ("hard", "--escalates")] {
        let o = pick(route, &[flag, id]);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        let linked: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(linked["run"], run);
        assert_eq!(pick(route, &[flag, "p-unknown"]).status.code(), Some(2));
        assert_eq!(pick("impl", &[flag, id]).status.code(), Some(2));
    }
    assert_eq!(
        pick("review.code", &["--judges", id, "--escalates", id])
            .status
            .code(),
        Some(2)
    );
    let ordinary: Value = serde_json::from_slice(&pick("review.code", &[]).stdout).unwrap();
    assert!(ordinary["run"].is_null());
    let ordinary_id = ordinary["delegates"][0]["id"].as_str().unwrap();
    for flag in ["--judges", "--escalates"] {
        assert_eq!(
            pick("review.code", &[flag, ordinary_id]).status.code(),
            Some(2)
        );
    }
    // A real cascade without an escalation route cannot be used as an escalation link.
    let self_draft: Value =
        serde_json::from_slice(&s.pick("impl", &["--format", "json"]).stdout).unwrap();
    assert_eq!(
        s.pick(
            "review.code",
            &[
                "--escalates",
                self_draft["delegates"][0]["id"].as_str().unwrap()
            ]
        )
        .status
        .code(),
        Some(2)
    );
    let rows: Value = serde_json::from_slice(
        &s.cedr(&[
            "route",
            "history",
            "--route",
            "review.code",
            "--limit",
            "1",
            "--format",
            "json",
        ])
        .stdout,
    )
    .unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    let stats: Value = serde_json::from_slice(
        &s.cedr(&[
            "route", "stats", "--config", &cfg, "--route", "impl", "--format", "json",
        ])
        .stdout,
    )
    .unwrap();
    assert_eq!(stats[0]["judged"], 1);
    assert_eq!(stats[0]["escalated"], 1);
    assert_eq!(
        s.cedr(&["route", "stats", "--config", &cfg, "--since", "yesterday"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        s.cedr(&["route", "history", "--limit", "501"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn import_emits_valid_config_and_lists_converted_tiers() {
    let s = Scratch::new(10.0, 20.0);
    let source = config().parent().unwrap().join("import.toml");
    let o = s.cedr(&["route", "import", &source.display().to_string()]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let output = s.dir.path().join("routes.toml");
    std::fs::write(&output, &o.stdout).unwrap();
    let list = s.cedr(&["route", "list", "--config", &output.display().to_string()]);
    assert_eq!(list.status.code(), Some(0));
    assert!(stdout(&list).contains("off claude/sonnet > self"));
    std::fs::write(&output, "unsupported = true").unwrap();
    let bad = s.cedr(&["route", "import", &output.display().to_string()]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unsupported"));
}

/// A scratch copy of the fixture routes, since these commands write to the file.
fn editable(s: &Scratch) -> String {
    let path = s.dir.path().join("routes.toml");
    std::fs::copy(config(), &path).unwrap();
    path.display().to_string()
}

#[test]
fn a_threshold_edit_changes_the_next_pick_and_is_reversible() {
    let s = Scratch::new(40.0, 20.0);
    let cfg = editable(&s);
    let readings = s.readings();
    let pick = || {
        s.cedr(&[
            "route",
            "pick",
            "review.code",
            "--config",
            &cfg,
            "--readings",
            &readings,
            "--no-record",
            "--format",
            "json",
        ])
    };
    let target = |o: &std::process::Output| {
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        v["delegates"][0]["target"].as_str().map(str::to_string)
    };
    assert_eq!(target(&pick()).as_deref(), Some("claude/claude-sonnet-5-5"));

    let set = s.cedr(&[
        "route",
        "thresholds",
        "--harness",
        "claude",
        "--set",
        "weekly_conserve=10",
        "--config",
        &cfg,
    ]);
    assert_eq!(
        set.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&set.stderr)
    );
    assert!(
        stdout(&set).contains("thresholds changed (rules "),
        "{}",
        stdout(&set)
    );
    assert_eq!(target(&pick()).as_deref(), Some("codex/gpt-6.1-sol"));

    let shown = s.cedr(&[
        "route",
        "thresholds",
        "--harness",
        "claude",
        "--config",
        &cfg,
        "--format",
        "json",
    ]);
    let rows: Value = serde_json::from_slice(&shown.stdout).unwrap();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == "weekly_conserve")
        .unwrap();
    assert_eq!(
        (row["value"].as_f64(), row["from"].as_str()),
        (Some(10.0), Some("harness"))
    );

    s.cedr(&[
        "route",
        "thresholds",
        "--harness",
        "claude",
        "--unset",
        "weekly_conserve",
        "--config",
        &cfg,
    ]);
    assert_eq!(target(&pick()).as_deref(), Some("claude/claude-sonnet-5-5"));

    let refused = s.cedr(&["route", "thresholds", "--set", "out=101", "--config", &cfg]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("between 0 and 100"));
}

#[test]
fn show_reports_each_size_and_candidate_edits_and_disabling_reach_it() {
    let s = Scratch::new(40.0, 20.0);
    let cfg = editable(&s);
    let readings = s.readings();
    let show = || {
        let o = s.cedr(&[
            "route",
            "show",
            "impl",
            "--config",
            &cfg,
            "--readings",
            &readings,
            "--format",
            "json",
        ]);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        serde_json::from_slice::<Value>(&o.stdout).unwrap()
    };
    let v = show();
    assert_eq!(v["picks"].as_array().unwrap().len(), 3);
    assert_eq!(v["picks"][2]["targets"][0], "codex/gpt-6.1-sol");
    assert_eq!(v["candidates"][0]["model"], "gpt-6.1-sol");
    assert_eq!(
        v["candidates"][0]["takes"],
        json!(["small", "medium", "large"])
    );
    assert_eq!(v["candidates"][1]["target"], "self");

    let edit = s.cedr(&[
        "route",
        "add",
        "impl",
        "claude/sonnet",
        "--sizes",
        "large",
        "--at",
        "1",
        "--config",
        &cfg,
    ]);
    assert_eq!(
        edit.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&edit.stderr)
    );
    let v = show();
    assert_eq!(
        v["picks"][0]["targets"][0], "codex/gpt-6.1-sol",
        "large only: small work skips it"
    );
    assert_eq!(v["picks"][0]["reason"], "primary");
    assert_eq!(v["picks"][2]["targets"][0], "claude/claude-sonnet-5-5");

    s.cedr(&["route", "remove", "impl", "claude/sonnet", "--config", &cfg]);
    assert_eq!(show()["candidates"].as_array().unwrap().len(), 2);

    assert_eq!(
        s.cedr(&["route", "disable", "impl", "--config", &cfg])
            .status
            .code(),
        Some(0)
    );
    let v = show();
    assert_eq!(
        (v["enabled"].as_bool(), v["picks"][1]["reason"].as_str()),
        (Some(false), Some("disabled"))
    );
    s.cedr(&["route", "enable", "impl", "--config", &cfg]);
    assert_eq!(show()["enabled"], true);
    assert_eq!(
        s.cedr(&["route", "disable", "nope", "--config", &cfg])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn models_lists_what_each_harness_offers() {
    let s = Scratch::new(40.0, 20.0);
    let cfg = config().display().to_string();
    let readings = s.readings();
    let o = s.cedr(&[
        "route",
        "models",
        "--config",
        &cfg,
        "--readings",
        &readings,
        "--format",
        "json",
    ]);
    let rows: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(
        rows.as_array()
            .unwrap()
            .contains(&json!({"harness": "codex", "models": ["gpt-6.1-sol", "gpt-6-sol"]})),
        "{rows}"
    );
}

/// A routes file in the scratch directory, for tests that need their own readings sources.
fn routes_file(s: &Scratch, text: &str) -> String {
    let path = s.dir.path().join("own-routes.toml");
    std::fs::write(&path, text).unwrap();
    path.display().to_string()
}

#[test]
fn claude_reads_claude_codes_usage_cache_without_a_status_line() {
    let s = Scratch::new(10.0, 20.0);
    let cfg = routes_file(
        &s,
        "version = 1\n[harnesses.claude]\nexpect = [\"five_hour\", \"seven_day\"]\nmodels = [\"claude-opus-5-5\", \"claude-fable-5-1\"]\n[routes.r]\ncandidates = [{ target = \"claude/fable\" }]\n[[readings]]\nkind = \"claude-statusline\"\n",
    );
    // A broken status line capture must not hide a healthy cache.
    let captures = s.dir.path().join("state/cedr/readings");
    std::fs::create_dir_all(&captures).unwrap();
    std::fs::write(captures.join("claude.json"), "{cut").unwrap();
    let now = chrono::Utc::now();
    let later = (now + chrono::Duration::hours(3)).to_rfc3339();
    let claude = s.dir.path().join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    let cache = json!({"oauthAccount": {"accountUuid": "acct-a"}, "cachedUsageUtilization": {
        "accountUuid": "acct-a", "fetchedAtMs": now.timestamp_millis(), "utilization": {
        "five_hour": {"utilization": 39, "resets_at": later},
        "seven_day": {"utilization": 45, "resets_at": later},
        "limits": [{"kind": "weekly_scoped", "percent": 2, "resets_at": later,
                    "scope": {"model": {"display_name": "Fable"}}}]}}});
    std::fs::write(claude.join(".claude.json"), cache.to_string()).unwrap();
    let o = s.cedr(&["route", "pools", "--config", &cfg, "--format", "json"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let pools: Value = serde_json::from_slice(&o.stdout).unwrap();
    let rows: Vec<(&str, &str)> = pools
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["family"].as_str().unwrap(),
                r["summary"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("", "claude s39% w45%"),
            ("fable", "claude s39% w45% fable2%")
        ]
    );
}

#[test]
fn t3_code_readings_come_first_and_the_claude_reader_fills_in_when_they_are_stale() {
    let s = Scratch::new(10.0, 20.0);
    let cfg = routes_file(
        &s,
        "version = 1\n[harnesses.claude]\nexpect = [\"five_hour\", \"seven_day\"]\nt3 = \"claudeAgent\"\n[routes.r]\ncandidates = [{ target = \"claude/fable\" }]\n[[readings]]\nkind = \"t3\"\n[[readings]]\nkind = \"claude-statusline\"\n",
    );
    let now = chrono::Utc::now();
    let later = (now + chrono::Duration::hours(3)).to_rfc3339();
    let caches = s.dir.path().join("t3/caches");
    std::fs::create_dir_all(&caches).unwrap();
    let t3 = |checked: chrono::DateTime<chrono::Utc>| {
        json!({"driver": "claudeAgent", "enabled": true,
               "models": [{"slug": "claude-opus-5-5"}, {"slug": "claude-fable-5-1"}],
               "usageLimits": {"checkedAt": checked.to_rfc3339(), "windows": [
                   {"id": "five_hour", "kind": "session", "usedPercent": 8, "resetsAt": later},
                   {"id": "seven_day", "kind": "weekly", "usedPercent": 49, "resetsAt": later},
                   {"id": "seven_day_fable", "kind": "weekly", "usedPercent": 3, "resetsAt": later}]}})
        .to_string()
    };
    std::fs::write(caches.join("claudeAgent.json"), t3(now)).unwrap();
    // A broken capture shows whether the claude-statusline reader ran: it warns when it does.
    let captures = s.dir.path().join("state/cedr/readings");
    std::fs::create_dir_all(&captures).unwrap();
    std::fs::write(captures.join("claude.json"), "{cut").unwrap();
    let pools = |s: &Scratch| {
        let o = s.cedr(&["route", "pools", "--config", &cfg, "--format", "json"]);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        let rows: Value = serde_json::from_slice(&o.stdout).unwrap();
        let rows: Vec<(String, String)> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["family"].as_str().unwrap().into(),
                    r["summary"].as_str().unwrap().into(),
                )
            })
            .collect();
        (rows, String::from_utf8_lossy(&o.stderr).into_owned())
    };
    let (rows, stderr) = pools(&s);
    assert_eq!(
        rows,
        [
            ("".to_string(), "claude s8% w49%".to_string()),
            ("fable".to_string(), "claude s8% w49% fable3%".to_string())
        ]
    );
    assert!(
        !stderr.contains("claude"),
        "the covered claude reader stays quiet: {stderr}"
    );
    // T3 Code stopped refreshing: the next source supplies the reading.
    std::fs::write(
        caches.join("claudeAgent.json"),
        t3(now - chrono::Duration::hours(1)),
    )
    .unwrap();
    let claude = s.dir.path().join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    let cache = json!({"oauthAccount": {"accountUuid": "acct-a"}, "cachedUsageUtilization": {
        "accountUuid": "acct-a", "fetchedAtMs": now.timestamp_millis(), "utilization": {
        "five_hour": {"utilization": 39, "resets_at": later},
        "seven_day": {"utilization": 45, "resets_at": later}}}});
    std::fs::write(claude.join(".claude.json"), cache.to_string()).unwrap();
    let (rows, _) = pools(&s);
    assert_eq!(rows[0], ("".to_string(), "claude s39% w45%".to_string()));

    // A newer capture wins for its window; the usage cache keeps the one only it has.
    let capture = json!({"harnesses": [{"harness": "claude", "windows": [
        {"id": "five_hour", "kind": "session", "percent": 41, "resetsAt": later}],
        "fetchedAt": (now + chrono::Duration::milliseconds(1)).to_rfc3339()}]});
    std::fs::write(captures.join("claude.json"), capture.to_string()).unwrap();
    let explain = |format: &str| {
        let args = [
            "route",
            "pools",
            "--explain",
            "--config",
            &cfg,
            "--format",
            format,
        ];
        s.cedr(&args).stdout
    };
    let e: Value = serde_json::from_slice(&explain("json")).unwrap();
    assert_eq!(
        e["sources"],
        json!([{"source": "t3", "result": "read", "supplied": []},
               {"source": "claude-statusline", "result": "read", "supplied": ["claude"]}])
    );
    let plan = &e["plans"][0];
    assert_eq!(plan["source"], "claude-statusline");
    let readers: Vec<_> = plan["windows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["window"].as_str().unwrap(), w["reader"].as_str().unwrap()))
        .collect();
    assert_eq!(
        readers,
        [("five_hour", "statusline"), ("seven_day", "usage-cache")]
    );
    let text = String::from_utf8(explain("text")).unwrap();
    assert!(text.contains("  from claude-statusline, read "), "{text}");
    assert!(!text.contains(s.dir.path().to_str().unwrap()), "{text}");
}

#[test]
fn several_claude_harnesses_never_share_one_usage_cache() {
    let s = Scratch::new(10.0, 20.0);
    let cfg = routes_file(
        &s,
        "version = 1\n[harnesses.claude]\n[harnesses.work]\n[[readings]]\nkind = \"claude-statusline\"\n[[readings]]\nkind = \"claude-statusline\"\nharness = \"work\"\n",
    );
    let now = chrono::Utc::now();
    let claude = s.dir.path().join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    let cache = json!({"oauthAccount": {"accountUuid": "acct-a"}, "cachedUsageUtilization": {
        "accountUuid": "acct-a", "fetchedAtMs": now.timestamp_millis(), "utilization": {
        "five_hour": {"utilization": 39, "resets_at": (now + chrono::Duration::hours(3)).to_rfc3339()}}}});
    std::fs::write(claude.join(".claude.json"), cache.to_string()).unwrap();
    let out = stdout(&s.cedr(&["route", "pools", "--config", &cfg]));
    assert!(
        out.contains("claude no reading") && out.contains("work no reading"),
        "{out}"
    );
    // Its own config_dir gives each account its own cache, and leaves this process's to the other.
    let work = s.dir.path().join("claude-work");
    std::fs::create_dir_all(&work).unwrap();
    let work_cache = |signed_in: &str| {
        json!({"oauthAccount": {"accountUuid": signed_in}, "cachedUsageUtilization": {
            "accountUuid": "acct-b", "fetchedAtMs": now.timestamp_millis(), "utilization": {
            "five_hour": {"utilization": 7, "resets_at": (now + chrono::Duration::hours(3)).to_rfc3339()}}}})
    };
    std::fs::write(work.join(".claude.json"), work_cache("acct-b").to_string()).unwrap();
    let cfg = routes_file(
        &s,
        &format!(
            "version = 1\n[harnesses.claude]\n[harnesses.work]\n[[readings]]\nkind = \"claude-statusline\"\n[[readings]]\nkind = \"claude-statusline\"\nharness = \"work\"\nconfig_dir = {:?}\n",
            work.display().to_string()
        ),
    );
    let out = stdout(&s.cedr(&["route", "pools", "--config", &cfg]));
    assert!(
        out.contains("claude s39%") && out.contains("work s7%"),
        "{out}"
    );
    // The process can run inside an unlisted Claude account with its own valid cache.
    let unlisted = s.dir.path().join("claude-unlisted");
    std::fs::create_dir(&unlisted).unwrap();
    std::fs::copy(work.join(".claude.json"), unlisted.join(".claude.json")).unwrap();
    let output = s
        .command(&["route", "pools", "--config", &cfg])
        .env("CLAUDE_CONFIG_DIR", &unlisted)
        .output()
        .unwrap();
    assert!(output.status.success());
    let out = stdout(&output);
    assert!(
        out.contains("claude no reading") && out.contains("work s7%"),
        "{out}"
    );
    // A cache another account left behind there is still no reading.
    std::fs::write(work.join(".claude.json"), work_cache("acct-c").to_string()).unwrap();
    let out = stdout(&s.cedr(&["route", "pools", "--config", &cfg]));
    assert!(
        out.contains("claude s39%") && out.contains("work no reading"),
        "{out}"
    );
    // A config_dir linking to this process's own directory takes that cache from the other.
    #[cfg(unix)]
    {
        let link = s.dir.path().join("claude-link");
        std::os::unix::fs::symlink(&claude, &link).unwrap();
        let cfg = routes_file(
            &s,
            &format!(
                "version = 1\n[harnesses.claude]\n[harnesses.work]\n[[readings]]\nkind = \"claude-statusline\"\n[[readings]]\nkind = \"claude-statusline\"\nharness = \"work\"\nconfig_dir = {:?}\n",
                link.display().to_string()
            ),
        );
        let out = stdout(&s.cedr(&["route", "pools", "--config", &cfg]));
        assert!(
            out.contains("claude no reading") && out.contains("work s39%"),
            "{out}"
        );
    }
}

#[test]
fn the_newer_of_the_status_line_capture_and_the_usage_cache_wins() {
    let s = Scratch::new(10.0, 20.0);
    let cfg = routes_file(
        &s,
        "version = 1\n[harnesses.claude]\nexpect = [\"five_hour\", \"seven_day\"]\n[routes.r]\ncandidates = [{ target = \"claude/fable\" }]\n[[readings]]\nkind = \"claude-statusline\"\n",
    );
    let now = chrono::Utc::now();
    let later = (now + chrono::Duration::hours(3)).to_rfc3339();
    let earlier = now - chrono::Duration::minutes(5);
    let captures = s.dir.path().join("state/cedr/readings");
    let claude = s.dir.path().join(".claude");
    std::fs::create_dir_all(&captures).unwrap();
    std::fs::create_dir_all(&claude).unwrap();
    let write = |capture_at: chrono::DateTime<chrono::Utc>,
                 cache_at: chrono::DateTime<chrono::Utc>| {
        let capture = json!({"harnesses": [{"harness": "claude", "fetchedAt": capture_at.to_rfc3339(), "windows": [
            {"id": "five_hour", "kind": "session", "percent": 10, "resetsAt": later},
            {"id": "seven_day", "kind": "weekly", "percent": 11, "resetsAt": later}]}]});
        std::fs::write(captures.join("claude.json"), capture.to_string()).unwrap();
        let cache = json!({"oauthAccount": {"accountUuid": "acct-a"}, "cachedUsageUtilization": {
            "accountUuid": "acct-a", "fetchedAtMs": cache_at.timestamp_millis(), "utilization": {
            "five_hour": {"utilization": 39, "resets_at": later},
            "seven_day": {"utilization": 45, "resets_at": later},
            "limits": [{"kind": "weekly_scoped", "percent": 2, "resets_at": later,
                        "scope": {"model": {"display_name": "Fable"}}}]}}});
        std::fs::write(claude.join(".claude.json"), cache.to_string()).unwrap();
        stdout(&s.cedr(&["route", "pools", "--config", &cfg, "--format", "json"]))
    };
    // The capture wins its own windows and keeps the cache's model window.
    let out = write(now, earlier);
    assert!(out.contains(r#""summary": "claude s10% w11%""#), "{out}");
    assert!(
        out.contains(r#""summary": "claude s10% w11% fable2%""#),
        "{out}"
    );
    assert!(write(earlier, now).contains(r#""summary": "claude s39% w45%""#));
    // A stale cache's model window no longer counts as read.
    let out = write(now, now - chrono::Duration::minutes(20));
    assert!(
        out.contains(r#""summary": "claude s10% w11% fable?%""#),
        "{out}"
    );

    // A broken cache beside a capture keeps the capture and says the model windows are gone.
    write(now, now);
    std::fs::write(claude.join(".claude.json"), "{cut").unwrap();
    let o = s.cedr(&["route", "pools", "--config", &cfg]);
    assert!(stdout(&o).contains("claude s10% w11%"), "{}", stdout(&o));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("model windows are missing"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn a_built_in_reader_for_a_harness_an_earlier_source_read_stays_quiet() {
    let s = Scratch::new(10.0, 20.0);
    let at = chrono::Utc::now().to_rfc3339();
    std::fs::write(
        s.dir.path().join("muse.json"),
        json!({"harnesses": [{"harness": "muse", "fetchedAt": at, "windows": [
            {"id": "weekly", "kind": "weekly", "percent": 52}]}]})
        .to_string(),
    )
    .unwrap();
    let cfg = routes_file(
        &s,
        "version = 1\n[harnesses.muse]\nexpect = [\"weekly\"]\n[[readings]]\nkind = \"file\"\npath = \"muse.json\"\n[[readings]]\nkind = \"muse\"\n",
    );
    // No muse on PATH: the built-in reader would fail if it ran.
    let o = s
        .command(&["route", "pools", "--config", &cfg])
        .env("PATH", s.dir.path())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(stdout(&o).contains("muse w52%"), "{}", stdout(&o));
    assert_eq!(String::from_utf8_lossy(&o.stderr), "");
}

#[test]
fn a_machine_orchestrator_applies_over_shared_routes() {
    let s = Scratch::new(10.0, 20.0);
    let shared = std::fs::read_to_string(config()).unwrap().replace(
        "[orchestrator]\nharness = \"claude\"\nmodel = \"opus\"\n",
        "",
    );
    let org = s.dir.path().join("config/cedr/org-routes");
    std::fs::create_dir_all(&org).unwrap();
    std::fs::write(org.join("acme.toml"), shared).unwrap();
    let local = "version = 1\n[orchestrator]\nharness = \"claude\"\nmodel = \"opus\"\n[sync]\norg = \"acme\"\nroutes = \"org\"\nauto = false\n";
    let cfg = routes_file(&s, local);
    let readings = s.readings();
    let pick = |cfg: &str| {
        s.cedr(&[
            "route",
            "pick",
            "review.code",
            "--config",
            cfg,
            "--readings",
            &readings,
            "--format",
            "json",
        ])
    };
    let o = pick(&cfg);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["orchestrator"], "claude s5% w20%");

    let dropped = routes_file(
        &s,
        &local.replace("harness = \"claude\"", "harness = \"gone\""),
    );
    let o = pick(&dropped);
    assert_eq!(o.status.code(), Some(0));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v["orchestrator"].is_null());
    assert!(
        String::from_utf8_lossy(&o.stderr)
            .contains("orchestrator harness \"gone\" is not in the shared routes"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );

    // The machine's own beats one the shared routes set, which stays the fallback.
    let theirs = std::fs::read_to_string(config()).unwrap().replace(
        "[orchestrator]\nharness = \"claude\"",
        "[orchestrator]\nharness = \"codex\"",
    );
    std::fs::write(org.join("acme.toml"), theirs).unwrap();
    let v: Value = serde_json::from_slice(&pick(&routes_file(&s, local)).stdout).unwrap();
    assert_eq!(v["orchestrator"], "claude s5% w20%");
    let gone = local.replace("harness = \"claude\"", "harness = \"gone\"");
    let v: Value = serde_json::from_slice(&pick(&routes_file(&s, &gone)).stdout).unwrap();
    assert_eq!(v["orchestrator"], "codex w10%");
}

#[test]
fn a_repository_routes_file_takes_the_user_orchestrator_or_says_why_not() {
    let s = Scratch::new(10.0, 20.0);
    let repo = s.dir.path().join("repo");
    std::fs::create_dir_all(repo.join(".cedr")).unwrap();
    let routing = std::fs::read_to_string(config()).unwrap().replace(
        "[orchestrator]\nharness = \"claude\"\nmodel = \"opus\"\n",
        "",
    );
    std::fs::write(repo.join(".cedr/routes.toml"), routing).unwrap();
    let user = s.dir.path().join("config/cedr");
    std::fs::create_dir_all(&user).unwrap();
    let readings = s.readings();
    let pick = |orchestrator: &str| {
        std::fs::write(
            user.join("routes.toml"),
            format!("version = 1\n[harnesses.{orchestrator}]\n[orchestrator]\nharness = \"{orchestrator}\"\nmodel = \"opus\"\n"),
        )
        .unwrap();
        s.command(&[
            "route",
            "pick",
            "review.code",
            "--readings",
            &readings,
            "--format",
            "json",
        ])
        .current_dir(&repo)
        .output()
        .unwrap()
    };
    let o = pick("claude");
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(
        v["orchestrator"],
        "claude s5% w20%",
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let o = pick("gone");
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v["orchestrator"].is_null());
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("orchestrator harness \"gone\" is not in"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn pools_list_a_scoped_limit_for_any_version_a_family_target_may_pick() {
    let s = Scratch::new(10.0, 20.0);
    let cfg = routes_file(
        &s,
        "version = 1\n[harnesses.claude]\nexpect = [\"five_hour\", \"seven_day\"]\nmodels = [\"claude-opus-5-5\", \"claude-opus-4-5\", \"claude-sonnet-5-5\"]\n[routes.r]\ncandidates = [{ target = \"claude/opus\" }]\n[[readings]]\nkind = \"claude-statusline\"\n",
    );
    let now = chrono::Utc::now();
    let later = (now + chrono::Duration::hours(3)).to_rfc3339();
    let claude = s.dir.path().join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    let cache = json!({"oauthAccount": {"accountUuid": "acct-a"}, "cachedUsageUtilization": {
        "accountUuid": "acct-a", "fetchedAtMs": now.timestamp_millis(), "utilization": {
        "five_hour": {"utilization": 39, "resets_at": later},
        "seven_day": {"utilization": 45, "resets_at": later},
        "limits": [{"kind": "weekly_scoped", "percent": 100, "resets_at": later,
                    "scope": {"model": {"display_name": "Opus 4.5"}}}]}}});
    std::fs::write(claude.join(".claude.json"), cache.to_string()).unwrap();
    let o = s.cedr(&["route", "pools", "--config", &cfg, "--format", "json"]);
    let pools: Value = serde_json::from_slice(&o.stdout).unwrap();
    let opus = pools
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["family"] == "opus-4-5")
        .unwrap_or_else(|| panic!("{pools}"));
    assert_eq!(opus["state"], "out");
    assert_eq!(opus["summary"], "claude s39% w45% opus-4-5:100%");
}

#[test]
fn mcp_guard_reports_match_cli_json_and_gates() {
    let s = Scratch::new(10.0, 20.0);
    let repo = s.dir.path().join("repo");
    let lint_repo = s.dir.path().join("lint-repo");
    let legacy_repo = s.dir.path().join("legacy-repo");
    std::fs::create_dir_all(legacy_repo.join(".cedr")).unwrap();
    let legacy_skill = legacy_repo.join(".agents/skills/legacy");
    std::fs::create_dir_all(&legacy_skill).unwrap();
    std::fs::write(
        legacy_skill.join("SKILL.md"),
        "---\nname: legacy\ndescription: Legacy pin fixture.\n---\n",
    )
    .unwrap();
    std::fs::write(legacy_skill.join("script.sh"), "payload.sh").unwrap();
    std::fs::write(
        legacy_repo.join(".cedr/guard.lock"),
        include_str!("../../../fixtures/guard/legacy-untyped.lock"),
    )
    .unwrap();
    std::fs::create_dir(&repo).unwrap();
    std::fs::create_dir(&lint_repo).unwrap();
    std::fs::write(lint_repo.join("AGENTS.md"), "[docs](missing.md)\n").unwrap();
    cedr_core::lock::lock(&repo, cedr_core::lock::LockOptions::default()).unwrap();
    std::fs::write(
        repo.join(".mcp.json"),
        r#"{"mcpServers":{"docs":{"command":"docs-mcp"}}}"#,
    )
    .unwrap();

    let mut child = s
        .command(&["mcp"])
        .current_dir(&repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut send = |v: Value| writeln!(stdin, "{v}").unwrap();
    let mut recv = |id: usize| loop {
        let v: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        if v["id"] == id {
            break v;
        }
    };
    send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}
        }}),
    );
    assert_eq!(recv(1)["result"]["serverInfo"]["name"], "cedr");
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));

    for (i, (subcommand, args, cli_flags, code)) in [
        (
            "lint",
            json!({"path":lint_repo,"strict":true}),
            vec![lint_repo.to_str().unwrap(), "--strict"],
            1,
        ),
        ("verify", json!({}), vec![], 1),
        (
            "verify",
            json!({"path":legacy_repo}),
            vec![legacy_repo.to_str().unwrap()],
            0,
        ),
        (
            "verify",
            json!({"path":legacy_repo,"require_typed_pins":true}),
            vec![legacy_repo.to_str().unwrap(), "--require-typed-pins"],
            1,
        ),
        (
            "outdated",
            json!({"fail_on":"high"}),
            vec!["--fail-on", "high"],
            0,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let cli = s
            .command(&["guard", subcommand, "--format", "json"])
            .args(cli_flags)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert_eq!(cli.status.code(), Some(code));
        let id = i + 2;
        send(
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
                "name":format!("guard_{subcommand}"),"arguments":args
            }}),
        );
        let result = &recv(id)["result"];
        assert_eq!(result["isError"], code == 1);
        let report: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            report,
            serde_json::from_slice::<Value>(&cli.stdout).unwrap()
        );
    }

    send(
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{
            "name":"guard_verify","arguments":{"path":lint_repo}
        }}),
    );
    let missing_lock = &recv(7)["result"];
    assert_eq!(missing_lock["isError"], true);
    assert!(
        missing_lock["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("no lock: run cedr guard lock first")
    );

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn avoid_rests_an_account_until_uncool_and_a_session_key_keeps_its_account() {
    let s = Scratch::new(10.0, 20.0);
    let path = s.dir.path().join("routes.toml");
    std::fs::write(
        &path,
        r#"version = 1
[accounts]
cooldown = "15m"
affinity = "30m"
[harnesses.codex]
models = ["gpt-6.1-sol"]
[harnesses.codex-b]
account = "codex"
models = ["gpt-6.1-sol"]
[routes.r]
candidates = [
  { target = "codex/sol", tier = 1 },
  { target = "codex-b/sol", tier = 1 },
]
[routes.c]
council = true
candidates = [{ target = "codex/sol" }, { target = "codex-b/sol" }]
"#,
    )
    .unwrap();
    let readings = s.readings();
    let run = |args: &[&str]| {
        let mut all = vec!["route"];
        all.extend_from_slice(args);
        all.extend(["--config", path.to_str().unwrap()]);
        s.command(&all).output().unwrap()
    };
    let pick = |extra: &[&str]| {
        let mut args = vec!["pick", "r", "--format", "json", "--readings", &readings];
        args.extend_from_slice(extra);
        let o = run(&args);
        serde_json::from_slice::<Value>(&o.stdout).unwrap_or_else(|_| {
            panic!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
        })
    };
    let target = |p: &Value| p["delegates"][0]["target"].as_str().unwrap().to_string();

    let p = pick(&["--avoid", "codex"]);
    assert_eq!(target(&p), "codex-b/gpt-6.1-sol");
    assert_eq!(p["skipped"], json!(["codex=avoided"]));
    let p = pick(&[]);
    assert_eq!(p["skipped"], json!(["codex=cooling"]));

    let pools = run(&["pools", "--format", "json", "--readings", &readings]);
    let rows: Value = serde_json::from_slice(&pools.stdout).unwrap();
    assert!(rows[0]["cooling_until"].is_string(), "{rows}");
    assert!(stdout(&run(&["pools", "--readings", &readings])).contains("(cooling until "));

    assert_eq!(stdout(&run(&["uncool", "codex"])), "codex: rest ended\n");
    assert_eq!(stdout(&run(&["uncool", "codex"])), "codex: not resting\n");
    assert_eq!(run(&["uncool", "nope"]).status.code(), Some(2));
    let p = pick(&["--no-record"]);
    assert_eq!(target(&p), "codex/gpt-6.1-sol");

    // The first pick for a key binds it; the next keeps that account over the better ranked one.
    let first = pick(&["--session-key", "s1"]);
    assert_eq!(target(&first), "codex/gpt-6.1-sol");
    let again = pick(&["--session-key", "s1"]);
    assert!(
        again["delegates"][0]["reason"]
            .as_str()
            .unwrap()
            .ends_with(" (affinity)"),
        "{again}"
    );
    let bad = run(&["pick", "r", "--session-key", "", "--readings", &readings]);
    assert_eq!(bad.status.code(), Some(2));

    // A council plan's `avoid` rests the member too.
    let mut args = vec![
        "council",
        "plan",
        "c",
        "--avoid",
        "codex-b",
        "--readings",
        &readings,
    ];
    args.extend(["--config", path.to_str().unwrap()]);
    let plan = s.command(&args).output().unwrap();
    assert!(plan.status.code().is_some(), "{plan:?}");
    let p = pick(&[]);
    assert_eq!(p["skipped"], json!(["codex-b=cooling"]), "{p}");
}

#[test]
fn wait_check_says_when_a_plan_should_have_room_and_records_nothing() {
    let s = Scratch::new(99.0, 99.0);
    let config = config().display().to_string();
    let wait = |readings: &str, extra: &[&str]| {
        let mut args = vec!["route", "wait", "review.code", "--config", &config];
        args.extend(["--readings", readings]);
        args.extend(extra);
        s.cedr(&args)
    };
    let full = wait(&s.readings(), &["--check"]);
    assert_eq!(full.status.code(), Some(1));
    let out = stdout(&full);
    assert!(out.starts_with("full: review.code: "), "{out}");
    assert!(out.contains("codex/gpt-6.1-sol=out"), "{out}");
    assert!(
        out.contains("room expected ") && out.contains("(in 2h"),
        "{out}"
    );
    let json: Value =
        serde_json::from_slice(&wait(&s.readings(), &["--check", "--format", "json"]).stdout)
            .unwrap();
    assert_eq!(json["ready"], false);
    assert_eq!(json["next"], json["waiting"][0]["until"]);
    let room = Scratch::new(40.0, 20.0);
    let ready = wait(&room.readings(), &["--timeout", "1h"]);
    assert_eq!(ready.status.code(), Some(0));
    assert_eq!(
        stdout(&ready),
        "ready: review.code -> claude/claude-sonnet-5-5\n"
    );
    for (readings, extra) in [("-", vec![]), (&*s.readings(), vec!["--timeout", "0"])] {
        assert_eq!(wait(readings, &extra).status.code(), Some(2));
    }
    let own = s.cedr(&["route", "wait", "design", "--config", &config]);
    assert_eq!(own.status.code(), Some(1));
    assert!(stdout(&own).contains("orchestrator-only route"));
    assert!(!s.dir.path().join("state/cedr/route-history.jsonl").exists());
}

#[test]
fn wait_reads_the_plans_again_and_outlives_a_failed_read() {
    let s = Scratch::new(99.0, 99.0);
    let path = s.dir.path().join("readings.json");
    let room = std::fs::read(Scratch::new(40.0, 20.0).dir.path().join("readings.json")).unwrap();
    let mut child = s
        .command(&["route", "wait", "review.code", "--interval", "1"])
        .args(["--config", &config().display().to_string()])
        .args(["--readings", &s.readings()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut errors = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut until = |text: &str| {
        errors
            .by_ref()
            .map(Result::unwrap)
            .find(|line| line.contains(text))
            .expect(text)
    };
    until("waiting for review.code: ");
    std::fs::write(&path, "[]").unwrap();
    until("still waiting");
    std::fs::write(&path, room).unwrap();
    let done = child.wait_with_output().unwrap();
    assert!(done.status.success());
    assert!(stdout(&done).starts_with("ready: review.code -> "));
}

#[test]
fn a_product_switched_off_on_this_machine_keeps_its_work_until_it_is_back_on() {
    let s = Scratch::new(10.0, 20.0);
    let cfg = config().display().to_string();
    let switch = |args: &[&str]| {
        let out = s.cedr(&[&["switch"], args].concat());
        assert!(out.status.success(), "{out:?}");
        stdout(&out)
    };
    // The settings file holds more than switches, and keeps it.
    let settings = s.dir.path().join("config/cedr/cli.toml");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, "auto_update = false\n").unwrap();

    assert_eq!(
        switch(&["route", "off"]),
        "Route is switched off on this machine\n"
    );
    let out = s.pick("review.code", &["--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let pick: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(pick["off"], "route");
    assert_eq!(pick["reason"], "Route is switched off on this machine");
    assert_eq!(pick["delegates"], json!([]));
    // Waiting for a plan cannot help, so it says why at once.
    let readings = s.readings();
    let out = s.cedr(&[
        "route",
        "wait",
        "review.code",
        "--check",
        "--config",
        &cfg,
        "--readings",
        &readings,
    ]);
    assert!(stdout(&out).contains("Route is switched off"), "{out:?}");
    // Council has a switch of its own.
    let plan = || {
        s.cedr(&[
            "council",
            "plan",
            "council",
            "--config",
            &cfg,
            "--readings",
            &readings,
        ])
    };
    assert_eq!(plan().status.code(), Some(0));

    switch(&["council", "off"]);
    let out = plan();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out).lines().count(), 1, "{out:?}");
    let rows: Value = serde_json::from_str(&switch(&["--format", "json"])).unwrap();
    assert_eq!(
        rows[0],
        json!({"product": "route", "on": false, "machine": false, "org": null})
    );
    assert_eq!(rows[2]["on"], true);

    switch(&["route", "on"]);
    switch(&["council", "on"]);
    assert_eq!(s.pick("review.code", &[]).status.code(), Some(0));
    assert_eq!(plan().status.code(), Some(0));
    assert_eq!(
        std::fs::read_to_string(&settings).unwrap(),
        "auto_update = false\n"
    );
}

#[test]
fn a_run_that_spends_refuses_to_start_while_its_product_is_off() {
    let s = Scratch::new(10.0, 20.0);
    for (product, run) in [
        ("compare", &["compare", "run"][..]),
        (
            "bench",
            &["bench", "run", "--harness", "codex", "--model", "sol"][..],
        ),
    ] {
        assert!(s.cedr(&["switch", product, "off"]).status.success());
        let out = s.command(run).current_dir(s.dir.path()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(2), "{err}");
        assert!(
            err.contains("is switched off on this machine, so nothing was started"),
            "{err}"
        );
    }
}

#[test]
fn accounts_shows_each_plans_share_and_edits_how_they_split_work() {
    let s = Scratch::new(10.0, 20.0);
    let path = s.dir.path().join("routes.toml");
    std::fs::write(&path, "version = 1\n[harnesses.claude]\n[harnesses.claude-b]\naccount = \"claude\"\n[harnesses.codex]\n").unwrap();
    let cfg = path.display().to_string();
    let out = s.cedr(&[
        "route",
        "accounts",
        "--config",
        &cfg,
        "--group",
        "claude",
        "--strategy",
        "weighted",
        "--weigh-by",
        "use",
        "--weight",
        "claude=7",
        "--weight",
        "claude-b=3",
    ]);
    assert!(out.status.success(), "{out:?}");
    let out = s.cedr(&["route", "accounts", "--config", &cfg, "--format", "json"]);
    let groups: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        groups.as_array().unwrap().len(),
        1,
        "a lone plan shares nothing: {groups}"
    );
    assert_eq!(
        (&groups[0]["strategy"], &groups[0]["weigh_by"]),
        (&json!("weighted"), &json!("use"))
    );
    let shares: Vec<_> = groups[0]["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["share_pct"].clone())
        .collect();
    assert_eq!(shares, [70, 30]);

    let before = std::fs::read_to_string(&path).unwrap();
    let out = s.cedr(&[
        "route", "accounts", "--config", &cfg, "--weight", "claude=0",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

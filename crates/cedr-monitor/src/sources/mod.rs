//! Isolated local collectors. Only usage metadata crosses the parser/store boundary.
pub mod protobuf;
use crate::{
    Result,
    config::Config,
    cursors::{self, Cursor},
    store::{Row, Store},
};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
fn n(v: &Value, k: &str) -> Option<i64> {
    v.get(k).and_then(Value::as_i64)
}
fn time(v: &Value) -> Option<i64> {
    v.as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp())
        .or_else(|| {
            v.as_i64().map(|t| {
                if t > 100_000_000_000 {
                    t / 1_000_000
                } else {
                    t
                }
            })
        })
}
fn add(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => a.checked_add(b),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        _ => None,
    }
}
fn sub(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    a.and_then(|a| a.checked_sub(b.unwrap_or(0)))
}
fn bounded(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(128).collect()
}
fn metadata(h: &str, v: &Value, state: &Value, c: &Config) -> Option<Row> {
    let cwd = if !s(v, "cwd").is_empty() {
        s(v, "cwd")
    } else {
        s(state, "cwd")
    };
    let native = if !s(v, "sessionId").is_empty() {
        s(v, "sessionId")
    } else {
        s(state, "session")
    };
    // A record without its own time (Claude Code writes some tool results and progress records that way) belongs to the
    // last time seen earlier in the same file. With none, 0 stays until a harness reads a nested time; the store
    // refuses anything still at 0 rather than count it at the epoch.
    let at = time(&v["timestamp"])
        .or_else(|| time(&v["recorded_at"]))
        .or_else(|| state["lastAt"].as_i64())
        .unwrap_or(0);
    Some(Row {
        harness: h.into(),
        at,
        session: crate::session_id(h, native),
        project: c.project(cwd)?,
        model: if s(state, "model").is_empty() {
            "unknown".into()
        } else {
            bounded(s(state, "model"))
        },
        effort: state["effort"].as_str().map(bounded),
        sidechain: state["sidechain"].as_bool().unwrap_or(false),
        ..Row::default()
    })
}
fn valid(r: &Row) -> bool {
    [
        r.input,
        r.cache_read,
        r.cache_write5m,
        r.cache_write1h,
        r.output,
        r.reasoning,
        r.web_searches,
        r.web_fetches,
        r.wall_ms,
        r.context,
    ]
    .into_iter()
    .flatten()
    .all(|x| x >= 0)
        && !matches!((r.reasoning,r.output),(Some(a),Some(b)) if a>b)
        && r.at > 0
        && !r.id.is_empty()
}
fn counts(r: &mut Row, u: &Value, keys: [&str; 6], inclusive: bool, thoughts_extra: bool) {
    if keys.iter().any(|key| {
        u.get(key)
            .is_some_and(|v| !v.is_null() && !v.as_i64().is_some_and(|n| n >= 0))
    }) {
        r.input = Some(-1);
        return;
    }
    r.input = n(u, keys[0]);
    r.cache_read = n(u, keys[1]);
    r.cache_write5m = n(u, keys[2]);
    r.cache_write1h = Some(0);
    r.output = n(u, keys[3]);
    r.reasoning = n(u, keys[4]);
    r.context = r.input;
    if inclusive {
        r.input = sub(sub(r.input, r.cache_read), r.cache_write5m);
    } else {
        r.context = add(add(r.input, r.cache_read), r.cache_write5m);
    }
    if thoughts_extra {
        r.output = add(r.output, r.reasoning);
    }
}
/// Parse one update while retaining only bounded, non-content session metadata.
fn parse(
    h: &str,
    v: &Value,
    offset: u64,
    state: &mut Value,
    c: &Config,
    db: &Store,
) -> Result<bool> {
    if !v.is_object() {
        return Ok(false);
    }
    if !state.is_object() {
        *state = json!({});
    }
    if h == "gemini" {
        if let Some(set) = v.get("$set") {
            for (key, target) in [("sessionId", "session"), ("cwd", "cwd")] {
                if !set[key].is_null() {
                    state[target] = set[key].clone();
                }
            }
            if let Some(cwd) = set["directories"][0].as_str() {
                state["cwd"] = json!(cwd);
            }
            for (i, m) in set["messages"].as_array().into_iter().flatten().enumerate() {
                parse(h, m, i as u64, state, c, db)?;
            }
            return Ok(true);
        }
        if let Some(patch) = v.get("$patch") {
            for id in patch["removeIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some(r) = metadata(h, v, state, c) {
                    db.db.execute(
                        "DELETE FROM responses WHERE harness='gemini' AND id=?",
                        [format!("{}:{id}", r.session)],
                    )?;
                }
            }
            return Ok(true);
        }
        if let Some(cwd) = v["directories"][0].as_str() {
            state["cwd"] = json!(cwd);
        }
    }
    if h == "opencode" && v["sessionID"].is_string() {
        state["session"] = v["sessionID"].clone();
    }
    let p = &v["payload"];
    let typ = s(v, "type");
    if h == "codex" {
        if typ == "session_meta" {
            state["session"] = p["id"].clone();
            state["cwd"] = p["cwd"].clone();
            state["sidechain"] = json!(p["source"].get("subagent").is_some());
        }
        if typ == "turn_context" {
            for k in ["model", "effort", "cwd"] {
                if !p[k].is_null() {
                    state[k] = p[k].clone();
                }
            }
        }
    }
    if h == "gemini" {
        for k in ["sessionId", "cwd"] {
            if !v[k].is_null() {
                state[if k == "sessionId" { "session" } else { k }] = v[k].clone();
            }
        }
    }
    if h == "copilot" && typ == "session.start" {
        state["session"] = v["data"]["sessionId"].clone();
        state["cwd"] = v["data"]["context"]["cwd"].clone();
    }
    if h == "grok" && typ == "turn_started" && s(state, "model").is_empty() {
        state["model"] = v["model_id"].clone();
    }
    if h == "muse" {
        let record = &p["record"];
        let kind = s(v, "payload_type");
        if kind == "runtime.session.metadata" {
            state["cwd"] = record["workspace_root"].clone();
            state["model"] = record["model_id"].clone();
        }
        if kind == "runtime.session.route_facts" {
            state["cwd"] = record["cwd"].clone();
        }
        if kind == "run.model.configured" {
            state["model"] = record["model_id"].clone();
        }
    }
    if h == "muse" {
        let e = &p["event"];
        if s(&e["details"], "phase") == "stream_succeeded" {
            for f in e["details"]["facets"].as_array().into_iter().flatten() {
                if s(&f["detail"], "kind") == "provider" && f["detail"]["model"].is_string() {
                    state["model"] = json!(bounded(s(&f["detail"], "model")));
                }
            }
        }
        if s(e, "kind") == "model_completed"
            && let (Some(id), Some(duration)) = (state["pending_id"].as_str(), n(e, "duration_ms"))
            && state["pending_input"] == e["usage"]["input_tokens"]
            && state["pending_output"] == e["usage"]["output_tokens"]
            && duration >= 0
        {
            db.db.execute(
                "UPDATE responses SET wall=? WHERE harness='muse' AND id=?",
                params![duration, id],
            )?;
        }
    }
    if h == "claude"
        && typ == "api-request"
        && let Some(at) = time(&v["timestamp"])
    {
        if !state["requests"].is_object() {
            state["requests"] = json!({});
        }
        let requests = state["requests"].as_object_mut().expect("object");
        requests.insert(s(v, "id").chars().take(128).collect(), json!(at));
        if requests.len() > 128
            && let Some(key) = requests.keys().next().cloned()
        {
            requests.remove(&key);
        }
    }
    if h == "claude"
        && v["message"]["model"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    {
        state["model"] = v["message"]["model"].clone();
    }
    if let Some(at) = time(&v["timestamp"]).or_else(|| time(&v["recorded_at"])) {
        state["lastAt"] = json!(at);
    }
    let Some(mut r) = metadata(h, v, state, c) else {
        return Ok(true);
    };
    let native = if !s(v, "uuid").is_empty() {
        s(v, "uuid").to_string()
    } else if !s(v, "id").is_empty() {
        s(v, "id").to_string()
    } else {
        format!("{}:{offset}", s(state, "file"))
    };
    let event = |kind: &str, r: &Row| db.event(r, &native, kind);
    match h {
        "claude" => {
            let m = &v["message"];
            if !s(m, "model").is_empty() {
                r.model = bounded(s(m, "model"));
            }
            r.sidechain = v["isSidechain"].as_bool().unwrap_or(false);
            r.effort = v["perTurnEffort"]
                .as_str()
                .or_else(|| v["effort"].as_str())
                .map(bounded);
            if v["isApiErrorMessage"] == true {
                event("apiErrors", &r)?;
            }
            if typ == "system" && s(v, "subtype") == "compact_boundary" {
                event("compactions", &r)?;
            }
            for (i, b) in m["content"].as_array().into_iter().flatten().enumerate() {
                let kind = match s(b, "type") {
                    "tool_use" => Some("toolCalls"),
                    "tool_result" if b["is_error"] == true => Some("toolErrors"),
                    _ => None,
                };
                if let Some(k) = kind {
                    let id = if s(b, "id").is_empty() {
                        format!("{native}:{i}")
                    } else {
                        s(b, "id").into()
                    };
                    db.event(&r, &id, k)?;
                }
            }
            let u = &m["usage"];
            if !u.is_object() {
                return Ok(true);
            }
            r.id = s(m, "id").into();
            r.wall_ms = state["requests"]
                .get(s(v, "requestRef"))
                .and_then(Value::as_i64)
                .filter(|start| *start <= r.at)
                .map(|start| (r.at - start) * 1000);

            counts(
                &mut r,
                u,
                [
                    "input_tokens",
                    "cache_read_input_tokens",
                    "cache_creation_input_tokens",
                    "output_tokens",
                    "unused",
                    "unused",
                ],
                false,
                false,
            );
            r.cache_write1h = n(&u["cache_creation"], "ephemeral_1h_input_tokens");
            r.cache_write5m = sub(r.cache_write5m, r.cache_write1h);
            r.reasoning = n(&u["output_tokens_details"], "thinking_tokens");
            r.web_searches = n(&u["server_tool_use"], "web_search_requests");
            r.web_fetches = n(&u["server_tool_use"], "web_fetch_requests");
        }
        "codex" => {
            if typ == "response_item"
                && ["function_call", "custom_tool_call"].contains(&s(p, "type"))
            {
                db.event(
                    &r,
                    if s(p, "call_id").is_empty() {
                        &native
                    } else {
                        s(p, "call_id")
                    },
                    "toolCalls",
                )?;
            }
            if typ == "compacted" {
                event("compactions", &r)?;
            }
            if typ == "event_msg" && ["error", "stream_error"].contains(&s(p, "type")) {
                event("apiErrors", &r)?;
            }
            if typ == "event_msg"
                && s(p, "type") == "task_complete"
                && let Some(id) = state["last_response"].as_str()
            {
                db.db.execute(
                    "UPDATE responses SET wall=? WHERE harness='codex' AND id=?",
                    params![n(p, "duration_ms"), id],
                )?;
            }
            if typ == "event_msg" && s(p, "type") == "token_count" {
                for key in ["primary", "secondary"] {
                    let w = &p["rate_limits"][key];
                    if w.is_object() {
                        let minutes = n(w, "window_minutes");
                        db.readings(&json!({"harnesses":[{"harness":"codex","fetchedAt":v["timestamp"],"windows":[{"id":if ["","codex"].contains(&s(&p["rate_limits"],"limit_id")){key.to_string()}else{format!("{}:{key}",s(&p["rate_limits"],"limit_id"))},"kind":if minutes.unwrap_or(0)<=300{"session"}else{"weekly"},"percent":w["used_percent"],"resetsAt":n(w,"resets_at").and_then(|t|chrono::DateTime::from_timestamp(t,0)).map(|t|t.to_rfc3339()),"windowMinutes":minutes}]}]}))?;
                    }
                }
                let actual:bool=db.db.query_row("SELECT EXISTS(SELECT 1 FROM responses WHERE harness='codex' AND session=? AND id NOT LIKE 'legacy:%')",[&r.session],|row|row.get(0))?;
                if state["has_records"] == true || actual {
                    return Ok(true);
                }
                let total = &p["info"]["total_token_usage"];
                let total = n(total, "total_tokens")
                    .or_else(|| add(n(total, "input_tokens"), n(total, "output_tokens")))
                    .unwrap_or(0);
                if total <= state["total"].as_i64().unwrap_or(0) {
                    return Ok(true);
                }
                state["total"] = json!(total);
                r.id = format!("legacy:{}:{total}", r.session);
                counts(
                    &mut r,
                    &p["info"]["last_token_usage"],
                    [
                        "input_tokens",
                        "cached_input_tokens",
                        "cache_write_input_tokens",
                        "output_tokens",
                        "reasoning_output_tokens",
                        "unused",
                    ],
                    true,
                    false,
                );
            } else if typ == "token_usage_record" {
                state["has_records"] = json!(true);
                db.db.execute("DELETE FROM responses WHERE harness='codex' AND session=? AND id LIKE 'legacy:%'",[&r.session])?;
                // A rollout can carry another thread's responses (a subagent's, a forked thread's); each belongs to
                // the thread that made it, not to the rollout's own session.
                let thread = s(p, "thread_id");
                if !thread.is_empty() {
                    r.session = crate::session_id("codex", thread);
                }
                r.id = s(p, "response_id").into();
                counts(
                    &mut r,
                    &p["usage"],
                    [
                        "input_tokens",
                        "cached_input_tokens",
                        "cache_write_input_tokens",
                        "output_tokens",
                        "reasoning_output_tokens",
                        "unused",
                    ],
                    true,
                    false,
                );
                state["last_response"] = json!(r.id);
            } else {
                return Ok(true);
            }
        }
        "gemini" => {
            let m = v.get("message").unwrap_or(v);
            let u = &m["tokens"];
            if !u.is_object() {
                return Ok(true);
            }
            r.id = format!("{}:{}", r.session, s(m, "id"));
            if !s(m, "model").is_empty() {
                r.model = bounded(s(m, "model"));
            }
            r.at = time(&m["timestamp"]).unwrap_or(r.at);
            counts(
                &mut r,
                u,
                ["input", "cached", "unused", "output", "thoughts", "unused"],
                true,
                true,
            );
            let prefix = format!("{}:", r.id);
            db.db.execute(
                "DELETE FROM events WHERE harness='gemini' AND substr(id,1,length(?1))=?1",
                [prefix],
            )?;
            for (i, t) in m["toolCalls"].as_array().into_iter().flatten().enumerate() {
                let id = format!("{}:{}:{i}", r.id, s(t, "id"));
                db.event(&r, &id, "toolCalls")?;
                if s(t, "status") == "error" {
                    db.event(&r, &id, "toolErrors")?;
                }
            }
        }
        "copilot" => {
            let d = &v["data"];
            if typ == "tool.execution_complete" {
                db.event(&r, s(d, "toolCallId"), "toolCalls")?;
                if d["success"] == false {
                    db.event(&r, s(d, "toolCallId"), "toolErrors")?;
                }
            }
            // Usage is final only at a shutdown; activity after one (a resumed session) is unmeasured until the next.
            if typ != "session.shutdown" {
                db.unfinished(&r)?;
                return Ok(true);
            }
            db.finished("copilot", &r.session)?;
            if let Some(models) = d["modelMetrics"].as_object() {
                for (model, m) in models {
                    let mut r = r.clone();
                    r.id = format!("{}:{model}", r.session);
                    r.model = bounded(model);
                    counts(
                        &mut r,
                        &m["usage"],
                        [
                            "inputTokens",
                            "cacheReadTokens",
                            "cacheWriteTokens",
                            "outputTokens",
                            "reasoningTokens",
                            "unused",
                        ],
                        true,
                        false,
                    );
                    r.wall_ms = n(m, "totalApiDurationMs");
                    if valid(&r) {
                        db.upsert(&r)?;
                    } else {
                        return Ok(false);
                    }
                }
            }
            return Ok(true);
        }
        "opencode" => {
            if s(v, "type") == "tool" {
                r.at = v["state"]["time"]["end"]
                    .as_i64()
                    .or_else(|| v["state"]["time"]["start"].as_i64())
                    .map(|t| t / 1000)
                    .unwrap_or(r.at);
                db.event(&r, s(v, "id"), "toolCalls")?;
                if s(&v["state"], "status") == "error" {
                    db.event(&r, s(v, "id"), "toolErrors")?;
                }
                return Ok(true);
            }
            if !["assistant"].contains(&s(v, "role")) && s(v, "type") != "assistant" {
                return Ok(true);
            }
            r.id = s(v, "id").into();
            r.model = bounded(v["modelID"].as_str().unwrap_or(s(v, "model")));
            r.at = v["time"]["created"]
                .as_i64()
                .map(|x| x / 1000)
                .unwrap_or(r.at);
            let u = &v["tokens"];
            counts(
                &mut r,
                u,
                ["input", "unused", "unused", "output", "reasoning", "unused"],
                false,
                true,
            );
            r.cache_read = n(&u["cache"], "read");
            r.cache_write5m = n(&u["cache"], "write");
            r.reported_cost_usd = v["cost"].as_f64();
            if v.get("error").is_some_and(|x| !x.is_null()) {
                event("apiErrors", &r)?;
            }
        }
        "grok" => return grok(v, &r, &native, db),
        "muse" => {
            let e = &p["event"];
            if s(v, "payload_type") != "runtime.session" || s(e, "kind") != "goal_usage_attribution"
            {
                return Ok(true);
            }
            let a = &e["record"];
            let q = &a["quantity"];
            if s(a, "usage_family") != "provider" || q["reported"] != true {
                return Ok(true);
            }
            r.id = s(a, "usage_id").into();
            state["pending_id"] = json!(r.id);
            state["pending_input"] = q["input_tokens"].clone();
            state["pending_output"] = q["output_tokens"].clone();

            r.sidechain = s(&a["owner"], "owner_type") == "reminder_child";
            counts(
                &mut r,
                q,
                [
                    "input_tokens",
                    "cached_tokens",
                    "unused",
                    "output_tokens",
                    "reasoning_tokens",
                    "unused",
                ],
                true,
                false,
            );
        }
        _ => return Ok(true),
    }
    // Counter-bearing objects contain only numbers, so reject wrong JSON types before storage.
    let numeric = match h {
        "claude" => &v["message"]["usage"],
        "codex" if typ == "token_usage_record" => &p["usage"],
        "codex" => &p["info"]["last_token_usage"],
        "gemini" => v
            .get("message")
            .unwrap_or(v)
            .get("tokens")
            .unwrap_or(&Value::Null),
        "opencode" => &v["tokens"],
        "muse" => &p["event"]["record"]["quantity"],
        _ => &Value::Null,
    };
    for key in [
        "input_tokens",
        "output_tokens",
        "cached_input_tokens",
        "cache_write_input_tokens",
        "reasoning_output_tokens",
        "cached_tokens",
        "reasoning_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
        "input",
        "cached",
        "output",
        "thoughts",
        "reasoning",
    ] {
        if numeric
            .get(key)
            .is_some_and(|v| !v.is_null() && !v.as_i64().is_some_and(|n| n >= 0))
        {
            return Ok(false);
        }
    }
    // A present counter of the wrong type is malformed, including negative values.
    if !valid(&r) {
        return Ok(false);
    }
    db.upsert(&r)?;
    Ok(true)
}
/// One Grok record: a session's whole `usage.json`, or one line of its `events.jsonl`. Neither holds prompts or code.
fn grok(v: &Value, base: &Row, native: &str, db: &Store) -> Result<bool> {
    let Some(turns) = v["turns"].as_array() else {
        let mut r = base.clone();
        r.at = time(&v["ts"]).unwrap_or(r.at);
        match s(v, "type") {
            "tool_started" => db.event(&r, native, "toolCalls")?,
            "tool_completed" if s(v, "outcome") != "success" => {
                db.event(&r, native, "toolErrors")?
            }
            _ => (),
        }
        return Ok(true);
    };
    let mut ok = true;
    for t in turns {
        let Some(models) = t["modelUsage"].as_object() else {
            ok = false;
            continue;
        };
        for (model, m) in models {
            let mut r = base.clone();
            // A fork copies its parent's turns, with the same end times, into its own file. Keying on the end time
            // rather than the session or turn number is what makes a copied turn the same response.
            r.id = format!("{}:{model}", s(t, "endedAt"));
            r.model = bounded(model);
            r.at = time(&t["endedAt"]).unwrap_or(0);
            counts(
                &mut r,
                m,
                [
                    "inputTokens",
                    "cachedReadTokens",
                    "cacheCreationTokens",
                    "outputTokens",
                    "reasoningTokens",
                    "unused",
                ],
                true,
                false,
            );
            // These are sums over a turn's model calls, so they say nothing about the size of the context.
            r.context = None;
            r.reported_cost_usd = n(m, "costUsdTicks")
                .filter(|ticks| *ticks >= 0)
                .map(|ticks| ticks as f64 / GROK_TICKS_PER_USD);
            if !valid(&r) {
                ok = false;
                continue;
            }
            // The first session to report a turn keeps it, so a fork never moves its parent's usage.
            let owner: Option<String> = db
                .db
                .query_row(
                    "SELECT session FROM responses WHERE harness='grok' AND id=?",
                    [&r.id],
                    |row| row.get(0),
                )
                .ok();
            if owner.is_none_or(|o| o == r.session) {
                db.upsert(&r)?;
            }
        }
    }
    // Tool events read before the session's first usage row carry `turn_started`'s model name, which no response has.
    if let Some(primary) = v["session"]["primaryModelId"].as_str() {
        let stale = "harness='grok' AND session=?1 AND model<>?2 AND model NOT IN (SELECT model FROM responses WHERE harness='grok' AND session=?1)";
        grok_repair_events(db, stale, params![base.session, bounded(primary)])?;
        db.db.execute(
            &format!("UPDATE events SET model=?2 WHERE {stale}"),
            params![base.session, bounded(primary)],
        )?;
    }
    Ok(ok)
}
const GROK_TICKS_PER_USD: f64 = 1e10;
/// Records the hourly keys of events about to change key, so the app's copy of those rows is replaced on the next push.
fn grok_repair_events(db: &Store, filter: &str, args: impl rusqlite::Params) -> Result<()> {
    db.db.execute(
        &format!("INSERT INTO repairs(hour,harness,model,effort,project,session,sidechain) SELECT DISTINCT at/3600*3600,harness,model,effort,project,session,sidechain FROM events WHERE {filter}"),
        args,
    )?;
    Ok(())
}
/// Grok URL-encodes the working directory to name a session's group directory.
fn url_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        if let Some(byte) = hex {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// What a Grok session's location says about it, from names and `usage.json` only: session files holding conversation
/// text stay closed. A group name too long to encode is a slug, with the real path in a `.cwd` file beside the sessions.
fn grok_state(state: &mut Value, path: &Path, children: &HashSet<String>) {
    let dir = path.parent().unwrap_or(Path::new(""));
    let session = dir.file_name().unwrap_or_default().to_string_lossy();
    state["session"] = json!(session);
    state["sidechain"] = json!(children.contains(session.as_ref()));
    if let Some(group) = dir.parent() {
        let cwd = std::fs::read_to_string(group.join(".cwd"))
            .map(|c| c.trim().to_string())
            .unwrap_or_else(|_| {
                url_decoded(&group.file_name().unwrap_or_default().to_string_lossy())
            });
        state["cwd"] = json!(cwd);
    }
    // Tool events need the model the usage rows name (`grok-4.7-build`, where `turn_started` says `grok-4.7`), or
    // reports split a session's tool calls from its tokens.
    let usage = dir.join("usage.json");
    let primary = std::fs::metadata(&usage)
        .ok()
        .filter(|m| m.len() <= cursors::MAX_LINE as u64)
        .and_then(|_| std::fs::File::open(&usage).ok())
        .and_then(|f| serde_json::from_reader::<_, Value>(f).ok())
        .and_then(|u| u["session"]["primaryModelId"].as_str().map(String::from));
    if let Some(model) = primary {
        state["model"] = json!(model);
    }
}
/// Sessions that ran as a subagent, named by the `subagents/<session id>/` directories of their parents. A parent's
/// usage already includes its subagents' model calls, so a child's own `usage.json` would count them twice.
fn grok_children(paths: &[PathBuf]) -> HashSet<String> {
    paths
        .iter()
        .filter_map(|p| std::fs::read_dir(p.parent()?.join("subagents")).ok())
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}
// Cursors retain bounded primitive metadata, never arbitrary log objects or content.
fn sanitize_state(state: &mut Value) {
    if let Some(o) = state.as_object_mut() {
        o.retain(|key, value| match key.as_str() {
            "session" | "cwd" | "model" | "effort" | "file" | "last_response" | "pending_id" => {
                if let Some(text) = value.as_str() {
                    *value = json!(
                        text.chars()
                            .take(if key == "cwd" { 4096 } else { 128 })
                            .collect::<String>()
                    );
                    true
                } else {
                    false
                }
            }
            "sidechain" | "has_records" => value.is_boolean(),
            "total" | "pending_input" | "pending_output" => value.as_i64().is_some(),
            "requests" => value.as_object().is_some_and(|m| {
                m.len() <= 128
                    && m.keys().all(|k| k.len() <= 512)
                    && m.values().all(|v| v.as_i64().is_some())
            }),
            _ => false,
        });
    }
}
fn patterns(h: &str, c: &Config, home: &str) -> Vec<String> {
    if let Some(p) = c.paths.get(h) {
        let p = crate::config::expand(p).to_string_lossy().into_owned();
        if p.contains('*') || Path::new(&p).is_file() {
            return vec![p];
        }
        return vec![format!("{p}/**/*")];
    }
    let data = cedr_route::config::xdg_dir("XDG_DATA_HOME", ".local/share");
    match h {
        "claude" => vec![format!(
            "{}/projects/**/*.jsonl",
            std::env::var("CLAUDE_CONFIG_DIR").unwrap_or(format!("{home}/.claude"))
        )],
        "codex" => {
            let p = std::env::var("CODEX_HOME").unwrap_or(format!("{home}/.codex"));
            vec![
                format!("{p}/sessions/**/rollout-*.jsonl"),
                format!("{p}/archived_sessions/**/rollout-*.jsonl"),
            ]
        }
        "gemini" => vec![format!("{home}/.gemini/tmp/*/chats/session-*.json*")],
        "copilot" => vec![format!(
            "{}/session-state/*/events.jsonl",
            std::env::var("COPILOT_HOME").unwrap_or(format!("{home}/.copilot"))
        )],
        "muse" => vec![format!("{}/muse/sessions/**/session.jsonl", data.display())],
        "grok" => {
            let p = std::env::var("GROK_HOME").unwrap_or(format!("{home}/.grok"));
            vec![
                format!("{p}/sessions/*/*/usage.json"),
                format!("{p}/sessions/*/*/events.jsonl"),
            ]
        }
        "opencode" => vec![
            opencode_db(&data, std::env::var("OPENCODE_DB").ok())
                .display()
                .to_string(),
            format!("{}/opencode/storage/message/**/*.json", data.display()),
            format!("{}/opencode/storage/part/**/*.json", data.display()),
        ],
        "antigravity" => vec![
            format!("{home}/.gemini/antigravity*/**/conversations/*.db"),
            // T3 Code runs Antigravity with a home of its own per provider instance.
            format!("{home}/.t3/userdata/providers/antigravity/*/**/conversations/*.db"),
        ],
        _ => vec![],
    }
}
/// opencode reads a relative `$OPENCODE_DB` from its data directory; joining keeps an absolute one.
fn opencode_db(data: &Path, configured: Option<String>) -> PathBuf {
    let name = configured.filter(|p| !p.is_empty());
    data.join("opencode")
        .join(name.as_deref().unwrap_or("opencode.db"))
}
/// Whether source directories exist, even before the agent has written its first session.
pub fn present(h: &str, c: &Config) -> Result<bool> {
    if c.paths.contains_key(h) || c.harnesses.iter().any(|s| s == h) {
        return Ok(true);
    }
    for pattern in patterns(h, c, &std::env::var("HOME").unwrap_or_default()) {
        let root = pattern
            .split_once("/**")
            .map(|(p, _)| p)
            .or_else(|| pattern.rsplit_once('/').map(|(p, _)| p))
            .unwrap_or(&pattern);
        for path in glob::glob(root)? {
            if path?.exists() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Read-only source discovery for diagnostics; does not collect or write usage.
pub fn files(h: &str, c: &Config) -> Result<Vec<PathBuf>> {
    files_in(h, c, &std::env::var("HOME").unwrap_or_default())
}
fn files_in(h: &str, c: &Config, home: &str) -> Result<Vec<PathBuf>> {
    let mut out = vec![];
    for p in patterns(h, c, home) {
        for path in glob::glob(&p)? {
            let path = path?;
            if path.is_file()
                && matches!(
                    path.extension().and_then(|x| x.to_str()),
                    Some("jsonl" | "json" | "db")
                )
            {
                if h == "muse" && path.components().any(|x| x.as_os_str() == "subagent") {
                    continue;
                }
                // Also under a `[paths]` directory: the session files beside these hold the conversation.
                if h == "grok"
                    && !matches!(
                        path.file_name().and_then(|x| x.to_str()),
                        Some("usage.json" | "events.jsonl")
                    )
                {
                    continue;
                }
                out.push(path);
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}
/// Readers whose attribution changed, with the revision a store must have read their files at. A store behind it
/// rereads every file of that harness once from the start, so stored rows move to the corrected identity (rows are
/// keyed by response, so nothing is counted twice). Codex 2: responses take their own `thread_id` as session.
/// Antigravity 2: interrupted generations no longer count as malformed.
/// Copilot 2: sessions that never shut down are recorded for coverage.
/// Opencode 2: the session_v2 tables are read, and replace legacy copies of the same messages.
const REREADS: &[(&str, i64)] = &[
    ("codex", 2),
    ("antigravity", 2),
    ("copilot", 2),
    ("opencode", 2),
];

pub fn collect(c: &Config, db: &mut Store) -> Result<()> {
    collect_with_batch_limit(c, db, Duration::from_millis(500))
}

fn collect_with_batch_limit(c: &Config, db: &mut Store, limit: Duration) -> Result<()> {
    for &h in crate::HARNESSES {
        if !c.harnesses.is_empty() && !c.harnesses.iter().any(|x| x == h) {
            continue;
        }
        let revision = REREADS.iter().find(|(x, _)| *x == h).map(|(_, r)| *r);
        let read_at: i64 = db
            .db
            .query_row(
                "SELECT value FROM meta WHERE key=?",
                [format!("reader:{h}")],
                |r| r.get(0),
            )
            .unwrap_or(1);
        let reread = revision.is_some_and(|r| read_at < r);
        let mut count = 0;
        let mut malformed = 0u64;
        let mut error = None;
        let mut unsupported = None;
        match files(h, c) {
            Ok(paths) => {
                count = paths.len();
                let children = if h == "grok" {
                    grok_children(&paths)
                } else {
                    HashSet::new()
                };
                // A session may be read before its parent's `subagents/` entry is, so its usage can already be stored.
                for child in &children {
                    let session = crate::session_id("grok", child);
                    db.db.execute(
                        "INSERT INTO repairs(hour,harness,model,effort,project,session,sidechain) SELECT at/3600*3600,harness,model,effort,project,session,sidechain FROM responses WHERE harness='grok' AND session=?1",
                        [&session],
                    )?;
                    db.db.execute(
                        "DELETE FROM responses WHERE harness='grok' AND session=?1",
                        [&session],
                    )?;
                    grok_repair_events(
                        db,
                        "harness='grok' AND session=?1 AND NOT sidechain",
                        [&session],
                    )?;
                    db.db.execute(
                        "UPDATE events SET sidechain=1 WHERE harness='grok' AND session=?1 AND NOT sidechain",
                        [&session],
                    )?;
                }
                // Give other writers a turn between files, even on a slow first read.
                let mut batch: Option<(Transaction<'_>, Instant)> = None;
                for (i, path) in paths.into_iter().enumerate() {
                    if let Some((tx, _)) =
                        batch.take_if(|(_, start)| i % 64 == 0 || start.elapsed() >= limit)
                    {
                        tx.commit()?;
                    }
                    if h == "grok"
                        && path.file_name().is_some_and(|x| x == "usage.json")
                        && path
                            .parent()
                            .and_then(Path::file_name)
                            .is_some_and(|x| children.contains(x.to_string_lossy().as_ref()))
                    {
                        continue;
                    }
                    let mut file = None;
                    let mut in_batch = batch.is_some();
                    let batch = &mut batch;
                    let result = (|| -> Result<Option<u64>> {
                        let key = path.to_string_lossy();
                        let old = db
                            .db
                            .prepare_cached("SELECT data FROM cursors WHERE path=?")?
                            .query_row([key.as_ref()], |r| r.get::<_, String>(0))
                            .optional()?
                            .filter(|_| !reread)
                            .and_then(|x| serde_json::from_str::<Cursor>(&x).ok());
                        let stat = std::fs::metadata(&path)?;
                        let mut mtime = stat
                            .modified()?
                            .duration_since(std::time::UNIX_EPOCH)?
                            .as_nanos();
                        let mut size = stat.len();
                        // SQLite writes new rows to the `-wal` file and moves them to the database later. An
                        // empty one holds nothing, and reading a database can create it.
                        if path.extension().is_some_and(|x| x == "db")
                            && let Ok(wal) = std::fs::metadata(path.with_extension("db-wal"))
                            && wal.len() > 0
                        {
                            let changed = wal.modified()?.duration_since(std::time::UNIX_EPOCH)?;
                            mtime = mtime.max(changed.as_nanos());
                            size += wal.len();
                        }
                        #[cfg(unix)]
                        let (device, inode) = {
                            use std::os::unix::fs::MetadataExt;
                            (stat.dev(), stat.ino())
                        };
                        #[cfg(not(unix))]
                        let (device, inode) = (0, 0);
                        let document = path.extension().is_some_and(|x| x == "json" || x == "db");
                        if let Some(cursor) = &old
                            && cursor.mtime == mtime
                            && cursor.size == size
                            && cursor.device == device
                            && cursor.inode == inode
                            && (document || cursors::unchanged_tail(&path, cursor)?)
                        {
                            // Older stores lack this row, and a log can grow between stat and read.
                            let stored = db
                                .db
                                .prepare_cached(
                                    "SELECT at,count FROM malformed WHERE harness=? AND file=?",
                                )?
                                .query_row(params![h, key.as_ref()], |r| Ok((r.get(0)?, r.get(1)?)))
                                .optional()?;
                            let changed = i64::try_from(cursor.mtime / 1_000_000_000)?;
                            let expected = (cursor.malformed > 0)
                                .then_some((changed, cursor.malformed as i64));
                            if stored != expected {
                                db.malformed(h, &key, changed, cursor.malformed)?;
                            }
                            return Ok(Some(cursor.malformed));
                        }
                        let mut cursor = old.unwrap_or_default();
                        if document {
                            cursor.malformed = 0;
                        }
                        // Roll back a failed or unsupported file without losing its neighbors.
                        let (tx, _) = match batch {
                            Some(active) => active,
                            slot @ None => slot.insert((
                                Transaction::new_unchecked(&db.db, TransactionBehavior::Immediate)?,
                                Instant::now(),
                            )),
                        };
                        in_batch = true;
                        file = Some(tx.savepoint()?);
                        if path.extension().is_some_and(|x| x == "db") {
                            if h == "antigravity" {
                                cursor.malformed = protobuf::collect(&path, c, db)?;
                            } else {
                                match opencode_sqlite(&path, c, db)? {
                                    Opencode::Read(n) => cursor.malformed = n,
                                    Opencode::Unsupported(reason) => {
                                        unsupported = Some(reason);
                                        return Ok(None);
                                    }
                                }
                            }
                        } else if path.extension().is_some_and(|x| x == "json") {
                            if std::fs::metadata(&path)?.len() > cursors::MAX_LINE as u64 {
                                return Err("JSON document exceeds 8 MiB".into());
                            }
                            let v: Value = serde_json::from_reader(std::fs::File::open(&path)?)?;
                            let mut state = json!({"session":path.file_stem().unwrap_or_default().to_string_lossy(),"cwd":v["directories"][0]});
                            if h == "grok" {
                                grok_state(&mut state, &path, &children);
                            }
                            if let Some(messages) = v["messages"].as_array() {
                                state["session"] = v["sessionId"].clone();
                                for (i, m) in messages.iter().enumerate() {
                                    if !parse(h, m, i as u64, &mut state, c, db)? {
                                        cursor.malformed += 1;
                                    }
                                }
                            } else if !parse(h, &v, 0, &mut state, c, db)? {
                                cursor.malformed += 1;
                            }
                        } else {
                            if cursor.state.is_null() {
                                cursor.state = json!({"session":path.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy(),"file":crate::digest(&key)});
                            }
                            // Only a log that grew can need a newer model name; collection runs often.
                            if h == "grok" && stat.len() != cursor.size {
                                grok_state(&mut cursor.state, &path, &children);
                            }
                            cursor = cursors::read(&path, cursor, |v, offset, state| {
                                if !state.is_object() || state.get("file").is_none() {
                                    *state = json!({"session":path.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy(),"file":crate::digest(&key)});
                                }
                                // A cursor that starts over (a new or replaced file) has just dropped its state.
                                if h == "grok" && state["cwd"].is_null() {
                                    grok_state(state, &path, &children);
                                }
                                let parsed = parse(h, &v, offset, state, c, db)?;
                                sanitize_state(state);
                                Ok(parsed)
                            })?;
                        }
                        if document {
                            cursor.mtime = mtime;
                            cursor.size = size;
                            cursor.device = device;
                            cursor.inode = inode;
                        }
                        db.db.execute(
                            "INSERT OR REPLACE INTO cursors VALUES(?,?)",
                            params![key.as_ref(), serde_json::to_string(&cursor)?],
                        )?;
                        let changed = i64::try_from(cursor.mtime / 1_000_000_000)?;
                        db.malformed(h, &key, changed, cursor.malformed)?;
                        Ok(Some(cursor.malformed))
                    })();
                    // Some SQLite failures roll back the entire transaction.
                    if in_batch && db.db.is_autocommit() {
                        result?;
                        return Err("collection transaction ended unexpectedly".into());
                    }
                    if let Some(file) = file {
                        if matches!(result, Ok(Some(_))) {
                            file.commit()?;
                        } else {
                            // Explicitly roll back and release. Drop would hide a failed rollback.
                            file.finish()?;
                        }
                    }
                    match result {
                        Ok(m) => malformed += m.unwrap_or_default(),
                        Err(e) => {
                            let mid_write = e.to_string().contains("mid-write");
                            if mid_write && h == "antigravity" {
                                protobuf::in_progress(&path, c, db)?;
                            }
                            error = Some(if mid_write {
                                "conversation mid-write; retry next collection"
                            } else {
                                "cannot read usage metadata; check local source format and permissions"
                            });
                        }
                    }
                }
                if let Some((tx, _)) = batch {
                    tx.commit()?;
                }
            }
            Err(_) => error = Some("cannot enumerate source files; check permissions"),
        }
        let (responses, first, last): (i64, Option<i64>, Option<i64>) = db.db.query_row(
            "SELECT count(*),min(at),max(at) FROM responses WHERE harness=?",
            [h],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let stamp = |t: Option<i64>| {
            t.and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        };
        let reason = error.or(unsupported).or(if h == "cursor" {
            Some("no documented local token log")
        } else if count > 0 && responses == 0 {
            Some("usage unknown; no completed usage records found")
        } else {
            None
        });
        let v = json!({"harness":h,"state":if error.is_some(){"error"}else if h=="cursor" || unsupported.is_some(){"unsupported"}else if count==0{"absent"}else{"ok"},"files":count,"responses":responses,"first":stamp(first),"last":stamp(last),"malformed":malformed,"message":reason});
        let data = v.to_string();
        if !db.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sources WHERE harness=? AND data=?)",
            params![h, data],
            |r| r.get::<_, bool>(0),
        )? {
            db.db.execute(
                "INSERT OR REPLACE INTO sources VALUES(?,?)",
                params![h, data],
            )?;
        }
        // A response that moves session, project or sidechain records its old key in `repairs` (the store's
        // `response_moved` trigger, in the same transaction as the move), so an interrupted reread loses nothing and
        // simply runs again.
        if let Some(r) = revision.filter(|_| reread && error.is_none()) {
            db.db.execute(
                "INSERT OR REPLACE INTO meta VALUES(?,?)",
                params![format!("reader:{h}"), r],
            )?;
        }
    }
    Ok(())
}
/// What one opencode database gave: the malformed records it skipped, or why it cannot be read.
enum Opencode {
    Read(u64),
    Unsupported(&'static str),
}
/// Reads the legacy `message` table and the `session_v2` / `session_message` tables, whichever exist. A database
/// opencode migrated keeps its legacy rows beside their copies, under the same message ids, so the newer copy simply
/// replaces the stored response.
fn opencode_sqlite(path: &Path, c: &Config, db: &Store) -> Result<Opencode> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tables = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name IN ('message','session_v2','session_message','session_part')")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let v2 = tables.contains("session_v2") && tables.contains("session_message");
    if !tables.contains("message") && !v2 {
        return Ok(Opencode::Unsupported(
            if tables.contains("session_message") {
                "unsupported opencode schema: session_message without session_v2"
            } else {
                "unsupported opencode schema: no message or session_message table"
            },
        ));
    }
    if tables.contains("message") {
        opencode_legacy(&conn, v2, c, db)?;
    }
    if !v2 {
        return Ok(Opencode::Read(0));
    }
    Ok(Opencode::Read(opencode_v2(
        &conn,
        tables.contains("session_part"),
        c,
        db,
    )?))
}
/// The legacy `message` table. Beside session_v2 it reads only messages the new tables lack: writing a legacy copy
/// over the newer one on every read would flip its project and sidechain back and forth.
fn opencode_legacy(conn: &rusqlite::Connection, v2: bool, c: &Config, db: &Store) -> Result<()> {
    let mut q = conn.prepare(if v2 {
        "SELECT id,session_id,data FROM message WHERE id NOT IN (SELECT id FROM session_message)"
    } else {
        "SELECT id,session_id,data FROM message"
    })?;
    for item in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, session, data) = item?;
        let mut v: Value = serde_json::from_str(&data)?;
        v["id"] = json!(id);
        let mut state = json!({"session":session});
        parse("opencode", &v, 0, &mut state, c, db)?;
    }
    Ok(())
}
/// A JSON counter SQLite extracted: absent is unknown, and anything but a whole number is malformed.
fn sql_count(v: rusqlite::types::Value) -> std::result::Result<Option<i64>, ()> {
    match v {
        rusqlite::types::Value::Null => Ok(None),
        rusqlite::types::Value::Integer(n) => Ok(Some(n)),
        _ => Err(()),
    }
}
/// opencode's current schema (`session_v2`, `session_message`, `session_part`). SQLite extracts the counters from
/// each message's JSON, so no message text, tool input or output is ever read. Assistant content is in
/// `session_part` rows, or inline in `data.content` for messages written before that table existed (an older build
/// can leave both; tool calls are keyed by call id, so neither counts twice).
fn opencode_v2(conn: &rusqlite::Connection, parts: bool, c: &Config, db: &Store) -> Result<u64> {
    let mut malformed = 0;
    let mut bases: std::collections::HashMap<String, Row> = std::collections::HashMap::new();
    let mut q = conn.prepare(
        "WITH m AS (SELECT id,session_id,type,time_created,CASE WHEN json_valid(data) THEN data END data
                    FROM session_message WHERE type IN ('assistant','compaction')),
              s AS (SELECT id,directory,parent_id,CASE WHEN json_valid(model) THEN model END model FROM session_v2)
         SELECT m.id,m.session_id,m.type,m.data IS NULL,coalesce(json_extract(m.data,'$.time.created'),m.time_created),
                coalesce(json_extract(m.data,'$.model.id'),json_extract(s.model,'$.id')),coalesce(s.directory,''),
                s.parent_id IS NOT NULL,json_type(m.data,'$.tokens'),json_extract(m.data,'$.tokens.input'),
                json_extract(m.data,'$.tokens.cache.read'),json_extract(m.data,'$.tokens.cache.write'),
                json_extract(m.data,'$.tokens.output'),json_extract(m.data,'$.tokens.reasoning'),
                json_extract(m.data,'$.cost'),coalesce(json_type(m.data,'$.error'),'null')!='null',
                json_extract(m.data,'$.status')
         FROM m LEFT JOIN s ON s.id=m.session_id",
    )?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if row.get::<_, bool>(3)? {
            malformed += 1;
            continue;
        }
        let Some(project) = c.project(&row.get::<_, String>(6)?) else {
            continue;
        };
        let typ: String = row.get(2)?;
        let model = row.get::<_, Option<String>>(5).ok().flatten();
        let mut r = Row {
            harness: "opencode".into(),
            id: id.clone(),
            at: sql_count(row.get(4)?).ok().flatten().unwrap_or(0) / 1000,
            session: crate::session_id("opencode", &row.get::<_, String>(1)?),
            project,
            model: model.as_deref().map_or("unknown".into(), bounded),
            sidechain: row.get(7)?,
            ..Row::default()
        };
        if row.get::<_, bool>(15)? {
            db.event(&r, &id, "apiErrors")?;
        }
        if typ == "compaction"
            && row.get::<_, Option<String>>(16).ok().flatten().as_deref() == Some("completed")
        {
            db.event(&r, &id, "compactions")?;
        }
        if typ == "assistant" {
            bases.insert(id.clone(), r.clone());
        }
        // A message without tokens has not finished its response yet; the next read after it does counts it.
        match row.get::<_, Option<String>>(8)?.as_deref() {
            None => continue,
            Some("object") => {}
            Some(_) => {
                malformed += 1;
                continue;
            }
        }
        let counted = (|| -> std::result::Result<(), ()> {
            r.input = sql_count(row.get(9).map_err(|_| ())?)?;
            r.cache_read = sql_count(row.get(10).map_err(|_| ())?)?;
            r.cache_write5m = sql_count(row.get(11).map_err(|_| ())?)?;
            r.cache_write1h = Some(0);
            r.reasoning = sql_count(row.get(13).map_err(|_| ())?)?;
            r.output = add(sql_count(row.get(12).map_err(|_| ())?)?, r.reasoning);
            r.context = add(add(r.input, r.cache_read), r.cache_write5m);
            r.reported_cost_usd = match row.get(14).map_err(|_| ())? {
                rusqlite::types::Value::Null => None,
                rusqlite::types::Value::Integer(n) => Some(n as f64),
                rusqlite::types::Value::Real(x) => Some(x),
                _ => return Err(()),
            };
            Ok(())
        })();
        if counted.is_ok() && valid(&r) {
            db.upsert(&r)?;
        } else {
            malformed += 1;
        }
    }
    // Each tool row: message id, call id, status, and its completion (else start) time in milliseconds.
    let inline = "SELECT m.id,json_extract(t.value,'$.id'),json_extract(t.value,'$.state.status'),
                         coalesce(json_extract(t.value,'$.time.completed'),json_extract(t.value,'$.time.created')),t.key
                  FROM (SELECT id,CASE WHEN json_valid(data) THEN data END data FROM session_message WHERE type='assistant') m,
                       json_each(m.data,'$.content') t
                  WHERE json_extract(CASE WHEN t.type='object' THEN t.value END,'$.type')='tool'";
    let split = "SELECT message_id,call_id,json_extract(data,'$.state.status'),
                        coalesce(json_extract(data,'$.time.completed'),json_extract(data,'$.time.created'),time_created),ordinal
                 FROM (SELECT message_id,call_id,ordinal,time_created,CASE WHEN json_valid(data) THEN data END data
                       FROM session_part WHERE type='tool')
                 WHERE data IS NOT NULL";
    for sql in std::iter::once(inline).chain(parts.then_some(split)) {
        let mut q = conn.prepare(sql)?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            let message: String = row.get(0)?;
            let Some(base) = bases.get(&message) else {
                continue;
            };
            let mut r = base.clone();
            if let Ok(Some(at)) = sql_count(row.get(3)?) {
                r.at = at / 1000;
            }
            let call = row
                .get::<_, Option<String>>(1)
                .ok()
                .flatten()
                .filter(|x| !x.is_empty())
                .unwrap_or_else(|| format!("{message}:{}", row.get::<_, i64>(4).unwrap_or(0)));
            db.event(&r, &call, "toolCalls")?;
            if row.get::<_, Option<String>>(2).ok().flatten().as_deref() == Some("error") {
                db.event(&r, &call, "toolErrors")?;
            }
        }
    }
    Ok(malformed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(h: &str, name: &str) -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(&dir.path().join("monitor.sqlite")).unwrap();
        let mut c = Config {
            harnesses: vec![h.into()],
            ..Config::default()
        };
        c.paths.insert(
            h.into(),
            format!(
                "{}/../../fixtures/monitor/{name}",
                env!("CARGO_MANIFEST_DIR")
            ),
        );
        collect(&c, &mut db).unwrap();
        collect(&c, &mut db).unwrap();
        (dir, db)
    }
    fn usage(db: &Store) -> (i64, i64, i64) {
        db.db
            .query_row(
                "SELECT count(*),sum(input),sum(output) FROM responses",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
    }
    fn claude_logs(dir: &Path) -> Config {
        let mut c = Config {
            harnesses: vec!["claude".into()],
            ..Config::default()
        };
        c.paths
            .insert("claude".into(), format!("{}/*.jsonl", dir.display()));
        c
    }
    const CLAUDE: &str = include_str!("../../../../fixtures/monitor/claude.jsonl");

    #[test]
    fn unchanged_logs_write_nothing_and_resume_at_the_last_complete_line() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let c = claude_logs(dir.path());
        let path = dir.path().join("session.jsonl");
        let mut db = Store::open(&dir.path().join("monitor.sqlite")).unwrap();
        let (first, second) = CLAUDE.split_once('\n').unwrap();
        std::fs::write(&path, format!("bad\n{first}\n{{")).unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (1, 100, 10));
        db.db.execute("DELETE FROM malformed", []).unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(coverage(&db, "claude", None)["malformed"], 1);
        for update in ["UPDATE malformed SET at=0", "UPDATE malformed SET count=2"] {
            db.db.execute(update, []).unwrap();
            collect(&c, &mut db).unwrap();
            assert_eq!(coverage(&db, "claude", None)["malformed"], 1);
        }
        let before = db.db.total_changes();
        db.db.pragma_update(None, "query_only", true).unwrap();
        collect(&c, &mut db).unwrap();
        db.db.pragma_update(None, "query_only", false).unwrap();
        assert_eq!(db.db.total_changes(), before);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(&second.as_bytes()[1..]).unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (1, 100, 20));
        assert_eq!(db.source_values().unwrap()[0]["malformed"], 1);
        let after = db.db.total_changes();
        collect(&c, &mut db).unwrap();
        assert_eq!(db.db.total_changes(), after);

        std::fs::write(&path, format!("{first}\n")).unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (1, 100, 10));
        assert_eq!(db.source_values().unwrap()[0]["malformed"], 0);
        db.malformed("claude", &path.to_string_lossy(), 0, 1)
            .unwrap();
        collect(&c, &mut db).unwrap();
        let remaining: i64 = db
            .db
            .query_one("SELECT count(*) FROM malformed", [], |r| r.get(0))
            .unwrap();
        assert_eq!(remaining, 0);
        let modified = file.metadata().unwrap().modified().unwrap();
        let mut replacement = std::fs::File::create(&path).unwrap();
        writeln!(replacement, "{}", first.replace("response1", "response2")).unwrap();
        replacement.set_modified(modified).unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (2, 200, 20));
    }

    #[test]
    fn partial_line_completed_in_place_at_the_same_size_and_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let c = claude_logs(dir.path());
        let path = dir.path().join("session.jsonl");
        let mut db = Store::open(&dir.path().join("monitor.sqlite")).unwrap();
        let complete = format!("{}\n", CLAUDE.trim_end());
        std::fs::write(&path, format!("{} ", CLAUDE.trim_end())).unwrap();
        let modified = path.metadata().unwrap().modified().unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (1, 100, 10));
        std::fs::write(&path, complete).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (1, 100, 20));
    }

    fn three_logs(dir: &Path) -> Config {
        for id in ["a", "b", "c"] {
            std::fs::write(
                dir.join(format!("{id}.jsonl")),
                CLAUDE.replace("response1", id),
            )
            .unwrap();
        }
        claude_logs(dir)
    }

    fn fail_second_cursor(db: &Store) {
        db.db
            .execute_batch(
                "CREATE TEMP TRIGGER fail BEFORE INSERT ON cursors
                 WHEN new.path LIKE '%b.jsonl' BEGIN SELECT RAISE(ABORT, 'failed'); END;",
            )
            .unwrap();
    }

    #[test]
    fn failed_file_rolls_back_without_losing_its_neighbors() {
        let dir = tempfile::tempdir().unwrap();
        let c = three_logs(dir.path());
        let mut db = Store::open(&dir.path().join("monitor.sqlite")).unwrap();
        fail_second_cursor(&db);
        collect(&c, &mut db).unwrap();
        assert_eq!(db.source_values().unwrap()[0]["state"], "error");
        assert_eq!(usage(&db), (2, 200, 40));
        db.db.execute_batch("DROP TRIGGER fail").unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (3, 300, 60));
    }

    fn interrupt_second_file(db: &Store) {
        db.db
            .execute_batch(
                "CREATE TEMP TRIGGER interrupt AFTER INSERT ON cursors
                 WHEN new.path LIKE '%b.jsonl' BEGIN SELECT RAISE(ROLLBACK, 'interrupted'); END;",
            )
            .unwrap();
    }

    fn assert_empty_batch(db: &Store) {
        for table in ["responses", "events", "cursors"] {
            let n: i64 = db
                .db
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{table}");
        }
    }

    #[test]
    fn interrupted_batch_replays_rows_and_cursors_together() {
        let dir = tempfile::tempdir().unwrap();
        let c = three_logs(dir.path());
        let path = dir.path().join("monitor.sqlite");
        let mut db = Store::open(&path).unwrap();
        interrupt_second_file(&db);
        let err = collect_with_batch_limit(&c, &mut db, Duration::MAX).unwrap_err();
        assert_eq!(err.to_string(), "interrupted");
        drop(db);
        let mut db = Store::open(&path).unwrap();
        assert_empty_batch(&db);
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (3, 300, 60));
        let after = db.db.total_changes();
        collect(&c, &mut db).unwrap();
        assert_eq!(db.db.total_changes(), after);
    }

    #[test]
    fn elapsed_limit_commits_before_the_next_file_fails() {
        let dir = tempfile::tempdir().unwrap();
        let c = three_logs(dir.path());
        let path = dir.path().join("monitor.sqlite");
        let mut db = Store::open(&path).unwrap();
        interrupt_second_file(&db);
        assert!(collect_with_batch_limit(&c, &mut db, Duration::ZERO).is_err());
        drop(db);
        let mut db = Store::open(&path).unwrap();
        assert_eq!(usage(&db), (1, 100, 20));
        let cursor: String = db
            .db
            .query_one("SELECT path FROM cursors", [], |r| r.get(0))
            .unwrap();
        assert!(cursor.ends_with("a.jsonl"));
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (3, 300, 60));
    }

    #[test]
    fn failed_savepoint_rollback_aborts_the_batch() {
        use rusqlite::ffi;
        use std::ffi::{CStr, c_char, c_int, c_void};

        unsafe extern "C" fn deny_rollback_to(
            _: *mut c_void,
            action: c_int,
            op: *const c_char,
            _: *const c_char,
            _: *const c_char,
            _: *const c_char,
        ) -> c_int {
            // SAFETY: SQLite supplies the savepoint operation as a nul-terminated string.
            if action == ffi::SQLITE_SAVEPOINT && unsafe { CStr::from_ptr(op) } == c"ROLLBACK" {
                ffi::SQLITE_DENY
            } else {
                ffi::SQLITE_OK
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let c = three_logs(dir.path());
        let path = dir.path().join("monitor.sqlite");
        let mut db = Store::open(&path).unwrap();
        fail_second_cursor(&db);
        // SAFETY: The connection stays open and the callback borrows no Rust state.
        let rc = unsafe {
            ffi::sqlite3_set_authorizer(
                db.db.handle(),
                Some(deny_rollback_to),
                std::ptr::null_mut(),
            )
        };
        assert_eq!(rc, ffi::SQLITE_OK);
        let err = collect_with_batch_limit(&c, &mut db, Duration::MAX).unwrap_err();
        assert_eq!(
            err.downcast_ref::<rusqlite::Error>()
                .unwrap()
                .sqlite_error_code(),
            Some(rusqlite::ErrorCode::AuthorizationForStatementDenied)
        );
        assert!(db.db.is_autocommit());
        drop(db);
        assert_empty_batch(&Store::open(&path).unwrap());
    }

    #[test]
    fn claude_last_block_and_split() {
        let (_d, db) = fixture("claude", "claude.jsonl");
        assert_eq!(usage(&db), (1, 100, 20));
        let split: (i64, i64) = db
            .db
            .query_row("SELECT write5,write1 FROM responses", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(split, (20, 10));
        let n: i64 = db
            .db
            .query_row("SELECT count(*) FROM events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }
    #[test]
    fn codex_records_ignore_cumulative_and_archive() {
        let (_d, db) = fixture("codex", "codex.jsonl");
        assert_eq!(usage(&db), (1, 60, 20));
        let mut state = json!({});
        let c = Config::default();
        for (i, l) in include_str!("../../../../fixtures/monitor/codex.jsonl")
            .lines()
            .enumerate()
        {
            parse(
                "codex",
                &serde_json::from_str(l).unwrap(),
                i as u64,
                &mut state,
                &c,
                &db,
            )
            .unwrap();
        }
        assert_eq!(usage(&db), (1, 60, 20));
    }
    #[test]
    fn codex_responses_take_their_own_thread_as_session() {
        let d = tempfile::tempdir().unwrap();
        let db = Store::open(&d.path().join("db")).unwrap();
        let mut state = json!({});
        let lines = [
            json!({"timestamp":"2026-10-30T10:00:00Z","type":"session_meta","payload":{"id":"parent-session","cwd":"/example"}}),
            json!({"timestamp":"2026-10-30T10:00:01Z","type":"turn_context","payload":{"model":"gpt-6.1-sol","cwd":"/example"}}),
            json!({"timestamp":"2026-10-30T10:00:02Z","type":"token_usage_record","payload":{"response_id":"response-parent","thread_id":"parent-session","usage":{"input_tokens":100,"cached_input_tokens":50,"output_tokens":10,"reasoning_output_tokens":2}}}),
            json!({"timestamp":"2026-10-30T10:00:03Z","type":"token_usage_record","payload":{"response_id":"response-child","thread_id":"child-session","usage":{"input_tokens":200,"cached_input_tokens":100,"output_tokens":20,"reasoning_output_tokens":4}}}),
            json!({"timestamp":"2026-10-30T10:00:04Z","type":"token_usage_record","payload":{"response_id":"response-bare","usage":{"input_tokens":10,"output_tokens":1}}}),
        ];
        // Replaying the rollout (a reread after the tail changed) must not add or move anything.
        for _ in 0..2 {
            for (i, v) in lines.iter().enumerate() {
                parse("codex", v, i as u64, &mut state, &Config::default(), &db).unwrap();
            }
        }
        let session = |id: &str| -> String {
            db.db
                .query_row("SELECT session FROM responses WHERE id=?", [id], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        let digest =
            |native: &str| format!("s-{}", &crate::digest(&format!("codex:{native}"))[..12]);
        assert_eq!(session("response-parent"), digest("parent-session"));
        assert_eq!(session("response-child"), digest("child-session"));
        assert_eq!(session("response-bare"), digest("parent-session"));
        assert_eq!(usage(&db), (3, 50 + 100 + 10, 31));
    }
    #[test]
    fn a_store_read_before_thread_attribution_rereads_codex_once() {
        let (dir, mut db) = fixture("codex", "codex.jsonl");
        db.db
            .execute_batch(
                "UPDATE responses SET session='s-stale'; DELETE FROM meta; DELETE FROM repairs",
            )
            .unwrap();
        let mut c = Config {
            harnesses: vec!["codex".into()],
            ..Config::default()
        };
        c.paths.insert(
            "codex".into(),
            format!(
                "{}/../../fixtures/monitor/codex.jsonl",
                env!("CARGO_MANIFEST_DIR")
            ),
        );
        collect(&c, &mut db).unwrap();
        let stale: i64 = db
            .db
            .query_row(
                "SELECT count(*) FROM responses WHERE session='s-stale'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!((stale, usage(&db)), (0, (1, 60, 20)));
        let repairs: Vec<String> = db
            .db
            .prepare("SELECT session FROM repairs")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(
            repairs,
            ["s-stale"],
            "the old key is kept for the app's copy"
        );
        db.db
            .execute_batch("UPDATE responses SET session='s-stale'")
            .unwrap();
        collect(&c, &mut db).unwrap();
        let kept: i64 = db
            .db
            .query_row(
                "SELECT count(*) FROM responses WHERE session='s-stale'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            kept, 1,
            "a store already at the revision resumes from its cursors"
        );
        drop(dir);
    }
    #[test]
    fn antigravity_conversations_run_by_t3_are_found_and_counted_once() {
        let home = tempfile::tempdir().unwrap();
        let roots = [
            home.path().join(".gemini/antigravity/conversations"),
            home.path()
                .join(".t3/userdata/providers/antigravity/ab12/antigravity-acp/conversations"),
        ];
        for root in &roots {
            std::fs::create_dir_all(root).unwrap();
        }
        // The same conversation copied into both roots, and one only T3 has.
        for (root, name) in [
            (&roots[0], "shared"),
            (&roots[1], "shared"),
            (&roots[1], "t3-only"),
        ] {
            protobuf::tests::conversation(&root.join(format!("{name}.db")));
        }
        let found = files_in(
            "antigravity",
            &Config::default(),
            &home.path().to_string_lossy(),
        )
        .unwrap();
        assert_eq!(found.len(), 3);
        let db = Store::open(&home.path().join("monitor.sqlite")).unwrap();
        for _ in 0..2 {
            for path in &found {
                protobuf::collect(path, &Config::default(), &db).unwrap();
            }
        }
        assert_eq!(usage(&db), (2, 200, 50));
    }
    #[test]
    fn codex_legacy_growing_only() {
        let d = tempfile::tempdir().unwrap();
        let db = Store::open(&d.path().join("db")).unwrap();
        let mut state = json!({"session":"s","model":"gpt-6.1-sol"});
        for total in [100, 100, 150] {
            let v = json!({"timestamp":"2026-10-30T10:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":total},"last_token_usage":{"input_tokens":40,"output_tokens":10}}}});
            parse("codex", &v, 0, &mut state, &Config::default(), &db).unwrap();
        }
        assert_eq!(usage(&db), (2, 80, 20));
    }
    #[test]
    fn quota_snapshots_and_live_readings_share_window_identity() {
        let d = tempfile::tempdir().unwrap();
        let db = Store::open(&d.path().join("db")).unwrap();
        let mut state = json!({"has_records":true});
        let v = json!({"type":"event_msg","timestamp":"2026-10-30T10:00:00Z","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"used_percent":19,"window_minutes":10080,"resets_at":1793354400}}}});
        parse("codex", &v, 0, &mut state, &Config::default(), &db).unwrap();
        db.readings(&json!({"harnesses":[{"harness":"codex","fetchedAt":"2026-10-30T10:01:00Z","windows":[{"id":"primary","kind":"weekly","percent":20}]}]})).unwrap();
        let report = crate::limits::report(&db).unwrap();
        assert_eq!(report.as_array().unwrap().len(), 1);
        assert_eq!(report[0]["percent"], 20);
    }
    #[test]
    fn gemini_updates() {
        let (_d, db) = fixture("gemini", "gemini.jsonl");
        assert_eq!(usage(&db), (1, 80, 25));
    }
    #[test]
    fn copilot_shutdown_last_wins() {
        let (_d, db) = fixture("copilot", "copilot.jsonl");
        assert_eq!(usage(&db), (1, 80, 30));
    }
    fn opencode_source(db: &Store) -> Value {
        let source: String = db
            .db
            .query_row(
                "SELECT data FROM sources WHERE harness='opencode'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        serde_json::from_str(&source).unwrap()
    }
    fn opencode_fixture(dir: &Path, schema: &str) -> (Config, Store) {
        let path = dir.join("opencode.db");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(schema)
            .unwrap();
        let mut c = Config {
            harnesses: vec!["opencode".into()],
            ..Config::default()
        };
        c.paths
            .insert("opencode".into(), path.display().to_string());
        (c, Store::open(&dir.join("monitor.sqlite")).unwrap())
    }
    #[test]
    fn a_relative_opencode_db_is_in_its_data_directory() {
        let db = |name: Option<&str>| super::opencode_db(Path::new("/data"), name.map(Into::into));
        assert_eq!(db(None), Path::new("/data/opencode/opencode.db"));
        assert_eq!(db(Some("")), Path::new("/data/opencode/opencode.db"));
        assert_eq!(db(Some("work.db")), Path::new("/data/opencode/work.db"));
        #[cfg(unix)]
        assert_eq!(db(Some("/other/work.db")), Path::new("/other/work.db"));
    }
    #[test]
    fn opencode_rows_still_in_the_wal_file_are_read_on_the_next_run() {
        let dir = tempfile::tempdir().unwrap();
        let (c, mut db) = opencode_fixture(dir.path(), OPENCODE_V2);
        let path = dir.path().join("opencode.db");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        let t = 1_793_354_400_000_i64;
        conn.execute(
            "INSERT INTO session_v2 VALUES('ses','p',NULL,'/work','{\"id\":\"gpt-6.1-sol\"}',?,?)",
            params![t, t],
        )
        .unwrap();
        let message = |id: &str| {
            conn.execute(
                "INSERT INTO session_message VALUES(?,'ses','assistant',0,?,?,?)",
                params![id, t, t, json!({"model": {"id": "gpt-6.1-sol"}, "content": [],
                    "tokens": {"input": 100, "output": 20, "reasoning": 0, "cache": {"read": 0, "write": 0}},
                    "time": {"created": t}}).to_string()],
            )
            .unwrap();
        };
        message("first");
        collect(&c, &mut db).unwrap();
        assert_eq!(opencode_source(&db)["responses"], 1);
        let before = std::fs::metadata(&path).unwrap();
        message("second");
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(
            (before.len(), before.modified().unwrap()),
            (after.len(), after.modified().unwrap()),
            "the new row is only in the wal file"
        );
        collect(&c, &mut db).unwrap();
        assert_eq!(opencode_source(&db)["responses"], 2);
    }
    #[test]
    fn opencode_without_a_known_message_table_is_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        let (c, mut db) = opencode_fixture(
            dir.path(),
            "CREATE TABLE session_message(id TEXT, data TEXT);",
        );
        for _ in 0..2 {
            collect(&c, &mut db).unwrap();
            let source = opencode_source(&db);
            assert_eq!(source["state"], "unsupported");
            assert!(
                source["message"]
                    .as_str()
                    .unwrap()
                    .contains("session_message without session_v2")
            );
            assert_eq!(source["malformed"], 0);
        }
    }
    /// The tables as opencode's migrations create them (`packages/core/src/session/sql.ts`), cut to the columns
    /// Monitor reads plus their keys; `message` is the legacy table a migrated database keeps.
    const OPENCODE_V2: &str = "
        CREATE TABLE session_v2(id TEXT PRIMARY KEY, project_id TEXT NOT NULL, parent_id TEXT, directory TEXT NOT NULL,
            model TEXT, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL);
        CREATE TABLE session_message(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, type TEXT NOT NULL, seq INTEGER NOT NULL,
            time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, data TEXT NOT NULL);
        CREATE TABLE session_part(message_id TEXT NOT NULL, session_id TEXT NOT NULL, ordinal INTEGER NOT NULL,
            type TEXT NOT NULL, call_id TEXT, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL,
            data TEXT NOT NULL, PRIMARY KEY(message_id, ordinal));
        CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL, data TEXT NOT NULL);";
    #[test]
    fn opencode_session_v2_reads_usage_tools_and_errors_beside_legacy_rows() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("web");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let (c, mut db) = opencode_fixture(dir.path(), OPENCODE_V2);
        let t = 1_793_354_400_000_i64;
        let conn = rusqlite::Connection::open(dir.path().join("opencode.db")).unwrap();
        let session = |id: &str, parent: Option<&str>| {
            conn.execute(
                "INSERT INTO session_v2 VALUES(?,'p',?,?,'{\"id\":\"claude-fable-5-2\",\"providerID\":\"anthropic\"}',?,?)",
                params![id, parent, repo.join("src").display().to_string(), t, t],
            )
            .unwrap();
        };
        session("ses_root", None);
        session("ses_child", Some("ses_root"));
        let message = |id: &str, session: &str, typ: &str, seq: i64, data: Value| {
            conn.execute(
                "INSERT INTO session_message VALUES(?,?,?,?,?,?,?)",
                params![id, session, typ, seq, t, t, data.to_string()],
            )
            .unwrap();
        };
        let tokens = |input: i64| json!({"input": input, "output": 20, "reasoning": 5, "cache": {"read": 50, "write": 10}});
        message(
            "msg_user",
            "ses_root",
            "user",
            0,
            json!({"text": "hello", "time": {"created": t}}),
        );
        // Inline content, from before session_part: one finished tool and one failed one.
        message(
            "msg_a",
            "ses_root",
            "assistant",
            1,
            json!({"agent": "build", "model": {"id": "gpt-6.1-sol", "providerID": "openai"},
            "content": [{"type": "text", "text": "x"}, {"type": "tool", "id": "call_1", "name": "read", "state": {"status": "completed"}, "time": {"created": t}},
                        {"type": "tool", "id": "call_2", "name": "shell", "state": {"status": "error"}, "time": {"created": t, "completed": t + 60_000}}],
            "cost": 0.25, "tokens": tokens(100), "time": {"created": t}}),
        );
        // Split content: its tool lives in session_part; an API error and no reported cost.
        message(
            "msg_b",
            "ses_child",
            "assistant",
            0,
            json!({"agent": "general", "model": {"id": "gpt-6.1-sol", "providerID": "openai"},
            "content": [], "tokens": tokens(200), "error": {"type": "provider", "message": "x"}, "time": {"created": t + 3_600_000}}),
        );
        // Still streaming: no tokens yet, so no response.
        message(
            "msg_c",
            "ses_root",
            "assistant",
            2,
            json!({"agent": "build", "model": {"id": "gpt-6.1-sol", "providerID": "openai"},
            "content": [], "time": {"created": t}}),
        );
        // A compaction's own request, with no model of its own: the session's model.
        message(
            "msg_d",
            "ses_root",
            "compaction",
            3,
            json!({"status": "completed", "reason": "auto", "summary": "s",
            "tokens": tokens(300), "cost": 0, "time": {"created": t}}),
        );
        message(
            "msg_e",
            "ses_root",
            "assistant",
            4,
            json!({"agent": "build", "model": {"id": "gpt-6.1-sol", "providerID": "openai"},
            "content": [], "tokens": tokens(-1), "time": {"created": t}}),
        );
        conn.execute(
            "INSERT INTO session_message VALUES('msg_f','ses_root','assistant',5,?,?,'{not json')",
            params![t, t],
        )
        .unwrap();
        for (ordinal, call, status) in [(0, "call_3", "error"), (1, "call_3", "error")] {
            conn.execute(
                "INSERT INTO session_part VALUES('msg_b','ses_child',?,'tool',?,?,?,?)",
                params![ordinal, call, t, t, json!({"type": "tool", "id": call, "name": "edit", "state": {"status": status}, "time": {"created": t}}).to_string()],
            )
            .unwrap();
        }
        // The legacy copy of msg_a (replaced by its newer copy) and a legacy-only message.
        for (id, input) in [("msg_a", 1), ("msg_old", 7)] {
            conn.execute(
                "INSERT INTO message VALUES(?,'ses_root',?,?,?)",
                params![id, t, t, json!({"role": "assistant", "modelID": "gpt-6.1-sol", "time": {"created": t},
                    "tokens": {"input": input, "output": 1, "reasoning": 0, "cache": {"read": 0, "write": 0}}}).to_string()],
            )
            .unwrap();
        }
        drop(conn);
        collect(&c, &mut db).unwrap();
        collect(&c, &mut db).unwrap();
        let source = opencode_source(&db);
        assert_eq!(source["state"], "ok");
        assert_eq!(source["malformed"], 2);
        let rows: Vec<Value> = db
            .db
            .prepare("SELECT json_array(id,input,read,write5,output,cost,sidechain,project,model) FROM responses ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok(serde_json::from_str(&r.get::<_, String>(0)?).unwrap()))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                json!(["msg_a", 100, 50, 10, 25, 0.25, 0, "web", "gpt-6.1-sol"]),
                json!(["msg_b", 200, 50, 10, 25, null, 1, "web", "gpt-6.1-sol"]),
                json!(["msg_d", 300, 50, 10, 25, 0.0, 0, "web", "claude-fable-5-2"]),
                json!(["msg_old", 7, 0, 0, 1, null, 0, null, "gpt-6.1-sol"]),
            ]
        );
        let events: Vec<(String, String, String, i64)> = db
            .db
            .prepare("SELECT id,kind,session,at FROM events ORDER BY id,kind")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let root = crate::session_id("opencode", "ses_root");
        let child = crate::session_id("opencode", "ses_child");
        let at = t / 1000;
        assert_eq!(
            events,
            [
                ("call_1".into(), "toolCalls".into(), root.clone(), at),
                ("call_2".into(), "toolCalls".into(), root.clone(), at + 60),
                ("call_2".into(), "toolErrors".into(), root.clone(), at + 60),
                ("call_3".into(), "toolCalls".into(), child.clone(), at),
                ("call_3".into(), "toolErrors".into(), child.clone(), at),
                ("msg_b".into(), "apiErrors".into(), child, at + 3600),
                ("msg_d".into(), "compactions".into(), root, at),
            ]
        );
    }
    #[test]
    fn a_store_read_before_session_v2_rereads_opencode_and_repairs_the_legacy_key() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("web");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let (c, mut db) = opencode_fixture(dir.path(), OPENCODE_V2);
        let t = 1_793_354_400_000_i64;
        let conn = rusqlite::Connection::open(dir.path().join("opencode.db")).unwrap();
        conn.execute(
            "INSERT INTO session_v2 VALUES('ses_root','p',NULL,?,NULL,?,?)",
            params![repo.display().to_string(), t, t],
        )
        .unwrap();
        let tokens =
            json!({"input": 100, "output": 20, "reasoning": 0, "cache": {"read": 0, "write": 0}});
        conn.execute(
            "INSERT INTO session_message VALUES('msg_a','ses_root','assistant',0,?,?,?)",
            params![
                t,
                t,
                json!({"model": {"id": "gpt-6.1-sol", "providerID": "openai"}, "content": [],
                "tokens": tokens, "time": {"created": t}})
                .to_string()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO message VALUES('msg_a','ses_root',?,?,?)",
            params![t, t, json!({"role": "assistant", "modelID": "gpt-6.1-sol", "time": {"created": t},
                "tokens": {"input": 1, "output": 1, "reasoning": 0, "cache": {"read": 0, "write": 0}}}).to_string()],
        )
        .unwrap();
        drop(conn);
        collect(&c, &mut db).unwrap();
        // What a store kept from the legacy reader alone: no project, and cursors that say the file is read.
        db.db
            .execute_batch(
                "UPDATE responses SET project=NULL, input=1; DELETE FROM meta; DELETE FROM repairs",
            )
            .unwrap();
        let state = |db: &Store| -> (Value, Vec<Option<String>>) {
            let row = db
                .db
                .query_row(
                    "SELECT json_array(input,project) FROM responses WHERE id='msg_a'",
                    [],
                    |r| Ok(serde_json::from_str(&r.get::<_, String>(0)?).unwrap()),
                )
                .unwrap();
            let repairs = db
                .db
                .prepare("SELECT project FROM repairs ORDER BY id")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            (row, repairs)
        };
        collect(&c, &mut db).unwrap();
        assert_eq!(
            state(&db),
            (json!([100, "web"]), vec![None]),
            "the unchanged database is reread, and the legacy key is kept for the app's copy"
        );
        db.db.execute_batch("DELETE FROM meta").unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(
            state(&db).1,
            vec![None],
            "rereading again moves nothing: the legacy copy never overwrites the newer one"
        );
    }
    fn coverage(db: &Store, harness: &str, project: Option<&str>) -> Value {
        let report = crate::report::report(
            db,
            crate::report::Options {
                since: Some("2026-10-01"),
                project,
                utc: true,
                ..Default::default()
            },
        )
        .unwrap();
        report["coverage"][harness].clone()
    }
    #[test]
    fn copilot_coverage_counts_sessions_that_never_shut_down_and_malformed_lines() {
        let d = tempfile::tempdir().unwrap();
        let line = |typ: &str, data: Value| {
            json!({"type": typ, "timestamp": "2026-10-30T10:00:00Z", "data": data}).to_string()
                + "\n"
        };
        let start = |session: &str| {
            line(
                "session.start",
                json!({"sessionId": session, "context": {"cwd": "/work/project"}}),
            )
        };
        let tool = line(
            "tool.execution_complete",
            json!({"toolCallId": "t1", "success": true}),
        );
        let shutdown = line(
            "session.shutdown",
            json!({"modelMetrics": {"gpt-6.1-sol": {"usage": {"inputTokens": 100, "outputTokens": 10}}}}),
        );
        for (name, body) in [
            ("done", start("done") + &tool + &shutdown),
            ("open", start("open") + &tool + "not json\n"),
        ] {
            let dir = d.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("events.jsonl"), body).unwrap();
        }
        let mut db = Store::open(&d.path().join("monitor.sqlite")).unwrap();
        let mut c = Config {
            harnesses: vec!["copilot".into()],
            ..Config::default()
        };
        c.paths.insert(
            "copilot".into(),
            format!("{}/*/events.jsonl", d.path().display()),
        );
        collect(&c, &mut db).unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(
            coverage(&db, "copilot", None),
            json!({"complete": false, "sessions": 1, "unfinished": 1, "malformed": 1, "unknown": [], "reason": null})
        );
        assert_eq!(
            coverage(&db, "copilot", Some("project")),
            json!({"complete": false, "sessions": 1, "unfinished": 1, "malformed": null,
                   "unknown": ["malformed records: they have no project"], "reason": null})
        );
        assert_eq!(coverage(&db, "copilot", Some("other"))["unfinished"], 0);
        // The open session shuts down: its usage is final, and the store keeps the malformed line it skipped.
        let open = d.path().join("open/events.jsonl");
        let body = std::fs::read_to_string(&open).unwrap() + &shutdown;
        std::fs::write(&open, body).unwrap();
        collect(&c, &mut db).unwrap();
        let after = coverage(&db, "copilot", None);
        assert_eq!(
            (
                after["sessions"].clone(),
                after["unfinished"].clone(),
                after["malformed"].clone()
            ),
            (json!(2), json!(0), json!(1))
        );
    }
    #[test]
    fn antigravity_coverage_counts_a_conversation_skipped_mid_write_until_it_is_read() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("conversation.db");
        protobuf::tests::conversation(&path);
        let conn = rusqlite::Connection::open(&path).unwrap();
        let data: Vec<u8> = conn
            .query_row("SELECT data FROM gen_metadata", [], |r| r.get(0))
            .unwrap();
        conn.execute("INSERT INTO gen_metadata VALUES(1,?)", [&data])
            .unwrap();
        let mut db = Store::open(&d.path().join("monitor.sqlite")).unwrap();
        let mut c = Config {
            harnesses: vec!["antigravity".into()],
            ..Config::default()
        };
        c.paths
            .insert("antigravity".into(), path.display().to_string());
        collect(&c, &mut db).unwrap();
        let during = coverage(&db, "antigravity", None);
        assert_eq!(during["unfinished"], 1);
        assert_eq!(during["complete"], false);
        assert!(during["reason"].as_str().unwrap().contains("mid-write"));
        let step: Vec<u8> = conn
            .query_row("SELECT metadata FROM steps", [], |r| r.get(0))
            .unwrap();
        conn.execute("INSERT INTO steps VALUES(1,15,?)", [&step])
            .unwrap();
        drop(conn);
        collect(&c, &mut db).unwrap();
        assert_eq!(
            coverage(&db, "antigravity", None),
            json!({"complete": true, "sessions": 1, "unfinished": 0, "malformed": 0, "unknown": [], "reason": null})
        );
    }
    #[test]
    fn coverage_of_a_source_logging_usage_per_response_has_no_unfinished_count() {
        let (_d, db) = fixture("claude", "claude.jsonl");
        let c = coverage(&db, "claude", None);
        assert_eq!(c["unfinished"], Value::Null);
        assert_eq!(
            c["unknown"],
            json!(["sessions without final usage: usage is logged per response"])
        );
        assert_eq!(c["complete"], true);
    }
    #[test]
    fn opencode_disjoint_counts() {
        let (_d, db) = fixture("opencode", "opencode.json");
        assert_eq!(usage(&db), (1, 100, 25));
    }
    fn response(db: &Store, id: &str) -> (i64, i64, i64, i64, Option<f64>, Option<i64>, bool) {
        db.db
            .query_row(
                "SELECT input,read,output,reasoning,cost,context,sidechain FROM responses WHERE id=?",
                [id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .unwrap()
    }
    #[test]
    fn grok_counts_uncached_input_and_takes_cost_only_when_reported() {
        let (_d, db) = fixture("grok", "grok");
        let first = response(&db, "2026-10-30T10:00:05.100000000+00:00:grok-4.7-build");
        assert_eq!(first, (900, 100, 50, 20, Some(0.025), None, false));
        let no_cost = response(&db, "2026-10-30T10:05:05.100000000+00:00:grok-4.7-build");
        assert_eq!(no_cost.4, None);
    }
    #[test]
    fn a_grok_fork_does_not_count_or_move_the_turns_it_copied() {
        let (_d, db) = fixture("grok", "grok");
        // parent: 2 turns, fork: those 2 copied plus 1 of its own. The subagent's 7000 is inside the parent's turn 2.
        assert_eq!(usage(&db), (3, 900 + 9000 + 300, 50 + 70 + 30));
        let sessions: i64 = db
            .db
            .query_row("SELECT count(DISTINCT session) FROM responses", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(sessions, 2);
        let parent = format!("s-{}", &crate::digest("grok:01aaaaaa-1parent")[..12]);
        let kept: i64 = db
            .db
            .query_row(
                "SELECT count(*) FROM responses WHERE session=?",
                [parent],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, 2, "copied turns stay with the session that ran them");
    }
    #[test]
    fn grok_tools_count_from_events_with_the_billed_model_and_subagents_marked() {
        let (_d, db) = fixture("grok", "grok");
        let events = |kind: &str| -> i64 {
            db.db
                .query_row("SELECT count(*) FROM events WHERE kind=?", [kind], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        // Parent 2 started, one of them failed; subagent 1 started, which a parent-only count would miss.
        assert_eq!((events("toolCalls"), events("toolErrors")), (3, 1));
        let side: i64 = db
            .db
            .query_row("SELECT count(*) FROM events WHERE sidechain", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(side, 1);
        let models: i64 = db
            .db
            .query_row(
                "SELECT count(*) FROM events WHERE model<>'grok-4.7-build'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(models, 0);
    }
    /// A one-session Grok tree, for the states the fixture's finished sessions cannot show.
    fn grok_session(root: &Path, id: &str, usage: Option<&Value>, events: &str) {
        let dir = root.join("%2Fexample%2Fdemo").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("events.jsonl"), events).unwrap();
        if let Some(u) = usage {
            std::fs::write(dir.join("usage.json"), u.to_string()).unwrap();
        }
    }
    fn grok_usage(id: &str, input: i64) -> Value {
        let u = json!({"inputTokens": input, "cachedReadTokens": 0, "outputTokens": 5, "reasoningTokens": 0});
        json!({"sessionId": id, "session": {"primaryModelId": "grok-4.7-build"},
               "turns": [{"endedAt": format!("2026-10-30T10:00:00.{input:09}+00:00"), "modelUsage": {"grok-4.7-build": u}}]})
    }
    fn grok_config(root: &Path) -> Config {
        let mut c = Config {
            harnesses: vec!["grok".into()],
            ..Config::default()
        };
        c.paths
            .insert("grok".into(), root.to_string_lossy().into_owned());
        c
    }
    #[test]
    fn a_session_found_to_be_a_subagent_gives_up_the_usage_it_already_stored() {
        let root = tempfile::tempdir().unwrap();
        let mut db = Store::open(&root.path().join("monitor.sqlite")).unwrap();
        let tree = root.path().join("sessions");
        let c = grok_config(&tree);
        let tool = concat!(
            r#"{"ts":"2026-10-30T10:00:01.000Z","type":"tool_started"}"#,
            "\n"
        );
        grok_session(&tree, "01child", Some(&grok_usage("01child", 700)), tool);
        collect(&c, &mut db).unwrap();
        assert_eq!(usage(&db), (1, 700, 5));
        grok_session(&tree, "01parent", Some(&grok_usage("01parent", 1000)), "");
        std::fs::create_dir_all(tree.join("%2Fexample%2Fdemo/01parent/subagents/01child")).unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(
            usage(&db),
            (1, 1000, 5),
            "the parent's usage includes the child"
        );
        let repairs: i64 = db
            .db
            .query_row("SELECT count(*) FROM repairs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            repairs, 2,
            "the app's copies of the child's response and tool rows are replaced"
        );
        let marked: i64 = db
            .db
            .query_row("SELECT count(*) FROM events WHERE sidechain", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            marked, 1,
            "an event stored before the parent was seen is marked too"
        );
        collect(&c, &mut db).unwrap();
        let repairs: i64 = db
            .db
            .query_row("SELECT count(*) FROM repairs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(repairs, 2);
    }
    #[test]
    fn tool_events_read_before_usage_exists_move_to_the_billed_model() {
        let root = tempfile::tempdir().unwrap();
        let mut db = Store::open(&root.path().join("monitor.sqlite")).unwrap();
        let tree = root.path().join("sessions");
        let c = grok_config(&tree);
        let events = concat!(
            r#"{"ts":"2026-10-30T10:00:00.000Z","type":"turn_started","model_id":"grok-4.7"}"#,
            "\n",
            r#"{"ts":"2026-10-30T10:00:01.000Z","type":"tool_started"}"#,
            "\n"
        );
        grok_session(&tree, "01s", None, events);
        collect(&c, &mut db).unwrap();
        let model = |db: &Store| -> String {
            db.db
                .query_row("SELECT model FROM events", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(model(&db), "grok-4.7");
        // Only usage.json appears: the events log stays as it was, so its cursor does not replay it.
        std::fs::write(
            tree.join("%2Fexample%2Fdemo/01s/usage.json"),
            grok_usage("01s", 10).to_string(),
        )
        .unwrap();
        collect(&c, &mut db).unwrap();
        assert_eq!(model(&db), "grok-4.7-build");
        let repaired: String = db
            .db
            .query_row("SELECT model FROM repairs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            repaired, "grok-4.7",
            "the app's row under the old model is replaced"
        );
    }
    #[test]
    fn grok_never_opens_a_session_file_holding_conversation_text() {
        let dir = format!("{}/../../fixtures/monitor/grok", env!("CARGO_MANIFEST_DIR"));
        let mut c = Config::default();
        c.paths.insert("grok".into(), dir);
        let names: HashSet<String> = files("grok", &c)
            .unwrap()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            HashSet::from(["usage.json".to_string(), "events.jsonl".to_string()])
        );
    }
    #[test]
    fn grok_project_comes_from_the_group_directory_or_its_cwd_file() {
        let (_d, db) = fixture("grok", "grok");
        let projects: Vec<String> = db
            .db
            .prepare("SELECT DISTINCT project FROM responses ORDER BY project")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(projects, ["grok demo"]);
        assert_eq!(url_decoded("%2Fx%2Fa%20b%zz%"), "/x/a b%zz%");
        let root = tempfile::tempdir().unwrap();
        let session = root.path().join("slug-abc123/01bbbbbb");
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(root.path().join("slug-abc123/.cwd"), "/long/path/repo\n").unwrap();
        let mut state = json!({});
        grok_state(&mut state, &session.join("usage.json"), &HashSet::new());
        assert_eq!(state["cwd"], "/long/path/repo");
    }
    #[test]
    fn muse_root_usage() {
        let (_d, db) = fixture("muse", "muse.jsonl");
        assert_eq!(usage(&db), (1, 80, 30));
        let side: bool = db
            .db
            .query_row("SELECT sidechain FROM responses", [], |r| r.get(0))
            .unwrap();
        assert!(side);
    }
    #[test]
    fn reject_inconsistent_and_negative() {
        let d = tempfile::tempdir().unwrap();
        let db = Store::open(&d.path().join("db")).unwrap();
        let mut state = json!({"session":"s","model":"gpt-6.1-sol"});
        for (input, cached, output, reasoning) in [(1, 2, 3, 1), (1, 0, 3, 4), (-1, 0, 3, 1)] {
            let v = json!({"timestamp":"2026-10-30T10:00:00Z","type":"token_usage_record","payload":{"response_id":"r","usage":{"input_tokens":input,"cached_input_tokens":cached,"output_tokens":output,"reasoning_output_tokens":reasoning}}});
            assert!(!parse("codex", &v, 0, &mut state, &Config::default(), &db).unwrap());
        }
    }

    #[test]
    fn records_without_a_time_take_the_last_time_in_the_file_never_the_epoch() {
        let c = Config::default();
        let mut state = json!({});
        let timed = json!({"timestamp": "2026-10-30T10:00:00Z", "cwd": "/tmp/p", "sessionId": "s"});
        let untimed = json!({"cwd": "/tmp/p", "sessionId": "s"});
        assert_eq!(metadata("claude", &untimed, &state, &c).unwrap().at, 0);
        state["lastAt"] = json!(time(&timed["timestamp"]).unwrap());
        assert_eq!(
            metadata("claude", &untimed, &state, &c).unwrap().at,
            time(&timed["timestamp"]).unwrap()
        );
    }
}

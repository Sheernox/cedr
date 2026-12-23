//! Transactional counts-only store. Response identities survive file moves and replay.
use crate::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub fn path() -> PathBuf {
    cedr_route::config::xdg_dir("XDG_STATE_HOME", ".local/state").join("cedr/monitor.sqlite")
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub harness: String,
    pub at: i64,
    pub session: String,
    pub project: Option<String>,
    pub model: String,
    pub effort: Option<String>,
    pub sidechain: bool,
    pub input: Option<i64>,
    pub cache_write5m: Option<i64>,
    pub cache_write1h: Option<i64>,
    pub cache_read: Option<i64>,
    pub output: Option<i64>,
    pub reasoning: Option<i64>,
    pub web_searches: Option<i64>,
    pub web_fetches: Option<i64>,
    pub wall_ms: Option<i64>,
    pub context: Option<i64>,
    pub reported_cost_usd: Option<f64>,
}
pub struct Store {
    pub db: Connection,
}
impl Store {
    /// Existing source health for read-only diagnostics, without migrations or file creation.
    pub fn source_snapshot(path: &Path) -> Result<Vec<serde_json::Value>> {
        let store = Self {
            db: Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?,
        };
        store.source_values()
    }

    /// Open the existing usage store without creating it or importing source logs.
    pub fn open_read_only(path: &Path) -> Result<Option<Self>> {
        match std::fs::metadata(path) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(30))?;
        Ok(Some(Self { db }))
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::open_within(path, Duration::from_secs(30))
    }

    /// `open`, giving up on a store another process holds for longer than `wait`.
    pub fn open_within(path: &Path, wait: Duration) -> Result<Self> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .mode(0o600)
                .open(path)?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        let db = Connection::open(path)?;
        db.busy_timeout(wait)?;
        // Before 0.16 the trigger watched only `session`; a store made then gets the one that also watches the
        // other parts of a pushed row's key, so a response whose project or sidechain changes is repaired too.
        let moved: Option<String> = db
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE type='trigger' AND name='response_moved'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if moved.is_some_and(|sql| !sql.contains("new.project")) {
            db.execute_batch("DROP TRIGGER response_moved")?;
        }
        db.execute_batch("PRAGMA journal_mode=DELETE; CREATE TABLE IF NOT EXISTS responses(harness TEXT,id TEXT,at INTEGER,session TEXT,project TEXT,model TEXT,effort TEXT,sidechain INTEGER,input INTEGER,write5 INTEGER,write1 INTEGER,read INTEGER,output INTEGER,reasoning INTEGER,searches INTEGER,fetches INTEGER,wall INTEGER,context INTEGER,cost REAL,PRIMARY KEY(harness,id)); CREATE INDEX IF NOT EXISTS response_time ON responses(at); CREATE INDEX IF NOT EXISTS response_session ON responses(harness,session,at); CREATE TABLE IF NOT EXISTS events(harness TEXT,id TEXT,at INTEGER,session TEXT,project TEXT,model TEXT,effort TEXT,sidechain INTEGER,kind TEXT,PRIMARY KEY(harness,id,kind)); CREATE INDEX IF NOT EXISTS event_time ON events(at); CREATE TABLE IF NOT EXISTS cursors(path TEXT PRIMARY KEY,data TEXT); CREATE TABLE IF NOT EXISTS readings(harness TEXT,window TEXT,at TEXT,data TEXT,PRIMARY KEY(harness,window,at)); CREATE TABLE IF NOT EXISTS sources(harness TEXT PRIMARY KEY,data TEXT); CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY,value INTEGER); CREATE TABLE IF NOT EXISTS repairs(id INTEGER PRIMARY KEY,hour INTEGER,harness TEXT,model TEXT,effort TEXT,project TEXT,session TEXT,sidechain INTEGER); CREATE TABLE IF NOT EXISTS repairs_sent(org TEXT,id INTEGER,PRIMARY KEY(org,id)); CREATE TABLE IF NOT EXISTS unfinished(harness TEXT,session TEXT,at INTEGER,project TEXT,PRIMARY KEY(harness,session)); CREATE TABLE IF NOT EXISTS malformed(harness TEXT,file TEXT,at INTEGER,count INTEGER,PRIMARY KEY(harness,file)); CREATE TRIGGER IF NOT EXISTS response_moved AFTER UPDATE OF session,project,sidechain ON responses WHEN old.session IS NOT new.session OR old.project IS NOT new.project OR old.sidechain IS NOT new.sidechain BEGIN INSERT INTO repairs(hour,harness,model,effort,project,session,sidechain) VALUES(old.at/3600*3600,old.harness,old.model,old.effort,old.project,old.session,old.sidechain); END;")?;
        Ok(Self { db })
    }
    /// Stores a response; one with no known time (still 0) cannot be placed in an hour and is left out.
    pub fn upsert(&self, r: &Row) -> Result<()> {
        if r.at <= 0 {
            return Ok(());
        }
        self.db.prepare_cached("INSERT INTO responses VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(harness,id) DO UPDATE SET at=excluded.at,session=excluded.session,project=excluded.project,model=excluded.model,effort=coalesce(excluded.effort,responses.effort),sidechain=excluded.sidechain,input=excluded.input,write5=excluded.write5,write1=excluded.write1,read=excluded.read,output=excluded.output,reasoning=excluded.reasoning,searches=excluded.searches,fetches=excluded.fetches,wall=coalesce(excluded.wall,responses.wall),context=excluded.context,cost=excluded.cost")?.execute(params![r.harness,r.id,r.at,r.session,r.project,r.model,r.effort,r.sidechain,r.input,r.cache_write5m,r.cache_write1h,r.cache_read,r.output,r.reasoning,r.web_searches,r.web_fetches,r.wall_ms,r.context,r.reported_cost_usd])?;
        Ok(())
    }
    /// Stores a counted event; like a response, one with no known time is left out.
    pub fn event(&self, r: &Row, id: &str, kind: &str) -> Result<()> {
        if r.at <= 0 {
            return Ok(());
        }
        self.db
            .prepare_cached("INSERT OR REPLACE INTO events VALUES(?,?,?,?,?,?,?,?,?)")?
            .execute(params![
                r.harness,
                id,
                r.at,
                r.session,
                r.project,
                r.model,
                r.effort,
                r.sidechain,
                kind
            ])?;
        Ok(())
    }
    /// Records a session seen without final usage, at its latest activity; `finished` removes it once usage is final.
    pub fn unfinished(&self, r: &Row) -> Result<()> {
        if r.at <= 0 {
            return Ok(());
        }
        self.db
            .prepare_cached("INSERT INTO unfinished VALUES(?,?,?,?) ON CONFLICT(harness,session) DO UPDATE SET at=max(at,excluded.at),project=excluded.project")?
            .execute(params![r.harness, r.session, r.at, r.project])?;
        Ok(())
    }
    pub fn finished(&self, harness: &str, session: &str) -> Result<()> {
        self.db
            .prepare_cached("DELETE FROM unfinished WHERE harness=? AND session=?")?
            .execute(params![harness, session])?;
        Ok(())
    }
    /// The malformed records a source file holds, dated by the file's last change.
    pub fn malformed(&self, harness: &str, file: &str, at: i64, count: u64) -> Result<()> {
        if count == 0 {
            self.db
                .prepare_cached("DELETE FROM malformed WHERE harness=? AND file=?")?
                .execute(params![harness, file])?;
        } else {
            self.db
                .prepare_cached("INSERT OR REPLACE INTO malformed VALUES(?,?,?,?)")?
                .execute(params![harness, file, at, count as i64])?;
        }
        Ok(())
    }
    pub fn readings(&self, doc: &serde_json::Value) -> Result<()> {
        let transaction = if self.db.is_autocommit() {
            Some(self.db.unchecked_transaction()?)
        } else {
            None
        };
        for h in doc["harnesses"].as_array().into_iter().flatten() {
            for w in h["windows"].as_array().into_iter().flatten() {
                let minutes = w["windowMinutes"]
                    .as_i64()
                    .or_else(|| match w["kind"].as_str() {
                        Some("session") => Some(300),
                        Some("weekly") => Some(10080),
                        _ => None,
                    });
                let window = w["id"]
                    .as_str()
                    .unwrap_or("unknown")
                    .chars()
                    .take(64)
                    .collect::<String>();
                let v = serde_json::json!({"harness":h["harness"],"window":window,"kind":w["kind"],"percent":w["percent"],"resetsAt":w["resetsAt"],"windowMinutes":minutes,"at":h["fetchedAt"]});
                self.db.execute(
                    "INSERT OR REPLACE INTO readings VALUES(?,?,?,?)",
                    params![
                        h["harness"].as_str(),
                        Some(window.as_str()),
                        h["fetchedAt"].as_str(),
                        v.to_string()
                    ],
                )?;
            }
        }
        if let Some(t) = transaction {
            t.commit()?;
        }
        Ok(())
    }
    pub fn source_values(&self) -> Result<Vec<serde_json::Value>> {
        let mut q = self
            .db
            .prepare("SELECT data FROM sources ORDER BY harness")?;
        q.query_map([], |r| r.get::<_, String>(0))?
            .map(|r| Ok(serde_json::from_str(&r?)?))
            .collect::<Result<Vec<_>>>()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_store_made_before_0_16_repairs_a_changed_project() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("monitor.sqlite");
        Store::open(&path).unwrap().db.execute_batch(
            "DROP TRIGGER response_moved; CREATE TRIGGER response_moved AFTER UPDATE OF session ON responses WHEN old.session IS NOT new.session BEGIN INSERT INTO repairs(hour,harness,model,effort,project,session,sidechain) VALUES(old.at/3600*3600,old.harness,old.model,old.effort,old.project,old.session,old.sidechain); END;
             INSERT INTO responses(harness,id,at,session,project,sidechain) VALUES('opencode','m',7200,'s',NULL,0)",
        )
        .unwrap();
        let db = Store::open(&path).unwrap();
        db.db
            .execute_batch("UPDATE responses SET project='web'")
            .unwrap();
        let repairs: (i64, Option<String>) = db
            .db
            .query_row("SELECT hour,project FROM repairs", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(repairs, (7200, None));
    }
}

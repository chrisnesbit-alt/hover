use crate::{guard::Redactor, model::Receipt, settings::private_dir, workflow::Workflow};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

const SCHEMA_VERSION: i64 = 4;
const VOICE_LOG_LIMIT: usize = 500;
const EMBED_MAGIC: &[u8; 4] = b"F32\0";

struct LogFile {
    file: std::fs::File,
    bytes: u64,
}

type TodayCache = Option<(String, (u64, u64, f64))>;

pub struct Store {
    conn: Mutex<Connection>,
    dir: PathBuf,
    log_writes: AtomicU64,
    log_file: Mutex<Option<LogFile>>,
    voice_file: Mutex<Option<LogFile>>,
    today_cache: Mutex<TodayCache>,
}
fn grams(s: &str) -> HashSet<[char; 3]> {
    let mut chars = Vec::with_capacity(s.len() + 2);
    chars.push(' ');
    for c in s.chars() {
        for lc in c.to_lowercase() {
            chars.push(lc);
        }
    }
    chars.push(' ');
    let mut set = HashSet::with_capacity(chars.len().saturating_sub(2));
    for w in chars.windows(3) {
        set.insert([w[0], w[1], w[2]]);
    }
    set
}
fn encode_embedding(v: &[f32]) -> Vec<u8> {
    if v.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(EMBED_MAGIC.len() + v.len() * 4);
    out.extend_from_slice(EMBED_MAGIC);
    for f in v {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}
fn cosine_blob(query: &[f32], query_norm: f32, blob: &[u8]) -> f64 {
    if query.is_empty() || query_norm == 0. || blob.is_empty() {
        return 0.;
    }
    if let Some(raw) = blob.strip_prefix(EMBED_MAGIC) {
        if raw.len() != query.len() * 4 {
            return 0.;
        }
        let mut dot = 0.0f32;
        let mut norm_sq = 0.0f32;
        for (a, chunk) in query.iter().zip(raw.as_chunks::<4>().0) {
            let b = f32::from_le_bytes(*chunk);
            dot += a * b;
            norm_sq += b * b;
        }
        let scale = query_norm * norm_sq.sqrt();
        return if scale == 0. {
            0.
        } else {
            (dot / scale) as f64
        };
    }
    let Ok(parsed) = serde_json::from_slice::<Vec<f32>>(blob) else {
        return 0.;
    };
    if parsed.len() != query.len() {
        return 0.;
    }
    let mut dot = 0.0f32;
    let mut norm_sq = 0.0f32;
    for (a, b) in query.iter().zip(parsed.iter()) {
        dot += a * b;
        norm_sq += b * b;
    }
    let scale = query_norm * norm_sq.sqrt();
    if scale == 0. {
        0.
    } else {
        (dot / scale) as f64
    }
}
fn utc_today() -> String {
    let d = time::OffsetDateTime::now_utc().date();
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}
fn redact_value(redactor: &Redactor, value: Value, depth: u8) -> Value {
    if depth >= 6 {
        return Value::Null;
    }
    match value {
        Value::String(s) => Value::String(redactor.display(&crate::model::short(&s, 2000))),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .take(32)
                .map(|item| redact_value(redactor, item, depth + 1))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .take(32)
                .map(|(k, v)| {
                    (
                        redactor.display(&crate::model::short(&k, 120)),
                        redact_value(redactor, v, depth + 1),
                    )
                })
                .collect(),
        ),
        other => other,
    }
}
impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        private_dir(path)?;
        let c = Connection::open(path.join("workspace.sqlite"))?;
        c.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA busy_timeout=5000;
             PRAGMA temp_store=MEMORY;
             PRAGMA cache_size=-16000;
             PRAGMA secure_delete=ON;",
        )?;
        let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < SCHEMA_VERSION {
            c.execute_batch("
                CREATE TABLE IF NOT EXISTS facts(id INTEGER PRIMARY KEY,body TEXT UNIQUE NOT NULL, created TEXT NOT NULL,embedding BLOB);
                CREATE VIRTUAL TABLE IF NOT EXISTS terms USING fts5(body,content='facts',content_rowid='id',tokenize='porter unicode61');
                CREATE TRIGGER IF NOT EXISTS fact_add AFTER INSERT ON facts BEGIN
                    INSERT INTO terms(rowid,body) VALUES(new.id,new.body);END;
                CREATE TRIGGER IF NOT EXISTS fact_del AFTER DELETE ON facts BEGIN
                    INSERT INTO terms(terms,rowid,body) VALUES('delete',old.id,old.body);END;
                CREATE TABLE IF NOT EXISTS journal(id INTEGER PRIMARY KEY, payload TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS usage(id INTEGER PRIMARY KEY, at TEXT NOT NULL, model TEXT NOT NULL, input INTEGER NOT NULL,output INTEGER NOT NULL, cost REAL NOT NULL);
                CREATE INDEX IF NOT EXISTS usage_at ON usage(at, input, output, cost);")?;
            let fresh = !c.table_exists(None, "conversation")?;
            let tx = c.unchecked_transaction()?;
            tx.execute_batch("CREATE TABLE IF NOT EXISTS conversation(id INTEGER PRIMARY KEY, payload TEXT NOT NULL, chat_id INTEGER NOT NULL DEFAULT 1);")?;
            let threaded: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation') WHERE name='chat_id')",
                [],
                |row| row.get(0),
            )?;
            if !threaded {
                tx.execute_batch(
                    "ALTER TABLE conversation ADD COLUMN chat_id INTEGER NOT NULL DEFAULT 1;",
                )?;
            }
            tx.execute_batch("CREATE INDEX IF NOT EXISTS conversation_chat ON conversation(chat_id, id);
                CREATE TABLE IF NOT EXISTS chats(id INTEGER PRIMARY KEY);
                CREATE TABLE IF NOT EXISTS active_chat(slot INTEGER PRIMARY KEY CHECK(slot=1), chat_id INTEGER NOT NULL);
                INSERT OR IGNORE INTO chats(id) VALUES(1);
                INSERT OR IGNORE INTO active_chat(slot,chat_id) VALUES(1,1);")?;
            // Older builds only wrote receipts. Show what they recorded, never invent a reply.
            if fresh {
                let mut q = tx.prepare("SELECT payload FROM journal ORDER BY id DESC LIMIT 120")?;
                let mut seen = std::collections::HashMap::new();
                let mut turns = Vec::new();
                for row in q.query_map([], |r| r.get::<_, String>(0))? {
                    let Ok(r) = serde_json::from_str::<Receipt>(&row?) else {
                        continue;
                    };
                    let last = seen.entry(r.req_id.clone()).or_insert_with(|| r.clone());
                    if r.sequence == 1
                        && r.phase == "routing"
                        && r.reason.is_empty()
                        && last.sequence > 1
                    {
                        turns.push(json!({"id":r.req_id,"at":r.at,"goal":r.message,"via":"Earlier activity",
                            "text":format!("{} · {} {}",last.phase,last.message,last.reason).trim(),
                            "error": matches!(last.phase.as_str(),"stopped"|"unverified"|"dispatched")}));
                    }
                }
                for turn in turns.iter().take(30).rev() {
                    tx.execute(
                        "INSERT INTO conversation(payload) VALUES (?)",
                        [turn.to_string()],
                    )?;
                }
            }
            tx.execute_batch("CREATE TABLE IF NOT EXISTS workflows(name TEXT PRIMARY KEY COLLATE NOCASE,payload TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS workflow_repetitions(signature TEXT PRIMARY KEY, runs INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS voice_log(
                    id INTEGER PRIMARY KEY,
                    at TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    role TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    text TEXT NOT NULL,
                    meta TEXT NOT NULL DEFAULT '{}'
                );
                CREATE INDEX IF NOT EXISTS voice_log_session ON voice_log(session_id, id);")?;
            tx.execute_batch(&format!("PRAGMA user_version={SCHEMA_VERSION};"))?;
            tx.commit()?;
        }
        Ok(Self {
            conn: Mutex::new(c),
            dir: path.to_owned(),
            log_writes: AtomicU64::new(0),
            log_file: Mutex::new(None),
            voice_file: Mutex::new(None),
            today_cache: Mutex::new(None),
        })
    }
    pub fn save(&self, text: &str, embedding: &[f32]) -> Result<i64> {
        let c = self.conn.lock().unwrap();
        let text = text.trim();
        ensure!(
            !text.is_empty() && text.len() <= 4096,
            "Keep a memory under 4 KB"
        );
        let blob = encode_embedding(embedding);
        c.prepare_cached("INSERT INTO facts(body,created,embedding) VALUES(?1,?2,?3) ON CONFLICT(body) DO UPDATE SET embedding=excluded.embedding")?
            .execute(params![text,time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?,blob])?;
        let id: i64 = c
            .prepare_cached("SELECT id FROM facts WHERE body=?")?
            .query_row([text], |r| r.get(0))?;
        Ok(id)
    }
    pub fn remove(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .prepare_cached("DELETE FROM facts WHERE id=?")?
            .execute([id])?
            == 1)
    }
    pub fn recall(&self, query: &str, embedding: &[f32]) -> Result<Vec<Value>> {
        let c = self.conn.lock().unwrap();
        if query.is_empty() {
            let mut q =
                c.prepare_cached("SELECT id,body,created FROM facts ORDER BY id DESC LIMIT 100")?;
            let mut rows = q.query([])?;
            let mut hits = Vec::new();
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let body: String = row.get(1)?;
                let at: String = row.get(2)?;
                hits.push(json!({"id":id,"body":body,"at":at,"score":0.0}));
            }
            return Ok(hits);
        }
        let g = grams(query);
        let g_denom = g.len().max(1) as f64;
        let query_norm = embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
        let expr = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .take(20)
            .map(|s| format!("\"{s}\"*"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let mut matches = HashSet::new();
        if !expr.is_empty() {
            for id in c
                .prepare_cached(
                    "SELECT rowid FROM terms WHERE terms MATCH ? ORDER BY rank LIMIT 100",
                )?
                .query_map([expr], |r| r.get::<_, i64>(0))?
            {
                matches.insert(id?);
            }
        }
        let mut hits = vec![];
        let mut q = if embedding.is_empty() {
            c.prepare_cached("SELECT id,body,created,NULL FROM facts ORDER BY id DESC LIMIT 10000")?
        } else {
            c.prepare_cached(
                "SELECT id,body,created,embedding FROM facts ORDER BY id DESC LIMIT 10000",
            )?
        };
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let body: String = row.get(1)?;
            let at: String = row.get(2)?;
            let gb = grams(&body);
            let overlap = g.intersection(&gb).count() as f64 / g_denom;
            let semantic = if embedding.is_empty() {
                0.
            } else {
                let blob: Option<Vec<u8>> = row.get(3)?;
                blob.as_deref()
                    .map_or(0., |b| cosine_blob(embedding, query_norm, b))
            };
            let score = 0.47 * overlap
                + 0.35 * (matches.contains(&id) as u8 as f64)
                + 0.65 * semantic.max(0.);
            if score > 0.18 {
                hits.push((score, json!({"id":id,"body":body,"at":at,"score":score})))
            }
        }
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(hits.into_iter().take(12).map(|(_, v)| v).collect())
    }
    pub fn log(&self, rec: &Receipt) -> Result<()> {
        let line = serde_json::to_string(rec)?;
        {
            let c = self.conn.lock().unwrap();
            let count = self.log_writes.fetch_add(1, Ordering::Relaxed) + 1;
            if count.is_multiple_of(50) {
                let tx = c.unchecked_transaction()?;
                tx.prepare_cached("INSERT INTO journal(payload) VALUES(?)")?
                    .execute([&line])?;
                tx.prepare_cached(
                    "DELETE FROM journal WHERE id <= (SELECT max(id)-500 FROM journal)",
                )?
                .execute([])?;
                tx.commit()?;
            } else {
                c.prepare_cached("INSERT INTO journal(payload) VALUES(?)")?
                    .execute([&line])?;
            }
        }
        let mut guard = self.log_file.lock().unwrap();
        let log_path = self.dir.join("actions.jsonl");
        let needs_rotate = guard.as_ref().is_some_and(|lf| lf.bytes > 8_000_000);
        if needs_rotate {
            *guard = None;
            let _ = std::fs::rename(&log_path, self.dir.join("previous.jsonl"));
        }
        if guard.is_none() {
            if std::fs::metadata(&log_path).is_ok_and(|m| m.len() > 8_000_000) {
                std::fs::rename(&log_path, self.dir.join("previous.jsonl"))?;
            }
            let file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)?;
            let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
            *guard = Some(LogFile { file, bytes });
        }
        if let Some(lf) = guard.as_mut() {
            writeln!(lf.file, "{line}")?;
            lf.bytes += line.len() as u64 + 1;
        }
        Ok(())
    }
    pub fn read_action_log(&self) -> Result<Vec<u8>> {
        let mut guard = self.log_file.lock().unwrap();
        if let Some(lf) = guard.as_mut() {
            let _ = lf.file.flush();
        }
        let log_path = self.dir.join("actions.jsonl");
        Ok(std::fs::read(&log_path).unwrap_or_default())
    }
    pub fn save_workflow(&self, workflow: &Workflow) -> Result<()> {
        ensure!(
            !workflow.name.trim().is_empty()
                && workflow.name.chars().count() <= 100
                && !workflow.request.is_empty()
                && !workflow.steps.is_empty()
                && workflow.steps.len() <= 24
                && workflow.follow_up.len() <= 24,
            "Invalid saved workflow"
        );
        let payload = serde_json::to_string(workflow)?;
        ensure!(payload.len() <= 20_000, "Keep the workflow under 20 KB");
        self.conn
            .lock()
            .unwrap()
            .prepare_cached(
                "INSERT INTO workflows(name,payload) VALUES (?1,?2)
             ON CONFLICT(name) DO UPDATE SET name=excluded.name,payload=excluded.payload",
            )?
            .execute(params![workflow.name, payload])?;
        Ok(())
    }

    pub(crate) fn workflow_named(&self, name: &str) -> Result<Option<Workflow>> {
        let conn = self.conn.lock().unwrap();
        let mut query = conn.prepare_cached("SELECT payload FROM workflows WHERE name=?")?;
        let payload: Option<String> = query.query_row([name], |row| row.get(0)).optional()?;
        payload
            .map(|payload| serde_json::from_str(&payload))
            .transpose()
            .map_err(Into::into)
    }

    pub fn workflows(&self) -> Result<Vec<Workflow>> {
        let c = self.conn.lock().unwrap();
        let mut q = c.prepare_cached("SELECT payload FROM workflows ORDER BY name")?;
        let mut saved = Vec::new();
        for row in q.query_map([], |r| r.get::<_, String>(0))? {
            saved.push(serde_json::from_str(&row?)?);
        }
        Ok(saved)
    }

    pub(crate) fn count_workflow_run(&self, signature: &str) -> Result<u32> {
        let c = self.conn.lock().unwrap();
        let mut query = c.prepare_cached(
            "INSERT INTO workflow_repetitions(signature,runs) VALUES (?1,1)
             ON CONFLICT(signature) DO UPDATE SET runs=runs+1 RETURNING runs",
        )?;
        query
            .query_row([signature], |r| r.get(0))
            .map_err(Into::into)
    }

    pub fn save_turn(&self, turn: &Value) -> Result<()> {
        let c = self.conn.lock().unwrap();
        let tx = c.unchecked_transaction()?;
        tx.prepare_cached(
            "INSERT INTO conversation(payload, chat_id) SELECT ?, chat_id FROM active_chat",
        )?
        .execute([turn.to_string()])?;
        tx.prepare_cached(
            "DELETE FROM conversation WHERE chat_id=(SELECT chat_id FROM active_chat)
             AND id NOT IN (SELECT id FROM conversation WHERE chat_id=(SELECT chat_id FROM active_chat) ORDER BY id DESC LIMIT 30)",
        )?
        .execute([])?;
        tx.commit()?;
        Ok(())
    }
    pub fn conversation(&self) -> Result<Vec<Value>> {
        let c = self.conn.lock().unwrap();
        let mut q = c.prepare_cached("SELECT payload FROM conversation WHERE chat_id=(SELECT chat_id FROM active_chat) ORDER BY id")?;
        let mut turns = Vec::new();
        for row in q.query_map([], |r| r.get::<_, String>(0))? {
            turns.push(serde_json::from_str(&row?)?);
        }
        Ok(turns)
    }
    pub fn clear_conversation(&self) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .prepare_cached(
                "DELETE FROM conversation WHERE chat_id=(SELECT chat_id FROM active_chat)",
            )?
            .execute([])?;
        Ok(())
    }
    pub fn chat_index(&self) -> Result<Value> {
        let c = self.conn.lock().unwrap();
        let active: i64 = c
            .prepare_cached("SELECT chat_id FROM active_chat")?
            .query_row([], |r| r.get(0))?;
        let mut q = c.prepare_cached("SELECT id,
             (SELECT substr(json_extract(payload,'$.goal'),1,90) FROM conversation WHERE chat_id=chats.id ORDER BY conversation.id LIMIT 1)
             FROM chats WHERE id=? OR EXISTS(SELECT 1 FROM conversation WHERE chat_id=chats.id) ORDER BY id DESC")?;
        let items = q.query_map([active], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        let mut chats = Vec::new();
        for item in items {
            let (id, title) = item?;
            let filled = title.is_some();
            chats.push(json!({"id":id,"filled":filled,"title":title.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Current chat".into())}));
        }
        Ok(json!({"active":active,"chats":chats}))
    }
    pub fn switch_chat(&self, id: Option<i64>) -> Result<()> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        let target = if let Some(id) = id {
            tx.prepare_cached("SELECT id FROM chats WHERE id=?")?
                .query_row([id], |r| r.get::<_, i64>(0))?
        } else {
            tx.prepare_cached("INSERT INTO chats DEFAULT VALUES")?
                .execute([])?;
            tx.last_insert_rowid()
        };
        tx.prepare_cached("UPDATE active_chat SET chat_id=? WHERE slot=1")?
            .execute([target])?;
        tx.prepare_cached("DELETE FROM chats WHERE id<>? AND NOT EXISTS(SELECT 1 FROM conversation WHERE chat_id=chats.id)")?
            .execute([target])?;
        tx.commit()?;
        Ok(())
    }
    pub fn history(&self) -> Result<Vec<Receipt>> {
        let c = self.conn.lock().unwrap();
        let mut q = c.prepare_cached("SELECT payload FROM journal ORDER BY id DESC LIMIT 120")?;
        let mut list = vec![];
        for row in q.query_map([], |r| r.get::<_, String>(0))? {
            list.push(serde_json::from_str(&row?)?)
        }
        list.reverse();
        Ok(list)
    }
    pub fn cost(&self, model: &str, input: u64, output: u64, cost: f64) -> Result<()> {
        ensure!(cost.is_finite() && cost >= 0., "Invalid usage cost");
        let day = utc_today();
        self.conn
            .lock()
            .unwrap()
            .prepare_cached("INSERT INTO usage(at,model,input,output,cost) VALUES(?1,?2,?3,?4,?5)")?
            .execute(params![
                day,
                model,
                i64::try_from(input)?,
                i64::try_from(output)?,
                cost
            ])?;
        if let Ok(mut cache) = self.today_cache.lock() {
            if let Some((cached_day, totals)) = cache.as_mut() {
                if *cached_day == day {
                    totals.0 = totals.0.saturating_add(input);
                    totals.1 = totals.1.saturating_add(output);
                    totals.2 += cost;
                } else {
                    *cache = None;
                }
            }
        }
        Ok(())
    }
    pub fn today(&self) -> Result<(u64, u64, f64)> {
        let day = utc_today();
        if let Ok(cache) = self.today_cache.lock() {
            if let Some((cached_day, totals)) = cache.as_ref() {
                if *cached_day == day {
                    return Ok(*totals);
                }
            }
        }
        let (input, output, cost): (i64, i64, f64) = self
            .conn
            .lock()
            .unwrap()
            .prepare_cached(
                "SELECT coalesce(sum(input),0),coalesce(sum(output),0),coalesce(sum(cost),0.0) FROM usage WHERE at=?1",
            )?
            .query_row([&day], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let totals = (input.try_into()?, output.try_into()?, cost);
        if let Ok(mut cache) = self.today_cache.lock() {
            *cache = Some((day, totals));
        }
        Ok(totals)
    }
    pub fn log_voice(
        &self,
        redactor: &Redactor,
        session_id: &str,
        role: &str,
        kind: &str,
        text: &str,
        meta: Value,
    ) {
        let at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        let session_id = redactor.display(&crate::model::short(session_id.trim(), 128));
        let role = crate::model::short(role.trim(), 32);
        let kind = crate::model::short(kind.trim(), 64);
        let text = redactor.display(&crate::model::short(text, 4000));
        let meta = redact_value(redactor, meta, 0);
        let meta_str = serde_json::to_string(&meta).unwrap_or_else(|_| "{}".into());

        let row_id = {
            let c = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            let inserted = (|| -> Result<i64> {
                let tx = c.unchecked_transaction()?;
                tx.prepare_cached(
                    "INSERT INTO voice_log(at,session_id,role,kind,text,meta) VALUES(?1,?2,?3,?4,?5,?6)",
                )?
                .execute(params![&at, &session_id, &role, &kind, &text, &meta_str])?;
                let id = tx.last_insert_rowid();
                tx.prepare_cached(
                    "DELETE FROM voice_log WHERE id < COALESCE((SELECT id FROM voice_log ORDER BY id DESC LIMIT 1 OFFSET ?1), 0)",
                )?
                .execute([(VOICE_LOG_LIMIT - 1) as i64])?;
                tx.commit()?;
                Ok(id)
            })();
            inserted.unwrap_or(0)
        };

        let entry = json!({
            "id": row_id,
            "at": at,
            "session_id": session_id,
            "role": role,
            "kind": kind,
            "text": text,
            "meta": meta,
        });
        let Ok(line) = serde_json::to_string(&entry) else {
            return;
        };
        let mut guard = self.voice_file.lock().unwrap_or_else(|e| e.into_inner());
        let log_path = self.dir.join("voice.jsonl");
        let needs_rotate = guard.as_ref().is_some_and(|lf| lf.bytes > 8_000_000);
        if needs_rotate {
            *guard = None;
            let _ = std::fs::rename(&log_path, self.dir.join("voice-previous.jsonl"));
        }
        if guard.is_none() {
            if std::fs::metadata(&log_path).is_ok_and(|m| m.len() > 8_000_000) {
                let _ = std::fs::rename(&log_path, self.dir.join("voice-previous.jsonl"));
            }
            if let Ok(file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)
            {
                let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
                *guard = Some(LogFile { file, bytes });
            }
        }
        if let Some(lf) = guard.as_mut() {
            if writeln!(lf.file, "{line}").is_ok() {
                lf.bytes += line.len() as u64 + 1;
            }
        }
    }

    pub fn voice_history(&self, limit: usize) -> Result<Vec<Value>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let cap = limit.min(VOICE_LOG_LIMIT) as i64;
        let c = self.conn.lock().unwrap();
        let mut q = c.prepare_cached(
            "SELECT id, at, session_id, role, kind, text, meta FROM voice_log ORDER BY id DESC LIMIT ?1",
        )?;
        let mut list = Vec::new();
        for row in q.query_map([cap], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })? {
            let (id, at, session_id, role, kind, text, meta_str) = row?;
            let meta: Value = serde_json::from_str(&meta_str).unwrap_or_else(|_| json!({}));
            list.push(json!({
                "id": id,
                "at": at,
                "session_id": session_id,
                "role": role,
                "kind": kind,
                "text": text,
                "meta": meta,
            }));
        }
        list.reverse();
        Ok(list)
    }

    pub fn clear_voice_history(&self) -> Result<()> {
        {
            let c = self.conn.lock().unwrap();
            c.execute("DELETE FROM voice_log", [])?;
        }
        *self.voice_file.lock().unwrap_or_else(|e| e.into_inner()) = None;
        for name in ["voice.jsonl", "voice-previous.jsonl"] {
            let file = self.dir.join(name);
            if file.is_file() {
                std::fs::remove_file(file)?;
            }
        }
        Ok(())
    }

    pub fn clear_journal(&self) -> Result<()> {
        {
            let c = self.conn.lock().unwrap();
            c.execute("DELETE FROM journal", [])?;
        }
        *self.log_file.lock().unwrap() = None;
        for name in ["actions.jsonl", "previous.jsonl"] {
            let file = self.dir.join(name);
            if file.is_file() {
                std::fs::remove_file(file)?
            }
        }
        self.clear_voice_history()?;
        Ok(())
    }
}

#[cfg(test)]
mod chat_tests {
    use super::*;

    #[test]
    fn migrates_saved_turns_and_keeps_chats_separate_when_reopened_or_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let old = json!({"goal":"old discussion","text":"old reply"});
        {
            let db = Connection::open(dir.path().join("workspace.sqlite")).unwrap();
            db.execute_batch(
                "CREATE TABLE conversation(id INTEGER PRIMARY KEY, payload TEXT NOT NULL);",
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation(payload) VALUES(?)",
                [old.to_string()],
            )
            .unwrap();
        }
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.conversation().unwrap(), std::slice::from_ref(&old));
        assert_eq!(store.chat_index().unwrap()["active"], 1);
        store.switch_chat(None).unwrap();
        assert!(store.conversation().unwrap().is_empty());
        let new = json!({"goal":"fresh topic","text":"another reply"});
        store.save_turn(&new).unwrap();
        let index = store.chat_index().unwrap();
        assert_eq!(index["chats"].as_array().unwrap().len(), 2);
        let new_id = index["active"].as_i64().unwrap();
        assert_ne!(new_id, 1);
        drop(store);
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.conversation().unwrap(), [new]);
        store.clear_conversation().unwrap();
        store.switch_chat(Some(1)).unwrap();
        assert_eq!(store.conversation().unwrap(), [old]);
        assert!(store.switch_chat(Some(new_id)).is_err());
        assert_eq!(store.chat_index().unwrap()["active"], 1);
    }

    #[test]
    fn binary_and_legacy_json_embeddings_recall_identically_and_cache_today_cost() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let vec_a = [1.0f32, 0.0, 0.0, 0.0];
        let vec_b = [0.0f32, 1.0, 0.0, 0.0];
        store.save("Alpha rocket telemetry note", &vec_a).unwrap();
        // Insert a legacy JSON-encoded embedding directly to prove backwards compatibility.
        {
            let c = store.conn.lock().unwrap();
            c.execute(
                "INSERT INTO facts(body,created,embedding) VALUES(?1,?2,?3)",
                params![
                    "Legacy beta submarine note",
                    "2026-12-17T00:00:00Z",
                    serde_json::to_vec(&vec_b).unwrap()
                ],
            )
            .unwrap();
        }
        let empty = store.recall("", &[]).unwrap();
        assert_eq!(empty.len(), 2);
        let top_a = store.recall("rocket", &vec_a).unwrap();
        assert_eq!(top_a[0]["body"], "Alpha rocket telemetry note");
        let top_b = store.recall("submarine", &vec_b).unwrap();
        assert_eq!(top_b[0]["body"], "Legacy beta submarine note");
        assert_eq!(store.today().unwrap(), (0, 0, 0.0));
        store.cost("decision-2", 1200, 300, 0.015).unwrap();
        assert_eq!(store.today().unwrap(), (1200, 300, 0.015));
    }

    #[test]
    fn migrates_v3_database_to_v4_and_persists_redacted_voice_log() {
        let dir = tempfile::tempdir().unwrap();
        let existing_turn = json!({"goal":"keep me","text":"still here"});
        {
            let db = Connection::open(dir.path().join("workspace.sqlite")).unwrap();
            db.execute_batch(
                "CREATE TABLE facts(id INTEGER PRIMARY KEY,body TEXT UNIQUE NOT NULL, created TEXT NOT NULL,embedding BLOB);
                 CREATE VIRTUAL TABLE terms USING fts5(body,content='facts',content_rowid='id',tokenize='porter unicode61');
                 CREATE TABLE journal(id INTEGER PRIMARY KEY, payload TEXT NOT NULL);
                 CREATE TABLE usage(id INTEGER PRIMARY KEY, at TEXT NOT NULL, model TEXT NOT NULL, input INTEGER NOT NULL,output INTEGER NOT NULL, cost REAL NOT NULL);
                 CREATE TABLE conversation(id INTEGER PRIMARY KEY, payload TEXT NOT NULL, chat_id INTEGER NOT NULL DEFAULT 1);
                 CREATE TABLE chats(id INTEGER PRIMARY KEY);
                 CREATE TABLE active_chat(slot INTEGER PRIMARY KEY CHECK(slot=1), chat_id INTEGER NOT NULL);
                 CREATE TABLE workflows(name TEXT PRIMARY KEY COLLATE NOCASE,payload TEXT NOT NULL);
                 CREATE TABLE workflow_repetitions(signature TEXT PRIMARY KEY, runs INTEGER NOT NULL);
                 INSERT INTO chats(id) VALUES(1);
                 INSERT INTO active_chat(slot,chat_id) VALUES(1,1);
                 PRAGMA user_version=3;",
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation(payload, chat_id) VALUES(?, 1)",
                [existing_turn.to_string()],
            )
            .unwrap();
        }
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(
            store.conversation().unwrap(),
            std::slice::from_ref(&existing_turn)
        );
        let version: i64 = store
            .conn
            .lock()
            .unwrap()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 4);

        let redactor = Redactor::new(vec!["super-secret-custom-token".into()]);
        store.log_voice(
            &redactor,
            "sess-1",
            "user",
            "transcript",
            "Email alice@example.com with sk-1234567890abcdef and super-secret-custom-token",
            json!({
                "goal": "use AIzaSyD1234567890123456789012345678",
                "nested": {"token": "password=mysecretpass"}
            }),
        );
        store.log_voice(
            &redactor,
            "sess-1",
            "tool",
            "tool",
            "Closed System Settings",
            json!({"callId": "call-1", "name": "run_desktop_task", "ok": true, "receipt": "checked"}),
        );

        let rows = store.voice_history(10).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["role"], "user");
        assert_eq!(rows[0]["kind"], "transcript");
        let text = rows[0]["text"].as_str().unwrap();
        assert!(!text.contains("alice@example.com"));
        assert!(!text.contains("sk-1234567890abcdef"));
        assert!(!text.contains("super-secret-custom-token"));
        assert!(text.contains("[address]"));
        assert!(text.contains("[private]"));
        let meta_goal = rows[0]["meta"]["goal"].as_str().unwrap();
        assert!(!meta_goal.contains("AIzaSyD"));
        assert!(meta_goal.contains("[private]"));
        let nested = rows[0]["meta"]["nested"]["token"].as_str().unwrap();
        assert!(!nested.contains("mysecretpass"));
        assert!(nested.contains("[private]"));

        assert_eq!(rows[1]["role"], "tool");
        assert_eq!(rows[1]["meta"]["name"], "run_desktop_task");
        assert_eq!(rows[1]["meta"]["ok"], true);
        assert_eq!(rows[1]["meta"]["receipt"], "checked");

        let jsonl = std::fs::read_to_string(dir.path().join("voice.jsonl")).unwrap();
        assert_eq!(jsonl.lines().count(), 2);
        assert!(!jsonl.contains("sk-1234567890abcdef"));
        assert!(!jsonl.contains("super-secret-custom-token"));
        assert!(!jsonl.contains("alice@example.com"));
        assert!(!jsonl.contains("AIzaSyD"));

        store.clear_voice_history().unwrap();
        assert!(store.voice_history(10).unwrap().is_empty());
        assert!(!dir.path().join("voice.jsonl").exists());
    }

    #[test]
    fn voice_log_caps_at_500_rows_and_clear_journal_clears_voice_history() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let redactor = Redactor::default();
        for i in 1..=515 {
            store.log_voice(
                &redactor,
                "sess-cap",
                "user",
                "transcript",
                &format!("turn {i}"),
                json!({"index": i}),
            );
        }
        let rows = store.voice_history(600).unwrap();
        assert_eq!(rows.len(), 500);
        assert_eq!(rows.first().unwrap()["text"], "turn 16");
        assert_eq!(rows.last().unwrap()["text"], "turn 515");

        store.clear_journal().unwrap();
        assert!(store.voice_history(10).unwrap().is_empty());
        assert!(!dir.path().join("voice.jsonl").exists());
    }
}

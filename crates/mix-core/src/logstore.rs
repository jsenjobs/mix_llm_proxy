//! SQLite request log: writes go through a channel to a background thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use crate::protocol::Protocol;

#[derive(Clone, Debug, Default)]
pub struct RequestRecord {
    pub request_id: String,
    pub started_at_ms: i64,
    pub protocol: Protocol,
    pub external_model: String,
    pub stream: bool,
    pub status_code: i32,
    pub final_provider: Option<String>,
    pub final_model: Option<String>,
    pub attempts: u32,
    pub failover: bool,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_creation_tokens: Option<i64>,
    pub latency_ms: Option<i64>,
    pub first_token_ms: Option<i64>,
    pub duration_ms: i64,
    pub error_message: Option<String>,
    pub client: Option<String>,
    pub session_id: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct AttemptRecord {
    pub request_id: String,
    pub attempt: u32,
    pub provider: String,
    pub model: String,
    pub status_code: Option<i32>,
    /// `success | http_status | transport | timeout | script | circuit_open | cancelled`
    pub outcome: String,
    pub error_message: Option<String>,
    pub first_token_ms: Option<i64>,
    pub duration_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFilter {
    pub protocol: Option<Protocol>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub status: Option<i32>,
    pub failover_only: bool,
    pub since_ms: Option<i64>,
    pub text: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RequestRow {
    pub request_id: String,
    pub started_at_ms: i64,
    pub protocol: String,
    pub external_model: String,
    pub stream: bool,
    pub status_code: i32,
    pub final_provider: Option<String>,
    pub attempts: u32,
    pub failover: bool,
    pub first_token_ms: Option<i64>,
    pub duration_ms: i64,
    pub error_message: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub total: u64,
    pub ok: u64,
    pub failover: u64,
    pub avg_first_token_ms: Option<f64>,
}

enum LogItem {
    Request(Box<RequestRecord>),
    Attempt(AttemptRecord),
    Flush(Sender<()>),
    Shutdown,
}

#[derive(Clone)]
pub struct LogWriter {
    tx: Sender<LogItem>,
    dropped: Arc<AtomicU64>,
}

impl LogWriter {
    pub fn request(&self, record: &RequestRecord) {
        self.send(LogItem::Request(Box::new(record.clone())));
    }

    pub fn attempt(&self, record: &AttemptRecord) {
        self.send(LogItem::Attempt(record.clone()));
    }

    /// Wait for everything queued so far to be written (tests, shutdown).
    pub fn flush(&self) {
        let (tx, rx) = std::sync::mpsc::channel();
        if self.send(LogItem::Flush(tx)) {
            let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
        }
    }

    fn send(&self, item: LogItem) -> bool {
        match self.tx.send(item) {
            Ok(()) => true,
            Err(_) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    fn shutdown(&self) {
        let _ = self.tx.send(LogItem::Shutdown);
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

pub struct LogStore {
    path: PathBuf,
    writer: LogWriter,
    handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl LogStore {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let connection = Connection::open(path)?;
        init_schema(&connection)?;
        let (tx, rx) = std::sync::mpsc::channel();
        let worker_path = path.to_path_buf();
        let handle = std::thread::Builder::new()
            .name("mix-logstore".into())
            .spawn(move || worker(&worker_path, rx))
            .expect("spawn log worker");
        Ok(Self {
            path: path.to_path_buf(),
            writer: LogWriter {
                tx,
                dropped: Arc::new(AtomicU64::new(0)),
            },
            handle: Mutex::new(Some(handle)),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn writer(&self) -> LogWriter {
        self.writer.clone()
    }

    fn reader(&self) -> rusqlite::Result<Connection> {
        Connection::open_with_flags(
            &self.path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
    }

    pub fn recent(&self, limit: usize, filter: &LogFilter) -> rusqlite::Result<Vec<RequestRow>> {
        let connection = self.reader()?;
        let mut sql = String::from(
            "SELECT request_id, started_at_ms, protocol, external_model, stream, status_code, \
             final_provider, attempts, failover, first_token_ms, duration_ms, error_message \
             FROM requests WHERE 1=1",
        );
        let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(protocol) = filter.protocol {
            sql.push_str(" AND protocol = ?");
            params.push(Box::new(protocol.key().to_string()));
        }
        if let Some(model) = &filter.model {
            sql.push_str(" AND external_model = ?");
            params.push(Box::new(model.clone()));
        }
        if let Some(provider) = &filter.provider {
            sql.push_str(" AND final_provider = ?");
            params.push(Box::new(provider.clone()));
        }
        if let Some(status) = filter.status {
            sql.push_str(" AND status_code = ?");
            params.push(Box::new(status));
        }
        if filter.failover_only {
            sql.push_str(" AND failover = 1");
        }
        if let Some(since) = filter.since_ms {
            sql.push_str(" AND started_at_ms >= ?");
            params.push(Box::new(since));
        }
        if let Some(text) = &filter.text {
            sql.push_str(" AND (error_message LIKE ? OR external_model LIKE ?)");
            let pattern = format!("%{text}%");
            params.push(Box::new(pattern.clone()));
            params.push(Box::new(pattern));
        }
        sql.push_str(" ORDER BY started_at_ms DESC LIMIT ?");
        params.push(Box::new(limit as i64));
        let mut statement = connection.prepare(&sql)?;
        let refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
        let rows = statement.query_map(refs.as_slice(), |row| {
            Ok(RequestRow {
                request_id: row.get(0)?,
                started_at_ms: row.get(1)?,
                protocol: row.get(2)?,
                external_model: row.get(3)?,
                stream: row.get::<_, i64>(4)? != 0,
                status_code: row.get(5)?,
                final_provider: row.get(6)?,
                attempts: row.get::<_, i64>(7)? as u32,
                failover: row.get::<_, i64>(8)? != 0,
                first_token_ms: row.get(9)?,
                duration_ms: row.get(10)?,
                error_message: row.get(11)?,
            })
        })?;
        rows.collect()
    }

    pub fn attempts(&self, request_id: &str) -> rusqlite::Result<Vec<AttemptRecord>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare(
            "SELECT request_id, attempt, provider, model, status_code, outcome, error_message, \
             first_token_ms, duration_ms FROM attempts WHERE request_id = ? ORDER BY attempt",
        )?;
        let rows = statement.query_map([request_id], |row| {
            Ok(AttemptRecord {
                request_id: row.get(0)?,
                attempt: row.get(1)?,
                provider: row.get(2)?,
                model: row.get(3)?,
                status_code: row.get(4)?,
                outcome: row.get(5)?,
                error_message: row.get(6)?,
                first_token_ms: row.get(7)?,
                duration_ms: row.get(8)?,
            })
        })?;
        rows.collect()
    }

    pub fn stats_since(&self, since_ms: i64) -> rusqlite::Result<Stats> {
        let connection = self.reader()?;
        let (total, ok, failover, avg): (i64, i64, i64, Option<f64>) = connection.query_row(
            "SELECT COUNT(*), SUM(status_code < 400 AND status_code > 0), SUM(failover), \
             AVG(first_token_ms) FROM requests WHERE started_at_ms >= ?",
            [since_ms],
            |row| Ok((row.get(0)?, row.get::<_, Option<i64>>(1)?.unwrap_or(0), row.get::<_, Option<i64>>(2)?.unwrap_or(0), row.get(3)?)),
        )?;
        Ok(Stats {
            total: total as u64,
            ok: ok as u64,
            failover: failover as u64,
            avg_first_token_ms: avg,
        })
    }

    pub fn prune(&self, before_ms: i64) -> rusqlite::Result<usize> {
        self.writer.flush();
        let connection = Connection::open(&self.path)?;
        connection.execute(
            "DELETE FROM attempts WHERE request_id IN (SELECT request_id FROM requests WHERE started_at_ms < ?1)",
            [before_ms],
        )?;
        let removed = connection.execute("DELETE FROM requests WHERE started_at_ms < ?1", [before_ms])?;
        Ok(removed)
    }
}

impl Drop for LogStore {
    fn drop(&mut self) {
        // The worker ends on Shutdown; other writer clones may still exist,
        // so the channel closing is not a signal it can rely on.
        self.writer.shutdown();
        if let Ok(mut handle) = self.handle.lock()
            && let Some(handle) = handle.take()
        {
            let _ = handle.join();
        }
    }
}

fn worker(path: &Path, rx: Receiver<LogItem>) {
    let Ok(connection) = Connection::open(path) else {
        return;
    };
    let _ = connection.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;");
    let mut insert_request = connection
        .prepare(
            "INSERT OR REPLACE INTO requests (request_id, started_at_ms, protocol, external_model, \
             stream, status_code, final_provider, final_model, attempts, failover, input_tokens, \
             output_tokens, cache_read_tokens, cache_creation_tokens, latency_ms, first_token_ms, \
             duration_ms, error_message, client, session_id) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
        )
        .expect("prepare request insert");
    let mut insert_attempt = connection
        .prepare(
            "INSERT OR REPLACE INTO attempts (request_id, attempt, provider, model, status_code, \
             outcome, error_message, first_token_ms, duration_ms) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )
        .expect("prepare attempt insert");
    for item in rx {
        match item {
            LogItem::Request(record) => {
                let _ = insert_request.execute(rusqlite::params![
                    record.request_id,
                    record.started_at_ms,
                    record.protocol.key(),
                    record.external_model,
                    record.stream as i64,
                    record.status_code,
                    record.final_provider,
                    record.final_model,
                    record.attempts as i64,
                    record.failover as i64,
                    record.input_tokens,
                    record.output_tokens,
                    record.cache_read_tokens,
                    record.cache_creation_tokens,
                    record.latency_ms,
                    record.first_token_ms,
                    record.duration_ms,
                    record.error_message,
                    record.client,
                    record.session_id,
                ]);
            }
            LogItem::Attempt(record) => {
                let _ = insert_attempt.execute(rusqlite::params![
                    record.request_id,
                    record.attempt as i64,
                    record.provider,
                    record.model,
                    record.status_code,
                    record.outcome,
                    record.error_message,
                    record.first_token_ms,
                    record.duration_ms,
                ]);
            }
            LogItem::Flush(done) => {
                let _ = done.send(());
            }
            LogItem::Shutdown => break,
        }
    }
}

fn init_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS requests (
            request_id TEXT PRIMARY KEY,
            started_at_ms INTEGER NOT NULL,
            protocol TEXT NOT NULL,
            external_model TEXT NOT NULL,
            stream INTEGER NOT NULL DEFAULT 0,
            status_code INTEGER NOT NULL DEFAULT 0,
            final_provider TEXT,
            final_model TEXT,
            attempts INTEGER NOT NULL DEFAULT 0,
            failover INTEGER NOT NULL DEFAULT 0,
            input_tokens INTEGER,
            output_tokens INTEGER,
            cache_read_tokens INTEGER,
            cache_creation_tokens INTEGER,
            latency_ms INTEGER,
            first_token_ms INTEGER,
            duration_ms INTEGER NOT NULL DEFAULT 0,
            error_message TEXT,
            client TEXT,
            session_id TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_requests_started ON requests(started_at_ms DESC);
        CREATE INDEX IF NOT EXISTS idx_requests_model ON requests(external_model);
        CREATE INDEX IF NOT EXISTS idx_requests_status ON requests(status_code);
        CREATE TABLE IF NOT EXISTS attempts (
            request_id TEXT NOT NULL,
            attempt INTEGER NOT NULL,
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            status_code INTEGER,
            outcome TEXT NOT NULL,
            error_message TEXT,
            first_token_ms INTEGER,
            duration_ms INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (request_id, attempt)
        );
        CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS probe_cache (
            provider TEXT PRIMARY KEY,
            report TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );",
    )
}

/// The probe cache lives beside the logs in the same database.
pub fn load_probe_cache(connection: &rusqlite::Connection) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = connection.prepare("SELECT provider, report FROM probe_cache")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

pub fn save_probe_entry(
    connection: &rusqlite::Connection,
    provider: &str,
    report: &str,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO probe_cache (provider, report, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(provider) DO UPDATE SET report = excluded.report, updated_at = excluded.updated_at",
        rusqlite::params![provider, report, now_ms()],
    )?;
    Ok(())
}

/// Unix milliseconds (shared by the config and log layers).
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_request(id: &str, model: &str, status: i32, start: i64) -> RequestRecord {
        RequestRecord {
            request_id: id.into(),
            started_at_ms: start,
            protocol: Protocol::Responses,
            external_model: model.into(),
            status_code: status,
            final_provider: Some("p1".into()),
            attempts: 2,
            failover: true,
            first_token_ms: Some(120),
            duration_ms: 500,
            ..RequestRecord::default()
        }
    }

    #[test]
    fn writes_and_queries_requests_with_attempts() {
        let dir = tempfile::tempdir().unwrap();
        let store = LogStore::open(&dir.path().join("logs.db")).unwrap();
        let writer = store.writer();
        writer.request(&sample_request("r1", "m1", 200, 1000));
        writer.attempt(&AttemptRecord {
            request_id: "r1".into(),
            attempt: 1,
            provider: "p0".into(),
            model: "m1".into(),
            status_code: Some(500),
            outcome: "http_status".into(),
            first_token_ms: None,
            duration_ms: 20,
            ..AttemptRecord::default()
        });
        writer.attempt(&AttemptRecord {
            request_id: "r1".into(),
            attempt: 2,
            provider: "p1".into(),
            model: "m1".into(),
            status_code: Some(200),
            outcome: "success".into(),
            first_token_ms: Some(120),
            duration_ms: 480,
            ..AttemptRecord::default()
        });
        writer.flush();
        let rows = store.recent(10, &LogFilter::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].failover);
        let attempts = store.attempts("r1").unwrap();
        assert_eq!(attempts.len(), 2);
        let stats = store.stats_since(0).unwrap();
        assert_eq!(stats.total, 1);
        assert_eq!(stats.ok, 1);
        assert_eq!(stats.failover, 1);
        assert_eq!(stats.avg_first_token_ms, Some(120.0));
    }

    #[test]
    fn filter_by_model_and_status() {
        let dir = tempfile::tempdir().unwrap();
        let store = LogStore::open(&dir.path().join("logs.db")).unwrap();
        let writer = store.writer();
        writer.request(&sample_request("r1", "m1", 200, 1000));
        writer.request(&sample_request("r2", "m2", 500, 2000));
        writer.flush();
        assert_eq!(store.recent(10, &LogFilter { model: Some("m2".into()), ..LogFilter::default() }).unwrap().len(), 1);
        assert_eq!(store.recent(10, &LogFilter { status: Some(500), ..LogFilter::default() }).unwrap()[0].request_id, "r2");
        assert_eq!(store.recent(10, &LogFilter { failover_only: true, ..LogFilter::default() }).unwrap().len(), 2);
    }

    #[test]
    fn prune_removes_old_rows() {
        let dir = tempfile::tempdir().unwrap();
        let store = LogStore::open(&dir.path().join("logs.db")).unwrap();
        let writer = store.writer();
        writer.request(&sample_request("r1", "m1", 200, 1000));
        writer.request(&sample_request("r2", "m1", 200, 5000));
        writer.flush();
        let removed = store.prune(3000).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(store.recent(10, &LogFilter::default()).unwrap()[0].request_id, "r2");
    }
}

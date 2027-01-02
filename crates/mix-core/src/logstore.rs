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
    pub reasoning_tokens: Option<i64>,
    pub latency_ms: Option<i64>,
    pub first_token_ms: Option<i64>,
    pub duration_ms: i64,
    pub error_message: Option<String>,
    pub client: Option<String>,
    pub session_id: Option<String>,
    pub harness: Option<String>,
    pub config_name: Option<String>,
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
    /// Captured only when the target has failure I/O logging enabled.
    pub request_body: Option<String>,
    pub response_body: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFilter {
    pub protocol: Option<Protocol>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub status: Option<i32>,
    /// Only requests whose status code is at least this (e.g. 400 for errors).
    pub min_status: Option<i32>,
    pub failover_only: bool,
    pub since_ms: Option<i64>,
    pub text: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestRow {
    pub request_id: String,
    pub started_at_ms: i64,
    pub protocol: String,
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
    pub reasoning_tokens: Option<i64>,
    pub latency_ms: Option<i64>,
    pub first_token_ms: Option<i64>,
    pub duration_ms: i64,
    pub error_message: Option<String>,
    pub client: Option<String>,
    pub session_id: Option<String>,
    pub harness: Option<String>,
    pub config_name: Option<String>,
}

impl RequestRow {
    /// Whether a 503 is only because every target's circuit was open: no
    /// request reached an upstream (all logged attempts are `circuit_open`).
    pub fn circuit_skipped(&self, attempts: &[AttemptRecord]) -> bool {
        self.status_code == 503
            && !attempts.is_empty()
            && attempts
                .iter()
                .all(|attempt| attempt.outcome == "circuit_open")
    }

    /// Tokens generated after the first content token. For non-streaming
    /// responses there is no TTFT, so the whole response duration is used.
    pub fn generation_ms(&self) -> Option<i64> {
        let duration = self.duration_ms;
        if duration <= 0 {
            return None;
        }
        let generation = match self.first_token_ms {
            Some(ttft) if ttft >= 0 && ttft < duration => duration - ttft,
            _ => duration,
        };
        (generation > 0).then_some(generation)
    }

    pub fn output_tokens_per_sec(&self) -> Option<f64> {
        let output = self.output_tokens?;
        if output <= 0 {
            return None;
        }
        let generation_ms = self.generation_ms()?;
        Some(output as f64 * 1000.0 / generation_ms as f64)
    }
}

/// One hourly bucket of the overview token chart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HourlyTokens {
    /// Start of this one-hour bucket.
    pub start_ms: i64,
    /// Prompt tokens not served from cache.
    pub input_tokens: i64,
    /// Completion tokens including reasoning.
    pub output_tokens: i64,
    /// Cached prompt tokens (read + creation where the protocol reports it).
    pub cache_tokens: i64,
}

impl HourlyTokens {
    /// Total prompt tokens, including cached prompt tokens.
    pub fn prompt_tokens(&self) -> i64 {
        self.input_tokens + self.cache_tokens
    }

    pub fn total_tokens(&self) -> i64 {
        self.prompt_tokens() + self.output_tokens
    }
}

/// Default number of hourly token buckets retained for the overview history.
pub const TOKEN_HOURS: usize = 24;
/// Longer history kept in the UI so the completed-hours chart can fill very
/// wide terminals (30 days of completed clock hours).
pub const TOKEN_HISTORY_HOURS: usize = 24 * 30;
/// Milliseconds in one token bucket.
pub const HOUR_MS: i64 = 3_600_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub total: u64,
    pub ok: u64,
    pub failover: u64,
    pub avg_first_token_ms: Option<f64>,
    /// Average total request duration over recorded requests with a
    /// positive duration.
    pub avg_duration_ms: Option<f64>,
    /// Requests per second over the most recent 60 seconds of the window.
    pub qps: Option<f64>,
    pub output_tokens_per_sec: Option<f64>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// Total tokens consumed in the window. Providers report token usage
    /// with different inclusion rules: Anthropic Messages reports cached
    /// prompt tokens separately from `input_tokens`, and Gemini reports
    /// thinking tokens separately from `candidatesTokenCount`; OpenAI
    /// protocols already include both in their prompt/completion counts.
    pub total_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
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
             final_provider, final_model, attempts, failover, input_tokens, output_tokens, \
             cache_read_tokens, cache_creation_tokens, reasoning_tokens, latency_ms, \
             first_token_ms, duration_ms, error_message, client, session_id, harness, config_name \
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
        if let Some(min_status) = filter.min_status {
            sql.push_str(" AND status_code >= ?");
            params.push(Box::new(min_status));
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
                final_model: row.get(7)?,
                attempts: row.get::<_, i64>(8)? as u32,
                failover: row.get::<_, i64>(9)? != 0,
                input_tokens: row.get(10)?,
                output_tokens: row.get(11)?,
                cache_read_tokens: row.get(12)?,
                cache_creation_tokens: row.get(13)?,
                reasoning_tokens: row.get(14)?,
                latency_ms: row.get(15)?,
                first_token_ms: row.get(16)?,
                duration_ms: row.get(17)?,
                error_message: row.get(18)?,
                client: row.get(19)?,
                session_id: row.get(20)?,
                harness: row.get(21)?,
                config_name: row.get(22)?,
            })
        })?;
        rows.collect()
    }

    pub fn attempts(&self, request_id: &str) -> rusqlite::Result<Vec<AttemptRecord>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare(
            "SELECT request_id, attempt, provider, model, status_code, outcome, error_message, \
             first_token_ms, duration_ms, request_body, response_body \
             FROM attempts WHERE request_id = ? ORDER BY attempt",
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
                request_body: row.get(9)?,
                response_body: row.get(10)?,
            })
        })?;
        rows.collect()
    }

    pub fn stats_since(&self, since_ms: i64) -> rusqlite::Result<Stats> {
        let connection = self.reader()?;
        let now = now_ms();
        let qps_since = (now - 60_000).max(since_ms);
        let qps_window_ms = (now - qps_since).max(1_000);
        let (
            total,
            ok,
            failover,
            avg,
            avg_duration,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_creation_tokens,
            total_tokens,
            generated_tokens,
            generation_ms,
            recent_requests,
        ): (
            i64,
            i64,
            i64,
            Option<f64>,
            Option<f64>,
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
        ) = connection.query_row(
            "SELECT COUNT(*), COALESCE(SUM(status_code < 400 AND status_code > 0 \
             AND COALESCE(error_message, '') = ''), 0), \
             COALESCE(SUM(failover), 0), AVG(first_token_ms), \
             AVG(CASE WHEN duration_ms > 0 THEN duration_ms END), \
             COALESCE(SUM(COALESCE(input_tokens, 0)), 0), \
             COALESCE(SUM(COALESCE(output_tokens, 0)), 0), \
             COALESCE(SUM(COALESCE(cache_read_tokens, 0)), 0), \
             COALESCE(SUM(COALESCE(cache_creation_tokens, 0)), 0), \
             COALESCE(SUM(COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0) \
                      + CASE WHEN protocol = 'messages' \
                             THEN COALESCE(cache_read_tokens, 0) + COALESCE(cache_creation_tokens, 0) \
                             ELSE 0 END \
                      + CASE WHEN protocol = 'gemini' \
                             THEN COALESCE(reasoning_tokens, 0) ELSE 0 END), 0), \
             COALESCE(SUM(CASE WHEN output_tokens > 0 AND duration_ms > COALESCE(first_token_ms, 0) \
                      THEN output_tokens ELSE 0 END), 0), \
             COALESCE(SUM(CASE WHEN output_tokens > 0 AND duration_ms > COALESCE(first_token_ms, 0) \
                      THEN duration_ms - COALESCE(first_token_ms, 0) ELSE 0 END), 0), \
             COALESCE(SUM(CASE WHEN started_at_ms >= ?2 THEN 1 ELSE 0 END), 0) \
             FROM requests WHERE started_at_ms >= ?1",
            rusqlite::params![since_ms, qps_since],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, Option<i64>>(1)?.unwrap_or(0),
                    row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                    row.get(11)?,
                    row.get(12)?,
                ))
            },
        )?;
        Ok(Stats {
            total: total as u64,
            ok: ok as u64,
            failover: failover as u64,
            avg_first_token_ms: avg,
            avg_duration_ms: avg_duration,
            qps: (total > 0).then_some(recent_requests as f64 * 1_000.0 / qps_window_ms as f64),
            output_tokens_per_sec: (generation_ms > 0)
                .then_some(generated_tokens as f64 * 1000.0 / generation_ms as f64),
            input_tokens,
            output_tokens,
            total_tokens,
            cache_read_tokens,
            cache_creation_tokens,
        })
    }

    /// Token usage for the last 24 completed clock-hour buckets before
    /// the current hour, oldest first (the current, still-running hour is
    /// handled separately by [`Self::current_hour_tokens`]). The three
    /// series partition `total_tokens` with the same protocol semantics as
    /// [`Self::stats_since`]: cached input is split out of the prompt for
    /// OpenAI/Gemini, and Gemini thinking tokens are folded into output.
    pub fn hourly_tokens(&self, now_ms: i64) -> rusqlite::Result<Vec<HourlyTokens>> {
        self.hourly_tokens_for(now_ms, TOKEN_HOURS)
    }

    /// Token usage for the last `hours` completed clock hours before the
    /// current hour, oldest first.
    pub fn hourly_tokens_for(
        &self,
        now_ms: i64,
        hours: usize,
    ) -> rusqlite::Result<Vec<HourlyTokens>> {
        if hours == 0 {
            return Ok(Vec::new());
        }
        let current_hour = now_ms.div_euclid(HOUR_MS) * HOUR_MS;
        let first_start = current_hour - hours as i64 * HOUR_MS;
        let connection = self.reader()?;
        let mut statement = connection.prepare(
            "SELECT (started_at_ms - ?1) / 3600000 AS bucket_index, \
             COALESCE(SUM(CASE WHEN protocol = 'messages' \
                 THEN COALESCE(input_tokens, 0) \
                 ELSE MAX(COALESCE(input_tokens, 0) - COALESCE(cache_read_tokens, 0), 0) END), 0), \
             COALESCE(SUM(CASE WHEN protocol = 'gemini' \
                 THEN COALESCE(output_tokens, 0) + COALESCE(reasoning_tokens, 0) \
                 ELSE COALESCE(output_tokens, 0) END), 0), \
             COALESCE(SUM(COALESCE(cache_read_tokens, 0) \
                 + CASE WHEN protocol = 'messages' \
                        THEN COALESCE(cache_creation_tokens, 0) ELSE 0 END), 0) \
             FROM requests WHERE started_at_ms >= ?1 AND started_at_ms < ?2 \
             GROUP BY bucket_index ORDER BY bucket_index",
        )?;
        let mut buckets: Vec<HourlyTokens> = (0..hours)
            .map(|index| HourlyTokens {
                start_ms: first_start + index as i64 * HOUR_MS,
                ..Default::default()
            })
            .collect();
        let rows = statement.query_map([first_start, current_hour], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?;
        for row in rows {
            let (index, input, output, cache) = row?;
            if (0..hours as i64).contains(&index) {
                let bucket = &mut buckets[index as usize];
                bucket.input_tokens = input;
                bucket.output_tokens = output;
                bucket.cache_tokens = cache;
            }
        }
        Ok(buckets)
    }

    /// Token usage accumulated so far in the current clock hour.
    pub fn current_hour_tokens(&self, now_ms: i64) -> rusqlite::Result<HourlyTokens> {
        let hour_start = now_ms.div_euclid(HOUR_MS) * HOUR_MS;
        let hour_end = hour_start + HOUR_MS;
        let connection = self.reader()?;
        let (input, output, cache) = connection.query_row(
            "SELECT \
             COALESCE(SUM(CASE WHEN protocol = 'messages' \
                 THEN COALESCE(input_tokens, 0) \
                 ELSE MAX(COALESCE(input_tokens, 0) - COALESCE(cache_read_tokens, 0), 0) END), 0), \
             COALESCE(SUM(CASE WHEN protocol = 'gemini' \
                 THEN COALESCE(output_tokens, 0) + COALESCE(reasoning_tokens, 0) \
                 ELSE COALESCE(output_tokens, 0) END), 0), \
             COALESCE(SUM(COALESCE(cache_read_tokens, 0) \
                 + CASE WHEN protocol = 'messages' \
                        THEN COALESCE(cache_creation_tokens, 0) ELSE 0 END), 0) \
             FROM requests WHERE started_at_ms >= ?1 AND started_at_ms < ?2",
            [hour_start, hour_end],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )?;
        Ok(HourlyTokens {
            start_ms: hour_start,
            input_tokens: input,
            output_tokens: output,
            cache_tokens: cache,
        })
    }

    pub fn prune(&self, before_ms: i64) -> rusqlite::Result<usize> {
        self.writer.flush();
        let connection = Connection::open(&self.path)?;
        connection.execute(
            "DELETE FROM attempts WHERE request_id IN (SELECT request_id FROM requests WHERE started_at_ms < ?1)",
            [before_ms],
        )?;
        let removed =
            connection.execute("DELETE FROM requests WHERE started_at_ms < ?1", [before_ms])?;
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
             output_tokens, cache_read_tokens, cache_creation_tokens, reasoning_tokens, latency_ms, \
             first_token_ms, duration_ms, error_message, client, session_id, harness, config_name) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
        )
        .expect("prepare request insert");
    let mut insert_attempt = connection
        .prepare(
            "INSERT OR REPLACE INTO attempts (request_id, attempt, provider, model, status_code, \
             outcome, error_message, first_token_ms, duration_ms, request_body, response_body) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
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
                    record.reasoning_tokens,
                    record.latency_ms,
                    record.first_token_ms,
                    record.duration_ms,
                    record.error_message,
                    record.client,
                    record.session_id,
                    record.harness,
                    record.config_name,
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
                    record.request_body,
                    record.response_body,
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
            reasoning_tokens INTEGER,
            latency_ms INTEGER,
            first_token_ms INTEGER,
            duration_ms INTEGER NOT NULL DEFAULT 0,
            error_message TEXT,
            client TEXT,
            session_id TEXT,
            harness TEXT,
            config_name TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_requests_started ON requests(started_at_ms DESC);
        CREATE INDEX IF NOT EXISTS idx_requests_model ON requests(external_model);
        CREATE INDEX IF NOT EXISTS idx_requests_status ON requests(status_code);
        -- The errors panel asks for the newest 400+ rows. Without this partial
        -- index SQLite walks idx_requests_started over the whole table looking
        -- for errors, so the query gets slower as the log grows.
        CREATE INDEX IF NOT EXISTS idx_requests_errors_started
            ON requests(started_at_ms DESC) WHERE status_code >= 400;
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
            request_body TEXT,
            response_body TEXT,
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
    )?;
    ensure_column(connection, "requests", "reasoning_tokens", "INTEGER")?;
    ensure_column(connection, "requests", "harness", "TEXT")?;
    ensure_column(connection, "requests", "config_name", "TEXT")?;
    ensure_column(connection, "attempts", "request_body", "TEXT")?;
    ensure_column(connection, "attempts", "response_body", "TEXT")?;
    Ok(())
}

fn ensure_column(
    connection: &Connection,
    table: &str,
    column: &str,
    declaration: &str,
) -> rusqlite::Result<()> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let existing = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !existing.iter().any(|name| name == column) {
        connection.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN {column} {declaration}"
        ))?;
    }
    Ok(())
}

/// The probe cache lives beside the logs in the same database.
pub fn load_probe_cache(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<Vec<(String, String)>> {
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
            final_model: Some(format!("{model}-upstream")),
            attempts: 2,
            failover: true,
            input_tokens: Some(1_000),
            output_tokens: Some(50),
            cache_read_tokens: Some(400),
            cache_creation_tokens: Some(20),
            reasoning_tokens: Some(10),
            latency_ms: Some(100),
            first_token_ms: Some(100),
            duration_ms: 600,
            client: Some("opencode".into()),
            session_id: Some("session-1".into()),
            harness: Some("opencode".into()),
            config_name: Some("default".into()),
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
        assert_eq!(rows[0].final_model.as_deref(), Some("m1-upstream"));
        assert_eq!(rows[0].input_tokens, Some(1_000));
        assert_eq!(rows[0].output_tokens, Some(50));
        assert_eq!(rows[0].cache_read_tokens, Some(400));
        assert_eq!(rows[0].cache_creation_tokens, Some(20));
        assert_eq!(rows[0].reasoning_tokens, Some(10));
        assert_eq!(rows[0].harness.as_deref(), Some("opencode"));
        assert_eq!(rows[0].config_name.as_deref(), Some("default"));
        assert_eq!(rows[0].client.as_deref(), Some("opencode"));
        assert_eq!(rows[0].generation_ms(), Some(500));
        assert_eq!(rows[0].output_tokens_per_sec(), Some(100.0));
        let attempts = store.attempts("r1").unwrap();
        assert_eq!(attempts.len(), 2);
        let stats = store.stats_since(0).unwrap();
        assert_eq!(stats.total, 1);
        assert_eq!(stats.ok, 1);
        assert_eq!(stats.failover, 1);
        assert_eq!(stats.avg_first_token_ms, Some(100.0));
        assert_eq!(stats.avg_duration_ms, Some(600.0));
        assert_eq!(stats.qps, Some(0.0));
        assert_eq!(stats.output_tokens_per_sec, Some(100.0));
        assert_eq!(stats.input_tokens, 1_000);
        assert_eq!(stats.output_tokens, 50);
        assert_eq!(stats.total_tokens, 1_050);
        assert_eq!(stats.cache_read_tokens, 400);
        assert_eq!(stats.cache_creation_tokens, 20);
    }

    #[test]
    fn stream_errors_with_200_are_not_counted_as_ok() {
        let dir = tempfile::tempdir().unwrap();
        let store = LogStore::open(&dir.path().join("logs.db")).unwrap();
        let writer = store.writer();
        let mut record = sample_request("r-stream", "m1", 200, 1000);
        record.error_message = Some("stream idle timeout".into());
        record.failover = false;
        writer.request(&record);
        writer.flush();
        let stats = store.stats_since(0).unwrap();
        assert_eq!(stats.total, 1);
        assert_eq!(stats.ok, 0);
    }

    #[test]
    fn migrates_existing_request_tables_without_losing_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs.db");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE requests (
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
                INSERT INTO requests (request_id, started_at_ms, protocol, external_model)
                VALUES ('old', 1000, 'chat', 'm1');",
            )
            .unwrap();
        drop(connection);

        let store = LogStore::open(&path).unwrap();
        let rows = store.recent(10, &LogFilter::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].request_id, "old");
        assert!(rows[0].reasoning_tokens.is_none());
        assert!(rows[0].harness.is_none());
        assert!(rows[0].config_name.is_none());
    }

    #[test]
    fn filter_by_model_and_status() {
        let dir = tempfile::tempdir().unwrap();
        let store = LogStore::open(&dir.path().join("logs.db")).unwrap();
        let writer = store.writer();
        writer.request(&sample_request("r1", "m1", 200, 1000));
        writer.request(&sample_request("r2", "m2", 500, 2000));
        writer.flush();
        assert_eq!(
            store
                .recent(
                    10,
                    &LogFilter {
                        model: Some("m2".into()),
                        ..LogFilter::default()
                    }
                )
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .recent(
                    10,
                    &LogFilter {
                        status: Some(500),
                        ..LogFilter::default()
                    }
                )
                .unwrap()[0]
                .request_id,
            "r2"
        );
        assert_eq!(
            store
                .recent(
                    10,
                    &LogFilter {
                        failover_only: true,
                        ..LogFilter::default()
                    }
                )
                .unwrap()
                .len(),
            2
        );
        // "errors only" keeps status >= 400 (the 500 row here).
        let errors = store
            .recent(
                10,
                &LogFilter {
                    min_status: Some(400),
                    ..LogFilter::default()
                },
            )
            .unwrap();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].request_id, "r2");
    }

    #[test]
    fn empty_stats_are_zeroed() {
        let dir = tempfile::tempdir().unwrap();
        let store = LogStore::open(&dir.path().join("logs.db")).unwrap();
        let stats = store.stats_since(0).unwrap();
        assert_eq!(stats.total, 0);
        assert_eq!(stats.ok, 0);
        assert_eq!(stats.failover, 0);
        assert_eq!(stats.avg_first_token_ms, None);
        assert_eq!(stats.avg_duration_ms, None);
        assert_eq!(stats.qps, None);
        assert_eq!(stats.output_tokens_per_sec, None);
        assert_eq!(stats.input_tokens, 0);
        assert_eq!(stats.output_tokens, 0);
        assert_eq!(stats.total_tokens, 0);
    }

    #[test]
    fn qps_counts_recent_requests() {
        let dir = tempfile::tempdir().unwrap();
        let store = LogStore::open(&dir.path().join("logs.db")).unwrap();
        let writer = store.writer();
        let now = now_ms();
        writer.request(&sample_request("r1", "m1", 200, now));
        writer.request(&sample_request("r2", "m1", 200, now - 30_000));
        writer.flush();
        let stats = store.stats_since(now - 24 * 3600 * 1000).unwrap();
        let qps = stats.qps.unwrap();
        assert!(qps > 0.0 && qps < 0.1, "unexpected qps: {qps}");
    }

    #[test]
    fn total_tokens_matches_each_protocols_usage_semantics() {
        let dir = tempfile::tempdir().unwrap();
        let store = LogStore::open(&dir.path().join("logs.db")).unwrap();
        let writer = store.writer();
        // Messages reports cached prompt tokens separately from input_tokens.
        let mut messages = sample_request("messages", "m1", 200, 1000);
        messages.protocol = Protocol::Messages;
        messages.input_tokens = Some(100);
        messages.output_tokens = Some(20);
        messages.cache_read_tokens = Some(400);
        messages.cache_creation_tokens = Some(30);
        messages.reasoning_tokens = None;
        writer.request(&messages);

        // Chat/Responses prompt/completion counts already include cached and
        // reasoning tokens; adding them again would double count.
        let mut chat = sample_request("chat", "m1", 200, 1000);
        chat.protocol = Protocol::Chat;
        chat.input_tokens = Some(500);
        chat.output_tokens = Some(25);
        chat.cache_read_tokens = Some(400);
        chat.reasoning_tokens = Some(10);
        writer.request(&chat);

        let mut responses = sample_request("responses", "m1", 200, 1000);
        responses.protocol = Protocol::Responses;
        responses.input_tokens = Some(500);
        responses.output_tokens = Some(25);
        responses.cache_read_tokens = Some(400);
        responses.reasoning_tokens = Some(10);
        writer.request(&responses);

        // Gemini reports thinking tokens outside candidatesTokenCount, while
        // cached prompt tokens are already part of promptTokenCount.
        let mut gemini = sample_request("gemini", "m1", 200, 1000);
        gemini.protocol = Protocol::Gemini;
        gemini.input_tokens = Some(100);
        gemini.output_tokens = Some(20);
        gemini.cache_read_tokens = Some(40);
        gemini.reasoning_tokens = Some(7);
        writer.request(&gemini);
        writer.flush();

        let stats = store.stats_since(0).unwrap();
        assert_eq!(
            stats.total_tokens,
            (100 + 20 + 400 + 30) + (500 + 25) + (500 + 25) + (100 + 20 + 7)
        );
    }

    #[test]
    fn hourly_tokens_returns_24_completed_clock_hours() {
        let dir = tempfile::tempdir().unwrap();
        let store = LogStore::open(&dir.path().join("logs.db")).unwrap();
        let writer = store.writer();
        let now = 1_000 * HOUR_MS + 30 * 60 * 1000;
        let current_hour = 1_000 * HOUR_MS;
        let first_hour = current_hour - TOKEN_HOURS as i64 * HOUR_MS;

        // Current, unfinished hour: only in current_hour_tokens.
        let mut messages = sample_request("messages", "m1", 200, now - 10 * 60 * 1000);
        messages.protocol = Protocol::Messages;
        messages.input_tokens = Some(100);
        messages.output_tokens = Some(20);
        messages.cache_read_tokens = Some(40);
        messages.cache_creation_tokens = Some(5);
        writer.request(&messages);

        // Previous completed hour (last bucket): Chat cached input is moved
        // out of input, while reasoning stays part of output.
        let mut chat = sample_request("chat", "m1", 200, current_hour - HOUR_MS + 5);
        chat.protocol = Protocol::Chat;
        chat.input_tokens = Some(50);
        chat.output_tokens = Some(10);
        chat.cache_read_tokens = Some(20);
        chat.reasoning_tokens = Some(5);
        writer.request(&chat);

        // Oldest completed bucket: Gemini thinking tokens count as output
        // and cached prompt tokens are separated from input.
        let mut gemini = sample_request("gemini", "m1", 200, first_hour + 1);
        gemini.protocol = Protocol::Gemini;
        gemini.input_tokens = Some(100);
        gemini.output_tokens = Some(20);
        gemini.cache_read_tokens = Some(30);
        gemini.reasoning_tokens = Some(7);
        writer.request(&gemini);

        // Outside the completed 24 hours: ignored by the hourly buckets.
        let mut old = sample_request("old", "m1", 200, first_hour - 1);
        old.protocol = Protocol::Messages;
        old.input_tokens = Some(9_999);
        writer.request(&old);
        writer.flush();

        let buckets = store.hourly_tokens(now).unwrap();
        assert_eq!(buckets.len(), TOKEN_HOURS);
        assert_eq!(buckets.first().unwrap().start_ms, first_hour);
        assert_eq!(buckets.last().unwrap().start_ms, current_hour - HOUR_MS);

        // The overview can request a longer window for wide terminals; the
        // newest requested clock hours are still the last completed hours.
        let recent = store.hourly_tokens_for(now, 2).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].start_ms, current_hour - 2 * HOUR_MS);
        assert_eq!(recent[1].start_ms, current_hour - HOUR_MS);
        assert_eq!(recent[1].total_tokens(), 60);
        assert!(store.hourly_tokens_for(now, 0).unwrap().is_empty());

        let previous = buckets.last().unwrap();
        assert_eq!(previous.input_tokens, 30);
        assert_eq!(previous.output_tokens, 10);
        assert_eq!(previous.cache_tokens, 20);
        assert_eq!(previous.prompt_tokens(), 50);
        assert_eq!(previous.total_tokens(), 60);

        let oldest = buckets.first().unwrap();
        assert_eq!(oldest.input_tokens, 70);
        assert_eq!(oldest.output_tokens, 27);
        assert_eq!(oldest.cache_tokens, 30);
        assert_eq!(oldest.prompt_tokens(), 100);
        assert_eq!(oldest.total_tokens(), 127);
        assert!(
            buckets[1..TOKEN_HOURS - 1]
                .iter()
                .all(|bucket| bucket.total_tokens() == 0)
        );

        let live = store.current_hour_tokens(now).unwrap();
        assert_eq!(live.start_ms, current_hour);
        assert_eq!(live.input_tokens, 100);
        assert_eq!(live.output_tokens, 20);
        assert_eq!(live.cache_tokens, 45);
        assert_eq!(live.prompt_tokens(), 145);
        assert_eq!(live.total_tokens(), 165);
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
        assert_eq!(
            store.recent(10, &LogFilter::default()).unwrap()[0].request_id,
            "r2"
        );
    }
}

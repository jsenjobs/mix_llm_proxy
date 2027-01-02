//! UI state, the background gateway thread and config reloading.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mix_core::config::{Config, SharedConfig};
use mix_core::logstore::LogStore;
use mix_core::probe::{ProbeCache, ProbeReport, UsageReport};
use mix_core::script::Scripts;

/// What the gateway thread reports back to the UI.
#[derive(Clone, Debug)]
pub enum ServerEvent {
    Listening(std::net::SocketAddr),
    Error(String),
    ConfigReloaded,
    ProbeDone {
        provider: String,
        report: ProbeReport,
    },
    /// A usage-only refresh; it must not overwrite the provider's capability
    /// data the way a full `ProbeDone` report does.
    UsageUpdated {
        provider: String,
        usage: Option<UsageReport>,
    },
}

/// How often the gateway deletes log rows past `log_retention_days`.
const PRUNE_INTERVAL: Duration = Duration::from_secs(3600);

/// Owns the running gateway and the shared state the UI reads.
pub struct Gateway {
    pub config: SharedConfig,
    pub logs: Arc<LogStore>,
    pub circuits: mix_server::forward::SharedCircuits,
    scripts: mix_server::forward::SharedScripts,
    /// The single database (settings, logs, probe cache).
    pub database: PathBuf,
    pub home: PathBuf,
    pub events: crossbeam_channel::Receiver<ServerEvent>,
    pub events_tx: crossbeam_channel::Sender<ServerEvent>,
    pub started_at: Instant,
    pub running: Arc<AtomicBool>,
}

impl Gateway {
    /// Start the gateway on a background thread with its own tokio runtime.
    ///
    /// The listen address is bound here, before the UI starts, so a busy
    /// port fails loudly instead of showing a UI that never serves.
    pub fn start(initial: Config) -> anyhow::Result<Gateway> {
        let listen = initial.server.listen.clone();
        let listener = std::net::TcpListener::bind(&listen).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AddrInUse {
                crate::port_in_use(&listen)
            } else {
                anyhow::anyhow!("无法监听 {listen}: {error}")
            }
        })?;
        listener.set_nonblocking(true)?;
        let home = Config::home();
        std::fs::create_dir_all(&home)?;
        let database = Config::database_path();
        let logs = Arc::new(LogStore::open(&database)?);
        if initial.server.log_retention_days > 0 {
            let cutoff = mix_server::forward::now_ms()
                - (initial.server.log_retention_days as i64) * 24 * 3600 * 1000;
            let _ = logs.prune(cutoff);
        }
        let scripts = Scripts::compile(&initial)
            .map_err(|errors| anyhow::anyhow!("script errors: {errors:?}"))?;
        let shared: SharedConfig = Arc::new(arc_swap::ArcSwap::from_pointee(initial));
        let circuits = std::sync::Arc::new(std::sync::Mutex::new(
            mix_core::circuit::Circuits::new(&shared.load().failover),
        ));
        let scripts = Arc::new(arc_swap::ArcSwap::from_pointee(scripts));
        let (event_tx, events) = crossbeam_channel::unbounded();
        let events_tx = event_tx.clone();
        let running = Arc::new(AtomicBool::new(true));
        let thread_shared = shared.clone();
        let thread_logs = logs.clone();
        let thread_circuits = circuits.clone();
        let thread_scripts = scripts.clone();
        let thread_running = running.clone();
        let thread_events = events_tx.clone();

        std::thread::Builder::new()
            .name("mix-gateway".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = event_tx.send(ServerEvent::Error(error.to_string()));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let mut state = mix_server::AppState::new(
                        thread_shared.clone(),
                        (*thread_logs).clone_ref(),
                    );
                    state.circuits = thread_circuits;
                    state.scripts = thread_scripts.clone();
                    let server_logs = state.logs.clone();
                    match mix_server::serve_listener(state, listener).await {
                        Ok(handle) => {
                            let _ = thread_events.send(ServerEvent::Listening(handle.addr));
                            // Settings are applied by the TUI's save action, which
                            // swaps the shared config in-process; the wait here only
                            // keeps the runtime alive for the listener. Prune old
                            // logs periodically too: startup-only pruning lets a
                            // long-running process grow the database forever.
                            let mut next_prune = tokio::time::Instant::now() + PRUNE_INTERVAL;
                            while thread_running.load(Ordering::Relaxed) {
                                tokio::time::sleep(Duration::from_millis(250)).await;
                                if tokio::time::Instant::now() >= next_prune {
                                    next_prune = tokio::time::Instant::now() + PRUNE_INTERVAL;
                                    let retention = thread_shared.load().server.log_retention_days;
                                    if retention > 0 {
                                        let cutoff = mix_server::forward::now_ms()
                                            - (retention as i64) * 24 * 3600 * 1000;
                                        let logs = server_logs.clone();
                                        let _ = tokio::task::spawn_blocking(move || {
                                            let _ = logs.prune(cutoff);
                                        })
                                        .await;
                                    }
                                }
                            }
                            let _ = handle.shutdown.send(());
                            let _ = handle.join.await;
                        }
                        Err(error) => {
                            let _ = thread_events.send(ServerEvent::Error(error.to_string()));
                        }
                    }
                });
            })?;
        Ok(Gateway {
            config: shared,
            logs,
            circuits,
            scripts,
            events_tx,
            database,
            home,
            events,
            started_at: Instant::now(),
            running,
        })
    }

    /// Save a validated config into the database, swap it in and compile scripts.
    pub fn save(&self, config: &Config) -> Result<(), mix_core::config::ConfigError> {
        let scripts =
            Scripts::compile(config).map_err(mix_core::config::ConfigError::Validation)?;
        let previous = self.config.load_full();
        let changed_providers: Vec<String> = config
            .providers
            .iter()
            .filter(|(name, next)| {
                previous.providers.get(*name).is_none_or(|old| {
                    old.base_url != next.base_url
                        || old.api_key != next.api_key
                        || old.base_url_overrides != next.base_url_overrides
                        || old.auth_header != next.auth_header
                        || old.inject_stream_usage != next.inject_stream_usage
                })
            })
            .map(|(name, _)| name.clone())
            .collect();
        let connection = rusqlite::Connection::open(&self.database)?;
        mix_core::config::init_settings(&connection)?;
        config.save_db(&connection)?;
        self.config.store(Arc::new(config.clone()));
        self.scripts.store(Arc::new(scripts));
        // Saving a provider endpoint immediately discovers and persists its
        // model list; model-list-only changes do not trigger another probe.
        for provider in changed_providers {
            self.probe_in_background(provider);
        }
        Ok(())
    }

    /// Probe a provider in the background; the report arrives as a
    /// `ProbeDone` event on the gateway's event stream.
    pub fn probe_in_background(&self, provider: String) {
        let config = (*self.config.load_full()).clone();
        spawn_probe(provider, config, self.home.clone(), self.events_tx.clone());
    }

    /// Read the probe cache out of the database.
    pub fn probe_cache(&self) -> ProbeCache {
        match rusqlite::Connection::open(&self.database) {
            Ok(connection) => ProbeCache::load(&connection),
            Err(_) => ProbeCache::default(),
        }
    }

    /// Persist one provider's probe report.
    pub fn store_probe(&self, provider: &str, cache: &ProbeCache) {
        if let Ok(connection) = rusqlite::Connection::open(&self.database) {
            cache.store(&connection, provider);
        }
    }

    /// Ask the gateway thread to stop.
    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

/// A small helper so the gateway thread can take its own Arc<LogStore> clone.
trait LogStoreClone {
    fn clone_ref(&self) -> LogStore;
}

impl LogStoreClone for LogStore {
    fn clone_ref(&self) -> LogStore {
        // The gateway thread needs its own handle only for `prune` at startup;
        // a no-op store would be wrong, so re-open by path.
        LogStore::open(self.path()).expect("reopen log store")
    }
}

pub fn load_probe_cache(gateway: &Gateway) -> ProbeCache {
    gateway.probe_cache()
}

/// Refresh only a provider's usage reading, leaving its protocol/model data alone.
pub fn spawn_usage_probe(
    provider: String,
    config: Config,
    tx: crossbeam_channel::Sender<ServerEvent>,
) {
    std::thread::Builder::new()
        .name("mix-usage".into())
        .spawn(move || {
            let Some(entry) = config.providers.get(&provider) else {
                return;
            };
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(_) => return,
            };
            runtime.block_on(async {
                let client = reqwest::Client::new();
                let usage = mix_core::probe::probe_usage(entry, &client).await;
                let _ = tx.send(ServerEvent::UsageUpdated { provider, usage });
            });
        })
        .ok();
}

/// Refresh a provider's capabilities in the background.
pub fn spawn_probe(
    provider: String,
    config: Config,
    _home: PathBuf,
    tx: crossbeam_channel::Sender<ServerEvent>,
) {
    std::thread::Builder::new()
        .name("mix-probe".into())
        .spawn(move || {
            let Some(entry) = config.providers.get(&provider) else {
                return;
            };
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(_) => return,
            };
            runtime.block_on(async {
                let client = reqwest::Client::new();
                let report = mix_core::probe::probe_provider(entry, &client).await;
                let database = Config::database_path();
                if let Ok(connection) = rusqlite::Connection::open(&database)
                    && let Ok(text) = serde_json::to_string(&report)
                {
                    let _ = mix_core::logstore::save_probe_entry(&connection, &provider, &text);
                }
                let _ = tx.send(ServerEvent::ProbeDone { provider, report });
            });
        })
        .ok();
}

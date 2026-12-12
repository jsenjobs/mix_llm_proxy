//! UI state, the background gateway thread and config reloading.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mix_core::config::{Config, SharedConfig};
use mix_core::logstore::LogStore;
use mix_core::probe::{ProbeCache, ProbeReport};
use mix_core::script::Scripts;

/// What the gateway thread reports back to the UI.
#[derive(Clone, Debug)]
pub enum ServerEvent {
    Listening(std::net::SocketAddr),
    Error(String),
    ConfigReloaded,
    ProbeDone { provider: String, report: ProbeReport },
}

/// Owns the running gateway and the shared state the UI reads.
pub struct Gateway {
    pub config: SharedConfig,
    pub logs: Arc<LogStore>,
    pub circuits: mix_server::forward::SharedCircuits,
    pub config_path: PathBuf,
    pub home: PathBuf,
    pub events: crossbeam_channel::Receiver<ServerEvent>,
    pub started_at: Instant,
    pub running: Arc<AtomicBool>,
}

impl Gateway {
    /// Start the gateway on a background thread with its own tokio runtime.
    pub fn start(config_path: PathBuf, initial: Config) -> anyhow::Result<Gateway> {
        let home = Config::home();
        std::fs::create_dir_all(&home)?;
        let logs = Arc::new(LogStore::open(&home.join("logs.db"))?);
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
        let running = Arc::new(AtomicBool::new(true));
        let thread_shared = shared.clone();
        let thread_logs = logs.clone();
        let thread_circuits = circuits.clone();
        let thread_scripts = scripts;
        let thread_running = running.clone();
        let thread_path = config_path.clone();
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
                    let mut state = mix_server::AppState::new(thread_shared.clone(), (*thread_logs).clone_ref());
                    state.circuits = thread_circuits;
                    state.scripts = thread_scripts.clone();
                    let listen = thread_shared.load().server.listen.clone();
                    match mix_server::start(state, &listen).await {
                        Ok(handle) => {
                            let _ = event_tx.send(ServerEvent::Listening(handle.addr));
                            // Reload the config whenever the file changes on disk.
                            let mut last_write = mtime(&thread_path);
                            loop {
                                tokio::time::sleep(Duration::from_millis(500)).await;
                                if !thread_running.load(Ordering::Relaxed) {
                                    break;
                                }
                                let current = mtime(&thread_path);
                                if current.is_some() && current != last_write {
                                    last_write = current;
                                    if mix_core::config::reload_shared(&thread_shared, &thread_path).is_ok()
                                        && let Ok(config) = Config::load(&thread_path)
                                        && let Ok(scripts) = Scripts::compile(&config)
                                    {
                                        thread_scripts.store(Arc::new(scripts));
                                        let _ = event_tx.send(ServerEvent::ConfigReloaded);
                                    }
                                }
                            }
                            let _ = handle.shutdown.send(());
                            let _ = handle.join.await;
                        }
                        Err(error) => {
                            let _ = event_tx.send(ServerEvent::Error(error.to_string()));
                        }
                    }
                });
            })?;
        Ok(Gateway {
            config: shared,
            logs,
            circuits,
            config_path,
            home,
            events,
            started_at: Instant::now(),
            running,
        })
    }

    /// Save a validated config, swap it in and recompile scripts.
    pub fn save(&self, config: &Config) -> Result<(), mix_core::config::ConfigError> {
        let scripts = Scripts::compile(config)
            .map_err(mix_core::config::ConfigError::Validation)?;
        config.save(&self.config_path)?;
        self.config.store(Arc::new(config.clone()));
        Ok(())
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

fn mtime(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The probe cache lives beside the config and is disposable.
pub fn probe_cache_path(home: &std::path::Path) -> PathBuf {
    home.join("capabilities.json")
}

pub fn load_probe_cache(home: &std::path::Path) -> ProbeCache {
    ProbeCache::load(&probe_cache_path(home))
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
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime,
                Err(_) => return,
            };
            runtime.block_on(async {
                let client = reqwest::Client::new();
                let usage = mix_core::probe::probe_usage(entry, &client).await;
                let mut report = ProbeReport::default();
                report.usage = usage;
                let _ = tx.send(ServerEvent::ProbeDone { provider, report });
            });
        })
        .ok();
}

/// Refresh a provider's capabilities in the background.
pub fn spawn_probe(
    provider: String,
    config: Config,
    home: PathBuf,
    tx: crossbeam_channel::Sender<ServerEvent>,
) {
    std::thread::Builder::new()
        .name("mix-probe".into())
        .spawn(move || {
            let Some(entry) = config.providers.get(&provider) else {
                return;
            };
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime,
                Err(_) => return,
            };
            runtime.block_on(async {
                let client = reqwest::Client::new();
                let report = mix_core::probe::probe_provider(entry, &client).await;
                let mut cache = load_probe_cache(&home);
                cache.0.insert(provider.clone(), report.clone());
                cache.save(&probe_cache_path(&home));
                let _ = tx.send(ServerEvent::ProbeDone { provider, report });
            });
        })
        .ok();
}

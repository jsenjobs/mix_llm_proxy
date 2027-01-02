//! mix-llm-proxy: one gateway process, TUI by default, `serve` for headless.
//!
//! There is no configuration file: everything (settings, logs, probe cache)
//! lives in one SQLite database under the platform's app-data directory.

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "mix-llm-proxy",
    version,
    about = "Unified LLM gateway with provider failover"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the terminal UI and the gateway (default).
    Tui,
    /// Run the gateway without the UI.
    Serve {
        /// Override the configured listen port.
        #[arg(long)]
        port: Option<u16>,
    },
    /// Print where the database lives.
    DbPath,
    /// Probe one provider and print what it serves.
    Probe { provider: String },
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "mix_llm_proxy=info,mix_server=info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Tui) {
        Command::Tui => mix_tui::run(),
        Command::Serve { port } => serve(port),
        Command::DbPath => {
            println!("{}", mix_core::config::Config::database_path().display());
            Ok(())
        }
        Command::Probe { provider } => probe(provider),
    }
}

/// Open the database and read the current settings.
fn load() -> anyhow::Result<(mix_core::config::Config, rusqlite::Connection)> {
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home)?;
    let connection = rusqlite::Connection::open(mix_core::config::Config::database_path())?;
    mix_core::config::init_settings(&connection)?;
    let config = mix_core::config::Config::load_db(&connection)?;
    Ok((config, connection))
}

fn serve(port_override: Option<u16>) -> anyhow::Result<()> {
    let (mut config, _connection) = load()?;
    if let Some(port) = port_override {
        let host = config
            .server
            .listen
            .rsplit_once(':')
            .map(|(host, _)| host.to_string())
            .unwrap_or_else(|| "127.0.0.1".into());
        config.server.listen = format!("{host}:{port}");
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let database = mix_core::config::Config::database_path();
        let logs = mix_core::logstore::LogStore::open(&database)?;
        if config.server.log_retention_days > 0 {
            let cutoff = mix_core::logstore::now_ms()
                - (config.server.log_retention_days as i64) * 24 * 3600 * 1000;
            let _ = logs.prune(cutoff);
        }
        let scripts = mix_core::script::Scripts::compile(&config)
            .map_err(|errors| anyhow::anyhow!("script errors: {errors:?}"))?;
        let shared: mix_core::config::SharedConfig =
            std::sync::Arc::new(arc_swap::ArcSwap::from_pointee(config));
        let state = mix_server::AppState::new(shared, logs);
        state.scripts.store(std::sync::Arc::new(scripts));
        let listen = state.config.load().server.listen.clone();
        let prune_config = state.config.clone();
        let prune_logs = state.logs.clone();
        let handle = mix_server::start(state, &listen).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::AddrInUse {
                mix_tui::port_in_use(&listen)
            } else {
                anyhow::anyhow!("无法监听 {listen}: {error}")
            }
        })?;
        println!("listening on http://{}", handle.addr);
        let mut prune_tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        prune_tick.tick().await;
        loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break,
                _ = prune_tick.tick() => {
                    let retention = prune_config.load().server.log_retention_days;
                    if retention > 0 {
                        let cutoff = mix_core::logstore::now_ms()
                            - (retention as i64) * 24 * 3600 * 1000;
                        let logs = prune_logs.clone();
                        let _ = tokio::task::spawn_blocking(move || logs.prune(cutoff)).await;
                    }
                }
            }
        }
        let _ = handle.shutdown.send(());
        let _ = handle.join.await;
        Ok::<_, anyhow::Error>(())
    })
}

fn probe(provider: String) -> anyhow::Result<()> {
    let (config, connection) = load()?;
    let Some(entry) = config.providers.get(&provider) else {
        anyhow::bail!("provider `{provider}` is not configured");
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let client = reqwest::Client::new();
        let report = mix_core::probe::probe_provider(entry, &client).await;
        let protocols: Vec<&str> = report.protocols.iter().map(|p| p.key()).collect();
        println!("provider: {provider}");
        println!("protocols: {}", protocols.join(", "));
        for model in &report.models {
            match &model.protocols {
                Some(set) => {
                    let keys: Vec<&str> = set.iter().map(|p| p.key()).collect();
                    println!("  {} [{}]", model.id, keys.join(", "));
                }
                None => println!("  {}", model.id),
            }
        }
        match &report.usage {
            Some(usage) => println!("usage: {}", usage.summary()),
            None => println!("usage: (provider has no usage endpoint)"),
        }
        if let Some(error) = &report.models_error {
            println!("models error: {error}");
        }
        if let Ok(text) = serde_json::to_string(&report) {
            let _ = mix_core::logstore::save_probe_entry(&connection, &provider, &text);
        }
    });
    Ok(())
}

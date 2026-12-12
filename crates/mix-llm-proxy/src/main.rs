//! mix-llm-proxy: one gateway process, TUI by default, `serve` for headless.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "mix-llm-proxy", version, about = "Unified LLM gateway with provider failover")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the terminal UI (default).
    Tui {
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Run the gateway without the UI.
    Serve {
        #[arg(long)]
        config: Option<PathBuf>,
        /// Override the configured listen address.
        #[arg(long)]
        port: Option<u16>,
    },
    /// Print the config path this build uses.
    ConfigPath,
    /// Probe one provider and print what it serves.
    Probe {
        provider: String,
        #[arg(long)]
        config: Option<PathBuf>,
    },
}

fn config_path(explicit: Option<PathBuf>) -> PathBuf {
    explicit.unwrap_or_else(mix_core::config::Config::default_path)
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
    match cli.command.unwrap_or(Command::Tui { config: None }) {
        Command::Tui { config } => mix_tui::run(config_path(config)),
        Command::Serve { config, port } => serve(config_path(config), port),
        Command::ConfigPath => {
            println!("{}", mix_core::config::Config::default_path().display());
            Ok(())
        }
        Command::Probe { provider, config } => probe(config_path(config), provider),
    }
}

fn load_or_seed(path: &std::path::Path) -> anyhow::Result<mix_core::config::Config> {
    if path.exists() {
        return Ok(mix_core::config::Config::load(path)?);
    }
    anyhow::bail!(
        "config {} does not exist; create it first (mix-llm-proxy config-path)",
        path.display()
    )
}

fn serve(path: PathBuf, port_override: Option<u16>) -> anyhow::Result<()> {
    let config = load_or_seed(&path)?;
    let mut listen = config.server.listen.clone();
    if let Some(port) = port_override {
        let host = listen.rsplit_once(':').map(|(h, _)| h).unwrap_or("127.0.0.1");
        listen = format!("{host}:{port}");
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let logs = mix_core::logstore::LogStore::open(&mix_core::config::Config::home().join("logs.db"))?;
        if config.server.log_retention_days > 0 {
            let cutoff = mix_server::forward::now_ms()
                - (config.server.log_retention_days as i64) * 24 * 3600 * 1000;
            let _ = logs.prune(cutoff);
        }
        let scripts = mix_core::script::Scripts::compile(&config)
            .map_err(|errors| anyhow::anyhow!("script errors: {errors:?}"))?;
        let shared: mix_core::config::SharedConfig =
            std::sync::Arc::new(arc_swap::ArcSwap::from_pointee(config));
        let state = mix_server::AppState::new(shared, logs);
        state.scripts.store(std::sync::Arc::new(scripts));
        let handle = mix_server::start(state, &listen).await?;
        tracing::info!("listening on http://{}", handle.addr);
        println!("listening on http://{}", handle.addr);
        tokio::signal::ctrl_c().await?;
        let _ = handle.shutdown.send(());
        let _ = handle.join.await;
        Ok::<_, anyhow::Error>(())
    })
}

fn probe(path: PathBuf, provider: String) -> anyhow::Result<()> {
    let config = load_or_seed(&path)?;
    let Some(entry) = config.providers.get(&provider) else {
        anyhow::bail!("provider `{provider}` is not in {}", path.display());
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
        if let Some(error) = &report.models_error {
            println!("models error: {error}");
        }
    });
    Ok(())
}

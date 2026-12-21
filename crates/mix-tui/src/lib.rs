//! mix_llm_proxy terminal UI: an nsh component tree hosted on a ratatui surface.

use std::sync::Arc;
use std::time::Duration;

use nsh_platform_tui::{App, AppOptions, AppView, Root, RunEvent};
use ratatui_core::terminal::Terminal;
use ratatui_crossterm::CrosstermBackend;

pub mod app;
pub mod components;
pub mod format;
pub mod harness_icons;
pub mod keys;
pub mod kit;
pub mod logos;
pub mod pages;
pub mod state;
pub mod terminal;
pub mod theme;

use state::Gateway;

/// The failure a busy listen address produces, spelled out for the user.
pub fn port_in_use(listen: &str) -> anyhow::Error {
    let port = listen
        .rsplit_once(':')
        .map(|(_, port)| port)
        .unwrap_or(listen);
    anyhow::anyhow!(
        "端口 {port} 已被占用（监听地址 {listen}）。\n\
         可能是另一个 mix-llm-proxy 实例还在运行。查看并结束它：\n\
         \x20 lsof -nP -iTCP:{port} -sTCP:LISTEN      # 找到占用的进程\n\
         \x20 kill <PID>                              # 结束该进程\n\
         也可以在 TUI 的“设置”页换一个端口后保存。\n\
         如果占用者是测试脚本启动的实例，也可以直接：pkill -f 'mix-llm-proxy'"
    )
}

/// Run the UI until the user quits. Everything lives in the database.
pub fn run() -> anyhow::Result<()> {
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home)?;
    let connection = rusqlite::Connection::open(mix_core::config::Config::database_path())?;
    mix_core::config::init_settings(&connection)?;
    let config = mix_core::config::Config::load_db(&connection)?;
    drop(connection);
    let gateway = Gateway::start(config)?;
    let providers: Vec<String> = gateway.config.load().providers.keys().cloned().collect();
    for provider in providers {
        gateway.probe_in_background(provider);
    }
    run_surface(gateway)
}

fn run_surface(gateway: Gateway) -> anyhow::Result<()> {
    let gateway = Arc::new(gateway);
    let quit: app::QuitFlag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // Draw with the terminal's own foreground, background and ANSI accents
    // instead of nsh's ramp fills: the ramp is derived from the colors one
    // front end reports, which can disagree with another viewer's
    // appearance (or with a theme switched while the TUI runs).
    let capabilities = terminal::surface_capabilities(terminal::capabilities());
    let logos = terminal::logos_enabled(&capabilities);
    app::install(gateway.clone(), quit.clone(), logos);
    let (wake_tx, wake_rx) = crossbeam_channel::unbounded::<()>();
    let mut options = AppOptions::default();
    options.wake = Some(Arc::new(move || {
        let _ = wake_tx.send(());
    }));
    options.cache = nsh_engine::CacheOptions::off();
    options.limits = nsh_engine::Limits::standalone();
    options.capabilities = capabilities;
    let mut view = AppView::new(options);
    let tokens = theme::tokens_without_surfaces();
    view.load(App::Rust(Root::of::<app::App>().tokens(tokens)))?;

    let mut session = terminal::Session::enter()?;
    let mut terminal = terminal_for(
        &view,
        CrosstermBackend::new(std::io::BufWriter::new(std::io::stdout())),
    )?;
    let result = nsh_platform_tui::run_app(&mut terminal, &mut view, |timeout| {
        if quit.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(RunEvent::Exit);
        }
        // Wake early on UI events so the gateway's messages render promptly.
        let result = wake_rx.recv_timeout(timeout.min(Duration::from_millis(100)));
        if result.is_ok() {
            return Ok(RunEvent::Redraw);
        }
        match terminal::poll_crossterm()? {
            Some(event) => Ok(terminal::convert(event)),
            None => Ok(RunEvent::Idle),
        }
    });
    session.restore()?;
    gateway.stop();
    result.map_err(|error| anyhow::anyhow!(error.to_string()))
}

/// Wrap `backend` in nsh's measured backend, which emits the kitty graphics
/// commands for image views (and OSC 8 links) ahead of a frame's Cells.
/// Without it, image placeholders render with no transmission behind them.
pub fn terminal_for<B: ratatui_core::backend::Backend>(
    view: &AppView,
    backend: B,
) -> Result<Terminal<nsh_platform_tui::MeasuredBackend<B>>, B::Error> {
    Terminal::new(view.measure_backend(backend))
}

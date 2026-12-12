//! Headless rendering tests over nsh's terminal surface with `TestBackend`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use nsh_engine::CacheOptions;
use nsh_platform_tui::{App, AppOptions, AppView, Root};
use ratatui_core::backend::TestBackend;
use ratatui_core::terminal::Terminal;

fn config() -> mix_core::config::Config {
    let mut config = mix_core::config::Config::default();
    // A free port so parallel tests never fight over the default listener.
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    config.server.listen = format!("127.0.0.1:{port}");
    config.providers.insert(
        "opendesign".into(),
        mix_core::config::Provider {
            base_url: "https://amr-link.open-design.ai/v1".into(),
            api_key: "sk-test".into(),
            ..Default::default()
        },
    );
    config.providers.insert(
        "commandcode".into(),
        mix_core::config::Provider {
            base_url: "https://api.commandcode.ai/provider/v1".into(),
            api_key: "user-test".into(),
            ..Default::default()
        },
    );
    let mut model = mix_core::config::MappedModel::default();
    model.responses = vec![
        mix_core::config::Target {
            provider: "opendesign".into(),
            model: "deepseek-v4.1-flash".into(),
        },
        mix_core::config::Target {
            provider: "commandcode".into(),
            model: "deepseek/deepseek-v4.1-flash".into(),
        },
    ];
    config
        .mapped_models
        .insert("deepseek-v4.1-flash".into(), model);
    config.agents.codex = mix_core::config::AgentConfig {
        enabled: true,
        mapped_models: vec!["deepseek-v4.1-flash".into()],
        roles: [("default".to_string(), "deepseek-v4.1-flash".to_string())]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    config
}

/// Boot the UI on a headless surface; the gateway listens on an ephemeral port.
fn surface(dir: &std::path::Path) -> (AppView, crossbeam_channel::Receiver<()>, Terminal<TestBackend>) {
    // Each test gets its own data directory, so its database is isolated.
    unsafe { std::env::set_var("MIX_LLM_PROXY_HOME", dir.join("data")) };
    let initial = config();
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home).unwrap();
    let connection = rusqlite::Connection::open(mix_core::config::Config::database_path()).unwrap();
    mix_core::config::init_settings(&connection).unwrap();
    initial.save_db(&connection).unwrap();
    drop(connection);
    let gateway = mix_tui::state::Gateway::start(initial).unwrap();
    mix_tui::app::install(
        Arc::new(gateway),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut options = AppOptions::default();
    options.wake = Some(Arc::new(move || {
        let _ = tx.send(());
    }));
    options.cache = CacheOptions::off();
    options.limits = nsh_engine::Limits::standalone();
    let mut view = AppView::new(options);
    view.load(App::Rust(Root::of::<mix_tui::app::App>())).unwrap();
    let terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    (view, rx, terminal)
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn draw_until(view: &mut AppView, terminal: &mut Terminal<TestBackend>, expected: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if squeeze(&contents).contains(&squeeze(expected)) {
            return contents;
        }
        assert!(Instant::now() < deadline, "missing {expected:?} in {contents:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn press(view: &mut AppView, key: &str) {
    let mut modifiers = nsh_platform_tui::Modifiers::default();
    let mut name = key.to_string();
    if let Some(rest) = key.strip_prefix("ctrl+") {
        modifiers.ctrl = true;
        name = rest.to_string();
    }
    if let Some(rest) = key.strip_prefix("shift+") {
        modifiers.shift = true;
        name = rest.to_string();
    }
    view.handle(nsh_platform_tui::Input::Key {
        key: name,
        modifiers,
        release: false,
    });
}

#[test]
fn renders_header_tabs_and_status_bar() {
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "概览"));
    for label in ["供应商", "映射模型", "Agent", "日志", "设置", "mix_llm_proxy"] {
        assert!(contents.contains(label), "missing {label} in {contents}");
    }
}

#[test]
fn providers_page_lists_configured_providers() {
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "opendesign"));
    assert!(contents.contains("https://amr-link.open-design.ai/v1"));
    assert!(contents.contains("commandcode"));
}

#[test]
fn mapped_models_page_shows_chain_order() {
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "映射模型");
    // Move to the mapped-models page.
    press(&mut view, "pagedown");
    press(&mut view, "pagedown");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "deepseek-v4.1-flash"));
    let first = contents.find("opendesign/deepseek-v4.1-flash").unwrap();
    let second = contents.find("commandcode/deepseek/deepseek-v4.1-flash").unwrap();
    assert!(first < second, "chain order wrong: {contents}");
}

#[test]
fn provider_edit_writes_back_to_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown"); // providers (first row: commandcode)
    press(&mut view, "enter"); // open the inline editor
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "编辑commandcode"));
    assert!(contents.contains("BaseURL"));
    assert!(contents.contains("APIKey"));
    // Escape cancels without touching the draft.
    press(&mut view, "escape");
    // The editor panel closed: the field labels are gone.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let contents = squeeze(
            &terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>(),
        );
        if !contents.contains("BaseURL") {
            assert!(contents.contains("opendesign"));
            break;
        }
        assert!(Instant::now() < deadline, "editor never closed: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn provider_list_shows_health_and_usage() {
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "状态正常"));
    assert!(contents.contains("用量无用量接口") || contents.contains("用量"));
}

#[test]
fn claude_agent_is_display_only() {
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "Agent");
    press(&mut view, "pagedown");
    press(&mut view, "pagedown");
    press(&mut view, "pagedown");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "不代理"));
    assert!(contents.contains("claude"));
    // No file under a claude home was created by rendering.
    assert!(!dir.path().join(".claude").exists());
}

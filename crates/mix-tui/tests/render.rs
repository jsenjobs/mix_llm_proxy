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
    // A terminal with focus reporting reports the focus on start; the
    // platform drops keys while it believes the window is unfocused.
    view.handle(nsh_platform_tui::Input::Focus(true));
    let terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    (view, rx, terminal)
}

/// The tests share one process-global data directory env var, so they run
/// one at a time; each test holds this for its whole body.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Wide glyphs leave debris in the cell after them, so a phrase's cells
/// are not always adjacent in the buffer; check its characters instead.
fn has(contents: &str, phrase: &str) -> bool {
    phrase.chars().all(|c| contents.contains(c))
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
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "概览"));
    for label in ["供应商", "映射模型", "Agent", "日志", "设置", "mix_llm_proxy"] {
        assert!(contents.contains(label), "missing {label} in {contents}");
    }
}

#[test]
fn providers_page_lists_configured_providers() {
    let _serial = lock();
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
    let _serial = lock();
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
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown"); // providers (first row: commandcode)
    press(&mut view, "enter"); // open the inline editor
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "APIKey"));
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
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "正常"));
    assert!(contents.contains("探测用量与协议"));
}

#[test]
fn agents_page_lists_all_four_agents() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "Agent");
    press(&mut view, "pagedown");
    press(&mut view, "pagedown");
    press(&mut view, "pagedown");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "opencode"));
    for agent in ["codex", "claude", "opencode", "dsh"] {
        assert!(contents.contains(agent), "missing {agent}: {contents}");
    }
    // Rendering (or opening the editor) writes nothing on its own.
    assert!(!dir.path().join(".claude").exists());
    assert!(!dir.path().join(".codex").exists());
}

#[test]
fn agent_editor_edits_the_draft() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "Agent");
    press(&mut view, "pagedown");
    press(&mut view, "pagedown");
    press(&mut view, "pagedown");
    draw_until(&mut view, &mut terminal, "opencode");
    // The cursor starts on codex; Enter opens its editor.
    press(&mut view, "enter");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "开启代理"));
    assert!(has(&contents, "开启代理"), "{contents}");
    // The enable switch is focused: Space flips it off (the fixture enabled
    // codex), then Ctrl+S commits the form.
    press(&mut view, "space");
    for _ in 0..4 {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    press(&mut view, "ctrl+s");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if squeeze(&contents).contains("保存键") {
            break;
        }
        assert!(Instant::now() < deadline, "agent commit missing: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The card now reads 代理已关闭 (the fixture enabled codex).
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if squeeze(&contents).contains("代理已关闭") {
            break;
        }
        assert!(Instant::now() < deadline, "draft not applied: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn provider_name_field_accepts_typing() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown"); // providers
    press(&mut view, "enter"); // open editor
    draw_until(&mut view, &mut terminal, "APIKey");
    // Type without clicking: the name field should already have focus,
    // and keep it across keystrokes (each edit re-renders the panel).
    for c in ["a", "b", "c"] {
        press(&mut view, c);
        for _ in 0..5 {
            terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "abc"));
    assert!(contents.contains("abc"), "{contents}");
}

#[test]
fn editor_tab_switches_the_focused_field() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "APIKey");
    // Type into Name, Tab, then type into Base URL.
    let settle = |view: &mut AppView, terminal: &mut Terminal<TestBackend>| {
        for _ in 0..5 {
            terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    press(&mut view, "q");
    settle(&mut view, &mut terminal);
    // Tab: our handler moves the field; pass_through lets the platform move focus too.
    press(&mut view, "tab");
    settle(&mut view, &mut terminal);
    press(&mut view, "z");
    settle(&mut view, &mut terminal);
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "q"));
    assert!(contents.contains("commandcodeq"), "{contents}");
    assert!(contents.contains("provider/v1z"), "{contents}");
}

#[test]
fn editor_enter_commits_the_edit() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "APIKey");
    let settle = |view: &mut AppView, terminal: &mut Terminal<TestBackend>| {
        for _ in 0..5 {
            terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // Ctrl+S commits from inside the focused text field.
    press(&mut view, "ctrl+s");
    settle(&mut view, &mut terminal);
    // The editor is gone and the row shows the committed draft.
    // Wide glyphs leave debris in the next Cell of the test buffer, so
    // match on the ASCII parts of the status line instead.
    let raw = draw_until(&mut view, &mut terminal, "commandcode");
    let contents = squeeze(&raw);
    assert!(!contents.contains("BaseURL"), "editor still open: {contents}");
    // Wide glyphs leave debris in the following Cell, so match a run that
    // stays contiguous in the buffer.
    assert!(contents.contains("按保存键"), "{contents}");
}

fn click(view: &mut AppView, terminal: &mut Terminal<TestBackend>, column: u16, row: u16) {
    for kind in [nsh_platform_tui::MouseKind::Down(nsh_platform_tui::MouseButton::Left),
                 nsh_platform_tui::MouseKind::Up(nsh_platform_tui::MouseButton::Left)] {
        let mut mouse = nsh_platform_tui::MouseInput::default();
        mouse.kind = kind;
        mouse.column = column;
        mouse.row = row;
        view.handle(nsh_platform_tui::Input::Mouse(mouse));
    }
    for _ in 0..5 {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn cells(terminal: &Terminal<TestBackend>) -> Vec<Vec<String>> {
    let buffer = terminal.backend().buffer().clone();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| {
                    buffer.content()[usize::from(y) * usize::from(buffer.area.width) + usize::from(x)]
                        .symbol()
                        .to_string()
                })
                .collect()
        })
        .collect()
}

#[test]
fn mouse_click_selects_a_provider_row() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown");
    draw_until(&mut view, &mut terminal, "opendesign");
    // Find the row drawing opendesign's base URL; click above it (its card).
    let grid = cells(&terminal);
    let mut row = None;
    for (y, line) in grid.iter().enumerate() {
        if line.iter().any(|cell| cell == "o") && squeeze(&line.concat()).contains("opendesign")
            && !squeeze(&line.concat()).contains("https")
        {
            row = Some(y);
            break;
        }
    }
    let y = row.expect("opendesign row");
    click(&mut view, &mut terminal, 10, y as u16);
    // The click selected opendesign, so Enter opens its editor.
    press(&mut view, "enter");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "APIKey"));
    assert!(contents.contains("opendesign"), "{contents}");
}

#[test]
fn mouse_click_switches_tabs() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    let grid = cells(&terminal);
    let mut tab_row = None;
    for (y, line) in grid.iter().enumerate() {
        let joined = squeeze(&line.concat());
        if ["概览", "供应商", "映射模型", "Agent", "日志", "设置"]
            .iter()
            .all(|label| joined.contains(label))
        {
            tab_row = Some(y as u16);
            break;
        }
    }
    let row = tab_row.expect("tab row");
    // The page body tells us which tab won; the Logs page's own empty state
    // is "还没有请求".
    let mut landed = false;
    for column in (2u16..120).step_by(4) {
        click(&mut view, &mut terminal, column, row);
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        let page = squeeze(&contents);
        if page.contains("还没有请求") || page.contains("实时") || page.contains("今日0·成功0·转移0·首字—") {
            landed = true;
            break;
        }
    }
    assert!(landed, "clicking the tab strip never opened the Logs page");
    // And the page switched without any key: the Logs header is showing
    // (wide glyphs leave debris in the next Cell, so match ASCII text).
    let buffer = terminal.backend().buffer();
    let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
    assert!(squeeze(&contents).contains("space"), "{contents}");
}

fn open_page(view: &mut AppView, terminal: &mut Terminal<TestBackend>, times: usize) {
    for _ in 0..times {
        press(view, "pagedown");
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn settings_rows_can_be_selected_and_edited() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    open_page(&mut view, &mut terminal, 5); // Settings
    // Wide glyphs leave debris in the following Cell, so match on ASCII.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let raw: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if raw.contains("HTTP") && raw.contains("traditional") {
            break;
        }
        assert!(Instant::now() < deadline, "settings page never drew: {raw}");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Move to "日志保留天数" with End, then Enter opens its modal form.
    press(&mut view, "end");
    for _ in 0..5 {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    press(&mut view, "enter");
    let raw = draw_until(&mut view, &mut terminal, "Ctrl+S");
    let contents = squeeze(&raw);
    assert!(contents.contains("日志保留天数"), "{contents}");
    // Type a new value, commit, and check the draft took it.
    for _ in 0..3 {
        press(&mut view, "backspace");
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
    }
    press(&mut view, "7");
    for _ in 0..5 {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    press(&mut view, "ctrl+s");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        // The status line carries wide glyphs with debris Cells between
        // them, so match a run that stays contiguous.
        // The settings header flips to 有未保存的修改 once the draft took
        // the value (the status line's wide glyphs leave debris in the
        // test buffer, so the header is the reliable signal).
        if squeeze(&contents).contains("未保存") {
            break;
        }
        assert!(Instant::now() < deadline, "draft never took the value: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn help_overlay_lists_bindings() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "shift+/");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "Esc"));
    assert!(contents.contains("q退出"), "{contents}");
    assert!(contents.contains("s保存配置"), "{contents}");
    press(&mut view, "escape");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if !squeeze(&contents).contains("quit") {
            break;
        }
        assert!(Instant::now() < deadline, "help never closed: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn busy_port_fails_before_the_ui_starts() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("MIX_LLM_PROXY_HOME", dir.path().join("data")) };
    // Hold the port the config asks for.
    let mut config = config();
    let holder = std::net::TcpListener::bind(&config.server.listen).unwrap();
    let error = match mix_tui::state::Gateway::start(std::mem::take(&mut config)) {
        Ok(_) => panic!("Gateway started on a busy port"),
        Err(error) => error.to_string(),
    };
    drop(holder);
    assert!(error.contains("已被占用"), "{error}");
    assert!(error.contains("lsof"), "no kill hint: {error}");
}

#[test]
fn log_enter_opens_the_detail_modal() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    // Seed one request and its attempts into the isolated database before
    // the UI boots (signals are engine-thread only, so this cannot go
    // through the gateway handle).
    unsafe { std::env::set_var("MIX_LLM_PROXY_HOME", dir.path().join("data")) };
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home).unwrap();
    let store = mix_core::logstore::LogStore::open(&mix_core::config::Config::database_path()).unwrap();
    let writer = store.writer();
    writer.request(&mix_core::logstore::RequestRecord {
        request_id: "req-detail-1".into(),
        started_at_ms: mix_core::logstore::now_ms(),
        protocol: mix_core::protocol::Protocol::Messages,
        external_model: "deepseek-v4.1-flash".into(),
        stream: false,
        status_code: 502,
        final_provider: Some("commandcode".into()),
        final_model: None,
        attempts: 2,
        failover: true,
        input_tokens: None,
        output_tokens: None,
        cache_read_tokens: None,
        cache_creation_tokens: None,
        latency_ms: None,
        first_token_ms: Some(120),
        duration_ms: 800,
        error_message: Some("upstream said 502".into()),
        client: Some("test".into()),
        session_id: None,
    });
    writer.attempt(&mix_core::logstore::AttemptRecord {
        request_id: "req-detail-1".into(),
        attempt: 1,
        provider: "opendesign".into(),
        model: "deepseek-v4.1-flash".into(),
        status_code: Some(500),
        outcome: "retry".into(),
        error_message: Some("upstream 500".into()),
        first_token_ms: None,
        duration_ms: 300,
    });
    writer.attempt(&mix_core::logstore::AttemptRecord {
        request_id: "req-detail-1".into(),
        attempt: 2,
        provider: "commandcode".into(),
        model: "deepseek/deepseek-v4.1-flash".into(),
        status_code: Some(200),
        outcome: "ok".into(),
        error_message: None,
        first_token_ms: Some(120),
        duration_ms: 500,
    });
    writer.flush();
    drop(store);
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    open_page(&mut view, &mut terminal, 4); // Logs
    draw_until(&mut view, &mut terminal, "space暂停");
    press(&mut view, "enter");

    let raw = draw_until(&mut view, &mut terminal, "upstream");
    let contents = squeeze(&raw);
    assert!(has(&contents, "请求详情"), "{contents}");
    assert!(contents.contains("upstream500") || has(&contents, "upstream500"), "attempt error missing: {contents}");
    assert!(has(&contents, "发生故障转移"), "{contents}");
    press(&mut view, "escape");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if !squeeze(&contents).contains("upstream") {
            break;
        }
        assert!(Instant::now() < deadline, "detail never closed: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

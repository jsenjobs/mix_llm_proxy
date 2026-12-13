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
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "正常"));
    assert!(contents.contains("探测用量与协议"));
}

#[test]
fn agents_page_lists_all_four_agents() {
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
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "Agent");
    press(&mut view, "pagedown");
    press(&mut view, "pagedown");
    press(&mut view, "pagedown");
    draw_until(&mut view, &mut terminal, "opencode");
    // The cursor starts on codex; Enter opens its editor.
    press(&mut view, "enter");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "编辑codex"));
    assert!(contents.contains("开启代理"), "{contents}");
    // The enable field is focused: clear "true" and type "false".
    for _ in 0..4 {
        press(&mut view, "backspace");
        for _ in 0..4 {
            terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    for c in ["f", "a", "l", "s", "e"] {
        press(&mut view, c);
        for _ in 0..4 {
            terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    press(&mut view, "enter");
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
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown"); // providers
    press(&mut view, "enter"); // open editor
    draw_until(&mut view, &mut terminal, "编辑commandcode");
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
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "编辑commandcode");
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
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "pagedown");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "编辑commandcode");
    let settle = |view: &mut AppView, terminal: &mut Terminal<TestBackend>| {
        for _ in 0..5 {
            terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    press(&mut view, "enter");
    settle(&mut view, &mut terminal);
    // The editor is gone and the row shows the committed draft.
    // Wide glyphs leave debris in the next Cell of the test buffer, so
    // match on the ASCII parts of the status line instead.
    let raw = draw_until(&mut view, &mut terminal, "commandcode");
    let contents = squeeze(&raw);
    assert!(!contents.contains("BaseURL"), "editor still open: {contents}");
    assert!(contents.contains("按保存键写入配置"), "{contents}");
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
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "编辑opendesign"));
    assert!(contents.contains("编辑opendesign"), "{contents}");
}

#[test]
fn mouse_click_switches_tabs() {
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
    // Move to "日志保留天数" with End, then Enter opens the input.
    press(&mut view, "end");
    for _ in 0..5 {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    press(&mut view, "enter");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "编辑中"));
    assert!(contents.contains("编辑"), "{contents}");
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
    press(&mut view, "enter");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        // The status line carries wide glyphs with debris Cells between
        // them, so match a run that stays contiguous.
        if squeeze(&contents).contains("保存键") {
            break;
        }
        assert!(Instant::now() < deadline, "commit message missing: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn help_overlay_lists_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "shift+/");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "快捷键"));
    assert!(contents.contains("退出"), "{contents}");
    assert!(contents.contains("保存配置"), "{contents}");
    press(&mut view, "escape");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if !squeeze(&contents).contains("快捷键") {
            break;
        }
        assert!(Instant::now() < deadline, "help never closed: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn busy_port_fails_before_the_ui_starts() {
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

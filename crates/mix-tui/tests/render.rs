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
            protocols: [
                mix_core::protocol::Protocol::Messages,
                mix_core::protocol::Protocol::Responses,
                mix_core::protocol::Protocol::Chat,
                mix_core::protocol::Protocol::Gemini,
            ]
            .into(),
            models: vec![mix_core::config::ProviderModel {
                id: "deepseek-v4.1-flash".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    config.providers.insert(
        "commandcode".into(),
        mix_core::config::Provider {
            base_url: "https://api.commandcode.ai/provider/v1".into(),
            api_key: "user-test".into(),
            protocols: [mix_core::protocol::Protocol::Messages].into(),
            models: vec![mix_core::config::ProviderModel {
                id: "deepseek/deepseek-v4.1-flash".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    let model = mix_core::config::MappedModel {
        targets: vec![
            mix_core::config::Target {
                provider: "opendesign".into(),
                model: "deepseek-v4.1-flash".into(),
                ..mix_core::config::Target::default()
            },
            mix_core::config::Target {
                provider: "commandcode".into(),
                model: "deepseek/deepseek-v4.1-flash".into(),
                ..mix_core::config::Target::default()
            },
        ],
        ..Default::default()
    };
    config
        .mapped_models
        .insert("deepseek-v4.1-flash".into(), model);
    config.agents.set(
        "codex",
        harness_configs(
            "default",
            mix_core::config::HarnessStatus::Takeover,
            "default",
        ),
    );
    for (harness, role) in [
        ("claude", "sonnet"),
        ("opencode", "default"),
        ("gemini", "default"),
        ("claude-desktop", "default"),
        ("openclaw", "default"),
        ("pi", ""),
        ("hermes", "default"),
        ("dsh", "default"),
        ("workbuddy", ""),
        ("codebuddy", ""),
        ("kimi", "default"),
        ("grokbuild", "default"),
        ("omp", ""),
        ("mcode", ""),
        ("qoder", "default"),
        ("copilot", ""),
        ("zcode", "default"),
        ("agy", ""),
    ] {
        config.agents.set(
            harness,
            harness_configs("default", mix_core::config::HarnessStatus::Http, role),
        );
    }
    config
}

fn harness_configs(
    name: &str,
    status: mix_core::config::HarnessStatus,
    role: &str,
) -> mix_core::config::HarnessConfigs {
    mix_core::config::HarnessConfigs {
        configs: vec![mix_core::config::AgentConfig {
            name: name.into(),
            status,
            mapped_models: vec!["deepseek-v4.1-flash".into()],
            roles: if role.is_empty() {
                Default::default()
            } else {
                [(role.to_string(), "deepseek-v4.1-flash".to_string())]
                    .into_iter()
                    .collect()
            },
            ..Default::default()
        }],
    }
}

/// Boot the UI on a headless surface; the gateway listens on an ephemeral port.
fn surface(
    dir: &std::path::Path,
) -> (
    AppView,
    crossbeam_channel::Receiver<()>,
    Terminal<TestBackend>,
) {
    surface_with_config(dir, config())
}

fn surface_with_config(
    dir: &std::path::Path,
    initial: mix_core::config::Config,
) -> (
    AppView,
    crossbeam_channel::Receiver<()>,
    Terminal<TestBackend>,
) {
    surface_custom(dir, initial, |_| {}, None)
}

fn surface_custom(
    dir: &std::path::Path,
    initial: mix_core::config::Config,
    configure: impl FnOnce(&mut AppOptions),
    tokens: Option<nsh_core::element::Tokens>,
) -> (
    AppView,
    crossbeam_channel::Receiver<()>,
    Terminal<TestBackend>,
) {
    let (view, rx) = boot(dir, initial, configure, tokens);
    let terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    (view, rx, terminal)
}

fn boot(
    dir: &std::path::Path,
    initial: mix_core::config::Config,
    configure: impl FnOnce(&mut AppOptions),
    tokens: Option<nsh_core::element::Tokens>,
) -> (AppView, crossbeam_channel::Receiver<()>) {
    // Each test gets its own data directory, so its database is isolated.
    unsafe { std::env::set_var("MIX_LLM_PROXY_HOME", dir.join("data")) };
    // Takeover paths must never point at the developer's real harness configs.
    unsafe { std::env::set_var("HOME", dir) };
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home).unwrap();
    let connection = rusqlite::Connection::open(mix_core::config::Config::database_path()).unwrap();
    mix_core::config::init_settings(&connection).unwrap();
    initial.save_db(&connection).unwrap();
    drop(connection);
    let gateway = mix_tui::state::Gateway::start(initial).unwrap();
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut options = AppOptions::default();
    options.wake = Some(Arc::new(move || {
        let _ = tx.send(());
    }));
    options.cache = CacheOptions::off();
    options.limits = nsh_engine::Limits::standalone();
    configure(&mut options);
    mix_tui::app::install(
        Arc::new(gateway),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
        mix_tui::terminal::logos_enabled(&options.capabilities),
    );
    let mut view = AppView::new(options);
    let root = match tokens {
        Some(tokens) => Root::of::<mix_tui::app::App>().tokens(tokens),
        None => Root::of::<mix_tui::app::App>(),
    };
    view.load(App::Rust(root)).unwrap();
    // A terminal with focus reporting reports the focus on start; the
    // platform drops keys while it believes the window is unfocused.
    view.handle(nsh_platform_tui::Input::Focus(true));
    (view, rx)
}

fn kitty_options(options: &mut AppOptions) {
    options.capabilities.graphics = nsh_platform_tui::Graphics::KittyPlaceholders;
    options.capabilities.colors = nsh_platform_tui::ColorDepth::TrueColor;
    options.capabilities.cell_pixels = Some(nsh_core::Size::new(
        nsh_core::geometry::DevicePixels(8),
        nsh_core::geometry::DevicePixels(16),
    ));
}

fn kitty_surface(
    dir: &std::path::Path,
) -> (
    AppView,
    crossbeam_channel::Receiver<()>,
    Terminal<nsh_platform_tui::MeasuredBackend<TestBackend>>,
) {
    let (view, rx) = boot(dir, config(), kitty_options, None);
    let terminal = mix_tui::terminal_for(&view, TestBackend::new(120, 40)).unwrap();
    (view, rx, terminal)
}

fn measured_rows(
    terminal: &Terminal<nsh_platform_tui::MeasuredBackend<TestBackend>>,
) -> Vec<String> {
    let buffer = terminal.backend().inner().buffer();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect()
}

fn draw_measured_until(
    view: &mut AppView,
    terminal: &mut Terminal<nsh_platform_tui::MeasuredBackend<TestBackend>>,
    rx: &crossbeam_channel::Receiver<()>,
    done: impl Fn(&[String]) -> bool,
) -> Vec<String> {
    // Unlike the TestBackend helper, do not clear each frame: MeasuredBackend
    // keeps the kitty transmission sequence on the first Cell's symbol, and
    // clearing would drop it.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let rows = measured_rows(terminal);
        if done(&rows) {
            return rows;
        }
        assert!(rx.recv_deadline(deadline).is_ok(), "timed out: {rows:#?}");
    }
}

/// The tests share one process-global data directory env var, so they run
/// one at a time; each test holds this for its whole body.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Wide glyphs leave debris in the cell after them, so a phrase's cells
/// are not always adjacent in the buffer; check its characters instead.
fn has(contents: &str, phrase: &str) -> bool {
    phrase.chars().all(|c| contents.contains(c))
}

/// The visible text of each terminal row, used to assert vertical layout.
fn rows(terminal: &Terminal<TestBackend>) -> Vec<String> {
    let buffer = terminal.backend().buffer();
    (0..usize::from(buffer.area.height))
        .map(|y| {
            (0..usize::from(buffer.area.width))
                .map(|x| buffer.content()[y * usize::from(buffer.area.width) + x].symbol())
                .collect()
        })
        .collect()
}

/// The first row whose characters include `phrase`; loose, so it is only
/// safe for a phrase that is unique on screen.
fn row_with(rows: &[String], phrase: &str) -> usize {
    rows.iter()
        .position(|row| has(row, phrase))
        .unwrap_or_else(|| panic!("missing {phrase:?} in {rows:?}"))
}

/// The first row whose squeezed text contains `phrase` contiguously; for
/// ASCII tokens that must not match scattered characters on another row.
fn row_with_exact(rows: &[String], phrase: &str) -> usize {
    rows.iter()
        .position(|row| squeeze(row).contains(phrase))
        .unwrap_or_else(|| panic!("missing exact {phrase:?} in {rows:?}"))
}

/// Floating dialogs leave the page visible on the same rows. A phrase inside
/// the card is a subsequence of the row once whitespace and frame glyphs are
/// removed, not necessarily one contiguous run.
fn squashed_contains(contents: &str, expected: &str) -> bool {
    let mut haystack = contents
        .chars()
        .filter(|c| !c.is_whitespace() && !('\u{2500}'..='\u{259f}').contains(c));
    expected
        .chars()
        .filter(|c| !c.is_whitespace())
        .all(|wanted| haystack.any(|candidate| candidate == wanted))
}

fn draw_until(view: &mut AppView, terminal: &mut Terminal<TestBackend>, expected: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if squashed_contains(&contents, expected) {
            return contents;
        }
        assert!(
            Instant::now() < deadline,
            "missing {expected:?} in {contents:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Wait for an exact squeezed substring (unlike `draw_until`'s loose
/// subsequence check, short ASCII sequences like `0/3项` can match scattered
/// glyphs elsewhere on the screen).
fn wait_until(view: &mut AppView, terminal: &mut Terminal<TestBackend>, expected: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        let squeezed = squeeze(&contents);
        if squeezed.contains(expected) {
            return squeezed;
        }
        assert!(
            Instant::now() < deadline,
            "missing exact {expected:?} in {squeezed:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Wait until an exact squeezed substring disappears from the screen.
fn wait_gone(view: &mut AppView, terminal: &mut Terminal<TestBackend>, gone: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        let squeezed = squeeze(&contents);
        if !squeezed.contains(gone) {
            return squeezed;
        }
        assert!(
            Instant::now() < deadline,
            "still showing {gone:?} in {squeezed:?}"
        );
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
    if let Some(rest) = name.strip_prefix("shift+") {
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
    for label in [
        "供应商",
        "映射模型",
        "Harness",
        "日志",
        "设置",
        "mix_llm_proxy",
    ] {
        assert!(contents.contains(label), "missing {label} in {contents}");
    }
}

#[test]
fn overview_keeps_harness_icon_and_name_on_one_line() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    let grid = cells(&terminal);
    for (icon, name) in [
        ("⬡", "codex"),
        ("✳", "claude"),
        ("▣", "opencode"),
        ("✦", "gemini"),
    ] {
        let row = grid
            .iter()
            .find(|line| squeeze(&line.concat()).contains(name))
            .unwrap_or_else(|| panic!("{name} overview row"));
        let row = row.concat();
        assert!(row.contains(icon), "{name} icon wrapped away: {row}");
        assert!(row.contains(name), "{name} name wrapped: {row}");
    }
}

#[test]
fn kitty_overview_renders_logo_placeholders_without_wrapping() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, rx, mut terminal) = kitty_surface(dir.path());
    let rows = draw_measured_until(&mut view, &mut terminal, &rx, |rows| {
        rows.iter()
            .any(|r| r.contains("claude-desktop") && r.contains('\u{10EEEE}'))
            && rows
                .iter()
                .any(|r| r.contains("codex") && r.contains('\u{10EEEE}'))
    });
    assert!(
        rows.concat().contains("\x1b_Ga=T,U=1,f=100"),
        "no kitty transmission"
    );
    for key in ["codex", "claude-desktop"] {
        let row = rows
            .iter()
            .find(|r| r.contains(key))
            .unwrap_or_else(|| panic!("missing {key}: {rows:#?}"));
        assert!(
            row.contains('\u{10EEEE}'),
            "{key} row has no placeholder: {row:?}"
        );
        assert!(
            !row.contains('⬡') && !row.contains('▣'),
            "{key} still text icon: {row:?}"
        );
    }
}

#[test]
fn kitty_harness_detail_and_editor_render_logo_placeholders() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, rx, mut terminal) = kitty_surface(dir.path());
    draw_measured_until(&mut view, &mut terminal, &rx, |rows| {
        rows.concat().contains("Harness") && rows.iter().any(|r| r.contains('\u{10EEEE}'))
    });
    press(&mut view, "down");
    press(&mut view, "down");
    press(&mut view, "down");
    press(&mut view, "right");
    let rows = draw_measured_until(&mut view, &mut terminal, &rx, |rows| {
        let joined = rows.concat();
        joined.contains("codex/default")
            && joined.contains("Harness · codex")
            && rows
                .iter()
                .any(|r| squeeze(r).contains("Harness·codex") && r.contains('\u{10EEEE}'))
    });
    let title = rows
        .iter()
        .find(|r| squeeze(r.as_str()).contains("Harness·codex"))
        .unwrap_or_else(|| panic!("missing detail title: {rows:#?}"));
    assert!(
        title.contains('\u{10EEEE}'),
        "detail title has no logo: {title:?}"
    );
    press(&mut view, "right");
    press(&mut view, "enter");
    let rows = draw_measured_until(&mut view, &mut terminal, &rx, |rows| {
        rows.iter().any(|r| {
            let squeezed = squeeze(r);
            squeezed.contains("Harness·default") && r.contains('\u{10EEEE}')
        })
    });
    let heading = rows
        .iter()
        .find(|r| squeeze(r.as_str()).contains("Harness·default"))
        .unwrap();
    assert!(
        squeeze(heading.as_str()).contains('编') && squeeze(heading.as_str()).contains('辑'),
        "editor heading not rendered: {heading:?}"
    );
    assert!(
        heading.contains('\u{10EEEE}'),
        "editor title has no logo: {heading:?}"
    );
}

#[test]
fn kitty_logo_pngs_keep_square_pixels_for_reported_cell_metrics() {
    let _serial = lock();
    for (reported, expected) in [((128, 128), (256, 256)), ((14, 32), (28, 28))] {
        let dir = tempfile::tempdir().unwrap();
        let (mut view, rx) = boot(
            dir.path(),
            config(),
            |options| kitty_options_with_reported_cells(options, reported.0, reported.1),
            None,
        );
        let mut terminal = mix_tui::terminal_for(&view, TestBackend::new(120, 40)).unwrap();
        let rows = draw_measured_until(&mut view, &mut terminal, &rx, |rows| {
            rows.iter()
                .any(|r| r.contains("codex") && r.contains('\u{10EEEE}'))
        });
        assert_eq!(
            transmitted_png_dims(&rows),
            expected,
            "reported cell pixels {reported:?}"
        );
    }
}

/// The first kitty transmission in a frame is a PNG; read its pixel size
/// from the IHDR chunk, joining the base64 chunks of a multi-part upload.
fn transmitted_png_dims(rows: &[String]) -> (u32, u32) {
    use base64::Engine as _;
    let all = rows.concat();
    let mut rest = all.as_str();
    let mut payload = String::new();
    let mut seen = false;
    while let Some(start) = rest.find("\x1b_G") {
        let after = &rest[start + 3..];
        let Some(end) = after.find("\x1b\\") else {
            break;
        };
        let command = &after[..end];
        rest = &after[end + 2..];
        let Some((header, body)) = command.split_once(';') else {
            continue;
        };
        if !seen {
            if !header.contains("a=T,U=1") {
                continue;
            }
            seen = true;
        }
        payload.push_str(body);
        if header.split(',').any(|kv| kv == "m=0") {
            break;
        }
    }
    assert!(seen, "no kitty transmission command in frame");
    let png = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .expect("base64 PNG payload");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "payload is not a PNG");
    let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
    (width, height)
}

fn kitty_options_with_reported_cells(options: &mut AppOptions, width: i32, height: i32) {
    options.capabilities.graphics = nsh_platform_tui::Graphics::KittyPlaceholders;
    options.capabilities.colors = nsh_platform_tui::ColorDepth::TrueColor;
    options.capabilities.cell_pixels = Some(nsh_core::Size::new(
        nsh_core::geometry::DevicePixels(width),
        nsh_core::geometry::DevicePixels(height),
    ));
    options.capabilities = mix_tui::terminal::surface_capabilities(options.capabilities.clone());
}

/// Draw until `done` holds, failing if any frame paints a half-block
/// preview into the logo cells while the kitty image is still encoding.
fn draw_measured_without_half_blocks(
    view: &mut AppView,
    terminal: &mut Terminal<nsh_platform_tui::MeasuredBackend<TestBackend>>,
    rx: &crossbeam_channel::Receiver<()>,
    label: &str,
    done: impl Fn(&[String]) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let rows = measured_rows(terminal);
        if done(&rows) {
            return;
        }
        for row in &rows {
            assert!(
                !row.contains('▀') && !row.contains('▄'),
                "{label}: half-block logo preview drawn: {row:?}"
            );
        }
        assert!(
            rx.recv_deadline(deadline).is_ok(),
            "{label}: timed out: {rows:#?}"
        );
    }
}

#[test]
fn kitty_logo_cells_never_show_half_block_previews() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, rx, mut terminal) = kitty_surface(dir.path());
    draw_measured_without_half_blocks(&mut view, &mut terminal, &rx, "initial", |rows| {
        rows.iter()
            .any(|r| r.contains("claude-desktop") && r.contains('\u{10EEEE}'))
    });
    press(&mut view, "4");
    draw_measured_without_half_blocks(&mut view, &mut terminal, &rx, "re-entry", |rows| {
        rows.iter()
            .any(|r| r.contains("codex/default") && r.contains('\u{10EEEE}'))
    });
}

#[test]
fn kitty_capability_without_truecolor_falls_back_to_text_icons() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface_custom(
        dir.path(),
        config(),
        |o| {
            kitty_options(o);
            o.capabilities.colors = nsh_platform_tui::ColorDepth::Ansi256;
        },
        None,
    );
    draw_until(&mut view, &mut terminal, "codex");
    let all: String = cells(&terminal).iter().flatten().cloned().collect();
    assert!(all.contains('⬡'), "fallback glyph missing");
    assert!(
        !all.contains('\u{10EEEE}'),
        "placeholder drawn without TrueColor"
    );
}

#[test]
fn overview_shows_24h_token_duration_and_qps_stats() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("MIX_LLM_PROXY_HOME", dir.path().join("data")) };
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home).unwrap();
    let store =
        mix_core::logstore::LogStore::open(&mix_core::config::Config::database_path()).unwrap();
    let writer = store.writer();
    writer.request(&mix_core::logstore::RequestRecord {
        request_id: "overview-stats-1".into(),
        started_at_ms: mix_core::logstore::now_ms(),
        protocol: mix_core::protocol::Protocol::Chat,
        external_model: "stats-model".into(),
        stream: true,
        status_code: 200,
        attempts: 1,
        input_tokens: Some(1_500_000),
        output_tokens: Some(500_000),
        first_token_ms: Some(200),
        duration_ms: 600,
        ..mix_core::logstore::RequestRecord::default()
    });
    writer.flush();
    drop(store);
    let (mut view, _rx, mut terminal) = surface(dir.path());
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "2.0M"));
    assert!(contents.contains("Token用量"), "{contents}");
    assert!(contents.contains("24h"), "{contents}");
    assert!(contents.contains("7天"), "{contents}");
    assert!(contents.contains("30天"), "{contents}");
    assert!(contents.contains("2.0M"), "{contents}");
    assert!(contents.contains("600ms"), "{contents}");
    assert!(contents.contains("QPS"), "{contents}");
    assert!(contents.contains("0.02"), "{contents}");
    assert!(contents.contains("已运行"), "{contents}");
}

#[test]
fn overview_shows_24_hour_stacked_token_chart() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("MIX_LLM_PROXY_HOME", dir.path().join("data")) };
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home).unwrap();
    let store =
        mix_core::logstore::LogStore::open(&mix_core::config::Config::database_path()).unwrap();
    let writer = store.writer();
    let now = mix_core::logstore::now_ms();
    let hour = mix_core::logstore::HOUR_MS;
    let current_hour = now.div_euclid(hour) * hour;
    let record = |id: &str,
                  started_at_ms: i64,
                  protocol: mix_core::protocol::Protocol,
                  input: i64,
                  output: i64,
                  cache_read: i64,
                  cache_creation: i64| {
        mix_core::logstore::RequestRecord {
            request_id: id.into(),
            started_at_ms,
            protocol,
            external_model: "chart-model".into(),
            status_code: 200,
            attempts: 1,
            input_tokens: Some(input),
            output_tokens: Some(output),
            cache_read_tokens: Some(cache_read),
            cache_creation_tokens: Some(cache_creation),
            duration_ms: 100,
            ..mix_core::logstore::RequestRecord::default()
        }
    };
    writer.request(&record(
        "chart-1",
        now,
        mix_core::protocol::Protocol::Chat,
        8_000,
        3_000,
        1_000,
        0,
    ));
    writer.request(&record(
        "chart-2",
        current_hour - hour + 1,
        mix_core::protocol::Protocol::Messages,
        4_000,
        6_000,
        2_000,
        1_000,
    ));
    writer.request(&record(
        "chart-3",
        current_hour - 3 * hour + 1,
        mix_core::protocol::Protocol::Chat,
        2_000,
        1_000,
        0,
        0,
    ));
    writer.request(&record(
        "chart-old",
        current_hour - 400 * hour + 1,
        mix_core::protocol::Protocol::Chat,
        90_000,
        90_000,
        0,
        0,
    ));
    writer.flush();
    drop(store);

    let (mut view, _rx, mut terminal) = surface(dir.path());
    let contents = wait_until(&mut view, &mut terminal, "■9k");
    assert!(contents.contains("已完结"), "{contents}");
    assert!(contents.contains("当前小时实时"), "{contents}");
    assert!(contents.contains("输入"), "{contents}");
    assert!(contents.contains("缓存"), "{contents}");
    assert!(contents.contains("输出"), "{contents}");
    // Visible completed clock hours exclude the current hour: input includes
    // cache (9k), cache 3k, output 7k. The >visible-history record is excluded.
    assert!(contents.contains("■9k"), "{contents}");
    assert!(contents.contains("■3k"), "{contents}");
    assert!(contents.contains("■7k"), "{contents}");
    assert!(contents.contains('⣿'), "{contents}");
    let live = wait_until(&mut view, &mut terminal, "输入8.0k·其中缓存1.0k");
    assert!(live.contains("输出3.0k"), "{live}");

    // Hover the rightmost completed hour column and read its detail in the
    // chart footer: 7k input, 3k cache and 6k output.
    let grid = cells(&terminal);
    let title_row = grid
        .iter()
        .position(|line| {
            let text: String = line
                .iter()
                .flat_map(|cell| cell.chars())
                .filter(|c| !c.is_whitespace())
                .collect();
            text.contains("已完结")
        })
        .expect("completed chart title");
    let completed_start = grid[title_row]
        .iter()
        .position(|cell| cell == "已")
        .expect("completed chart title column");
    let mut target = None;
    for (y, line) in grid.iter().enumerate().skip(title_row + 1).take(9) {
        for (x, cell) in line.iter().enumerate().skip(completed_start) {
            if cell == "⣿" {
                target = Some((x as u16, y as u16));
            }
        }
    }
    let (x, y) = target.expect("chart bar dot cell");
    let mut hover = nsh_platform_tui::MouseInput::default();
    hover.kind = nsh_platform_tui::MouseKind::Move;
    hover.column = x;
    hover.row = y;
    view.handle(nsh_platform_tui::Input::Mouse(hover));
    settle(&mut view, &mut terminal);
    wait_until(&mut view, &mut terminal, "输入7k缓存3k输出6k");

    // Clicking pins the hour; leaving the chart keeps its detail visible.
    click(&mut view, &mut terminal, x, y);
    let mut leave = nsh_platform_tui::MouseInput::default();
    leave.kind = nsh_platform_tui::MouseKind::Move;
    leave.column = 4;
    leave.row = 4;
    view.handle(nsh_platform_tui::Input::Mouse(leave));
    let pinned = wait_until(&mut view, &mut terminal, "输入7k缓存3k输出6k");
    assert!(pinned.contains("–"), "{pinned}");
}

#[test]
fn overview_keyboard_selects_hour_and_scrolls_bottom() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("MIX_LLM_PROXY_HOME", dir.path().join("data")) };
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home).unwrap();
    let store =
        mix_core::logstore::LogStore::open(&mix_core::config::Config::database_path()).unwrap();
    let writer = store.writer();
    let now = mix_core::logstore::now_ms();
    let hour = mix_core::logstore::HOUR_MS;
    let current_hour = now.div_euclid(hour) * hour;
    writer.request(&mix_core::logstore::RequestRecord {
        request_id: "kb-hour".into(),
        started_at_ms: current_hour - hour + 1,
        protocol: mix_core::protocol::Protocol::Chat,
        external_model: "kb-model".into(),
        status_code: 200,
        attempts: 1,
        input_tokens: Some(2_000),
        output_tokens: Some(1_000),
        duration_ms: 10,
        ..mix_core::logstore::RequestRecord::default()
    });
    for index in 0..20 {
        writer.request(&mix_core::logstore::RequestRecord {
            request_id: format!("kb-err-{index}"),
            started_at_ms: now - index * 1_000,
            protocol: mix_core::protocol::Protocol::Chat,
            external_model: format!("kb-error-{index}"),
            status_code: 500,
            error_message: Some("upstream failed".into()),
            duration_ms: 10,
            ..mix_core::logstore::RequestRecord::default()
        });
    }
    writer.flush();
    drop(store);

    let (mut view, _rx, mut terminal) = surface(dir.path());
    wait_until(&mut view, &mut terminal, "■2k");
    wait_until(&mut view, &mut terminal, "kb-error-0");
    draw_until(&mut view, &mut terminal, "滚动");
    press(&mut view, "right");
    wait_until(&mut view, &mut terminal, "焦点：页面列表");

    // Up selects the newest completed hour and shows its detail in the footer.
    press(&mut view, "up");
    let selected = wait_until(&mut view, &mut terminal, "输入2k缓存0输出1k");
    assert!(selected.contains("已选"), "{selected}");
    // Enter clears the pinned hour.
    press(&mut view, "enter");
    wait_until(&mut view, &mut terminal, "已取消固定小时");

    // PageDown scrolls the bottom panels from the keyboard.
    press(&mut view, "pagedown");
    let scrolled = wait_until(&mut view, &mut terminal, "kb-error-6");
    assert!(scrolled.contains("PgUp/PgDn"), "{scrolled}");
    assert!(!scrolled.contains("kb-error-0"), "{scrolled}");

    // Escape clears the selection state before leaving the page.
    press(&mut view, "end");
    wait_until(&mut view, &mut terminal, "输入2k缓存0输出1k");
    press(&mut view, "escape");
    wait_until(&mut view, &mut terminal, "已取消固定小时");
    press(&mut view, "escape");
    wait_until(&mut view, &mut terminal, "焦点：左侧菜单");
}

#[test]
fn overview_bottom_panels_scroll_with_mouse_wheel() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("MIX_LLM_PROXY_HOME", dir.path().join("data")) };
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home).unwrap();
    let store =
        mix_core::logstore::LogStore::open(&mix_core::config::Config::database_path()).unwrap();
    let writer = store.writer();
    let now = mix_core::logstore::now_ms();
    for index in 0..10 {
        writer.request(&mix_core::logstore::RequestRecord {
            request_id: format!("overview-err-{index}"),
            started_at_ms: now - index * 1_000,
            protocol: mix_core::protocol::Protocol::Chat,
            external_model: format!("error-old-{index}"),
            status_code: 500,
            error_message: Some("upstream failed".into()),
            duration_ms: 10,
            ..mix_core::logstore::RequestRecord::default()
        });
    }
    writer.flush();
    drop(store);

    let (mut view, _rx, mut terminal) = surface(dir.path());
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "Harness接管"));
    assert!(contents.contains("滚动"), "{contents}");
    let expected_time = mix_tui::format::clock(now);
    assert!(
        contents.contains(&expected_time),
        "recent error is missing its timestamp {expected_time}: {contents}"
    );

    // Scroll down the Harness panel (left half of the bottom row).
    let grid = cells(&terminal);
    let harness_row = grid
        .iter()
        .position(|line| line.concat().contains("codex"))
        .expect("harness row");
    for _ in 0..10 {
        let mut wheel = nsh_platform_tui::MouseInput::default();
        wheel.kind = nsh_platform_tui::MouseKind::Wheel { x: 0, y: 1 };
        wheel.column = 30;
        wheel.row = harness_row as u16 + 1;
        view.handle(nsh_platform_tui::Input::Mouse(wheel));
        settle(&mut view, &mut terminal);
    }
    let scrolled = squeeze(&draw_until(&mut view, &mut terminal, "agy"));
    assert!(
        scrolled.contains("agy"),
        "harness panel did not scroll: {scrolled}"
    );
    assert!(scrolled.contains("滚动"), "{scrolled}");

    // Scroll down the recent errors panel (right half of the bottom row).
    let grid = cells(&terminal);
    let errors_row = grid
        .iter()
        .position(|line| line.concat().contains("error-old-0"))
        .expect("error row");
    for _ in 0..8 {
        let mut wheel = nsh_platform_tui::MouseInput::default();
        wheel.kind = nsh_platform_tui::MouseKind::Wheel { x: 0, y: 1 };
        wheel.column = 75;
        wheel.row = errors_row as u16 + 1;
        view.handle(nsh_platform_tui::Input::Mouse(wheel));
        settle(&mut view, &mut terminal);
    }
    let errors = squeeze(&draw_until(&mut view, &mut terminal, "error-old-9"));
    assert!(
        errors.contains("error-old-9"),
        "errors panel did not scroll: {errors}"
    );
}

#[test]
fn providers_page_lists_configured_providers() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "down");
    draw_until(&mut view, &mut terminal, "上游供应商与探测结果");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    // The detail panel follows the list cursor; step from the first
    // provider (commandcode) to the second (opendesign).
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "opendesign"));
    assert!(
        contents.contains("https://api.commandcode.ai/provider/v1"),
        "{contents}"
    );
    assert!(contents.contains("commandcode"));
    press(&mut view, "down");
    let contents = squeeze(&draw_until(
        &mut view,
        &mut terminal,
        "amr-link.open-design.ai",
    ));
    assert!(contents.contains("opendesign"));
    assert!(
        contents.contains("https://amr-link.open-design.ai/v1"),
        "{contents}"
    );
}

#[test]
fn mapped_models_page_shows_chain_order() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "映射模型");
    // Move to the mapped-models page.
    press(&mut view, "down");
    press(&mut view, "down");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "deepseek-v4.1-flash"));
    let first = contents.find("opendesign").unwrap();
    let second = contents.find("commandcode").unwrap();
    assert!(first < second, "chain order wrong: {contents}");
}

#[test]
fn unsaved_draft_edits_can_be_undone_and_redone() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "3");
    draw_until(&mut view, &mut terminal, "映射模型");
    press(&mut view, "right"); // page list
    press(&mut view, "right"); // detail chain
    draw_until(&mut view, &mut terminal, "焦点：详情");

    // Move the first target down one slot; the draft becomes dirty.
    press(&mut view, "shift+down");
    let reordered = squeeze(&draw_until(&mut view, &mut terminal, "有未保存修改"));
    let first = reordered.find("opendesign").unwrap();
    let second = reordered.find("commandcode").unwrap();
    assert!(second < first, "chain was not reordered: {reordered}");

    // Ctrl+Z restores the previous chain order and clears the dirty state.
    press(&mut view, "ctrl+z");
    let restored = squeeze(&draw_until(&mut view, &mut terminal, "已撤销修改"));
    assert!(!restored.contains("未保存"), "{restored}");
    let first = restored.find("opendesign").unwrap();
    let second = restored.find("commandcode").unwrap();
    assert!(first < second, "chain order was not restored: {restored}");

    // Ctrl+Shift+Z reapplies the undone reorder.
    press(&mut view, "ctrl+shift+z");
    let redone = squeeze(&draw_until(&mut view, &mut terminal, "已重做修改"));
    assert!(redone.contains("未保存"), "{redone}");
    let first = redone.find("opendesign").unwrap();
    let second = redone.find("commandcode").unwrap();
    assert!(second < first, "redo did not reapply the reorder: {redone}");
}

#[test]
fn mapped_model_own_edit_uses_e_while_enter_enters_chain() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "3");
    draw_until(&mut view, &mut terminal, "映射模型");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");

    press(&mut view, "e");
    let editor = squeeze(&draw_until(&mut view, &mut terminal, "编辑映射模型"));
    assert!(has(&editor, "Req请求拦截脚本"), "{editor}");
    assert!(has(&editor, "Res响应拦截脚本"), "{editor}");
    press(&mut view, "escape");

    press(&mut view, "enter");
    let detail = squeeze(&draw_until(&mut view, &mut terminal, "焦点：详情"));
    assert!(detail.contains("故障转移链"), "{detail}");
}

#[test]
fn provider_edit_writes_back_to_the_draft() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "down"); // providers (first row: commandcode)
    press(&mut view, "right"); // page list
    press(&mut view, "right"); // provider detail
    press(&mut view, "enter"); // open the modal editor
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "APIKey"));
    assert!(contents.contains("BaseURL"));
    assert!(contents.contains("APIKey"));
    assert!(has(&contents, "自定义Headers"), "{contents}");
    // Escape cancels without touching the draft.
    press(&mut view, "escape");
    // The modal closed (its title disappears); the detail panel stays.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let contents = squeeze(
            &terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>(),
        );
        if !contents.contains("编辑供应商") {
            assert!(contents.contains("commandcode"));
            break;
        }
        assert!(Instant::now() < deadline, "editor never closed: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn provider_usage_windows_render_one_per_line_with_a_top_aligned_label() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    // Seed the probe cache before the UI loads it.
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let connection = rusqlite::Connection::open(data.join("mix-llm-proxy.db")).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS probe_cache (
                provider TEXT PRIMARY KEY,
                report TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );",
        )
        .unwrap();
    let tier = |label: &str, percent: f64| mix_core::probe::UsageTier {
        label: label.into(),
        used_percent: Some(percent),
        remaining_percent: Some(100.0 - percent),
        ..Default::default()
    };
    let report = mix_core::probe::ProbeReport {
        usage: Some(mix_core::probe::UsageReport {
            tiers: vec![tier("5小时", 12.0), tier("本周", 34.0), tier("本月", 56.0)],
            ..Default::default()
        }),
        ..Default::default()
    };
    connection
        .execute(
            "INSERT INTO probe_cache (provider, report, updated_at) VALUES (?1, ?2, ?3)",
            rusqlite::params!["opendesign", serde_json::to_string(&report).unwrap(), 0_i64],
        )
        .unwrap();
    drop(connection);

    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "down"); // providers page: commandcode selected
    press(&mut view, "right"); // page list
    press(&mut view, "down"); // opendesign holds the seeded usage
    press(&mut view, "right"); // detail
    wait_until(&mut view, &mut terminal, "本周");
    let rows = rows(&terminal);
    let label = row_with(&rows, "用量");
    let five_hours = row_with(&rows, "5小时");
    let week = row_with(&rows, "本周");
    let month = row_with(&rows, "本月");
    // The label sits beside the first window, not centered on the block.
    assert_eq!(label, five_hours, "{rows:?}");
    assert!(five_hours < week, "{rows:?}");
    assert!(week < month, "{rows:?}");
}

#[test]
fn harness_roles_and_models_render_one_per_line_with_a_top_aligned_label() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "4"); // Harness page
    draw_until(&mut view, &mut terminal, "codex/default");
    press(&mut view, "right");
    press(&mut view, "down"); // claude/default (fixed roles)
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "角色映射");
    let rows = rows(&terminal);
    // Chinese labels may carry wide-glyph debris; ASCII tokens are unique.
    let roles_label = row_with(&rows, "角色映射");
    let sonnet = row_with_exact(&rows, "sonnet");
    let opus = row_with_exact(&rows, "opus");
    let fable = row_with_exact(&rows, "fable");
    let haiku = row_with_exact(&rows, "haiku");
    // The label shares its row with the first role (`默认`), not the block.
    assert_eq!(roles_label + 1, sonnet, "{rows:?}");
    let role_rows = [sonnet, opus, fable, haiku];
    for pair in role_rows.windows(2) {
        assert!(pair[0] < pair[1], "{rows:?}");
    }
    let models_label = row_with(&rows, "暴露模型");
    // The model name also appears in the sonnet role line, so pin it to the
    // row that carries the label instead of the first row that mentions it.
    assert!(models_label > haiku, "{rows:?}");
    assert!(
        squeeze(&rows[models_label]).contains("deepseek-v4.1-flash"),
        "{rows:?}"
    );
}

#[test]
fn provider_list_shows_health_and_usage() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "down");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "BaseURL"));
    // Wide glyphs leave debris between cells, so check characters.
    assert!(has(&contents, "按r刷新供应商"), "{contents}");
    // A provider with no recorded request shows the "未请求" state, not "正常".
    assert!(has(&contents, "未请求"), "{contents}");
    assert!(has(&contents, "刷新供应商"), "{contents}");
}

#[test]
fn agents_page_lists_all_supported_harnesses() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "Harness");
    press(&mut view, "down");
    press(&mut view, "down");
    press(&mut view, "down");
    press(&mut view, "right");
    let top = squeeze(&draw_until(&mut view, &mut terminal, "codex/default"));
    for agent in ["codex", "claude", "opencode", "gemini", "claude-desktop"] {
        assert!(top.contains(agent), "missing {agent}: {top}");
    }

    press(&mut view, "end");
    let bottom = squeeze(&draw_until(&mut view, &mut terminal, "agy/default"));
    for agent in ["workbuddy", "codebuddy", "qoder", "copilot", "zcode", "agy"] {
        assert!(bottom.contains(agent), "missing {agent}: {bottom}");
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
    draw_until(&mut view, &mut terminal, "Harness");
    press(&mut view, "down");
    press(&mut view, "down");
    press(&mut view, "down");
    draw_until(&mut view, &mut terminal, "opencode");
    // The cursor starts on codex; Enter opens its editor.
    press(&mut view, "right"); // page list
    press(&mut view, "right"); // harness detail
    press(&mut view, "enter");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "编辑 Harness"));
    assert!(contents.contains("状态"), "{contents}");
    // Status starts at 接管; move left once to 仅提供 HTTP and commit.
    press(&mut view, "left");
    press(&mut view, "ctrl+s");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        settle(&mut view, &mut terminal);
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        let squeezed = squeeze(&contents);
        if !squeezed.contains("编辑Harness") && has(&squeezed, "仅HTTP") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "agent status not applied: {contents}"
        );
    }
}

#[test]
fn select_stays_collapsed_and_enter_opens_a_filterable_chooser() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let mut initial = config();
    initial.keys.preset = mix_core::config::KeyPreset::Vim;
    let (mut view, _rx, mut terminal) = surface_with_config(dir.path(), initial);
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "4");
    draw_until(&mut view, &mut terminal, "Harness");
    press(&mut view, "l");
    press(&mut view, "l");
    press(&mut view, "enter");
    let form = squeeze(&draw_until(&mut view, &mut terminal, "编辑 Harness"));
    // The form shows only the current value; options are not expanded inline.
    assert!(form.contains("3/3▾"), "{form}");
    assert!(!form.contains("1–3/3"), "options rendered inline: {form}");

    press(&mut view, "enter");
    let chooser = wait_until(&mut view, &mut terminal, "3/3项");
    assert!(has(&chooser, "选择·状态"), "{chooser}");
    assert!(has(&chooser, "输入关键字过滤"), "{chooser}");
    assert!(has(&chooser, "仅提供HTTP"), "{chooser}");

    // Typing filters the options; Enter confirms the highlighted match.
    for c in ["h", "t", "t", "p"] {
        press(&mut view, c);
    }
    let filtered = wait_until(&mut view, &mut terminal, "1/3项");
    assert!(has(&filtered, "仅提供HTTP"), "{filtered}");
    press(&mut view, "enter");
    let selected = wait_until(&mut view, &mut terminal, "2/3▾");
    assert!(has(&selected, "已选择：仅提供HTTP"), "{selected}");

    // The chooser closed and the form kept its fixed layout.
    press(&mut view, "tab");
    settle(&mut view, &mut terminal);
    let collapsed = squeeze(
        &terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>(),
    );
    assert!(
        !collapsed.contains("1–3/3"),
        "chooser stayed open: {collapsed}"
    );
}

#[test]
fn chooser_escape_cancels_back_to_the_form_and_keeps_cancel_on_empty() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "4");
    draw_until(&mut view, &mut terminal, "Harness");
    press(&mut view, "right");
    press(&mut view, "right");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "编辑 Harness");
    press(&mut view, "enter");
    wait_until(&mut view, &mut terminal, "3/3项");
    // Escape closes only the chooser; the form stays open with its value.
    press(&mut view, "escape");
    let back = wait_gone(&mut view, &mut terminal, "3/3项");
    assert!(has(&back, "编辑Harness"), "{back}");
    assert!(back.contains("3/3▾"), "{back}");
    assert!(has(&back, "已取消选择"), "{back}");

    // Zero matches keep the chooser open and Enter does not confirm anything.
    press(&mut view, "enter");
    wait_until(&mut view, &mut terminal, "3/3项");
    for c in ["z", "z", "z"] {
        press(&mut view, c);
    }
    let empty = wait_until(&mut view, &mut terminal, "0/3项");
    assert!(has(&empty, "没有匹配的选项"), "{empty}");
    press(&mut view, "enter");
    // Still the chooser (the form stays covered behind it); Enter changed nothing.
    wait_until(&mut view, &mut terminal, "0/3项");
    press(&mut view, "escape");
    let after = wait_gone(&mut view, &mut terminal, "0/3项");
    assert!(
        after.contains("3/3▾"),
        "Enter confirmed stale option: {after}"
    );
    assert!(has(&after, "编辑Harness"), "{after}");
}

#[test]
fn claude_editor_has_fixed_roles_and_selects_a_mapped_model() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "4");
    draw_until(&mut view, &mut terminal, "Harness");
    press(&mut view, "right");
    press(&mut view, "down"); // codex → claude
    press(&mut view, "right");
    press(&mut view, "enter");
    let form = squeeze(&draw_until(&mut view, &mut terminal, "编辑 Harness"));
    for label in [
        "默认（无名）",
        "sonnet角色",
        "opus角色",
        "fable角色",
        "haiku角色",
    ] {
        assert!(has(&form, label), "missing role slot {label}: {form}");
    }
    assert!(
        !form.contains("已关闭") && !form.contains("已开启"),
        "claude should not show unnamed expose toggles: {form}"
    );
    assert!(has(&form, "角色名由Harness预定义"), "{form}");

    // Field 0 is status; Tab 3 times reaches the opus role slot.
    for _ in 0..3 {
        press(&mut view, "tab");
    }
    press(&mut view, "enter");
    let chooser = wait_until(&mut view, &mut terminal, "2/2项");
    assert!(has(&chooser, "选择·opus角色"), "{chooser}");
    assert!(chooser.contains("deepseek-v4.1-flash"), "{chooser}");
    press(&mut view, "down");
    press(&mut view, "enter");
    let chosen = wait_gone(&mut view, &mut terminal, "2/2项");
    assert!(
        has(&chosen, "已选择：deepseek-v4.1-flash"),
        "selection status missing: {chosen}"
    );
    press(&mut view, "ctrl+s");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        settle(&mut view, &mut terminal);
        let contents = squeeze(
            &terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>(),
        );
        if !contents.contains("编辑Harness") && has(&contents, "opus角色→deepseek-v4.1-flash")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "opus mapping not updated: {contents}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn harness_defaults_include_claude_and_desktop_with_fixed_roles() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let mut initial = config();
    // A legacy database can contain `[agents.claude] configs = []`.
    initial.agents.get_mut("claude").unwrap().configs.clear();
    let (mut view, _rx, mut terminal) = surface_with_config(dir.path(), initial);
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "4");
    wait_until(&mut view, &mut terminal, "Harness配置");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    // Claude Code is listed even when its stored profile list was empty.
    let top = squeeze(&draw_until(&mut view, &mut terminal, "claude/default"));
    assert!(has(&top, "claude/default"), "missing claude/default: {top}");

    // Claude Desktop is index 4 in the registry order.
    for _ in 0..4 {
        press(&mut view, "down");
    }
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：详情");
    press(&mut view, "enter");
    let desktop = wait_until(&mut view, &mut terminal, "Esc");
    for label in [
        "默认（无名）",
        "sonnet角色",
        "opus角色",
        "fable角色",
        "haiku角色",
    ] {
        assert!(
            squashed_contains(&desktop, label),
            "missing desktop {label}: {desktop}"
        );
    }
    assert!(
        !desktop.contains("选择映射模型") && !desktop.contains("未选择映射模型"),
        "{desktop}"
    );
    assert!(
        !desktop.contains("已开启") && !desktop.contains("已关闭"),
        "{desktop}"
    );
    press(&mut view, "escape");
    wait_gone(&mut view, &mut terminal, "Esc");

    // Select claude/default and confirm its fixed role slots are present.
    press(&mut view, "4");
    wait_until(&mut view, &mut terminal, "Harness配置");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "home");
    press(&mut view, "down");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：详情");
    press(&mut view, "enter");
    let claude = wait_until(&mut view, &mut terminal, "Esc");
    for label in [
        "默认（无名）",
        "sonnet角色",
        "opus角色",
        "fable角色",
        "haiku角色",
    ] {
        assert!(
            squashed_contains(&claude, label),
            "missing {label}: {claude}"
        );
    }
    assert!(
        !claude.contains("选择映射模型") && !claude.contains("未选择映射模型"),
        "{claude}"
    );
}

#[test]
fn harness_model_chooser_shows_only_selected_models() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let mut initial = config();
    let template = initial
        .mapped_models
        .get("deepseek-v4.1-flash")
        .unwrap()
        .clone();
    initial
        .mapped_models
        .insert("second-model".into(), template);
    let codex = initial.agents.get_mut("codex").unwrap();
    codex.configs[0].status = mix_core::config::HarnessStatus::Off;
    codex.configs[0].mapped_models.clear();
    codex.configs[0].roles.clear();
    let (mut view, _rx, mut terminal) = surface_with_config(dir.path(), initial);
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "4");
    wait_until(&mut view, &mut terminal, "Harness配置");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：详情");
    press(&mut view, "enter");
    let form = wait_until(&mut view, &mut terminal, "Esc");
    assert!(squashed_contains(&form, "选择映射模型"), "{form}");
    assert!(squashed_contains(&form, "未选择映射模型"), "{form}");
    assert!(form.contains("已选0/2"), "{form}");
    assert!(
        !form.contains("second-model"),
        "unselected model shown: {form}"
    );
    assert!(
        !form.contains("deepseek-v4.1-flash"),
        "unselected model shown: {form}"
    );

    // The separate chooser lists every model; Space checks/unchecks without
    // closing and Enter commits the chosen set.
    press(&mut view, "tab");
    press(&mut view, "enter");
    let chooser = wait_until(&mut view, &mut terminal, "2/2项");
    let grid = cells(&terminal);
    let positions: Vec<(usize, usize)> = grid
        .iter()
        .enumerate()
        .flat_map(|(y, line)| {
            line.iter()
                .enumerate()
                .filter(|(_, cell)| cell.as_str() == "输")
                .map(move |(x, _)| (y, x))
        })
        .collect();
    let (guide_row, guide_col) = positions
        .into_iter()
        .filter(|(y, _)| y + 3 < grid.len())
        .min_by_key(|(y, _)| *y)
        .expect("chooser guide row");
    assert!(
        guide_row >= 3 && guide_row + 3 < grid.len() && guide_col >= 10,
        "chooser is not centered: row {guide_row} col {guide_col}"
    );
    assert!(has(&chooser, "选择·映射模型"), "{chooser}");
    assert!(squashed_contains(&chooser, "输入关键字过滤"), "{chooser}");
    assert!(chooser.contains("deepseek-v4.1-flash"), "{chooser}");
    assert!(chooser.contains("second-model"), "{chooser}");
    assert!(has(&chooser, "已选0个"), "{chooser}");
    press(&mut view, "space");
    let checked = draw_until(&mut view, &mut terminal, "已选1个");
    let checked = squeeze(&checked);
    assert!(has(&checked, "已勾选：deepseek-v4.1-flash"), "{checked}");
    press(&mut view, "down");
    press(&mut view, "space");
    let checked = squeeze(&draw_until(&mut view, &mut terminal, "已选2个"));
    assert!(has(&checked, "已勾选：second-model"), "{checked}");
    press(&mut view, "up");
    press(&mut view, "space");
    let checked = squeeze(&draw_until(&mut view, &mut terminal, "已选1个"));
    assert!(has(&checked, "已取消：deepseek-v4.1-flash"), "{checked}");
    press(&mut view, "enter");
    let form = wait_gone(&mut view, &mut terminal, "2/2项");
    assert!(squashed_contains(&form, "已选 1 / 2"), "{form}");
    assert!(form.contains("second-model"), "{form}");
    assert!(
        !form.contains("deepseek-v4.1-flash"),
        "unselected model shown: {form}"
    );
    press(&mut view, "ctrl+s");
    wait_gone(&mut view, &mut terminal, "Esc");
    let detail = squeeze(&draw_until(&mut view, &mut terminal, "second-model"));
    assert!(detail.contains("second-model"), "{detail}");
    assert!(
        !detail.contains("deepseek-v4.1-flash"),
        "unselected model shown after commit: {detail}"
    );

    // Escape in the chooser discards pending changes.
    press(&mut view, "enter");
    wait_until(&mut view, &mut terminal, "Esc");
    press(&mut view, "tab");
    press(&mut view, "enter");
    wait_until(&mut view, &mut terminal, "2/2项");
    press(&mut view, "space");
    draw_until(&mut view, &mut terminal, "已选0个");
    press(&mut view, "escape");
    let form = wait_gone(&mut view, &mut terminal, "2/2项");
    assert!(squashed_contains(&form, "已选 1 / 2"), "{form}");
    assert!(form.contains("second-model"), "{form}");
    press(&mut view, "escape");
    wait_gone(&mut view, &mut terminal, "Esc");
}

#[test]
fn traditional_left_changes_selector_exactly_one_option() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "4");
    draw_until(&mut view, &mut terminal, "Harness");
    press(&mut view, "right");
    press(&mut view, "right");
    press(&mut view, "enter");
    let initial = squeeze(&draw_until(&mut view, &mut terminal, "编辑 Harness"));
    assert!(
        initial.contains("3/3▾"),
        "wrong initial selector: {initial}"
    );
    press(&mut view, "left");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "已选择：仅提供 HTTP"));
    assert!(contents.contains("仅提供HTTP"), "{contents}");
}

#[test]
fn harness_named_profiles_have_paths_and_one_takeover() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let mut initial = config();
    initial
        .agents
        .get_or_insert_mut("codex")
        .configs
        .push(mix_core::config::AgentConfig {
            name: "work".into(),
            status: mix_core::config::HarnessStatus::Http,
            mapped_models: vec!["deepseek-v4.1-flash".into()],
            roles: [("default".to_string(), "deepseek-v4.1-flash".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        });
    let (mut view, _rx, mut terminal) = surface_with_config(dir.path(), initial);
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "4");
    draw_until(&mut view, &mut terminal, "codex/work");
    press(&mut view, "right"); // profile list
    press(&mut view, "j"); // codex/work
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "/codex/work/v1"));
    assert!(has(&contents, "仅HTTP"), "{contents}");
    press(&mut view, "space"); // HTTP → takeover
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "接管"));
    assert!(has(&contents, "codex/work"), "{contents}");
    press(&mut view, "k"); // codex/default was demoted
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "/codex/default/v1"));
    assert!(has(&contents, "仅HTTP"), "{contents}");
}

#[test]
fn harness_add_creates_a_named_profile() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "4");
    press(&mut view, "right");
    press(&mut view, "a");
    draw_until(&mut view, &mut terminal, "新增 Harness 配置");
    press(&mut view, "ctrl+s");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "codex/config1"));
    assert!(has(&contents, "codex/config1"), "{contents}");
}

#[test]
fn provider_name_field_accepts_typing() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "down"); // providers
    press(&mut view, "right"); // page list
    press(&mut view, "right"); // provider detail
    press(&mut view, "enter"); // open editor
    draw_until(&mut view, &mut terminal, "APIKey");
    // Type without clicking: the name field should already have focus,
    // and keep it across keystrokes (each edit re-renders the panel).
    for c in ["a", "b", "c"] {
        press(&mut view, c);
        for _ in 0..5 {
            terminal
                .draw(|frame| view.render(frame, frame.area()))
                .unwrap();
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
    press(&mut view, "down");
    press(&mut view, "right");
    press(&mut view, "right");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "APIKey");
    // Type into Name, Tab, then type into Base URL.
    let settle = |view: &mut AppView, terminal: &mut Terminal<TestBackend>| {
        for _ in 0..5 {
            terminal
                .draw(|frame| view.render(frame, frame.area()))
                .unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    press(&mut view, "q");
    press(&mut view, "j");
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
    press(&mut view, "down");
    press(&mut view, "right");
    press(&mut view, "right");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "APIKey");
    let settle = |view: &mut AppView, terminal: &mut Terminal<TestBackend>| {
        for _ in 0..5 {
            terminal
                .draw(|frame| view.render(frame, frame.area()))
                .unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // Ctrl+S still commits from inside the focused text field as a fallback.
    press(&mut view, "ctrl+s");
    settle(&mut view, &mut terminal);
    // The editor is gone and the row shows the committed draft.
    // Wide glyphs leave debris in the next Cell of the test buffer, so
    // match on the ASCII parts of the status line instead.
    let raw = draw_until(&mut view, &mut terminal, "按保存键");
    let contents = squeeze(&raw);
    assert!(
        !contents.contains("编辑供应商"),
        "editor still open: {contents}"
    );
    assert!(contents.contains("按保存键"), "{contents}");
}

fn settle(view: &mut AppView, terminal: &mut Terminal<TestBackend>) {
    for _ in 0..6 {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn click(view: &mut AppView, terminal: &mut Terminal<TestBackend>, column: u16, row: u16) {
    for kind in [
        nsh_platform_tui::MouseKind::Down(nsh_platform_tui::MouseButton::Left),
        nsh_platform_tui::MouseKind::Up(nsh_platform_tui::MouseButton::Left),
    ] {
        let mut mouse = nsh_platform_tui::MouseInput::default();
        mouse.kind = kind;
        mouse.column = column;
        mouse.row = row;
        view.handle(nsh_platform_tui::Input::Mouse(mouse));
    }
    for _ in 0..5 {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn cells(terminal: &Terminal<TestBackend>) -> Vec<Vec<String>> {
    let buffer = terminal.backend().buffer().clone();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| {
                    buffer.content()
                        [usize::from(y) * usize::from(buffer.area.width) + usize::from(x)]
                    .symbol()
                    .to_string()
                })
                .collect()
        })
        .collect()
}

#[test]
fn light_bandless_theme_keeps_forms_readable_without_dark_fill_blocks() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let mut initial = config();
    initial.providers.insert(
        "nokey".into(),
        mix_core::config::Provider {
            base_url: "https://example.invalid/v1".into(),
            api_key: String::new(),
            protocols: [mix_core::protocol::Protocol::Chat].into(),
            models: vec![],
            ..Default::default()
        },
    );
    let (mut view, _rx, mut terminal) = surface_custom(
        dir.path(),
        initial,
        |options| {
            options.capabilities.background = nsh_core::platform::ColorScheme::Light;
            options.capabilities.colors = nsh_platform_tui::ColorDepth::Ansi16;
            options.capabilities.background_color = Some([255, 255, 255]);
            options.capabilities.foreground_color = Some([0, 0, 0]);
        },
        Some(mix_tui::theme::tokens_without_surfaces()),
    );
    let assert_no_dark_blocks = |terminal: &Terminal<TestBackend>| {
        let buffer = terminal.backend().buffer();
        for cell in buffer.content() {
            if cell.symbol().trim().is_empty() {
                continue;
            }
            assert_ne!(
                cell.bg,
                ratatui_core::style::Color::DarkGray,
                "dark fill block behind {:?}",
                cell.symbol()
            );
        }
    };
    draw_until(&mut view, &mut terminal, "概览");
    assert_no_dark_blocks(&terminal);
    press(&mut view, "2");
    draw_until(&mut view, &mut terminal, "上游供应商与探测结果");
    assert_no_dark_blocks(&terminal);
    // Open opencode's form, its selector and chooser.
    press(&mut view, "4");
    draw_until(&mut view, &mut terminal, "Harness");
    press(&mut view, "right");
    press(&mut view, "down");
    press(&mut view, "down");
    press(&mut view, "right");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "编辑Harness");
    assert_no_dark_blocks(&terminal);
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "选择 · 状态");
    assert_no_dark_blocks(&terminal);
}

#[test]
fn mouse_click_selects_a_provider_row() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "down");
    draw_until(&mut view, &mut terminal, "上游供应商与探测结果");
    draw_until(&mut view, &mut terminal, "opendesign");
    // Find the row drawing opendesign's base URL; click above it (its card).
    let grid = cells(&terminal);
    let mut row = None;
    for (y, line) in grid.iter().enumerate() {
        let left = line.iter().take(70).cloned().collect::<Vec<_>>().concat();
        if line.iter().take(70).any(|cell| cell == "o") && squeeze(&left).contains("opendesign") {
            row = Some(y);
            break;
        }
    }
    let y = row.expect("opendesign row");
    // Click inside the list panel (past the 168px sidebar), on the row.
    let x = grid[y]
        .iter()
        .take(70)
        .position(|cell| cell == "o")
        .expect("opendesign column") as u16;
    click(&mut view, &mut terminal, x, y as u16);
    // The click focuses the list; go one level deeper, then edit.
    press(&mut view, "right");
    press(&mut view, "enter");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "编辑供应商"));
    assert!(contents.contains("opendesign"), "{contents}");
}

#[test]
fn mouse_click_switches_tabs() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    let grid = cells(&terminal);
    // The left sidebar lists one page per row; click the Logs entry.
    let mut logs_row = None;
    for (y, line) in grid.iter().enumerate() {
        if squeeze(&line.concat()).contains("日志") {
            logs_row = Some(y as u16);
            break;
        }
    }
    let row = logs_row.expect("logs nav row");
    click(&mut view, &mut terminal, 4, row);
    settle(&mut view, &mut terminal);
    let contents = wait_until(&mut view, &mut terminal, "请求日志");
    assert!(
        contents.contains("实时") || contents.contains("日志已暂停"),
        "{contents}"
    );
    assert!(has(&contents, "上下选页面"), "{contents}");
    // Enter follows the same hierarchy as keyboard navigation: menu → list.
    press(&mut view, "enter");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "焦点：页面列表"));
    // And the list owns the page now, so the logs key hint is showing.
    assert!(has(&contents, "p暂停"), "{contents}");
}

fn open_page(view: &mut AppView, terminal: &mut Terminal<TestBackend>, times: usize) {
    for _ in 0..times {
        press(view, "down");
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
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
    press(&mut view, "right"); // page list
    // Wide glyphs leave debris in the following Cell, so match on ASCII.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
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
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    press(&mut view, "enter");
    let raw = draw_until(&mut view, &mut terminal, "Esc");
    let contents = squeeze(&raw);
    assert!(has(&raw, "日志保留天数"), "{contents}");
    // Type a new value, commit, and check the draft took it.
    for _ in 0..3 {
        press(&mut view, "backspace");
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
    }
    press(&mut view, "7");
    for _ in 0..5 {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    press(&mut view, "ctrl+s");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        // The status line carries wide glyphs with debris Cells between
        // them, so match a run that stays contiguous.
        // The settings header flips to 有未保存的修改 once the draft took
        // the value (the status line's wide glyphs leave debris in the
        // test buffer, so the header is the reliable signal).
        if has(&squeeze(&contents), "未保存") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "draft never took the value: {contents}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn settings_editor_closes_with_escape() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    open_page(&mut view, &mut terminal, 5);
    press(&mut view, "right");
    press(&mut view, "end");
    settle(&mut view, &mut terminal);
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "Esc");
    press(&mut view, "escape");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        settle(&mut view, &mut terminal);
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if !squeeze(&contents).contains("Esc") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "settings editor did not close: {contents}"
        );
    }
}

#[test]
fn help_overlay_lists_bindings() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "shift+/");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "? 或 Esc 关闭"));
    assert!(has(&contents, "q退出"), "{contents}");
    assert!(has(&contents, "s保存配置"), "{contents}");
    press(&mut view, "escape");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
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
fn quit_requires_confirmation() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "q");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "再按q"));
    assert!(
        squashed_contains(&contents, "退出 mix_llm_proxy"),
        "{contents}"
    );
    press(&mut view, "escape");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "已取消退出"));
    assert!(!contents.contains("再按q确认"), "{contents}");
}

#[test]
fn logs_refresh_automatically_while_live() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    let store =
        mix_core::logstore::LogStore::open(&mix_core::config::Config::database_path()).unwrap();
    let writer = store.writer();
    writer.request(&mix_core::logstore::RequestRecord {
        request_id: "live-1".into(),
        started_at_ms: mix_core::logstore::now_ms(),
        protocol: mix_core::protocol::Protocol::Chat,
        external_model: "live-model".into(),
        stream: false,
        status_code: 200,
        attempts: 1,
        failover: false,
        duration_ms: 42,
        ..mix_core::logstore::RequestRecord::default()
    });
    writer.flush();
    press(&mut view, "5");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "live-model"));
    assert!(has(&contents, "实时"), "{contents}");
}

#[test]
fn log_list_shows_time_tokens_and_generation_speed() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    let store =
        mix_core::logstore::LogStore::open(&mix_core::config::Config::database_path()).unwrap();
    let writer = store.writer();
    let started_at_ms = mix_core::logstore::now_ms();
    writer.request(&mix_core::logstore::RequestRecord {
        request_id: "metrics-1".into(),
        started_at_ms,
        protocol: mix_core::protocol::Protocol::Chat,
        external_model: "metrics-model".into(),
        stream: true,
        status_code: 200,
        final_provider: Some("opendesign".into()),
        final_model: Some("deepseek-v4.1-flash".into()),
        attempts: 1,
        input_tokens: Some(1_500),
        output_tokens: Some(100),
        first_token_ms: Some(200),
        duration_ms: 2_000,
        harness: Some("opencode".into()),
        config_name: Some("default".into()),
        ..mix_core::logstore::RequestRecord::default()
    });
    writer.flush();
    press(&mut view, "5");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "metrics-model"));
    assert!(
        contents.contains(&mix_tui::format::clock(started_at_ms)),
        "{contents}"
    );
    assert!(contents.contains("↑1.5k↓100"), "{contents}");
    assert!(contents.contains("55.6tps"), "{contents}");
    assert!(contents.contains("200ms"), "{contents}");
    assert!(contents.contains("1.6k"), "{contents}");
    assert!(contents.contains("QPS"), "{contents}");
    assert!(contents.contains("200ms·55.6tps·↑1.5k↓100"), "{contents}");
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
    let store =
        mix_core::logstore::LogStore::open(&mix_core::config::Config::database_path()).unwrap();
    let writer = store.writer();
    writer.request(&mix_core::logstore::RequestRecord {
        request_id: "req-detail-1".into(),
        started_at_ms: mix_core::logstore::now_ms(),
        protocol: mix_core::protocol::Protocol::Messages,
        external_model: "deepseek-v4.1-flash".into(),
        stream: false,
        status_code: 502,
        final_provider: Some("commandcode".into()),
        final_model: Some("deepseek/deepseek-v4.1-flash".into()),
        attempts: 2,
        failover: true,
        input_tokens: Some(5_931),
        output_tokens: Some(31),
        cache_read_tokens: Some(5_888),
        cache_creation_tokens: None,
        reasoning_tokens: Some(5),
        latency_ms: None,
        first_token_ms: Some(120),
        duration_ms: 800,
        error_message: Some("upstream said 502".into()),
        client: Some("test".into()),
        session_id: None,
        harness: Some("claude".into()),
        config_name: Some("default".into()),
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
        request_body: Some("{\"model\":\"deepseek-v4.1-flash\"}".into()),
        response_body: Some("{\"error\":\"upstream 500\"}".into()),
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
        request_body: None,
        response_body: None,
    });
    writer.flush();
    drop(store);
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    open_page(&mut view, &mut terminal, 4); // Logs
    press(&mut view, "right"); // page list
    draw_until(&mut view, &mut terminal, "p暂停");
    press(&mut view, "enter");

    let raw = draw_until(&mut view, &mut terminal, "upstream");
    let contents = squeeze(&raw);
    assert!(has(&contents, "请求详情"), "{contents}");
    assert!(
        contents.contains("upstream500") || has(&contents, "upstream500"),
        "attempt error missing: {contents}"
    );
    assert!(has(&contents, "发生故障转移"), "{contents}");
    assert!(has(&contents, "claude/default"), "{contents}");
    assert!(has(&contents, "生成"), "{contents}");
    assert!(has(&contents, "缓存读"), "{contents}");
    assert!(has(&contents, "推理Tokens"), "{contents}");
    assert!(has(&contents, "请求参数"), "{contents}");
    assert!(has(&contents, "响应参数"), "{contents}");
    press(&mut view, "escape");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let contents: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        if !squeeze(&contents).contains("upstream") {
            break;
        }
        assert!(Instant::now() < deadline, "detail never closed: {contents}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn vim_preset_navigation_and_edit() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    // Universal digit jumps to Settings; End + Up select the key preset.
    press(&mut view, "6");
    draw_until(&mut view, &mut terminal, "按键预设");
    press(&mut view, "right"); // settings list
    press(&mut view, "end");
    press(&mut view, "up");
    settle(&mut view, &mut terminal);
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "traditional");
    press(&mut view, "right"); // selector → vim
    settle(&mut view, &mut terminal);
    press(&mut view, "s"); // the active save key commits the draft
    settle(&mut view, &mut terminal);
    press(&mut view, "s"); // save with the traditional preset still active

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        settle(&mut view, &mut terminal);
        let contents = squeeze(
            &terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>(),
        );
        if has(&contents, "已保存") {
            break;
        }
        assert!(Instant::now() < deadline, "preset never saved: {contents}");
    }

    // Now the live drive is vim: j/k select a menu page; l/h move between
    // the menu, page list and detail; i edits the final item.
    press(&mut view, "1");
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "j");
    draw_until(&mut view, &mut terminal, "供应商");
    press(&mut view, "k");
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "j");
    draw_until(&mut view, &mut terminal, "供应商");
    press(&mut view, "l"); // page list
    press(&mut view, "j"); // second provider
    press(&mut view, "l"); // provider detail
    press(&mut view, "l");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "编辑供应商"));
    assert!(contents.contains("opendesign"), "{contents}");
}

#[test]
fn vim_tab_then_jk_moves_the_active_page_list() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let mut initial = config();
    initial.keys.preset = mix_core::config::KeyPreset::Vim;
    let (mut view, _rx, mut terminal) = surface_with_config(dir.path(), initial);
    draw_until(&mut view, &mut terminal, "概览");

    press(&mut view, "2");
    draw_until(&mut view, &mut terminal, "供应商");
    press(&mut view, "l");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "j");
    draw_until(&mut view, &mut terminal, "amr-link.open-design.ai");
    press(&mut view, "k");
    draw_until(&mut view, &mut terminal, "api.commandcode.ai/provider/v1");

    press(&mut view, "3");
    draw_until(&mut view, &mut terminal, "deepseek/deepseek-v4.1-flash");
    press(&mut view, "l");
    press(&mut view, "l");
    draw_until(&mut view, &mut terminal, "焦点：详情");
    press(&mut view, "j");
    settle(&mut view, &mut terminal);
    press(&mut view, "x");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "已从"));
    assert!(has(&contents, "commandcode"), "{contents}");

    press(&mut view, "4");
    press(&mut view, "l");
    press(&mut view, "j");
    draw_until(&mut view, &mut terminal, "Harness · claude");
}

#[test]
fn vim_hierarchy_uses_jk_for_lists_and_hl_enter_escape_for_depth() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let mut initial = config();
    initial.keys.preset = mix_core::config::KeyPreset::Vim;
    let (mut view, _rx, mut terminal) = surface_with_config(dir.path(), initial);
    draw_until(&mut view, &mut terminal, "概览");

    press(&mut view, "j"); // menu: overview -> providers
    draw_until(&mut view, &mut terminal, "供应商");
    press(&mut view, "k"); // menu: providers -> overview
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "j");
    press(&mut view, "l"); // content list
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "l"); // provider detail
    draw_until(&mut view, &mut terminal, "焦点：详情");
    press(&mut view, "h"); // back to list
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "h"); // back to menu
    draw_until(&mut view, &mut terminal, "焦点：左侧菜单");
    press(&mut view, "enter"); // enter content list
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "escape"); // back to menu
    draw_until(&mut view, &mut terminal, "焦点：左侧菜单");
    press(&mut view, "l"); // content list
    press(&mut view, "l"); // provider detail
    press(&mut view, "l"); // final edit
    draw_until(&mut view, &mut terminal, "编辑供应商");
}

#[test]
fn traditional_arrows_enter_and_escape_follow_the_same_hierarchy() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "down");
    draw_until(&mut view, &mut terminal, "上游供应商与探测结果");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "焦点：详情");
    press(&mut view, "left");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "left");
    draw_until(&mut view, &mut terminal, "焦点：左侧菜单");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "escape");
    draw_until(&mut view, &mut terminal, "焦点：左侧菜单");
}

#[test]
fn vim_text_fields_type_jk_and_tab_changes_fields() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let mut initial = config();
    initial.keys.preset = mix_core::config::KeyPreset::Vim;
    let (mut view, _rx, mut terminal) = surface_with_config(dir.path(), initial);
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "2");
    draw_until(&mut view, &mut terminal, "供应商");
    press(&mut view, "l");
    press(&mut view, "l");
    press(&mut view, "enter");
    draw_until(&mut view, &mut terminal, "APIKey");
    settle(&mut view, &mut terminal);

    press(&mut view, "q");
    settle(&mut view, &mut terminal);
    press(&mut view, "tab");
    press(&mut view, "z");
    press(&mut view, "ctrl+s");
    let contents = squeeze(&draw_until(&mut view, &mut terminal, "按保存键"));
    assert!(has(&contents, "commandcodeqj"), "{contents}");
    assert!(contents.contains("provider/v1z"), "{contents}");
}

#[test]
fn vim_hints_pair_jk_and_save_key_is_s() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let mut initial = config();
    initial.keys.preset = mix_core::config::KeyPreset::Vim;
    let (mut view, _rx, mut terminal) = surface_with_config(dir.path(), initial);
    let overview = squeeze(&draw_until(&mut view, &mut terminal, "概览"));
    assert!(overview.contains("j/k上下选页面"), "{overview}");

    press(&mut view, "4");
    draw_until(&mut view, &mut terminal, "Harness配置");
    press(&mut view, "l");
    draw_until(&mut view, &mut terminal, "焦点：页面列表");
    press(&mut view, "l");
    draw_until(&mut view, &mut terminal, "焦点：详情");
    press(&mut view, "enter");
    let form = wait_until(&mut view, &mut terminal, "Esc");
    assert!(form.contains("s保存"), "{form}");
    assert!(!form.contains("Ctrl+S"), "{form}");
    // The status selector is focused, so `s` commits the form in vim mode.
    press(&mut view, "s");
    wait_gone(&mut view, &mut terminal, "Esc");
}

#[test]
fn model_and_target_crud() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "3"); // Models
    draw_until(&mut view, &mut terminal, "映射模型");
    press(&mut view, "right"); // page list
    press(&mut view, "a"); // add mapped model
    draw_until(&mut view, &mut terminal, "新增映射模型");
    press(&mut view, "ctrl+s"); // commit the default name (model2)
    draw_until(&mut view, &mut terminal, "model2");
    settle(&mut view, &mut terminal);
    // Tab into the chain panel, add a target on the default Responses tab.
    press(&mut view, "tab");
    press(&mut view, "a");
    draw_until(&mut view, &mut terminal, "新增目标");
    // The select stays collapsed in the form; Enter opens a separate chooser.
    press(&mut view, "enter");
    let contents = wait_until(&mut view, &mut terminal, "2/2项");
    assert!(has(&contents, "选择·供应商模型"), "{contents}");
    assert!(
        contents.contains("opendesign/deepseek-v4.1-flash"),
        "{contents}"
    );
    press(&mut view, "down"); // commandcode → opendesign
    press(&mut view, "enter");
    let chosen = wait_gone(&mut view, &mut terminal, "2/2项");
    assert!(
        has(&chosen, "已选择：opendesign/deepseek-v4.1-flash"),
        "selection status missing: {chosen}"
    );
    press(&mut view, "tab"); // failure I/O logging toggle
    press(&mut view, "space"); // enable detailed failure payloads
    press(&mut view, "ctrl+s");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        settle(&mut view, &mut terminal);
        let contents = squeeze(
            &terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>(),
        );
        if has(&contents, "目标已更新") {
            assert!(contents.contains("model2"), "{contents}");
            assert!(contents.contains("IO"), "{contents}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "target never committed: {contents}"
        );
    }
    // Save validates and hot-swaps the new model/target.
    press(&mut view, "s");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        settle(&mut view, &mut terminal);
        let contents = squeeze(
            &terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>(),
        );
        if has(&contents, "已保存") {
            break;
        }
        assert!(Instant::now() < deadline, "model never saved: {contents}");
    }
}

/// Capabilities as the app hands them to nsh: the terminal reported dark
/// Catppuccin colors, then `surface_capabilities` drops the RGB colors so
/// nsh draws with the terminal's own foreground/background and ANSI accents.
fn terminal_native_capabilities(
    scheme: nsh_core::platform::ColorScheme,
) -> nsh_platform_tui::TerminalCapabilities {
    let mut capabilities = nsh_platform_tui::TerminalCapabilities::default();
    capabilities.background = scheme;
    capabilities.colors = nsh_platform_tui::ColorDepth::TrueColor;
    capabilities.background_color = Some([30, 30, 46]);
    capabilities.foreground_color = Some([205, 214, 244]);
    mix_tui::terminal::surface_capabilities(capabilities)
}

fn is_adaptive_foreground(color: ratatui_core::style::Color) -> bool {
    use ratatui_core::style::Color;
    // nsh 0.9 paints the focus accent in its brand indigo on true-color
    // terminals instead of ANSI blue (palette::BRAND_ACCENT).
    matches!(
        color,
        Color::Reset
            | Color::Red
            | Color::Green
            | Color::Yellow
            | Color::Blue
            | Color::Magenta
            | Color::Cyan
            | Color::Rgb(0x8f, 0x9b, 0xff)
            | Color::Rgb(0x4f, 0x46, 0xe5)
    )
}

fn assert_terminal_native(terminal: &Terminal<TestBackend>) {
    use ratatui_core::style::Color;
    let buffer = terminal.backend().buffer();
    for cell in buffer.content() {
        if cell.symbol().trim().is_empty() {
            continue;
        }
        assert_eq!(
            cell.bg,
            Color::Reset,
            "explicit fill {:?} behind {:?}",
            cell.bg,
            cell.symbol()
        );
        assert!(
            is_adaptive_foreground(cell.fg),
            "non-adaptive foreground {:?} on {:?}",
            cell.fg,
            cell.symbol()
        );
    }
}

#[test]
fn terminal_native_palette_has_no_theme_locked_fills_or_inks() {
    let _serial = lock();
    for scheme in [
        nsh_core::platform::ColorScheme::Dark,
        nsh_core::platform::ColorScheme::Light,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (mut view, _rx, mut terminal) = surface_custom(
            dir.path(),
            config(),
            |options| {
                options.capabilities = terminal_native_capabilities(scheme);
            },
            Some(mix_tui::theme::tokens_without_surfaces()),
        );
        let contents = squeeze(&draw_until(&mut view, &mut terminal, "概览"));
        assert!(contents.contains("成功"), "{contents}");
        assert_terminal_native(&terminal);
        // The old theme fills (muted pill, teal "成功" block) are gone.
        let buffer = terminal.backend().buffer();
        let success = buffer.content().iter().find(|cell| cell.symbol() == "功");
        let success = success.expect("成功 badge text");
        assert_eq!(success.bg, ratatui_core::style::Color::Reset);
        assert_eq!(success.fg, ratatui_core::style::Color::Green);
        // Opening the editor, its chooser and the toggle keeps the same
        // terminal-native colors (no card, toggle or highlight blocks).
        press(&mut view, "4");
        draw_until(&mut view, &mut terminal, "Harness");
        press(&mut view, "right");
        press(&mut view, "down");
        press(&mut view, "down");
        press(&mut view, "right");
        press(&mut view, "enter");
        draw_until(&mut view, &mut terminal, "编辑Harness");
        assert_terminal_native(&terminal);
        press(&mut view, "enter");
        draw_until(&mut view, &mut terminal, "选择 · 状态");
        assert_terminal_native(&terminal);
        press(&mut view, "escape");
        draw_until(&mut view, &mut terminal, "编辑Harness");
        assert_terminal_native(&terminal);
    }
}

fn selection_markers(
    terminal: &Terminal<TestBackend>,
) -> (
    Vec<(u16, u16, ratatui_core::style::Color)>,
    Vec<(u16, u16, ratatui_core::style::Color)>,
) {
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    let height = usize::from(buffer.area.height);
    let mut active = Vec::new();
    let mut parent = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let cell = &buffer.content()[y * width + x];
            match cell.symbol() {
                "▌" => active.push((x as u16, y as u16, cell.fg)),
                "›" => parent.push((x as u16, y as u16, cell.fg)),
                _ => {}
            }
        }
    }
    (active, parent)
}

fn row_style_signature(
    terminal: &Terminal<TestBackend>,
    y: usize,
    width: usize,
) -> Vec<(
    String,
    ratatui_core::style::Color,
    ratatui_core::style::Color,
    ratatui_core::style::Modifier,
)> {
    let buffer = terminal.backend().buffer();
    (0..width)
        .map(|x| {
            let cell = &buffer.content()[y * usize::from(buffer.area.width) + x];
            (cell.symbol().to_string(), cell.fg, cell.bg, cell.modifier)
        })
        .collect()
}

#[test]
fn selection_marks_only_active_pane_and_ancestors_with_distinct_styles() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface_custom(
        dir.path(),
        config(),
        |options| {
            options.capabilities =
                terminal_native_capabilities(nsh_core::platform::ColorScheme::Dark);
        },
        Some(mix_tui::theme::tokens_without_surfaces()),
    );
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "3");
    wait_until(&mut view, &mut terminal, "故障转移链");
    settle(&mut view, &mut terminal);
    let (active, parent) = selection_markers(&terminal);
    assert_eq!(active.len(), 1, "sidebar active marker: {active:?}");
    assert!(parent.is_empty(), "inactive panes marked rows: {parent:?}");
    let sidebar_x = active[0].0;

    // Selection markers are the durable pane indicator; focus status text is
    // transient and can be garbled by wide-glyph debris in the test buffer.
    let wait_markers = |view: &mut AppView,
                        terminal: &mut Terminal<TestBackend>,
                        active_count: usize,
                        parent_count: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            terminal
                .draw(|frame| view.render(frame, frame.area()))
                .unwrap();
            let (active, parent) = selection_markers(terminal);
            if active.len() == active_count && parent.len() == parent_count {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "markers did not reach active={active_count} parent={parent_count}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    press(&mut view, "right");
    wait_markers(&mut view, &mut terminal, 1, 1);
    let (active, parent) = selection_markers(&terminal);
    assert_eq!(active.len(), 1, "list active marker: {active:?}");
    assert_eq!(parent.len(), 1, "sidebar parent marker: {parent:?}");
    assert!(active[0].0 > parent[0].0, "list marker right of sidebar");
    assert_ne!(active[0].2, parent[0].2, "active and parent colors differ");
    let list_x = active[0].0;
    assert!(list_x > sidebar_x);

    press(&mut view, "right");
    wait_markers(&mut view, &mut terminal, 1, 2);
    let (active, parent) = selection_markers(&terminal);
    assert_eq!(active.len(), 1, "chain active marker: {active:?}");
    assert_eq!(
        parent.len(),
        2,
        "sidebar and list parent markers: {parent:?}"
    );
    assert!(active[0].0 > list_x);
    assert!(parent.iter().all(|cell| cell.0 < active[0].0));
    assert!(parent.iter().all(|cell| cell.2 != active[0].2));

    press(&mut view, "left");
    wait_markers(&mut view, &mut terminal, 1, 1);
    let (active, parent) = selection_markers(&terminal);
    assert_eq!(active.len(), 1, "list active marker: {active:?}");
    assert_eq!(parent.len(), 1, "sidebar parent marker: {parent:?}");
    assert_eq!(active[0].0, list_x);
    assert_eq!(parent[0].0, sidebar_x);
    assert_ne!(active[0].2, parent[0].2);

    press(&mut view, "left");
    wait_markers(&mut view, &mut terminal, 1, 0);
    let (active, parent) = selection_markers(&terminal);
    assert_eq!(active.len(), 1, "sidebar active marker: {active:?}");
    assert!(parent.is_empty(), "inactive list marked rows: {parent:?}");
    assert_eq!(active[0].0, sidebar_x);
}

#[test]
fn mouse_click_selects_rows_with_the_same_style_as_keyboard_navigation() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface_custom(
        dir.path(),
        config(),
        |options| {
            options.capabilities =
                terminal_native_capabilities(nsh_core::platform::ColorScheme::Dark);
        },
        Some(mix_tui::theme::tokens_without_surfaces()),
    );
    draw_until(&mut view, &mut terminal, "概览");
    let buffer = terminal.backend().buffer().clone();
    let mut target = None;
    for y in 0..u16::from(buffer.area.height) {
        for x in 0..30u16 {
            if buffer.content()[usize::from(y) * usize::from(buffer.area.width) + usize::from(x)]
                .symbol()
                == "日"
            {
                target = Some((x, y));
            }
        }
    }
    let (x, y) = target.expect("sidebar 日志 row");
    // Press without releasing: no pressed band is painted while the button
    // is held (`.active` + pressable rows used to draw one).
    let mut down = nsh_platform_tui::MouseInput::default();
    down.kind = nsh_platform_tui::MouseKind::Down(nsh_platform_tui::MouseButton::Left);
    down.column = x;
    down.row = y;
    view.handle(nsh_platform_tui::Input::Mouse(down));
    settle(&mut view, &mut terminal);
    assert_terminal_native(&terminal);
    let mut up = nsh_platform_tui::MouseInput::default();
    up.kind = nsh_platform_tui::MouseKind::Up(nsh_platform_tui::MouseButton::Left);
    up.column = x;
    up.row = y;
    view.handle(nsh_platform_tui::Input::Mouse(up));
    settle(&mut view, &mut terminal);
    wait_until(&mut view, &mut terminal, "请求日志");
    assert_terminal_native(&terminal);
    let mouse_row = row_style_signature(&terminal, y as usize, 22);
    assert!(
        mouse_row.iter().any(|cell| cell.0 == "▌"),
        "clicked row is selected: {mouse_row:?}"
    );
    // Leave and return with the keyboard keys (j/k): the selected row's
    // style must equal the mouse-clicked row's style cell for cell.
    press(&mut view, "up");
    draw_until(&mut view, &mut terminal, "概览");
    press(&mut view, "down");
    wait_until(&mut view, &mut terminal, "请求日志");
    let keyboard_row = row_style_signature(&terminal, y as usize, 22);
    assert_eq!(mouse_row, keyboard_row);
}

#[test]
fn mapped_model_targets_show_circuit_dots_for_each_state() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    // Inject circuit state straight into the gateway the app holds.
    let gateway = mix_tui::app::gateway_for_tests();
    let now = std::time::Instant::now();
    {
        let mut circuits = gateway.circuits.lock().unwrap();
        // opendesign/deepseek-v4.1-flash is open; commandcode is healthy.
        let open_key = mix_core::circuit::TargetKey::new(
            "deepseek-v4.1-flash",
            "opendesign",
            "deepseek-v4.1-flash",
        );
        for i in 0..4 {
            circuits.record_failure(
                &open_key,
                now - std::time::Duration::from_secs(10 - i),
                Some("boom".into()),
            );
        }
        let ok_key = mix_core::circuit::TargetKey::new(
            "deepseek-v4.1-flash",
            "commandcode",
            "deepseek/deepseek-v4.1-flash",
        );
        circuits.record_success(&ok_key, now);
    }
    // Mapped models page, detail panel: each target row carries a status dot
    // and its accessibility label names the circuit state.
    press(&mut view, "3");
    draw_until(&mut view, &mut terminal, "映射模型");
    press(&mut view, "right");
    draw_until(&mut view, &mut terminal, "故障转移链");
    press(&mut view, "right");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.clear().unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let grid = cells(&terminal);
        // Find the first target row and the dot in front of its provider name.
        let open_row = grid.iter().find(|line| {
            let text: String = line.concat();
            text.contains("1.") && text.contains("opendesign")
        });
        if let Some(row) = open_row {
            let start = row.iter().position(|cell| cell == "1.").unwrap_or(0);
            let dot = row[start..].iter().position(|cell| cell == "●");
            if dot.is_some() {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "target row never got a status dot: {grid:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn log_detail_marks_circuit_skips_apart_from_errors() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("MIX_LLM_PROXY_HOME", dir.path().join("data")) };
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home).unwrap();
    let store =
        mix_core::logstore::LogStore::open(&mix_core::config::Config::database_path()).unwrap();
    let writer = store.writer();
    writer.request(&mix_core::logstore::RequestRecord {
        request_id: "req-circuit-1".into(),
        started_at_ms: mix_core::logstore::now_ms(),
        protocol: mix_core::protocol::Protocol::Messages,
        external_model: "deepseek-v4.1-flash".into(),
        status_code: 503,
        attempts: 1,
        error_message: Some("all providers ... cooling down".into()),
        harness: Some("claude".into()),
        config_name: Some("default".into()),
        ..mix_core::logstore::RequestRecord::default()
    });
    writer.attempt(&mix_core::logstore::AttemptRecord {
        request_id: "req-circuit-1".into(),
        attempt: 1,
        provider: "opendesign".into(),
        model: "deepseek-v4.1-flash".into(),
        status_code: None,
        outcome: "circuit_open".into(),
        error_message: None,
        first_token_ms: None,
        duration_ms: 0,
        request_body: None,
        response_body: None,
    });
    writer.flush();
    drop(store);
    let (mut view, _rx, mut terminal) = surface(dir.path());
    draw_until(&mut view, &mut terminal, "概览");
    open_page(&mut view, &mut terminal, 4); // Logs
    press(&mut view, "right"); // page list
    draw_until(&mut view, &mut terminal, "暂停");
    press(&mut view, "enter");
    let raw = draw_until(&mut view, &mut terminal, "熔断跳过");
    let contents = squeeze(&raw);
    assert!(has(&contents, "熔断跳过"), "{contents}");
    assert!(
        contents.contains("未请求上游") || has(&contents, "未请求上游"),
        "{contents}"
    );
}

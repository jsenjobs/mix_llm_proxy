//! mix_llm_proxy terminal UI: an nsh component tree hosted on a ratatui surface.

use std::sync::Arc;
use std::time::Duration;

use nsh_platform_tui::{App, AppOptions, AppView, Root, RunEvent};
use ratatui_core::terminal::Terminal;
use ratatui_crossterm::CrosstermBackend;

pub mod app;
pub mod keys;
pub mod pages;
pub mod state;

use state::Gateway;

/// Run the UI until the user quits. Everything lives in the database.
pub fn run() -> anyhow::Result<()> {
    let home = mix_core::config::Config::home();
    std::fs::create_dir_all(&home)?;
    let connection = rusqlite::Connection::open(mix_core::config::Config::database_path())?;
    mix_core::config::init_settings(&connection)?;
    let config = mix_core::config::Config::load_db(&connection)?;
    drop(connection);
    let gateway = Gateway::start(config)?;
    run_surface(gateway)
}

fn run_surface(gateway: Gateway) -> anyhow::Result<()> {
    let gateway = Arc::new(gateway);
    let quit: app::QuitFlag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    app::install(gateway.clone(), quit.clone());
    let (wake_tx, wake_rx) = crossbeam_channel::unbounded::<()>();
    let mut options = AppOptions::default();
    options.wake = Some(Arc::new(move || {
        let _ = wake_tx.send(());
    }));
    options.cache = nsh_engine::CacheOptions::off();
    options.limits = nsh_engine::Limits::standalone();
    let mut view = AppView::new(options);
    view.load(App::Rust(Root::of::<app::App>()))?;

    let mut session = terminal::Session::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(std::io::BufWriter::new(std::io::stdout())))?;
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

/// Terminal session management: alternate screen + raw mode, restored on drop.
mod terminal {
    use std::io::Write;

    use nsh_platform_tui::RunEvent;
    use ratatui_crossterm::crossterm;

    pub struct Session {
        restored: bool,
    }

    impl Session {
        pub fn enter() -> std::io::Result<Session> {
            crossterm::terminal::enable_raw_mode()?;
            let mut stdout = std::io::stdout();
            crossterm::execute!(
                stdout,
                crossterm::terminal::EnterAlternateScreen,
                crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
                crossterm::event::EnableMouseCapture,
                crossterm::event::EnableBracketedPaste,
                crossterm::cursor::Hide
            )?;
            stdout.flush()?;
            Ok(Session { restored: false })
        }

        pub fn restore(&mut self) -> std::io::Result<()> {
            if self.restored {
                return Ok(());
            }
            self.restored = true;
            let mut stdout = std::io::stdout();
            crossterm::execute!(
                stdout,
                crossterm::event::DisableMouseCapture,
                crossterm::event::DisableBracketedPaste,
                crossterm::cursor::Show,
                crossterm::terminal::LeaveAlternateScreen
            )?;
            crossterm::terminal::disable_raw_mode()?;
            stdout.flush()
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            let _ = self.restore();
        }
    }

    /// Poll once for terminal input.
    pub fn poll_crossterm() -> std::io::Result<Option<crossterm::event::Event>> {
        use crossterm::event;
        if event::poll(std::time::Duration::from_millis(0))? {
            return Ok(Some(event::read()?));
        }
        Ok(None)
    }

    fn modifiers_of(mods: crossterm::event::KeyModifiers) -> nsh_platform_tui::Modifiers {
        use crossterm::event::KeyModifiers;
        let mut modifiers = nsh_platform_tui::Modifiers::default();
        modifiers.ctrl = mods.contains(KeyModifiers::CONTROL);
        modifiers.alt = mods.contains(KeyModifiers::ALT);
        modifiers.shift = mods.contains(KeyModifiers::SHIFT);
        modifiers.cmd = mods.contains(KeyModifiers::SUPER);
        modifiers
    }

    fn mouse_button(button: crossterm::event::MouseButton) -> nsh_platform_tui::MouseButton {
        use crossterm::event::MouseButton;
        match button {
            MouseButton::Left => nsh_platform_tui::MouseButton::Left,
            MouseButton::Middle => nsh_platform_tui::MouseButton::Middle,
            MouseButton::Right => nsh_platform_tui::MouseButton::Right,
        }
    }

    pub fn convert(event: crossterm::event::Event) -> RunEvent {
        use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

        match event {
            Event::Resize(..) => RunEvent::Redraw,
            Event::FocusGained => RunEvent::Input(nsh_platform_tui::Input::Focus(true)),
            Event::FocusLost => RunEvent::Input(nsh_platform_tui::Input::Focus(false)),
            Event::Paste(text) => RunEvent::Input(nsh_platform_tui::Input::Paste(text)),
            Event::Mouse(mouse) => {
                let mut input = nsh_platform_tui::MouseInput::default();
                input.column = mouse.column;
                input.row = mouse.row;
                input.modifiers = modifiers_of(mouse.modifiers);
                input.kind = match mouse.kind {
                    crossterm::event::MouseEventKind::Down(button) => {
                        nsh_platform_tui::MouseKind::Down(mouse_button(button))
                    }
                    crossterm::event::MouseEventKind::Up(button) => {
                        nsh_platform_tui::MouseKind::Up(mouse_button(button))
                    }
                    crossterm::event::MouseEventKind::Moved
                    | crossterm::event::MouseEventKind::Drag(_) => nsh_platform_tui::MouseKind::Move,
                    crossterm::event::MouseEventKind::ScrollUp => {
                        nsh_platform_tui::MouseKind::Wheel { x: 0, y: -1 }
                    }
                    crossterm::event::MouseEventKind::ScrollDown => {
                        nsh_platform_tui::MouseKind::Wheel { x: 0, y: 1 }
                    }
                    crossterm::event::MouseEventKind::ScrollLeft => {
                        nsh_platform_tui::MouseKind::Wheel { x: -1, y: 0 }
                    }
                    crossterm::event::MouseEventKind::ScrollRight => {
                        nsh_platform_tui::MouseKind::Wheel { x: 1, y: 0 }
                    }
                };
                RunEvent::Input(nsh_platform_tui::Input::Mouse(input))
            }
            Event::Key(key) => {
                let mut modifiers = modifiers_of(key.modifiers);
                let _ = KeyModifiers::NONE;
                let name = match key.code {
                    KeyCode::Char(c) => c.to_string(),
                    KeyCode::Enter => "enter".into(),
                    KeyCode::Tab => "tab".into(),
                    KeyCode::Backspace => "backspace".into(),
                    KeyCode::Esc => "escape".into(),
                    KeyCode::Up => "up".into(),
                    KeyCode::Down => "down".into(),
                    KeyCode::Left => "left".into(),
                    KeyCode::Right => "right".into(),
                    KeyCode::Home => "home".into(),
                    KeyCode::End => "end".into(),
                    KeyCode::PageUp => "pageup".into(),
                    KeyCode::PageDown => "pagedown".into(),
                    KeyCode::Delete => "delete".into(),
                    KeyCode::Insert => "insert".into(),
                    KeyCode::F(n) => format!("f{n}"),
                    _ => return RunEvent::Idle,
                };
                let release = matches!(key.kind, KeyEventKind::Release);
                if matches!(key.kind, KeyEventKind::Release) {
                    return RunEvent::Idle;
                }
                RunEvent::Input(nsh_platform_tui::Input::Key {
                    key: name,
                    modifiers,
                    release,
                })
            }
        }
    }
}

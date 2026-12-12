//! Terminal session management: alternate screen + raw mode, and the
//! startup capability probe (OSC 10/11 colors, keyboard protocol, DA1).
//!
//! nsh-platform-tui draws its surfaces as steps of the terminal's own
//! background color. Without that color it falls back to a bandless look —
//! no fills at all — so the probe here is what makes cards, badges and
//! selected rows visible in a real terminal.

use std::io::Write;
use std::time::{Duration, Instant};

use nsh_platform_tui::{ColorDepth, RunEvent, TerminalCapabilities};
use ratatui_crossterm::crossterm;

pub struct Session {
    restored: bool,
}

impl Session {
    pub fn enter() -> std::io::Result<Session> {
        crossterm::terminal::enable_raw_mode()?;
        crossterm::execute!(
            std::io::stdout(),
            crossterm::terminal::EnterAlternateScreen,
            crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
            crossterm::event::EnableMouseCapture,
            crossterm::event::EnableBracketedPaste,
            crossterm::cursor::Hide
        )?;
        std::io::stdout().flush()?;
        Ok(Session { restored: false })
    }

    pub fn restore(&mut self) -> std::io::Result<()> {
        if self.restored {
            return Ok(());
        }
        self.restored = true;
        crossterm::execute!(
            std::io::stdout(),
            crossterm::event::DisableMouseCapture,
            crossterm::event::DisableBracketedPaste,
            crossterm::cursor::Show,
            crossterm::terminal::LeaveAlternateScreen,
            crossterm::terminal::Clear(crossterm::terminal::ClearType::All)
        )?;
        crossterm::terminal::disable_raw_mode()?;
        std::io::stdout().flush()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

/// Ask the terminal for its default colors and color depth before the
/// alternate screen starts. Best effort: a terminal that does not answer
/// (or no tty at all) gets the conservative fallback.
pub fn capabilities() -> TerminalCapabilities {
    let mut capabilities = TerminalCapabilities::default();
    let mut colors = ColorDepth::default();
    let term = std::env::var("TERM").unwrap_or_default();
    let colorterm = std::env::var("COLORTERM").unwrap_or_default();
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    if no_color {
        colors = ColorDepth::Monochrome;
    } else if !(colorterm.eq_ignore_ascii_case("truecolor")
        || colorterm.eq_ignore_ascii_case("24bit"))
    {
        colors = if term.contains("256color") {
            ColorDepth::Ansi256
        } else if term.is_empty() {
            ColorDepth::TrueColor
        } else {
            ColorDepth::Ansi16
        };
    }
    capabilities.colors = colors;

    // Query OSC 10 (foreground), OSC 11 (background) and DA1 as the stop.
    let query = b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c";
    let Some(replies) = query_terminal(query, Duration::from_millis(300)) else {
        return capabilities;
    };
    let mut background = None;
    let mut foreground = None;
    let mut seen = 0;
    while let Some(rest) = replies.get(seen..) {
        let start = match rest.windows(2).position(|w| w == b"\x1b]") {
            Some(offset) => seen + offset + 2,
            None => break,
        };
        let body = match replies.get(start..) {
            Some(body) => body,
            None => break,
        };
        // OSC body ends with BEL or ST.
        let end = body
            .iter()
            .position(|&b| b == 0x07)
            .or_else(|| body.windows(2).position(|w| w == b"\x1b\\"));
        let Some(end) = end else { break };
        let text = String::from_utf8_lossy(&body[..end]).to_string();
        seen = start + end;
        let Some((kind, value)) = text.split_once(';') else {
            continue;
        };
        let rgb = parse_rgb(value);
        let Some(rgb) = rgb else { continue };
        match kind {
            "10" => foreground = Some(rgb),
            "11" => background = Some(rgb),
            _ => {}
        }
    }
    capabilities.foreground_color = foreground;
    capabilities.background_color = background;
    if let Some([r, g, b]) = background {
        // Relative luminance, dark below 40 %.
        let linear = |c: u8| {
            let c = f32::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let luminance = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
        capabilities.background = if luminance > 0.4 {
            nsh_core::platform::ColorScheme::Light
        } else {
            nsh_core::platform::ColorScheme::Dark
        };
    }
    capabilities
}

/// `rgb:RRRR/GGGG/BBBB` (1–4 hex digits per channel).
fn parse_rgb(value: &str) -> Option<[u8; 3]> {
    let channels = value
        .strip_prefix("rgb:")
        .or_else(|| value.strip_prefix("rgba:"))?;
    let mut out = [0u8; 3];
    let mut parts = channels.split('/');
    for slot in &mut out {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 4 || !part.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(part, 16).ok()?;
        let max = (1u32 << (4 * part.len())) - 1;
        *slot = ((v * 255 + max / 2) / max) as u8;
    }
    Some(out)
}

/// Write `query` and read raw answers until DA1 (`ESC [ ? … c`) or the
/// deadline. Reads stdin directly (not through crossterm's parser, which
/// would turn the escape sequences into key events); unix only.
#[cfg(unix)]
fn query_terminal(query: &[u8], timeout: Duration) -> Option<Vec<u8>> {
    use std::io::IsTerminal;
    use std::os::fd::AsRawFd;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return None;
    }
    crossterm::terminal::enable_raw_mode().ok()?;
    let mut out = std::io::stdout();
    out.write_all(query).ok()?;
    out.flush().ok()?;
    let deadline = Instant::now() + timeout;
    let fd = std::io::stdin().as_raw_fd();
    let mut replies = Vec::new();
    let mut chunk = [0u8; 512];
    // DA1 ends `CSI ? … c`: an escape, then `[?…` and a final `c`.
    let complete = |replies: &[u8]| {
        let mut index = 0;
        while let Some(found) = replies
            .get(index..)
            .and_then(|r| r.windows(3).position(|w| w == b"\x1b[?"))
        {
            let start = index + found + 3;
            let tail = &replies[start..];
            let end = tail.iter().position(|&b| b == b'c');
            if let Some(end) = end
                && tail[..end]
                    .iter()
                    .all(|&b| b.is_ascii_digit() || b == b';' || b == b':')
            {
                return true;
            }
            index = start;
        }
        false
    };
    let read = (|| -> std::io::Result<Vec<u8>> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || complete(&replies) {
                return Ok(replies);
            }
            let mut poll_fd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let wait = left.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
            // SAFETY: poll_fd is initialized and lives for this bounded wait.
            let ready = unsafe { libc::poll(&mut poll_fd, 1, wait) };
            if ready < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if ready == 0 {
                return Ok(replies);
            }
            // SAFETY: chunk is a live buffer of its full length.
            let n = unsafe { libc::read(fd, chunk.as_mut_ptr().cast(), chunk.len()) };
            if n > 0 {
                replies.extend_from_slice(&chunk[..n as usize]);
            } else if n == 0 {
                return Ok(replies);
            }
        }
    })();
    crossterm::terminal::disable_raw_mode().ok();
    read.ok().filter(|replies| !replies.is_empty())
}

#[cfg(not(unix))]
fn query_terminal(_query: &[u8], _timeout: Duration) -> Option<Vec<u8>> {
    None
}

/// Probe once at startup; kept out of the session so tests never query.
pub fn poll_crossterm() -> std::io::Result<Option<crossterm::event::Event>> {
    use crossterm::event;
    if event::poll(Duration::from_millis(0))? {
        return Ok(Some(event::read()?));
    }
    Ok(None)
}

fn modifiers_of(mods: crossterm::event::KeyModifiers) -> nsh_platform_tui::Modifiers {
    use crossterm::event::KeyModifiers;
    nsh_platform_tui::Modifiers {
        ctrl: mods.contains(KeyModifiers::CONTROL),
        alt: mods.contains(KeyModifiers::ALT),
        shift: mods.contains(KeyModifiers::SHIFT),
        cmd: mods.contains(KeyModifiers::SUPER),
    }
}

fn mouse_button(button: crossterm::event::MouseButton) -> nsh_platform_tui::MouseButton {
    match button {
        crossterm::event::MouseButton::Left => nsh_platform_tui::MouseButton::Left,
        crossterm::event::MouseButton::Right => nsh_platform_tui::MouseButton::Right,
        crossterm::event::MouseButton::Middle => nsh_platform_tui::MouseButton::Middle,
    }
}

pub fn convert(event: crossterm::event::Event) -> RunEvent {
    use crossterm::event::{Event, KeyCode};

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
            let modifiers = modifiers_of(key.modifiers);
            let name = match key.code {
                KeyCode::Char(c) => c.to_string(),
                KeyCode::Enter => "enter".into(),
                KeyCode::Tab => "tab".into(),
                KeyCode::BackTab => "shift+tab".into(),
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
            if matches!(key.kind, crossterm::event::KeyEventKind::Release) {
                return RunEvent::Idle;
            }
            RunEvent::Input(nsh_platform_tui::Input::Key {
                key: name,
                modifiers,
                release: false,
            })
        }
    }
}

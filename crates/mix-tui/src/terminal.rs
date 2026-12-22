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
    let term = std::env::var("TERM").unwrap_or_default();
    let colorterm = std::env::var("COLORTERM").unwrap_or_default();
    let term_program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    capabilities.colors = color_depth(&term, &colorterm, &term_program, no_color);
    let graphics_env = std::env::var("MIX_TUI_GRAPHICS").ok();
    capabilities.graphics = graphics_override(graphics_env.as_deref()).unwrap_or_else(|| {
        let multiplexer = std::env::var_os("TMUX").is_some_and(|v| !v.is_empty());
        if kitty_graphics(&term, &term_program, multiplexer) {
            nsh_platform_tui::Graphics::KittyPlaceholders
        } else {
            nsh_platform_tui::Graphics::Blocks
        }
    });

    // Query OSC 10 (foreground), OSC 11 (background), CSI 16 t (cell size)
    // and DA1 as the stop.
    let query = b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[16t\x1b[c";
    let Some(replies) = query_terminal(query, Duration::from_millis(300)) else {
        return capabilities;
    };
    capabilities.cell_pixels = parse_cell_pixels(&replies);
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

/// Strip the terminal's reported RGB default colors before handing the
/// capabilities to nsh. nsh derives its surface ramp (filled cards,
/// badges, selection bands) from those colors at draw time; when the same
/// session is shown by another client with a light appearance, or the
/// terminal theme switches while the TUI runs, those explicit dark fills
/// hide the terminal-default foreground. Keeping the detected depth and
/// light/dark scheme but dropping the colors makes nsh draw in its
/// terminal-native look: no explicit fills, ANSI accents and the terminal's
/// own foreground/background, so every viewer stays readable.
pub fn surface_capabilities(mut capabilities: TerminalCapabilities) -> TerminalCapabilities {
    capabilities.background_color = None;
    capabilities.foreground_color = None;
    // nsh lays images out in logical 8×16pt cells but renders them into
    // `cols * cell_width` × `rows * cell_height` pixels, scaling x and y
    // independently. A terminal whose reported cells have another aspect
    // (Rex on a phone reported 128×128) therefore stretches every logo.
    // Normalize to the logical 1:2 cell aspect, keeping the reported width
    // for resolution; the terminal then fits the undistorted picture into
    // its real cell grid.
    capabilities.cell_pixels = capabilities.cell_pixels.and_then(|size| {
        (size.width.0 > 0).then(|| {
            nsh_core::Size::new(
                size.width,
                nsh_core::geometry::DevicePixels(size.width.0.saturating_mul(2)),
            )
        })
    });
    capabilities
}

/// The terminal's color depth from its environment. Modern terminals
/// support at least 256 colors even when `TERM` carries no `256color`
/// suffix; only terminals known to be 16-color get the bandless look.
fn color_depth(term: &str, colorterm: &str, term_program: &str, no_color: bool) -> ColorDepth {
    if no_color {
        return ColorDepth::Monochrome;
    }
    if colorterm.eq_ignore_ascii_case("truecolor") || colorterm.eq_ignore_ascii_case("24bit") {
        return ColorDepth::TrueColor;
    }
    let term = term.to_ascii_lowercase();
    let known_truecolor = [
        "kitty",
        "ghostty",
        "wezterm",
        "alacritty",
        "foot",
        "contour",
    ]
    .iter()
    .any(|name| term.contains(name));
    let clearly_16 = term.contains("16color")
        || matches!(
            term.as_str(),
            "dumb" | "linux" | "vt100" | "vt102" | "vt220" | "ansi" | "cons25"
        );
    if term.is_empty() || known_truecolor {
        ColorDepth::TrueColor
    } else if clearly_16 {
        ColorDepth::Ansi16
    } else if term.contains("256color")
        || term.contains("direct")
        || !term_program.is_empty()
        || [
            "xterm", "screen", "tmux", "rxvt", "vte", "gnome", "konsole", "eterm", "st-", "st",
            "hyper", "warp", "tabby", "rio", "iterm",
        ]
        .iter()
        .any(|name| term == *name || term.starts_with(&format!("{name}-")))
    {
        ColorDepth::Ansi256
    } else {
        // Modern terminals almost all support 256 colors; assuming 16
        // colors turns nsh to its bandless look, which paints dark blocks
        // on light terminals.
        ColorDepth::Ansi256
    }
}

/// Whether harness logos may be drawn as images. nsh only keeps kitty
/// placeholders with 24-bit color; lower depths downgrade to blocks, which
/// omit icon-sized images, so the text icon remains the fallback there.
pub fn logos_enabled(capabilities: &TerminalCapabilities) -> bool {
    capabilities.graphics == nsh_platform_tui::Graphics::KittyPlaceholders
        && capabilities.colors == ColorDepth::TrueColor
}

/// Whether the terminal understands kitty graphics placeholders. Screen and
/// tmux drop them by default, where they show up as missing glyphs.
pub fn kitty_graphics(term: &str, term_program: &str, multiplexer: bool) -> bool {
    let term = term.to_ascii_lowercase();
    let term_program = term_program.to_ascii_lowercase();
    if multiplexer || term.starts_with("tmux") || term.starts_with("screen") {
        return false;
    }
    matches!(term_program.as_str(), "ghostty" | "rex" | "kitty")
        || term.contains("kitty")
        || term.contains("ghostty")
}

/// `MIX_TUI_GRAPHICS=kitty|blocks` overrides graphics detection.
fn graphics_override(value: Option<&str>) -> Option<nsh_platform_tui::Graphics> {
    match value? {
        "blocks" => Some(nsh_platform_tui::Graphics::Blocks),
        "kitty" => Some(nsh_platform_tui::Graphics::KittyPlaceholders),
        _ => None,
    }
}

/// Parse the `CSI 6 ; height ; width t` reply to the cell-size query `CSI 16 t`.
fn parse_cell_pixels(replies: &[u8]) -> Option<nsh_core::Size<nsh_core::geometry::DevicePixels>> {
    use nsh_core::geometry::DevicePixels;

    let mut rest = replies;
    while let Some(pos) = rest.windows(4).position(|w| w == b"\x1b[6;") {
        let after = &rest[pos + 4..];
        if let Some(end) = after.iter().position(|&b| b == b't')
            && let Ok(text) = std::str::from_utf8(&after[..end])
        {
            let mut parts = text.split(';');
            if let (Some(height), Some(width), None) = (parts.next(), parts.next(), parts.next())
                && let (Ok(height), Ok(width)) = (height.parse::<i32>(), width.parse::<i32>())
                && height > 0
                && width > 0
            {
                return Some(nsh_core::Size::new(
                    DevicePixels(width),
                    DevicePixels(height),
                ));
            }
        }
        rest = &rest[pos + 4..];
    }
    None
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
        alt_graph: false,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_capabilities_strip_only_reported_colors() {
        let mut caps = TerminalCapabilities::default();
        caps.background = nsh_core::platform::ColorScheme::Light;
        caps.colors = ColorDepth::TrueColor;
        caps.background_color = Some([250, 250, 250]);
        caps.foreground_color = Some([20, 20, 20]);
        let stripped = surface_capabilities(caps);
        assert_eq!(stripped.background, nsh_core::platform::ColorScheme::Light);
        assert_eq!(stripped.colors, ColorDepth::TrueColor);
        assert_eq!(stripped.background_color, None);
        assert_eq!(stripped.foreground_color, None);
    }

    #[test]
    fn surface_capabilities_normalizes_cell_pixels_to_the_point_aspect() {
        let cell_pixels = |width, height| {
            let mut caps = TerminalCapabilities::default();
            caps.cell_pixels = Some(nsh_core::Size::new(
                nsh_core::geometry::DevicePixels(width),
                nsh_core::geometry::DevicePixels(height),
            ));
            surface_capabilities(caps).cell_pixels
        };
        let square = cell_pixels(128, 128).unwrap();
        assert_eq!((square.width.0, square.height.0), (128, 256));
        let rex = cell_pixels(14, 32).unwrap();
        assert_eq!((rex.width.0, rex.height.0), (14, 28));
        assert!(cell_pixels(0, 0).is_none());
    }

    #[test]
    fn color_depth_assumes_256_colors_for_modern_terminals() {
        assert_eq!(
            color_depth("xterm-256color", "", "", false),
            ColorDepth::Ansi256
        );
        assert_eq!(color_depth("xterm", "", "", false), ColorDepth::Ansi256);
        assert_eq!(color_depth("", "", "", false), ColorDepth::TrueColor);
        assert_eq!(
            color_depth("xterm-256color", "truecolor", "", false),
            ColorDepth::TrueColor
        );
        assert_eq!(
            color_depth("xterm-kitty", "", "", false),
            ColorDepth::TrueColor
        );
        assert_eq!(
            color_depth("xterm-ghostty", "", "", false),
            ColorDepth::TrueColor
        );
        assert_eq!(
            color_depth("xterm-16color", "", "", false),
            ColorDepth::Ansi16
        );
        assert_eq!(color_depth("vt100", "", "", false), ColorDepth::Ansi16);
        assert_eq!(color_depth("dumb", "", "", false), ColorDepth::Ansi16);
        assert_eq!(color_depth("foot", "", "", false), ColorDepth::TrueColor);
        assert_eq!(color_depth("screen", "", "", false), ColorDepth::Ansi256);
        assert_eq!(
            color_depth("weird-term", "", "", false),
            ColorDepth::Ansi256
        );
        assert_eq!(
            color_depth("xterm-256color", "", "Apple_Terminal", false),
            ColorDepth::Ansi256
        );
        assert_eq!(
            color_depth("xterm-256color", "", "", true),
            ColorDepth::Monochrome
        );
    }

    #[test]
    fn kitty_graphics_detects_supported_terminals() {
        assert!(kitty_graphics("xterm-256color", "rex", false));
        assert!(kitty_graphics("xterm-ghostty", "", false));
        assert!(kitty_graphics("xterm-kitty", "", false));
        assert!(kitty_graphics("xterm-256color", "Ghostty", false));
        assert!(!kitty_graphics("xterm-256color", "", false));
        assert!(!kitty_graphics("xterm-256color", "rio", false));
        assert!(!kitty_graphics("tmux-256color", "ghostty", true));
        assert!(!kitty_graphics("screen.xterm-256color", "ghostty", false));
        assert!(!kitty_graphics("xterm-256color", "rex", true));
    }

    #[test]
    fn logos_require_kitty_placeholders_and_truecolor() {
        let mut caps = TerminalCapabilities::default();
        caps.graphics = nsh_platform_tui::Graphics::KittyPlaceholders;
        caps.colors = ColorDepth::TrueColor;
        assert!(logos_enabled(&caps));
        caps.colors = ColorDepth::Ansi256;
        assert!(!logos_enabled(&caps));
        caps.colors = ColorDepth::Monochrome;
        assert!(!logos_enabled(&caps));
        caps.colors = ColorDepth::TrueColor;
        caps.graphics = nsh_platform_tui::Graphics::Blocks;
        assert!(!logos_enabled(&caps));
    }

    #[test]
    fn cell_pixel_reply_is_parsed() {
        let size = parse_cell_pixels(b"\x1b[6;20;10t").unwrap();
        assert_eq!((size.width.0, size.height.0), (10, 20));
        assert!(parse_cell_pixels(b"\x1b[?1;2c").is_none());
    }

    #[test]
    fn graphics_override_reads_both_modes() {
        assert_eq!(
            graphics_override(Some("blocks")),
            Some(nsh_platform_tui::Graphics::Blocks)
        );
        assert_eq!(
            graphics_override(Some("kitty")),
            Some(nsh_platform_tui::Graphics::KittyPlaceholders)
        );
        assert_eq!(graphics_override(Some("bogus")), None);
        assert_eq!(graphics_override(None), None);
    }
}

//! The terminal: keyboard modes, size, and drawing a frame or finished output.

use std::time::Instant;

use crossterm::event::{KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use crossterm::{execute, terminal};

use crate::app::screen_state::App;
use crate::render::Style;
use crate::tty::frontend_screen::Screen;
use crate::views::frontend_view as view;

/// Switch on the keyboard modes the screen needs: raw keys, bracketed paste, and the
/// keyboard protocol that reports Shift-Enter apart from Enter (terminals that do not know it
/// ignore the request).
pub(in crate::app) fn keys_on() -> std::io::Result<()> {
    terminal::enable_raw_mode()?;
    let setup = || -> std::io::Result<()> {
        let mut out = std::io::stdout();
        if FULLSCREEN.load(std::sync::atomic::Ordering::SeqCst) {
            use std::io::Write;
            out.write_all(crate::tty::frontend_screen::FULL_ON.as_bytes())?;
            out.write_all(b"\x1b[2J")?;
            out.flush()?;
            crate::tty::terminal_guard::note_alt_screen(true);
        }
        execute!(out, crossterm::event::EnableBracketedPaste)?;
        if term_env().keyboard_protocol() {
            execute!(out, PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
            crate::tty::terminal_guard::note_keyboard_protocol(true);
        }
        crate::tty::terminal_guard::note_front_keys(true);
        Ok(())
    };
    if let Err(err) = setup() {
        keys_off();
        return Err(err);
    }
    Ok(())
}

pub(super) fn term_env() -> crate::tty::terminal_environment::TermEnv {
    crate::tty::terminal_environment::detect(&|name| std::env::var(name).ok())
}

/// Put the keyboard back as a command or the shell expects it.
pub(in crate::app) fn keys_off() {
    let mut out = std::io::stdout();
    if FULLSCREEN.load(std::sync::atomic::Ordering::SeqCst) {
        use std::io::Write;
        let _ = out.write_all(crate::tty::terminal_guard::LEAVE_ALT_SCREEN);
        let _ = out.flush();
        crate::tty::terminal_guard::note_alt_screen(false);
    }
    if crate::tty::terminal_guard::note_keyboard_protocol(false) {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(out, crossterm::event::DisableBracketedPaste);
    let _ = terminal::disable_raw_mode();
    crate::tty::terminal_guard::note_front_keys(false);
}

/// Turns the keyboard modes off when dropped, on every way out of the loop.
pub(super) struct KeyModes;

impl Drop for KeyModes {
    fn drop(&mut self) {
        keys_off();
    }
}

pub(super) fn width() -> usize {
    terminal::size().map(|(w, _)| usize::from(w)).unwrap_or_else(|_| crate::tty::terminal_guard::width())
}

/// The full-screen layout is on: the app keeps the conversation and draws the whole terminal
/// (alternate screen, chat pane, input box, side panel or strips).
pub(super) use crate::console::front::FULL_SCREEN as FULLSCREEN;

/// Full screen on a terminal, unless `JEV_INLINE=1` asks for the conversation to go into the
/// terminal's own scrollback instead.
pub(super) fn fullscreen_wanted() -> bool {
    use std::io::IsTerminal;
    std::io::stdout().is_terminal()
        && kael_shared::infrastructure::env_file::lookup("JEV_INLINE").is_none_or(|v| v.is_empty() || v == "0")
}

/// Terminal columns and rows.
fn size() -> (usize, usize) {
    terminal::size().map(|(w, h)| (usize::from(w), usize::from(h))).unwrap_or_else(|_| (crate::tty::terminal_guard::width(), 24))
}

/// The columns text is laid out in: the chat pane when the side panel has its own column.
pub(super) fn text_width(app: &App) -> usize {
    let cols = size().0;
    if app.fullscreen {
        view::chat_width(cols)
    } else {
        cols
    }
}

/// What the screen shows now.
fn frame(app: &mut App, style: Style) -> view::Frame {
    let (cols, rows) = size();
    let now = Instant::now();
    app.cols = cols;
    app.observe(now);
    crate::app::panel_mod::feed(app, cols, rows, style);
    if app.fullscreen {
        crate::tty::terminal_guard::set_width_cap(Some(text_width(app).min(view::sheet_room(cols))));
        let (mut frame, pane) = view::render_full(app, cols, rows, now, style);
        app.pane_rows = pane;
        if let Some(sheet) = app.sheet.as_mut() {
            sheet.page = view::sheet_page(sheet, rows);
            sheet.scroll = sheet.scroll.min(sheet.max_scroll());
        }
        app.screen_rows.clone_from(&frame.rows);
        app.set_screen_panes(&frame.panes);
        app.question_drawn(frame.question);
        if let Some(sel) = &app.selection {
            crate::views::screen_selection::highlight(&mut frame.rows, sel);
        }
        frame
    } else {
        view::render_within(app, cols, rows, now, style)
    }
}

pub(super) fn draw(screen: &mut Screen<std::io::Stdout>, app: &mut App, style: Style) {
    let f = frame(app, style);
    if app.fullscreen {
        screen.draw_full(&f);
    } else {
        screen.draw(&f);
    }
}

/// Finished output: into the conversation, or above the live area inline. A line wider than
/// the text column is broken between words here, so neither the terminal (inline) nor the
/// chat pane (full screen) cuts it mid-word.
pub(super) fn show(screen: &mut Screen<std::io::Stdout>, app: &mut App, text: &str, style: Style) {
    if app.suspended && !app.fullscreen {
        app.held_back.push(text.to_string());
        return;
    }
    let width = text_width(app);
    let text = &text.split('\n').flat_map(|line| crate::render::wrap_styled(line, width)).collect::<Vec<_>>().join("\n");
    if app.fullscreen {
        app.show_at(text, Instant::now());
    } else {
        let f = frame(app, style);
        screen.print_above(text, &f);
    }
}

/// A collapsible section: folded/expandable in the full-screen transcript, plain output inline.
pub(super) fn show_collapsible(
    screen: &mut Screen<std::io::Stdout>,
    app: &mut App,
    summary: &str,
    body: &str,
    collapsed: bool,
    style: Style,
) {
    let body = body.strip_suffix('\n').unwrap_or(body);
    if !app.fullscreen {
        show(screen, app, body, style);
        return;
    }
    let body = match body.strip_prefix('\n') {
        Some(rest) => {
            app.show_at("", Instant::now());
            rest
        }
        None => body,
    };
    let width = text_width(app);
    let wrapped = body.split('\n').flat_map(|line| crate::render::wrap_styled(line, width)).collect::<Vec<_>>().join("\n");
    app.show_collapsible(summary, &wrapped, collapsed);
}

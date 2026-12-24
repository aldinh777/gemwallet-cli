#[cfg(test)]
mod app_tests;
mod clipboard;
mod qr;
mod ui;

use std::io::{self, Stdout, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::event::{self, KeyCode, KeyModifiers};
use crossterm::event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, EventStream, KeyEventKind, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use crossterm::execute;
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement};
use futures::StreamExt;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use zeroize::Zeroizing;

use wallet_session::app::{self, Tab};
use wallet_session::storage::LocalStore;
use wallet_session::{debug_log, open_app};

static KEYBOARD_ENHANCEMENT_ENABLED: AtomicBool = AtomicBool::new(false);

struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let enhancement = matches!(supports_keyboard_enhancement(), Ok(true));
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)?;
        if enhancement {
            execute!(stdout, PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
            KEYBOARD_ENHANCEMENT_ENABLED.store(true, Ordering::Relaxed);
        }
        let backend = CrosstermBackend::new(stdout);
        let terminal = Terminal::new(backend)?;
        Ok(Self { terminal })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if KEYBOARD_ENHANCEMENT_ENABLED.swap(false, Ordering::Relaxed) {
            let _ = execute!(self.terminal.backend_mut(), PopKeyboardEnhancementFlags);
        }
        let _ = disable_raw_mode();
        let _ = execute!(self.terminal.backend_mut(), DisableMouseCapture, DisableBracketedPaste, LeaveAlternateScreen);
        let _ = self.terminal.show_cursor();
    }
}

fn terminal_input(key: event::KeyEvent) -> Option<wallet_session::input::Input> {
    use wallet_session::input::{Command, Input, Modifiers};
    let code = match key.code {
        KeyCode::Enter => Command::Submit,
        KeyCode::Esc => Command::Back,
        KeyCode::Backspace => Command::Erase,
        KeyCode::Tab => Command::NextField,
        KeyCode::BackTab => Command::PreviousField,
        KeyCode::Up => Command::Up,
        KeyCode::Down => Command::Down,
        KeyCode::Left => Command::Left,
        KeyCode::Right => Command::Right,
        KeyCode::PageUp => Command::PageUp,
        KeyCode::PageDown => Command::PageDown,
        KeyCode::Home => Command::First,
        KeyCode::End => Command::Last,
        KeyCode::Char(c) => Command::Character(c),
        KeyCode::F(n) => Command::Function(n),
        _ => return None,
    };
    let mut modifiers = Modifiers::NONE;
    for (source, target) in [(KeyModifiers::SHIFT, Modifiers::SHIFT), (KeyModifiers::ALT, Modifiers::ALT), (KeyModifiers::CONTROL, Modifiers::CONTROL)] {
        if key.modifiers.contains(source) {
            modifiers.insert(target);
        }
    }
    if !(key.modifiers - (KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CONTROL)).is_empty() {
        modifiers.insert(Modifiers::OTHER);
    }
    Some(Input::new(code, modifiers))
}

pub fn prompt(label: &str) -> io::Result<Zeroizing<String>> {
    eprint!("{label}: ");
    enable_raw_mode()?;
    let result = (|| {
        let mut password = Zeroizing::new(String::new());
        loop {
            let Event::Key(key) = event::read()? else { continue };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            match key.code {
                KeyCode::Enter if !password.is_empty() => return Ok(password),
                KeyCode::Esc => return Err(io::Error::other("Cancelled")),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return Err(io::Error::other("Cancelled")),
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => password.push(ch),
                KeyCode::Backspace => {
                    password.pop();
                }
                _ => {}
            }
        }
    })();
    disable_raw_mode()?;
    eprintln!();
    result
}

pub async fn run(store: Arc<LocalStore>) -> io::Result<()> {
    let mut requests = (std::env::var("DEBUG").as_deref() == Ok("1")).then(debug_log::request_logs);
    let (mut app, mut event_rx) = open_app(store, true).await?;
    app.debug_log.enabled = requests.is_some();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if KEYBOARD_ENHANCEMENT_ENABLED.swap(false, Ordering::Relaxed) {
            let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
        }
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste, LeaveAlternateScreen);
        default_hook(info);
    }));

    let mut guard = TerminalGuard::enter()?;
    let mut reader = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(250));

    let mut mouse_capture = false;
    loop {
        app.lock_if_remembered_unlock_expired();
        let wants_mouse = matches!(app.tab, Tab::Statistics | Tab::Debug) || matches!(&app.modal, Some(app::Modal::ExportSecretReveal { .. }));
        if wants_mouse != mouse_capture {
            let result = if wants_mouse { execute!(io::stdout(), EnableMouseCapture) } else { execute!(io::stdout(), DisableMouseCapture) };
            if result.is_ok() {
                mouse_capture = wants_mouse;
            }
        }
        app.copy_requested_secret(clipboard::copy_secret);
        if let Some(value) = app.pending_copy.take() {
            let osc52 = qr::osc52_sequence(&value);
            let _ = write!(io::stdout(), "{osc52}");
            let _ = io::stdout().flush();
        }

        if let Some(requests) = &mut requests {
            while let Ok(entry) = requests.try_recv() {
                app.debug_log.push(entry);
            }
        }
        guard.terminal.draw(|frame| ui::render(frame, &mut app))?;

        if app.should_quit {
            break;
        }

        tokio::select! {
            maybe_event = reader.next() => {
                match maybe_event {
                    Some(Ok(Event::Key(key))) if key.kind != KeyEventKind::Release => if let Some(input)=terminal_input(key) { app.handle_input(input) },
                    Some(Ok(Event::Mouse(mouse))) if mouse_capture => ui::handle_mouse(&mut app, mouse),
                    Some(Ok(Event::Paste(text))) => app.handle_paste(&zeroize::Zeroizing::new(text)),
                    Some(Ok(Event::Resize(_, _))) => {}
                    Some(Err(_)) | None => break,
                    _ => {}
                }
            }
            Some(bg) = event_rx.recv() => {
                app.lock_if_remembered_unlock_expired();
                app.handle_background(bg);
            }
            _ = tick.tick() => {
                app.on_tick();
            }
        }
    }
    Ok(())
}

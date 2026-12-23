mod app;
mod backup;
mod clipboard;
mod contacts;
mod contract;
mod debug_log;
mod display_currency;
mod message;
mod network;
mod qr;
mod rekey;
mod statistics;
mod storage;
mod swap;
mod ui;
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(windows, path = "unlock_cache_windows.rs")]
mod unlock_cache;
mod wallet_service;

use std::io::{self, Stdout, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, EventStream, KeyEventKind, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use crossterm::execute;
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement};
use futures::StreamExt;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;

use crate::app::{App, Tab};
use crate::network::WalletNetwork;
use crate::storage::LocalStore;
use crate::wallet_service::WalletService;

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

struct Options {
    serve: bool,
    data_dir: Option<PathBuf>,
    backup: Option<(PathBuf, bool)>,
}

fn parse_options(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut serve = false;
    let mut backup = None;
    let mut data_dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--serve" => {
                if serve {
                    return Err("Choose one listener".into());
                }
                serve = true;
            }
            "-b" | "--backup" | "-r" | "--restore" => {
                if backup.is_some() {
                    return Err("Choose one backup operation".into());
                }
                let path = args.next().ok_or_else(|| format!("{arg} requires a file"))?;
                backup = Some((PathBuf::from(path), matches!(arg.as_str(), "-r" | "--restore")));
            }
            "-d" | "--data-dir" => {
                let value = args.next().ok_or_else(|| format!("{arg} requires a path"))?;
                data_dir = Some(PathBuf::from(value));
            }
            "--help" | "-h" => {
                println!(
                    "Gem Wallet TUI\n\nUsage: {} [--data-dir PATH] [--backup FILE | --restore FILE | --serve]\n\n\
                     Options:\n  -d, --data-dir PATH  Use this wallet directory\n  -b, --backup FILE    Create an encrypted backup\n  -r, --restore FILE   Restore an encrypted backup\n  --serve              Serve on port 8443 (local HTTP, remote HTTPS, no browser sign-in)\n  -h, --help           Show help",
                    env!("CARGO_BIN_NAME")
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if serve && backup.is_some() {
        return Err("Cannot combine browser access and backups".into());
    }
    Ok(Options { data_dir, backup, serve })
}

async fn open_app(store: Arc<LocalStore>, remember_allowed: bool) -> (App, mpsc::UnboundedReceiver<app::BackgroundEvent>) {
    let wallet_service = match WalletService::open(store.clone(), remember_allowed) {
        Ok(service) => Arc::new(service),
        Err(error) => {
            eprintln!("failed to initialize keystore: {error}");
            std::process::exit(1);
        }
    };
    let network = Arc::new(WalletNetwork::new(store.clone()));
    network.seed_default_public_nodes().await;

    let (event_tx, event_rx) = mpsc::unbounded_channel();
    let mut app = App::new(store, wallet_service, network, event_tx);
    if let Ok(value) = std::env::var("GEMWALLET_REFRESH_SECONDS") {
        app.refresh_seconds = value.parse::<u32>().ok().filter(|n| *n >= 30).unwrap_or(0);
    }
    (app, event_rx)
}

#[tokio::main]
async fn main() {
    let Options { data_dir, backup, serve } = match parse_options(std::env::args().skip(1)) {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(2);
        }
    };

    if let Some((file, import)) = backup {
        if let Err(error) = backup::run(data_dir, &file, import) {
            eprintln!("error: {error}");
            std::process::exit(1);
        }
        println!("{}", if import { "Wallet archive restored" } else { "Encrypted backup created" });
        return;
    }
    let store = match LocalStore::open_exclusive(data_dir) {
        Ok(store) => Arc::new(store),
        Err(error) => {
            eprintln!("failed to initialize local store: {error}");
            std::process::exit(1);
        }
    };
    if serve {
        let result = web::serve(store.data_dir().join("token-icons"), |session| async {
            let (mut app, events) = open_app(store.clone(), false).await;
            let result = session.run(&mut app, events).await;
            app.wallet_service.clear_session();
            result
        })
        .await;
        if let Err(error) = result {
            eprintln!("browser listener failed: {error}");
            std::process::exit(1);
        }
        return;
    }

    let mut requests = (std::env::var("DEBUG").as_deref() == Ok("1")).then(debug_log::request_logs);
    let (mut app, mut event_rx) = open_app(store, true).await;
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

    let mut guard = match TerminalGuard::enter() {
        Ok(guard) => guard,
        Err(error) => {
            eprintln!("failed to initialize terminal: {error}");
            std::process::exit(1);
        }
    };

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
        if let Some(osc52) = app.pending_osc52.take() {
            let _ = write!(io::stdout(), "{osc52}");
            let _ = io::stdout().flush();
        }

        if let Some(requests) = &mut requests {
            while let Ok(entry) = requests.try_recv() {
                app.debug_log.push(entry);
            }
        }
        if let Err(error) = guard.terminal.draw(|frame| ui::render(frame, &mut app)) {
            eprintln!("render error: {error}");
            break;
        }

        if app.should_quit {
            break;
        }

        tokio::select! {
            maybe_event = reader.next() => {
                match maybe_event {
                    Some(Ok(Event::Key(key))) if key.kind != KeyEventKind::Release => app.handle_key(key),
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
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn browser_accepts_a_wallet_directory_but_excludes_backup_operations() {
        let parse = |args: &str| parse_options(args.split_whitespace().map(String::from));
        let options = parse("--serve -d test").unwrap();
        assert!(options.serve);
        assert!(parse("--serve --serve").is_err());
        assert_eq!(options.data_dir, Some(PathBuf::from("test")));
        assert!(parse("-b file --serve").is_err());
    }

    #[test]
    fn short_and_long_wallet_options() {
        for (dir, operation, restore) in [("-d", "-b", false), ("--data-dir", "-r", true), ("-d", "--restore", true), ("--data-dir", "--backup", false)] {
            let options = parse_options([operation, "wallet.gwb", dir, "wallets"].into_iter().map(String::from)).unwrap();
            assert_eq!(options.data_dir, Some(PathBuf::from("wallets")));
            assert_eq!(options.backup, Some((PathBuf::from("wallet.gwb"), restore)));
        }
        assert!(parse_options(["-b", "one", "--restore", "two"].into_iter().map(String::from)).is_err());
    }
}

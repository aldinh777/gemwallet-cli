use std::path::PathBuf;
use std::sync::Arc;

use wallet_session::{backup, storage::LocalStore};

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
                let path = args
                    .next()
                    .ok_or_else(|| format!("{arg} requires a file"))?;
                backup = Some((
                    PathBuf::from(path),
                    matches!(arg.as_str(), "-r" | "--restore"),
                ));
            }
            "-d" | "--data-dir" => {
                let value = args
                    .next()
                    .ok_or_else(|| format!("{arg} requires a path"))?;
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
    Ok(Options {
        data_dir,
        backup,
        serve,
    })
}

#[tokio::main]
async fn main() {
    let Options {
        data_dir,
        backup,
        serve,
    } = match parse_options(std::env::args().skip(1)) {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(2);
        }
    };

    if let Some((file, import)) = backup {
        if let Err(error) = backup::run(data_dir, &file, import, gw_tui::prompt) {
            eprintln!("error: {error}");
            std::process::exit(1);
        }
        println!(
            "{}",
            if import {
                "Wallet archive restored"
            } else {
                "Encrypted backup created"
            }
        );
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
        if let Err(error) = gw_web::serve_wallet(store).await {
            eprintln!("browser listener failed: {error}");
            std::process::exit(1);
        }
    } else if let Err(error) = gw_tui::run(store).await {
        eprintln!("terminal error: {error}");
        std::process::exit(1);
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
        for (dir, operation, restore) in [
            ("-d", "-b", false),
            ("--data-dir", "-r", true),
            ("-d", "--restore", true),
            ("--data-dir", "--backup", false),
        ] {
            let options = parse_options(
                [operation, "wallet.gwb", dir, "wallets"]
                    .into_iter()
                    .map(String::from),
            )
            .unwrap();
            assert_eq!(options.data_dir, Some(PathBuf::from("wallets")));
            assert_eq!(options.backup, Some((PathBuf::from("wallet.gwb"), restore)));
        }
        assert!(
            parse_options(
                ["-b", "one", "--restore", "two"]
                    .into_iter()
                    .map(String::from)
            )
            .is_err()
        );
    }
}

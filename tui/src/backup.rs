use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use gem_keystore::{FileKeystore, Keystore, KeystoreId};
use primitives::WalletType;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::storage::{LocalState, LocalStore};

const LIMIT: u64 = 128 * 1024 * 1024;
type Files = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
struct Archive {
    state: String,
    keys: Files,
    passphrases: Files,
}

fn read(path: &Path) -> io::Result<Zeroizing<Vec<u8>>> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::other("Expected regular file"));
    }
    let mut data = Zeroizing::default();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(io::Error::other("Backup exceeds 128 MiB"));
    }
    Ok(data)
}

fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut options = File::options();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

fn collect(dir: &Path, password: &[u8]) -> io::Result<Files> {
    let vault = FileKeystore::open(dir.into()).map_err(io::Error::other)?;
    let mut files = Files::new();
    for entry in vault.list().map_err(io::Error::other)? {
        let id = entry.map_err(|_| io::Error::other("Unreadable keystore entry"))?.keystore_id;
        vault.verify(&id, password).map_err(|_| io::Error::other("Wrong password or damaged keystore"))?;
        let data = fs::read_to_string(dir.join(format!("{id}.json")))?;
        files.insert(id, data);
    }
    Ok(files)
}

fn check_wallets(archive: &Archive) -> io::Result<()> {
    let state: LocalState = serde_json::from_str(&archive.state).map_err(io::Error::other)?;
    for wallet in state.wallets.iter().filter(|w| w.wallet_type != WalletType::View) {
        let id = KeystoreId::from_wallet_id(&wallet.id.id());
        if !archive.keys.contains_key(id.as_str()) {
            return Err(io::Error::other("Missing wallet key"));
        }
    }
    if state.wallets.is_empty() {
        return Err(io::Error::other("No wallets to back up"));
    }
    Ok(())
}

fn export(store: &LocalStore, destination: &Path, password: &[u8]) -> io::Result<()> {
    let archive = Archive {
        keys: collect(store.keystore_dir(), password)?,
        passphrases: collect(store.bip39_keystore_dir(), password)?,
        state: fs::read_to_string(store.data_dir().join("state.json"))?,
    };
    check_wallets(&archive)?;
    let data = Zeroizing::new(serde_json::to_vec(&archive).map_err(io::Error::other)?);
    if data.len() as u64 + 128 > LIMIT {
        return Err(io::Error::other("Backup exceeds 128 MiB"));
    }
    let encrypted = gem_keystore::encrypt_backup(password, data).map_err(io::Error::other)?;
    write(destination, &encrypted)
}

fn restore(source: &Path, destination: &Path, password: &[u8]) -> io::Result<()> {
    if destination.try_exists()? {
        return Err(io::Error::other("Restore needs a new directory"));
    }
    let decrypted = gem_keystore::decrypt_backup(password, &read(source)?).map_err(|_| io::Error::other("Wrong password or damaged backup"))?;
    let archive: Archive = serde_json::from_slice(&decrypted).map_err(io::Error::other)?;
    check_wallets(&archive)?;
    let stage = destination.with_file_name(format!(".gw-restore-{}", gem_uuid::v4()));
    fs::create_dir(&stage)?;
    let install = || -> io::Result<()> {
        let store = LocalStore::open_exclusive(Some(stage.clone())).map_err(io::Error::other)?;
        for (dir, files) in [(store.keystore_dir(), &archive.keys), (store.bip39_keystore_dir(), &archive.passphrases)] {
            for (id, data) in files {
                if id.len() != 36 || !id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') || KeystoreId::parse(id).is_err() {
                    return Err(io::Error::other("Invalid key id"));
                }
                write(&dir.join(format!("{id}.json")), data.as_bytes())?;
            }
            if &collect(dir, password)? != files {
                return Err(io::Error::other("Incomplete keystore"));
            }
            #[cfg(unix)]
            File::open(dir)?.sync_all()?;
        }
        write(&stage.join("state.json"), archive.state.as_bytes())?;
        drop(store);
        LocalStore::open_exclusive(Some(stage.clone())).map_err(io::Error::other)?;
        #[cfg(unix)]
        File::open(&stage)?.sync_all()?;
        if destination.try_exists()? {
            return Err(io::Error::other("Destination already exists"));
        }
        fs::rename(&stage, destination)
    };
    if let Err(error) = install() {
        fs::remove_dir_all(&stage)?;
        return Err(error);
    }
    Ok(())
}

fn prompt(label: &str) -> io::Result<Zeroizing<String>> {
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

pub fn run(data_dir: Option<std::path::PathBuf>, file: &Path, import: bool) -> io::Result<()> {
    if import {
        let destination = data_dir.ok_or_else(|| io::Error::other("Specify a new --data-dir for restore"))?;
        let password = prompt("Password at backup time")?;
        restore(file, &destination, password.as_bytes())
    } else {
        let store = LocalStore::open_exclusive(data_dir).map_err(io::Error::other)?;
        crate::rekey::recover(&store).map_err(io::Error::other)?;
        let password = prompt(if store.has_keys() { "Wallet password" } else { "New backup password" })?;
        if !store.has_keys() && (password.len() < 6 || password != prompt("Confirm backup password")?) {
            return Err(io::Error::other("Use a matching password of at least six characters"));
        }
        export(&store, file, password.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallet_service::WalletService;
    use std::sync::Arc;
    #[test]
    fn encrypted_restore_preserves_account_and_passphrase() {
        let root = std::env::temp_dir().join(gem_uuid::v4());
        let store = Arc::new(LocalStore::open_exclusive(Some(root.join("original"))).unwrap());
        let service = WalletService::new(store.clone()).unwrap();
        let password = Zeroizing::new("backup-test".to_string());
        let wallet = service
            .create_wallet("Backup".into(), service.generate_mnemonic(12).unwrap(), Zeroizing::new("optional".into()), Some(password.clone()))
            .unwrap();
        let file = root.join("archive");
        export(&store, &file, password.as_bytes()).unwrap();
        assert!(export(&store, &file, password.as_bytes()).is_err());
        let destination = root.join("restored");
        assert!(restore(&file, &destination, b"wrong").is_err());
        assert!(!destination.exists());
        restore(&file, &destination, password.as_bytes()).unwrap();
        assert!(restore(&file, &destination, password.as_bytes()).is_err());
        let recovered = Arc::new(LocalStore::open_exclusive(Some(destination)).unwrap());
        let restored = recovered.current_wallet().unwrap();
        assert_eq!(wallet.accounts, restored.accounts);
        let service = WalletService::new(recovered).unwrap();
        let secret = service.export_secret(&restored, password).unwrap();
        assert!(secret.bip39_passphrase.is_some());
        fs::remove_dir_all(root).unwrap();
    }
}

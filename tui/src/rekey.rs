use std::fs::{self, File};
use std::path::Path;

use gem_keystore::{FileKeystore, Keystore};

use crate::storage::LocalStore;

fn sync_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    Ok(())
}

fn targets(store: &LocalStore) -> [(&'static str, &Path); 2] {
    [("main", store.keystore_dir()), ("passphrases", store.bip39_keystore_dir())]
}

fn publish(store: &LocalStore) -> std::io::Result<()> {
    let pending = store.data_dir().join(".rekey.pending");
    if !pending.try_exists()? {
        return Ok(());
    }
    for (name, live) in targets(store) {
        let staged = pending.join(name);
        if staged.try_exists()? {
            for file in fs::read_dir(&staged)? {
                let file = file?;
                if !file.file_type()?.is_file() || file.path().extension().is_none_or(|ext| ext != "json") {
                    return Err(std::io::Error::other("Unexpected staged keystore entry"));
                }
                fs::rename(file.path(), live.join(file.file_name()))?;
            }
            sync_dir(live)?;
            fs::remove_dir(staged)?;
        }
    }
    fs::remove_dir(pending)?;
    sync_dir(store.data_dir())
}

pub fn recover(store: &LocalStore) -> Result<(), String> {
    publish(store).map_err(|e| format!("Cannot finish password change: {e}"))?;
    let building = store.data_dir().join(".rekey.building");
    if building.try_exists().map_err(|e| e.to_string())? {
        fs::remove_dir_all(building).map_err(|e| format!("Cannot discard unfinished password change: {e}"))?;
    }
    Ok(())
}

pub fn change(store: &LocalStore, ids: &[String], old: &[u8], new: &[u8]) -> Result<(), String> {
    let building = store.data_dir().join(".rekey.building");
    let pending = store.data_dir().join(".rekey.pending");
    fs::create_dir(&building).map_err(|e| e.to_string())?;
    let stage = || -> Result<(), String> {
        for (name, live) in targets(store) {
            let dir = building.join(name);
            let staged = FileKeystore::open(dir.clone()).map_err(|e| e.to_string())?;
            let original = FileKeystore::open(live.to_owned()).map_err(|e| e.to_string())?;
            for id in ids {
                if original.get_meta(id).map_err(|e| e.to_string())?.is_none() {
                    if name == "main" {
                        return Err("Missing wallet key".into());
                    }
                    continue;
                }
                let file = format!("{id}.json");
                fs::copy(live.join(&file), dir.join(&file)).map_err(|e| e.to_string())?;
                staged.change_password(id, old, new).map_err(|e| format!("Cannot update {name}: {e}"))?;
                staged.verify(id, new).map_err(|e| e.to_string())?;
            }
            sync_dir(&dir).map_err(|e| e.to_string())?;
        }
        sync_dir(&building).map_err(|e| e.to_string())?;
        fs::rename(&building, &pending).map_err(|e| e.to_string())
    };
    if let Err(error) = stage() {
        fs::remove_dir_all(building).map_err(|e| format!("{error}. Cannot remove incomplete copies: {e}"))?;
        return Err(error);
    }
    sync_dir(store.data_dir()).and_then(|_| publish(store)).map_err(|e| format!("Restart to finish changing the password: {e}"))
}

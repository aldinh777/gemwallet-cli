use std::fs::File;
#[cfg(unix)]
use std::fs::OpenOptions;
use std::io::{Read, Take};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use crate::KeystoreError;

#[cfg(unix)]
const OWNER_READ_WRITE: u32 = 0o600;
#[cfg(not(any(unix, windows)))]
const UNSUPPORTED_SECRET_FILES: &str = "owner-only secret files";

pub(crate) fn read_capped(path: &Path, cap: usize) -> Result<Vec<u8>, KeystoreError> {
    let mut file = File::open(path)?;
    let mut bytes = Vec::new();
    let mut capped: Take<&mut File> = std::io::Read::by_ref(&mut file).take((cap + 1) as u64);
    capped.read_to_end(&mut bytes)?;
    if bytes.len() > cap {
        return Err(KeystoreError::corrupt_file("file too large"));
    }
    Ok(bytes)
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use windows::{create_secret_file, prepare_secret_file, publish_secret_file};

#[cfg(unix)]
pub(super) fn create_secret_file(path: &Path) -> Result<File, KeystoreError> {
    let file = OpenOptions::new().write(true).create_new(true).mode(OWNER_READ_WRITE).open(path)?;
    Ok(file)
}

#[cfg(unix)]
pub(super) fn prepare_secret_file(file: &File) -> Result<(), KeystoreError> {
    file.set_permissions(std::fs::Permissions::from_mode(OWNER_READ_WRITE))?;
    Ok(())
}

#[cfg(not(any(unix, windows)))]
pub(super) fn create_secret_file(_path: &Path) -> Result<File, KeystoreError> {
    Err(KeystoreError::unsupported(UNSUPPORTED_SECRET_FILES))
}

#[cfg(not(any(unix, windows)))]
pub(super) fn prepare_secret_file(_file: &File) -> Result<(), KeystoreError> {
    Err(KeystoreError::unsupported(UNSUPPORTED_SECRET_FILES))
}

#[cfg(not(windows))]
pub(super) fn publish_secret_file(temp: &Path, path: &Path) -> Result<(), KeystoreError> {
    std::fs::rename(temp, path)?;
    Ok(())
}

pub(super) fn sync_directory(path: &Path) -> Result<(), KeystoreError> {
    #[cfg(not(windows))]
    File::open(path)?.sync_all()?;
    #[cfg(windows)]
    let _ = path;
    Ok(())
}

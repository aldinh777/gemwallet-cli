use std::path::Path;
use std::ptr;

use windows_sys::Win32::{
    Foundation::{ERROR_NOT_FOUND, GetLastError},
    Security::Credentials::{CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_SESSION, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW},
    System::SystemInformation::GetTickCount64,
};
use zeroize::{Zeroize, Zeroizing};

const DAY_MS: u64 = 86_400_000;

#[derive(Clone, Copy)]
pub struct UnlockKey {
    started_ms: u64,
}

fn target(directory: &Path) -> Option<Vec<u16>> {
    let path = directory.canonicalize().ok()?;
    let digest = gem_hash::sha2::sha256(path.as_os_str().as_encoded_bytes());
    Some(format!("GemWallet:unlock:v1:{}\0", gem_encoding::encode_hex(digest)).encode_utf16().collect())
}

impl UnlockKey {
    pub fn active(self) -> bool {
        self.active_at(unsafe { GetTickCount64() })
    }

    fn active_at(self, now: u64) -> bool {
        now.checked_sub(self.started_ms).is_some_and(|elapsed| elapsed < DAY_MS)
    }

    pub fn remember(directory: &Path, password: &[u8]) -> Option<Self> {
        let mut name = target(directory)?;
        let size = size_of::<u64>().checked_add(password.len())?;
        if password.is_empty() || size > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return None;
        }
        let key = Self { started_ms: unsafe { GetTickCount64() } };
        let mut blob = Zeroizing::new(Vec::with_capacity(size));
        blob.extend_from_slice(&key.started_ms.to_le_bytes());
        blob.extend_from_slice(password);
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            Persist: CRED_PERSIST_SESSION,
            CredentialBlobSize: size as u32,
            CredentialBlob: blob.as_mut_ptr(),
            ..Default::default()
        };
        (unsafe { CredWriteW(&credential, 0) } != 0).then_some(key)
    }

    pub fn restore(directory: &Path) -> Option<(Self, Zeroizing<Vec<u8>>)> {
        Self::restore_at(directory, unsafe { GetTickCount64() })
    }

    fn restore_at(directory: &Path, now: u64) -> Option<(Self, Zeroizing<Vec<u8>>)> {
        let name = target(directory)?;
        let mut raw = ptr::null_mut();
        if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
            return None;
        }
        let credential = unsafe { &*raw };
        let result = if credential.CredentialBlob.is_null() {
            None
        } else {
            let blob = unsafe { std::slice::from_raw_parts_mut(credential.CredentialBlob, credential.CredentialBlobSize as usize) };
            let result = Self::decode(credential.Persist, blob, now);
            blob.zeroize();
            result
        };
        unsafe { CredFree(raw.cast()) };
        if result.is_none() {
            Self::delete(&name);
        }
        result
    }

    fn decode(persist: u32, blob: &[u8], now: u64) -> Option<(Self, Zeroizing<Vec<u8>>)> {
        let (timestamp, password) = blob.split_first_chunk::<8>()?;
        let key = Self { started_ms: u64::from_le_bytes(*timestamp) };
        if persist != CRED_PERSIST_SESSION || password.is_empty() || !key.active_at(now) {
            return None;
        }
        Some((key, Zeroizing::new(password.to_vec())))
    }

    pub fn forget(directory: &Path) -> bool {
        target(directory).is_some_and(|name| Self::delete(&name))
    }

    fn delete(name: &[u16]) -> bool {
        unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 || GetLastError() == ERROR_NOT_FOUND }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::testkit::temp_dir::TempDir;
    use windows_sys::Win32::Security::Credentials::CRED_PERSIST_LOCAL_MACHINE;

    #[test]
    #[ignore = "requires a writable Windows Credential Manager"]
    fn test_expired_unlock_removed_on_reopen() {
        let dir = TempDir::new().unwrap();
        let path = dir.path();
        let saved = UnlockKey::remember(path, b"temporary-test").unwrap();
        let deadline = saved.started_ms + DAY_MS;
        assert!(UnlockKey::restore_at(path, deadline - 1).is_some());
        assert!(UnlockKey::restore_at(path, deadline).is_none());
        assert!(UnlockKey::restore(path).is_none());
    }

    #[test]
    fn test_fixed_unlock_deadline() {
        let mut blob = 1234u64.to_le_bytes().to_vec();
        assert!(UnlockKey::decode(CRED_PERSIST_SESSION, &blob, 1234).is_none());
        blob.push(1);
        assert!(UnlockKey::decode(CRED_PERSIST_LOCAL_MACHINE, &blob, 1234).is_none());
        assert!(UnlockKey::decode(CRED_PERSIST_SESSION, &blob, 1233).is_none());
        let deadline = 1234 + 86_400_000;
        let (key, _) = UnlockKey::decode(CRED_PERSIST_SESSION, &blob, deadline - 1).unwrap();
        assert!(!key.active_at(deadline));
        assert!(UnlockKey::decode(CRED_PERSIST_SESSION, &blob, deadline).is_none());
    }
}

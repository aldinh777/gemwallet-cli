use std::ffi::CString;
use std::path::Path;

use libc::{KEY_SPEC_PROCESS_KEYRING, KEY_SPEC_USER_KEYRING, SYS_add_key, SYS_keyctl, syscall};
use zeroize::Zeroizing;

const DAY_SECONDS: u32 = 24 * 60 * 60;
const OWNER_ONLY: u32 = 0x003f0000;
const MAX_PAYLOAD: usize = 32767;

#[derive(Clone, Copy)]
pub struct UnlockKey(libc::c_long);

fn description(directory: &Path) -> Option<CString> {
    let path = directory.canonicalize().ok()?;
    let digest = gem_hash::sha2::sha256(path.as_os_str().as_encoded_bytes());
    CString::new(format!("gw:unlock:{}", gem_encoding::encode_hex(digest))).ok()
}

impl UnlockKey {
    pub fn restore(directory: &Path) -> Option<(Self, Zeroizing<Vec<u8>>)> {
        let key = Self::find(directory)?;
        Some((key, key.password()?))
    }

    pub fn find(directory: &Path) -> Option<Self> {
        let name = description(directory)?;
        let id = unsafe { syscall(SYS_keyctl, libc::KEYCTL_SEARCH, KEY_SPEC_USER_KEYRING, c"user".as_ptr(), name.as_ptr(), 0) };
        (id > 0).then_some(Self(id))
    }

    pub fn remember(directory: &Path, password: &[u8]) -> Option<Self> {
        let name = description(directory)?;
        let id = unsafe { syscall(SYS_add_key, c"user".as_ptr(), name.as_ptr(), password.as_ptr(), password.len(), KEY_SPEC_PROCESS_KEYRING) };
        if id < 0 {
            return None;
        }
        let key = Self(id);
        let saved = unsafe { syscall(SYS_keyctl, libc::KEYCTL_SETPERM, id, OWNER_ONLY) == 0 && syscall(SYS_keyctl, libc::KEYCTL_SET_TIMEOUT, id, DAY_SECONDS) == 0 && syscall(SYS_keyctl, libc::KEYCTL_LINK, id, KEY_SPEC_USER_KEYRING) == 0 };
        unsafe { syscall(SYS_keyctl, libc::KEYCTL_UNLINK, id, KEY_SPEC_PROCESS_KEYRING) };
        if !saved {
            key.revoke();
            return None;
        }
        Some(key)
    }

    #[cfg(test)]
    pub fn expire_soon(self) {
        assert_eq!(DAY_SECONDS, 86_400);
        assert_eq!(unsafe { syscall(SYS_keyctl, libc::KEYCTL_SET_TIMEOUT, self.0, 1u32) }, 0);
    }

    pub fn revoke(self) -> bool {
        let result = unsafe { syscall(SYS_keyctl, libc::KEYCTL_REVOKE, self.0) };
        result == 0 || matches!(std::io::Error::last_os_error().raw_os_error(), Some(libc::ENOKEY | libc::EKEYEXPIRED | libc::EKEYREVOKED))
    }

    pub fn active(self) -> bool {
        unsafe { syscall(SYS_keyctl, libc::KEYCTL_READ, self.0, 0usize, 0usize) > 0 }
    }

    pub fn password(self) -> Option<Zeroizing<Vec<u8>>> {
        let mut bytes = Zeroizing::new(vec![0u8; MAX_PAYLOAD]);
        let size = unsafe { syscall(SYS_keyctl, libc::KEYCTL_READ, self.0, bytes.as_mut_ptr(), bytes.len()) };
        if size <= 0 || size as usize > bytes.len() {
            return None;
        }
        bytes.truncate(size as usize);
        Some(bytes)
    }
}

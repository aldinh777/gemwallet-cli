use zeroize::Zeroizing;

use super::{
    constants::{AES_GCM_NONCE_LEN, ARGON2_SALT_LEN},
    crypto::{decrypt_aes256_gcm, derive_key, encrypt_aes256_gcm},
    types::KdfParams,
};
use crate::KeystoreError;

const VERSION: &[u8] = b"GemWalletBackup\x01";

fn backup_kdf(salt: [u8; ARGON2_SALT_LEN]) -> KdfParams {
    KdfParams::Argon2id {
        memory_kib: 65536,
        iterations: 3,
        parallelism: 1,
        salt,
        output_len: 32,
    }
}

pub fn encrypt_backup(password: &[u8], mut data: Zeroizing<Vec<u8>>) -> Result<Vec<u8>, KeystoreError> {
    let salt = gem_crypto::random::bytes()?;
    let nonce = gem_crypto::random::bytes::<AES_GCM_NONCE_LEN>()?;
    let key = derive_key(password, &backup_kdf(salt))?;
    let mut header = VERSION.to_vec();
    header.extend(salt);
    header.extend(nonce);
    encrypt_aes256_gcm(key.as_slice(), &nonce, &header, &mut data)?;
    header.extend_from_slice(&data);
    Ok(header)
}

pub fn decrypt_backup(password: &[u8], archive: &[u8]) -> Result<Zeroizing<Vec<u8>>, KeystoreError> {
    let bytes = archive.strip_prefix(VERSION).ok_or(KeystoreError::AuthenticationFailed)?;
    let (salt, bytes) = bytes.split_first_chunk::<ARGON2_SALT_LEN>().ok_or(KeystoreError::AuthenticationFailed)?;
    let (nonce, body) = bytes.split_first_chunk::<AES_GCM_NONCE_LEN>().ok_or(KeystoreError::AuthenticationFailed)?;
    let key = derive_key(password, &backup_kdf(*salt))?;
    let mut data = Zeroizing::new(body.to_vec());
    let header = archive.first_chunk::<{ VERSION.len() + ARGON2_SALT_LEN + AES_GCM_NONCE_LEN }>().ok_or(KeystoreError::AuthenticationFailed)?;
    decrypt_aes256_gcm(key.as_slice(), nonce, header, &mut data)?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_rejects_wrong_password_truncation_and_tampering() {
        let password = b"test password";
        let mut archive = encrypt_backup(password, Zeroizing::new(b"metadata".to_vec())).unwrap();
        assert_eq!(decrypt_backup(password, &archive).unwrap().as_slice(), b"metadata");
        assert!(decrypt_backup(b"wrong", &archive).is_err());
        assert!(decrypt_backup(password, VERSION).is_err());
        *archive.last_mut().unwrap() ^= 1;
        assert!(decrypt_backup(password, &archive).is_err());
    }
}

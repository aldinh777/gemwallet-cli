use gem_keystore::Mnemonic;
use gem_monero::{BlockScanner, SubaddressIndex};
use zeroize::Zeroizing;

use crate::AccountDerivationError;

use super::bip32::derive_secp256k1_private_key;

pub fn derive_monero_address_from_mnemonic(phrase: &str, passphrase: &str, account_index: u32) -> Result<String, AccountDerivationError> {
    let private_key = derive_bip32_key(phrase, passphrase, account_index)?;
    gem_monero::mainnet_address_from_bip32_key(&private_key).ok_or(AccountDerivationError::InvalidPrivateKey)
}

pub fn monero_scanner_from_mnemonic(phrase: &str, passphrase: &str, account_index: u32, subaddresses: impl IntoIterator<Item = SubaddressIndex>) -> Result<BlockScanner, AccountDerivationError> {
    let private_key = derive_bip32_key(phrase, passphrase, account_index)?;
    BlockScanner::from_bip32_key(&private_key, subaddresses).map_err(|_| AccountDerivationError::InvalidPrivateKey)
}

pub fn derive_monero_private_keys(phrase: &str, passphrase: &str, account_index: u32, address: &str) -> Result<gem_monero::PrivateKeys, AccountDerivationError> {
    let private_key = derive_bip32_key(phrase, passphrase, account_index)?;
    gem_monero::private_keys_for_address(&private_key, address).ok_or(AccountDerivationError::InvalidPrivateKey)
}

fn derive_bip32_key(phrase: &str, passphrase: &str, account_index: u32) -> Result<Zeroizing<[u8; 32]>, AccountDerivationError> {
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    let path = format!("m/44'/128'/{account_index}'/0/0");
    let private_key = derive_secp256k1_private_key(&seed, &path)?;
    let bytes = private_key.as_slice().try_into().map_err(|_| AccountDerivationError::InvalidPrivateKey)?;
    Ok(Zeroizing::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_derive_monero_address_from_mnemonic() {
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        for (passphrase, account_index, address) in [
            ("", 0, "43SMrTtLZsyZL81653f6b3BWpU5u6XZ2SRdAaM1MxLCGDcTq6mKi9D11ZgN2hbmCdS9j66xu8Wz3J9wgiwkYssLnEK44756"),
            ("TREZOR", 0, "46E1ieH9apfC8uiqBv3QEJMNANQvVvPFsXc7yCDD55Do75m35EESonaBog4pq7kZdJbHqKHDYEutW31JrNZSY9QDMxFRi7j"),
            ("", 1, "46R1sU9Ys6ccnBx62GWPoxMZAPBWG5W2HdDQnynkvceqJYhcHp8V5oHVKcbYxhKAG42qAUFaeunX4ZhLQ85PCnyuSNSndB5"),
        ] {
            assert_eq!(derive_monero_address_from_mnemonic(phrase, passphrase, account_index).unwrap(), address);
            let keys = derive_monero_private_keys(phrase, passphrase, account_index, address).unwrap();
            assert_eq!(gem_monero::mainnet_address_from_bip32_key(&keys.spend).as_deref(), Some(address));
            assert!(*keys.spend != *keys.view);
            assert!(derive_monero_private_keys(phrase, passphrase, account_index, "different address").is_err());
        }

        assert!(derive_monero_address_from_mnemonic("invalid phrase", "", 0).is_err());
        assert!(derive_monero_address_from_mnemonic(phrase, "", 1 << 31).is_err());
    }
}

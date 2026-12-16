use gem_keystore::{Mnemonic, MoneroMnemonic};
use gem_monero::{BlockScanner, SubaddressIndex};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::AccountDerivationError;

use super::{bip32::derive_secp256k1_private_key, path::parse_derivation_path};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MoneroDerivation {
    Bip39(String),
    Polyseed,
    Legacy,
}

impl MoneroDerivation {
    pub const DEFAULT_PATH: &'static str = "m/44'/128'/0'/0/0";

    pub fn validate_path(path: &str) -> Result<(), AccountDerivationError> {
        if path.len() > 128 || path.contains('+') || parse_derivation_path(path).is_none_or(|parts| parts.is_empty()) {
            return Err(AccountDerivationError::invalid_input("expected m/ followed by numeric path components"));
        }
        Ok(())
    }

    pub fn derive_key(&self, phrase: &str, passphrase: &str) -> Result<Zeroizing<[u8; 32]>, AccountDerivationError> {
        match self {
            Self::Bip39(path) => {
                Self::validate_path(path)?;
                let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
                let private_key = derive_secp256k1_private_key(&seed, path)?;
                let bytes = private_key.as_slice().try_into().map_err(|_| AccountDerivationError::InvalidPrivateKey)?;
                Ok(Zeroizing::new(bytes))
            }
            Self::Polyseed | Self::Legacy => {
                let count = if *self == Self::Polyseed { 16 } else { 25 };
                if !passphrase.is_empty() || phrase.split_whitespace().count() != count {
                    return Err(AccountDerivationError::invalid_input(format!("expected {count} Monero words without a BIP-39 passphrase")));
                }
                Ok(MoneroMnemonic::parse(phrase)?.into_key())
            }
        }
    }
}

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
    MoneroDerivation::Bip39(format!("m/44'/128'/{account_index}'/0/0")).derive_key(phrase, passphrase)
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

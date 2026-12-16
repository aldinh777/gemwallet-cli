use gem_bitcoin::BitcoinAddressType;
use gem_keystore::{AlgorandMnemonic, Mnemonic, MnemonicSeed, TonMnemonic};
use primitives::{Account, BitcoinChain, Chain};
use zeroize::Zeroizing;

use crate::AccountDerivationError;
use crate::private_key::{bitcoin_address_from_private_key_by_type, default_derivation_path, derive_account_from_private_key, ton_wallet_accounts};

use super::{
    bip32, bitcoin, cardano,
    path::{account_index as path_account_index, address_index as path_address_index, with_account_index, with_address_index},
    scheme::{DerivationScheme, derivation_scheme},
    slip10,
};

struct DerivedPrivateKey {
    private_key: Zeroizing<Vec<u8>>,
    extended_public_key: Option<String>,
}

pub fn derive_accounts_from_mnemonic(phrase: &str, chains: Vec<Chain>) -> Result<Vec<Account>, AccountDerivationError> {
    derive_accounts_from_mnemonic_with_passphrase(phrase, "", chains)
}

pub fn derive_accounts_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str, chains: Vec<Chain>) -> Result<Vec<Account>, AccountDerivationError> {
    if chains.is_empty() {
        return Err(AccountDerivationError::invalid_input("mnemonic derivation requires at least one chain"));
    }

    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    let entropy = Mnemonic::entropy(phrase)?;
    let chains = unique_chains(chains);
    let mut accounts = Vec::with_capacity(chains.len());
    for chain in chains {
        let primary_index = accounts.len();
        let derived_private_key = derive_private_key_by_chain_with_account_index(&seed, entropy.as_slice(), passphrase, chain, 0)?;
        let mut account = derive_account_from_private_key(&derived_private_key.private_key, chain)?;
        if matches!(derivation_scheme(chain)?, DerivationScheme::Substrate) {
            account.derivation_path = "substrate".to_string();
        }
        if let Some(extended_public_key) = derived_private_key.extended_public_key {
            account.extended_public_key = Some(extended_public_key);
        }
        if chain == Chain::Ton {
            accounts.extend(ton_wallet_accounts(&account, None)?);
        } else {
            accounts.push(account);
        }
        if supports_legacy_substrate_derivation(chain) {
            let legacy_private_key = slip10::derive_ed25519_private_key(&seed, default_derivation_path(chain))?;
            let legacy_account = derive_account_from_private_key(&legacy_private_key, chain)?;
            if chain == Chain::Polkadot {
                accounts.insert(primary_index, legacy_account);
            } else {
                accounts.push(legacy_account);
            }
        }
    }
    Ok(accounts)
}

pub fn derive_accounts_from_mnemonic_with_passphrase_at_index(phrase: &str, passphrase: &str, chains: Vec<Chain>, account_index: u32) -> Result<Vec<Account>, AccountDerivationError> {
    if chains.is_empty() {
        return Err(AccountDerivationError::invalid_input("mnemonic derivation requires at least one chain"));
    }

    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    let entropy = Mnemonic::entropy(phrase)?;
    let mut accounts = Vec::with_capacity(chains.len());
    for chain in unique_chains(chains) {
        if !supports_sibling_account_derivation(chain) {
            return Err(AccountDerivationError::unsupported_chain(chain));
        }
        let derived_private_key = derive_private_key_by_chain_with_account_index(&seed, entropy.as_slice(), passphrase, chain, account_index)?;
        let mut account = derive_account_from_private_key(&derived_private_key.private_key, chain)?;
        account.derivation_path = indexed_derivation_path(chain, account_index)?;
        if let Some(extended_public_key) = derived_private_key.extended_public_key {
            account.extended_public_key = Some(extended_public_key);
        }
        accounts.push(account);
    }
    Ok(accounts)
}

pub fn derive_private_key_from_mnemonic(phrase: &str, chain: Chain) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    derive_private_key_from_mnemonic_with_passphrase(phrase, "", chain)
}

pub fn derive_private_key_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str, chain: Chain) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    let entropy = Mnemonic::entropy(phrase)?;
    derive_private_key_by_chain_with_account_index(&seed, entropy.as_slice(), passphrase, chain, 0).map(|derived| derived.private_key)
}

pub fn derive_private_key_from_mnemonic_with_passphrase_at_index(phrase: &str, passphrase: &str, chain: Chain, account_index: u32) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    if !supports_sibling_account_derivation(chain) {
        return Err(AccountDerivationError::unsupported_chain(chain));
    }
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    let entropy = Mnemonic::entropy(phrase)?;
    derive_private_key_by_chain_with_account_index(&seed, entropy.as_slice(), passphrase, chain, account_index).map(|derived| derived.private_key)
}

pub const ALGORAND_NATIVE_PATH: &str = "algorand-native";
pub const TON_NATIVE_PATH: &str = "ton-native";

pub fn validate_mnemonic_path(chain: Chain, path: &str) -> Result<(), AccountDerivationError> {
    if (chain == Chain::Ton && path == TON_NATIVE_PATH) || (chain == Chain::Algorand && path == ALGORAND_NATIVE_PATH) {
        return Ok(());
    }
    let scheme = derivation_scheme(chain)?;
    if path.len() > 128 || path.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(AccountDerivationError::invalid_input("use at most 128 bytes without whitespace"));
    }
    if scheme == DerivationScheme::Substrate && path.starts_with('/') {
        if path.ends_with('/') || path.contains("///") || !path.chars().all(|c| c.is_ascii_alphanumeric() || "/-_.".contains(c)) {
            return Err(AccountDerivationError::invalid_input("use /soft or //hard junctions without a password"));
        }
        return Ok(());
    }
    let parts = super::path::parse_derivation_path(path)
        .filter(|parts| !parts.is_empty() && !path.contains('+'))
        .ok_or_else(|| AccountDerivationError::invalid_input("expected m/ followed by numeric path components"))?;
    match scheme {
        DerivationScheme::Substrate | DerivationScheme::Slip10 if parts.iter().any(|part| !part.hardened) => {
            return Err(AccountDerivationError::invalid_input("Ed25519 requires hardened components such as 0'"));
        }
        DerivationScheme::Cardano => {
            if parts.len() != 5 || !path.starts_with("m/1852'/1815'/") || !parts[2].hardened || parts[3].hardened || parts[3].index > 1 || parts[4].hardened {
                return Err(AccountDerivationError::invalid_input("use m/1852'/1815'/ACCOUNT'/0/INDEX for Cardano"));
            }
        }
        DerivationScheme::Bip44 | DerivationScheme::Bip84 | DerivationScheme::Slip10 | DerivationScheme::Substrate => {}
    }
    if (chain == Chain::Bitcoin || chain == Chain::BitcoinBlake2b) && BitcoinAddressType::from_derivation_path(path).is_none() {
        return Err(AccountDerivationError::invalid_input("use a BIP44, 49, 84 or 86 Bitcoin address path"));
    }
    Ok(())
}

pub fn derive_account_from_mnemonic_path(phrase: &str, passphrase: &str, chain: Chain, path: &str) -> Result<Account, AccountDerivationError> {
    let key = derive_private_key_from_mnemonic_path(phrase, passphrase, chain, path)?;
    let mut account = derive_account_from_private_key(&key, chain)?;
    account.derivation_path = path.to_owned();
    if let Some(network) = BitcoinChain::from_chain(chain) {
        let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
        let version = if chain == Chain::Bitcoin || chain == Chain::BitcoinBlake2b {
            let kind = BitcoinAddressType::from_derivation_path(path).ok_or_else(|| AccountDerivationError::invalid_input("invalid Bitcoin path"))?;
            account.address = bitcoin_address_from_private_key_by_type(&key, kind)?;
            bitcoin::address_type_version(kind)
        } else {
            bitcoin::extended_public_key_version(network)
        };
        account.extended_public_key = Some(bitcoin::derive_extended_public_key_for_path(&seed, path, version)?);
    }
    Ok(account)
}

pub fn derive_private_key_from_mnemonic_with_passphrase_for_account_path(phrase: &str, passphrase: &str, chain: Chain, derivation_path: &str) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    account_index_from_derivation_path(chain, derivation_path).ok_or_else(|| AccountDerivationError::invalid_input("invalid account derivation path"))?;
    derive_private_key_from_mnemonic_path(phrase, passphrase, chain, derivation_path)
}

pub fn derive_private_key_from_mnemonic_path(phrase: &str, passphrase: &str, chain: Chain, derivation_path: &str) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    validate_mnemonic_path(chain, derivation_path)?;
    if chain == Chain::Algorand && derivation_path == ALGORAND_NATIVE_PATH {
        if !passphrase.is_empty() {
            return Err(AccountDerivationError::invalid_input("Algorand Native does not use a BIP-39 passphrase"));
        }
        return Ok(AlgorandMnemonic::parse(phrase)?.into_key());
    }
    if chain == Chain::Ton && derivation_path == TON_NATIVE_PATH {
        if !passphrase.is_empty() {
            return Err(AccountDerivationError::invalid_input("TON Native does not use a BIP-39 passphrase"));
        }
        return Ok(TonMnemonic::parse(phrase)?.private_key()?);
    }
    if chain.chain_type() == primitives::ChainType::Polkadot && derivation_path.starts_with('/') {
        return super::substrate::derive(Mnemonic::entropy(phrase)?.as_slice(), passphrase, derivation_path);
    }
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    match derivation_scheme(chain)? {
        DerivationScheme::Bip44 | DerivationScheme::Bip84 => {
            let private_key = bip32::derive_secp256k1_private_key(&seed, derivation_path)?;
            if chain == Chain::Starknet {
                gem_starknet::grind_key(&private_key).map_err(|error| AccountDerivationError::invalid_input(error.as_str()))
            } else {
                Ok(private_key)
            }
        }
        DerivationScheme::Slip10 | DerivationScheme::Substrate => slip10::derive_ed25519_private_key(&seed, derivation_path),
        DerivationScheme::Cardano => {
            let entropy = Mnemonic::entropy(phrase)?;
            let index = path_account_index(derivation_path).ok_or_else(|| AccountDerivationError::invalid_input("invalid Cardano account"))?;
            cardano::derive_payment_key(entropy.as_slice(), index, derivation_path)
        }
    }
}

pub fn supports_legacy_substrate_derivation(chain: Chain) -> bool {
    [Chain::Polkadot, Chain::Kusama].contains(&chain)
}

pub fn derive_legacy_substrate_private_key_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str, chain: Chain) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    if !supports_legacy_substrate_derivation(chain) {
        return Err(AccountDerivationError::unsupported_chain(chain));
    }
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    slip10::derive_ed25519_private_key(&seed, default_derivation_path(chain))
}

pub fn derive_bitcoin_account_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str, address_type: BitcoinAddressType) -> Result<Account, AccountDerivationError> {
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    derive_bitcoin_account_from_seed(&seed, Chain::Bitcoin, address_type, 0)
}

pub fn derive_bitcoin_accounts_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str) -> Result<Vec<Account>, AccountDerivationError> {
    derive_bitcoin_accounts_for_chain_with_passphrase(phrase, passphrase, Chain::Bitcoin)
}

pub fn derive_bitcoin_accounts_for_chain_with_passphrase(phrase: &str, passphrase: &str, chain: Chain) -> Result<Vec<Account>, AccountDerivationError> {
    derive_bitcoin_accounts_for_chain_with_passphrase_at_index(phrase, passphrase, chain, 0)
}

pub fn derive_bitcoin_accounts_for_chain_with_passphrase_at_index(phrase: &str, passphrase: &str, chain: Chain, account_index: u32) -> Result<Vec<Account>, AccountDerivationError> {
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    BitcoinAddressType::ALL.into_iter().map(|address_type| derive_bitcoin_account_from_seed(&seed, chain, address_type, account_index)).collect()
}

pub fn derive_bitcoin_private_key_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str, address_type: BitcoinAddressType) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    derive_bitcoin_private_key_from_mnemonic_with_passphrase_at_index(phrase, passphrase, address_type, 0)
}

pub fn derive_bitcoin_private_key_from_mnemonic_with_passphrase_at_index(phrase: &str, passphrase: &str, address_type: BitcoinAddressType, account_index: u32) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    let path = with_address_index(address_type.derivation_path(), account_index).ok_or_else(|| AccountDerivationError::invalid_input("invalid Bitcoin address derivation path"))?;
    bip32::derive_secp256k1_private_key(&seed, &path)
}

fn derive_bitcoin_account_from_seed(seed: &MnemonicSeed, chain: Chain, address_type: BitcoinAddressType, account_index: u32) -> Result<Account, AccountDerivationError> {
    let path = with_address_index(address_type.derivation_path(), account_index).ok_or_else(|| AccountDerivationError::invalid_input("invalid Bitcoin address derivation path"))?;
    let private_key = bip32::derive_secp256k1_private_key(seed, &path)?;
    let address = bitcoin_address_from_private_key_by_type(&private_key, address_type)?;
    let extended_public_key = bitcoin::derive_bitcoin_extended_public_key(seed, address_type)?;
    Ok(Account {
        chain,
        address,
        derivation_path: path,
        extended_public_key: Some(extended_public_key),
    })
}

pub fn supports_sibling_account_derivation(chain: Chain) -> bool {
    chain == Chain::Solana || matches!(derivation_scheme(chain), Ok(DerivationScheme::Bip44 | DerivationScheme::Bip84 | DerivationScheme::Cardano))
}

pub fn account_index_from_derivation_path(chain: Chain, derivation_path: &str) -> Option<u32> {
    if !supports_sibling_account_derivation(chain) {
        return None;
    }
    if matches!(chain, Chain::Bitcoin | Chain::BitcoinBlake2b) {
        let account_index = path_account_index(derivation_path)?;
        let address_index = path_address_index(derivation_path)?;
        return BitcoinAddressType::ALL.into_iter().find_map(|address_type| {
            let path = address_type.derivation_path();
            let new_path = with_address_index(path, address_index);
            let previous_path = with_account_index(path, account_index);
            (new_path.as_deref() == Some(derivation_path) || previous_path.as_deref() == Some(derivation_path)).then_some(if new_path.as_deref() == Some(derivation_path) { address_index } else { account_index })
        });
    }
    if uses_address_index_path(chain) {
        let address_index = path_address_index(derivation_path)?;
        let new_path = with_address_index(default_derivation_path(chain), address_index);
        let previous_path = path_account_index(derivation_path).and_then(|index| with_account_index(default_derivation_path(chain), index));
        return (new_path.as_deref() == Some(derivation_path) || previous_path.as_deref() == Some(derivation_path)).then_some(if new_path.as_deref() == Some(derivation_path) { address_index } else { path_account_index(derivation_path)? });
    }
    let account_index = path_account_index(derivation_path)?;
    (indexed_derivation_path(chain, account_index).ok()?.as_str() == derivation_path).then_some(account_index)
}

fn indexed_derivation_path(chain: Chain, account_index: u32) -> Result<String, AccountDerivationError> {
    let path = default_derivation_path(chain);
    let indexed_path = if uses_address_index_path(chain) {
        with_address_index(path, account_index)
    } else {
        with_account_index(path, account_index)
    };
    indexed_path.ok_or_else(|| AccountDerivationError::invalid_input("invalid account derivation path"))
}

fn uses_address_index_path(chain: Chain) -> bool {
    matches!(chain, Chain::Bitcoin | Chain::BitcoinBlake2b) || default_derivation_path(chain) == "m/44'/60'/0'/0/0"
}

fn unique_chains(chains: Vec<Chain>) -> Vec<Chain> {
    let mut unique = Vec::with_capacity(chains.len());
    for chain in chains {
        if !unique.contains(&chain) {
            unique.push(chain);
        }
    }
    unique
}

fn derive_private_key_by_chain_with_account_index(seed: &MnemonicSeed, entropy: &[u8], passphrase: &str, chain: Chain, account_index: u32) -> Result<DerivedPrivateKey, AccountDerivationError> {
    let (private_key, extended_public_key) = match derivation_scheme(chain)? {
        DerivationScheme::Bip44 | DerivationScheme::Bip84 => {
            let path = indexed_derivation_path(chain, account_index)?;
            let derived = bip32::derive_secp256k1_private_key(seed, &path)?;
            let private_key = if chain == Chain::Starknet {
                gem_starknet::grind_key(&derived).map_err(|e| AccountDerivationError::invalid_input(e.as_str()))?
            } else {
                derived
            };
            let extended_account_index = if matches!(chain, Chain::Bitcoin | Chain::BitcoinBlake2b) { 0 } else { account_index };
            let extended_public_key = BitcoinChain::from_chain(chain)
                .map(|bitcoin_chain| bitcoin::derive_extended_public_key(seed, bitcoin_chain, extended_account_index))
                .transpose()?;
            (private_key, extended_public_key)
        }
        DerivationScheme::Slip10 if chain == Chain::Solana => {
            let path = indexed_derivation_path(chain, account_index)?;
            (slip10::derive_ed25519_private_key(seed, &path)?, None)
        }
        DerivationScheme::Slip10 if account_index == 0 => (slip10::derive_ed25519_private_key(seed, default_derivation_path(chain))?, None),
        DerivationScheme::Slip10 => return Err(AccountDerivationError::unsupported_chain(chain)),
        DerivationScheme::Substrate => {
            if account_index != 0 {
                return Err(AccountDerivationError::unsupported_chain(chain));
            }
            let mini_secret = substrate_bip39::mini_secret_from_entropy(entropy, passphrase).map_err(|_| AccountDerivationError::invalid_input("invalid Substrate mnemonic entropy"))?;
            let mut private_key = Zeroizing::new(Vec::with_capacity(33));
            private_key.push(1);
            private_key.extend_from_slice(&mini_secret.to_bytes());
            (private_key, None)
        }
        DerivationScheme::Cardano => (cardano::derive_private_key(entropy, account_index)?, None),
    };
    Ok(DerivedPrivateKey { private_key, extended_public_key })
}

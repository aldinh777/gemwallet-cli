use gem_bitcoin::BitcoinAddressType;
use gem_keystore::{Mnemonic, MnemonicSeed};
use primitives::{Account, BitcoinChain, Chain};
use zeroize::Zeroizing;

use crate::AccountDerivationError;
use crate::private_key::{bitcoin_address_from_private_key_by_type, default_derivation_path, derive_account_from_private_key};

use super::{
    bip32, bitcoin, cardano,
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
    let mut accounts = Vec::with_capacity(chains.len() + usize::from(chains.contains(&Chain::Polkadot)));
    for chain in chains {
        if chain == Chain::Polkadot {
            let legacy_private_key = slip10::derive_ed25519_private_key(&seed, default_derivation_path(chain))?;
            accounts.push(derive_account_from_private_key(&legacy_private_key, chain)?);
        }
        let derived_private_key = derive_private_key_by_chain(&seed, entropy.as_slice(), passphrase, chain)?;
        let mut account = derive_account_from_private_key(&derived_private_key.private_key, chain)?;
        if derived_private_key.private_key.first() == Some(&1) {
            account.derivation_path = "substrate".to_string();
        }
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
    derive_private_key_by_chain(&seed, entropy.as_slice(), passphrase, chain).map(|derived| derived.private_key)
}

pub fn derive_legacy_substrate_private_key_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str, chain: Chain) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    if chain != Chain::Polkadot {
        return Err(AccountDerivationError::unsupported_chain(chain));
    }
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    slip10::derive_ed25519_private_key(&seed, default_derivation_path(chain))
}

pub fn derive_bitcoin_account_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str, address_type: BitcoinAddressType) -> Result<Account, AccountDerivationError> {
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    derive_bitcoin_account_from_seed(&seed, Chain::Bitcoin, address_type)
}

pub fn derive_bitcoin_accounts_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str) -> Result<Vec<Account>, AccountDerivationError> {
    derive_bitcoin_accounts_for_chain_with_passphrase(phrase, passphrase, Chain::Bitcoin)
}

pub fn derive_bitcoin_accounts_for_chain_with_passphrase(phrase: &str, passphrase: &str, chain: Chain) -> Result<Vec<Account>, AccountDerivationError> {
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    BitcoinAddressType::ALL.into_iter().map(|address_type| derive_bitcoin_account_from_seed(&seed, chain, address_type)).collect()
}

pub fn derive_bitcoin_private_key_from_mnemonic_with_passphrase(phrase: &str, passphrase: &str, address_type: BitcoinAddressType) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    let seed = Mnemonic::seed_with_passphrase(phrase, passphrase)?;
    bip32::derive_secp256k1_private_key(&seed, address_type.derivation_path())
}

fn derive_bitcoin_account_from_seed(seed: &MnemonicSeed, chain: Chain, address_type: BitcoinAddressType) -> Result<Account, AccountDerivationError> {
    let path = address_type.derivation_path();
    let private_key = bip32::derive_secp256k1_private_key(seed, path)?;
    let address = bitcoin_address_from_private_key_by_type(&private_key, address_type)?;
    let extended_public_key = bitcoin::derive_bitcoin_extended_public_key(seed, address_type)?;
    Ok(Account {
        chain,
        address,
        derivation_path: path.to_string(),
        extended_public_key: Some(extended_public_key),
    })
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

fn derive_private_key_by_chain(seed: &MnemonicSeed, entropy: &[u8], passphrase: &str, chain: Chain) -> Result<DerivedPrivateKey, AccountDerivationError> {
    let (private_key, extended_public_key) = match derivation_scheme(chain)? {
        DerivationScheme::Bip44 | DerivationScheme::Bip84 => {
            let derived = bip32::derive_secp256k1_private_key(seed, default_derivation_path(chain))?;
            let private_key = if chain == Chain::Starknet {
                gem_starknet::grind_key(&derived).map_err(|e| AccountDerivationError::invalid_input(e.as_str()))?
            } else {
                derived
            };
            let extended_public_key = BitcoinChain::from_chain(chain).map(|bitcoin_chain| bitcoin::derive_extended_public_key(seed, bitcoin_chain)).transpose()?;
            (private_key, extended_public_key)
        }
        DerivationScheme::Slip10 => (slip10::derive_ed25519_private_key(seed, default_derivation_path(chain))?, None),
        DerivationScheme::Substrate => {
            let mini_secret = substrate_bip39::mini_secret_from_entropy(entropy, passphrase).map_err(|_| AccountDerivationError::invalid_input("invalid Substrate mnemonic entropy"))?;
            let mut private_key = Zeroizing::new(Vec::with_capacity(33));
            private_key.push(1);
            private_key.extend_from_slice(&mini_secret.to_bytes());
            (private_key, None)
        }
        DerivationScheme::Cardano => (cardano::derive_private_key(entropy)?, None),
    };
    Ok(DerivedPrivateKey { private_key, extended_public_key })
}

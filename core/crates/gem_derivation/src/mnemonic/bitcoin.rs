use std::str::FromStr;

use ::bitcoin::Network;
use ::bitcoin::bip32::{DerivationPath, Xpriv, Xpub};
use gem_bitcoin::BitcoinAddressType;
use gem_encoding::{Base58Alphabet, encode_base58_check};
use gem_keystore::MnemonicSeed;
use primitives::BitcoinChain;

use super::{bip32::ZeroizedXpriv, path::with_account_index};
use crate::AccountDerivationError;
use crate::private_key::default_derivation_path;

const ACCOUNT_DEPTH: usize = 3;
const XPUB_VERSION: u32 = 0x0488_b21e;
const YPUB_VERSION: u32 = 0x049d_7cb2;
const ZPUB_VERSION: u32 = 0x04b2_4746;
const DGUB_VERSION: u32 = 0x02fa_cafd;

pub(super) fn derive_extended_public_key(seed: &MnemonicSeed, bitcoin_chain: BitcoinChain, account_index: u32) -> Result<String, AccountDerivationError> {
    let chain = bitcoin_chain.get_chain();
    let path = with_account_index(default_derivation_path(chain), account_index).ok_or_else(|| AccountDerivationError::invalid_input("invalid Bitcoin account derivation path"))?;
    derive_extended_public_key_for_path(seed, &path, extended_public_key_version(bitcoin_chain))
}

pub(super) fn derive_bitcoin_extended_public_key(seed: &MnemonicSeed, address_type: BitcoinAddressType) -> Result<String, AccountDerivationError> {
    derive_extended_public_key_for_path(seed, address_type.derivation_path(), address_type_version(address_type))
}

pub(super) fn address_type_version(address_type: BitcoinAddressType) -> u32 {
    match address_type {
        BitcoinAddressType::P2wpkh => ZPUB_VERSION,
        BitcoinAddressType::P2shP2wpkh => YPUB_VERSION,
        BitcoinAddressType::P2pkh | BitcoinAddressType::P2tr => XPUB_VERSION,
    }
}

pub(super) fn derive_extended_public_key_for_path(seed: &MnemonicSeed, full_path: &str, version: u32) -> Result<String, AccountDerivationError> {
    let secp = ::bitcoin::secp256k1::Secp256k1::signing_only();
    let master = ZeroizedXpriv(Xpriv::new_master(Network::Bitcoin, seed).map_err(map_bitcoin_error)?);
    let account_path = account_derivation_path(full_path)?;
    let account_private_key = ZeroizedXpriv(master.0.derive_priv(&secp, &account_path).map_err(map_bitcoin_error)?);
    let account_public_key = Xpub::from_priv(&secp, &account_private_key.0);

    Ok(encode_extended_public_key(&account_public_key, version))
}

fn account_derivation_path(full_path: &str) -> Result<DerivationPath, AccountDerivationError> {
    let path = DerivationPath::from_str(full_path).map_err(map_bitcoin_error)?;
    let account_path = path
        .as_ref()
        .get(..ACCOUNT_DEPTH)
        .ok_or_else(|| AccountDerivationError::invalid_input(format!("invalid Bitcoin account derivation path: {full_path}")))?;
    Ok(DerivationPath::from(account_path))
}

fn encode_extended_public_key(xpub: &Xpub, version: u32) -> String {
    let mut payload = xpub.encode();
    payload[..4].copy_from_slice(&version.to_be_bytes());
    encode_base58_check(&payload, Base58Alphabet::Bitcoin)
}

pub(super) fn extended_public_key_version(chain: BitcoinChain) -> u32 {
    match chain {
        BitcoinChain::Bitcoin | BitcoinChain::BitcoinBlake2b | BitcoinChain::Litecoin => ZPUB_VERSION,
        BitcoinChain::BitcoinCash | BitcoinChain::Dash | BitcoinChain::Zcash => XPUB_VERSION,
        BitcoinChain::Doge => DGUB_VERSION,
    }
}

fn map_bitcoin_error(error: impl std::fmt::Display) -> AccountDerivationError {
    AccountDerivationError::invalid_input(format!("invalid Bitcoin account derivation: {}", error))
}

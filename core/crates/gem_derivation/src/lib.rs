mod cardano;
mod error;
mod mnemonic;
mod private_key;
mod wallet_id;

pub use error::AccountDerivationError;
pub use gem_bitcoin::BitcoinAddressType;
pub use gem_starknet::StarknetAccountType;
pub use gem_starknet::contract::StarknetContract;
pub use gem_ton::signer::TonWalletVersion;
pub use mnemonic::monero::{MoneroDerivation, derive_monero_address_from_mnemonic, derive_monero_private_keys, monero_scanner_from_mnemonic};
pub use mnemonic::{
    ALGORAND_NATIVE_PATH, TON_NATIVE_PATH, account_index_from_derivation_path, derive_account_from_mnemonic_path, derive_accounts_from_mnemonic, derive_accounts_from_mnemonic_with_passphrase,
    derive_accounts_from_mnemonic_with_passphrase_at_index, derive_bitcoin_account_from_mnemonic_with_passphrase, derive_bitcoin_accounts_for_chain_with_passphrase, derive_bitcoin_accounts_for_chain_with_passphrase_at_index,
    derive_bitcoin_accounts_from_mnemonic_with_passphrase, derive_bitcoin_private_key_from_mnemonic_with_passphrase, derive_bitcoin_private_key_from_mnemonic_with_passphrase_at_index,
    derive_legacy_substrate_private_key_from_mnemonic_with_passphrase, derive_private_key_from_mnemonic, derive_private_key_from_mnemonic_path, derive_private_key_from_mnemonic_with_passphrase,
    derive_private_key_from_mnemonic_with_passphrase_at_index, derive_private_key_from_mnemonic_with_passphrase_for_account_path, supports_legacy_substrate_derivation, supports_sibling_account_derivation, validate_mnemonic_path,
};
pub use private_key::{
    ImportedPrivateKeyAccount, WalletContract, bitcoin_address_from_private_key_by_type, default_derivation_path, derive_account_from_private_key, derive_account_from_private_key_value, import_account_from_private_key,
    starknet_account_type, starknet_wallet_accounts, ton_wallet_accounts, ton_wallet_version,
};
pub use wallet_id::derive_wallet_id_from_account;

pub(crate) fn read_array<const N: usize>(bytes: &[u8], offset: usize) -> [u8; N] {
    let mut array = [0u8; N];
    array.copy_from_slice(&bytes[offset..offset + N]);
    array
}

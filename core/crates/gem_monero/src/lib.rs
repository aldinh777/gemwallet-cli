#[cfg(feature = "rpc")]
pub mod rpc;

mod scan;
mod sync_state;
pub use sync_state::{MoneroBalance, ScanCheckpoint, ScanState, ScanStateError, WalletTransfer};

pub use monero_wallet::address::SubaddressIndex;
pub use scan::{BlockScanError, BlockScanner, ScannedBlock, ScannedOutput};

use curve25519_dalek::{constants::ED25519_BASEPOINT_TABLE, scalar::Scalar};
use gem_encoding::encode_base58;
use gem_hash::keccak::keccak256;
use zeroize::Zeroizing;

const MAINNET_STANDARD_ADDRESS_PREFIX: u8 = 18;

fn wallet_scalars(private_key: &[u8; 32]) -> Option<(Zeroizing<Scalar>, Zeroizing<Scalar>)> {
    let spend_key = Zeroizing::new(Scalar::from_bytes_mod_order(*private_key));
    let spend_key_bytes = Zeroizing::new(spend_key.to_bytes());
    let view_key_hash = Zeroizing::new(keccak256(spend_key_bytes.as_ref()));
    let view_key = Zeroizing::new(Scalar::from_bytes_mod_order(*view_key_hash));
    if *spend_key == Scalar::ZERO || *view_key == Scalar::ZERO {
        return None;
    }

    Some((spend_key, view_key))
}

pub fn mainnet_address_from_bip32_key(private_key: &[u8; 32]) -> Option<String> {
    let (spend_key, view_key) = wallet_scalars(private_key)?;
    Some(mainnet_address(&spend_key, &view_key))
}

pub struct PrivateKeys {
    pub spend: Zeroizing<[u8; 32]>,
    pub view: Zeroizing<[u8; 32]>,
}

pub fn private_keys_for_address(private_key: &[u8; 32], address: &str) -> Option<PrivateKeys> {
    let (spend, view) = wallet_scalars(private_key)?;
    if mainnet_address(&spend, &view) != address {
        return None;
    }
    Some(PrivateKeys {
        spend: Zeroizing::new(spend.to_bytes()),
        view: Zeroizing::new(view.to_bytes()),
    })
}

fn mainnet_address(spend_key: &Scalar, view_key: &Scalar) -> String {
    let mut payload = [0; 69];
    payload[0] = MAINNET_STANDARD_ADDRESS_PREFIX;
    payload[1..33].copy_from_slice(&(spend_key * ED25519_BASEPOINT_TABLE).compress().to_bytes());
    payload[33..65].copy_from_slice(&(view_key * ED25519_BASEPOINT_TABLE).compress().to_bytes());
    let checksum = keccak256(&payload[..65]);
    payload[65..].copy_from_slice(&checksum[..4]);

    let mut address = String::with_capacity(95);
    for block in payload.chunks(8) {
        let first_nonzero = block.iter().position(|byte| *byte != 0).unwrap_or(block.len());
        let encoded = encode_base58(&block[first_nonzero..]);
        let width = if block.len() == 8 { 11 } else { 7 };
        address.extend(std::iter::repeat_n('1', width - encoded.len()));
        address.push_str(&encoded);
    }
    address
}

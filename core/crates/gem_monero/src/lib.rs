#[cfg(feature = "rpc")]
pub mod rpc;

mod scan;
mod sync_state;
pub use sync_state::{MoneroBalance, ScanCheckpoint, ScanState, ScanStateError, UnspentOutput, WalletTransfer};

pub use monero_wallet::address::SubaddressIndex;
pub use scan::{BlockScanError, BlockScanner, ScannedBlock, ScannedOutput, ScannedSpend};

use curve25519_dalek::{constants::ED25519_BASEPOINT_TABLE, scalar::Scalar};
use gem_encoding::encode_base58;
use gem_hash::keccak::keccak256;
use monero_wallet::{
    address::{AddressType, MoneroAddress, Network},
    ed25519::CompressedPoint,
};
use zeroize::Zeroizing;

const MAINNET_STANDARD_ADDRESS_PREFIX: u8 = 18;

pub fn validate_recipient(recipient: &str) -> bool {
    parse_recipient(recipient).is_some()
}

fn parse_recipient(recipient: &str) -> Option<MoneroAddress> {
    let address = MoneroAddress::from_str(Network::Mainnet, recipient).ok()?;
    if matches!(address.kind(), AddressType::Featured { .. }) || [address.spend(), address.view()].into_iter().any(|point| !point.into().is_torsion_free() || point.compress() == CompressedPoint::IDENTITY) {
        return None;
    }
    Some(address)
}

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

impl PrivateKeys {
    pub fn from_hex(spend: &str, view: &str) -> Option<Self> {
        fn parse(key: &str) -> Option<Zeroizing<[u8; 32]>> {
            if key.len() != 64 {
                return None;
            }
            let bytes = Zeroizing::new(gem_encoding::decode_hex(key).ok()?);
            Some(Zeroizing::new(bytes.as_slice().try_into().ok()?))
        }
        let spend = parse(spend)?;
        let view = parse(view)?;
        let (canonical, derived) = wallet_scalars(&spend)?;
        if canonical.as_bytes() != &*spend || derived.as_bytes() != &*view {
            return None;
        }
        Some(Self { spend, view })
    }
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

#[cfg(test)]
mod key_tests {
    use super::*;
    use gem_encoding::encode_hex;

    #[test]
    fn test_import_checks_both_monero_keys() {
        let (spend, view) = wallet_scalars(&[7; 32]).unwrap();
        let spend_hex = Zeroizing::new(encode_hex(spend.as_bytes()));
        let view_hex = Zeroizing::new(encode_hex(view.as_bytes()));
        let keys = PrivateKeys::from_hex(&spend_hex, &view_hex).unwrap();
        assert!(keys.spend.as_slice() == spend.as_bytes() && keys.view.as_slice() == view.as_bytes());
        assert!(PrivateKeys::from_hex(&view_hex, &spend_hex).is_none());
        assert!(PrivateKeys::from_hex(&spend_hex, &spend_hex).is_none());
        assert!(PrivateKeys::from_hex(&"00".repeat(32), &view_hex).is_none());
        assert!(PrivateKeys::from_hex("bad", &view_hex).is_none());
    }
}

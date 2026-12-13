use primitives::SignerError;
use signer::Ed25519KeyPair;

use super::transaction::{TonWallet, TonWalletVersion};
use crate::address::Address;

pub struct TonSigner {
    key_pair: Ed25519KeyPair,
    wallet: TonWallet,
}

impl TonSigner {
    pub fn new(private_key: &[u8]) -> Result<Self, SignerError> {
        let key_pair = Ed25519KeyPair::from_private_key(private_key)?;
        let wallet = TonWallet::new(key_pair.public_key_bytes, TonWalletVersion::V4R2)?;
        Ok(Self { key_pair, wallet })
    }

    pub fn for_sender(private_key: &[u8], sender: &str) -> Result<Self, SignerError> {
        let key_pair = Ed25519KeyPair::from_private_key(private_key)?;
        let wallet = TonWallet::for_address(key_pair.public_key_bytes, &Address::parse(sender)?)?;
        Ok(Self { key_pair, wallet })
    }

    pub fn wallet(&self) -> &TonWallet {
        &self.wallet
    }

    pub fn address(&self) -> &Address {
        &self.wallet.address
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.key_pair.public_key_bytes
    }

    pub fn sign(&self, digest: &[u8]) -> [u8; 64] {
        self.key_pair.sign(digest)
    }
}

pub struct TonSignResult {
    pub signature: Vec<u8>,
    pub public_key: Vec<u8>,
    pub timestamp: u64,
}

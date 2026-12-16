use std::sync::LazyLock;

use num_bigint::BigUint;
use primitives::SignerError;

use super::message::InternalMessage;
use crate::{
    address::Address,
    tvm::{BagOfCells, Cell, CellArc, CellBuilder, TvmError},
};

const BASE_WORKCHAIN: i32 = 0;
const V4R2_WALLET_ID: u32 = 0x29a9a317;
const MAINNET_W5_WALLET_ID: u32 = 0x7fffff11;
const ACTION_SEND_MSG: u32 = 0x0ec3c86d;
const W5_SIGNED_EXTERNAL: u32 = 0x7369676e;

static WALLET_V4R2_CODE: LazyLock<Result<CellArc, TvmError>> = LazyLock::new(|| BagOfCells::parse_base64_root(include_str!("wallet_v4r2_code.boc.b64").trim()));
static WALLET_W5_CODE: LazyLock<Result<CellArc, TvmError>> = LazyLock::new(|| BagOfCells::parse_base64_root(include_str!("wallet_w5_code.boc.b64").trim()));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TonWalletVersion {
    V4R2,
    W5,
}

impl TonWalletVersion {
    pub fn default_wallet_id(self) -> u32 {
        match self {
            Self::V4R2 => V4R2_WALLET_ID,
            Self::W5 => MAINNET_W5_WALLET_ID,
        }
    }
}

pub struct TonWallet {
    wallet_id: u32,
    pub version: TonWalletVersion,
    state_init: CellArc,
    pub address: Address,
}

impl TonWallet {
    pub fn new(public_key: [u8; 32], version: TonWalletVersion) -> Result<Self, SignerError> {
        Self::with_wallet_id(public_key, version, version.default_wallet_id())
    }

    pub fn with_wallet_id(public_key: [u8; 32], version: TonWalletVersion, wallet_id: u32) -> Result<Self, SignerError> {
        let state_init = Self::build_state_init(&public_key, version, wallet_id)?;
        Ok(Self {
            version,
            wallet_id,
            address: Address::new(BASE_WORKCHAIN, state_init.hash),
            state_init: state_init.into_arc(),
        })
    }

    pub fn for_address(public_key: [u8; 32], address: &Address) -> Result<Self, SignerError> {
        Self::for_address_with_id(public_key, address, None)
    }

    pub fn for_address_with_id(public_key: [u8; 32], address: &Address, wallet_id: Option<u32>) -> Result<Self, SignerError> {
        for version in [TonWalletVersion::V4R2, TonWalletVersion::W5] {
            let wallet = Self::with_wallet_id(public_key, version, wallet_id.unwrap_or_else(|| version.default_wallet_id()))?;
            if wallet.address == *address {
                return Ok(wallet);
            }
        }
        SignerError::invalid_input_err("TON sender does not match signing key")
    }

    pub fn state_init_base64(&self) -> Result<String, SignerError> {
        Ok(BagOfCells::from_shared_root(self.state_init.clone()).to_base64(true)?)
    }

    pub(super) fn build_external_body(&self, expire_at: u32, sequence: u32, messages: &[InternalMessage]) -> Result<Cell, SignerError> {
        let mut builder = CellBuilder::new();
        if self.version == TonWalletVersion::W5 {
            let mut actions = CellBuilder::new().end_cell()?;
            for message in messages {
                actions = CellBuilder::new()
                    .store_child(actions)?
                    .store_u32(32, ACTION_SEND_MSG)?
                    .store_u8(8, message.mode)?
                    .store_child(message.message.clone())?
                    .end_cell()?;
            }
            return Ok(builder
                .store_u32(32, W5_SIGNED_EXTERNAL)?
                .store_u32(32, self.wallet_id)?
                .store_u32(32, expire_at)?
                .store_u32(32, sequence)?
                .store_bit(true)?
                .store_child(actions)?
                .store_bit(false)?
                .end_cell()?);
        }
        builder.store_u32(32, self.wallet_id)?.store_u32(32, expire_at)?.store_u32(32, sequence)?.store_u8(8, 0)?;
        for message in messages {
            builder.store_u8(8, message.mode)?.store_child(message.message.clone())?;
        }
        Ok(builder.end_cell()?)
    }

    pub(super) fn build_transaction(&self, include_state_init: bool, signed_body: Cell) -> Result<Cell, SignerError> {
        let mut builder = CellBuilder::new();
        builder.store_u8(2, 0b10)?.store_null_address()?.store_address(&self.address)?.store_coins(&BigUint::from(0u8))?;

        if include_state_init {
            builder.store_bit(true)?.store_bit(true)?.store_reference(&self.state_init)?;
        } else {
            builder.store_bit(false)?;
        }
        builder.store_bit(true)?.store_child(signed_body)?;
        Ok(builder.end_cell()?)
    }

    fn build_state_init(public_key: &[u8; 32], version: TonWalletVersion, wallet_id: u32) -> Result<Cell, SignerError> {
        let mut builder = CellBuilder::new();
        let code = match version {
            TonWalletVersion::V4R2 => {
                builder.store_u32(32, 0)?.store_u32(32, wallet_id)?;
                &WALLET_V4R2_CODE
            }
            TonWalletVersion::W5 => {
                builder.store_bit(true)?.store_u32(32, 0)?.store_u32(32, wallet_id)?;
                &WALLET_W5_CODE
            }
        }
        .as_ref()
        .map_err(Clone::clone)?;
        let data = builder.store_slice(public_key)?.store_bit(false)?.end_cell()?.into_arc();

        Self::state_init(code, &data)
    }

    pub fn address_from_bocs(code: &str, data: &str) -> Result<Address, SignerError> {
        let code = BagOfCells::parse_base64_root(code).map_err(|_| SignerError::invalid_input("TON code BOC must be single-root base64."))?;
        let data = BagOfCells::parse_base64_root(data).map_err(|_| SignerError::invalid_input("TON data BOC must be single-root base64."))?;
        Ok(Address::new(BASE_WORKCHAIN, Self::state_init(&code, &data)?.hash))
    }

    fn state_init(code: &CellArc, data: &CellArc) -> Result<Cell, SignerError> {
        Ok(CellBuilder::new()
            .store_bit(false)?
            .store_bit(false)?
            .store_bit(true)?
            .store_bit(true)?
            .store_bit(false)?
            .store_reference(code)?
            .store_reference(data)?
            .end_cell()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::hex;

    #[test]
    fn test_wallet_id_in_state_and_signed_payload() {
        for (version, offset) in [(TonWalletVersion::V4R2, 0), (TonWalletVersion::W5, 4)] {
            let key = [42; 32];
            let wallet = TonWallet::with_wallet_id(key, version, u32::MAX).unwrap();
            assert_ne!(wallet.address, TonWallet::new(key, version).unwrap().address);
            assert!(TonWallet::for_address_with_id(key, &wallet.address, Some(0)).is_err());
            assert_eq!(TonWallet::for_address_with_id(key, &wallet.address, Some(u32::MAX)).unwrap().version, version);
            let body = wallet.build_external_body(1, 2, &[]).unwrap();
            assert_eq!(&body.data[offset..offset + 4], &u32::MAX.to_be_bytes());
        }
    }

    #[test]
    fn test_address_from_bocs() {
        for version in [TonWalletVersion::V4R2, TonWalletVersion::W5] {
            let wallet = TonWallet::new([42; 32], version).unwrap();
            let code = BagOfCells::from_shared_root(wallet.state_init.references[0].clone()).to_base64(true).unwrap();
            let data = BagOfCells::from_shared_root(wallet.state_init.references[1].clone()).to_base64(false).unwrap();
            assert_eq!(TonWallet::address_from_bocs(&code, &data).unwrap(), wallet.address);
            assert_ne!(TonWallet::address_from_bocs(&data, &code).unwrap(), wallet.address);
            assert!(TonWallet::address_from_bocs("invalid", &data).is_err());
            assert!(TonWallet::address_from_bocs(&code, "AA==").is_err());
        }
    }

    #[test]
    fn test_wallet_state_init() {
        let public_key = hex::decode("d369452197c2a56481e5e2d3e8bf03de2349f67a63151956822208c2334adee2").unwrap().try_into().unwrap();
        let wallet = TonWallet::new(public_key, TonWalletVersion::V4R2).unwrap();
        assert_eq!(wallet.address.encode_non_bounceable(), "UQD-E9MxmtMJhnkRdi0tLoZ_TK0xr2WoxD5g2adbjE0G50Ud");

        let state_init = BagOfCells::parse_base64_root(&wallet.state_init_base64().unwrap()).unwrap();
        assert_eq!(state_init.hash, *wallet.address.hash_part());
    }
}

use std::sync::LazyLock;

use num_bigint::BigUint;
use primitives::SignerError;

use super::message::InternalMessage;
use crate::{
    address::Address,
    tvm::{BagOfCells, Cell, CellArc, CellBuilder, TvmError},
};

const BASE_WORKCHAIN: i32 = 0;
const V4R2_WALLET_ID: i32 = 0x29a9a317;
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

pub struct TonWallet {
    pub version: TonWalletVersion,
    state_init: CellArc,
    pub address: Address,
}

impl TonWallet {
    pub fn new(public_key: [u8; 32], version: TonWalletVersion) -> Result<Self, SignerError> {
        let state_init = Self::build_state_init(&public_key, version)?;
        Ok(Self {
            version,
            address: Address::new(BASE_WORKCHAIN, state_init.hash),
            state_init: state_init.into_arc(),
        })
    }

    pub fn for_address(public_key: [u8; 32], address: &Address) -> Result<Self, SignerError> {
        for version in [TonWalletVersion::V4R2, TonWalletVersion::W5] {
            let wallet = Self::new(public_key, version)?;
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
                .store_u32(32, MAINNET_W5_WALLET_ID)?
                .store_u32(32, expire_at)?
                .store_u32(32, sequence)?
                .store_bit(true)?
                .store_child(actions)?
                .store_bit(false)?
                .end_cell()?);
        }
        builder.store_i32(32, V4R2_WALLET_ID)?.store_u32(32, expire_at)?.store_u32(32, sequence)?.store_u8(8, 0)?;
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

    fn build_state_init(public_key: &[u8; 32], version: TonWalletVersion) -> Result<Cell, SignerError> {
        let mut builder = CellBuilder::new();
        let code = match version {
            TonWalletVersion::V4R2 => {
                builder.store_u32(32, 0)?.store_i32(32, V4R2_WALLET_ID)?;
                &WALLET_V4R2_CODE
            }
            TonWalletVersion::W5 => {
                builder.store_bit(true)?.store_u32(32, 0)?.store_u32(32, MAINNET_W5_WALLET_ID)?;
                &WALLET_W5_CODE
            }
        }
        .as_ref()
        .map_err(Clone::clone)?;
        let data = builder.store_slice(public_key)?.store_bit(false)?.end_cell()?.into_arc();

        Ok(CellBuilder::new()
            .store_bit(false)?
            .store_bit(false)?
            .store_bit(true)?
            .store_bit(true)?
            .store_bit(false)?
            .store_reference(code)?
            .store_reference(&data)?
            .end_cell()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::hex;

    #[test]
    fn test_wallet_state_init() {
        let public_key = hex::decode("d369452197c2a56481e5e2d3e8bf03de2349f67a63151956822208c2334adee2").unwrap().try_into().unwrap();
        let wallet = TonWallet::new(public_key, TonWalletVersion::V4R2).unwrap();
        assert_eq!(wallet.address.encode_non_bounceable(), "UQD-E9MxmtMJhnkRdi0tLoZ_TK0xr2WoxD5g2adbjE0G50Ud");

        let state_init = BagOfCells::parse_base64_root(&wallet.state_init_base64().unwrap()).unwrap();
        assert_eq!(state_init.hash, *wallet.address.hash_part());
    }
}

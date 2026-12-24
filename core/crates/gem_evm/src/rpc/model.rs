use alloy_primitives::B256;
use alloy_sol_types::SolEvent;
use num_bigint::{BigInt, BigUint};
use primitives::{
    AssetId, Chain, EVMChain, TransactionState,
    contract_constants::{ARC_SYSTEM_LOG_ADDRESS, EVM_ZERO_BLOCK_HASH, ZKSYNC_L2_BASE_TOKEN_ADDRESS},
    decode_hex,
    transaction_metadata_types::TransactionAssetTransfer,
};
use serde::{Deserialize, Serialize};
use serde_serializers::{bigint_from_hex_str, deserialize_biguint_from_hex_str, deserialize_biguint_from_option_hex_str, deserialize_u64_from_str, deserialize_u64_from_str_or_int};
use std::{borrow::Cow, collections::HashMap, str::FromStr};

use super::transaction_payload::{Erc20TransferPayload, TRANSFER_TOPIC};

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub transactions: Vec<Transaction>,
    #[serde(deserialize_with = "deserialize_biguint_from_hex_str")]
    pub timestamp: BigUint,
}

#[derive(Debug, Deserialize)]
pub struct BlockHeader {
    #[serde(deserialize_with = "deserialize_biguint_from_hex_str")]
    pub timestamp: BigUint,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Transaction {
    pub from: String,
    #[serde(deserialize_with = "deserialize_u64_from_str_or_int")]
    pub gas: u64,
    pub hash: String,
    #[serde(default)]
    pub input: String,
    pub to: Option<String>,
    #[serde(default, deserialize_with = "deserialize_biguint_from_hex_str")]
    pub value: BigUint,
    #[serde(default)]
    pub(crate) calls: Option<Vec<TransactionCall>>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TransactionCall {
    pub(crate) to: Option<String>,
    #[serde(default, deserialize_with = "deserialize_biguint_from_hex_str")]
    pub(crate) value: BigUint,
    pub(crate) input: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TransactionReceipt {
    #[serde(deserialize_with = "deserialize_biguint_from_hex_str")]
    pub gas_used: BigUint,
    #[serde(deserialize_with = "deserialize_biguint_from_hex_str")]
    pub effective_gas_price: BigUint,
    #[serde(default, deserialize_with = "deserialize_biguint_from_option_hex_str")]
    pub l1_fee: Option<BigUint>,
    pub logs: Vec<Log>,
    pub status: String,
    pub block_hash: String,
    #[serde(default, deserialize_with = "deserialize_u64_from_str")]
    pub block_number: u64,
    #[serde(default)]
    pub fee_token: Option<String>,
}

impl TransactionReceipt {
    pub fn strip_system_logs(&self, chain: Chain) -> Cow<'_, Self> {
        let Some(system_address) = Self::system_log_address(chain) else {
            return Cow::Borrowed(self);
        };
        Cow::Owned(Self {
            logs: self.logs.iter().filter(|log| !log.address.eq_ignore_ascii_case(system_address)).cloned().collect(),
            ..self.clone()
        })
    }

    fn system_log_address(chain: Chain) -> Option<&'static str> {
        match chain {
            Chain::Arc => Some(ARC_SYSTEM_LOG_ADDRESS),
            _ if EVMChain::from_chain(chain).is_some_and(|chain| chain.is_zkstack()) => Some(ZKSYNC_L2_BASE_TOKEN_ADDRESS),
            _ => None,
        }
    }

    pub fn get_fee(&self) -> BigUint {
        let fee = self.gas_used.clone() * self.effective_gas_price.clone();
        if let Some(l1_fee) = self.l1_fee.clone() {
            return fee + l1_fee;
        }
        fee
    }

    pub fn has_valid_block_reference(&self) -> bool {
        self.block_number != 0 && self.block_hash != EVM_ZERO_BLOCK_HASH
    }

    pub fn get_state(&self) -> TransactionState {
        if !self.has_valid_block_reference() {
            return TransactionState::Pending;
        }

        match self.status.as_str() {
            "0x1" => TransactionState::Confirmed,
            "0x0" => TransactionState::Reverted,
            _ => TransactionState::Pending,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Log {
    pub address: String,
    pub topics: Vec<String>,
    pub data: String,
    #[serde(default)]
    pub transaction_hash: Option<String>,
}

impl Log {
    pub const ERC20_TRANSFER_TOPIC: &'static str = TRANSFER_TOPIC;

    pub fn erc20_transfer(&self, chain: Chain) -> Option<TransactionAssetTransfer> {
        if self.data.strip_prefix("0x")?.len() != 64 || self.topics.iter().skip(1).any(|topic| topic.len() != 66 || !topic.starts_with("0x000000000000000000000000")) {
            return None;
        }
        let transfer = Erc20TransferPayload::from_log(self)?;
        Some(TransactionAssetTransfer {
            asset_id: AssetId::token(chain, transfer.contract_address),
            from: transfer.from,
            to: transfer.to,
            value: transfer.value,
        })
    }

    pub fn decode_event<E: SolEvent>(&self) -> Option<E> {
        let topics = self.topics.iter().map(|topic| B256::from_str(topic)).collect::<Result<Vec<_>, _>>().ok()?;
        E::decode_raw_log_validate(topics, &decode_hex(&self.data).ok()?).ok()
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceCallResult {
    #[serde(default)]
    pub state_diff: HashMap<String, StateChange>,
    #[serde(default)]
    pub trace: Vec<TraceCallEntry>,
}

impl TraceCallResult {
    pub fn root_call_error(&self) -> Option<&str> {
        self.trace.iter().find(|entry| entry.trace_address.is_empty())?.error.as_deref()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceCallEntry {
    pub action: TraceCallAction,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub trace_address: Vec<usize>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceCallAction {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub input: String,
    #[serde(default)]
    pub call_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateChange {
    pub balance: Diff<String>,
}

impl StateChange {
    pub fn balance_change(&self) -> Option<(BigInt, BigInt)> {
        let Diff::Change(change) = &self.balance else { return None };
        let from = bigint_from_hex_str(&change.from_to.from).ok()?;
        let to = bigint_from_hex_str(&change.from_to.to).ok()?;
        Some((from, to))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Diff<T> {
    Change(Change<T>),
    Add(Add<T>),
    Delete(Delete<T>),
    Keep(String),
}

#[derive(Debug, Clone, Deserialize)]
pub struct Change<T> {
    #[serde(rename = "*")]
    pub from_to: FromTo<T>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Add<T> {
    #[serde(rename = "+")]
    pub value: T,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Delete<T> {
    #[serde(rename = "-")]
    pub value: T,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FromTo<T> {
    pub from: T,
    pub to: T,
}

#[cfg(test)]
mod tests {
    use primitives::testkit::json_rpc::load_json_rpc_result;

    use super::*;

    #[test]
    fn test_erc20_transfer_requires_canonical_words() {
        let tx = Transaction::mock();
        let mut log = Log::mock_erc20_transfer(&tx.from, &tx.from, &tx.from, 42);
        assert_eq!(log.erc20_transfer(Chain::Ethereum).unwrap().value, BigUint::from(42u32));
        log.data.push_str("00");
        assert_eq!(log.erc20_transfer(Chain::Ethereum), None);
        log.data.truncate(66);
        log.topics[1].replace_range(2..3, "1");
        assert_eq!(log.erc20_transfer(Chain::Ethereum), None);
    }

    #[test]
    fn test_root_call_error_detects_top_level_revert_only() {
        let reverted_root: TraceCallResult = load_json_rpc_result(include_str!("../../testdata/trace_call_reverted_root.json"));
        assert_eq!(reverted_root.root_call_error(), Some("Reverted"));

        let reverted_subcall_only: TraceCallResult = load_json_rpc_result(include_str!("../../testdata/trace_call_subcall_reverted.json"));
        assert_eq!(reverted_subcall_only.root_call_error(), None);
    }

    #[test]
    fn test_trace_call_result_tolerates_selfdestruct_action() {
        let trace: TraceCallResult = load_json_rpc_result(include_str!("../../testdata/trace_call_selfdestruct_action.json"));

        let entry = &trace.trace[0];
        assert_eq!(entry.action.from, "");
        assert_eq!(entry.action.call_type, None);
    }
}

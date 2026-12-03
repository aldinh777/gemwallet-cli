use serde::{Deserialize, Serialize};

use crate::address::parse_felt;

// Based on Starknet mainnet INVOKE receipt: ~1.07M l2_gas and 256 l1_data_gas.
pub const INVOKE_L2_GAS_BOUND: u128 = 2_000_000;
pub const INVOKE_L1_DATA_GAS_BOUND: u128 = 512;
pub const DEPLOY_L2_GAS_BOUND: u128 = 2_500_000;
pub const DEPLOY_L1_DATA_GAS_BOUND: u128 = 512;

pub fn parse_felt_u128(value: &str) -> Option<u128> {
    let felt = parse_felt(value).ok()?;
    let bytes = felt.to_bytes_be();
    if bytes[..16].iter().any(|&b| b != 0) {
        return None;
    }
    Some(u128::from_be_bytes(bytes[16..32].try_into().ok()?))
}

#[derive(Debug, Clone, Serialize)]
pub struct StarknetFunctionCall {
    pub contract_address: String,
    pub entry_point_selector: String,
    pub calldata: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StarknetGasPrice {
    pub price_in_wei: String,
    pub price_in_fri: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StarknetBlockWithTxHashes {
    pub block_hash: Option<String>,
    pub block_number: Option<u64>,
    pub timestamp: Option<u64>,
    pub l1_gas_price: StarknetGasPrice,
    pub l2_gas_price: Option<StarknetGasPrice>,
    pub l1_data_gas_price: Option<StarknetGasPrice>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StarknetEventsFilter {
    pub from_block: StarknetBlockId,
    pub to_block: StarknetBlockId,
    pub address: String,
    pub keys: Vec<Vec<String>>,
    pub chunk_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum StarknetBlockId {
    Tag(String),
    Number { block_number: u64 },
}

#[derive(Debug, Clone, Deserialize)]
pub struct StarknetEmittedEvent {
    pub from_address: String,
    pub keys: Vec<String>,
    pub data: Vec<String>,
    pub block_number: Option<u64>,
    pub transaction_hash: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StarknetEventsPage {
    #[serde(default)]
    pub events: Vec<StarknetEmittedEvent>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StarknetTxReceipt {
    pub transaction_hash: String,
    pub actual_fee: Option<StarknetActualFee>,
    pub finality_status: Option<String>,
    pub execution_status: Option<String>,
    pub block_number: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StarknetActualFee {
    pub amount: String,
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StarknetInvokeOrDeployResult {
    pub transaction_hash: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StarknetTxStatusResponse {
    pub finality_status: Option<String>,
    pub execution_status: Option<String>,
    pub failure_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StarknetResourceBound {
    pub max_amount: String,
    pub max_price_per_unit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StarknetResourceBoundsMapping {
    pub l1_gas: StarknetResourceBound,
    pub l2_gas: StarknetResourceBound,
    pub l1_data_gas: StarknetResourceBound,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StarknetBroadcastedInvokeV3 {
    #[serde(rename = "type")]
    pub tx_type: String,
    pub sender_address: String,
    pub calldata: Vec<String>,
    pub version: String,
    pub signature: Vec<String>,
    pub nonce: String,
    pub resource_bounds: StarknetResourceBoundsMapping,
    pub tip: String,
    pub paymaster_data: Vec<String>,
    pub account_deployment_data: Vec<String>,
    pub nonce_data_availability_mode: String,
    pub fee_data_availability_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StarknetBroadcastedDeployAccountV3 {
    #[serde(rename = "type")]
    pub tx_type: String,
    pub version: String,
    pub signature: Vec<String>,
    pub nonce: String,
    pub contract_address_salt: String,
    pub constructor_calldata: Vec<String>,
    pub class_hash: String,
    pub resource_bounds: StarknetResourceBoundsMapping,
    pub tip: String,
    pub paymaster_data: Vec<String>,
    pub nonce_data_availability_mode: String,
    pub fee_data_availability_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StarknetSignedBundle {
    pub deploy_account: Option<StarknetBroadcastedDeployAccountV3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invoke: Option<StarknetBroadcastedInvokeV3>,
}

use serde::{Deserialize, Serialize};

pub const ICP_BLOCKCHAIN: &str = "Internet Computer";
pub const ICP_NETWORK_ID: &str = "00000000000000020101";
pub const ICP_SYMBOL: &str = "ICP";
pub const ICP_DECIMALS: u8 = 8;
pub const ICP_FEE_E8S: u64 = 10_000;
pub const ICP_LEDGER_CANISTER_ID_BYTES: [u8; 10] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x01, 0x01];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IcpSignedBundle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canister: Option<String>,
    pub request_id: String,
    pub call_envelope_hex: String,
    pub read_state_envelope_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaNetworkIdentifier {
    pub blockchain: String,
    pub network: String,
}

#[derive(Deserialize)]
pub struct RosettaNetworkList {
    pub network_identifiers: Vec<RosettaNetworkIdentifier>,
}

impl Default for RosettaNetworkIdentifier {
    fn default() -> Self {
        Self {
            blockchain: ICP_BLOCKCHAIN.to_string(),
            network: ICP_NETWORK_ID.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaAccountIdentifier {
    pub address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaNetworkStatusRequest {
    pub network_identifier: RosettaNetworkIdentifier,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaBlockIdentifier {
    pub index: u64,
    #[serde(default)]
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaSyncStatus {
    pub current_index: Option<u64>,
    pub target_index: Option<u64>,
    pub synced: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaNetworkStatusResponse {
    pub current_block_identifier: RosettaBlockIdentifier,
    pub current_block_timestamp: u64,
    pub sync_status: Option<RosettaSyncStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaBalanceRequest {
    pub network_identifier: RosettaNetworkIdentifier,
    pub account_identifier: RosettaAccountIdentifier,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaCurrency {
    pub symbol: String,
    pub decimals: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaAmount {
    pub value: String,
    pub currency: Option<RosettaCurrency>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaBalanceResponse {
    pub block_identifier: RosettaBlockIdentifier,
    pub balances: Vec<RosettaAmount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaTransactionIdentifier {
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaSearchTransactionsRequest {
    pub network_identifier: RosettaNetworkIdentifier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_identifier: Option<RosettaAccountIdentifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transaction_identifier: Option<RosettaTransactionIdentifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaBlockIndexIdentifier {
    pub index: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaBlockRequest {
    pub network_identifier: RosettaNetworkIdentifier,
    pub block_identifier: RosettaBlockIndexIdentifier,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaOperation {
    #[serde(rename = "type")]
    pub op_type: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub account: Option<RosettaAccountIdentifier>,
    #[serde(default)]
    pub amount: Option<RosettaAmount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaTransactionMetadata {
    #[serde(default)]
    pub block_height: Option<u64>,
    #[serde(default)]
    pub memo: Option<u64>,
    #[serde(default)]
    pub timestamp: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaTransaction {
    pub transaction_identifier: RosettaTransactionIdentifier,
    #[serde(default)]
    pub operations: Vec<RosettaOperation>,
    #[serde(default)]
    pub metadata: Option<RosettaTransactionMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaTransactionEntry {
    pub block_identifier: RosettaBlockIdentifier,
    pub transaction: RosettaTransaction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaSearchTransactionsResponse {
    #[serde(default)]
    pub transactions: Vec<RosettaTransactionEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaBlock {
    pub block_identifier: RosettaBlockIdentifier,
    #[serde(default)]
    pub timestamp: u64,
    #[serde(default)]
    pub transactions: Vec<RosettaTransaction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosettaBlockResponse {
    pub block: Option<RosettaBlock>,
}

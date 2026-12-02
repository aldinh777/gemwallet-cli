use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaBalanceResponse {
    pub address: String,
    pub balance: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaBlockDagInfo {
    pub network_name: String,
    pub block_count: String,
    pub virtual_daa_score: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaFeeBucket {
    pub feerate: f64,
    pub estimated_seconds: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaFeeEstimateResponse {
    pub priority_bucket: KaspaFeeBucket,
    #[serde(default)]
    pub normal_buckets: Vec<KaspaFeeBucket>,
    #[serde(default)]
    pub low_buckets: Vec<KaspaFeeBucket>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaUtxoResponse {
    pub address: String,
    pub outpoint: KaspaOutpoint,
    pub utxo_entry: KaspaUtxoEntry,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaOutpoint {
    pub transaction_id: String,
    pub index: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaUtxoEntry {
    pub amount: String,
    pub script_public_key: KaspaScriptPublicKey,
    pub block_daa_score: Option<String>,
    #[serde(default)]
    pub is_coinbase: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaScriptPublicKey {
    #[serde(default)]
    pub version: u16,
    pub script_public_key: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KaspaTransactionResponse {
    pub transaction_id: String,
    #[serde(default)]
    pub block_time: Option<u64>,
    #[serde(default)]
    pub is_accepted: Option<bool>,
    #[serde(default)]
    pub inputs: Vec<KaspaTxInputResponse>,
    #[serde(default)]
    pub outputs: Vec<KaspaTxOutputResponse>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KaspaTxInputResponse {
    pub previous_outpoint_hash: Option<String>,
    pub previous_outpoint_address: Option<String>,
    pub previous_outpoint_amount: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KaspaTxOutputResponse {
    pub amount: u64,
    pub script_public_key_address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaSubmitTransactionRequest {
    pub transaction: KaspaSubmitTxModel,
    #[serde(default)]
    pub allow_orphan: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaSubmitTxModel {
    pub version: u16,
    pub inputs: Vec<KaspaSubmitTxInput>,
    pub outputs: Vec<KaspaSubmitTxOutput>,
    pub lock_time: u64,
    pub subnetwork_id: String,
    pub gas: u64,
    pub payload: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaSubmitTxInput {
    pub previous_outpoint: KaspaSubmitTxOutpoint,
    pub signature_script: String,
    pub sequence: u64,
    pub sig_op_count: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaSubmitTxOutpoint {
    pub transaction_id: String,
    pub index: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaSubmitTxOutput {
    pub amount: u64,
    pub script_public_key: KaspaScriptPublicKey,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KaspaSubmitTransactionResponse {
    pub transaction_id: Option<String>,
    pub error: Option<String>,
}

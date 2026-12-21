use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct EsploraAddress {
    pub chain_stats: EsploraStats,
    pub mempool_stats: EsploraStats,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EsploraStats {
    pub funded_txo_sum: u64,
    pub spent_txo_sum: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EsploraUtxo {
    pub txid: String,
    pub vout: i32,
    pub value: u64,
    pub status: Option<EsploraStatus>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EsploraRecommendedFees {
    pub fastest_fee: u64,
    pub half_hour_fee: u64,
    pub hour_fee: u64,
    pub economy_fee: u64,
    pub minimum_fee: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EsploraStatus {
    pub confirmed: bool,
    pub block_height: Option<u64>,
    pub block_time: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EsploraPrevout {
    pub scriptpubkey_address: Option<String>,
    pub value: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EsploraVin {
    #[serde(default)]
    pub is_coinbase: bool,
    pub prevout: Option<EsploraPrevout>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EsploraVout {
    pub scriptpubkey_address: Option<String>,
    pub value: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EsploraTransaction {
    pub txid: String,
    pub fee: Option<u64>,
    pub vin: Vec<EsploraVin>,
    pub vout: Vec<EsploraVout>,
    pub status: EsploraStatus,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EsploraBlock {
    pub id: String,
    pub height: u64,
}

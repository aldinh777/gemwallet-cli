use gem_client::{ContentType, Target};

#[derive(Clone, Debug)]
pub enum MempoolTarget {
    TipHeight,
    LatestBlocks,
    BlocksFromHeight { height: u64 },
    BlockTransactions { hash: String },
    Address { address: String },
    AddressUtxos { address: String },
    AddressTransactions { address: String },
    AddressTransactionsAfter { address: String, last_seen_txid: String },
    Transaction { txid: String },
    RecommendedFees,
    BroadcastTransaction,
}

impl Target for MempoolTarget {
    fn path(&self) -> String {
        match self {
            Self::TipHeight => "/api/blocks/tip/height".to_string(),
            Self::LatestBlocks => "/api/v1/blocks".to_string(),
            Self::BlocksFromHeight { height } => format!("/api/v1/blocks/{height}"),
            Self::BlockTransactions { hash } => format!("/api/block/{hash}/txs"),
            Self::Address { address } => format!("/api/address/{address}"),
            Self::AddressUtxos { address } => format!("/api/address/{address}/utxo"),
            Self::AddressTransactions { address } => format!("/api/address/{address}/txs"),
            Self::AddressTransactionsAfter { address, last_seen_txid } => {
                format!("/api/address/{address}/txs/chain/{last_seen_txid}")
            }
            Self::Transaction { txid } => format!("/api/tx/{txid}"),
            Self::RecommendedFees => "/api/v1/fees/recommended".to_string(),
            Self::BroadcastTransaction => "/api/tx".to_string(),
        }
    }

    fn content_type(&self) -> ContentType {
        match self {
            Self::BroadcastTransaction => ContentType::TextPlain,
            _ => ContentType::ApplicationJson,
        }
    }
}

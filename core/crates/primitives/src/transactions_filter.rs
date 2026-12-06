use serde::{Deserialize, Serialize};

use crate::{AssetId, Chain, DateTime, TransactionState, TransactionType};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionsFilter {
    pub asset_id: Option<AssetId>,
    pub chains: Vec<Chain>,
    pub transaction_types: Vec<TransactionType>,
    pub states: Vec<TransactionState>,
    pub asset_rank_greater_than: Option<i32>,
    pub created_from: Option<DateTime>,
}

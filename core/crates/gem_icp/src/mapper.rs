use num_bigint::BigUint;
use primitives::{AssetBalance, Chain, DateTime, FeePriority, FeeRate, GasPriceType, Transaction, TransactionState, TransactionType};

use crate::model::{ICP_FEE_E8S, RosettaTransactionEntry};

pub fn map_balance(amount: BigUint) -> AssetBalance {
    AssetBalance::new(Chain::InternetComputer.as_asset_id(), amount)
}

pub fn default_fee_rates() -> Vec<FeeRate> {
    vec![FeeRate::new(FeePriority::Normal, GasPriceType::regular(ICP_FEE_E8S))]
}

pub fn map_transaction_entry(entry: RosettaTransactionEntry) -> Option<Transaction> {
    let tx = entry.transaction;
    let hash = tx.transaction_identifier.hash;
    if hash.is_empty() {
        return None;
    }

    let mut from = String::new();
    let mut to = String::new();
    let mut value = BigUint::ZERO;
    let mut fee = BigUint::from(ICP_FEE_E8S);
    let mut has_fee_op = false;
    let mut any_reverted = false;
    let mut all_completed = !tx.operations.is_empty();

    for op in &tx.operations {
        match op.status.as_deref() {
            Some("COMPLETED") => {}
            Some("FAILED" | "REVERTED") => {
                any_reverted = true;
                all_completed = false;
            }
            _ => all_completed = false,
        }

        let account = op.account.as_ref().map(|a| a.address.as_str()).unwrap_or_default();
        let amount_raw = op.amount.as_ref().map(|a| a.value.as_str()).unwrap_or("0");

        match op.op_type.as_str() {
            "TRANSACTION" => {
                if let Some(abs) = amount_raw.strip_prefix('-') {
                    if from.is_empty() {
                        from = account.to_string();
                    }
                    if value == BigUint::ZERO {
                        value = abs.parse::<BigUint>().unwrap_or(BigUint::ZERO);
                    }
                } else {
                    if to.is_empty() {
                        to = account.to_string();
                    }
                    value = amount_raw.parse::<BigUint>().unwrap_or(value);
                }
            }
            "MINT" => {
                to = account.to_string();
                value = amount_raw.trim_start_matches('-').parse::<BigUint>().unwrap_or(BigUint::ZERO);
                if !has_fee_op {
                    fee = BigUint::ZERO;
                }
            }
            "BURN" => {
                from = account.to_string();
                value = amount_raw.trim_start_matches('-').parse::<BigUint>().unwrap_or(BigUint::ZERO);
                if !has_fee_op {
                    fee = BigUint::ZERO;
                }
            }
            "FEE" => {
                has_fee_op = true;
                fee = amount_raw.trim_start_matches('-').parse::<BigUint>().unwrap_or(BigUint::ZERO);
            }
            _ => {}
        }
    }

    let state = if any_reverted {
        TransactionState::Reverted
    } else if all_completed {
        TransactionState::Confirmed
    } else {
        TransactionState::Pending
    };

    let memo = tx.metadata.as_ref().and_then(|m| m.memo).filter(|&m| m > 0).map(|m| m.to_string());
    let created_at = tx.metadata.as_ref().and_then(|m| m.timestamp).map(|ns| DateTime::from_timestamp((ns / 1_000_000_000) as i64)).unwrap_or(DateTime::UNIX_EPOCH);

    let asset_id = Chain::InternetComputer.as_asset_id();
    Some(Transaction::new(hash, asset_id.clone(), from, to, None, TransactionType::Transfer, state, fee, asset_id, value, memo, None, created_at))
}

pub fn map_transaction_state(entry: Option<&RosettaTransactionEntry>) -> TransactionState {
    let Some(entry) = entry else {
        return TransactionState::Pending;
    };
    let ops = &entry.transaction.operations;
    if ops.is_empty() {
        return TransactionState::Pending;
    }
    if ops.iter().any(|op| matches!(op.status.as_deref(), Some("FAILED" | "REVERTED"))) {
        return TransactionState::Reverted;
    }
    if ops.iter().all(|op| op.status.as_deref() == Some("COMPLETED")) {
        TransactionState::Confirmed
    } else {
        TransactionState::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RosettaSearchTransactionsResponse;

    #[test]
    fn test_map_rosetta_transfer_transaction() {
        let raw = r#"{
            "transactions": [{
                "block_identifier": {"index": 40839483, "hash": "a0fa"},
                "transaction": {
                    "transaction_identifier": {"hash": "118718ceed375272eb5cdec9d2210dab9788d53bcff026bfd55853c47d132a71"},
                    "operations": [
                        {"type": "TRANSACTION", "status": "COMPLETED", "account": {"address": "from_addr"}, "amount": {"value": "-11000"}},
                        {"type": "TRANSACTION", "status": "COMPLETED", "account": {"address": "to_addr"}, "amount": {"value": "11000"}},
                        {"type": "FEE", "status": "COMPLETED", "account": {"address": "from_addr"}, "amount": {"value": "-10000"}}
                    ],
                    "metadata": {"block_height": 40839483, "memo": 1796216903216, "timestamp": 1796216903982938015}
                }
            }]
        }"#;
        let parsed: RosettaSearchTransactionsResponse = serde_json::from_str(raw).unwrap();
        let entry = parsed.transactions.into_iter().next().unwrap();
        let tx = map_transaction_entry(entry).unwrap();
        assert_eq!(tx.id.hash, "118718ceed375272eb5cdec9d2210dab9788d53bcff026bfd55853c47d132a71");
        assert_eq!(tx.from, "from_addr");
        assert_eq!(tx.to, "to_addr");
        assert_eq!(tx.value, BigUint::from(11_000u64));
        assert_eq!(tx.fee, BigUint::from(10_000u64));
        assert_eq!(tx.memo.as_deref(), Some("1796216903216"));
        assert_eq!(tx.state, TransactionState::Confirmed);
    }
}

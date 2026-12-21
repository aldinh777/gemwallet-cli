use std::error::Error;

use num_bigint::BigUint;
use primitives::{AssetBalance, Chain, DateTime, FeePriority, FeeRate, GasPriceType, Transaction, TransactionState, TransactionType, UTXO, transaction_utxo::TransactionUtxoInput};

use crate::model::{KaspaBalanceResponse, KaspaFeeEstimateResponse, KaspaTransactionResponse, KaspaUtxoResponse};

pub const KASPA_ESTIMATED_DEFAULT_MASS: u64 = 1_500;

pub fn map_balance(response: &KaspaBalanceResponse) -> AssetBalance {
    AssetBalance::new(Chain::Kaspa.as_asset_id(), BigUint::from(response.balance))
}

pub fn map_utxos(utxos: Vec<KaspaUtxoResponse>, address: &str) -> Result<Vec<UTXO>, Box<dyn Error + Send + Sync>> {
    utxos
        .into_iter()
        .map(|utxo| {
            Ok(UTXO {
                transaction_id: utxo.outpoint.transaction_id,
                vout: i32::try_from(utxo.outpoint.index)?,
                value: utxo.utxo_entry.amount.parse::<u64>()?.into(),
                address: address.to_string(),
            })
        })
        .collect()
}

pub fn map_fee_rates(estimate: &KaspaFeeEstimateResponse) -> Vec<FeeRate> {
    let to_rate = |feerate: f64| -> BigUint { BigUint::from(feerate.ceil().max(1.0) as u64) };
    let fast = to_rate(estimate.priority_bucket.feerate);
    let normal = to_rate(estimate.normal_buckets.first().map(|b| b.feerate).unwrap_or(estimate.priority_bucket.feerate));

    vec![FeeRate::new(FeePriority::Normal, GasPriceType::regular(normal)), FeeRate::new(FeePriority::Fast, GasPriceType::regular(fast))]
}

pub fn map_transactions(txs: Vec<KaspaTransactionResponse>) -> Vec<Transaction> {
    txs.into_iter().filter_map(map_transaction).collect()
}

pub fn map_transaction(tx: KaspaTransactionResponse) -> Option<Transaction> {
    let inputs: Vec<TransactionUtxoInput> = tx
        .inputs
        .iter()
        .filter_map(|input| {
            Some(TransactionUtxoInput {
                address: input.previous_outpoint_address.clone()?,
                value: BigUint::from(input.previous_outpoint_amount.unwrap_or(0)),
            })
        })
        .collect();

    let outputs: Vec<TransactionUtxoInput> = tx
        .outputs
        .iter()
        .filter_map(|output| {
            Some(TransactionUtxoInput {
                address: output.script_public_key_address.clone()?,
                value: BigUint::from(output.amount),
            })
        })
        .collect();

    if inputs.is_empty() || outputs.is_empty() {
        return None;
    }

    let total_in: BigUint = inputs.iter().map(|i| &i.value).sum();
    let total_out: BigUint = outputs.iter().map(|o| &o.value).sum();
    let fee = if total_in > total_out { total_in - &total_out } else { BigUint::ZERO };

    let state = if tx.is_accepted == Some(true) { TransactionState::Confirmed } else { TransactionState::Pending };
    let created_at = tx.block_time.map(|ms| DateTime::from_timestamp((ms / 1000) as i64)).unwrap_or(DateTime::UNIX_EPOCH);

    let asset_id = Chain::Kaspa.as_asset_id();
    Some(Transaction::new_with_utxo(
        tx.transaction_id,
        asset_id.clone(),
        TransactionType::Transfer,
        state,
        fee,
        asset_id,
        total_out,
        None,
        inputs.into(),
        outputs.into(),
        None,
        created_at,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{KaspaOutpoint, KaspaScriptPublicKey, KaspaUtxoEntry};

    #[test]
    fn test_invalid_output_rejects_the_list() {
        let output = |amount: &str, index| KaspaUtxoResponse {
            address: "address".into(),
            outpoint: KaspaOutpoint { transaction_id: "ab".repeat(32), index },
            utxo_entry: KaspaUtxoEntry {
                amount: amount.into(),
                script_public_key: KaspaScriptPublicKey {
                    version: 0,
                    script_public_key: String::new(),
                },
                block_daa_score: None,
                is_coinbase: false,
            },
        };
        assert_eq!(map_utxos(vec![output("5000", 0)], "address").unwrap()[0].value, BigUint::from(5000u32));
        assert!(map_utxos(vec![output("5000", 0), output("invalid", 1)], "address").is_err());
        assert!(map_utxos(vec![output("5000", u32::MAX)], "address").is_err());
    }
}

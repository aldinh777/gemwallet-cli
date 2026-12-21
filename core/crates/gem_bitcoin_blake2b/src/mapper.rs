use chain_traits::AccountOutput;
use num_bigint::{BigInt, BigUint};
use primitives::{AssetBalance, Balance, BitcoinChain, Chain, DateTime, FeePriority, FeeRate, FeeUnitType, GasPriceType, Transaction, TransactionState, TransactionType, TransactionUpdate, UTXO, transaction_utxo::TransactionUtxoInput};

use crate::models::{EsploraAddress, EsploraRecommendedFees, EsploraTransaction, EsploraUtxo};

pub fn map_balance(address: &EsploraAddress) -> AssetBalance {
    let available = BigUint::from(address.chain_stats.funded_txo_sum.saturating_sub(address.chain_stats.spent_txo_sum));
    let pending_unconfirmed = BigUint::from(address.mempool_stats.funded_txo_sum.saturating_sub(address.mempool_stats.spent_txo_sum));
    AssetBalance::new_balance(Chain::BitcoinBlake2b.as_asset_id(), Balance::with_pending_unconfirmed(available, pending_unconfirmed))
}

pub fn map_utxos(utxos: Vec<EsploraUtxo>, address: String) -> Vec<UTXO> {
    utxos.into_iter().map(|output| map_output(output, &address)).collect()
}

pub fn map_account_outputs(utxos: Vec<EsploraUtxo>, address: String) -> Vec<AccountOutput> {
    utxos
        .into_iter()
        .map(|output| AccountOutput {
            pending: output.status.as_ref().is_some_and(|status| !status.confirmed),
            utxo: map_output(output, &address),
        })
        .collect()
}

fn map_output(utxo: EsploraUtxo, address: &str) -> UTXO {
    UTXO {
        transaction_id: utxo.txid,
        vout: utxo.vout,
        value: BigUint::from(utxo.value),
        address: address.to_owned(),
    }
}

pub fn map_fee_rates(fees: &EsploraRecommendedFees) -> Vec<FeeRate> {
    let min_fee = u64::from(BitcoinChain::BitcoinBlake2b.minimum_byte_fee().max(1) as u32);
    let scale = BigInt::from(FeeUnitType::SatVb.scale_factor());

    let normal = fees.half_hour_fee.max(fees.hour_fee).max(fees.minimum_fee).max(min_fee);
    let fast = fees.fastest_fee.max(normal);

    vec![
        FeeRate::new(FeePriority::Normal, GasPriceType::regular(BigInt::from(normal) * &scale)),
        FeeRate::new(FeePriority::Fast, GasPriceType::regular(BigInt::from(fast) * scale)),
    ]
}

pub fn map_transactions(txs: Vec<EsploraTransaction>) -> Vec<Transaction> {
    txs.iter().filter_map(map_transaction).collect()
}

pub fn map_transaction(tx: &EsploraTransaction) -> Option<Transaction> {
    let inputs: Vec<TransactionUtxoInput> = tx
        .vin
        .iter()
        .filter(|vin| !vin.is_coinbase)
        .filter_map(|vin| {
            let prevout = vin.prevout.as_ref()?;
            let address = prevout.scriptpubkey_address.clone()?;
            Some(TransactionUtxoInput {
                address,
                value: BigUint::from(prevout.value),
            })
        })
        .collect();

    let outputs: Vec<TransactionUtxoInput> = tx
        .vout
        .iter()
        .filter_map(|vout| {
            let address = vout.scriptpubkey_address.clone()?;
            Some(TransactionUtxoInput { address, value: BigUint::from(vout.value) })
        })
        .collect();

    if inputs.is_empty() || outputs.is_empty() {
        return None;
    }

    let total_output: BigUint = outputs.iter().map(|output| &output.value).sum();
    let fee = BigUint::from(tx.fee.unwrap_or(0));
    let state = if tx.status.confirmed { TransactionState::Confirmed } else { TransactionState::Pending };
    let created_at = tx.status.block_time.map(DateTime::from_timestamp).unwrap_or(DateTime::UNIX_EPOCH);

    Some(Transaction::new_with_utxo(
        tx.txid.clone(),
        Chain::BitcoinBlake2b.as_asset_id(),
        TransactionType::Transfer,
        state,
        fee,
        Chain::BitcoinBlake2b.as_asset_id(),
        total_output,
        None,
        inputs.into(),
        outputs.into(),
        None,
        created_at,
    ))
}

pub fn map_transaction_status(tx: &EsploraTransaction) -> TransactionUpdate {
    let state = if tx.status.confirmed { TransactionState::Confirmed } else { TransactionState::Pending };
    TransactionUpdate::new_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_map_balance() {
        let json = r#"{"chain_stats":{"funded_txo_sum":5736069745,"spent_txo_sum":1000000},"mempool_stats":{"funded_txo_sum":50000,"spent_txo_sum":10000}}"#;
        let parsed: EsploraAddress = serde_json::from_str(json).unwrap();
        let balance = map_balance(&parsed);

        assert_eq!(balance.asset_id, Chain::BitcoinBlake2b.as_asset_id());
        assert_eq!(balance.balance.available, BigUint::from(5735069745u64));
        assert_eq!(balance.balance.pending_unconfirmed, BigUint::from(40000u64));
    }

    #[test]
    fn test_map_fee_rates() {
        let fees = EsploraRecommendedFees {
            fastest_fee: 12,
            half_hour_fee: 5,
            hour_fee: 3,
            economy_fee: 1,
            minimum_fee: 1,
        };
        let rates = map_fee_rates(&fees);
        assert_eq!(FeeRate::find(&rates, FeePriority::Normal).unwrap().gas_price_type.gas_price(), BigInt::from(50));
        assert_eq!(FeeRate::find(&rates, FeePriority::Fast).unwrap().gas_price_type.gas_price(), BigInt::from(120));
    }

    #[test]
    fn test_map_transaction() {
        let json = r#"{
            "txid": "6776d6e71b20fdbef47085285490625e9d89dfe94e30059803fdd08ff230ce45",
            "fee": 231,
            "vin": [{"is_coinbase": false, "prevout": {"scriptpubkey_address": "bc1qinput", "value": 168656}}],
            "vout": [{"scriptpubkey_address": "bc1qoutput", "value": 168425}],
            "status": {"confirmed": true, "block_height": 983783, "block_time": 1795771937}
        }"#;
        let parsed: EsploraTransaction = serde_json::from_str(json).unwrap();
        let tx = map_transaction(&parsed).unwrap();

        assert_eq!(tx.id.chain, Chain::BitcoinBlake2b);
        assert_eq!(tx.state, TransactionState::Confirmed);
        assert_eq!(tx.fee, BigUint::from(231u64));
        assert_eq!(tx.value, BigUint::from(168425u64));
        assert_eq!(tx.utxo_inputs.as_ref().unwrap()[0].address, "bc1qinput");
        assert_eq!(tx.utxo_outputs.as_ref().unwrap()[0].address, "bc1qoutput");
    }
}

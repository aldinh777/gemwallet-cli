use num_bigint::BigUint;
use primitives::{AssetBalance, Chain, DateTime, FeePriority, FeeRate, GasPriceType, Transaction, TransactionState, TransactionType};

use crate::address::StarknetAddress;
use crate::client::parse_u256_felts;
pub use crate::model::{DEPLOY_L1_DATA_GAS_BOUND, DEPLOY_L2_GAS_BOUND, INVOKE_L1_DATA_GAS_BOUND, INVOKE_L2_GAS_BOUND, parse_felt_u128};
use crate::model::{StarknetBlockWithTxHashes, StarknetEmittedEvent, StarknetTxReceipt, StarknetTxStatusResponse};

pub fn map_balance(amount: BigUint, token_id: Option<String>) -> AssetBalance {
    let asset_id = match token_id {
        Some(token) => primitives::AssetId::from_token(Chain::Starknet, &token),
        None => Chain::Starknet.as_asset_id(),
    };
    AssetBalance::new(asset_id, amount)
}

pub fn estimate_block_fee_rates(block: &StarknetBlockWithTxHashes, is_deploy: bool) -> Vec<FeeRate> {
    let (l2_gas, l1_data_gas, normal_num, fast_num) = if is_deploy {
        (DEPLOY_L2_GAS_BOUND, DEPLOY_L1_DATA_GAS_BOUND, 150, 175)
    } else {
        (INVOKE_L2_GAS_BOUND, INVOKE_L1_DATA_GAS_BOUND, 125, 150)
    };
    let normal_fee = compute_tx_fee_fri(block, l2_gas, l1_data_gas, normal_num, 100);
    let fast_fee = compute_tx_fee_fri(block, l2_gas, l1_data_gas, fast_num, 100);

    vec![FeeRate::new(FeePriority::Normal, GasPriceType::regular(normal_fee)), FeeRate::new(FeePriority::Fast, GasPriceType::regular(fast_fee))]
}

pub fn compute_tx_fee_fri(block: &StarknetBlockWithTxHashes, l2_gas: u128, l1_data_gas: u128, num: u128, den: u128) -> BigUint {
    let l2_price = block.l2_gas_price.as_ref().and_then(|p| parse_felt_u128(&p.price_in_fri)).unwrap_or(10_000_000_000);
    let data_price = block.l1_data_gas_price.as_ref().and_then(|p| parse_felt_u128(&p.price_in_fri)).unwrap_or(10_000_000_000);

    let total = l2_gas.saturating_mul(l2_price).saturating_add(l1_data_gas.saturating_mul(data_price));
    let scaled = total.saturating_mul(num) / den.max(1);
    BigUint::from(scaled.max(1_000_000_000_000_000u128))
}

pub fn map_events_to_transactions(events: Vec<StarknetEmittedEvent>) -> Vec<Transaction> {
    events.into_iter().filter_map(map_transfer_event).collect()
}

pub fn map_transfer_event(event: StarknetEmittedEvent) -> Option<Transaction> {
    let (from, to) = if event.keys.len() >= 3 {
        (normalize_or_keep(&event.keys[1]), normalize_or_keep(&event.keys[2]))
    } else if event.data.len() >= 4 {
        (normalize_or_keep(&event.data[0]), normalize_or_keep(&event.data[1]))
    } else {
        return None;
    };

    let amount_slice = if event.keys.len() >= 3 { &event.data } else { &event.data[2..] };
    let value = parse_u256_felts(amount_slice).ok()?;
    let asset_id = Chain::Starknet.as_asset_id();

    Some(Transaction::new(
        event.transaction_hash,
        asset_id.clone(),
        from,
        to,
        None,
        TransactionType::Transfer,
        TransactionState::Confirmed,
        BigUint::ZERO,
        asset_id,
        value,
        None,
        None,
        DateTime::now(),
    ))
}

pub fn map_transaction_state(status: &StarknetTxStatusResponse) -> TransactionState {
    match (status.finality_status.as_deref(), status.execution_status.as_deref()) {
        (_, Some("REVERTED")) | (Some("REJECTED"), _) => TransactionState::Reverted,
        (Some("ACCEPTED_ON_L2" | "ACCEPTED_ON_L1"), Some("SUCCEEDED")) | (Some("ACCEPTED_ON_L2" | "ACCEPTED_ON_L1"), None) => TransactionState::Confirmed,
        _ => TransactionState::Pending,
    }
}

pub fn map_receipt_fee(receipt: &StarknetTxReceipt) -> BigUint {
    receipt.actual_fee.as_ref().and_then(|f| parse_felt_u128(&f.amount)).map(BigUint::from).unwrap_or_default()
}

fn normalize_or_keep(raw: &str) -> String {
    StarknetAddress::try_parse(raw).map(|a| a.encode()).unwrap_or_else(|| raw.to_string())
}

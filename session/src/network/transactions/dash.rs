use super::{HistoryFetch, HistoryRequest, LIMIT, LookupError, checked_transaction, valid_hash};
use gem_bitcoin::models::{Output, Transaction as BitcoinTransaction};
use gem_client::{Client, ClientExt};
use primitives::{AssetId, Chain, DateTime, Transaction, TransactionDirection, TransactionState, TransactionType};
use serde::Deserialize;

#[derive(Deserialize)]
struct Page {
    transactions: Option<Vec<Entry>>,
}

// Blockbook omits the input value on coinbase transactions, which have no sender.
#[derive(Deserialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum Entry {
    Reward {
        txid: String,
        block_time: i64,
        block_height: i64,
        vin: [RewardInput; 1],
        vout: Vec<Output>,
    },
    Payment(BitcoinTransaction),
}

#[derive(Deserialize)]
struct RewardInput {
    coinbase: String,
}

impl Entry {
    fn transaction(self, address: &str) -> Option<Transaction> {
        match self {
            Self::Payment(tx) => gem_bitcoin::map_transaction(Chain::Dash, &tx),
            Self::Reward { txid, block_time, block_height, vin, vout } => {
                if vin[0].coinbase.is_empty() || block_height <= 0 || block_time <= 0 {
                    return None;
                }
                let value = vout
                    .into_iter()
                    .filter(|output| output.is_address && output.addresses.as_deref().is_some_and(|addresses| matches!(addresses, [to] if to == address)))
                    .map(|output| output.value)
                    .reduce(|total, value| total + value)?;
                let native = Chain::Dash.as_asset_id();
                let mut row = Transaction::new(
                    txid,
                    native.clone(),
                    String::new(),
                    address.into(),
                    None,
                    TransactionType::Transfer,
                    TransactionState::Confirmed,
                    0u32.into(),
                    native,
                    value,
                    None,
                    None,
                    DateTime::from_timestamp(block_time),
                );
                row.direction = TransactionDirection::Incoming;
                row.block_number = Some(block_height.to_string());
                Some(row)
            }
        }
    }
}

pub(super) async fn history(client: impl Client, asset: &AssetId, address: &str, request: HistoryRequest) -> Result<HistoryFetch, String> {
    let error = |e| format!("Dash history lookup failed · {}", crate::debug_log::client_error_reason(&e));
    match request {
        HistoryRequest::Address => {
            let page: Page = client.get(&format!("/api/v2/address/{address}?pageSize={LIMIT}&details=txs")).await.map_err(error)?;
            let results = page
                .transactions
                .unwrap_or_default()
                .into_iter()
                .take(LIMIT)
                .filter_map(|entry| entry.transaction(address))
                .map(|tx| checked_transaction(asset, address, None, tx))
                .collect();
            HistoryFetch::from_results(Chain::Dash, results)
        }
        HistoryRequest::Hash(hash) => {
            if !valid_hash(Chain::Dash, &hash) {
                return Err("Invalid Dash transaction hash".into());
            }
            let entry: Entry = client.get(&format!("/api/v2/tx/{hash}")).await.map_err(error)?;
            let tx = entry.transaction(address).ok_or("Dash transaction unavailable for this address")?;
            let row = checked_transaction(asset, address, Some(&hash), tx).map_err(LookupError::message)?;
            if row.state != TransactionState::Confirmed {
                return Err("Unconfirmed Dash transaction".into());
            }
            Ok(HistoryFetch { rows: vec![row], ..Default::default() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reward_counts_only_outputs_paid_to_the_watched_address() {
        let reward = || {
            serde_json::from_value::<Entry>(serde_json::json!({
                "txid":"a".repeat(64),"blockHeight":42,"blockTime":1700000000,
                "vin":[{"coinbase":"0123","n":0,"isAddress":false}],
                "vout":[
                    {"n":0,"addresses":["mine"],"isAddress":true,"value":"123"},
                    {"n":1,"addresses":["other"],"isAddress":true,"value":"456"},
                    {"n":2,"addresses":["mine"],"isAddress":true,"value":"7"}
                ]
            }))
            .unwrap()
        };
        assert!(reward().transaction("unrelated").is_none());
        let row = reward().transaction("mine").unwrap();
        assert_eq!(row.value.to_string(), "130");
        assert_eq!(row.fee.to_string(), "0");
        assert_eq!(row.direction, TransactionDirection::Incoming);
        assert!(row.from.is_empty());
        assert!(checked_transaction(&Chain::Dash.as_asset_id(), "mine", Some(&"b".repeat(64)), row).is_err());
    }
}

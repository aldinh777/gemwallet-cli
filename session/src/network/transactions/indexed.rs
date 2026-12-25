use super::{HistoryFetch, HistoryRequest, LIMIT, LookupError, WalletNetwork, checked_transaction, http_client, valid_hash};
use crate::debug_log::client_error_reason;
use gem_client::ClientExt;
use primitives::{
    AssetId, Chain, DateTime, Transaction, TransactionState, TransactionType,
    transaction_metadata_types::{TransactionAssetTransfer, TransactionAssetTransfersMetadata},
};
use serde::Deserialize;

mod axelar;
mod cardano;
mod injective;
mod polkadot;

fn normalize_hash(chain: Chain, raw: &str) -> String {
    match chain {
        Chain::Axelar | Chain::Injective => raw.strip_prefix("0x").unwrap_or(raw).to_ascii_uppercase(),
        _ => raw.to_ascii_lowercase(),
    }
}

pub(super) async fn history(network: &WalletNetwork, asset: &AssetId, address: &str, request: HistoryRequest) -> Result<HistoryFetch, String> {
    let chain = asset.chain;
    let hash = match request {
        HistoryRequest::Address => None,
        HistoryRequest::Hash(raw) => {
            let hash = normalize_hash(chain, &raw);
            if !valid_hash(chain, &hash) {
                return Err("Invalid transaction hash for this network".into());
            }
            Some(hash)
        }
    };
    let expected = hash.as_deref();
    let rows = match chain {
        Chain::Cardano => cardano::lookup(address, expected).await?,
        Chain::Injective => injective::lookup(address, expected).await?,
        Chain::Bittensor => bittensor(address, expected).await?,
        Chain::Axelar => axelar::lookup(network.active_url(chain), address, expected).await?,
        Chain::Kusama | Chain::Polkadot => polkadot::lookup(chain, network.active_url(chain), address, expected).await?,
        _ => unreachable!(),
    };
    let results: Vec<_> = rows.into_iter().map(|tx| checked_transaction(asset, address, expected, tx)).collect();
    if expected.is_some() && results.len() != 1 {
        return Err("Transaction unavailable or unsupported".into());
    }
    if !results.is_empty() && results.iter().all(Result::is_err) {
        if let Some(error) = results.into_iter().filter_map(Result::err).find(|err| expected.is_some() || *err != LookupError::DifferentAsset) {
            return Err(error.message());
        }
        return Ok(HistoryFetch::default());
    }
    HistoryFetch::from_results(chain, results)
}

pub(super) fn transfer(hash: String, time: DateTime, fee: &str, transfers: Vec<TransactionAssetTransfer>) -> Result<Transaction, String> {
    let (item, metadata) = TransactionAssetTransfersMetadata::first_with_metadata(transfers).ok_or("Missing transfer")?;
    let native = item.asset_id.chain.as_asset_id();
    Ok(Transaction::new(
        hash,
        item.asset_id,
        item.from,
        item.to,
        None,
        TransactionType::Transfer,
        TransactionState::Confirmed,
        fee.parse().map_err(|_| "Invalid fee")?,
        native,
        item.value,
        None,
        metadata,
        time,
    ))
}

#[derive(Deserialize)]
struct TaoPage {
    _embedded: TaoRows,
}

#[derive(Deserialize)]
struct TaoRows {
    transactions: Vec<TaoEntry>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TaoEntry {
    Detail { transaction: TaoTransfer },
    List(TaoTransfer),
}

#[derive(Deserialize)]
struct TaoTransfer {
    hash: String,
    network: String,
    asset: String,
    r#type: String,
    status: String,
    from: Option<String>,
    to: Option<String>,
    amount_rao: Option<String>,
    fee_rao: Option<String>,
    timestamp: String,
}

async fn bittensor(address: &str, hash: Option<&str>) -> Result<Vec<Transaction>, String> {
    let query = match hash {
        Some(hash) => format!("transaction-details?hashes={hash}"),
        None => format!("transactions?limit={LIMIT}&type=transfer"),
    };
    let page: TaoPage = http_client("https://api.tao.com".into()).get(&format!("/data/v1/accounts/{address}/{query}")).await.map_err(|e| client_error_reason(&e))?;
    page._embedded
        .transactions
        .into_iter()
        .take(LIMIT)
        .map(|entry| match entry {
            TaoEntry::Detail { transaction } | TaoEntry::List(transaction) => transaction,
        })
        .filter(|tx| tx.network == "bittensor" && tx.asset == "TAO" && tx.r#type == "transfer" && tx.status == "confirmed")
        .map(|tx| {
            let item = TransactionAssetTransfer {
                asset_id: Chain::Bittensor.as_asset_id(),
                from: tx.from.ok_or("Missing sender")?,
                to: tx.to.ok_or("Missing recipient")?,
                value: tx.amount_rao.ok_or("Missing TAO amount")?.parse().map_err(|_| "Invalid TAO amount")?,
            };
            transfer(tx.hash, DateTime::parse_rfc3339(&tx.timestamp).ok_or("Invalid timestamp")?, tx.fee_rao.as_deref().ok_or("Missing TAO fee")?, vec![item])
        })
        .collect()
}

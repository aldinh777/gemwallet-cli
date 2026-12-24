use super::*;
use primitives::TransactionUtxoInput;
use serde_json::json;

#[derive(Deserialize)]
struct Reference {
    tx_hash: String,
}

#[derive(Deserialize)]
struct Details {
    tx_hash: String,
    tx_timestamp: i64,
    fee: String,
    inputs: Vec<Output>,
    outputs: Vec<Output>,
}

#[derive(Deserialize)]
struct Output {
    payment_addr: Payment,
    value: String,
}

#[derive(Deserialize)]
struct Payment {
    bech32: String,
}

fn utxos(items: Vec<Output>) -> Result<Vec<TransactionUtxoInput>, String> {
    if items.is_empty() {
        return Err("Missing Cardano inputs or outputs".into());
    }
    items
        .into_iter()
        .map(|item| {
            Ok(TransactionUtxoInput {
                address: item.payment_addr.bech32,
                value: item.value.parse().map_err(|_| "Invalid lovelace amount")?,
            })
        })
        .collect()
}

pub(super) async fn lookup(address: &str, hash: Option<&str>) -> Result<Vec<Transaction>, String> {
    let client = http_client("https://api.koios.rest".into());
    let hashes = match hash {
        Some(hash) => vec![hash.to_owned()],
        None => {
            let refs: Vec<Reference> = client
                .post(&format!("/api/v1/address_txs?limit={LIMIT}&order=block_height.desc"), &json!({"_addresses":[address]}))
                .await
                .map_err(|e| client_error_reason(&e))?;
            refs.into_iter().take(LIMIT).map(|r| r.tx_hash).collect()
        }
    };
    if hashes.is_empty() {
        return Ok(vec![]);
    }
    let chain = Chain::Cardano;
    if !hashes.iter().all(|h| valid_hash(chain, h)) {
        return Err("Invalid Cardano hash".into());
    }
    let rows: Vec<Details> = client.post("/api/v1/tx_info", &json!({"_tx_hashes":hashes,"_inputs":true})).await.map_err(|e| client_error_reason(&e))?;
    rows.into_iter()
        .take(LIMIT)
        .map(|tx| {
            if !hashes.contains(&tx.tx_hash) {
                return Err("Unexpected Cardano transaction".into());
            }
            Ok(Transaction::new_with_utxo(
                tx.tx_hash,
                chain.as_asset_id(),
                TransactionType::Transfer,
                TransactionState::Confirmed,
                tx.fee.parse().map_err(|_| "Invalid fee")?,
                chain.as_asset_id(),
                Default::default(),
                None,
                Some(utxos(tx.inputs)?),
                Some(utxos(tx.outputs)?),
                None,
                DateTime::from_timestamp(tx.tx_timestamp),
            ))
        })
        .collect()
}

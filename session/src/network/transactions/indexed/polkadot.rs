use super::*;
use futures::{StreamExt, stream};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Deserialize)]
struct Page {
    items: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    indexer: Position,
    is_native_asset: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Position {
    block_height: u64,
    block_hash: String,
    block_time: i64,
    extrinsic_index: Option<usize>,
}

#[derive(Deserialize)]
struct Block {
    hash: String,
    extrinsics: Vec<Value>,
}

fn map(pos: Position, block: Block, address: &str) -> Result<Option<Transaction>, String> {
    if pos.block_hash != block.hash {
        return Err("Polkadot block hash mismatch".into());
    }
    let tx = pos.extrinsic_index.and_then(|i| block.extrinsics.get(i)).ok_or("Missing extrinsic")?;
    if tx["success"] != true {
        return Ok(None);
    }
    let mut transfers = vec![];
    let mut fee = None;
    for event in tx["events"].as_array().ok_or("Missing extrinsic events")? {
        let method = &event["method"];
        let data = &event["data"];
        if method["pallet"] == "transactionPayment" && method["method"] == "TransactionFeePaid" {
            fee = data[1].as_str();
        }
        if method["pallet"] == "balances" && method["method"] == "Transfer" && (data[0] == address || data[1] == address) {
            transfers.push(TransactionAssetTransfer {
                asset_id: Chain::Polkadot.as_asset_id(),
                from: data[0].as_str().ok_or("Missing sender")?.into(),
                to: data[1].as_str().ok_or("Missing recipient")?.into(),
                value: data[2].as_str().ok_or("Missing DOT amount")?.parse().map_err(|_| "Invalid DOT amount")?,
            });
        }
    }
    if transfers.is_empty() {
        return Ok(None);
    }
    transfer(tx["hash"].as_str().ok_or("Missing extrinsic hash")?.into(), DateTime::from_timestamp_millis(pos.block_time), fee.unwrap_or("0"), transfers).map(Some)
}

pub(super) async fn lookup(node: String, address: &str, hash: Option<&str>) -> Result<Vec<Transaction>, String> {
    let path = format!("/accounts/{address}/transfers?page=0&page_size={LIMIT}");
    let mut client = http_client("https://ahp-api.statescan.io".into());
    let mut page: Page = client.get(&path).await.map_err(|e| client_error_reason(&e))?;
    // Before the migration DOT transfers were recorded on the relay chain.
    let rpc = if page.items.is_empty() {
        client = http_client("https://polkadot-api.statescan.io".into());
        page = client.get(&path).await.map_err(|e| client_error_reason(&e))?;
        http_client("https://polkadot-relay-rest-api.parity.io".into())
    } else {
        http_client(node)
    };
    let mut seen = HashSet::new();
    let positions = page
        .items
        .into_iter()
        .take(LIMIT)
        .filter(|item| item.is_native_asset == Some(true))
        .map(|item| item.indexer)
        .filter(|pos| pos.extrinsic_index.is_some() && seen.insert((pos.block_height, pos.extrinsic_index)));
    let fetch = |pos: Position| {
        let rpc = &rpc;
        async move {
            let block: Block = rpc.get(&format!("/v1/blocks/{}", pos.block_height)).await.map_err(|e| format!("Polkadot block lookup failed · {}", client_error_reason(&e)))?;
            map(pos, block, address)
        }
    };
    let mut rows = vec![];
    let mut recent = stream::iter(positions).map(fetch).buffered(3);
    while let Some(result) = recent.next().await {
        if let Some(tx) = result? {
            match hash {
                Some(expected) if tx.hash() == expected => return Ok(vec![tx]),
                Some(_) => continue,
                None => rows.push(tx),
            }
        }
    }
    // Statescan's hash search can be slow. Only use it for older transfers.
    if let Some(hash) = hash {
        let item: Item = client.get(&format!("/extrinsics/{hash}")).await.map_err(|e| client_error_reason(&e))?;
        rows.extend(fetch(item.indexer).await?);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dot_requires_matching_block_and_native_transfer_event() {
        let position = |hash: &str| Position {
            block_height: 5,
            block_hash: hash.into(),
            block_time: 1798132008000,
            extrinsic_index: Some(0),
        };
        let block = || Block {
            hash: "block".into(),
            extrinsics: vec![json!({"hash":format!("0x{}","ab".repeat(32)),"success":true,"events":[
                {"method":{"pallet":"assets","method":"Transfer"},"data":["sender","other","400"]},
                {"method":{"pallet":"balances","method":"Transfer"},"data":["sender","mine","500"]},
                {"method":{"pallet":"transactionPayment","method":"TransactionFeePaid"},"data":["sender","12","0"]}
            ]})],
        };
        assert!(map(position("bad"), block(), "mine").is_err());
        assert!(map(position("block"), block(), "other").unwrap().is_none());
        let tx = map(position("block"), block(), "mine").unwrap().unwrap();
        assert_eq!(tx.value, 500_u32.into());
        assert_eq!(tx.fee, 12_u32.into());
    }
}

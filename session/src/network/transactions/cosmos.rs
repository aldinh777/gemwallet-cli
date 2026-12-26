use super::{LIMIT, indexed};
use futures::future::try_join_all;
use gem_client::{Client, ClientError, ClientExt};
use gem_cosmos::{
    models::{Balance, BlockResponse, TransactionResponse, TransactionsResponse},
    provider::transactions_mapper::map_transaction,
};
use primitives::{AssetId, Chain, Transaction, chain_cosmos::CosmosChain, transaction_metadata_types::TransactionAssetTransfer};
use serde::Deserialize;
use std::{cmp::Reverse, collections::HashSet};

pub(super) const HUB_NODE: &str = "https://cosmos-rest.publicnode.com";
const ARCHIVE_FLOOR: u64 = 5_300_000;

fn lookup_error(error: ClientError) -> String {
    format!("Address history lookup failed · {}", crate::debug_log::client_error_reason(&error))
}

#[derive(Deserialize)]
struct BalanceResponse {
    balance: Balance,
}

async fn balance(client: &impl Client, path: &str, height: u64) -> Result<String, String> {
    let headers = [("x-cosmos-block-height".into(), height.to_string())].into();
    let response: BalanceResponse = client.get_with(path, headers).await.map_err(lookup_error)?;
    Ok(response.balance.amount)
}

async fn hub_height(client: &impl Client, asset: &AssetId, address: &str) -> Result<Option<u64>, String> {
    let block: BlockResponse = client.get("/cosmos/base/tendermint/v1beta1/blocks/latest").await.map_err(lookup_error)?;
    let head = block.block.header.height.parse::<u64>().map_err(|_| "Invalid Cosmos height")?;
    if head <= ARCHIVE_FLOOR {
        return Err("Invalid Cosmos archive height".into());
    }
    let denom = url::form_urlencoded::byte_serialize(asset.token_id.as_deref().unwrap_or("uatom").as_bytes()).collect::<String>();
    let path = format!("/cosmos/bank/v1beta1/balances/{address}/by_denom?denom={denom}");
    // Exact-height queries avoid the archive's slow, rate-limited event searches.
    let mut heights = vec![head];
    heights.extend([4096, 262144, 4_000_000, 12_000_000].into_iter().filter_map(|offset| head.checked_sub(offset).filter(|h| *h > ARCHIVE_FLOOR)));
    heights.push(ARCHIVE_FLOOR);
    let values = try_join_all(heights.iter().map(|&h| balance(client, &path, h))).await?;
    let Some(index) = values.iter().position(|value| value != &values[0]) else { return Ok(None) };
    let (mut start, mut end) = (heights[index], heights[index - 1]);
    while end - start > 1 {
        let mid = start + (end - start) / 2;
        if balance(client, &path, mid).await? == values[0] {
            end = mid;
        } else {
            start = mid;
        }
    }
    Ok(Some(end))
}

// Multi-message sends and IBC receipts may have no single SDK message that Core can map.
// Use only successful bank events tied to a message, excluding ante-handler fee transfers.
fn bank_events(tx: &TransactionResponse, asset: &AssetId, address: &str) -> Option<Transaction> {
    let response = &tx.tx_response;
    if response.code != 0 {
        return None;
    }
    let denom = asset.token_id.as_deref().unwrap_or("uatom");
    let mut transfers = Vec::new();
    for event in response.events.iter().filter(|e| e.event_type == "transfer") {
        let field = |key: &str| event.attributes.iter().find(|attr| attr.key == key)?.value.as_deref();
        if field("msg_index").is_none() {
            continue;
        }
        let (from, to) = (field("sender")?, field("recipient")?);
        if address != from && address != to {
            continue;
        }
        if ![from, to].iter().all(|a| gem_cosmos::address::CosmosAddress::is_valid_for_chain(a, Chain::Cosmos)) {
            return None;
        }
        for amount in field("amount")?.split(',') {
            let digits = amount.bytes().take_while(u8::is_ascii_digit).count();
            if &amount[digits..] != denom {
                continue;
            }
            transfers.push(TransactionAssetTransfer {
                asset_id: asset.clone(),
                from: from.into(),
                to: to.into(),
                value: amount[..digits].parse().ok()?,
            });
        }
    }
    let fee = tx.tx.auth_info.as_ref()?.fee.amount.first();
    let mut row = indexed::transfer(response.txhash.clone(), response.timestamp, &fee.map_or_else(|| "0".into(), |c| c.amount.to_string()), transfers).ok()?;
    if let Some(coin) = fee
        && coin.denom != "uatom"
    {
        row.fee_asset_id = AssetId::token(Chain::Cosmos, &coin.denom)
    }
    Some(row)
}

fn map_row(chain: CosmosChain, tx: TransactionResponse, asset: &AssetId, address: &str) -> Option<Transaction> {
    let events = (chain == CosmosChain::Cosmos).then(|| bank_events(&tx, asset, address)).flatten();
    map_transaction(chain, tx).filter(|row| row.asset_id == *asset && row.addresses().iter().any(|a| a == address)).or(events)
}

pub(super) async fn hub_by_hash(client: impl Client, asset: &AssetId, address: &str, hash: &str) -> Result<Transaction, String> {
    let tx: TransactionResponse = client.get(&format!("/cosmos/tx/v1beta1/txs/{hash}")).await.map_err(lookup_error)?;
    map_row(CosmosChain::Cosmos, tx, asset, address).ok_or_else(|| "No supported Cosmos transfer for this address and asset".into())
}

fn mapped_page(page: TransactionsResponse, chain: CosmosChain, asset: &AssetId, address: &str) -> Result<Vec<Transaction>, String> {
    if page.txs.len() != page.tx_responses.len() {
        return Err("Incomplete Cosmos transaction results".into());
    }
    Ok(page
        .txs
        .into_iter()
        .zip(page.tx_responses)
        .filter_map(|(tx, tx_response)| map_row(chain, TransactionResponse { tx, tx_response }, asset, address))
        .collect())
}

async fn recent(client: &impl Client, chain: CosmosChain, asset: &AssetId, address: &str) -> Result<Vec<Transaction>, String> {
    let search = |key: &'static str| async move {
        let query = format!("{key}='{address}'");
        let encoded = url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>();
        let path = format!("/cosmos/tx/v1beta1/txs?query={encoded}&order_by=ORDER_BY_DESC&limit={LIMIT}");
        let page = client.get(&path).await.map_err(lookup_error)?;
        mapped_page(page, chain, asset, address)
    };
    let (mut rows, incoming) = futures::try_join!(search("message.sender"), search("transfer.recipient"))?;
    rows.extend(incoming);
    let mut seen = HashSet::new();
    rows.retain(|row| seen.insert(row.id.hash.clone()));
    rows.sort_by_key(|row| Reverse(row.created_at));
    Ok(rows)
}

pub(super) async fn history(client: impl Client, asset: &AssetId, address: &str) -> Result<Vec<Transaction>, String> {
    if asset.chain == Chain::Thorchain {
        return recent(&client, CosmosChain::Thorchain, asset, address).await;
    }
    if asset.chain == Chain::Celestia {
        return recent(&client, CosmosChain::Celestia, asset, address).await;
    }
    let node = super::http_client(HUB_NODE.into());
    let latest = recent(&node, CosmosChain::Cosmos, asset, address).await;
    if latest.as_ref().is_ok_and(|rows| !rows.is_empty()) {
        return latest;
    }
    let Some(height) = hub_height(&client, asset, address).await? else { return latest };
    let page = client.get(&format!("/cosmos/tx/v1beta1/txs?query=tx.height%3D{height}&limit=100")).await.map_err(lookup_error)?;
    let rows = mapped_page(page, CosmosChain::Cosmos, asset, address)?;
    if rows.is_empty() { latest } else { Ok(rows) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gem_client::testkit::MockClient;
    use serde_json::json;

    #[test]
    fn hub_bank_events_match_wallet_and_denom_without_fees() {
        let from = "cosmos1wev8ptzj27aueu04wgvvl4gvurax6rj5f0v7rw";
        let to = "cosmos1hgp84me0lze8t4jfrwsr05aep2kr57zrk4gecx";
        let mut tx: TransactionResponse = serde_json::from_value(json!({
            "tx":{"body":{"memo":"","messages":[{"@type":"/ibc.core.channel.v1.MsgRecvPacket"}]},
                  "auth_info":{"fee":{"amount":[{"denom":"uatom","amount":"5"}],"gas_limit":"200000"}}},
            "tx_response":{"code":0,"txhash":"A".repeat(64),"timestamp":"2026-01-01T00:00:00Z",
                "events":[{"type":"transfer","attributes":[{"key":"sender","value":from},{"key":"recipient","value":to},
                {"key":"amount","value":"12uatom,77other"},{"key":"msg_index","value":"0"}]}]}
        }))
        .unwrap();
        let native = Chain::Cosmos.as_asset_id();
        let row = map_row(CosmosChain::Cosmos, tx.clone(), &native, to).unwrap();
        assert_eq!((row.value.to_string(), row.fee.to_string()), ("12".into(), "5".into()));
        assert!(bank_events(&tx, &native, "unrelated").is_none());
        assert!(bank_events(&tx, &AssetId::token(Chain::Cosmos, "atom"), to).is_none());
        tx.tx_response.code = 1;
        assert!(bank_events(&tx, &native, to).is_none());
        tx.tx_response.code = 0;
        tx.tx_response.events[0].attributes.pop();
        assert!(bank_events(&tx, &native, to).is_none());
    }

    #[tokio::test]
    async fn hub_finds_exact_recent_and_old_changes() {
        let head = 34_000_000;
        for change in [head, head - 10_000, head - 777_777, ARCHIVE_FLOOR + 1, 0] {
            let client = MockClient::new().with_get_with_headers(move |path, headers| {
                if path.ends_with("/blocks/latest") {
                    return Ok(json!({"block":{"header":{"height":head.to_string()},"data":{"txs":[]}}}).to_string().into_bytes());
                }
                assert!(path.ends_with("/by_denom?denom=uatom"));
                let height = headers["x-cosmos-block-height"].parse::<u64>().unwrap();
                assert!((ARCHIVE_FLOOR..=head).contains(&height));
                let amount = if height < change { "0" } else { "42" };
                Ok(json!({"balance":{"denom":"uatom","amount":amount}}).to_string().into_bytes())
            });
            let height = hub_height(&client, &Chain::Cosmos.as_asset_id(), "address").await.unwrap();
            assert_eq!(height, (change != 0).then_some(change));
        }
    }

    #[tokio::test]
    async fn thorchain_combines_rune_payments_in_both_directions() {
        let client = MockClient::new().with_get(|path| {
            let query = url::Url::parse(&format!("https://example.org{path}")).unwrap();
            let filter = query.query_pairs().find(|(key, _)| key == "query").unwrap().1;
            let (from, to, hash) = match filter.as_ref() {
                "message.sender='wallet'" => ("wallet", "other", "A"),
                "transfer.recipient='wallet'" => ("other", "wallet", "B"),
                _ => panic!("unexpected query"),
            };
            Ok(
                json!({"txs":[{"body":{"memo":"","messages":[{"@type":"/types.MsgSend","from_address":from,"to_address":to,"amount":[{"denom":"rune","amount":"100000000"}]}]}}],
            "tx_responses":[{"code":0,"txhash":hash.repeat(64),"timestamp":"2026-01-01T00:00:00Z","events":[]}]})
                .to_string()
                .into_bytes(),
            )
        });
        let rows = history(client, &Chain::Thorchain.as_asset_id(), "wallet").await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].from, "wallet");
        assert_eq!(rows[1].to, "wallet");
    }

    #[tokio::test]
    async fn celestia_checks_both_directions_and_deduplicates_only_selected_denom() {
        let client = MockClient::new().with_get(|path| {
            let query = url::Url::parse(&format!("https://example.org{path}")).unwrap();
            let filter = query.query_pairs().find(|(key, _)| key == "query").unwrap().1;
            let send = |denom| json!({"body":{"memo":"","messages":[{"@type":"/cosmos.bank.v1beta1.MsgSend","from_address":"a","to_address":"a","amount":[{"denom":denom,"amount":"3"}]}]}});
            let result = |hash: &str| json!({"code":0,"txhash":hash.repeat(64),"timestamp":"2026-01-01T00:00:00Z","events":[]});
            let page = match filter.as_ref() {
                "message.sender='a'" => json!({"txs":[send("utia"),send("other")],"tx_responses":[result("A"),result("B")]}),
                "transfer.recipient='a'" => json!({"txs":[send("utia"),send("utia")],"tx_responses":[result("A"),result("C")]}),
                _ => panic!("unexpected search"),
            };
            Ok(page.to_string().into_bytes())
        });
        let rows = history(client, &Chain::Celestia.as_asset_id(), "a").await.unwrap();
        assert_eq!(rows.iter().map(|row| row.hash()).collect::<Vec<_>>(), ["A".repeat(64), "C".repeat(64)]);
    }
}

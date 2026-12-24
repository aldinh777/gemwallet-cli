use super::LIMIT;
use gem_client::{Client, ClientError, ClientExt};
use gem_cosmos::{
    models::{Balance, BlockResponse, TransactionResponse, TransactionsResponse},
    provider::transactions_mapper::map_transactions,
};
use primitives::{AssetId, Chain, Transaction, chain_cosmos::CosmosChain};
use serde::Deserialize;
use std::{cmp::Reverse, collections::HashSet};

// Citizen Web3 requires a bounded tx.height range on every event search.
const WINDOW: u64 = 10_000;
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

async fn hub_range(client: &impl Client, asset: &AssetId, address: &str) -> Result<(u64, u64), String> {
    let block: BlockResponse = client.get("/cosmos/base/tendermint/v1beta1/blocks/latest").await.map_err(lookup_error)?;
    let head = block.block.header.height.parse::<u64>().map_err(|_| "Invalid Cosmos height")?;
    if head <= ARCHIVE_FLOOR {
        return Err("Invalid Cosmos archive height".into());
    }
    let denom = url::form_urlencoded::byte_serialize(asset.token_id.as_deref().unwrap_or("uatom").as_bytes()).collect::<String>();
    let path = format!("/cosmos/bank/v1beta1/balances/{address}/by_denom?denom={denom}");
    let current = balance(client, &path, head).await?;
    let mut end = head;
    // Find a change first. If all samples agree, still check recent activity such as round trips.
    let mut start = head;
    for offset in [WINDOW, 100_000, 1_000_000, 10_000_000, u64::MAX] {
        start = head.saturating_sub(offset).max(ARCHIVE_FLOOR);
        if balance(client, &path, start).await? != current {
            break;
        }
        if start == ARCHIVE_FLOOR {
            return Ok(((head - WINDOW).max(ARCHIVE_FLOOR), head));
        }
        end = start;
    }
    while end - start > WINDOW {
        let mid = start + (end - start) / 2;
        if balance(client, &path, mid).await? == current {
            end = mid;
        } else {
            start = mid;
        }
    }
    Ok(((end - WINDOW).max(ARCHIVE_FLOOR), end))
}

pub(super) async fn history(client: impl Client, asset: &AssetId, address: &str) -> Result<Vec<Transaction>, String> {
    let (chain, range) = if asset.chain == Chain::Cosmos {
        let (start, end) = hub_range(&client, asset, address).await?;
        (CosmosChain::Cosmos, format!(" AND tx.height>={start} AND tx.height<={end}"))
    } else {
        (CosmosChain::Celestia, String::new())
    };
    let mut transactions = Vec::new();
    for key in ["message.sender", "transfer.recipient"] {
        // The archive rate-limits event searches after balance probes and between directions.
        if chain == CosmosChain::Cosmos {
            tokio::time::sleep(std::time::Duration::from_secs(6)).await;
        }
        let query = format!("{key}='{address}'{range}");
        let encoded = url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>();
        let path = format!("/cosmos/tx/v1beta1/txs?query={encoded}&order_by=ORDER_BY_DESC&limit={LIMIT}");
        let page: TransactionsResponse = client.get(&path).await.map_err(lookup_error)?;
        if page.txs.len() != page.tx_responses.len() {
            return Err("Incomplete Cosmos transaction results".into());
        }
        transactions.extend(page.txs.into_iter().zip(page.tx_responses).map(|(tx, tx_response)| TransactionResponse { tx, tx_response }));
    }
    let mut rows = map_transactions(chain, transactions);
    let mut seen = HashSet::new();
    rows.retain(|row| row.asset_id == *asset && seen.insert(row.id.hash.clone()));
    rows.sort_by_key(|row| Reverse(row.created_at));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gem_client::testkit::MockClient;
    use serde_json::json;

    #[tokio::test]
    async fn hub_search_bounds_recent_and_old_changes_and_checks_recent_activity_when_flat() {
        let head = 34_000_000;
        for change in [head, head - WINDOW, head - 777_777, ARCHIVE_FLOOR + 1, 0] {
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
            let (start, end) = hub_range(&client, &Chain::Cosmos.as_asset_id(), "address").await.unwrap();
            assert!(end - start <= WINDOW);
            assert!((start..=end).contains(&if change == 0 { head } else { change }));
        }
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

use super::http_client;
use futures::{StreamExt, stream};
use gem_client::Client;
use gem_evm::{jsonrpc::EthereumRpc, method};
use gem_jsonrpc::{
    JsonRpcClient,
    types::{JsonRpcError, ToJsonRpcRequest},
};
use primitives::{Chain, TransactionIdRequest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Clone)]
struct BalanceAt<'a>(&'a str, u64);

impl ToJsonRpcRequest for BalanceAt<'_> {
    fn method(&self) -> &'static str {
        method::ETH_GET_BALANCE
    }

    fn params(&self) -> Value {
        json!([self.0, format!("0x{:x}", self.1)])
    }
}

#[derive(Deserialize)]
struct Block {
    number: String,
    transactions: Vec<BlockTransaction>,
}

#[derive(Deserialize)]
struct BlockTransaction {
    hash: String,
    from: String,
    to: Option<String>,
}

fn quantity(value: &str) -> Result<u64, String> {
    value.strip_prefix("0x").and_then(|hex| u64::from_str_radix(hex, 16).ok()).ok_or_else(|| "Invalid RPC quantity".into())
}

fn rate_limited(error: &JsonRpcError) -> bool {
    error.code == 429 || error.message.starts_with("HTTP error: status 429")
}

pub(super) fn rpc_error(error: JsonRpcError) -> String {
    if rate_limited(&error) {
        return "History RPC rate limited. Try again later.".into();
    }
    format!("History RPC failed · {}", crate::debug_log::provider_error_reason(&error))
}

async fn state_batch<C: Client + Clone, Q: ToJsonRpcRequest + Clone + Send + Sync>(rpc: &JsonRpcClient<C>, queries: Vec<Q>) -> Result<Vec<String>, String> {
    let mut pending: Vec<_> = queries.into_iter().enumerate().collect();
    let mut values = vec![String::new(); pending.len()];
    for delay in [0, 1, 2, 4] {
        if delay > 0 {
            tokio::time::sleep(Duration::from_secs(delay)).await;
        }
        let batch = pending.iter().map(|(_, query)| query.clone()).collect();
        let results = match rpc.requests::<String, _>(batch).await {
            Ok(results) => results,
            Err(error) if rate_limited(&error) => continue,
            Err(error) => return Err(rpc_error(error)),
        };
        let mut retry = Vec::new();
        for ((index, query), result) in pending.into_iter().zip(results.0) {
            match result.take() {
                Ok(value) => values[index] = value,
                Err(error) if rate_limited(&error) => retry.push((index, query)),
                Err(error) => return Err(rpc_error(error)),
            }
        }
        if retry.is_empty() {
            return Ok(values);
        }
        pending = retry;
    }
    Err("History RPC rate limited. Try again later.".into())
}

// Account nonces also expose outgoing payments when the balance returns to its prior value.
fn changes(samples: &BTreeMap<u64, (String, String)>) -> Vec<(u64, u64)> {
    samples
        .iter()
        .rev()
        .zip(samples.iter().rev().skip(1))
        .filter_map(|((&end, after), (&start, before))| (before != after).then_some((start, end)))
        .take(3)
        .collect()
}

fn subdivisions(start: u64, end: u64) -> impl Iterator<Item = u64> {
    let width = end - start;
    let step = width.div_ceil(4);
    (1..4).map(move |i| step * i).take_while(move |offset| *offset < width).map(move |offset| start + offset)
}

fn start_height(chain: Chain, head: u64) -> u64 {
    if chain == Chain::SmartChain { head.saturating_sub(4096) } else { 0 }
}

pub(super) async fn native_history(chain: Chain, node: String, address: &str) -> Result<Vec<TransactionIdRequest>, String> {
    let rpc = JsonRpcClient::new(http_client(node));
    let (network, head) = futures::try_join!(rpc.request::<String, _>(EthereumRpc::ChainId), rpc.request::<String, _>(EthereumRpc::BlockNumber)).map_err(rpc_error)?;
    if Some(quantity(&network)?) != chain.network_id_value() {
        return Err("History RPC returned a different network".into());
    }
    // Monad's public nodes can announce the tip before historical state is readable.
    let lag = if chain == Chain::Monad { 32 } else { 2 };
    let head = quantity(&head)?.saturating_sub(lag);
    let mut heights = vec![start_height(chain, head), head];
    let mut samples = BTreeMap::new();
    let blocks = loop {
        // Space the two batches to respect Monad's public RPC limits.
        if chain == Chain::Monad {
            tokio::time::sleep(Duration::from_millis(500.max(heights.len() as u64 * 110))).await;
        }
        let balances = heights.iter().map(|&height| BalanceAt(address, height)).collect();
        let nonces = heights.iter().map(|&height| EthereumRpc::GetTransactionCountAt { address: address.to_owned(), height }).collect();
        let (balances, nonces) = if chain == Chain::SmartChain {
            let balances = state_batch(&rpc, balances).await?;
            tokio::time::sleep(Duration::from_millis(350)).await;
            (balances, state_batch(&rpc, nonces).await?)
        } else {
            futures::try_join!(state_batch(&rpc, balances), state_batch(&rpc, nonces))?
        };
        let values = balances.into_iter().zip(nonces);
        for (height, (balance, nonce)) in heights.drain(..).zip(values) {
            if !balance.strip_prefix("0x").is_some_and(|hex| (1..=64).contains(&hex.len()) && hex.bytes().all(|c| c.is_ascii_hexdigit())) {
                return Err("Invalid balance from history RPC".into());
            }
            quantity(&nonce)?;
            samples.insert(height, (balance, nonce));
        }
        let ranges = changes(&samples);
        heights.extend(ranges.iter().flat_map(|&(start, end)| subdivisions(start, end)));
        if heights.is_empty() {
            break ranges;
        }
    };
    if blocks.is_empty() {
        return Ok(Vec::new());
    }
    if chain == Chain::Monad {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let results = stream::iter(blocks)
        .map(|(_, number)| {
            let rpc = &rpc;
            async move {
                let block = rpc.request::<Block, _>(EthereumRpc::GetBlockByNumber { number, include_transactions: true }).await.map_err(rpc_error)?;
                if quantity(&block.number)? != number {
                    return Err("History RPC returned a different block".to_string());
                }
                let mut requests = block
                    .transactions
                    .iter()
                    .rev()
                    .filter(|tx| tx.from.eq_ignore_ascii_case(address) || tx.to.as_deref().is_some_and(|to| to.eq_ignore_ascii_case(address)))
                    .map(|tx| TransactionIdRequest::new(chain, tx.hash.clone(), None))
                    .collect::<Vec<_>>();
                if chain == Chain::Monad && requests.is_empty() {
                    let hashes = super::monad_history::payout_hashes(rpc, number, address).await?;
                    requests.extend(
                        hashes
                            .into_iter()
                            .filter(|hash| block.transactions.iter().any(|tx| tx.hash.eq_ignore_ascii_case(hash)))
                            .map(|hash| TransactionIdRequest::new(chain, hash, None)),
                    );
                }
                Ok(requests)
            }
        })
        .buffered(2)
        .collect::<Vec<_>>()
        .await;
    Ok(results.into_iter().collect::<Result<Vec<_>, _>>()?.into_iter().flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bsc_fallback_limits_only_bsc_to_recent_blocks() {
        assert_eq!(start_height(Chain::SmartChain, 10_000), 5904);
        assert_eq!(start_height(Chain::SmartChain, 20), 0);
        assert_eq!(start_height(Chain::Polygon, 10_000), 0);
        assert_eq!(start_height(Chain::Monad, 10_000), 0);
    }

    #[tokio::test]
    #[ignore = "queries recent BSC blocks through PublicNode"]
    async fn recent_bsc_history_live() {
        let address = "0x34b1b946e55c5aa1fe4c4b3dc313ff17f8af8149";
        let rows = native_history(Chain::SmartChain, "https://bsc.publicnode.com".into(), address).await.unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row.chain == Chain::SmartChain));
    }

    #[tokio::test]
    async fn retries_only_the_rate_limited_batch_member() {
        use gem_client::testkit::MockClient;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let count = AtomicUsize::new(0);
        let client = MockClient::new().with_post(move |_, body| {
            let request: Value = serde_json::from_slice(body).unwrap();
            let reply = match count.fetch_add(1, Ordering::SeqCst) {
                0 => {
                    assert_eq!(request.as_array().unwrap().len(), 3);
                    json!([{"id":3,"result":"0x0"},{"id":1,"error":{"code":429,"message":"compute units exceeded"}},{"id":2,"result":"0x2"}])
                }
                1 => {
                    assert_eq!(request["params"][1], "0x1");
                    json!({"id":1,"result":"0x1"})
                }
                _ => panic!("unexpected retry"),
            };
            Ok(serde_json::to_vec(&reply).unwrap())
        });
        let results = state_batch(&JsonRpcClient::new(client), (1..=3).map(|height| BalanceAt("address", height)).collect()).await.unwrap();
        assert_eq!(results, ["0x1", "0x2", "0x0"]);
    }

    #[test]
    fn finds_newest_native_changes_even_with_equal_balances() {
        let mut samples = BTreeMap::from([(0, ("0".into(), "0".into())), (100, ("0".into(), "4".into()))]);
        for _ in 0..5 {
            for (start, end) in changes(&samples) {
                for height in subdivisions(start, end) {
                    samples.insert(height, ("0".into(), (height / 25).to_string()));
                }
            }
        }
        assert_eq!(changes(&samples), [(99, 100), (74, 75), (49, 50)]);
        assert_eq!(subdivisions(99, 100).count(), 0);
    }
}

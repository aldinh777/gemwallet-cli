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
struct StateAt<'a>(&'static str, &'a str, u64);

impl ToJsonRpcRequest for StateAt<'_> {
    fn method(&self) -> &'static str {
        self.0
    }

    fn params(&self) -> Value {
        json!([self.1, format!("0x{:x}", self.2)])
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

pub(super) fn quantity(value: &str) -> Result<u64, String> {
    value.strip_prefix("0x").and_then(|hex| u64::from_str_radix(hex, 16).ok()).ok_or_else(|| "Invalid RPC quantity".into())
}

fn rate_limited(error: &JsonRpcError) -> bool {
    error.code == 429 || (error.code == -32005 && error.message.to_ascii_lowercase().contains("rate")) || error.message.starts_with("HTTP error: status 429")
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

// TIP-20 balanceOf reverts at heights before token initialization.
pub(super) async fn tempo_contract_start<C: Client + Clone>(rpc: &JsonRpcClient<C>, contract: &str, heights: &[u64], known: u64) -> Result<u64, String> {
    let earlier: Vec<_> = heights.iter().copied().filter(|h| *h < known).collect();
    if earlier.is_empty() {
        return Ok(known);
    }
    let queries = earlier.iter().map(|&height| StateAt(method::ETH_GET_CODE, contract, height)).collect();
    let codes = state_batch(rpc, queries).await?;
    let mut first = known;
    for (height, code) in earlier.into_iter().zip(codes) {
        if code == "0x" {
            continue;
        }
        if !code.strip_prefix("0x").is_some_and(|hex| hex.len() % 2 == 0 && hex.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err("Invalid Tempo token code".into());
        }
        first = first.min(height);
    }
    Ok(first)
}

pub(super) async fn sample_batch<C: Client + Clone, Q: ToJsonRpcRequest + Clone + Send + Sync>(rpc: &JsonRpcClient<C>, chain: Chain, heights: usize, queries: Vec<Q>) -> Result<Vec<String>, String> {
    // Pace the combined batch by sampled heights, including time already spent on the RPC.
    let interval = match chain {
        Chain::Monad => Duration::from_millis(120 * (heights as u64).max(3)),
        _ if paced_batches(chain) => Duration::from_millis(110 * heights as u64),
        _ => return state_batch(rpc, queries).await,
    };
    let deadline = tokio::time::Instant::now() + interval;
    let values = state_batch(rpc, queries).await?;
    tokio::time::sleep_until(deadline).await;
    Ok(values)
}

// Account nonces also expose outgoing payments when the balance returns to its prior value.
pub(super) fn changes<T: PartialEq>(samples: &BTreeMap<u64, T>) -> Vec<(u64, u64)> {
    samples
        .iter()
        .rev()
        .zip(samples.iter().rev().skip(1))
        .filter_map(|((&end, after), (&start, before))| (before != after).then_some((start, end)))
        .take(3)
        .collect()
}

fn subdivisions(start: u64, end: u64, parts: u64) -> impl Iterator<Item = u64> {
    let width = end - start;
    let step = width.div_ceil(parts);
    (1..parts).map(move |i| step * i).take_while(move |offset| *offset < width).map(move |offset| start + offset)
}

pub fn uses_native_history(chain: Chain) -> bool {
    matches!(
        chain,
        Chain::Arbitrum
            | Chain::Arc
            | Chain::Celo
            | Chain::Gnosis
            | Chain::Base
            | Chain::Berachain
            | Chain::Ink
            | Chain::Linea
            | Chain::Manta
            | Chain::Monad
            | Chain::Optimism
            | Chain::Plasma
            | Chain::Polygon
            | Chain::Robinhood
            | Chain::Sonic
            | Chain::Unichain
            | Chain::XLayer
            | Chain::ZkSync
    )
}

fn paced_batches(chain: Chain) -> bool {
    matches!(chain, Chain::Arc | Chain::Monad | Chain::Base | Chain::Berachain | Chain::Ink | Chain::Plasma)
}

pub(super) fn initial_heights(chain: Chain, head: u64) -> Vec<u64> {
    const ARBITRUM_NITRO_GENESIS: u64 = 22_207_817;
    const CELO_L2_GENESIS: u64 = 31_056_500;
    let start = match chain {
        Chain::SmartChain => head.saturating_sub(4096),
        Chain::Arbitrum => ARBITRUM_NITRO_GENESIS.min(head),
        Chain::Celo => CELO_L2_GENESIS.min(head),
        _ => 0,
    };
    let mut heights = vec![start, head];
    let offsets: &[u64] = match chain {
        Chain::Robinhood => &[4096],
        Chain::Polygon => &[],
        _ if uses_native_history(chain) || chain == Chain::Hyperliquid => &[64, 4096, 262_144],
        _ => &[],
    };
    heights.extend(offsets.iter().copied().filter(|&distance| distance < head - start).map(|distance| head - distance));
    heights
}

pub(super) fn next_heights(chain: Chain, ranges: &[(u64, u64)]) -> Vec<u64> {
    let parts = match (chain, ranges.len()) {
        (Chain::Robinhood, 2 | 3) => 2,
        (_, 3) if paced_batches(chain) => 2,
        (_, 2) if paced_batches(chain) => 3,
        _ => 4,
    };
    ranges.iter().flat_map(|&(start, end)| subdivisions(start, end, parts)).collect()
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
    let mut heights = initial_heights(chain, head);
    let mut samples = BTreeMap::new();
    let blocks = loop {
        let balances: Vec<_> = heights.iter().map(|&height| StateAt(method::ETH_GET_BALANCE, address, height)).collect();
        let nonces = || heights.iter().map(|&height| StateAt(method::ETH_GET_TRANSACTION_COUNT, address, height)).collect::<Vec<_>>();
        let (balances, nonces) = if chain == Chain::XLayer {
            // Gas-free calls advance the nonce and can displace all actual OKB transfers.
            (state_batch(&rpc, balances).await?, Vec::new())
        } else if chain == Chain::SmartChain {
            let balances = state_batch(&rpc, balances).await?;
            tokio::time::sleep(Duration::from_millis(350)).await;
            (balances, state_batch(&rpc, nonces()).await?)
        } else if paced_batches(chain) {
            let mut values = sample_batch(&rpc, chain, heights.len(), balances.into_iter().chain(nonces()).collect()).await?;
            let nonces = values.split_off(heights.len());
            (values, nonces)
        } else {
            futures::try_join!(state_batch(&rpc, balances), state_batch(&rpc, nonces()))?
        };
        for (index, (height, balance)) in heights.into_iter().zip(balances).enumerate() {
            if !balance.strip_prefix("0x").is_some_and(|hex| (1..=64).contains(&hex.len()) && hex.bytes().all(|c| c.is_ascii_hexdigit())) {
                return Err("Invalid balance from history RPC".into());
            }
            let nonce = nonces.get(index).map(|value| quantity(value)).transpose()?;
            samples.insert(height, (balance, nonce));
        }
        let ranges = changes(&samples);
        heights = next_heights(chain, &ranges);
        if heights.is_empty() {
            break ranges;
        }
    };
    if blocks.is_empty() {
        return Ok(Vec::new());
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
    fn history_search_respects_available_state() {
        assert!(uses_native_history(Chain::XLayer));
        assert!(!uses_native_history(Chain::Hyperliquid));
        assert_eq!(initial_heights(Chain::SmartChain, 10_000), [5904, 10_000]);
        assert_eq!(initial_heights(Chain::SmartChain, 20), [0, 20]);
        assert_eq!(initial_heights(Chain::Polygon, 10_000), [0, 10_000]);
        assert_eq!(initial_heights(Chain::Monad, 64), [0, 64]);
        assert_eq!(initial_heights(Chain::Arbitrum, 22_207_900), [22_207_817, 22_207_900, 22_207_836]);
    }

    #[test]
    fn native_history_finds_sparse_and_recent_changes_in_bounded_batches() {
        let head = 150_000_000;
        for chain in [
            Chain::Arbitrum,
            Chain::Base,
            Chain::Monad,
            Chain::Optimism,
            Chain::Robinhood,
            Chain::Berachain,
            Chain::Linea,
            Chain::ZkSync,
            Chain::Ink,
            Chain::Unichain,
            Chain::Manta,
            Chain::Arc,
            Chain::Celo,
            Chain::Gnosis,
            Chain::Sonic,
            Chain::Plasma,
        ] {
            assert!(uses_native_history(chain));
            let start = match chain {
                Chain::Arbitrum => 22_207_817,
                Chain::Celo => 31_056_500,
                _ => 0,
            };
            let limit = match chain {
                Chain::Robinhood => 3,
                Chain::Arc | Chain::Monad | Chain::Base | Chain::Berachain | Chain::Ink | Chain::Plasma => 5,
                _ => 9,
            };
            for blocks in [vec![start + 42], vec![head - 3, head - 200, head - 5000], vec![start + 23, start + 22, start + 21]] {
                let mut samples = BTreeMap::new();
                let mut heights = initial_heights(chain, head);
                let mut rounds = 0;
                while !heights.is_empty() {
                    rounds += 1;
                    assert!(heights.len() <= limit && rounds <= 32);
                    for height in heights {
                        let nonce = blocks.iter().filter(|&&block| block <= height).count();
                        samples.insert(height, ("0".to_string(), nonce.to_string()));
                    }
                    heights = next_heights(chain, &changes(&samples));
                }
                assert_eq!(changes(&samples), blocks.into_iter().map(|block| (block - 1, block)).collect::<Vec<_>>());
            }
        }
    }

    #[tokio::test]
    #[ignore = "queries recent BSC blocks through BlastAPI"]
    async fn recent_bsc_history_live() {
        let address = "0x34b1b946e55c5aa1fe4c4b3dc313ff17f8af8149";
        let node = primitives::node_config::get_nodes_for_chain(Chain::SmartChain).remove(0);
        let rows = native_history(Chain::SmartChain, node.url, address).await.unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row.chain == Chain::SmartChain));
    }

    #[test]
    fn distinguishes_rpc_throttling_from_log_range_limits() {
        let limited = |message: &str| rate_limited(&JsonRpcError { code: -32005, message: message.into() });
        assert!(limited("Rate Limited"));
        assert!(!limited("block range too large"));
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
        let results = state_batch(&JsonRpcClient::new(client), (1..=3).map(|height| StateAt(method::ETH_GET_BALANCE, "address", height)).collect()).await.unwrap();
        assert_eq!(results, ["0x1", "0x2", "0x0"]);
    }

    #[test]
    fn finds_newest_native_changes_even_with_equal_balances() {
        let mut samples: BTreeMap<u64, (String, String)> = BTreeMap::from([(0, ("0".into(), "0".into())), (100, ("0".into(), "4".into()))]);
        for _ in 0..5 {
            for (start, end) in changes(&samples) {
                for height in subdivisions(start, end, 4) {
                    samples.insert(height, ("0".into(), (height / 25).to_string()));
                }
            }
        }
        assert_eq!(changes(&samples), [(99, 100), (74, 75), (49, 50)]);
        assert_eq!(subdivisions(99, 100, 4).count(), 0);
    }
}

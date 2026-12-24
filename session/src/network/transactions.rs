use super::{WalletNetwork, http_client};
use chain_traits::{ChainTraits, TransactionsRequest, TransactionsResult};
use futures::{StreamExt, stream};
use gem_client::ClientExt;
use gem_hypercore::rpc::client::HyperCoreClient;
use gem_jsonrpc::grpc::AlienGrpcTransport;
use gem_sui::rpc::{SuiClient, SuiIndexer, SuiProvider};
use primitives::node_config::NodeRegion;
use primitives::{Chain, ChainType, Transaction, TransactionIdRequest};
use serde::Deserialize;
use std::sync::Arc;

const LIMIT: usize = 20;

pub(crate) enum HistoryRequest {
    Address,
    Hash(String),
}

#[derive(Deserialize)]
struct HypurrScanPage {
    success: bool,
    transactions: Vec<HypurrScanTransaction>,
}

#[derive(Deserialize)]
struct HypurrScanTransaction {
    tx_hash: String,
}

#[derive(Deserialize)]
struct RoutescanPage {
    items: Vec<RoutescanTransaction>,
}

#[derive(Deserialize)]
struct RoutescanTransaction {
    #[serde(rename = "chainId")]
    chain_id: String,
    id: String,
}

impl RoutescanPage {
    fn ethereum_requests(self) -> Result<Vec<TransactionIdRequest>, String> {
        let chain = Chain::Ethereum;
        if self.items.iter().any(|item| item.chain_id != chain.network_id()) {
            return Err("Routescan returned transactions for a different network".into());
        }
        Ok(self.items.into_iter().take(LIMIT).map(|item| TransactionIdRequest::new(chain, item.id, None)).collect())
    }
}

fn valid_hash(chain: Chain, hash: &str) -> bool {
    let hex = |value: &str| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit());
    match chain.chain_type() {
        ChainType::Ethereum => hash.strip_prefix("0x").is_some_and(hex),
        ChainType::HyperCore => {
            let (digest, order) = hash.split_once(':').map_or((hash, None), |(digest, order)| (digest, Some(order)));
            digest.strip_prefix("0x").is_some_and(hex) && order.is_none_or(|id| id.parse::<u64>().is_ok_and(|value| value.to_string() == id))
        }
        ChainType::Solana => (64..=88).contains(&hash.len()) && gem_encoding::decode_base58(hash).is_ok_and(|bytes| bytes.len() == 64),
        ChainType::Sui => (32..=44).contains(&hash.len()) && gem_encoding::decode_base58(hash).is_ok_and(|bytes| bytes.len() == 32),
        ChainType::Bitcoin => hex(hash),
        _ => (32..=128).contains(&hash.len()) && hash.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
    }
}

fn checked_transaction(chain: Chain, address: &str, expected: Option<&str>, mut transaction: Transaction) -> Result<Transaction, String> {
    let evm = matches!(chain.chain_type(), ChainType::Ethereum | ChainType::HyperCore);
    let matches = |a: &str, b: &str| a == b || (evm && a.eq_ignore_ascii_case(b));
    if transaction.id.chain != chain || transaction.asset_id.chain != chain || !valid_hash(chain, transaction.hash()) || expected.is_some_and(|hash| !matches(hash, transaction.hash())) {
        return Err("Provider returned a mismatched transaction".into());
    }
    let parties = transaction.addresses().into_iter().filter(|party| matches(party, address)).collect::<Vec<_>>();
    if parties.is_empty() {
        return Err("Transaction does not involve this address".into());
    }
    if evm {
        transaction.id.hash.make_ascii_lowercase();
    }
    let row = transaction.finalize(parties);
    if row.asset_id.chain != chain || [&row.from, &row.to, &row.asset_id.to_string()].iter().any(|field| field.chars().any(char::is_control)) {
        return Err("Invalid transaction details".into());
    }
    Ok(row)
}

async fn resolve(provider: &dyn ChainTraits, chain: Chain, address: &str, request: TransactionIdRequest) -> Result<Transaction, String> {
    if request.chain != chain || !valid_hash(chain, &request.hash) {
        return Err("Invalid transaction hash for this network".into());
    }
    let hash = request.hash.clone();
    let transaction = provider
        .get_transaction_by_hash(request)
        .await
        .map_err(|_| "RPC transaction lookup failed")?
        .ok_or("Transaction unavailable, unconfirmed or unsupported")?;
    checked_transaction(chain, address, Some(&hash), transaction)
}

fn zelcore_history_url(chain: Chain, node: &str) -> Option<&'static str> {
    let url = match chain {
        Chain::Bitcoin => "https://blockbook.btc.zelcore.io",
        Chain::Zcash => "https://blockbook.zec.zelcore.io",
        _ => return None,
    };
    NodeRegion::all().into_iter().any(|region| region.url(chain) == node.trim_end_matches('/')).then_some(url)
}

impl WalletNetwork {
    pub fn history_uses_zelcore(&self, chain: Chain) -> bool {
        zelcore_history_url(chain, &self.active_url(chain)).is_some()
    }

    async fn hypercore_history(&self, address: &str, request: HistoryRequest) -> Result<(Vec<Transaction>, usize), String> {
        let chain = Chain::HyperCore;
        if let HistoryRequest::Hash(hash) = &request
            && !valid_hash(chain, hash)
        {
            return Err("Invalid HyperCore transaction hash".into());
        }
        let client = HyperCoreClient::new(http_client(self.active_url(chain)));
        let (rows, unsupported) = client
            .wallet_history(address)
            .await
            .map_err(|error| format!("HyperCore history lookup failed · {}", crate::debug_log::provider_error_reason(error.as_ref())))?;
        let mut skipped = if matches!(request, HistoryRequest::Address) { unsupported } else { 0 };
        let mut matched = Vec::new();
        for row in rows {
            if let HistoryRequest::Hash(hash) = &request
                && !row.hash().eq_ignore_ascii_case(hash)
                && !row.hash().split_once(':').is_some_and(|(digest, _)| digest.eq_ignore_ascii_case(hash))
            {
                continue;
            }
            match checked_transaction(chain, address, None, row) {
                Ok(row) => matched.push(row),
                Err(_) => skipped += 1,
            }
            if matched.len() == LIMIT {
                break;
            }
        }
        if matches!(request, HistoryRequest::Hash(_)) && matched.is_empty() {
            return Err("Hash not found in recent HyperCore activity for this address".into());
        }
        Ok((matched, skipped))
    }

    pub(crate) async fn transaction_history(&self, chain: Chain, address: &str, request: HistoryRequest) -> Result<(Vec<Transaction>, usize), String> {
        if address.is_empty() || !address.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':')) {
            return Err("Invalid address for history lookup".into());
        }
        if chain == Chain::HyperCore {
            return self.hypercore_history(address, request).await;
        }
        let provider: Arc<dyn ChainTraits> = if chain == Chain::Sui {
            let transport = AlienGrpcTransport::new(Arc::new(super::transport::Transport::new()));
            let client = SuiClient::new_with_transport(self.active_url(chain), Arc::new(transport));
            let indexer = SuiIndexer::new(http_client("https://graphql.mainnet.sui.io/graphql".into()));
            Arc::new(SuiProvider::new(client, Box::new(indexer)))
        } else if let Some(url) = zelcore_history_url(chain, &self.active_url(chain)) {
            self.chain_factory.create_with_url(chain, url.into()).map_err(|_| "Zelcore history provider setup failed")?
        } else {
            self.provider(chain).map_err(|_| "RPC setup failed")?
        };
        if let HistoryRequest::Hash(hash) = request {
            let transaction = resolve(provider.as_ref(), chain, address, TransactionIdRequest::new(chain, hash, None)).await?;
            return Ok((vec![transaction], 0));
        }
        let result = if chain == Chain::Ethereum {
            let page = http_client("https://api.routescan.io".into())
                .get::<RoutescanPage>(&format!("/v2/network/mainnet/evm/{}/address/{address}/transactions?limit={LIMIT}", chain.network_id()))
                .await
                .map_err(|error| format!("Routescan history lookup failed · {}", crate::debug_log::client_error_reason(&error)))?;
            TransactionsResult::TransactionRequests(page.ethereum_requests()?)
        } else if chain == Chain::Hyperliquid {
            let query = serde_json::json!({"address": address, "limit": LIMIT});
            let page: HypurrScanPage = http_client("https://trace.hypurrscan.io".into())
                .post("/api/v1/indexed/transactions", &query)
                .await
                .map_err(|error| format!("HypurrScan history lookup failed · {}", crate::debug_log::client_error_reason(&error)))?;
            if !page.success {
                return Err("HypurrScan history lookup failed".into());
            }
            TransactionsResult::TransactionRequests(page.transactions.into_iter().take(LIMIT).map(|tx| TransactionIdRequest::new(chain, tx.tx_hash, None)).collect())
        } else if chain.chain_type() == ChainType::Ethereum {
            return Err("Address lookup unavailable here. Add a hash instead.".into());
        } else {
            provider
                .get_transactions_by_address(TransactionsRequest::new(address.to_owned(), LIMIT))
                .await
                .map_err(|error| format!("Address history lookup failed · {}", crate::debug_log::provider_error_reason(error.as_ref())))?
        };
        let results: Vec<_> = match result {
            TransactionsResult::Transactions(rows) => rows.into_iter().take(LIMIT).map(|row| checked_transaction(chain, address, None, row)).collect(),
            TransactionsResult::TransactionRequests(requests) => {
                stream::iter(requests.into_iter().take(LIMIT))
                    .map(|request| resolve(provider.as_ref(), chain, address, request))
                    .buffer_unordered(4)
                    .collect()
                    .await
            }
        };
        let total = results.len();
        let rows: Vec<_> = results.into_iter().filter_map(Result::ok).collect();
        let skipped = total - rows.len();
        Ok((rows, skipped))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zelcore_history_preserves_custom_nodes_and_networks() {
        for region in NodeRegion::all() {
            assert_eq!(zelcore_history_url(Chain::Bitcoin, &region.url(Chain::Bitcoin)), Some("https://blockbook.btc.zelcore.io"));
            assert_eq!(zelcore_history_url(Chain::Zcash, &region.url(Chain::Zcash)), Some("https://blockbook.zec.zelcore.io"));
            assert_eq!(zelcore_history_url(Chain::Zcash, &region.url(Chain::Bitcoin)), None);
            assert_eq!(zelcore_history_url(Chain::Litecoin, &region.url(Chain::Litecoin)), None);
        }
        assert_eq!(zelcore_history_url(Chain::Bitcoin, "https://custom.example/bitcoin"), None);
        assert_eq!(zelcore_history_url(Chain::Zcash, "https://custom.example/zcash"), None);
        assert_eq!(zelcore_history_url(Chain::Bitcoin, "https://gemnodes.com/bitcoin/custom"), None);
    }

    #[tokio::test]
    #[ignore = "queries public Zcash mainnet history"]
    async fn zcash_history_live() {
        check_live_history(Chain::Zcash, "t1TpJ6FzYvXzHYFGDNhy1LeDQDaxMycTUNk").await;
    }

    #[tokio::test]
    #[ignore = "queries public Bitcoin mainnet history"]
    async fn bitcoin_history_live() {
        check_live_history(Chain::Bitcoin, "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa").await;
    }

    #[tokio::test]
    #[ignore = "queries public Sui mainnet history"]
    async fn sui_history_live() {
        check_live_history(Chain::Sui, "0x93f65b8c16c263343bbf66cf9f8eef69cb1dbc92d13f0c331b0dcaeb76b4aab6").await;
    }

    #[tokio::test]
    #[ignore = "queries public HyperEVM mainnet history"]
    async fn hyperevm_history_live() {
        check_live_history(Chain::Hyperliquid, "0xBA4D1d35bCe0e8F28E5a3403e7a0b996c5d50AC4").await;
    }

    #[tokio::test]
    #[ignore = "queries public HyperCore mainnet history"]
    async fn hypercore_history_live() {
        check_live_history(Chain::HyperCore, "0xBA4D1d35bCe0e8F28E5a3403e7a0b996c5d50AC4").await;
    }

    #[tokio::test]
    #[ignore = "queries public Ethereum mainnet history"]
    async fn ethereum_history_live() {
        check_live_history(Chain::Ethereum, "0x000000000000000000000000000000000000dead").await;
    }

    #[test]
    fn routescan_history_requires_ethereum_chain_id() {
        let page: RoutescanPage = serde_json::from_str(r#"{"items":[{"chainId":"1","id":"0xabc"}]}"#).unwrap();
        assert_eq!(page.ethereum_requests().unwrap()[0].hash, "0xabc");
        let wrong: RoutescanPage = serde_json::from_str(r#"{"items":[{"chainId":"8453","id":"0xabc"}]}"#).unwrap();
        assert!(wrong.ethereum_requests().is_err());
    }

    async fn check_live_history(chain: Chain, address: &str) {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gw_{chain}_history_{nanos}"));
        let store = std::sync::Arc::new(crate::storage::LocalStore::open(Some(dir.clone())).unwrap());
        let network = WalletNetwork::new(store);
        let (rows, _) = network.transaction_history(chain, address, HistoryRequest::Address).await.unwrap();
        assert!(!rows.is_empty(), "No history for the public {chain} fixture");
        let tx = rows.iter().find(|row| row.state == primitives::TransactionState::Confirmed).unwrap();
        let (matched, skipped) = network.transaction_history(chain, address, HistoryRequest::Hash(tx.hash().into())).await.unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(matched[0].id, tx.id);
        drop(network);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn transaction_history_matches_secondary_bitcoin_outputs() {
        let output = |address: &str, value: u32| primitives::TransactionUtxoInput {
            address: address.into(),
            value: value.into(),
        };
        let mut tx = Transaction::mock_utxo(vec![output("sender", 100)], vec![output("other", 30), output("mine", 60)]);
        tx.id.hash = "ab".repeat(32);
        let row = checked_transaction(Chain::Bitcoin, "mine", None, tx).unwrap();
        assert_eq!(row.direction, primitives::TransactionDirection::Incoming);
        assert_eq!(row.value, 60u32.into());
    }

    #[test]
    fn hypercore_history_accepts_scoped_fill_ids() {
        let digest = format!("0x{}", "ab".repeat(32));
        let mut row = Transaction::mock();
        row.id.chain = Chain::HyperCore;
        row.asset_id.chain = Chain::HyperCore;
        row.id.hash = format!("{digest}:42");
        row.from = "0xAbC".into();
        assert!(checked_transaction(Chain::HyperCore, "0xabc", None, row.clone()).is_ok());
        assert!(checked_transaction(Chain::HyperCore, "other", None, row).is_err());
        assert!(!valid_hash(Chain::HyperCore, &format!("{digest}:not-an-order")));
        assert!(!valid_hash(Chain::Hyperliquid, &format!("{digest}:42")));
    }

    #[test]
    fn transaction_history_checks_network_hash_and_parties() {
        let chain = Chain::Ethereum;
        let mut tx = Transaction::mock();
        let hash = format!("0x{}", "ab".repeat(32));
        tx.id.hash.clone_from(&hash);
        tx.to = "0xABC".into();
        assert!(checked_transaction(chain, "0xabc", Some(&hash), tx.clone()).is_ok());
        assert!(checked_transaction(chain, "0xfrom", Some(&hash), tx.clone()).is_ok());
        assert!(checked_transaction(chain, "other", Some(&hash), tx.clone()).is_err());
        assert!(checked_transaction(chain, "0xabc", Some("wrong"), tx.clone()).is_err());
        assert!(checked_transaction(Chain::Base, "0xabc", None, tx.clone()).is_err());
        tx.id.hash = "ab".repeat(32);
        tx.id.chain = Chain::Bitcoin;
        tx.asset_id.chain = Chain::Bitcoin;
        assert!(checked_transaction(Chain::Bitcoin, "0xabc", None, tx).is_err());
        assert!(!valid_hash(chain, "../bad"));
        assert!(valid_hash(Chain::Sui, &gem_encoding::encode_base58([5u8; 32])));
        assert!(!valid_hash(Chain::Sui, &gem_encoding::encode_base58([5u8; 31])));
        assert!(!valid_hash(Chain::Solana, &"0".repeat(88)));
    }
}

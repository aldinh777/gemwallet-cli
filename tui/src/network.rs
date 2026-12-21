use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use block_explorers::{get_block_explorer, get_block_explorers};
use chain_traits::{AccountOutput, ChainTraits};
use coingecko::{client::CoinGeckoClient, get_coingecko_market_id_for_chain};
use futures::future::try_join_all;
use futures::stream::{FuturesUnordered, StreamExt};
use gem_api::GemApiClient;
use gem_client::{Client, ClientError, ClientExt};
use gem_evm::{
    ethereum_address_checksum,
    rpc::{EthereumClient, discovery},
};
use gem_hypercore::rpc::client::HyperCoreClient;
use gem_jsonrpc::client::JsonRpcClient;
use gem_near::address::{address_to_public_key, is_implicit_address};
use gem_near::models::AccountAccessKeyPermission;
use gem_near::rpc::{NearClient, NearIndexer, NearProvider};
use gemstone::address::parse_address;
use gemstone::alien::AlienProvider;
use gemstone::config::public::API_URL;
use gemstone::gateway::{ChainClientFactory, GemGateway};
use gemstone::services::node::{GemNodeService, rules as node_rules};
use gemstone::{gem_swapper::GemSwapper, services::swap::GemSwapService};
use num_bigint::{BigInt, BigUint};
use number_formatter::{BigNumberFormatter, Decimal};
use prices::providers::defillama::{client::DefiLlamaClient, mapper::defillama_id_for_asset_id};
use prices::providers::frankfurter::{self, FiatQuote};
use primitives::node::Node;
use primitives::node_config::get_nodes_for_chain;
use primitives::{
    Account, AccountDataType, Asset, AssetBalance, AssetId, Balance, BroadcastOptions, Chain, DateTime, EVMChain, FeePriority, FeeRate, GasPriceType, Price, PriceProvider, SignerInput, Transaction, TransactionDirection,
    TransactionInputType, TransactionLoadData, TransactionLoadInput, TransactionLoadMetadata, TransactionPreloadInput, TransactionState, TransactionType, TransferAmountInput, Wallet,
};
use serde::Deserialize;
use tokio::sync::mpsc;

use crate::debug_log::{client_error_reason, error_reason, provider_error_reason};
use crate::storage::{LocalStore, validate_outputs};

const FASTNEAR_API_URL: &str = "https://api.fastnear.com";
const FASTNEAR_TRANSFERS_URL: &str = "https://transfers.main.fastnear.com";
const FASTNEAR_TX_URL: &str = "https://tx.main.fastnear.com";
const XBT_LIVE_API_URL: &str = "https://xbt.live";
const CHAIN_SCAN_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct XbtLiveWidgetResponse {
    price: Option<f64>,
    change_pct: Option<f64>,
    updated: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct XbtLiveSeriesResponse {
    #[serde(default)]
    points: Vec<[f64; 2]>,
}

fn compute_xbt_24h_change_pct(current_price: f64, quote_timestamp: Option<f64>, points: &[[f64; 2]]) -> Option<f64> {
    const DAY_MS: f64 = 86_400_000.0;
    const MAX_SAMPLE_DISTANCE_MS: f64 = 3_600_000.0;

    let valid_points = points.iter().filter(|point| point[0].is_finite() && point[1].is_finite() && point[1] > 0.0);
    let quote_timestamp = quote_timestamp
        .filter(|timestamp| timestamp.is_finite() && *timestamp > 0.0)
        .or_else(|| valid_points.clone().map(|point| point[0]).reduce(f64::max))?;
    let target = quote_timestamp - DAY_MS;
    let distance = |point: &[f64; 2]| (point[0] - target).abs();
    let sample = valid_points.min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
    let change = ((current_price - sample[1]) / sample[1]) * 100.0;
    (distance(sample) <= MAX_SAMPLE_DISTANCE_MS && change.is_finite() && change > -100.0).then_some(change)
}

#[derive(Debug, Deserialize)]
struct FastNearPublicKeyResponse {
    #[serde(default)]
    account_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PreparedTransfer {
    pub contract_method: Option<Box<crate::contract::MethodCall>>,
    pub utxo_plan: Option<Box<primitives::UtxoPlan>>,
    pub chain: Chain,
    pub asset: Asset,
    pub from_address: String,
    pub to_address: String,
    pub value: BigUint,
    pub memo: Option<String>,
    pub fee_priority: FeePriority,
    pub load_input: TransactionLoadInput,
    pub load_data: TransactionLoadData,
}

fn same_fee(a: &primitives::TransactionFee, b: &primitives::TransactionFee) -> bool {
    a.fee == b.fee && a.fee_asset == b.fee_asset && a.gas_price_type == b.gas_price_type && a.gas_limit == b.gas_limit && a.options == b.options
}

impl PreparedTransfer {
    pub fn matches_review(&self, other: &Self) -> bool {
        if let TransactionInputType::Generic { extra, .. } = &self.load_input.input_type {
            let TransactionInputType::Generic { extra: updated, .. } = &other.load_input.input_type else { return false };
            let (TransactionLoadMetadata::Evm { nonce, chain_id, .. }, TransactionLoadMetadata::Evm { nonce: fresh_nonce, chain_id: fresh_id, .. }) = (&self.load_input.metadata, &other.load_input.metadata) else {
                return false;
            };
            if nonce != fresh_nonce || chain_id != fresh_id || extra.to != updated.to || extra.data != updated.data {
                return false;
            }
        }
        self.utxo_plan == other.utxo_plan
            && self.chain == other.chain
            && self.asset.id == other.asset.id
            && self.from_address == other.from_address
            && self.load_input.metadata.payments() == other.load_input.metadata.payments()
            && self.to_address == other.to_address
            && self.value == other.value
            && self.memo == other.memo
            && self.load_input.is_max_value == other.load_input.is_max_value
            && std::mem::discriminant(&self.load_input.input_type) == std::mem::discriminant(&other.load_input.input_type)
            && same_fee(&self.load_data.fee, &other.load_data.fee)
    }

    pub fn signer_input(&self) -> SignerInput {
        SignerInput::new(self.load_input.clone(), self.load_data.fee.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainScanStatus {
    Scanning,
    Empty,
    Found { formatted_balance: String },
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct BalanceFetchUpdate {
    pub address: String,
    pub asset_id: AssetId,
    pub result: Result<Option<AssetBalance>, String>,
}

const MISSING_24H_CHANGE: f64 = -100.0;

#[derive(Debug, Clone, Default)]
pub struct PriceFetchOutcome {
    pub prices: HashMap<String, Price>,
    pub errors: HashMap<String, String>,
}

#[derive(Debug)]
pub struct StatisticsAccountBalances {
    pub coin: Result<AssetBalance, String>,
    pub staking: Result<Option<AssetBalance>, String>,
    pub tokens: Result<Vec<AssetBalance>, String>,
}

struct AccountBalanceFetchResult {
    account: Account,
    token_ids: Vec<String>,
    outcome: Result<(AssetBalance, Vec<AssetBalance>, Option<String>), String>,
}

#[derive(Debug, Clone)]
pub struct NodeOverview {
    pub chain: Chain,
    pub active_url: String,
    pub available_nodes: Vec<Node>,
    pub active_explorer: String,
    pub available_explorers: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NodeCheckSummary {
    pub latest_block: Option<u64>,
    pub latency_ms: u64,
}

#[derive(Debug)]
pub struct HypercoreBalances {
    pub paths: HashMap<i64, Vec<gem_hypercore::models::spot::SpotPriceLeg>>,
    pub tokens: Vec<HypercoreTokenBalance>,
    pub spot_error: Option<String>,
    pub earn_error: Option<String>,
    pub price_error: Option<String>,
}

impl HypercoreBalances {
    pub fn tokens_with_balance(&self) -> impl Iterator<Item = &HypercoreTokenBalance> {
        self.tokens.iter().filter(|token| token.balance().is_some_and(|balance| !balance.is_zero()))
    }
}

#[derive(Debug)]
pub struct HypercoreTokenBalance {
    pub index: i64,
    pub symbol: String,
    pub price: Option<(f64, Option<f64>)>,
    pub spot: Option<Decimal>,
    pub earn: Option<Decimal>,
}

impl HypercoreTokenBalance {
    fn defi_spot(&self) -> Option<&Decimal> {
        static HYPE_INDEX: LazyLock<Option<i64>> = LazyLock::new(|| primitives::asset_constants::HYPERCORE_SPOT_HYPE_ASSET_ID.token_components()?.2.map(i64::from));
        self.spot.as_ref().filter(|_| Some(self.index) != *HYPE_INDEX)
    }

    pub fn includes_priced_spot(&self, id: &AssetId) -> bool {
        if id.chain != Chain::HyperCore || self.usd_price().is_none() || self.defi_spot().is_none_or(Decimal::is_zero) {
            return false;
        }
        id.token_components().is_some_and(|(symbol, _, index)| index.map_or(self.symbol == symbol, |index| self.index == i64::from(index)))
    }

    pub fn balance(&self) -> Option<Decimal> {
        match (self.defi_spot(), self.earn.as_ref()) {
            (Some(spot), Some(earn)) => Some(spot + earn),
            (Some(amount), None) | (None, Some(amount)) => Some(amount.clone()),
            (None, None) => None,
        }
    }

    pub fn usd_price(&self) -> Option<f64> {
        self.price.map(|(price, _)| price).filter(|price| price.is_finite() && *price > 0.0)
    }

    fn previous_usd_price(&self) -> Option<f64> {
        self.price.and_then(|(_, previous)| previous).filter(|price| price.is_finite() && *price > 0.0)
    }

    pub fn price_change_24h(&self) -> Option<f64> {
        Some((self.usd_price()? / self.previous_usd_price()? - 1.0) * 100.0).filter(|change| change.is_finite())
    }

    pub fn usd_value(&self) -> Option<f64> {
        Some(self.balance()?.to_f64()? * self.usd_price()?).filter(|value| value.is_finite())
    }

    pub fn market_pnl(&self) -> Option<f64> {
        Some(self.balance()?.to_f64()? * (self.usd_price()? - self.previous_usd_price()?)).filter(|pnl| pnl.is_finite())
    }
}

fn sum_hypercore_balances(balances: impl IntoIterator<Item = (i64, String)>) -> Result<BTreeMap<i64, Decimal>, String> {
    let mut totals = BTreeMap::new();
    for (token, amount) in balances {
        if amount.contains(['e', 'E']) {
            return Err(format!("Invalid Hyperliquid balance for token #{token}"));
        }
        let amount = amount.parse::<Decimal>().map_err(|error| error.to_string())?;
        *totals.entry(token).or_insert_with(Decimal::zero) += amount;
    }
    totals.retain(|_, amount| !amount.is_zero());
    Ok(totals)
}

mod contract;
mod history;
pub use history::ReferenceMarkets;
#[cfg(test)]
pub use history::XbtReference;
mod swap;
mod transport;
pub(crate) use transport::http_client;

pub(crate) use swap::{PreparedSwap, SwapRecipient};

#[derive(Debug, Default)]
pub struct TokenDiscovery {
    pub tokens: Vec<Asset>,
    pub failed: usize,
}

pub struct WalletNetwork {
    pub(crate) swap: Arc<GemSwapService>,
    store: Arc<LocalStore>,
    nodes: Arc<GemNodeService>,
    chain_factory: Arc<ChainClientFactory>,
    gateway: Arc<GemGateway>,
}

impl WalletNetwork {
    pub fn new(store: Arc<LocalStore>) -> Self {
        let alien: Arc<dyn AlienProvider> = Arc::new(transport::Transport::new());
        let nodes = Arc::new(GemNodeService::new(store.clone(), store.clone()));
        let chain_factory = Arc::new(ChainClientFactory::new(alien.clone(), nodes.clone(), store.clone(), store.clone()));
        let swapper = Arc::new(GemSwapper::new(alien.clone(), nodes.clone()));
        let swap = Arc::new(GemSwapService::new(swapper, store.clone()));
        let gateway = Arc::new(GemGateway::new(alien, nodes.clone(), store.clone(), store.clone()));

        Self { swap, store, nodes, chain_factory, gateway }
    }

    pub async fn historical_prices(coins: Vec<String>, cutoff: i64, include_fiat: bool) -> (HashMap<String, f64>, Vec<FiatQuote>) {
        let client = DefiLlamaClient::new(http_client("https://coins.llama.fi".into()));
        let fiat = async {
            if !include_fiat {
                return Vec::new();
            }
            // Use the last ECB reference day published by the selected UTC hour.
            let day = if cutoff.rem_euclid(86400) < 15 * 3600 { cutoff - 86400 } else { cutoff };
            let client = http_client(frankfurter::API_URL.to_string());
            frankfurter::get_fiat_rates(&client, DateTime::from_timestamp(day)).await.unwrap_or_default()
        };
        tokio::join!(fetch_historical_prices(&client, &coins, cutoff), fiat)
    }

    pub async fn fiat_rates() -> Result<Vec<FiatQuote>, String> {
        let client = http_client(frankfurter::API_URL.to_string());
        frankfurter::get_fiat_rates(&client, DateTime::now()).await.map_err(|error| error.to_string())
    }

    pub async fn seed_default_public_nodes(&self) {
        for chain in Chain::address_based() {
            let key = format!("node_{}", chain.as_ref());
            let current = gemstone::services::preferences::GemPreferencesStore::get(self.store.as_ref(), key);
            let is_retired_default = matches!(
                (chain, current.as_deref()),
                (Chain::Near, Some("https://rpc.mainnet.near.org"))
                    | (Chain::Robinhood, Some("https://rpc.mainnet.chain.robinhood.com"))
                    | (Chain::OpBNB, Some("https://opbnb.drpc.org"))
                    | (Chain::Polkadot, Some("https://polkadot-relay-rest-api.parity.io"))
                    | (Chain::Kusama, Some("https://kusama-relay-rest-api.parity.io"))
            );
            if (current.is_none() || is_retired_default)
                && let Some(public_node) = get_nodes_for_chain(chain).into_iter().next()
            {
                let _ = self.nodes.select_node(chain, public_node.url).await;
            }
        }
    }

    fn active_url(&self, chain: Chain) -> String {
        let key = format!("node_{}", chain.as_ref());
        gemstone::services::preferences::GemPreferencesStore::get(self.store.as_ref(), key)
            .or_else(|| get_nodes_for_chain(chain).into_iter().next().map(|node| node.url))
            .unwrap_or_else(|| node_rules::fallback_node(chain).url)
    }

    fn provider(&self, chain: Chain) -> Result<Arc<dyn ChainTraits>, String> {
        let url = self.active_url(chain);
        if chain == Chain::Near {
            let client = NearClient::new(JsonRpcClient::new(http_client(url)));
            let indexer = NearIndexer::new(http_client(FASTNEAR_TRANSFERS_URL.to_string()), http_client(FASTNEAR_TX_URL.to_string()), http_client(FASTNEAR_API_URL.to_string()));
            return Ok(Arc::new(NearProvider::new(client, Box::new(indexer))));
        }
        self.chain_factory.create_with_url(chain, url).map_err(|error| error.to_string())
    }

    pub async fn verify_near_full_access(&self, account: &Account) -> Result<(), String> {
        let public_key = address_to_public_key(&account.address)
            .ok()
            .or_else(|| account.extended_public_key.clone())
            .filter(|key| key.starts_with("ed25519:"))
            .ok_or("No public key is recorded for this NEAR account")?;
        let client = NearClient::new(JsonRpcClient::new(http_client(self.active_url(Chain::Near))));
        let access_key = client
            .get_account_access_key(&account.address, &public_key)
            .await
            .map_err(|_| "Could not confirm this account's full-access key with the NEAR node")?;
        if !matches!(access_key.permission, AccountAccessKeyPermission::FullAccess) {
            return Err("NEAR message signing requires a full-access key".into());
        }
        Ok(())
    }

    async fn discover_near_accounts_in(&self, accounts: &[Account]) -> Vec<Account> {
        self.discover_near_accounts(accounts).await.unwrap_or_default()
    }

    pub async fn discover_near_accounts(&self, accounts: &[Account]) -> Result<Vec<Account>, String> {
        let hex_account = accounts
            .iter()
            .find(|account| account.chain == Chain::Near && is_implicit_address(&account.address))
            .ok_or_else(|| "wallet has no Legacy NEAR address".to_string())?;
        let public_key = address_to_public_key(&hex_account.address).map_err(|error| format!("invalid NEAR address: {error}"))?;

        let mut discovered = Vec::new();
        if hex_account.extended_public_key.as_deref() != Some(public_key.as_str()) {
            discovered.push(Account {
                chain: Chain::Near,
                address: hex_account.address.clone(),
                derivation_path: hex_account.derivation_path.clone(),
                extended_public_key: Some(public_key.clone()),
            });
        }

        let api_client = http_client(FASTNEAR_API_URL.to_string());
        let path = format!("/v0/public_key/{public_key}");
        let response = api_client.get::<FastNearPublicKeyResponse>(&path).await.map_err(|error| format!("failed to fetch NEAR named accounts: {error}"))?;

        let rpc_client = NearClient::new(JsonRpcClient::new(http_client(self.active_url(Chain::Near))));
        let mut seen = std::collections::HashSet::new();
        for account_id in response.account_ids {
            if is_implicit_address(&account_id) || !seen.insert(account_id.clone()) {
                continue;
            }
            if let Ok(access_key) = rpc_client.get_account_access_key(&account_id, &public_key).await
                && matches!(access_key.permission, AccountAccessKeyPermission::FullAccess)
            {
                discovered.push(Account {
                    chain: Chain::Near,
                    address: account_id,
                    derivation_path: hex_account.derivation_path.clone(),
                    extended_public_key: Some(public_key.clone()),
                });
            }
        }

        Ok(discovered)
    }

    pub async fn list_nodes(&self, chains: &[Chain]) -> Vec<NodeOverview> {
        let mut results = Vec::with_capacity(chains.len());
        for &chain in chains {
            let available_nodes = self.nodes.get_nodes(chain).await.unwrap_or_else(|_| node_rules::default_nodes(chain));
            results.push(NodeOverview {
                chain,
                active_url: self.active_url(chain),
                available_nodes,
                active_explorer: self.active_explorer(chain),
                available_explorers: get_block_explorers(chain).into_iter().map(|explorer| explorer.name()).collect(),
            });
        }
        results
    }

    pub async fn select_node(&self, chain: Chain, url: String) -> Result<(), String> {
        let parsed = node_rules::node_url(&url).ok_or_else(|| "invalid https:// RPC URL".to_string())?;
        self.nodes.add_node(chain, parsed.clone()).await.map_err(|error| error.to_string())?;
        self.nodes.select_node(chain, parsed).await.map_err(|error| error.to_string())?;
        Ok(())
    }

    pub async fn delete_node(&self, chain: Chain, url: String) -> Result<(), String> {
        self.nodes.delete_node(chain, url).await.map_err(|error| error.to_string())
    }

    pub async fn check_node(&self, chain: Chain, url: &str) -> Result<NodeCheckSummary, String> {
        let started = Instant::now();
        let latest_block = if chain == Chain::Monero {
            let height = gem_monero::rpc::mainnet_height(&http_client(url.to_string())).await.map_err(|error| error.to_string())?;
            Some(height as u64)
        } else {
            self.gateway.check_node(chain, url).await.map_err(|error| error.to_string())?.latest_block_number
        };
        Ok(NodeCheckSummary {
            latest_block,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn active_explorer(&self, chain: Chain) -> String {
        let explorers = get_block_explorers(chain);
        let names = explorers.iter().map(|explorer| explorer.name()).collect::<Vec<_>>();
        let key = format!("explorer_{}", chain.as_ref());
        gemstone::services::preferences::GemPreferencesStore::get(self.store.as_ref(), key)
            .filter(|name| names.contains(name))
            .or_else(|| names.first().cloned())
            .unwrap_or_default()
    }

    pub fn select_explorer(&self, chain: Chain, name: String) -> Result<(), String> {
        let explorers = get_block_explorers(chain);
        if !explorers.iter().any(|explorer| explorer.name() == name) {
            return Err(format!("unknown explorer {name} for {chain}"));
        }
        gemstone::services::preferences::GemPreferencesStore::set(self.store.as_ref(), format!("explorer_{}", chain.as_ref()), name).map_err(|error| error.to_string())
    }

    pub async fn fetch_statistics_account(&self, account: &Account, token_ids: Vec<String>) -> StatisticsAccountBalances {
        let provider = match self.provider(account.chain) {
            Ok(provider) => provider,
            Err(error) => {
                let error = format!("RPC provider setup failed · {}", error_reason(&error));
                return StatisticsAccountBalances {
                    coin: Err(error.clone()),
                    staking: Err(error.clone()),
                    tokens: Err(error),
                };
            }
        };
        let address = &account.address;
        let coin = async { provider.get_balance_coin(address.clone()).await.map_err(|error| provider_error_reason(error.as_ref())) };
        let staking = async {
            if account.chain.supports_staking_balance() {
                provider.get_balance_staking(address.clone()).await.map_err(|error| provider_error_reason(error.as_ref()))
            } else {
                Ok(None)
            }
        };
        let tokens = async {
            if token_ids.is_empty() {
                Ok(Vec::new())
            } else {
                provider.get_balance_tokens(address.clone(), token_ids).await.map_err(|error| provider_error_reason(error.as_ref()))
            }
        };
        let (coin, staking, tokens) = tokio::join!(coin, staking, tokens);
        StatisticsAccountBalances { coin, staking, tokens }
    }

    pub async fn fetch_balances(&self, wallet: &Wallet, assets: &[Asset], progress_tx: Option<mpsc::UnboundedSender<Vec<BalanceFetchUpdate>>>) -> (Vec<(String, AssetBalance)>, Vec<String>) {
        self.fetch_wallet_balances(&wallet.accounts, assets, progress_tx).await
    }

    pub async fn fetch_balances_with_near_discovery(&self, wallet: &Wallet, assets: &[Asset], progress_tx: Option<mpsc::UnboundedSender<Vec<BalanceFetchUpdate>>>) -> (Vec<(String, AssetBalance)>, Vec<Account>, Vec<String>) {
        let discovered_near = self.discover_near_accounts_in(&wallet.accounts).await;
        let effective_accounts = merge_discovered_accounts(&wallet.accounts, &discovered_near);
        let (balances, errors) = self.fetch_wallet_balances(&effective_accounts, assets, progress_tx).await;
        (balances, discovered_near, errors)
    }

    pub async fn fetch_hypercore_balances(&self, addresses: Vec<String>) -> HypercoreBalances {
        let client = HyperCoreClient::new(http_client(self.active_url(Chain::HyperCore)));
        let mut symbols = HashMap::new();
        let spot = async {
            let accounts = try_join_all(addresses.iter().map(|address| client.get_spot_balances(address))).await.map_err(|error| provider_error_reason(error.as_ref()))?;
            sum_hypercore_balances(accounts.into_iter().flat_map(|account| account.balances).map(|balance| {
                let token = i64::from(balance.token);
                symbols.insert(token, balance.coin);
                (token, balance.total)
            }))
        };
        let earn = async {
            let accounts = try_join_all(addresses.iter().map(|address| client.get_borrow_lend_user_state(address)))
                .await
                .map_err(|error| provider_error_reason(error.as_ref()))?;
            sum_hypercore_balances(accounts.into_iter().flat_map(|account| account.token_to_state).map(|(token, balance)| (i64::from(token), balance.supply.value)))
        };
        let (spot, earn, markets) = tokio::join!(spot, earn, client.get_spot_meta_and_asset_contexts());
        let (mut prices, price_error) = match markets {
            Ok(markets) => {
                let prices = markets.usdc_quotes();
                symbols.extend(markets.0.tokens.into_iter().map(|token| (i64::from(token.index), token.name)));
                (prices, None)
            }
            Err(error) => (HashMap::new(), Some(provider_error_reason(error.as_ref()))),
        };

        let (spot, spot_error) = match spot {
            Ok(spot) => (spot, None),
            Err(error) => (BTreeMap::new(), Some(error)),
        };
        let (earn, earn_error) = match earn {
            Ok(earn) => (earn, None),
            Err(error) => (BTreeMap::new(), Some(error)),
        };
        let mut token_ids: Vec<_> = spot.keys().chain(earn.keys()).copied().collect();
        token_ids.sort_unstable();
        token_ids.dedup();
        let mut paths = HashMap::new();
        let mut tokens: Vec<_> = token_ids
            .into_iter()
            .map(|token| HypercoreTokenBalance {
                index: token,
                price: if token == 0 {
                    Some((1.0, Some(1.0)))
                } else {
                    i32::try_from(token).ok().and_then(|index| prices.remove(&index)).map(|quote| {
                        paths.insert(token, quote.path);
                        (quote.current, quote.previous)
                    })
                },
                symbol: symbols.remove(&token).unwrap_or_else(|| format!("Token #{token}")),
                spot: spot_error.is_none().then(|| spot.get(&token).cloned().unwrap_or_else(Decimal::zero)),
                earn: earn_error.is_none().then(|| earn.get(&token).cloned().unwrap_or_else(Decimal::zero)),
            })
            .collect();
        tokens.sort_by(|left, right| left.symbol.cmp(&right.symbol));
        HypercoreBalances {
            paths,
            tokens,
            spot_error,
            earn_error,
            price_error,
        }
    }

    pub async fn fetch_staking_balances(&self, wallet: &Wallet, assets: &[Asset]) -> (Vec<(String, AssetBalance)>, Vec<String>) {
        let target_accounts: Vec<Account> = wallet
            .accounts
            .iter()
            .filter(|account| account.chain.supports_staking_balance() && assets.iter().any(|asset| asset.chain() == account.chain && asset.id.is_native()))
            .cloned()
            .collect();
        let mut tasks = FuturesUnordered::new();
        for account in target_accounts {
            tasks.push(async move {
                let result = match self.provider(account.chain) {
                    Ok(provider) => {
                        let mut retry = 0;
                        loop {
                            match provider.get_balance_staking(account.address.clone()).await {
                                Err(error) if account.chain == Chain::Tron && error.to_string().contains("429") && retry < 3 => {
                                    tokio::time::sleep(Duration::from_secs(1u64 << retry)).await;
                                    retry += 1;
                                }
                                result => break result.map_err(|error| format!("{} ({}): {error}", account.chain, account.address)),
                            }
                        }
                    }
                    Err(error) => Err(format!("{} ({}): {error}", account.chain, account.address)),
                };
                (account, result)
            });
        }

        let mut balances = Vec::new();
        let mut errors = Vec::new();
        while let Some((account, result)) = tasks.next().await {
            match result {
                Ok(balance) => balances.push((account.address, balance.unwrap_or_else(|| AssetBalance::new_zero_balance(account.chain.as_asset_id())))),
                Err(error) => errors.push(error),
            }
        }
        (balances, errors)
    }

    async fn fetch_wallet_balances(&self, accounts: &[Account], assets: &[Asset], progress_tx: Option<mpsc::UnboundedSender<Vec<BalanceFetchUpdate>>>) -> (Vec<(String, AssetBalance)>, Vec<String>) {
        let mut tokens_by_chain: HashMap<Chain, Vec<String>> = HashMap::new();
        for asset in assets {
            if let Some(token_id) = asset.id.token_id.as_ref() {
                tokens_by_chain.entry(asset.chain()).or_default().push(token_id.clone());
            }
        }

        let target_accounts: Vec<Account> = accounts.iter().filter(|account| assets.iter().any(|asset| asset.chain() == account.chain)).cloned().collect();
        let (items, errors) = self.fetch_account_balances(target_accounts, &tokens_by_chain, None, progress_tx).await;
        let balances = items.into_iter().map(|(account, balance)| (account.address, balance)).collect();
        (balances, errors)
    }

    pub async fn scan_chain_balances(&self, candidate_accounts: Vec<Account>, progress_tx: Option<mpsc::UnboundedSender<(Chain, ChainScanStatus)>>) -> (Vec<Account>, Vec<(String, AssetBalance)>, Vec<String>) {
        let discovered_near = self.discover_near_accounts_in(&candidate_accounts).await;
        let effective_accounts = merge_discovered_accounts(&candidate_accounts, &discovered_near);

        let mut tasks = FuturesUnordered::new();
        for account in effective_accounts {
            tasks.push(self.fetch_single_account_balance(account, Vec::new(), Some(CHAIN_SCAN_TIMEOUT)));
        }

        let mut active_accounts = Vec::new();
        let mut balances = Vec::new();
        let mut errors = Vec::new();

        while let Some(res) = tasks.next().await {
            let chain = res.account.chain;
            match res.outcome {
                Ok((coin, tokens, _token_err)) => {
                    let mut chain_found_balance: Option<String> = None;
                    for balance in std::iter::once(coin).chain(tokens) {
                        if has_non_zero_balance(&balance.balance) || (chain == Chain::Ton && balance.asset_id.is_native() && balance.is_active) {
                            if chain_found_balance.is_none() {
                                chain_found_balance = Some(format_scan_balance(chain, &balance.balance));
                            }
                            if !active_accounts.iter().any(|item: &Account| item.chain == res.account.chain && item.address == res.account.address) {
                                active_accounts.push(res.account.clone());
                            }
                        }
                        balances.push((res.account.address.clone(), balance));
                    }
                    if let Some(tx) = &progress_tx {
                        let status = match chain_found_balance {
                            Some(formatted_balance) => ChainScanStatus::Found { formatted_balance },
                            None => ChainScanStatus::Empty,
                        };
                        let _ = tx.send((chain, status));
                    }
                }
                Err(error) => {
                    if let Some(tx) = &progress_tx {
                        let _ = tx.send((chain, ChainScanStatus::Failed(error.clone())));
                    }
                    errors.push(error);
                }
            }
        }

        (active_accounts, balances, errors)
    }

    pub async fn fetch_outputs(&self, chain: Chain, address: String) -> Result<(AssetBalance, Vec<AccountOutput>), String> {
        let provider = self.provider(chain)?;
        account_outputs(provider.as_ref(), address).await
    }

    async fn fetch_single_account_balance(&self, account: Account, token_ids: Vec<String>, per_chain_timeout: Option<Duration>) -> AccountBalanceFetchResult {
        let chain = account.chain;
        let address = account.address.clone();
        let provider = match self.provider(chain) {
            Ok(provider) => provider,
            Err(error) => {
                return AccountBalanceFetchResult {
                    account,
                    token_ids,
                    outcome: Err(format!("{chain}: {error}")),
                };
            }
        };
        let query_token_ids = token_ids.clone();
        let query = async move {
            let coin = if chain.is_utxo()
                && let Some(frozen) = self.store.frozen_outputs(chain, &address)
            {
                let (mut coin, outputs) = account_outputs(provider.as_ref(), address.clone()).await.map_err(|error| format!("{chain} ({address}): {error}"))?;
                frozen.split_balance(&mut coin, &outputs);
                coin
            } else {
                provider.get_balance_coin(address.clone()).await.map_err(|error| format!("{chain} ({address}): {error}"))?
            };
            if query_token_ids.is_empty() {
                return Ok((coin, Vec::new(), None));
            }
            match provider.get_balance_tokens(address.clone(), query_token_ids).await {
                Ok(tokens) => Ok((coin, tokens, None)),
                Err(error) => Ok((coin, Vec::new(), Some(format!("{chain} ({address}): {error}")))),
            }
        };
        let outcome = match per_chain_timeout {
            Some(limit) => tokio::time::timeout(limit, query).await.map_err(|_| format!("{chain} ({}: request timed out)", account.address)).and_then(|res| res),
            None => query.await,
        };
        AccountBalanceFetchResult { account, token_ids, outcome }
    }

    async fn fetch_account_balances(
        &self,
        accounts: Vec<Account>,
        tokens_by_chain: &HashMap<Chain, Vec<String>>,
        per_chain_timeout: Option<Duration>,
        progress_tx: Option<mpsc::UnboundedSender<Vec<BalanceFetchUpdate>>>,
    ) -> (Vec<(Account, AssetBalance)>, Vec<String>) {
        let mut tasks = FuturesUnordered::new();
        for account in accounts {
            let token_ids = tokens_by_chain.get(&account.chain).cloned().unwrap_or_default();
            tasks.push(self.fetch_single_account_balance(account, token_ids, per_chain_timeout));
        }

        let mut balances = Vec::new();
        let mut errors = Vec::new();
        while let Some(res) = tasks.next().await {
            let chain = res.account.chain;
            let address = res.account.address.clone();
            let mut updates = Vec::new();
            match res.outcome {
                Ok((coin, tokens, token_error)) => {
                    balances.push((res.account.clone(), coin.clone()));
                    updates.push(BalanceFetchUpdate {
                        address: address.clone(),
                        asset_id: coin.asset_id.clone(),
                        result: Ok(Some(coin)),
                    });
                    if let Some(err) = token_error {
                        errors.push(err.clone());
                        for token_id in res.token_ids {
                            updates.push(BalanceFetchUpdate {
                                address: address.clone(),
                                asset_id: AssetId::from_token(chain, &token_id),
                                result: Err(err.clone()),
                            });
                        }
                    } else {
                        for token in &tokens {
                            balances.push((res.account.clone(), token.clone()));
                        }
                        for token_id in res.token_ids {
                            let matched = tokens.iter().find(|t| t.asset_id.token_id.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(&token_id))).cloned();
                            let asset_id = matched.as_ref().map(|t| t.asset_id.clone()).unwrap_or_else(|| AssetId::from_token(chain, &token_id));
                            updates.push(BalanceFetchUpdate {
                                address: address.clone(),
                                asset_id,
                                result: Ok(matched),
                            });
                        }
                    }
                }
                Err(error) => {
                    errors.push(error.clone());
                    updates.push(BalanceFetchUpdate {
                        address: address.clone(),
                        asset_id: chain.as_asset_id(),
                        result: Err(error.clone()),
                    });
                    for token_id in res.token_ids {
                        updates.push(BalanceFetchUpdate {
                            address: address.clone(),
                            asset_id: AssetId::from_token(chain, &token_id),
                            result: Err(error.clone()),
                        });
                    }
                }
            }
            if let Some(tx) = &progress_tx
                && !updates.is_empty()
            {
                let _ = tx.send(updates);
            }
        }
        (balances, errors)
    }

    pub async fn fetch_prices(&self, assets: &[Asset]) -> PriceFetchOutcome {
        let xbt_id = Chain::BitcoinBlake2b.as_asset_id();
        let fetch_xbt = async {
            if assets.iter().any(|asset| asset.id == xbt_id) {
                Some(fetch_xbt_usd_price(&http_client(XBT_LIVE_API_URL.to_string())).await)
            } else {
                None
            }
        };
        let (mut outcome, xbt_quote) = tokio::join!(self.fetch_market_usd_prices(assets), fetch_xbt);
        match xbt_quote {
            Some(Ok(price)) => {
                outcome.prices.insert(xbt_id.to_string(), price);
            }
            Some(Err(reason)) => {
                outcome.errors.insert(xbt_id.to_string(), format!("XBT · XBT Live · {reason}"));
            }
            None => {}
        }
        outcome
    }

    async fn fetch_market_usd_prices(&self, assets: &[Asset]) -> PriceFetchOutcome {
        if assets.is_empty() {
            return PriceFetchOutcome::default();
        }

        let asset_ids = assets.iter().map(|asset| asset.id.clone()).collect();
        let api_client = GemApiClient::new(http_client(API_URL.to_string()));
        let mut outcome = fetch_gem_usd_prices(&api_client, asset_ids).await;

        let missing_tokens = missing_token_prices(assets, &outcome);
        let missing_native: Vec<(String, &str)> = assets
            .iter()
            .filter(|asset| !asset.id.is_token() && !outcome.prices.contains_key(&asset.id.to_string()))
            .filter_map(|asset| get_coingecko_market_id_for_chain(asset.chain()).map(|cg_id| (asset.id.to_string(), cg_id)))
            .collect();

        let native_quotes = async {
            let mut cg_error: Option<String> = None;
            if !missing_native.is_empty() {
                let cg_ids: Vec<String> = missing_native.iter().map(|(_, id)| (*id).to_string()).collect();
                let cg_client = CoinGeckoClient::new_with_client(http_client("https://api.coingecko.com".into()));
                match cg_client.get_coin_markets_ids(cg_ids, 250).await {
                    Ok(markets) => {
                        let by_id: HashMap<&str, _> = markets.iter().map(|market| (market.id.as_str(), market)).collect();
                        for (key, cg_id) in missing_native {
                            if let Some(market) = by_id.get(cg_id)
                                && let Some(price) = market.current_price
                                && price.is_finite()
                                && price > 0.0
                            {
                                outcome
                                    .prices
                                    .insert(key, Price::new(price, market.price_change_percentage_24h.unwrap_or(MISSING_24H_CHANGE), DateTime::now(), PriceProvider::Coingecko));
                            }
                        }
                    }
                    Err(error) => {
                        cg_error = Some(provider_error_reason(error.as_ref()));
                    }
                }
            }

            cg_error
        };
        let token_quotes = async {
            if missing_tokens.is_empty() {
                return PriceFetchOutcome::default();
            }
            let client = DefiLlamaClient::new(http_client("https://coins.llama.fi".into()));
            fetch_defillama_prices(&client, &missing_tokens).await
        };
        let (cg_error, fallback) = tokio::join!(native_quotes, token_quotes);
        outcome.prices.extend(fallback.prices);

        for asset in assets.iter().filter(|asset| asset.id != Chain::BitcoinBlake2b.as_asset_id()) {
            let key = asset.id.to_string();
            if outcome.prices.contains_key(&key) {
                outcome.errors.remove(&key);
            } else {
                let mut reasons = Vec::new();
                if gem_supports_prices(asset.chain()) {
                    let reason = outcome.errors.get(&key).map(String::as_str).unwrap_or("asset missing from response");
                    reasons.push(format!("Gem API /v1/assets · {reason}"));
                }
                if let Some(error) = fallback.errors.get(&key) {
                    reasons.push(format!("DefiLlama · {error}"));
                }
                if asset.id.is_native() && get_coingecko_market_id_for_chain(asset.chain()).is_some() {
                    reasons.push(format!("CoinGecko · {}", cg_error.as_deref().unwrap_or("no usable USD quote")));
                }
                if reasons.is_empty() {
                    reasons.push("no price provider available".into());
                }
                let mut reason = reasons.join(" · ");
                if !asset.symbol.is_empty() && asset.symbol.len() <= 16 && asset.symbol.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                    reason = format!("{} · {reason}", asset.symbol);
                }
                outcome.errors.insert(key, reason);
            }
        }

        outcome
    }

    pub async fn discover_tokens(&self, chain: Chain, address: String, enabled: Vec<AssetId>) -> Result<TokenDiscovery, String> {
        let provider = self.provider(chain)?;
        let contracts = match chain {
            Chain::Ethereum => discovery::blockscout_contracts(&http_client("https://eth.blockscout.com".into()), &address).await,
            Chain::SmartChain => discovery::binplorer_contracts(&http_client("https://api.binplorer.com".into()), &address).await,
            Chain::Hyperliquid => {
                let address = ethereum_address_checksum(&address).map_err(|_| "Invalid wallet address")?;
                let page = transport::get_text(format!("https://hyperevmscan.io/address/{address}")).await.map_err(|_| "HyperEVMScan unavailable")?;
                discovery::hyperevmscan_contracts(&page, &address)
            }
            Chain::XLayer => {
                let rpc = JsonRpcClient::new(http_client(self.active_url(chain)));
                EthereumClient::new(rpc, EVMChain::XLayer).recent_transfer_contracts(&address).await
            }
            Chain::Tron => return Err("Token discovery unavailable on Tron".into()),
            _ => {
                let balances = provider
                    .get_balance_assets(address)
                    .await
                    .map_err(|error| provider_error_reason(error.as_ref()))?
                    .ok_or_else(|| format!("Token discovery unavailable on {chain}"))?;
                Ok(balances
                    .into_iter()
                    .filter(|row| row.asset_id.chain == chain && has_non_zero_balance(&row.balance))
                    .filter_map(|row| row.asset_id.token_id)
                    .collect())
            }
        }
        .map_err(|error| format!("Token scan failed · {}", provider_error_reason(error.as_ref())))?;
        let candidates = token_candidates(chain, contracts, enabled);
        let mut lookups = futures::stream::iter(candidates)
            .map(|token| {
                let provider = &provider;
                async move {
                    if token.chars().any(char::is_control) || !provider.get_is_token_address(&token) {
                        return None;
                    }
                    let asset = provider.get_token_data(token.clone()).await.ok()?;
                    if asset.id != AssetId::token(chain, token) || asset.symbol.trim().is_empty() || asset.symbol.chars().chain(asset.name.chars()).any(char::is_control) || asset.decimals > 255 {
                        return None;
                    }
                    Some(asset)
                }
            })
            .buffer_unordered(6);
        let mut result = TokenDiscovery::default();
        while let Some(token) = lookups.next().await {
            match token {
                Some(row) => result.tokens.push(row),
                None => result.failed += 1,
            }
        }
        result.tokens.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.token_id.cmp(&b.id.token_id)));
        Ok(result)
    }

    pub async fn fetch_token_data(&self, chain: Chain, token_id: String) -> Result<Asset, String> {
        let provider = self.provider(chain)?;
        if !provider.get_is_token_address(&token_id) {
            return Err(format!("invalid token contract/address for {chain}"));
        }
        provider.get_token_data(token_id).await.map_err(|error| error.to_string())
    }

    pub async fn prepare_transfer(
        &self,
        wallet: &Wallet,
        asset: Asset,
        from_address: Option<&str>,
        recipient: &str,
        value: BigUint,
        memo: Option<String>,
        is_max_value: bool,
        priority: FeePriority,
        payments: Vec<primitives::TransactionUtxoInput>,
    ) -> Result<PreparedTransfer, String> {
        let chain = asset.chain();
        let account = wallet
            .accounts
            .iter()
            .find(|acc| acc.chain == chain && from_address.is_none_or(|addr| acc.address == addr))
            .ok_or_else(|| format!("wallet has no account for {chain}"))?;
        let to_address = parse_address(recipient, chain).ok_or_else(|| format!("invalid {chain} recipient address"))?;
        let provider = self.provider(chain)?;

        let input_type = TransactionInputType::Transfer { asset: asset.clone() };
        let fee_rates = provider.get_transaction_fee_rates(input_type.clone()).await.map_err(|error| format!("failed to fetch fee rates: {error}"))?;
        let selected_rate = FeeRate::find(&fee_rates, priority).or_else(|| fee_rates.first()).cloned().ok_or_else(|| "no fee rates returned by RPC".to_string())?;
        let selected_gas_price = select_transfer_gas_price(chain, &asset, is_max_value, selected_rate.gas_price_type);

        let references = if chain == Chain::Starknet {
            starknet_public_key_references(account)
        } else {
            near_public_key_reference(wallet, account).into_iter().collect()
        };
        let preload_input = TransactionPreloadInput {
            input_type: input_type.clone(),
            sender_address: account.address.clone(),
            destination_address: to_address.clone(),
            references,
        };
        let token_id = asset.id.token_id.clone();
        let (preload_res, coin_balance_res, token_balance_res) = tokio::join!(provider.get_transaction_preload(preload_input), provider.get_balance_coin(account.address.clone()), async {
            if let Some(id) = token_id {
                provider.get_balance_tokens(account.address.clone(), vec![id]).await
            } else {
                Ok(Vec::new())
            }
        });
        let mut metadata = preload_res.map_err(|error| format!("failed to preload transaction: {error}"))?;
        self.store.exclude_frozen(chain, &account.address, &mut metadata)?;
        if !payments.is_empty() {
            if payments.iter().any(|p| parse_address(&p.address, chain).as_ref() != Some(&p.address)) {
                return Err("Invalid recipient address".into());
            }
            metadata.set_payments(payments)?;
        }
        if metadata.is_memo_required() && !memo.as_deref().is_some_and(|memo| memo.trim().parse::<u32>().is_ok()) {
            return Err("The recipient requires a valid XRP destination tag".into());
        }
        let coin_balance = coin_balance_res.map_err(|error| format!("failed to fetch {chain} balance: {error}"))?.balance.available;
        let available_value = if asset.id.is_token() {
            token_balance_res
                .map_err(|error| format!("failed to fetch {} token balance: {error}", asset.symbol))?
                .into_iter()
                .find(|bal| bal.asset_id == asset.id)
                .map(|bal| bal.balance.available)
                .unwrap_or_default()
        } else {
            coin_balance.clone()
        };

        let mut load_input = TransactionLoadInput {
            input_type,
            sender_address: account.address.clone(),
            destination_address: to_address.clone(),
            value: value.clone(),
            gas_price: selected_gas_price,
            memo: memo.clone().filter(|text| !text.trim().is_empty()),
            is_max_value,
            metadata,
        };

        let load_data = provider.get_transaction_load(load_input.clone()).await.map_err(|error| format!("failed to load transaction fee/data: {error}"))?;
        let final_value = resolve_transfer_amount(&asset, &value, &available_value, &load_data.fee.fee_asset, &coin_balance, &load_data, is_max_value)?;

        if load_input.metadata.payments() != load_data.metadata.payments() || (!load_input.metadata.payments().is_empty() && value != final_value) {
            return Err("Transfer payments changed during fee estimation".into());
        }
        load_input.value = final_value.clone();
        load_input.metadata = load_data.metadata.clone();
        load_input.gas_price = load_data.fee.gas_price_type.clone();

        let utxo_plan = if chain.is_utxo() && asset.id.is_native() {
            let signer = gemstone::signer::ChainTransactionSigner::new(chain);
            let input = SignerInput::new(load_input.clone(), load_data.fee.clone());
            let mut plan = signer.utxo_plan(&input).map_err(|e| format!("Cannot review transaction inputs: {e}"))?;
            plan.balance = plan.balance.min(u64::try_from(&available_value).unwrap_or(u64::MAX));
            Some(Box::new(plan))
        } else {
            None
        };
        Ok(PreparedTransfer {
            contract_method: None,
            utxo_plan,
            chain,
            asset,
            from_address: account.address.clone(),
            to_address,
            value: final_value,
            memo: load_input.memo.clone(),
            fee_priority: selected_rate.priority,
            load_input,
            load_data,
        })
    }

    pub async fn fetch_starknet_account_deployed(&self, address: String) -> Result<bool, String> {
        let provider = self.provider(Chain::Starknet)?;
        let preload_input = TransactionPreloadInput {
            input_type: TransactionInputType::Account {
                asset: Asset::from_chain(Chain::Starknet),
                account_type: AccountDataType::Activate,
            },
            sender_address: address.clone(),
            destination_address: address,
            references: Vec::new(),
        };
        match provider.get_transaction_preload(preload_input).await {
            Ok(TransactionLoadMetadata::Starknet { is_deployed, .. }) => Ok(is_deployed),
            Ok(_) => Err("unexpected preload metadata for Starknet".to_string()),
            Err(error) => Err(error.to_string()),
        }
    }

    pub async fn prepare_activation(&self, wallet: &Wallet, chain: Chain, from_address: &str, priority: FeePriority) -> Result<PreparedTransfer, String> {
        let account = wallet
            .accounts
            .iter()
            .find(|acc| acc.chain == chain && acc.address == from_address)
            .ok_or_else(|| format!("wallet has no matching account for {chain}"))?;
        let references = match chain {
            Chain::Starknet => starknet_public_key_references(account),
            Chain::Ton => Vec::new(),
            _ => return Err("Unsupported activation network".into()),
        };
        let provider = self.provider(chain)?;
        let asset = Asset::from_chain(chain);
        let input_type = TransactionInputType::Account {
            asset: asset.clone(),
            account_type: AccountDataType::Activate,
        };
        let fee_rates = provider.get_transaction_fee_rates(input_type.clone()).await.map_err(|error| format!("failed to fetch fee rates: {error}"))?;
        let selected_rate = FeeRate::find(&fee_rates, priority).or_else(|| fee_rates.first()).cloned().ok_or_else(|| "no fee rates returned by RPC".to_string())?;
        let preload_input = TransactionPreloadInput {
            input_type: input_type.clone(),
            sender_address: account.address.clone(),
            destination_address: account.address.clone(),
            references,
        };
        let preload = provider.get_transaction_preload(preload_input);
        let (metadata, coin_balance) = if chain == Chain::Starknet {
            let (preload_res, balance_res) = tokio::join!(preload, provider.get_balance_coin(account.address.clone()));
            let balance = balance_res.map_err(|error| format!("failed to fetch Starknet balance: {error}"))?;
            (preload_res, Some(balance.balance.available))
        } else {
            (preload.await, None)
        };
        let metadata = metadata.map_err(|error| format!("failed to preload {chain} activation: {error}"))?;
        if matches!(metadata, TransactionLoadMetadata::Starknet { is_deployed: true, .. }) {
            return Err("Starknet account is already deployed".to_string());
        }

        let mut load_input = TransactionLoadInput {
            input_type,
            sender_address: account.address.clone(),
            destination_address: account.address.clone(),
            value: BigUint::ZERO,
            gas_price: selected_rate.gas_price_type,
            memo: None,
            is_max_value: false,
            metadata,
        };
        let load_data = provider.get_transaction_load(load_input.clone()).await.map_err(|error| format!("failed to load activation fee/data: {error}"))?;
        if coin_balance.is_some_and(|balance| BigInt::from(balance) < load_data.fee.fee) {
            let required = BigNumberFormatter::plain_value(big_int_to_uint(&load_data.fee.fee), asset.decimals).unwrap_or_else(|_| load_data.fee.fee.to_string());
            return Err(format!("Insufficient STRK balance to activate ({required} STRK required for deploy fee)"));
        }

        load_input.metadata = load_data.metadata.clone();
        load_input.gas_price = load_data.fee.gas_price_type.clone();

        Ok(PreparedTransfer {
            contract_method: None,
            utxo_plan: None,
            chain,
            asset,
            from_address: account.address.clone(),
            to_address: account.address.clone(),
            value: BigUint::ZERO,
            memo: None,
            fee_priority: selected_rate.priority,
            load_input,
            load_data,
        })
    }

    pub async fn recheck_transfer(&self, wallet: &Wallet, review: &PreparedTransfer) -> Result<PreparedTransfer, String> {
        match review.load_input.input_type {
            TransactionInputType::Generic { .. } => {
                let request = TransactionPreloadInput {
                    input_type: review.load_input.input_type.clone(),
                    sender_address: review.from_address.clone(),
                    destination_address: review.to_address.clone(),
                    references: Vec::new(),
                };
                let mut fresh = self.prepare_contract(wallet, request, review.value.clone(), Some(&review.load_input.gas_price)).await?;
                fresh.contract_method.clone_from(&review.contract_method);
                Ok(fresh)
            }
            TransactionInputType::Account { .. } => self.prepare_activation(wallet, review.chain, &review.from_address, review.fee_priority).await,
            TransactionInputType::Transfer { .. } => {
                self.prepare_transfer(
                    wallet,
                    review.asset.clone(),
                    Some(&review.from_address),
                    &review.to_address,
                    review.value.clone(),
                    review.memo.clone(),
                    review.load_input.is_max_value,
                    review.fee_priority,
                    review.load_input.metadata.payments().to_vec(),
                )
                .await
            }
            _ => Err("Unsupported transfer type".into()),
        }
    }

    pub async fn broadcast_transactions(&self, wallet: &primitives::WalletId, prepared: &PreparedTransfer, payloads: Vec<String>) -> Result<Vec<String>, String> {
        let provider = self.provider(prepared.chain)?;
        let mut hashes = Vec::with_capacity(payloads.len());
        for payload in payloads {
            let hash = crate::debug_log::during_broadcast(provider.transaction_broadcast(payload, BroadcastOptions::default()))
                .await
                .map_err(|error| format!("broadcast failed: {error}"))?;
            if hash.trim().is_empty() {
                return Err("No transaction hash returned".into());
            }
            self.store
                .upsert_transactions(wallet, vec![self.build_local_transaction(prepared, hash.clone())])
                .map_err(|e| format!("Submitted {hash}. Cannot save: {e}"))?;
            hashes.push(hash);
        }
        self.store.mark_send(wallet, None)?;
        Ok(hashes)
    }

    pub fn build_local_transaction(&self, prepared: &PreparedTransfer, hash: String) -> Transaction {
        let tx_type = match prepared.load_input.input_type {
            TransactionInputType::Account { .. } => TransactionType::AssetActivation,
            TransactionInputType::Generic { .. } => TransactionType::SmartContractCall,
            _ => TransactionType::Transfer,
        };
        let mut tx = Transaction::new(
            hash,
            prepared.asset.id.clone(),
            prepared.from_address.clone(),
            prepared.to_address.clone(),
            prepared.asset.id.token_id.clone(),
            tx_type,
            TransactionState::Pending,
            big_int_to_uint(&prepared.load_data.fee.fee),
            prepared.load_data.fee.fee_asset.clone(),
            prepared.value.clone(),
            prepared.memo.clone(),
            None,
            DateTime::now(),
        );
        let payments = prepared.load_input.metadata.payments();
        tx.direction = if !payments.is_empty() {
            tx.to.clear();
            tx.utxo_outputs = Some(payments.to_vec());
            TransactionDirection::Outgoing
        } else if prepared.from_address.eq_ignore_ascii_case(&prepared.to_address) {
            TransactionDirection::SelfTransfer
        } else {
            TransactionDirection::Outgoing
        };
        tx
    }

    pub fn explorer_tx_url(&self, chain: Chain, hash: &str) -> Option<String> {
        let name = self.active_explorer(chain);
        (!name.is_empty()).then(|| get_block_explorer(chain, &name).get_tx_url(hash))
    }

    pub fn explorer_address_url(&self, chain: Chain, address: &str) -> Option<String> {
        let name = self.active_explorer(chain);
        (!name.is_empty()).then(|| get_block_explorer(chain, &name).get_address_url(address))
    }
}

fn big_int_to_uint(value: &BigInt) -> BigUint {
    value.to_biguint().unwrap_or_default()
}

fn format_scan_balance(chain: Chain, balance: &Balance) -> String {
    let asset = Asset::from_chain(chain);
    let amount = if balance.available > BigUint::ZERO {
        &balance.available
    } else if balance.staked > BigUint::ZERO {
        &balance.staked
    } else if balance.reserved > BigUint::ZERO {
        &balance.reserved
    } else {
        &balance.available
    };
    let formatted = BigNumberFormatter::plain_value(amount, asset.decimals).unwrap_or_else(|_| amount.to_string());
    format!("{formatted} {}", asset.symbol)
}

fn merge_discovered_accounts(base: &[Account], discovered: &[Account]) -> Vec<Account> {
    let mut merged = base.to_vec();
    for account in discovered {
        if let Some(existing) = merged.iter_mut().find(|item| item.chain == account.chain && item.address == account.address) {
            if existing.extended_public_key.is_none() && account.extended_public_key.is_some() {
                existing.extended_public_key = account.extended_public_key.clone();
            }
        } else {
            merged.push(account.clone());
        }
    }
    merged
}

pub(crate) fn supports_token_discovery(chain: Chain) -> bool {
    use primitives::ChainType;

    // The TUI uses RPC-only EVM providers, except for the custom lookups in discover_tokens.
    matches!(chain, Chain::Ethereum | Chain::SmartChain | Chain::Hyperliquid | Chain::XLayer)
        || matches!(
            chain.chain_type(),
            ChainType::Algorand | ChainType::HyperCore | ChainType::Solana | ChainType::Stellar | ChainType::Sui | ChainType::Ton | ChainType::Xrp
        )
}

fn token_candidates(chain: Chain, contracts: Vec<String>, enabled: Vec<AssetId>) -> std::collections::BTreeSet<String> {
    let canonical = |token: String| if EVMChain::from_chain(chain).is_some() { gem_evm::ethereum_address_checksum_or_original(&token) } else { token };
    let enabled: std::collections::HashSet<_> = enabled.into_iter().filter(|id| id.chain == chain).filter_map(|id| id.token_id).map(canonical).collect();
    contracts.into_iter().map(canonical).filter(|token| !enabled.contains(token) && !AssetId::from_token(chain, token).is_native_mirror()).collect()
}

pub fn has_non_zero_balance(balance: &Balance) -> bool {
    [
        &balance.available,
        &balance.frozen,
        &balance.locked,
        &balance.staked,
        &balance.pending,
        &balance.pending_unconfirmed,
        &balance.rewards,
        &balance.reserved,
        &balance.earn,
        &balance.withdrawable,
    ]
    .into_iter()
    .any(|amount| *amount > BigUint::ZERO)
}

fn starknet_public_key_references(account: &Account) -> Vec<String> {
    account.extended_public_key.as_ref().map(|key| format!("0x{key}")).into_iter().collect()
}

pub fn near_public_key_reference(wallet: &Wallet, account: &Account) -> Option<String> {
    if account.chain != Chain::Near {
        return None;
    }
    if let Some(pk) = account.extended_public_key.as_deref()
        && pk.starts_with("ed25519:")
    {
        return Some(pk.to_string());
    }
    if let Ok(pk) = address_to_public_key(&account.address) {
        return Some(pk);
    }
    wallet
        .accounts
        .iter()
        .find(|item| item.chain == Chain::Near && is_implicit_address(&item.address))
        .and_then(|hex_account| address_to_public_key(&hex_account.address).ok())
}

pub fn select_transfer_gas_price(chain: Chain, asset: &Asset, is_max_value: bool, gas_price_type: GasPriceType) -> GasPriceType {
    let Some(evm_chain) = EVMChain::from_chain(chain) else {
        return gas_price_type;
    };
    if is_max_value && asset.id.is_native() {
        let bumped = gas_price_type.with_base_fee_increase(evm_chain.chain_stack().max_amount_base_fee_increase_percent());
        GasPriceType::regular(bumped.total_fee())
    } else {
        gas_price_type.with_base_fee_increase(100)
    }
}

async fn account_outputs(provider: &dyn ChainTraits, address: String) -> Result<(AssetBalance, Vec<AccountOutput>), String> {
    let (coin, outputs) = tokio::try_join!(provider.get_balance_coin(address.clone()), provider.get_account_outputs(address)).map_err(|error| error.to_string())?;
    validate_outputs(outputs.iter().map(|output| &output.utxo))?;
    Ok((coin, outputs))
}

pub fn resolve_transfer_amount(asset: &Asset, value: &BigUint, available_value: &BigUint, fee_asset: &AssetId, fee_asset_balance: &BigUint, load_data: &TransactionLoadData, is_max_value: bool) -> Result<BigUint, String> {
    let spendable = |bal: &BigUint| -> BigInt {
        let bal = BigInt::from(bal.clone());
        match load_data.metadata.get_utxo_value() {
            Some(utxo_val) => bal.min(BigInt::from(utxo_val)),
            None => bal,
        }
    };

    let transfer_amount = TransferAmountInput {
        input_type: TransactionInputType::Transfer { asset: asset.clone() },
        value: BigInt::from(value.clone()),
        available_value: spendable(available_value),
        fee_asset: fee_asset.clone(),
        fee_asset_balance: spendable(fee_asset_balance),
        fee: load_data.fee.fee.clone(),
        is_max_amount: is_max_value,
        destination_account_exists: load_data.metadata.get_is_destination_address_exist().ok(),
    }
    .calculate()
    .map_err(|error| error.to_string())?;

    transfer_amount.value.to_biguint().filter(|amount| *amount > BigUint::ZERO).ok_or_else(|| "insufficient balance after network fee".to_string())
}

async fn fetch_xbt_usd_price(client: &impl Client) -> Result<Price, String> {
    let widget = client.get::<XbtLiveWidgetResponse>("/api/widget").await.map_err(|error| client_error_reason(&error))?;
    let price = widget.price.filter(|value| value.is_finite() && *value > 0.0).ok_or("no usable USD quote")?;
    let change_24h = match widget.change_pct.filter(|value| value.is_finite() && *value > -100.0 && *value != 0.0) {
        Some(change) => change,
        None => client
            .get::<XbtLiveSeriesResponse>("/api/series?m=price&p=24h")
            .await
            .ok()
            .and_then(|series| compute_xbt_24h_change_pct(price, widget.updated, &series.points))
            .unwrap_or(MISSING_24H_CHANGE),
    };
    Ok(Price::new(price, change_24h, DateTime::now(), PriceProvider::Coingecko))
}

pub(crate) fn defillama_coin(id: &AssetId) -> Option<String> {
    let coin = defillama_id_for_asset_id(id)?;
    coin.bytes().all(|byte| byte.is_ascii_alphanumeric() || b":_-.".contains(&byte)).then_some(coin)
}

fn missing_token_prices(assets: &[Asset], outcome: &PriceFetchOutcome) -> BTreeMap<String, String> {
    assets
        .iter()
        .filter(|asset| asset.id.is_token())
        .filter_map(|asset| {
            let key = asset.id.to_string();
            if outcome.prices.contains_key(&key) {
                return None;
            }
            Some((key, defillama_coin(&asset.id)?))
        })
        .collect()
}

async fn fetch_historical_prices<C: Client>(client: &DefiLlamaClient<C>, coins: &[String], cutoff: i64) -> HashMap<String, f64> {
    let mut prices = HashMap::new();
    for batch in coins.chunks(30) {
        let Ok(response) = client.get_historical_prices(batch, cutoff).await else { continue };
        for coin in batch {
            if let Some(quote) = response.coins.get(coin)
                && quote.timestamp.is_some_and(|time| time.abs_diff(cutoff) <= 3600)
                && quote.price.is_finite()
                && quote.price > 0.0
            {
                prices.insert(coin.clone(), quote.price);
            }
        }
    }
    prices
}

async fn fetch_defillama_prices<C: Client>(client: &DefiLlamaClient<C>, missing: &BTreeMap<String, String>) -> PriceFetchOutcome {
    let mut outcome = PriceFetchOutcome::default();
    let entries = missing.iter().collect::<Vec<_>>();
    for batch in entries.chunks(30) {
        let coins = batch.iter().map(|(_, coin)| (*coin).clone()).collect::<Vec<_>>();
        let (quotes, changes) = tokio::join!(client.get_prices(&coins), client.get_daily_changes(&coins));
        for &(key, coin) in batch {
            let quote = match &quotes {
                Ok(response) => response.coins.get(coin).filter(|quote| quote.price.is_finite() && quote.price > 0.0),
                Err(error) => {
                    outcome.errors.insert(key.clone(), provider_error_reason(error.as_ref()));
                    continue;
                }
            };
            let Some(quote) = quote else {
                outcome.errors.insert(key.clone(), "no usable USD quote".into());
                continue;
            };
            let change = changes.as_ref().ok().and_then(|response| response.coins.get(coin)).copied().filter(|pct| pct.is_finite() && *pct > -100.0);
            let timestamp = quote.timestamp.and_then(DateTime::checked_from_timestamp).unwrap_or_else(DateTime::now);
            outcome.prices.insert(key.clone(), Price::new(quote.price, change.unwrap_or(MISSING_24H_CHANGE), timestamp, PriceProvider::DefiLlama));
        }
    }
    outcome
}

fn gem_supports_prices(chain: Chain) -> bool {
    !matches!(
        chain,
        Chain::Axelar | Chain::BitcoinBlake2b | Chain::Bittensor | Chain::InternetComputer | Chain::Kaspa | Chain::Kusama | Chain::Monero | Chain::Starknet
    )
}

async fn fetch_gem_usd_prices<C: Client>(client: &GemApiClient<C>, mut pending: Vec<AssetId>) -> PriceFetchOutcome {
    pending.retain(|id| gem_supports_prices(id.chain));
    let mut outcome = PriceFetchOutcome::default();
    while !pending.is_empty() {
        match client.get_assets(pending.clone(), Some("USD".to_string())).await {
            Ok(items) => {
                for item in items {
                    let key = item.asset.id.to_string();
                    match item.price {
                        Some(price) if price.price.is_finite() && price.price > 0.0 => {
                            outcome.prices.insert(key, price);
                        }
                        price => {
                            let reason = if price.is_some() { "returned an invalid USD quote" } else { "returned the asset without a USD quote" };
                            outcome.errors.insert(key, reason.into());
                        }
                    }
                }
                break;
            }
            Err(error) => {
                if let Some(index) = rejected_price_asset_index(&error).filter(|index| *index < pending.len()) {
                    let rejected = pending.remove(index);
                    outcome.errors.insert(rejected.to_string(), "HTTP 422 · Asset ID rejected by Gem API".into());
                } else {
                    let reason = client_error_reason(&error);
                    outcome.errors.extend(pending.into_iter().map(|id| (id.to_string(), reason.clone())));
                    break;
                }
            }
        }
    }
    outcome
}

fn rejected_price_asset_index(error: &ClientError) -> Option<usize> {
    let ClientError::Response { status: 422, message, .. } = error else {
        return None;
    };
    let detail = message.strip_prefix("Failed to deserialize the JSON body into the target type: [")?;
    let (index, _) = detail.split_once("]: Invalid AssetId at line ")?;
    index.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::{AssetType, GasPriceType, TransactionFee, TransactionLoadMetadata};

    #[test]
    fn test_sum_hypercore_balances_preserves_precision_and_token_identity() {
        let balances = sum_hypercore_balances([(0, "44.69692314".to_string()), (0, "0.00000001".to_string()), (197, "0.00000001".to_string()), (150, "0.0".to_string())]).unwrap();

        assert_eq!(balances.len(), 2);
        assert_eq!(balances[&0].to_plain_string(), "44.69692315");
        assert_eq!(balances[&197].to_plain_string(), "0.00000001");
    }

    #[test]
    fn test_hypercore_defi_excludes_only_spot_hype() {
        let mut token = HypercoreTokenBalance {
            index: 150,
            symbol: "HYPE".into(),
            price: Some((5.0, Some(10.0))),
            spot: Some("1.25".parse().unwrap()),
            earn: Some("0.75".parse().unwrap()),
        };
        assert_eq!(token.balance(), token.earn);
        assert_eq!(token.usd_value(), Some(3.75));
        assert_eq!(token.market_pnl(), Some(-3.75));
        assert!(!token.includes_priced_spot(&Chain::HyperCore.as_asset_id()));
        token.earn = None;
        assert!(token.balance().is_none());
    }

    #[test]
    fn test_hypercore_market_change_uses_combined_balance() {
        let mut token = HypercoreTokenBalance {
            index: 197,
            symbol: "UBTC".into(),
            price: Some((5.0, Some(10.0))),
            spot: Some("1.25".parse().unwrap()),
            earn: Some("0.75".parse().unwrap()),
        };

        assert_eq!(token.balance(), Some(Decimal::from(2)));
        assert_eq!(token.usd_value(), Some(10.0));
        assert_eq!(token.price_change_24h(), Some(-50.0));
        assert_eq!(token.market_pnl(), Some(-10.0));

        token.price = Some((5.0, None));
        assert_eq!(token.usd_price(), Some(5.0));
        assert_eq!(token.usd_value(), Some(10.0));
        assert_eq!(token.price_change_24h(), None);
        assert_eq!(token.market_pnl(), None);
    }

    #[tokio::test]
    async fn historical_prices_require_a_valid_quote_near_the_cutoff() {
        let client = DefiLlamaClient::new(gem_client::testkit::MockClient::new().with_get(|path| {
            assert_eq!(path, "/prices/historical/1700000000/coingecko:ethereum,old,zero,unknown,missing");
            Ok(serde_json::to_vec(&serde_json::json!({"coins":{
                "coingecko:ethereum":{"price": 2000.0,"timestamp":1700000000},
                "old":{"price": 2.0,"timestamp":1699900000},
                "zero":{"price":0.0,"timestamp":1700000000},
                "unknown":{"price":1.0},
                "extra":{"price":3.0,"timestamp":1700000000}
            }}))
            .unwrap())
        }));
        let coins = ["coingecko:ethereum", "old", "zero", "unknown", "missing"].map(String::from);
        assert_eq!(fetch_historical_prices(&client, &coins, 1700000000).await, HashMap::from([("coingecko:ethereum".into(), 2000.0)]));
    }

    #[tokio::test]
    async fn test_defillama_missing_token_prices() {
        let token = |chain, contract: &str| Asset::new(AssetId::token(chain, contract), "SP500 xStock".into(), "SPYx".into(), 18, primitives::AssetType::ERC20);
        let contract = "0x90A2a4c76b5D8c0bc892A69EA28Aa775a8f2dD48";
        let spy = token(Chain::XLayer, contract);
        let eth = token(Chain::Ethereum, contract);
        let mut primary = PriceFetchOutcome::default();
        primary.prices.insert(eth.id.to_string(), Price::new(710.0, 1.0, DateTime::now(), PriceProvider::Coingecko));
        let missing = missing_token_prices(&[spy.clone(), eth, Asset::from_chain(Chain::XLayer), token(Chain::XLayer, "bad,other:token")], &primary);
        assert_eq!(missing, BTreeMap::from([(spy.id.to_string(), format!("xlayer:{contract}"))]));
        let client = DefiLlamaClient::new(gem_client::testkit::MockClient::new().with_get(move |path| {
            let id = format!("xlayer:{contract}");
            let value = if path == format!("/prices/current/{id}") {
                serde_json::json!({"price": 702.5, "timestamp": 1797344576})
            } else {
                assert_eq!(path, format!("/percentage/{id}?period=1d"));
                serde_json::json!(-0.71)
            };
            Ok(serde_json::to_vec(&serde_json::json!({"coins":{(id): value}})).unwrap())
        }));
        let outcome = fetch_defillama_prices(&client, &missing).await;
        assert_eq!(outcome.prices[&spy.id.to_string()], Price::new(702.5, -0.71, DateTime::from_timestamp(1797344576), PriceProvider::DefiLlama));
    }

    #[tokio::test]
    async fn test_defillama_partial_batch_keeps_valid_quote_when_change_is_unavailable() {
        let client = DefiLlamaClient::new(gem_client::testkit::MockClient::new().with_get(|path| match path {
            "/prices/current/bsc:a,bsc:b,bsc:c" => Ok(br#"{"coins":{"bsc:a":{"price":3.5},"bsc:b":{"price":0}}}"#.to_vec()),
            "/percentage/bsc:a,bsc:b,bsc:c?period=1d" => Err(ClientError::Network("offline".into())),
            _ => panic!("unexpected request {path}"),
        }));
        let missing = ["a", "b", "c"].map(|id| (format!("smartchain_{id}"), format!("bsc:{id}"))).into();
        let outcome = fetch_defillama_prices(&client, &missing).await;
        assert_eq!(outcome.prices.len(), 1);
        assert_eq!(outcome.prices["smartchain_a"].price, 3.5);
        assert_eq!(outcome.prices["smartchain_a"].price_change_percentage_24h, MISSING_24H_CHANGE);
        assert_eq!(outcome.errors.len(), 2);
        assert!(outcome.errors.contains_key("smartchain_b") && outcome.errors.contains_key("smartchain_c"));
    }

    #[tokio::test]
    async fn test_gem_price_batch_skips_unsupported_chains_before_posting() {
        use gem_client::testkit::MockClient;

        let client = GemApiClient::new(MockClient::new().with_post(|path, body| {
            assert_eq!(path, "/v1/assets?currency=USD");
            let ids: Vec<String> = serde_json::from_slice(body).unwrap();
            assert_eq!(ids, ["tempo", "ethereum_token"]);
            let asset = Asset::from_chain(Chain::Tempo);
            let properties = primitives::AssetProperties::default(asset.id.clone());
            let unpriced = primitives::AssetBasic::new(asset, properties, primitives::AssetScore::default());
            Ok(serde_json::to_vec(&[unpriced]).unwrap())
        }));
        let mut ids = vec![Chain::BitcoinBlake2b.as_asset_id()];
        for chain in [Chain::Axelar, Chain::Bittensor, Chain::InternetComputer, Chain::Kaspa, Chain::Kusama, Chain::Monero, Chain::Starknet] {
            assert!(get_coingecko_market_id_for_chain(chain).is_some());
            ids.push(chain.as_asset_id());
        }
        ids.push(AssetId::from_token(Chain::Starknet, "token"));
        let skipped = fetch_gem_usd_prices(&client, ids.clone()).await;
        assert!(skipped.errors.is_empty() && skipped.prices.is_empty());
        ids.extend([Chain::Tempo.as_asset_id(), AssetId::from_token(Chain::Ethereum, "token")]);
        let mixed = fetch_gem_usd_prices(&client, ids).await;
        assert_eq!(mixed.errors.len(), 1);
        assert_eq!(mixed.errors["tempo"], "returned the asset without a USD quote");
    }

    #[tokio::test]
    async fn test_gem_price_batch_keeps_supported_assets_after_invalid_id() {
        use gem_client::testkit::MockClient;

        let client = GemApiClient::new(MockClient::new().with_post(|path, body| {
            assert_eq!(path, "/v1/assets?currency=USD");
            let ids: Vec<String> = serde_json::from_slice(body).unwrap();
            if let Some(index) = ids.iter().position(|id| id == "ethereum_unknown") {
                return Err(ClientError::Response {
                    status: 422,
                    message: format!("Failed to deserialize the JSON body into the target type: [{index}]: Invalid AssetId at line 1 column 13"),
                    body: Vec::new(),
                });
            }
            assert_eq!(ids, ["solana"]);
            let asset = Asset::from_chain(Chain::Solana);
            let properties = primitives::AssetProperties::default(asset.id.clone());
            let mut quote = primitives::AssetBasic::new(asset, properties, primitives::AssetScore::default());
            quote.price = Some(Price::new(120.0, 0.0, DateTime::now(), PriceProvider::Coingecko));
            Ok(serde_json::to_vec(&[quote]).unwrap())
        }));
        let ids = vec![Chain::Solana.as_asset_id(), AssetId::from_token(Chain::Ethereum, "unknown")];

        let outcome = fetch_gem_usd_prices(&client, ids).await;

        assert_eq!(outcome.prices["solana"].price, 120.0);
        assert_eq!(outcome.errors.len(), 1);
        assert_eq!(outcome.errors["ethereum_unknown"], "HTTP 422 · Asset ID rejected by Gem API");
    }

    #[test]
    fn test_resolve_transfer_amount_deducts_fee_for_max_native_send() {
        let eth = Asset::from_chain(Chain::Ethereum);
        let one_eth = BigUint::from(1_000_000_000_000_000_000u128);
        let fee = BigInt::from(210_000_000_000_000u128);
        let load_data = TransactionLoadData {
            fee: TransactionFee::new_gas_price_type(GasPriceType::eip1559(BigInt::from(10_000_000_000u64), BigInt::ZERO), fee, BigInt::from(21_000u64), HashMap::new(), eth.id.clone()),
            metadata: TransactionLoadMetadata::None,
        };

        let send_value = resolve_transfer_amount(&eth, &one_eth, &one_eth, &eth.id, &one_eth, &load_data, true).unwrap();
        assert_eq!(send_value, BigUint::from(999_790_000_000_000_000u128));

        // Non-max send of full balance fails cleanly instead of producing an unbroadcastable tx
        let non_max_err = resolve_transfer_amount(&eth, &one_eth, &one_eth, &eth.id, &one_eth, &load_data, false).unwrap_err();
        assert!(non_max_err.contains("insufficient"));
    }

    #[test]
    fn test_resolve_transfer_amount_checks_gas_for_token_max_send() {
        let usdc = Asset::new(
            AssetId::from_token(Chain::Ethereum, "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"),
            "USD Coin".to_string(),
            "USDC".to_string(),
            6,
            AssetType::ERC20,
        );
        let eth_id = Chain::Ethereum.as_asset_id();
        let token_bal = BigUint::from(5_000_000u64);
        let fee = BigInt::from(500_000_000_000_000u128);
        let load_data = TransactionLoadData {
            fee: TransactionFee::new_gas_price_type(GasPriceType::eip1559(BigInt::from(10_000_000_000u64), BigInt::ZERO), fee, BigInt::from(50_000u64), HashMap::new(), eth_id.clone()),
            metadata: TransactionLoadMetadata::None,
        };

        // Token max keeps full token amount when native ETH covers gas
        let ok_amount = resolve_transfer_amount(&usdc, &token_bal, &token_bal, &eth_id, &BigUint::from(1_000_000_000_000_000u128), &load_data, true).unwrap();
        assert_eq!(ok_amount, token_bal);

        // Fails if native ETH is insufficient for gas
        let gas_err = resolve_transfer_amount(&usdc, &token_bal, &token_bal, &eth_id, &BigUint::from(100u64), &load_data, true).unwrap_err();
        assert!(gas_err.contains("insufficient"));
    }

    #[test]
    fn test_select_transfer_gas_price_uses_legacy_for_evm_native_max() {
        let eth = Asset::from_chain(Chain::Ethereum);
        let rate = GasPriceType::eip1559(BigInt::from(20_000_000_000u64), BigInt::from(1_000_000_000u64));

        assert_eq!(select_transfer_gas_price(Chain::Ethereum, &eth, true, rate.clone()), GasPriceType::regular(BigInt::from(21_000_000_000u64)));
        assert_eq!(
            select_transfer_gas_price(Chain::Ethereum, &eth, false, rate),
            GasPriceType::eip1559(BigInt::from(40_000_000_000u64), BigInt::from(1_000_000_000u64))
        );

        let sol = Asset::from_chain(Chain::Solana);
        let sol_rate = GasPriceType::solana(BigInt::from(5_000u64), BigInt::from(100u64), BigInt::from(10u64));
        assert_eq!(select_transfer_gas_price(Chain::Solana, &sol, true, sol_rate.clone()), sol_rate);
    }

    #[test]
    fn test_fastnear_response_and_near_public_key_reference() {
        let parsed: FastNearPublicKeyResponse = serde_json::from_str(r#"{"account_ids":["aldinh777.near"],"public_key":"ed25519:6j4b6zUaty6fD1awqcGCCU9JYGCWYUgdJhQrzfZhqE25"}"#).unwrap();
        assert_eq!(parsed.account_ids, vec!["aldinh777.near"]);

        let hex_acc = Account {
            chain: Chain::Near,
            address: "5510e2b44cae6eb807e3e0e45d579dda058c274abcba15e5cb84636f5d1ee412".to_string(),
            derivation_path: "m/44'/397'/0'".to_string(),
            extended_public_key: None,
        };
        let named_acc = Account {
            chain: Chain::Near,
            address: "aldinh777.near".to_string(),
            derivation_path: "m/44'/397'/0'".to_string(),
            extended_public_key: None,
        };
        let wallet = Wallet {
            id: primitives::WalletId::Multicoin("w1".to_string()),
            external_id: None,
            name: "Test".to_string(),
            index: 0,
            wallet_type: primitives::WalletType::Multicoin,
            accounts: vec![hex_acc, named_acc.clone()],
            is_pinned: false,
            image_url: None,
            source: primitives::WalletSource::Import,
        };

        assert_eq!(near_public_key_reference(&wallet, &named_acc).as_deref(), Some("ed25519:6j4b6zUaty6fD1awqcGCCU9JYGCWYUgdJhQrzfZhqE25"));
    }

    #[test]
    fn discovery_deduplicates_contracts_and_excludes_enabled_tokens_on_the_same_chain() {
        let link = "0x514910771af9ca656af840dff83e8264ecf986ca";
        let checksum = ethereum_address_checksum(link).unwrap();
        let candidates = vec![link.into(), checksum.clone()];
        assert_eq!(
            token_candidates(Chain::Ethereum, candidates.clone(), vec![AssetId::token(Chain::SmartChain, link)]).into_iter().collect::<Vec<_>>(),
            vec![checksum]
        );
        assert!(token_candidates(Chain::Ethereum, candidates, vec![AssetId::token(Chain::Ethereum, link)]).is_empty());
    }

    #[test]
    fn test_has_non_zero_balance_and_merge_discovered_accounts() {
        assert!(!has_non_zero_balance(&Balance::coin_balance(BigUint::ZERO)));
        assert!(has_non_zero_balance(&Balance::coin_balance(BigUint::from(1u32))));
        assert!(has_non_zero_balance(&Balance::stake_balance(BigUint::from(5u32), BigUint::ZERO, None)));
        assert!(has_non_zero_balance(&Balance::with_reserved(BigUint::ZERO, BigUint::from(2u32))));

        let hex_acc = Account {
            chain: Chain::Near,
            address: "5510e2b44cae6eb807e3e0e45d579dda058c274abcba15e5cb84636f5d1ee412".to_string(),
            derivation_path: "m/44'/397'/0'".to_string(),
            extended_public_key: None,
        };
        let updated_hex = Account {
            extended_public_key: Some("ed25519:6j4b6zUaty6fD1awqcGCCU9JYGCWYUgdJhQrzfZhqE25".to_string()),
            ..hex_acc.clone()
        };
        let named_acc = Account {
            chain: Chain::Near,
            address: "aldinh777.near".to_string(),
            derivation_path: "m/44'/397'/0'".to_string(),
            extended_public_key: Some("ed25519:6j4b6zUaty6fD1awqcGCCU9JYGCWYUgdJhQrzfZhqE25".to_string()),
        };

        let merged = merge_discovered_accounts(&[hex_acc], &[updated_hex, named_acc]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].extended_public_key.as_deref(), Some("ed25519:6j4b6zUaty6fD1awqcGCCU9JYGCWYUgdJhQrzfZhqE25"));
        assert_eq!(merged[1].address, "aldinh777.near");
    }

    #[tokio::test]
    async fn test_xbt_zero_widget_change_uses_price_history() {
        let client = gem_client::testkit::MockClient::new().with_get(|path| {
            let response = match path {
                "/api/widget" => r#"{"price": 120, "changePct": 0, "updated": 1796536800000}"#,
                "/api/series?m=price&p=24h" => r#"{"points": [[1796450400000, 150], [1796454000000, 180], [1796540400000, 140]]}"#,
                _ => panic!("unexpected XBT request {path}"),
            };
            Ok(response.as_bytes().to_vec())
        });

        let quote = fetch_xbt_usd_price(&client).await.unwrap();
        assert_eq!(quote.price, 120.0);
        assert_eq!(quote.price_change_percentage_24h, -20.0);
    }

    #[test]
    fn test_xbt_live_widget_response_deserializes() {
        let parsed: XbtLiveWidgetResponse = serde_json::from_str(r#"{"price":165.34,"changePct":-13.62}"#).unwrap();
        assert_eq!(parsed.price, Some(165.34));
        assert_eq!(parsed.change_pct, Some(-13.62));

        let null_change: XbtLiveWidgetResponse = serde_json::from_str(r#"{"price":165.11,"changePct":null}"#).unwrap();
        assert_eq!(null_change.price, Some(165.11));
        assert_eq!(null_change.change_pct, None);

        let series: XbtLiveSeriesResponse = serde_json::from_str(r#"{"m":"price","unit":"usd","points":[[1796122845134,182.07],[1796209244570,165.61]]}"#).unwrap();
        let pct = compute_xbt_24h_change_pct(165.11, None, &series.points).unwrap();
        assert!((pct - (-9.31509858845499)).abs() < 1e-6);

        assert_eq!(get_nodes_for_chain(Chain::BitcoinBlake2b).first().map(|n| n.url.as_str()), Some("https://mempool.guide"));
        assert_eq!(get_nodes_for_chain(Chain::Robinhood).first().map(|n| n.url.as_str()), Some("https://robinhood.drpc.org"));
        assert_eq!(get_nodes_for_chain(Chain::OpBNB).first().map(|n| n.url.as_str()), Some("https://opbnb-mainnet-rpc.bnbchain.org"));
        assert_eq!(
            get_block_explorers(Chain::BitcoinBlake2b).first().map(|e| e.get_address_url("1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa")),
            Some("https://mempool.guide/address/1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa".to_string())
        );

        for (chain, cg_id, node_prefix) in [
            (Chain::Axelar, "axelar", "https://axelar-rest.publicnode.com"),
            (Chain::Kaspa, "kaspa", "https://api.kaspa.org"),
            (Chain::Starknet, "starknet", "https://starknet-rpc.publicnode.com"),
            (Chain::InternetComputer, "internet-computer", "https://rosetta-api.internetcomputer.org"),
        ] {
            assert_eq!(get_coingecko_market_id_for_chain(chain), Some(cg_id));
            assert!(get_nodes_for_chain(chain).first().is_some_and(|n| n.url.starts_with(node_prefix)), "unexpected default node for {chain:?}");
            assert!(!get_block_explorers(chain).is_empty(), "missing block explorer for {chain:?}");
        }
    }

    #[tokio::test]
    async fn test_seed_default_public_nodes_migrates_retired_defaults() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_nodes_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());

        gemstone::services::preferences::GemPreferencesStore::set(store.as_ref(), "node_near".into(), "https://rpc.mainnet.near.org".into()).unwrap();
        gemstone::services::preferences::GemPreferencesStore::set(store.as_ref(), "node_robinhood".to_string(), "https://rpc.mainnet.chain.robinhood.com".to_string()).unwrap();
        gemstone::services::preferences::GemPreferencesStore::set(store.as_ref(), "node_opbnb".to_string(), "https://opbnb.drpc.org".to_string()).unwrap();
        gemstone::services::preferences::GemPreferencesStore::set(store.as_ref(), "node_polkadot".to_string(), "https://polkadot-relay-rest-api.parity.io".to_string()).unwrap();
        gemstone::services::preferences::GemPreferencesStore::set(store.as_ref(), "node_kusama".to_string(), "https://kusama-relay-rest-api.parity.io".to_string()).unwrap();
        gemstone::services::preferences::GemPreferencesStore::set(store.as_ref(), "node_ethereum".to_string(), "https://custom.eth.rpc.example".to_string()).unwrap();

        let network = WalletNetwork::new(store.clone());
        network.seed_default_public_nodes().await;

        assert_eq!(gemstone::services::preferences::GemPreferencesStore::get(store.as_ref(), "node_world".to_string()), None);
        assert_eq!(network.active_url(Chain::Near), "https://free.rpc.fastnear.com");
        assert_eq!(network.active_url(Chain::Robinhood), "https://robinhood.drpc.org");
        assert_eq!(network.active_url(Chain::OpBNB), "https://opbnb-mainnet-rpc.bnbchain.org");
        assert_eq!(network.active_url(Chain::Polkadot), "https://polkadot-hub-rest-api.parity.io");
        assert_eq!(network.active_url(Chain::Kusama), "https://kusama-hub-rest-api.parity.io");
        assert_eq!(network.active_url(Chain::Ethereum), "https://custom.eth.rpc.example");

        let _ = std::fs::remove_dir_all(dir);
    }
}

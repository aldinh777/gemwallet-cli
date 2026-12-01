use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use block_explorers::get_block_explorers;
use chain_traits::{ChainTraits, TransactionsRequest, TransactionsResult};
use coingecko::{CoinGeckoClient, get_coingecko_market_id_for_chain};
use futures::future::join_all;
use gem_api::GemApiClient;
use gem_client::{ClientExt, RemoteProviderConfig};
use gem_jsonrpc::client::JsonRpcClient;
use gem_jsonrpc::rpc::RpcProvider as GenericRpcProvider;
use gem_near::address::{address_to_public_key, is_implicit_address};
use gem_near::models::AccountAccessKeyPermission;
use gem_near::rpc::{NearClient, NearIndexer, NearProvider};
use gem_reqwest::{NativeProvider, ReqwestClient, reqwest_client};
use gemstone::address::parse_address;
use gemstone::alien::{AlienError, AlienProvider, AlienResponse, AlienTarget};
use gemstone::config::public::API_URL;
use gemstone::gateway::{ChainClientFactory, GemGateway};
use gemstone::services::node::{GemNodeService, rules as node_rules};
use num_bigint::{BigInt, BigUint};
use primitives::node::Node;
use primitives::node_config::get_nodes_for_chain;
use primitives::{
    Account, Asset, AssetBalance, AssetId, BroadcastOptions, Chain, DateTime, EVMChain, FeePriority, FeeRate, GasPriceType, Price, PriceProvider, SignerInput, Transaction, TransactionDirection, TransactionInputType, TransactionLoadData,
    TransactionLoadInput, TransactionPreloadInput, TransactionState, TransactionType, TransferAmountInput, Wallet,
};
use serde::Deserialize;

use crate::storage::LocalStore;

const FASTNEAR_API_URL: &str = "https://api.fastnear.com";
const FASTNEAR_TRANSFERS_URL: &str = "https://transfers.main.fastnear.com";
const FASTNEAR_TX_URL: &str = "https://tx.main.fastnear.com";

#[derive(Debug, Deserialize)]
struct FastNearPublicKeyResponse {
    #[serde(default)]
    account_ids: Vec<String>,
}

#[derive(Debug)]
struct ReqwestAlienProvider {
    inner: NativeProvider,
}

impl ReqwestAlienProvider {
    fn new() -> Self {
        Self {
            inner: NativeProvider::new().set_debug(false),
        }
    }
}

#[async_trait]
impl AlienProvider for ReqwestAlienProvider {
    async fn request(&self, target: AlienTarget) -> Result<Arc<AlienResponse>, AlienError> {
        let response = GenericRpcProvider::request(&self.inner, target).await?;
        Ok(Arc::new(AlienResponse::new(response.status, response.headers, response.data)))
    }
}

#[derive(Debug, Clone)]
pub struct PreparedTransfer {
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

impl PreparedTransfer {
    pub fn signer_input(&self) -> SignerInput {
        SignerInput::new(self.load_input.clone(), self.load_data.fee.clone())
    }
}

#[derive(Debug, Clone)]
pub struct NodeOverview {
    pub chain: Chain,
    pub active_url: String,
    pub available_nodes: Vec<Node>,
}

#[derive(Debug, Clone)]
pub struct NodeCheckSummary {
    pub chain: Chain,
    pub url: String,
    pub latest_block: Option<u64>,
    pub latency_ms: u64,
}

pub struct WalletNetwork {
    store: Arc<LocalStore>,
    nodes: Arc<GemNodeService>,
    chain_factory: Arc<ChainClientFactory>,
    gateway: Arc<GemGateway>,
}

impl WalletNetwork {
    pub fn new(store: Arc<LocalStore>) -> Self {
        let alien: Arc<dyn AlienProvider> = Arc::new(ReqwestAlienProvider::new());
        let nodes = Arc::new(GemNodeService::new(store.clone(), store.clone()));
        let chain_factory = Arc::new(ChainClientFactory::new(alien.clone(), nodes.clone(), store.clone(), store.clone()));
        let gateway = Arc::new(GemGateway::new(alien, nodes.clone(), store.clone(), store.clone()));

        Self { store, nodes, chain_factory, gateway }
    }

    pub async fn seed_default_public_nodes(&self) {
        for chain in Chain::all() {
            let key = format!("node_{}", chain.as_ref());
            if gemstone::services::preferences::GemPreferencesStore::get(self.store.as_ref(), key).is_none()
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
            let client = NearClient::new(JsonRpcClient::new(ReqwestClient::new(url, reqwest_client())));
            let indexer = NearIndexer::new(ReqwestClient::new(FASTNEAR_TRANSFERS_URL.to_string(), reqwest_client()), ReqwestClient::new(FASTNEAR_TX_URL.to_string(), reqwest_client()));
            return Ok(Arc::new(NearProvider::new(client, Box::new(indexer))));
        }
        self.chain_factory.create_with_url(chain, url).map_err(|error| error.to_string())
    }

    pub async fn discover_near_accounts(&self, wallet: &Wallet) -> Vec<Account> {
        let Some(hex_account) = wallet.accounts.iter().find(|account| account.chain == Chain::Near && is_implicit_address(&account.address)) else {
            return Vec::new();
        };
        let Ok(public_key) = address_to_public_key(&hex_account.address) else {
            return Vec::new();
        };

        let mut discovered = Vec::new();
        if hex_account.extended_public_key.as_deref() != Some(public_key.as_str()) {
            discovered.push(Account {
                chain: Chain::Near,
                address: hex_account.address.clone(),
                derivation_path: hex_account.derivation_path.clone(),
                extended_public_key: Some(public_key.clone()),
            });
        }

        let api_client = ReqwestClient::new(FASTNEAR_API_URL.to_string(), reqwest_client());
        let path = format!("/v0/public_key/{public_key}");
        let Ok(response) = api_client.get::<FastNearPublicKeyResponse>(&path).await else {
            return discovered;
        };

        let rpc_client = NearClient::new(JsonRpcClient::new(ReqwestClient::new(self.active_url(Chain::Near), reqwest_client())));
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

        discovered
    }

    pub async fn list_nodes(&self, chains: &[Chain]) -> Vec<NodeOverview> {
        let mut results = Vec::with_capacity(chains.len());
        for &chain in chains {
            let available_nodes = self.nodes.get_nodes(chain).await.unwrap_or_else(|_| node_rules::default_nodes(chain));
            results.push(NodeOverview {
                chain,
                active_url: self.active_url(chain),
                available_nodes,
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
        let check = self.gateway.check_node(chain, url).await.map_err(|error| error.to_string())?;
        Ok(NodeCheckSummary {
            chain,
            url: check.url,
            latest_block: check.latest_block_number,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }

    pub async fn fetch_balances(&self, wallet: &Wallet, assets: &[Asset]) -> (Vec<(String, AssetBalance)>, Vec<Account>, Vec<String>) {
        let discovered_near = self.discover_near_accounts(wallet).await;
        let mut effective_accounts = wallet.accounts.clone();
        for account in &discovered_near {
            if !effective_accounts.iter().any(|existing| existing.chain == account.chain && existing.address == account.address) {
                effective_accounts.push(account.clone());
            }
        }

        let mut tokens_by_chain: HashMap<Chain, Vec<String>> = HashMap::new();
        for asset in assets {
            if let Some(token_id) = asset.id.token_id.as_ref() {
                tokens_by_chain.entry(asset.chain()).or_default().push(token_id.clone());
            }
        }

        let mut account_targets: Vec<(Chain, String, Vec<String>)> = Vec::new();
        for account in effective_accounts {
            if !assets.iter().any(|asset| asset.chain() == account.chain) {
                continue;
            }
            let tokens = tokens_by_chain.get(&account.chain).cloned().unwrap_or_default();
            account_targets.push((account.chain, account.address, tokens));
        }

        let tasks = account_targets.into_iter().map(|(chain, address, token_ids)| async move {
            let provider = match self.provider(chain) {
                Ok(provider) => provider,
                Err(error) => return Err(format!("{chain}: {error}")),
            };
            let mut chain_balances = Vec::new();
            let coin = provider.get_balance_coin(address.clone()).await.map_err(|error| format!("{chain} ({address}): {error}"))?;
            chain_balances.push((address.clone(), coin));
            if !token_ids.is_empty()
                && let Ok(tokens) = provider.get_balance_tokens(address.clone(), token_ids).await
            {
                for token in tokens {
                    chain_balances.push((address.clone(), token));
                }
            }
            Ok(chain_balances)
        });

        let results = join_all(tasks).await;
        let mut balances = Vec::new();
        let mut errors = Vec::new();
        for result in results {
            match result {
                Ok(items) => balances.extend(items),
                Err(error) => errors.push(error),
            }
        }
        (balances, discovered_near, errors)
    }

    pub async fn fetch_prices(&self, assets: &[Asset]) -> HashMap<String, Price> {
        let mut prices = HashMap::new();
        if assets.is_empty() {
            return prices;
        }

        let asset_ids = assets.iter().map(|asset| asset.id.clone()).collect();
        let api_client = GemApiClient::new(ReqwestClient::new(API_URL.to_string(), reqwest_client()));
        if let Ok(items) = api_client.get_assets(asset_ids, Some("USD".to_string())).await {
            for item in items {
                if let Some(price) = item.price {
                    prices.insert(item.asset.id.to_string(), price);
                }
            }
        }

        let missing_native: Vec<(&Asset, &str)> = assets
            .iter()
            .filter(|asset| !asset.id.is_token() && !prices.contains_key(&asset.id.to_string()))
            .filter_map(|asset| get_coingecko_market_id_for_chain(asset.chain()).map(|cg_id| (asset, cg_id)))
            .collect();

        if !missing_native.is_empty() {
            let cg_ids: Vec<String> = missing_native.iter().map(|(_, id)| (*id).to_string()).collect();
            let cg_client = CoinGeckoClient::new(RemoteProviderConfig {
                url: "https://api.coingecko.com".to_string(),
                key: String::new(),
            });
            if let Ok(markets) = cg_client.get_coin_markets_ids(cg_ids, 250).await {
                let by_id: HashMap<&str, _> = markets.iter().map(|market| (market.id.as_str(), market)).collect();
                for (asset, cg_id) in missing_native {
                    if let Some(market) = by_id.get(cg_id)
                        && let Some(price) = market.current_price
                    {
                        prices.insert(asset.id.to_string(), Price::new(price, market.price_change_percentage_24h.unwrap_or(0.0), DateTime::now(), PriceProvider::Coingecko));
                    }
                }
            }
        }

        prices
    }

    pub async fn fetch_token_data(&self, chain: Chain, token_id: String) -> Result<Asset, String> {
        let provider = self.provider(chain)?;
        if !provider.get_is_token_address(&token_id) {
            return Err(format!("invalid token contract/address for {chain}"));
        }
        provider.get_token_data(token_id).await.map_err(|error| error.to_string())
    }

    pub async fn fetch_transactions(&self, chain: Chain, address: String) -> Result<Vec<Transaction>, String> {
        let provider = self.provider(chain)?;
        match provider.get_transactions_by_address(TransactionsRequest::new(address, 25)).await {
            Ok(TransactionsResult::Transactions(txs)) => Ok(txs),
            Ok(TransactionsResult::TransactionRequests(_)) => Ok(Vec::new()),
            Err(error) => Err(error.to_string()),
        }
    }

    pub async fn prepare_transfer(&self, wallet: &Wallet, asset: Asset, from_address: Option<&str>, recipient: &str, value: BigUint, memo: Option<String>, is_max_value: bool, priority: FeePriority) -> Result<PreparedTransfer, String> {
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

        let references = near_public_key_reference(wallet, account).into_iter().collect();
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
        let metadata = preload_res.map_err(|error| format!("failed to preload transaction: {error}"))?;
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

        load_input.value = final_value.clone();
        load_input.metadata = load_data.metadata.clone();
        load_input.gas_price = load_data.fee.gas_price_type.clone();

        Ok(PreparedTransfer {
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

    pub async fn broadcast_transactions(&self, chain: Chain, payloads: Vec<String>) -> Result<Vec<String>, String> {
        let provider = self.provider(chain)?;
        let mut hashes = Vec::with_capacity(payloads.len());
        for payload in payloads {
            let hash = provider.transaction_broadcast(payload, BroadcastOptions::default()).await.map_err(|error| format!("broadcast failed: {error}"))?;
            hashes.push(hash);
        }
        Ok(hashes)
    }

    pub fn build_local_transaction(&self, prepared: &PreparedTransfer, hash: String) -> Transaction {
        let mut tx = Transaction::new(
            hash,
            prepared.asset.id.clone(),
            prepared.from_address.clone(),
            prepared.to_address.clone(),
            prepared.asset.id.token_id.clone(),
            TransactionType::Transfer,
            TransactionState::Pending,
            big_int_to_uint(&prepared.load_data.fee.fee),
            prepared.load_data.fee.fee_asset.clone(),
            prepared.value.clone(),
            prepared.memo.clone(),
            None,
            DateTime::now(),
        );
        tx.direction = if prepared.from_address.eq_ignore_ascii_case(&prepared.to_address) {
            TransactionDirection::SelfTransfer
        } else {
            TransactionDirection::Outgoing
        };
        tx
    }

    pub fn explorer_tx_url(&self, chain: Chain, hash: &str) -> Option<String> {
        get_block_explorers(chain).into_iter().next().map(|explorer| explorer.get_tx_url(hash))
    }

    pub fn explorer_address_url(&self, chain: Chain, address: &str) -> Option<String> {
        get_block_explorers(chain).into_iter().next().map(|explorer| explorer.get_address_url(address))
    }
}

fn big_int_to_uint(value: &BigInt) -> BigUint {
    value.to_biguint().unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::{AssetType, GasPriceType, TransactionFee, TransactionLoadMetadata};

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
}

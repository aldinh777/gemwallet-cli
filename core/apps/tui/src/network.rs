use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use block_explorers::get_block_explorers;
use chain_traits::{ChainTraits, TransactionsRequest, TransactionsResult};
use futures::future::join_all;
use gem_jsonrpc::rpc::RpcProvider as GenericRpcProvider;
use gem_reqwest::NativeProvider;
use gemstone::address::parse_address;
use gemstone::alien::{AlienError, AlienProvider, AlienResponse, AlienTarget};
use gemstone::gateway::{ChainClientFactory, GemGateway};
use gemstone::services::node::{GemNodeService, rules as node_rules};
use num_bigint::BigUint;
use primitives::node::Node;
use primitives::node_config::get_nodes_for_chain;
use primitives::{
    Asset, AssetBalance, BroadcastOptions, Chain, DateTime, FeePriority, FeeRate, SignerInput, Transaction, TransactionDirection, TransactionInputType, TransactionLoadData, TransactionLoadInput, TransactionPreloadInput, TransactionState,
    TransactionType, Wallet,
};

use crate::storage::LocalStore;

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
        self.chain_factory.create_with_url(chain, url).map_err(|error| error.to_string())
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

    pub async fn fetch_balances(&self, wallet: &Wallet, assets: &[Asset]) -> (Vec<AssetBalance>, Vec<String>) {
        let mut by_chain: HashMap<Chain, (String, Vec<String>)> = HashMap::new();
        for asset in assets {
            let chain = asset.chain();
            let Some(account) = wallet.account(chain) else {
                continue;
            };
            let entry = by_chain.entry(chain).or_insert_with(|| (account.address.clone(), Vec::new()));
            if let Some(token_id) = asset.id.token_id.as_ref() {
                entry.1.push(token_id.clone());
            }
        }

        let tasks = by_chain.into_iter().map(|(chain, (address, token_ids))| async move {
            let provider = match self.provider(chain) {
                Ok(provider) => provider,
                Err(error) => return Err(format!("{chain}: {error}")),
            };
            let mut chain_balances = Vec::new();
            let coin = provider.get_balance_coin(address.clone()).await.map_err(|error| format!("{chain}: {error}"))?;
            chain_balances.push(coin);
            if !token_ids.is_empty()
                && let Ok(tokens) = provider.get_balance_tokens(address, token_ids).await
            {
                chain_balances.extend(tokens);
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
        (balances, errors)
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

    pub async fn prepare_transfer(&self, wallet: &Wallet, asset: Asset, recipient: &str, value: BigUint, memo: Option<String>, is_max_value: bool, priority: FeePriority) -> Result<PreparedTransfer, String> {
        let chain = asset.chain();
        let account = wallet.account(chain).ok_or_else(|| format!("wallet has no account for {chain}"))?;
        let to_address = parse_address(recipient, chain).ok_or_else(|| format!("invalid {chain} recipient address"))?;
        let provider = self.provider(chain)?;

        let input_type = TransactionInputType::Transfer { asset: asset.clone() };
        let fee_rates = provider.get_transaction_fee_rates(input_type.clone()).await.map_err(|error| format!("failed to fetch fee rates: {error}"))?;
        let selected_rate = FeeRate::find(&fee_rates, priority).or_else(|| fee_rates.first()).ok_or_else(|| "no fee rates returned by RPC".to_string())?;

        let preload_input = TransactionPreloadInput {
            input_type: input_type.clone(),
            sender_address: account.address.clone(),
            destination_address: to_address.clone(),
            references: Vec::new(),
        };
        let metadata = provider.get_transaction_preload(preload_input).await.map_err(|error| format!("failed to preload transaction: {error}"))?;

        let mut load_input = TransactionLoadInput {
            input_type,
            sender_address: account.address.clone(),
            destination_address: to_address.clone(),
            value: value.clone(),
            gas_price: selected_rate.gas_price_type.clone(),
            memo: memo.clone().filter(|text| !text.trim().is_empty()),
            is_max_value,
            metadata,
        };

        let load_data = provider.get_transaction_load(load_input.clone()).await.map_err(|error| format!("failed to load transaction fee/data: {error}"))?;
        load_input.metadata = load_data.metadata.clone();
        load_input.gas_price = load_data.fee.gas_price_type.clone();

        Ok(PreparedTransfer {
            chain,
            asset,
            from_address: account.address.clone(),
            to_address,
            value,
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

fn big_int_to_uint(value: &num_bigint::BigInt) -> BigUint {
    value.to_biguint().unwrap_or_default()
}

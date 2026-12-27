use super::{WalletNetwork, http_client};
use chain_traits::{ChainTraits, TransactionsRequest, TransactionsResult};
use futures::{StreamExt, stream};
use gem_client::{Client, ClientExt};
use gem_evm::{ethereum_address_checksum, jsonrpc::EthereumRpc};
use gem_hypercore::rpc::client::HyperCoreClient;
use gem_jsonrpc::JsonRpcClient;
use gem_jsonrpc::grpc::AlienGrpcTransport;
use gem_sui::rpc::{SuiClient, SuiIndexer, SuiProvider};
use primitives::node_config::NodeRegion;
use primitives::{AssetId, Chain, ChainType, Transaction, TransactionIdRequest, TransactionType, transaction_metadata_types::TransactionAssetTransfer};
use serde::Deserialize;
use std::sync::Arc;

mod aptos;
mod cosmos;
mod dash;
mod erc20;
mod indexed;
mod tron;

const LIMIT: usize = 20;
const CELO_HISTORY_RPC: &str = "https://rpc.ankr.com/celo";

pub(crate) fn same_history_asset(left: &AssetId, right: &AssetId) -> bool {
    left == right || (left.chain == right.chain && left.chain.chain_type() == ChainType::Ethereum && left.token_id.as_deref().zip(right.token_id.as_deref()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b)))
}

#[derive(Debug, Default)]
pub struct HistoryFetch {
    pub rows: Vec<Transaction>,
    pub unavailable_fees: Vec<String>,
    pub skipped: usize,
    pub archive_denied: usize,
}

#[derive(Debug, PartialEq)]
enum LookupError {
    DifferentAsset,
    ArchiveDenied,
    Other(String),
}

impl LookupError {
    fn rpc(error: &(dyn std::error::Error + 'static)) -> Self {
        if let Some(rpc) = error.downcast_ref::<gem_jsonrpc::types::JsonRpcError>()
            && rpc.code == -32602
            && rpc.message.starts_with("Archive requests require a personal token")
        {
            return Self::ArchiveDenied;
        }
        Self::Other(format!("RPC transaction lookup failed · {}", crate::debug_log::provider_error_reason(error)))
    }

    fn message(self) -> String {
        match self {
            Self::DifferentAsset => "Transaction does not involve the selected asset".into(),
            Self::ArchiveDenied => "RPC denied archive access. Select an archive node.".into(),
            Self::Other(message) => message,
        }
    }
}

pub(crate) enum HistoryRequest {
    Address,
    Hash(String),
}

#[derive(Deserialize)]
struct BinplorerTransaction {
    hash: String,
}

async fn binplorer_history(address: &str) -> Result<Vec<TransactionIdRequest>, String> {
    let path = format!("/getAddressTransactions/{address}?apiKey=freekey&limit={LIMIT}&showZeroValues=true");
    let rows = http_client("https://api.binplorer.com".into())
        .get::<Vec<BinplorerTransaction>>(&path)
        .await
        .map_err(|error| crate::debug_log::client_error_reason(&error))?;
    Ok(rows.into_iter().take(LIMIT).map(|tx| TransactionIdRequest::new(Chain::SmartChain, tx.hash, None)).collect())
}

async fn bsc_history(node: String, address: &str) -> Result<Vec<TransactionIdRequest>, String> {
    match binplorer_history(address).await {
        Ok(rows) => Ok(rows),
        Err(reason) => match super::evm_history::native_history(Chain::SmartChain, node, address).await {
            Ok(rows) if rows.is_empty() => Err(format!("Binplorer unavailable · {reason}. No matches in the last 4096 blocks.")),
            Ok(rows) => Ok(rows),
            Err(rpc) => Err(format!("Binplorer unavailable · {reason}. {rpc}")),
        },
    }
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
    fn requests(self, chain: Chain) -> Result<Vec<TransactionIdRequest>, String> {
        if self.items.iter().any(|item| item.chain_id != chain.network_id()) {
            return Err("Routescan returned transactions for a different network".into());
        }
        Ok(self.items.into_iter().take(LIMIT).map(|item| TransactionIdRequest::new(chain, item.id, None)).collect())
    }
}

pub(crate) fn matches_history_hash(chain: Chain, stored: &str, requested: &str) -> bool {
    match chain.chain_type() {
        ChainType::Solana | ChainType::Sui | ChainType::Ton | ChainType::Near => stored == requested,
        ChainType::HyperCore => stored.eq_ignore_ascii_case(requested) || stored.split_once(':').is_some_and(|(digest, _)| digest.eq_ignore_ascii_case(requested)),
        ChainType::Cosmos if matches!(chain, Chain::Axelar | Chain::Injective) => stored.eq_ignore_ascii_case(requested.strip_prefix("0x").unwrap_or(requested)),
        _ => stored.eq_ignore_ascii_case(requested),
    }
}

fn valid_hash(chain: Chain, hash: &str) -> bool {
    let hex = |value: &str| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit());
    match chain {
        Chain::Aptos | Chain::Bittensor | Chain::Kusama | Chain::Polkadot => return hash.strip_prefix("0x").is_some_and(hex),
        Chain::Algorand => return hash.len() == 52 && hash.bytes().all(|b| b.is_ascii_uppercase() || matches!(b, b'2'..=b'7')),
        Chain::Axelar | Chain::Cosmos | Chain::Celestia | Chain::Thorchain | Chain::Injective | Chain::Cardano | Chain::Tron => return hex(hash),
        _ => {}
    }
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

fn checked_transaction(asset: &AssetId, address: &str, expected: Option<&str>, mut transaction: Transaction) -> Result<Transaction, LookupError> {
    let chain = asset.chain;
    // Core returns BCH inputs and outputs without the CashAddr prefix.
    let address = if chain == Chain::BitcoinCash {
        address.strip_prefix(primitives::BITCOINCASH_PREFIX).unwrap_or(address)
    } else {
        address
    };
    let evm = matches!(chain.chain_type(), ChainType::Ethereum | ChainType::HyperCore);
    let matches = |a: &str, b: &str| a == b || (evm && a.eq_ignore_ascii_case(b));
    if transaction.id.chain != chain || transaction.asset_id.chain != chain || !valid_hash(chain, transaction.hash()) || expected.is_some_and(|hash| !matches(hash, transaction.hash())) {
        return Err(LookupError::Other("Provider returned a mismatched transaction".into()));
    }
    let mut swap_direction = None;
    if let Some(metadata) = transaction.asset_transfers_metadata() {
        let transfers = TransactionAssetTransfer::combine(
            metadata
                .asset_transfers
                .into_iter()
                .filter(|transfer| same_history_asset(&transfer.asset_id, asset) && (matches(&transfer.from, address) || matches(&transfer.to, address))),
        );
        let mut transfers = transfers.into_iter();
        if let Some(transfer) = transfers.next() {
            if transfers.next().is_some() {
                return Err(LookupError::Other("Multiple transfers with different parties in this transaction".into()));
            }
            transaction.asset_id = transfer.asset_id;
            transaction.from = transfer.from;
            transaction.to = transfer.to;
            transaction.value = transfer.value;
            transaction.transaction_type = TransactionType::Transfer;
        } else if !same_history_asset(&transaction.asset_id, asset) || transaction.value == 0u32.into() {
            return Err(LookupError::DifferentAsset);
        }
        transaction.metadata = None;
    } else if transaction.transaction_type == TransactionType::Swap
        && let Some(swap) = transaction.swap_metadata()
    {
        if same_history_asset(&swap.from_asset, asset) && matches(&transaction.from, address) {
            swap_direction = Some(primitives::TransactionDirection::Outgoing);
            transaction.asset_id = swap.from_asset;
            transaction.value = swap.from_value;
        } else if same_history_asset(&swap.to_asset, asset) && matches(&transaction.to, address) {
            swap_direction = Some(primitives::TransactionDirection::Incoming);
            transaction.asset_id = swap.to_asset;
            transaction.value = swap.to_value;
        } else {
            return Err(LookupError::DifferentAsset);
        }
    }
    let parties = transaction.addresses().into_iter().filter(|party| matches(party, address)).collect::<Vec<_>>();
    if parties.is_empty() {
        return Err(LookupError::Other("Transaction does not involve this address".into()));
    }
    if evm {
        transaction.id.hash.make_ascii_lowercase();
    }
    let mut row = transaction.finalize(parties);
    // A swap can pay its output to the same wallet that supplied the input.
    if let Some(direction) = swap_direction {
        row.direction = direction;
    }
    if row.asset_id.chain != chain || [&row.from, &row.to, &row.asset_id.to_string()].iter().any(|field| field.chars().any(char::is_control)) {
        return Err(LookupError::Other("Invalid transaction details".into()));
    }
    if !same_history_asset(&row.asset_id, asset) {
        return Err(LookupError::DifferentAsset);
    }
    Ok(row)
}

async fn resolve(network: &WalletNetwork, provider: &dyn ChainTraits, asset: &AssetId, address: &str, request: TransactionIdRequest) -> Result<Transaction, LookupError> {
    let chain = asset.chain;
    if request.chain != chain || !valid_hash(chain, &request.hash) {
        return Err(LookupError::Other("Invalid transaction hash for this network".into()));
    }
    let hash = request.hash.clone();
    let transaction = provider
        .get_transaction_by_hash(request)
        .await
        .map_err(|error| LookupError::rpc(error.as_ref()))?
        .ok_or_else(|| LookupError::Other("Transaction unavailable, unconfirmed or unsupported".into()))?;
    if chain == Chain::Monad
        && transaction.id.chain == chain
        && transaction.asset_id.chain == chain
        && transaction.state == primitives::TransactionState::Confirmed
        && transaction.hash().eq_ignore_ascii_case(&hash)
        && !transaction.addresses().iter().any(|party| party.eq_ignore_ascii_case(address))
    {
        let payout = super::monad_history::received_mon(network.active_url(chain), address, &transaction).await.map_err(LookupError::Other)?;
        return checked_transaction(asset, address, Some(&hash), payout);
    }
    checked_transaction(asset, address, Some(&hash), transaction)
}

#[derive(Deserialize)]
struct OpBnbResponse {
    code: u32,
    data: OpBnbPage,
}

#[derive(Deserialize)]
struct OpBnbPage {
    list: Vec<OpBnbTransfer>,
}

#[derive(Deserialize)]
struct OpBnbTransfer {
    hash: String,
}

impl OpBnbResponse {
    fn hashes(self) -> Result<Vec<String>, String> {
        if self.code != 0 {
            return Err("opBNBScan history lookup failed".into());
        }
        let mut hashes = Vec::new();
        for transfer in self.data.list.into_iter().take(LIMIT) {
            let hash = transfer.hash.to_ascii_lowercase();
            if !valid_hash(Chain::OpBNB, &hash) {
                return Err("Invalid opBNBScan transaction hash".into());
            }
            if !hashes.contains(&hash) {
                hashes.push(hash);
            }
        }
        Ok(hashes)
    }
}

async fn explorer_hashes(chain: Chain, address: &str) -> Result<Vec<String>, String> {
    let address = gem_evm::ethereum_address_checksum(address).map_err(|_| "Invalid history address")?;
    let (host, name) = match chain {
        Chain::SeiEvm => ("seiscan.io", "SeiScan"),
        Chain::Stable => ("stablescan.xyz", "StableScan"),
        Chain::OpBNB => {
            let path = format!("/api/tx/getAssetTransferByAddress?address={}&type=external&pageSize={LIMIT}&page=1&order=desc", address.to_ascii_lowercase());
            return http_client("https://op-bnb-mainnet-explorer-api.nodereal.io".into())
                .get::<OpBnbResponse>(&path)
                .await
                .map_err(|error| format!("opBNBScan history lookup failed · {}", crate::debug_log::client_error_reason(&error)))?
                .hashes();
        }
        _ => return Err("Unsupported history explorer".into()),
    };
    let page = super::transport::get_text(format!("https://{host}/txs?a={address}")).await.map_err(|_| format!("{name} unavailable"))?;
    let hashes = parse_explorer_hashes(chain, name, &page)?;
    if chain != Chain::Stable || !hashes.is_empty() {
        return Ok(hashes);
    }
    // Stable system transactions can move native USDT0 without listing the wallet as a direct party.
    let transfers = super::transport::get_text(format!("https://{host}/address-tokenpage?m=normal&a={address}"))
        .await
        .map_err(|_| "StableScan transfers unavailable")?;
    stable_transfer_hashes(&transfers)
}

fn stable_transfer_hashes(page: &str) -> Result<Vec<String>, String> {
    let contract = format!("/token/{}?", primitives::asset_constants::USDT0_OFT_TOKEN_ID.to_ascii_lowercase());
    let mut hashes = Vec::new();
    for row in page.split("</tr>") {
        if row.to_ascii_lowercase().contains(&contract) {
            for hash in parse_explorer_hashes(Chain::Stable, "StableScan", row)? {
                if !hashes.contains(&hash) {
                    hashes.push(hash);
                }
                if hashes.len() == LIMIT {
                    return Ok(hashes);
                }
            }
        }
    }
    if hashes.is_empty() && !page.contains("/tx/") && !page.contains("There are no matching entries") {
        return Err("StableScan transfer list unavailable".into());
    }
    Ok(hashes)
}

fn parse_explorer_hashes(chain: Chain, name: &str, page: &str) -> Result<Vec<String>, String> {
    let mut hashes = Vec::new();
    for link in page.split("/tx/").skip(1) {
        let hash = link.split(['"', '\'', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
        if valid_hash(chain, &hash) && !hashes.contains(&hash) {
            hashes.push(hash);
            if hashes.len() == LIMIT {
                break;
            }
        }
    }
    if hashes.is_empty() && !page.contains("There are no matching entries") {
        return Err(format!("{name} transaction list unavailable"));
    }
    Ok(hashes)
}

pub fn uses_routescan(chain: Chain) -> bool {
    matches!(chain, Chain::Ethereum | Chain::AvalancheC | Chain::Mantle)
}

fn archive_history_url(chain: Chain, node: &str) -> Option<&'static str> {
    match (chain, node.trim_end_matches('/')) {
        (Chain::Celo, url) if NodeRegion::all().into_iter().any(|region| region.url(chain) == url) => Some("https://forno.celo.org"),
        (Chain::Aptos, "https://fullnode.mainnet.aptoslabs.com") => Some("https://archive.mainnet.aptoslabs.com"),
        (Chain::Cosmos, cosmos::HUB_NODE) => Some("https://api.cosmoshub-4-archive.citizenweb3.com"),
        (Chain::Celestia, "https://celestia-rest.publicnode.com") => Some("https://public-celestia-lcd.numia.xyz"),
        (Chain::Gnosis, "https://gnosis.drpc.org") => Some("https://rpc.gnosischain.com"),
        (Chain::ZkSync, "https://zksync.drpc.org") => Some("https://mainnet.era.zksync.io"),
        (Chain::Ink, "https://rpc-qnd.inkonchain.com") => Some("https://rpc-gel.inkonchain.com"),
        _ => None,
    }
}

fn zelcore_history_url(chain: Chain, node: &str) -> Option<&'static str> {
    let url = match chain {
        Chain::Bitcoin => "https://blockbook.btc.zelcore.io",
        Chain::BitcoinCash => "https://blockbook.bch.zelcore.io",
        Chain::Litecoin => "https://blockbook.ltc.zelcore.io",
        Chain::Dash => "https://blockbook.dash.zelcore.io",
        Chain::Doge => "https://blockbook.doge.zelcore.io",
        Chain::Zcash => "https://blockbook.zec.zelcore.io",
        _ => return None,
    };
    NodeRegion::all().into_iter().any(|region| region.url(chain) == node.trim_end_matches('/')).then_some(url)
}

impl WalletNetwork {
    pub fn history_indexer(&self, chain: Chain) -> Option<&'static str> {
        match chain {
            Chain::Cardano if NodeRegion::all().into_iter().any(|region| region.url(chain) == self.active_url(chain).trim_end_matches('/')) => Some("Koios"),
            Chain::Kusama | Chain::Polkadot => Some("Statescan"),
            Chain::Axelar => Some("Axelarscan"),
            Chain::Bittensor => Some("api.tao.com"),
            Chain::Injective => Some("Injective Explorer"),
            Chain::Algorand => Some("AlgoNode Indexer"),
            _ => None,
        }
    }

    pub fn token_history_uses_publicnode(&self, chain: Chain) -> bool {
        chain == Chain::Hyperliquid && erc20::uses_publicnode(chain, &self.active_url(chain))
    }

    pub fn history_archive_rpc(&self, chain: Chain) -> Option<&'static str> {
        archive_history_url(chain, &self.active_url(chain))
    }

    pub fn history_uses_zelcore(&self, chain: Chain) -> bool {
        zelcore_history_url(chain, &self.active_url(chain)).is_some()
    }

    async fn hypercore_history(&self, asset: &AssetId, address: &str, request: HistoryRequest) -> Result<HistoryFetch, String> {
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
                && !matches_history_hash(chain, row.hash(), hash)
            {
                continue;
            }
            match checked_transaction(asset, address, None, row) {
                Ok(row) => matched.push(row),
                Err(LookupError::DifferentAsset) => continue,
                Err(_) => skipped += 1,
            }
            if matched.len() == LIMIT {
                break;
            }
        }
        if matches!(request, HistoryRequest::Hash(_)) && matched.is_empty() {
            return Err("Hash not found in recent HyperCore activity for this address and asset".into());
        }
        Ok(HistoryFetch {
            rows: matched,
            skipped,
            ..Default::default()
        })
    }

    pub(crate) async fn transaction_history(&self, asset: &AssetId, address: &str, request: HistoryRequest) -> Result<HistoryFetch, String> {
        let mut history = self.history_rows(asset, address, request).await?;
        if asset.chain == Chain::Celo && !history.rows.is_empty() {
            let node = match self.history_archive_rpc(asset.chain) {
                Some(url) if asset.is_token() => url.to_owned(),
                Some(_) => CELO_HISTORY_RPC.to_owned(),
                None => self.active_url(asset.chain),
            };
            history.resolve_celo_fees(&JsonRpcClient::new(http_client(node))).await;
        }
        Ok(history)
    }

    async fn history_rows(&self, asset: &AssetId, address: &str, request: HistoryRequest) -> Result<HistoryFetch, String> {
        let chain = asset.chain;
        if address.is_empty() || !address.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':')) {
            return Err("Invalid address for history lookup".into());
        }
        if chain == Chain::Tron {
            return tron::history(self, asset, address, request).await;
        }
        if let Some(name) = self.history_indexer(chain) {
            return indexed::history(self, asset, address, request).await.map_err(|reason| format!("{name} · {reason}"));
        }
        if chain == Chain::HyperCore {
            return self.hypercore_history(asset, address, request).await;
        }
        let node = self.active_url(chain);
        if chain == Chain::Dash
            && let Some(url) = zelcore_history_url(chain, &node)
        {
            return dash::history(http_client(url.into()), asset, address, request).await;
        }
        let archive = archive_history_url(chain, &node);
        let node = archive.map(String::from).unwrap_or(node);
        if chain.chain_type() == ChainType::Ethereum
            && let Some(contract) = asset.token_id.as_deref()
        {
            return erc20::history(node, asset, contract, address, request).await;
        }
        let provider: Arc<dyn ChainTraits> = if chain == Chain::Sui {
            let transport = AlienGrpcTransport::new(Arc::new(super::transport::Transport::new()));
            let client = SuiClient::new_with_transport(node.clone(), Arc::new(transport));
            let indexer = SuiIndexer::new(http_client("https://graphql.mainnet.sui.io/graphql".into()));
            Arc::new(SuiProvider::new(client, Box::new(indexer)))
        } else if chain == Chain::Celo && archive.is_some() {
            self.chain_factory.create_with_url(chain, CELO_HISTORY_RPC.into()).map_err(|_| "History provider setup failed")?
        } else if let Some(url) = archive.or_else(|| zelcore_history_url(chain, &node)) {
            self.chain_factory.create_with_url(chain, url.into()).map_err(|_| "History provider setup failed")?
        } else {
            self.provider(chain).map_err(|_| "RPC setup failed")?
        };
        if let HistoryRequest::Hash(hash) = request {
            let hash = if matches!(chain, Chain::Cosmos | Chain::Celestia | Chain::Thorchain) { hash.to_ascii_uppercase() } else { hash };
            let transaction = if chain == Chain::Cosmos && archive.is_some() {
                if !valid_hash(chain, &hash) {
                    return Err("Invalid Cosmos transaction hash".into());
                }
                let row = cosmos::hub_by_hash(http_client(node), asset, address, &hash).await?;
                checked_transaction(asset, address, Some(&hash), row).map_err(LookupError::message)?
            } else {
                resolve(self, provider.as_ref(), asset, address, TransactionIdRequest::new(chain, hash, None)).await.map_err(LookupError::message)?
            };
            return Ok(HistoryFetch {
                rows: vec![transaction],
                ..Default::default()
            });
        }
        let result = if chain == Chain::Aptos && archive.is_some() {
            TransactionsResult::Transactions(aptos::history(http_client(node), address).await?)
        } else if matches!(chain, Chain::SeiEvm | Chain::OpBNB | Chain::Stable) {
            let hashes = explorer_hashes(chain, address).await?;
            TransactionsResult::TransactionRequests(hashes.into_iter().map(|hash| TransactionIdRequest::new(chain, hash, None)).collect())
        } else if chain == Chain::Thorchain || (archive.is_some() && matches!(chain, Chain::Cosmos | Chain::Celestia)) {
            TransactionsResult::Transactions(cosmos::history(http_client(node), asset, address).await?)
        } else if uses_routescan(chain) {
            let page = http_client("https://api.routescan.io".into())
                .get::<RoutescanPage>(&format!("/v2/network/mainnet/evm/{}/address/{address}/transactions?limit={LIMIT}", chain.network_id()))
                .await
                .map_err(|error| format!("Routescan history lookup failed · {}", crate::debug_log::client_error_reason(&error)))?;
            TransactionsResult::TransactionRequests(page.requests(chain)?)
        } else if chain == Chain::SmartChain {
            TransactionsResult::TransactionRequests(bsc_history(node, address).await?)
        } else if super::uses_native_history(chain) {
            TransactionsResult::TransactionRequests(super::evm_history::native_history(chain, node, address).await?)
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
                .get_transactions_by_address(TransactionsRequest {
                    asset_id: Some(asset.clone()),
                    ..TransactionsRequest::new(address.to_owned(), LIMIT)
                })
                .await
                .map_err(|error| format!("Address history lookup failed · {}", crate::debug_log::provider_error_reason(error.as_ref())))?
        };
        let results: Vec<_> = match result {
            TransactionsResult::Transactions(rows) => rows.into_iter().take(LIMIT).map(|row| checked_transaction(asset, address, None, row)).collect(),
            TransactionsResult::TransactionRequests(requests) => {
                stream::iter(requests.into_iter().take(LIMIT))
                    .map(|request| resolve(self, provider.as_ref(), asset, address, request))
                    .buffer_unordered(if matches!(chain, Chain::SmartChain | Chain::Mantle | Chain::SeiEvm | Chain::OpBNB | Chain::Stable) { 2 } else { 4 })
                    .collect()
                    .await
            }
        };
        HistoryFetch::from_results(chain, results)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CeloTransaction {
    hash: String,
    fee_currency: Option<String>,
}

impl HistoryFetch {
    async fn resolve_celo_fees(&mut self, rpc: &JsonRpcClient<impl Client + Clone>) {
        let hashes = self.rows.iter().map(|row| row.id.hash.clone()).collect::<std::collections::BTreeSet<_>>();
        let mut lookups = stream::iter(hashes)
            .map(|hash| async move {
                let tx = rpc.request::<CeloTransaction, _>(EthereumRpc::GetTransactionByHash { hash: hash.clone() }).await;
                let currency = match tx {
                    Ok(tx) if tx.hash.eq_ignore_ascii_case(&hash) => match tx.fee_currency {
                        Some(token) => ethereum_address_checksum(&token).ok().map(|id| AssetId::token(Chain::Celo, id)),
                        None => Some(Chain::Celo.as_asset_id()),
                    },
                    _ => None,
                };
                (hash, currency)
            })
            .buffer_unordered(3);
        while let Some((hash, currency)) = lookups.next().await {
            if let Some(currency) = currency {
                for row in self.rows.iter_mut().filter(|row| row.id.hash == hash) {
                    row.fee_asset_id.clone_from(&currency);
                }
            } else {
                self.unavailable_fees.push(hash);
            }
        }
    }

    fn from_results(chain: Chain, results: Vec<Result<Transaction, LookupError>>) -> Result<Self, String> {
        let mut fetch = Self::default();
        let mut first_error = None;
        for result in results {
            match result {
                Ok(row) => fetch.rows.push(row),
                Err(LookupError::DifferentAsset) => continue,
                Err(LookupError::ArchiveDenied) => fetch.archive_denied += 1,
                Err(error) => {
                    fetch.skipped += 1;
                    first_error.get_or_insert(error);
                }
            }
        }
        if fetch.rows.is_empty() && chain.chain_type() == ChainType::Ethereum {
            if fetch.archive_denied > 0 {
                return Err(LookupError::ArchiveDenied.message());
            }
            if let Some(error) = first_error {
                return Err(error.message());
            }
        }
        Ok(fetch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "checks public history providers, run alone"]
    async fn history_http_status_live() {
        let mut logs = crate::debug_log::request_logs();
        for (chain, address) in [(Chain::SmartChain, "0x6f4caf45800bd163c4711bc13ff3108571fceea7"), (Chain::Monad, "0xeef71771795da727cd7988cb9d4570025432b0ba")] {
            let started = std::time::Instant::now();
            check_live_history(chain, address).await;
            let mut count = 0;
            while let Ok(log) = logs.try_recv() {
                let details = log.request.as_ref().unwrap();
                assert_eq!(details.status, Some(200), "{} {:?}", log.message, details.note);
                assert!(log.level == crate::debug_log::LogLevel::Info, "{} {:?}", log.message, details.note);
                count += 1;
            }
            assert!(count > 0);
            eprintln!("{chain} {count} HTTP 200 in {:?}", started.elapsed());
        }
    }

    #[test]
    fn archive_denial_keeps_verified_rows_and_excludes_provider_text() {
        let error = gem_jsonrpc::types::JsonRpcError::from(gem_client::ClientError::Http {
            status: 403,
            body: br#"{"id":1,"error":{"code":-32602,"message":"Archive requests require a personal token. Get one at: example"}}"#.to_vec(),
        });
        let denied = LookupError::rpc(&error);
        assert_eq!(denied, LookupError::ArchiveDenied);
        let fetch = HistoryFetch::from_results(Chain::SmartChain, vec![Ok(Transaction::mock()), Err(denied)]).unwrap();
        assert_eq!((fetch.rows.len(), fetch.skipped, fetch.archive_denied), (1, 0, 1));
        let error = HistoryFetch::from_results(Chain::SmartChain, vec![Err(LookupError::Other("Unavailable".into())), Err(LookupError::ArchiveDenied)]).unwrap_err();
        assert_eq!(error, "RPC denied archive access. Select an archive node.");
    }

    #[tokio::test]
    async fn celo_history_checks_fee_currency_and_hash() {
        let token = gem_evm::testkit::TOKEN_USDC_ADDRESS;
        let rpc = gem_jsonrpc::testkit::mock_jsonrpc_client(move |method, params| {
            assert_eq!(method, "eth_getTransactionByHash");
            Ok(match params[0].as_str().unwrap() {
                "token" => serde_json::json!({"hash":"token","feeCurrency":token}),
                "native" => serde_json::json!({"hash":"native"}),
                _ => serde_json::json!({"hash":"other"}),
            })
        });
        let rows = ["token", "native", "mismatch"]
            .into_iter()
            .map(|hash| {
                let mut tx = Transaction::mock();
                tx.id.hash = hash.into();
                tx
            })
            .collect();
        let mut history = HistoryFetch { rows, ..Default::default() };
        history.resolve_celo_fees(&rpc).await;
        assert_eq!(history.rows[0].fee_asset_id, AssetId::token(Chain::Celo, ethereum_address_checksum(token).unwrap()));
        assert_eq!(history.rows[1].fee_asset_id, Chain::Celo.as_asset_id());
        assert_eq!(history.unavailable_fees, ["mismatch"]);
    }

    #[test]
    fn history_hash_matches_network_encoding_and_trade_order() {
        assert!(matches_history_hash(Chain::Ethereum, "0xab", "0xAB"));
        assert!(matches_history_hash(Chain::Axelar, "AB", "0xab"));
        assert!(matches_history_hash(Chain::HyperCore, "0xab:1", "0xAB"));
        assert!(!matches_history_hash(Chain::HyperCore, "0xab:1", "0xab:2"));
        for chain in [Chain::Solana, Chain::Sui, Chain::Ton, Chain::Near] {
            assert!(!matches_history_hash(chain, "Abc", "abc"));
        }
    }

    #[test]
    fn explorers_use_unique_valid_hashes_and_reject_unexpected_pages() {
        let hash = format!("0x{}", "ab".repeat(32));
        let page = format!(r#"<a href="/tx/{hash}">Tx</a><a href='/tx/{hash}'>Tx</a><a href="/tx/0x123">Bad</a>"#);
        for (chain, name) in [(Chain::SeiEvm, "SeiScan"), (Chain::Stable, "StableScan")] {
            assert_eq!(parse_explorer_hashes(chain, name, &page).unwrap(), vec![hash.clone()]);
            assert!(parse_explorer_hashes(chain, name, "There are no matching entries").unwrap().is_empty());
            assert!(parse_explorer_hashes(chain, name, "Service unavailable").is_err());
        }
    }

    #[test]
    fn stable_system_transfers_use_only_the_native_mirror() {
        let hash = format!("0x{}", "ab".repeat(32));
        let other = format!("0x{}", "cd".repeat(32));
        let contract = primitives::asset_constants::USDT0_OFT_TOKEN_ID;
        let row = format!("<tr><td><a href='/tx/{hash}'></a><a href='/token/{contract}?a=wallet'></a></td></tr>");
        let page = format!("<tr><td><a href='/tx/{other}'></a><a href='/token/other?a=wallet'></a></td></tr>{row}{row}");
        assert_eq!(stable_transfer_hashes(&page).unwrap(), vec![hash]);
        assert!(stable_transfer_hashes("There are no matching entries").unwrap().is_empty());
        assert!(stable_transfer_hashes("Service unavailable").is_err());
    }

    #[test]
    fn opbnb_history_validates_response_and_deduplicates_hashes() {
        let response = |code, hash: &str| {
            serde_json::from_value::<OpBnbResponse>(serde_json::json!({
                "code":code,"data":{"list":[{"hash":hash},{"hash":hash}]}
            }))
            .unwrap()
            .hashes()
        };
        let hash = format!("0x{}", "ab".repeat(32));
        assert!(response(1, &hash).is_err());
        assert!(response(0, "0x123").is_err());
        assert_eq!(response(0, &hash).unwrap(), vec![hash]);
    }

    #[test]
    fn history_replaces_only_the_affected_default_rpcs() {
        for (chain, target) in [
            (Chain::Aptos, "https://archive.mainnet.aptoslabs.com"),
            (Chain::Cosmos, "https://api.cosmoshub-4-archive.citizenweb3.com"),
            (Chain::Celestia, "https://public-celestia-lcd.numia.xyz"),
            (Chain::Gnosis, "https://rpc.gnosischain.com"),
            (Chain::ZkSync, "https://mainnet.era.zksync.io"),
            (Chain::Ink, "https://rpc-gel.inkonchain.com"),
        ] {
            let nodes = primitives::node_config::get_nodes_for_chain(chain);
            assert_eq!(archive_history_url(chain, &nodes[0].url), Some(target));
            assert_eq!(archive_history_url(chain, "https://custom.example"), None);
            assert_eq!(archive_history_url(Chain::Ethereum, &nodes[0].url), None);
        }
    }

    #[test]
    fn zelcore_history_preserves_custom_nodes_and_networks() {
        for region in NodeRegion::all() {
            assert_eq!(archive_history_url(Chain::Celo, &region.url(Chain::Celo)), Some("https://forno.celo.org"));
            assert_eq!(zelcore_history_url(Chain::Dash, &region.url(Chain::Dash)), Some("https://blockbook.dash.zelcore.io"));
            assert_eq!(zelcore_history_url(Chain::Bitcoin, &region.url(Chain::Bitcoin)), Some("https://blockbook.btc.zelcore.io"));
            assert_eq!(zelcore_history_url(Chain::Doge, &region.url(Chain::Doge)), Some("https://blockbook.doge.zelcore.io"));
            assert_eq!(zelcore_history_url(Chain::Zcash, &region.url(Chain::Zcash)), Some("https://blockbook.zec.zelcore.io"));
            assert_eq!(zelcore_history_url(Chain::Zcash, &region.url(Chain::Bitcoin)), None);
            assert_eq!(zelcore_history_url(Chain::BitcoinCash, &region.url(Chain::BitcoinCash)), Some("https://blockbook.bch.zelcore.io"));
            assert_eq!(zelcore_history_url(Chain::Litecoin, &region.url(Chain::Litecoin)), Some("https://blockbook.ltc.zelcore.io"));
            assert_eq!(zelcore_history_url(Chain::Litecoin, &region.url(Chain::BitcoinCash)), None);
        }
        assert_eq!(archive_history_url(Chain::Celo, "https://custom.example"), None);
        assert_eq!(zelcore_history_url(Chain::Dash, "https://custom.example"), None);
        assert_eq!(zelcore_history_url(Chain::BitcoinCash, "https://custom.example/bch"), None);
        assert_eq!(zelcore_history_url(Chain::Litecoin, "https://custom.example/ltc"), None);
        assert_eq!(zelcore_history_url(Chain::Doge, "https://custom.example/doge"), None);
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

    #[tokio::test]
    #[ignore = "queries public Avalanche C-Chain history"]
    async fn evm_batch_avalanche_history_live() {
        check_live_history(Chain::AvalancheC, "0x5f451d56c4f177c32068f5692e932f8d12bc572b").await;
    }

    #[tokio::test]
    #[ignore = "queries public Polygon history"]
    async fn evm_batch_polygon_history_live() {
        check_live_history(Chain::Polygon, "0x0a5485a453695624a74a5ebe5e89b98014fd66af").await;
    }

    #[tokio::test]
    #[ignore = "queries Binplorer directly without RPC fallback"]
    async fn binplorer_history_live() {
        let rows = binplorer_history("0x34b1b946e55c5aa1fe4c4b3dc313ff17f8af8149").await.unwrap();
        assert!(!rows.is_empty() && rows.len() <= LIMIT);
        assert!(rows.iter().all(|row| row.chain == Chain::SmartChain && valid_hash(row.chain, &row.hash)));
    }

    #[tokio::test]
    #[ignore = "queries public BSC history"]
    async fn evm_batch_bsc_history_live() {
        check_live_history(Chain::SmartChain, "0x6f4caf45800bd163c4711bc13ff3108571fceea7").await;
    }

    #[tokio::test]
    #[ignore = "queries public Monad history"]
    async fn evm_batch_monad_history_live() {
        check_live_history(Chain::Monad, "0xeef71771795da727cd7988cb9d4570025432b0ba").await;
    }

    #[tokio::test]
    #[ignore = "queries a confirmed contract payout on Monad"]
    async fn evm_batch_monad_payout_history_live() {
        let address = "0x1b68626dca36c7fe922fd2d55e4f631d962de19c";
        let hash = "0xeeb27e511fbde41168f55cfa6e6a3269e4f09abba685f8ffd656f978cdf18e11";
        let rpc = gem_jsonrpc::JsonRpcClient::new(http_client("https://rpc.monad.xyz".into()));
        let hashes = crate::network::monad_history::payout_hashes(&rpc, 0x7f6cbc1, address).await.unwrap();
        assert!(hashes.iter().any(|h| h == hash));
        let dir = std::env::temp_dir().join(format!("gw_monad_payout_{}", std::process::id()));
        let store = Arc::new(crate::storage::LocalStore::open(Some(dir.clone())).unwrap());
        let network = WalletNetwork::new(store);
        let rows = network.transaction_history(&Chain::Monad.as_asset_id(), address, HistoryRequest::Hash(hash.into())).await.unwrap().rows;
        assert_eq!(rows[0].value, 0x1a5e27eef13e0000u128.into());
        assert_eq!(rows[0].to, address);
        assert_eq!(rows[0].asset_id, Chain::Monad.as_asset_id());
        drop(network);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn routescan_history_requires_selected_chain_id() {
        let page: RoutescanPage = serde_json::from_str(r#"{"items":[{"chainId":"1","id":"0xabc"}]}"#).unwrap();
        assert!(page.requests(Chain::AvalancheC).is_err());
        let avalanche: RoutescanPage = serde_json::from_str(r#"{"items":[{"chainId":"43114","id":"0xabc"}]}"#).unwrap();
        let requests = avalanche.requests(Chain::AvalancheC).unwrap();
        assert_eq!(requests[0].chain, Chain::AvalancheC);
        assert_eq!(requests[0].hash, "0xabc");
        let wrong: RoutescanPage = serde_json::from_str(r#"{"items":[{"chainId":"8453","id":"0xabc"}]}"#).unwrap();
        assert!(wrong.requests(Chain::Ethereum).is_err());
    }

    async fn check_live_history(chain: Chain, address: &str) {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gw_{chain}_history_{nanos}"));
        let store = std::sync::Arc::new(crate::storage::LocalStore::open(Some(dir.clone())).unwrap());
        let network = WalletNetwork::new(store);
        let rows = network.transaction_history(&chain.as_asset_id(), address, HistoryRequest::Address).await.unwrap().rows;
        assert!(!rows.is_empty(), "No history for the public {chain} fixture");
        assert!(rows.iter().all(|row| row.asset_id == chain.as_asset_id()));
        let tx = rows.iter().find(|row| row.state == primitives::TransactionState::Confirmed).unwrap();
        let matched = network.transaction_history(&chain.as_asset_id(), address, HistoryRequest::Hash(tx.hash().into())).await.unwrap();
        assert_eq!(matched.skipped, 0);
        assert_eq!(matched.rows[0].id, tx.id);
        drop(network);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bitcoin_cash_history_matches_both_cashaddr_forms() {
        let short = "qqm3kh5j8ptj2y4ryglk0j83t6jkcjk7x52kgzvh4q";
        let asset = Chain::BitcoinCash.as_asset_id();
        let output = |address: &str, value: u32| primitives::TransactionUtxoInput {
            address: address.into(),
            value: value.into(),
        };
        let mut tx = Transaction::mock_utxo(vec![output("sender", 100)], vec![output(short, 90)]);
        tx.id.chain = asset.chain;
        tx.asset_id = asset.clone();
        tx.id.hash = "ab".repeat(32);
        for address in [short, "bitcoincash:qqm3kh5j8ptj2y4ryglk0j83t6jkcjk7x52kgzvh4q"] {
            let row = checked_transaction(&asset, address, Some(tx.hash()), tx.clone()).unwrap();
            assert_eq!(row.direction, primitives::TransactionDirection::Incoming);
            assert_eq!(row.value, 90u32.into());
        }
        assert!(checked_transaction(&asset, "bitcoincash:other", None, tx).is_err());
    }

    #[test]
    fn transaction_history_matches_secondary_bitcoin_outputs() {
        let output = |address: &str, value: u32| primitives::TransactionUtxoInput {
            address: address.into(),
            value: value.into(),
        };
        let mut tx = Transaction::mock_utxo(vec![output("sender", 100)], vec![output("other", 30), output("mine", 60)]);
        tx.id.hash = "ab".repeat(32);
        let row = checked_transaction(&Chain::Bitcoin.as_asset_id(), "mine", None, tx).unwrap();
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
        assert!(checked_transaction(&Chain::HyperCore.as_asset_id(), "0xabc", None, row.clone()).is_ok());
        assert!(checked_transaction(&Chain::HyperCore.as_asset_id(), "other", None, row).is_err());
        assert!(!valid_hash(Chain::HyperCore, &format!("{digest}:not-an-order")));
        assert!(!valid_hash(Chain::Hyperliquid, &format!("{digest}:42")));
    }

    #[test]
    fn transaction_history_separates_native_and_token_transfers() {
        let native = Chain::Ethereum.as_asset_id();
        let token = AssetId::token(Chain::Ethereum, "0x514910771af9ca656af840dff83e8264ecf986ca");
        let other = primitives::Asset::mock_ethereum_usdc().id;
        let mut tx = Transaction::mock();
        tx.id.hash = format!("0x{}", "ab".repeat(32));
        assert_eq!(checked_transaction(&token, "0xto", Some(tx.hash()), tx.clone()), Err(LookupError::DifferentAsset));
        tx.asset_id = token.clone();
        assert_eq!(checked_transaction(&native, "0xto", None, tx.clone()), Err(LookupError::DifferentAsset));
        assert_eq!(checked_transaction(&other, "0xto", None, tx.clone()), Err(LookupError::DifferentAsset));
        let transfer = |asset_id, value: u32| TransactionAssetTransfer {
            asset_id,
            from: "sender".into(),
            to: "receiver".into(),
            value: value.into(),
        };
        let mut mixed = Transaction::mock_with_asset_transfers(vec![transfer(other.clone(), 5), transfer(token.clone(), 9)]);
        mixed.id.hash = tx.id.hash;
        assert_eq!(checked_transaction(&token, "receiver", None, mixed.clone()).unwrap().value, 9u32.into());
        assert_eq!(checked_transaction(&other, "receiver", None, mixed.clone()).unwrap().value, 5u32.into());
        assert!(checked_transaction(&native, "receiver", None, mixed).is_err());
        assert!(same_history_asset(&token, &AssetId::token(Chain::Ethereum, "0x514910771AF9Ca656af840dff83E8264EcF986CA")));
        assert!(!same_history_asset(&AssetId::token(Chain::Solana, "Abc"), &AssetId::token(Chain::Solana, "abc")));
    }

    #[test]
    fn history_uses_swap_side_for_same_wallet_swaps() {
        let mut tx = Transaction::mock_swap();
        tx.id.hash = format!("0x{}", "ab".repeat(32));
        tx.to.clone_from(&tx.from);
        let mut swap = tx.swap_metadata().unwrap();
        swap.to_asset = primitives::Asset::mock_ethereum_usdc().id;
        tx.metadata = Some(serde_json::to_value(&swap).unwrap());
        let outgoing = checked_transaction(&swap.from_asset, "from", None, tx.clone()).unwrap();
        let incoming = checked_transaction(&swap.to_asset, "from", None, tx).unwrap();
        assert_eq!(outgoing.direction, primitives::TransactionDirection::Outgoing);
        assert_eq!(incoming.direction, primitives::TransactionDirection::Incoming);
    }

    #[test]
    fn transaction_history_checks_network_hash_and_parties() {
        let chain = Chain::Ethereum;
        let mut tx = Transaction::mock();
        let hash = format!("0x{}", "ab".repeat(32));
        tx.id.hash.clone_from(&hash);
        tx.to = "0xABC".into();
        assert!(checked_transaction(&chain.as_asset_id(), "0xabc", Some(&hash), tx.clone()).is_ok());
        assert!(checked_transaction(&chain.as_asset_id(), "0xfrom", Some(&hash), tx.clone()).is_ok());
        assert!(checked_transaction(&chain.as_asset_id(), "other", Some(&hash), tx.clone()).is_err());
        assert!(checked_transaction(&chain.as_asset_id(), "0xabc", Some("wrong"), tx.clone()).is_err());
        assert!(checked_transaction(&Chain::Base.as_asset_id(), "0xabc", None, tx.clone()).is_err());
        tx.id.hash = "ab".repeat(32);
        tx.id.chain = Chain::Bitcoin;
        tx.asset_id.chain = Chain::Bitcoin;
        assert!(checked_transaction(&Chain::Bitcoin.as_asset_id(), "0xabc", None, tx).is_err());
        assert!(!valid_hash(chain, "../bad"));
        assert!(valid_hash(Chain::Sui, &gem_encoding::encode_base58([5u8; 32])));
        assert!(!valid_hash(Chain::Sui, &gem_encoding::encode_base58([5u8; 31])));
        assert!(!valid_hash(Chain::Solana, &"0".repeat(88)));
    }
}

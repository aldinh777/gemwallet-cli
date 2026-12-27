use super::{HistoryFetch, HistoryRequest, LIMIT, LookupError, checked_transaction, http_client, valid_hash};
use crate::network::evm_history::{self, quantity, rpc_error};
use futures::{StreamExt, stream};
use gem_client::{Client, ClientExt};
use gem_evm::{
    ethereum_address_checksum,
    jsonrpc::EthereumRpc,
    rpc::model::{BlockHeader, Log, TransactionReceipt},
};
use gem_jsonrpc::{JsonRpcClient, types::ToJsonRpcRequest};
use primitives::{AssetId, Chain, DateTime, Transaction, TransactionState, TransactionType, transaction_metadata_types::TransactionAssetTransfer};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

const HYPEREVM_ARCHIVE: &str = "https://hyperliquid-rpc.publicnode.com";

pub(super) fn uses_publicnode(chain: Chain, node: &str) -> bool {
    chain == Chain::Hyperliquid && matches!(node.trim_end_matches('/'), "https://rpc.hyperliquid.xyz/evm" | HYPEREVM_ARCHIVE)
}

#[derive(Deserialize)]
struct Page {
    status: String,
    message: String,
    result: Vec<Transfer>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Transfer {
    contract_address: String,
    from: String,
    to: String,
    hash: String,
}

async fn indexed_hashes(chain: Chain, address: &str, contract: &str) -> Result<Vec<String>, String> {
    let path = format!(
        "/v2/network/mainnet/evm/{}/etherscan/api?module=account&action=tokentx&contractaddress={contract}&address={address}&page=1&offset={LIMIT}&sort=desc",
        chain.network_id()
    );
    let page = http_client("https://api.routescan.io".into())
        .get::<Page>(&path)
        .await
        .map_err(|error| format!("Routescan token lookup failed · {}", crate::debug_log::client_error_reason(&error)))?;
    if page.status == "0" && page.message == "No transactions found" && page.result.is_empty() {
        return Ok(Vec::new());
    }
    if page.status != "1"
        || page
            .result
            .iter()
            .any(|t| !t.contract_address.eq_ignore_ascii_case(contract) || !(t.from.eq_ignore_ascii_case(address) || t.to.eq_ignore_ascii_case(address)))
    {
        return Err("Routescan returned invalid token history".into());
    }
    Ok(page.result.into_iter().map(|t| t.hash).collect())
}

#[derive(Deserialize)]
struct Operations {
    operations: Vec<Operation>,
}

#[derive(Deserialize)]
struct Operation {
    #[serde(rename = "transactionHash")]
    hash: String,
}

async fn binplorer_hashes(address: &str, contract: &str) -> Result<Vec<String>, String> {
    let path = format!("/getAddressHistory/{address}?apiKey=freekey&limit={LIMIT}&type=transfer&token={contract}");
    let page = http_client("https://api.binplorer.com".into())
        .get::<Operations>(&path)
        .await
        .map_err(|error| format!("Binplorer token lookup failed · {}", crate::debug_log::client_error_reason(&error)))?;
    Ok(page.operations.into_iter().map(|op| op.hash).collect())
}

#[derive(Clone)]
struct BalanceOf<'a> {
    contract: &'a str,
    data: &'a str,
    height: u64,
}

impl ToJsonRpcRequest for BalanceOf<'_> {
    fn method(&self) -> &'static str {
        gem_evm::method::ETH_CALL
    }

    fn params(&self) -> Value {
        json!([{"to":self.contract,"data":self.data},format!("0x{:x}",self.height)])
    }
}

async fn token_blocks<C: Client + Clone>(rpc: &JsonRpcClient<C>, chain: Chain, contract: &str, address: &str, head: u64) -> Result<Vec<u64>, String> {
    let data = format!("0x70a08231{:0>64}", &address[2..]);
    let mut heights = evm_history::initial_heights(chain, head);
    let mut balances = BTreeMap::new();
    let mut first_code = u64::MAX;
    if matches!(chain, Chain::Monad | Chain::Hyperliquid) {
        // Monad genesis has no call gas. PublicNode has no HyperEVM genesis state.
        heights.retain(|height| *height != 0);
        balances.insert(0, "0".repeat(64));
    }
    loop {
        if chain == Chain::Tempo {
            first_code = evm_history::tempo_contract_start(rpc, contract, &heights, first_code).await?;
            if first_code > head {
                return Err("Tempo token unavailable at this block".into());
            }
            heights.retain(|&height| {
                if height >= first_code {
                    return true;
                }
                balances.insert(height, "0".repeat(64));
                false
            });
        }
        let queries = heights.iter().map(|&height| BalanceOf { contract, data: &data, height }).collect();
        let values = if heights.is_empty() { Vec::new() } else { evm_history::sample_batch(rpc, chain, heights.len(), queries).await? };
        for (height, value) in heights.into_iter().zip(values) {
            let balance = match value.strip_prefix("0x") {
                Some("") if height != head => "0".repeat(64),
                Some(word) if word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit()) => word.to_ascii_lowercase(),
                _ => return Err("Invalid token balance from history RPC".into()),
            };
            balances.insert(height, balance);
        }
        let ranges = evm_history::changes(&balances);
        heights = evm_history::next_heights(chain, &ranges);
        if heights.is_empty() {
            return Ok(ranges.into_iter().map(|(_, end)| end).collect());
        }
    }
}

struct TransferLogs<'a> {
    contract: &'a str,
    start: u64,
    head: u64,
    topics: Value,
}

impl ToJsonRpcRequest for TransferLogs<'_> {
    fn method(&self) -> &'static str {
        "eth_getLogs"
    }

    fn params(&self) -> Value {
        json!([{"address":self.contract,"fromBlock":format!("0x{:x}",self.start),"toBlock":format!("0x{:x}",self.head),"topics":self.topics}])
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LogRef {
    transaction_hash: String,
    block_number: String,
    log_index: String,
}

async fn log_hashes<C: Client + Clone>(rpc: &JsonRpcClient<C>, address: &str, contract: &str, start: u64, head: u64) -> Result<Vec<String>, String> {
    let topic = format!("0x{:0>64}", &address[2..]);
    let query = |topics| rpc.request::<Vec<LogRef>, _>(TransferLogs { contract, start, head, topics });
    let (outgoing, incoming) = futures::try_join!(query(json!([Log::ERC20_TRANSFER_TOPIC, topic])), query(json!([Log::ERC20_TRANSFER_TOPIC, null, topic]))).map_err(rpc_error)?;
    let mut logs = outgoing
        .into_iter()
        .chain(incoming)
        .map(|log| Ok((quantity(&log.block_number)?, quantity(&log.log_index)?, log.transaction_hash)))
        .collect::<Result<Vec<_>, String>>()?;
    logs.sort_unstable_by(|a, b| b.cmp(a));
    Ok(logs.into_iter().map(|(_, _, hash)| hash).collect())
}

async fn recent_hashes<C: Client + Clone>(rpc: &JsonRpcClient<C>, chain: Chain, address: &str, contract: &str, archive: bool) -> Result<Vec<String>, String> {
    let tip = quantity(&rpc.request::<String, _>(EthereumRpc::BlockNumber).await.map_err(rpc_error)?)?;
    let head = tip.saturating_sub(if chain == Chain::Monad { 32 } else { 2 });
    if !archive && !evm_history::uses_native_history(chain) {
        let recent = log_hashes(rpc, address, contract, head.saturating_sub(999), head).await?;
        if chain != Chain::Tempo || !recent.is_empty() {
            return Ok(recent);
        }
    }
    let blocks = token_blocks(rpc, chain, contract, address, head).await?;
    // A deposit and withdrawal can cancel out between samples. Plasma permits 10,000 blocks per log query.
    if chain == Chain::Plasma && blocks.is_empty() {
        return log_hashes(rpc, address, contract, head.saturating_sub(9_999), head).await;
    }
    let mut hashes = Vec::new();
    for number in blocks {
        if matches!(chain, Chain::Base | Chain::Arc) {
            let receipts: Vec<Receipt> = rpc.request(EthereumRpc::GetBlockReceipts { number }).await.map_err(rpc_error)?;
            hashes.extend(
                receipts
                    .into_iter()
                    .filter(|r| {
                        r.receipt.block_number == number
                            && r.receipt
                                .logs
                                .iter()
                                .filter_map(|log| log.erc20_transfer(chain))
                                .any(|t| t.asset_id.token_id.as_deref() == Some(contract) && (t.from == address || t.to == address))
                    })
                    .map(|r| r.hash),
            );
        } else {
            hashes.extend(log_hashes(rpc, address, contract, number, number).await?);
        }
    }
    Ok(hashes)
}

#[derive(Deserialize)]
struct Receipt {
    #[serde(rename = "transactionHash")]
    hash: String,
    #[serde(flatten)]
    receipt: TransactionReceipt,
}

#[derive(Deserialize)]
struct Header {
    hash: String,
    #[serde(flatten)]
    header: BlockHeader,
}

async fn resolve<C: Client + Clone>(rpc: &JsonRpcClient<C>, asset: &AssetId, address: &str, hash: String) -> Result<Vec<Transaction>, LookupError> {
    let lookup = || rpc.request::<Option<Receipt>, _>(EthereumRpc::GetTransactionReceipt { hash: hash.clone() });
    let mut response = lookup().await.map_err(|error| LookupError::rpc(&error))?;
    // Public RPC replicas can return null for an indexed, confirmed receipt.
    for delay in [250, 1000] {
        if response.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        response = lookup().await.map_err(|error| LookupError::rpc(&error))?;
    }
    let response = response.ok_or_else(|| LookupError::Other("Transaction receipt unavailable".into()))?;
    let receipt = response.receipt;
    if !response.hash.eq_ignore_ascii_case(&hash) || receipt.get_state() != TransactionState::Confirmed || !valid_hash(asset.chain, &receipt.block_hash) {
        return Err(LookupError::Other("Mismatched or unconfirmed token receipt".into()));
    }
    let transfers = TransactionAssetTransfer::combine(
        receipt
            .logs
            .iter()
            .filter(|log| log.transaction_hash.as_deref().is_none_or(|id| id.eq_ignore_ascii_case(&hash)))
            .filter_map(|log| log.erc20_transfer(asset.chain))
            .filter(|t| super::same_history_asset(&t.asset_id, asset) && (t.from == address || t.to == address)),
    );
    if transfers.is_empty() {
        return Err(LookupError::DifferentAsset);
    }
    let block = rpc
        .request::<Header, _>(EthereumRpc::GetBlockByNumber {
            number: receipt.block_number,
            include_transactions: false,
        })
        .await
        .map_err(|error| LookupError::rpc(&error))?;
    if !block.hash.eq_ignore_ascii_case(&receipt.block_hash) {
        return Err(LookupError::Other("Token receipt block mismatch".into()));
    }
    let time = DateTime::from_timestamp(block.header.timestamp.try_into().map_err(|_| LookupError::Other("Invalid block timestamp".into()))?);
    transfers
        .into_iter()
        .map(|transfer| {
            let tx = Transaction::new(
                hash.clone(),
                asset.clone(),
                transfer.from,
                transfer.to,
                None,
                TransactionType::Transfer,
                receipt.get_state(),
                receipt.get_fee(),
                asset.chain.as_asset_id(),
                transfer.value,
                None,
                None,
                time,
            );
            let tx = if asset.chain == Chain::Tempo {
                gem_tempo::map_transaction(tx, &receipt).map_err(|_| LookupError::Other("Invalid Tempo fee token or amount".into()))?
            } else {
                tx
            };
            checked_transaction(asset, address, Some(&hash), tx)
        })
        .collect()
}

pub(super) async fn history(node: String, asset: &AssetId, contract: &str, address: &str, request: HistoryRequest) -> Result<HistoryFetch, String> {
    let chain = asset.chain;
    let address = ethereum_address_checksum(address).map_err(|_| "Invalid history address")?;
    let contract = ethereum_address_checksum(contract).map_err(|_| "Invalid token contract")?;
    if let HistoryRequest::Hash(hash) = &request
        && !valid_hash(chain, hash)
    {
        return Err("Invalid transaction hash for this network".into());
    }
    let archive = uses_publicnode(chain, &node);
    let rpc = JsonRpcClient::new(http_client(if archive { HYPEREVM_ARCHIVE.into() } else { node }));
    let network = rpc.request::<String, _>(EthereumRpc::ChainId).await.map_err(rpc_error)?;
    if Some(quantity(&network)?) != chain.network_id_value() {
        return Err("History RPC returned a different network".into());
    }
    let hashes = match request {
        HistoryRequest::Hash(hash) => {
            let rows = resolve(&rpc, asset, &address, hash).await.map_err(LookupError::message)?;
            return Ok(HistoryFetch { rows, ..Default::default() });
        }
        HistoryRequest::Address if super::uses_routescan(chain) => indexed_hashes(chain, &address, &contract).await?,
        HistoryRequest::Address if chain == Chain::SmartChain => binplorer_hashes(&address, &contract).await?,
        HistoryRequest::Address => recent_hashes(&rpc, chain, &address, &contract, archive).await?,
    };
    if hashes.iter().any(|hash| !valid_hash(chain, hash)) {
        return Err("Invalid token transaction hash".into());
    }
    let mut seen = HashSet::new();
    let hashes = hashes.into_iter().filter(|hash| seen.insert(hash.to_ascii_lowercase())).take(LIMIT);
    let results: Vec<_> = stream::iter(hashes).map(|hash| resolve(&rpc, asset, &address, hash)).buffer_unordered(2).collect().await;
    let mut entries = Vec::new();
    for result in results {
        match result {
            Ok(rows) => entries.extend(rows.into_iter().map(Ok)),
            Err(error) => entries.push(Err(error)),
        }
    }
    HistoryFetch::from_results(chain, entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::node_config::get_nodes_for_chain;

    #[test]
    fn publicnode_only_replaces_the_default_hyperevm_token_rpc() {
        let node = get_nodes_for_chain(Chain::Hyperliquid).remove(0);
        assert!(uses_publicnode(Chain::Hyperliquid, &node.url));
        assert!(!uses_publicnode(Chain::Hyperliquid, "https://custom.example/evm"));
        assert!(!uses_publicnode(Chain::XLayer, &node.url));
    }

    #[tokio::test]
    async fn tempo_finds_old_transfers_without_calling_an_uninitialized_token() {
        use gem_evm::testkit::TEST_ADDRESS;
        use primitives::asset_constants::TEMPO_USDT0_TOKEN_ID;
        let rpc = gem_jsonrpc::testkit::mock_jsonrpc_client(|method, params| match method {
            "eth_blockNumber" => Ok(json!("0x1002")),
            "eth_getCode" => Ok(json!(if quantity(params[1].as_str().unwrap()).unwrap() < 1500 { "0x" } else { "0xef" })),
            "eth_call" => {
                let height = quantity(params[1].as_str().unwrap()).unwrap();
                assert!(height >= 1500);
                Ok(json!(format!("0x{:064x}", u64::from(height >= 1600))))
            }
            "eth_getLogs" => {
                let filter = &params[0];
                if filter["fromBlock"] == filter["toBlock"] && filter["topics"][1].is_null() {
                    assert_eq!(filter["fromBlock"], "0x640");
                    Ok(json!([{"blockNumber":"0x640","logIndex":"0x0","transactionHash":"old"}]))
                } else {
                    Ok(json!([]))
                }
            }
            _ => panic!("unexpected RPC method"),
        });
        assert_eq!(recent_hashes(&rpc, Chain::Tempo, TEST_ADDRESS, TEMPO_USDT0_TOKEN_ID, false).await.unwrap(), ["old"]);
    }

    #[tokio::test]
    async fn plasma_flat_balances_check_both_transfer_directions_within_log_limit() {
        use gem_evm::testkit::TEST_ADDRESS;
        use primitives::asset_constants::PLASMA_USDT_TOKEN_ID;
        let rpc = gem_jsonrpc::testkit::mock_jsonrpc_client(|method, params| match method {
            "eth_blockNumber" => Ok(json!("0x2712")),
            "eth_call" => Ok(json!(format!("0x{}", "0".repeat(64)))),
            "eth_getLogs" => {
                let query = &params[0];
                assert_eq!(query["address"], PLASMA_USDT_TOKEN_ID);
                assert_eq!(query["fromBlock"], "0x1");
                assert_eq!(query["toBlock"], "0x2710");
                let incoming = query["topics"][1].is_null();
                let topic = format!("0x{:0>64}", &TEST_ADDRESS[2..]);
                assert_eq!(query["topics"][if incoming { 2 } else { 1 }], topic);
                let (block, hash) = if incoming { ("0x2", "deposit") } else { ("0x3", "withdrawal") };
                Ok(json!([{"transactionHash":hash,"blockNumber":block,"logIndex":"0x0"}]))
            }
            _ => panic!("unexpected RPC method"),
        });
        let hashes = recent_hashes(&rpc, Chain::Plasma, TEST_ADDRESS, PLASMA_USDT_TOKEN_ID, false).await.unwrap();
        assert_eq!(hashes, ["withdrawal", "deposit"]);
    }

    #[tokio::test]
    async fn token_history_verifies_receipt_contract_address_hash_and_block() {
        use gem_evm::testkit::{TEST_ADDRESS, TEST_TRANSACTION_ID, TOKEN_DAI_ADDRESS, TOKEN_USDC_ADDRESS};
        use gem_jsonrpc::testkit::mock_jsonrpc_client;
        let asset = AssetId::token(Chain::Ethereum, TOKEN_USDC_ADDRESS);
        let other = AssetId::token(Chain::Ethereum, TOKEN_DAI_ADDRESS);
        let rpc = mock_jsonrpc_client(|method, _| {
            let mut receipt = TransactionReceipt::mock_with_log(Log::mock_erc20_transfer(TOKEN_USDC_ADDRESS, TOKEN_DAI_ADDRESS, TEST_ADDRESS, 42));
            receipt.logs.push(Log::mock_erc20_transfer(TOKEN_USDC_ADDRESS, TEST_ADDRESS, TOKEN_DAI_ADDRESS, 2));
            receipt.logs.push(Log::mock_erc20_transfer(TOKEN_USDC_ADDRESS, TEST_ADDRESS, TOKEN_DAI_ADDRESS, 3));
            receipt.logs.push(Log::mock_erc20_transfer(TOKEN_DAI_ADDRESS, TEST_ADDRESS, TOKEN_USDC_ADDRESS, 7));
            match method {
                "eth_getTransactionReceipt" => {
                    Ok(json!({"transactionHash":TEST_TRANSACTION_ID,"status":"0x1","gasUsed":"0x5208","effectiveGasPrice":"0x1","l1Fee":"0xa","blockNumber":"0x3e8","blockHash":receipt.block_hash,"logs":receipt.logs}))
                }
                "eth_getBlockByNumber" => Ok(json!({"hash":receipt.block_hash,"timestamp":"0x65a1f600"})),
                _ => panic!("unexpected RPC method"),
            }
        });
        let rows = resolve(&rpc, &asset, TEST_ADDRESS, TEST_TRANSACTION_ID.into()).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, rows[1].id);
        assert!(rows.iter().all(|row| row.fee == 21_010u32.into() && row.fee_asset_id == Chain::Ethereum.as_asset_id()));
        assert_eq!(rows[1].value, 5u32.into());
        assert_eq!(rows[1].direction, primitives::TransactionDirection::Outgoing);
        let row = &rows[0];
        assert_eq!(row.value, 42u32.into());
        assert_eq!(row.direction, primitives::TransactionDirection::Incoming);
        let row = resolve(&rpc, &other, TEST_ADDRESS, TEST_TRANSACTION_ID.into()).await.unwrap().remove(0);
        assert_eq!(row.value, 7u32.into());
        assert_eq!(row.direction, primitives::TransactionDirection::Outgoing);
        assert_eq!(resolve(&rpc, &asset, TOKEN_USDC_ADDRESS, TEST_TRANSACTION_ID.into()).await, Err(LookupError::DifferentAsset));
        assert!(resolve(&rpc, &asset, TEST_ADDRESS, format!("0x{}", "ab".repeat(32))).await.is_err());
    }

    #[tokio::test]
    #[ignore = "queries public ERC20 history, run alone"]
    async fn token_history_live() {
        let mut logs = crate::debug_log::request_logs();
        for (chain, contract, address) in [
            (Chain::Base, "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913", "0x423a5755a53055d414dee96a286df06215fadcf7"),
            (Chain::Arbitrum, "0xaf88d065e77c8cc2239327c5edb3a432268e5831", "0x28c6c06298d514db089934071355e5743bf21d60"),
            (Chain::SmartChain, "0x55d398326f99059ff775485246999027b3197955", "0x28c6c06298d514db089934071355e5743bf21d60"),
        ] {
            let asset = AssetId::token(chain, contract);
            let node = get_nodes_for_chain(chain).remove(0);
            let result = history(node.url, &asset, contract, address, HistoryRequest::Address).await;
            let mut count = 0;
            while let Ok(log) = logs.try_recv() {
                let details = log.request.as_ref().unwrap();
                assert_eq!(details.status, Some(200), "{chain} {} {:?}", log.message, details.note);
                assert!(log.level == crate::debug_log::LogLevel::Info, "{chain} {} {:?}", log.message, details.note);
                count += 1;
            }
            let fetch = result.unwrap();
            eprintln!("{chain} {count} HTTP 200, {} matched, {} skipped", fetch.rows.len(), fetch.skipped);
            assert!(!fetch.rows.is_empty());
            assert!(fetch.rows.iter().all(|tx| tx.asset_id == asset));
        }
    }
}

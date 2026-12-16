mod provider;
pub use provider::MoneroClient;
mod bulk;
pub mod transfer;

use futures::{StreamExt, TryStreamExt, stream};
use gem_client::{Client, ClientError, ClientExt};
use gem_encoding::{decode_hex, encode_hex};
use gem_jsonrpc::types::{JsonRpcRequest, JsonRpcResult};
use monero_wallet::{block::Block, transaction::Transaction};
use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;

use crate::{BlockScanError, BlockScanner, ScanState, ScanStateError, ScannedBlock, scan::has_ringct_outputs};

const PARALLEL_BLOCK_DOWNLOADS: usize = 8;
const FALLBACK_BATCH_LIMIT: usize = 32;
const RESTRICTED_TRANSACTION_BATCH_SIZE: usize = 100;

#[derive(Debug, Error)]
pub enum ScanRpcError {
    #[error(transparent)]
    Transport(#[from] ClientError),
    #[error("Monero daemon rejected the block request (code {0})")]
    Daemon(i32),
    #[error("Monero node rejected the bulk block request")]
    BulkRequestRejected,
    #[error("Monero node rejected a transaction request for block {height}")]
    TransactionRequestRejected { height: usize },
    #[error("Monero node returned an incomplete transaction batch for block {height}")]
    IncompleteTransactions { height: usize },
    #[error("invalid Monero daemon response: {0}")]
    InvalidResponse(&'static str),
    #[error(transparent)]
    Scan(#[from] BlockScanError),
    #[error(transparent)]
    State(#[from] ScanStateError),
    #[error("Monero chain changed beyond the retained checkpoints; a rescan is required")]
    RescanRequired,
    #[error("Monero restore date is later than the node tip")]
    FutureRestoreDate,
    #[error("Monero restore height {requested} exceeds the node height {chain_height}")]
    FutureRestoreHeight { requested: usize, chain_height: usize },
}

impl ScanRpcError {
    pub fn is_retryable_batch_error(&self) -> bool {
        matches!(
            self,
            Self::Transport(_) | Self::Daemon(_) | Self::BulkRequestRejected | Self::TransactionRequestRejected { .. } | Self::IncompleteTransactions { .. }
        )
    }
}

#[derive(Deserialize)]
struct ChainInfo {
    status: String,
    mainnet: bool,
    height: usize,
}

#[derive(Deserialize)]
struct HeaderResponse {
    status: String,
    block_header: Header,
}

#[derive(Deserialize)]
struct Header {
    hash: String,
    height: usize,
    timestamp: u64,
}

pub async fn mainnet_height(client: &impl Client) -> Result<usize, ScanRpcError> {
    let info: ChainInfo = request(client, JsonRpcRequest::new(1, "get_info", json!({}))).await?;
    if info.status != "OK" || !info.mainnet || info.height == 0 {
        return Err(ScanRpcError::InvalidResponse("expected Monero mainnet"));
    }
    Ok(info.height)
}

#[derive(Clone, Copy)]
pub enum RestorePoint {
    Height(usize),
    UnixTimestamp(u64),
}

pub async fn prepare_scan(client: &impl Client, restore: RestorePoint) -> Result<ScanState, ScanRpcError> {
    let chain_height = mainnet_height(client).await?;
    let height = match restore {
        RestorePoint::Height(requested) if requested <= chain_height => requested,
        RestorePoint::Height(requested) => return Err(ScanRpcError::FutureRestoreHeight { requested, chain_height }),
        RestorePoint::UnixTimestamp(timestamp) => restore_height_for_timestamp(client, chain_height, timestamp).await?,
    };
    Ok(ScanState::new(height))
}

async fn restore_height_for_timestamp(client: &impl Client, chain_height: usize, timestamp: u64) -> Result<usize, ScanRpcError> {
    const TIMESTAMP_BUFFER: u64 = 2 * 24 * 60 * 60;
    let mut high = chain_height - 1;
    if timestamp > block_header(client, high).await?.timestamp {
        return Err(ScanRpcError::FutureRestoreDate);
    }

    let target = timestamp.saturating_sub(TIMESTAMP_BUFFER);
    let mut low = 0;
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if block_header(client, mid).await?.timestamp <= target {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(low)
}

pub struct FetchedBatch {
    blocks: Vec<BlockData>,
}

impl FetchedBatch {
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn previous_hash(&self) -> Option<[u8; 32]> {
        self.blocks.first().map(|entry| entry.block.header.previous)
    }

    pub fn scan(self, scanner: &BlockScanner) -> Result<Vec<ScannedBlock>, BlockScanError> {
        let inputs = self.blocks.into_iter().map(|entry| (entry.block, entry.transactions, entry.first_ringct_index)).collect();
        scanner.scan_batch(inputs)
    }
}

pub async fn fetch_batch(client: &impl Client, start: usize, count: usize, bulk_supported: &mut bool) -> Result<FetchedBatch, ScanRpcError> {
    if count == 0 {
        return Ok(FetchedBatch { blocks: Vec::new() });
    }
    if start > 0 && *bulk_supported {
        match bulk::fetch_blocks(client, start, count).await {
            Ok(blocks) => return Ok(FetchedBatch { blocks }),
            Err(ScanRpcError::Transport(error)) if matches!(error.status(), Some(404 | 405 | 501)) => {
                *bulk_supported = false;
            }
            Err(error) => return Err(error),
        }
    }

    let fallback_count = count.min(FALLBACK_BATCH_LIMIT);
    let blocks = stream::iter(start..start + fallback_count)
        .map(|block_height| fetch_block(client, block_height))
        .buffered(PARALLEL_BLOCK_DOWNLOADS)
        .try_collect()
        .await?;
    Ok(FetchedBatch { blocks })
}

pub async fn verify_or_rewind_tip(client: &impl Client, state: &mut ScanState) -> Result<bool, ScanRpcError> {
    let Some(tip) = state.checkpoints().next_back() else {
        return Ok(false);
    };
    if checkpoint_hash(client, tip.height).await? == tip.hash {
        return Ok(false);
    }
    rewind_to_common_checkpoint(client, state, 1).await?;
    Ok(true)
}

pub async fn rewind_stale_tip(client: &impl Client, state: &mut ScanState) -> Result<(), ScanRpcError> {
    rewind_to_common_checkpoint(client, state, 1).await
}

pub fn apply_scanned_blocks(state: &mut ScanState, blocks: Vec<ScannedBlock>) -> Result<(), ScanStateError> {
    for block in blocks {
        state.apply_block(block)?;
    }
    Ok(())
}

async fn rewind_to_common_checkpoint(client: &impl Client, state: &mut ScanState, skip_tip: usize) -> Result<(), ScanRpcError> {
    let mut common = None;
    for checkpoint in state.checkpoints().rev().skip(skip_tip) {
        if checkpoint_hash(client, checkpoint.height).await? == checkpoint.hash {
            common = Some(checkpoint);
            break;
        }
    }
    state.rewind(common.ok_or(ScanRpcError::RescanRequired)?)?;
    Ok(())
}

pub async fn scan_next_batch(client: &impl Client, scanner: &mut BlockScanner, current: &ScanState, block_limit: usize) -> Result<(ScanState, usize), ScanRpcError> {
    let mut next = current.clone();
    let height = mainnet_height(client).await?;
    if let Some(tip) = next.checkpoints().next_back()
        && tip.height >= height
    {
        return Err(ScanRpcError::InvalidResponse("node is behind the wallet checkpoint"));
    }

    let mut start = next.next_height()?;
    let mut count = block_limit.min(height.saturating_sub(start));
    if count == 0 {
        if !verify_or_rewind_tip(client, &mut next).await? {
            return Ok((next, height));
        }
        start = next.next_height()?;
        count = block_limit.min(height.saturating_sub(start));
        if count == 0 {
            return Ok((next, height));
        }
    }

    let mut bulk_supported = true;
    let mut batch = fetch_batch(client, start, count, &mut bulk_supported).await?;
    let tip_hash = next.checkpoints().next_back().map(|tip| tip.hash);
    if let Some(tip_hash) = tip_hash
        && batch.previous_hash() != Some(tip_hash)
    {
        rewind_stale_tip(client, &mut next).await?;
        let rewound_start = next.next_height()?;
        let rewound_count = block_limit.min(height.saturating_sub(rewound_start));
        batch = fetch_batch(client, rewound_start, rewound_count, &mut bulk_supported).await?;
    }

    let scanned = batch.scan(scanner)?;
    apply_scanned_blocks(&mut next, scanned)?;
    Ok((next, height))
}

async fn checkpoint_hash(client: &impl Client, height: usize) -> Result<[u8; 32], ScanRpcError> {
    decode_hex(block_header(client, height).await?.hash)
        .ok()
        .and_then(|hash| hash.try_into().ok())
        .ok_or(ScanRpcError::InvalidResponse("invalid block hash"))
}

async fn block_header(client: &impl Client, height: usize) -> Result<Header, ScanRpcError> {
    let response: HeaderResponse = request(client, JsonRpcRequest::new(1, "get_block_header_by_height", json!({ "height": height }))).await?;
    if response.status != "OK" || response.block_header.height != height {
        return Err(ScanRpcError::InvalidResponse("unexpected block header"));
    }
    Ok(response.block_header)
}

async fn request<T: serde::de::DeserializeOwned + Send>(client: &impl Client, request: JsonRpcRequest) -> Result<T, ScanRpcError> {
    let response: JsonRpcResult<T> = client.post("/json_rpc", &request).await?;
    if response.id() != Some(request.id) {
        return Err(ScanRpcError::InvalidResponse("unexpected response ID"));
    }
    response.take().map_err(|error| ScanRpcError::Daemon(error.code))
}

#[derive(Deserialize)]
struct BlockResponse {
    status: String,
    blob: String,
}

#[derive(Serialize)]
struct TransactionsRequest<'a> {
    txs_hashes: &'a [String],
}

#[derive(Deserialize)]
struct TransactionsResponse {
    status: String,
    #[serde(default)]
    txs: Vec<TransactionResponse>,
}

#[derive(Deserialize)]
struct TransactionResponse {
    tx_hash: String,
    as_hex: String,
    block_height: usize,
    in_pool: bool,
    output_indices: Vec<u64>,
}

struct BlockData {
    block: Block,
    transactions: Vec<Transaction>,
    first_ringct_index: Option<u64>,
}

impl BlockData {
    fn scan(self, scanner: &mut BlockScanner) -> Result<ScannedBlock, BlockScanError> {
        scanner.scan(self.block, self.transactions, self.first_ringct_index)
    }
}

pub async fn scan_block_at_height(client: &impl Client, scanner: &mut BlockScanner, height: usize) -> Result<ScannedBlock, ScanRpcError> {
    Ok(fetch_block(client, height).await?.scan(scanner)?)
}

async fn fetch_block(client: &impl Client, height: usize) -> Result<BlockData, ScanRpcError> {
    let response: BlockResponse = request(client, JsonRpcRequest::new(1, "get_block", json!({ "height": height }))).await?;
    if response.status != "OK" {
        return Err(ScanRpcError::InvalidResponse("block unavailable"));
    }
    let bytes = decode_hex(response.blob).map_err(|_| ScanRpcError::InvalidResponse("invalid block hex"))?;
    let mut bytes = bytes.as_slice();
    let block = Block::read(&mut bytes).map_err(|_| ScanRpcError::InvalidResponse("invalid block"))?;
    if !bytes.is_empty() || block.number() != height {
        return Err(ScanRpcError::InvalidResponse("unexpected block"));
    }

    let needs_miner_index = has_ringct_outputs(block.miner_transaction());
    let txs_hashes = needs_miner_index
        .then(|| block.miner_transaction().hash())
        .into_iter()
        .chain(block.transactions.iter().copied())
        .map(encode_hex)
        .collect::<Vec<_>>();
    let chunks = txs_hashes.chunks(RESTRICTED_TRANSACTION_BATCH_SIZE).map(<[String]>::to_vec).collect::<Vec<_>>();
    let chunk_responses: Vec<Vec<TransactionResponse>> = stream::iter(chunks).map(|hashes| fetch_transaction_chunk(client, height, hashes)).buffered(PARALLEL_BLOCK_DOWNLOADS).try_collect().await?;
    let responses = chunk_responses.into_iter().flatten();

    let mut transactions = Vec::with_capacity(block.transactions.len());
    let mut first_ringct_index = None;
    for (index, (expected_hash, response)) in txs_hashes.iter().zip(responses).enumerate() {
        if response.in_pool || response.block_height != height || response.tx_hash != *expected_hash {
            return Err(ScanRpcError::InvalidResponse("transaction outside requested block"));
        }
        if needs_miner_index && index == 0 {
            first_ringct_index = Some(first_output_index(&response)?);
            continue;
        }

        let blob = decode_hex(&response.as_hex).map_err(|_| ScanRpcError::InvalidResponse("invalid transaction hex"))?;
        let mut bytes = blob.as_slice();
        let transaction = Transaction::read(&mut bytes).map_err(|_| ScanRpcError::InvalidResponse("invalid transaction"))?;
        if !bytes.is_empty() {
            return Err(ScanRpcError::InvalidResponse("unexpected data after transaction"));
        }
        if has_ringct_outputs(&transaction) && first_ringct_index.is_none() {
            first_ringct_index = Some(first_output_index(&response)?);
        }
        transactions.push(transaction);
    }
    Ok(BlockData { block, transactions, first_ringct_index })
}

async fn fetch_transaction_chunk(client: &impl Client, height: usize, hashes: Vec<String>) -> Result<Vec<TransactionResponse>, ScanRpcError> {
    let response: TransactionsResponse = client.post("/get_transactions", &TransactionsRequest { txs_hashes: &hashes }).await?;
    if response.status != "OK" {
        return Err(ScanRpcError::TransactionRequestRejected { height });
    }
    if response.txs.len() != hashes.len() {
        return Err(ScanRpcError::IncompleteTransactions { height });
    }
    Ok(response.txs)
}

fn first_output_index(response: &TransactionResponse) -> Result<u64, ScanRpcError> {
    response.output_indices.first().copied().ok_or(ScanRpcError::InvalidResponse("missing RingCT index"))
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use gem_client::testkit::MockClient;
    use monero_wallet::{
        block::BlockHeader,
        transaction::{Input, Output, Timelock, TransactionPrefix},
    };

    use super::*;
    use crate::ScanCheckpoint;

    fn test_block(height: usize, previous: [u8; 32]) -> Block {
        let header = BlockHeader {
            hardfork_version: 16,
            hardfork_signal: 16,
            timestamp: height as u64,
            previous,
            nonce: 0,
        };
        let miner = Transaction::V2 {
            prefix: TransactionPrefix {
                additional_timelock: Timelock::None,
                inputs: vec![Input::Gen(height)],
                outputs: vec![Output {
                    amount: Some(10),
                    key: [0; 32].into(),
                    view_tag: None,
                }],
                extra: vec![],
            },
            proofs: None,
        };
        Block::new(header, miner, vec![]).unwrap()
    }

    fn encode_block_hex(block: &Block) -> String {
        let mut bytes = Vec::new();
        block.write(&mut bytes).unwrap();
        encode_hex(bytes)
    }

    #[tokio::test]
    async fn test_fallback_downloads_full_batch_without_redundant_header_calls() {
        let block_100 = test_block(100, [0; 32]);
        let mut previous = block_100.hash();
        let mut blocks = Vec::new();
        for height in 101..111 {
            let block = test_block(height, previous);
            previous = block.hash();
            blocks.push((height, block));
        }

        let header_calls = Arc::new(AtomicUsize::new(0));
        let header_calls_ref = header_calls.clone();
        let blocks_map = Arc::new(blocks);
        let blocks_map_ref = blocks_map.clone();

        let client = MockClient::new().with_post(move |path, body| match path {
            "/get_blocks.bin" => Err(ClientError::Http { status: 404, body: vec![] }),
            "/json_rpc" => {
                let request: serde_json::Value = serde_json::from_slice(body).unwrap();
                match request["method"].as_str().unwrap() {
                    "get_info" => Ok(serde_json::to_vec(&json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": { "status": "OK", "mainnet": true, "height": 111 }
                    }))
                    .unwrap()),
                    "get_block_header_by_height" => {
                        header_calls_ref.fetch_add(1, Ordering::Relaxed);
                        Err(ClientError::Network("unexpected header call".into()))
                    }
                    "get_block" => {
                        let height = request["params"]["height"].as_u64().unwrap() as usize;
                        let (_, block) = blocks_map_ref.iter().find(|(h, _)| *h == height).unwrap();
                        Ok(serde_json::to_vec(&json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": { "status": "OK", "blob": encode_block_hex(block) }
                        }))
                        .unwrap())
                    }
                    other => panic!("unexpected rpc method {other}"),
                }
            }
            "/get_transactions" => {
                let request: serde_json::Value = serde_json::from_slice(body).unwrap();
                let hashes = request["txs_hashes"].as_array().unwrap();
                assert_eq!(hashes.len(), 1);
                let tx_hash = hashes[0].as_str().unwrap();
                let (height, _) = blocks_map_ref.iter().find(|(_, block)| encode_hex(block.miner_transaction().hash()) == tx_hash).unwrap();
                Ok(serde_json::to_vec(&json!({
                    "status": "OK",
                    "txs": [{
                        "tx_hash": tx_hash,
                        "as_hex": "",
                        "block_height": height,
                        "in_pool": false,
                        "output_indices": [height * 10]
                    }]
                }))
                .unwrap())
            }
            other => panic!("unexpected path {other}"),
        });

        let mut scanner = BlockScanner::from_bip32_key(&[1; 32], []).unwrap();
        let mut initial = ScanState::new(100);
        initial
            .apply_block(ScannedBlock {
                height: 100,
                hash: block_100.hash(),
                previous_hash: [0; 32],
                received: vec![],
                spent: vec![],
            })
            .unwrap();

        let (next, tip) = scan_next_batch(&client, &mut scanner, &initial, 10).await.unwrap();
        assert_eq!(tip, 111);
        assert_eq!(next.next_height().unwrap(), 111);
        assert_eq!(header_calls.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn test_reorg_detected_from_block_previous_hash_and_rewinds() {
        let block_100 = test_block(100, [0; 32]);
        let stale_101 = test_block(101, block_100.hash());
        let canon_101 = test_block(101, block_100.hash());
        let mut stale_hash = stale_101.hash();
        stale_hash[0] ^= 0xff;
        let canon_101_hash = canon_101.hash();
        let canon_102 = test_block(102, canon_101_hash);
        let canon_102_hash = canon_102.hash();

        let header_calls = Arc::new(AtomicUsize::new(0));
        let header_calls_ref = header_calls.clone();
        let block_100_hash = encode_hex(block_100.hash());
        let canon_101_tx_hash = encode_hex(canon_101.miner_transaction().hash());

        let client = MockClient::new().with_post(move |path, body| match path {
            "/get_blocks.bin" => Err(ClientError::Http { status: 404, body: vec![] }),
            "/json_rpc" => {
                let request: serde_json::Value = serde_json::from_slice(body).unwrap();
                match request["method"].as_str().unwrap() {
                    "get_info" => Ok(serde_json::to_vec(&json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": { "status": "OK", "mainnet": true, "height": 103 }
                    }))
                    .unwrap()),
                    "get_block_header_by_height" => {
                        header_calls_ref.fetch_add(1, Ordering::Relaxed);
                        let height = request["params"]["height"].as_u64().unwrap() as usize;
                        assert_eq!(height, 100);
                        Ok(serde_json::to_vec(&json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "status": "OK",
                                "block_header": {
                                    "hash": block_100_hash,
                                    "height": 100,
                                    "timestamp": 100
                                }
                            }
                        }))
                        .unwrap())
                    }
                    "get_block" => {
                        let height = request["params"]["height"].as_u64().unwrap() as usize;
                        let block = match height {
                            101 => &canon_101,
                            102 => &canon_102,
                            other => panic!("unexpected height {other}"),
                        };
                        Ok(serde_json::to_vec(&json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": { "status": "OK", "blob": encode_block_hex(block) }
                        }))
                        .unwrap())
                    }
                    other => panic!("unexpected rpc method {other}"),
                }
            }
            "/get_transactions" => {
                let request: serde_json::Value = serde_json::from_slice(body).unwrap();
                let tx_hash = request["txs_hashes"][0].as_str().unwrap();
                let height = if tx_hash == canon_101_tx_hash { 101 } else { 102 };
                Ok(serde_json::to_vec(&json!({
                    "status": "OK",
                    "txs": [{
                        "tx_hash": tx_hash,
                        "as_hex": "",
                        "block_height": height,
                        "in_pool": false,
                        "output_indices": [height * 10]
                    }]
                }))
                .unwrap())
            }
            other => panic!("unexpected path {other}"),
        });

        let mut scanner = BlockScanner::from_bip32_key(&[1; 32], []).unwrap();
        let mut state = ScanState::new(100);
        state
            .apply_block(ScannedBlock {
                height: 100,
                hash: block_100.hash(),
                previous_hash: [0; 32],
                received: vec![],
                spent: vec![],
            })
            .unwrap();
        state
            .apply_block(ScannedBlock {
                height: 101,
                hash: stale_hash,
                previous_hash: block_100.hash(),
                received: vec![],
                spent: vec![],
            })
            .unwrap();

        let (next, tip) = scan_next_batch(&client, &mut scanner, &state, 10).await.unwrap();
        assert_eq!(tip, 103);
        assert_eq!(next.next_height().unwrap(), 103);
        assert_eq!(header_calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            next.checkpoints().collect::<Vec<_>>(),
            [
                ScanCheckpoint { height: 100, hash: block_100.hash() },
                ScanCheckpoint { height: 101, hash: canon_101_hash },
                ScanCheckpoint { height: 102, hash: canon_102_hash },
            ]
        );
    }
}

#[cfg(all(test, feature = "chain_integration_tests"))]
mod chain_integration_tests {
    use gem_reqwest::ReqwestClient;

    use super::*;

    #[tokio::test]
    async fn test_scan_mainnet_blocks() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = ReqwestClient::new_test_client("https://xmr-node.cakewallet.com:18081".into());
        let mut scanner = BlockScanner::from_bip32_key(&[1; 32], [])?;
        let first = scan_block_at_height(&client, &mut scanner, 3_500_000).await?;
        let initial = prepare_scan(&client, RestorePoint::Height(3_500_000)).await?;
        let (state, _) = scan_next_batch(&client, &mut scanner, &initial, 1).await?;
        let (resumed, _) = scan_next_batch(&client, &mut scanner, &state, 1).await?;
        assert_eq!(resumed.next_height()?, 3_500_002);
        assert_eq!(resumed.checkpoints().next(), state.checkpoints().next());
        let next = scan_block_at_height(&client, &mut scanner, 3_500_001).await?;

        assert_eq!((first.height, next.height, next.previous_hash), (3_500_000, 3_500_001, first.hash));
        assert!(!first.spent.is_empty());

        let (parallel, _) = scan_next_batch(&client, &mut scanner, &initial, 4).await?;
        assert_eq!(parallel.checkpoints().map(|checkpoint| checkpoint.height).collect::<Vec<_>>(), [3_500_000, 3_500_001, 3_500_002, 3_500_003]);
        assert_eq!(parallel.checkpoints().nth(1), resumed.checkpoints().next_back());
        Ok(())
    }

    #[tokio::test]
    async fn test_bulk_matches_individual_blocks() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = ReqwestClient::new_test_client("https://xmr-node.cakewallet.com:18081".into());
        let height = 3_500_080;
        let count = 16;
        let started = std::time::Instant::now();
        let bulk = bulk::fetch_blocks(&client, height, count).await?;
        let bulk_elapsed = started.elapsed();
        assert_eq!(bulk.len(), count);

        let started = std::time::Instant::now();
        let individual: Vec<_> = stream::iter(height..height + count).map(|height| fetch_block(&client, height)).buffered(PARALLEL_BLOCK_DOWNLOADS).try_collect().await?;
        eprintln!("Downloaded {count} blocks via bulk in {bulk_elapsed:?} and individual requests in {:?}", started.elapsed());

        for (bulk, individual) in bulk.iter().zip(individual) {
            assert_eq!(bulk.block, individual.block);
            assert_eq!(bulk.first_ringct_index, individual.first_ringct_index);
            assert_eq!(bulk.transactions, individual.transactions);
        }
        Ok(())
    }

    #[tokio::test]
    async fn test_scan_block_above_restricted_transaction_limit() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = ReqwestClient::new_test_client("https://xmr-node.cakewallet.com:18081".into());
        let mut scanner = BlockScanner::from_bip32_key(&[1; 32], [])?;
        let scanned = scan_block_at_height(&client, &mut scanner, 3_500_085).await?;
        assert_eq!(scanned.height, 3_500_085);
        assert!(scanned.spent.len() > 100);
        Ok(())
    }

    #[tokio::test]
    async fn test_restore_date_resolves_before_payment_block() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = ReqwestClient::new_test_client("https://xmr-node.cakewallet.com:18081".into());
        let payment = block_header(&client, 3_500_000).await?;
        let state = prepare_scan(&client, RestorePoint::UnixTimestamp(payment.timestamp)).await?;
        let restore_height = state.next_height()?;
        assert!(restore_height > 0 && restore_height < payment.height);
        assert!(block_header(&client, restore_height).await?.timestamp <= payment.timestamp - 2 * 24 * 60 * 60);
        Ok(())
    }
}

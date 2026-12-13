use std::error::Error;

use gem_client::Client;
use gem_jsonrpc::{client::JsonRpcClient, types::ToJsonRpcRequest};
use num_bigint::BigUint;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::address::{StarknetAddress, parse_felt};
use crate::model::{
    StarknetBlockId, StarknetBlockWithTxHashes, StarknetBroadcastedDeployAccountV3, StarknetBroadcastedInvokeV3, StarknetEmittedEvent, StarknetEventsFilter, StarknetEventsPage, StarknetFunctionCall, StarknetInvokeOrDeployResult,
    StarknetTxReceipt, StarknetTxStatusResponse,
};

// starknet_keccak("balanceOf") = 0x02e4263afad30923c891518314c3c95dbe830a16874e8abc5777a9a20b54c76e
const BALANCE_OF_SELECTOR: &str = "0x02e4263afad30923c891518314c3c95dbe830a16874e8abc5777a9a20b54c76e";
// starknet_keccak("name")
const NAME_SELECTOR: &str = "0x0361458367e696363fbcc70777d07ebbd2394e89fd0adcaf147faccd1d294d60";
// starknet_keccak("symbol")
const SYMBOL_SELECTOR: &str = "0x0216b05c387bab9ac31918a3e61672f4618601f3c598a2f3f2710f37053e1ea4";
// starknet_keccak("decimals")
const DECIMALS_SELECTOR: &str = "0x004c4fb1ab068f6039d5780c68dd0fa2f8742cceb3426d19667778ca7f3518a9";
// starknet_keccak("Transfer")
const TRANSFER_EVENT_KEY: &str = "0x99cd8bde557814842a3121e8ddfd433a539b8c9f14bf31ebf108d12e6196e9";
const EVENT_SCAN_WINDOW_BLOCKS: u64 = 1_500_000;

struct StarknetRpcCall {
    method: &'static str,
    params: Value,
}

impl ToJsonRpcRequest for StarknetRpcCall {
    fn method(&self) -> &'static str {
        self.method
    }

    fn params(&self) -> Value {
        self.params.clone()
    }
}

#[derive(Clone)]
pub struct StarknetClient<C: Client + Clone> {
    rpc: JsonRpcClient<C>,
}

impl<C: Client + Clone> StarknetClient<C> {
    pub fn new(rpc: JsonRpcClient<C>) -> Self {
        Self { rpc }
    }

    async fn rpc_call<U: DeserializeOwned + Send>(&self, method: &'static str, params: Value) -> Result<U, Box<dyn Error + Send + Sync>> {
        Ok(self.rpc.request(StarknetRpcCall { method, params }).await?)
    }

    pub async fn block_number(&self) -> Result<u64, Box<dyn Error + Send + Sync>> {
        self.rpc_call("starknet_blockNumber", json!([])).await
    }

    pub async fn chain_id(&self) -> Result<String, Box<dyn Error + Send + Sync>> {
        self.rpc_call("starknet_chainId", json!([])).await
    }

    pub async fn get_latest_block_with_tx_hashes(&self) -> Result<StarknetBlockWithTxHashes, Box<dyn Error + Send + Sync>> {
        self.rpc_call("starknet_getBlockWithTxHashes", json!(["latest"])).await
    }

    pub async fn get_nonce(&self, address: &str) -> Result<u64, Box<dyn Error + Send + Sync>> {
        match self.rpc_call::<String>("starknet_getNonce", json!(["latest", address])).await {
            Ok(hex) => parse_felt(&hex).map_err(|e| -> Box<dyn Error + Send + Sync> { e.into() })?.to_string().parse::<u64>().map_err(Into::into),
            Err(error) if is_contract_not_found(&error.to_string()) => Ok(0),
            Err(error) => Err(error),
        }
    }

    pub async fn get_account_class_hash(&self, address: &str) -> Result<Option<String>, Box<dyn Error + Send + Sync>> {
        match self.rpc_call::<String>("starknet_getClassHashAt", json!(["latest", address])).await {
            Ok(hash) => Ok(Some(hash)),
            Err(error) if is_contract_not_found(&error.to_string()) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn call_contract(&self, contract_address: &str, selector: &str, calldata: Vec<String>) -> Result<Vec<String>, Box<dyn Error + Send + Sync>> {
        let req = StarknetFunctionCall {
            contract_address: contract_address.to_string(),
            entry_point_selector: selector.to_string(),
            calldata,
        };
        self.rpc_call("starknet_call", json!([req, "latest"])).await
    }

    pub async fn get_erc20_balance(&self, contract_address: &str, owner: &str) -> Result<BigUint, Box<dyn Error + Send + Sync>> {
        let owner_norm = StarknetAddress::try_parse(owner).ok_or("invalid starknet owner address")?.encode();
        let felts = self.call_contract(contract_address, BALANCE_OF_SELECTOR, vec![owner_norm]).await?;
        parse_u256_felts(&felts)
    }

    pub async fn get_token_metadata(&self, contract_address: &str) -> Result<(String, String, u32), Box<dyn Error + Send + Sync>> {
        let (name_res, symbol_res, decimals_res) = tokio::try_join!(
            self.call_contract(contract_address, NAME_SELECTOR, vec![]),
            self.call_contract(contract_address, SYMBOL_SELECTOR, vec![]),
            self.call_contract(contract_address, DECIMALS_SELECTOR, vec![]),
        )?;
        let name = decode_cairo_string(&name_res).unwrap_or_else(|| "Unknown".to_string());
        let symbol = decode_cairo_string(&symbol_res).unwrap_or_else(|| "TOKEN".to_string());
        let decimals = decimals_res.first().and_then(|v| parse_felt(v).ok()).and_then(|f| f.to_string().parse::<u32>().ok()).unwrap_or(18);
        Ok((name, symbol, decimals))
    }

    pub async fn get_transfer_events(&self, token_contract: &str, address: &str, limit: usize) -> Result<Vec<StarknetEmittedEvent>, Box<dyn Error + Send + Sync>> {
        let latest_block = self.block_number().await?;
        let from_block = latest_block.saturating_sub(EVENT_SCAN_WINDOW_BLOCKS);
        let addr = StarknetAddress::try_parse(address).ok_or("invalid starknet address")?;
        let key_addr = format!("{:#x}", addr.felt());

        let outbound_filter = StarknetEventsFilter {
            from_block: StarknetBlockId::Number { block_number: from_block },
            to_block: StarknetBlockId::Tag("latest".to_string()),
            address: token_contract.to_string(),
            keys: vec![vec![TRANSFER_EVENT_KEY.to_string()], vec![key_addr.clone()]],
            chunk_size: (limit.max(10) as u64).min(100),
        };
        let inbound_filter = StarknetEventsFilter {
            from_block: StarknetBlockId::Number { block_number: from_block },
            to_block: StarknetBlockId::Tag("latest".to_string()),
            address: token_contract.to_string(),
            keys: vec![vec![TRANSFER_EVENT_KEY.to_string()], vec![], vec![key_addr]],
            chunk_size: (limit.max(10) as u64).min(100),
        };

        let (outbound, inbound): (StarknetEventsPage, StarknetEventsPage) = tokio::try_join!(self.rpc_call("starknet_getEvents", json!([outbound_filter])), self.rpc_call("starknet_getEvents", json!([inbound_filter])),)?;
        let mut events = outbound.events;
        events.extend(inbound.events);
        events.sort_by_key(|a| std::cmp::Reverse(a.block_number));
        events.truncate(limit);
        Ok(events)
    }

    pub async fn get_transaction_receipt(&self, tx_hash: &str) -> Result<Option<StarknetTxReceipt>, Box<dyn Error + Send + Sync>> {
        match self.rpc_call::<StarknetTxReceipt>("starknet_getTransactionReceipt", json!([tx_hash])).await {
            Ok(receipt) => Ok(Some(receipt)),
            Err(error) if error.to_string().contains("not found") || error.to_string().contains("29") => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn get_transaction_status(&self, tx_hash: &str) -> Result<StarknetTxStatusResponse, Box<dyn Error + Send + Sync>> {
        self.rpc_call("starknet_getTransactionStatus", json!([tx_hash])).await
    }

    pub async fn add_invoke_transaction(&self, invoke: &StarknetBroadcastedInvokeV3) -> Result<String, Box<dyn Error + Send + Sync>> {
        let result: StarknetInvokeOrDeployResult = self.rpc_call("starknet_addInvokeTransaction", json!([invoke])).await?;
        Ok(result.transaction_hash)
    }

    pub async fn add_deploy_account_transaction(&self, deploy: &StarknetBroadcastedDeployAccountV3) -> Result<String, Box<dyn Error + Send + Sync>> {
        let result: StarknetInvokeOrDeployResult = self.rpc_call("starknet_addDeployAccountTransaction", json!([deploy])).await?;
        Ok(result.transaction_hash)
    }
}

fn is_contract_not_found(msg: &str) -> bool {
    msg.contains("Contract not found") || msg.contains("20")
}

pub fn parse_u256_felts(felts: &[String]) -> Result<BigUint, Box<dyn Error + Send + Sync>> {
    let low_felt = felts.first().ok_or("missing u256 low felt")?;
    let low = BigUint::from_bytes_be(&parse_felt(low_felt)?.to_bytes_be());
    let high = match felts.get(1) {
        Some(high_felt) => BigUint::from_bytes_be(&parse_felt(high_felt)?.to_bytes_be()),
        None => BigUint::ZERO,
    };
    Ok(low + (high << 128))
}

fn decode_cairo_string(felts: &[String]) -> Option<String> {
    if felts.is_empty() {
        return None;
    }
    // Single shortstring felt
    if felts.len() == 1 {
        return decode_shortstring_felt(&felts[0]);
    }
    // Cairo ByteArray: [num_full_words, word_0, ..., word_{n-1}, pending_word, pending_word_len]
    let num_words = parse_felt(&felts[0]).ok()?.to_string().parse::<usize>().ok()?;
    if felts.len() >= num_words + 3 {
        let mut bytes = Vec::new();
        for word in &felts[1..=num_words] {
            let b = parse_felt(word).ok()?.to_bytes_be();
            bytes.extend_from_slice(&b[1..]); // 31-byte chunks
        }
        let pending_len = parse_felt(&felts[num_words + 2]).ok()?.to_string().parse::<usize>().ok()?;
        if pending_len <= 31 {
            let pending = parse_felt(&felts[num_words + 1]).ok()?.to_bytes_be();
            bytes.extend_from_slice(&pending[32 - pending_len..]);
        }
        let text = String::from_utf8_lossy(&bytes).trim_matches('\0').trim().to_string();
        if !text.is_empty() {
            return Some(text);
        }
    }
    decode_shortstring_felt(&felts[0])
}

fn decode_shortstring_felt(hex: &str) -> Option<String> {
    let bytes = parse_felt(hex).ok()?.to_bytes_be();
    let trimmed: Vec<u8> = bytes.into_iter().filter(|&b| b != 0).collect();
    String::from_utf8(trimmed).ok().filter(|s| !s.is_empty())
}

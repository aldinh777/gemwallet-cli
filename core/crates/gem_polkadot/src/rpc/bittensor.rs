use std::error::Error;

use async_trait::async_trait;
use chain_traits::{
    ChainAccount, ChainAddressStatus, ChainBalances, ChainBlockTransactions, ChainPerpetual, ChainProvider, ChainSimulation, ChainStaking, ChainState, ChainToken, ChainTraits, ChainTransaction, ChainTransactionBroadcast,
    ChainTransactionLoad, ChainTransactionState, ChainTransactions, TransactionsRequest, TransactionsResult,
};
use gem_client::Client;
use gem_encoding::{decode_hex, encode_hex};
use gem_hash::blake2::blake2b_128;
use gem_jsonrpc::{client::JsonRpcClient, types::ToJsonRpcRequest};
use num_bigint::BigUint;
use primitives::{Address, AssetBalance, Balance, Chain, NodeSyncStatus};
use serde::Deserialize;
use serde_json::{Value, json};
use xxhash_rust::xxh64::xxh64;

use crate::PolkadotAddress;

pub struct BittensorProvider<C: Client + Clone> {
    client: JsonRpcClient<C>,
}

impl<C: Client + Clone> BittensorProvider<C> {
    pub fn new(client: JsonRpcClient<C>) -> Self {
        Self { client }
    }

    async fn request<T: serde::de::DeserializeOwned + Send>(&self, method: &'static str, params: Value) -> Result<T, Box<dyn Error + Send + Sync>> {
        Ok(self.client.request(RpcRequest { method, params }).await?)
    }

    async fn get_balance(&self, address: &str) -> Result<Balance, Box<dyn Error + Send + Sync>> {
        let address = PolkadotAddress::parse_for_chain(address, Chain::Bittensor)?;
        let storage_key = system_account_storage_key(address.as_bytes());
        let encoded: Option<String> = self.request("state_getStorage", json!([storage_key])).await?;
        match encoded {
            Some(encoded) => decode_system_account(&decode_hex(encoded.strip_prefix("0x").unwrap_or(&encoded))?),
            None => Ok(Balance::coin_balance(BigUint::from(0u8))),
        }
    }
}

fn twox128(value: &[u8]) -> [u8; 16] {
    let mut result = [0; 16];
    result[..8].copy_from_slice(&xxh64(value, 0).to_le_bytes());
    result[8..].copy_from_slice(&xxh64(value, 1).to_le_bytes());
    result
}

fn system_account_storage_key(account_id: &[u8]) -> String {
    let mut key = Vec::with_capacity(32 + 16 + account_id.len());
    key.extend_from_slice(&twox128(b"System"));
    key.extend_from_slice(&twox128(b"Account"));
    key.extend_from_slice(&blake2b_128(account_id));
    key.extend_from_slice(account_id);
    format!("0x{}", encode_hex(key))
}

fn decode_system_account(encoded: &[u8]) -> Result<Balance, Box<dyn Error + Send + Sync>> {
    const ACCOUNT_INFO_PREFIX: usize = 16;
    const ACCOUNT_DATA_LENGTH: usize = 40;
    if encoded.len() != ACCOUNT_INFO_PREFIX + ACCOUNT_DATA_LENGTH {
        return Err(format!("unexpected Bittensor System.Account encoding length: {}", encoded.len()).into());
    }
    let free = u64::from_le_bytes(encoded[ACCOUNT_INFO_PREFIX..ACCOUNT_INFO_PREFIX + 8].try_into()?);
    let reserved = u64::from_le_bytes(encoded[ACCOUNT_INFO_PREFIX + 8..ACCOUNT_INFO_PREFIX + 16].try_into()?);
    let misc_frozen = u64::from_le_bytes(encoded[ACCOUNT_INFO_PREFIX + 16..ACCOUNT_INFO_PREFIX + 24].try_into()?);
    let fee_frozen = u64::from_le_bytes(encoded[ACCOUNT_INFO_PREFIX + 24..ACCOUNT_INFO_PREFIX + 32].try_into()?);
    let frozen = misc_frozen.max(fee_frozen);
    let available = free.saturating_sub(frozen);
    Ok(Balance {
        available: BigUint::from(available),
        frozen: BigUint::from(free - available),
        reserved: BigUint::from(reserved),
        ..Balance::coin_balance(BigUint::from(0u8))
    })
}

struct RpcRequest {
    method: &'static str,
    params: Value,
}

impl ToJsonRpcRequest for RpcRequest {
    fn method(&self) -> &'static str {
        self.method
    }

    fn params(&self) -> Value {
        self.params.clone()
    }
}

#[derive(Deserialize)]
struct Header {
    number: String,
}

impl<C: Client + Clone> ChainProvider for BittensorProvider<C> {
    fn get_chain(&self) -> Chain {
        Chain::Bittensor
    }
}

#[async_trait]
impl<C: Client + Clone> ChainState for BittensorProvider<C> {
    async fn get_chain_id(&self) -> Result<Option<String>, Box<dyn Error + Send + Sync>> {
        Ok(Some(self.request("system_chain", json!([])).await?))
    }

    async fn get_block_latest_number(&self) -> Result<u64, Box<dyn Error + Send + Sync>> {
        let header: Header = self.request("chain_getHeader", json!([])).await?;
        let number = header.number.strip_prefix("0x").unwrap_or(&header.number);
        Ok(u64::from_str_radix(number, 16)?)
    }

    async fn get_node_status(&self) -> Result<NodeSyncStatus, Box<dyn Error + Send + Sync>> {
        Ok(NodeSyncStatus::synced(self.get_block_latest_number().await?))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactions for BittensorProvider<C> {
    async fn get_transactions_by_address(&self, _request: TransactionsRequest) -> Result<TransactionsResult, Box<dyn Error + Send + Sync>> {
        Err("Bittensor transaction indexing is not configured".into())
    }
}

#[async_trait]
impl<C: Client + Clone> ChainBalances for BittensorProvider<C> {
    async fn get_balance_coin(&self, address: String) -> Result<AssetBalance, Box<dyn Error + Sync + Send>> {
        Ok(AssetBalance::new_balance(Chain::Bittensor.as_asset_id(), self.get_balance(&address).await?))
    }
}
impl<C: Client + Clone> ChainStaking for BittensorProvider<C> {}
impl<C: Client + Clone> ChainTransactionBroadcast for BittensorProvider<C> {}
impl<C: Client + Clone> ChainTransaction for BittensorProvider<C> {}
impl<C: Client + Clone> ChainBlockTransactions for BittensorProvider<C> {}
impl<C: Client + Clone> ChainTransactionState for BittensorProvider<C> {}
impl<C: Client + Clone> ChainAccount for BittensorProvider<C> {}
impl<C: Client + Clone> ChainPerpetual for BittensorProvider<C> {}
impl<C: Client + Clone> ChainToken for BittensorProvider<C> {}
impl<C: Client + Clone> ChainTransactionLoad for BittensorProvider<C> {}
impl<C: Client + Clone> ChainAddressStatus for BittensorProvider<C> {}
impl<C: Client + Clone> ChainSimulation for BittensorProvider<C> {}
impl<C: Client + Clone> ChainTraits for BittensorProvider<C> {}

#[cfg(test)]
mod tests {
    use super::*;
    use gem_client::testkit::MockClient;
    use num_bigint::BigUint;

    #[tokio::test]
    async fn test_bittensor_reads_chain_and_height_from_json_rpc() {
        let rpc_client = MockClient::new().with_post(|_, body| {
            let request: Value = serde_json::from_slice(body).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "system_chain" => json!("Bittensor"),
                "chain_getHeader" => json!({ "number": "0x10" }),
                method => panic!("unexpected RPC method {method}"),
            };
            Ok(serde_json::to_vec(&json!({"jsonrpc":"2.0", "id":request["id"], "result":result})).unwrap())
        });
        let provider = BittensorProvider::new(JsonRpcClient::new(rpc_client));

        assert_eq!(provider.get_chain(), Chain::Bittensor);
        assert_eq!(provider.get_chain_id().await.unwrap().as_deref(), Some("Bittensor"));
        assert_eq!(provider.get_block_latest_number().await.unwrap(), 16);
    }

    #[test]
    fn test_system_account_storage_key_uses_substrate_map_hashing() {
        let address = PolkadotAddress::try_parse("5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY").unwrap();
        let storage_key = system_account_storage_key(address.as_bytes());
        assert_eq!(
            storage_key,
            "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9de1e86a9a8c739864cf3cc5ec2bea59fd43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d"
        );
    }

    #[test]
    fn test_decode_system_account_balance() {
        let mut encoded = vec![0; 16];
        encoded.extend_from_slice(&1000u64.to_le_bytes());
        encoded.extend_from_slice(&100u64.to_le_bytes());
        encoded.extend_from_slice(&100u64.to_le_bytes());
        encoded.extend_from_slice(&200u64.to_le_bytes());
        encoded.extend_from_slice(&0x8000000000000000u64.to_le_bytes());

        let balance = decode_system_account(&encoded).unwrap();
        assert_eq!(balance.available, BigUint::from(800u32));
        assert_eq!(balance.frozen, BigUint::from(200u32));
        assert_eq!(balance.reserved, BigUint::from(100u32));
    }

    #[tokio::test]
    async fn test_get_bittensor_balance_from_system_account_storage() {
        let expected_storage_key = "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9de1e86a9a8c739864cf3cc5ec2bea59fd43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d";
        let encoded = "0x06000000000000000100000000000000f4010000000000000000000000000000000000000000000000000000000000000000000000000080";
        let rpc_client = MockClient::new().with_post(move |_, body| {
            let request: Value = serde_json::from_slice(body).unwrap();
            assert_eq!(request["method"], "state_getStorage");
            assert_eq!(request["params"][0], expected_storage_key);
            Ok(serde_json::to_vec(&json!({"jsonrpc":"2.0", "id":request["id"], "result":encoded})).unwrap())
        });
        let provider = BittensorProvider::new(JsonRpcClient::new(rpc_client));

        let balance = provider.get_balance_coin("5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY".to_string()).await.unwrap();

        assert_eq!(balance.asset_id, Chain::Bittensor.as_asset_id());
        assert_eq!(balance.balance.available, BigUint::from(500u32));
        assert_eq!(balance.balance.frozen, BigUint::from(0u32));
    }
}

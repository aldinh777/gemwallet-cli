use std::collections::HashMap;
use std::error::Error;
use std::time::Duration;

use async_trait::async_trait;
use chain_traits::{
    ChainAccount, ChainAddressStatus, ChainBalances, ChainBlockTransactions, ChainPerpetual, ChainProvider, ChainRequestClassifier, ChainSimulation, ChainStaking, ChainState, ChainToken, ChainTraits, ChainTransaction,
    ChainTransactionBroadcast, ChainTransactionDecode, ChainTransactionLoad, ChainTransactionState, ChainTransactions, TransactionIdRequest, TransactionsRequest, TransactionsResult,
};
use gem_client::Client;
use num_bigint::BigInt;
use primitives::{
    AssetBalance, BroadcastOptions, Chain, FeeRate, NodeSyncStatus, Transaction, TransactionFee, TransactionInputType, TransactionLoadData, TransactionLoadInput, TransactionLoadMetadata, TransactionPreloadInput, TransactionStateRequest,
    TransactionUpdate,
};

use crate::client::{IcpClient, parse_read_state_transfer_status};
use crate::mapper::{default_fee_rates, map_balance, map_transaction_entry, map_transaction_state};
use crate::model::{ICP_FEE_E8S, IcpSignedBundle};

pub struct BroadcastProvider;

impl ChainRequestClassifier for BroadcastProvider {}

impl ChainTransactionDecode for BroadcastProvider {
    fn decode_transaction_broadcast(&self, request: &[u8], response: &str) -> Result<String, Box<dyn Error + Sync + Send>> {
        let trimmed = response.trim().trim_matches('"');
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
        if let Ok(bundle) = serde_json::from_slice::<IcpSignedBundle>(request) {
            return Ok(bundle.request_id);
        }
        Err("Empty Internet Computer broadcast response".into())
    }
}

impl<C: Client + Clone> ChainProvider for IcpClient<C> {
    fn get_chain(&self) -> Chain {
        Chain::InternetComputer
    }
}

#[async_trait]
impl<C: Client + Clone> ChainBalances for IcpClient<C> {
    async fn get_balance_coin(&self, address: String) -> Result<AssetBalance, Box<dyn Error + Sync + Send>> {
        let balance = self.get_balance(&address).await?;
        Ok(map_balance(balance))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainState for IcpClient<C> {
    async fn get_chain_id(&self) -> Result<Option<String>, Box<dyn Error + Sync + Send>> {
        self.ledger_network().await
    }

    async fn get_node_status(&self) -> Result<NodeSyncStatus, Box<dyn Error + Sync + Send>> {
        let status = self.network_status().await?;
        let current = status.current_block_identifier.index;
        let target = status.sync_status.as_ref().and_then(|s| s.target_index).unwrap_or(current);
        let in_sync = status.sync_status.as_ref().and_then(|s| s.synced).unwrap_or(current >= target);
        Ok(NodeSyncStatus::new(in_sync, Some(current), Some(target)))
    }

    async fn get_block_latest_number(&self) -> Result<u64, Box<dyn Error + Sync + Send>> {
        let status = self.network_status().await?;
        Ok(status.current_block_identifier.index)
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactionLoad for IcpClient<C> {
    async fn get_transaction_preload(&self, _input: TransactionPreloadInput) -> Result<TransactionLoadMetadata, Box<dyn Error + Sync + Send>> {
        let status = self.network_status().await?;
        Ok(TransactionLoadMetadata::InternetComputer {
            created_at_nanos: status.current_block_timestamp.saturating_mul(1_000_000),
        })
    }

    async fn get_transaction_load(&self, input: TransactionLoadInput) -> Result<TransactionLoadData, Box<dyn Error + Sync + Send>> {
        let fee = TransactionFee {
            fee: BigInt::from(if input.input_type.get_generic_data().is_ok() { 0 } else { ICP_FEE_E8S }),
            gas_price_type: input.gas_price.clone(),
            gas_limit: BigInt::from(1),
            options: HashMap::new(),
            fee_asset: Chain::InternetComputer.as_asset_id(),
        };
        Ok(TransactionLoadData { fee, metadata: input.metadata })
    }

    async fn get_transaction_fee_rates(&self, _input_type: TransactionInputType) -> Result<Vec<FeeRate>, Box<dyn Error + Sync + Send>> {
        Ok(default_fee_rates())
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransaction for IcpClient<C> {
    async fn get_transaction_by_hash(&self, request: TransactionIdRequest) -> Result<Option<Transaction>, Box<dyn Error + Sync + Send>> {
        let entry = self.search_transaction_by_hash(&request.hash).await?;
        Ok(entry.and_then(map_transaction_entry))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactions for IcpClient<C> {
    async fn get_transactions_by_address(&self, request: TransactionsRequest) -> Result<TransactionsResult, Box<dyn Error + Sync + Send>> {
        let entries = self.search_transactions_by_account(&request.address, Some(request.limit)).await?;
        Ok(TransactionsResult::Transactions(entries.into_iter().filter_map(map_transaction_entry).collect()))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactionState for IcpClient<C> {
    async fn get_transaction_status(&self, request: TransactionStateRequest) -> Result<TransactionUpdate, Box<dyn Error + Sync + Send>> {
        let entry = self.search_transaction_by_hash(&request.id).await?;
        Ok(TransactionUpdate::new_state(map_transaction_state(entry.as_ref())))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactionBroadcast for IcpClient<C> {
    async fn transaction_broadcast(&self, data: String, _options: BroadcastOptions) -> Result<String, Box<dyn Error + Sync + Send>> {
        let bundle: IcpSignedBundle = serde_json::from_str(&data)?;
        self.submit_call(bundle.canister.as_deref(), &bundle.call_envelope_hex).await?;
        if bundle.canister.is_some() {
            return Ok(bundle.request_id);
        }

        for _ in 0..8 {
            tokio::time::sleep(Duration::from_millis(600)).await;
            let Ok(cert_bytes) = self.read_state(&bundle.read_state_envelope_hex).await else {
                continue;
            };
            match parse_read_state_transfer_status(&cert_bytes, &bundle.request_id) {
                Ok(Some(Ok(block_height))) => {
                    if let Ok(Some(block)) = self.get_block(block_height).await
                        && let Some(tx) = block.transactions.first()
                        && !tx.transaction_identifier.hash.is_empty()
                    {
                        return Ok(tx.transaction_identifier.hash.clone());
                    }
                    return Ok(bundle.request_id);
                }
                Ok(Some(Err(err))) => return Err(err.into()),
                Ok(None) => {}
                Err(_) => {}
            }
        }

        Ok(bundle.request_id)
    }
}

#[async_trait]
impl<C: Client + Clone> ChainBlockTransactions for IcpClient<C> {}
impl<C: Client + Clone> ChainToken for IcpClient<C> {}
impl<C: Client + Clone> ChainAccount for IcpClient<C> {}
impl<C: Client + Clone> ChainStaking for IcpClient<C> {}
impl<C: Client + Clone> ChainPerpetual for IcpClient<C> {}
impl<C: Client + Clone> ChainAddressStatus for IcpClient<C> {}
impl<C: Client + Clone> ChainSimulation for IcpClient<C> {}
impl<C: Client + Clone> ChainTraits for IcpClient<C> {}

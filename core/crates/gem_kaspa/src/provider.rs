use std::collections::HashMap;
use std::error::Error;

use async_trait::async_trait;
use chain_traits::{
    ChainAccount, ChainAddressStatus, ChainBalances, ChainBlockTransactions, ChainPerpetual, ChainProvider, ChainRequestClassifier, ChainSimulation, ChainStaking, ChainState, ChainToken, ChainTraits, ChainTransaction,
    ChainTransactionBroadcast, ChainTransactionDecode, ChainTransactionLoad, ChainTransactionState, ChainTransactions, TransactionFeeOperation, TransactionIdRequest, TransactionsRequest, TransactionsResult,
};
use gem_client::Client;
use num_bigint::BigInt;
use num_traits::ToPrimitive;
use primitives::{
    AssetBalance, BroadcastOptions, Chain, FeeRate, NodeSyncStatus, Transaction, TransactionFee, TransactionInputType, TransactionLoadData, TransactionLoadInput, TransactionLoadMetadata, TransactionPreloadInput, TransactionStateRequest,
    TransactionUpdate, UTXO,
};

use crate::KaspaAddress;
use crate::client::KaspaClient;
use crate::mapper::{KASPA_ESTIMATED_DEFAULT_MASS, map_balance, map_fee_rates, map_transaction, map_transactions, map_utxos};
use crate::model::KaspaSubmitTransactionResponse;
use crate::planner::plan_kaspa_transfer;

pub struct BroadcastProvider;

impl ChainRequestClassifier for BroadcastProvider {}

impl ChainTransactionDecode for BroadcastProvider {
    fn decode_transaction_broadcast(&self, _request: &[u8], response: &str) -> Result<String, Box<dyn Error + Sync + Send>> {
        let parsed: KaspaSubmitTransactionResponse = serde_json::from_str(response)?;
        if let Some(error) = parsed.error.filter(|e| !e.is_empty()) {
            return Err(error.into());
        }
        parsed.transaction_id.ok_or_else(|| "Kaspa broadcast response missing transactionId".into())
    }
}

impl<C: Client> ChainProvider for KaspaClient<C> {
    fn get_chain(&self) -> Chain {
        Chain::Kaspa
    }
}

#[async_trait]
impl<C: Client> ChainBalances for KaspaClient<C> {
    async fn get_balance_coin(&self, address: String) -> Result<AssetBalance, Box<dyn Error + Sync + Send>> {
        let info = self.get_balance(&address).await?;
        Ok(map_balance(&info))
    }
}

#[async_trait]
impl<C: Client> ChainState for KaspaClient<C> {
    async fn get_chain_id(&self) -> Result<Option<String>, Box<dyn Error + Sync + Send>> {
        let info = self.get_blockdag_info().await?;
        Ok(Some(info.network_name))
    }

    async fn get_node_status(&self) -> Result<NodeSyncStatus, Box<dyn Error + Sync + Send>> {
        let latest = self.get_block_latest_number().await?;
        Ok(NodeSyncStatus::new(true, Some(latest), Some(latest)))
    }

    async fn get_block_latest_number(&self) -> Result<u64, Box<dyn Error + Sync + Send>> {
        let info = self.get_blockdag_info().await?;
        Ok(info.block_count.parse::<u64>()?)
    }
}

#[async_trait]
impl<C: Client> ChainTransactionLoad for KaspaClient<C> {
    fn transaction_fee_estimate_units(&self, _operation: TransactionFeeOperation) -> Option<u64> {
        Some(KASPA_ESTIMATED_DEFAULT_MASS)
    }

    async fn get_transaction_preload(&self, input: TransactionPreloadInput) -> Result<TransactionLoadMetadata, Box<dyn Error + Sync + Send>> {
        let utxos = self.get_utxos(&input.sender_address).await?;
        Ok(TransactionLoadMetadata::Bitcoin {
            utxos: map_utxos(utxos, &input.sender_address),
        })
    }

    async fn get_transaction_load(&self, input: TransactionLoadInput) -> Result<TransactionLoadData, Box<dyn Error + Sync + Send>> {
        let utxos = input.metadata.get_utxos()?;
        let feerate = input.gas_price.gas_price().to_u64().unwrap_or(1).max(1);
        let amount = input.value.to_u64().ok_or("Kaspa transfer value overflow")?;
        let recipient = KaspaAddress::try_parse(&input.destination_address).ok_or("Invalid Kaspa recipient address")?;
        let plan = plan_kaspa_transfer(&utxos, amount, feerate, input.is_max_value, recipient.script_public_key().len())?;

        let fee = TransactionFee {
            fee: BigInt::from(plan.fee),
            gas_price_type: input.gas_price.clone(),
            gas_limit: BigInt::from(1u64),
            options: HashMap::new(),
            fee_asset: Chain::Kaspa.as_asset_id(),
        };
        Ok(TransactionLoadData { fee, metadata: input.metadata })
    }

    async fn get_transaction_fee_rates(&self, _input_type: TransactionInputType) -> Result<Vec<FeeRate>, Box<dyn Error + Sync + Send>> {
        let estimate = self.get_fee_estimate().await?;
        Ok(map_fee_rates(&estimate))
    }

    async fn get_utxos(&self, address: String) -> Result<Vec<UTXO>, Box<dyn Error + Sync + Send>> {
        let utxos = KaspaClient::get_utxos(self, &address).await?;
        Ok(map_utxos(utxos, &address))
    }
}

#[async_trait]
impl<C: Client> ChainBlockTransactions for KaspaClient<C> {}

#[async_trait]
impl<C: Client> ChainTransaction for KaspaClient<C> {
    async fn get_transaction_by_hash(&self, request: TransactionIdRequest) -> Result<Option<Transaction>, Box<dyn Error + Sync + Send>> {
        let Some(tx) = self.get_transaction(&request.hash).await? else {
            return Ok(None);
        };
        Ok(map_transaction(tx))
    }
}

#[async_trait]
impl<C: Client> ChainTransactions for KaspaClient<C> {
    async fn get_transactions_by_address(&self, request: TransactionsRequest) -> Result<TransactionsResult, Box<dyn Error + Sync + Send>> {
        let txs = self.get_address_transactions(&request.address, request.limit).await?;
        Ok(TransactionsResult::Transactions(map_transactions(txs)))
    }
}

#[async_trait]
impl<C: Client> ChainTransactionState for KaspaClient<C> {
    async fn get_transaction_status(&self, request: TransactionStateRequest) -> Result<TransactionUpdate, Box<dyn Error + Sync + Send>> {
        match self.get_transaction(&request.id).await? {
            Some(tx) => {
                let state = if tx.is_accepted == Some(true) {
                    primitives::TransactionState::Confirmed
                } else {
                    primitives::TransactionState::Pending
                };
                Ok(TransactionUpdate::new_state(state))
            }
            None => Ok(TransactionUpdate::new_state(primitives::TransactionState::Pending)),
        }
    }
}

#[async_trait]
impl<C: Client> ChainTransactionBroadcast for KaspaClient<C> {
    async fn transaction_broadcast(&self, data: String, _options: BroadcastOptions) -> Result<String, Box<dyn Error + Sync + Send>> {
        self.submit_transaction(&data).await
    }
}

impl<C: Client> ChainAccount for KaspaClient<C> {}
impl<C: Client> ChainStaking for KaspaClient<C> {}
impl<C: Client> ChainPerpetual for KaspaClient<C> {}
impl<C: Client> ChainAddressStatus for KaspaClient<C> {}
impl<C: Client> ChainToken for KaspaClient<C> {}
impl<C: Client> ChainSimulation for KaspaClient<C> {}
impl<C: Client> ChainTraits for KaspaClient<C> {}

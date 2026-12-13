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
    AccountDataType, Asset, AssetBalance, AssetType, BroadcastOptions, Chain, FeeRate, NodeSyncStatus, Transaction, TransactionFee, TransactionInputType, TransactionLoadData, TransactionLoadInput, TransactionLoadMetadata,
    TransactionPreloadInput, TransactionStateRequest, TransactionUpdate,
};

use crate::address::{OKX_IMPLEMENTATION_CLASS_HASH, SN_MAIN_CHAIN_ID, STRK_TOKEN_CONTRACT, StarknetAccountType, StarknetAddress, format_felt_compact, parse_felt};
use crate::client::StarknetClient;
use crate::mapper::{
    DEPLOY_L1_DATA_GAS_BOUND, DEPLOY_L2_GAS_BOUND, INVOKE_L1_DATA_GAS_BOUND, INVOKE_L2_GAS_BOUND, compute_tx_fee_fri, estimate_block_fee_rates, map_balance, map_events_to_transactions, map_receipt_fee, map_transaction_state,
};
use crate::model::StarknetSignedBundle;

const OKX_GET_IMPLEMENTATION_SELECTOR: &str = "0x21691762da057c1b71f851f9b709e0c143628acf6e0cbc9735411a65663d747";

pub struct BroadcastProvider;

impl ChainRequestClassifier for BroadcastProvider {}

impl ChainTransactionDecode for BroadcastProvider {
    fn decode_transaction_broadcast(&self, _request: &[u8], response: &str) -> Result<String, Box<dyn Error + Sync + Send>> {
        let parsed: serde_json::Value = serde_json::from_str(response)?;
        if let Some(hash) = parsed.get("result").and_then(|r| r.get("transaction_hash")).and_then(|v| v.as_str()) {
            return Ok(hash.to_string());
        }
        Err("Starknet broadcast response missing transaction_hash".into())
    }
}

impl<C: Client + Clone> ChainProvider for StarknetClient<C> {
    fn get_chain(&self) -> Chain {
        Chain::Starknet
    }
}

#[async_trait]
impl<C: Client + Clone> ChainBalances for StarknetClient<C> {
    async fn get_balance_coin(&self, address: String) -> Result<AssetBalance, Box<dyn Error + Sync + Send>> {
        let amount = self.get_erc20_balance(STRK_TOKEN_CONTRACT, &address).await?;
        Ok(map_balance(amount, None))
    }

    async fn get_balance_tokens(&self, address: String, token_ids: Vec<String>) -> Result<Vec<AssetBalance>, Box<dyn Error + Send + Sync>> {
        let mut results = Vec::with_capacity(token_ids.len());
        for token_id in token_ids {
            let amount = self.get_erc20_balance(&token_id, &address).await?;
            results.push(map_balance(amount, Some(token_id)));
        }
        Ok(results)
    }
}

#[async_trait]
impl<C: Client + Clone> ChainToken for StarknetClient<C> {
    async fn get_token_data(&self, token_id: String) -> Result<Asset, Box<dyn Error + Sync + Send>> {
        let normalized = StarknetAddress::try_parse(&token_id).ok_or("invalid starknet token address")?.encode();
        let (name, symbol, decimals) = self.get_token_metadata(&normalized).await?;
        Ok(Asset::new(primitives::AssetId::from_token(Chain::Starknet, &normalized), name, symbol, decimals, AssetType::TOKEN))
    }

    fn get_is_token_address(&self, token_id: &str) -> bool {
        StarknetAddress::is_valid(token_id)
    }
}

#[async_trait]
impl<C: Client + Clone> ChainState for StarknetClient<C> {
    async fn get_chain_id(&self) -> Result<Option<String>, Box<dyn Error + Sync + Send>> {
        let id = self.chain_id().await?;
        Ok(Some(id))
    }

    async fn get_node_status(&self) -> Result<NodeSyncStatus, Box<dyn Error + Sync + Send>> {
        let latest = self.block_number().await?;
        Ok(NodeSyncStatus::new(true, Some(latest), Some(latest)))
    }

    async fn get_block_latest_number(&self) -> Result<u64, Box<dyn Error + Sync + Send>> {
        self.block_number().await
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactionLoad for StarknetClient<C> {
    async fn get_transaction_preload(&self, input: TransactionPreloadInput) -> Result<TransactionLoadMetadata, Box<dyn Error + Sync + Send>> {
        let address = StarknetAddress::try_parse(&input.sender_address).ok_or("invalid starknet sender address")?;
        let account_type = input
            .references
            .first()
            .map(|key| {
                let public_key = parse_felt(key)?;
                StarknetAccountType::for_address(public_key, &address).ok_or_else(|| "Starknet sender address does not match its public key".to_string())
            })
            .transpose()?;
        let sender = address.encode();
        let (nonce, deployed_class, block) = tokio::try_join!(self.get_nonce(&sender), self.get_account_class_hash(&sender), self.get_latest_block_with_tx_hashes())?;
        let is_deployed = deployed_class.is_some();
        let class_hash = match deployed_class {
            Some(hash) => {
                if let Some(kind) = account_type
                    && parse_felt(&hash)? != kind.deployed_class_hash()
                {
                    return Err("Unsupported deployed Starknet account class".into());
                }
                if account_type == Some(StarknetAccountType::Okx) {
                    let implementation = self.call_contract(&sender, OKX_GET_IMPLEMENTATION_SELECTOR, vec![]).await?;
                    if !matches!(implementation.as_slice(), [hash] if parse_felt(hash)? == parse_felt(OKX_IMPLEMENTATION_CLASS_HASH)?) {
                        return Err("Unsupported deployed OKX account implementation".into());
                    }
                }
                hash
            }
            None => format_felt_compact(&account_type.unwrap_or(StarknetAccountType::OpenZeppelin).class_hash()),
        };
        let l1_gas_price = block.l1_gas_price.price_in_fri;
        let l2_gas_price = block.l2_gas_price.map(|p| p.price_in_fri).unwrap_or_else(|| "0x2540be400".to_string());
        let l1_data_gas_price = block.l1_data_gas_price.map(|p| p.price_in_fri).unwrap_or_else(|| "0x2540be400".to_string());

        Ok(TransactionLoadMetadata::Starknet {
            nonce,
            chain_id: SN_MAIN_CHAIN_ID.to_string(),
            is_deployed,
            class_hash,
            l1_gas_price,
            l2_gas_price,
            l1_data_gas_price,
        })
    }

    async fn get_transaction_load(&self, input: TransactionLoadInput) -> Result<TransactionLoadData, Box<dyn Error + Sync + Send>> {
        let is_deployed = match &input.metadata {
            TransactionLoadMetadata::Starknet { is_deployed, .. } => *is_deployed,
            _ => true,
        };
        let is_activate = matches!(input.input_type, TransactionInputType::Account { account_type: AccountDataType::Activate, .. });
        if is_activate && is_deployed {
            return Err("Starknet account is already deployed".into());
        }

        let mut total_fee = input.gas_price.gas_price();
        let gas_limit = if is_activate {
            DEPLOY_L2_GAS_BOUND + DEPLOY_L1_DATA_GAS_BOUND
        } else {
            if !is_deployed {
                let block = self.get_latest_block_with_tx_hashes().await?;
                let deploy_fee = compute_tx_fee_fri(&block, DEPLOY_L2_GAS_BOUND, DEPLOY_L1_DATA_GAS_BOUND, 150, 100);
                total_fee += BigInt::from(deploy_fee);
            }
            INVOKE_L2_GAS_BOUND + INVOKE_L1_DATA_GAS_BOUND
        };

        let fee = TransactionFee {
            fee: total_fee,
            gas_price_type: input.gas_price.clone(),
            gas_limit: BigInt::from(gas_limit),
            options: HashMap::new(),
            fee_asset: Chain::Starknet.as_asset_id(),
        };
        Ok(TransactionLoadData { fee, metadata: input.metadata })
    }

    async fn get_transaction_fee_rates(&self, input_type: TransactionInputType) -> Result<Vec<FeeRate>, Box<dyn Error + Sync + Send>> {
        let is_activate = matches!(input_type, TransactionInputType::Account { account_type: AccountDataType::Activate, .. });
        let block = self.get_latest_block_with_tx_hashes().await?;
        Ok(estimate_block_fee_rates(&block, is_activate))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainBlockTransactions for StarknetClient<C> {}

#[async_trait]
impl<C: Client + Clone> ChainTransaction for StarknetClient<C> {
    async fn get_transaction_by_hash(&self, request: TransactionIdRequest) -> Result<Option<Transaction>, Box<dyn Error + Sync + Send>> {
        let Some(receipt) = self.get_transaction_receipt(&request.hash).await? else {
            return Ok(None);
        };
        let state = match receipt.execution_status.as_deref() {
            Some("REVERTED") => primitives::TransactionState::Reverted,
            Some("SUCCEEDED") => primitives::TransactionState::Confirmed,
            _ => primitives::TransactionState::Pending,
        };
        let fee = map_receipt_fee(&receipt);
        let asset_id = Chain::Starknet.as_asset_id();
        Ok(Some(Transaction::new(
            receipt.transaction_hash,
            asset_id.clone(),
            String::new(),
            String::new(),
            None,
            primitives::TransactionType::Transfer,
            state,
            fee,
            asset_id,
            Default::default(),
            None,
            None,
            primitives::DateTime::now(),
        )))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactions for StarknetClient<C> {
    async fn get_transactions_by_address(&self, request: TransactionsRequest) -> Result<TransactionsResult, Box<dyn Error + Sync + Send>> {
        let events = self.get_transfer_events(STRK_TOKEN_CONTRACT, &request.address, request.limit).await?;
        Ok(TransactionsResult::Transactions(map_events_to_transactions(events)))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactionState for StarknetClient<C> {
    async fn get_transaction_status(&self, request: TransactionStateRequest) -> Result<TransactionUpdate, Box<dyn Error + Sync + Send>> {
        let status = StarknetClient::get_transaction_status(self, &request.id).await?;
        Ok(TransactionUpdate::new_state(map_transaction_state(&status)))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactionBroadcast for StarknetClient<C> {
    async fn transaction_broadcast(&self, data: String, _options: BroadcastOptions) -> Result<String, Box<dyn Error + Sync + Send>> {
        let bundle: StarknetSignedBundle = serde_json::from_str(&data)?;
        if let Some(deploy) = bundle.deploy_account {
            let deploy_hash = self.add_deploy_account_transaction(&deploy).await?;
            let Some(invoke) = bundle.invoke else {
                return Ok(deploy_hash);
            };
            // Wait briefly for sequencer acceptance before submitting nonce=1 invoke.
            for _ in 0..15 {
                tokio::time::sleep(Duration::from_millis(1_000)).await;
                if let Ok(status) = StarknetClient::get_transaction_status(self, &deploy_hash).await {
                    match (status.finality_status.as_deref(), status.execution_status.as_deref()) {
                        (Some("REJECTED"), _) | (_, Some("REVERTED")) => {
                            return Err(format!("Starknet account deploy failed ({deploy_hash}): {:?}", status.failure_reason).into());
                        }
                        (Some("ACCEPTED_ON_L2" | "ACCEPTED_ON_L1"), _) => break,
                        _ => {}
                    }
                }
            }
            return self.add_invoke_transaction(&invoke).await;
        }
        let invoke = bundle.invoke.ok_or("Starknet bundle missing both deploy_account and invoke")?;
        let invoke_hash = self.add_invoke_transaction(&invoke).await?;
        Ok(invoke_hash)
    }
}

impl<C: Client + Clone> ChainAccount for StarknetClient<C> {}
impl<C: Client + Clone> ChainStaking for StarknetClient<C> {}
impl<C: Client + Clone> ChainPerpetual for StarknetClient<C> {}
impl<C: Client + Clone> ChainAddressStatus for StarknetClient<C> {}
impl<C: Client + Clone> ChainSimulation for StarknetClient<C> {}
impl<C: Client + Clone> ChainTraits for StarknetClient<C> {}

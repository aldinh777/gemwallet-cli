use std::error::Error;

use async_trait::async_trait;
use chain_traits::{
    AccountOutput, ChainAccount, ChainAddressStatus, ChainBalances, ChainBlockTransactions, ChainPerpetual, ChainProvider, ChainSimulation, ChainStaking, ChainState, ChainToken, ChainTraits, ChainTransaction, ChainTransactionBroadcast,
    ChainTransactionLoad, ChainTransactionState, ChainTransactions, TransactionFeeOperation, TransactionIdRequest, TransactionsRequest, TransactionsResult,
};
use gem_bitcoin::{SEGWIT_TRANSACTION_VBYTES, signer::estimate_transaction_fee};
use gem_client::Client;
use primitives::{
    AssetBalance, BitcoinChain, BroadcastOptions, Chain, FeeRate, NodeSyncStatus, Transaction, TransactionInputType, TransactionLoadData, TransactionLoadInput, TransactionLoadMetadata, TransactionPreloadInput, TransactionStateRequest,
    TransactionUpdate, UTXO,
};

use crate::client::BitcoinBlake2bClient;
use crate::mapper::{map_account_outputs, map_balance, map_fee_rates, map_transaction, map_transaction_status, map_transactions, map_utxos};

impl<C: Client> ChainProvider for BitcoinBlake2bClient<C> {
    fn get_chain(&self) -> Chain {
        Chain::BitcoinBlake2b
    }
}

#[async_trait]
impl<C: Client> ChainBalances for BitcoinBlake2bClient<C> {
    async fn get_balance_coin(&self, address: String) -> Result<AssetBalance, Box<dyn Error + Sync + Send>> {
        let info = self.get_address(&address).await?;
        Ok(map_balance(&info))
    }
}

#[async_trait]
impl<C: Client> ChainState for BitcoinBlake2bClient<C> {
    async fn get_chain_id(&self) -> Result<Option<String>, Box<dyn Error + Sync + Send>> {
        let blocks = self.get_latest_blocks().await?;
        if blocks.is_empty() {
            return Err("No blocks returned by Mempool node".into());
        }
        Ok(Some(Chain::BitcoinBlake2b.network_id().to_string()))
    }

    async fn get_node_status(&self) -> Result<NodeSyncStatus, Box<dyn Error + Sync + Send>> {
        let height = self.get_tip_height().await?;
        Ok(NodeSyncStatus::new(true, Some(height), Some(height)))
    }

    async fn get_block_latest_number(&self) -> Result<u64, Box<dyn Error + Sync + Send>> {
        self.get_tip_height().await
    }
}

#[async_trait]
impl<C: Client> ChainTransactionLoad for BitcoinBlake2bClient<C> {
    fn transaction_fee_estimate_units(&self, _operation: TransactionFeeOperation) -> Option<u64> {
        Some(SEGWIT_TRANSACTION_VBYTES)
    }

    async fn get_transaction_preload(&self, input: TransactionPreloadInput) -> Result<TransactionLoadMetadata, Box<dyn Error + Sync + Send>> {
        let utxos = self.get_utxos(&input.sender_address).await?;
        Ok(TransactionLoadMetadata::Bitcoin {
            payments: vec![],
            utxos: map_utxos(utxos, input.sender_address),
        })
    }

    async fn get_transaction_load(&self, input: TransactionLoadInput) -> Result<TransactionLoadData, Box<dyn Error + Sync + Send>> {
        let fee = estimate_transaction_fee(BitcoinChain::BitcoinBlake2b, &input)?;
        Ok(TransactionLoadData { fee, metadata: input.metadata })
    }

    async fn get_transaction_fee_rates(&self, _input_type: TransactionInputType) -> Result<Vec<FeeRate>, Box<dyn Error + Sync + Send>> {
        let fees = self.get_recommended_fees().await?;
        Ok(map_fee_rates(&fees))
    }

    async fn get_account_outputs(&self, address: String) -> Result<Vec<AccountOutput>, Box<dyn Error + Sync + Send>> {
        let utxos = BitcoinBlake2bClient::get_utxos(self, &address).await?;
        Ok(map_account_outputs(utxos, address))
    }

    async fn get_utxos(&self, address: String) -> Result<Vec<UTXO>, Box<dyn Error + Sync + Send>> {
        let utxos = BitcoinBlake2bClient::get_utxos(self, &address).await?;
        Ok(map_utxos(utxos, address))
    }
}

#[async_trait]
impl<C: Client> ChainBlockTransactions for BitcoinBlake2bClient<C> {
    async fn get_transactions_by_block(&self, block: u64) -> Result<Vec<Transaction>, Box<dyn Error + Sync + Send>> {
        let blocks = self.get_blocks_from_height(block).await?;
        let Some(target_block) = blocks.into_iter().find(|item| item.height == block) else {
            return Ok(Vec::new());
        };
        let txs = self.get_block_transactions(&target_block.id).await?;
        Ok(map_transactions(txs))
    }
}

#[async_trait]
impl<C: Client> ChainTransaction for BitcoinBlake2bClient<C> {
    async fn get_transaction_by_hash(&self, request: TransactionIdRequest) -> Result<Option<Transaction>, Box<dyn Error + Sync + Send>> {
        let Some(tx) = self.get_transaction(&request.hash).await? else {
            return Ok(None);
        };
        if !tx.status.confirmed {
            return Ok(None);
        }
        Ok(map_transaction(&tx))
    }
}

#[async_trait]
impl<C: Client> ChainTransactions for BitcoinBlake2bClient<C> {
    async fn get_transactions_by_address(&self, request: TransactionsRequest) -> Result<TransactionsResult, Box<dyn Error + Sync + Send>> {
        let mut txs = self.get_address_transactions(&request.address).await?;
        while txs.len() < request.limit {
            let Some(last_confirmed_txid) = txs.iter().rev().find(|tx| tx.status.confirmed).map(|tx| tx.txid.clone()) else {
                break;
            };
            let next_page = self.get_address_transactions_after(&request.address, &last_confirmed_txid).await?;
            if next_page.is_empty() {
                break;
            }
            txs.extend(next_page);
        }
        txs.truncate(request.limit);
        Ok(TransactionsResult::Transactions(map_transactions(txs)))
    }
}

#[async_trait]
impl<C: Client> ChainTransactionState for BitcoinBlake2bClient<C> {
    async fn get_transaction_status(&self, request: TransactionStateRequest) -> Result<TransactionUpdate, Box<dyn Error + Sync + Send>> {
        match self.get_transaction(&request.id).await? {
            Some(tx) => Ok(map_transaction_status(&tx)),
            None => Ok(TransactionUpdate::new_state(primitives::TransactionState::Pending)),
        }
    }
}

#[async_trait]
impl<C: Client> ChainTransactionBroadcast for BitcoinBlake2bClient<C> {
    async fn transaction_broadcast(&self, data: String, _options: BroadcastOptions) -> Result<String, Box<dyn Error + Sync + Send>> {
        self.broadcast_transaction(data).await
    }
}

#[async_trait]
impl<C: Client> ChainAccount for BitcoinBlake2bClient<C> {}
impl<C: Client> ChainStaking for BitcoinBlake2bClient<C> {}
impl<C: Client> ChainPerpetual for BitcoinBlake2bClient<C> {}
impl<C: Client> ChainAddressStatus for BitcoinBlake2bClient<C> {}
impl<C: Client> ChainToken for BitcoinBlake2bClient<C> {}
impl<C: Client> ChainSimulation for BitcoinBlake2bClient<C> {}
impl<C: Client> ChainTraits for BitcoinBlake2bClient<C> {}

#[cfg(test)]
mod tests {
    use super::*;
    use gem_client::{CONTENT_TYPE, ClientError, ContentType, testkit::MockClient};
    use num_bigint::BigUint;

    #[tokio::test]
    async fn test_account_outputs_mark_unconfirmed_deposits() {
        let client = BitcoinBlake2bClient::new(MockClient::new().with_get(|path| {
            assert_eq!(path, "/api/address/bc1qtest/utxo");
            Ok(br#"[{"txid":"abc","vout":1,"value":500,"status":{"confirmed":false}}]"#.to_vec())
        }));
        let outputs = client.get_account_outputs("bc1qtest".into()).await.unwrap();
        assert_eq!(outputs.iter().map(|item| (item.utxo.vout, item.pending)).collect::<Vec<_>>(), vec![(1, true)]);
    }

    #[tokio::test]
    async fn test_get_balance_coin_and_broadcast() {
        let client = BitcoinBlake2bClient::new(
            MockClient::new()
                .with_get(|path| {
                    assert_eq!(path, "/api/address/bc1qtest");
                    Ok(br#"{"address":"bc1qtest","chain_stats":{"funded_txo_sum":200000,"spent_txo_sum":50000},"mempool_stats":{"funded_txo_sum":10000,"spent_txo_sum":0}}"#.to_vec())
                })
                .with_post_with_headers(|path, body, headers| {
                    assert_eq!(path, "/api/tx");
                    assert_eq!(body, b"0200deadbeef");
                    assert_eq!(headers.get(CONTENT_TYPE).map(String::as_str), Some(ContentType::TextPlain.as_str()));
                    Ok(b"abcdef0123456789".to_vec())
                }),
        );

        let bal = client.get_balance_coin("bc1qtest".to_string()).await.unwrap();
        assert_eq!(bal.balance.available, BigUint::from(150_000u64));
        assert_eq!(bal.balance.pending_unconfirmed, BigUint::from(10_000u64));

        let txid = client.transaction_broadcast("0200deadbeef".to_string(), BroadcastOptions::default()).await.unwrap();
        assert_eq!(txid, "abcdef0123456789");
    }

    #[tokio::test]
    async fn test_get_transaction_not_found() {
        let client = BitcoinBlake2bClient::new(MockClient::new().with_get(|_| {
            Err(ClientError::Http {
                status: 404,
                body: b"Transaction not found".to_vec(),
            })
        }));
        assert!(client.get_transaction("missing").await.unwrap().is_none());
    }
}

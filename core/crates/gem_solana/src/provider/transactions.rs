use async_trait::async_trait;
use chain_traits::{ChainBlockTransactions, ChainTransaction, ChainTransactions, TransactionIdRequest, TransactionsRequest, TransactionsResult};
use futures::{StreamExt, TryStreamExt, stream};
use std::{collections::HashSet, error::Error};

use gem_client::Client;
use primitives::Transaction;

use crate::{
    models::SingleTransaction,
    provider::transaction_mapper::{map_block_transactions, map_single_transaction, map_transaction_requests},
    rpc::{SolanaProvider, constants::MISSING_BLOCKS_ERRORS},
};

#[async_trait]
impl<C: Client + Clone> ChainBlockTransactions for SolanaProvider<C> {
    async fn get_transactions_by_block(&self, block: u64) -> Result<Vec<Transaction>, Box<dyn Error + Sync + Send>> {
        match self.get_block_transactions(block).await {
            Ok(block_transactions) => Ok(map_block_transactions(&block_transactions)),
            Err(error) => {
                if MISSING_BLOCKS_ERRORS.contains(&error.code) {
                    return Ok(vec![]);
                }
                Err(Box::new(error))
            }
        }
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransaction for SolanaProvider<C> {
    async fn get_transaction_by_hash(&self, request: TransactionIdRequest) -> Result<Option<Transaction>, Box<dyn Error + Sync + Send>> {
        let transaction: Option<SingleTransaction> = self.get_transaction(&request.hash).await?;
        Ok(transaction.and_then(map_single_transaction))
    }
}

#[async_trait]
impl<C: Client + Clone> ChainTransactions for SolanaProvider<C> {
    async fn get_transactions_by_address(&self, request: TransactionsRequest) -> Result<TransactionsResult, Box<dyn Error + Sync + Send>> {
        let TransactionsRequest { address, asset_id, limit, .. } = request;
        if let Some(mint) = asset_id.and_then(|asset| asset.token_id) {
            let accounts = self.get_token_accounts_by_mint(&address, &mint).await?;
            let accounts = accounts.value.into_iter().filter(|account| account.account.data.parsed.info.mint.as_ref() == Some(&mint)).take(limit);
            let pages: Vec<_> = stream::iter(accounts)
                .map(|account| async move { self.get_signatures_for_address(&account.pubkey, limit).await })
                .buffered(3)
                .try_collect()
                .await?;
            let mut seen = HashSet::new();
            let signatures = pages.into_iter().flatten().filter(|row| seen.insert(row.signature.clone())).take(limit).collect();
            return Ok(map_transaction_requests(signatures));
        }
        Ok(map_transaction_requests(self.get_signatures_for_address(&address, limit).await?))
    }
}

#[cfg(test)]
mod tests {
    use gem_jsonrpc::testkit::mock_jsonrpc_client;
    use primitives::{
        AssetId, Chain,
        testkit::{json_rpc::load_json_rpc_result, signer_mock::TEST_SOLANA_SENDER},
    };
    use serde_json::Value;

    use super::*;
    use crate::{method, rpc::SolanaClient};

    #[tokio::test]
    async fn test_token_history_queries_mint_account() {
        let mint = "9yMP3WUodc5RmuHSmNzFQagA58cjqWr8oQMXvPYnUHtJ";
        let client = mock_jsonrpc_client(move |method, params| match method {
            method::GET_TOKEN_ACCOUNTS_BY_OWNER => {
                assert_eq!(params[0], TEST_SOLANA_SENDER);
                assert_eq!(params[1]["mint"], mint);
                Ok(load_json_rpc_result::<Value>(include_str!("../../testdata/token_accounts_token_program.json")))
            }
            method::GET_SIGNATURES_FOR_ADDRESS => {
                assert_eq!(params[0], "8FfxVzDniioMAEaKtYWd1eF1zdoYCtD9aSPsVdbhmvu");
                Ok(serde_json::from_str(r#"[{"signature":"transfer"}]"#).unwrap())
            }
            _ => panic!("unexpected method"),
        });
        let provider = SolanaProvider::new(SolanaClient::new(client));
        let request = TransactionsRequest {
            asset_id: Some(AssetId::token(Chain::Solana, mint)),
            ..TransactionsRequest::new(TEST_SOLANA_SENDER.into(), 1)
        };
        let result = provider.get_transactions_by_address(request).await.unwrap();
        assert_eq!(result.transaction_requests().unwrap()[0].hash, "transfer");
    }
}

#[cfg(all(test, feature = "chain_integration_tests"))]
mod chain_integration_tests {
    use super::*;
    use crate::provider::testkit::{TEST_TRANSACTION_ID, create_solana_test_client};
    use chain_traits::ChainState;
    use primitives::testkit::signer_mock::TEST_SOLANA_SENDER;

    #[tokio::test]
    async fn test_solana_get_transactions_by_block() {
        let client = create_solana_test_client();

        let latest_block = client.get_block_latest_number().await.unwrap();
        let transactions = client.get_transactions_by_block(latest_block).await.unwrap();

        println!("Latest block: {}, transactions count: {}", latest_block, transactions.len());
        assert!(latest_block > 0);
        assert!(!transactions.is_empty());
    }

    #[tokio::test]
    async fn test_solana_get_transactions_by_address() {
        let client = create_solana_test_client();
        let result = client.get_transactions_by_address(TransactionsRequest::new(TEST_SOLANA_SENDER.to_string(), 100)).await.unwrap();
        let transactions = result.transaction_requests().unwrap();

        println!("Address: {}, transactions count: {}", TEST_SOLANA_SENDER, transactions.len());
        assert!(!transactions.is_empty());
    }

    #[tokio::test]
    async fn test_solana_get_transaction_by_hash() {
        let client = create_solana_test_client();
        let transaction = client
            .get_transaction_by_hash(TransactionIdRequest::new(primitives::Chain::Solana, TEST_TRANSACTION_ID.to_string(), None))
            .await
            .unwrap()
            .unwrap();

        assert_eq!(transaction.hash(), TEST_TRANSACTION_ID);
    }
}

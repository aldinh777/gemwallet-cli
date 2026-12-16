use std::error::Error;

use async_trait::async_trait;
use chain_traits::{
    ChainAccount, ChainAddressStatus, ChainBalances, ChainBlockTransactions, ChainPerpetual, ChainProvider, ChainRequestClassifier, ChainSimulation, ChainStaking, ChainState, ChainToken, ChainTraits, ChainTransaction,
    ChainTransactionBroadcast, ChainTransactionLoad, ChainTransactionState, ChainTransactions, TransactionsRequest, TransactionsResult,
};
use gem_client::Client;
use primitives::Chain;

use super::mainnet_height;

pub struct MoneroClient<C: Client>(pub C);

impl<C: Client> ChainProvider for MoneroClient<C> {
    fn get_chain(&self) -> Chain {
        Chain::Monero
    }
}

#[async_trait]
impl<C: Client> ChainState for MoneroClient<C> {
    async fn get_chain_id(&self) -> Result<Option<String>, Box<dyn Error + Sync + Send>> {
        mainnet_height(&self.0).await?;
        Ok(Some(self.get_chain().network_id().to_owned()))
    }
    async fn get_block_latest_number(&self) -> Result<u64, Box<dyn Error + Sync + Send>> {
        Ok((mainnet_height(&self.0).await? - 1) as u64)
    }
}

#[async_trait]
impl<C: Client> ChainTransactions for MoneroClient<C> {
    async fn get_transactions_by_address(&self, _: TransactionsRequest) -> Result<TransactionsResult, Box<dyn Error + Sync + Send>> {
        Err("Monero history requires a local wallet scan".into())
    }
}

impl<C: Client> ChainTraits for MoneroClient<C> {}
impl<C: Client> ChainRequestClassifier for MoneroClient<C> {}
impl<C: Client> ChainBalances for MoneroClient<C> {}
impl<C: Client> ChainStaking for MoneroClient<C> {}
impl<C: Client> ChainTransactionBroadcast for MoneroClient<C> {}
impl<C: Client> ChainTransaction for MoneroClient<C> {}
impl<C: Client> ChainBlockTransactions for MoneroClient<C> {}
impl<C: Client> ChainTransactionState for MoneroClient<C> {}
impl<C: Client> ChainAccount for MoneroClient<C> {}
impl<C: Client> ChainPerpetual for MoneroClient<C> {}
impl<C: Client> ChainToken for MoneroClient<C> {}
impl<C: Client> ChainTransactionLoad for MoneroClient<C> {}
impl<C: Client> ChainAddressStatus for MoneroClient<C> {}
impl<C: Client> ChainSimulation for MoneroClient<C> {}

#[cfg(test)]
mod tests {
    use super::*;
    use chain_traits::node_check::{NodeCheckRequest, WalletProbe};
    use gem_client::testkit::MockClient;
    use primitives::NodeSyncStatus;
    use std::time::Duration;

    #[tokio::test]
    async fn test_node_health_never_queries_an_address() {
        let client = MoneroClient(MockClient::new().with_post(|path, body| {
            assert_eq!(path, "/json_rpc");
            let request: serde_json::Value = serde_json::from_slice(body).unwrap();
            assert_eq!(request["method"], "get_info");
            assert_eq!(request["params"], serde_json::json!({}));
            Ok(br#"{"id":1,"jsonrpc":"2.0","result":{"mainnet":true,"height":101,"status":"OK"}}"#.to_vec())
        }));
        let request = NodeCheckRequest::Wallet(WalletProbe {
            address: "local".into(),
            transaction_id: None,
        });
        let report = client.check_node(&request, &NodeSyncStatus::in_sync(), Duration::ZERO).await;
        assert!(report.is_healthy());
        assert_eq!(client.get_block_latest_number().await.unwrap(), 100);
        assert!(client.get_balance_coin("local".into()).await.is_err());
        assert!(client.get_transactions_by_address(TransactionsRequest::new("local".into(), 1)).await.is_err());
    }
}

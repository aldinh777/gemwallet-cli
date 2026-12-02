use std::error::Error;

use gem_client::{Client, ClientError, ClientExt};

use crate::models::{EsploraAddress, EsploraBlock, EsploraRecommendedFees, EsploraTransaction, EsploraUtxo};
use crate::target::MempoolTarget;

#[derive(Debug)]
pub struct BitcoinBlake2bClient<C: Client> {
    client: C,
}

impl<C: Client> BitcoinBlake2bClient<C> {
    pub fn new(client: C) -> Self {
        Self { client }
    }

    pub async fn get_tip_height(&self) -> Result<u64, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(MempoolTarget::TipHeight).await?)
    }

    pub async fn get_latest_blocks(&self) -> Result<Vec<EsploraBlock>, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(MempoolTarget::LatestBlocks).await?)
    }

    pub async fn get_blocks_from_height(&self, height: u64) -> Result<Vec<EsploraBlock>, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(MempoolTarget::BlocksFromHeight { height }).await?)
    }

    pub async fn get_block_transactions(&self, hash: &str) -> Result<Vec<EsploraTransaction>, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(MempoolTarget::BlockTransactions { hash: hash.to_string() }).await?)
    }

    pub async fn get_address(&self, address: &str) -> Result<EsploraAddress, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(MempoolTarget::Address { address: address.to_string() }).await?)
    }

    pub async fn get_utxos(&self, address: &str) -> Result<Vec<EsploraUtxo>, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(MempoolTarget::AddressUtxos { address: address.to_string() }).await?)
    }

    pub async fn get_address_transactions(&self, address: &str) -> Result<Vec<EsploraTransaction>, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(MempoolTarget::AddressTransactions { address: address.to_string() }).await?)
    }

    pub async fn get_address_transactions_after(&self, address: &str, last_seen_txid: &str) -> Result<Vec<EsploraTransaction>, Box<dyn Error + Send + Sync>> {
        Ok(self
            .client
            .get(MempoolTarget::AddressTransactionsAfter {
                address: address.to_string(),
                last_seen_txid: last_seen_txid.to_string(),
            })
            .await?)
    }

    pub async fn get_transaction(&self, txid: &str) -> Result<Option<EsploraTransaction>, Box<dyn Error + Send + Sync>> {
        match self.client.get(MempoolTarget::Transaction { txid: txid.to_string() }).await {
            Ok(tx) => Ok(Some(tx)),
            Err(error) if error.status() == Some(404) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn get_recommended_fees(&self) -> Result<EsploraRecommendedFees, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(MempoolTarget::RecommendedFees).await?)
    }

    pub async fn broadcast_transaction(&self, raw_hex: String) -> Result<String, Box<dyn Error + Send + Sync>> {
        match self.client.post_plain(MempoolTarget::BroadcastTransaction, &raw_hex).await {
            Ok(txid) => {
                let txid = txid.trim().to_string();
                if txid.is_empty() { Err("Empty transaction hash".into()) } else { Ok(txid) }
            }
            Err(ClientError::Http { status, body }) => {
                let message = String::from_utf8_lossy(&body).trim().to_string();
                if message.is_empty() { Err(format!("HTTP error: status {status}").into()) } else { Err(message.into()) }
            }
            Err(error) => Err(error.into()),
        }
    }
}

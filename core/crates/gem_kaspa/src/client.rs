use std::error::Error;

use gem_client::{Client, ClientError, ClientExt};

use crate::model::{KaspaBalanceResponse, KaspaBlockDagInfo, KaspaFeeEstimateResponse, KaspaSubmitTransactionRequest, KaspaSubmitTransactionResponse, KaspaTransactionResponse, KaspaUtxoResponse};

#[derive(Debug, Clone)]
pub struct KaspaClient<C: Client> {
    client: C,
}

impl<C: Client> KaspaClient<C> {
    pub fn new(client: C) -> Self {
        Self { client }
    }

    pub async fn get_balance(&self, address: &str) -> Result<KaspaBalanceResponse, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(&format!("/addresses/{address}/balance")).await?)
    }

    pub async fn get_utxos(&self, address: &str) -> Result<Vec<KaspaUtxoResponse>, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get(&format!("/addresses/{address}/utxos")).await?)
    }

    pub async fn get_fee_estimate(&self) -> Result<KaspaFeeEstimateResponse, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get("/info/fee-estimate").await?)
    }

    pub async fn get_blockdag_info(&self) -> Result<KaspaBlockDagInfo, Box<dyn Error + Send + Sync>> {
        Ok(self.client.get("/info/blockdag").await?)
    }

    pub async fn get_transaction(&self, transaction_id: &str) -> Result<Option<KaspaTransactionResponse>, Box<dyn Error + Send + Sync>> {
        let path = format!("/transactions/{transaction_id}?resolve_previous_outpoints=light");
        match self.client.get::<KaspaTransactionResponse>(&path).await {
            Ok(tx) => Ok(Some(tx)),
            Err(ClientError::Http { status: 404, .. }) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn get_address_transactions(&self, address: &str, limit: usize) -> Result<Vec<KaspaTransactionResponse>, Box<dyn Error + Send + Sync>> {
        let path = format!("/addresses/{address}/full-transactions?limit={limit}&resolve_previous_outpoints=light");
        Ok(self.client.get(&path).await?)
    }

    pub async fn submit_transaction(&self, raw_json: &str) -> Result<String, Box<dyn Error + Send + Sync>> {
        let request: KaspaSubmitTransactionRequest = serde_json::from_str(raw_json)?;
        let response: KaspaSubmitTransactionResponse = self.client.post("/transactions", &request).await?;
        if let Some(error) = response.error.filter(|e| !e.is_empty()) {
            return Err(error.into());
        }
        response.transaction_id.ok_or_else(|| "Kaspa submit returned empty transactionId".into())
    }
}

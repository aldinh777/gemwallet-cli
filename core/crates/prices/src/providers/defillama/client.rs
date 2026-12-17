use std::error::Error;

use gem_client::{Client, ClientExt};
use gem_reqwest::ReqwestClient;

use super::model::{PriceChanges, PricesResponse};

pub struct DefiLlamaClient<C = ReqwestClient> {
    client: C,
}

impl<C: Client> DefiLlamaClient<C> {
    pub fn new(client: C) -> Self {
        Self { client }
    }

    pub async fn get_prices(&self, coins: &[String]) -> Result<PricesResponse, Box<dyn Error + Send + Sync>> {
        let path = format!("/prices/current/{}", coins.join(","));
        Ok(self.client.get::<PricesResponse>(&path).await?)
    }

    pub async fn get_historical_prices(&self, coins: &[String], timestamp: i64) -> Result<PricesResponse, Box<dyn Error + Send + Sync>> {
        let path = format!("/prices/historical/{timestamp}/{}", coins.join(","));
        Ok(self.client.get::<PricesResponse>(&path).await?)
    }

    pub async fn get_daily_changes(&self, coins: &[String]) -> Result<PriceChanges, Box<dyn Error + Send + Sync>> {
        let path = format!("/percentage/{}?period=1d", coins.join(","));
        Ok(self.client.get::<PriceChanges>(&path).await?)
    }
}

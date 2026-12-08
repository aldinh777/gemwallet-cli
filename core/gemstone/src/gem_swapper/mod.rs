mod error;
pub use error::SwapperError;
pub use swapper::{
    AssetList as SwapperAssetList, Options as SwapperOptions, ProviderData as SwapperProviderData, ProviderType as SwapperProviderType, Quote as SwapperQuote, QuoteDataInput, QuoteRequest as SwapperQuoteRequest, Route as SwapperRoute,
    SwapperProvider, SwapperProviderMode, SwapperQuoteAsset, SwapperSlippage, SwapperSlippageMode,
};
type Swapper = swapper::swapper::GemSwapper;

use crate::alien::{AlienProvider, AlienRpcProvider, coalescing_provider};
use crate::services::node::GemNodeService;
use primitives::{AssetId, SwapQuoteData};
use std::sync::Arc;

#[derive(Debug)]
pub struct GemSwapper {
    inner: Swapper,
}

impl GemSwapper {
    pub fn new(rpc_provider: Arc<dyn AlienProvider>, nodes: Arc<GemNodeService>) -> Self {
        let rpc_provider = coalescing_provider(rpc_provider);
        Self {
            inner: Swapper::new(Arc::new(AlienRpcProvider::new(rpc_provider, nodes))),
        }
    }
}

#[cfg(test)]
impl GemSwapper {
    pub fn mock(swappers: Vec<Box<dyn swapper::Swapper>>) -> Self {
        Self { inner: Swapper::mock(swappers) }
    }
}

impl GemSwapper {
    pub fn supports_pair(&self, from: &AssetId, to: &AssetId, other_wallet: bool) -> bool {
        self.inner.supports_pair(from, to, other_wallet)
    }

    pub fn supports_other_wallet(&self, provider: SwapperProvider, from: &AssetId, to: &AssetId) -> bool {
        self.inner.supports_other_wallet(provider, from, to)
    }

    pub fn validate_other_wallet_quote(&self, quote: &SwapperQuote) -> Result<(), SwapperError> {
        self.inner.validate_other_wallet_quote(quote)
    }

    pub fn get_providers(&self, request: &SwapperQuoteRequest) -> Result<Vec<SwapperProvider>, SwapperError> {
        Ok(self.inner.get_providers_for_request(request)?.into_iter().map(|provider| provider.id).collect())
    }

    pub async fn get_provider_quote(&self, provider: &SwapperProvider, request: &SwapperQuoteRequest) -> Result<SwapperQuote, SwapperError> {
        self.inner.get_provider_quote(provider, request).await
    }

    pub fn leaves_no_dust(&self, quote: &SwapperQuote) -> bool {
        self.inner.leaves_no_dust(quote)
    }

    pub fn supported_chains_for_from_asset(&self, asset_id: &AssetId) -> SwapperAssetList {
        self.inner.supported_chains_for_from_asset(asset_id)
    }
    pub async fn get_quote_by_provider(&self, provider: &SwapperProvider, request: &SwapperQuoteRequest) -> Result<SwapperQuote, SwapperError> {
        self.inner.get_quote_by_provider(provider, request).await
    }
    pub async fn get_quote_data(&self, quote: &SwapperQuote, data: QuoteDataInput) -> Result<SwapQuoteData, SwapperError> {
        self.inner.get_quote_data(quote, data).await
    }
}

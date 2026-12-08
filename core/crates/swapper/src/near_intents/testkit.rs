use crate::{QuoteRequest, SwapperQuoteAsset, testkit::mock_quote};
use num_bigint::BigUint;
use primitives::asset_constants::{ETHEREUM_USDC_ASSET_ID, HYPERCORE_SPOT_USDC_ASSET_ID};

pub fn mock_hypercore_quote_request() -> QuoteRequest {
    let mut request = mock_quote(SwapperQuoteAsset::from(HYPERCORE_SPOT_USDC_ASSET_ID.clone()), SwapperQuoteAsset::from(ETHEREUM_USDC_ASSET_ID.clone()));
    request.from_asset.decimals = 8;
    request.to_asset.decimals = 6;
    request.wallet_address = "0x85F17Cf997934a597031b2E18a9aB6ebD4B9f6a4".into();
    request.destination_address.clone_from(&request.wallet_address);
    request.value = BigUint::from(10002430590_u64);
    request.options.use_max_amount = true;
    request
}

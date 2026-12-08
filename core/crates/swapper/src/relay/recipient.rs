use alloy_primitives::{Address, B256, U256, hex::decode};
use alloy_sol_types::SolValue;
use num_bigint::BigUint;
use primitives::Chain;
use serde::Deserialize;

use super::{asset::asset_to_currency, chain::RelayChain, contracts::evm_depository, model::RelayQuoteResponse};
use crate::{Quote, SwapperError, fees::subtract_bps};

const NATIVE_DEPOSIT: [u8; 4] = [0x49, 0x29, 0x0c, 0x1c];
const ERC20_DEPOSIT: [u8; 4] = [0xe8, 0x01, 0x79, 0x52];

#[derive(Deserialize)]
struct Order {
    version: String,
    inputs: Vec<OrderInput>,
    output: OrderOutput,
}

#[derive(Deserialize)]
struct OrderInput {
    payment: InputPayment,
    refunds: Vec<Refund>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InputPayment {
    chain_id: String,
    currency: String,
    amount: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Refund {
    chain_id: String,
    recipient: String,
    currency: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrderOutput {
    chain_id: String,
    payments: Vec<OutputPayment>,
    calls: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OutputPayment {
    recipient: String,
    currency: String,
    expected_amount: String,
    minimum_amount: String,
}

fn is_protocol_chain(chain: Chain, name: &str) -> bool {
    name == match chain {
        Chain::SmartChain => "bsc",
        Chain::AvalancheC => "avalanche",
        Chain::Hyperliquid => "hyperevm",
        _ => chain.as_ref(),
    }
}

pub(super) fn validate(quote: &Quote) -> Result<(), SwapperError> {
    let request = &quote.request;
    let from = request.from_asset.asset_id();
    let to = request.to_asset.asset_id();
    let from_chain_id = RelayChain::from_chain(&from.chain).and_then(|chain| chain.chain_id()).ok_or(SwapperError::InvalidRoute)?;
    let to_chain_id = RelayChain::from_chain(&to.chain).and_then(|chain| chain.chain_id()).ok_or(SwapperError::InvalidRoute)?;
    let input_currency = asset_to_currency(&from)?;
    let output_currency = asset_to_currency(&to)?;
    let input_amount = quote.from_value.to_string();
    let output_amount = quote.to_value.to_string();
    let response: RelayQuoteResponse = quote.route_data()?;
    let details = &response.details;
    if !details.sender.as_ref().is_some_and(|sender| sender.eq_ignore_ascii_case(&request.wallet_address))
        || !details.recipient.as_ref().is_some_and(|recipient| recipient.eq_ignore_ascii_case(&request.destination_address))
        || !details
            .currency_in
            .as_ref()
            .is_some_and(|input| input.amount == input_amount && input.currency.as_ref().is_some_and(|currency| currency.chain_id == from_chain_id && currency.address.eq_ignore_ascii_case(&input_currency)))
        || details.currency_out.amount != output_amount
        || !details
            .currency_out
            .currency
            .as_ref()
            .is_some_and(|currency| currency.chain_id == to_chain_id && currency.address.eq_ignore_ascii_case(&output_currency))
    {
        return Err(SwapperError::InvalidRoute);
    }

    let protocol = response.protocol.as_ref().and_then(|protocol| protocol.v2.as_ref()).ok_or(SwapperError::InvalidRoute)?;
    let order_id = protocol.order_id.as_deref().and_then(|id| id.parse::<B256>().ok()).filter(|id| !id.is_zero()).ok_or(SwapperError::InvalidRoute)?;
    let order = Order::deserialize(protocol.order_data.as_ref().ok_or(SwapperError::InvalidRoute)?).map_err(|_| SwapperError::InvalidRoute)?;
    let [input] = order.inputs.as_slice() else { return Err(SwapperError::InvalidRoute) };
    let [output] = order.output.payments.as_slice() else { return Err(SwapperError::InvalidRoute) };
    let minimum = output.minimum_amount.parse::<BigUint>().map_err(|_| SwapperError::InvalidRoute)?;
    if order.version != "v1"
        || !order.output.calls.is_empty()
        || !is_protocol_chain(from.chain, &input.payment.chain_id)
        || !is_protocol_chain(to.chain, &order.output.chain_id)
        || !input.payment.currency.eq_ignore_ascii_case(&input_currency)
        || input.payment.amount != input_amount
        || !output.recipient.eq_ignore_ascii_case(&request.destination_address)
        || !output.currency.eq_ignore_ascii_case(&output_currency)
        || output.expected_amount != output_amount
        || minimum > quote.to_value
        || quote.data.slippage_bps > 10_000
        || minimum < subtract_bps(&quote.to_value, quote.data.slippage_bps)
    {
        return Err(SwapperError::InvalidRoute);
    }
    let origin_refund = |refund: &Refund| refund.chain_id == input.payment.chain_id && refund.recipient.eq_ignore_ascii_case(&request.wallet_address) && refund.currency.eq_ignore_ascii_case(&input_currency);
    let destination_refund = |refund: &Refund| refund.chain_id == order.output.chain_id && refund.recipient.eq_ignore_ascii_case(&request.destination_address) && refund.currency.eq_ignore_ascii_case(&output_currency);
    if !input.refunds.iter().any(origin_refund) || !input.refunds.iter().all(|refund| origin_refund(refund) || destination_refund(refund)) {
        return Err(SwapperError::InvalidRoute);
    }

    let step = response.get_evm_step().ok_or(SwapperError::InvalidRoute)?;
    if !step.to.eq_ignore_ascii_case(evm_depository(from.chain)) {
        return Err(SwapperError::InvalidRoute);
    }
    let calldata = decode(step.data.as_deref().ok_or(SwapperError::InvalidRoute)?).map_err(|_| SwapperError::InvalidRoute)?;
    let expected_sender: Address = request.wallet_address.parse().map_err(|_| SwapperError::InvalidRoute)?;
    let expected_currency: Address = input_currency.parse().map_err(|_| SwapperError::InvalidRoute)?;
    let expected_amount: U256 = input_amount.parse().map_err(|_| SwapperError::InvalidRoute)?;
    match calldata.split_first_chunk::<4>() {
        Some((&NATIVE_DEPOSIT, arguments)) if expected_currency.is_zero() && step.value == input_amount && arguments.len() == 64 => {
            let (sender, id) = <(Address, B256)>::abi_decode_params_validate(arguments).map_err(|_| SwapperError::InvalidRoute)?;
            if (sender, id) != (expected_sender, order_id) {
                return Err(SwapperError::InvalidRoute);
            }
        }
        Some((&ERC20_DEPOSIT, arguments)) if !expected_currency.is_zero() && step.value == "0" && arguments.len() == 128 => {
            let (sender, currency, amount, id) = <(Address, Address, U256, B256)>::abi_decode_params_validate(arguments).map_err(|_| SwapperError::InvalidRoute)?;
            if (sender, currency, amount, id) != (expected_sender, expected_currency, expected_amount, order_id) {
                return Err(SwapperError::InvalidRoute);
            }
        }
        _ => return Err(SwapperError::InvalidRoute),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProviderType, SwapperProvider, testkit::mock_quote};
    use primitives::asset_constants::{ARBITRUM_USDC_ASSET_ID, BASE_USDC_ASSET_ID};
    use serde_json::{Value, json};

    fn quote(response: &Value, native: bool) -> Quote {
        let (from, to) = if native {
            (Chain::Base.as_asset_id(), Chain::Arbitrum.as_asset_id())
        } else {
            (BASE_USDC_ASSET_ID.clone(), ARBITRUM_USDC_ASSET_ID.clone())
        };
        let mut request = mock_quote(from.into(), to.into());
        request.destination_address = "0x85F17Cf997934a597031b2E18a9aB6ebD4B9f6a4".into();
        request.value = response["details"]["currencyIn"]["amount"].as_str().unwrap().parse().unwrap();
        let output = response["details"]["currencyOut"]["amount"].as_str().unwrap().parse().unwrap();
        Quote::from_route(&request, &ProviderType::new(SwapperProvider::Relay), output, 200, response, None).unwrap()
    }

    #[test]
    fn test_other_wallet_direct_deposits_use_the_matching_relay_order() {
        for (fixture, native) in [(include_str!("testdata/quote_other_wallet_native.json"), true), (include_str!("testdata/quote_other_wallet_erc20.json"), false)] {
            let response: Value = serde_json::from_str(fixture).unwrap();
            assert_eq!(validate(&quote(&response, native)), Ok(()));
            let mut wrong_recipient = response.clone();
            wrong_recipient["protocol"]["v2"]["orderData"]["output"]["payments"][0]["recipient"] = json!("0x0000000000000000000000000000000000000001");
            assert_eq!(validate(&quote(&wrong_recipient, native)), Err(SwapperError::InvalidRoute));
            let mut wrong_refund = response.clone();
            wrong_refund["protocol"]["v2"]["orderData"]["inputs"][0]["refunds"][0]["recipient"] = json!("0x0000000000000000000000000000000000000001");
            assert_eq!(validate(&quote(&wrong_refund, native)), Err(SwapperError::InvalidRoute));
            let mut wrong_minimum = response.clone();
            wrong_minimum["protocol"]["v2"]["orderData"]["output"]["payments"][0]["minimumAmount"] = json!("1");
            assert_eq!(validate(&quote(&wrong_minimum, native)), Err(SwapperError::InvalidRoute));
            let mut wrong_deposit = response;
            let calldata = wrong_deposit["steps"][0]["items"][0]["data"]["data"].as_str().unwrap();
            wrong_deposit["steps"][0]["items"][0]["data"]["data"] = json!(format!("{}ff", &calldata[..calldata.len() - 2]));
            assert_eq!(validate(&quote(&wrong_deposit, native)), Err(SwapperError::InvalidRoute));
        }
    }
}

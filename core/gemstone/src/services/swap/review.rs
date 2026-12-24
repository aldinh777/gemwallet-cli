use std::time::{Duration, Instant};

use num_bigint::{BigInt, BigUint};
use primitives::swap::SwapQuoteDataType;
use primitives::{ChainType, TransactionLoadData, TransferAmount, TransferAmountInput, WalletId};
use swapper::Quote;

use crate::services::confirm::SendInput;
use crate::services::transfer::GemTransferData;
use crate::services::transfer::prepared::same_fee;

const CONFIRM_REFRESH: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwapRecipient {
    pub wallet_id: WalletId,
    pub name: String,
    pub address: String,
}

#[derive(Debug, Clone)]
pub struct PreparedSwap {
    pub input: SendInput,
    pub quoted_at: Instant,
    pub recipient: Option<SwapRecipient>,
}

impl PreparedSwap {
    pub fn matches_reviewed_amount_and_fee(&self, previous: &SendInput) -> bool {
        self.input.value == previous.value && self.input.network_fee == previous.network_fee && same_fee(&self.input.confirm.fee, &previous.confirm.fee)
    }

    pub fn refresh_due(&self, loaded_at: Instant, now: Instant) -> bool {
        self.expired(now) || now.saturating_duration_since(loaded_at) >= CONFIRM_REFRESH
    }

    pub fn expired(&self, now: Instant) -> bool {
        let Ok(swap) = self.input.confirm.input.transfer.input_type.get_swap_data() else { return true };
        now.saturating_duration_since(self.quoted_at) >= swap.quote.provider_data.provider.mode().quote_lifetime()
    }
}

#[derive(Debug)]
pub enum SwapStage {
    Input,
    HighImpact { quote: Box<Quote>, quoted_at: Instant },
    Preparing { previous: Option<Box<PreparedSwap>> },
    Confirm { prepared: Box<PreparedSwap>, loaded_at: Instant },
    Submitting,
}

impl GemTransferData {
    pub fn review_swap_amount(&self, quoted_value: BigInt, loaded: &TransactionLoadData, available: BigUint, fee_balance: BigUint) -> Result<TransferAmount, String> {
        let swap = self.input_type.get_swap_data()?;
        let asset = self.input_type.get_asset();
        let chain = asset.chain();
        let fee_asset = &loaded.fee.fee_asset;
        let capped = |balance: BigUint| match loaded.metadata.get_utxo_value() {
            Some(value) => value.min(balance),
            None => balance,
        };
        let amount = TransferAmountInput {
            input_type: self.input_type.clone(),
            value: quoted_value,
            available_value: BigInt::from(capped(available)),
            fee_asset: loaded.fee.fee_asset.clone(),
            fee_asset_balance: BigInt::from(capped(fee_balance.clone())),
            fee: loaded.fee.fee.clone(),
            is_max_amount: self.use_max_amount,
            destination_account_exists: loaded.metadata.get_is_destination_address_exist().ok(),
        }
        .calculate()
        .map_err(|error| error.to_string())?;
        if amount.value <= BigInt::ZERO {
            return Err("No balance remains after the network fee".into());
        }
        if swap.data.data_type == SwapQuoteDataType::Contract && chain.chain_type() == ChainType::Ethereum {
            let paid_native = if asset.id.is_native() { &amount.value } else { &BigInt::ZERO };
            let attached = BigInt::from(swap.data.value.clone());
            if &attached > paid_native && (fee_asset.chain != chain || fee_asset.is_token() || BigInt::from(fee_balance) < attached + &loaded.fee.fee) {
                return Err("Insufficient native balance for the swap transaction and network fee".into());
            }
        }
        Ok(amount)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::swap::SwapQuoteData;
    use primitives::{Asset, Chain, TransactionInputType};

    #[test]
    fn test_swap_requires_review_when_a_fee_parameter_changes() {
        let chain = Chain::Solana;
        let input = SendInput::mock(chain, TransactionInputType::mock_swap(Asset::from_chain(chain), SwapQuoteData::mock()));
        let mut prepared = PreparedSwap {
            input: input.clone(),
            quoted_at: Instant::now(),
            recipient: None,
        };
        assert!(prepared.matches_reviewed_amount_and_fee(&input));
        prepared.input.confirm.fee.fee_asset = Chain::Ethereum.as_asset_id();
        assert!(!prepared.matches_reviewed_amount_and_fee(&input));
    }
}

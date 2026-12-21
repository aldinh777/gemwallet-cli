use std::time::Instant;

use futures::{StreamExt, stream};
use gemstone::gem_swapper::{QuoteDataInput, SwapperError, SwapperQuote};
use gemstone::services::confirm::{GemConfirmData, GemConfirmFeeSelection, GemConfirmInput, SendInput};
use gemstone::services::swap::rules::swap_assets;
use gemstone::services::transaction_state::GemPendingTransaction;
use gemstone::services::transaction_state::rules::{new_hash, pending_nonces, state_update};
use gemstone::services::transfer::GemTransferData;
use num_bigint::{BigInt, BigUint};
use primitives::{Account, Asset, Chain, DateTime, FeePriority, FeeRate, Transaction, TransactionPreloadInput, TransactionState, TransactionType, TransactionUpdate, TransferAmountInput, Wallet, WalletId, WalletType};

use primitives::swap::SwapQuoteDataType;

use super::{WalletNetwork, near_public_key_reference};
use crate::wallet_service::WalletService;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SwapRecipient {
    pub wallet_id: WalletId,
    pub name: String,
    pub address: String,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedSwap {
    pub input: SendInput,
    pub quoted_at: Instant,
    pub recipient: Option<SwapRecipient>,
}

impl PreparedSwap {
    pub fn expired(&self, now: Instant) -> bool {
        let Ok(swap) = self.input.confirm.input.transfer.input_type.get_swap_data() else { return true };
        now.saturating_duration_since(self.quoted_at) >= swap.quote.provider_data.provider.mode().quote_lifetime()
    }
}

impl WalletNetwork {
    pub(crate) async fn prepare_swap(&self, wallet: &Wallet, quote: SwapperQuote, assets: (Asset, Asset), quoted_at: Instant, recipient: Option<SwapRecipient>) -> Result<PreparedSwap, String> {
        let sender = wallet.account(assets.0.chain()).cloned().ok_or("No account for the pay network")?;
        let destination = self.swap_destination(wallet, assets.1.chain(), recipient.as_ref())?;
        if wallet.wallet_type == WalletType::View || !quote_matches_wallet(&quote, &assets, &sender.address, destination) {
            return Err("The quote does not match the selected wallet and assets".into());
        }
        if quoted_at.elapsed() >= quote.data.provider.id.mode().quote_lifetime() {
            return Err("The quote expired. Request a fresh quote.".into());
        }
        let address = recipient.as_ref().map(|recipient| recipient.address.as_str());
        let transfer = self.swap.build_transfer_to(wallet, &quote, assets, QuoteDataInput::None, address).await.map_err(|error| error.to_string())?;
        self.load_swap_review(wallet, sender, transfer, quote, quoted_at, recipient).await
    }

    pub(crate) async fn refresh_swap_review(&self, prepared: PreparedSwap) -> Result<PreparedSwap, String> {
        let expired = prepared.expired(Instant::now());
        let input = prepared.input;
        let mut transfer = input.confirm.input.transfer;
        let mut quote = input.swap_quote.ok_or("Missing quote for swap review")?;
        let recipient = prepared.recipient;
        let address = recipient.as_ref().map(|recipient| recipient.address.as_str());
        let destination = self.swap_destination(&input.wallet, quote.request.to_asset.chain(), recipient.as_ref())?;
        let mut at = prepared.quoted_at;
        if expired {
            at = Instant::now();
            let refreshed = self.swap.requote_at_to(&input.wallet, &transfer, &transfer.value, address).await.map_err(|error| error.to_string())?;
            let assets = swap_assets(&refreshed.transfer).map_err(|error| error.to_string())?;
            if !quote_matches_wallet(&refreshed.quote, &assets, &input.confirm.input.from.address, destination) || refreshed.quote.data.provider.id != quote.data.provider.id {
                return Err("The refreshed quote changed the route".into());
            }
            (transfer, quote) = (refreshed.transfer, refreshed.quote);
        }
        self.load_swap_review(&input.wallet, input.confirm.input.from, transfer, quote, at, recipient).await
    }

    fn swap_destination<'a>(&self, wallet: &'a Wallet, chain: Chain, recipient: Option<&'a SwapRecipient>) -> Result<&'a str, String> {
        let Some(recipient) = recipient else {
            return wallet.account(chain).map(|account| account.address.as_str()).ok_or_else(|| "No account for the receive network".into());
        };
        let found = self
            .store
            .active_wallets()
            .iter()
            .any(|wallet| wallet.id == recipient.wallet_id && wallet.accounts.iter().any(|account| account.chain == chain && account.address == recipient.address));
        found.then_some(recipient.address.as_str()).ok_or_else(|| "The selected receive wallet address changed".into())
    }

    async fn load_swap_review(&self, wallet: &Wallet, sender: Account, transfer: GemTransferData, quote: SwapperQuote, quoted_at: Instant, recipient: Option<SwapRecipient>) -> Result<PreparedSwap, String> {
        let prepared = self.load_swap(wallet, sender.clone(), transfer.clone(), quote.clone(), quoted_at, recipient.clone()).await?;
        let swap = transfer.input_type.get_swap_data()?;
        if !transfer.use_max_amount || !transfer.input_asset().id.is_native() || swap.data.data_type.has_fixed_value() || prepared.input.value.to_biguint().as_ref() == Some(&quote.from_value) {
            return Ok(prepared);
        }
        let at = Instant::now();
        let address = recipient.as_ref().map(|recipient| recipient.address.as_str());
        let refreshed = self.swap.requote_at_to(wallet, &transfer, &prepared.input.value, address).await.map_err(|error| error.to_string())?;
        let assets = swap_assets(&refreshed.transfer).map_err(|error| error.to_string())?;
        let destination = self.swap_destination(wallet, assets.1.chain(), recipient.as_ref())?;
        if !quote_matches_wallet(&refreshed.quote, &assets, &sender.address, destination) || refreshed.quote.data.provider.id != quote.data.provider.id {
            return Err("The refreshed quote changed the route".into());
        }
        let from_value = refreshed.quote.from_value.clone();
        let prepared = self.load_swap(wallet, sender, refreshed.transfer, refreshed.quote, at, recipient).await?;
        if prepared.input.value.to_biguint().as_ref() != Some(&from_value) {
            return Err("The network fee changed. Enter a smaller swap amount and request a new quote.".into());
        }
        Ok(prepared)
    }

    async fn load_swap(&self, wallet: &Wallet, sender: Account, transfer: GemTransferData, quote: SwapperQuote, quoted_at: Instant, recipient: Option<SwapRecipient>) -> Result<PreparedSwap, String> {
        if transfer.recipient.address != quote.request.destination_address {
            return Err("The transfer changed the reviewed receive address".into());
        }
        let asset = transfer.input_asset();
        let chain = asset.chain();
        let provider = self.provider(chain)?;
        let preload = TransactionPreloadInput {
            input_type: transfer.input_type.clone(),
            sender_address: sender.address.clone(),
            destination_address: transfer.destination_address(),
            references: transfer.recipient.references.iter().cloned().chain(near_public_key_reference(wallet, &sender)).collect(),
        };
        let records = self
            .store
            .wallet_transactions(&wallet.id)
            .into_iter()
            .filter(|transaction| transaction.state == TransactionState::Pending)
            .map(|transaction| GemPendingTransaction { wallet_id: wallet.id.clone(), transaction })
            .collect::<Vec<_>>();
        let nonces = pending_nonces(&records, chain, &sender.address, DateTime::now());
        let (metadata, rates, available, coin) = tokio::join!(
            provider.get_transaction_preload(preload),
            provider.get_transaction_fee_rates(transfer.input_type.clone()),
            async {
                match &asset.id.token_id {
                    Some(id) => provider
                        .get_balance_tokens(sender.address.clone(), vec![id.clone()])
                        .await
                        .map(|balances| balances.into_iter().find(|balance| balance.asset_id == asset.id).map(|balance| balance.balance.available)),
                    None => Ok(None),
                }
            },
            provider.get_balance_coin(sender.address.clone()),
        );
        let mut metadata = metadata.map_err(|error| error.to_string())?.with_nonce_after_pending(&nonces);
        self.store.exclude_frozen(chain, &sender.address, &mut metadata)?;
        if metadata.is_memo_required() && !transfer.recipient.memo.as_deref().is_some_and(|memo| memo.parse::<u32>().is_ok()) {
            return Err("The swap destination requires a valid destination tag".into());
        }
        let rates = rates.map_err(|error| error.to_string())?;
        let selected = FeeRate::find(&rates, FeePriority::Normal).or_else(|| rates.first()).ok_or("No network fee is available")?;
        let swap = transfer.input_type.get_swap_data()?;
        let quoted_value = if swap.data.data_type == SwapQuoteDataType::Transfer && !(transfer.use_max_amount && asset.id.is_native()) {
            BigInt::from(swap.quote.from_value.clone())
        } else {
            transfer.value.clone()
        };
        let load_input = transfer.load_input(sender.address.clone(), &quoted_value, selected.gas_price_type.clone(), metadata).map_err(|error| error.to_string())?;
        let loaded = provider.get_transaction_load(load_input).await.map_err(|error| error.to_string())?;
        let coin = coin.map_err(|error| error.to_string())?.balance.available;
        let available = if asset.id.is_native() { coin.clone() } else { available.map_err(|error| error.to_string())?.unwrap_or_default() };
        let value = quoted_value.to_biguint().ok_or("Swap amount must be positive")?;
        if value == BigUint::ZERO || loaded.fee.fee < BigInt::ZERO {
            return Err("Invalid swap amount or network fee".into());
        }
        let fee_asset = &loaded.fee.fee_asset;
        let fee_balance = if *fee_asset == asset.id {
            available.clone()
        } else if let Some(token) = &fee_asset.token_id {
            provider
                .get_balance_tokens(sender.address.clone(), vec![token.clone()])
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|balance| balance.asset_id == *fee_asset)
                .map(|balance| balance.balance.available)
                .unwrap_or_default()
        } else if fee_asset.chain == chain {
            coin
        } else {
            return Err("Swap network fee belongs to a different network".into());
        };
        let capped = |balance: BigUint| loaded.metadata.get_utxo_value().map_or_else(|| balance.clone(), |value| value.min(balance.clone()));
        let amount = TransferAmountInput {
            input_type: transfer.input_type.clone(),
            value: quoted_value,
            available_value: BigInt::from(capped(available)),
            fee_asset: loaded.fee.fee_asset.clone(),
            fee_asset_balance: BigInt::from(capped(fee_balance.clone())),
            fee: loaded.fee.fee.clone(),
            is_max_amount: transfer.use_max_amount,
            destination_account_exists: loaded.metadata.get_is_destination_address_exist().ok(),
        }
        .calculate()
        .map_err(|error| error.to_string())?;
        if amount.value <= BigInt::ZERO {
            return Err("No balance remains after the network fee".into());
        }
        if swap.data.data_type == SwapQuoteDataType::Contract && chain.chain_type() == primitives::ChainType::Ethereum {
            let paid_native = if asset.id.is_native() { &amount.value } else { &BigInt::ZERO };
            let attached = BigInt::from(swap.data.value.clone());
            if &attached > paid_native && (fee_asset.chain != chain || fee_asset.is_token() || BigInt::from(fee_balance) < attached + &loaded.fee.fee) {
                return Err("Insufficient native balance for the swap transaction and network fee".into());
            }
        }
        let fee = loaded.fee;
        let input = SendInput {
            wallet: wallet.clone(),
            value: amount.value,
            network_fee: amount.network_fee,
            simulation: None,
            confirm: GemConfirmData {
                input: GemConfirmInput { from: sender, transfer },
                fee,
                selected_priority: selected.priority,
                fee_selection: GemConfirmFeeSelection::Priority { priority: selected.priority },
                fee_rates: rates,
                base_fee: None,
                metadata: loaded.metadata,
                simulation: None,
            },
            swap_quote: Some(quote),
        };
        let prepared = PreparedSwap { input, quoted_at, recipient };
        if prepared.expired(Instant::now()) {
            return Err("The quote expired during preparation. Request a fresh quote.".into());
        }
        Ok(prepared)
    }

    pub(crate) async fn submit_swap(&self, signer: &WalletService, prepared: PreparedSwap) -> Result<Vec<String>, String> {
        if prepared.expired(Instant::now()) {
            return Err("The quote expired before signing. Review a fresh quote.".into());
        }
        let previous = prepared.input;
        if self.store.uncertain_send(&previous.wallet.id).is_some() {
            return Err("Previous broadcast unresolved. Press U to review.".into());
        }
        let checked = self
            .load_swap(
                &previous.wallet,
                previous.confirm.input.from.clone(),
                previous.confirm.input.transfer.clone(),
                previous.swap_quote.clone().ok_or("Missing swap quote")?,
                prepared.quoted_at,
                prepared.recipient.clone(),
            )
            .await?;
        let mut input = checked.input;
        if input.value != previous.value || input.network_fee != previous.network_fee || !super::same_fee(&input.confirm.fee, &previous.confirm.fee) {
            return Err("Swap amount or fee changed. Review a new quote.".into());
        }
        let chain = input.confirm.input.transfer.input_asset().chain();
        let quote = input.swap_quote.as_ref().ok_or("Missing swap quote")?;
        let assets = swap_assets(&input.confirm.input.transfer).map_err(|error| error.to_string())?;
        let destination = self.swap_destination(&input.wallet, assets.1.chain(), prepared.recipient.as_ref())?;
        if input.confirm.input.transfer.recipient.address != destination || !quote_matches_wallet(quote, &assets, &input.confirm.input.from.address, destination) {
            return Err("The swap no longer matches the reviewed addresses".into());
        }
        if !self
            .store
            .active_wallets()
            .iter()
            .any(|wallet| wallet.id == input.wallet.id && wallet.accounts.len() == input.wallet.accounts.len() && input.wallet.accounts.iter().all(|account| wallet.accounts.contains(account)))
        {
            return Err("The selected wallet accounts changed".into());
        }
        let before = input.confirm.input.transfer.input_type.get_swap_data()?;
        if let Some(approval) = before.data.permit2.clone() {
            let refreshed = self
                .swap
                .transfer_with_permit(&input.wallet, quote, &input.confirm.input.transfer, &approval, |message| {
                    signer.sign_swap_permit(&input.wallet, &input.confirm.input.from, message).map_err(SwapperError::TransactionError)
                })
                .await
                .map_err(|error| error.to_string())?;
            let after = refreshed.input_type.get_swap_data()?;
            if before.quote != after.quote
                || before.data.to != after.data.to
                || before.data.value != after.data.value
                || before.data.approval != after.data.approval
                || after.data.data_type != before.data.data_type
                || after.data.memo != before.data.memo
                || after.data.permit2.is_some()
                || after.data.gas_limit.as_ref().is_some_and(|gas| before.data.gas_limit.as_ref() != Some(gas))
                || refreshed.value != input.confirm.input.transfer.value
                || refreshed.recipient != input.confirm.input.transfer.recipient
            {
                return Err("The signed permit changed details shown in the swap review".into());
            }
            input.confirm.input.transfer = refreshed;
        }
        if prepared.quoted_at.elapsed() >= quote.data.provider.id.mode().quote_lifetime() {
            return Err("The quote expired before signing. Review a fresh quote.".into());
        }
        let signed = signer.sign_transaction_records(&input.wallet, chain, input.signer_input().map_err(|error| error.to_string())?)?;
        if signed.is_empty() || !signed.iter().any(|transaction| transaction.transaction_type == TransactionType::Swap) {
            return Err("The signer did not produce a swap transaction".into());
        }
        input.validate_signed_transactions(&signed).map_err(|error| error.to_string())?;
        let provider = self.provider(chain)?;
        let mut hashes = Vec::with_capacity(signed.len());
        let memo = &input.confirm.input.transfer.input_type.get_swap_data()?.data.memo;
        let delay = input.broadcast_delay();
        for transaction in &signed {
            if !hashes.is_empty() && !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            if prepared.quoted_at.elapsed() >= quote.data.provider.id.mode().quote_lifetime() {
                return if hashes.is_empty() {
                    Err("The quote expired before submission. Review a fresh quote.".into())
                } else {
                    Err(format!("Partial broadcast. Submitted {}. The quote expired before the remaining transaction.", hashes.join(", ")))
                };
            }
            self.store.mark_send(
                &input.wallet.id,
                Some(format!(
                    "{:?} · {} {} (base units) from {} to {}",
                    transaction.transaction_type, input.value, assets.0.id, input.confirm.input.from.address, destination
                )),
            )?;
            let hash = match crate::debug_log::during_broadcast(provider.transaction_broadcast(transaction.data.clone(), input.broadcast_options())).await {
                Ok(hash) if !hash.trim().is_empty() => hash,
                Ok(_) => return Err("No transaction hash returned. Check before retrying.".into()),
                Err(error) if hashes.is_empty() => return Err(format!("Swap broadcast failed: {error}")),
                Err(error) => return Err(format!("Partial broadcast. Submitted {}. Remaining transaction failed: {error}", hashes.join(", "))),
            };
            hashes.push(hash);
            let mut records = input.pending_transactions(&hashes, &signed).map_err(|error| format!("Submitted {}. Could not record swap: {error}", hashes.join(", ")))?;
            for record in records.iter_mut().filter(|record| record.transaction_type == TransactionType::Swap) {
                record.memo.clone_from(memo);
            }
            self.store
                .upsert_transactions(&input.wallet.id, records)
                .map_err(|error| format!("Submitted {}. Could not save swap details: {error}", hashes.join(", ")))?;
            self.store.mark_send(&input.wallet.id, None)?;
        }
        Ok(hashes)
    }

    pub(crate) async fn refresh_pending_transactions(&self, wallet: Wallet) -> Result<Vec<String>, String> {
        let pending = self.store.pending_transactions(&wallet.id);
        let mut updates = stream::iter(pending)
            .map(|tx| async move { self.gateway.get_transaction_update(tx.clone()).await.map_err(|error| error.to_string()).and_then(|update| apply_transaction_update(tx, update)) })
            .buffer_unordered(4);
        let mut completed = Vec::new();
        let mut first_error = None;
        while let Some(result) = updates.next().await {
            match result {
                Ok(Some((original, updated))) => {
                    let notification = updated.state.is_completed().then(|| format!("{} · {} · {:?}", wallet.name, updated.id.chain, updated.state));
                    if self.store.replace_tracked_transaction(&wallet.id, &original, updated)?
                        && let Some(message) = notification
                    {
                        completed.push(message);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        if completed.is_empty()
            && let Some(error) = first_error
        {
            return Err(error);
        }
        Ok(completed)
    }
}

fn quote_matches_wallet(quote: &SwapperQuote, assets: &(Asset, Asset), sender: &str, recipient: &str) -> bool {
    quote.request.from_asset.asset_id() == assets.0.id
        && quote.request.to_asset.asset_id() == assets.1.id
        && quote.request.wallet_address == sender
        && quote.request.destination_address == recipient
        && quote.from_value > BigUint::ZERO
        && quote.from_value <= quote.request.value
        && quote.to_value > BigUint::ZERO
}

fn apply_transaction_update(original: Transaction, update: TransactionUpdate) -> Result<Option<(Transaction, Transaction)>, String> {
    let mapped = state_update(update.state, &update.changes, &original).map_err(|error| error.to_string())?;
    let mut updated = original.clone();
    updated.state = mapped.state;
    if let Some(fee) = mapped.fee {
        updated.fee = fee;
    }
    if let Some(value) = mapped.value {
        updated.value = value;
    }
    if let Some(number) = mapped.block_number {
        updated.block_number = Some(number);
    }
    if let Some(metadata) = mapped.metadata {
        updated.metadata = Some(serde_json::from_str(&metadata).map_err(|error| error.to_string())?);
    }
    if let Some(hash) = new_hash(&update.changes) {
        updated.id.hash = hash;
    }
    Ok((updated != original).then_some((original, updated)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gemstone::gem_swapper::SwapperProviderType;
    use gemstone::services::swap::rules::quote_request;
    use primitives::{Chain, SwapProvider, TransactionChange, TransactionMetadata, TransactionSwapMetadata};

    #[test]
    fn test_swap_quote_cannot_replace_the_wallet_destination_or_increase_the_input() {
        let wallet = Wallet::mock_with_accounts(vec![Account::mock(Chain::Ethereum, "source"), Account::mock(Chain::Solana, "destination")]);
        let assets = (Asset::from_chain(Chain::Ethereum), Asset::from_chain(Chain::Solana));
        let request = quote_request(&wallet, &assets.0, &assets.1, 100u32.into(), false, None).unwrap();
        let mut quote = SwapperQuote::from_route(&request, &SwapperProviderType::new(SwapProvider::NearIntents), 20u32.into(), 100, &(), None).unwrap();
        assert!(quote_matches_wallet(&quote, &assets, "source", "destination"));
        quote.request.destination_address = "other".into();
        assert!(!quote_matches_wallet(&quote, &assets, "source", "destination"));
        quote.request.destination_address = "destination".into();
        quote.from_value = 101u32.into();
        assert!(!quote_matches_wallet(&quote, &assets, "source", "destination"));
    }

    #[test]
    fn ordinary_send_status_preserves_reviewed_fields() {
        for state in [TransactionState::Confirmed, TransactionState::Failed, TransactionState::Reverted] {
            let original = Transaction {
                state: TransactionState::Pending,
                transaction_type: TransactionType::Transfer,
                ..Transaction::mock()
            };
            let update = TransactionUpdate::new(state, Vec::new());
            let (old, saved) = apply_transaction_update(original, update).unwrap().unwrap();
            assert_eq!(saved.state, state);
            assert_eq!(saved.value, old.value);
            assert_eq!(saved.to, old.to);
            assert_eq!(saved.id, old.id);
        }
    }

    #[test]
    fn test_cross_chain_swap_update_keeps_the_deposit_memo_and_records_the_settled_amount() {
        let from = Chain::Ethereum.as_asset_id();
        let to = Chain::Solana.as_asset_id();
        let original = Transaction {
            transaction_type: TransactionType::Swap,
            state: TransactionState::InTransit,
            memo: Some("37".into()),
            ..Transaction::mock()
        };
        let metadata = TransactionSwapMetadata::new(from, 10u32.into(), to, 4u32.into(), SwapProvider::NearIntents);
        let update = TransactionUpdate::new(TransactionState::Confirmed, vec![TransactionChange::Metadata(TransactionMetadata::Swap(metadata.clone()))]);
        let (_, saved) = apply_transaction_update(original, update).unwrap().unwrap();
        assert_eq!(saved.state, TransactionState::Confirmed);
        assert_eq!(saved.memo.as_deref(), Some("37"));
        assert_eq!(saved.swap_metadata(), Some(metadata));
    }
}

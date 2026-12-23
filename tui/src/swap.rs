use gemstone::address::parse_address;
use std::cell::Cell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use futures::{StreamExt, stream::FuturesUnordered};
use gemstone::config::swap_config::get_swap_config;
use gemstone::gem_swapper::{SwapperError, SwapperProvider, SwapperQuote};
use gemstone::models::swap::GemSlippageCheck;
use gemstone::services::amount::model::GemNumberFormat;
use gemstone::services::swap::rules::{amount_for_percent, slippage_bps_from_percent, slippage_check, swap_quote};
use gemstone::services::swap::session::{GemSwapProviderAnswer, GemSwapQuotePhase, GemSwapRequest, GemSwapSession};
use gemstone::services::swap::{GemSwapQuoteProviders, GemSwapQuoteSummary, swap_quote_summary};
use num_bigint::BigUint;
use number_formatter::BigNumberFormatter;
use primitives::{Asset, AssetId, ChainAsset, Wallet, WalletType};

use crate::app::{App, BackgroundEvent, ChainHolding, Modal, PortfolioGroup};

use crate::display_currency::FiatInput;
use crate::network::{PreparedSwap, SwapRecipient};

const QUOTE_DEBOUNCE: Duration = Duration::from_millis(300);
const QUOTE_REFRESH: Duration = Duration::from_secs(30);
const STATUS_REFRESH: Duration = Duration::from_secs(15);
const CONFIRM_REFRESH: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwapField {
    Pay,
    Amount,
    Receive,
    Recipient,
    Provider,
    Slippage,
    Review,
}

impl SwapField {
    const FIELDS: [Self; 7] = [Self::Pay, Self::Amount, Self::Receive, Self::Recipient, Self::Provider, Self::Slippage, Self::Review];
}

#[derive(Debug)]
enum SwapChoice {
    PayAsset(usize),
    ReceiveAsset { index: usize, recipient: Option<SwapRecipient> },
    Recipient(Option<SwapRecipient>),
    Provider(SwapperProvider),
}

#[derive(Debug)]
struct SwapPickerGroup {
    name: Option<String>,
    choices: Vec<(String, SwapChoice)>,
}

#[derive(Debug)]
struct ReceiveWalletAssets {
    name: String,
    assets: Vec<(usize, Option<SwapRecipient>)>,
}

fn default_receive_recipient(groups: &[ReceiveWalletAssets], index: usize) -> Option<SwapRecipient> {
    groups.iter().flat_map(|wallet| &wallet.assets).find(|(asset, _)| *asset == index).and_then(|(_, recipient)| recipient.clone())
}

#[derive(Debug)]
pub(crate) struct SwapPicker {
    pub title: &'static str,
    groups: Vec<SwapPickerGroup>,
    pub selected: usize,
    pub search: Option<String>,
}

impl SwapPicker {
    fn options(&self) -> impl Iterator<Item = (usize, Option<&str>, &str, &SwapChoice)> {
        let query = self.search.as_deref().unwrap_or_default().to_lowercase();
        self.groups.iter().enumerate().flat_map(move |(index, group)| {
            let query = query.clone();
            let group_matches = query.is_empty() || group.name.as_ref().is_some_and(|name| name.to_lowercase().contains(&query));
            group
                .choices
                .iter()
                .filter(move |(label, _)| group_matches || label.to_lowercase().contains(&query))
                .map(move |(label, choice)| (index, group.name.as_deref(), label.as_str(), choice))
        })
    }

    pub fn labels(&self) -> impl Iterator<Item = (usize, Option<&str>, &str)> {
        self.options().map(|(group, name, label, _)| (group, name, label))
    }

    fn update_search(&mut self, edit: impl FnOnce(&mut String)) {
        if let Some(search) = &mut self.search {
            edit(search);
            self.selected = 0;
        }
    }
}

#[derive(Debug)]
enum SwapStage {
    Input,
    HighImpact { quote: Box<SwapperQuote>, quoted_at: Instant },
    Preparing { previous: Option<Box<PreparedSwap>> },
    Confirm { prepared: Box<PreparedSwap>, loaded_at: Instant },
    Submitting,
}

#[derive(Debug)]
pub(crate) struct SwapForm {
    wallet: Wallet,
    assets: Vec<Asset>,
    pay_asset_count: usize,
    receive_wallet_assets: Vec<ReceiveWalletAssets>,
    pay: usize,
    receive: usize,
    recipient: Option<SwapRecipient>,
    field: usize,
    pub(crate) picker: Option<SwapPicker>,
    amount: String,
    fiat: Option<FiatInput>,
    slippage: String,
    session: GemSwapSession,
    stage: SwapStage,
    error: Option<String>,
    request: u64,
    quote_at: Option<Instant>,
    first_quote_at: Option<Instant>,
    refresh_at: Option<Instant>,
    pub(crate) scroll: u16,
    pub(crate) scroll_end: Cell<u16>,
}

#[derive(Debug)]
pub(crate) enum SwapEvent {
    Suggested(Result<Option<gemstone::services::swap::GemSwapPairSuggestion>, gemstone::services::error::GemServiceError>),
    Providers(Result<GemSwapQuoteProviders, SwapperError>),
    Answer(GemSwapRequest, Box<GemSwapProviderAnswer>),
    Prepared(Result<Box<PreparedSwap>, String>),
    Submitted(Result<Vec<String>, String>),
    Status(Result<Vec<String>, String>),
}

fn number_format() -> GemNumberFormat {
    GemNumberFormat { decimal_separator: ".".into() }
}

fn amount_text(value: impl std::fmt::Display, decimals: u32) -> String {
    BigNumberFormatter::value(value, decimals).unwrap_or_else(|_| "Unavailable".into())
}

fn swap_amount(app: &App, asset: &Asset, value: impl std::fmt::Display) -> String {
    let estimate = app.display_rate().transaction_estimate(app, &value, asset.decimals, &asset.id);
    format!("{} {}{}", amount_text(value, asset.decimals), asset_label(asset), estimate.content)
}

fn asset_label(asset: &Asset) -> String {
    format!("{} · {}", asset.symbol, ChainAsset::from_chain(asset.chain()).network_name)
}

impl SwapForm {
    pub(crate) fn is_input(&self) -> bool {
        matches!(self.stage, SwapStage::Input)
    }

    fn pay(&self) -> &Asset {
        &self.assets[self.pay]
    }
    fn receive(&self) -> &Asset {
        &self.assets[self.receive]
    }

    fn available(&self, app: &App) -> BigUint {
        self.wallet
            .account(self.pay().chain())
            .and_then(|account| app.holding_balance(self.pay(), &account.address))
            .map(|balance| balance.balance.available.clone())
            .unwrap_or_default()
    }

    fn summary(&self, app: &App, quote: &SwapperQuote) -> GemSwapQuoteSummary {
        let price = |asset: &Asset| app.prices.get(&asset.id.to_string()).map(|price| price.price);
        swap_quote_summary(swap_quote(quote), self.pay().clone(), self.receive().clone(), price(self.pay()), price(self.receive()))
    }

    fn quote_for_review(&self, app: &App) -> Option<SwapperQuote> {
        let price = |asset: &Asset| app.prices.get(&asset.id.to_string()).map(|price| price.price);
        self.session.quote_for_review(price(self.pay()), price(self.receive()))
    }

    fn slippage_bps(&self) -> Result<Option<u32>, &'static str> {
        if self.slippage.is_empty() {
            return Ok(None);
        }
        let value = self.slippage.parse::<f64>().ok().and_then(slippage_bps_from_percent).ok_or("Enter a slippage percentage from 0.1 to 20")?;
        match slippage_check(value, &get_swap_config()) {
            GemSlippageCheck::BelowMinimum | GemSlippageCheck::AboveMaximum => Err("Enter a slippage percentage from 0.1 to 20"),
            GemSlippageCheck::High | GemSlippageCheck::Valid => Ok(Some(value)),
        }
    }

    fn change_input(&mut self, app: &mut App) {
        self.error = None;
        let available = self.available(app);
        app.swap_request += 1;
        self.request = app.swap_request;
        self.first_quote_at = None;
        self.quote_at = None;
        let input = self.slippage_bps().and_then(|slippage| {
            let amount = match &self.fiat {
                Some(fiat) if !self.amount.is_empty() => fiat.crypto_text(app, &self.amount, &self.pay().id, self.pay().decimals)?,
                _ => self.amount.clone(),
            };
            Ok((amount, slippage))
        });
        let (amount, slippage) = match input {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                self.session = GemSwapSession::default();
                self.refresh_at = None;
                return;
            }
        };
        let preferred = self.session.selected_provider;
        self.session = self.session.on_input_changed(amount, Some(self.pay().clone()), Some(self.receive().clone()), available.clone(), slippage, number_format());
        self.session = GemSwapSession {
            selected_provider: preferred,
            quotes: None,
            selected_quote: None,
            answers: None,
            ..self.session.clone()
        };
        if self.session.input.as_ref().is_some_and(|input| input.request.value > available) {
            self.session = GemSwapSession::default();
            self.error = Some("Amount exceeds the available balance of the pay account".into());
        }
        self.refresh_at = self.session.input.as_ref().map(|_| Instant::now() + QUOTE_DEBOUNCE);
    }

    fn refresh_fiat_input(&mut self, app: &mut App) -> bool {
        let Some(fiat) = &self.fiat else { return false };
        let current = fiat.value(app, &self.amount, &self.pay().id, self.pay().decimals).ok();
        if current == self.session.pay_value {
            return false;
        }
        self.stage = SwapStage::Input;
        self.change_input(app);
        true
    }

    fn quote_round(&mut self, app: &mut App) {
        if self.refresh_fiat_input(app) {
            return;
        }
        let Some(input) = self.session.input.clone() else { return };
        app.swap_request += 1;
        self.request = app.swap_request;
        self.quote_at = Some(Instant::now());
        self.first_quote_at = None;
        self.refresh_at = Some(Instant::now() + QUOTE_REFRESH);
        self.session = GemSwapSession {
            quotes: None,
            selected_quote: None,
            ..self.session.on_refresh_resumed().on_quote_start(input.request.clone())
        };
        let service = app.network.swap.clone();
        let events = app.event_tx.clone();
        let request = self.request;
        let wallet = self.wallet.clone();
        let assets = (self.pay().clone(), self.receive().clone());
        let recipient = self.recipient.clone();
        tokio::spawn(async move {
            let address = recipient.as_ref().map(|recipient| recipient.address.as_str());
            let result = service.quote_providers_to(&wallet, &assets.0, &assets.1, &input, address);
            let _ = events.send(BackgroundEvent::Swap(request, SwapEvent::Providers(result.clone())));
            let Ok(result) = result else { return };
            let mut quotes = result
                .providers
                .into_iter()
                .map(|provider| {
                    let service = &service;
                    let request = &result.request;
                    async move {
                        if address.is_some() {
                            service.quote_for_other_wallet(request, provider).await
                        } else {
                            service.quote(request, provider).await
                        }
                    }
                })
                .collect::<FuturesUnordered<_>>();
            while let Some(answer) = quotes.next().await {
                if events.send(BackgroundEvent::Swap(request, SwapEvent::Answer(input.request.clone(), Box::new(answer)))).is_err() {
                    break;
                }
            }
        });
    }

    fn prepare(&mut self, app: &mut App, quote: SwapperQuote, quoted_at: Instant) {
        if let Err(error) = gemstone::services::preferences::GemPreferencesStore::set(app.store.as_ref(), "swap_slippage".into(), self.slippage.clone()) {
            self.stage = SwapStage::Input;
            self.error = Some(format!("{error:?}"));
            return;
        }
        app.swap_request += 1;
        self.request = app.swap_request;
        self.stage = SwapStage::Preparing { previous: None };
        self.error = None;
        let network = app.network.clone();
        let events = app.event_tx.clone();
        let request = self.request;
        let wallet = self.wallet.clone();
        let assets = (self.pay().clone(), self.receive().clone());
        let recipient = self.recipient.clone();
        tokio::spawn(async move {
            let result = network.prepare_swap(&wallet, quote, assets, quoted_at, recipient).await.map(Box::new);
            let _ = events.send(BackgroundEvent::Swap(request, SwapEvent::Prepared(result)));
        });
    }

    fn refresh_review(&mut self, app: &mut App, prepared: PreparedSwap) {
        app.swap_request += 1;
        self.request = app.swap_request;
        self.stage = SwapStage::Preparing { previous: Some(Box::new(prepared.clone())) };
        self.error = None;
        let network = app.network.clone();
        let events = app.event_tx.clone();
        let request = self.request;
        tokio::spawn(async move {
            let result = network.refresh_swap_review(prepared).await.map(Box::new);
            let _ = events.send(BackgroundEvent::Swap(request, SwapEvent::Prepared(result)));
        });
    }

    fn submit(&mut self, app: &mut App, prepared: PreparedSwap) {
        if !app.wallet_service.is_unlocked() {
            self.error = Some("Unlock the wallet before signing".into());
            return;
        }
        let network = app.network.clone();
        let wallet_service = app.wallet_service.clone();
        let events = app.event_tx.clone();
        let request = self.request;
        self.stage = SwapStage::Submitting;
        app.swap_submitting = true;
        tokio::spawn(async move {
            let result = network.submit_swap(&wallet_service, prepared).await;
            let _ = events.send(BackgroundEvent::Swap(request, SwapEvent::Submitted(result)));
        });
    }

    fn select_pay_asset(&mut self, app: &mut App, index: usize) {
        if index == self.pay {
            return;
        }
        if index == self.receive {
            self.receive = self.pay;
            self.recipient = None;
        }
        self.pay = index;
        self.amount.clear();
        self.fiat = None;
        self.session = GemSwapSession::default();
        self.change_input(app);
    }

    fn select_receive_asset(&mut self, app: &mut App, index: usize, recipient: &Option<SwapRecipient>) {
        let keep_address = self.receive().chain() == self.assets[index].chain() && recipient.as_ref().zip(self.recipient.as_ref()).is_some_and(|(selected, current)| selected.wallet_id == current.wallet_id);
        if index == self.receive && (keep_address || recipient == &self.recipient) {
            return;
        }
        if index == self.pay {
            self.pay = self.receive;
            self.amount.clear();
            self.fiat = None;
        }
        if !keep_address {
            self.recipient.clone_from(recipient);
        }
        self.receive = index;
        self.session = GemSwapSession::default();
        self.change_input(app);
    }

    fn open_receive_picker(&mut self) {
        let groups = self
            .receive_wallet_assets
            .iter()
            .map(|group| {
                let choices = group
                    .assets
                    .iter()
                    .filter_map(|(index, recipient)| {
                        let mut label = asset_label(&self.assets[*index]);
                        if *index == self.pay {
                            if recipient.is_some() || self.receive >= self.pay_asset_count {
                                return None;
                            }
                            label.push_str("  (reverse pair)");
                        }
                        Some((label, SwapChoice::ReceiveAsset { index: *index, recipient: recipient.clone() }))
                    })
                    .collect();
                SwapPickerGroup { name: Some(group.name.clone()), choices }
            })
            .collect();
        let mut picker = SwapPicker {
            title: "Receive asset",
            groups,
            selected: 0,
            search: None,
        };
        let selected = picker.options().position(|(_, _, _, choice)| matches!(choice, SwapChoice::ReceiveAsset { index, recipient } if *index == self.receive && recipient.as_ref().map(|recipient| &recipient.wallet_id) == self.recipient.as_ref().map(|recipient| &recipient.wallet_id)));
        picker.selected = selected.unwrap_or_default();
        self.picker = Some(picker);
    }

    fn recipient_choices(&self, app: &App) -> Vec<(String, SwapChoice)> {
        let network = self.receive().chain();
        let active_address = self.wallet.account(self.receive().chain()).map(|account| account.address.as_str());
        let mut choices = Vec::new();
        if let Some(address) = active_address {
            choices.push((format!("{}\n{address}", self.wallet.name), SwapChoice::Recipient(None)));
        }
        for wallet in app.wallets.iter().filter(|wallet| wallet.id != self.wallet.id) {
            for address in app.wallet_recipient_addresses(wallet, network) {
                if Some(address.as_str()) != active_address && parse_address(address.trim(), network).is_some() {
                    choices.push((
                        format!("{}\n{address}", wallet.name),
                        SwapChoice::Recipient(Some(SwapRecipient {
                            wallet_id: wallet.id.clone(),
                            name: wallet.name.clone(),
                            address,
                        })),
                    ));
                }
            }
        }
        choices
    }

    fn open_picker(&mut self, app: &App, field: SwapField) {
        let (title, choices, selected) = match field {
            SwapField::Pay => {
                let choices = self
                    .assets
                    .iter()
                    .take(self.pay_asset_count)
                    .enumerate()
                    .map(|(index, asset)| {
                        let mut label = asset_label(asset);
                        if index == self.receive {
                            label.push_str("  (reverse pair)");
                        }
                        (label, SwapChoice::PayAsset(index))
                    })
                    .collect();
                ("Pay asset", choices, self.pay)
            }
            SwapField::Receive => {
                self.open_receive_picker();
                return;
            }
            SwapField::Recipient => {
                let choices = self.recipient_choices(app);
                let selected = choices.iter().position(|(_, choice)| matches!(choice, SwapChoice::Recipient(recipient) if recipient == &self.recipient)).unwrap_or_default();
                ("Receive wallet", choices, selected)
            }
            SwapField::Provider => {
                let quotes = self.session.quotes.iter().flat_map(|result| &result.quotes);
                let asset = self.receive();
                let choices: Vec<_> = quotes
                    .map(|quote| {
                        let provider = quote.data.provider.id;
                        (format!("{}  {} {}", provider.name(), amount_text(&quote.to_value, asset.decimals), asset.symbol), SwapChoice::Provider(provider))
                    })
                    .collect();
                let selected = choices
                    .iter()
                    .position(|(_, choice)| matches!(choice, SwapChoice::Provider(provider) if self.session.selected_quote.as_ref().is_some_and(|quote| quote.data.provider.id == *provider)))
                    .unwrap_or_default();
                ("Swap provider", choices, selected)
            }
            SwapField::Amount | SwapField::Slippage | SwapField::Review => return,
        };
        if choices.is_empty() {
            self.error = Some("A quote is needed before choosing a provider".into());
        } else {
            self.picker = Some(SwapPicker {
                title,
                groups: vec![SwapPickerGroup { name: None, choices }],
                selected,
                search: None,
            });
        }
    }

    fn handle_picker_key(&mut self, app: &mut App, key: KeyEvent, mut picker: SwapPicker) {
        let searching = picker.search.is_some();
        let (code, step) = if searching { (key.code, 1) } else { crate::app::navigation_key(key, app.scroll.visible_rows.get()) };
        match code {
            KeyCode::Esc if searching => {
                picker.search = None;
                picker.selected = 0;
            }
            KeyCode::Esc | KeyCode::Char('h') if !searching => return,
            KeyCode::Up => picker.selected = picker.selected.saturating_sub(step),
            KeyCode::Char('k') if !searching => picker.selected = picker.selected.saturating_sub(1),
            KeyCode::Down => picker.selected = (picker.selected + step).min(picker.options().count().saturating_sub(1)),
            KeyCode::Char('j') if !searching => picker.selected = (picker.selected + 1).min(picker.options().count().saturating_sub(1)),
            KeyCode::Char('/') if !searching => {
                picker.search = Some(String::new());
                picker.selected = 0;
            }
            KeyCode::Char('u') if searching && key.modifiers == KeyModifiers::CONTROL => picker.update_search(String::clear),
            KeyCode::Backspace if searching => picker.update_search(|search| {
                search.pop();
            }),
            KeyCode::Enter | KeyCode::Char('l') if key.code == KeyCode::Enter || !searching => {
                if let Some((_, _, _, choice)) = picker.options().nth(picker.selected) {
                    match choice {
                        SwapChoice::PayAsset(index) => self.select_pay_asset(app, *index),
                        SwapChoice::ReceiveAsset { index, recipient } => self.select_receive_asset(app, *index, recipient),
                        SwapChoice::Recipient(recipient) if recipient != &self.recipient => {
                            self.recipient.clone_from(recipient);
                            self.session = GemSwapSession::default();
                            self.change_input(app);
                        }
                        SwapChoice::Provider(provider) => self.session = self.session.on_provider_selected(*provider),
                        SwapChoice::Recipient(_) => {}
                    }
                    return;
                }
            }
            KeyCode::Char(ch) if searching && !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => picker.update_search(|search| search.push(ch)),
            _ => {}
        }
        self.picker = Some(picker);
    }

    pub(crate) fn title(&self) -> &'static str {
        match self.stage {
            SwapStage::Input => "Swap",
            SwapStage::HighImpact { .. } => "High price impact",
            SwapStage::Preparing { .. } => "Preparing swap",
            SwapStage::Confirm { .. } => "Review swap",
            SwapStage::Submitting => "Submitting swap",
        }
    }

    pub(crate) fn browser_fields(&self, app: &App) -> [(SwapField, &'static str, String); 6] {
        self.input_fields(app).map(|(field, label, value)| {
            let value = match field {
                SwapField::Amount => self.amount.clone(),
                SwapField::Slippage => self.slippage.clone(),
                _ => value,
            };
            (field, label, value)
        })
    }

    pub(crate) fn select_browser_field(&mut self, field: SwapField) {
        self.field = field as usize;
    }

    pub(crate) fn browser_confirmation(&self) -> Option<&'static str> {
        match &self.stage {
            SwapStage::HighImpact { .. } => Some("Accept high price impact"),
            SwapStage::Confirm { .. } if self.error.is_some() => Some("Retry review"),
            SwapStage::Confirm { .. } => Some("Sign and submit swap"),
            _ => None,
        }
    }

    pub(crate) fn focused_field(&self) -> SwapField {
        SwapField::FIELDS[self.field]
    }

    pub(crate) fn recipient_address(&self) -> Option<&str> {
        self.recipient.as_ref().map(|recipient| recipient.address.as_str())
    }

    pub(crate) fn input_fields(&self, app: &App) -> [(SwapField, &'static str, String); 6] {
        let amount = if self.amount.is_empty() { "_" } else { self.amount.as_str() };
        let amount = if let Some(fiat) = &self.fiat {
            let equivalent = self
                .session
                .pay_value
                .as_ref()
                .and_then(|value| BigNumberFormatter::plain_value(value, self.pay().decimals).ok())
                .map(|value| format!(" ≈ {value} {}", self.pay().symbol))
                .unwrap_or_default();
            format!("{amount} {}{equivalent}", fiat.currency.symbol())
        } else {
            amount.to_owned()
        };
        let available = crate::ui::balance_text(app.balances_hidden, || amount_text(self.available(app), self.pay().decimals));
        let wallet = self.recipient.as_ref().map_or(&self.wallet.name, |recipient| &recipient.name);
        let provider = self.session.selected_quote.as_ref().map(|quote| quote.data.provider.id.name()).unwrap_or("Auto");
        let slippage = if self.slippage.is_empty() { "Auto".into() } else { format!("{}%", self.slippage) };
        [
            (SwapField::Pay, "Pay asset", asset_label(self.pay())),
            (SwapField::Amount, "Amount", format!("{amount}  (available {available} {})", self.pay().symbol)),
            (SwapField::Receive, "Receive asset", asset_label(self.receive())),
            (SwapField::Recipient, "Receive wallet", wallet.clone()),
            (SwapField::Provider, "Provider", provider.to_string()),
            (SwapField::Slippage, "Slippage", slippage),
        ]
    }

    pub(crate) fn details(&self, app: &App) -> Vec<String> {
        let mut lines = vec![];
        match &self.stage {
            SwapStage::Input => {
                if let Some(quote) = self.quote_for_review(app) {
                    let summary = self.summary(app, &quote);
                    lines.extend(self.quote_lines(app, &summary));
                } else if self.session.quote().is_some() || matches!(self.session.quote_phase, GemSwapQuotePhase::Loading { .. }) {
                    lines.push("Requesting provider quotes…".into());
                } else if let GemSwapQuotePhase::Failed { error, .. } = &self.session.quote_phase {
                    lines.push(error.to_string());
                }
                if self.slippage_bps().ok().flatten().is_some_and(|value| value >= get_swap_config().high_slippage_warning_bps) {
                    lines.push("High slippage. Check the minimum received before signing.".into());
                }
            }
            SwapStage::HighImpact { quote, .. } => {
                lines.push("High price impact. The quoted output is substantially below the input’s market value.".into());
                lines.extend(self.quote_lines(app, &self.summary(app, quote)));
            }
            SwapStage::Preparing { .. } => lines.push("Preparing the selected route and checking the network fee…".into()),
            SwapStage::Confirm { prepared, .. } => {
                let input = &prepared.input;
                let confirm = &input.confirm;
                if let Some(quote) = &input.swap_quote {
                    lines.push(format!("{} · {}", input.wallet.name, quote.data.provider.id.name()));
                    lines.push(format!("Pay  {}", swap_amount(app, self.pay(), &input.value)));
                    lines.push(format!("From  {}", confirm.input.from.address));
                    let wallet = prepared.recipient.as_ref().map_or(input.wallet.name.as_str(), |recipient| recipient.name.as_str());
                    lines.push(format!("Receive on {} · {wallet}", self.receive().chain()));
                    lines.push(confirm.input.transfer.recipient.address.clone());
                    lines.extend(self.quote_lines(app, &self.summary(app, quote)));
                }
                let fee_asset = self
                    .assets
                    .iter()
                    .find(|asset| asset.id == confirm.fee.fee_asset)
                    .cloned()
                    .or_else(|| confirm.fee.fee_asset.is_native().then(|| Asset::from_chain(confirm.fee.fee_asset.chain)));
                lines.push(match fee_asset {
                    Some(asset) => format!("Network fee  {}", swap_amount(app, &asset, &confirm.fee.fee)),
                    None => format!("Network fee  {} atomic units ({})", confirm.fee.fee, confirm.fee.fee_asset),
                });
                if let Ok(swap) = confirm.input.transfer.input_type.get_swap_data() {
                    if let Some(approval) = &swap.data.approval {
                        let amount = if approval.is_unlimited { "unlimited".into() } else { amount_text(&approval.value, self.pay().decimals) };
                        lines.push(format!("Approval  {amount} {} to {}", self.pay().symbol, approval.spender));
                    }
                    if let Some(permit) = &swap.data.permit2 {
                        lines.push(format!("Permit2  {} {} to {}", amount_text(&permit.value, self.pay().decimals), self.pay().symbol, permit.spender));
                    }
                    if swap.data.data_type.has_fixed_value()
                        && self.pay().chain().chain_type() == primitives::ChainType::Ethereum
                        && if self.pay().id.is_token() {
                            swap.data.value > BigUint::ZERO
                        } else {
                            Some(&swap.data.value) != input.value.to_biguint().as_ref()
                        }
                    {
                        let coin = Asset::from_chain(self.pay().chain());
                        lines.push(format!("Native amount sent with swap  {} {}", amount_text(&swap.data.value, coin.decimals), coin.symbol));
                    }
                    lines.push(format!("Transaction target  {}", swap.data.to));
                    if let Some(memo) = &swap.data.memo {
                        lines.push(format!("Memo  {memo}"));
                    }
                }
            }
            SwapStage::Submitting => lines.push("Signing and submitting the selected swap…".into()),
        }
        if let Some(error) = &self.error {
            lines.push(error.clone());
        }
        lines
    }

    pub(crate) fn footer(&self) -> &'static str {
        match self.stage {
            SwapStage::Input => "[F2] 25%  [F3] 50%  [m/F4] Max  [f] Fiat/crypto\n[Ctrl+P] Wallet  [Ctrl+R] Refresh",
            SwapStage::HighImpact { .. } => "[Enter] Continue  [Esc] Back",
            SwapStage::Preparing { .. } => "[Esc] Back",
            SwapStage::Confirm { .. } if self.scroll < self.scroll_end.get() => "[↑/↓] Scroll  [Enter] Read remaining details  [Esc] Back",
            SwapStage::Confirm { .. } if self.error.is_some() => "[↑/↓] Scroll  [Enter] Retry review  [Esc] Back",
            SwapStage::Confirm { .. } => "[↑/↓] Scroll  [Enter] Sign and submit  [Esc] Back",
            SwapStage::Submitting => "Waiting for the network…",
        }
    }

    fn quote_lines(&self, app: &App, summary: &GemSwapQuoteSummary) -> Vec<String> {
        let asset = self.receive();
        let mut lines = vec![
            format!("Estimated receive  {}", swap_amount(app, asset, &summary.quote.to_value)),
            format!(
                "Minimum received  {} {}  ·  Slippage {}%",
                amount_text(&summary.min_receive_value, asset.decimals),
                asset.symbol,
                f64::from(summary.quote.slippage_bps) / 100.0
            ),
        ];
        if let Some(rate) = &summary.rate {
            lines.push(format!("Rate  1 {} ≈ {:.6} {}", self.pay().symbol, rate.direct.value.value, asset.symbol));
        }
        if let Some(impact) = &summary.price_impact_row
            && impact.shows_in_summary
        {
            lines.push(format!("Price impact {:+.2}%", impact.value.value));
        }
        if let Some(seconds) = summary.quote.eta_in_seconds {
            lines.push(format!("Estimated time  {seconds} s"));
        }
        lines
    }
}

impl App {
    pub(crate) fn portfolio_swap_holding<'a>(&self, groups: &'a [PortfolioGroup]) -> Option<&'a ChainHolding> {
        groups.get(self.portfolio_selected)?.holdings.iter().find(|holding| self.can_swap_from(&holding.asset.id, &holding.address))
    }

    pub(crate) fn can_swap_from(&self, pay: &AssetId, address: &str) -> bool {
        let Some(wallet) = self.active_wallet.as_ref().filter(|wallet| wallet.wallet_type != WalletType::View) else {
            return false;
        };
        if self.swap_submitting
            || !self.wallet_service.is_unlocked()
            || !pay.chain.is_swap_supported()
            || !self.assets.iter().any(|asset| &asset.id == pay)
            || !wallet.accounts.iter().any(|account| account.chain == pay.chain && account.address == address)
        {
            return false;
        }
        let eligible = |asset: &Asset| asset.chain().is_swap_supported();
        self.assets
            .iter()
            .filter(|asset| eligible(asset))
            .any(|asset| wallet.account(asset.chain()).is_some() && self.network.swap.supports_pair(pay, &asset.id, false))
            || self.wallets.iter().filter(|other| other.id != wallet.id).any(|other| {
                self.store.wallet_assets(&other.id).iter().filter(|asset| eligible(asset)).any(|asset| {
                    let network = asset.chain();
                    self.network.swap.supports_pair(pay, &asset.id, true) && self.wallet_recipient_addresses(other, network).iter().any(|address| parse_address(address.trim(), network).is_some())
                })
            })
    }

    pub(crate) fn open_swap(&mut self, pay: (AssetId, String)) {
        if self.swap_submitting {
            self.set_status("A swap is already being submitted", true);
            return;
        }
        let Some(mut wallet) = self.active_wallet.clone().filter(|wallet| wallet.wallet_type != WalletType::View) else {
            self.set_status("Swaps require a wallet that can sign", true);
            return;
        };
        if !self.wallet_service.is_unlocked() {
            self.set_status("Unlock the wallet to open Swap", true);
            return;
        }
        let mut assets = self.assets.iter().filter(|asset| asset.chain().is_swap_supported() && wallet.account(asset.chain()).is_some()).cloned().collect::<Vec<_>>();
        let pay_asset_count = assets.len();
        if pay_asset_count == 0 {
            self.set_status("Enable a pay asset before swapping", true);
            return;
        }
        let (pay_asset, address) = pay;
        if let Some(index) = wallet.accounts.iter().position(|account| account.chain == pay_asset.chain && account.address == address) {
            wallet.accounts.swap(0, index);
        }
        let Some(pay_index) = assets.iter().position(|asset| asset.id == pay_asset) else { return };
        let mut asset_indices: HashMap<_, _> = assets.iter().enumerate().map(|(index, asset)| (asset.id.clone(), index)).collect();
        let mut receive_wallet_assets = vec![ReceiveWalletAssets {
            name: wallet.name.clone(),
            assets: (0..pay_asset_count).map(|index| (index, None)).collect(),
        }];
        for other in self.wallets.iter().filter(|other| other.id != wallet.id) {
            let mut wallet_assets = Vec::new();
            for asset in self.store.wallet_assets(&other.id).into_iter().filter(|asset| asset.chain().is_swap_supported()) {
                let network = asset.chain();
                if let Some(address) = self.wallet_recipient_addresses(other, network).into_iter().find(|address| parse_address(address.trim(), network).is_some()) {
                    let index = *asset_indices.entry(asset.id.clone()).or_insert_with(|| {
                        let index = assets.len();
                        assets.push(asset);
                        index
                    });
                    wallet_assets.push((
                        index,
                        Some(SwapRecipient {
                            wallet_id: other.id.clone(),
                            name: other.name.clone(),
                            address,
                        }),
                    ));
                }
            }
            if !wallet_assets.is_empty() {
                receive_wallet_assets.push(ReceiveWalletAssets {
                    name: other.name.clone(),
                    assets: wallet_assets,
                });
            }
        }
        if assets.len() < 2 {
            self.set_status("Enable a receive network or add another asset before swapping", true);
            return;
        }
        let destination = receive_wallet_assets.iter().flat_map(|wallet| &wallet.assets).find(|(index, recipient)| {
            let asset = &assets[*index].id;
            self.network.swap.supports_pair(&pay_asset, asset, recipient.is_some())
        });
        let Some((receive, recipient)) = destination.cloned() else { return };
        self.swap_request += 1;
        let slippage = self.swap_slippage();
        let service = self.network.swap.clone();
        let events = self.event_tx.clone();
        let request = self.swap_request;
        let suggestion_wallet = wallet.clone();
        tokio::spawn(async move {
            let result = service.suggest_pair(suggestion_wallet, Some(pay_asset)).await;
            let _ = events.send(BackgroundEvent::Swap(request, SwapEvent::Suggested(result)));
        });
        self.modal = Some(Modal::Swap(Box::new(SwapForm {
            wallet,
            assets,
            pay_asset_count,
            receive_wallet_assets,
            pay: pay_index,
            receive,
            recipient,
            field: SwapField::Amount as usize,
            picker: None,
            amount: String::new(),
            fiat: None,
            slippage,
            session: GemSwapSession::default(),
            stage: SwapStage::Input,
            error: None,
            request: self.swap_request,
            quote_at: None,
            first_quote_at: None,
            refresh_at: None,
            scroll: 0,
            scroll_end: Cell::new(0),
        })));
    }

    fn swap_slippage(&self) -> String {
        gemstone::services::preferences::GemPreferencesStore::get(self.store.as_ref(), "swap_slippage".into()).unwrap_or_default()
    }

    pub(crate) fn paste_swap_amount(&mut self, text: &str) -> bool {
        let Some(Modal::Swap(mut form)) = self.modal.take_if(|modal| matches!(modal, Modal::Swap(_))) else { return false };
        if let Some(picker) = &mut form.picker {
            picker.update_search(|search| search.push_str(text.trim()));
        } else if matches!(form.stage, SwapStage::Input) {
            match SwapField::FIELDS[form.field] {
                SwapField::Amount => {
                    let pasted = if form.fiat.is_some() {
                        FiatInput::paste(text)
                    } else {
                        Ok(number_format().sanitize(text.trim().to_string(), Some(form.pay().decimals as usize), Some(30)))
                    };
                    match pasted {
                        Ok(amount) => {
                            form.amount = amount;
                            form.change_input(self);
                        }
                        Err(error) => {
                            form.amount.clear();
                            form.change_input(self);
                            form.error = Some(error.into());
                        }
                    }
                }
                SwapField::Slippage => {
                    form.slippage = number_format().sanitize(text.trim().to_string(), Some(2), Some(2));
                    form.change_input(self);
                }
                _ => {}
            }
        }
        self.modal = Some(Modal::Swap(form));
        true
    }

    pub(crate) fn handle_swap_key(&mut self, key: KeyEvent, mut form: Box<SwapForm>) {
        if let Some(picker) = form.picker.take() {
            form.handle_picker_key(self, key, picker);
            self.modal = Some(Modal::Swap(form));
            return;
        }
        let (navigation, step) = crate::app::navigation_key(key, self.scroll.visible_rows.get());
        match &form.stage {
            SwapStage::Input => {
                let field = SwapField::FIELDS[form.field];
                match key.code {
                    KeyCode::Esc | KeyCode::Char('h') => return,
                    KeyCode::Tab => form.field = (form.field + 1) % SwapField::FIELDS.len(),
                    KeyCode::BackTab => form.field = (form.field + SwapField::FIELDS.len() - 1) % SwapField::FIELDS.len(),
                    KeyCode::Down | KeyCode::Char('j') => form.field = (form.field + 1).min(SwapField::FIELDS.len() - 1),
                    KeyCode::Up | KeyCode::Char('k') => form.field = form.field.saturating_sub(1),
                    KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        form.field = SwapField::Recipient as usize;
                        form.open_picker(self, SwapField::Recipient);
                    }
                    KeyCode::Char('f') if field == SwapField::Amount && key.modifiers.is_empty() => {
                        form.fiat = if form.fiat.is_some() { None } else { Some(FiatInput::new(self, form.pay().id.clone())) };
                        form.amount.clear();
                        form.change_input(self);
                    }
                    KeyCode::F(2) | KeyCode::F(3) | KeyCode::F(4) | KeyCode::Char('m') => {
                        let percent = match key.code {
                            KeyCode::F(2) => 25,
                            KeyCode::F(3) => 50,
                            _ => 100,
                        };
                        form.fiat = None;
                        form.amount = amount_text(amount_for_percent(&form.available(self), percent), form.pay().decimals);
                        form.change_input(self);
                    }
                    KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => form.quote_round(self),
                    KeyCode::Enter | KeyCode::Char('l') if field == SwapField::Review => {
                        if form.refresh_fiat_input(self) {
                            self.modal = Some(Modal::Swap(form));
                            return;
                        }
                        if let Some((quote, quoted_at)) = form.quote_for_review(self).zip(form.quote_at) {
                            let summary = form.summary(self, &quote);
                            if quoted_at.elapsed() >= quote.data.provider.id.mode().quote_lifetime() {
                                form.quote_round(self);
                            } else if summary.price_impact_row.is_some_and(|row| row.warning.is_some()) {
                                form.stage = SwapStage::HighImpact { quote: Box::new(quote), quoted_at };
                            } else {
                                form.prepare(self, quote, quoted_at);
                            }
                        } else if form.session.input.is_some() && form.session.quote().is_none() && !matches!(form.session.quote_phase, GemSwapQuotePhase::Loading { .. }) {
                            form.quote_round(self);
                        } else if form.amount.is_empty() {
                            form.error = Some("Enter an amount to get a quote".into());
                        }
                    }
                    KeyCode::Enter | KeyCode::Char('l') if matches!(field, SwapField::Pay | SwapField::Receive | SwapField::Recipient | SwapField::Provider) => form.open_picker(self, field),
                    KeyCode::Enter | KeyCode::Char('l') => form.field = (form.field + 1).min(SwapField::FIELDS.len() - 1),
                    _ if matches!(field, SwapField::Amount | SwapField::Slippage) => {
                        let decimals = if field == SwapField::Amount { form.pay().decimals as usize } else { 2 };
                        let text = if field == SwapField::Amount { &mut form.amount } else { &mut form.slippage };
                        let previous = text.clone();
                        match key.code {
                            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => text.clear(),
                            KeyCode::Backspace => {
                                text.pop();
                            }
                            KeyCode::Char(ch) if key.modifiers.is_empty() && (ch.is_ascii_digit() || ch == '.' || (field == SwapField::Amount && form.fiat.is_some() && matches!(ch, ',' | '-' | '+' | 'e'))) => {
                                text.push(ch);
                                if field == SwapField::Slippage || form.fiat.is_none() {
                                    *text = number_format().sanitize(text.clone(), Some(decimals), Some(if field == SwapField::Slippage { 2 } else { 30 }));
                                }
                            }
                            _ => {}
                        }
                        if *text != previous {
                            form.change_input(self);
                        }
                    }
                    _ => {}
                }
            }
            SwapStage::HighImpact { quote, quoted_at } => match key.code {
                KeyCode::Esc | KeyCode::Char('h') => form.stage = SwapStage::Input,
                KeyCode::Enter if quoted_at.elapsed() < quote.data.provider.id.mode().quote_lifetime() => {
                    let (quote, quoted_at) = (*quote.clone(), *quoted_at);
                    if !form.refresh_fiat_input(self) {
                        form.prepare(self, quote, quoted_at);
                    }
                }
                KeyCode::Enter => {
                    form.stage = SwapStage::Input;
                    form.quote_round(self);
                }
                _ => {}
            },
            SwapStage::Preparing { .. } if matches!(key.code, KeyCode::Esc | KeyCode::Char('h')) => {
                form.stage = SwapStage::Input;
                form.change_input(self);
            }
            SwapStage::Confirm { prepared, loaded_at } => match navigation {
                KeyCode::Up | KeyCode::Char('k') => form.scroll = form.scroll.saturating_sub(step as u16),
                KeyCode::Down | KeyCode::Char('j') => form.scroll = form.scroll.saturating_add(step as u16).min(form.scroll_end.get()),
                KeyCode::Enter if form.scroll < form.scroll_end.get() => form.scroll = form.scroll_end.get(),
                KeyCode::Esc | KeyCode::Char('h') => {
                    form.stage = SwapStage::Input;
                    form.scroll = 0;
                    form.change_input(self);
                }
                KeyCode::Enter if prepared.expired(Instant::now()) || loaded_at.elapsed() >= CONFIRM_REFRESH || form.error.is_some() => {
                    form.refresh_review(self, *prepared.clone());
                }
                KeyCode::Enter => form.submit(self, *prepared.clone()),
                _ => {}
            },
            SwapStage::Preparing { .. } | SwapStage::Submitting => {}
        }
        self.modal = Some(Modal::Swap(form));
    }

    pub(crate) fn tick_swaps(&mut self) {
        let now = Instant::now();
        if now >= self.swap_poll_after && !self.swap_poll_running {
            self.swap_poll_after = now + STATUS_REFRESH;
            if let Some(wallet) = self.active_wallet.clone().filter(|wallet| self.store.pending_transactions(&wallet.id).next().is_some()) {
                self.swap_poll_running = true;
                let network = self.network.clone();
                let events = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = network.refresh_pending_transactions(wallet).await;
                    let _ = events.send(BackgroundEvent::Swap(0, SwapEvent::Status(result)));
                });
            }
        }
        let Some(Modal::Swap(mut form)) = self.modal.take_if(|modal| matches!(modal, Modal::Swap(_))) else { return };
        match &form.stage {
            SwapStage::Input => {
                if let Some((first, input)) = form.first_quote_at.zip(form.session.input.as_ref()) {
                    let wait = get_swap_config().quote_round.timing(input.request.pay_asset_id.chain, input.request.receive_asset_id.chain).first_quote_wait_ms;
                    if now.saturating_duration_since(first) >= Duration::from_millis(wait) {
                        form.session = form.session.on_first_quote_wait_ended(input.request.clone());
                        form.first_quote_at = None;
                    }
                }
                if form.picker.is_none() && form.refresh_at.is_some_and(|time| now >= time) && form.session.refreshes_quotes(true) {
                    form.quote_round(self);
                }
            }
            SwapStage::Confirm { prepared, loaded_at } if form.error.is_none() && (prepared.expired(now) || now.saturating_duration_since(*loaded_at) >= CONFIRM_REFRESH) => {
                form.refresh_review(self, *prepared.clone());
            }
            _ => {}
        }
        self.modal = Some(Modal::Swap(form));
    }

    pub(crate) fn handle_swap_event(&mut self, id: u64, event: SwapEvent) {
        let event = match event {
            SwapEvent::Status(result) => {
                self.swap_poll_running = false;
                match result {
                    Ok(messages) if !messages.is_empty() => {
                        self.notify_activity(messages.join(" · "));
                        self.reload_active_wallet_data();
                        if self.wallet_service.is_unlocked() {
                            self.spawn_refresh_balances();
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        self.reload_active_wallet_data();
                        self.set_status(format!("Could not refresh transaction status: {error}"), true);
                    }
                }
                return;
            }
            SwapEvent::Submitted(result) => {
                self.swap_submitting = false;
                self.swap_poll_after = Instant::now();
                self.reload_active_wallet_data();
                if matches!(&self.modal, Some(Modal::Swap(form)) if form.request == id) {
                    self.modal = None;
                }
                match result {
                    Ok(hashes) => self.set_status(format!("Swap submitted  {}", hashes.last().map(String::as_str).unwrap_or_default()), false),
                    Err(error) => self.set_status(error, true),
                }
                if self.wallet_service.is_unlocked() {
                    self.spawn_refresh_balances();
                }
                return;
            }
            other => other,
        };
        let Some(Modal::Swap(form)) = &mut self.modal else { return };
        if form.request != id {
            return;
        }
        match event {
            SwapEvent::Suggested(Ok(Some(pair))) if form.is_input() && form.picker.is_none() => {
                if let Some(receive) = pair.receive_asset_id
                    && let Some(index) = form.assets.iter().position(|asset| asset.id == receive)
                {
                    let recipient = default_receive_recipient(&form.receive_wallet_assets, index);
                    if self.network.swap.supports_pair(&form.pay().id, &receive, recipient.is_some()) {
                        form.receive = index;
                        form.recipient = recipient;
                    }
                }
            }
            SwapEvent::Providers(Ok(result)) if matches!(form.stage, SwapStage::Input) => {
                if let Some(input) = &form.session.input {
                    form.session = form.session.on_quotes_requested(input.request.clone(), result.providers);
                }
            }
            SwapEvent::Providers(Err(error)) if matches!(form.stage, SwapStage::Input) => {
                if let Some(input) = &form.session.input {
                    form.session = form.session.on_quotes_failed(input.request.clone(), error);
                }
            }
            SwapEvent::Answer(request, answer) if matches!(form.stage, SwapStage::Input) => {
                if matches!(*answer, GemSwapProviderAnswer::Quote { .. }) && form.first_quote_at.is_none() && form.session.answers.as_ref().is_some_and(|answers| !answers.first_quote_wait_ended) {
                    form.first_quote_at = Some(Instant::now());
                }
                form.session = form.session.on_provider_answer(request, *answer);
            }
            SwapEvent::Prepared(Ok(prepared)) if matches!(form.stage, SwapStage::Preparing { .. }) => {
                form.scroll = 0;
                form.stage = SwapStage::Confirm { prepared, loaded_at: Instant::now() };
            }
            SwapEvent::Prepared(Err(error)) if matches!(form.stage, SwapStage::Preparing { .. }) => {
                let stage = std::mem::replace(&mut form.stage, SwapStage::Input);
                if let SwapStage::Preparing { previous: Some(prepared) } = stage {
                    form.stage = SwapStage::Confirm { prepared, loaded_at: Instant::now() };
                }
                form.error = Some(error);
            }
            _ => {}
        }
    }
}

use std::cell::Cell;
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
use primitives::{Asset, AssetId, ChainAsset, TransactionType, Wallet, WalletType};

use crate::app::{App, BackgroundEvent, Modal};
use crate::network::PreparedSwap;

const QUOTE_DEBOUNCE: Duration = Duration::from_millis(300);
const QUOTE_REFRESH: Duration = Duration::from_secs(30);
const STATUS_REFRESH: Duration = Duration::from_secs(15);
const CONFIRM_REFRESH: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SwapField {
    Pay,
    Receive,
    Amount,
    Slippage,
    Provider,
}

impl SwapField {
    const FIELDS: [Self; 5] = [Self::Pay, Self::Receive, Self::Amount, Self::Slippage, Self::Provider];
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
    pay: usize,
    receive: usize,
    field: usize,
    amount: String,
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
    Status(Result<bool, String>),
}

fn number_format() -> GemNumberFormat {
    GemNumberFormat { decimal_separator: ".".into() }
}

fn amount_text(value: impl std::fmt::Display, decimals: u32) -> String {
    BigNumberFormatter::value(value, decimals).unwrap_or_else(|_| "Unavailable".into())
}

fn asset_label(asset: &Asset) -> String {
    format!("{} · {}", asset.symbol, ChainAsset::from_chain(asset.chain()).network_name)
}

impl SwapForm {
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
        let slippage = match self.slippage_bps() {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error.into());
                self.session = GemSwapSession::default();
                self.refresh_at = None;
                return;
            }
        };
        let preferred = self.session.selected_provider;
        self.session = self
            .session
            .on_input_changed(self.amount.clone(), Some(self.pay().clone()), Some(self.receive().clone()), available.clone(), slippage, number_format());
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

    fn quote_round(&mut self, app: &mut App) {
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
        tokio::spawn(async move {
            let result = service.quote_providers(&wallet, &assets.0, &assets.1, &input);
            let _ = events.send(BackgroundEvent::Swap(request, SwapEvent::Providers(result.clone())));
            let Ok(result) = result else { return };
            let mut quotes = result.providers.into_iter().map(|provider| service.quote(&result.request, provider)).collect::<FuturesUnordered<_>>();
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
        tokio::spawn(async move {
            let result = network.prepare_swap(&wallet, quote, assets, quoted_at).await.map(Box::new);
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

    fn select_asset(&mut self, app: &mut App, field: SwapField, forward: bool) {
        let (selected, other) = if field == SwapField::Pay { (self.pay, self.receive) } else { (self.receive, self.pay) };
        let len = self.assets.len();
        let next = |index| if forward { (index + 1) % len } else { (index + len - 1) % len };
        let changed = next(selected);
        if changed == other {
            std::mem::swap(&mut self.pay, &mut self.receive);
            self.amount.clear();
        } else if field == SwapField::Pay {
            self.pay = changed;
            self.amount.clear();
        } else {
            self.receive = changed;
        }
        self.session = GemSwapSession::default();
        self.change_input(app);
    }

    fn select_provider(&mut self, forward: bool) {
        let providers: Vec<SwapperProvider> = self.session.quotes.iter().flat_map(|result| result.quotes.iter().map(|quote| quote.data.provider.id)).collect();
        let len = providers.len();
        if len == 0 {
            return;
        }
        let current = self.session.selected_quote.as_ref().and_then(|quote| providers.iter().position(|provider| *provider == quote.data.provider.id)).unwrap_or(0);
        let next = if forward { (current + 1) % len } else { (current + len - 1) % len };
        self.session = self.session.on_provider_selected(providers[next]);
    }

    pub fn lines(&self, app: &App) -> Vec<String> {
        let mut lines = vec![];
        match &self.stage {
            SwapStage::Input => {
                let label = |field| if SwapField::FIELDS[self.field] == field { ">" } else { " " };
                let asset_field = |field, asset: &Asset, pos: usize| format!("{} {}   ({}/{})", label(field), asset_label(asset), pos + 1, self.assets.len());
                lines.push(format!("Pay    {}", asset_field(SwapField::Pay, self.pay(), self.pay)));
                lines.push(format!("Receive{}", asset_field(SwapField::Receive, self.receive(), self.receive)));
                lines.push(format!(
                    "{} Amount  {}  (available {} {})",
                    label(SwapField::Amount),
                    self.amount,
                    amount_text(self.available(app), self.pay().decimals),
                    self.pay().symbol
                ));
                let slippage = if self.slippage.is_empty() { "Auto".into() } else { format!("{}%", self.slippage) };
                lines.push(format!("{} Slippage  {}", label(SwapField::Slippage), slippage));
                if let Some(quote) = self.quote_for_review(app) {
                    let summary = self.summary(app, &quote);
                    lines.push(format!(
                        "{} Provider  {} ({})",
                        label(SwapField::Provider),
                        quote.data.provider.id.name(),
                        self.session.quotes.as_ref().map_or(0, |result| result.quotes.len())
                    ));
                    lines.extend(self.quote_lines(&summary));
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
                lines.extend(self.quote_lines(&self.summary(app, quote)));
            }
            SwapStage::Preparing { .. } => lines.push("Preparing the selected route and checking the network fee…".into()),
            SwapStage::Confirm { prepared, .. } => {
                let input = &prepared.input;
                let confirm = &input.confirm;
                if let Some(quote) = &input.swap_quote {
                    lines.push(format!("{} · {}", input.wallet.name, quote.data.provider.id.name()));
                    lines.push(format!("Pay  {} {}", amount_text(&input.value, self.pay().decimals), asset_label(self.pay())));
                    lines.push(format!("From  {}", confirm.input.from.address));
                    lines.push(format!("Receive on {}  {}", self.receive().chain(), confirm.input.transfer.recipient.address));
                    lines.extend(self.quote_lines(&self.summary(app, quote)));
                }
                let fee_asset = self
                    .assets
                    .iter()
                    .find(|asset| asset.id == confirm.fee.fee_asset)
                    .cloned()
                    .or_else(|| confirm.fee.fee_asset.is_native().then(|| Asset::from_chain(confirm.fee.fee_asset.chain)));
                lines.push(match fee_asset {
                    Some(asset) => format!("Network fee  {} {}", amount_text(&confirm.fee.fee, asset.decimals), asset_label(&asset)),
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
            SwapStage::Input => "Tab fields · ↑/↓ assets or provider · F2 25% · F3 50% · F4 Max · Enter review · Ctrl+R refresh · Esc close",
            SwapStage::HighImpact { .. } => "Enter continue · Esc back",
            SwapStage::Preparing { .. } => "Esc back",
            SwapStage::Confirm { .. } if self.scroll < self.scroll_end.get() => "↑/↓ scroll · Enter read remaining details · Esc back",
            SwapStage::Confirm { .. } if self.error.is_some() => "↑/↓ scroll · Enter retry review · Esc back",
            SwapStage::Confirm { .. } => "↑/↓ scroll · Enter sign and submit · Esc back",
            SwapStage::Submitting => "Waiting for the network…",
        }
    }

    fn quote_lines(&self, summary: &GemSwapQuoteSummary) -> Vec<String> {
        let asset = self.receive();
        let mut lines = vec![
            format!("Estimated receive  {} {}", amount_text(&summary.quote.to_value, asset.decimals), asset_label(asset)),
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
    pub(crate) fn open_swap(&mut self, pay: Option<(AssetId, String)>, receive_hint: Option<AssetId>) {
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
        let assets = self.assets.iter().filter(|asset| asset.chain().is_swap_supported() && wallet.account(asset.chain()).is_some()).cloned().collect::<Vec<_>>();
        if assets.len() < 2 {
            self.set_status("Enable a receive network or add another asset before swapping", true);
            return;
        }
        if let Some((asset, address)) = &pay
            && let Some(index) = wallet.accounts.iter().position(|account| account.chain == asset.chain && &account.address == address)
        {
            wallet.accounts.swap(0, index);
        }
        let pay_index = pay
            .as_ref()
            .and_then(|(id, _)| assets.iter().position(|asset| &asset.id == id))
            .or_else(|| {
                assets.iter().position(|asset| {
                    wallet
                        .account(asset.chain())
                        .and_then(|account| self.holding_balance(asset, &account.address))
                        .is_some_and(|balance| balance.balance.available > BigUint::ZERO)
                })
            })
            .unwrap_or(0);
        let receive_index = receive_hint.and_then(|id| assets.iter().position(|asset| asset.id == id && asset.id != assets[pay_index].id));
        let receive = receive_index.unwrap_or_else(|| usize::from(pay_index == 0));
        self.swap_request += 1;
        let slippage = self.swap_slippage();
        if receive_index.is_none() {
            let service = self.network.swap.clone();
            let events = self.event_tx.clone();
            let request = self.swap_request;
            let suggestion_wallet = wallet.clone();
            let pay_asset = assets[pay_index].id.clone();
            tokio::spawn(async move {
                let result = service.suggest_pair(suggestion_wallet, Some(pay_asset)).await;
                let _ = events.send(BackgroundEvent::Swap(request, SwapEvent::Suggested(result)));
            });
        }
        self.modal = Some(Modal::Swap(Box::new(SwapForm {
            wallet,
            assets,
            pay: pay_index,
            receive,
            field: 2,
            amount: String::new(),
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
        if matches!(form.stage, SwapStage::Input) {
            match SwapField::FIELDS[form.field] {
                SwapField::Amount => {
                    form.amount = number_format().sanitize(text.trim().to_string(), Some(form.pay().decimals as usize), Some(30));
                    form.change_input(self);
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
        match &form.stage {
            SwapStage::Input => {
                let field = SwapField::FIELDS[form.field];
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Tab => form.field = (form.field + 1) % SwapField::FIELDS.len(),
                    KeyCode::BackTab => form.field = (form.field + SwapField::FIELDS.len() - 1) % SwapField::FIELDS.len(),
                    KeyCode::Up | KeyCode::Down if matches!(field, SwapField::Pay | SwapField::Receive) => form.select_asset(self, field, key.code == KeyCode::Down),
                    KeyCode::Up | KeyCode::Down if field == SwapField::Provider => form.select_provider(key.code == KeyCode::Down),
                    KeyCode::F(2) | KeyCode::F(3) | KeyCode::F(4) => {
                        let percent = match key.code {
                            KeyCode::F(2) => 25,
                            KeyCode::F(3) => 50,
                            _ => 100,
                        };
                        form.amount = amount_text(amount_for_percent(&form.available(self), percent), form.pay().decimals);
                        form.change_input(self);
                    }
                    KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => form.quote_round(self),
                    KeyCode::Enter => {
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
                        }
                    }
                    _ if matches!(field, SwapField::Amount | SwapField::Slippage) => {
                        let decimals = if field == SwapField::Amount { form.pay().decimals as usize } else { 2 };
                        let text = if field == SwapField::Amount { &mut form.amount } else { &mut form.slippage };
                        let previous = text.clone();
                        match key.code {
                            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => text.clear(),
                            KeyCode::Backspace => {
                                text.pop();
                            }
                            KeyCode::Char(ch) if key.modifiers.is_empty() && (ch.is_ascii_digit() || ch == '.') => {
                                text.push(ch);
                                *text = number_format().sanitize(text.clone(), Some(decimals), Some(if field == SwapField::Slippage { 2 } else { 30 }));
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
                KeyCode::Esc => form.stage = SwapStage::Input,
                KeyCode::Enter if quoted_at.elapsed() < quote.data.provider.id.mode().quote_lifetime() => {
                    form.prepare(self, *quote.clone(), *quoted_at);
                }
                KeyCode::Enter => {
                    form.stage = SwapStage::Input;
                    form.quote_round(self);
                }
                _ => {}
            },
            SwapStage::Preparing { .. } if key.code == KeyCode::Esc => {
                form.stage = SwapStage::Input;
                form.change_input(self);
            }
            SwapStage::Confirm { prepared, loaded_at } => match key.code {
                KeyCode::Up => form.scroll = form.scroll.saturating_sub(1),
                KeyCode::Down => form.scroll = form.scroll.saturating_add(1).min(form.scroll_end.get()),
                KeyCode::Enter if form.scroll < form.scroll_end.get() => form.scroll = form.scroll_end.get(),
                KeyCode::Esc => {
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
            if let Some(wallet) = self
                .active_wallet
                .clone()
                .filter(|wallet| self.store.wallet_transactions(&wallet.id).iter().any(|tx| tx.transaction_type == TransactionType::Swap && !tx.state.is_completed()))
            {
                self.swap_poll_running = true;
                let network = self.network.clone();
                let events = self.event_tx.clone();
                tokio::spawn(async move {
                    let result = network.refresh_swaps(wallet).await;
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
                if form.refresh_at.is_some_and(|time| now >= time) && form.session.refreshes_quotes(true) {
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
                    Ok(true) => {
                        self.reload_active_wallet_data();
                        if self.wallet_service.is_unlocked() {
                            self.spawn_refresh_balances();
                        }
                    }
                    Ok(false) => {}
                    Err(error) => {
                        self.reload_active_wallet_data();
                        self.set_status(format!("Could not refresh swap status: {error}"), true);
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
            SwapEvent::Suggested(Ok(Some(pair))) if matches!(form.stage, SwapStage::Input) => {
                if let Some(receive) = pair.receive_asset_id
                    && let Some(index) = form.assets.iter().position(|asset| asset.id == receive && asset.id != form.pay().id)
                {
                    form.receive = index;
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

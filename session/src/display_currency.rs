use gemstone::services::portfolio::wallet::FetchStatus;
use gemstone::services::preferences::GemPreferencesStore;
use num_bigint::BigUint;
use number_formatter::{BigNumberFormatter, Decimal};
use prices::providers::frankfurter::FiatQuote;
use primitives::{Asset, AssetId, Chain};
use serde::{Deserialize, Serialize};

use crate::app::{App, BackgroundEvent, Modal, Tab};
use crate::network::WalletNetwork;

use crate::statistics::native_quote_chain;

const PREFERENCE: &str = "display_currency";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum DisplayCurrency {
    #[default]
    Usd,
    Eur,
    Idr,
    Jpy,
    Asset {
        id: AssetId,
        symbol: String,
    },
    Sat,
}

impl DisplayCurrency {
    fn quote_id(id: AssetId) -> AssetId {
        if id.is_native() { native_quote_chain(id.chain).as_asset_id() } else { id }
    }

    pub fn symbol(&self) -> &str {
        match self {
            Self::Usd => "USD",
            Self::Eur => "EUR",
            Self::Idr => "IDR",
            Self::Jpy => "JPY",
            Self::Sat => "sat",
            Self::Asset { symbol, .. } => symbol,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Asset { id, symbol } => format!("{symbol} · {id}"),
            Self::Sat => "sat · Bitcoin satoshi (BTC)".into(),
            Self::Usd => "USD · US Dollar".into(),
            Self::Eur => "EUR · Euro".into(),
            Self::Idr => "IDR · Indonesian Rupiah".into(),
            Self::Jpy => "JPY · Japanese Yen".into(),
        }
    }

    pub(crate) fn quote_asset(&self) -> Option<AssetId> {
        match self {
            Self::Sat => Some(Chain::Bitcoin.as_asset_id()),
            Self::Asset { id, .. } => Some(id.clone()),
            _ => None,
        }
    }

    pub fn is_fiat(&self) -> bool {
        matches!(self, Self::Usd | Self::Eur | Self::Idr | Self::Jpy)
    }

    pub fn search<'a>(choices: &'a [Self], query: &str) -> Vec<&'a Self> {
        let query = query.trim().to_lowercase();
        choices.iter().filter(|currency| query.is_empty() || currency.label().to_lowercase().contains(&query)).collect()
    }

    pub fn load(store: &crate::storage::LocalStore) -> Self {
        let Some(value) = GemPreferencesStore::get(store, PREFERENCE.into()) else { return Self::default() };
        if value == r#""Monero""# {
            let asset = Asset::from_chain(Chain::Monero);
            return Self::Asset { id: asset.id, symbol: asset.symbol };
        }
        match serde_json::from_str(&value).unwrap_or_default() {
            Self::Asset { id, symbol } => Self::Asset { id: Self::quote_id(id), symbol },
            currency => currency,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FiatInput {
    pub currency: DisplayCurrency,
    asset: AssetId,
}

impl FiatInput {
    pub fn new(app: &App, asset: AssetId) -> Self {
        let currency = if app.display_currency.is_fiat() { app.display_currency.clone() } else { DisplayCurrency::Usd };
        Self { currency, asset }
    }

    pub fn paste(text: &str) -> Result<String, &'static str> {
        let text = text.trim();
        Self::parse(text)?;
        Ok(text.to_owned())
    }

    fn parse(text: &str) -> Result<Decimal, &'static str> {
        let invalid = "Use a positive fiat amount with digits and a decimal point";
        if text.len() > 40 || !text.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.') {
            return Err(invalid);
        }
        text.parse::<Decimal>().ok().filter(|value| !value.is_zero()).ok_or(invalid)
    }

    pub fn value(&self, app: &App, text: &str, asset: &AssetId, decimals: u32) -> Result<BigUint, &'static str> {
        if asset != &self.asset {
            return Err("Pay asset changed. Re-enter the amount");
        }
        let amount = Self::parse(text)?;
        let key = asset.to_string();
        let unavailable = "Refresh prices or press f to enter crypto";
        let price = app.statistics.group.display_price(asset, app.portfolio.prices.get(&key)).ok_or(unavailable)?;
        let age = primitives::DateTime::now().timestamp() - price.updated_at.timestamp();
        if !(0..300).contains(&age) || matches!(app.portfolio.price_statuses.get(&key), Some(FetchStatus::Failed(_))) {
            return Err(unavailable);
        }
        let fx = if self.currency == DisplayCurrency::Usd {
            1.0
        } else {
            app.fiat_rates
                .iter()
                .find(|quote| quote.symbol.as_ref() == self.currency.symbol())
                .filter(|quote| !app.fiat_rates_failed && quote.rate.is_finite() && quote.rate > 0.0)
                .ok_or("Exchange rate unavailable. Press f to enter crypto")?
                .rate
        };
        let usd = price.price.to_string().parse::<Decimal>().map_err(|_| unavailable)?;
        let rate = fx.to_string().parse::<Decimal>().map_err(|_| unavailable)?;
        let price = usd * rate;
        let scale = amount.scale().max(price.scale());
        let units = amount.with_scale(scale + i64::from(decimals));
        let value = units.digits().magnitude() / price.with_scale(scale).digits().magnitude();
        if value == BigUint::ZERO {
            return Err("Amount is below one atomic unit");
        }
        Ok(value)
    }

    pub fn crypto_text(&self, app: &App, text: &str, asset: &AssetId, decimals: u32) -> Result<String, &'static str> {
        let value = self.value(app, text, asset, decimals)?;
        BigNumberFormatter::plain_value(value, decimals).map_err(|_| "Invalid crypto amount")
    }
}

pub struct DisplayRate {
    pub currency: DisplayCurrency,
    pub units_per_usd: Option<f64>,
    pub benchmark_change: Option<f64>,
}

impl DisplayRate {
    pub fn relative_change(&self, change: f64) -> Option<f64> {
        let benchmark = self.benchmark_change?;
        let relative = (change - benchmark) / (1.0 + benchmark / 100.0);
        (change > -100.0 && relative.is_finite()).then_some(relative)
    }

    pub fn pnl(&self, usd: f64, pnl_usd: f64) -> Option<(f64, f64)> {
        let multiplier = self.units_per_usd?;
        let previous = usd - pnl_usd;
        let benchmark_move = previous * (self.benchmark_change? / 100.0);
        let difference = pnl_usd - benchmark_move;
        let amount = if difference.abs() <= 4.0 * f64::EPSILON * usd.abs() { 0.0 } else { difference * multiplier };
        let percentage = if previous > 0.0 && amount != 0.0 { self.relative_change(pnl_usd / previous * 100.0)? } else { 0.0 };
        amount.is_finite().then_some((amount, percentage))
    }
}

impl App {
    pub fn fiat_quote(&self) -> Option<&FiatQuote> {
        if !matches!(self.display_currency, DisplayCurrency::Eur | DisplayCurrency::Idr | DisplayCurrency::Jpy) {
            return None;
        }
        self.fiat_rates.iter().find(|quote| quote.symbol.as_ref() == self.display_currency.symbol())
    }

    pub fn display_rate(&self) -> DisplayRate {
        let fiat = self.fiat_quote();
        let quote = self.display_currency.quote_asset().and_then(|id| {
            let wallet_price = self.portfolio.prices.get(&id.to_string()).filter(|price| price.price.is_finite() && price.price > 0.0);
            if self.tab == Tab::Statistics {
                self.statistics.group.market_price(&id).or(wallet_price)
            } else {
                wallet_price.or_else(|| self.statistics.group.market_price(&id))
            }
        });
        let multiplier = match &self.display_currency {
            DisplayCurrency::Usd => Some(1.0),
            DisplayCurrency::Eur | DisplayCurrency::Idr | DisplayCurrency::Jpy => fiat.map(|quote| quote.rate),
            DisplayCurrency::Sat => quote.map(|price| 100_000_000.0 / price.price),
            DisplayCurrency::Asset { .. } => quote.map(|price| price.price.recip()),
        };
        let history = &self.statistics.history;
        let benchmark_change = match self.display_currency {
            _ if self.tab == Tab::Statistics && history.range != crate::statistics::PnlRange::Day => match &self.display_currency {
                DisplayCurrency::Usd => Some(0.0),
                currency if currency.is_fiat() => fiat.and_then(|current| {
                    let previous = history.historical_fiat(current)?;
                    Some((previous.rate / current.rate - 1.0) * 100.0)
                }),
                currency => quote.and_then(|price| history.change(&currency.quote_asset()?, price.price, None)),
            },
            DisplayCurrency::Usd => Some(0.0),
            DisplayCurrency::Eur | DisplayCurrency::Idr | DisplayCurrency::Jpy => fiat.and_then(FiatQuote::benchmark_change),
            _ => quote.map(|price| price.price_change_percentage_24h).filter(|change| change.is_finite() && *change > -100.0),
        };
        DisplayRate {
            currency: self.display_currency.clone(),
            units_per_usd: multiplier.filter(|n| n.is_finite() && *n > 0.0),
            benchmark_change,
        }
    }

    pub fn display_price_assets(&self) -> Vec<Asset> {
        let mut assets = self.portfolio.assets.clone();
        assets.extend(self.local_scan_asset());
        if let Some(id) = self.display_currency.quote_asset()
            && !assets.iter().any(|a| a.id == id)
        {
            let base = if id.is_native() {
                Some(Asset::from_chain(id.chain))
            } else {
                self.portfolio.wallets.iter().flat_map(|wallet| self.store.wallet_assets(&wallet.id)).find(|a| a.id == id)
            };
            assets.extend(base);
        }
        assets
    }

    pub fn open_display_currency(&mut self) {
        let mut tracked = std::collections::HashMap::new();
        for wallet in &self.portfolio.wallets {
            for asset in self.store.wallet_assets(&wallet.id) {
                if wallet.account(asset.chain()).is_some() {
                    tracked.entry(DisplayCurrency::quote_id(asset.id)).or_insert(asset.symbol);
                }
            }
        }
        if self.portfolio.wallets.iter().any(|wallet| self.store.monero_enabled(&wallet.id)) {
            let asset = Asset::from_chain(Chain::Monero);
            tracked.insert(asset.id, asset.symbol);
        }
        let mut assets: Vec<_> = tracked.into_iter().map(|(id, symbol)| DisplayCurrency::Asset { id, symbol }).collect();
        assets.sort_by_cached_key(DisplayCurrency::label);
        if let Some(index) = assets.iter().position(|asset| matches!(asset, DisplayCurrency::Asset { id, .. } if *id == Chain::Bitcoin.as_asset_id())) {
            assets.insert(index + 1, DisplayCurrency::Sat);
        }
        let mut choices = vec![DisplayCurrency::Usd, DisplayCurrency::Eur, DisplayCurrency::Idr, DisplayCurrency::Jpy];
        choices.extend(assets);
        let selected = choices.iter().position(|c| c == &self.display_currency).unwrap_or_default();
        self.modal = Some(Modal::DisplayCurrency {
            choices,
            selected,
            search: String::new(),
            searching: false,
        });
    }

    pub fn select_display_currency(&mut self, currency: DisplayCurrency) -> Result<(), String> {
        let value = serde_json::to_string(&currency).map_err(|e| e.to_string())?;
        GemPreferencesStore::set(self.store.as_ref(), PREFERENCE.into(), value).map_err(|e| e.to_string())?;
        self.display_currency = currency;
        self.refresh_display_rates();
        if self.display_rate().units_per_usd.is_none() && matches!(self.display_currency, DisplayCurrency::Asset { .. } | DisplayCurrency::Sat) {
            self.spawn_refresh_prices();
        }
        Ok(())
    }

    pub fn refresh_display_rates(&mut self) {
        if self.fiat_rates_pending || !matches!(self.display_currency, DisplayCurrency::Eur | DisplayCurrency::Idr | DisplayCurrency::Jpy) {
            return;
        }
        self.fiat_rates_pending = true;
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let result = WalletNetwork::fiat_rates().await;
            let _ = tx.send(BackgroundEvent::FiatRates(result));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_returns_follow_the_selected_benchmark() {
        let mut rate = DisplayRate {
            currency: DisplayCurrency::Asset {
                id: Chain::Bitcoin.as_asset_id(),
                symbol: "BTC".into(),
            },
            units_per_usd: Some(1.0 / 90_000.0),
            benchmark_change: Some(-10.0),
        };
        assert_eq!(rate.pnl(90_000.0, -10_000.0), Some((0.0, 0.0)));
        let (amount, pct) = rate.pnl(3800.0, -200.0).unwrap();
        assert!((amount - (3800.0 / 90_000.0 - 4000.0 / 100_000.0)).abs() < 1e-12);
        assert!((pct - 100.0 / 18.0).abs() < 1e-12);
        assert_eq!(rate.relative_change(-5.0), Some(pct));
        assert!(rate.relative_change(-20.0).unwrap() < 0.0);
        assert!(rate.relative_change(0.0).unwrap() > 0.0);
        rate.currency = DisplayCurrency::Sat;
        rate.units_per_usd = Some(100_000_000.0 / 90_000.0);
        assert_eq!(rate.pnl(90_000.0, -10_000.0), Some((0.0, 0.0)));
        let (sats, sat_pct) = rate.pnl(3800.0, -200.0).unwrap();
        assert!((sats - amount * 100_000_000.0).abs() < 1e-9);
        assert_eq!(sat_pct, pct);
        rate.benchmark_change = None;
        assert_eq!(rate.pnl(3800.0, -200.0), None);
        assert_eq!(rate.relative_change(-5.0), None);
    }

    #[test]
    fn native_eth_has_one_currency_across_networks() {
        let eth = Chain::Ethereum.as_asset_id();
        for chain in [Chain::Ethereum, Chain::Base, Chain::Optimism, Chain::Arbitrum] {
            assert_eq!(DisplayCurrency::quote_id(chain.as_asset_id()), eth);
        }
        let token = AssetId::from_token(Chain::Base, "test-token");
        assert_eq!(DisplayCurrency::quote_id(token.clone()), token);
    }
}

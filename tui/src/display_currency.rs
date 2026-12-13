use gemstone::services::preferences::GemPreferencesStore;
use primitives::{Asset, AssetId, Chain, Currency, FiatRate};
use serde::{Deserialize, Serialize};

use crate::app::{App, BackgroundEvent, Modal};
use crate::network::{MONERO_PRICE_KEY, WalletNetwork};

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
    Monero,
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
            Self::Monero => "XMR",
            Self::Sat => "sat",
            Self::Asset { symbol, .. } => symbol,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Asset { id, symbol } => format!("{symbol} · {id}"),
            Self::Monero => "XMR · Monero".into(),
            Self::Sat => "sat · Bitcoin satoshi (BTC)".into(),
            Self::Usd => "USD · US Dollar".into(),
            Self::Eur => "EUR · Euro".into(),
            Self::Idr => "IDR · Indonesian Rupiah".into(),
            Self::Jpy => "JPY · Japanese Yen".into(),
        }
    }

    fn quote_asset(&self) -> Option<AssetId> {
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
        match GemPreferencesStore::get(store, PREFERENCE.into()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default() {
            Self::Asset { id, symbol } => Self::Asset { id: Self::quote_id(id), symbol },
            currency => currency,
        }
    }
}

pub struct DisplayRate {
    pub currency: DisplayCurrency,
    pub units_per_usd: Option<f64>,
}

impl App {
    pub fn display_rate(&self) -> DisplayRate {
        let multiplier = match &self.display_currency {
            DisplayCurrency::Usd => Some(1.0),
            DisplayCurrency::Eur | DisplayCurrency::Idr | DisplayCurrency::Jpy => self.fiat_rates.iter().find(|rate| rate.symbol.as_ref() == self.display_currency.symbol()).map(|rate| rate.rate),
            DisplayCurrency::Sat | DisplayCurrency::Asset { .. } => self.display_currency.quote_asset().and_then(|id| {
                let units = if self.display_currency == DisplayCurrency::Sat { 100_000_000.0 } else { 1.0 };
                self.statistics.display_price(Some(&id), self.prices.get(&id.to_string())).map(|price| units / price.price)
            }),
            DisplayCurrency::Monero => self.statistics.display_price(None, self.prices.get(MONERO_PRICE_KEY)).map(|price| price.price.recip()),
        };
        DisplayRate {
            currency: self.display_currency.clone(),
            units_per_usd: multiplier.filter(|n| n.is_finite() && *n > 0.0),
        }
    }

    pub fn display_price_assets(&self) -> (Vec<Asset>, bool) {
        let mut assets = self.assets.clone();
        if let Some(id) = self.display_currency.quote_asset()
            && !assets.iter().any(|a| a.id == id)
        {
            let base = if id.is_native() {
                Some(Asset::from_chain(id.chain))
            } else {
                self.wallets.iter().flat_map(|wallet| self.store.wallet_assets(&wallet.id)).find(|a| a.id == id)
            };
            assets.extend(base);
        }
        (assets, self.monero_enabled() || self.display_currency == DisplayCurrency::Monero)
    }

    pub fn open_display_currency(&mut self) {
        let mut tracked = std::collections::HashMap::new();
        for wallet in &self.wallets {
            for asset in self.store.wallet_assets(&wallet.id) {
                if wallet.account(asset.chain()).is_some() {
                    tracked.entry(DisplayCurrency::quote_id(asset.id)).or_insert(asset.symbol);
                }
            }
        }
        let mut assets: Vec<_> = tracked.into_iter().map(|(id, symbol)| DisplayCurrency::Asset { id, symbol }).collect();
        if self.wallets.iter().any(|wallet| self.store.monero_enabled(&wallet.id)) {
            assets.push(DisplayCurrency::Monero);
        }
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
        if self.display_rate().units_per_usd.is_none() && matches!(self.display_currency, DisplayCurrency::Asset { .. } | DisplayCurrency::Sat | DisplayCurrency::Monero) {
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

pub fn supported_fiat_rates(rates: Vec<FiatRate>) -> Vec<FiatRate> {
    rates.into_iter().filter(|r| matches!(r.symbol, Currency::EUR | Currency::IDR | Currency::JPY) && r.rate.is_finite() && r.rate > 0.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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

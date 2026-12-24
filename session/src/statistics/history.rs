use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use prices::providers::frankfurter::FiatQuote;
use primitives::{
    AssetId, Chain, DateTime,
    asset_constants::{HYPERCORE_SPOT_HYPE_ASSET_ID, HYPERCORE_SPOT_USDC_ASSET_ID},
};
use tokio::{sync::mpsc, task::JoinHandle};

use super::{Statistics, StatisticsUpdate, statistics_asset_id};
use crate::app::BackgroundEvent;
use crate::display_currency::DisplayCurrency;
use crate::network::{HypercoreTokenBalance, ReferenceMarkets, WalletNetwork, defillama_coin};

pub use gemstone::services::portfolio::statistics::PnlRange;

#[derive(Debug)]
pub struct Snapshot {
    pub range: PnlRange,
    pub cutoff: i64,
    pub currency: DisplayCurrency,
    pub prices: HashMap<String, f64>,
    pub markets: ReferenceMarkets,
    pub fiat: Vec<FiatQuote>,
}

#[derive(Default)]
pub struct History {
    pub range: PnlRange,
    snapshots: HashMap<PnlRange, Snapshot>,
    task: Option<JoinHandle<()>>,
    checked: Option<Instant>,
}

fn coin(id: &AssetId) -> Option<String> {
    if id == &*HYPERCORE_SPOT_USDC_ASSET_ID {
        return Some("coingecko:usd-coin".into());
    }
    if id == &*HYPERCORE_SPOT_HYPE_ASSET_ID {
        return defillama_coin(&Chain::Hyperliquid.as_asset_id());
    }
    defillama_coin(&statistics_asset_id(id))
}

fn defi_id(token: &HypercoreTokenBalance) -> Option<&'static AssetId> {
    [&*HYPERCORE_SPOT_USDC_ASSET_ID, &*HYPERCORE_SPOT_HYPE_ASSET_ID]
        .into_iter()
        .find(|id| id.token_components().is_some_and(|(symbol, _, index)| symbol == token.symbol && index.map(i64::from) == Some(token.index)))
}

impl History {
    pub fn reset(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.snapshots.clear();
        self.checked = None;
    }

    pub fn loaded(&mut self, snapshot: Snapshot) {
        self.task = None;
        self.snapshots.insert(snapshot.range, snapshot);
    }

    pub fn select(&mut self, range: PnlRange) {
        self.range = range;
        self.checked = None;
    }

    pub fn pending(&self) -> bool {
        self.range != PnlRange::Day && self.task.is_some()
    }

    pub fn historical_fiat(&self, current: &FiatQuote) -> Option<&FiatQuote> {
        self.snapshots.get(&self.range)?.fiat.iter().find(|quote| quote.symbol == current.symbol)
    }

    pub fn xbt_daily_open(&self) -> bool {
        self.snapshots.get(&self.range).and_then(|s| s.markets.xbt.as_ref()).is_some_and(|x| x.daily_open)
    }

    pub fn change(&self, id: &AssetId, price: f64, daily: Option<f64>) -> Option<f64> {
        let pct = if self.range == PnlRange::Day {
            daily?
        } else {
            let snapshot = self.snapshots.get(&self.range)?;
            let previous = if id.chain == Chain::BitcoinBlake2b && id.is_native() {
                snapshot.markets.xbt.as_ref()?.price
            } else if id.chain == Chain::HyperCore
                && id.is_token()
                && let Some(index) = id.token_components().and_then(|(_, _, index)| index)
                && let Some(price) = snapshot.markets.defi.get(&i64::from(index))
            {
                *price
            } else {
                *snapshot.prices.get(&coin(id)?)?
            };
            (price / previous - 1.0) * 100.0
        };
        (pct.is_finite() && pct > -100.0).then_some(pct)
    }

    pub fn defi_pnl(&self, token: &HypercoreTokenBalance) -> Option<f64> {
        if self.range == PnlRange::Day {
            return token.market_pnl();
        }
        Some(gemstone::services::portfolio::wallet::asset_pnl_usd(token.usd_value()?, self.defi_change(token)?))
    }

    pub fn defi_change(&self, token: &HypercoreTokenBalance) -> Option<f64> {
        if self.range == PnlRange::Day {
            return token.price_change_24h();
        }
        if let Some(previous) = self.snapshots.get(&self.range)?.markets.defi.get(&token.index) {
            let change = (token.usd_price()? / previous - 1.0) * 100.0;
            return (change.is_finite() && change > -100.0).then_some(change);
        }
        self.change(defi_id(token)?, token.usd_price()?, None)
    }
}

impl Statistics {
    pub fn ensure_history(&mut self, currency: &DisplayCurrency, network: &Arc<WalletNetwork>, tx: &mpsc::UnboundedSender<BackgroundEvent>) {
        let range = self.history.range;
        if range == PnlRange::Day || self.history.pending() || self.history.checked.is_some_and(|last| last.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.history.checked = Some(Instant::now());
        let Some(cutoff) = range.cutoff(DateTime::now()) else {
            return;
        };
        if self.history.snapshots.get(&range).is_some_and(|snapshot| snapshot.cutoff == cutoff && snapshot.currency == *currency) {
            return;
        }
        let hypercore = self.group.accounts.keys().any(|(chain, _)| *chain == Chain::HyperCore);
        if hypercore && self.hypercore_balances.is_none() && self.task.is_some() {
            return;
        }
        self.history.snapshots.remove(&range);
        let mut coins = self.group.assets.keys().filter_map(coin).collect::<BTreeSet<_>>();
        if hypercore {
            coins.extend(coin(&HYPERCORE_SPOT_USDC_ASSET_ID));
            coins.extend(coin(&HYPERCORE_SPOT_HYPE_ASSET_ID));
        }
        coins.extend(currency.quote_asset().as_ref().and_then(coin));
        let fiat = currency.is_fiat() && *currency != DisplayCurrency::Usd;
        let paths = self
            .hypercore_balances
            .as_ref()
            .map(|balances| balances.tokens_with_balance().filter_map(|token| Some((token.index, balances.paths.get(&token.index)?.clone()))).collect())
            .unwrap_or_default();
        let xbt = Chain::BitcoinBlake2b.as_asset_id();
        let include_xbt = self.group.assets.contains_key(&xbt) || currency.quote_asset().as_ref() == Some(&xbt);
        let network = network.clone();
        let currency = currency.clone();
        let refresh_id = self.refresh_id;
        let tx = tx.clone();
        self.history.task = Some(tokio::spawn(async move {
            let ((prices, fiat), markets) = tokio::join!(WalletNetwork::historical_prices(coins.into_iter().collect(), cutoff, fiat), network.reference_markets(paths, include_xbt, cutoff));
            let update = StatisticsUpdate::History(Snapshot {
                range,
                cutoff,
                currency,
                prices,
                fiat,
                markets,
            });
            let _ = tx.send(BackgroundEvent::StatisticsLoaded { refresh_id, update });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defi_and_xbt_use_their_own_markets() {
        let mut history = History::default();
        let token = HypercoreTokenBalance {
            index: 197,
            symbol: "UBTC".into(),
            price: Some((50000.0, Some(48000.0))),
            spot: Some("2".parse().unwrap()),
            earn: None,
        };
        let xbt = Chain::BitcoinBlake2b.as_asset_id();
        history.select(PnlRange::Week);
        history.loaded(Snapshot {
            range: PnlRange::Week,
            cutoff: 1,
            currency: DisplayCurrency::Usd,
            fiat: vec![],
            prices: HashMap::from([("coingecko:bitcoin".into(), 100000.0)]),
            markets: ReferenceMarkets {
                defi: HashMap::from([(197, 40000.0)]),
                xbt: Some(crate::network::XbtReference { price: 150.0, daily_open: true }),
            },
        });
        assert_eq!(history.defi_change(&token), Some(25.0));
        assert_eq!(history.defi_pnl(&token), Some(20000.0));
        assert_eq!(history.change(&xbt, 225.0, Some(5.0)), Some(50.0));
        assert!(history.xbt_daily_open());
        history.select(PnlRange::Year);
        assert_eq!(history.change(&xbt, 225.0, Some(5.0)), None);
        history.select(PnlRange::Day);
        assert_eq!(history.defi_pnl(&token), Some(4000.0));
    }

    #[test]
    fn historical_changes_use_the_selected_snapshot_and_usd_benchmark() {
        let mut history = History::default();
        let eth = Chain::Ethereum.as_asset_id();
        let btc = Chain::Bitcoin.as_asset_id();
        history.loaded(Snapshot {
            markets: Default::default(),
            range: PnlRange::Week,
            cutoff: 1,
            currency: DisplayCurrency::Sat,
            fiat: vec![],
            prices: HashMap::from([(coin(&eth).unwrap(), 2000.0), (coin(&btc).unwrap(), 40000.0)]),
        });
        history.select(PnlRange::Week);
        let change = history.change(&Chain::Arbitrum.as_asset_id(), 2200.0, Some(-3.0)).unwrap();
        let rate = crate::display_currency::DisplayRate {
            currency: DisplayCurrency::Sat,
            units_per_usd: Some(100_000_000.0 / 44000.0),
            benchmark_change: history.change(&btc, 44000.0, Some(5.0)),
        };
        assert_eq!(rate.relative_change(change), Some(0.0));
        history.select(PnlRange::Month);
        assert_eq!(history.change(&eth, 2200.0, Some(-3.0)), None);
        history.select(PnlRange::Day);
        assert_eq!(history.change(&eth, 2200.0, Some(-3.0)), Some(-3.0));
    }
}

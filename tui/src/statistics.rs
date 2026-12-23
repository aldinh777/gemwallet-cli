mod history;
pub use history::{History, PnlRange, Snapshot};

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent};
use futures::{StreamExt, stream};
use num_bigint::BigUint;
use number_formatter::BigNumberFormatter;
use primitives::{Account, Asset, AssetBalance, AssetId, Balance, Chain, ChainAsset, Price, Wallet, WalletId};
use ratatui::layout::Rect;
use ratatui::widgets::TableState;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::app::{BackgroundEvent, FetchStatus, asset_pnl_usd, asset_usd_value, compare_usd_desc, market_totals, merge_staking_balance, monero_balance_components, total_asset_quantity};
use crate::debug_log::{DebugLog, LogLevel};
use crate::display_currency::DisplayRate;
use crate::network::{HypercoreBalances, HypercoreTokenBalance, PriceFetchOutcome, StatisticsAccountBalances, WalletNetwork};
use crate::storage::{LocalStore, MoneroScanBalance};

type AccountKey = (Chain, String);

#[derive(Debug)]
pub enum StatisticsUpdate {
    Account { key: AccountKey, balances: Box<StatisticsAccountBalances> },
    Hypercore(HypercoreBalances),
    Market(PriceFetchOutcome),
    History(Snapshot),
    Finished,
}

#[derive(Default)]
struct AccountStatistics {
    balances: HashMap<AssetId, AssetBalance>,
    tokens: HashSet<AssetId>,
}

#[derive(Default, PartialEq, Eq)]
struct WalletSelection {
    addresses: HashSet<AccountKey>,
    assets: HashSet<AssetId>,
}

impl WalletSelection {
    fn new(wallet: &Wallet, assets: &[Asset]) -> Self {
        let enabled: HashSet<_> = assets.iter().filter(|asset| asset.id.is_native()).map(Asset::chain).collect();
        let addresses: HashSet<_> = wallet.accounts.iter().filter(|account| !account.chain.requires_local_scan() && enabled.contains(&account.chain)).map(account_key).collect();
        let chains: HashSet<_> = addresses.iter().map(|(chain, _)| *chain).collect();
        let assets = assets
            .iter()
            .filter(|asset| chains.contains(&asset.chain()))
            .map(|asset| normalized_id(&asset.id))
            .filter(|id| !id.is_native_mirror())
            .collect();
        Self { addresses, assets }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SortMetric {
    #[default]
    Value,
    Price,
    PnlAmount,
    PnlPercentage,
}

impl SortMetric {
    pub(crate) const ALL: [Self; 4] = [Self::Value, Self::Price, Self::PnlPercentage, Self::PnlAmount];

    pub(crate) fn label(self, currency: &str) -> String {
        match self {
            Self::Value => format!("{currency} Value"),
            Self::Price => "Price".into(),
            Self::PnlPercentage => "Percentage".into(),
            Self::PnlAmount => "PnL".into(),
        }
    }

    fn cycle(self, forward: bool) -> Self {
        let index = Self::ALL.iter().position(|metric| *metric == self).expect("sort metric in cycle");
        let step = if forward { 1 } else { Self::ALL.len() - 1 };
        Self::ALL[(index + step) % Self::ALL.len()]
    }
}

#[derive(Default)]
pub struct Statistics {
    assets: HashMap<AssetId, Asset>,
    accounts: HashMap<AccountKey, AccountStatistics>,
    prices: HashMap<AssetId, Price>,
    monero_balances: HashMap<WalletId, MoneroScanBalance>,
    tracked_accounts: usize,
    selections: HashMap<WalletId, WalletSelection>,
    warnings: usize,
    pub hypercore_balances: Option<HypercoreBalances>,
    refresh_id: u64,
    task: Option<JoinHandle<()>>,
    pub analytics_wallet: Option<WalletId>,
    pub analytics_only: bool,
    pub performance: bool,
    pub filter: String,
    pub filtering: bool,
    pub selected: usize,
    pub detail: Option<AssetId>,
    pub wallet_selected: usize,
    pub visible_rows: u16,
    pub native_scroll: TableState,
    pub token_scroll: TableState,
    pub defi_scroll: TableState,
    sort_metric: SortMetric,
    ascending: bool,
    pub wallet_scroll: TableState,
    pub history: History,
    pub range_click_targets: Vec<(Rect, PnlRange)>,
    pub asset_click_targets: Vec<(Rect, AssetId)>,
}

pub struct StatisticsAsset<'a> {
    pub id: AssetId,
    pub symbol: &'a str,
    pub name: &'a str,
    pub decimals: u32,
    pub price: Option<&'a Price>,
    pub change: Option<f64>,
    pub quantity: Option<BigUint>,
    pub balance: Option<Balance>,
    pub usd: Option<f64>,
}

impl StatisticsAsset<'_> {
    pub fn pnl_usd(&self) -> Option<f64> {
        Some(asset_pnl_usd(self.usd?, self.change?))
    }

    fn sort_value(&self, metric: SortMetric, rate: &DisplayRate) -> Option<f64> {
        match metric {
            SortMetric::Value => self.usd,
            SortMetric::Price => self.price.map(|price| price.price),
            SortMetric::PnlAmount => rate.pnl(self.usd?, self.pnl_usd()?).map(|(amount, _)| amount),
            SortMetric::PnlPercentage => rate.relative_change(self.change?),
        }
    }
}

impl Statistics {
    pub fn display_price(&self, id: &AssetId, wallet_price: Option<&Price>) -> Option<Price> {
        let quote = self.prices.get(&normalized_id(id));
        quote.into_iter().chain(wallet_price).filter(|p| p.price.is_finite() && p.price > 0.0).max_by_key(|p| p.updated_at).copied()
    }

    pub(crate) fn sorting(&self) -> (SortMetric, bool) {
        (self.sort_metric, self.ascending)
    }

    pub(crate) fn asset_ids(&self) -> impl Iterator<Item = &AssetId> {
        self.assets.keys()
    }

    pub fn account_tracking(&self) -> (usize, usize) {
        (self.tracked_accounts, self.accounts.len())
    }

    pub(crate) fn refresh_status(&self) -> FetchStatus {
        if self.task.is_some() || self.history.pending() {
            FetchStatus::Pending
        } else if !self.has_started_refresh() {
            FetchStatus::Idle
        } else if self.warnings > 0 {
            FetchStatus::Failed(format!("{} updates unavailable", self.warnings))
        } else {
            FetchStatus::Success
        }
    }

    pub fn has_started_refresh(&self) -> bool {
        self.refresh_id != 0
    }

    pub fn load_monero_wallets(&mut self, wallets: &[Wallet], store: &LocalStore) {
        self.monero_balances.clear();
        self.assets.remove(&Chain::Monero.as_asset_id());
        for wallet in wallets {
            self.update_monero_balance(&wallet.id, store);
        }
    }

    pub fn update_monero_balance(&mut self, wallet_id: &WalletId, store: &LocalStore) {
        if let Some(balance) = store.monero_scanned_balance(wallet_id) {
            self.assets.entry(Chain::Monero.as_asset_id()).or_insert_with(|| Asset::from_chain(Chain::Monero));
            self.monero_balances.insert(wallet_id.clone(), balance);
        } else {
            self.monero_balances.remove(wallet_id);
            if self.monero_balances.is_empty() {
                self.assets.remove(&Chain::Monero.as_asset_id());
            }
        }
    }

    pub fn update_price(&mut self, id: AssetId, price: Price) {
        let id = normalized_id(&id);
        if price.price.is_finite() && price.price > 0.0 && self.prices.get(&id).is_none_or(|current| price.updated_at >= current.updated_at) {
            self.prices.insert(id, price);
        }
    }

    pub fn invalidate_wallets(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.history.reset();
        *self = Self {
            history: std::mem::take(&mut self.history),
            refresh_id: self.refresh_id.wrapping_add(1),
            sort_metric: self.sort_metric,
            ascending: self.ascending,
            ..Self::default()
        };
    }

    pub fn needs_refresh(&self, wallets: &[Wallet], store: &LocalStore) -> bool {
        !self.has_started_refresh() || self.selections.len() != wallets.len() || wallets.iter().any(|wallet| self.selections.get(&wallet.id) != Some(&WalletSelection::new(wallet, &store.wallet_assets(&wallet.id))))
    }

    fn prepare_accounts(&mut self, wallets: &[Wallet], store: &LocalStore) -> HashMap<AccountKey, Account> {
        self.assets.clear();
        self.selections.clear();
        let mut accounts = HashMap::new();
        let mut requests = HashMap::new();
        for wallet in wallets {
            let assets = store.wallet_assets(&wallet.id);
            let selection = WalletSelection::new(wallet, &assets);
            for asset in assets {
                let id = normalized_id(&asset.id);
                if selection.assets.contains(&id) {
                    self.assets.entry(id).or_insert(asset);
                }
            }
            let cached = store.wallet_account_balances(&wallet.id);
            let legacy = store.wallet_balances(&wallet.id);
            for account in &wallet.accounts {
                let key = account_key(account);
                if !selection.addresses.contains(&key) {
                    continue;
                }
                requests.entry(key.clone()).or_insert_with(|| account.clone());
                let snapshot: &mut AccountStatistics = accounts.entry(key).or_default();
                let only_account = wallet.accounts.iter().filter(|other| other.chain == account.chain).count() == 1;
                for id in selection.assets.iter().filter(|id| id.chain == account.chain && id.is_token()) {
                    snapshot.tokens.insert(id.clone());
                }
                let active = |balance: &&AssetBalance| balance.asset_id.chain == account.chain && selection.assets.contains(&normalized_id(&balance.asset_id));
                if only_account {
                    seed_balances(snapshot, legacy.values().filter(active));
                }
                if let Some(balances) = cached.get(&account.address) {
                    for balance in balances.values().filter(active) {
                        snapshot.balances.insert(normalized_id(&balance.asset_id), balance.clone());
                    }
                }
            }
            self.selections.insert(wallet.id.clone(), selection);
        }
        for (key, snapshot) in &mut accounts {
            if let Some(previous) = self.accounts.remove(key) {
                snapshot.balances.extend(previous.balances.into_iter().filter(|(id, _)| id.is_native() || snapshot.tokens.contains(id)));
            }
        }
        self.accounts = accounts;
        requests
    }

    pub fn refresh(&mut self, wallets: &[Wallet], store: &LocalStore, network: Arc<WalletNetwork>, tx: mpsc::UnboundedSender<BackgroundEvent>) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.history.reset();
        self.refresh_id = self.refresh_id.wrapping_add(1);
        let refresh_id = self.refresh_id;
        if self.analytics_wallet.as_ref().is_some_and(|id| !wallets.iter().any(|wallet| &wallet.id == id)) {
            self.analytics_wallet = None;
        }
        let requests = self.prepare_accounts(wallets, store);
        for (key, price) in store.prices() {
            if let Some(id) = AssetId::new(&key) {
                self.update_price(id, price);
            }
        }
        self.load_monero_wallets(wallets, store);
        let hypercore_addresses: Vec<_> = self.accounts.keys().filter(|(chain, _)| *chain == Chain::HyperCore).map(|(_, address)| address.clone()).collect();
        self.hypercore_balances = None;
        self.tracked_accounts = 0;
        self.warnings = 0;
        if self.assets.is_empty() {
            return;
        }
        let accounts = requests
            .into_iter()
            .map(|(key, account)| {
                let tokens = self.accounts[&key].tokens.iter().filter_map(|id| id.token_id.clone()).collect::<Vec<_>>();
                (key, account, tokens)
            })
            .collect::<Vec<_>>();
        let assets = self.assets.values().cloned().collect::<Vec<_>>();
        self.task = Some(tokio::spawn(async move {
            let hypercore = async {
                if !hypercore_addresses.is_empty() {
                    let balances = network.fetch_hypercore_balances(hypercore_addresses).await;
                    let _ = tx.send(BackgroundEvent::StatisticsLoaded {
                        refresh_id,
                        update: StatisticsUpdate::Hypercore(balances),
                    });
                }
            };
            let balances = async {
                let mut requests = stream::iter(accounts)
                    .map(|(key, account, tokens)| {
                        let network = &network;
                        async move {
                            let balances = network.fetch_statistics_account(&account, tokens).await;
                            (key, balances)
                        }
                    })
                    .buffer_unordered(12);
                while let Some((key, balances)) = requests.next().await {
                    let update = StatisticsUpdate::Account { key, balances: Box::new(balances) };
                    if tx.send(BackgroundEvent::StatisticsLoaded { refresh_id, update }).is_err() {
                        return;
                    }
                }
            };
            let market = async {
                let mut prices = PriceFetchOutcome::default();
                for batch in assets.chunks(100) {
                    let outcome = network.fetch_prices(batch).await;
                    prices.prices.extend(outcome.prices);
                    prices.errors.extend(outcome.errors);
                }
                let update = StatisticsUpdate::Market(prices);
                let _ = tx.send(BackgroundEvent::StatisticsLoaded { refresh_id, update });
            };
            tokio::join!(balances, market, hypercore);
            let _ = tx.send(BackgroundEvent::StatisticsLoaded {
                refresh_id,
                update: StatisticsUpdate::Finished,
            });
        }));
    }

    pub fn update(&mut self, refresh_id: u64, update: StatisticsUpdate, debug: &mut DebugLog) {
        if refresh_id != self.refresh_id {
            return;
        }
        match update {
            StatisticsUpdate::Account { key, balances } => {
                let snapshot = self.accounts.get_mut(&key).expect("account in current refresh");
                let StatisticsAccountBalances { coin, staking, tokens } = *balances;
                self.tracked_accounts += usize::from(coin.is_ok());
                let chain = key.0;
                for (operation, error) in [("native balance", coin.as_ref().err()), ("staking balance", staking.as_ref().err()), ("tracked token balances", tokens.as_ref().err())] {
                    if let Some(error) = error {
                        debug.record(LogLevel::Error, format!("Statistics · {chain} {operation} · {error}"));
                    }
                }
                let native_id = chain.as_asset_id();
                match (coin, staking) {
                    (Ok(mut coin), Ok(staking)) => {
                        if let Some(staking) = staking {
                            merge_staking_balance(&mut coin, staking);
                        }
                        snapshot.balances.insert(native_id, coin);
                    }
                    (Ok(mut coin), Err(_)) => {
                        self.warnings += 1;
                        if let Some(cached) = snapshot.balances.get(&native_id) {
                            merge_staking_balance(&mut coin, cached.clone());
                        }
                        snapshot.balances.insert(native_id, coin);
                    }
                    (Err(_), Ok(staking)) => {
                        self.warnings += 1;
                        if let Some(staking) = staking {
                            if let Some(cached) = snapshot.balances.get_mut(&native_id) {
                                merge_staking_balance(cached, staking);
                            } else {
                                snapshot.balances.insert(native_id, staking);
                            }
                        }
                    }
                    (Err(_), Err(_)) => self.warnings += 2,
                }
                match tokens {
                    Ok(tokens) => {
                        let mut current = HashMap::new();
                        for balance in tokens {
                            let id = normalized_id(&balance.asset_id);
                            if !snapshot.tokens.contains(&id) {
                                continue;
                            }
                            current.entry(id).and_modify(|total: &mut AssetBalance| add_balance(&mut total.balance, &balance.balance)).or_insert(balance);
                        }
                        for id in &snapshot.tokens {
                            let balance = current.remove(id).unwrap_or_else(|| AssetBalance::new_zero_balance(id.clone()));
                            snapshot.balances.insert(id.clone(), balance);
                        }
                    }
                    Err(_) => self.warnings += 1,
                }
            }
            StatisticsUpdate::Hypercore(balances) => {
                for (operation, error) in [("Spot", &balances.spot_error), ("Earn", &balances.earn_error), ("prices", &balances.price_error)] {
                    if let Some(error) = error {
                        self.warnings += 1;
                        debug.record(LogLevel::Error, format!("Statistics · Hyperliquid {operation} · {error}"));
                    }
                }
                self.warnings += balances.tokens_with_balance().filter(|token| token.usd_price().is_none()).count();
                self.hypercore_balances = Some(balances);
            }
            StatisticsUpdate::History(snapshot) => self.history.loaded(snapshot),
            StatisticsUpdate::Market(prices) => {
                self.warnings += prices.errors.len();
                debug.record_prices("Statistics", &prices.errors);
                for (key, price) in prices.prices {
                    if let Some(id) = AssetId::new(&key) {
                        self.update_price(id, price);
                    }
                }
            }
            StatisticsUpdate::Finished => {
                self.task = None;
                debug.record(LogLevel::Info, format!("Statistics refreshed · {} unavailable", self.warnings));
            }
        }
    }

    fn filtered_hypercore_tokens(&self) -> impl Iterator<Item = &HypercoreTokenBalance> {
        let query = self.filter.trim().to_ascii_lowercase();
        self.hypercore_balances
            .iter()
            .flat_map(HypercoreBalances::tokens_with_balance)
            .filter(move |token| crate::app::defi_token_matches(token, &query))
    }

    pub fn sorted_hypercore_tokens(&self, rate: &DisplayRate) -> Vec<&HypercoreTokenBalance> {
        let mut tokens: Vec<_> = self.filtered_hypercore_tokens().collect();
        let value = |token: &HypercoreTokenBalance| match self.sort_metric {
            SortMetric::Value => token.usd_value(),
            SortMetric::Price => token.usd_price(),
            SortMetric::PnlAmount => rate.pnl(token.usd_value()?, self.history.defi_pnl(token)?).map(|(amount, _)| amount),
            SortMetric::PnlPercentage => rate.relative_change(self.history.defi_change(token)?),
        };
        tokens.sort_by(|a, b| {
            let order = match (value(a), value(b)) {
                (Some(a), Some(b)) if self.ascending => a.total_cmp(&b),
                (a, b) => compare_usd_desc(a, b),
            };
            order.then_with(|| a.symbol.cmp(&b.symbol)).then_with(|| a.index.cmp(&b.index))
        });
        tokens
    }

    pub fn hypercore_totals_adjustment(&self) -> Option<(f64, Option<f64>)> {
        let balances = self.hypercore_balances.as_ref()?;
        let (usd, pnl) = market_totals(balances.tokens_with_balance().filter_map(|token| Some((token.usd_value()?, self.history.defi_pnl(token)))))?;
        let mut counted_usd = 0.0;
        let mut counted_pnl = 0.0;
        for ((chain, _), account) in &self.accounts {
            if *chain != Chain::HyperCore {
                continue;
            }
            for (id, balance) in &account.balances {
                if balances.tokens_with_balance().any(|token| token.includes_priced_spot(id))
                    && let Some(asset) = self.representative_asset(id)
                    && let Some(price) = self.market_price(&asset.id)
                {
                    let spot_usd = BigNumberFormatter::f64_value(balance.balance.available.clone(), asset.decimals) * price.price;
                    counted_usd += spot_usd;
                    if let Some(change) = self.history.change(&asset.id, price.price, Some(price.price_change_percentage_24h)) {
                        counted_pnl += asset_pnl_usd(spot_usd, change);
                    }
                }
            }
        }
        Some((usd - counted_usd, pnl.map(|amount| amount - counted_pnl)))
    }

    pub fn asset(&self, id: &AssetId) -> Option<StatisticsAsset<'_>> {
        let asset = self.representative_asset(id)?;
        if !id.chain.requires_local_scan() {
            return Some(self.asset_for_accounts(asset, self.accounts.iter()));
        }
        let mut latest = HashMap::new();
        for balance in self.monero_balances.values() {
            let current = latest.entry(&balance.address).or_insert(balance);
            if (balance.height, balance.balance.map(|b| b.total)) > (current.height, current.balance.map(|b| b.total)) {
                *current = balance;
            }
        }
        let balances = latest.into_values().filter_map(|scan| Some((monero_balance_components(scan.balance?), asset.decimals)));
        Some(self.asset_for_balances(asset, balances))
    }

    pub fn rows(&self, rate: &DisplayRate) -> Vec<StatisticsAsset<'_>> {
        let ids: HashSet<_> = self.assets.keys().map(statistics_asset_id).collect();
        let mut rows: Vec<_> = ids.into_iter().filter_map(|id| self.asset(&id)).collect();
        rows.sort_by(|a, b| {
            let (a_value, b_value) = (a.sort_value(self.sort_metric, rate), b.sort_value(self.sort_metric, rate));
            let order = match (a_value, b_value) {
                (Some(a), Some(b)) if self.ascending => a.total_cmp(&b),
                _ => compare_usd_desc(a_value, b_value),
            };
            b.id.is_native().cmp(&a.id.is_native()).then(order).then_with(|| a.symbol.cmp(b.symbol)).then_with(|| a.id.to_string().cmp(&b.id.to_string()))
        });
        rows
    }

    pub fn filter_rows(&self, rows: &mut Vec<StatisticsAsset<'_>>) {
        let query = self.filter.trim().to_lowercase();
        if query.is_empty() {
            return;
        }
        let matches: HashSet<_> = self
            .assets
            .values()
            .filter(|asset| {
                asset.symbol.to_lowercase().contains(&query)
                    || asset.name.to_lowercase().contains(&query)
                    || asset.id.token_id.as_ref().is_some_and(|id| id.to_lowercase().contains(&query))
                    || asset.chain().as_ref().contains(&query)
                    || ChainAsset::from_chain(asset.chain()).network_name.to_lowercase().contains(&query)
            })
            .map(|asset| statistics_asset_id(&asset.id))
            .collect();
        rows.retain(|row| matches.contains(&statistics_asset_id(&row.id)));
    }

    pub fn wallet_rows<'a>(&'a self, id: &AssetId, wallets: &'a [Wallet]) -> Vec<(&'a str, StatisticsAsset<'a>)> {
        let mut rows: Vec<_> = wallets.iter().filter_map(|wallet| Some((wallet.name.as_str(), self.wallet_asset(id, &wallet.id)?))).collect();
        rows.sort_by(|(_, a), (_, b)| b.quantity.cmp(&a.quantity));
        rows
    }

    pub fn wallet_asset(&self, id: &AssetId, wallet: &WalletId) -> Option<StatisticsAsset<'_>> {
        let asset = self.representative_asset(id)?;
        if id.chain.requires_local_scan() {
            let balance = self.monero_balances.get(wallet)?.balance.map(|scan| (monero_balance_components(scan), asset.decimals));
            return Some(self.asset_for_balances(asset, balance.into_iter()));
        }
        let selection = self.selections.get(wallet)?;
        if !selection.assets.contains(&normalized_id(id)) && (id.is_token() || !selection.assets.iter().any(|active| statistics_asset_id(active) == statistics_asset_id(id))) {
            return None;
        }
        let accounts = selection.addresses.iter().filter_map(|key| self.accounts.get_key_value(key));
        Some(self.asset_for_accounts(asset, accounts))
    }

    fn representative_asset(&self, id: &AssetId) -> Option<&Asset> {
        let id = statistics_asset_id(id);
        self.assets
            .get(&id)
            .or_else(|| self.assets.values().filter(|asset| statistics_asset_id(&asset.id) == id).min_by_key(|asset| asset.id.chain.as_ref()))
    }

    pub fn market_price(&self, id: &AssetId) -> Option<&Price> {
        let valid_price = |id: &AssetId| self.prices.get(id).filter(|price| price.price.is_finite() && price.price > 0.0);
        let id = statistics_asset_id(id);
        if id != Chain::Ethereum.as_asset_id() && id != Chain::Hyperliquid.as_asset_id() {
            return valid_price(&id);
        }
        valid_price(&id).or_else(|| {
            self.assets
                .keys()
                .filter(|other| statistics_asset_id(other) == id)
                .filter_map(|id| valid_price(id).map(|price| (id.chain.as_ref(), price)))
                .min_by_key(|(chain, _)| *chain)
                .map(|(_, price)| price)
        })
    }

    fn asset_for_accounts<'a>(&'a self, asset: &'a Asset, accounts: impl IntoIterator<Item = (&'a AccountKey, &'a AccountStatistics)>) -> StatisticsAsset<'a> {
        let id = normalized_id(&asset.id);
        let balances = accounts.into_iter().filter_map(|((chain, _), account)| {
            if !asset_includes_chain(asset, *chain) {
                return None;
            }
            let holding_id = if id.is_native() { chain.as_asset_id() } else { id.clone() };
            let value = account.balances.get(&holding_id)?;
            let decimals = if id.is_native() { ChainAsset::from_chain(*chain).asset.decimals } else { asset.decimals };
            Some((value.balance.clone(), decimals))
        });
        self.asset_for_balances(asset, balances)
    }

    fn asset_for_balances<'a>(&'a self, asset: &'a Asset, balances: impl Iterator<Item = (Balance, u32)>) -> StatisticsAsset<'a> {
        let balance = balances
            .map(|(mut value, decimals)| {
                if decimals != asset.decimals {
                    let scale = num_bigint::BigUint::from(10u32).pow(asset.decimals - decimals);
                    value.available *= &scale;
                    value.staked *= &scale;
                    value.frozen *= &scale;
                    value.locked *= scale;
                }
                value
            })
            .reduce(|mut total, value| {
                add_balance(&mut total, &value);
                total
            })
            .map(|value| AssetBalance::new_balance(asset.id.clone(), value));
        let price = self.market_price(&asset.id);
        let usd = balance.as_ref().and_then(|balance| asset_usd_value(asset, Some(balance), price));
        StatisticsAsset {
            id: asset.id.clone(),
            symbol: &asset.symbol,
            name: &asset.name,
            decimals: asset.decimals,
            price,
            change: price.and_then(|p| self.history.change(&asset.id, p.price, Some(p.price_change_percentage_24h))),
            quantity: balance.as_ref().map(total_asset_quantity),
            balance: balance.map(|value| value.balance),
            usd,
        }
    }

    pub fn reset_selection(&mut self) {
        self.selected = 0;
        self.native_scroll = TableState::default();
        self.token_scroll = TableState::default();
        self.defi_scroll = TableState::default();
        self.asset_click_targets.clear();
    }

    pub fn open_asset(&mut self, id: AssetId) {
        self.filtering = false;
        self.detail = Some(statistics_asset_id(&id));
        self.wallet_selected = 0;
        self.wallet_scroll = TableState::default();
    }

    pub fn handle_key(&mut self, key: KeyEvent, wallets: &[Wallet], rate: &DisplayRate) {
        let (code, step) = crate::app::navigation_key(key, self.visible_rows);
        if matches!(code, KeyCode::Char('t' | 'T')) {
            self.history.select(self.history.range.cycle(code == KeyCode::Char('t')));
            return;
        }
        if let Some(id) = self.detail.as_ref().filter(|id| self.asset(id).is_some()) {
            let len = self.wallet_rows(id, wallets).len();
            match code {
                KeyCode::Char('h') | KeyCode::Left | KeyCode::Esc => self.detail = None,
                KeyCode::Char('j') | KeyCode::Down => self.wallet_selected = (self.wallet_selected + step).min(len.saturating_sub(1)),
                KeyCode::Char('k') | KeyCode::Up => self.wallet_selected = self.wallet_selected.saturating_sub(step),
                _ => {}
            }
        } else {
            if matches!(code, KeyCode::Char('w' | 'W')) {
                let current = wallets.iter().position(|wallet| Some(&wallet.id) == self.analytics_wallet.as_ref());
                let next = if code == KeyCode::Char('W') {
                    wallets[..current.unwrap_or(wallets.len())].last()
                } else {
                    wallets.get(current.map_or(0, |index| index + 1))
                };
                self.analytics_wallet = next.map(|wallet| wallet.id.clone());
                return;
            }
            if code == KeyCode::Tab {
                self.performance = !self.performance;
                return;
            }
            if code == KeyCode::Char('a') {
                self.analytics_only = !self.analytics_only;
                return;
            }
            if self.analytics_only {
                return;
            }
            if code == KeyCode::Char('/') {
                self.filtering = true;
                return;
            }
            if matches!(code, KeyCode::Char('s' | 'S' | 'd')) {
                match code {
                    KeyCode::Char('d') => self.ascending = !self.ascending,
                    _ => self.sort_metric = self.sort_metric.cycle(code == KeyCode::Char('s')),
                }
                self.reset_selection();
                return;
            }
            let mut rows = self.rows(rate);
            self.filter_rows(&mut rows);
            let count = rows.len() + self.filtered_hypercore_tokens().count();
            match code {
                KeyCode::Char('j') | KeyCode::Down => self.selected = (self.selected + step).min(count.saturating_sub(1)),
                KeyCode::Char('k') | KeyCode::Up => self.selected = self.selected.min(count).saturating_sub(step),
                KeyCode::Char('l') | KeyCode::Right | KeyCode::Enter => {
                    if let Some(row) = rows.get(self.selected.min(count.saturating_sub(1))) {
                        self.open_asset(row.id.clone());
                    }
                }
                _ => {}
            }
        }
    }
}

fn statistics_asset_id(id: &AssetId) -> AssetId {
    if id.is_native() { native_quote_chain(id.chain).as_asset_id() } else { normalized_id(id) }
}

pub(crate) fn native_quote_chain(chain: Chain) -> Chain {
    match chain {
        Chain::HyperCore => Chain::Hyperliquid,
        chain if ChainAsset::from_chain(chain).asset.symbol == "ETH" => Chain::Ethereum,
        chain => chain,
    }
}

fn asset_includes_chain(asset: &Asset, chain: Chain) -> bool {
    asset.chain() == chain || (asset.id.is_native() && statistics_asset_id(&asset.id) == statistics_asset_id(&chain.as_asset_id()))
}

fn account_key(account: &Account) -> AccountKey {
    let address = if matches!(account.chain.chain_type(), primitives::ChainType::Ethereum | primitives::ChainType::HyperCore) {
        account.address.to_ascii_lowercase()
    } else {
        account.address.clone()
    };
    (account.chain, address)
}

fn normalized_id(id: &AssetId) -> AssetId {
    if id.chain.chain_type() == primitives::ChainType::Ethereum
        && let Some(token) = id.token_id.as_ref()
    {
        return AssetId::from_token(id.chain, &token.to_ascii_lowercase());
    }
    id.clone()
}

fn seed_balances<'a>(snapshot: &mut AccountStatistics, balances: impl IntoIterator<Item = &'a AssetBalance>) {
    for balance in balances {
        snapshot.balances.entry(normalized_id(&balance.asset_id)).or_insert_with(|| balance.clone());
    }
}

fn add_balance(total: &mut Balance, balance: &Balance) {
    total.available += &balance.available;
    total.staked += &balance.staked;
    total.frozen += &balance.frozen;
    total.locked += &balance.locked;
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::AssetType;

    #[test]
    fn test_monero_key_import_counts_latest_scan_once_per_address() {
        let mut stats = Statistics::default();
        stats.assets.insert(Chain::Monero.as_asset_id(), Asset::from_chain(Chain::Monero));
        for (id, address, height, total) in [
            (WalletId::Multicoin("first".into()), "xmr", 40, 80),
            (WalletId::PrivateKey(Chain::Monero, "xmr".into()), "xmr", 50, 25),
            (WalletId::PrivateKey(Chain::Monero, "other".into()), "other", 40, 10),
        ] {
            stats.monero_balances.insert(
                id,
                MoneroScanBalance {
                    address: address.into(),
                    height: Some(height),
                    next_height: Some(height + 1),
                    balance: Some(gem_monero::MoneroBalance { total, spendable: total - 5, frozen: 5 }),
                },
            );
        }
        let asset = stats.asset(&Chain::Monero.as_asset_id()).unwrap();
        assert_eq!(asset.quantity, Some(35u32.into()));
        assert_eq!(asset.balance.unwrap().frozen, 10u32.into());
    }

    #[test]
    fn test_statistics_matches_evm_prices_with_checksum_addresses() {
        let id = AssetId::from_token(Chain::SmartChain, "0x2859e4544C4bB03966803b044A93563Bd2D0DD4D");
        let key = normalized_id(&id);
        let mut statistics = Statistics {
            assets: [(key.clone(), Asset::new(id.clone(), "Test Token".into(), "TEST".into(), 0, AssetType::ERC20))].into(),
            accounts: [(
                (id.chain, "owner".into()),
                AccountStatistics {
                    balances: [(key.clone(), AssetBalance::new(key, 2u32.into()))].into(),
                    ..Default::default()
                },
            )]
            .into(),
            ..Statistics::default()
        };
        let mut update = PriceFetchOutcome::default();
        update.prices.insert(id.to_string(), Price::new(3.0, 20.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));

        statistics.update(0, StatisticsUpdate::Market(update), &mut DebugLog::default());

        let row = statistics.asset(&id.clone()).unwrap();
        assert_eq!(row.usd, Some(6.0));
        assert_eq!(row.pnl_usd(), Some(1.0));
    }

    #[test]
    fn test_statistics_merges_hype_and_sorts_each_asset_category() {
        let core = Chain::HyperCore.as_asset_id();
        let evm = Chain::Hyperliquid.as_asset_id();
        let eth = Chain::Ethereum.as_asset_id();
        let token = AssetId::from_token(Chain::Ethereum, "test");
        let mut core_balance = AssetBalance::new(core.clone(), 25_000_000u32.into());
        core_balance.balance.staked = 5_000_000u32.into();
        let make_balance = |id: &AssetId, quantity: u128| (id.clone(), AssetBalance::new(id.clone(), quantity.into()));
        let make_price = |id: &AssetId, price, change| (id.clone(), Price::new(price, change, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        let mut statistics = Statistics {
            assets: [
                (core.clone(), Asset::from_chain(core.chain)),
                (evm.clone(), Asset::from_chain(evm.chain)),
                (eth.clone(), Asset::from_chain(eth.chain)),
                (token.clone(), Asset::new(token.clone(), "Test Token".into(), "TEST".into(), 0, AssetType::ERC20)),
            ]
            .into(),
            accounts: [
                (
                    (core.chain, "hype".into()),
                    AccountStatistics {
                        balances: [(core.clone(), core_balance)].into(),
                        ..Default::default()
                    },
                ),
                (
                    (evm.chain, "hype".into()),
                    AccountStatistics {
                        balances: [make_balance(&evm, 1_000_000_000_000_000_000)].into(),
                        ..Default::default()
                    },
                ),
                (
                    (eth.chain, "eth".into()),
                    AccountStatistics {
                        balances: [make_balance(&eth, 500_000_000_000_000_000), make_balance(&token, 2)].into(),
                        ..Default::default()
                    },
                ),
            ]
            .into(),
            prices: [make_price(&core, 90.0, 20.0), make_price(&evm, 100.0, 25.0), make_price(&eth, 200.0, 26.0), make_price(&token, 1_000.0, 50.0)].into(),
            ..Statistics::default()
        };

        let rate = DisplayRate {
            currency: crate::display_currency::DisplayCurrency::Usd,
            units_per_usd: Some(1.0),
            benchmark_change: Some(0.0),
        };
        let symbols = |statistics: &Statistics| statistics.rows(&rate).iter().map(|row| row.symbol.to_string()).collect::<Vec<_>>();
        let hype = statistics.asset(&core.clone()).unwrap();
        assert_eq!(hype.id, evm);
        assert_eq!(hype.quantity.unwrap(), 1_300_000_000_000_000_000u128.into());
        assert_eq!(hype.usd, Some(130.0));

        statistics.update(
            0,
            StatisticsUpdate::Hypercore(HypercoreBalances {
                paths: Default::default(),
                tokens: vec![
                    HypercoreTokenBalance {
                        index: 150,
                        symbol: "HYPE".into(),
                        price: Some((80.0, Some(70.0))),
                        spot: Some("0.25".parse().unwrap()),
                        earn: Some("0.1".parse().unwrap()),
                    },
                    HypercoreTokenBalance {
                        index: 0,
                        symbol: "USDC".into(),
                        price: Some((1.0, Some(1.0))),
                        spot: Some("10".parse().unwrap()),
                        earn: Some("5".parse().unwrap()),
                    },
                ],
                spot_error: None,
                earn_error: None,
                price_error: None,
            }),
            &mut DebugLog::default(),
        );
        let (usd, pnl) = statistics.hypercore_totals_adjustment().unwrap();
        assert!((usd - 23.0).abs() < 1e-10);
        assert!((pnl.unwrap() - 1.0).abs() < 1e-10);

        assert_eq!(symbols(&statistics), ["HYPE", "ETH", "TEST"]);
        let eth_rate = DisplayRate {
            currency: crate::display_currency::DisplayCurrency::Asset { id: eth.clone(), symbol: "ETH".into() },
            units_per_usd: Some(1.0 / 200.0),
            benchmark_change: Some(26.0),
        };
        statistics.sort_metric = SortMetric::PnlAmount;
        assert_eq!(symbols(&statistics)[0], "HYPE");
        assert_eq!(statistics.rows(&eth_rate)[0].symbol, "ETH");
        statistics.handle_key(KeyEvent::from(KeyCode::Enter), &[], &eth_rate);
        assert_eq!(statistics.detail.take(), Some(eth.clone()));
        statistics.sort_metric = SortMetric::Value;

        statistics.visible_rows = 5;
        let sorting = statistics.sorting();
        statistics.handle_key(KeyEvent::new(KeyCode::Char('d'), crossterm::event::KeyModifiers::CONTROL), &[], &rate);
        assert_eq!(statistics.selected, 2);
        assert_eq!(statistics.sorting(), sorting);
        statistics.handle_key(KeyEvent::new(KeyCode::Char('u'), crossterm::event::KeyModifiers::CONTROL), &[], &rate);
        assert_eq!(statistics.selected, 0);

        for (key, metric, expected) in [
            ('S', SortMetric::PnlAmount, ["HYPE", "ETH", "TEST"]),
            ('s', SortMetric::Value, ["HYPE", "ETH", "TEST"]),
            ('d', SortMetric::Value, ["ETH", "HYPE", "TEST"]),
            ('s', SortMetric::Price, ["HYPE", "ETH", "TEST"]),
            ('d', SortMetric::Price, ["ETH", "HYPE", "TEST"]),
            ('s', SortMetric::PnlPercentage, ["ETH", "HYPE", "TEST"]),
            ('s', SortMetric::PnlAmount, ["HYPE", "ETH", "TEST"]),
            ('d', SortMetric::PnlAmount, ["ETH", "HYPE", "TEST"]),
            ('S', SortMetric::PnlPercentage, ["HYPE", "ETH", "TEST"]),
        ] {
            statistics.handle_key(KeyEvent::from(KeyCode::Char(key)), &[], &rate);
            assert_eq!(statistics.sorting().0, metric);
            assert_eq!(symbols(&statistics), expected);
        }
        statistics.history.select(PnlRange::Week);
        statistics.history.loaded(Snapshot {
            markets: Default::default(),
            range: PnlRange::Week,
            cutoff: 1,
            currency: crate::display_currency::DisplayCurrency::Usd,
            fiat: vec![],
            prices: [("coingecko:ethereum".into(), 400.0)].into(),
        });
        for metric in [SortMetric::PnlAmount, SortMetric::PnlPercentage] {
            statistics.sort_metric = metric;
            for ascending in [true, false] {
                statistics.ascending = ascending;
                assert_eq!(symbols(&statistics), ["ETH", "HYPE", "TEST"]);
            }
        }
        assert_eq!(statistics.asset(&eth).unwrap().pnl_usd(), Some(-100.0));
        assert_eq!(statistics.asset(&evm).unwrap().pnl_usd(), None);
        statistics.invalidate_wallets();
        assert_eq!(statistics.history.range, PnlRange::Week);
    }

    #[test]
    fn test_statistics_tracks_each_wallet_selection_and_prunes_removed_holdings() {
        let dir = std::env::temp_dir().join(format!("gw-statistics-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let store = LocalStore::open(Some(dir.clone())).unwrap();
        let chain = Chain::Solana;
        let wallet = |name: &str, address: &str| Wallet {
            id: WalletId::Multicoin(name.into()),
            name: name.into(),
            ..Wallet::mock_with_accounts(vec![Account::mock(chain, address), Account::mock(Chain::Bitcoin, "inactive")])
        };
        let wallets = [wallet("first", "shared"), wallet("second", "shared"), wallet("third", "other")];
        let token = |name: &str| Asset::new(AssetId::from_token(chain, name), name.into(), name.into(), 0, AssetType::SPL);
        let a = token("A");
        let b = token("B");
        for (wallet, asset) in wallets.iter().zip([&a, &b, &b]) {
            store.upsert_wallet(wallet.clone(), vec![Asset::from_chain(chain), asset.clone()]).unwrap();
        }
        for (wallet, amount) in wallets.iter().zip([5u32, 99, 100]) {
            store
                .save_account_balances(&wallet.id, vec![(wallet.account(chain).unwrap().address.clone(), AssetBalance::new(a.id.clone(), amount.into()))])
                .unwrap();
        }
        let mut stats = Statistics { refresh_id: 1, ..Default::default() };
        let requests = stats.prepare_accounts(&wallets, &store);
        assert!(!stats.needs_refresh(&wallets, &store));
        assert_eq!(requests.len(), 2);
        assert!(!stats.assets.contains_key(&Chain::Bitcoin.as_asset_id()));
        let shared = (chain, "shared".to_string());
        let other = (chain, "other".to_string());
        assert_eq!(stats.accounts[&shared].tokens, [a.id.clone(), b.id.clone()].into());
        assert_eq!(stats.accounts[&other].tokens, [b.id.clone()].into());
        let id = a.id.clone();
        assert_eq!(stats.asset(&id).unwrap().quantity, Some(5u32.into()));
        let rows = stats.wallet_rows(&id, &wallets);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "first");

        store.remove_asset(&wallets[0].id, &a.id).unwrap();
        assert!(stats.needs_refresh(&wallets, &store));
        stats.prepare_accounts(&wallets, &store);
        assert!(stats.asset(&id).is_none());
        assert!(!stats.accounts[&shared].balances.contains_key(&a.id));
        assert_eq!(stats.accounts[&shared].tokens, [b.id.clone()].into());
        assert!(stats.needs_refresh(&wallets[..2], &store));
        stats.prepare_accounts(&wallets[..2], &store);
        assert!(!stats.accounts.contains_key(&other));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn test_statistics_sums_only_requested_tokens_and_zeros_missing_balances() {
        let chain = Chain::Solana;
        let token = AssetId::from_token(chain, "FirstToken");
        let other = AssetId::from_token(chain, "OtherToken");
        let make_asset = |id| Asset::new(id, "Test Token".into(), "TEST".into(), 0, AssetType::SPL);
        let first = (chain, "first-address".into());
        let second = (chain, "second-address".into());
        let mut statistics = Statistics {
            assets: [(token.clone(), make_asset(token.clone())), (other.clone(), make_asset(other.clone()))].into(),
            accounts: [
                (
                    first.clone(),
                    AccountStatistics {
                        balances: [(other.clone(), AssetBalance::new(other.clone(), 99u32.into()))].into(),
                        tokens: [token.clone(), other.clone()].into(),
                    },
                ),
                (
                    second.clone(),
                    AccountStatistics {
                        tokens: [token.clone()].into(),
                        ..Default::default()
                    },
                ),
            ]
            .into(),
            refresh_id: 1,
            ..Statistics::default()
        };
        let account_update = |key, balances| StatisticsUpdate::Account {
            key,
            balances: Box::new(StatisticsAccountBalances {
                coin: Ok(AssetBalance::new_zero_balance(chain.as_asset_id())),
                staking: Ok(None),
                tokens: Ok(balances),
            }),
        };
        let mut debug = DebugLog::default();
        assert_eq!(statistics.account_tracking(), (0, 2));
        statistics.update(1, account_update(first, vec![AssetBalance::new(token.clone(), 2u32.into()), AssetBalance::new(token.clone(), 3u32.into())]), &mut debug);
        assert_eq!(statistics.account_tracking(), (1, 2));
        statistics.update(1, account_update(second, vec![AssetBalance::new(token.clone(), 7u32.into()), AssetBalance::new(other.clone(), 50u32.into())]), &mut debug);
        assert_eq!(statistics.account_tracking(), (2, 2));

        assert_eq!(statistics.asset(&token.clone()).unwrap().quantity.unwrap(), 12u32.into());
        assert_eq!(statistics.asset(&other.clone()).unwrap().quantity.unwrap(), 0u32.into());
    }
}

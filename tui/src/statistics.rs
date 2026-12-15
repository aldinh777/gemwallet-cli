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

use crate::app::{BackgroundEvent, FetchStatus, asset_24h_pnl_usd, asset_usd_value, compare_usd_desc, merge_staking_balance, total_asset_quantity};
use crate::debug_log::{DebugLog, LogLevel, error_reason};
use crate::network::{HypercoreBalances, HypercoreTokenBalance, MONERO_PRICE_KEY, PriceFetchOutcome, StatisticsAccountBalances, WalletNetwork};
use crate::storage::{LocalStore, MoneroScanBalance};

type AccountKey = (Chain, String);

#[derive(Debug)]
pub enum StatisticsUpdate {
    Account { key: AccountKey, token_ids: Vec<String>, balances: Box<StatisticsAccountBalances> },
    Hypercore(HypercoreBalances),
    Market { assets: Vec<Asset>, prices: PriceFetchOutcome, metadata_errors: Vec<(Chain, String)> },
    Finished,
}

#[derive(Default)]
struct AccountStatistics {
    balances: HashMap<AssetId, AssetBalance>,
    discovered: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SortMetric {
    #[default]
    Value,
    Price,
    PnlUsd,
    PnlPercentage,
}

impl SortMetric {
    pub(crate) const ALL: [Self; 4] = [Self::Value, Self::Price, Self::PnlPercentage, Self::PnlUsd];

    pub(crate) fn label(self, currency: &str) -> String {
        match self {
            Self::Value => format!("{currency} Value"),
            Self::Price => "Price".into(),
            Self::PnlPercentage => "Percentage".into(),
            Self::PnlUsd => "PnL".into(),
        }
    }

    fn cycle(self, forward: bool) -> Self {
        let index = Self::ALL.iter().position(|metric| *metric == self).expect("sort metric in cycle");
        let step = if forward { 1 } else { Self::ALL.len() - 1 };
        Self::ALL[(index + step) % Self::ALL.len()]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatisticsAssetId {
    Chain(AssetId),
    Monero,
}

impl StatisticsAssetId {
    pub fn is_native(&self) -> bool {
        match self {
            Self::Chain(id) => id.is_native(),
            Self::Monero => true,
        }
    }
}

#[derive(Default)]
pub struct Statistics {
    assets: HashMap<AssetId, Asset>,
    accounts: HashMap<AccountKey, AccountStatistics>,
    prices: HashMap<AssetId, Price>,
    monero_balances: HashMap<WalletId, MoneroScanBalance>,
    monero_price: Option<Price>,
    tracked_accounts: usize,
    without_discovery: usize,
    warnings: usize,
    pub hypercore_balances: Option<HypercoreBalances>,
    refresh_id: u64,
    task: Option<JoinHandle<()>>,
    pub selected: usize,
    pub detail: Option<StatisticsAssetId>,
    pub wallet_selected: usize,
    pub native_scroll: TableState,
    pub token_scroll: TableState,
    pub defi_scroll: TableState,
    sort_metric: SortMetric,
    ascending: bool,
    pub wallet_scroll: TableState,
    pub asset_click_targets: Vec<(Rect, StatisticsAssetId)>,
}

pub struct StatisticsAsset<'a> {
    pub id: StatisticsAssetId,
    pub symbol: &'a str,
    pub name: &'a str,
    pub decimals: u32,
    pub price: Option<&'a Price>,
    pub quantity: Option<BigUint>,
    pub usd: Option<f64>,
}

impl StatisticsAsset<'_> {
    pub fn pnl(&self) -> Option<(f64, f64)> {
        let percentage = self.price?.price_change_percentage_24h;
        (percentage.is_finite() && percentage > -100.0).then_some((asset_24h_pnl_usd(self.usd?, percentage), percentage))
    }

    fn sort_value(&self, metric: SortMetric) -> Option<f64> {
        match metric {
            SortMetric::Value => self.usd,
            SortMetric::Price => self.price.map(|price| price.price),
            SortMetric::PnlUsd => self.pnl().map(|(amount, _)| amount),
            SortMetric::PnlPercentage => self.pnl().map(|(_, percentage)| percentage),
        }
    }
}

impl Statistics {
    pub fn display_price(&self, id: Option<&AssetId>, wallet_price: Option<&Price>) -> Option<Price> {
        let quote = match id {
            Some(id) => self.prices.get(&normalized_id(id)),
            None => self.monero_price.as_ref(),
        };
        quote.into_iter().chain(wallet_price).filter(|p| p.price.is_finite() && p.price > 0.0).max_by_key(|p| p.updated_at).copied()
    }

    pub(crate) fn sorting(&self) -> (SortMetric, bool) {
        (self.sort_metric, self.ascending)
    }

    pub fn account_tracking(&self) -> (usize, usize) {
        (self.tracked_accounts, self.accounts.len())
    }

    pub(crate) fn refresh_status(&self) -> FetchStatus {
        if self.task.is_some() {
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
        for wallet in wallets {
            self.update_monero_balance(&wallet.id, store);
        }
    }

    pub fn update_monero_balance(&mut self, wallet_id: &WalletId, store: &LocalStore) {
        if let Some(balance) = store.monero_scanned_balance(wallet_id) {
            self.monero_balances.insert(wallet_id.clone(), balance);
        } else {
            self.monero_balances.remove(wallet_id);
        }
    }

    pub fn update_monero_price(&mut self, price: Option<Price>) {
        if let Some(price) = price.filter(|price| price.price.is_finite() && price.price > 0.0)
            && self.monero_price.as_ref().is_none_or(|current| price.updated_at >= current.updated_at)
        {
            self.monero_price = Some(price);
        }
    }

    pub fn refresh(&mut self, wallets: &[Wallet], store: &LocalStore, network: Arc<WalletNetwork>, tx: mpsc::UnboundedSender<BackgroundEvent>) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.refresh_id = self.refresh_id.wrapping_add(1);
        let refresh_id = self.refresh_id;
        let mut accounts = HashMap::new();
        let mut tracked_assets = HashMap::new();
        for wallet in wallets {
            for asset in store.wallet_assets(&wallet.id) {
                if !asset.id.is_native_mirror() && wallet.accounts.iter().any(|account| account.chain == asset.chain()) {
                    tracked_assets.entry(normalized_id(&asset.id)).or_insert(asset);
                }
            }
            let cached = store.wallet_account_balances(&wallet.id);
            let legacy = store.wallet_balances(&wallet.id);
            for account in &wallet.accounts {
                let key = account_key(account);
                let snapshot: &mut AccountStatistics = accounts.entry(key).or_default();
                let only_account = wallet.accounts.iter().filter(|other| other.chain == account.chain).count() == 1;
                if only_account {
                    seed_balances(snapshot, legacy.values().filter(|balance| balance.asset_id.chain == account.chain));
                }
                if let Some(balances) = cached.get(&account.address) {
                    for balance in balances.values().filter(|balance| balance.asset_id.chain == account.chain) {
                        snapshot.balances.insert(normalized_id(&balance.asset_id), balance.clone());
                    }
                }
                let native = Asset::from_chain(account.chain);
                tracked_assets.entry(native.id.clone()).or_insert(native);
            }
        }
        for (key, snapshot) in &mut accounts {
            if let Some(previous) = self.accounts.remove(key) {
                if previous.discovered {
                    snapshot.balances.retain(|id, _| id.is_native());
                }
                snapshot.balances.extend(previous.balances);
                snapshot.discovered = previous.discovered;
            }
        }
        self.accounts = accounts;
        self.assets.extend(tracked_assets.clone());
        self.assets.retain(|id, _| tracked_assets.contains_key(id) || self.accounts.values().any(|account| account.balances.contains_key(id)));
        let mut cached_prices = store.prices();
        self.update_monero_price(cached_prices.remove(MONERO_PRICE_KEY));
        for (key, price) in normalized_price_entries(cached_prices) {
            self.prices.entry(key).or_insert(price);
        }
        self.load_monero_wallets(wallets, store);
        let include_monero = !self.monero_balances.is_empty();
        let hypercore_addresses: Vec<_> = self.accounts.keys().filter(|(chain, _)| *chain == Chain::HyperCore).map(|(_, address)| address.clone()).collect();
        self.hypercore_balances = None;
        self.tracked_accounts = 0;
        self.warnings = 0;
        self.without_discovery = 0;
        if self.accounts.is_empty() && !include_monero {
            return;
        }
        let accounts: Vec<_> = wallets
            .iter()
            .flat_map(|wallet| &wallet.accounts)
            .map(|account| (account_key(account), account.clone()))
            .collect::<HashMap<_, _>>()
            .into_values()
            .collect();
        let mut assets = self.assets.clone();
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
            let assets_and_prices = async {
                let mut discovered = HashSet::new();
                let mut requests = stream::iter(accounts)
                    .map(|account| {
                        let network = &network;
                        let token_ids = tracked_assets.values().filter(|asset| asset.chain() == account.chain).filter_map(|asset| asset.id.token_id.clone()).collect::<Vec<_>>();
                        async move {
                            let balances = network.fetch_statistics_account(&account, token_ids.clone()).await;
                            (account_key(&account), token_ids, balances)
                        }
                    })
                    .buffer_unordered(12);
                while let Some((key, token_ids, balances)) = requests.next().await {
                    if let Ok(tokens) = &balances.tokens {
                        discovered.extend(tokens.balances.iter().filter(|item| is_statistics_token(&item.asset_id, key.0)).map(|item| normalized_id(&item.asset_id)));
                    }
                    let update = StatisticsUpdate::Account {
                        key,
                        token_ids,
                        balances: Box::new(balances),
                    };
                    if tx.send(BackgroundEvent::StatisticsLoaded { refresh_id, update }).is_err() {
                        return;
                    }
                }

                let known_ids: HashSet<_> = assets.keys().cloned().collect();
                let unknown = discovered.difference(&known_ids).cloned().collect::<Vec<_>>();
                let mut metadata = stream::iter(unknown)
                    .map(|id| {
                        let network = &network;
                        async move {
                            let token = id.token_id.clone().expect("discovered token ID");
                            let result = network.fetch_token_data(id.chain, token).await;
                            match result {
                                Ok(asset) if normalized_id(&asset.id) == id => Ok(asset),
                                Ok(_) => Err((id.chain, "Metadata returned a different asset".into())),
                                Err(error) => Err((id.chain, error_reason(&error))),
                            }
                        }
                    })
                    .buffer_unordered(8);
                let mut metadata_errors = Vec::new();
                let mut new_assets = Vec::new();
                while let Some(result) = metadata.next().await {
                    match result {
                        Ok(asset) => {
                            assets.insert(normalized_id(&asset.id), asset.clone());
                            new_assets.push(asset);
                        }
                        Err(error) => metadata_errors.push(error),
                    }
                }
                let assets = assets.into_values().collect::<Vec<_>>();
                let first_batch_len = assets.len().min(100);
                let mut prices = network.fetch_prices(&assets[..first_batch_len], include_monero).await;
                for batch in assets[first_batch_len..].chunks(100) {
                    let outcome = network.fetch_prices(batch, false).await;
                    prices.prices.extend(outcome.prices);
                    prices.errors.extend(outcome.errors);
                }
                let update = StatisticsUpdate::Market { assets: new_assets, prices, metadata_errors };
                let _ = tx.send(BackgroundEvent::StatisticsLoaded { refresh_id, update });
            };
            tokio::join!(assets_and_prices, hypercore);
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
            StatisticsUpdate::Account { key, token_ids, balances } => {
                let snapshot = self.accounts.get_mut(&key).expect("account in current refresh");
                let StatisticsAccountBalances { coin, staking, tokens } = *balances;
                self.tracked_accounts += usize::from(coin.is_ok());
                let chain = key.0;
                let discovery_error = tokens.as_ref().ok().and_then(|tokens| tokens.discovery_error.as_ref());
                for (operation, error) in [
                    ("native balance", coin.as_ref().err()),
                    ("staking balance", staking.as_ref().err()),
                    ("tracked token balances", tokens.as_ref().err()),
                    ("token discovery", discovery_error),
                ] {
                    if let Some(error) = error {
                        debug.record(LogLevel::Error, format!("Statistics · {chain} {operation} · {error}"));
                    }
                }
                if let Ok(tokens) = &tokens
                    && !tokens.discovered
                {
                    let tracked = token_ids.len();
                    debug.record(LogLevel::Info, format!("Statistics · {chain} · Discovery unavailable · {tracked} tracked contracts"));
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
                        self.warnings += usize::from(tokens.discovery_error.is_some());
                        self.without_discovery += usize::from(!tokens.discovered);
                        snapshot.discovered = tokens.discovered;
                        if tokens.discovered {
                            snapshot.balances.retain(|id, _| id.is_native());
                        }
                        if !tokens.discovered {
                            for token in token_ids {
                                let id = AssetId::from_token(key.0, &token);
                                snapshot.balances.insert(normalized_id(&id), AssetBalance::new_zero_balance(id));
                            }
                        }
                        let mut current = HashMap::new();
                        for balance in tokens.balances.into_iter().filter(|balance| is_statistics_token(&balance.asset_id, key.0)) {
                            let id = normalized_id(&balance.asset_id);
                            current.entry(id).and_modify(|total: &mut AssetBalance| add_balance(&mut total.balance, &balance.balance)).or_insert(balance);
                        }
                        snapshot.balances.extend(current);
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
            StatisticsUpdate::Market { assets, mut prices, metadata_errors } => {
                self.warnings += metadata_errors.len() + prices.errors.len();
                for (chain, reason) in metadata_errors {
                    debug.record(LogLevel::Error, format!("Statistics · {chain} token metadata · {reason}"));
                }
                debug.record_prices("Statistics", &prices.errors);
                debug.record(LogLevel::Info, format!("Statistics market data refreshed · {} unavailable · {} without discovery", self.warnings, self.without_discovery));
                self.update_monero_price(prices.prices.remove(MONERO_PRICE_KEY));
                self.prices.extend(normalized_price_entries(prices.prices));
                self.assets.extend(assets.into_iter().map(|asset| (normalized_id(&asset.id), asset)));
            }
            StatisticsUpdate::Finished => self.task = None,
        }
    }

    pub fn sorted_hypercore_tokens(&self) -> Vec<&HypercoreTokenBalance> {
        let mut tokens: Vec<_> = self.hypercore_balances.iter().flat_map(HypercoreBalances::tokens_with_balance).collect();
        let value = |token: &HypercoreTokenBalance| match self.sort_metric {
            SortMetric::Value => token.usd_value(),
            SortMetric::Price => token.usd_price(),
            SortMetric::PnlUsd => token.market_pnl(),
            SortMetric::PnlPercentage => token.price_change_24h(),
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

    pub fn hypercore_totals_adjustment(&self) -> Option<(f64, f64)> {
        let balances = self.hypercore_balances.as_ref()?;
        let usd = balances.tokens_with_balance().filter_map(HypercoreTokenBalance::usd_value).reduce(|total, value| total + value)?;
        let pnl: f64 = balances.tokens_with_balance().filter_map(HypercoreTokenBalance::market_pnl).sum();
        let mut counted_usd = 0.0;
        let mut counted_pnl = 0.0;
        for ((chain, _), account) in &self.accounts {
            if *chain != Chain::HyperCore {
                continue;
            }
            for (id, balance) in &account.balances {
                if balances.tokens_with_balance().any(|token| token.includes_priced_spot(id))
                    && let Some(asset) = self.representative_asset(id)
                    && let Some(price) = self.market_price(asset)
                {
                    let decimals = if id.is_native() { ChainAsset::from_chain(*chain).asset.decimals } else { asset.decimals };
                    let spot_usd = BigNumberFormatter::f64_value(balance.balance.available.clone(), decimals) * price.price;
                    counted_usd += spot_usd;
                    counted_pnl += asset_24h_pnl_usd(spot_usd, price.price_change_percentage_24h);
                }
            }
        }
        Some((usd - counted_usd, pnl - counted_pnl))
    }

    pub fn asset(&self, id: &StatisticsAssetId) -> Option<StatisticsAsset<'_>> {
        match id {
            StatisticsAssetId::Chain(id) => Some(self.asset_for_accounts(self.representative_asset(id)?, self.accounts.iter())),
            StatisticsAssetId::Monero if !self.monero_balances.is_empty() => {
                let mut latest = HashMap::new();
                for balance in self.monero_balances.values() {
                    let current = latest.entry(&balance.address).or_insert(balance);
                    if (balance.height, balance.total) > (current.height, current.total) {
                        *current = balance;
                    }
                }
                let quantity = latest.values().filter_map(|balance| balance.total).map(BigUint::from).reduce(|total, balance| total + balance);
                Some(self.monero_row(quantity))
            }
            StatisticsAssetId::Monero => None,
        }
    }

    pub fn rows(&self) -> Vec<StatisticsAsset<'_>> {
        let ids: HashSet<_> = self.assets.keys().map(statistics_asset_id).collect();
        let mut rows: Vec<_> = ids.into_iter().filter_map(|id| self.asset(&StatisticsAssetId::Chain(id))).collect();
        rows.extend(self.asset(&StatisticsAssetId::Monero));
        rows.sort_by(|a, b| {
            let (a_value, b_value) = (a.sort_value(self.sort_metric), b.sort_value(self.sort_metric));
            let order = match (a_value, b_value) {
                (Some(a), Some(b)) if self.ascending => a.total_cmp(&b),
                _ => compare_usd_desc(a_value, b_value),
            };
            b.id.is_native().cmp(&a.id.is_native()).then(order).then_with(|| a.symbol.cmp(b.symbol)).then_with(|| match (&a.id, &b.id) {
                (StatisticsAssetId::Chain(a), StatisticsAssetId::Chain(b)) => a.to_string().cmp(&b.to_string()),
                _ => std::cmp::Ordering::Equal,
            })
        });
        rows
    }

    pub fn wallet_rows<'a>(&'a self, id: &StatisticsAssetId, wallets: &'a [Wallet]) -> Vec<(&'a str, StatisticsAsset<'a>)> {
        let mut rows: Vec<_> = match id {
            StatisticsAssetId::Monero => wallets
                .iter()
                .filter_map(|wallet| {
                    let quantity = self.monero_balances.get(&wallet.id)?.total.map(BigUint::from);
                    Some((wallet.name.as_str(), self.monero_row(quantity)))
                })
                .collect(),
            StatisticsAssetId::Chain(id) => {
                let Some(asset) = self.representative_asset(id) else { return Vec::new() };
                wallets
                    .iter()
                    .filter_map(|wallet| {
                        let keys: HashSet<_> = wallet.accounts.iter().filter(|account| asset_includes_chain(asset, account.chain)).map(account_key).collect();
                        (!keys.is_empty()).then(|| {
                            let accounts = keys.iter().filter_map(|key| self.accounts.get_key_value(key));
                            (wallet.name.as_str(), self.asset_for_accounts(asset, accounts))
                        })
                    })
                    .collect()
            }
        };
        rows.sort_by(|(_, a), (_, b)| b.quantity.cmp(&a.quantity));
        rows
    }

    fn monero_row(&self, quantity: Option<BigUint>) -> StatisticsAsset<'_> {
        let price = self.monero_price.as_ref();
        let decimals = 12;
        let usd = quantity.as_ref().zip(price).map(|(quantity, price)| BigNumberFormatter::f64_value(quantity.clone(), decimals) * price.price);
        StatisticsAsset {
            id: StatisticsAssetId::Monero,
            name: "Monero",
            symbol: "XMR",
            decimals,
            price,
            quantity,
            usd,
        }
    }

    fn representative_asset(&self, id: &AssetId) -> Option<&Asset> {
        let id = statistics_asset_id(id);
        self.assets
            .get(&id)
            .or_else(|| self.assets.values().filter(|asset| statistics_asset_id(&asset.id) == id).min_by_key(|asset| asset.id.chain.as_ref()))
    }

    fn market_price(&self, asset: &Asset) -> Option<&Price> {
        let valid_price = |id: &AssetId| self.prices.get(id).filter(|price| price.price.is_finite() && price.price > 0.0);
        let id = statistics_asset_id(&asset.id);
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
        let mut balance = None;
        for ((chain, _), account) in accounts {
            if !asset_includes_chain(asset, *chain) {
                continue;
            }
            let holding_id = if id.is_native() { chain.as_asset_id() } else { id.clone() };
            if let Some(value) = account.balances.get(&holding_id) {
                let total = balance.get_or_insert_with(|| AssetBalance::new_zero_balance(asset.id.clone()));
                let source_decimals = if id.is_native() { ChainAsset::from_chain(*chain).asset.decimals } else { asset.decimals };
                let scale = num_bigint::BigUint::from(10u32).pow(asset.decimals - source_decimals);
                total.balance.available += &value.balance.available * &scale;
                total.balance.staked += &value.balance.staked * &scale;
                total.balance.frozen += &value.balance.frozen * &scale;
                total.balance.locked += &value.balance.locked * scale;
            } else if id.is_token() && account.discovered {
                balance.get_or_insert_with(|| AssetBalance::new_zero_balance(asset.id.clone()));
            }
        }
        let price = self.market_price(asset);
        let usd = balance.as_ref().and_then(|balance| asset_usd_value(asset, Some(balance), price));
        StatisticsAsset {
            id: StatisticsAssetId::Chain(asset.id.clone()),
            symbol: &asset.symbol,
            name: &asset.name,
            decimals: asset.decimals,
            price,
            quantity: balance.as_ref().map(total_asset_quantity),
            usd,
        }
    }

    pub fn open_asset(&mut self, id: StatisticsAssetId) {
        self.detail = Some(match id {
            StatisticsAssetId::Chain(id) => StatisticsAssetId::Chain(statistics_asset_id(&id)),
            StatisticsAssetId::Monero => StatisticsAssetId::Monero,
        });
        self.wallet_selected = 0;
        self.wallet_scroll = TableState::default();
    }

    pub fn handle_key(&mut self, key: KeyEvent, wallets: &[Wallet]) {
        if let Some(id) = self.detail.as_ref().filter(|id| self.asset(id).is_some()) {
            let len = self.wallet_rows(id, wallets).len();
            match key.code {
                KeyCode::Char('h') | KeyCode::Left | KeyCode::Esc => self.detail = None,
                KeyCode::Char('j') | KeyCode::Down => self.wallet_selected = (self.wallet_selected + 1).min(len.saturating_sub(1)),
                KeyCode::Char('k') | KeyCode::Up => self.wallet_selected = self.wallet_selected.saturating_sub(1),
                _ => {}
            }
        } else {
            if matches!(key.code, KeyCode::Char('<' | '>' | 's')) {
                match key.code {
                    KeyCode::Char('s') => self.ascending = !self.ascending,
                    _ => self.sort_metric = self.sort_metric.cycle(key.code == KeyCode::Char('>')),
                }
                self.selected = 0;
                self.native_scroll = TableState::default();
                self.token_scroll = TableState::default();
                self.defi_scroll = TableState::default();
                return;
            }
            let rows = self.rows();
            let count = rows.len() + self.hypercore_balances.iter().flat_map(HypercoreBalances::tokens_with_balance).count();
            match key.code {
                KeyCode::Char('j') | KeyCode::Down => self.selected = (self.selected + 1).min(count.saturating_sub(1)),
                KeyCode::Char('k') | KeyCode::Up => self.selected = self.selected.min(count).saturating_sub(1),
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

fn normalized_price_entries(prices: HashMap<String, Price>) -> impl Iterator<Item = (AssetId, Price)> {
    prices.into_iter().filter_map(|(key, price)| AssetId::new(&key).map(|id| (normalized_id(&id), price)))
}

fn normalized_id(id: &AssetId) -> AssetId {
    if id.chain.chain_type() == primitives::ChainType::Ethereum
        && let Some(token) = id.token_id.as_ref()
    {
        return AssetId::from_token(id.chain, &token.to_ascii_lowercase());
    }
    id.clone()
}

fn is_statistics_token(id: &AssetId, chain: Chain) -> bool {
    id.chain == chain && id.is_token() && !normalized_id(id).is_native_mirror()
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
    use crate::network::StatisticsTokenBalances;
    use primitives::AssetType;

    #[test]
    fn test_monero_key_import_counts_latest_scan_once_per_address() {
        let mut stats = Statistics::default();
        for (id, address, height, total) in [
            (WalletId::Multicoin("first".into()), "xmr", 40, 80),
            (WalletId::MoneroPrivateKey("xmr".into()), "xmr", 50, 25),
            (WalletId::MoneroPrivateKey("other".into()), "other", 40, 10),
        ] {
            stats.monero_balances.insert(
                id,
                MoneroScanBalance {
                    address: address.into(),
                    height: Some(height),
                    total: Some(total),
                },
            );
        }
        assert_eq!(stats.asset(&StatisticsAssetId::Monero).unwrap().quantity, Some(35u32.into()));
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
                    discovered: false,
                },
            )]
            .into(),
            ..Statistics::default()
        };
        let mut update = PriceFetchOutcome::default();
        update.prices.insert(id.to_string(), Price::new(3.0, 20.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));

        statistics.update(
            0,
            StatisticsUpdate::Market {
                assets: Vec::new(),
                prices: update,
                metadata_errors: Vec::new(),
            },
            &mut DebugLog::default(),
        );

        let row = statistics.asset(&StatisticsAssetId::Chain(id.clone())).unwrap();
        assert_eq!(row.usd, Some(6.0));
        assert_eq!(row.pnl(), Some((1.0, 20.0)));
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
                        discovered: false,
                    },
                ),
                (
                    (evm.chain, "hype".into()),
                    AccountStatistics {
                        balances: [make_balance(&evm, 1_000_000_000_000_000_000)].into(),
                        discovered: false,
                    },
                ),
                (
                    (eth.chain, "eth".into()),
                    AccountStatistics {
                        balances: [make_balance(&eth, 500_000_000_000_000_000), make_balance(&token, 2)].into(),
                        discovered: false,
                    },
                ),
            ]
            .into(),
            prices: [make_price(&core, 90.0, 20.0), make_price(&evm, 100.0, 25.0), make_price(&eth, 200.0, 26.0), make_price(&token, 1_000.0, 50.0)].into(),
            ..Statistics::default()
        };

        let symbols = |statistics: &Statistics| statistics.rows().iter().map(|row| row.symbol.to_string()).collect::<Vec<_>>();
        let hype = statistics.asset(&StatisticsAssetId::Chain(core.clone())).unwrap();
        assert_eq!(hype.id, StatisticsAssetId::Chain(evm));
        assert_eq!(hype.quantity.unwrap(), 1_300_000_000_000_000_000u128.into());
        assert_eq!(hype.usd, Some(130.0));

        statistics.update(
            0,
            StatisticsUpdate::Hypercore(HypercoreBalances {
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
        assert!((usd - 18.0).abs() < 1e-10);
        assert!((pnl + 1.5).abs() < 1e-10);

        assert_eq!(symbols(&statistics), ["HYPE", "ETH", "TEST"]);

        for (key, metric, expected) in [
            ('<', SortMetric::PnlUsd, ["HYPE", "ETH", "TEST"]),
            ('>', SortMetric::Value, ["HYPE", "ETH", "TEST"]),
            ('s', SortMetric::Value, ["ETH", "HYPE", "TEST"]),
            ('>', SortMetric::Price, ["HYPE", "ETH", "TEST"]),
            ('s', SortMetric::Price, ["ETH", "HYPE", "TEST"]),
            ('>', SortMetric::PnlPercentage, ["ETH", "HYPE", "TEST"]),
            ('>', SortMetric::PnlUsd, ["HYPE", "ETH", "TEST"]),
            ('s', SortMetric::PnlUsd, ["ETH", "HYPE", "TEST"]),
            ('<', SortMetric::PnlPercentage, ["HYPE", "ETH", "TEST"]),
        ] {
            statistics.handle_key(KeyEvent::from(KeyCode::Char(key)), &[]);
            assert_eq!(statistics.sorting().0, metric);
            assert_eq!(symbols(&statistics), expected);
        }
    }

    #[test]
    fn test_statistics_discovery_sums_token_accounts_and_drops_disappeared_balances() {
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
                        discovered: true,
                    },
                ),
                (second.clone(), AccountStatistics::default()),
            ]
            .into(),
            refresh_id: 1,
            ..Statistics::default()
        };
        let account_update = |key, balances| StatisticsUpdate::Account {
            key,
            token_ids: Vec::new(),
            balances: Box::new(StatisticsAccountBalances {
                coin: Ok(AssetBalance::new_zero_balance(chain.as_asset_id())),
                staking: Ok(None),
                tokens: Ok(StatisticsTokenBalances {
                    balances,
                    discovered: true,
                    discovery_error: None,
                }),
            }),
        };
        let mut debug = DebugLog::default();
        assert_eq!(statistics.account_tracking(), (0, 2));
        statistics.update(1, account_update(first, vec![AssetBalance::new(token.clone(), 2u32.into()), AssetBalance::new(token.clone(), 3u32.into())]), &mut debug);
        assert_eq!(statistics.account_tracking(), (1, 2));
        statistics.update(1, account_update(second, vec![AssetBalance::new(token.clone(), 7u32.into())]), &mut debug);
        assert_eq!(statistics.account_tracking(), (2, 2));

        assert_eq!(statistics.asset(&StatisticsAssetId::Chain(token.clone())).unwrap().quantity.unwrap(), 12u32.into());
        assert_eq!(statistics.asset(&StatisticsAssetId::Chain(other.clone())).unwrap().quantity.unwrap(), 0u32.into());
    }
}

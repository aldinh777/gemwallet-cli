use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Instant;

use num_bigint::BigUint;
use number_formatter::BigNumberFormatter;
use primitives::{Asset, AssetBalance, AssetId, Balance, Chain, Price, Wallet};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FetchStatus {
    #[default]
    Idle,
    Pending,
    Success,
    Failed(String),
}

pub fn combine_fetch_statuses<'a>(statuses: impl IntoIterator<Item = &'a FetchStatus>) -> FetchStatus {
    let mut has_success = false;
    let mut first_failure: Option<&str> = None;
    for status in statuses {
        match status {
            FetchStatus::Pending => return FetchStatus::Pending,
            FetchStatus::Failed(err) if first_failure.is_none() => first_failure = Some(err.as_str()),
            FetchStatus::Success => has_success = true,
            FetchStatus::Idle | FetchStatus::Failed(_) => {}
        }
    }
    if let Some(err) = first_failure {
        FetchStatus::Failed(err.to_string())
    } else if has_success {
        FetchStatus::Success
    } else {
        FetchStatus::Idle
    }
}

#[derive(Debug, Clone, Default)]
pub struct PriceFetchOutcome {
    pub prices: HashMap<String, Price>,
    pub errors: HashMap<String, String>,
}

pub struct GemWalletPortfolio {
    pub last_balance: Option<Instant>,
    pub last_price: Option<Instant>,
    pub balances_hidden: bool,
    pub refresh_seconds: u32,
    last_refresh: Instant,
    pub wallets: Vec<Wallet>,
    pub active_wallet: Option<Wallet>,
    pub assets: Vec<Asset>,
    pub pins: BTreeSet<String>,
    pub balances: HashMap<String, AssetBalance>,
    pub account_balances: HashMap<String, HashMap<String, AssetBalance>>,
    pub prices: HashMap<String, Price>,
    pub balance_statuses: HashMap<(String, String), FetchStatus>,
    pending_staking_balances: HashSet<(String, String)>,
    pub price_statuses: HashMap<String, FetchStatus>,
    pub balance_refresh_id: u64,
    pub outputs_changed_during_refresh: HashSet<(Chain, String)>,
    pub price_refresh_id: u64,
    pub last_price_errors: HashMap<String, String>,
}

impl GemWalletPortfolio {
    pub fn new(wallets: Vec<Wallet>, active_wallet: Option<Wallet>, balances_hidden: bool) -> Self {
        Self {
            last_balance: None,
            last_price: None,
            balances_hidden,
            refresh_seconds: 0,
            last_refresh: Instant::now(),
            wallets,
            active_wallet,
            assets: Vec::new(),
            pins: BTreeSet::new(),
            balances: HashMap::new(),
            account_balances: HashMap::new(),
            prices: HashMap::new(),
            balance_statuses: HashMap::new(),
            pending_staking_balances: HashSet::new(),
            price_statuses: HashMap::new(),
            balance_refresh_id: 0,
            outputs_changed_during_refresh: HashSet::new(),
            price_refresh_id: 0,
            last_price_errors: HashMap::new(),
        }
    }

    pub fn select_wallet(&mut self, wallet: Option<Wallet>) -> bool {
        let changed = self.active_wallet.as_ref().map(|wallet| &wallet.id) != wallet.as_ref().map(|wallet| &wallet.id);
        self.active_wallet = wallet;
        if changed || self.active_wallet.is_none() {
            self.last_price = None;
            self.last_balance = None;
            self.pending_staking_balances.clear();
            self.last_price_errors.clear();
            self.pins.clear();
            self.assets.clear();
            self.balances.clear();
            self.account_balances.clear();
            self.balance_statuses.clear();
            self.price_statuses.clear();
        }
        changed
    }

    pub fn replace_assets(&mut self, assets: Vec<Asset>, local_asset: Option<Asset>) {
        self.assets = assets;
        let active_asset_keys: HashSet<String> = self.assets.iter().map(|asset| asset.id.to_string()).collect();
        let price_keys = self.active_price_keys(local_asset);
        self.price_statuses.retain(|key, _| price_keys.contains(key));
        self.balance_statuses.retain(|(key, _), _| active_asset_keys.contains(key));
    }

    pub fn accepts_balance_update(&self, refresh_id: u64) -> bool {
        refresh_id == 0 || refresh_id == self.balance_refresh_id
    }

    pub fn accepts_price_update(&self, refresh_id: u64) -> bool {
        refresh_id == 0 || refresh_id == self.price_refresh_id
    }

    pub fn refresh_due(&self) -> bool {
        self.refresh_seconds > 0 && self.last_refresh.elapsed().as_secs() >= u64::from(self.refresh_seconds)
    }

    pub fn begin_refresh(&mut self, local_asset: Option<Asset>) -> Option<Wallet> {
        self.last_refresh = Instant::now();
        let wallet = self.active_wallet.clone()?;
        self.begin_discovery(local_asset);
        self.mark_active_staking_balances_pending();
        Some(wallet)
    }

    pub fn begin_discovery(&mut self, local_asset: Option<Asset>) {
        self.balance_refresh_id = self.balance_refresh_id.wrapping_add(1);
        self.mark_active_balances_pending();
        self.begin_price_refresh(local_asset);
    }

    pub fn begin_price_refresh(&mut self, local_asset: Option<Asset>) -> u64 {
        self.price_refresh_id = self.price_refresh_id.wrapping_add(1);
        self.mark_active_prices_pending(local_asset);
        self.last_price_errors.clear();
        self.price_refresh_id
    }

    pub fn sort_by_usd_balance(&mut self) {
        let balances = &self.balances;
        let prices = &self.prices;
        self.assets.sort_by(|a, b| {
            let a_key = a.id.to_string();
            let b_key = b.id.to_string();
            let a_usd = asset_usd_value(a, balances.get(&a_key), prices.get(&a_key));
            let b_usd = asset_usd_value(b, balances.get(&b_key), prices.get(&b_key));
            compare_usd_desc(a_usd, b_usd)
        });
    }

    pub fn holding_balance_status(&self, asset: &Asset, address: &str) -> FetchStatus {
        let key = (asset.id.to_string(), address.to_string());
        if self.pending_staking_balances.contains(&key) {
            FetchStatus::Pending
        } else {
            self.balance_statuses.get(&key).cloned().unwrap_or(FetchStatus::Idle)
        }
    }

    pub fn asset_price_status(&self, asset_id: &AssetId) -> FetchStatus {
        self.price_statuses.get(&asset_id.to_string()).cloned().unwrap_or(FetchStatus::Idle)
    }

    pub fn holding_balance(&self, asset: &Asset, address: &str) -> Option<&AssetBalance> {
        let key = asset.id.to_string();
        if let Some(bal) = self.account_balances.get(address).and_then(|map| map.get(&key)) {
            return Some(bal);
        }
        let account_count = self.active_wallet.as_ref().map(|wallet| wallet.accounts.iter().filter(|acc| acc.chain == asset.chain()).count()).unwrap_or(0);
        if account_count <= 1 {
            return self.balances.get(&key);
        }
        None
    }

    fn mark_active_balances_pending(&mut self) {
        self.outputs_changed_during_refresh.clear();
        self.balance_statuses.clear();
        self.pending_staking_balances.clear();
        let Some(wallet) = &self.active_wallet else {
            return;
        };
        for asset in &self.assets {
            let asset_key = asset.id.to_string();
            for account in wallet.accounts.iter().filter(|acc| acc.chain == asset.chain()) {
                self.balance_statuses.insert((asset_key.clone(), account.address.clone()), FetchStatus::Pending);
            }
        }
    }

    fn mark_active_staking_balances_pending(&mut self) {
        let Some(wallet) = &self.active_wallet else {
            return;
        };
        self.pending_staking_balances = wallet
            .accounts
            .iter()
            .filter(|account| account.chain.supports_staking_balance() && self.assets.iter().any(|asset| asset.chain() == account.chain && asset.id.is_native()))
            .map(|account| (account.chain.as_asset_id().to_string(), account.address.clone()))
            .collect();
    }

    fn active_price_keys(&self, local_asset: Option<Asset>) -> HashSet<String> {
        self.assets.iter().map(|asset| asset.id.to_string()).chain(local_asset.map(|asset| asset.id.to_string())).collect()
    }

    fn mark_active_prices_pending(&mut self, local_asset: Option<Asset>) {
        self.price_statuses = self.active_price_keys(local_asset).into_iter().map(|key| (key, FetchStatus::Pending)).collect();
    }

    pub fn apply_price_outcome(&mut self, local_asset: Option<Asset>, outcome: &PriceFetchOutcome) {
        if !outcome.prices.is_empty() {
            self.last_price = Some(Instant::now());
        }
        self.last_price_errors.clone_from(&outcome.errors);
        for key in self.active_price_keys(local_asset) {
            if let Some(err) = outcome.errors.get(&key) {
                self.price_statuses.insert(key, FetchStatus::Failed(err.clone()));
            } else if outcome.prices.get(&key).is_some_and(|p| p.price.is_finite() && p.price > 0.0) {
                self.price_statuses.insert(key, FetchStatus::Success);
            } else if self.price_statuses.get(&key) == Some(&FetchStatus::Pending) {
                self.price_statuses.insert(key, FetchStatus::Failed("Price unavailable".to_string()));
            }
        }
    }

    pub fn reconcile_staking_statuses(&mut self, errors: &[String]) {
        for key in self.pending_staking_balances.drain() {
            if self.balance_statuses.get(&key) == Some(&FetchStatus::Pending) {
                self.balance_statuses.insert(key, FetchStatus::Success);
            }
        }
        if let Some(wallet) = &self.active_wallet {
            for error in errors {
                if let Some(account) = wallet.accounts.iter().find(|account| error.contains(&account.address)) {
                    self.balance_statuses.insert((account.chain.as_asset_id().to_string(), account.address.clone()), FetchStatus::Failed(error.clone()));
                }
            }
        }
    }

    pub fn set_chain_balance_status(&mut self, chain: Chain, status: FetchStatus) {
        if let Some(wallet) = &self.active_wallet {
            for asset in self.assets.iter().filter(|a| a.chain() == chain) {
                let asset_key = asset.id.to_string();
                for account in wallet.accounts.iter().filter(|acc| acc.chain == chain) {
                    self.balance_statuses.insert((asset_key.clone(), account.address.clone()), status.clone());
                }
            }
        }
    }

    pub fn reconcile_balance_statuses(&mut self, balances: &[(String, AssetBalance)], errors: &[String]) {
        for (address, balance) in balances {
            self.balance_statuses.insert((balance.asset_id.to_string(), address.clone()), FetchStatus::Success);
        }
        let Some(wallet) = &self.active_wallet else {
            return;
        };
        if errors.is_empty() && !balances.is_empty() {
            self.last_balance = Some(Instant::now());
        }
        for asset in &self.assets {
            let asset_key = asset.id.to_string();
            let chain_name = asset.chain().to_string();
            for account in wallet.accounts.iter().filter(|acc| acc.chain == asset.chain()) {
                let key = (asset_key.clone(), account.address.clone());
                if self.balance_statuses.get(&key) == Some(&FetchStatus::Pending) {
                    if errors.is_empty() {
                        self.balance_statuses.insert(key, FetchStatus::Success);
                    } else {
                        let matched_error = errors
                            .iter()
                            .find(|err| err.contains(&account.address) || err.contains(&chain_name))
                            .or_else(|| errors.first())
                            .cloned()
                            .unwrap_or_else(|| "Balance fetch failed".to_string());
                        self.balance_statuses.insert(key, FetchStatus::Failed(matched_error));
                    }
                }
            }
        }
    }
}

pub fn merge_staking_balance(balance: &mut AssetBalance, staking: AssetBalance) {
    balance.is_active = staking.is_active;
    merge_staking_fields(&mut balance.balance, staking.balance);
}

pub fn merge_staking_fields(balance: &mut Balance, staking: Balance) {
    balance.frozen = staking.frozen;
    balance.locked = staking.locked;
    balance.staked = staking.staked;
    balance.pending = staking.pending;
    balance.rewards = staking.rewards;
    if staking.metadata.is_some() {
        balance.metadata = staking.metadata;
    }
}

pub fn total_asset_quantity(balance: &AssetBalance) -> BigUint {
    &balance.balance.available + &balance.balance.staked + &balance.balance.frozen + &balance.balance.locked
}

pub fn asset_usd_value(asset: &Asset, balance: Option<&AssetBalance>, price: Option<&Price>) -> Option<f64> {
    let price = price?;
    if !price.price.is_finite() || price.price <= 0.0 {
        return None;
    }
    let qty = match balance {
        Some(balance) => BigNumberFormatter::f64_value(total_asset_quantity(balance), asset.decimals),
        None => 0.0,
    };
    Some(qty * price.price)
}

pub fn market_pnl_24h(usd: f64, price: &Price) -> Option<f64> {
    let change = price.price_change_percentage_24h;
    (usd.is_finite() && change.is_finite() && change > -100.0).then(|| asset_pnl_usd(usd, change))
}

pub fn asset_pnl_usd(usd_value: f64, pct_change: f64) -> f64 {
    let divisor = 100.0 + pct_change;
    if !usd_value.is_finite() || !pct_change.is_finite() || divisor <= 0.0 {
        return 0.0;
    }
    usd_value * (pct_change / divisor)
}

pub fn market_totals(values: impl Iterator<Item = (f64, Option<f64>)>) -> Option<(f64, Option<f64>)> {
    values
        .map(|(usd, pnl)| (usd, if usd == 0.0 && pnl.is_none() { Some(0.0) } else { pnl }))
        .reduce(|(sum, total), (usd, pnl)| (sum + usd, total.zip(pnl).map(|(a, b)| a + b)))
}

pub fn compare_usd_desc(a: Option<f64>, b: Option<f64>) -> Ordering {
    match (a, b) {
        (Some(av), Some(bv)) => bv.total_cmp(&av),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use primitives::{DateTime, PriceProvider};

    use super::*;

    #[test]
    fn test_refresh_tracks_local_prices_and_clears_pending_requests_on_wallet_change() {
        let wallet = Wallet::mock();
        let mut portfolio = GemWalletPortfolio::new(vec![wallet.clone()], Some(wallet.clone()), false);
        let asset = Asset::from_chain(Chain::Ethereum);
        let local = Asset::from_chain(Chain::Monero);
        portfolio.replace_assets(vec![asset.clone()], Some(local.clone()));

        assert_eq!(portfolio.begin_refresh(Some(local.clone())).unwrap().id, wallet.id);
        assert_eq!(portfolio.holding_balance_status(&asset, &wallet.accounts[0].address), FetchStatus::Pending);
        assert_eq!(portfolio.asset_price_status(&local.id), FetchStatus::Pending);
        assert!(!portfolio.select_wallet(Some(wallet.clone())));
        assert_eq!(portfolio.asset_price_status(&local.id), FetchStatus::Pending);
        assert!(portfolio.select_wallet(None));
        assert_eq!(portfolio.holding_balance_status(&asset, &wallet.accounts[0].address), FetchStatus::Idle);
        assert_eq!(portfolio.asset_price_status(&local.id), FetchStatus::Idle);
        assert!(portfolio.begin_refresh(None).is_none());
    }

    #[test]
    fn test_price_only_refresh_preserves_the_balance_request() {
        let wallet = Wallet::mock();
        let mut portfolio = GemWalletPortfolio::new(vec![wallet.clone()], Some(wallet), false);
        portfolio.begin_discovery(None);
        let balance = portfolio.balance_refresh_id;
        let price = portfolio.price_refresh_id;

        let new_price = portfolio.begin_price_refresh(None);
        assert!(portfolio.accepts_balance_update(balance));
        assert!(!portfolio.accepts_price_update(price));
        assert!(portfolio.accepts_price_update(new_price));

        assert!(portfolio.begin_refresh(None).is_some());
        assert!(!portfolio.accepts_balance_update(balance));
        assert!(!portfolio.accepts_price_update(new_price));
        assert!(portfolio.accepts_balance_update(0));
        assert!(portfolio.accepts_price_update(0));
    }

    #[test]
    fn test_merge_staking_balance_preserves_available_amount() {
        let asset_id = Chain::Ethereum.as_asset_id();
        let mut balance = AssetBalance::new(asset_id.clone(), 42u32.into());
        let staking = AssetBalance::new_balance(asset_id, Balance::stake_balance(7u32.into(), 2u32.into(), Some(1u32.into())));

        merge_staking_balance(&mut balance, staking);

        assert_eq!(balance.balance.available, 42u32.into());
        assert_eq!(balance.balance.staked, 7u32.into());
        assert_eq!(balance.balance.pending, 2u32.into());
        assert_eq!(balance.balance.rewards, 1u32.into());
    }
    #[test]
    fn test_market_totals_require_history_for_nonzero_holdings() {
        assert_eq!(market_totals([(50.0, Some(5.0)), (0.0, None)].into_iter()), Some((50.0, Some(5.0))));
        assert_eq!(market_totals([(50.0, Some(5.0)), (1.0, None)].into_iter()), Some((51.0, None)));
    }
    #[test]
    fn test_portfolio_usd_and_pnl_math() {
        let eth = Asset::from_chain(Chain::Ethereum);
        let bal = AssetBalance::new_balance(
            eth.id.clone(),
            Balance {
                staked: 500_000_000_000_000_000u128.into(),
                ..Balance::coin_balance(2_000_000_000_000_000_000u128.into())
            },
        );
        let price = Price::new(1100.0, 10.0, DateTime::now(), PriceProvider::Coingecko);

        let usd = asset_usd_value(&eth, Some(&bal), Some(&price)).unwrap();
        assert!((usd - 2750.0).abs() < 1e-6);

        let pnl = asset_pnl_usd(usd, price.price_change_percentage_24h);
        assert!((pnl - 250.0).abs() < 1e-6);

        let trx = Asset::from_chain(Chain::Tron);
        let trx_balance = AssetBalance::new_balance(
            trx.id.clone(),
            Balance {
                staked: 1_000_000u32.into(),
                frozen: 1_000_000u32.into(),
                locked: 2_000_000u32.into(),
                ..Balance::coin_balance(4_000_000u32.into())
            },
        );
        let trx_price = Price::new(0.25, 0.0, DateTime::now(), PriceProvider::Coingecko);
        let trx_usd = asset_usd_value(&trx, Some(&trx_balance), Some(&trx_price)).unwrap();
        assert!((trx_usd - 2.0).abs() < 1e-6);
    }
}

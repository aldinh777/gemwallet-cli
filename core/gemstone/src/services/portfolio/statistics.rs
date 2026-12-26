use std::collections::{HashMap, HashSet};

use primitives::{Account, Asset, AssetBalance, AssetId, Balance, Chain, ChainAsset, ChainType, DateTime, Price, Wallet, WalletId};

use super::holdings::{add_balance, sum_balances};
use super::wallet::merge_staking_balance;

pub type AccountKey = (Chain, String);

pub trait StatisticsStore {
    fn wallet_assets(&self, id: &WalletId) -> Vec<Asset>;
    fn wallet_balances(&self, id: &WalletId) -> HashMap<String, AssetBalance>;
    fn wallet_account_balances(&self, id: &WalletId) -> HashMap<String, HashMap<String, AssetBalance>>;
}

#[derive(Default)]
pub struct AccountStatistics {
    pub balances: HashMap<AssetId, AssetBalance>,
    pub tokens: HashSet<AssetId>,
}

#[derive(Default, PartialEq, Eq)]
struct WalletSelection {
    addresses: HashSet<AccountKey>,
    assets: HashSet<AssetId>,
}

impl WalletSelection {
    fn new(wallet: &Wallet, assets: &[Asset]) -> Self {
        let enabled: HashSet<_> = assets.iter().filter(|asset| asset.id.is_native() || asset.chain() == Chain::Tempo).map(Asset::chain).collect();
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

#[derive(Default)]
pub struct GroupStatistics {
    pub assets: HashMap<AssetId, Asset>,
    pub accounts: HashMap<AccountKey, AccountStatistics>,
    prices: HashMap<AssetId, Price>,
    tracked_accounts: usize,
    selections: HashMap<WalletId, WalletSelection>,
}

impl GroupStatistics {
    pub fn display_price(&self, id: &AssetId, wallet_price: Option<&Price>) -> Option<Price> {
        let quote = self.prices.get(&normalized_id(id));
        quote.into_iter().chain(wallet_price).filter(|p| p.price.is_finite() && p.price > 0.0).max_by_key(|p| p.updated_at).copied()
    }

    pub fn asset_ids(&self) -> impl Iterator<Item = &AssetId> {
        self.assets.keys()
    }

    pub fn account_tracking(&self) -> (usize, usize) {
        (self.tracked_accounts, self.accounts.len())
    }

    pub fn update_price(&mut self, id: AssetId, price: Price) {
        let id = normalized_id(&id);
        if price.price.is_finite() && price.price > 0.0 && self.prices.get(&id).is_none_or(|current| price.updated_at >= current.updated_at) {
            self.prices.insert(id, price);
        }
    }

    pub fn prepare_accounts(&mut self, wallets: &[Wallet], store: &impl StatisticsStore) -> HashMap<AccountKey, Account> {
        self.tracked_accounts = 0;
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

    pub fn selection_changed(&self, wallets: &[Wallet], store: &impl StatisticsStore) -> bool {
        self.selections.len() != wallets.len() || wallets.iter().any(|wallet| self.selections.get(&wallet.id) != Some(&WalletSelection::new(wallet, &store.wallet_assets(&wallet.id))))
    }

    pub fn update_account(&mut self, key: &AccountKey, coin: Result<AssetBalance, String>, staking: Result<Option<AssetBalance>, String>, tokens: Result<Vec<AssetBalance>, String>) -> Option<usize> {
        let snapshot = self.accounts.get_mut(key)?;
        self.tracked_accounts += usize::from(coin.is_ok());
        let chain = key.0;
        let mut warnings = 0;
        let native_id = chain.as_asset_id();
        match (coin, staking) {
            (Ok(mut coin), Ok(staking)) => {
                if let Some(staking) = staking {
                    merge_staking_balance(&mut coin, staking);
                }
                snapshot.balances.insert(native_id, coin);
            }
            (Ok(mut coin), Err(_)) => {
                warnings += 1;
                if let Some(cached) = snapshot.balances.get(&native_id) {
                    merge_staking_balance(&mut coin, cached.clone());
                }
                snapshot.balances.insert(native_id, coin);
            }
            (Err(_), Ok(staking)) => {
                warnings += 1;
                if let Some(staking) = staking {
                    if let Some(cached) = snapshot.balances.get_mut(&native_id) {
                        merge_staking_balance(cached, staking);
                    } else {
                        snapshot.balances.insert(native_id, staking);
                    }
                }
            }
            (Err(_), Err(_)) => warnings += 2,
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
            Err(_) => warnings += 1,
        }

        Some(warnings)
    }

    pub fn wallet_balances<'a>(&'a self, id: &AssetId, wallet: &WalletId, asset: &'a Asset) -> Option<impl Iterator<Item = (Balance, u32)> + 'a> {
        let selection = self.selections.get(wallet)?;
        if !selection.assets.contains(&normalized_id(id)) && (id.is_token() || !selection.assets.iter().any(|active| statistics_asset_id(active) == statistics_asset_id(id))) {
            return None;
        }
        let accounts = selection.addresses.iter().filter_map(|key| self.accounts.get_key_value(key));

        Some(Self::account_balances(asset, accounts))
    }

    pub fn representative_asset(&self, id: &AssetId) -> Option<&Asset> {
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

    pub fn account_balances<'a>(asset: &'a Asset, accounts: impl IntoIterator<Item = (&'a AccountKey, &'a AccountStatistics)> + 'a) -> impl Iterator<Item = (Balance, u32)> + 'a {
        let id = normalized_id(&asset.id);
        accounts.into_iter().filter_map(move |((chain, _), account)| {
            if !asset_includes_chain(asset, *chain) {
                return None;
            }
            let holding_id = if id.is_native() { chain.as_asset_id() } else { id.clone() };
            let value = account.balances.get(&holding_id)?;
            let decimals = if id.is_native() { ChainAsset::from_chain(*chain).asset.decimals } else { asset.decimals };
            Some((value.balance.clone(), decimals))
        })
    }

    pub fn combined_balance(asset: &Asset, balances: impl Iterator<Item = (Balance, u32)>) -> Option<AssetBalance> {
        sum_balances(asset.decimals, balances).map(|value| AssetBalance::new_balance(asset.id.clone(), value))
    }
}

pub fn statistics_asset_id(id: &AssetId) -> AssetId {
    if id.is_native() { native_quote_chain(id.chain).as_asset_id() } else { normalized_id(id) }
}

pub fn native_quote_chain(chain: Chain) -> Chain {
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
    let address = if account.chain.chain_type() == ChainType::Ethereum || account.chain.chain_type() == ChainType::HyperCore {
        account.address.to_ascii_lowercase()
    } else {
        account.address.clone()
    };
    (account.chain, address)
}

fn normalized_id(id: &AssetId) -> AssetId {
    if id.chain.chain_type() == ChainType::Ethereum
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

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum PnlRange {
    #[default]
    Day,
    Week,
    Month,
    Quarter,
    Year,
    Ytd,
}

impl PnlRange {
    pub const ALL: [Self; 6] = [Self::Day, Self::Week, Self::Month, Self::Quarter, Self::Year, Self::Ytd];

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "24h",
            Self::Week => "7d",
            Self::Month => "30d",
            Self::Quarter => "90d",
            Self::Year => "1y",
            Self::Ytd => "YTD",
        }
    }

    pub fn cycle(self, forward: bool) -> Self {
        let count = Self::ALL.len();
        let index = Self::ALL.iter().position(|range| *range == self).unwrap_or_default();
        Self::ALL[(index + if forward { 1 } else { count - 1 }) % count]
    }

    pub fn cutoff(self, now: DateTime) -> Option<i64> {
        let days = match self {
            Self::Day => return None,
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
            Self::Year => 365,
            Self::Ytd => return Some(DateTime::from_date(now.date().0, 1, 1)?.timestamp()),
        };
        Some(now.timestamp().div_euclid(3600) * 3600 - days * 86400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tempo_selection_without_native_asset() {
        let wallet = Wallet::mock_with_id(WalletId::Multicoin("tempo".into()), &[Chain::Tempo]);
        let asset = &*primitives::known_assets::TEMPO_USDT0;
        let selection = WalletSelection::new(&wallet, std::slice::from_ref(asset));
        assert_eq!(selection.addresses.len(), 1);
        assert_eq!(selection.assets, HashSet::from([normalized_id(&asset.id)]));
    }

    #[test]
    fn test_partial_account_update_preserves_unavailable_balances() {
        let mut group = GroupStatistics::default();
        let chain = Chain::Solana;
        let account = (chain, "owner".into());
        let native = chain.as_asset_id();
        let token = AssetId::from_token(chain, "test");
        let mut cached = AssetBalance::new(native.clone(), 1u32.into());
        cached.balance.staked = 3u32.into();
        let cached_token = AssetBalance::new(token.clone(), 4u32.into());
        group.accounts.insert(
            account.clone(),
            AccountStatistics {
                balances: [(native.clone(), cached), (token.clone(), cached_token.clone())].into(),
                tokens: [token.clone()].into(),
            },
        );

        let coin = AssetBalance::new(native.clone(), 2u32.into());
        assert_eq!(group.update_account(&account, Ok(coin), Err("staking unavailable".into()), Err("tokens unavailable".into())), Some(2));
        let balances = &group.accounts[&account].balances;
        assert_eq!(balances[&native].balance.available, 2u32.into());
        assert_eq!(balances[&native].balance.staked, 3u32.into());
        assert_eq!(balances[&token], cached_token);
        assert_eq!(group.account_tracking(), (1, 1));
    }

    #[test]
    fn test_range_cutoffs_and_cycle() {
        let now = DateTime::parse_rfc3339("2024-03-01T11:42:00Z").unwrap();
        let hour = DateTime::parse_rfc3339("2024-03-01T11:00:00Z").unwrap();
        assert_eq!(PnlRange::Day.cutoff(now), None);
        for (range, days) in [(PnlRange::Week, 7), (PnlRange::Month, 30), (PnlRange::Quarter, 90), (PnlRange::Year, 365)] {
            assert_eq!(range.cutoff(now), Some(hour.timestamp() - days * 86400));
        }
        assert_eq!(PnlRange::Ytd.cutoff(now), Some(DateTime::from_date(2024, 1, 1).unwrap().timestamp()));
        assert_eq!(PnlRange::Day.cycle(false), PnlRange::Ytd);
        assert_eq!(PnlRange::Ytd.cycle(true), PnlRange::Day);
    }
}

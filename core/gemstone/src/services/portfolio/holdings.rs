use super::wallet::{FetchStatus, GemWalletPortfolio, asset_usd_value, compare_usd_desc, market_pnl_24h, market_totals};
use num_bigint::BigUint;
use primitives::{Asset, AssetBalance, Balance, Chain, Price};

pub struct ScannedHolding {
    pub address: String,
    pub balance: Option<AssetBalance>,
    pub next_height: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ChainHolding {
    pub balance: Option<AssetBalance>,
    pub scan_next_height: Option<usize>,
    pub asset: Asset,
    pub address: String,
    pub usd_value: Option<f64>,
}

pub fn supports_outputs(asset: &Asset) -> bool {
    asset.id.is_native() && (asset.chain().is_utxo() || asset.chain() == Chain::Monero)
}

impl ChainHolding {
    pub fn balance_status(&self, portfolio: &GemWalletPortfolio, scan_error: Option<&str>) -> FetchStatus {
        if !self.asset.chain().requires_local_scan() {
            return portfolio.holding_balance_status(&self.asset, &self.address);
        }
        match scan_error {
            Some(error) => FetchStatus::Failed(error.to_owned()),
            None if self.balance.is_some() => FetchStatus::Success,
            None => FetchStatus::Pending,
        }
    }

    pub fn supports_outputs(&self) -> bool {
        supports_outputs(&self.asset)
    }
}

#[derive(Debug, Clone)]
pub struct PortfolioGroup {
    pub pin_key: String,
    pub pinned: bool,
    pub symbol: String,
    pub display_name: String,
    pub holdings: Vec<ChainHolding>,
    pub total_usd: Option<f64>,
    pub pnl_24h_usd: Option<f64>,
    pub representative_price: Option<Price>,
}

impl PortfolioGroup {
    pub fn combined_balance(&self) -> Option<(Balance, u32)> {
        let decimals = self.holdings.iter().map(|holding| holding.asset.decimals).max()?;
        let balances = self.holdings.iter().filter_map(|holding| Some((holding.balance.as_ref()?.balance.clone(), holding.asset.decimals)));
        sum_balances(decimals, balances).map(|balance| (balance, decimals))
    }

    pub fn is_native(&self) -> bool {
        self.holdings.iter().any(|holding| holding.asset.id.is_native())
    }
}

impl GemWalletPortfolio {
    pub fn groups(&self, scan: Option<ScannedHolding>) -> Vec<PortfolioGroup> {
        let mut grouped: Vec<(String, bool, Vec<Asset>)> = Vec::new();
        let local = scan.as_ref().map(|_| Asset::from_chain(Chain::Monero));
        for asset in self.assets.iter().chain(local.iter()) {
            let key = asset.symbol.to_uppercase();
            let is_native = asset.id.is_native();
            if let Some((_, _, list)) = grouped.iter_mut().find(|(group_key, group_is_native, _)| group_key == &key && *group_is_native == is_native) {
                list.push(asset.clone());
            } else {
                grouped.push((key, is_native, vec![asset.clone()]));
            }
        }

        let mut groups: Vec<PortfolioGroup> = grouped
            .into_iter()
            .map(|(symbol, native, assets)| {
                let kind = if native { "native" } else { "token" };
                let pin_key = if assets[0].chain().requires_local_scan() { assets[0].id.to_string() } else { format!("{kind}:{symbol}") };
                let mut holdings = Vec::new();
                for asset in &assets {
                    let key = asset.id.to_string();
                    let price = self.prices.get(&key);
                    if asset.chain().requires_local_scan() {
                        if let Some(scan) = &scan {
                            let balance = scan.balance.clone();
                            let usd_value = balance.as_ref().and_then(|value| asset_usd_value(asset, Some(value), price));
                            holdings.push(ChainHolding {
                                asset: asset.clone(),
                                address: scan.address.clone(),
                                balance,
                                scan_next_height: scan.next_height,
                                usd_value,
                            });
                        }
                        continue;
                    }
                    for account in self.active_wallet.iter().flat_map(|wallet| &wallet.accounts).filter(|account| account.chain == asset.chain()) {
                        let balance = self.holding_balance(asset, &account.address);
                        holdings.push(ChainHolding {
                            asset: asset.clone(),
                            address: account.address.clone(),
                            balance: balance.cloned(),
                            scan_next_height: None,
                            usd_value: asset_usd_value(asset, balance, price),
                        });
                    }
                }
                holdings.sort_by(|a, b| compare_usd_desc(a.usd_value, b.usd_value));

                let primary = assets
                    .iter()
                    .find(|a| a.chain() == Chain::Ethereum && a.id.is_native())
                    .or_else(|| assets.iter().find(|a| a.id.is_native()))
                    .unwrap_or(&assets[0])
                    .clone();
                let display_name = if assets.len() == 1 {
                    assets[0].name.clone()
                } else if primary.symbol.eq_ignore_ascii_case("ETH") {
                    "Ethereum".to_string()
                } else {
                    primary.name.clone()
                };

                let valid_price = |asset: &Asset| self.prices.get(&asset.id.to_string()).filter(|p| p.price.is_finite() && p.price > 0.0).copied();
                let representative_price = valid_price(&primary).or_else(|| holdings.iter().find_map(|holding| valid_price(&holding.asset)));
                let totals = market_totals(holdings.iter().filter_map(|holding| {
                    let usd = holding.usd_value?;
                    let pnl = valid_price(&holding.asset).and_then(|price| market_pnl_24h(usd, &price));
                    Some((usd, pnl))
                }));

                PortfolioGroup {
                    pinned: self.pins.contains(&pin_key),
                    pin_key,
                    symbol: primary.symbol,
                    display_name,
                    holdings,
                    total_usd: totals.map(|(usd, _)| usd),
                    pnl_24h_usd: totals.and_then(|(_, pnl)| pnl),
                    representative_price,
                }
            })
            .filter(|group| !group.holdings.is_empty())
            .collect();

        groups.sort_by(|a, b| b.is_native().cmp(&a.is_native()).then_with(|| b.pinned.cmp(&a.pinned)).then_with(|| compare_usd_desc(a.total_usd, b.total_usd)));
        groups
    }
}

pub(super) fn sum_balances(target_decimals: u32, balances: impl Iterator<Item = (Balance, u32)>) -> Option<Balance> {
    let mut total = None;
    for (mut value, decimals) in balances {
        if decimals != target_decimals {
            let scale = BigUint::from(10u32).pow(target_decimals.checked_sub(decimals)?);
            value.available *= &scale;
            value.staked *= &scale;
            value.frozen *= &scale;
            value.locked *= scale;
        }
        if let Some(sum) = &mut total {
            add_balance(sum, &value);
        } else {
            total = Some(value);
        }
    }
    total
}

pub(super) fn add_balance(total: &mut Balance, balance: &Balance) {
    total.available += &balance.available;
    total.staked += &balance.staked;
    total.frozen += &balance.frozen;
    total.locked += &balance.locked;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_balances_scale_every_displayed_component_before_adding() {
        let units = Balance {
            staked: 2u32.into(),
            frozen: 3u32.into(),
            locked: 4u32.into(),
            ..Balance::coin_balance(1u32.into())
        };
        let expected = Balance {
            staked: 202u32.into(),
            frozen: 303u32.into(),
            locked: 404u32.into(),
            ..Balance::coin_balance(101u32.into())
        };
        assert_eq!(sum_balances(8, [(units.clone(), 6), (units.clone(), 8)].into_iter()), Some(expected));
        assert_eq!(sum_balances(6, [(units, 8)].into_iter()), None);
        assert_eq!(sum_balances(8, [].into_iter()), None);
    }
}

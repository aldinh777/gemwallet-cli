use std::fmt::{self, Display};

use gem_derivation::{BitcoinAddressType, TonWalletVersion, supports_legacy_substrate_derivation, ton_wallet_version};
use gem_near::address::is_implicit_address;
use gemstone::execution::{accepts_value, uses_hex};
use gemstone::services::portfolio::wallet::FetchStatus;
use number_formatter::currency::add_thousands_separator;
use number_formatter::{BigNumberFormatter, Decimal, Rounding, ValueFormatter, ValueStyle};
use primitives::{Asset, AssetBalance, AssetId, Chain, ChainAsset, TransactionInputType, known_assets::WALLET_DEFAULT_ASSETS};

use crate::app::{App, ChainHolding, WalletSecret, network_label};
use crate::contract::execution_labels;
use crate::display_currency::{DisplayCurrency, DisplayRate};
use crate::message::MessageFormat;
use crate::wallet_service::is_bitcoin_address_chain;

pub const MASK: &str = "****";

impl crate::storage::HistoryEntry {
    pub fn activity(&self) -> &'static str {
        use primitives::TransactionDirection;
        if self.id.chain == Chain::HyperCore && self.id.hash.contains(':') {
            return "Trade";
        }
        match self.direction {
            TransactionDirection::Incoming => "Incoming",
            TransactionDirection::Outgoing => "Outgoing",
            TransactionDirection::SelfTransfer => "Self transfer",
        }
    }

    pub fn amount(&self, asset: &Asset) -> String {
        BigNumberFormatter::plain_value(&self.value, asset.decimals)
            .map(|value| format!("{value} {}", asset.symbol))
            .unwrap_or_else(|_| format!("{} base units", self.value))
    }

    pub fn transaction_fee(&self, app: &App) -> String {
        let Some((fee, id)) = self.fee.as_ref().zip(self.fee_asset_id.as_ref()) else {
            return "Unavailable".into();
        };
        let native = Asset::from_chain(id.chain);
        let asset = std::iter::once(&native)
            .chain(&app.portfolio.assets)
            .chain(WALLET_DEFAULT_ASSETS.iter().map(|entry| entry.asset))
            .find(|asset| crate::network::same_history_asset(&asset.id, id));
        if let Some(asset) = asset
            && let Ok(amount) = BigNumberFormatter::plain_value(fee, asset.decimals)
        {
            return format!("{amount} {}", asset.symbol);
        }
        format!("{fee} atomic units ({id})")
    }

    pub fn sender(&self) -> &str {
        if self.id.chain == Chain::Dash && self.from.is_empty() { "Block reward" } else { &self.from }
    }
}

pub fn monero_fee(transfer: &gem_monero::WalletTransfer) -> String {
    transfer.fee.and_then(|fee| BigNumberFormatter::plain_value(fee, 12).ok()).map_or_else(|| "Unavailable".into(), |value| format!("{value} XMR"))
}

pub fn monero_net_change(transfer: &gem_monero::WalletTransfer) -> String {
    let sign = match transfer.received.cmp(&transfer.spent) {
        std::cmp::Ordering::Less => "-",
        std::cmp::Ordering::Greater => "+",
        std::cmp::Ordering::Equal => "",
    };
    match BigNumberFormatter::plain_value(transfer.received.abs_diff(transfer.spent), 12) {
        Ok(value) => format!("{sign}{value} XMR"),
        Err(_) => "— XMR".into(),
    }
}

pub fn history_hash_notice(chain: Chain) -> Option<&'static str> {
    (chain == Chain::Sui).then_some("If RPC fails, graphql.mainnet.sui.io receives the hash")
}

pub fn history_notices(app: &App, history: &crate::app::TransactionHistory) -> Vec<String> {
    use crate::app::HistoryMode;
    let chain = history.asset.chain();
    let mut lines = Vec::new();
    if history.asset.token_id().is_some() && app.network.token_history_uses_publicnode(chain) {
        lines.push("Fetch sends the address and contract to PublicNode. Add sends the hash.".to_string());
    }
    if chain == Chain::HyperCore {
        lines.push("Fetch and Add check recent trades and transfers by address.".to_string());
    }
    if let Some(name) = app.network.history_indexer(chain) {
        let notice: String = if chain == Chain::Axelar {
            "Fetch sends the address to Axelarscan. Add sends the hash. RPC checks IBC receipts.".into()
        } else if matches!(chain, Chain::Kusama | Chain::Polkadot) {
            "Fetch and Add send the address to Statescan. Add may also send the hash.".into()
        } else if chain == Chain::Bittensor {
            format!("Fetch and Add send the address to {name}. Add also sends the hash.")
        } else {
            format!("Fetch sends the address to {name}. Add sends the hash.")
        };
        lines.push(notice);
    }
    if let Some(url) = app.network.history_archive_rpc(chain) {
        let notice = if chain == Chain::Celo && !history.asset.id.is_token() {
            format!("Fetch uses {url}. Fetch and Add send hashes to Ankr.")
        } else {
            format!("Fetch and Add use {url} for historical data.")
        };
        lines.push(notice);
    }
    if app.network.history_uses_zelcore(chain) {
        lines.push("Fetch sends the address to Zelcore. Add sends the hash.".to_string());
    }
    if matches!(history.mode, HistoryMode::Browse) {
        if chain == Chain::Tron {
            let notice = if history.asset.id.is_token() {
                "Fetch sends the address and token contract to TronGrid."
            } else {
                "Fetch sends the address to TronGrid for confirmed TRX transfers."
            };
            lines.push(notice.into());
            lines.push("The selected RPC receives transaction hashes for fee lookups.".into());
        } else if chain == Chain::Cosmos && app.network.history_archive_rpc(chain).is_some() {
            lines.push("Fetch checks PublicNode first, then one archive block if needed.".to_string());
        } else if chain == Chain::Aptos && app.network.history_archive_rpc(chain).is_some() {
            lines.push("Fetch sends the address to the Aptos Labs indexer.".to_string());
        } else if matches!(chain, Chain::SeiEvm | Chain::Stable | Chain::OpBNB) && !history.asset.id.is_token() {
            let name = match chain {
                Chain::Stable => "StableScan",
                Chain::OpBNB => "opBNBScan",
                _ => "SeiScan",
            };
            lines.push(format!("Fetch shares this address with {name}."));
        } else if crate::network::uses_routescan(chain) {
            let notice = if history.asset.id.is_token() {
                "Fetch shares this address and token contract with Routescan"
            } else {
                "Fetch shares this address with Routescan"
            };
            lines.push(notice.into());
        } else if chain == Chain::SmartChain {
            if history.asset.id.is_token() {
                lines.push("Fetch shares this address, token contract and your IP with Binplorer".to_string());
            } else {
                lines.push("Fetch shares this address and your IP with Binplorer".to_string());
                lines.push("RPC fallback checks only the last 4096 blocks.".to_string());
            }
        } else if history.asset.id.is_token() && chain.chain_type() == primitives::ChainType::Ethereum {
            let notice = if chain == Chain::Tempo {
                "Checks 1,000 blocks, then up to 3 token balance changes if no transfers appear."
            } else if chain == Chain::Plasma {
                "Checks 3 balance changes, then 10,000 blocks of transfers if balances stay flat."
            } else if crate::network::uses_native_history(chain) || app.network.token_history_uses_publicnode(chain) {
                "Checks up to 3 recent token balance changes."
            } else {
                "Checks token transfers in the last 1,000 blocks on the selected RPC."
            };
            lines.push(notice.into());
        } else if chain == Chain::XLayer {
            lines.push("Checks up to 3 recent OKB balance changes.".to_string());
        } else if crate::network::uses_native_history(chain) {
            lines.push("Checks 3 recent account changes. Token transfers may be missing.".to_string());
        } else if chain == Chain::Hyperliquid {
            lines.push("Fetch shares this address and your IP with HypurrScan".to_string());
        } else if chain == Chain::Sui {
            lines.push("Fetch shares this address with graphql.mainnet.sui.io".to_string());
        }
    }
    lines
}

pub fn balance_text(hidden: bool, format: impl FnOnce() -> String) -> String {
    if hidden { MASK.into() } else { format() }
}

pub fn bitcoin_address_type_for_account(wallet: Option<&primitives::Wallet>, chain: Chain, address: &str) -> Option<BitcoinAddressType> {
    wallet
        .and_then(|w| w.accounts.iter().find(|acc| acc.chain == chain && acc.address == address))
        .and_then(|acc| BitcoinAddressType::from_derivation_path(&acc.derivation_path))
        .or_else(|| BitcoinAddressType::from_address(address))
}

fn substrate_path(chain: Chain, path: &str) -> Option<&str> {
    if chain.chain_type() != primitives::ChainType::Polkadot {
        return None;
    }
    match path {
        "substrate" | "" => Some(""),
        path if path.starts_with('/') => Some(path.split("///").next().unwrap_or_default()),
        _ => None,
    }
}

pub fn address_type_label(app: &App, chain: Chain, address: &str) -> Option<&'static str> {
    wallet_address_type_label(app, app.portfolio.active_wallet.as_ref(), chain, address)
}

pub fn wallet_address_type_label(app: &App, wallet: Option<&primitives::Wallet>, chain: Chain, address: &str) -> Option<&'static str> {
    if is_bitcoin_address_chain(chain) {
        return bitcoin_address_type_for_account(wallet, chain, address).map(BitcoinAddressType::label);
    }
    if chain == Chain::Ton {
        let wallet = wallet?;
        let account = wallet.accounts.iter().find(|account| account.chain == chain && account.address == address)?;
        return ton_wallet_version(account, app.store.ton_wallet_id(&wallet.id, address))
            .map(|version| match version {
                TonWalletVersion::V4R2 => "V4R2",
                TonWalletVersion::W5 => "W5",
            })
            .or_else(|| (wallet.wallet_type == primitives::WalletType::Single).then_some("Custom"));
    }
    if supports_legacy_substrate_derivation(chain) {
        return wallet
            .and_then(|w| w.accounts.iter().find(|acc| acc.chain == chain && acc.address == address))
            .map(|acc| if substrate_path(chain, &acc.derivation_path).is_some() { "Substrate" } else { "Legacy" });
    }
    if chain == Chain::Near {
        return Some(if is_implicit_address(address) { "Legacy" } else { "Named" });
    }
    if chain == Chain::Starknet {
        return app.starknet_account_types.get(address).map(|kind| kind.map_or("Custom", gem_derivation::StarknetAccountType::label));
    }
    None
}

pub fn shorten_mid(text: &str, head: usize, tail: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= head + tail + 3 {
        return text.to_string();
    }
    let prefix: String = chars[..head].iter().collect();
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    format!("{prefix}...{suffix}")
}

impl DisplayRate {
    pub fn convert(&self, usd: f64) -> Option<f64> {
        self.units_per_usd.map(|rate| usd * rate).filter(|n| n.is_finite() && *n >= 0.0)
    }

    pub fn balance(&self, usd: f64) -> String {
        self.convert(usd).map_or_else(|| "-".into(), |amount| self.format_converted(amount))
    }

    pub fn transaction_estimate(&self, app: &App, amount: impl Display, decimals: u32, asset_id: &AssetId) -> String {
        let estimate = (|| {
            let price = app.statistics.group.display_price(asset_id, app.portfolio.prices.get(&asset_id.to_string()))?;
            let units = BigNumberFormatter::value_as_f64(amount, decimals).ok()?;
            let amount = self.convert(units * price.price)?;
            let formatted = if self.currency == DisplayCurrency::Usd { format_usd_amount(amount, 6) } else { self.format_converted(amount) };
            Some(format!(" ({formatted})"))
        })();
        estimate.unwrap_or_default()
    }

    pub fn signed_pnl(&self, amount: f64) -> String {
        let absolute = self.format_converted(amount.abs());
        if amount > 0.0 {
            format!("+{absolute}")
        } else if amount < 0.0 {
            format!("-{absolute}")
        } else {
            absolute
        }
    }

    pub fn format_converted(&self, amount: f64) -> String {
        match self.currency {
            DisplayCurrency::Usd => format_usd_balance(amount),
            DisplayCurrency::Idr if amount > 0.0 && amount < 0.001 => "<Rp0.001".into(),
            DisplayCurrency::Idr if amount > 0.0 && amount < 1.0 => match amount.to_string().parse::<Decimal>() {
                Ok(decimal) => format!("Rp{}", decimal.with_scale_round(3, Rounding::Down).normalized().to_plain_string()),
                Err(_) => "-".into(),
            },
            DisplayCurrency::Idr => format!("Rp{}", add_thousands_separator(&format!("{:.0}", amount.round()), ',', '.')),
            DisplayCurrency::Sat if amount > 0.0 && amount < 1.0 => "<1 sat".into(),
            DisplayCurrency::Sat => format!("{} sat", add_thousands_separator(&format!("{amount:.0}"), ',', '.')),
            DisplayCurrency::Eur | DisplayCurrency::Jpy => {
                let prefix = if self.currency == DisplayCurrency::Eur { "€" } else { "¥" };
                if amount > 0.0 && amount < 0.01 {
                    return format!("<{prefix}0.01");
                }
                ValueFormatter::format_f64_currency(ValueStyle::Auto, amount, prefix)
            }
            _ => {
                let symbol = self.currency.symbol();
                if amount > 0.0 && amount < 0.00000001 {
                    return format!("<0.00000001 {symbol}");
                }
                let text = format!("{amount:.8}");
                format!("{} {symbol}", text.trim_end_matches('0').trim_end_matches('.'))
            }
        }
    }

    pub fn market_price(&self, price: Option<f64>, change: Option<f64>) -> Option<(String, Option<f64>)> {
        let converted = price.filter(|price| price.is_finite() && *price > 0.0).and_then(|price| self.convert(price))?;
        let price_text = if self.currency == DisplayCurrency::Usd {
            ValueFormatter::format_f64_currency(ValueStyle::Auto, converted, "$")
        } else {
            self.format_converted(converted)
        };

        Some((price_text, change.and_then(|value| self.relative_change(value))))
    }
}

pub fn format_usd_balance(usd_value: f64) -> String {
    format_usd_amount(usd_value, 2)
}

fn format_usd_amount(usd_value: f64, max_decimals: i64) -> String {
    if !usd_value.is_finite() || usd_value < 0.0 {
        return "-".to_string();
    }
    if usd_value == 0.0 {
        return "$0.00".to_string();
    }
    let minimum = Decimal::new(1, max_decimals);
    if usd_value < 10_f64.powi(-(max_decimals as i32)) {
        return format!("<${}", minimum.to_plain_string());
    }
    let Ok(decimal) = format!("{usd_value:.12}").parse::<Decimal>() else {
        return "-".to_string();
    };
    let rounded = decimal.with_scale_round(max_decimals, Rounding::Down).normalized();
    let plain = rounded.with_scale(rounded.scale().max(2)).to_plain_string();
    format!("${}", add_thousands_separator(&plain, ',', '.'))
}

pub enum Detail {
    Text(String),
    Heading(&'static str),
    Warning(String),
    Method(String),
    Amount(String, String, String),
    Output(String, String, String),
    Recipient(String),
    Account(&'static str, String, AccountStatus),
    Export(&'static str, String),
    ExportAddress(String),
    Message(&'static str, String),
}

pub enum AccountStatus {
    Detail,
    Active,
    Inactive,
    Unknown,
    RefreshNeeded,
    Deployed,
    NotDeployed,
}

impl Display for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Heading(text) => f.write_str(text),
            Self::Text(text) | Self::Warning(text) | Self::Method(text) | Self::Recipient(text) => f.write_str(text),
            Self::Amount(units, estimate, suffix) => write!(f, "{units}{estimate}{suffix}"),
            Self::Output(label, amount, estimate) => write!(f, "{label}{amount}{estimate}"),
            Self::Account(label, value, _) => write!(f, "{label}{value}"),
            Self::Export(label, value) => write!(f, "{label:<7} : {value}"),
            Self::ExportAddress(address) => write!(f, "Address : {address}"),
            Self::Message(label, value) => write!(f, "{label:<9} {value}"),
        }
    }
}

pub enum ScanStatus {
    Synced,
    Paused,
    Syncing(String),
}

impl Display for ScanStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Synced => f.write_str("✓ Synced"),
            Self::Paused => f.write_str("Sync paused"),
            Self::Syncing(progress) => f.write_str(progress),
        }
    }
}

pub fn scan_status(app: &App, holding: &ChainHolding) -> ScanStatus {
    if holding.balance.is_some() {
        ScanStatus::Synced
    } else if app.monero_error.is_some() {
        ScanStatus::Paused
    } else {
        let progress = match (holding.scan_next_height, app.monero_tip) {
            (Some(next), Some(tip)) => format!("Syncing · {} blocks remaining", tip.saturating_sub(next)),
            _ => "Syncing…".into(),
        };
        ScanStatus::Syncing(progress)
    }
}

pub fn receive_account_details(app: &App, holding: &ChainHolding, type_label: Option<&str>, balance: Option<&AssetBalance>, balance_status: &FetchStatus) -> Vec<Detail> {
    let asset = &holding.asset;
    let chain = asset.chain();
    let mut lines = Vec::new();
    if let Some(account) = app.portfolio.active_wallet.as_ref().and_then(|w| w.accounts.iter().find(|a| a.chain == chain && a.address == holding.address))
        && (!account.derivation_path.is_empty() || chain.chain_type() == primitives::ChainType::Polkadot)
    {
        let path = match substrate_path(chain, &account.derivation_path) {
            Some("") => "(substrate)".to_string(),
            Some(path) => format!("(substrate) {path}"),
            None => account.derivation_path.clone(),
        };
        lines.push(Detail::Account("Path    : ", path, AccountStatus::Detail));
    }
    if chain == Chain::Ton
        && let Some(wallet) = &app.portfolio.active_wallet
        && let Some(id) = app.store.ton_wallet_id(&wallet.id, &holding.address)
    {
        lines.push(Detail::Account("Wallet ID: ", id.to_string(), AccountStatus::Detail));
    }
    if chain == Chain::Ton && asset.id.is_native() {
        let (status, kind) = match (balance_status, balance) {
            (FetchStatus::Success, Some(balance)) if balance.is_active => ("Active", AccountStatus::Active),
            (FetchStatus::Success, Some(_)) => ("Inactive", AccountStatus::Inactive),
            (FetchStatus::Pending, _) => ("Checking...", AccountStatus::Unknown),
            _ => ("Unknown", AccountStatus::RefreshNeeded),
        };
        lines.push(Detail::Account("Status  : ", status.into(), kind));
    }
    if chain == Chain::Starknet {
        let kind = type_label.map(|label| format!(" ({label})")).unwrap_or_default();

        let (status, state) = match app.starknet_status.get(&holding.address) {
            Some(Ok(true)) => (format!("Active{kind}"), AccountStatus::Deployed),
            Some(Ok(false)) => (format!("Not Deployed{kind}"), AccountStatus::NotDeployed),
            Some(Err(err)) => (format!("Unknown ({err})"), AccountStatus::Unknown),
            None => ("Checking...".into(), AccountStatus::Unknown),
        };
        lines.push(Detail::Account("Status  : ", status, state));
    }
    lines
}

pub fn export_details(wallet: &primitives::Wallet, kind: &WalletSecret) -> Vec<Detail> {
    let mut lines = vec![Detail::Export("Wallet", wallet.name.clone())];
    let (chain, address) = match kind {
        WalletSecret::SeedPhrase => return lines,
        WalletSecret::PrivateKey(account) => (account.chain, account.address.as_str()),
        WalletSecret::ImportedPrivateKey(chain) => (*chain, wallet.id.address()),
        WalletSecret::MoneroKeys { address } => (Chain::Monero, address.as_str()),
    };
    lines.push(Detail::Export("Chain", network_label(chain)));
    lines.push(Detail::ExportAddress(address.to_string()));
    lines
}

pub fn signing_summary(wallet: &str, account: &primitives::Account) -> Vec<Detail> {
    let mut lines = vec![
        Detail::Message("Wallet", wallet.to_string()),
        Detail::Message("Network", ChainAsset::from_chain(account.chain).network_name),
        Detail::Message("Signer", account.address.clone()),
    ];
    if let Some(format) = MessageFormat::for_chain(account.chain) {
        lines.push(Detail::Message("Format", format.label().to_string()));
    }
    lines
}

pub fn utxo_sections(app: &App, asset: &Asset, plan: &primitives::UtxoPlan, memo: Option<&str>) -> [(&'static str, Vec<Detail>); 4] {
    let rate = app.display_rate();

    let row = |lines: &mut Vec<Detail>, label: String, value: &num_bigint::BigUint| {
        let units = BigNumberFormatter::plain_value(value, asset.decimals).unwrap_or_else(|_| value.to_string());
        let amount = format!("  {units} {}", asset.symbol);
        let estimate = rate.transaction_estimate(app, value, asset.decimals, &asset.id);
        lines.push(Detail::Output(label, amount, estimate));
    };
    let mut from = Vec::new();
    row(&mut from, format!("- {}", plan.sender), &plan.balance.into());
    let mut inputs = Vec::new();
    for (index, (outpoint, value)) in plan.inputs.iter().enumerate() {
        row(&mut inputs, format!("{}: {outpoint}", index + 1), &(*value).into());
    }
    let mut outputs = Vec::new();
    for (index, payment) in plan.outputs.iter().enumerate() {
        row(&mut outputs, format!("{}: {}", index + 1, payment.address), &payment.value);
        if let Some((source, name)) = app.recipient_name(asset.chain(), &payment.address, memo) {
            outputs.push(Detail::Recipient(format!("   {source}: {}", shorten_mid(&name, 24, 8))));
        }
    }
    if plan.change > 0 {
        row(&mut outputs, format!("ch: {}", plan.sender), &plan.change.into());
    }
    let amount = plan.outputs.iter().map(|p| &p.value).sum::<num_bigint::BigUint>();
    let mut summary = Vec::new();
    row(&mut summary, "Fee:".into(), &plan.fee.into());
    summary.push(Detail::Text(format!("Tag/Memo: {}", memo.unwrap_or("-"))));
    row(&mut summary, "Amount:".into(), &amount);
    row(&mut summary, "Total:".into(), &(amount + plan.fee));
    [("From", from), ("Input", inputs), ("Output", outputs), ("", summary)]
}

pub fn transfer_review(app: &App, prepared: &crate::network::PreparedTransfer) -> Option<(&'static str, Vec<Detail>)> {
    let rate = app.display_rate();
    let fee_id = &prepared.load_data.fee.fee_asset;
    let native = Asset::from_chain(fee_id.chain);
    let fee_asset = std::iter::once(&prepared.asset)
        .chain(&app.portfolio.assets)
        .chain(WALLET_DEFAULT_ASSETS.iter().map(|entry| entry.asset))
        .chain(std::iter::once(&native))
        .find(|asset| &asset.id == fee_id);
    let fee_value = &prepared.load_data.fee.fee;
    let (fee, fee_estimate) = if let Some(asset) = fee_asset {
        let units = BigNumberFormatter::plain_value(fee_value, asset.decimals).unwrap_or_else(|_| fee_value.to_string());
        (format!("{units} {}", asset.symbol), rate.transaction_estimate(app, fee_value, asset.decimals, fee_id))
    } else {
        (format!("{fee_value} atomic units ({fee_id})"), String::new())
    };
    let fee_label = if prepared.chain == Chain::Ton { "Est. fee" } else { "Fee     " };
    let fee_line = Detail::Amount(format!("{fee_label}: {fee}"), fee_estimate, format!(" ({:?})", prepared.fee_priority));
    let (title, lines) = if let TransactionInputType::Generic { extra, .. } = &prepared.load_input.input_type
        && primitives::EVMChain::from_chain(prepared.chain).is_none()
    {
        let (target, action, _) = execution_labels(prepared.chain);
        let data = extra.data.as_ref()?;
        let payload = if uses_hex(prepared.chain) {
            primitives::hex::encode_with_0x(data)
        } else {
            format!("{:?}", String::from_utf8_lossy(data))
        };
        let mut lines = vec![
            Detail::Text(format!("Network    {}", prepared.chain)),
            Detail::Text(format!("Sender     {}", prepared.from_address)),
            Detail::Text(format!("{target}   {}", extra.to)),
            fee_line,
        ];
        if accepts_value(prepared.chain) {
            lines.push(Detail::Text(format!("Attached   {} {} (base units)", prepared.value, prepared.asset.symbol)));
        }
        let metadata = &prepared.load_input.metadata;
        if let Ok(sequence) = metadata.get_sequence() {
            lines.push(Detail::Text(format!("Sequence / round   {sequence}")));
        }
        if let Ok(id) = metadata.get_chain_id() {
            lines.push(Detail::Text(format!("Chain ID   {id}")));
        }
        if let primitives::TransactionLoadMetadata::Polkadot { genesis_hash, transaction_version, .. } = metadata {
            lines.push(Detail::Text(format!("Genesis {genesis_hash} / transaction version {transaction_version}")));
        }
        if let Some(call) = &prepared.contract_method {
            lines.push(Detail::Text(format!("{} {:?}", call.method.signature(), call.arguments)));
        }
        let Ok(details) = gemstone::execution::execution_details(&prepared.load_input) else { return None };
        lines.extend(details.into_iter().map(Detail::Text));
        if prepared.load_data.fee.gas_limit > 1u32.into() {
            let unit = match prepared.chain {
                Chain::Tron => "Fee limit (SUN)",
                Chain::Sui => "Estimated gas budget (MIST)",
                Chain::Solana => "Compute units",
                _ => "Gas / resource limit",
            };
            lines.push(Detail::Text(format!("{unit} {}", prepared.load_data.fee.gas_limit)));
        }
        lines.push(Detail::Text(format!("{action} ({} bytes)", data.len())));
        lines.push(Detail::Text(payload));
        let warning = match prepared.chain {
            Chain::Stellar if extra.to.starts_with('C') => "Verify Soroban invocation, arguments and authorized operations.",
            Chain::Stellar => "Maximum trust limit. A new trustline increases the reserve.",
            Chain::Tron if data.starts_with(&[0x09, 0x5e, 0xa7, 0xb3]) => "Possible token approval. Verify spender and allowance before signing.",
            Chain::Xrp => "A new trustline can increase the account reserve.",
            Chain::Polkadot | Chain::Kusama | Chain::Bittensor => "Undecoded SCALE. Verify every byte, including transfers and permissions.",
            Chain::InternetComputer => "Canister fees may apply. A request ID only confirms submission.",
            Chain::Solana => "The fee payer is a writable signer. Check account order and permissions.",
            _ => "Check the entire call. Fees are estimates. Calls may move assets or grant permissions.",
        };
        lines.push(Detail::Warning(warning.into()));
        ("Review Execution", lines)
    } else if let TransactionInputType::Generic { extra, .. } = &prepared.load_input.input_type {
        let primitives::TransactionLoadMetadata::Evm { nonce, chain_id, .. } = &prepared.load_input.metadata else {
            return None;
        };
        let Some(data) = &extra.data else { return None };
        let value = BigNumberFormatter::plain_value(&prepared.value, prepared.asset.decimals).unwrap_or_else(|_| format!("{} atomic units", prepared.value));
        let gas = &prepared.load_data.fee;
        let mut lines = vec![
            Detail::Text(format!("Network    {} (chain ID {chain_id})", prepared.chain)),
            Detail::Text(format!("From       {}", prepared.from_address)),
            Detail::Text(format!("Contract   {}", extra.to)),
            Detail::Text(if prepared.chain == Chain::Tempo {
                "Value      0".into()
            } else {
                format!("Value      {value} {}", prepared.asset.symbol)
            }),
            Detail::Text(format!("Nonce      {nonce}")),
            Detail::Text(format!(
                "Gas limit  {}   Max per gas {}   Priority {} (base units)",
                gas.gas_limit,
                gas.gas_price_type.gas_price(),
                gas.gas_price_type.priority_fee()
            )),
            fee_line,
        ];
        if fee_id.is_token() {
            lines.push(Detail::Text(format!("Fee asset  {fee_id}")));
        }
        if let Some(call) = &prepared.contract_method {
            lines.push(Detail::Method(format!("Method     {}", call.method.signature())));
            for (_, label, value) in call.fields() {
                lines.push(Detail::Text(format!("{label}  {value:?}")));
            }
        }
        if let Some(approval) = &extra.approval {
            let warning = if approval.is_unlimited { "Potentially unlimited approval" } else { "Approval" };
            lines.push(Detail::Warning(format!("{warning}   {} (raw units) for {}", approval.value, approval.token)));
            lines.push(Detail::Warning(format!("Spender    {}", approval.spender)));
        }
        if let Some(operator) = gem_evm::transaction::decode_nft_collection_approval_operator(data) {
            lines.push(Detail::Warning(format!("Approve all NFTs for {operator}")));
        }
        if let Some(recipient) = gem_evm::transaction::decode_token_transfer_recipient(data) {
            lines.push(Detail::Text(format!("Token recipient  {recipient}")));
        }
        lines.push(Detail::Text(format!("Calldata ({} bytes)", data.len())));
        lines.push(Detail::Text(primitives::hex::encode_with_0x(data)));
        lines.push(Detail::Warning("Verify the raw call. Gas estimation cannot guarantee its effects.".into()));
        ("Review Contract Call", lines)
    } else if matches!(prepared.load_input.input_type, TransactionInputType::Account { .. }) {
        let account_type = address_type_label(app, prepared.chain, &prepared.from_address).map(|label| format!("{label} ")).unwrap_or_default();
        (
            "Review Activation",
            vec![
                Detail::Heading("Confirm Account Activation"),
                Detail::Text(String::new()),
                Detail::Text(format!("Chain   : {}", prepared.chain)),
                Detail::Text(format!("Account : {}", prepared.from_address)),
                Detail::Text(format!("Action  : Deploy {account_type}Account{}", if prepared.chain == Chain::Ton { " (no transfer)" } else { "" })),
                fee_line,
            ],
        )
    } else {
        let amount = BigNumberFormatter::plain_value(&prepared.value, prepared.asset.decimals).unwrap_or_else(|_| prepared.value.to_string());
        let estimate = rate.transaction_estimate(app, &prepared.value, prepared.asset.decimals, &prepared.asset.id);
        let max_note = if prepared.load_input.is_max_value && &prepared.asset.id == fee_id {
            if matches!(prepared.load_data.fee.gas_price_type, primitives::GasPriceType::Regular { .. }) {
                "  (MAX after fee, Legacy tx)"
            } else {
                "  (MAX after fee)"
            }
        } else {
            ""
        };
        let mut transfer_lines = vec![
            Detail::Heading("Confirm Transaction"),
            Detail::Text(String::new()),
            Detail::Text(format!("Chain   : {}", prepared.chain)),
            Detail::Text(format!("Asset   : {} ({})", prepared.asset.symbol, prepared.asset.name)),
            Detail::Text(format!("From    : {}", prepared.from_address)),
        ];
        transfer_lines.push(Detail::Text(format!("To      : {}", prepared.to_address)));
        transfer_lines.extend([Detail::Amount(format!("Amount  : {amount} {}", prepared.asset.symbol), estimate, max_note.into()), fee_line]);
        if &prepared.asset.id == fee_id
            && let Some(fee_uint) = fee_value.to_biguint()
        {
            let total_uint = &prepared.value + fee_uint;
            let total = BigNumberFormatter::plain_value(&total_uint, prepared.asset.decimals).unwrap_or_else(|_| total_uint.to_string());
            let estimate = rate.transaction_estimate(app, &total_uint, prepared.asset.decimals, &prepared.asset.id);
            transfer_lines.push(Detail::Amount(format!("Total   : {total} {}", prepared.asset.symbol), estimate, String::new()));
        }
        transfer_lines.push(Detail::Text(format!("Memo    : {}", prepared.memo.as_deref().unwrap_or("-"))));
        if let Some((source, name)) = app.recipient_name(prepared.chain, &prepared.to_address, prepared.memo.as_deref()) {
            transfer_lines.push(Detail::Text(format!("{source:<8}: {}", shorten_mid(&name, 24, 8))));
        }
        ("Review Transfer", transfer_lines)
    };
    Some((title, lines))
}

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gemstone::address::validate_address;
use number_formatter::BigNumberFormatter;
use primitives::{Account, Asset, AssetBalance, Chain, ChainAsset, FeePriority, Price, Transaction, Wallet, WalletId, WalletType};
use ratatui::widgets::{ListState, TableState};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::network::{NodeCheckSummary, NodeOverview, PreparedTransfer, WalletNetwork};
use crate::qr::{osc52_sequence, render_qr_lines};
use crate::storage::LocalStore;
use crate::wallet_service::{WalletImportKind, WalletService, next_default_wallet_name};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Portfolio,
    Nodes,
    Wallets,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Portfolio, Tab::Nodes, Tab::Wallets];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Portfolio => "1:Portfolio",
            Tab::Nodes => "2:Nodes",
            Tab::Wallets => "3:Wallets",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PortfolioScreen {
    #[default]
    Overview,
    AssetReceive {
        symbol: String,
        chain_index: usize,
    },
    Send {
        symbol: String,
        return_chain_index: usize,
    },
    History {
        symbol: String,
        return_chain_index: usize,
        chain: Chain,
        address: String,
    },
}

#[derive(Debug, Clone)]
pub struct ChainHolding {
    pub asset: Asset,
    pub address: String,
    pub usd_value: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct PortfolioGroup {
    pub symbol: String,
    pub display_name: String,
    pub holdings: Vec<ChainHolding>,
    pub total_usd: Option<f64>,
    pub representative_price: Option<Price>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingMode {
    Menu,
    CreateShowPhrase,
    CreateConfirmPassphrase,
    ImportMnemonic,
    ImportPrivateKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockPasswordRequirement {
    CreateNew,
    VerifyExisting,
    AlreadyUnlocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangePasswordField {
    Current,
    New,
    Confirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateSecretField {
    Bip39Passphrase,
    LockPassword,
    ConfirmLockPassword,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMnemonicField {
    Name,
    Kind,
    Chain,
    Phrase,
    Bip39Passphrase,
    Passphrase,
    ConfirmPassphrase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportKeyField {
    Name,
    Chain,
    PrivateKey,
    Passphrase,
    ConfirmPassphrase,
}

pub struct OnboardingState {
    pub mode: OnboardingMode,
    pub menu_index: usize,
    pub word_count_24: bool,
    pub generated_words: Option<Zeroizing<Vec<String>>>,
    pub name: String,
    pub multicoin: bool,
    pub chain_index: usize,
    pub phrase_input: Zeroizing<String>,
    pub key_input: Zeroizing<String>,
    pub bip39_passphrase: Zeroizing<String>,
    pub passphrase: Zeroizing<String>,
    pub confirm_passphrase: Zeroizing<String>,
    pub create_field: CreateSecretField,
    pub mnemonic_field: ImportMnemonicField,
    pub key_field: ImportKeyField,
    pub error: Option<String>,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            mode: OnboardingMode::Menu,
            menu_index: 0,
            word_count_24: false,
            generated_words: None,
            name: "Wallet1".to_string(),
            multicoin: true,
            chain_index: 0,
            phrase_input: Zeroizing::new(String::new()),
            key_input: Zeroizing::new(String::new()),
            bip39_passphrase: Zeroizing::new(String::new()),
            passphrase: Zeroizing::new(String::new()),
            confirm_passphrase: Zeroizing::new(String::new()),
            create_field: CreateSecretField::Bip39Passphrase,
            mnemonic_field: ImportMnemonicField::Name,
            key_field: ImportKeyField::Name,
            error: None,
        }
    }
}

impl OnboardingState {
    pub fn for_wallets(wallets: &[Wallet], mode: OnboardingMode) -> Self {
        Self {
            mode,
            name: next_default_wallet_name(wallets),
            ..Default::default()
        }
    }

    pub fn clear_secrets(&mut self) {
        self.generated_words = None;
        self.phrase_input = Zeroizing::new(String::new());
        self.key_input = Zeroizing::new(String::new());
        self.bip39_passphrase = Zeroizing::new(String::new());
        self.passphrase = Zeroizing::new(String::new());
        self.confirm_passphrase = Zeroizing::new(String::new());
        self.error = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendField {
    Recipient,
    Amount,
    Memo,
    Priority,
    Submit,
}

impl SendField {
    fn next(self) -> Self {
        match self {
            SendField::Recipient => SendField::Amount,
            SendField::Amount => SendField::Memo,
            SendField::Memo => SendField::Priority,
            SendField::Priority => SendField::Submit,
            SendField::Submit => SendField::Recipient,
        }
    }

    fn prev(self) -> Self {
        match self {
            SendField::Recipient => SendField::Submit,
            SendField::Amount => SendField::Recipient,
            SendField::Memo => SendField::Amount,
            SendField::Priority => SendField::Memo,
            SendField::Submit => SendField::Priority,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SendFormState {
    pub asset_index: usize,
    pub from_address: String,
    pub recipient: String,
    pub amount: String,
    pub memo: String,
    pub priority: FeePriority,
    pub is_max: bool,
    pub focused: SendField,
}

impl Default for SendFormState {
    fn default() -> Self {
        Self {
            asset_index: 0,
            from_address: String::new(),
            recipient: String::new(),
            amount: String::new(),
            memo: String::new(),
            priority: FeePriority::Normal,
            is_max: false,
            focused: SendField::Recipient,
        }
    }
}

pub enum Modal {
    Help,
    Unlock {
        passphrase: Zeroizing<String>,
        error: Option<String>,
        pending_sign: Option<PreparedTransfer>,
    },
    ConfirmSend {
        prepared: PreparedTransfer,
    },
    SendResult {
        chain: Chain,
        hashes: Vec<String>,
        explorer_url: Option<String>,
    },
    ManageChains {
        filter: String,
        filtering: bool,
        selected: usize,
    },
    AddToken {
        chain_index: usize,
        token_address: String,
        focus_address: bool,
        error: Option<String>,
    },
    AddNode {
        chain: Chain,
        url: String,
        error: Option<String>,
    },
    ExportSecretPrompt {
        wallet: Wallet,
        passphrase: Zeroizing<String>,
        error: Option<String>,
    },
    ExportSecretReveal {
        wallet_name: String,
        secret: Zeroizing<String>,
        bip39_passphrase: Option<Zeroizing<String>>,
    },
    ConfirmDeleteWallet {
        wallet: Wallet,
    },
    ChangeLockPassword {
        current: Zeroizing<String>,
        new_password: Zeroizing<String>,
        confirm_password: Zeroizing<String>,
        focus: ChangePasswordField,
        error: Option<String>,
    },
    ConfirmResetApp {
        confirmation: String,
        error: Option<String>,
    },
}

#[derive(Debug)]
pub enum BackgroundEvent {
    BalancesLoaded {
        wallet_id: WalletId,
        balances: Vec<(String, AssetBalance)>,
        discovered_accounts: Vec<Account>,
        prices: HashMap<String, Price>,
        errors: Vec<String>,
    },
    PricesLoaded(HashMap<String, Price>),
    TokenAdded {
        wallet_id: WalletId,
        result: Result<Asset, String>,
    },
    TransactionsLoaded {
        wallet_id: WalletId,
        chain: Chain,
        result: Result<Vec<Transaction>, String>,
    },
    TransferPrepared(Result<PreparedTransfer, String>),
    TransferBroadcast {
        wallet_id: WalletId,
        prepared: PreparedTransfer,
        result: Result<Vec<String>, String>,
    },
    NodesLoaded(Vec<NodeOverview>),
    NodeChecked(Result<NodeCheckSummary, String>),
    NodeUpdated(Result<String, String>),
}

#[derive(Debug, Default)]
pub struct UiScrollState {
    pub portfolio: TableState,
    pub receive_chains: ListState,
    pub history: TableState,
    pub node_chains: ListState,
    pub node_urls: ListState,
    pub wallets: ListState,
    pub manage_chains: ListState,
}

pub struct App {
    pub store: Arc<LocalStore>,
    pub wallet_service: Arc<WalletService>,
    pub network: Arc<WalletNetwork>,
    pub event_tx: mpsc::UnboundedSender<BackgroundEvent>,

    pub should_quit: bool,
    pub tab: Tab,
    pub onboarding: Option<OnboardingState>,
    pub modal: Option<Modal>,

    pub wallets: Vec<Wallet>,
    pub active_wallet: Option<Wallet>,
    pub assets: Vec<Asset>,
    pub balances: HashMap<String, AssetBalance>,
    pub account_balances: HashMap<String, HashMap<String, AssetBalance>>,
    pub prices: HashMap<String, Price>,
    pub transactions: Vec<Transaction>,
    pub nodes: Vec<NodeOverview>,
    pub node_checks: HashMap<String, NodeCheckSummary>,

    pub portfolio_selected: usize,
    pub portfolio_filter: String,
    pub portfolio_filtering: bool,
    pub portfolio_screen: PortfolioScreen,

    pub send: SendFormState,

    pub history_selected: usize,

    pub node_chain_index: usize,
    pub node_url_index: usize,
    pub node_focus_urls: bool,

    pub wallets_selected: usize,

    pub busy_label: Option<String>,
    pub status_message: Option<(String, bool)>,
    pub pending_osc52: Option<String>,
    pub scroll: UiScrollState,
}

impl App {
    pub fn new(store: Arc<LocalStore>, wallet_service: Arc<WalletService>, network: Arc<WalletNetwork>, event_tx: mpsc::UnboundedSender<BackgroundEvent>) -> Self {
        let wallets = store.wallets();
        let active_wallet = store.current_wallet();
        let mut onboarding = None;
        let mut modal = None;

        if wallets.is_empty() {
            onboarding = Some(OnboardingState::default());
        } else if !wallet_service.is_unlocked() {
            modal = Some(Modal::Unlock {
                passphrase: Zeroizing::new(String::new()),
                error: None,
                pending_sign: None,
            });
        }

        let mut app = Self {
            store,
            wallet_service,
            network,
            event_tx,
            should_quit: false,
            tab: Tab::Portfolio,
            onboarding,
            modal,
            wallets,
            active_wallet,
            assets: Vec::new(),
            balances: HashMap::new(),
            account_balances: HashMap::new(),
            prices: HashMap::new(),
            transactions: Vec::new(),
            nodes: Vec::new(),
            node_checks: HashMap::new(),
            portfolio_selected: 0,
            portfolio_filter: String::new(),
            portfolio_filtering: false,
            portfolio_screen: PortfolioScreen::Overview,
            send: SendFormState::default(),
            history_selected: 0,
            node_chain_index: 0,
            node_url_index: 0,
            node_focus_urls: false,
            wallets_selected: 0,
            busy_label: None,
            status_message: None,
            pending_osc52: None,
            scroll: UiScrollState::default(),
        };
        app.reload_active_wallet_data();
        app.spawn_refresh_nodes();
        if !app.assets.is_empty() {
            app.spawn_refresh_prices();
        }
        app
    }

    pub fn reload_active_wallet_data(&mut self) {
        let prev_wallet_id = self.active_wallet.as_ref().map(|w| w.id.clone());
        self.wallets = self.store.wallets();
        self.active_wallet = self.store.current_wallet();
        if self.active_wallet.as_ref().map(|w| &w.id) != prev_wallet_id.as_ref() {
            self.portfolio_screen = PortfolioScreen::Overview;
        }
        self.prices = self.store.prices();
        if let Some(wallet) = &self.active_wallet {
            self.assets = self.store.wallet_assets(&wallet.id);
            self.balances = self.store.wallet_balances(&wallet.id);
            self.account_balances = self.store.wallet_account_balances(&wallet.id);
            self.transactions = self.store.wallet_transactions(&wallet.id);
        } else {
            self.assets.clear();
            self.balances.clear();
            self.account_balances.clear();
            self.transactions.clear();
        }
        self.sort_by_usd_balance();
        self.clamp_selections();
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
        self.sort_nodes_by_usd_balance();
    }

    fn sort_nodes_by_usd_balance(&mut self) {
        let chain_usd: HashMap<Chain, Option<f64>> = self.nodes.iter().map(|overview| (overview.chain, self.chain_usd_value(overview.chain))).collect();
        self.nodes.sort_by(|a, b| compare_usd_desc(chain_usd.get(&a.chain).copied().flatten(), chain_usd.get(&b.chain).copied().flatten()));
    }

    pub fn chain_usd_value(&self, chain: Chain) -> Option<f64> {
        let mut sum = 0.0;
        let mut has_any = false;
        for asset in &self.assets {
            if asset.chain() == chain {
                let key = asset.id.to_string();
                if let Some(usd) = asset_usd_value(asset, self.balances.get(&key), self.prices.get(&key)) {
                    has_any = true;
                    sum += usd;
                }
            }
        }
        has_any.then_some(sum)
    }

    pub fn ordered_wallet_chains(&self) -> Vec<Chain> {
        let mut chains: Vec<Chain> = self.active_wallet.as_ref().map(|w| w.accounts.iter().map(|account| account.chain).collect()).unwrap_or_default();
        chains.sort_by(|a, b| compare_usd_desc(self.chain_usd_value(*a), self.chain_usd_value(*b)));
        chains
    }

    pub fn manage_chains_list(&self, filter: &str) -> Vec<Chain> {
        let mut chains = filtered_chains(filter);
        chains.sort_by(|a, b| compare_usd_desc(self.chain_usd_value(*a), self.chain_usd_value(*b)));
        chains
    }

    fn clamp_selections(&mut self) {
        let filtered_len = self.filtered_portfolio_groups().len();
        if filtered_len == 0 {
            self.portfolio_selected = 0;
        } else if self.portfolio_selected >= filtered_len {
            self.portfolio_selected = filtered_len - 1;
        }

        if let PortfolioScreen::AssetReceive { symbol, .. } = &self.portfolio_screen {
            let group_len = self.group_holdings(symbol).len();
            if group_len == 0 {
                self.portfolio_screen = PortfolioScreen::Overview;
            } else if let PortfolioScreen::AssetReceive { chain_index, .. } = &mut self.portfolio_screen {
                *chain_index = (*chain_index).min(group_len - 1);
            }
        }

        if !self.nodes.is_empty() {
            self.node_chain_index = self.node_chain_index.min(self.nodes.len() - 1);
            if let Some(overview) = self.nodes.get(self.node_chain_index)
                && self.node_url_index >= overview.available_nodes.len()
            {
                self.node_url_index = 0;
            }
        } else {
            self.node_chain_index = 0;
            self.node_url_index = 0;
        }

        if !self.assets.is_empty() {
            self.send.asset_index = self.send.asset_index.min(self.assets.len() - 1);
        } else {
            self.send.asset_index = 0;
        }

        let tx_count = self.visible_transactions().len();
        if tx_count == 0 {
            self.history_selected = 0;
        } else if self.history_selected >= tx_count {
            self.history_selected = tx_count - 1;
        }

        if !self.wallets.is_empty() {
            self.wallets_selected = self.wallets_selected.min(self.wallets.len() - 1);
        } else {
            self.wallets_selected = 0;
        }
    }

    pub fn portfolio_groups(&self) -> Vec<PortfolioGroup> {
        let mut grouped: Vec<(String, Vec<Asset>)> = Vec::new();
        for asset in &self.assets {
            let key = asset.symbol.to_uppercase();
            if let Some((_, list)) = grouped.iter_mut().find(|(k, _)| k == &key) {
                list.push(asset.clone());
            } else {
                grouped.push((key, vec![asset.clone()]));
            }
        }

        let mut groups: Vec<PortfolioGroup> = grouped
            .into_iter()
            .map(|(_, assets)| {
                let mut holdings = Vec::new();
                for asset in &assets {
                    let matching_accounts: Vec<&Account> = self.active_wallet.as_ref().map(|wallet| wallet.accounts.iter().filter(|acc| acc.chain == asset.chain()).collect()).unwrap_or_default();
                    for account in matching_accounts {
                        let key = asset.id.to_string();
                        let usd_value = asset_usd_value(asset, self.holding_balance(asset, &account.address), self.prices.get(&key));
                        holdings.push(ChainHolding {
                            asset: asset.clone(),
                            address: account.address.clone(),
                            usd_value,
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

                let mut total_usd = 0.0;
                let mut has_any_usd = false;
                let mut representative_price: Option<Price> = self.prices.get(&primary.id.to_string()).filter(|p| p.price.is_finite() && p.price > 0.0).copied();

                for holding in &holdings {
                    let key = holding.asset.id.to_string();
                    if representative_price.is_none()
                        && let Some(valid) = self.prices.get(&key).filter(|p| p.price.is_finite() && p.price > 0.0)
                    {
                        representative_price = Some(*valid);
                    }
                    if let Some(usd) = holding.usd_value {
                        has_any_usd = true;
                        total_usd += usd;
                    }
                }

                PortfolioGroup {
                    symbol: primary.symbol,
                    display_name,
                    holdings,
                    total_usd: has_any_usd.then_some(total_usd),
                    representative_price,
                }
            })
            .filter(|group| !group.holdings.is_empty())
            .collect();

        groups.sort_by(|a, b| compare_usd_desc(a.total_usd, b.total_usd));
        groups
    }

    pub fn filtered_portfolio_groups(&self) -> Vec<PortfolioGroup> {
        let query = self.portfolio_filter.trim().to_lowercase();
        self.portfolio_groups()
            .into_iter()
            .filter(|group| {
                if query.is_empty() {
                    return true;
                }
                group.symbol.to_lowercase().contains(&query)
                    || group.display_name.to_lowercase().contains(&query)
                    || group.holdings.iter().any(|holding| {
                        holding.asset.name.to_lowercase().contains(&query)
                            || holding.asset.chain().as_ref().to_lowercase().contains(&query)
                            || ChainAsset::from_chain(holding.asset.chain()).network_name.to_lowercase().contains(&query)
                            || holding.address.to_lowercase().contains(&query)
                    })
            })
            .collect()
    }

    pub fn group_holdings(&self, symbol: &str) -> Vec<ChainHolding> {
        let target = symbol.to_uppercase();
        self.portfolio_groups().into_iter().find(|group| group.symbol.to_uppercase() == target).map(|group| group.holdings).unwrap_or_default()
    }

    pub fn combined_holdings_balance(&self, holdings: &[ChainHolding]) -> Option<(num_bigint::BigUint, u32)> {
        let mut has_any = false;
        let target_decimals = holdings.iter().map(|holding| holding.asset.decimals).max().unwrap_or(0);
        let mut sum = num_bigint::BigUint::from(0u32);
        for holding in holdings {
            if let Some(balance) = self.holding_balance(&holding.asset, &holding.address) {
                has_any = true;
                let scale = num_bigint::BigUint::from(10u32).pow(target_decimals.saturating_sub(holding.asset.decimals));
                sum += &balance.balance.available * scale;
            }
        }
        has_any.then_some((sum, target_decimals))
    }

    pub fn group_representative_price(&self, symbol: &str) -> Option<&Price> {
        let items = self.group_holdings(symbol);
        items.into_iter().filter_map(|holding| self.prices.get(&holding.asset.id.to_string())).find(|p| p.price.is_finite() && p.price > 0.0)
    }

    pub fn visible_transactions(&self) -> Vec<&Transaction> {
        let PortfolioScreen::History { chain, address, .. } = &self.portfolio_screen else {
            return Vec::new();
        };
        let multi_account_chain = self.active_wallet.as_ref().map(|wallet| wallet.accounts.iter().filter(|acc| acc.chain == *chain).count() > 1).unwrap_or(false);
        self.transactions
            .iter()
            .filter(|tx| tx.asset_id.chain == *chain && (!multi_account_chain || tx.from.eq_ignore_ascii_case(address) || tx.to.eq_ignore_ascii_case(address)))
            .collect()
    }

    pub fn receive_selected_holding(&self) -> Option<ChainHolding> {
        match &self.portfolio_screen {
            PortfolioScreen::AssetReceive { symbol, chain_index } => self.group_holdings(symbol).into_iter().nth(*chain_index),
            PortfolioScreen::History { symbol, return_chain_index, .. } | PortfolioScreen::Send { symbol, return_chain_index } => self.group_holdings(symbol).into_iter().nth(*return_chain_index),
            PortfolioScreen::Overview => None,
        }
    }

    pub fn history_selected_chain(&self) -> Option<Chain> {
        match &self.portfolio_screen {
            PortfolioScreen::History { chain, .. } => Some(*chain),
            _ => None,
        }
    }

    pub fn is_in_send_view(&self) -> bool {
        self.tab == Tab::Portfolio && matches!(self.portfolio_screen, PortfolioScreen::Send { .. })
    }

    pub fn selected_send_asset(&self) -> Option<&Asset> {
        self.assets.get(self.send.asset_index)
    }

    pub fn format_balance_for(&self, asset: &Asset, address: &str) -> String {
        let Some(balance) = self.holding_balance(asset, address) else {
            return "-".to_string();
        };
        BigNumberFormatter::plain_value(&balance.balance.available, asset.decimals).unwrap_or_else(|_| "0".to_string())
    }

    pub fn format_send_balance(&self, asset: &Asset) -> String {
        if self.send.from_address.is_empty() {
            let Some(account) = self.active_wallet.as_ref().and_then(|wallet| wallet.account(asset.chain())) else {
                return "-".to_string();
            };
            return self.format_balance_for(asset, &account.address);
        }
        self.format_balance_for(asset, &self.send.from_address)
    }

    pub fn receive_qr_lines(&self) -> Vec<String> {
        let Some(holding) = self.receive_selected_holding() else {
            return Vec::new();
        };
        render_qr_lines(&holding.address).unwrap_or_default()
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_message = Some((msg.into(), is_error));
    }

    pub fn handle_background(&mut self, event: BackgroundEvent) {
        match event {
            BackgroundEvent::BalancesLoaded {
                wallet_id,
                balances,
                discovered_accounts,
                prices,
                errors,
            } => {
                self.busy_label = None;
                if !discovered_accounts.is_empty()
                    && let Some(wallet) = self.active_wallet.clone().filter(|w| w.id == wallet_id).or_else(|| self.store.wallets().into_iter().find(|w| w.id == wallet_id))
                {
                    let _ = self.wallet_service.add_accounts(&wallet, discovered_accounts);
                }
                let _ = self.store.save_account_balances(&wallet_id, balances);
                let _ = self.store.save_prices(prices);
                self.reload_active_wallet_data();
                if errors.is_empty() {
                    self.set_status("Balances & prices refreshed", false);
                } else {
                    self.set_status(format!("Refreshed with {} chain warning(s): {}", errors.len(), errors[0]), true);
                }
            }
            BackgroundEvent::PricesLoaded(prices) => {
                let _ = self.store.save_prices(prices);
                self.prices = self.store.prices();
                self.sort_by_usd_balance();
                self.clamp_selections();
            }
            BackgroundEvent::TokenAdded { wallet_id, result } => {
                self.busy_label = None;
                match result {
                    Ok(asset) => {
                        let symbol = asset.symbol.clone();
                        if let Err(error) = self.store.add_asset(&wallet_id, asset) {
                            self.set_status(error, true);
                        } else {
                            self.modal = None;
                            self.reload_active_wallet_data();
                            self.set_status(format!("Added token {symbol}"), false);
                            self.spawn_refresh_balances();
                        }
                    }
                    Err(error) => {
                        if let Some(Modal::AddToken { error: modal_err, .. }) = &mut self.modal {
                            *modal_err = Some(error);
                        } else {
                            self.set_status(error, true);
                        }
                    }
                }
            }
            BackgroundEvent::TransactionsLoaded { wallet_id, chain, result } => {
                self.busy_label = None;
                match result {
                    Ok(txs) => {
                        let count = txs.len();
                        let _ = self.store.upsert_transactions(&wallet_id, txs);
                        self.reload_active_wallet_data();
                        self.set_status(format!("Loaded {count} transaction(s) for {chain}"), false);
                    }
                    Err(error) => self.set_status(format!("{chain} history failed: {error}"), true),
                }
            }
            BackgroundEvent::TransferPrepared(result) => {
                self.busy_label = None;
                match result {
                    Ok(prepared) => {
                        self.modal = Some(Modal::ConfirmSend { prepared });
                    }
                    Err(error) => self.set_status(error, true),
                }
            }
            BackgroundEvent::TransferBroadcast { wallet_id, prepared, result } => {
                self.busy_label = None;
                match result {
                    Ok(hashes) => {
                        let txs: Vec<Transaction> = hashes.iter().map(|hash| self.network.build_local_transaction(&prepared, hash.clone())).collect();
                        let _ = self.store.upsert_transactions(&wallet_id, txs);
                        self.reload_active_wallet_data();
                        let explorer_url = hashes.first().and_then(|hash| self.network.explorer_tx_url(prepared.chain, hash));
                        self.send.recipient.clear();
                        self.send.amount.clear();
                        self.send.memo.clear();
                        self.send.is_max = false;
                        self.modal = Some(Modal::SendResult { chain: prepared.chain, hashes, explorer_url });
                        self.set_status("Transaction broadcast", false);
                        self.spawn_refresh_balances();
                    }
                    Err(error) => self.set_status(error, true),
                }
            }
            BackgroundEvent::NodesLoaded(nodes) => {
                self.nodes = nodes;
                self.sort_nodes_by_usd_balance();
                self.clamp_selections();
            }
            BackgroundEvent::NodeChecked(result) => {
                self.busy_label = None;
                match result {
                    Ok(summary) => {
                        let block = summary.latest_block.map(|n| n.to_string()).unwrap_or_else(|| "?".to_string());
                        self.set_status(format!("{} RPC ok (block #{}, {} ms)", summary.chain, block, summary.latency_ms), false);
                        self.node_checks.insert(summary.url.clone(), summary);
                    }
                    Err(error) => self.set_status(format!("RPC check failed: {error}"), true),
                }
            }
            BackgroundEvent::NodeUpdated(result) => {
                self.busy_label = None;
                match result {
                    Ok(message) => {
                        self.set_status(message, false);
                        self.spawn_refresh_nodes();
                    }
                    Err(error) => self.set_status(error, true),
                }
            }
        }
    }

    pub fn lock_password_requirement(&self) -> LockPasswordRequirement {
        if self.wallets.is_empty() {
            LockPasswordRequirement::CreateNew
        } else if self.wallet_service.is_unlocked() {
            LockPasswordRequirement::AlreadyUnlocked
        } else {
            LockPasswordRequirement::VerifyExisting
        }
    }

    pub fn handle_paste(&mut self, text: &str) {
        let sanitized: String = text.chars().filter(|ch| *ch != '\r' && *ch != '\n').collect();
        if sanitized.is_empty() {
            return;
        }

        let pw_req = self.lock_password_requirement();
        if let Some(state) = &mut self.onboarding {
            match state.mode {
                OnboardingMode::CreateConfirmPassphrase => match state.create_field {
                    CreateSecretField::Bip39Passphrase => state.bip39_passphrase.push_str(&sanitized),
                    CreateSecretField::LockPassword if pw_req != LockPasswordRequirement::AlreadyUnlocked => state.passphrase.push_str(&sanitized),
                    CreateSecretField::ConfirmLockPassword if pw_req == LockPasswordRequirement::CreateNew => state.confirm_passphrase.push_str(&sanitized),
                    _ => {}
                },
                OnboardingMode::ImportMnemonic => match state.mnemonic_field {
                    ImportMnemonicField::Name => state.name.push_str(&sanitized),
                    ImportMnemonicField::Phrase => {
                        if !state.phrase_input.is_empty() && !state.phrase_input.ends_with(' ') {
                            state.phrase_input.push(' ');
                        }
                        state.phrase_input.push_str(sanitized.trim());
                    }
                    ImportMnemonicField::Bip39Passphrase => state.bip39_passphrase.push_str(&sanitized),
                    ImportMnemonicField::Passphrase if pw_req != LockPasswordRequirement::AlreadyUnlocked => state.passphrase.push_str(&sanitized),
                    ImportMnemonicField::ConfirmPassphrase if pw_req == LockPasswordRequirement::CreateNew => state.confirm_passphrase.push_str(&sanitized),
                    _ => {}
                },
                OnboardingMode::ImportPrivateKey => match state.key_field {
                    ImportKeyField::Name => state.name.push_str(&sanitized),
                    ImportKeyField::PrivateKey => state.key_input.push_str(sanitized.trim()),
                    ImportKeyField::Passphrase if pw_req != LockPasswordRequirement::AlreadyUnlocked => state.passphrase.push_str(&sanitized),
                    ImportKeyField::ConfirmPassphrase if pw_req == LockPasswordRequirement::CreateNew => state.confirm_passphrase.push_str(&sanitized),
                    _ => {}
                },
                OnboardingMode::Menu | OnboardingMode::CreateShowPhrase => {}
            }
            return;
        }

        if let Some(modal) = &mut self.modal {
            match modal {
                Modal::Unlock { passphrase, .. } | Modal::ExportSecretPrompt { passphrase, .. } => {
                    passphrase.push_str(&sanitized);
                }
                Modal::ChangeLockPassword {
                    current,
                    new_password,
                    confirm_password,
                    focus,
                    ..
                } => match focus {
                    ChangePasswordField::Current => current.push_str(&sanitized),
                    ChangePasswordField::New => new_password.push_str(&sanitized),
                    ChangePasswordField::Confirm => confirm_password.push_str(&sanitized),
                },
                Modal::ConfirmResetApp { confirmation, .. } => {
                    confirmation.push_str(sanitized.trim());
                }
                Modal::AddToken { token_address, focus_address, .. } if *focus_address => {
                    token_address.push_str(sanitized.trim());
                }
                Modal::AddNode { url, .. } => {
                    url.push_str(sanitized.trim());
                }
                Modal::ManageChains { filter, filtering, selected } if *filtering => {
                    filter.push_str(&sanitized);
                    *selected = 0;
                }
                _ => {}
            }
            return;
        }

        if self.portfolio_filtering {
            self.portfolio_filter.push_str(&sanitized);
            self.clamp_selections();
            return;
        }

        if self.is_in_send_view() {
            match self.send.focused {
                SendField::Recipient => self.send.recipient.push_str(sanitized.trim()),
                SendField::Amount => {
                    let filtered: String = sanitized.chars().filter(|ch| ch.is_ascii_digit() || *ch == '.').collect();
                    self.send.amount.push_str(&filtered);
                    self.send.is_max = false;
                }
                SendField::Memo => self.send.memo.push_str(&sanitized),
                _ => {}
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        if self.onboarding.is_some() {
            self.handle_onboarding_key(key);
            return;
        }

        if self.modal.is_some() {
            self.handle_modal_key(key);
            return;
        }

        if self.portfolio_filtering {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.portfolio_filtering = false,
                KeyCode::Backspace => {
                    self.portfolio_filter.pop();
                    self.clamp_selections();
                }
                KeyCode::Char(ch) => {
                    self.portfolio_filter.push(ch);
                    self.clamp_selections();
                }
                _ => {}
            }
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('l') {
            self.lock_wallet();
            return;
        }

        // Send view text fields capture typing directly before global hotkeys
        if self.is_in_send_view() && self.handle_send_key(key) {
            return;
        }

        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            KeyCode::Char('L') => self.lock_wallet(),
            KeyCode::Char('u') => {
                if !self.wallet_service.is_unlocked() {
                    self.modal = Some(Modal::Unlock {
                        passphrase: Zeroizing::new(String::new()),
                        error: None,
                        pending_sign: None,
                    });
                }
            }
            KeyCode::Char('1') => {
                self.tab = Tab::Portfolio;
                self.portfolio_screen = PortfolioScreen::Overview;
            }
            KeyCode::Char('2') => {
                self.tab = Tab::Nodes;
                self.spawn_refresh_nodes();
            }
            KeyCode::Char('3') => self.tab = Tab::Wallets,
            _ => match self.tab {
                Tab::Portfolio => self.handle_portfolio_key(key),
                Tab::Nodes => self.handle_nodes_key(key),
                Tab::Wallets => self.handle_wallets_key(key),
            },
        }
    }

    fn lock_wallet(&mut self) {
        self.wallet_service.lock();
        self.modal = Some(Modal::Unlock {
            passphrase: Zeroizing::new(String::new()),
            error: None,
            pending_sign: None,
        });
        self.set_status("Wallet locked", false);
    }

    fn handle_portfolio_key(&mut self, key: KeyEvent) {
        let screen = self.portfolio_screen.clone();
        match screen {
            PortfolioScreen::Overview => self.handle_portfolio_overview_key(key),
            PortfolioScreen::AssetReceive { symbol, chain_index } => self.handle_asset_receive_key(key, &symbol, chain_index),
            PortfolioScreen::Send { symbol, return_chain_index } => {
                if key.code == KeyCode::Esc {
                    self.portfolio_screen = PortfolioScreen::AssetReceive { symbol, chain_index: return_chain_index };
                }
            }
            PortfolioScreen::History { symbol, return_chain_index, chain, address } => self.handle_history_key(key, symbol, return_chain_index, chain, address),
        }
    }

    fn handle_portfolio_overview_key(&mut self, key: KeyEvent) {
        let groups = self.filtered_portfolio_groups();
        let len = groups.len();
        match key.code {
            KeyCode::Down | KeyCode::Char('j') if len > 0 => {
                self.portfolio_selected = (self.portfolio_selected + 1).min(len - 1);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.portfolio_selected = self.portfolio_selected.saturating_sub(1);
            }
            KeyCode::Char('r') => self.spawn_refresh_balances(),
            KeyCode::Char('/') => self.portfolio_filtering = true,
            KeyCode::Esc if !self.portfolio_filter.is_empty() => {
                self.portfolio_filter.clear();
                self.clamp_selections();
            }
            KeyCode::Char('c') => {
                if let Some(wallet) = &self.active_wallet {
                    if wallet.wallet_type != WalletType::Multicoin {
                        self.set_status("Only multicoin wallets support toggling chains", true);
                    } else if !self.wallet_service.is_unlocked() {
                        self.modal = Some(Modal::Unlock {
                            passphrase: Zeroizing::new(String::new()),
                            error: Some("Unlock wallet to manage chains".to_string()),
                            pending_sign: None,
                        });
                    } else {
                        self.modal = Some(Modal::ManageChains {
                            filter: String::new(),
                            filtering: false,
                            selected: 0,
                        });
                    }
                }
            }
            KeyCode::Char('t') => {
                if self.active_wallet.is_some() {
                    self.modal = Some(Modal::AddToken {
                        chain_index: 0,
                        token_address: String::new(),
                        focus_address: true,
                        error: None,
                    });
                }
            }
            KeyCode::Char('x') => self.remove_selected_asset(),
            KeyCode::Enter => {
                if let Some(group) = groups.get(self.portfolio_selected) {
                    self.portfolio_screen = PortfolioScreen::AssetReceive {
                        symbol: group.symbol.clone(),
                        chain_index: 0,
                    };
                }
            }
            _ => {}
        }
    }

    fn remove_selected_asset(&mut self) {
        let Some(group) = self.filtered_portfolio_groups().get(self.portfolio_selected).cloned() else {
            return;
        };
        let mut removed_count = 0usize;
        let mut disabled_native = false;
        let mut last_error: Option<String> = None;

        for holding in &group.holdings {
            let Some(wallet) = self.active_wallet.clone() else {
                break;
            };
            let is_native = holding.asset.id.is_native();
            match self.wallet_service.remove_holding(&wallet, &holding.asset, &holding.address) {
                Ok(()) => {
                    removed_count += 1;
                    if is_native {
                        disabled_native = true;
                    }
                    self.reload_active_wallet_data();
                }
                Err(err) => last_error = Some(err),
            }
        }

        if disabled_native {
            self.spawn_refresh_nodes();
        }
        if removed_count > 0 {
            self.set_status(format!("Removed {} ({} entry/entries)", group.symbol, removed_count), false);
        } else if let Some(err) = last_error {
            self.set_status(err, true);
        }
    }

    fn handle_asset_receive_key(&mut self, key: KeyEvent, symbol: &str, chain_index: usize) {
        let holdings = self.group_holdings(symbol);
        let count = holdings.len();
        if count == 0 {
            self.portfolio_screen = PortfolioScreen::Overview;
            return;
        }
        let current_index = chain_index.min(count - 1);

        match key.code {
            KeyCode::Esc => {
                self.portfolio_screen = PortfolioScreen::Overview;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.portfolio_screen = PortfolioScreen::AssetReceive {
                    symbol: symbol.to_string(),
                    chain_index: (current_index + 1).min(count - 1),
                };
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.portfolio_screen = PortfolioScreen::AssetReceive {
                    symbol: symbol.to_string(),
                    chain_index: current_index.saturating_sub(1),
                };
            }
            KeyCode::Enter => {
                let selected = &holdings[current_index];
                if let Some(index) = self.assets.iter().position(|item| item.id == selected.asset.id) {
                    self.send.asset_index = index;
                    self.send.is_max = false;
                }
                self.send.from_address = selected.address.clone();
                self.send.focused = SendField::Recipient;
                self.portfolio_screen = PortfolioScreen::Send {
                    symbol: symbol.to_string(),
                    return_chain_index: current_index,
                };
            }
            KeyCode::Char('h') => {
                let chain = holdings[current_index].asset.chain();
                let address = holdings[current_index].address.clone();
                self.history_selected = 0;
                self.portfolio_screen = PortfolioScreen::History {
                    symbol: symbol.to_string(),
                    return_chain_index: current_index,
                    chain,
                    address: address.clone(),
                };
                self.spawn_refresh_history_for(chain, address);
            }
            KeyCode::Char('r') => self.spawn_refresh_balances(),
            KeyCode::Char('y') => {
                let selected = &holdings[current_index];
                self.pending_osc52 = Some(osc52_sequence(&selected.address));
                self.set_status(format!("Copied {} address via OSC 52", selected.address), false);
            }
            KeyCode::Char('x') => {
                let selected = &holdings[current_index];
                if let Some(wallet) = self.active_wallet.clone() {
                    let is_native = selected.asset.id.is_native();
                    match self.wallet_service.remove_holding(&wallet, &selected.asset, &selected.address) {
                        Ok(()) => {
                            self.reload_active_wallet_data();
                            if is_native {
                                self.spawn_refresh_nodes();
                            }
                            self.set_status(format!("Removed {} ({})", selected.asset.symbol, selected.address), false);
                        }
                        Err(err) => self.set_status(err, true),
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_send_key(&mut self, key: KeyEvent) -> bool {
        if matches!(key.code, KeyCode::Char('m' | 'M')) && (key.modifiers.contains(KeyModifiers::ALT) || key.modifiers.contains(KeyModifiers::CONTROL)) {
            self.fill_max_send_amount();
            return true;
        }

        let is_text_field = matches!(self.send.focused, SendField::Recipient | SendField::Amount | SendField::Memo);
        let plain_key = key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT;

        if is_text_field && plain_key {
            match key.code {
                KeyCode::Char(ch) => {
                    match self.send.focused {
                        SendField::Recipient => self.send.recipient.push(ch),
                        SendField::Amount => {
                            if ch.eq_ignore_ascii_case(&'m') {
                                self.fill_max_send_amount();
                            } else if ch.is_ascii_digit() || ch == '.' {
                                self.send.amount.push(ch);
                                self.send.is_max = false;
                            }
                        }
                        SendField::Memo => self.send.memo.push(ch),
                        _ => {}
                    }
                    return true;
                }
                KeyCode::Backspace => {
                    match self.send.focused {
                        SendField::Recipient => {
                            self.send.recipient.pop();
                        }
                        SendField::Amount => {
                            self.send.amount.pop();
                            self.send.is_max = false;
                        }
                        SendField::Memo => {
                            self.send.memo.pop();
                        }
                        _ => {}
                    }
                    return true;
                }
                _ => {}
            }
        }

        match key.code {
            KeyCode::Tab | KeyCode::Down => {
                self.send.focused = self.send.focused.next();
                true
            }
            KeyCode::BackTab | KeyCode::Up => {
                self.send.focused = self.send.focused.prev();
                true
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if self.send.focused == SendField::Priority => {
                self.send.priority = match self.send.priority {
                    FeePriority::Normal => FeePriority::Fast,
                    FeePriority::Fast => FeePriority::Normal,
                };
                true
            }
            KeyCode::Char('m' | 'M') if self.send.focused == SendField::Priority || self.send.focused == SendField::Submit => {
                self.fill_max_send_amount();
                true
            }
            KeyCode::Enter => {
                if self.send.focused == SendField::Submit {
                    self.submit_send_form();
                } else {
                    self.send.focused = self.send.focused.next();
                }
                true
            }
            _ => false,
        }
    }

    fn fill_max_send_amount(&mut self) {
        if let Some(asset) = self.selected_send_asset().cloned() {
            let formatted = self.format_send_balance(&asset);
            if formatted != "-" {
                self.send.amount = formatted;
                self.send.is_max = !asset.id.is_token();
            }
        }
    }

    fn submit_send_form(&mut self) {
        let Some(wallet) = self.active_wallet.clone() else {
            self.set_status("No active wallet", true);
            return;
        };
        let Some(asset) = self.selected_send_asset().cloned() else {
            self.set_status("No asset selected", true);
            return;
        };
        let recipient = self.send.recipient.trim().to_string();
        if !validate_address(&recipient, asset.chain()) {
            self.set_status(format!("Invalid {} recipient address", asset.chain()), true);
            return;
        }
        let amount_str = self.send.amount.trim();
        let value = match BigNumberFormatter::value_from_amount_exact(amount_str, asset.decimals) {
            Ok(value) if value > num_bigint::BigUint::from(0u32) => value,
            _ => {
                self.set_status("Enter a valid positive amount", true);
                return;
            }
        };

        let memo = Some(self.send.memo.trim().to_string()).filter(|text| !text.is_empty());
        let from_address = (!self.send.from_address.is_empty()).then(|| self.send.from_address.clone());
        let is_max = self.send.is_max;
        let priority = self.send.priority;
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        self.busy_label = Some(format!("Preparing {} transfer...", asset.symbol));

        tokio::spawn(async move {
            let result = network.prepare_transfer(&wallet, asset, from_address.as_deref(), &recipient, value, memo, is_max, priority).await;
            let _ = tx.send(BackgroundEvent::TransferPrepared(result));
        });
    }

    fn handle_history_key(&mut self, key: KeyEvent, symbol: String, return_chain_index: usize, chain: Chain, address: String) {
        let tx_len = self.visible_transactions().len();
        match key.code {
            KeyCode::Esc => {
                self.portfolio_screen = PortfolioScreen::AssetReceive { symbol, chain_index: return_chain_index };
            }
            KeyCode::Down | KeyCode::Char('j') if tx_len > 0 => {
                self.history_selected = (self.history_selected + 1).min(tx_len - 1);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.history_selected = self.history_selected.saturating_sub(1);
            }
            KeyCode::Char('r') => self.spawn_refresh_history_for(chain, address),
            KeyCode::Char('y') => {
                if let Some(tx) = self.visible_transactions().get(self.history_selected).copied() {
                    let text = self.network.explorer_tx_url(tx.asset_id.chain, tx.hash()).unwrap_or_else(|| tx.hash().to_string());
                    self.pending_osc52 = Some(osc52_sequence(&text));
                    self.set_status("Copied transaction explorer link via OSC 52", false);
                }
            }
            _ => {}
        }
    }

    fn handle_nodes_key(&mut self, key: KeyEvent) {
        if self.nodes.is_empty() {
            return;
        }
        match key.code {
            KeyCode::Tab | KeyCode::Left | KeyCode::Right => {
                self.node_focus_urls = !self.node_focus_urls;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.node_focus_urls {
                    if let Some(overview) = self.nodes.get(self.node_chain_index)
                        && !overview.available_nodes.is_empty()
                    {
                        self.node_url_index = (self.node_url_index + 1).min(overview.available_nodes.len() - 1);
                    }
                } else {
                    self.node_chain_index = (self.node_chain_index + 1).min(self.nodes.len() - 1);
                    self.node_url_index = 0;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.node_focus_urls {
                    self.node_url_index = self.node_url_index.saturating_sub(1);
                } else {
                    self.node_chain_index = self.node_chain_index.saturating_sub(1);
                    self.node_url_index = 0;
                }
            }
            KeyCode::Enter => {
                if let Some(overview) = self.nodes.get(self.node_chain_index)
                    && let Some(node) = overview.available_nodes.get(self.node_url_index)
                {
                    let chain = overview.chain;
                    let url = node.url.clone();
                    let network = self.network.clone();
                    let tx = self.event_tx.clone();
                    self.busy_label = Some(format!("Selecting {chain} RPC..."));
                    tokio::spawn(async move {
                        let res = network.select_node(chain, url.clone()).await.map(|()| format!("Selected {url} for {chain}"));
                        let _ = tx.send(BackgroundEvent::NodeUpdated(res));
                    });
                }
            }
            KeyCode::Char('t') => {
                if let Some(overview) = self.nodes.get(self.node_chain_index) {
                    let url = overview.available_nodes.get(self.node_url_index).map(|n| n.url.clone()).unwrap_or_else(|| overview.active_url.clone());
                    let chain = overview.chain;
                    let network = self.network.clone();
                    let tx = self.event_tx.clone();
                    self.busy_label = Some(format!("Testing {url}..."));
                    tokio::spawn(async move {
                        let res = network.check_node(chain, &url).await;
                        let _ = tx.send(BackgroundEvent::NodeChecked(res));
                    });
                }
            }
            KeyCode::Char('a') => {
                if let Some(overview) = self.nodes.get(self.node_chain_index) {
                    self.modal = Some(Modal::AddNode {
                        chain: overview.chain,
                        url: "https://".to_string(),
                        error: None,
                    });
                }
            }
            KeyCode::Char('d') => {
                if let Some(overview) = self.nodes.get(self.node_chain_index)
                    && let Some(node) = overview.available_nodes.get(self.node_url_index)
                {
                    let chain = overview.chain;
                    let url = node.url.clone();
                    let network = self.network.clone();
                    let tx = self.event_tx.clone();
                    tokio::spawn(async move {
                        let res = network.delete_node(chain, url.clone()).await.map(|()| format!("Removed {url}"));
                        let _ = tx.send(BackgroundEvent::NodeUpdated(res));
                    });
                }
            }
            _ => {}
        }
    }

    fn handle_wallets_key(&mut self, key: KeyEvent) {
        let len = self.wallets.len();
        match key.code {
            KeyCode::Down | KeyCode::Char('j') if len > 0 => {
                self.wallets_selected = (self.wallets_selected + 1).min(len - 1);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.wallets_selected = self.wallets_selected.saturating_sub(1);
            }
            KeyCode::Enter => {
                if let Some(wallet) = self.wallets.get(self.wallets_selected).cloned() {
                    if let Err(error) = self.store.set_current_wallet_id(wallet.id.clone()) {
                        self.set_status(error, true);
                    } else {
                        self.tab = Tab::Portfolio;
                        self.portfolio_screen = PortfolioScreen::Overview;
                        self.reload_active_wallet_data();
                        self.spawn_refresh_nodes();
                        if !self.wallet_service.is_unlocked() {
                            self.modal = Some(Modal::Unlock {
                                passphrase: Zeroizing::new(String::new()),
                                error: None,
                                pending_sign: None,
                            });
                        } else {
                            self.spawn_refresh_balances();
                        }
                        self.set_status(format!("Switched to {}", wallet.name), false);
                    }
                }
            }
            KeyCode::Char('n') => {
                self.onboarding = Some(OnboardingState::for_wallets(&self.wallets, OnboardingMode::Menu));
            }
            KeyCode::Char('i') => {
                self.onboarding = Some(OnboardingState::for_wallets(&self.wallets, OnboardingMode::ImportMnemonic));
            }
            KeyCode::Char('p') => {
                if !self.wallets.is_empty() {
                    self.modal = Some(Modal::ChangeLockPassword {
                        current: Zeroizing::new(String::new()),
                        new_password: Zeroizing::new(String::new()),
                        confirm_password: Zeroizing::new(String::new()),
                        focus: ChangePasswordField::Current,
                        error: None,
                    });
                }
            }
            KeyCode::Char('e') => {
                if let Some(wallet) = self.wallets.get(self.wallets_selected).cloned() {
                    self.modal = Some(Modal::ExportSecretPrompt {
                        wallet,
                        passphrase: Zeroizing::new(String::new()),
                        error: None,
                    });
                }
            }
            KeyCode::Char('x') => {
                if let Some(wallet) = self.wallets.get(self.wallets_selected).cloned() {
                    self.modal = Some(Modal::ConfirmDeleteWallet { wallet });
                }
            }
            _ => {}
        }
    }

    fn finish_onboarding_success(&mut self, state: &mut OnboardingState, status: String) {
        state.clear_secrets();
        self.tab = Tab::Portfolio;
        self.portfolio_screen = PortfolioScreen::Overview;
        self.reload_active_wallet_data();
        self.spawn_refresh_nodes();
        self.spawn_refresh_balances();
        self.set_status(status, false);
    }

    fn handle_onboarding_key(&mut self, key: KeyEvent) {
        let Some(mut state) = self.onboarding.take() else {
            return;
        };
        let can_cancel = !self.wallets.is_empty();
        let pw_req = self.lock_password_requirement();

        match state.mode {
            OnboardingMode::Menu => match key.code {
                KeyCode::Esc if can_cancel => {
                    state.clear_secrets();
                    return;
                }
                KeyCode::Down | KeyCode::Char('j') => state.menu_index = (state.menu_index + 1) % 3,
                KeyCode::Up | KeyCode::Char('k') => state.menu_index = (state.menu_index + 2) % 3,
                KeyCode::Char('w') => state.word_count_24 = !state.word_count_24,
                KeyCode::Enter => match state.menu_index {
                    0 => {
                        let count = if state.word_count_24 { 24 } else { 12 };
                        match self.wallet_service.generate_mnemonic(count) {
                            Ok(words) => {
                                state.generated_words = Some(words);
                                state.mode = OnboardingMode::CreateShowPhrase;
                                state.error = None;
                            }
                            Err(error) => state.error = Some(error),
                        }
                    }
                    1 => {
                        state.mode = OnboardingMode::ImportMnemonic;
                        state.error = None;
                    }
                    _ => {
                        state.mode = OnboardingMode::ImportPrivateKey;
                        state.error = None;
                    }
                },
                KeyCode::Char('q') if !can_cancel => {
                    self.should_quit = true;
                    state.clear_secrets();
                    return;
                }
                _ => {}
            },
            OnboardingMode::CreateShowPhrase => match key.code {
                KeyCode::Esc => {
                    state.generated_words = None;
                    state.mode = OnboardingMode::Menu;
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    state.mode = OnboardingMode::CreateConfirmPassphrase;
                    state.create_field = CreateSecretField::Bip39Passphrase;
                    state.error = None;
                }
                _ => {}
            },
            OnboardingMode::CreateConfirmPassphrase => match key.code {
                KeyCode::Esc => {
                    state.bip39_passphrase = Zeroizing::new(String::new());
                    state.passphrase = Zeroizing::new(String::new());
                    state.confirm_passphrase = Zeroizing::new(String::new());
                    state.mode = OnboardingMode::CreateShowPhrase;
                    state.error = None;
                }
                KeyCode::Tab | KeyCode::Down => {
                    state.create_field = match (pw_req, state.create_field) {
                        (LockPasswordRequirement::AlreadyUnlocked, _) => CreateSecretField::Bip39Passphrase,
                        (LockPasswordRequirement::VerifyExisting, CreateSecretField::Bip39Passphrase) => CreateSecretField::LockPassword,
                        (LockPasswordRequirement::VerifyExisting, _) => CreateSecretField::Bip39Passphrase,
                        (LockPasswordRequirement::CreateNew, CreateSecretField::Bip39Passphrase) => CreateSecretField::LockPassword,
                        (LockPasswordRequirement::CreateNew, CreateSecretField::LockPassword) => CreateSecretField::ConfirmLockPassword,
                        (LockPasswordRequirement::CreateNew, CreateSecretField::ConfirmLockPassword) => CreateSecretField::Bip39Passphrase,
                    };
                }
                KeyCode::BackTab | KeyCode::Up => {
                    state.create_field = match (pw_req, state.create_field) {
                        (LockPasswordRequirement::AlreadyUnlocked, _) => CreateSecretField::Bip39Passphrase,
                        (LockPasswordRequirement::VerifyExisting, CreateSecretField::Bip39Passphrase) => CreateSecretField::LockPassword,
                        (LockPasswordRequirement::VerifyExisting, _) => CreateSecretField::Bip39Passphrase,
                        (LockPasswordRequirement::CreateNew, CreateSecretField::Bip39Passphrase) => CreateSecretField::ConfirmLockPassword,
                        (LockPasswordRequirement::CreateNew, CreateSecretField::LockPassword) => CreateSecretField::Bip39Passphrase,
                        (LockPasswordRequirement::CreateNew, CreateSecretField::ConfirmLockPassword) => CreateSecretField::LockPassword,
                    };
                }
                KeyCode::Backspace => match state.create_field {
                    CreateSecretField::Bip39Passphrase => {
                        state.bip39_passphrase.pop();
                    }
                    CreateSecretField::LockPassword if pw_req != LockPasswordRequirement::AlreadyUnlocked => {
                        state.passphrase.pop();
                    }
                    CreateSecretField::ConfirmLockPassword if pw_req == LockPasswordRequirement::CreateNew => {
                        state.confirm_passphrase.pop();
                    }
                    _ => {}
                },
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => match state.create_field {
                    CreateSecretField::Bip39Passphrase => state.bip39_passphrase.push(ch),
                    CreateSecretField::LockPassword if pw_req != LockPasswordRequirement::AlreadyUnlocked => state.passphrase.push(ch),
                    CreateSecretField::ConfirmLockPassword if pw_req == LockPasswordRequirement::CreateNew => state.confirm_passphrase.push(ch),
                    _ => {}
                },
                KeyCode::Enter => {
                    let ready = match pw_req {
                        LockPasswordRequirement::AlreadyUnlocked => true,
                        LockPasswordRequirement::VerifyExisting => state.create_field == CreateSecretField::LockPassword,
                        LockPasswordRequirement::CreateNew => state.create_field == CreateSecretField::ConfirmLockPassword,
                    };
                    if !ready {
                        state.create_field = match (pw_req, state.create_field) {
                            (LockPasswordRequirement::VerifyExisting, _) => CreateSecretField::LockPassword,
                            (LockPasswordRequirement::CreateNew, CreateSecretField::Bip39Passphrase) => CreateSecretField::LockPassword,
                            _ => CreateSecretField::ConfirmLockPassword,
                        };
                    } else if let Err(error) = validate_onboarding_lock_password(pw_req, &state.passphrase, &state.confirm_passphrase) {
                        state.error = Some(error);
                    } else if let Some(words) = state.generated_words.take() {
                        let name = state.name.clone();
                        let bip39 = std::mem::replace(&mut state.bip39_passphrase, Zeroizing::new(String::new()));
                        let lock_pw = take_onboarding_lock_password(pw_req, &mut state.passphrase);
                        match self.wallet_service.create_wallet(name, words, bip39, lock_pw) {
                            Ok(wallet) => {
                                self.finish_onboarding_success(&mut state, format!("Created wallet '{}'", wallet.name));
                                return;
                            }
                            Err(error) => state.error = Some(error),
                        }
                    }
                }
                _ => {}
            },
            OnboardingMode::ImportMnemonic => match key.code {
                KeyCode::Esc => {
                    state.clear_secrets();
                    if can_cancel {
                        return;
                    }
                    state.mode = OnboardingMode::Menu;
                }
                KeyCode::Tab | KeyCode::Down => {
                    state.mnemonic_field = next_mnemonic_field(state.mnemonic_field, state.multicoin, pw_req);
                }
                KeyCode::BackTab | KeyCode::Up => {
                    state.mnemonic_field = prev_mnemonic_field(state.mnemonic_field, state.multicoin, pw_req);
                }
                KeyCode::Left if state.mnemonic_field == ImportMnemonicField::Kind => state.multicoin = !state.multicoin,
                KeyCode::Right | KeyCode::Char(' ') if state.mnemonic_field == ImportMnemonicField::Kind => state.multicoin = !state.multicoin,
                KeyCode::Left if state.mnemonic_field == ImportMnemonicField::Chain => {
                    let all = Chain::all();
                    state.chain_index = (state.chain_index + all.len() - 1) % all.len();
                }
                KeyCode::Right | KeyCode::Char(' ') if state.mnemonic_field == ImportMnemonicField::Chain => {
                    let all = Chain::all();
                    state.chain_index = (state.chain_index + 1) % all.len();
                }
                KeyCode::Backspace => match state.mnemonic_field {
                    ImportMnemonicField::Name => {
                        state.name.pop();
                    }
                    ImportMnemonicField::Phrase => {
                        state.phrase_input.pop();
                    }
                    ImportMnemonicField::Bip39Passphrase => {
                        state.bip39_passphrase.pop();
                    }
                    ImportMnemonicField::Passphrase if pw_req != LockPasswordRequirement::AlreadyUnlocked => {
                        state.passphrase.pop();
                    }
                    ImportMnemonicField::ConfirmPassphrase if pw_req == LockPasswordRequirement::CreateNew => {
                        state.confirm_passphrase.pop();
                    }
                    _ => {}
                },
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => match state.mnemonic_field {
                    ImportMnemonicField::Name => state.name.push(ch),
                    ImportMnemonicField::Phrase => state.phrase_input.push(ch),
                    ImportMnemonicField::Bip39Passphrase => state.bip39_passphrase.push(ch),
                    ImportMnemonicField::Passphrase if pw_req != LockPasswordRequirement::AlreadyUnlocked => state.passphrase.push(ch),
                    ImportMnemonicField::ConfirmPassphrase if pw_req == LockPasswordRequirement::CreateNew => state.confirm_passphrase.push(ch),
                    _ => {}
                },
                KeyCode::Enter => {
                    let submit_field = match pw_req {
                        LockPasswordRequirement::AlreadyUnlocked => ImportMnemonicField::Bip39Passphrase,
                        LockPasswordRequirement::VerifyExisting => ImportMnemonicField::Passphrase,
                        LockPasswordRequirement::CreateNew => ImportMnemonicField::ConfirmPassphrase,
                    };
                    let ready = state.mnemonic_field == submit_field || (pw_req == LockPasswordRequirement::AlreadyUnlocked && state.mnemonic_field == ImportMnemonicField::Phrase);
                    if !ready {
                        state.mnemonic_field = submit_field;
                    } else if let Err(error) = validate_onboarding_lock_password(pw_req, &state.passphrase, &state.confirm_passphrase) {
                        state.error = Some(error);
                    } else {
                        let words = Zeroizing::new(state.phrase_input.split_whitespace().map(str::to_string).collect::<Vec<_>>());
                        let bip39_passphrase = std::mem::replace(&mut state.bip39_passphrase, Zeroizing::new(String::new()));
                        let import = if state.multicoin {
                            WalletImportKind::MulticoinPhrase { words, bip39_passphrase }
                        } else {
                            let chain = Chain::all()[state.chain_index];
                            WalletImportKind::SinglePhrase { words, chain, bip39_passphrase }
                        };
                        let lock_pw = take_onboarding_lock_password(pw_req, &mut state.passphrase);
                        match self.wallet_service.import_wallet(state.name.clone(), import, lock_pw) {
                            Ok(wallet) => {
                                self.finish_onboarding_success(&mut state, format!("Imported wallet '{}'", wallet.name));
                                return;
                            }
                            Err(error) => state.error = Some(error),
                        }
                    }
                }
                _ => {}
            },
            OnboardingMode::ImportPrivateKey => match key.code {
                KeyCode::Esc => {
                    state.clear_secrets();
                    if can_cancel {
                        return;
                    }
                    state.mode = OnboardingMode::Menu;
                }
                KeyCode::Tab | KeyCode::Down => {
                    state.key_field = next_key_field(state.key_field, pw_req);
                }
                KeyCode::BackTab | KeyCode::Up => {
                    state.key_field = prev_key_field(state.key_field, pw_req);
                }
                KeyCode::Left if state.key_field == ImportKeyField::Chain => {
                    let all = Chain::all();
                    state.chain_index = (state.chain_index + all.len() - 1) % all.len();
                }
                KeyCode::Right | KeyCode::Char(' ') if state.key_field == ImportKeyField::Chain => {
                    let all = Chain::all();
                    state.chain_index = (state.chain_index + 1) % all.len();
                }
                KeyCode::Backspace => match state.key_field {
                    ImportKeyField::Name => {
                        state.name.pop();
                    }
                    ImportKeyField::PrivateKey => {
                        state.key_input.pop();
                    }
                    ImportKeyField::Passphrase if pw_req != LockPasswordRequirement::AlreadyUnlocked => {
                        state.passphrase.pop();
                    }
                    ImportKeyField::ConfirmPassphrase if pw_req == LockPasswordRequirement::CreateNew => {
                        state.confirm_passphrase.pop();
                    }
                    _ => {}
                },
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => match state.key_field {
                    ImportKeyField::Name => state.name.push(ch),
                    ImportKeyField::PrivateKey => state.key_input.push(ch),
                    ImportKeyField::Passphrase if pw_req != LockPasswordRequirement::AlreadyUnlocked => state.passphrase.push(ch),
                    ImportKeyField::ConfirmPassphrase if pw_req == LockPasswordRequirement::CreateNew => state.confirm_passphrase.push(ch),
                    _ => {}
                },
                KeyCode::Enter => {
                    let submit_field = match pw_req {
                        LockPasswordRequirement::AlreadyUnlocked => ImportKeyField::PrivateKey,
                        LockPasswordRequirement::VerifyExisting => ImportKeyField::Passphrase,
                        LockPasswordRequirement::CreateNew => ImportKeyField::ConfirmPassphrase,
                    };
                    if state.key_field != submit_field {
                        state.key_field = submit_field;
                    } else if let Err(error) = validate_onboarding_lock_password(pw_req, &state.passphrase, &state.confirm_passphrase) {
                        state.error = Some(error);
                    } else {
                        let chain = Chain::all()[state.chain_index];
                        let key_value = std::mem::replace(&mut state.key_input, Zeroizing::new(String::new()));
                        let lock_pw = take_onboarding_lock_password(pw_req, &mut state.passphrase);
                        let import = WalletImportKind::PrivateKey { value: key_value, chain };
                        match self.wallet_service.import_wallet(state.name.clone(), import, lock_pw) {
                            Ok(wallet) => {
                                self.finish_onboarding_success(&mut state, format!("Imported '{}' ({})", wallet.name, chain));
                                return;
                            }
                            Err(error) => state.error = Some(error),
                        }
                    }
                }
                _ => {}
            },
        }

        self.onboarding = Some(state);
    }

    fn handle_modal_key(&mut self, key: KeyEvent) {
        let Some(mut modal) = self.modal.take() else {
            return;
        };

        match &mut modal {
            Modal::Help => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') | KeyCode::Char('q') => return,
                _ => {}
            },
            Modal::Unlock { passphrase, error, pending_sign } => match key.code {
                KeyCode::Esc => {
                    *passphrase = Zeroizing::new(String::new());
                    return;
                }
                KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    *passphrase = Zeroizing::new(String::new());
                    self.modal = Some(Modal::ConfirmResetApp { confirmation: String::new(), error: None });
                    return;
                }
                KeyCode::Backspace => {
                    passphrase.pop();
                }
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {
                    passphrase.push(ch);
                }
                KeyCode::Enter => {
                    let attempt = std::mem::replace(passphrase, Zeroizing::new(String::new()));
                    match self.wallet_service.unlock(attempt) {
                        Ok(()) => {
                            self.set_status("Wallet unlocked", false);
                            if let Some(prepared) = pending_sign.take() {
                                self.sign_and_broadcast(prepared);
                            } else {
                                self.spawn_refresh_balances();
                            }
                            return;
                        }
                        Err(err) => {
                            *error = Some(err);
                        }
                    }
                }
                _ => {}
            },
            Modal::ConfirmSend { prepared } => match key.code {
                KeyCode::Esc | KeyCode::Char('n') => {
                    self.set_status("Transfer cancelled", false);
                    return;
                }
                KeyCode::Enter | KeyCode::Char('y') => {
                    let prepared = prepared.clone();
                    if self.wallet_service.is_unlocked() {
                        self.sign_and_broadcast(prepared);
                        return;
                    }
                    self.modal = Some(Modal::Unlock {
                        passphrase: Zeroizing::new(String::new()),
                        error: Some("Unlock wallet to sign transaction".to_string()),
                        pending_sign: Some(prepared),
                    });
                    return;
                }
                _ => {}
            },
            Modal::SendResult { explorer_url, hashes, .. } => match key.code {
                KeyCode::Esc | KeyCode::Enter => return,
                KeyCode::Char('y') => {
                    if let Some(text) = explorer_url.clone().or_else(|| hashes.first().cloned()) {
                        self.pending_osc52 = Some(osc52_sequence(&text));
                        self.set_status("Copied explorer link / tx hash via OSC 52", false);
                    }
                }
                _ => {}
            },
            Modal::ManageChains { filter, filtering, selected } => {
                let chains = self.manage_chains_list(filter);
                if *filtering {
                    match key.code {
                        KeyCode::Esc | KeyCode::Enter => *filtering = false,
                        KeyCode::Backspace => {
                            filter.pop();
                            *selected = 0;
                        }
                        KeyCode::Char(ch) => {
                            filter.push(ch);
                            *selected = 0;
                        }
                        _ => {}
                    }
                } else {
                    match key.code {
                        KeyCode::Esc => return,
                        KeyCode::Char('/') => *filtering = true,
                        KeyCode::Down | KeyCode::Char('j') if !chains.is_empty() => {
                            *selected = (*selected + 1).min(chains.len() - 1);
                        }
                        KeyCode::Up | KeyCode::Char('k') => {
                            *selected = selected.saturating_sub(1);
                        }
                        KeyCode::Enter | KeyCode::Char(' ') => {
                            if let Some(&chain) = chains.get(*selected)
                                && let Some(wallet) = self.active_wallet.clone()
                            {
                                let enabling = wallet.account(chain).is_none();
                                let res = if enabling {
                                    self.wallet_service.enable_chain(&wallet, chain)
                                } else {
                                    self.wallet_service.disable_chain(&wallet, chain)
                                };
                                match res {
                                    Ok(_) => {
                                        self.reload_active_wallet_data();
                                        self.spawn_refresh_nodes();
                                        if enabling {
                                            self.spawn_refresh_balances();
                                        }
                                    }
                                    Err(err) => self.set_status(err, true),
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Modal::AddToken {
                chain_index,
                token_address,
                focus_address,
                error,
            } => {
                let token_chains = self.token_capable_chains();
                if token_chains.is_empty() {
                    self.set_status("No token-capable chains enabled", true);
                    return;
                }
                *chain_index = (*chain_index).min(token_chains.len() - 1);
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Tab | KeyCode::Up | KeyCode::Down => *focus_address = !*focus_address,
                    KeyCode::Left if !*focus_address => {
                        *chain_index = (*chain_index + token_chains.len() - 1) % token_chains.len();
                    }
                    KeyCode::Right | KeyCode::Char(' ') if !*focus_address => {
                        *chain_index = (*chain_index + 1) % token_chains.len();
                    }
                    KeyCode::Backspace if *focus_address => {
                        token_address.pop();
                    }
                    KeyCode::Char(ch) if *focus_address && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT) => {
                        token_address.push(ch);
                    }
                    KeyCode::Enter => {
                        if !*focus_address {
                            *focus_address = true;
                        } else if let Some(wallet) = &self.active_wallet {
                            let chain = token_chains[*chain_index];
                            let addr = token_address.trim().to_string();
                            if addr.is_empty() {
                                *error = Some("Enter a token contract or mint address".to_string());
                            } else {
                                let network = self.network.clone();
                                let tx = self.event_tx.clone();
                                let wallet_id = wallet.id.clone();
                                self.busy_label = Some(format!("Looking up {chain} token..."));
                                tokio::spawn(async move {
                                    let result = network.fetch_token_data(chain, addr).await;
                                    let _ = tx.send(BackgroundEvent::TokenAdded { wallet_id, result });
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            Modal::AddNode { chain, url, error } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Backspace => {
                    url.pop();
                }
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {
                    url.push(ch);
                }
                KeyCode::Enter => {
                    let candidate = url.trim().to_string();
                    if gemstone::services::node::rules::node_url(&candidate).is_none() {
                        *error = Some("Must be a valid https:// URL".to_string());
                    } else {
                        let chain = *chain;
                        let network = self.network.clone();
                        let tx = self.event_tx.clone();
                        tokio::spawn(async move {
                            let res = network.select_node(chain, candidate.clone()).await.map(|()| format!("Added & selected {candidate}"));
                            let _ = tx.send(BackgroundEvent::NodeUpdated(res));
                        });
                        return;
                    }
                }
                _ => {}
            },
            Modal::ExportSecretPrompt { wallet, passphrase, error } => match key.code {
                KeyCode::Esc => {
                    *passphrase = Zeroizing::new(String::new());
                    return;
                }
                KeyCode::Backspace => {
                    passphrase.pop();
                }
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {
                    passphrase.push(ch);
                }
                KeyCode::Enter => {
                    let attempt = std::mem::replace(passphrase, Zeroizing::new(String::new()));
                    match self.wallet_service.export_secret(wallet, attempt) {
                        Ok(exported) => {
                            self.modal = Some(Modal::ExportSecretReveal {
                                wallet_name: wallet.name.clone(),
                                secret: exported.secret,
                                bip39_passphrase: exported.bip39_passphrase,
                            });
                            return;
                        }
                        Err(err) => *error = Some(err),
                    }
                }
                _ => {}
            },
            Modal::ExportSecretReveal { secret, bip39_passphrase, .. } => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {
                    *secret = Zeroizing::new(String::new());
                    *bip39_passphrase = None;
                    return;
                }
                _ => {}
            },
            Modal::ConfirmDeleteWallet { wallet } => match key.code {
                KeyCode::Esc | KeyCode::Char('n') => return,
                KeyCode::Enter | KeyCode::Char('y') => {
                    let name = wallet.name.clone();
                    match self.wallet_service.delete_wallet(wallet) {
                        Ok(()) => {
                            self.reload_active_wallet_data();
                            if self.wallets.is_empty() {
                                self.onboarding = Some(OnboardingState::default());
                            }
                            self.set_status(format!("Deleted wallet '{name}'"), false);
                        }
                        Err(err) => self.set_status(err, true),
                    }
                    return;
                }
                _ => {}
            },
            Modal::ChangeLockPassword {
                current,
                new_password,
                confirm_password,
                focus,
                error,
            } => match key.code {
                KeyCode::Esc => {
                    *current = Zeroizing::new(String::new());
                    *new_password = Zeroizing::new(String::new());
                    *confirm_password = Zeroizing::new(String::new());
                    return;
                }
                KeyCode::Tab | KeyCode::Down => {
                    *focus = match focus {
                        ChangePasswordField::Current => ChangePasswordField::New,
                        ChangePasswordField::New => ChangePasswordField::Confirm,
                        ChangePasswordField::Confirm => ChangePasswordField::Current,
                    };
                }
                KeyCode::BackTab | KeyCode::Up => {
                    *focus = match focus {
                        ChangePasswordField::Current => ChangePasswordField::Confirm,
                        ChangePasswordField::New => ChangePasswordField::Current,
                        ChangePasswordField::Confirm => ChangePasswordField::New,
                    };
                }
                KeyCode::Backspace => match focus {
                    ChangePasswordField::Current => {
                        current.pop();
                    }
                    ChangePasswordField::New => {
                        new_password.pop();
                    }
                    ChangePasswordField::Confirm => {
                        confirm_password.pop();
                    }
                },
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => match focus {
                    ChangePasswordField::Current => current.push(ch),
                    ChangePasswordField::New => new_password.push(ch),
                    ChangePasswordField::Confirm => confirm_password.push(ch),
                },
                KeyCode::Enter => {
                    if *focus != ChangePasswordField::Confirm {
                        *focus = match focus {
                            ChangePasswordField::Current => ChangePasswordField::New,
                            ChangePasswordField::New | ChangePasswordField::Confirm => ChangePasswordField::Confirm,
                        };
                    } else if let Err(err) = validate_new_passphrase(new_password, confirm_password) {
                        *error = Some(err);
                    } else {
                        let cur = std::mem::replace(current, Zeroizing::new(String::new()));
                        let next = std::mem::replace(new_password, Zeroizing::new(String::new()));
                        *confirm_password = Zeroizing::new(String::new());
                        match self.wallet_service.change_lock_password(cur, next) {
                            Ok(()) => {
                                self.set_status("Global lock password updated across all wallets", false);
                                return;
                            }
                            Err(err) => *error = Some(err),
                        }
                    }
                }
                _ => {}
            },
            Modal::ConfirmResetApp { confirmation, error } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Backspace => {
                    confirmation.pop();
                }
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {
                    confirmation.push(ch);
                }
                KeyCode::Enter => {
                    if confirmation.trim() != "RESET" {
                        *error = Some("Type RESET in all caps to confirm".to_string());
                    } else {
                        match self.wallet_service.reset_all_data() {
                            Ok(()) => {
                                self.reload_active_wallet_data();
                                self.onboarding = Some(OnboardingState::default());
                                self.set_status("Local keystore reset. Re-import using your recovery phrase.", false);
                                return;
                            }
                            Err(err) => *error = Some(err),
                        }
                    }
                }
                _ => {}
            },
        }

        self.modal = Some(modal);
    }

    pub fn token_capable_chains(&self) -> Vec<Chain> {
        self.ordered_wallet_chains().into_iter().filter(|chain| chain.default_asset_type().is_some()).collect()
    }

    fn sign_and_broadcast(&mut self, prepared: PreparedTransfer) {
        let Some(wallet) = self.active_wallet.clone() else {
            self.set_status("No active wallet", true);
            return;
        };
        let payloads = match self.wallet_service.sign_transaction(&wallet, prepared.chain, prepared.signer_input()) {
            Ok(payloads) => payloads,
            Err(error) => {
                self.set_status(error, true);
                return;
            }
        };

        let network = self.network.clone();
        let tx = self.event_tx.clone();
        let wallet_id = wallet.id;
        self.busy_label = Some(format!("Broadcasting {} transaction...", prepared.chain));

        tokio::spawn(async move {
            let result = network.broadcast_transactions(prepared.chain, payloads).await;
            let _ = tx.send(BackgroundEvent::TransferBroadcast { wallet_id, prepared, result });
        });
    }

    pub fn spawn_refresh_balances(&mut self) {
        let Some(wallet) = self.active_wallet.clone() else {
            return;
        };
        let assets = self.assets.clone();
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        self.busy_label = Some("Refreshing balances & prices...".to_string());

        tokio::spawn(async move {
            let ((balances, discovered_accounts, errors), prices) = tokio::join!(network.fetch_balances(&wallet, &assets), network.fetch_prices(&assets));
            let _ = tx.send(BackgroundEvent::BalancesLoaded {
                wallet_id: wallet.id,
                balances,
                discovered_accounts,
                prices,
                errors,
            });
        });
    }

    pub fn spawn_refresh_prices(&self) {
        let assets = self.assets.clone();
        if assets.is_empty() {
            return;
        }
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let prices = network.fetch_prices(&assets).await;
            let _ = tx.send(BackgroundEvent::PricesLoaded(prices));
        });
    }

    pub fn spawn_refresh_history_for(&mut self, chain: Chain, address: String) {
        let Some(wallet) = self.active_wallet.clone() else {
            return;
        };
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        self.busy_label = Some(format!("Fetching {chain} transactions..."));

        tokio::spawn(async move {
            let result = network.fetch_transactions(chain, address).await;
            let _ = tx.send(BackgroundEvent::TransactionsLoaded { wallet_id: wallet.id, chain, result });
        });
    }

    pub fn spawn_refresh_nodes(&self) {
        let ordered = self.ordered_wallet_chains();
        let chains: Vec<Chain> = if ordered.is_empty() { vec![Chain::Bitcoin, Chain::Ethereum, Chain::Solana] } else { ordered };
        let network = self.network.clone();
        let tx = self.event_tx.clone();

        tokio::spawn(async move {
            let list = network.list_nodes(&chains).await;
            let _ = tx.send(BackgroundEvent::NodesLoaded(list));
        });
    }
}

fn validate_onboarding_lock_password(req: LockPasswordRequirement, passphrase: &Zeroizing<String>, confirm: &Zeroizing<String>) -> Result<(), String> {
    match req {
        LockPasswordRequirement::AlreadyUnlocked => Ok(()),
        LockPasswordRequirement::VerifyExisting => {
            if passphrase.is_empty() {
                return Err("Enter your existing lock password".to_string());
            }
            Ok(())
        }
        LockPasswordRequirement::CreateNew => validate_new_passphrase(passphrase, confirm),
    }
}

fn take_onboarding_lock_password(req: LockPasswordRequirement, passphrase: &mut Zeroizing<String>) -> Option<Zeroizing<String>> {
    match req {
        LockPasswordRequirement::AlreadyUnlocked => None,
        LockPasswordRequirement::CreateNew | LockPasswordRequirement::VerifyExisting => Some(std::mem::replace(passphrase, Zeroizing::new(String::new()))),
    }
}

fn next_mnemonic_field(field: ImportMnemonicField, multicoin: bool, pw_req: LockPasswordRequirement) -> ImportMnemonicField {
    match field {
        ImportMnemonicField::Name => ImportMnemonicField::Kind,
        ImportMnemonicField::Kind => {
            if multicoin {
                ImportMnemonicField::Phrase
            } else {
                ImportMnemonicField::Chain
            }
        }
        ImportMnemonicField::Chain => ImportMnemonicField::Phrase,
        ImportMnemonicField::Phrase => ImportMnemonicField::Bip39Passphrase,
        ImportMnemonicField::Bip39Passphrase => match pw_req {
            LockPasswordRequirement::AlreadyUnlocked => ImportMnemonicField::Name,
            LockPasswordRequirement::VerifyExisting | LockPasswordRequirement::CreateNew => ImportMnemonicField::Passphrase,
        },
        ImportMnemonicField::Passphrase => match pw_req {
            LockPasswordRequirement::CreateNew => ImportMnemonicField::ConfirmPassphrase,
            LockPasswordRequirement::VerifyExisting | LockPasswordRequirement::AlreadyUnlocked => ImportMnemonicField::Name,
        },
        ImportMnemonicField::ConfirmPassphrase => ImportMnemonicField::Name,
    }
}

fn prev_mnemonic_field(field: ImportMnemonicField, multicoin: bool, pw_req: LockPasswordRequirement) -> ImportMnemonicField {
    match field {
        ImportMnemonicField::Name => match pw_req {
            LockPasswordRequirement::AlreadyUnlocked => ImportMnemonicField::Bip39Passphrase,
            LockPasswordRequirement::VerifyExisting => ImportMnemonicField::Passphrase,
            LockPasswordRequirement::CreateNew => ImportMnemonicField::ConfirmPassphrase,
        },
        ImportMnemonicField::Kind => ImportMnemonicField::Name,
        ImportMnemonicField::Chain => ImportMnemonicField::Kind,
        ImportMnemonicField::Phrase => {
            if multicoin {
                ImportMnemonicField::Kind
            } else {
                ImportMnemonicField::Chain
            }
        }
        ImportMnemonicField::Bip39Passphrase => ImportMnemonicField::Phrase,
        ImportMnemonicField::Passphrase => ImportMnemonicField::Bip39Passphrase,
        ImportMnemonicField::ConfirmPassphrase => ImportMnemonicField::Passphrase,
    }
}

fn next_key_field(field: ImportKeyField, pw_req: LockPasswordRequirement) -> ImportKeyField {
    match field {
        ImportKeyField::Name => ImportKeyField::Chain,
        ImportKeyField::Chain => ImportKeyField::PrivateKey,
        ImportKeyField::PrivateKey => match pw_req {
            LockPasswordRequirement::AlreadyUnlocked => ImportKeyField::Name,
            LockPasswordRequirement::VerifyExisting | LockPasswordRequirement::CreateNew => ImportKeyField::Passphrase,
        },
        ImportKeyField::Passphrase => match pw_req {
            LockPasswordRequirement::CreateNew => ImportKeyField::ConfirmPassphrase,
            LockPasswordRequirement::VerifyExisting | LockPasswordRequirement::AlreadyUnlocked => ImportKeyField::Name,
        },
        ImportKeyField::ConfirmPassphrase => ImportKeyField::Name,
    }
}

fn prev_key_field(field: ImportKeyField, pw_req: LockPasswordRequirement) -> ImportKeyField {
    match field {
        ImportKeyField::Name => match pw_req {
            LockPasswordRequirement::AlreadyUnlocked => ImportKeyField::PrivateKey,
            LockPasswordRequirement::VerifyExisting => ImportKeyField::Passphrase,
            LockPasswordRequirement::CreateNew => ImportKeyField::ConfirmPassphrase,
        },
        ImportKeyField::Chain => ImportKeyField::Name,
        ImportKeyField::PrivateKey => ImportKeyField::Chain,
        ImportKeyField::Passphrase => ImportKeyField::PrivateKey,
        ImportKeyField::ConfirmPassphrase => ImportKeyField::Passphrase,
    }
}

fn validate_new_passphrase(passphrase: &Zeroizing<String>, confirm: &Zeroizing<String>) -> Result<(), String> {
    if passphrase.len() < 6 {
        return Err("Lock password must be at least 6 characters".to_string());
    }
    if passphrase != confirm {
        return Err("Lock passwords do not match".to_string());
    }
    Ok(())
}

fn compare_usd_desc(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(av), Some(bv)) => bv.total_cmp(&av),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

pub fn asset_usd_value(asset: &Asset, balance: Option<&AssetBalance>, price: Option<&Price>) -> Option<f64> {
    let price = price?;
    if !price.price.is_finite() || price.price <= 0.0 {
        return None;
    }
    let qty = match balance {
        Some(balance) => BigNumberFormatter::f64_value(&balance.balance.available, asset.decimals),
        None => 0.0,
    };
    Some(qty * price.price)
}

pub fn asset_24h_pnl_usd(usd_value: f64, pct_24h: f64) -> f64 {
    let divisor = 100.0 + pct_24h;
    if !usd_value.is_finite() || !pct_24h.is_finite() || divisor <= 0.0 {
        return 0.0;
    }
    usd_value * (pct_24h / divisor)
}

pub fn portfolio_totals(groups: &[PortfolioGroup], prices: &HashMap<String, Price>) -> Option<(f64, f64)> {
    let mut total_usd = 0.0;
    let mut total_pnl = 0.0;
    let mut has_any_price = false;

    for group in groups {
        for holding in &group.holdings {
            if let Some(usd_value) = holding.usd_value {
                has_any_price = true;
                total_usd += usd_value;
                if let Some(price) = prices.get(&holding.asset.id.to_string()) {
                    total_pnl += asset_24h_pnl_usd(usd_value, price.price_change_percentage_24h);
                }
            }
        }
    }

    has_any_price.then_some((total_usd, total_pnl))
}

pub fn filtered_chains(filter: &str) -> Vec<Chain> {
    let query = filter.trim().to_lowercase();
    Chain::all()
        .into_iter()
        .filter(|chain| {
            if query.is_empty() {
                return true;
            }
            chain.as_ref().to_lowercase().contains(&query) || ChainAsset::from_chain(*chain).network_name.to_lowercase().contains(&query)
        })
        .collect()
}

pub fn enabled_chain_set(wallet: Option<&Wallet>) -> HashSet<Chain> {
    wallet.map(|w| w.accounts.iter().map(|account| account.chain).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_app(name: &str) -> (App, std::path::PathBuf) {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_app_{name}_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let app = App::new(store, wallet_service, network, tx);
        (app, dir)
    }

    #[tokio::test]
    async fn test_fresh_app_starts_in_onboarding() {
        let (mut app, dir) = test_app("fresh");
        assert!(app.onboarding.is_some());
        assert_eq!(app.tab, Tab::Portfolio);

        app.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        assert!(app.should_quit);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_filtered_chains_matches_name_and_symbol() {
        let btc = filtered_chains("bitcoin");
        assert!(btc.contains(&Chain::Bitcoin));
        assert!(!btc.contains(&Chain::Ethereum));
    }

    #[tokio::test]
    async fn test_onboarding_create_lock_unlock_and_paste() {
        let (mut app, dir) = test_app("flow");
        assert!(app.onboarding.is_some());

        // Enter Create Show Phrase -> Enter Confirm Passphrase
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::CreateShowPhrase);

        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::CreateConfirmPassphrase);

        // Tab past optional BIP-39 Passphrase to Lock Password, test short password rejection
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_paste("abc");
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_paste("abc");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.onboarding.as_ref().unwrap().error.is_some());

        // Clear and set valid matching lock password (plus optional BIP-39 passphrase)
        for _ in 0..3 {
            app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        }
        app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE));
        for _ in 0..3 {
            app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        }
        app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE));
        app.handle_paste("my-25th-word");
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_paste("secret123");
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_paste("secret123");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert!(app.onboarding.is_none());
        assert!(app.wallet_service.is_unlocked());
        assert_eq!(app.wallets.len(), 1);

        // Lock via Shift+L -> Unlock modal appears -> wrong password fails -> right password unlocks
        app.handle_key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT));
        assert!(!app.wallet_service.is_unlocked());
        assert!(matches!(app.modal, Some(Modal::Unlock { .. })));

        app.handle_paste("wrongpass");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!app.wallet_service.is_unlocked());

        app.handle_paste("secret123");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.wallet_service.is_unlocked());
        assert!(app.modal.is_none());

        // Enter selected Portfolio asset -> Receive page -> Enter chain -> Send page (focus starts on Recipient)
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(app.portfolio_screen, PortfolioScreen::AssetReceive { .. }));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.is_in_send_view());
        assert_eq!(app.send.focused, SendField::Recipient);
        app.handle_paste("0x5615e8ab93b9d695b6d4d6545f7792aa59e1069a");
        assert_eq!(app.send.recipient, "0x5615e8ab93b9d695b6d4d6545f7792aa59e1069a");
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_paste("1.25abc");
        assert_eq!(app.send.amount, "1.25");

        // Tab out of text input to Priority, then switch to Wallets tab (3) and create second wallet while unlocked
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE));
        assert_eq!(app.tab, Tab::Wallets);
        app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().name, "Wallet2");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.onboarding.is_none());
        assert_eq!(app.wallets.len(), 2);
        assert!(app.wallet_service.is_unlocked());
        assert_eq!(app.tab, Tab::Portfolio);
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);

        // Switching to Wallets tab and importing a third wallet also returns automatically to Portfolio
        app.handle_key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE));
        assert_eq!(app.tab, Tab::Wallets);
        app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let imported_words = app.wallet_service.generate_mnemonic(12).unwrap().join(" ");
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_paste(&imported_words);
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.onboarding.is_none());
        assert_eq!(app.wallets.len(), 3);
        assert_eq!(app.tab, Tab::Portfolio);
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);

        // Switching wallets while unlocked keeps session unlocked and returns to Portfolio
        app.handle_key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE));
        assert_eq!(app.tab, Tab::Wallets);
        app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.tab, Tab::Portfolio);
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);
        assert!(app.wallet_service.is_unlocked());
        assert!(app.modal.is_none());

        // Lock -> Forgot password Ctrl+R -> typing RESET clears all local wallets
        app.handle_key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT));
        app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert!(matches!(app.modal, Some(Modal::ConfirmResetApp { .. })));
        app.handle_paste("RESET");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.modal.is_none());
        assert!(app.onboarding.is_some());
        assert!(app.wallets.is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_portfolio_usd_and_pnl_math() {
        let eth = Asset::from_chain(Chain::Ethereum);
        let bal = AssetBalance::new(eth.id.clone(), 2_000_000_000_000_000_000u128.into());
        let price = Price::new(1100.0, 10.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko);

        let usd = asset_usd_value(&eth, Some(&bal), Some(&price)).unwrap();
        assert!((usd - 2200.0).abs() < 1e-6);

        let pnl = asset_24h_pnl_usd(usd, price.price_change_percentage_24h);
        assert!((pnl - 200.0).abs() < 1e-6);
    }

    #[tokio::test]
    async fn test_assets_and_chains_sorted_by_usd_balance_desc() {
        let (mut app, dir) = test_app("sort_usd");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;

        // Put larger USD balance on Solana ($1000) than Ethereum ($200) and Bitcoin ($0 with price)
        let sol_bal = AssetBalance::new(Chain::Solana.as_asset_id(), 10_000_000_000u64.into());
        let eth_bal = AssetBalance::new(Chain::Ethereum.as_asset_id(), 100_000_000_000_000_000u128.into());
        let btc_bal = AssetBalance::new(Chain::Bitcoin.as_asset_id(), 0u32.into());
        app.store.save_balances(&wallet.id, vec![btc_bal, eth_bal, sol_bal]).unwrap();

        let mut prices = HashMap::new();
        prices.insert(Chain::Solana.as_asset_id().to_string(), Price::new(100.0, 2.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(Chain::Ethereum.as_asset_id().to_string(), Price::new(2000.0, 1.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(Chain::Bitcoin.as_asset_id().to_string(), Price::new(90000.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        app.store.save_prices(prices).unwrap();

        app.reload_active_wallet_data();
        app.handle_background(BackgroundEvent::NodesLoaded(vec![
            NodeOverview {
                chain: Chain::Bitcoin,
                active_url: "https://btc".to_string(),
                available_nodes: Vec::new(),
            },
            NodeOverview {
                chain: Chain::Ethereum,
                active_url: "https://eth".to_string(),
                available_nodes: Vec::new(),
            },
            NodeOverview {
                chain: Chain::Solana,
                active_url: "https://sol".to_string(),
                available_nodes: Vec::new(),
            },
        ]));

        let asset_chains: Vec<Chain> = app.assets.iter().take(3).map(Asset::chain).collect();
        assert_eq!(asset_chains, vec![Chain::Solana, Chain::Ethereum, Chain::Bitcoin]);

        let group_symbols: Vec<String> = app.filtered_portfolio_groups().into_iter().take(3).map(|g| g.symbol).collect();
        assert_eq!(group_symbols, vec!["SOL", "ETH", "BTC"]);

        assert_eq!(&app.ordered_wallet_chains()[..3], &[Chain::Solana, Chain::Ethereum, Chain::Bitcoin]);
        assert_eq!(&app.manage_chains_list("")[..3], &[Chain::Solana, Chain::Ethereum, Chain::Bitcoin]);
        assert_eq!(app.nodes.iter().map(|n| n.chain).collect::<Vec<_>>(), vec![Chain::Solana, Chain::Ethereum, Chain::Bitcoin]);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_remove_selected_asset_with_x() {
        let (mut app, dir) = test_app("remove_asset");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;

        let usdc = Asset::new(
            primitives::AssetId::from(Chain::Ethereum, Some("0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48".to_string())),
            "USD Coin".to_string(),
            "USDC".to_string(),
            6,
            primitives::AssetType::ERC20,
        );
        app.store.add_asset(&wallet.id, usdc).unwrap();
        app.reload_active_wallet_data();

        // Filter to USDC and remove it by pressing 'x': only the token is removed, Ethereum native coin remains
        app.portfolio_filter = "nonexistent".to_string();
        assert!(app.filtered_portfolio_groups().is_empty());
        app.portfolio_filter = "USDC".to_string();
        assert_eq!(app.filtered_portfolio_groups().len(), 1);
        app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert!(app.filtered_portfolio_groups().is_empty());

        app.portfolio_filter.clear();
        assert!(app.assets.iter().any(|asset| asset.id == Chain::Ethereum.as_asset_id()));

        // Pressing 'x' on SOL disables Solana chain on the wallet
        let sol_idx = app.filtered_portfolio_groups().iter().position(|group| group.symbol == "SOL").unwrap();
        app.portfolio_selected = sol_idx;
        app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert!(!app.assets.iter().any(|asset| asset.chain() == Chain::Solana));
        assert!(app.active_wallet.as_ref().unwrap().account(Chain::Solana).is_none());

        // Single remaining chain cannot be removed
        let first_wallet = app.active_wallet.clone().unwrap();
        for account in first_wallet.accounts.iter().skip(1) {
            let current = app.active_wallet.clone().unwrap();
            let _ = app.wallet_service.disable_chain(&current, account.chain);
            app.reload_active_wallet_data();
        }
        assert_eq!(app.assets.len(), 1);
        app.portfolio_selected = 0;
        app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert_eq!(app.assets.len(), 1);
        assert!(app.status_message.as_ref().unwrap().1);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_combined_eth_receive_send_and_history_flow() {
        let (mut app, dir) = test_app("eth_flow");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Base).unwrap();

        let eth_bal = AssetBalance::new(Chain::Ethereum.as_asset_id(), 1_000_000_000_000_000_000u128.into());
        let base_bal = AssetBalance::new(Chain::Base.as_asset_id(), 2_000_000_000_000_000_000u128.into());
        app.store.save_balances(&wallet.id, vec![eth_bal, base_bal]).unwrap();
        let mut prices = HashMap::new();
        prices.insert(Chain::Ethereum.as_asset_id().to_string(), Price::new(2000.0, 5.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(Chain::Base.as_asset_id().to_string(), Price::new(2000.0, 5.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        app.store.save_prices(prices).unwrap();
        app.reload_active_wallet_data();

        // Top portfolio entry is combined ETH ($6,000 across Base + Ethereum + Arbitrum + Optimism)
        let groups = app.filtered_portfolio_groups();
        assert_eq!(groups[0].symbol, "ETH");
        assert_eq!(groups[0].holdings.len(), 4);
        assert!((groups[0].total_usd.unwrap() - 6000.0).abs() < 1e-6);

        // Press Enter on combined ETH -> opens Receive page (NOT Send) with Base ($4k) then Ethereum ($2k)
        app.portfolio_selected = 0;
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 0 });
        assert_eq!(app.receive_selected_holding().unwrap().asset.chain(), Chain::Base);

        // Move cursor down to Ethereum -> changes active chain & address
        app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        assert_eq!(app.receive_selected_holding().unwrap().asset.chain(), Chain::Ethereum);

        // Press 'h' -> opens History for Ethereum; Esc returns to Receive on Ethereum
        let eth_addr = app.receive_selected_holding().unwrap().address;
        app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
        assert_eq!(
            app.portfolio_screen,
            PortfolioScreen::History {
                symbol: "ETH".to_string(),
                return_chain_index: 1,
                chain: Chain::Ethereum,
                address: eth_addr,
            }
        );
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 1 });

        // Press Enter on Ethereum -> opens Send pre-selected to Ethereum ETH; Esc returns to Receive
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.is_in_send_view());
        assert_eq!(app.selected_send_asset().unwrap().id, Chain::Ethereum.as_asset_id());
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 1 });

        // Esc from Receive -> back to Portfolio overview
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_send_fixed_asset_uppercase_typing_and_max_shortcut() {
        let (mut app, dir) = test_app("send_fixes");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;

        let eth_bal = AssetBalance::new(Chain::Ethereum.as_asset_id(), 2_500_000_000_000_000_000u128.into());
        app.store.save_balances(&wallet.id, vec![eth_bal]).unwrap();
        let mut prices = HashMap::new();
        prices.insert(Chain::Ethereum.as_asset_id().to_string(), Price::new(2000.0, 1.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        app.store.save_prices(prices).unwrap();
        app.reload_active_wallet_data();

        // Enter ETH -> Enter Ethereum -> Send
        app.portfolio_selected = 0;
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.is_in_send_view());
        assert_eq!(app.send.focused, SendField::Recipient);

        let initial_asset = app.selected_send_asset().unwrap().id.clone();
        assert_eq!(initial_asset, Chain::Ethereum.as_asset_id());

        // Typing uppercase letters with Shift works in Recipient
        app.handle_key(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT));
        app.handle_key(KeyEvent::new(KeyCode::Char('B'), KeyModifiers::SHIFT));
        assert_eq!(app.send.recipient, "0xAB");

        // Navigating Left/Right or BackTab does not visit or change Asset
        app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE));
        assert_eq!(app.send.focused, SendField::Submit);
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.send.focused, SendField::Recipient);
        assert_eq!(app.selected_send_asset().unwrap().id, initial_asset);

        // Move to Amount and press 'm' to fill Max without moving cursor
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.send.focused, SendField::Amount);
        app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
        assert_eq!(app.send.focused, SendField::Amount);
        assert_eq!(app.send.amount, "2.5");
        assert!(app.send.is_max);

        // Clear amount and verify Alt+M also fills Max from any field (e.g., Memo with uppercase typing)
        app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert!(!app.send.is_max);
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.send.focused, SendField::Memo);
        app.handle_key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT));
        app.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        assert_eq!(app.send.memo, "Hi");
        app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::ALT));
        assert_eq!(app.send.amount, "2.5");
        assert!(app.send.is_max);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_near_multi_address_combines_balances_and_routes_send_and_history() {
        let (mut app, dir) = test_app("near_multi");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Near).unwrap();
        let hex_addr = wallet.account(Chain::Near).unwrap().address.clone();

        // Simulate discovering a named NEAR account ("aldinh777.near") alongside the default hex account
        let named_account = Account {
            chain: Chain::Near,
            address: "aldinh777.near".to_string(),
            derivation_path: "m/44'/397'/0'".to_string(),
            extended_public_key: Some("ed25519:6j4b6zUaty6fD1awqcGCCU9JYGCWYUgdJhQrzfZhqE25".to_string()),
        };
        let near_hex_bal = AssetBalance::new(Chain::Near.as_asset_id(), 1_000_000_000_000_000_000_000_000u128.into()); // 1 NEAR
        let near_named_bal = AssetBalance::new(Chain::Near.as_asset_id(), 4_000_000_000_000_000_000_000_000u128.into()); // 4 NEAR
        let mut prices = HashMap::new();
        prices.insert(Chain::Near.as_asset_id().to_string(), Price::new(5.0, 2.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));

        app.handle_background(BackgroundEvent::BalancesLoaded {
            wallet_id: wallet.id,
            balances: vec![(hex_addr.clone(), near_hex_bal), ("aldinh777.near".to_string(), near_named_bal)],
            discovered_accounts: vec![named_account],
            prices,
            errors: Vec::new(),
        });

        let groups = app.filtered_portfolio_groups();
        assert_eq!(groups[0].symbol, "NEAR");
        assert_eq!(groups[0].holdings.len(), 2);
        assert!((groups[0].total_usd.unwrap() - 25.0).abs() < 1e-6);

        // Press Enter on NEAR -> Receive lists aldinh777.near ($20) first, hex ($5) second
        app.portfolio_selected = 0;
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let top_holding = app.receive_selected_holding().unwrap();
        assert_eq!(top_holding.address, "aldinh777.near");

        // Pressing 'h' on aldinh777.near targets aldinh777.near history
        app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
        assert_eq!(
            app.portfolio_screen,
            PortfolioScreen::History {
                symbol: "NEAR".to_string(),
                return_chain_index: 0,
                chain: Chain::Near,
                address: "aldinh777.near".to_string(),
            }
        );
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

        // Moving down selects hex account and Enter opens Send from hex account with its 1 NEAR balance
        app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        assert_eq!(app.receive_selected_holding().unwrap().address, hex_addr);
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.send.from_address, hex_addr);
        assert_eq!(app.format_send_balance(&Asset::from_chain(Chain::Near)), "1");

        let _ = fs::remove_dir_all(dir);
    }
}

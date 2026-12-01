use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gemstone::address::validate_address;
use number_formatter::BigNumberFormatter;
use primitives::{Asset, AssetBalance, Chain, ChainAsset, FeePriority, Transaction, Wallet, WalletId, WalletType};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::network::{NodeCheckSummary, NodeOverview, PreparedTransfer, WalletNetwork};
use crate::qr::{osc52_sequence, render_qr_lines};
use crate::storage::LocalStore;
use crate::wallet_service::{WalletImportKind, WalletService};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Portfolio,
    Receive,
    Send,
    History,
    Nodes,
    Wallets,
}

impl Tab {
    pub const ALL: [Tab; 6] = [Tab::Portfolio, Tab::Receive, Tab::Send, Tab::History, Tab::Nodes, Tab::Wallets];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Portfolio => "1:Portfolio",
            Tab::Receive => "2:Receive",
            Tab::Send => "3:Send",
            Tab::History => "4:History",
            Tab::Nodes => "5:Nodes",
            Tab::Wallets => "6:Wallets",
        }
    }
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
pub enum ImportMnemonicField {
    Name,
    Kind,
    Chain,
    Phrase,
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
    pub passphrase: Zeroizing<String>,
    pub confirm_passphrase: Zeroizing<String>,
    pub mnemonic_field: ImportMnemonicField,
    pub key_field: ImportKeyField,
    pub pass_confirm_focused: bool,
    pub error: Option<String>,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            mode: OnboardingMode::Menu,
            menu_index: 0,
            word_count_24: false,
            generated_words: None,
            name: "Main Wallet".to_string(),
            multicoin: true,
            chain_index: 0,
            phrase_input: Zeroizing::new(String::new()),
            key_input: Zeroizing::new(String::new()),
            passphrase: Zeroizing::new(String::new()),
            confirm_passphrase: Zeroizing::new(String::new()),
            mnemonic_field: ImportMnemonicField::Name,
            key_field: ImportKeyField::Name,
            pass_confirm_focused: false,
            error: None,
        }
    }
}

impl OnboardingState {
    pub fn clear_secrets(&mut self) {
        self.generated_words = None;
        self.phrase_input = Zeroizing::new(String::new());
        self.key_input = Zeroizing::new(String::new());
        self.passphrase = Zeroizing::new(String::new());
        self.confirm_passphrase = Zeroizing::new(String::new());
        self.error = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendField {
    Asset,
    Recipient,
    Amount,
    Memo,
    Priority,
    Submit,
}

impl SendField {
    fn next(self) -> Self {
        match self {
            SendField::Asset => SendField::Recipient,
            SendField::Recipient => SendField::Amount,
            SendField::Amount => SendField::Memo,
            SendField::Memo => SendField::Priority,
            SendField::Priority => SendField::Submit,
            SendField::Submit => SendField::Asset,
        }
    }

    fn prev(self) -> Self {
        match self {
            SendField::Asset => SendField::Submit,
            SendField::Recipient => SendField::Asset,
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
            recipient: String::new(),
            amount: String::new(),
            memo: String::new(),
            priority: FeePriority::Normal,
            is_max: false,
            focused: SendField::Asset,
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
    },
    ConfirmDeleteWallet {
        wallet: Wallet,
    },
}

#[derive(Debug)]
pub enum BackgroundEvent {
    BalancesLoaded { wallet_id: WalletId, balances: Vec<AssetBalance>, errors: Vec<String> },
    TokenAdded { wallet_id: WalletId, result: Result<Asset, String> },
    TransactionsLoaded { wallet_id: WalletId, chain: Chain, result: Result<Vec<Transaction>, String> },
    TransferPrepared(Result<PreparedTransfer, String>),
    TransferBroadcast { wallet_id: WalletId, prepared: PreparedTransfer, result: Result<Vec<String>, String> },
    NodesLoaded(Vec<NodeOverview>),
    NodeChecked(Result<NodeCheckSummary, String>),
    NodeUpdated(Result<String, String>),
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
    pub transactions: Vec<Transaction>,
    pub nodes: Vec<NodeOverview>,
    pub node_checks: HashMap<String, NodeCheckSummary>,

    pub portfolio_selected: usize,
    pub portfolio_filter: String,
    pub portfolio_filtering: bool,

    pub receive_chain_index: usize,
    pub send: SendFormState,

    pub history_chain_index: usize,
    pub history_selected: usize,

    pub node_chain_index: usize,
    pub node_url_index: usize,
    pub node_focus_urls: bool,

    pub wallets_selected: usize,

    pub busy_label: Option<String>,
    pub status_message: Option<(String, bool)>,
    pub pending_osc52: Option<String>,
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
            transactions: Vec::new(),
            nodes: Vec::new(),
            node_checks: HashMap::new(),
            portfolio_selected: 0,
            portfolio_filter: String::new(),
            portfolio_filtering: false,
            receive_chain_index: 0,
            send: SendFormState::default(),
            history_chain_index: 0,
            history_selected: 0,
            node_chain_index: 0,
            node_url_index: 0,
            node_focus_urls: false,
            wallets_selected: 0,
            busy_label: None,
            status_message: None,
            pending_osc52: None,
        };
        app.reload_active_wallet_data();
        app.spawn_refresh_nodes();
        app
    }

    pub fn reload_active_wallet_data(&mut self) {
        self.wallets = self.store.wallets();
        self.active_wallet = self.store.current_wallet();
        if let Some(wallet) = &self.active_wallet {
            self.assets = self.store.wallet_assets(&wallet.id);
            self.balances = self.store.wallet_balances(&wallet.id);
            self.transactions = self.store.wallet_transactions(&wallet.id);
        } else {
            self.assets.clear();
            self.balances.clear();
            self.transactions.clear();
        }
        self.clamp_selections();
    }

    fn clamp_selections(&mut self) {
        let filtered_len = self.filtered_assets().len();
        if filtered_len == 0 {
            self.portfolio_selected = 0;
        } else if self.portfolio_selected >= filtered_len {
            self.portfolio_selected = filtered_len - 1;
        }

        if let Some(wallet) = &self.active_wallet {
            let chain_count = wallet.accounts.len();
            if chain_count == 0 {
                self.receive_chain_index = 0;
                self.history_chain_index = 0;
                self.node_chain_index = 0;
            } else {
                self.receive_chain_index = self.receive_chain_index.min(chain_count - 1);
                self.history_chain_index = self.history_chain_index.min(chain_count - 1);
                self.node_chain_index = self.node_chain_index.min(chain_count - 1);
            }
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

    pub fn filtered_assets(&self) -> Vec<&Asset> {
        let query = self.portfolio_filter.trim().to_lowercase();
        self.assets
            .iter()
            .filter(|asset| {
                if query.is_empty() {
                    return true;
                }
                asset.symbol.to_lowercase().contains(&query)
                    || asset.name.to_lowercase().contains(&query)
                    || asset.chain().as_ref().to_lowercase().contains(&query)
                    || ChainAsset::from_chain(asset.chain()).network_name.to_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn visible_transactions(&self) -> Vec<&Transaction> {
        let Some(chain) = self.history_selected_chain() else {
            return self.transactions.iter().collect();
        };
        self.transactions.iter().filter(|tx| tx.asset_id.chain == chain).collect()
    }

    pub fn receive_selected_chain(&self) -> Option<Chain> {
        self.active_wallet.as_ref().and_then(|wallet| wallet.accounts.get(self.receive_chain_index)).map(|account| account.chain)
    }

    pub fn history_selected_chain(&self) -> Option<Chain> {
        self.active_wallet.as_ref().and_then(|wallet| wallet.accounts.get(self.history_chain_index)).map(|account| account.chain)
    }

    pub fn selected_send_asset(&self) -> Option<&Asset> {
        self.assets.get(self.send.asset_index)
    }

    pub fn format_balance(&self, asset: &Asset) -> String {
        let Some(balance) = self.balances.get(&asset.id.to_string()) else {
            return "-".to_string();
        };
        BigNumberFormatter::plain_value(&balance.balance.available, asset.decimals).unwrap_or_else(|_| "0".to_string())
    }

    pub fn receive_qr_lines(&self) -> Vec<String> {
        let Some(wallet) = &self.active_wallet else {
            return Vec::new();
        };
        let Some(chain) = self.receive_selected_chain() else {
            return Vec::new();
        };
        let Some(account) = wallet.account(chain) else {
            return Vec::new();
        };
        render_qr_lines(&account.address).unwrap_or_default()
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_message = Some((msg.into(), is_error));
    }

    pub fn handle_background(&mut self, event: BackgroundEvent) {
        match event {
            BackgroundEvent::BalancesLoaded { wallet_id, balances, errors } => {
                self.busy_label = None;
                let _ = self.store.save_balances(&wallet_id, balances);
                self.reload_active_wallet_data();
                if errors.is_empty() {
                    self.set_status("Balances refreshed", false);
                } else {
                    self.set_status(format!("Refreshed with {} chain warning(s): {}", errors.len(), errors[0]), true);
                }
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
                if let Some(overview) = self.nodes.get(self.node_chain_index)
                    && self.node_url_index >= overview.available_nodes.len()
                {
                    self.node_url_index = 0;
                }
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

    pub fn handle_paste(&mut self, text: &str) {
        let sanitized: String = text.chars().filter(|ch| *ch != '\r' && *ch != '\n').collect();
        if sanitized.is_empty() {
            return;
        }

        if let Some(state) = &mut self.onboarding {
            match state.mode {
                OnboardingMode::CreateConfirmPassphrase => {
                    if state.pass_confirm_focused {
                        state.confirm_passphrase.push_str(&sanitized);
                    } else {
                        state.passphrase.push_str(&sanitized);
                    }
                }
                OnboardingMode::ImportMnemonic => match state.mnemonic_field {
                    ImportMnemonicField::Name => state.name.push_str(&sanitized),
                    ImportMnemonicField::Phrase => {
                        if !state.phrase_input.is_empty() && !state.phrase_input.ends_with(' ') {
                            state.phrase_input.push(' ');
                        }
                        state.phrase_input.push_str(sanitized.trim());
                    }
                    ImportMnemonicField::Passphrase => state.passphrase.push_str(&sanitized),
                    ImportMnemonicField::ConfirmPassphrase => state.confirm_passphrase.push_str(&sanitized),
                    ImportMnemonicField::Kind | ImportMnemonicField::Chain => {}
                },
                OnboardingMode::ImportPrivateKey => match state.key_field {
                    ImportKeyField::Name => state.name.push_str(&sanitized),
                    ImportKeyField::PrivateKey => state.key_input.push_str(sanitized.trim()),
                    ImportKeyField::Passphrase => state.passphrase.push_str(&sanitized),
                    ImportKeyField::ConfirmPassphrase => state.confirm_passphrase.push_str(&sanitized),
                    ImportKeyField::Chain => {}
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

        if self.tab == Tab::Send {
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

        // Send tab text fields capture typing directly before global hotkeys
        if self.tab == Tab::Send && self.handle_send_key(key) {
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
            KeyCode::Char('1') => self.tab = Tab::Portfolio,
            KeyCode::Char('2') => self.tab = Tab::Receive,
            KeyCode::Char('3') => self.tab = Tab::Send,
            KeyCode::Char('4') => self.tab = Tab::History,
            KeyCode::Char('5') => {
                self.tab = Tab::Nodes;
                self.spawn_refresh_nodes();
            }
            KeyCode::Char('6') => self.tab = Tab::Wallets,
            _ => match self.tab {
                Tab::Portfolio => self.handle_portfolio_key(key),
                Tab::Receive => self.handle_receive_key(key),
                Tab::Send => {}
                Tab::History => self.handle_history_key(key),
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
        let len = self.filtered_assets().len();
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
            KeyCode::Enter | KeyCode::Char('s') => {
                if let Some(asset) = self.filtered_assets().get(self.portfolio_selected).copied().cloned() {
                    if let Some(index) = self.assets.iter().position(|item| item.id == asset.id) {
                        self.send.asset_index = index;
                    }
                    self.tab = Tab::Send;
                }
            }
            KeyCode::Char('v') => {
                if let Some(asset) = self.filtered_assets().get(self.portfolio_selected).copied()
                    && let Some(wallet) = &self.active_wallet
                    && let Some(idx) = wallet.accounts.iter().position(|account| account.chain == asset.chain())
                {
                    self.receive_chain_index = idx;
                }
                self.tab = Tab::Receive;
            }
            KeyCode::Char('h') => {
                if let Some(asset) = self.filtered_assets().get(self.portfolio_selected).copied()
                    && let Some(wallet) = &self.active_wallet
                    && let Some(idx) = wallet.accounts.iter().position(|account| account.chain == asset.chain())
                {
                    self.history_chain_index = idx;
                }
                self.tab = Tab::History;
            }
            _ => {}
        }
    }

    fn handle_receive_key(&mut self, key: KeyEvent) {
        let count = self.active_wallet.as_ref().map(|w| w.accounts.len()).unwrap_or(0);
        if count == 0 {
            return;
        }
        match key.code {
            KeyCode::Down | KeyCode::Right | KeyCode::Char('j') | KeyCode::Char('l') => {
                self.receive_chain_index = (self.receive_chain_index + 1) % count;
            }
            KeyCode::Up | KeyCode::Left | KeyCode::Char('k') | KeyCode::Char('h') => {
                self.receive_chain_index = (self.receive_chain_index + count - 1) % count;
            }
            KeyCode::Char('y') => {
                if let Some(wallet) = &self.active_wallet
                    && let Some(chain) = self.receive_selected_chain()
                    && let Some(account) = wallet.account(chain)
                {
                    self.pending_osc52 = Some(osc52_sequence(&account.address));
                    self.set_status(format!("Copied {} address via OSC 52", chain), false);
                }
            }
            _ => {}
        }
    }

    fn handle_send_key(&mut self, key: KeyEvent) -> bool {
        let is_text_field = matches!(self.send.focused, SendField::Recipient | SendField::Amount | SendField::Memo);

        if is_text_field && key.modifiers.is_empty() {
            match key.code {
                KeyCode::Char(ch) => {
                    match self.send.focused {
                        SendField::Recipient => self.send.recipient.push(ch),
                        SendField::Amount => {
                            if ch.is_ascii_digit() || ch == '.' {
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
            KeyCode::Left if self.send.focused == SendField::Asset && !self.assets.is_empty() => {
                self.send.asset_index = (self.send.asset_index + self.assets.len() - 1) % self.assets.len();
                self.send.is_max = false;
                true
            }
            KeyCode::Right | KeyCode::Char(' ') if self.send.focused == SendField::Asset && !self.assets.is_empty() => {
                self.send.asset_index = (self.send.asset_index + 1) % self.assets.len();
                self.send.is_max = false;
                true
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if self.send.focused == SendField::Priority => {
                self.send.priority = match self.send.priority {
                    FeePriority::Normal => FeePriority::Fast,
                    FeePriority::Fast => FeePriority::Normal,
                };
                true
            }
            KeyCode::Char('m') if self.send.focused == SendField::Priority || self.send.focused == SendField::Submit => {
                self.fill_max_send_amount();
                true
            }
            KeyCode::Char('m') if key.modifiers.contains(KeyModifiers::CONTROL) => {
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
            let formatted = self.format_balance(&asset);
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
        let is_max = self.send.is_max;
        let priority = self.send.priority;
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        self.busy_label = Some(format!("Preparing {} transfer...", asset.symbol));

        tokio::spawn(async move {
            let result = network.prepare_transfer(&wallet, asset, &recipient, value, memo, is_max, priority).await;
            let _ = tx.send(BackgroundEvent::TransferPrepared(result));
        });
    }

    fn handle_history_key(&mut self, key: KeyEvent) {
        let chain_count = self.active_wallet.as_ref().map(|w| w.accounts.len()).unwrap_or(0);
        let tx_len = self.visible_transactions().len();
        match key.code {
            KeyCode::Left if chain_count > 0 => {
                self.history_chain_index = (self.history_chain_index + chain_count - 1) % chain_count;
                self.history_selected = 0;
            }
            KeyCode::Right if chain_count > 0 => {
                self.history_chain_index = (self.history_chain_index + 1) % chain_count;
                self.history_selected = 0;
            }
            KeyCode::Down | KeyCode::Char('j') if tx_len > 0 => {
                self.history_selected = (self.history_selected + 1).min(tx_len - 1);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.history_selected = self.history_selected.saturating_sub(1);
            }
            KeyCode::Char('r') => self.spawn_refresh_history(),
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
                        self.wallet_service.lock();
                        self.reload_active_wallet_data();
                        self.spawn_refresh_nodes();
                        self.modal = Some(Modal::Unlock {
                            passphrase: Zeroizing::new(String::new()),
                            error: None,
                            pending_sign: None,
                        });
                        self.set_status(format!("Switched to {}", wallet.name), false);
                    }
                }
            }
            KeyCode::Char('n') => {
                self.onboarding = Some(OnboardingState::default());
            }
            KeyCode::Char('i') => {
                self.onboarding = Some(OnboardingState {
                    mode: OnboardingMode::ImportMnemonic,
                    ..Default::default()
                });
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

    fn handle_onboarding_key(&mut self, key: KeyEvent) {
        let Some(mut state) = self.onboarding.take() else {
            return;
        };
        let can_cancel = !self.wallets.is_empty();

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
                    state.pass_confirm_focused = false;
                    state.error = None;
                }
                _ => {}
            },
            OnboardingMode::CreateConfirmPassphrase => match key.code {
                KeyCode::Esc => {
                    state.passphrase = Zeroizing::new(String::new());
                    state.confirm_passphrase = Zeroizing::new(String::new());
                    state.mode = OnboardingMode::CreateShowPhrase;
                    state.error = None;
                }
                KeyCode::Tab | KeyCode::Down | KeyCode::Up => {
                    state.pass_confirm_focused = !state.pass_confirm_focused;
                }
                KeyCode::Backspace => {
                    if state.pass_confirm_focused {
                        state.confirm_passphrase.pop();
                    } else {
                        state.passphrase.pop();
                    }
                }
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {
                    if state.pass_confirm_focused {
                        state.confirm_passphrase.push(ch);
                    } else {
                        state.passphrase.push(ch);
                    }
                }
                KeyCode::Enter => {
                    if let Err(error) = validate_new_passphrase(&state.passphrase, &state.confirm_passphrase) {
                        state.error = Some(error);
                    } else if let Some(words) = state.generated_words.take() {
                        let name = state.name.clone();
                        let pass = std::mem::replace(&mut state.passphrase, Zeroizing::new(String::new()));
                        match self.wallet_service.create_wallet(name, words, pass) {
                            Ok(wallet) => {
                                state.clear_secrets();
                                self.reload_active_wallet_data();
                                self.spawn_refresh_nodes();
                                self.spawn_refresh_balances();
                                self.set_status(format!("Created wallet '{}'", wallet.name), false);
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
                    state.mnemonic_field = match state.mnemonic_field {
                        ImportMnemonicField::Name => ImportMnemonicField::Kind,
                        ImportMnemonicField::Kind => {
                            if state.multicoin {
                                ImportMnemonicField::Phrase
                            } else {
                                ImportMnemonicField::Chain
                            }
                        }
                        ImportMnemonicField::Chain => ImportMnemonicField::Phrase,
                        ImportMnemonicField::Phrase => ImportMnemonicField::Passphrase,
                        ImportMnemonicField::Passphrase => ImportMnemonicField::ConfirmPassphrase,
                        ImportMnemonicField::ConfirmPassphrase => ImportMnemonicField::Name,
                    };
                }
                KeyCode::BackTab | KeyCode::Up => {
                    state.mnemonic_field = match state.mnemonic_field {
                        ImportMnemonicField::Name => ImportMnemonicField::ConfirmPassphrase,
                        ImportMnemonicField::Kind => ImportMnemonicField::Name,
                        ImportMnemonicField::Chain => ImportMnemonicField::Kind,
                        ImportMnemonicField::Phrase => {
                            if state.multicoin {
                                ImportMnemonicField::Kind
                            } else {
                                ImportMnemonicField::Chain
                            }
                        }
                        ImportMnemonicField::Passphrase => ImportMnemonicField::Phrase,
                        ImportMnemonicField::ConfirmPassphrase => ImportMnemonicField::Passphrase,
                    };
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
                    ImportMnemonicField::Passphrase => {
                        state.passphrase.pop();
                    }
                    ImportMnemonicField::ConfirmPassphrase => {
                        state.confirm_passphrase.pop();
                    }
                    _ => {}
                },
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => match state.mnemonic_field {
                    ImportMnemonicField::Name => state.name.push(ch),
                    ImportMnemonicField::Phrase => state.phrase_input.push(ch),
                    ImportMnemonicField::Passphrase => state.passphrase.push(ch),
                    ImportMnemonicField::ConfirmPassphrase => state.confirm_passphrase.push(ch),
                    _ => {}
                },
                KeyCode::Enter => {
                    if state.mnemonic_field != ImportMnemonicField::ConfirmPassphrase {
                        state.mnemonic_field = ImportMnemonicField::ConfirmPassphrase;
                    } else if let Err(error) = validate_new_passphrase(&state.passphrase, &state.confirm_passphrase) {
                        state.error = Some(error);
                    } else {
                        let words = Zeroizing::new(state.phrase_input.split_whitespace().map(str::to_string).collect::<Vec<_>>());
                        let import = if state.multicoin {
                            WalletImportKind::MulticoinPhrase { words }
                        } else {
                            let chain = Chain::all()[state.chain_index];
                            WalletImportKind::SinglePhrase { words, chain }
                        };
                        let pass = std::mem::replace(&mut state.passphrase, Zeroizing::new(String::new()));
                        match self.wallet_service.import_wallet(state.name.clone(), import, pass) {
                            Ok(wallet) => {
                                state.clear_secrets();
                                self.reload_active_wallet_data();
                                self.spawn_refresh_nodes();
                                self.spawn_refresh_balances();
                                self.set_status(format!("Imported wallet '{}'", wallet.name), false);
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
                    state.key_field = match state.key_field {
                        ImportKeyField::Name => ImportKeyField::Chain,
                        ImportKeyField::Chain => ImportKeyField::PrivateKey,
                        ImportKeyField::PrivateKey => ImportKeyField::Passphrase,
                        ImportKeyField::Passphrase => ImportKeyField::ConfirmPassphrase,
                        ImportKeyField::ConfirmPassphrase => ImportKeyField::Name,
                    };
                }
                KeyCode::BackTab | KeyCode::Up => {
                    state.key_field = match state.key_field {
                        ImportKeyField::Name => ImportKeyField::ConfirmPassphrase,
                        ImportKeyField::Chain => ImportKeyField::Name,
                        ImportKeyField::PrivateKey => ImportKeyField::Chain,
                        ImportKeyField::Passphrase => ImportKeyField::PrivateKey,
                        ImportKeyField::ConfirmPassphrase => ImportKeyField::Passphrase,
                    };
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
                    ImportKeyField::Passphrase => {
                        state.passphrase.pop();
                    }
                    ImportKeyField::ConfirmPassphrase => {
                        state.confirm_passphrase.pop();
                    }
                    _ => {}
                },
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => match state.key_field {
                    ImportKeyField::Name => state.name.push(ch),
                    ImportKeyField::PrivateKey => state.key_input.push(ch),
                    ImportKeyField::Passphrase => state.passphrase.push(ch),
                    ImportKeyField::ConfirmPassphrase => state.confirm_passphrase.push(ch),
                    _ => {}
                },
                KeyCode::Enter => {
                    if state.key_field != ImportKeyField::ConfirmPassphrase {
                        state.key_field = ImportKeyField::ConfirmPassphrase;
                    } else if let Err(error) = validate_new_passphrase(&state.passphrase, &state.confirm_passphrase) {
                        state.error = Some(error);
                    } else {
                        let chain = Chain::all()[state.chain_index];
                        let key_value = std::mem::replace(&mut state.key_input, Zeroizing::new(String::new()));
                        let pass = std::mem::replace(&mut state.passphrase, Zeroizing::new(String::new()));
                        let import = WalletImportKind::PrivateKey { value: key_value, chain };
                        match self.wallet_service.import_wallet(state.name.clone(), import, pass) {
                            Ok(wallet) => {
                                state.clear_secrets();
                                self.reload_active_wallet_data();
                                self.spawn_refresh_nodes();
                                self.spawn_refresh_balances();
                                self.set_status(format!("Imported '{}' ({})", wallet.name, chain), false);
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
                let chains = filtered_chains(filter);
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
                                let res = if wallet.account(chain).is_some() {
                                    self.wallet_service.disable_chain(&wallet, chain)
                                } else {
                                    self.wallet_service.enable_chain(&wallet, chain)
                                };
                                match res {
                                    Ok(_) => {
                                        self.reload_active_wallet_data();
                                        self.spawn_refresh_nodes();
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
                        Ok(secret) => {
                            self.modal = Some(Modal::ExportSecretReveal { wallet_name: wallet.name.clone(), secret });
                            return;
                        }
                        Err(err) => *error = Some(err),
                    }
                }
                _ => {}
            },
            Modal::ExportSecretReveal { secret, .. } => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {
                    *secret = Zeroizing::new(String::new());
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
        }

        self.modal = Some(modal);
    }

    pub fn token_capable_chains(&self) -> Vec<Chain> {
        self.active_wallet
            .as_ref()
            .map(|wallet| wallet.accounts.iter().map(|account| account.chain).filter(|chain| chain.default_asset_type().is_some()).collect())
            .unwrap_or_default()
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
        self.busy_label = Some("Refreshing balances...".to_string());

        tokio::spawn(async move {
            let (balances, errors) = network.fetch_balances(&wallet, &assets).await;
            let _ = tx.send(BackgroundEvent::BalancesLoaded { wallet_id: wallet.id, balances, errors });
        });
    }

    pub fn spawn_refresh_history(&mut self) {
        let Some(wallet) = self.active_wallet.clone() else {
            return;
        };
        let Some(chain) = self.history_selected_chain() else {
            return;
        };
        let Some(account) = wallet.account(chain).cloned() else {
            return;
        };
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        self.busy_label = Some(format!("Fetching {chain} transactions..."));

        tokio::spawn(async move {
            let result = network.fetch_transactions(chain, account.address).await;
            let _ = tx.send(BackgroundEvent::TransactionsLoaded { wallet_id: wallet.id, chain, result });
        });
    }

    pub fn spawn_refresh_nodes(&self) {
        let chains: Vec<Chain> = self
            .active_wallet
            .as_ref()
            .map(Wallet::chains)
            .filter(|chains| !chains.is_empty())
            .unwrap_or_else(|| vec![Chain::Bitcoin, Chain::Ethereum, Chain::Solana]);
        let network = self.network.clone();
        let tx = self.event_tx.clone();

        tokio::spawn(async move {
            let list = network.list_nodes(&chains).await;
            let _ = tx.send(BackgroundEvent::NodesLoaded(list));
        });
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

        // Short passphrase rejected
        app.handle_paste("abc");
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_paste("abc");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.onboarding.as_ref().unwrap().error.is_some());

        // Clear and set valid matching passphrase
        for _ in 0..3 {
            app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        }
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        for _ in 0..3 {
            app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        }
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

        // Switch to Send tab and paste recipient & amount
        app.handle_key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE));
        assert_eq!(app.tab, Tab::Send);
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_paste("0x5615e8ab93b9d695b6d4d6545f7792aa59e1069a");
        assert_eq!(app.send.recipient, "0x5615e8ab93b9d695b6d4d6545f7792aa59e1069a");
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.handle_paste("1.25abc");
        assert_eq!(app.send.amount, "1.25");

        let _ = fs::remove_dir_all(dir);
    }
}

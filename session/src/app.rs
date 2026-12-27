use crate::display_currency::{DisplayCurrency, FiatInput};
pub use block_explorers::MONERO_EXPLORER_URL;
use gemstone::address::parse_address;
use prices::providers::frankfurter::FiatQuote;
pub use primitives::node_config::DEFAULT_MONERO_NODE_URL;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use crate::input::{Command, Input, Modifiers};
use chain_traits::AccountOutput;
use gem_derivation::{BitcoinAddressType, MoneroDerivation, StarknetAccountType, StarknetContract, TonWalletVersion, WalletContract, supports_legacy_substrate_derivation, ton_wallet_version};
use gem_keystore::{AlgorandMnemonic, Mnemonic, MoneroMnemonic, TonMnemonic};
use gem_monero::rpc::transfer::{self as monero_transfer, PreparedTransfer as PreparedMoneroTransfer, SignedTransfer as SignedMoneroTransfer};
use gem_near::address::is_implicit_address;
use gemstone::address::validate_address;
use gemstone::services::chain::rules::chain_matches_query;
use gemstone::services::node::rules::node_url;
pub use gemstone::services::portfolio::holdings::{ChainHolding, PortfolioGroup};
use gemstone::services::portfolio::holdings::{ScannedHolding, supports_outputs};
use gemstone::services::portfolio::wallet::{FetchStatus, GemWalletPortfolio, asset_pnl_usd, asset_usd_value, combine_fetch_statuses, compare_usd_desc, market_totals, merge_staking_balance, merge_staking_fields};
use gemstone::services::preferences::GemPreferencesStore;
pub use gemstone::services::wallet::rules::WalletAction;
pub use gemstone::services::wallet_session::rules::LockPasswordRequirement;
use number_formatter::BigNumberFormatter;
use primitives::{Account, Asset, AssetBalance, AssetId, Chain, ChainAsset, ChainType, FeePriority, Price, TransactionInputType, TransactionUtxoInput, Wallet, WalletId, WalletSource, WalletType};
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use crate::contacts::{ContactEditor, ContactField, ContactRecipient, RecipientChoice, RecipientSource, contact_addresses};
use crate::contract::{ContractField, ContractForm};
use crate::debug_log::{DebugLog, LogLevel, error_reason};
use crate::message::MessageFormat;
use crate::network::{BalanceFetchUpdate, ChainScanStatus, HistoryFetch, HistoryRequest, HypercoreBalances, HypercoreTokenBalance, NodeCheckSummary, NodeOverview, PreparedTransfer, PriceFetchOutcome, TransferRequest, WalletNetwork};

use crate::statistics::{Statistics, StatisticsUpdate};
use crate::storage::{GroupChange, LocalStore};
use crate::wallet_service::{MULTICOIN_IDENTITY_CHAIN, WalletImportKind, WalletService, can_export_account_key, is_bitcoin_address_chain, next_default_wallet_name};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Wallets,
    Portfolio,
    Nodes,
    Statistics,
    Contacts,
    Debug,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NodeGroup {
    #[default]
    Rpc,
    Explorer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NodeFocus {
    #[default]
    Chains,
    Group(NodeGroup),
    RpcList,
    ExplorerList,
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
        asset_id: AssetId,
        symbol: String,
        return_chain_index: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingMode {
    Menu,
    DeriveWallet,
    PickCreateChain,
    CreateWallet,
    CreateShowPhrase,
    VerifyBackup,
    CreateConfirmPassphrase,
    ImportMnemonic,
    ImportPrivateKey,
    PickPrivateKeyChain,
    PickMnemonicChain,
    LockPassword(PendingOnboardingAction),
    ScanningChains,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingOnboardingAction {
    CreateWallet,
    ImportMnemonic,
    ImportPrivateKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangePasswordField {
    Current,
    New,
    Confirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMnemonicField {
    Name,
    Kind,
    Chain,
    Scheme,
    TonWalletId,
    ContractCode,
    ContractData,
    Path,
    PhraseType,
    WordCount,
    PhraseGrid,
    Height,
    Bip39Passphrase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MnemonicScheme {
    Bitcoin(BitcoinAddressType),
    Starknet(Option<StarknetAccountType>),
    Ton(Option<TonWalletVersion>),
    Ed25519,
    Sr25519,
}

impl MnemonicScheme {
    fn cycle(self, backwards: bool) -> Self {
        match self {
            Self::Bitcoin(kind) => {
                let types = BitcoinAddressType::ALL;
                let index = types.iter().position(|item| *item == kind).unwrap_or_default();
                let step = if backwards { types.len() - 1 } else { 1 };
                Self::Bitcoin(types[(index + step) % types.len()])
            }
            Self::Starknet(kind) => Self::Starknet(Self::cycle_contract(&StarknetAccountType::ALL, kind, backwards)),
            Self::Ton(version) => Self::Ton(Self::cycle_contract(&[TonWalletVersion::V4R2, TonWalletVersion::W5], version, backwards)),
            Self::Ed25519 => Self::Sr25519,
            Self::Sr25519 => Self::Ed25519,
        }
    }

    fn cycle_contract<T: Copy + Eq>(types: &[T], current: Option<T>, backwards: bool) -> Option<T> {
        let index = types.iter().position(|item| Some(*item) == current).unwrap_or(types.len());
        let step = if backwards { types.len() } else { 1 };
        types.get((index + step) % (types.len() + 1)).copied()
    }

    pub fn custom_contract(self) -> bool {
        matches!(self, Self::Starknet(None) | Self::Ton(None))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bitcoin(kind) => kind.label(),
            Self::Starknet(kind) => kind.map_or("Custom", StarknetAccountType::label),
            Self::Ton(Some(TonWalletVersion::V4R2)) => "V4R2",
            Self::Ton(Some(TonWalletVersion::W5)) => "W5",
            Self::Ton(None) => "Custom",
            Self::Ed25519 => "Ed25519",
            Self::Sr25519 => "Sr25519",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportKeyField {
    Name,
    Chain,
    PrivateKey,
    SecondKey,
    Height,
}

pub fn network_label(chain: Chain) -> String {
    format!("{} ({chain})", ChainAsset::from_chain(chain).network_name)
}

pub fn key_fields(chain: Chain) -> &'static [ImportKeyField] {
    use ImportKeyField::*;
    match chain {
        primitives::Chain::Monero => &[Name, Chain, PrivateKey, SecondKey, Height],
        primitives::Chain::Cardano => &[Name, Chain, PrivateKey, SecondKey],
        _ => &[Name, Chain, PrivateKey],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockPasswordField {
    Password,
    ConfirmPassword,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalletChainScan {
    AllChains,
    AddressTypes,
    Ton,
    Sibling,
}

#[derive(Debug, Clone)]
pub struct WalletChainScanState {
    pub scope: WalletChainScan,
    pub wallet_id: WalletId,
    pub wallet_name: String,
    pub statuses: Vec<(Chain, ChainScanStatus)>,
}

impl WalletChainScanState {
    pub fn new(wallet: &Wallet, scope: WalletChainScan) -> Self {
        Self {
            scope,
            wallet_id: wallet.id.clone(),
            wallet_name: wallet.name.clone(),
            statuses: Chain::address_based().into_iter().map(|chain| (chain, ChainScanStatus::Scanning)).collect(),
        }
    }

    pub fn update_chain(&mut self, chain: Chain, status: ChainScanStatus) {
        if let Some((_, existing)) = self.statuses.iter_mut().find(|(item, _)| *item == chain) {
            if matches!(existing, ChainScanStatus::Found { .. }) && !matches!(status, ChainScanStatus::Found { .. }) {
                return;
            }
            if matches!(existing, ChainScanStatus::Empty) && matches!(status, ChainScanStatus::Failed(_)) {
                return;
            }
            *existing = status;
        }
    }

    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let total = self.statuses.len();
        let done = self.statuses.iter().filter(|(_, s)| !matches!(s, ChainScanStatus::Scanning)).count();
        let found = self.statuses.iter().filter(|(_, s)| matches!(s, ChainScanStatus::Found { .. })).count();
        let failed = self.statuses.iter().filter(|(_, s)| matches!(s, ChainScanStatus::Failed(_))).count();
        (done, total, found, failed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhraseType {
    Bip39,
    AlgorandNative,
    TonNative,
    Polyseed,
    MoneroLegacy,
}

impl PhraseType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bip39 => "BIP-39",
            Self::AlgorandNative => "Algorand Native",
            Self::TonNative => "TON Native",
            Self::Polyseed => "Polyseed",
            Self::MoneroLegacy => "Monero Legacy",
        }
    }
}

pub enum OnboardingChoice<'a> {
    CreateWallet,
    ImportMnemonic,
    ImportPrivateKey,
    WatchAddress,
    Derive(&'a Wallet),
}

pub enum AddressPreview {
    Single(String),
    Multichain { ethereum: String, bitcoin: String, solana: String },
}

pub const PHRASE_COLUMNS: usize = 4;

#[derive(Default)]
pub struct ChainSearch {
    pub query: String,
    pub selected: usize,
}

impl ChainSearch {
    fn paste(&mut self, text: &str) {
        self.query.extend(text.chars().filter(|ch| !ch.is_control()));
        self.selected = 0;
    }

    pub fn matches<'a>(&'a self, chains: impl Iterator<Item = Chain> + 'a) -> impl Iterator<Item = Chain> + 'a {
        chains.filter(|chain| chain_matches_query(*chain, &self.query))
    }

    fn select(&mut self, key: Input, chains: impl Iterator<Item = Chain>) -> Option<Chain> {
        match key.command {
            Command::Up => self.selected = self.selected.saturating_sub(1),
            Command::Down => self.selected = (self.selected + 1).min(self.matches(chains).count().saturating_sub(1)),
            Command::Submit => return self.matches(chains).nth(self.selected),
            _ if is_erase_input(key) => {
                backspace_string(&mut self.query, key);
                self.selected = 0;
            }
            Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                self.query.push(ch);
                self.selected = 0;
            }
            _ => {}
        }
        None
    }
}

pub struct OnboardingState {
    pub mode: OnboardingMode,
    pub menu_index: usize,
    pub derivation_source: Option<Wallet>,
    pub phrase_type: PhraseType,
    pub phrase_size_index: usize,
    pub ton_generation: Option<oneshot::Receiver<Result<Zeroizing<Vec<String>>, gem_keystore::KeystoreError>>>,
    pub watch_only: bool,
    pub backup_positions: Vec<usize>,
    pub backup_answer: Zeroizing<String>,
    pub generated_words: Option<Zeroizing<Vec<String>>>,
    pub name: String,
    pub multicoin: bool,
    pub ton_wallet_id: String,
    pub contract_code: String,
    pub contract_data: String,
    pub mnemonic_path: String,
    pub mnemonic_scheme: Option<MnemonicScheme>,
    address_preview: Option<Result<AddressPreview, String>>,
    pub reviewing_address: bool,
    path_input_invalid: bool,
    pub mnemonic_network: Chain,
    pub chain_search: ChainSearch,
    pub phrase_words: Vec<Zeroizing<String>>,
    pub phrase_cell: usize,
    pub key_input: Zeroizing<String>,
    key_input_valid: bool,
    pub second_key: Zeroizing<String>,
    pub restore_height: String,
    pub key_network: Chain,
    pub bip39_passphrase: Zeroizing<String>,
    pub passphrase: Zeroizing<String>,
    pub confirm_passphrase: Zeroizing<String>,
    pub mnemonic_field: ImportMnemonicField,
    pub key_field: ImportKeyField,
    pub lock_field: LockPasswordField,
    pub scan: Option<WalletChainScanState>,
    pub error: Option<String>,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self::for_wallets(&[], OnboardingMode::Menu)
    }
}

impl OnboardingState {
    pub fn for_wallets(wallets: &[Wallet], mode: OnboardingMode) -> Self {
        Self {
            mode,
            menu_index: 0,
            derivation_source: None,
            phrase_type: PhraseType::Bip39,
            phrase_size_index: 0,
            ton_generation: None,
            watch_only: false,
            backup_positions: Vec::new(),
            backup_answer: Zeroizing::default(),
            generated_words: None,
            name: next_default_wallet_name(wallets),
            multicoin: true,
            ton_wallet_id: String::new(),
            contract_code: String::new(),
            contract_data: String::new(),
            mnemonic_path: String::new(),
            mnemonic_scheme: None,
            address_preview: None,
            reviewing_address: false,
            path_input_invalid: false,
            mnemonic_network: Chain::Bitcoin,
            chain_search: ChainSearch::default(),
            phrase_words: (0..25).map(|_| Zeroizing::new(String::new())).collect(),
            phrase_cell: 0,
            key_input: Zeroizing::default(),
            key_input_valid: false,
            second_key: Zeroizing::default(),
            restore_height: String::new(),
            key_network: Chain::Bitcoin,
            bip39_passphrase: Zeroizing::new(String::new()),
            passphrase: Zeroizing::new(String::new()),
            confirm_passphrase: Zeroizing::new(String::new()),
            mnemonic_field: ImportMnemonicField::PhraseGrid,
            key_field: ImportKeyField::Name,
            lock_field: LockPasswordField::Password,
            scan: None,
            error: None,
        }
    }

    pub fn menu_choices(&self) -> impl Iterator<Item = OnboardingChoice<'_>> {
        [OnboardingChoice::CreateWallet, OnboardingChoice::ImportMnemonic, OnboardingChoice::ImportPrivateKey, OnboardingChoice::WatchAddress]
            .into_iter()
            .chain(self.derivation_source.as_ref().map(OnboardingChoice::Derive))
    }

    fn prompt_lock_password(&mut self, action: PendingOnboardingAction) {
        self.mode = OnboardingMode::LockPassword(action);
        self.lock_field = LockPasswordField::Password;
        self.passphrase = Zeroizing::default();
        self.confirm_passphrase = Zeroizing::default();
        self.error = None;
    }

    fn back(mut self, store: &LocalStore) -> Option<Self> {
        self.mode = match self.mode {
            OnboardingMode::Menu if store.has_wallets() => return None,
            OnboardingMode::Menu => OnboardingMode::Menu,
            OnboardingMode::ScanningChains => return None,
            OnboardingMode::PickPrivateKeyChain => OnboardingMode::ImportPrivateKey,
            OnboardingMode::PickMnemonicChain => OnboardingMode::ImportMnemonic,
            OnboardingMode::ImportMnemonic if self.reviewing_address => {
                self.reviewing_address = false;
                OnboardingMode::ImportMnemonic
            }
            OnboardingMode::CreateWallet if self.ton_generation.take().is_some() => OnboardingMode::CreateWallet,
            OnboardingMode::PickCreateChain => OnboardingMode::CreateWallet,
            OnboardingMode::CreateShowPhrase => {
                self.generated_words = None;
                OnboardingMode::CreateWallet
            }
            OnboardingMode::VerifyBackup => {
                self.backup_answer = Zeroizing::default();
                self.backup_positions.clear();
                OnboardingMode::CreateShowPhrase
            }
            OnboardingMode::CreateConfirmPassphrase => {
                self.bip39_passphrase = Zeroizing::default();
                OnboardingMode::CreateShowPhrase
            }
            OnboardingMode::LockPassword(action) => {
                self.passphrase = Zeroizing::default();
                self.confirm_passphrase = Zeroizing::default();
                match action {
                    PendingOnboardingAction::CreateWallet if self.phrase_type != PhraseType::Bip39 => OnboardingMode::CreateShowPhrase,
                    PendingOnboardingAction::CreateWallet => OnboardingMode::CreateConfirmPassphrase,
                    PendingOnboardingAction::ImportPrivateKey => OnboardingMode::ImportPrivateKey,
                    PendingOnboardingAction::ImportMnemonic => {
                        self.reviewing_address = true;
                        OnboardingMode::ImportMnemonic
                    }
                }
            }
            OnboardingMode::ImportMnemonic | OnboardingMode::ImportPrivateKey | OnboardingMode::CreateWallet | OnboardingMode::DeriveWallet => {
                return Some(Self {
                    menu_index: self.menu_index,
                    derivation_source: self.derivation_source,
                    ..Self::for_wallets(&store.wallets(), OnboardingMode::Menu)
                });
            }
        };
        self.error = None;
        Some(self)
    }

    pub fn key_networks() -> impl Iterator<Item = Chain> {
        Chain::all().into_iter()
    }

    fn open_key_networks(&mut self) {
        self.mode = OnboardingMode::PickPrivateKeyChain;
        self.chain_search.query.clear();
        self.chain_search.selected = Self::key_networks().position(|network| network == self.key_network).unwrap_or_default();
    }

    pub fn select_key_network(&mut self, network: Chain) {
        if self.key_network != network {
            self.clear_secrets();
            self.key_network = network;
        }
    }

    fn move_mnemonic_field(&mut self, forward: bool) {
        use ImportMnemonicField as Field;
        let importing = self.mode == OnboardingMode::ImportMnemonic;
        let bip39 = self.phrase_type == PhraseType::Bip39;
        let mut fields = vec![Field::Name, Field::Kind];
        if !self.multicoin {
            fields.push(Field::Chain);
            if importing {
                if self.mnemonic_scheme.is_some() {
                    fields.push(Field::Scheme);
                }
                if self.ton_version().is_some() {
                    fields.push(Field::TonWalletId);
                } else if self.custom_contract() {
                    fields.extend([Field::ContractCode, Field::ContractData]);
                }
                if bip39 {
                    fields.push(Field::Path);
                }
            }
            if self.phrase_types().len() > 1 {
                fields.push(Field::PhraseType);
            }
        }
        if bip39 {
            fields.push(Field::WordCount);
        }
        if importing {
            fields.push(Field::PhraseGrid);
            if bip39 {
                fields.push(Field::Bip39Passphrase);
            }
        }
        if self.monero_phrase() {
            fields.push(Field::Height);
        }
        let index = fields.iter().position(|field| *field == self.mnemonic_field).unwrap_or_default();
        let step = if forward { 1 } else { fields.len() - 1 };
        self.mnemonic_field = fields[(index + step) % fields.len()];
    }

    fn move_key_field(&mut self, forward: bool) {
        let fields = if self.watch_only {
            &[ImportKeyField::Name, ImportKeyField::Chain, ImportKeyField::PrivateKey][..]
        } else {
            key_fields(self.key_network)
        };
        let index = fields.iter().position(|field| *field == self.key_field).unwrap_or_default();
        self.key_field = fields[(index + if forward { 1 } else { fields.len() - 1 }) % fields.len()];
    }

    fn append_height(&mut self, input: &str) {
        let input = input.trim();
        if input.bytes().all(|byte| byte.is_ascii_digit()) && self.restore_height.len() + input.len() <= 10 {
            self.restore_height.push_str(input);
            self.error = None;
        } else {
            self.error = Some("Enter a numeric restore block height".into());
        }
    }

    fn monero_height(&self) -> Result<usize, &'static str> {
        self.restore_height.parse::<u32>().map(|height| height as usize).map_err(|_| "Enter a valid Monero restore block height")
    }

    pub fn edit_import_key(&mut self, edit: impl FnOnce(&mut Zeroizing<String>)) {
        match self.key_field {
            ImportKeyField::PrivateKey => edit(&mut self.key_input),
            ImportKeyField::SecondKey => edit(&mut self.second_key),
            _ => return,
        }
        self.error = None;
        self.key_input_valid = if self.watch_only {
            !self.key_network.requires_local_scan() && gemstone::address::validate_address(self.key_input.trim(), self.key_network)
        } else {
            match self.key_network {
                Chain::Monero => gem_monero::PrivateKeys::from_hex(&self.key_input, &self.second_key).is_some(),
                Chain::Cardano => matches!(self.key_import(), Ok(WalletImportKind::PrivateKey { value, chain }) if signer::decode_private_key(&chain, &value).is_ok()),
                chain => signer::supports_private_key_import(&chain) && signer::decode_private_key(&chain, &self.key_input).is_ok(),
            }
        };
    }

    pub fn can_import_key(&self) -> bool {
        self.key_input_valid && (self.watch_only || self.key_network != Chain::Monero || self.monero_height().is_ok())
    }

    fn key_import(&self) -> Result<WalletImportKind, &'static str> {
        match self.key_network {
            Chain::Monero => Ok(WalletImportKind::Monero {
                height: self.monero_height()?,
                spend: self.key_input.clone(),
                view: self.second_key.clone(),
            }),
            chain => {
                let value = if chain == Chain::Cardano {
                    if self.key_input.contains(':') || self.second_key.contains(':') {
                        return Err("Enter the payment and stake keys separately");
                    }
                    Zeroizing::new(format!("{}:{}", self.key_input.as_str(), self.second_key.as_str()))
                } else {
                    self.key_input.clone()
                };
                Ok(WalletImportKind::PrivateKey { value, chain })
            }
        }
    }

    pub fn custom_contract(&self) -> bool {
        self.mnemonic_scheme.is_some_and(MnemonicScheme::custom_contract)
    }

    pub fn ton_version(&self) -> Option<TonWalletVersion> {
        match self.mnemonic_scheme {
            Some(MnemonicScheme::Ton(version)) => version,
            _ => None,
        }
    }

    fn reset_ton_wallet_id(&mut self) {
        self.ton_wallet_id = self.ton_version().map(|version| version.default_wallet_id().to_string()).unwrap_or_default();
    }

    fn wallet_contract(&self) -> Result<Option<WalletContract>, String> {
        match self.mnemonic_scheme {
            Some(MnemonicScheme::Starknet(Some(kind))) => Ok(Some(WalletContract::Starknet(StarknetContract::Preset(kind)))),
            Some(MnemonicScheme::Starknet(None)) => StarknetContract::custom(&self.contract_code, &self.contract_data).map(WalletContract::Starknet).map(Some).map_err(String::from),
            Some(MnemonicScheme::Ton(Some(version))) => {
                let value = self.ton_wallet_id.trim();
                let (digits, radix) = match value.strip_prefix("0x").or_else(|| value.strip_prefix("0X")) {
                    Some(hex) => (hex, 16),
                    None => (value, 10),
                };
                let wallet_id = u32::from_str_radix(digits, radix).map_err(|_| "Wallet ID must be 0–4294967295 or 0x-prefixed hex")?;
                Ok(Some(WalletContract::Ton { version, wallet_id }))
            }
            Some(MnemonicScheme::Ton(None)) => WalletContract::custom_ton(self.contract_code.trim(), self.contract_data.trim()).map(Some).map_err(|error| error.to_string()),
            _ => Ok(None),
        }
    }

    pub fn monero_phrase(&self) -> bool {
        !self.multicoin && self.mnemonic_network == Chain::Monero
    }

    fn select_mnemonic_chain(&mut self, network: Chain) {
        if self.mnemonic_network != network && (self.monero_phrase() || network == Chain::Monero) {
            self.clear_secrets();
        }
        if self.mode == OnboardingMode::CreateWallet && network == Chain::Monero && self.restore_height.is_empty() {
            self.restore_height = "0".into();
        }
        self.mnemonic_network = network;
        self.set_phrase_type(PhraseType::Bip39);
        self.contract_code.clear();
        self.contract_data.clear();
        self.mnemonic_scheme = match network {
            chain if is_bitcoin_address_chain(chain) => Some(MnemonicScheme::Bitcoin(BitcoinAddressType::P2wpkh)),
            Chain::Ton => Some(MnemonicScheme::Ton(Some(TonWalletVersion::V4R2))),
            Chain::Starknet => Some(MnemonicScheme::Starknet(Some(StarknetAccountType::OpenZeppelin))),
            Chain::Polkadot => Some(MnemonicScheme::Ed25519),
            Chain::Kusama => Some(MnemonicScheme::Sr25519),
            _ => None,
        };
        self.reset_ton_wallet_id();
        self.reset_mnemonic_path();
    }

    pub fn base_mnemonic_path(&self) -> &'static str {
        let chain = self.mnemonic_network;
        match self.mnemonic_scheme {
            Some(MnemonicScheme::Bitcoin(kind)) => kind.derivation_path(),
            Some(MnemonicScheme::Sr25519) => "",
            None if chain == Chain::Bittensor => "",
            _ => gem_derivation::default_derivation_path(chain),
        }
    }

    fn reset_mnemonic_path(&mut self) {
        self.clear_mnemonic_path();
        self.mnemonic_path.push_str(self.base_mnemonic_path());
    }

    pub fn mnemonic_account_path(&self) -> &str {
        if self.phrase_type == PhraseType::AlgorandNative {
            return gem_derivation::ALGORAND_NATIVE_PATH;
        }
        if self.phrase_type == PhraseType::TonNative {
            return gem_derivation::TON_NATIVE_PATH;
        }
        if !self.mnemonic_path.is_empty() {
            return &self.mnemonic_path;
        }
        match self.base_mnemonic_path() {
            "" => "substrate",
            path => path,
        }
    }

    pub fn validate_mnemonic_path(&self) -> Result<(), String> {
        if self.phrase_type != PhraseType::Bip39 {
            return Ok(());
        }
        if self.path_input_invalid {
            return Err("Invalid path input. Use Ctrl+U to clear.".into());
        }
        let path = self.mnemonic_account_path();
        let chain = self.mnemonic_network;
        if chain == Chain::Monero {
            return MoneroDerivation::validate_path(path).map_err(|error| error.to_string());
        };
        if path == "substrate" {
            return Ok(());
        }
        match self.mnemonic_scheme {
            Some(MnemonicScheme::Ed25519) if !path.starts_with("m/") => return Err("Ed25519 needs a hardened m/ path".into()),
            Some(MnemonicScheme::Sr25519) if !path.starts_with('/') => return Err("Sr25519 needs /soft or //hard junctions".into()),
            _ => {}
        }
        gem_derivation::validate_mnemonic_path(chain, path).map_err(|error| error.to_string())
    }

    fn clear_mnemonic_path(&mut self) {
        self.mnemonic_path.clear();
        self.path_input_invalid = false;
        self.invalidate_preview();
        self.reviewing_address = false;
    }

    fn append_mnemonic_path(&mut self, text: &str) {
        if self.mnemonic_path.len() + text.len() > 128
            || (self.mnemonic_path.is_empty() && !text.starts_with(['m', '/']))
            || !text.chars().all(|c| c.is_ascii_alphanumeric() || "/-_.'".contains(c))
            || text.contains("///")
            || self.mnemonic_path.ends_with("//") && text.starts_with('/')
            || self.mnemonic_path.ends_with('/') && text.starts_with("//")
        {
            self.path_input_invalid = true;
            self.error = Some("Invalid path input. Use Ctrl+U to clear.".into());
        } else if !self.path_input_invalid {
            self.mnemonic_path.push_str(text);
            if let Some(MnemonicScheme::Bitcoin(kind)) = &mut self.mnemonic_scheme
                && let Some(selected) = BitcoinAddressType::from_derivation_path(&self.mnemonic_path)
            {
                *kind = selected;
            }
            self.error = None;
        }
    }

    pub const BIP39_SIZES: [usize; 5] = [12, 15, 18, 21, 24];

    pub fn phrase_types(&self) -> &'static [PhraseType] {
        match (self.multicoin, self.mnemonic_network) {
            (false, Chain::Monero) => &[PhraseType::Bip39, PhraseType::Polyseed, PhraseType::MoneroLegacy],
            (false, Chain::Algorand) => &[PhraseType::Bip39, PhraseType::AlgorandNative],
            (false, Chain::Ton) => &[PhraseType::Bip39, PhraseType::TonNative],
            _ => &[PhraseType::Bip39],
        }
    }

    fn set_phrase_type(&mut self, kind: PhraseType) {
        if kind != PhraseType::Bip39 && !self.bip39_passphrase.is_empty() {
            self.error = Some(format!("Clear the BIP-39 passphrase before choosing {}", kind.label()));
            return;
        }
        if self.phrase_type != kind && (self.monero_phrase() || self.phrase_type == PhraseType::AlgorandNative || kind == PhraseType::AlgorandNative) {
            for word in &mut self.phrase_words {
                *word = Zeroizing::default();
            }
            self.phrase_cell = 0;
        }
        self.phrase_type = kind;
        self.phrase_cell = self.phrase_cell.min(self.active_word_count() - 1);
    }

    fn cycle_phrase_type(&mut self, backwards: bool) {
        let types = self.phrase_types();
        let index = types.iter().position(|kind| *kind == self.phrase_type).unwrap_or_default();
        self.set_phrase_type(types[(index + if backwards { types.len() - 1 } else { 1 }) % types.len()]);
    }

    fn generate_phrase(&mut self, service: &WalletService) {
        if self.monero_phrase()
            && let Err(error) = self.monero_height()
        {
            self.mnemonic_field = ImportMnemonicField::Height;
            self.error = Some(error.into());
            return;
        }
        self.error = None;
        let result = match self.phrase_type {
            PhraseType::Bip39 => service.generate_mnemonic(self.active_word_count()),
            PhraseType::AlgorandNative => AlgorandMnemonic::generate(),
            PhraseType::Polyseed => MoneroMnemonic::generate_polyseed(),
            PhraseType::MoneroLegacy => MoneroMnemonic::generate_legacy(),
            PhraseType::TonNative => {
                let (tx, rx) = oneshot::channel();
                self.ton_generation = Some(rx);
                tokio::task::spawn_blocking(move || {
                    let _ = tx.send(TonMnemonic::generate());
                });
                return;
            }
        };
        self.show_generated_phrase(result);
    }

    fn show_generated_phrase(&mut self, result: Result<Zeroizing<Vec<String>>, gem_keystore::KeystoreError>) {
        match result {
            Ok(words) => {
                self.generated_words = Some(words);
                self.mode = OnboardingMode::CreateShowPhrase;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn cycle_phrase_size(&mut self, backwards: bool) {
        let count = Self::BIP39_SIZES.len();
        self.phrase_size_index = (self.phrase_size_index + if backwards { count - 1 } else { 1 }) % count;
        self.phrase_cell = self.phrase_cell.min(self.active_word_count() - 1);
    }

    pub fn active_word_count(&self) -> usize {
        match self.phrase_type {
            PhraseType::Bip39 => Self::BIP39_SIZES[self.phrase_size_index],
            PhraseType::TonNative => 24,
            PhraseType::Polyseed => 16,
            PhraseType::AlgorandNative | PhraseType::MoneroLegacy => 25,
        }
    }

    pub fn active_phrase_words(&self) -> Vec<String> {
        self.phrase_words.iter().take(self.active_word_count()).map(|word| word.trim().to_string()).collect()
    }

    pub fn filled_word_count(&self) -> usize {
        self.phrase_words.iter().take(self.active_word_count()).filter(|word| !word.trim().is_empty()).count()
    }

    pub fn valid_word(&self, word: &str) -> bool {
        match self.phrase_type {
            PhraseType::MoneroLegacy => MoneroMnemonic::is_legacy_word(word),
            PhraseType::Polyseed => MoneroMnemonic::is_polyseed_word(word),
            PhraseType::Bip39 | PhraseType::AlgorandNative | PhraseType::TonNative => Mnemonic::is_valid_word(word),
        }
    }

    pub fn valid_word_count(&self) -> usize {
        self.phrase_words.iter().take(self.active_word_count()).filter(|word| !word.trim().is_empty() && self.valid_word(word.trim())).count()
    }

    pub fn joined_phrase(&self) -> Zeroizing<String> {
        Zeroizing::new(self.phrase_words.iter().take(self.active_word_count()).map(|word| word.trim()).collect::<Vec<_>>().join(" "))
    }

    pub fn preview(&self) -> Option<&AddressPreview> {
        self.address_preview.as_ref()?.as_ref().ok()
    }

    pub fn preview_address(&self) -> Option<&str> {
        match self.preview()? {
            AddressPreview::Single(address) | AddressPreview::Multichain { ethereum: address, .. } => Some(address),
        }
    }

    pub fn scans_address_types(&self) -> bool {
        !self.multicoin && self.mnemonic_scheme.is_some() && !self.custom_contract()
    }

    pub fn can_review_import(&self) -> bool {
        self.mnemonic_field != ImportMnemonicField::Chain && self.preview().is_some() && (!self.monero_phrase() || self.monero_height().is_ok())
    }

    fn mnemonic_import(&self) -> Result<WalletImportKind, String> {
        if self.multicoin {
            return Ok(WalletImportKind::MulticoinPhrase {
                words: Zeroizing::new(self.active_phrase_words()),
                bip39_passphrase: self.bip39_passphrase.clone(),
            });
        }
        self.single_phrase(Zeroizing::new(self.active_phrase_words()))
    }

    fn single_phrase(&self, words: Zeroizing<Vec<String>>) -> Result<WalletImportKind, String> {
        match self.mnemonic_network {
            Chain::Monero => Ok(WalletImportKind::MoneroPhrase {
                derivation: self.monero_derivation()?,
                phrase: Zeroizing::new(words.join(" ")),
                bip39_passphrase: self.bip39_passphrase.clone(),
                height: self.monero_height()?,
            }),
            chain => Ok(WalletImportKind::SinglePhrase {
                contract: self.wallet_contract()?,
                words,
                chain,
                path: self.mnemonic_account_path().to_owned(),
                bip39_passphrase: self.bip39_passphrase.clone(),
            }),
        }
    }

    fn monero_derivation(&self) -> Result<MoneroDerivation, String> {
        match self.phrase_type {
            PhraseType::Bip39 => Ok(MoneroDerivation::Bip39(self.mnemonic_account_path().to_owned())),
            PhraseType::Polyseed => Ok(MoneroDerivation::Polyseed),
            PhraseType::MoneroLegacy => Ok(MoneroDerivation::Legacy),
            PhraseType::AlgorandNative | PhraseType::TonNative => Err("Invalid Monero phrase type".into()),
        }
    }

    fn derive_preview(&self) -> Result<AddressPreview, String> {
        if !self.multicoin {
            self.validate_mnemonic_path()?;
            if self.mnemonic_network == Chain::Monero {
                let key = self.monero_derivation()?.derive_key(&self.joined_phrase(), &self.bip39_passphrase).map_err(|error| error.to_string())?;
                return gem_monero::mainnet_address_from_bip32_key(&key).map(AddressPreview::Single).ok_or_else(|| "Invalid Monero key".into());
            }
        }
        let phrase = self.joined_phrase();
        if self.phrase_type == PhraseType::Bip39 && !Mnemonic::is_valid(&phrase) {
            return Err("Invalid recovery phrase word or checksum".into());
        }
        if self.multicoin {
            let accounts = gem_derivation::derive_accounts_from_mnemonic_with_passphrase(&phrase, &self.bip39_passphrase, vec![MULTICOIN_IDENTITY_CHAIN, Chain::Bitcoin, Chain::Solana]).map_err(|error| error.to_string())?;
            let address = |chain| accounts.iter().find(|account| account.chain == chain).map(|account| account.address.clone()).ok_or_else(|| format!("Missing {chain} address"));
            return Ok(AddressPreview::Multichain {
                ethereum: address(MULTICOIN_IDENTITY_CHAIN)?,
                bitcoin: address(Chain::Bitcoin)?,
                solana: address(Chain::Solana)?,
            });
        }
        let contract = self.wallet_contract()?;
        WalletService::custom_path_account(&phrase, &self.bip39_passphrase, self.mnemonic_network, self.mnemonic_account_path(), contract.as_ref()).map(|account| AddressPreview::Single(account.address))
    }

    fn refresh_preview(&mut self) {
        if self.address_preview.is_none() && self.filled_word_count() == self.active_word_count() {
            self.address_preview = Some(self.derive_preview());
        }
    }

    pub fn invalidate_preview(&mut self) {
        self.address_preview = None;
        self.error = None;
    }

    pub fn paste_into_grid(&mut self, text: &str) {
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() {
            return;
        }
        if words.len() == 1 && !text.chars().any(char::is_whitespace) {
            self.phrase_words[self.phrase_cell].push_str(&words[0].to_ascii_lowercase());
            return;
        }
        if self.phrase_type != PhraseType::Bip39 {
            let count = self.active_word_count();
            if (words.len() >= 12 && words.len() != count) || (words.len() < 12 && self.phrase_cell + words.len() > count) {
                let message = format!("Paste exactly {count} words for {}", self.phrase_type.label());
                self.address_preview = Some(Err(message.clone()));
                self.error = Some(message);
                return;
            }
        } else if words.len() >= 12 {
            let Some(index) = Self::BIP39_SIZES.iter().position(|&size| size == words.len()) else {
                let message = "Paste 12, 15, 18, 21 or 24 words for BIP-39";
                self.address_preview = Some(Err(message.into()));
                self.error = Some(message.into());
                return;
            };
            self.phrase_size_index = index;
            for word in &mut self.phrase_words[words.len()..] {
                *word = Zeroizing::default();
            }
        }
        let max_count = self.active_word_count();
        let start = if words.len() >= 12 { 0 } else { self.phrase_cell };
        let mut last_idx = self.phrase_cell;
        for (offset, word) in words.into_iter().enumerate() {
            let idx = start + offset;
            if idx >= max_count {
                break;
            }
            self.phrase_words[idx] = Zeroizing::new(word.to_ascii_lowercase());
            last_idx = idx;
        }
        self.phrase_cell = (last_idx + 1).min(max_count.saturating_sub(1));
    }

    pub fn clear_secrets(&mut self) {
        self.ton_generation = None;
        self.backup_answer = Zeroizing::default();
        self.backup_positions.clear();
        self.phrase_type = PhraseType::Bip39;
        self.generated_words = None;
        for word in &mut self.phrase_words {
            *word = Zeroizing::new(String::new());
        }
        self.phrase_cell = 0;
        self.clear_mnemonic_path();
        self.contract_code.clear();
        self.contract_data.clear();
        self.key_input = Zeroizing::default();
        self.key_input_valid = false;
        self.second_key = Zeroizing::default();
        self.restore_height.clear();
        self.bip39_passphrase = Zeroizing::new(String::new());
        self.passphrase = Zeroizing::new(String::new());
        self.confirm_passphrase = Zeroizing::new(String::new());
        self.scan = None;
        self.error = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SendField {
    Output,
    #[default]
    Recipient,
    Amount,
    Memo,
    Priority,
    Submit,
}

#[derive(Debug, Clone)]
pub struct SendFormState {
    tabs: Vec<SendTab>,
    selected: usize,
    pub focused: SendField,
    pub memo: String,
    pub review_offset: std::cell::Cell<u16>,
    pub review_complete: std::cell::Cell<bool>,
    pub from_address: String,
    pub priority: FeePriority,
}

#[derive(Debug, Clone, Default)]
pub struct SendTab {
    pub recipient: String,
    recipient_source: Option<RecipientSource>,
    pub amount: String,
    pub fiat: Option<FiatInput>,
    pub is_max: bool,
}

impl Default for SendFormState {
    fn default() -> Self {
        Self {
            tabs: vec![SendTab::default()],
            selected: 0,
            focused: SendField::Recipient,
            memo: String::new(),
            review_offset: Default::default(),
            review_complete: Default::default(),
            from_address: String::new(),
            priority: FeePriority::Normal,
        }
    }
}

impl SendFormState {
    fn reset_review(&self) {
        self.review_offset.set(0);
        self.review_complete.set(false);
    }

    pub fn tab(&self) -> &SendTab {
        &self.tabs[self.selected]
    }

    pub fn tab_mut(&mut self) -> &mut SendTab {
        &mut self.tabs[self.selected]
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn tab_index(&self) -> usize {
        self.selected
    }

    fn reset_tabs(&mut self) {
        self.tabs = vec![SendTab::default()];
        self.selected = 0;
        self.focused = SendField::Recipient;
        self.memo.clear();
    }

    fn edit_recipient(&mut self) -> &mut String {
        if self.tab_mut().recipient_source.take().is_some() && self.tab_count() == 1 {
            self.memo.clear();
        }
        &mut self.tab_mut().recipient
    }

    fn move_focus(&mut self, forward: bool, outputs: bool, monero: bool) {
        let fields = [SendField::Output, SendField::Recipient, SendField::Amount, SendField::Memo, SendField::Priority, SendField::Submit];
        let mut index = fields.iter().position(|field| *field == self.focused).unwrap_or_default();
        loop {
            index = (index + if forward { 1 } else { fields.len() - 1 }) % fields.len();
            match fields[index] {
                SendField::Output if !outputs => continue,
                SendField::Memo | SendField::Priority if monero => continue,
                field => {
                    self.focused = field;
                    break;
                }
            }
        }
    }
}

pub enum MoneroSendState {
    Preparing { request: u64, task: tokio::task::JoinHandle<()> },
    Confirm { prepared: Box<PreparedMoneroTransfer>, node_url: String },
    Signing { request: u64 },
    Pending { hash: [u8; 32], sending: bool, status: Option<Result<(), String>> },
}

#[derive(Clone)]
pub enum WalletSecret {
    SeedPhrase,
    PrivateKey(Account),
    ImportedPrivateKey(Chain),
    MoneroKeys { address: String },
}

impl WalletSecret {
    pub fn keys<'a>(&self, secret: &'a str) -> Vec<(&'static str, &'a str)> {
        let labels = match self {
            Self::SeedPhrase => return Vec::new(),
            Self::MoneroKeys { .. } => ("Private spend key", "Private view key"),
            Self::PrivateKey(Account { chain: Chain::Cardano, .. }) | Self::ImportedPrivateKey(Chain::Cardano) => ("Payment private key", "Stake private key"),
            _ => return vec![("Private key", secret)],
        };
        match secret.split_once(':') {
            Some((first, second)) => vec![(labels.0, first), (labels.1, second)],
            None => Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub enum MessageAction {
    Sign,
    Verify,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MessageField {
    Address,
    Message,
    Signature,
    Submit,
}

impl Modal {
    fn wallet_menu(action: WalletAction, wallet: &Wallet) -> Modal {
        let selected = WalletAction::options(wallet).iter().position(|item| *item == action).expect("available wallet action");
        Modal::WalletExport { wallet: wallet.clone(), selected }
    }
}

pub fn signing_accounts(wallet: &Wallet) -> impl Iterator<Item = &Account> {
    wallet.accounts.iter().filter(|account| MessageFormat::for_chain(account.chain).is_some())
}

pub fn exportable_accounts(wallet: &Wallet) -> impl Iterator<Item = &Account> {
    wallet.accounts.iter().filter(|account| can_export_account_key(wallet.wallet_type, account.chain))
}

pub fn private_key_options<'a>(wallet: &'a Wallet, store: &LocalStore) -> impl Iterator<Item = WalletSecret> + use<'a> {
    let monero = if matches!(wallet.id, WalletId::Multicoin(_) | WalletId::PrivateKey(Chain::Monero, _) | WalletId::Single(Chain::Monero, _)) {
        store.enabled_monero_address(&wallet.id).map(|address| WalletSecret::MoneroKeys { address })
    } else {
        None
    };
    exportable_accounts(wallet).cloned().map(WalletSecret::PrivateKey).chain(monero)
}

pub struct VerifyMessageForm {
    pub chain: Chain,
    pub format: MessageFormat,
    pub address: String,
    pub message: String,
    pub signature: String,
    pub field: MessageField,
    pub result: Option<Result<bool, &'static str>>,
}

impl VerifyMessageForm {
    fn input(&mut self) -> Option<&mut String> {
        match self.field {
            MessageField::Address => Some(&mut self.address),
            MessageField::Message => Some(&mut self.message),
            MessageField::Signature => Some(&mut self.signature),
            _ => None,
        }
    }
}

pub enum UnlockAction {
    Send(Box<PreparedTransfer>),
    SignMessage { wallet: Box<Wallet>, account: Account },
}

#[derive(Clone, Copy, Default)]
pub struct HitTarget {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl HitTarget {
    pub fn contains(&self, x: u16, y: u16) -> bool {
        (self.x..self.x.saturating_add(self.width)).contains(&x) && (self.y..self.y.saturating_add(self.height)).contains(&y)
    }
}

#[derive(Clone, Copy, Default)]
pub struct SecretTargets {
    pub keys: [HitTarget; 2],
    pub visibility: HitTarget,
    pub copy: HitTarget,
}

pub enum SecretCopy {
    Idle,
    Requested,
    Status(&'static str),
}

pub enum AddTokenPage {
    Form,
    ChainSearch(ChainSearch),
    Find(Box<TokenPicker>),
}

pub struct TokenPicker {
    pub wallet_id: WalletId,
    pub chain: Chain,
    pub address: String,
    pub scan: PickerScan<crate::network::TokenDiscovery>,
    pub selected: usize,
    pub checked: BTreeSet<usize>,
    pub error: Option<String>,
}

pub struct OutputPicker {
    pub wallet_id: WalletId,
    pub source: OutputSource,
    pub selected: usize,
}

pub enum OutputSource {
    Network {
        asset: Asset,
        address: String,
        scan: PickerScan<(Box<AssetBalance>, Vec<AccountOutput>)>,
    },
    Monero {
        address: String,
        outputs: Vec<gem_monero::UnspentOutput>,
    },
}

pub enum PickerScan<T> {
    Loading(tokio::task::JoinHandle<()>),
    Finished(Result<T, String>),
}

pub struct TransactionHistory {
    wallet_id: WalletId,
    pub rows: Vec<crate::storage::HistoryEntry>,
    pub asset: Asset,
    pub address: String,
    pub selected: usize,
    pub mode: HistoryMode,
    pub status: HistoryStatus,
}

#[derive(Debug)]
pub enum HistoryStatus {
    Idle,
    AlreadySaved,
    Complete { matched: usize, skipped: usize, archive_denied: usize },
    Failed(String),
}

pub enum HistoryMode {
    Browse,
    Hash(String),
    Loading(tokio::task::JoinHandle<()>),
}

impl Drop for TransactionHistory {
    fn drop(&mut self) {
        if let HistoryMode::Loading(task) = &self.mode {
            task.abort();
        }
    }
}

fn valid_history_input(chain: Chain, current_len: usize, text: &str) -> bool {
    current_len + text.len() <= 128 && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') || (chain == Chain::HyperCore && b == b':'))
}

impl TransactionHistory {
    fn lookup(&mut self, network: &Arc<WalletNetwork>, tx: &mpsc::UnboundedSender<BackgroundEvent>, request: HistoryRequest) {
        let network = network.clone();
        let tx = tx.clone();
        let asset = self.asset.id.clone();
        let address = self.address.clone();
        self.status = HistoryStatus::Idle;
        self.mode = HistoryMode::Loading(tokio::spawn(async move {
            let result = network.transaction_history(&asset, &address, request).await;
            let _ = tx.send(BackgroundEvent::HistoryFound(tokio::task::id(), result));
        }));
    }

    fn append(&mut self, text: &str) {
        if let HistoryMode::Hash(hash) = &mut self.mode {
            if !valid_history_input(self.asset.chain(), hash.len(), text) {
                self.status = HistoryStatus::Failed("Invalid hash input".into());
                hash.clear();
            } else {
                hash.push_str(text);
                self.status = HistoryStatus::Idle;
            }
        }
    }
}

pub enum Modal {
    History(Box<TransactionHistory>),
    MoneroHistory {
        wallet_id: WalletId,
        address: String,
        transfers: Result<Vec<gem_monero::WalletTransfer>, String>,
        selected: usize,
    },
    Contract(Box<ContractForm>),
    Outputs(Box<OutputPicker>),
    DisplayCurrency {
        choices: Vec<DisplayCurrency>,
        search: String,
        searching: bool,
        selected: usize,
    },
    Swap(Box<crate::swap::SwapForm>),
    Help,
    CheckingSend(u64),
    ResolveSend {
        wallet: WalletId,
        details: String,
        confirmation: String,
    },
    Search {
        entries: Vec<String>,
        query: String,
        selected: usize,
    },
    PickRecipient {
        network: Chain,
        choices: Vec<RecipientChoice>,
        selected: usize,
    },
    SaveToContact {
        recipient: ContactRecipient,
        selected: usize,
    },
    ContactEditor(Box<ContactEditor>),
    RemoveContactAddress {
        contact_id: String,
        address_id: String,
        name: String,
    },
    MoneroSend(MoneroSendState),
    Monero {
        wallet_id: WalletId,
        restore: String,
        checking: bool,
        rescan: bool,
        error: Option<String>,
        node_height: Option<usize>,
    },
    MoneroNode {
        setup_wallet_id: Option<WalletId>,
        url: String,
        error: Option<String>,
    },
    UnlockSaveWarning {
        pending_action: Option<UnlockAction>,
    },
    Unlock {
        remember_focused: bool,
        #[cfg(any(target_os = "linux", windows))]
        remember: bool,
        passphrase: Zeroizing<String>,
        error: Option<String>,
        pending_action: Option<UnlockAction>,
    },
    ConfirmSend {
        prepared: Box<PreparedTransfer>,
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
        page: AddTokenPage,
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
    WalletExport {
        wallet: Wallet,
        selected: usize,
    },
    PickPrivateKey {
        wallet: Wallet,
        selected: usize,
    },
    PickMessageChain {
        wallet: Wallet,
        action: MessageAction,
        selected: usize,
    },
    SignMessage {
        wallet: Wallet,
        account: Account,
        message: String,
        field: MessageField,
    },
    ReviewMessage {
        wallet: Wallet,
        account: Account,
        message: String,
        scroll: u16,
        near_check: Option<u64>,
        error: Option<String>,
    },
    MessageSignature {
        account: Account,
        signature: String,
    },
    VerifyMessage {
        wallet: Wallet,
        form: VerifyMessageForm,
    },
    ExportSecretPrompt {
        wallet: Wallet,
        kind: WalletSecret,
        chain_selection: Option<usize>,
        passphrase: Zeroizing<String>,
        error: Option<String>,
    },
    ExportSecretReveal {
        wallet: Wallet,
        chain_selection: Option<usize>,
        selected: usize,
        seed_visible: bool,
        copy_status: SecretCopy,
        targets: std::cell::Cell<SecretTargets>,
        kind: WalletSecret,
        shared_networks: Vec<Chain>,
        secret: Zeroizing<String>,
        bip39_passphrase: Option<Zeroizing<String>>,
    },
    RenameWallet {
        wallet: Wallet,
        name: String,
        error: Option<String>,
    },
    WalletGroups {
        names: Vec<String>,
        selected: usize,
        wallet: Option<Wallet>,
    },
    GroupName {
        rename: bool,
        selected: usize,
        wallet: Option<Wallet>,
        name: String,
        error: Option<String>,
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
    FiatRates(Result<Vec<FiatQuote>, String>),
    Swap(u64, crate::swap::SwapEvent),
    NearMessageKeyChecked {
        request: u64,
        result: Result<(), String>,
    },
    MoneroTransferPrepared {
        request: u64,
        node_url: String,
        result: Result<Box<PreparedMoneroTransfer>, String>,
    },
    MoneroTransferSigned {
        request: u64,
        wallet_id: WalletId,
        node_url: String,
        result: Result<SignedMoneroTransfer, String>,
    },
    MoneroTransferBroadcast {
        wallet_id: WalletId,
        hash: [u8; 32],
        result: Result<(), String>,
    },
    MoneroNodeChecked {
        request: u64,
        result: Result<usize, String>,
    },
    MoneroPrepared {
        wallet_id: WalletId,
        request: u64,
        result: Result<crate::storage::MoneroWalletState, String>,
    },
    MoneroProgress {
        wallet_id: WalletId,
        request: u64,
        state: crate::storage::MoneroWalletState,
        tip: usize,
    },
    MoneroScanned {
        wallet_id: WalletId,
        request: u64,
        result: Result<(Option<crate::storage::MoneroWalletState>, usize), String>,
    },
    StatisticsLoaded {
        refresh_id: u64,
        update: StatisticsUpdate,
    },
    BalanceFetchProgress {
        wallet_id: WalletId,
        refresh_id: u64,
        updates: Vec<BalanceFetchUpdate>,
    },
    BalancesLoaded {
        wallet_id: WalletId,
        refresh_id: u64,
        balances: Vec<(String, AssetBalance)>,
        discovered_accounts: Vec<Account>,
        prices: HashMap<String, Price>,
        errors: Vec<String>,
    },
    HypercoreBalancesLoaded {
        request: u64,
        balances: HypercoreBalances,
    },
    StakingBalancesLoaded {
        wallet_id: WalletId,
        refresh_id: u64,
        balances: Vec<(String, AssetBalance)>,
        errors: Vec<String>,
    },
    WalletChainProgress {
        wallet_id: WalletId,
        chain: Chain,
        status: ChainScanStatus,
    },
    WalletChainsScanned {
        wallet_id: WalletId,
        scope: WalletChainScan,
        accounts: Vec<Account>,
        balances: Vec<(String, AssetBalance)>,
        prices: HashMap<String, Price>,
        price_errors: HashMap<String, String>,
        errors: Vec<String>,
    },
    PricesLoaded {
        wallet_id: Option<WalletId>,
        refresh_id: u64,
        outcome: PriceFetchOutcome,
    },
    HistoryFound(tokio::task::Id, Result<HistoryFetch, String>),
    OutputsFound(tokio::task::Id, Result<(AssetBalance, Vec<AccountOutput>), String>),
    TokensFound(tokio::task::Id, Result<crate::network::TokenDiscovery, String>),
    TokenAdded {
        wallet_id: WalletId,
        result: Result<Asset, String>,
    },
    NearAddressesFetched {
        wallet_id: WalletId,
        default_added: usize,
        result: Result<Vec<Account>, String>,
    },
    ContractPrepared(tokio::task::Id, WalletId, Result<PreparedTransfer, String>),
    TransferPrepared(Result<PreparedTransfer, String>),
    Rechecked(u64, WalletId, Box<PreparedTransfer>, Result<PreparedTransfer, String>),
    TransferBroadcast {
        wallet_id: WalletId,
        prepared: PreparedTransfer,
        result: Result<Vec<String>, String>,
    },
    StarknetStatusLoaded {
        address: String,
        result: Result<bool, String>,
    },
    NodesLoaded(Vec<NodeOverview>),
    NodesChecked {
        chain: Chain,
        results: Vec<(String, Result<NodeCheckSummary, String>)>,
    },
    NodeUpdated(Result<String, String>),
}

#[derive(Debug, Default)]
pub struct UiScrollState {
    pub visible_rows: std::cell::Cell<u16>,
    pub review_end: std::cell::Cell<u16>,
    pub portfolio_native: usize,
    pub portfolio_tokens: usize,
    pub portfolio_defi: usize,
    pub receive_chains: usize,
    pub node_chains: usize,
    pub node_urls: usize,
    pub node_explorers: usize,
    pub wallets: usize,
    pub manage_chains: usize,
    pub private_key_chains: usize,
    pub contacts: usize,
}

#[derive(PartialEq, Eq)]
pub enum ContactAction {
    New,
    Edit,
    AddAddress,
    Remove,
}

pub struct App {
    pub portfolio: GemWalletPortfolio,
    check_id: u64,
    pub broadcasting: bool,
    pub activity: Option<(String, Instant)>,
    pub display_currency: DisplayCurrency,
    pub fiat_rates: Vec<FiatQuote>,
    pub fiat_rates_pending: bool,
    pub fiat_rates_failed: bool,
    pub store: Arc<LocalStore>,
    pub wallet_service: Arc<WalletService>,
    pub network: Arc<WalletNetwork>,
    message_key_request: u64,
    pub(crate) swap_request: u64,
    pub(crate) swap_poll_after: Instant,
    pub(crate) swap_poll_running: bool,
    pub swap_submitting: bool,
    pub event_tx: mpsc::UnboundedSender<BackgroundEvent>,

    pub should_quit: bool,
    pub tab: Tab,
    main_tab: Tab,
    pub onboarding: Option<OnboardingState>,
    pub modal: Option<Modal>,

    pub opened_portfolio_group: Option<String>,
    pub nodes: Vec<NodeOverview>,
    pub node_checks: HashMap<(Chain, String), Result<NodeCheckSummary, String>>,

    pub statistics: Statistics,
    pub debug_log: DebugLog,
    pub portfolio_selected: usize,
    pub portfolio_filter: String,
    pub portfolio_filtering: bool,
    pub portfolio_screen: PortfolioScreen,

    pub send: SendFormState,

    pub node_chain_index: usize,
    pub node_url_index: usize,
    pub node_explorer_index: usize,
    pub node_focus: NodeFocus,
    pub node_filter: String,
    pub node_filtering: bool,

    pub wallets_selected: usize,
    pub contact_selected: usize,

    monero_task: Option<tokio::task::JoinHandle<()>>,
    monero_request: u64,
    monero_send_request: u64,
    monero_dirty_wallet: Option<WalletId>,
    pub monero_error: Option<String>,
    pub monero_tip: Option<usize>,
    pub busy_label: Option<String>,
    pub status_message: Option<(String, bool)>,
    pub pending_copy: Option<String>,
    pub spinner_tick: usize,
    pub scroll: UiScrollState,
    pub starknet_status: HashMap<String, Result<bool, String>>,
    pub starknet_account_types: HashMap<String, Option<StarknetAccountType>>,
    pub hypercore_balances: Option<HypercoreBalances>,
    hypercore_balance_request: u64,
    pub hypercore_pending: bool,
}

const BALANCES_HIDDEN: &str = "balances_hidden";
const MONERO_NODE_PREFERENCE_KEY: &str = "node_monero";
const MONERO_MIN_BATCH_LIMIT: usize = 1;
const MONERO_MAX_BATCH_LIMIT: usize = 1024;
const MONERO_FALLBACK_BATCH_LIMIT: usize = 32;
const MONERO_BATCH_GROWTH_THRESHOLD: u8 = 8;
const MONERO_PERSIST_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
const MONERO_TIP_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);
const MONERO_CAUGHT_UP_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Debug, Clone)]
struct AdaptiveBatchSize {
    current: usize,
    consecutive_successes: u8,
    max: usize,
}

impl AdaptiveBatchSize {
    fn new() -> Self {
        Self {
            current: MONERO_MAX_BATCH_LIMIT,
            consecutive_successes: 0,
            max: MONERO_MAX_BATCH_LIMIT,
        }
    }

    fn current(&self) -> usize {
        self.current
    }

    fn cap_max(&mut self, max: usize) {
        self.max = max.clamp(MONERO_MIN_BATCH_LIMIT, MONERO_MAX_BATCH_LIMIT);
        if self.current > self.max {
            self.current = self.max;
            self.consecutive_successes = 0;
        }
    }

    fn record_success(&mut self, attempted: usize) {
        if attempted < self.current || self.current >= self.max {
            return;
        }
        self.consecutive_successes += 1;
        if self.consecutive_successes >= MONERO_BATCH_GROWTH_THRESHOLD {
            self.current = (self.current * 2).min(self.max);
            self.consecutive_successes = 0;
        }
    }

    fn shrink_from(&mut self, attempted: usize) -> bool {
        let ceiling = attempted.min(self.current);
        if ceiling <= MONERO_MIN_BATCH_LIMIT {
            return false;
        }
        let target = ceiling / 2;
        self.current = (1usize << target.ilog2()).clamp(MONERO_MIN_BATCH_LIMIT, self.max);
        self.consecutive_successes = 0;
        true
    }
}

fn monero_client(url: &str) -> gem_jsonrpc::alien::RpcClient {
    crate::network::http_client(url.to_string())
}

fn is_local_http_monero_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    if rest.contains('/') {
        return false;
    }
    let host = if let Some(after_bracket) = rest.strip_prefix("[::1]") {
        if after_bracket.is_empty() || after_bracket.strip_prefix(':').is_some_and(|port| port.parse::<u16>().is_ok()) {
            "[::1]"
        } else {
            return false;
        }
    } else {
        match rest.split_once(':') {
            Some((host, port)) if port.parse::<u16>().is_ok() => host,
            Some(_) => return false,
            None => rest,
        }
    };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

pub fn validate_monero_node_url(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(None);
    }
    if let Some(url) = node_url(trimmed) {
        return Ok(Some(url));
    }
    if is_local_http_monero_url(trimmed) {
        return Ok(Some(trimmed.to_string()));
    }
    Err("Enter an https:// URL, a local http://127.0.0.1:18081 URL, or leave empty for default".to_string())
}

async fn run_monero_sync_loop(client: gem_jsonrpc::alien::RpcClient, scanner: gem_monero::BlockScanner, mut saved: crate::storage::MoneroWalletState, wallet_id: WalletId, request: u64, tx: mpsc::UnboundedSender<BackgroundEvent>) {
    let mut bulk_supported = true;
    let mut batch_size = AdaptiveBatchSize::new();
    let mut last_persisted = tokio::time::Instant::now();

    loop {
        let mut tip = match gem_monero::rpc::mainnet_height(&client).await {
            Ok(tip) => tip,
            Err(error) => {
                let _ = tx.send(BackgroundEvent::MoneroScanned {
                    wallet_id,
                    request,
                    result: Err(error.to_string()),
                });
                return;
            }
        };
        if saved.scan.checkpoints().next().is_none() && saved.scan.next_height().is_ok_and(|height| height > tip) {
            let _ = tx.send(BackgroundEvent::MoneroScanned {
                wallet_id,
                request,
                result: Err("Restore height exceeds the Monero node height. Use Rescan to choose an earlier block.".into()),
            });
            return;
        }
        let mut last_tip_refresh = tokio::time::Instant::now();

        if saved.scan.checkpoints().next_back().is_some_and(|checkpoint| checkpoint.height >= tip) {
            let _ = tx.send(BackgroundEvent::MoneroScanned {
                wallet_id,
                request,
                result: Err("invalid Monero daemon response: node is behind the wallet checkpoint".into()),
            });
            return;
        }

        let mut prefetched: Option<(usize, gem_monero::rpc::FetchedBatch)> = None;
        let mut scanned_any_batch = false;

        loop {
            let start = match saved.scan.next_height() {
                Ok(start) => start,
                Err(error) => {
                    let _ = tx.send(BackgroundEvent::MoneroScanned {
                        wallet_id,
                        request,
                        result: Err(error.to_string()),
                    });
                    return;
                }
            };

            if start >= tip {
                if last_tip_refresh.elapsed() >= MONERO_TIP_REFRESH_INTERVAL {
                    match gem_monero::rpc::mainnet_height(&client).await {
                        Ok(new_tip) => {
                            tip = new_tip;
                            last_tip_refresh = tokio::time::Instant::now();
                        }
                        Err(error) => {
                            let _ = tx.send(BackgroundEvent::MoneroScanned {
                                wallet_id,
                                request,
                                result: Err(error.to_string()),
                            });
                            return;
                        }
                    }
                }
                if start >= tip {
                    break;
                }
            }

            let (attempted_count, batch) = match prefetched.take() {
                Some(entry) => entry,
                None => {
                    let count = batch_size.current().min(tip.saturating_sub(start));
                    let result = gem_monero::rpc::fetch_batch(&client, start, count, &mut bulk_supported).await;
                    if !bulk_supported {
                        batch_size.cap_max(MONERO_FALLBACK_BATCH_LIMIT);
                    }
                    match result {
                        Ok(batch) => (count, batch),
                        Err(error) => {
                            if error.is_retryable_batch_error() && batch_size.shrink_from(count) {
                                continue;
                            }
                            let _ = tx.send(BackgroundEvent::MoneroScanned {
                                wallet_id,
                                request,
                                result: Err(error.to_string()),
                            });
                            return;
                        }
                    }
                }
            };

            if batch.is_empty() {
                break;
            }

            let tip_hash = saved.scan.checkpoints().next_back().map(|checkpoint| checkpoint.hash);
            if let Some(tip_hash) = tip_hash
                && batch.previous_hash() != Some(tip_hash)
            {
                if let Err(error) = gem_monero::rpc::rewind_stale_tip(&client, &mut saved.scan).await {
                    let _ = tx.send(BackgroundEvent::MoneroScanned {
                        wallet_id,
                        request,
                        result: Err(error.to_string()),
                    });
                    return;
                }
                continue;
            }

            let next_start = start + batch.len();
            let next_count = batch_size.current().min(tip.saturating_sub(next_start));

            let scanner_clone = scanner.clone();
            let scan_handle = tokio::task::spawn_blocking(move || batch.scan(&scanner_clone));

            let (scan_result, prefetch_result) = if next_count > 0 {
                let (scan_join, prefetch_res) = tokio::join!(scan_handle, gem_monero::rpc::fetch_batch(&client, next_start, next_count, &mut bulk_supported),);
                if !bulk_supported {
                    batch_size.cap_max(MONERO_FALLBACK_BATCH_LIMIT);
                }
                (scan_join, Some(prefetch_res))
            } else {
                (scan_handle.await, None)
            };

            let scanned = match scan_result {
                Ok(Ok(scanned)) => scanned,
                Ok(Err(error)) => {
                    let _ = tx.send(BackgroundEvent::MoneroScanned {
                        wallet_id,
                        request,
                        result: Err(error.to_string()),
                    });
                    return;
                }
                Err(error) => {
                    let _ = tx.send(BackgroundEvent::MoneroScanned {
                        wallet_id,
                        request,
                        result: Err(error.to_string()),
                    });
                    return;
                }
            };

            let previous_activity = saved.scan.activity_counts();
            if let Err(error) = gem_monero::rpc::apply_scanned_blocks(&mut saved.scan, scanned) {
                let _ = tx.send(BackgroundEvent::MoneroScanned {
                    wallet_id,
                    request,
                    result: Err(error.to_string()),
                });
                return;
            }
            batch_size.record_success(attempted_count);
            scanned_any_batch = true;

            if last_tip_refresh.elapsed() >= MONERO_TIP_REFRESH_INTERVAL
                && let Ok(new_tip) = gem_monero::rpc::mainnet_height(&client).await
            {
                tip = tip.max(new_tip);
                last_tip_refresh = tokio::time::Instant::now();
            }

            let activity_changed = saved.scan.activity_counts() != previous_activity;
            let caught_up = saved.scan.next_height().is_ok_and(|next| next >= tip);
            let persist_due = last_persisted.elapsed() >= MONERO_PERSIST_INTERVAL;

            let event = if activity_changed || caught_up || persist_due {
                last_persisted = tokio::time::Instant::now();
                BackgroundEvent::MoneroScanned {
                    wallet_id: wallet_id.clone(),
                    request,
                    result: Ok((Some(saved.clone()), tip)),
                }
            } else {
                BackgroundEvent::MoneroProgress {
                    wallet_id: wallet_id.clone(),
                    request,
                    state: saved.clone(),
                    tip,
                }
            };
            if tx.send(event).is_err() {
                return;
            }

            if let Some(prefetch_result) = prefetch_result {
                match prefetch_result {
                    Ok(next_batch) => prefetched = Some((next_count, next_batch)),
                    Err(error) => {
                        if error.is_retryable_batch_error() && batch_size.shrink_from(next_count) {
                            continue;
                        }
                        let _ = tx.send(BackgroundEvent::MoneroScanned {
                            wallet_id,
                            request,
                            result: Err(error.to_string()),
                        });
                        return;
                    }
                }
            }
        }

        let started = tokio::time::Instant::now();
        if scanned_any_batch {
            if tx
                .send(BackgroundEvent::MoneroScanned {
                    wallet_id: wallet_id.clone(),
                    request,
                    result: Ok((None, tip)),
                })
                .is_err()
            {
                return;
            }
        } else {
            match gem_monero::rpc::verify_or_rewind_tip(&client, &mut saved.scan).await {
                Ok(true) => {
                    last_persisted = tokio::time::Instant::now();
                    if tx
                        .send(BackgroundEvent::MoneroScanned {
                            wallet_id: wallet_id.clone(),
                            request,
                            result: Ok((Some(saved.clone()), tip)),
                        })
                        .is_err()
                    {
                        return;
                    }
                    continue;
                }
                Ok(false) => {
                    if tx
                        .send(BackgroundEvent::MoneroScanned {
                            wallet_id: wallet_id.clone(),
                            request,
                            result: Ok((None, tip)),
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                Err(error) => {
                    let _ = tx.send(BackgroundEvent::MoneroScanned {
                        wallet_id,
                        request,
                        result: Err(error.to_string()),
                    });
                    return;
                }
            }
        }

        tokio::time::sleep_until(started + MONERO_CAUGHT_UP_POLL_INTERVAL).await;
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop_monero();
    }
}

fn starknet_account_types(wallet: Option<&Wallet>) -> HashMap<String, Option<StarknetAccountType>> {
    wallet
        .into_iter()
        .flat_map(|wallet| {
            wallet.accounts.iter().filter(|account| account.chain == Chain::Starknet).filter_map(|account| {
                let kind = if account.extended_public_key.is_some() {
                    gem_derivation::starknet_account_type(account)
                } else if wallet.wallet_type != WalletType::View {
                    Some(StarknetAccountType::OpenZeppelin)
                } else {
                    return None;
                };
                Some((account.address.clone(), kind))
            })
        })
        .collect()
}

impl Modal {
    pub fn is_transfer_review(&self) -> bool {
        matches!(self, Self::ConfirmSend { .. } | Self::MoneroSend(MoneroSendState::Confirm { .. }))
    }

    fn unlock(error: Option<String>, pending_action: Option<UnlockAction>) -> Self {
        Self::Unlock {
            remember_focused: false,
            #[cfg(any(target_os = "linux", windows))]
            remember: false,
            passphrase: Zeroizing::default(),
            error,
            pending_action,
        }
    }
}

impl App {
    pub fn new(store: Arc<LocalStore>, wallet_service: Arc<WalletService>, network: Arc<WalletNetwork>, event_tx: mpsc::UnboundedSender<BackgroundEvent>) -> Self {
        let wallets = store.active_wallets();
        let active_wallet = store.current_wallet();
        let mut onboarding = None;
        let mut modal = None;

        if !store.has_wallets() {
            onboarding = Some(OnboardingState::default());
        } else if store.has_keys() && !wallet_service.is_unlocked() {
            modal = Some(Modal::unlock(None, None));
        }

        let starknet_account_types = starknet_account_types(active_wallet.as_ref());
        let balances_hidden = GemPreferencesStore::get(store.as_ref(), BALANCES_HIDDEN.into()).as_deref() == Some("true");
        let mut app = Self {
            check_id: 0,
            broadcasting: false,
            activity: None,
            display_currency: DisplayCurrency::load(&store),
            fiat_rates: Vec::new(),
            fiat_rates_pending: false,
            fiat_rates_failed: false,
            store,
            wallet_service,
            network,
            message_key_request: 0,
            swap_request: 0,
            swap_poll_after: Instant::now(),
            swap_poll_running: false,
            swap_submitting: false,
            event_tx,
            should_quit: false,
            main_tab: Tab::Portfolio,
            tab: if wallets.is_empty() && onboarding.is_none() { Tab::Wallets } else { Tab::Portfolio },
            portfolio: GemWalletPortfolio::new(wallets, active_wallet, balances_hidden),
            onboarding,
            modal,
            opened_portfolio_group: None,
            nodes: Vec::new(),
            node_checks: HashMap::new(),
            statistics: Statistics::default(),
            debug_log: DebugLog::default(),
            portfolio_selected: 0,
            portfolio_filter: String::new(),
            portfolio_filtering: false,
            portfolio_screen: PortfolioScreen::Overview,
            send: SendFormState::default(),
            node_chain_index: 0,
            node_url_index: 0,
            node_explorer_index: 0,
            node_focus: NodeFocus::Chains,
            node_filter: String::new(),
            node_filtering: false,
            wallets_selected: 0,
            contact_selected: 0,
            monero_task: None,
            monero_request: 0,
            monero_send_request: 0,
            monero_dirty_wallet: None,
            monero_error: None,
            monero_tip: None,
            busy_label: None,
            status_message: None,
            pending_copy: None,
            spinner_tick: 0,
            scroll: UiScrollState::default(),
            starknet_status: HashMap::new(),
            starknet_account_types,
            hypercore_balances: None,
            hypercore_balance_request: 0,
            hypercore_pending: false,
        };
        app.reload_active_wallet_data();
        app.refresh_display_rates();
        app.spawn_refresh_nodes();
        app.spawn_refresh_prices();
        app.spawn_refresh_hypercore_balances();
        app
    }

    pub fn reload_active_wallet_data(&mut self) {
        let previous_hypercore_addresses = self.hypercore_addresses();
        self.portfolio.wallets = self.store.active_wallets();
        let active_wallet = self.store.current_wallet();
        if self.portfolio.active_wallet.as_ref().map(|wallet| (&wallet.id, &wallet.accounts)) != active_wallet.as_ref().map(|wallet| (&wallet.id, &wallet.accounts)) {
            self.starknet_account_types = starknet_account_types(active_wallet.as_ref());
        }
        if self.portfolio.select_wallet(active_wallet) {
            if matches!(self.modal, Some(Modal::History(_) | Modal::MoneroHistory { .. })) {
                self.modal = None;
            }
            self.stop_monero();
            self.portfolio_screen = PortfolioScreen::Overview;
            self.opened_portfolio_group = None;
            self.activity = None;
            self.starknet_status.clear();
        }
        self.portfolio.prices = self.store.prices();
        if let Some(wallet) = &self.portfolio.active_wallet {
            self.portfolio.pins = self.store.portfolio_pins(&wallet.id);
            self.portfolio.balances = self.store.wallet_balances(&wallet.id);
            self.portfolio.account_balances = self.store.wallet_account_balances(&wallet.id);
            self.portfolio.replace_assets(self.store.wallet_assets(&wallet.id), self.local_scan_asset());
        } else {
            self.starknet_status.clear();
        }
        if previous_hypercore_addresses != self.hypercore_addresses() {
            self.hypercore_balances = None;
            self.spawn_refresh_hypercore_balances();
        }
        self.sort_by_usd_balance();
        self.clamp_selections();
    }

    pub fn group_balance_status(&self, group: &PortfolioGroup) -> FetchStatus {
        let statuses: Vec<FetchStatus> = group.holdings.iter().map(|h| h.balance_status(&self.portfolio, self.monero_error.as_deref())).collect();
        combine_fetch_statuses(&statuses)
    }

    pub fn group_price_status(&self, group: &PortfolioGroup) -> FetchStatus {
        let statuses: Vec<FetchStatus> = group.holdings.iter().map(|h| self.portfolio.asset_price_status(&h.asset.id)).collect();
        combine_fetch_statuses(&statuses)
    }

    pub fn group_fetch_status(&self, group: &PortfolioGroup) -> FetchStatus {
        let balance = self.group_balance_status(group);
        let price = self.group_price_status(group);
        combine_fetch_statuses([&balance, &price])
    }

    pub(crate) fn local_scan_asset(&self) -> Option<Asset> {
        self.monero_enabled().then(|| Asset::from_chain(Chain::Monero))
    }

    fn save_spendable_balance_updates(&mut self, wallet_id: &WalletId, mut updates: Vec<(String, AssetBalance)>) -> bool {
        if !self.portfolio.outputs_changed_during_refresh.is_empty() {
            updates.retain(|(address, coin)| !coin.asset_id.is_native() || !self.portfolio.outputs_changed_during_refresh.contains(&(coin.asset_id.chain, address.clone())));
        }
        if updates.is_empty() {
            return true;
        }
        let cached = self.store.wallet_account_balances(wallet_id);
        let legacy = self.store.wallet_balances(wallet_id);
        let wallet = self.portfolio.wallets.iter().find(|wallet| &wallet.id == wallet_id);
        for (address, balance) in &mut updates {
            let chain = balance.asset_id.chain;
            if !balance.asset_id.is_native() || !chain.supports_staking_balance() {
                continue;
            }
            let key = balance.asset_id.to_string();
            let previous = cached.get(address).and_then(|balances| balances.get(&key)).or_else(|| {
                let mut accounts = wallet?.accounts.iter().filter(|account| account.chain == chain);
                if accounts.next().is_some_and(|account| account.address == *address) && accounts.next().is_none() {
                    legacy.get(&key)
                } else {
                    None
                }
            });
            if let Some(previous) = previous {
                merge_staking_fields(&mut balance.balance, previous.balance.clone());
            }
        }
        let increase = updates.iter().find_map(|(addr, b)| {
            let previous = cached.get(addr)?.get(&b.asset_id.to_string())?;
            (b.balance.available > previous.balance.available).then(|| format!("{} available balance increased", b.asset_id))
        });
        if let Err(e) = self.store.save_account_balances(wallet_id, updates) {
            self.portfolio.last_balance = None;
            self.set_status(e, true);
            return false;
        } else if let Some(message) = increase
            && self.portfolio.active_wallet.as_ref().is_some_and(|w| w.id == *wallet_id)
        {
            self.notify_activity(message);
        }
        true
    }

    pub fn sort_by_usd_balance(&mut self) {
        self.portfolio.sort_by_usd_balance();
        self.sort_node_chains();
    }

    fn sort_node_chains(&mut self) {
        let active_chains = self.active_wallet_chains();
        let chain_usd: HashMap<Chain, Option<f64>> = self.nodes.iter().map(|overview| (overview.chain, self.chain_usd_value(overview.chain))).collect();
        self.nodes.sort_by(|a, b| {
            let a_active = active_chains.contains(&a.chain);
            let b_active = active_chains.contains(&b.chain);
            b_active.cmp(&a_active).then_with(|| {
                if a_active {
                    compare_usd_desc(chain_usd[&a.chain], chain_usd[&b.chain])
                } else {
                    node_chain_order(a.chain).cmp(&node_chain_order(b.chain))
                }
            })
        });
    }

    fn sort_available_nodes_by_latency(&mut self) {
        let checks = &self.node_checks;
        for overview in &mut self.nodes {
            let chain = overview.chain;
            overview.available_nodes.sort_by_key(|node| match checks.get(&(chain, node.url.clone())) {
                Some(Ok(summary)) => (0u8, summary.latency_ms),
                None => (1u8, 0),
                Some(Err(_)) => (2u8, 0),
            });
        }
    }

    pub fn active_wallet_chains(&self) -> HashSet<Chain> {
        let mut chains: HashSet<Chain> = self.portfolio.active_wallet.as_ref().map(|w| w.accounts.iter().map(|account| account.chain).collect()).unwrap_or_default();
        chains.extend(self.portfolio.assets.iter().map(Asset::chain));
        if self.monero_enabled() {
            chains.insert(Chain::Monero);
        }
        chains
    }

    pub fn ordered_node_chains(&self) -> Vec<Chain> {
        let mut chains = self.ordered_wallet_chains();
        let seen: HashSet<Chain> = chains.iter().copied().collect();
        let mut remaining = Chain::address_based();
        remaining.retain(|chain| !seen.contains(chain));
        remaining.sort_by_key(|chain| node_chain_order(*chain));
        chains.extend(remaining);
        chains
    }

    pub fn chain_usd_value(&self, chain: Chain) -> Option<f64> {
        let mut sum = 0.0;
        let mut has_any = false;
        for asset in &self.portfolio.assets {
            if asset.chain() == chain {
                let key = asset.id.to_string();
                if let Some(usd) = asset_usd_value(asset, self.portfolio.balances.get(&key), self.portfolio.prices.get(&key)) {
                    has_any = true;
                    sum += usd;
                }
            }
        }
        has_any.then_some(sum)
    }

    pub fn ordered_wallet_chains(&self) -> Vec<Chain> {
        let mut seen = HashSet::new();
        let mut chains: Vec<Chain> = self
            .portfolio
            .active_wallet
            .as_ref()
            .map(|w| w.accounts.iter().map(|account| account.chain).filter(|chain| seen.insert(*chain)).collect())
            .unwrap_or_default();
        chains.sort_by(|a, b| compare_usd_desc(self.chain_usd_value(*a), self.chain_usd_value(*b)));
        chains
    }

    pub fn can_manage_chains(&self) -> bool {
        self.portfolio.active_wallet.as_ref().is_some_and(|wallet| wallet.wallet_type == WalletType::Multicoin)
    }

    pub fn manage_chains_list(&self, filter: &str) -> Vec<Chain> {
        let mut chains = filtered_chains(filter);
        if let Some(chain) = self.portfolio.active_wallet.as_ref().and_then(|wallet| wallet.id.chain()) {
            chains.retain(|candidate| *candidate == chain);
        }
        let enabled = self.active_wallet_chains();
        let order = |chain: Chain| if chain == Chain::Monero { Chain::Zcash } else { chain };
        chains.sort_by(|a, b| {
            enabled
                .contains(b)
                .cmp(&enabled.contains(a))
                .then_with(|| compare_usd_desc(self.chain_usd_value(*a), self.chain_usd_value(*b)))
                .then_with(|| order(*a).cmp(&order(*b)))
        });
        chains
    }

    pub fn active_monero_wallet(&self) -> Option<crate::storage::MoneroWalletState> {
        let wallet = self.portfolio.active_wallet.as_ref()?;
        self.store.monero_wallet(&wallet.id).filter(|state| !state.disabled)
    }

    fn refresh_monero_history(&mut self, updated: &WalletId) {
        if let Some(Modal::MoneroHistory { wallet_id, address, transfers, selected }) = &mut self.modal
            && wallet_id == updated
        {
            let previous = transfers.as_ref().ok().and_then(|rows| rows.get(*selected)).map(|row| row.transaction);
            *transfers = self.store.monero_history(wallet_id, address);
            *selected = previous.and_then(|hash| transfers.as_ref().ok()?.iter().position(|row| row.transaction == hash)).unwrap_or_default();
        }
    }

    pub fn monero_only(&self) -> bool {
        self.portfolio
            .active_wallet
            .as_ref()
            .is_some_and(|wallet| matches!(wallet.id, WalletId::PrivateKey(Chain::Monero, _) | WalletId::Single(Chain::Monero, _)))
    }

    pub fn monero_enabled(&self) -> bool {
        self.portfolio.active_wallet.as_ref().is_some_and(|wallet| self.store.monero_enabled(&wallet.id))
    }

    fn toggle_chain(&mut self, wallet: Wallet, chain: Chain) -> bool {
        if chain == Chain::Monero {
            return self.toggle_monero(wallet);
        }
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
                    self.spawn_refresh_balances_inner(chain == Chain::Near);
                }
            }
            Err(err) => self.set_status(err, true),
        }
        false
    }

    fn toggle_monero(&mut self, wallet: Wallet) -> bool {
        if matches!(wallet.id, WalletId::PrivateKey(Chain::Monero, _) | WalletId::Single(Chain::Monero, _)) {
            self.set_status("Monero is the only network in this wallet", true);
            return false;
        }
        let Some(mut saved) = self.store.monero_wallet(&wallet.id) else {
            self.open_monero(wallet);
            return true;
        };
        saved.disabled = !saved.disabled;
        match self.store.save_monero_wallet(&wallet.id, saved) {
            Ok(()) => {
                self.stop_monero();
                self.sort_node_chains();
                self.clamp_selections();
                if self.monero_enabled() {
                    self.spawn_refresh_prices();
                }
            }
            Err(error) => self.set_status(error, true),
        }
        false
    }

    pub fn filtered_nodes(&self) -> Vec<Chain> {
        self.nodes.iter().map(|overview| overview.chain).filter(|chain| chain_matches_query(*chain, &self.node_filter)).collect()
    }

    pub fn selected_node_overview(&self) -> Option<&NodeOverview> {
        self.node_overview(*self.filtered_nodes().get(self.node_chain_index)?)
    }

    pub fn node_overview(&self, chain: Chain) -> Option<&NodeOverview> {
        self.nodes.iter().find(|overview| overview.chain == chain)
    }

    fn clamp_selections(&mut self) {
        let filtered_len = self.filtered_portfolio_groups().len() + self.filtered_hypercore_tokens().count();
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

        let nodes = self.filtered_nodes();
        if !nodes.is_empty() {
            self.node_chain_index = self.node_chain_index.min(nodes.len() - 1);
            let (url_len, explorer_len) = self.node_overview(nodes[self.node_chain_index]).map_or((1, 1), |overview| (overview.available_nodes.len(), overview.available_explorers.len()));
            if self.node_url_index >= url_len {
                self.node_url_index = 0;
            }
            if self.node_explorer_index >= explorer_len {
                self.node_explorer_index = 0;
            }
        } else {
            self.node_chain_index = 0;
            self.node_url_index = 0;
            self.node_explorer_index = 0;
        }
    }

    pub fn portfolio_groups(&self) -> Vec<PortfolioGroup> {
        let scan = self.portfolio.active_wallet.as_ref().and_then(|wallet| self.store.monero_scanned_balance(&wallet.id));
        self.portfolio.groups(scan.map(|item| ScannedHolding {
            balance: self.synchronized_monero_balance(&item),
            address: item.address,
            next_height: item.next_height,
        }))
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
        self.portfolio_groups()
            .into_iter()
            .find(|group| group.symbol.to_uppercase() == target && self.opened_portfolio_group.as_ref().is_none_or(|key| key == &group.pin_key))
            .map(|group| group.holdings)
            .unwrap_or_default()
    }

    pub fn group_representative_price(&self, symbol: &str) -> Option<&Price> {
        let items = self.group_holdings(symbol);
        items.into_iter().filter_map(|holding| self.portfolio.prices.get(&holding.asset.id.to_string())).find(|p| p.price.is_finite() && p.price > 0.0)
    }

    pub fn receive_selected_holding(&self) -> Option<ChainHolding> {
        match &self.portfolio_screen {
            PortfolioScreen::AssetReceive { symbol, chain_index } => self.group_holdings(symbol).into_iter().nth(*chain_index),
            PortfolioScreen::Send { symbol, return_chain_index, .. } => self.group_holdings(symbol).into_iter().nth(*return_chain_index),
            PortfolioScreen::Overview => None,
        }
    }

    pub fn monero_synchronized(&self, wallet: &crate::storage::MoneroWalletState) -> bool {
        self.scan_synchronized(wallet.scan.next_height().ok())
    }

    fn scan_synchronized(&self, next_height: Option<usize>) -> bool {
        self.monero_error.is_none() && matches!((next_height, self.monero_tip), (Some(next), Some(tip)) if next >= tip)
    }

    fn synchronized_monero_balance(&self, scan: &crate::storage::MoneroScanBalance) -> Option<AssetBalance> {
        if !self.scan_synchronized(scan.next_height) {
            return None;
        }
        Some(AssetBalance::new_balance(Chain::Monero.as_asset_id(), monero_balance_components(scan.balance?)))
    }

    pub fn is_in_send_view(&self) -> bool {
        self.tab == Tab::Portfolio && matches!(self.portfolio_screen, PortfolioScreen::Send { .. })
    }

    pub fn selected_send_asset(&self) -> Option<&Asset> {
        let PortfolioScreen::Send { asset_id, .. } = &self.portfolio_screen else { return None };
        if *asset_id == Chain::Monero.as_asset_id() {
            static XMR: std::sync::LazyLock<Asset> = std::sync::LazyLock::new(|| Asset::from_chain(Chain::Monero));
            return Some(&XMR);
        }
        self.portfolio.assets.iter().find(|asset| asset.id == *asset_id)
    }

    pub fn send_balance(&self, asset: &Asset) -> Option<num_bigint::BigUint> {
        if asset.chain().requires_local_scan() {
            let scan = self.store.monero_scanned_balance(&self.portfolio.active_wallet.as_ref()?.id)?;
            return Some(self.synchronized_monero_balance(&scan)?.balance.available);
        }
        let address = if self.send.from_address.is_empty() {
            &self.portfolio.active_wallet.as_ref()?.account(asset.chain())?.address
        } else {
            &self.send.from_address
        };
        self.portfolio.holding_balance(asset, address).map(|balance| balance.balance.available.clone())
    }

    pub fn format_send_balance(&self, asset: &Asset) -> String {
        self.send_balance(asset)
            .as_ref()
            .map_or_else(|| "-".into(), |balance| BigNumberFormatter::plain_value(balance, asset.decimals).unwrap_or_else(|_| "0".into()))
    }

    pub fn monero_node_url(&self) -> String {
        GemPreferencesStore::get(self.store.as_ref(), MONERO_NODE_PREFERENCE_KEY.to_string())
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| DEFAULT_MONERO_NODE_URL.to_string())
    }

    fn monero_node_overview(&self) -> NodeOverview {
        let url = self.monero_node_url();
        let explorer = format!("Cake Wallet · {MONERO_EXPLORER_URL}");
        NodeOverview {
            chain: Chain::Monero,
            available_nodes: vec![primitives::Node {
                url: url.clone(),
                status: Default::default(),
                priority: 10,
            }],
            active_url: url,
            available_explorers: vec![explorer.clone()],
            active_explorer: explorer,
        }
    }

    fn edit_monero_node(&mut self) {
        self.modal = Some(Modal::MoneroNode {
            setup_wallet_id: None,
            url: self.monero_node_url(),
            error: None,
        });
    }

    fn save_monero_node(&mut self, url: Option<String>) -> Result<(), String> {
        let key = MONERO_NODE_PREFERENCE_KEY.to_string();
        match url {
            Some(url) => GemPreferencesStore::set(self.store.as_ref(), key, url),
            None => GemPreferencesStore::remove(self.store.as_ref(), key),
        }
        .map_err(|error| error.to_string())?;
        self.stop_monero();
        let updated = self.monero_node_overview();
        if let Some(node) = self.nodes.iter_mut().find(|node| node.chain == Chain::Monero) {
            *node = updated;
        }
        Ok(())
    }

    fn flush_pending_monero(&mut self) {
        if let Some(wallet_id) = self.monero_dirty_wallet.take() {
            let _ = self.store.flush_monero_wallet(&wallet_id);
        }
    }

    fn stop_monero(&mut self) {
        self.flush_pending_monero();
        if let Some(task) = self.monero_task.take() {
            task.abort();
        }
        self.monero_request = self.monero_request.wrapping_add(1);
        self.monero_error = None;
        self.monero_tip = None;
    }

    fn start_monero_scan(&mut self) {
        if self.monero_task.is_some() || self.monero_error.is_some() || !self.wallet_service.is_unlocked() {
            return;
        }
        let Some(wallet) = self.portfolio.active_wallet.as_ref() else { return };
        let Some(saved) = self.active_monero_wallet() else { return };
        let (address, scanner) = match self.wallet_service.monero_account(wallet) {
            Ok(account) => account,
            Err(error) => {
                self.monero_error = Some(error);
                return;
            }
        };
        if address != saved.address {
            self.monero_error = Some("Stored Monero address does not match this wallet".into());
            return;
        }
        let wallet_id = wallet.id.clone();
        let request = self.monero_request;
        let tx = self.event_tx.clone();
        let node_url = self.monero_node_url();
        self.monero_task = Some(tokio::spawn(async move {
            let client = monero_client(&node_url);
            run_monero_sync_loop(client, scanner, saved, wallet_id, request, tx).await;
        }));
    }

    fn open_monero(&mut self, wallet: Wallet) {
        if wallet.wallet_type != WalletType::Multicoin || !self.wallet_service.is_unlocked() {
            self.set_status("Select and unlock a Multichain wallet to use Monero", true);
            return;
        }
        if self.portfolio.active_wallet.as_ref().is_none_or(|active| active.id != wallet.id) {
            self.set_status("Switch to this wallet before opening Monero", true);
            return;
        }
        self.stop_monero();
        let tx = self.event_tx.clone();
        let request = self.monero_request;
        let node_url = self.monero_node_url();
        self.monero_task = Some(tokio::spawn(async move {
            let client = monero_client(&node_url);
            let result = gem_monero::rpc::mainnet_height(&client).await.map_err(|error| error.to_string());
            let _ = tx.send(BackgroundEvent::MoneroNodeChecked { request, result });
        }));
        self.modal = Some(Modal::Monero {
            wallet_id: wallet.id,
            restore: String::new(),
            checking: true,
            rescan: false,
            error: None,
            node_height: None,
        });
    }

    pub fn lock_if_remembered_unlock_expired(&mut self) -> bool {
        if self.wallet_service.expired() {
            self.onboarding = None;
            self.lock_wallet();
            return true;
        }
        false
    }

    pub fn on_tick(&mut self) {
        if self.lock_if_remembered_unlock_expired() {
            return;
        }
        if let Some(state) = &mut self.onboarding {
            if state.mode == OnboardingMode::ImportMnemonic {
                state.refresh_preview();
            }
            if let Some(rx) = &mut state.ton_generation {
                match rx.try_recv() {
                    Ok(result) => {
                        state.ton_generation = None;
                        state.show_generated_phrase(result);
                    }
                    Err(oneshot::error::TryRecvError::Closed) => {
                        state.ton_generation = None;
                        state.error = Some("Could not generate TON phrase".into());
                    }
                    Err(oneshot::error::TryRecvError::Empty) => {}
                }
            }
        }
        if self.tab == Tab::Statistics && self.onboarding.is_none() && self.wallet_service.is_unlocked() {
            self.statistics.ensure_history(&self.display_currency, &self.network, &self.event_tx);
        }
        self.spinner_tick = self.spinner_tick.wrapping_add(1);
        if self.portfolio.refresh_due()
            && self.tab == Tab::Portfolio
            && self.portfolio_screen == PortfolioScreen::Overview
            && self.modal.is_none()
            && self.onboarding.is_none()
            && self.busy_label.is_none()
            && (self.wallet_service.is_unlocked() || !self.store.has_keys())
        {
            self.spawn_refresh_balances_inner(false);
        }
        self.tick_swaps();
        self.start_monero_scan();
    }

    pub(crate) fn notify_activity(&mut self, message: String) {
        self.activity = Some((message, Instant::now()));
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_message = Some((msg.into(), is_error));
    }

    pub fn handle_background(&mut self, event: BackgroundEvent) {
        match event {
            BackgroundEvent::FiatRates(result) => {
                self.fiat_rates_pending = false;
                self.fiat_rates_failed = result.is_err();
                match result {
                    Ok(rates) => {
                        self.fiat_rates = rates;
                        if self.display_rate().units_per_usd.is_none() {
                            self.set_status("Exchange rate unavailable", true);
                        }
                    }
                    Err(error) => {
                        for quote in &mut self.fiat_rates {
                            quote.previous = None;
                        }
                        self.set_status(format!("Frankfurter rate refresh failed: {error}"), true);
                    }
                }
            }
            BackgroundEvent::Swap(id, event) => self.handle_swap_event(id, event),
            BackgroundEvent::NearMessageKeyChecked { request, result } => {
                if let Some(Modal::ReviewMessage {
                    wallet, account, message, near_check, error, ..
                }) = self.modal.as_mut()
                    && *near_check == Some(request)
                {
                    *near_check = None;
                    match result.and_then(|()| self.wallet_service.sign_text(wallet, account, message)) {
                        Ok(signature) => self.modal = Some(Modal::MessageSignature { account: account.clone(), signature }),
                        Err(reason) => *error = Some(reason),
                    }
                }
            }

            BackgroundEvent::MoneroTransferPrepared { request, node_url, result } => {
                if !matches!(&self.modal, Some(Modal::MoneroSend(MoneroSendState::Preparing { request: current, .. })) if request == *current) {
                    return;
                }
                self.modal = None;
                match result {
                    Ok(prepared) => {
                        self.send.reset_review();
                        self.modal = Some(Modal::MoneroSend(MoneroSendState::Confirm { prepared, node_url }));
                    }
                    Err(error) => self.set_status(error, true),
                }
            }
            BackgroundEvent::MoneroTransferSigned { request, wallet_id, node_url, result } => {
                if !matches!(&self.modal, Some(Modal::MoneroSend(MoneroSendState::Signing { request: current })) if request == *current)
                    || !self.wallet_service.is_unlocked()
                    || self.portfolio.active_wallet.as_ref().is_none_or(|wallet| wallet.id != wallet_id)
                {
                    return;
                }
                self.modal = None;
                match result.and_then(|signed| {
                    let saved = self.active_monero_wallet().ok_or("No enabled Monero wallet")?;
                    if node_url != self.monero_node_url() || !self.monero_synchronized(&saved) || !signed.spends_unspent_outputs(&saved.scan).map_err(|error| error.to_string())? {
                        return Err("Monero sync or spendable outputs changed. Review the transfer again.".into());
                    }
                    self.store.save_pending_monero_transfer(&wallet_id, signed.clone())?;
                    Ok(signed)
                }) {
                    Ok(signed) => {
                        let hash = signed.hash;
                        self.send = SendFormState::default();
                        self.broadcast_monero_send(wallet_id, signed, node_url);
                        self.modal = Some(Modal::MoneroSend(MoneroSendState::Pending { hash, sending: true, status: None }));
                    }
                    Err(error) => self.set_status(error, true),
                }
            }
            BackgroundEvent::MoneroTransferBroadcast { wallet_id, hash, result } => {
                if self.portfolio.active_wallet.as_ref().is_some_and(|wallet| wallet.id == wallet_id)
                    && let Some(Modal::MoneroSend(MoneroSendState::Pending { hash: pending, sending, status })) = self.modal.as_mut()
                    && *pending == hash
                {
                    *sending = false;
                    *status = Some(result);
                }
            }
            BackgroundEvent::MoneroNodeChecked { request, result } => {
                if request != self.monero_request || !self.wallet_service.is_unlocked() {
                    return;
                }
                self.monero_task.take();
                if let Some(Modal::Monero { checking, node_height, error, .. }) = self.modal.as_mut() {
                    *checking = false;
                    match result {
                        Ok(height) => *node_height = Some(height),
                        Err(reason) => *error = Some(reason),
                    }
                }
            }
            BackgroundEvent::MoneroPrepared { wallet_id, request, result } => {
                if request != self.monero_request || !self.wallet_service.is_unlocked() {
                    return;
                }
                self.monero_task.take();
                let Some(Modal::Monero { checking, rescan, error, .. }) = self.modal.as_mut() else { return };
                *checking = false;
                let rescan = *rescan;
                match result.and_then(|saved| self.store.save_monero_wallet(&wallet_id, saved)) {
                    Ok(()) => {
                        self.modal = None;
                        self.sort_node_chains();
                        if rescan {
                            self.set_status("Monero rescan started", false);
                        } else {
                            self.tab = Tab::Portfolio;
                            self.portfolio_screen = PortfolioScreen::Overview;
                            self.portfolio_filter.clear();
                            self.portfolio_selected = 0;
                            self.spawn_refresh_prices();
                        }
                        self.start_monero_scan();
                    }
                    Err(reason) => *error = Some(reason),
                }
            }
            BackgroundEvent::MoneroProgress { wallet_id, request, state, tip } => {
                if request != self.monero_request || !self.wallet_service.is_unlocked() {
                    return;
                }
                self.monero_tip = Some(tip);
                match self.store.cache_monero_wallet(&wallet_id, state) {
                    Ok(()) => {
                        self.refresh_monero_history(&wallet_id);
                        self.monero_dirty_wallet = Some(wallet_id);
                    }
                    Err(error) => {
                        self.stop_monero();
                        self.monero_error = Some(error);
                    }
                }
            }
            BackgroundEvent::MoneroScanned { wallet_id, request, result } => {
                if request != self.monero_request || !self.wallet_service.is_unlocked() {
                    return;
                }
                if let Err(error) = result.and_then(|(state, tip)| {
                    self.monero_tip = Some(tip);
                    match state {
                        Some(state) => {
                            self.monero_dirty_wallet = None;
                            self.store.save_monero_wallet(&wallet_id, state)?;
                            self.refresh_monero_history(&wallet_id);
                            if self.tab == Tab::Statistics {
                                self.statistics.update_monero_balance(&wallet_id, &self.store);
                            }
                            Ok(())
                        }
                        None => Ok(()),
                    }
                }) {
                    self.stop_monero();
                    self.monero_error = Some(error);
                }
            }
            BackgroundEvent::StatisticsLoaded { refresh_id, update } => self.statistics.update(refresh_id, update, &mut self.debug_log),
            BackgroundEvent::BalanceFetchProgress { wallet_id, refresh_id, updates } => {
                if !self.portfolio.accepts_balance_update(refresh_id) {
                    return;
                }
                let mut updated_balances = Vec::new();
                let is_active = self.portfolio.active_wallet.as_ref().is_some_and(|w| w.id == wallet_id);
                for update in updates {
                    let key = (update.asset_id.to_string(), update.address.clone());
                    match update.result {
                        Ok(maybe_balance) => {
                            if is_active {
                                self.portfolio.balance_statuses.insert(key, FetchStatus::Success);
                            }
                            if let Some(balance) = maybe_balance {
                                updated_balances.push((update.address, balance));
                            }
                        }
                        Err(err) => {
                            if is_active {
                                self.debug_log.record(LogLevel::Error, format!("Portfolio · {} balance · {}", update.asset_id.chain, error_reason(&err)));
                                self.portfolio.balance_statuses.insert(key, FetchStatus::Failed(err));
                            }
                        }
                    }
                }
                if !updated_balances.is_empty() {
                    self.save_spendable_balance_updates(&wallet_id, updated_balances);
                    if is_active {
                        self.portfolio.balances = self.store.wallet_balances(&wallet_id);
                        self.portfolio.account_balances = self.store.wallet_account_balances(&wallet_id);
                    }
                }
            }
            BackgroundEvent::BalancesLoaded {
                wallet_id,
                refresh_id,
                balances,
                discovered_accounts,
                prices,
                errors,
            } => {
                if !self.portfolio.accepts_balance_update(refresh_id) {
                    return;
                }
                self.busy_label = None;
                if !discovered_accounts.is_empty()
                    && let Some(wallet) = self.store.active_wallets().into_iter().find(|w| w.id == wallet_id)
                    && let Err(error) = self.wallet_service.add_accounts(&wallet, discovered_accounts)
                {
                    self.set_status(error, true);
                    return;
                }
                if !self.save_spendable_balance_updates(&wallet_id, balances.clone()) {
                    return;
                }
                let has_inline_prices = !prices.is_empty();
                if has_inline_prices && let Err(error) = self.store.save_prices(prices.clone()) {
                    self.portfolio.last_price = None;
                    self.set_status(error, true);
                    return;
                }
                self.reload_active_wallet_data();
                if self.portfolio.active_wallet.as_ref().is_some_and(|w| w.id == wallet_id) {
                    self.portfolio.reconcile_balance_statuses(&balances, &errors);
                    if has_inline_prices {
                        self.portfolio.apply_price_outcome(self.local_scan_asset(), &PriceFetchOutcome { prices, errors: HashMap::new() });
                    }
                    let price_error_count = self.portfolio.last_price_errors.len();
                    self.debug_log
                        .record(LogLevel::Info, format!("Portfolio refresh finished · {} balance warnings · {price_error_count} prices unavailable", errors.len()));
                    if !errors.is_empty() && price_error_count > 0 {
                        self.set_status(format!("Refreshed with {} balance warning(s) and {} price error(s): {}", errors.len(), price_error_count, errors[0]), true);
                    } else if !errors.is_empty() {
                        self.set_status(format!("Refreshed with {} chain warning(s): {}", errors.len(), errors[0]), true);
                    } else if let Some(first_price_err) = self.portfolio.last_price_errors.values().next() {
                        self.set_status(format!("Balances refreshed; {} price error(s): {}", price_error_count, first_price_err), true);
                    } else {
                        self.set_status("Balances & prices refreshed", false);
                    }
                }
            }
            BackgroundEvent::HypercoreBalancesLoaded { request, balances } => {
                if request == self.hypercore_balance_request {
                    for (category, error) in [("Spot", &balances.spot_error), ("Earn", &balances.earn_error), ("Prices", &balances.price_error)] {
                        if let Some(error) = error {
                            self.debug_log.record(LogLevel::Error, format!("Hyperliquid · {category} · {error}"));
                        }
                    }
                    self.hypercore_pending = false;
                    self.hypercore_balances = Some(balances);
                    self.clamp_selections();
                }
            }
            BackgroundEvent::StakingBalancesLoaded { wallet_id, refresh_id, balances, errors } => {
                if !self.portfolio.accepts_balance_update(refresh_id) {
                    return;
                }
                let is_active = self.portfolio.active_wallet.as_ref().is_some_and(|w| w.id == wallet_id);
                if !balances.is_empty() {
                    let current_balances = self.store.wallet_account_balances(&wallet_id);
                    let balances = balances
                        .into_iter()
                        .map(|(address, staking)| {
                            let asset_key = staking.asset_id.to_string();
                            let mut balance = current_balances
                                .get(&address)
                                .and_then(|address_balances| address_balances.get(&asset_key))
                                .cloned()
                                .unwrap_or_else(|| AssetBalance::new_zero_balance(staking.asset_id.clone()));
                            merge_staking_balance(&mut balance, staking);
                            (address, balance)
                        })
                        .collect();
                    if let Err(error) = self.store.save_account_balances(&wallet_id, balances) {
                        self.portfolio.last_balance = None;
                        self.set_status(error, true);
                        return;
                    }
                    if is_active {
                        self.reload_active_wallet_data();
                    }
                }
                if is_active {
                    self.portfolio.reconcile_staking_statuses(&errors);
                    if !errors.is_empty() {
                        self.set_status(format!("Refreshed with {} staking balance warning(s): {}", errors.len(), errors[0]), true);
                    }
                }
            }
            BackgroundEvent::WalletChainProgress { wallet_id, chain, status } => {
                if self.portfolio.active_wallet.as_ref().is_some_and(|w| w.id == wallet_id) {
                    let next_status = match &status {
                        ChainScanStatus::Scanning => FetchStatus::Pending,
                        ChainScanStatus::Empty | ChainScanStatus::Found { .. } => FetchStatus::Success,
                        ChainScanStatus::Failed(err) => FetchStatus::Failed(err.clone()),
                    };
                    self.portfolio.set_chain_balance_status(chain, next_status);
                }
                if let Some(state) = &mut self.onboarding
                    && state.mode == OnboardingMode::ScanningChains
                    && let Some(scan) = &mut state.scan
                    && scan.wallet_id == wallet_id
                {
                    scan.update_chain(chain, status);
                }
            }
            BackgroundEvent::WalletChainsScanned {
                wallet_id,
                scope,
                accounts,
                balances,
                prices,
                price_errors,
                errors,
            } => {
                let is_active = self.portfolio.active_wallet.as_ref().is_some_and(|wallet| wallet.id == wallet_id);
                if is_active {
                    self.busy_label = None;
                }
                if self.onboarding.as_ref().and_then(|state| state.scan.as_ref()).is_some_and(|scan| scan.wallet_id == wallet_id) {
                    self.onboarding = None;
                }
                let found_any = !accounts.is_empty();
                match self.wallet_service.apply_discovered_accounts(&wallet_id, accounts) {
                    Ok(Some(updated_wallet)) => {
                        let kept_accounts: HashSet<(Chain, &str)> = updated_wallet.accounts.iter().map(|acc| (acc.chain, acc.address.as_str())).collect();
                        let filtered_balances: Vec<(String, AssetBalance)> = balances.into_iter().filter(|(addr, bal)| kept_accounts.contains(&(bal.asset_id.chain, addr.as_str()))).collect();
                        if !self.save_spendable_balance_updates(&wallet_id, filtered_balances.clone()) {
                            return;
                        }
                        if let Err(error) = self.store.save_prices(prices.clone()) {
                            self.portfolio.last_price = None;
                            self.set_status(error, true);
                            return;
                        }
                        self.reload_active_wallet_data();
                        if !is_active {
                            return;
                        }
                        self.portfolio.reconcile_balance_statuses(&filtered_balances, &errors);
                        self.portfolio.apply_price_outcome(self.local_scan_asset(), &PriceFetchOutcome { prices, errors: price_errors });
                        self.spawn_refresh_nodes();
                        if scope == WalletChainScan::AddressTypes {
                            if let Some(error) = errors.first() {
                                self.set_status(format!("Address scan incomplete: {error}"), true);
                            } else {
                                self.set_status(format!("Address scan complete · {} saved", updated_wallet.accounts.len()), false);
                            }
                            return;
                        }
                        if updated_wallet.source == WalletSource::Create || scope == WalletChainScan::Sibling {
                            self.spawn_refresh_balances();
                        }
                        let active_chains = updated_wallet.accounts.iter().map(|acc| acc.chain).collect::<HashSet<_>>().len();
                        if found_any {
                            if errors.is_empty() {
                                self.set_status(format!("Wallet initialized with {active_chains} active chain(s)"), false);
                            } else {
                                self.set_status(format!("Wallet initialized with {active_chains} active chain(s), {} chain warning(s)", errors.len()), true);
                            }
                        } else if updated_wallet.id.chain() == Some(Chain::Ton) {
                            if let Some(error) = errors.first() {
                                self.set_status(format!("V4R2 and W5 addresses are available. TON discovery incomplete: {error}"), true);
                            } else {
                                self.set_status("V4R2 and W5 addresses are ready to receive TON", false);
                            }
                        } else if errors.is_empty() {
                            self.set_status("No active accounts found; kept default chains", false);
                        } else {
                            self.set_status(format!("Chain scan had {} warning(s); kept default chains", errors.len()), true);
                        }
                    }
                    Ok(None) => self.reload_active_wallet_data(),
                    Err(error) if is_active => self.set_status(error, true),
                    Err(error) => self.debug_log.record(LogLevel::Error, format!("Wallet chain discovery · {}", error_reason(&error))),
                }
            }
            BackgroundEvent::PricesLoaded { wallet_id, refresh_id, outcome } => {
                if !self.portfolio.accepts_price_update(refresh_id) {
                    return;
                }
                if let Err(error) = self.store.save_prices(outcome.prices.clone()) {
                    self.portfolio.last_price = None;
                    self.set_status(error, true);
                    return;
                }
                for (key, price) in &outcome.prices {
                    if let Some(id) = AssetId::new(key) {
                        self.statistics.group.update_price(id, *price);
                    }
                }
                let matches_wallet = wallet_id.is_none() || wallet_id.as_ref() == self.portfolio.active_wallet.as_ref().map(|w| &w.id);
                if matches_wallet {
                    self.portfolio.prices = self.store.prices();
                    self.portfolio.apply_price_outcome(self.local_scan_asset(), &outcome);
                    self.debug_log.record_prices("Portfolio", &outcome.errors);
                    self.sort_by_usd_balance();
                    self.clamp_selections();
                    if self.busy_label.is_none()
                        && self.status_message.is_none()
                        && outcome.prices.is_empty()
                        && let Some(first_err) = outcome.errors.values().next()
                    {
                        self.set_status(format!("Price fetch failed: {first_err}"), true);
                    }
                }
            }
            BackgroundEvent::HistoryFound(request, result) => {
                if let Some(Modal::History(history)) = &mut self.modal
                    && let HistoryMode::Loading(task) = &history.mode
                    && task.id() == request
                {
                    history.mode = HistoryMode::Browse;
                    history.status = match result {
                        Err(error) => HistoryStatus::Failed(error),
                        Ok(HistoryFetch {
                            rows,
                            skipped,
                            archive_denied,
                            unavailable_fees,
                        }) => {
                            let count = rows.len();
                            let single = rows.first().filter(|first| rows.iter().all(|row| row.id == first.id)).map(|first| first.id.clone());
                            if let Err(error) = self.store.save_history(&history.wallet_id, &history.asset.id, &history.address, rows, &unavailable_fees) {
                                history.status = HistoryStatus::Failed(format!("History not saved: {error}"));
                                return;
                            }
                            history.rows = self.store.transaction_history(&history.wallet_id, &history.asset.id, &history.address);
                            history.selected = single.and_then(|id| history.rows.iter().position(|row| row.id == id)).unwrap_or_default();
                            HistoryStatus::Complete { matched: count, skipped, archive_denied }
                        }
                    };
                }
            }
            BackgroundEvent::OutputsFound(request, result) => {
                if let Some(Modal::Outputs(picker)) = &mut self.modal
                    && let OutputSource::Network { scan, .. } = &mut picker.source
                    && let PickerScan::Loading(task) = scan
                    && task.id() == request
                {
                    *scan = PickerScan::Finished(result.map(|(coin, outputs)| (Box::new(coin), outputs)));
                }
            }
            BackgroundEvent::TokensFound(request, result) => {
                if let Some(Modal::AddToken { page: AddTokenPage::Find(picker), .. }) = &mut self.modal
                    && let PickerScan::Loading(task) = &picker.scan
                    && task.id() == request
                {
                    picker.scan = PickerScan::Finished(result);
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
            BackgroundEvent::NearAddressesFetched { wallet_id, default_added, result } => {
                self.busy_label = None;
                match result {
                    Ok(discovered) => {
                        let named_added = match self.store.active_wallets().into_iter().find(|w| w.id == wallet_id) {
                            Some(wallet) => match self.wallet_service.add_accounts_counting(&wallet, discovered) {
                                Ok((_, added)) => added,
                                Err(error) => {
                                    self.set_status(error, true);
                                    return;
                                }
                            },
                            None => 0,
                        };
                        self.reload_active_wallet_data();
                        let total_added = default_added + named_added;
                        if total_added > 0 {
                            self.spawn_refresh_balances();
                            self.set_status(format!("Added {total_added} NEAR address(es)"), false);
                        } else {
                            self.set_status("All NEAR addresses are already enabled", false);
                        }
                    }
                    Err(error) => {
                        if default_added > 0 {
                            self.spawn_refresh_balances();
                            self.set_status(format!("Restored Legacy NEAR address. Named address lookup failed: {error}"), true);
                        } else {
                            self.set_status(error, true);
                        }
                    }
                }
            }
            BackgroundEvent::Rechecked(id, wallet, review, result) => {
                if !matches!(self.modal,Some(Modal::CheckingSend(active)) if active==id) {
                    return;
                }
                self.modal = None;
                if self.portfolio.active_wallet.as_ref().is_none_or(|w| w.id != wallet) || !self.wallet_service.is_unlocked() {
                    self.set_status("Wallet changed or locked. Review again", true);
                    return;
                }
                match result {
                    Err(e) => self.set_status(e, true),
                    Ok(fresh) if review.matches_review(&fresh) => self.sign_and_broadcast(fresh),
                    Ok(fresh) => {
                        self.send.reset_review();
                        self.modal = Some(Modal::ConfirmSend { prepared: Box::new(fresh) });
                        self.set_status("Transaction details changed. Review again", true);
                    }
                }
            }
            BackgroundEvent::ContractPrepared(id, wallet, result) => {
                let Some(Modal::Contract(form)) = &mut self.modal else { return };
                if form.pending.as_ref().is_none_or(|task| task.id() != id) {
                    return;
                }
                if self.portfolio.active_wallet.as_ref().is_none_or(|w| w.id != wallet) {
                    self.modal = None;
                    self.set_status("Wallet changed. Open the contract again.", true);
                    return;
                }
                form.pending = None;
                match result {
                    Ok(mut prepared) => {
                        prepared.contract_method = form.method.take();
                        self.send.reset_review();
                        self.modal = Some(Modal::ConfirmSend { prepared: Box::new(prepared) });
                    }
                    Err(error) => form.error = Some(error),
                }
            }
            BackgroundEvent::TransferPrepared(result) => {
                self.busy_label = None;
                if self.tab == Tab::Contacts || matches!(self.modal, Some(Modal::PickRecipient { .. } | Modal::SaveToContact { .. } | Modal::ContactEditor(_) | Modal::RemoveContactAddress { .. })) {
                    self.set_status("Transfer review canceled while editing the recipient", false);
                    return;
                }
                if self.modal.is_some() || self.onboarding.is_some() {
                    return;
                }
                match result {
                    Ok(prepared) => {
                        self.send.reset_review();
                        self.modal = Some(Modal::ConfirmSend { prepared: Box::new(prepared) });
                    }
                    Err(error) => self.set_status(error, true),
                }
            }
            BackgroundEvent::TransferBroadcast { wallet_id, prepared, result } => {
                self.broadcasting = false;
                self.busy_label = None;
                if self.portfolio.active_wallet.as_ref().is_none_or(|w| w.id != wallet_id) || self.onboarding.is_some() || (self.modal.is_some() && !matches!(self.modal, Some(Modal::ConfirmSend { .. }))) {
                    self.notify_activity(if result.is_ok() { "Transaction submitted".into() } else { "Broadcast unresolved. Check the sending wallet".into() });
                    return;
                }
                match result {
                    Ok(hashes) => {
                        let is_activation = matches!(prepared.load_input.input_type, TransactionInputType::Account { .. });
                        if prepared.chain == Chain::Starknet {
                            self.starknet_status.insert(prepared.from_address.clone(), Ok(true));
                        }
                        self.reload_active_wallet_data();
                        let explorer_url = hashes.first().and_then(|hash| self.network.explorer_tx_url(prepared.chain, hash));
                        if !is_activation {
                            self.send.reset_tabs();
                        }
                        self.modal = Some(Modal::SendResult { chain: prepared.chain, hashes, explorer_url });
                        self.set_status(if is_activation { "Account activation broadcast" } else { "Transaction broadcast" }, false);
                        self.spawn_refresh_balances();
                    }
                    Err(error) => self.set_status(error, true),
                }
            }
            BackgroundEvent::StarknetStatusLoaded { address, result } => {
                self.starknet_status.insert(address, result);
            }
            BackgroundEvent::NodesLoaded(nodes) => {
                self.nodes = nodes;
                self.nodes.push(self.monero_node_overview());
                self.sort_node_chains();
                self.sort_available_nodes_by_latency();
                self.clamp_selections();
            }
            BackgroundEvent::NodesChecked { chain, results } => {
                self.busy_label = None;
                let total = results.len();
                let mut ok_count = 0usize;
                let mut fail_count = 0usize;
                let mut fastest_ms: Option<u64> = None;
                let mut first_error: Option<String> = None;
                for (url, res) in results {
                    match &res {
                        Ok(summary) => {
                            ok_count += 1;
                            fastest_ms = Some(fastest_ms.map_or(summary.latency_ms, |best| best.min(summary.latency_ms)));
                        }
                        Err(err) => {
                            self.debug_log.record(LogLevel::Error, format!("Nodes · {chain} RPC check · {}", error_reason(err)));
                            fail_count += 1;
                            if first_error.is_none() {
                                first_error = Some(err.clone());
                            }
                        }
                    }
                    self.node_checks.insert((chain, url), res);
                }
                self.sort_available_nodes_by_latency();
                if self.selected_node_overview().is_some_and(|overview| overview.chain == chain) {
                    self.node_url_index = 0;
                }
                self.clamp_selections();
                self.debug_log.record(LogLevel::Info, format!("Nodes · {chain} · {ok_count}/{total} RPC checks passed"));
                if let Some(fastest) = fastest_ms {
                    if fail_count == 0 {
                        self.set_status(format!("Tested {ok_count}/{total} {chain} RPC(s) (fastest: {fastest} ms)"), false);
                    } else {
                        self.set_status(format!("Tested {ok_count}/{total} {chain} RPC(s) ({fail_count} failed, fastest: {fastest} ms)"), false);
                    }
                } else if let Some(err) = first_error {
                    self.set_status(format!("All {total} {chain} RPC check(s) failed: {err}"), true);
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
        LockPasswordRequirement::for_session(self.store.has_keys(), self.wallet_service.is_unlocked())
    }

    pub fn handle_paste(&mut self, text: &str) {
        if self.lock_if_remembered_unlock_expired() {
            return;
        }
        if let Some(Modal::Search { query, selected, .. }) = &mut self.modal {
            query.extend(text.chars().filter(|c| !c.is_control()));
            *selected = 0;
            return;
        }
        if let Some(Modal::History(history)) = &mut self.modal {
            history.append(text.trim());
            return;
        }
        if self.paste_swap_amount(text) {
            return;
        }
        match &mut self.modal {
            Some(Modal::Contract(form)) => {
                form.append(text.trim_end_matches(['\r', '\n']));
                return;
            }
            Some(Modal::ContactEditor(editor)) => {
                let text = text.trim_end_matches(['\r', '\n']);
                if text.chars().any(char::is_control) {
                    editor.error = Some("Paste a single line of text".into());
                } else if !text.is_empty() {
                    editor.paste(text);
                }
                return;
            }
            Some(Modal::SignMessage { message, field: MessageField::Message, .. }) => {
                message.push_str(text);
                return;
            }
            Some(Modal::VerifyMessage { form, .. }) => {
                let is_message = form.field == MessageField::Message;
                if let Some(input) = form.input() {
                    input.push_str(if is_message { text } else { text.trim() });
                    form.result = None;
                }
                return;
            }
            _ => {}
        }
        let sanitized = Zeroizing::new(text.chars().filter(|ch| *ch != '\r' && *ch != '\n').collect::<String>());
        if sanitized.is_empty() {
            return;
        }

        let pw_req = self.lock_password_requirement();
        if let Some(state) = &mut self.onboarding {
            if state.mode == OnboardingMode::ImportMnemonic && !state.reviewing_address && !matches!(state.mnemonic_field, ImportMnemonicField::Name | ImportMnemonicField::Height) {
                state.invalidate_preview();
            }
            match state.mode {
                OnboardingMode::VerifyBackup => {
                    state.backup_answer = Zeroizing::new(sanitized.trim().to_lowercase());
                }
                OnboardingMode::CreateConfirmPassphrase => {
                    state.bip39_passphrase.push_str(&sanitized);
                }
                OnboardingMode::ImportMnemonic if state.reviewing_address => return,
                OnboardingMode::DeriveWallet => {
                    state.name.push_str(&sanitized);
                    state.error = None;
                }
                OnboardingMode::CreateWallet if state.ton_generation.is_some() => return,
                OnboardingMode::CreateWallet | OnboardingMode::ImportMnemonic => match state.mnemonic_field {
                    ImportMnemonicField::Height => state.append_height(text),
                    ImportMnemonicField::Name => state.name.push_str(&sanitized),
                    ImportMnemonicField::TonWalletId => state.ton_wallet_id.push_str(text.trim()),
                    ImportMnemonicField::ContractCode | ImportMnemonicField::ContractData if state.mnemonic_scheme == Some(MnemonicScheme::Ton(None)) => {
                        let input = if state.mnemonic_field == ImportMnemonicField::ContractCode {
                            &mut state.contract_code
                        } else {
                            &mut state.contract_data
                        };
                        input.extend(text.split_ascii_whitespace());
                        state.error = None;
                    }
                    ImportMnemonicField::ContractCode => state.contract_code.push_str(text.trim()),
                    ImportMnemonicField::ContractData => state.contract_data.push_str(&text.replace(['\r', '\n', '\t'], " ")),
                    ImportMnemonicField::Path => state.append_mnemonic_path(text.trim()),
                    ImportMnemonicField::PhraseGrid => state.paste_into_grid(text),
                    ImportMnemonicField::Bip39Passphrase => state.bip39_passphrase.push_str(&sanitized),
                    ImportMnemonicField::Kind | ImportMnemonicField::Chain | ImportMnemonicField::Scheme | ImportMnemonicField::PhraseType | ImportMnemonicField::WordCount => {}
                },
                OnboardingMode::ImportPrivateKey => match state.key_field {
                    ImportKeyField::Name => state.name.push_str(&sanitized),
                    ImportKeyField::PrivateKey | ImportKeyField::SecondKey => state.edit_import_key(|value| value.push_str(sanitized.trim())),
                    ImportKeyField::Height => state.append_height(text),
                    ImportKeyField::Chain => {}
                },
                OnboardingMode::PickCreateChain | OnboardingMode::PickPrivateKeyChain | OnboardingMode::PickMnemonicChain => {
                    state.chain_search.paste(&sanitized);
                }
                OnboardingMode::LockPassword(_) => match state.lock_field {
                    LockPasswordField::Password if pw_req != LockPasswordRequirement::AlreadyUnlocked => state.passphrase.push_str(&sanitized),
                    LockPasswordField::ConfirmPassword if pw_req == LockPasswordRequirement::CreateNew => state.confirm_passphrase.push_str(&sanitized),
                    _ => {}
                },
                OnboardingMode::Menu | OnboardingMode::CreateShowPhrase | OnboardingMode::ScanningChains => {}
            }
            return;
        }

        if let Some(modal) = &mut self.modal {
            match modal {
                Modal::Unlock { passphrase, remember_focused: false, .. } | Modal::ExportSecretPrompt { passphrase, .. } => {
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
                Modal::Monero {
                    restore,
                    checking: false,
                    rescan,
                    node_height,
                    ..
                } if *rescan || node_height.is_some() => restore.push_str(sanitized.trim()),
                Modal::MoneroNode { url, error, .. } => {
                    url.push_str(sanitized.trim());
                    *error = None;
                }
                Modal::RenameWallet { name, error, .. } | Modal::GroupName { name, error, .. } => {
                    name.push_str(&sanitized);
                    *error = None;
                }
                Modal::ConfirmResetApp { confirmation, .. } => {
                    confirmation.push_str(sanitized.trim());
                }
                Modal::AddToken { page: AddTokenPage::ChainSearch(search), .. } => search.paste(&sanitized),
                Modal::AddToken {
                    token_address,
                    focus_address,
                    page: AddTokenPage::Form,
                    ..
                } if *focus_address => {
                    token_address.push_str(sanitized.trim());
                }
                Modal::AddNode { url, .. } => {
                    url.push_str(sanitized.trim());
                }
                Modal::DisplayCurrency { search, searching: true, selected, .. } => {
                    search.push_str(&sanitized);
                    *selected = 0;
                }
                Modal::ManageChains { filter, filtering, selected } if *filtering => {
                    filter.push_str(&sanitized);
                    *selected = 0;
                }
                _ => {}
            }
            return;
        }

        if self.tab == Tab::Statistics && self.statistics.filtering {
            self.statistics.filter.push_str(&sanitized);
            self.statistics.reset_selection();
            return;
        }

        if self.portfolio_filtering {
            self.portfolio_filter.push_str(&sanitized);
            self.clamp_selections();
            return;
        }

        if self.is_in_send_view() {
            match self.send.focused {
                SendField::Recipient => self.send.edit_recipient().push_str(sanitized.trim()),
                SendField::Amount => {
                    let tab = self.send.tab_mut();
                    if tab.fiat.is_some() {
                        match FiatInput::paste(text) {
                            Ok(amount) => tab.amount = amount,
                            Err(error) => {
                                tab.amount.clear();
                                self.set_status(error, true);
                            }
                        }
                        return;
                    }
                    let filtered: String = sanitized.chars().filter(|ch| ch.is_ascii_digit() || *ch == '.').collect();
                    tab.amount.push_str(&filtered);
                    tab.is_max = false;
                }
                SendField::Memo => self.send.memo.push_str(&sanitized),
                _ => {}
            }
        }
    }

    pub fn copy_requested_secret(&mut self, copy: impl FnOnce(&str) -> &'static str) {
        if let Some(Modal::ExportSecretReveal { kind, selected, secret, copy_status, .. }) = &mut self.modal
            && matches!(copy_status, SecretCopy::Requested)
        {
            let value = match kind {
                WalletSecret::SeedPhrase => Some(secret.as_str()),
                _ => kind.keys(secret).get(*selected).map(|(_, value)| *value),
            };
            *copy_status = match value {
                Some(value) => SecretCopy::Status(copy(value)),
                None => SecretCopy::Idle,
            };
        }
    }

    fn open_search(&mut self) {
        let mut entries = Vec::new();
        for w in self.store.wallets() {
            entries.push(format!("Wallet · {} · {:?}", w.name, w.wallet_type));
            for account in &w.accounts {
                entries.push(format!("Address · {} · {} · {}", w.name, account.chain, account.address));
            }
            for asset in self.store.wallet_assets(&w.id) {
                entries.push(format!("Asset · {} · {} · {} · {}", asset.symbol, asset.name, w.name, asset.id));
            }
            for tx in self.store.wallet_transactions(&w.id) {
                let destinations = if tx.to.is_empty() { tx.output_addresses().join(", ") } else { tx.to };
                entries.push(format!("Transaction · {:?} · {} · {} · {} → {destinations}", tx.state, w.name, tx.id, tx.from));
            }
        }
        for (contact, address) in contact_addresses(&self.store.contacts()) {
            entries.push(format!("Contact · {} · {} · {}", contact.contact.name, address.chain, address.address));
        }
        self.modal = Some(Modal::Search { entries, query: String::new(), selected: 0 });
    }

    pub fn toggle_balance_visibility(&mut self) {
        self.portfolio.balances_hidden = !self.portfolio.balances_hidden;
        if let Err(error) = GemPreferencesStore::set(self.store.as_ref(), BALANCES_HIDDEN.into(), self.portfolio.balances_hidden.to_string()) {
            self.set_status(format!("Could not save balance visibility: {error}"), true);
        }
    }

    pub fn prompt_unlock(&mut self) {
        if self.store.has_keys() && !self.wallet_service.is_unlocked() {
            self.modal = Some(Modal::unlock(None, None));
        }
    }

    pub fn submit_form(&mut self) {
        if self.lock_if_remembered_unlock_expired() || self.broadcasting || self.swap_submitting {
            return;
        }
        if self.onboarding.is_some() {
            self.handle_onboarding_input(Command::Submit.into());
        } else if self.modal.is_some() {
            self.handle_modal_input(Command::Submit.into());
        }
    }

    pub fn navigate_back(&mut self) {
        if let Some(state) = self.onboarding.take() {
            self.onboarding = state.back(&self.store);
        } else if self.modal.is_some() {
            self.handle_modal_input(Command::Back.into());
        } else if self.tab == Tab::Portfolio {
            self.leave_portfolio_screen();
        } else if self.tab == Tab::Statistics {
            self.back_to_main();
        }
    }

    fn leave_portfolio_screen(&mut self) {
        match &self.portfolio_screen {
            PortfolioScreen::Send { symbol, return_chain_index, .. } => {
                self.portfolio_screen = PortfolioScreen::AssetReceive {
                    symbol: symbol.clone(),
                    chain_index: *return_chain_index,
                };
            }
            PortfolioScreen::AssetReceive { .. } => self.portfolio_screen = PortfolioScreen::Overview,
            PortfolioScreen::Overview => self.open_wallets(),
        }
    }

    pub fn handle_input(&mut self, key: Input) {
        if self.lock_if_remembered_unlock_expired() {
            return;
        }
        if key.modifiers.contains(Modifiers::CONTROL) && key.command == Command::Character('c') {
            if self.swap_submitting {
                self.set_status("Wait while the swap is being submitted", true);
            } else {
                self.should_quit = true;
            }
            return;
        }
        if self.swap_submitting && self.modal.is_none() {
            return;
        }

        if self.onboarding.is_some() {
            self.handle_onboarding_input(key);
            return;
        }

        if self.modal.is_some() {
            self.handle_modal_input(key);
            return;
        }

        if self.tab == Tab::Statistics && self.statistics.filtering {
            if handle_inline_filter_input(&mut self.statistics.filter, &mut self.statistics.filtering, key) {
                self.statistics.reset_selection();
            }
            return;
        }

        if self.portfolio_filtering {
            if handle_inline_filter_input(&mut self.portfolio_filter, &mut self.portfolio_filtering, key) {
                self.clamp_selections();
            }
            return;
        }

        if self.node_filtering {
            if handle_inline_filter_input(&mut self.node_filter, &mut self.node_filtering, key) {
                self.node_chain_index = 0;
                self.node_url_index = 0;
                self.node_explorer_index = 0;
                self.node_focus = NodeFocus::Chains;
                self.clamp_selections();
            }
            return;
        }

        // Send view text fields capture typing directly before global hotkeys
        if self.is_in_send_view() && key.command == Command::Character('?') && (matches!(self.send.focused, SendField::Output | SendField::Priority | SendField::Submit) || key.modifiers.contains(Modifiers::CONTROL)) {
            self.modal = Some(Modal::Help);
            return;
        }
        if self.is_in_send_view() && self.handle_send_input(key) {
            return;
        }

        if is_lock_shortcut(key) {
            self.lock_wallet();
            return;
        }

        match key.command {
            Command::Character('q') => self.should_quit = true,
            Command::Character('c') if matches!(self.tab, Tab::Wallets | Tab::Statistics) || (self.tab == Tab::Portfolio && self.portfolio_screen == PortfolioScreen::Overview) => self.open_display_currency(),
            Command::Character('?') => self.modal = Some(Modal::Help),
            Command::Character('V') => self.toggle_balance_visibility(),
            Command::Character('f') if key.modifiers.contains(Modifiers::CONTROL) => self.open_search(),
            Command::Character('U') => {
                if let Some(w) = &self.portfolio.active_wallet
                    && let Some(details) = self.store.uncertain_send(&w.id)
                {
                    self.modal = Some(Modal::ResolveSend {
                        wallet: w.id.clone(),
                        details,
                        confirmation: String::new(),
                    });
                } else {
                    self.set_status("No unresolved broadcast for this wallet", false);
                }
            }
            Command::Character('u') if key.modifiers.is_empty() => self.prompt_unlock(),
            Command::Character('0') if self.debug_log.enabled => self.open_secondary_page(Tab::Debug),
            Command::Character('N') => self.open_secondary_page(Tab::Nodes),
            Command::Character('S') if self.tab != Tab::Statistics => self.open_secondary_page(Tab::Statistics),
            Command::Character('P') => self.open_secondary_page(Tab::Contacts),
            _ => match self.tab {
                Tab::Wallets => self.handle_wallets_input(key),
                Tab::Portfolio => self.handle_portfolio_input(key),
                Tab::Nodes => self.handle_nodes_input(key),
                Tab::Debug if self.debug_log.detail.is_some() => self.debug_log.handle_input(key),
                Tab::Debug if matches!(key.command, Command::Back | Command::Character('h')) => self.back_to_main(),
                Tab::Contacts if key.command == Command::Back => self.back_to_main(),
                Tab::Contacts => self.handle_contacts_input(key),
                Tab::Debug => self.debug_log.handle_input(key),
                Tab::Statistics => {
                    if key.command == Command::Back && self.statistics.detail.is_none() {
                        if !self.statistics.analytics_only && !self.statistics.filter.is_empty() {
                            self.statistics.filter.clear();
                            self.statistics.reset_selection();
                        } else {
                            self.back_to_main();
                        }
                    } else if key.command == Command::Character('g') {
                        self.open_wallet_groups(None);
                    } else if key.command == Command::Character('r') {
                        self.refresh_statistics();
                    } else {
                        self.statistics.handle_input(key, &self.portfolio.wallets, &self.display_rate());
                    }
                }
            },
        }
    }

    pub fn open_secondary_page(&mut self, page: Tab) {
        if matches!(self.tab, Tab::Wallets | Tab::Portfolio) {
            self.main_tab = self.tab;
        }
        if page == Tab::Nodes {
            self.spawn_refresh_nodes();
        } else if page == Tab::Statistics && self.tab != Tab::Statistics {
            self.statistics.detail = None;
            if self.statistics.needs_refresh(&self.portfolio.wallets, &self.store) {
                self.refresh_statistics();
            } else {
                self.statistics.load_monero_wallets(&self.portfolio.wallets, &self.store);
            }
        }
        self.tab = page;
    }

    fn back_to_main(&mut self) {
        if self.portfolio.active_wallet.is_none() || self.main_tab == Tab::Wallets {
            self.open_wallets();
        } else {
            self.tab = Tab::Portfolio;
        }
    }

    pub fn refresh_statistics(&mut self) {
        self.refresh_display_rates();
        self.debug_log.record(LogLevel::Info, "Statistics refresh started");
        self.statistics.refresh(&self.portfolio.wallets, &self.store, self.network.clone(), self.event_tx.clone());
    }

    pub fn send_recipient_network(&self) -> Option<Chain> {
        self.selected_send_asset().map(Asset::chain)
    }

    pub fn wallet_recipient_addresses(&self, wallet: &Wallet, network: Chain) -> Vec<String> {
        match network {
            Chain::Monero => self.store.enabled_monero_address(&wallet.id).into_iter().collect(),
            chain => wallet.accounts.iter().filter(|account| account.chain == chain).map(|account| account.address.clone()).collect(),
        }
    }

    pub fn send_recipients(&self, network: Chain) -> Vec<RecipientChoice> {
        let mut recipients = Vec::new();
        {
            let contacts = self.store.contacts();
            recipients.extend(
                contact_addresses(&contacts)
                    .filter(|(_, address)| address.chain == network && (network != Chain::Monero || address.memo.is_none()))
                    .map(|(contact, address)| RecipientChoice {
                        source: RecipientSource::Contact(contact.contact.id.clone()),
                        name: contact.contact.name.clone(),
                        address: address.address.clone(),
                        memo: address.memo.clone(),
                    }),
            );
        }
        for wallet in self.portfolio.wallets.iter().filter(|wallet| self.portfolio.active_wallet.as_ref().is_none_or(|active| wallet.id != active.id)) {
            recipients.extend(self.wallet_recipient_addresses(wallet, network).into_iter().map(|address| RecipientChoice {
                source: RecipientSource::Wallet(wallet.id.clone()),
                name: wallet.name.clone(),
                address,
                memo: None,
            }));
        }
        recipients
    }

    pub fn recipient_name(&self, network: Chain, address: &str, memo: Option<&str>) -> Option<(&'static str, String)> {
        let address = parse_address(address.trim(), network)?;
        let memo = memo.map(str::trim).filter(|memo| !memo.is_empty());
        if let Some(source @ RecipientSource::Wallet(id)) = &self.send.tab().recipient_source
            && memo.is_none()
            && let Some(wallet) = self.portfolio.wallets.iter().find(|wallet| &wallet.id == id)
            && self
                .wallet_recipient_addresses(wallet, network)
                .iter()
                .any(|candidate| parse_address(candidate.trim(), network).as_deref() == Some(address.as_str()))
        {
            return Some((source.label(), wallet.name.clone()));
        }
        let contacts = self.store.contacts();
        let matches_address = |saved: &primitives::ContactAddress| saved.chain == network && saved.address == address && saved.memo.as_deref() == memo;
        if let Some(source @ RecipientSource::Contact(id)) = &self.send.tab().recipient_source
            && let Some(contact) = contacts.iter().find(|contact| &contact.contact.id == id && contact.addresses.iter().any(matches_address))
        {
            return Some((source.label(), contact.contact.name.clone()));
        }
        let mut matches = contacts.iter().filter(|contact| contact.addresses.iter().any(matches_address));
        let contact = matches.next()?;
        matches.next().is_none().then(|| ("Contact", contact.contact.name.clone()))
    }

    fn open_contact_save(&mut self, recipient: ContactRecipient) {
        self.modal = Some(if self.store.contacts().is_empty() {
            Modal::ContactEditor(Box::new(ContactEditor::new(None, None, Some(recipient))))
        } else {
            Modal::SaveToContact { recipient, selected: 0 }
        });
    }

    pub fn edit_contact(&mut self, action: ContactAction) {
        if action == ContactAction::New {
            self.modal = Some(Modal::ContactEditor(Box::new(ContactEditor::new(None, None, None))));
            return;
        }
        let contacts = self.store.contacts();
        let Some((contact, address)) = contact_addresses(&contacts).nth(self.contact_selected) else { return };
        self.modal = Some(if action == ContactAction::Remove {
            Modal::RemoveContactAddress {
                contact_id: contact.contact.id.clone(),
                address_id: address.id.clone(),
                name: contact.contact.name.clone(),
            }
        } else {
            Modal::ContactEditor(Box::new(ContactEditor::new(Some(contact.clone()), (action == ContactAction::Edit).then_some(address), None)))
        });
    }

    fn handle_contacts_input(&mut self, key: Input) {
        let contacts = self.store.contacts();
        let count = contact_addresses(&contacts).count();
        self.contact_selected = self.contact_selected.min(count.saturating_sub(1));
        let (code, step) = navigation_input(key, self.scroll.visible_rows.get());
        match code {
            Command::Up | Command::Character('k') => self.contact_selected = self.contact_selected.saturating_sub(step),
            Command::Down | Command::Character('j') => self.contact_selected = (self.contact_selected + step).min(count.saturating_sub(1)),
            Command::Character('n') => self.edit_contact(ContactAction::New),
            Command::Submit | Command::Character('l') => self.edit_contact(ContactAction::Edit),
            Command::Character('a') => self.edit_contact(ContactAction::AddAddress),
            Command::Character('d') => self.edit_contact(ContactAction::Remove),
            _ => {}
        }
    }

    pub fn lock_wallet(&mut self) {
        if !self.store.has_keys() {
            self.set_status("No signing wallet to lock", false);
            return;
        }
        self.stop_monero();
        let forgotten = self.wallet_service.lock();
        self.modal = Some(Modal::unlock(None, None));
        if forgotten {
            self.set_status("Wallet locked", false);
        } else {
            self.set_status("Locked here. Could not revoke the saved unlock.", true);
        }
    }

    fn handle_portfolio_input(&mut self, key: Input) {
        let screen = self.portfolio_screen.clone();
        match screen {
            PortfolioScreen::Overview => self.handle_portfolio_overview_input(key),
            PortfolioScreen::AssetReceive { symbol, chain_index } => self.handle_receive_input(key, &self.group_holdings(&symbol), chain_index),
            PortfolioScreen::Send { .. } => {
                if key.command == Command::Back || key.command == Command::Character('h') {
                    self.leave_portfolio_screen();
                }
            }
        }
    }

    fn portfolio_pin_keys(&self, groups: &[PortfolioGroup]) -> Vec<String> {
        let mut keys: Vec<_> = groups.iter().map(|group| group.pin_key.clone()).collect();
        keys.extend(self.filtered_hypercore_tokens().map(|token| format!("defi:{}", token.index)));
        keys
    }

    pub fn refresh_portfolio(&mut self) {
        if self.monero_error.is_some() {
            self.stop_monero();
        }
        self.spawn_refresh_balances();
    }

    pub fn open_manage_chains(&mut self) {
        if !self.can_manage_chains() {
            return;
        }
        if !self.wallet_service.is_unlocked() {
            self.modal = Some(Modal::unlock(Some("Unlock wallet to manage chains".to_string()), None));
        } else {
            self.modal = Some(Modal::ManageChains {
                filter: String::new(),
                filtering: false,
                selected: 0,
            });
        }
    }

    pub fn open_add_token(&mut self, groups: &[PortfolioGroup]) {
        if let Some(chain_index) = self.portfolio_add_token_chain_index(groups) {
            self.modal = Some(Modal::AddToken {
                page: AddTokenPage::Form,
                chain_index,
                token_address: String::new(),
                focus_address: true,
                error: None,
            });
        }
    }

    pub fn toggle_portfolio_pin(&mut self, groups: &[PortfolioGroup]) {
        let Some(wallet) = &self.portfolio.active_wallet else { return };
        let keys = self.portfolio_pin_keys(groups);
        let Some(key) = keys.get(self.portfolio_selected) else { return };
        match self.store.toggle_portfolio_pin(&wallet.id, key) {
            Ok(pins) => self.portfolio.pins = pins,
            Err(error) => {
                self.set_status(error, true);
                return;
            }
        }
        let groups = self.filtered_portfolio_groups();
        let keys = self.portfolio_pin_keys(&groups);
        if let Some(position) = keys.iter().position(|candidate| candidate == key) {
            self.portfolio_selected = position;
        }
    }

    pub fn open_portfolio_group(&mut self, groups: &[PortfolioGroup]) {
        if let Some(group) = groups.get(self.portfolio_selected) {
            self.opened_portfolio_group = Some(group.pin_key.clone());
            self.portfolio_screen = PortfolioScreen::AssetReceive {
                symbol: group.symbol.clone(),
                chain_index: 0,
            };
            self.spawn_check_starknet_status(false);
        }
    }

    fn handle_portfolio_overview_input(&mut self, key: Input) {
        let groups = self.filtered_portfolio_groups();
        let len = groups.len() + self.filtered_hypercore_tokens().count();
        let (code, step) = navigation_input(key, self.scroll.visible_rows.get());
        match code {
            Command::Down | Command::Character('j') if len > 0 => {
                self.portfolio_selected = (self.portfolio_selected + step).min(len - 1);
            }
            Command::Up | Command::Character('k') => {
                self.portfolio_selected = self.portfolio_selected.saturating_sub(step);
            }
            Command::Character('r') => self.refresh_portfolio(),

            Command::Character('p') => self.toggle_portfolio_pin(&groups),
            Command::Character('w') => {
                if let Some(holding) = self.portfolio_swap_holding(&groups) {
                    self.open_swap((holding.asset.id.clone(), holding.address.clone()));
                }
            }
            Command::Character('/') => self.portfolio_filtering = true,
            Command::Back if !self.portfolio_filter.is_empty() => {
                self.portfolio_filter.clear();
                self.clamp_selections();
            }
            Command::Character('a') => self.open_manage_chains(),
            Command::Character('t') => self.open_add_token(&groups),
            Command::Character('d') => {
                if let Some(group) = groups.get(self.portfolio_selected) {
                    self.remove_portfolio_group(group);
                }
            }
            Command::Submit | Command::Character('l') => self.open_portfolio_group(&groups),
            Command::Character('h') | Command::Back => self.open_wallets(),
            _ => {}
        }
    }

    fn open_monero_outputs(&mut self) {
        let Some(saved) = self.active_monero_wallet() else { return };
        let Some(wallet) = &self.portfolio.active_wallet else { return };
        if !self.wallet_service.is_unlocked() || !self.monero_synchronized(&saved) {
            self.set_status("Unlock and sync Monero to view outputs.", true);
            return;
        }
        self.modal = Some(Modal::Outputs(Box::new(OutputPicker {
            wallet_id: wallet.id.clone(),
            source: OutputSource::Monero {
                address: saved.address,
                outputs: saved.scan.unspent_outputs(),
            },
            selected: 0,
        })));
    }

    fn open_monero_rescan(&mut self) {
        if let Some(wallet) = &self.portfolio.active_wallet
            && self.wallet_service.is_unlocked()
        {
            self.modal = Some(Modal::Monero {
                wallet_id: wallet.id.clone(),
                restore: String::new(),
                checking: false,
                rescan: true,
                error: None,
                node_height: None,
            });
        } else {
            self.set_status("Unlock your wallet to rescan Monero", true);
        }
    }

    fn open_monero_send(&mut self, screen: PortfolioScreen) {
        let Some(wallet) = self.portfolio.active_wallet.as_ref().filter(|_| self.wallet_service.is_unlocked()) else {
            self.set_status("Unlock your wallet to send XMR", true);
            return;
        };
        self.send = SendFormState::default();
        self.portfolio_screen = screen;
        if let Some(pending) = self.store.pending_monero_transfer(&wallet.id) {
            self.modal = Some(Modal::MoneroSend(MoneroSendState::Pending {
                hash: pending.hash,
                sending: false,
                status: None,
            }));
        }
    }

    fn prepare_monero_send(&mut self, asset: &Asset, payments: Vec<TransactionUtxoInput>) -> Result<MoneroSendState, String> {
        let wallet = self.portfolio.active_wallet.as_ref().ok_or("No active wallet")?;
        if self.store.pending_monero_hash(&wallet.id).is_some() {
            return Err("A previous Monero transaction is still pending for this address".into());
        }
        let recipient = payments.first().map_or_else(|| self.send.tab().recipient.trim().to_owned(), |p| p.address.clone());
        if !monero_transfer::validate_recipient(&recipient) {
            return Err("Enter a valid Monero mainnet address".into());
        }
        let amount = if !payments.is_empty() {
            monero_transfer::TransferAmount::Batch(payments)
        } else if self.send.tab().is_max {
            monero_transfer::TransferAmount::Max
        } else {
            let amount = u64::try_from(self.send_value(self.send.tab(), &asset.id, asset.decimals)?).map_err(|_| "Amount exceeds the Monero transfer limit")?;
            monero_transfer::TransferAmount::Exact(amount)
        };
        let saved = self.active_monero_wallet().ok_or("No enabled Monero wallet")?;
        if !self.monero_synchronized(&saved) {
            return Err("Monero must finish syncing before sending".into());
        }
        let (address, scanner) = self.wallet_service.monero_account(wallet)?;
        if saved.address != address {
            return Err("Stored Monero address does not match this wallet".into());
        }
        let node_url = self.monero_node_url();
        self.monero_send_request = self.monero_send_request.wrapping_add(1);
        let request = self.monero_send_request;
        let tx = self.event_tx.clone();
        let task = tokio::spawn(async move {
            let result = monero_transfer::prepare_transfer(&monero_client(&node_url), scanner, &saved.scan, recipient, amount)
                .await
                .map(Box::new)
                .map_err(|error| error.to_string());
            let _ = tx.send(BackgroundEvent::MoneroTransferPrepared { request, node_url, result });
        });
        Ok(MoneroSendState::Preparing { request, task })
    }

    fn sign_monero_send(&mut self, prepared: PreparedMoneroTransfer, node_url: String) -> Result<MoneroSendState, String> {
        let wallet = self.portfolio.active_wallet.as_ref().ok_or("No active wallet")?;
        let saved = self.active_monero_wallet().ok_or("No enabled Monero wallet")?;
        if node_url != self.monero_node_url() || !self.monero_synchronized(&saved) {
            return Err("Monero sync or node changed. Review the transfer again.".into());
        }
        let (address, scanner) = self.wallet_service.monero_account(wallet)?;
        if saved.address != address {
            return Err("Stored Monero address does not match this wallet".into());
        }
        self.monero_send_request = self.monero_send_request.wrapping_add(1);
        let request = self.monero_send_request;
        let wallet_id = wallet.id.clone();
        let tx = self.event_tx.clone();
        tokio::task::spawn_blocking(move || {
            let result = prepared.sign(&scanner, &saved.scan).map_err(|error| error.to_string());
            let _ = tx.send(BackgroundEvent::MoneroTransferSigned { request, wallet_id, node_url, result });
        });
        Ok(MoneroSendState::Signing { request })
    }

    fn broadcast_monero_send(&self, wallet_id: WalletId, signed: SignedMoneroTransfer, node_url: String) {
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let client = monero_client(&node_url);
            let result = monero_transfer::broadcast(&client, &signed).await.map_err(|error| error.to_string());
            let _ = tx.send(BackgroundEvent::MoneroTransferBroadcast { wallet_id, hash: signed.hash, result });
        });
    }

    fn handle_monero_send_input(&mut self, key: Input, state: MoneroSendState) {
        if is_lock_shortcut(key) {
            if let MoneroSendState::Preparing { task, .. } = state {
                task.abort();
            }
            self.lock_wallet();
            return;
        }
        let state = match state {
            MoneroSendState::Preparing { request, task } => {
                if key.command == Command::Back {
                    task.abort();
                    return;
                }
                MoneroSendState::Preparing { request, task }
            }
            MoneroSendState::Confirm { prepared, node_url } => match key.command {
                Command::Back => return,
                Command::Submit => match self.sign_monero_send(*prepared, node_url) {
                    Ok(state) => state,
                    Err(error) => {
                        self.set_status(error, true);
                        return;
                    }
                },
                _ => MoneroSendState::Confirm { prepared, node_url },
            },
            MoneroSendState::Signing { request } => {
                if key.command == Command::Back {
                    return;
                }
                MoneroSendState::Signing { request }
            }
            MoneroSendState::Pending { hash, mut sending, mut status } => {
                match key.command {
                    Command::Back if !sending => {
                        self.leave_portfolio_screen();
                        return;
                    }
                    Command::Character('y') => self.pending_copy = Some(gem_encoding::encode_hex(hash)),
                    Command::Character('r') if !sending => {
                        let Some(wallet) = self.portfolio.active_wallet.as_ref().filter(|_| self.wallet_service.is_unlocked()) else { return };
                        if let Some(signed) = self.store.pending_monero_transfer(&wallet.id).filter(|signed| signed.hash == hash) {
                            self.broadcast_monero_send(wallet.id.clone(), signed, self.monero_node_url());
                            sending = true;
                            status = None;
                        } else {
                            self.set_status("Monero transaction is confirmed", false);
                            self.leave_portfolio_screen();
                            return;
                        }
                    }
                    _ => {}
                }
                MoneroSendState::Pending { hash, sending, status }
            }
        };
        self.modal = Some(Modal::MoneroSend(state));
    }

    fn remove_portfolio_group(&mut self, group: &PortfolioGroup) {
        if let [holding] = group.holdings.as_slice()
            && holding.asset.chain().requires_local_scan()
        {
            self.remove_receive_holding(holding);
            return;
        }
        let mut removed_count = 0usize;
        let mut disabled_native = false;
        let mut last_error: Option<String> = None;

        for holding in &group.holdings {
            let Some(wallet) = self.portfolio.active_wallet.clone() else {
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

    pub fn unsupported_contract(&self, holding: &ChainHolding) -> bool {
        match holding.asset.chain() {
            Chain::Starknet => self.starknet_account_types.get(&holding.address) == Some(&None),
            Chain::Ton => self.portfolio.active_wallet.as_ref().is_some_and(|wallet| {
                wallet.wallet_type == WalletType::Single
                    && wallet
                        .accounts
                        .iter()
                        .any(|account| account.chain == Chain::Ton && account.address == holding.address && ton_wallet_version(account, self.store.ton_wallet_id(&wallet.id, &account.address)).is_none())
            }),
            _ => false,
        }
    }

    fn toggle_output(&mut self, picker: &mut OutputPicker) -> Result<(), String> {
        if self.portfolio.active_wallet.as_ref().is_none_or(|wallet| wallet.id != picker.wallet_id) {
            return Err("Wallet changed. Reopen UTXOs.".into());
        }
        match &mut picker.source {
            OutputSource::Network {
                address,
                scan: PickerScan::Finished(Ok((coin, outputs))),
                ..
            } => {
                self.store.toggle_frozen(&picker.wallet_id, address, coin.as_ref().clone(), outputs, picker.selected)?;
                self.reload_active_wallet_data();
                self.portfolio.outputs_changed_during_refresh.insert((coin.asset_id.chain, address.clone()));
            }
            OutputSource::Network { .. } => return Err("Outputs unavailable".into()),
            OutputSource::Monero { address, outputs } => {
                if !self.wallet_service.is_unlocked() || !self.active_monero_wallet().is_some_and(|saved| self.monero_synchronized(&saved)) {
                    return Err("Unlock and sync Monero to change outputs.".into());
                }
                let output = outputs.get_mut(picker.selected).ok_or("No output selected")?;
                self.store.toggle_monero_output(&picker.wallet_id, address, output)?;
                output.frozen = !output.frozen;
            }
        }
        self.statistics.invalidate_wallets();
        Ok(())
    }

    fn open_outputs(&mut self, asset: &Asset, address: &str) {
        if asset.chain() == Chain::Monero {
            return self.open_monero_outputs();
        }
        let Some(wallet) = &self.portfolio.active_wallet else { return };
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        let request_address = address.to_string();
        let chain = asset.chain();
        let task = tokio::spawn(async move {
            let result = network.fetch_outputs(chain, request_address).await;
            let _ = tx.send(BackgroundEvent::OutputsFound(tokio::task::id(), result));
        });
        self.modal = Some(Modal::Outputs(Box::new(OutputPicker {
            wallet_id: wallet.id.clone(),
            source: OutputSource::Network {
                asset: asset.clone(),
                address: address.to_string(),
                scan: PickerScan::Loading(task),
            },
            selected: 0,
        })));
    }

    pub fn can_sign_holding(&mut self, selected: &ChainHolding) -> bool {
        if self.portfolio.active_wallet.as_ref().is_some_and(|wallet| wallet.wallet_type == WalletType::View) {
            self.set_status("Watch-only wallet. Signing and derivation are unavailable.", true);
            return false;
        }
        if self.unsupported_contract(selected) {
            let message = if selected.asset.chain() == Chain::Ton {
                "Unknown TON contract. Signing is disabled."
            } else {
                "Unknown Starknet contract. Signing and activation are disabled."
            };
            self.set_status(message, true);
            return false;
        }
        true
    }

    fn handle_receive_input(&mut self, key: Input, holdings: &[ChainHolding], chain_index: usize) {
        let current_index = chain_index.min(holdings.len().saturating_sub(1));
        let Some(selected) = holdings.get(current_index) else {
            self.portfolio_screen = PortfolioScreen::Overview;
            return;
        };
        let monero = selected.asset.chain() == Chain::Monero;
        if matches!(key.command, Command::Character('s' | 'w' | 'A' | 'f' | 'e')) && !self.can_sign_holding(selected) {
            return;
        }
        let (code, step) = navigation_input(key, self.scroll.visible_rows.get());
        match code {
            Command::Back | Command::Character('h') => self.leave_portfolio_screen(),
            Command::Down | Command::Up | Command::Character('j' | 'k') => {
                if let PortfolioScreen::AssetReceive { chain_index, .. } = &mut self.portfolio_screen {
                    *chain_index = if matches!(code, Command::Down | Command::Character('j')) {
                        (current_index + step).min(holdings.len() - 1)
                    } else {
                        current_index.saturating_sub(step)
                    };
                    self.spawn_check_starknet_status(false);
                }
            }
            Command::Character('t') if key.modifiers.is_empty() => self.open_history(selected),
            Command::Character('c') if key.modifiers.is_empty() && selected.supports_outputs() => self.open_outputs(&selected.asset, &selected.address),
            Command::Character('e') if key.modifiers.is_empty() => {
                let network = selected.asset.chain();
                if gemstone::execution::supports_execution(network) {
                    self.modal = Some(Modal::Contract(Box::new(ContractForm::new(network, selected.address.clone()))));
                }
            }
            Command::Character('s') if key.modifiers.is_empty() => self.open_receive_send(selected, current_index),
            Command::Character('w') if !monero && self.can_swap_from(&selected.asset.id, &selected.address) => self.open_swap((selected.asset.id.clone(), selected.address.clone())),
            Command::Character('R') if monero => self.open_monero_rescan(),
            Command::Character('r') if monero => {
                if self.monero_error.is_some() {
                    self.stop_monero();
                }
                self.spawn_refresh_prices();
            }
            Command::Character('r') => {
                self.spawn_refresh_balances();
                self.spawn_check_starknet_status(true);
            }
            Command::Character('A') => self.handle_activate_account(selected),
            Command::Character('f') if key.modifiers.is_empty() && !monero => self.handle_add_receive_addresses(holdings, current_index),
            Command::Character('y') => {
                self.pending_copy = Some(selected.address.clone());
                let message = if monero { "Copied address via OSC 52".into() } else { format!("Copied {} address via OSC 52", selected.address) };
                self.set_status(message, false);
            }
            Command::Character('d') if !monero || key.modifiers.is_empty() => self.remove_receive_holding(selected),
            _ => {}
        }
    }

    pub fn open_history(&mut self, selected: &ChainHolding) {
        let Some(wallet) = &self.portfolio.active_wallet else { return };
        if selected.asset.chain() == Chain::Monero {
            if !self.wallet_service.is_unlocked() {
                self.set_status("Unlock to view Monero history.", true);
                return;
            }
            self.modal = Some(Modal::MoneroHistory {
                wallet_id: wallet.id.clone(),
                address: selected.address.clone(),
                transfers: self.store.monero_history(&wallet.id, &selected.address),
                selected: 0,
            });
            return;
        }
        self.modal = Some(Modal::History(Box::new(TransactionHistory {
            wallet_id: wallet.id.clone(),
            rows: self.store.transaction_history(&wallet.id, &selected.asset.id, &selected.address),
            asset: selected.asset.clone(),
            address: selected.address.clone(),
            selected: 0,
            mode: HistoryMode::Browse,
            status: HistoryStatus::Idle,
        })));
    }

    pub fn fetch_history(&mut self, hash: Option<&str>) {
        let Some(Modal::History(history)) = &mut self.modal else { return };
        if !matches!(history.mode, HistoryMode::Browse) {
            return;
        }
        let request = match hash.map(str::trim) {
            Some(hash) if hash.is_empty() || !valid_history_input(history.asset.chain(), 0, hash) => {
                history.status = HistoryStatus::Failed("Invalid hash input".into());
                return;
            }
            Some(hash) if history.rows.iter().any(|row| crate::network::matches_history_hash(history.asset.chain(), &row.id.hash, hash)) => {
                history.status = HistoryStatus::AlreadySaved;
                return;
            }
            Some(hash) => HistoryRequest::Hash(hash.to_owned()),
            None => HistoryRequest::Address,
        };
        history.lookup(&self.network, &self.event_tx, request);
    }

    pub fn open_receive_send(&mut self, selected: &ChainHolding, current_index: usize) {
        let PortfolioScreen::AssetReceive { symbol, .. } = &self.portfolio_screen else { return };
        let screen = PortfolioScreen::Send {
            asset_id: selected.asset.id.clone(),
            symbol: symbol.clone(),
            return_chain_index: current_index,
        };
        if selected.asset.chain() == Chain::Monero {
            return self.open_monero_send(screen);
        }
        if self.send.tab_count() > 1 {
            self.send.reset_tabs();
        }
        if self.portfolio.assets.iter().any(|item| item.id == selected.asset.id) {
            if self.send.tab_mut().fiat.take().is_some() {
                self.send.tab_mut().amount.clear();
            }
            self.send.tab_mut().is_max = false;
        }
        self.send.from_address = selected.address.clone();
        self.send.focused = SendField::Recipient;
        self.portfolio_screen = screen;
    }

    fn remove_receive_holding(&mut self, selected: &ChainHolding) {
        let Some(wallet) = self.portfolio.active_wallet.clone() else { return };
        if selected.asset.chain() == Chain::Monero {
            self.toggle_monero(wallet);
            if !self.monero_enabled() {
                self.portfolio_screen = PortfolioScreen::Overview;
            }
            return;
        }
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

    pub fn spawn_check_starknet_status(&mut self, force: bool) {
        let Some(holding) = self.receive_selected_holding() else {
            return;
        };
        if holding.asset.chain() != Chain::Starknet {
            return;
        }
        if !force && matches!(self.starknet_status.get(&holding.address), Some(Ok(_))) {
            return;
        }
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        let address = holding.address;
        tokio::spawn(async move {
            let result = network.fetch_starknet_account_deployed(address.clone()).await;
            let _ = tx.send(BackgroundEvent::StarknetStatusLoaded { address, result });
        });
    }

    pub fn ton_account_active(&self, holding: &ChainHolding) -> bool {
        matches!(self.portfolio.holding_balance_status(&holding.asset, &holding.address), FetchStatus::Success) && self.portfolio.holding_balance(&holding.asset, &holding.address).is_some_and(|balance| balance.is_active)
    }

    fn handle_activate_account(&mut self, holding: &ChainHolding) {
        let chain = holding.asset.chain();
        let (name, deployed) = match chain {
            Chain::Starknet => ("Starknet", matches!(self.starknet_status.get(&holding.address), Some(Ok(true)))),
            Chain::Ton if holding.asset.id.is_native() => ("TON", self.ton_account_active(holding)),
            _ => return,
        };
        let Some(wallet) = self.portfolio.active_wallet.clone() else {
            return;
        };
        if deployed {
            self.set_status(format!("{name} account is already deployed"), false);
            return;
        }
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        let from_address = holding.address.clone();
        let priority = self.send.priority;
        self.busy_label = Some(format!("Preparing {name} activation..."));
        tokio::spawn(async move {
            let result = network.prepare_activation(&wallet, chain, &from_address, priority).await;
            let _ = tx.send(BackgroundEvent::TransferPrepared(result));
        });
    }

    fn prompt_unlock_modal(&mut self, message: impl Into<String>) {
        self.modal = Some(Modal::unlock(Some(message.into()), None));
    }

    fn apply_added_addresses_result(&mut self, result: Result<(Wallet, usize), String>, empty_msg: &str, label: &str) {
        match result {
            Ok((_, 0)) => self.set_status(empty_msg, false),
            Ok((_, added)) => {
                self.reload_active_wallet_data();
                self.spawn_refresh_balances();
                self.set_status(format!("Added {added} {label}"), false);
            }
            Err(err) => self.set_status(err, true),
        }
    }

    fn handle_add_receive_addresses(&mut self, holdings: &[ChainHolding], current_index: usize) {
        if holdings.get(current_index).is_some_and(|holding| holding.asset.chain() == Chain::Starknet) {
            if let Some(wallet) = self.portfolio.active_wallet.clone().filter(|wallet| wallet.wallet_type != WalletType::View) {
                if !self.wallet_service.is_unlocked() {
                    self.prompt_unlock_modal("Unlock wallet to derive Starknet account addresses");
                    return;
                }
                let result = self.wallet_service.add_missing_starknet_addresses(&wallet);
                self.apply_added_addresses_result(result, "All Starknet account addresses are already enabled", "Starknet account address(es)");
            }
        } else if holdings.iter().any(|h| is_bitcoin_address_chain(h.asset.chain())) {
            if !self.wallet_service.is_unlocked() {
                self.prompt_unlock_modal("Unlock wallet to derive Bitcoin address types");
                return;
            }
            if let Some(wallet) = self.portfolio.active_wallet.clone() {
                let target_chain = holdings
                    .get(current_index)
                    .map(|h| h.asset.chain())
                    .filter(|c| is_bitcoin_address_chain(*c))
                    .or_else(|| holdings.iter().find(|h| is_bitcoin_address_chain(h.asset.chain())).map(|h| h.asset.chain()))
                    .unwrap_or(Chain::Bitcoin);
                let result = self.wallet_service.add_missing_bitcoin_addresses_for_chain(&wallet, target_chain);
                self.apply_added_addresses_result(result, "All Bitcoin address types are already enabled", "Bitcoin address type(s)");
            }
        } else if holdings.iter().any(|h| h.asset.chain() == Chain::Ton) {
            if !self.wallet_service.is_unlocked() {
                self.prompt_unlock_modal("Unlock wallet to derive TON wallet addresses");
                return;
            }
            if let Some(wallet) = self.portfolio.active_wallet.clone() {
                let result = self.wallet_service.add_missing_ton_addresses(&wallet);
                self.apply_added_addresses_result(result, "Both TON wallet addresses are already enabled", "TON wallet address(es)");
            }
        } else if let Some(holding) = holdings.iter().find(|holding| supports_legacy_substrate_derivation(holding.asset.chain())) {
            let chain = holding.asset.chain();
            let name = &holding.asset.name;
            if !self.wallet_service.is_unlocked() {
                self.prompt_unlock_modal(format!("Unlock wallet to derive {name} address types"));
                return;
            }
            if let Some(wallet) = self.portfolio.active_wallet.clone() {
                let result = self.wallet_service.add_missing_substrate_addresses(&wallet, chain);
                self.apply_added_addresses_result(result, &format!("All {name} address types are already enabled"), &format!("{name} address type(s)"));
            }
        } else if holdings.iter().any(|h| h.asset.chain() == Chain::Near)
            && let Some(wallet) = self.portfolio.active_wallet.clone()
        {
            let has_default = wallet.accounts.iter().any(|account| account.chain == Chain::Near && is_implicit_address(&account.address));
            let (wallet_for_discovery, default_added) = if has_default {
                (wallet, 0)
            } else if !self.wallet_service.is_unlocked() {
                self.prompt_unlock_modal("Unlock wallet to derive the Legacy NEAR address");
                return;
            } else {
                match self.wallet_service.add_missing_near_default_address(&wallet) {
                    Ok((updated, added)) => {
                        if added > 0 {
                            self.reload_active_wallet_data();
                        }
                        (updated, added)
                    }
                    Err(err) => {
                        self.set_status(err, true);
                        return;
                    }
                }
            };

            let network = self.network.clone();
            let tx = self.event_tx.clone();
            let wallet_id = wallet_for_discovery.id.clone();
            let accounts = wallet_for_discovery.accounts;
            self.busy_label = Some("Fetching NEAR addresses...".to_string());
            tokio::spawn(async move {
                let result = network.discover_near_accounts(&accounts).await;
                let _ = tx.send(BackgroundEvent::NearAddressesFetched { wallet_id, default_added, result });
            });
        }
    }

    pub fn supports_payments(&self) -> bool {
        self.selected_send_asset().is_some_and(supports_outputs)
    }

    fn tab_payment(&self, tab: &SendTab) -> Result<TransactionUtxoInput, (SendField, &'static str)> {
        if tab.is_max {
            return Err((SendField::Amount, "Enter an exact crypto amount for each payment"));
        }
        let asset = self.selected_send_asset().ok_or((SendField::Recipient, "No asset selected"))?;
        let invalid = if asset.chain() == Chain::Monero { "Enter a valid Monero mainnet address" } else { "Invalid recipient address" };
        let address = parse_address(tab.recipient.trim(), asset.chain()).ok_or((SendField::Recipient, invalid))?;
        let value = self.send_value(tab, &asset.id, asset.decimals).map_err(|e| (SendField::Amount, e))?;
        Ok(TransactionUtxoInput::new(address, value))
    }

    fn send_payments(&mut self) -> Result<Vec<TransactionUtxoInput>, String> {
        if self.send.tab_count() == 1 {
            return Ok(Vec::new());
        }
        if !self.supports_payments() {
            return Err("Network does not support multiple recipients".into());
        }
        let mut payments = Vec::with_capacity(self.send.tab_count());
        for (index, tab) in self.send.tabs.iter().enumerate() {
            match self.tab_payment(tab) {
                Ok(payment) => payments.push(payment),
                Err((field, error)) => {
                    self.send.selected = index;
                    self.send.focused = field;
                    return Err(format!("Output {} · {error}", index + 1));
                }
            }
        }
        Ok(payments)
    }

    fn handle_send_input(&mut self, key: Input) -> bool {
        let monero = self.send_recipient_network() == Some(Chain::Monero);
        let plain_key = key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT;
        let count = self.send.tab_count();
        if self.send.focused == SendField::Output && key.modifiers.is_empty() && matches!(key.command, Command::Left | Command::Right) {
            let step = if key.command == Command::Left { count - 1 } else { 1 };
            self.send.selected = (self.send.selected + step) % count;
            return true;
        }
        if key.modifiers == Modifiers::CONTROL
            && let Some(network) = self.send_recipient_network()
        {
            match key.command {
                Command::Character('a') if self.supports_payments() => {
                    self.send.tabs.push(SendTab::default());
                    self.send.selected = count;
                    self.send.focused = SendField::Recipient;
                    return true;
                }
                Command::Character('d') if self.supports_payments() => {
                    if count > 1 {
                        self.send.tabs.remove(self.send.selected);
                        self.send.selected = self.send.selected.min(count - 2);
                    }
                    return true;
                }
                Command::Character('p') => {
                    self.modal = Some(Modal::PickRecipient {
                        network,
                        choices: self.send_recipients(network),
                        selected: 0,
                    });
                    return true;
                }
                Command::Character('s') => {
                    self.open_contact_save(ContactRecipient {
                        chain: network,
                        address: self.send.tab().recipient.clone(),
                        memo: if monero { String::new() } else { self.send.memo.clone() },
                    });
                    return true;
                }
                _ => {}
            }
        }
        let is_text_field = matches!(self.send.focused, SendField::Recipient | SendField::Amount | SendField::Memo);
        if is_ctrl_u(key) && is_text_field {
            match self.send.focused {
                SendField::Recipient => self.send.edit_recipient().clear(),
                SendField::Amount => {
                    self.send.tab_mut().amount.clear();
                    self.send.tab_mut().is_max = false;
                }
                SendField::Memo => self.send.memo.clear(),
                _ => {}
            }
            return true;
        }

        if is_text_field && plain_key {
            match key.command {
                Command::Character(ch) => {
                    match self.send.focused {
                        SendField::Recipient => self.send.edit_recipient().push(ch),
                        SendField::Amount => {
                            if ch == 'f' && key.modifiers.is_empty() {
                                let id = self.selected_send_asset().map(|asset| asset.id.clone());
                                self.send.tab_mut().fiat = if self.send.tab().fiat.is_some() { None } else { id.map(|id| FiatInput::new(self, id)) };
                                self.send.tab_mut().amount.clear();
                                self.send.tab_mut().is_max = false;
                            } else if ch == 'm' && key.modifiers.is_empty() {
                                self.fill_max_send_amount();
                            } else if ch.is_ascii_digit() || ch == '.' || (self.send.tab().fiat.is_some() && matches!(ch, ',' | '-' | '+' | 'e' | 'E')) {
                                self.send.tab_mut().amount.push(ch);
                                self.send.tab_mut().is_max = false;
                            }
                        }
                        SendField::Memo => self.send.memo.push(ch),
                        _ => {}
                    }
                    return true;
                }
                Command::Erase => {
                    match self.send.focused {
                        SendField::Recipient => {
                            self.send.edit_recipient().pop();
                        }
                        SendField::Amount => {
                            self.send.tab_mut().amount.pop();
                            self.send.tab_mut().is_max = false;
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

        match key.command {
            Command::Down | Command::NextField => {
                self.send.move_focus(true, self.supports_payments(), monero);
                true
            }
            Command::Up | Command::PreviousField => {
                self.send.move_focus(false, self.supports_payments(), monero);
                true
            }
            Command::Left | Command::Right | Command::Character(' ') if self.send.focused == SendField::Priority => {
                self.send.priority = match self.send.priority {
                    FeePriority::Normal => FeePriority::Fast,
                    FeePriority::Fast => FeePriority::Normal,
                };
                true
            }
            Command::Character('m') if key.modifiers.is_empty() && matches!(self.send.focused, SendField::Priority | SendField::Submit) => {
                self.fill_max_send_amount();
                true
            }
            Command::Submit => {
                if self.send.focused == SendField::Submit {
                    self.submit_send_form();
                } else {
                    self.send.move_focus(true, self.supports_payments(), monero);
                }
                true
            }
            _ => false,
        }
    }

    fn fill_max_send_amount(&mut self) {
        if self.send.tab_count() > 1 {
            self.set_status("Max requires a single recipient", true);
            return;
        }
        if self.send_recipient_network() == Some(Chain::Monero) {
            self.send.tab_mut().fiat = None;
            self.send.tab_mut().amount.clear();
            self.send.tab_mut().is_max = true;
            return;
        }
        if let Some(asset) = self.selected_send_asset().cloned() {
            let formatted = self.format_send_balance(&asset);
            if formatted != "-" {
                self.send.tab_mut().fiat = None;
                self.send.tab_mut().amount = formatted;
                self.send.tab_mut().is_max = !asset.id.is_token();
            }
        }
    }

    pub fn send_value(&self, tab: &SendTab, asset: &AssetId, decimals: u32) -> Result<num_bigint::BigUint, &'static str> {
        if let Some(fiat) = &tab.fiat {
            return fiat.value(self, &tab.amount, asset, decimals);
        }
        BigNumberFormatter::value_from_amount_exact(tab.amount.trim(), decimals)
            .ok()
            .filter(|value| *value > num_bigint::BigUint::ZERO)
            .ok_or("Enter a valid positive amount")
    }

    pub fn send_total(&self, asset: &AssetId, decimals: u32) -> num_bigint::BigUint {
        self.send.tabs.iter().filter_map(|tab| self.send_value(tab, asset, decimals).ok()).sum()
    }

    pub fn prepare_transfer(&mut self, recipient: &str, amount: Option<&str>, memo: &str, priority: FeePriority) {
        if !self.is_in_send_view() || self.modal.is_some() || self.broadcasting || self.swap_submitting {
            return;
        }
        *self.send.edit_recipient() = recipient.trim().to_owned();
        let tab = self.send.tab_mut();
        tab.is_max = false;
        tab.fiat = None;
        match amount {
            Some(value) => tab.amount = value.to_owned(),
            None => {
                tab.amount.clear();
                self.fill_max_send_amount();
            }
        }
        self.send.memo = memo.to_owned();
        self.send.priority = priority;
        self.submit_send_form();
    }

    fn submit_send_form(&mut self) {
        let payments = match self.send_payments() {
            Ok(payments) => payments,
            Err(error) => {
                self.set_status(error, true);
                return;
            }
        };
        let Some(asset) = self.selected_send_asset().cloned() else {
            self.set_status("No asset selected", true);
            return;
        };
        if asset.chain() == Chain::Monero {
            match self.prepare_monero_send(&asset, payments) {
                Ok(state) => self.modal = Some(Modal::MoneroSend(state)),
                Err(error) => self.set_status(error, true),
            }
            return;
        }
        let Some(wallet) = self.portfolio.active_wallet.clone() else {
            self.set_status("No active wallet", true);
            return;
        };
        let recipient = payments.first().map_or_else(|| self.send.tab().recipient.trim().to_string(), |p| p.address.clone());
        if !validate_address(&recipient, asset.chain()) {
            self.set_status(format!("Invalid {} recipient address", asset.chain()), true);
            return;
        }
        let value = if !payments.is_empty() {
            payments.iter().map(|p| &p.value).sum()
        } else {
            match self.send_value(self.send.tab(), &asset.id, asset.decimals) {
                Ok(value) => value,
                Err(error) => {
                    self.set_status(error, true);
                    return;
                }
            }
        };

        let memo = Some(self.send.memo.trim().to_string()).filter(|text| !text.is_empty());
        let from_address = (!self.send.from_address.is_empty()).then(|| self.send.from_address.clone());
        let is_max = self.send.tab().is_max;
        let priority = self.send.priority;
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        self.busy_label = Some(format!("Preparing {} transfer...", asset.symbol));

        tokio::spawn(async move {
            let result = network
                .prepare_transfer(
                    &wallet,
                    TransferRequest {
                        asset,
                        from_address: from_address.as_deref(),
                        recipient: &recipient,
                        value,
                        memo,
                        is_max_value: is_max,
                        priority,
                        payments,
                    },
                )
                .await;
            let _ = tx.send(BackgroundEvent::TransferPrepared(result));
        });
    }

    pub fn select_node_option(&mut self) {
        let selected_monero = matches!(self.filtered_nodes().get(self.node_chain_index), Some(Chain::Monero));
        match self.node_focus {
            NodeFocus::Chains => self.node_focus = NodeFocus::Group(NodeGroup::Rpc),
            NodeFocus::Group(NodeGroup::Rpc) => self.node_focus = NodeFocus::RpcList,
            NodeFocus::Group(NodeGroup::Explorer) => self.node_focus = NodeFocus::ExplorerList,
            NodeFocus::RpcList if selected_monero => self.edit_monero_node(),
            NodeFocus::RpcList => {
                if let Some(overview) = self.selected_node_overview()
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
            NodeFocus::ExplorerList if selected_monero => {
                self.pending_copy = Some(MONERO_EXPLORER_URL.to_string());
                self.set_status("Copied Monero explorer URL via OSC 52", false);
            }
            NodeFocus::ExplorerList => {
                if let Some(overview) = self.selected_node_overview()
                    && let Some(name) = overview.available_explorers.get(self.node_explorer_index)
                {
                    let chain = overview.chain;
                    let name = name.clone();
                    let network = self.network.clone();
                    let tx = self.event_tx.clone();
                    self.busy_label = Some(format!("Selecting {name} explorer for {chain}..."));
                    tokio::spawn(async move {
                        let result = network.select_explorer(chain, name.clone()).map(|()| format!("Selected {name} for {chain}"));
                        let _ = tx.send(BackgroundEvent::NodeUpdated(result));
                    });
                }
            }
        }
    }

    pub fn open_add_node(&mut self) {
        if matches!(self.filtered_nodes().get(self.node_chain_index), Some(Chain::Monero)) && matches!(self.node_focus, NodeFocus::RpcList | NodeFocus::Group(NodeGroup::Rpc)) {
            return self.edit_monero_node();
        }
        if matches!(self.node_focus, NodeFocus::RpcList | NodeFocus::Group(NodeGroup::Rpc))
            && let Some(overview) = self.selected_node_overview()
        {
            self.modal = Some(Modal::AddNode {
                chain: overview.chain,
                url: "https://".to_string(),
                error: None,
            });
        }
    }

    fn handle_nodes_input(&mut self, key: Input) {
        let nodes = self.filtered_nodes();
        let selected_monero = matches!(nodes.get(self.node_chain_index), Some(Chain::Monero));
        let filtered_len = nodes.len();
        let (code, step) = navigation_input(key, self.scroll.visible_rows.get());
        match code {
            Command::Character('/') => self.node_filtering = true,
            Command::Back if !self.node_filter.is_empty() => {
                self.node_filter.clear();
                self.node_chain_index = 0;
                self.node_url_index = 0;
                self.node_explorer_index = 0;
                self.node_focus = NodeFocus::Chains;
                self.clamp_selections();
            }
            Command::Character('h') | Command::Back => match self.node_focus {
                NodeFocus::Chains if code == Command::Back => self.back_to_main(),
                NodeFocus::Chains => {}
                NodeFocus::Group(_) => self.node_focus = NodeFocus::Chains,
                NodeFocus::RpcList => self.node_focus = NodeFocus::Group(NodeGroup::Rpc),
                NodeFocus::ExplorerList => self.node_focus = NodeFocus::Group(NodeGroup::Explorer),
            },
            Command::Character('l') => match self.node_focus {
                NodeFocus::Chains => self.node_focus = NodeFocus::Group(NodeGroup::Rpc),
                NodeFocus::Group(NodeGroup::Rpc) => self.node_focus = NodeFocus::RpcList,
                NodeFocus::Group(NodeGroup::Explorer) => self.node_focus = NodeFocus::ExplorerList,
                NodeFocus::RpcList | NodeFocus::ExplorerList => {}
            },
            Command::Down | Command::Character('j') => match self.node_focus {
                NodeFocus::Chains if filtered_len > 0 => {
                    self.node_chain_index = (self.node_chain_index + step).min(filtered_len - 1);
                    self.node_url_index = 0;
                    self.node_explorer_index = 0;
                }
                NodeFocus::Group(_) => self.node_focus = NodeFocus::Group(NodeGroup::Explorer),
                NodeFocus::RpcList => {
                    if let Some(overview) = self.selected_node_overview()
                        && !overview.available_nodes.is_empty()
                    {
                        self.node_url_index = (self.node_url_index + step).min(overview.available_nodes.len() - 1);
                    }
                }
                NodeFocus::ExplorerList => {
                    if let Some(overview) = self.selected_node_overview()
                        && !overview.available_explorers.is_empty()
                    {
                        self.node_explorer_index = (self.node_explorer_index + step).min(overview.available_explorers.len() - 1);
                    }
                }
                NodeFocus::Chains => {}
            },
            Command::Up | Command::Character('k') => match self.node_focus {
                NodeFocus::Chains => {
                    self.node_chain_index = self.node_chain_index.saturating_sub(step);
                    self.node_url_index = 0;
                    self.node_explorer_index = 0;
                }
                NodeFocus::Group(_) => self.node_focus = NodeFocus::Group(NodeGroup::Rpc),
                NodeFocus::RpcList => {
                    self.node_url_index = self.node_url_index.saturating_sub(step);
                }
                NodeFocus::ExplorerList => {
                    self.node_explorer_index = self.node_explorer_index.saturating_sub(step);
                }
            },
            Command::Submit => self.select_node_option(),

            Command::Character('d') if selected_monero && self.node_focus == NodeFocus::RpcList => match self.save_monero_node(None) {
                Ok(()) => self.set_status("Restored default Monero RPC", false),
                Err(error) => self.set_status(error, true),
            },
            Command::Character('t') => {
                if let Some(overview) = self.selected_node_overview() {
                    let chain = overview.chain;
                    let urls: Vec<String> = if overview.available_nodes.is_empty() {
                        vec![overview.active_url.clone()]
                    } else {
                        overview.available_nodes.iter().map(|n| n.url.clone()).collect()
                    };
                    let network = self.network.clone();
                    let tx = self.event_tx.clone();
                    self.busy_label = Some(format!("Testing {} {chain} RPC(s)...", urls.len()));
                    tokio::spawn(async move {
                        let results = futures::future::join_all(urls.into_iter().map(|url| {
                            let network = network.clone();
                            async move {
                                let res = network.check_node(chain, &url).await;
                                (url, res)
                            }
                        }))
                        .await;
                        let _ = tx.send(BackgroundEvent::NodesChecked { chain, results });
                    });
                }
            }
            Command::Character('a') => self.open_add_node(),
            Command::Character('d') => {
                if self.node_focus == NodeFocus::RpcList
                    && let Some(overview) = self.selected_node_overview()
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

    pub fn open_wallets(&mut self) {
        self.tab = Tab::Wallets;
        self.wallets_selected = self
            .portfolio
            .active_wallet
            .as_ref()
            .and_then(|active| self.portfolio.wallets.iter().position(|wallet| wallet.id == active.id))
            .unwrap_or_default();
    }

    pub fn delete_wallet_group(&mut self, names: &mut Vec<String>, selected: &mut usize) {
        let name = &names[*selected];
        let change = GroupChange::Delete(*selected);
        let result = if *name == self.store.current_group_name() {
            self.change_wallet_group(change, None, name)
        } else {
            self.store.change_wallet_group(change, None)
        };
        match result {
            Ok(()) => {
                self.set_status(format!("Deleted group '{name}'"), false);
                names.remove(*selected);
                *selected = (*selected).min(names.len() - 1);
            }
            Err(error) => self.set_status(error, true),
        }
    }

    pub fn edit_wallet_group(&mut self, names: &[String], selected: usize, wallet: Option<Wallet>, rename: bool) {
        let name = if rename { names[selected].clone() } else { String::new() };
        self.modal = Some(Modal::GroupName { selected, rename, wallet, name, error: None });
    }

    pub fn open_wallet_groups(&mut self, wallet: Option<Wallet>) {
        let (names, selected) = self.store.wallet_groups();
        self.modal = Some(Modal::WalletGroups { names, selected, wallet });
    }

    fn change_wallet_group(&mut self, change: GroupChange<'_>, wallet: Option<&Wallet>, name: &str) -> Result<(), String> {
        self.store.change_wallet_group(change, wallet.map(|w| &w.id))?;
        if let Some(wallet) = wallet {
            self.set_status(format!("Moved {} to {}", wallet.name, name.trim()), false);
        }
        let previous = self.portfolio.active_wallet.as_ref().map(|current| current.id.clone());
        self.statistics.invalidate_wallets();
        self.reload_active_wallet_data();
        if self.portfolio.active_wallet.as_ref().map(|current| &current.id) != previous.as_ref() {
            if self.tab == Tab::Wallets {
                self.open_wallets();
            }
            self.spawn_refresh_nodes();
            if self.wallet_service.is_unlocked() {
                self.spawn_refresh_balances();
            } else {
                self.spawn_refresh_prices();
            }
        }
        if self.tab == Tab::Statistics {
            self.refresh_statistics();
        }
        Ok(())
    }

    pub fn add_wallet(&mut self) {
        let mut onboarding = OnboardingState::for_wallets(&self.store.wallets(), OnboardingMode::Menu);
        onboarding.derivation_source = self
            .portfolio
            .wallets
            .get(self.wallets_selected)
            .filter(|wallet| !wallet.id.is_local_only() && matches!(wallet.id, WalletId::Single(..) | WalletId::Multicoin(_)))
            .cloned();
        self.onboarding = Some(onboarding);
    }

    pub fn rename_wallet(&mut self) {
        if let Some(wallet) = self.portfolio.wallets.get(self.wallets_selected).cloned() {
            let name = wallet.name.clone();
            self.modal = Some(Modal::RenameWallet { wallet, name, error: None });
        }
    }

    pub fn change_wallet_password(&mut self) {
        if self.store.has_keys() {
            self.modal = Some(Modal::ChangeLockPassword {
                current: Zeroizing::new(String::new()),
                new_password: Zeroizing::new(String::new()),
                confirm_password: Zeroizing::new(String::new()),
                focus: ChangePasswordField::Current,
                error: None,
            });
        }
    }

    pub fn confirm_delete_wallet(&mut self) {
        if let Some(wallet) = self.portfolio.wallets.get(self.wallets_selected).cloned() {
            self.modal = Some(Modal::ConfirmDeleteWallet { wallet });
        }
    }

    pub fn select_wallet(&mut self) {
        if let Some(wallet) = self.portfolio.wallets.get(self.wallets_selected).cloned() {
            if self.portfolio.active_wallet.as_ref().is_some_and(|active| active.id == wallet.id) {
                self.tab = Tab::Portfolio;
                self.portfolio_screen = PortfolioScreen::Overview;
                return;
            }
            if let Err(error) = self.store.set_current_wallet_id(wallet.id.clone()) {
                self.set_status(error, true);
            } else {
                self.tab = Tab::Portfolio;
                self.portfolio_screen = PortfolioScreen::Overview;
                self.reload_active_wallet_data();
                self.spawn_refresh_nodes();
                if self.store.has_keys() && !self.wallet_service.is_unlocked() {
                    self.modal = Some(Modal::unlock(None, None));
                } else {
                    self.spawn_refresh_balances();
                }
                self.set_status(format!("Switched to {}", wallet.name), false);
            }
        }
    }

    fn handle_wallets_input(&mut self, key: Input) {
        let len = self.portfolio.wallets.len();
        let (code, step) = navigation_input(key, self.scroll.visible_rows.get());
        match code {
            Command::Down | Command::Character('j') if len > 0 => {
                self.wallets_selected = (self.wallets_selected + step).min(len - 1);
            }
            Command::Up | Command::Character('k') => {
                self.wallets_selected = self.wallets_selected.saturating_sub(step);
            }
            Command::Submit | Command::Character('l') => self.select_wallet(),
            Command::Character('a') => self.add_wallet(),
            Command::Character('g') => self.open_wallet_groups(None),
            Command::Character('m') if len > 0 => self.open_wallet_groups(self.portfolio.wallets.get(self.wallets_selected).cloned()),
            Command::Character('K') => self.move_selected_wallet(self.wallets_selected.saturating_sub(1)),
            Command::Character('J') => self.move_selected_wallet(self.wallets_selected + 1),
            Command::Character('r') => self.rename_wallet(),
            Command::Character('p') => self.change_wallet_password(),
            Command::Character('e') => {
                if let Some(wallet) = self.portfolio.wallets.get(self.wallets_selected).cloned() {
                    self.modal = Some(Modal::WalletExport { wallet, selected: 0 });
                }
            }
            Command::Character('d') => self.confirm_delete_wallet(),
            _ => {}
        }
    }

    fn prompt_secret_export(&mut self, wallet: Wallet, kind: WalletSecret, chain_selection: Option<usize>) {
        self.modal = Some(Modal::ExportSecretPrompt {
            wallet,
            kind,
            chain_selection,
            passphrase: Zeroizing::new(String::new()),
            error: None,
        });
    }

    pub fn open_wallet_action(&mut self, wallet: Wallet, action: WalletAction) {
        match action {
            WalletAction::Seed => self.prompt_secret_export(wallet, WalletSecret::SeedPhrase, None),
            WalletAction::PrivateKey => self.open_private_key_export(wallet),
            WalletAction::Sign if signing_accounts(&wallet).next().is_none() => {
                self.set_status("This wallet has no accounts that support message signing", true);
            }
            choice => {
                let action = if choice == WalletAction::Sign { MessageAction::Sign } else { MessageAction::Verify };
                self.modal = Some(Modal::PickMessageChain { wallet, action, selected: 0 });
            }
        }
    }

    fn open_private_key_export(&mut self, wallet: Wallet) {
        if let WalletId::PrivateKey(chain, _) = &wallet.id
            && !chain.requires_local_scan()
            && wallet.accounts.is_empty()
        {
            let kind = WalletSecret::ImportedPrivateKey(*chain);
            self.prompt_secret_export(wallet, kind, None);
            return;
        }
        let options: Vec<_> = private_key_options(&wallet, &self.store).collect();
        match options.as_slice() {
            [] => self.set_status("This wallet has no accounts with an exportable private key", true),
            [option] => self.prompt_secret_export(wallet, option.clone(), Some(0)),
            _ => self.modal = Some(Modal::PickPrivateKey { wallet, selected: 0 }),
        }
    }

    pub fn move_selected_wallet(&mut self, target: usize) {
        let Some(wallet) = self.portfolio.wallets.get(self.wallets_selected) else { return };
        if target == self.wallets_selected || target >= self.portfolio.wallets.len() {
            self.set_status(if target == 0 { "Wallet is already first" } else { "Wallet is already last" }, false);
            return;
        }
        match self.store.move_wallet(&wallet.id, target) {
            Ok(()) => {
                let direction = if target < self.wallets_selected { "up" } else { "down" };
                self.set_status(format!("Moved wallet '{}' {direction}", wallet.name), false);
                self.wallets_selected = target;
                self.reload_active_wallet_data();
            }
            Err(error) => self.set_status(error, true),
        }
    }

    fn finish_onboarding_success(&mut self, state: &mut OnboardingState, status: String) -> bool {
        state.clear_secrets();
        self.tab = Tab::Portfolio;
        self.portfolio_screen = PortfolioScreen::Overview;
        self.reload_active_wallet_data();
        self.spawn_refresh_nodes();
        self.set_status(status, false);

        let is_import = self.portfolio.active_wallet.as_ref().is_some_and(|w| w.source == WalletSource::Import);
        let scope = match self.portfolio.active_wallet.as_ref().map(|wallet| &wallet.id) {
            Some(WalletId::Multicoin(_)) if is_import => Some(WalletChainScan::AllChains),
            Some(WalletId::Multicoin(_) | WalletId::PrivateKey(Chain::Ton, _)) => Some(WalletChainScan::Ton),
            Some(WalletId::Single(_, _)) if state.scans_address_types() => Some(WalletChainScan::AddressTypes),
            _ => None,
        };
        if let Some(scope) = scope
            && let Some(scan_state) = self.spawn_initial_wallet_scan(scope)
        {
            if scope == WalletChainScan::AddressTypes {
                return false;
            }
            state.mode = OnboardingMode::ScanningChains;
            state.scan = Some(scan_state);
            return true;
        }
        self.spawn_refresh_balances_inner(is_import);
        false
    }

    fn submit_onboarding(&mut self, state: &mut OnboardingState, action: PendingOnboardingAction, lock_pw: Option<Zeroizing<String>>) -> bool {
        match action {
            PendingOnboardingAction::CreateWallet => {
                let Some(words) = state.generated_words.clone() else {
                    state.error = Some("Missing generated phrase".to_string());
                    return false;
                };
                let name = state.name.clone();
                let result = if state.multicoin {
                    self.wallet_service.create_wallet(name, words, state.bip39_passphrase.clone(), lock_pw)
                } else {
                    state.single_phrase(words).and_then(|phrase| self.wallet_service.save_wallet(name, phrase, lock_pw, WalletSource::Create))
                };
                match result {
                    Ok(wallet) => self.finish_onboarding_success(state, format!("Created wallet '{}'", wallet.name)),
                    Err(error) => {
                        state.error = Some(error);
                        false
                    }
                }
            }
            PendingOnboardingAction::ImportMnemonic => {
                let import = match state.mnemonic_import() {
                    Ok(import) => import,
                    Err(error) => {
                        state.error = Some(error);
                        return false;
                    }
                };
                match self.wallet_service.import_wallet(state.name.clone(), import, lock_pw) {
                    Ok(wallet) => self.finish_onboarding_success(state, format!("Imported wallet '{}'", wallet.name)),
                    Err(error) => {
                        state.error = Some(error);
                        false
                    }
                }
            }
            PendingOnboardingAction::ImportPrivateKey => {
                let import = match state.key_import() {
                    Ok(import) => import,
                    Err(error) => {
                        state.mode = OnboardingMode::ImportPrivateKey;
                        state.error = Some(error.into());
                        return false;
                    }
                };
                match self.wallet_service.import_wallet(state.name.clone(), import, lock_pw) {
                    Ok(wallet) => self.finish_onboarding_success(state, format!("Imported '{}' · {}", wallet.name, network_label(state.key_network))),
                    Err(error) => {
                        if !error.contains("lock password") {
                            state.mode = OnboardingMode::ImportPrivateKey;
                            state.key_field = ImportKeyField::PrivateKey;
                        }
                        state.error = Some(error);
                        false
                    }
                }
            }
        }
    }

    fn derive_sibling_wallet(&mut self, source: &Wallet, name: &str) -> Result<Option<WalletChainScanState>, String> {
        if !self.wallet_service.is_unlocked() {
            return Err("Unlock the wallet before creating a sibling account".to_string());
        }
        let (sibling, account_index, chains) = self.wallet_service.create_sibling_wallet(source, name)?;
        let mut skipped = Vec::new();
        for chain in source.accounts.iter().map(|account| account.chain) {
            if !gem_derivation::supports_sibling_account_derivation(chain) && !skipped.contains(&chain) {
                skipped.push(chain);
            }
        }
        self.reload_active_wallet_data();
        if let Some(selected) = self.portfolio.wallets.iter().position(|candidate| candidate.id == sibling.id) {
            self.wallets_selected = selected;
        }
        let mut message = format!(
            "Created wallet '{}' (account index {}) for {}",
            sibling.name,
            account_index,
            chains.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
        );
        if !skipped.is_empty() {
            message.push_str(&format!("; skipped uncertain chains: {}", skipped.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")));
        }
        self.set_status(message, false);
        let scan = self.spawn_initial_wallet_scan(WalletChainScan::Sibling);
        if scan.is_none() {
            self.spawn_refresh_balances();
        }
        Ok(scan)
    }

    fn handle_onboarding_input(&mut self, key: Input) {
        let Some(mut state) = self.onboarding.take() else {
            return;
        };
        if key.command == Command::Back || (key.command == Command::Character('h') && state.mode == OnboardingMode::Menu) {
            self.onboarding = state.back(&self.store);
            return;
        }
        let pw_req = self.lock_password_requirement();
        if state.mode == OnboardingMode::ImportMnemonic
            && !state.reviewing_address
            && !matches!(state.mnemonic_field, ImportMnemonicField::Name | ImportMnemonicField::Height)
            && (matches!(key.command, Command::Character(_)) || is_erase_input(key) || matches!(key.command, Command::Left | Command::Right) && state.mnemonic_field != ImportMnemonicField::PhraseGrid)
        {
            state.invalidate_preview();
        }

        match state.mode {
            OnboardingMode::Menu => {
                let menu_len = state.menu_choices().count();
                match key.command {
                    Command::Down | Command::Character('j') => state.menu_index = (state.menu_index + 1) % menu_len,
                    Command::Up | Command::Character('k') => state.menu_index = (state.menu_index + menu_len - 1) % menu_len,
                    Command::Submit | Command::Character('l') => {
                        state.error = None;
                        let choice = state.menu_choices().nth(state.menu_index);
                        match choice {
                            Some(OnboardingChoice::CreateWallet) => {
                                state.mode = OnboardingMode::CreateWallet;
                                state.mnemonic_field = ImportMnemonicField::Kind;
                            }
                            Some(OnboardingChoice::ImportMnemonic) => state.mode = OnboardingMode::ImportMnemonic,
                            Some(OnboardingChoice::ImportPrivateKey) => state.mode = OnboardingMode::ImportPrivateKey,
                            Some(OnboardingChoice::WatchAddress) => {
                                state.mode = OnboardingMode::ImportPrivateKey;
                                state.watch_only = true;
                                state.key_field = ImportKeyField::Chain;
                            }
                            Some(OnboardingChoice::Derive(source)) => {
                                state.name = self.wallet_service.next_sibling_name(source);
                                state.mode = OnboardingMode::DeriveWallet;
                            }
                            None => {}
                        }
                    }
                    Command::Character('q') if !self.store.has_wallets() => {
                        self.should_quit = true;
                        state.clear_secrets();
                        return;
                    }
                    _ => {}
                }
            }
            OnboardingMode::DeriveWallet => match key.command {
                Command::Submit => {
                    let source = state.derivation_source.as_ref().expect("derive menu item has a source wallet");
                    match self.derive_sibling_wallet(source, &state.name) {
                        Ok(Some(scan)) => {
                            state.clear_secrets();
                            state.mode = OnboardingMode::ScanningChains;
                            state.scan = Some(scan);
                        }
                        Ok(None) => return,
                        Err(error) => state.error = Some(error),
                    }
                }
                _ if is_erase_input(key) => {
                    backspace_string(&mut state.name, key);
                    state.error = None;
                }
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                    state.name.push(ch);
                    state.error = None;
                }
                _ => {}
            },
            OnboardingMode::CreateWallet if state.ton_generation.is_some() => {}
            OnboardingMode::CreateShowPhrase => {
                if matches!(key.command, Command::Submit | Command::Character(' ')) {
                    state.backup_positions = rand::seq::index::sample(&mut rand::rng(), state.active_word_count(), 3).into_vec();
                    state.mode = OnboardingMode::VerifyBackup;
                    state.error = None;
                }
            }
            OnboardingMode::VerifyBackup | OnboardingMode::CreateConfirmPassphrase => {
                let verifying = state.mode == OnboardingMode::VerifyBackup;
                if verifying && key.command == Command::Submit {
                    let answer = std::mem::take(&mut state.backup_answer);
                    let expected = state.backup_positions.last().and_then(|index| state.generated_words.as_ref()?.get(*index));
                    if !expected.is_some_and(|word| word == answer.as_str()) {
                        state.error = Some("Word does not match. Check your backup or press Esc.".into());
                        self.onboarding = Some(state);
                        return;
                    }
                    state.error = None;
                    state.backup_positions.pop();
                    if !state.backup_positions.is_empty() {
                        self.onboarding = Some(state);
                        return;
                    }
                }
                let input = if verifying { &mut state.backup_answer } else { &mut state.bip39_passphrase };
                match key.command {
                    Command::Submit if verifying && state.phrase_type == PhraseType::Bip39 => {
                        state.mode = OnboardingMode::CreateConfirmPassphrase;
                        state.error = None;
                    }
                    Command::Submit => {
                        if pw_req == LockPasswordRequirement::AlreadyUnlocked {
                            let stay = self.submit_onboarding(&mut state, PendingOnboardingAction::CreateWallet, None);
                            if !stay && state.error.is_none() {
                                return;
                            }
                        } else {
                            state.prompt_lock_password(PendingOnboardingAction::CreateWallet);
                        }
                    }
                    _ if is_erase_input(key) => backspace_secret(input, key),
                    Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => input.push(if verifying { ch.to_ascii_lowercase() } else { ch }),
                    _ => {}
                }
            }
            OnboardingMode::ImportMnemonic if state.reviewing_address && key.command != Command::Submit => {}
            OnboardingMode::CreateWallet | OnboardingMode::ImportMnemonic => match key.command {
                Command::NextField if state.mnemonic_field == ImportMnemonicField::PhraseGrid && state.phrase_cell + 1 < state.active_word_count() => state.phrase_cell += 1,
                Command::PreviousField if state.mnemonic_field == ImportMnemonicField::PhraseGrid && state.phrase_cell > 0 => state.phrase_cell -= 1,
                Command::NextField | Command::PreviousField => {
                    let forward = key.command == Command::NextField;
                    state.move_mnemonic_field(forward);
                    if state.mnemonic_field == ImportMnemonicField::PhraseGrid {
                        state.phrase_cell = if forward { 0 } else { state.active_word_count() - 1 };
                    }
                }
                Command::Down if state.mnemonic_field != ImportMnemonicField::PhraseGrid => {
                    state.move_mnemonic_field(true);
                }
                Command::Up if state.mnemonic_field != ImportMnemonicField::PhraseGrid => {
                    state.move_mnemonic_field(false);
                }
                Command::Left | Command::Right | Command::Character(' ') if state.mnemonic_field == ImportMnemonicField::Kind => {
                    if state.mnemonic_network == Chain::Monero {
                        state.clear_secrets();
                    }
                    state.multicoin = !state.multicoin;
                    if state.multicoin {
                        state.mnemonic_scheme = None;
                        state.set_phrase_type(PhraseType::Bip39);
                        state.clear_mnemonic_path();
                    } else {
                        state.select_mnemonic_chain(state.mnemonic_network);
                    }
                }
                Command::Submit if state.mode == OnboardingMode::ImportMnemonic && state.mnemonic_field == ImportMnemonicField::Chain => {}
                Command::Character('/') if state.mnemonic_field == ImportMnemonicField::Chain => {
                    state.chain_search.query.clear();
                    state.chain_search.selected = OnboardingState::key_networks().position(|network| network == state.mnemonic_network).unwrap_or_default();
                    state.mode = if state.mode == OnboardingMode::CreateWallet {
                        OnboardingMode::PickCreateChain
                    } else {
                        OnboardingMode::PickMnemonicChain
                    };
                }
                Command::Left | Command::Right | Command::Character(' ') if state.mnemonic_field == ImportMnemonicField::Chain => {
                    let networks = OnboardingState::key_networks().collect::<Vec<_>>();
                    let index = networks.iter().position(|network| *network == state.mnemonic_network).unwrap_or_default();
                    let step = if key.command == Command::Left { networks.len() - 1 } else { 1 };
                    state.select_mnemonic_chain(networks[(index + step) % networks.len()]);
                }
                Command::Left | Command::Right | Command::Character(' ') if state.mnemonic_field == ImportMnemonicField::Scheme => {
                    state.mnemonic_scheme = state.mnemonic_scheme.map(|scheme| scheme.cycle(key.command == Command::Left));
                    state.reset_ton_wallet_id();
                    if !matches!(state.mnemonic_scheme, Some(MnemonicScheme::Starknet(_) | MnemonicScheme::Ton(_))) {
                        state.reset_mnemonic_path();
                    }
                    state.error = None;
                }
                Command::Left | Command::Right | Command::Character(' ') if state.mnemonic_field == ImportMnemonicField::PhraseType => {
                    state.cycle_phrase_type(key.command == Command::Left);
                }
                Command::Left | Command::Right | Command::Character(' ') if state.mnemonic_field == ImportMnemonicField::WordCount => {
                    state.cycle_phrase_size(key.command == Command::Left);
                }
                Command::Character(' ') if state.mnemonic_field == ImportMnemonicField::PhraseGrid => {
                    let max_idx = state.active_word_count().saturating_sub(1);
                    if !state.phrase_words[state.phrase_cell].is_empty() && state.phrase_cell < max_idx {
                        state.phrase_cell += 1;
                    }
                    state.error = None;
                }
                Command::Right if state.mnemonic_field == ImportMnemonicField::PhraseGrid => {
                    let max_idx = state.active_word_count().saturating_sub(1);
                    if state.phrase_cell < max_idx {
                        state.phrase_cell += 1;
                    }
                }
                Command::Left if state.mnemonic_field == ImportMnemonicField::PhraseGrid => {
                    state.phrase_cell = state.phrase_cell.saturating_sub(1);
                }
                Command::Down if state.mnemonic_field == ImportMnemonicField::PhraseGrid => {
                    let cols = PHRASE_COLUMNS;
                    let last = state.active_word_count() - 1;
                    if state.phrase_cell / cols < last / cols {
                        state.phrase_cell = (state.phrase_cell + cols).min(last);
                    } else {
                        state.move_mnemonic_field(true);
                    }
                }
                Command::Up if state.mnemonic_field == ImportMnemonicField::PhraseGrid => {
                    let cols = PHRASE_COLUMNS;
                    if state.phrase_cell >= cols {
                        state.phrase_cell -= cols;
                    } else {
                        state.move_mnemonic_field(false);
                    }
                }
                _ if is_erase_input(key) => match state.mnemonic_field {
                    ImportMnemonicField::Height => {
                        backspace_string(&mut state.restore_height, key);
                        state.error = None;
                    }
                    ImportMnemonicField::TonWalletId => {
                        backspace_string(&mut state.ton_wallet_id, key);
                        state.error = None;
                    }
                    ImportMnemonicField::ContractCode => backspace_string(&mut state.contract_code, key),
                    ImportMnemonicField::ContractData => backspace_string(&mut state.contract_data, key),
                    ImportMnemonicField::Name => backspace_string(&mut state.name, key),
                    ImportMnemonicField::Path => {
                        state.path_input_invalid = false;
                        backspace_string(&mut state.mnemonic_path, key);
                        state.error = None;
                    }
                    ImportMnemonicField::PhraseGrid => {
                        if clears_whole_input(key) {
                            state.phrase_words[state.phrase_cell] = Zeroizing::new(String::new());
                        } else if state.phrase_words[state.phrase_cell].is_empty() {
                            if state.phrase_cell > 0 {
                                state.phrase_cell -= 1;
                            }
                        } else {
                            state.phrase_words[state.phrase_cell].pop();
                        }
                        state.error = None;
                    }
                    ImportMnemonicField::Bip39Passphrase => backspace_secret(&mut state.bip39_passphrase, key),
                    _ => {}
                },
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => match state.mnemonic_field {
                    ImportMnemonicField::Height if ch.is_ascii_digit() => state.append_height(ch.encode_utf8(&mut [0; 4])),
                    ImportMnemonicField::TonWalletId => state.ton_wallet_id.push(ch),
                    ImportMnemonicField::ContractCode => state.contract_code.push(ch),
                    ImportMnemonicField::ContractData => state.contract_data.push(ch),
                    ImportMnemonicField::Name => state.name.push(ch),
                    ImportMnemonicField::Path => state.append_mnemonic_path(ch.encode_utf8(&mut [0; 4])),
                    ImportMnemonicField::PhraseGrid => {
                        if !ch.is_whitespace() {
                            state.phrase_words[state.phrase_cell].push(ch.to_ascii_lowercase());
                            state.error = None;
                        }
                    }
                    ImportMnemonicField::Bip39Passphrase => state.bip39_passphrase.push(ch),
                    _ => {}
                },
                Command::Submit if state.mode == OnboardingMode::CreateWallet => state.generate_phrase(&self.wallet_service),
                Command::Submit => {
                    let active_count = state.active_word_count();
                    let filled = state.filled_word_count();
                    if !state.multicoin
                        && let Err(error) = state.validate_mnemonic_path()
                    {
                        state.mnemonic_field = ImportMnemonicField::Path;
                        state.error = Some(error);
                    } else if filled < active_count {
                        if let Err(error) = state.wallet_contract() {
                            state.error = Some(error);
                        } else if !matches!(state.mnemonic_field, ImportMnemonicField::PhraseGrid | ImportMnemonicField::Bip39Passphrase) {
                            state.mnemonic_field = ImportMnemonicField::PhraseGrid;
                            state.error = None;
                        } else {
                            state.error = Some(format!("Enter all {active_count} words ({filled}/{active_count} filled)"));
                        }
                    } else {
                        state.refresh_preview();
                        if let Some(Err(error)) = &state.address_preview {
                            state.error = Some(error.clone());
                        } else if state.monero_phrase()
                            && let Err(error) = state.monero_height()
                        {
                            state.mnemonic_field = ImportMnemonicField::Height;
                            state.error = Some(error.into());
                        } else if !state.reviewing_address {
                            state.reviewing_address = true;
                            state.error = None;
                        } else if pw_req == LockPasswordRequirement::AlreadyUnlocked {
                            state.reviewing_address = false;
                            let stay = self.submit_onboarding(&mut state, PendingOnboardingAction::ImportMnemonic, None);
                            if !stay && state.error.is_none() {
                                return;
                            }
                        } else {
                            state.reviewing_address = false;
                            state.prompt_lock_password(PendingOnboardingAction::ImportMnemonic);
                        }
                    }
                }
                _ => {}
            },
            OnboardingMode::ImportPrivateKey => match key.command {
                Command::Down | Command::NextField => state.move_key_field(true),
                Command::Up | Command::PreviousField => state.move_key_field(false),
                Command::Left | Command::Right | Command::Character(' ') if state.key_field == ImportKeyField::Chain => {
                    let networks: Vec<_> = OnboardingState::key_networks().collect();
                    let index = networks.iter().position(|network| *network == state.key_network).unwrap_or_default();
                    let step = if key.command == Command::Left { networks.len() - 1 } else { 1 };
                    state.select_key_network(networks[(index + step) % networks.len()]);
                }
                Command::Submit if state.key_field == ImportKeyField::Chain && !state.can_import_key() => {
                    state.key_field = ImportKeyField::PrivateKey;
                }
                Command::Character('/' | 'h') if state.key_field == ImportKeyField::Chain => {
                    state.open_key_networks();
                    self.scroll.private_key_chains = 0;
                }
                _ if is_erase_input(key) => match state.key_field {
                    ImportKeyField::Name => backspace_string(&mut state.name, key),
                    ImportKeyField::PrivateKey | ImportKeyField::SecondKey => state.edit_import_key(|value| backspace_secret(value, key)),
                    ImportKeyField::Height => backspace_string(&mut state.restore_height, key),
                    ImportKeyField::Chain => {}
                },
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => match state.key_field {
                    ImportKeyField::Name => state.name.push(ch),
                    ImportKeyField::PrivateKey | ImportKeyField::SecondKey => state.edit_import_key(|value| value.push(ch)),
                    ImportKeyField::Height if ch.is_ascii_digit() => state.append_height(ch.encode_utf8(&mut [0; 4])),
                    ImportKeyField::Height | ImportKeyField::Chain => {}
                },
                Command::Submit if state.watch_only => match self.wallet_service.watch_address(&state.name, state.key_network, state.key_input.trim()) {
                    Ok(wallet) => {
                        self.finish_onboarding_success(&mut state, format!("Watching {}", wallet.name));
                        return;
                    }
                    Err(error) => state.error = Some(error),
                },
                Command::Submit => {
                    if state.key_input.trim().is_empty() {
                        state.key_field = ImportKeyField::PrivateKey;
                        state.error = Some("Private key cannot be empty".into());
                    } else if key_fields(state.key_network).contains(&ImportKeyField::SecondKey) && state.second_key.trim().is_empty() {
                        state.key_field = ImportKeyField::SecondKey;
                        state.error = None;
                    } else if state.key_network == Chain::Monero
                        && let Err(error) = state.monero_height()
                    {
                        state.key_field = ImportKeyField::Height;
                        state.error = Some(error.into());
                    } else if !state.can_import_key() {
                        state.error = Some(
                            match state.key_network {
                                Chain::Monero => "Enter matching 64-digit hexadecimal Monero spend and view keys",
                                Chain::Cardano => "Enter valid Cardano payment and stake keys",
                                _ => "Invalid private key for this network",
                            }
                            .into(),
                        );
                    } else if pw_req == LockPasswordRequirement::AlreadyUnlocked {
                        let stay = self.submit_onboarding(&mut state, PendingOnboardingAction::ImportPrivateKey, None);
                        if !stay && state.error.is_none() {
                            return;
                        }
                    } else {
                        state.prompt_lock_password(PendingOnboardingAction::ImportPrivateKey);
                    }
                }
                _ => {}
            },
            OnboardingMode::PickCreateChain | OnboardingMode::PickPrivateKeyChain | OnboardingMode::PickMnemonicChain => {
                if let Some(network) = state.chain_search.select(key, OnboardingState::key_networks()) {
                    if state.mode == OnboardingMode::PickPrivateKeyChain {
                        state.select_key_network(network);
                        state.key_field = ImportKeyField::PrivateKey;
                        state.mode = OnboardingMode::ImportPrivateKey;
                        state.error = None;
                    } else {
                        state.mode = if state.mode == OnboardingMode::PickCreateChain {
                            OnboardingMode::CreateWallet
                        } else {
                            OnboardingMode::ImportMnemonic
                        };
                        if network != state.mnemonic_network {
                            state.select_mnemonic_chain(network);
                        }
                        state.move_mnemonic_field(true);
                    }
                }
            }
            OnboardingMode::LockPassword(action) => match key.command {
                Command::Down | Command::Up | Command::NextField | Command::PreviousField if pw_req == LockPasswordRequirement::CreateNew => {
                    state.lock_field = match state.lock_field {
                        LockPasswordField::Password => LockPasswordField::ConfirmPassword,
                        LockPasswordField::ConfirmPassword => LockPasswordField::Password,
                    };
                }
                _ if is_erase_input(key) => match state.lock_field {
                    LockPasswordField::Password => backspace_secret(&mut state.passphrase, key),
                    LockPasswordField::ConfirmPassword if pw_req == LockPasswordRequirement::CreateNew => {
                        backspace_secret(&mut state.confirm_passphrase, key);
                    }
                    _ => {}
                },
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => match state.lock_field {
                    LockPasswordField::Password => state.passphrase.push(ch),
                    LockPasswordField::ConfirmPassword if pw_req == LockPasswordRequirement::CreateNew => state.confirm_passphrase.push(ch),
                    _ => {}
                },
                Command::Submit => {
                    let ready = match pw_req {
                        LockPasswordRequirement::AlreadyUnlocked => true,
                        LockPasswordRequirement::VerifyExisting => true,
                        LockPasswordRequirement::CreateNew => state.lock_field == LockPasswordField::ConfirmPassword,
                    };
                    if !ready {
                        state.lock_field = LockPasswordField::ConfirmPassword;
                    } else if let Err(error) = pw_req.validate(state.passphrase.len(), state.passphrase == state.confirm_passphrase) {
                        state.error = Some(error.into());
                    } else {
                        let lock_pw = take_onboarding_lock_password(pw_req, &mut state.passphrase);
                        let stay = self.submit_onboarding(&mut state, action, lock_pw);
                        if !stay && state.error.is_none() {
                            return;
                        }
                    }
                }
                _ => {}
            },
            OnboardingMode::ScanningChains if key.command == Command::Submit => return,
            OnboardingMode::ScanningChains => {}
        }

        self.onboarding = Some(state);
    }

    fn finish_unlock(&mut self, pending_action: Option<UnlockAction>) {
        match pending_action {
            Some(UnlockAction::Send(prepared)) => self.recheck_send(*prepared),
            Some(UnlockAction::SignMessage { wallet, account }) => {
                self.modal = Some(Modal::SignMessage {
                    wallet: *wallet,
                    account,
                    message: String::new(),
                    field: MessageField::Message,
                });
            }
            None => self.spawn_refresh_balances(),
        }
    }

    fn handle_modal_input(&mut self, key: Input) {
        if self.modal.as_ref().is_some_and(Modal::is_transfer_review) {
            let offset = self.send.review_offset.get();
            match key.command {
                Command::Up | Command::Character('k') => {
                    self.send.review_offset.set(offset.saturating_sub(1));
                    self.send.review_complete.set(false);
                    return;
                }
                Command::Down | Command::Character('j') => {
                    self.send.review_offset.set(offset.saturating_add(1).min(self.scroll.review_end.get()));
                    return;
                }
                Command::Submit | Command::Character('y') if !self.send.review_complete.get() => return,
                _ => {}
            }
        }
        let Some(mut modal) = self.modal.take() else {
            return;
        };

        if is_lock_shortcut(key)
            && matches!(
                modal,
                Modal::Outputs(_)
                    | Modal::MoneroHistory { .. }
                    | Modal::ConfirmSend { .. }
                    | Modal::UnlockSaveWarning { .. }
                    | Modal::ExportSecretReveal { .. }
                    | Modal::SignMessage { field: MessageField::Submit, .. }
                    | Modal::ReviewMessage { .. }
                    | Modal::MessageSignature { .. }
                    | Modal::PickRecipient { .. }
            )
        {
            self.lock_wallet();
            return;
        }
        if let Modal::Swap(form) = modal {
            if is_lock_shortcut(key) && form.picker.as_ref().is_none_or(|picker| picker.search.is_none()) {
                self.lock_wallet();
            } else {
                self.handle_swap_input(key, form);
            }
            return;
        }
        if let Modal::MoneroSend(state) = modal {
            self.handle_monero_send_input(key, state);
            return;
        }
        let key = if key.modifiers.is_empty()
            && matches!(
                &modal,
                Modal::WalletExport { .. }
                    | Modal::WalletGroups { .. }
                    | Modal::PickPrivateKey { .. }
                    | Modal::ExportSecretReveal { .. }
                    | Modal::PickMessageChain { .. }
                    | Modal::SignMessage { field: MessageField::Submit, .. }
                    | Modal::VerifyMessage {
                        form: VerifyMessageForm { field: MessageField::Submit, .. },
                        ..
                    }
                    | Modal::ReviewMessage { .. }
                    | Modal::MessageSignature { .. }
            ) {
            match key.command {
                Command::Character('l') if !matches!(modal, Modal::ReviewMessage { .. }) => Input { command: Command::Submit, ..key },
                Command::Character('h') => Input { command: Command::Back, ..key },
                _ => key,
            }
        } else {
            key
        };
        let (navigation, step) = navigation_input(key, self.scroll.visible_rows.get());
        match &mut modal {
            Modal::Swap(_) => unreachable!(),
            Modal::Contract(form) => match key.command {
                _ if is_lock_shortcut(key) && form.field == ContractField::Review => {
                    self.lock_wallet();
                    return;
                }
                Command::Back => {
                    if let Some(task) = form.pending.take() {
                        task.abort();
                    }
                    return;
                }
                _ if form.pending.is_some() => {}
                Command::Submit if form.field == ContractField::Review => {
                    let Some(wallet) = self.portfolio.active_wallet.clone() else { return };
                    match form.request() {
                        Ok((request, value)) => {
                            let network = self.network.clone();
                            let tx = self.event_tx.clone();
                            form.error = None;
                            form.pending = Some(tokio::spawn(async move {
                                let result = network.prepare_contract(&wallet, request, value, None).await;
                                let _ = tx.send(BackgroundEvent::ContractPrepared(tokio::task::id(), wallet.id, result));
                            }));
                        }
                        Err(error) => form.error = Some(error),
                    }
                }
                Command::NextField | Command::Down | Command::Submit => form.advance(true),
                Command::PreviousField | Command::Up => form.advance(false),
                _ if is_erase_input(key) => {
                    if let Some(input) = form.input() {
                        backspace_string(input, key);
                        form.error = None;
                    }
                }
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => form.append(&ch.to_string()),
                _ => {}
            },
            Modal::MoneroHistory { transfers, selected, .. } => match navigation {
                Command::Back | Command::Character('h') => return,
                Command::Down | Command::Character('j') => {
                    let count = transfers.as_ref().map_or(0, Vec::len);
                    *selected = (*selected + step).min(count.saturating_sub(1));
                }
                Command::Up | Command::Character('k') => *selected = selected.saturating_sub(step),
                _ => {}
            },
            Modal::History(history) => {
                let request = match (&mut history.mode, key.command) {
                    (HistoryMode::Hash(_), Command::Back) => {
                        history.mode = HistoryMode::Browse;
                        history.status = HistoryStatus::Idle;
                        None
                    }
                    (_, Command::Back) => return,
                    (HistoryMode::Hash(hash), Command::Erase) => {
                        hash.pop();
                        None
                    }
                    (HistoryMode::Hash(hash), Command::Submit) if !hash.is_empty() => Some(HistoryRequest::Hash(std::mem::take(hash))),
                    (HistoryMode::Hash(_), Command::Character(c)) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                        history.append(&c.to_string());
                        None
                    }
                    (HistoryMode::Browse, Command::Character('a')) if key.modifiers.is_empty() => {
                        history.status = HistoryStatus::Idle;
                        history.mode = HistoryMode::Hash(String::new());
                        None
                    }
                    (HistoryMode::Browse, Command::Character('f')) if key.modifiers.is_empty() => Some(HistoryRequest::Address),
                    (HistoryMode::Browse, Command::Down | Command::Character('j')) => {
                        history.selected = (history.selected + 1).min(history.rows.len().saturating_sub(1));
                        None
                    }
                    (HistoryMode::Browse, Command::Up | Command::Character('k')) => {
                        history.selected = history.selected.saturating_sub(1);
                        None
                    }
                    (HistoryMode::Browse | HistoryMode::Loading(_), _) if is_lock_shortcut(key) => {
                        self.lock_wallet();
                        return;
                    }
                    _ => None,
                };
                if let Some(request) = request {
                    history.lookup(&self.network, &self.event_tx, request);
                }
            }
            Modal::Outputs(picker) => {
                if matches!(navigation, Command::Back | Command::Character('h' | 'r')) {
                    if let OutputSource::Network { scan: PickerScan::Loading(task), .. } = &picker.source {
                        task.abort();
                    }
                    if navigation == Command::Character('r') {
                        match &picker.source {
                            OutputSource::Network { asset, address, .. } => self.open_outputs(asset, address),
                            OutputSource::Monero { .. } => self.open_monero_outputs(),
                        }
                    }
                    return;
                }
                let count = match &picker.source {
                    OutputSource::Network {
                        scan: PickerScan::Finished(Ok((_, outputs))),
                        ..
                    } => outputs.len(),
                    OutputSource::Network { .. } => 0,
                    OutputSource::Monero { outputs, .. } => outputs.len(),
                };
                match navigation {
                    Command::Up | Command::Character('k') => picker.selected = picker.selected.saturating_sub(step),
                    Command::Down | Command::Character('j') => picker.selected = (picker.selected + step).min(count.saturating_sub(1)),
                    Command::Submit | Command::Character(' ') if count > 0 => {
                        if let Err(error) = self.toggle_output(picker) {
                            self.set_status(error, true);
                            return;
                        }
                    }
                    _ => {}
                }
            }
            Modal::DisplayCurrency { search, searching, selected, .. } if *searching => {
                if handle_inline_filter_input(search, searching, key) {
                    *selected = 0;
                }
            }
            Modal::DisplayCurrency { choices, selected, search, searching } => match navigation {
                Command::Back => return,
                Command::Character('/') => *searching = true,
                Command::Up | Command::Character('k') => *selected = selected.saturating_sub(step),
                Command::Down | Command::Character('j') => *selected = (*selected + step).min(DisplayCurrency::search(choices, search).len().saturating_sub(1)),
                Command::Submit => {
                    if let Some(currency) = DisplayCurrency::search(choices, search).get(*selected) {
                        if let Err(error) = self.select_display_currency((*currency).clone()) {
                            self.set_status(error, true);
                        }
                        return;
                    }
                }
                _ => {}
            },
            Modal::CheckingSend(_) => {
                if key.command == Command::Back {
                    return;
                }
            }
            Modal::ResolveSend { wallet, confirmation, .. } => match key.command {
                Command::Back => return,
                Command::Submit if confirmation == "CHECKED" && !self.broadcasting && !self.swap_submitting => {
                    match self.store.mark_send(wallet, None) {
                        Ok(()) => self.set_status("Cleared uncertain broadcast after manual check", false),
                        Err(e) => self.set_status(e, true),
                    }
                    return;
                }
                _ if is_erase_input(key) => backspace_string(confirmation, key),
                Command::Character(ch) if confirmation.len() < 7 => confirmation.push(ch),
                _ => {}
            },
            Modal::Search { entries, query, selected } => match key.command {
                Command::Back => return,
                Command::Up => *selected = selected.saturating_sub(1),
                Command::Down => *selected = (*selected + 1).min(entries.iter().filter(|s| s.to_lowercase().contains(&query.to_lowercase())).count().saturating_sub(1)),
                _ if is_erase_input(key) => {
                    backspace_string(query, key);
                    *selected = 0;
                }
                Command::Character(ch) => {
                    query.push(ch);
                    *selected = 0;
                }
                _ => {}
            },
            Modal::Help => match key.command {
                Command::Back | Command::Submit | Command::Character('?') | Command::Character('q') => return,
                _ => {}
            },
            Modal::PickRecipient { network, choices, selected } => match navigation {
                Command::Back | Command::Character('h') => return,
                Command::Up | Command::Character('k') => *selected = selected.saturating_sub(step),
                Command::Down | Command::Character('j') => *selected = (*selected + step).min(choices.len().saturating_sub(1)),
                Command::Submit | Command::Character('l') => {
                    if let Some(choice) = choices.get(*selected) {
                        if self.send_recipient_network() != Some(*network) {
                            self.set_status("The send network changed. Choose a recipient again.", true);
                        } else if let Some(address) = parse_address(choice.address.trim(), *network) {
                            if self.send.tab_count() == 1 {
                                self.send.memo = choice.memo.clone().unwrap_or_default();
                            } else if choice.memo.as_deref().is_some_and(|memo| !memo.is_empty() && memo != self.send.memo) {
                                self.set_status("This contact requires a different memo. Use a separate transaction.", true);
                                return;
                            }
                            self.send.tab_mut().recipient = address;
                            self.send.tab_mut().recipient_source = Some(choice.source.clone());
                            self.send.focused = SendField::Amount;
                        } else {
                            self.set_status("Invalid address for the selected network", true);
                        }
                        return;
                    }
                }
                _ => {}
            },
            Modal::SaveToContact { recipient, selected } => {
                let contacts = self.store.contacts();
                match navigation {
                    Command::Back | Command::Character('h') => return,
                    Command::Up | Command::Character('k') => *selected = selected.saturating_sub(step),
                    Command::Down | Command::Character('j') => *selected = (*selected + step).min(contacts.len().saturating_sub(1)),
                    Command::Character('n') => {
                        self.modal = Some(Modal::ContactEditor(Box::new(ContactEditor::new(None, None, Some(recipient.clone())))));
                        return;
                    }
                    Command::Submit | Command::Character('l') => {
                        if let Some(contact) = contacts.get(*selected) {
                            self.modal = Some(Modal::ContactEditor(Box::new(ContactEditor::new(Some(contact.clone()), None, Some(recipient.clone())))));
                            return;
                        }
                    }
                    _ => {}
                }
            }
            Modal::ContactEditor(editor) => match key.command {
                Command::Back if editor.network_search.is_none() => return,
                Command::Submit if editor.field == ContactField::Save => match editor.contact().and_then(|contact| self.store.save_contact(contact)) {
                    Ok(()) => {
                        self.set_status("Contact saved", false);
                        return;
                    }
                    Err(error) => editor.error = Some(error),
                },
                _ => editor.handle_input(key),
            },
            Modal::RemoveContactAddress { contact_id, address_id, .. } => match key.command {
                Command::Back | Command::Character('n') => return,
                Command::Submit | Command::Character('y') => {
                    match self.store.remove_contact_address(contact_id, address_id) {
                        Ok(()) => self.set_status("Contact address removed", false),
                        Err(error) => self.set_status(error, true),
                    }
                    return;
                }
                _ => {}
            },
            Modal::MoneroSend(_) => unreachable!(),
            Modal::Monero {
                wallet_id,
                restore,
                checking,
                rescan,
                error,
                node_height,
            } => {
                if key.command == Command::Back {
                    if *checking {
                        self.stop_monero();
                    }
                    return;
                }
                if is_lock_shortcut(key) {
                    self.lock_wallet();
                    return;
                }
                if !*checking {
                    match key.command {
                        Command::Character('n') if !*rescan => {
                            self.modal = Some(Modal::MoneroNode {
                                setup_wallet_id: Some(wallet_id.clone()),
                                url: self.monero_node_url(),
                                error: None,
                            });
                            return;
                        }
                        _ if (*rescan || node_height.is_some()) && is_erase_input(key) => backspace_string(restore, key),
                        Command::Character(ch) if (*rescan || node_height.is_some()) && (ch.is_ascii_digit() || ch == '-') => restore.push(ch),
                        Command::Submit if *rescan || node_height.is_some() => match monero_restore_point(restore) {
                            Some(point) => {
                                let Some(wallet) = self.portfolio.active_wallet.as_ref().filter(|wallet| wallet.id == *wallet_id) else { return };
                                let address = match self.wallet_service.monero_account(wallet) {
                                    Ok((address, _)) => address,
                                    Err(reason) => {
                                        *error = Some(reason);
                                        self.modal = Some(modal);
                                        return;
                                    }
                                };
                                if *rescan && self.active_monero_wallet().is_none_or(|saved| saved.address != address) {
                                    *error = Some("Stored Monero address does not match this wallet".into());
                                    self.modal = Some(modal);
                                    return;
                                }
                                self.stop_monero();
                                *checking = true;
                                *error = None;
                                let wallet_id = wallet_id.clone();
                                let request = self.monero_request;
                                let tx = self.event_tx.clone();
                                let node_url = self.monero_node_url();
                                self.monero_task = Some(tokio::spawn(async move {
                                    let client = monero_client(&node_url);
                                    let result = gem_monero::rpc::prepare_scan(&client, point)
                                        .await
                                        .map(|scan| crate::storage::MoneroWalletState { address, scan, disabled: false })
                                        .map_err(|error| error.to_string());
                                    let _ = tx.send(BackgroundEvent::MoneroPrepared { wallet_id, request, result });
                                }));
                            }
                            None => *error = Some("Enter a block height or a date in YYYY-MM-DD format".into()),
                        },
                        _ => {}
                    }
                }
            }
            Modal::MoneroNode { setup_wallet_id, url, error } => match key.command {
                Command::Back => {
                    if let Some(wallet) = self.portfolio.active_wallet.clone().filter(|wallet| Some(&wallet.id) == setup_wallet_id.as_ref()) {
                        self.open_monero(wallet);
                    }
                    return;
                }
                _ if is_erase_input(key) => {
                    backspace_string(url, key);
                    *error = None;
                }
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                    url.push(ch);
                    *error = None;
                }
                Command::Submit => match validate_monero_node_url(url) {
                    Ok(maybe_url) => match self.save_monero_node(maybe_url) {
                        Ok(()) => {
                            self.set_status(format!("Monero node set to {}", self.monero_node_url()), false);
                            if let Some(wallet) = self.portfolio.active_wallet.clone().filter(|wallet| Some(&wallet.id) == setup_wallet_id.as_ref()) {
                                self.open_monero(wallet);
                            }
                            return;
                        }
                        Err(err) => *error = Some(err),
                    },
                    Err(err) => *error = Some(err),
                },
                _ => {}
            },
            Modal::UnlockSaveWarning { pending_action } => {
                if matches!(key.command, Command::Submit | Command::Back) {
                    self.finish_unlock(pending_action.take());
                    return;
                }
            }
            Modal::Unlock {
                passphrase,
                error,
                pending_action,
                remember_focused,
                #[cfg(any(target_os = "linux", windows))]
                remember,
            } => match key.command {
                #[cfg(any(target_os = "linux", windows))]
                Command::NextField | Command::PreviousField | Command::Up | Command::Down if self.wallet_service.remember_allowed => *remember_focused = !*remember_focused,
                #[cfg(any(target_os = "linux", windows))]
                Command::Character(' ') if *remember_focused => *remember = !*remember,
                Command::Back => {
                    *passphrase = Zeroizing::new(String::new());
                    return;
                }
                Command::Character('r') if key.modifiers.contains(Modifiers::CONTROL) => {
                    *passphrase = Zeroizing::new(String::new());
                    self.modal = Some(Modal::ConfirmResetApp { confirmation: String::new(), error: None });
                    return;
                }
                _ if !*remember_focused && is_erase_input(key) => backspace_secret(passphrase, key),
                Command::Character(ch) if !*remember_focused && (key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT) => passphrase.push(ch),
                Command::Submit => {
                    let attempt = std::mem::take(passphrase);
                    *remember_focused = false;
                    #[cfg(any(target_os = "linux", windows))]
                    let result = if *remember {
                        self.wallet_service.remember_unlock(attempt).map(|saved| !saved)
                    } else {
                        self.wallet_service.unlock(attempt).map(|()| false)
                    };
                    #[cfg(not(any(target_os = "linux", windows)))]
                    let result = self.wallet_service.unlock(attempt).map(|()| false);
                    match result {
                        Ok(save_failed) => {
                            if save_failed {
                                self.modal = Some(Modal::UnlockSaveWarning { pending_action: pending_action.take() });
                            } else {
                                self.set_status("Wallet unlocked", false);
                                self.finish_unlock(pending_action.take());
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
            Modal::ConfirmSend { prepared } => match key.command {
                Command::Back | Command::Character('n') => {
                    if let Some(form) = ContractForm::from_review(prepared) {
                        self.modal = Some(Modal::Contract(Box::new(form)));
                    } else {
                        self.set_status("Transfer cancelled", false);
                    }
                    return;
                }
                Command::Submit if matches!(prepared.load_input.input_type, TransactionInputType::Generic { .. }) => {}
                Command::Submit | Command::Character('y') => {
                    let prepared = prepared.clone();
                    if self.wallet_service.is_unlocked() {
                        self.recheck_send(*prepared);
                        return;
                    }
                    self.modal = Some(Modal::unlock(Some("Unlock wallet to sign transaction".to_string()), Some(UnlockAction::Send(prepared))));
                    return;
                }
                _ => {}
            },
            Modal::SendResult { explorer_url, hashes, .. } => match key.command {
                Command::Back | Command::Submit => return,
                Command::Character('y') => {
                    if let Some(text) = explorer_url.clone().or_else(|| hashes.first().cloned()) {
                        self.pending_copy = Some(text);
                        self.set_status("Copied explorer link / tx hash via OSC 52", false);
                    }
                }
                _ => {}
            },
            Modal::ManageChains { filter, filtering, selected } => {
                let chains = self.manage_chains_list(filter);
                let count = chains.len();
                *selected = (*selected).min(count.saturating_sub(1));
                if *filtering {
                    if handle_inline_filter_input(filter, filtering, key) {
                        *selected = 0;
                    }
                } else {
                    match navigation {
                        Command::Back => return,
                        Command::Character('/') => *filtering = true,
                        Command::Down | Command::Character('j') if count > 0 => {
                            *selected = (*selected + step).min(count - 1);
                        }
                        Command::Up | Command::Character('k') => {
                            *selected = selected.saturating_sub(step);
                        }
                        Command::Submit | Command::Character(' ') => {
                            if let Some(&chain) = chains.get(*selected)
                                && let Some(wallet) = self.portfolio.active_wallet.clone()
                            {
                                if self.toggle_chain(wallet, chain) {
                                    return;
                                }
                                *selected = self.manage_chains_list(filter).iter().position(|candidate| *candidate == chain).unwrap_or(*selected);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Modal::AddToken {
                page,
                chain_index,
                token_address,
                focus_address,
                error,
            } => match page {
                AddTokenPage::Find(picker) => {
                    if matches!(key.command, Command::Back | Command::Character('h')) {
                        if let PickerScan::Loading(task) = &picker.scan {
                            task.abort();
                        }
                        *page = AddTokenPage::Form;
                    } else if self.handle_token_picker(key, picker) {
                        return;
                    }
                }
                AddTokenPage::ChainSearch(search) => {
                    let chains = self.token_capable_chains();
                    if key.command == Command::Back {
                        *page = AddTokenPage::Form;
                    } else if let Some(network) = search.select(key, chains.iter().copied())
                        && let Some(index) = chains.iter().position(|chain| *chain == network)
                    {
                        *chain_index = index;
                        *focus_address = true;
                        *error = None;
                        *page = AddTokenPage::Form;
                    }
                }
                AddTokenPage::Form => {
                    let token_chains = self.token_capable_chains();
                    if token_chains.is_empty() {
                        self.set_status("No token-capable chains enabled", true);
                        return;
                    }
                    *chain_index = (*chain_index).min(token_chains.len() - 1);
                    match key.command {
                        Command::Character('f') if key.modifiers == Modifiers::CONTROL => {
                            let chain = token_chains[*chain_index];
                            if self.busy_label.is_some() {
                                *error = Some("Wait for the current operation to finish".into());
                            } else if let Some(wallet) = &self.portfolio.active_wallet
                                && let Some(account) = wallet.account(chain)
                            {
                                let address = account.address.clone();
                                let network = self.network.clone();
                                let tx = self.event_tx.clone();
                                let enabled = self.portfolio.assets.iter().filter(|asset| asset.chain() == chain).map(|asset| asset.id.clone()).collect();
                                let task = tokio::spawn(async move {
                                    let result = network.discover_tokens(chain, address, enabled).await;
                                    let _ = tx.send(BackgroundEvent::TokensFound(tokio::task::id(), result));
                                });
                                *error = None;
                                *page = AddTokenPage::Find(Box::new(TokenPicker {
                                    wallet_id: wallet.id.clone(),
                                    chain,
                                    address: account.address.clone(),
                                    scan: PickerScan::Loading(task),
                                    selected: 0,
                                    checked: BTreeSet::new(),
                                    error: None,
                                }));
                            } else {
                                *error = Some(format!("No wallet address for {chain}"));
                            }
                        }
                        Command::Back => return,
                        Command::Up | Command::Down | Command::NextField | Command::PreviousField => *focus_address = !*focus_address,
                        Command::Character('/') if !*focus_address => {
                            *page = AddTokenPage::ChainSearch(ChainSearch {
                                query: String::new(),
                                selected: *chain_index,
                            });
                        }
                        Command::Left if !*focus_address => {
                            *chain_index = (*chain_index + token_chains.len() - 1) % token_chains.len();
                        }
                        Command::Right | Command::Character(' ') if !*focus_address => {
                            *chain_index = (*chain_index + 1) % token_chains.len();
                        }
                        _ if *focus_address && is_erase_input(key) => backspace_string(token_address, key),
                        Command::Character(ch) if *focus_address && (key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT) => {
                            token_address.push(ch);
                        }
                        Command::Submit => {
                            if !*focus_address {
                                *focus_address = true;
                            } else if let Some(wallet) = &self.portfolio.active_wallet {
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
            },
            Modal::AddNode { chain, url, error } => match key.command {
                Command::Back => return,
                _ if is_erase_input(key) => backspace_string(url, key),
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                    url.push(ch);
                }
                Command::Submit => {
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
            Modal::WalletExport { wallet, selected } => match navigation {
                Command::Back => return,
                Command::Down | Command::Character('j') => *selected = (*selected + step).min(WalletAction::options(wallet).len() - 1),
                Command::Up | Command::Character('k') => *selected = selected.saturating_sub(step),
                Command::Submit => {
                    self.open_wallet_action(wallet.clone(), WalletAction::options(wallet)[*selected]);
                    return;
                }
                _ => {}
            },
            Modal::PickPrivateKey { wallet, selected } => match navigation {
                Command::Back => {
                    self.modal = Some(Modal::wallet_menu(WalletAction::PrivateKey, wallet));
                    return;
                }
                Command::Down | Command::Character('j') => *selected = (*selected + step).min(private_key_options(wallet, &self.store).count().saturating_sub(1)),
                Command::Up | Command::Character('k') => *selected = selected.saturating_sub(step),
                Command::Submit => {
                    if let Some(option) = private_key_options(wallet, &self.store).nth(*selected) {
                        self.prompt_secret_export(wallet.clone(), option, Some(*selected));
                    }
                    return;
                }
                _ => {}
            },
            Modal::PickMessageChain { wallet, action, selected } => match navigation {
                Command::Back => {
                    let choice = match action {
                        MessageAction::Sign => WalletAction::Sign,
                        MessageAction::Verify => WalletAction::Verify,
                    };
                    self.modal = Some(Modal::wallet_menu(choice, wallet));
                    return;
                }
                Command::Up | Command::Character('k') => *selected = selected.saturating_sub(step),
                Command::Down | Command::Character('j') => {
                    let count = match action {
                        MessageAction::Sign => signing_accounts(wallet).count(),
                        MessageAction::Verify => MessageFormat::verification_chains().count(),
                    };
                    *selected = (*selected + step).min(count.saturating_sub(1));
                }
                Command::Submit => {
                    self.modal = match action {
                        MessageAction::Sign => {
                            let Some(account) = signing_accounts(wallet).nth(*selected).cloned() else { return };
                            if !self.wallet_service.is_unlocked() {
                                self.modal = Some(Modal::unlock(
                                    Some("Unlock the wallet to sign a message".to_string()),
                                    Some(UnlockAction::SignMessage { wallet: Box::new(wallet.clone()), account }),
                                ));
                                return;
                            }
                            Some(Modal::SignMessage {
                                wallet: wallet.clone(),
                                account,
                                message: String::new(),
                                field: MessageField::Message,
                            })
                        }
                        MessageAction::Verify => MessageFormat::verification_chains().nth(*selected).map(|(chain, format)| Modal::VerifyMessage {
                            wallet: wallet.clone(),
                            form: VerifyMessageForm {
                                chain,
                                format,
                                address: String::new(),
                                message: String::new(),
                                signature: String::new(),
                                field: MessageField::Address,
                                result: None,
                            },
                        }),
                    };
                    return;
                }
                _ => {}
            },
            Modal::SignMessage { wallet, account, message, field } => match key.command {
                Command::Back => {
                    let selected = signing_accounts(wallet).position(|candidate| candidate == account).unwrap_or_default();
                    self.modal = Some(Modal::PickMessageChain {
                        wallet: wallet.clone(),
                        action: MessageAction::Sign,
                        selected,
                    });
                    return;
                }
                Command::Up => *field = MessageField::Message,
                Command::Down => *field = MessageField::Submit,
                Command::NextField | Command::PreviousField => *field = if *field == MessageField::Message { MessageField::Submit } else { MessageField::Message },
                Command::Submit if *field == MessageField::Submit => {
                    if message.is_empty() {
                        self.set_status("Enter a message to sign", true);
                    } else {
                        let validation = MessageFormat::for_chain(account.chain).ok_or("Unsupported message format").and_then(|format| format.validate_message(message));
                        match validation {
                            Ok(()) => {
                                self.modal = Some(Modal::ReviewMessage {
                                    wallet: wallet.clone(),
                                    account: account.clone(),
                                    message: std::mem::take(message),
                                    scroll: 0,
                                    near_check: None,
                                    error: None,
                                });
                                return;
                            }
                            Err(reason) => self.set_status(reason, true),
                        }
                    }
                }
                Command::Submit if *field == MessageField::Message => message.push('\n'),
                Command::Erase if *field == MessageField::Message => {
                    message.pop();
                }
                _ if is_ctrl_u(key) && *field == MessageField::Message => message.clear(),
                Command::Character(ch) if *field == MessageField::Message && (key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT) => message.push(ch),
                _ => {}
            },
            Modal::ReviewMessage {
                wallet,
                account,
                message,
                scroll,
                near_check,
                error,
            } => match navigation {
                Command::Back => {
                    self.modal = Some(Modal::SignMessage {
                        wallet: wallet.clone(),
                        account: account.clone(),
                        message: std::mem::take(message),
                        field: MessageField::Message,
                    });
                    return;
                }
                Command::Up | Command::Character('k') => *scroll = (*scroll).min(self.scroll.review_end.get()).saturating_sub(step as u16),
                Command::Down | Command::Character('j') => *scroll = scroll.saturating_add(step as u16).min(self.scroll.review_end.get()),
                Command::Submit if account.chain == Chain::Near => {
                    if near_check.is_none() {
                        self.message_key_request = self.message_key_request.wrapping_add(1);
                        let request = self.message_key_request;
                        *near_check = Some(request);
                        *error = None;
                        let account = account.clone();
                        let network = self.network.clone();
                        let tx = self.event_tx.clone();
                        tokio::spawn(async move {
                            let result = network.verify_near_full_access(&account).await;
                            let _ = tx.send(BackgroundEvent::NearMessageKeyChecked { request, result });
                        });
                    }
                }
                Command::Submit => match self.wallet_service.sign_text(wallet, account, message) {
                    Ok(signature) => {
                        self.modal = Some(Modal::MessageSignature { account: account.clone(), signature });
                        return;
                    }
                    Err(reason) => *error = Some(reason),
                },
                _ => {}
            },
            Modal::MessageSignature { signature, .. } => match key.command {
                Command::Back | Command::Submit => return,
                Command::Character('y') => {
                    self.pending_copy = Some(signature.clone());
                    self.set_status("Copied the message signature", false);
                }
                _ => {}
            },
            Modal::VerifyMessage { wallet, form } => match key.command {
                Command::Back => {
                    let selected = MessageFormat::verification_chains().position(|(chain, _)| chain == form.chain).unwrap_or_default();
                    self.modal = Some(Modal::PickMessageChain {
                        wallet: wallet.clone(),
                        action: MessageAction::Verify,
                        selected,
                    });
                    return;
                }
                Command::PreviousField if form.field == MessageField::Address => form.field = MessageField::Submit,
                Command::NextField if form.field == MessageField::Submit => form.field = MessageField::Address,
                Command::Up | Command::PreviousField => {
                    form.field = match form.field {
                        MessageField::Address | MessageField::Message => MessageField::Address,
                        MessageField::Signature => MessageField::Message,
                        MessageField::Submit => MessageField::Signature,
                    }
                }
                Command::Down | Command::NextField => {
                    form.field = match form.field {
                        MessageField::Address => MessageField::Message,
                        MessageField::Message => MessageField::Signature,
                        MessageField::Signature | MessageField::Submit => MessageField::Submit,
                    }
                }
                Command::Submit if form.field == MessageField::Submit => form.result = Some(form.format.verify(&form.address, &form.message, &form.signature)),
                Command::Submit if form.field == MessageField::Message => {
                    form.message.push('\n');
                    form.result = None;
                }
                Command::Erase => {
                    if let Some(input) = form.input() {
                        input.pop();
                        form.result = None;
                    }
                }
                _ if is_ctrl_u(key) => {
                    if let Some(input) = form.input() {
                        input.clear();
                        form.result = None;
                    }
                }
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                    if let Some(input) = form.input() {
                        input.push(ch);
                        form.result = None;
                    }
                }
                _ => {}
            },
            Modal::ExportSecretPrompt {
                wallet,
                kind,
                chain_selection,
                passphrase,
                error,
            } => match key.command {
                Command::Back => {
                    *passphrase = Zeroizing::new(String::new());
                    if let Some(selected) = *chain_selection {
                        self.modal = Some(Modal::PickPrivateKey { wallet: wallet.clone(), selected });
                    }
                    return;
                }
                _ if is_erase_input(key) => backspace_secret(passphrase, key),
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                    passphrase.push(ch);
                }
                Command::Submit => {
                    let attempt = std::mem::replace(passphrase, Zeroizing::new(String::new()));
                    let result = match kind {
                        WalletSecret::SeedPhrase | WalletSecret::ImportedPrivateKey(_) => self.wallet_service.export_secret(wallet, attempt),
                        WalletSecret::PrivateKey(account) => self.wallet_service.export_account_key(wallet, account, attempt),
                        WalletSecret::MoneroKeys { address } => self.wallet_service.export_monero_keys(wallet, address, attempt),
                    };
                    match result {
                        Ok(exported) => {
                            self.modal = Some(Modal::ExportSecretReveal {
                                wallet: wallet.clone(),
                                chain_selection: *chain_selection,
                                selected: 0,
                                seed_visible: false,
                                copy_status: SecretCopy::Idle,
                                targets: Default::default(),
                                shared_networks: match kind {
                                    WalletSecret::SeedPhrase | WalletSecret::ImportedPrivateKey(_) | WalletSecret::MoneroKeys { .. } => Vec::new(),
                                    WalletSecret::PrivateKey(account) => wallet
                                        .accounts
                                        .iter()
                                        .filter(|other| other.chain != account.chain && other.derivation_path == account.derivation_path)
                                        .map(|other| other.chain)
                                        .collect(),
                                },
                                kind: kind.clone(),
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
            Modal::ExportSecretReveal {
                wallet,
                chain_selection,
                kind,
                secret,
                selected,
                seed_visible,
                copy_status,
                ..
            } => {
                let keys = kind.keys(secret);
                match key.command {
                    Command::Back => {
                        if let Some(index) = *chain_selection {
                            self.modal = Some(Modal::PickPrivateKey { wallet: wallet.clone(), selected: index });
                        } else if !keys.is_empty() {
                            self.modal = Some(Modal::wallet_menu(WalletAction::PrivateKey, wallet));
                        }
                        return;
                    }
                    Command::Submit | Command::Character('q') => return,
                    Command::Down | Command::Character('j') => {
                        *selected = (*selected + 1).min(keys.len().saturating_sub(1));
                        *copy_status = SecretCopy::Idle;
                    }
                    Command::Up | Command::Character('k') => {
                        *selected = selected.saturating_sub(1);
                        *copy_status = SecretCopy::Idle;
                    }
                    Command::Character('s') if key.modifiers.is_empty() && matches!(kind, WalletSecret::SeedPhrase) => *seed_visible = !*seed_visible,
                    Command::Character('y') if key.modifiers.is_empty() && (matches!(kind, WalletSecret::SeedPhrase) || !keys.is_empty()) => *copy_status = SecretCopy::Requested,
                    _ => {}
                }
            }
            Modal::RenameWallet { wallet, name, error } => match key.command {
                Command::Back => return,
                _ if is_erase_input(key) => {
                    backspace_string(name, key);
                    *error = None;
                }
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                    name.push(ch);
                    *error = None;
                }
                Command::Submit => match self.store.edit_wallet(wallet, name) {
                    Ok(updated) => {
                        self.reload_active_wallet_data();
                        self.set_status(format!("Renamed wallet to '{}'", updated.name), false);
                        return;
                    }
                    Err(err) => *error = Some(err),
                },
                _ => {}
            },
            Modal::WalletGroups { names, selected, wallet } => match navigation {
                Command::Back => return,
                Command::Down | Command::Character('j') => *selected = (*selected + step).min(names.len() - 1),
                Command::Up | Command::Character('k') => *selected = selected.saturating_sub(step),
                Command::Character('d') if key.modifiers.is_empty() => self.delete_wallet_group(names, selected),
                Command::Character('a' | 'r') => {
                    self.edit_wallet_group(names, *selected, wallet.take(), key.command == Command::Character('r'));
                    return;
                }
                Command::Submit => {
                    if names[*selected] != self.store.current_group_name()
                        && let Err(error) = self.change_wallet_group(GroupChange::Select(*selected), wallet.as_ref(), &names[*selected])
                    {
                        self.set_status(error, true);
                    }
                    return;
                }
                _ => {}
            },
            Modal::GroupName { rename, selected, wallet, name, error } => match key.command {
                _ if is_erase_input(key) => {
                    backspace_string(name, key);
                    *error = None;
                }
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                    name.push(ch);
                    *error = None;
                }
                Command::Back | Command::Submit => {
                    if key.command == Command::Submit {
                        let result = if *rename {
                            self.store.change_wallet_group(GroupChange::Rename(*selected, name), None)
                        } else {
                            self.change_wallet_group(GroupChange::Create(name), wallet.as_ref(), name)
                        };
                        if let Err(err) = result {
                            *error = Some(err);
                            self.modal = Some(modal);
                            return;
                        }
                    }
                    if *rename || key.command == Command::Back {
                        let (names, _) = self.store.wallet_groups();
                        self.modal = Some(Modal::WalletGroups {
                            names,
                            selected: *selected,
                            wallet: wallet.take(),
                        });
                    }
                    return;
                }
                _ => {}
            },
            Modal::ConfirmDeleteWallet { wallet } => match key.command {
                Command::Back => return,
                Command::Submit if key.modifiers.is_empty() => {
                    let name = wallet.name.clone();
                    match self.wallet_service.delete_wallet(wallet) {
                        Ok(()) => {
                            self.reload_active_wallet_data();
                            if !self.store.has_wallets() {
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
            } => match key.command {
                Command::Back => {
                    *current = Zeroizing::new(String::new());
                    *new_password = Zeroizing::new(String::new());
                    *confirm_password = Zeroizing::new(String::new());
                    return;
                }
                Command::Down | Command::NextField => {
                    *focus = match focus {
                        ChangePasswordField::Current => ChangePasswordField::New,
                        ChangePasswordField::New => ChangePasswordField::Confirm,
                        ChangePasswordField::Confirm => ChangePasswordField::Current,
                    };
                }
                Command::Up | Command::PreviousField => {
                    *focus = match focus {
                        ChangePasswordField::Current => ChangePasswordField::Confirm,
                        ChangePasswordField::New => ChangePasswordField::Current,
                        ChangePasswordField::Confirm => ChangePasswordField::New,
                    };
                }
                _ if is_erase_input(key) => match focus {
                    ChangePasswordField::Current => backspace_secret(current, key),
                    ChangePasswordField::New => backspace_secret(new_password, key),
                    ChangePasswordField::Confirm => backspace_secret(confirm_password, key),
                },
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => match focus {
                    ChangePasswordField::Current => current.push(ch),
                    ChangePasswordField::New => new_password.push(ch),
                    ChangePasswordField::Confirm => confirm_password.push(ch),
                },
                Command::Submit => {
                    if *focus != ChangePasswordField::Confirm {
                        *focus = match focus {
                            ChangePasswordField::Current => ChangePasswordField::New,
                            ChangePasswordField::New | ChangePasswordField::Confirm => ChangePasswordField::Confirm,
                        };
                    } else if let Err(err) = LockPasswordRequirement::CreateNew.validate(new_password.len(), new_password == confirm_password) {
                        *error = Some(err.into());
                    } else {
                        let cur = std::mem::replace(current, Zeroizing::new(String::new()));
                        let next = std::mem::replace(new_password, Zeroizing::new(String::new()));
                        *confirm_password = Zeroizing::new(String::new());
                        match self.wallet_service.change_lock_password(cur, next) {
                            Ok(()) => {
                                self.set_status("Global lock password updated across all wallets", false);
                                return;
                            }
                            Err(err) => {
                                if self.store.data_dir().join(".rekey.pending").try_exists().unwrap_or(true) {
                                    self.wallet_service.lock();
                                    self.should_quit = true;
                                }
                                *error = Some(err);
                            }
                        }
                    }
                }
                _ => {}
            },
            Modal::ConfirmResetApp { confirmation, error } => match key.command {
                Command::Back => return,
                _ if is_erase_input(key) => backspace_string(confirmation, key),
                Command::Character(ch) if key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT => {
                    confirmation.push(ch);
                }
                Command::Submit => {
                    if confirmation.trim() != "RESET" {
                        *error = Some("Type RESET in all caps to confirm".to_string());
                    } else {
                        match self.wallet_service.reset_all_data() {
                            Ok(()) => {
                                self.reload_active_wallet_data();
                                if self.statistics.has_started_refresh() {
                                    self.statistics.refresh(&[], &self.store, self.network.clone(), self.event_tx.clone());
                                }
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

    fn handle_token_picker(&mut self, key: Input, picker: &mut TokenPicker) -> bool {
        let PickerScan::Finished(Ok(results)) = &picker.scan else { return false };
        if results.tokens.is_empty() {
            return false;
        }
        let (code, step) = navigation_input(key, self.scroll.visible_rows.get());
        match code {
            Command::Up | Command::Character('k') => picker.selected = picker.selected.saturating_sub(step),
            Command::Down | Command::Character('j') => picker.selected = (picker.selected + step).min(results.tokens.len() - 1),
            Command::Character(' ') => {
                if !picker.checked.insert(picker.selected) {
                    picker.checked.remove(&picker.selected);
                }
            }
            Command::Submit if !picker.checked.is_empty() => {
                if !self
                    .portfolio
                    .active_wallet
                    .as_ref()
                    .is_some_and(|wallet| wallet.id == picker.wallet_id && wallet.account(picker.chain).is_some_and(|account| account.address == picker.address))
                {
                    picker.error = Some("Wallet address changed. Run the scan again.".into());
                    return false;
                }
                let assets = picker.checked.iter().map(|&index| results.tokens[index].clone());
                if let Err(error) = self.store.add_assets(&picker.wallet_id, assets) {
                    picker.error = Some(error);
                    return false;
                }
                self.reload_active_wallet_data();
                self.spawn_refresh_balances();
                self.set_status(format!("Added {} token(s)", picker.checked.len()), false);
                return true;
            }
            _ => {}
        }
        false
    }

    pub fn token_capable_chains(&self) -> Vec<Chain> {
        self.ordered_wallet_chains().into_iter().filter(|chain| *chain != Chain::HyperCore && chain.default_asset_type().is_some()).collect()
    }

    pub fn portfolio_add_token_chain_index(&self, groups: &[PortfolioGroup]) -> Option<usize> {
        let group = groups.get(self.portfolio_selected)?;
        let chains = self.token_capable_chains();
        group.holdings.iter().find_map(|holding| chains.iter().position(|chain| *chain == holding.asset.chain()))
    }

    fn recheck_send(&mut self, prepared: PreparedTransfer) {
        let Some(wallet) = self.portfolio.active_wallet.clone() else { return };
        if wallet.wallet_type == WalletType::View || !wallet.accounts.iter().any(|a| a.chain == prepared.chain && a.address == prepared.from_address) {
            self.set_status("The selected wallet cannot sign for this sender", true);
            return;
        }
        if self.broadcasting || self.swap_submitting || self.store.uncertain_send(&wallet.id).is_some() {
            self.set_status("Broadcast unresolved. Press U from the portfolio to review.", true);
            return;
        }
        let payments = prepared.load_input.metadata.payments();
        if self.store.wallet_transactions(&wallet.id).iter().any(|tx| {
            let same_recipients = if payments.is_empty() { tx.to == prepared.to_address } else { tx.utxo_outputs.as_deref() == Some(payments) };
            !tx.state.is_completed() && tx.asset_id == prepared.asset.id && tx.from == prepared.from_address && same_recipients && tx.value == prepared.value && tx.memo == prepared.memo
        }) {
            self.set_status("Matching transaction is still pending", true);
            return;
        }
        self.check_id = self.check_id.wrapping_add(1);
        let id = self.check_id;
        self.modal = Some(Modal::CheckingSend(id));
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let result = network.recheck_transfer(&wallet, &prepared).await;
            let _ = tx.send(BackgroundEvent::Rechecked(id, wallet.id, Box::new(prepared), result));
        });
    }

    fn sign_and_broadcast(&mut self, prepared: PreparedTransfer) {
        let Some(wallet) = self.portfolio.active_wallet.clone() else {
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
        if payloads.is_empty() {
            self.set_status("Signer returned no transactions", true);
            return;
        }
        let amount = BigNumberFormatter::plain_value(&prepared.value, prepared.asset.decimals).unwrap_or_else(|_| format!("{} base units", prepared.value));
        let destinations = if prepared.load_input.metadata.payments().is_empty() {
            prepared.to_address.clone()
        } else {
            prepared.load_input.metadata.payments().iter().map(|p| format!("{} ({} base units)", p.address, p.value)).collect::<Vec<_>>().join(", ")
        };
        let details = format!("{amount} {} ({}) from {} to {destinations}", prepared.asset.symbol, prepared.asset.id, prepared.from_address);
        if let Err(e) = self.store.mark_send(&wallet_id, Some(details)) {
            self.set_status(e, true);
            return;
        }
        self.broadcasting = true;
        self.busy_label = Some(format!("Broadcasting {} transaction...", prepared.chain));

        tokio::spawn(async move {
            let result = network
                .broadcast_transactions(&wallet_id, &prepared, payloads)
                .await
                .map_err(|e| format!("Unresolved broadcast. Check before retrying (U). {e}"));
            let _ = tx.send(BackgroundEvent::TransferBroadcast { wallet_id, prepared, result });
        });
    }

    pub fn spawn_refresh_balances(&mut self) {
        if self.wallet_service.is_unlocked()
            && let Some(wallet) = self.portfolio.active_wallet.as_ref()
            && wallet.id.chain() == Some(Chain::Ton)
            && wallet.accounts.is_empty()
            && wallet.wallet_type != WalletType::View
        {
            if let Err(error) = self.wallet_service.add_missing_ton_addresses(wallet) {
                self.set_status(error, true);
                return;
            }
            self.reload_active_wallet_data();
        }
        self.refresh_display_rates();
        self.spawn_refresh_balances_inner(false);
    }

    pub fn filtered_hypercore_tokens(&self) -> impl Iterator<Item = &HypercoreTokenBalance> {
        let query = self.portfolio_filter.trim().to_ascii_lowercase();
        let mut tokens: Vec<_> = self.hypercore_balances.iter().flat_map(HypercoreBalances::tokens_with_balance).filter(|token| defi_token_matches(token, &query)).collect();
        tokens.sort_by_key(|token| !self.portfolio.pins.contains(&format!("defi:{}", token.index)));
        tokens.into_iter()
    }

    pub fn hypercore_portfolio_value(&self, groups: &[PortfolioGroup]) -> Option<(f64, Option<f64>)> {
        let (gross_usd, gross_pnl) = market_totals(self.filtered_hypercore_tokens().filter_map(|token| Some((token.usd_value()?, token.market_pnl()))))?;

        let mut overlap_usd = 0.0;
        let mut overlap_pnl = 0.0;
        for holding in groups.iter().flat_map(|group| &group.holdings).filter(|holding| holding.asset.chain() == Chain::HyperCore) {
            let asset = &holding.asset;
            if !self.filtered_hypercore_tokens().any(|token| token.includes_priced_spot(&asset.id)) {
                continue;
            }
            if let Some((balance, price)) = self.portfolio.holding_balance(asset, &holding.address).zip(self.portfolio.prices.get(&asset.id.to_string()))
                && holding.usd_value.is_some()
            {
                let spot_usd = BigNumberFormatter::f64_value(balance.balance.available.clone(), asset.decimals) * price.price;
                overlap_usd += spot_usd;
                overlap_pnl += asset_pnl_usd(spot_usd, price.price_change_percentage_24h);
            }
        }
        Some((gross_usd - overlap_usd, gross_pnl.map(|pnl| pnl - overlap_pnl)))
    }

    fn hypercore_addresses(&self) -> BTreeSet<String> {
        self.portfolio
            .active_wallet
            .iter()
            .flat_map(|wallet| &wallet.accounts)
            .filter(|account| account.chain == Chain::HyperCore)
            .map(|account| account.address.to_ascii_lowercase())
            .collect()
    }

    fn spawn_refresh_hypercore_balances(&mut self) {
        self.hypercore_balance_request = self.hypercore_balance_request.wrapping_add(1);
        let addresses = self.hypercore_addresses();
        self.hypercore_pending = !addresses.is_empty();
        if !self.hypercore_pending {
            return;
        }
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        let request = self.hypercore_balance_request;
        tokio::spawn(async move {
            let balances = network.fetch_hypercore_balances(addresses.into_iter().collect()).await;
            let _ = tx.send(BackgroundEvent::HypercoreBalancesLoaded { request, balances });
        });
    }

    fn spawn_refresh_balances_inner(&mut self, discover_near: bool) {
        let Some(wallet) = self.portfolio.begin_refresh(self.local_scan_asset()) else {
            return;
        };
        self.spawn_refresh_hypercore_balances();
        let assets = self.portfolio.assets.clone();
        let assets_prices = self.display_price_assets();
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        let balance_refresh_id = self.portfolio.balance_refresh_id;
        let price_refresh_id = self.portfolio.price_refresh_id;
        self.busy_label = Some("Refreshing balances & prices...".to_string());

        tokio::spawn(async move {
            let (progress_tx, mut progress_rx) = mpsc::unbounded_channel();
            let tx_progress = tx.clone();
            let wid = wallet.id.clone();
            let forward_handle = tokio::spawn(async move {
                while let Some(updates) = progress_rx.recv().await {
                    let _ = tx_progress.send(BackgroundEvent::BalanceFetchProgress {
                        wallet_id: wid.clone(),
                        refresh_id: balance_refresh_id,
                        updates,
                    });
                }
            });

            let network_prices = network.clone();
            let tx_prices = tx.clone();
            let price_wallet_id = wallet.id.clone();
            let price_fut = async move {
                let outcome = network_prices.fetch_prices(&assets_prices).await;
                let _ = tx_prices.send(BackgroundEvent::PricesLoaded {
                    wallet_id: Some(price_wallet_id),
                    refresh_id: price_refresh_id,
                    outcome,
                });
            };

            let balance_fut = async {
                if discover_near {
                    network.fetch_balances_with_near_discovery(&wallet, &assets, Some(progress_tx)).await
                } else {
                    let (balances, errors) = network.fetch_balances(&wallet, &assets, Some(progress_tx)).await;
                    (balances, Vec::new(), errors)
                }
            };

            let ((balances, discovered_accounts, errors), ()) = tokio::join!(balance_fut, price_fut);
            let _ = forward_handle.await;

            let _ = tx.send(BackgroundEvent::BalancesLoaded {
                wallet_id: wallet.id.clone(),
                refresh_id: balance_refresh_id,
                balances,
                discovered_accounts,
                prices: HashMap::new(),
                errors,
            });
            let (staking_balances, staking_errors) = network.fetch_staking_balances(&wallet, &assets).await;
            let _ = tx.send(BackgroundEvent::StakingBalancesLoaded {
                wallet_id: wallet.id,
                refresh_id: balance_refresh_id,
                balances: staking_balances,
                errors: staking_errors,
            });
        });
    }

    fn spawn_initial_wallet_scan(&mut self, scope: WalletChainScan) -> Option<WalletChainScanState> {
        let wallet = self.portfolio.active_wallet.clone()?;
        let candidates = match scope {
            WalletChainScan::Sibling if wallet.wallet_type == WalletType::Single => Ok(wallet.accounts.clone()),
            WalletChainScan::AllChains | WalletChainScan::Sibling => self.wallet_service.derive_all_chain_accounts(&wallet),
            WalletChainScan::Ton => self.wallet_service.derive_ton_accounts(&wallet),
            WalletChainScan::AddressTypes => self.wallet_service.single_chain_candidates(&wallet),
        };
        let candidate_accounts = match candidates {
            Ok(accounts) => accounts,
            Err(error) => {
                self.set_status(format!("Could not derive addresses for discovery: {error}"), true);
                return None;
            }
        };
        let mut scan_state = WalletChainScanState::new(&wallet, scope);
        scan_state.statuses.retain(|(chain, _)| candidate_accounts.iter().any(|account| account.chain == *chain));
        let fallback_assets = self.portfolio.assets.clone();
        let local_asset = self.local_scan_asset();
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        self.portfolio.begin_discovery(self.local_scan_asset());
        self.busy_label = Some(
            match scope {
                WalletChainScan::AllChains => "Scanning all chains for balances...",
                WalletChainScan::Ton => "Checking TON wallet addresses...",
                WalletChainScan::AddressTypes => "Checking additional address types...",
                WalletChainScan::Sibling => "Scanning supported chains for balances...",
            }
            .to_string(),
        );

        tokio::spawn(async move {
            let (progress_tx, mut progress_rx) = mpsc::unbounded_channel();
            let tx_progress = tx.clone();
            let wid = wallet.id.clone();
            let forward_handle = tokio::spawn(async move {
                while let Some((chain, status)) = progress_rx.recv().await {
                    let _ = tx_progress.send(BackgroundEvent::WalletChainProgress { wallet_id: wid.clone(), chain, status });
                }
            });
            let (active_accounts, balances, errors) = network.scan_chain_balances(candidate_accounts, (scope != WalletChainScan::AddressTypes).then_some(progress_tx)).await;
            let _ = forward_handle.await;

            let mut price_assets: Vec<Asset> = if active_accounts.is_empty() {
                fallback_assets
            } else {
                let mut seen = HashSet::new();
                active_accounts.iter().filter(|acc| seen.insert(acc.chain)).map(|acc| crate::storage::portfolio_default_asset(acc.chain)).collect()
            };
            price_assets.extend(local_asset);
            let price_outcome = network.fetch_prices(&price_assets).await;
            let _ = tx.send(BackgroundEvent::WalletChainsScanned {
                wallet_id: wallet.id,
                scope,
                accounts: active_accounts,
                balances,
                prices: price_outcome.prices,
                price_errors: price_outcome.errors,
                errors,
            });
        });
        Some(scan_state)
    }

    pub fn spawn_refresh_prices(&mut self) {
        let assets = self.display_price_assets();
        if assets.is_empty() {
            return;
        }
        let refresh_id = self.portfolio.begin_price_refresh(self.local_scan_asset());
        let wallet_id = self.portfolio.active_wallet.as_ref().map(|w| w.id.clone());
        let network = self.network.clone();
        let tx = self.event_tx.clone();
        tokio::spawn(async move {
            let outcome = network.fetch_prices(&assets).await;
            let _ = tx.send(BackgroundEvent::PricesLoaded { wallet_id, refresh_id, outcome });
        });
    }

    pub fn spawn_refresh_nodes(&self) {
        let chains = self.ordered_node_chains();
        let network = self.network.clone();
        let tx = self.event_tx.clone();

        tokio::spawn(async move {
            let list = network.list_nodes(&chains).await;
            let _ = tx.send(BackgroundEvent::NodesLoaded(list));
        });
    }
}

fn take_onboarding_lock_password(req: LockPasswordRequirement, passphrase: &mut Zeroizing<String>) -> Option<Zeroizing<String>> {
    match req {
        LockPasswordRequirement::AlreadyUnlocked => None,
        LockPasswordRequirement::CreateNew | LockPasswordRequirement::VerifyExisting => Some(std::mem::replace(passphrase, Zeroizing::new(String::new()))),
    }
}

pub(crate) fn monero_balance_components(scan: gem_monero::MoneroBalance) -> primitives::Balance {
    let mut balance = primitives::Balance::coin_balance(scan.spendable.into());
    balance.frozen = scan.frozen.into();
    balance.locked = (scan.total - scan.spendable - scan.frozen).into();
    balance
}

fn node_chain_order(chain: Chain) -> (u8, Chain, Chain) {
    let (group, position) = match (chain, chain.chain_type()) {
        (Chain::Zcash | Chain::Monero, _) => (1, Chain::Zcash),
        (Chain::SeiEvm, _) => (3, chain),
        (Chain::Starknet, _) => (2, Chain::ZkSync),
        (_, ChainType::Bitcoin | ChainType::Kaspa) => (0, chain),
        (_, ChainType::Ethereum) => (2, chain),
        (_, ChainType::Cosmos) => (3, chain),
        (_, ChainType::Polkadot) => (4, chain),
        (_, ChainType::Aptos | ChainType::Sui) => (5, chain),
        (Chain::Hyperliquid | Chain::HyperCore, _) => (6, chain),
        _ => (7, chain),
    };
    (group, position, chain)
}

pub fn receive_components(balance: &AssetBalance) -> Vec<(&'static str, &num_bigint::BigUint)> {
    let b = &balance.balance;
    let mut parts = vec![("Available", &b.available)];
    for (label, qty) in [("Staked", &b.staked), ("Frozen", &b.frozen), ("Locked", &b.locked)] {
        if *qty != num_bigint::BigUint::ZERO {
            parts.push((label, qty));
        }
    }
    if parts.len() == 1 {
        parts.clear();
    }
    parts
}

fn monero_restore_point(input: &str) -> Option<gem_monero::rpc::RestorePoint> {
    let input = input.trim();
    if let Ok(height) = input.parse() {
        return Some(gem_monero::rpc::RestorePoint::Height(height));
    }
    let midnight = chrono::NaiveDate::parse_from_str(input, "%Y-%m-%d").ok()?.and_hms_opt(0, 0, 0)?;
    u64::try_from(midnight.and_utc().timestamp()).ok().map(gem_monero::rpc::RestorePoint::UnixTimestamp)
}

pub(crate) fn defi_token_matches(token: &HypercoreTokenBalance, query: &str) -> bool {
    "hyperliquid defi".contains(query) || token.symbol.to_ascii_lowercase().contains(query)
}

fn filtered_chains(filter: &str) -> Vec<Chain> {
    Chain::all().into_iter().filter(|chain| chain_matches_query(*chain, filter)).collect()
}

fn is_lock_shortcut(key: Input) -> bool {
    key.command == Command::Character('L') && (key.modifiers.is_empty() || key.modifiers == Modifiers::SHIFT)
}

pub(crate) fn navigation_input(key: Input, visible_rows: u16) -> (Command, usize) {
    if key.modifiers == Modifiers::CONTROL {
        let step = usize::from((visible_rows / 2).max(1));
        match key.command {
            Command::Character('u') => return (Command::Up, step),
            Command::Character('d') => return (Command::Down, step),
            _ => {}
        }
    }
    (key.command, 1)
}

fn is_ctrl_u(key: Input) -> bool {
    key.command == Command::Character('u') && key.modifiers == Modifiers::CONTROL
}

fn is_erase_input(key: Input) -> bool {
    key.command == Command::Erase || is_ctrl_u(key)
}

fn clears_whole_input(key: Input) -> bool {
    is_ctrl_u(key) || (key.command == Command::Erase && key.modifiers.contains(Modifiers::SHIFT))
}

fn backspace_string(value: &mut String, key: Input) {
    if clears_whole_input(key) {
        value.clear();
    } else {
        value.pop();
    }
}

fn backspace_secret(value: &mut Zeroizing<String>, key: Input) {
    if clears_whole_input(key) {
        *value = Zeroizing::new(String::new());
    } else {
        value.pop();
    }
}

fn handle_inline_filter_input(filter: &mut String, filtering: &mut bool, key: Input) -> bool {
    match key.command {
        Command::Back | Command::Submit => {
            *filtering = false;
            false
        }
        _ if is_erase_input(key) => {
            backspace_string(filter, key);
            true
        }
        Command::Character(ch) if !key.modifiers.intersects(Modifiers::CONTROL | Modifiers::ALT) => {
            filter.push(ch);
            true
        }
        _ => false,
    }
}

#[cfg(any(test, feature = "testkit"))]
pub mod testkit {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    pub fn test_app(name: &str) -> (App, std::path::PathBuf) {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_app_{name}_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let app = App::new(store, wallet_service, network, tx);
        (app, dir)
    }

    pub fn hypercore_request(app: &App) -> u64 {
        app.hypercore_balance_request
    }

    pub fn swap_request(app: &App) -> u64 {
        app.swap_request
    }

    pub fn scan_request(app: &App) -> u64 {
        app.monero_request
    }

    pub fn scan_running(app: &App) -> bool {
        app.monero_task.is_some()
    }

    pub fn abort_scan(app: &mut App) -> bool {
        let Some(task) = app.monero_task.take() else { return false };
        task.abort();
        true
    }

    pub fn select_group(app: &mut App, pin_key: &str) {
        app.opened_portfolio_group = Some(pin_key.into());
    }

    pub fn payments(app: &mut App) -> Vec<TransactionUtxoInput> {
        app.send_payments().unwrap()
    }

    pub fn update_balances(app: &mut App, wallet: &WalletId, updates: Vec<(String, AssetBalance)>) {
        app.save_spendable_balance_updates(wallet, updates);
    }

    pub fn finish_onboarding(app: &mut App, state: &mut OnboardingState, status: String) -> bool {
        app.finish_onboarding_success(state, status)
    }

    pub fn toggle_monero(app: &mut App, wallet: Wallet) {
        app.toggle_monero(wallet);
    }

    pub fn select_phrase(state: &mut OnboardingState, chain: Chain, kind: PhraseType) {
        state.multicoin = false;
        state.select_mnemonic_chain(chain);
        state.set_phrase_type(kind);
    }

    pub fn mnemonic_import(state: &OnboardingState) -> WalletImportKind {
        state.mnemonic_import().unwrap()
    }

    pub fn signed_types(app: &App, wallet: &Wallet, prepared: &PreparedTransfer) -> Vec<primitives::TransactionType> {
        app.wallet_service
            .sign_transaction_records(wallet, prepared.chain, prepared.signer_input())
            .unwrap()
            .into_iter()
            .map(|record| record.transaction_type)
            .collect()
    }

    pub fn verify_backup(app: &mut App) {
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::VerifyBackup);
        app.handle_input(Command::Submit.into());
        assert!(app.onboarding.as_ref().unwrap().error.is_some());
        for _ in 0..3 {
            let state = app.onboarding.as_ref().unwrap();
            let position = *state.backup_positions.last().unwrap();
            let word = Zeroizing::new(state.generated_words.as_ref().unwrap()[position].clone());
            app.handle_paste(&word);
            app.handle_input(Command::Submit.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::{test_app, verify_backup};
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn portfolio_balance_visibility_survives_lock_and_restart() {
        let (mut app, dir) = test_app("balance_visibility");
        app.wallet_service
            .create_wallet("Main".into(), app.wallet_service.generate_mnemonic(12).unwrap(), Zeroizing::default(), Some(Zeroizing::new("test-password".into())))
            .unwrap();
        app.onboarding = None;
        app.reload_active_wallet_data();
        let reopen = || {
            let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
            let service = Arc::new(WalletService::new(store.clone()).unwrap());
            let network = Arc::new(WalletNetwork::new(store.clone()));
            App::new(store, service, network, mpsc::unbounded_channel().0)
        };
        assert!(!app.portfolio.balances_hidden);
        app.tab = Tab::Portfolio;
        app.handle_input(Command::Character('V').into());
        app.handle_input(Command::Character('L').into());
        assert!(app.portfolio.balances_hidden && matches!(app.modal, Some(Modal::Unlock { .. })));
        drop(app);
        let mut app = reopen();
        assert!(app.portfolio.balances_hidden);
        app.handle_input(Command::Back.into());
        app.tab = Tab::Wallets;
        app.handle_input(Command::Character('V').into());
        assert!(!app.portfolio.balances_hidden);
        drop(app);
        assert!(!reopen().portfolio.balances_hidden);
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn legacy_monero_display_currency_requests_a_quote_without_enabling_scanning() {
        let (mut app, dir) = test_app("legacy_xmr_currency");
        GemPreferencesStore::set(app.store.as_ref(), "display_currency".into(), r#""Monero""#.into()).unwrap();
        app.display_currency = DisplayCurrency::load(&app.store);
        assert_eq!(app.display_currency.symbol(), "XMR");
        assert_eq!(app.display_price_assets().iter().map(Asset::chain).collect::<Vec<_>>(), [Chain::Monero]);
        assert!(!app.monero_enabled());
        assert!(app.portfolio_groups().is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_send_picks_other_monero_enabled_wallets() {
        let (mut app, dir) = test_app("monero_wallet_recipient");
        app.onboarding = None;
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let address = gem_derivation::derive_monero_address_from_mnemonic(phrase, "wallet-recipient-test", 0).unwrap();
        let sender = Wallet::mock();
        let enabled = Wallet {
            id: WalletId::Multicoin("enabled".into()),
            name: "Monero savings".into(),
            ..Wallet::mock()
        };
        let disabled = Wallet {
            id: WalletId::Multicoin("disabled".into()),
            ..Wallet::mock()
        };
        for (wallet, disabled) in [(&sender, false), (&enabled, false), (&disabled, true)] {
            app.store.upsert_wallet(wallet.clone(), Vec::new()).unwrap();
            app.store
                .save_monero_wallet(
                    &wallet.id,
                    crate::storage::MoneroWalletState {
                        address: address.clone(),
                        scan: gem_monero::ScanState::new(100),
                        disabled,
                    },
                )
                .unwrap();
        }
        app.portfolio.active_wallet = Some(sender.clone());
        app.portfolio.wallets = vec![sender, enabled, disabled];
        app.tab = Tab::Portfolio;
        app.portfolio_screen = PortfolioScreen::Send {
            asset_id: Chain::Monero.as_asset_id(),
            symbol: "XMR".into(),
            return_chain_index: 0,
        };

        for field in [SendField::Amount, SendField::Submit, SendField::Output, SendField::Recipient] {
            app.handle_input(Command::NextField.into());
            assert_eq!(app.send.focused, field);
            assert!(app.modal.is_none());
        }
        app.handle_input(Input::new(Command::Character('p'), Modifiers::CONTROL));
        let Some(Modal::PickRecipient { choices, .. }) = &app.modal else { panic!("expected recipient picker") };
        assert_eq!(choices.iter().map(|choice| choice.name.as_str()).collect::<Vec<_>>(), ["Monero savings"]);
        app.handle_input(Input::from(Command::Submit));
        assert_eq!(app.send.tab().recipient, address);
        assert_eq!(app.recipient_name(Chain::Monero, &address, None), Some(("Wallet", "Monero savings".into())));
        app.handle_input(Input::new(Command::Character('s'), Modifiers::CONTROL));
        assert!(matches!(&app.modal, Some(Modal::ContactEditor(editor)) if editor.recipient.chain == Chain::Monero && editor.recipient.memo.is_empty()));
        app.handle_paste("XMR contact");
        for _ in 0..4 {
            app.handle_input(Input::from(Command::Down));
        }
        app.handle_input(Input::from(Command::Submit));
        assert_eq!(app.store.contacts()[0].addresses[0].chain, Chain::Monero);
        app.handle_input(Input::new(Command::Character('p'), Modifiers::CONTROL));
        app.handle_input(Input::from(Command::Submit));
        assert_eq!(app.recipient_name(Chain::Monero, &address, None), Some(("Contact", "XMR contact".into())));
        assert!(app.send.memo.is_empty());
        app.send.tab_mut().amount = "0.000000000001".into();
        app.handle_input(Input::new(Command::Character('a'), Modifiers::CONTROL));
        app.send.tab_mut().amount = "1".into();
        app.handle_paste("invalid");
        assert_eq!(app.send_payments().unwrap_err(), "Output 2 · Enter a valid Monero mainnet address");
        app.send.tab_mut().recipient = address.clone();
        let payments = app.send_payments().unwrap();
        assert_eq!(payments.len(), 2);
        assert_eq!(payments[0].address, address);
        assert_eq!(payments[0].value, 1u64.into());
        assert_eq!(payments[1].value, 1_000_000_000_000u64.into());
        assert_eq!(filtered_chains("xmr"), [Chain::Monero]);
        assert_eq!(filtered_chains("monero"), [Chain::Monero]);
        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn recovery_matches_known_addresses() {
        let (app, dir) = test_app("recovery_vectors");
        let mut state = OnboardingState::for_wallets(&[], OnboardingMode::ImportMnemonic);
        state.paste_into_grid(primitives::testkit::ABANDON_PHRASE);
        let password = Zeroizing::new("test-only".to_string());
        let wallet = app.wallet_service.import_wallet("vector".into(), state.mnemonic_import().unwrap(), Some(password)).unwrap();
        assert_eq!(wallet.account(Chain::Ethereum).unwrap().address, "0x9858EfFD232B4033E47d90003D41EC34EcaEda94");
        assert_eq!(wallet.account(Chain::Solana).unwrap().address, "HAgk14JpMQLgt6rVgv7cBQFJWFto5Dqxi472uT3DKpqk");
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn wallet_export_and_import_bitcoin_taproot_key() {
        let (mut app, dir) = test_app("wallet_bitcoin_export");
        let password = "wallet-test-phrase";
        let wallet = app
            .wallet_service
            .create_wallet(
                "Bitcoin export test".into(),
                app.wallet_service.generate_mnemonic(12).unwrap(),
                Zeroizing::new("test-bip39-passphrase".into()),
                Some(Zeroizing::new(password.into())),
            )
            .unwrap();
        app.onboarding = None;
        app.reload_active_wallet_data();
        app.tab = Tab::Wallets;

        app.handle_input(Input::from(Command::Character('e')));
        app.handle_input(Input::from(Command::Down));
        app.handle_input(Input::from(Command::Submit));
        let address_type = gem_derivation::BitcoinAddressType::P2tr;
        let selected = exportable_accounts(&wallet)
            .position(|account| account.chain == Chain::Bitcoin && account.derivation_path == address_type.derivation_path())
            .unwrap();
        for _ in 0..selected {
            app.handle_input(Input::from(Command::Down));
        }
        app.handle_input(Input::from(Command::Submit));
        app.handle_paste(password);
        app.handle_input(Input::from(Command::Submit));
        let Some(Modal::ExportSecretReveal {
            kind: WalletSecret::PrivateKey(account),
            secret,
            ..
        }) = &app.modal
        else {
            panic!("expected the selected Bitcoin account's private key");
        };
        assert_eq!(account.chain, Chain::Bitcoin);
        assert_eq!(account.derivation_path, address_type.derivation_path());
        let payload = Zeroizing::new(gem_encoding::decode_base58_check(secret, gem_encoding::Base58Alphabet::Bitcoin).unwrap());
        assert!(payload.len() == 34 && payload[0] == 0x80 && payload[33] == 1);
        assert_eq!(gem_derivation::bitcoin_address_from_private_key_by_type(&payload[1..33], address_type).unwrap(), account.address);

        let original_address = account.address.clone();
        let secret = secret.clone();
        for code in [Command::Submit, Command::Character('a'), Command::Down, Command::Down, Command::Submit, Command::Down, Command::Character('/')] {
            app.handle_input(Input::from(code));
        }
        app.handle_paste("bitcoin");
        app.handle_input(Input::from(Command::Submit));
        app.handle_paste(&secret);
        app.handle_input(Input::from(Command::Submit));
        assert!(app.onboarding.is_none());
        let imported = app.portfolio.active_wallet.as_ref().unwrap();
        assert_eq!(imported.id.chain(), Some(Chain::Bitcoin));
        assert_eq!(imported.wallet_type, WalletType::PrivateKey);
        assert_eq!(imported.accounts.len(), gem_derivation::BitcoinAddressType::ALL.len());
        for kind in gem_derivation::BitcoinAddressType::ALL {
            let restored = imported.accounts.iter().find(|item| item.derivation_path == kind.derivation_path()).unwrap();
            assert_eq!(restored.address, gem_derivation::bitcoin_address_from_private_key_by_type(&payload[1..33], kind).unwrap());
            if kind == address_type {
                assert_eq!(restored.address, original_address);
                let exported = app.wallet_service.export_account_key(imported, restored, Zeroizing::new(password.into())).unwrap();
                assert!(exported.secret.as_str() == secret.as_str());
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_escape_retraces_single_chain_import_from_wallets() {
        let (mut app, dir) = test_app("import_back");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        app.wallet_service.create_wallet(String::new(), words.clone(), Zeroizing::default(), Some(Zeroizing::new("test-password".into()))).unwrap();
        app.onboarding = None;
        app.reload_active_wallet_data();
        app.tab = Tab::Wallets;
        app.wallet_service.lock();
        for code in [Command::Character('a'), Command::Down, Command::Submit, Command::Up, Command::Up, Command::Right, Command::Down, Command::Character('/')] {
            app.handle_input(code.into());
        }
        app.handle_paste("ethereum");
        app.handle_input(Command::Submit.into());
        app.handle_input(Command::Submit.into());
        app.handle_paste(&Zeroizing::new(words.join(" ")));
        app.handle_input(Command::Submit.into());
        app.handle_input(Command::Submit.into());
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::LockPassword(PendingOnboardingAction::ImportMnemonic));
        app.handle_paste("draft");
        app.handle_input(Command::Back.into());
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mode, OnboardingMode::ImportMnemonic);
        assert!(state.reviewing_address && state.passphrase.is_empty());
        app.handle_input(Command::Back.into());
        let state = app.onboarding.as_ref().unwrap();
        assert!(!state.reviewing_address);
        assert_eq!(state.mnemonic_field, ImportMnemonicField::PhraseGrid);
        assert_eq!(state.filled_word_count(), 12);
        app.handle_input(Command::Back.into());
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mode, OnboardingMode::Menu);
        assert_eq!(state.menu_index, 1);
        assert_eq!(state.filled_word_count(), 0);
        app.handle_input(Command::Back.into());
        assert!(app.onboarding.is_none());
        assert_eq!(app.tab, Tab::Wallets);
        assert_eq!(app.store.wallets().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn test_back_from_key_import_clears_both_fields_and_height() {
        let (mut app, dir) = test_app("key_import_back");
        for code in [Command::Up, Command::Up, Command::Submit, Command::Down, Command::Character('/')] {
            app.handle_input(code.into());
        }
        app.handle_paste("xmr");
        app.handle_input(Command::Submit.into());
        let key = Zeroizing::new(rand::random::<[u8; 32]>());
        let address = gem_monero::mainnet_address_from_bip32_key(&key).unwrap();
        let keys = gem_monero::private_keys_for_address(&key, &address).unwrap();
        app.handle_paste(&Zeroizing::new(primitives::hex::encode(keys.spend.as_slice())));
        app.handle_input(Input::from(Command::NextField));
        app.handle_paste(&Zeroizing::new(primitives::hex::encode(keys.view.as_slice())));
        assert!(!app.onboarding.as_ref().unwrap().can_import_key());
        app.handle_input(Input::from(Command::NextField));
        app.handle_paste("100");
        app.handle_input(Command::Submit.into());
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::LockPassword(PendingOnboardingAction::ImportPrivateKey));
        for field in [LockPasswordField::ConfirmPassword, LockPasswordField::Password] {
            app.handle_input(Command::NextField.into());
            assert_eq!(app.onboarding.as_ref().unwrap().lock_field, field);
        }
        app.handle_input(Command::Back.into());
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mode, OnboardingMode::ImportPrivateKey);
        assert_eq!(state.key_field, ImportKeyField::Height);
        assert!(!state.key_input.is_empty() && !state.second_key.is_empty());
        for _ in 0..3 {
            app.handle_input(Command::Up.into());
        }
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.key_field, ImportKeyField::Chain);
        assert!(state.can_import_key());
        app.handle_input(Command::Submit.into());
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::LockPassword(PendingOnboardingAction::ImportPrivateKey));
        app.handle_input(Command::Back.into());
        app.handle_input(Command::Back.into());
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mode, OnboardingMode::Menu);
        assert_eq!(state.menu_index, 2);
        assert!(state.key_input.is_empty() && state.second_key.is_empty() && state.restore_height.is_empty());
        for code in [Command::Submit, Command::Down, Command::Character('/')] {
            app.handle_input(code.into());
        }
        app.handle_paste("cardano");
        app.handle_input(Input::from(Command::Submit));
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.key_network, Chain::Cardano);
        assert_eq!(state.key_field, ImportKeyField::PrivateKey);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn wallet_message_picker_includes_xrp_stellar_and_near() {
        let (mut app, dir) = test_app("wallet_message_chain_formats");
        let wallet = app
            .wallet_service
            .create_wallet("Signers".into(), app.wallet_service.generate_mnemonic(12).unwrap(), Zeroizing::new(String::new()), Some(Zeroizing::new("test-password".into())))
            .unwrap();
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Xrp).unwrap();
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Stellar).unwrap();
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Near).unwrap();
        app.onboarding = None;
        app.reload_active_wallet_data();
        app.tab = Tab::Wallets;
        app.lock_wallet();
        app.handle_input(Input::from(Command::Back));
        app.handle_input(Input::from(Command::Character('e')));
        app.handle_input(Input::from(Command::Down));
        app.handle_input(Input::from(Command::Down));
        app.handle_input(Input::from(Command::Submit));
        let Some(Modal::PickMessageChain {
            wallet: selected_wallet,
            action: MessageAction::Sign,
            ..
        }) = &app.modal
        else {
            panic!("expected the signing chain picker");
        };
        for chain in [Chain::Xrp, Chain::Stellar, Chain::Near] {
            assert!(signing_accounts(selected_wallet).any(|account| account.chain == chain));
        }
        let index = signing_accounts(&wallet).position(|account| account.chain == Chain::Near).unwrap();
        for _ in 0..index {
            app.handle_input(Input::from(Command::Down));
        }
        app.handle_input(Input::from(Command::Submit));
        assert!(matches!(&app.modal, Some(Modal::Unlock { pending_action: Some(UnlockAction::SignMessage { account, .. }), .. }) if account.chain == Chain::Near));
        app.handle_paste("test-password");
        app.handle_input(Input::from(Command::Submit));
        assert!(matches!(&app.modal, Some(Modal::SignMessage { account, field: MessageField::Message, .. }) if account.chain == Chain::Near));
        let message = serde_json::json!({"message": "hello", "recipient": "example.com", "nonce": gem_encoding::encode_base64(&[8; 32])}).to_string();
        app.handle_paste(&message);
        app.handle_input(Input::from(Command::Down));
        app.handle_input(Input::from(Command::Submit));
        let Some(Modal::ReviewMessage { account, near_check, .. }) = &mut app.modal else {
            panic!("expected NEAR review");
        };
        assert_eq!(account.chain, Chain::Near);
        *near_check = Some(43);
        app.handle_background(BackgroundEvent::NearMessageKeyChecked { request: 42, result: Ok(()) });
        assert!(matches!(app.modal, Some(Modal::ReviewMessage { near_check: Some(43), .. })));
        app.handle_background(BackgroundEvent::NearMessageKeyChecked {
            request: 43,
            result: Err("access check failed".into()),
        });
        assert!(matches!(&app.modal, Some(Modal::ReviewMessage { error: Some(reason), .. }) if reason == "access check failed"));
        if let Some(Modal::ReviewMessage { near_check, .. }) = app.modal.as_mut() {
            *near_check = Some(44);
        }
        app.handle_background(BackgroundEvent::NearMessageKeyChecked { request: 44, result: Ok(()) });
        let Some(Modal::MessageSignature { account, signature }) = &app.modal else {
            panic!("expected a NEAR signature");
        };
        assert_eq!(MessageFormat::Near.verify(&account.address, &message, signature), Ok(true));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_adaptive_batch_size_halves_and_grows_after_eight_successes() {
        let mut batch = AdaptiveBatchSize::new();
        assert_eq!(batch.current(), 1024);

        for expected in [512, 256, 128, 64, 32, 16, 8, 4, 2, 1] {
            assert!(batch.shrink_from(batch.current()));
            assert_eq!(batch.current(), expected);
        }
        assert!(!batch.shrink_from(1));
        assert_eq!(batch.current(), 1);

        for _ in 0..8 {
            batch.record_success(0);
        }
        assert_eq!(batch.current(), 1);

        for expected in [2, 4, 8, 16, 32, 64, 128, 256, 512, 1024] {
            for _ in 0..7 {
                batch.record_success(batch.current());
                assert_eq!(batch.current(), expected / 2);
            }
            batch.record_success(batch.current());
            assert_eq!(batch.current(), expected);
        }

        assert!(batch.shrink_from(1024));
        assert_eq!(batch.current(), 512);
        for _ in 0..5 {
            batch.record_success(512);
        }
        assert!(batch.shrink_from(512));
        assert_eq!(batch.current(), 256);
        for _ in 0..7 {
            batch.record_success(256);
        }
        assert_eq!(batch.current(), 256);
        batch.record_success(256);
        assert_eq!(batch.current(), 512);

        let mut near_tip = AdaptiveBatchSize::new();
        assert!(near_tip.shrink_from(300));
        assert_eq!(near_tip.current(), 128);
    }

    #[test]
    fn test_validate_monero_node_url() {
        assert_eq!(validate_monero_node_url("").unwrap(), None);
        assert_eq!(validate_monero_node_url("   ").unwrap(), None);
        assert_eq!(validate_monero_node_url("https://xmr-node.cakewallet.com:18081/").unwrap(), Some("https://xmr-node.cakewallet.com:18081".to_string()));
        assert_eq!(validate_monero_node_url("http://127.0.0.1:18081/").unwrap(), Some("http://127.0.0.1:18081".to_string()));
        assert_eq!(validate_monero_node_url("http://localhost:18081").unwrap(), Some("http://localhost:18081".to_string()));
        assert!(validate_monero_node_url("http://remote-node.example.com:18081").is_err());
        assert!(validate_monero_node_url("ftp://127.0.0.1:18081").is_err());
    }

    #[tokio::test]
    async fn test_fresh_app_starts_in_onboarding() {
        let (mut app, dir) = test_app("fresh");
        assert!(app.onboarding.is_some());
        assert_eq!(app.tab, Tab::Portfolio);

        app.handle_input(Input::new(Command::Character('q'), Modifiers::NONE));
        assert!(app.should_quit);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_filtered_chains_matches_name_and_symbol() {
        let btc = filtered_chains("bitcoin");
        assert!(btc.contains(&Chain::Bitcoin));
        assert!(!btc.contains(&Chain::Ethereum));
    }

    #[cfg(any(target_os = "linux", windows))]
    #[tokio::test]
    #[ignore = "requires a writable Linux user keyring or Windows Credential Manager"]
    async fn test_remembered_unlock() {
        let (mut app, dir) = test_app("remember_unlock");
        let password = Zeroizing::new("wallet-test-password".to_string());
        let wallet = app
            .wallet_service
            .create_wallet("Test".into(), app.wallet_service.generate_mnemonic(12).unwrap(), Zeroizing::default(), Some(password.clone()))
            .unwrap();
        app.onboarding = None;
        app.lock_wallet();
        let enter = Input::from(Command::Submit);
        app.handle_input(Input::from(Command::NextField));
        app.handle_input(Input::from(Command::Character(' ')));
        app.handle_input(Input::from(Command::PreviousField));
        app.handle_paste("wrong");
        app.handle_input(enter);
        assert!(!app.wallet_service.is_unlocked());
        app.handle_paste(&password);
        app.handle_input(enter);
        assert!(app.wallet_service.is_unlocked());
        drop(app);
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = Arc::new(WalletService::new(store.clone()).unwrap());
        let mut app = App::new(store.clone(), service, Arc::new(WalletNetwork::new(store.clone())), mpsc::unbounded_channel().0);
        assert!(app.modal.is_none());
        assert!(app.wallet_service.is_unlocked());
        assert!(app.wallet_service.export_secret(&wallet, Zeroizing::new("wrong".into())).is_err());
        app.handle_input(Input::from(Command::Character('L')));
        assert!(!WalletService::new(store.clone()).unwrap().is_unlocked());
        app.handle_paste(&password);
        app.handle_input(Input::from(Command::Down));
        app.handle_input(Input::from(Command::Character(' ')));
        app.handle_input(enter);
        assert!(app.wallet_service.is_unlocked());
        #[cfg(target_os = "linux")]
        {
            crate::unlock_cache::UnlockKey::find(store.keystore_dir()).unwrap().expire_soon();
            let reopened = WalletService::new(store.clone()).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
            assert!(!reopened.is_unlocked());
            assert!(!WalletService::new(store).unwrap().is_unlocked());
            assert!(app.wallet_service.current_passphrase().is_none());
            app.on_tick();
            assert!(matches!(app.modal, Some(Modal::Unlock { .. })));
        }
        #[cfg(windows)]
        {
            assert!(crate::unlock_cache::UnlockKey::restore(&dir).is_none());
            app.wallet_service.change_lock_password(password, Zeroizing::new("changed-test-password".into())).unwrap();
            assert!(crate::unlock_cache::UnlockKey::restore(store.keystore_dir()).is_none());
            assert!(!WalletService::new(store).unwrap().is_unlocked());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn test_create_wallet_mode_and_size() {
        use Command::*;
        let (mut app, dir) = test_app("creation_mode");
        app.handle_input(Character('l').into());
        let state = app.onboarding.as_ref().unwrap();
        assert!(state.multicoin && state.generated_words.is_none());
        assert_eq!(state.mnemonic_field, ImportMnemonicField::Kind);
        for code in [Right, Down, Submit] {
            app.handle_input(code.into());
        }
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::CreateShowPhrase);
        app.handle_input(Back.into());
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::CreateWallet);
        assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Chain);
        app.handle_input(Character('/').into());
        app.handle_paste("algo");
        for code in [Submit, Right, Up, Up, Left, Down, Left, Submit] {
            app.handle_input(code.into());
        }
        let state = app.onboarding.as_ref().unwrap();
        assert!(state.multicoin);
        assert_eq!(state.phrase_type, PhraseType::Bip39);
        assert_eq!(state.generated_words.as_ref().unwrap().len(), 24);
        app.handle_input(Back.into());
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mnemonic_field, ImportMnemonicField::WordCount);
        assert_eq!(state.active_word_count(), 24);
        assert!(state.generated_words.is_none() && !app.store.has_wallets());
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn test_escape_retraces_creation_without_saving() {
        use OnboardingMode::*;
        for single in [false, true] {
            let (mut app, dir) = test_app("create_back");
            let enter = Input::from(Command::Submit);
            app.handle_input(enter);
            if single {
                app.handle_input(Command::Right.into());
                app.handle_input(Command::Down.into());
                app.handle_input(Command::Character('/').into());
                app.handle_paste("algo");
                app.handle_input(enter);
                app.handle_input(Command::Right.into());
            }
            app.handle_input(enter);
            app.handle_input(enter);
            verify_backup(&mut app);
            if !single {
                app.handle_paste("draft");
                app.handle_input(enter);
            }
            assert_eq!(app.onboarding.as_ref().unwrap().mode, LockPassword(PendingOnboardingAction::CreateWallet));
            let screens: &[_] = if single {
                &[CreateShowPhrase, CreateWallet, Menu]
            } else {
                &[CreateConfirmPassphrase, CreateShowPhrase, CreateWallet, Menu]
            };
            for &screen in screens {
                app.handle_input(Command::Back.into());
                let state = app.onboarding.as_ref().unwrap();
                assert_eq!(state.mode, screen);
                assert_eq!(state.generated_words.is_some(), matches!(screen, CreateShowPhrase | CreateConfirmPassphrase));
                if screen == CreateWallet && single {
                    assert_eq!(state.phrase_type, PhraseType::AlgorandNative);
                }
            }
            assert!(!app.store.has_wallets());
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[tokio::test]
    async fn test_onboarding_create_lock_unlock_and_paste() {
        let (mut app, dir) = test_app("flow");
        #[cfg(windows)]
        {
            Arc::get_mut(&mut app.wallet_service).unwrap().test_revocation = Some(true);
        }
        assert!(app.onboarding.is_some());

        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::CreateWallet);
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::CreateShowPhrase);

        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        verify_backup(&mut app);
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::CreateConfirmPassphrase);
        app.handle_paste("my-25th-word");
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::LockPassword(PendingOnboardingAction::CreateWallet));

        // Short lock password is rejected on the dedicated LockPassword screen
        app.handle_paste("abc");
        app.handle_input(Input::new(Command::Down, Modifiers::NONE));
        app.handle_paste("abc");
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert!(app.onboarding.as_ref().unwrap().error.is_some());

        // Clear and set valid matching lock password
        for _ in 0..3 {
            app.handle_input(Input::new(Command::Erase, Modifiers::NONE));
        }
        app.handle_input(Input::new(Command::Up, Modifiers::NONE));
        for _ in 0..3 {
            app.handle_input(Input::new(Command::Erase, Modifiers::NONE));
        }
        app.handle_paste("secret123");
        app.handle_input(Input::new(Command::Down, Modifiers::NONE));
        app.handle_paste("secret123");
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));

        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::ScanningChains);
        app.handle_input(Input::from(Command::Submit));
        assert!(app.onboarding.is_none());
        assert!(app.wallet_service.is_unlocked());
        assert_eq!(app.portfolio.wallets.len(), 1);

        for key in [
            Input::from(Command::Function(8)),
            Input::new(Command::Character('l'), Modifiers::CONTROL),
            Input::from(Command::Character('!')),
            Input::new(Command::Character('!'), Modifiers::CONTROL),
            Input::from(Command::Character('l')),
        ] {
            assert!(!is_lock_shortcut(key));
        }
        app.handle_input(Input::new(Command::Character('L'), Modifiers::SHIFT));
        assert!(!app.wallet_service.is_unlocked());
        assert!(matches!(app.modal, Some(Modal::Unlock { .. })));

        app.handle_input(Input::from(Command::Character('L')));
        assert!(matches!(&app.modal, Some(Modal::Unlock { passphrase, .. }) if passphrase.as_str() == "L"));
        app.handle_paste("wrongpass");
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert!(!app.wallet_service.is_unlocked());

        app.handle_paste("secret123");
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert!(app.wallet_service.is_unlocked());
        assert!(app.modal.is_none());

        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert!(matches!(app.portfolio_screen, PortfolioScreen::AssetReceive { .. }));
        app.handle_input(Input::from(Command::Submit));
        assert!(matches!(app.portfolio_screen, PortfolioScreen::AssetReceive { .. }));
        app.handle_input(Input::new(Command::Character('s'), Modifiers::NONE));
        assert!(app.is_in_send_view());
        assert_eq!(app.send.focused, SendField::Recipient);
        app.handle_paste("0x5615e8ab93b9d695b6d4d6545f7792aa59e1069a");
        assert_eq!(app.send.tab().recipient, "0x5615e8ab93b9d695b6d4d6545f7792aa59e1069a");
        app.handle_input(Input::new(Command::Down, Modifiers::NONE));
        app.handle_paste("1.25abc");
        assert_eq!(app.send.tab().amount, "1.25");

        for _ in 0..3 {
            app.handle_input(Input::from(Command::Back));
        }
        assert_eq!(app.tab, Tab::Wallets);
        app.handle_input(Input::new(Command::Character('a'), Modifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().name, "#2");
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        verify_backup(&mut app);
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::ScanningChains);
        app.handle_input(Input::from(Command::Submit));
        assert!(app.onboarding.is_none());
        assert_eq!(app.portfolio.wallets.len(), 2);
        assert!(app.wallet_service.is_unlocked());
        assert_eq!(app.tab, Tab::Portfolio);
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);

        // Switching to Wallets tab and importing a third wallet enters ScanningChains, then returns to Portfolio
        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        assert_eq!(app.tab, Tab::Wallets);
        app.handle_input(Input::new(Command::Character('a'), Modifiers::NONE));
        app.handle_input(Input::new(Command::Down, Modifiers::NONE));
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::ImportMnemonic);
        assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::PhraseGrid);
        let imported_words = app.wallet_service.generate_mnemonic(12).unwrap().join(" ");
        app.handle_paste(&imported_words);
        app.handle_input(Input::from(Command::Submit));
        assert!(app.onboarding.as_ref().unwrap().reviewing_address);
        assert_eq!(app.store.wallets().len(), 2);
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::ScanningChains);
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert!(app.onboarding.is_none());
        assert_eq!(app.portfolio.wallets.len(), 3);
        assert_eq!(app.tab, Tab::Portfolio);
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);

        // Switching wallets while unlocked keeps session unlocked and returns to Portfolio
        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        assert_eq!(app.tab, Tab::Wallets);
        app.handle_input(Input::new(Command::Up, Modifiers::NONE));
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.tab, Tab::Portfolio);
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);
        assert!(app.wallet_service.is_unlocked());
        assert!(app.modal.is_none());

        // Lock -> Forgot password Ctrl+R -> typing RESET clears all local wallets
        app.handle_input(Input::from(Command::Character('L')));
        app.handle_input(Input::new(Command::Character('r'), Modifiers::CONTROL));
        assert!(matches!(app.modal, Some(Modal::ConfirmResetApp { .. })));
        app.handle_paste("RESET");
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert!(app.modal.is_none());
        assert!(app.onboarding.is_some());
        assert!(app.portfolio.wallets.is_empty());

        let _ = fs::remove_dir_all(dir);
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
                active_explorer: String::new(),
                available_explorers: Vec::new(),
            },
            NodeOverview {
                chain: Chain::Ethereum,
                active_url: "https://eth".to_string(),
                available_nodes: Vec::new(),
                active_explorer: String::new(),
                available_explorers: Vec::new(),
            },
            NodeOverview {
                chain: Chain::Solana,
                active_url: "https://sol".to_string(),
                available_nodes: Vec::new(),
                active_explorer: String::new(),
                available_explorers: Vec::new(),
            },
        ]));

        let asset_chains: Vec<Chain> = app.portfolio.assets.iter().take(3).map(Asset::chain).collect();
        assert_eq!(asset_chains, vec![Chain::Solana, Chain::Ethereum, Chain::Bitcoin]);

        let group_symbols: Vec<String> = app.filtered_portfolio_groups().into_iter().take(3).map(|g| g.symbol).collect();
        assert_eq!(group_symbols, vec!["SOL", "ETH", "BTC"]);

        assert_eq!(&app.ordered_wallet_chains()[..3], &[Chain::Solana, Chain::Ethereum, Chain::Bitcoin]);
        assert_eq!(&app.manage_chains_list("")[..3], &[Chain::Solana, Chain::Ethereum, Chain::Bitcoin]);
        assert_eq!(app.nodes.iter().map(|n| n.chain).collect::<Vec<_>>(), vec![Chain::Solana, Chain::Ethereum, Chain::Bitcoin, Chain::Monero]);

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

        // Filter to USDC and remove it by pressing 'd': only the token is removed, Ethereum native coin remains
        app.portfolio_filter = "nonexistent".to_string();
        assert!(app.filtered_portfolio_groups().is_empty());
        app.portfolio_filter = "USDC".to_string();
        assert_eq!(app.filtered_portfolio_groups().len(), 1);
        app.handle_input(Input::new(Command::Character('d'), Modifiers::NONE));
        assert!(app.filtered_portfolio_groups().is_empty());

        app.portfolio_filter.clear();
        assert!(app.portfolio.assets.iter().any(|asset| asset.id == Chain::Ethereum.as_asset_id()));

        // Pressing 'd' on SOL disables Solana chain on the wallet
        let sol_idx = app.filtered_portfolio_groups().iter().position(|group| group.symbol == "SOL").unwrap();
        app.portfolio_selected = sol_idx;
        app.handle_input(Input::new(Command::Character('d'), Modifiers::NONE));
        assert!(!app.portfolio.assets.iter().any(|asset| asset.chain() == Chain::Solana));
        assert!(app.portfolio.active_wallet.as_ref().unwrap().account(Chain::Solana).is_none());

        // Single remaining chain cannot be removed
        let first_wallet = app.portfolio.active_wallet.clone().unwrap();
        for account in first_wallet.accounts.iter().skip(1) {
            let current = app.portfolio.active_wallet.clone().unwrap();
            let _ = app.wallet_service.disable_chain(&current, account.chain);
            app.reload_active_wallet_data();
        }
        assert_eq!(app.portfolio.assets.len(), 1);
        app.portfolio_selected = 0;
        app.handle_input(Input::new(Command::Character('d'), Modifiers::NONE));
        assert_eq!(app.portfolio.assets.len(), 1);
        assert!(app.status_message.as_ref().unwrap().1);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_combined_eth_receive_and_send_flow() {
        let (mut app, dir) = test_app("eth_flow");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Arbitrum).unwrap();
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Optimism).unwrap();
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
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 0 });
        assert_eq!(app.receive_selected_holding().unwrap().asset.chain(), Chain::Base);

        // Move cursor down to Ethereum -> changes active chain & address
        app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
        assert_eq!(app.receive_selected_holding().unwrap().asset.chain(), Chain::Ethereum);

        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);
        app.handle_input(Input::new(Command::Character('l'), Modifiers::NONE));
        app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
        app.handle_input(Input::new(Command::Character('H'), Modifiers::SHIFT));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 1 });

        app.handle_input(Input::new(Command::Character('s'), Modifiers::NONE));
        assert!(app.is_in_send_view());
        assert_eq!(app.selected_send_asset().unwrap().id, Chain::Ethereum.as_asset_id());
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 1 });

        // Esc from Receive -> back to Portfolio overview
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_fiat_amount_rounds_down_and_requires_current_prices() {
        let (mut app, dir) = test_app("fiat_entry");
        let asset = Asset::from_chain(Chain::Ethereum);
        let price = |usd, time| Price::new(usd, 0.0, time, primitives::PriceProvider::Coingecko);
        let now = primitives::DateTime::now();
        app.display_currency = DisplayCurrency::Eur;
        let fiat = FiatInput::new(&app, asset.id.clone());
        app.portfolio.prices.insert(asset.id.to_string(), price(3.0, now));
        assert!(fiat.value(&app, "10", &asset.id, 6).is_err());
        app.fiat_rates.push(FiatQuote {
            symbol: primitives::Currency::EUR,
            rate: 0.8,
            date: "2025-12-08".into(),
            previous: None,
        });
        assert_eq!(fiat.crypto_text(&app, "10", &asset.id, 6).unwrap(), "4.166666");
        assert_eq!(fiat.crypto_text(&app, "2.40", &asset.id, 18).unwrap(), "1");
        assert!(fiat.value(&app, "1", &Chain::Base.as_asset_id(), 6).is_err());
        for invalid in ["", "0", "-1", "1,20", "1e5", "1.2.3", "0.0000001", "NaN", "1\n2"] {
            assert!(fiat.value(&app, invalid, &asset.id, 6).is_err(), "{invalid}");
        }
        app.handle_background(BackgroundEvent::FiatRates(Err("unavailable".into())));
        assert!(fiat.value(&app, "10", &asset.id, 6).is_err());
        app.display_currency = DisplayCurrency::Sat;
        let usd = FiatInput::new(&app, asset.id.clone());
        assert_eq!(usd.currency, DisplayCurrency::Usd);
        assert_eq!(usd.crypto_text(&app, "5", &asset.id, 0).unwrap(), "1");
        for invalid in [price(0.0, now), price(f64::NAN, now), price(2.0, primitives::DateTime::from_timestamp(now.timestamp() - 301))] {
            app.portfolio.prices.insert(asset.id.to_string(), invalid);
            assert!(usd.value(&app, "10", &asset.id, 6).is_err());
        }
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

        app.portfolio_selected = 0;
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        app.handle_input(Input::new(Command::Character('s'), Modifiers::NONE));
        assert!(app.is_in_send_view());
        assert_eq!(app.send.focused, SendField::Recipient);

        let initial_asset = app.selected_send_asset().unwrap().id.clone();
        assert_eq!(initial_asset, Chain::Ethereum.as_asset_id());

        // Typing uppercase letters with Shift works in Recipient
        app.handle_input(Input::new(Command::Character('0'), Modifiers::NONE));
        app.handle_input(Input::new(Command::Character('x'), Modifiers::NONE));
        app.handle_input(Input::new(Command::Character('A'), Modifiers::SHIFT));
        app.handle_input(Input::new(Command::Character('B'), Modifiers::SHIFT));
        for ch in ['N', 'S', 'P'] {
            app.handle_input(Input::new(Command::Character(ch), Modifiers::SHIFT));
        }
        assert_eq!(app.send.tab().recipient, "0xABNSP");

        // Moving between fields keeps the selected asset
        app.handle_input(Input::new(Command::Up, Modifiers::NONE));
        assert_eq!(app.send.focused, SendField::Submit);
        app.handle_input(Input::new(Command::Down, Modifiers::NONE));
        assert_eq!(app.send.focused, SendField::Recipient);
        assert_eq!(app.selected_send_asset().unwrap().id, initial_asset);

        // Move to Amount and press 'm' to fill Max without moving cursor
        app.handle_input(Input::new(Command::Down, Modifiers::NONE));
        assert_eq!(app.send.focused, SendField::Amount);
        app.handle_input(Input::new(Command::Character('m'), Modifiers::NONE));
        assert_eq!(app.send.focused, SendField::Amount);
        assert_eq!(app.send.tab().amount, "2.5");
        assert!(app.send.tab().is_max);
        app.handle_input(Command::Character('f').into());
        assert!(app.send.tab().amount.is_empty() && !app.send.tab().is_max);
        app.handle_paste("5,00");
        assert!(app.send.tab().amount.is_empty() && app.send_value(app.send.tab(), &initial_asset, 18).is_err());
        app.handle_paste("50");
        assert_eq!(app.send_value(app.send.tab(), &initial_asset, 18).unwrap(), num_bigint::BigUint::from(25_000_000_000_000_000u64));
        app.handle_input(Command::Character('m').into());
        assert!(app.send.tab().fiat.is_none() && app.send.tab().is_max);

        app.handle_input(Input::new(Command::Erase, Modifiers::NONE));
        assert!(!app.send.tab().is_max);
        assert_eq!(app.send.tab().amount, "2.");
        app.handle_input(Input::new(Command::Character('m'), Modifiers::ALT));
        app.handle_input(Input::new(Command::Character('m'), Modifiers::CONTROL));
        assert_eq!(app.send.tab().amount, "2.");
        assert!(!app.send.tab().is_max);
        app.handle_input(Input::new(Command::Down, Modifiers::NONE));
        assert_eq!(app.send.focused, SendField::Memo);
        app.handle_input(Input::new(Command::Character('H'), Modifiers::SHIFT));
        app.handle_input(Input::new(Command::Character('i'), Modifiers::NONE));
        assert_eq!(app.send.memo, "Hi");
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        assert!(app.send.memo.is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_near_multi_address_combines_balances_and_routes_send() {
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
            refresh_id: 0,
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
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        let top_holding = app.receive_selected_holding().unwrap();
        assert_eq!(top_holding.address, "aldinh777.near");

        app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
        assert_eq!(app.receive_selected_holding().unwrap().address, hex_addr);
        app.handle_input(Input::new(Command::Character('s'), Modifiers::NONE));
        assert_eq!(app.send.from_address, hex_addr);
        assert_eq!(app.format_send_balance(&Asset::from_chain(Chain::Near)), "1");

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_imported_wallet_uses_scanned_nonzero_chains_while_create_uses_default() {
        let (mut app, dir) = test_app("import_scan_chains");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();

        // Create wallet via onboarding flow -> keeps default chains while checking TON
        app.onboarding.as_mut().unwrap().generated_words = Some(words.clone());
        let mut create_state = app.onboarding.take().unwrap();
        let created = app
            .wallet_service
            .create_wallet("Created".to_string(), words.clone(), Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.finish_onboarding_success(&mut create_state, format!("Created wallet '{}'", created.name));
        let defaults = [Chain::Bitcoin, Chain::Ethereum, Chain::Solana, Chain::SmartChain, Chain::Tron];
        assert_eq!(app.ordered_wallet_chains(), defaults);
        assert_eq!(app.busy_label.as_deref(), Some("Checking TON wallet addresses..."));
        assert!(created.account(Chain::Ton).is_none());

        // Import Multichain wallet -> triggers full-chain scan, then keeps only non-zero balance chains
        let imported = app
            .wallet_service
            .import_wallet(
                "Imported".to_string(),
                WalletImportKind::MulticoinPhrase {
                    words,
                    bip39_passphrase: Zeroizing::new(String::new()),
                },
                None,
            )
            .unwrap();
        let mut import_state = OnboardingState::for_wallets(&[], OnboardingMode::ImportMnemonic);
        app.finish_onboarding_success(&mut import_state, format!("Imported wallet '{}'", imported.name));
        assert_eq!(app.busy_label.as_deref(), Some("Scanning all chains for balances..."));

        let all_accounts = app.wallet_service.derive_all_chain_accounts(&imported).unwrap();
        assert!(all_accounts.iter().any(|account| account.chain == Chain::Polygon));
        let monad = all_accounts.iter().find(|acc| acc.chain == Chain::Monad).unwrap().clone();
        let solana = all_accounts.iter().find(|acc| acc.chain == Chain::Solana).unwrap().clone();
        let eth = all_accounts.iter().find(|acc| acc.chain == Chain::Ethereum).unwrap().clone();

        let monad_bal = AssetBalance::new(Chain::Monad.as_asset_id(), 1_000_000_000_000_000_000u128.into());
        let solana_bal = AssetBalance::new(Chain::Solana.as_asset_id(), 500_000_000u128.into());
        let zero_eth_bal = AssetBalance::new(Chain::Ethereum.as_asset_id(), 0u32.into());

        app.handle_background(BackgroundEvent::WalletChainsScanned {
            wallet_id: imported.id.clone(),
            scope: WalletChainScan::AllChains,
            accounts: vec![solana.clone(), monad.clone()],
            balances: vec![(solana.address.clone(), solana_bal), (monad.address.clone(), monad_bal), (eth.address.clone(), zero_eth_bal)],
            prices: HashMap::new(),
            price_errors: HashMap::new(),
            errors: Vec::new(),
        });

        let active = app.portfolio.active_wallet.as_ref().unwrap();
        let active_chains: Vec<Chain> = active.accounts.iter().map(|acc| acc.chain).collect();
        assert_eq!(active_chains, vec![Chain::Solana, Chain::Monad]);
        let active_assets: Vec<Chain> = app.portfolio.assets.iter().map(|asset| asset.chain()).collect();
        assert_eq!(active_assets, vec![Chain::Solana, Chain::Monad]);
        assert!(app.portfolio.balances.contains_key(&Chain::Monad.as_asset_id().to_string()));
        assert!(!app.portfolio.balances.contains_key(&Chain::Ethereum.as_asset_id().to_string()));

        // Empty scan result keeps default chains
        let empty_import = app
            .wallet_service
            .import_wallet(
                "EmptyImport".to_string(),
                WalletImportKind::MulticoinPhrase {
                    words: app.wallet_service.generate_mnemonic(12).unwrap(),
                    bip39_passphrase: Zeroizing::new(String::new()),
                },
                None,
            )
            .unwrap();
        app.reload_active_wallet_data();
        app.handle_background(BackgroundEvent::WalletChainsScanned {
            wallet_id: empty_import.id,
            scope: WalletChainScan::AllChains,
            accounts: Vec::new(),
            balances: Vec::new(),
            prices: HashMap::new(),
            price_errors: HashMap::new(),
            errors: Vec::new(),
        });
        assert_eq!(app.ordered_wallet_chains(), defaults);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_rename_wallet_from_wallets_tab() {
        let (mut app, dir) = test_app("rename_wallet");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Original".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;
        app.reload_active_wallet_data();
        app.tab = Tab::Wallets;

        app.handle_input(Input::new(Command::Character('r'), Modifiers::NONE));
        assert!(matches!(&app.modal, Some(Modal::RenameWallet { name, .. }) if name == "Original"));

        // Clearing name and submitting shows validation error
        for _ in 0.."Original".len() {
            app.handle_input(Input::new(Command::Erase, Modifiers::NONE));
        }
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert!(matches!(&app.modal, Some(Modal::RenameWallet { error: Some(_), .. })));

        // Typing/pasting a valid name saves and reloads active wallet
        app.handle_paste("Main Vault");
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert!(app.modal.is_none());
        assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().name, "Main Vault");
        assert_eq!(app.store.wallets().into_iter().find(|w| w.id == wallet.id).unwrap().name, "Main Vault");

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_single_chain_sibling_scans_its_network() {
        let (mut app, dir) = test_app("derive_single_chain_wallet");
        let original = app
            .wallet_service
            .import_wallet(
                "Solana".to_string(),
                WalletImportKind::SinglePhrase {
                    contract: None,
                    path: String::new(),
                    words: app.wallet_service.generate_mnemonic(12).unwrap(),
                    chain: Chain::Solana,
                    bip39_passphrase: Zeroizing::new(String::new()),
                },
                Some(Zeroizing::new("secret123".to_string())),
            )
            .unwrap();
        app.onboarding = None;
        app.reload_active_wallet_data();
        for key in [Command::Character('h'), Command::Character('a'), Command::Up, Command::Submit] {
            app.handle_input(Input::from(key));
        }

        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        app.handle_input(Command::Submit.into());
        assert!(app.onboarding.as_ref().unwrap().error.is_some());
        assert_eq!(app.store.wallets().len(), 1);
        app.handle_paste("  Savings  ");
        app.handle_input(Command::Submit.into());
        assert_eq!(app.store.current_wallet().unwrap().name, "Savings");
        assert_eq!(app.wallet_service.next_sibling_name(&original), "Solana-2");
        let scan = app.onboarding.as_ref().unwrap().scan.as_ref().unwrap();
        let sibling = app.portfolio.active_wallet.as_ref().unwrap();
        assert_eq!(scan.wallet_id, sibling.id);
        assert!(matches!(scan.statuses.as_slice(), [(Chain::Solana, ChainScanStatus::Scanning)]));
        assert_ne!(sibling.account(Chain::Solana).unwrap().address, original.account(Chain::Solana).unwrap().address);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_wallet_list_reordering_persists_and_keeps_selection() {
        let (mut app, dir) = test_app("reorder_wallets");
        let first = app
            .wallet_service
            .create_wallet(
                "First".to_string(),
                app.wallet_service.generate_mnemonic(12).unwrap(),
                Zeroizing::new(String::new()),
                Some(Zeroizing::new("secret123".to_string())),
            )
            .unwrap();
        let second = app
            .wallet_service
            .create_wallet("Second".to_string(), app.wallet_service.generate_mnemonic(12).unwrap(), Zeroizing::new(String::new()), None)
            .unwrap();
        app.onboarding = None;
        app.reload_active_wallet_data();
        app.handle_input(Input::from(Command::Character('h')));
        assert_eq!(app.tab, Tab::Wallets);
        assert_eq!(app.wallets_selected, 1);

        app.handle_input(Input::from(Command::Up));
        assert_eq!(app.wallets_selected, 0);
        app.handle_input(Input::from(Command::Down));
        app.handle_input(Input::from(Command::Submit));
        app.handle_input(Input::from(Command::Character('h')));
        assert_eq!(app.tab, Tab::Wallets);
        assert_eq!(app.wallets_selected, 1);

        app.handle_input(Input::new(Command::Character('K'), Modifiers::SHIFT));
        assert_eq!(app.portfolio.wallets.iter().map(|wallet| wallet.id.clone()).collect::<Vec<_>>(), vec![second.id.clone(), first.id.clone()]);
        assert_eq!(app.wallets_selected, 0);
        assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, second.id);

        app.handle_input(Input::new(Command::Character('K'), Modifiers::SHIFT));
        assert_eq!(app.wallets_selected, 0);
        assert!(app.status_message.as_ref().unwrap().0.contains("already first"));

        app.handle_input(Input::new(Command::Character('J'), Modifiers::SHIFT));
        assert_eq!(app.portfolio.wallets.iter().map(|wallet| wallet.id.clone()).collect::<Vec<_>>(), vec![first.id, second.id]);
        assert_eq!(app.wallets_selected, 1);
        let reopened = LocalStore::open(Some(dir.clone())).unwrap();
        assert_eq!(reopened.wallets().iter().map(|wallet| wallet.index).collect::<Vec<_>>(), vec![0, 1]);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_asset_fetch_statuses_for_balance_and_price_pending_success_failed() {
        assert_eq!(combine_fetch_statuses([&FetchStatus::Success, &FetchStatus::Pending, &FetchStatus::Failed("err".to_string())]), FetchStatus::Pending);
        assert_eq!(
            combine_fetch_statuses([&FetchStatus::Success, &FetchStatus::Failed("rpc".to_string()), &FetchStatus::Idle]),
            FetchStatus::Failed("rpc".to_string())
        );
        assert_eq!(combine_fetch_statuses([&FetchStatus::Idle, &FetchStatus::Success]), FetchStatus::Success);
        assert_eq!(combine_fetch_statuses([&FetchStatus::Idle, &FetchStatus::Idle]), FetchStatus::Idle);

        let (mut app, dir) = test_app("fetch_statuses");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;
        let eth_id = Chain::Ethereum.as_asset_id();
        let eth_addr = wallet.account(Chain::Ethereum).unwrap().address.clone();
        let mut cached = AssetBalance::new(eth_id.clone(), 7u32.into());
        cached.balance.staked = 3u32.into();
        cached.balance.frozen = 4u32.into();
        cached.balance.locked = 5u32.into();
        app.store.save_account_balances(&wallet.id, vec![(eth_addr.clone(), cached)]).unwrap();
        app.reload_active_wallet_data();

        // 1. Price-only refresh marks prices Pending while balances stay Idle
        app.spawn_refresh_prices();
        let eth_asset = Asset::from_chain(Chain::Ethereum);
        let btc_asset = Asset::from_chain(Chain::Bitcoin);
        let sol_asset = Asset::from_chain(Chain::Solana);
        let btc_addr = wallet.account(Chain::Bitcoin).unwrap().address.clone();
        let sol_addr = wallet.account(Chain::Solana).unwrap().address.clone();

        assert_eq!(app.portfolio.asset_price_status(&eth_asset.id), FetchStatus::Pending);
        assert_eq!(app.portfolio.holding_balance_status(&eth_asset, &eth_addr), FetchStatus::Idle);

        let mut price_outcome = PriceFetchOutcome::default();
        price_outcome
            .prices
            .insert(eth_asset.id.to_string(), Price::new(2000.0, 2.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        price_outcome
            .prices
            .insert(sol_asset.id.to_string(), Price::new(100.0, -1.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        price_outcome.errors.insert(btc_asset.id.to_string(), "HTTP 503".to_string());

        app.handle_background(BackgroundEvent::PricesLoaded {
            wallet_id: Some(wallet.id.clone()),
            refresh_id: app.portfolio.price_refresh_id,
            outcome: price_outcome,
        });
        assert_eq!(app.portfolio.asset_price_status(&eth_asset.id), FetchStatus::Success);
        assert_eq!(app.portfolio.asset_price_status(&btc_asset.id), FetchStatus::Failed("HTTP 503".to_string()));

        // 2. Full refresh marks both balances and prices Pending, then streams per-asset balance results
        app.spawn_refresh_balances();
        let groups = app.portfolio_groups();
        let eth_group = groups.iter().find(|g| g.symbol == "ETH").unwrap();
        assert_eq!(app.group_balance_status(eth_group), FetchStatus::Pending);
        assert_eq!(app.group_price_status(eth_group), FetchStatus::Pending);
        assert_eq!(app.group_fetch_status(eth_group), FetchStatus::Pending);

        let sol_bal = AssetBalance::new(sol_asset.id.clone(), 2_000_000_000u64.into());
        app.handle_background(BackgroundEvent::BalanceFetchProgress {
            wallet_id: wallet.id.clone(),
            refresh_id: app.portfolio.balance_refresh_id,
            updates: vec![BalanceFetchUpdate {
                address: sol_addr.clone(),
                asset_id: sol_asset.id.clone(),
                result: Ok(Some(sol_bal)),
            }],
        });
        assert_eq!(app.portfolio.holding_balance_status(&sol_asset, &sol_addr), FetchStatus::Pending);
        assert_eq!(app.portfolio.holding_balance_status(&btc_asset, &btc_addr), FetchStatus::Pending);

        // Prices arrive before remaining RPCs; both stake-enabled coins stay Pending until staking completes
        let mut second_prices = PriceFetchOutcome::default();
        second_prices
            .prices
            .insert(eth_asset.id.to_string(), Price::new(2000.0, 2.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        second_prices
            .prices
            .insert(sol_asset.id.to_string(), Price::new(100.0, -1.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        second_prices
            .prices
            .insert(btc_asset.id.to_string(), Price::new(90000.0, 1.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        app.handle_background(BackgroundEvent::PricesLoaded {
            wallet_id: Some(wallet.id.clone()),
            refresh_id: app.portfolio.price_refresh_id,
            outcome: second_prices,
        });
        let groups = app.portfolio_groups();
        assert_eq!(app.group_fetch_status(groups.iter().find(|g| g.symbol == "SOL").unwrap()), FetchStatus::Pending);
        assert_eq!(app.group_fetch_status(groups.iter().find(|g| g.symbol == "ETH").unwrap()), FetchStatus::Pending);

        let before = app.store.wallet_account_balances(&wallet.id);
        app.handle_background(BackgroundEvent::BalanceFetchProgress {
            wallet_id: wallet.id.clone(),
            refresh_id: app.portfolio.balance_refresh_id + 99,
            updates: vec![BalanceFetchUpdate {
                address: btc_addr.clone(),
                asset_id: btc_asset.id.clone(),
                result: Ok(Some(AssetBalance::new(btc_asset.id.clone(), 123u32.into()))),
            }],
        });
        assert!(app.store.wallet_account_balances(&wallet.id) == before);
        // Stale refresh_id must be ignored
        app.handle_background(BackgroundEvent::BalanceFetchProgress {
            wallet_id: wallet.id.clone(),
            refresh_id: app.portfolio.balance_refresh_id + 99,
            updates: vec![BalanceFetchUpdate {
                address: btc_addr.clone(),
                asset_id: btc_asset.id.clone(),
                result: Err("stale".to_string()),
            }],
        });
        assert_eq!(app.portfolio.holding_balance_status(&btc_asset, &btc_addr), FetchStatus::Pending);

        // Bitcoin balances fail on one address and succeed on the others, while Ethereum succeeds
        let mut updates: Vec<BalanceFetchUpdate> = wallet
            .accounts
            .iter()
            .filter(|acc| acc.chain == Chain::Bitcoin)
            .map(|acc| BalanceFetchUpdate {
                address: acc.address.clone(),
                asset_id: btc_asset.id.clone(),
                result: if acc.address == btc_addr {
                    Err("bitcoin rpc timeout".to_string())
                } else {
                    Ok(Some(AssetBalance::new(btc_asset.id.clone(), 0u32.into())))
                },
            })
            .collect();
        updates.push(BalanceFetchUpdate {
            address: eth_addr.clone(),
            asset_id: eth_asset.id.clone(),
            result: Ok(Some(AssetBalance::new(eth_asset.id.clone(), 1_000_000_000_000_000_000u128.into()))),
        });
        app.handle_background(BackgroundEvent::BalanceFetchProgress {
            wallet_id: wallet.id.clone(),
            refresh_id: app.portfolio.balance_refresh_id,
            updates,
        });
        assert_eq!(app.portfolio.holding_balance_status(&eth_asset, &eth_addr), FetchStatus::Pending);
        let assert_cached_components = |app: &App, available: u128| {
            let balance = &app.portfolio.holding_balance(&eth_asset, &eth_addr).unwrap().balance;
            assert_eq!(balance.available, available.into());
            assert_eq!(balance.staked, 3u32.into());
            assert_eq!(balance.frozen, 4u32.into());
            assert_eq!(balance.locked, 5u32.into());
        };
        assert_cached_components(&app, 1_000_000_000_000_000_000);

        app.handle_background(BackgroundEvent::BalancesLoaded {
            wallet_id: wallet.id.clone(),
            refresh_id: app.portfolio.balance_refresh_id,
            balances: vec![(eth_addr.clone(), AssetBalance::new(eth_id.clone(), 2_000_000_000_000_000_000u128.into()))],
            discovered_accounts: Vec::new(),
            prices: HashMap::new(),
            errors: Vec::new(),
        });
        assert_cached_components(&app, 2_000_000_000_000_000_000);

        app.handle_background(BackgroundEvent::StakingBalancesLoaded {
            wallet_id: wallet.id.clone(),
            refresh_id: app.portfolio.balance_refresh_id + 99,
            balances: vec![(eth_addr.clone(), AssetBalance::new_zero_balance(eth_id.clone()))],
            errors: Vec::new(),
        });
        assert_cached_components(&app, 2_000_000_000_000_000_000);

        let mut staking = AssetBalance::new_zero_balance(eth_id);
        staking.balance.staked = 6u32.into();
        app.handle_background(BackgroundEvent::StakingBalancesLoaded {
            wallet_id: wallet.id.clone(),
            refresh_id: app.portfolio.balance_refresh_id,
            balances: vec![(eth_addr.clone(), staking)],
            errors: Vec::new(),
        });
        let balance = &app.portfolio.holding_balance(&eth_asset, &eth_addr).unwrap().balance;
        assert_eq!(balance.available, 2_000_000_000_000_000_000u128.into());
        assert_eq!(balance.staked, 6u32.into());
        assert_eq!(balance.frozen, 0u32.into());
        assert_eq!(balance.locked, 0u32.into());
        assert_eq!(app.portfolio.holding_balance_status(&eth_asset, &eth_addr), FetchStatus::Success);
        assert_eq!(app.portfolio.holding_balance_status(&sol_asset, &sol_addr), FetchStatus::Success);
        let groups = app.portfolio_groups();
        assert_eq!(app.group_fetch_status(groups.iter().find(|g| g.symbol == "BTC").unwrap()), FetchStatus::Failed("bitcoin rpc timeout".to_string()));

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_nodes_show_all_chains_with_active_first_and_global_selection() {
        let (mut app, dir) = test_app("nodes_global");
        let words1 = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet1 = app
            .wallet_service
            .create_wallet("W1".to_string(), words1, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        let words2 = app.wallet_service.generate_mnemonic(12).unwrap();
        let _wallet2 = app.wallet_service.create_wallet("W2".to_string(), words2, Zeroizing::new(String::new()), None).unwrap();
        app.onboarding = None;

        // Global RPC selection on Robinhood applies regardless of active wallet
        app.network.select_node(Chain::Robinhood, "https://robinhood.drpc.org".to_string()).await.unwrap();
        let list_w2 = app.network.list_nodes(&[Chain::Robinhood]).await;
        assert_eq!(list_w2[0].active_url, "https://robinhood.drpc.org");

        app.store.set_current_wallet_id(wallet1.id.clone()).unwrap();
        app.reload_active_wallet_data();
        let list_w1 = app.network.list_nodes(&[Chain::Robinhood]).await;
        assert_eq!(list_w1[0].active_url, "https://robinhood.drpc.org");

        // ordered_node_chains includes every chain with active wallet chains at the top
        let ordered = app.ordered_node_chains();
        assert_eq!(ordered.len(), Chain::address_based().len());
        assert!(ordered.iter().all(|chain| chain.as_ref() != "world"));
        assert!(app.manage_chains_list("world").is_empty());
        assert!(MessageFormat::verification_chains().all(|(chain, _)| chain.as_ref() != "world"));
        let active_count = app.active_wallet_chains().len();
        assert!(ordered[..active_count].iter().all(|c| app.active_wallet_chains().contains(c)));
        assert!(ordered[active_count..].iter().all(|c| !app.active_wallet_chains().contains(c)));

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_receive_fetch_addresses_shortcut_restores_substrate_and_near_addresses() {
        let (mut app, dir) = test_app("receive_f_dot_near");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;

        for (chain, removed_path) in [(Chain::Polkadot, "substrate"), (Chain::Kusama, "m/44'/434'/0'/0'/0'")] {
            let wallet = app.wallet_service.enable_chain(app.portfolio.active_wallet.as_ref().unwrap_or(&wallet), chain).unwrap();
            let asset = Asset::from_chain(chain);
            let removed = wallet.accounts.iter().find(|account| account.chain == chain && account.derivation_path == removed_path).unwrap();
            app.wallet_service.remove_holding(&wallet, &asset, &removed.address).unwrap();
            app.reload_active_wallet_data();
            app.portfolio_screen = PortfolioScreen::AssetReceive {
                symbol: asset.symbol.clone(),
                chain_index: 0,
            };

            app.handle_input(Input::new(Command::Character('f'), Modifiers::NONE));
            assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().accounts.iter().filter(|account| account.chain == chain).count(), 2);
            let added = format!("Added 1 {} address type(s)", asset.name);
            assert_eq!(app.status_message.as_ref().map(|(message, _)| message.as_str()), Some(added.as_str()));

            app.handle_input(Input::new(Command::Character('f'), Modifiers::NONE));
            let enabled = format!("All {} address types are already enabled", asset.name);
            assert_eq!(app.status_message.as_ref().map(|(message, _)| message.as_str()), Some(enabled.as_str()));
        }

        // NEAR: remove default hex address while keeping a named address, press 'f' to restore default and handle fetched named addresses
        let wallet = app.wallet_service.enable_chain(app.portfolio.active_wallet.as_ref().unwrap(), Chain::Near).unwrap();
        let default_near = wallet.account(Chain::Near).unwrap().address.clone();
        let (wallet, _) = app
            .wallet_service
            .add_accounts_counting(
                &wallet,
                vec![Account {
                    chain: Chain::Near,
                    address: "named1.near".to_string(),
                    derivation_path: "m/44'/397'/0'".to_string(),
                    extended_public_key: None,
                }],
            )
            .unwrap();
        app.wallet_service.remove_holding(&wallet, &Asset::from_chain(Chain::Near), &default_near).unwrap();
        app.reload_active_wallet_data();
        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "NEAR".to_string(), chain_index: 0 };

        app.handle_input(Input::new(Command::Character('f'), Modifiers::NONE));
        assert!(app.portfolio.active_wallet.as_ref().unwrap().accounts.iter().any(|a| a.chain == Chain::Near && a.address == default_near));
        assert_eq!(app.busy_label.as_deref(), Some("Fetching NEAR addresses..."));

        let wid = app.portfolio.active_wallet.as_ref().unwrap().id.clone();
        app.handle_background(BackgroundEvent::NearAddressesFetched {
            wallet_id: wid,
            default_added: 1,
            result: Ok(vec![Account {
                chain: Chain::Near,
                address: "named2.near".to_string(),
                derivation_path: "m/44'/397'/0'".to_string(),
                extended_public_key: None,
            }]),
        });
        assert!(app.portfolio.active_wallet.as_ref().unwrap().accounts.iter().any(|a| a.chain == Chain::Near && a.address == "named2.near"));
        assert_eq!(app.status_message.as_ref().map(|(m, _)| m.as_str()), Some("Added 2 NEAR address(es)"));

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_nodes_filter_and_hjkl_navigation() {
        let (mut app, dir) = test_app("nodes_filter_hjkl");
        app.onboarding = None;
        app.modal = None;
        app.tab = Tab::Nodes;
        app.handle_background(BackgroundEvent::NodesLoaded(vec![
            NodeOverview {
                chain: Chain::Bitcoin,
                active_url: "https://btc-1".to_string(),
                available_nodes: vec![primitives::Node::mock("https://btc-1", 10)],
                active_explorer: "Blockchair".to_string(),
                available_explorers: vec!["Blockchair".to_string(), "Mempool".to_string()],
            },
            NodeOverview {
                chain: Chain::Polkadot,
                active_url: "https://dot-1".to_string(),
                available_nodes: vec![primitives::Node::mock("https://dot-1", 10), primitives::Node::mock("https://dot-2", 5)],
                active_explorer: "SubScan".to_string(),
                available_explorers: vec!["SubScan".to_string(), "Blockchair".to_string()],
            },
            NodeOverview {
                chain: Chain::Kusama,
                active_url: "https://ksm-1".to_string(),
                available_nodes: vec![primitives::Node::mock("https://ksm-1", 10)],
                active_explorer: "SubScan".to_string(),
                available_explorers: vec!["SubScan".to_string()],
            },
        ]));

        // '/' enters filter mode, typing 'k' filters to Polkadot & Kusama, Enter commits filter
        app.handle_input(Input::new(Command::Character('/'), Modifiers::NONE));
        assert!(app.node_filtering);
        app.handle_input(Input::new(Command::Character('k'), Modifiers::NONE));
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert!(!app.node_filtering);
        let filtered = app.filtered_nodes();
        assert_eq!(filtered, vec![Chain::Polkadot, Chain::Kusama]);
        assert_eq!(app.selected_node_overview().map(|n| n.chain), Some(Chain::Polkadot));

        // j/k moves down/up in filtered chains
        app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
        assert_eq!(app.selected_node_overview().map(|n| n.chain), Some(Chain::Kusama));
        app.handle_input(Input::new(Command::Character('k'), Modifiers::NONE));
        assert_eq!(app.selected_node_overview().map(|n| n.chain), Some(Chain::Polkadot));

        // l/Enter on chain selects group (RPC or Explorer); j/k chooses between RPC and Explorer; l/Enter enters that group; h/Esc steps back
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert!(app.node_filter.is_empty());
        assert_eq!(app.node_focus, NodeFocus::Chains);
        app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
        assert!(matches!(app.filtered_nodes().get(app.node_chain_index), Some(Chain::Monero)));
        app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
        assert_eq!(app.selected_node_overview().map(|n| n.chain), Some(Chain::Polkadot));
        app.handle_input(Input::new(Command::Character('l'), Modifiers::NONE));
        assert_eq!(app.node_focus, NodeFocus::Group(NodeGroup::Rpc));
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.node_focus, NodeFocus::RpcList);
        app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
        assert_eq!(app.node_url_index, 1);

        // Step back to group selection, pick Explorer, enter ExplorerList, then step back to Chains
        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        assert_eq!(app.node_focus, NodeFocus::Group(NodeGroup::Rpc));
        app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
        assert_eq!(app.node_focus, NodeFocus::Group(NodeGroup::Explorer));
        app.handle_input(Input::new(Command::Character('l'), Modifiers::NONE));
        assert_eq!(app.node_focus, NodeFocus::ExplorerList);
        app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
        assert_eq!(app.node_explorer_index, 1);
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert_eq!(app.node_focus, NodeFocus::Group(NodeGroup::Explorer));
        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        assert_eq!(app.node_focus, NodeFocus::Chains);

        // Enter on chain also enters group selection
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.node_focus, NodeFocus::Group(NodeGroup::Rpc));
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert_eq!(app.node_focus, NodeFocus::Chains);

        // Esc clears active filter
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert!(app.node_filter.is_empty());
        assert_eq!(app.filtered_nodes().len(), 4);
        assert!(matches!(app.filtered_nodes().get(1), Some(Chain::Monero)));

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_nodes_t_tests_all_rpcs_and_orders_by_lowest_latency() {
        let (mut app, dir) = test_app("nodes_test_all_rpcs");
        app.onboarding = None;
        app.modal = None;
        app.tab = Tab::Nodes;
        app.node_filter = "ethereum".into();
        app.nodes = vec![NodeOverview {
            chain: Chain::Ethereum,
            active_url: "https://slow.eth".to_string(),
            available_nodes: vec![primitives::Node::mock("https://slow.eth", 10), primitives::Node::mock("https://dead.eth", 10), primitives::Node::mock("https://fast.eth", 5)],
            active_explorer: "Etherscan".to_string(),
            available_explorers: vec!["Etherscan".to_string()],
        }];
        app.node_url_index = 2;

        // Pressing 't' (even from Chains focus) kicks off concurrent checks for all RPC options
        app.handle_input(Input::new(Command::Character('t'), Modifiers::NONE));
        assert_eq!(app.busy_label.as_deref(), Some("Testing 3 ethereum RPC(s)..."));

        app.handle_background(BackgroundEvent::NodesChecked {
            chain: Chain::Ethereum,
            results: vec![
                ("https://slow.eth".to_string(), Ok(NodeCheckSummary { latest_block: Some(100), latency_ms: 250 })),
                ("https://dead.eth".to_string(), Err("timeout".to_string())),
                ("https://fast.eth".to_string(), Ok(NodeCheckSummary { latest_block: Some(101), latency_ms: 40 })),
            ],
        });

        let ordered_urls: Vec<&str> = app.nodes[0].available_nodes.iter().map(|n| n.url.as_str()).collect();
        assert_eq!(ordered_urls, vec!["https://fast.eth", "https://slow.eth", "https://dead.eth"]);
        assert_eq!(app.node_url_index, 0);
        assert_eq!(app.status_message.as_ref().map(|(m, _)| m.as_str()), Some("Tested 2/3 ethereum RPC(s) (1 failed, fastest: 40 ms)"));

        // Reloading nodes preserves the latency sort order
        app.handle_background(BackgroundEvent::NodesLoaded(vec![NodeOverview {
            chain: Chain::Ethereum,
            active_url: "https://fast.eth".to_string(),
            available_nodes: vec![primitives::Node::mock("https://slow.eth", 10), primitives::Node::mock("https://dead.eth", 10), primitives::Node::mock("https://fast.eth", 5)],
            active_explorer: "Etherscan".to_string(),
            available_explorers: vec!["Etherscan".to_string()],
        }]));
        let reloaded_urls: Vec<&str> = app.selected_node_overview().unwrap().available_nodes.iter().map(|n| n.url.as_str()).collect();
        assert_eq!(reloaded_urls, vec!["https://fast.eth", "https://slow.eth", "https://dead.eth"]);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_starknet_activate_flow_status_and_signing() {
        let (mut app, dir) = test_app("starknet_activate");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("passphrase123".to_string())))
            .unwrap();
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Starknet).unwrap();
        let selected = wallet
            .accounts
            .iter()
            .find(|account| gem_derivation::starknet_account_type(account) == Some(gem_derivation::StarknetAccountType::Braavos))
            .unwrap();
        let sn_addr = selected.address.clone();
        app.reload_active_wallet_data();
        app.onboarding = None;
        app.modal = None;
        let symbol = "STRK".to_string();
        let chain_index = app.group_holdings(&symbol).iter().position(|holding| holding.address == sn_addr).unwrap();
        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol, chain_index };

        app.handle_background(BackgroundEvent::StarknetStatusLoaded { address: sn_addr.clone(), result: Ok(false) });
        assert_eq!(app.starknet_status.get(&sn_addr), Some(&Ok(false)));

        app.handle_input(Input::new(Command::Character('A'), Modifiers::SHIFT));
        assert_eq!(app.busy_label.as_deref(), Some("Preparing Starknet activation..."));

        let asset = Asset::from_chain(Chain::Starknet);
        let fee = primitives::TransactionFee::new_from_fee(num_bigint::BigInt::from(10_000_000_000_000_000u128), Chain::Starknet.as_asset_id());
        let metadata = primitives::TransactionLoadMetadata::Starknet {
            nonce: 0,
            chain_id: "0x534e5f4d41494e".to_string(),
            is_deployed: false,
            class_hash: gem_derivation::starknet_account_type(selected).unwrap().class_hash().to_string(),
            l1_gas_price: "0x405eb5ab5c0a".to_string(),
            l2_gas_price: "0x7ba80b6b0".to_string(),
            l1_data_gas_price: "0xdd6b8386a".to_string(),
        };
        let prepared = PreparedTransfer {
            contract_method: None,
            utxo_plan: None,
            chain: Chain::Starknet,
            asset: asset.clone(),
            from_address: sn_addr.clone(),
            to_address: sn_addr.clone(),
            value: num_bigint::BigUint::from(0u32),
            memo: None,
            fee_priority: FeePriority::Normal,
            load_input: primitives::TransactionLoadInput {
                input_type: TransactionInputType::Account {
                    asset,
                    account_type: primitives::AccountDataType::Activate,
                },
                sender_address: sn_addr.clone(),
                destination_address: sn_addr.clone(),
                value: num_bigint::BigUint::from(0u32),
                gas_price: fee.gas_price_type.clone(),
                memo: None,
                is_max_value: false,
                metadata: metadata.clone(),
            },
            load_data: primitives::TransactionLoadData { fee, metadata },
        };

        let payloads = app.wallet_service.sign_transaction(&wallet, Chain::Starknet, prepared.signer_input()).unwrap();
        assert_eq!(payloads.len(), 1);
        let parsed: serde_json::Value = serde_json::from_str(&payloads[0]).unwrap();
        assert_eq!(parsed["deploy_account"]["type"], "DEPLOY_ACCOUNT");
        assert_eq!(parsed["deploy_account"]["signature"].as_array().unwrap().len(), 15);
        assert!(parsed.get("invoke").is_none());

        app.handle_background(BackgroundEvent::TransferPrepared(Ok(prepared.clone())));
        assert!(matches!(app.modal, Some(Modal::ConfirmSend { .. })));

        let mut changed = prepared.clone();
        changed.load_data.fee.fee += 1;
        assert!(!prepared.matches_review(&changed));
        app.modal = Some(Modal::CheckingSend(1));
        app.handle_background(BackgroundEvent::Rechecked(1, wallet.id.clone(), Box::new(prepared.clone()), Ok(changed)));
        assert!(matches!(app.modal, Some(Modal::ConfirmSend { .. })));
        assert!(app.store.uncertain_send(&wallet.id).is_none());
        app.store.upsert_transactions(&wallet.id, vec![app.network.build_local_transaction(&prepared, "0xdeadbeef".to_string())]).unwrap();
        app.recheck_send(prepared.clone());
        assert!(app.status_message.as_ref().unwrap().0.contains("pending"));
        app.handle_background(BackgroundEvent::TransferBroadcast {
            wallet_id: wallet.id,
            prepared,
            result: Ok(vec!["0xdeadbeef".to_string()]),
        });
        assert_eq!(app.starknet_status.get(&sn_addr), Some(&Ok(true)));
        assert!(matches!(app.modal, Some(Modal::SendResult { chain: Chain::Starknet, .. })));
        assert!(
            app.store
                .wallet_transactions(&app.portfolio.active_wallet.as_ref().unwrap().id)
                .iter()
                .any(|t| t.transaction_type == primitives::TransactionType::AssetActivation)
        );

        app.modal = None;
        app.handle_input(Input::new(Command::Character('A'), Modifiers::SHIFT));
        assert_eq!(app.status_message.as_ref().map(|(m, _)| m.as_str()), Some("Starknet account is already deployed"));

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_receive_fetch_addresses_upgrades_existing_starknet_wallet() {
        let (mut app, dir) = test_app("receive_f_starknet");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        let mut wallet = app.wallet_service.enable_chain(&wallet, Chain::Starknet).unwrap();
        let original = wallet.account(Chain::Starknet).unwrap().address.clone();
        wallet.accounts.retain(|account| account.chain != Chain::Starknet || account.address == original);
        wallet.accounts.iter_mut().find(|account| account.chain == Chain::Starknet).unwrap().extended_public_key = None;
        app.store.upsert_wallet(wallet.clone(), vec![]).unwrap();
        app.reload_active_wallet_data();
        app.onboarding = None;
        app.modal = None;
        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "STRK".to_string(), chain_index: 0 };

        app.handle_input(Input::new(Command::Character('f'), Modifiers::NONE));
        let updated = app.portfolio.active_wallet.as_ref().unwrap();
        assert_eq!(updated.id, wallet.id);
        assert_eq!(updated.account(Chain::Starknet).unwrap().address, original);
        assert_eq!(app.group_holdings("STRK").len(), 4);
        assert_eq!(app.status_message.as_ref().map(|(message, _)| message.as_str()), Some("Added 3 Starknet account address(es)"));
        app.handle_input(Input::new(Command::Character('f'), Modifiers::NONE));
        assert_eq!(app.group_holdings("STRK").len(), 4);
        assert_eq!(app.status_message.as_ref().map(|(message, _)| message.as_str()), Some("All Starknet account addresses are already enabled"));

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_tab_layout_navigation_back_and_q_quit() {
        let (mut app, dir) = test_app("nav_layout");
        let words1 = app.wallet_service.generate_mnemonic(12).unwrap();
        let w1 = app
            .wallet_service
            .create_wallet("Wallet1".to_string(), words1, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        let words2 = app.wallet_service.generate_mnemonic(12).unwrap();
        let w2 = app.wallet_service.create_wallet("Wallet2".to_string(), words2, Zeroizing::new(String::new()), None).unwrap();
        app.onboarding = None;
        app.reload_active_wallet_data();

        for removed in ('1'..='5').chain(['C']) {
            app.handle_input(Input::from(Command::Character(removed)));
            assert!(app.wallet_service.is_unlocked());
            assert_eq!(app.tab, Tab::Portfolio);
        }
        app.handle_input(Input::from(Command::Character('0')));
        assert_eq!(app.tab, Tab::Portfolio);
        app.debug_log.enabled = true;
        for (shortcut, page) in [('N', Tab::Nodes), ('S', Tab::Statistics), ('P', Tab::Contacts), ('0', Tab::Debug)] {
            app.handle_input(Input::from(Command::Character(shortcut)));
            assert_eq!(app.tab, page);
            if page != Tab::Debug {
                app.handle_input(Command::Character('h').into());
                assert_eq!(app.tab, page);
            }
            app.handle_input(Input::from(Command::Back));
            assert_eq!(app.tab, Tab::Portfolio);
        }
        app.handle_input(Input::from(Command::Character('h')));
        assert_eq!(app.tab, Tab::Wallets);
        for shortcut in ['N', 'S', 'P', '0', 'h'] {
            app.handle_input(Input::from(Command::Character(shortcut)));
        }
        assert_eq!(app.tab, Tab::Wallets);

        // In Wallets, 'l' switches wallet and opens Portfolio
        assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, w2.id);
        app.wallets_selected = 0;
        app.handle_input(Input::new(Command::Character('l'), Modifiers::NONE));
        assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, w1.id);
        assert_eq!(app.tab, Tab::Portfolio);
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);

        // Enter on the already active wallet opens Portfolio without switching or changing data
        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        app.wallets_selected = 0;
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, w1.id);
        assert_eq!(app.tab, Tab::Portfolio);
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);

        // In Portfolio, 'l' opens Receive page
        app.portfolio_selected = 0;
        app.handle_input(Input::new(Command::Character('l'), Modifiers::NONE));
        let PortfolioScreen::AssetReceive { symbol, .. } = app.portfolio_screen.clone() else {
            panic!("expected AssetReceive");
        };

        app.handle_input(Input::from(Command::Character('l')));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: symbol.clone(), chain_index: 0 });
        app.handle_input(Input::from(Command::Character('s')));
        assert!(app.is_in_send_view());

        // In Send text fields, 'h' and 'q' type characters and Ctrl+U clears the field
        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        app.handle_input(Input::new(Command::Character('q'), Modifiers::NONE));
        assert_eq!(app.send.tab().recipient, "hq");
        assert!(app.is_in_send_view());
        assert!(!app.should_quit);
        app.handle_input(Input::new(Command::Erase, Modifiers::SHIFT));
        assert_eq!(app.send.tab().recipient, "h");
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        assert!(app.send.tab().recipient.is_empty());

        // Move to non-text field (Priority): Backspace remains input editing; 'h' or Esc returns to Receive
        app.send.focused = SendField::Priority;
        app.handle_input(Input::new(Command::Erase, Modifiers::SHIFT));
        assert!(app.is_in_send_view());
        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: symbol.clone(), chain_index: 0 });

        // Esc on Send (non-text field) also returns to Receive
        app.handle_input(Input::new(Command::Character('s'), Modifiers::NONE));
        assert!(app.is_in_send_view());
        app.send.focused = SendField::Submit;
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: symbol.clone(), chain_index: 0 });

        // 'h' or Esc on Receive returns to Portfolio
        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);
        app.handle_input(Input::new(Command::Character('l'), Modifiers::NONE));
        assert!(matches!(app.portfolio_screen, PortfolioScreen::AssetReceive { .. }));
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert_eq!(app.portfolio_screen, PortfolioScreen::Overview);

        // 'h' or Esc on Portfolio returns to Wallets
        app.handle_input(Input::new(Command::Character('h'), Modifiers::NONE));
        assert_eq!(app.tab, Tab::Wallets);
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        assert_eq!(app.tab, Tab::Portfolio);
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert_eq!(app.tab, Tab::Wallets);

        // 'q' quits the app
        app.handle_input(Input::new(Command::Character('q'), Modifiers::NONE));
        assert!(app.should_quit);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_ctrl_u_clears_only_the_focused_import_field() {
        let (mut app, dir) = test_app("ctrl_u_import");
        let clear = Input::new(Command::Character('u'), Modifiers::CONTROL);
        let state = app.onboarding.as_mut().unwrap();
        state.mode = OnboardingMode::ImportPrivateKey;
        state.key_network = Chain::Monero;
        state.key_field = ImportKeyField::SecondKey;
        state.key_input.push_str("first");
        state.second_key.push_str("second");
        state.restore_height.push_str("123");
        app.handle_input(clear);
        let state = app.onboarding.as_mut().unwrap();
        assert!(state.second_key.is_empty() && !state.key_input.is_empty() && !state.restore_height.is_empty());
        assert_eq!(state.key_field, ImportKeyField::SecondKey);
        state.key_field = ImportKeyField::Height;
        app.handle_input(clear);
        let state = app.onboarding.as_mut().unwrap();
        assert!(state.restore_height.is_empty() && !state.key_input.is_empty());

        state.mode = OnboardingMode::ImportMnemonic;
        state.mnemonic_field = ImportMnemonicField::PhraseGrid;
        state.phrase_words[0].push_str("first");
        state.phrase_words[1].push_str("second");
        state.phrase_cell = 1;
        app.handle_input(clear);
        app.handle_input(clear);
        let state = app.onboarding.as_mut().unwrap();
        assert!(state.phrase_words[1].is_empty() && !state.phrase_words[0].is_empty());
        assert_eq!(state.phrase_cell, 1);

        state.mode = OnboardingMode::LockPassword(PendingOnboardingAction::ImportMnemonic);
        state.passphrase.push_str("first");
        state.confirm_passphrase.push_str("second");
        state.lock_field = LockPasswordField::ConfirmPassword;
        app.handle_input(clear);
        let state = app.onboarding.as_ref().unwrap();
        assert!(state.confirm_passphrase.is_empty() && !state.passphrase.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn test_ctrl_u_keeps_filters_and_prompts_open() {
        let (mut app, dir) = test_app("ctrl_u_filters");
        let clear = Input::new(Command::Character('u'), Modifiers::CONTROL);
        app.onboarding = None;
        app.handle_input(clear);
        assert!(app.modal.is_none());
        app.node_filtering = true;
        app.node_filter = "eth".into();
        app.handle_input(clear);
        assert!(app.node_filter.is_empty() && app.node_filtering);
        app.handle_input(Input::from(Command::Back));
        app.modal = Some(Modal::DisplayCurrency {
            choices: Vec::new(),
            search: "usd".into(),
            searching: true,
            selected: 2,
        });
        app.handle_input(clear);
        assert!(matches!(&app.modal, Some(Modal::DisplayCurrency { search, searching: true, selected: 0, .. }) if search.is_empty()));
        app.modal = Some(Modal::ManageChains {
            filter: "sol".into(),
            filtering: true,
            selected: 2,
        });
        app.handle_input(clear);
        assert!(matches!(&app.modal, Some(Modal::ManageChains { filter, filtering: true, selected: 0 }) if filter.is_empty()));
        app.modal = Some(Modal::unlock(None, None));
        app.handle_paste("test");
        app.handle_input(clear);
        assert!(matches!(&app.modal, Some(Modal::Unlock { passphrase, .. }) if passphrase.is_empty()));
        app.modal = Some(Modal::AddNode {
            chain: Chain::Ethereum,
            url: "https://example.invalid".into(),
            error: None,
        });
        app.handle_input(clear);
        assert!(matches!(&app.modal, Some(Modal::AddNode { url, .. }) if url.is_empty()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn test_clear_shortcuts_for_send_and_other_screens() {
        let (mut app, dir) = test_app("shift_bksp");
        let words = app.wallet_service.generate_mnemonic(12).unwrap();
        let wallet = app
            .wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
            .unwrap();
        app.onboarding = None;
        app.reload_active_wallet_data();

        // Portfolio filter
        app.handle_input(Input::new(Command::Character('/'), Modifiers::NONE));
        app.handle_paste("eth");
        assert_eq!(app.portfolio_filter, "eth");
        app.handle_input(Input::new(Command::Erase, Modifiers::SHIFT));
        assert!(app.portfolio_filter.is_empty());
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));

        // Send fields (Amount & Memo)
        app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
        app.handle_input(Input::from(Command::Character('s')));
        app.send.focused = SendField::Amount;
        app.handle_paste("12.34");
        app.send.tab_mut().is_max = true;
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        assert!(app.send.tab().amount.is_empty());
        assert!(!app.send.tab().is_max);
        app.send.focused = SendField::Memo;
        app.handle_paste("hello");
        app.handle_input(Input::new(Command::Character('L'), Modifiers::SHIFT));
        assert_eq!(app.send.memo, "helloL");
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        assert!(app.send.memo.is_empty());
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));

        // Modal RenameWallet
        app.modal = Some(Modal::RenameWallet {
            wallet,
            name: "MyWallet".to_string(),
            error: Some("err".to_string()),
        });
        app.handle_input(Input::new(Command::Erase, Modifiers::SHIFT));
        match &app.modal {
            Some(Modal::RenameWallet { name, error, .. }) => {
                assert!(name.is_empty());
                assert!(error.is_none());
            }
            _ => panic!("expected RenameWallet modal"),
        }
        app.modal = None;

        // Onboarding ImportMnemonic phrase cell
        let mut onboarding = OnboardingState {
            mode: OnboardingMode::ImportMnemonic,
            mnemonic_field: ImportMnemonicField::PhraseGrid,
            phrase_cell: 1,
            ..OnboardingState::default()
        };
        onboarding.phrase_words[1] = Zeroizing::new("abandon".to_string());
        app.onboarding = Some(onboarding);
        app.handle_input(Input::new(Command::Erase, Modifiers::SHIFT));
        let ob = app.onboarding.as_ref().unwrap();
        assert!(ob.phrase_words[1].is_empty());
        assert_eq!(ob.phrase_cell, 1);

        let _ = fs::remove_dir_all(dir);
    }
}

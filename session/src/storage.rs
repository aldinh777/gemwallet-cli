use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use chain_traits::AccountOutput;
use gem_derivation::{MoneroDerivation, account_index_from_derivation_path};
use gemstone::services::assets::GemAssetFilter;
use gemstone::services::error::GemServiceError;
use gemstone::services::node::GemNodeStore;
use gemstone::services::preferences::{GemPreferencesStore, GemSecureStore};
use gemstone::services::swap::{GemSwapPair, GemSwapStore};
use primitives::node::Node;
use primitives::{Asset, AssetBalance, AssetId, Chain, ContactData, DateTime, Price, RecentActivityType, Transaction, TransactionDirection, TransactionLoadMetadata, TransactionType, UTXO, Wallet, WalletId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const STATE_FILE_NAME: &str = "state.json";
const RETIRED_CHAIN_ARCHIVES: &[(&str, &str)] = &[
    ("fantom", "state.before-fantom-removal."),
    ("noble", "state.before-noble-removal."),
    ("sei", "state.before-sei-removal."),
    ("abstract", "state.before-abstract-removal."),
    ("zetachain", "state.before-zetachain-removal."),
    ("blast", "state.before-blast-removal."),
    ("world", "state.before-world-removal."),
    ("mayachain", "state.before-mayachain-removal."),
];
const KEYSTORE_DIR_NAME: &str = "keystore";
const BIP39_KEYSTORE_DIR_NAME: &str = "bip39_keystore";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LocalState {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    contacts: Vec<ContactData>,
    #[serde(default)]
    pub wallets: Vec<Wallet>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    inactive_wallets: BTreeSet<String>,
    #[serde(default)]
    wallet_groups: WalletGroups,
    #[serde(default)]
    pub derived_wallets: HashMap<String, DerivedWalletOrigin>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    ton_wallet_ids: HashMap<String, u32>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    monero_derivations: HashMap<String, MoneroDerivation>,
    #[serde(default)]
    pub current_wallet_id: Option<WalletId>,
    #[serde(default)]
    pub assets: HashMap<String, Vec<Asset>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    portfolio_pins: HashMap<String, BTreeSet<String>>,
    #[serde(default)]
    pub balances: HashMap<String, HashMap<String, AssetBalance>>,
    #[serde(default)]
    pub account_balances: HashMap<String, HashMap<String, HashMap<String, AssetBalance>>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    frozen_utxos: HashMap<String, FrozenOutputs>,
    #[serde(default)]
    pub transactions: HashMap<String, Vec<Transaction>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    transaction_history: HashMap<String, Vec<HistoryEntry>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    uncertain_sends: HashMap<String, String>,
    #[serde(default)]
    pub preferences: HashMap<String, String>,
    #[serde(default)]
    pub custom_nodes: HashMap<String, Vec<Node>>,
    #[serde(default)]
    pub prices: HashMap<String, Price>,
    #[serde(default)]
    monero: HashMap<String, MoneroWalletState>,
    #[serde(default)]
    pending_monero: HashMap<String, gem_monero::rpc::transfer::SignedTransfer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    address: String,
    pub id: primitives::TransactionId,
    pub asset_id: AssetId,
    pub from: String,
    pub to: String,
    pub value: num_bigint::BigUint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee: Option<num_bigint::BigUint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_asset_id: Option<AssetId>,
    pub direction: TransactionDirection,
    pub state: primitives::TransactionState,
    pub created_at: DateTime,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MoneroWalletState {
    pub address: String,
    pub scan: gem_monero::ScanState,
    #[serde(default)]
    pub disabled: bool,
}

pub struct MoneroScanBalance {
    pub address: String,
    pub height: Option<usize>,
    pub next_height: Option<usize>,
    pub balance: Option<gem_monero::MoneroBalance>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WalletGroups {
    names: Vec<String>,
    selected: usize,
    membership: HashMap<String, usize>,
}

impl Default for WalletGroups {
    fn default() -> Self {
        Self {
            names: vec!["Main".into()],
            selected: 0,
            membership: HashMap::new(),
        }
    }
}

pub enum GroupChange<'a> {
    Select(usize),
    Create(&'a str),
    Rename(usize, &'a str),
    Delete(usize),
}

impl WalletGroups {
    fn group_index(&self, id: &WalletId) -> usize {
        self.membership.get(&id.id()).copied().unwrap_or_default()
    }

    fn contains(&self, id: &WalletId) -> bool {
        self.group_index(id) == self.selected
    }

    fn delete_empty_group(&mut self, index: usize, wallets: &[Wallet]) -> Result<(), String> {
        if index >= self.names.len() {
            return Err("Unknown wallet group".into());
        }
        if wallets.iter().any(|wallet| self.group_index(&wallet.id) == index) {
            return Err("Only empty groups can be deleted. Move the wallets first.".into());
        }
        if self.names.len() == 1 {
            return Err("Keep at least one wallet group".into());
        }
        self.names.remove(index);
        self.membership.retain(|_, group| *group != index);
        for group in self.membership.values_mut() {
            if *group > index {
                *group -= 1;
            }
        }
        if self.selected > index || self.selected == self.names.len() {
            self.selected -= 1;
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        if self.selected >= self.names.len() || self.membership.values().any(|&index| index >= self.names.len()) {
            return Err("Unknown wallet group".into());
        }
        let mut seen = BTreeSet::new();
        for name in &self.names {
            if name.trim().is_empty() || name.chars().any(char::is_control) {
                return Err("Enter a valid group name".into());
            }
            if !seen.insert(name.to_lowercase()) {
                return Err("Group name already exists".into());
            }
        }
        Ok(())
    }
}

impl LocalState {
    fn insert_or_replace_wallet(&mut self, wallet: &Wallet) {
        if let Some(existing) = self.wallets.iter_mut().find(|item| item.id == wallet.id) {
            let icon = existing.image_url.take();
            *existing = wallet.clone();
            existing.image_url = icon;
        } else {
            self.wallet_groups.membership.insert(wallet.id.id(), self.wallet_groups.selected);
            self.wallets.push(wallet.clone());
        }
    }

    fn active_wallets(&self) -> impl Iterator<Item = &Wallet> {
        self.wallets.iter().filter(|wallet| self.wallet_groups.contains(&wallet.id))
    }

    fn current_wallet(&self) -> Option<&Wallet> {
        self.active_wallets().find(|wallet| Some(&wallet.id) == self.current_wallet_id.as_ref()).or_else(|| self.active_wallets().next())
    }

    fn insert_monero_scan(&mut self, key: String, mut wallet: MoneroWalletState) -> Option<MoneroWalletState> {
        if let Some(previous) = self.monero.values().find(|saved| saved.address == wallet.address) {
            wallet.scan.copy_freezes_from(&previous.scan);
        }
        self.monero.insert(key, wallet)
    }

    fn pending_monero_for_address(&self, address: &str) -> Option<[u8; 32]> {
        self.pending_monero.iter().find_map(|(key, transfer)| {
            let wallet = self.monero.get(key)?;
            (wallet.address == address && !wallet.scan.transaction_is_settled(transfer.hash)).then_some(transfer.hash)
        })
    }
}

impl std::fmt::Debug for MoneroWalletState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("MoneroWalletState").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedWalletOrigin {
    pub source_wallet_id: WalletId,
    pub source_wallet_name: String,
    pub account_index: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FrozenOutputs(BTreeSet<(String, i32)>);

pub fn validate_outputs<'a>(outputs: impl Iterator<Item = &'a UTXO>) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for output in outputs {
        if output.vout < 0 || output.transaction_id.len() != 64 || !output.transaction_id.bytes().all(|byte| byte.is_ascii_hexdigit()) || !seen.insert((output.transaction_id.to_ascii_lowercase(), output.vout)) {
            return Err("Invalid or duplicate unspent output".into());
        }
    }
    Ok(())
}

impl FrozenOutputs {
    pub fn contains(&self, output: &UTXO) -> bool {
        self.0.contains(&(output.transaction_id.to_ascii_lowercase(), output.vout))
    }

    pub fn split_balance(&self, coin: &mut AssetBalance, outputs: &[AccountOutput]) {
        let frozen: num_bigint::BigUint = outputs.iter().filter(|output| !output.pending && self.contains(&output.utxo)).map(|output| &output.utxo.value).sum();
        let amount = frozen.min(coin.balance.available.clone());
        coin.balance.available -= &amount;
        coin.balance.frozen += amount;
    }
}

#[derive(Debug)]
pub struct LocalStore {
    _lease: Option<File>,
    data_dir: PathBuf,
    keystore_dir: PathBuf,
    bip39_keystore_dir: PathBuf,
    state_path: PathBuf,
    state: Mutex<LocalState>,
}

impl LocalStore {
    pub fn open_exclusive(data_dir: Option<PathBuf>) -> Result<Self, String> {
        let dir = resolve_data_dir(data_dir);
        ensure_private_dir(&dir)?;
        let lease = File::options().create(true).truncate(false).read(true).write(true).open(dir.join(".gw.lock")).map_err(|e| e.to_string())?;
        lease.try_lock().map_err(|e| format!("Cannot lock {}. Close any other gw using this directory ({e})", dir.display()))?;
        Self::load(Some(dir), Some(lease))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn open(data_dir: Option<PathBuf>) -> Result<Self, String> {
        Self::load(data_dir, None)
    }

    fn load(data_dir: Option<PathBuf>, lease: Option<File>) -> Result<Self, String> {
        let data_dir = resolve_data_dir(data_dir);
        ensure_private_dir(&data_dir)?;
        let keystore_dir = data_dir.join(KEYSTORE_DIR_NAME);
        ensure_private_dir(&keystore_dir)?;
        let bip39_keystore_dir = data_dir.join(BIP39_KEYSTORE_DIR_NAME);
        ensure_private_dir(&bip39_keystore_dir)?;

        let state_path = data_dir.join(STATE_FILE_NAME);
        let (state, backup) = if state_path.exists() {
            let bytes = fs::read(&state_path).map_err(|error| format!("failed to read {}: {error}", state_path.display()))?;
            let parse_error = |error| format!("failed to parse {}: {error}", state_path.display());
            let mut value: Value = serde_json::from_slice(&bytes).map_err(parse_error)?;
            let archives: Vec<_> = RETIRED_CHAIN_ARCHIVES.iter().filter_map(|&(chain, prefix)| remove_retired_chain(&mut value, chain).then_some(prefix)).collect();
            let mut state: LocalState = if archives.is_empty() { serde_json::from_slice(&bytes) } else { serde_json::from_value(value) }.map_err(parse_error)?;
            for assets in state.assets.values_mut() {
                replace_tempo_placeholder(assets);
            }
            if !state.inactive_wallets.is_empty() {
                let group = state.wallet_groups.names.len();
                state.wallet_groups.names.push("Inactive".into());
                for key in std::mem::take(&mut state.inactive_wallets) {
                    state.wallet_groups.membership.insert(key, group);
                }
            }
            state.wallet_groups.validate()?;
            (state, (!archives.is_empty()).then_some((bytes, archives)))
        } else {
            (LocalState::default(), None)
        };

        let store = Self {
            _lease: lease,
            data_dir,
            keystore_dir,
            bip39_keystore_dir,
            state_path,
            state: Mutex::new(state),
        };
        if let Some((bytes, archives)) = backup {
            let digest = primitives::hex::encode(gem_hash::sha2::sha256(&bytes));
            for prefix in archives {
                let archive = store.data_dir.join(format!("{prefix}{digest}.json"));
                match fs::hard_link(&store.state_path, &archive) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && fs::read(&archive).is_ok_and(|saved| saved == bytes) => {}
                    Err(error) => return Err(format!("failed to archive {}: {error}", store.state_path.display())),
                }
            }
            store.persist_locked(&store.lock_state())?;
        }
        Ok(store)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn keystore_dir(&self) -> &Path {
        &self.keystore_dir
    }

    pub fn bip39_keystore_dir(&self) -> &Path {
        &self.bip39_keystore_dir
    }

    pub fn contacts(&self) -> Vec<ContactData> {
        self.lock_state().contacts.clone()
    }

    pub fn save_contact(&self, contact: ContactData) -> Result<(), String> {
        self.update_contacts(|contacts| {
            if let Some(existing) = contacts.iter_mut().find(|data| data.contact.id == contact.contact.id) {
                *existing = contact;
            } else {
                contacts.push(contact);
            }
        })
    }

    pub fn remove_contact_address(&self, contact_id: &str, address_id: &str) -> Result<(), String> {
        self.update_contacts(|contacts| {
            if let Some(index) = contacts.iter().position(|entry| entry.contact.id == contact_id) {
                let entry = &mut contacts[index];
                entry.addresses.retain(|address| address.id != address_id);
                entry.contact.updated_at = DateTime::now();
                if entry.addresses.is_empty() {
                    contacts.remove(index);
                }
            }
        })
    }

    fn update_contacts(&self, update: impl FnOnce(&mut Vec<ContactData>)) -> Result<(), String> {
        let mut state = self.lock_state();
        let previous = state.contacts.clone();
        update(&mut state.contacts);
        if let Err(error) = self.persist_locked(&state) {
            state.contacts = previous;
            return Err(error);
        }
        Ok(())
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, LocalState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn portfolio_pins(&self, wallet: &WalletId) -> BTreeSet<String> {
        self.lock_state().portfolio_pins.get(&wallet.id()).cloned().unwrap_or_default()
    }

    pub fn toggle_portfolio_pin(&self, wallet: &WalletId, pin: &str) -> Result<BTreeSet<String>, String> {
        let mut state = self.lock_state();
        let id = wallet.id();
        let previous = state.portfolio_pins.remove(&id);
        let mut pins = previous.clone().unwrap_or_default();
        if !pins.remove(pin) {
            pins.insert(pin.to_owned());
        }
        if !pins.is_empty() {
            state.portfolio_pins.insert(id.clone(), pins.clone());
        }
        if let Err(error) = self.persist_locked(&state) {
            state.portfolio_pins.remove(&id);
            if let Some(previous) = previous {
                state.portfolio_pins.insert(id, previous);
            }
            return Err(error);
        }
        Ok(pins)
    }

    fn commit(&self, current: &mut LocalState, updated: LocalState) -> Result<(), String> {
        self.persist_locked(&updated)?;
        *current = updated;
        Ok(())
    }

    pub fn has_keys(&self) -> bool {
        self.lock_state().wallets.iter().any(|w| w.wallet_type != primitives::WalletType::View)
    }

    fn persist_locked(&self, state: &LocalState) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(state).map_err(|error| format!("failed to serialize state: {error}"))?;
        let tmp_path = self.data_dir.join(format!("{STATE_FILE_NAME}.tmp"));

        {
            let mut file = create_private_file(&tmp_path)?;
            file.write_all(&json).map_err(|error| format!("failed to write state temp file: {error}"))?;
            file.sync_all().map_err(|error| format!("failed to sync state temp file: {error}"))?;
        }

        fs::rename(&tmp_path, &self.state_path).map_err(|error| format!("failed to replace {}: {error}", self.state_path.display()))?;
        Ok(())
    }

    pub fn monero_wallet(&self, wallet_id: &WalletId) -> Option<MoneroWalletState> {
        self.lock_state().monero.get(&wallet_id.id()).cloned()
    }

    pub(crate) fn monero_history(&self, wallet_id: &WalletId, address: &str) -> Result<Vec<gem_monero::WalletTransfer>, String> {
        let state = self.lock_state();
        let saved = state
            .monero
            .get(&wallet_id.id())
            .filter(|saved| !saved.disabled && saved.address == address)
            .ok_or("Monero scan unavailable for this address")?;
        saved.scan.history().map_err(|error| error.to_string())
    }

    pub fn monero_enabled(&self, wallet_id: &WalletId) -> bool {
        self.lock_state().monero.get(&wallet_id.id()).is_some_and(|state| !state.disabled)
    }

    pub fn enabled_monero_address(&self, wallet_id: &WalletId) -> Option<String> {
        self.lock_state().monero.get(&wallet_id.id()).filter(|state| !state.disabled).map(|state| state.address.clone())
    }

    pub fn pending_monero_hash(&self, wallet_id: &WalletId) -> Option<[u8; 32]> {
        let state = self.lock_state();
        state.pending_monero_for_address(&state.monero.get(&wallet_id.id())?.address)
    }

    pub fn pending_monero_transfer(&self, wallet_id: &WalletId) -> Option<gem_monero::rpc::transfer::SignedTransfer> {
        let state = self.lock_state();
        let key = wallet_id.id();
        let pending = state.pending_monero.get(&key)?;
        if state.monero.get(&key).is_some_and(|wallet| wallet.scan.transaction_is_settled(pending.hash)) {
            return None;
        }
        Some(pending.clone())
    }

    pub fn save_pending_monero_transfer(&self, wallet_id: &WalletId, signed: gem_monero::rpc::transfer::SignedTransfer) -> Result<(), String> {
        let mut state = self.lock_state();
        let key = wallet_id.id();
        let wallet = state.monero.get(&key).filter(|wallet| !wallet.disabled).ok_or("No enabled Monero wallet")?;
        if state.pending_monero_for_address(&wallet.address).is_some() {
            return Err("A previous Monero transaction is still pending".into());
        }
        let previous = state.pending_monero.insert(key.clone(), signed);
        if let Err(error) = self.persist_locked(&state) {
            if let Some(previous) = previous {
                state.pending_monero.insert(key, previous);
            } else {
                state.pending_monero.remove(&key);
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn monero_scanned_balance(&self, wallet_id: &WalletId) -> Option<MoneroScanBalance> {
        let state = self.lock_state();
        let wallet = state.monero.get(&wallet_id.id()).filter(|wallet| !wallet.disabled)?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        Some(MoneroScanBalance {
            balance: wallet.scan.balance(now).ok(),
            address: wallet.address.clone(),
            next_height: wallet.scan.next_height().ok(),
            height: wallet.scan.checkpoints().next_back().map(|block| block.height),
        })
    }

    pub fn toggle_monero_output(&self, wallet_id: &WalletId, address: &str, output: &gem_monero::UnspentOutput) -> Result<(), String> {
        let mut current = self.lock_state();
        if current.pending_monero_for_address(address).is_some() {
            return Err("Wait for the pending Monero transfer to settle before changing outputs.".into());
        }
        let mut state = current.clone();
        let key = wallet_id.id();
        let mut wallet = state.monero.remove(&key).filter(|wallet| !wallet.disabled && wallet.address == address).ok_or("Monero wallet changed")?;
        wallet.scan.toggle_frozen(output).map_err(|error| error.to_string())?;
        for other in state.monero.values_mut().filter(|other| other.address == address) {
            other.scan.copy_freezes_from(&wallet.scan);
        }
        state.monero.insert(key, wallet);
        self.commit(&mut current, state)
    }

    pub fn cache_monero_wallet(&self, wallet_id: &WalletId, monero: MoneroWalletState) -> Result<(), String> {
        let mut state = self.lock_state();
        if !state.wallets.iter().any(|wallet| wallet.id == *wallet_id) {
            return Err("Wallet no longer exists".into());
        }
        state.insert_monero_scan(wallet_id.id(), monero);
        Ok(())
    }

    pub fn flush_monero_wallet(&self, wallet_id: &WalletId) -> Result<(), String> {
        let state = self.lock_state();
        if !state.monero.contains_key(&wallet_id.id()) {
            return Ok(());
        }
        self.persist_locked(&state)
    }

    pub fn save_monero_wallet(&self, wallet_id: &WalletId, monero: MoneroWalletState) -> Result<(), String> {
        let mut state = self.lock_state();
        if !state.wallets.iter().any(|wallet| wallet.id == *wallet_id) {
            return Err("Wallet no longer exists".into());
        }
        let key = wallet_id.id();
        let previous = state.insert_monero_scan(key.clone(), monero);
        if let Err(error) = self.persist_locked(&state) {
            match previous {
                Some(previous) => {
                    state.monero.insert(key, previous);
                }
                None => {
                    state.monero.remove(&key);
                }
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn wallets(&self) -> Vec<Wallet> {
        self.lock_state().wallets.clone()
    }

    pub fn derived_wallet_origin(&self, wallet_id: &WalletId) -> Option<DerivedWalletOrigin> {
        let state = self.lock_state();
        if let Some(origin) = state.derived_wallets.get(&wallet_id.id()) {
            return Some(origin.clone());
        }

        let wallet = state.wallets.iter().find(|wallet| &wallet.id == wallet_id)?;
        let account_index = wallet.accounts.iter().filter_map(|account| account_index_from_derivation_path(account.chain, &account.derivation_path)).max()?;
        let (source_name, suffix) = wallet.name.rsplit_once('-')?;
        if source_name.is_empty() || suffix.parse::<u32>().ok()? != account_index || account_index == 0 {
            return None;
        }
        let source = state.wallets.iter().find(|candidate| candidate.name == source_name && candidate.id != wallet.id)?;
        Some(DerivedWalletOrigin {
            source_wallet_id: source.id.clone(),
            source_wallet_name: source.name.clone(),
            account_index,
        })
    }

    pub fn has_wallets(&self) -> bool {
        !self.lock_state().wallets.is_empty()
    }

    pub fn active_wallets(&self) -> Vec<Wallet> {
        self.lock_state().active_wallets().cloned().collect()
    }

    pub fn wallet_groups(&self) -> (Vec<String>, usize) {
        let state = self.lock_state();
        (state.wallet_groups.names.clone(), state.wallet_groups.selected)
    }

    pub fn current_group_name(&self) -> String {
        let state = self.lock_state();
        state.wallet_groups.names[state.wallet_groups.selected].clone()
    }

    pub fn current_wallet(&self) -> Option<Wallet> {
        self.lock_state().current_wallet().cloned()
    }

    pub fn change_wallet_group(&self, change: GroupChange<'_>, wallet: Option<&WalletId>) -> Result<(), String> {
        let mut state = self.lock_state();
        let mut updated = state.clone();
        let groups = &mut updated.wallet_groups;
        let destination = match change {
            GroupChange::Select(index) => Some(index),
            GroupChange::Create(name) => {
                groups.names.push(name.trim().to_string());
                Some(groups.names.len() - 1)
            }
            GroupChange::Delete(index) => {
                groups.delete_empty_group(index, &updated.wallets)?;
                None
            }
            GroupChange::Rename(index, name) => {
                *groups.names.get_mut(index).ok_or("Unknown wallet group")? = name.trim().to_string();
                None
            }
        };
        if let Some(index) = destination {
            if let Some(id) = wallet {
                if !state.active_wallets().any(|item| &item.id == id) {
                    return Err("Wallet no longer in this group".into());
                }
                groups.membership.insert(id.id(), index);
            } else {
                groups.selected = index;
            }
        }
        updated.wallet_groups.validate()?;
        updated.current_wallet_id = updated.current_wallet().map(|wallet| wallet.id.clone());
        self.persist_locked(&updated)?;
        *state = updated;
        Ok(())
    }

    pub fn set_current_wallet_id(&self, wallet_id: WalletId) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        if !state.active_wallets().any(|wallet| wallet.id == wallet_id) {
            return Err(format!("unknown wallet id: {wallet_id}"));
        }
        state.current_wallet_id = Some(wallet_id);
        self.commit(&mut current, state)
    }

    pub fn upsert_wallet(&self, wallet: Wallet, default_assets: Vec<Asset>) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        upsert_wallet_locked(&mut state, &wallet, default_assets);
        self.commit(&mut current, state)
    }

    pub fn ton_wallet_id(&self, wallet: &WalletId, address: &str) -> Option<u32> {
        if !matches!(wallet, WalletId::Single(Chain::Ton, original) if original == address) {
            return None;
        }
        self.lock_state().ton_wallet_ids.get(&wallet.id()).copied()
    }

    pub fn insert_ton_wallet(&self, wallet: &Wallet, assets: Vec<Asset>, wallet_id: u32) -> Result<(), String> {
        let mut state = self.lock_state();
        let mut updated = state.clone();
        upsert_wallet_locked(&mut updated, wallet, assets);
        updated.ton_wallet_ids.insert(wallet.id.id(), wallet_id);
        self.persist_locked(&updated)?;
        *state = updated;
        Ok(())
    }

    pub fn monero_derivation(&self, id: &WalletId) -> Option<MoneroDerivation> {
        self.lock_state().monero_derivations.get(&id.id()).cloned()
    }

    pub fn insert_monero_wallet(&self, wallet: &Wallet, height: usize, derivation: Option<MoneroDerivation>) -> Result<(), String> {
        let address = match (&wallet.id, &derivation) {
            (WalletId::PrivateKey(Chain::Monero, address), None) | (WalletId::Single(Chain::Monero, address), Some(_)) => address,
            _ => return Err("Invalid Monero wallet derivation".into()),
        };
        let mut state = self.lock_state();
        if state.wallets.iter().any(|item| item.id == wallet.id) {
            return Err("This Monero wallet already exists".into());
        }
        let mut updated = state.clone();
        upsert_wallet_locked(&mut updated, wallet, Vec::new());
        if let Some(derivation) = derivation {
            updated.monero_derivations.insert(wallet.id.id(), derivation);
        }
        updated.insert_monero_scan(
            wallet.id.id(),
            MoneroWalletState {
                address: address.clone(),
                scan: gem_monero::ScanState::new(height),
                disabled: false,
            },
        );
        self.persist_locked(&updated)?;
        *state = updated;
        Ok(())
    }

    pub fn upsert_derived_wallet(&self, wallet: Wallet, default_assets: Vec<Asset>, origin: DerivedWalletOrigin) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let key = wallet.id.id();
        upsert_wallet_locked(&mut state, &wallet, default_assets);
        state.derived_wallets.insert(key, origin);
        self.commit(&mut current, state)
    }

    pub fn move_wallet(&self, wallet_id: &WalletId, target: usize) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let visible: Vec<_> = state.wallets.iter().enumerate().filter_map(|(index, wallet)| state.wallet_groups.contains(&wallet.id).then_some(index)).collect();
        let position = visible.iter().position(|&index| &state.wallets[index].id == wallet_id).ok_or_else(|| format!("unknown wallet id: {wallet_id}"))?;
        if target >= visible.len() {
            return Err("Invalid wallet position".into());
        }
        if position == target {
            return Ok(());
        }
        if target < position {
            for i in (target..position).rev() {
                state.wallets.swap(visible[i], visible[i + 1]);
            }
        } else {
            for i in position..target {
                state.wallets.swap(visible[i], visible[i + 1]);
            }
        }
        for (index, wallet) in state.wallets.iter_mut().enumerate() {
            wallet.index = index as i32;
        }
        self.commit(&mut current, state)
    }

    pub fn edit_wallet(&self, draft: &Wallet, new_name: &str) -> Result<Wallet, String> {
        let wallet_id = &draft.id;
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("Wallet name cannot be empty".to_string());
        }
        let mut current = self.lock_state();
        let mut state = current.clone();
        let Some(wallet) = state.wallets.iter_mut().find(|item| &item.id == wallet_id) else {
            return Err(format!("unknown wallet id: {wallet_id}"));
        };
        wallet.name = trimmed.to_string();
        wallet.image_url.clone_from(&draft.image_url);
        let updated = wallet.clone();
        self.commit(&mut current, state)?;
        Ok(updated)
    }

    pub fn replace_wallet_accounts(&self, wallet: Wallet) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let key = wallet.id.id();
        let active_chains: std::collections::HashSet<Chain> = wallet.accounts.iter().map(|acc| acc.chain).collect();
        state.insert_or_replace_wallet(&wallet);
        let assets = state.assets.entry(key).or_default();
        assets.retain(|asset| active_chains.contains(&asset.chain()));
        for account in &wallet.accounts {
            let native = Asset::from_chain(account.chain);
            if !assets.iter().any(|existing| existing.id == native.id) {
                assets.push(native);
            }
        }
        replace_tempo_placeholder(assets);
        self.commit(&mut current, state)
    }

    pub fn delete_wallet(&self, wallet_id: &WalletId) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        state.wallets.retain(|wallet| &wallet.id != wallet_id);
        let key = wallet_id.id();
        state.wallet_groups.membership.remove(&key);
        state.derived_wallets.remove(&key);
        state.ton_wallet_ids.remove(&key);
        state.assets.remove(&key);
        state.portfolio_pins.remove(&key);
        state.balances.remove(&key);
        state.account_balances.remove(&key);
        state.transactions.remove(&key);
        state.transaction_history.remove(&key);
        state.uncertain_sends.remove(&key);
        state.monero_derivations.remove(&key);
        state.monero.remove(&key);
        state.pending_monero.remove(&key);
        if state.current_wallet_id.as_ref() == Some(wallet_id) {
            let next = state.active_wallets().next().map(|wallet| wallet.id.clone());
            state.current_wallet_id = next;
        }
        self.commit(&mut current, state)
    }

    pub fn clear_wallets(&self) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        state.contacts.clear();
        state.wallets.clear();
        state.wallet_groups = WalletGroups::default();
        state.derived_wallets.clear();
        state.ton_wallet_ids.clear();
        state.current_wallet_id = None;
        state.assets.clear();
        state.portfolio_pins.clear();
        state.balances.clear();
        state.account_balances.clear();
        state.frozen_utxos.clear();
        state.transactions.clear();
        state.transaction_history.clear();
        state.uncertain_sends.clear();
        state.monero_derivations.clear();
        state.monero.clear();
        state.pending_monero.clear();
        self.commit(&mut current, state)?;

        for entry in fs::read_dir(&self.data_dir).map_err(|error| format!("failed to list wallet data: {error}"))? {
            let entry = entry.map_err(|error| format!("failed to read wallet data entry: {error}"))?;
            let name = entry.file_name();
            let digest = name
                .to_str()
                .and_then(|name| RETIRED_CHAIN_ARCHIVES.iter().find_map(|&(_, prefix)| name.strip_prefix(prefix)))
                .and_then(|name| name.strip_suffix(".json"));
            if digest.is_some_and(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())) {
                fs::remove_file(entry.path()).map_err(|error| format!("failed to remove wallet archive: {error}"))?;
            }
        }
        Ok(())
    }

    pub fn wallet_assets(&self, wallet_id: &WalletId) -> Vec<Asset> {
        let state = self.lock_state();
        let key = wallet_id.id();
        if let Some(assets) = state.assets.get(&key) {
            return assets.clone();
        }
        state
            .wallets
            .iter()
            .find(|wallet| &wallet.id == wallet_id)
            .map(|wallet| wallet.chains().into_iter().map(portfolio_default_asset).collect())
            .unwrap_or_default()
    }

    pub fn add_asset(&self, wallet_id: &WalletId, asset: Asset) -> Result<(), String> {
        self.add_assets(wallet_id, [asset])
    }

    pub fn add_assets(&self, wallet_id: &WalletId, additions: impl IntoIterator<Item = Asset>) -> Result<(), String> {
        let mut state = self.lock_state();
        let mut updated = state.clone();
        let wallet = updated.wallets.iter().find(|wallet| &wallet.id == wallet_id).ok_or("Wallet unavailable")?;
        let assets = updated.assets.entry(wallet_id.id()).or_insert_with(|| wallet.chains().into_iter().map(portfolio_default_asset).collect());
        for asset in additions {
            if !assets.iter().any(|existing| existing.id == asset.id) {
                assets.push(asset);
            }
        }
        replace_tempo_placeholder(assets);
        self.persist_locked(&updated)?;
        *state = updated;
        Ok(())
    }

    pub fn remove_asset(&self, wallet_id: &WalletId, asset_id: &AssetId) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let key = wallet_id.id();
        let id_str = asset_id.to_string();
        if let Some(assets) = state.assets.get_mut(&key) {
            assets.retain(|asset| &asset.id != asset_id);
        }
        if let Some(balances) = state.balances.get_mut(&key) {
            balances.remove(&id_str);
        }
        if let Some(per_address) = state.account_balances.get_mut(&key) {
            for map in per_address.values_mut() {
                map.remove(&id_str);
            }
        }
        self.commit(&mut current, state)
    }

    pub fn remove_chain_assets(&self, wallet_id: &WalletId, chain: Chain) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let key = wallet_id.id();
        let mut removed_ids = Vec::new();
        if let Some(assets) = state.assets.get_mut(&key) {
            assets.retain(|asset| {
                let keep = asset.chain() != chain;
                if !keep {
                    removed_ids.push(asset.id.to_string());
                }
                keep
            });
        }
        if let Some(balances) = state.balances.get_mut(&key) {
            for asset_id in &removed_ids {
                balances.remove(asset_id);
            }
        }
        if let Some(per_address) = state.account_balances.get_mut(&key) {
            for map in per_address.values_mut() {
                for asset_id in &removed_ids {
                    map.remove(asset_id);
                }
            }
        }
        self.commit(&mut current, state)
    }

    pub fn remove_address_balances(&self, wallet_id: &WalletId, address: &str) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let key = wallet_id.id();
        let removed_assets: Vec<AssetId> = state
            .account_balances
            .get_mut(&key)
            .and_then(|map| map.remove(address))
            .map(|entries| entries.into_values().map(|b| b.asset_id).collect())
            .unwrap_or_default();
        Self::recompute_aggregate_balances(&mut state, &key, &removed_assets);
        self.commit(&mut current, state)
    }

    pub fn wallet_balances(&self, wallet_id: &WalletId) -> HashMap<String, AssetBalance> {
        self.lock_state().balances.get(&wallet_id.id()).cloned().unwrap_or_default()
    }

    pub fn wallet_account_balances(&self, wallet_id: &WalletId) -> HashMap<String, HashMap<String, AssetBalance>> {
        self.lock_state().account_balances.get(&wallet_id.id()).cloned().unwrap_or_default()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn save_balances(&self, wallet_id: &WalletId, updates: Vec<AssetBalance>) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let entry = state.balances.entry(wallet_id.id()).or_default();
        for balance in updates {
            entry.insert(balance.asset_id.to_string(), balance);
        }
        self.commit(&mut current, state)
    }

    pub fn frozen_outputs(&self, chain: Chain, address: &str) -> Option<FrozenOutputs> {
        self.lock_state().frozen_utxos.get(&format!("{chain}:{address}")).cloned()
    }

    pub fn exclude_frozen(&self, chain: Chain, address: &str, metadata: &mut TransactionLoadMetadata) -> Result<bool, String> {
        if !chain.is_utxo() {
            return Ok(false);
        }
        let Some(frozen) = self.frozen_outputs(chain, address) else { return Ok(false) };
        let outputs = match metadata {
            TransactionLoadMetadata::Bitcoin { utxos, .. } | TransactionLoadMetadata::Zcash { utxos, .. } | TransactionLoadMetadata::Cardano { utxos, .. } => utxos,
            _ => return Err("Cannot verify frozen transaction inputs".into()),
        };
        validate_outputs(outputs.iter())?;
        let count = outputs.len();
        outputs.retain(|output| !frozen.contains(output));
        if outputs.is_empty() {
            return Err("No unfrozen outputs available".into());
        }
        Ok(count != outputs.len())
    }

    pub fn toggle_frozen(&self, wallet_id: &WalletId, address: &str, mut coin: AssetBalance, outputs: &[AccountOutput], selected: usize) -> Result<(), String> {
        let output = &outputs.get(selected).ok_or("No output selected")?.utxo;
        let mut current = self.lock_state();
        let mut state = current.clone();
        let chain = coin.asset_id.chain;
        let key = format!("{chain}:{address}");
        let frozen = state.frozen_utxos.entry(key.clone()).or_default();
        let outpoint = (output.transaction_id.to_ascii_lowercase(), output.vout);
        if !frozen.0.remove(&outpoint) {
            frozen.0.insert(outpoint);
        }
        frozen.split_balance(&mut coin, outputs);
        if frozen.0.is_empty() {
            state.frozen_utxos.remove(&key);
        }
        let asset = coin.asset_id.to_string();
        let wallet = wallet_id.id();
        state.account_balances.entry(wallet.clone()).or_default();
        let mut affected = Vec::new();
        for (id, accounts) in &mut state.account_balances {
            if id == &wallet || accounts.get(address).is_some_and(|balances| balances.contains_key(&asset)) {
                accounts.entry(address.to_owned()).or_default().insert(asset.clone(), coin.clone());
                affected.push(id.clone());
            }
        }
        for id in affected {
            Self::recompute_aggregate_balances(&mut state, &id, std::slice::from_ref(&coin.asset_id));
        }
        self.commit(&mut current, state)
    }

    pub fn save_account_balances(&self, wallet_id: &WalletId, updates: Vec<(String, AssetBalance)>) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let key = wallet_id.id();
        let mut touched_assets = Vec::new();
        {
            let per_address = state.account_balances.entry(key.clone()).or_default();
            for (address, balance) in updates {
                if !touched_assets.contains(&balance.asset_id) {
                    touched_assets.push(balance.asset_id.clone());
                }
                per_address.entry(address).or_default().insert(balance.asset_id.to_string(), balance);
            }
        }
        Self::recompute_aggregate_balances(&mut state, &key, &touched_assets);
        self.commit(&mut current, state)
    }

    fn recompute_aggregate_balances(state: &mut LocalState, wallet_key: &str, asset_ids: &[AssetId]) {
        let Some(per_address) = state.account_balances.get(wallet_key) else {
            return;
        };
        let aggregate = state.balances.entry(wallet_key.to_string()).or_default();
        for asset_id in asset_ids {
            let asset_key = asset_id.to_string();
            let mut sum_available = num_bigint::BigUint::from(0u32);
            let mut sum_frozen = num_bigint::BigUint::ZERO;
            let mut sum_reserved = num_bigint::BigUint::from(0u32);
            let mut found = false;
            for address_map in per_address.values() {
                if let Some(bal) = address_map.get(&asset_key) {
                    found = true;
                    sum_available += &bal.balance.available;
                    sum_frozen += &bal.balance.frozen;
                    sum_reserved += &bal.balance.reserved;
                }
            }
            if found {
                let mut balance = primitives::Balance::with_reserved(sum_available, sum_reserved);
                balance.frozen = sum_frozen;
                aggregate.insert(asset_key, AssetBalance::new_balance(asset_id.clone(), balance));
            } else {
                aggregate.remove(&asset_key);
            }
        }
    }

    pub fn prices(&self) -> HashMap<String, Price> {
        self.lock_state().prices.clone()
    }

    pub fn save_prices(&self, updates: HashMap<String, Price>) -> Result<(), String> {
        if updates.is_empty() {
            return Ok(());
        }
        let mut current = self.lock_state();
        let mut state = current.clone();
        state.prices.extend(updates);
        self.commit(&mut current, state)
    }

    pub fn uncertain_send(&self, wallet: &WalletId) -> Option<String> {
        self.lock_state().uncertain_sends.get(&wallet.id()).cloned()
    }

    pub fn mark_send(&self, wallet: &WalletId, details: Option<String>) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        if let Some(details) = details {
            if state.uncertain_sends.insert(wallet.id(), details).is_some() {
                return Err("Previous broadcast unresolved. Press U to review.".into());
            }
        } else {
            state.uncertain_sends.remove(&wallet.id());
        }
        self.commit(&mut current, state)?;
        #[cfg(unix)]
        File::open(&self.data_dir).and_then(|dir| dir.sync_all()).map_err(|e| format!("Could not sync broadcast status: {e}"))?;
        Ok(())
    }

    pub fn pending_transactions(&self, wallet: &WalletId) -> impl Iterator<Item = Transaction> + use<> {
        self.wallet_transactions(wallet)
            .into_iter()
            .filter(|tx| matches!(tx.transaction_type, TransactionType::Swap | TransactionType::Transfer | TransactionType::AssetActivation) && !tx.state.is_completed())
    }

    pub(crate) fn transaction_history(&self, wallet: &WalletId, asset: &AssetId, address: &str) -> Vec<HistoryEntry> {
        self.lock_state()
            .transaction_history
            .get(&wallet.id())
            .into_iter()
            .flatten()
            .filter(|row| row.id.chain == asset.chain && row.address == address && crate::network::same_history_asset(&row.asset_id, asset))
            .cloned()
            .collect()
    }

    pub(crate) fn save_history(&self, wallet: &WalletId, asset: &AssetId, address: &str, rows: Vec<Transaction>, unavailable_fees: &[String]) -> Result<(), String> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut current = self.lock_state();
        if current.current_wallet().is_none_or(|active| &active.id != wallet) {
            return Err("Wallet changed during lookup".into());
        }
        let mut state = current.clone();
        let saved = state.transaction_history.entry(wallet.id()).or_default();
        let split_transfers = asset.is_token() && matches!(asset.chain.chain_type(), primitives::ChainType::Ethereum | primitives::ChainType::Tron);
        for row in rows {
            if row.id.chain != asset.chain || !crate::network::same_history_asset(&row.asset_id, asset) {
                return Err("History asset mismatch".into());
            }
            let fee = if unavailable_fees.contains(&row.id.hash) {
                saved
                    .iter()
                    .find(|old| old.id == row.id && old.address == address && crate::network::same_history_asset(&old.asset_id, asset))
                    .and_then(|old| old.fee.clone().zip(old.fee_asset_id.clone()))
            } else {
                Some((row.fee, row.fee_asset_id))
            };
            let (fee, fee_asset_id) = fee.unzip();
            saved.retain(|old| {
                let same_parties = if asset.chain == Chain::Tron {
                    old.from == row.from && old.to == row.to
                } else {
                    old.from.eq_ignore_ascii_case(&row.from) && old.to.eq_ignore_ascii_case(&row.to)
                };
                old.address != address || old.id != row.id || !crate::network::same_history_asset(&old.asset_id, asset) || (split_transfers && !same_parties)
            });
            saved.push(HistoryEntry {
                address: address.to_owned(),
                id: row.id,
                asset_id: row.asset_id,
                from: row.from,
                to: row.to,
                value: row.value,
                fee,
                fee_asset_id,
                direction: row.direction,
                state: row.state,
                created_at: row.created_at,
            });
        }
        saved.sort_by_key(|row| std::cmp::Reverse(row.created_at));
        self.commit(&mut current, state)
    }

    pub fn wallet_transactions(&self, wallet_id: &WalletId) -> Vec<Transaction> {
        let mut txs = self.lock_state().transactions.get(&wallet_id.id()).cloned().unwrap_or_default();
        txs.sort_by_key(|tx| std::cmp::Reverse(tx.created_at));
        txs
    }

    pub fn upsert_transactions(&self, wallet_id: &WalletId, incoming: Vec<Transaction>) -> Result<(), String> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let entry = state.transactions.entry(wallet_id.id()).or_default();
        for tx in incoming {
            if let Some(existing) = entry.iter_mut().find(|item| item.id == tx.id) {
                if existing.transaction_type != TransactionType::Swap || (tx.transaction_type == TransactionType::Swap && existing.swap_metadata().is_none()) {
                    *existing = tx;
                }
            } else {
                entry.push(tx);
            }
        }
        entry.sort_by_key(|tx| std::cmp::Reverse(tx.created_at));
        self.commit(&mut current, state)
    }
}

impl LocalStore {
    pub(crate) fn replace_tracked_transaction(&self, wallet_id: &WalletId, original: &Transaction, update: Transaction) -> Result<bool, String> {
        let mut state = self.lock_state();
        let Some(entries) = state.transactions.get_mut(&wallet_id.id()) else { return Ok(false) };
        let Some(index) = entries.iter().position(|transaction| transaction == original) else { return Ok(false) };
        let previous = std::mem::replace(&mut entries[index], update);
        if let Err(error) = self.persist_locked(&state) {
            if let Some(entries) = state.transactions.get_mut(&wallet_id.id()) {
                entries[index] = previous;
            }
            return Err(error);
        }
        Ok(true)
    }
}

#[async_trait]
impl GemSwapStore for LocalStore {
    async fn get_swap_pairs(&self, wallet_id: WalletId) -> Result<Vec<GemSwapPair>, GemServiceError> {
        Ok(self
            .wallet_transactions(&wallet_id)
            .into_iter()
            .filter(|tx| tx.state == primitives::TransactionState::Confirmed)
            .filter_map(|tx| tx.swap_metadata())
            .map(|swap| GemSwapPair {
                from_asset_id: swap.from_asset,
                to_asset_id: swap.to_asset,
            })
            .collect())
    }

    async fn get_recent_asset_ids(&self, wallet_id: WalletId, types: Vec<RecentActivityType>, filters: Vec<GemAssetFilter>, limit: usize) -> Result<Vec<AssetId>, GemServiceError> {
        let assets = self.get_asset_ids(wallet_id.clone(), filters, usize::MAX).await?;
        let mut seen = std::collections::HashSet::new();
        Ok(self
            .wallet_transactions(&wallet_id)
            .into_iter()
            .flat_map(|tx| {
                let activity = match (&tx.transaction_type, &tx.direction) {
                    (TransactionType::Swap, _) => Some(RecentActivityType::Swap),
                    (TransactionType::Transfer, TransactionDirection::Incoming) => Some(RecentActivityType::Receive),
                    (TransactionType::Transfer, _) => Some(RecentActivityType::Transfer),
                    _ => None,
                };
                if activity.is_some_and(|activity| types.contains(&activity)) { tx.asset_ids() } else { vec![] }
            })
            .filter(|asset| assets.contains(asset) && seen.insert(asset.clone()))
            .take(limit)
            .collect())
    }

    async fn get_asset_ids(&self, wallet_id: WalletId, filters: Vec<GemAssetFilter>, limit: usize) -> Result<Vec<AssetId>, GemServiceError> {
        let balances = self.wallet_balances(&wallet_id);
        Ok(self
            .wallet_assets(&wallet_id)
            .into_iter()
            .filter(|asset| {
                let balance = balances.get(&asset.id.to_string());
                filters.iter().all(|filter| match filter {
                    GemAssetFilter::Enabled => true,
                    GemAssetFilter::Swappable => asset.chain().is_swap_supported(),
                    GemAssetFilter::HasBalance | GemAssetFilter::HasAvailableBalance => balance.is_some_and(|balance| balance.balance.available != num_bigint::BigUint::ZERO),
                    GemAssetFilter::ChainsOrAssetIds { chains, asset_ids } => chains.contains(&asset.chain()) || asset_ids.contains(&asset.id),
                    GemAssetFilter::Chains { chains } => chains.contains(&asset.chain()),
                    GemAssetFilter::Buyable | GemAssetFilter::Sellable => false,
                })
            })
            .take(limit)
            .map(|asset| asset.id)
            .collect())
    }
}

impl GemPreferencesStore for LocalStore {
    fn get(&self, key: String) -> Option<String> {
        self.lock_state().preferences.get(&key).cloned()
    }

    fn set(&self, key: String, value: String) -> Result<(), GemServiceError> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        state.preferences.insert(key, value);
        self.commit(&mut current, state).map_err(|msg| GemServiceError::Store { msg })
    }

    fn remove(&self, key: String) -> Result<(), GemServiceError> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        state.preferences.remove(&key);
        self.commit(&mut current, state).map_err(|msg| GemServiceError::Store { msg })
    }

    fn clear(&self) -> Result<(), GemServiceError> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        state.preferences.clear();
        self.commit(&mut current, state).map_err(|msg| GemServiceError::Store { msg })
    }
}

impl GemSecureStore for LocalStore {
    fn get(&self, key: String) -> Result<Option<String>, GemServiceError> {
        Ok(self.lock_state().preferences.get(&format!("secure:{key}")).cloned())
    }

    fn set(&self, key: String, value: String) -> Result<(), GemServiceError> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        state.preferences.insert(format!("secure:{key}"), value);
        self.commit(&mut current, state).map_err(|msg| GemServiceError::Store { msg })
    }

    fn remove(&self, key: String) -> Result<(), GemServiceError> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        state.preferences.remove(&format!("secure:{key}"));
        self.commit(&mut current, state).map_err(|msg| GemServiceError::Store { msg })
    }
}

#[async_trait]
impl GemNodeStore for LocalStore {
    async fn get_nodes(&self, chain: Chain) -> Result<Vec<Node>, GemServiceError> {
        Ok(self.lock_state().custom_nodes.get(chain.as_ref()).cloned().unwrap_or_default())
    }

    async fn add_node(&self, chain: Chain, node: Node) -> Result<(), GemServiceError> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        let nodes = state.custom_nodes.entry(chain.as_ref().to_string()).or_default();
        if !nodes.iter().any(|existing| existing.url == node.url) {
            nodes.push(node);
        }
        self.commit(&mut current, state).map_err(|msg| GemServiceError::Store { msg })
    }

    async fn delete_node(&self, chain: Chain, url: String) -> Result<(), GemServiceError> {
        let mut current = self.lock_state();
        let mut state = current.clone();
        if let Some(nodes) = state.custom_nodes.get_mut(chain.as_ref()) {
            nodes.retain(|node| node.url != url);
        }
        self.commit(&mut current, state).map_err(|msg| GemServiceError::Store { msg })
    }
}

pub(crate) fn portfolio_default_asset(chain: Chain) -> Asset {
    if chain == Chain::Tempo { primitives::known_assets::TEMPO_USDT0.clone() } else { Asset::from_chain(chain) }
}

// Tempo's USD entry identifies the network. Portfolio holdings use the real TIP-20 contract.
fn replace_tempo_placeholder(assets: &mut Vec<Asset>) {
    if !assets.iter().any(|a| a.chain() == Chain::Tempo && a.id.is_native()) {
        return;
    }
    assets.retain(|a| a.chain() != Chain::Tempo || !a.id.is_native());
    let usdt = &*primitives::known_assets::TEMPO_USDT0;
    if !assets.iter().any(|a| crate::network::same_history_asset(&a.id, &usdt.id)) {
        assets.push(usdt.clone());
    }
}

fn upsert_wallet_locked(state: &mut LocalState, wallet: &Wallet, default_assets: Vec<Asset>) {
    let key = wallet.id.id();
    state.insert_or_replace_wallet(wallet);
    let assets = state.assets.entry(key).or_default();
    for asset in default_assets {
        if !assets.iter().any(|existing| existing.id == asset.id) {
            assets.push(asset);
        }
    }
    replace_tempo_placeholder(assets);
    if state.wallet_groups.contains(&wallet.id) {
        state.current_wallet_id = Some(wallet.id.clone());
    }
}

pub fn resolve_data_dir(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(path) = explicit {
        return path;
    }
    if let Ok(env_dir) = std::env::var("GEMWALLET_DATA_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("gemwallet")
}

fn remove_retired_chain(state: &mut Value, chain: &str) -> bool {
    let asset_prefix = format!("{chain}_");
    let retired_wallet = |id: &str| id.split_once('_').is_some_and(|(kind, rest)| matches!(kind, "single" | "privateKey" | "view") && rest.starts_with(&asset_prefix));
    let retired_asset_id = |id: &str| id == chain || id.starts_with(&asset_prefix);
    let retired_reference = |value: &Value| value.as_str().is_some_and(retired_asset_id) || value.get("chain").and_then(Value::as_str) == Some(chain);
    let retired_balance = |key: &str, balance: &Value| retired_asset_id(key) || retired_reference(&balance["assetId"]);
    let mut changed = false;

    if state["currentWalletId"].as_str().is_some_and(retired_wallet) {
        state["currentWalletId"] = Value::Null;
        changed = true;
    }
    if let Some(wallets) = state.get_mut("wallets").and_then(Value::as_array_mut) {
        let count = wallets.len();
        wallets.retain_mut(|wallet| {
            if wallet["id"].as_str().is_some_and(retired_wallet) {
                return false;
            }
            if let Some(accounts) = wallet.get_mut("accounts").and_then(Value::as_array_mut) {
                let count = accounts.len();
                accounts.retain(|account| account["chain"].as_str() != Some(chain));
                changed |= count != accounts.len();
            }
            true
        });
        changed |= count != wallets.len();
    }

    if let Some(contacts) = state.get_mut("contacts").and_then(Value::as_array_mut) {
        contacts.retain_mut(|contact| {
            let Some(addresses) = contact.get_mut("addresses").and_then(Value::as_array_mut) else { return true };
            let count = addresses.len();
            addresses.retain(|address| !retired_reference(address));
            let removed = addresses.len() != count;
            changed |= removed;
            !removed || !addresses.is_empty()
        });
    }

    for field in ["assets", "balances", "accountBalances", "transactions", "transactionHistory", "derivedWallets", "moneroDerivations", "monero", "pendingMonero"] {
        let Some(entries) = state.get_mut(field).and_then(Value::as_object_mut) else { continue };
        let count = entries.len();
        entries.retain(|key, entry| !retired_wallet(key) && (field != "derivedWallets" || !entry["sourceWalletId"].as_str().is_some_and(retired_wallet)));
        changed |= count != entries.len();

        for entry in entries.values_mut() {
            match field {
                "assets" | "transactions" | "transactionHistory" => {
                    if let Some(records) = entry.as_array_mut() {
                        let count = records.len();
                        records.retain(|record| !["id", "assetId", "feeAssetId"].iter().any(|key| retired_reference(&record[*key])));
                        changed |= count != records.len();
                    }
                }
                "balances" => changed |= remove_retired_balances(entry, retired_balance),
                "accountBalances" => {
                    if let Some(accounts) = entry.as_object_mut() {
                        for balances in accounts.values_mut() {
                            changed |= remove_retired_balances(balances, retired_balance);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let preferences = [format!("node_{chain}"), format!("explorer_{chain}")];
    for (field, keys) in [("customNodes", &[chain][..]), ("preferences", &[preferences[0].as_str(), preferences[1].as_str()][..]), ("prices", &[][..])] {
        if let Some(entries) = state.get_mut(field).and_then(Value::as_object_mut) {
            let count = entries.len();
            entries.retain(|key, _| !keys.contains(&key.as_str()) && (field != "prices" || !retired_asset_id(key)));
            changed |= count != entries.len();
        }
    }

    changed
}

fn remove_retired_balances(value: &mut Value, is_retired: impl Fn(&str, &Value) -> bool) -> bool {
    let Some(balances) = value.as_object_mut() else { return false };
    let count = balances.len();
    balances.retain(|key, balance| !is_retired(key, balance));
    count != balances.len()
}

fn ensure_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|error| format!("failed to create {}: {error}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|error| format!("failed to set permissions on {}: {error}", path.display()))?;
    }
    Ok(())
}

fn create_private_file(path: &Path) -> Result<File, String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(|error| format!("failed to open {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::{Account, WalletSource, WalletType};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("gemwallet_tui_test_{name}_{nanos}"))
    }

    #[test]
    fn tempo_defaults_to_usdt0_without_duplicate_or_losing_other_tokens() {
        use primitives::known_assets::{TEMPO_PATHUSD, TEMPO_USDT0};
        let mut assets = vec![Asset::from_chain(Chain::Tempo), TEMPO_PATHUSD.clone()];
        replace_tempo_placeholder(&mut assets);
        assets.push(Asset::from_chain(Chain::Tempo));
        replace_tempo_placeholder(&mut assets);
        assert_eq!(assets, vec![TEMPO_PATHUSD.clone(), TEMPO_USDT0.clone()]);
    }

    #[test]
    fn fetched_history_survives_restart_without_tracking_payments() {
        let dir = temp_dir("history");
        let store = LocalStore::open_exclusive(Some(dir.clone())).unwrap();
        let wallet = Wallet::mock();
        let other = Wallet::mock_with_id(WalletId::Multicoin("other".into()), &[Chain::Ethereum]);
        store.upsert_wallet(wallet.clone(), vec![]).unwrap();
        let chain = Chain::Ethereum;
        let mut tx = Transaction::mock();
        tx.state = primitives::TransactionState::Pending;
        store.save_history(&wallet.id, &chain.as_asset_id(), "address", vec![tx.clone(), tx.clone()], &[]).unwrap();
        store.save_history(&wallet.id, &chain.as_asset_id(), "also-mine", vec![tx.clone()], &[]).unwrap();
        let mut token = tx.clone();
        token.asset_id = Asset::mock_ethereum_usdc().id;
        assert!(store.save_history(&wallet.id, &token.asset_id, "address", vec![tx.clone()], &[]).is_err());
        let mut split = token.clone();
        split.to = "second receiver".into();
        for _ in 0..2 {
            store.save_history(&wallet.id, &token.asset_id, "address", vec![token.clone(), split.clone()], &[]).unwrap();
        }
        let mut second = tx.clone();
        second.id.hash = "second".into();
        store.save_history(&wallet.id, &chain.as_asset_id(), "address", vec![second], &[]).unwrap();
        store.upsert_wallet(other.clone(), vec![]).unwrap();
        store.set_current_wallet_id(other.id.clone()).unwrap();
        assert!(store.save_history(&wallet.id, &chain.as_asset_id(), "address", vec![tx.clone()], &[]).is_err());
        drop(store);

        let store = LocalStore::open_exclusive(Some(dir.clone())).unwrap();
        assert!(store.transaction_history(&other.id, &chain.as_asset_id(), "address").is_empty());
        store.set_current_wallet_id(wallet.id.clone()).unwrap();
        assert!(store.transaction_history(&wallet.id, &Chain::Base.as_asset_id(), "address").is_empty());
        assert!(store.transaction_history(&wallet.id, &chain.as_asset_id(), "other").is_empty());
        assert!(store.pending_transactions(&wallet.id).next().is_none());
        let rows = store.transaction_history(&wallet.id, &chain.as_asset_id(), "address");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].value, tx.value);
        let tokens = store.transaction_history(&wallet.id, &token.asset_id, "address");
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[1].to, split.to);
        assert_eq!(tokens[0].asset_id, token.asset_id);
        assert_eq!(tokens[0].id, tx.id);
        for entry in &tokens {
            assert_eq!(entry.fee.as_ref(), Some(&tx.fee));
            assert_eq!(entry.fee_asset_id.as_ref(), Some(&chain.as_asset_id()));
        }
        let mut legacy = serde_json::to_value(&tokens[0]).unwrap();
        assert_eq!(legacy["feeAssetId"], "ethereum");
        legacy.as_object_mut().unwrap().remove("fee");
        legacy.as_object_mut().unwrap().remove("feeAssetId");
        let legacy: HistoryEntry = serde_json::from_value(legacy).unwrap();
        assert!(legacy.fee.is_none() && legacy.fee_asset_id.is_none());
        tx.state = primitives::TransactionState::Confirmed;
        store.save_history(&wallet.id, &chain.as_asset_id(), "address", vec![tx.clone()], &[]).unwrap();
        let rows = store.transaction_history(&wallet.id, &chain.as_asset_id(), "address");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.iter().find(|row| row.id == tx.id).unwrap().state, tx.state);
        assert_eq!(store.transaction_history(&wallet.id, &chain.as_asset_id(), "also-mine")[0].state, primitives::TransactionState::Pending);
        store.delete_wallet(&wallet.id).unwrap();
        assert!(store.transaction_history(&wallet.id, &chain.as_asset_id(), "address").is_empty());
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn history_distinguishes_unavailable_fees_from_zero_and_preserves_known_fees() {
        let dir = temp_dir("history_fees");
        let store = LocalStore::open_exclusive(Some(dir.clone())).unwrap();
        let wallet = Wallet::mock();
        store.upsert_wallet(wallet.clone(), vec![]).unwrap();
        let mut tx = Transaction::mock();
        let asset = tx.asset_id.clone();
        let missing = [tx.id.hash.clone()];
        let saved = || store.transaction_history(&wallet.id, &asset, "address").remove(0);
        store.save_history(&wallet.id, &asset, "address", vec![tx.clone()], &missing).unwrap();
        assert!(saved().fee.is_none() && saved().fee_asset_id.is_none());
        tx.fee = 0u32.into();
        store.save_history(&wallet.id, &asset, "address", vec![tx.clone()], &[]).unwrap();
        assert_eq!(saved().fee, Some(0u32.into()));
        tx.fee_asset_id = Asset::mock_ethereum_usdc().id;
        tx.fee = (num_bigint::BigUint::from(1u32) << 128usize) + 7u32;
        store.save_history(&wallet.id, &asset, "address", vec![tx.clone()], &[]).unwrap();
        store.save_history(&wallet.id, &asset, "address", vec![Transaction::mock()], &missing).unwrap();
        let entry = saved();
        assert_eq!(entry.fee, Some(tx.fee));
        assert_eq!(entry.fee_asset_id, Some(tx.fee_asset_id));
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_history_save_preserves_previous_results() {
        let dir = temp_dir("history_write");
        let store = LocalStore::open(Some(dir.clone())).unwrap();
        let wallet = Wallet::mock();
        store.upsert_wallet(wallet.clone(), vec![]).unwrap();
        let mut tx = Transaction::mock();
        store.save_history(&wallet.id, &Chain::Ethereum.as_asset_id(), "address", vec![tx.clone()], &[]).unwrap();
        fs::create_dir(dir.join("state.json.tmp")).unwrap();
        tx.id.hash = "second".into();
        assert!(store.save_history(&wallet.id, &Chain::Ethereum.as_asset_id(), "address", vec![tx], &[]).is_err());
        assert_eq!(store.transaction_history(&wallet.id, &Chain::Ethereum.as_asset_id(), "address").len(), 1);
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_transfer_survives_restart_and_only_completes_once() {
        let dir = temp_dir("pending");
        let store = LocalStore::open_exclusive(Some(dir.clone())).unwrap();
        let wallet = Wallet::mock_with_accounts(vec![Account::mock(Chain::Solana, "address")]);
        store.upsert_wallet(wallet.clone(), vec![]).unwrap();
        let tx = Transaction {
            state: primitives::TransactionState::Pending,
            transaction_type: TransactionType::Transfer,
            ..Transaction::mock()
        };
        store.upsert_transactions(&wallet.id, vec![tx]).unwrap();
        drop(store);
        let store = LocalStore::open_exclusive(Some(dir.clone())).unwrap();
        let pending = store.pending_transactions(&wallet.id).next().unwrap();
        let done = Transaction {
            state: primitives::TransactionState::Confirmed,
            ..pending.clone()
        };
        assert!(store.replace_tracked_transaction(&wallet.id, &pending, done.clone()).unwrap());
        assert!(!store.replace_tracked_transaction(&wallet.id, &pending, done).unwrap());
        assert!(store.pending_transactions(&wallet.id).next().is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exclusive_store_releases_lease_on_close() {
        let dir = temp_dir("lease");
        let store = LocalStore::open_exclusive(Some(dir.clone())).unwrap();
        assert!(LocalStore::open_exclusive(Some(dir.join("."))).is_err());
        drop(store);
        LocalStore::open_exclusive(Some(dir.clone())).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_state_write_preserves_wallet_list() {
        let dir = temp_dir("failed_write");
        let store = LocalStore::open(Some(dir.clone())).unwrap();
        fs::create_dir(dir.join("state.json.tmp")).unwrap();
        let wallet = Wallet::mock_with_accounts(vec![Account::mock(Chain::Solana, "address")]);
        assert!(store.upsert_wallet(wallet, vec![]).is_err());
        assert!(!store.has_wallets());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn test_wallet_groups_migrate_and_reorder_independently() {
        let dir = temp_dir("inactive_wallet_order");
        let store = LocalStore::open(Some(dir.clone())).unwrap();
        let ids = ["first", "hidden", "last", "fourth"].map(|name| WalletId::Multicoin(name.into()));
        for id in &ids {
            let wallet = Wallet {
                id: id.clone(),
                ..Wallet::mock_with_accounts(vec![Account::mock(Chain::Solana, "address")])
            };
            store.upsert_wallet(wallet, vec![Asset::from_chain(Chain::Solana)]).unwrap();
        }
        let path = &store.state_path;
        let mut legacy: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        legacy.as_object_mut().unwrap().remove("walletGroups");
        legacy["inactiveWallets"] = serde_json::json!([ids[1].id()]);
        fs::write(path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let store = LocalStore::open(Some(dir.clone())).unwrap();
        assert_eq!(store.wallet_groups(), (vec!["Main".into(), "Inactive".into()], 0));
        assert!(store.change_wallet_group(GroupChange::Delete(0), None).is_err());
        assert!(store.move_wallet(&ids[0], 3).is_err());
        store.move_wallet(&ids[3], 0).unwrap();
        assert_eq!(store.wallets().iter().map(|w| &w.id).collect::<Vec<_>>(), [&ids[3], &ids[1], &ids[0], &ids[2]]);
        store.move_wallet(&ids[3], 2).unwrap();
        store.delete_wallet(&ids[3]).unwrap();
        store.move_wallet(&ids[2], 0).unwrap();
        assert_eq!(store.active_wallets()[0].id, ids[2]);
        assert_eq!(store.wallets()[1].id, ids[1]);
        store.delete_wallet(&ids[2]).unwrap();
        assert_eq!(store.current_wallet().unwrap().id, ids[0]);
        store.delete_wallet(&ids[0]).unwrap();
        assert!(store.current_wallet().is_none());
        assert!(store.has_wallets());
        store.change_wallet_group(GroupChange::Select(1), None).unwrap();
        assert_eq!(store.current_wallet().unwrap().id, ids[1]);
        assert!(store.change_wallet_group(GroupChange::Create(" main "), None).is_err());
        assert!(store.change_wallet_group(GroupChange::Create(" "), None).is_err());
        store.change_wallet_group(GroupChange::Rename(1, " Savings "), None).unwrap();
        assert_eq!(store.current_group_name(), "Savings");
        store.change_wallet_group(GroupChange::Create("Work"), None).unwrap();
        assert!(store.active_wallets().is_empty());
        let added = Wallet {
            id: ids[0].clone(),
            ..Wallet::mock_with_accounts(vec![Account::mock(Chain::Solana, "added")])
        };
        store.upsert_wallet(added, vec![]).unwrap();
        let store = LocalStore::open(Some(dir.clone())).unwrap();
        assert_eq!(store.current_group_name(), "Work");
        store.change_wallet_group(GroupChange::Delete(0), None).unwrap();
        assert_eq!(store.wallet_groups(), (vec!["Savings".into(), "Work".into()], 1));
        assert_eq!(store.active_wallets().len(), 1);
        assert_eq!(store.current_wallet().unwrap().id, ids[0]);
        store.delete_wallet(&ids[0]).unwrap();
        store.change_wallet_group(GroupChange::Delete(1), None).unwrap();
        assert_eq!(store.current_wallet().unwrap().id, ids[1]);
        store.clear_wallets().unwrap();
        assert!(store.change_wallet_group(GroupChange::Delete(0), None).is_err());
        assert_eq!(store.wallet_groups(), (vec!["Main".into()], 0));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn test_open_archives_blast_state_and_keeps_other_wallet_data() {
        check_retired_chain_migration("blast", "state.before-blast-removal.");
    }

    #[test]
    fn test_open_archives_world_state_and_keeps_other_wallet_data() {
        check_retired_chain_migration("world", "state.before-world-removal.");
    }

    #[test]
    fn test_open_archives_mayachain_state_and_keeps_other_wallet_data() {
        check_retired_chain_migration("mayachain", "state.before-mayachain-removal.");
    }

    #[test]
    fn archives_fantom_noble_and_cosmos_sei_on_upgrade() {
        check_retired_chain_migration("fantom", "state.before-fantom-removal.");
        check_retired_chain_migration("noble", "state.before-noble-removal.");
        check_retired_chain_migration("sei", "state.before-sei-removal.");
    }

    #[test]
    fn archives_abstract_and_zetachain_on_upgrade() {
        check_retired_chain_migration("abstract", "state.before-abstract-removal.");
        check_retired_chain_migration("zetachain", "state.before-zetachain-removal.");
    }

    fn check_retired_chain_migration(chain: &str, archive_prefix: &str) {
        let dir = temp_dir(&format!("{chain}_removal"));
        let store = LocalStore::open(Some(dir.clone())).unwrap();
        let wallet = Wallet {
            id: WalletId::Multicoin("0x123".to_string()),
            external_id: None,
            name: format!("{chain} savings"),
            index: 0,
            wallet_type: WalletType::Multicoin,
            accounts: vec![Account {
                chain: Chain::SeiEvm,
                address: "0x123".to_string(),
                derivation_path: "m/44'/60'/0'/0/0".to_string(),
                extended_public_key: None,
            }],
            is_pinned: false,
            image_url: None,
            source: WalletSource::Create,
        };
        store.upsert_wallet(wallet.clone(), vec![Asset::from_chain(Chain::SeiEvm)]).unwrap();
        store.save_balances(&wallet.id, vec![AssetBalance::new(Chain::SeiEvm.as_asset_id(), 42u32.into())]).unwrap();
        let state_path = dir.join(STATE_FILE_NAME);
        let mut legacy: Value = serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
        let mut account = legacy["wallets"][0]["accounts"][0].clone();
        account["chain"] = Value::from(chain);
        legacy["wallets"][0]["accounts"].as_array_mut().unwrap().push(account);
        let mut old_wallet = legacy["wallets"][0].clone();
        let retired_id = format!("privateKey_{chain}_0x123");
        old_wallet["id"] = Value::from(retired_id.as_str());
        old_wallet["type"] = Value::from("privateKey");
        legacy["wallets"].as_array_mut().unwrap().push(old_wallet);
        legacy["currentWalletId"] = Value::from(retired_id.as_str());
        let contact = serde_json::json!({
            "id": "contact1",
            "name": "Savings",
            "createdAt": DateTime::now(),
            "updatedAt": DateTime::now(),
        });
        let retired_address = serde_json::json!({
            "id": "retired", "contactId": "contact1", "address": "retired-address", "chain": chain,
        });
        let sei_evm_address = serde_json::json!({
            "id": "seievm", "contactId": "contact1", "address": "0x123", "chain": "seievm",
        });
        legacy["contacts"] = serde_json::json!([
            { "contact": contact, "addresses": [retired_address, sei_evm_address] },
            { "contact": { "id": "retired-only" }, "addresses": [{ "chain": chain }] },
        ]);
        let retired_token = format!("{chain}_0xtoken");
        let node_key = format!("node_{chain}");
        legacy["assets"][wallet.id.id()].as_array_mut().unwrap().push(serde_json::json!({ "id": chain }));
        legacy["balances"][wallet.id.id()][&retired_token] = serde_json::json!({});
        legacy["accountBalances"][wallet.id.id()]["0x123"][&retired_token] = serde_json::json!({});
        legacy["transactions"][wallet.id.id()] = serde_json::json!([{ "id": { "chain": chain, "hash": "0x123" } }]);
        legacy["prices"][&retired_token] = serde_json::json!({});
        legacy["customNodes"][chain] = serde_json::json!([]);
        legacy["preferences"][&node_key] = Value::from("https://legacy.example");
        let legacy = serde_json::to_vec(&legacy).unwrap();
        fs::write(&state_path, &legacy).unwrap();
        let key_file = store.keystore_dir().join("keystore-fixture");
        fs::write(&key_file, b"test fixture").unwrap();
        drop(store);

        let store = LocalStore::open(Some(dir.clone())).unwrap();
        assert_eq!(store.wallets().len(), 1);
        assert_eq!(store.current_wallet().unwrap().name, wallet.name);
        assert_eq!(store.current_wallet().unwrap().chains(), vec![Chain::SeiEvm]);
        let contacts = store.contacts();
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].addresses.len(), 1);
        assert_eq!(contacts[0].addresses[0].chain, Chain::SeiEvm);
        assert_eq!(store.wallet_assets(&wallet.id), vec![Asset::from_chain(Chain::SeiEvm)]);
        assert_eq!(store.wallet_balances(&wallet.id).len(), 1);
        assert_eq!(GemPreferencesStore::get(&store, node_key), None);
        assert!(!store.lock_state().custom_nodes.contains_key(chain));
        assert_eq!(fs::read(&key_file).unwrap(), b"test fixture");
        let archives = || {
            fs::read_dir(&dir)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().starts_with(archive_prefix))
                .collect::<Vec<_>>()
        };
        assert_eq!(archives().len(), 1);
        assert_eq!(fs::read(archives()[0].path()).unwrap(), legacy);

        let migrated = fs::read(&state_path).unwrap();
        let reopened = LocalStore::open(Some(dir.clone())).unwrap();
        assert_eq!(fs::read(state_path).unwrap(), migrated);
        assert_eq!(archives().len(), 1);
        reopened.clear_wallets().unwrap();
        assert!(archives().is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_frozen_outpoints_validate_inputs_and_preserve_other_outputs() {
        let dir = temp_dir("frozen");
        let store = LocalStore::open(Some(dir.clone())).unwrap();
        let address = "sender";
        let output = UTXO {
            transaction_id: "ab".repeat(32),
            vout: 4,
            value: 5000u32.into(),
            address: address.into(),
        };
        let other = UTXO { vout: 5, ..output.clone() };
        let uppercase = UTXO {
            transaction_id: output.transaction_id.to_uppercase(),
            ..output.clone()
        };
        assert!(validate_outputs([&output, &uppercase].into_iter()).is_err());
        for chain in [Chain::Cardano, Chain::Zcash] {
            let wallet = WalletId::View(chain, address.into());
            let coin = AssetBalance::new(chain.as_asset_id(), 10000u32.into());
            store.toggle_frozen(&wallet, address, coin, &[AccountOutput { utxo: output.clone(), pending: false }], 0).unwrap();
            let utxos = vec![uppercase.clone(), other.clone()];
            let mut metadata = if chain == Chain::Cardano {
                TransactionLoadMetadata::Cardano { payments: vec![], utxos, block_number: 1 }
            } else {
                TransactionLoadMetadata::Zcash {
                    payments: vec![],
                    utxos,
                    branch_id: "branch".into(),
                }
            };
            assert!(store.exclude_frozen(chain, address, &mut metadata).unwrap());
            assert_eq!(metadata.get_utxos().unwrap().iter().map(|utxo| utxo.vout).collect::<Vec<_>>(), vec![5]);
            assert!(store.exclude_frozen(chain, address, &mut TransactionLoadMetadata::None).is_err());
            let invalid = UTXO {
                transaction_id: format!("0x{}", output.transaction_id),
                ..output.clone()
            };
            assert!(store.exclude_frozen(chain, address, &mut TransactionLoadMetadata::Bitcoin { payments: vec![], utxos: vec![invalid] }).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn test_local_store_persists_wallets_balances_and_nodes() {
        let dir = temp_dir("persist");
        let store = LocalStore::open(Some(dir.clone())).unwrap();
        let wallet = Wallet {
            id: WalletId::Multicoin("0x0000000000000000000000000000000000000001".to_string()),
            external_id: None,
            name: "Main".to_string(),
            index: 0,
            wallet_type: WalletType::Multicoin,
            accounts: vec![Account {
                chain: Chain::Ethereum,
                address: "0x0000000000000000000000000000000000000001".to_string(),
                derivation_path: "m/44'/60'/0'/0/0".to_string(),
                extended_public_key: None,
            }],
            is_pinned: false,
            image_url: None,
            source: WalletSource::Create,
        };
        store.upsert_wallet(wallet.clone(), vec![Asset::from_chain(Chain::Ethereum)]).unwrap();
        store.save_balances(&wallet.id, vec![AssetBalance::new(Chain::Ethereum.as_asset_id(), 42u32.into())]).unwrap();

        let reopened = LocalStore::open(Some(dir.clone())).unwrap();
        assert_eq!(reopened.wallets().len(), 1);
        assert_eq!(reopened.current_wallet().unwrap().name, "Main");
        assert_eq!(reopened.wallet_balances(&wallet.id).get(&Chain::Ethereum.as_asset_id().to_string()).unwrap().balance.available, 42u32.into());

        assert!(reopened.edit_wallet(&wallet, "   ").is_err());
        let renamed = reopened.edit_wallet(&wallet, "  Cold Vault  ").unwrap();
        assert_eq!(renamed.name, "Cold Vault");
        let reopened_again = LocalStore::open(Some(dir.clone())).unwrap();
        assert_eq!(reopened_again.current_wallet().unwrap().name, "Cold Vault");

        let _ = fs::remove_dir_all(dir);
    }
}

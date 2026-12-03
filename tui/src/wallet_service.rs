use std::sync::{Arc, Mutex, PoisonError};

use gem_derivation::{
    BitcoinAddressType, derive_accounts_from_mnemonic_with_passphrase, derive_bitcoin_accounts_for_chain_with_passphrase, derive_bitcoin_private_key_from_mnemonic_with_passphrase,
    derive_legacy_substrate_private_key_from_mnemonic_with_passphrase, derive_private_key_from_mnemonic_with_passphrase, derive_wallet_id_from_account,
};
use gem_keystore::{FileKeystore, Keystore, Mnemonic};
use gem_near::address::is_implicit_address;
use gemstone::keystore::{GemImportType, GemKeystore, GemKeystoreAccount};
use gemstone::signer::ChainTransactionSigner;
use primitives::{Account, Asset, Chain, SignerInput, Wallet, WalletId, WalletSource, WalletType};
use zeroize::Zeroizing;

use crate::storage::LocalStore;

pub fn is_bitcoin_address_chain(chain: Chain) -> bool {
    matches!(chain, Chain::Bitcoin | Chain::BitcoinBlake2b)
}

pub const DEFAULT_MULTICOIN_CHAINS: &[Chain] = &[
    Chain::Bitcoin,
    Chain::Ethereum,
    Chain::Solana,
    Chain::SmartChain,
    Chain::Polygon,
    Chain::Arbitrum,
    Chain::Optimism,
    Chain::Base,
    Chain::AvalancheC,
    Chain::Tron,
    Chain::Ton,
    Chain::Sui,
    Chain::Cosmos,
    Chain::Xrp,
    Chain::Litecoin,
    Chain::Doge,
];

#[derive(Clone, Debug)]
pub enum WalletImportKind {
    MulticoinPhrase { words: Zeroizing<Vec<String>>, bip39_passphrase: Zeroizing<String> },
    SinglePhrase { words: Zeroizing<Vec<String>>, chain: Chain, bip39_passphrase: Zeroizing<String> },
    PrivateKey { value: Zeroizing<String>, chain: Chain },
}

#[derive(Debug)]
pub struct ExportedSecret {
    pub secret: Zeroizing<String>,
    pub bip39_passphrase: Option<Zeroizing<String>>,
}

pub struct WalletService {
    keystore: Arc<GemKeystore>,
    raw_keystore: FileKeystore,
    bip39_keystore: FileKeystore,
    store: Arc<LocalStore>,
    session_passphrase: Mutex<Option<Zeroizing<Vec<u8>>>>,
}

impl Drop for WalletService {
    fn drop(&mut self) {
        self.lock();
    }
}

impl WalletService {
    pub fn new(store: Arc<LocalStore>) -> Result<Self, String> {
        let keystore_dir = store.keystore_dir().to_path_buf();
        let keystore = GemKeystore::new(keystore_dir.to_string_lossy().to_string()).map_err(|error| format!("failed to open keystore: {error}"))?;
        let raw_keystore = FileKeystore::open(keystore_dir).map_err(|error| format!("failed to open raw keystore: {error}"))?;
        let bip39_keystore = FileKeystore::open(store.bip39_keystore_dir().to_path_buf()).map_err(|error| format!("failed to open bip39 keystore: {error}"))?;
        Ok(Self {
            keystore,
            raw_keystore,
            bip39_keystore,
            store,
            session_passphrase: Mutex::new(None),
        })
    }

    pub fn is_unlocked(&self) -> bool {
        let guard = self.session_passphrase.lock().unwrap_or_else(PoisonError::into_inner);
        guard.is_some()
    }

    pub fn lock(&self) {
        let mut guard = self.session_passphrase.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = None;
    }

    pub fn unlock(&self, passphrase: Zeroizing<String>) -> Result<(), String> {
        if passphrase.is_empty() {
            return Err("lock password cannot be empty".to_string());
        }
        let password = Zeroizing::new(passphrase.as_bytes().to_vec());
        if let Some(wallet) = self.store.current_wallet() {
            let keystore_id = self.keystore.keystore_id(wallet.id.id());
            if !self.keystore.opens_with(keystore_id, password.to_vec()) {
                return Err("invalid lock password".to_string());
            }
        }
        let mut guard = self.session_passphrase.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = Some(password);
        Ok(())
    }

    pub fn verify_passphrase(&self, wallet: &Wallet, passphrase: Zeroizing<String>) -> Result<Zeroizing<Vec<u8>>, String> {
        if passphrase.is_empty() {
            return Err("lock password cannot be empty".to_string());
        }
        let password = Zeroizing::new(passphrase.as_bytes().to_vec());
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        if !self.keystore.opens_with(keystore_id, password.to_vec()) {
            return Err("invalid lock password".to_string());
        }
        Ok(password)
    }

    pub fn current_passphrase(&self) -> Option<Zeroizing<Vec<u8>>> {
        self.session_passphrase.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn generate_mnemonic(&self, word_count: usize) -> Result<Zeroizing<Vec<String>>, String> {
        Mnemonic::generate(word_count).map_err(|error| format!("failed to generate mnemonic: {error}"))
    }

    pub fn create_wallet(&self, name: String, words: Zeroizing<Vec<String>>, bip39_passphrase: Zeroizing<String>, lock_password: Option<Zeroizing<String>>) -> Result<Wallet, String> {
        self.import_wallet_inner(name, WalletImportKind::MulticoinPhrase { words, bip39_passphrase }, lock_password, WalletSource::Create)
    }

    pub fn import_wallet(&self, name: String, import: WalletImportKind, lock_password: Option<Zeroizing<String>>) -> Result<Wallet, String> {
        self.import_wallet_inner(name, import, lock_password, WalletSource::Import)
    }

    fn resolve_global_password(&self, existing_wallets: &[Wallet], lock_password: Option<Zeroizing<String>>) -> Result<Zeroizing<Vec<u8>>, String> {
        if existing_wallets.is_empty() {
            let pw = lock_password.ok_or_else(|| "lock password cannot be empty".to_string())?;
            if pw.is_empty() {
                return Err("lock password cannot be empty".to_string());
            }
            return Ok(Zeroizing::new(pw.as_bytes().to_vec()));
        }

        if let Some(active) = self.current_passphrase() {
            return Ok(active);
        }

        let pw = lock_password.ok_or_else(|| "enter your existing lock password".to_string())?;
        let candidate = self.verify_passphrase(&existing_wallets[0], pw)?;
        Ok(candidate)
    }

    fn import_wallet_inner(&self, name: String, import: WalletImportKind, lock_password: Option<Zeroizing<String>>, source: WalletSource) -> Result<Wallet, String> {
        let existing_wallets = self.store.wallets();
        let password = self.resolve_global_password(&existing_wallets, lock_password)?;
        let name = if name.trim().is_empty() { next_default_wallet_name(&existing_wallets) } else { name.trim().to_string() };

        let (wallet_id, wallet_type, accounts) = match import {
            WalletImportKind::MulticoinPhrase { words, bip39_passphrase } => self.import_mnemonic_wallet(words, DEFAULT_MULTICOIN_CHAINS.to_vec(), WalletType::Multicoin, Chain::Ethereum, &bip39_passphrase, &password)?,
            WalletImportKind::SinglePhrase { words, chain, bip39_passphrase } => self.import_mnemonic_wallet(words, vec![chain], WalletType::Single, chain, &bip39_passphrase, &password)?,
            WalletImportKind::PrivateKey { value, chain } => {
                let stored = self
                    .keystore
                    .create_store(GemImportType::PrivateKey { value: value.as_str().to_string(), chain }, password.to_vec())
                    .map_err(|error| error.to_string())?;
                let wallet_id = WalletId::from_id(&stored.wallet_id).ok_or_else(|| "invalid derived wallet id".to_string())?;
                let accounts: Vec<Account> = stored.accounts.into_iter().map(account_from_gem).collect();
                (wallet_id, stored.wallet_type, accounts)
            }
        };

        let default_assets = accounts.iter().map(|account| Asset::from_chain(account.chain)).collect();
        let index = existing_wallets.len() as i32;
        let wallet = Wallet {
            id: wallet_id,
            external_id: None,
            name,
            index,
            wallet_type,
            accounts,
            is_pinned: false,
            image_url: None,
            source,
        };

        self.store.upsert_wallet(wallet.clone(), default_assets)?;
        let mut guard = self.session_passphrase.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = Some(password);
        Ok(wallet)
    }

    fn import_mnemonic_wallet(
        &self,
        words: Zeroizing<Vec<String>>,
        requested_chains: Vec<Chain>,
        wallet_type: WalletType,
        wallet_id_chain: Chain,
        bip39_passphrase: &Zeroizing<String>,
        password: &[u8],
    ) -> Result<(WalletId, WalletType, Vec<Account>), String> {
        let phrase = Zeroizing::new(words.join(" "));
        let mut chains = requested_chains.clone();
        if !chains.contains(&wallet_id_chain) {
            chains.push(wallet_id_chain);
        }

        let derived_accounts = derive_accounts_with_bitcoin_variants(&phrase, bip39_passphrase.as_str(), &chains)?;
        let wallet_id_account = derived_accounts
            .iter()
            .find(|account| account.chain == wallet_id_chain)
            .ok_or_else(|| "wallet id account derivation returned no account".to_string())?;
        let wallet_id = derive_wallet_id_from_account(wallet_id_account, wallet_type).map_err(|error| error.to_string())?;
        let accounts: Vec<Account> = derived_accounts.into_iter().filter(|account| requested_chains.contains(&account.chain)).collect();
        let keystore_id = self.keystore.keystore_id(wallet_id.id());

        self.raw_keystore.import_mnemonic(&phrase, password, Some(keystore_id.clone())).map_err(|error| error.to_string())?;
        if !bip39_passphrase.is_empty()
            && let Err(error) = self.bip39_keystore.import_private_key(bip39_passphrase.as_bytes(), password, Some(keystore_id.clone()))
        {
            let _ = self.raw_keystore.delete(&keystore_id);
            return Err(error.to_string());
        }

        Ok((wallet_id, wallet_type, accounts))
    }

    fn load_bip39_passphrase(&self, keystore_id: &str, password: &[u8]) -> Result<Option<Zeroizing<String>>, String> {
        if self.bip39_keystore.get_meta(keystore_id).map_err(|error| error.to_string())?.is_none() {
            return Ok(None);
        }
        let bytes = self.bip39_keystore.decrypt_private_key(keystore_id, password).map_err(|error| error.to_string())?;
        let text = String::from_utf8(bytes.to_vec()).map_err(|_| "stored BIP-39 passphrase is not valid UTF-8".to_string())?;
        Ok(Some(Zeroizing::new(text)))
    }

    pub fn enable_chain(&self, wallet: &Wallet, chain: Chain) -> Result<Wallet, String> {
        if is_bitcoin_address_chain(chain) {
            let existing_btc_count = wallet.accounts.iter().filter(|account| account.chain == chain).count();
            if existing_btc_count >= BitcoinAddressType::ALL.len() {
                return Ok(wallet.clone());
            }
            return self.add_missing_bitcoin_addresses_for_chain(wallet, chain).map(|(updated, _)| updated);
        }
        if chain == Chain::Polkadot {
            let existing_count = wallet.accounts.iter().filter(|account| account.chain == chain).count();
            if existing_count >= 2 || wallet.wallet_type == WalletType::PrivateKey && existing_count == 1 {
                return Ok(wallet.clone());
            }
            if wallet.wallet_type == WalletType::PrivateKey {
                return Err("private key wallets do not support deriving both Polkadot address types".to_string());
            }
            return self.add_missing_polkadot_addresses(wallet).map(|(updated, _)| updated);
        }
        if wallet.account(chain).is_some() {
            return Ok(wallet.clone());
        }
        if wallet.wallet_type != WalletType::Multicoin {
            return Err("only multicoin wallets can derive additional chains".to_string());
        }
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let derived = match self.load_bip39_passphrase(&keystore_id, &password)? {
            Some(bip39) => {
                let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
                derive_accounts_from_mnemonic_with_passphrase(&phrase, bip39.as_str(), vec![chain]).map_err(|error| error.to_string())?
            }
            None => self
                .keystore
                .add_accounts(keystore_id, password.to_vec(), vec![chain])
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(account_from_gem)
                .collect(),
        };

        let mut updated = wallet.clone();
        for account in derived {
            if !updated.accounts.iter().any(|existing| existing.chain == account.chain && existing.address == account.address) {
                updated.accounts.push(account);
            }
        }
        self.store.upsert_wallet(updated.clone(), vec![Asset::from_chain(chain)])?;
        Ok(updated)
    }

    pub fn add_missing_bitcoin_addresses_for_chain(&self, wallet: &Wallet, chain: Chain) -> Result<(Wallet, usize), String> {
        if wallet.wallet_type == WalletType::PrivateKey {
            return Err("private key wallets do not support deriving Bitcoin address types".to_string());
        }
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
        let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_else(|| Zeroizing::new(String::new()));
        let btc_accounts = derive_bitcoin_accounts_for_chain_with_passphrase(&phrase, bip39.as_str(), chain).map_err(|error| error.to_string())?;

        let mut updated = wallet.clone();
        let mut added = 0usize;
        for account in btc_accounts {
            if !updated.accounts.iter().any(|existing| existing.chain == account.chain && existing.address == account.address) {
                updated.accounts.push(account);
                added += 1;
            }
        }
        if added > 0 {
            self.store.upsert_wallet(updated.clone(), vec![Asset::from_chain(chain)])?;
        }
        Ok((updated, added))
    }

    pub fn add_missing_polkadot_addresses(&self, wallet: &Wallet) -> Result<(Wallet, usize), String> {
        self.add_missing_mnemonic_accounts(wallet, Chain::Polkadot, "private key wallets do not support deriving both Polkadot address types")
    }

    pub fn add_missing_near_default_address(&self, wallet: &Wallet) -> Result<(Wallet, usize), String> {
        if wallet.accounts.iter().any(|account| account.chain == Chain::Near && is_implicit_address(&account.address)) {
            return Ok((wallet.clone(), 0));
        }
        self.add_missing_mnemonic_accounts(wallet, Chain::Near, "private key wallets cannot re-derive default NEAR address")
    }

    fn add_missing_mnemonic_accounts(&self, wallet: &Wallet, chain: Chain, private_key_err: &str) -> Result<(Wallet, usize), String> {
        if wallet.wallet_type == WalletType::PrivateKey {
            return Err(private_key_err.to_string());
        }
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
        let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_else(|| Zeroizing::new(String::new()));
        let accounts = derive_accounts_from_mnemonic_with_passphrase(&phrase, bip39.as_str(), vec![chain]).map_err(|error| error.to_string())?;

        let mut updated = wallet.clone();
        let mut added = 0usize;
        for account in accounts {
            if !updated.accounts.iter().any(|existing| existing.chain == chain && existing.address == account.address) {
                updated.accounts.push(account);
                added += 1;
            }
        }
        if added > 0 {
            self.store.upsert_wallet(updated.clone(), vec![Asset::from_chain(chain)])?;
        }
        Ok((updated, added))
    }

    pub fn disable_chain(&self, wallet: &Wallet, chain: Chain) -> Result<Wallet, String> {
        if !wallet.accounts.iter().any(|account| account.chain != chain) {
            return Err("cannot remove the last remaining chain".to_string());
        }
        let mut updated = wallet.clone();
        updated.accounts.retain(|account| account.chain != chain);
        self.store.remove_chain_assets(&wallet.id, chain)?;
        self.store.upsert_wallet(updated.clone(), Vec::new())?;
        Ok(updated)
    }

    pub fn add_accounts(&self, wallet: &Wallet, accounts: Vec<Account>) -> Result<Wallet, String> {
        self.add_accounts_counting(wallet, accounts).map(|(updated, _)| updated)
    }

    pub fn add_accounts_counting(&self, wallet: &Wallet, accounts: Vec<Account>) -> Result<(Wallet, usize), String> {
        if accounts.is_empty() {
            return Ok((wallet.clone(), 0));
        }
        let mut updated = wallet.clone();
        let mut changed = false;
        let mut added = 0usize;
        for account in accounts {
            if let Some(existing) = updated.accounts.iter_mut().find(|item| item.chain == account.chain && item.address == account.address) {
                if existing.extended_public_key.is_none() && account.extended_public_key.is_some() {
                    existing.extended_public_key = account.extended_public_key;
                    changed = true;
                }
            } else {
                updated.accounts.push(account);
                changed = true;
                added += 1;
            }
        }
        if changed {
            self.store.upsert_wallet(updated.clone(), Vec::new())?;
        }
        Ok((updated, added))
    }

    pub fn derive_all_chain_accounts(&self, wallet: &Wallet) -> Result<Vec<Account>, String> {
        if wallet.wallet_type != WalletType::Multicoin {
            return Err("only multicoin wallets can derive all chains".to_string());
        }
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
        let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_else(|| Zeroizing::new(String::new()));
        derive_accounts_with_bitcoin_variants(&phrase, bip39.as_str(), &Chain::all())
    }

    pub fn apply_discovered_accounts(&self, wallet_id: &WalletId, discovered: Vec<Account>) -> Result<Option<Wallet>, String> {
        let Some(wallet) = self.store.wallets().into_iter().find(|item| &item.id == wallet_id) else {
            return Ok(None);
        };
        if discovered.is_empty() {
            return Ok(Some(wallet));
        }

        let mut unique_accounts: Vec<Account> = Vec::with_capacity(discovered.len());
        for account in discovered {
            if !unique_accounts.iter().any(|existing| existing.chain == account.chain && existing.address == account.address) {
                unique_accounts.push(account);
            }
        }

        let mut updated = wallet;
        updated.accounts = unique_accounts;
        self.store.replace_wallet_accounts(updated.clone())?;
        Ok(Some(updated))
    }

    pub fn remove_holding(&self, wallet: &Wallet, asset: &Asset, address: &str) -> Result<(), String> {
        if asset.id.is_native() {
            let chain_account_count = wallet.accounts.iter().filter(|account| account.chain == asset.chain()).count();
            if chain_account_count > 1 {
                let mut updated = wallet.clone();
                updated.accounts.retain(|account| !(account.chain == asset.chain() && account.address == address));
                self.store.remove_address_balances(&wallet.id, address)?;
                self.store.upsert_wallet(updated, Vec::new())?;
                return Ok(());
            }
            self.disable_chain(wallet, asset.chain()).map(|_| ())
        } else {
            self.store.remove_asset(&wallet.id, &asset.id)
        }
    }

    pub fn export_secret(&self, wallet: &Wallet, lock_password: Zeroizing<String>) -> Result<ExportedSecret, String> {
        let password = self.verify_passphrase(wallet, lock_password)?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        match wallet.wallet_type {
            WalletType::Multicoin | WalletType::Single => {
                let words = self.keystore.export_recovery_phrase(keystore_id.clone(), password.to_vec()).map_err(|error| error.to_string())?;
                let bip39_passphrase = self.load_bip39_passphrase(&keystore_id, &password)?;
                Ok(ExportedSecret {
                    secret: Zeroizing::new(words.join(" ")),
                    bip39_passphrase,
                })
            }
            WalletType::PrivateKey => {
                let chain = wallet.accounts.first().map(|account| account.chain).ok_or_else(|| "missing account chain".to_string())?;
                let key = self.keystore.export_private_key(keystore_id, chain, password.to_vec()).map_err(|error| error.to_string())?;
                Ok(ExportedSecret {
                    secret: Zeroizing::new(key),
                    bip39_passphrase: None,
                })
            }
            WalletType::View => Err("view wallets do not hold secret keys".to_string()),
        }
    }

    pub fn delete_wallet(&self, wallet: &Wallet) -> Result<(), String> {
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        self.keystore.delete(keystore_id.clone()).map_err(|error| error.to_string())?;
        let _ = self.bip39_keystore.delete(&keystore_id);
        self.store.delete_wallet(&wallet.id)?;
        if self.store.wallets().is_empty() {
            self.lock();
        }
        Ok(())
    }

    pub fn change_lock_password(&self, current: Zeroizing<String>, new_password: Zeroizing<String>) -> Result<(), String> {
        if new_password.len() < 6 {
            return Err("Lock password must be at least 6 characters".to_string());
        }
        let wallets = self.store.wallets();
        if wallets.is_empty() {
            return Err("no wallets to update".to_string());
        }
        let old_bytes = Zeroizing::new(current.as_bytes().to_vec());
        let new_bytes = Zeroizing::new(new_password.as_bytes().to_vec());

        for wallet in &wallets {
            let keystore_id = self.keystore.keystore_id(wallet.id.id());
            if !self.keystore.opens_with(keystore_id, old_bytes.to_vec()) {
                return Err("current lock password is incorrect".to_string());
            }
        }

        let mut rekeyed_main: Vec<String> = Vec::new();
        let mut rekeyed_bip39: Vec<String> = Vec::new();
        for wallet in &wallets {
            let keystore_id = self.keystore.keystore_id(wallet.id.id());
            if let Err(error) = self.raw_keystore.change_password(&keystore_id, &old_bytes, &new_bytes) {
                for done_id in rekeyed_main {
                    let _ = self.raw_keystore.change_password(&done_id, &new_bytes, &old_bytes);
                }
                for done_id in rekeyed_bip39 {
                    let _ = self.bip39_keystore.change_password(&done_id, &new_bytes, &old_bytes);
                }
                return Err(format!("failed to re-key wallet '{}': {error}", wallet.name));
            }
            rekeyed_main.push(keystore_id.clone());

            if self.bip39_keystore.get_meta(&keystore_id).map_err(|error| error.to_string())?.is_some()
                && let Err(error) = self.bip39_keystore.change_password(&keystore_id, &old_bytes, &new_bytes)
            {
                for done_id in rekeyed_main {
                    let _ = self.raw_keystore.change_password(&done_id, &new_bytes, &old_bytes);
                }
                for done_id in rekeyed_bip39 {
                    let _ = self.bip39_keystore.change_password(&done_id, &new_bytes, &old_bytes);
                }
                return Err(format!("failed to re-key BIP-39 passphrase for '{}': {error}", wallet.name));
            } else if self.bip39_keystore.get_meta(&keystore_id).ok().flatten().is_some() {
                rekeyed_bip39.push(keystore_id);
            }
        }

        let mut guard = self.session_passphrase.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = Some(new_bytes);
        Ok(())
    }

    pub fn reset_all_data(&self) -> Result<(), String> {
        for entry in self.raw_keystore.list().map_err(|error| error.to_string())?.into_iter().flatten() {
            let _ = self.raw_keystore.delete(&entry.keystore_id);
        }
        for entry in self.bip39_keystore.list().map_err(|error| error.to_string())?.into_iter().flatten() {
            let _ = self.bip39_keystore.delete(&entry.keystore_id);
        }
        self.store.clear_wallets()?;
        self.lock();
        Ok(())
    }

    pub fn sign_transaction(&self, wallet: &Wallet, chain: Chain, input: SignerInput) -> Result<Vec<String>, String> {
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock before signing".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let is_legacy_polkadot = chain == Chain::Polkadot
            && wallet
                .accounts
                .iter()
                .find(|account| account.chain == chain && account.address == input.input.sender_address)
                .is_some_and(|account| account.derivation_path != "substrate");
        let signed = if is_bitcoin_address_chain(chain) && wallet.wallet_type != WalletType::PrivateKey {
            let address_type = wallet
                .accounts
                .iter()
                .find(|account| account.chain == chain && account.address == input.input.sender_address)
                .and_then(|account| BitcoinAddressType::from_derivation_path(&account.derivation_path))
                .or_else(|| BitcoinAddressType::from_address(&input.input.sender_address))
                .unwrap_or(BitcoinAddressType::P2wpkh);
            let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
            let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_else(|| Zeroizing::new(String::new()));
            let private_key = derive_bitcoin_private_key_from_mnemonic_with_passphrase(&phrase, bip39.as_str(), address_type).map_err(|error| format!("key derivation failed: {error}"))?;
            ChainTransactionSigner::new(chain).sign_input(input, private_key).map_err(|error| format!("signing failed: {error}"))?
        } else {
            match self.load_bip39_passphrase(&keystore_id, &password)? {
                Some(bip39) if wallet.wallet_type != WalletType::PrivateKey => {
                    let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
                    let private_key = if is_legacy_polkadot {
                        derive_legacy_substrate_private_key_from_mnemonic_with_passphrase(&phrase, bip39.as_str(), chain)
                    } else {
                        derive_private_key_from_mnemonic_with_passphrase(&phrase, bip39.as_str(), chain)
                    }
                    .map_err(|error| format!("key derivation failed: {error}"))?;
                    ChainTransactionSigner::new(chain).sign_input(input, private_key).map_err(|error| format!("signing failed: {error}"))?
                }
                _ => self.keystore.sign(keystore_id, chain, input, password.to_vec()).map_err(|error| format!("signing failed: {error}"))?,
            }
        };
        Ok(signed.into_iter().map(|tx| tx.data).collect())
    }
}

fn derive_accounts_with_bitcoin_variants(phrase: &str, bip39_passphrase: &str, chains: &[Chain]) -> Result<Vec<Account>, String> {
    let derived = derive_accounts_from_mnemonic_with_passphrase(phrase, bip39_passphrase, chains.to_vec()).map_err(|error| error.to_string())?;
    if !chains.iter().copied().any(is_bitcoin_address_chain) {
        return Ok(derived);
    }
    let mut expanded = Vec::with_capacity(derived.len() + BitcoinAddressType::ALL.len());
    for account in derived {
        if is_bitcoin_address_chain(account.chain) {
            let btc_accounts = derive_bitcoin_accounts_for_chain_with_passphrase(phrase, bip39_passphrase, account.chain).map_err(|error| error.to_string())?;
            expanded.extend(btc_accounts);
        } else {
            expanded.push(account);
        }
    }
    Ok(expanded)
}

pub fn next_default_wallet_name(wallets: &[Wallet]) -> String {
    let mut n = wallets.len() + 1;
    loop {
        let candidate = format!("Wallet{n}");
        if !wallets.iter().any(|wallet| wallet.name == candidate) {
            return candidate;
        }
        n += 1;
    }
}

fn account_from_gem(account: GemKeystoreAccount) -> Account {
    Account {
        chain: account.chain,
        address: account.address,
        derivation_path: account.derivation_path,
        extended_public_key: account.public_key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("gemwallet_tui_wallet_{name}_{nanos}"))
    }

    #[test]
    fn test_create_lock_unlock_and_export_wallet() {
        let dir = temp_dir("lifecycle");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store).unwrap();
        let words = service.generate_mnemonic(12).unwrap();
        let passphrase = Zeroizing::new("hunter2-passphrase".to_string());

        let wallet = service.create_wallet("Primary".to_string(), words.clone(), Zeroizing::new(String::new()), Some(passphrase.clone())).unwrap();
        assert!(service.is_unlocked());
        assert_eq!(wallet.wallet_type, WalletType::Multicoin);
        assert_eq!(wallet.accounts.len(), DEFAULT_MULTICOIN_CHAINS.len() + BitcoinAddressType::ALL.len() - 1);

        service.lock();
        assert!(!service.is_unlocked());
        assert!(service.unlock(Zeroizing::new("wrong".to_string())).is_err());
        service.unlock(passphrase.clone()).unwrap();
        assert!(service.is_unlocked());

        let exported = service.export_secret(&wallet, passphrase.clone()).unwrap();
        assert_eq!(exported.secret.as_str(), words.join(" "));
        assert!(exported.bip39_passphrase.is_none());

        // Second wallet created while unlocked needs no password argument
        let second = service.create_wallet(String::new(), service.generate_mnemonic(12).unwrap(), Zeroizing::new(String::new()), None).unwrap();
        assert_eq!(second.name, "Wallet2");

        // Change global lock password updates all wallets atomically
        let new_pass = Zeroizing::new("new-global-pass".to_string());
        service.change_lock_password(passphrase, new_pass.clone()).unwrap();
        service.lock();
        service.unlock(new_pass).unwrap();

        // Explicit reset clears wallets and locks session
        service.reset_all_data().unwrap();
        assert!(!service.is_unlocked());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_bip39_passphrase_derives_distinct_wallet_and_persists_encrypted() {
        let dir = temp_dir("bip39");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store).unwrap();
        let words = Zeroizing::new(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<String>>(),
        );
        let lock_pw = Zeroizing::new("lockpw123".to_string());

        let wallet_plain = service
            .import_wallet(
                "Plain".to_string(),
                WalletImportKind::MulticoinPhrase {
                    words: words.clone(),
                    bip39_passphrase: Zeroizing::new(String::new()),
                },
                Some(lock_pw.clone()),
            )
            .unwrap();

        let bip39 = Zeroizing::new("TREZOR".to_string());
        let wallet_pass = service
            .import_wallet(
                "Hidden".to_string(),
                WalletImportKind::MulticoinPhrase {
                    words: words.clone(),
                    bip39_passphrase: bip39,
                },
                None,
            )
            .unwrap();

        assert_ne!(wallet_plain.id, wallet_pass.id);
        assert_ne!(wallet_plain.account(Chain::Ethereum).unwrap().address, wallet_pass.account(Chain::Ethereum).unwrap().address);

        let updated = service.enable_chain(&wallet_pass, Chain::Optimism).unwrap();
        assert!(updated.account(Chain::Optimism).is_some());

        let exported = service.export_secret(&wallet_pass, lock_pw).unwrap();
        assert_eq!(exported.secret.as_str(), words.join(" "));
        assert_eq!(exported.bip39_passphrase.unwrap().as_str(), "TREZOR");

        service.delete_wallet(&wallet_pass).unwrap();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_incremental_default_wallet_names() {
        let dir = temp_dir("names");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store).unwrap();
        let lock_pw = Zeroizing::new("lockpw123".to_string());

        let w1 = service.create_wallet(String::new(), service.generate_mnemonic(12).unwrap(), Zeroizing::new(String::new()), Some(lock_pw)).unwrap();
        let w2 = service.create_wallet(String::new(), service.generate_mnemonic(12).unwrap(), Zeroizing::new(String::new()), None).unwrap();

        assert_eq!(w1.name, "Wallet1");
        assert_eq!(w2.name, "Wallet2");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_derive_all_chains_and_apply_discovered_accounts() {
        let dir = temp_dir("discovered_chains");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store.clone()).unwrap();
        let lock_pw = Zeroizing::new("lockpw123".to_string());
        let words = service.generate_mnemonic(12).unwrap();

        let wallet = service
            .import_wallet(
                "Imported".to_string(),
                WalletImportKind::MulticoinPhrase {
                    words,
                    bip39_passphrase: Zeroizing::new(String::new()),
                },
                Some(lock_pw),
            )
            .unwrap();
        assert_eq!(wallet.accounts.len(), DEFAULT_MULTICOIN_CHAINS.len() + BitcoinAddressType::ALL.len() - 1);

        let all_accounts = service.derive_all_chain_accounts(&wallet).unwrap();
        assert_eq!(all_accounts.len(), Chain::all().len() + 1 + (BitcoinAddressType::ALL.len() - 1) * 2);

        for (chain, prefix) in [(Chain::Zetachain, "0x"), (Chain::Axelar, "axelar1"), (Chain::Kaspa, "kaspa:"), (Chain::Starknet, "0x"), (Chain::InternetComputer, "")] {
            let derived = all_accounts.iter().find(|acc| acc.chain == chain).unwrap_or_else(|| panic!("missing account for {chain:?}"));
            assert!(derived.address.starts_with(prefix), "unexpected address prefix for {chain:?}: {}", derived.address);
            assert!(gemstone::address::validate_address(&derived.address, chain), "address validation failed for {chain:?}");
        }

        let monad = all_accounts.iter().find(|acc| acc.chain == Chain::Monad).unwrap().clone();
        let solana = all_accounts.iter().find(|acc| acc.chain == Chain::Solana).unwrap().clone();

        // Empty discovery preserves existing default chains
        let fallback = service.apply_discovered_accounts(&wallet.id, Vec::new()).unwrap().unwrap();
        assert_eq!(fallback.accounts.len(), DEFAULT_MULTICOIN_CHAINS.len() + BitcoinAddressType::ALL.len() - 1);

        // Non-empty discovery replaces chain list and native assets with active chains only
        let updated = service.apply_discovered_accounts(&wallet.id, vec![solana.clone(), monad.clone()]).unwrap().unwrap();
        let chains: Vec<Chain> = updated.accounts.iter().map(|acc| acc.chain).collect();
        assert_eq!(chains, vec![Chain::Solana, Chain::Monad]);
        let stored_assets: Vec<Chain> = store.wallet_assets(&wallet.id).into_iter().map(|asset| asset.chain()).collect();
        assert_eq!(stored_assets, vec![Chain::Solana, Chain::Monad]);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_import_polkadot_phrase_derives_ed25519_and_substrate_accounts() {
        let dir = temp_dir("polkadot_address_types");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store).unwrap();
        let lock_pw = Zeroizing::new("lockpw123".to_string());
        let words = Zeroizing::new(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        );

        let wallet = service
            .import_wallet(
                "Polkadot".to_string(),
                WalletImportKind::SinglePhrase {
                    words,
                    chain: Chain::Polkadot,
                    bip39_passphrase: Zeroizing::new(String::new()),
                },
                Some(lock_pw),
            )
            .unwrap();
        let polkadot_accounts: Vec<_> = wallet.accounts.iter().filter(|account| account.chain == Chain::Polkadot).collect();

        assert_eq!(polkadot_accounts.len(), 2);
        assert_eq!(polkadot_accounts[0].derivation_path, "m/44'/354'/0'/0'/0'");
        assert_eq!(polkadot_accounts[0].address, "14E9StbjYhJiAfsNMEcq5tETq79Q6EqaGyebdziY214hNWDH");
        assert_eq!(polkadot_accounts[1].derivation_path, "substrate");
        assert_eq!(polkadot_accounts[1].address, "13KVd4f2a4S5pLp4gTTFezyXdPWx27vQ9vS6xBXJ9yWVd7xo");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_bitcoin_legacy_nested_segwit_and_taproot_derivation_and_signing() {
        use num_bigint::{BigInt, BigUint};
        use primitives::{GasPriceType, TransactionFee, TransactionInputType, TransactionLoadInput, TransactionLoadMetadata, UTXO};

        let dir = temp_dir("btc_addr_types");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store).unwrap();
        let words = Zeroizing::new(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<String>>(),
        );
        let lock_pw = Zeroizing::new("lockpw123".to_string());

        let wallet = service
            .import_wallet(
                "BTC".to_string(),
                WalletImportKind::SinglePhrase {
                    words,
                    chain: Chain::Bitcoin,
                    bip39_passphrase: Zeroizing::new(String::new()),
                },
                Some(lock_pw),
            )
            .unwrap();

        let btc_addrs: Vec<&str> = wallet.accounts.iter().filter(|a| a.chain == Chain::Bitcoin).map(|a| a.address.as_str()).collect();
        assert_eq!(
            btc_addrs,
            vec![
                "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu",
                "37VucYSaXLCAsxYyAPfbSi9eh4iEcbShgf",
                "1LqBGSKuX5yYUonjxT5qGfpUsXKYYWeabA",
                "bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr",
            ]
        );

        // Removing Taproot and calling add_missing_bitcoin_addresses restores it
        let trimmed = service.remove_holding(&wallet, &Asset::from_chain(Chain::Bitcoin), "bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr").unwrap();
        let _ = trimmed;
        let current = service.store.current_wallet().unwrap();
        assert_eq!(current.accounts.iter().filter(|a| a.chain == Chain::Bitcoin).count(), 3);
        let (restored, added) = service.add_missing_bitcoin_addresses_for_chain(&current, Chain::Bitcoin).unwrap();
        assert_eq!(added, 1);
        assert_eq!(restored.accounts.iter().filter(|a| a.chain == Chain::Bitcoin).count(), 4);

        // Every Bitcoin address type signs a transfer using its matching BIP path key
        for addr in btc_addrs {
            let input = SignerInput {
                input: TransactionLoadInput {
                    input_type: TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Bitcoin) },
                    sender_address: addr.to_string(),
                    destination_address: "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu".to_string(),
                    value: BigUint::from(10_000u64),
                    gas_price: GasPriceType::regular(BigInt::from(10)),
                    memo: None,
                    is_max_value: false,
                    metadata: TransactionLoadMetadata::Bitcoin {
                        utxos: vec![UTXO {
                            transaction_id: "0101010101010101010101010101010101010101010101010101010101010101".to_string(),
                            vout: 0,
                            value: BigUint::from(50_000u64),
                            address: addr.to_string(),
                        }],
                    },
                },
                fee: TransactionFee::new_from_fee(BigInt::from(2000), Chain::Bitcoin.as_asset_id()),
            };
            let signed = service.sign_transaction(&restored, Chain::Bitcoin, input).unwrap();
            assert_eq!(signed.len(), 1);
            assert!(!signed[0].is_empty());
        }

        let blake_wallet = service.enable_chain(&restored, Chain::BitcoinBlake2b).unwrap();
        let blake_addrs: Vec<&str> = blake_wallet.accounts.iter().filter(|a| a.chain == Chain::BitcoinBlake2b).map(|a| a.address.as_str()).collect();
        assert_eq!(blake_addrs.len(), 4);
        assert_eq!(blake_addrs[0], "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_restore_missing_polkadot_and_near_default_addresses() {
        let dir = temp_dir("restore_dot_near");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store).unwrap();
        let lock_pw = Zeroizing::new("lockpw123".to_string());
        let words = service.generate_mnemonic(12).unwrap();
        let wallet = service.create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(lock_pw)).unwrap();

        let wallet = service.enable_chain(&wallet, Chain::Polkadot).unwrap();
        let substrate_addr = wallet.accounts.iter().find(|a| a.chain == Chain::Polkadot && a.derivation_path == "substrate").unwrap().address.clone();
        service.remove_holding(&wallet, &Asset::from_chain(Chain::Polkadot), &substrate_addr).unwrap();
        let current = service.store.current_wallet().unwrap();
        assert_eq!(current.accounts.iter().filter(|a| a.chain == Chain::Polkadot).count(), 1);
        let (restored_dot, added_dot) = service.add_missing_polkadot_addresses(&current).unwrap();
        assert_eq!(added_dot, 1);
        assert_eq!(restored_dot.accounts.iter().filter(|a| a.chain == Chain::Polkadot).count(), 2);

        let wallet = service.enable_chain(&restored_dot, Chain::Near).unwrap();
        let default_near = wallet.account(Chain::Near).unwrap().address.clone();
        let (wallet, named_added) = service
            .add_accounts_counting(
                &wallet,
                vec![Account {
                    chain: Chain::Near,
                    address: "alice.near".to_string(),
                    derivation_path: "m/44'/397'/0'".to_string(),
                    extended_public_key: None,
                }],
            )
            .unwrap();
        assert_eq!(named_added, 1);
        service.remove_holding(&wallet, &Asset::from_chain(Chain::Near), &default_near).unwrap();
        let current = service.store.current_wallet().unwrap();
        assert_eq!(current.accounts.iter().filter(|a| a.chain == Chain::Near).count(), 1);
        let (restored_near, added_near) = service.add_missing_near_default_address(&current).unwrap();
        assert_eq!(added_near, 1);
        assert!(restored_near.accounts.iter().any(|a| a.chain == Chain::Near && a.address == default_near));
        assert!(restored_near.accounts.iter().any(|a| a.chain == Chain::Near && a.address == "alice.near"));

        let _ = fs::remove_dir_all(dir);
    }
}

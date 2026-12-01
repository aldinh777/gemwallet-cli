use std::sync::{Arc, Mutex, PoisonError};

use gem_keystore::Mnemonic;
use gemstone::keystore::{GemImportType, GemKeystore, GemKeystoreAccount};
use primitives::{Account, Asset, Chain, SignerInput, Wallet, WalletId, WalletSource, WalletType};
use zeroize::Zeroizing;

use crate::storage::LocalStore;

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
    MulticoinPhrase { words: Zeroizing<Vec<String>> },
    SinglePhrase { words: Zeroizing<Vec<String>>, chain: Chain },
    PrivateKey { value: Zeroizing<String>, chain: Chain },
}

pub struct WalletService {
    keystore: Arc<GemKeystore>,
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
        let keystore_dir = store.keystore_dir().to_string_lossy().to_string();
        let keystore = GemKeystore::new(keystore_dir).map_err(|error| format!("failed to open keystore: {error}"))?;
        Ok(Self {
            keystore,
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

    pub fn create_wallet(&self, name: String, words: Zeroizing<Vec<String>>, passphrase: Zeroizing<String>) -> Result<Wallet, String> {
        self.import_wallet_inner(name, WalletImportKind::MulticoinPhrase { words }, passphrase, WalletSource::Create)
    }

    pub fn import_wallet(&self, name: String, import: WalletImportKind, passphrase: Zeroizing<String>) -> Result<Wallet, String> {
        self.import_wallet_inner(name, import, passphrase, WalletSource::Import)
    }

    fn import_wallet_inner(&self, name: String, import: WalletImportKind, passphrase: Zeroizing<String>, source: WalletSource) -> Result<Wallet, String> {
        if passphrase.is_empty() {
            return Err("lock password cannot be empty".to_string());
        }
        let password = Zeroizing::new(passphrase.as_bytes().to_vec());
        let name = if name.trim().is_empty() { "Wallet".to_string() } else { name.trim().to_string() };

        let gem_import = match &import {
            WalletImportKind::MulticoinPhrase { words } => GemImportType::MulticoinPhrase {
                words: words.to_vec(),
                chains: DEFAULT_MULTICOIN_CHAINS.to_vec(),
            },
            WalletImportKind::SinglePhrase { words, chain } => GemImportType::SinglePhrase { words: words.to_vec(), chain: *chain },
            WalletImportKind::PrivateKey { value, chain } => GemImportType::PrivateKey {
                value: value.as_str().to_string(),
                chain: *chain,
            },
        };

        let stored = self.keystore.create_store(gem_import, password.to_vec()).map_err(|error| error.to_string())?;
        let wallet_id = WalletId::from_id(&stored.wallet_id).ok_or_else(|| "invalid derived wallet id".to_string())?;
        let accounts: Vec<Account> = stored.accounts.into_iter().map(account_from_gem).collect();
        let default_assets = accounts.iter().map(|account| Asset::from_chain(account.chain)).collect();

        let index = self.store.wallets().len() as i32;
        let wallet = Wallet {
            id: wallet_id,
            external_id: None,
            name,
            index,
            wallet_type: stored.wallet_type,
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

    pub fn enable_chain(&self, wallet: &Wallet, chain: Chain) -> Result<Wallet, String> {
        if wallet.account(chain).is_some() {
            return Ok(wallet.clone());
        }
        if wallet.wallet_type != WalletType::Multicoin {
            return Err("only multicoin wallets can derive additional chains".to_string());
        }
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let derived = self.keystore.add_accounts(keystore_id, password.to_vec(), vec![chain]).map_err(|error| error.to_string())?;
        let mut updated = wallet.clone();
        for item in derived {
            let account = account_from_gem(item);
            if updated.account(account.chain).is_none() {
                updated.accounts.push(account);
            }
        }
        self.store.upsert_wallet(updated.clone(), vec![Asset::from_chain(chain)])?;
        Ok(updated)
    }

    pub fn disable_chain(&self, wallet: &Wallet, chain: Chain) -> Result<Wallet, String> {
        if wallet.accounts.len() <= 1 {
            return Err("cannot remove the last remaining chain".to_string());
        }
        let mut updated = wallet.clone();
        updated.accounts.retain(|account| account.chain != chain);
        self.store.remove_chain_assets(&wallet.id, chain)?;
        self.store.upsert_wallet(updated.clone(), Vec::new())?;
        Ok(updated)
    }

    pub fn export_secret(&self, wallet: &Wallet, passphrase: Zeroizing<String>) -> Result<Zeroizing<String>, String> {
        let password = self.verify_passphrase(wallet, passphrase)?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        match wallet.wallet_type {
            WalletType::Multicoin | WalletType::Single => {
                let words = self.keystore.export_recovery_phrase(keystore_id, password.to_vec()).map_err(|error| error.to_string())?;
                Ok(Zeroizing::new(words.join(" ")))
            }
            WalletType::PrivateKey => {
                let chain = wallet.accounts.first().map(|account| account.chain).ok_or_else(|| "missing account chain".to_string())?;
                let key = self.keystore.export_private_key(keystore_id, chain, password.to_vec()).map_err(|error| error.to_string())?;
                Ok(Zeroizing::new(key))
            }
            WalletType::View => Err("view wallets do not hold secret keys".to_string()),
        }
    }

    pub fn delete_wallet(&self, wallet: &Wallet) -> Result<(), String> {
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        self.keystore.delete(keystore_id).map_err(|error| error.to_string())?;
        self.store.delete_wallet(&wallet.id)?;
        if self.store.wallets().is_empty() {
            self.lock();
        }
        Ok(())
    }

    pub fn sign_transaction(&self, wallet: &Wallet, chain: Chain, input: SignerInput) -> Result<Vec<String>, String> {
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock before signing".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let signed = self.keystore.sign(keystore_id, chain, input, password.to_vec()).map_err(|error| format!("signing failed: {error}"))?;
        Ok(signed.into_iter().map(|tx| tx.data).collect())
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

        let wallet = service.create_wallet("Primary".to_string(), words.clone(), passphrase.clone()).unwrap();
        assert!(service.is_unlocked());
        assert_eq!(wallet.wallet_type, WalletType::Multicoin);
        assert_eq!(wallet.accounts.len(), DEFAULT_MULTICOIN_CHAINS.len());

        service.lock();
        assert!(!service.is_unlocked());
        assert!(service.unlock(Zeroizing::new("wrong".to_string())).is_err());
        service.unlock(passphrase.clone()).unwrap();
        assert!(service.is_unlocked());

        let exported = service.export_secret(&wallet, passphrase).unwrap();
        assert_eq!(exported.as_str(), words.join(" "));

        let _ = fs::remove_dir_all(dir);
    }
}

use std::sync::{Arc, Mutex, PoisonError};

use gem_derivation::{
    BitcoinAddressType, MoneroDerivation, WalletContract, account_index_from_derivation_path, bitcoin_address_from_private_key_by_type, derive_account_from_private_key, derive_accounts_from_mnemonic_with_passphrase,
    derive_accounts_from_mnemonic_with_passphrase_at_index, derive_bitcoin_accounts_for_chain_with_passphrase, derive_bitcoin_accounts_for_chain_with_passphrase_at_index, derive_bitcoin_private_key_from_mnemonic_with_passphrase,
    derive_legacy_substrate_private_key_from_mnemonic_with_passphrase, derive_private_key_from_mnemonic_with_passphrase, derive_private_key_from_mnemonic_with_passphrase_for_account_path, derive_wallet_id_from_account,
    starknet_account_type, starknet_wallet_accounts, supports_legacy_substrate_derivation, supports_sibling_account_derivation, ton_wallet_accounts,
};
use gem_keystore::{FileKeystore, Keystore, Mnemonic};
use gem_near::address::is_implicit_address;
use gemstone::keystore::{GemImportType, GemKeystore, GemKeystoreAccount};
use gemstone::message::{sign_type::SignMessage, signer::MessageSigner};
use gemstone::models::transaction::GemSignedTransaction;
use gemstone::signer::ChainTransactionSigner;
use primitives::{Account, Asset, Chain, ChainType, SignerInput, Wallet, WalletId, WalletSource, WalletType};
use zeroize::Zeroizing;

use crate::message::MessageFormat;
use crate::storage::{DerivedWalletOrigin, LocalStore};
#[cfg(any(target_os = "linux", windows))]
use crate::unlock_cache::UnlockKey;

pub fn is_bitcoin_address_chain(chain: Chain) -> bool {
    matches!(chain, Chain::Bitcoin | Chain::BitcoinBlake2b)
}

pub fn can_export_account_key(wallet_type: WalletType, chain: Chain) -> bool {
    wallet_type != WalletType::View && signer::supports_private_key_import(&chain)
}

fn sibling_wallet_account_index(wallet: &Wallet) -> Option<u32> {
    wallet
        .accounts
        .iter()
        .filter_map(|account| account_index_from_derivation_path(account.chain, &account.derivation_path))
        .filter(|index| *index > 0)
        .max()
}

pub const MULTICOIN_IDENTITY_CHAIN: Chain = Chain::Ethereum;

const DEFAULT_MULTICOIN_CHAINS: &[Chain] = &[Chain::Bitcoin, Chain::Ethereum, Chain::Solana, Chain::SmartChain, Chain::Tron];

pub enum WalletImportKind {
    MulticoinPhrase {
        words: Zeroizing<Vec<String>>,
        bip39_passphrase: Zeroizing<String>,
    },
    SinglePhrase {
        contract: Option<WalletContract>,
        words: Zeroizing<Vec<String>>,
        chain: Chain,
        path: String,
        bip39_passphrase: Zeroizing<String>,
    },
    PrivateKey {
        value: Zeroizing<String>,
        chain: Chain,
    },
    MoneroPhrase {
        phrase: Zeroizing<String>,
        bip39_passphrase: Zeroizing<String>,
        derivation: MoneroDerivation,
        height: usize,
    },
    Monero {
        spend: Zeroizing<String>,
        view: Zeroizing<String>,
        height: usize,
    },
}

pub struct ExportedSecret {
    pub secret: Zeroizing<String>,
    pub bip39_passphrase: Option<Zeroizing<String>>,
}

struct Session {
    password: Zeroizing<Vec<u8>>,
    #[cfg(any(target_os = "linux", windows))]
    key: Option<UnlockKey>,
}

impl Session {
    fn local(password: Zeroizing<Vec<u8>>) -> Self {
        Self {
            password,
            #[cfg(any(target_os = "linux", windows))]
            key: None,
        }
    }

    fn active(&self) -> bool {
        #[cfg(any(target_os = "linux", windows))]
        if let Some(key) = self.key {
            return key.active();
        }
        true
    }
}

pub struct WalletService {
    #[cfg(any(target_os = "linux", windows))]
    pub remember_allowed: bool,
    keystore: Arc<GemKeystore>,
    raw_keystore: FileKeystore,
    bip39_keystore: FileKeystore,
    store: Arc<LocalStore>,
    session: Mutex<Option<Session>>,
    #[cfg(all(test, windows))]
    pub(crate) test_revocation: Option<bool>,
}

impl WalletService {
    #[cfg(any(test, feature = "testkit"))]
    pub fn new(store: Arc<LocalStore>) -> Result<Self, String> {
        Self::open(store, true)
    }

    pub fn open(store: Arc<LocalStore>, _remember_allowed: bool) -> Result<Self, String> {
        crate::rekey::recover(&store)?;
        let keystore_dir = store.keystore_dir().to_path_buf();
        let keystore = GemKeystore::new(keystore_dir.to_string_lossy().to_string()).map_err(|error| format!("failed to open keystore: {error}"))?;
        let raw_keystore = FileKeystore::open(keystore_dir).map_err(|error| format!("failed to open raw keystore: {error}"))?;
        let bip39_keystore = FileKeystore::open(store.bip39_keystore_dir().to_path_buf()).map_err(|error| format!("failed to open bip39 keystore: {error}"))?;
        let service = Self {
            #[cfg(any(target_os = "linux", windows))]
            remember_allowed: _remember_allowed,
            keystore,
            raw_keystore,
            bip39_keystore,
            store,
            session: Mutex::new(None),
            #[cfg(all(test, windows))]
            test_revocation: None,
        };
        #[cfg(any(target_os = "linux", windows))]
        if service.remember_allowed
            && service.store.has_keys()
            && let Some((key, password)) = UnlockKey::restore(service.store.keystore_dir())
            && service.check_password(&password).is_ok()
            && key.active()
        {
            *service.session() = Some(Session { password, key: Some(key) });
        }
        Ok(service)
    }

    fn session(&self) -> std::sync::MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_unlocked(&self) -> bool {
        self.session().as_ref().is_some_and(Session::active)
    }

    pub fn expired(&self) -> bool {
        self.session().as_ref().is_some_and(|session| !session.active())
    }

    pub fn clear_session(&self) {
        *self.session() = None;
    }

    pub fn lock(&self) -> bool {
        let forgotten = self.forget_unlock();
        self.clear_session();
        forgotten
    }

    fn forget_unlock(&self) -> bool {
        #[cfg(all(test, windows))]
        if let Some(result) = self.test_revocation {
            return result;
        }
        #[cfg(windows)]
        {
            UnlockKey::forget(self.store.keystore_dir())
        }
        #[cfg(target_os = "linux")]
        {
            let saved = self.session().as_ref().and_then(|session| session.key);
            saved.or_else(|| UnlockKey::find(self.store.keystore_dir())).is_none_or(UnlockKey::revoke)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        true
    }

    pub fn unlock(&self, passphrase: Zeroizing<String>) -> Result<(), String> {
        let password = Zeroizing::new(passphrase.as_bytes().to_vec());
        self.check_password(&password)?;
        *self.session() = Some(Session::local(password));
        Ok(())
    }

    #[cfg(any(target_os = "linux", windows))]
    pub fn remember_unlock(&self, passphrase: Zeroizing<String>) -> Result<bool, String> {
        let password = Zeroizing::new(passphrase.as_bytes().to_vec());
        self.check_password(&password)?;
        if !self.store.has_keys() {
            return Err("No wallet to unlock".into());
        }
        if !self.remember_allowed {
            return Err("Remote sessions cannot remember unlock".into());
        }
        let key = UnlockKey::remember(self.store.keystore_dir(), &password);
        *self.session() = Some(Session { password, key });
        Ok(key.is_some())
    }

    fn check_password(&self, password: &[u8]) -> Result<(), String> {
        if password.is_empty() {
            return Err("lock password cannot be empty".to_string());
        }
        if let Some(wallet) = self.store.wallets().into_iter().find(|w| w.wallet_type != WalletType::View) {
            let keystore_id = self.keystore.keystore_id(wallet.id.id());
            if !self.keystore.opens_with(keystore_id, password.to_vec()) {
                return Err("invalid lock password".to_string());
            }
        }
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
        self.session().as_ref().filter(|session| session.active()).map(|session| session.password.clone())
    }

    pub fn generate_mnemonic(&self, word_count: usize) -> Result<Zeroizing<Vec<String>>, gem_keystore::KeystoreError> {
        Mnemonic::generate(word_count)
    }

    pub fn watch_address(&self, name: &str, chain: Chain, address: &str) -> Result<Wallet, String> {
        if chain.requires_local_scan() {
            return Err("This chain requires scanning keys".into());
        }
        let address = gemstone::address::parse_address(address, chain).ok_or("Invalid public address for this network")?;
        let wallets = self.store.wallets();
        let id = WalletId::View(chain, address.clone());
        if wallets.iter().any(|w| w.id == id) {
            return Err("Already watching this address".into());
        }
        let wallet = Wallet {
            id,
            external_id: None,
            name: if name.trim().is_empty() { next_default_wallet_name(&wallets) } else { name.trim().into() },
            index: wallets.len() as i32,
            wallet_type: WalletType::View,
            accounts: vec![Account {
                chain,
                address,
                derivation_path: String::new(),
                extended_public_key: None,
            }],
            is_pinned: false,
            image_url: None,
            source: WalletSource::Import,
        };
        self.store.upsert_wallet(wallet.clone(), vec![Asset::from_chain(chain)])?;
        Ok(wallet)
    }

    pub fn create_wallet(&self, name: String, words: Zeroizing<Vec<String>>, bip39_passphrase: Zeroizing<String>, lock_password: Option<Zeroizing<String>>) -> Result<Wallet, String> {
        self.save_wallet(name, WalletImportKind::MulticoinPhrase { words, bip39_passphrase }, lock_password, WalletSource::Create)
    }

    pub fn import_wallet(&self, name: String, import: WalletImportKind, lock_password: Option<Zeroizing<String>>) -> Result<Wallet, String> {
        self.save_wallet(name, import, lock_password, WalletSource::Import)
    }

    fn resolve_global_password(&self, existing_wallets: &[Wallet], lock_password: Option<Zeroizing<String>>) -> Result<Zeroizing<Vec<u8>>, String> {
        let Some(first) = existing_wallets.iter().find(|w| w.wallet_type != WalletType::View) else {
            let pw = lock_password.ok_or_else(|| "lock password cannot be empty".to_string())?;
            if pw.is_empty() {
                return Err("lock password cannot be empty".to_string());
            }
            return Ok(Zeroizing::new(pw.as_bytes().to_vec()));
        };

        if let Some(active) = self.current_passphrase() {
            return Ok(active);
        }

        let pw = lock_password.ok_or_else(|| "enter your existing lock password".to_string())?;
        let candidate = self.verify_passphrase(first, pw)?;
        Ok(candidate)
    }

    pub(crate) fn save_wallet(&self, name: String, import: WalletImportKind, lock_password: Option<Zeroizing<String>>, source: WalletSource) -> Result<Wallet, String> {
        let existing_wallets = self.store.wallets();
        let password = self.resolve_global_password(&existing_wallets, lock_password)?;
        let name = if name.trim().is_empty() { next_default_wallet_name(&existing_wallets) } else { name.trim().to_string() };

        let ton_wallet_id = match &import {
            WalletImportKind::SinglePhrase {
                chain: Chain::Ton,
                contract: Some(WalletContract::Ton { version, wallet_id }),
                ..
            } if *wallet_id != version.default_wallet_id() => Some(*wallet_id),
            _ => None,
        };
        let mut monero = None;
        let (wallet_id, wallet_type, accounts) = match import {
            WalletImportKind::SinglePhrase { chain: Chain::Monero, .. } | WalletImportKind::PrivateKey { chain: Chain::Monero, .. } => return Err("Use the Monero import form and set a restore height".into()),
            WalletImportKind::MoneroPhrase {
                phrase,
                bip39_passphrase,
                derivation,
                height,
            } => {
                let key = derivation.derive_key(&phrase, &bip39_passphrase).map_err(|error| error.to_string())?;
                let address = gem_monero::mainnet_address_from_bip32_key(&key).ok_or("Invalid Monero key")?;
                let id = WalletId::Single(Chain::Monero, address);
                if existing_wallets.iter().any(|wallet| wallet.id == id) {
                    return Err("This Monero phrase wallet already exists".into());
                }
                let keystore_id = self.keystore.keystore_id(id.id());
                if self.bip39_keystore.get_meta(&keystore_id).map_err(|error| error.to_string())?.is_some() {
                    return Err("A BIP-39 passphrase already exists for this wallet".into());
                }
                let meta = match &derivation {
                    MoneroDerivation::Bip39(_) => self.raw_keystore.import_mnemonic(&phrase, &password, Some(keystore_id)),
                    MoneroDerivation::Legacy | MoneroDerivation::Polyseed => self.raw_keystore.import_monero_mnemonic(&phrase, &password, Some(keystore_id)),
                }
                .map_err(|error| error.to_string())?;
                if !meta.created {
                    return Err("A keystore already exists for this Monero wallet".into());
                }
                monero = Some((meta, height, Some(derivation), bip39_passphrase));
                (id, WalletType::Single, Vec::new())
            }
            WalletImportKind::Monero { spend, view, height } => {
                let keys = gem_monero::PrivateKeys::from_hex(&spend, &view).ok_or("Enter matching 64-digit hexadecimal Monero spend and view keys")?;
                let address = gem_monero::mainnet_address_from_bip32_key(&keys.spend).ok_or("Invalid Monero key")?;
                let id = WalletId::PrivateKey(Chain::Monero, address);
                if existing_wallets.iter().any(|wallet| wallet.id == id) {
                    return Err("This Monero key wallet already exists".into());
                }
                let keystore_id = self.keystore.keystore_id(id.id());
                let meta = self.raw_keystore.import_private_key(keys.spend.as_slice(), &password, Some(keystore_id)).map_err(|error| error.to_string())?;
                if !meta.created {
                    self.imported_monero_key(&id, &password)?;
                }
                monero = Some((meta, height, None, Zeroizing::default()));
                (id, WalletType::PrivateKey, Vec::new())
            }
            WalletImportKind::MulticoinPhrase { words, bip39_passphrase } => self.import_mnemonic_wallet(words, None, &bip39_passphrase, &password)?,
            WalletImportKind::SinglePhrase {
                words,
                chain,
                path,
                bip39_passphrase,
                contract,
            } => self.import_mnemonic_wallet(words, Some((chain, path.as_str(), contract.as_ref())), &bip39_passphrase, &password)?,
            WalletImportKind::PrivateKey { value, chain } => {
                let stored = self
                    .keystore
                    .create_store(GemImportType::PrivateKey { value: value.as_str().to_string(), chain }, password.to_vec())
                    .map_err(|error| error.to_string())?;
                let wallet_id = WalletId::from_id(&stored.wallet_id).ok_or_else(|| "invalid derived wallet id".to_string())?;
                let accounts = expand_starknet_accounts(stored.accounts.into_iter().map(account_from_gem))?;
                let accounts = if let [account] = accounts.as_slice()
                    && chain == Chain::Ton
                {
                    ton_wallet_accounts(account, None).map(Vec::from).map_err(|error| error.to_string())?
                } else {
                    accounts
                };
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

        if let Some((meta, height, derivation, passphrase)) = monero {
            if !passphrase.is_empty() {
                let result = self.bip39_keystore.import_private_key(passphrase.as_bytes(), &password, Some(meta.keystore_id.clone()));
                if !result.as_ref().is_ok_and(|saved| saved.created) {
                    self.raw_keystore.delete(&meta.keystore_id).map_err(|error| error.to_string())?;
                    return Err(result.err().map_or_else(|| "BIP-39 passphrase already exists".into(), |error| error.to_string()));
                }
            }
            if let Err(error) = self.store.insert_monero_wallet(&wallet, height, derivation) {
                if !passphrase.is_empty() {
                    self.bip39_keystore.delete(&meta.keystore_id).map_err(|cleanup| format!("{error}. Could not remove incomplete passphrase: {cleanup}"))?;
                }
                if meta.created {
                    self.raw_keystore.delete(&meta.keystore_id).map_err(|cleanup| format!("{error}. Could not remove incomplete Monero wallet: {cleanup}"))?;
                }
                return Err(error);
            }
        } else if let Some(wallet_id) = ton_wallet_id {
            self.store.insert_ton_wallet(&wallet, default_assets, wallet_id)?;
        } else {
            self.store.upsert_wallet(wallet.clone(), default_assets)?;
        }
        self.session().get_or_insert_with(|| Session::local(password));
        Ok(wallet)
    }

    pub(crate) fn custom_path_account(phrase: &str, passphrase: &str, chain: Chain, path: &str, contract: Option<&WalletContract>) -> Result<Account, String> {
        if path == "substrate" && chain.chain_type() == ChainType::Polkadot {
            let key = derive_private_key_from_mnemonic_with_passphrase(phrase, passphrase, chain).map_err(|error| error.to_string())?;
            let mut account = derive_account_from_private_key(&key, chain).map_err(|error| error.to_string())?;
            account.derivation_path = path.into();
            return Ok(account);
        }
        let account = gem_derivation::derive_account_from_mnemonic_path(phrase, passphrase, chain, path).map_err(|error| error.to_string())?;
        if matches!(chain, Chain::Starknet | Chain::Ton) {
            let contract = contract.ok_or("Select a wallet contract")?;
            return contract.account(account).map_err(|error| error.to_string());
        }
        Ok(account)
    }

    fn import_mnemonic_wallet(&self, words: Zeroizing<Vec<String>>, single: Option<(Chain, &str, Option<&WalletContract>)>, bip39_passphrase: &Zeroizing<String>, password: &[u8]) -> Result<(WalletId, WalletType, Vec<Account>), String> {
        let phrase = Zeroizing::new(words.join(" "));
        let (wallet_type, wallet_id_chain, derived_accounts) = match single {
            Some((chain, path, contract)) => {
                let accounts = if path.is_empty() && !matches!(chain, Chain::Starknet | Chain::Ton) {
                    derive_accounts_with_bitcoin_variants(&phrase, bip39_passphrase, &[chain])?
                } else {
                    vec![Self::custom_path_account(&phrase, bip39_passphrase, chain, path, contract)?]
                };
                (WalletType::Single, chain, accounts)
            }
            None => (WalletType::Multicoin, MULTICOIN_IDENTITY_CHAIN, derive_accounts_with_bitcoin_variants(&phrase, bip39_passphrase, DEFAULT_MULTICOIN_CHAINS)?),
        };
        let wallet_id_account = derived_accounts
            .iter()
            .find(|account| account.chain == wallet_id_chain)
            .ok_or_else(|| "wallet id account derivation returned no account".to_string())?;
        let wallet_id = derive_wallet_id_from_account(wallet_id_account, wallet_type).map_err(|error| error.to_string())?;
        if single.is_some_and(|(_, path, _)| !path.is_empty()) && self.store.wallets().iter().any(|wallet| wallet.id == wallet_id) {
            return Err("This address already has a Singlechain wallet".into());
        }
        let keystore_id = self.keystore.keystore_id(wallet_id.id());

        match single {
            Some((Chain::Algorand, gem_derivation::ALGORAND_NATIVE_PATH, _)) => self.raw_keystore.import_algorand_mnemonic(&phrase, password, Some(keystore_id.clone())),
            Some((Chain::Ton, gem_derivation::TON_NATIVE_PATH, _)) => self.raw_keystore.import_ton_mnemonic(&phrase, password, Some(keystore_id.clone())),
            _ => self.raw_keystore.import_mnemonic(&phrase, password, Some(keystore_id.clone())),
        }
        .map_err(|error| error.to_string())?;
        if !bip39_passphrase.is_empty()
            && let Err(error) = self.bip39_keystore.import_private_key(bip39_passphrase.as_bytes(), password, Some(keystore_id.clone()))
        {
            let _ = self.raw_keystore.delete(&keystore_id);
            return Err(error.to_string());
        }

        Ok((wallet_id, wallet_type, derived_accounts))
    }

    fn load_bip39_passphrase(&self, keystore_id: &str, password: &[u8]) -> Result<Option<Zeroizing<String>>, String> {
        if self.bip39_keystore.get_meta(keystore_id).map_err(|error| error.to_string())?.is_none() {
            return Ok(None);
        }
        let bytes = self.bip39_keystore.decrypt_private_key(keystore_id, password).map_err(|error| error.to_string())?;
        let text = String::from_utf8(bytes.to_vec()).map_err(|_| "stored BIP-39 passphrase is not valid UTF-8".to_string())?;
        Ok(Some(Zeroizing::new(text)))
    }

    fn imported_monero_key(&self, id: &WalletId, password: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
        let keystore_id = self.keystore.keystore_id(id.id());
        let spend = match id {
            WalletId::PrivateKey(Chain::Monero, _) => {
                let bytes = self.raw_keystore.decrypt_private_key(&keystore_id, password).map_err(|error| error.to_string())?;
                Zeroizing::new(bytes.as_slice().try_into().map_err(|_| "Invalid Monero key length")?)
            }
            WalletId::Single(Chain::Monero, _) => {
                let derivation = self.store.monero_derivation(id).ok_or("Missing Monero derivation")?;
                let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, password).map_err(|error| error.to_string())?;
                let passphrase = self.load_bip39_passphrase(&keystore_id, password)?.unwrap_or_default();
                derivation.derive_key(&phrase, &passphrase).map_err(|error| error.to_string())?
            }
            _ => return Err("Expected a single-chain Monero wallet".into()),
        };
        if gem_monero::mainnet_address_from_bip32_key(&spend).as_deref() != Some(id.address()) {
            return Err("Monero key does not match this wallet".into());
        }
        Ok(spend)
    }

    pub fn monero_account(&self, wallet: &Wallet) -> Result<(String, gem_monero::BlockScanner), String> {
        let password = self.current_passphrase().ok_or("Unlock your wallet to use Monero")?;
        if let WalletId::PrivateKey(Chain::Monero, address) | WalletId::Single(Chain::Monero, address) = &wallet.id {
            let spend = self.imported_monero_key(&wallet.id, &password)?;
            let scanner = gem_monero::BlockScanner::from_bip32_key(&spend, []).map_err(|_| "Invalid Monero keys")?;
            return Ok((address.clone(), scanner));
        }
        if wallet.wallet_type != WalletType::Multicoin {
            return Err("This wallet does not support Monero".into());
        }
        let id = self.keystore.keystore_id(wallet.id.id());
        let phrase = self.raw_keystore.decrypt_mnemonic(&id, &password).map_err(|error| error.to_string())?;
        let passphrase = self.load_bip39_passphrase(&id, &password)?.unwrap_or_default();
        let index = sibling_wallet_account_index(wallet).unwrap_or_default();
        let address = gem_derivation::derive_monero_address_from_mnemonic(&phrase, &passphrase, index).map_err(|error| error.to_string())?;
        let scanner = gem_derivation::monero_scanner_from_mnemonic(&phrase, &passphrase, index, []).map_err(|error| error.to_string())?;
        Ok((address, scanner))
    }

    pub fn enable_chain(&self, wallet: &Wallet, chain: Chain) -> Result<Wallet, String> {
        if chain.requires_local_scan() {
            return Err("Set a restore height to enable local scanning".into());
        }
        let account_index = sibling_wallet_account_index(wallet);
        if let Some(index) = account_index
            && wallet.account(chain).is_none()
            && !supports_sibling_account_derivation(chain)
        {
            return Err(format!("cannot derive {chain} for sibling account {index}: chain derivation is not supported"));
        }
        if is_bitcoin_address_chain(chain) {
            let existing_btc_count = wallet.accounts.iter().filter(|account| account.chain == chain).count();
            if existing_btc_count >= BitcoinAddressType::ALL.len() {
                return Ok(wallet.clone());
            }
            return self.add_missing_bitcoin_addresses_for_chain(wallet, chain).map(|(updated, _)| updated);
        }
        if chain == Chain::Ton {
            return self.add_missing_ton_addresses(wallet).map(|(wallet, _)| wallet);
        }
        if chain == Chain::Starknet && wallet.account(chain).is_some() && wallet.wallet_type != WalletType::View {
            return self.add_missing_starknet_addresses(wallet).map(|(wallet, _)| wallet);
        }
        if supports_legacy_substrate_derivation(chain) {
            let existing_count = wallet.accounts.iter().filter(|account| account.chain == chain).count();
            if existing_count >= 2 || wallet.wallet_type == WalletType::PrivateKey && existing_count == 1 {
                return Ok(wallet.clone());
            }
            return self.add_missing_substrate_addresses(wallet, chain).map(|(updated, _)| updated);
        }
        if wallet.account(chain).is_some() {
            return Ok(wallet.clone());
        }
        if wallet.wallet_type != WalletType::Multicoin {
            return Err("only Multichain wallets can derive additional chains".to_string());
        }
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let derived = if let Some(index) = account_index {
            let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
            let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_else(|| Zeroizing::new(String::new()));
            derive_accounts_from_mnemonic_with_passphrase_at_index(&phrase, bip39.as_str(), vec![chain], index).map_err(|error| error.to_string())?
        } else {
            match self.load_bip39_passphrase(&keystore_id, &password)? {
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
            }
        };

        let mut updated = wallet.clone();
        for account in expand_starknet_accounts(derived)? {
            if !updated.accounts.iter().any(|existing| existing.chain == account.chain && existing.address == account.address) {
                updated.accounts.push(account);
            }
        }
        self.store.upsert_wallet(updated.clone(), vec![Asset::from_chain(chain)])?;
        Ok(updated)
    }

    pub fn add_missing_bitcoin_addresses_for_chain(&self, wallet: &Wallet, chain: Chain) -> Result<(Wallet, usize), String> {
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let btc_accounts = if wallet.wallet_type == WalletType::PrivateKey {
            if !is_bitcoin_address_chain(chain) || wallet.id.chain() != Some(chain) {
                return Err("This wallet cannot derive Bitcoin addresses".into());
            }
            let key = self.raw_keystore.decrypt_private_key(&keystore_id, &password).map_err(|error| error.to_string())?;
            let imported = gem_derivation::ImportedPrivateKeyAccount::from_bytes(key, chain).map_err(|error| error.to_string())?;
            if derive_wallet_id_from_account(&imported.account, WalletType::PrivateKey).map_err(|error| error.to_string())? != wallet.id {
                return Err("Bitcoin key does not match this wallet".into());
            }
            imported.accounts()
        } else {
            let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
            let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_default();
            match sibling_wallet_account_index(wallet) {
                Some(index) => derive_bitcoin_accounts_for_chain_with_passphrase_at_index(&phrase, bip39.as_str(), chain, index),
                None => derive_bitcoin_accounts_for_chain_with_passphrase(&phrase, bip39.as_str(), chain),
            }
        }
        .map_err(|error| error.to_string())?;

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

    pub fn derive_ton_accounts(&self, wallet: &Wallet) -> Result<Vec<Account>, String> {
        if wallet.id.chain().is_some_and(|chain| chain != Chain::Ton) || wallet.wallet_type == WalletType::View || sibling_wallet_account_index(wallet).is_some() {
            return Err("This wallet cannot derive TON addresses".to_string());
        }
        if let Some(account) = wallet.account(Chain::Ton).filter(|account| account.extended_public_key.is_some()) {
            return ton_wallet_accounts(account, self.store.ton_wallet_id(&wallet.id, &account.address)).map(Vec::from).map_err(|error| error.to_string());
        }
        let password = self.current_passphrase().ok_or("Unlock the wallet to derive TON addresses")?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        if wallet.wallet_type == WalletType::PrivateKey {
            let key = self.raw_keystore.decrypt_private_key(&keystore_id, &password).map_err(|error| error.to_string())?;
            let account = derive_account_from_private_key(&key, Chain::Ton).map_err(|error| error.to_string())?;
            return ton_wallet_accounts(&account, None).map(Vec::from).map_err(|error| error.to_string());
        }
        let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
        let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_default();
        derive_accounts_from_mnemonic_with_passphrase(&phrase, bip39.as_str(), vec![Chain::Ton]).map_err(|error| error.to_string())
    }

    pub fn add_missing_ton_addresses(&self, wallet: &Wallet) -> Result<(Wallet, usize), String> {
        let accounts = self.derive_ton_accounts(wallet)?;
        self.add_accounts_counting(wallet, accounts)
    }

    pub fn add_missing_starknet_addresses(&self, wallet: &Wallet) -> Result<(Wallet, usize), String> {
        let account = wallet.account(Chain::Starknet).ok_or("Wallet has no Starknet account")?;
        let password = self.current_passphrase().ok_or("Wallet is locked; unlock first")?;
        let key = self.account_key(wallet, account, &password)?;
        let derived = derive_account_from_private_key(&key, Chain::Starknet).map_err(|error| error.to_string())?;
        let source = Account {
            extended_public_key: derived.extended_public_key,
            ..account.clone()
        };
        let accounts = starknet_wallet_accounts(&source).map_err(|error| error.to_string())?;
        self.add_accounts_counting(wallet, Vec::from(accounts))
    }

    pub fn add_missing_substrate_addresses(&self, wallet: &Wallet, chain: Chain) -> Result<(Wallet, usize), String> {
        if !supports_legacy_substrate_derivation(chain) {
            return Err(format!("Legacy address derivation is unavailable for {chain}"));
        }
        if wallet.id.chain().is_some_and(|wallet_chain| wallet_chain != chain) {
            return Err("only Multichain wallets can derive additional chains".to_string());
        }
        self.add_missing_mnemonic_accounts(wallet, chain, &format!("private key wallets do not support deriving both {} address types", Asset::from_chain(chain).name))
    }

    pub fn add_missing_near_default_address(&self, wallet: &Wallet) -> Result<(Wallet, usize), String> {
        if wallet.accounts.iter().any(|account| account.chain == Chain::Near && is_implicit_address(&account.address)) {
            return Ok((wallet.clone(), 0));
        }
        self.add_missing_mnemonic_accounts(wallet, Chain::Near, "private key wallets cannot re-derive the Legacy NEAR address")
    }

    fn add_missing_mnemonic_accounts(&self, wallet: &Wallet, chain: Chain, private_key_err: &str) -> Result<(Wallet, usize), String> {
        if wallet.wallet_type == WalletType::PrivateKey {
            return Err(private_key_err.to_string());
        }
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
        let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_else(|| Zeroizing::new(String::new()));
        let accounts = match sibling_wallet_account_index(wallet) {
            Some(index) if supports_sibling_account_derivation(chain) => derive_accounts_from_mnemonic_with_passphrase_at_index(&phrase, bip39.as_str(), vec![chain], index),
            Some(index) => return Err(format!("cannot derive {chain} for sibling account {index}: chain derivation is not supported")),
            None => derive_accounts_from_mnemonic_with_passphrase(&phrase, bip39.as_str(), vec![chain]),
        }
        .map_err(|error| error.to_string())?;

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
            let added_chains = updated.accounts.iter().filter(|account| wallet.account(account.chain).is_none()).map(|account| Asset::from_chain(account.chain)).collect();
            self.store.upsert_wallet(updated.clone(), added_chains)?;
        }
        Ok((updated, added))
    }

    pub fn next_sibling_name(&self, source: &Wallet) -> String {
        let wallets = self.store.wallets();
        let last_index = wallets
            .iter()
            .filter_map(|wallet| self.store.derived_wallet_origin(&wallet.id))
            .filter(|origin| origin.source_wallet_id == source.id)
            .map(|origin| origin.account_index)
            .chain(sibling_wallet_account_index(source))
            .max()
            .unwrap_or_default();
        let base = source
            .name
            .rsplit_once('-')
            .filter(|(base, suffix)| !base.is_empty() && suffix.parse::<u32>().is_ok())
            .map_or(source.name.as_str(), |(base, _)| base);
        let mut index = u64::from(last_index) + 1;
        loop {
            let name = format!("{base}-{index}");
            if !wallets.iter().any(|wallet| wallet.name == name) {
                return name;
            }
            index += 1;
        }
    }

    pub fn create_sibling_wallet(&self, wallet: &Wallet, name: &str) -> Result<(Wallet, u32, Vec<Chain>), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Wallet name cannot be empty".into());
        }
        if !matches!(wallet.wallet_type, WalletType::Multicoin | WalletType::Single) {
            return Err("only mnemonic wallets can derive sibling accounts".to_string());
        }
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let existing_wallets = self.store.wallets();
        let chains = wallet
            .accounts
            .iter()
            .map(|account| account.chain)
            .filter(|chain| supports_sibling_account_derivation(*chain))
            .fold(Vec::new(), |mut chains, chain| {
                if !chains.contains(&chain) {
                    chains.push(chain);
                }
                chains
            });
        if chains.is_empty() {
            return Err("no enabled chains support sibling account derivation".to_string());
        }

        let mut highest_index = None;
        for account in wallet.accounts.iter().filter(|account| chains.contains(&account.chain)) {
            let account_index = account_index_from_derivation_path(account.chain, &account.derivation_path).ok_or_else(|| format!("invalid account derivation path for {}", account.chain))?;
            highest_index = Some(highest_index.map_or(account_index, |highest: u32| highest.max(account_index)));
        }
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
        let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_else(|| Zeroizing::new(String::new()));
        let identity_chain = match &wallet.id {
            WalletId::Multicoin(_) => MULTICOIN_IDENTITY_CHAIN,
            WalletId::Single(chain, _) => *chain,
            _ => return Err("wallet identity is not mnemonic-backed".to_string()),
        };
        let mut sibling_indices = Vec::new();
        for existing in existing_wallets.iter().filter(|existing| existing.wallet_type == wallet.wallet_type && existing.id != wallet.id) {
            for account in &existing.accounts {
                if let Some(index) = account_index_from_derivation_path(account.chain, &account.derivation_path)
                    && !sibling_indices.contains(&index)
                {
                    sibling_indices.push(index);
                }
            }
        }
        let minimum_sibling_index = highest_index.unwrap_or(0);
        for index in sibling_indices.into_iter().filter(|index| *index > minimum_sibling_index) {
            let candidate_id = derive_sibling_wallet_id(&phrase, bip39.as_str(), wallet.wallet_type, identity_chain, index)?;
            let legacy_candidate_id = derive_legacy_sibling_wallet_id(&phrase, bip39.as_str(), wallet.wallet_type, identity_chain, index)?;
            if existing_wallets.iter().any(|existing| existing.id == candidate_id || existing.id == legacy_candidate_id) {
                highest_index = Some(highest_index.map_or(index, |highest: u32| highest.max(index)));
            }
        }
        let account_index = highest_index.unwrap_or(0).checked_add(1).ok_or_else(|| "account derivation index is exhausted".to_string())?;
        let accounts = derive_accounts_with_bitcoin_variants_at_index(&phrase, bip39.as_str(), &chains, account_index)?;
        let wallet_id = derive_sibling_wallet_id(&phrase, bip39.as_str(), wallet.wallet_type, identity_chain, account_index)?;
        if existing_wallets.iter().any(|existing| existing.id == wallet_id) {
            return Err(format!("derived wallet account {account_index} already exists; select the latest sibling wallet to continue"));
        }

        let keystore_id = self.keystore.keystore_id(wallet_id.id());
        self.raw_keystore.import_mnemonic(&phrase, &password, Some(keystore_id.clone())).map_err(|error| error.to_string())?;
        if !bip39.is_empty()
            && let Err(error) = self.bip39_keystore.import_private_key(bip39.as_bytes(), &password, Some(keystore_id.clone()))
        {
            let _ = self.raw_keystore.delete(&keystore_id);
            return Err(error.to_string());
        }

        let default_assets = accounts.iter().map(|account| Asset::from_chain(account.chain)).collect();
        let new_wallet = Wallet {
            id: wallet_id,
            external_id: None,
            name: name.to_owned(),
            index: existing_wallets.len() as i32,
            wallet_type: wallet.wallet_type,
            accounts,
            is_pinned: false,
            image_url: None,
            source: wallet.source.clone(),
        };
        let origin = DerivedWalletOrigin {
            source_wallet_id: wallet.id.clone(),
            source_wallet_name: wallet.name.clone(),
            account_index,
        };
        if let Err(error) = self.store.upsert_derived_wallet(new_wallet.clone(), default_assets, origin) {
            let _ = self.raw_keystore.delete(&keystore_id);
            let _ = self.bip39_keystore.delete(&keystore_id);
            return Err(error);
        }
        Ok((new_wallet, account_index, chains))
    }

    pub fn single_chain_candidates(&self, wallet: &Wallet) -> Result<Vec<Account>, String> {
        let WalletId::Single(chain, address) = &wallet.id else {
            return Err("Expected a single-chain phrase wallet".into());
        };
        let selected = wallet.accounts.iter().find(|account| account.chain == *chain && account.address == *address).ok_or("Missing selected account")?;
        let mut candidates = match chain {
            Chain::Ton => ton_wallet_accounts(selected, self.store.ton_wallet_id(&wallet.id, address)).map(Vec::from).map_err(|error| error.to_string())?,
            Chain::Starknet => starknet_wallet_accounts(selected).map(Vec::from).map_err(|error| error.to_string())?,
            _ => self.derive_scan_accounts(wallet, &[*chain], None)?,
        };
        candidates.retain(|account| account.address != *address);
        candidates.insert(0, selected.clone());
        Ok(candidates)
    }

    pub fn derive_all_chain_accounts(&self, wallet: &Wallet) -> Result<Vec<Account>, String> {
        if wallet.wallet_type != WalletType::Multicoin {
            return Err("only Multichain wallets can derive all chains".to_string());
        }
        let index = sibling_wallet_account_index(wallet);
        let mut chains = Chain::address_based();
        if index.is_some() {
            chains.retain(|chain| supports_sibling_account_derivation(*chain));
        }
        self.derive_scan_accounts(wallet, &chains, index)
    }

    fn derive_scan_accounts(&self, wallet: &Wallet, chains: &[Chain], index: Option<u32>) -> Result<Vec<Account>, String> {
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock first".to_string())?;
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
        let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_else(|| Zeroizing::new(String::new()));
        match index {
            Some(index) => derive_accounts_with_bitcoin_variants_at_index(&phrase, &bip39, chains, index),
            None => derive_accounts_with_bitcoin_variants(&phrase, &bip39, chains),
        }
    }

    pub fn apply_discovered_accounts(&self, wallet_id: &WalletId, discovered: Vec<Account>) -> Result<Option<Wallet>, String> {
        let Some(wallet) = self.store.wallets().into_iter().find(|item| &item.id == wallet_id) else {
            return Ok(None);
        };
        if discovered.is_empty() {
            return Ok(Some(wallet));
        }

        let mut unique_accounts = if wallet.wallet_type == WalletType::Single || wallet.source == WalletSource::Create || sibling_wallet_account_index(&wallet).is_some() {
            wallet.accounts.clone()
        } else {
            Vec::with_capacity(discovered.len())
        };
        for account in discovered {
            if let Some(existing) = unique_accounts.iter_mut().find(|existing| existing.chain == account.chain && existing.address == account.address) {
                if account.chain == Chain::Starknet && existing.extended_public_key.is_none() {
                    existing.extended_public_key = account.extended_public_key;
                }
            } else {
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
                let secret = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
                let bip39_passphrase = self.load_bip39_passphrase(&keystore_id, &password)?;
                Ok(ExportedSecret { secret, bip39_passphrase })
            }
            WalletType::PrivateKey => {
                let chain = wallet.id.chain().filter(|chain| !chain.requires_local_scan()).ok_or("Missing private-key wallet chain")?;
                let key = self.keystore.export_private_key(keystore_id, chain, password.to_vec()).map_err(|error| error.to_string())?;
                Ok(ExportedSecret {
                    secret: Zeroizing::new(key),
                    bip39_passphrase: None,
                })
            }
            WalletType::View => Err("view wallets do not hold secret keys".to_string()),
        }
    }

    pub fn export_account_key(&self, wallet: &Wallet, account: &Account, password: Zeroizing<String>) -> Result<ExportedSecret, String> {
        if !can_export_account_key(wallet.wallet_type, account.chain) {
            return Err("Private-key export is unavailable for this network".into());
        }
        let password = self.verify_passphrase(wallet, password)?;
        let key = self.account_key(wallet, account, &password)?;
        let secret = signer::encode_private_key(&account.chain, &key).map_err(|_| "Could not encode the private key for this network")?;
        Ok(ExportedSecret {
            secret: Zeroizing::new(secret),
            bip39_passphrase: None,
        })
    }

    pub fn export_monero_keys(&self, wallet: &Wallet, address: &str, lock_password: Zeroizing<String>) -> Result<ExportedSecret, String> {
        let wallet = self.store.wallets().into_iter().find(|current| current.id == wallet.id).ok_or("Wallet no longer exists")?;
        if self.store.enabled_monero_address(&wallet.id).as_deref() != Some(address) {
            return Err("The selected Monero account is no longer enabled for this wallet".into());
        }
        let password = self.verify_passphrase(&wallet, lock_password)?;
        let keys = match &wallet.id {
            WalletId::PrivateKey(Chain::Monero, _) | WalletId::Single(Chain::Monero, _) => {
                let spend = self.imported_monero_key(&wallet.id, &password)?;
                gem_monero::private_keys_for_address(&spend, address).ok_or("Could not verify the selected Monero account keys")?
            }
            WalletId::Multicoin(_) => {
                let keystore_id = self.keystore.keystore_id(wallet.id.id());
                let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, &password).map_err(|error| error.to_string())?;
                let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_default();
                let index = sibling_wallet_account_index(&wallet).unwrap_or_default();
                gem_derivation::derive_monero_private_keys(&phrase, &bip39, index, address).map_err(|_| "Could not verify the selected Monero account keys")?
            }
            _ => return Err("This wallet does not support Monero".into()),
        };
        let spend = Zeroizing::new(primitives::hex::encode(keys.spend.as_slice()));
        let view = Zeroizing::new(primitives::hex::encode(keys.view.as_slice()));
        Ok(ExportedSecret {
            secret: Zeroizing::new(format!("{}:{}", spend.as_str(), view.as_str())),
            bip39_passphrase: None,
        })
    }

    pub fn sign_text(&self, wallet: &Wallet, account: &Account, message: &str) -> Result<String, String> {
        let format = MessageFormat::for_chain(account.chain).ok_or("Message signing is unavailable for this network")?;
        let password = self.current_passphrase().ok_or("Unlock the wallet before signing")?;
        let key = self.account_key(wallet, account, &password)?;
        format.sign(message, &key)
    }

    fn account_key(&self, wallet: &Wallet, account: &Account, password: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        let current = self.store.wallets().into_iter().find(|item| item.id == wallet.id).ok_or("Wallet no longer exists")?;
        if !current.accounts.iter().any(|item| item == account) {
            return Err("Account no longer belongs to this wallet".into());
        }
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        let chain = account.chain;
        let key = match current.wallet_type {
            WalletType::View => return Err("Watch-only wallets have no private keys".into()),
            WalletType::PrivateKey => self.raw_keystore.decrypt_private_key(&keystore_id, password).map_err(|error| error.to_string())?,
            WalletType::Single | WalletType::Multicoin => {
                let phrase = self.raw_keystore.decrypt_mnemonic(&keystore_id, password).map_err(|error| error.to_string())?;
                let bip39 = self.load_bip39_passphrase(&keystore_id, password)?.unwrap_or_default();
                if current.wallet_type == WalletType::Single && account.derivation_path != "substrate" {
                    gem_derivation::derive_private_key_from_mnemonic_path(&phrase, &bip39, chain, &account.derivation_path)
                } else if supports_sibling_account_derivation(chain) {
                    derive_private_key_from_mnemonic_with_passphrase_for_account_path(&phrase, bip39.as_str(), chain, &account.derivation_path)
                } else if supports_legacy_substrate_derivation(chain) && account.derivation_path != "substrate" {
                    derive_legacy_substrate_private_key_from_mnemonic_with_passphrase(&phrase, bip39.as_str(), chain)
                } else {
                    derive_private_key_from_mnemonic_with_passphrase(&phrase, bip39.as_str(), chain)
                }
                .map_err(|_| "Could not derive the selected account key")?
            }
        };
        let derived_address = if is_bitcoin_address_chain(chain) {
            let address_type = BitcoinAddressType::from_address(&account.address).ok_or("Could not verify the selected Bitcoin address type")?;
            bitcoin_address_from_private_key_by_type(&key, address_type)
        } else if matches!(chain, Chain::Ton | Chain::Starknet) {
            let mut derived = derive_account_from_private_key(&key, chain).map_err(|_| "Could not derive the selected account key")?;
            derived.address.clone_from(&account.address);
            let matches = if chain == Chain::Ton {
                gem_derivation::ton_wallet_version(&derived, self.store.ton_wallet_id(&current.id, &account.address)).is_some()
            } else {
                starknet_account_type(&derived).is_some()
            };
            if !matches {
                return Err("The derived key does not match the selected account".into());
            }
            return Ok(key);
        } else {
            derive_account_from_private_key(&key, chain).map(|derived| derived.address)
        }
        .map_err(|_| "Could not verify the selected account key")?;
        let matches = match chain.chain_type() {
            ChainType::Ethereum => account.address.eq_ignore_ascii_case(&derived_address),
            ChainType::Near if !is_implicit_address(&account.address) => {
                let public_key = gem_near::address::address_to_public_key(&derived_address).ok();
                public_key.is_some() && account.extended_public_key.as_deref() == public_key.as_deref()
            }
            _ => account.address == derived_address,
        };
        if !matches {
            return Err("The derived key does not match the selected account".into());
        }
        Ok(key)
    }

    pub fn delete_wallet(&self, wallet: &Wallet) -> Result<(), String> {
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        if wallet.wallet_type != WalletType::View {
            self.keystore.delete(keystore_id.clone()).map_err(|error| error.to_string())?;
            self.bip39_keystore.delete(&keystore_id).map_err(|e| e.to_string())?;
        }
        self.store.delete_wallet(&wallet.id)?;
        if !self.store.has_keys() && !self.lock() {
            return Err("Wallet deleted but the saved unlock could not be revoked".into());
        }
        Ok(())
    }

    pub fn change_lock_password(&self, current: Zeroizing<String>, new_password: Zeroizing<String>) -> Result<(), String> {
        if new_password.len() < 6 {
            return Err("Lock password must be at least 6 characters".to_string());
        }
        let ids: Vec<_> = self.store.wallets().into_iter().filter(|w| w.wallet_type != WalletType::View).map(|w| self.keystore.keystore_id(w.id.id())).collect();
        if ids.is_empty() {
            return Err("no wallets to update".into());
        }
        let old_bytes = Zeroizing::new(current.as_bytes().to_vec());
        let new_bytes = Zeroizing::new(new_password.as_bytes().to_vec());
        if ids.iter().any(|id| !self.keystore.opens_with(id.clone(), old_bytes.to_vec())) {
            return Err("current lock password is incorrect".into());
        }
        if !self.forget_unlock() {
            return Err("Could not revoke the saved unlock".into());
        }
        crate::rekey::change(&self.store, &ids, &old_bytes, &new_bytes)?;
        *self.session() = Some(Session::local(new_bytes));
        Ok(())
    }

    pub fn reset_all_data(&self) -> Result<(), String> {
        let mut entries = Vec::new();
        for vault in [&self.raw_keystore, &self.bip39_keystore] {
            for entry in vault.list().map_err(|e| e.to_string())? {
                let meta = entry.map_err(|e| format!("Cannot reset unreadable keystore entry: {}", e.entry))?;
                entries.push((vault, meta.keystore_id));
            }
        }
        if !self.lock() {
            return Err("Could not revoke saved unlock. Reset cancelled".into());
        }
        for (vault, id) in entries {
            vault.delete(&id).map_err(|e| format!("Reset incomplete: {e}"))?;
        }
        self.store.clear_wallets()?;
        Ok(())
    }

    pub fn sign_transaction(&self, wallet: &Wallet, chain: Chain, input: SignerInput) -> Result<Vec<String>, String> {
        Ok(self.sign_transaction_records(wallet, chain, input)?.into_iter().map(|transaction| transaction.data).collect())
    }

    pub(crate) fn sign_swap_permit(&self, wallet: &Wallet, account: &Account, message: SignMessage) -> Result<Vec<u8>, String> {
        if account.chain != message.chain {
            return Err("Permit network does not match the signing account".into());
        }
        let password = self.current_passphrase().ok_or("Unlock the wallet before signing")?;
        let key = self.account_key(wallet, account, &password)?;
        let signature = MessageSigner::new(message).sign(key).map_err(|error| error.to_string())?;
        primitives::hex::decode_hex(&signature).map_err(|error| error.to_string())
    }

    pub(crate) fn sign_transaction_records(&self, wallet: &Wallet, chain: Chain, mut input: SignerInput) -> Result<Vec<GemSignedTransaction>, String> {
        let password = self.current_passphrase().ok_or_else(|| "wallet is locked; unlock before signing".to_string())?;
        if wallet.wallet_type == WalletType::View {
            return Err("Watch-only wallets cannot sign".into());
        }
        if self.store.exclude_frozen(chain, &input.input.sender_address, &mut input.input.metadata)? {
            return Err("A transaction input was frozen. Review the transaction again.".into());
        }
        if wallet.wallet_type == WalletType::Single {
            let account = wallet
                .accounts
                .iter()
                .find(|account| account.chain == chain && account.address == input.input.sender_address)
                .ok_or_else(|| format!("no wallet account matches sender address on {chain}"))?;
            let key = self.account_key(wallet, account, &password)?;
            let signer = if chain == Chain::Ton {
                ChainTransactionSigner::ton(self.store.ton_wallet_id(&wallet.id, &account.address))
            } else {
                ChainTransactionSigner::new(chain)
            };
            return signer.sign_input(input, key).map_err(|error| format!("signing failed: {error}"));
        }
        let keystore_id = self.keystore.keystore_id(wallet.id.id());
        if wallet.wallet_type == WalletType::Multicoin && supports_sibling_account_derivation(chain) {
            let account = wallet
                .accounts
                .iter()
                .find(|account| account.chain == chain && account.address == input.input.sender_address)
                .ok_or_else(|| format!("no wallet account matches sender address on {chain}"))?;
            let bip39 = self.load_bip39_passphrase(&keystore_id, &password)?.unwrap_or_else(|| Zeroizing::new(String::new()));
            let signed = self
                .keystore
                .sign_with_account_path(keystore_id, chain, &account.derivation_path, input, password.to_vec(), bip39)
                .map_err(|error| format!("signing failed: {error}"))?;
            return Ok(signed);
        }
        let is_legacy_substrate = supports_legacy_substrate_derivation(chain)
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
                    let private_key = if is_legacy_substrate {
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
        Ok(signed)
    }
}

fn derive_accounts_with_bitcoin_variants(phrase: &str, bip39_passphrase: &str, chains: &[Chain]) -> Result<Vec<Account>, String> {
    let derived = derive_accounts_from_mnemonic_with_passphrase(phrase, bip39_passphrase, chains.to_vec()).map_err(|error| error.to_string())?;
    expand_starknet_accounts(expand_bitcoin_address_types(phrase, bip39_passphrase, derived, 0)?)
}

fn derive_accounts_with_bitcoin_variants_at_index(phrase: &str, bip39_passphrase: &str, chains: &[Chain], account_index: u32) -> Result<Vec<Account>, String> {
    let derived = derive_accounts_from_mnemonic_with_passphrase_at_index(phrase, bip39_passphrase, chains.to_vec(), account_index).map_err(|error| error.to_string())?;
    expand_starknet_accounts(expand_bitcoin_address_types(phrase, bip39_passphrase, derived, account_index)?)
}

fn expand_starknet_accounts(accounts: impl IntoIterator<Item = Account>) -> Result<Vec<Account>, String> {
    let mut expanded = Vec::new();
    for account in accounts {
        if account.chain == Chain::Starknet {
            expanded.extend(starknet_wallet_accounts(&account).map_err(|error| error.to_string())?);
        } else {
            expanded.push(account);
        }
    }
    Ok(expanded)
}

fn expand_bitcoin_address_types(phrase: &str, bip39_passphrase: &str, derived: Vec<Account>, account_index: u32) -> Result<Vec<Account>, String> {
    if !derived.iter().any(|account| is_bitcoin_address_chain(account.chain)) {
        return Ok(derived);
    }
    let mut expanded = Vec::with_capacity(derived.len() + BitcoinAddressType::ALL.len());
    for account in derived {
        if is_bitcoin_address_chain(account.chain) {
            let btc_accounts = derive_bitcoin_accounts_for_chain_with_passphrase_at_index(phrase, bip39_passphrase, account.chain, account_index).map_err(|error| error.to_string())?;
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
        let candidate = format!("#{n}");
        if !wallets.iter().any(|wallet| wallet.name == candidate) {
            return candidate;
        }
        n += 1;
    }
}

fn derive_sibling_wallet_id(phrase: &str, bip39_passphrase: &str, wallet_type: WalletType, identity_chain: Chain, account_index: u32) -> Result<WalletId, String> {
    let account = derive_accounts_from_mnemonic_with_passphrase_at_index(phrase, bip39_passphrase, vec![identity_chain], account_index)
        .map_err(|error| error.to_string())?
        .into_iter()
        .next()
        .ok_or_else(|| format!("failed to derive wallet identity account for {identity_chain}"))?;
    derive_wallet_id_from_account(&account, wallet_type).map_err(|error| error.to_string())
}

fn derive_legacy_sibling_wallet_id(phrase: &str, bip39_passphrase: &str, wallet_type: WalletType, identity_chain: Chain, account_index: u32) -> Result<WalletId, String> {
    let path = gem_derivation::default_derivation_path(identity_chain);
    let mut components: Vec<String> = path.split('/').map(str::to_string).collect();
    let account = components.get_mut(3).ok_or_else(|| format!("invalid account derivation path for {identity_chain}"))?;
    if !account.ends_with('\'') {
        return Err(format!("invalid account derivation path for {identity_chain}"));
    }
    *account = format!("{account_index}'");
    let path = components.join("/");
    let private_key = derive_private_key_from_mnemonic_with_passphrase_for_account_path(phrase, bip39_passphrase, identity_chain, &path).map_err(|error| error.to_string())?;
    let account = derive_account_from_private_key(&private_key, identity_chain).map_err(|error| error.to_string())?;
    derive_wallet_id_from_account(&account, wallet_type).map_err(|error| error.to_string())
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
    fn rekey_recovers_interrupted_publish_and_reset_rejects_bad_files() {
        let dir = temp_dir("recover_rekey");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store.clone()).unwrap();
        #[cfg(windows)]
        let service = WalletService { test_revocation: Some(true), ..service };
        let old = Zeroizing::new("old-test".to_string());
        let new = Zeroizing::new("new-test".to_string());
        let wallet = service.create_wallet("test".into(), service.generate_mnemonic(12).unwrap(), Zeroizing::new("extra".into()), Some(old.clone())).unwrap();
        let id = service.keystore.keystore_id(wallet.id.id());
        let file = format!("{id}.json");
        let extra = store.bip39_keystore_dir().join(&file);
        let encrypted = fs::read(&extra).unwrap();
        fs::write(&extra, b"broken").unwrap();
        assert!(service.change_lock_password(old.clone(), new.clone()).is_err());
        assert!(service.raw_keystore.verify(&id, old.as_bytes()).is_ok());
        assert!(service.reset_all_data().is_err());
        assert!(store.has_keys());
        fs::write(&extra, &encrypted).unwrap();
        service.change_lock_password(old.clone(), new.clone()).unwrap();
        let staged = dir.join(".rekey.pending/passphrases");
        fs::create_dir_all(&staged).unwrap();
        fs::rename(&extra, staged.join(&file)).unwrap();
        fs::write(&extra, encrypted).unwrap();
        drop(service);
        let recovered = WalletService::new(store).unwrap();
        assert!(!staged.exists());
        assert!(recovered.unlock(old).is_err());
        assert!(recovered.export_secret(&wallet, new).unwrap().bip39_passphrase.is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn test_create_lock_unlock_and_export_wallet() {
        let dir = temp_dir("lifecycle");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store).unwrap();
        #[cfg(windows)]
        let service = WalletService { test_revocation: Some(true), ..service };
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
        assert_eq!(second.name, "#2");

        // Change global lock password updates all wallets atomically
        let new_pass = Zeroizing::new("new-global-pass".to_string());
        #[cfg(windows)]
        let service = {
            let mut service = WalletService { test_revocation: Some(false), ..service };
            assert!(service.change_lock_password(passphrase.clone(), new_pass.clone()).is_err());
            assert!(service.reset_all_data().is_err());
            assert!(service.store.has_keys());
            service.test_revocation = Some(true);
            service
        };
        service.change_lock_password(passphrase, new_pass.clone()).unwrap();
        service.lock();
        service.unlock(new_pass).unwrap();

        // Explicit reset clears wallets and locks session
        service.reset_all_data().unwrap();
        assert!(!service.is_unlocked());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_create_sibling_wallet_derives_supported_chains_only() {
        let dir = temp_dir("sibling-account");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store.clone()).unwrap();
        let words = service.generate_mnemonic(12).unwrap();
        let phrase = words.join(" ");
        let wallet = service.create_wallet("Sibling".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("lockpw123".to_string()))).unwrap();

        let (sibling, account_index, derived_chains) = service.create_sibling_wallet(&wallet, &service.next_sibling_name(&wallet)).unwrap();
        assert_eq!(account_index, 1);
        assert_eq!(sibling.name, "Sibling-1");
        assert_ne!(sibling.id, wallet.id);
        assert!(derived_chains.contains(&Chain::Ethereum));
        assert!(derived_chains.contains(&Chain::Solana));
        assert_eq!(sibling.accounts.len(), wallet.accounts.iter().filter(|account| derived_chains.contains(&account.chain)).count());
        assert!(
            sibling
                .accounts
                .iter()
                .filter(|account| derived_chains.contains(&account.chain))
                .any(|account| account_index_from_derivation_path(account.chain, &account.derivation_path) == Some(1))
        );
        assert!(store.wallets().iter().any(|stored| stored.id == wallet.id));
        assert!(store.wallets().iter().any(|stored| stored.id == sibling.id && stored.name == sibling.name));
        assert_eq!(store.current_wallet().unwrap().id, sibling.id);
        let origin = store.derived_wallet_origin(&sibling.id).unwrap();
        assert_eq!(origin.source_wallet_id, wallet.id);
        assert_eq!(origin.source_wallet_name, wallet.name);
        assert_eq!(origin.account_index, 1);
        let reopened_store = LocalStore::open(Some(dir.clone())).unwrap();
        assert_eq!(reopened_store.derived_wallet_origin(&sibling.id).unwrap().account_index, 1);

        let with_added_chain = service.enable_chain(&sibling, Chain::Monad).unwrap();
        let monad_account = with_added_chain.account(Chain::Monad).unwrap();
        assert_eq!(monad_account.derivation_path, "m/44'/60'/0'/0/1");
        let expected = derive_accounts_from_mnemonic_with_passphrase_at_index(&phrase, "", vec![Chain::Monad], 1).unwrap();
        assert_eq!(monad_account.address, expected[0].address);

        let (next_sibling, next_index, _) = service.create_sibling_wallet(&wallet, &service.next_sibling_name(&wallet)).unwrap();
        assert_eq!(next_index, 2);
        assert_eq!(next_sibling.name, "Sibling-2");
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
    fn test_create_sibling_wallet_skips_existing_legacy_evm_sibling() {
        let dir = temp_dir("legacy-sibling-account");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store.clone()).unwrap();
        let words = service.generate_mnemonic(12).unwrap();
        let phrase = words.join(" ");
        let wallet = service.create_wallet("Sibling".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("lockpw123".to_string()))).unwrap();
        let private_key = derive_private_key_from_mnemonic_with_passphrase_for_account_path(&phrase, "", Chain::Ethereum, "m/44'/60'/1'/0/0").unwrap();
        let mut account = derive_account_from_private_key(&private_key, Chain::Ethereum).unwrap();
        account.derivation_path = "m/44'/60'/1'/0/0".to_string();
        let legacy_id = derive_wallet_id_from_account(&account, WalletType::Multicoin).unwrap();
        store
            .upsert_wallet(
                Wallet {
                    id: legacy_id,
                    external_id: None,
                    name: "Sibling-1".to_string(),
                    index: 1,
                    wallet_type: WalletType::Multicoin,
                    accounts: vec![account],
                    is_pinned: false,
                    image_url: None,
                    source: wallet.source.clone(),
                },
                Vec::new(),
            )
            .unwrap();

        let (_, account_index, _) = service.create_sibling_wallet(&wallet, &service.next_sibling_name(&wallet)).unwrap();
        assert_eq!(account_index, 2);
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

        assert_eq!(w1.name, "#1");
        assert_eq!(w2.name, "#2");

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
        assert_eq!(all_accounts.len(), Chain::address_based().len() + 3 + (BitcoinAddressType::ALL.len() - 1) * 2 + 3);

        for (chain, prefix) in [(Chain::Axelar, "axelar1"), (Chain::Kaspa, "kaspa:"), (Chain::Starknet, "0x"), (Chain::InternetComputer, "")] {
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

        let starknet: Vec<_> = all_accounts.into_iter().filter(|account| account.chain == Chain::Starknet).collect();
        let found = vec![starknet[3].clone()];
        let updated = service.apply_discovered_accounts(&wallet.id, found.clone()).unwrap().unwrap();
        assert_eq!(updated.accounts, found);
        assert_eq!(store.wallets()[0].accounts, found);
        assert_eq!(store.wallet_assets(&wallet.id), vec![Asset::from_chain(Chain::Starknet)]);
        let (expanded, added) = service.add_missing_starknet_addresses(&updated).unwrap();
        assert_eq!(added, 3);
        assert!(starknet.iter().all(|account| expanded.accounts.contains(account)));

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
                    contract: None,
                    path: String::new(),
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
    fn test_custom_substrate_path_signs_after_reopening() {
        use primitives::{TransactionFee, TransactionInputType, TransactionLoadInput};
        let dir = temp_dir("substrate_path");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store).unwrap();
        let chain = Chain::Kusama;
        let path = "//account/7";
        let lock = Zeroizing::new("lockpw123".to_string());
        let words = service.generate_mnemonic(12).unwrap();
        let wallet = service
            .import_wallet(
                "Custom".into(),
                WalletImportKind::SinglePhrase {
                    contract: None,
                    words,
                    chain,
                    path: path.into(),
                    bip39_passphrase: Zeroizing::new("additional".into()),
                },
                Some(lock.clone()),
            )
            .unwrap();
        drop(service);
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store.clone()).unwrap();
        service.unlock(lock).unwrap();
        let restored = store.wallets().pop().unwrap();
        assert_eq!(restored.id, wallet.id);
        assert_eq!(restored.accounts.len(), 1);
        let account = &restored.accounts[0];
        assert_eq!(account.derivation_path, path);
        let input = TransactionLoadInput {
            input_type: TransactionInputType::Transfer { asset: Asset::from_chain(chain) },
            sender_address: account.address.clone(),
            destination_address: account.address.clone(),
            ..TransactionLoadInput::mock_polkadot()
        };
        let signed = service.sign_transaction(&restored, chain, SignerInput::new(input, TransactionFee::new_from_fee(10.into(), chain.as_asset_id()))).unwrap();
        assert_eq!(signed.len(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_import_kusama_phrase_keeps_substrate_wallet_id_and_signs_from_both_addresses() {
        use primitives::{TransactionFee, TransactionInputType, TransactionLoadInput};

        let dir = temp_dir("kusama_address_types");
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let service = WalletService::new(store).unwrap();
        let words = service.generate_mnemonic(12).unwrap();
        let chain = Chain::Kusama;
        let passphrase = Zeroizing::new("kusama test passphrase".to_string());
        let phrase = Zeroizing::new(words.join(" "));
        let substrate_key = derive_private_key_from_mnemonic_with_passphrase(&phrase, &passphrase, chain).unwrap();
        let substrate = derive_account_from_private_key(&substrate_key, chain).unwrap();
        let wallet = service
            .import_wallet(
                "Kusama".to_string(),
                WalletImportKind::SinglePhrase {
                    contract: None,
                    words,
                    chain,
                    path: String::new(),
                    bip39_passphrase: passphrase,
                },
                Some(Zeroizing::new("lockpw123".to_string())),
            )
            .unwrap();
        assert_eq!(wallet.id, derive_wallet_id_from_account(&substrate, WalletType::Single).unwrap());
        assert_eq!(wallet.accounts.len(), 2);
        assert_eq!(wallet.accounts[0].address, substrate.address);
        assert_eq!(wallet.accounts[0].derivation_path, "substrate");
        assert_eq!(wallet.accounts[1].derivation_path, "m/44'/434'/0'/0'/0'");

        let password = service.current_passphrase().unwrap();
        for account in &wallet.accounts {
            let key = service.account_key(&wallet, account, &password).unwrap();
            assert_eq!(derive_account_from_private_key(&key, chain).unwrap().address, account.address);
            let input = TransactionLoadInput {
                input_type: TransactionInputType::Transfer { asset: Asset::from_chain(chain) },
                sender_address: account.address.clone(),
                destination_address: substrate.address.clone(),
                ..TransactionLoadInput::mock_polkadot()
            };
            let signed = service.sign_transaction(&wallet, chain, SignerInput::new(input, TransactionFee::new_from_fee(10.into(), chain.as_asset_id()))).unwrap();
            assert_eq!(signed.len(), 1);
        }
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
                    contract: None,
                    path: String::new(),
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
        service.remove_holding(&wallet, &Asset::from_chain(Chain::Bitcoin), "bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr").unwrap();
        let current = service.store.current_wallet().unwrap();
        assert_eq!(current.accounts.iter().filter(|a| a.chain == Chain::Bitcoin).count(), 3);
        let (restored, added) = service.add_missing_bitcoin_addresses_for_chain(&current, Chain::Bitcoin).unwrap();
        assert_eq!(added, 1);
        assert_eq!(restored.accounts.iter().filter(|a| a.chain == Chain::Bitcoin).count(), 4);

        let check_signing = |wallet: &Wallet, addr: &str| {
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
                        payments: vec![],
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
            let outputs = input.input.metadata.get_utxos().unwrap().into_iter().map(|utxo| chain_traits::AccountOutput { utxo, pending: false }).collect::<Vec<_>>();
            let coin = primitives::AssetBalance::new(Chain::Bitcoin.as_asset_id(), 50_000u64.into());
            service.store.toggle_frozen(&wallet.id, addr, coin.clone(), &outputs, 0).unwrap();
            assert_eq!(service.sign_transaction(wallet, Chain::Bitcoin, input.clone()).unwrap_err(), "No unfrozen outputs available");
            service.store.toggle_frozen(&wallet.id, addr, coin, &outputs, 0).unwrap();
            let signed = service.sign_transaction(wallet, Chain::Bitcoin, input).unwrap();
            assert_eq!(signed.len(), 1);
            assert!(!signed[0].is_empty());
        };
        for addr in btc_addrs {
            check_signing(&restored, addr);
        }

        let (sibling, sibling_index, _) = service.create_sibling_wallet(&restored, &service.next_sibling_name(&restored)).unwrap();
        assert_eq!(sibling_index, 1);
        let sibling_address = sibling.accounts.iter().find(|account| account.chain == Chain::Bitcoin && account.derivation_path == "m/84'/0'/0'/0/1").unwrap().address.clone();
        let input = SignerInput {
            input: TransactionLoadInput {
                input_type: TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Bitcoin) },
                sender_address: sibling_address.clone(),
                destination_address: "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu".to_string(),
                value: BigUint::from(10_000u64),
                gas_price: GasPriceType::regular(BigInt::from(10)),
                memo: None,
                is_max_value: false,
                metadata: TransactionLoadMetadata::Bitcoin {
                    payments: vec![],
                    utxos: vec![UTXO {
                        transaction_id: "0101010101010101010101010101010101010101010101010101010101010101".to_string(),
                        vout: 0,
                        value: BigUint::from(50_000u64),
                        address: sibling_address,
                    }],
                },
            },
            fee: TransactionFee::new_from_fee(BigInt::from(2000), Chain::Bitcoin.as_asset_id()),
        };
        assert!(!service.sign_transaction(&sibling, Chain::Bitcoin, input).unwrap()[0].is_empty());

        let blake_wallet = service.enable_chain(&restored, Chain::BitcoinBlake2b).unwrap();
        let blake_addrs: Vec<&str> = blake_wallet.accounts.iter().filter(|a| a.chain == Chain::BitcoinBlake2b).map(|a| a.address.as_str()).collect();
        assert_eq!(blake_addrs.len(), 4);
        assert_eq!(blake_addrs[0], "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");
        let sibling_blake = service.enable_chain(&sibling, Chain::BitcoinBlake2b).unwrap();
        let sibling_blake_account = sibling_blake.account(Chain::BitcoinBlake2b).unwrap();
        assert_eq!(sibling_blake_account.derivation_path, "m/84'/0'/0'/0/1");
        assert_ne!(sibling_blake_account.address, blake_addrs[0]);

        let key = service.export_account_key(&restored, &restored.accounts[0], Zeroizing::new("lockpw123".into())).unwrap();
        let imported = service.import_wallet("Imported".into(), WalletImportKind::PrivateKey { value: key.secret, chain: Chain::Bitcoin }, None).unwrap();
        let removed = &imported.accounts[0].address;
        service.remove_holding(&imported, &Asset::from_chain(Chain::Bitcoin), removed).unwrap();
        let current = service.store.current_wallet().unwrap();
        let (recovered, added) = service.add_missing_bitcoin_addresses_for_chain(&current, Chain::Bitcoin).unwrap();
        assert_eq!(added, 1);
        assert!(recovered.accounts.iter().any(|account| account.address == *removed));
        for account in &recovered.accounts {
            check_signing(&recovered, &account.address);
        }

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
        let (restored_dot, added_dot) = service.add_missing_substrate_addresses(&current, Chain::Polkadot).unwrap();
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

use std::collections::HashSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gemstone::{address::parse_address, config::chain::is_memo_supported, services::contact::rules};
use payment::PaymentURLDecoder;
use primitives::{Chain, ContactAddress, ContactData, DateTime, Payment, Transaction, TransactionType, WalletId};

#[derive(Clone)]
pub struct ContactRecipient {
    pub chain: Chain,
    pub address: String,
    pub memo: String,
}

impl ContactRecipient {
    pub fn from_transaction(transaction: &Transaction, wallet_addresses: &[&str]) -> Option<Self> {
        if transaction.transaction_type != TransactionType::Transfer {
            return None;
        }
        let chain = transaction.asset_id.chain;
        let wallet: HashSet<_> = wallet_addresses.iter().filter_map(|address| parse_address(address, chain)).collect();
        let parties = |address: &str, utxos: Option<&[primitives::TransactionUtxoInput]>| -> Option<HashSet<String>> {
            if let Some(utxos) = utxos.filter(|utxos| chain.is_utxo() && !utxos.is_empty()) {
                utxos.iter().map(|utxo| parse_address(&utxo.address, chain)).collect()
            } else {
                Some(HashSet::from([parse_address(address, chain)?]))
            }
        };
        let senders = parties(&transaction.from, transaction.utxo_inputs.as_deref())?;
        let recipients = parties(&transaction.to, transaction.utxo_outputs.as_deref())?;
        let (address, memo) = if senders.is_subset(&wallet) && recipients.difference(&wallet).count() == 1 {
            (recipients.difference(&wallet).next()?.clone(), transaction.memo.as_deref())
        } else if senders.is_disjoint(&wallet) && !recipients.is_disjoint(&wallet) && senders.len() == 1 {
            (senders.into_iter().next()?, None)
        } else {
            return None;
        };
        Some(Self {
            chain,
            address,
            memo: memo.filter(|_| is_memo_supported(chain)).unwrap_or_default().to_string(),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecipientNetwork {
    Chain(Chain),
    Monero,
}

impl RecipientNetwork {
    pub fn parse_address(self, address: &str) -> Option<String> {
        let address = address.trim();
        match self {
            Self::Chain(chain) => parse_address(address, chain),
            Self::Monero => gem_monero::rpc::transfer::validate_recipient(address).then(|| address.to_string()),
        }
    }
}

#[derive(Debug, Clone)]
pub enum RecipientSource {
    Contact(String),
    Wallet(WalletId),
}

impl RecipientSource {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Contact(_) => "Contact",
            Self::Wallet(_) => "Wallet",
        }
    }
}

pub struct RecipientChoice {
    pub source: RecipientSource,
    pub name: String,
    pub address: String,
    pub memo: Option<String>,
}

pub fn contact_addresses(contacts: &[ContactData]) -> impl Iterator<Item = (&ContactData, &ContactAddress)> {
    contacts.iter().flat_map(|contact| contact.addresses.iter().map(move |address| (contact, address)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ContactField {
    Name,
    Description,
    Network,
    Address,
    Memo,
    Save,
}

impl ContactField {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Description => "Description",
            Self::Network => "Network",
            Self::Address => "Address",
            Self::Memo => "Memo / Tag",
            Self::Save => "Save",
        }
    }
}

pub struct ContactEditor {
    existing: Option<ContactData>,
    replacing_id: Option<String>,
    pub name: String,
    pub description: String,
    pub recipient: ContactRecipient,
    pub field: ContactField,
    pub error: Option<String>,
}

impl ContactEditor {
    pub fn new(existing: Option<ContactData>, address: Option<&ContactAddress>, recipient: Option<ContactRecipient>) -> Self {
        let field = match (existing.is_some(), address.is_some(), recipient.is_some()) {
            (true, false, false) => ContactField::Network,
            (true, false, true) => ContactField::Save,
            _ => ContactField::Name,
        };
        let recipient = recipient.unwrap_or_else(|| ContactRecipient {
            chain: address.map_or(Chain::Ethereum, |address| address.chain),
            address: address.map(|address| address.address.clone()).unwrap_or_default(),
            memo: address.and_then(|address| address.memo.clone()).unwrap_or_default(),
        });
        Self {
            name: existing.as_ref().map(|data| data.contact.name.clone()).unwrap_or_default(),
            description: existing.as_ref().and_then(|data| data.contact.description.clone()).unwrap_or_default(),
            existing,
            replacing_id: address.map(|address| address.id.clone()),
            recipient,
            field,
            error: None,
        }
    }

    pub fn fields(&self) -> impl Iterator<Item = ContactField> + '_ {
        [ContactField::Name, ContactField::Description, ContactField::Network, ContactField::Address, ContactField::Memo, ContactField::Save]
            .into_iter()
            .filter(|field| *field != ContactField::Memo || is_memo_supported(self.recipient.chain))
    }

    fn input(&mut self) -> Option<&mut String> {
        if self.field == ContactField::Address {
            self.recipient.memo.clear();
        }
        match self.field {
            ContactField::Name => Some(&mut self.name),
            ContactField::Description => Some(&mut self.description),
            ContactField::Address => Some(&mut self.recipient.address),
            ContactField::Memo => Some(&mut self.recipient.memo),
            ContactField::Network | ContactField::Save => None,
        }
    }

    pub fn paste(&mut self, text: &str) {
        let address_field = self.field == ContactField::Address;
        if address_field && let Ok(Payment::Request { request }) = PaymentURLDecoder::decode(text.trim()) {
            let scanned = rules::scanned_address(text, Some(&request));
            let chain = rules::chain_for(&scanned, self.recipient.chain);
            if chain != self.recipient.chain || scanned.address != self.recipient.address {
                self.recipient.memo.clear();
            }
            self.recipient.chain = chain;
            self.recipient.address = scanned.address;
            if let Some(memo) = scanned.memo.filter(|_| is_memo_supported(chain)) {
                self.recipient.memo = memo;
            }
            self.error = None;
        } else if let Some(input) = self.input() {
            input.push_str(if address_field { text.trim() } else { text });
            self.error = None;
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Tab | KeyCode::Down | KeyCode::Enter | KeyCode::BackTab | KeyCode::Up => {
                let fields: Vec<_> = self.fields().collect();
                let current = fields.iter().position(|field| *field == self.field).unwrap_or_default();
                let step = if matches!(key.code, KeyCode::BackTab | KeyCode::Up) { fields.len() - 1 } else { 1 };
                self.field = fields[(current + step) % fields.len()];
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if self.field == ContactField::Network => {
                let chains = Chain::all();
                let current = chains.iter().position(|chain| *chain == self.recipient.chain).unwrap_or_default();
                let step = if key.code == KeyCode::Left { chains.len() - 1 } else { 1 };
                self.recipient.chain = chains[(current + step) % chains.len()];
                self.recipient.memo.clear();
                self.error = None;
            }
            KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => {
                if let Some(input) = self.input() {
                    input.clear();
                    self.error = None;
                }
            }
            KeyCode::Backspace => {
                if let Some(input) = self.input() {
                    input.pop();
                    self.error = None;
                }
            }
            KeyCode::Char(ch) if !ch.is_control() && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT) => {
                if let Some(input) = self.input() {
                    input.push(ch);
                    self.error = None;
                }
            }
            _ => {}
        }
    }

    pub fn contact(&self) -> Result<ContactData, String> {
        if !rules::can_save_contact(&self.name, false) {
            return Err("Enter a contact name".into());
        }
        let chain = self.recipient.chain;
        let address = parse_address(&self.recipient.address, chain).ok_or_else(|| format!("Invalid {chain} address"))?;
        let memo = self.recipient.memo.trim();
        if [&self.name[..], &self.description[..], memo].iter().any(|text| text.chars().any(char::is_control)) {
            return Err("Contact fields must be single-line text".into());
        }
        let existing = self.existing.as_ref().map(|data| &data.contact);
        let id = existing.map(|contact| contact.id.clone()).unwrap_or_else(gem_uuid::v4);
        let contact = rules::contact(existing, id.clone(), self.name.clone(), self.description.clone(), None, DateTime::now());
        let address = rules::contact_address(id, chain, address, Some(memo.to_string()));
        let addresses = self.existing.as_ref().map(|data| data.addresses.clone()).unwrap_or_default();
        if addresses.iter().any(|saved| saved.id == address.id && self.replacing_id.as_ref() != Some(&saved.id) && saved.memo != address.memo) {
            return Err("This address already has a different memo. Edit the saved address or use a separate contact.".into());
        }
        let addresses = rules::upsert_address(addresses, address, self.replacing_id.clone());
        Ok(ContactData { contact, addresses })
    }
}

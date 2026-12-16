use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gemstone::{
    address::parse_address,
    config::chain::is_memo_supported,
    services::{chain::rules::chain_matches_query, contact::rules},
};
use payment::PaymentURLDecoder;
use primitives::{Chain, ContactAddress, ContactData, DateTime, Payment, WalletId};

#[derive(Clone)]
pub struct ContactRecipient {
    pub chain: Chain,
    pub address: String,
    pub memo: String,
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

pub struct NetworkSearch {
    pub query: String,
    pub selected: usize,
}

impl NetworkSearch {
    pub fn matches(&self) -> impl Iterator<Item = Chain> + '_ {
        Chain::all().into_iter().filter(|chain| chain_matches_query(*chain, &self.query))
    }
}

pub struct ContactEditor {
    existing: Option<ContactData>,
    replacing_id: Option<String>,
    pub name: String,
    pub description: String,
    pub recipient: ContactRecipient,
    pub field: ContactField,
    pub network_search: Option<NetworkSearch>,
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
            network_search: None,
            error: None,
        }
    }

    pub fn fields(&self) -> impl Iterator<Item = ContactField> + '_ {
        [ContactField::Name, ContactField::Description, ContactField::Network, ContactField::Address, ContactField::Memo, ContactField::Save]
            .into_iter()
            .filter(|field| *field != ContactField::Memo || is_memo_supported(self.recipient.chain))
    }

    fn select_network(&mut self, chain: Chain) {
        if self.recipient.chain != chain {
            self.recipient.chain = chain;
            self.recipient.memo.clear();
        }
        self.error = None;
    }

    fn input(&mut self) -> Option<&mut String> {
        if let Some(search) = &mut self.network_search {
            search.selected = 0;
            return Some(&mut search.query);
        }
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
        match (&mut self.network_search, key.code) {
            (Some(_), KeyCode::Esc) => self.network_search = None,
            (Some(search), KeyCode::Up) => search.selected = search.selected.saturating_sub(1),
            (Some(search), KeyCode::Down) => {
                let count = search.matches().count();
                search.selected = (search.selected + 1).min(count.saturating_sub(1));
            }
            (Some(search), KeyCode::Enter) => {
                let selected = search.matches().nth(search.selected);
                if let Some(chain) = selected {
                    self.select_network(chain);
                    self.network_search = None;
                    self.field = ContactField::Address;
                }
            }
            (None, KeyCode::Enter | KeyCode::Char('/' | ' ') | KeyCode::Left | KeyCode::Right) if self.field == ContactField::Network => {
                let chains = Chain::all();
                let current = chains.iter().position(|chain| *chain == self.recipient.chain).unwrap_or_default();
                if matches!(key.code, KeyCode::Enter | KeyCode::Char('/')) {
                    self.network_search = Some(NetworkSearch { query: String::new(), selected: current });
                } else {
                    let step = if key.code == KeyCode::Left { chains.len() - 1 } else { 1 };
                    self.select_network(chains[(current + step) % chains.len()]);
                }
            }
            (None, KeyCode::Down | KeyCode::Enter | KeyCode::Up) => {
                let fields: Vec<_> = self.fields().collect();
                let current = fields.iter().position(|field| *field == self.field).unwrap_or_default();
                let step = if key.code == KeyCode::Up { fields.len() - 1 } else { 1 };
                self.field = fields[(current + step) % fields.len()];
            }
            (_, KeyCode::Char('u')) if key.modifiers == KeyModifiers::CONTROL => {
                if let Some(input) = self.input() {
                    input.clear();
                    self.error = None;
                }
            }
            (_, KeyCode::Backspace) => {
                if let Some(input) = self.input() {
                    input.pop();
                    self.error = None;
                }
            }
            (_, KeyCode::Char(ch)) if !ch.is_control() && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT) => {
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

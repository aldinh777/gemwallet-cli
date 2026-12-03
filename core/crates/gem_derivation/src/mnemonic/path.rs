pub(super) const HARDENED_OFFSET: u32 = 1 << 31;

#[derive(Clone, Copy)]
pub(super) struct DerivationPathComponent {
    pub(super) index: u32,
    pub(super) hardened: bool,
}

pub(super) fn parse_derivation_path(path: &str) -> Option<Vec<DerivationPathComponent>> {
    let mut parts = path.split('/');
    if parts.next() != Some("m") {
        return None;
    }

    let mut components = Vec::new();
    for part in parts {
        if part.is_empty() {
            return None;
        }
        let (raw_index, hardened) = if let Some(raw_index) = part.strip_suffix('\'') {
            (raw_index, true)
        } else if let Some(raw_index) = part.strip_suffix('h') {
            (raw_index, true)
        } else {
            (part, false)
        };
        let index = raw_index.parse::<u32>().ok()?;
        if index >= HARDENED_OFFSET {
            return None;
        }
        components.push(DerivationPathComponent { index, hardened });
    }
    Some(components)
}

pub(super) fn account_index(path: &str) -> Option<u32> {
    let components = parse_derivation_path(path)?;
    let account = components.get(2)?;
    account.hardened.then_some(account.index)
}

pub(super) fn address_index(path: &str) -> Option<u32> {
    let components = parse_derivation_path(path)?;
    let address = components.last()?;
    (!address.hardened).then_some(address.index)
}

pub(super) fn with_account_index(path: &str, account_index: u32) -> Option<String> {
    if account_index >= HARDENED_OFFSET {
        return None;
    }
    let mut components = parse_derivation_path(path)?;
    let account = components.get_mut(2)?;
    if !account.hardened {
        return None;
    }
    account.index = account_index;

    let mut indexed_path = String::from("m");
    for component in components {
        indexed_path.push('/');
        indexed_path.push_str(&component.index.to_string());
        if component.hardened {
            indexed_path.push('\'');
        }
    }
    Some(indexed_path)
}

pub(super) fn with_address_index(path: &str, address_index: u32) -> Option<String> {
    if address_index >= HARDENED_OFFSET {
        return None;
    }
    let mut components = parse_derivation_path(path)?;
    let address = components.last_mut()?;
    if address.hardened {
        return None;
    }
    address.index = address_index;

    let mut indexed_path = String::from("m");
    for component in components {
        indexed_path.push('/');
        indexed_path.push_str(&component.index.to_string());
        if component.hardened {
            indexed_path.push('\'');
        }
    }
    Some(indexed_path)
}

pub(super) fn component_number(component: DerivationPathComponent) -> u32 {
    if component.hardened { component.index | HARDENED_OFFSET } else { component.index }
}

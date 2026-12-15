use gem_hash::blake2::blake2b_256;
use schnorrkel::{
    ExpansionMode,
    derive::{ChainCode, Derivation},
};
use zeroize::Zeroizing;

use crate::AccountDerivationError;

// Substrate encodes numeric junctions as little-endian u64 and names as SCALE strings.
// A chain code is padded to 32 bytes, or hashed when the encoding exceeds 32 bytes.
fn chain_code(name: &str) -> ChainCode {
    let mut code = [0; 32];
    if let Ok(index) = name.parse::<u64>() {
        code[..8].copy_from_slice(&index.to_le_bytes());
    } else {
        let mut encoded = Vec::with_capacity(name.len() + 2);
        if name.len() < 64 {
            encoded.push((name.len() as u8) << 2);
        } else {
            encoded.extend_from_slice(&(((name.len() as u16) << 2) | 1).to_le_bytes());
        }
        encoded.extend_from_slice(name.as_bytes());
        if encoded.len() > code.len() {
            code = blake2b_256(&encoded);
        } else {
            code[..encoded.len()].copy_from_slice(&encoded);
        }
    }
    ChainCode(code)
}

pub(super) fn derive(entropy: &[u8], passphrase: &str, mut path: &str) -> Result<Zeroizing<Vec<u8>>, AccountDerivationError> {
    let root = substrate_bip39::mini_secret_from_entropy(entropy, passphrase).map_err(|_| AccountDerivationError::invalid_input("invalid Substrate mnemonic entropy"))?;
    let mut secret = root.expand(ExpansionMode::Ed25519);
    while !path.is_empty() {
        let hard = path.starts_with("//");
        let rest = path.strip_prefix(if hard { "//" } else { "/" }).ok_or_else(|| AccountDerivationError::invalid_input("expected /soft or //hard junction"))?;
        let split = rest.find('/').unwrap_or(rest.len());
        let (name, remaining) = rest.split_at(split);
        if name.is_empty() {
            return Err(AccountDerivationError::invalid_input("empty Substrate junction"));
        }
        let code = chain_code(name);
        secret = if hard {
            secret.hard_derive_mini_secret_key(Some(code), []).0.expand(ExpansionMode::Ed25519)
        } else {
            secret.derived_key_simple(code, []).0
        };
        path = remaining;
    }
    // A soft child cannot be represented by a mini-secret seed.
    let mut key = Zeroizing::new(Vec::with_capacity(65));
    key.push(1);
    key.extend_from_slice(Zeroizing::new(secret.to_bytes()).as_ref());
    Ok(key)
}

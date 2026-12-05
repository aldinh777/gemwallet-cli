use ed25519_dalek::{Signature, VerifyingKey};
use gem_encoding::{decode_base58, decode_base64, encode_base64};
use gem_evm::message::eip191_hash_message;
use gem_hash::sha2::{hash160, sha256};
use gem_near::address::NearAddress;
use gem_solana::signer::SolanaChainSigner;
use gem_stellar::address::StellarAddress;
use gem_xrp::address::XrpAddress;
use primitives::{Address, Chain, ChainSigner, ChainType, hex};
use secp256k1::{
    Message, SECP256K1,
    ecdsa::{RecoverableSignature, RecoveryId},
};
use serde::Deserialize;
use signer::{SignatureScheme, Signer};

#[derive(Clone, Copy, Default)]
pub enum MessageFormat {
    #[default]
    Ethereum,
    Solana,
    Xrp,
    Stellar,
    Near,
}

impl MessageFormat {
    pub fn for_chain(chain: Chain) -> Option<Self> {
        match chain.chain_type() {
            ChainType::Ethereum => Some(Self::Ethereum),
            ChainType::Solana => Some(Self::Solana),
            ChainType::Xrp => Some(Self::Xrp),
            ChainType::Stellar => Some(Self::Stellar),
            ChainType::Near => Some(Self::Near),
            _ => None,
        }
    }

    pub fn cycle(self, backwards: bool) -> Self {
        const FORMATS: [MessageFormat; 5] = [MessageFormat::Ethereum, MessageFormat::Solana, MessageFormat::Xrp, MessageFormat::Stellar, MessageFormat::Near];
        let index = self as usize;
        FORMATS[(index + if backwards { FORMATS.len() - 1 } else { 1 }) % FORMATS.len()]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ethereum => "EVM personal message (EIP-191, hex signature)",
            Self::Solana => "Solana Ed25519 (base58 signature)",
            Self::Xrp => "XRP · Gem message v1 (hex signature)",
            Self::Stellar => "Stellar SEP-53 (base64 signature)",
            Self::Near => "NEAR NEP-413 (base64 signature)",
        }
    }

    pub fn input_hint(self) -> Option<&'static str> {
        match self {
            Self::Near => Some("Paste JSON with message, recipient, and a 32-byte base64 nonce."),
            _ => None,
        }
    }

    pub fn validate_message(self, message: &str) -> Result<(), &'static str> {
        if matches!(self, Self::Near) {
            near_digest(message)?;
        }
        Ok(())
    }

    pub fn sign(self, message: &str, private_key: &[u8]) -> Result<String, String> {
        match self {
            Self::Ethereum => Signer::sign_ethereum_digest(&eip191_hash_message(message.as_bytes()), private_key)
                .map(|signature| hex::encode_with_0x(&signature))
                .map_err(|_| "Could not sign the EVM message".into()),
            Self::Solana => SolanaChainSigner.sign_message(message.as_bytes(), private_key).map_err(|error| error.to_string()),
            Self::Xrp => Signer::sign_digest(SignatureScheme::Secp256k1, &xrp_digest(message), private_key)
                .map(hex::encode)
                .map_err(|_| "Could not sign the XRP message".into()),
            Self::Stellar => sign_ed25519(&stellar_digest(message), private_key),
            Self::Near => sign_ed25519(&near_digest(message)?, private_key),
        }
    }

    pub fn verify(self, address: &str, message: &str, signature: &str) -> Result<bool, &'static str> {
        let address = address.trim();
        let signature = signature.trim();
        match self {
            Self::Ethereum => {
                let expected = hex::decode_hex_array::<20>(address).map_err(|_| "Invalid EVM address")?;
                let signature = hex::decode_hex_array::<65>(signature).map_err(|_| "Invalid EVM signature")?;
                let recovered = Signer::recover_ethereum_address(&eip191_hash_message(message.as_bytes()), &signature).map_err(|_| "Invalid EVM signature")?;
                Ok(hex::decode_hex_array::<20>(&recovered).is_ok_and(|address| address == expected))
            }
            Self::Solana => {
                let public_key = decode_base58(address).map_err(|_| "Invalid Solana address")?;
                let signature = decode_base58(signature).map_err(|_| "Invalid Solana signature")?;
                verify_ed25519(&public_key, message.as_bytes(), &signature)
            }
            Self::Xrp => verify_xrp(address, message, signature),
            Self::Stellar => {
                let key = StellarAddress::try_parse(address).ok_or("Invalid Stellar account address")?;
                let signature = decode_base64(signature).map_err(|_| "Invalid Stellar signature")?;
                verify_ed25519(key.as_bytes(), &stellar_digest(message), &signature)
            }
            Self::Near => {
                let key = if let Some(key) = address.strip_prefix("ed25519:") {
                    decode_base58(key).map_err(|_| "Invalid NEAR public key")?
                } else {
                    NearAddress::try_parse(address).ok_or("Enter an implicit NEAR address or an ed25519: public key")?.as_bytes().to_vec()
                };
                let signature = decode_base64(signature).map_err(|_| "Invalid NEAR signature")?;
                verify_ed25519(&key, &near_digest(message)?, &signature)
            }
        }
    }
}

fn sign_ed25519(digest: &[u8; 32], private_key: &[u8]) -> Result<String, String> {
    Signer::sign_digest(SignatureScheme::Ed25519, digest, private_key)
        .map(|signature| encode_base64(&signature))
        .map_err(|_| "Could not sign the message".into())
}

fn verify_ed25519(public_key: &[u8], message: &[u8], signature: &[u8]) -> Result<bool, &'static str> {
    let key = VerifyingKey::from_bytes(public_key.try_into().map_err(|_| "Invalid public key length")?).map_err(|_| "Invalid public key")?;
    if key.is_weak() {
        return Err("Invalid public key");
    }
    let signature = Signature::from_slice(signature).map_err(|_| "Invalid signature length")?;
    Ok(key.verify_strict(message, &signature).is_ok())
}

fn xrp_digest(message: &str) -> [u8; 32] {
    sha256(&[b"Gem Wallet XRPL Signed Message v1:\n".as_slice(), message.as_bytes()].concat())
}

fn verify_xrp(address: &str, message: &str, signature: &str) -> Result<bool, &'static str> {
    let address = XrpAddress::try_parse(address).ok_or("Enter a classic XRP address")?;
    let signature = hex::decode_hex_array::<65>(signature).map_err(|_| "Invalid XRP message signature")?;
    let recovery = RecoveryId::from_i32(i32::from(signature[64])).map_err(|_| "Invalid XRP message signature")?;
    let signature = RecoverableSignature::from_compact(&signature[..64], recovery).map_err(|_| "Invalid XRP message signature")?;
    let mut normalized = signature.to_standard();
    normalized.normalize_s();
    if normalized != signature.to_standard() {
        return Err("Invalid XRP message signature");
    }
    let key = SECP256K1.recover_ecdsa(&Message::from_digest(xrp_digest(message)), &signature).map_err(|_| "Invalid XRP message signature")?;
    Ok(XrpAddress::from_public_key_hash(hash160(&key.serialize())) == address)
}

fn stellar_digest(message: &str) -> [u8; 32] {
    sha256(&[b"Stellar Signed Message:\n".as_slice(), message.as_bytes()].concat())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NearMessage {
    message: String,
    recipient: String,
    nonce: String,
    callback_url: Option<String>,
}

fn near_digest(input: &str) -> Result<[u8; 32], &'static str> {
    let payload: NearMessage = serde_json::from_str(input).map_err(|_| "Enter NEP-413 JSON with message, recipient, and nonce")?;
    if payload.recipient.trim().is_empty() {
        return Err("Enter a NEAR message recipient");
    }
    let nonce: [u8; 32] = decode_base64(&payload.nonce).ok().and_then(|bytes| bytes.try_into().ok()).ok_or("The NEAR nonce must contain 32 base64-encoded bytes")?;

    let mut bytes = ((1u32 << 31) + 413).to_le_bytes().to_vec();
    append_borsh_string(&mut bytes, &payload.message)?;
    bytes.extend_from_slice(&nonce);
    append_borsh_string(&mut bytes, &payload.recipient)?;
    if let Some(callback) = payload.callback_url {
        bytes.push(1);
        append_borsh_string(&mut bytes, &callback)?;
    } else {
        bytes.push(0);
    }
    Ok(sha256(&bytes))
}

fn append_borsh_string(bytes: &mut Vec<u8>, text: &str) -> Result<(), &'static str> {
    let length = u32::try_from(text.len()).map_err(|_| "NEAR message field is too long")?;
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(text.as_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_and_verifies_exact_text() {
        let private_key = [7; 32];
        let message = "  Sign only this text\n\n";
        for (chain, format) in [
            (Chain::Ethereum, MessageFormat::Ethereum),
            (Chain::Solana, MessageFormat::Solana),
            (Chain::Xrp, MessageFormat::Xrp),
            (Chain::Stellar, MessageFormat::Stellar),
        ] {
            let address = gem_derivation::derive_account_from_private_key(&private_key, chain).unwrap().address;
            let other = gem_derivation::derive_account_from_private_key(&[8; 32], chain).unwrap().address;
            let signature = format.sign(message, &private_key).unwrap();
            assert_eq!(format.verify(&address, message, &signature), Ok(true));
            assert_eq!(format.verify(&address, message.trim(), &signature), Ok(false));
            assert_eq!(format.verify(&other, message, &signature), Ok(false));
            assert!(format.verify(&address, message, "malformed").is_err());
        }
    }

    #[test]
    fn message_digests_match_protocol_encodings() {
        assert_eq!(hex::encode(stellar_digest("hello")), "d07e093383bf1c99f5efeeaceeee9b4c3ffcdfff25c43717679eb6d6f0f896b0");
        let nonce: Vec<_> = (0u8..32).collect();
        let payload = serde_json::json!({"message": "hi", "recipient": "myapp.com", "nonce": encode_base64(&nonce), "callbackUrl": "myapp.com/callback"});
        assert_eq!(hex::encode(near_digest(&payload.to_string()).unwrap()), "c9ce5de288f7de6d83e2303e56c7615949da83867ea33c0747ed45c47ef50148");
    }

    #[test]
    fn near_signature_binds_recipient_nonce_and_callback() {
        let key = [7; 32];
        let address = gem_derivation::derive_account_from_private_key(&key, Chain::Near).unwrap().address;
        let format = MessageFormat::Near;
        let mut payload = serde_json::json!({
            "message": "hello\n",
            "recipient": "example.com",
            "nonce": encode_base64(&[8; 32]),
            "callbackUrl": "https://example.com/callback",
        });
        let signature = format.sign(&payload.to_string(), &key).unwrap();
        assert_eq!(format.verify(&address, &payload.to_string(), &signature), Ok(true));
        let public_key = gem_near::address::address_to_public_key(&address).unwrap();
        assert_eq!(format.verify(&public_key, &payload.to_string(), &signature), Ok(true));
        for (field, value) in [
            ("message", serde_json::json!("hello")),
            ("recipient", serde_json::json!("other.example")),
            ("nonce", serde_json::json!(encode_base64(&[9; 32]))),
            ("callbackUrl", serde_json::Value::Null),
        ] {
            let original = std::mem::replace(&mut payload[field], value);
            assert_eq!(format.verify(&address, &payload.to_string(), &signature), Ok(false));
            payload[field] = original;
        }
        assert!(format.sign("unstructured text", &key).is_err());
    }
}

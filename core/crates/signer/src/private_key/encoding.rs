use gem_encoding::{Base58Alphabet, decode_base58, decode_base58_check, encode_base58, encode_base58_check};
use primitives::decode_hex;
use primitives::hex::encode_with_0x;
use zeroize::Zeroizing;

use super::{aptos, cardano, stellar, sui};
use crate::SignerError;

const NEAR_ED25519_PREFIX: &str = "ed25519:";

#[derive(Debug, Clone, Copy)]
pub(super) enum KeyEncoding {
    Wif(u8),
    Cardano,
    Hex,
    Base58,
    NearBase58,
    AptosHex,
    StellarStrKey,
    SuiBech32,
}

impl KeyEncoding {
    pub(super) fn decode(self, value: &str) -> Option<Zeroizing<Vec<u8>>> {
        match self {
            Self::Wif(prefix) => {
                if value.len() != 52 {
                    return None;
                }
                let payload = Zeroizing::new(decode_base58_check(value, Base58Alphabet::Bitcoin).ok()?);
                let [network, key @ .., 1] = payload.as_slice() else { return None };
                (*network == prefix && key.len() == 32).then(|| Zeroizing::new(key.to_vec()))
            }
            Self::Cardano => cardano::decode(value),
            Self::Hex => decode_hex(value).ok().map(Zeroizing::new),
            Self::Base58 => decode_base58_keypair(value),
            Self::NearBase58 => decode_base58_keypair(value.strip_prefix(NEAR_ED25519_PREFIX)?),
            Self::AptosHex => aptos::decode(value),
            Self::StellarStrKey => stellar::decode(value),
            Self::SuiBech32 => sui::decode(value),
        }
    }

    pub(super) fn encode(self, bytes: &[u8]) -> Result<String, SignerError> {
        match self {
            Self::Wif(prefix) => {
                if bytes.len() != 32 {
                    return Err(SignerError::invalid_input("Invalid WIF private key length"));
                }
                crate::secp256k1::validate_private_key(bytes)?;
                let mut payload = Zeroizing::new([0u8; 34]);
                payload[0] = prefix;
                payload[1..33].copy_from_slice(bytes);
                payload[33] = 1;
                Ok(encode_base58_check(payload.as_slice(), Base58Alphabet::Bitcoin))
            }
            Self::Cardano => cardano::encode(bytes),
            Self::Hex => Ok(encode_with_0x(bytes)),
            Self::Base58 => Ok(encode_base58(bytes)),
            Self::NearBase58 => Ok(format!("{NEAR_ED25519_PREFIX}{}", encode_base58(bytes))),
            Self::AptosHex => Ok(aptos::encode(bytes)),
            Self::StellarStrKey => stellar::encode(bytes),
            Self::SuiBech32 => sui::encode(bytes),
        }
    }
}

fn decode_base58_keypair(value: &str) -> Option<Zeroizing<Vec<u8>>> {
    let decoded = Zeroizing::new(decode_base58(value).ok()?);
    let keypair = decoded.as_slice().try_into().ok()?;
    ed25519_dalek::SigningKey::from_keypair_bytes(keypair).ok()?;
    Some(Zeroizing::new(decoded[..32].to_vec()))
}

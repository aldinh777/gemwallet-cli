use std::fmt;

use gem_hash::sha2::sha224;
use primitives::hex;

// ASN.1 SubjectPublicKeyInfo header for uncompressed secp256k1 (65 bytes)
const SECP256K1_SPKI_PREFIX: [u8; 23] = [0x30, 0x56, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x0a, 0x03, 0x42, 0x00];
const PRINCIPAL_SELF_AUTHENTICATING_TAG: u8 = 0x02;
const ACCOUNT_ID_DOMAIN: &[u8] = b"\x0Aaccount-id";
const DEFAULT_SUBACCOUNT: [u8; 32] = [0u8; 32];
const BASE32_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

pub fn spki_from_uncompressed_secp256k1(uncompressed_pubkey: &[u8]) -> Result<Vec<u8>, String> {
    if uncompressed_pubkey.len() != 65 || uncompressed_pubkey.first() != Some(&0x04) {
        return Err("expected 65-byte uncompressed secp256k1 public key".to_string());
    }
    let mut spki = Vec::with_capacity(SECP256K1_SPKI_PREFIX.len() + uncompressed_pubkey.len());
    spki.extend_from_slice(&SECP256K1_SPKI_PREFIX);
    spki.extend_from_slice(uncompressed_pubkey);
    Ok(spki)
}

pub fn principal_from_uncompressed_secp256k1(uncompressed_pubkey: &[u8]) -> Result<[u8; 29], String> {
    let spki = spki_from_uncompressed_secp256k1(uncompressed_pubkey)?;
    let hash = sha224(&spki);
    let mut principal = [0u8; 29];
    principal[..28].copy_from_slice(&hash);
    principal[28] = PRINCIPAL_SELF_AUTHENTICATING_TAG;
    Ok(principal)
}

pub fn account_id_bytes_from_principal(principal: &[u8]) -> [u8; 32] {
    let mut preimage = Vec::with_capacity(ACCOUNT_ID_DOMAIN.len() + principal.len() + DEFAULT_SUBACCOUNT.len());
    preimage.extend_from_slice(ACCOUNT_ID_DOMAIN);
    preimage.extend_from_slice(principal);
    preimage.extend_from_slice(&DEFAULT_SUBACCOUNT);
    let hash = sha224(&preimage);
    let crc = crc32_ieee(&hash);
    let mut account_id = [0u8; 32];
    account_id[..4].copy_from_slice(&crc.to_be_bytes());
    account_id[4..].copy_from_slice(&hash);
    account_id
}

pub fn account_id_from_uncompressed_secp256k1(uncompressed_pubkey: &[u8]) -> Result<String, String> {
    let principal = principal_from_uncompressed_secp256k1(uncompressed_pubkey)?;
    Ok(hex::encode(account_id_bytes_from_principal(&principal)))
}

pub fn canister_bytes(text: &str) -> Result<Vec<u8>, &'static str> {
    if text.len() > 63 {
        return Err("Invalid canister ID");
    }
    let decoded = gem_encoding::decode_base32(text.replace('-', "").to_ascii_uppercase().as_bytes()).map_err(|_| "Invalid canister ID")?;
    let bytes = decoded.get(4..).ok_or("Missing principal checksum")?;
    if bytes.is_empty() || bytes.len() > 29 || bytes.last() != Some(&1) || encode_principal_text(bytes) != text {
        return Err("Invalid canister ID or checksum");
    }
    Ok(bytes.to_vec())
}

pub fn encode_principal_text(principal: &[u8]) -> String {
    let crc = crc32_ieee(principal);
    let mut data = Vec::with_capacity(4 + principal.len());
    data.extend_from_slice(&crc.to_be_bytes());
    data.extend_from_slice(principal);
    let b32 = base32_encode(&data);
    b32.as_bytes().chunks(5).map(|chunk| std::str::from_utf8(chunk).unwrap_or_default()).collect::<Vec<_>>().join("-")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcpAddress([u8; 32]);

impl IcpAddress {
    pub fn try_parse(address: &str) -> Option<Self> {
        let trimmed = address.trim();
        if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let bytes = hex::decode(trimmed).ok()?;
        let arr: [u8; 32] = bytes.try_into().ok()?;
        let expected_crc = crc32_ieee(&arr[4..]);
        let actual_crc = u32::from_be_bytes(arr[..4].try_into().ok()?);
        (expected_crc == actual_crc).then_some(Self(arr))
    }

    pub fn is_valid(address: &str) -> bool {
        Self::try_parse(address).is_some()
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn encode(&self) -> String {
        hex::encode(self.0)
    }
}

impl fmt::Display for IcpAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode())
    }
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

fn base32_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() * 8).div_ceil(5));
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for &b in data {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32_ALPHABET[((buffer >> bits) & 0x1f) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32_ALPHABET[((buffer << (5 - bits)) & 0x1f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_icp_secp256k1_principal_and_account_id_vector() {
        let pub_hex = "0479be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798483ada7726a3c4655da4fbfc0e1108a8fd17b448a68554199c47d08ffb10d4b8";
        let pub_bytes = hex::decode(pub_hex).unwrap();
        let principal = principal_from_uncompressed_secp256k1(&pub_bytes).unwrap();
        assert_eq!(encode_principal_text(&principal), "vh5jj-2v5av-uunuh-hbba5-pss3b-vrzng-7dqdp-xcku3-zj2tc-36shc-bqe");
        let acc = account_id_from_uncompressed_secp256k1(&pub_bytes).unwrap();
        assert_eq!(acc, "1a230b1734a5a64feba98d21979a3d9384c92e27e6bba1fdd29c6028003764c3");
        assert!(IcpAddress::is_valid(&acc));
        assert!(!IcpAddress::is_valid("1a230b1734a5a64feba98d21979a3d9384c92e27e6bba1fdd29c6028003764c4"));
    }
}

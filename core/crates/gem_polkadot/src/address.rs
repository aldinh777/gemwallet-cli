use gem_encoding::{decode_base58, encode_base58};
use std::fmt;

#[cfg(any(feature = "rpc", feature = "signer"))]
use primitives::SignerError;
use primitives::{Address, Chain};

const POLKADOT_PREFIX: u8 = 0;
const ADDRESS_DATA_LENGTH: usize = 32;
const ADDRESS_CHECKSUM_LENGTH: usize = 2;
const ADDRESS_LENGTH: usize = 1 + ADDRESS_DATA_LENGTH + ADDRESS_CHECKSUM_LENGTH;
const ADDRESS_MAX_STRING_LENGTH: usize = 60;
const SS58_CHECKSUM_PREFIX: &[u8] = b"SS58PRE";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolkadotAddress {
    public_key: [u8; ADDRESS_DATA_LENGTH],
    prefix: u8,
}

impl Address for PolkadotAddress {
    fn try_parse(value: &str) -> Option<Self> {
        if value.len() > ADDRESS_MAX_STRING_LENGTH {
            return None;
        }

        let decoded = decode_base58(value).ok()?;
        if decoded.len() != ADDRESS_LENGTH || !matches!(decoded[0], 0 | 2 | 42) {
            return None;
        }

        let checksum = Self::checksum(&decoded[..1 + ADDRESS_DATA_LENGTH]);
        if decoded[1 + ADDRESS_DATA_LENGTH..] != checksum {
            return None;
        }

        Some(Self {
            public_key: decoded[1..1 + ADDRESS_DATA_LENGTH].try_into().ok()?,
            prefix: decoded[0],
        })
    }

    fn as_bytes(&self) -> &[u8] {
        &self.public_key
    }

    fn encode(&self) -> String {
        let mut raw = Vec::with_capacity(ADDRESS_LENGTH);
        raw.push(self.prefix);
        raw.extend_from_slice(&self.public_key);
        raw.extend_from_slice(&Self::checksum(&raw));
        encode_base58(raw)
    }
}

impl PolkadotAddress {
    pub fn from_public_key(public_key: [u8; ADDRESS_DATA_LENGTH]) -> Self {
        Self { public_key, prefix: POLKADOT_PREFIX }
    }

    pub fn from_public_key_for_chain(public_key: [u8; ADDRESS_DATA_LENGTH], chain: Chain) -> Self {
        let prefix = match chain {
            Chain::Polkadot => 0,
            Chain::Kusama => 2,
            Chain::Bittensor => 42,
            _ => POLKADOT_PREFIX,
        };
        Self { public_key, prefix }
    }

    pub fn is_valid_for_chain(address: &str, chain: Chain) -> bool {
        Self::try_parse(address).is_some_and(|parsed| parsed.prefix == Self::prefix_for_chain(chain))
    }

    fn prefix_for_chain(chain: Chain) -> u8 {
        match chain {
            Chain::Polkadot => 0,
            Chain::Kusama => 2,
            Chain::Bittensor => 42,
            _ => POLKADOT_PREFIX,
        }
    }

    #[cfg(any(feature = "rpc", feature = "signer"))]
    pub(crate) fn parse(value: &str) -> Result<Self, SignerError> {
        Self::try_parse(value).ok_or_else(|| SignerError::invalid_input("invalid Polkadot address"))
    }

    #[cfg(any(feature = "rpc", feature = "signer"))]
    pub(crate) fn parse_for_chain(value: &str, chain: Chain) -> Result<Self, SignerError> {
        let address = Self::parse(value)?;
        if address.prefix != Self::prefix_for_chain(chain) {
            return SignerError::invalid_input_err("address network prefix does not match chain");
        }
        Ok(address)
    }

    #[cfg(any(feature = "rpc", feature = "signer"))]
    pub(crate) fn account_id(&self) -> &[u8; ADDRESS_DATA_LENGTH] {
        &self.public_key
    }

    fn checksum(data: &[u8]) -> [u8; ADDRESS_CHECKSUM_LENGTH] {
        let mut prefixed = Vec::with_capacity(SS58_CHECKSUM_PREFIX.len() + data.len());
        prefixed.extend_from_slice(SS58_CHECKSUM_PREFIX);
        prefixed.extend_from_slice(data);

        let hash = gem_hash::blake2::blake2b_512(&prefixed);
        let mut checksum = [0u8; ADDRESS_CHECKSUM_LENGTH];
        checksum.copy_from_slice(&hash[..ADDRESS_CHECKSUM_LENGTH]);
        checksum
    }
}

impl fmt::Display for PolkadotAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::hex;

    const VALID_ADDRESS: &str = "15e6w4u9nH4Tb9HdJco2Zua4y5DpHb1hHXBKBGkUrLMTpuXo";
    const PUBLIC_KEY: &str = "cd3cfbbaa8f217c2a29ceae4b4063b597b629861916bad98f9826e03d1ab120e";

    #[test]
    fn test_polkadot_address() {
        let parsed = PolkadotAddress::from_str(VALID_ADDRESS).unwrap();

        assert!(PolkadotAddress::is_valid(VALID_ADDRESS));
        assert_eq!(hex::encode(parsed.as_bytes()), PUBLIC_KEY);
        assert_eq!(parsed.to_string(), VALID_ADDRESS);
        assert_eq!(PolkadotAddress::try_parse(&parsed.encode()), Some(parsed));

        assert!(PolkadotAddress::from_str("invalid").is_err());
        assert!(!PolkadotAddress::is_valid(&"1".repeat(ADDRESS_MAX_STRING_LENGTH + 1)));
        assert!(!PolkadotAddress::is_valid("15e6w4u9nH4Tb9HdJco2Zua4y5DpHb1hHXBKBGkUrLMTpuXj"));
    }

    #[test]
    fn test_polkadot_address_from_public_key() {
        let public_key = hex::decode(PUBLIC_KEY).unwrap().try_into().unwrap();

        assert_eq!(PolkadotAddress::from_public_key(public_key).to_string(), VALID_ADDRESS);
    }

    #[test]
    fn test_substrate_ss58_prefixes_are_chain_specific() {
        let public_key = [7; 32];
        for (chain, prefix) in [(Chain::Polkadot, 0), (Chain::Kusama, 2), (Chain::Bittensor, 42)] {
            let address = PolkadotAddress::from_public_key_for_chain(public_key, chain).encode();
            let parsed = PolkadotAddress::try_parse(&address).unwrap();
            assert_eq!(parsed.prefix, prefix);
            assert!(PolkadotAddress::is_valid_for_chain(&address, chain));
        }
        let polkadot = PolkadotAddress::from_public_key_for_chain(public_key, Chain::Polkadot).encode();
        assert!(!PolkadotAddress::is_valid_for_chain(&polkadot, Chain::Kusama));
    }
}

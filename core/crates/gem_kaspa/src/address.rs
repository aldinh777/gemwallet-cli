use std::fmt;

const CHARSET: &str = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const MAINNET_PREFIX: &str = "kaspa";
const CHECKSUM_LEN: usize = 8;
const GENERATORS: [u64; 5] = [0x98f2bc8e61, 0x79b76d99e2, 0xf33e5fb3c4, 0xae2eabe2a8, 0x1e4f43e470];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum KaspaAddressVersion {
    PubKey = 0,
    PubKeyECDSA = 1,
    ScriptHash = 8,
}

impl KaspaAddressVersion {
    pub fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::PubKey),
            1 => Some(Self::PubKeyECDSA),
            8 => Some(Self::ScriptHash),
            _ => None,
        }
    }

    pub fn expected_payload_len(self) -> usize {
        match self {
            Self::PubKey => 32,
            Self::PubKeyECDSA => 33,
            Self::ScriptHash => 32,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KaspaAddress {
    prefix: String,
    version: KaspaAddressVersion,
    payload: Vec<u8>,
}

impl KaspaAddress {
    pub fn from_xonly_public_key(public_key: &[u8; 32]) -> Self {
        Self {
            prefix: MAINNET_PREFIX.to_string(),
            version: KaspaAddressVersion::PubKey,
            payload: public_key.to_vec(),
        }
    }

    pub fn is_valid(address: &str) -> bool {
        Self::try_parse(address).is_some()
    }

    pub fn try_parse(address: &str) -> Option<Self> {
        let trimmed = address.trim();
        let (prefix, encoded) = trimmed.split_once(':')?;
        if prefix != MAINNET_PREFIX || encoded.len() <= CHECKSUM_LEN {
            return None;
        }
        let values = encoded
            .as_bytes()
            .iter()
            .map(|&ch| CHARSET.as_bytes().iter().position(|&c| c == ch.to_ascii_lowercase()).map(|idx| idx as u8))
            .collect::<Option<Vec<u8>>>()?;

        let checksum_input: Vec<u8> = expand_prefix(prefix).into_iter().chain(values.iter().copied()).collect();
        if polymod(&checksum_input) != 0 {
            return None;
        }

        let data_five = &values[..values.len() - CHECKSUM_LEN];
        let raw = convert_bits(data_five, 5, 8, false).ok()?;
        let (&version_byte, payload) = raw.split_first()?;
        let version = KaspaAddressVersion::from_byte(version_byte)?;
        if payload.len() != version.expected_payload_len() {
            return None;
        }

        Some(Self {
            prefix: prefix.to_string(),
            version,
            payload: payload.to_vec(),
        })
    }

    pub fn version(&self) -> KaspaAddressVersion {
        self.version
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    pub fn script_public_key(&self) -> Vec<u8> {
        let mut script = Vec::with_capacity(self.payload.len() + 3);
        match self.version {
            KaspaAddressVersion::PubKey => {
                script.push(0x20);
                script.extend_from_slice(&self.payload);
                script.push(0xac);
            }
            KaspaAddressVersion::PubKeyECDSA => {
                script.push(0x21);
                script.extend_from_slice(&self.payload);
                script.push(0xab);
            }
            KaspaAddressVersion::ScriptHash => {
                script.push(0xaa);
                script.push(0x20);
                script.extend_from_slice(&self.payload);
                script.push(0x87);
            }
        }
        script
    }

    pub fn encode(&self) -> String {
        let mut raw = Vec::with_capacity(1 + self.payload.len());
        raw.push(self.version as u8);
        raw.extend_from_slice(&self.payload);
        let five = convert_bits(&raw, 8, 5, true).expect("8-to-5 conversion with padding cannot fail");

        let mut checksum_input = expand_prefix(&self.prefix);
        checksum_input.extend_from_slice(&five);
        checksum_input.extend_from_slice(&[0u8; CHECKSUM_LEN]);
        let pm = polymod(&checksum_input);

        let mut encoded = String::with_capacity(self.prefix.len() + 1 + five.len() + CHECKSUM_LEN);
        encoded.push_str(&self.prefix);
        encoded.push(':');
        for d in five {
            encoded.push(CHARSET.as_bytes()[d as usize] as char);
        }
        for i in (0..CHECKSUM_LEN).rev() {
            let d = ((pm >> (5 * i)) & 31) as usize;
            encoded.push(CHARSET.as_bytes()[d] as char);
        }
        encoded
    }
}

impl fmt::Display for KaspaAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode())
    }
}

fn expand_prefix(prefix: &str) -> Vec<u8> {
    prefix.bytes().map(|b| b & 0x1f).chain(std::iter::once(0)).collect()
}

fn polymod(values: &[u8]) -> u64 {
    let mut c: u64 = 1;
    for &d in values {
        let c0 = c >> 35;
        c = ((c & 0x07_ffff_ffff) << 5) ^ u64::from(d);
        for (i, &g) in GENERATORS.iter().enumerate() {
            if (c0 >> i) & 1 != 0 {
                c ^= g;
            }
        }
    }
    c ^ 1
}

fn convert_bits(data: &[u8], from_bits: u32, to_bits: u32, pad: bool) -> Result<Vec<u8>, &'static str> {
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::new();
    let max_val = (1u32 << to_bits) - 1;

    for &b in data {
        if u32::from(b) >> from_bits != 0 {
            return Err("invalid input word");
        }
        acc = (acc << from_bits) | u32::from(b);
        bits += from_bits;
        while bits >= to_bits {
            bits -= to_bits;
            out.push(((acc >> bits) & max_val) as u8);
        }
    }

    if pad {
        if bits > 0 {
            out.push(((acc << (to_bits - bits)) & max_val) as u8);
        }
    } else if bits >= from_bits || ((acc << (to_bits - bits)) & max_val) != 0 {
        return Err("invalid zero padding");
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kaspa_address_roundtrip_mainnet_vectors() {
        let cases = [
            ("kaspa:qzx83uwplelsyzucf5wcsvgyy9azxkr3pu9hwm6uu2mplpcjaw09qs5866qyy", "8c78f1c1fe7f020b984d1d883104217a2358710f0b776f5ce2b61f8712eb9e50"),
            ("kaspa:qqt9pdktna9dzf8u2rz6jnqvpcda8nxpreaxnspq0m5hnumsmvqnu6nxxclec", "1650b6cb9f4ad124fc50c5a94c0c0e1bd3ccc11e7a69c0207ee979f370db013e"),
        ];

        for (addr_str, pk_hex) in cases {
            let parsed = KaspaAddress::try_parse(addr_str).expect("valid kaspa address");
            let pk_bytes: [u8; 32] = (0..32).map(|i| u8::from_str_radix(&pk_hex[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<_>>().try_into().unwrap();
            assert_eq!(parsed.version(), KaspaAddressVersion::PubKey);
            assert_eq!(parsed.payload(), &pk_bytes);
            assert_eq!(KaspaAddress::from_xonly_public_key(&pk_bytes).encode(), addr_str);
            assert!(KaspaAddress::is_valid(addr_str));
        }

        assert!(!KaspaAddress::is_valid("kaspa:qzx83uwplelsyzucf5wcsvgyy9azxkr3pu9hwm6uu2mplpcjaw09qs5866qyz"));
        assert!(!KaspaAddress::is_valid("bitcoincash:qpzl3jxkzgvfd9flnd26leud5duv795fnv7vuaha70"));
        assert!(!KaspaAddress::is_valid("not-an-address"));
    }
}

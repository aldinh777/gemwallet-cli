#[cfg(feature = "signer")]
use sha2::{Digest, Sha256};
use starknet_crypto::{Felt, pedersen_hash};
use std::fmt;
#[cfg(feature = "signer")]
use zeroize::Zeroizing;

pub const STRK_TOKEN_CONTRACT: &str = "0x04718f5a0fc34cc1af16a1cdee98ffb20c31f5cd61d6ab07201858f4287c938d";
pub const OPENZEPPELIN_ACCOUNT_CLASS_HASH: &str = "0x05b4b537eaa2399e3aa99c4e2e0208ebd6c71bc1467938cd52c798c601e43564";
pub const SN_MAIN_CHAIN_ID: &str = "0x534e5f4d41494e";
const ARGENT_ACCOUNT_CLASS_HASH: &str = "0x036078334509b514626504edc9fb252328d1a240e4e948bef8d0c08dff45927f";
const BRAAVOS_BASE_CLASS_HASH: &str = "0x03d16c7a9a60b0593bd202f660a28c5d76e0403601d9ccc7e4fa253b6a70c201";
const BRAAVOS_ACCOUNT_CLASS_HASH: &str = "0x03957f9f5a1cbfe918cedc2015c85200ca51a5f7506ecb6de98a5207b759bf8a";
const OKX_PROXY_CLASS_HASH: &str = "0x3530cc4759d78042f1b543bf797f5f3d647cde0388c33734cf91b7f7b9314a9";
pub(crate) const OKX_IMPLEMENTATION_CLASS_HASH: &str = "0x309c042d3729173c7f2f91a34f04d8c509c1b292d334679ef1aabf8da0899cc";
const OKX_INITIALIZE_SELECTOR: &str = "0x79dc0da7c54b95f10aa182ad0a46400db63156920adb65eca2654c0945a463";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarknetAccountType {
    OpenZeppelin,
    Argent,
    Braavos,
    Okx,
}

impl StarknetAccountType {
    pub const ALL: [Self; 4] = [Self::OpenZeppelin, Self::Argent, Self::Braavos, Self::Okx];

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenZeppelin => "OpenZeppelin",
            Self::Argent => "Argent",
            Self::Braavos => "Braavos",
            Self::Okx => "OKX",
        }
    }

    pub fn class_hash(self) -> Felt {
        Felt::from_hex_unchecked(match self {
            Self::OpenZeppelin => OPENZEPPELIN_ACCOUNT_CLASS_HASH,
            Self::Argent => ARGENT_ACCOUNT_CLASS_HASH,
            Self::Braavos => BRAAVOS_BASE_CLASS_HASH,
            Self::Okx => OKX_PROXY_CLASS_HASH,
        })
    }

    pub fn deployed_class_hash(self) -> Felt {
        match self {
            Self::Braavos => Felt::from_hex_unchecked(BRAAVOS_ACCOUNT_CLASS_HASH),
            _ => self.class_hash(),
        }
    }

    pub fn constructor_calldata(self, public_key: Felt) -> Vec<Felt> {
        match self {
            Self::OpenZeppelin | Self::Braavos => openzeppelin_constructor_calldata(public_key),
            Self::Argent => vec![Felt::ZERO, public_key, Felt::ONE],
            Self::Okx => vec![Felt::from_hex_unchecked(OKX_IMPLEMENTATION_CLASS_HASH), Felt::from_hex_unchecked(OKX_INITIALIZE_SELECTOR), Felt::TWO, public_key, Felt::ZERO],
        }
    }

    pub fn address(self, public_key: Felt) -> StarknetAddress {
        StarknetAddress(compute_contract_address(public_key, self.class_hash(), &self.constructor_calldata(public_key), Felt::ZERO))
    }

    pub fn for_address(public_key: Felt, address: &StarknetAddress) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.address(public_key) == *address)
    }
}

fn contract_address_prefix() -> Felt {
    Felt::from_bytes_be_slice(b"STARKNET_CONTRACT_ADDRESS")
}

// L2 address upper bound = 2^251 - 256
const ADDR_BOUND_BYTES: [u8; 32] = [
    0x07, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00,
];

#[cfg(feature = "signer")]
// Stark curve order = 0x0800000000000010ffffffffffffffffb781126dcae7b2321e66a241adc64d2f
const STARK_CURVE_ORDER_HEX: &str = "0800000000000010ffffffffffffffffb781126dcae7b2321e66a241adc64d2f";

pub fn parse_felt(value: &str) -> Result<Felt, String> {
    let trimmed = value.trim();
    if trimmed.starts_with("0x") || trimmed.starts_with("0X") {
        Felt::from_hex(trimmed).map_err(|e| format!("invalid starknet hex felt: {e}"))
    } else {
        Felt::from_dec_str(trimmed).map_err(|e| format!("invalid starknet decimal felt: {e}"))
    }
}

pub fn format_felt(felt: &Felt) -> String {
    format!("0x{}", felt.to_fixed_hex_string().trim_start_matches("0x"))
}

pub fn format_felt_compact(felt: &Felt) -> String {
    format!("{felt:#x}")
}

pub fn compute_hash_on_elements(elements: &[Felt]) -> Felt {
    let mut hash = Felt::ZERO;
    for item in elements {
        hash = pedersen_hash(&hash, item);
    }
    pedersen_hash(&hash, &Felt::from(elements.len()))
}

pub fn compute_contract_address(salt: Felt, class_hash: Felt, constructor_calldata: &[Felt], deployer_address: Felt) -> Felt {
    let calldata_hash = compute_hash_on_elements(constructor_calldata);
    let raw = compute_hash_on_elements(&[contract_address_prefix(), deployer_address, salt, class_hash, calldata_hash]);
    normalize_address(raw)
}

fn normalize_address(felt: Felt) -> Felt {
    let raw_bytes = felt.to_bytes_be();
    if raw_bytes < ADDR_BOUND_BYTES {
        return felt;
    }
    let val = num_bigint::BigUint::from_bytes_be(&raw_bytes);
    let bound = num_bigint::BigUint::from_bytes_be(&ADDR_BOUND_BYTES);
    let rem = val % bound;
    let mut out = [0u8; 32];
    let bytes = rem.to_bytes_be();
    out[32 - bytes.len()..].copy_from_slice(&bytes);
    Felt::from_bytes_be(&out)
}

pub fn stark_public_key(private_key: &[u8]) -> Result<Felt, String> {
    if private_key.is_empty() || private_key.len() > 32 {
        return Err("invalid starknet private key length".to_string());
    }
    let mut padded = [0u8; 32];
    padded[32 - private_key.len()..].copy_from_slice(private_key);
    let scalar = Felt::from_bytes_be(&padded);
    if scalar == Felt::ZERO {
        return Err("starknet private key cannot be zero".to_string());
    }
    Ok(starknet_crypto::get_public_key(&scalar))
}

pub fn openzeppelin_constructor_calldata(owner_pubkey: Felt) -> Vec<Felt> {
    // OpenZeppelin AccountUpgradeable v1.0.0 constructor(public_key: core::felt252)
    vec![owner_pubkey]
}

pub fn openzeppelin_address_from_public_key(owner_pubkey: Felt) -> String {
    StarknetAccountType::OpenZeppelin.address(owner_pubkey).encode()
}

pub fn openzeppelin_address(private_key: &[u8]) -> Result<String, String> {
    let pubkey = stark_public_key(private_key)?;
    Ok(openzeppelin_address_from_public_key(pubkey))
}

#[cfg(feature = "signer")]
pub fn grind_key(key_seed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    use num_bigint::BigUint;
    let order = BigUint::parse_bytes(STARK_CURVE_ORDER_HEX.as_bytes(), 16).ok_or("invalid stark order")?;
    let two_256 = BigUint::from(1u8) << 256u32;
    let max_allowed = &two_256 - (&two_256 % &order);

    let mut counter: u32 = 0;
    loop {
        let mut hasher = Sha256::new();
        hasher.update(key_seed);
        if counter == 0 {
            hasher.update([0u8]);
        } else {
            let be = counter.to_be_bytes();
            let first_nonzero = be.iter().position(|&b| b != 0).unwrap_or(be.len() - 1);
            hasher.update(&be[first_nonzero..]);
        }
        let digest = hasher.finalize();
        let candidate = BigUint::from_bytes_be(&digest);
        if candidate < max_allowed {
            let final_key = candidate % &order;
            let mut out = Zeroizing::new(vec![0u8; 32]);
            let bytes = final_key.to_bytes_be();
            out[32 - bytes.len()..].copy_from_slice(&bytes);
            return Ok(out);
        }
        counter = counter.checked_add(1).ok_or("starknet key grinding exhausted")?;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarknetAddress(Felt);

impl StarknetAddress {
    pub fn try_parse(address: &str) -> Option<Self> {
        let trimmed = address.trim();
        let hex = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X"))?;
        if hex.is_empty() || hex.len() > 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let felt = Felt::from_hex(trimmed).ok()?;
        (felt != Felt::ZERO).then_some(Self(felt))
    }

    pub fn is_valid(address: &str) -> bool {
        Self::try_parse(address).is_some()
    }

    pub fn felt(&self) -> Felt {
        self.0
    }

    pub fn encode(&self) -> String {
        format_felt(&self.0)
    }
}

impl fmt::Display for StarknetAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_grind_key_and_openzeppelin_address_is_deterministic_and_valid() {
        let seed = [0x11u8; 32];
        let ground = grind_key(&seed).unwrap();
        assert_eq!(ground.len(), 32);
        let addr = openzeppelin_address(&ground).unwrap();
        assert!(StarknetAddress::is_valid(&addr));
        assert_eq!(addr.len(), 66);
        assert!(addr.starts_with("0x0"));

        assert!(StarknetAddress::is_valid(STRK_TOKEN_CONTRACT));
        assert!(!StarknetAddress::is_valid("0x0"));
        assert!(!StarknetAddress::is_valid("not-starknet"));
    }

    #[test]
    fn okx_account_matches_sdk_address() {
        let public_key = Felt::from_hex_unchecked("0x1a78bff4c0b69619fe061f540c6fd89f8c33a0364970c77334aa558ed7fce55");
        let address = StarknetAddress::try_parse("0x027854ed5aa9f534c7aa0165c89b3915bc461f70e64ce9d64f4e2549037ebcf2").unwrap();
        assert_eq!(StarknetAccountType::Okx.address(public_key), address);
        assert_eq!(StarknetAccountType::for_address(public_key, &address), Some(StarknetAccountType::Okx));
    }
}

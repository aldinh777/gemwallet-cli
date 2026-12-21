use num_bigint::BigUint;
use serde::Deserialize;
use starknet_crypto::Felt;

use crate::address::{StarknetAccountType, compute_contract_address, format_felt};

#[derive(Clone)]
pub enum StarknetContract {
    Preset(StarknetAccountType),
    Custom { class_hash: Felt, constructor: Vec<ConstructorValue> },
}

#[derive(Clone)]
pub enum ConstructorValue {
    PublicKey,
    Value(Felt),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Input {
    Number(u64),
    Text(String),
}

pub fn unsigned_felt(value: &str) -> Option<Felt> {
    let (digits, radix) = match value.strip_prefix("0x").or_else(|| value.strip_prefix("0X")) {
        Some(hex) => (hex, 16),
        None => (value, 10),
    };
    if digits.len() > 78 || !digits.chars().all(|digit| digit.is_digit(radix)) {
        return None;
    }
    let number = BigUint::parse_bytes(digits.as_bytes(), radix)?;
    (number <= BigUint::from_bytes_be(&Felt::MAX.to_bytes_be())).then(|| Felt::from_bytes_be_slice(&number.to_bytes_be()))
}

impl StarknetContract {
    pub fn custom(class_hash: &str, constructor: &str) -> Result<Self, &'static str> {
        let class_hash = unsigned_felt(class_hash.trim()).filter(|value| *value != Felt::ZERO).ok_or("Enter a nonzero Starknet class hash")?;
        let values: Vec<Input> = serde_json::from_slice(constructor.as_bytes()).map_err(|_| "Expected a JSON array. Quote large integers and hex values.")?;
        let constructor = values
            .into_iter()
            .map(|value| match value {
                Input::Text(text) if text == "$pubkey" => Ok(ConstructorValue::PublicKey),
                Input::Text(text) => unsigned_felt(&text).map(ConstructorValue::Value).ok_or("Invalid Starknet constructor value"),
                Input::Number(number) => Ok(ConstructorValue::Value(Felt::from(number))),
            })
            .collect::<Result<_, _>>()?;
        Ok(Self::Custom { class_hash, constructor })
    }

    pub fn address(&self, public_key: Felt) -> String {
        match self {
            Self::Preset(kind) => kind.address(public_key).encode(),
            Self::Custom { class_hash, constructor } => {
                let calldata = constructor
                    .iter()
                    .map(|value| match value {
                        ConstructorValue::PublicKey => public_key,
                        ConstructorValue::Value(felt) => *felt,
                    })
                    .collect::<Vec<_>>();
                format_felt(&compute_contract_address(public_key, *class_hash, &calldata, Felt::ZERO))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_custom_contract() {
        let key = Felt::from(123_u32);
        let argent = StarknetAccountType::Argent;
        let contract = StarknetContract::custom(&format_felt(&argent.class_hash()), r#"[0,"$pubkey","0x1"]"#).unwrap();
        assert_eq!(contract.address(key), argent.address(key).encode());
        let overflow = (Felt::MAX.to_biguint() + 1_u32).to_string();
        for hash in ["", "0x0", "-1", "0x", &overflow] {
            assert!(StarknetContract::custom(hash, "[]").is_err());
        }
        for input in ["", "{}", "[1,]", "[-1]", "[1.5]", "[true]", "[null]", "[[0]]", r#"["$key"]"#, &format!(r#"["{overflow}"]"#)] {
            assert!(StarknetContract::custom("0x1", input).is_err());
        }
    }
}

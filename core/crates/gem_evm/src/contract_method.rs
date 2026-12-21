use alloy_dyn_abi::{DynSolCall, DynSolType, DynSolValue, Specifier};
use alloy_json_abi::Function;
use serde_json::Value;

use crate::validate_address;

#[derive(Clone, Debug)]
pub struct ContractMethod {
    signature: String,
    call: DynSolCall,
}

impl ContractMethod {
    pub fn parse(input: &str) -> Result<Self, &'static str> {
        let invalid = "Use a method signature such as transfer(address,uint256)";
        if input.len() > 512 || input.matches(['(', '[']).count() > 16 {
            return Err("Method signature is too complex");
        }
        let function = Function::parse(input).map_err(|_| invalid)?;
        let signature = function.signature();
        if input.replace(' ', "") != signature {
            return Err(invalid);
        }
        let call = function.resolve().map_err(|_| "Unsupported Solidity type")?;
        Ok(Self { signature, call })
    }

    pub fn signature(&self) -> &str {
        &self.signature
    }

    pub fn argument_types(&self) -> impl ExactSizeIterator<Item = String> + '_ {
        self.call.types().iter().map(ToString::to_string)
    }

    pub fn encode(&self, inputs: &[String]) -> Result<Vec<u8>, String> {
        if inputs.len() != self.call.types().len() {
            return Err("Argument count does not match the method".into());
        }
        let values = self
            .call
            .types()
            .iter()
            .zip(inputs)
            .enumerate()
            .map(|(index, (ty, input))| argument(ty, input).ok_or_else(|| format!("Invalid argument {} ({ty})", index + 1)))
            .collect::<Result<Vec<_>, _>>()?;
        self.call.abi_encode_input(&values).map_err(|_| "Cannot ABI encode arguments".into())
    }
}

fn argument(ty: &DynSolType, text: &str) -> Option<DynSolValue> {
    match ty {
        DynSolType::String => Some(DynSolValue::String(text.into())),
        DynSolType::Address if !validate_address(text) => None,
        DynSolType::Uint(_) | DynSolType::Int(_) if !text.trim_prefix('-').bytes().all(|b| b.is_ascii_digit()) => None,
        DynSolType::Array(_) | DynSolType::FixedArray(_, _) | DynSolType::Tuple(_) => composite(ty, &serde_json::from_str(text).ok()?),
        DynSolType::Address | DynSolType::Int(_) | DynSolType::Uint(_) | DynSolType::Bool | DynSolType::FixedBytes(_) | DynSolType::Bytes | DynSolType::Function => ty.coerce_str(text).ok(),
    }
}

fn composite(ty: &DynSolType, input: &Value) -> Option<DynSolValue> {
    match (ty, input) {
        (DynSolType::Array(element), Value::Array(items)) => Some(DynSolValue::Array(items.iter().map(|item| composite(element, item)).collect::<Option<_>>()?)),
        (DynSolType::FixedArray(element, len), Value::Array(items)) if items.len() == *len => Some(DynSolValue::FixedArray(items.iter().map(|item| composite(element, item)).collect::<Option<_>>()?)),
        (DynSolType::Tuple(types), Value::Array(items)) if types.len() == items.len() => Some(DynSolValue::Tuple(types.iter().zip(items).map(|(ty, item)| composite(ty, item)).collect::<Option<_>>()?)),
        (DynSolType::Array(_) | DynSolType::FixedArray(_, _) | DynSolType::Tuple(_), _) => None,
        (_, Value::String(text)) => argument(ty, text),
        (DynSolType::Int(_) | DynSolType::Uint(_), Value::Number(n)) if !n.is_f64() => argument(ty, &n.to_string()),
        (DynSolType::Bool, Value::Bool(b)) => Some(DynSolValue::Bool(*b)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::hex;
    use alloy_sol_types::SolValue;
    use num_bigint::BigInt;

    use crate::encode::encode_erc20_transfer;

    #[test]
    fn encodes_methods_with_and_without_arguments() {
        let target = "0x1111111111111111111111111111111111111111";
        let transfer = ContractMethod::parse("transfer(address, uint256)").unwrap();
        assert_eq!(transfer.encode(&[target.into(), "1000000".into()]).unwrap(), encode_erc20_transfer(target, &BigInt::from(1_000_000)).unwrap());
        assert_eq!(ContractMethod::parse("deposit()").unwrap().encode(&[]).unwrap(), hex!("d0e30db0"));
    }

    #[test]
    fn dynamic_offsets_are_relative_to_the_arguments() {
        let method = ContractMethod::parse("setProfile(string,uint32[],bool)").unwrap();
        let data = method.encode(&["Alice Smith".into(), "[1,2,3]".into(), "true".into()]).unwrap();
        assert_eq!(data[4..], ("Alice Smith", vec![1u32, 2, 3], true).abi_encode_params());
    }

    #[test]
    fn validates_nested_values_before_encoding() {
        let method = ContractMethod::parse("batch((int16,bool),bytes2[2])").unwrap();
        let data = method.encode(&["[-2,true]".into(), r#"["0xabcd","0x0123"]"#.into()]).unwrap();
        assert_eq!(data[4..], ((-2i16, true), [hex!("abcd"), hex!("0123")]).abi_encode_params());
        assert!(method.encode(&["[1.5,true]".into(), r#"["0xabcd","0x0123"]"#.into()]).is_err());
        assert!(method.encode(&["[1,true]".into(), r#"["0xabcd"]"#.into()]).is_err());
    }

    #[test]
    fn rejects_invalid_methods_and_out_of_range_arguments() {
        for input in ["transfer", "send(bogus)", "f(uint7)", "f() returns (bool)", "f(address who)"] {
            assert!(ContractMethod::parse(input).is_err(), "{input}");
        }
        let method = ContractMethod::parse("f(uint8)").unwrap();
        assert!(method.encode(&[]).is_err());
        for input in ["256", "-1", "1e2", "1.0", ""] {
            assert!(method.encode(&[input.into()]).is_err(), "{input}");
        }
    }
}

use gem_evm::contract_method::ContractMethod;
use gem_evm::transaction::{EvmTransactionKind, decode_calldata, decode_calldata_kind};
use gemstone::address::parse_address;
use num_bigint::BigUint;
use number_formatter::BigNumberFormatter;
use primitives::{ApplicationMetadata, ApplicationMetadataSource, Asset, Chain, EVMChain, TransactionInputType, TransactionPreloadInput, TransferDataExtra, hex, known_assets::TEMPO_PATHUSD};

use crate::network::PreparedTransfer;

const MAX_CALL_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ContractField {
    Address,
    Data,
    Argument(usize),
    Value,
    Review,
}

#[derive(Debug, Clone)]
pub struct MethodCall {
    pub method: ContractMethod,
    pub arguments: Vec<String>,
}

impl MethodCall {
    pub fn fields(&self) -> impl Iterator<Item = (usize, String, &str)> {
        self.method
            .argument_types()
            .zip(&self.arguments)
            .enumerate()
            .map(|(index, (ty, value))| (index, format!("Arg {} ({ty})", index + 1), value.as_str()))
    }
}

pub struct ContractForm {
    pub method: Option<Box<MethodCall>>,
    pub network: EVMChain,
    pub sender: String,
    pub target: String,
    pub data: String,
    pub value: String,
    pub field: ContractField,
    pub error: Option<String>,
    pub pending: Option<tokio::task::JoinHandle<()>>,
}

impl ContractForm {
    pub fn new(network: EVMChain, sender: String) -> Self {
        Self {
            method: None,
            network,
            sender,
            target: String::new(),
            data: String::new(),
            value: String::new(),
            field: ContractField::Address,
            error: None,
            pending: None,
        }
    }

    pub fn from_review(review: &PreparedTransfer) -> Option<Self> {
        let TransactionInputType::Generic { extra, .. } = &review.load_input.input_type else { return None };
        let mut form = Self::new(EVMChain::from_chain(review.chain)?, review.from_address.clone());
        form.target = extra.to.clone();
        form.method.clone_from(&review.contract_method);
        form.data = match &form.method {
            Some(call) => call.method.signature().into(),
            None => hex::encode_with_0x(extra.data.as_ref()?),
        };
        form.value = BigNumberFormatter::plain_value(&review.value, review.asset.decimals).ok()?;
        form.field = ContractField::Review;
        Some(form)
    }

    pub fn advance(&mut self, forward: bool) {
        use ContractField::*;
        if forward && self.field == Data && self.method.is_none() && self.data.contains('(') {
            match ContractMethod::parse(&self.data) {
                Ok(method) => {
                    let arguments = vec![String::new(); method.argument_types().len()];
                    self.data = method.signature().into();
                    self.method = Some(Box::new(MethodCall { method, arguments }));
                    self.error = None;
                }
                Err(error) => {
                    self.error = Some(error.into());
                    return;
                }
            }
        }
        let count = self.method.as_ref().map_or(0, |call| call.arguments.len());
        let fields: Vec<_> = [Address, Data].into_iter().chain((0..count).map(Argument)).chain((self.network != EVMChain::Tempo).then_some(Value)).chain([Review]).collect();
        let index = fields.iter().position(|field| *field == self.field).unwrap_or_default();
        let step = if forward { 1 } else { fields.len() - 1 };
        self.field = fields[(index + step) % fields.len()];
    }

    pub fn input(&mut self) -> Option<&mut String> {
        match self.field {
            ContractField::Address => Some(&mut self.target),
            ContractField::Data => {
                self.method = None;
                Some(&mut self.data)
            }
            ContractField::Argument(index) => self.method.as_mut()?.arguments.get_mut(index),
            ContractField::Value => Some(&mut self.value),
            ContractField::Review => None,
        }
    }

    pub fn append(&mut self, text: &str) {
        if self.pending.is_some() {
            return;
        }
        let limit = match self.field {
            ContractField::Address => 42,
            ContractField::Data | ContractField::Argument(_) => 2 + MAX_CALL_BYTES * 2,
            ContractField::Value => 80,
            ContractField::Review => return,
        };
        if text.chars().any(char::is_control) || (matches!(self.field, ContractField::Address | ContractField::Value) && !text.bytes().all(|b| b.is_ascii_graphic())) {
            self.error = Some("Use a single line of text".into());
            return;
        }
        if let ContractField::Argument(_) = self.field
            && let Some(call) = &self.method
            && call.arguments.iter().map(String::len).sum::<usize>() + text.len() > limit
        {
            self.error = Some("Combined argument input exceeds 64 KiB".into());
            return;
        }
        if let Some(input) = self.input() {
            if input.len() + text.len() > limit {
                self.error = Some(format!("Input exceeds {limit} characters"));
                return;
            }
            input.push_str(text);
            self.error = None;
        }
    }

    pub fn request(&self) -> Result<(TransactionPreloadInput, BigUint), String> {
        let chain = self.network.to_chain();
        let target = parse_address(&self.target, chain)
            .filter(|s| s != "0x0000000000000000000000000000000000000000")
            .ok_or("Enter a valid nonzero EVM contract address")?;
        let data = match &self.method {
            Some(call) => call.method.encode(&call.arguments)?,
            None => decode_calldata(&self.data).map_err(|_| "Enter a method signature or complete hexadecimal bytes")?,
        };
        if data.is_empty() {
            return Err("Enter hex calldata including the function selector".into());
        }
        if data.len() > MAX_CALL_BYTES {
            return Err("Calldata exceeds 32 KiB".into());
        }
        let asset = if chain == Chain::Tempo { TEMPO_PATHUSD.clone() } else { Asset::from_chain(chain) };
        let value = if self.value.is_empty() {
            BigUint::ZERO
        } else {
            if !self.value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                return Err("Use a non-negative decimal amount".into());
            }
            BigNumberFormatter::value_from_amount_exact(&self.value, asset.decimals).map_err(|_| "Invalid value or too many decimal places")?
        };
        if value.bits() > 256 || (chain == Chain::Tempo && value != BigUint::ZERO) {
            return Err("Unsupported native value".into());
        }
        let approval = match decode_calldata_kind(chain, &target, &data).map_err(|_| "Malformed approval calldata")? {
            EvmTransactionKind::TokenApproval(approval) => Some(approval),
            _ => None,
        };
        let input_type = TransactionInputType::Generic {
            asset,
            metadata: ApplicationMetadata {
                name: "Execute Contract".into(),
                description: String::new(),
                url: String::new(),
                icon: String::new(),
                source: ApplicationMetadataSource::Local,
            },
            extra: TransferDataExtra {
                to: target.clone(),
                data: Some(data),
                approval,
                ..Default::default()
            },
        };
        Ok((
            TransactionPreloadInput {
                input_type,
                sender_address: self.sender.clone(),
                destination_address: target,
                references: Vec::new(),
            },
            value,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_contract_method_discards_old_arguments_and_accepts_raw_hex() {
        let mut form = ContractForm::new(EVMChain::Ethereum, "0x1111111111111111111111111111111111111111".into());
        form.append("0x2222222222222222222222222222222222222222");
        form.advance(true);
        form.append("setLabel(string)");
        form.advance(true);
        form.append("Alice Smith");
        form.advance(false);
        form.input().unwrap().clear();
        form.append("0xd0e30db0");
        form.advance(true);
        assert!(form.field == ContractField::Value && form.method.is_none());
        let (request, _) = form.request().unwrap();
        assert_eq!(request.input_type.get_generic_data().unwrap().data.as_deref(), Some(&[0xd0, 0xe3, 0x0d, 0xb0][..]));
    }

    #[test]
    fn contract_rejects_invalid_addresses_calldata_and_value() {
        let mut form = ContractForm::new(EVMChain::Ethereum, "0x1111111111111111111111111111111111111111".into());
        form.data = "0xd0e30db0".into();
        for address in ["0x1234", "0x0000000000000000000000000000000000000000"] {
            form.target = address.into();
            assert!(form.request().is_err());
        }
        form.target = "0x2222222222222222222222222222222222222222".into();
        for data in ["0x", "0x123", "0xzz", "0x095ea7b3"] {
            form.data = data.into();
            assert!(form.request().is_err());
        }
        form.data = "ff".repeat(MAX_CALL_BYTES + 1);
        assert!(form.request().is_err());
        form.data = "0xd0e30db0".into();
        for amount in ["-1", "0.0000000000000000001", "1e20", &"9".repeat(80)] {
            form.value = amount.into();
            assert!(form.request().is_err());
        }
        form.network = EVMChain::Tempo;
        form.value = "1".into();
        assert!(form.request().is_err());
        form.value.clear();
        assert_eq!(form.request().unwrap().1, BigUint::ZERO);
    }
}

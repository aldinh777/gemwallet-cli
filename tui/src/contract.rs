use gem_evm::contract_method::ContractMethod;
use gem_evm::transaction::{EvmTransactionKind, decode_calldata, decode_calldata_kind};
use gemstone::address::parse_address;
use gemstone::execution::{accepts_value, uses_hex, validate_execution};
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
    pub network: Chain,
    pub sender: String,
    pub target: String,
    pub data: String,
    pub value: String,
    pub field: ContractField,
    pub error: Option<String>,
    pub pending: Option<tokio::task::JoinHandle<()>>,
}

pub fn execution_labels(chain: Chain) -> (&'static str, &'static str, &'static str) {
    match chain {
        Chain::Cosmos | Chain::Osmosis | Chain::Injective | Chain::Axelar => ("Contract", "Execute JSON", r#"{"claim":{}}"#),
        Chain::Tron => ("Contract", "Method", "Solidity signature or hex calldata"),
        Chain::Near => ("Account", "Call", r#"method {"arg":"value"} (30 TGas)"#),
        Chain::Ton => ("Contract", "Body", "Base64 BOC"),
        Chain::Starknet => ("Contract", "Invoke", "0xselector 0xfelt ..."),
        Chain::Sui => ("Package", "MoveCall", "Transaction JSON v2, one MoveCall"),
        Chain::Aptos => ("Package", "Entry function", "Entry function payload JSON"),
        Chain::InternetComputer => ("Canister", "Update", "method 0x4449444c0000"),
        Chain::Xrp => ("Issuer", "TrustSet", "USD 100 (currency and limit)"),
        Chain::Stellar => ("Issuer/contract", "Trust / invoke", "Asset code or unsigned Soroban XDR"),
        Chain::Cardano => ("Tx ID", "Plutus spend", "Unsigned Conway transaction hex"),
        Chain::Polkadot | Chain::Kusama | Chain::Bittensor => ("Spec version", "SCALE call", "Hex pallet, method and args"),
        Chain::Algorand => ("Application ID", "NoOp", "Hex args separated by spaces, or -"),
        Chain::Solana => ("Program", "Instruction", "Hex data then r:key w:key ..."),
        _ => ("Contract", "Method", "transfer(address,uint256) or 0x… calldata"),
    }
}

impl ContractForm {
    pub fn new(network: Chain, sender: String) -> Self {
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
        let mut form = Self::new(review.chain, review.from_address.clone());
        form.target = extra.to.clone();
        form.method.clone_from(&review.contract_method);
        form.data = match &form.method {
            Some(call) => call.method.signature().into(),
            None if !uses_hex(review.chain) => extra.data_as_str().ok()?.to_string(),
            None => hex::encode_with_0x(extra.data.as_ref()?),
        };
        form.value = BigNumberFormatter::plain_value(&review.value, review.asset.decimals).ok()?;
        form.field = ContractField::Review;
        Some(form)
    }

    pub fn advance(&mut self, forward: bool) {
        use ContractField::*;
        if forward && self.field == Data && self.method.is_none() && (EVMChain::from_chain(self.network).is_some() || self.network == Chain::Tron) && self.data.contains('(') {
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
        let fields: Vec<_> = [Address, Data].into_iter().chain((0..count).map(Argument)).chain(accepts_value(self.network).then_some(Value)).chain([Review]).collect();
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
            ContractField::Address => 128,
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
        let chain = self.network;
        let evm = EVMChain::from_chain(chain).is_some();
        let target = if evm {
            parse_address(&self.target, chain)
                .filter(|s| s != "0x0000000000000000000000000000000000000000")
                .ok_or("Enter a valid nonzero EVM contract address")?
        } else {
            self.target.clone()
        };
        let data = match &self.method {
            Some(call) => call.method.encode(&call.arguments)?,
            None if !uses_hex(chain) => self.data.as_bytes().to_vec(),
            None => decode_calldata(&self.data).map_err(|_| "Enter a method signature or complete hexadecimal bytes")?,
        };
        if !evm {
            validate_execution(chain, &target, &data)?;
        }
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
        if value.bits() > 256 || (!accepts_value(chain) && value != BigUint::ZERO) {
            return Err("Unsupported native value".into());
        }
        let approval = if !evm {
            None
        } else {
            match decode_calldata_kind(chain, &target, &data).map_err(|_| "Malformed approval calldata")? {
                EvmTransactionKind::TokenApproval(approval) => Some(approval),
                _ => None,
            }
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
    fn execution_rejects_misleading_targets_and_hidden_value() {
        let mut form = ContractForm::new(Chain::Aptos, "0x1".into());
        form.target = "0x2".into();
        form.data = r#"{"type":"entry_function_payload","function":"0x1::m::f","arguments":[]}"#.into();
        assert!(form.request().is_err());
        form.target = "0x1".into();
        assert!(form.request().is_ok());
        form.value = "1".into();
        assert!(form.request().is_err());
        form.network = Chain::Starknet;
        form.target = "0x1234".into();
        form.value.clear();
        form.data = "0xabcdef -1".into();
        assert!(form.request().is_err());
        form.data = "0xabcdef 1".into();
        assert!(form.request().is_ok());
        form.network = Chain::Near;
        form.target = "contract.near".into();
        form.data = "call {}".into();
        assert!(form.request().is_ok());
        form.data = "call [".into();
        assert!(form.request().is_err());
    }

    #[test]
    fn execution_signs_local_calls_and_rejects_retargeting() {
        use gem_derivation::derive_account_from_private_key;
        use gemstone::signer::ChainTransactionSigner;
        use primitives::{SignerInput, TransactionFee, TransactionLoadMetadata as M, testkit::signer_mock::TEST_PRIVATE_KEY};
        let sign = |chain: Chain, target: &str, data: &str, metadata: M| {
            let sender = derive_account_from_private_key(&TEST_PRIVATE_KEY, chain).unwrap().address;
            let mut form = ContractForm::new(chain, sender.clone());
            form.target = target.into();
            form.data = data.into();
            let (request, _) = form.request().unwrap_or_else(|e| panic!("{chain}: {e}"));
            let mut input = SignerInput::mock_with_input_type(request.input_type, &sender, target, "0", metadata);
            input.fee = TransactionFee::mock_with_fee(1000);
            input.fee.fee_asset = chain.as_asset_id();
            let signer = ChainTransactionSigner::new(chain);
            let mut changed = input.clone();
            changed.input.destination_address.push('x');
            assert!(signer.sign_input(changed, TEST_PRIVATE_KEY.to_vec().into()).is_err());
            let mut wrong_network = input.clone();
            if let M::Polkadot { genesis_hash, .. } = &mut wrong_network.input.metadata {
                *genesis_hash = format!("0x{}", "00".repeat(32));
                assert!(signer.sign_input(wrong_network, TEST_PRIVATE_KEY.to_vec().into()).is_err());
            }
            let tx = signer.sign_input(input, TEST_PRIVATE_KEY.to_vec().into()).unwrap_or_else(|e| panic!("{chain}: {e:?}"));
            assert_eq!(tx.len(), 1);
            tx[0].data.clone()
        };
        let decode = |s: &str| gem_encoding::decode_base64(s).unwrap();
        let find = |bytes: &[u8], needle: &[u8]| bytes.windows(needle.len()).any(|v| v == needle);
        for (chain, genesis, spec, version) in [
            (Chain::Polkadot, "0x68d56f15f85d3136970ec16946040bc1752654e906147f7e43e9d539d7c3de2f", 2_007_002, 15),
            (Chain::Kusama, "0x48239ef607d7928874027a43a67689209727dfb3d3dc5e5b03a39bdc2eda771a", 2_007_002, 15),
            (Chain::Bittensor, "0x2f0555cc76fc2840a25a6ea3b9637146806f1f44b090c175ffde2a7e5ab36c03", 600, 3),
        ] {
            let metadata = M::Polkadot {
                sequence: 1,
                genesis_hash: genesis.into(),
                block_hash: format!("0x{}", "11".repeat(32)),
                block_number: 10_000_000,
                spec_version: spec,
                transaction_version: version,
                period: 64,
            };
            assert!(sign(chain, &spec.to_string(), "0x000004ab", metadata).ends_with("000004ab"));
        }
        let aptos = sign(Chain::Aptos, "0x1", r#"{"type":"entry_function_payload","function":"0x1::test::claim","arguments":[]}"#, M::Aptos { sequence: 2, data: None });
        assert!(aptos.contains("636c61696d"));
        let ton = sign(Chain::Ton, "EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c", "te6ccgEBAQEAAgAAAA==", M::mock_ton(5, 1700000000));
        assert!(!ton.is_empty());
        for chain in [Chain::Osmosis, Chain::Injective, Chain::Axelar] {
            let contract = derive_account_from_private_key(&TEST_PRIVATE_KEY, chain).unwrap().address;
            let tx = sign(
                chain,
                &contract,
                r#"{"claim":{}}"#,
                M::Cosmos {
                    account_number: 1,
                    sequence: 3,
                    chain_id: chain.network_id().into(),
                },
            );
            assert!(tx.contains("tx_bytes"));
        }
        let cosmos = Chain::Cosmos;
        let msg = r#"{"claim":{"id":1}}"#;
        let encoded = sign(
            cosmos,
            "cosmos19fprlcmzt2axrukx3xacsdpykv40nrdsv9l7jgnfrpwukgteu3zq3t2q9f",
            msg,
            M::Cosmos {
                account_number: 1,
                sequence: 3,
                chain_id: cosmos.network_id().to_string(),
            },
        );
        let response: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        let tx = decode(response["tx_bytes"].as_str().unwrap());
        assert!(find(&tx, b"MsgExecuteContract") && find(&tx, msg.as_bytes()));
        let block = "11111111111111111111111111111111";
        let near = sign(Chain::Near, "contract.near", "claim {}", M::Near { sequence: 3, block_hash: block.into() });
        assert!(find(&decode(&near), b"claim"));
        let sol = sign(Chain::Solana, block, "0x01020304", M::mock_solana(block));
        assert!(find(&decode(&sol), &[1, 2, 3, 4]));
        let algo = sign(Chain::Algorand, "52", "aabb", M::mock_algorand(1));
        assert!(find(&hex::decode(&algo).unwrap(), b"appl"));
        let icp = sign(Chain::InternetComputer, "ryjl3-tyaaa-aaaaa-aaaba-cai", "name 0x4449444c0000", M::InternetComputer { created_at_nanos: 1000 });
        assert!(icp.contains("ryjl3-tyaaa-aaaaa-aaaba-cai"));
        let tron = sign(Chain::Tron, "TXLAQ63Xg1NAzckPwKHvzw7CSEmLMEqcdj", "0x12345678", M::mock_tron());
        assert!(tron.contains("TriggerSmartContract") && tron.contains("12345678"));
        let stellar = sign(
            Chain::Stellar,
            "GDFEKJIFKUZP26SESUHZONAUJZMBSODVN2XBYN4KAGNHB7LX2OIXLPUL",
            "USD",
            M::Stellar {
                sequence: 4,
                is_destination_address_exist: true,
            },
        );
        assert!(find(&decode(&stellar), b"USD"));
        let xrp = sign(
            Chain::Xrp,
            "rHb9CJAWyB4rj91VRWn96DkukG4bwdtyTh",
            "USD 50",
            M::Xrp {
                sequence: 1,
                block_number: 55,
                is_destination_address_exist: true,
                is_destination_tag_required: false,
            },
        );
        assert!(xrp.to_ascii_lowercase().starts_with("120014"));
    }

    #[test]
    fn editing_contract_method_discards_old_arguments_and_accepts_raw_hex() {
        let mut form = ContractForm::new(Chain::Ethereum, "0x1111111111111111111111111111111111111111".into());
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
        let mut form = ContractForm::new(Chain::Ethereum, "0x1111111111111111111111111111111111111111".into());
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
        form.network = Chain::Tempo;
        form.value = "1".into();
        assert!(form.request().is_err());
        form.value.clear();
        assert_eq!(form.request().unwrap().1, BigUint::ZERO);
    }
}

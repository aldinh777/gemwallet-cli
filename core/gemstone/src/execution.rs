use crate::address::validate_address;
use gem_cardano::plutus::spend;
use gem_cosmos::address::CosmosAddress;
use gem_icp::address::canister_bytes;
use gem_starknet::contract::unsigned_felt;
use gem_stellar::soroban::invocation;
use gem_sui::{
    models::TxOutput,
    tx_builder::decode_transaction,
    types::{Address, Command, Transaction, TransactionKind},
};
use gem_ton::tvm::BagOfCells;
use primitives::TransactionLoadInput;
use primitives::TransactionLoadMetadata;
use primitives::{Chain, EVMChain, chain_cosmos::CosmosChain, hex};
use serde_json::Value;

pub fn execution_details(input: &TransactionLoadInput) -> Result<Vec<String>, String> {
    let mut lines = vec![];
    match input.input_type.get_asset().chain() {
        Chain::Polkadot | Chain::Kusama | Chain::Bittensor => {
            let extra = input.get_data_extra()?;
            let Some([pallet, call, args @ ..]) = extra.data.as_deref() else {
                return Err("Missing SCALE call".into());
            };
            lines.push(format!("Pallet {pallet}, call {call}, {} argument bytes", args.len()));
        }
        Chain::Stellar if input.destination_address.starts_with('C') => {
            let tx = invocation(input).map_err(|e| e.to_string())?;
            lines.push(format!("Soroban {:?}", tx.operations[0].body));
            lines.push(format!("Conditions {:?}, memo {:?}", tx.cond, tx.memo));
        }
        Chain::Cardano => {
            let tx = spend(input).map_err(|e| e.to_string())?;
            let b = &tx.transaction_body;
            lines.push(format!("Input {}#{}", b.inputs[0].transaction_id, b.inputs[0].index));
            lines.push(format!("Collateral {:?} ({} lovelace at risk)", b.collateral, b.total_collateral.unwrap_or_default()));
            lines.push(format!("Payouts to sender {:?}, expires at slot {:?}", b.outputs, b.ttl));
            lines.push(format!("Redeemers {:?}", tx.transaction_witness_set.redeemer));
        }
        Chain::Sui => {
            let TransactionLoadMetadata::Sui { message_bytes } = &input.metadata else {
                return Err("Missing Sui transaction".into());
            };
            let (encoded, digest) = message_bytes.split_once('_').ok_or("Missing Sui digest")?;
            let tx: Transaction = decode_transaction(encoded).map_err(|_| "Invalid Sui transaction")?;
            let TransactionKind::ProgrammableTransaction(program) = &tx.kind;
            let [Command::MoveCall(call)] = program.commands.as_slice() else {
                return Err("Expected one MoveCall".into());
            };
            let sender = input.sender_address.parse::<Address>().map_err(|_| "Invalid Sui sender")?;
            let target = input.destination_address.parse::<Address>().map_err(|_| "Invalid Sui package")?;
            let extra = input.get_data_extra()?;
            let request = object(extra.data_as_str()?)?;
            let method = &request["commands"][0]["MoveCall"];
            if method["module"] != call.module.to_string() || method["function"] != call.function.to_string() {
                return Err("Sui method differs from the request".into());
            }
            let output = TxOutput::from_tx(&tx).map_err(|_| "Cannot verify Sui transaction")?;
            if tx.sender != sender || tx.gas_payment.owner != sender || call.package != target || hex::encode(&output.hash) != digest || output.base64_encoded() != encoded {
                return Err("Unexpected Sui sender, package or transaction digest".into());
            }
            lines.push(format!("Resolved {}::{}::{} {:?} {:?}", call.package, call.module, call.function, call.type_arguments, call.arguments));
            lines.push(format!("Inputs {:?}", program.inputs));
            lines.push(format!("Gas budget {} MIST, price {}", tx.gas_payment.budget, tx.gas_payment.price));
        }
        _ => {}
    }
    Ok(lines)
}

pub fn supports_execution(chain: Chain) -> bool {
    EVMChain::from_chain(chain).is_some()
        || matches!(
            chain,
            Chain::Cardano
                | Chain::Tron
                | Chain::Cosmos
                | Chain::Osmosis
                | Chain::Axelar
                | Chain::Injective
                | Chain::Near
                | Chain::Starknet
                | Chain::Ton
                | Chain::Aptos
                | Chain::Sui
                | Chain::Solana
                | Chain::Algorand
                | Chain::Polkadot
                | Chain::Kusama
                | Chain::Bittensor
                | Chain::InternetComputer
                | Chain::Xrp
                | Chain::Stellar
        )
}

pub fn accepts_value(chain: Chain) -> bool {
    chain != Chain::Tempo && (EVMChain::from_chain(chain).is_some() || matches!(chain, Chain::Tron | Chain::Cosmos | Chain::Osmosis | Chain::Axelar | Chain::Injective | Chain::Near | Chain::Ton))
}

pub fn uses_hex(chain: Chain) -> bool {
    EVMChain::from_chain(chain).is_some() || matches!(chain, Chain::Cardano | Chain::Tron | Chain::Polkadot | Chain::Kusama | Chain::Bittensor)
}

fn object(text: &str) -> Result<Value, &'static str> {
    let obj: Value = serde_json::from_str(text).map_err(|_| "Invalid JSON")?;
    if !obj.is_object() {
        return Err("Expected a JSON object");
    }
    Ok(obj)
}

pub fn validate_execution(chain: Chain, target: &str, data: &[u8]) -> Result<(), &'static str> {
    if !supports_execution(chain) || target.is_empty() || data.is_empty() || data.len() > 32768 {
        return Err("Invalid execution request");
    }
    let valid = match chain {
        Chain::Cosmos | Chain::Osmosis | Chain::Axelar | Chain::Injective => CosmosChain::from_chain(chain).is_some_and(|c| CosmosAddress::is_contract(target, c)),
        Chain::Algorand | Chain::Polkadot | Chain::Kusama | Chain::Bittensor => target.parse::<u64>().is_ok_and(|v| v > 0 && v.to_string() == target),
        Chain::Cardano => target.len() == 64 && target.bytes().all(|b| b.is_ascii_hexdigit()),
        Chain::Stellar if target.starts_with('C') => target.len() == 56,
        Chain::InternetComputer => canister_bytes(target).is_ok(),
        Chain::Aptos | Chain::Sui => target.strip_prefix("0x").is_some_and(|v| !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_hexdigit())),
        _ => validate_address(target, chain),
    };
    if !valid {
        return Err("Invalid target for this network");
    }
    if uses_hex(chain) {
        return if data.len() < if chain == Chain::Tron { 4 } else { 2 } { Err("Missing call selector") } else { Ok(()) };
    }
    let text = std::str::from_utf8(data).map_err(|_| "Invalid call data")?;
    if text.chars().any(char::is_control) {
        return Err("Use single-line call data");
    }
    match chain {
        Chain::Cosmos | Chain::Osmosis | Chain::Axelar | Chain::Injective => {
            if object(text)?.as_object().is_none_or(|o| o.len() != 1) {
                return Err("Enter one CosmWasm execute message");
            }
        }
        Chain::Near | Chain::InternetComputer => {
            let (method, args) = text.split_once(' ').ok_or("Enter method followed by arguments")?;
            if method.is_empty() || !method.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Err("Invalid method");
            }
            if chain == Chain::Near {
                object(args)?;
            } else if !hex::decode(args.strip_prefix("0x").unwrap_or(args)).is_ok_and(|a| a.starts_with(b"DIDL")) {
                return Err("Expected hexadecimal Candid arguments");
            }
        }
        Chain::Starknet => {
            if unsigned_felt(target).is_none() || text.trim().is_empty() || text.split_ascii_whitespace().any(|s| unsigned_felt(s).is_none()) {
                return Err("Expected a selector and space-separated felts");
            }
        }
        Chain::Ton => {
            BagOfCells::parse_base64_root(text).map_err(|_| "Invalid base64 TON payload")?;
        }
        Chain::Aptos => {
            let payload = object(text)?;
            if payload["type"] != "entry_function_payload" || !payload["function"].as_str().is_some_and(|f| f.split("::").next() == Some(target) && f.split("::").count() == 3) {
                return Err("Expected an entry function for the selected package");
            }
        }
        Chain::Sui => {
            let tx = object(text)?;
            if tx["version"] != 2 || !tx["gasData"].is_null() || tx["commands"].as_array().is_none_or(|c| c.len() != 1 || c[0].as_object().is_none_or(|o| o.len() != 1) || c[0]["MoveCall"]["package"] != target) {
                return Err("Use a v2 transaction with one MoveCall for this package and no gasData");
            }
        }
        Chain::Xrp => {
            let (code, limit) = text.split_once(' ').ok_or("Expected currency and limit")?;
            if !matches!(code.len(), 3 | 40)
                || code == "XRP"
                || !code.bytes().all(|b| if code.len() == 40 { b.is_ascii_hexdigit() } else { b.is_ascii_alphanumeric() })
                || !limit.bytes().any(|b| b.is_ascii_digit())
                || !limit.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                || limit.replace('.', "").len() > 16
                || limit.matches('.').count() > 1
            {
                return Err("Invalid currency or trust limit");
            }
        }
        Chain::Stellar if target.starts_with('C') => {}
        Chain::Stellar => {
            if text.len() > 12 || !text.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err("Expected a Stellar asset code");
            }
        }
        Chain::Algorand => {
            if text != "-" && (text.trim().is_empty() || text.split_ascii_whitespace().any(|s| hex::decode(s.strip_prefix("0x").unwrap_or(s)).is_err())) {
                return Err("Use hex arguments or - for none");
            }
        }
        Chain::Solana => {
            let mut fields = text.split_ascii_whitespace();
            let bytes = fields.next().ok_or("Missing instruction")?;
            if hex::decode(bytes.strip_prefix("0x").unwrap_or(bytes)).is_err() || fields.any(|f| !f.split_once(':').is_some_and(|(mode, key)| matches!(mode, "r" | "w") && validate_address(key, chain))) {
                return Err("Expected hex followed by r:key or w:key accounts");
            }
        }
        _ => return Err("Unsupported execution network"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gem_sui::types::{GasPayment, Identifier, MoveCall, ProgrammableTransaction, TransactionExpiration};
    use primitives::{Asset, TransactionInputType, TransferDataExtra};

    #[test]
    fn execution_sui_checks_resolved_package_method_and_digest() {
        let address = Address::new([1; 32]);
        let method = MoveCall {
            package: address,
            module: Identifier::new("vault").unwrap(),
            function: Identifier::new("deposit").unwrap(),
            type_arguments: vec![],
            arguments: vec![],
        };
        let tx = Transaction {
            sender: address,
            kind: TransactionKind::ProgrammableTransaction(ProgrammableTransaction {
                inputs: vec![],
                commands: vec![Command::MoveCall(method)],
            }),
            gas_payment: GasPayment {
                objects: vec![],
                owner: address,
                price: 1,
                budget: 2000,
            },
            expiration: TransactionExpiration::None,
        };
        let output = TxOutput::from_tx(&tx).unwrap();
        let data = serde_json::json!({"version":2,"inputs":[],"commands":[{"MoveCall":{"package":address.to_string(),"module":"vault","function":"deposit"}}]}).to_string();
        validate_execution(Chain::Sui, &address.to_string(), data.as_bytes()).unwrap();
        let generic = TransactionInputType::mock_generic(
            Asset::from_chain(Chain::Sui),
            TransferDataExtra {
                to: address.to_string(),
                data: Some(data.into_bytes()),
                ..Default::default()
            },
        );
        let mut input = TransactionLoadInput::mock_with_input_type(generic);
        input.sender_address = address.to_string();
        input.destination_address = address.to_string();
        input.metadata = TransactionLoadMetadata::Sui {
            message_bytes: format!("{}_{}", output.base64_encoded(), hex::encode(&output.hash)),
        };
        assert!(execution_details(&input).unwrap()[0].contains("vault::deposit"));
        input.destination_address = Address::ZERO.to_string();
        assert!(execution_details(&input).is_err());
        input.destination_address = address.to_string();
        let TransactionLoadMetadata::Sui { message_bytes } = &mut input.metadata else { panic!() };
        message_bytes.push('1');
        assert!(execution_details(&input).is_err());
    }
}

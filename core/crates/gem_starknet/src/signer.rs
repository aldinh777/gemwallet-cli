use num_bigint::BigUint;
use primitives::{ChainSigner, SignerError, SignerInput};
use starknet_crypto::{Felt, poseidon_hash_many, rfc6979_generate_k, sign};

use crate::address::{SN_MAIN_CHAIN_ID, STRK_TOKEN_CONTRACT, StarknetAccountType, StarknetAddress, format_felt, format_felt_compact, parse_felt, stark_public_key};
use crate::contract::unsigned_felt;
use crate::model::{
    DEPLOY_L1_DATA_GAS_BOUND, DEPLOY_L2_GAS_BOUND, INVOKE_L1_DATA_GAS_BOUND, INVOKE_L2_GAS_BOUND, StarknetBroadcastedDeployAccountV3, StarknetBroadcastedInvokeV3, StarknetResourceBound, StarknetResourceBoundsMapping, StarknetSignedBundle,
    parse_felt_u128,
};

fn prefix_invoke() -> Felt {
    Felt::from_bytes_be_slice(b"invoke")
}

fn prefix_deploy_account() -> Felt {
    Felt::from_bytes_be_slice(b"deploy_account")
}
// starknet_keccak("transfer")
const TRANSFER_SELECTOR: &str = "0x83afd3f4caedc6eebf44246fe54e38c95e3179a5ec9ea81740eca5b482d12e";
const DEFAULT_UNIT_PRICE: u128 = 50_000_000_000;

#[derive(Default)]
pub struct StarknetChainSigner;

impl ChainSigner for StarknetChainSigner {
    fn sign_data(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        let extra = input.input_type.get_generic_data().map_err(SignerError::invalid_input)?;
        if extra.to != input.destination_address || input.value != BigUint::ZERO {
            return SignerError::invalid_input_err("Invalid Starknet call");
        }
        let target = StarknetAddress::try_parse(&extra.to).ok_or_else(|| SignerError::invalid_input("Invalid Starknet contract"))?;
        let call = extra.data_as_str().map_err(SignerError::invalid_input)?;
        let mut fields = call.split_ascii_whitespace().map(|v| unsigned_felt(v).ok_or_else(|| SignerError::invalid_input("Expected an unsigned Starknet felt")));
        let selector = fields.next().ok_or_else(|| SignerError::invalid_input("Missing selector"))??;
        let args = fields.collect::<Result<Vec<_>, _>>()?;
        let ctx = parse_signing_context(input, private_key)?;
        if !ctx.is_deployed {
            return SignerError::invalid_input_err("Deploy the account first");
        }
        sign_invoke(ctx, target, selector, &args)
    }

    fn sign_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        sign_erc20_transfer(input, STRK_TOKEN_CONTRACT, private_key)
    }

    fn sign_token_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        let token_contract = input.input_type.get_asset().id.get_token_id()?;
        sign_erc20_transfer(input, token_contract, private_key)
    }

    fn sign_account_action(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        sign_account_activate(input, private_key)
    }
}

struct StarknetSigningContext {
    owner_priv: Felt,
    owner_pub: Felt,
    sender: StarknetAddress,
    chain_id: Felt,
    account_type: StarknetAccountType,
    nonce: u64,
    is_deployed: bool,
    l1_price: u128,
    l2_price: u128,
    l1_data_price: u128,
}

fn parse_signing_context(input: &SignerInput, private_key: &[u8]) -> Result<StarknetSigningContext, SignerError> {
    let primitives::TransactionLoadMetadata::Starknet {
        nonce,
        chain_id,
        is_deployed,
        class_hash,
        l1_gas_price,
        l2_gas_price,
        l1_data_gas_price,
    } = &input.input.metadata
    else {
        return Err(SignerError::invalid_input("expected Starknet transaction metadata"));
    };

    let owner_priv = private_key_to_felt(private_key)?;
    let owner_pub = stark_public_key(private_key).map_err(SignerError::invalid_input)?;
    let sender = StarknetAddress::try_parse(&input.input.sender_address).ok_or_else(|| SignerError::invalid_input("invalid Starknet sender address"))?;
    let account_type = StarknetAccountType::for_address(owner_pub, &sender).ok_or_else(|| SignerError::invalid_input("private key does not match Starknet sender address"))?;
    let expected_class = if *is_deployed { account_type.deployed_class_hash() } else { account_type.class_hash() };
    if parse_felt(class_hash).map_err(SignerError::invalid_input)? != expected_class {
        return Err(SignerError::invalid_input("unexpected Starknet account class"));
    }
    let chain_id = parse_felt(chain_id).map_err(SignerError::invalid_input)?;
    if chain_id != Felt::from_hex_unchecked(SN_MAIN_CHAIN_ID) {
        return Err(SignerError::invalid_input("unexpected Starknet chain ID"));
    }

    Ok(StarknetSigningContext {
        owner_priv,
        owner_pub,
        sender,
        chain_id,
        account_type,
        nonce: *nonce,
        is_deployed: *is_deployed,
        l1_price: bump_price(parse_felt_u128(l1_gas_price).unwrap_or(100_000_000_000_000)),
        l2_price: bump_price(parse_felt_u128(l2_gas_price).unwrap_or(DEFAULT_UNIT_PRICE)),
        l1_data_price: bump_price(parse_felt_u128(l1_data_gas_price).unwrap_or(DEFAULT_UNIT_PRICE)),
    })
}

fn build_deploy_account_v3(ctx: &StarknetSigningContext) -> Result<StarknetBroadcastedDeployAccountV3, SignerError> {
    let deploy_bounds = ResourceParams {
        tip: 0,
        l1_gas: 0,
        l1_gas_price: ctx.l1_price,
        l2_gas: DEPLOY_L2_GAS_BOUND,
        l2_gas_price: ctx.l2_price,
        l1_data_gas: DEPLOY_L1_DATA_GAS_BOUND,
        l1_data_gas_price: ctx.l1_data_price,
    };
    let class_hash = ctx.account_type.class_hash();
    let constructor_calldata = ctx.account_type.constructor_calldata(ctx.owner_pub);
    let deploy_hash = compute_deploy_account_v3_hash(ctx.sender.felt(), &deploy_bounds, ctx.chain_id, Felt::ZERO, &constructor_calldata, class_hash, ctx.owner_pub);
    let mut deploy_sig = sign_stark(&ctx.owner_priv, &deploy_hash)?;
    if ctx.account_type == StarknetAccountType::Braavos {
        let mut configuration = [Felt::ZERO; 11];
        configuration[0] = ctx.account_type.deployed_class_hash();
        configuration[10] = ctx.chain_id;
        deploy_sig.extend(configuration.iter().map(format_felt_compact));
        deploy_sig.extend(sign_stark(&ctx.owner_priv, &poseidon_hash_many(&configuration))?);
    }
    Ok(StarknetBroadcastedDeployAccountV3 {
        tx_type: "DEPLOY_ACCOUNT".to_string(),
        version: "0x3".to_string(),
        signature: deploy_sig,
        nonce: "0x0".to_string(),
        contract_address_salt: format_felt_compact(&ctx.owner_pub),
        constructor_calldata: constructor_calldata.iter().map(format_felt_compact).collect(),
        class_hash: format_felt_compact(&class_hash),
        resource_bounds: deploy_bounds.to_rpc_mapping(),
        tip: "0x0".to_string(),
        paymaster_data: vec![],
        nonce_data_availability_mode: "L1".to_string(),
        fee_data_availability_mode: "L1".to_string(),
    })
}

fn sign_account_activate(input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
    if !matches!(
        input.input.input_type,
        primitives::TransactionInputType::Account {
            account_type: primitives::AccountDataType::Activate,
            ..
        }
    ) {
        return Err(SignerError::invalid_input("unsupported Starknet account action"));
    }
    let ctx = parse_signing_context(input, private_key)?;
    if ctx.is_deployed {
        return Err(SignerError::invalid_input("Starknet account is already deployed"));
    }
    if ctx.nonce != 0 {
        return Err(SignerError::invalid_input("Starknet account deployment requires nonce 0"));
    }

    let deploy = build_deploy_account_v3(&ctx)?;
    let bundle = StarknetSignedBundle { deploy_account: Some(deploy), invoke: None };
    serde_json::to_string(&bundle).map_err(|e| SignerError::signing_error(e.to_string()))
}

fn sign_erc20_transfer(input: &SignerInput, token_contract: &str, private_key: &[u8]) -> Result<String, SignerError> {
    let ctx = parse_signing_context(input, private_key)?;
    let recipient = StarknetAddress::try_parse(&input.input.destination_address).ok_or_else(|| SignerError::invalid_input("invalid Starknet recipient address"))?;
    let token_addr = StarknetAddress::try_parse(token_contract).ok_or_else(|| SignerError::invalid_input("invalid Starknet token contract address"))?;

    let (amount_low, amount_high) = split_u256(&input.value)?;
    let transfer_selector = parse_felt(TRANSFER_SELECTOR).map_err(SignerError::signing_error)?;
    sign_invoke(ctx, token_addr, transfer_selector, &[recipient.felt(), amount_low, amount_high])
}

fn sign_invoke(ctx: StarknetSigningContext, target: StarknetAddress, selector: Felt, args: &[Felt]) -> Result<String, SignerError> {
    let (deploy_account, invoke_nonce) = if ctx.is_deployed { (None, ctx.nonce) } else { (Some(build_deploy_account_v3(&ctx)?), ctx.nonce.max(1)) };
    let mut calldata = vec![Felt::ONE, target.felt(), selector];
    let count = Felt::from(args.len() as u64);
    if ctx.account_type == StarknetAccountType::Okx {
        calldata.extend([Felt::ZERO, count]);
    }
    calldata.push(count);
    calldata.extend_from_slice(args);

    let invoke_bounds = ResourceParams {
        tip: 0,
        l1_gas: 0,
        l1_gas_price: ctx.l1_price,
        l2_gas: INVOKE_L2_GAS_BOUND,
        l2_gas_price: ctx.l2_price,
        l1_data_gas: INVOKE_L1_DATA_GAS_BOUND,
        l1_data_gas_price: ctx.l1_data_price,
    };
    let nonce_felt = Felt::from(invoke_nonce);
    let invoke_hash = compute_invoke_v3_hash(ctx.sender.felt(), &invoke_bounds, ctx.chain_id, nonce_felt, &calldata);
    let invoke_sig = sign_stark(&ctx.owner_priv, &invoke_hash)?;

    let invoke = StarknetBroadcastedInvokeV3 {
        tx_type: "INVOKE".to_string(),
        sender_address: format_felt(&ctx.sender.felt()),
        calldata: calldata.iter().map(format_felt_compact).collect(),
        version: "0x3".to_string(),
        signature: invoke_sig,
        nonce: format_felt_compact(&nonce_felt),
        resource_bounds: invoke_bounds.to_rpc_mapping(),
        tip: "0x0".to_string(),
        paymaster_data: vec![],
        account_deployment_data: vec![],
        nonce_data_availability_mode: "L1".to_string(),
        fee_data_availability_mode: "L1".to_string(),
    };

    let bundle = StarknetSignedBundle { deploy_account, invoke: Some(invoke) };
    serde_json::to_string(&bundle).map_err(|e| SignerError::signing_error(e.to_string()))
}

struct ResourceParams {
    tip: u64,
    l1_gas: u128,
    l1_gas_price: u128,
    l2_gas: u128,
    l2_gas_price: u128,
    l1_data_gas: u128,
    l1_data_gas_price: u128,
}

impl ResourceParams {
    fn fee_hash(&self) -> Felt {
        let mut l1_buf = [0, 0, b'L', b'1', b'_', b'G', b'A', b'S', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        l1_buf[8..16].copy_from_slice(&(self.l1_gas as u64).to_be_bytes());
        l1_buf[16..32].copy_from_slice(&self.l1_gas_price.to_be_bytes());

        let mut l2_buf = [0, 0, b'L', b'2', b'_', b'G', b'A', b'S', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        l2_buf[8..16].copy_from_slice(&(self.l2_gas as u64).to_be_bytes());
        l2_buf[16..32].copy_from_slice(&self.l2_gas_price.to_be_bytes());

        let mut data_buf = [0, b'L', b'1', b'_', b'D', b'A', b'T', b'A', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        data_buf[8..16].copy_from_slice(&(self.l1_data_gas as u64).to_be_bytes());
        data_buf[16..32].copy_from_slice(&self.l1_data_gas_price.to_be_bytes());

        poseidon_hash_many(&[Felt::from(self.tip), Felt::from_bytes_be(&l1_buf), Felt::from_bytes_be(&l2_buf), Felt::from_bytes_be(&data_buf)])
    }

    fn to_rpc_mapping(&self) -> StarknetResourceBoundsMapping {
        StarknetResourceBoundsMapping {
            l1_gas: StarknetResourceBound {
                max_amount: format!("0x{:x}", self.l1_gas),
                max_price_per_unit: format!("0x{:x}", self.l1_gas_price),
            },
            l2_gas: StarknetResourceBound {
                max_amount: format!("0x{:x}", self.l2_gas),
                max_price_per_unit: format!("0x{:x}", self.l2_gas_price),
            },
            l1_data_gas: StarknetResourceBound {
                max_amount: format!("0x{:x}", self.l1_data_gas),
                max_price_per_unit: format!("0x{:x}", self.l1_data_gas_price),
            },
        }
    }
}

fn compute_invoke_v3_hash(sender: Felt, bounds: &ResourceParams, chain_id: Felt, nonce: Felt, calldata: &[Felt]) -> Felt {
    let empty_hash = poseidon_hash_many(&[]);
    poseidon_hash_many(&[
        prefix_invoke(),
        Felt::THREE,
        sender,
        bounds.fee_hash(),
        empty_hash, // paymaster_data
        chain_id,
        nonce,
        Felt::ZERO, // L1 DA modes for nonce & fee
        empty_hash, // account_deployment_data
        poseidon_hash_many(calldata),
    ])
}

fn compute_deploy_account_v3_hash(contract_address: Felt, bounds: &ResourceParams, chain_id: Felt, nonce: Felt, constructor_calldata: &[Felt], class_hash: Felt, salt: Felt) -> Felt {
    let empty_hash = poseidon_hash_many(&[]);
    poseidon_hash_many(&[
        prefix_deploy_account(),
        Felt::THREE,
        contract_address,
        bounds.fee_hash(),
        empty_hash, // paymaster_data
        chain_id,
        nonce,
        Felt::ZERO, // L1 DA modes
        poseidon_hash_many(constructor_calldata),
        class_hash,
        salt,
    ])
}

fn sign_stark(owner_priv: &Felt, tx_hash: &Felt) -> Result<Vec<String>, SignerError> {
    let k = rfc6979_generate_k(tx_hash, owner_priv, None);
    let sig = sign(owner_priv, tx_hash, &k).map_err(|e| SignerError::signing_error(format!("starknet ECDSA sign failed: {e}")))?;
    Ok(vec![format_felt_compact(&sig.r), format_felt_compact(&sig.s)])
}

fn private_key_to_felt(private_key: &[u8]) -> Result<Felt, SignerError> {
    if private_key.is_empty() || private_key.len() > 32 {
        return Err(SignerError::invalid_input("invalid starknet private key length"));
    }
    let mut padded = [0u8; 32];
    padded[32 - private_key.len()..].copy_from_slice(private_key);
    let felt = Felt::from_bytes_be(&padded);
    if felt == Felt::ZERO {
        return Err(SignerError::invalid_input("starknet private key cannot be zero"));
    }
    Ok(felt)
}

fn split_u256(value: &BigUint) -> Result<(Felt, Felt), SignerError> {
    let mask = (BigUint::from(1u8) << 128u32) - 1u32;
    let low_big = value & &mask;
    let high_big = value >> 128u32;
    let low = Felt::from_bytes_be_slice(&low_big.to_bytes_be());
    let high = Felt::from_bytes_be_slice(&high_big.to_bytes_be());
    Ok((low, high))
}

fn bump_price(price: u128) -> u128 {
    price.saturating_mul(150) / 100
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::{OPENZEPPELIN_ACCOUNT_CLASS_HASH, grind_key, openzeppelin_address_from_public_key};
    use primitives::{Asset, Chain, FeePriority, FeeRate, GasPriceType, TransactionFee, TransactionInputType, TransactionLoadInput, TransactionLoadMetadata, TransferDataExtra};
    use starknet_crypto::verify;

    #[test]
    fn test_starknet_sign_undeployed_accounts() {
        for (kind, constructor_len, deploy_signature_len, call_tail) in [
            (StarknetAccountType::OpenZeppelin, 1, 2, vec!["0x3"]),
            (StarknetAccountType::Argent, 3, 2, vec!["0x3"]),
            (StarknetAccountType::Braavos, 1, 15, vec!["0x3"]),
            (StarknetAccountType::Okx, 5, 2, vec!["0x0", "0x3", "0x3"]),
        ] {
            assert_undeployed_transfer(kind, constructor_len, deploy_signature_len, &call_tail);
        }
    }

    fn assert_undeployed_transfer(kind: StarknetAccountType, constructor_len: usize, deploy_signature_len: usize, call_tail: &[&str]) {
        let seed = [0x22u8; 32];
        let priv_bytes = grind_key(&seed).unwrap();
        let pub_felt = stark_public_key(&priv_bytes).unwrap();
        let sender = kind.address(pub_felt).encode();

        let mut input = SignerInput {
            input: TransactionLoadInput {
                input_type: TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Starknet) },
                sender_address: sender.clone(),
                destination_address: sender.clone(),
                value: BigUint::ZERO,
                gas_price: GasPriceType::regular(10_000_000_000_000_000u128),
                memo: None,
                is_max_value: false,
                metadata: TransactionLoadMetadata::Starknet {
                    nonce: 0,
                    chain_id: SN_MAIN_CHAIN_ID.to_string(),
                    is_deployed: false,
                    class_hash: format_felt_compact(&kind.class_hash()),
                    l1_gas_price: "0x405eb5ab5c0a".to_string(),
                    l2_gas_price: "0x7ba80b6b0".to_string(),
                    l1_data_gas_price: "0xdd6b8386a".to_string(),
                },
            },
            fee: TransactionFee {
                fee: num_bigint::BigInt::from(10_000_000_000_000_000u128),
                gas_price_type: FeeRate::new(FeePriority::Normal, GasPriceType::regular(10_000_000_000_000_000u128)).gas_price_type,
                gas_limit: num_bigint::BigInt::from(2_000_000u64),
                options: Default::default(),
                fee_asset: Chain::Starknet.as_asset_id(),
            },
        };

        let signed = StarknetChainSigner.sign_transfer(&input, &priv_bytes).unwrap();
        let bundle: StarknetSignedBundle = serde_json::from_str(&signed).unwrap();
        let deploy = bundle.deploy_account.expect("undeployed account must generate deploy_account");
        let invoke = bundle.invoke.expect("transfer must generate invoke");
        assert_eq!(deploy.nonce, "0x0");
        assert_eq!(deploy.constructor_calldata.len(), constructor_len);
        assert_eq!(deploy.signature.len(), deploy_signature_len);
        assert_eq!(parse_felt(&deploy.class_hash).unwrap(), kind.class_hash());
        assert_eq!(invoke.nonce, "0x1");
        assert_eq!(invoke.signature.len(), 2);
        assert_eq!(&invoke.calldata[3..invoke.calldata.len() - 3], call_tail);

        let r = parse_felt(&invoke.signature[0]).unwrap();
        let s = parse_felt(&invoke.signature[1]).unwrap();
        let invoke_bounds = ResourceParams {
            tip: 0,
            l1_gas: 0,
            l1_gas_price: bump_price(parse_felt_u128("0x405eb5ab5c0a").unwrap()),
            l2_gas: INVOKE_L2_GAS_BOUND,
            l2_gas_price: bump_price(parse_felt_u128("0x7ba80b6b0").unwrap()),
            l1_data_gas: INVOKE_L1_DATA_GAS_BOUND,
            l1_data_gas_price: bump_price(parse_felt_u128("0xdd6b8386a").unwrap()),
        };
        let calldata: Vec<Felt> = invoke.calldata.iter().map(|c| parse_felt(c).unwrap()).collect();
        let invoke_hash = compute_invoke_v3_hash(parse_felt(&sender).unwrap(), &invoke_bounds, parse_felt(SN_MAIN_CHAIN_ID).unwrap(), Felt::ONE, &calldata);
        assert!(verify(&pub_felt, &invoke_hash, &r, &s).unwrap());
        let TransactionLoadMetadata::Starknet { is_deployed, nonce, class_hash, .. } = &mut input.input.metadata else {
            unreachable!()
        };
        *is_deployed = true;
        *nonce = 1;
        *class_hash = format_felt_compact(&kind.deployed_class_hash());
        let existing: StarknetSignedBundle = serde_json::from_str(&StarknetChainSigner.sign_transfer(&input, &priv_bytes).unwrap()).unwrap();
        assert!(existing.deploy_account.is_none());
        assert_eq!(existing.invoke.unwrap().calldata, invoke.calldata);
        let mut call = input.clone();
        call.input.input_type = TransactionInputType::mock_generic(
            Asset::from_chain(Chain::Starknet),
            TransferDataExtra {
                to: sender.clone(),
                data: Some(b"0xabc 42".to_vec()),
                ..Default::default()
            },
        );
        let signed: StarknetSignedBundle = serde_json::from_str(&StarknetChainSigner.sign_data(&call, &priv_bytes).unwrap()).unwrap();
        let calldata = signed.invoke.unwrap().calldata;
        assert_eq!(calldata[2], "0xabc");
        assert_eq!(&calldata[calldata.len() - 2..], ["0x1", "0x2a"]);

        let TransactionLoadMetadata::Starknet { class_hash, .. } = &mut input.input.metadata else { unreachable!() };
        *class_hash = "0x1".to_string();
        assert!(StarknetChainSigner.sign_transfer(&input, &priv_bytes).is_err());
    }

    #[test]
    fn test_starknet_sign_account_action_activate() {
        let seed = [0x33u8; 32];
        let priv_bytes = grind_key(&seed).unwrap();
        let pub_felt = stark_public_key(&priv_bytes).unwrap();
        let sender = openzeppelin_address_from_public_key(pub_felt);

        let make_input = |is_deployed: bool| SignerInput {
            input: TransactionLoadInput {
                input_type: TransactionInputType::Account {
                    asset: Asset::from_chain(Chain::Starknet),
                    account_type: primitives::AccountDataType::Activate,
                },
                sender_address: sender.clone(),
                destination_address: sender.clone(),
                value: BigUint::from(0u32),
                gas_price: GasPriceType::regular(10_000_000_000_000_000u128),
                memo: None,
                is_max_value: false,
                metadata: TransactionLoadMetadata::Starknet {
                    nonce: 0,
                    chain_id: SN_MAIN_CHAIN_ID.to_string(),
                    is_deployed,
                    class_hash: OPENZEPPELIN_ACCOUNT_CLASS_HASH.to_string(),
                    l1_gas_price: "0x405eb5ab5c0a".to_string(),
                    l2_gas_price: "0x7ba80b6b0".to_string(),
                    l1_data_gas_price: "0xdd6b8386a".to_string(),
                },
            },
            fee: TransactionFee {
                fee: num_bigint::BigInt::from(10_000_000_000_000_000u128),
                gas_price_type: GasPriceType::regular(10_000_000_000_000_000u128),
                gas_limit: num_bigint::BigInt::from(DEPLOY_L2_GAS_BOUND + DEPLOY_L1_DATA_GAS_BOUND),
                options: Default::default(),
                fee_asset: Chain::Starknet.as_asset_id(),
            },
        };

        let signed = StarknetChainSigner.sign_account_action(&make_input(false), &priv_bytes).unwrap();
        let bundle: StarknetSignedBundle = serde_json::from_str(&signed).unwrap();
        assert!(bundle.invoke.is_none());
        let deploy = bundle.deploy_account.expect("activate must generate deploy_account");
        assert_eq!(deploy.nonce, "0x0");
        assert_eq!(deploy.constructor_calldata.len(), 1);
        assert_eq!(deploy.signature.len(), 2);

        let r = parse_felt(&deploy.signature[0]).unwrap();
        let s = parse_felt(&deploy.signature[1]).unwrap();
        let deploy_bounds = ResourceParams {
            tip: 0,
            l1_gas: 0,
            l1_gas_price: bump_price(parse_felt_u128("0x405eb5ab5c0a").unwrap()),
            l2_gas: DEPLOY_L2_GAS_BOUND,
            l2_gas_price: bump_price(parse_felt_u128("0x7ba80b6b0").unwrap()),
            l1_data_gas: DEPLOY_L1_DATA_GAS_BOUND,
            l1_data_gas_price: bump_price(parse_felt_u128("0xdd6b8386a").unwrap()),
        };
        let ctor: Vec<Felt> = deploy.constructor_calldata.iter().map(|c| parse_felt(c).unwrap()).collect();
        let deploy_hash = compute_deploy_account_v3_hash(
            parse_felt(&sender).unwrap(),
            &deploy_bounds,
            parse_felt(SN_MAIN_CHAIN_ID).unwrap(),
            Felt::ZERO,
            &ctor,
            parse_felt(OPENZEPPELIN_ACCOUNT_CLASS_HASH).unwrap(),
            pub_felt,
        );
        assert!(verify(&pub_felt, &deploy_hash, &r, &s).unwrap());

        assert!(StarknetChainSigner.sign_account_action(&make_input(true), &priv_bytes).is_err());
    }
}

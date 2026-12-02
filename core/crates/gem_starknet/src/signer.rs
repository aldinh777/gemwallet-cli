use num_bigint::BigUint;
use primitives::{ChainSigner, SignerError, SignerInput};
use starknet_crypto::{Felt, poseidon_hash_many, rfc6979_generate_k, sign};

use crate::address::{STRK_TOKEN_CONTRACT, StarknetAddress, argent_v040_address_from_public_key, argent_v040_constructor_calldata, format_felt, format_felt_compact, parse_felt, stark_public_key};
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
    fn sign_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        sign_erc20_transfer(input, STRK_TOKEN_CONTRACT, private_key)
    }

    fn sign_token_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        let token_contract = input.input_type.get_asset().id.get_token_id()?;
        sign_erc20_transfer(input, token_contract, private_key)
    }
}

fn sign_erc20_transfer(input: &SignerInput, token_contract: &str, private_key: &[u8]) -> Result<String, SignerError> {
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
    let derived_sender = argent_v040_address_from_public_key(owner_pub);
    let sender = StarknetAddress::try_parse(&input.input.sender_address).ok_or_else(|| SignerError::invalid_input("invalid Starknet sender address"))?;
    let expected = StarknetAddress::try_parse(&derived_sender).ok_or_else(|| SignerError::signing_error("derived invalid Starknet address"))?;
    if sender != expected {
        return Err(SignerError::invalid_input("private key does not match Starknet sender address"));
    }

    let recipient = StarknetAddress::try_parse(&input.input.destination_address).ok_or_else(|| SignerError::invalid_input("invalid Starknet recipient address"))?;
    let token_addr = StarknetAddress::try_parse(token_contract).ok_or_else(|| SignerError::invalid_input("invalid Starknet token contract address"))?;
    let chain_id_felt = parse_felt(chain_id).map_err(SignerError::invalid_input)?;
    let class_hash_felt = parse_felt(class_hash).map_err(SignerError::invalid_input)?;

    let l1_price = bump_price(parse_felt_u128(l1_gas_price).unwrap_or(100_000_000_000_000));
    let l2_price = bump_price(parse_felt_u128(l2_gas_price).unwrap_or(DEFAULT_UNIT_PRICE));
    let l1_data_price = bump_price(parse_felt_u128(l1_data_gas_price).unwrap_or(DEFAULT_UNIT_PRICE));

    let (deploy_account, invoke_nonce) = if *is_deployed {
        (None, *nonce)
    } else {
        let deploy_bounds = ResourceParams {
            tip: 0,
            l1_gas: 0,
            l1_gas_price: l1_price,
            l2_gas: DEPLOY_L2_GAS_BOUND,
            l2_gas_price: l2_price,
            l1_data_gas: DEPLOY_L1_DATA_GAS_BOUND,
            l1_data_gas_price: l1_data_price,
        };
        let constructor_calldata = argent_v040_constructor_calldata(owner_pub);
        let deploy_hash = compute_deploy_account_v3_hash(sender.felt(), &deploy_bounds, chain_id_felt, Felt::ZERO, &constructor_calldata, class_hash_felt, owner_pub);
        let deploy_sig = sign_argent(&owner_priv, &owner_pub, &deploy_hash)?;
        (
            Some(StarknetBroadcastedDeployAccountV3 {
                tx_type: "DEPLOY_ACCOUNT".to_string(),
                version: "0x3".to_string(),
                signature: deploy_sig,
                nonce: "0x0".to_string(),
                contract_address_salt: format_felt_compact(&owner_pub),
                constructor_calldata: constructor_calldata.iter().map(format_felt_compact).collect(),
                class_hash: format_felt_compact(&class_hash_felt),
                resource_bounds: deploy_bounds.to_rpc_mapping(),
                tip: "0x0".to_string(),
                paymaster_data: vec![],
                nonce_data_availability_mode: "L1".to_string(),
                fee_data_availability_mode: "L1".to_string(),
            }),
            (*nonce).max(1),
        )
    };

    let (amount_low, amount_high) = split_u256(&input.value)?;
    let transfer_selector = parse_felt(TRANSFER_SELECTOR).map_err(SignerError::signing_error)?;
    // Argent __execute__(calls: Array<Call>) Cairo 1 calldata:
    // [num_calls, to, selector, calldata_len, recipient, amount_low, amount_high]
    let calldata = vec![Felt::ONE, token_addr.felt(), transfer_selector, Felt::THREE, recipient.felt(), amount_low, amount_high];

    let invoke_bounds = ResourceParams {
        tip: 0,
        l1_gas: 0,
        l1_gas_price: l1_price,
        l2_gas: INVOKE_L2_GAS_BOUND,
        l2_gas_price: l2_price,
        l1_data_gas: INVOKE_L1_DATA_GAS_BOUND,
        l1_data_gas_price: l1_data_price,
    };
    let nonce_felt = Felt::from(invoke_nonce);
    let invoke_hash = compute_invoke_v3_hash(sender.felt(), &invoke_bounds, chain_id_felt, nonce_felt, &calldata);
    let invoke_sig = sign_argent(&owner_priv, &owner_pub, &invoke_hash)?;

    let invoke = StarknetBroadcastedInvokeV3 {
        tx_type: "INVOKE".to_string(),
        sender_address: format_felt(&sender.felt()),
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

    let bundle = StarknetSignedBundle { deploy_account, invoke };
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

fn sign_argent(owner_priv: &Felt, owner_pub: &Felt, tx_hash: &Felt) -> Result<Vec<String>, SignerError> {
    let k = rfc6979_generate_k(tx_hash, owner_priv, None);
    let sig = sign(owner_priv, tx_hash, &k).map_err(|e| SignerError::signing_error(format!("starknet ECDSA sign failed: {e}")))?;
    // Argent Standard Format: [len=1, signer_type=0 (Starknet), owner_pubkey, r, s]
    Ok(vec!["0x1".to_string(), "0x0".to_string(), format_felt_compact(owner_pub), format_felt_compact(&sig.r), format_felt_compact(&sig.s)])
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
    use crate::address::{ARGENT_V040_CLASS_HASH, SN_MAIN_CHAIN_ID, grind_key};
    use primitives::{Asset, Chain, FeePriority, FeeRate, GasPriceType, TransactionFee, TransactionInputType, TransactionLoadInput, TransactionLoadMetadata};
    use starknet_crypto::verify;

    #[test]
    fn test_starknet_sign_undeployed_argent_produces_deploy_and_invoke_valid_sigs() {
        let seed = [0x22u8; 32];
        let priv_bytes = grind_key(&seed).unwrap();
        let priv_felt = private_key_to_felt(&priv_bytes).unwrap();
        let pub_felt = stark_public_key(&priv_bytes).unwrap();
        let sender = argent_v040_address_from_public_key(pub_felt);

        let input = SignerInput {
            input: TransactionLoadInput {
                input_type: TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Starknet) },
                sender_address: sender.clone(),
                destination_address: STRK_TOKEN_CONTRACT.to_string(),
                value: BigUint::from(1_000_000_000_000_000_000u128),
                gas_price: GasPriceType::regular(10_000_000_000_000_000u128),
                memo: None,
                is_max_value: false,
                metadata: TransactionLoadMetadata::Starknet {
                    nonce: 0,
                    chain_id: SN_MAIN_CHAIN_ID.to_string(),
                    is_deployed: false,
                    class_hash: ARGENT_V040_CLASS_HASH.to_string(),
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
        assert_eq!(deploy.nonce, "0x0");
        assert_eq!(deploy.signature.len(), 5);
        assert_eq!(bundle.invoke.nonce, "0x1");
        assert_eq!(bundle.invoke.signature.len(), 5);

        let r = parse_felt(&bundle.invoke.signature[3]).unwrap();
        let s = parse_felt(&bundle.invoke.signature[4]).unwrap();
        let invoke_bounds = ResourceParams {
            tip: 0,
            l1_gas: 0,
            l1_gas_price: bump_price(parse_felt_u128("0x405eb5ab5c0a").unwrap()),
            l2_gas: INVOKE_L2_GAS_BOUND,
            l2_gas_price: bump_price(parse_felt_u128("0x7ba80b6b0").unwrap()),
            l1_data_gas: INVOKE_L1_DATA_GAS_BOUND,
            l1_data_gas_price: bump_price(parse_felt_u128("0xdd6b8386a").unwrap()),
        };
        let calldata: Vec<Felt> = bundle.invoke.calldata.iter().map(|c| parse_felt(c).unwrap()).collect();
        let invoke_hash = compute_invoke_v3_hash(parse_felt(&sender).unwrap(), &invoke_bounds, parse_felt(SN_MAIN_CHAIN_ID).unwrap(), Felt::ONE, &calldata);
        assert!(verify(&pub_felt, &invoke_hash, &r, &s).unwrap());
        let _ = priv_felt;
    }
}

use gem_hash::blake2::blake2b_256_keyed;
use num_traits::ToPrimitive;
use primitives::{ChainSigner, SignerError, SignerInput, UtxoPlan, hex};
use serde::{Deserialize, Serialize};
use signer::{secp256k1_sign_schnorr, secp256k1_xonly_public_key};

use crate::address::KaspaAddress;
use crate::planner::{KaspaTransferPlan, plan_kaspa_transfer};

const SIGHASH_KEY: &[u8] = b"TransactionSigningHash";
const SIGHASH_ALL: u8 = 0x01;
const SUBNETWORK_ID_NATIVE_HEX: &str = "0000000000000000000000000000000000000000";

#[derive(Default)]
pub struct KaspaChainSigner;

fn transfer_plan(input: &SignerInput, payments: &[(u64, Vec<u8>)]) -> Result<KaspaTransferPlan, SignerError> {
    let utxos = input.metadata.get_utxos()?;
    let feerate = input.fee.gas_price_type.gas_price().to_u64().unwrap_or(1).max(1);
    plan_kaspa_transfer(&utxos, payments, feerate, input.is_max_value).map_err(SignerError::from_display)
}

impl ChainSigner for KaspaChainSigner {
    fn utxo_plan(&self, input: &SignerInput) -> Result<UtxoPlan, SignerError> {
        let plan = transfer_plan(input, &crate::planner::payment_scripts(input)?)?;
        UtxoPlan::from_utxos(input, &plan.inputs, plan.change_amount, plan.fee)
    }

    fn sign_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        let xonly_pk = secp256k1_xonly_public_key(private_key)?;
        let derived_sender = KaspaAddress::from_xonly_public_key(&xonly_pk);
        let sender_address = KaspaAddress::try_parse(&input.input.sender_address).ok_or_else(|| SignerError::invalid_input("invalid Kaspa sender address"))?;
        if derived_sender != sender_address {
            return Err(SignerError::invalid_input("private key does not match Kaspa sender address"));
        }
        let payments = crate::planner::payment_scripts(input)?;

        let sender_spk = sender_address.script_public_key();

        let plan = transfer_plan(input, &payments)?;

        let mut tx_inputs = Vec::with_capacity(plan.inputs.len());
        let mut utxo_entries = Vec::with_capacity(plan.inputs.len());
        for utxo in &plan.inputs {
            let prev_id = decode_32(&utxo.transaction_id)?;
            tx_inputs.push(SigningInput {
                previous_tx_id: prev_id,
                previous_index: utxo.vout as u32,
                sequence: 0,
                sig_op_count: 1,
            });
            utxo_entries.push(SigningUtxo {
                amount: utxo.value_u64().map_err(|e| SignerError::invalid_input(e.to_string()))?,
                script_public_key: sender_spk.clone(),
            });
        }

        let mut tx_outputs = payments
            .into_iter()
            .map(|(amount, script_public_key)| SigningOutput {
                amount: if input.is_max_value { plan.send_amount } else { amount },
                script_public_key,
            })
            .collect::<Vec<_>>();
        if plan.change_amount > 0 {
            tx_outputs.push(SigningOutput {
                amount: plan.change_amount,
                script_public_key: sender_spk,
            });
        }

        let signing_tx = SigningTx {
            version: 0,
            inputs: &tx_inputs,
            outputs: &tx_outputs,
            lock_time: 0,
            subnetwork_id: [0u8; 20],
            gas: 0,
            payload: &[],
        };

        let mut submit_inputs = Vec::with_capacity(tx_inputs.len());
        for idx in 0..tx_inputs.len() {
            let sighash = calc_schnorr_signature_hash(&signing_tx, &utxo_entries, idx, SIGHASH_ALL);
            let sig = secp256k1_sign_schnorr(&sighash, private_key)?;
            let mut signature_script = Vec::with_capacity(66);
            signature_script.push(0x41); // OP_DATA_65
            signature_script.extend_from_slice(&sig);
            signature_script.push(SIGHASH_ALL);

            submit_inputs.push(SubmitTxInputJson {
                previous_outpoint: SubmitTxOutpointJson {
                    transaction_id: plan.inputs[idx].transaction_id.clone(),
                    index: tx_inputs[idx].previous_index,
                },
                signature_script: hex::encode(signature_script),
                sequence: 0,
                sig_op_count: 1,
            });
        }

        let submit_outputs = tx_outputs
            .into_iter()
            .map(|output| SubmitTxOutputJson {
                amount: output.amount,
                script_public_key: SubmitTxSpkJson {
                    version: 0,
                    script_public_key: hex::encode(output.script_public_key),
                },
            })
            .collect();

        let payload = SubmitTxRequestJson {
            transaction: SubmitTxModelJson {
                version: 0,
                inputs: submit_inputs,
                outputs: submit_outputs,
                lock_time: 0,
                subnetwork_id: SUBNETWORK_ID_NATIVE_HEX.to_string(),
                gas: 0,
                payload: String::new(),
            },
            allow_orphan: false,
        };

        serde_json::to_string(&payload).map_err(|e| SignerError::signing_error(e.to_string()))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmitTxRequestJson {
    transaction: SubmitTxModelJson,
    allow_orphan: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmitTxModelJson {
    version: u16,
    inputs: Vec<SubmitTxInputJson>,
    outputs: Vec<SubmitTxOutputJson>,
    lock_time: u64,
    subnetwork_id: String,
    gas: u64,
    payload: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmitTxInputJson {
    previous_outpoint: SubmitTxOutpointJson,
    signature_script: String,
    sequence: u64,
    sig_op_count: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmitTxOutpointJson {
    transaction_id: String,
    index: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmitTxOutputJson {
    amount: u64,
    script_public_key: SubmitTxSpkJson,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmitTxSpkJson {
    version: u16,
    script_public_key: String,
}

#[derive(Clone)]
pub(crate) struct SigningInput {
    pub previous_tx_id: [u8; 32],
    pub previous_index: u32,
    pub sequence: u64,
    pub sig_op_count: u8,
}

#[derive(Clone)]
pub(crate) struct SigningOutput {
    pub amount: u64,
    pub script_public_key: Vec<u8>,
}

#[derive(Clone)]
pub(crate) struct SigningUtxo {
    pub amount: u64,
    pub script_public_key: Vec<u8>,
}

pub(crate) struct SigningTx<'a> {
    pub version: u16,
    pub inputs: &'a [SigningInput],
    pub outputs: &'a [SigningOutput],
    pub lock_time: u64,
    pub subnetwork_id: [u8; 20],
    pub gas: u64,
    pub payload: &'a [u8],
}

pub(crate) fn calc_schnorr_signature_hash(tx: &SigningTx<'_>, utxos: &[SigningUtxo], input_index: usize, hash_type: u8) -> [u8; 32] {
    let mut prev_out_buf = Vec::with_capacity(tx.inputs.len() * 36);
    let mut seq_buf = Vec::with_capacity(tx.inputs.len() * 8);
    let mut sigop_buf = Vec::with_capacity(tx.inputs.len());
    for input in tx.inputs {
        prev_out_buf.extend_from_slice(&input.previous_tx_id);
        prev_out_buf.extend_from_slice(&input.previous_index.to_le_bytes());
        seq_buf.extend_from_slice(&input.sequence.to_le_bytes());
        sigop_buf.push(input.sig_op_count);
    }

    let previous_outputs_hash = blake2b_256_keyed(&prev_out_buf, SIGHASH_KEY);
    let sequences_hash = blake2b_256_keyed(&seq_buf, SIGHASH_KEY);
    let sig_op_counts_hash = blake2b_256_keyed(&sigop_buf, SIGHASH_KEY);

    let mut out_buf = Vec::new();
    for output in tx.outputs {
        out_buf.extend_from_slice(&output.amount.to_le_bytes());
        out_buf.extend_from_slice(&0u16.to_le_bytes()); // script public key version
        out_buf.extend_from_slice(&(output.script_public_key.len() as u64).to_le_bytes());
        out_buf.extend_from_slice(&output.script_public_key);
    }
    let outputs_hash = blake2b_256_keyed(&out_buf, SIGHASH_KEY);

    let payload_hash = if tx.subnetwork_id == [0u8; 20] && tx.payload.is_empty() {
        [0u8; 32]
    } else {
        let mut p = Vec::with_capacity(8 + tx.payload.len());
        p.extend_from_slice(&(tx.payload.len() as u64).to_le_bytes());
        p.extend_from_slice(tx.payload);
        blake2b_256_keyed(&p, SIGHASH_KEY)
    };

    let input = &tx.inputs[input_index];
    let utxo = &utxos[input_index];
    let mut preimage = Vec::with_capacity(256);
    preimage.extend_from_slice(&tx.version.to_le_bytes());
    preimage.extend_from_slice(&previous_outputs_hash);
    preimage.extend_from_slice(&sequences_hash);
    if tx.version < 1 {
        preimage.extend_from_slice(&sig_op_counts_hash);
    }
    preimage.extend_from_slice(&input.previous_tx_id);
    preimage.extend_from_slice(&input.previous_index.to_le_bytes());
    preimage.extend_from_slice(&0u16.to_le_bytes()); // utxo script public key version
    preimage.extend_from_slice(&(utxo.script_public_key.len() as u64).to_le_bytes());
    preimage.extend_from_slice(&utxo.script_public_key);
    preimage.extend_from_slice(&utxo.amount.to_le_bytes());
    preimage.extend_from_slice(&input.sequence.to_le_bytes());
    if tx.version < 1 {
        preimage.push(input.sig_op_count);
    }
    preimage.extend_from_slice(&outputs_hash);
    preimage.extend_from_slice(&tx.lock_time.to_le_bytes());
    preimage.extend_from_slice(&tx.subnetwork_id);
    preimage.extend_from_slice(&tx.gas.to_le_bytes());
    preimage.extend_from_slice(&payload_hash);
    preimage.push(hash_type);

    blake2b_256_keyed(&preimage, SIGHASH_KEY)
}

fn decode_32(hex_str: &str) -> Result<[u8; 32], SignerError> {
    let bytes = hex::decode(hex_str).map_err(|_| SignerError::invalid_input("invalid hex transaction id"))?;
    bytes.try_into().map_err(|_| SignerError::invalid_input("transaction id must be 32 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_bigint::{BigInt, BigUint};
    use primitives::{Asset, Chain, FeePriority, FeeRate, GasPriceType, TransactionFee, TransactionInputType, TransactionLoadInput, TransactionLoadMetadata, UTXO};
    use secp256k1::{Message, SECP256K1, XOnlyPublicKey, schnorr::Signature};

    #[test]
    fn test_rusty_kaspa_native_all_0_sighash_vector() {
        let prev_tx_id: [u8; 32] = hex::decode("880eb9819a31821d9d2399e2f35e2433b72637e393d71ecc9b8d0250f49153c3").unwrap().try_into().unwrap();
        let spk1 = hex::decode("208325613d2eeaf7176ac6c670b13c0043156c427438ed72d74b7800862ad884e8ac").unwrap();
        let spk2 = hex::decode("20fcef4c106cf11135bbd70f02a726a92162d2fb8b22f0469126f800862ad884e8ac").unwrap();

        let inputs = vec![
            SigningInput {
                previous_tx_id: prev_tx_id,
                previous_index: 0,
                sequence: 0,
                sig_op_count: 0,
            },
            SigningInput {
                previous_tx_id: prev_tx_id,
                previous_index: 1,
                sequence: 1,
                sig_op_count: 0,
            },
            SigningInput {
                previous_tx_id: prev_tx_id,
                previous_index: 2,
                sequence: 2,
                sig_op_count: 0,
            },
        ];
        let utxos = vec![
            SigningUtxo {
                amount: 100,
                script_public_key: spk1.clone(),
            },
            SigningUtxo {
                amount: 200,
                script_public_key: spk2.clone(),
            },
            SigningUtxo {
                amount: 300,
                script_public_key: spk2.clone(),
            },
        ];
        let outputs = vec![SigningOutput { amount: 300, script_public_key: spk2 }, SigningOutput { amount: 300, script_public_key: spk1 }];
        let tx = SigningTx {
            version: 0,
            inputs: &inputs,
            outputs: &outputs,
            lock_time: 1615462089000,
            subnetwork_id: [0u8; 20],
            gas: 0,
            payload: &[],
        };

        let digest = calc_schnorr_signature_hash(&tx, &utxos, 0, SIGHASH_ALL);
        assert_eq!(hex::encode(digest), "03b7ac6927b2b67100734c3cc313ff8c2e8b3ce3e746d46dd660b706a916b1f5");
    }

    #[test]
    fn test_kaspa_sign_transfer_produces_valid_schnorr_signature() {
        let priv_key = hex::decode("1e9d38b5274152a78dff1a86fa464ceadc1f4238ca2c17060c3c507349424a34").unwrap();
        let xonly = secp256k1_xonly_public_key(&priv_key).unwrap();
        let sender = KaspaAddress::from_xonly_public_key(&xonly).encode();
        let recipient = "kaspa:qzx83uwplelsyzucf5wcsvgyy9azxkr3pu9hwm6uu2mplpcjaw09qs5866qyy";

        let input = SignerInput {
            input: TransactionLoadInput {
                input_type: TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Kaspa) },
                sender_address: sender.clone(),
                destination_address: recipient.to_string(),
                value: BigUint::from(200_000_000u64),
                gas_price: GasPriceType::regular(1u64),
                memo: None,
                is_max_value: false,
                metadata: TransactionLoadMetadata::Bitcoin {
                    payments: vec![],
                    utxos: vec![UTXO {
                        transaction_id: "880eb9819a31821d9d2399e2f35e2433b72637e393d71ecc9b8d0250f49153c3".to_string(),
                        vout: 0,
                        value: BigUint::from(500_000_000u64),
                        address: sender,
                    }],
                },
            },
            fee: TransactionFee {
                fee: BigInt::from(1474u64),
                gas_price_type: FeeRate::new(FeePriority::Normal, GasPriceType::regular(1u64)).gas_price_type,
                gas_limit: BigInt::from(1u64),
                options: Default::default(),
                fee_asset: Chain::Kaspa.as_asset_id(),
            },
        };

        let mut multi = input.clone();
        multi
            .input
            .metadata
            .set_payments(vec![
                primitives::TransactionUtxoInput::new(recipient.into(), 80_000_000u64.into()),
                primitives::TransactionUtxoInput::new(input.sender_address.clone(), 120_000_000u64.into()),
            ])
            .unwrap();
        let signed: SubmitTxRequestJson = serde_json::from_str(&KaspaChainSigner.sign_transfer(&multi, &priv_key).unwrap()).unwrap();
        assert_eq!(signed.transaction.outputs.len(), 3);
        assert_eq!(signed.transaction.outputs[0].amount, 80_000_000);
        assert_eq!(signed.transaction.outputs[1].amount, 120_000_000);
        let signed_json = KaspaChainSigner.sign_transfer(&input, &priv_key).unwrap();
        let parsed: SubmitTxRequestJson = serde_json::from_str(&signed_json).unwrap();
        assert_eq!(parsed.transaction.outputs.len(), 2);
        assert_eq!(parsed.transaction.outputs[0].amount, 200_000_000);
        let sig_script = hex::decode(&parsed.transaction.inputs[0].signature_script).unwrap();
        assert_eq!(sig_script.len(), 66);
        assert_eq!(sig_script[0], 0x41);
        assert_eq!(sig_script[65], SIGHASH_ALL);

        let verify_sig = Signature::from_slice(&sig_script[1..65]).unwrap();
        let verify_pk = XOnlyPublicKey::from_slice(&xonly).unwrap();
        let prev_tx_id: [u8; 32] = hex::decode(&parsed.transaction.inputs[0].previous_outpoint.transaction_id).unwrap().try_into().unwrap();
        let signing_inputs = vec![SigningInput {
            previous_tx_id: prev_tx_id,
            previous_index: 0,
            sequence: 0,
            sig_op_count: 1,
        }];
        let signing_outputs: Vec<SigningOutput> = parsed
            .transaction
            .outputs
            .iter()
            .map(|o| SigningOutput {
                amount: o.amount,
                script_public_key: hex::decode(&o.script_public_key.script_public_key).unwrap(),
            })
            .collect();
        let signing_utxos = vec![SigningUtxo {
            amount: 500_000_000,
            script_public_key: KaspaAddress::from_xonly_public_key(&xonly).script_public_key(),
        }];
        let stx = SigningTx {
            version: 0,
            inputs: &signing_inputs,
            outputs: &signing_outputs,
            lock_time: 0,
            subnetwork_id: [0u8; 20],
            gas: 0,
            payload: &[],
        };
        let digest = calc_schnorr_signature_hash(&stx, &signing_utxos, 0, SIGHASH_ALL);
        SECP256K1.verify_schnorr(&verify_sig, &Message::from_digest(digest), &verify_pk).unwrap();
    }
}

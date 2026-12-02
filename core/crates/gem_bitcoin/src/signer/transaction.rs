use bitcoin::{
    Address, Network, PublicKey, ScriptBuf, Sequence, Transaction, TxIn as TransactionInput, TxOut as TransactionOutput, Witness,
    absolute::LockTime,
    blockdata::{script::Builder, transaction::Version},
    consensus::encode::serialize,
    key::{Keypair, TapTweak},
    script::PushBytesBuf,
    secp256k1::{Message, PublicKey as Secp256k1PublicKey, Secp256k1, SecretKey, Signing, Verification},
    sighash::{EcdsaSighashType, Prevouts, SighashCache, TapSighashType},
};
use primitives::hex;
use primitives::{BitcoinChain, SignerError};

use crate::signer::{
    address::{UnlockingScript, p2wpkh_script, public_key_hash, script_for_public_key_hash},
    bitcoin_cash::sign_plan as sign_bitcoin_cash,
    planner::SpendPlan,
};

/// Wipes the secp256k1 `SecretKey` on drop (it is not `ZeroizeOnDrop`), covering early-return paths.
struct ZeroizedSecretKey(SecretKey);

impl Drop for ZeroizedSecretKey {
    fn drop(&mut self) {
        self.0.non_secure_erase();
    }
}

pub struct PlanSigningKey {
    secret_key: ZeroizedSecretKey,
    public_key: PublicKey,
}

impl PlanSigningKey {
    pub fn new(chain: BitcoinChain, plan: &SpendPlan, private_key: &[u8]) -> Result<Self, SignerError> {
        let secret_key = ZeroizedSecretKey(SecretKey::from_slice(private_key).map_err(|_| SignerError::invalid_input(format!("invalid {} private key", chain.get_chain())))?);
        let public_key = PublicKey::new(Secp256k1PublicKey::from_secret_key(&Secp256k1::signing_only(), &secret_key.0));
        validate_chain_input_types(chain, plan)?;
        validate_public_key(chain, plan, &public_key)?;
        validate_plan_amounts(chain, plan)?;
        Ok(Self { secret_key, public_key })
    }

    pub fn secret_key(&self) -> &SecretKey {
        &self.secret_key.0
    }

    pub fn public_key(&self) -> &PublicKey {
        &self.public_key
    }
}

pub(crate) fn sign_plan(chain: BitcoinChain, plan: &SpendPlan, private_key: &[u8]) -> Result<String, SignerError> {
    let key = PlanSigningKey::new(chain, plan, private_key)?;
    let secp = Secp256k1::new();

    let transaction = match chain {
        BitcoinChain::BitcoinCash => sign_bitcoin_cash(plan, key.secret_key(), key.public_key(), &secp)?,
        BitcoinChain::Bitcoin | BitcoinChain::BitcoinBlake2b | BitcoinChain::Litecoin | BitcoinChain::Doge | BitcoinChain::Dash => sign_standard(plan, key.secret_key(), key.public_key(), &secp)?,
        BitcoinChain::Zcash => return SignerError::invalid_input_err("Zcash transactions are signed by gem_zcash"),
    };

    Ok(hex::encode(serialize(&transaction)))
}

pub(super) fn build_unsigned_transaction(plan: &SpendPlan) -> Transaction {
    let input = plan
        .inputs
        .iter()
        .map(|input| TransactionInput {
            previous_output: input.previous_output,
            script_sig: ScriptBuf::new(),
            sequence: Sequence(input.sequence),
            witness: Witness::default(),
        })
        .collect();

    let output = plan
        .outputs
        .iter()
        .map(|output| TransactionOutput {
            value: output.value,
            script_pubkey: output.script_pubkey.clone(),
        })
        .collect();

    Transaction {
        version: Version::TWO,
        lock_time: LockTime::ZERO,
        input,
        output,
    }
}

fn sign_standard<C: Signing + Verification>(plan: &SpendPlan, secret_key: &SecretKey, public_key: &PublicKey, secp: &Secp256k1<C>) -> Result<Transaction, SignerError> {
    let mut transaction = build_unsigned_transaction(plan);
    let key_hash = public_key_hash(&public_key.to_bytes());
    let prevouts: Vec<TransactionOutput> = plan
        .inputs
        .iter()
        .map(|input| TransactionOutput {
            value: input.value,
            script_pubkey: input.script_pubkey.clone(),
        })
        .collect();
    let signed_inputs = {
        let mut sighash_cache = SighashCache::new(&transaction);
        let mut signed_inputs = Vec::with_capacity(plan.inputs.len());

        for (index, input) in plan.inputs.iter().enumerate() {
            match input.unlocking_script {
                UnlockingScript::P2pkh => {
                    let sighash = sighash_cache
                        .legacy_signature_hash(index, &input.script_pubkey, EcdsaSighashType::All.to_u32())
                        .map_err(|e| SignerError::signing_error(e.to_string()))?;
                    let signature = der_signature(secp, secret_key, Message::from(sighash), EcdsaSighashType::All.to_u32() as u8);
                    let script_sig = Builder::new().push_slice(signature_push_bytes(signature)?).push_key(public_key).into_script();
                    signed_inputs.push((script_sig, Witness::default()));
                }
                UnlockingScript::P2shP2wpkh => {
                    let redeem_script = p2wpkh_script(key_hash);
                    let sighash = sighash_cache
                        .p2wpkh_signature_hash(index, &redeem_script, input.value, EcdsaSighashType::All)
                        .map_err(|e| SignerError::signing_error(e.to_string()))?;
                    let signature = der_signature(secp, secret_key, Message::from(sighash), EcdsaSighashType::All.to_u32() as u8);
                    let redeem_push = PushBytesBuf::try_from(redeem_script.into_bytes()).map_err(|_| SignerError::signing_error("invalid Bitcoin redeem script"))?;
                    let script_sig = Builder::new().push_slice(redeem_push).into_script();
                    let mut witness = Witness::default();
                    witness.push(signature);
                    witness.push(public_key.to_bytes());
                    signed_inputs.push((script_sig, witness));
                }
                UnlockingScript::P2wpkh => {
                    let sighash = sighash_cache
                        .p2wpkh_signature_hash(index, &input.script_pubkey, input.value, EcdsaSighashType::All)
                        .map_err(|e| SignerError::signing_error(e.to_string()))?;
                    let signature = der_signature(secp, secret_key, Message::from(sighash), EcdsaSighashType::All.to_u32() as u8);
                    let mut witness = Witness::default();
                    witness.push(signature);
                    witness.push(public_key.to_bytes());
                    signed_inputs.push((ScriptBuf::new(), witness));
                }
                UnlockingScript::P2tr => {
                    let sighash = sighash_cache
                        .taproot_key_spend_signature_hash(index, &Prevouts::All(&prevouts), TapSighashType::Default)
                        .map_err(|e| SignerError::signing_error(e.to_string()))?;
                    let keypair = Keypair::from_secret_key(secp, secret_key);
                    let tweaked = keypair.tap_tweak(secp, None);
                    let signature = secp.sign_schnorr_no_aux_rand(&Message::from(sighash), &tweaked.to_keypair());
                    let mut witness = Witness::default();
                    witness.push(signature.serialize());
                    signed_inputs.push((ScriptBuf::new(), witness));
                }
            }
        }
        signed_inputs
    };

    for (input, (script_sig, witness)) in transaction.input.iter_mut().zip(signed_inputs) {
        input.script_sig = script_sig;
        input.witness = witness;
    }

    Ok(transaction)
}

fn validate_chain_input_types(chain: BitcoinChain, plan: &SpendPlan) -> Result<(), SignerError> {
    for input in &plan.inputs {
        match chain {
            BitcoinChain::Bitcoin | BitcoinChain::BitcoinBlake2b | BitcoinChain::Litecoin | BitcoinChain::Doge => {}
            BitcoinChain::BitcoinCash | BitcoinChain::Dash | BitcoinChain::Zcash => {
                (input.unlocking_script == UnlockingScript::P2pkh)
                    .then_some(())
                    .ok_or_else(|| SignerError::invalid_input(format!("{} UTXO address type is unsupported", chain.get_chain())))?;
            }
        }
    }
    Ok(())
}

fn validate_public_key(chain: BitcoinChain, plan: &SpendPlan, public_key: &PublicKey) -> Result<(), SignerError> {
    let key_hash = public_key_hash(&public_key.to_bytes());
    let secp = Secp256k1::verification_only();
    let (internal_key, _) = public_key.inner.x_only_public_key();
    for input in &plan.inputs {
        let expected = match input.unlocking_script {
            UnlockingScript::P2pkh | UnlockingScript::P2shP2wpkh | UnlockingScript::P2wpkh => script_for_public_key_hash(input.unlocking_script, key_hash),
            UnlockingScript::P2tr => Address::p2tr(&secp, internal_key, None, Network::Bitcoin).script_pubkey(),
        };
        (expected == input.script_pubkey)
            .then_some(())
            .ok_or_else(|| SignerError::invalid_input(format!("{} private key does not match sender address", chain.get_chain())))?;
    }
    Ok(())
}

fn validate_plan_amounts(chain: BitcoinChain, plan: &SpendPlan) -> Result<(), SignerError> {
    let input_total: u128 = plan.inputs.iter().map(|input| input.value.to_sat() as u128).sum();
    let output_total: u128 = plan.outputs.iter().map(|output| output.value.to_sat() as u128).sum();
    let spent_total = output_total + plan.fee as u128;
    (input_total == spent_total)
        .then_some(())
        .ok_or_else(|| SignerError::invalid_input(format!("{} plan amount mismatch: inputs {}, outputs {}, fee {}", chain.get_chain(), input_total, output_total, plan.fee)))?;
    Ok(())
}

pub fn der_signature<C: Signing>(secp: &Secp256k1<C>, secret_key: &SecretKey, message: Message, sighash_byte: u8) -> Vec<u8> {
    let signature = secp.sign_ecdsa(&message, secret_key);
    let mut bytes = signature.serialize_der().to_vec();
    bytes.push(sighash_byte);
    bytes
}

pub fn signature_push_bytes(signature: Vec<u8>) -> Result<PushBytesBuf, SignerError> {
    PushBytesBuf::try_from(signature).map_err(|_| SignerError::signing_error("invalid Bitcoin script push"))
}

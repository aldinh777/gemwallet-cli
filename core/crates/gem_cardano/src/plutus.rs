use crate::address::ShelleyAddress;
use gem_hash::blake2::blake2b_256;
use pallas_codec::minicbor::{self, Decoder, data::Type};
use pallas_primitives::conway::{NetworkId, TransactionOutput, Tx, Value};
use primitives::{SignerError, TransactionLoadInput, TransactionLoadMetadata, hex};

fn bounded_item(d: &mut Decoder<'_>, depth: u8) -> Result<(), SignerError> {
    if depth > 20 {
        return SignerError::invalid_input_err("CBOR nesting exceeds limit");
    }
    let count = match d.datatype().map_err(SignerError::from_display)? {
        Type::Array => d.array().map_err(SignerError::from_display)?,
        Type::Map => d.map().map_err(SignerError::from_display)?.and_then(|n| n.checked_mul(2)),
        Type::Tag => {
            d.tag().map_err(SignerError::from_display)?;
            Some(1)
        }
        Type::ArrayIndef | Type::MapIndef | Type::Break => None,
        _ => {
            d.skip().map_err(SignerError::from_display)?;
            Some(0)
        }
    }
    .filter(|n| *n <= 1024)
    .ok_or_else(|| SignerError::invalid_input("Expected bounded definite CBOR"))?;
    for _ in 0..count {
        bounded_item(d, depth + 1)?;
    }
    Ok(())
}

pub fn spend(input: &TransactionLoadInput) -> Result<Tx<'_>, SignerError> {
    let extra = input.input_type.get_generic_data().map_err(SignerError::invalid_input)?;
    let raw = extra.data.as_deref().filter(|b| b.len() <= 16200).ok_or_else(|| SignerError::invalid_input("Missing or oversized Cardano transaction"))?;
    let mut decoder = Decoder::new(raw);
    bounded_item(&mut decoder, 0)?;
    if decoder.position() != raw.len() {
        return SignerError::invalid_input_err("Unexpected trailing CBOR");
    }
    let tx: Tx = minicbor::decode(raw).map_err(SignerError::from_display)?;
    let b = &tx.transaction_body;
    let w = &tx.transaction_witness_set;
    let TransactionLoadMetadata::Cardano { utxos, block_number, .. } = &input.metadata else {
        return SignerError::invalid_input_err("Missing Cardano inputs");
    };
    if !tx.success
        || b.network_id == Some(NetworkId::Testnet)
        || b.ttl.is_none_or(|ttl| ttl <= *block_number)
        || b.fee == 0
        || b.script_data_hash.is_none()
        || w.redeemer.is_none()
        || w.vkeywitness.is_some()
        || w.bootstrap_witness.is_some()
        || b.mint.is_some()
        || b.withdrawals.is_some()
        || b.certificates.is_some()
        || b.voting_procedures.is_some()
        || b.proposal_procedures.is_some()
        || b.donation.is_some()
        || b.inputs.len() != 1
        || b.outputs.is_empty()
        || b.collateral_return.is_some()
    {
        return SignerError::invalid_input_err("Expected an unexpired single-input Plutus spend without additional ledger operations");
    }
    if minicbor::to_vec(&**b).map_err(SignerError::from_display)? != b.raw_cbor() || hex::encode(blake2b_256(b.raw_cbor())) != input.destination_address || extra.to != input.destination_address {
        return SignerError::invalid_input_err("Transaction body or ID mismatch");
    }
    let sender = ShelleyAddress::parse(&input.sender_address)?;
    for output in &b.outputs {
        let TransactionOutput::PostAlonzo(out) = output else { return SignerError::invalid_input_err("Expected map outputs") };
        if out.address.as_slice() != sender.as_bytes() || !matches!(out.value, Value::Coin(_)) || out.script_ref.is_some() {
            return SignerError::invalid_input_err("Only ADA payouts to the sender are supported");
        }
    }
    let collateral = b.collateral.as_ref().filter(|set| set.len() == 1).ok_or_else(|| SignerError::invalid_input("Expected one collateral input"))?;
    let available = utxos
        .iter()
        .find(|u| u.transaction_id == collateral[0].transaction_id.to_string() && u64::try_from(u.vout) == Ok(collateral[0].index))
        .ok_or_else(|| SignerError::invalid_input("Collateral unavailable"))?;
    if b.total_collateral != Some(available.value_u64()?) || b.inputs[0] == collateral[0] {
        return SignerError::invalid_input_err("Verify total collateral");
    }
    Ok(tx)
}

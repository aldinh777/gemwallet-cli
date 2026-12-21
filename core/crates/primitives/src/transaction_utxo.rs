use crate::{SignerError, SignerInput, UTXO};
use num_bigint::{BigInt, BigUint};
use serde::{Deserialize, Serialize};
use serde_serializers::{deserialize_biguint_from_str, serialize_biguint};

#[derive(Debug, Clone, PartialEq)]
pub struct UtxoPlan {
    pub sender: String,
    pub balance: u64,
    pub inputs: Vec<(String, u64)>,
    pub outputs: Vec<TransactionUtxoInput>,
    pub change: u64,
    pub fee: u64,
}

impl UtxoPlan {
    pub fn from_utxos(input: &SignerInput, utxos: &[UTXO], change: u64, fee: u64) -> Result<Self, SignerError> {
        let inputs = utxos
            .iter()
            .map(|utxo| Ok((format!("{}:{}", utxo.transaction_id, utxo.vout), utxo.value_u64().map_err(SignerError::from_display)?)))
            .collect::<Result<_, SignerError>>()?;
        Self::from_transfer(input, inputs, change, fee)
    }

    pub fn from_transfer(input: &SignerInput, inputs: Vec<(String, u64)>, change: u64, fee: u64) -> Result<Self, SignerError> {
        let balance = input.metadata.get_utxo_value().and_then(|v| u64::try_from(v).ok()).ok_or_else(|| SignerError::invalid_input("invalid spendable balance"))?;
        let total = inputs.iter().try_fold(0u64, |sum, (_, value)| sum.checked_add(*value)).ok_or_else(|| SignerError::invalid_input("input amount overflow"))?;
        if total > balance || total.checked_sub(change).and_then(|spent| spent.checked_sub(fee)) != Some(input.value_as_u64()?) || input.fee.fee != BigInt::from(fee) {
            return SignerError::invalid_input_err("planned outputs or fee differ from transfer");
        }
        let outputs = input.utxo_payments()?.into_iter().map(|(address, value)| TransactionUtxoInput::new(address.to_owned(), value.into())).collect();
        Ok(Self {
            sender: input.sender_address.clone(),
            balance,
            inputs,
            outputs,
            change,
            fee,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TransactionUtxoInput {
    pub address: String,
    #[serde(deserialize_with = "deserialize_biguint_from_str", serialize_with = "serialize_biguint")]
    pub value: BigUint,
}

impl TransactionUtxoInput {
    pub fn new(address: String, value: BigUint) -> Self {
        Self { address, value }
    }
}

use alloy_primitives::{Address, B256, Bytes, Signature, U256, keccak256};
use primitives::{SignerError, TransactionFee, TransactionLoadInput};
use signer::{SignatureScheme, Signer};

use super::rlp;
use crate::transaction_params::TransactionParams;
use crate::u256::bigint_to_u256;

pub struct LegacyTransaction {
    pub chain_id: u64,
    pub nonce: u64,
    pub gas_limit: u64,
    pub gas_price: u128,
    pub to: Address,
    pub value: U256,
    pub input: Bytes,
}

impl LegacyTransaction {
    pub fn new(input: &TransactionLoadInput, fee: &TransactionFee, call: &TransactionParams) -> Result<Self, SignerError> {
        Ok(Self {
            chain_id: input.metadata.get_chain_id_u64()?,
            nonce: input.metadata.get_sequence()?,
            gas_limit: fee.gas_limit()?,
            gas_price: fee.gas_price_u64()?.into(),
            to: call.to.parse().map_err(|_| SignerError::invalid_input("invalid to address"))?,
            value: bigint_to_u256(&call.value)?,
            input: Bytes::from(call.data.clone()),
        })
    }

    pub fn sign(&self, private_key: &[u8]) -> Result<Vec<u8>, SignerError> {
        let signature = Signer::sign_digest(SignatureScheme::Secp256k1, self.signature_hash().as_slice(), private_key)?;
        let signature = Signature::try_from(signature.as_slice()).map_err(SignerError::from_display)?;
        Ok(self.encoded(Some(&signature)))
    }

    pub fn encoded_unsigned(&self) -> Vec<u8> {
        self.encoded(None)
    }

    fn signature_hash(&self) -> B256 {
        keccak256(self.encoded_unsigned())
    }

    fn encoded(&self, signature: Option<&Signature>) -> Vec<u8> {
        let mut payload = Vec::new();
        rlp::encode_uint(&mut payload, &self.nonce.to_be_bytes());
        rlp::encode_uint(&mut payload, &self.gas_price.to_be_bytes());
        rlp::encode_uint(&mut payload, &self.gas_limit.to_be_bytes());
        rlp::encode_bytes(&mut payload, self.to.as_slice());
        rlp::encode_uint(&mut payload, &self.value.to_be_bytes::<32>());
        rlp::encode_bytes(&mut payload, &self.input);
        if let Some(signature) = signature {
            let v = u128::from(self.chain_id) * 2 + 35 + u128::from(u8::from(signature.v()));
            rlp::encode_uint(&mut payload, &v.to_be_bytes());
            rlp::encode_uint(&mut payload, &signature.r().to_be_bytes::<32>());
            rlp::encode_uint(&mut payload, &signature.s().to_be_bytes::<32>());
        } else {
            rlp::encode_uint(&mut payload, &self.chain_id.to_be_bytes());
            rlp::encode_bytes(&mut payload, &[]);
            rlp::encode_bytes(&mut payload, &[]);
        }

        let mut encoded = Vec::new();
        rlp::encode_list(&mut encoded, &payload);
        encoded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::hex;

    #[test]
    fn test_legacy_eip155_reference_vector() {
        let tx = LegacyTransaction {
            chain_id: 1,
            nonce: 9,
            gas_limit: 21_000,
            gas_price: 20_000_000_000,
            to: "0x3535353535353535353535353535353535353535".parse().unwrap(),
            value: U256::from(1_000_000_000_000_000_000u128),
            input: Bytes::new(),
        };

        assert_eq!(hex::encode(tx.encoded_unsigned()), "ec098504a817c800825208943535353535353535353535353535353535353535880de0b6b3a764000080018080");
        assert_eq!(hex::encode(tx.signature_hash()), "daf5a779ae972f972197303d7b574746c7ef83eadac0f2791ad23db92e4c8e53");
    }
}

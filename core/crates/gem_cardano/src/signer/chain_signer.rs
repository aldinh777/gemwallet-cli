use crate::plutus::spend;
use gem_hash::blake2::blake2b_224;
use gem_hash::blake2::blake2b_256;
use pallas_codec::minicbor;
use pallas_primitives::conway::{NonEmptySet, VKeyWitness};
use primitives::hex;
use primitives::{ChainSigner, SignerError, SignerInput, UtxoPlan};

use crate::{
    address::ShelleyAddress,
    planner::{plan_transfer, transaction_from_plan},
};

use super::extended_key::CardanoExtendedKeyPair;

pub struct CardanoChainSigner;

impl ChainSigner for CardanoChainSigner {
    fn sign_data(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        let mut tx = spend(&input.input)?;
        let pair = CardanoExtendedKeyPair::from_private_key(private_key)?;
        let key = pair.public_key();
        if ShelleyAddress::parse(&input.sender_address)?.payment_hash() != blake2b_224(&key).as_slice() || input.fee.fee != tx.transaction_body.fee.into() {
            return SignerError::invalid_input_err("Cardano sender or fee mismatch");
        }
        let signature = pair.sign(&blake2b_256(tx.transaction_body.raw_cbor()));
        tx.transaction_witness_set.vkeywitness = NonEmptySet::from_vec(vec![VKeyWitness {
            vkey: key.to_vec().into(),
            signature: signature.to_vec().into(),
        }]);
        Ok(hex::encode(minicbor::to_vec(tx).map_err(SignerError::from_display)?))
    }
    fn utxo_plan(&self, input: &SignerInput) -> Result<UtxoPlan, SignerError> {
        let plan = plan_transfer(input)?;
        UtxoPlan::from_utxos(input, &plan.utxos, plan.change, plan.fee)
    }

    fn sign_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        let plan = plan_transfer(&input.input)?;
        let key_pair = CardanoExtendedKeyPair::from_private_key(private_key)?;
        let public_key = key_pair.public_key();
        let sender = ShelleyAddress::parse(&input.sender_address)?;
        let payment_hash = blake2b_224(&public_key);
        if sender.payment_hash() != payment_hash.as_slice() {
            return SignerError::invalid_input_err("Cardano private key does not match sender address");
        }
        let transaction = transaction_from_plan(&input.input, &plan)?;
        let transaction_id = transaction.transaction_id();
        let signature = key_pair.sign(&transaction_id);

        Ok(hex::encode(transaction.signed_bytes(&public_key, &signature)))
    }
}

#[cfg(test)]
mod tests {
    use primitives::{Asset, Chain, SignerInput, TransactionFee, TransactionInputType, TransactionLoadInput, TransactionLoadMetadata, TransferDataExtra};

    use super::*;

    const PRIVATE_KEY_TEST_1: &str = "089b68e458861be0c44bf9f7967f05cc91e51ede86dc679448a3566990b7785bd48c330875b1e0d03caaed0e67cecc42075dce1c7a13b1c49240508848ac82f603391c68824881ae3fc23a56a1a75ada3b96382db502e37564e84a5413cfaf1290dbd508e5ec71afaea98da2df1533c22ef02a26bb87b31907d0b2738fb7785b38d53aa68fc01230784c9209b2b2a2faf28491b3b1f1d221e63e704bbd0403c4154425dfbb01a2c5c042da411703603f89af89e57faae2946e2a5c18b1c5ca0e";
    const WALLET_CORE_OWN_ADDRESS_1: &str = "addr1q8043m5heeaydnvtmmkyuhe6qv5havvhsf0d26q3jygsspxlyfpyk6yqkw0yhtyvtr0flekj84u64az82cufmqn65zdsylzk23";
    const TO_ADDRESS: &str = "addr1q92cmkgzv9h4e5q7mnrzsuxtgayvg4qr7y3gyx97ukmz3dfx7r9fu73vqn25377ke6r0xk97zw07dqr9y5myxlgadl2s0dgke5";

    #[test]
    fn execution_preserves_plutus_body_and_checks_collateral() {
        let mut load = TransactionLoadInput::mock_cardano(WALLET_CORE_OWN_ADDRESS_1, "0");
        let TransactionLoadMetadata::Cardano { utxos, .. } = &mut load.metadata else { panic!() };
        let collateral = "22".repeat(32);
        utxos[0].transaction_id = collateral.clone();
        utxos[0].vout = 0;
        utxos[0].value = 1_000_000u32.into();
        let address = hex::encode(ShelleyAddress::parse(WALLET_CORE_OWN_ADDRESS_1).unwrap().as_bytes());
        let hash = "11".repeat(32);
        let body = format!("a700d9010281825820{hash}000181a2005839{address}011a001e8480021a00030d40031a100000000b5820{hash}0dd9010281825820{collateral}00111a000f4240");
        let id = hex::encode(blake2b_256(&hex::decode(&body).unwrap()));
        let bytes = hex::decode(format!("84{body}a1058184000000820101f5f6")).unwrap();
        load.destination_address = id.clone();
        load.input_type = TransactionInputType::mock_generic(
            Asset::from_chain(Chain::Cardano),
            TransferDataExtra {
                to: id,
                data: Some(bytes),
                ..Default::default()
            },
        );
        let mut input = SignerInput::new(load, TransactionFee::mock_with_fee(200000));
        let key = hex::decode(PRIVATE_KEY_TEST_1).unwrap();
        let signed = CardanoChainSigner.sign_data(&input, &key).unwrap();
        assert!(signed.starts_with(&format!("84{body}")));
        let TransactionLoadMetadata::Cardano { utxos, .. } = &mut input.input.metadata else { panic!() };
        utxos.clear();
        assert!(CardanoChainSigner.sign_data(&input, &key).is_err());
    }

    #[test]
    fn test_sign_transfer_vector() {
        let input = SignerInput::new(TransactionLoadInput::mock_cardano(WALLET_CORE_OWN_ADDRESS_1, "7000000"), TransactionFee::mock());
        let private_key = hex::decode(PRIVATE_KEY_TEST_1).unwrap();
        let plan = plan_transfer(&input.input).unwrap();
        let key_pair = CardanoExtendedKeyPair::from_private_key(&private_key).unwrap();

        let mut transaction = transaction_from_plan(&input.input, &plan).unwrap();
        transaction.expiration_block_number = 53_333_333;
        let transaction_id = transaction.transaction_id();
        let signature = key_pair.sign(&transaction_id);

        assert_eq!(
            hex::encode(transaction.signed_bytes(&key_pair.public_key(), &signature)),
            "84a40082825820554f2fd942a23d06835d26bbd78f0106fa94c8a551114a0bef81927f66467af000825820f074134aabbfb13b8aec7cf5465b1e5a862bde5cb88532cc7e64619179b3e76701018182583901558dd902616f5cd01edcc62870cb4748c45403f1228218bee5b628b526f0ca9e7a2c04d548fbd6ce86f358be139fe680652536437d1d6fd51a006acfc0021a000f4240031a032dcd55a100818258206d8a0b425bd2ec9692af39b1c0cf0e51caa07a603550e22f54091e872c7df29058407519e5e7391f8a47f58c8ded1ce532dc80910ef25b108b1092cb58e86a318964956d00af763087fddabf631d00508d1e9c206eaf762176f538042f5c52f6d902f5f6"
        );
        assert_eq!(hex::encode(transaction_id), "92859ce37002afc9185c5a918e6596b90258dd3b59ea686ec625bf1b15a5c101");
    }

    #[test]
    fn test_sign_transfer_rejects_invalid_key_length() {
        let input = SignerInput::new(TransactionLoadInput::mock_cardano(WALLET_CORE_OWN_ADDRESS_1, "7000000"), TransactionFee::mock());
        assert!(CardanoChainSigner.sign_transfer(&input, &[0u8; 32]).is_err());
    }

    #[test]
    fn test_sign_transfer_rejects_sender_key_mismatch() {
        let input = SignerInput::new(TransactionLoadInput::mock_cardano(TO_ADDRESS, "7000000"), TransactionFee::mock());
        let private_key = hex::decode(PRIVATE_KEY_TEST_1).unwrap();
        assert_eq!(
            CardanoChainSigner.sign_transfer(&input, &private_key).err().unwrap().to_string(),
            "Invalid input: Cardano private key does not match sender address"
        );
    }
}

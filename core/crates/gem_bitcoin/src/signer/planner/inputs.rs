use std::str::FromStr;

use bitcoin::{Amount, OutPoint, Txid};
use primitives::{BitcoinChain, SignerError, UTXO};

use super::PlanInput;
use crate::signer::address::script_for_address;

const FINAL_SEQUENCE: u32 = 0xffff_ffff;
const NON_RBF_SEQUENCE: u32 = 0xffff_fffe;
const RBF_SEQUENCE: u32 = 0xffff_fffd;

pub(super) fn spendable_inputs(chain: BitcoinChain, sender_address: &str, utxos: Vec<UTXO>) -> Result<Vec<PlanInput>, SignerError> {
    let message = |reason: &str| format!("{} {reason}", chain.get_chain());

    let sender = script_for_address(chain, sender_address)?;
    sender.unlocking_script_for(chain).ok_or_else(|| unsupported_sender_error(chain))?;
    let sender_hash = sender.public_key_hash();
    // Dash Core uses the highest non-final sequence for standard payments; it does not signal RBF.
    let sequence = match chain {
        BitcoinChain::Bitcoin | BitcoinChain::BitcoinBlake2b | BitcoinChain::BitcoinCash | BitcoinChain::Litecoin | BitcoinChain::Doge => RBF_SEQUENCE,
        BitcoinChain::Dash => NON_RBF_SEQUENCE,
        BitcoinChain::Zcash => FINAL_SEQUENCE,
    };
    let mut inputs = Vec::with_capacity(utxos.len());

    for utxo in utxos {
        let address = script_for_address(chain, &utxo.address)?;
        let unlocking_script = address.unlocking_script_for(chain).ok_or_else(|| SignerError::invalid_input(message("UTXO address type is unsupported")))?;
        let matches_sender = match (sender_hash, address.public_key_hash()) {
            (Some(s_hash), Some(u_hash)) => s_hash == u_hash,
            _ => address.script_pubkey == sender.script_pubkey,
        };
        if !matches_sender {
            return SignerError::invalid_input_err(message("UTXO address does not match sender address"));
        }
        let value = utxo.value_u64().map_err(SignerError::from_display)?;
        if value == 0 {
            return SignerError::invalid_input_err(message("UTXO amount is zero"));
        }
        let vout = u32::try_from(utxo.vout).map_err(|_| SignerError::invalid_input(message("UTXO output index is invalid")))?;
        let txid = Txid::from_str(&utxo.transaction_id).map_err(|_| SignerError::invalid_input(message("UTXO transaction id is invalid")))?;
        inputs.push(PlanInput {
            previous_output: OutPoint::new(txid, vout),
            value: Amount::from_sat(value),
            script_pubkey: address.script_pubkey,
            unlocking_script,
            sequence,
        });
    }

    Ok(inputs)
}

#[cfg(any(test, feature = "rpc"))]
pub(super) fn unfunded_sender_input(chain: BitcoinChain, sender_address: &str) -> Result<PlanInput, SignerError> {
    let sender = script_for_address(chain, sender_address)?;
    let unlocking_script = sender.unlocking_script_for(chain).ok_or_else(|| unsupported_sender_error(chain))?;
    Ok(PlanInput {
        previous_output: OutPoint::null(),
        value: Amount::ZERO,
        script_pubkey: sender.script_pubkey,
        unlocking_script,
        sequence: FINAL_SEQUENCE,
    })
}

fn unsupported_sender_error(chain: BitcoinChain) -> SignerError {
    SignerError::invalid_input(format!("{} sender address type is unsupported", chain.get_chain()))
}

#[cfg(test)]
mod tests {
    use crate::{
        address::prefixed_base58_address,
        signer::address::UnlockingScript,
        testkit::{
            address_mock::{TEST_BITCOIN_P2WPKH_ADDRESS, TEST_BITCOIN_P2WPKH_HASH},
            signer_mock::mock_utxo_with_address,
        },
    };

    use super::*;

    const P2SH_ADDRESS: &str = "33iFwdLuRpW1uK1RTRqsoi8rR4NpDzk66k";
    const TAPROOT_ADDRESS: &str = "bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr";
    const P2WSH_ADDRESS: &str = "bc1qwqdg6squsna38e46795at95yu9atm8azzmyvckulcc7kytlcckxswvvzej";

    #[test]
    fn test_spendable_inputs_address_type_validation() {
        let legacy_address = prefixed_base58_address(&[0], &TEST_BITCOIN_P2WPKH_HASH);
        let inputs = spendable_inputs(
            BitcoinChain::Bitcoin,
            TEST_BITCOIN_P2WPKH_ADDRESS,
            vec![mock_utxo_with_address(&legacy_address), mock_utxo_with_address(TEST_BITCOIN_P2WPKH_ADDRESS)],
        )
        .unwrap();
        assert_eq!(inputs[0].unlocking_script, UnlockingScript::P2pkh);
        assert_eq!(inputs[1].unlocking_script, UnlockingScript::P2wpkh);

        let p2sh_inputs = spendable_inputs(BitcoinChain::Bitcoin, P2SH_ADDRESS, vec![mock_utxo_with_address(P2SH_ADDRESS)]).unwrap();
        assert_eq!(p2sh_inputs[0].unlocking_script, UnlockingScript::P2shP2wpkh);

        let p2tr_inputs = spendable_inputs(BitcoinChain::Bitcoin, TAPROOT_ADDRESS, vec![mock_utxo_with_address(TAPROOT_ADDRESS)]).unwrap();
        assert_eq!(p2tr_inputs[0].unlocking_script, UnlockingScript::P2tr);

        let different_legacy_address = prefixed_base58_address(&[0], &[9u8; 20]);
        assert_eq!(
            spendable_inputs(BitcoinChain::Bitcoin, TEST_BITCOIN_P2WPKH_ADDRESS, vec![mock_utxo_with_address(&different_legacy_address)],).err(),
            Some(SignerError::invalid_input("bitcoin UTXO address does not match sender address")),
        );
        assert_eq!(
            spendable_inputs(BitcoinChain::Bitcoin, TEST_BITCOIN_P2WPKH_ADDRESS, vec![mock_utxo_with_address(TAPROOT_ADDRESS)]).err(),
            Some(SignerError::invalid_input("bitcoin UTXO address does not match sender address")),
        );
        assert_eq!(
            spendable_inputs(BitcoinChain::Bitcoin, TEST_BITCOIN_P2WPKH_ADDRESS, vec![mock_utxo_with_address(P2WSH_ADDRESS)]).err(),
            Some(SignerError::invalid_input("bitcoin UTXO address type is unsupported")),
        );
        assert_eq!(
            spendable_inputs(BitcoinChain::Bitcoin, P2WSH_ADDRESS, vec![mock_utxo_with_address(TEST_BITCOIN_P2WPKH_ADDRESS)]).err(),
            Some(SignerError::invalid_input("bitcoin sender address type is unsupported")),
        );
    }
}

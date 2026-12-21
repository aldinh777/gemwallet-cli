use chain_traits::AccountOutput;
use primitives::{TransactionLoadMetadata, TransactionPreloadInput, UTXO};

use crate::models::BitcoinUTXO;

pub fn map_transaction_preload(utxos: Vec<BitcoinUTXO>, input: TransactionPreloadInput) -> TransactionLoadMetadata {
    let utxos = map_utxos(utxos, input.sender_address);
    TransactionLoadMetadata::Bitcoin { payments: vec![], utxos }
}

pub fn map_utxos(utxos: Vec<BitcoinUTXO>, address: String) -> Vec<UTXO> {
    utxos.into_iter().filter(BitcoinUTXO::is_spendable).map(|output| map_output(output, &address)).collect()
}

pub(super) fn map_account_outputs(utxos: Vec<BitcoinUTXO>, address: String) -> Vec<AccountOutput> {
    utxos
        .into_iter()
        .map(|output| AccountOutput {
            pending: !output.is_spendable() || output.confirmations == Some(0),
            utxo: map_output(output, &address),
        })
        .collect()
}

fn map_output(utxo: BitcoinUTXO, address: &str) -> UTXO {
    UTXO {
        transaction_id: utxo.txid,
        vout: utxo.vout,
        value: utxo.value,
        address: address.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_map_utxos_skips_immature_coinbase() {
        let mut utxos: Vec<BitcoinUTXO> = serde_json::from_str(include_str!("../../testdata/utxos_immature_coinbase.json")).unwrap();

        utxos[2].confirmations = Some(0);
        let listed = map_account_outputs(utxos.clone(), "address".into());
        assert_eq!(
            listed.iter().map(|output| (output.utxo.value_u64().unwrap(), output.pending)).collect::<Vec<_>>(),
            vec![(307891765, true), (50000, false), (1000, true)]
        );
        let result = map_utxos(utxos, "bitcoincash:qplzr8pyqknsgxeaevu20z3zrhcms3wp8g65lxrynf".to_string());

        assert_eq!(
            result.iter().map(|utxo| utxo.transaction_id.as_str()).collect::<Vec<_>>(),
            vec!["0000000000000000000000000000000000000000000000000000000000000001", "0000000000000000000000000000000000000000000000000000000000000002"]
        );
    }
}

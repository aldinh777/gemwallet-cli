#![no_main]

use gemstone::execution::{execution_details, validate_execution};
use libfuzzer_sys::fuzz_target;
use primitives::{ApplicationMetadata, ApplicationMetadataSource, Asset, Chain, GasPriceType, TransactionInputType, TransactionLoadInput, TransactionLoadMetadata, TransferDataExtra};

fuzz_target!(|data: &[u8]| {
    if data.len() > 32768 {
        return;
    }
    for (chain, target, metadata) in [
        (Chain::Cardano, "0".repeat(64), TransactionLoadMetadata::Cardano { utxos: vec![], payments: vec![], block_number: 0 }),
        (Chain::Stellar, "C".repeat(56), TransactionLoadMetadata::Stellar { sequence: 1, is_destination_address_exist: true }),
    ] {
        let input = TransactionLoadInput {
            input_type: TransactionInputType::Generic {
                asset: Asset::from_chain(chain),
                metadata: ApplicationMetadata { name: String::new(), description: String::new(), url: String::new(), icon: String::new(), source: ApplicationMetadataSource::Local },
                extra: TransferDataExtra { to: target.clone(), data: Some(data.to_vec()), ..Default::default() },
            },
            sender_address: String::new(),
            destination_address: target,
            value: 0u32.into(),
            gas_price: GasPriceType::regular(1),
            memo: None,
            is_max_value: false,
            metadata,
        };
        let _ = execution_details(&input);
    }
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = validate_execution(Chain::InternetComputer, text, b"name 4449444c0000");
        let _ = validate_execution(Chain::Near, "contract.near", data);
    }
});

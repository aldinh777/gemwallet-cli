use num_bigint::BigUint;
use primitives::{AccountDataType, Chain, ChainSigner, SignerError, SignerInput, TransactionInputType, TransactionLoadMetadata, unix_timestamp};

use super::signer::TonSigner;

#[derive(Default)]
pub struct TonChainSigner {
    pub wallet_id: Option<u32>,
}

impl ChainSigner for TonChainSigner {
    fn sign_account_action(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        let TransactionInputType::Account {
            asset,
            account_type: AccountDataType::Activate,
        } = &input.input_type
        else {
            return SignerError::invalid_input_err("Expected TON account activation");
        };
        let TransactionLoadMetadata::Ton {
            sequence: 0,
            sender_token_address: None,
            recipient_token_address: None,
            ..
        } = &input.metadata
        else {
            return SignerError::invalid_input_err("Expected undeployed TON wallet metadata");
        };
        if asset.id != Chain::Ton.as_asset_id() || input.value != BigUint::ZERO || input.is_max_value || input.memo.is_some() || input.sender_address != input.destination_address {
            return SignerError::invalid_input_err("TON deployment cannot include a transfer");
        }
        TonSigner::for_sender(private_key, &input.sender_address, self.wallet_id)?.sign_requests(Vec::new(), &input.metadata, None)
    }

    fn sign_message(&self, message: &[u8], private_key: &[u8]) -> Result<String, SignerError> {
        let result = TonSigner::new(private_key)?.sign_personal(message, unix_timestamp())?;
        Ok(gem_encoding::encode_base64(&result.signature))
    }

    fn sign_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        TonSigner::for_sender(private_key, &input.sender_address, self.wallet_id)?.sign_transfer(input)
    }

    fn sign_token_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        TonSigner::for_sender(private_key, &input.sender_address, self.wallet_id)?.sign_token_transfer(input)
    }

    fn sign_nft_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        TonSigner::for_sender(private_key, &input.sender_address, self.wallet_id)?.sign_nft_transfer(input)
    }

    fn sign_swap(&self, input: &SignerInput, private_key: &[u8]) -> Result<Vec<String>, SignerError> {
        TonSigner::for_sender(private_key, &input.sender_address, self.wallet_id)?.sign_swap(input)
    }

    fn sign_data(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        TonSigner::for_sender(private_key, &input.sender_address, self.wallet_id)?.sign_wallet_connect(input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        signer::{TonWallet, TonWalletVersion},
        tvm::BagOfCells,
    };
    use primitives::Asset;

    #[test]
    fn test_sign_account_action() {
        let signer = TonChainSigner::default();
        let key = [7; 32];
        let public_key = TonSigner::new(&key).unwrap().public_key();
        for version in [TonWalletVersion::V4R2, TonWalletVersion::W5] {
            let wallet = TonWallet::new(public_key, version).unwrap();
            let address = wallet.address.encode_non_bounceable();
            let action = TransactionInputType::Account {
                asset: Asset::from_chain(Chain::Ton),
                account_type: AccountDataType::Activate,
            };
            let mut input = SignerInput::mock_with_input_type(action, &address, &address, "0", TransactionLoadMetadata::mock_ton(0, 1));
            let message = BagOfCells::parse_base64_root(&signer.sign_account_action(&input, &key).unwrap()).unwrap();
            assert_eq!(message.references.len(), 2);
            assert_eq!(&message.references[0].hash, wallet.address.hash_part());
            let body = &message.references[1];
            match version {
                TonWalletVersion::V4R2 => assert_eq!((body.bit_len, body.references.len()), (616, 0)),
                TonWalletVersion::W5 => {
                    assert_eq!((body.bit_len, body.references.len()), (642, 1));
                    assert_eq!((body.references[0].bit_len, body.references[0].references.len()), (0, 0));
                }
            }
            assert!(signer.sign_account_action(&input, &[8; 32]).is_err());
            input.input.destination_address.clear();
            assert!(signer.sign_account_action(&input, &key).is_err());
            input.input.destination_address = address;
            input.input.value = 1u32.into();
            assert!(signer.sign_account_action(&input, &key).is_err());
            input.input.value = 0u32.into();
            input.input.metadata = TransactionLoadMetadata::mock_ton(1, 1);
            assert!(signer.sign_account_action(&input, &key).is_err());
        }
    }
}

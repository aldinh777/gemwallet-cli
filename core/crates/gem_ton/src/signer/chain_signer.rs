use primitives::{ChainSigner, SignerError, SignerInput, unix_timestamp};

use super::signer::TonSigner;

#[derive(Default)]
pub struct TonChainSigner {
    pub wallet_id: Option<u32>,
}

impl ChainSigner for TonChainSigner {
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

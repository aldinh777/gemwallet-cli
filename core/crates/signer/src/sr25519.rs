use schnorrkel::{ExpansionMode, Keypair, MiniSecretKey};
use zeroize::Zeroizing;

use primitives::SignerError;

pub struct Sr25519KeyPair {
    keypair: Keypair,
    pub public_key_bytes: [u8; 32],
}

impl Sr25519KeyPair {
    pub fn from_private_key(private_key: &[u8]) -> Result<Self, SignerError> {
        let seed: Zeroizing<[u8; 32]> = Zeroizing::new(
            private_key
                .strip_prefix(&[1])
                .ok_or_else(|| SignerError::invalid_input("Invalid Substrate sr25519 private key"))?
                .try_into()
                .map_err(|_| SignerError::invalid_input("Invalid Substrate sr25519 private key length"))?,
        );
        let mini_secret = MiniSecretKey::from_bytes(seed.as_ref()).map_err(SignerError::from_display)?;
        let keypair = mini_secret.expand_to_keypair(ExpansionMode::Ed25519);
        Ok(Self {
            public_key_bytes: keypair.public.to_bytes(),
            keypair,
        })
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.keypair.sign_simple(b"substrate", message).to_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sr25519_tagged_key_signs_and_verifies() {
        let private_key = [vec![1], vec![7; 32]].concat();
        let keypair = Sr25519KeyPair::from_private_key(&private_key).unwrap();
        let message = b"substrate signing vector";
        let signature = keypair.sign(message);
        let public = schnorrkel::PublicKey::from_bytes(&keypair.public_key_bytes).unwrap();
        let signature = schnorrkel::Signature::from_bytes(&signature).unwrap();

        public.verify_simple(b"substrate", message, &signature).unwrap();
    }

    #[test]
    fn test_sr25519_rejects_untagged_ed25519_seed() {
        assert!(Sr25519KeyPair::from_private_key(&[1; 32]).is_err());
    }
}

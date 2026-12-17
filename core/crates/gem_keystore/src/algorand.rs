use bip39::Language;
use gem_crypto::random;
use gem_hash::sha2::sha512_256;
use zeroize::Zeroizing;

use crate::KeystoreError;

const KEY_WORDS: usize = 24;
const WORD_BITS: usize = 11;
const WORD_MASK: u16 = (1 << WORD_BITS) - 1;

fn checksum_index(key: &[u8]) -> u16 {
    let digest = Zeroizing::new(sha512_256(key));
    u16::from_le_bytes([digest[0], digest[1]]) & WORD_MASK
}

pub struct AlgorandMnemonic {
    phrase: Zeroizing<String>,
    key: Zeroizing<Vec<u8>>,
}

impl AlgorandMnemonic {
    pub fn generate() -> Result<Zeroizing<Vec<String>>, KeystoreError> {
        let key = Zeroizing::new(random::bytes::<32>()?);
        let dictionary = Language::English.word_list();
        let mut words = Zeroizing::new(Vec::with_capacity(KEY_WORDS + 1));
        let mut buffer = Zeroizing::new(0u32);
        let mut bits = 0;
        for &byte in key.iter() {
            *buffer |= u32::from(byte) << bits;
            bits += 8;
            if bits >= WORD_BITS {
                words.push(dictionary[(*buffer as u16 & WORD_MASK) as usize].to_owned());
                *buffer >>= WORD_BITS;
                bits -= WORD_BITS;
            }
        }
        words.push(dictionary[*buffer as usize].to_owned());
        words.push(dictionary[checksum_index(key.as_slice()) as usize].to_owned());
        Ok(words)
    }

    pub fn parse(phrase: &str) -> Result<Self, KeystoreError> {
        let mut input = phrase.split_whitespace();
        let mut key = Zeroizing::new(Vec::with_capacity(33));
        let mut normalized = Zeroizing::new(String::with_capacity(25 * 9));
        let mut buffer = Zeroizing::new(0u32);
        let mut bits = 0;
        for _ in 0..KEY_WORDS {
            let word = input.next().ok_or_else(|| KeystoreError::invalid_input("Algorand Native phrase (expected 25 words)"))?;
            let index = Language::English.find_word(word).ok_or_else(|| KeystoreError::invalid_input("Algorand Native word"))?;
            normalized.push_str(word);
            normalized.push(' ');
            *buffer |= u32::from(index) << bits;
            bits += WORD_BITS;
            while bits >= 8 {
                key.push(*buffer as u8);
                *buffer >>= 8;
                bits -= 8;
            }
        }
        // 24 little-endian 11-bit words encode a 32-byte seed and one zero padding byte.
        if key[32] != 0 {
            return Err(KeystoreError::invalid_input("Algorand Native padding"));
        }
        key.truncate(32);
        let checksum = input.next().ok_or_else(|| KeystoreError::invalid_input("Algorand Native phrase (expected 25 words)"))?;
        let expected = checksum_index(&key);
        if input.next().is_some() || Language::English.find_word(checksum) != Some(expected) {
            return Err(KeystoreError::invalid_input("Algorand Native checksum or word count"));
        }
        normalized.push_str(checksum);
        Ok(Self { phrase: normalized, key })
    }

    pub fn into_key(self) -> Zeroizing<Vec<u8>> {
        self.key
    }

    pub fn into_phrase(self) -> Zeroizing<String> {
        self.phrase
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_native_phrase() {
        let words = AlgorandMnemonic::generate().unwrap();
        assert_eq!(words.len(), 25);
        let phrase = Zeroizing::new(words.join(" "));
        assert!(AlgorandMnemonic::parse(&phrase).unwrap().into_phrase() == phrase);
    }

    #[test]
    fn test_algorand_native_checksum_and_padding() {
        let mut words = ["abandon"; 25];
        words[24] = "invest";
        let phrase = Zeroizing::new(words.join(" "));
        assert!(AlgorandMnemonic::parse(&phrase).unwrap().into_key().iter().all(|byte| *byte == 0));
        assert!(AlgorandMnemonic::parse(&words[..24].join(" ")).is_err());
        assert!(AlgorandMnemonic::parse(&format!("{} abandon", phrase.as_str())).is_err());
        words[23] = "absurd";
        assert!(AlgorandMnemonic::parse(&words.join(" ")).is_err());
        words[23] = "invalidword";
        assert!(AlgorandMnemonic::parse(&words.join(" ")).is_err());
        words[23] = "abandon";
        words[24] = "ability";
        assert!(AlgorandMnemonic::parse(&words.join(" ")).is_err());
    }
}

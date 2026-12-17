mod english;

use std::time::{SystemTime, UNIX_EPOCH};

use bip39::Language;
use crc32fast::Hasher;
use curve25519_dalek::scalar::Scalar;
use gem_crypto::random;
use pbkdf2::pbkdf2_hmac;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::KeystoreError;

use self::english::WORDS;

pub struct MoneroMnemonic {
    phrase: Zeroizing<String>,
    key: Zeroizing<[u8; 32]>,
}

impl MoneroMnemonic {
    pub fn generate_legacy() -> Result<Zeroizing<Vec<String>>, KeystoreError> {
        let entropy = Zeroizing::new(random::bytes::<64>()?);
        let spend = Zeroizing::new(Scalar::from_bytes_mod_order_wide(&entropy));
        if *spend == Scalar::ZERO {
            return Err(KeystoreError::invalid_input("Monero spend key"));
        }
        let base = WORDS.len() as u64;
        let mut words = Zeroizing::new(Vec::with_capacity(25));
        let mut checksum = Hasher::new();
        for bytes in spend.as_bytes().as_chunks::<4>().0 {
            let value = u64::from(u32::from_le_bytes(*bytes));
            let a = value % base;
            let b = (value / base + a) % base;
            let c = (value / base / base + b) % base;
            for index in [a, b, c] {
                let word = WORDS[index as usize];
                checksum.update(&word.as_bytes()[..3]);
                words.push(word.to_owned());
            }
        }
        let check = words[checksum.finalize() as usize % words.len()].clone();
        words.push(check);
        Ok(words)
    }

    pub fn generate_polyseed() -> Result<Zeroizing<Vec<String>>, KeystoreError> {
        const EPOCH: u64 = 1_635_768_000;
        const MONTH: u64 = 2_629_746;
        let time = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| KeystoreError::invalid_input("system time"))?;
        let birthday = (time.as_secs().saturating_sub(EPOCH) / MONTH) & 0x3ff;
        let entropy = Zeroizing::new(random::bytes::<30>()?);
        let mut indices = Zeroizing::new([0u16; 16]);
        for (i, bytes) in entropy.as_chunks::<2>().0.iter().enumerate() {
            indices[i + 1] = ((u16::from_le_bytes(*bytes) & 0x3ff) << 1) | ((birthday >> (14 - i)) & 1) as u16;
        }
        indices[0] = polyseed_checksum(&indices);
        Ok(Zeroizing::new(indices.iter().map(|index| Language::English.word_list()[usize::from(*index)].to_owned()).collect()))
    }

    pub fn is_legacy_word(word: &str) -> bool {
        WORDS.binary_search(&word).is_ok()
    }

    pub fn is_polyseed_word(word: &str) -> bool {
        polyseed_word(word).is_some()
    }

    pub fn parse(phrase: &str) -> Result<Self, KeystoreError> {
        match phrase.split_whitespace().count() {
            16 => polyseed(phrase),
            25 => Ok(Self {
                key: legacy(phrase).ok_or_else(|| KeystoreError::invalid_input("Monero seed word, checksum or spend key"))?,
                phrase: Zeroizing::new(phrase.to_owned()),
            }),
            _ => Err(KeystoreError::invalid_input("expected 16 Polyseed or 25 Monero words")),
        }
    }

    pub fn into_key(self) -> Zeroizing<[u8; 32]> {
        self.key
    }

    pub fn into_phrase(self) -> Zeroizing<String> {
        self.phrase
    }
}

fn polyseed_word(word: &str) -> Option<u16> {
    let english = Language::English;
    if word.len() < 4 {
        return english.find_word(word);
    }
    let full = english.words_by_prefix_iter(word).next()?;
    english.find_word(full)
}

fn polyseed_checksum(words: &[u16; 16]) -> u16 {
    // Evaluate at x = 2 in GF(2048), reducing by x^11 + x^2 + 1.
    words.iter().rev().fold(0u16, |sum, word| {
        let doubled = (sum << 1) ^ if sum & 0x400 != 0 { 0x805 } else { 0 };
        doubled ^ word
    })
}

fn polyseed(phrase: &str) -> Result<MoneroMnemonic, KeystoreError> {
    let mut words = Zeroizing::new([0u16; 16]);
    for (index, word) in words.iter_mut().zip(phrase.split_whitespace()) {
        *index = polyseed_word(word).ok_or_else(|| KeystoreError::invalid_input("Polyseed word"))?;
    }
    if polyseed_checksum(&words) != 0 {
        return Err(KeystoreError::invalid_input("Polyseed checksum"));
    }

    let mut secret = Zeroizing::new([0u8; 32]);
    let mut metadata = 0u32;
    for (i, word) in words[1..].iter().enumerate() {
        metadata = (metadata << 1) | u32::from(word & 1);
        for bit in 0..10 {
            let byte = &mut secret[(i * 10 + bit) / 8];
            *byte = (*byte << 1) | ((word >> (10 - bit)) & 1) as u8;
        }
    }
    if metadata >> 10 != 0 {
        return Err(KeystoreError::unsupported("encrypted or extended Polyseed"));
    }
    let mut salt = [0u8; 32];
    salt[..16].copy_from_slice(b"POLYSEED key\x00\xff\xff\xff");
    salt[20..24].copy_from_slice(&metadata.to_le_bytes());
    let mut key = Zeroizing::new([0u8; 32]);
    pbkdf2_hmac::<Sha256>(secret.as_slice(), &salt, 10_000, key.as_mut_slice());
    let mut phrase = Zeroizing::new(String::with_capacity(16 * 9));
    for index in words.iter() {
        if !phrase.is_empty() {
            phrase.push(' ');
        }
        phrase.push_str(Language::English.word_list()[usize::from(*index)]);
    }
    Ok(MoneroMnemonic { phrase, key })
}

fn legacy(phrase: &str) -> Option<Zeroizing<[u8; 32]>> {
    let mut words = phrase.split_whitespace();
    let mut checksum = Hasher::new();
    let mut indices = Zeroizing::new([0u64; 24]);
    for index in indices.iter_mut() {
        let word = words.next()?;
        *index = WORDS.binary_search(&word).ok()? as u64;
        checksum.update(&word.as_bytes()[..3]);
    }
    let position = checksum.finalize() as usize % indices.len();
    if words.next()? != WORDS[indices[position] as usize] || words.next().is_some() {
        return None;
    }

    let mut spend = Zeroizing::new([0; 32]);
    let base = WORDS.len() as u64;
    for (bytes, &[a, b, c]) in spend.as_chunks_mut::<4>().0.iter_mut().zip(indices.as_chunks::<3>().0) {
        let value = a + base * ((base + b - a) % base) + base * base * ((base + c - b) % base);
        bytes.copy_from_slice(&u32::try_from(value).ok()?.to_le_bytes());
    }
    let canonical = Zeroizing::new(Scalar::from_bytes_mod_order(*spend));
    (canonical.as_bytes() == &*spend && *canonical != Scalar::ZERO).then_some(spend)
}

#[cfg(test)]
mod tests {
    use gem_hash::sha2::sha256;

    use super::*;

    #[test]
    fn test_generate_monero_phrases() {
        for (words, count) in [(MoneroMnemonic::generate_legacy().unwrap(), 25), (MoneroMnemonic::generate_polyseed().unwrap(), 16)] {
            assert_eq!(words.len(), count);
            let phrase = Zeroizing::new(words.join(" "));
            let parsed = MoneroMnemonic::parse(&phrase).unwrap();
            assert!(parsed.phrase == phrase);
            assert!(*parsed.key != [0; 32]);
        }
    }

    #[test]
    fn test_polyseed() {
        let words = Zeroizing::new("able ".repeat(14));
        let phrase = Zeroizing::new(format!("unknown {}about", words.as_str()));
        let key = MoneroMnemonic::parse(&phrase).unwrap().into_key();
        let abbreviated = Zeroizing::new(phrase.replace("unknown", "unkn").replace("about", "abou"));
        let parsed = MoneroMnemonic::parse(&abbreviated).unwrap();
        assert!(parsed.phrase == phrase && parsed.key == key);
        assert_eq!(
            sha256(key.as_slice()),
            [243, 127, 67, 102, 103, 143, 2, 218, 145, 241, 201, 212, 101, 35, 183, 122, 6, 84, 200, 46, 148, 7, 142, 138, 254, 36, 125, 136, 4, 6, 252, 93]
        );
        assert!(MoneroMnemonic::parse(&phrase.replace("about", "able")).is_err());
        assert!(MoneroMnemonic::parse(&phrase.replace("about", "invalidword")).is_err());
    }

    #[test]
    fn test_from_mnemonic() {
        let words = Zeroizing::new("honked camp dash ".repeat(8));
        let phrase = Zeroizing::new(format!("{}dash", words.as_str()));
        let keys = legacy(&phrase).unwrap();
        assert!(keys.as_chunks::<4>().0.iter().all(|bytes| *bytes == 0x0a345678u32.to_le_bytes()));
        assert!(legacy(&words).is_none());
        for suffix in ["camp", "unknown", "dash dash"] {
            assert!(legacy(&format!("{}{suffix}", words.as_str())).is_none());
        }
        assert!(legacy(&"abbey ".repeat(25)).is_none());
        assert!(legacy(&("abbey zoom zones ".repeat(8) + "zoom")).is_none());
        assert!(legacy(&("abbey abbey zoom ".repeat(8) + "abbey")).is_none());
    }
}

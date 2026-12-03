use blake2::digest::consts::U16;
use blake2::digest::consts::{U28, U32, U64};
use blake2::digest::{CustomizedInit, KeyInit, Mac};
use blake2::{Blake2b, Blake2bMac, Digest};

pub fn blake2b_128(bytes: &[u8]) -> [u8; 16] {
    Blake2b::<U16>::digest(bytes).into()
}

pub fn blake2b_224(bytes: &[u8]) -> [u8; 28] {
    Blake2b::<U28>::digest(bytes).into()
}

pub fn blake2b_256(bytes: &[u8]) -> [u8; 32] {
    Blake2b::<U32>::digest(bytes).into()
}

pub fn blake2b_256_personal(bytes: &[u8], personal: &[u8; 16]) -> [u8; 32] {
    let mut hasher = Blake2b::<U32>::new_customized(personal);
    hasher.update(bytes);
    hasher.finalize().into()
}

pub fn blake2b_256_keyed(bytes: &[u8], key: &[u8]) -> [u8; 32] {
    let mut mac = Blake2bMac::<U32>::new_from_slice(key).expect("blake2b key <= 64 bytes");
    Mac::update(&mut mac, bytes);
    mac.finalize().into_bytes().into()
}

pub fn blake2b_512(bytes: &[u8]) -> [u8; 64] {
    Blake2b::<U64>::digest(bytes).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_blake2b_256_personal() {
        assert_eq!(gem_encoding::encode_hex(blake2b_256_personal(&[], b"ZTxIdSaplingHash")), "6f2fc8f98feafd94e74a0df4bed74391ee0b5a69945e4ced8ca8a095206f00ae");
    }
}

use bech32::primitives::decode::CheckedHrpstring;
use bech32::{Bech32, Hrp};
use zeroize::Zeroizing;

use crate::{CARDANO_EXTENDED_PRIVATE_KEY_LENGTH, SignerError};

const PAIR_LEN: usize = 340;
const PAYMENT: Hrp = Hrp::parse_unchecked("addr_xsk");
const STAKE: Hrp = Hrp::parse_unchecked("stake_xsk");
const NODE_LEN: usize = CARDANO_EXTENDED_PRIVATE_KEY_LENGTH / 2;

fn valid_node(bytes: &[u8]) -> bool {
    bytes.len() == NODE_LEN && bytes[0] & 7 == 0 && bytes[31] & 0xc0 == 0x40 && bytes[32..64].iter().any(|&byte| byte != 0)
}

pub(super) fn decode(value: &str) -> Option<Zeroizing<Vec<u8>>> {
    if value.len() != PAIR_LEN {
        return None;
    }
    let (payment, stake) = value.split_once(':')?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(CARDANO_EXTENDED_PRIVATE_KEY_LENGTH));
    for (part, hrp) in [(payment, PAYMENT), (stake, STAKE)] {
        let checked = CheckedHrpstring::new::<Bech32>(part).ok()?;
        if checked.hrp() != hrp || checked.byte_iter().len() != NODE_LEN {
            return None;
        }
        bytes.extend(checked.byte_iter());
    }
    let canonical = Zeroizing::new(encode(&bytes).ok()?);
    canonical.eq_ignore_ascii_case(value).then_some(bytes)
}

pub(super) fn encode(bytes: &[u8]) -> Result<String, SignerError> {
    let invalid = || SignerError::invalid_input("Invalid Cardano payment and stake keys");
    if bytes.len() != CARDANO_EXTENDED_PRIVATE_KEY_LENGTH {
        return Err(invalid());
    }
    let (payment, stake) = bytes.split_at(NODE_LEN);
    if !valid_node(payment) || !valid_node(stake) || payment[..32] == stake[..32] {
        return Err(invalid());
    }
    let mut result = String::with_capacity(PAIR_LEN);
    bech32::encode_to_fmt::<Bech32, _>(&mut result, PAYMENT, payment).map_err(|_| invalid())?;
    result.push(':');
    bech32::encode_to_fmt::<Bech32, _>(&mut result, STAKE, stake).map_err(|_| invalid())?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cardano_requires_two_valid_extended_keys() {
        let mut bytes = Zeroizing::new([0x40; CARDANO_EXTENDED_PRIVATE_KEY_LENGTH]);
        bytes[NODE_LEN] = 0x48;
        let value = Zeroizing::new(encode(bytes.as_slice()).unwrap());
        let (payment, stake) = value.split_once(':').unwrap();
        assert!(decode(&value).unwrap().as_slice() == bytes.as_slice());
        assert!(decode(payment).is_none());
        assert!(decode(stake).is_none());
        assert!(decode(&format!("{stake}:{payment}")).is_none());
        let mut damaged = value.clone();
        let last = damaged.pop().unwrap();
        damaged.push(if last == 'q' { 'p' } else { 'q' });
        assert!(decode(&damaged).is_none());
        for index in [0, 31, NODE_LEN, NODE_LEN + 31] {
            let mut invalid = bytes.clone();
            invalid[index] = 1;
            assert!(encode(invalid.as_slice()).is_err());
        }
        bytes[32..64].fill(0);
        assert!(encode(bytes.as_slice()).is_err());
    }
}

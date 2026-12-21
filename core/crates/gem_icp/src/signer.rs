use gem_hash::sha2::sha256;
use num_traits::ToPrimitive;
use primitives::{ChainSigner, SignerError, SignerInput, TransactionLoadMetadata, hex};
use signer::{SignatureScheme, Signer, secp256k1_uncompressed_public_key};

use crate::address::{IcpAddress, account_id_bytes_from_principal, canister_bytes, principal_from_uncompressed_secp256k1, spki_from_uncompressed_secp256k1};
use crate::candid_cbor::{CborValue, encode_cbor_value, write_leb128_u64};
use crate::model::{ICP_FEE_E8S, ICP_LEDGER_CANISTER_ID_BYTES, IcpSignedBundle};

const IC_REQUEST_DOMAIN: &[u8] = b"\x0Aic-request";
const INGRESS_EXPIRY_OFFSET_NANOS: u64 = 240_000_000_000;
const CBOR_SELF_DESCRIBED_TAG: u64 = 55799;

// Candid field hashes verified via h = (h * 223 + byte) mod 2^32
const FIELD_TO: u32 = 0x0000_657b;
const FIELD_FEE: u32 = 0x004d_be46;
const FIELD_MEMO: u32 = 0x4859_44ba;
const FIELD_FROM_SUBACCOUNT: u32 = 0x6d65_2f22;
const FIELD_CREATED_AT_TIME: u32 = 0xc23c_f982;
const FIELD_AMOUNT: u32 = 0xd503_11d8;
const FIELD_E8S: u32 = 0x004c_d4e0;
const FIELD_TIMESTAMP_NANOS: u32 = 0x1003_bb56;

#[derive(Default)]
pub struct IcpChainSigner;

impl ChainSigner for IcpChainSigner {
    fn sign_data(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        self.sign_transfer(input, private_key)
    }
    fn sign_transfer(&self, input: &SignerInput, private_key: &[u8]) -> Result<String, SignerError> {
        let created_at_nanos = match input.input.metadata {
            TransactionLoadMetadata::InternetComputer { created_at_nanos } if created_at_nanos > 0 => created_at_nanos,
            _ => return Err(SignerError::invalid_input("expected InternetComputer transaction metadata")),
        };

        let uncompressed_pubkey = secp256k1_uncompressed_public_key(private_key)?;
        let spki = spki_from_uncompressed_secp256k1(&uncompressed_pubkey).map_err(SignerError::invalid_input)?;
        let principal = principal_from_uncompressed_secp256k1(&uncompressed_pubkey).map_err(SignerError::invalid_input)?;
        let derived_sender = IcpAddress::try_parse(&hex::encode(account_id_bytes_from_principal(&principal))).ok_or_else(|| SignerError::signing_error("derived invalid ICP sender address"))?;
        let sender = IcpAddress::try_parse(&input.input.sender_address).ok_or_else(|| SignerError::invalid_input("invalid ICP sender address"))?;
        if sender != derived_sender {
            return Err(SignerError::invalid_input("private key does not match ICP sender address"));
        }

        if let Ok(extra) = input.get_data_extra() {
            let canister = canister_bytes(&input.destination_address).map_err(SignerError::invalid_input)?;
            let (method, encoded) = extra
                .data_as_str()
                .map_err(SignerError::invalid_input)?
                .split_once(' ')
                .ok_or_else(|| SignerError::invalid_input("Expected method and Candid hex"))?;
            let arg = hex::decode(encoded.strip_prefix("0x").unwrap_or(encoded)).map_err(SignerError::from_display)?;
            if !arg.starts_with(b"DIDL") || method.is_empty() || input.value != 0u32.into() {
                return SignerError::invalid_input_err("Invalid canister call");
            }
            let mut bundle = build_call(&principal, &spki, private_key, created_at_nanos, &canister, method, &arg)?;
            bundle.canister = Some(input.destination_address.clone());
            return serde_json::to_string(&bundle).map_err(SignerError::from_display);
        }
        let recipient = IcpAddress::try_parse(&input.input.destination_address).ok_or_else(|| SignerError::invalid_input("invalid ICP recipient address"))?;
        let amount_e8s = input.value.to_u64().ok_or_else(|| SignerError::invalid_input("ICP transfer amount overflow"))?;
        let memo = parse_icp_memo(input.input.memo.as_deref())?;

        let bundle = build_signed_transfer_bundle(&principal, &spki, private_key, recipient.as_bytes(), amount_e8s, ICP_FEE_E8S, memo, created_at_nanos)?;
        serde_json::to_string(&bundle).map_err(SignerError::from_display)
    }
}

fn parse_icp_memo(memo: Option<&str>) -> Result<u64, SignerError> {
    let Some(raw) = memo.map(str::trim).filter(|m| !m.is_empty()) else {
        return Ok(0);
    };
    raw.parse::<u64>().map_err(|_| SignerError::invalid_input("ICP memo must be a non-negative 64-bit integer"))
}

pub(crate) fn encode_transfer_args_candid(to: &[u8; 32], amount_e8s: u64, fee_e8s: u64, memo: u64, created_at_nanos: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    // Magic header
    out.extend_from_slice(b"DIDL");
    // Type table length = 6
    out.push(0x06);

    // Type 0: vec nat8 (-19 = 0x6d, -5 = 0x7b)
    out.extend_from_slice(&[0x6d, 0x7b]);

    // Type 1: Tokens = record { e8s : nat64 }
    out.extend_from_slice(&[0x6c, 0x01]);
    write_leb128_u64(&mut out, u64::from(FIELD_E8S));
    out.push(0x78); // -8 = nat64

    // Type 2: opt Type(0) (from_subaccount)
    out.extend_from_slice(&[0x6e, 0x00]);

    // Type 3: TimeStamp = record { timestamp_nanos : nat64 }
    out.extend_from_slice(&[0x6c, 0x01]);
    write_leb128_u64(&mut out, u64::from(FIELD_TIMESTAMP_NANOS));
    out.push(0x78);

    // Type 4: opt Type(3) (created_at_time)
    out.extend_from_slice(&[0x6e, 0x03]);

    // Type 5: TransferArgs record (6 fields sorted by strictly ascending Candid hash)
    out.extend_from_slice(&[0x6c, 0x06]);
    write_leb128_u64(&mut out, u64::from(FIELD_TO));
    out.push(0x00);
    write_leb128_u64(&mut out, u64::from(FIELD_FEE));
    out.push(0x01);
    write_leb128_u64(&mut out, u64::from(FIELD_MEMO));
    out.push(0x78);
    write_leb128_u64(&mut out, u64::from(FIELD_FROM_SUBACCOUNT));
    out.push(0x02);
    write_leb128_u64(&mut out, u64::from(FIELD_CREATED_AT_TIME));
    out.push(0x04);
    write_leb128_u64(&mut out, u64::from(FIELD_AMOUNT));
    out.push(0x01);

    // Arguments sequence: 1 argument of Type 5
    out.extend_from_slice(&[0x01, 0x05]);

    // Values in ascending field-hash order: to, fee, memo, from_subaccount, created_at_time, amount
    write_leb128_u64(&mut out, 32);
    out.extend_from_slice(to);
    out.extend_from_slice(&fee_e8s.to_le_bytes());
    out.extend_from_slice(&memo.to_le_bytes());
    out.push(0x00); // from_subaccount = None
    out.push(0x01); // created_at_time = Some(...)
    out.extend_from_slice(&created_at_nanos.to_le_bytes());
    out.extend_from_slice(&amount_e8s.to_le_bytes());

    out
}

pub(crate) fn build_signed_transfer_bundle(principal: &[u8; 29], spki: &[u8], private_key: &[u8], to: &[u8; 32], amount_e8s: u64, fee_e8s: u64, memo: u64, created_at_nanos: u64) -> Result<IcpSignedBundle, SignerError> {
    let arg = encode_transfer_args_candid(to, amount_e8s, fee_e8s, memo, created_at_nanos);

    build_call(principal, spki, private_key, created_at_nanos, &ICP_LEDGER_CANISTER_ID_BYTES, "transfer", &arg)
}

fn build_call(principal: &[u8; 29], spki: &[u8], private_key: &[u8], created_at_nanos: u64, canister: &[u8], method: &str, arg: &[u8]) -> Result<IcpSignedBundle, SignerError> {
    let ingress_expiry = created_at_nanos.saturating_add(INGRESS_EXPIRY_OFFSET_NANOS);
    let call_content = vec![
        ("request_type", HashVal::Text("call")),
        ("sender", HashVal::Bytes(principal)),
        ("ingress_expiry", HashVal::U64(ingress_expiry)),
        ("canister_id", HashVal::Bytes(canister)),
        ("method_name", HashVal::Text(method)),
        ("arg", HashVal::Bytes(arg)),
    ];
    let request_id = compute_request_id(&call_content);
    let call_sig = sign_request_id(&request_id, private_key)?;
    let call_envelope = encode_signed_envelope(call_content, spki, &call_sig);

    let req_status_path = vec![HashVal::Bytes(b"request_status"), HashVal::Bytes(&request_id)];
    let paths = vec![HashVal::Array(&req_status_path)];
    let read_state_content = vec![
        ("request_type", HashVal::Text("read_state")),
        ("sender", HashVal::Bytes(principal)),
        ("ingress_expiry", HashVal::U64(ingress_expiry)),
        ("paths", HashVal::Array(&paths)),
    ];
    let read_state_id = compute_request_id(&read_state_content);
    let read_state_sig = sign_request_id(&read_state_id, private_key)?;
    let read_state_envelope = encode_signed_envelope(read_state_content, spki, &read_state_sig);

    Ok(IcpSignedBundle {
        canister: None,
        request_id: hex::encode(request_id),
        call_envelope_hex: hex::encode(call_envelope),
        read_state_envelope_hex: hex::encode(read_state_envelope),
    })
}

enum HashVal<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
    U64(u64),
    Array(&'a [HashVal<'a>]),
}

impl<'a> HashVal<'a> {
    fn hash(&self) -> [u8; 32] {
        match self {
            HashVal::Text(s) => sha256(s.as_bytes()),
            HashVal::Bytes(b) => sha256(b),
            HashVal::U64(n) => {
                let mut leb = Vec::with_capacity(10);
                write_leb128_u64(&mut leb, *n);
                sha256(&leb)
            }
            HashVal::Array(items) => {
                let mut buf = Vec::with_capacity(items.len() * 32);
                for item in *items {
                    buf.extend_from_slice(&item.hash());
                }
                sha256(&buf)
            }
        }
    }

    fn to_cbor(&self) -> CborValue {
        match self {
            HashVal::Text(s) => CborValue::Text((*s).to_string()),
            HashVal::Bytes(b) => CborValue::Bytes((*b).to_vec()),
            HashVal::U64(n) => CborValue::Unsigned(*n),
            HashVal::Array(items) => CborValue::Array(items.iter().map(HashVal::to_cbor).collect()),
        }
    }
}

fn compute_request_id(fields: &[(&str, HashVal<'_>)]) -> [u8; 32] {
    let mut pairs: Vec<[u8; 64]> = fields
        .iter()
        .map(|(key, val)| {
            let mut entry = [0u8; 64];
            entry[..32].copy_from_slice(&sha256(key.as_bytes()));
            entry[32..].copy_from_slice(&val.hash());
            entry
        })
        .collect();
    pairs.sort_unstable();

    let mut map_bytes = Vec::with_capacity(pairs.len() * 64);
    for pair in pairs {
        map_bytes.extend_from_slice(&pair);
    }
    sha256(&map_bytes)
}

fn sign_request_id(request_id: &[u8; 32], private_key: &[u8]) -> Result<[u8; 64], SignerError> {
    let mut digest = Vec::with_capacity(IC_REQUEST_DOMAIN.len() + 32);
    digest.extend_from_slice(IC_REQUEST_DOMAIN);
    digest.extend_from_slice(request_id);
    let hashed = sha256(&digest);
    let sig = Signer::sign_digest(SignatureScheme::Secp256k1, &hashed, private_key)?;
    sig.get(..64).and_then(|s| s.try_into().ok()).ok_or_else(|| SignerError::signing_error("expected 64-byte secp256k1 signature"))
}

fn encode_signed_envelope(content: Vec<(&str, HashVal<'_>)>, spki: &[u8], signature: &[u8; 64]) -> Vec<u8> {
    let content_map = CborValue::Map(content.into_iter().map(|(k, v)| (CborValue::Text(k.to_string()), v.to_cbor())).collect());
    let envelope = CborValue::Tag(
        CBOR_SELF_DESCRIBED_TAG,
        Box::new(CborValue::Map(vec![
            (CborValue::Text("content".to_string()), content_map),
            (CborValue::Text("sender_pubkey".to_string()), CborValue::Bytes(spki.to_vec())),
            (CborValue::Text("sender_sig".to_string()), CborValue::Bytes(signature.to_vec())),
        ])),
    );
    let mut out = Vec::new();
    encode_cbor_value(&mut out, &envelope);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::{encode_principal_text, spki_from_uncompressed_secp256k1};
    use crate::candid_cbor::{decode_cbor, map_lookup, unwrap_tag};
    use num_bigint::{BigInt, BigUint};
    use primitives::{Asset, Chain, TransactionInputType, TransactionLoadInput};

    const TEST_PRIVKEY: &str = "1e9d38b5274152a78dff1a86fa464ceadc1f4238ca2c17060c3c507349424a34";

    #[test]
    fn test_compute_request_id_matches_ic_spec() {
        let fields = [
            ("request_type", HashVal::Text("call")),
            ("sender", HashVal::Bytes(&[4])),
            ("ingress_expiry", HashVal::U64(1_685_570_400_000_000_000)),
            ("canister_id", HashVal::Bytes(&[0, 0, 0, 0, 0, 0, 4, 0xd2])),
            ("method_name", HashVal::Text("hello")),
            ("arg", HashVal::Bytes(b"DIDL\x00\xfd*")),
        ];
        assert_eq!(hex::encode(compute_request_id(&fields)), "1d1091364d6bb8a6c16b203ee75467d59ead468f523eb058880ae8ec80e2b101");
    }

    #[test]
    fn test_candid_transfer_args_encoding() {
        let to = [0xab; 32];
        let encoded = encode_transfer_args_candid(&to, 100_000_000, 10_000, 42, 1_700_000_000_000_000_000);
        assert_eq!(&encoded[..4], b"DIDL");
        // Verify arg values suffix length: 1 + 32 (to) + 8 (fee) + 8 (memo) + 1 (None) + 1 + 8 (Some created_at) + 8 (amount) = 67 bytes
        assert!(encoded.ends_with(&100_000_000u64.to_le_bytes()));
    }

    #[test]
    fn test_sign_icp_transfer_produces_valid_cbor_envelopes() {
        let priv_bytes = hex::decode(TEST_PRIVKEY).unwrap();
        let pubkey = secp256k1_uncompressed_public_key(&priv_bytes).unwrap();
        let principal = principal_from_uncompressed_secp256k1(&pubkey).unwrap();
        assert!(encode_principal_text(&principal).contains('-'));
        let spki = spki_from_uncompressed_secp256k1(&pubkey).unwrap();
        assert_eq!(spki.len(), 88);
        let sender = crate::address::account_id_from_uncompressed_secp256k1(&pubkey).unwrap();

        let asset = Asset::from_chain(Chain::InternetComputer);
        let input = SignerInput {
            input: TransactionLoadInput {
                input_type: TransactionInputType::Transfer { asset },
                sender_address: sender.clone(),
                destination_address: sender,
                value: BigUint::from(50_000_000u64),
                gas_price: primitives::GasPriceType::Regular { gas_price: BigInt::from(ICP_FEE_E8S) },
                memo: Some("12345".to_string()),
                is_max_value: false,
                metadata: TransactionLoadMetadata::InternetComputer { created_at_nanos: 1_796_216_899_082_000_000 },
            },
            fee: primitives::TransactionFee::new_from_fee(BigInt::from(ICP_FEE_E8S), Chain::InternetComputer.as_asset_id()),
        };

        let raw = IcpChainSigner.sign_transfer(&input, &priv_bytes).unwrap();
        let bundle: IcpSignedBundle = serde_json::from_str(&raw).unwrap();
        assert_eq!(bundle.request_id.len(), 64);

        let call_cbor = decode_cbor(&hex::decode(&bundle.call_envelope_hex).unwrap()).unwrap();
        let CborValue::Tag(CBOR_SELF_DESCRIBED_TAG, _) = call_cbor else {
            panic!("expected tag 55799");
        };
        let content = map_lookup(&call_cbor, "content").unwrap();
        assert!(matches!(map_lookup(content, "method_name").map(unwrap_tag), Some(CborValue::Text(m)) if m == "transfer"));

        let rs_cbor = decode_cbor(&hex::decode(&bundle.read_state_envelope_hex).unwrap()).unwrap();
        let rs_content = map_lookup(&rs_cbor, "content").unwrap();
        assert!(matches!(map_lookup(rs_content, "request_type").map(unwrap_tag), Some(CborValue::Text(t)) if t == "read_state"));
    }

    #[test]
    fn test_invalid_icp_memo_fails() {
        let priv_bytes = hex::decode(TEST_PRIVKEY).unwrap();
        let pubkey = secp256k1_uncompressed_public_key(&priv_bytes).unwrap();
        let sender = crate::address::account_id_from_uncompressed_secp256k1(&pubkey).unwrap();
        let input = SignerInput {
            input: TransactionLoadInput {
                input_type: TransactionInputType::Transfer {
                    asset: Asset::from_chain(Chain::InternetComputer),
                },
                sender_address: sender.clone(),
                destination_address: sender,
                value: BigUint::from(1000u64),
                gas_price: primitives::GasPriceType::Regular { gas_price: BigInt::from(ICP_FEE_E8S) },
                memo: Some("abc".to_string()),
                is_max_value: false,
                metadata: TransactionLoadMetadata::InternetComputer { created_at_nanos: 1_796_216_899_082_000_000 },
            },
            fee: primitives::TransactionFee::new_from_fee(BigInt::from(ICP_FEE_E8S), Chain::InternetComputer.as_asset_id()),
        };
        assert!(IcpChainSigner.sign_transfer(&input, &priv_bytes).is_err());
    }
}

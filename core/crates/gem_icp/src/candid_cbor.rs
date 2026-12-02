use std::collections::BTreeMap;

pub(crate) fn write_leb128_u64(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

pub(crate) fn read_leb128_u64(input: &[u8], cursor: &mut usize) -> Result<u64, String> {
    let mut result = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *input.get(*cursor).ok_or("unexpected EOF reading LEB128")?;
        *cursor += 1;
        if shift >= 64 {
            return Err("LEB128 overflow".to_string());
        }
        result |= u64::from(byte & 0x7f) << shift;
        if (byte & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
    }
}

pub(crate) fn read_sleb128_i64(input: &[u8], cursor: &mut usize) -> Result<i64, String> {
    let mut result = 0i64;
    let mut shift = 0u32;
    loop {
        let byte = *input.get(*cursor).ok_or("unexpected EOF reading SLEB128")?;
        *cursor += 1;
        if shift >= 64 {
            return Err("SLEB128 overflow".to_string());
        }
        result |= i64::from(byte & 0x7f) << shift;
        shift += 7;
        if (byte & 0x80) == 0 {
            if shift < 64 && (byte & 0x40) != 0 {
                result |= !0i64 << shift;
            }
            return Ok(result);
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum CborValue {
    Unsigned(u64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<CborValue>),
    Map(Vec<(CborValue, CborValue)>),
    Tag(u64, Box<CborValue>),
    Other,
}

pub(crate) fn encode_cbor_value(out: &mut Vec<u8>, value: &CborValue) {
    match value {
        CborValue::Unsigned(n) => write_cbor_head(out, 0, *n),
        CborValue::Bytes(bytes) => {
            write_cbor_head(out, 2, bytes.len() as u64);
            out.extend_from_slice(bytes);
        }
        CborValue::Text(text) => {
            write_cbor_head(out, 3, text.len() as u64);
            out.extend_from_slice(text.as_bytes());
        }
        CborValue::Array(items) => {
            write_cbor_head(out, 4, items.len() as u64);
            for item in items {
                encode_cbor_value(out, item);
            }
        }
        CborValue::Map(entries) => {
            write_cbor_head(out, 5, entries.len() as u64);
            for (k, v) in entries {
                encode_cbor_value(out, k);
                encode_cbor_value(out, v);
            }
        }
        CborValue::Tag(tag, inner) => {
            write_cbor_head(out, 6, *tag);
            encode_cbor_value(out, inner);
        }
        CborValue::Other => out.push(0xf6),
    }
}

fn write_cbor_head(out: &mut Vec<u8>, major: u8, val: u64) {
    let prefix = major << 5;
    match val {
        0..=23 => out.push(prefix | (val as u8)),
        24..=0xff => {
            out.push(prefix | 24);
            out.push(val as u8);
        }
        0x100..=0xffff => {
            out.push(prefix | 25);
            out.extend_from_slice(&(val as u16).to_be_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            out.push(prefix | 26);
            out.extend_from_slice(&(val as u32).to_be_bytes());
        }
        _ => {
            out.push(prefix | 27);
            out.extend_from_slice(&val.to_be_bytes());
        }
    }
}

pub(crate) fn decode_cbor(input: &[u8]) -> Result<CborValue, String> {
    let mut cursor = 0;
    decode_cbor_at(input, &mut cursor)
}

fn decode_cbor_at(input: &[u8], cursor: &mut usize) -> Result<CborValue, String> {
    let initial = *input.get(*cursor).ok_or("unexpected EOF reading CBOR")?;
    *cursor += 1;
    let major = initial >> 5;
    let info = initial & 0x1f;

    if info == 31 {
        return decode_cbor_indefinite(major, input, cursor);
    }

    let len = read_cbor_arg(info, input, cursor)?;
    match major {
        0 => Ok(CborValue::Unsigned(len)),
        1 => Ok(CborValue::Other),
        2 => {
            let bytes = take_bytes(input, cursor, len as usize)?;
            Ok(CborValue::Bytes(bytes.to_vec()))
        }
        3 => {
            let bytes = take_bytes(input, cursor, len as usize)?;
            let text = std::str::from_utf8(bytes).map_err(|_| "invalid UTF-8 in CBOR text")?.to_string();
            Ok(CborValue::Text(text))
        }
        4 => {
            let count = len as usize;
            let mut items = Vec::with_capacity(count.min(256));
            for _ in 0..count {
                items.push(decode_cbor_at(input, cursor)?);
            }
            Ok(CborValue::Array(items))
        }
        5 => {
            let count = len as usize;
            let mut entries = Vec::with_capacity(count.min(256));
            for _ in 0..count {
                let k = decode_cbor_at(input, cursor)?;
                let v = decode_cbor_at(input, cursor)?;
                entries.push((k, v));
            }
            Ok(CborValue::Map(entries))
        }
        6 => {
            let inner = decode_cbor_at(input, cursor)?;
            Ok(CborValue::Tag(len, Box::new(inner)))
        }
        _ => Ok(CborValue::Other),
    }
}

fn decode_cbor_indefinite(major: u8, input: &[u8], cursor: &mut usize) -> Result<CborValue, String> {
    match major {
        2 => {
            let mut joined = Vec::new();
            while *input.get(*cursor).ok_or("EOF in indefinite CBOR bytes")? != 0xff {
                if let CborValue::Bytes(chunk) = decode_cbor_at(input, cursor)? {
                    joined.extend_from_slice(&chunk);
                } else {
                    return Err("invalid chunk in indefinite CBOR bytes".to_string());
                }
            }
            *cursor += 1;
            Ok(CborValue::Bytes(joined))
        }
        4 => {
            let mut items = Vec::new();
            while *input.get(*cursor).ok_or("EOF in indefinite CBOR array")? != 0xff {
                items.push(decode_cbor_at(input, cursor)?);
            }
            *cursor += 1;
            Ok(CborValue::Array(items))
        }
        5 => {
            let mut entries = Vec::new();
            while *input.get(*cursor).ok_or("EOF in indefinite CBOR map")? != 0xff {
                let k = decode_cbor_at(input, cursor)?;
                let v = decode_cbor_at(input, cursor)?;
                entries.push((k, v));
            }
            *cursor += 1;
            Ok(CborValue::Map(entries))
        }
        _ => Err("unsupported indefinite CBOR major type".to_string()),
    }
}

fn read_cbor_arg(info: u8, input: &[u8], cursor: &mut usize) -> Result<u64, String> {
    match info {
        0..=23 => Ok(u64::from(info)),
        24 => Ok(u64::from(take_bytes(input, cursor, 1)?[0])),
        25 => {
            let b = take_bytes(input, cursor, 2)?;
            Ok(u64::from(u16::from_be_bytes([b[0], b[1]])))
        }
        26 => {
            let b = take_bytes(input, cursor, 4)?;
            Ok(u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])))
        }
        27 => {
            let b = take_bytes(input, cursor, 8)?;
            Ok(u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
        }
        _ => Err(format!("unsupported CBOR additional info {info}")),
    }
}

fn take_bytes<'a>(input: &'a [u8], cursor: &mut usize, len: usize) -> Result<&'a [u8], String> {
    let end = cursor.checked_add(len).ok_or("CBOR length overflow")?;
    let slice = input.get(*cursor..end).ok_or("unexpected EOF in CBOR slice")?;
    *cursor = end;
    Ok(slice)
}

pub(crate) fn unwrap_tag(value: &CborValue) -> &CborValue {
    let mut cur = value;
    while let CborValue::Tag(_, inner) = cur {
        cur = inner;
    }
    cur
}

pub(crate) fn map_lookup<'a>(value: &'a CborValue, key: &str) -> Option<&'a CborValue> {
    let CborValue::Map(entries) = unwrap_tag(value) else {
        return None;
    };
    entries.iter().find_map(|(k, v)| match unwrap_tag(k) {
        CborValue::Text(s) if s == key => Some(v),
        _ => None,
    })
}

/// IC Certificate MixedHashTree node tags:
/// 0 = Empty, 1 = Fork(left, right), 2 = Labeled(label, subtree), 3 = Leaf(bytes), 4 = Pruned(hash)
pub(crate) fn tree_lookup<'a>(tree: &'a CborValue, path: &[&[u8]]) -> Option<&'a [u8]> {
    if path.is_empty() {
        return match unwrap_tag(tree) {
            CborValue::Array(items) if matches!(items.first().map(unwrap_tag), Some(CborValue::Unsigned(3))) => match items.get(1).map(unwrap_tag) {
                Some(CborValue::Bytes(leaf)) => Some(leaf.as_slice()),
                _ => None,
            },
            _ => None,
        };
    }

    let CborValue::Array(items) = unwrap_tag(tree) else {
        return None;
    };
    let tag = match items.first().map(unwrap_tag) {
        Some(CborValue::Unsigned(n)) => *n,
        _ => return None,
    };

    match tag {
        1 => {
            let left = items.get(1)?;
            let right = items.get(2)?;
            tree_lookup(left, path).or_else(|| tree_lookup(right, path))
        }
        2 => {
            let label = match items.get(1).map(unwrap_tag) {
                Some(CborValue::Bytes(b)) => b.as_slice(),
                _ => return None,
            };
            if label == path[0] { tree_lookup(items.get(2)?, &path[1..]) } else { None }
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
enum CandidType {
    Nat64,
    Nat,
    Null,
    Record,
    Variant(Vec<(u32, i64)>),
    Opt,
    Vec,
    Unsupported,
}

const HASH_OK: u32 = 0x0000_453c;
const HASH_ERR: u32 = 0x0034_bf45;
const HASH_BAD_FEE: u32 = 0x7fba_e1a1;
const HASH_INSUFFICIENT_FUNDS: u32 = 0xfab6_ce6b;
const HASH_TX_TOO_OLD: u32 = 0x0bac_cf37;
const HASH_TX_CREATED_IN_FUTURE: u32 = 0xf20d_b2cc;
const HASH_TX_DUPLICATE: u32 = 0xaecd_6347;

/// Decode Candid `Result<BlockIndex (nat64), TransferError>` returned by ICP ledger `transfer`.
pub(crate) fn decode_transfer_reply(bytes: &[u8]) -> Result<Result<u64, String>, String> {
    if !bytes.starts_with(b"DIDL") {
        return Err("reply is not valid Candid DIDL".to_string());
    }
    let mut cursor = 4;
    let type_count = read_leb128_u64(bytes, &mut cursor)? as usize;
    let mut types = Vec::with_capacity(type_count);

    for _ in 0..type_count {
        let opcode = read_sleb128_i64(bytes, &mut cursor)?;
        let ty = match opcode {
            -18 => {
                let _inner = read_sleb128_i64(bytes, &mut cursor)?;
                CandidType::Opt
            }
            -19 => {
                let _inner = read_sleb128_i64(bytes, &mut cursor)?;
                CandidType::Vec
            }
            -20 | -21 => {
                let fields_len = read_leb128_u64(bytes, &mut cursor)? as usize;
                let mut fields = Vec::with_capacity(fields_len);
                for _ in 0..fields_len {
                    let hash = read_leb128_u64(bytes, &mut cursor)? as u32;
                    let field_ty = read_sleb128_i64(bytes, &mut cursor)?;
                    fields.push((hash, field_ty));
                }
                if opcode == -20 { CandidType::Record } else { CandidType::Variant(fields) }
            }
            -24..=-22 => {
                // Skip function / service / principal definitions cleanly
                if opcode == -22 {
                    let args_len = read_leb128_u64(bytes, &mut cursor)? as usize;
                    for _ in 0..args_len {
                        let _ = read_sleb128_i64(bytes, &mut cursor)?;
                    }
                    let rets_len = read_leb128_u64(bytes, &mut cursor)? as usize;
                    for _ in 0..rets_len {
                        let _ = read_sleb128_i64(bytes, &mut cursor)?;
                    }
                    let ann_len = read_leb128_u64(bytes, &mut cursor)? as usize;
                    let _ = take_bytes(bytes, &mut cursor, ann_len)?;
                } else if opcode == -23 {
                    let methods_len = read_leb128_u64(bytes, &mut cursor)? as usize;
                    for _ in 0..methods_len {
                        let name_len = read_leb128_u64(bytes, &mut cursor)? as usize;
                        let _ = take_bytes(bytes, &mut cursor, name_len)?;
                        let _ = read_sleb128_i64(bytes, &mut cursor)?;
                    }
                }
                CandidType::Unsupported
            }
            _ => CandidType::Unsupported,
        };
        types.push(ty);
    }

    let arg_count = read_leb128_u64(bytes, &mut cursor)? as usize;
    if arg_count == 0 {
        return Err("Candid reply has zero values".to_string());
    }
    let root_ty = read_sleb128_i64(bytes, &mut cursor)?;
    for _ in 1..arg_count {
        let _ = read_sleb128_i64(bytes, &mut cursor)?;
    }

    let CandidType::Variant(variants) = resolve_candid_type(&types, root_ty)? else {
        return Err("expected Variant Result in Candid reply".to_string());
    };
    let idx = read_leb128_u64(bytes, &mut cursor)? as usize;
    let (tag_hash, inner_ty) = *variants.get(idx).ok_or("variant index out of range")?;

    match tag_hash {
        HASH_OK => {
            let block_height = read_candid_nat64(&types, inner_ty, bytes, &mut cursor)?;
            Ok(Ok(block_height))
        }
        HASH_ERR => {
            let CandidType::Variant(err_variants) = resolve_candid_type(&types, inner_ty)? else {
                return Ok(Err("ICP transfer rejected by ledger".to_string()));
            };
            let err_idx = read_leb128_u64(bytes, &mut cursor)? as usize;
            let err_hash = err_variants.get(err_idx).map(|(h, _)| *h).unwrap_or_default();
            let message = match err_hash {
                HASH_BAD_FEE => "BadFee: fee must be 10000 e8s (0.0001 ICP)",
                HASH_INSUFFICIENT_FUNDS => "InsufficientFunds: account balance is too low",
                HASH_TX_TOO_OLD => "TxTooOld: transaction timestamp is too old",
                HASH_TX_CREATED_IN_FUTURE => "TxCreatedInFuture: transaction timestamp is in the future",
                HASH_TX_DUPLICATE => "TxDuplicate: duplicate transaction",
                _ => "ICP ledger TransferError",
            };
            let _ = BTreeMap::<u32, u64>::new();
            Ok(Err(message.to_string()))
        }
        _ => Err("unexpected top-level variant in ICP transfer reply".to_string()),
    }
}

fn resolve_candid_type(types: &[CandidType], ty: i64) -> Result<CandidType, String> {
    if ty < 0 {
        return Ok(match ty {
            -1 => CandidType::Nat,
            -8 => CandidType::Nat64,
            -15 => CandidType::Null,
            _ => CandidType::Unsupported,
        });
    }
    types.get(ty as usize).cloned().ok_or_else(|| "Candid type index out of bounds".to_string())
}

fn read_candid_nat64(types: &[CandidType], ty: i64, bytes: &[u8], cursor: &mut usize) -> Result<u64, String> {
    match resolve_candid_type(types, ty)? {
        CandidType::Nat64 => {
            let slice = take_bytes(bytes, cursor, 8)?;
            Ok(u64::from_le_bytes([slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7]]))
        }
        CandidType::Nat => read_leb128_u64(bytes, cursor),
        _ => Err("expected nat64 BlockIndex in ICP reply".to_string()),
    }
}

use std::collections::HashMap;

use gem_client::{CONTENT_TYPE, Client, ContentType};
use monero_epee::{Epee, EpeeEntry, EpeeError, HEADER, Type, VERSION};
use monero_wallet::{block::Block, transaction::Transaction};

use super::{BlockData, ScanRpcError, has_ringct_outputs};

impl From<EpeeError> for ScanRpcError {
    fn from(_: EpeeError) -> Self {
        Self::InvalidResponse("invalid bulk block encoding")
    }
}

pub(super) async fn fetch_blocks(client: &impl Client, height: usize, count: usize) -> Result<Vec<BlockData>, ScanRpcError> {
    let body = request_body(height as u64, count as u64);
    let response = client.post_bytes("/get_blocks.bin", &body, HashMap::from([(CONTENT_TYPE.into(), ContentType::ApplicationXBinary.as_str().into())])).await?;
    decode_blocks(&response, height, count)
}

fn request_body(height: u64, count: u64) -> Vec<u8> {
    let mut body = HEADER.to_vec();
    body.extend([VERSION, 3 << 2]);
    for (name, value) in [(b"start_height".as_slice(), height), (b"max_block_count".as_slice(), count)] {
        body.push(name.len() as u8);
        body.extend(name);
        body.push(Type::Uint64 as u8);
        body.extend(value.to_le_bytes());
    }
    body.extend(b"\x09block_ids");
    body.extend([Type::String as u8, 0]);
    body
}

fn decode_blocks(bytes: &[u8], height: usize, count: usize) -> Result<Vec<BlockData>, ScanRpcError> {
    let mut decoder = Epee::new(bytes)?;
    let mut fields = decoder.entry()?.fields()?;
    let mut blocks = None;
    let mut output_indices = None;
    let mut status = None;
    while let Some(field) = fields.next() {
        let (key, value) = field?;
        match key.consume() {
            b"status" if status.is_none() => status = Some(value.to_str()?.consume()),
            b"blocks" if blocks.is_none() => {
                let mut entries = value.iterate()?;
                let mut batch = Vec::new();
                while let Some(entry) = entries.next() {
                    if batch.len() == count {
                        return Err(ScanRpcError::InvalidResponse("too many Monero blocks in batch"));
                    }
                    batch.push(decode_block(entry?, height + batch.len())?);
                }
                blocks = Some(batch);
            }
            b"output_indices" if output_indices.is_none() => output_indices = Some(decode_indices(value, count)?),
            b"status" | b"blocks" | b"output_indices" => return Err(ScanRpcError::InvalidResponse("duplicate Monero bulk block field")),
            _ => {}
        }
    }
    if status != Some(b"OK") {
        return Err(ScanRpcError::BulkRequestRejected);
    }
    let (Some(mut blocks), Some(output_indices)) = (blocks, output_indices) else {
        return Err(ScanRpcError::InvalidResponse("missing Monero bulk block data"));
    };
    if blocks.is_empty() || blocks.len() != output_indices.len() {
        return Err(ScanRpcError::InvalidResponse("incomplete Monero bulk block data"));
    }
    for (block, indices) in blocks.iter_mut().zip(output_indices) {
        if indices.len() != block.transactions.len() + 1 {
            return Err(ScanRpcError::InvalidResponse("incorrect Monero output index count"));
        }
        if let Some(first) = std::iter::once(block.block.miner_transaction()).chain(&block.transactions).position(has_ringct_outputs) {
            block.first_ringct_index = Some(indices[first].ok_or(ScanRpcError::InvalidResponse("missing RingCT index"))?);
        }
    }
    Ok(blocks)
}

fn decode_block<'a>(entry: EpeeEntry<'a, '_, &'a [u8]>, expected_height: usize) -> Result<BlockData, ScanRpcError> {
    let mut fields = entry.fields()?;
    let mut block = None;
    let mut transactions = None;
    while let Some(field) = fields.next() {
        let (key, value) = field?;
        match key.consume() {
            b"block" if block.is_none() => {
                let mut bytes = value.to_str()?.consume();
                let decoded = Block::read(&mut bytes).map_err(|_| ScanRpcError::InvalidResponse("invalid bulk block"))?;
                if !bytes.is_empty() || decoded.number() != expected_height {
                    return Err(ScanRpcError::InvalidResponse("unexpected bulk block"));
                }
                block = Some(decoded);
            }
            b"txs" if transactions.is_none() => {
                let mut entries = value.iterate()?;
                let mut decoded = Vec::new();
                while let Some(entry) = entries.next() {
                    let mut bytes = entry?.to_str()?.consume();
                    decoded.push(Transaction::read(&mut bytes).map_err(|_| ScanRpcError::InvalidResponse("invalid bulk transaction"))?);
                    if !bytes.is_empty() {
                        return Err(ScanRpcError::InvalidResponse("unexpected data after bulk transaction"));
                    }
                }
                transactions = Some(decoded);
            }
            b"block" | b"txs" => return Err(ScanRpcError::InvalidResponse("duplicate Monero bulk transaction field")),
            _ => {}
        }
    }
    Ok(BlockData {
        block: block.ok_or(ScanRpcError::InvalidResponse("missing bulk block"))?,
        transactions: transactions.unwrap_or_default(),
        first_ringct_index: None,
    })
}

fn decode_indices<'a>(entry: EpeeEntry<'a, '_, &'a [u8]>, count: usize) -> Result<Vec<Vec<Option<u64>>>, ScanRpcError> {
    let mut blocks = entry.iterate()?;
    let mut output_indices = Vec::new();
    while let Some(block) = blocks.next() {
        if output_indices.len() == count {
            return Err(ScanRpcError::InvalidResponse("too many Monero output index records"));
        }
        let mut fields = block?.fields()?;
        let mut indices = None;
        while let Some(field) = fields.next() {
            let (key, value) = field?;
            if key.consume() == b"indices" {
                if indices.is_some() {
                    return Err(ScanRpcError::InvalidResponse("duplicate Monero output indices"));
                }
                let mut transactions = value.iterate()?;
                let mut first_indices = Vec::new();
                while let Some(transaction) = transactions.next() {
                    let mut fields = transaction?.fields()?;
                    let mut first_index = None;
                    while let Some(field) = fields.next() {
                        let (key, value) = field?;
                        if key.consume() == b"indices" {
                            let mut transaction_indices = value.iterate()?;
                            first_index = transaction_indices.next().transpose()?.map(EpeeEntry::to_u64).transpose()?;
                        }
                    }
                    first_indices.push(first_index);
                }
                indices = Some(first_indices);
            }
        }
        output_indices.push(indices.ok_or(ScanRpcError::InvalidResponse("missing Monero output indices"))?);
    }
    Ok(output_indices)
}

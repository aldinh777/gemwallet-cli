use std::{
    collections::HashMap,
    num::NonZeroUsize,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use curve25519_dalek::constants::ED25519_BASEPOINT_TABLE;
use monero_wallet::{
    ScanError, Scanner, ViewPair, WalletOutput,
    address::SubaddressIndex,
    block::Block,
    ed25519::{CompressedPoint, Point, Scalar},
    interface::ScannableBlock,
    transaction::{Input, Transaction},
};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::wallet_scalars;

#[derive(Debug, Error)]
pub enum BlockScanError {
    #[error("invalid Monero wallet key")]
    InvalidWalletKey,
    #[error("transactions do not match the Monero block")]
    TransactionMismatch,
    #[error("missing or unexpected Monero output index")]
    InvalidOutputIndex,
    #[error("unsupported Monero protocol version {0}")]
    UnsupportedProtocol(u8),
    #[error(transparent)]
    Scan(#[from] ScanError),
}

pub struct ScannedSpend {
    pub key_image: [u8; 32],
    pub transaction: [u8; 32],
    pub fee: Option<u64>,
}

pub struct ScannedOutput {
    pub fee: Option<u64>,
    pub output: WalletOutput,
    pub key_image: [u8; 32],
}

pub struct ScannedBlock {
    pub height: usize,
    pub hash: [u8; 32],
    pub previous_hash: [u8; 32],
    pub received: Vec<ScannedOutput>,
    pub spent: Vec<ScannedSpend>,
}

#[derive(Clone)]
pub struct BlockScanner {
    scanner: Scanner,
    spend_key: Zeroizing<Scalar>,
}

impl BlockScanner {
    pub fn from_bip32_key(private_key: &[u8; 32], subaddresses: impl IntoIterator<Item = SubaddressIndex>) -> Result<Self, BlockScanError> {
        let (spend_key, view_key) = wallet_scalars(private_key).ok_or(BlockScanError::InvalidWalletKey)?;
        let public_spend_key = (&*spend_key * ED25519_BASEPOINT_TABLE).compress().to_bytes();
        let public_spend_key = CompressedPoint::from(public_spend_key).decompress().ok_or(BlockScanError::InvalidWalletKey)?;
        let view_key = Zeroizing::new(Scalar::read(&mut Zeroizing::new(view_key.to_bytes()).as_slice()).map_err(|_| BlockScanError::InvalidWalletKey)?);
        let spend_key = Zeroizing::new(Scalar::read(&mut Zeroizing::new(spend_key.to_bytes()).as_slice()).map_err(|_| BlockScanError::InvalidWalletKey)?);

        let pair = ViewPair::new(public_spend_key, view_key).map_err(|_| BlockScanError::InvalidWalletKey)?;
        let mut scanner = Scanner::new(pair);
        for index in subaddresses {
            scanner.register_subaddress(index);
        }
        Ok(Self { scanner, spend_key })
    }

    #[cfg(feature = "rpc")]
    pub(crate) fn view_pair(&self) -> Result<ViewPair, BlockScanError> {
        let spend_bytes = Zeroizing::new(<[u8; 32]>::from(*self.spend_key));
        let spend = Zeroizing::new(curve25519_dalek::scalar::Scalar::from_bytes_mod_order(*spend_bytes));
        let public_spend = (&*spend * ED25519_BASEPOINT_TABLE).compress().to_bytes();
        let public_spend = CompressedPoint::from(public_spend).decompress().ok_or(BlockScanError::InvalidWalletKey)?;
        ViewPair::new(public_spend, Zeroizing::new(Scalar::hash(spend_bytes.as_slice()))).map_err(|_| BlockScanError::InvalidWalletKey)
    }

    #[cfg(feature = "rpc")]
    pub(crate) fn sign_transaction(&self, transaction: monero_wallet::send::SignableTransaction) -> Result<Transaction, monero_wallet::send::SendError> {
        transaction.sign(&mut rand_core::OsRng, &self.spend_key)
    }

    pub fn scan(&mut self, block: Block, transactions: Vec<Transaction>, first_ringct_index: Option<u64>) -> Result<ScannedBlock, BlockScanError> {
        if block.header.hardfork_version > 16 {
            return Err(BlockScanError::UnsupportedProtocol(block.header.hardfork_version));
        }
        if block.transactions.len() != transactions.len() || !block.transactions.iter().zip(&transactions).all(|(hash, transaction)| *hash == transaction.hash()) {
            return Err(BlockScanError::TransactionMismatch);
        }
        let has_ringct_outputs = std::iter::once(block.miner_transaction()).chain(&transactions).any(has_ringct_outputs);
        if has_ringct_outputs != first_ringct_index.is_some() {
            return Err(BlockScanError::InvalidOutputIndex);
        }

        let height = block.number();
        let hash = block.hash();
        let previous_hash = block.header.previous;
        let fees = block
            .transactions
            .iter()
            .copied()
            .zip(&transactions)
            .filter_map(|(hash, transaction)| match transaction {
                Transaction::V2 { proofs: Some(proofs), .. } => Some((hash, proofs.base.fee)),
                Transaction::V2 { proofs: None, .. } | Transaction::V1 { .. } => None,
            })
            .collect::<HashMap<_, _>>();
        let miner = block.miner_transaction().hash();
        let spent = block
            .transactions
            .iter()
            .zip(&transactions)
            .flat_map(|(hash, transaction)| {
                transaction.prefix().inputs.iter().filter_map(|input| match input {
                    Input::ToKey { key_image, .. } => Some(ScannedSpend {
                        key_image: key_image.to_bytes(),
                        transaction: *hash,
                        fee: fees.get(hash).copied(),
                    }),
                    Input::Gen(_) => None,
                })
            })
            .collect();
        let received = self
            .scanner
            .scan(ScannableBlock {
                block,
                transactions: transactions.into_iter().map(Into::into).collect(),
                output_index_for_first_ringct_output: first_ringct_index,
            })?
            .ignore_additional_timelock()
            .into_iter()
            .map(|output| {
                let output_secret = Zeroizing::new((*self.spend_key).into() + output.key_offset().into());
                let hashed_key = Point::biased_hash(output.key().compress().to_bytes());
                let key_image = Point::from(std::ops::Mul::mul(&*output_secret, hashed_key.into())).compress().to_bytes();
                let fee = if output.transaction() == miner { Some(0) } else { fees.get(&output.transaction()).copied() };
                ScannedOutput { output, key_image, fee }
            })
            .collect();

        Ok(ScannedBlock {
            height,
            hash,
            previous_hash,
            received,
            spent,
        })
    }

    pub fn scan_batch(&self, blocks: Vec<(Block, Vec<Transaction>, Option<u64>)>) -> Result<Vec<ScannedBlock>, BlockScanError> {
        let count = blocks.len();
        if count == 0 {
            return Ok(Vec::new());
        }
        let workers = thread::available_parallelism().map_or(1, NonZeroUsize::get).min(count);
        if workers <= 1 {
            let mut scanner = self.clone();
            return blocks.into_iter().map(|(block, transactions, first_ringct_index)| scanner.scan(block, transactions, first_ringct_index)).collect();
        }

        let slots = blocks.into_iter().map(|entry| Mutex::new(Some(entry))).collect::<Vec<_>>();
        let next_index = AtomicUsize::new(0);
        let worker_results = thread::scope(|scope| {
            let handles = (0..workers)
                .map(|_| {
                    let mut scanner = self.clone();
                    let slots = &slots;
                    let next_index = &next_index;
                    scope.spawn(move || {
                        let mut scanned = Vec::new();
                        loop {
                            let index = next_index.fetch_add(1, Ordering::Relaxed);
                            if index >= slots.len() {
                                break;
                            }
                            if let Some((block, transactions, first_ringct_index)) = slots[index].lock().unwrap_or_else(PoisonError::into_inner).take() {
                                scanned.push((index, scanner.scan(block, transactions, first_ringct_index)));
                            }
                        }
                        scanned
                    })
                })
                .collect::<Vec<_>>();
            handles.into_iter().flat_map(|handle| handle.join().unwrap_or_default()).collect::<Vec<_>>()
        });

        let mut ordered = (0..count).map(|_| None).collect::<Vec<Option<Result<ScannedBlock, BlockScanError>>>>();
        for (index, result) in worker_results {
            ordered[index] = Some(result);
        }
        ordered.into_iter().map(|entry| entry.unwrap_or(Err(BlockScanError::TransactionMismatch))).collect()
    }
}

pub(crate) fn has_ringct_outputs(transaction: &Transaction) -> bool {
    matches!(transaction, Transaction::V2 { .. }) && !transaction.prefix().outputs.is_empty()
}

#[cfg(test)]
mod tests {
    use curve25519_dalek::scalar::Scalar as DalekScalar;
    use gem_hash::keccak::keccak256;
    use monero_wallet::{
        block::BlockHeader,
        transaction::{Output, Timelock, TransactionPrefix},
    };

    use super::*;
    use crate::{MoneroBalance, ScanState, ScanStateError, WalletTransfer};

    #[test]
    fn test_scan_wallet_output() {
        let private_key = [1; 32];
        let (spend, view) = wallet_scalars(&private_key).unwrap();
        let mut derivation = [0; 33];
        derivation[..32].copy_from_slice(&(&*view * ED25519_BASEPOINT_TABLE).mul_by_cofactor().compress().to_bytes());
        let output_secret = DalekScalar::from_bytes_mod_order(keccak256(&derivation)) + *spend;
        let output_key = (&output_secret * ED25519_BASEPOINT_TABLE).compress().to_bytes();
        let mut extra = vec![1];
        extra.extend_from_slice(&(&DalekScalar::ONE * ED25519_BASEPOINT_TABLE).compress().to_bytes());

        let header = BlockHeader {
            hardfork_version: 16,
            hardfork_signal: 16,
            timestamp: 1,
            previous: [2; 32],
            nonce: 0,
        };
        let miner = Transaction::V2 {
            prefix: TransactionPrefix {
                additional_timelock: Timelock::Block(160),
                inputs: vec![Input::Gen(100)],
                outputs: vec![Output {
                    amount: Some(123),
                    key: output_key.into(),
                    view_tag: None,
                }],
                extra,
            },
            proofs: None,
        };
        let block = Block::new(header, miner, vec![]).unwrap();
        let mut scanner = BlockScanner::from_bip32_key(&private_key, []).unwrap();
        let mut other_scanner = BlockScanner::from_bip32_key(&[2; 32], []).unwrap();

        assert!(matches!(scanner.scan(block.clone(), vec![], None), Err(BlockScanError::InvalidOutputIndex)));
        assert!(other_scanner.scan(block.clone(), vec![], Some(500)).unwrap().received.is_empty());

        let scanned = scanner.scan(block.clone(), vec![], Some(500)).unwrap();
        assert_eq!((scanned.height, scanned.hash, scanned.previous_hash), (100, block.hash(), [2; 32]));
        assert!(scanned.spent.is_empty());
        assert_eq!(scanned.received.len(), 1);
        let received = &scanned.received[0];
        assert_eq!(received.output.transaction(), block.miner_transaction().hash());
        assert_eq!(received.output.commitment().amount, 123);
        assert_eq!(received.output.index_on_blockchain(), 500);
        assert_eq!(received.output.additional_timelock(), Timelock::Block(160));
        assert_eq!(received.output.key().compress().to_bytes(), output_key);
        assert_ne!(received.key_image, [0; 32]);

        let key_image = received.key_image;
        let transaction = received.output.transaction();
        let first_hash = scanned.hash;
        let mut state = ScanState::new(100);
        state.apply_block(scanned).unwrap();
        assert_eq!(state.balance(0).unwrap(), MoneroBalance { total: 123, spendable: 0, frozen: 0 });

        let mut resumed: ScanState = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert_eq!(resumed.next_height().unwrap(), 101);
        let checkpoint = resumed.checkpoints().next_back().unwrap();
        assert_eq!(
            resumed.apply_block(ScannedBlock {
                height: 101,
                hash: [3; 32],
                previous_hash: [4; 32],
                received: vec![],
                spent: vec![]
            }),
            Err(ScanStateError::WrongParent)
        );
        assert_eq!(resumed.next_height().unwrap(), 101);

        let mut previous_hash = first_hash;
        for height in 101..160 {
            let hash = [height as u8; 32];
            resumed
                .apply_block(ScannedBlock {
                    height,
                    hash,
                    previous_hash,
                    received: vec![],
                    spent: vec![],
                })
                .unwrap();
            previous_hash = hash;
        }
        assert_eq!(resumed.balance(0).unwrap(), MoneroBalance { total: 123, spendable: 123, frozen: 0 });

        let spend_transaction = [5; 32];
        resumed
            .apply_block(ScannedBlock {
                height: 160,
                hash: [6; 32],
                previous_hash,
                received: vec![],
                spent: vec![ScannedSpend {
                    key_image,
                    transaction: spend_transaction,
                    fee: Some(7),
                }],
            })
            .unwrap();
        assert_eq!(resumed.balance(0).unwrap(), MoneroBalance { total: 0, spendable: 0, frozen: 0 });
        assert_eq!(
            resumed.history().unwrap(),
            [
                WalletTransfer {
                    height: 160,
                    transaction: spend_transaction,
                    received: 0,
                    spent: 123,
                    fee: Some(7),
                },
                WalletTransfer {
                    height: 100,
                    transaction,
                    received: 123,
                    spent: 0,
                    fee: Some(0),
                },
            ]
        );

        resumed.rewind(checkpoint).unwrap();
        assert_eq!(resumed.next_height().unwrap(), 101);
        assert_eq!(resumed.balance(0).unwrap(), MoneroBalance { total: 123, spendable: 0, frozen: 0 });
        assert_eq!(
            resumed.history().unwrap(),
            [WalletTransfer {
                height: 100,
                transaction,
                received: 123,
                spent: 0,
                fee: Some(0),
            }]
        );
    }

    #[test]
    fn test_scan_batch_parallel_matches_sequential() {
        let private_key = [1; 32];
        let (spend, view) = wallet_scalars(&private_key).unwrap();
        let mut scanner = BlockScanner::from_bip32_key(&private_key, []).unwrap();

        let mut previous = [0; 32];
        let mut batch = Vec::new();
        let mut expected_heights = Vec::new();
        for height in 200..216 {
            let mut derivation = [0; 33];
            derivation[..32].copy_from_slice(&(&*view * ED25519_BASEPOINT_TABLE).mul_by_cofactor().compress().to_bytes());
            let output_secret = DalekScalar::from_bytes_mod_order(keccak256(&derivation)) + *spend;
            let output_key = (&output_secret * ED25519_BASEPOINT_TABLE).compress().to_bytes();
            let mut extra = vec![1];
            extra.extend_from_slice(&(&DalekScalar::ONE * ED25519_BASEPOINT_TABLE).compress().to_bytes());

            let header = BlockHeader {
                hardfork_version: 16,
                hardfork_signal: 16,
                timestamp: height as u64,
                previous,
                nonce: 0,
            };
            let miner = Transaction::V2 {
                prefix: TransactionPrefix {
                    additional_timelock: Timelock::None,
                    inputs: vec![Input::Gen(height)],
                    outputs: vec![Output {
                        amount: Some(100 + height as u64),
                        key: output_key.into(),
                        view_tag: None,
                    }],
                    extra,
                },
                proofs: None,
            };
            let block = Block::new(header, miner, vec![]).unwrap();
            previous = block.hash();
            expected_heights.push(height);
            batch.push((block, vec![], Some(1000 + height as u64)));
        }

        let sequential = batch.iter().cloned().map(|(block, txs, idx)| scanner.scan(block, txs, idx)).collect::<Result<Vec<_>, _>>().unwrap();
        let parallel = scanner.scan_batch(batch).unwrap();

        assert_eq!(parallel.iter().map(|block| block.height).collect::<Vec<_>>(), expected_heights);
        for (seq, par) in sequential.iter().zip(&parallel) {
            assert_eq!(par.height, seq.height);
            assert_eq!(par.hash, seq.hash);
            assert_eq!(par.previous_hash, seq.previous_hash);
            assert_eq!(par.received.len(), seq.received.len());
            assert_eq!(par.received[0].key_image, seq.received[0].key_image);
            assert_eq!(par.received[0].output.commitment().amount, seq.received[0].output.commitment().amount);
        }
    }
}

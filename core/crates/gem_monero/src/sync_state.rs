use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use monero_wallet::transaction::Timelock;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ScannedBlock;

const REORG_WINDOW: usize = 128;
const MINIMUM_OUTPUT_AGE: usize = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ScanCheckpoint {
    pub height: usize,
    pub hash: [u8; 32],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MoneroBalance {
    pub total: u64,
    pub spendable: u64,
    pub frozen: u64,
}

pub struct UnspentOutput {
    pub transaction: [u8; 32],
    pub index: Option<u64>,
    pub amount: u64,
    pub frozen: bool,
    key_image: [u8; 32],
}

#[derive(Debug, Eq, PartialEq)]
pub struct WalletTransfer {
    pub height: usize,
    pub transaction: [u8; 32],
    pub received: u64,
    pub spent: u64,
    pub fee: Option<u64>,
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum ScanStateError {
    #[error("expected Monero block {expected}, got {actual}")]
    UnexpectedHeight { expected: usize, actual: usize },
    #[error("Monero block does not extend the current checkpoint")]
    WrongParent,
    #[error("Monero checkpoint is outside the retained reorg window")]
    UnknownCheckpoint,
    #[error("Monero output changed. Refresh the output list.")]
    OutputChanged,
    #[error("Monero height or amount overflow")]
    Overflow,
}

#[derive(Clone, Serialize, Deserialize)]
struct WalletOutput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fee: Option<u64>,
    height: usize,
    transaction: [u8; 32],
    index: Option<u64>,
    key_image: [u8; 32],
    amount: u64,
    unlock: OutputUnlock,
    spent: Option<OutputSpend>,
}

impl WalletOutput {
    fn is_unlocked(&self, height: usize, chain_time: u64) -> bool {
        height.saturating_sub(self.height) >= MINIMUM_OUTPUT_AGE
            && match self.unlock {
                OutputUnlock::Standard => true,
                OutputUnlock::Block(unlock_height) => height >= unlock_height,
                OutputUnlock::Time(unlock_time) => chain_time >= unlock_time,
            }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum OutputUnlock {
    Standard,
    Block(usize),
    Time(u64),
}

#[derive(Clone, Serialize, Deserialize)]
struct OutputSpend {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fee: Option<u64>,
    height: usize,
    transaction: [u8; 32],
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ScanState {
    restore_height: usize,
    blocks: VecDeque<ScanCheckpoint>,
    outputs: Vec<WalletOutput>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    frozen: BTreeSet<[u8; 32]>,
}

impl ScanState {
    pub fn new(restore_height: usize) -> Self {
        Self {
            restore_height,
            blocks: VecDeque::new(),
            outputs: Vec::new(),
            frozen: BTreeSet::new(),
        }
    }

    pub fn checkpoints(&self) -> impl DoubleEndedIterator<Item = ScanCheckpoint> + '_ {
        self.blocks.iter().copied()
    }

    pub fn next_height(&self) -> Result<usize, ScanStateError> {
        self.blocks.back().map_or(Ok(self.restore_height), |tip| tip.height.checked_add(1).ok_or(ScanStateError::Overflow))
    }

    pub fn unspent_outputs(&self) -> Vec<UnspentOutput> {
        self.outputs
            .iter()
            .filter(|output| output.spent.is_none())
            .map(|output| UnspentOutput {
                transaction: output.transaction,
                index: output.index,
                amount: output.amount,
                frozen: self.frozen.contains(&output.key_image),
                key_image: output.key_image,
            })
            .collect()
    }

    pub fn toggle_frozen(&mut self, selected: &UnspentOutput) -> Result<(), ScanStateError> {
        if self.frozen.contains(&selected.key_image) != selected.frozen || !self.outputs.iter().any(|output| output.key_image == selected.key_image && output.spent.is_none()) {
            return Err(ScanStateError::OutputChanged);
        }
        if selected.frozen {
            self.frozen.remove(&selected.key_image);
        } else {
            self.frozen.insert(selected.key_image);
        }
        Ok(())
    }

    pub fn copy_freezes_from(&mut self, previous: &Self) {
        self.frozen.clone_from(&previous.frozen);
    }

    pub fn activity_counts(&self) -> (usize, usize) {
        (self.outputs.len(), self.outputs.iter().filter(|output| output.spent.is_some()).count())
    }

    pub fn apply_block(&mut self, block: ScannedBlock) -> Result<(), ScanStateError> {
        let expected = self.next_height()?;
        if block.height != expected {
            return Err(ScanStateError::UnexpectedHeight { expected, actual: block.height });
        }
        if self.blocks.back().is_some_and(|tip| tip.hash != block.previous_hash) {
            return Err(ScanStateError::WrongParent);
        }

        for received in block.received {
            if self.outputs.iter().any(|output| output.key_image == received.key_image) {
                continue;
            }
            let unlock = match received.output.additional_timelock() {
                Timelock::None => OutputUnlock::Standard,
                Timelock::Block(height) => OutputUnlock::Block(height),
                Timelock::Time(time) => OutputUnlock::Time(time),
            };
            self.outputs.push(WalletOutput {
                height: block.height,
                transaction: received.output.transaction(),
                fee: received.fee,
                index: Some(received.output.index_in_transaction()),
                key_image: received.key_image,
                amount: received.output.commitment().amount,
                unlock,
                spent: None,
            });
        }

        if !block.spent.is_empty() && self.outputs.iter().any(|output| output.spent.is_none()) {
            let spent = block.spent.into_iter().map(|spend| (spend.key_image, spend)).collect::<HashMap<_, _>>();
            for output in self.outputs.iter_mut().filter(|output| output.spent.is_none()) {
                if let Some(spend) = spent.get(&output.key_image) {
                    output.spent = Some(OutputSpend {
                        height: block.height,
                        transaction: spend.transaction,
                        fee: spend.fee,
                    });
                }
            }
        }

        self.blocks.push_back(ScanCheckpoint { height: block.height, hash: block.hash });
        if self.blocks.len() > REORG_WINDOW {
            self.blocks.pop_front();
        }
        Ok(())
    }

    pub fn rewind(&mut self, checkpoint: ScanCheckpoint) -> Result<(), ScanStateError> {
        let index = self.blocks.iter().position(|entry| *entry == checkpoint).ok_or(ScanStateError::UnknownCheckpoint)?;
        self.blocks.truncate(index + 1);
        self.outputs.retain(|output| output.height <= checkpoint.height);
        for output in &mut self.outputs {
            if output.spent.as_ref().is_some_and(|spent| spent.height > checkpoint.height) {
                output.spent = None;
            }
        }
        Ok(())
    }

    #[cfg(feature = "rpc")]
    pub(crate) fn spendable_outputs(&self, chain_time: u64) -> Result<Vec<(usize, [u8; 32], u64)>, ScanStateError> {
        let height = self.next_height()?;
        let mut outputs: Vec<_> = self
            .outputs
            .iter()
            .filter(|output| output.spent.is_none() && !self.frozen.contains(&output.key_image) && output.is_unlocked(height, chain_time))
            .map(|output| (output.height, output.key_image, output.amount))
            .collect();
        outputs.sort_by_key(|(_, _, amount)| std::cmp::Reverse(*amount));
        Ok(outputs)
    }

    #[cfg(feature = "rpc")]
    pub fn transaction_is_settled(&self, hash: [u8; 32]) -> bool {
        let Ok(next_height) = self.next_height() else { return false };
        self.outputs.iter().any(|output| {
            (output.transaction == hash && next_height.saturating_sub(output.height) >= MINIMUM_OUTPUT_AGE)
                || output.spent.as_ref().is_some_and(|spend| spend.transaction == hash && next_height.saturating_sub(spend.height) >= MINIMUM_OUTPUT_AGE)
        })
    }

    #[cfg(feature = "rpc")]
    pub(crate) fn can_spend(&self, key_image: [u8; 32]) -> bool {
        !self.frozen.contains(&key_image) && self.outputs.iter().any(|output| output.key_image == key_image && output.spent.is_none())
    }

    pub fn balance(&self, chain_time: u64) -> Result<MoneroBalance, ScanStateError> {
        let height = self.next_height()?;
        let mut balance = MoneroBalance { total: 0, spendable: 0, frozen: 0 };
        for output in self.outputs.iter().filter(|output| output.spent.is_none()) {
            balance.total = balance.total.checked_add(output.amount).ok_or(ScanStateError::Overflow)?;
            if self.frozen.contains(&output.key_image) {
                balance.frozen = balance.frozen.checked_add(output.amount).ok_or(ScanStateError::Overflow)?;
            } else if output.is_unlocked(height, chain_time) {
                balance.spendable = balance.spendable.checked_add(output.amount).ok_or(ScanStateError::Overflow)?;
            }
        }
        Ok(balance)
    }

    pub fn history(&self) -> Result<Vec<WalletTransfer>, ScanStateError> {
        let mut history = BTreeMap::new();
        for output in &self.outputs {
            let received = history.entry((output.height, output.transaction)).or_insert_with(|| WalletTransfer {
                height: output.height,
                transaction: output.transaction,
                fee: output.fee,
                received: 0,
                spent: 0,
            });
            received.received = received.received.checked_add(output.amount).ok_or(ScanStateError::Overflow)?;
            if let Some(spend) = &output.spent {
                let transfer = history.entry((spend.height, spend.transaction)).or_insert_with(|| WalletTransfer {
                    height: spend.height,
                    transaction: spend.transaction,
                    fee: spend.fee,
                    received: 0,
                    spent: 0,
                });
                transfer.spent = transfer.spent.checked_add(output.amount).ok_or(ScanStateError::Overflow)?;
            }
        }
        Ok(history.into_values().rev().collect())
    }
}

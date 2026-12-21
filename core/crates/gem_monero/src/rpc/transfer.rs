pub use crate::validate_recipient;
use primitives::{TransactionUtxoInput, UtxoPlan};
use std::{
    collections::HashMap,
    ops::{Bound, RangeBounds},
};

use gem_client::{Client, ClientExt};
use gem_encoding::{decode_hex, encode_hex};
use gem_jsonrpc::types::JsonRpcRequest;
use monero_wallet::{
    OutputWithDecoys,
    ed25519::{CompressedPoint, Point},
    interface::{EvaluateUnlocked, FeeRate, InterfaceError, ProvidesBlockchainMeta, ProvidesUnvalidatedDecoys, TransactionsError},
    ringct::RctType,
    send::{Change, SendError, SignableTransaction},
    transaction::{Input, Transaction},
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;
use zeroize::Zeroizing;

use super::{ScanRpcError, block_header, checkpoint_hash, mainnet_height, request, scan_block_at_height};
use crate::{BlockScanner, ScanCheckpoint, ScanState, ScanStateError, ScannedOutput};

const RING_SIZE: u8 = 16;

#[derive(Debug, Error)]
pub enum TransferError {
    #[error("Enter a valid Monero mainnet address")]
    Recipient,
    #[error("Enter a positive XMR amount")]
    Amount,
    #[error("Monero must be synchronized with the configured node before sending")]
    Unsynchronized,
    #[error("Unlocked XMR is insufficient for the amount and fee")]
    Insufficient,
    #[error("A scanned output could not be verified")]
    Output,
    #[error("Monero returned an invalid fee estimate")]
    Fee,
    #[error("Could not obtain secure randomness")]
    Random,
    #[error(transparent)]
    Rpc(#[from] ScanRpcError),
    #[error(transparent)]
    State(#[from] ScanStateError),
    #[error(transparent)]
    Interface(#[from] InterfaceError),
    #[error(transparent)]
    Decoys(#[from] TransactionsError),
    #[error(transparent)]
    Sign(#[from] SendError),
}

pub struct PreparedTransfer {
    transaction: SignableTransaction,
    plan: UtxoPlan,
    amount: u64,
    checkpoint: ScanCheckpoint,
    key_images: Vec<[u8; 32]>,
}

impl std::fmt::Debug for PreparedTransfer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("PreparedTransfer").finish_non_exhaustive()
    }
}

impl PreparedTransfer {
    pub fn plan(&self) -> &UtxoPlan {
        &self.plan
    }

    pub fn recipient(&self) -> &str {
        &self.plan.outputs[0].address
    }

    pub fn amount(&self) -> u64 {
        self.amount
    }

    pub fn fee(&self) -> u64 {
        self.plan.fee
    }

    pub fn sign(self, scanner: &BlockScanner, scan: &ScanState) -> Result<SignedTransfer, TransferError> {
        if !scan.checkpoints().any(|checkpoint| checkpoint == self.checkpoint) || !self.key_images.iter().all(|image| scan.can_spend(*image)) {
            return Err(TransferError::Unsynchronized);
        }
        let transaction = scanner.sign_transaction(self.transaction)?;
        if !matches!(&transaction, Transaction::V2 { proofs: Some(proofs), .. } if proofs.base.fee == self.plan.fee) {
            return Err(TransferError::Fee);
        }
        Ok(SignedTransfer {
            hash: transaction.hash(),
            hex: encode_hex(transaction.serialize()),
        })
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct SignedTransfer {
    pub hash: [u8; 32],
    pub hex: String,
}

impl SignedTransfer {
    fn transaction(&self) -> Result<Transaction, ScanRpcError> {
        let bytes = decode_hex(&self.hex).map_err(|_| ScanRpcError::InvalidResponse("invalid pending transaction"))?;
        let mut bytes = bytes.as_slice();
        let transaction = Transaction::read(&mut bytes).map_err(|_| ScanRpcError::InvalidResponse("invalid pending transaction"))?;
        if !bytes.is_empty() || transaction.hash() != self.hash {
            return Err(ScanRpcError::InvalidResponse("pending transaction hash mismatch"));
        }
        Ok(transaction)
    }

    pub fn spends_unspent_outputs(&self, scan: &ScanState) -> Result<bool, ScanRpcError> {
        let transaction = self.transaction()?;
        Ok(transaction.prefix().inputs.iter().all(|input| match input {
            Input::ToKey { key_image, .. } => scan.can_spend(key_image.to_bytes()),
            Input::Gen(_) => false,
        }))
    }
}

impl std::fmt::Debug for SignedTransfer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SignedTransfer").finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub enum TransferAmount {
    Batch(Vec<TransactionUtxoInput>),
    Exact(u64),
    Max,
}

pub async fn prepare_transfer(client: &impl Client, mut scanner: BlockScanner, scan: &ScanState, recipient: String, amount: TransferAmount) -> Result<PreparedTransfer, TransferError> {
    let address = crate::parse_recipient(&recipient).ok_or(TransferError::Recipient)?;
    let is_max = matches!(amount, TransferAmount::Max);
    let mut destinations = Vec::new();
    let mut payments = Vec::new();
    let minimum = match amount {
        TransferAmount::Exact(0) => return Err(TransferError::Amount),
        TransferAmount::Exact(amount) => amount,
        TransferAmount::Max => 1,
        TransferAmount::Batch(batch) => {
            if batch.len() < 2 || batch[0].address != recipient {
                return Err(TransferError::Recipient);
            }
            let mut total = 0u64;
            for payment in &batch {
                let value = u64::try_from(&payment.value).ok().filter(|v| *v > 0).ok_or(TransferError::Amount)?;
                total = total.checked_add(value).ok_or(TransferError::Amount)?;
                destinations.push((crate::parse_recipient(&payment.address).ok_or(TransferError::Recipient)?, value));
            }
            payments = batch;
            total
        }
    };
    let height = mainnet_height(client).await?;
    let checkpoint = scan.checkpoints().next_back().ok_or(TransferError::Unsynchronized)?;
    if scan.next_height()? != height || checkpoint_hash(client, checkpoint.height).await? != checkpoint.hash {
        return Err(TransferError::Unsynchronized);
    }
    let chain_time = block_header(client, height - 1).await?.timestamp;
    let outputs = scan.spendable_outputs(chain_time)?;
    if outputs.iter().map(|(_, _, value)| u128::from(*value)).sum::<u128>() <= u128::from(minimum) {
        return Err(TransferError::Insufficient);
    }

    let fee_rate = fee_rate(client).await?;
    let node = DecoyNode {
        client,
        tip: height - 1,
        distribution: fetch_distribution(client, height - 1).await?,
    };
    let change = scanner.view_pair().map_err(ScanRpcError::from)?;
    let mut outgoing_key = Zeroizing::new([0; 32]);
    OsRng.try_fill_bytes(outgoing_key.as_mut()).map_err(|_| TransferError::Random)?;

    let build = |inputs, amount| {
        SignableTransaction::new(
            RctType::ClsagBulletproofPlus,
            outgoing_key.clone(),
            inputs,
            if destinations.is_empty() { vec![(address, amount)] } else { destinations.clone() },
            Change::new(change.clone(), None),
            Vec::new(),
            fee_rate,
        )
    };
    let sender = change.legacy_address(monero_wallet::address::Network::Mainnet).to_string();
    let balance = scan.balance(chain_time)?.spendable;
    let finish = |transaction: SignableTransaction, amount: u64, inputs: Vec<(String, u64)>, key_images| {
        let fee = transaction.necessary_fee();
        let change = inputs
            .iter()
            .try_fold(0u64, |total, (_, value)| total.checked_add(*value))
            .and_then(|sum| sum.checked_sub(amount))
            .and_then(|remaining| remaining.checked_sub(fee))
            .ok_or(TransferError::Fee)?;
        if payments.is_empty() {
            payments.push(TransactionUtxoInput::new(recipient, amount.into()));
        }
        let plan = UtxoPlan {
            sender,
            balance,
            inputs,
            outputs: payments,
            change,
            fee,
        };
        Ok(PreparedTransfer {
            transaction,
            amount,
            plan,
            checkpoint,
            key_images,
        })
    };
    let mut selected = Vec::new();
    let mut inputs = Vec::new();
    let mut key_images = Vec::new();
    let mut input_amount = 0u128;
    let mut scanned_blocks: HashMap<usize, Vec<ScannedOutput>> = HashMap::new();
    for (block_height, key_image, value) in outputs {
        let received = match scanned_blocks.entry(block_height) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => entry.insert(scan_block_at_height(client, &mut scanner, block_height).await?.received),
        };
        let index = received.iter().position(|scanned| scanned.key_image == key_image && scanned.output.commitment().amount == value).ok_or(TransferError::Output)?;
        let output = received.swap_remove(index);
        selected.push((format!("{}:{}", encode_hex(output.output.transaction()), output.output.index_in_transaction()), value));
        inputs.push(OutputWithDecoys::new(&mut OsRng, &node, RING_SIZE, node.tip, output.output).await?);
        key_images.push(key_image);
        input_amount += u128::from(value);
        if is_max {
            continue;
        }
        let amount = minimum;
        if input_amount <= u128::from(amount) {
            continue;
        }
        match build(inputs.clone(), amount) {
            Ok(transaction) => return finish(transaction, amount, selected, key_images),
            Err(SendError::NotEnoughFunds { .. }) => {}
            Err(error) => return Err(error.into()),
        }
    }
    if is_max {
        let estimate = match build(inputs.clone(), minimum) {
            Ok(estimate) => estimate,
            Err(SendError::NotEnoughFunds { .. }) => return Err(TransferError::Insufficient),
            Err(error) => return Err(error.into()),
        };
        let fee = estimate.necessary_fee();
        let amount = input_amount
            .checked_sub(u128::from(fee))
            .and_then(|amount| u64::try_from(amount).ok())
            .filter(|amount| *amount > 0)
            .ok_or(TransferError::Insufficient)?;
        let transaction = build(inputs, amount)?;
        if transaction.necessary_fee() != fee {
            return Err(TransferError::Fee);
        }
        return finish(transaction, amount, selected, key_images);
    }
    Err(TransferError::Insufficient)
}

#[derive(Deserialize)]
struct FeeEstimate {
    status: String,
    fee: u64,
    quantization_mask: u64,
}

async fn fee_rate(client: &impl Client) -> Result<FeeRate, TransferError> {
    let result: FeeEstimate = request(client, JsonRpcRequest::new(1, "get_fee_estimate", json!({"grace_blocks": 0}))).await?;
    if result.status != "OK" {
        return Err(TransferError::Fee);
    }
    FeeRate::new(result.fee, result.quantization_mask).ok_or(TransferError::Fee)
}

struct DecoyNode<'a, C> {
    client: &'a C,
    tip: usize,
    distribution: Vec<u64>,
}

impl<C: Client> ProvidesBlockchainMeta for DecoyNode<'_, C> {
    async fn latest_block_number(&self) -> Result<usize, InterfaceError> {
        Ok(self.tip)
    }
}

#[derive(Deserialize)]
struct OutputDistribution {
    status: String,
    distributions: Vec<Distribution>,
}

#[derive(Deserialize)]
struct Distribution {
    amount: u64,
    start_height: usize,
    distribution: Vec<u64>,
}

#[derive(Deserialize)]
struct Outputs {
    status: String,
    outs: Vec<Output>,
}

#[derive(Deserialize)]
struct Output {
    key: String,
    mask: String,
    unlocked: bool,
    height: usize,
}

fn invalid_node(message: &str) -> InterfaceError {
    InterfaceError::InvalidInterface(message.into())
}

fn decode_point(value: &str) -> Result<Point, InterfaceError> {
    let bytes = decode_hex(value).map_err(|_| invalid_node("invalid Monero output key"))?;
    let bytes: [u8; 32] = bytes.try_into().map_err(|_| invalid_node("invalid Monero output key length"))?;
    CompressedPoint::from(bytes).decompress().ok_or_else(|| invalid_node("invalid Monero output point"))
}

async fn fetch_distribution(client: &impl Client, tip: usize) -> Result<Vec<u64>, InterfaceError> {
    let mut response: OutputDistribution = request(
        client,
        JsonRpcRequest::new(
            1,
            "get_output_distribution",
            json!({
                "amounts": [0], "from_height": 0, "to_height": tip, "cumulative": true, "binary": false, "compress": false,
            }),
        ),
    )
    .await
    .map_err(|error| InterfaceError::InterfaceError(error.to_string()))?;
    if response.status != "OK" || response.distributions.len() != 1 {
        return Err(invalid_node("Monero output distribution unavailable"));
    }
    let distribution = response.distributions.remove(0);
    if distribution.amount != 0 || distribution.start_height.checked_add(distribution.distribution.len()) != tip.checked_add(1) {
        return Err(invalid_node("invalid Monero output distribution range"));
    }
    Ok(distribution.distribution)
}

impl<C: Client> ProvidesUnvalidatedDecoys for DecoyNode<'_, C> {
    async fn ringct_output_distribution(&self, range: impl Send + RangeBounds<usize>) -> Result<Vec<u64>, InterfaceError> {
        let (Bound::Unbounded, Bound::Included(&tip)) = (range.start_bound(), range.end_bound()) else {
            return Err(invalid_node("unexpected Monero distribution range"));
        };
        if tip != self.tip {
            return Err(invalid_node("Monero distribution tip changed"));
        }
        Ok(self.distribution.clone())
    }

    async fn unlocked_ringct_outputs(&self, indexes: &[u64], evaluate: EvaluateUnlocked) -> Result<Vec<Option<[Point; 2]>>, TransactionsError> {
        if !matches!(evaluate, EvaluateUnlocked::Normal) {
            return Err(invalid_node("unexpected Monero decoy timelock evaluation").into());
        }
        let outputs: Vec<_> = indexes.iter().map(|index| json!({"amount": 0, "index": index})).collect();
        let response: Outputs = self
            .client
            .post("/get_outs", &json!({"outputs": outputs, "get_txid": false}))
            .await
            .map_err(|error| InterfaceError::InterfaceError(error.to_string()))?;
        if response.status != "OK" || response.outs.len() != indexes.len() {
            return Err(invalid_node("Monero outputs unavailable").into());
        }
        response
            .outs
            .into_iter()
            .map(|output| {
                if output.height > self.tip {
                    return Err(invalid_node("Monero output above the scan tip").into());
                }
                if output.unlocked { Ok(Some([decode_point(&output.key)?, decode_point(&output.mask)?])) } else { Ok(None) }
            })
            .collect()
    }
}

#[derive(Deserialize)]
struct BroadcastResponse {
    status: String,
    #[serde(default)]
    not_relayed: bool,
}

pub async fn broadcast(client: &impl Client, signed: &SignedTransfer) -> Result<(), ScanRpcError> {
    signed.transaction()?;
    mainnet_height(client).await?;
    let result: BroadcastResponse = client
        .post("/send_raw_transaction", &json!({"tx_as_hex": signed.hex, "do_not_relay": false}))
        .await
        .map_err(|_| ScanRpcError::InvalidResponse("broadcast response unavailable"))?;
    if result.status != "OK" || result.not_relayed {
        return Err(ScanRpcError::InvalidResponse("transaction was not relayed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use curve25519_dalek::{constants::ED25519_BASEPOINT_TABLE, scalar::Scalar as DalekScalar};
    use gem_client::testkit::MockClient;
    use monero_wallet::{
        block::{Block, BlockHeader},
        ed25519::{Commitment, Scalar},
        transaction::{Input, Output, Timelock, TransactionPrefix},
    };

    use super::*;
    use monero_wallet::address::Network;

    #[tokio::test]
    async fn prepares_signs_and_relays_the_same_monero_transfer() {
        let mut scanner = BlockScanner::from_bip32_key(&[7; 32], []).unwrap();
        let tx_public = (&DalekScalar::ONE * ED25519_BASEPOINT_TABLE).compress().to_bytes();
        let mut derivation = scanner.view_pair().unwrap().view().into().mul_by_cofactor().compress().to_bytes().to_vec();
        derivation.push(0);
        let offset = Scalar::hash(derivation);
        let spend = DalekScalar::from_bytes_mod_order([7; 32]);
        let offset = DalekScalar::from_bytes_mod_order(<[u8; 32]>::from(offset));
        let output_scalar = Zeroizing::new(spend + offset);
        let real_key = (&*output_scalar * ED25519_BASEPOINT_TABLE).compress().to_bytes();
        let funded_amount = 2_000_000_000_000u64;
        let miner = Transaction::V2 {
            prefix: TransactionPrefix {
                additional_timelock: Timelock::None,
                inputs: vec![Input::Gen(100)],
                outputs: vec![Output {
                    amount: Some(funded_amount),
                    key: real_key.into(),
                    view_tag: None,
                }],
                extra: [&[1][..], &tx_public].concat(),
            },
            proofs: None,
        };
        let block = Block::new(
            BlockHeader {
                hardfork_version: 16,
                hardfork_signal: 16,
                timestamp: 1_700_000_000,
                previous: [0; 32],
                nonce: 0,
            },
            miner,
            vec![],
        )
        .unwrap();
        let miner_hash = encode_hex(block.miner_transaction().hash());
        let mut block_bytes = Vec::new();
        block.write(&mut block_bytes).unwrap();
        let block_hex = encode_hex(block_bytes);
        let mut commitment = Commitment::zero();
        commitment.amount = funded_amount;
        let real_commitment = commitment.commit().compress();
        let real_mask = encode_hex(real_commitment.to_bytes());
        let mut scan = ScanState::new(100);
        let scanned = scanner.scan(block, vec![], Some(9_999)).unwrap();
        assert_eq!(scanned.received.len(), 1);
        let mut previous_hash = scanned.hash;
        scan.apply_block(scanned).unwrap();
        for height in 101..=120 {
            let hash = [height as u8; 32];
            scan.apply_block(crate::ScannedBlock {
                height,
                hash,
                previous_hash,
                received: vec![],
                spent: vec![],
            })
            .unwrap();
            previous_hash = hash;
        }
        let checkpoint_hash = encode_hex(previous_hash);
        let client = MockClient::new().with_post(move |path, body| {
            let body: serde_json::Value = serde_json::from_slice(body).unwrap();
            let response = match path {
                "/json_rpc" => {
                    let result = match body["method"].as_str().unwrap() {
                        "get_info" => json!({"mainnet": true, "height": 121, "status": "OK"}),
                        "get_block_header_by_height" => json!({"block_header": {"height": 120, "hash": checkpoint_hash, "timestamp": 1700000100}, "status": "OK"}),
                        "get_block" => {
                            assert_eq!(body["params"]["height"], 100);
                            json!({"blob": block_hex, "status": "OK"})
                        }
                        "get_fee_estimate" => json!({"fee": 20000, "quantization_mask": 10000, "status": "OK"}),
                        "get_output_distribution" => json!({"distributions": [{"amount": 0, "start_height": 0, "distribution": (1u64..=121).map(|i| i * 100).collect::<Vec<_>>()}], "status": "OK"}),
                        method => panic!("unexpected method {method}"),
                    };
                    json!({"jsonrpc": "2.0", "id": 1, "result": result})
                }
                "/get_transactions" => {
                    assert_eq!(body["txs_hashes"], json!([miner_hash]));
                    json!({"txs": [{"tx_hash": miner_hash, "as_hex": "", "block_height": 100, "in_pool": false, "output_indices": [9999]}], "status": "OK"})
                }
                "/get_outs" => {
                    let outs: Vec<_> = body["outputs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|output| {
                            let index = output["index"].as_u64().unwrap();
                            if index == 9_999 {
                                json!({"key": encode_hex(real_key), "mask": real_mask, "height": 100, "unlocked": true})
                            } else {
                                let point = (&DalekScalar::from(index + 1) * ED25519_BASEPOINT_TABLE).compress().to_bytes();
                                json!({"key": encode_hex(point), "mask": encode_hex(point), "height": 80, "unlocked": true})
                            }
                        })
                        .collect();
                    json!({"outs": outs, "status": "OK"})
                }
                "/send_raw_transaction" => {
                    let payload = decode_hex(body["tx_as_hex"].as_str().unwrap()).unwrap();
                    let transaction: Transaction = Transaction::read(&mut payload.as_slice()).unwrap();
                    assert!(matches!(transaction, Transaction::V2 { proofs: Some(_), .. }));
                    json!({"status": "OK", "not_relayed": false})
                }
                _ => panic!("unexpected request {path}"),
            };
            Ok(serde_json::to_vec(&response).unwrap())
        });
        let recipient = BlockScanner::from_bip32_key(&[9; 32], []).unwrap();
        assert!(!validate_recipient(&recipient.view_pair().unwrap().legacy_address(Network::Testnet).to_string()));
        let destination = recipient.view_pair().unwrap().legacy_address(Network::Mainnet).to_string();
        let amount = 1_000_000_000_000;
        let payments = vec![
            TransactionUtxoInput::new(destination.clone(), 400_000_000_000u64.into()),
            TransactionUtxoInput::new(scanner.view_pair().unwrap().legacy_address(Network::Mainnet).to_string(), 600_000_000_000u64.into()),
        ];
        let batch = prepare_transfer(&client, scanner.clone(), &scan, destination.clone(), TransferAmount::Batch(payments.clone())).await.unwrap();
        assert_eq!(batch.plan().outputs, payments);
        assert_eq!(batch.plan().balance, funded_amount);
        assert_eq!(batch.plan().inputs.len(), 1);
        assert_eq!(batch.plan().inputs[0].1, funded_amount);
        assert_eq!(batch.plan().change + batch.fee() + batch.amount(), funded_amount);
        assert_eq!(batch.amount(), amount);
        assert_eq!(batch.sign(&scanner, &scan).unwrap().transaction().unwrap().prefix().outputs.len(), 3);
        let prepared = prepare_transfer(&client, scanner.clone(), &scan, destination.clone(), TransferAmount::Exact(amount)).await.unwrap();
        assert_eq!(prepared.recipient(), destination);
        assert_eq!(prepared.amount(), amount);
        assert!(prepared.fee() > 0);
        let fee = prepared.fee();
        let signed = prepared.sign(&scanner, &scan).unwrap();
        assert!(signed.spends_unspent_outputs(&scan).unwrap());
        assert!(!signed.spends_unspent_outputs(&ScanState::new(100)).unwrap());
        broadcast(&client, &signed).await.unwrap();
        let mut mismatched = signed.clone();
        mismatched.hash[0] ^= 1;
        assert!(matches!(broadcast(&MockClient::new(), &mismatched).await, Err(ScanRpcError::InvalidResponse("pending transaction hash mismatch"))));
        let bytes = decode_hex(&signed.hex).unwrap();
        let transaction: Transaction = Transaction::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(transaction.hash(), signed.hash);
        assert!(matches!(&transaction, Transaction::V2 { proofs: Some(proofs), .. } if proofs.base.fee == fee));

        let Transaction::V2 { proofs: Some(proofs), .. } = &transaction else { panic!("expected RingCT proofs") };
        let monero_wallet::ringct::RctPrunable::Clsag { clsags, pseudo_outs, .. } = &proofs.prunable else {
            panic!("expected CLSAG proof")
        };
        let [Input::ToKey { key_offsets, key_image, .. }] = transaction.prefix().inputs.as_slice() else {
            panic!("expected a single RingCT input")
        };
        assert_eq!(key_offsets.len(), usize::from(RING_SIZE));
        let ring = key_offsets
            .iter()
            .scan(0u64, |index, offset| {
                *index += offset;
                if *index == 9_999 {
                    Some([real_key.into(), real_commitment])
                } else {
                    let point = (&DalekScalar::from(*index + 1) * ED25519_BASEPOINT_TABLE).compress().to_bytes();
                    Some([point.into(), point.into()])
                }
            })
            .collect();
        clsags[0].verify(ring, key_image, &pseudo_outs[0], &transaction.signature_hash().unwrap()).unwrap();

        let mut frozen = scan.clone();
        frozen.toggle_frozen(&scan.unspent_outputs()[0]).unwrap();
        assert_eq!(frozen.balance(0).unwrap().frozen, funded_amount);
        assert_eq!(frozen.balance(0).unwrap().spendable, 0);
        assert!(!signed.spends_unspent_outputs(&frozen).unwrap());
        assert!(matches!(prepare_transfer(&client, scanner.clone(), &frozen, destination.clone(), TransferAmount::Max).await, Err(TransferError::Insufficient)));
        let stale = prepare_transfer(&client, scanner.clone(), &scan, destination.clone(), TransferAmount::Max).await.unwrap();
        assert!(matches!(stale.sign(&scanner, &frozen), Err(TransferError::Unsynchronized)));
        frozen.toggle_frozen(&frozen.unspent_outputs()[0]).unwrap();
        let max = prepare_transfer(&client, scanner.clone(), &frozen, destination, TransferAmount::Max).await.unwrap();
        assert_eq!(max.amount() + max.fee(), funded_amount);
        assert_eq!(max.plan().change, 0);
        max.sign(&scanner, &scan).unwrap();

        let receiving_block = Block::new(
            BlockHeader {
                hardfork_version: 16,
                hardfork_signal: 16,
                timestamp: 1_700_000_120,
                previous: previous_hash,
                nonce: 0,
            },
            Transaction::V2 {
                prefix: TransactionPrefix {
                    additional_timelock: Timelock::None,
                    inputs: vec![Input::Gen(121)],
                    outputs: vec![],
                    extra: vec![],
                },
                proofs: None,
            },
            vec![transaction.hash()],
        )
        .unwrap();
        let received = recipient.clone().scan(receiving_block.clone(), vec![transaction.clone()], Some(12_100)).unwrap();
        assert_eq!(received.received[0].output.commitment().amount, amount);
        let change = scanner.scan(receiving_block, vec![transaction], Some(12_100)).unwrap();
        assert_eq!(change.received[0].output.commitment().amount, funded_amount - amount - fee);
    }
}

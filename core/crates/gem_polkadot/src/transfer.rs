use num_traits::ToPrimitive;
use primitives::{
    Chain, SignerError, TransactionInputType, TransactionLoadInput, TransactionLoadMetadata,
    hex::{self, decode_hex_array},
};
#[cfg(any(test, feature = "rpc"))]
use signer::Ed25519KeyPair;

use crate::address::PolkadotAddress;

const BALANCES_MODULE_INDEX: u8 = 0x0a;
const TRANSFER_ALLOW_DEATH_METHOD_INDEX: u8 = 0x00;
const SIGNATURE_TYPE_ED25519: u8 = 0x00;
const SIGNATURE_TYPE_SR25519: u8 = 0x01;
const EXTRINSIC_VERSION_SIGNED: u8 = 0x84;
const MULTI_ADDRESS_ID: u8 = 0x00;
const CHARGE_ASSET_TRANSACTION_PAYMENT_NONE: u8 = 0x00;
const CHECK_METADATA_MIN_SPEC_VERSION: u32 = 1_002_005;
const MULTI_ADDRESS_MIN_SPEC_VERSION: u32 = 28;
const MORTAL_ERA_MIN_PERIOD: u64 = 4;
const MORTAL_ERA_MAX_PERIOD: u64 = 1 << 16;
const MAX_UNHASHED_PAYLOAD_SIZE: usize = 256;
const FINNEY_GENESIS_HASH: &str = "0x2f0555cc76fc2840a25a6ea3b9637146806f1f44b090c175ffde2a7e5ab36c03";
const POLKADOT_HUB_GENESIS: &str = "0x68d56f15f85d3136970ec16946040bc1752654e906147f7e43e9d539d7c3de2f";
const KUSAMA_HUB_GENESIS: &str = "0x48239ef607d7928874027a43a67689209727dfb3d3dc5e5b03a39bdc2eda771a";
const FINNEY_TRANSACTION_VERSION: u64 = 3;
const BITTENSOR_BALANCES_MODULE_INDEX: u8 = 5;
const TRANSFER_KEEP_ALIVE_METHOD_INDEX: u8 = 3;

#[cfg(feature = "rpc")]
pub(crate) fn fee_estimation_transaction(input: &TransactionLoadInput) -> Result<String, SignerError> {
    let chain = input.input_type.get_asset().chain();
    if chain == Chain::Bittensor || input.input_type.get_generic_data().is_ok() {
        let sender = PolkadotAddress::parse_for_chain(&input.sender_address, chain)?;
        let transaction = NativeTransferTransaction::from_input(input, *sender.account_id(), true)?;
        return Ok(transaction.encode_hex(&[0; 64]));
    }
    let fee_estimation_private_key = gem_crypto::random::bytes::<32>().map_err(SignerError::from_display)?;
    fee_estimation_transaction_with_private_key(input, &fee_estimation_private_key)
}

#[cfg(any(test, feature = "rpc"))]
fn fee_estimation_transaction_with_private_key(input: &TransactionLoadInput, private_key: &[u8; 32]) -> Result<String, SignerError> {
    let key_pair = Ed25519KeyPair::from_private_key(private_key)?;
    let transaction = NativeTransferTransaction::from_input(&transfer_input(input), key_pair.public_key_bytes, false)?;
    let signing_payload = transaction.signing_payload();
    let signature = key_pair.sign(signing_payload.as_ref());
    Ok(transaction.encode_hex(&signature))
}

#[cfg(any(test, feature = "rpc"))]
fn transfer_input(input: &TransactionLoadInput) -> TransactionLoadInput {
    match &input.input_type {
        TransactionInputType::Swap { swap_data, .. } => TransactionLoadInput {
            destination_address: swap_data.data.to.clone(),
            value: swap_data.data.value.clone(),
            ..input.clone()
        },
        _ => input.clone(),
    }
}

pub(crate) struct NativeTransferTransaction {
    call: Vec<u8>,
    extra: Vec<u8>,
    signer_account_id: [u8; 32],
    uses_multi_address: bool,
    signature_type: u8,
    signing_payload: NativeTransferSigningPayload,
}

impl NativeTransferTransaction {
    pub(crate) fn from_input(input: &TransactionLoadInput, signer_account_id: [u8; 32], uses_sr25519: bool) -> Result<Self, SignerError> {
        let parameters = NativeTransferParameters::from_input(input)?;
        let chain = input.input_type.get_asset().chain();
        if let TransactionInputType::Generic { extra, .. } = &input.input_type {
            let TransactionLoadMetadata::Polkadot { spec_version, genesis_hash, .. } = &input.metadata else {
                return SignerError::invalid_input_err("Missing runtime metadata");
            };
            let expected = match chain {
                Chain::Polkadot => POLKADOT_HUB_GENESIS,
                Chain::Kusama => KUSAMA_HUB_GENESIS,
                Chain::Bittensor => FINNEY_GENESIS_HASH,
                _ => return SignerError::invalid_input_err("Unsupported SCALE network"),
            };
            if genesis_hash != expected {
                return SignerError::invalid_input_err("SCALE call network mismatch");
            }
            let bytes = extra.data.as_ref().filter(|b| b.len() >= 2).ok_or_else(|| SignerError::invalid_input("Missing SCALE call"))?;
            if extra.to != spec_version.to_string() || extra.to != input.destination_address || input.value != 0u32.into() {
                return SignerError::invalid_input_err("Runtime version or value mismatch");
            }
            return Ok(Self {
                call: bytes.clone(),
                extra: parameters.encode_extra(),
                signer_account_id,
                uses_multi_address: parameters.uses_multi_address(),
                signature_type: if uses_sr25519 { SIGNATURE_TYPE_SR25519 } else { SIGNATURE_TYPE_ED25519 },
                signing_payload: parameters.signing_payload,
            });
        }
        let destination = PolkadotAddress::parse_for_chain(&input.destination_address, chain)?;
        let value = input.value.to_u128().ok_or_else(|| SignerError::invalid_input("polkadot amount is too large"))?;
        let uses_multi_address = parameters.uses_multi_address();
        let call_index = if chain == Chain::Bittensor {
            if !matches!(&input.input_type, TransactionInputType::Transfer { asset } if asset.id.is_native()) || input.memo.is_some() || u64::try_from(value).is_err() {
                return SignerError::invalid_input_err("TAO requires a native transfer without a memo and an amount that fits in u64");
            }
            [BITTENSOR_BALANCES_MODULE_INDEX, if input.is_max_value { TRANSFER_ALLOW_DEATH_METHOD_INDEX } else { TRANSFER_KEEP_ALIVE_METHOD_INDEX }]
        } else {
            [BALANCES_MODULE_INDEX, TRANSFER_ALLOW_DEATH_METHOD_INDEX]
        };

        Ok(Self {
            call: Self::encode_call(call_index, destination.account_id(), value, uses_multi_address),
            extra: parameters.encode_extra(),
            signer_account_id,
            uses_multi_address,
            signature_type: if uses_sr25519 { SIGNATURE_TYPE_SR25519 } else { SIGNATURE_TYPE_ED25519 },
            signing_payload: parameters.signing_payload,
        })
    }

    pub(crate) fn encode_hex(&self, signature: &[u8; 64]) -> String {
        format!("0x{}", hex::encode(self.encode(signature)))
    }

    pub(crate) fn signing_payload(&self) -> SigningPayload {
        self.signing_payload.encode(self)
    }

    fn encode(&self, signature: &[u8; 64]) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(EXTRINSIC_VERSION_SIGNED);
        encode_multi_address(&self.signer_account_id, self.uses_multi_address, &mut body);
        body.push(self.signature_type);
        body.extend_from_slice(signature);
        body.extend_from_slice(&self.extra);
        body.extend_from_slice(&self.call);

        let mut encoded = Vec::new();
        encode_compact_integer(body.len() as u128, &mut encoded);
        encoded.extend_from_slice(&body);
        encoded
    }

    fn encode_call(call_index: [u8; 2], destination: &[u8], value: u128, uses_multi_address: bool) -> Vec<u8> {
        let mut call = call_index.to_vec();
        encode_multi_address(destination, uses_multi_address, &mut call);
        encode_compact_integer(value, &mut call);
        call
    }
}

struct NativeTransferParameters {
    sequence: u64,
    spec_version: u32,
    is_bittensor: bool,
    era: MortalEra,
    signing_payload: NativeTransferSigningPayload,
}

impl NativeTransferParameters {
    fn from_input(input: &TransactionLoadInput) -> Result<Self, SignerError> {
        let sequence = input.metadata.get_sequence()?;
        let TransactionLoadMetadata::Polkadot {
            genesis_hash,
            block_hash,
            block_number,
            spec_version,
            transaction_version,
            period,
            ..
        } = &input.metadata
        else {
            return SignerError::invalid_input_err("missing Polkadot metadata");
        };

        let is_bittensor = input.input_type.get_asset().chain() == Chain::Bittensor;
        if is_bittensor {
            if genesis_hash != FINNEY_GENESIS_HASH {
                return SignerError::invalid_input_err("TAO signing requires the Bittensor Finney network");
            }
            if !matches!(*spec_version, 502 | 600) || *transaction_version != FINNEY_TRANSACTION_VERSION {
                return SignerError::invalid_input_err(format!("Unsupported Bittensor runtime {spec_version} (transaction version {transaction_version})"));
            }
            u32::try_from(sequence).map_err(|_| SignerError::invalid_input("Bittensor nonce is too large"))?;
        }
        let spec_version = u32::try_from(*spec_version).map_err(SignerError::from_display)?;

        let parameters = Self {
            sequence,
            spec_version,
            is_bittensor,
            era: MortalEra::new(*period, *block_number)?,
            signing_payload: NativeTransferSigningPayload::new(genesis_hash, block_hash, spec_version, *transaction_version, is_bittensor || checks_metadata(spec_version))?,
        };

        Ok(parameters)
    }

    fn uses_multi_address(&self) -> bool {
        self.spec_version >= MULTI_ADDRESS_MIN_SPEC_VERSION
    }

    fn encode_extra(&self) -> Vec<u8> {
        let mut extra = Vec::new();
        self.era.encode(&mut extra);
        encode_compact_integer(self.sequence.into(), &mut extra);
        encode_compact_integer(0, &mut extra);
        if !self.is_bittensor {
            extra.push(CHARGE_ASSET_TRANSACTION_PAYMENT_NONE);
        }
        if self.signing_payload.include_metadata_hash {
            extra.push(0);
        }
        extra
    }
}

fn checks_metadata(spec_version: u32) -> bool {
    spec_version >= CHECK_METADATA_MIN_SPEC_VERSION
}

pub(crate) enum SigningPayload {
    Raw(Vec<u8>),
    Blake2b256([u8; 32]),
}

impl SigningPayload {
    fn new(payload: Vec<u8>) -> Self {
        if payload.len() > MAX_UNHASHED_PAYLOAD_SIZE {
            Self::Blake2b256(gem_hash::blake2::blake2b_256(&payload))
        } else {
            Self::Raw(payload)
        }
    }
}

impl AsRef<[u8]> for SigningPayload {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Raw(payload) => payload,
            Self::Blake2b256(payload_hash) => payload_hash,
        }
    }
}

struct NativeTransferSigningPayload {
    spec_version: u32,
    transaction_version: u32,
    genesis_hash: [u8; 32],
    block_hash: [u8; 32],
    include_metadata_hash: bool,
}

impl NativeTransferSigningPayload {
    fn new(genesis_hash: &str, block_hash: &str, spec_version: u32, transaction_version: u64, include_metadata_hash: bool) -> Result<Self, SignerError> {
        Ok(Self {
            spec_version,
            transaction_version: u32::try_from(transaction_version).map_err(SignerError::from_display)?,
            genesis_hash: decode_hex_array(genesis_hash)?,
            block_hash: decode_hex_array(block_hash)?,
            include_metadata_hash,
        })
    }

    fn encode(&self, transaction: &NativeTransferTransaction) -> SigningPayload {
        let include_metadata_hash = self.include_metadata_hash;
        let mut payload = Vec::with_capacity(transaction.call.len() + transaction.extra.len() + 72 + usize::from(include_metadata_hash));
        payload.extend_from_slice(&transaction.call);
        payload.extend_from_slice(&transaction.extra);
        payload.extend_from_slice(&self.spec_version.to_le_bytes());
        payload.extend_from_slice(&self.transaction_version.to_le_bytes());
        payload.extend_from_slice(&self.genesis_hash);
        payload.extend_from_slice(&self.block_hash);
        if include_metadata_hash {
            payload.push(0);
        }

        SigningPayload::new(payload)
    }
}

#[derive(Clone, Copy)]
struct MortalEra {
    period: u64,
    phase: u64,
}

impl MortalEra {
    fn new(period: u64, block_number: u64) -> Result<Self, SignerError> {
        if period < MORTAL_ERA_MIN_PERIOD {
            return SignerError::invalid_input_err("Polkadot mortal era period must be at least 4");
        }

        let period = period.checked_next_power_of_two().unwrap_or(MORTAL_ERA_MAX_PERIOD).clamp(MORTAL_ERA_MIN_PERIOD, MORTAL_ERA_MAX_PERIOD);
        let quantize_factor = (period >> 12).max(1);
        let phase = block_number % period / quantize_factor * quantize_factor;
        Ok(Self { period, phase })
    }

    fn encode(&self, output: &mut Vec<u8>) {
        let quantize_factor = (self.period >> 12).max(1);
        let encoded = (self.period.trailing_zeros() - 1).clamp(1, 15) as u16 | ((self.phase / quantize_factor) << 4) as u16;
        output.extend_from_slice(&encoded.to_le_bytes());
    }
}

fn encode_multi_address(address: &[u8], uses_multi_address: bool, output: &mut Vec<u8>) {
    if uses_multi_address {
        output.push(MULTI_ADDRESS_ID);
    }
    output.extend_from_slice(address);
}

fn encode_compact_integer(value: u128, output: &mut Vec<u8>) {
    if value <= 0b0011_1111 {
        output.push((value as u8) << 2);
    } else if value <= 0b0011_1111_1111_1111 {
        output.extend_from_slice(&(((value as u16) << 2) | 0b01).to_le_bytes());
    } else if value <= 0b0011_1111_1111_1111_1111_1111_1111_1111 {
        output.extend_from_slice(&(((value as u32) << 2) | 0b10).to_le_bytes());
    } else {
        let bytes = value.to_le_bytes();
        let bytes_needed = bytes.iter().rposition(|byte| *byte != 0).map(|index| index + 1).unwrap_or(1);
        output.push(0b11 | (((bytes_needed - 4) as u8) << 2));
        output.extend_from_slice(&bytes[..bytes_needed]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::{Address, Asset};

    #[test]
    fn test_bittensor_transfer_matches_finney_extrinsic() {
        let expected = "0x4902840046823a3aba80d1fb36e2a45d54de58d071f6ae2f25939e3ce4cca0ece0c7903201ba1de3ac9fad3ccf88574f44a4da577f6a7d93711264575a4efddd0152bf1117ba6bbd72ddceeec3471858afc944f1ccb88ae9212e7a698d6660226e1de96b88a4017d0c0000050300a69ffb8d15b780999fc0ae940aabf71073498ab19a1561a4c4b473ebbe8a336a07cc6fe23501";
        let encoded = hex::decode(expected.strip_prefix("0x").unwrap()).unwrap();
        let sender: [u8; 32] = encoded[4..36].try_into().unwrap();
        let recipient: [u8; 32] = encoded[110..142].try_into().unwrap();
        let signature: [u8; 64] = encoded[37..101].try_into().unwrap();
        let input = TransactionLoadInput {
            input_type: TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Bittensor) },
            sender_address: PolkadotAddress::from_public_key_for_chain(sender, Chain::Bittensor).encode(),
            destination_address: PolkadotAddress::from_public_key_for_chain(recipient, Chain::Bittensor).encode(),
            value: 5_198_999_500u64.into(),
            metadata: TransactionLoadMetadata::Polkadot {
                sequence: 799,
                genesis_hash: FINNEY_GENESIS_HASH.into(),
                block_hash: "0xaa151410b5aa2a3e00316edeaa28d92ff59b7b3bc585040ecd9d8d0bd7785861".into(),
                block_number: 9715450,
                spec_version: 502,
                transaction_version: 3,
                period: 32,
            },
            ..TransactionLoadInput::mock_polkadot()
        };
        let transaction = NativeTransferTransaction::from_input(&input, sender, true).unwrap();
        assert_eq!(transaction.encode_hex(&signature), expected);
        let public_key = schnorrkel::PublicKey::from_bytes(&sender).unwrap();
        let signature = schnorrkel::Signature::from_bytes(&signature).unwrap();
        public_key.verify_simple(b"substrate", transaction.signing_payload().as_ref(), &signature).unwrap();

        let mut incompatible = input;
        if let TransactionLoadMetadata::Polkadot { spec_version, .. } = &mut incompatible.metadata {
            *spec_version += 1;
        }
        assert_eq!(
            NativeTransferTransaction::from_input(&incompatible, sender, true).err().unwrap().to_string(),
            "Invalid input: Unsupported Bittensor runtime 503 (transaction version 3)"
        );
    }

    #[test]
    fn test_encode_compact_integer() {
        let mut encoded = Vec::new();
        encode_compact_integer(10_000, &mut encoded);
        assert_eq!(hex::encode(encoded), "419c");
    }

    #[test]
    fn test_mortal_era() {
        let mut encoded = Vec::new();
        MortalEra::new(64, 24_666_537).unwrap().encode(&mut encoded);
        assert_eq!(hex::encode(encoded), "9502");
    }

    #[test]
    fn test_mortal_era_rejects_short_period() {
        let error = match MortalEra::new(0, 24_666_537) {
            Ok(_) => panic!("expected short mortal era period to fail"),
            Err(error) => error,
        };

        assert_eq!(error.to_string(), "Invalid input: Polkadot mortal era period must be at least 4");
    }

    #[test]
    fn test_signing_payload_hashes_large_payload() {
        let payload = vec![7u8; MAX_UNHASHED_PAYLOAD_SIZE + 1];
        let expected_hash = gem_hash::blake2::blake2b_256(&payload);

        assert_eq!(SigningPayload::new(payload).as_ref(), expected_hash);
    }

    #[test]
    fn test_fee_estimation_transaction_sends_swap_to_deposit_address() {
        let transfer = TransactionLoadInput::mock_polkadot();
        let swap = TransactionLoadInput {
            input_type: TransactionInputType::Swap {
                from_asset: primitives::Asset::from_chain(primitives::Chain::Polkadot),
                to_asset: primitives::Asset::from_chain(primitives::Chain::Ethereum),
                swap_data: primitives::SwapData::mock_transfer(primitives::SwapProvider::Chainflip, "10000", "1", &transfer.destination_address),
            },
            destination_address: "0x2578f4fa0f36138c76389095bf74331a4f57bcc0".to_string(),
            ..transfer.clone()
        };

        assert_eq!(fee_estimation_transaction_with_private_key(&swap, &[1; 32]).unwrap(), fee_estimation_transaction_with_private_key(&transfer, &[1; 32]).unwrap());
    }

    #[test]
    fn test_fee_estimation_transaction() {
        assert_eq!(
            fee_estimation_transaction_with_private_key(&TransactionLoadInput::mock_polkadot(), &[1; 32]).unwrap(),
            concat!(
                "0x39028400",
                "8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c",
                "00",
                "a98ce781ec36fa2a7c83204c8c113f6a5fe482a49f35c4457a4132bc25cd06220",
                "9ed9de9f6eb4523b1b00105c75e4f75f3c1b43490d22bef7bebb633c1a5ce0b",
                "950200000000",
                "0a0000",
                "cd3cfbbaa8f217c2a29ceae4b4063b597b629861916bad98f9826e03d1ab120e",
                "419c"
            )
        );
    }
}

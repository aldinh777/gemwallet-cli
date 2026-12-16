use gem_bitcoin::{BitcoinAddress, BitcoinAddressType};
use gem_cosmos::address::CosmosAddress;
use gem_hash::blake2::blake2b_256;
use gem_hash::keccak::keccak256;
use gem_hash::sha2::hash160;
use gem_hash::sha3::sha3_256;
use gem_starknet::contract::StarknetContract;
use gem_starknet::{StarknetAccountType, StarknetAddress};
use gem_ton::Address as TonAddress;
use gem_ton::signer::{TonWallet, TonWalletVersion};
use primitives::chain_cosmos::CosmosChain;
use primitives::{Account, Address, BitcoinChain, Chain, ChainType, SignerError, hex};
use signer::{Ed25519KeyPair, Sr25519KeyPair, secp256k1_public_key, secp256k1_uncompressed_public_key, secp256k1_xonly_public_key};

use crate::AccountDerivationError;

const SECP256K1_UNCOMPRESSED_PUBLIC_KEY_PREFIX: u8 = 0x04;
const SECP256K1_COMPRESSED_PUBLIC_KEY_LEN: usize = 33;
const SECP256K1_UNCOMPRESSED_PUBLIC_KEY_LEN: usize = 65;
const ED25519_PUBLIC_KEY_LEN: usize = 32;
const EVM_ADDRESS_LEN: usize = 20;

pub(super) fn address_from_public_key(public_key: &[u8], chain: Chain) -> Result<String, AccountDerivationError> {
    match chain.chain_type() {
        ChainType::Ethereum | ChainType::HyperCore => Ok(gem_evm::EthereumAddress::from_bytes(secp256k1_keccak_address_hash(public_key)?).encode()),
        ChainType::Tron => Ok(gem_tron::address::TronAddress::from(secp256k1_keccak_address_hash(public_key)?).encode()),
        ChainType::Solana => Ok(gem_solana::address::SolanaAddress::from_bytes(ed25519_public_key(public_key)?).encode()),
        ChainType::Aptos => aptos_address_from_public_key(public_key),
        ChainType::Sui => sui_address_from_public_key(public_key),
        ChainType::Near => Ok(hex::encode(ed25519_public_key(public_key)?)),
        ChainType::Stellar => Ok(gem_stellar::StellarAddress::from_public_key(&ed25519_public_key(public_key)?)?.encode()),
        ChainType::Algorand => Ok(gem_algorand::AlgorandAddress::from_public_key(&ed25519_public_key(public_key)?)?.encode()),
        ChainType::Cosmos => cosmos_address_from_public_key(public_key, chain),
        ChainType::Ton => Ok(TonWallet::new(ed25519_public_key(public_key)?, TonWalletVersion::V4R2)?.address.encode_non_bounceable()),
        ChainType::Xrp => Ok(gem_xrp::XrpAddress::from_public_key_hash(hash160(compressed_public_key(public_key)?)).encode()),
        ChainType::Polkadot => Ok(gem_polkadot::PolkadotAddress::from_public_key_for_chain(ed25519_public_key(public_key)?, chain).encode()),
        ChainType::Kaspa => kaspa_address_from_public_key(public_key),
        ChainType::InternetComputer => gem_icp::account_id_from_uncompressed_secp256k1(public_key).map_err(AccountDerivationError::invalid_input),
        ChainType::Starknet => {
            let public_key = gem_starknet::address::parse_felt(&format!("0x{}", hex::encode(public_key))).map_err(AccountDerivationError::invalid_input)?;
            Ok(StarknetAccountType::OpenZeppelin.address(public_key).encode())
        }
        ChainType::Bitcoin | ChainType::Cardano | ChainType::Monero => Err(AccountDerivationError::unsupported_chain(chain)),
    }
}

fn ton_account_public_key(account: &Account) -> Option<[u8; 32]> {
    if account.chain != Chain::Ton {
        return None;
    }
    hex::decode(account.extended_public_key.as_deref()?).ok()?.try_into().ok()
}

pub fn ton_wallet_version(account: &Account, wallet_id: Option<u32>) -> Option<TonWalletVersion> {
    let address = TonAddress::parse(&account.address).ok()?;
    Some(TonWallet::for_address_with_id(ton_account_public_key(account)?, &address, wallet_id).ok()?.version)
}

pub fn ton_wallet_accounts(account: &Account, wallet_id: Option<u32>) -> Result<[Account; 2], AccountDerivationError> {
    let public_key = ton_account_public_key(account).ok_or_else(|| AccountDerivationError::invalid_input("missing or invalid TON account public key"))?;
    let address = TonAddress::parse(&account.address).map_err(|error| AccountDerivationError::invalid_input(error.to_string()))?;
    let selected = TonWallet::for_address_with_id(public_key, &address, wallet_id)?;
    let (v4, w5) = match selected.version {
        TonWalletVersion::V4R2 => (selected, TonWallet::new(public_key, TonWalletVersion::W5)?),
        TonWalletVersion::W5 => (TonWallet::new(public_key, TonWalletVersion::V4R2)?, selected),
    };
    Ok([v4, w5].map(|wallet| Account {
        address: wallet.address.encode_non_bounceable(),
        ..account.clone()
    }))
}

pub fn starknet_account_type(account: &Account) -> Option<StarknetAccountType> {
    let public_key = starknet_public_key(account).ok()?;
    StarknetAccountType::for_address(public_key.felt(), &StarknetAddress::try_parse(&account.address)?)
}

pub enum WalletContract {
    Starknet(StarknetContract),
    Ton { version: TonWalletVersion, wallet_id: u32 },
    CustomTon(TonAddress),
}

impl WalletContract {
    pub fn custom_ton(code: &str, data: &str) -> Result<Self, SignerError> {
        TonWallet::address_from_bocs(code, data).map(Self::CustomTon)
    }

    pub fn account(&self, mut account: Account) -> Result<Account, AccountDerivationError> {
        account.address = match self {
            Self::Starknet(contract) => contract.address(starknet_public_key(&account)?.felt()),
            Self::Ton { version, wallet_id } => {
                let public_key = ton_account_public_key(&account).ok_or_else(|| AccountDerivationError::invalid_input("missing or invalid TON account public key"))?;
                TonWallet::with_wallet_id(public_key, *version, *wallet_id)?.address.encode_non_bounceable()
            }
            Self::CustomTon(address) => {
                if account.chain != Chain::Ton {
                    return Err(AccountDerivationError::unsupported_chain(account.chain));
                }
                address.encode_non_bounceable()
            }
        };
        Ok(account)
    }
}

fn starknet_public_key(account: &Account) -> Result<StarknetAddress, AccountDerivationError> {
    if account.chain != Chain::Starknet {
        return Err(AccountDerivationError::unsupported_chain(account.chain));
    }
    account
        .extended_public_key
        .as_ref()
        .and_then(|key| StarknetAddress::try_parse(&format!("0x{key}")))
        .ok_or_else(|| AccountDerivationError::invalid_input("missing or invalid Starknet account public key"))
}

pub fn starknet_wallet_accounts(account: &Account) -> Result<[Account; 4], AccountDerivationError> {
    let public_key = starknet_public_key(account)?;
    let address = StarknetAddress::try_parse(&account.address).ok_or_else(|| AccountDerivationError::invalid_input("invalid Starknet account address"))?;
    let addresses = StarknetAccountType::ALL.map(|kind| kind.address(public_key.felt()));
    if !addresses.contains(&address) {
        return Err(AccountDerivationError::invalid_input("Starknet account address does not match its public key"));
    }
    Ok(addresses.map(|address| Account {
        address: address.encode(),
        ..account.clone()
    }))
}

pub(super) fn address_from_private_key(private_key: &[u8], chain: Chain) -> Result<String, AccountDerivationError> {
    match chain.chain_type() {
        ChainType::Monero => gem_monero::mainnet_address_from_bip32_key(private_key.try_into().map_err(|_| AccountDerivationError::InvalidPrivateKey)?).ok_or(AccountDerivationError::InvalidPrivateKey),
        ChainType::Bitcoin => bitcoin_address_from_private_key(private_key, chain),
        ChainType::Cardano => crate::cardano::address_from_extended_private_key(private_key),
        _ => Err(AccountDerivationError::unsupported_chain(chain)),
    }
}

pub(super) fn public_key_from_private_key(private_key: &[u8], chain: Chain) -> Result<Option<Vec<u8>>, AccountDerivationError> {
    let public_key = match chain.chain_type() {
        ChainType::Ethereum | ChainType::HyperCore | ChainType::Tron | ChainType::InternetComputer => uncompressed_secp256k1_public_key(private_key)?,
        ChainType::Xrp => compressed_secp256k1_public_key(private_key)?,
        ChainType::Kaspa => secp256k1_xonly_public_key(private_key).map_err(|_| AccountDerivationError::InvalidPrivateKey)?.to_vec(),
        ChainType::Cosmos => match CosmosChain::from_chain(chain).ok_or_else(|| AccountDerivationError::unsupported_chain(chain))? {
            CosmosChain::Injective => uncompressed_secp256k1_public_key(private_key)?,
            CosmosChain::Cosmos | CosmosChain::Osmosis | CosmosChain::Celestia | CosmosChain::Thorchain | CosmosChain::Axelar => compressed_secp256k1_public_key(private_key)?,
        },
        ChainType::Polkadot if Sr25519KeyPair::is_tagged(private_key) => Sr25519KeyPair::from_private_key(private_key)?.public_key_bytes.to_vec(),
        ChainType::Solana | ChainType::Aptos | ChainType::Sui | ChainType::Near | ChainType::Stellar | ChainType::Algorand | ChainType::Ton | ChainType::Polkadot => {
            Ed25519KeyPair::from_private_key(private_key).map_err(|_| AccountDerivationError::InvalidPrivateKey)?.public_key_bytes.to_vec()
        }
        ChainType::Starknet => gem_starknet::address::stark_public_key(private_key).map_err(AccountDerivationError::invalid_input)?.to_bytes_be().to_vec(),
        // Bitcoin (account stores an xpub) and Cardano (extended key with separate payment/stake keys) have no single reusable public key.
        ChainType::Bitcoin | ChainType::Cardano | ChainType::Monero => return Ok(None),
    };
    Ok(Some(public_key))
}

fn aptos_address_from_public_key(public_key: &[u8]) -> Result<String, AccountDerivationError> {
    let public_key = ed25519_public_key(public_key)?;
    let mut input = Vec::with_capacity(ED25519_PUBLIC_KEY_LEN + 1);
    input.extend_from_slice(&public_key);
    input.push(0x00);
    Ok(gem_aptos::AccountAddress::from_bytes(&sha3_256(&input))?.encode())
}

fn sui_address_from_public_key(public_key: &[u8]) -> Result<String, AccountDerivationError> {
    let public_key = ed25519_public_key(public_key)?;
    let mut input = Vec::with_capacity(ED25519_PUBLIC_KEY_LEN + 1);
    input.push(0x00);
    input.extend_from_slice(&public_key);
    Ok(gem_sui::address::SuiAddress::from_bytes(&blake2b_256(&input))
        .map_err(|error| AccountDerivationError::invalid_input(error.to_string()))?
        .encode())
}

fn cosmos_address_from_public_key(public_key: &[u8], chain: Chain) -> Result<String, AccountDerivationError> {
    let cosmos_chain = CosmosChain::from_chain(chain).ok_or_else(|| AccountDerivationError::unsupported_chain(chain))?;
    let public_key_hash = match cosmos_chain {
        CosmosChain::Injective => secp256k1_keccak_address_hash(public_key)?,
        CosmosChain::Cosmos | CosmosChain::Osmosis | CosmosChain::Celestia | CosmosChain::Thorchain | CosmosChain::Axelar => hash160(compressed_public_key(public_key)?),
    };
    Ok(CosmosAddress::from_public_key_hash(chain, public_key_hash).ok_or_else(|| AccountDerivationError::unsupported_chain(chain))?.encode())
}

fn kaspa_address_from_public_key(public_key: &[u8]) -> Result<String, AccountDerivationError> {
    let xonly: [u8; 32] = match public_key.len() {
        32 => public_key.try_into().map_err(|_| AccountDerivationError::InvalidPrivateKey)?,
        SECP256K1_COMPRESSED_PUBLIC_KEY_LEN => public_key[1..33].try_into().map_err(|_| AccountDerivationError::InvalidPrivateKey)?,
        _ => return Err(AccountDerivationError::invalid_input("invalid Kaspa public key length")),
    };
    Ok(gem_kaspa::KaspaAddress::from_xonly_public_key(&xonly).encode())
}

fn bitcoin_address_from_private_key(private_key: &[u8], chain: Chain) -> Result<String, AccountDerivationError> {
    let bitcoin_chain = BitcoinChain::from_chain(chain).ok_or_else(|| AccountDerivationError::unsupported_chain(chain))?;
    let public_key = compressed_secp256k1_public_key(private_key)?;
    Ok(BitcoinAddress::from_public_key(bitcoin_chain, &public_key)?.encode())
}

pub fn bitcoin_address_from_private_key_by_type(private_key: &[u8], address_type: BitcoinAddressType) -> Result<String, AccountDerivationError> {
    let public_key = compressed_secp256k1_public_key(private_key)?;
    Ok(BitcoinAddress::from_bitcoin_public_key(address_type, &public_key)?.encode())
}

fn uncompressed_secp256k1_public_key(private_key: &[u8]) -> Result<Vec<u8>, AccountDerivationError> {
    let public_key = secp256k1_uncompressed_public_key(private_key).map_err(|_| AccountDerivationError::InvalidPrivateKey)?;
    uncompressed_public_key(&public_key).map_err(|_| AccountDerivationError::InvalidPrivateKey)?;
    Ok(public_key)
}

fn compressed_secp256k1_public_key(private_key: &[u8]) -> Result<Vec<u8>, AccountDerivationError> {
    let public_key = secp256k1_public_key(private_key).map_err(|_| AccountDerivationError::InvalidPrivateKey)?;
    compressed_public_key(&public_key).map_err(|_| AccountDerivationError::InvalidPrivateKey)?;
    Ok(public_key)
}

fn uncompressed_public_key(public_key: &[u8]) -> Result<&[u8], AccountDerivationError> {
    if public_key.len() != SECP256K1_UNCOMPRESSED_PUBLIC_KEY_LEN || public_key.first() != Some(&SECP256K1_UNCOMPRESSED_PUBLIC_KEY_PREFIX) {
        return Err(AccountDerivationError::invalid_input("invalid uncompressed public key"));
    }
    Ok(public_key)
}

fn compressed_public_key(public_key: &[u8]) -> Result<&[u8], AccountDerivationError> {
    if public_key.len() != SECP256K1_COMPRESSED_PUBLIC_KEY_LEN {
        return Err(AccountDerivationError::invalid_input("invalid compressed public key"));
    }
    Ok(public_key)
}

fn ed25519_public_key(public_key: &[u8]) -> Result<[u8; ED25519_PUBLIC_KEY_LEN], AccountDerivationError> {
    public_key.try_into().map_err(|_| AccountDerivationError::invalid_input("invalid ed25519 public key"))
}

fn secp256k1_keccak_address_hash(public_key: &[u8]) -> Result<[u8; EVM_ADDRESS_LEN], AccountDerivationError> {
    let public_key = uncompressed_public_key(public_key)?;
    let hash = keccak256(&public_key[1..]);
    hash[hash.len() - EVM_ADDRESS_LEN..].try_into().map_err(|_| AccountDerivationError::invalid_input("invalid public key hash length"))
}

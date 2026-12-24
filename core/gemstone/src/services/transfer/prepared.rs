use std::mem::discriminant;

use gem_evm::contract_method::ContractMethod;
use num_bigint::{BigInt, BigUint};
use primitives::{Asset, AssetId, Chain, EVMChain, FeePriority, GasPriceType, SignerInput, TransactionFee, TransactionInputType, TransactionLoadData, TransactionLoadInput, TransactionLoadMetadata, TransferAmountInput, UtxoPlan};

#[derive(Debug, Clone)]
pub struct MethodCall {
    pub method: ContractMethod,
    pub arguments: Vec<String>,
}

impl MethodCall {
    pub fn fields(&self) -> impl Iterator<Item = (usize, String, &str)> {
        self.method
            .argument_types()
            .zip(&self.arguments)
            .enumerate()
            .map(|(index, (ty, value))| (index, format!("Arg {} ({ty})", index + 1), value.as_str()))
    }
}

#[derive(Debug, Clone)]
pub struct PreparedTransfer {
    pub contract_method: Option<Box<MethodCall>>,
    pub utxo_plan: Option<Box<UtxoPlan>>,
    pub chain: Chain,
    pub asset: Asset,
    pub from_address: String,
    pub to_address: String,
    pub value: BigUint,
    pub memo: Option<String>,
    pub fee_priority: FeePriority,
    pub load_input: TransactionLoadInput,
    pub load_data: TransactionLoadData,
}

pub(crate) fn same_fee(a: &TransactionFee, b: &TransactionFee) -> bool {
    a.fee == b.fee && a.fee_asset == b.fee_asset && a.gas_price_type == b.gas_price_type && a.gas_limit == b.gas_limit && a.options == b.options
}

impl PreparedTransfer {
    pub fn matches_review(&self, other: &Self) -> bool {
        if let TransactionInputType::Generic { extra, .. } = &self.load_input.input_type {
            let TransactionInputType::Generic { extra: updated, .. } = &other.load_input.input_type else { return false };
            if !same_context(&self.load_input.metadata, &other.load_input.metadata) || extra.to != updated.to || extra.data != updated.data {
                return false;
            }
        }
        self.utxo_plan == other.utxo_plan
            && self.chain == other.chain
            && self.asset.id == other.asset.id
            && self.from_address == other.from_address
            && self.load_input.metadata.payments() == other.load_input.metadata.payments()
            && self.to_address == other.to_address
            && self.value == other.value
            && self.memo == other.memo
            && self.load_input.is_max_value == other.load_input.is_max_value
            && discriminant(&self.load_input.input_type) == discriminant(&other.load_input.input_type)
            && same_fee(&self.load_data.fee, &other.load_data.fee)
    }

    pub fn signer_input(&self) -> SignerInput {
        SignerInput::new(self.load_input.clone(), self.load_data.fee.clone())
    }
}

fn same_context(a: &TransactionLoadMetadata, b: &TransactionLoadMetadata) -> bool {
    match (a, b) {
        (TransactionLoadMetadata::Evm { chain_id: x, nonce: n, .. }, TransactionLoadMetadata::Evm { chain_id: y, nonce: m, .. }) => x == y && n == m,
        (TransactionLoadMetadata::Cosmos { chain_id: x, account_number: i, sequence: n }, TransactionLoadMetadata::Cosmos { chain_id: y, account_number: j, sequence: m }) => x == y && i == j && n == m,
        (
            TransactionLoadMetadata::Polkadot {
                genesis_hash: x,
                spec_version: i,
                transaction_version: t,
                sequence: n,
                ..
            },
            TransactionLoadMetadata::Polkadot {
                genesis_hash: y,
                spec_version: j,
                transaction_version: u,
                sequence: m,
                ..
            },
        ) => x == y && i == j && t == u && n == m,
        (
            TransactionLoadMetadata::Starknet {
                chain_id: x,
                nonce: n,
                class_hash: i,
                is_deployed: true,
                ..
            },
            TransactionLoadMetadata::Starknet {
                chain_id: y,
                nonce: m,
                class_hash: j,
                is_deployed: true,
                ..
            },
        ) => x == y && n == m && i == j,
        (TransactionLoadMetadata::Algorand { chain_id: x, block_hash: i, .. }, TransactionLoadMetadata::Algorand { chain_id: y, block_hash: j, .. }) => x == y && i == j,
        (TransactionLoadMetadata::Cardano { .. }, TransactionLoadMetadata::Cardano { .. }) => true,
        (TransactionLoadMetadata::Sui { message_bytes: x }, TransactionLoadMetadata::Sui { message_bytes: y }) => x == y,
        (TransactionLoadMetadata::Tron { .. }, TransactionLoadMetadata::Tron { .. })
        | (TransactionLoadMetadata::Solana { .. }, TransactionLoadMetadata::Solana { .. })
        | (TransactionLoadMetadata::InternetComputer { .. }, TransactionLoadMetadata::InternetComputer { .. }) => true,
        (TransactionLoadMetadata::Near { sequence: n, .. }, TransactionLoadMetadata::Near { sequence: m, .. })
        | (TransactionLoadMetadata::Ton { sequence: n, .. }, TransactionLoadMetadata::Ton { sequence: m, .. })
        | (TransactionLoadMetadata::Xrp { sequence: n, .. }, TransactionLoadMetadata::Xrp { sequence: m, .. })
        | (TransactionLoadMetadata::Stellar { sequence: n, .. }, TransactionLoadMetadata::Stellar { sequence: m, .. })
        | (TransactionLoadMetadata::Aptos { sequence: n, .. }, TransactionLoadMetadata::Aptos { sequence: m, .. }) => n == m,
        _ => false,
    }
}

pub fn select_transfer_gas_price(chain: Chain, asset: &Asset, is_max_value: bool, gas_price_type: GasPriceType) -> GasPriceType {
    let Some(evm_chain) = EVMChain::from_chain(chain) else {
        return gas_price_type;
    };
    if is_max_value && asset.id.is_native() {
        let bumped = gas_price_type.with_base_fee_increase(evm_chain.chain_stack().max_amount_base_fee_increase_percent());
        GasPriceType::regular(bumped.total_fee())
    } else {
        gas_price_type.with_base_fee_increase(100)
    }
}

pub fn resolve_transfer_amount(asset: &Asset, value: &BigUint, available_value: &BigUint, fee_asset: &AssetId, fee_asset_balance: &BigUint, load_data: &TransactionLoadData, is_max_value: bool) -> Result<BigUint, String> {
    let spendable = |bal: &BigUint| -> BigInt {
        let bal = BigInt::from(bal.clone());
        match load_data.metadata.get_utxo_value() {
            Some(utxo_val) => bal.min(BigInt::from(utxo_val)),
            None => bal,
        }
    };

    let transfer_amount = TransferAmountInput {
        input_type: TransactionInputType::Transfer { asset: asset.clone() },
        value: BigInt::from(value.clone()),
        available_value: spendable(available_value),
        fee_asset: fee_asset.clone(),
        fee_asset_balance: spendable(fee_asset_balance),
        fee: load_data.fee.fee.clone(),
        is_max_amount: is_max_value,
        destination_account_exists: load_data.metadata.get_is_destination_address_exist().ok(),
    }
    .calculate()
    .map_err(|error| error.to_string())?;

    transfer_amount.value.to_biguint().filter(|amount| *amount > BigUint::ZERO).ok_or_else(|| "insufficient balance after network fee".to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use primitives::AssetType;

    use super::*;

    #[test]
    fn test_execution_rechecks_sequence_network_and_resolved_bytes() {
        let near = |sequence, block_hash: &str| TransactionLoadMetadata::Near { sequence, block_hash: block_hash.into() };
        assert!(same_context(&near(7, "a"), &near(7, "b")));
        assert!(!same_context(&near(7, "a"), &near(8, "b")));
        let cosmos = |id: &str| TransactionLoadMetadata::Cosmos {
            chain_id: id.into(),
            sequence: 4,
            account_number: 2,
        };
        assert!(!same_context(&cosmos("cosmoshub-4"), &cosmos("osmosis-1")));
        let sui = |bytes: &str| TransactionLoadMetadata::Sui { message_bytes: bytes.into() };
        assert!(!same_context(&sui("a"), &sui("b")));
        assert!(!same_context(&near(4, "a"), &cosmos("cosmoshub-4")));
    }

    #[test]
    fn test_resolve_transfer_amount_deducts_fee_for_max_native_send() {
        let eth = Asset::from_chain(Chain::Ethereum);
        let one_eth = BigUint::from(1_000_000_000_000_000_000u128);
        let fee = BigInt::from(210_000_000_000_000u128);
        let load_data = TransactionLoadData {
            fee: TransactionFee::new_gas_price_type(GasPriceType::eip1559(BigInt::from(10_000_000_000u64), BigInt::ZERO), fee, BigInt::from(21_000u64), HashMap::new(), eth.id.clone()),
            metadata: TransactionLoadMetadata::None,
        };

        let send_value = resolve_transfer_amount(&eth, &one_eth, &one_eth, &eth.id, &one_eth, &load_data, true).unwrap();
        assert_eq!(send_value, BigUint::from(999_790_000_000_000_000u128));

        let non_max_err = resolve_transfer_amount(&eth, &one_eth, &one_eth, &eth.id, &one_eth, &load_data, false).unwrap_err();
        assert!(non_max_err.starts_with("insufficient "));
    }

    #[test]
    fn test_resolve_transfer_amount_checks_gas_for_token_max_send() {
        let usdc = Asset::new(
            AssetId::from_token(Chain::Ethereum, "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"),
            "USD Coin".to_string(),
            "USDC".to_string(),
            6,
            AssetType::ERC20,
        );
        let eth_id = Chain::Ethereum.as_asset_id();
        let token_bal = BigUint::from(5_000_000u64);
        let fee = BigInt::from(500_000_000_000_000u128);
        let load_data = TransactionLoadData {
            fee: TransactionFee::new_gas_price_type(GasPriceType::eip1559(BigInt::from(10_000_000_000u64), BigInt::ZERO), fee, BigInt::from(50_000u64), HashMap::new(), eth_id.clone()),
            metadata: TransactionLoadMetadata::None,
        };

        let ok_amount = resolve_transfer_amount(&usdc, &token_bal, &token_bal, &eth_id, &BigUint::from(1_000_000_000_000_000u128), &load_data, true).unwrap();
        assert_eq!(ok_amount, token_bal);

        let gas_err = resolve_transfer_amount(&usdc, &token_bal, &token_bal, &eth_id, &BigUint::from(100u64), &load_data, true).unwrap_err();
        assert!(gas_err.starts_with("insufficient "));
    }

    #[test]
    fn test_select_transfer_gas_price_uses_legacy_for_evm_native_max() {
        let eth = Asset::from_chain(Chain::Ethereum);
        let rate = GasPriceType::eip1559(BigInt::from(20_000_000_000u64), BigInt::from(1_000_000_000u64));

        assert_eq!(select_transfer_gas_price(Chain::Ethereum, &eth, true, rate.clone()), GasPriceType::regular(BigInt::from(21_000_000_000u64)));
        assert_eq!(
            select_transfer_gas_price(Chain::Ethereum, &eth, false, rate),
            GasPriceType::eip1559(BigInt::from(40_000_000_000u64), BigInt::from(1_000_000_000u64))
        );

        let sol = Asset::from_chain(Chain::Solana);
        let sol_rate = GasPriceType::solana(BigInt::from(5_000u64), BigInt::from(100u64), BigInt::from(10u64));
        assert_eq!(select_transfer_gas_price(Chain::Solana, &sol, true, sol_rate.clone()), sol_rate);
    }
}

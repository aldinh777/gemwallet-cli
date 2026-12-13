use crate::models::{AccountStatus, AddressInformation, JettonWalletsResponse};
use num_bigint::BigUint;
use primitives::{AssetBalance, AssetId, Balance, Chain};

pub fn map_coin_balance(account: AddressInformation) -> AssetBalance {
    AssetBalance::new_with_active(Chain::Ton.as_asset_id(), Balance::coin_balance(account.balance), account.status == AccountStatus::Active)
}

fn jetton_wallets_to_balances(wallets: JettonWalletsResponse) -> impl Iterator<Item = AssetBalance> {
    wallets.jetton_wallets.into_iter().filter_map(|wallet| {
        let jetton_token_id = crate::address::hex_to_base64_address(&wallet.jetton)?;
        Some(AssetBalance::new(AssetId::from_token(Chain::Ton, &jetton_token_id), wallet.balance))
    })
}

pub fn map_balance_tokens(wallets: JettonWalletsResponse, token_ids: Vec<String>) -> Vec<AssetBalance> {
    jetton_wallets_to_balances(wallets)
        .filter(|balance| balance.asset_id.token_id.as_ref().is_some_and(|token_id| token_ids.contains(token_id)))
        .collect()
}

pub fn map_balance_assets(wallets: JettonWalletsResponse) -> Vec<AssetBalance> {
    jetton_wallets_to_balances(wallets).filter(|x| x.balance.available > BigUint::from(0u32)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::asset_constants::TON_USDT_TOKEN_ID;
    #[test]
    fn test_map_balance_coin() {
        let result = map_coin_balance(AddressInformation {
            balance: BigUint::from(62709394797_u64),
            status: AccountStatus::Uninit,
        });
        assert!(!result.is_active);
        assert!(
            map_coin_balance(AddressInformation {
                balance: BigUint::ZERO,
                status: AccountStatus::Active
            })
            .is_active
        );

        assert_eq!(result.asset_id, Chain::Ton.as_asset_id());
        assert_eq!(result.balance.available, BigUint::from(62709394797_u64));
    }

    #[test]
    fn test_map_balance_tokens() {
        let response: JettonWalletsResponse = serde_json::from_str(include_str!("../../testdata/balance_jettons.json")).unwrap();

        let token_ids = vec![TON_USDT_TOKEN_ID.to_string()];
        let result = map_balance_tokens(response, token_ids);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].asset_id, AssetId::from_token(Chain::Ton, TON_USDT_TOKEN_ID));
        assert_eq!(result[0].balance.available, BigUint::from(3201565_u64));
    }

    #[test]
    fn test_map_balance_assets() {
        let response: JettonWalletsResponse = serde_json::from_str(include_str!("../../testdata/balance_jettons.json")).unwrap();

        let result = map_balance_assets(response);
        assert!(!result.is_empty());
        for balance in &result {
            assert_eq!(balance.asset_id.chain, Chain::Ton);
            assert!(balance.asset_id.token_id.is_some());
            assert!(balance.balance.available > BigUint::from(0u32));
        }
    }
}

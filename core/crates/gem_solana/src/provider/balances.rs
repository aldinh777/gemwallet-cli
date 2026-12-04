use async_trait::async_trait;
use chain_traits::ChainBalances;
use std::{collections::HashMap, error::Error, io};

use crate::provider::balances_mapper::{map_balance_assets, map_balance_staking, map_coin_balance};
use crate::rpc::SolanaProvider;
use gem_client::Client;
use num_bigint::BigUint;
use primitives::{AssetBalance, AssetId, Chain};

#[cfg(feature = "rpc")]
#[async_trait]
impl<C: Client + Clone> ChainBalances for SolanaProvider<C> {
    async fn get_balance_coin(&self, address: String) -> Result<AssetBalance, Box<dyn Error + Sync + Send>> {
        let balance = self.get_balance(&address).await?;
        Ok(map_coin_balance(&balance))
    }

    async fn get_balance_tokens(&self, address: String, token_ids: Vec<String>) -> Result<Vec<AssetBalance>, Box<dyn Error + Sync + Send>> {
        if token_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut balances_by_token = HashMap::<String, BigUint>::new();
        let token_balances = self.get_balance_assets(address).await?.ok_or_else(|| io::Error::other("Solana token-account balances are unavailable"))?;
        for balance in token_balances {
            if let Some(token_id) = balance.asset_id.token_id {
                *balances_by_token.entry(token_id).or_default() += balance.balance.available;
            }
        }

        Ok(token_ids
            .into_iter()
            .map(|token_id| {
                let amount = balances_by_token.remove(&token_id).unwrap_or_default();
                AssetBalance::new(AssetId::from_token(Chain::Solana, &token_id), amount)
            })
            .collect())
    }

    async fn get_balance_staking(&self, address: String) -> Result<Option<AssetBalance>, Box<dyn Error + Sync + Send>> {
        let accounts = self.get_staking_balance(&address).await?;
        Ok(map_balance_staking(accounts))
    }

    async fn get_balance_assets(&self, address: String) -> Result<Option<Vec<AssetBalance>>, Box<dyn Error + Send + Sync>> {
        let token_accounts = self.get_token_accounts_by_owner(&address, crate::TOKEN_PROGRAM).await?;
        let token_2022_accounts = self.get_token_accounts_by_owner(&address, crate::TOKEN_PROGRAM_2022).await?;
        Ok(Some(map_balance_assets(token_accounts.value.into_iter().chain(token_2022_accounts.value).collect())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PYUSD_TOKEN_MINT, TOKEN_PROGRAM, TOKEN_PROGRAM_2022, rpc::SolanaClient};
    use gem_jsonrpc::testkit::mock_jsonrpc_client;
    use num_bigint::BigUint;
    use primitives::{
        AssetId, Chain,
        testkit::{json_rpc::load_json_rpc_result, signer_mock::TEST_SOLANA_SENDER},
    };
    use serde_json::Value;

    #[tokio::test]
    async fn test_get_balance_assets_includes_token_2022_accounts() {
        let client = mock_jsonrpc_client(|_, params| {
            let response = match params[1]["programId"].as_str() {
                Some(TOKEN_PROGRAM) => include_str!("../../testdata/token_accounts_token_program.json"),
                Some(TOKEN_PROGRAM_2022) => include_str!("../../testdata/token_accounts_token_2022_program.json"),
                _ => unreachable!(),
            };
            Ok(load_json_rpc_result::<Value>(response))
        });
        let provider = SolanaProvider::new(SolanaClient::new(client));

        let balances = provider.get_balance_assets(TEST_SOLANA_SENDER.to_string()).await.unwrap().unwrap();

        assert_eq!(
            balances,
            vec![
                AssetBalance::new(AssetId::from_token(Chain::Solana, "9yMP3WUodc5RmuHSmNzFQagA58cjqWr8oQMXvPYnUHtJ"), BigUint::from(14_000_000_000_000u64)),
                AssetBalance::new(AssetId::from_token(Chain::Solana, PYUSD_TOKEN_MINT), BigUint::from(16_065_364_839u64)),
            ]
        );
    }

    #[tokio::test]
    async fn test_get_balance_tokens_queries_program_accounts_and_returns_zero_for_missing_tokens() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let client = mock_jsonrpc_client({
            let calls = calls.clone();
            move |_, params| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let response = match params[1]["programId"].as_str() {
                    Some(TOKEN_PROGRAM) => include_str!("../../testdata/token_accounts_token_program.json"),
                    Some(TOKEN_PROGRAM_2022) => include_str!("../../testdata/token_accounts_token_2022_program.json"),
                    _ => unreachable!(),
                };
                Ok(load_json_rpc_result::<Value>(response))
            }
        });
        let provider = SolanaProvider::new(SolanaClient::new(client));
        let token_ids = vec!["9yMP3WUodc5RmuHSmNzFQagA58cjqWr8oQMXvPYnUHtJ".to_string(), PYUSD_TOKEN_MINT.to_string(), "missing-token".to_string()];

        let balances = provider.get_balance_tokens(TEST_SOLANA_SENDER.to_string(), token_ids.clone()).await.unwrap();

        assert_eq!(
            balances,
            vec![
                AssetBalance::new(AssetId::from_token(Chain::Solana, &token_ids[0]), BigUint::from(14_000_000_000_000u64)),
                AssetBalance::new(AssetId::from_token(Chain::Solana, &token_ids[1]), BigUint::from(16_065_364_839u64)),
                AssetBalance::new(AssetId::from_token(Chain::Solana, &token_ids[2]), BigUint::from(0u32)),
            ]
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}

#[cfg(all(test, feature = "chain_integration_tests"))]
mod chain_integration_tests {
    use super::*;
    use crate::{PYUSD_TOKEN_MINT, USDC_TOKEN_MINT, USDT_TOKEN_MINT, provider::testkit::create_solana_test_client};
    use primitives::{Chain, testkit::signer_mock::TEST_SOLANA_SENDER};

    #[tokio::test]
    async fn test_solana_get_balance_coin() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = create_solana_test_client();
        let balance = client.get_balance_coin(TEST_SOLANA_SENDER.to_string()).await?;

        assert_eq!(balance.asset_id.chain, Chain::Solana);
        assert_eq!(balance.asset_id.token_id, None);
        assert!(balance.balance.available >= num_bigint::BigUint::from(0u32));

        Ok(())
    }

    #[tokio::test]
    async fn test_solana_get_balance_tokens() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = create_solana_test_client();
        let token_ids = vec![USDC_TOKEN_MINT.to_string(), USDT_TOKEN_MINT.to_string(), PYUSD_TOKEN_MINT.to_string()];

        let balances = client.get_balance_tokens(TEST_SOLANA_SENDER.to_string(), token_ids.clone()).await?;

        assert_eq!(balances.len(), token_ids.len());
        for (i, balance) in balances.iter().enumerate() {
            assert_eq!(balance.asset_id.chain, Chain::Solana);
            assert_eq!(balance.asset_id.token_id, Some(token_ids[i].clone()));
            assert!(balance.balance.available >= num_bigint::BigUint::from(0u32));
        }

        Ok(())
    }

    #[tokio::test]
    async fn test_solana_get_balance_staking() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = create_solana_test_client();
        let staking_balance = client.get_balance_staking(TEST_SOLANA_SENDER.to_string()).await?;

        if let Some(balance) = staking_balance {
            assert_eq!(balance.asset_id.chain, Chain::Solana);
            assert_eq!(balance.asset_id.token_id, None);
            assert!(balance.balance.staked > num_bigint::BigUint::from(0u32));
        }

        Ok(())
    }

    #[tokio::test]
    async fn test_solana_get_balance_assets() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = create_solana_test_client();
        let address = TEST_SOLANA_SENDER.to_string();
        let assets = client.get_balance_assets(address).await?.unwrap();

        for asset in assets {
            assert_eq!(asset.asset_id.chain, Chain::Solana);
            assert!(asset.balance.available > num_bigint::BigUint::from(0u32));
        }
        Ok(())
    }
}

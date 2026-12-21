use chain_traits::ChainTraits;
use gem_client::Client;
use gem_evm::rpc::EthereumClient;
use gem_jsonrpc::client::JsonRpcClient;
use gemstone::execution::{accepts_value, validate_execution};
use num_bigint::BigUint;
use primitives::{Chain, EVMChain, FeePriority, FeeRate, GasPriceType, TransactionInputType, TransactionLoadInput, TransactionLoadMetadata, TransactionPreloadInput, Wallet, WalletType, hex};

use super::{PreparedTransfer, WalletNetwork, http_client, near_public_key_reference, starknet_public_key_references};

impl WalletNetwork {
    pub async fn prepare_contract(&self, wallet: &Wallet, request: TransactionPreloadInput, value: BigUint, reviewed_price: Option<&GasPriceType>) -> Result<PreparedTransfer, String> {
        let chain = request.input_type.get_asset().chain();
        let url = self.active_url(chain);
        if EVMChain::from_chain(chain).is_none() {
            let provider = self.chain_factory.create_with_url(chain, url).map_err(|error| error.to_string())?;
            return crate::debug_log::during_broadcast(load_execution(self, provider.as_ref(), wallet, request, value)).await;
        }
        let client = EthereumClient::for_chain(JsonRpcClient::new(http_client(url.clone())), chain).ok_or("Select an EVM network")?;
        let provider = self.chain_factory.create_with_url(chain, url).map_err(|error| error.to_string())?;
        load_contract(&client, provider.as_ref(), wallet, request, value, reviewed_price).await
    }
}

async fn load_execution(network: &WalletNetwork, provider: &dyn ChainTraits, wallet: &Wallet, mut request: TransactionPreloadInput, value: BigUint) -> Result<PreparedTransfer, String> {
    let TransactionInputType::Generic { asset, extra, .. } = &request.input_type else {
        return Err("Expected a local execution".into());
    };
    let chain = asset.chain();
    let account = wallet.accounts.iter().find(|a| a.chain == chain && a.address == request.sender_address).ok_or("Wallet does not own sender")?;
    if wallet.wallet_type == WalletType::View || extra.to != request.destination_address || asset.id != chain.as_asset_id() || (!accepts_value(chain) && value != BigUint::ZERO) {
        return Err("Invalid execution context".into());
    }
    validate_execution(chain, &extra.to, extra.data.as_deref().ok_or("Missing call")?)?;
    let network_id = provider.get_chain_id().await.map_err(|_| "Could not verify RPC network")?;
    if network_id.as_deref() != Some(chain.network_id()) {
        return Err("RPC network does not match selected chain".into());
    }
    request.references = if chain == Chain::Starknet {
        starknet_public_key_references(account)
    } else {
        near_public_key_reference(wallet, account).into_iter().collect()
    };
    let (rates, metadata, balance) = tokio::join!(
        provider.get_transaction_fee_rates(request.input_type.clone()),
        provider.get_transaction_preload(request.clone()),
        provider.get_balance_coin(request.sender_address.clone())
    );
    let rates = rates.map_err(|_| "Could not load fee rates")?;
    let rate = FeeRate::find(&rates, FeePriority::Normal).or_else(|| rates.first()).ok_or("Missing fee rate")?;
    let mut load_input = TransactionLoadInput {
        input_type: request.input_type.clone(),
        sender_address: request.sender_address.clone(),
        destination_address: request.destination_address.clone(),
        value: value.clone(),
        gas_price: rate.gas_price_type.clone(),
        memo: None,
        is_max_value: false,
        metadata: metadata.map_err(|_| "Could not load sender or network state")?,
    };
    if chain == Chain::Cardano && network.store.exclude_frozen(chain, &request.sender_address, &mut load_input.metadata)? {
        return Err("Cannot verify all script inputs with frozen outputs".into());
    }
    let load_data = provider.get_transaction_load(load_input.clone()).await.map_err(|_| "Cannot prepare call. Check payload, account and RPC.")?;
    let fee = &load_data.fee;
    let cost = fee.fee.to_biguint().ok_or("Invalid fee")? + &value;
    let balance = balance.map_err(|_| "Cannot verify available balance")?;
    if fee.fee_asset != asset.id || balance.asset_id != asset.id || balance.balance.available < cost {
        return Err("Unexpected fee asset or insufficient available balance".into());
    }
    if matches!(load_data.metadata, TransactionLoadMetadata::Starknet { is_deployed: false, .. }) {
        return Err("Deploy this Starknet account first".into());
    }
    load_input.metadata = load_data.metadata.clone();
    gemstone::execution::execution_details(&load_input)?;
    Ok(PreparedTransfer {
        contract_method: None,
        utxo_plan: None,
        chain,
        asset: asset.clone(),
        from_address: request.sender_address,
        to_address: request.destination_address,
        value,
        memo: None,
        fee_priority: rate.priority,
        load_input,
        load_data,
    })
}

pub(super) fn same_context(a: &TransactionLoadMetadata, b: &TransactionLoadMetadata) -> bool {
    use TransactionLoadMetadata::*;
    match (a, b) {
        (Evm { chain_id: x, nonce: n, .. }, Evm { chain_id: y, nonce: m, .. }) => x == y && n == m,
        (Cosmos { chain_id: x, account_number: i, sequence: n }, Cosmos { chain_id: y, account_number: j, sequence: m }) => x == y && i == j && n == m,
        (
            Polkadot {
                genesis_hash: x,
                spec_version: i,
                transaction_version: t,
                sequence: n,
                ..
            },
            Polkadot {
                genesis_hash: y,
                spec_version: j,
                transaction_version: u,
                sequence: m,
                ..
            },
        ) => x == y && i == j && t == u && n == m,
        (
            Starknet {
                chain_id: x,
                nonce: n,
                class_hash: i,
                is_deployed: true,
                ..
            },
            Starknet {
                chain_id: y,
                nonce: m,
                class_hash: j,
                is_deployed: true,
                ..
            },
        ) => x == y && n == m && i == j,
        (Algorand { chain_id: x, block_hash: i, .. }, Algorand { chain_id: y, block_hash: j, .. }) => x == y && i == j,
        (Cardano { .. }, Cardano { .. }) => true,
        (Sui { message_bytes: x }, Sui { message_bytes: y }) => x == y,
        (Tron { .. }, Tron { .. }) | (Solana { .. }, Solana { .. }) | (InternetComputer { .. }, InternetComputer { .. }) => true,
        (Near { sequence: n, .. }, Near { sequence: m, .. })
        | (Ton { sequence: n, .. }, Ton { sequence: m, .. })
        | (Xrp { sequence: n, .. }, Xrp { sequence: m, .. })
        | (Stellar { sequence: n, .. }, Stellar { sequence: m, .. })
        | (Aptos { sequence: n, .. }, Aptos { sequence: m, .. }) => n == m,
        _ => false,
    }
}

async fn load_contract(client: &EthereumClient<impl Client + Clone>, provider: &dyn ChainTraits, wallet: &Wallet, request: TransactionPreloadInput, value: BigUint, reviewed_price: Option<&GasPriceType>) -> Result<PreparedTransfer, String> {
    let TransactionInputType::Generic { asset, extra, .. } = &request.input_type else {
        return Err("Expected a contract call".into());
    };
    let chain = asset.chain();
    let network = EVMChain::from_chain(chain).ok_or("Select an EVM network")?;
    if wallet.wallet_type == WalletType::View || !wallet.accounts.iter().any(|a| a.chain == chain && a.address == request.sender_address) {
        return Err("The selected wallet cannot sign for this sender".into());
    }
    if extra.to != request.destination_address || extra.data.as_ref().is_none_or(Vec::is_empty) {
        return Err("Invalid contract target or calldata".into());
    }
    if client.get_chain_id().await.map_err(|_| "Cannot verify RPC chain ID")? != network.chain_id() {
        return Err("RPC chain ID does not match the selected network".into());
    }
    let code = client.get_code(&extra.to).await.map_err(|_| "Could not check contract code")?;
    if code.strip_prefix("0x").and_then(|s| hex::decode(s).ok()).is_none_or(|bytes| bytes.is_empty()) {
        return Err("No contract code found at this address".into());
    }
    let (rates, metadata) = tokio::join!(provider.get_transaction_fee_rates(request.input_type.clone()), provider.get_transaction_preload(request.clone()));
    let rates = rates.map_err(|_| "Could not fetch gas prices")?;
    let rate = FeeRate::find(&rates, FeePriority::Normal).or_else(|| rates.first()).ok_or("No gas prices available")?;
    let gas_price = match (reviewed_price, rate.gas_price_type.base_fee()) {
        (Some(price @ GasPriceType::Eip1559 { .. }), Some(base)) if base <= price.total_fee() => price,
        _ => &rate.gas_price_type,
    };
    let mut load_input = TransactionLoadInput {
        input_type: request.input_type.clone(),
        sender_address: request.sender_address.clone(),
        destination_address: request.destination_address.clone(),
        value: value.clone(),
        gas_price: gas_price.clone(),
        memo: None,
        is_max_value: false,
        metadata: metadata.map_err(|_| "Could not fetch the account nonce")?,
    };
    let load_data = crate::debug_log::during_broadcast(provider.get_transaction_load(load_input.clone()))
        .await
        .map_err(|_| "Gas estimation failed. Check for a revert, insufficient funds or an RPC error.")?;
    if !matches!(load_data.metadata, TransactionLoadMetadata::Evm { chain_id, .. } if chain_id == network.chain_id()) {
        return Err("Unexpected contract signing network".into());
    }
    let fee = &load_data.fee;
    fee.gas_limit().map_err(|_| "Invalid contract gas limit")?;
    let cost = fee.fee.to_biguint().ok_or("Invalid network fee")? + &value;
    let sender = request.sender_address;
    let balance = match (&fee.fee_asset.token_id, chain) {
        (Some(token), Chain::Tempo) if value == BigUint::ZERO => provider
            .get_balance_tokens(sender.clone(), vec![token.clone()])
            .await
            .map_err(|_| "Cannot check Tempo fee balance")?
            .into_iter()
            .find(|balance| balance.asset_id == fee.fee_asset)
            .ok_or("Missing Tempo fee balance")?,
        (None, _) if fee.fee_asset == chain.as_asset_id() => provider.get_balance_coin(sender.clone()).await.map_err(|_| "Cannot check native balance")?,
        _ => return Err("Unexpected fee asset".into()),
    };
    if balance.balance.available < cost {
        return Err("Insufficient funds for contract value and network fee".into());
    }
    load_input.metadata = load_data.metadata.clone();
    Ok(PreparedTransfer {
        contract_method: None,
        utxo_plan: None,
        chain,
        asset: asset.clone(),
        from_address: sender,
        to_address: request.destination_address,
        value,
        memo: None,
        fee_priority: rate.priority,
        load_input,
        load_data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::ContractForm;
    use gem_client::testkit::MockClient;
    use gem_evm::rpc::EthereumProvider;
    use primitives::{
        Account, TransactionType,
        testkit::signer_mock::{TEST_PRIVATE_KEY, TEST_PRIVATE_KEY_ETHEREUM_ADDRESS},
    };
    use serde_json::{Value, json};

    #[test]
    fn execution_rechecks_sequence_network_and_resolved_bytes() {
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

    const SENDER: &str = TEST_PRIVATE_KEY_ETHEREUM_ADDRESS;
    const TARGET: &str = "0x2222222222222222222222222222222222222222";

    async fn prepare(chain_id: &'static str, code: &'static str, balance: &'static str) -> Result<PreparedTransfer, String> {
        simulate(EVMChain::Ethereum, chain_id, code, balance, "0x1", "0x2", None).await
    }

    async fn simulate(chain: EVMChain, chain_id: &'static str, code: &'static str, balance: &'static str, base: &'static str, tip: &'static str, review: Option<&PreparedTransfer>) -> Result<PreparedTransfer, String> {
        let rpc = MockClient::new().with_post(move |_, body| {
            let call: Value = serde_json::from_slice(body).unwrap();
            let result = match call["method"].as_str().unwrap() {
                "eth_chainId" => json!(chain_id),
                "eth_getCode" => {
                    assert_eq!(call["params"][0], TARGET);
                    json!(code)
                }
                "eth_feeHistory" => json!({"oldestBlock":"0x1","reward":[[tip,tip]],"baseFeePerGas":[base],"gasUsedRatio":[0.5]}),
                "eth_getTransactionCount" => json!("0x7"),
                "eth_estimateGas" => {
                    assert_eq!(call["params"][0], json!({"from":SENDER, "to":TARGET, "value":"0x1", "data":"0xd0e30db0"}));
                    json!("0x10000")
                }
                "eth_getBalance" => json!(balance),
                other => panic!("Unexpected method {other}"),
            };
            Ok(serde_json::to_vec(&json!({"jsonrpc":"2.0","id":call["id"],"result":result})).unwrap())
        });
        let client = EthereumClient::new(JsonRpcClient::new(rpc), chain);
        let provider = EthereumProvider::new_rpc_only(client.clone());
        let wallet = Wallet::mock_with_accounts(vec![Account::mock(chain.to_chain(), SENDER)]);
        let mut form = ContractForm::new(chain.to_chain(), SENDER.into());
        form.target = TARGET.into();
        form.data = "0xd0e30db0".into();
        form.value = "0.000000000000000001".into();
        let (request, value) = form.request()?;
        load_contract(&client, &provider, &wallet, request, value, review.map(|r| &r.load_input.gas_price)).await
    }

    #[tokio::test]
    async fn contract_recheck_keeps_bnb_fee_caps_when_tip_suggestions_move() {
        let quote = |base, tip, review| simulate(EVMChain::SmartChain, "0x38", "0x6000", "0xde0b6b3a7640000", base, tip, review);
        let review = quote("0x0", "0x3b9aca00", None).await.unwrap();
        let fresh = quote("0x0", "0x77359400", Some(&review)).await.unwrap();
        assert!(review.matches_review(&fresh));
        assert_eq!(fresh.signer_input().fee.gas_price_type, review.load_data.fee.gas_price_type);
        let expensive = quote("0x100000000", "0x77359400", Some(&review)).await.unwrap();
        assert!(!review.matches_review(&expensive));
    }

    #[tokio::test]
    async fn contract_checks_network_code_and_funds_before_review() {
        assert!(prepare("0x38", "0x6000", "0x0").await.unwrap_err().contains("chain ID"));
        assert!(prepare("0x1", "0x", "0x0").await.unwrap_err().contains("No contract code"));
        assert!(prepare("0x1", "0x6000", "0x1").await.unwrap_err().contains("Insufficient funds"));
        let review = prepare("0x1", "0x6000", "0xde0b6b3a7640000").await.unwrap();
        let input = review.signer_input();
        let call = gem_evm::transaction_params::transaction_call(&input).unwrap();
        assert_eq!(call.to, TARGET);
        assert_eq!(call.value, 1u64.into());
        assert_eq!(call.data, [0xd0, 0xe3, 0x0d, 0xb0]);
        assert_eq!(input.metadata.get_sequence().unwrap(), 7);
        let signed = gemstone::signer::ChainTransactionSigner::new(Chain::Ethereum).sign_input(input, zeroize::Zeroizing::new(TEST_PRIVATE_KEY.to_vec())).unwrap();
        assert_eq!(signed.len(), 1);
        assert_eq!(signed[0].transaction_type, TransactionType::SmartContractCall);
        assert_eq!(signed[0].sequence, Some(7));
        assert!(review.matches_review(&review));
        let mut changed = review.clone();
        changed.load_input.metadata = TransactionLoadMetadata::mock_evm(8, 1);
        assert!(!review.matches_review(&changed));
        changed.load_input.metadata = TransactionLoadMetadata::mock_evm(7, 56);
        assert!(!review.matches_review(&changed));
        let mut changed = review.clone();
        let TransactionInputType::Generic { extra, .. } = &mut changed.load_input.input_type else { panic!() };
        extra.data = Some(vec![0xff]);
        assert!(!review.matches_review(&changed));
    }
}

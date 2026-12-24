use super::{HistoryFetch, HistoryRequest, LIMIT, LookupError, WalletNetwork, checked_transaction, http_client, resolve, valid_hash};
use gem_client::ClientExt;
use gem_tron::{
    address::TronAddress,
    models::{Transaction as TronTransaction, TronContractType},
    rpc::{TronClient, constants::ERC20_TRANSFER_EVENT_SIGNATURE},
};
use num_bigint::BigUint;
use primitives::{Address, AssetId, Chain, DateTime, Transaction, TransactionIdRequest, TransactionState, TransactionType};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Page<T> {
    success: bool,
    data: Vec<T>,
}

#[derive(Deserialize)]
struct Native {
    block_timestamp: i64,
    #[serde(flatten)]
    transaction: TronTransaction,
}

#[derive(Deserialize)]
struct TokenInfo {
    address: String,
}

#[derive(Deserialize)]
struct Token {
    transaction_id: String,
    block_timestamp: i64,
    token_info: TokenInfo,
    r#type: String,
    from: String,
    to: String,
    value: String,
}

#[derive(Default)]
struct Transfers(BTreeMap<(String, String, String), (DateTime, BigUint)>);

impl Transfers {
    fn add(&mut self, hash: String, time: DateTime, from: String, to: String, value: BigUint) {
        self.0.entry((hash, from, to)).or_insert_with(|| (time, BigUint::default())).1 += value;
    }

    fn finish(self, asset: &AssetId, address: &str, expected: Option<&str>) -> Result<HistoryFetch, String> {
        let mut rows = Vec::new();
        for ((hash, from, to), (time, value)) in self.0 {
            if !valid_address(&from) || !valid_address(&to) {
                return Err("Invalid TRON transfer address".into());
            }
            let tx = Transaction::new(
                hash,
                asset.clone(),
                from,
                to,
                None,
                TransactionType::Transfer,
                TransactionState::Confirmed,
                BigUint::default(),
                Chain::Tron.as_asset_id(),
                value,
                None,
                None,
                time,
            );
            rows.push(checked_transaction(asset, address, expected, tx).map_err(LookupError::message)?);
        }
        if expected.is_some() && rows.is_empty() {
            return Err("No matching TRC-20 transfer in this transaction".into());
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.created_at));
        Ok(HistoryFetch { rows, ..Default::default() })
    }
}

fn valid_address(value: &str) -> bool {
    value.len() == 34 && TronAddress::parse(value).is_ok_and(|a| a.encode() == value)
}

async fn page<T: serde::de::DeserializeOwned + Send>(node: &str, path: &str) -> Result<Vec<T>, String> {
    let base = match node.trim_end_matches('/') {
        "https://api.frankfurt.trongrid.io" => "https://api.frankfurt.trongrid.io",
        _ => "https://api.trongrid.io",
    };
    let page: Page<T> = http_client(base.into()).get(path).await.map_err(|e| format!("TronGrid history failed · {}", crate::debug_log::client_error_reason(&e)))?;
    if !page.success {
        return Err("TronGrid history unavailable".into());
    }
    Ok(page.data)
}

async fn fetch(node: &str, address: &str, contract: Option<&str>) -> Result<Transfers, String> {
    let path = format!("/v1/accounts/{address}/transactions");
    if let Some(contract) = contract {
        let path = format!("{path}/trc20?only_confirmed=true&limit={LIMIT}&contract_address={contract}");
        token_transfers(page(node, &path).await?, contract)
    } else {
        let path = format!("{path}?only_confirmed=true&limit={LIMIT}");
        native_transfers(page(node, &path).await?)
    }
}

fn token_transfers(transactions: Vec<Token>, contract: &str) -> Result<Transfers, String> {
    let mut rows = Transfers::default();
    for tx in transactions.into_iter().take(LIMIT) {
        if tx.token_info.address != contract || tx.r#type != "Transfer" {
            continue;
        }
        rows.add(tx.transaction_id, DateTime::from_timestamp_millis(tx.block_timestamp), tx.from, tx.to, tx.value.parse().map_err(|_| "Invalid TRC-20 amount")?);
    }
    Ok(rows)
}

fn native_transfers(transactions: Vec<Native>) -> Result<Transfers, String> {
    let mut rows = Transfers::default();
    for entry in transactions.into_iter().take(LIMIT) {
        let tx = entry.transaction;
        if tx.ret.first().is_none_or(|ret| ret.contract_ret != "SUCCESS") {
            continue;
        }
        for contract in tx.raw_data.contract {
            let data = contract.parameter.value;
            let (to, value) = match contract.contract_type {
                Some(TronContractType::Transfer) => (data.to_address, data.amount),
                Some(TronContractType::TriggerSmart) if data.call_value.unwrap_or_default() > 0 => (data.contract_address, data.call_value),
                _ => continue,
            };
            rows.add(
                tx.transaction_id.clone(),
                DateTime::from_timestamp_millis(entry.block_timestamp),
                data.owner_address.ok_or("Missing TRX sender")?,
                to.ok_or("Missing TRX recipient")?,
                value.ok_or("Missing TRX value")?.into(),
            );
        }
    }
    Ok(rows)
}

async fn token_by_hash(node: String, hash: &str, contract: &str, address: &str) -> Result<Transfers, String> {
    let receipt = TronClient::new(http_client(node))
        .get_transaction_receipt(hash.into())
        .await
        .map_err(|e| LookupError::rpc(e.as_ref()).message())?
        .ok_or("TRON receipt unavailable")?;
    if receipt.id != hash || receipt.is_failed() || receipt.block_number <= 0 {
        return Err("Mismatched or unsuccessful TRON receipt".into());
    }
    let mut rows = Transfers::default();
    for log in receipt.log.unwrap_or_default() {
        if log.address.is_none_or(|token| token.encode() != contract) {
            continue;
        }
        let Some([event, from, to]) = log.topics.as_deref() else { continue };
        if event != ERC20_TRANSFER_EVENT_SIGNATURE {
            continue;
        }
        let party = |topic: &str| {
            TronAddress::from_topic(topic)
                .filter(|addr| addr.abi_address_parameter().eq_ignore_ascii_case(topic))
                .map(|addr| addr.encode())
                .ok_or("Invalid TRC-20 transfer topic")
        };
        let (from, to) = (party(from)?, party(to)?);
        if from != address && to != address {
            continue;
        }
        let value = log.data.filter(|word| word.len() == 64).and_then(|word| BigUint::parse_bytes(word.as_bytes(), 16)).ok_or("Invalid TRC-20 value")?;
        rows.add(hash.into(), receipt.block_time_stamp, from, to, value);
    }
    Ok(rows)
}

pub(super) async fn history(network: &WalletNetwork, asset: &AssetId, address: &str, request: HistoryRequest) -> Result<HistoryFetch, String> {
    let contract = asset.token_id.as_deref();
    if !valid_address(address) || contract.is_some_and(|id| !valid_address(id)) {
        return Err("Invalid TRON address or contract".into());
    }
    let node = network.active_url(Chain::Tron);
    let HistoryRequest::Hash(hash) = request else {
        return fetch(&node, address, contract).await?.finish(asset, address, None);
    };
    let hash = hash.to_ascii_lowercase();
    if !valid_hash(Chain::Tron, &hash) {
        return Err("Invalid TRON transaction hash".into());
    }
    if let Some(contract) = contract {
        return token_by_hash(node, &hash, contract, address).await?.finish(asset, address, Some(&hash));
    }
    let provider = network.provider(Chain::Tron).map_err(|_| "TRON RPC setup failed")?;
    let row = resolve(network, provider.as_ref(), asset, address, TransactionIdRequest::new(Chain::Tron, hash, None)).await.map_err(LookupError::message)?;
    if row.transaction_type == TransactionType::SmartContractCall && row.value == BigUint::default() {
        return Err(LookupError::DifferentAsset.message());
    }
    Ok(HistoryFetch { rows: vec![row], ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::asset_constants::TRON_USDT_TOKEN_ID;
    use serde_json::json;

    const USER: &str = "TFdTEn9dJuqh351y8fyJ3eMmghFsZNwakb";
    const OTHER: &str = "TBKwjUtXVsX1r724C1V52nocBgtioDjx9u";

    #[test]
    fn native_history_excludes_token_calls_and_failed_payments() {
        let entry = |kind: &str, state: &str| {
            serde_json::from_value(json!({
                "txID":"ab".repeat(32),"block_timestamp":1782320547000_i64,"ret":[{"contractRet":state}],
                "raw_data":{"contract":[{"type":kind,"parameter":{"type_url":kind,"value":{
                    "owner_address":OTHER,"to_address":USER,"amount":1200,"contract_address":TRON_USDT_TOKEN_ID
                }}}]}
            }))
            .unwrap()
        };
        let records = vec![
            entry("TransferContract", "SUCCESS"),
            entry("TransferAssetContract", "SUCCESS"),
            entry("TriggerSmartContract", "SUCCESS"),
            entry("TransferContract", "REVERT"),
        ];
        let rows = native_transfers(records).unwrap().finish(&Chain::Tron.as_asset_id(), USER, None).unwrap().rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value, 1200u32.into());
        assert_eq!(rows[0].direction, primitives::TransactionDirection::Incoming);
    }

    #[test]
    fn token_history_checks_contract_parties_and_hash() {
        let hash = "ab".repeat(32);
        let transfer = |kind: &str, contract: &str, from: &str, to: &str| Token {
            transaction_id: hash.clone(),
            block_timestamp: 1782320547000,
            token_info: TokenInfo { address: contract.into() },
            r#type: kind.into(),
            from: from.into(),
            to: to.into(),
            value: "7".into(),
        };
        let token = TRON_USDT_TOKEN_ID;
        let asset = AssetId::token(Chain::Tron, token);
        let records = vec![
            transfer("Transfer", token, USER, OTHER),
            transfer("Transfer", token, USER, OTHER),
            transfer("Transfer", token, OTHER, USER),
            transfer("Approval", token, OTHER, USER),
            transfer("Transfer", OTHER, OTHER, USER),
        ];
        let rows = token_transfers(records, token).unwrap().finish(&asset, USER, Some(&hash)).unwrap().rows;
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|row| row.from == USER && row.value == 14u32.into()));
        assert!(rows.iter().any(|row| row.to == USER && row.value == 7u32.into()));
        let payment = || token_transfers(vec![transfer("Transfer", token, USER, OTHER)], token).unwrap();
        assert!(payment().finish(&asset, token, None).is_err());
        assert!(payment().finish(&asset, USER, Some(&"cd".repeat(32))).is_err());
        assert!(!valid_address("bad&limit=100"));
    }
}

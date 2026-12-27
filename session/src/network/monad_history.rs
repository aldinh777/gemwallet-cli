use super::http_client;
use gem_client::Client;
use gem_evm::address::ethereum_address_checksum;
use gem_jsonrpc::{JsonRpcClient, types::ToJsonRpcRequest};
use num_bigint::BigUint;
use primitives::{Chain, Transaction, TransactionType};
use serde::Deserialize;
use serde_json::{Value, json};

enum Trace<'a> {
    Block(u64),
    Transaction(&'a str),
}

impl ToJsonRpcRequest for Trace<'_> {
    fn method(&self) -> &'static str {
        match self {
            Self::Block(_) => "debug_traceBlockByNumber",
            Self::Transaction(_) => "debug_traceTransaction",
        }
    }

    fn params(&self) -> Value {
        let id = match self {
            Self::Block(height) => format!("0x{height:x}"),
            Self::Transaction(hash) => hash.to_string(),
        };
        json!([id, {"tracer":"callTracer"}])
    }
}

#[derive(Deserialize)]
struct TracedTransaction {
    #[serde(rename = "txHash")]
    hash: String,
    result: Call,
}

#[derive(Deserialize)]
struct Call {
    #[serde(rename = "type")]
    kind: String,
    from: String,
    to: Option<String>,
    value: Option<String>,
    error: Option<String>,
    #[serde(default)]
    calls: Vec<Call>,
}

impl Call {
    fn payout(&self, address: &str) -> Option<(String, BigUint)> {
        if self.error.is_some() {
            return None;
        }
        let mut sender = None;
        let mut amount = BigUint::default();
        let mut calls: Vec<_> = self.calls.iter().collect();
        while let Some(call) = calls.pop() {
            if call.error.is_some() {
                continue;
            }
            calls.extend(&call.calls);
            if call.kind != "CALL" || !call.to.as_deref().is_some_and(|to| to.eq_ignore_ascii_case(address)) || call.from.eq_ignore_ascii_case(address) {
                continue;
            }
            let Some(value) = &call.value else { continue };
            let hex = value.strip_prefix("0x")?;
            if hex.len() > 64 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let value = BigUint::parse_bytes(hex.as_bytes(), 16)?;
            if value == BigUint::default() {
                continue;
            }
            let from = ethereum_address_checksum(&call.from).ok()?;
            // A saved history row has a single sender per hash.
            if sender.as_ref().is_some_and(|previous| previous != &from) {
                return None;
            }
            sender = Some(from);
            amount += value;
        }
        Some((sender?, amount))
    }
}

pub(super) async fn payout_hashes<C: Client + Clone>(rpc: &JsonRpcClient<C>, number: u64, address: &str) -> Result<Vec<String>, String> {
    let traces: Vec<TracedTransaction> = rpc.request(Trace::Block(number)).await.map_err(super::evm_history::rpc_error)?;
    Ok(traces.into_iter().filter(|trace| trace.result.payout(address).is_some()).map(|trace| trace.hash).collect())
}

pub(super) async fn received_mon(node: String, address: &str, parent: &Transaction) -> Result<Transaction, String> {
    let rpc = JsonRpcClient::new(http_client(node));
    let trace: Call = rpc.request(Trace::Transaction(parent.hash())).await.map_err(super::evm_history::rpc_error)?;
    let (from, value) = trace.payout(address).ok_or("No successful MON payment to this address in the transaction")?;
    let mon = Chain::Monad.as_asset_id();
    Ok(Transaction::new(
        parent.hash().into(),
        mon,
        from,
        address.into(),
        None,
        TransactionType::Transfer,
        parent.state,
        parent.fee.clone(),
        parent.fee_asset_id.clone(),
        value,
        None,
        None,
        parent.created_at,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_successful_internal_mon_payments() {
        let recipient = "0x0000000000000000000000000000000000000002";
        let sender = "0x0000000000000000000000000000000000000001";
        let payout = json!({"type":"CALL","from":sender,"to":recipient,"value":"0x5"});
        let mut root: Call = serde_json::from_value(json!({"type":"CALL","from":sender,"calls":[
            payout, payout,
            {"type":"DELEGATECALL","from":sender,"to":recipient,"value":"0x99"},
            {"type":"CALL","from":sender,"error":"execution reverted","calls":[payout]}
        ]}))
        .unwrap();
        assert_eq!(root.payout(recipient), Some((sender.to_string(), 10u32.into())));
        assert_eq!(root.payout(sender), None);
        root.error = Some("reverted".into());
        assert_eq!(root.payout(recipient), None);
    }
}

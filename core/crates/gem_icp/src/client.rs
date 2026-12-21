use std::collections::HashMap;
use std::error::Error;

use gem_client::{CONTENT_TYPE, Client, ClientExt, ContentType};
use num_bigint::BigUint;
use primitives::hex;

use crate::candid_cbor::{CborValue, decode_cbor, decode_transfer_reply, map_lookup, tree_lookup, unwrap_tag};
use crate::model::{
    RosettaAccountIdentifier, RosettaBalanceRequest, RosettaBalanceResponse, RosettaBlock, RosettaBlockIndexIdentifier, RosettaBlockRequest, RosettaBlockResponse, RosettaNetworkIdentifier, RosettaNetworkStatusRequest,
    RosettaNetworkStatusResponse, RosettaSearchTransactionsRequest, RosettaSearchTransactionsResponse, RosettaTransactionEntry, RosettaTransactionIdentifier,
};

const LEDGER_CALL_PATH: &str = "/api/v2/canister/ryjl3-tyaaa-aaaaa-aaaba-cai/call";
const LEDGER_READ_STATE_PATH: &str = "/api/v2/canister/ryjl3-tyaaa-aaaaa-aaaba-cai/read_state";

#[derive(Debug, Clone)]
pub struct IcpClient<C: Client + Clone> {
    client: C,
    ic0_client: C,
}

impl<C: Client + Clone> IcpClient<C> {
    pub fn new(client: C, ic0_client: C) -> Self {
        Self { client, ic0_client }
    }

    pub(crate) async fn ledger_network(&self) -> Result<Option<String>, Box<dyn Error + Sync + Send>> {
        let response: crate::model::RosettaNetworkList = self.client.post("/network/list", &serde_json::json!({})).await?;
        let expected = RosettaNetworkIdentifier::default();
        Ok(response.network_identifiers.into_iter().find(|id| id.blockchain == expected.blockchain && id.network == expected.network).map(|id| id.network))
    }

    pub async fn network_status(&self) -> Result<RosettaNetworkStatusResponse, Box<dyn Error + Sync + Send>> {
        let req = RosettaNetworkStatusRequest {
            network_identifier: RosettaNetworkIdentifier::default(),
        };
        Ok(self.client.post("/network/status", &req).await?)
    }

    pub async fn get_balance(&self, address: &str) -> Result<BigUint, Box<dyn Error + Sync + Send>> {
        let req = RosettaBalanceRequest {
            network_identifier: RosettaNetworkIdentifier::default(),
            account_identifier: RosettaAccountIdentifier { address: address.to_string() },
        };
        let res: RosettaBalanceResponse = self.client.post("/account/balance", &req).await?;
        let amount = res.balances.into_iter().next().and_then(|b| b.value.parse::<BigUint>().ok()).unwrap_or(BigUint::ZERO);
        Ok(amount)
    }

    pub async fn search_transactions_by_account(&self, address: &str, limit: Option<usize>) -> Result<Vec<RosettaTransactionEntry>, Box<dyn Error + Sync + Send>> {
        let req = RosettaSearchTransactionsRequest {
            network_identifier: RosettaNetworkIdentifier::default(),
            account_identifier: Some(RosettaAccountIdentifier { address: address.to_string() }),
            transaction_identifier: None,
            limit: Some(limit.unwrap_or(20).min(100) as u64),
        };
        let res: RosettaSearchTransactionsResponse = self.client.post("/search/transactions", &req).await?;
        Ok(res.transactions)
    }

    pub async fn search_transaction_by_hash(&self, hash: &str) -> Result<Option<RosettaTransactionEntry>, Box<dyn Error + Sync + Send>> {
        let req = RosettaSearchTransactionsRequest {
            network_identifier: RosettaNetworkIdentifier::default(),
            account_identifier: None,
            transaction_identifier: Some(RosettaTransactionIdentifier { hash: hash.to_string() }),
            limit: Some(1),
        };
        let res: RosettaSearchTransactionsResponse = self.client.post("/search/transactions", &req).await?;
        Ok(res.transactions.into_iter().next())
    }

    pub async fn get_block(&self, index: u64) -> Result<Option<RosettaBlock>, Box<dyn Error + Sync + Send>> {
        let req = RosettaBlockRequest {
            network_identifier: RosettaNetworkIdentifier::default(),
            block_identifier: RosettaBlockIndexIdentifier { index },
        };
        let res: RosettaBlockResponse = self.client.post("/block", &req).await?;
        Ok(res.block)
    }

    pub async fn submit_call(&self, canister: Option<&str>, call_envelope_hex: &str) -> Result<(), Box<dyn Error + Sync + Send>> {
        let mut headers = HashMap::new();
        headers.insert(CONTENT_TYPE.to_string(), ContentType::ApplicationCbor.as_str().to_string());
        let body = call_envelope_hex.to_string();
        let path = if let Some(id) = canister {
            crate::address::canister_bytes(id)?;
            format!("/api/v2/canister/{id}/call")
        } else {
            LEDGER_CALL_PATH.into()
        };
        let _ = self.ic0_client.post_text(&path, &body, headers).await?;
        Ok(())
    }

    pub async fn read_state(&self, read_state_envelope_hex: &str) -> Result<Vec<u8>, Box<dyn Error + Sync + Send>> {
        let mut headers = HashMap::new();
        headers.insert(CONTENT_TYPE.to_string(), ContentType::ApplicationCbor.as_str().to_string());
        let body = read_state_envelope_hex.to_string();
        Ok(self.ic0_client.post_bytes(LEDGER_READ_STATE_PATH, &body, headers).await?)
    }
}

pub(crate) fn parse_read_state_transfer_status(response_cbor: &[u8], request_id_hex: &str) -> Result<Option<Result<u64, String>>, String> {
    let request_id = hex::decode(request_id_hex).map_err(|e| format!("invalid request_id hex: {e}"))?;
    let outer = decode_cbor(response_cbor)?;
    let cert_bytes = match map_lookup(&outer, "certificate").map(unwrap_tag) {
        Some(CborValue::Bytes(bytes)) => bytes,
        _ => return Err("IC read_state missing certificate bytes".to_string()),
    };
    let cert = decode_cbor(cert_bytes)?;
    let tree = map_lookup(&cert, "tree").ok_or("IC certificate missing tree")?;

    let status_bytes = match tree_lookup(tree, &[b"request_status", request_id.as_slice(), b"status"]) {
        Some(b) => b,
        None => return Ok(None),
    };
    let status = std::str::from_utf8(status_bytes).map_err(|_| "invalid UTF-8 in request status")?;

    match status {
        "replied" => {
            let reply = tree_lookup(tree, &[b"request_status", request_id.as_slice(), b"reply"]).ok_or("IC replied certificate missing reply bytes")?;
            Ok(Some(decode_transfer_reply(reply)?))
        }
        "rejected" => {
            let msg = tree_lookup(tree, &[b"request_status", request_id.as_slice(), b"reject_message"])
                .and_then(|b| std::str::from_utf8(b).ok())
                .unwrap_or("ICP call rejected")
                .to_string();
            Ok(Some(Err(msg)))
        }
        "received" | "processing" => Ok(None),
        other => Ok(Some(Err(format!("unexpected IC request status: {other}")))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candid_cbor::{encode_cbor_value, write_leb128_u64};

    #[tokio::test]
    async fn ledger_network_requires_the_icp_ledger() {
        use gem_client::testkit::MockClient;
        for (blockchain, network, expected) in [("Internet Computer", "00000000000000020101", true), ("Other", "00000000000000020101", false), ("Internet Computer", "other", false)] {
            let client = MockClient::new().with_post(move |path, _| {
                assert_eq!(path, "/network/list");
                Ok(serde_json::to_vec(&serde_json::json!({"network_identifiers": [{"blockchain": blockchain, "network": network}]})).unwrap())
            });
            assert_eq!(IcpClient::new(client, MockClient::new()).ledger_network().await.unwrap().is_some(), expected);
        }
    }

    fn make_certificate(tree: CborValue) -> Vec<u8> {
        let cert = CborValue::Map(vec![(CborValue::Text("tree".to_string()), tree)]);
        let mut cert_bytes = Vec::new();
        encode_cbor_value(&mut cert_bytes, &cert);
        let outer = CborValue::Map(vec![(CborValue::Text("certificate".to_string()), CborValue::Bytes(cert_bytes))]);
        let mut out = Vec::new();
        encode_cbor_value(&mut out, &outer);
        out
    }

    fn tree_fork(left: CborValue, right: CborValue) -> CborValue {
        CborValue::Array(vec![CborValue::Unsigned(1), left, right])
    }

    fn tree_labeled(label: &[u8], child: CborValue) -> CborValue {
        CborValue::Array(vec![CborValue::Unsigned(2), CborValue::Bytes(label.to_vec()), child])
    }

    fn tree_leaf(data: &[u8]) -> CborValue {
        CborValue::Array(vec![CborValue::Unsigned(3), CborValue::Bytes(data.to_vec())])
    }

    fn candid_ok_u64(val: u64) -> Vec<u8> {
        // Variant { Ok (0x453c): nat64, Err (0x34bf45): null }
        let mut out = Vec::from(*b"DIDL\x01\x6b\x02");
        write_leb128_u64(&mut out, 0x453c);
        out.push(0x78); // nat64
        write_leb128_u64(&mut out, 0x0034_bf45);
        out.push(0x71); // -15 = null
        out.extend_from_slice(&[0x01, 0x00, 0x00]); // 1 value, type 0, variant idx 0
        out.extend_from_slice(&val.to_le_bytes());
        out
    }

    fn candid_err_insufficient_funds() -> Vec<u8> {
        // Type 0: Err variant with InsufficientFunds (0xfab6ce6b)
        // Type 1: Result variant { Ok: nat64, Err: Type 0 }
        let mut out = Vec::from(*b"DIDL\x02\x6b\x01");
        write_leb128_u64(&mut out, 0xfab6_ce6b);
        out.push(0x71); // null
        out.extend_from_slice(&[0x6b, 0x02]);
        write_leb128_u64(&mut out, 0x453c);
        out.push(0x78);
        write_leb128_u64(&mut out, 0x0034_bf45);
        out.push(0x00);
        out.extend_from_slice(&[0x01, 0x01, 0x01, 0x00]); // 1 value of type 1, Err(idx 1), InsufficientFunds(idx 0)
        out
    }

    #[test]
    fn test_parse_read_state_replied_ok_and_err() {
        let req_id = [0x11u8; 32];
        let req_hex = hex::encode(req_id);

        let reply_tree = tree_labeled(
            b"request_status",
            tree_labeled(&req_id, tree_fork(tree_labeled(b"status", tree_leaf(b"replied")), tree_labeled(b"reply", tree_leaf(&candid_ok_u64(40_839_483))))),
        );
        let parsed = parse_read_state_transfer_status(&make_certificate(reply_tree), &req_hex).unwrap();
        assert_eq!(parsed, Some(Ok(40_839_483)));

        let err_tree = tree_labeled(
            b"request_status",
            tree_labeled(&req_id, tree_fork(tree_labeled(b"status", tree_leaf(b"replied")), tree_labeled(b"reply", tree_leaf(&candid_err_insufficient_funds())))),
        );
        let parsed_err = parse_read_state_transfer_status(&make_certificate(err_tree), &req_hex).unwrap();
        assert!(matches!(parsed_err, Some(Err(msg)) if msg.contains("InsufficientFunds")));

        let rej_tree = tree_labeled(
            b"request_status",
            tree_labeled(&req_id, tree_fork(tree_labeled(b"status", tree_leaf(b"rejected")), tree_labeled(b"reject_message", tree_leaf(b"Invalid signature")))),
        );
        let parsed_rej = parse_read_state_transfer_status(&make_certificate(rej_tree), &req_hex).unwrap();
        assert_eq!(parsed_rej, Some(Err("Invalid signature".to_string())));
    }
}

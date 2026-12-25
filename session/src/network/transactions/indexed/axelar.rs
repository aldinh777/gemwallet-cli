use super::*;
use gem_client::Client;
use gem_cosmos::{
    models::{TransactionResponse, TransactionResponseData, TransactionResponseTx},
    provider::transactions_mapper::map_transaction,
};
use gem_encoding::{decode_base64, encode_base64};
use primitives::chain_cosmos::CosmosChain;
use serde_json::Value;

#[derive(Deserialize)]
struct Page {
    data: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    txhash: String,
    code: i64,
    timestamp: i64,
    tx: Value,
}

#[derive(Deserialize)]
struct Packet {
    sequence: String,
    source_channel: String,
    destination_channel: String,
    source_port: String,
    destination_port: String,
    data: String,
}

#[derive(Deserialize)]
struct PacketData {
    denom: String,
    amount: String,
    sender: String,
    receiver: String,
}

#[derive(Deserialize)]
struct Commitment {
    acknowledgement: String,
}

impl Packet {
    async fn received(self, node: &impl Client, address: &str) -> Result<Option<TransactionAssetTransfer>, String> {
        if self.source_port != "transfer" || self.destination_port != "transfer" {
            return Ok(None);
        }
        let Some(data) = decode_base64(&self.data).ok().and_then(|bytes| serde_json::from_slice::<PacketData>(&bytes).ok()) else {
            return Ok(None);
        };
        // Only packets returning the native coin remove the source channel prefix.
        if data.receiver != address || data.denom != format!("transfer/{}/uaxl", self.source_channel) {
            return Ok(None);
        }
        let channel = self.destination_channel.strip_prefix("channel-").and_then(|s| s.parse::<u64>().ok()).ok_or("Invalid IBC channel")?;
        let sequence = self.sequence.parse::<u64>().map_err(|_| "Invalid IBC sequence")?;
        let path = format!("/ibc/core/channel/v1/channels/channel-{channel}/ports/transfer/packet_acks/{sequence}");
        let ack: Commitment = node.get(&path).await.map_err(|e| client_error_reason(&e))?;
        // Successful execution of MsgRecvPacket can still write an error acknowledgement.
        if ack.acknowledgement != encode_base64(&gem_hash::sha2::sha256(br#"{"result":"AQ=="}"#)) {
            return Ok(None);
        }
        Ok(Some(TransactionAssetTransfer {
            asset_id: Chain::Axelar.as_asset_id(),
            from: data.sender,
            to: data.receiver,
            value: data.amount.parse().map_err(|_| "Invalid IBC amount")?,
        }))
    }
}

impl Entry {
    async fn resolve(self, node: &impl Client, address: &str) -> Result<Option<Transaction>, String> {
        if self.code != 0 {
            return Ok(None);
        }
        let mut transfers = Vec::new();
        let mut outgoing = false;
        for msg in self.tx["body"]["messages"].as_array().ok_or("Missing Axelar messages")? {
            match msg["@type"].as_str() {
                Some("/ibc.applications.transfer.v1.MsgTransfer") if msg["sender"] == address && msg["token"]["denom"] == "uaxl" => {
                    outgoing = true;
                    transfers.push(TransactionAssetTransfer {
                        asset_id: Chain::Axelar.as_asset_id(),
                        from: address.into(),
                        to: msg["receiver"].as_str().ok_or("Missing IBC receiver")?.into(),
                        value: msg["token"]["amount"].as_str().and_then(|s| s.parse().ok()).ok_or("Invalid IBC amount")?,
                    });
                }
                Some("/ibc.core.channel.v1.MsgRecvPacket") => {
                    let packet: Packet = serde_json::from_value(msg["packet"].clone()).map_err(|_| "Invalid IBC packet")?;
                    transfers.extend(packet.received(node, address).await?);
                }
                _ => {}
            }
        }
        if transfers.is_empty() {
            return self.transaction();
        }
        // The relayer pays for packet delivery on the receiving chain.
        let fee = &self.tx["auth_info"]["fee"]["amount"][0];
        let amount = if outgoing { fee["amount"].as_str().unwrap_or("0") } else { "0" };
        let mut tx = transfer(self.txhash, DateTime::from_timestamp_millis(self.timestamp), amount, transfers)?;
        if outgoing
            && let Some(denom) = fee["denom"].as_str()
            && denom != "uaxl"
        {
            tx.fee_asset_id = AssetId::token(Chain::Axelar, denom);
        }
        Ok(Some(tx))
    }

    fn transaction(self) -> Result<Option<Transaction>, String> {
        let tx: TransactionResponseTx = serde_json::from_value(self.tx).map_err(|_| "Invalid Axelar transaction")?;
        let tx_response = TransactionResponseData {
            code: self.code,
            txhash: self.txhash,
            timestamp: DateTime::from_timestamp_millis(self.timestamp),
            // Axelarscan returns SDK messages without the full event stream.
            events: Vec::new(),
        };
        Ok(map_transaction(CosmosChain::Axelar, TransactionResponse { tx, tx_response }))
    }
}

pub(super) async fn lookup(node: String, address: &str, hash: Option<&str>) -> Result<Vec<Transaction>, String> {
    let query = match hash {
        Some(hash) => format!("txHash={hash}&size=1"),
        None => format!("address={address}&size={LIMIT}"),
    };
    let page: Page = http_client("https://api.axelarscan.io".into()).get(&format!("/api/searchTransactions?{query}")).await.map_err(|e| client_error_reason(&e))?;
    let node = http_client(node);
    let mut rows = Vec::new();
    for entry in page.data.into_iter().take(LIMIT) {
        rows.extend(entry.resolve(&node, address).await?);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(messages: Value) -> Entry {
        Entry {
            code: 0,
            txhash: "AB".repeat(32),
            timestamp: 1798185624000,
            tx: json!({"body":{"messages":messages,"memo":""},"auth_info":{"fee":{"amount":[{"denom":"uaxl","amount":"25"}],"gas_limit":"200000"}}}),
        }
    }

    #[tokio::test]
    async fn ibc_send_charges_fee_and_acknowledgement_is_not_a_second_transfer() {
        let node = gem_client::testkit::MockClient::new();
        let msg = json!({"@type":"/ibc.applications.transfer.v1.MsgTransfer","sender":"mine","receiver":"remote","token":{"denom":"uaxl","amount":"123"}});
        let row = entry(json!([msg])).resolve(&node, "mine").await.unwrap().unwrap();
        assert_eq!(row.from, "mine");
        assert_eq!(row.to, "remote");
        assert_eq!(row.fee, 25_u32.into());
        assert_eq!(row.value, 123_u32.into());
        assert!(entry(json!([msg])).resolve(&node, "other").await.unwrap().is_none());
        let ack = json!({"@type":"/ibc.core.channel.v1.MsgAcknowledgement"});
        assert!(entry(json!([ack])).resolve(&node, "mine").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn ibc_receive_requires_native_return_path_wallet_and_successful_ack() {
        let receive = |denom: &str| {
            let data = json!({"sender":"remote","receiver":"mine","amount":"123","denom":denom});
            entry(json!([{"@type":"/ibc.core.client.v1.MsgUpdateClient"},{"@type":"/ibc.core.channel.v1.MsgRecvPacket",
                "packet":{"source_port":"transfer","destination_port":"transfer","source_channel":"channel-5","destination_channel":"channel-1","sequence":"7","data":encode_base64(data.to_string().as_bytes())}}]))
        };
        let node = gem_client::testkit::MockClient::new().with_get(|path| {
            assert_eq!(path, "/ibc/core/channel/v1/channels/channel-1/ports/transfer/packet_acks/7");
            Ok(br#"{"acknowledgement":"CPdVftUYJv4Y2EUSvyTsdQAe268hI6R333KgqfNkCnw="}"#.to_vec())
        });
        let native = "transfer/channel-5/uaxl";
        let row = receive(native).resolve(&node, "mine").await.unwrap().unwrap();
        assert_eq!(row.asset_id, Chain::Axelar.as_asset_id());
        assert_eq!(row.to, "mine");
        assert_eq!(row.from, "remote");
        assert_eq!(row.value, 123_u32.into());
        assert_eq!(row.fee, 0_u32.into());
        for denom in ["uaxl", "transfer/channel-5/uusdc", "transfer/channel-9/uaxl"] {
            assert!(receive(denom).resolve(&node, "mine").await.unwrap().is_none());
        }
        assert!(receive(native).resolve(&node, "other").await.unwrap().is_none());
        let failed = gem_client::testkit::MockClient::new().with_get(|_| Ok(br#"{"acknowledgement":"different"}"#.to_vec()));
        assert!(receive(native).resolve(&failed, "mine").await.unwrap().is_none());
    }

    #[test]
    fn axelar_preserves_native_and_token_denominations_and_skips_failed_sends() {
        let send = |denom: &str, code: i64| {
            serde_json::from_value::<Entry>(json!({
                "txhash":"AB".repeat(32),"code":code,"timestamp":1798185624000_i64,
                "tx":{"body":{"memo":"","messages":[{
                    "@type":"/cosmos.bank.v1beta1.MsgSend","from_address":"from","to_address":"to",
                    "amount":[{"denom":denom,"amount":"1234"}]
                }]},"auth_info":{"fee":{"amount":[{"denom":"uaxl","amount":"25"}],"gas_limit":"200000"}}}
            }))
            .unwrap()
            .transaction()
            .unwrap()
        };
        let tx = send("uaxl", 0).unwrap();
        assert_eq!(tx.asset_id, Chain::Axelar.as_asset_id());
        assert_eq!(tx.value, 1234_u32.into());
        assert_eq!(tx.fee, 25_u32.into());
        let token = send("uusdc", 0).unwrap();
        assert_eq!(token.asset_id, AssetId::token(Chain::Axelar, "uusdc"));
        assert_eq!(token.fee_asset_id, tx.asset_id);
        assert!(send("uaxl", 1).is_none());
    }
}

use super::*;

#[derive(Deserialize)]
struct Response<T> {
    data: T,
}

#[derive(Deserialize)]
struct Tx {
    hash: String,
    code: u32,
    block_unix_timestamp: i64,
    gas_fee: Option<Fee>,
    messages: Vec<Message>,
}

#[derive(Deserialize)]
struct Fee {
    amount: Vec<Coin>,
}

#[derive(Deserialize)]
struct Coin {
    amount: String,
    denom: String,
}

#[derive(Deserialize)]
struct Party {
    address: String,
    coins: Vec<Coin>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Message {
    #[serde(rename = "/cosmos.bank.v1beta1.MsgSend")]
    Send { value: BankSend },
    #[serde(rename = "/cosmos.bank.v1beta1.MsgMultiSend")]
    MultiSend { value: MultiSend },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct BankSend {
    from_address: String,
    to_address: String,
    amount: Vec<Coin>,
}

#[derive(Deserialize)]
struct MultiSend {
    inputs: Vec<Party>,
    outputs: Vec<Party>,
}

fn asset(denom: &str) -> AssetId {
    if denom == "inj" { Chain::Injective.as_asset_id() } else { AssetId::token(Chain::Injective, denom) }
}

fn map(tx: Tx, address: &str) -> Result<Option<Transaction>, String> {
    if tx.code != 0 {
        return Ok(None);
    }
    let mut transfers = vec![];
    for msg in tx.messages {
        let (from, outputs) = match msg {
            Message::Send {
                value: BankSend { from_address, to_address, amount },
            } => (from_address, vec![Party { address: to_address, coins: amount }]),
            Message::MultiSend { value: MultiSend { mut inputs, outputs } } if inputs.len() == 1 => (inputs.remove(0).address, outputs),
            _ => continue,
        };
        for output in outputs {
            if address != from && address != output.address {
                continue;
            }
            for coin in output.coins {
                transfers.push(TransactionAssetTransfer {
                    asset_id: asset(&coin.denom),
                    from: from.clone(),
                    to: output.address.clone(),
                    value: coin.amount.parse().map_err(|_| "Invalid bank amount")?,
                });
            }
        }
    }
    if transfers.is_empty() {
        return Ok(None);
    }
    let fee = tx.gas_fee.as_ref().and_then(|f| f.amount.first());
    let mut row = transfer(normalize_hash(Chain::Injective, &tx.hash), DateTime::from_timestamp_millis(tx.block_unix_timestamp), fee.map_or("0", |c| &c.amount), transfers)?;
    if let Some(fee) = fee {
        row.fee_asset_id = asset(&fee.denom)
    }
    Ok(Some(row))
}

pub(super) async fn lookup(address: &str, hash: Option<&str>) -> Result<Vec<Transaction>, String> {
    let client = http_client("https://sentry.exchange.grpc-web.injective.network".into());
    let rows = match hash {
        Some(hash) => {
            let response: Response<Tx> = client.get(&format!("/api/explorer/v1/txs/0x{}", hash.to_ascii_lowercase())).await.map_err(|e| client_error_reason(&e))?;
            vec![response.data]
        }
        None => {
            let response: Response<Vec<Tx>> = client.get(&format!("/api/explorer/v1/accountTxs/{address}?limit={LIMIT}")).await.map_err(|e| client_error_reason(&e))?;
            response.data
        }
    };
    rows.into_iter().take(LIMIT).filter_map(|tx| map(tx, address).transpose()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bank_history_separates_denoms_and_ignores_unrelated_messages() {
        let tx: Tx = serde_json::from_value(json!({
            "hash":format!("0x{}","ab".repeat(32)), "code":0, "block_unix_timestamp":1685861450684_i64,
            "gas_fee":{"amount":[{"amount":"3","denom":"inj"}]},
            "messages":[
                {"type":"/cosmos.staking.v1beta1.MsgDelegate","value":{"delegator_address":"sender"}},
                {"type":"/cosmos.bank.v1beta1.MsgSend","value":{"from_address":"sender","to_address":"mine","amount":[{"denom":"inj","amount":"42"},{"denom":"factory/token","amount":"7"}]}}
            ]
        }))
        .unwrap();
        let row = map(tx, "mine").unwrap().unwrap();
        let hash = "AB".repeat(32);
        for (denom, value) in [("inj", 42_u32), ("factory/token", 7)] {
            let checked = checked_transaction(&asset(denom), "mine", Some(&hash), row.clone()).unwrap();
            assert_eq!(checked.value, value.into());
            assert_eq!(checked.fee, 3_u32.into());
        }
        assert_eq!(checked_transaction(&asset("other"), "mine", None, row).unwrap_err(), LookupError::DifferentAsset);
    }
}

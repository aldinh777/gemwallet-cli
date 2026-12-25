use super::{LIMIT, http_client};
use futures::{StreamExt, TryStreamExt, stream};
use gem_client::{Client, ClientExt};
use primitives::Transaction;
use serde::Deserialize;

#[derive(Deserialize)]
struct Page {
    data: Option<Accounts>,
    errors: Option<Vec<serde::de::IgnoredAny>>,
}

#[derive(Deserialize)]
struct Accounts {
    account_transactions: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    transaction_version: u64,
}

#[derive(Deserialize)]
struct VersionedTransaction {
    version: String,
    #[serde(flatten)]
    transaction: gem_aptos::Transaction,
}

pub(super) async fn history(archive: impl Client, address: &str) -> Result<Vec<Transaction>, String> {
    fetch(http_client("https://api.mainnet.aptoslabs.com".into()), archive, address).await
}

async fn fetch(index: impl Client, archive: impl Client, address: &str) -> Result<Vec<Transaction>, String> {
    let query = serde_json::json!({
        "query": "query History($address:String!,$limit:Int!){account_transactions(where:{account_address:{_eq:$address}},order_by:{transaction_version:desc},limit:$limit){transaction_version}}",
        "variables": {"address":address,"limit":LIMIT}
    });
    let error = |error| format!("Aptos history lookup failed · {}", crate::debug_log::client_error_reason(&error));
    let page: Page = index.post("/v1/graphql", &query).await.map_err(error)?;
    let accounts = page.data.filter(|_| page.errors.is_none_or(|errors| errors.is_empty())).ok_or("Aptos indexer query failed")?;
    let transactions = stream::iter(accounts.account_transactions.into_iter().take(LIMIT))
        .map(|entry| {
            let archive = &archive;
            async move {
                let version = entry.transaction_version;
                let response: VersionedTransaction = archive.get(&format!("/v1/transactions/by_version/{version}")).await.map_err(error)?;
                if response.version != version.to_string() {
                    return Err("Aptos archive returned a different version".to_string());
                }
                Ok(response.transaction)
            }
        })
        .buffer_unordered(3)
        .try_collect()
        .await?;
    Ok(gem_aptos::provider::transactions_mapper::map_transactions(transactions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gem_client::testkit::MockClient;

    #[tokio::test]
    async fn index_errors_and_mismatched_versions_are_not_empty_history() {
        let index = MockClient::new().with_post(|_, _| Ok(br#"{"errors":[{"message":"unavailable"}]}"#.to_vec()));
        assert_eq!(fetch(index, MockClient::new(), "0x1").await.unwrap_err(), "Aptos indexer query failed");
        let index = MockClient::new().with_post(|_, _| Ok(br#"{"data":{"account_transactions":[{"transaction_version":12}]}}"#.to_vec()));
        let archive = MockClient::new().with_get(|path| {
            assert_eq!(path, "/v1/transactions/by_version/12");
            Ok(br#"{"version":"13","success":true}"#.to_vec())
        });
        assert_eq!(fetch(index, archive, "0x1").await.unwrap_err(), "Aptos archive returned a different version");
    }
}

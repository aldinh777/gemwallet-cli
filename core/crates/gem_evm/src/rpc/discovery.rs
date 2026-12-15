use std::collections::BTreeSet;
use std::error::Error;

use futures::{StreamExt, TryStreamExt, stream};
use gem_client::{Client, ClientExt};
use serde::Deserialize;
use serde_serializers::u64_from_str;

use super::EthereumClient;
use super::transaction_payload::TransactionPayload;
use crate::ethereum_address_checksum;
use crate::jsonrpc::EthereumRpc;

pub const HISTORY_LIMIT: u64 = 10;

#[derive(Deserialize)]
struct Holding {
    token: Contract,
}

#[derive(Deserialize)]
struct Contract {
    address_hash: String,
    #[serde(rename = "type")]
    standard: String,
}

#[derive(Deserialize)]
struct Account {
    address: String,
    tokens: Option<Vec<Token>>,
}

#[derive(Deserialize)]
struct Token {
    #[serde(rename = "tokenInfo")]
    info: TokenInfo,
}

#[derive(Deserialize)]
struct TokenInfo {
    address: String,
}

pub async fn blockscout_contracts(client: &impl Client, address: &str) -> Result<Vec<String>, Box<dyn Error + Send + Sync>> {
    let path = format!("/api/v2/addresses/{}/token-balances", ethereum_address_checksum(address)?);
    let holdings = client.get::<Vec<Holding>>(&path).await?;
    Ok(holdings.into_iter().filter(|row| row.token.standard == "ERC-20").map(|row| row.token.address_hash).collect())
}

pub async fn binplorer_contracts(client: &impl Client, address: &str) -> Result<Vec<String>, Box<dyn Error + Send + Sync>> {
    let path = format!("/getAddressInfo/{}?apiKey=freekey", ethereum_address_checksum(address)?);
    let account = client.get::<Account>(&path).await?;
    if !account.address.eq_ignore_ascii_case(address) {
        return Err("Unexpected Binplorer account".into());
    }
    Ok(account.tokens.into_iter().flatten().map(|item| item.info.address).collect())
}

pub fn hyperevmscan_contracts(page: &str, address: &str) -> Result<Vec<String>, Box<dyn Error + Send + Sync>> {
    if !page.contains("<!-- View Tokenholdings -->") {
        return Err("HyperEVMScan holdings unavailable".into());
    }
    let mut contracts = Vec::new();
    for link in page.split("href=").skip(1) {
        let Some(path) = link.trim_start_matches(['\'', '"']).strip_prefix("/token/") else { continue };
        let Some((contract, owner)) = path.split(['\'', '"']).next().and_then(|url| url.split_once("?a=")) else { continue };
        if owner.eq_ignore_ascii_case(address) {
            contracts.push(ethereum_address_checksum(contract)?);
        }
    }
    Ok(contracts)
}

impl<C: Client + Clone> EthereumClient<C> {
    pub async fn recent_transfer_contracts(&self, address: &str) -> Result<Vec<String>, Box<dyn Error + Send + Sync>> {
        let address = ethereum_address_checksum(address)?;
        let tip = self.get_latest_block().await?;
        let count = *self.transaction_counts_at(&address, &[tip]).await?.first().ok_or("Missing transaction count")?;
        let mut ranges = (count.saturating_sub(HISTORY_LIMIT)..count).map(|nonce| (nonce, 0, tip)).collect::<Vec<_>>();
        loop {
            let heights = ranges
                .iter()
                .filter(|(_, low, high)| low < high)
                .map(|(_, low, high)| low.midpoint(*high))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            if heights.is_empty() {
                break;
            }
            let counts = self.transaction_counts_at(&address, &heights).await?;
            for (nonce, low, high) in &mut ranges {
                if low < high {
                    let mid = low.midpoint(*high);
                    let index = heights.binary_search(&mid).map_err(|_| "Missing block height")?;
                    if counts[index] > *nonce {
                        *high = mid;
                    } else {
                        *low = mid + 1;
                    }
                }
            }
        }
        let blocks = ranges.into_iter().map(|(_, _, high)| high).collect::<BTreeSet<_>>();
        let contracts: Vec<Vec<String>> = stream::iter(blocks).map(|height| self.block_transfer_contracts(height, &address)).buffer_unordered(3).try_collect().await?;
        Ok(contracts.into_iter().flatten().collect())
    }

    async fn transaction_counts_at(&self, address: &str, heights: &[u64]) -> Result<Vec<u64>, Box<dyn Error + Send + Sync>> {
        let requests = heights.iter().map(|height| EthereumRpc::GetTransactionCountAt { address: address.into(), height: *height }).collect();
        self.client.requests::<String, _>(requests).await?.take_all()?.iter().map(|value| u64_from_str(value)).collect()
    }

    async fn block_transfer_contracts(&self, height: u64, address: &str) -> Result<Vec<String>, Box<dyn Error + Send + Sync>> {
        let block = self.get_block(height).await?.ok_or("Missing historical block")?;
        let mut contracts = Vec::new();
        for tx in block.transactions.iter().filter(|tx| tx.from.eq_ignore_ascii_case(address)) {
            let receipt = self.get_transaction_receipt(&tx.hash).await?.ok_or("Missing historical receipt")?;
            contracts.extend(TransactionPayload::erc20_transfer_events(&receipt).filter(|transfer| transfer.involves(address)).map(|transfer| transfer.contract_address));
        }
        Ok(contracts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hyperevmscan_contracts() {
        let page = r#"<!-- View Tokenholdings --><a href='/token/0x1111111111111111111111111111111111111111?a=owner'><a href="/token/0x2222222222222222222222222222222222222222?a=other">"#;
        assert_eq!(hyperevmscan_contracts(page, "OWNER").unwrap(), vec!["0x1111111111111111111111111111111111111111"]);
        assert!(hyperevmscan_contracts("challenge", "owner").is_err());
    }
}

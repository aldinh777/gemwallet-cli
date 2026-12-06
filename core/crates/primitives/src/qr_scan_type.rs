use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum QRScanType {
    Universal,
    WalletConnect,
    Address,
    Memo,
    Url,
    TokenContract,
    SecretPhrase,
    PrivateKey,
}

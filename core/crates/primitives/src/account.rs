use crate::Chain;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub chain: Chain,
    pub address: String,
    pub derivation_path: String,
    pub extended_public_key: Option<String>,
}

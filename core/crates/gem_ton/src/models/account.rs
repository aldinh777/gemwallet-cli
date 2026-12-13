use num_bigint::BigUint;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletInfo {
    pub seqno: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddressInformation {
    #[serde(with = "serde_serializers::biguint::string")]
    pub balance: BigUint,
    pub status: AccountStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountStatus {
    Uninit,
    Active,
    Frozen,
    Nonexist,
}

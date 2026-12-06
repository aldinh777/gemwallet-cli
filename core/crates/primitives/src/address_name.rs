use serde::{Deserialize, Serialize};

use crate::{Chain, VerificationStatus, scan::AddressType};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AddressName {
    pub chain: Chain,
    pub address: String,
    pub name: String,
    #[serde(rename = "type")]
    pub address_type: AddressType,
    pub status: VerificationStatus,
    #[serde(default)]
    pub image_url: Option<String>,
}

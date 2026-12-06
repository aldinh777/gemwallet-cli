use serde::{Deserialize, Serialize};

use crate::WalletListItem;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletAddressItem {
    pub wallet: WalletListItem,
    pub address: String,
}

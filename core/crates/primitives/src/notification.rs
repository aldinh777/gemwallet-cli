use crate::{CoreListItem, DateTime, WalletId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InAppNotification {
    pub wallet_id: WalletId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at: Option<DateTime>,
    pub created_at: DateTime,
    pub item: CoreListItem,
}

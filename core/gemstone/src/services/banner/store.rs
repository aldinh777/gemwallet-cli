use crate::services::error::GemServiceError;
use async_trait::async_trait;
use primitives::BannerState;

use super::model::GemBannerKey;

#[async_trait]
pub trait GemBannerStore: Send + Sync {
    async fn get_state(&self, key: GemBannerKey) -> Result<Option<BannerState>, GemServiceError>;
    async fn set_state(&self, key: GemBannerKey, state: BannerState) -> Result<(), GemServiceError>;
    async fn add_banners(&self, keys: Vec<GemBannerKey>, state: BannerState) -> Result<(), GemServiceError>;
}

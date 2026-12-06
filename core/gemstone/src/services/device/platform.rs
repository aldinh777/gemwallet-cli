use primitives::currency::Currency;

use crate::services::error::GemServiceError;
use async_trait::async_trait;

#[derive(Debug, Clone)]
pub struct GemDeviceInfo {
    pub os: String,
    pub model: String,
    pub version: String,
    pub locale_identifier: String,
}

#[async_trait]
pub trait GemDevicePlatform: Send + Sync {
    async fn device_id(&self) -> Result<String, GemServiceError>;
    async fn device_info(&self) -> Result<GemDeviceInfo, GemServiceError>;
    async fn push_token(&self) -> Result<String, GemServiceError>;
    async fn is_push_enabled(&self) -> Result<bool, GemServiceError>;
    async fn get_currency(&self) -> Result<Currency, GemServiceError>;
}

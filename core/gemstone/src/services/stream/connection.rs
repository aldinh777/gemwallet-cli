use crate::services::error::GemServiceError;
use async_trait::async_trait;
use std::time::Duration;

#[async_trait]
pub trait GemStreamConnection: Send + Sync {
    async fn latency(&self) -> Result<Option<Duration>, GemServiceError>;
    async fn is_connected(&self) -> bool;
    async fn send(&self, message: String) -> Result<(), GemServiceError>;
}

#[async_trait]
pub trait GemSocketTransport: Send + Sync {
    async fn send(&self, message: String) -> Result<(), GemServiceError>;
}

use std::sync::Arc;

use async_trait::async_trait;
use gem_jsonrpc::{HttpMethod, RpcProvider, RpcResponse, Target, alien::RpcClient};
use gem_reqwest::NativeProvider;
use gemstone::alien::{AlienError, AlienProvider, AlienResponse};

use crate::debug_log::RequestLog;

#[derive(Debug)]
pub(super) struct Transport {
    inner: NativeProvider,
}

impl Transport {
    pub(super) fn new() -> Self {
        Self {
            inner: NativeProvider::new().set_debug(false),
        }
    }
}

pub(crate) fn http_client(url: String) -> RpcClient {
    RpcClient::new(url, Arc::new(Transport::new()))
}

pub(super) async fn get_text(url: String) -> Result<String, AlienError> {
    let target = Target {
        url,
        method: HttpMethod::Get,
        headers: None,
        body: None,
    };
    let response = RpcProvider::request(&Transport::new(), target).await?;
    gem_client::decode_text_response(&response).map_err(|_| AlienError::response_error("Invalid text response"))
}

#[async_trait]
impl RpcProvider for Transport {
    type Error = AlienError;

    async fn request(&self, mut target: Target) -> Result<RpcResponse, AlienError> {
        if target.url.starts_with("https://api.coingecko.com/") {
            target.headers.get_or_insert_default().insert("User-Agent".into(), coingecko::client::USER_AGENT_VALUE.into());
        }
        let log = RequestLog::start(&target);
        let result = self.inner.request(target).await.map_err(|error| match error {
            AlienError::ResponseError { .. } => AlienError::response_error("Network request failed"),
            AlienError::RequestError { .. } => AlienError::RequestError { msg: "Invalid request".into() },
            other => other,
        });
        if let Some(log) = log {
            log.finish(&result);
        }
        result
    }
}

#[async_trait]
impl AlienProvider for Transport {
    async fn request(&self, target: Target) -> Result<Arc<AlienResponse>, AlienError> {
        let response = RpcProvider::request(self, target).await?;
        Ok(Arc::new(AlienResponse::new(response.status, response.headers, response.data)))
    }
}

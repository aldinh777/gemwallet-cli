use std::collections::{HashMap, VecDeque};

use crossterm::event::KeyCode;
use gem_client::ClientError;
use gem_jsonrpc::types::JsonRpcError;
use primitives::AssetId;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Error,
}

pub struct LogEntry {
    pub level: LogLevel,
    pub message: String,
}

#[derive(Default)]
pub struct DebugLog {
    entries: VecDeque<LogEntry>,
    pub filter: Option<LogLevel>,
    pub offset: usize,
    pub column: u16,
}

impl DebugLog {
    pub fn record(&mut self, level: LogLevel, message: impl Into<String>) {
        const MAX_ENTRIES: usize = 1000;
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_back();
        }
        self.entries.push_front(LogEntry { level, message: message.into() });
    }

    pub fn record_prices(&mut self, source: &str, errors: &HashMap<String, String>) {
        for (id, error) in errors {
            let asset = AssetId::new(id);
            let context = asset.map_or_else(|| "unknown asset".into(), |id| format!("{} {}", id.chain, if id.is_native() { "native asset" } else { "contract token" }));
            self.record(LogLevel::Error, format!("{source} · {context} price · {error}"));
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = &LogEntry> {
        self.entries.iter().filter(|entry| self.filter.is_none_or(|level| entry.level == level))
    }

    pub fn handle_key(&mut self, key: KeyCode) {
        self.filter = match key {
            KeyCode::Char('a') => None,
            KeyCode::Char('i') => Some(LogLevel::Info),
            KeyCode::Char('e') => Some(LogLevel::Error),
            KeyCode::Char('j') | KeyCode::Down => {
                self.offset = self.offset.saturating_add(1);
                return;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.offset = self.offset.saturating_sub(1);
                return;
            }
            KeyCode::Left => {
                self.column = self.column.saturating_sub(8);
                return;
            }
            KeyCode::Right => {
                self.column = self.column.saturating_add(8);
                return;
            }
            _ => return,
        };
        self.offset = 0;
        self.column = 0;
    }
}

pub fn provider_error_reason(error: &(dyn std::error::Error + 'static)) -> String {
    if let Some(error) = error.downcast_ref::<ClientError>() {
        return client_error_reason(error);
    }
    if let Some(error) = error.downcast_ref::<JsonRpcError>() {
        return format!("JSON-RPC {} · {}", error.code, error_reason(&error.message));
    }
    error_reason(&error.to_string())
}

pub fn client_error_reason(error: &ClientError) -> String {
    match error {
        ClientError::Http { status, .. } | ClientError::Response { status, .. } => {
            let description = match *status {
                200..=299 => "Error returned in response body",
                400 => "Bad request",
                401 | 403 => "Access denied",
                404 => "Endpoint or resource unavailable",
                422 => "Request rejected",
                429 => "Rate limited",
                500..=599 => "Upstream service error",
                _ => "Request failed",
            };
            format!("HTTP {status} · {description}")
        }
        ClientError::Serialization(_) => "Invalid response format".into(),
        ClientError::Timeout => "Request timed out".into(),
        ClientError::Network(message) => error_reason(&format!("Network error: {message}")),
    }
}

pub fn error_reason(error: &str) -> String {
    if let Some(status) = error
        .strip_prefix("HTTP error: status ")
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|code| code.parse::<u16>().ok())
        .filter(|code| (400..=599).contains(code))
    {
        return format!("HTTP {status}");
    }
    let error = error.to_ascii_lowercase();
    if error.contains("timeout") || error.contains("timed out") {
        "Request timed out"
    } else if error.contains("rate limit") || error.contains("too many requests") {
        "Rate limited"
    } else if error.contains("method not found") || error.contains("not supported") {
        "Operation unsupported"
    } else if error == "price unavailable" {
        "Price unavailable"
    } else if error.starts_with("json error") || error.contains("decode") {
        "Invalid response"
    } else if error.starts_with("network error") || error.contains("connection") {
        "Network error"
    } else {
        "Provider error"
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_diagnostics_keep_http_and_rpc_codes_without_raw_payloads() {
        let error = ClientError::Response {
            status: 503,
            message: "URL with private API key".into(),
            body: b"private response body".to_vec(),
        };
        assert_eq!(provider_error_reason(&error), "HTTP 503 · Upstream service error");

        let rpc = JsonRpcError {
            code: -32005,
            message: "Too many requests from private URL".into(),
        };
        assert_eq!(provider_error_reason(&rpc), "JSON-RPC -32005 · Rate limited");
    }
}

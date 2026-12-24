use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use crate::input::{Command, Input};
use gem_client::ClientError;
use gem_jsonrpc::types::JsonRpcError;
use gem_jsonrpc::{RpcResponse, Target};
use gemstone::alien::AlienError;
use primitives::AssetId;
use serde_json::Value;
use tokio::sync::mpsc;
use url::Url;
use zeroize::Zeroizing;

use crate::app::HitTarget;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Error,
}

fn timestamp() -> String {
    chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).format("%H:%M:%S%.3fZ").to_string()
}

pub struct LogEntry {
    pub timestamp: String,
    pub response: Option<Zeroizing<String>>,
    pub level: LogLevel,
    pub message: String,
    pub request: Option<RequestDetails>,
}

pub struct RequestDetails {
    pub text: Zeroizing<String>,
    pub status: Option<u16>,
    pub note: Option<String>,
    pub elapsed_ms: u128,
}

#[derive(Default)]
pub struct DebugLog {
    pub enabled: bool,
    entries: VecDeque<Arc<LogEntry>>,
    pub filter: Option<LogLevel>,
    pub selected: usize,
    pub offset: usize,
    pub list_area: HitTarget,
    pub detail: Option<Arc<LogEntry>>,
    pub detail_scroll: u16,
    pub detail_height: u16,
    pub hide_response: bool,
    pub column: u16,
}

impl DebugLog {
    pub fn record(&mut self, level: LogLevel, message: impl Into<String>) {
        if !self.enabled {
            return;
        }
        self.push(LogEntry {
            timestamp: timestamp(),
            response: None,
            level,
            message: message.into(),
            request: None,
        });
    }

    pub fn push(&mut self, entry: LogEntry) {
        if (self.selected > 0 || self.detail.is_some()) && self.filter.is_none_or(|level| entry.level == level) {
            self.selected += 1;
            self.offset += 1;
        }
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_back();
        }
        self.entries.push_front(Arc::new(entry));
    }

    pub fn record_prices(&mut self, source: &str, errors: &HashMap<String, String>) {
        for (id, error) in errors {
            let asset = AssetId::new(id);
            let context = asset.map_or_else(|| "unknown asset".into(), |id| format!("{} {}", id.chain, if id.is_native() { "native asset" } else { "contract token" }));
            self.record(LogLevel::Error, format!("{source} · {context} price · {error}"));
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = &Arc<LogEntry>> {
        self.entries.iter().filter(|entry| self.filter.is_none_or(|level| entry.level == level))
    }

    pub fn open(&mut self, index: usize) {
        let Some(entry) = self.entries().nth(index).cloned() else { return };
        self.selected = index;
        self.detail = Some(entry);
        self.detail_scroll = 0;
    }

    pub fn handle_input(&mut self, event: Input) {
        let height = if self.detail.is_some() { self.detail_height } else { self.list_area.height };
        let (key, step) = crate::app::navigation_input(event, height);
        if let Some(entry) = &self.detail {
            match key {
                Command::Character('b') if entry.response.is_some() => self.hide_response = !self.hide_response,
                Command::Back | Command::Character('h') => self.detail = None,
                Command::Character('j') | Command::Down => self.detail_scroll = self.detail_scroll.saturating_add(step as u16),
                Command::Character('k') | Command::Up => self.detail_scroll = self.detail_scroll.saturating_sub(step as u16),
                Command::PageDown => self.detail_scroll = self.detail_scroll.saturating_add(10),
                Command::PageUp => self.detail_scroll = self.detail_scroll.saturating_sub(10),
                Command::First => self.detail_scroll = 0,
                Command::Last => self.detail_scroll = u16::MAX,
                _ => {}
            }
            return;
        }
        self.filter = match key {
            Command::Character('a') => None,
            Command::Character('i') => Some(LogLevel::Info),
            Command::Character('e') => Some(LogLevel::Error),
            Command::Submit | Command::Character('l') => {
                self.open(self.selected);
                return;
            }
            Command::Character('j') | Command::Down => {
                let last = self.entries().count().saturating_sub(1);
                self.selected = (self.selected + step).min(last);
                if event.command != key {
                    self.offset = (self.offset + step).min(last.saturating_add(1).saturating_sub(usize::from(height)));
                }
                return;
            }
            Command::Character('k') | Command::Up => {
                self.selected = self.selected.saturating_sub(step);
                if event.command != key {
                    self.offset = self.offset.saturating_sub(step);
                }
                return;
            }
            Command::Left => {
                self.column = self.column.saturating_sub(8);
                return;
            }
            Command::Right => {
                self.column = self.column.saturating_add(8);
                return;
            }
            _ => return,
        };
        self.selected = 0;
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

const MAX_ENTRIES: usize = 1000;
static REQUESTS: OnceLock<mpsc::Sender<LogEntry>> = OnceLock::new();

pub fn request_logs() -> mpsc::Receiver<LogEntry> {
    let (sender, receiver) = mpsc::channel(MAX_ENTRIES);
    let _ = REQUESTS.set(sender);
    receiver
}

tokio::task_local! {
    static BROADCAST: ();
}

pub async fn during_broadcast<F: Future>(request: F) -> F::Output {
    BROADCAST.scope((), request).await
}

pub struct RequestLog {
    started: Instant,
    summary: String,
    detail: Zeroizing<String>,
}

impl RequestLog {
    pub fn start(target: &Target) -> Option<Self> {
        REQUESTS.get()?;
        Some(Self::capture(target))
    }

    fn capture(target: &Target) -> Self {
        let url = Url::parse(&target.url).ok();
        let method = String::from(target.method);
        let mut summary = format!("{method} {}", url.as_ref().and_then(Url::host_str).unwrap_or("unknown host"));
        let hide_payload = BROADCAST.try_with(|_| ()).is_ok() || url.as_ref().is_some_and(|u| sensitive_route(u.path()));
        let mut detail = Zeroizing::new(format!("{method} {}\n", url.as_ref().map_or("(invalid URL)", |url| &url[..url::Position::AfterPath])));
        if let Some(url) = &url {
            for (index, (key, value)) in url.query_pairs().filter(|(_, value)| !value.is_empty()).enumerate() {
                if index == 0 {
                    detail.push_str("\nQuery parameters\n");
                }
                let shown = if signing_field(&key) { REDACTED } else { value.as_ref() };
                let _ = writeln!(detail, "{}: {}", key.escape_debug(), shown.escape_debug());
            }
        }
        append_headers(&mut detail, "Request headers", target.headers.as_ref());
        let payload_start = detail.len();
        detail.push_str("\nPayload\n");
        match target.body.as_deref() {
            None | Some([]) => {}
            Some(body) if body.len() > MAX_JSON => detail.push_str(&format!("({} bytes, over 64 KiB)", body.len())),
            Some(body) => {
                if let Ok(mut json) = serde_json::from_slice::<Value>(body) {
                    let calls = json.as_array().map_or(std::slice::from_ref(&json), Vec::as_slice);
                    for call in calls.iter().take(6) {
                        if let Some(name) = rpc_method(call) {
                            summary.push_str(" · ");
                            summary.push_str(name);
                        }
                    }
                    if calls.len() > 6 && rpc_method(&calls[0]).is_some() {
                        summary.push_str(&format!(" · +{} calls", calls.len() - 6));
                    }
                    if hide_payload {
                        detail.push_str(REDACTED);
                    } else {
                        scrub_json(&mut json);
                        detail.push_str(&serde_json::to_string_pretty(&json).unwrap_or_else(|_| REDACTED.into()));
                    }
                } else if hide_payload {
                    detail.push_str(REDACTED);
                } else if target
                    .headers
                    .iter()
                    .flatten()
                    .any(|(name, value)| name.eq_ignore_ascii_case("content-type") && value.split(';').next().is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/x-www-form-urlencoded")))
                {
                    for (key, value) in url::form_urlencoded::parse(body).filter(|(_, value)| !value.is_empty()) {
                        let shown = if signing_field(&key) { REDACTED } else { value.as_ref() };
                        let _ = writeln!(detail, "{}: {}", key.escape_debug(), shown.escape_debug());
                    }
                } else {
                    detail.push_str(&format!("({} bytes, unsupported body)", body.len()));
                }
            }
        }
        if detail.ends_with("\nPayload\n") {
            detail.truncate(payload_start);
        }
        Self { started: Instant::now(), summary, detail }
    }

    pub fn finish(mut self, result: &Result<RpcResponse, AlienError>) {
        let elapsed_ms = self.started.elapsed().as_millis();
        let (body, rpc_error) = if let Ok(response) = result {
            append_headers(&mut self.detail, "Response headers", Some(&response.headers));
            response_data(&response.data)
        } else {
            (None, None)
        };
        let status = result.as_ref().ok().and_then(|response| response.status);
        let (level, note) = match status {
            Some(200..=299) => match rpc_error {
                Some(code) => (LogLevel::Error, Some(format!("JSON-RPC {code}"))),
                None => (LogLevel::Info, None),
            },
            Some(_) => (LogLevel::Error, None),
            None if result.is_err() => (LogLevel::Error, Some("transport error".into())),
            None => (LogLevel::Info, Some("received".into())),
        };
        self.record(level, status, note, body, elapsed_ms);
    }

    fn record(&mut self, level: LogLevel, status: Option<u16>, note: Option<String>, response: Option<Zeroizing<String>>, elapsed_ms: u128) {
        if let Some(sender) = REQUESTS.get() {
            truncate_detail(&mut self.detail);
            let _ = sender.try_send(LogEntry {
                timestamp: timestamp(),
                response,
                level,
                message: std::mem::take(&mut self.summary),
                request: Some(RequestDetails {
                    text: std::mem::take(&mut self.detail),
                    status,
                    note,
                    elapsed_ms,
                }),
            });
        }
        self.summary.clear();
    }
}

impl Drop for RequestLog {
    fn drop(&mut self) {
        if !self.summary.is_empty() {
            self.record(LogLevel::Error, None, Some("cancelled or timed out".into()), None, self.started.elapsed().as_millis());
        }
    }
}

fn response_data(data: &[u8]) -> (Option<Zeroizing<String>>, Option<i64>) {
    if data.is_empty() {
        return (None, None);
    }
    if data.len() > MAX_JSON {
        return (Some(Zeroizing::new(format!("({} bytes, over 64 KiB)", data.len()))), None);
    }
    let (mut body, code) = if let Ok(mut json) = serde_json::from_slice::<Value>(data) {
        let calls = json.as_array().map_or(std::slice::from_ref(&json), Vec::as_slice);
        let code = calls.iter().find_map(|response| response.get("error")?.get("code")?.as_i64());
        scrub_json(&mut json);
        (serde_json::to_string_pretty(&json).unwrap_or_else(|_| REDACTED.into()), code)
    } else if let Ok(text) = std::str::from_utf8(data)
        && !text.contains('\0')
    {
        if text.trim().is_empty() {
            return (None, None);
        }
        let mut shown = String::with_capacity(text.len());
        for ch in text.chars() {
            if ch.is_control() && ch != '\n' {
                shown.extend(ch.escape_debug());
            } else {
                shown.push(ch);
            }
        }
        (shown, None)
    } else {
        (format!("({} bytes, binary)", data.len()), None)
    };
    truncate_detail(&mut body);
    (Some(Zeroizing::new(body)), code)
}

fn truncate_detail(body: &mut String) {
    const MARKER: &str = "\n… truncated";
    if body.len() > MAX_JSON {
        body.truncate(body.floor_char_boundary(MAX_JSON - MARKER.len()));
        body.push_str(MARKER);
        body.shrink_to_fit();
    }
}

const MAX_JSON: usize = 64 * 1024;
const REDACTED: &str = "<redacted>";

fn rpc_method(call: &Value) -> Option<&str> {
    call.get("method")?.as_str().filter(|name| name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
}

fn sensitive_route(path: &str) -> bool {
    let path = path.trim_end_matches('/').to_ascii_lowercase();
    matches!(
        path.rsplit('/').next(),
        Some("sendtx" | "broadcasttransaction" | "message" | "sendbocreturnhash" | "transaction" | "transactions" | "transactions_async" | "txs" | "exchange" | "submit" | "send_raw_transaction")
    )
}

fn signing_field(name: &str) -> bool {
    let key = name.to_ascii_lowercase().replace(['-', '_', '.'], "");
    matches!(key.as_str(), "sig" | "txblob" | "txbytes" | "txashex" | "boc" | "transaction")
        || ["passphrase", "mnemonic", "privatekey", "seed", "signature", "signedtx", "signedtransaction", "rawtransaction"]
            .iter()
            .any(|part| key.contains(part))
}

fn scrub_json(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            let hide_params = fields.get("method").and_then(Value::as_str).is_some_and(|name| {
                let method = name.to_ascii_lowercase();
                ["send", "submit", "broadcast", "sign", "personal_", "addinvoke", "adddeploy", "executetransaction"].iter().any(|part| method.contains(part))
            });
            for (key, field) in fields {
                if (hide_params && key == "params") || signing_field(key) {
                    *field = Value::String(REDACTED.into());
                } else {
                    scrub_json(field);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub_json),
        _ => {}
    }
}

fn append_headers(detail: &mut String, heading: &str, headers: Option<&HashMap<String, String>>) {
    let mut headers = headers.into_iter().flatten().filter(|(_, value)| !value.is_empty()).collect::<Vec<_>>();
    headers.sort_unstable_by_key(|(name, _)| *name);
    if headers.is_empty() {
        return;
    }
    if !detail.ends_with('\n') {
        detail.push('\n');
    }
    let _ = writeln!(detail, "\n{heading}");
    for (name, value) in headers {
        let _ = writeln!(detail, "{}: {}", name.escape_debug(), value.escape_debug());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_details_show_provider_credentials_and_hide_signing_material() {
        let target = Target {
            url: "https://user:private@node.example:443/private?key=private&limit=42&tag=a+b&tag=c%2Bd&flag=&line=%0A&privateKey=hidden".into(),
            method: gem_jsonrpc::HttpMethod::Post,
            headers: Some([("Authorization".into(), "private".into())].into()),
            body: Some(
                br#"[{"method":"eth_call","params":[{"to":"0x1234","data":"0xabcd","apiKey":"example-key","password":"example-password","privateKey":"hidden"},"latest"]},{"method":"eth_sendRawTransaction","params":["hidden"]}]"#.to_vec(),
            ),
        };
        let log = RequestLog::capture(&target);
        assert_eq!(log.summary, "POST node.example · eth_call · eth_sendRawTransaction");
        for expected in [
            "0x1234",
            "0xabcd",
            "latest",
            "user:private@node.example/private\n\nQuery parameters\nkey: private\nlimit: 42",
            "tag: a b\ntag: c+d\nline: \\n",
            "Authorization: private",
            "example-key",
            "example-password",
        ] {
            assert!(log.detail.contains(expected));
        }
        assert!(!log.detail.contains("hidden"));
        assert!(!log.detail.contains("flag:"));
        assert_eq!(response_data(br#"[{"result":true},{"error":{"code":-32005,"message":"private"}}]"#).1, Some(-32005));
    }

    #[test]
    fn empty_fields_and_bodies_are_omitted() {
        let target = Target {
            url: "https://node.example/?blank=".into(),
            method: gem_jsonrpc::HttpMethod::Get,
            headers: Some([("X-Empty".into(), String::new())].into()),
            body: None,
        };
        assert_eq!(RequestLog::capture(&target).detail.as_str(), "GET https://node.example/\n");
        assert!(response_data(b"").0.is_none());
        assert_eq!(response_data(b"ok\nnext").0.unwrap().as_str(), "ok\nnext");
        assert_eq!(response_data(br#"{"result":false}"#).0.unwrap().as_str(), "{\n  \"result\": false\n}");
    }

    #[test]
    fn response_previews_bound_size_and_escape_terminal_controls() {
        assert_eq!(response_data(b"\0\x01").0.unwrap().as_str(), "(2 bytes, binary)");
        assert_eq!(response_data(b"failed\x1b[2J").0.unwrap().as_str(), r"failed\u{1b}[2J");
        assert!(response_data(&vec![b'x'; MAX_JSON + 1]).0.unwrap().contains("over 64 KiB"));
        let expanded = response_data(&vec![b'\x1b'; MAX_JSON]).0.unwrap();
        assert!(expanded.len() <= MAX_JSON && expanded.ends_with("… truncated"));
    }

    #[test]
    fn form_credentials_are_visible_with_control_characters_escaped() {
        let target = Target {
            url: "https://node.example/auth".into(),
            method: gem_jsonrpc::HttpMethod::Post,
            headers: Some([("content-type".into(), "application/x-www-form-urlencoded; charset=utf-8".into())].into()),
            body: Some(b"client_secret=example%2Bvalue%0A&privateKey=hidden".to_vec()),
        };
        let log = RequestLog::capture(&target);
        assert!(log.detail.contains(r"client_secret: example+value\n"));
        assert!(!log.detail.contains("hidden"));
    }

    #[tokio::test]
    async fn broadcast_hides_payload_even_for_unknown_methods() {
        let target = Target {
            url: "https://node.example/?key=example".into(),
            method: gem_jsonrpc::HttpMethod::Post,
            headers: None,
            body: Some(br#"{"method":"custom","params":["hidden"]}"#.to_vec()),
        };
        let log = during_broadcast(async { RequestLog::capture(&target) }).await;
        assert!(log.summary.contains("custom"));
        assert!(log.detail.contains("key: example"));
        assert!(!log.detail.contains("hidden"));
        assert!(RequestLog::capture(&target).detail.contains("hidden"));
    }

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

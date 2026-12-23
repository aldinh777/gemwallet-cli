use super::{icons::Icons, startup};
use axum::{
    Router,
    extract::{
        Path,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::get,
};
use futures_util::{FutureExt, future::Fuse};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use ring::{
    digest, hmac,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    io,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer},
};
use zeroize::Zeroizing;

const PORT: u16 = 8443;

pub(super) struct ReloadCode {
    key: hmac::Key,
    tag: hmac::Tag,
}

impl ReloadCode {
    fn new(code: &str) -> io::Result<Self> {
        let key = hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new())
            .map_err(|_| io::Error::other("Cannot generate reload key"))?;
        let tag = hmac::sign(&key, code.as_bytes());
        Ok(Self { key, tag })
    }

    fn accepts(&self, code: &str) -> bool {
        hmac::verify(&self.key, code.as_bytes(), self.tag.as_ref()).is_ok()
    }
}

enum SessionRequest {
    Connect,
    Reload(Zeroizing<String>),
}

impl SessionRequest {
    fn parse(message: Message) -> Option<Self> {
        match message {
            Message::Text(text) if text == "connect" => Some(Self::Connect),
            Message::Binary(code) if code.len() == 32 => {
                let code = std::str::from_utf8(&code).ok()?;
                Some(Self::Reload(Zeroizing::new(code.to_owned())))
            }
            _ => None,
        }
    }
}

pub(super) struct Connection {
    socket: WebSocket,
    origin: String,
    request: SessionRequest,
}

pub struct Session {
    pub(super) icons: Arc<Icons>,
    pub(super) socket: WebSocket,
    origin: String,
    pub(super) incoming: mpsc::Receiver<Connection>,
}

impl Session {
    pub(super) async fn issue_reload_code(&mut self) -> io::Result<ReloadCode> {
        let mut bytes = Zeroizing::new([0u8; 16]);
        SystemRandom::new()
            .fill(bytes.as_mut())
            .map_err(|_| io::Error::other("Cannot generate reload code"))?;
        let code = Zeroizing::new(format!("{:032x}", u128::from_be_bytes(*bytes)));
        let expected = ReloadCode::new(&code)?;
        timeout(
            Duration::from_secs(5),
            self.socket
                .send(Message::Binary(code.as_bytes().to_vec().into())),
        )
        .await?
        .map_err(io::Error::other)?;
        Ok(expected)
    }

    pub(super) async fn resume(&mut self, expected: ReloadCode) -> bool {
        let replacement = timeout(Duration::from_secs(5), async {
            while let Some(connection) = self.incoming.recv().await {
                if let SessionRequest::Reload(code) = connection.request
                    && connection.origin == self.origin
                    && expected.accepts(&code)
                {
                    return Some(connection.socket);
                }
            }
            None
        })
        .await;
        if let Ok(Some(socket)) = replacement {
            self.socket = socket;
            true
        } else {
            false
        }
    }
}

fn listener_address(name: &str, ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            ip.is_loopback()
                || ip.is_private()
                || (matches!(ip.octets(), [100, 64..=127, _, _])
                    && (name.eq_ignore_ascii_case("tailscale") || name == "tailscale0"))
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    }
}

pub async fn serve<F: Future<Output = io::Result<()>>>(
    icon_directory: std::path::PathBuf,
    mut run_session: impl FnMut(Session) -> F,
) -> Result<(), Box<dyn std::error::Error>> {
    let icons = Arc::new(Icons::new(icon_directory)?);
    let interfaces = if_addrs::get_if_addrs()?;
    let mut addresses = Vec::new();
    let mut listeners = Vec::new();
    for interface in &interfaces {
        let ip = interface.ip();
        if interface.is_oper_up()
            && listener_address(&interface.name, ip)
            && !addresses.contains(&ip)
        {
            listeners.push(TcpListener::bind((ip, PORT)).await?);
            addresses.push(ip);
        }
    }
    if listeners.is_empty() {
        return Err("No active local, LAN or Tailscale address".into());
    }
    let identity = rcgen::generate_simple_self_signed(
        addresses
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
    )?;
    let fingerprint = digest::digest(&digest::SHA256, identity.cert.der());
    let tls = ServerConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(
        vec![identity.cert.der().clone()],
        PrivatePkcs8KeyDer::from(identity.signing_key.serialize_der()).into(),
    )?;
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    startup::show(&interfaces, &addresses, PORT, fingerprint.as_ref());
    let (tx, mut rx) = mpsc::channel::<Connection>(1);
    let slots = Arc::new(Semaphore::new(16));
    let mut reconnect: Option<mpsc::Sender<Connection>> = None;
    let active = Fuse::<F>::terminated();
    tokio::pin!(active);
    loop {
        let incoming = futures_util::future::select_all(
            listeners.iter().map(|listener| Box::pin(listener.accept())),
        );
        tokio::select! {
            result = &mut active => {
                if let Err(error) = result {
                    eprintln!("Browser session ended: {error}");
                }
                icons.allow(std::iter::empty()).await;
                reconnect = None;
                startup::waiting();
            }
            Some(connection) = rx.recv() => {
                match (&reconnect, &connection.request) {
                    (Some(sender), SessionRequest::Reload(_)) => drop(sender.try_send(connection)),
                    (None, SessionRequest::Connect) => {
                        startup::connected();
                        let (sender, incoming) = mpsc::channel(1);
                        reconnect = Some(sender);
                        active.set(run_session(Session {
                            icons: icons.clone(),
                            socket: connection.socket,
                            origin: connection.origin,
                            incoming,
                        }).fuse());
                    }
                    (Some(_), SessionRequest::Connect) | (None, SessionRequest::Reload(_)) => continue,
                }
            }
            (connection, index, _) = incoming => {
                let (stream, _) = connection?;
                let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
                let address = listeners[index].local_addr()?;
                let router = routes(address, tx.clone(), slot, icons.clone());
                let service = TowerToHyperService::new(router);
                let tls = acceptor.clone();
                tokio::spawn(async move {
                    let serve = async move {
                        if address.ip().is_loopback() {
                            serve_http(stream,service).await;
                        } else if let Ok(stream) = tls.accept(stream).await {
                            serve_http(stream,service).await;
                        }
                    };
                    let _ = timeout(Duration::from_secs(15),serve).await;
                });
            }
        }
    }
}

async fn serve_http(
    stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    service: TowerToHyperService<Router>,
) {
    let _ = hyper::server::conn::http1::Builder::new()
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades()
        .await;
}

fn browser_host(address: SocketAddr, headers: &HeaderMap) -> Result<&str, StatusCode> {
    let host = headers
        .get("host")
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)?;
    if host == address.to_string()
        || (address.ip().is_loopback() && host == format!("localhost:{}", address.port()))
    {
        Ok(host)
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

fn routes(
    address: SocketAddr,
    tx: mpsc::Sender<Connection>,
    slot: OwnedSemaphorePermit,
    icons: Arc<Icons>,
) -> Router {
    let slot = Arc::new(slot);
    let (http, ws) = if address.ip().is_loopback() {
        ("http", "ws")
    } else {
        ("https", "wss")
    };
    let favicon = get(|| async {
        (
            [("content-type", "image/svg+xml")],
            include_str!("favicon.svg"),
        )
    });
    Router::new()
        .route(
            "/",
            get(move |headers: HeaderMap| async move {
                let host = browser_host(address, &headers)?;
                let policy = format!("default-src 'none'; img-src 'self' data:; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src {ws}://{host}; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
                Ok::<_, StatusCode>(([("cache-control", "no-store".to_owned()), ("content-security-policy", policy)], Html(include_str!("web.html"))))
            }),
        )
        .route("/icons/{key}", get(move |headers: HeaderMap, Path(key): Path<String>| async move {
            browser_host(address, &headers)?;
            let (mime, image) = icons.get(&key).await.ok_or(StatusCode::NOT_FOUND)?;
            Ok::<_, StatusCode>(([("content-type", mime), ("content-security-policy", "default-src 'none'; sandbox"), ("cache-control", "private, max-age=86400"), ("x-content-type-options", "nosniff"), ("cross-origin-resource-policy", "same-origin")], image))
        }))
        .route("/favicon.svg", favicon.clone())
        .route("/favicon.ico", favicon)
        .route("/wallet.css", get(|| async { ([("content-type", "text/css"), ("cache-control", "no-store")], include_str!("wallet.css")) }))
        .route("/client.js", get(|| async { ([("content-type", "text/javascript"), ("cache-control", "no-store")], include_str!("web.js")) }))
        .route(
            "/session",
            get(move |headers: HeaderMap, upgrade: WebSocketUpgrade| async move {
                let host = browser_host(address, &headers)?;
                let origin = format!("{http}://{host}");
                if headers.get("origin").is_none_or(|value| value != origin.as_str()) {
                    return Err(StatusCode::FORBIDDEN);
                }
                Ok(upgrade.max_message_size(65536).max_frame_size(65536).on_upgrade(move |mut socket| async move {
                    let _slot = slot;
                    let Ok(Some(Ok(message))) = timeout(Duration::from_secs(5), socket.recv()).await else { return };
                    if let Some(request) = SessionRequest::parse(message) {
                        drop(tx.try_send(Connection { socket, origin, request }));
                    }
                }))
            }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_host_allows_localhost_only_on_loopback_and_checks_the_port() {
        let check = |address: &str, host: &str| {
            let mut headers = HeaderMap::new();
            headers.insert("host", host.parse().unwrap());
            browser_host(address.parse().unwrap(), &headers).map(str::to_owned)
        };
        for address in ["127.0.0.1:8443", "[::1]:8443", "192.168.1.2:8443"] {
            assert_eq!(check(address, address).as_deref(), Ok(address));
        }
        let local = "localhost:8443";
        for address in ["127.0.0.1:8443", "[::1]:8443"] {
            assert_eq!(check(address, local).as_deref(), Ok(local));
        }
        assert_eq!(check("192.168.1.2:8443", local), Err(StatusCode::FORBIDDEN));
        for host in ["localhost:8080", "localhost.example:8443", "127.0.0.2:8443"] {
            assert_eq!(check("127.0.0.1:8443", host), Err(StatusCode::FORBIDDEN));
        }
    }

    #[test]
    fn only_local_lan_and_tailscale_addresses_get_listeners() {
        let allowed = |name, ip: &str| listener_address(name, ip.parse().unwrap());
        assert!(allowed("Tailscale", "100.88.1.2"));
        assert!(allowed("tailscale0", "100.88.1.2"));
        assert!(allowed("Tailscale", "fd7a:115c:a1e0::1"));
        assert!(allowed("WiFi", "192.168.1.2"));
        assert!(allowed("WiFi", "fd12::1"));
        assert!(allowed("lo", "::1"));
        assert!(allowed("lo", "127.0.0.1"));
        assert!(!allowed("Ethernet", "100.88.1.2"));
        assert!(!allowed("Tailscale", "100.128.1.2"));
        assert!(!allowed("WiFi", "203.0.113.5"));
        assert!(!allowed("WiFi", "2001:db8::1"));
        assert!(!allowed("WiFi", "fe80::1"));
        assert!(!allowed("Ethernet", "169.254.1.2"));
    }

    #[test]
    fn fresh_connections_and_reloads_use_distinct_messages() {
        assert!(matches!(
            SessionRequest::parse(Message::Text("connect".into())),
            Some(SessionRequest::Connect)
        ));
        let code = "0123456789abcdef0123456789abcdef";
        assert!(SessionRequest::parse(Message::Text(code.into())).is_none());
        assert!(SessionRequest::parse(Message::Binary("connect".into())).is_none());
        let Some(SessionRequest::Reload(received)) =
            SessionRequest::parse(Message::Binary(code.into()))
        else {
            panic!("expected reload request");
        };
        let expected = ReloadCode::new(code).unwrap();
        assert!(expected.accepts(&received));
        assert!(!expected.accepts("0123456789abcdef0123456789abcde0"));
    }
}

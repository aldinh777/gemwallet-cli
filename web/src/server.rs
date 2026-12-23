use super::{Session, startup};
use axum::{
    Router,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::get,
};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use ring::{digest, hmac, rand::SystemRandom};
use std::{
    io::{self, IsTerminal},
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::{Instant, timeout},
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer},
};
use zeroize::Zeroizing;

const PORT: u16 = 8443;

struct Login {
    key: hmac::Key,
    tag: hmac::Tag,
}

impl Login {
    fn new(password: &str) -> io::Result<Self> {
        if password.trim().chars().count() < 12 || password.len() > 256 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Use at least 12 characters and at most 256 bytes for the browser password",
            ));
        }
        let key = hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new())
            .map_err(|_| io::Error::other("Cannot generate login key"))?;
        let tag = hmac::sign(&key, password.as_bytes());
        Ok(Self { key, tag })
    }

    fn prompt() -> io::Result<Self> {
        let password = if io::stdin().is_terminal() {
            startup::password_prompt();
            Zeroizing::new(rpassword::prompt_password("  Browser password  ")?)
        } else {
            let mut line = Zeroizing::new(String::new());
            io::stdin().read_line(&mut line)?;
            line
        };
        Self::new(password.trim_end_matches(['\r', '\n']))
    }

    fn accepts(&self, password: &str) -> bool {
        hmac::verify(&self.key, password.as_bytes(), self.tag.as_ref()).is_ok()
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

pub async fn connect() -> Result<Session, Box<dyn std::error::Error>> {
    let login = Login::prompt()?;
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
    let (tx, mut rx) = mpsc::channel::<(WebSocket, Zeroizing<String>)>(1);
    let slots = Arc::new(Semaphore::new(16));
    let mut next_attempt = Instant::now();
    loop {
        let incoming = futures_util::future::select_all(
            listeners.iter().map(|listener| Box::pin(listener.accept())),
        );
        tokio::select! {
            Some((socket, password)) = rx.recv() => {
                if Instant::now() < next_attempt { continue; }
                if login.accepts(&password) {
                    startup::connected();
                    return Ok(Session(socket));
                }
                next_attempt = Instant::now() + Duration::from_secs(2);
            }
            (connection, index, _) = incoming => {
                let (stream, _) = connection?;
                let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
                let tls = acceptor.clone();
                let address = listeners[index].local_addr()?;
                let router = routes(address, tx.clone(), slot);
                let service = TowerToHyperService::new(router);
                tokio::spawn(async move {
                    let _ = timeout(Duration::from_secs(15), async {
                        let stream = tls.accept(stream).await?;
                        hyper::server::conn::http1::Builder::new().keep_alive(false).serve_connection(TokioIo::new(stream), service).with_upgrades().await.map_err(io::Error::other)
                    }).await;
                });
            }
        }
    }
}

fn routes(
    address: SocketAddr,
    tx: mpsc::Sender<(WebSocket, Zeroizing<String>)>,
    slot: OwnedSemaphorePermit,
) -> Router {
    let origin = format!("https://{address}");

    let slot = Arc::new(slot);
    Router::new()
        .route(
            "/",
            get(move || async move {
                let policy = format!("default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src wss://{address}; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
                ([("cache-control", "no-store".to_owned()), ("content-security-policy", policy)], Html(include_str!("web.html")))
            }),
        )
        .route("/wallet.css", get(|| async { ([("content-type", "text/css"), ("cache-control", "no-store")], include_str!("wallet.css")) }))
        .route("/client.js", get(|| async { ([("content-type", "text/javascript"), ("cache-control", "no-store")], include_str!("web.js")) }))
        .route(
            "/session",
            get(move |headers: HeaderMap, upgrade: WebSocketUpgrade| async move {
                if headers.get("origin").is_none_or(|value| value != origin.as_str()) {
                    return Err(StatusCode::FORBIDDEN);
                }
                Ok(upgrade.max_message_size(65536).max_frame_size(65536).on_upgrade(move |mut socket| async move {
                    let _slot = slot;
                    if let Ok(Some(Ok(Message::Text(password)))) = timeout(Duration::from_secs(5), socket.recv()).await
                        && password.len() <= 256
                    {
                        drop(tx.try_send((socket, Zeroizing::new(password.to_string()))));
                    }
                }))
            }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn browser_login_rejects_short_and_wrong_passwords() {
        assert!(Login::new("too short").is_err());
        let login = Login::new("test browser only").unwrap();
        assert!(!login.accepts("test browser Only"));
        assert!(login.accepts("test browser only"));
    }
}

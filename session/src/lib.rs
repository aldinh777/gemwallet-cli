pub mod app;
pub mod backup;
pub mod contacts;
pub mod contract;
pub mod debug_log;
pub mod display_currency;
pub mod message;
pub mod network;
mod rekey;
pub mod statistics;
pub mod storage;
pub mod swap;
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(windows, path = "unlock_cache_windows.rs")]
mod unlock_cache;
pub mod wallet_service;

pub mod input;
pub mod presentation;

use std::sync::Arc;
use tokio::sync::mpsc;

use app::App;
use network::WalletNetwork;
use storage::LocalStore;
use wallet_service::WalletService;

pub async fn open_app(store: Arc<LocalStore>, remember_allowed: bool) -> std::io::Result<(App, mpsc::UnboundedReceiver<app::BackgroundEvent>)> {
    let wallet_service = Arc::new(WalletService::open(store.clone(), remember_allowed).map_err(std::io::Error::other)?);
    let network = Arc::new(WalletNetwork::new(store.clone()));
    network.seed_default_public_nodes().await;

    let (event_tx, event_rx) = mpsc::unbounded_channel();
    let mut app = App::new(store, wallet_service, network, event_tx);
    if let Ok(value) = std::env::var("GEMWALLET_REFRESH_SECONDS") {
        app.portfolio.refresh_seconds = value.parse::<u32>().ok().filter(|n| *n >= 30).unwrap_or(0);
    }
    Ok((app, event_rx))
}

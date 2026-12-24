use gemstone::config::image::GemImage;
use gemstone::services::portfolio::wallet::{FetchStatus, GemWalletPortfolio};
use gemstone::services::wallet::rules::WalletAction;
use primitives::AssetId;
use serde_json::{Value, json};

use crate::{bundled_icon, token_icon};

pub const ICON_PREFIX: &str = "data:image/png;base64,";

enum AssetIcon<'a> {
    Bundled(&'a str),
    Remote(String),
}

fn icon_source(id: &AssetId) -> AssetIcon<'_> {
    use primitives::known_assets;
    let Some(token) = &id.token_id else {
        return AssetIcon::Bundled(id.chain.as_ref());
    };
    let token = if primitives::EVMChain::from_chain(id.chain).is_some() {
        gem_evm::ethereum_address_checksum_or_original(token)
    } else {
        token.clone()
    };
    let asset_id = AssetId::token(id.chain, token);
    for (name, ids) in [
        ("usdc", &known_assets::USDC_ASSET_IDS),
        ("usdt", &known_assets::USDT_ASSET_IDS),
        ("usde", &known_assets::USDE_ASSET_IDS),
        ("pyusd", &known_assets::PYUSD_ASSET_IDS),
    ] {
        if ids.contains(&asset_id) {
            return AssetIcon::Bundled(name);
        }
    }
    for (name, asset) in [
        ("wbtc", &known_assets::ETHEREUM_WBTC),
        ("cbbtc", &known_assets::ETHEREUM_CBBTC),
        ("dai", &known_assets::ETHEREUM_DAI),
        ("eurc", &known_assets::ARC_EURC),
    ] {
        if asset.id == asset_id {
            return AssetIcon::Bundled(name);
        }
    }
    AssetIcon::Remote(GemImage::Asset { asset_id }.url())
}

pub fn asset_icon(id: &AssetId) -> Option<String> {
    match icon_source(id) {
        AssetIcon::Bundled(name) => bundled_icon(name),
        AssetIcon::Remote(url) => Some(token_icon(&url)),
    }
}

pub fn remote_icon(id: &AssetId) -> Option<String> {
    match icon_source(id) {
        AssetIcon::Bundled(_) => None,
        AssetIcon::Remote(url) => Some(url),
    }
}

pub fn explorer_link(value: &str) -> Option<String> {
    let url = url::Url::parse(value).ok()?;
    (matches!(url.scheme(), "https" | "http")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

pub fn status(state: FetchStatus) -> &'static str {
    match state {
        FetchStatus::Pending => "pending",
        FetchStatus::Failed(_) => "failed",
        FetchStatus::Success => "success",
        FetchStatus::Idle => "idle",
    }
}

pub(crate) fn action_name(action: &WalletAction) -> &'static str {
    match action {
        WalletAction::Seed => "exportSeed",
        WalletAction::PrivateKey => "exportKey",
        WalletAction::Sign => "signText",
        WalletAction::Verify => "verifyText",
    }
}

pub fn wallets(portfolio: &GemWalletPortfolio) -> Vec<Value> {
    let active = portfolio.active_wallet.as_ref().map(|wallet| &wallet.id);
    portfolio
        .wallets
        .iter()
        .map(|wallet| {
            let actions = WalletAction::options(wallet)
                .iter()
                .map(action_name)
                .collect::<Vec<_>>();
            json!({
                "name": wallet.name,
                "id": wallet.id.id(),
                "icon": wallet.image_url.as_deref().filter(|img| img.starts_with(ICON_PREFIX)),
                "kind": format!("{:?}",wallet.wallet_type),
                "actions": actions,
                "active": active == Some(&wallet.id)
            })
        })
        .collect()
}

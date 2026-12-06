use primitives::GEM_API_HOST;

#[derive(Clone)]
pub enum PublicUrl {
    Website,
    Assets,
    PrivacyPolicy,
    TermsOfService,
    Support,
}

pub const WEBSITE_URL: &str = "https://gemwallet.com";
pub const ASSETS_URL: &str = "https://assets.gemwallet.com";
pub const API_URL: &str = "https://api.gemwallet.com";
pub const DEVICE_STREAM_PATH: &str = "/v1/devices/stream";

pub fn device_stream_url() -> String {
    format!("wss://{GEM_API_HOST}{DEVICE_STREAM_PATH}")
}

impl PublicUrl {
    pub fn url(&self) -> String {
        match self {
            Self::Website => WEBSITE_URL.to_string(),
            Self::Assets => ASSETS_URL.to_string(),
            Self::PrivacyPolicy => format!("{WEBSITE_URL}/privacy"),
            Self::TermsOfService => format!("{WEBSITE_URL}/terms"),
            Self::Support => format!("{WEBSITE_URL}/support"),
        }
    }
}

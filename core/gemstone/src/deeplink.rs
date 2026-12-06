pub use links::{Deeplink, UrlAction};

#[derive(Default)]
pub struct GemDeeplinkService {}

impl GemDeeplinkService {
    pub fn new() -> Self {
        Self {}
    }

    pub fn url_action(&self, url: String) -> Option<UrlAction> {
        ::payment::classify_url(&url)
    }

    pub fn build_url(&self, deeplink: Deeplink) -> String {
        deeplink.to_url()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deeplink() {
        let service = GemDeeplinkService::new();
        let rewards = Deeplink::Rewards { code: Some("gemcoder".to_string()) };
        assert_eq!(service.build_url(rewards), "https://gemwallet.com/rewards?code=gemcoder");
    }
}

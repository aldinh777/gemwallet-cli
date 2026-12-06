use crate::{Device, DeviceLocale, currency::Currency};

impl Device {
    pub fn mock() -> Self {
        Self {
            id: "test-device-id".to_string(),
            os: "Linux".to_string(),
            model: "CLI".to_string(),
            token: "test-token-123".to_string(),
            locale: DeviceLocale::EN,
            version: "1.0.0".to_string(),
            currency: Currency::USD,
            is_push_enabled: true,
            is_price_alerts_enabled: Some(true),
            subscriptions_version: 1,
        }
    }

    pub fn mock_with(is_push_enabled: bool, token: String, is_price_alerts_enabled: Option<bool>) -> Self {
        Self {
            is_push_enabled,
            token,
            is_price_alerts_enabled,
            ..Self::mock()
        }
    }
}

use gemstone::services::wallet::rules::WalletAction;
use primitives::Wallet;
use serde::Deserialize;

use crate::view::{ICON_PREFIX, action_name};

#[derive(Deserialize)]
pub struct Action {
    pub(crate) revision: u64,
    pub name: String,
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    fields: std::collections::HashMap<String, String>,
}

impl Action {
    pub fn wallet_icon(&self) -> Option<String> {
        let rgba = gem_encoding::decode_base64(self.field("pixels")).ok()?;
        if rgba.len() != 64 * 64 * 4 {
            return None;
        }
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 64, 64);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&rgba).ok()?;
            writer.finish().ok()?;
        }
        Some(format!(
            "{ICON_PREFIX}{}",
            gem_encoding::encode_base64(&bytes)
        ))
    }

    pub fn wallet_action(&self, wallet: &Wallet) -> Option<WalletAction> {
        WalletAction::options(wallet)
            .iter()
            .copied()
            .find(|action| action_name(action) == self.name)
    }

    pub fn transfer_amount(&self) -> Result<Option<&str>, &'static str> {
        if self.field("maximum") == "yes" {
            return Ok(None);
        }
        let amount = self.field("amount");
        if amount.is_empty() || !amount.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return Err("Enter an amount in asset units");
        }
        Ok(Some(amount))
    }

    pub fn field(&self, name: &str) -> &str {
        self.fields
            .get(name)
            .map(String::as_str)
            .unwrap_or_default()
    }
}

impl Drop for Action {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        for value in self.fields.values_mut() {
            value.zeroize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn transfer_amount_requires_an_explicit_maximum_or_asset_units() {
        let prepare = |fields| {
            serde_json::from_value::<Action>(
                json!({"revision": 1, "name": "prepare", "fields": fields}),
            )
            .unwrap()
        };
        assert_eq!(
            prepare(json!({"amount":"1.25"})).transfer_amount(),
            Ok(Some("1.25"))
        );
        assert_eq!(
            prepare(json!({"maximum":"yes"})).transfer_amount(),
            Ok(None)
        );
        for fields in [
            json!({}),
            json!({"maximum":"true"}),
            json!({"amount":"1e8"}),
            json!({"amount":"-1"}),
        ] {
            assert!(prepare(fields).transfer_amount().is_err());
        }
    }
}

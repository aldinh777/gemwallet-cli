use serde::{Deserialize, Serialize};

use crate::Features;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigResponse {
    pub versions: ConfigVersions,
    pub swap: SwapConfig,
    pub features: Features,
    pub country: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwapConfig {
    pub enabled_providers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigVersions {
    pub fiat_on_ramp_assets: i32,
    pub fiat_off_ramp_assets: i32,
    pub swap_assets: i32,
}

use primitives::{Asset, AssetId, Wallet};

use crate::services::assets::model::GemAssetText;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GemReceiveWarning {
    AssetNetwork { symbol: String, network: String },
    NoDestinationTagRequired,
    NoMemoRequired,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GemReceiveAssetState {
    pub asset: GemAssetText,
    pub warnings: Vec<GemReceiveWarning>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GemReceiveNetworks {
    pub networks: Vec<GemReceiveNetwork>,
    pub shows_selector: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GemReceiveNetwork {
    pub asset_id: AssetId,
    pub row: crate::services::chain::GemChainRow,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GemReceiveSession {
    pub source: Asset,
    pub associations: Vec<AssetId>,
}

pub fn new_receive_session(asset: Asset) -> GemReceiveSession {
    GemReceiveSession { source: asset, associations: vec![] }
}

impl GemReceiveSession {
    pub fn on_associations(&self, associations: Vec<AssetId>) -> Self {
        Self { associations, ..self.clone() }
    }

    pub fn networks(&self, wallet: Wallet) -> GemReceiveNetworks {
        super::rules::networks(&self.source, self.associations.clone(), &wallet)
    }
}

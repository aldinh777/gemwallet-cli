use serde::{Deserialize, Serialize};
use serde_serializers::deserialize_u64_from_str;

#[derive(Deserialize)]
pub struct MasterchainResponse {
    pub ok: bool,
    pub result: MasterchainInfo,
}

#[derive(Deserialize)]
pub struct MasterchainInfo {
    pub init: InitialBlock,
}

#[derive(Deserialize)]
pub struct InitialBlock {
    pub workchain: i32,
    pub seqno: u64,
    pub root_hash: String,
}

impl MasterchainResponse {
    pub fn genesis_hash(self) -> Option<String> {
        let block = self.result.init;
        (self.ok && block.workchain == -1 && block.seqno == 0 && !block.root_hash.is_empty()).then_some(block.root_hash)
    }
}

#[cfg(test)]
#[test]
fn only_initial_masterchain_block_identifies_network() {
    let hash = |seqno, workchain| {
        let response: MasterchainResponse = serde_json::from_value(serde_json::json!({
            "ok": true, "result": {"init": {"workchain": workchain, "seqno": seqno, "root_hash": "genesis"}}
        }))
        .unwrap();
        response.genesis_hash()
    };
    assert_eq!(hash(0, -1).as_deref(), Some("genesis"));
    assert_eq!(hash(1, -1), None);
    assert_eq!(hash(0, 0), None);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chainhead {
    pub last: BlockInfo,
    #[serde(rename = "first")]
    pub first: BlockInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockInfo {
    pub seqno: u64,
    pub root_hash: String,
    #[serde(deserialize_with = "deserialize_u64_from_str")]
    pub gen_utime: u64,
}

use serde::Deserialize;

#[derive(Deserialize)]
pub struct ContractResponse {
    pub address: String,
    pub contract_info: ContractInfo,
}

#[derive(Deserialize)]
pub struct ContractInfo {
    pub code_id: String,
}

impl ContractResponse {
    pub fn matches(&self, target: &str) -> bool {
        self.address == target && self.contract_info.code_id.parse::<u64>().is_ok_and(|id| id > 0)
    }
}

#[cfg(test)]
#[test]
fn contract_requires_matching_address_and_deployed_code() {
    let mut response: ContractResponse = serde_json::from_str(r#"{"address":"target","contract_info":{"code_id":"1"}}"#).unwrap();
    assert!(response.matches("target"));
    assert!(!response.matches("other"));
    response.contract_info.code_id = "0".into();
    assert!(!response.matches("target"));
}

#[derive(Debug, Deserialize)]
pub struct SmartQueryResponse<T> {
    pub data: T,
}

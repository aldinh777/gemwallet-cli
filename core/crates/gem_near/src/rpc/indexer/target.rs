use gem_client::Target;

#[derive(Clone, Debug)]
pub enum FastNearTarget {
    Transfers,
    Transactions,
    Staking { account_id: String },
}

impl Target for FastNearTarget {
    fn path(&self) -> String {
        match self {
            Self::Transfers => "/v0/transfers".to_string(),
            Self::Transactions => "/v0/transactions".to_string(),
            Self::Staking { account_id } => format!("/v1/account/{account_id}/staking"),
        }
    }
}

use primitives::{Wallet, WalletId, WalletListItem, WalletType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockPasswordRequirement {
    CreateNew,
    VerifyExisting,
    AlreadyUnlocked,
}

impl LockPasswordRequirement {
    pub fn for_session(has_keys: bool, unlocked: bool) -> Self {
        match (has_keys, unlocked) {
            (false, _) => Self::CreateNew,
            (true, true) => Self::AlreadyUnlocked,
            (true, false) => Self::VerifyExisting,
        }
    }

    pub fn validate(self, byte_count: usize, confirmation_matches: bool) -> Result<(), &'static str> {
        match self {
            Self::AlreadyUnlocked => Ok(()),
            Self::VerifyExisting if byte_count == 0 => Err("Enter your existing lock password"),
            Self::VerifyExisting => Ok(()),
            Self::CreateNew if byte_count < 6 => Err("Lock password must be at least 6 characters"),
            Self::CreateNew if !confirmation_matches => Err("Lock passwords do not match"),
            Self::CreateNew => Ok(()),
        }
    }
}

pub fn shows_rewards(wallets: &[WalletListItem]) -> bool {
    wallets.is_empty() || wallets.iter().any(|wallet| wallet.id.wallet_type() == WalletType::Multicoin)
}

pub fn rewards_wallets(wallets: Vec<Wallet>) -> Vec<Wallet> {
    wallets.into_iter().filter(|wallet| wallet.wallet_type == WalletType::Multicoin).collect()
}

pub fn can_choose_wallet(wallets: &[Wallet]) -> bool {
    wallets.len() > 1
}

pub fn rewards_wallet<'a>(wallets: &'a [Wallet], requested: Option<&WalletId>, current: Option<&WalletId>) -> Option<&'a Wallet> {
    let find = |wallet_id: Option<&WalletId>| wallet_id.and_then(|wallet_id| wallets.iter().find(|wallet| &wallet.id == wallet_id));
    find(requested).or_else(|| find(current)).or_else(|| wallets.first())
}

#[cfg(test)]
mod tests {
    use super::*;
    use primitives::Chain;

    #[test]
    fn test_onboarding_password_depends_on_existing_keys_and_session_access() {
        let create = LockPasswordRequirement::for_session(false, true);
        assert_eq!(create, LockPasswordRequirement::CreateNew);
        assert_eq!(LockPasswordRequirement::for_session(false, false), create);
        assert!(create.validate(5, true).is_err());
        assert!(create.validate(6, false).is_err());
        assert_eq!(create.validate(6, true), Ok(()));
        let locked = LockPasswordRequirement::for_session(true, false);
        assert_eq!(locked, LockPasswordRequirement::VerifyExisting);
        assert!(locked.validate(0, true).is_err());
        assert_eq!(locked.validate(1, false), Ok(()));
        let unlocked = LockPasswordRequirement::for_session(true, true);
        assert_eq!(unlocked, LockPasswordRequirement::AlreadyUnlocked);
        assert_eq!(unlocked.validate(0, false), Ok(()));
    }

    #[test]
    fn test_rewards_wallet_keeps_the_chosen_wallet_then_the_current_one_then_the_first() {
        let single = Wallet::mock_with_type(WalletType::Single, &[]);
        let chosen = WalletId::Multicoin("chosen".to_string());
        let current = WalletId::Multicoin("current".to_string());
        let first = WalletId::Multicoin("first".to_string());
        let wallets = rewards_wallets(vec![
            single.clone(),
            Wallet::mock_with_id(first.clone(), &[]),
            Wallet::mock_with_id(current.clone(), &[]),
            Wallet::mock_with_id(chosen.clone(), &[]),
        ]);
        let selected = |requested: Option<&WalletId>, current: Option<&WalletId>| rewards_wallet(&wallets, requested, current).map(|wallet| wallet.id.clone());

        assert_eq!(wallets.iter().map(|wallet| wallet.id.clone()).collect::<Vec<_>>(), vec![first.clone(), current.clone(), chosen.clone()]);
        assert_eq!(selected(Some(&chosen), Some(&current)), Some(chosen.clone()));
        assert_eq!(selected(None, Some(&current)), Some(current.clone()));
        assert_eq!(
            selected(Some(&WalletId::Multicoin("deleted".to_string())), Some(&current)),
            Some(current.clone()),
            "a chosen wallet that is gone falls back to the current one"
        );
        assert_eq!(selected(None, Some(&single.id)), Some(first), "a current wallet that cannot earn rewards falls back to the first that can");
        assert!(rewards_wallet(&[], None, Some(&current)).is_none());
    }

    #[test]
    fn test_a_wallet_can_be_chosen_only_when_there_is_more_than_one() {
        let wallet = Wallet::mock_with_type(WalletType::Multicoin, &[]);

        assert!(!can_choose_wallet(&[]));
        assert!(!can_choose_wallet(std::slice::from_ref(&wallet)));
        assert!(can_choose_wallet(&[wallet.clone(), wallet]));
    }

    #[test]
    fn test_rewards_need_a_multicoin_wallet_but_stay_visible_before_wallets_load() {
        assert!(shows_rewards(&[]));
        let single = WalletListItem::mock_with_id(WalletId::Single(Chain::Ethereum, "0x1".to_string()));
        assert!(!shows_rewards(std::slice::from_ref(&single)));
        assert!(shows_rewards(&[single, WalletListItem::mock()]));
    }
}

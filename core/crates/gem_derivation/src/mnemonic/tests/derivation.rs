use primitives::{Chain, WalletType, hex};

use crate::{ALGORAND_NATIVE_PATH, AccountDerivationError, TON_NATIVE_PATH, TonWalletVersion, derive_account_from_mnemonic_path, derive_wallet_id_from_account, ton_wallet_accounts, ton_wallet_version};

use super::super::derivation::{
    account_index_from_derivation_path, derive_accounts_from_mnemonic, derive_accounts_from_mnemonic_with_passphrase, derive_accounts_from_mnemonic_with_passphrase_at_index, derive_bitcoin_accounts_for_chain_with_passphrase_at_index,
    derive_private_key_from_mnemonic, derive_private_key_from_mnemonic_with_passphrase_for_account_path, supports_sibling_account_derivation,
};
use super::{PHRASE, TEST_PHRASE, bitcoin_family_v3_vectors, expected_derivation};

#[test]
fn test_algorand_native_derivation() {
    let mut words = ["ability"; 25];
    words[23] = "absent";
    words[24] = "tree";
    let phrase = words.join(" ");
    let account = derive_account_from_mnemonic_path(&phrase, "", Chain::Algorand, ALGORAND_NATIVE_PATH).unwrap();
    assert_eq!(account.address, "JVAJ6LSUTYTNUD7CBEXR5EY5UGJH4YHX4NEXYF7CFDGM5J37HD6FMAC32Y");
    assert_eq!(account.derivation_path, ALGORAND_NATIVE_PATH);
    assert!(derive_account_from_mnemonic_path(&phrase, "extra", Chain::Algorand, ALGORAND_NATIVE_PATH).is_err());
    assert!(derive_account_from_mnemonic_path(&phrase, "", Chain::Solana, ALGORAND_NATIVE_PATH).is_err());
    assert!(derive_account_from_mnemonic_path(&phrase, "", Chain::Algorand, "m/44'/283'/0'/0'/0'").is_err());
}

#[test]
fn test_ton_native_derivation() {
    let mut words = ["abandon"; 24];
    for index in [15, 16, 18, 19] {
        words[index] = "ability";
    }
    let phrase = words.join(" ");
    let account = derive_account_from_mnemonic_path(&phrase, "", Chain::Ton, TON_NATIVE_PATH).unwrap();
    assert_eq!(account.extended_public_key.as_deref(), Some("2a3a95cb4565599ee9f1a052a65dc9748bf8835a85a74e0ce75031195d5e3b99"));
    assert_eq!(account.derivation_path, TON_NATIVE_PATH);
    assert!(derive_account_from_mnemonic_path(&phrase, "extra", Chain::Ton, TON_NATIVE_PATH).is_err());
    assert!(derive_account_from_mnemonic_path(&phrase, "", Chain::Solana, TON_NATIVE_PATH).is_err());
    assert!(derive_account_from_mnemonic_path(&phrase, "", Chain::Ton, "m/44'/607'/0'").is_err());
}

#[test]
fn test_derive_accounts_from_mnemonic_selected_chains() {
    let accounts = derive_accounts_from_mnemonic(PHRASE, vec![Chain::Ethereum, Chain::Tron, Chain::Solana, Chain::Aptos, Chain::Sui, Chain::Near, Chain::Stellar, Chain::Algorand]).unwrap();

    assert_eq!(accounts[0].chain, Chain::Ethereum);
    assert_eq!(accounts[0].address, "0x9858EfFD232B4033E47d90003D41EC34EcaEda94");
    assert_eq!(accounts[0].derivation_path, "m/44'/60'/0'/0/0");
    assert_eq!(accounts[1].address, "TUEZSdKsoDHQMeZwihtdoBiN46zxhGWYdH");
    assert_eq!(accounts[2].address, "HAgk14JpMQLgt6rVgv7cBQFJWFto5Dqxi472uT3DKpqk");
    assert_eq!(accounts[2].derivation_path, "m/44'/501'/0'/0'");
    assert_eq!(accounts[3].address, "0xeb663b681209e7087d681c5d3eed12aaa8e1915e7c87794542c3f96e94b3d3bf");
    assert_eq!(accounts[4].address, "0x5e93a736d04fbb25737aa40bee40171ef79f65fae833749e3c089fe7cc2161f1");
    assert_eq!(accounts[5].address, "5510e2b44cae6eb807e3e0e45d579dda058c274abcba15e5cb84636f5d1ee412");
    assert_eq!(accounts[6].address, "GB3JDWCQJCWMJ3IILWIGDTQJJC5567PGVEVXSCVPEQOTDN64VJBDQBYX");
    assert_eq!(accounts[7].address, "EP2D7TV7IAFANZHK3B6QLKB53N5UTD7RARVXZTWCPCRQQBKYVGM2XIMT2Q");
}

#[test]
fn test_derive_accounts_from_mnemonic_deduplicates_and_rejects_empty_chains() {
    let accounts = derive_accounts_from_mnemonic(PHRASE, vec![Chain::Ethereum, Chain::Ethereum]).unwrap();
    assert_eq!(accounts.len(), 1);

    assert_eq!(derive_accounts_from_mnemonic(PHRASE, vec![Chain::Cardano]).unwrap().len(), 1);
    assert_eq!(
        derive_accounts_from_mnemonic(PHRASE, Vec::new()).unwrap_err(),
        AccountDerivationError::invalid_input("mnemonic derivation requires at least one chain")
    );
}

#[test]
fn test_derive_accounts_from_mnemonic_bitcoin_family_v3_vectors() {
    for vector in bitcoin_family_v3_vectors() {
        let account = derive_accounts_from_mnemonic(&vector.phrase, vec![vector.chain]).unwrap().remove(0);
        assert_eq!(account.address, vector.address);
        assert_eq!(account.extended_public_key.as_deref(), Some(vector.extended_public_key.as_str()));
    }

    let bitcoincash = derive_accounts_from_mnemonic(TEST_PHRASE, vec![Chain::BitcoinCash]).unwrap().remove(0);
    assert_eq!(bitcoincash.address, "qq29xrkkd68alnrca375qlfyhwdqdkevsvmgkq9cmw");
    assert_eq!(
        bitcoincash.extended_public_key.as_deref(),
        Some("xpub6Cd3LU6iyrbbhxPRYZpE5hGUdmrQVpQ79i9RYNLrs2iVrtYkKRv6swMWeTpPfomebgisrRGPrFvt1qaFiZLLuQdSFRVBWdbKD4HWnMrFsjR")
    );
}

#[test]
fn test_derive_accounts_public_key() {
    let accounts = derive_accounts_from_mnemonic(TEST_PHRASE, vec![Chain::Ethereum, Chain::Solana, Chain::Cosmos, Chain::Bitcoin, Chain::Cardano]).unwrap();

    assert_eq!(
        accounts[0].extended_public_key.as_deref(),
        Some("045515e0ac635b35f12639f7df11f4488ba2f3dfa3ba4e11e286cfb59c45af60d8455161a6f2294f567ac4d8bc70fb26abd78338cbb5f9f238bdb5a875b390eaa2")
    );
    assert_eq!(accounts[1].extended_public_key.as_deref(), Some("34bee4f639dc054e05c01a0d196aed6db69d56e4ea920b3c022d2f0d5bce73a9"));
    assert_eq!(accounts[2].extended_public_key.as_deref(), Some("032c95c627ec384f7b96fff253371673d7846063e52742d79f97235859d6061b04"));
    assert_eq!(
        accounts[3].extended_public_key.as_deref(),
        Some("zpub6qQxTLc1Xa8mbCLj7CUrdLogszRJeCcVx8cKYs5HuH9UURf5nB7kmBBJbL5nvxZcYF7EXNU9zP8pWbqYxCLdW26bqq6tDuxxWVkjmn8Fks9")
    );
    assert_eq!(accounts[4].extended_public_key, None);
}

#[test]
fn test_mnemonic_derivation_coverage_for_every_chain() {
    for chain in Chain::all() {
        let expected = expected_derivation(chain);
        let accounts = derive_accounts_from_mnemonic(PHRASE, vec![chain]).unwrap();
        assert!(accounts.iter().all(|account| account.chain == chain));
        if chain == Chain::Polkadot {
            assert_eq!(accounts.len(), 2);
            assert_eq!(accounts[0].address, "14E9StbjYhJiAfsNMEcq5tETq79Q6EqaGyebdziY214hNWDH");
            assert_eq!(accounts[0].derivation_path, "m/44'/354'/0'/0'/0'");
            assert_eq!(accounts[1].address, expected.address);
            assert_eq!(accounts[1].derivation_path, "substrate");
        } else if chain == Chain::Kusama {
            assert_eq!(accounts.len(), 2);
            assert_eq!(accounts[0].address, expected.address);
            assert_eq!(accounts[0].derivation_path, expected.path);
            assert_eq!(accounts[1].address, "D8B1pUPu14f4NssXcTgwecFjbRX32aes3v3vqdbUcXzQG9R");
            assert_eq!(accounts[1].derivation_path, "m/44'/434'/0'/0'/0'");
        } else if chain == Chain::Ton {
            assert_eq!(accounts.len(), 2);
            assert_eq!(accounts[0].address, expected.address);
            assert_eq!(accounts[1].address, "UQBHyu-oZVDHRYQ1-rKlGqpHy5yAqanPBirEQNMNOmfHLtaT");
            assert_eq!(accounts[0].extended_public_key, accounts[1].extended_public_key);
            assert!(accounts.iter().all(|account| account.derivation_path == expected.path));
        } else {
            assert_eq!(accounts.len(), 1);
            assert_eq!(accounts[0].address, expected.address);
            assert_eq!(accounts[0].derivation_path, expected.path);
        }
    }
}

#[test]
fn test_ton_wallet_accounts_verify_stored_address() {
    let accounts = derive_accounts_from_mnemonic_with_passphrase(PHRASE, "346", vec![Chain::Ton]).unwrap();
    assert!(accounts.iter().all(|account| account.derivation_path == "m/44'/607'/0'"));
    assert_eq!(ton_wallet_version(&accounts[0], None), Some(TonWalletVersion::V4R2));
    assert_eq!(ton_wallet_version(&accounts[1], None), Some(TonWalletVersion::W5));
    assert_eq!(ton_wallet_accounts(&accounts[1], None).unwrap().as_slice(), accounts);

    let mut mismatched = accounts[1].clone();
    mismatched.extended_public_key = Some(hex::encode([0u8; 32]));
    assert_eq!(ton_wallet_version(&mismatched, None), None);
    assert!(ton_wallet_accounts(&mismatched, None).is_err());
}

#[test]
fn test_mnemonic_wallet_id() {
    let ethereum = derive_accounts_from_mnemonic(PHRASE, vec![Chain::Ethereum]).unwrap().remove(0);
    let solana = derive_accounts_from_mnemonic(PHRASE, vec![Chain::Solana]).unwrap().remove(0);

    assert_eq!(derive_wallet_id_from_account(&ethereum, WalletType::Multicoin).unwrap().to_string(), "multicoin_0x9858EfFD232B4033E47d90003D41EC34EcaEda94");
    assert_eq!(derive_wallet_id_from_account(&solana, WalletType::Single).unwrap().to_string(), "single_solana_HAgk14JpMQLgt6rVgv7cBQFJWFto5Dqxi472uT3DKpqk");
}

#[test]
fn test_derive_private_key_from_mnemonic() {
    let private_key = derive_private_key_from_mnemonic(PHRASE, Chain::Ethereum).unwrap();

    assert_eq!(private_key.len(), 32);
    assert_eq!(hex::encode(private_key.as_slice()), "1ab42cc412b618bdea3a599e3c9bae199ebf030895b039e9db1e30dafb12b727");
}

#[test]
fn test_substrate_and_legacy_polkadot_key_formats_are_distinct() {
    let substrate_key = crate::derive_private_key_from_mnemonic(PHRASE, Chain::Polkadot).unwrap();
    let legacy_key = crate::derive_legacy_substrate_private_key_from_mnemonic_with_passphrase(PHRASE, "", Chain::Polkadot).unwrap();
    let legacy_account = crate::derive_account_from_private_key(&legacy_key, Chain::Polkadot).unwrap();

    assert_eq!(substrate_key.len(), 33);
    assert_eq!(substrate_key[0], 1);
    assert_eq!(legacy_key.len(), 32);
    assert_eq!(legacy_account.address, "14E9StbjYhJiAfsNMEcq5tETq79Q6EqaGyebdziY214hNWDH");
    assert!(crate::derive_legacy_substrate_private_key_from_mnemonic_with_passphrase(PHRASE, "", Chain::Bittensor).is_err());
}

#[test]
fn test_derive_bitcoin_address_types() {
    use super::super::derivation::{derive_bitcoin_accounts_from_mnemonic_with_passphrase, derive_bitcoin_private_key_from_mnemonic_with_passphrase};
    use gem_bitcoin::BitcoinAddressType;

    let accounts = derive_bitcoin_accounts_from_mnemonic_with_passphrase(PHRASE, "").unwrap();
    assert_eq!(accounts.len(), 4);

    assert_eq!(accounts[0].address, "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");
    assert_eq!(accounts[0].derivation_path, "m/84'/0'/0'/0/0");
    assert!(accounts[0].extended_public_key.as_deref().unwrap().starts_with("zpub"));

    assert_eq!(accounts[1].address, "37VucYSaXLCAsxYyAPfbSi9eh4iEcbShgf");
    assert_eq!(accounts[1].derivation_path, "m/49'/0'/0'/0/0");
    assert!(accounts[1].extended_public_key.as_deref().unwrap().starts_with("ypub"));

    assert_eq!(accounts[2].address, "1LqBGSKuX5yYUonjxT5qGfpUsXKYYWeabA");
    assert_eq!(accounts[2].derivation_path, "m/44'/0'/0'/0/0");
    assert!(accounts[2].extended_public_key.as_deref().unwrap().starts_with("xpub"));

    assert_eq!(accounts[3].address, "bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr");
    assert_eq!(accounts[3].derivation_path, "m/86'/0'/0'/0/0");
    assert!(accounts[3].extended_public_key.as_deref().unwrap().starts_with("xpub"));

    for (idx, address_type) in BitcoinAddressType::ALL.into_iter().enumerate() {
        let key = derive_bitcoin_private_key_from_mnemonic_with_passphrase(PHRASE, "", address_type).unwrap();
        let derived = crate::private_key::bitcoin_address_from_private_key_by_type(&key, address_type).unwrap();
        assert_eq!(derived, accounts[idx].address);
    }
}

#[test]
fn test_sibling_account_derivation_and_path_validation() {
    let first = derive_accounts_from_mnemonic(PHRASE, vec![Chain::Ethereum, Chain::Cardano]).unwrap();
    let sibling = derive_accounts_from_mnemonic_with_passphrase_at_index(PHRASE, "", vec![Chain::Ethereum, Chain::Cardano], 1).unwrap();
    assert_eq!(sibling[0].derivation_path, "m/44'/60'/0'/0/1");
    assert_eq!(sibling[1].derivation_path, "m/1852'/1815'/1'/0/0");
    assert_ne!(first[0].address, sibling[0].address);
    assert_ne!(first[1].address, sibling[1].address);
    assert_eq!(account_index_from_derivation_path(Chain::Ethereum, "m/44'/60'/1'/0/0"), Some(1));
    assert_ne!(
        derive_private_key_from_mnemonic_with_passphrase_for_account_path(PHRASE, "", Chain::Ethereum, "m/44'/60'/1'/0/0").unwrap().as_slice(),
        derive_private_key_from_mnemonic_with_passphrase_for_account_path(PHRASE, "", Chain::Ethereum, &sibling[0].derivation_path).unwrap().as_slice()
    );
    assert_eq!(account_index_from_derivation_path(Chain::Cardano, &sibling[1].derivation_path), Some(1));

    let bitcoin = derive_bitcoin_accounts_for_chain_with_passphrase_at_index(PHRASE, "", Chain::Bitcoin, 1).unwrap();
    let bitcoin_first = derive_bitcoin_accounts_for_chain_with_passphrase_at_index(PHRASE, "", Chain::Bitcoin, 0).unwrap();
    assert_eq!(bitcoin.len(), 4);
    for ((account, first_account), address_type) in bitcoin.iter().zip(&bitcoin_first).zip(gem_bitcoin::BitcoinAddressType::ALL) {
        assert_eq!(account_index_from_derivation_path(Chain::Bitcoin, &account.derivation_path), Some(1));
        assert_eq!(gem_bitcoin::BitcoinAddressType::from_derivation_path(&account.derivation_path), Some(address_type));
        assert_ne!(account.address, first_account.address);
        assert_eq!(account.extended_public_key, first_account.extended_public_key);
    }
    assert_eq!(account_index_from_derivation_path(Chain::Bitcoin, "m/84'/0'/1'/0/0"), Some(1));
    assert_eq!(gem_bitcoin::BitcoinAddressType::from_derivation_path("m/84'/0'/1'/0/0"), Some(gem_bitcoin::BitcoinAddressType::P2wpkh));

    let key = derive_private_key_from_mnemonic_with_passphrase_for_account_path(PHRASE, "", Chain::Bitcoin, &bitcoin[0].derivation_path).unwrap();
    let expected_key = crate::derive_bitcoin_private_key_from_mnemonic_with_passphrase_at_index(PHRASE, "", gem_bitcoin::BitcoinAddressType::P2wpkh, 1).unwrap();
    assert_eq!(key.as_slice(), expected_key.as_slice());

    assert!(supports_sibling_account_derivation(Chain::Solana));
    let solana = derive_accounts_from_mnemonic_with_passphrase_at_index(PHRASE, "", vec![Chain::Solana], 1).unwrap();
    assert_eq!(solana[0].derivation_path, "m/44'/501'/1'/0'");
    assert_ne!(solana[0].address, derive_accounts_from_mnemonic(PHRASE, vec![Chain::Solana]).unwrap()[0].address);
    assert_eq!(account_index_from_derivation_path(Chain::Ethereum, "m/44'/60'/1'/0/1"), None);
}

#[test]
fn test_substrate_junctions_match_sp_core_public_vectors() {
    // Public development account from sp_core::crypto::DEV_PHRASE.
    let dev = "bottom drive obey lake curtain smoke basket hold race lonely fit walk";
    for (path, public) in [
        ("//Alice", "d43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d"),
        ("/Alice", "d6c71059dbbe9ad2b0ed3f289738b800836eb425544ce694825285b958ca755e"),
    ] {
        let account = crate::derive_account_from_mnemonic_path(dev, "", Chain::Polkadot, path).unwrap();
        assert_eq!(account.extended_public_key.as_deref(), Some(public));
        assert_eq!(account.derivation_path, path);
    }
}

#[test]
fn test_custom_mnemonic_paths() {
    for (chain, path) in [(Chain::Solana, "m/44'/501'/1'"), (Chain::Ethereum, "m/44'/60'/2'/0/7"), (Chain::Kusama, "//account/0"), (Chain::Bitcoin, "m/86'/0'/2'/1/7")] {
        let account = crate::derive_account_from_mnemonic_path(PHRASE, "", chain, path).unwrap();
        assert_ne!(account.address, crate::derive_account_from_mnemonic_path(PHRASE, "other", chain, path).unwrap().address);
        assert_ne!(account.address, derive_accounts_from_mnemonic(PHRASE, vec![chain]).unwrap()[0].address);
        assert_eq!(account.derivation_path, path);
    }
    for (chain, path) in [
        (Chain::Ethereum, "m/2147483648"),
        (Chain::Bitcoin, "m/1"),
        (Chain::Solana, "m/44'/501'/2"),
        (Chain::Polkadot, "//a///b"),
        (Chain::Bittensor, "//"),
        (Chain::Cardano, "m/0'"),
    ] {
        assert!(crate::validate_mnemonic_path(chain, path).is_err());
    }
}

#[test]
fn test_cardano_custom_payment_path_uses_selected_index() {
    let first = crate::derive_account_from_mnemonic_path(PHRASE, "", Chain::Cardano, "m/1852'/1815'/2'/0/0").unwrap();
    let second = crate::derive_account_from_mnemonic_path(PHRASE, "", Chain::Cardano, "m/1852'/1815'/2'/0/1").unwrap();
    assert_ne!(first.address, second.address);
    assert_eq!(first, derive_accounts_from_mnemonic_with_passphrase_at_index(PHRASE, "", vec![Chain::Cardano], 2).unwrap()[0]);
}

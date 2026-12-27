use std::{collections::HashMap, fs};

use gemstone::services::portfolio::wallet::FetchStatus;
use primitives::{Asset, AssetBalance, AssetId, Chain, Price};
use wallet_session::app::{
    App, BackgroundEvent, OnboardingState, exportable_accounts, signing_accounts,
    testkit::{self, test_app},
};
use wallet_session::network::{HypercoreBalances, HypercoreTokenBalance, PriceFetchOutcome};
use wallet_session::storage::{GroupChange, LocalStore};
use zeroize::Zeroizing;

use crate::Application;

#[tokio::test]
async fn browser_reconnect_requires_a_fresh_wallet_unlock() {
    let (app, dir) = test_app("web_reconnect");
    let store = app.store.clone();
    let service = app.wallet_service.clone();
    let words = service.generate_mnemonic(12).unwrap();
    service
        .create_wallet(
            "Primary".into(),
            words,
            Zeroizing::default(),
            Some(Zeroizing::new("test wallet password".into())),
        )
        .unwrap();
    assert!(service.is_unlocked());
    drop(app);

    let (next, _events) = wallet_session::open_app(store, false).await.unwrap();
    assert_eq!(next.view()["page"], "unlock");
    assert_eq!(next.view()["locked"], true);

    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn browser_portfolio_reports_signed_changes_fetch_state_and_masking() {
    let (mut app, dir) = test_app("browser_portfolio");
    app.wallet_service
        .watch_address(
            "Test",
            Chain::Ethereum,
            "0x9858EfFD232B4033E47d90003D41EC34EcaEda94",
        )
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    let id = Chain::Ethereum.as_asset_id();
    app.portfolio.prices.insert(
        id.to_string(),
        Price::new(
            90.0,
            -10.0,
            primitives::DateTime::now(),
            primitives::PriceProvider::Coingecko,
        ),
    );
    app.portfolio.begin_discovery(None);
    let loading = app.view();
    assert_eq!(loading["assets"][0]["balanceStatus"], "pending");
    assert_eq!(loading["assets"][0]["value"], "—");
    assert!(loading["change"].is_null());

    app.portfolio.prices.clear();
    let mut balance = AssetBalance::new(id.clone(), 750_000_000_000_000_000u128.into());
    balance.balance.staked = 250_000_000_000_000_000u128.into();
    app.portfolio.balances.insert(id.to_string(), balance);
    app.portfolio.balance_statuses.clear();
    app.portfolio.begin_price_refresh(None);
    let pending = app.view();
    assert_eq!(pending["assets"][0]["priceStatus"], "pending");
    assert!(pending["change"].is_null());

    app.portfolio
        .price_statuses
        .insert(id.to_string(), FetchStatus::Success);
    for (price, percent, amount, pct) in [
        (90.0, -10.0, "-$10.00", "-10.00%"),
        (105.0, 5.0, "+$5.00", "+5.00%"),
    ] {
        app.portfolio.prices.insert(
            id.to_string(),
            Price::new(
                price,
                percent,
                primitives::DateTime::now(),
                primitives::PriceProvider::Coingecko,
            ),
        );
        let home = app.view();
        let asset = &home["assets"][0];
        assert_eq!(asset["amount"], "1");
        assert_eq!(asset["change"]["amount"], amount);
        assert_eq!(asset["change"]["percent"], pct);
        assert_eq!(home["change"], asset["change"]);
    }
    app.portfolio
        .price_statuses
        .insert(id.to_string(), FetchStatus::Failed("test".into()));
    assert_eq!(app.view()["assets"][0]["priceStatus"], "failed");
    app.portfolio.balances_hidden = true;
    let masked = app.view();
    assert!(masked["change"].is_null());
    assert!(masked["assets"][0]["change"].is_null());
    assert!(masked["assets"][0]["amount"].is_null());
    assert_eq!(masked["assets"][0]["value"], "••••");
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn browser_statistics_combines_wallets_in_the_selected_group_only() {
    let (mut app, dir) = test_app("browser_group_statistics");
    let action = |name: &str| {
        serde_json::from_value(serde_json::json!({"revision":1,"name":name,"fields":{}})).unwrap()
    };
    let id = Chain::Ethereum.as_asset_id();
    let add = |name: &str, address: &str, units: u32| {
        let wallet = app
            .wallet_service
            .watch_address(name, Chain::Ethereum, address)
            .unwrap();
        let balance =
            AssetBalance::new(id.clone(), num_bigint::BigUint::from(10u32).pow(18) * units);
        app.store.save_balances(&wallet.id, vec![balance]).unwrap();
    };
    add("First", "0x1111111111111111111111111111111111111111", 1);
    add("Second", "0x2222222222222222222222222222222222222222", 2);
    app.store
        .change_wallet_group(GroupChange::Create("Other"), None)
        .unwrap();
    add("Third", "0x3333333333333333333333333333333333333333", 5);
    app.store
        .change_wallet_group(GroupChange::Select(0), None)
        .unwrap();
    app.store
        .save_prices(HashMap::from([(
            id.to_string(),
            Price::new(
                10.0,
                0.0,
                primitives::DateTime::now(),
                primitives::PriceProvider::Coingecko,
            ),
        )]))
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    let portfolio = app.view();
    app.act(&action("statistics"));
    let home = app.view();
    assert_eq!(home["statistics"]["group"], "Main");
    assert_eq!(home["statistics"]["assets"].as_array().unwrap().len(), 1);
    assert_eq!(home["statistics"]["assets"][0]["value"], "$30.00");
    assert_eq!(home["total"], "$30.00");
    app.act(&action("visibility"));
    assert_eq!(app.view()["statistics"]["assets"], serde_json::json!([]));
    assert_eq!(app.view()["total"], "••••");
    app.act(&action("visibility"));
    app.act(&action("portfolio"));
    assert!(app.view()["statistics"].is_null());
    assert_eq!(app.view()["total"], portfolio["total"]);
    app.act(&action("groups"));
    app.act(
        &serde_json::from_value(serde_json::json!({"revision":1,"name":"pick","index":1})).unwrap(),
    );
    app.act(&action("statistics"));
    assert_eq!(app.view()["statistics"]["group"], "Other");
    assert_eq!(app.view()["total"], "$50.00");
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn browser_hypercore_refresh_reports_defi_without_counting_spot_hype_twice() {
    let (mut app, dir) = test_app("browser_defi");
    app.wallet_service
        .watch_address(
            "Test",
            Chain::HyperCore,
            "0x9858EfFD232B4033E47d90003D41EC34EcaEda94",
        )
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    assert_eq!(app.view()["defi"]["pending"], true);
    let hype = Asset::from_chain(Chain::HyperCore);
    let units = num_bigint::BigUint::from(10u32).pow(hype.decimals) * 2u32;
    app.portfolio.balances.insert(
        hype.id.to_string(),
        AssetBalance::new(hype.id.clone(), units),
    );
    app.portfolio.prices.insert(
        hype.id.to_string(),
        Price::new(
            50.0,
            25.0,
            primitives::DateTime::now(),
            primitives::PriceProvider::Coingecko,
        ),
    );
    let balances = HypercoreBalances {
        paths: HashMap::new(),
        tokens: vec![
            HypercoreTokenBalance {
                index: 150,
                symbol: "HYPE".into(),
                spot: Some(2.into()),
                earn: Some(1.into()),
                price: Some((50.0, Some(40.0))),
            },
            HypercoreTokenBalance {
                index: 0,
                symbol: "USDC".into(),
                spot: Some(25.into()),
                earn: Some(10.into()),
                price: Some((1.0, Some(1.0))),
            },
        ],
        spot_error: None,
        earn_error: None,
        price_error: None,
    };
    let request = testkit::hypercore_request(&app);
    Application::handle_background(
        &mut app,
        BackgroundEvent::HypercoreBalancesLoaded { request, balances },
    );
    let home = app.view();
    let defi = &home["defi"];
    assert_eq!(defi["pending"], false);
    assert_eq!(defi["partial"], false);
    assert_eq!(defi["tokens"][0]["amount"], "1");
    assert_eq!(defi["tokens"][0]["change"]["percent"], "+25.00%");
    assert_eq!(defi["tokens"][0]["change"]["amount"], "+$10.00");
    assert_eq!(defi["tokens"][1]["amount"], "35");
    assert_eq!(defi["subtotal"], "$85.00");
    assert_eq!(home["total"], "$185.00");
    app.portfolio.balances_hidden = true;
    let hidden = app.view();
    assert_eq!(hidden["defi"]["subtotal"], "••••");
    for token in hidden["defi"]["tokens"].as_array().unwrap() {
        assert!(token["amount"].is_null() && token["change"].is_null());
        assert_eq!(token["value"], "••••");
    }
    app.portfolio.balances_hidden = false;
    let balances = app.hypercore_balances.as_mut().unwrap();
    balances.tokens[0].price = None;
    assert_eq!(app.view()["defi"]["partial"], true);
    assert_eq!(app.view()["defi"]["subtotal"], "$35.00");
    app.act(
        &serde_json::from_value(serde_json::json!({"revision":1,"name":"statistics"})).unwrap(),
    );
    assert!(app.view()["defi"]["tokens"].as_array().unwrap().is_empty());
    app.statistics.hypercore_balances = app.hypercore_balances.take();
    assert_eq!(app.view()["defi"]["subtotal"], "$35.00");
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn browser_exports_require_fresh_authorization_and_clear_on_reload() {
    use serde_json::json;
    let (mut app, dir) = test_app("browser_exports");
    let password = "test unlock";
    let words = app.wallet_service.generate_mnemonic(12).unwrap();
    let wallet = app
        .wallet_service
        .create_wallet(
            "Test".into(),
            words.clone(),
            Zeroizing::default(),
            Some(Zeroizing::new(password.into())),
        )
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    let action = |name: &str, fields: serde_json::Value| {
        serde_json::from_value(json!({"revision":1,"name":name,"fields":fields})).unwrap()
    };
    app.act(&action("exportSeed", json!({})));
    app.act(&action("export", json!({"secret":"","reviewed":"yes"})));
    assert!(app.view()["error"].is_null());
    app.act(&action("export", json!({"secret":password})));
    assert_eq!(app.view()["page"], "export");
    app.act(&action(
        "export",
        json!({"secret":"wrong","reviewed":"yes"}),
    ));
    assert!(app.view()["error"].is_string());
    app.act(&action(
        "export",
        json!({"secret":password,"reviewed":"yes"}),
    ));
    assert!(app.export_values().is_empty());
    app.act(&action("reveal", json!({})));
    assert!(
        app.export_values()[0]
            .1
            .split_whitespace()
            .eq(words.iter().map(String::as_str))
    );
    assert!(app.view().get("values").is_none());
    app.act(&action("hide", json!({})));
    assert!(app.export_values().is_empty());
    assert_eq!(app.view()["masked"], true);
    app.act(&action("reveal", json!({})));
    assert!(!app.export_values().is_empty());
    app.before_reload();
    assert!(app.export_values().is_empty());
    assert_eq!(app.view()["page"], "home");
    app.act(&action("signText", json!({})));
    let signing = signing_accounts(&wallet).next().unwrap();
    assert_eq!(app.view()["accounts"][0]["address"], signing.address);
    app.act(&action("back", json!({})));
    app.act(&action("exportKey", json!({})));
    assert_eq!(app.view()["page"], "pick");
    assert_eq!(
        app.view()["accounts"][0]["address"],
        exportable_accounts(&wallet).next().unwrap().address
    );
    app.act(&action("pick", json!({})));
    app.act(&action(
        "export",
        json!({"secret":password,"reviewed":"yes"}),
    ));
    assert!(!app.export_values()[0].1.is_empty());
    app.act(&action("done", json!({})));
    assert!(app.modal.is_none());
    app.act(&action("deleteWallet", json!({})));
    app.act(&action(
        "confirmDeleteWallet",
        json!({"wallet":wallet.id.id(),"secret":password}),
    ));
    assert_eq!(app.view()["page"], "deleteWallet");
    app.act(&action(
        "confirmDeleteWallet",
        json!({"wallet":wallet.id.id(),"secret":"wrong","reviewed":"yes"}),
    ));
    assert_eq!(app.view()["page"], "deleteWallet");
    assert!(app.store.has_wallets());
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn browser_wallet_icons_and_group_controls() {
    use serde_json::json;
    let (mut app, dir) = test_app("web_icons");
    let wallet = app
        .wallet_service
        .watch_address(
            "Test",
            Chain::Ethereum,
            "0x9858EfFD232B4033E47d90003D41EC34EcaEda94",
        )
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    let action = |name: &str, index: usize, fields: serde_json::Value| {
        serde_json::from_value(json!({"revision":1,"name":name,"index":index,"fields":fields}))
            .unwrap()
    };
    app.act(&action("rename", 0, json!({})));
    assert_eq!(app.view()["page"], "editWallet");
    app.act(&action(
        "editWallet",
        0,
        json!({"name":"Edited","wallet":wallet.id.id(),"pixels":"AAA="}),
    ));
    assert!(app.view()["error"].is_string());
    let pixels = gem_encoding::encode_base64(&[255; 64 * 64 * 4]);
    app.act(&action(
        "editWallet",
        0,
        json!({"name":"Edited","wallet":"invalid","pixels":pixels}),
    ));
    assert_eq!(app.store.current_wallet().unwrap().name, "Test");
    app.act(&action(
        "editWallet",
        0,
        json!({"name":" ","wallet":wallet.id.id(),"pixels":pixels}),
    ));
    assert!(app.store.current_wallet().unwrap().image_url.is_none());
    app.act(&action(
        "editWallet",
        0,
        json!({"name":"Edited","wallet":wallet.id.id(),"pixels":pixels}),
    ));
    let reopened = LocalStore::open(Some(dir.clone())).unwrap();
    let saved = reopened.current_wallet().unwrap();
    assert_eq!(saved.name, "Edited");
    assert!(
        saved
            .image_url
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    app.act(&action("rename", 0, json!({})));
    app.act(&action(
        "editWallet",
        0,
        json!({"name":"Edited","wallet":wallet.id.id(),"reset":"yes"}),
    ));
    assert!(app.view()["wallets"][0]["icon"].is_null());
    app.store
        .change_wallet_group(GroupChange::Create("Spare"), None)
        .unwrap();
    app.store
        .change_wallet_group(GroupChange::Select(0), None)
        .unwrap();
    app.act(&action("groups", 0, json!({})));
    app.act(&action("renameGroup", 1, json!({})));
    app.act(&action("rename", 0, json!({"name":"Savings"})));
    assert_eq!(app.view()["choices"][1], "Savings");
    app.act(&action("deleteGroup", 0, json!({})));
    assert_eq!(app.store.wallet_groups().0.len(), 2);
    app.act(&action("deleteGroup", 1, json!({})));
    assert_eq!(app.store.wallet_groups().0, ["Main"]);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn browser_icons_use_chain_and_token_identity() {
    for chain in Chain::all() {
        assert_eq!(
            crate::bundled_icon(chain.as_ref()),
            Some(format!("/icons/{chain}.svg"))
        );
    }
    let (mut app, dir) = test_app("browser_tokens");
    app.wallet_service
        .watch_address(
            "Test",
            Chain::Ethereum,
            "0x9858EfFD232B4033E47d90003D41EC34EcaEda94",
        )
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    let id = AssetId::from_token(
        Chain::Ethereum,
        "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48",
    );
    app.portfolio.assets.push(Asset::new(
        id,
        "USD Coin".into(),
        "USDC".into(),
        6,
        primitives::AssetType::ERC20,
    ));
    assert!(app.token_icons().next().is_none());
    let token_icon = |app: &App| {
        app.view()["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|asset| asset["symbol"] == "USDC")
            .unwrap()["icon"]
            .clone()
    };
    assert_eq!(token_icon(&app), "/icons/usdc.svg");
    app.portfolio.assets.last_mut().unwrap().id = AssetId::from_token(
        Chain::Ethereum,
        "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2",
    );
    let url = "https://assets.gemwallet.com/blockchains/ethereum/assets/0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2/logo.png";
    assert_eq!(app.token_icons().collect::<Vec<_>>(), [url]);
    assert_eq!(token_icon(&app), crate::token_icon(url));
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn browser_network_checklist_tracks_enabled_chains_after_reordering() {
    use serde_json::json;
    let (mut app, dir) = test_app("web_networks");
    let words = app.wallet_service.generate_mnemonic(12).unwrap();
    app.wallet_service
        .create_wallet(
            "Test".into(),
            words,
            Zeroizing::default(),
            Some(Zeroizing::new("test unlock".into())),
        )
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    let action = |name: &str, index: usize| {
        serde_json::from_value(json!({"revision":1,"name":name,"index":index})).unwrap()
    };
    app.act(&action("chains", 0));
    for (step, enabled) in [true, false, true].into_iter().enumerate() {
        let view = app.view();
        assert_eq!(view["page"], "manageNetworks");
        let (index, eth) = view["networks"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .find(|(_, n)| n["id"] == "ethereum")
            .unwrap();
        assert_eq!(eth["icon"], "/icons/ethereum.svg");
        assert_eq!(eth["enabled"], enabled);
        if step < 2 {
            app.act(&action("pick", index));
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn browser_receive_keeps_the_selected_account_across_repricing() {
    use serde_json::json;
    let (mut app, dir) = test_app("web_receive");
    let words = app.wallet_service.generate_mnemonic(12).unwrap();
    let wallet = app
        .wallet_service
        .create_wallet(
            "Test".into(),
            words,
            Zeroizing::default(),
            Some(Zeroizing::new("test unlock".into())),
        )
        .unwrap();
    let wallet = app
        .wallet_service
        .enable_chain(&wallet, Chain::Base)
        .unwrap();
    let eth = Chain::Ethereum.as_asset_id();
    let base = Chain::Base.as_asset_id();
    let mut balance = AssetBalance::new(eth.clone(), 750_000_000_000_000_000u128.into());
    balance.balance.staked = 250_000_000_000_000_000u128.into();
    app.store
        .save_balances(
            &wallet.id,
            vec![
                balance,
                AssetBalance::new(base.clone(), 2_000_000_000_000_000_000u128.into()),
            ],
        )
        .unwrap();
    let price = |value| {
        Price::new(
            value,
            5.0,
            primitives::DateTime::now(),
            primitives::PriceProvider::Coingecko,
        )
    };
    app.store
        .save_prices(
            [
                (base.to_string(), price(100.0)),
                (eth.to_string(), price(100.0)),
            ]
            .into(),
        )
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    let open = |app: &mut App, index: usize, card: &serde_json::Value| {
        app.act(&serde_json::from_value(json!({"name":"receive","revision":1,"index":index,"fields":{"asset":card["id"],"address":card["address"]}})).unwrap());
    };
    let home = app.view();
    assert_eq!(home["assets"][0]["native"], true);
    open(&mut app, 0, &home["assets"][0]["holdings"][0]);
    let first = app.view();
    assert_eq!(first["cards"][0]["id"], base.to_string());
    open(&mut app, 0, &first["cards"][1]);
    let second = app.view();
    assert_eq!(second["selected"], 1);
    assert_eq!(second["cards"][1]["amount"], "1");
    assert_eq!(
        second["breakdown"],
        json!([
            ["Available", "0.75", "$75.00"],
            ["Staked", "0.25", "$25.00"]
        ])
    );
    Application::handle_background(
        &mut app,
        BackgroundEvent::PricesLoaded {
            wallet_id: Some(wallet.id),
            refresh_id: 0,
            outcome: PriceFetchOutcome {
                prices: [(eth.to_string(), price(500.0))].into(),
                errors: HashMap::new(),
            },
        },
    );
    let navigate = |app: &mut App, name: &str| {
        app.act(&serde_json::from_value(json!({"name":name,"revision":1})).unwrap());
    };
    navigate(&mut app, "history");
    assert_eq!(app.view()["network"], "Ethereum");
    navigate(&mut app, "back");
    let updated = app.view();
    assert_eq!(updated["selected"], 0);
    assert_eq!(updated["cards"][0]["id"], eth.to_string());
    assert_eq!(updated["cards"][0]["value"], "$500.00");
    app.portfolio.balances_hidden = true;
    let hidden = app.view();
    assert!(
        hidden["cards"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["amount"].is_null() && c["value"].is_null())
    );
    assert_eq!(hidden["breakdown"], json!([]));
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn browser_phrase_import_rechecks_edits_before_confirmation() {
    let (mut app, dir) = test_app("web_phrase");
    let action = |name: &str, fields: serde_json::Value| {
        serde_json::from_value(
            serde_json::json!({"revision":1,"name":name,"index":1,"fields":fields}),
        )
        .unwrap()
    };
    app.act(&action("start", serde_json::json!({})));
    let form = app.view();
    assert_eq!(form["page"], "import");
    assert_eq!(
        form["sizes"],
        serde_json::json!(OnboardingState::BIP39_SIZES)
    );
    assert_eq!(
        form["dictionary"]
            .as_str()
            .unwrap()
            .split_whitespace()
            .count(),
        2048
    );
    app.act(&action(
        "import",
        serde_json::json!({"name":"Test","secret":"zzz ".repeat(12)}),
    ));
    assert!(app.view()["error"].is_string());
    let words = app.wallet_service.generate_mnemonic(24).unwrap();
    let mut addresses = serde_json::Value::Null;
    for extra in ["", "alternate"] {
        app.act(&action(
            "import",
            serde_json::json!({"name":"Test","secret":words.join(" "),"extra":extra}),
        ));
        let preview = app.view();
        assert_eq!(preview["page"], "preview");
        assert!(
            preview["addresses"]
                .as_array()
                .is_some_and(|a| a.len() == 3)
        );
        assert!(addresses != preview["addresses"]);
        addresses = preview["addresses"].clone();
        app.act(&action("back", serde_json::json!({})));
        assert_eq!(app.view()["size"], 24);
    }
    assert!(!app.store.has_wallets());
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn browser_watch_wallet_routes_receive_and_rejects_sending() {
    use serde_json::json;
    use wallet_session::app::{HistoryMode, Modal};
    let (mut app, dir) = test_app("web_watch");
    let address = "0x9858EfFD232B4033E47d90003D41EC34EcaEda94";
    let action = |name: &str, index: usize, fields: serde_json::Value| {
        serde_json::from_value(
            serde_json::json!({"revision":1,"name":name,"index":index,"fields":fields}),
        )
        .unwrap()
    };
    let chain = OnboardingState::key_networks()
        .position(|c| c == Chain::Ethereum)
        .unwrap();
    app.act(&action("start", 3, serde_json::json!({})));
    assert_eq!(app.view()["page"], "watch");
    app.act(&action(
        "key",
        chain,
        serde_json::json!({"name":"Read only","secret":address}),
    ));
    let home = app.view();
    assert_eq!(home["watch"], true);
    assert_eq!(
        home["wallets"][0]["actions"],
        serde_json::json!(["verifyText"])
    );
    for name in ["exportKey", "exportSeed", "signText"] {
        app.act(&action(name, 0, serde_json::json!({})));
        assert!(app.modal.is_none());
    }
    app.act(&action("verifyText", 0, serde_json::json!({})));
    let picker = app.view();
    let accounts = picker["accounts"].as_array().unwrap();
    let eth = accounts
        .iter()
        .position(|a| a["address"] == address)
        .unwrap();
    let external = accounts.iter().position(|a| a["address"] == "").unwrap();
    app.act(&action("pick", eth, serde_json::json!({})));
    assert_eq!(app.view()["page"], "verifyMessage");
    assert_eq!(app.view()["address"], address);
    app.act(&action("back", 0, serde_json::json!({})));
    app.act(&action("pick", external, serde_json::json!({})));
    assert_eq!(app.view()["address"], "");
    app.act(&action("back", 0, serde_json::json!({})));
    app.act(&action("back", 0, serde_json::json!({})));
    let holding = &home["assets"][0]["holdings"][0];
    let fields = serde_json::json!({"asset":holding["id"],"address":holding["address"]});
    app.act(&action("receive", 0, fields.clone()));
    let receive = app.view();
    assert_eq!(receive["page"], "receive");
    assert_eq!(receive["send"], false);
    assert_eq!(receive["swap"], false);
    assert_eq!(receive["address"], holding["address"]);
    assert!(!receive["qr"].as_array().unwrap().is_empty());
    app.act(&action("history", 0, json!({})));
    let history = app.view();
    assert_eq!(history["page"], "history");
    assert_eq!(history["address"], holding["address"]);
    assert_eq!(history["loading"], false);
    assert_eq!(history["rows"], json!([]));
    assert!(
        history["notices"][0]
            .as_str()
            .unwrap()
            .contains("Routescan")
    );
    app.act(&action("addHistory", 0, json!({"hash":"invalid hash"})));
    assert_eq!(app.view()["error"], "Invalid hash input");
    app.act(&action("fetchHistory", 0, json!({})));
    assert_eq!(app.view()["loading"], true);
    let Some(Modal::History(history)) = &app.modal else {
        panic!()
    };
    let HistoryMode::Loading(task) = &history.mode else {
        panic!()
    };
    task.abort();
    let mut row = primitives::Transaction::mock();
    row.value = 1_000_000_000_000_000_000u64.into();
    row.to = address.into();
    row.fee = 21_000_000_000_000u64.into();
    row.direction = primitives::TransactionDirection::Incoming;
    let hash = row.id.hash.clone();
    let rows = (0..21)
        .map(|i| {
            let mut entry = row.clone();
            if i > 0 {
                entry.id.hash = format!("0x{i:064x}");
            }
            entry.created_at =
                primitives::DateTime::checked_from_timestamp(1_750_000_000 - i).unwrap();
            entry
        })
        .collect();
    app.handle_background(BackgroundEvent::HistoryFound(
        task.id(),
        Ok(wallet_session::network::HistoryFetch {
            rows,
            skipped: 1,
            archive_denied: 0,
            ..Default::default()
        }),
    ));
    let saved = app.view();
    assert_eq!(saved["rows"][0]["amount"], "1 ETH");
    assert_eq!(saved["rows"][0]["fee"], "0.000021 ETH");
    assert_eq!(saved["rows"][0]["activity"], "Incoming");
    assert_eq!(saved["rows"][0]["hash"], hash);
    assert_eq!(saved["result"]["skipped"], 1);
    assert_eq!(saved["pageCount"], 2);
    assert_eq!(saved["rows"].as_array().unwrap().len(), 20);
    app.act(&action("historyPage", 1, json!({})));
    let last = app.view();
    assert_eq!(last["pageIndex"], 1);
    assert_eq!(last["rows"].as_array().unwrap().len(), 1);
    assert_eq!(last["rows"][0]["hash"], format!("0x{:064x}", 20));
    app.act(&action("historyPage", usize::MAX, json!({})));
    assert_eq!(app.view()["pageIndex"], 1);
    app.act(&action("historyPage", 0, json!({})));
    assert_eq!(app.view()["rows"], saved["rows"]);
    app.act(&action("back", 0, json!({})));
    assert_eq!(app.view()["page"], "receive");
    app.act(&action("history", 0, json!({})));
    assert_eq!(app.view()["rows"], saved["rows"]);
    for existing in [hash.to_uppercase(), format!(" 0x{:064x} ", 20)] {
        app.act(&action("addHistory", 0, json!({"hash":existing})));
        let duplicate = app.view();
        assert_eq!(duplicate["loading"], false);
        assert_eq!(duplicate["result"]["alreadySaved"], true);
        assert_eq!(duplicate["pageIndex"], 0);
    }
    app.act(&action(
        "addHistory",
        0,
        json!({"hash":format!("0x{:064x}", 21)}),
    ));
    assert_eq!(app.view()["loading"], true);
    app.act(&action("back", 0, json!({})));
    assert_eq!(app.view()["address"], holding["address"]);
    app.act(&action("back", 0, serde_json::json!({})));
    app.act(&action("send", 0, fields));
    assert!(!app.is_in_send_view());
    assert!(app.status_message.as_ref().unwrap().1);
    fs::remove_dir_all(dir).unwrap();
}

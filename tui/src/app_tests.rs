use std::{collections::HashMap, fs, sync::Arc};

use chain_traits::AccountOutput;
use gem_derivation::{BitcoinAddressType, MoneroDerivation, StarknetAccountType, TonWalletVersion, WalletContract};
use gem_monero::rpc::transfer::SignedTransfer as SignedMoneroTransfer;
use gemstone::services::portfolio::wallet::{FetchStatus, total_asset_quantity};
use primitives::{Account, Asset, AssetBalance, AssetId, Chain, FeePriority, Price, TransactionInputType, TransactionUtxoInput, Wallet, WalletId, WalletSource, WalletType};
use tokio::sync::mpsc;
use wallet_session::app::{
    testkit::{test_app, verify_backup},
    *,
};
use wallet_session::input::{Command, Input, Modifiers};
use wallet_session::message::MessageFormat;
use wallet_session::network::{ChainScanStatus, NodeCheckSummary, NodeOverview, PreparedTransfer, PriceFetchOutcome, WalletNetwork};
use wallet_session::storage::LocalStore;
use wallet_session::wallet_service::{WalletImportKind, WalletService};
use zeroize::Zeroizing;

#[tokio::test]
async fn execution_near_receive_small_screen() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, _dir) = test_app("near_execution");
    let account = Account::mock(Chain::Near, "sender.near");
    let wallet = Wallet::mock_with_accounts(vec![account]);
    app.store.upsert_wallet(wallet, vec![Asset::from_chain(Chain::Near)]).unwrap();
    app.reload_active_wallet_data();
    app.onboarding = None;
    app.tab = Tab::Portfolio;
    app.portfolio_filter = "NEAR".into();
    app.handle_input(Command::Submit.into());
    app.handle_input(Command::Character('e').into());
    app.handle_paste("contract.near");
    app.handle_input(Command::NextField.into());
    app.handle_paste("claim {}");
    let mut terminal = Terminal::new(TestBackend::new(65, 20)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let capture = terminal
        .backend()
        .buffer()
        .content
        .chunks(65)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(capture.contains("contract.near") && capture.contains("claim {}") && capture.contains("Value (NEAR)"), "{capture}");
    app.handle_input(Command::Back.into());
    assert!(app.modal.is_none());
}

#[tokio::test]
async fn evm_contract_from_token_receive_requires_review() {
    use primitives::{TransactionFee, TransactionLoadData, TransactionLoadInput, TransactionLoadMetadata};
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("contract_review");
    let chain = Chain::Ethereum;
    let sender = "0x1111111111111111111111111111111111111111";
    let target = "0x2222222222222222222222222222222222222222";
    let spender = "0x3333333333333333333333333333333333333333";
    let data = format!("0x095ea7b3{:0>64}{:064x}", &spender[2..], 42);
    let wallet = Wallet::mock_with_accounts(vec![Account::mock(chain, sender)]);
    app.store.upsert_wallet(wallet.clone(), vec![primitives::known_assets::ETHEREUM_USDC.clone()]).unwrap();
    app.reload_active_wallet_data();
    app.onboarding = None;
    app.tab = Tab::Portfolio;
    app.portfolio_filter = "USDC".into();
    app.handle_input(Command::Submit.into());
    let mut terminal = Terminal::new(TestBackend::new(90, 28)).unwrap();
    let mut render = |app: &mut App| {
        terminal.draw(|frame| crate::ui::render(frame, app)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .chunks(90)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let receive = render(&mut app);
    assert!(receive.contains("[y] Copy Address  [e] Execute Contract"));
    assert_eq!(receive.matches("[e] Execute Contract").count(), 1);
    app.handle_input(Command::Character('e').into());
    app.handle_paste(target);
    app.handle_input(Command::NextField.into());
    app.handle_paste("approve(address,uint256)");
    app.handle_input(Command::Submit.into());
    app.handle_paste(spender);
    app.handle_input(Command::NextField.into());
    app.handle_paste("42");
    app.handle_input(Command::Submit.into());
    let form_screen = render(&mut app);
    assert!(form_screen.contains("Value (ETH)") && form_screen.contains(sender));
    assert!(form_screen.contains("Arg 1 (address)") && form_screen.contains("Arg 2 (uint256)"));
    app.handle_input(Command::Submit.into());
    let Some(Modal::Contract(form)) = &mut app.modal else { panic!() };
    let (request, value) = form.request().unwrap();
    assert_eq!(value, num_bigint::BigUint::ZERO);
    let task = tokio::spawn(async {});
    let id = task.id();
    form.pending = Some(task);
    let metadata = TransactionLoadMetadata::mock_evm(7, 1);
    let fee = TransactionFee::mock_eip1559(50000);
    let prepared = PreparedTransfer {
        contract_method: None,
        utxo_plan: None,
        chain,
        asset: Asset::from_chain(chain),
        from_address: sender.into(),
        to_address: target.into(),
        value: value.clone(),
        memo: None,
        fee_priority: FeePriority::Normal,
        load_input: TransactionLoadInput {
            input_type: request.input_type,
            sender_address: request.sender_address,
            destination_address: request.destination_address,
            value,
            gas_price: fee.gas_price_type.clone(),
            memo: None,
            is_max_value: false,
            metadata: metadata.clone(),
        },
        load_data: TransactionLoadData { fee, metadata },
    };
    app.handle_background(BackgroundEvent::ContractPrepared(id, wallet.id, Ok(prepared)));
    app.handle_input(Command::Character('y').into());
    assert!(matches!(app.modal, Some(Modal::ConfirmSend { .. })));
    let review = render(&mut app);
    assert!(review.contains("Review Contract Call") && review.contains(target) && review.contains(spender) && review.contains("0x095ea7b3"));
    assert!(review.contains("approve(address,uint256)") && review.contains("Arg 2 (uint256)"));
    assert!(review.contains("[y] Sign and execute"));
    let mut small = Terminal::new(TestBackend::new(54, 12)).unwrap();
    small.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    assert!(!app.send.review_complete.get());
    app.handle_input(Command::Character('y').into());
    assert!(matches!(app.modal, Some(Modal::ConfirmSend { .. })));
    for _ in 0..app.scroll.review_end.get() {
        app.handle_input(Command::Down.into());
    }
    small.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    assert!(app.send.review_complete.get());
    app.handle_input(Command::Submit.into());
    assert!(matches!(app.modal, Some(Modal::ConfirmSend { .. })));
    app.handle_input(Command::Back.into());
    let Some(Modal::Contract(form)) = &app.modal else { panic!() };
    assert_eq!(form.target, target);
    assert_eq!(form.data, "approve(address,uint256)");
    let restored = form.request().unwrap().0;
    assert_eq!(primitives::hex::encode_with_0x(restored.input_type.get_generic_data().unwrap().data.as_ref().unwrap()), data);
    app.handle_input(Command::Back.into());
    app.portfolio.active_wallet.as_mut().unwrap().wallet_type = WalletType::View;
    assert!(!render(&mut app).contains("Execute Contract"));
    app.handle_input(Command::Character('e').into());
    assert!(app.modal.is_none());
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn multi_recipient_send_review() {
    use primitives::{TransactionFee, TransactionLoadData, TransactionLoadInput, TransactionLoadMetadata};
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("multi_send");
    let chain = Chain::Bitcoin;
    let asset = Asset::from_chain(chain);
    let sender = "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu";
    let first = "1BoatSLRHtKNngkdXEeobR76b53LETtpyT";
    let second = "1BitcoinEaterAddressDontSendf59kuE";
    app.store.upsert_wallet(Wallet::mock_with_accounts(vec![Account::mock(chain, sender)]), vec![asset.clone()]).unwrap();
    app.reload_active_wallet_data();
    app.onboarding = None;
    app.tab = Tab::Portfolio;
    app.handle_input(Command::Submit.into());
    app.handle_input(Command::Character('s').into());
    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    let mut render = |app: &mut App| {
        terminal.draw(|frame| crate::ui::render(frame, app)).unwrap();
        terminal.backend().buffer().content.iter().map(|c| c.symbol()).collect::<String>()
    };
    assert!(app.is_in_send_view());
    let form = render(&mut app);
    assert!(form.contains("Output: [1] [ctrl+a] Add [ctrl+d] Delete"), "{form}");
    let add = Input::new(Command::Character('a'), Modifiers::CONTROL);
    let close = Input::new(Command::Character('d'), Modifiers::CONTROL);
    app.handle_input(Command::Character('a').into());
    app.handle_input(Command::Character('d').into());
    assert_eq!(app.send.tab().recipient, "ad");
    assert_eq!(app.send.tab_count(), 1);
    let previous = Input::from(Command::Left);
    let next = Input::from(Command::Right);
    app.send.tab_mut().recipient = first.into();
    app.handle_input(close);
    assert_eq!(app.send.tab().recipient, first);
    app.handle_input(add);
    assert_eq!(app.send.focused, SendField::Recipient);
    assert_eq!(app.send.tab_count(), 2);
    assert!(app.send.tab().recipient.is_empty());
    let form = render(&mut app);
    assert!(form.contains("Output: [1] [2]"), "{form}");
    app.send.tab_mut().recipient = first.into();
    app.send.tab_mut().amount = "0.02".into();
    app.handle_input(Command::Down.into());
    app.handle_input(add);
    app.send.tab_mut().recipient = second.into();
    app.send.tab_mut().amount = "0.03".into();
    app.portfolio.prices.insert(asset.id.to_string(), Price::new(1000.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
    let mut wide = Terminal::new(TestBackend::new(90, 24)).unwrap();
    wide.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let screen = wide.backend().buffer().content.chunks(90).map(|row| row.iter().map(|c| c.symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
    assert!(screen.contains("[ctrl+p] Pick Recipient  [ctrl+s] Save Recipient"), "{screen}");
    assert!(
        screen.contains("Output: [1] [2] [3] [ctrl+a] Add [ctrl+d] Delete") && screen.contains("│ Recipient :") && screen.contains("│ Amount    : 0.03 BTC ($30.00)  [m] max  [f] fiat"),
        "{screen}"
    );
    assert!(screen.contains("Memo/Tag  : <optional>") && screen.contains("Fee Speed : Normal") && screen.contains("[Enter] Review and Prepare"), "{screen}");
    app.portfolio.balances.insert(asset.id.to_string(), AssetBalance::new(asset.id.clone(), 4_999_999u64.into()));
    assert!(render(&mut app).contains("Not enough balance"));
    app.portfolio.balances.insert(asset.id.to_string(), AssetBalance::new(asset.id.clone(), 5_000_000u64.into()));
    assert!(!render(&mut app).contains("Not enough balance"));
    app.handle_input(next);
    assert_eq!(app.send.tab_index(), 2);
    app.handle_input(Command::Up.into());
    assert_eq!(app.send.focused, SendField::Output);
    app.handle_input(next);
    assert_eq!(app.send.tab_index(), 0);
    assert_eq!(app.send.focused, SendField::Output);
    assert_eq!(app.send.tab().recipient, first);
    app.handle_input(previous);
    assert_eq!(app.send.tab().recipient, second);
    app.handle_input(Command::Submit.into());
    app.handle_input(Command::NextField.into());
    app.handle_input(next);
    assert_eq!(app.send.tab_index(), 2);
    app.handle_input(Command::Character('f').into());
    app.handle_paste("30");
    app.portfolio.balances.insert(asset.id.to_string(), AssetBalance::new(asset.id.clone(), 8_000_000u64.into()));
    let mut summary = |app: &mut App| {
        wide.draw(|frame| crate::ui::render(frame, app)).unwrap();
        wide.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>()
    };
    let draft = summary(&mut app);
    assert!(draft.contains("Available :  0.08 BTC ($80.00)") && draft.contains("Remaining :  0.03 BTC ($30.00)"), "{draft}");
    app.portfolio.balances_hidden = true;
    assert!(summary(&mut app).contains("Remaining :  **** BTC"));
    app.portfolio.balances_hidden = false;
    app.handle_input(Command::NextField.into());
    assert_eq!(app.send.focused, SendField::Memo);
    app.handle_paste("shared");
    app.handle_input(Command::NextField.into());
    assert_eq!(app.send.focused, SendField::Priority);
    let priority = app.send.priority;
    app.handle_input(next);
    assert_ne!(app.send.priority, priority);
    assert_eq!(app.send.tab_index(), 2);
    app.handle_input(previous);
    app.handle_input(Command::NextField.into());
    assert_eq!(app.send.focused, SendField::Submit);
    assert!(render(&mut app).contains("[Enter] Review and Prepare"));
    app.handle_input(Command::Submit.into());
    assert_eq!(app.send.tab_index(), 0);
    assert_eq!(app.send.focused, SendField::Amount);
    app.handle_paste("0.01");
    assert!(summary(&mut app).contains("Remaining :  0.02 BTC ($20.00)"));
    app.handle_input(Command::Up.into());
    app.handle_input(Command::Up.into());
    app.handle_input(next);
    assert_eq!(app.send.memo, "shared");
    assert_eq!(app.send.tab().amount, "0.02");
    let payments = testkit::payments(&mut app);
    app.handle_input(add);
    assert_eq!(app.send.tab_count(), 4);
    assert!(render(&mut app).contains("Output: [1] [2] [3] [4]"));
    app.handle_input(Command::Down.into());
    assert_eq!(app.send.focused, SendField::Amount);
    app.handle_input(close);
    assert_eq!(app.send.tab_count(), 3);
    assert_eq!(app.send.tab_index(), 2);
    assert_eq!(testkit::payments(&mut app), payments);
    let utxos = [1_000_000u64, 8_000_000]
        .into_iter()
        .enumerate()
        .map(|(i, value)| primitives::UTXO {
            transaction_id: "ab".repeat(32),
            vout: i as i32,
            value: value.into(),
            address: sender.into(),
        })
        .collect();
    let metadata = TransactionLoadMetadata::Bitcoin { utxos, payments: payments.clone() };
    let mut fee = TransactionFee::new_from_fee(229.into(), asset.id.clone());
    fee.gas_price_type = primitives::GasPriceType::regular(10u64);
    let mut prepared = PreparedTransfer {
        contract_method: None,
        utxo_plan: None,
        chain,
        asset: asset.clone(),
        from_address: sender.into(),
        to_address: first.into(),
        value: 6_000_000u64.into(),
        memo: Some(app.send.memo.clone()),
        fee_priority: FeePriority::Normal,
        load_input: TransactionLoadInput {
            input_type: TransactionInputType::Transfer { asset },
            sender_address: sender.into(),
            destination_address: first.into(),
            value: 6_000_000u64.into(),
            gas_price: fee.gas_price_type.clone(),
            memo: Some(app.send.memo.clone()),
            is_max_value: false,
            metadata: metadata.clone(),
        },
        load_data: TransactionLoadData { fee, metadata },
    };
    let plan = gemstone::signer::ChainTransactionSigner::new(chain).utxo_plan(&prepared.signer_input()).unwrap();
    assert_eq!(plan.inputs, vec![(format!("{}:1", "ab".repeat(32)), 8_000_000)]);
    assert_eq!(plan.change, 1_999_771);
    prepared.utxo_plan = Some(Box::new(plan));
    assert_eq!(prepared.load_input.utxo_payments().unwrap(), vec![(first, 1_000_000), (first, 2_000_000), (second, 3_000_000)]);
    let mut different_input = prepared.clone();
    different_input.utxo_plan.as_mut().unwrap().inputs[0].0.push('2');
    assert!(!prepared.matches_review(&different_input));
    let mut changed = prepared.clone();
    changed
        .load_input
        .metadata
        .set_payments(vec![payments[0].clone(), TransactionUtxoInput::new(sender.into(), payments[1].value.clone()), payments[2].clone()])
        .unwrap();
    assert!(!prepared.matches_review(&changed));
    assert_eq!(app.network.build_local_transaction(&prepared, "test".into()).utxo_outputs, Some(payments));
    app.handle_background(BackgroundEvent::TransferPrepared(Ok(prepared)));
    wide.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let popup = wide.backend().buffer().content.iter().map(|c| c.symbol()).collect::<String>();
    assert!(popup.contains("─ Review Transfer · Bitcoin (BTC) ─") && !popup.contains("[ctrl+p] Pick Recipient"), "{popup}");
    let mut text = render(&mut app);
    assert!(text.contains("From") && text.contains(sender) && text.contains("Input") && text.contains("0.09 BTC"), "{text}");
    app.handle_input(Command::Submit.into());
    assert!(matches!(app.modal, Some(Modal::ConfirmSend { .. })));
    for _ in 0..app.scroll.review_end.get() {
        app.handle_input(Command::Down.into());
        text.push_str(&render(&mut app));
    }
    assert!(
        text.contains(first)
            && text.contains(second)
            && text.contains("Output")
            && text.contains("0.06000229 BTC")
            && text.contains("0.02 BTC")
            && text.contains("ch:")
            && text.contains("0.01999771 BTC")
            && text.contains("Tag/Memo: shared")
            && app.send.review_complete.get(),
        "{text}"
    );
    app.handle_input(Command::Back.into());
    assert!(render(&mut app).contains("─ Send ─"));
    assert_eq!(testkit::payments(&mut app).len(), 3);
    app.portfolio.assets = vec![Asset::from_chain(Chain::Ethereum)];
    app.send = SendFormState::default();
    assert!(!app.supports_payments());
    app.handle_input(add);
    assert_eq!(app.send.tab_count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn history_discloses_lookup_before_fetch() {
    use ratatui::{Terminal, backend::TestBackend};
    for (chain, symbol, notice) in [
        (Chain::Tron, "TRX", "Fetch sends the address to TronGrid"),
        (Chain::Bittensor, "TAO", "Fetch and Add send the address to api.tao.com"),
        (Chain::Kusama, "KSM", "Fetch and Add send the address to Statescan"),
        (Chain::Axelar, "AXL", "Fetch sends the address to Axelarscan"),
        (Chain::Polkadot, "DOT", "Fetch and Add send the address to Statescan"),
        (Chain::Cardano, "ADA", "Fetch sends the address to Koios"),
        (Chain::Injective, "INJ", "Fetch sends the address to Injective Explorer"),
        (Chain::Hyperliquid, "HYPE", "Fetch shares this address and your IP with HypurrScan"),
        (Chain::HyperCore, "HYPE", "Fetch and Add check recent trades and transfers by address."),
        (Chain::SmartChain, "BNB", "Fetch shares this address and your IP with Binplorer"),
        (Chain::Cosmos, "ATOM", "Fetch and Add use https://api.cosmoshub-4-archive.citizenweb3.com"),
        (Chain::Celestia, "TIA", "Fetch and Add use https://public-celestia-lcd.numia.xyz"),
        (Chain::Aptos, "APT", "Fetch sends the address to the Aptos Labs indexer"),
        (Chain::SeiEvm, "SEI", "Fetch shares this address with SeiScan"),
        (Chain::Algorand, "ALGO", "Fetch sends the address to AlgoNode Indexer"),
        (Chain::Tempo, "USDT0", primitives::asset_constants::TEMPO_USDT0_TOKEN_ID),
        (Chain::Gnosis, "xDai", "Fetch and Add use https://rpc.gnosischain.com"),
        (Chain::OpBNB, "BNB", "Fetch shares this address with opBNBScan"),
        (Chain::Stable, "USDT0", "Fetch shares this address with StableScan"),
        (Chain::Dash, "DASH", "Fetch sends the address to Zelcore"),
        (Chain::Arc, "USDC", "Checks 3 recent account changes"),
        (Chain::Celo, "CELO", "Fetch uses https://forno.celo.org. Fetch and Add send hashes to Ankr."),
        (Chain::Plasma, "XPL", "Checks 3 recent account changes"),
        (Chain::Sonic, "S", "Checks 3 recent account changes"),
        (Chain::Mantle, "MNT", "Fetch shares this address with Routescan"),
        (Chain::AvalancheC, "AVAX", "Fetch shares this address with Routescan"),
        (Chain::XLayer, "OKB", "Checks up to 3 recent OKB balance changes"),
        (Chain::ZkSync, "ETH", "Fetch and Add use https://mainnet.era.zksync.io"),
        (Chain::Ink, "ETH", "Fetch and Add use https://rpc-gel.inkonchain.com"),
        (Chain::Berachain, "BERA", "Checks 3 recent account changes"),
        (Chain::Linea, "ETH", "Checks 3 recent account changes"),
        (Chain::Manta, "ETH", "Checks 3 recent account changes"),
        (Chain::Unichain, "ETH", "Checks 3 recent account changes"),
        (Chain::Arbitrum, "ETH", "Token transfers may be missing"),
        (Chain::Optimism, "ETH", "Token transfers may be missing"),
        (Chain::Robinhood, "ETH", "Token transfers may be missing"),
        (Chain::Base, "ETH", "Token transfers may be missing"),
        (Chain::Polygon, "POL", "Token transfers may be missing"),
        (Chain::Monad, "MON", "Token transfers may be missing"),
    ] {
        let (mut app, dir) = test_app("history_notice");
        let address = match chain {
            Chain::Algorand => ALGO_ADDRESS,
            Chain::Dash => DASH_ADDRESS,
            Chain::Tron => TRON_ADDRESS,
            Chain::Kusama => KUSAMA_ADDRESS,
            Chain::Axelar => AXELAR_ADDRESS,
            Chain::Aptos => APTOS_ADDRESS,
            Chain::Cosmos => COSMOS_ADDRESS,
            Chain::Celestia => CELESTIA_ADDRESS,
            _ => INDEXED_ADDRESSES.iter().find(|(network, _)| *network == chain).map_or("0xBA4D1d35bCe0e8F28E5a3403e7a0b996c5d50AC4", |(_, address)| *address),
        };
        app.wallet_service.watch_address("History", chain, address).unwrap();
        app.reload_active_wallet_data();
        app.onboarding = None;
        app.tab = Tab::Portfolio;
        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: symbol.into(), chain_index: 0 };
        app.handle_input(Command::Character('t').into());
        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let screen = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(screen.contains(notice), "{chain}");
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[tokio::test]
#[ignore = "checks Ethereum LINK history with public providers, run alone"]
async fn link_history_live() {
    let mut logs = wallet_session::debug_log::request_logs();
    check_token_history_live(&mut logs, Chain::Ethereum, "0x28c6c06298d514db089934071355e5743bf21d60", "0x514910771af9ca656af840dff83e8264ecf986ca", "LINK", 18).await;
}

#[tokio::test]
#[ignore = "queries public Mantle history, run alone"]
async fn mantle_history_live() {
    check_history_live(&[(Chain::Mantle, "0x56ab44739fc696994d16ef9715ef7a69d3eebebf")]).await;
}

#[tokio::test]
#[ignore = "queries public Mantle USDC history, run alone"]
async fn mantle_usdc_history_live() {
    let mut logs = wallet_session::debug_log::request_logs();
    check_token_history_live(&mut logs, Chain::Mantle, "0xee12e312878b74b2c17d80516128d7868f80365b", "0x09Bc4E0D864854c6aFB6eB9A9cdF58aC190D0dF9", "USDC", 6).await;
}

#[tokio::test]
#[ignore = "queries public Cosmos and Celestia history, run alone"]
async fn cosmos_celestia_history_live() {
    check_history_live(&[(Chain::Cosmos, "cosmos134amdum68rsfv4wpkanx253vw6zkmmfa3ssrxa"), (Chain::Cosmos, COSMOS_ADDRESS), (Chain::Celestia, CELESTIA_ADDRESS)]).await;
}

#[tokio::test]
#[ignore = "queries public Bitcoin Cash and Litecoin history, run alone"]
async fn bch_ltc_history_live() {
    check_history_live(&[(Chain::BitcoinCash, "bitcoincash:qqm3kh5j8ptj2y4ryglk0j83t6jkcjk7x52kgzvh4q"), (Chain::Litecoin, "ltc1qhzjptwpym9afcdjhs7jcz6fd0jma0l0rc0e5yr")]).await;
}

#[tokio::test]
#[ignore = "queries public Dogecoin and X Layer providers, run alone"]
async fn doge_xlayer_history_live() {
    check_history_live(&[(Chain::Doge, "DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L"), (Chain::XLayer, "0xd382cf611164ecbede5d9abeb718699e3d48f960")]).await;
}

#[tokio::test]
#[ignore = "queries HyperEVM and X Layer public token providers, run alone"]
async fn hyper_xlayer_tokens_live() {
    let mut logs = wallet_session::debug_log::request_logs();
    check_token_history_live(&mut logs, Chain::XLayer, "0x04826a5ac8e2bcce5b60ff3ca8287ccbc4e2555c", "0x779Ded0c9e1022225f8E0630b35a9b54bE713736", "USDT", 6).await;
    check_token_history_live(&mut logs, Chain::Hyperliquid, "0xbd19e19e4b70eb7f248695a42208bc1edbbfb57d", "0x5555555555555555555555555555555555555555", "WHYPE", 18).await;
}

#[tokio::test]
#[ignore = "queries public TRON history, run alone"]
async fn tron_token_history_live() {
    let mut logs = wallet_session::debug_log::request_logs();
    check_token_history_live(&mut logs, Chain::Tron, "TFdTEn9dJuqh351y8fyJ3eMmghFsZNwakb", primitives::asset_constants::TRON_USDT_TOKEN_ID, "USDT", 6).await;
}

async fn check_token_history_live(logs: &mut mpsc::Receiver<wallet_session::debug_log::LogEntry>, chain: Chain, address: &str, contract: &str, symbol: &str, decimals: u32) {
    let (mut app, dir) = test_app("token_history");
    let (tx, mut rx) = mpsc::unbounded_channel();
    app.event_tx = tx;
    let token = Asset::new(AssetId::token(chain, contract), symbol.into(), symbol.into(), decimals, chain.default_asset_type().unwrap());
    app.wallet_service.watch_address("History", chain, address).unwrap();
    app.reload_active_wallet_data();
    app.store.add_asset(&app.portfolio.active_wallet.as_ref().unwrap().id, token.clone()).unwrap();
    app.reload_active_wallet_data();
    app.onboarding = None;
    app.tab = Tab::Portfolio;
    app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: symbol.into(), chain_index: 0 };
    app.handle_input(Command::Character('t').into());
    app.handle_input(Command::Character('f').into());
    let mut fetched = None;
    for lookup in ["Fetch", "Add"] {
        let event = tokio::time::timeout(std::time::Duration::from_secs(60), rx.recv()).await.unwrap().unwrap();
        let mut count = 0;
        while let Ok(log) = logs.try_recv() {
            let details = log.request.as_ref().unwrap();
            assert_eq!(details.status, Some(200), "{} {:?}", log.message, details.note);
            assert!(log.level == wallet_session::debug_log::LogLevel::Info, "{} {:?}", log.message, details.note);
            count += 1;
        }
        assert!(count > 0, "{symbol} {lookup} missing request logs");
        app.handle_background(event);
        let Some(Modal::History(history)) = &app.modal else { panic!("history closed") };
        assert!(!history.rows.is_empty(), "{:?}", history.status);
        assert!(history.rows.iter().all(|row| row.asset_id == token.id));
        eprintln!("{symbol} {lookup} {count} HTTP 200 · {:?}", history.status);
        if lookup == "Fetch" {
            let hash = history.rows[0].id.hash.clone();
            let count = history.rows.iter().filter(|row| row.id.hash == hash).count();
            fetched = Some((hash.clone(), count));
            app.handle_input(Command::Character('a').into());
            app.handle_paste(&hash);
            app.handle_input(Command::Submit.into());
        } else {
            let (hash, count) = fetched.take().unwrap();
            assert_eq!(history.rows[history.selected].id.hash, hash);
            assert!(matches!(history.status, wallet_session::app::HistoryStatus::Complete { matched, .. } if matched == count));
            assert!(
                history
                    .rows
                    .iter()
                    .filter(|row| row.id.hash == hash)
                    .all(|row| row.fee.is_some() && row.fee_asset_id.as_ref().is_some_and(|id| id.chain == chain))
            );
        }
    }
    app.handle_input(Command::Back.into());
    app.portfolio_screen = PortfolioScreen::AssetReceive {
        symbol: Asset::from_chain(chain).symbol,
        chain_index: 0,
    };
    app.handle_input(Command::Character('t').into());
    let Some(Modal::History(history)) = &app.modal else { panic!("history closed") };
    assert!(history.rows.is_empty());
    drop(app);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
#[ignore = "queries public EVM history, run alone"]
async fn evm_address_history_live() {
    check_history_live(&[
        (Chain::Berachain, "0x305833cadd13a6d7febc6619304a6943a9a1ed22"),
        (Chain::Linea, "0x5006d8d4e3e96c445882327921151190f7b34a7c"),
        (Chain::ZkSync, "0x28c6c06298d514db089934071355e5743bf21d60"),
        (Chain::Ink, "0xda958246561bef5e2f02a3163e5d2373f71e2423"),
        (Chain::Unichain, "0xe75e6a3c6a329107482f820d07d07777040a1b49"),
        (Chain::Manta, "0x5e43bdfca1f1e5857d85b1a52302f99ef0b4d501"),
    ])
    .await;
}

#[tokio::test]
#[ignore = "queries public EVM token history, run alone"]
async fn evm_token_history_live() {
    let mut logs = wallet_session::debug_log::request_logs();
    for (chain, address, contract, symbol, decimals) in [
        (Chain::Berachain, "0xad7b9583a24346065fcd5731bdd600719497d285", "0x779Ded0c9e1022225f8E0630b35a9b54bE713736", "USDT", 6),
        (Chain::Linea, "0x5913d4c220b4793264433c2c884586a875a9c07a", "0x176211869cA2b568f2A7D4EE941E073a821EE1ff", "USDC.e", 6),
        (Chain::ZkSync, "0x96adcfcd221fef6419ff6375b6bccad02e3bdd23", "0x3355df6D4c9C3035724Fd0e3914dE96A5a83aaf4", "USDC.e", 6),
        (Chain::Ink, "0x360e68faccca8ca495c1b759fd9eee466db9fb32", "0x2D270e6886d130D724215A266106e6832161EAEd", "USDC", 6),
        (Chain::Unichain, "0x1f98400000000000000000000000000000000004", "0x078D782b760474a361dDA0AF3839290b0EF57AD6", "USDC", 6),
        (Chain::Manta, "0x4ee80f182e8633f1e93b6d918496270014d4c6a0", "0x0dc808adcE2099A9F62AA87D9670745AbA741746", "WETH", 18),
    ] {
        check_token_history_live(&mut logs, chain, address, contract, symbol, decimals).await;
    }
}

#[tokio::test]
#[ignore = "queries public rollup history, run alone"]
async fn rollup_history_live() {
    check_history_live(&[
        (Chain::Arbitrum, "0x11fd9010c7e903ab62c40e5969912fb9bfe67072"),
        (Chain::Optimism, "0x6a9c2449c32779f89d0ccafd746152e237c1bdf2"),
        (Chain::Robinhood, "0x3840a44b5a9dfe68415b24523a6861012663320a"),
        (Chain::Base, "0x6a3657d0217db1642c58d9a6ae08ed1986283d98"),
    ])
    .await;
}

#[tokio::test]
#[ignore = "live public history providers"]
async fn indexed_history_live() {
    check_history_live(INDEXED_ADDRESSES).await;
}

#[tokio::test]
#[ignore = "queries public TRX history, run alone"]
async fn tron_native_history_live() {
    check_history_live(&[(Chain::Tron, TRON_ADDRESS)]).await;
}

#[tokio::test]
#[ignore = "queries public Plasma history, run alone"]
async fn plasma_history_live() {
    check_history_live(&[(Chain::Plasma, "0x2ded5ce31a0c61ecaf6429a1ba1a00b2bfe67099")]).await;
}

#[tokio::test]
#[ignore = "queries public Plasma USDT history, run alone"]
async fn plasma_usdt_history_live() {
    let mut logs = wallet_session::debug_log::request_logs();
    check_token_history_live(&mut logs, Chain::Plasma, "0x51e6f49ffb1c35922239de183d53539ab61bd18b", primitives::asset_constants::PLASMA_USDT_TOKEN_ID, "USDT", 6).await;
}

#[tokio::test]
#[ignore = "queries public Stable history, run alone"]
async fn stable_history_live() {
    check_history_live(&[(Chain::Stable, "0xf1829676DB577682E944fc3493d451B67Ff3E29F"), (Chain::Stable, "0xE9EBEC6ACB189fC7fB849b4e8d9D4cD30df39FEA")]).await;
}

#[tokio::test]
#[ignore = "queries public OpBNB history, run alone"]
async fn opbnb_history_live() {
    check_history_live(&[(Chain::OpBNB, "0x00ef90d2b5422a8e9a4b2f8ccc02747501720b82")]).await;
}

#[tokio::test]
#[ignore = "queries public Gnosis history, run alone"]
async fn gnosis_history_live() {
    check_history_live(&[(Chain::Gnosis, "0x2435C28CBBF8E5063c0BB416d1Edf3E9fc442df9"), (Chain::Gnosis, "0xb6e0033826b17087f5aa849d08ea32e634782df9")]).await;
}

#[tokio::test]
#[ignore = "queries public Gnosis token history, run alone"]
async fn gnosis_token_history_live() {
    let mut logs = wallet_session::debug_log::request_logs();
    check_token_history_live(&mut logs, Chain::Gnosis, "0x04c7328132bc7ffd6e4e33e61533405fbef2c12e", primitives::asset_constants::GNOSIS_USDT_TOKEN_ID, "USDT", 6).await;
}

const DASH_ADDRESS: &str = "Xni6WCNc117o7dg3fdpKE87SzA4iCtgTLH";

#[tokio::test]
#[ignore = "queries public Dash history, run alone"]
async fn dash_history_live() {
    check_history_live(&[(Chain::Dash, DASH_ADDRESS), (Chain::Dash, "XqMfUweVA6ABR2R87WeQs24XJWUndjm1JF")]).await;
}

#[tokio::test]
#[ignore = "queries public Arc history, run alone"]
async fn arc_history_live() {
    check_history_live(&[(Chain::Arc, "0x2b7da403010bfdb362ed9cf5dfbd0e0158dbcbb4")]).await;
}

#[tokio::test]
#[ignore = "queries public Celo history, run alone"]
async fn celo_history_live() {
    check_history_live(&[(Chain::Celo, "0xac342e719982635747504702234a6edd82bab826")]).await;
}

#[tokio::test]
#[ignore = "queries public Celo token history, run alone"]
async fn celo_token_history_live() {
    let mut logs = wallet_session::debug_log::request_logs();
    check_token_history_live(&mut logs, Chain::Celo, "0xcf786dfbfb1ddbda8d6dfbee9608a95d3d92c1f7", primitives::asset_constants::CELO_USDT_TOKEN_ID, "USDT", 6).await;
}

#[tokio::test]
#[ignore = "queries public Arc token history, run alone"]
async fn arc_token_history_live() {
    let mut logs = wallet_session::debug_log::request_logs();
    check_token_history_live(&mut logs, Chain::Arc, "0xe7cc1483850f515e407bc3c5a4ac7f11b9618cf8", primitives::asset_constants::ARC_EURC_TOKEN_ID, "EURC", 6).await;
}

const KUSAMA_ADDRESS: &str = "Hcbo6hyfVgExCKrjmJic9bg4gLWgYy6HLrjcXUYy2VgLG7a";
const AXELAR_ADDRESS: &str = "axelar1yzsury9fldydgk425gmphy2zyehh3emc43ds6x";

#[tokio::test]
#[ignore = "queries public Axelar history, run alone"]
async fn axelar_history_live() {
    check_history_live(&[(Chain::Axelar, AXELAR_ADDRESS)]).await;
}

#[tokio::test]
#[ignore = "queries public Kusama history, run alone"]
async fn kusama_history_live() {
    check_history_live(&[(Chain::Kusama, KUSAMA_ADDRESS), (Chain::Kusama, "H7itjF4ddFXMs8GT4pfE4qVsBpLW4VVoEuHPuvdfFXySEcv")]).await;
}

const APTOS_ADDRESS: &str = "0xcd8da4f1045d6186f4e6fffc0e3e771274d9b57e886a780153fcd0a1dc16f9fc";

#[tokio::test]
#[ignore = "queries public history, run alone"]
async fn aptos_history_live() {
    check_history_live(&[(Chain::Aptos, APTOS_ADDRESS)]).await;
}

#[tokio::test]
#[ignore = "queries public history, run alone"]
async fn sonic_sei_history_live() {
    check_history_live(&[(Chain::Sonic, "0xb7582fdb2cdb6ec0d3ac2f9360ecb154e40797a7"), (Chain::SeiEvm, "0x9b12922088166ef9d2ffc8902887e329bdae0019")]).await;
}

const COSMOS_ADDRESS: &str = "cosmos1cvh8mpz04az0x7vht6h6ekksg8wd650r39ltwj";
const CELESTIA_ADDRESS: &str = "celestia1cvh8mpz04az0x7vht6h6ekksg8wd650rq0wm5l";
const TRON_ADDRESS: &str = "TBKwjUtXVsX1r724C1V52nocBgtioDjx9u";
const INDEXED_ADDRESSES: &[(Chain, &str)] = &[
    (Chain::Injective, "inj13u6g7vqgw074mgmf2ze2cadzvkz9snlwcrtq8a"),
    (Chain::Bittensor, "5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY"),
    (Chain::Cardano, "addr1qyqjpcfjflpqll0vyg6l5tznrgkw3lrlh8jty72urjj8ps8m902swnza7hdqz3sgpkcff36wdr3qhre4ukfpxdqcyqtsu26p49"),
    (Chain::Polkadot, "17EXpJ5YV6vVXMYARj2E5fNCcvjrkofRBMbqFbVbzqQSs5a"),
];

const ALGO_ADDRESS: &str = "IVCEEIH2Q32DZNRTS5XFVEFFAQGERNZHHQT6S4UPY7ORJMHIQDSTX7YM4E";
#[tokio::test]
#[ignore = "queries AlgoNode Indexer, run alone"]
async fn algorand_history_live() {
    check_history_live(&[(Chain::Algorand, ALGO_ADDRESS)]).await;
}
#[tokio::test]
#[ignore = "queries THORChain mainnet, run alone"]
async fn thorchain_history_live() {
    check_history_live(&[(Chain::Thorchain, "thor155svs6sgxe55rnvs6ghprtqu0mh69keh95kk4u")]).await;
}

#[tokio::test]
#[ignore = "queries public Tempo USDT0 history, run alone"]
async fn tempo_history_live() {
    check_history_live(&[(Chain::Tempo, "0x694fd90234d84d0748e7e7dc8ad02706490537a3"), (Chain::Tempo, "0x48dd31adfb00bf9f0bae9901f1383e082c888374")]).await;
}

async fn check_history_live(cases: &[(Chain, &str)]) {
    use ratatui::{Terminal, backend::TestBackend};
    let mut logs = wallet_session::debug_log::request_logs();
    let mut terminal = Terminal::new(TestBackend::new(140, 32)).unwrap();
    for &(chain, address) in cases {
        let (mut app, dir) = test_app("live_history");
        let (tx, mut rx) = mpsc::unbounded_channel();
        app.event_tx = tx;
        let wallet = app.wallet_service.watch_address("History", chain, address).unwrap();
        if chain == Chain::Tempo {
            let (active, balances, errors) = app.network.scan_chain_balances(wallet.accounts.clone(), None).await;
            assert!(errors.is_empty());
            assert_eq!(active.len(), 1);
            assert!(balances.iter().any(|(_, balance)| balance.asset_id == primitives::known_assets::TEMPO_USDT0.id && balance.balance.available > 0u32.into()));
        }
        app.reload_active_wallet_data();
        app.onboarding = None;
        app.tab = Tab::Portfolio;
        let expected_asset = if chain == Chain::Tempo { primitives::known_assets::TEMPO_USDT0.clone() } else { Asset::from_chain(chain) };
        app.portfolio_screen = PortfolioScreen::AssetReceive {
            symbol: expected_asset.symbol.clone(),
            chain_index: 0,
        };
        app.handle_input(Command::Character('t').into());
        let start = std::time::Instant::now();
        app.handle_input(Command::Character('f').into());
        let mut fetched_hash = None;
        for lookup in ["Fetch", "Add"] {
            let event = tokio::time::timeout(std::time::Duration::from_secs(45), rx.recv()).await.unwrap().unwrap();
            let mut count = 0;
            while let Ok(log) = logs.try_recv() {
                let details = log.request.as_ref().unwrap();
                assert_eq!(details.status, Some(200), "{chain} request {count} {} {:?}", log.message, details.note);
                assert!(log.level == wallet_session::debug_log::LogLevel::Info, "{chain} {} {:?}", log.message, details.note);
                count += 1;
            }
            assert!(count > 0);
            let BackgroundEvent::HistoryFound(_, result) = &event else { panic!("expected history event") };
            let fetch = result.as_ref().unwrap();
            assert_eq!((fetch.skipped, fetch.archive_denied), (0, 0));
            if lookup == "Fetch" && matches!(chain, Chain::Arc | Chain::Celo | Chain::Dash | Chain::Gnosis | Chain::OpBNB | Chain::Stable | Chain::Tempo | Chain::Algorand | Chain::Thorchain) {
                assert!(fetch.rows.iter().any(|row| row.value > 0u32.into()));
            }
            assert!(!fetch.rows.is_empty());
            app.handle_background(event);
            let Some(Modal::History(history)) = &app.modal else { panic!("history closed") };
            assert_eq!(history.asset.chain(), chain);
            let row = &history.rows[history.selected];
            assert_eq!(row.id.chain, chain);
            assert!(history.rows.iter().all(|row| row.asset_id == expected_asset.id));
            eprintln!("{chain} {lookup} {count} HTTP 200 after {:?}", start.elapsed());
            let hash = row.id.hash.clone();
            terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
            let screen = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
            assert!(screen.contains(&hash));
            if chain == Chain::Dash && address == DASH_ADDRESS {
                assert!(screen.contains("From: Block reward"));
            }
            if let Some(expected) = fetched_hash.take() {
                assert_eq!(hash, expected);
            } else {
                app.handle_input(Command::Character('a').into());
                app.handle_paste(&hash);
                fetched_hash = Some(hash);
                app.handle_input(Command::Submit.into());
            }
        }
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[tokio::test]
async fn sui_history_discloses_indexer_before_lookup() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("sui_history");
    app.wallet_service.watch_address("Sui", Chain::Sui, "0x93f65b8c16c263343bbf66cf9f8eef69cb1dbc92d13f0c331b0dcaeb76b4aab6").unwrap();
    app.reload_active_wallet_data();
    app.onboarding = None;
    app.tab = Tab::Portfolio;
    app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "SUI".into(), chain_index: 0 };
    let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
    for (key, notice) in [('t', "Fetch shares this address with graphql.mainnet.sui.io"), ('a', "If RPC fails, graphql.mainnet.sui.io receives the hash")] {
        app.handle_input(Command::Character(key).into());
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let screen = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(screen.contains(notice));
    }
    drop(app);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn test_receive_freeze_outputs() {
    use primitives::{TransactionFee, TransactionLoadData, TransactionLoadMetadata, UTXO};
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("freeze");
    let address = "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu";
    let chain = Chain::Bitcoin;
    let wallet = app.wallet_service.watch_address("Savings", chain, address).unwrap();
    app.reload_active_wallet_data();
    app.onboarding = None;
    app.tab = Tab::Portfolio;
    let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
    let mut render = |app: &mut App| {
        terminal.draw(|frame| crate::ui::render(frame, app)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .chunks(100)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let request = |app: &App| {
        let Some(Modal::Outputs(picker)) = &app.modal else { panic!("expected output picker") };
        let OutputSource::Network { scan: PickerScan::Loading(task), .. } = &picker.source else { panic!("expected request") };
        task.id()
    };
    app.handle_input(Command::Submit.into());
    assert!(render(&mut app).contains("[c] Coin Control"));
    app.handle_input(Command::Character('c').into());
    let canceled = request(&app);
    app.handle_input(Command::Character('r').into());
    let current = request(&app);
    app.handle_background(BackgroundEvent::OutputsFound(canceled, Err("stale".into())));
    assert_eq!(request(&app), current);
    let outputs: Vec<_> = [100_000_000u64, 25_000_000]
        .into_iter()
        .enumerate()
        .map(|(index, value)| UTXO {
            transaction_id: "ab".repeat(32),
            vout: index as i32,
            value: value.into(),
            address: address.into(),
        })
        .collect();
    let listed: Vec<_> = outputs.iter().cloned().map(|utxo| AccountOutput { utxo, pending: false }).collect();
    let coin = AssetBalance::new(chain.as_asset_id(), 125_000_000u64.into());
    app.handle_background(BackgroundEvent::OutputsFound(current, Ok((coin.clone(), listed.clone()))));
    app.handle_input(Command::Down.into());
    app.handle_input(Command::Character(' ').into());
    let picker = render(&mut app);
    assert!(picker.contains("[x] Frozen  #1") && picker.contains("0.25 BTC"), "{picker}");
    app.portfolio.balances_hidden = true;
    assert!(!render(&mut app).contains("0.25"));
    app.portfolio.balances_hidden = false;
    app.handle_input(Command::Back.into());
    let asset = Asset::from_chain(chain);
    let balance = app.portfolio.holding_balance(&asset, address).unwrap();
    assert_eq!(balance.balance.available, 100_000_000u64.into());
    assert_eq!(total_asset_quantity(balance), coin.balance.available);
    app.handle_input(Command::Back.into());
    let overview = render(&mut app);
    assert!(overview.contains("Frozen: 0.25"), "{overview}");
    testkit::update_balances(&mut app, &wallet.id, vec![(address.into(), coin.clone())]);
    let store = LocalStore::open(Some(dir.clone())).unwrap();
    assert_eq!(store.wallet_balances(&wallet.id)["bitcoin"].balance.frozen, 25_000_000u64.into());
    assert!(store.frozen_outputs(Chain::Litecoin, address).is_none());
    assert!(store.frozen_outputs(chain, "other").is_none());
    let frozen = store.frozen_outputs(chain, address).unwrap();
    let mut pending = listed.clone();
    pending[1].pending = true;
    let mut refreshed = coin.clone();
    frozen.split_balance(&mut refreshed, &pending);
    assert_eq!(refreshed.balance.available, coin.balance.available);
    frozen.split_balance(&mut refreshed, &listed[..1]);
    assert_eq!(refreshed.balance.frozen, 0u32.into());
    let mut metadata = TransactionLoadMetadata::Bitcoin { payments: vec![], utxos: outputs.clone() };
    assert!(store.exclude_frozen(chain, address, &mut metadata).unwrap());
    let load = TransactionLoadData {
        fee: TransactionFee::new_from_fee(1000.into(), asset.id.clone()),
        metadata,
    };
    let total = &coin.balance.available;
    let amount = gemstone::services::transfer::resolve_transfer_amount(&asset, total, total, &asset.id, total, &load, true).unwrap();
    assert_eq!(amount, 99_999_000u64.into());
    assert!(gemstone::services::transfer::resolve_transfer_amount(&asset, total, total, &asset.id, total, &load, false).is_err());
    app.handle_input(Command::Submit.into());
    app.handle_input(Command::Character('c').into());
    app.handle_background(BackgroundEvent::OutputsFound(request(&app), Ok((coin, listed))));
    app.handle_input(Command::Submit.into());
    assert!(app.store.exclude_frozen(chain, address, &mut TransactionLoadMetadata::Bitcoin { payments: vec![], utxos: outputs }).is_err());
    for code in [Command::Submit, Command::Down, Command::Submit, Command::Back, Command::Back] {
        app.handle_input(code.into());
    }
    assert!(app.store.frozen_outputs(chain, address).is_none());
    assert!(!render(&mut app).contains("Frozen:"));
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn test_portfolio_token_picker() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("token_picker");
    let wallet = Wallet::mock_with_accounts(vec![Account::mock(Chain::Solana, "11111111111111111111111111111111")]);
    app.store.upsert_wallet(wallet.clone(), vec![Asset::from_chain(Chain::Solana)]).unwrap();
    app.reload_active_wallet_data();
    app.onboarding = None;
    app.tab = Tab::Portfolio;
    let find = Input::new(Command::Character('f'), Modifiers::CONTROL);
    let request = |app: &App| {
        let Some(Modal::AddToken { page: AddTokenPage::Find(picker), .. }) = &app.modal else { panic!("expected picker") };
        let PickerScan::Loading(task) = &picker.scan else { panic!("expected scan") };
        task.id()
    };
    app.handle_input(Command::Character('t').into());
    app.handle_input(Command::Character('a').into());
    app.handle_input(find);
    let canceled = request(&app);
    app.handle_input(Command::Back.into());
    assert!(matches!(&app.modal, Some(Modal::AddToken { token_address, page: AddTokenPage::Form, .. }) if token_address == "a"));
    app.handle_input(find);
    let current = request(&app);
    app.handle_background(BackgroundEvent::TokensFound(canceled, Err("stale".into())));
    assert_eq!(request(&app), current);
    let mut tokens = ["AAA", "BBB", "CCC"].map(|symbol| Asset::new(AssetId::token(Chain::Solana, symbol), format!("Name {symbol}"), symbol.into(), 2, primitives::AssetType::SPL));
    tokens[1].id = AssetId::token(Chain::Solana, &format!("{}tail", "a".repeat(80)));
    app.handle_background(BackgroundEvent::TokensFound(current, Ok(wallet_session::network::TokenDiscovery { tokens: tokens.to_vec(), failed: 1 })));
    app.handle_input(Command::Submit.into());
    assert_eq!(app.store.wallet_assets(&wallet.id).len(), 1);
    for key in [' ', 'j', 'j', ' '] {
        app.handle_input(Command::Character(key).into());
    }
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let screen: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(screen.contains("tail") && screen.contains("[Space] Toggle  [Enter] Add selected"));
    assert!(!screen.contains("[↑/↓] Move") && !screen.contains("[Esc] Back"));
    assert!(
        screen.contains("[x] Name AAA") && screen.contains("[ ] Name BBB") && screen.contains("[x] Name CCC") && screen.contains("1 unavailable"),
        "{screen}"
    );
    app.handle_input(Command::Submit.into());
    assert!(app.modal.is_none());
    let saved = LocalStore::open(Some(dir.clone())).unwrap().wallet_assets(&wallet.id);
    assert_eq!(saved, vec![Asset::from_chain(Chain::Solana), tokens[0].clone(), tokens[2].clone()]);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn test_add_token_discovery_hint_follows_chain() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut app, dir) = test_app("discovery_hint");
    app.onboarding = None;
    app.tab = Tab::Portfolio;
    let chains = [Chain::XLayer, Chain::Base, Chain::Solana, Chain::Tron];
    app.portfolio.active_wallet = Some(Wallet::mock_with_accounts(chains.map(|chain| Account::mock(chain, "address")).to_vec()));
    let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
    for (chain, color) in chains.into_iter().zip([Color::Cyan, Color::DarkGray, Color::Cyan, Color::DarkGray]) {
        app.modal = Some(Modal::AddToken {
            chain_index: app.token_capable_chains().iter().position(|candidate| *candidate == chain).unwrap(),
            page: AddTokenPage::Form,
            token_address: String::new(),
            focus_address: false,
            error: None,
        });
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let rows: Vec<String> = buffer.content().chunks(120).map(|row| row.iter().map(|cell| cell.symbol()).collect()).collect();
        let label = if color == Color::DarkGray { Color::DarkGray } else { Color::White };
        assert!(!rows.iter().any(|row| row.contains("Switch field") || row.contains("[Esc] Cancel")));
        assert!(rows.iter().any(|row| row.contains("[←/→] [/] Search")));
        assert!(rows.iter().any(|row| row.contains("[Enter] Lookup & Add  [Ctrl+F] Find tokens")));
        for key in [Command::NextField, Command::PreviousField, Command::Down, Command::Up] {
            app.handle_input(Input::from(key));
            assert!(matches!(&app.modal, Some(Modal::AddToken { focus_address, .. }) if *focus_address == matches!(key, Command::Down | Command::NextField)));
        }
        for (key, expected) in [("[Ctrl+F]", color), ("Find tokens", label), ("[Enter]", Color::Cyan), ("Lookup & Add", Color::White)] {
            let (row, prefix) = rows.iter().enumerate().find_map(|(row, line)| line.split_once(key).map(|(prefix, _)| (row, prefix))).unwrap();
            assert_eq!(buffer[(prefix.chars().count() as u16, row as u16)].fg, expected, "{chain} {key}");
        }
    }
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_portfolio_add_token_follows_selected_network() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut app, dir) = test_app("portfolio_add_token");
    app.portfolio.active_wallet = Some(Wallet::mock_with_accounts(vec![
        Account::mock(Chain::Ethereum, "0x1111111111111111111111111111111111111111"),
        Account::mock(Chain::HyperCore, "0x1111111111111111111111111111111111111111"),
        Account::mock(Chain::Hyperliquid, "0x1111111111111111111111111111111111111111"),
        Account::mock(Chain::Bitcoin, "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa"),
        Account::mock(Chain::Solana, "11111111111111111111111111111111"),
    ]));
    app.portfolio.assets = [Chain::Ethereum, Chain::Bitcoin, Chain::Solana].map(Asset::from_chain).to_vec();
    app.onboarding = None;
    app.tab = Tab::Portfolio;
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();

    for (symbol, expected_color) in [("BTC", Color::DarkGray), ("SOL", Color::Cyan)] {
        app.portfolio_selected = app.filtered_portfolio_groups().iter().position(|group| group.symbol == symbol).unwrap();
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let rows: Vec<String> = buffer.content().chunks(80).map(|row| row.iter().map(|cell| cell.symbol()).collect()).collect();
        let actions = rows.iter().position(|row| row.contains("Portfolio Actions")).unwrap();
        let primary = &rows[actions + 1];
        assert!(primary.contains("[w] Swap  [a] Add Chain") && !primary.contains("[l/Enter]"));
        let footer = &rows[actions + 2];
        let (prefix, _) = primary.split_once("[t] Add Token").unwrap();
        let column = prefix.chars().count() as u16;
        assert_eq!(buffer[(column, (actions + 1) as u16)].fg, expected_color);
        assert!(footer.contains("[/] Filter  [r] Refresh  [c] Currency  [d] Remove") && !footer.contains("[h/Esc]"));

        app.handle_input(Input::from(Command::Character('t')));
        if symbol == "SOL" {
            let Some(Modal::AddToken { chain_index, .. }) = &app.modal else { panic!("expected Add Token") };
            assert_eq!(app.token_capable_chains()[*chain_index], Chain::Solana);
        } else {
            assert!(app.modal.is_none());
        }
    }
    assert!(!app.token_capable_chains().contains(&Chain::HyperCore));
    assert!(app.token_capable_chains().contains(&Chain::Hyperliquid));
    app.handle_paste("draft");
    app.handle_input(Command::Up.into());
    app.handle_input(Command::Character('/').into());
    app.handle_paste("hypercore");
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let screen: String = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect();
    assert!(screen.contains("Select Chain") && screen.contains("No matching chains"));
    app.handle_input(Command::Submit.into());
    app.handle_input(Command::Back.into());
    let Some(Modal::AddToken {
        chain_index,
        page: AddTokenPage::Form,
        focus_address: false,
        ..
    }) = app.modal
    else {
        panic!("expected token form")
    };
    assert_eq!(app.token_capable_chains()[chain_index], Chain::Solana);
    app.handle_input(Command::Character('/').into());
    app.handle_paste("ethereum");
    app.handle_input(Command::Submit.into());
    let Some(Modal::AddToken {
        chain_index,
        page: AddTokenPage::Form,
        focus_address: true,
        ref token_address,
        ..
    }) = app.modal
    else {
        panic!("expected address field")
    };
    assert_eq!(token_address, "draft");
    assert_eq!(app.token_capable_chains()[chain_index], Chain::Ethereum);
    app.handle_input(Command::Back.into());
    app.handle_input(Command::Character('/').into());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let screen: String = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect();
    assert!(screen.contains("[Enter] Done") && !screen.contains("[Enter/Esc] Done"));
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_swap_action_is_disabled_for_an_asset_without_a_route() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut app, dir) = test_app("unavailable_swap");
    let mut wallet = app
        .wallet_service
        .create_wallet(
            "Swap test".into(),
            app.wallet_service.generate_mnemonic(12).unwrap(),
            Zeroizing::new(String::new()),
            Some(Zeroizing::new("test-password".into())),
        )
        .unwrap();
    if wallet.account(Chain::Starknet).is_none() {
        wallet.accounts.push(Account::mock(Chain::Starknet, "0x1234"));
    }
    let mut unsupported = Asset::from_chain(Chain::Starknet);
    unsupported.id = AssetId::from_token(Chain::Starknet, "0x1234");
    unsupported.symbol = "STARKTEST".into();
    app.reload_active_wallet_data();
    app.portfolio.active_wallet = Some(wallet);
    app.portfolio.assets = vec![Asset::from_chain(Chain::Ethereum), Asset::from_chain(Chain::Solana), unsupported];
    app.onboarding = None;
    app.modal = None;
    app.tab = Tab::Portfolio;

    let mut terminal = Terminal::new(TestBackend::new(120, 26)).unwrap();
    let swap_color = |terminal: &mut Terminal<TestBackend>, app: &mut App| {
        terminal.draw(|frame| crate::ui::render(frame, app)).unwrap();
        let cells = terminal.backend().buffer().content();
        cells.windows(8).find(|cells| cells.iter().map(|cell| cell.symbol()).eq(["[", "w", "]", " ", "S", "w", "a", "p"])).unwrap()[0].fg
    };
    app.portfolio_selected = app.filtered_portfolio_groups().iter().position(|group| group.symbol == "STARKTEST").unwrap();
    assert_eq!(swap_color(&mut terminal, &mut app), Color::DarkGray);
    app.handle_input(Input::new(Command::Character('w'), Modifiers::NONE));
    assert!(app.modal.is_none());
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert_eq!(swap_color(&mut terminal, &mut app), Color::DarkGray);
    app.handle_input(Input::new(Command::Character('w'), Modifiers::NONE));
    assert!(app.modal.is_none());

    app.handle_input(Input::new(Command::Back, Modifiers::NONE));
    app.portfolio_selected = app.filtered_portfolio_groups().iter().position(|group| group.symbol == "ETH").unwrap();
    assert_ne!(swap_color(&mut terminal, &mut app), Color::DarkGray);
    app.handle_input(Input::new(Command::Character('w'), Modifiers::NONE));
    assert!(matches!(app.modal, Some(Modal::Swap(_))));
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_swap_shows_the_quote_and_discards_answers_for_an_edited_amount() {
    use gemstone::gem_swapper::{SwapperProvider, SwapperProviderType, SwapperQuote};
    use gemstone::services::swap::{GemSwapProviderAnswer, GemSwapRequest, round::GemSwapQuoteEvent, rules::quote_request};
    use ratatui::{Terminal, backend::TestBackend};

    let (mut app, dir) = test_app("swap_quote");
    let words = app.wallet_service.generate_mnemonic(12).unwrap();
    let wallet = app
        .wallet_service
        .create_wallet("Swap test".into(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("test-password".into())))
        .unwrap();
    let pay = Asset::from_chain(Chain::Ethereum);
    let receive = Asset::from_chain(Chain::Solana);
    let address = wallet.account(pay.chain()).unwrap().address.clone();
    app.store.save_account_balances(&wallet.id, vec![(address, AssetBalance::new(pay.id.clone(), 1_000_000_000_000_000_000u64.into()))]).unwrap();
    app.reload_active_wallet_data();
    app.portfolio.assets = vec![pay.clone(), receive.clone()];
    const SAVINGS_ADDRESS: &str = "GvhwZwtV32kYUXUw965CUM3KGPdtBsDwPVpi92brY5R2";
    app.portfolio.wallets.push(Wallet {
        id: WalletId::View(Chain::Solana, SAVINGS_ADDRESS.into()),
        wallet_type: WalletType::View,
        name: "Savings".into(),
        ..Wallet::mock_with_accounts(vec![Account::mock(Chain::Solana, SAVINGS_ADDRESS)])
    });
    app.onboarding = None;
    app.modal = None;
    app.tab = Tab::Portfolio;
    app.handle_input(Input::new(Command::Character('w'), Modifiers::NONE));
    let market_price = |price| Price::new(price, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko);
    app.portfolio.prices.insert(pay.id.to_string(), market_price(2000.0));
    app.portfolio.prices.insert(receive.id.to_string(), market_price(100.0));
    for code in [Command::Up, Command::PreviousField, Command::NextField, Command::NextField] {
        app.handle_input(code.into());
    }
    app.handle_input(Command::Character('f').into());
    app.handle_paste("200");
    let generation = testkit::swap_request(&app);
    let value = 100_000_000_000_000_000u64.into();
    let request = quote_request(&wallet, &pay, &receive, value, false, None).unwrap();
    let input = GemSwapRequest {
        pay_asset_id: pay.id.clone(),
        receive_asset_id: receive.id.clone(),
        value: request.value.clone(),
        slippage_bps: None,
    };
    let provider = SwapperProvider::NearIntents;
    let quote = SwapperQuote::from_route(&request, &SwapperProviderType::new(provider), 2_000_000_000u64.into(), 100, &(), Some(25)).unwrap();
    app.handle_background(BackgroundEvent::Swap(generation, wallet_session::swap::SwapEvent::Quote(GemSwapQuoteEvent::Providers(Ok(vec![provider])))));
    let answer = GemSwapProviderAnswer::Quote { provider, quote, leaves_no_dust: false };
    app.handle_background(BackgroundEvent::Swap(generation, wallet_session::swap::SwapEvent::Quote(GemSwapQuoteEvent::Answer(input.clone(), Box::new(answer.clone())))));

    let mut terminal = Terminal::new(TestBackend::new(100, 26)).unwrap();
    let render = |terminal: &mut Terminal<TestBackend>, app: &mut App| {
        terminal.draw(|frame| crate::ui::render(frame, app)).unwrap();
        terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect::<String>()
    };
    let quoted = render(&mut terminal, &mut app);
    assert!(quoted.contains("GEM WALLET"));
    let buffer = terminal.backend().buffer();
    let corner = |symbol: &str| buffer.content().iter().position(|cell| cell.symbol() == symbol).unwrap();
    let (left, top) = buffer.pos_of(corner("╭"));
    let (right, bottom) = buffer.pos_of(corner("╯"));
    assert!(left > 0 && top > 0);
    assert_eq!(left, buffer.area.right() - right - 1);
    assert_eq!(top, buffer.area.bottom() - bottom - 1);
    assert!(quoted.find("Minimum received").unwrap() < quoted.find("Review swap").unwrap());
    assert!(quoted.contains("Near Intents") || quoted.contains("NEAR Intents"), "{quoted}");
    assert!(quoted.contains("Minimum received  1.98"), "{quoted}");
    assert!(quoted.contains("200 USD ≈ 0.1 ETH") && quoted.contains("2 SOL · Solana ($200.00)"), "{quoted}");

    app.handle_input(Input::new(Command::Down, Modifiers::NONE));
    assert_eq!(testkit::swap_request(&app), generation, "moving focus preserves the current quote");
    app.handle_input(Input::new(Command::Character('l'), Modifiers::NONE));
    app.handle_input(Input::new(Command::Character('/'), Modifiers::NONE));
    app.handle_paste("solana");
    let asset_picker = render(&mut terminal, &mut app);
    assert!(asset_picker.contains("Receive asset") && asset_picker.contains("SOL · Solana") && !asset_picker.contains("ETH · Ethereum"), "{asset_picker}");
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert_eq!(testkit::swap_request(&app), generation, "reselecting the same asset keeps the quote");

    app.handle_input(Input::new(Command::Character('p'), Modifiers::CONTROL));
    app.handle_input(Input::new(Command::Character('j'), Modifiers::NONE));
    assert_eq!(testkit::swap_request(&app), generation, "highlighting a wallet keeps the quote until it is selected");
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    app.handle_background(BackgroundEvent::Swap(generation, wallet_session::swap::SwapEvent::Quote(GemSwapQuoteEvent::Answer(input.clone(), Box::new(answer.clone())))));
    let external = render(&mut terminal, &mut app);
    assert!(external.contains("Receive wallet  Savings") && external.contains(SAVINGS_ADDRESS) && !external.contains("Minimum received"), "{external}");
    assert_ne!(testkit::swap_request(&app), generation);
    app.handle_input(Input::new(Command::Character('l'), Modifiers::NONE));
    app.handle_input(Input::new(Command::Character('k'), Modifiers::NONE));
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    app.handle_input(Input::new(Command::Character('k'), Modifiers::NONE));
    app.handle_input(Input::new(Command::Character('k'), Modifiers::NONE));
    app.portfolio.prices.insert(pay.id.to_string(), market_price(1000.0));
    app.handle_input(Input::new(Command::Character('r'), Modifiers::CONTROL));
    let repriced = render(&mut terminal, &mut app);
    assert!(repriced.contains("200 USD ≈ 0.2 ETH") && !repriced.contains("Minimum received"), "{repriced}");
    app.handle_paste("-20");
    let invalid = render(&mut terminal, &mut app);
    assert!(invalid.contains("positive fiat amount") && !invalid.contains("≈ 0.2 ETH"), "{invalid}");
    app.handle_input(Command::Function(3).into());
    let half = render(&mut terminal, &mut app);
    assert!(half.contains("0.5  (available 1 ETH)"), "{half}");
    app.handle_paste("0.2");
    app.handle_background(BackgroundEvent::Swap(generation, wallet_session::swap::SwapEvent::Quote(GemSwapQuoteEvent::Answer(input, Box::new(answer)))));
    let edited = render(&mut terminal, &mut app);
    assert!(edited.contains("0.2") && !edited.contains("Minimum received"), "{edited}");
    app.handle_input(Input::new(Command::Back, Modifiers::NONE));
    assert!(app.modal.is_none());

    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_swap_receive_picker_lists_assets_from_other_saved_wallets() {
    use ratatui::{Terminal, backend::TestBackend};

    const SOLANA: &str = "GvhwZwtV32kYUXUw965CUM3KGPdtBsDwPVpi92brY5R2";
    const SOLANA_BACKUP: &str = "HWjmoUNYckccg9Qrwi43JTzBcGcM1nbdAtATf9GXmz16";
    const STARKNET: &str = "0x0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let (mut app, dir) = test_app("swap_receive_wallet_assets");
    let mut payer = app
        .wallet_service
        .create_wallet(
            "Pay wallet".into(),
            app.wallet_service.generate_mnemonic(12).unwrap(),
            Zeroizing::new(String::new()),
            Some(Zeroizing::new("test-password".into())),
        )
        .unwrap();
    payer.accounts.retain(|account| account.chain == Chain::Ethereum);
    for (chain, address, name) in [(Chain::Solana, SOLANA, "Solana wallet"), (Chain::Solana, SOLANA_BACKUP, "Backup wallet"), (Chain::Starknet, STARKNET, "Starknet wallet")] {
        let wallet = Wallet {
            id: WalletId::View(chain, address.into()),
            wallet_type: WalletType::View,
            name: name.into(),
            ..Wallet::mock_with_accounts(vec![Account::mock(chain, address)])
        };
        app.store.upsert_wallet(wallet, vec![Asset::from_chain(chain)]).unwrap();
    }
    app.reload_active_wallet_data();
    app.portfolio.active_wallet = Some(payer);
    app.portfolio.assets = vec![Asset::from_chain(Chain::Ethereum)];
    app.onboarding = None;
    app.modal = None;
    app.tab = Tab::Portfolio;

    let mut terminal = Terminal::new(TestBackend::new(100, 26)).unwrap();
    let render = |terminal: &mut Terminal<TestBackend>, app: &mut App| {
        terminal.draw(|frame| crate::ui::render(frame, app)).unwrap();
        terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect::<String>()
    };
    for key in [Command::Character('w'), Command::Up, Command::Submit] {
        app.handle_input(Input::new(key, Modifiers::NONE));
    }
    let pay = render(&mut terminal, &mut app);
    assert!(pay.contains("ETH · Ethereum") && !pay.contains("STRK · Starknet") && !pay.contains("SOL · Solana"), "{pay}");
    for key in [Command::Back, Command::Down, Command::Down, Command::Submit] {
        app.handle_input(Input::new(key, Modifiers::NONE));
    }
    let receive = render(&mut terminal, &mut app);
    let solana_group = receive.find("Solana wallet").unwrap();
    let backup_group = receive.find("Backup wallet").unwrap();
    let starknet_group = receive.find("Starknet wallet").unwrap();
    assert!(receive[solana_group..backup_group].contains("SOL · Solana"), "{receive}");
    assert!(receive[backup_group..starknet_group].contains("SOL · Solana"), "{receive}");
    assert!(receive[starknet_group..].contains("STRK · Starknet"), "{receive}");
    app.handle_input(Input::new(Command::Down, Modifiers::NONE));
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    let backup = render(&mut terminal, &mut app);
    assert!(backup.contains("Receive wallet  Backup wallet") && backup.contains(SOLANA_BACKUP), "{backup}");
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    app.handle_input(Input::new(Command::Character('/'), Modifiers::NONE));
    app.handle_paste("Starknet wallet");
    let filtered = render(&mut terminal, &mut app);
    assert!(filtered.contains("STRK · Starknet") && !filtered.contains("Backup wallet"), "{filtered}");
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    let selected = render(&mut terminal, &mut app);
    assert!(selected.contains("Receive wallet  Starknet wallet") && selected.contains(STARKNET), "{selected}");
    app.handle_input(Input::new(Command::Character('p'), Modifiers::CONTROL));
    let wallets = render(&mut terminal, &mut app);
    let (_, picker) = wallets.split_once("┌Receive wallet").unwrap();
    let (picker, _) = picker.split_once('└').unwrap();
    assert!(picker.contains("Starknet wallet") && picker.contains(STARKNET) && !picker.contains("Pay wallet") && !picker.contains("Solana wallet"));
    let mut small = Terminal::new(TestBackend::new(40, 14)).unwrap();
    app.handle_input(Command::Back.into());
    for _ in 0..3 {
        app.handle_input(Command::Down.into());
    }
    let review = render(&mut small, &mut app);
    assert!(review.contains("[Enter] Review swap"));
    app.handle_input(Command::NextField.into());
    assert!(render(&mut small, &mut app).contains("Pay asset"));
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_send_picks_another_wallet_on_the_selected_network() {
    const SENDER: &str = "rnBFvgZphmN39GWzUJeUitaP22Fr9be75H";
    const FIRST: &str = "rnCRC2AqXhFCnb9ULHtyCNrRYXgYuLBvZF";
    const SECOND: &str = "rEb8TK3gBgk5auZkwc6sHnwrGVJH8DuaLh";
    let (mut app, dir) = test_app("wallet_recipient");
    app.onboarding = None;
    let sender = Wallet::mock_with_accounts(vec![Account::mock(Chain::Xrp, SENDER)]);
    let recipient = Wallet {
        id: WalletId::View(Chain::Xrp, FIRST.into()),
        wallet_type: WalletType::View,
        name: "Savings".into(),
        ..Wallet::mock_with_accounts(vec![
            Account::mock(Chain::Xrp, FIRST),
            Account::mock(Chain::Xrp, SECOND),
            Account::mock(Chain::Ethereum, "0x0000000000000000000000000000000000000001"),
        ])
    };
    app.portfolio.active_wallet = Some(sender.clone());
    app.portfolio.wallets = vec![sender, recipient];
    app.portfolio.assets = vec![Asset::from_chain(Chain::Xrp)];
    app.tab = Tab::Portfolio;
    app.portfolio_screen = PortfolioScreen::Send {
        asset_id: Chain::Xrp.as_asset_id(),
        symbol: "XRP".into(),
        return_chain_index: 0,
    };
    app.send.memo = "12345".into();

    app.handle_input(Input::new(Command::Character('p'), Modifiers::CONTROL));
    let Some(Modal::PickRecipient { choices, .. }) = &app.modal else { panic!("expected recipient picker") };
    assert_eq!(choices.iter().map(|choice| choice.address.as_str()).collect::<Vec<_>>(), [FIRST, SECOND]);
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Submit));
    assert_eq!(app.send.tab().recipient, SECOND);
    assert!(app.send.memo.is_empty());
    assert_eq!(app.recipient_name(Chain::Xrp, SECOND, None), Some(("Wallet", "Savings".into())));
    assert_eq!(app.recipient_name(Chain::Xrp, SENDER, None), None);

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 35)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered: String = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains(&format!("Savings · {SECOND}")));
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_contacts_network_search_preserves_draft_and_aligns_fields() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("contact_network_search");
    app.onboarding = None;
    let mut terminal = Terminal::new(TestBackend::new(65, 24)).unwrap();
    let mut render = |app: &mut App| {
        terminal.draw(|frame| crate::ui::render(frame, app)).unwrap();
        terminal.backend().buffer().content().chunks(65).map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>()).collect::<Vec<_>>()
    };
    let key = |app: &mut App, code| app.handle_input(Input::from(code));
    key(&mut app, Command::Character('P'));
    key(&mut app, Command::Character('n'));
    app.handle_paste("Exchange");
    key(&mut app, Command::NextField);
    app.handle_paste("Deposit account");
    key(&mut app, Command::NextField);
    key(&mut app, Command::Character('/'));
    app.handle_paste("no-such-network");
    key(&mut app, Command::Submit);
    assert!(render(&mut app).iter().any(|line| line.contains("No matching networks")));
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    for query in ["xMr", "Monero"] {
        app.handle_paste(query);
        assert_eq!(render(&mut app).iter().filter(|line| line.contains("(XMR)")).count(), 1);
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    }
    for ch in "xRp".chars() {
        key(&mut app, Command::Character(ch));
    }
    assert!(render(&mut app).iter().any(|line| line.contains("(XRP)")));
    key(&mut app, Command::Submit);
    app.handle_paste(&"Z".repeat(50));
    key(&mut app, Command::Down);
    app.handle_paste("12345");
    key(&mut app, Command::Up);
    key(&mut app, Command::Up);
    let lines = render(&mut app);
    let column = |text: &str| lines.iter().find_map(|line| line.split_once(text).map(|(left, _)| left.chars().count())).unwrap();
    for value in ["Deposit account", "XRP", "ZZZZ", "12345"] {
        assert_eq!(column(value), column("Exchange"));
    }
    let address = lines.iter().position(|line| line.contains("ZZZZ")).unwrap();
    assert_eq!(lines[address + 1].chars().nth(column("Exchange")), Some('Z'));

    for (query, action) in [("Ethereum", Command::Back), ("XRP", Command::Submit)] {
        key(&mut app, Command::Submit);
        app.handle_paste(query);
        key(&mut app, action);
        assert!(matches!(&app.modal, Some(Modal::ContactEditor(editor)) if editor.network_search.is_none() && editor.recipient.chain == Chain::Xrp && editor.recipient.memo == "12345"));
    }
    key(&mut app, Command::Up);
    key(&mut app, Command::Submit);
    app.handle_paste("Solana");
    key(&mut app, Command::Submit);
    assert!(matches!(&app.modal, Some(Modal::ContactEditor(editor)) if editor.recipient.chain == Chain::Solana && editor.recipient.memo.is_empty() && editor.recipient.address == "Z".repeat(50)));
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn test_contacts_paste_manage_pick_and_review() {
    const XRP: &str = "rEb8TK3gBgk5auZkwc6sHnwrGVJH8DuaLh";
    const ETH: &str = "0x0000000000000000000000000000000000000001";
    let (mut app, dir) = test_app("contact_workflow");
    app.onboarding = None;
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 35)).unwrap();
    let key = |app: &mut App, key| app.handle_input(Input::from(key));
    let shortcut = |app: &mut App, ch| app.handle_input(Input::new(Command::Character(ch), Modifiers::CONTROL));

    key(&mut app, Command::Character('P'));
    assert_eq!(app.tab, Tab::Contacts);
    key(&mut app, Command::Character('n'));
    app.handle_paste("Exchange");
    key(&mut app, Command::Down);
    app.handle_paste("Deposit account");
    key(&mut app, Command::Down);
    key(&mut app, Command::Down);
    app.handle_paste(&format!("ripple:{XRP}?amount=10&dt=12345"));
    key(&mut app, Command::Down);
    key(&mut app, Command::Down);
    key(&mut app, Command::Submit);
    key(&mut app, Command::Character('a'));
    key(&mut app, Command::Down);
    app.handle_paste(ETH);
    key(&mut app, Command::Down);
    key(&mut app, Command::Submit);
    let reopened = LocalStore::open(Some(dir.clone())).unwrap();
    let saved = reopened.contacts();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].contact.description.as_deref(), Some("Deposit account"));
    assert_eq!(saved[0].addresses.iter().map(|address| address.chain).collect::<Vec<_>>(), [Chain::Xrp, Chain::Ethereum]);

    let asset = Asset::from_chain(Chain::Xrp);
    app.tab = Tab::Portfolio;
    app.portfolio_screen = PortfolioScreen::Send {
        asset_id: asset.id.clone(),
        symbol: asset.symbol.clone(),
        return_chain_index: 0,
    };
    app.portfolio.assets = vec![asset.clone()];
    shortcut(&mut app, 'p');
    let Some(Modal::PickRecipient { choices, .. }) = &app.modal else { panic!("expected recipient picker") };
    assert_eq!(choices.len(), 1);
    key(&mut app, Command::Submit);
    assert_eq!(app.send.tab().recipient, XRP);
    assert_eq!(app.send.memo, "12345");
    shortcut(&mut app, 's');
    assert!(matches!(&app.modal, Some(Modal::SaveToContact { recipient, .. }) if recipient.address == XRP && recipient.memo == "12345"));
    key(&mut app, Command::Back);

    let fee = primitives::TransactionFee::new_from_fee(10u32.into(), asset.id.clone());
    let memo = Some(app.send.memo.clone());
    let load_input = primitives::TransactionLoadInput {
        input_type: TransactionInputType::Transfer { asset: asset.clone() },
        sender_address: "sender".into(),
        destination_address: XRP.into(),
        value: 1_000_000u32.into(),
        gas_price: fee.gas_price_type.clone(),
        memo: memo.clone(),
        is_max_value: false,
        metadata: primitives::TransactionLoadMetadata::None,
    };
    app.handle_background(BackgroundEvent::TransferPrepared(Ok(PreparedTransfer {
        contract_method: None,
        utxo_plan: None,
        chain: Chain::Xrp,
        asset,
        from_address: load_input.sender_address.clone(),
        to_address: XRP.into(),
        value: load_input.value.clone(),
        memo,
        fee_priority: FeePriority::Normal,
        load_input,
        load_data: primitives::TransactionLoadData {
            fee,
            metadata: primitives::TransactionLoadMetadata::None,
        },
    })));
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered: String = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect();
    for text in ["Contact : Exchange", XRP, "Memo    : 12345"] {
        assert!(rendered.contains(text), "missing review text {text}");
    }
    key(&mut app, Command::Back);
    key(&mut app, Command::Up);
    shortcut(&mut app, 'u');
    assert!(app.send.tab().recipient.is_empty() && app.send.memo.is_empty());

    app.tab = Tab::Contacts;
    key(&mut app, Command::Down);
    key(&mut app, Command::Character('d'));
    key(&mut app, Command::Submit);
    assert_eq!(app.store.contacts()[0].addresses.len(), 1);
    assert_eq!(app.store.contacts()[0].addresses[0].address, XRP);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn watch_search_masked_balances_and_small_screen() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("watch");
    let address = "0x9858EfFD232B4033E47d90003D41EC34EcaEda94";
    for code in [Command::Up, Command::Submit, Command::Submit] {
        app.handle_input(code.into());
    }
    assert_eq!(app.onboarding.as_ref().unwrap().key_field, ImportKeyField::PrivateKey);
    app.handle_input(Command::Up.into());
    app.handle_input(Command::Character('/').into());
    app.handle_paste("ethereum");
    app.handle_input(Command::Submit.into());
    assert!(!app.onboarding.as_ref().unwrap().can_import_key());
    app.handle_paste(address);
    assert!(app.onboarding.as_ref().unwrap().can_import_key());
    app.handle_input(Command::Up.into());
    assert_eq!(app.onboarding.as_ref().unwrap().key_field, ImportKeyField::Chain);
    assert!(app.onboarding.as_ref().unwrap().can_import_key());
    app.handle_input(Command::Submit.into());
    assert!(app.onboarding.is_none());
    let wallet = app.portfolio.active_wallet.clone().unwrap();
    assert_eq!(wallet.wallet_type, WalletType::View);
    assert_eq!(app.lock_password_requirement(), LockPasswordRequirement::CreateNew);
    assert!(!app.store.has_keys());
    assert!(app.wallet_service.watch_address("duplicate", Chain::Ethereum, address).is_err());
    assert!(app.wallet_service.watch_address("bad", Chain::Ethereum, "invalid").is_err());
    let mut terminal = Terminal::new(TestBackend::new(40, 24)).unwrap();
    let render = |app: &mut App, t: &mut Terminal<TestBackend>| {
        t.draw(|frame| crate::ui::render(frame, app)).unwrap();
        t.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>()
    };
    let compact = render(&mut app, &mut terminal);
    assert!(compact.contains("WATCH ONLY") && compact.contains("ETH") && compact.contains("may be stale"));
    app.handle_input(Command::Character('V').into());
    let masked = render(&mut app, &mut terminal);
    assert!(masked.contains("****") && masked.contains("ETH"));
    app.handle_input(Input::new(Command::Character('f'), Modifiers::CONTROL));
    app.handle_paste("9858");
    assert!(render(&mut app, &mut terminal).contains("Address"));
    app.handle_input(Command::Back.into());
    app.handle_input(Command::Submit.into());
    app.handle_input(Command::Character('s').into());
    assert!(!app.is_in_send_view());
    let first = AssetBalance::new(AssetId::from_chain(Chain::Ethereum), 1u32.into());
    let second = AssetBalance::new(AssetId::from_chain(Chain::Ethereum), 2u32.into());
    testkit::update_balances(&mut app, &wallet.id, vec![(address.into(), first)]);
    assert!(app.activity.is_none());
    testkit::update_balances(&mut app, &wallet.id, vec![(address.into(), second)]);
    assert!(app.activity.is_some());
    app.store.mark_send(&wallet.id, Some("test transfer".into())).unwrap();
    let reopened = LocalStore::open(Some(dir.clone())).unwrap();
    assert!(reopened.mark_send(&wallet.id, Some("duplicate".into())).is_err());
    assert_eq!(reopened.uncertain_send(&wallet.id).as_deref(), Some("test transfer"));
    app.handle_input(Command::Back.into());
    app.handle_input(Command::Character('U').into());
    app.handle_input(Command::Submit.into());
    assert!(app.store.uncertain_send(&wallet.id).is_some());
    for ch in "CHECKED".chars() {
        app.handle_input(Command::Character(ch).into());
    }
    app.handle_input(Command::Submit.into());
    assert!(app.store.uncertain_send(&wallet.id).is_none());
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn wallet_export_shows_both_monero_private_keys() {
    let (mut app, dir) = test_app("wallet_monero_export");
    let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let bip39 = "test-bip39-passphrase";
    let password = "wallet-test-phrase";
    let wallet = app
        .wallet_service
        .create_wallet(
            "Monero export test".into(),
            Zeroizing::new(phrase.split_whitespace().map(str::to_owned).collect()),
            Zeroizing::new(bip39.into()),
            Some(Zeroizing::new(password.into())),
        )
        .unwrap();
    let address = gem_derivation::derive_monero_address_from_mnemonic(phrase, bip39, 0).unwrap();
    assert!(!private_key_options(&wallet, &app.store).any(|option| matches!(option, WalletSecret::MoneroKeys { .. })));
    app.store
        .save_monero_wallet(
            &wallet.id,
            wallet_session::storage::MoneroWalletState {
                address: address.clone(),
                scan: gem_monero::ScanState::new(100),
                disabled: false,
            },
        )
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    app.tab = Tab::Wallets;
    app.handle_input(Input::from(Command::Character('e')));
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Submit));
    for _ in 0..exportable_accounts(&wallet).count() {
        app.handle_input(Input::from(Command::Down));
    }
    app.handle_input(Input::from(Command::Submit));
    assert!(matches!(&app.modal, Some(Modal::ExportSecretPrompt { kind: WalletSecret::MoneroKeys { address: selected }, .. }) if *selected == address));
    app.handle_paste("wrong password");
    app.handle_input(Input::from(Command::Submit));
    assert!(matches!(app.modal, Some(Modal::ExportSecretPrompt { error: Some(_), .. })));
    app.handle_paste(password);
    app.handle_input(Input::from(Command::Submit));
    let Some(Modal::ExportSecretReveal {
        kind: WalletSecret::MoneroKeys { address: selected },
        secret,
        bip39_passphrase: None,
        ..
    }) = &app.modal
    else {
        panic!("expected the Monero private keys after authentication");
    };
    assert_eq!(selected, &address);
    let keys = gem_derivation::derive_monero_private_keys(phrase, bip39, 0, &address).unwrap();
    let (first, second) = secret.split_once(':').unwrap();
    let spend = Zeroizing::new(primitives::hex::encode(keys.spend.as_slice()));
    let view = Zeroizing::new(primitives::hex::encode(keys.view.as_slice()));
    assert!(first == spend.as_str() && second == view.as_str());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = Zeroizing::new(terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>());
    assert!(rendered.contains("Wallet  : Monero export test") && rendered.contains("Chain   : Monero") && rendered.contains("Address : "));
    assert!(rendered.contains("┌▶ Private spend key") && rendered.contains(spend.as_str()));
    assert!(rendered.contains("Private view key") && rendered.contains(view.as_str()));
    assert!(rendered.contains("[y] Copy selected key"));
    let Some(Modal::ExportSecretReveal { targets, .. }) = &app.modal else { unreachable!() };
    let targets = targets.get();
    for area in [targets.keys[1], targets.copy] {
        assert!(area.width != 0 && area.height != 0);
        crate::ui::handle_mouse(
            &mut app,
            crossterm::event::MouseEvent {
                kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
                column: area.x,
                row: area.y,
                modifiers: crossterm::event::KeyModifiers::NONE,
            },
        );
    }
    let mut copied = false;
    app.copy_requested_secret(|key| {
        assert!(key == view.as_str());
        copied = true;
        "copied"
    });
    assert!(copied && app.pending_copy.is_none());
    app.copy_requested_secret(|_| panic!("copy must only run once"));
    app.handle_input(Input::from(Command::Back));
    assert!(matches!(&app.modal, Some(Modal::PickPrivateKey { selected, .. }) if *selected == exportable_accounts(&wallet).count()));
    for code in [Command::Back, Command::Back, Command::Character('a'), Command::Down, Command::Down, Command::Submit, Command::Down, Command::Character('/')] {
        app.handle_input(Input::from(code));
    }
    app.handle_paste("xmr");
    app.handle_input(Input::from(Command::Submit));
    assert_eq!(app.onboarding.as_ref().unwrap().key_network, Chain::Monero);
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let form = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(form.contains("Private spend key") && form.contains("Private view key") && form.contains("Restore block height"));
    app.handle_paste(&spend);
    app.handle_input(Input::from(Command::Submit));
    app.handle_paste(&view);
    app.handle_input(Input::from(Command::Submit));
    assert_eq!(app.onboarding.as_ref().unwrap().key_field, ImportKeyField::Height);
    app.handle_paste("invalid");
    assert!(app.onboarding.as_ref().unwrap().restore_height.is_empty());
    app.handle_paste("321");
    app.handle_input(Input::from(Command::Submit));
    assert!(app.onboarding.is_none());
    let imported = app.portfolio.active_wallet.as_ref().unwrap();
    assert_eq!(imported.id, WalletId::PrivateKey(Chain::Monero, address.clone()));
    assert_eq!(app.active_monero_wallet().unwrap().scan.next_height().unwrap(), 321);
    assert_eq!(app.wallet_service.monero_account(imported).unwrap().0, address);
    let reopened = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
    let service = WalletService::new(reopened.clone()).unwrap();
    let restored = reopened.current_wallet().unwrap();
    assert_eq!(restored.id, imported.id);
    assert!(service.monero_account(&restored).is_err());
    service.unlock(Zeroizing::new(password.into())).unwrap();
    assert_eq!(service.monero_account(&restored).unwrap().0, address);
    assert!(service.export_monero_keys(&restored, &address, Zeroizing::new("incorrect".into())).is_err());
    let exported = service.export_monero_keys(&restored, &address, Zeroizing::new(password.into())).unwrap();
    assert!(exported.secret.split_once(':') == Some((spend.as_str(), view.as_str())));
    assert!(service.import_wallet("duplicate".into(), WalletImportKind::Monero { spend, view, height: 0 }, None).is_err());
    assert_eq!(reopened.monero_wallet(&restored.id).unwrap().scan.next_height().unwrap(), 321);
    let pending = SignedMoneroTransfer {
        hash: [17; 32],
        hex: "signed-transaction-fixture".into(),
    };
    reopened.save_pending_monero_transfer(&wallet.id, pending.clone()).unwrap();
    assert_eq!(reopened.pending_monero_hash(&restored.id), Some(pending.hash));
    assert!(reopened.save_pending_monero_transfer(&restored.id, pending).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_cardano_export_and_paste_both_extended_keys() {
    let (mut app, dir) = test_app("cardano_key_import");
    let password = "wallet-test-phrase";
    let source = app
        .wallet_service
        .import_wallet(
            "Cardano".into(),
            WalletImportKind::SinglePhrase {
                contract: None,
                path: String::new(),
                words: app.wallet_service.generate_mnemonic(12).unwrap(),
                chain: Chain::Cardano,
                bip39_passphrase: Zeroizing::default(),
            },
            Some(Zeroizing::new(password.into())),
        )
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    app.tab = Tab::Wallets;
    for code in [Command::Character('e'), Command::Down, Command::Submit] {
        app.handle_input(Input::from(code));
    }
    app.handle_paste(password);
    app.handle_input(Input::from(Command::Submit));
    let Some(Modal::ExportSecretReveal { secret, .. }) = &app.modal else {
        panic!("expected Cardano extended keys");
    };
    assert!(secret.starts_with("addr_xsk1") && secret.contains(":stake_xsk1"));
    let secret = secret.clone();
    let (payment, stake) = secret.split_once(':').unwrap();
    app.handle_input(Input::from(Command::Character('j')));
    assert!(matches!(&app.modal, Some(Modal::ExportSecretReveal { kind, selected: 1, .. }) if kind.keys(&secret)[1].1 == stake));
    app.handle_input(Input::from(Command::Character('k')));
    app.handle_input(Input::from(Command::Character('y')));
    app.copy_requested_secret(|key| {
        assert!(key == payment);
        "copied"
    });
    assert!(matches!(
        &app.modal,
        Some(Modal::ExportSecretReveal {
            copy_status: SecretCopy::Status("copied"),
            ..
        })
    ));
    for code in [Command::Submit, Command::Character('a'), Command::Down, Command::Down, Command::Submit, Command::Down, Command::Character('/')] {
        app.handle_input(Input::from(code));
    }
    app.handle_paste("cardano");
    app.handle_input(Input::from(Command::Submit));
    app.handle_paste(payment);
    app.handle_input(Input::from(Command::Submit));
    assert_eq!(app.onboarding.as_ref().unwrap().key_field, ImportKeyField::SecondKey);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let form = Zeroizing::new(terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>());
    assert!(form.contains("Payment private key") && form.contains("Stake private key") && !form.contains(&payment[..20]));
    app.handle_paste(stake);
    app.handle_input(Input::from(Command::Submit));
    assert!(app.onboarding.is_none());
    let imported = app.portfolio.active_wallet.as_ref().unwrap();
    assert_eq!(imported.wallet_type, WalletType::PrivateKey);
    assert_eq!(imported.accounts, source.accounts);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn wallet_actions_sign_verify_and_export_selected_account() {
    let (mut app, dir) = test_app("wallet_message_actions");
    let password = "wallet-test-phrase";
    let mnemonic = app.wallet_service.generate_mnemonic(12).unwrap();
    let wallet = app
        .wallet_service
        .create_wallet("Message test".into(), mnemonic.clone(), Zeroizing::new("test-bip39-passphrase".into()), Some(Zeroizing::new(password.into())))
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    app.tab = Tab::Wallets;

    app.handle_input(Input::from(Command::Character('e')));
    assert!(matches!(app.modal, Some(Modal::WalletExport { .. })));
    app.handle_input(Input::from(Command::Character('h')));
    assert!(app.modal.is_none());
    app.handle_input(Input::from(Command::Character('e')));
    app.handle_input(Input::from(Command::Character('l')));
    assert!(matches!(app.modal, Some(Modal::ExportSecretPrompt { kind: WalletSecret::SeedPhrase, .. })));
    app.handle_paste(password);
    app.handle_input(Input::from(Command::Submit));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    let mut render = |app: &mut App| {
        terminal.draw(|frame| crate::ui::render(frame, app)).unwrap();
        Zeroizing::new(terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>())
    };
    let masked = render(&mut app);
    assert!(masked.contains("[s] Show") && masked.matches("********").count() == 13);
    assert!(!masked.contains("test-bip39-passphrase"));
    let row = |label: &str| masked[..masked.find(label).unwrap()].chars().count() / 80;
    assert_eq!(row(" 1. ********"), row(" 4. ********"));
    assert_eq!(row(" 5. ********"), row(" 1. ********") + 1);
    let check_copy = |value: &str| {
        assert!(value.split(' ').eq(mnemonic.iter().map(String::as_str)));
        "copied"
    };
    app.copy_requested_secret(|_| panic!("opening export must not copy"));
    app.handle_input(Input::from(Command::Character('y')));
    app.copy_requested_secret(check_copy);
    let Some(Modal::ExportSecretReveal {
        targets,
        copy_status: SecretCopy::Status("copied"),
        ..
    }) = &app.modal
    else {
        panic!("expected masked copy");
    };
    let targets = targets.get();
    let click = |app: &mut App, area: HitTarget| {
        assert!(area.width != 0 && area.height != 0);
        crate::ui::handle_mouse(
            app,
            crossterm::event::MouseEvent {
                kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
                column: area.x,
                row: area.y,
                modifiers: crossterm::event::KeyModifiers::NONE,
            },
        );
    };
    click(&mut app, targets.visibility);
    let shown = render(&mut app);
    assert!(shown.contains("[s] Hide") && shown.contains("test-bip39-passphrase"));
    for (index, word) in mnemonic.iter().enumerate() {
        let label = format!("{:>2}. ", index + 1);
        assert!(shown.split_once(&label).is_some_and(|(_, rest)| rest.starts_with(word)));
    }
    drop(shown);
    app.copy_requested_secret(|_| panic!("show must not copy"));
    click(&mut app, targets.copy);
    app.copy_requested_secret(check_copy);
    app.handle_input(Input::from(Command::Character('s')));
    let hidden = render(&mut app);
    assert!(hidden.matches("********").count() == 13 && !hidden.contains("test-bip39-passphrase"));
    assert!(matches!(
        &app.modal,
        Some(Modal::ExportSecretReveal {
            copy_status: SecretCopy::Status("copied"),
            ..
        })
    ));
    app.copy_requested_secret(|_| panic!("copy must only run once"));
    app.handle_input(Input::from(Command::Back));

    app.handle_input(Input::from(Command::Character('e')));
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Character('l')));
    assert!(matches!(app.modal, Some(Modal::PickPrivateKey { .. })));
    for back in [Command::Character('h'), Command::Back] {
        app.handle_input(Input::from(back));
        assert!(matches!(&app.modal, Some(Modal::WalletExport { wallet: selected_wallet, selected: 1 }) if selected_wallet.id == wallet.id));
        app.handle_input(Input::from(Command::Character('l')));
        assert!(matches!(app.modal, Some(Modal::PickPrivateKey { .. })));
    }
    let selected = exportable_accounts(&wallet).position(|account| account.chain == Chain::Solana).unwrap();
    for _ in 0..selected {
        app.handle_input(Input::from(Command::Down));
    }
    app.handle_input(Input::from(Command::Character('l')));
    app.handle_paste("discard this password");
    app.handle_input(Input::from(Command::Back));
    assert!(matches!(&app.modal, Some(Modal::PickPrivateKey { wallet: selected_wallet, selected: index }) if selected_wallet.id == wallet.id && *index == selected));
    app.handle_input(Input::from(Command::Character('l')));
    assert!(matches!(&app.modal, Some(Modal::ExportSecretPrompt { passphrase, .. }) if passphrase.is_empty()));
    app.handle_paste("wrong password");
    app.handle_input(Input::from(Command::Submit));
    assert!(matches!(app.modal, Some(Modal::ExportSecretPrompt { error: Some(_), .. })));
    for character in password.chars() {
        app.handle_input(Input::from(Command::Character(character)));
    }
    app.handle_input(Input::from(Command::Submit));
    let Some(Modal::ExportSecretReveal {
        kind: WalletSecret::PrivateKey(account),
        secret,
        bip39_passphrase: None,
        ..
    }) = &app.modal
    else {
        panic!("expected the selected account's private key");
    };
    assert_eq!(account.chain, Chain::Solana);
    let derived = gem_derivation::derive_account_from_private_key_value(secret, account.chain).unwrap();
    assert_eq!(derived.address, account.address);
    let key = secret.clone();
    app.handle_input(Input::from(Command::Character('y')));
    app.copy_requested_secret(|value| {
        assert!(value == key.as_str());
        "copied"
    });
    assert!(matches!(
        &app.modal,
        Some(Modal::ExportSecretReveal {
            copy_status: SecretCopy::Status("copied"),
            ..
        })
    ));
    assert!(app.pending_copy.is_none());
    app.handle_input(Input::from(Command::Character('h')));
    assert!(matches!(&app.modal, Some(Modal::PickPrivateKey { selected: index, .. }) if *index == selected));
    app.handle_input(Input::from(Command::Back));
    app.handle_input(Input::from(Command::Back));

    let message = "hl  two lines\r\nwith trailing spaces  \n";
    app.handle_input(Input::from(Command::Character('e')));
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Character('l')));
    assert!(matches!(app.modal, Some(Modal::PickMessageChain { action: MessageAction::Sign, .. })));
    app.handle_input(Input::from(Command::Character('l')));
    app.handle_input(Input::from(Command::Character('h')));
    app.handle_input(Input::from(Command::Character('l')));
    app.handle_paste(&message[2..]);
    let editor = render(&mut app);
    assert!(editor.contains("Sign Message") && editor.contains("hl  two lines") && editor.contains("with trailing spaces"));
    app.handle_input(Input::from(Command::NextField));
    assert!(matches!(&app.modal, Some(Modal::SignMessage { field: MessageField::Submit, .. })));
    app.handle_input(Input::from(Command::NextField));
    assert!(matches!(&app.modal, Some(Modal::SignMessage { field: MessageField::Message, .. })));
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Character('l')));
    assert!(matches!(&app.modal, Some(Modal::ReviewMessage { message: reviewed, .. }) if reviewed == message));
    app.handle_input(Input::from(Command::Character('h')));
    assert!(matches!(&app.modal, Some(Modal::SignMessage { message: draft, .. }) if draft == message));
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Character('l')));
    app.handle_input(Input::from(Command::Character('l')));
    assert!(matches!(&app.modal, Some(Modal::ReviewMessage { .. })));
    app.handle_input(Command::Submit.into());
    let Some(Modal::MessageSignature { account, signature }) = &app.modal else {
        panic!("expected a signature");
    };
    let (address, signature) = (account.address.clone(), signature.clone());
    app.handle_input(Input::from(Command::Character('h')));

    app.lock_wallet();
    app.handle_input(Input::from(Command::Back));
    assert!(!app.wallet_service.is_unlocked());
    app.handle_input(Input::from(Command::Character('e')));
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Character('j')));
    app.handle_input(Input::from(Command::Character('l')));
    assert!(matches!(app.modal, Some(Modal::PickMessageChain { action: MessageAction::Verify, .. })));
    let index = MessageFormat::verification_chains().position(|(chain, _)| chain == signing_accounts(&wallet).next().unwrap().chain).unwrap();
    for _ in 0..index {
        app.handle_input(Input::from(Command::Down));
    }
    app.handle_input(Input::from(Command::Character('l')));
    app.handle_paste(&address);
    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Character('h')));
    app.handle_input(Input::from(Command::Character('l')));
    app.handle_paste(&message[2..]);
    app.handle_input(Input::from(Command::Down));
    app.handle_paste(&signature);
    for field in [MessageField::Submit, MessageField::Address] {
        app.handle_input(Command::NextField.into());
        assert!(matches!(&app.modal, Some(Modal::VerifyMessage { form, .. }) if form.field == field && form.result.is_none()));
    }
    app.handle_input(Command::PreviousField.into());
    app.handle_input(Input::from(Command::Character('l')));
    assert!(matches!(&app.modal, Some(Modal::VerifyMessage { form, .. }) if form.result == Some(Ok(true))));
    let verified = render(&mut app);
    assert!(verified.contains("Signer address") && verified.contains("Signature matches the message and signer"));
    assert!(verified.contains(&signature[signature.len() - 12..]));
    assert!(!app.wallet_service.is_unlocked());
    app.handle_input(Input::from(Command::Character('h')));
    assert!(matches!(app.modal, Some(Modal::PickMessageChain { action: MessageAction::Verify, .. })));
    app.handle_input(Input::from(Command::Character('h')));
    assert!(matches!(app.modal, Some(Modal::WalletExport { selected: 3, .. })));
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_monero_checkpoint_persists_and_lock_rejects_late_scan() {
    let (mut app, dir) = test_app("monero_checkpoint");
    let words = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about".split_whitespace().map(str::to_owned).collect();
    let wallet = app
        .wallet_service
        .create_wallet("Monero test".into(), Zeroizing::new(words), Zeroizing::new(String::new()), Some(Zeroizing::new("test-password".into())))
        .unwrap();
    app.wallet_service.unlock(Zeroizing::new("test-password".into())).unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    assert!(app.store.monero_wallet(&wallet.id).is_none());
    app.handle_input(Input::new(Command::Character('a'), Modifiers::NONE));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 48)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(rendered.find("[x]").unwrap() < rendered.find("[ ] Monero (monero)").unwrap());
    let chains = app.manage_chains_list("");
    assert_eq!(chains[chains.iter().position(|chain| *chain == Chain::Monero).unwrap() - 1], Chain::Zcash);
    app.handle_input(Input::new(Command::Character('/'), Modifiers::NONE));
    app.handle_paste("xmr");
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert!(matches!(app.modal, Some(Modal::Monero { checking: true, .. })));
    assert!(testkit::abort_scan(&mut app));
    app.handle_background(BackgroundEvent::MoneroNodeChecked {
        request: testkit::scan_request(&app),
        result: Ok(102),
    });
    app.handle_paste("100");
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert!(testkit::abort_scan(&mut app));
    let (address, _scanner) = app.wallet_service.monero_account(&wallet).unwrap();
    app.handle_background(BackgroundEvent::MoneroPrepared {
        wallet_id: wallet.id.clone(),
        request: testkit::scan_request(&app),
        result: Ok(wallet_session::storage::MoneroWalletState {
            address: address.clone(),
            scan: gem_monero::ScanState::new(100),
            disabled: false,
        }),
    });
    assert!(app.modal.is_none());
    assert!(app.monero_enabled());
    assert!(testkit::scan_running(&app));
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let pending = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(pending.contains("XMR (Monero)"));
    assert!(pending.contains("Syncing"));
    assert!(!pending.contains("0 XMR"));
    app.spinner_tick += 1;
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let animated = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert_ne!(pending, animated);
    let mut scan = gem_monero::ScanState::new(100);
    scan.apply_block(gem_monero::ScannedBlock {
        height: 100,
        hash: [1; 32],
        previous_hash: [0; 32],
        received: vec![],
        spent: vec![],
    })
    .unwrap();

    let mut saved_scan = serde_json::to_value(&scan).unwrap();
    saved_scan["outputs"] = serde_json::json!([{
        "height": 100,
        "transaction": ([3u8; 32]),
        "key_image": ([4u8; 32]),
        "amount": 1_000_000_000_000u64,
        "unlock": "Standard",
        "spent": null
    }]);
    scan = serde_json::from_value(saved_scan).unwrap();
    let request = testkit::scan_request(&app);
    app.handle_background(BackgroundEvent::MoneroScanned {
        wallet_id: wallet.id.clone(),
        request,
        result: Ok((
            Some(wallet_session::storage::MoneroWalletState {
                address: address.clone(),
                scan: scan.clone(),
                disabled: false,
            }),
            102,
        )),
    });
    let reopened = LocalStore::open(Some(dir.clone())).unwrap();
    let saved = reopened.monero_wallet(&wallet.id).unwrap();
    assert_eq!(saved.address, address);
    assert_eq!(saved.scan.next_height().unwrap(), 101);

    app.handle_background(BackgroundEvent::MoneroScanned {
        wallet_id: wallet.id.clone(),
        request,
        result: Ok((None, 101)),
    });
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let synchronized = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(synchronized.contains("✓ XMR (Monero)"));
    assert!(!synchronized.contains("Syncing"));
    assert_eq!(app.portfolio.asset_price_status(&Chain::Monero.as_asset_id()), FetchStatus::Pending);
    app.store
        .save_balances(
            &wallet.id,
            vec![
                AssetBalance::new(Chain::Ethereum.as_asset_id(), 1_000_000_000_000_000_000u64.into()),
                AssetBalance::new(Chain::Solana.as_asset_id(), 1_000_000_000u64.into()),
            ],
        )
        .unwrap();
    app.reload_active_wallet_data();
    app.handle_background(BackgroundEvent::PricesLoaded {
        wallet_id: Some(wallet.id.clone()),
        refresh_id: app.portfolio.price_refresh_id,
        outcome: PriceFetchOutcome {
            prices: [
                (Chain::Monero.as_asset_id().to_string(), Price::new(297.0, 2.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko)),
                (Chain::Ethereum.as_asset_id().to_string(), Price::new(2100.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko)),
                (Chain::Solana.as_asset_id().to_string(), Price::new(90.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko)),
            ]
            .into(),
            errors: HashMap::new(),
        },
    });
    assert_eq!(app.portfolio.asset_price_status(&Chain::Monero.as_asset_id()), FetchStatus::Success);
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<_> = buffer.content.chunks(usize::from(buffer.area.width)).map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>()).collect();
    let monero_row = rows.iter().position(|row| row.contains("XMR (Monero)")).unwrap();
    assert!(rows.iter().position(|row| row.contains("ETH (Ethereum)")).unwrap() < monero_row);
    assert!(monero_row < rows.iter().position(|row| row.contains("SOL (Solana)")).unwrap());
    let row = &rows[monero_row];
    assert!(row.contains("$297"));
    assert!(row.contains("+2.00%"));

    app.handle_input(Input::from(Command::Down));
    app.handle_input(Input::from(Command::Submit));
    assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "XMR".into(), chain_index: 0 });
    assert!(app.modal.is_none());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(rendered.contains("Receive XMR on Monero (monero)"));
    assert!(rendered.contains("Monero  1 XMR ($297.00)"));
    assert!(rendered.contains("[t] History"));
    app.handle_input(Command::Character('t').into());
    for key in ['a', 'f'] {
        app.handle_input(Command::Character(key).into());
        assert!(matches!(app.modal, Some(Modal::MoneroHistory { .. })));
    }
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let history = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(history.contains("Block 100   Net change: +1 XMR"));
    assert!(history.contains(&"03".repeat(32)) && !history.contains(&"04".repeat(32)));
    assert!(!history.contains("[f] Fetch") && !history.contains("[a] Add hash"));

    let mut updated = serde_json::to_value(&saved.scan).unwrap();
    updated["outputs"][0]["spent"] = serde_json::json!({"height": 101, "transaction": ([5u8; 32])});
    updated["outputs"].as_array_mut().unwrap().push(serde_json::json!({
        "height": 101,
        "transaction": ([5u8; 32]),
        "key_image": ([6u8; 32]),
        "amount": 250_000_000_000u64,
        "unlock": "Standard",
        "spent": null
    }));
    updated["blocks"].as_array_mut().unwrap().push(serde_json::json!({"height": 101, "hash": ([7u8; 32])}));
    let mut progress = saved.clone();
    progress.scan = serde_json::from_value(updated).unwrap();
    app.handle_background(BackgroundEvent::MoneroProgress {
        wallet_id: wallet.id.clone(),
        request,
        state: progress,
        tip: 103,
    });
    assert!(matches!(app.modal, Some(Modal::MoneroHistory { selected: 1, .. })));
    app.handle_input(Command::Up.into());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let outgoing = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(outgoing.contains("Block 101   Net change: -0.75 XMR"));
    assert!(outgoing.contains(&"05".repeat(32)) && outgoing.contains("Local scan · Syncing"));
    app.handle_input(Command::Down.into());
    app.handle_background(BackgroundEvent::MoneroScanned {
        wallet_id: wallet.id.clone(),
        request,
        result: Ok((Some(saved.clone()), 101)),
    });
    assert!(matches!(&app.modal, Some(Modal::MoneroHistory { transfers: Ok(rows), selected: 0, .. }) if rows.len() == 1));
    app.handle_input(Command::Back.into());
    assert!(!rendered.contains("[w] Swap") && !rendered.contains("Explorer:"));
    assert!(rendered.contains("[y] Copy Address  [c] Coin Control  [R] Rescan"));
    for line in crate::qr::render_qr_lines(&address).unwrap() {
        assert!(rendered.contains(&line));
    }
    assert!(rendered.contains("Address, Balance & QR"));
    assert!(rendered.contains("✓ Synced"));
    assert!(rendered.contains("├─ Available : 0 XMR | $0.00"));
    assert!(rendered.contains("╰─ Locked    : 1 XMR | $297.00"));
    assert_eq!(rendered.matches("[s] Send").count(), 1);
    app.monero_tip = Some(103);
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let syncing = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(syncing.contains("Syncing · 2 blocks remaining"));
    assert!(syncing.contains("Balance : - XMR | -"));
    app.monero_tip = Some(101);

    app.portfolio
        .assets
        .push(Asset::new(AssetId::from_token(Chain::Solana, "xmr-mint"), "Test token".into(), "XMR".into(), 9, primitives::AssetType::SPL));
    testkit::select_group(&mut app, "token:XMR");
    app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "XMR".into(), chain_index: 0 };
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let token = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    let solana_address = &wallet.account(Chain::Solana).unwrap().address;
    assert!(token.contains(solana_address));
    assert!(!token.contains(&address) && !token.contains("[R] Rescan"));
    app.handle_input(Command::Character('y').into());
    assert_eq!(app.pending_copy.take(), Some(solana_address.clone()));
    app.handle_input(Input::new(Command::Character('R'), Modifiers::SHIFT));
    assert!(app.modal.is_none());
    app.portfolio.assets.pop();
    testkit::select_group(&mut app, "monero");
    app.handle_input(Command::Character('c').into());
    app.handle_input(Command::Character(' ').into());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let picker = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(picker.contains("[x] Frozen") && picker.contains("1 XMR"));
    assert!(!picker.contains(&"04".repeat(32)));
    app.store.cache_monero_wallet(&wallet.id, saved.clone()).unwrap();
    app.store.save_monero_wallet(&wallet.id, saved.clone()).unwrap();
    let persisted = LocalStore::open(Some(dir.clone())).unwrap().monero_wallet(&wallet.id).unwrap();
    assert_eq!(persisted.scan.balance(0).unwrap().frozen, 1_000_000_000_000);
    app.handle_input(Command::Back.into());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let frozen = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(frozen.contains("Balance      : 1 XMR | $297.00"));
    assert!(frozen.contains("╰─ Frozen    : 1 XMR | $297.00"));
    assert!(!frozen.contains("╰─ Locked"));
    app.portfolio.balances_hidden = true;
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let masked = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(masked.contains("├─ Available : **** XMR | ****") && masked.contains("╰─ Frozen    : **** XMR | ****"));
    app.portfolio.balances_hidden = false;
    app.handle_input(Command::Back.into());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let portfolio = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(portfolio.contains("Frozen: 1"));
    app.handle_input(Command::Character('c').into());
    assert!(matches!(app.modal, Some(Modal::DisplayCurrency { .. })));
    app.handle_input(Command::Back.into());
    app.handle_input(Command::Submit.into());
    app.handle_input(Command::Character('c').into());
    app.handle_input(Command::Submit.into());
    app.handle_input(Command::Back.into());
    assert_eq!(app.active_monero_wallet().unwrap().scan.balance(0).unwrap().frozen, 0);
    assert!(rendered.contains(&address));
    app.handle_input(Input::new(Command::Character('y'), Modifiers::NONE));
    assert_eq!(app.pending_copy.take(), Some(address.clone()));
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "XMR".into(), chain_index: 0 });
    app.handle_input(Input::from(Command::Character('s')));
    assert_eq!(
        app.portfolio_screen,
        PortfolioScreen::Send {
            asset_id: Chain::Monero.as_asset_id(),
            symbol: "XMR".into(),
            return_chain_index: 0
        }
    );
    assert!(app.modal.is_none());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(rendered.contains("Output: [1] [ctrl+a] Add [ctrl+d] Delete"));
    assert!(rendered.contains("XMR (Monero)"));
    assert!(rendered.contains("Remaining :  0 XMR ($0.00)"));
    let xmr = app.selected_send_asset().unwrap().clone();
    assert_eq!(app.format_send_balance(&xmr), "0");
    app.monero_tip = Some(103);
    assert_eq!(app.format_send_balance(&xmr), "-");
    app.monero_tip = Some(101);
    assert!(rendered.contains("[Enter] Review and Prepare"));
    app.handle_paste(&address);
    assert_eq!(app.send.tab().recipient, address);
    app.handle_input(Input::from(Command::Submit));
    assert_eq!(app.send.focused, SendField::Amount);
    app.handle_input(Input::from(Command::Character('m')));
    assert!(app.send.tab().is_max && app.send.tab().amount.is_empty());
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    assert!(!app.send.tab().is_max);
    app.handle_input(Input::from(Command::Submit));
    assert_eq!(app.send.focused, SendField::Submit);
    app.handle_input(Input::from(Command::Submit));
    assert!(app.status_message.as_ref().is_some_and(|(message, error)| *error && message.contains("positive amount")));
    assert!(app.modal.is_none());
    app.handle_input(Input::new(Command::Back, Modifiers::NONE));
    assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "XMR".into(), chain_index: 0 });
    for key in ['H', 'l', 'j', 'k', 'w', 'f', 'A'] {
        app.handle_input(Input::from(Command::Character(key)));
        assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "XMR".into(), chain_index: 0 });
        assert!(app.modal.is_none());
    }
    app.handle_input(Input::new(Command::Character('d'), Modifiers::CONTROL));
    assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "XMR".into(), chain_index: 0 });
    assert!(app.monero_enabled());

    app.handle_input(Input::new(Command::Character('R'), Modifiers::SHIFT));
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let reset_prompt = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(reset_prompt.contains("Restore height or UTC date"));
    assert!(reset_prompt.contains("[Enter] Start rescan"));
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert!(matches!(app.modal, Some(Modal::Monero { error: Some(_), checking: false, .. })));
    app.handle_paste("2025-01-01");
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert!(matches!(app.modal, Some(Modal::Monero { checking: true, .. })));
    let canceled_request = testkit::scan_request(&app);
    app.handle_input(Input::new(Command::Back, Modifiers::NONE));
    let replacement = wallet_session::storage::MoneroWalletState {
        address: address.clone(),
        scan: gem_monero::ScanState::new(50),
        disabled: false,
    };
    app.handle_background(BackgroundEvent::MoneroPrepared {
        wallet_id: wallet.id.clone(),
        request: canceled_request,
        result: Ok(replacement.clone()),
    });
    assert_eq!(app.active_monero_wallet().unwrap().scan.history().unwrap().len(), 1);
    assert_eq!(app.store.monero_wallet(&wallet.id).unwrap().scan.next_height().unwrap(), 101);

    app.handle_input(Input::new(Command::Character('R'), Modifiers::SHIFT));
    app.handle_paste("50");
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert!(testkit::abort_scan(&mut app));
    app.handle_background(BackgroundEvent::MoneroPrepared {
        wallet_id: wallet.id.clone(),
        request: testkit::scan_request(&app),
        result: Ok(replacement),
    });
    assert_eq!(app.portfolio_screen, PortfolioScreen::AssetReceive { symbol: "XMR".into(), chain_index: 0 });
    assert!(app.modal.is_none());
    assert!(app.active_monero_wallet().unwrap().scan.history().unwrap().is_empty());
    app.handle_input(Command::Character('t').into());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let empty = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(empty.contains("No transactions in scanned blocks"));
    app.handle_input(Command::Back.into());
    assert!(app.monero_tip.is_none());
    let reset = LocalStore::open(Some(dir.clone())).unwrap().monero_wallet(&wallet.id).unwrap();
    assert_eq!(reset.scan.next_height().unwrap(), 50);
    assert_eq!(reset.address, address);
    app.on_tick();
    assert!(testkit::scan_running(&app));

    app.handle_input(Command::Character('t').into());
    assert!(matches!(app.modal, Some(Modal::MoneroHistory { .. })));
    app.handle_input(Command::Character('L').into());
    assert!(matches!(app.modal, Some(Modal::Unlock { .. })));
    assert!(!testkit::scan_running(&app));
    scan.apply_block(gem_monero::ScannedBlock {
        height: 101,
        hash: [2; 32],
        previous_hash: [1; 32],
        received: vec![],
        spent: vec![],
    })
    .unwrap();
    app.handle_background(BackgroundEvent::MoneroScanned {
        wallet_id: wallet.id.clone(),
        request,
        result: Ok((Some(wallet_session::storage::MoneroWalletState { address, scan, disabled: false }), 102)),
    });
    assert_eq!(app.store.monero_wallet(&wallet.id).unwrap().scan.next_height().unwrap(), 50);
    let signed = SignedMoneroTransfer {
        hash: [17; 32],
        hex: "signed-transaction-fixture".into(),
    };
    app.store.save_pending_monero_transfer(&wallet.id, signed.clone()).unwrap();
    assert!(app.store.save_pending_monero_transfer(&wallet.id, signed.clone()).is_err());
    let stored = LocalStore::open(Some(dir.clone())).unwrap().pending_monero_transfer(&wallet.id).unwrap();
    assert_eq!(stored.hash, signed.hash);
    assert_eq!(stored.hex, signed.hex);
    app.store.delete_wallet(&wallet.id).unwrap();
    assert!(LocalStore::open(Some(dir.clone())).unwrap().monero_wallet(&wallet.id).is_none());
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_monero_progress_caches_and_flushes_on_lock_and_node_updates() {
    let (mut app, dir) = test_app("monero_progress");
    let words = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about".split_whitespace().map(str::to_owned).collect();
    let wallet = app
        .wallet_service
        .create_wallet("Monero progress".into(), Zeroizing::new(words), Zeroizing::new(String::new()), Some(Zeroizing::new("test-password".into())))
        .unwrap();
    app.wallet_service.unlock(Zeroizing::new("test-password".into())).unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();

    let (address, _scanner) = app.wallet_service.monero_account(&wallet).unwrap();
    let mut scan = gem_monero::ScanState::new(100);
    app.store
        .save_monero_wallet(
            &wallet.id,
            wallet_session::storage::MoneroWalletState {
                address: address.clone(),
                scan: scan.clone(),
                disabled: false,
            },
        )
        .unwrap();

    let request = testkit::scan_request(&app);
    scan.apply_block(gem_monero::ScannedBlock {
        height: 100,
        hash: [1; 32],
        previous_hash: [0; 32],
        received: vec![],
        spent: vec![],
    })
    .unwrap();

    app.handle_background(BackgroundEvent::MoneroProgress {
        wallet_id: wallet.id.clone(),
        request,
        state: wallet_session::storage::MoneroWalletState {
            address: address.clone(),
            scan: scan.clone(),
            disabled: false,
        },
        tip: 150,
    });

    assert_eq!(app.store.monero_wallet(&wallet.id).unwrap().scan.next_height().unwrap(), 101);
    assert_eq!(LocalStore::open(Some(dir.clone())).unwrap().monero_wallet(&wallet.id).unwrap().scan.next_height().unwrap(), 100);

    app.tab = Tab::Nodes;
    let overview = |chain| NodeOverview {
        chain,
        active_url: format!("https://{chain}.example"),
        available_nodes: Vec::new(),
        active_explorer: String::new(),
        available_explorers: Vec::new(),
    };
    app.handle_background(BackgroundEvent::NodesLoaded(vec![overview(Chain::Zcash), overview(Chain::Ethereum)]));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 48)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    let ethereum_row = rendered.find("Ethereum (ethereum)").unwrap();
    let monero_row = rendered.find("Monero (monero)").unwrap();
    let zcash_row = rendered.find("Zcash (zcash)").unwrap();
    assert!(ethereum_row < monero_row && monero_row < zcash_row);
    assert_eq!(app.selected_node_overview().map(|node| node.chain), Some(Chain::Ethereum));
    app.handle_input(Input::from(Command::Down));
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(rendered.contains(DEFAULT_MONERO_NODE_URL));
    app.handle_input(Input::from(Command::Down));
    assert_eq!(app.selected_node_overview().map(|node| node.chain), Some(Chain::Zcash));

    app.handle_input(Input::new(Command::Character('/'), Modifiers::NONE));
    for ch in "xmr".chars() {
        app.handle_input(Input::from(Command::Character(ch)));
    }
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(rendered.contains(DEFAULT_MONERO_NODE_URL));
    assert!(rendered.contains(MONERO_EXPLORER_URL));
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    app.handle_input(Input::new(Command::Character('a'), Modifiers::NONE));
    let Some(Modal::MoneroNode { setup_wallet_id: None, url, .. }) = &mut app.modal else {
        panic!("expected the Monero RPC editor");
    };
    *url = "http://127.0.0.1:18081".into();
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert_eq!(app.monero_node_url(), "http://127.0.0.1:18081");
    let endpoint = app.selected_node_overview().unwrap();
    assert_eq!(endpoint.available_nodes[0].url, app.monero_node_url());
    app.handle_background(BackgroundEvent::NodesChecked {
        chain: Chain::Monero,
        results: vec![(app.monero_node_url(), Ok(NodeCheckSummary { latest_block: Some(150), latency_ms: 18 }))],
    });
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(rendered.contains("http://127.0.0.1:18081 [block #150, 18ms]"));
    testkit::abort_scan(&mut app);
    assert_eq!(LocalStore::open(Some(dir.clone())).unwrap().monero_wallet(&wallet.id).unwrap().scan.next_height().unwrap(), 101);

    testkit::toggle_monero(&mut app, wallet.clone());
    app.node_filter.clear();
    assert!(matches!(app.filtered_nodes().last(), Some(Chain::Monero)));

    let _ = fs::remove_dir_all(dir);
}

#[cfg(windows)]
#[tokio::test]
async fn unlock_without_saving_when_credential_is_too_large() {
    use ratatui::{Terminal, backend::TestBackend};
    use windows_sys::Win32::Security::Credentials::CRED_MAX_CREDENTIAL_BLOB_SIZE;

    let (mut app, dir) = test_app("local_unlock");
    let password = Zeroizing::new("a".repeat(CRED_MAX_CREDENTIAL_BLOB_SIZE as usize));
    app.wallet_service
        .create_wallet("Test".into(), app.wallet_service.generate_mnemonic(12).unwrap(), Zeroizing::default(), Some(password.clone()))
        .unwrap();
    app.onboarding = None;
    app.lock_wallet();
    app.handle_paste("wrong");
    for code in [Command::Down, Command::Character(' '), Command::Submit] {
        app.handle_input(Input::from(code));
    }
    assert!(!app.wallet_service.is_unlocked());
    app.handle_paste(&password);
    app.handle_input(Input::from(Command::Submit));
    assert!(app.wallet_service.is_unlocked());
    app.set_status("Balances refreshed", false);
    app.handle_input(Input::from(Command::Down));
    assert!(matches!(app.modal, Some(Modal::UnlockSaveWarning { .. })));
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let screen: String = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect();
    assert!(screen.contains("Remember me unavailable"));
    assert!(screen.contains("Unlocked for this session only."));
    assert!(screen.contains("[Enter/Esc] Continue"));
    app.handle_input(Input::from(Command::Submit));
    assert!(app.modal.is_none());
    assert!(app.wallet_service.is_unlocked());
    assert!(!WalletService::new(app.store.clone()).unwrap().is_unlocked());
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_create_singlechain_from_unlocked_wallet() {
    use ratatui::{Terminal, backend::TestBackend};

    let (mut app, dir) = test_app("add_single");
    let password = Zeroizing::new("test-password".to_string());
    let original = app
        .wallet_service
        .create_wallet("Main".into(), app.wallet_service.generate_mnemonic(12).unwrap(), Zeroizing::default(), Some(password.clone()))
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    app.tab = Tab::Wallets;
    for code in [Command::Character('a'), Command::Submit, Command::Right, Command::Down, Command::Character('/')] {
        app.handle_input(Input::from(code));
    }
    app.handle_paste("algo");
    let enter = Input::from(Command::Submit);
    app.handle_input(enter);
    app.handle_input(Input::from(Command::Right));
    app.handle_input(enter);
    let state = app.onboarding.as_mut().unwrap();
    assert_eq!(state.phrase_type, PhraseType::AlgorandNative);
    assert_eq!(state.generated_words.as_ref().unwrap().len(), 25);
    state.generated_words = Some(Zeroizing::new(vec!["placeholder".into(); 25]));
    let mut terminal = Terminal::new(TestBackend::new(40, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let backup = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(backup.contains("25. placeholder") && backup.contains("Backup complete"));
    app.handle_input(Input::from(Command::Back));
    assert!(app.onboarding.as_ref().unwrap().generated_words.is_none());
    assert_eq!(app.store.wallets().len(), 1);
    app.handle_input(enter);
    app.handle_input(enter);
    verify_backup(&mut app);
    assert!(app.onboarding.is_none());
    assert_eq!(app.store.wallets().len(), 2);
    let created = app.portfolio.active_wallet.as_ref().unwrap();
    assert_eq!(created.id.chain(), Some(Chain::Algorand));
    let first = app.wallet_service.export_secret(&original, password.clone()).unwrap();
    let second = app.wallet_service.export_secret(created, password).unwrap();
    assert!(first.secret != second.secret);
    assert_eq!(second.secret.split_whitespace().count(), 25);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn test_create_singlechain_phrase_and_restore() {
    use ratatui::{Terminal, backend::TestBackend};

    for (chain, query, kind, count) in [
        (Chain::Bitcoin, "btc", PhraseType::Bip39, 15),
        (Chain::Monero, "xmr", PhraseType::Bip39, 15),
        (Chain::Algorand, "algo", PhraseType::AlgorandNative, 25),
        (Chain::Ton, "ton", PhraseType::TonNative, 24),
        (Chain::Monero, "xmr", PhraseType::Polyseed, 16),
        (Chain::Monero, "xmr", PhraseType::MoneroLegacy, 25),
    ] {
        let (mut app, dir) = test_app("create_single");
        let enter = Input::from(Command::Submit);
        for code in [Command::Submit, Command::Right, Command::Down, Command::Character('/')] {
            app.handle_input(code.into());
        }
        app.handle_paste(query);
        app.handle_input(enter);
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mode, OnboardingMode::CreateWallet);
        assert_eq!(state.mnemonic_network, chain);
        for _ in 0..state.phrase_types().iter().position(|item| *item == kind).unwrap() {
            app.handle_input(Input::from(Command::Right));
        }
        if kind == PhraseType::Bip39 {
            if app.onboarding.as_ref().unwrap().mnemonic_field == ImportMnemonicField::PhraseType {
                app.handle_input(Command::Down.into());
            }
            app.handle_input(Command::Right.into());
        }
        if chain == Chain::Monero {
            app.handle_input(Command::Down.into());
            app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
            app.handle_paste("321");
        }
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let form = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(form.contains("Create Wallet") && form.contains("Singlechain") && form.contains(kind.label()));
        assert_eq!(app.onboarding.as_ref().unwrap().active_word_count(), count);
        app.handle_input(enter);
        while app.onboarding.as_ref().unwrap().ton_generation.is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            app.on_tick();
        }
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mode, OnboardingMode::CreateShowPhrase);
        let words = state.generated_words.as_ref().unwrap();
        assert_eq!(words.len(), count);
        let phrase = Zeroizing::new(words.join(" "));
        assert!(!app.store.has_wallets());
        app.handle_input(enter);
        verify_backup(&mut app);
        if kind == PhraseType::Bip39 {
            assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::CreateConfirmPassphrase);
            app.handle_paste("test-only");
            app.handle_input(enter);
        }
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::LockPassword(PendingOnboardingAction::CreateWallet));
        let password = Zeroizing::new("test-password".to_string());
        app.handle_paste(&password);
        app.handle_input(enter);
        app.handle_paste(&password);
        app.handle_input(enter);
        assert!(app.onboarding.is_none());
        let wallet = app.portfolio.active_wallet.as_ref().unwrap();
        assert_eq!(wallet.source, WalletSource::Create);
        assert_eq!(wallet.wallet_type, WalletType::Single);
        assert_eq!(wallet.id.chain(), Some(chain));
        if chain == Chain::Monero {
            assert_eq!(app.store.monero_wallet(&wallet.id).unwrap().scan.next_height().unwrap(), 321);
        } else {
            assert_eq!(wallet.accounts.len(), 1);
            assert_eq!(wallet.accounts[0].chain, chain);
        }
        let saved = WalletService::new(Arc::new(LocalStore::open(Some(dir.clone())).unwrap())).unwrap();
        let exported = saved.export_secret(wallet, password.clone()).unwrap();
        assert!(exported.secret == phrase);
        let mut restore = OnboardingState::default();
        testkit::select_phrase(&mut restore, chain, kind);
        restore.paste_into_grid(&exported.secret);
        restore.bip39_passphrase = exported.bip39_passphrase.unwrap_or_default();
        restore.restore_height = "321".into();
        let (other, other_dir) = test_app("restore_single");
        let restored = other.wallet_service.import_wallet(String::new(), testkit::mnemonic_import(&restore), Some(password)).unwrap();
        assert_eq!(restored.id, wallet.id);
        assert_eq!(restored.accounts, wallet.accounts);
        fs::remove_dir_all(other_dir).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}

#[tokio::test]
async fn test_portfolio_groups_native_assets_before_contract_tokens() {
    let (mut app, dir) = test_app("native_before_tokens");
    let words = app.wallet_service.generate_mnemonic(12).unwrap();
    let wallet = app
        .wallet_service
        .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("secret123".to_string())))
        .unwrap();
    app.onboarding = None;

    let sol_token = Asset::new(primitives::AssetId::from_token(Chain::Solana, "wrapped-sol-mint"), "Wrapped SOL".to_string(), "SOL".to_string(), 0, primitives::AssetType::SPL);
    let bonk = Asset::new(primitives::AssetId::from_token(Chain::Solana, "bonk-mint"), "Bonk".to_string(), "BONK".to_string(), 0, primitives::AssetType::SPL);
    app.store.add_asset(&wallet.id, sol_token.clone()).unwrap();
    app.store.add_asset(&wallet.id, bonk.clone()).unwrap();

    app.store
        .save_balances(
            &wallet.id,
            vec![
                AssetBalance::new(Chain::Solana.as_asset_id(), 10u32.into()),
                AssetBalance::new(Chain::Ethereum.as_asset_id(), 1u32.into()),
                AssetBalance::new(Chain::Bitcoin.as_asset_id(), 0u32.into()),
                AssetBalance::new(sol_token.id.clone(), 1u32.into()),
                AssetBalance::new(bonk.id.clone(), 1u32.into()),
            ],
        )
        .unwrap();
    let mut prices = HashMap::new();
    prices.insert(Chain::Solana.as_asset_id().to_string(), Price::new(100.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
    prices.insert(Chain::Ethereum.as_asset_id().to_string(), Price::new(2000.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
    prices.insert(Chain::Bitcoin.as_asset_id().to_string(), Price::new(90000.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
    prices.insert(sol_token.id.to_string(), Price::new(10_000.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
    prices.insert(bonk.id.to_string(), Price::new(5000.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
    app.store.save_prices(prices).unwrap();
    app.reload_active_wallet_data();

    let groups = app.filtered_portfolio_groups();
    let first_token_group = groups.iter().position(|group| group.holdings.iter().all(|holding| holding.asset.id.is_token())).unwrap();

    assert!(groups[..first_token_group].iter().all(|group| group.holdings.iter().all(|holding| holding.asset.id.is_native())));
    assert!(groups[first_token_group..].iter().all(|group| group.holdings.iter().all(|holding| holding.asset.id.is_token())));
    assert_eq!(groups.iter().filter(|group| group.symbol == "SOL").count(), 2);
    assert_eq!(groups[0].symbol, "SOL");
    assert_eq!(groups[1].symbol, "ETH");
    assert_eq!(groups[2].symbol, "BTC");
    assert_eq!(groups[first_token_group].symbol, "SOL");
    assert_eq!(groups[first_token_group + 1].symbol, "BONK");

    app.portfolio_filter = "SOL".into();
    let groups = app.filtered_portfolio_groups();
    app.portfolio_selected = groups.iter().position(|group| group.pin_key == "token:SOL").unwrap();
    app.tab = Tab::Portfolio;
    let toggle = Input::new(Command::Character('p'), Modifiers::NONE);
    app.handle_input(toggle);
    assert_eq!(app.filtered_portfolio_groups()[app.portfolio_selected].pin_key, "token:SOL");
    app.portfolio_filter.clear();
    let groups = app.filtered_portfolio_groups();
    assert_eq!(groups[first_token_group].pin_key, "token:SOL");
    assert!(groups[..first_token_group].iter().all(PortfolioGroup::is_native));
    app.portfolio_selected = first_token_group;
    assert_eq!(groups.iter().filter(|group| group.pinned).count(), 1);
    let reopened = LocalStore::open(Some(dir.clone())).unwrap();
    assert!(reopened.portfolio_pins(&wallet.id).contains("token:SOL"));
    assert!(reopened.portfolio_pins(&WalletId::Multicoin("other".into())).is_empty());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 32)).unwrap();
    app.tab = Tab::Portfolio;
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(rendered.contains("Native Assets"));
    assert!(rendered.contains("Contract Tokens"));
    assert!(rendered.contains("★ SOL (Wrapped SOL)"));
    let star = terminal.backend().buffer().content.iter().find(|cell| cell.symbol() == "★").unwrap();
    assert_eq!(star.fg, ratatui::style::Color::Yellow);
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert_eq!(app.group_holdings("SOL")[0].asset.id, sol_token.id);
    app.handle_input(Input::new(Command::Back, Modifiers::NONE));
    app.handle_input(toggle);
    assert!(app.portfolio.pins.is_empty());
    let groups = app.filtered_portfolio_groups();
    assert_eq!(groups[app.portfolio_selected].pin_key, "token:SOL");
    assert_eq!(groups[0].pin_key, "native:SOL");

    app.portfolio_selected = 2;
    app.handle_input(toggle);
    assert_eq!(app.portfolio_selected, 0);
    app.portfolio_selected = first_token_group + 1;
    app.handle_input(toggle);
    assert_eq!(app.portfolio_selected, first_token_group);
    let groups = app.filtered_portfolio_groups();
    assert_eq!(groups[0].symbol, "BTC");
    assert_eq!(groups[first_token_group].symbol, "BONK");

    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_ton_private_key_onboarding_keeps_both_receive_addresses_after_empty_scan() {
    let (mut app, dir) = test_app("ton_private_key_scan");
    let password = "ton-lock-password";
    let private_key = Zeroizing::new(primitives::hex::encode([7; 32]));
    let wallet = app
        .wallet_service
        .import_wallet(
            "TON".to_string(),
            WalletImportKind::PrivateKey {
                value: private_key.clone(),
                chain: Chain::Ton,
            },
            Some(Zeroizing::new(password.to_string())),
        )
        .unwrap();
    assert_eq!(wallet.accounts.len(), 2);
    assert_eq!(app.store.current_wallet().unwrap().accounts, wallet.accounts);

    let mut state = app.onboarding.take().unwrap();
    assert!(testkit::finish_onboarding(&mut app, &mut state, "Imported TON".to_string()));
    assert_eq!(state.scan.as_ref().unwrap().statuses.len(), 1);
    app.onboarding = Some(state);
    app.handle_background(BackgroundEvent::WalletChainsScanned {
        wallet_id: wallet.id.clone(),
        scope: WalletChainScan::Ton,
        accounts: Vec::new(),
        balances: Vec::new(),
        prices: HashMap::new(),
        price_errors: HashMap::new(),
        errors: Vec::new(),
    });

    app.open_wallet_action(wallet.clone(), WalletAction::PrivateKey);
    app.handle_input(Input::from(Command::Submit));
    app.handle_paste(password);
    app.handle_input(Input::from(Command::Submit));
    assert!(matches!(&app.modal, Some(Modal::ExportSecretReveal { secret, .. }) if secret.strip_prefix("0x") == Some(private_key.as_str())));
    app.handle_input(Input::from(Command::Back));
    assert!(matches!(app.modal, Some(Modal::PickPrivateKey { selected: 0, .. })));
    app.handle_input(Input::from(Command::Back));
    app.handle_input(Input::from(Command::Back));
    app.handle_input(Input::from(Command::Character('a')));
    assert!(app.modal.is_none());
    assert!(!app.can_manage_chains());
    app.handle_input(Input::from(Command::Submit));
    assert!(matches!(app.portfolio_screen, PortfolioScreen::AssetReceive { .. }));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let receive = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(receive.contains("V4R2 (") && receive.contains("W5 ("), "{receive}");
    let wallet = app.portfolio.active_wallet.clone().unwrap();
    assert_eq!(wallet.accounts.len(), 2);
    assert_eq!(app.portfolio.assets.iter().map(|asset| &asset.id).collect::<Vec<_>>(), vec![&Chain::Ton.as_asset_id()]);

    let w5_address = "UQCUm8ivArnrArRJxOEdWU9L79QzyMa2ZZZ7YKn52__z0N1Q";
    assert!(wallet.accounts.iter().any(|account| account.address == w5_address));
    let input = primitives::SignerInput::mock_with_input_type(
        TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Ton) },
        w5_address,
        wallet.id.address(),
        "10000",
        primitives::TransactionLoadMetadata::mock_ton(0, 1_760_000_000),
    );
    assert_eq!(app.wallet_service.sign_transaction(&wallet, Chain::Ton, input).unwrap().len(), 1);

    let asset = Asset::from_chain(Chain::Ton);
    let action = TransactionInputType::Account {
        asset: asset.clone(),
        account_type: primitives::AccountDataType::Activate,
    };
    let input = primitives::SignerInput::mock_with_input_type(action, w5_address, w5_address, "0", primitives::TransactionLoadMetadata::mock_ton(0, 0));
    let fee = primitives::TransactionFee::new_from_fee(10_000_000.into(), asset.id.clone());
    let prepared = PreparedTransfer {
        contract_method: None,
        utxo_plan: None,
        chain: Chain::Ton,
        asset,
        from_address: w5_address.into(),
        to_address: w5_address.into(),
        value: num_bigint::BigUint::ZERO,
        memo: None,
        fee_priority: FeePriority::Normal,
        load_data: primitives::TransactionLoadData { fee, metadata: input.metadata.clone() },
        load_input: input.input,
    };
    let records = testkit::signed_types(&app, &wallet, &prepared);
    assert_eq!(records, [primitives::TransactionType::AssetActivation]);
    app.handle_background(BackgroundEvent::TransferPrepared(Ok(prepared)));
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let review = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(review.contains(w5_address) && review.contains("Deploy W5 Account (no transfer)") && review.contains("Est. fee: 0.01 GRAM"), "{review}");
    app.handle_input(Input::from(Command::Back));
    assert!(app.modal.is_none());

    app.store.replace_wallet_accounts(Wallet { accounts: Vec::new(), ..wallet.clone() }).unwrap();
    app.reload_active_wallet_data();
    app.lock_wallet();
    app.handle_paste(password);
    app.handle_input(Input::from(Command::Submit));
    assert_eq!(app.store.current_wallet().unwrap().accounts, wallet.accounts);

    let funded = wallet.accounts[1].clone();
    app.handle_background(BackgroundEvent::WalletChainsScanned {
        wallet_id: wallet.id,
        scope: WalletChainScan::Ton,
        accounts: vec![funded.clone()],
        balances: vec![(funded.address.clone(), AssetBalance::new(Chain::Ton.as_asset_id(), 7u32.into()))],
        prices: HashMap::new(),
        price_errors: HashMap::new(),
        errors: Vec::new(),
    });
    assert_eq!(app.store.current_wallet().unwrap().accounts, vec![funded]);

    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_ton_bip39_phrase_size_selection_and_preview() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};
    let (mut app, dir) = test_app("ton_sizes");
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let state = app.onboarding.as_mut().unwrap();
    state.mode = OnboardingMode::ImportMnemonic;
    testkit::select_phrase(state, Chain::Ton, PhraseType::Bip39);
    state.mnemonic_field = ImportMnemonicField::Path;
    for code in [Command::Down, Command::Down, Command::Left, Command::Right] {
        app.handle_input(Input::from(code));
    }
    for count in [12, 15, 18, 21, 24] {
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mnemonic_field, ImportMnemonicField::WordCount);
        assert_eq!(state.active_word_count(), count);
        assert!(state.preview_address().is_none());
        app.handle_input(Input::from(Command::Down));
        let phrase = Zeroizing::new(app.wallet_service.generate_mnemonic(count).unwrap().join(" "));
        app.handle_paste(&phrase);
        app.on_tick();
        let state = app.onboarding.as_ref().unwrap();
        let address = state.preview_address().unwrap().to_owned();
        assert_eq!(state.phrase_cell, count - 1);
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let cells = &terminal.backend().buffer().content;
        let text = cells.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(text.contains("[BIP-39] [TON Native]"));
        assert!(text.contains("[12 Words] [15 Words] [18 Words] [21 Words] [24 Words]"));
        assert!(text.contains(&format!("{count}. ")) && !text.contains(&format!("{}. ", count + 1)));
        assert!(text.contains(&address));
        let selected = |color| cells.iter().filter(|cell| cell.fg == color && cell.bg == Color::Reset).map(|cell| cell.symbol()).collect::<String>();
        assert_eq!(selected(Color::LightBlue), "[BIP-39]");
        assert_eq!(selected(Color::Yellow), format!("[{count} Words]"));
        for _ in 0..count.div_ceil(4) {
            app.handle_input(Input::from(Command::Up));
        }
        app.handle_input(Input::from(Command::Right));
    }
    assert_eq!(app.onboarding.as_ref().unwrap().active_word_count(), 12);
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_monero_phrase_import_and_reopen() {
    use ratatui::{Terminal, backend::TestBackend};
    for kind in [PhraseType::MoneroLegacy, PhraseType::Polyseed, PhraseType::Bip39] {
        let (mut app, dir) = test_app("monero_phrase");
        let keys = |app: &mut App, codes: &[Command]| {
            for code in codes {
                app.handle_input(Input::from(*code));
            }
        };
        keys(&mut app, &[Command::Down, Command::Submit, Command::Up, Command::Up, Command::Right, Command::Down, Command::Character('/')]);
        app.handle_paste("xmr");
        keys(&mut app, &[Command::Submit]);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let form = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(form.contains("Monero (monero)") && form.contains("[BIP-39]") && form.contains("[Polyseed]") && form.contains("[Monero Legacy]"));
        let selector_position = form.find("Phrase Type").unwrap();
        assert!(form.contains(MoneroDerivation::DEFAULT_PATH) && form.contains("BIP-39 Passphrase"));
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mnemonic_field, ImportMnemonicField::Path);
        let path = "m/44'/128'/1'/0/0";
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        app.handle_paste(path);
        keys(&mut app, &[Command::Down]);
        let (phrase, derivation) = match kind {
            PhraseType::MoneroLegacy => {
                keys(&mut app, &[Command::Left, Command::Down]);
                let words = Zeroizing::new("honked camp dash\n".repeat(8));
                app.handle_paste(&words);
                assert_eq!(app.onboarding.as_ref().unwrap().filled_word_count(), 0);
                app.handle_paste(&format!("{}camp", words.as_str()));
                keys(&mut app, &[Command::Submit]);
                let state = app.onboarding.as_ref().unwrap();
                assert!(state.error.is_some() && state.preview_address().is_none() && !state.reviewing_address);
                (Zeroizing::new(format!("{}dash", words.as_str())), MoneroDerivation::Legacy)
            }
            PhraseType::Polyseed => {
                keys(&mut app, &[Command::Right, Command::Down]);
                (Zeroizing::new(format!("unknown {}about", "able ".repeat(14))), MoneroDerivation::Polyseed)
            }
            PhraseType::Bip39 => {
                keys(&mut app, &[Command::Right, Command::Left, Command::Down, Command::Down]);
                (Zeroizing::new(app.wallet_service.generate_mnemonic(12).unwrap().join(" ")), MoneroDerivation::Bip39(path.into()))
            }
            PhraseType::AlgorandNative | PhraseType::TonNative => unreachable!(),
        };
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.phrase_type, kind);
        assert_eq!(state.mnemonic_field, ImportMnemonicField::PhraseGrid);
        assert_eq!(state.active_word_count(), phrase.split_whitespace().count());
        app.handle_paste(&phrase);
        if kind == PhraseType::Bip39 {
            keys(&mut app, &[Command::Down]);
            assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Bip39Passphrase);
            app.handle_paste("test-only");
        }
        app.on_tick();
        let address = app.onboarding.as_ref().unwrap().preview_address().unwrap().to_owned();
        assert_eq!(address.len(), 95);
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let form = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(form.contains("Monero seed") && form.contains(&format!("{}. ", phrase.split_whitespace().count())) && form.contains("Restore block height"));
        assert_eq!(form.find("Phrase Type"), Some(selector_position));
        assert!(form.contains("Path") && form.contains(path));
        let gray = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .filter(|cell| cell.fg == ratatui::style::Color::DarkGray)
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert_eq!(gray.contains("Path") && gray.contains(path), kind != PhraseType::Bip39);
        assert!(!form.contains("honked") && !form.contains("test-only"));
        keys(&mut app, &[Command::Submit]);
        assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Height);
        app.handle_paste("4294967296");
        keys(&mut app, &[Command::Submit]);
        assert!(!app.onboarding.as_ref().unwrap().reviewing_address);
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        app.handle_paste("321");
        keys(&mut app, &[Command::Submit]);
        assert!(app.onboarding.as_ref().unwrap().reviewing_address && !app.store.has_wallets());
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let review = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(review.contains("Restore block height 321") && review.contains(kind.label()));
        assert!(review.contains(&address[..40]) && review.contains(&address[76..]));
        keys(&mut app, &[Command::Submit]);
        app.handle_paste("lockpw123");
        keys(&mut app, &[Command::Down]);
        app.handle_paste("lockpw123");
        keys(&mut app, &[Command::Submit]);
        assert!(app.onboarding.is_none());
        drop(app);
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet = store.current_wallet().unwrap();
        assert_eq!(wallet.id, WalletId::Single(Chain::Monero, address.clone()));
        assert_eq!(store.monero_wallet(&wallet.id).unwrap().scan.next_height().unwrap(), 321);
        assert_eq!(store.monero_derivation(&wallet.id), Some(derivation));
        assert_eq!(wallet.wallet_type, WalletType::Single);
        assert_eq!(private_key_options(&wallet, &store).count(), 1);
        let service = WalletService::new(store).unwrap();
        assert!(service.monero_account(&wallet).is_err());
        service.unlock(Zeroizing::new("lockpw123".into())).unwrap();
        assert_eq!(service.monero_account(&wallet).unwrap().0, address);
        assert!(service.export_secret(&wallet, Zeroizing::new("incorrect".into())).is_err());
        let exported = service.export_secret(&wallet, Zeroizing::new("lockpw123".into())).unwrap();
        assert!(exported.secret.split_whitespace().eq(phrase.split_whitespace()));
        if kind == PhraseType::Bip39 {
            assert!(exported.bip39_passphrase.as_deref().is_some_and(|value| value == "test-only"));
            assert_eq!(address, gem_derivation::derive_monero_address_from_mnemonic(&phrase, "test-only", 1).unwrap());
        } else {
            assert!(exported.bip39_passphrase.is_none());
        }
        assert!(service.export_monero_keys(&wallet, &address, Zeroizing::new("lockpw123".into())).is_ok());
        let _ = fs::remove_dir_all(dir);
    }
}

#[tokio::test]
async fn test_algorand_native_preview_import_and_sign_after_reopening() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("algorand_native");
    let keys = |app: &mut App, keys: &[Command]| {
        for key in keys {
            app.handle_input(Input::from(*key));
        }
    };
    keys(&mut app, &[Command::Down, Command::Submit, Command::Up, Command::Up, Command::Right, Command::Down, Command::Character('/')]);
    app.handle_paste("algo");
    keys(&mut app, &[Command::Submit, Command::Down, Command::Right, Command::Up]);
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Chain);
    keys(&mut app, &[Command::Down, Command::Down]);
    let mut words = ["ability"; 25];
    words[23] = "absent";
    app.handle_paste(&words[..24].join(" "));
    assert_eq!(app.onboarding.as_ref().unwrap().filled_word_count(), 0);
    app.handle_paste(&words.join(" "));
    app.on_tick();
    assert!(app.onboarding.as_ref().unwrap().preview_address().is_none());
    words[24] = "tree";
    let phrase = Zeroizing::new(words.join(" "));
    app.handle_paste(&phrase);
    app.on_tick();
    let address = app.onboarding.as_ref().unwrap().preview_address().unwrap().to_owned();
    assert!(!app.store.has_wallets());
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert_eq!(address, "JVAJ6LSUTYTNUD7CBEXR5EY5UGJH4YHX4NEXYF7CFDGM5J37HD6FMAC32Y");
    assert!(text.contains("[BIP-39] [Algorand Native]") && text.contains("25. ") && text.contains(&address));
    assert!(text.contains("Path") && !text.contains("Passphrase") && !text.contains("Phrase Size") && !text.contains("ability"));
    keys(&mut app, &[Command::Submit, Command::Submit]);
    app.handle_paste("lockpw123");
    keys(&mut app, &[Command::Down]);
    app.handle_paste("lockpw123");
    keys(&mut app, &[Command::Submit]);
    assert!(app.onboarding.is_none());
    drop(app);

    let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
    let wallet = store.current_wallet().unwrap();
    assert_eq!(wallet.id, WalletId::Single(Chain::Algorand, address.clone()));
    assert_eq!(wallet.account(Chain::Algorand).unwrap().derivation_path, gem_derivation::ALGORAND_NATIVE_PATH);
    let service = WalletService::new(store).unwrap();
    service.unlock(Zeroizing::new("lockpw123".into())).unwrap();
    let exported = service.export_secret(&wallet, Zeroizing::new("lockpw123".into())).unwrap();
    assert!(exported.secret == phrase && exported.bip39_passphrase.is_none());
    let input = primitives::SignerInput {
        fee: primitives::TransactionFee::new_from_fee(2340.into(), AssetId::from_chain(Chain::Algorand)),
        ..primitives::SignerInput::mock_with_input_type(
            TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Algorand) },
            wallet.id.address(),
            "GJIWJSX2EU5RC32LKTDDXWLA2YICBHKE35RV2ZPASXZYKWUWXFLKNFSS4U",
            "1000000",
            primitives::TransactionLoadMetadata::mock_algorand(15775683),
        )
    };
    assert_eq!(service.sign_transaction(&wallet, Chain::Algorand, input).unwrap().len(), 1);
    drop(service);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_ton_native_preview_import_and_sign_after_reopening() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};
    let (mut app, dir) = test_app("ton_native");
    let keys = |app: &mut App, keys: &[Command]| {
        for key in keys {
            app.handle_input(Input::from(*key));
        }
    };
    keys(&mut app, &[Command::Down, Command::Submit, Command::Up, Command::Up, Command::Right, Command::Down, Command::Character('/')]);
    app.handle_paste("ton");
    keys(&mut app, &[Command::Submit, Command::Right, Command::Down]);
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    app.handle_paste("42");
    keys(&mut app, &[Command::Down, Command::Down, Command::Left, Command::Up]);
    let state = app.onboarding.as_ref().unwrap();
    assert_eq!(state.mnemonic_field, ImportMnemonicField::TonWalletId);
    assert_eq!(state.ton_version(), Some(TonWalletVersion::W5));
    keys(&mut app, &[Command::Down, Command::Left]);
    let state = app.onboarding.as_ref().unwrap();
    assert!(state.phrase_type == PhraseType::Bip39 && state.active_word_count() == 12);
    assert_eq!(state.mnemonic_account_path(), gem_derivation::default_derivation_path(Chain::Ton));
    keys(&mut app, &[Command::Right, Command::Down]);
    app.handle_paste(&["abandon"; 25].join(" "));
    assert_eq!(app.onboarding.as_ref().unwrap().filled_word_count(), 0);
    let mut words = ["abandon"; 24];
    app.handle_paste(&words.join(" "));
    app.on_tick();
    assert!(app.onboarding.as_ref().unwrap().preview_address().is_none());
    for index in [15, 16, 18, 19] {
        words[index] = "ability";
    }
    let phrase = Zeroizing::new(words.join(" "));
    app.handle_paste(&words.join("\n"));
    app.on_tick();
    let address = app.onboarding.as_ref().unwrap().preview_address().unwrap().to_owned();
    assert!(!app.store.has_wallets());
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(text.contains("[BIP-39] [TON Native]") && !text.contains("Phrase Size") && text.contains("24. ") && text.contains(&address));
    let selected = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .filter(|cell| cell.fg == Color::LightBlue && cell.bg == Color::Reset)
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert_eq!(selected, "[TON Native]");
    assert!(text.contains("Path") && text.contains(gem_derivation::default_derivation_path(Chain::Ton)) && !text.contains("Passphrase"));
    keys(&mut app, &[Command::Submit, Command::Submit]);
    app.handle_paste("lockpw123");
    keys(&mut app, &[Command::Down]);
    app.handle_paste("lockpw123");
    keys(&mut app, &[Command::Submit]);
    assert!(app.onboarding.is_none());
    drop(app);

    let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
    let wallet = store.current_wallet().unwrap();
    assert_eq!(wallet.id, WalletId::Single(Chain::Ton, address.clone()));
    assert_eq!(store.ton_wallet_id(&wallet.id, &address), Some(42));
    let account = wallet.account(Chain::Ton).unwrap();
    assert_eq!(account.derivation_path, gem_derivation::TON_NATIVE_PATH);
    assert_eq!(gem_derivation::ton_wallet_version(account, Some(42)), Some(TonWalletVersion::W5));
    let service = WalletService::new(store).unwrap();
    service.unlock(Zeroizing::new("lockpw123".into())).unwrap();
    let exported = service.export_secret(&wallet, Zeroizing::new("lockpw123".into())).unwrap();
    assert!(exported.secret == phrase && exported.bip39_passphrase.is_none());
    let input = primitives::SignerInput::mock_with_input_type(
        TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Ton) },
        wallet.id.address(),
        "UQCUm8ivArnrArRJxOEdWU9L79QzyMa2ZZZ7YKn52__z0N1Q",
        "10000",
        primitives::TransactionLoadMetadata::mock_ton(0, 1_760_000_000),
    );
    assert_eq!(service.sign_transaction(&wallet, Chain::Ton, input).unwrap().len(), 1);
    drop(service);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_ton_phrase_contract_preview_and_import() {
    use ratatui::{Terminal, backend::TestBackend};
    let keys = |app: &mut App, keys: &[Command]| {
        for key in keys {
            app.handle_input(Input::from(*key));
        }
    };
    for (index, label, override_id) in [(0, "V4R2", None), (1, "W5", None), (2, "Custom", None), (0, "V4R2", Some(("0", 0))), (1, "W5", Some(("0xffffffff", u32::MAX)))] {
        let (mut app, dir) = test_app("ton_contract");
        keys(&mut app, &[Command::Down, Command::Submit]);
        let phrase = Zeroizing::new(app.wallet_service.generate_mnemonic(12).unwrap().join(" "));
        app.handle_paste(&phrase);
        app.onboarding.as_mut().unwrap().mnemonic_field = ImportMnemonicField::Kind;
        keys(&mut app, &[Command::Right, Command::Down, Command::Character('/')]);
        app.handle_paste("ton");
        keys(&mut app, &[Command::Submit, Command::Down, Command::Down]);
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        let path = "m/44'/607'/3'";
        app.handle_paste(path);
        keys(&mut app, &[Command::Up, Command::Up]);
        for _ in 0..index {
            keys(&mut app, &[Command::Right]);
        }
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(text.contains("Contract") && text.contains(label) && text.contains(path));
        let base = gem_derivation::derive_account_from_mnemonic_path(&phrase, "", Chain::Ton, path).unwrap();
        let expected = if label == "Custom" {
            assert!(!text.contains("Wallet ID"));
            assert!(text.contains("Code BOC") && text.contains("Data BOC"));
            keys(&mut app, &[Command::Down]);
            app.handle_paste("te6ccgEB\nAQEAAwAAAv8=");
            keys(&mut app, &[Command::Down]);
            app.handle_paste("AA==");
            keys(&mut app, &[Command::Submit]);
            let state = app.onboarding.as_ref().unwrap();
            assert!(state.error.as_ref().unwrap().contains("data BOC"));
            assert!(state.preview_address().is_none() && !app.store.has_wallets());
            app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
            app.handle_paste("te6ccgEBAQEAAgAAAA==");
            Account {
                address: "UQCxYxVDTF1V3Uo3SwmFmdeWGKOxHmbOxet6DLjHjiBEZIih".into(),
                ..base
            }
        } else {
            let version = [TonWalletVersion::V4R2, TonWalletVersion::W5][index];
            assert!(text.contains("Wallet ID") && text.contains(&version.default_wallet_id().to_string()));
            let default = gem_derivation::ton_wallet_accounts(&base, None).unwrap()[index].clone();
            if let Some((value, wallet_id)) = override_id {
                app.on_tick();
                assert_eq!(app.onboarding.as_ref().unwrap().preview_address(), Some(default.address.as_str()));
                keys(&mut app, &[Command::Down]);
                for invalid in ["", "-1", "0x", "4294967296", "0x100000000"] {
                    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
                    app.handle_paste(invalid);
                    app.on_tick();
                    assert!(app.onboarding.as_ref().unwrap().preview_address().is_none());
                    keys(&mut app, &[Command::Submit]);
                    let state = app.onboarding.as_ref().unwrap();
                    assert!(state.error.is_some() && state.preview_address().is_none());
                }
                app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
                app.handle_paste(value);
                let account = WalletContract::Ton { version, wallet_id }.account(base).unwrap();
                assert_ne!(account.address, default.address);
                account
            } else {
                default
            }
        };
        app.on_tick();
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let inline = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(inline.contains(&expected.address) && inline.contains("Checksum OK"));
        assert!(!app.store.has_wallets());
        keys(&mut app, &[Command::Submit]);
        assert_eq!(app.onboarding.as_ref().unwrap().preview_address(), Some(expected.address.as_str()));
        keys(&mut app, &[Command::Submit]);
        app.handle_paste("lockpw123");
        keys(&mut app, &[Command::Down]);
        app.handle_paste("lockpw123");
        keys(&mut app, &[Command::Submit]);
        assert!(app.onboarding.is_none());
        let wallet = app.store.current_wallet().unwrap();
        assert_eq!(wallet.id, WalletId::Single(Chain::Ton, expected.address.clone()));
        assert_eq!(wallet.accounts, vec![expected]);
        let input = primitives::SignerInput::mock_with_input_type(
            TransactionInputType::Transfer { asset: Asset::from_chain(Chain::Ton) },
            wallet.id.address(),
            "UQCUm8ivArnrArRJxOEdWU9L79QzyMa2ZZZ7YKn52__z0N1Q",
            "10000",
            primitives::TransactionLoadMetadata::mock_ton(0, 1_760_000_000),
        );
        let reopened = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let restored = reopened.current_wallet().unwrap();
        assert_eq!(reopened.ton_wallet_id(&restored.id, restored.id.address()), override_id.map(|(_, id)| id));
        let service = WalletService::new(reopened).unwrap();
        service.unlock(Zeroizing::new("lockpw123".into())).unwrap();
        let signed = service.sign_transaction(&restored, Chain::Ton, input);
        keys(&mut app, &[Command::Submit, Command::Character('s')]);
        if label == "Custom" {
            assert_eq!(signed.unwrap_err(), "The derived key does not match the selected account");
            assert_eq!(app.status_message, Some(("Unknown TON contract. Signing is disabled.".into(), true)));
        } else {
            assert_eq!(signed.unwrap().len(), 1);
            assert!(app.is_in_send_view());
        }
        drop(app);
        let _ = fs::remove_dir_all(dir);
    }
}

#[tokio::test]
async fn test_starknet_phrase_contract_preview_and_import() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("starknet_contract");
    let keys = |app: &mut App, keys: &[Command]| {
        for code in keys {
            app.handle_input(Input::from(*code));
        }
    };
    keys(&mut app, &[Command::Down, Command::Submit]);
    let phrase = Zeroizing::new(app.wallet_service.generate_mnemonic(12).unwrap().join(" "));
    app.handle_paste(&phrase);
    app.onboarding.as_mut().unwrap().mnemonic_field = ImportMnemonicField::Kind;
    keys(&mut app, &[Command::Right, Command::Down, Command::Character('/')]);
    app.handle_paste("starknet");
    keys(&mut app, &[Command::Submit, Command::Down]);
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    let path = "m/44'/9004'/0'/0/3";
    app.handle_paste(path);
    keys(&mut app, &[Command::Up]);
    let base = gem_derivation::derive_account_from_mnemonic_path(&phrase, "", Chain::Starknet, path).unwrap();
    let accounts = gem_derivation::starknet_wallet_accounts(&base).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    for (kind, expected) in StarknetAccountType::ALL.into_iter().zip(&accounts) {
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(text.contains("Contract") && text.contains(kind.label()));
        keys(&mut app, &[Command::Submit]);
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mnemonic_account_path(), path);
        assert_eq!(state.preview_address(), Some(expected.address.as_str()));
        keys(&mut app, &[Command::Back, Command::Right]);
    }
    keys(&mut app, &[Command::Down]);
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(text.contains("Custom") && text.contains("Class hash") && text.contains("Constructor") && text.contains("$pubkey"));
    app.handle_paste("0x123");
    keys(&mut app, &[Command::Down]);
    app.handle_paste("[true]");
    keys(&mut app, &[Command::Submit]);
    let state = app.onboarding.as_ref().unwrap();
    assert!(state.error.is_some() && state.preview_address().is_none());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(text.contains("Expected a JSON array"));
    assert!(!app.store.has_wallets());
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    app.handle_paste(r#"[0, "$pubkey", "0x1"]"#);
    keys(&mut app, &[Command::Submit]);
    let address = app.onboarding.as_ref().unwrap().preview_address().unwrap().to_owned();
    assert!(accounts.iter().all(|account| account.address != address));
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(text.contains(&address) && text.contains("cannot sign or activate"));
    keys(&mut app, &[Command::Submit]);
    app.handle_paste("lockpw123");
    keys(&mut app, &[Command::Down]);
    app.handle_paste("lockpw123");
    keys(&mut app, &[Command::Submit]);
    let wallet = app.store.current_wallet().unwrap();
    assert_eq!(wallet.id, WalletId::Single(Chain::Starknet, address.clone()));
    assert_eq!(wallet.accounts, vec![Account { address: address.clone(), ..base }]);
    assert_eq!(app.starknet_account_types.get(&address), Some(&None));
    assert_eq!(app.wallet_service.add_missing_starknet_addresses(&wallet).unwrap_err(), "The derived key does not match the selected account");
    app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "STRK".into(), chain_index: 0 };
    for key in ['s', 'A'] {
        app.status_message = None;
        keys(&mut app, &[Command::Character(key)]);
        assert_eq!(app.status_message, Some(("Unknown Starknet contract. Signing and activation are disabled.".into(), true)));
        assert!(matches!(app.portfolio_screen, PortfolioScreen::AssetReceive { .. }));
    }
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_bitcoin_phrase_address_type_and_path() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("bitcoin_phrase_type");
    let press = |app: &mut App, key| app.handle_input(Input::from(key));
    press(&mut app, Command::Down);
    press(&mut app, Command::Submit);
    let phrase = Zeroizing::new(app.wallet_service.generate_mnemonic(12).unwrap().join(" "));
    app.handle_paste(&phrase);
    app.onboarding.as_mut().unwrap().mnemonic_field = ImportMnemonicField::Kind;
    for code in [Command::Right, Command::Down, Command::Character('/')] {
        press(&mut app, code);
    }
    app.handle_paste("bitcoin");
    press(&mut app, Command::Submit);
    let accounts = gem_derivation::derive_bitcoin_accounts_for_chain_with_passphrase(&phrase, "", Chain::Bitcoin).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    for kind in BitcoinAddressType::ALL {
        app.on_tick();
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mnemonic_field, ImportMnemonicField::Scheme);
        assert_eq!(state.mnemonic_scheme, Some(MnemonicScheme::Bitcoin(kind)));
        assert_eq!(state.mnemonic_path, kind.derivation_path());
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(text.contains("Address type") && text.contains(kind.label()) && text.contains(kind.derivation_path()));
        let expected = accounts.iter().find(|account| account.derivation_path == kind.derivation_path()).unwrap();
        assert!(text.contains(&expected.address));
        press(&mut app, Command::Submit);
        assert_eq!(app.onboarding.as_ref().unwrap().preview_address(), Some(expected.address.as_str()));
        for code in [Command::Back, Command::Right] {
            press(&mut app, code);
        }
    }
    press(&mut app, Command::Left);
    press(&mut app, Command::Down);
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_account_path(), BitcoinAddressType::P2tr.derivation_path());
    app.handle_paste("m/49'/0'/2'/0/7");
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_scheme, Some(MnemonicScheme::Bitcoin(BitcoinAddressType::P2shP2wpkh)));
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_path, "m/49'/0'/2'/0/7");
    let state = app.onboarding.as_ref().unwrap();
    let import = testkit::mnemonic_import(state);
    let wallet = app.wallet_service.import_wallet("Bitcoin".into(), import, Some(Zeroizing::new("test-password".into()))).unwrap();
    let selected = wallet.accounts[0].clone();
    let candidates = app.wallet_service.single_chain_candidates(&wallet).unwrap();
    assert_eq!(candidates[0], selected);
    assert!(accounts.iter().all(|account| candidates.contains(account)));
    let mut state = app.onboarding.take().unwrap();
    assert!(!testkit::finish_onboarding(&mut app, &mut state, "Imported Bitcoin".into()));
    assert_eq!(app.busy_label.as_deref(), Some("Checking additional address types..."));
    let funded = accounts.last().unwrap().clone();
    app.handle_background(BackgroundEvent::WalletChainsScanned {
        wallet_id: wallet.id.clone(),
        scope: WalletChainScan::AddressTypes,
        accounts: vec![funded.clone()],
        balances: vec![(funded.address.clone(), AssetBalance::new(Chain::Bitcoin.as_asset_id(), 123u32.into()))],
        prices: HashMap::new(),
        price_errors: HashMap::new(),
        errors: Vec::new(),
    });
    let saved = app.store.current_wallet().unwrap();
    assert_eq!(saved.id, wallet.id);
    assert_eq!(saved.accounts, vec![selected, funded]);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_phrase_chain_search_and_substrate_schemes() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("phrase_search");
    let keys = |app: &mut App, codes: &[Command]| {
        for code in codes {
            app.handle_input(Input::from(*code));
        }
    };
    let clear = |app: &mut App| app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    let words = app.wallet_service.generate_mnemonic(12).unwrap();
    let phrase = Zeroizing::new(words.join(" "));
    keys(&mut app, &[Command::Down, Command::Submit]);
    app.handle_paste(&phrase);
    app.onboarding.as_mut().unwrap().mnemonic_field = ImportMnemonicField::Kind;
    keys(&mut app, &[Command::Right, Command::Down, Command::Character('/')]);
    app.handle_paste("monero");
    assert_eq!(app.onboarding.as_ref().unwrap().chain_search.matches(OnboardingState::key_networks()).count(), 1);
    keys(&mut app, &[Command::Back]);
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Chain);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    for (chain, query, default) in [(Chain::Polkadot, "DOT", MnemonicScheme::Ed25519), (Chain::Kusama, "kusama", MnemonicScheme::Sr25519)] {
        keys(&mut app, &[Command::Character('/')]);
        app.handle_paste(query);
        keys(&mut app, &[Command::Submit]);
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mnemonic_field, ImportMnemonicField::Scheme);
        assert_eq!(state.mnemonic_scheme, Some(default));
        assert_eq!(state.mnemonic_network, chain);
        let accounts = gem_derivation::derive_accounts_from_mnemonic_with_passphrase(&phrase, "", vec![chain]).unwrap();
        for _ in 0..2 {
            let state = app.onboarding.as_ref().unwrap();
            let scheme = state.mnemonic_scheme.unwrap();
            let ed = scheme == MnemonicScheme::Ed25519;
            let path = if ed { gem_derivation::default_derivation_path(chain) } else { "substrate" };
            assert_eq!(state.mnemonic_path, if ed { path } else { "" });
            terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
            let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
            assert!(text.contains(scheme.label()) && text.contains(path));
            keys(&mut app, &[Command::Down]);
            clear(&mut app);
            app.handle_paste(if ed { "//Alice" } else { "m/0'" });
            keys(&mut app, &[Command::Submit]);
            let state = app.onboarding.as_ref().unwrap();
            assert!(state.error.is_some() && state.preview_address().is_none());
            clear(&mut app);
            keys(&mut app, &[Command::Submit]);
            let expected = accounts.iter().find(|account| account.derivation_path == path).unwrap();
            assert_eq!(app.onboarding.as_ref().unwrap().preview_address(), Some(expected.address.as_str()));
            keys(&mut app, &[Command::Back, Command::Up, Command::Right]);
        }
        keys(&mut app, &[Command::Up]);
    }
    assert!(!app.store.has_wallets());
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_boxed_address_preview_wraps_on_both_screens() {
    use ratatui::{
        Terminal,
        backend::TestBackend,
        style::{Color, Modifier},
    };
    let (mut app, dir) = test_app("boxed_preview");
    let words = app.wallet_service.generate_mnemonic(24).unwrap();
    let phrase = Zeroizing::new(words.join(" "));
    let state = app.onboarding.as_mut().unwrap();
    state.mode = OnboardingMode::ImportMnemonic;
    testkit::select_phrase(state, Chain::Cardano, PhraseType::Bip39);
    state.mnemonic_field = ImportMnemonicField::PhraseGrid;
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let empty = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(empty.contains("Phrase Type : [BIP-39]"));
    let import_color = |terminal: &Terminal<TestBackend>| {
        let cells = &terminal.backend().buffer().content;
        let label = "[Enter] Import";
        cells.windows(label.len()).find(|window| window.iter().flat_map(|cell| cell.symbol().chars()).eq(label.chars())).unwrap()[0].fg
    };
    assert_eq!(import_color(&terminal), Color::DarkGray);
    assert!(empty.contains("╭ Derived address ") && empty.contains("Waiting for valid import details"));
    app.handle_paste(&phrase);
    app.on_tick();
    let address = app.onboarding.as_ref().unwrap().preview_address().unwrap().to_owned();
    assert!(address.len() > 80);
    for review in [false, true] {
        if review {
            app.handle_input(Input::from(Command::Submit));
        }
        assert_eq!(app.onboarding.as_ref().unwrap().reviewing_address, review);
        terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
        let cells = &terminal.backend().buffer().content;
        let text = cells.iter().map(|cell| cell.symbol()).collect::<String>();
        assert!(text.contains("╭ Derived address ") && text.contains("╰─"));
        if !review {
            assert!(text.contains("24. "));
            assert_eq!(import_color(&terminal), Color::Cyan);
        }
        let shown = cells
            .iter()
            .filter(|cell| cell.fg == Color::LightMagenta && cell.modifier.contains(Modifier::BOLD))
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert_eq!(shown, address);
    }
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_single_chain_mnemonic_path_preview_and_import() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("custom_path");
    let keys = |app: &mut App, codes: &[Command]| {
        for code in codes {
            app.handle_input(Input::from(*code));
        }
    };
    keys(&mut app, &[Command::Down, Command::Submit, Command::Up, Command::Up, Command::Right, Command::Down]);
    let state = app.onboarding.as_mut().unwrap();
    assert!(!state.multicoin);
    assert_eq!(state.mnemonic_field, ImportMnemonicField::Chain);
    keys(&mut app, &[Command::Submit]);
    assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::ImportMnemonic);
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Chain);
    keys(&mut app, &[Command::Character('/')]);
    app.handle_paste("ethereum");
    keys(&mut app, &[Command::Submit]);
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_path, gem_derivation::default_derivation_path(Chain::Ethereum));
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Path);
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    app.handle_paste("m/44'/60'/1'/0/5");
    keys(&mut app, &[Command::Up, Command::Right, Command::Left, Command::Down]);
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_path, gem_derivation::default_derivation_path(Chain::Ethereum));
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    app.handle_paste("m/44'//1");
    keys(&mut app, &[Command::Submit]);
    assert!(app.onboarding.as_ref().unwrap().error.is_some());
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    let path = "m/44'/60'/1'/0/5";
    app.handle_paste(path);
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let text = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(text.contains(path));
    keys(&mut app, &[Command::Submit]);
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::PhraseGrid);
    let words = app.wallet_service.generate_mnemonic(12).unwrap();
    let phrase = Zeroizing::new(words.join(" "));
    app.handle_paste(&phrase);
    app.on_tick();
    let expected = gem_derivation::derive_account_from_mnemonic_path(&phrase, "", Chain::Ethereum, path).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let inline = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(inline.contains("Checksum OK") && inline.contains("Derived address") && inline.contains(&expected.address));
    assert!(!app.store.has_wallets());
    keys(&mut app, &[Command::Character('x')]);
    assert!(app.onboarding.as_ref().unwrap().preview_address().is_none());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let edited = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(edited.contains("╭ Derived address ") && !edited.contains(&expected.address));
    app.on_tick();
    assert!(app.onboarding.as_ref().unwrap().preview_address().is_none());
    keys(&mut app, &[Command::Erase, Command::Down]);
    app.on_tick();
    assert_eq!(app.onboarding.as_ref().unwrap().preview_address(), Some(expected.address.as_str()));
    app.handle_paste("preview-test");
    assert!(app.onboarding.as_ref().unwrap().preview_address().is_none());
    app.on_tick();
    let changed = gem_derivation::derive_account_from_mnemonic_path(&phrase, "preview-test", Chain::Ethereum, path).unwrap();
    assert_ne!(changed.address, expected.address);
    assert_eq!(app.onboarding.as_ref().unwrap().preview_address(), Some(changed.address.as_str()));
    app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
    keys(&mut app, &[Command::Submit]);
    let address = app.onboarding.as_ref().unwrap().preview_address().unwrap().to_owned();
    assert!(!app.store.has_wallets());
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let preview = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(preview.contains(&address) && preview.contains(path));
    keys(&mut app, &[Command::Back]);
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Bip39Passphrase);
    keys(&mut app, &[Command::Submit, Command::Submit]);
    assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::LockPassword(PendingOnboardingAction::ImportMnemonic));
    app.handle_paste("lockpw123");
    keys(&mut app, &[Command::Down]);
    app.handle_paste("lockpw123");
    keys(&mut app, &[Command::Submit]);
    let wallet = app.portfolio.active_wallet.as_ref().unwrap();
    assert_eq!(wallet.id, WalletId::Single(Chain::Ethereum, address.clone()));
    assert_eq!(wallet.accounts[0].derivation_path, path);
    let exported = app.wallet_service.export_account_key(wallet, &wallet.accounts[0], Zeroizing::new("lockpw123".into())).unwrap();
    assert_eq!(gem_derivation::derive_account_from_private_key_value(&exported.secret, Chain::Ethereum).unwrap().address, address);
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_import_mnemonic_word_grid_space_navigation_and_scanning_screen() {
    let (mut app, dir) = test_app("grid_scan");
    let words = app.wallet_service.generate_mnemonic(12).unwrap();

    // Menu -> Import Recovery Phrase
    app.handle_input(Input::new(Command::Down, Modifiers::NONE));
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::ImportMnemonic);
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::PhraseGrid);
    assert_eq!(app.onboarding.as_ref().unwrap().phrase_cell, 0);

    app.handle_input(Command::Down.into());
    assert_eq!(app.onboarding.as_ref().unwrap().phrase_cell, 4);
    app.handle_input(Command::Up.into());
    assert_eq!(app.onboarding.as_ref().unwrap().phrase_cell, 0);

    for cell in 1..12 {
        app.handle_input(Command::NextField.into());
        assert_eq!(app.onboarding.as_ref().unwrap().phrase_cell, cell);
    }
    app.handle_input(Command::NextField.into());
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Bip39Passphrase);
    app.handle_input(Command::PreviousField.into());
    assert_eq!(app.onboarding.as_ref().unwrap().phrase_cell, 11);
    for field in [
        ImportMnemonicField::Bip39Passphrase,
        ImportMnemonicField::Name,
        ImportMnemonicField::Kind,
        ImportMnemonicField::WordCount,
        ImportMnemonicField::PhraseGrid,
    ] {
        app.handle_input(Command::NextField.into());
        assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, field);
    }
    assert_eq!(app.onboarding.as_ref().unwrap().phrase_cell, 0);

    // Type words separated by Space -> each Space advances to the next cell
    for (idx, word) in words.iter().enumerate() {
        for ch in word.chars() {
            app.handle_input(Input::new(Command::Character(ch), Modifiers::NONE));
        }
        if idx + 1 < words.len() {
            app.handle_input(Input::new(Command::Character(' '), Modifiers::NONE));
            assert_eq!(app.onboarding.as_ref().unwrap().phrase_cell, idx + 1);
        }
    }
    assert_eq!(app.onboarding.as_ref().unwrap().filled_word_count(), 12);

    // Left arrow moves back one cell, Right arrow returns to last cell
    app.handle_input(Input::new(Command::Left, Modifiers::NONE));
    assert_eq!(app.onboarding.as_ref().unwrap().phrase_cell, 10);
    app.handle_input(Input::new(Command::Right, Modifiers::NONE));
    assert_eq!(app.onboarding.as_ref().unwrap().phrase_cell, 11);

    app.on_tick();
    let original = app.onboarding.as_ref().unwrap().preview_address().unwrap().to_owned();
    app.handle_input(Input::from(Command::Submit));
    assert!(app.onboarding.as_ref().unwrap().reviewing_address);
    app.handle_input(Command::Back.into());
    app.handle_input(Command::NextField.into());
    assert_eq!(app.onboarding.as_ref().unwrap().mnemonic_field, ImportMnemonicField::Bip39Passphrase);
    app.handle_paste("preview-test");
    app.handle_input(Command::Submit.into());
    let state = app.onboarding.as_ref().unwrap();
    assert!(state.reviewing_address);
    let address = state.preview_address().unwrap().to_owned();
    assert_ne!(address, original);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let review = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(review.contains("Ethereum (EVM)") && review.contains("Bitcoin (Native SegWit)") && review.contains("Solana"));
    assert!(review.contains("[Enter] Continue") && !review.contains("[Esc] Edit"));
    assert!(!review.contains(&original) && !review.contains("preview-test"));
    let mut narrow = ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 24)).unwrap();
    narrow.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let cells = &narrow.backend().buffer().content;
    let wrapped = cells
        .iter()
        .filter(|cell| cell.fg == ratatui::style::Color::LightMagenta && cell.modifier.contains(ratatui::style::Modifier::BOLD))
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(cells.iter().map(|cell| cell.symbol()).collect::<String>().contains("[Enter] Continue"));
    assert!(!app.store.has_wallets());
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));
    assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::LockPassword(PendingOnboardingAction::ImportMnemonic));

    // Enter LockPassword -> enters ScanningChains loading screen before Portfolio
    app.handle_paste("secret123");
    app.handle_input(Input::new(Command::Down, Modifiers::NONE));
    app.handle_paste("secret123");
    app.handle_input(Input::new(Command::Submit, Modifiers::NONE));

    let ob = app.onboarding.as_ref().unwrap();
    assert_eq!(ob.mode, OnboardingMode::ScanningChains);
    let imported_id = ob.scan.as_ref().unwrap().wallet_id.clone();
    assert_eq!(imported_id.address(), address);

    let imported = app.portfolio.active_wallet.as_ref().unwrap();
    for chain in [Chain::Ethereum, Chain::Bitcoin, Chain::Solana] {
        let expected = &imported.account(chain).unwrap().address;
        assert!(review.contains(expected) && wrapped.contains(expected), "Missing {chain} address");
    }

    // Live per-chain progress updates the scan grid
    app.handle_background(BackgroundEvent::WalletChainProgress {
        wallet_id: imported_id.clone(),
        chain: Chain::Solana,
        status: ChainScanStatus::Found { formatted_balance: "1.5 SOL".to_string() },
    });
    let scan = app.onboarding.as_ref().unwrap().scan.as_ref().unwrap();
    assert!(scan.statuses.iter().any(|(c, s)| *c == Chain::Solana && matches!(s, ChainScanStatus::Found { .. })));

    // Completing scan dismisses ScanningChains loading screen and opens Portfolio
    let all_accounts = app.wallet_service.derive_all_chain_accounts(app.portfolio.active_wallet.as_ref().unwrap()).unwrap();
    let solana = all_accounts.into_iter().find(|acc| acc.chain == Chain::Solana).unwrap();
    let sol_bal = AssetBalance::new(Chain::Solana.as_asset_id(), 1_500_000_000u64.into());
    app.handle_background(BackgroundEvent::WalletChainsScanned {
        wallet_id: imported_id,
        scope: WalletChainScan::AllChains,
        accounts: vec![solana.clone()],
        balances: vec![(solana.address, sol_bal)],
        prices: HashMap::new(),
        price_errors: HashMap::new(),
        errors: Vec::new(),
    });
    assert!(app.onboarding.is_none());
    assert_eq!(app.tab, Tab::Portfolio);
    assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().accounts.len(), 1);

    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn delete_wallet_requires_plain_enter() {
    let (mut app, dir) = test_app("delete_confirmation");
    app.wallet_service.watch_address("Test", Chain::Ethereum, "0x9858EfFD232B4033E47d90003D41EC34EcaEda94").unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    app.tab = Tab::Wallets;
    app.handle_input(Command::Character('d').into());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let screen: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(screen.contains("[Enter] Confirm") && !screen.contains("[y] Confirm"));
    for key in [Command::Character('y').into(), Command::Character('h').into(), Command::Character('n').into(), Input::new(Command::Submit, Modifiers::CONTROL)] {
        app.handle_input(key);
        assert!(matches!(app.modal, Some(Modal::ConfirmDeleteWallet { .. })));
        assert!(app.store.has_wallets());
    }
    app.handle_input(Command::Back.into());
    assert!(app.modal.is_none() && app.store.has_wallets());
    app.handle_input(Command::Character('d').into());
    app.handle_input(Command::Submit.into());
    assert!(!app.store.has_wallets());
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn test_derive_account_creates_and_selects_sibling_wallet() {
    let (mut app, dir) = test_app("derive_wallet");
    let words = app.wallet_service.generate_mnemonic(12).unwrap();
    let original = app
        .wallet_service
        .import_wallet(
            "MainWallet".to_string(),
            WalletImportKind::MulticoinPhrase {
                words,
                bip39_passphrase: Zeroizing::new(String::new()),
            },
            Some(Zeroizing::new("secret123".to_string())),
        )
        .unwrap();
    let other = app
        .wallet_service
        .create_wallet("OtherWallet".to_string(), app.wallet_service.generate_mnemonic(12).unwrap(), Zeroizing::new(String::new()), None)
        .unwrap();
    app.onboarding = None;
    app.reload_active_wallet_data();
    app.handle_input(Input::from(Command::Character('h')));
    assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, other.id);
    app.handle_input(Input::from(Command::Up));
    assert_eq!(app.portfolio.wallets[app.wallets_selected].id, original.id);
    assert!(app.modal.is_none());
    assert!(app.wallet_service.is_unlocked());

    app.handle_input(Input::new(Command::Character('A'), Modifiers::SHIFT));
    assert!(app.onboarding.is_none());
    assert_eq!(app.store.wallets().len(), 2);

    app.handle_input(Input::from(Command::Character('a')));
    app.handle_input(Input::from(Command::Up));
    app.handle_input(Input::from(Command::Down));
    assert_eq!(app.onboarding.as_ref().unwrap().menu_index, 0);
    app.handle_input(Input::from(Command::Up));
    app.handle_input(Input::from(Command::Submit));

    let state = app.onboarding.as_ref().unwrap();
    assert_eq!(state.mode, OnboardingMode::DeriveWallet);
    assert_eq!(state.name, "MainWallet-1");
    assert_eq!(app.store.wallets().len(), 2);
    app.handle_input(Command::Back.into());
    assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::Menu);
    assert_eq!(app.store.wallets().len(), 2);
    app.handle_input(Command::Submit.into());
    app.handle_input(Command::Submit.into());
    let state = app.onboarding.as_ref().unwrap();
    assert_eq!(state.mode, OnboardingMode::ScanningChains);
    let scan = state.scan.as_ref().unwrap();
    assert_eq!(scan.scope, WalletChainScan::Sibling);
    let supported_chains = Chain::address_based().into_iter().filter(|chain| gem_derivation::supports_sibling_account_derivation(*chain)).collect::<Vec<_>>();
    assert_eq!(scan.statuses.iter().map(|(chain, _)| *chain).collect::<Vec<_>>(), supported_chains);
    assert!(scan.statuses.iter().any(|(chain, _)| *chain == Chain::Monad));
    assert!(!scan.statuses.iter().any(|(chain, _)| *chain == Chain::Ton));
    assert_eq!(app.portfolio.wallets.len(), 3);
    assert_eq!(app.portfolio.wallets[0].name, "MainWallet");
    assert_eq!(app.portfolio.wallets[0].accounts.len(), original.accounts.len());
    let sibling = &app.portfolio.wallets[app.wallets_selected];
    assert_eq!(sibling.name, "MainWallet-1");
    assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, sibling.id);
    assert_eq!(app.store.derived_wallet_origin(&sibling.id).unwrap().source_wallet_id, original.id);
    assert!(app.status_message.as_ref().unwrap().0.starts_with("Created wallet 'MainWallet-1'"));

    let sibling_id = sibling.id.clone();
    assert_eq!(scan.wallet_id, sibling_id);
    assert!(sibling.account(Chain::Monad).is_none());
    let initial_accounts = sibling.accounts.clone();
    let candidates = app.wallet_service.derive_all_chain_accounts(sibling).unwrap();
    let monad = candidates.into_iter().find(|account| account.chain == Chain::Monad).unwrap();
    assert_eq!(gem_derivation::account_index_from_derivation_path(monad.chain, &monad.derivation_path), Some(1));

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(rendered.contains("Checking Sibling Wallet"));
    assert!(rendered.contains("Scanning supported chains for balances"));

    let monad_balance = AssetBalance::new(Chain::Monad.as_asset_id(), 7u32.into());
    app.handle_background(BackgroundEvent::WalletChainsScanned {
        wallet_id: sibling_id.clone(),
        scope: WalletChainScan::Sibling,
        accounts: vec![monad.clone()],
        balances: vec![(monad.address.clone(), monad_balance)],
        prices: HashMap::new(),
        price_errors: HashMap::new(),
        errors: Vec::new(),
    });
    assert!(app.onboarding.is_none());
    assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, sibling_id);
    let saved = app.store.current_wallet().unwrap();
    assert_eq!(saved.account(Chain::Monad), Some(&monad));
    assert!(initial_accounts.iter().all(|account| saved.accounts.contains(account)));
    assert_eq!(app.portfolio.balances[&Chain::Monad.as_asset_id().to_string()].balance.available, 7u32.into());
    assert!(!app.store.wallet_assets(&original.id).contains(&Asset::from_chain(Chain::Monad)));

    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_wallet_groups_scope_statistics_and_persist_after_restart() {
    use ratatui::{Terminal, backend::TestBackend};
    let (mut app, dir) = test_app("wallet_groups");
    let create = |name: &str, chain| {
        app.wallet_service
            .import_wallet(
                name.into(),
                WalletImportKind::SinglePhrase {
                    contract: None,
                    path: String::new(),
                    words: app.wallet_service.generate_mnemonic(12).unwrap(),
                    chain,
                    bip39_passphrase: Zeroizing::new(String::new()),
                },
                Some(Zeroizing::new("wallet-test-password".into())),
            )
            .unwrap()
    };
    let first = create("First", Chain::Solana);
    let second = create("Second", Chain::Ethereum);
    app.onboarding = None;
    app.reload_active_wallet_data();
    let press = |app: &mut App, ch| app.handle_input(Input::from(Command::Character(ch)));
    press(&mut app, 'S');
    assert_eq!(app.statistics.group.account_tracking().1, 2);
    app.handle_input(Command::Back.into());
    press(&mut app, 'h');
    press(&mut app, 'm');
    press(&mut app, 'a');
    app.handle_paste("Savings");
    app.handle_input(Input::from(Command::Submit));
    assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, first.id);
    assert_eq!(app.portfolio.wallets.len(), 1);
    assert!(app.store.set_current_wallet_id(second.id.clone()).is_err());
    assert!(app.send_recipients(Chain::Ethereum).is_empty());
    press(&mut app, 'S');
    assert_eq!(app.statistics.group.account_tracking().1, 1);
    let ethereum = Chain::Ethereum.as_asset_id();
    let solana = Chain::Solana.as_asset_id();
    assert!(app.statistics.asset(&ethereum).is_none());
    assert!(app.statistics.asset(&solana).is_some());
    for key in ['g', 'j', 'l'] {
        press(&mut app, key);
    }
    assert_eq!(app.tab, Tab::Statistics);
    assert_eq!(app.statistics.group.account_tracking().1, 1);
    assert!(app.statistics.asset(&ethereum).is_some());
    assert!(app.statistics.asset(&solana).is_none());
    for key in ['g', 'k', 'l'] {
        press(&mut app, key);
    }
    assert!(app.statistics.asset(&ethereum).is_none());
    assert!(app.statistics.asset(&solana).is_some());
    app.handle_input(Command::Back.into());
    press(&mut app, 'm');
    press(&mut app, 'j');
    press(&mut app, 'a');
    app.handle_paste("Draft");
    app.handle_input(Input::from(Command::Back));
    assert!(matches!(&app.modal, Some(Modal::WalletGroups { names, selected: 1, wallet: Some(wallet) }) if names.len() == 2 && wallet.id == first.id));
    press(&mut app, 'r');
    app.handle_paste(" canceled");
    app.handle_input(Input::from(Command::Back));
    assert!(matches!(&app.modal, Some(Modal::WalletGroups { names, selected: 1, wallet: Some(wallet) }) if names[1] == "Savings" && wallet.id == first.id));
    press(&mut app, 'l');
    assert!(app.portfolio.active_wallet.is_none());
    assert!(app.statistics.rows(&app.display_rate()).is_empty());
    drop(app);

    let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
    let service = Arc::new(WalletService::new(store.clone()).unwrap());
    let network = Arc::new(WalletNetwork::new(store.clone()));
    let mut app = App::new(store, service, network, mpsc::unbounded_channel().0);
    assert_eq!(app.tab, Tab::Wallets);
    assert!(app.onboarding.is_none());
    assert!(matches!(app.lock_password_requirement(), LockPasswordRequirement::VerifyExisting));
    app.handle_paste("incorrect");
    app.handle_input(Input::from(Command::Submit));
    assert!(!app.wallet_service.is_unlocked());
    app.handle_paste("wallet-test-password");
    app.handle_input(Input::from(Command::Submit));
    assert!(app.wallet_service.is_unlocked());
    press(&mut app, 'a');
    app.handle_input(Input::from(Command::Back));
    assert!(app.onboarding.is_none());
    press(&mut app, 'g');
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let text: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(text.contains("Wallet Groups") && text.contains("Main *") && text.contains("Savings"));
    assert!(text.contains("[a] Add  [d] Delete  [r] Rename"));
    press(&mut app, 'j');
    press(&mut app, 'a');
    app.handle_paste("Draft");
    app.handle_input(Input::from(Command::Back));
    assert!(matches!(&app.modal, Some(Modal::WalletGroups { names, selected: 1, wallet: None }) if names.len() == 2));
    press(&mut app, 'r');
    app.handle_paste(" account");
    app.handle_input(Input::from(Command::Submit));
    assert!(matches!(&app.modal, Some(Modal::WalletGroups { names, selected: 1, wallet: None }) if names[1] == "Savings account"));
    press(&mut app, 'h');
    assert!(app.portfolio.wallets.is_empty() && app.modal.is_none());
    press(&mut app, 'g');
    press(&mut app, 'j');
    press(&mut app, 'l');
    assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, first.id);
    press(&mut app, 'S');
    assert_eq!(app.statistics.group.account_tracking().1, 2);
    press(&mut app, 'g');
    press(&mut app, 'k');
    press(&mut app, 'l');
    assert_eq!(app.tab, Tab::Statistics);
    assert_eq!(app.statistics.group.account_tracking().1, 0);
    assert!(app.statistics.rows(&app.display_rate()).is_empty());
    press(&mut app, 'g');
    press(&mut app, 'j');
    press(&mut app, 'd');
    assert!(matches!(&app.modal, Some(Modal::WalletGroups { names, selected: 1, .. }) if names.len() == 2));
    assert!(matches!(&app.status_message, Some((message, true)) if message.contains("empty")));
    press(&mut app, 'k');
    press(&mut app, 'd');
    assert!(matches!(&app.modal, Some(Modal::WalletGroups { names, selected: 0, .. }) if names == &["Savings account"]));
    assert_eq!(app.statistics.group.account_tracking().1, 2);
    assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, first.id);
    let reopened = LocalStore::open(Some(dir.clone())).unwrap();
    assert_eq!(reopened.wallet_groups(), (vec!["Savings account".into()], 0));
    assert_eq!(reopened.active_wallets().len(), 2);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn test_nodes_groups_inactive_chains_by_ecosystem() {
    let (mut app, dir) = test_app("nodes_ecosystems");
    app.onboarding = None;
    app.tab = Tab::Nodes;
    let nodes = [Chain::InternetComputer, Chain::Arc, Chain::Axelar, Chain::Kaspa, Chain::Starknet, Chain::Injective, Chain::Zcash, Chain::ZkSync, Chain::Bitcoin]
        .into_iter()
        .map(|chain| NodeOverview {
            chain,
            active_url: String::new(),
            available_nodes: Vec::new(),
            active_explorer: String::new(),
            available_explorers: Vec::new(),
        })
        .collect();
    app.handle_background(BackgroundEvent::NodesLoaded(nodes));

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 24)).unwrap();
    terminal.draw(|frame| crate::ui::render(frame, &mut app)).unwrap();
    let rendered = terminal.backend().buffer().content.iter().map(|cell| cell.symbol()).collect::<String>();
    let tickers = ["bitcoin", "kaspa", "zcash", "monero", "zksync", "starknet", "arc", "injective", "axelar", "internetcomputer"];
    let positions = tickers.map(|ticker| rendered.find(&format!("({ticker})")).unwrap_or_else(|| panic!("missing {ticker} row")));
    assert!(positions.windows(2).all(|rows| rows[0] < rows[1]));

    let _ = fs::remove_dir_all(dir);
}

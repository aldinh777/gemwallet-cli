use super::*;
use crate::ui;
use number_formatter::BigNumberFormatter;
use serde_json::{Value, json};
use web::Action;

fn networks() -> Vec<String> {
    OnboardingState::key_networks().map(network_label).collect()
}

impl web::Application for App {
    type BackgroundEvent = BackgroundEvent;
    fn should_quit(&self) -> bool {
        self.should_quit
    }
    fn handle_background(&mut self, event: BackgroundEvent) {
        App::handle_background(self, event)
    }
    fn on_tick(&mut self) {
        App::on_tick(self)
    }

    fn view(&self) -> Value {
        let mut view = if let Some(state) = &self.onboarding {
            self.setup_view(state)
        } else if let Some(modal) = &self.modal {
            self.dialog_view(modal)
        } else if self.tab == Tab::Nodes
            && let Some(node) = self.selected_node_overview()
        {
            json!({"page":"nodes","title":network_label(node.chain),"options":node.available_nodes.iter().map(|n| url::Url::parse(&n.url).map(|u|u.origin().ascii_serialization()).unwrap_or_default()).collect::<Vec<_>>(),"active":node.available_nodes.iter().position(|n|n.url==node.active_url),"explorers":node.available_explorers,"explorer":node.active_explorer})
        } else if self.broadcasting {
            json!({"page":"waiting","title":"Broadcasting transaction"})
        } else if let PortfolioScreen::Send { .. } = &self.portfolio_screen {
            let Some(asset) = self.selected_send_asset() else { return json!({"page":"unavailable"}) };
            let recipients = self.send_recipients(asset.chain());
            json!({"page":"send","symbol":asset.symbol,"network":network_label(asset.chain()),"from":self.send.from_address,
                "balance":if self.balances_hidden {String::new()}else{self.format_send_balance(asset)},
                "recipient":self.send.tab().recipient,"amount":self.send.tab().amount,"memo":self.send.memo,
                "recipients":recipients.iter().map(|c|json!([c.name,c.address,c.memo])).collect::<Vec<_>>()})
        } else if let Some(holding) = self.receive_selected_holding() {
            let code = qrcode::QrCode::new(holding.address.as_bytes())
                .ok()
                .map(|code| code.into_colors().into_iter().map(|color| color == qrcode::Color::Dark).collect::<Vec<_>>());
            json!({"page":"receive","symbol":holding.asset.symbol,"network":network_label(holding.asset.chain()),"address":holding.address,"qr":code})
        } else {
            self.dashboard()
        };
        view["wallet"] = json!(self.active_wallet.as_ref().map(|w| &w.name));
        view["locked"] = json!(self.store.has_keys() && !self.wallet_service.is_unlocked());
        if view["page"] == "home" || self.status_message.as_ref().is_some_and(|(_, error)| *error) {
            view["status"] = json!(self.status_message);
        }
        view["busy"] = json!(self.busy_label);
        view
    }

    fn act(&mut self, action: &Action) {
        if self.broadcasting || self.swap_submitting {
            return;
        }
        if !matches!(action.name.as_str(), "back" | "sign" | "signMessage" | "confirmSwap") {
            self.status_message = None;
        }
        if self.tab == Tab::Nodes && self.modal.is_none() {
            match action.name.as_str() {
                "back" => self.tab = Tab::Portfolio,
                "rpc" | "explorer" => {
                    if action.name == "rpc" {
                        self.node_url_index = action.index;
                        self.node_focus = NodeFocus::RpcList;
                    } else {
                        self.node_explorer_index = action.index;
                        self.node_focus = NodeFocus::ExplorerList;
                    }
                    self.handle_nodes_key(KeyCode::Enter.into());
                }
                "addRpc" => {
                    self.node_focus = NodeFocus::RpcList;
                    self.handle_nodes_key(KeyCode::Char('a').into());
                }
                _ => {}
            }
        } else if action.name == "back" {
            self.handle_key(KeyCode::Esc.into());
            if matches!(self.modal, Some(Modal::WalletExport { .. })) {
                self.modal = None;
            }
        } else if self.onboarding.is_some() {
            self.setup_action(action);
        } else if self.modal.is_some() {
            self.dialog_action(action);
        } else if self.is_in_send_view() {
            if action.name == "prepare" {
                let amount = action.field("amount");
                let maximum = action.field("maximum") == "yes";
                if !maximum && (amount.is_empty() || !amount.bytes().all(|b| b.is_ascii_digit() || b == b'.')) {
                    self.set_status("Enter an amount in asset units", true);
                    return;
                }
                *self.send.edit_recipient() = action.field("recipient").trim().to_owned();
                self.send.tab_mut().amount = amount.to_owned();
                self.send.tab_mut().is_max = false;
                if maximum {
                    self.send.tab_mut().amount.clear();
                    self.fill_max_send_amount();
                }
                self.send.memo = action.field("memo").to_owned();
                self.send.priority = if action.field("priority") == "fast" { FeePriority::Fast } else { FeePriority::Normal };
                self.submit_send_form();
            }
        } else {
            self.dashboard_action(action);
        }
    }
}

impl App {
    fn dashboard(&self) -> Value {
        let groups = self.filtered_portfolio_groups();
        let rate = self.display_rate();
        let money = |amount: Option<f64>| {
            if self.balances_hidden {
                "••••".to_owned()
            } else {
                amount.map_or_else(|| "—".to_owned(), |v| rate.balance(v))
            }
        };
        let assets = groups
            .iter()
            .map(|g| {
                let amount = if self.balances_hidden {
                    None
                } else {
                    self.combined_holdings_balance(&g.holdings).and_then(|(n, d)| BigNumberFormatter::plain_value(&n, d).ok())
                };
                let holdings = g
                    .holdings
                    .iter()
                    .map(|h| {
                        json!({"network":network_label(h.asset.chain()),"address":h.address,
                "swap":self.can_swap_from(&h.asset.id,&h.address),"value":money(h.usd_value),"id":h.asset.id.to_string()})
                    })
                    .collect::<Vec<_>>();
                json!({"name":g.display_name,"symbol":g.symbol,"value":money(g.total_usd),"amount":amount,"holdings":holdings,"pinned":g.pinned,
                "usd":if self.balances_hidden {None}else{g.total_usd},"change":money(g.pnl_24h_usd),"price":money(g.representative_price.as_ref().map(|p|p.price))})
            })
            .collect::<Vec<_>>();
        let total = market_totals(groups.iter().filter_map(|g| Some((g.total_usd?, g.pnl_24h_usd))).chain(self.hypercore_portfolio_value(&groups)));
        let contacts = self.store.contacts();
        json!({"page":"home","hidden":self.balances_hidden,"assets":assets,"total":money(total.map(|t|t.0)),"change":money(total.and_then(|t|t.1)),
            "wallets":self.wallets.iter().map(|w|json!({"name":w.name,"kind":format!("{:?}",w.wallet_type),"active":self.active_wallet.as_ref().is_some_and(|a|a.id==w.id)})).collect::<Vec<_>>(),
            "hasKeys":self.store.has_keys(),"watch":self.active_wallet.as_ref().is_some_and(|w|w.wallet_type==WalletType::View),
            "currency":self.display_currency.symbol(),"contacts":contact_addresses(&contacts).map(|(c,a)|json!({"name":c.contact.name,"address":a.address,"network":network_label(a.chain),"memo":a.memo})).collect::<Vec<_>>(),
            "nodes":self.nodes.iter().map(|n|json!({"network":network_label(n.chain),"explorer":n.active_explorer,"count":n.available_nodes.len()})).collect::<Vec<_>>()})
    }

    fn dashboard_action(&mut self, action: &Action) {
        self.tab = Tab::Portfolio;
        self.portfolio_screen = PortfolioScreen::Overview;
        match action.name.as_str() {
            "rename" | "groups" | "moveWallet" | "changePassword" | "signText" | "verifyText" => {
                self.open_wallets();
                if action.index >= self.wallets.len() && !matches!(action.name.as_str(), "groups" | "changePassword") {
                    return;
                }
                self.wallets_selected = action.index;
                if matches!(action.name.as_str(), "signText" | "verifyText") {
                    let wallet = &self.wallets[action.index];
                    let target = if action.name == "signText" { WalletAction::Sign } else { WalletAction::Verify };
                    if WalletAction::options(wallet).contains(&target) {
                        self.modal = Some(target.menu(wallet));
                        self.handle_modal_key(KeyCode::Enter.into());
                    } else {
                        self.set_status("This wallet cannot sign messages", true);
                    }
                    return;
                }
                let key = match action.name.as_str() {
                    "rename" => 'r',
                    "groups" => 'g',
                    "moveWallet" => 'm',
                    _ => 'p',
                };
                self.handle_wallets_key(KeyCode::Char(key).into());
            }
            "wallet" | "addWallet" => {
                self.open_wallets();
                if action.name == "addWallet" {
                    self.handle_wallets_key(KeyCode::Char('a').into());
                } else if action.index < self.wallets.len() {
                    self.wallets_selected = action.index;
                    self.handle_wallets_key(KeyCode::Enter.into());
                }
            }
            "refresh" => self.handle_portfolio_overview_key(KeyCode::Char('r').into()),
            "nodes" if action.index < self.nodes.len() => {
                self.tab = Tab::Nodes;
                self.node_chain_index = action.index;
            }
            "currency" => self.open_display_currency(),
            "visibility" => self.handle_key(KeyCode::Char('V').into()),
            "lock" => self.lock_wallet(),
            "unlock" => self.handle_key(KeyCode::Char('u').into()),
            "chains" => self.handle_portfolio_overview_key(KeyCode::Char('a').into()),
            "token" => self.handle_portfolio_overview_key(KeyCode::Char('t').into()),
            "contact" | "editContact" | "removeContact" => {
                self.contact_selected = action.index;
                self.handle_contacts_key(
                    match action.name.as_str() {
                        "contact" => KeyCode::Char('n'),
                        "editContact" => KeyCode::Enter,
                        _ => KeyCode::Char('d'),
                    }
                    .into(),
                );
            }
            "pin" | "send" | "swap" | "receive" => {
                let groups = self.filtered_portfolio_groups();
                let Some(group) = groups.get(action.index) else { return };
                self.portfolio_selected = action.index;
                if action.name == "pin" {
                    return self.handle_portfolio_overview_key(KeyCode::Char('p').into());
                }
                let Some(index) = group.holdings.iter().position(|h| h.address == action.field("address") && h.asset.id.to_string() == action.field("asset")) else {
                    return;
                };
                self.handle_portfolio_overview_key(KeyCode::Enter.into());
                if let PortfolioScreen::AssetReceive { chain_index, .. } = &mut self.portfolio_screen {
                    *chain_index = index;
                    if action.name == "receive" {
                        return;
                    }
                    self.send = SendFormState::default();
                    self.handle_receive_key(KeyCode::Char(if action.name == "send" { 's' } else { 'w' }).into(), &group.holdings, index);
                }
            }
            _ => {}
        }
    }

    fn setup_view(&self, state: &OnboardingState) -> Value {
        use OnboardingMode::*;
        let mut data = match state.mode {
            Menu => json!({"page":"welcome","derive":state.derivation_source.as_ref().map(|w|&w.name),"existing":self.store.has_wallets()}),
            CreateWallet => json!({"page":"create","sizes":OnboardingState::BIP39_SIZES}),
            CreateShowPhrase => json!({"page":"phrase","words":state.generated_words.as_deref()}),
            VerifyBackup => json!({"page":"backup","position":state.backup_positions.last().map(|i|i+1)}),
            CreateConfirmPassphrase => json!({"page":"extra"}),
            ImportMnemonic if state.reviewing_address => {
                let addresses = match state.preview() {
                    Some(AddressPreview::Single(a)) => vec![a],
                    Some(AddressPreview::Multichain { ethereum, bitcoin, solana }) => vec![ethereum, bitcoin, solana],
                    None => vec![],
                };
                json!({"page":"preview","addresses":addresses})
            }
            ImportMnemonic => json!({"page":"import"}),
            ImportPrivateKey => json!({"page":if state.watch_only{"watch"}else{"key"},"networks":networks()}),
            LockPassword(_) => json!({"page":"password","new":self.lock_password_requirement()==LockPasswordRequirement::CreateNew}),
            ScanningChains => json!({"page":"scanning","counts":state.scan.as_ref().map(WalletChainScanState::counts)}),
            DeriveWallet => json!({"page":"derive"}),
            _ => json!({"page":"unavailable"}),
        };
        data["error"] = json!(state.error);
        data["name"] = json!(state.name);
        data
    }

    fn setup_action(&mut self, action: &Action) {
        use OnboardingMode::*;
        let Some(state) = self.onboarding.as_mut() else { return };
        let secret = || Zeroizing::new(action.field("secret").to_owned());
        match (state.mode, action.name.as_str()) {
            (Menu, "start") if action.index < state.menu_choices().count() => state.menu_index = action.index,
            (CreateWallet, "generate") => {
                let Some(size) = OnboardingState::BIP39_SIZES.iter().position(|n| n.to_string() == action.field("size")) else {
                    return;
                };
                state.name = action.field("name").to_owned();
                state.phrase_size_index = size;
            }
            (CreateShowPhrase, "saved") | (ScanningChains, "continue") => {}
            (VerifyBackup, "verify") => state.backup_answer = secret(),
            (CreateConfirmPassphrase, "extra") => state.bip39_passphrase = secret(),
            (DeriveWallet, "derive") => state.name = action.field("name").to_owned(),
            (ImportMnemonic, "import") if !state.reviewing_address => {
                state.name = action.field("name").to_owned();
                state.phrase_cell = 0;
                state.phrase_words.iter_mut().for_each(|word| *word = Zeroizing::default());
                state.mnemonic_field = ImportMnemonicField::PhraseGrid;
                state.paste_into_grid(action.field("secret"));
                state.bip39_passphrase = Zeroizing::new(action.field("extra").to_owned());
            }
            (ImportMnemonic, "accept") if state.reviewing_address => {}
            (ImportPrivateKey, "key") => {
                let Some(chain) = OnboardingState::key_networks().nth(action.index) else { return };
                state.select_key_network(chain);
                state.name = action.field("name").to_owned();
                state.key_field = ImportKeyField::PrivateKey;
                state.edit_import_key(|v| *v = secret());
                if key_fields(chain).contains(&ImportKeyField::SecondKey) {
                    state.key_field = ImportKeyField::SecondKey;
                    state.edit_import_key(|v| *v = Zeroizing::new(action.field("second").to_owned()));
                }
                state.restore_height = action.field("height").to_owned();
            }
            (LockPassword(_), "password") => {
                state.passphrase = secret();
                state.confirm_passphrase = Zeroizing::new(action.field("confirm").to_owned());
                state.lock_field = LockPasswordField::ConfirmPassword;
            }
            _ => return,
        }
        self.handle_onboarding_key(KeyCode::Enter.into());
    }
}

fn plan_review(app: &App, asset: &Asset, plan: &primitives::UtxoPlan, memo: Option<&str>) -> Value {
    let mut rows = vec![format!("{} · {} ({})", network_label(asset.chain()), asset.name, asset.symbol)];
    for (title, lines) in ui::utxo_sections(app, asset, plan, memo, usize::MAX) {
        if !title.is_empty() {
            rows.push(title.to_owned());
        }
        rows.extend(lines.iter().map(ToString::to_string));
    }
    json!({"page":"review","title":"Review transfer","details":rows})
}

impl App {
    fn dialog_view(&self, modal: &Modal) -> Value {
        match modal {
            Modal::RenameWallet { name, error, .. } | Modal::GroupName { name, error, .. } => json!({"page":"rename","name":name,"error":error}),
            Modal::WalletGroups { names, wallet, .. } => json!({"page":"pick","title":if wallet.is_some(){"Move wallet to group"}else{"Wallet groups"},"choices":names,"groups":true}),
            Modal::ChangeLockPassword { error, .. } => json!({"page":"changePassword","error":error}),
            Modal::PickMessageChain { wallet, action, .. } => {
                let choices = match action {
                    MessageAction::Sign => signing_accounts(wallet).map(|a| format!("{} · {}", network_label(a.chain), a.address)).collect::<Vec<_>>(),
                    MessageAction::Verify => MessageFormat::verification_chains().map(|(c, f)| format!("{} · {}", network_label(c), f.label())).collect(),
                };
                json!({"page":"pick","title":"Choose network","choices":choices})
            }
            Modal::SignMessage { wallet, account, message, .. } => {
                json!({"page":"message","details":ui::signing_summary(&wallet.name,account).iter().map(ToString::to_string).collect::<Vec<_>>(),"message":message,"hint":MessageFormat::for_chain(account.chain).and_then(MessageFormat::input_hint)})
            }
            Modal::ReviewMessage {
                wallet, account, message, error, near_check, ..
            } => {
                json!({"page":"reviewMessage","details":ui::signing_summary(&wallet.name,account).iter().map(ToString::to_string).collect::<Vec<_>>(),"message":message.escape_default().to_string(),"error":error,"pending":near_check.is_some()})
            }
            Modal::MessageSignature { account, signature } => json!({"page":"result","title":"Message signature","details":[account.address,signature]}),
            Modal::VerifyMessage { form, .. } => {
                json!({"page":"verifyMessage","title":network_label(form.chain),"format":form.format.label(),"address":form.address,"message":form.message,"signature":form.signature,"result":form.result.map(|r|match r{Ok(true)=>"Valid signature",Ok(false)=>"Invalid signature",Err(e)=>e})})
            }
            Modal::Unlock { error, pending_action, .. } => json!({"page":"unlock","error":error,"signing":matches!(pending_action,Some(UnlockAction::Send(_)))}),
            Modal::ConfirmSend { prepared } => {
                if let Some(plan) = &prepared.utxo_plan {
                    return plan_review(self, &prepared.asset, plan, prepared.memo.as_deref());
                }
                if let Some((title, lines)) = ui::transfer_review(self, prepared) {
                    json!({"page":"review","title":title,"details":lines.iter().map(ToString::to_string).collect::<Vec<_>>()})
                } else {
                    json!({"page":"unavailable"})
                }
            }
            Modal::AddNode { error, .. } | Modal::MoneroNode { error, .. } => json!({"page":"addRpc","error":error}),
            Modal::CheckingSend(_) => json!({"page":"waiting","title":"Checking transaction"}),
            Modal::SendResult { hashes, chain, .. } => json!({"page":"result","title":"Transaction submitted","network":network_label(*chain),"details":hashes}),
            Modal::ManageChains { filter, .. } => {
                let enabled = self.active_wallet_chains();
                json!({"page":"pick","title":"Manage networks","choices":self.manage_chains_list(filter).iter().map(|c|format!("{}   {}",if enabled.contains(c){"✓"}else{"+"},network_label(*c))).collect::<Vec<_>>()})
            }
            Modal::DisplayCurrency { choices, .. } => json!({"page":"pick","title":"Display currency","choices":choices.iter().map(DisplayCurrency::label).collect::<Vec<_>>() }),
            Modal::AddToken { error, chain_index, .. } => json!({"page":"token","networks":self.token_capable_chains().into_iter().map(network_label).collect::<Vec<_>>(),"index":chain_index,"error":error}),
            Modal::ContactEditor(editor) => {
                json!({"page":"contact","name":editor.name,"address":editor.recipient.address,"description":editor.description,"memo":editor.recipient.memo,"networks":networks(),"index":OnboardingState::key_networks().position(|c|c==editor.recipient.chain),"error":editor.error})
            }
            Modal::RemoveContactAddress { name, .. } => json!({"page":"remove","name":name}),
            Modal::Swap(form) => {
                if let Some(picker) = &form.picker {
                    return json!({"page":"pick","title":picker.title,"choices":picker.labels().map(|(_,group,label)|format!("{} {}",group.unwrap_or_default(),label)).collect::<Vec<_>>()});
                }
                json!({"page":"swap","title":form.title(),"input":form.is_input(),"fields":form.browser_fields(self).into_iter().map(|(field,label,value)|json!([field as usize,label,value])).collect::<Vec<_>>(),"details":form.details(self),"confirm":form.browser_confirmation(),"address":form.recipient_address()})
            }
            Modal::MoneroSend(state) => match state {
                MoneroSendState::Confirm { prepared, .. } => plan_review(self, &Asset::from_chain(Chain::Monero), prepared.plan(), None),
                MoneroSendState::Pending { hash, status, sending } => json!({"page":"result","title":if *sending{"Broadcasting"}else{"Monero transaction"},"details":[gem_encoding::encode_hex(hash),format!("{status:?}")]}),
                _ => json!({"page":"waiting","title":"Processing Monero transfer"}),
            },
            Modal::Monero { restore, error, checking, .. } => json!({"page":"monero","restore":restore,"error":error,"checking":checking}),
            Modal::ResolveSend { details, .. } => json!({"page":"result","title":"Unresolved broadcast","details":[details]}),
            _ => json!({"page":"unavailable"}),
        }
    }

    fn dialog_action(&mut self, action: &Action) {
        use crate::swap::SwapField;
        let name = action.name.as_str();
        let Some(modal) = self.modal.as_mut() else { return };
        match (modal, name) {
            (Modal::RenameWallet { name, .. } | Modal::GroupName { name, .. }, "rename") => *name = action.field("name").to_owned(),
            (Modal::WalletGroups { selected, names, .. }, "pick") if action.index < names.len() => *selected = action.index,
            (Modal::WalletGroups { .. }, "newGroup") => return self.handle_modal_key(KeyCode::Char('a').into()),
            (
                Modal::ChangeLockPassword {
                    current,
                    new_password,
                    confirm_password,
                    focus,
                    ..
                },
                "changePassword",
            ) => {
                *current = Zeroizing::new(action.field("current").to_owned());
                *new_password = Zeroizing::new(action.field("secret").to_owned());
                *confirm_password = Zeroizing::new(action.field("confirm").to_owned());
                *focus = ChangePasswordField::Confirm;
            }
            (Modal::PickMessageChain { selected, .. }, "pick") => *selected = action.index,
            (Modal::SignMessage { message, field, .. }, "message") => {
                *message = action.field("message").to_owned();
                *field = MessageField::Submit;
            }
            (Modal::ReviewMessage { .. }, "signMessage") if action.field("reviewed") == "yes" => {}
            (Modal::VerifyMessage { form, .. }, "verifyMessage") => {
                form.address = action.field("address").to_owned();
                form.message = action.field("message").to_owned();
                form.signature = action.field("signature").to_owned();
                form.field = MessageField::Submit;
            }
            (Modal::Unlock { passphrase, .. }, "unlock") => *passphrase = Zeroizing::new(action.field("secret").to_owned()),
            (Modal::ConfirmSend { .. } | Modal::MoneroSend(MoneroSendState::Confirm { .. }), "sign") if action.field("reviewed") == "yes" => {
                if !self.modal.as_ref().is_some_and(|review| self.dialog_view(review)["page"] == "review") {
                    return;
                }
                self.send.review_complete.set(true);
            }
            (Modal::AddNode { url, .. } | Modal::MoneroNode { url, .. }, "saveRpc") => *url = action.field("url").to_owned(),
            (Modal::ContactEditor(editor), "save") => {
                let Some(chain) = OnboardingState::key_networks().nth(action.index) else { return };
                editor.name = action.field("name").to_owned();
                editor.description = action.field("description").to_owned();
                editor.recipient = ContactRecipient {
                    chain,
                    address: action.field("address").to_owned(),
                    memo: action.field("memo").to_owned(),
                };
                editor.field = ContactField::Save;
            }
            (Modal::RemoveContactAddress { .. }, "remove") => {}
            (Modal::DisplayCurrency { choices, selected, .. }, "pick") if action.index < choices.len() => *selected = action.index,
            (Modal::ManageChains { selected, .. }, "pick") => {
                *selected = action.index;
            }
            (Modal::AddToken { token_address, chain_index, .. }, "token") => {
                *token_address = action.field("address").to_owned();
                *chain_index = action.index;
            }
            (Modal::Monero { restore, .. }, "monero") => *restore = action.field("height").to_owned(),
            (Modal::Swap(form), "pick") => {
                let Some(picker) = form.picker.as_mut() else { return };
                if action.index >= picker.labels().count() {
                    return;
                }
                picker.selected = action.index;
            }
            (Modal::Swap(form), "swapField") if form.is_input() && form.picker.is_none() => {
                let field = match action.index {
                    0 => SwapField::Pay,
                    1 => SwapField::Amount,
                    2 => SwapField::Receive,
                    3 => SwapField::Recipient,
                    4 => SwapField::Provider,
                    5 => SwapField::Slippage,
                    6 => SwapField::Review,
                    _ => return,
                };
                form.select_browser_field(field);
                if matches!(field, SwapField::Amount | SwapField::Slippage) {
                    self.paste_swap_amount(action.field("amount"));
                    return;
                }
            }
            (Modal::Swap(form), "confirmSwap") if form.browser_confirmation().is_some() && action.field("reviewed") == "yes" => {}
            _ => return,
        }
        self.handle_modal_key(KeyCode::Enter.into());
    }
}

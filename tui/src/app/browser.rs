use super::*;
use crate::ui;
use gemstone::config::image::GemImage;
use number_formatter::BigNumberFormatter;
use serde_json::{Value, json};
use web::Action;

const ICON_PREFIX: &str = "data:image/png;base64,";

enum AssetIcon<'a> {
    Bundled(&'a str),
    Remote(String),
}

fn icon_source(id: &AssetId) -> AssetIcon<'_> {
    use primitives::known_assets;
    let Some(token) = &id.token_id else { return AssetIcon::Bundled(id.chain.as_ref()) };
    let token = if primitives::EVMChain::from_chain(id.chain).is_some() {
        gem_evm::ethereum_address_checksum_or_original(token)
    } else {
        token.clone()
    };
    let asset_id = AssetId::token(id.chain, token);
    for (name, ids) in [
        ("usdc", &known_assets::USDC_ASSET_IDS),
        ("usdt", &known_assets::USDT_ASSET_IDS),
        ("usde", &known_assets::USDE_ASSET_IDS),
        ("pyusd", &known_assets::PYUSD_ASSET_IDS),
    ] {
        if ids.contains(&asset_id) {
            return AssetIcon::Bundled(name);
        }
    }
    for (name, asset) in [
        ("wbtc", &known_assets::ETHEREUM_WBTC),
        ("cbbtc", &known_assets::ETHEREUM_CBBTC),
        ("dai", &known_assets::ETHEREUM_DAI),
        ("eurc", &known_assets::ARC_EURC),
    ] {
        if asset.id == asset_id {
            return AssetIcon::Bundled(name);
        }
    }
    AssetIcon::Remote(GemImage::Asset { asset_id }.url())
}

fn asset_icon(id: &AssetId) -> Option<String> {
    match icon_source(id) {
        AssetIcon::Bundled(name) => web::bundled_icon(name),
        AssetIcon::Remote(url) => Some(web::token_icon(&url)),
    }
}

fn verification_options(wallet: &Wallet) -> impl Iterator<Item = (usize, Chain, &str)> {
    MessageFormat::verification_chains().enumerate().flat_map(move |(index, (chain, _))| {
        let mut accounts = wallet.accounts.iter().filter(move |a| a.chain == chain).peekable();
        let external = accounts.peek().is_none().then_some((index, chain, ""));
        accounts.map(move |a| (index, chain, a.address.as_str())).chain(external)
    })
}

fn wallet_icon(pixels: &str) -> Option<String> {
    let rgba = gem_encoding::decode_base64(pixels).ok()?;
    if rgba.len() != 64 * 64 * 4 {
        return None;
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 64, 64);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
        writer.finish().ok()?;
    }
    Some(format!("{ICON_PREFIX}{}", gem_encoding::encode_base64(&bytes)))
}

fn explorer_link(value: &str) -> Option<String> {
    let url = url::Url::parse(value).ok()?;
    (matches!(url.scheme(), "https" | "http") && url.has_host() && url.username().is_empty() && url.password().is_none()).then(|| url.to_string())
}

fn status(state: FetchStatus) -> &'static str {
    match state {
        FetchStatus::Pending => "pending",
        FetchStatus::Failed(_) => "failed",
        FetchStatus::Success => "success",
        FetchStatus::Idle => "idle",
    }
}

fn networks() -> Vec<String> {
    OnboardingState::key_networks().map(network_label).collect()
}

impl WalletAction {
    fn browser_name(&self) -> &'static str {
        match self {
            WalletAction::Seed => "exportSeed",
            WalletAction::PrivateKey => "exportKey",
            WalletAction::Sign => "signText",
            WalletAction::Verify => "verifyText",
        }
    }
}

impl web::Application for App {
    fn token_icons(&self) -> impl Iterator<Item = String> {
        let group = (self.tab == Tab::Statistics).then(|| self.statistics.asset_ids());
        let wallet = if group.is_some() { &[][..] } else { self.assets.as_slice() };
        wallet.iter().map(|asset| &asset.id).chain(group.into_iter().flatten()).filter_map(|id| match icon_source(id) {
            AssetIcon::Bundled(_) => None,
            AssetIcon::Remote(url) => Some(url),
        })
    }

    fn export_values(&self) -> Vec<(&str, &str)> {
        let Some(Modal::ExportSecretReveal {
            kind,
            secret,
            bip39_passphrase,
            seed_visible,
            ..
        }) = &self.modal
        else {
            return Vec::new();
        };
        let mut values = kind.keys(secret);
        if matches!(kind, WalletSecret::SeedPhrase) && *seed_visible {
            values.push(("Seed phrase", secret.as_str()));
            if let Some(extra) = bip39_passphrase {
                values.push(("BIP-39 passphrase", extra.as_str()));
            }
        }
        values
    }

    fn before_reload(&mut self) {
        if matches!(self.modal, Some(Modal::ExportSecretReveal { .. })) {
            self.modal = None;
        }
    }

    type BackgroundEvent = BackgroundEvent;
    fn should_quit(&self) -> bool {
        self.should_quit
    }
    fn handle_background(&mut self, event: BackgroundEvent) {
        let selected = self.receive_selected_holding();
        App::handle_background(self, event);
        if let Some(selected) = selected
            && let Some(position) = self.group_holdings(&selected.asset.symbol).iter().position(|h| h.asset.id == selected.asset.id && h.address == selected.address)
        {
            match &mut self.portfolio_screen {
                PortfolioScreen::AssetReceive { chain_index, .. } | PortfolioScreen::Send { return_chain_index: chain_index, .. } => *chain_index = position,
                PortfolioScreen::Overview => {}
            }
        }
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
        } else if let PortfolioScreen::AssetReceive { chain_index, .. } = self.portfolio_screen {
            self.receive_view(chain_index)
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
    fn receive_view(&self, selected: usize) -> Value {
        let groups = self.filtered_portfolio_groups();
        let Some((index, group)) = groups.iter().enumerate().find(|(_, g)| Some(&g.pin_key) == self.opened_portfolio_group.as_ref()) else {
            return json!({"page":"unavailable"});
        };
        let Some(holding) = group.holdings.get(selected) else { return json!({"page":"unavailable"}) };
        let rate = self.display_rate();
        let hidden = self.balances_hidden;
        let price_for = |h: &ChainHolding| self.prices.get(&h.asset.id.to_string()).or(group.representative_price.as_ref());
        let amount = |qty: &num_bigint::BigUint, asset: &Asset| BigNumberFormatter::plain_value(qty, asset.decimals).unwrap_or_else(|_| "—".into());
        let cards = group
            .holdings
            .iter()
            .map(|h| {
                let chain = h.asset.chain();
                let balance = h.balance.as_ref().filter(|_| !hidden);
                let total = balance.map(|b| amount(&total_asset_quantity(b), &h.asset));
                let value = balance.and_then(|b| asset_usd_value(&h.asset, Some(b), price_for(h))).map(|v| rate.balance(v));
                json!({"id":h.asset.id.to_string(),"token":h.asset.id.token_id,"address":h.address,
                "network":ChainAsset::from_chain(chain).network_name,"kind":ui::address_type_label(self,chain,&h.address),
                "amount":total,"value":value,"status":status(h.balance_status(self))})
            })
            .collect::<Vec<_>>();
        let asset = &holding.asset;
        let price = price_for(holding);
        let balance_status = holding.balance_status(self);
        let mut breakdown = Vec::new();
        if let Some(balance) = holding.balance.as_ref().filter(|_| !hidden) {
            for (label, qty) in receive_components(balance) {
                let value = price
                    .filter(|p| p.price.is_finite() && p.price > 0.0)
                    .and_then(|p| BigNumberFormatter::value_as_f64(qty, asset.decimals).ok().map(|v| rate.balance(v * p.price)));
                breakdown.push(json!([label, amount(qty, asset), value]));
            }
        }
        let account = if asset.chain().requires_local_scan() {
            vec![ui::scan_status(self, holding).to_string()]
        } else {
            let kind = ui::address_type_label(self, asset.chain(), &holding.address);
            ui::receive_account_details(self, holding, kind, holding.balance.as_ref(), &balance_status).iter().map(ToString::to_string).collect()
        };
        let code = qrcode::QrCode::new(holding.address.as_bytes())
            .ok()
            .map(|code| code.into_colors().into_iter().map(|color| color == qrcode::Color::Dark).collect::<Vec<_>>());
        let price_text = ui::format_price_spans(&rate, price).iter().map(|s| s.content.as_ref()).collect::<String>();
        let explorer = self.network.explorer_address_url(asset.chain(), &holding.address).as_deref().and_then(explorer_link);
        let send = self.active_wallet.as_ref().is_some_and(|w| w.wallet_type != WalletType::View) && !self.unsupported_contract(holding);
        json!({"page":"receive","explorer":explorer,"symbol":asset.symbol,"name":asset.name,"address":holding.address,"qr":code,
            "icon":asset_icon(&asset.id),"price":price_text,"priceStatus":status(self.asset_price_status(&asset.id)),
            "index":index,"selected":selected,"cards":cards,"breakdown":breakdown,"account":account,"hidden":hidden,"pinned":group.pinned,
            "send":send,
            "swap":send && self.can_swap_from(&asset.id,&holding.address)})
    }

    fn dashboard(&self) -> Value {
        let statistics = self.tab == Tab::Statistics;
        let groups = if statistics { Vec::new() } else { self.filtered_portfolio_groups() };
        let rate = self.display_rate();
        let money = |amount: Option<f64>| {
            if self.balances_hidden {
                "••••".to_owned()
            } else {
                amount.map_or_else(|| "—".to_owned(), |v| rate.balance(v))
            }
        };
        let change = |value: Option<f64>, pnl: Option<f64>| {
            if self.balances_hidden {
                return None;
            }
            let (amount, percent) = rate.pnl(value?, pnl?)?;
            Some(json!({"amount":rate.signed_pnl(amount),"percent":format!("{percent:+.2}%")}))
        };
        let priced_balance = |group: &PortfolioGroup| group.total_usd.filter(|_| group.holdings.iter().any(|holding| holding.balance.is_some()));
        let assets = groups
            .iter()
            .map(|g| {
                let value = priced_balance(g);
                let amount = if self.balances_hidden {
                    None
                } else {
                    self.combined_holdings_balance(&g.holdings).and_then(|(available, decimals)| {
                        let (staked, frozen, locked, _) = self.combined_holdings_balance_components(&g.holdings);
                        BigNumberFormatter::plain_value(&(available + staked + frozen + locked), decimals).ok()
                    })
                };
                let holdings = g
                    .holdings
                    .iter()
                    .map(|h| {
                        json!({"network":ChainAsset::from_chain(h.asset.chain()).network_name,"kind":ui::address_type_label(self,h.asset.chain(),&h.address),"address":h.address,
                "swap":self.can_swap_from(&h.asset.id,&h.address),"token":h.asset.id.token_id,"id":h.asset.id.to_string()})
                    })
                    .collect::<Vec<_>>();
                let icon = g.holdings.first().and_then(|h| asset_icon(&h.asset.id));
                json!({"native":g.is_native(),"icon":icon,"name":g.display_name,"symbol":g.symbol,"value":money(value),"amount":amount,"holdings":holdings,"pinned":g.pinned,
                "usd":if self.balances_hidden {None}else{value},"change":change(value,g.pnl_24h_usd),
                "priceStatus":status(self.group_price_status(g)),"balanceStatus":status(self.group_balance_status(g)),"price":money(g.representative_price.as_ref().map(|p|p.price))})
            })
            .collect::<Vec<_>>();
        let (summary, total, balances, tokens, pending) = if statistics {
            let rows = self.statistics.rows(&rate);
            let total = market_totals(rows.iter().filter_map(|row| Some((row.usd?, row.pnl_usd()))).chain(self.statistics.hypercore_totals_adjustment()));
            let allocation = rows
                .iter()
                .filter_map(|row| {
                    let usd = row.usd.filter(|usd| !self.balances_hidden && *usd > 0.0)?;
                    Some(json!({"symbol":row.symbol,"icon":asset_icon(&row.id),"value":money(Some(usd)),"usd":usd}))
                })
                .collect::<Vec<_>>();
            let state = status(self.statistics.refresh_status());
            let summary = json!({"group":self.store.current_group_name(),"status":state,"assets":allocation});
            let balances = self.statistics.hypercore_balances.as_ref();
            (summary, total, balances, self.statistics.sorted_hypercore_tokens(&rate), false)
        } else {
            let total = market_totals(groups.iter().filter_map(|g| Some((priced_balance(g)?, g.pnl_24h_usd))).chain(self.hypercore_portfolio_value(&groups)));
            (Value::Null, total, self.hypercore_balances.as_ref(), self.filtered_hypercore_tokens().collect(), self.hypercore_pending)
        };
        let mut subtotal = None;
        let mut partial = balances.is_some_and(|b| b.spot_error.is_some() || b.earn_error.is_some());
        let defi = tokens
            .into_iter()
            .map(|token| {
                let value = token.usd_value();
                if let Some(usd) = value {
                    *subtotal.get_or_insert(0.0) += usd;
                } else {
                    partial = true;
                }
                let amount = token.balance().filter(|_| !self.balances_hidden).map(|v| v.normalized().to_plain_string());
                use primitives::asset_constants::{HYPERCORE_SPOT_HYPE_ASSET_ID, HYPERCORE_SPOT_USDC_ASSET_ID};
                let icon = [(&*HYPERCORE_SPOT_USDC_ASSET_ID, "usdc"), (&*HYPERCORE_SPOT_HYPE_ASSET_ID, "hypercore")]
                    .into_iter()
                    .find(|(id, _)| id.token_components().and_then(|(_, _, index)| index).map(i64::from) == Some(token.index))
                    .and_then(|(_, key)| web::bundled_icon(key));
                json!({"symbol":token.symbol,"icon":icon,"amount":amount,"price":money(token.usd_price()),"value":money(value),
                "change":change(value,token.market_pnl()),"pinned":!statistics && self.portfolio_pins.contains(&format!("defi:{}",token.index))})
            })
            .collect::<Vec<_>>();
        let contacts = self.store.contacts();
        json!({"page":"home","hidden":self.balances_hidden,"assets":assets,"total":money(total.map(|t|t.0)),"change":total.and_then(|(value,pnl)|change(Some(value),pnl)),
            "statistics":summary,"defi":{"tokens":defi,"subtotal":subtotal.map(|value|money(Some(value))),"partial":partial,"pending":pending},
            "wallets":self.wallets.iter().map(|w| {
                let actions = WalletAction::options(w).iter().map(WalletAction::browser_name).collect::<Vec<_>>();
                json!({"name":w.name,"id":w.id.id(),"icon":w.image_url.as_deref().filter(|img|img.starts_with(ICON_PREFIX)),"kind":format!("{:?}",w.wallet_type),"actions":actions,"active":self.active_wallet.as_ref().is_some_and(|a|a.id==w.id)})
            }).collect::<Vec<_>>(),
            "hasKeys":self.store.has_keys(),"watch":self.active_wallet.as_ref().is_some_and(|w|w.wallet_type==WalletType::View),
            "currency":self.display_currency.symbol(),"contacts":contact_addresses(&contacts).map(|(c,a)|json!({"name":c.contact.name,"address":a.address,"network":network_label(a.chain),"memo":a.memo})).collect::<Vec<_>>(),
            "nodes":self.nodes.iter().map(|n|json!({"network":network_label(n.chain),"icon":web::bundled_icon(n.chain.as_ref()),"explorer":n.active_explorer,"count":n.available_nodes.len()})).collect::<Vec<_>>()})
    }

    fn dashboard_action(&mut self, action: &Action) {
        if action.name == "statistics" {
            self.open_secondary_page(Tab::Statistics);
            return;
        }
        if self.tab == Tab::Statistics {
            match action.name.as_str() {
                "refreshStatistics" => return self.refresh_statistics(),
                "visibility" => return self.handle_key(KeyCode::Char('V').into()),
                "portfolio" => {
                    self.tab = Tab::Portfolio;
                    return;
                }
                _ => {}
            }
        }
        self.tab = Tab::Portfolio;
        if action.name != "pin" {
            self.portfolio_screen = PortfolioScreen::Overview;
        }
        match action.name.as_str() {
            "reorder" if action.index < self.wallets.len() => {
                let Ok(target) = action.field("target").parse::<usize>() else { return };
                if target < self.wallets.len() && target != action.index {
                    self.wallets_selected = action.index;
                    self.move_selected_wallet(target);
                }
            }
            "rename" | "deleteWallet" | "groups" | "moveWallet" | "changePassword" | "signText" | "verifyText" | "exportSeed" | "exportKey" => {
                self.open_wallets();
                if action.index >= self.wallets.len() && !matches!(action.name.as_str(), "groups" | "changePassword") {
                    return;
                }
                self.wallets_selected = action.index;
                if matches!(action.name.as_str(), "signText" | "verifyText" | "exportSeed" | "exportKey") {
                    let wallet = &self.wallets[action.index];
                    if let Some(target) = WalletAction::options(wallet).iter().find(|a| a.browser_name() == action.name) {
                        self.modal = Some(target.menu(wallet));
                        self.handle_modal_key(KeyCode::Enter.into());
                    } else {
                        self.set_status("Action unavailable for this wallet", true);
                    }
                    return;
                }
                let key = match action.name.as_str() {
                    "rename" => 'r',
                    "deleteWallet" => 'd',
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
                        if index != 0 {
                            self.spawn_check_starknet_status(false);
                        }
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
            ImportMnemonic => {
                static DICTIONARY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| ('a'..='z').flat_map(|letter| Mnemonic::suggest_limited(&letter.to_string(), None)).collect::<Vec<_>>().join(" "));
                json!({"page":"import","sizes":OnboardingState::BIP39_SIZES,"size":state.active_word_count(),"dictionary":DICTIONARY.as_str()})
            }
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
                state.invalidate_preview();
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
    fn account_choice(&self, wallet: &Wallet, chain: Chain, address: &str) -> Value {
        let info = ChainAsset::from_chain(chain);
        let kind = ui::wallet_address_type_label(self, Some(wallet), chain, address);
        json!({"network":info.network_name,"symbol":info.asset.symbol,"kind":kind,"address":address})
    }

    fn dialog_view(&self, modal: &Modal) -> Value {
        match modal {
            Modal::RenameWallet { wallet, name, error } => json!({"page":"editWallet","name":name,"id":wallet.id.id(),"icon":wallet.image_url.as_deref().filter(|img|img.starts_with(ICON_PREFIX)),"error":error}),
            Modal::GroupName { name, error, .. } => json!({"page":"rename","name":name,"error":error}),
            Modal::WalletGroups { names, wallet, .. } => json!({"page":"pick","title":wallet.as_ref().map(|_| "Move wallet to group"),"choices":names,"groups":true,"active":self.store.wallet_groups().1}),
            Modal::PickPrivateKey { wallet, .. } => {
                let accounts = private_key_options(wallet, &self.store)
                    .map(|kind| match kind {
                        WalletSecret::PrivateKey(a) => self.account_choice(wallet, a.chain, &a.address),
                        WalletSecret::MoneroKeys { address } => self.account_choice(wallet, Chain::Monero, &address),
                        WalletSecret::SeedPhrase | WalletSecret::ImportedPrivateKey(_) => unreachable!(),
                    })
                    .collect::<Vec<_>>();
                json!({"page":"pick","title":"Export private key","accounts":accounts})
            }
            Modal::ExportSecretPrompt { wallet, kind, error, .. } => {
                let details = ui::export_details(wallet, kind).iter().map(ToString::to_string).collect::<Vec<_>>();
                json!({"page":"export","seed":matches!(kind,WalletSecret::SeedPhrase),"details":details,"error":error})
            }
            Modal::ExportSecretReveal {
                wallet, kind, seed_visible, shared_networks, ..
            } => {
                let seed = matches!(kind, WalletSecret::SeedPhrase);
                let networks = shared_networks.iter().copied().map(network_label).collect::<Vec<_>>();
                json!({"page":"reveal","seed":seed,"name":wallet.name,"masked":seed && !seed_visible,"networks":networks})
            }
            Modal::ConfirmDeleteWallet { wallet } => json!({"page":"deleteWallet","name":wallet.name,"id":wallet.id.id(),"hasKey":wallet.wallet_type != WalletType::View}),
            Modal::ChangeLockPassword { error, .. } => json!({"page":"changePassword","error":error}),
            Modal::PickMessageChain { wallet, action, .. } => {
                let accounts = match action {
                    MessageAction::Sign => signing_accounts(wallet).map(|a| self.account_choice(wallet, a.chain, &a.address)).collect::<Vec<_>>(),
                    MessageAction::Verify => verification_options(wallet).map(|(_, chain, address)| self.account_choice(wallet, chain, address)).collect(),
                };
                json!({"page":"pick","title":"Choose network","accounts":accounts})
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
            Modal::SendResult { hashes, chain, explorer_url } => json!({"page":"result","explorer":explorer_url.as_deref().and_then(explorer_link),"title":"Transaction submitted","network":network_label(*chain),"details":hashes}),
            Modal::ManageChains { filter, .. } => {
                let enabled = self.active_wallet_chains();
                let networks = self
                    .manage_chains_list(filter)
                    .into_iter()
                    .map(|chain| {
                        let info = ChainAsset::from_chain(chain);
                        let icon = asset_icon(&info.asset.id);
                        json!({"id":chain.as_ref(),"name":info.network_name,"symbol":info.asset.symbol,"icon":icon,"enabled":enabled.contains(&chain)})
                    })
                    .collect::<Vec<_>>();
                json!({"page":"manageNetworks","networks":networks})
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
            (Modal::PickPrivateKey { wallet, selected }, "pick") if action.index < private_key_options(wallet, &self.store).count() => *selected = action.index,
            (Modal::ExportSecretPrompt { passphrase, .. }, "export") if !action.field("secret").is_empty() && action.field("reviewed") == "yes" => *passphrase = Zeroizing::new(action.field("secret").to_owned()),
            (
                Modal::ExportSecretReveal {
                    kind: WalletSecret::SeedPhrase,
                    seed_visible,
                    ..
                },
                "reveal" | "hide",
            ) if *seed_visible == (name == "hide") => return self.handle_modal_key(KeyCode::Char('s').into()),
            (Modal::ExportSecretReveal { .. }, "done") => {}
            (Modal::ConfirmDeleteWallet { wallet }, "confirmDeleteWallet") if action.field("reviewed") == "yes" && action.field("wallet") == wallet.id.id() => {
                if wallet.wallet_type != WalletType::View && self.wallet_service.verify_passphrase(wallet, Zeroizing::new(action.field("secret").to_owned())).is_err() {
                    self.set_status("Incorrect wallet password", true);
                    return;
                }
            }
            (Modal::RenameWallet { wallet, name, error }, "editWallet") if wallet.id.id() == action.field("wallet") => {
                *name = action.field("name").to_owned();
                if action.field("reset") == "yes" || !action.field("pixels").is_empty() {
                    if self.store.has_keys() && !self.wallet_service.is_unlocked() {
                        *error = Some("Unlock the wallet to change its icon".into());
                        return;
                    }
                    wallet.image_url = if action.field("reset") == "yes" {
                        None
                    } else if let Some(image) = wallet_icon(action.field("pixels")) {
                        Some(image)
                    } else {
                        *error = Some("Invalid wallet icon".into());
                        return;
                    };
                }
            }
            (Modal::GroupName { name, .. }, "rename") => *name = action.field("name").to_owned(),
            (Modal::WalletGroups { selected, names, .. }, "pick") if action.index < names.len() => *selected = action.index,
            (Modal::WalletGroups { selected, names, .. }, "renameGroup" | "deleteGroup") if action.index < names.len() => {
                *selected = action.index;
                return self.handle_modal_key(KeyCode::Char(if name == "renameGroup" { 'r' } else { 'd' }).into());
            }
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
            (
                Modal::PickMessageChain {
                    wallet,
                    action: MessageAction::Sign,
                    selected,
                },
                "pick",
            ) if action.index < signing_accounts(wallet).count() => *selected = action.index,
            (
                Modal::PickMessageChain {
                    wallet,
                    action: MessageAction::Verify,
                    selected,
                },
                "pick",
            ) => {
                let Some((index, _, address)) = verification_options(wallet).nth(action.index) else { return };
                *selected = index;
                let address = address.to_owned();
                self.handle_modal_key(KeyCode::Enter.into());
                if let Some(Modal::VerifyMessage { form, .. }) = &mut self.modal {
                    form.address = address;
                }
                return;
            }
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

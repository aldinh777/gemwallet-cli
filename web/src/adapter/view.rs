use super::*;
use crate::view::{ICON_PREFIX, asset_icon, explorer_link, status};
use gem_keystore::Mnemonic;
use gemstone::services::portfolio::wallet::{asset_usd_value, market_totals, total_asset_quantity};
use number_formatter::BigNumberFormatter;
use wallet_session::display_currency::DisplayCurrency;
use wallet_session::presentation;

fn networks() -> Vec<String> {
    OnboardingState::key_networks().map(network_label).collect()
}

pub(super) trait BrowserView {
    fn receive_view(&self, selected: usize) -> Value;
    fn dashboard(&self) -> Value;
    fn setup_view(&self, state: &OnboardingState) -> Value;
    fn account_choice(&self, wallet: &Wallet, chain: Chain, address: &str) -> Value;
    fn dialog_view(&self, modal: &Modal) -> Value;
}

impl BrowserView for App {
    fn receive_view(&self, selected: usize) -> Value {
        let groups = self.filtered_portfolio_groups();
        let Some((index, group)) = groups
            .iter()
            .enumerate()
            .find(|(_, g)| Some(&g.pin_key) == self.opened_portfolio_group.as_ref())
        else {
            return json!({"page":"unavailable"});
        };
        let Some(holding) = group.holdings.get(selected) else {
            return json!({"page":"unavailable"});
        };
        let rate = self.display_rate();
        let hidden = self.portfolio.balances_hidden;
        let price_for = |h: &ChainHolding| {
            self.portfolio
                .prices
                .get(&h.asset.id.to_string())
                .or(group.representative_price.as_ref())
        };
        let amount = |qty: &num_bigint::BigUint, asset: &Asset| {
            BigNumberFormatter::plain_value(qty, asset.decimals).unwrap_or_else(|_| "—".into())
        };
        let cards = group
            .holdings
            .iter()
            .map(|h| {
                let chain = h.asset.chain();
                let balance = h.balance.as_ref().filter(|_| !hidden);
                let total = balance.map(|b| amount(&total_asset_quantity(b), &h.asset));
                let value = balance.and_then(|b| asset_usd_value(&h.asset, Some(b), price_for(h))).map(|v| rate.balance(v));
                json!({"id":h.asset.id.to_string(),"token":h.asset.id.token_id,"address":h.address,
                "network":ChainAsset::from_chain(chain).network_name,"kind":presentation::address_type_label(self,chain,&h.address),
                "amount":total,"value":value,"status":status(h.balance_status(&self.portfolio,self.monero_error.as_deref()))})
            })
            .collect::<Vec<_>>();
        let asset = &holding.asset;
        let price = price_for(holding);
        let balance_status = holding.balance_status(&self.portfolio, self.monero_error.as_deref());
        let mut breakdown = Vec::new();
        if let Some(balance) = holding.balance.as_ref().filter(|_| !hidden) {
            for (label, qty) in receive_components(balance) {
                let value = price
                    .filter(|p| p.price.is_finite() && p.price > 0.0)
                    .and_then(|p| {
                        BigNumberFormatter::value_as_f64(qty, asset.decimals)
                            .ok()
                            .map(|v| rate.balance(v * p.price))
                    });
                breakdown.push(json!([label, amount(qty, asset), value]));
            }
        }
        let account = if asset.chain().requires_local_scan() {
            vec![presentation::scan_status(self, holding).to_string()]
        } else {
            let kind = presentation::address_type_label(self, asset.chain(), &holding.address);
            presentation::receive_account_details(
                self,
                holding,
                kind,
                holding.balance.as_ref(),
                &balance_status,
            )
            .iter()
            .map(ToString::to_string)
            .collect()
        };
        let code = qrcode::QrCode::new(holding.address.as_bytes())
            .ok()
            .map(|code| {
                code.into_colors()
                    .into_iter()
                    .map(|color| color == qrcode::Color::Dark)
                    .collect::<Vec<_>>()
            });
        let price_text = match rate.market_price(
            price.map(|price| price.price),
            price.map(|price| price.price_change_percentage_24h),
        ) {
            Some((text, Some(change))) => format!("{text} ({change:+.2}%)"),
            Some((text, None)) => format!("{text} (—)"),
            None => "-".to_string(),
        };
        let explorer = self
            .network
            .explorer_address_url(asset.chain(), &holding.address)
            .as_deref()
            .and_then(explorer_link);
        let send = self
            .portfolio
            .active_wallet
            .as_ref()
            .is_some_and(|w| w.wallet_type != WalletType::View)
            && !self.unsupported_contract(holding);
        json!({"page":"receive","explorer":explorer,"symbol":asset.symbol,"name":asset.name,"address":holding.address,"qr":code,
            "icon":asset_icon(&asset.id),"price":price_text,"priceStatus":status(self.portfolio.asset_price_status(&asset.id)),
            "index":index,"selected":selected,"cards":cards,"breakdown":breakdown,"account":account,"hidden":hidden,"pinned":group.pinned,
            "send":send,
            "swap":send && self.can_swap_from(&asset.id,&holding.address)})
    }

    fn dashboard(&self) -> Value {
        let statistics = self.tab == Tab::Statistics;
        let groups = if statistics {
            Vec::new()
        } else {
            self.filtered_portfolio_groups()
        };
        let rate = self.display_rate();
        let money = |amount: Option<f64>| {
            if self.portfolio.balances_hidden {
                "••••".to_owned()
            } else {
                amount.map_or_else(|| "—".to_owned(), |v| rate.balance(v))
            }
        };
        let change = |value: Option<f64>, pnl: Option<f64>| {
            if self.portfolio.balances_hidden {
                return None;
            }
            let (amount, percent) = rate.pnl(value?, pnl?)?;
            Some(json!({"amount":rate.signed_pnl(amount),"percent":format!("{percent:+.2}%")}))
        };
        let priced_balance = |group: &PortfolioGroup| {
            group.total_usd.filter(|_| {
                group
                    .holdings
                    .iter()
                    .any(|holding| holding.balance.is_some())
            })
        };
        let assets = groups
            .iter()
            .map(|g| {
                let value = priced_balance(g);
                let amount = if self.portfolio.balances_hidden {
                    None
                } else {
                    g.combined_balance()
                        .and_then(|(balance, decimals)| BigNumberFormatter::plain_value(&(balance.available + balance.staked + balance.frozen + balance.locked), decimals).ok())
                };
                let holdings = g
                    .holdings
                    .iter()
                    .map(|h| {
                        json!({"network":ChainAsset::from_chain(h.asset.chain()).network_name,"kind":presentation::address_type_label(self,h.asset.chain(),&h.address),"address":h.address,
                "swap":self.can_swap_from(&h.asset.id,&h.address),"token":h.asset.id.token_id,"id":h.asset.id.to_string()})
                    })
                    .collect::<Vec<_>>();
                let icon = g.holdings.first().and_then(|h| asset_icon(&h.asset.id));
                json!({"native":g.is_native(),"icon":icon,"name":g.display_name,"symbol":g.symbol,"value":money(value),"amount":amount,"holdings":holdings,"pinned":g.pinned,
                "usd":if self.portfolio.balances_hidden {None}else{value},"change":change(value,g.pnl_24h_usd),
                "priceStatus":status(self.group_price_status(g)),"balanceStatus":status(self.group_balance_status(g)),"price":money(g.representative_price.as_ref().map(|p|p.price))})
            })
            .collect::<Vec<_>>();
        let (summary, total, balances, tokens, pending) = if statistics {
            let rows = self.statistics.rows(&rate);
            let total = market_totals(
                rows.iter()
                    .filter_map(|row| Some((row.usd?, row.pnl_usd())))
                    .chain(self.statistics.hypercore_totals_adjustment()),
            );
            let allocation = rows
                .iter()
                .filter_map(|row| {
                    let usd = row.usd.filter(|usd| !self.portfolio.balances_hidden && *usd > 0.0)?;
                    Some(json!({"symbol":row.symbol,"icon":asset_icon(&row.id),"value":money(Some(usd)),"usd":usd}))
                })
                .collect::<Vec<_>>();
            let state = status(self.statistics.refresh_status());
            let summary =
                json!({"group":self.store.current_group_name(),"status":state,"assets":allocation});
            let balances = self.statistics.hypercore_balances.as_ref();
            (
                summary,
                total,
                balances,
                self.statistics.sorted_hypercore_tokens(&rate),
                false,
            )
        } else {
            let total = market_totals(
                groups
                    .iter()
                    .filter_map(|g| Some((priced_balance(g)?, g.pnl_24h_usd)))
                    .chain(self.hypercore_portfolio_value(&groups)),
            );
            (
                Value::Null,
                total,
                self.hypercore_balances.as_ref(),
                self.filtered_hypercore_tokens().collect(),
                self.hypercore_pending,
            )
        };
        let mut subtotal = None;
        let mut partial =
            balances.is_some_and(|b| b.spot_error.is_some() || b.earn_error.is_some());
        let defi = tokens
            .into_iter()
            .map(|token| {
                let value = token.usd_value();
                if let Some(usd) = value {
                    *subtotal.get_or_insert(0.0) += usd;
                } else {
                    partial = true;
                }
                let amount = token.balance().filter(|_| !self.portfolio.balances_hidden).map(|v| v.normalized().to_plain_string());
                use primitives::asset_constants::{HYPERCORE_SPOT_HYPE_ASSET_ID, HYPERCORE_SPOT_USDC_ASSET_ID};
                let icon = [(&*HYPERCORE_SPOT_USDC_ASSET_ID, "usdc"), (&*HYPERCORE_SPOT_HYPE_ASSET_ID, "hypercore")]
                    .into_iter()
                    .find(|(id, _)| id.token_components().and_then(|(_, _, index)| index).map(i64::from) == Some(token.index))
                    .and_then(|(_, key)| crate::bundled_icon(key));
                json!({"symbol":token.symbol,"icon":icon,"amount":amount,"price":money(token.usd_price()),"value":money(value),
                "change":change(value,token.market_pnl()),"pinned":!statistics && self.portfolio.pins.contains(&format!("defi:{}",token.index))})
            })
            .collect::<Vec<_>>();
        let contacts = self.store.contacts();
        json!({"page":"home","hidden":self.portfolio.balances_hidden,"assets":assets,"total":money(total.map(|t|t.0)),"change":total.and_then(|(value,pnl)|change(Some(value),pnl)),
            "statistics":summary,"defi":{"tokens":defi,"subtotal":subtotal.map(|value|money(Some(value))),"partial":partial,"pending":pending},
            "wallets":crate::view::wallets(&self.portfolio),
            "hasKeys":self.store.has_keys(),"watch":self.portfolio.active_wallet.as_ref().is_some_and(|w|w.wallet_type==WalletType::View),
            "currency":self.display_currency.symbol(),"contacts":contact_addresses(&contacts).map(|(c,a)|json!({"name":c.contact.name,"address":a.address,"network":network_label(a.chain),"memo":a.memo})).collect::<Vec<_>>(),
            "nodes":self.nodes.iter().map(|n|json!({"network":network_label(n.chain),"icon":crate::bundled_icon(n.chain.as_ref()),"explorer":n.active_explorer,"count":n.available_nodes.len()})).collect::<Vec<_>>()})
    }

    fn setup_view(&self, state: &OnboardingState) -> Value {
        use OnboardingMode::*;
        let mut data = match state.mode {
            Menu => {
                json!({"page":"welcome","derive":state.derivation_source.as_ref().map(|w|&w.name),"existing":self.store.has_wallets()})
            }
            CreateWallet => json!({"page":"create","sizes":OnboardingState::BIP39_SIZES}),
            CreateShowPhrase => json!({"page":"phrase","words":state.generated_words.as_deref()}),
            VerifyBackup => {
                json!({"page":"backup","position":state.backup_positions.last().map(|i|i+1)})
            }
            CreateConfirmPassphrase => json!({"page":"extra"}),
            ImportMnemonic if state.reviewing_address => {
                let addresses = match state.preview() {
                    Some(AddressPreview::Single(a)) => vec![a],
                    Some(AddressPreview::Multichain {
                        ethereum,
                        bitcoin,
                        solana,
                    }) => vec![ethereum, bitcoin, solana],
                    None => vec![],
                };
                json!({"page":"preview","addresses":addresses})
            }
            ImportMnemonic => {
                static DICTIONARY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
                    ('a'..='z')
                        .flat_map(|letter| Mnemonic::suggest_limited(&letter.to_string(), None))
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                json!({"page":"import","sizes":OnboardingState::BIP39_SIZES,"size":state.active_word_count(),"dictionary":DICTIONARY.as_str()})
            }
            ImportPrivateKey => {
                json!({"page":if state.watch_only{"watch"}else{"key"},"networks":networks()})
            }
            LockPassword(_) => {
                json!({"page":"password","new":self.lock_password_requirement()==LockPasswordRequirement::CreateNew})
            }
            ScanningChains => {
                json!({"page":"scanning","counts":state.scan.as_ref().map(WalletChainScanState::counts)})
            }
            DeriveWallet => json!({"page":"derive"}),
            _ => json!({"page":"unavailable"}),
        };
        data["error"] = json!(state.error);
        data["name"] = json!(state.name);
        data
    }

    fn account_choice(&self, wallet: &Wallet, chain: Chain, address: &str) -> Value {
        let info = ChainAsset::from_chain(chain);
        let kind = presentation::wallet_address_type_label(self, Some(wallet), chain, address);
        json!({"network":info.network_name,"symbol":info.asset.symbol,"kind":kind,"address":address})
    }

    fn dialog_view(&self, modal: &Modal) -> Value {
        match modal {
            Modal::History(history) => history_view(self, history),
            Modal::MoneroHistory {
                address,
                transfers,
                selected,
                ..
            } => {
                let scan = self
                    .receive_selected_holding()
                    .map(|holding| presentation::scan_status(self, &holding).to_string());
                let (page, pages, entries) =
                    history_page(transfers.as_deref().unwrap_or_default(), *selected);
                let rows = entries.iter().map(|tx| {
                    json!({"height":tx.height,"fee":presentation::monero_fee(tx),"amount":presentation::monero_net_change(tx),"hash":gem_encoding::encode_hex(tx.transaction)})
                }).collect::<Vec<_>>();
                json!({"page":"history","symbol":"XMR","network":"Monero","address":address,"local":true,
                    "scan":scan,"pageIndex":page,"pageCount":pages,"rows":rows,"error":transfers.as_ref().err()})
            }
            Modal::RenameWallet {
                wallet,
                name,
                error,
            } => {
                json!({"page":"editWallet","name":name,"id":wallet.id.id(),"icon":wallet.image_url.as_deref().filter(|img|img.starts_with(ICON_PREFIX)),"error":error})
            }
            Modal::GroupName { name, error, .. } => {
                json!({"page":"rename","name":name,"error":error})
            }
            Modal::WalletGroups { names, wallet, .. } => {
                json!({"page":"pick","title":wallet.as_ref().map(|_| "Move wallet to group"),"choices":names,"groups":true,"active":self.store.wallet_groups().1})
            }
            Modal::PickPrivateKey { wallet, .. } => {
                let accounts = private_key_options(wallet, &self.store)
                    .map(|kind| match kind {
                        WalletSecret::PrivateKey(a) => {
                            self.account_choice(wallet, a.chain, &a.address)
                        }
                        WalletSecret::MoneroKeys { address } => {
                            self.account_choice(wallet, Chain::Monero, &address)
                        }
                        WalletSecret::SeedPhrase | WalletSecret::ImportedPrivateKey(_) => {
                            unreachable!()
                        }
                    })
                    .collect::<Vec<_>>();
                json!({"page":"pick","title":"Export private key","accounts":accounts})
            }
            Modal::ExportSecretPrompt {
                wallet,
                kind,
                error,
                ..
            } => {
                let details = presentation::export_details(wallet, kind)
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>();
                json!({"page":"export","seed":matches!(kind,WalletSecret::SeedPhrase),"details":details,"error":error})
            }
            Modal::ExportSecretReveal {
                wallet,
                kind,
                seed_visible,
                shared_networks,
                ..
            } => {
                let seed = matches!(kind, WalletSecret::SeedPhrase);
                let networks = shared_networks
                    .iter()
                    .copied()
                    .map(network_label)
                    .collect::<Vec<_>>();
                json!({"page":"reveal","seed":seed,"name":wallet.name,"masked":seed && !seed_visible,"networks":networks})
            }
            Modal::ConfirmDeleteWallet { wallet } => {
                json!({"page":"deleteWallet","name":wallet.name,"id":wallet.id.id(),"hasKey":wallet.wallet_type != WalletType::View})
            }
            Modal::ChangeLockPassword { error, .. } => {
                json!({"page":"changePassword","error":error})
            }
            Modal::PickMessageChain { wallet, action, .. } => {
                let accounts = match action {
                    MessageAction::Sign => signing_accounts(wallet)
                        .map(|a| self.account_choice(wallet, a.chain, &a.address))
                        .collect::<Vec<_>>(),
                    MessageAction::Verify => verification_options(wallet)
                        .map(|(_, chain, address)| self.account_choice(wallet, chain, address))
                        .collect(),
                };
                json!({"page":"pick","title":"Choose network","accounts":accounts})
            }
            Modal::SignMessage {
                wallet,
                account,
                message,
                ..
            } => {
                json!({"page":"message","details":presentation::signing_summary(&wallet.name,account).iter().map(ToString::to_string).collect::<Vec<_>>(),"message":message,"hint":MessageFormat::for_chain(account.chain).and_then(MessageFormat::input_hint)})
            }
            Modal::ReviewMessage {
                wallet,
                account,
                message,
                error,
                near_check,
                ..
            } => {
                json!({"page":"reviewMessage","details":presentation::signing_summary(&wallet.name,account).iter().map(ToString::to_string).collect::<Vec<_>>(),"message":message.escape_default().to_string(),"error":error,"pending":near_check.is_some()})
            }
            Modal::MessageSignature { account, signature } => {
                json!({"page":"result","title":"Message signature","details":[account.address,signature]})
            }
            Modal::VerifyMessage { form, .. } => {
                json!({"page":"verifyMessage","title":network_label(form.chain),"format":form.format.label(),"address":form.address,"message":form.message,"signature":form.signature,"result":form.result.map(|r|match r{Ok(true)=>"Valid signature",Ok(false)=>"Invalid signature",Err(e)=>e})})
            }
            Modal::Unlock {
                error,
                pending_action,
                ..
            } => {
                json!({"page":"unlock","error":error,"signing":matches!(pending_action,Some(UnlockAction::Send(_)))})
            }
            Modal::ConfirmSend { prepared } => {
                if let Some(plan) = &prepared.utxo_plan {
                    return plan_review(self, &prepared.asset, plan, prepared.memo.as_deref());
                }
                if let Some((title, lines)) = presentation::transfer_review(self, prepared) {
                    json!({"page":"review","title":title,"details":lines.iter().map(ToString::to_string).collect::<Vec<_>>()})
                } else {
                    json!({"page":"unavailable"})
                }
            }
            Modal::AddNode { error, .. } | Modal::MoneroNode { error, .. } => {
                json!({"page":"addRpc","error":error})
            }
            Modal::CheckingSend(_) => json!({"page":"waiting","title":"Checking transaction"}),
            Modal::SendResult {
                hashes,
                chain,
                explorer_url,
            } => {
                json!({"page":"result","explorer":explorer_url.as_deref().and_then(explorer_link),"title":"Transaction submitted","network":network_label(*chain),"details":hashes})
            }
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
            Modal::DisplayCurrency { choices, .. } => {
                json!({"page":"pick","title":"Display currency","choices":choices.iter().map(DisplayCurrency::label).collect::<Vec<_>>() })
            }
            Modal::AddToken {
                error, chain_index, ..
            } => {
                json!({"page":"token","networks":self.token_capable_chains().into_iter().map(network_label).collect::<Vec<_>>(),"index":chain_index,"error":error})
            }
            Modal::ContactEditor(editor) => {
                json!({"page":"contact","name":editor.name,"address":editor.recipient.address,"description":editor.description,"memo":editor.recipient.memo,"networks":networks(),"index":OnboardingState::key_networks().position(|c|c==editor.recipient.chain),"error":editor.error})
            }
            Modal::RemoveContactAddress { name, .. } => json!({"page":"remove","name":name}),
            Modal::Swap(form) => {
                if let Some(picker) = &form.picker {
                    return json!({"page":"pick","title":picker.title,"choices":picker.labels().map(|(_,group,label)|format!("{} {}",group.unwrap_or_default(),label)).collect::<Vec<_>>()});
                }
                json!({"page":"swap","title":form.title(),"input":form.is_input(),"fields":form.editable_fields().into_iter().map(|(field,label,value)|json!([field as usize,label,value])).collect::<Vec<_>>(),"details":form.details(self),"confirm":form.confirmation_label(),"address":form.recipient_address()})
            }
            Modal::MoneroSend(state) => match state {
                MoneroSendState::Confirm { prepared, .. } => plan_review(
                    self,
                    &Asset::from_chain(Chain::Monero),
                    prepared.plan(),
                    None,
                ),
                MoneroSendState::Pending {
                    hash,
                    status,
                    sending,
                } => {
                    json!({"page":"result","title":if *sending{"Broadcasting"}else{"Monero transaction"},"details":[gem_encoding::encode_hex(hash),format!("{status:?}")]})
                }
                _ => json!({"page":"waiting","title":"Processing Monero transfer"}),
            },
            Modal::Monero {
                restore,
                error,
                checking,
                ..
            } => json!({"page":"monero","restore":restore,"error":error,"checking":checking}),
            Modal::ResolveSend { details, .. } => {
                json!({"page":"result","title":"Unresolved broadcast","details":[details]})
            }
            _ => json!({"page":"unavailable"}),
        }
    }
}

fn plan_review(app: &App, asset: &Asset, plan: &primitives::UtxoPlan, memo: Option<&str>) -> Value {
    let mut rows = vec![format!(
        "{} · {} ({})",
        network_label(asset.chain()),
        asset.name,
        asset.symbol
    )];
    for (title, lines) in presentation::utxo_sections(app, asset, plan, memo) {
        if !title.is_empty() {
            rows.push(title.to_owned());
        }
        rows.extend(lines.iter().map(ToString::to_string));
    }
    json!({"page":"review","title":"Review transfer","details":rows})
}

fn history_page<T>(rows: &[T], selected: usize) -> (usize, usize, &[T]) {
    let page = selected / HISTORY_PAGE_SIZE;
    let pages = rows.len().div_ceil(HISTORY_PAGE_SIZE);
    let entries = rows.chunks(HISTORY_PAGE_SIZE).nth(page).unwrap_or_default();
    (page, pages, entries)
}

fn history_view(app: &App, history: &TransactionHistory) -> Value {
    let asset = &history.asset;
    let (page, pages, entries) = history_page(&history.rows, history.selected);
    let rows = entries.iter().map(|row| {
        json!({"hash":row.id.hash,"activity":row.activity(),"amount":row.amount(asset),"fee":row.transaction_fee(app),
            "from":row.sender(),"to":row.to,"state":row.state,"timestamp":row.created_at.timestamp()})
    }).collect::<Vec<_>>();
    let (error, result) = match &history.status {
        HistoryStatus::Idle => (None, None),
        HistoryStatus::AlreadySaved => (None, Some(json!({"alreadySaved":true}))),
        HistoryStatus::Failed(message) => (Some(message), None),
        HistoryStatus::Complete {
            matched,
            skipped,
            archive_denied,
        } => (
            None,
            Some(json!({"matched":matched,"skipped":skipped,"archiveDenied":archive_denied})),
        ),
    };
    json!({"page":"history","symbol":asset.symbol,"network":ChainAsset::from_chain(asset.chain()).network_name,
        "address":history.address,"token":asset.token_id(),"pageIndex":page,"pageCount":pages,"rows":rows,"notices":presentation::history_notices(app,history),
        "hashNotice":presentation::history_hash_notice(asset.chain()),"loading":matches!(history.mode,HistoryMode::Loading(_)),"result":result,"error":error})
}

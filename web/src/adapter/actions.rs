use super::*;

pub(super) trait BrowserActions {
    fn dashboard_action(&mut self, action: &Action);
    fn setup_action(&mut self, action: &Action);
    fn dialog_action(&mut self, action: &Action);
}

impl BrowserActions for App {
    fn dashboard_action(&mut self, action: &Action) {
        if action.name == "history" {
            if let Some(holding) = self.receive_selected_holding() {
                self.open_history(&holding);
            }
            return;
        }
        if action.name == "statistics" {
            self.open_secondary_page(Tab::Statistics);
            return;
        }
        if self.tab == Tab::Statistics {
            match action.name.as_str() {
                "refreshStatistics" => return self.refresh_statistics(),
                "visibility" => return self.toggle_balance_visibility(),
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
            "reorder" if action.index < self.portfolio.wallets.len() => {
                let Ok(target) = action.field("target").parse::<usize>() else {
                    return;
                };
                if target < self.portfolio.wallets.len() && target != action.index {
                    self.wallets_selected = action.index;
                    self.move_selected_wallet(target);
                }
            }
            "rename" | "deleteWallet" | "groups" | "moveWallet" | "changePassword" | "signText"
            | "verifyText" | "exportSeed" | "exportKey" => {
                self.open_wallets();
                if action.index >= self.portfolio.wallets.len()
                    && !matches!(action.name.as_str(), "groups" | "changePassword")
                {
                    return;
                }
                self.wallets_selected = action.index;
                if matches!(
                    action.name.as_str(),
                    "signText" | "verifyText" | "exportSeed" | "exportKey"
                ) {
                    let wallet = &self.portfolio.wallets[action.index];
                    if let Some(target) = action.wallet_action(wallet) {
                        self.open_wallet_action(wallet.clone(), target);
                    } else {
                        self.set_status("Action unavailable for this wallet", true);
                    }
                    return;
                }
                match action.name.as_str() {
                    "rename" => self.rename_wallet(),
                    "deleteWallet" => self.confirm_delete_wallet(),
                    "groups" => self.open_wallet_groups(None),
                    "moveWallet" => self.open_wallet_groups(
                        self.portfolio.wallets.get(self.wallets_selected).cloned(),
                    ),
                    "changePassword" => self.change_wallet_password(),
                    _ => {}
                }
            }
            "wallet" | "addWallet" => {
                self.open_wallets();
                if action.name == "addWallet" {
                    self.add_wallet();
                } else if action.index < self.portfolio.wallets.len() {
                    self.wallets_selected = action.index;
                    self.select_wallet();
                }
            }
            "refresh" => self.refresh_portfolio(),
            "nodes" if action.index < self.nodes.len() => {
                self.tab = Tab::Nodes;
                self.node_chain_index = action.index;
            }
            "currency" => self.open_display_currency(),
            "visibility" => self.toggle_balance_visibility(),
            "lock" => self.lock_wallet(),
            "unlock" => self.prompt_unlock(),
            "chains" => self.open_manage_chains(),
            "token" => self.open_add_token(&self.filtered_portfolio_groups()),
            "contact" | "editContact" | "removeContact" => {
                self.contact_selected = action.index;
                self.edit_contact(match action.name.as_str() {
                    "contact" => ContactAction::New,
                    "editContact" => ContactAction::Edit,
                    _ => ContactAction::Remove,
                });
            }
            "pin" | "send" | "swap" | "receive" => {
                let groups = self.filtered_portfolio_groups();
                let Some(group) = groups.get(action.index) else {
                    return;
                };
                self.portfolio_selected = action.index;
                if action.name == "pin" {
                    return self.toggle_portfolio_pin(&groups);
                }
                let Some(index) = group.holdings.iter().position(|h| {
                    h.address == action.field("address")
                        && h.asset.id.to_string() == action.field("asset")
                }) else {
                    return;
                };
                self.open_portfolio_group(&groups);
                if let PortfolioScreen::AssetReceive { chain_index, .. } =
                    &mut self.portfolio_screen
                {
                    *chain_index = index;
                    if action.name == "receive" {
                        if index != 0 {
                            self.spawn_check_starknet_status(false);
                        }
                        return;
                    }
                    self.send = SendFormState::default();
                    let holding = &group.holdings[index];
                    if !self.can_sign_holding(holding) {
                        return;
                    }
                    if action.name == "send" {
                        self.open_receive_send(holding, index);
                    } else if holding.asset.chain() != Chain::Monero
                        && self.can_swap_from(&holding.asset.id, &holding.address)
                    {
                        self.open_swap((holding.asset.id.clone(), holding.address.clone()));
                    }
                }
            }
            _ => {}
        }
    }

    fn setup_action(&mut self, action: &Action) {
        use OnboardingMode::*;
        let Some(state) = self.onboarding.as_mut() else {
            return;
        };
        let secret = || Zeroizing::new(action.field("secret").to_owned());
        match (state.mode, action.name.as_str()) {
            (Menu, "start") if action.index < state.menu_choices().count() => {
                state.menu_index = action.index
            }
            (CreateWallet, "generate") => {
                let Some(size) = OnboardingState::BIP39_SIZES
                    .iter()
                    .position(|n| n.to_string() == action.field("size"))
                else {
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
                state
                    .phrase_words
                    .iter_mut()
                    .for_each(|word| *word = Zeroizing::default());
                state.mnemonic_field = ImportMnemonicField::PhraseGrid;
                state.paste_into_grid(action.field("secret"));
                state.bip39_passphrase = Zeroizing::new(action.field("extra").to_owned());
            }
            (ImportMnemonic, "accept") if state.reviewing_address => {}
            (ImportPrivateKey, "key") => {
                let Some(chain) = OnboardingState::key_networks().nth(action.index) else {
                    return;
                };
                state.select_key_network(chain);
                state.name = action.field("name").to_owned();
                state.key_field = ImportKeyField::PrivateKey;
                state.edit_import_key(|v| *v = secret());
                if key_fields(chain).contains(&ImportKeyField::SecondKey) {
                    state.key_field = ImportKeyField::SecondKey;
                    state.edit_import_key(|v| {
                        *v = Zeroizing::new(action.field("second").to_owned())
                    });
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
        self.submit_form();
    }
    fn dialog_action(&mut self, action: &Action) {
        use wallet_session::swap::SwapField;
        let name = action.name.as_str();
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        if name == "historyPage" {
            let (selected, count) = match modal {
                Modal::History(history) => (&mut history.selected, history.rows.len()),
                Modal::MoneroHistory {
                    selected,
                    transfers: Ok(rows),
                    ..
                } => (selected, rows.len()),
                _ => return,
            };
            if action.index < count.div_ceil(HISTORY_PAGE_SIZE) {
                *selected = action.index * HISTORY_PAGE_SIZE;
            }
            return;
        }
        match (modal, name) {
            (Modal::History(_), "fetchHistory") => return self.fetch_history(None),
            (Modal::History(_), "addHistory") => {
                return self.fetch_history(Some(action.field("hash")));
            }
            (Modal::PickPrivateKey { wallet, selected }, "pick")
                if action.index < private_key_options(wallet, &self.store).count() =>
            {
                *selected = action.index
            }
            (Modal::ExportSecretPrompt { passphrase, .. }, "export")
                if !action.field("secret").is_empty() && action.field("reviewed") == "yes" =>
            {
                *passphrase = Zeroizing::new(action.field("secret").to_owned())
            }
            (
                Modal::ExportSecretReveal {
                    kind: WalletSecret::SeedPhrase,
                    seed_visible,
                    ..
                },
                "reveal" | "hide",
            ) if *seed_visible == (name == "hide") => {
                *seed_visible = name == "reveal";
                return;
            }
            (Modal::ExportSecretReveal { .. }, "done") => {}
            (Modal::ConfirmDeleteWallet { wallet }, "confirmDeleteWallet")
                if action.field("reviewed") == "yes"
                    && action.field("wallet") == wallet.id.id() =>
            {
                if wallet.wallet_type != WalletType::View
                    && self
                        .wallet_service
                        .verify_passphrase(
                            wallet,
                            Zeroizing::new(action.field("secret").to_owned()),
                        )
                        .is_err()
                {
                    self.set_status("Incorrect wallet password", true);
                    return;
                }
            }
            (
                Modal::RenameWallet {
                    wallet,
                    name,
                    error,
                },
                "editWallet",
            ) if wallet.id.id() == action.field("wallet") => {
                *name = action.field("name").to_owned();
                if action.field("reset") == "yes" || !action.field("pixels").is_empty() {
                    if self.store.has_keys() && !self.wallet_service.is_unlocked() {
                        *error = Some("Unlock the wallet to change its icon".into());
                        return;
                    }
                    wallet.image_url = if action.field("reset") == "yes" {
                        None
                    } else if let Some(image) = action.wallet_icon() {
                        Some(image)
                    } else {
                        *error = Some("Invalid wallet icon".into());
                        return;
                    };
                }
            }
            (Modal::GroupName { name, .. }, "rename") => *name = action.field("name").to_owned(),
            (
                Modal::WalletGroups {
                    selected, names, ..
                },
                "pick",
            ) if action.index < names.len() => *selected = action.index,
            (Modal::WalletGroups { names, .. }, "renameGroup" | "deleteGroup" | "newGroup")
                if name == "newGroup" || action.index < names.len() =>
            {
                let Some(Modal::WalletGroups {
                    mut names,
                    mut selected,
                    wallet,
                }) = self.modal.take()
                else {
                    return;
                };
                if name != "newGroup" {
                    selected = action.index;
                }
                if name == "deleteGroup" {
                    self.delete_wallet_group(&mut names, &mut selected);
                    self.modal = Some(Modal::WalletGroups {
                        names,
                        selected,
                        wallet,
                    });
                } else {
                    self.edit_wallet_group(&names, selected, wallet, name == "renameGroup");
                }
                return;
            }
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
                let Some((index, _, address)) = verification_options(wallet).nth(action.index)
                else {
                    return;
                };
                *selected = index;
                let address = address.to_owned();
                self.submit_form();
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
            (Modal::Unlock { passphrase, .. }, "unlock") => {
                *passphrase = Zeroizing::new(action.field("secret").to_owned())
            }
            (
                Modal::ConfirmSend { .. } | Modal::MoneroSend(MoneroSendState::Confirm { .. }),
                "sign",
            ) if action.field("reviewed") == "yes" => {
                if !self
                    .modal
                    .as_ref()
                    .is_some_and(|review| self.dialog_view(review)["page"] == "review")
                {
                    return;
                }
                self.send.review_complete.set(true);
            }
            (Modal::AddNode { url, .. } | Modal::MoneroNode { url, .. }, "saveRpc") => {
                *url = action.field("url").to_owned()
            }
            (Modal::ContactEditor(editor), "save") => {
                let Some(chain) = OnboardingState::key_networks().nth(action.index) else {
                    return;
                };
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
            (
                Modal::DisplayCurrency {
                    choices, selected, ..
                },
                "pick",
            ) if action.index < choices.len() => *selected = action.index,
            (Modal::ManageChains { selected, .. }, "pick") => {
                *selected = action.index;
            }
            (
                Modal::AddToken {
                    token_address,
                    chain_index,
                    ..
                },
                "token",
            ) => {
                *token_address = action.field("address").to_owned();
                *chain_index = action.index;
            }
            (Modal::Monero { restore, .. }, "monero") => {
                *restore = action.field("height").to_owned()
            }
            (Modal::Swap(form), "pick") => {
                let Some(picker) = form.picker.as_mut() else {
                    return;
                };
                if action.index >= picker.labels().count() {
                    return;
                }
                picker.selected = action.index;
            }
            (Modal::Swap(form), "swapField") if form.is_input() && form.picker.is_none() => {
                let Some(field) = SwapField::from_index(action.index) else {
                    return;
                };
                form.focus(field);
                if matches!(field, SwapField::Amount | SwapField::Slippage) {
                    self.paste_swap_amount(action.field("amount"));
                    return;
                }
            }
            (Modal::Swap(form), "confirmSwap")
                if form.confirmation_label().is_some() && action.field("reviewed") == "yes" => {}
            _ => return,
        }
        self.submit_form();
    }
}

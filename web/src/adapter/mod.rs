mod actions;
mod view;

use crate::Action;
use serde_json::{Value, json};

use actions::BrowserActions;
use primitives::{Asset, Chain, ChainAsset, FeePriority, Wallet, WalletType};
use view::BrowserView;
use wallet_session::app::*;
use wallet_session::contacts::{ContactField, ContactRecipient, contact_addresses};
use wallet_session::message::MessageFormat;
use zeroize::Zeroizing;
#[cfg(test)]
mod tests;

const HISTORY_PAGE_SIZE: usize = 20;

fn verification_options(wallet: &Wallet) -> impl Iterator<Item = (usize, Chain, &str)> {
    MessageFormat::verification_chains()
        .enumerate()
        .flat_map(move |(index, (chain, _))| {
            let mut accounts = wallet
                .accounts
                .iter()
                .filter(move |a| a.chain == chain)
                .peekable();
            let external = accounts.peek().is_none().then_some((index, chain, ""));
            accounts
                .map(move |a| (index, chain, a.address.as_str()))
                .chain(external)
        })
}

impl crate::Application for App {
    fn token_icons(&self) -> impl Iterator<Item = String> {
        let group = (self.tab == Tab::Statistics).then(|| self.statistics.group.asset_ids());
        let wallet = if group.is_some() {
            &[][..]
        } else {
            self.portfolio.assets.as_slice()
        };
        wallet
            .iter()
            .map(|asset| &asset.id)
            .chain(group.into_iter().flatten())
            .filter_map(crate::view::remote_icon)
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
            && let Some(position) = self
                .group_holdings(&selected.asset.symbol)
                .iter()
                .position(|h| h.asset.id == selected.asset.id && h.address == selected.address)
        {
            match &mut self.portfolio_screen {
                PortfolioScreen::AssetReceive { chain_index, .. }
                | PortfolioScreen::Send {
                    return_chain_index: chain_index,
                    ..
                } => *chain_index = position,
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
            let Some(asset) = self.selected_send_asset() else {
                return json!({"page":"unavailable"});
            };
            let recipients = self.send_recipients(asset.chain());
            json!({"page":"send","symbol":asset.symbol,"network":network_label(asset.chain()),"from":self.send.from_address,
                "balance":if self.portfolio.balances_hidden {String::new()}else{self.format_send_balance(asset)},
                "recipient":self.send.tab().recipient,"amount":self.send.tab().amount,"memo":self.send.memo,
                "recipients":recipients.iter().map(|c|json!([c.name,c.address,c.memo])).collect::<Vec<_>>()})
        } else if let PortfolioScreen::AssetReceive { chain_index, .. } = self.portfolio_screen {
            self.receive_view(chain_index)
        } else {
            self.dashboard()
        };
        view["wallet"] = json!(self.portfolio.active_wallet.as_ref().map(|w| &w.name));
        view["locked"] = json!(self.store.has_keys() && !self.wallet_service.is_unlocked());
        if view["page"] == "home"
            || self
                .status_message
                .as_ref()
                .is_some_and(|(_, error)| *error)
        {
            view["status"] = json!(self.status_message);
        }
        view["busy"] = json!(self.busy_label);
        view
    }

    fn act(&mut self, action: &Action) {
        if self.lock_if_remembered_unlock_expired() || self.broadcasting || self.swap_submitting {
            return;
        }
        if !matches!(
            action.name.as_str(),
            "back" | "sign" | "signMessage" | "confirmSwap"
        ) {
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
                    self.select_node_option();
                }
                "addRpc" => {
                    self.node_focus = NodeFocus::RpcList;
                    self.open_add_node();
                }
                _ => {}
            }
        } else if action.name == "back" {
            self.navigate_back();
            if matches!(self.modal, Some(Modal::WalletExport { .. })) {
                self.modal = None;
            }
        } else if self.onboarding.is_some() {
            self.setup_action(action);
        } else if self.modal.is_some() {
            self.dialog_action(action);
        } else if self.is_in_send_view() {
            if action.name == "prepare" {
                let amount = match action.transfer_amount() {
                    Ok(value) => value,
                    Err(error) => {
                        self.set_status(error, true);
                        return;
                    }
                };
                let priority = if action.field("priority") == "fast" {
                    FeePriority::Fast
                } else {
                    FeePriority::Normal
                };
                self.prepare_transfer(
                    action.field("recipient"),
                    amount,
                    action.field("memo"),
                    priority,
                );
            }
        } else {
            self.dashboard_action(action);
        }
    }
}

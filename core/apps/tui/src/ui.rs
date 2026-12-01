use gem_keystore::Mnemonic;
use gemstone::address::validate_address;
use number_formatter::BigNumberFormatter;
use primitives::{Asset, Chain, ChainAsset};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, List, ListItem, Paragraph, Row, Table, Wrap};

use crate::app::{App, ImportKeyField, ImportMnemonicField, Modal, OnboardingMode, OnboardingState, SendField, Tab, enabled_chain_set, filtered_chains};

const ACCENT: Color = Color::Cyan;
const SUCCESS: Color = Color::Green;
const WARN: Color = Color::Yellow;
const DANGER: Color = Color::Red;
const MUTED: Color = Color::DarkGray;

pub fn render(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if let Some(onboarding) = &app.onboarding {
        render_onboarding(frame, area, onboarding, !app.wallets.is_empty());
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Length(3), Constraint::Min(10), Constraint::Length(2)])
        .split(area);

    render_header(frame, chunks[0], app);
    render_tabs(frame, chunks[1], app);

    match app.tab {
        Tab::Portfolio => render_portfolio(frame, chunks[2], app),
        Tab::Receive => render_receive(frame, chunks[2], app),
        Tab::Send => render_send(frame, chunks[2], app),
        Tab::History => render_history(frame, chunks[2], app),
        Tab::Nodes => render_nodes(frame, chunks[2], app),
        Tab::Wallets => render_wallets(frame, chunks[2], app),
    }

    render_footer(frame, chunks[3], app);

    if let Some(modal) = &app.modal {
        render_modal(frame, area, app, modal);
    }
}

fn render_header(frame: &mut Frame, area: Rect, app: &App) {
    let wallet_text = app
        .active_wallet
        .as_ref()
        .map(|wallet| format!("{} ({:?}, {} chains)", wallet.name, wallet.wallet_type, wallet.accounts.len()))
        .unwrap_or_else(|| "No wallet selected".to_string());

    let (lock_text, lock_color) = if app.wallet_service.is_unlocked() { (" UNLOCKED ", SUCCESS) } else { (" LOCKED [u] ", WARN) };

    let line = Line::from(vec![
        Span::styled(" GEM WALLET ", Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        Span::styled(wallet_text, Style::default().add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        Span::styled(lock_text, Style::default().fg(Color::Black).bg(lock_color).add_modifier(Modifier::BOLD)),
    ]);

    let block = Block::default().borders(Borders::ALL).border_style(Style::default().fg(MUTED));
    frame.render_widget(Paragraph::new(line).block(block), area);
}

fn render_tabs(frame: &mut Frame, area: Rect, app: &App) {
    let spans: Vec<Span> = Tab::ALL
        .iter()
        .flat_map(|tab| {
            let style = if *tab == app.tab {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            vec![Span::styled(format!(" {} ", tab.label()), style), Span::raw("  ")]
        })
        .collect();

    let block = Block::default().borders(Borders::ALL).border_style(Style::default().fg(MUTED));
    frame.render_widget(Paragraph::new(Line::from(spans)).block(block), area);
}

fn render_footer(frame: &mut Frame, area: Rect, app: &App) {
    let mut spans = Vec::new();
    if let Some(busy) = &app.busy_label {
        spans.push(Span::styled(format!(" [BUSY] {busy}  "), Style::default().fg(WARN).add_modifier(Modifier::BOLD)));
    }
    if let Some((msg, is_error)) = &app.status_message {
        let color = if *is_error { DANGER } else { SUCCESS };
        spans.push(Span::styled(msg.as_str(), Style::default().fg(color)));
        spans.push(Span::raw("  |  "));
    }
    spans.push(Span::styled("[1-6] Tabs  [?] Help  [L] Lock  [q] Quit", Style::default().fg(MUTED)));

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_portfolio(frame: &mut Frame, area: Rect, app: &App) {
    let chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(6)]).split(area);

    let filter_label = if app.portfolio_filtering {
        format!("Filter (typing): {}_", app.portfolio_filter)
    } else if app.portfolio_filter.is_empty() {
        "[/] Filter  [r] Refresh  [c] Chains  [t] Add Token  [Enter/s] Send  [v] Receive  [h] History".to_string()
    } else {
        format!("Filter: '{}' ([/] edit, [Esc] clear)  |  [r] Refresh", app.portfolio_filter)
    };
    let bar = Paragraph::new(filter_label).block(Block::default().borders(Borders::ALL).title("Portfolio Actions"));
    frame.render_widget(bar, chunks[0]);

    let assets = app.filtered_assets();
    let header = Row::new(vec!["Asset", "Chain", "Balance", "Address"]).style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));

    let rows: Vec<Row> = assets
        .iter()
        .enumerate()
        .map(|(index, asset)| {
            let chain = asset.chain();
            let network = ChainAsset::from_chain(chain).network_name;
            let balance = app.format_balance(asset);
            let address = app.active_wallet.as_ref().and_then(|wallet| wallet.account(chain)).map(|account| account.address.clone()).unwrap_or_default();

            let style = if index == app.portfolio_selected {
                Style::default().bg(Color::DarkGray).fg(Color::White).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };

            Row::new(vec![Cell::from(format!("{} ({})", asset.symbol, asset.name)), Cell::from(network), Cell::from(balance), Cell::from(address)]).style(style)
        })
        .collect();

    let table = Table::new(rows, [Constraint::Percentage(22), Constraint::Percentage(18), Constraint::Percentage(22), Constraint::Percentage(38)])
        .header(header)
        .block(Block::default().borders(Borders::ALL).title(format!("Assets ({})", assets.len())));

    frame.render_widget(table, chunks[1]);
}

fn render_receive(frame: &mut Frame, area: Rect, app: &App) {
    let chunks = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Length(28), Constraint::Min(30)]).split(area);

    let accounts = app.active_wallet.as_ref().map(|w| w.accounts.as_slice()).unwrap_or(&[]);
    let items: Vec<ListItem> = accounts
        .iter()
        .enumerate()
        .map(|(idx, account)| {
            let title = ChainAsset::from_chain(account.chain).network_name;
            let style = if idx == app.receive_chain_index {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(format!(" {title} ({})", account.chain)).style(style)
        })
        .collect();
    frame.render_widget(List::new(items).block(Block::default().borders(Borders::ALL).title("Chains [j/k]")), chunks[0]);

    let mut lines = Vec::new();
    if let Some(chain) = app.receive_selected_chain()
        && let Some(wallet) = &app.active_wallet
        && let Some(account) = wallet.account(chain)
    {
        let network_name = ChainAsset::from_chain(chain).network_name;
        lines.push(Line::from(Span::styled(format!("Receive on {network_name} ({chain})"), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))));
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled("Address: ", Style::default().fg(MUTED)),
            Span::styled(account.address.as_str(), Style::default().add_modifier(Modifier::BOLD)),
        ]));
        if let Some(url) = app.network.explorer_address_url(chain, &account.address) {
            lines.push(Line::from(vec![Span::styled("Explorer: ", Style::default().fg(MUTED)), Span::raw(url)]));
        }
        lines.push(Line::from(Span::styled("Press [y] to copy address (OSC 52)", Style::default().fg(SUCCESS))));
        lines.push(Line::from(""));
        for qr_line in app.receive_qr_lines() {
            lines.push(Line::from(qr_line));
        }
    } else {
        lines.push(Line::from("No account available."));
    }

    frame.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Receive Address & QR")), chunks[1]);
}

fn render_send(frame: &mut Frame, area: Rect, app: &App) {
    let Some(asset) = app.selected_send_asset() else {
        frame.render_widget(Paragraph::new("No assets available in this wallet.").block(Block::default().borders(Borders::ALL).title("Send")), area);
        return;
    };

    let chain = asset.chain();
    let balance = app.format_balance(asset);
    let recipient_valid = !app.send.recipient.trim().is_empty() && validate_address(app.send.recipient.trim(), chain);
    let recipient_badge = if app.send.recipient.trim().is_empty() {
        Span::styled(" (enter address)", Style::default().fg(MUTED))
    } else if recipient_valid {
        Span::styled(" [VALID]", Style::default().fg(SUCCESS).add_modifier(Modifier::BOLD))
    } else {
        Span::styled(" [INVALID]", Style::default().fg(DANGER).add_modifier(Modifier::BOLD))
    };

    let row_style = |field: SendField| {
        if app.send.focused == field {
            Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        }
    };

    let lines = vec![
        Line::from(Span::styled("Send Transaction  (Tab / Up / Down to navigate, Space / Left / Right to cycle)", Style::default().fg(MUTED))),
        Line::from(""),
        Line::from(vec![
            Span::styled(" Asset     : ", row_style(SendField::Asset)),
            Span::raw(format!(" {} ({}) on {}  |  Available: {} {}", asset.symbol, asset.name, chain, balance, asset.symbol)),
        ]),
        Line::from(""),
        Line::from(vec![Span::styled(" Recipient : ", row_style(SendField::Recipient)), Span::raw(format!(" {}", app.send.recipient)), recipient_badge]),
        Line::from(""),
        Line::from(vec![
            Span::styled(" Amount    : ", row_style(SendField::Amount)),
            Span::raw(format!(" {} {}{}", app.send.amount, asset.symbol, if app.send.is_max { " [MAX]" } else { "" })),
            Span::styled("   (Ctrl+M for Max)", Style::default().fg(MUTED)),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(" Memo/Tag  : ", row_style(SendField::Memo)),
            Span::raw(format!(" {}", if app.send.memo.is_empty() { "<optional>" } else { app.send.memo.as_str() })),
        ]),
        Line::from(""),
        Line::from(vec![Span::styled(" Fee Speed : ", row_style(SendField::Priority)), Span::raw(format!(" {:?}", app.send.priority))]),
        Line::from(""),
        Line::from(vec![Span::styled(
            " [ Review & Prepare Transaction (Enter) ] ",
            if app.send.focused == SendField::Submit {
                Style::default().fg(Color::Black).bg(SUCCESS).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(SUCCESS).add_modifier(Modifier::BOLD)
            },
        )]),
    ];

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Send")), area);
}

fn render_history(frame: &mut Frame, area: Rect, app: &App) {
    let chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(8)]).split(area);

    let chain_label = app
        .history_selected_chain()
        .map(|chain| {
            format!(
                "Chain: {} ({})   [Left/Right] Switch Chain   [r] Fetch On-Chain History   [y] Copy Explorer Link",
                ChainAsset::from_chain(chain).network_name,
                chain
            )
        })
        .unwrap_or_else(|| "No chains".to_string());
    frame.render_widget(Paragraph::new(chain_label).block(Block::default().borders(Borders::ALL).title("Transaction History")), chunks[0]);

    let body = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(55), Constraint::Percentage(45)]).split(chunks[1]);

    let txs = app.visible_transactions();
    let header = Row::new(vec!["Direction", "Amount", "State", "Hash"]).style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = txs
        .iter()
        .enumerate()
        .map(|(index, tx)| {
            let decimals = app
                .assets
                .iter()
                .find(|asset| asset.id == tx.asset_id)
                .map(|asset| asset.decimals)
                .unwrap_or_else(|| Asset::from_chain(tx.asset_id.chain).decimals);
            let amount = BigNumberFormatter::plain_value(&tx.value, decimals).unwrap_or_else(|_| tx.value.to_string());
            let style = if index == app.history_selected {
                Style::default().bg(Color::DarkGray).fg(Color::White).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Row::new(vec![
                Cell::from(format!("{:?}", tx.direction)),
                Cell::from(amount),
                Cell::from(format!("{:?}", tx.state)),
                Cell::from(shorten_mid(tx.hash(), 8, 6)),
            ])
            .style(style)
        })
        .collect();

    let table = Table::new(rows, [Constraint::Percentage(22), Constraint::Percentage(26), Constraint::Percentage(20), Constraint::Percentage(32)])
        .header(header)
        .block(Block::default().borders(Borders::ALL).title(format!("Transactions ({})", txs.len())));
    frame.render_widget(table, body[0]);

    let detail_lines = if let Some(tx) = txs.get(app.history_selected).copied() {
        let chain = tx.asset_id.chain;
        let native = Asset::from_chain(chain);
        let decimals = app.assets.iter().find(|asset| asset.id == tx.asset_id).map(|asset| asset.decimals).unwrap_or(native.decimals);
        let amount = BigNumberFormatter::plain_value(&tx.value, decimals).unwrap_or_else(|_| tx.value.to_string());
        let fee = BigNumberFormatter::plain_value(&tx.fee, native.decimals).unwrap_or_else(|_| tx.fee.to_string());
        let explorer = app.network.explorer_tx_url(chain, tx.hash()).unwrap_or_else(|| "-".to_string());

        vec![
            Line::from(format!("Hash      : {}", tx.hash())),
            Line::from(format!("Chain     : {chain}")),
            Line::from(format!("Type      : {:?}", tx.transaction_type)),
            Line::from(format!("State     : {:?}", tx.state)),
            Line::from(format!("Direction : {:?}", tx.direction)),
            Line::from(format!("Amount    : {amount}")),
            Line::from(format!("Fee       : {fee} {}", native.symbol)),
            Line::from(format!("From      : {}", tx.from)),
            Line::from(format!("To        : {}", tx.to)),
            Line::from(format!("Memo      : {}", tx.memo.as_deref().unwrap_or("-"))),
            Line::from(format!("Time      : {}", tx.created_at)),
            Line::from(""),
            Line::from(Span::styled("Explorer URL ([y] copy):", Style::default().fg(ACCENT))),
            Line::from(explorer),
        ]
    } else {
        vec![Line::from("No transactions cached yet. Press [r] to fetch from RPC.")]
    };

    frame.render_widget(Paragraph::new(detail_lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Details")), body[1]);
}

fn render_nodes(frame: &mut Frame, area: Rect, app: &App) {
    let chunks = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(35), Constraint::Percentage(65)]).split(area);

    let chain_items: Vec<ListItem> = app
        .nodes
        .iter()
        .enumerate()
        .map(|(index, overview)| {
            let selected = index == app.node_chain_index;
            let style = if selected && !app.node_focus_urls {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else if selected {
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(format!(" {} ({})", ChainAsset::from_chain(overview.chain).network_name, overview.chain)).style(style)
        })
        .collect();

    frame.render_widget(List::new(chain_items).block(Block::default().borders(Borders::ALL).title("Chains [Tab]")), chunks[0]);

    let mut url_items = Vec::new();
    if let Some(overview) = app.nodes.get(app.node_chain_index) {
        for (index, node) in overview.available_nodes.iter().enumerate() {
            let active = node.url == overview.active_url;
            let prefix = if active { "*" } else { " " };
            let latency = app.node_checks.get(&node.url).map(|check| format!(" [block #{}, {}ms]", check.latest_block.unwrap_or(0), check.latency_ms)).unwrap_or_default();
            let selected = index == app.node_url_index;
            let style = if selected && app.node_focus_urls {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else if active {
                Style::default().fg(SUCCESS)
            } else {
                Style::default()
            };
            url_items.push(ListItem::new(format!(" {prefix} {}{}", node.url, latency)).style(style));
        }
    }

    frame.render_widget(
        List::new(url_items).block(Block::default().borders(Borders::ALL).title("RPC Endpoints ([Enter] select, [t] test, [a] add, [d] delete)")),
        chunks[1],
    );
}

fn render_wallets(frame: &mut Frame, area: Rect, app: &App) {
    let chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(6)]).split(area);

    frame.render_widget(
        Paragraph::new("[Enter] Switch & Unlock   [n] Create New   [i] Import   [e] Export Secret   [x] Delete   [L] Lock").block(Block::default().borders(Borders::ALL).title("Wallet Management")),
        chunks[0],
    );

    let active_id = app.active_wallet.as_ref().map(|w| &w.id);
    let items: Vec<ListItem> = app
        .wallets
        .iter()
        .enumerate()
        .map(|(index, wallet)| {
            let marker = if Some(&wallet.id) == active_id { "*" } else { " " };
            let style = if index == app.wallets_selected {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else if Some(&wallet.id) == active_id {
                Style::default().fg(SUCCESS)
            } else {
                Style::default()
            };
            ListItem::new(format!(" {marker} {}  |  {:?}  |  {} chains", wallet.name, wallet.wallet_type, wallet.accounts.len())).style(style)
        })
        .collect();

    frame.render_widget(
        List::new(items).block(Block::default().borders(Borders::ALL).title(format!("Wallets ({})  |  Data: {}", app.wallets.len(), app.store.data_dir().display()))),
        chunks[1],
    );
}

fn render_onboarding(frame: &mut Frame, area: Rect, state: &OnboardingState, can_cancel: bool) {
    let box_area = centered_rect(78, 78, area);
    frame.render_widget(Clear, box_area);

    let mut lines = vec![Line::from(Span::styled("GEM WALLET TUI - SETUP", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))), Line::from("")];

    match state.mode {
        OnboardingMode::Menu => {
            let words_label = if state.word_count_24 { "24 words" } else { "12 words" };
            let items = [
                format!("Create New Multicoin Wallet ({words_label})   [press w to toggle 12/24]"),
                "Import Recovery Phrase (12/24 words)".to_string(),
                "Import Single-Chain Private Key".to_string(),
            ];
            for (index, item) in items.iter().enumerate() {
                let style = if index == state.menu_index {
                    Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                lines.push(Line::from(Span::styled(format!("  {item}  "), style)));
                lines.push(Line::from(""));
            }
            lines.push(Line::from(Span::styled(if can_cancel { "[Enter] Continue  [Esc] Cancel" } else { "[Enter] Continue  [q] Quit" }, Style::default().fg(MUTED))));
        }
        OnboardingMode::CreateShowPhrase => {
            lines.push(Line::from(Span::styled(
                "Write down your recovery phrase offline. Never share it with anyone.",
                Style::default().fg(WARN).add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));
            if let Some(words) = &state.generated_words {
                for chunk_idx in (0..words.len()).step_by(3) {
                    let row: Vec<String> = (chunk_idx..(chunk_idx + 3).min(words.len())).map(|i| format!("{:>2}. {:<14}", i + 1, words[i])).collect();
                    lines.push(Line::from(Span::styled(row.join("  "), Style::default().add_modifier(Modifier::BOLD))));
                }
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("[Enter / Space] I have backed up this phrase -> Set Lock Password   [Esc] Back", Style::default().fg(SUCCESS))));
        }
        OnboardingMode::CreateConfirmPassphrase => {
            lines.push(Line::from("Set a new local lock password to encrypt your keystore on disk (min 6 chars):"));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled(" Lock Password      : ", if !state.pass_confirm_focused { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() }),
                Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" Confirm Password   : ", if state.pass_confirm_focused { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() }),
                Span::raw(format!(" {}", "*".repeat(state.confirm_passphrase.len()))),
            ]));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("[Tab] Switch field  [Enter] Create Wallet  [Esc] Back", Style::default().fg(MUTED))));
        }
        OnboardingMode::ImportMnemonic => {
            let word_count = state.phrase_input.split_whitespace().count();
            let valid_words = state.phrase_input.split_whitespace().filter(|w| Mnemonic::is_valid_word(w)).count();
            let phrase_ok = Mnemonic::is_valid(state.phrase_input.as_str());
            let selected_chain = Chain::all()[state.chain_index];
            let field_style = |f: ImportMnemonicField| {
                if state.mnemonic_field == f { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() }
            };
            lines.push(Line::from(vec![Span::styled(" Wallet Name        : ", field_style(ImportMnemonicField::Name)), Span::raw(format!(" {}", state.name))]));
            lines.push(Line::from(vec![
                Span::styled(" Mode               : ", field_style(ImportMnemonicField::Kind)),
                Span::raw(if state.multicoin { " Multicoin (all chains)" } else { " Single chain" }),
            ]));
            if !state.multicoin {
                lines.push(Line::from(vec![
                    Span::styled(" Chain              : ", field_style(ImportMnemonicField::Chain)),
                    Span::raw(format!(" {} ({selected_chain})", ChainAsset::from_chain(selected_chain).network_name)),
                ]));
            }
            lines.push(Line::from(vec![
                Span::styled(" Recovery Phrase    : ", field_style(ImportMnemonicField::Phrase)),
                Span::raw(format!(
                    " {} ({valid_words}/{word_count} valid words{})",
                    "*".repeat(state.phrase_input.len().min(32)),
                    if phrase_ok { ", checksum OK" } else { "" }
                )),
            ]));
            lines.push(Line::from(Span::styled(" New local lock password (encrypts this computer's keystore; not a BIP-39 passphrase):", Style::default().fg(MUTED))));
            lines.push(Line::from(vec![
                Span::styled(" Lock Password      : ", field_style(ImportMnemonicField::Passphrase)),
                Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" Confirm Password   : ", field_style(ImportMnemonicField::ConfirmPassphrase)),
                Span::raw(format!(" {}", "*".repeat(state.confirm_passphrase.len()))),
            ]));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("[Tab] Next field  [Left/Right] Toggle mode/chain  [Enter] Import  [Esc] Back", Style::default().fg(MUTED))));
        }
        OnboardingMode::ImportPrivateKey => {
            let selected_chain = Chain::all()[state.chain_index];
            let field_style = |f: ImportKeyField| {
                if state.key_field == f { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() }
            };
            lines.push(Line::from(vec![Span::styled(" Wallet Name        : ", field_style(ImportKeyField::Name)), Span::raw(format!(" {}", state.name))]));
            lines.push(Line::from(vec![
                Span::styled(" Chain              : ", field_style(ImportKeyField::Chain)),
                Span::raw(format!(" {} ({selected_chain})", ChainAsset::from_chain(selected_chain).network_name)),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" Private Key        : ", field_style(ImportKeyField::PrivateKey)),
                Span::raw(format!(" {}", "*".repeat(state.key_input.len().min(32)))),
            ]));
            lines.push(Line::from(Span::styled(" New local lock password (encrypts this computer's keystore file):", Style::default().fg(MUTED))));
            lines.push(Line::from(vec![
                Span::styled(" Lock Password      : ", field_style(ImportKeyField::Passphrase)),
                Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" Confirm Password   : ", field_style(ImportKeyField::ConfirmPassphrase)),
                Span::raw(format!(" {}", "*".repeat(state.confirm_passphrase.len()))),
            ]));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("[Tab] Next field  [Left/Right] Cycle chain  [Enter] Import  [Esc] Back", Style::default().fg(MUTED))));
        }
    }

    if let Some(error) = &state.error {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(format!("Error: {error}"), Style::default().fg(DANGER).add_modifier(Modifier::BOLD))));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(ACCENT)).title("Onboarding")),
        box_area,
    );
}

fn render_modal(frame: &mut Frame, area: Rect, app: &App, modal: &Modal) {
    let box_area = centered_rect(72, 72, area);
    frame.render_widget(Clear, box_area);

    match modal {
        Modal::Help => {
            let lines = vec![
                Line::from(Span::styled("Keyboard Shortcuts", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from("1-6       Switch tabs (Portfolio, Receive, Send, History, Nodes, Wallets)"),
                Line::from("j/k, ↑/↓  Move selection"),
                Line::from("r         Refresh balances or transaction history"),
                Line::from("/         Filter assets (Portfolio) or chains (Manage Chains)"),
                Line::from("c / t     Manage chains / Add custom token (Portfolio)"),
                Line::from("y         Copy address, explorer URL, or tx hash (OSC 52)"),
                Line::from("L / C-l   Lock wallet immediately (clears lock password from memory)"),
                Line::from("u         Unlock wallet"),
                Line::from("q / C-c   Quit"),
                Line::from(""),
                Line::from(Span::styled("[Esc / Enter] Close", Style::default().fg(MUTED))),
            ];
            frame.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Help")), box_area);
        }
        Modal::Unlock { passphrase, error, .. } => {
            let mut lines = vec![
                Line::from(Span::styled("Unlock Wallet Keystore", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from(vec![Span::raw("Lock Password: "), Span::styled("*".repeat(passphrase.len()), Style::default().add_modifier(Modifier::BOLD))]),
                Line::from(""),
                Line::from(Span::styled("[Enter] Unlock   [Esc] Browse Locked", Style::default().fg(MUTED))),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Unlock")), box_area);
        }
        Modal::ConfirmSend { prepared } => {
            let amount = BigNumberFormatter::plain_value(&prepared.value, prepared.asset.decimals).unwrap_or_else(|_| prepared.value.to_string());
            let fee_asset = Asset::from_chain(prepared.chain);
            let fee = BigNumberFormatter::plain_value(&prepared.load_data.fee.fee, fee_asset.decimals).unwrap_or_else(|_| prepared.load_data.fee.fee.to_string());
            let lines = vec![
                Line::from(Span::styled("Confirm Transaction", Style::default().fg(WARN).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from(format!("Chain   : {}", prepared.chain)),
                Line::from(format!("Asset   : {} ({})", prepared.asset.symbol, prepared.asset.name)),
                Line::from(format!("From    : {}", prepared.from_address)),
                Line::from(format!("To      : {}", prepared.to_address)),
                Line::from(format!("Amount  : {} {}", amount, prepared.asset.symbol)),
                Line::from(format!("Fee     : {} {} ({:?})", fee, fee_asset.symbol, prepared.fee_priority)),
                Line::from(format!("Memo    : {}", prepared.memo.as_deref().unwrap_or("-"))),
                Line::from(""),
                Line::from(Span::styled("[Enter / y] Sign & Broadcast   [Esc / n] Cancel", Style::default().fg(SUCCESS))),
            ];
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: false })
                    .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(WARN)).title("Review Transfer")),
                box_area,
            );
        }
        Modal::SendResult { chain, hashes, explorer_url } => {
            let mut lines = vec![
                Line::from(Span::styled("Transaction Broadcasted!", Style::default().fg(SUCCESS).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from(format!("Chain: {chain}")),
            ];
            for hash in hashes {
                lines.push(Line::from(format!("Tx Hash: {hash}")));
            }
            if let Some(url) = explorer_url {
                lines.push(Line::from(""));
                lines.push(Line::from(format!("Explorer: {url}")));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("[y] Copy Link (OSC 52)   [Enter / Esc] Close", Style::default().fg(MUTED))));
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Broadcast Success")), box_area);
        }
        Modal::ManageChains { filter, filtering, selected } => {
            let chains = filtered_chains(filter);
            let enabled = enabled_chain_set(app.active_wallet.as_ref());
            let chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(5)]).split(box_area);

            let top = if *filtering {
                format!("Filter (typing): {filter}_")
            } else {
                format!("Filter: '{filter}'  ([/] filter, [Space/Enter] toggle, [Esc] close)")
            };
            frame.render_widget(Paragraph::new(top).block(Block::default().borders(Borders::ALL).title("Manage Chains")), chunks[0]);

            let items: Vec<ListItem> = chains
                .iter()
                .enumerate()
                .map(|(idx, chain)| {
                    let check = if enabled.contains(chain) { "[x]" } else { "[ ]" };
                    let style = if idx == *selected {
                        Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
                    } else if enabled.contains(chain) {
                        Style::default().fg(SUCCESS)
                    } else {
                        Style::default()
                    };
                    ListItem::new(format!(" {check} {} ({chain})", ChainAsset::from_chain(*chain).network_name)).style(style)
                })
                .collect();
            frame.render_widget(List::new(items).block(Block::default().borders(Borders::ALL)), chunks[1]);
        }
        Modal::AddToken {
            chain_index,
            token_address,
            focus_address,
            error,
        } => {
            let chains = app.token_capable_chains();
            let chain_label = chains.get(*chain_index).map(|chain| format!("{} ({chain})", ChainAsset::from_chain(*chain).network_name)).unwrap_or_else(|| "None".to_string());
            let mut lines = vec![
                Line::from("Lookup & Add Token (ERC-20 / SPL / Jetton / etc.)"),
                Line::from(""),
                Line::from(vec![
                    Span::styled(" Chain   : ", if !*focus_address { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() }),
                    Span::raw(format!(" {chain_label}  [Left/Right]")),
                ]),
                Line::from(vec![
                    Span::styled(" Address : ", if *focus_address { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() }),
                    Span::raw(format!(" {token_address}")),
                ]),
                Line::from(""),
                Line::from(Span::styled("[Tab] Switch field   [Enter] Lookup & Add   [Esc] Cancel", Style::default().fg(MUTED))),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Add Custom Token")), box_area);
        }
        Modal::AddNode { chain, url, error } => {
            let mut lines = vec![
                Line::from(format!("Add Custom RPC Endpoint for {chain}")),
                Line::from(""),
                Line::from(format!("URL: {url}")),
                Line::from(""),
                Line::from(Span::styled("[Enter] Save & Select   [Esc] Cancel", Style::default().fg(MUTED))),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Custom RPC")), box_area);
        }
        Modal::ExportSecretPrompt { wallet, passphrase, error } => {
            let mut lines = vec![
                Line::from(Span::styled(format!("Re-enter lock password to export secret for '{}'", wallet.name), Style::default().fg(WARN).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from(format!("Lock Password: {}", "*".repeat(passphrase.len()))),
                Line::from(""),
                Line::from(Span::styled("[Enter] Reveal   [Esc] Cancel", Style::default().fg(MUTED))),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Export Secret")), box_area);
        }
        Modal::ExportSecretReveal { wallet_name, secret } => {
            let lines = vec![
                Line::from(Span::styled(format!("SECRET FOR '{wallet_name}' — KEEP OFFLINE"), Style::default().fg(DANGER).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from(secret.as_str()),
                Line::from(""),
                Line::from(Span::styled("[Enter / Esc] Clear from screen & close", Style::default().fg(MUTED))),
            ];
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: false })
                    .alignment(Alignment::Left)
                    .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(DANGER)).title("Secret Material")),
                box_area,
            );
        }
        Modal::ConfirmDeleteWallet { wallet } => {
            let lines = vec![
                Line::from(Span::styled(format!("Delete wallet '{}' ({})?", wallet.name, wallet.id), Style::default().fg(DANGER).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from("This removes the local keystore file and cached wallet state."),
                Line::from(""),
                Line::from(Span::styled("[y / Enter] Delete   [n / Esc] Cancel", Style::default().fg(MUTED))),
            ];
            frame.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Confirm Delete")), box_area);
        }
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage((100 - percent_y) / 2), Constraint::Percentage(percent_y), Constraint::Percentage((100 - percent_y) / 2)])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage((100 - percent_x) / 2), Constraint::Percentage(percent_x), Constraint::Percentage((100 - percent_x) / 2)])
        .split(vertical[1])[1]
}

fn shorten_mid(text: &str, head: usize, tail: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= head + tail + 3 {
        return text.to_string();
    }
    let prefix: String = chars[..head].iter().collect();
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    format!("{prefix}...{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::WalletNetwork;
    use crate::storage::LocalStore;
    use crate::wallet_service::WalletService;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::fs;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::sync::mpsc;
    use zeroize::Zeroizing;

    #[tokio::test]
    async fn test_render_all_tabs_with_test_backend() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_ui_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let words = wallet_service.generate_mnemonic(12).unwrap();
        wallet_service.create_wallet("Test".to_string(), words, Zeroizing::new("passphrase123".to_string())).unwrap();
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);

        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        for tab in Tab::ALL {
            app.tab = tab;
            terminal.draw(|frame| render(frame, &app)).unwrap();
        }
        app.modal = Some(Modal::Help);
        terminal.draw(|frame| render(frame, &app)).unwrap();

        let _ = fs::remove_dir_all(dir);
    }
}

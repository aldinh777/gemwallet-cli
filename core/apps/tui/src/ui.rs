use gem_keystore::Mnemonic;
use gemstone::address::validate_address;
use number_formatter::currency::add_thousands_separator;
use number_formatter::{BigNumberFormatter, Decimal, Rounding, ValueFormatter, ValueStyle};
use primitives::{Asset, AssetBalance, Chain, ChainAsset, Price};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState, Wrap};

use crate::app::{
    App, ChangePasswordField, CreateSecretField, ImportKeyField, ImportMnemonicField, LockPasswordRequirement, Modal, OnboardingMode, OnboardingState, PortfolioGroup, PortfolioScreen, SendField, Tab, asset_usd_value, enabled_chain_set,
    portfolio_totals,
};

const ACCENT: Color = Color::Cyan;
const SUCCESS: Color = Color::Green;
const WARN: Color = Color::Yellow;
const DANGER: Color = Color::Red;
const MUTED: Color = Color::DarkGray;

pub fn render(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    if let Some(onboarding) = &app.onboarding {
        render_onboarding(frame, area, onboarding, !app.wallets.is_empty(), app.lock_password_requirement());
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Length(3), Constraint::Min(10), Constraint::Length(2)])
        .split(area);

    render_header(frame, chunks[0], app);
    render_tabs(frame, chunks[1], app);

    match app.tab {
        Tab::Portfolio => match app.portfolio_screen.clone() {
            PortfolioScreen::Overview => render_portfolio(frame, chunks[2], app),
            PortfolioScreen::AssetReceive { symbol, chain_index } => render_receive(frame, chunks[2], app, &symbol, chain_index),
            PortfolioScreen::Send { .. } => render_send(frame, chunks[2], app),
            PortfolioScreen::History { .. } => render_history(frame, chunks[2], app),
        },
        Tab::Nodes => render_nodes(frame, chunks[2], app),
        Tab::Wallets => render_wallets(frame, chunks[2], app),
    }

    render_footer(frame, chunks[3], app);

    if let Some(Modal::ManageChains { filter, filtering, selected }) = &app.modal {
        let chains = app.manage_chains_list(filter);
        let enabled = enabled_chain_set(app.active_wallet.as_ref());
        render_manage_chains_modal(frame, area, filter, *filtering, *selected, &chains, &enabled, &mut app.scroll.manage_chains);
    } else if let Some(modal) = &app.modal {
        render_modal(frame, area, app, modal);
    }
}

fn render_stateful_list(frame: &mut Frame, area: Rect, list: List<'_>, selected: usize, len: usize, state: &mut ListState) {
    state.select((len > 0).then_some(selected.min(len.saturating_sub(1))));
    frame.render_stateful_widget(list, area, state);
}

fn render_stateful_table(frame: &mut Frame, area: Rect, table: Table<'_>, selected: usize, len: usize, state: &mut TableState) {
    state.select((len > 0).then_some(selected.min(len.saturating_sub(1))));
    frame.render_stateful_widget(table, area, state);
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
    spans.push(Span::styled("[1-3] Tabs  [?] Help  [L] Lock  [q] Quit", Style::default().fg(MUTED)));

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_portfolio(frame: &mut Frame, area: Rect, app: &mut App) {
    let chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(6)]).split(area);

    let filter_label = if app.portfolio_filtering {
        format!("Filter (typing): {}_", app.portfolio_filter)
    } else if app.portfolio_filter.is_empty() {
        "[/] Filter  [Enter] Open  [r] Refresh  [c] Chains  [t] Add Token  [x] Remove".to_string()
    } else {
        format!("Filter: '{}' ([/] edit, [Esc] clear)  |  [Enter] Open  [r] Refresh", app.portfolio_filter)
    };
    let bar = Paragraph::new(filter_label).block(Block::default().borders(Borders::ALL).title("Portfolio Actions"));
    frame.render_widget(bar, chunks[0]);

    let (table, group_len) = {
        let groups = app.filtered_portfolio_groups();
        let header = Row::new(vec!["Asset", "Chain", "Balance", "USD Price", "USD Balance"]).style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));

        let rows: Vec<Row> = groups
            .iter()
            .enumerate()
            .map(|(index, group)| {
                let first_chain = group.holdings[0].asset.chain();
                let same_chain = group.holdings.iter().all(|holding| holding.asset.chain() == first_chain);
                let chain_label = if group.holdings.len() == 1 {
                    ChainAsset::from_chain(first_chain).network_name
                } else if same_chain {
                    format!("{} ({} addrs)", ChainAsset::from_chain(first_chain).network_name, group.holdings.len())
                } else {
                    format!("{} chains", group.holdings.len())
                };
                let balance_text = match app.combined_holdings_balance(&group.holdings) {
                    Some((total, decimals)) => format_unit_amount(Some(&total), decimals),
                    None => "-".to_string(),
                };

                let price_cell = format_usd_price_cell(group.representative_price.as_ref());
                let usd_balance_text = group.total_usd.map(format_usd_balance).unwrap_or_else(|| "-".to_string());

                let style = if index == app.portfolio_selected {
                    Style::default().bg(Color::DarkGray).fg(Color::White).add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };

                Row::new(vec![
                    Cell::from(format!("{} ({})", group.symbol, group.display_name)),
                    Cell::from(chain_label),
                    Cell::from(balance_text),
                    price_cell,
                    Cell::from(usd_balance_text),
                ])
                .style(style)
            })
            .collect();

        let title_line = portfolio_title(&groups, &app.prices);
        let table = Table::new(
            rows,
            [Constraint::Percentage(20), Constraint::Percentage(15), Constraint::Percentage(20), Constraint::Percentage(25), Constraint::Percentage(20)],
        )
        .header(header)
        .block(Block::default().borders(Borders::ALL).title(title_line));
        (table, groups.len())
    };

    render_stateful_table(frame, chunks[1], table, app.portfolio_selected, group_len, &mut app.scroll.portfolio);
}

fn format_portfolio_unit_balance(balance: Option<&AssetBalance>, decimals: u32) -> String {
    format_unit_amount(balance.map(|b| &b.balance.available), decimals)
}

fn format_unit_amount(raw: Option<&num_bigint::BigUint>, decimals: u32) -> String {
    let Some(raw) = raw else {
        return "-".to_string();
    };
    if *raw == num_bigint::BigUint::from(0u32) {
        return "0".to_string();
    }
    let Ok(decimal) = BigNumberFormatter::decimal_value(raw, decimals) else {
        return "0".to_string();
    };
    let min_unit = Decimal::new(1, 4);
    if decimal < min_unit {
        return "<0.0001".to_string();
    }
    let truncated = decimal.with_scale_round(4, Rounding::Down).normalized().to_plain_string();
    add_thousands_separator(&truncated, ',', '.')
}

fn format_usd_balance(usd_value: f64) -> String {
    if !usd_value.is_finite() || usd_value < 0.0 {
        return "-".to_string();
    }
    if usd_value == 0.0 {
        return "$0.00".to_string();
    }
    if usd_value < 0.01 {
        return "<$0.01".to_string();
    }
    let Ok(decimal) = format!("{usd_value:.12}").parse::<Decimal>() else {
        return "-".to_string();
    };
    let plain = decimal.with_scale_round(2, Rounding::Down).with_scale(2).to_plain_string();
    format!("${}", add_thousands_separator(&plain, ',', '.'))
}

fn format_price_spans(price: Option<&Price>) -> Vec<Span<'static>> {
    let Some(price) = price.filter(|p| p.price.is_finite() && p.price > 0.0) else {
        return vec![Span::raw("-")];
    };

    let price_text = ValueFormatter::format_f64_currency(ValueStyle::Auto, price.price, "$");
    let pct = price.price_change_percentage_24h;
    let color = if pct > 0.0 {
        SUCCESS
    } else if pct < 0.0 {
        DANGER
    } else {
        MUTED
    };

    vec![Span::raw(format!("{price_text} ")), Span::styled(format!("({pct:+.2}%)"), Style::default().fg(color))]
}

fn format_usd_price_cell(price: Option<&Price>) -> Cell<'static> {
    Cell::from(Line::from(format_price_spans(price)))
}

fn format_pnl_span_parts(pnl_usd: f64, pct: f64) -> (String, Color) {
    let color = if pct > 0.0 || pnl_usd > 0.0 {
        SUCCESS
    } else if pct < 0.0 || pnl_usd < 0.0 {
        DANGER
    } else {
        MUTED
    };

    let abs_usd = format_usd_balance(pnl_usd.abs());
    let signed_usd = if pnl_usd > 0.0 {
        format!("+{abs_usd}")
    } else if pnl_usd < 0.0 {
        format!("-{abs_usd}")
    } else {
        abs_usd
    };
    let text = format!("({signed_usd} {pct:+.2}%)");
    (text, color)
}

fn portfolio_title(groups: &[PortfolioGroup], prices: &std::collections::HashMap<String, Price>) -> Line<'static> {
    let mut spans = vec![Span::raw(format!("Assets ({})", groups.len()))];
    if let Some((total_usd, total_pnl)) = portfolio_totals(groups, prices) {
        let total_text = format_usd_balance(total_usd);
        let prev = total_usd - total_pnl;
        let pct = if prev > 0.0 { (total_pnl / prev) * 100.0 } else { 0.0 };
        let (pnl_text, pnl_color) = format_pnl_span_parts(total_pnl, pct);
        spans.push(Span::raw(format!("  |  Total: {total_text} ")));
        spans.push(Span::styled(pnl_text, Style::default().fg(pnl_color).add_modifier(Modifier::BOLD)));
    }
    Line::from(spans)
}

fn render_receive(frame: &mut Frame, area: Rect, app: &mut App, symbol: &str, chain_index: usize) {
    let outer = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(6)]).split(area);
    let action_bar = Paragraph::new("[j/k] Select Chain  [Enter] Send  [h] Fetch History  [r] Refresh  [y] Copy Address  [x] Remove  [Esc] Back").block(Block::default().borders(Borders::ALL).title(format!("Receive — {symbol}")));
    frame.render_widget(action_bar, outer[0]);

    let chunks = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Length(42), Constraint::Min(30)]).split(outer[1]);

    let holdings = app.group_holdings(symbol);
    let selected_idx = chain_index.min(holdings.len().saturating_sub(1));
    let holding_len = holdings.len();
    let multi_same_chain = holdings.iter().any(|h| holdings.iter().filter(|other| other.asset.chain() == h.asset.chain()).count() > 1);

    let items: Vec<ListItem> = holdings
        .iter()
        .enumerate()
        .map(|(idx, holding)| {
            let chain = holding.asset.chain();
            let network = ChainAsset::from_chain(chain).network_name;
            let label = if multi_same_chain { format!("{network} ({})", shorten_mid(&holding.address, 6, 4)) } else { network };
            let key = holding.asset.id.to_string();
            let balance = app.holding_balance(&holding.asset, &holding.address);
            let price = app.prices.get(&key).or_else(|| app.group_representative_price(symbol));
            let unit_text = format_portfolio_unit_balance(balance, holding.asset.decimals);
            let usd_text = asset_usd_value(&holding.asset, balance, price).map(format_usd_balance).unwrap_or_else(|| "-".to_string());
            let style = if idx == selected_idx {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(format!(" {label}  {unit_text} {} ({usd_text})", holding.asset.symbol)).style(style)
        })
        .collect();

    render_stateful_list(
        frame,
        chunks[0],
        List::new(items).block(Block::default().borders(Borders::ALL).title(format!("Chains ({holding_len}) [j/k]"))),
        selected_idx,
        holding_len,
        &mut app.scroll.receive_chains,
    );

    let mut lines = Vec::new();
    if let Some(holding) = holdings.get(selected_idx) {
        let asset = &holding.asset;
        let chain = asset.chain();
        let network_name = ChainAsset::from_chain(chain).network_name;
        let key = asset.id.to_string();
        let balance = app.holding_balance(asset, &holding.address);
        let price = app.prices.get(&key).or_else(|| app.group_representative_price(symbol));
        let unit_text = app.format_balance_for(asset, &holding.address);
        let usd_text = asset_usd_value(asset, balance, price).map(format_usd_balance).unwrap_or_else(|| "-".to_string());

        lines.push(Line::from(Span::styled(
            format!("Receive {} on {network_name} ({chain})", asset.symbol),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));

        let mut price_spans = vec![Span::styled("Price   : ", Style::default().fg(MUTED))];
        price_spans.extend(format_price_spans(price));
        lines.push(Line::from(price_spans));

        lines.push(Line::from(vec![
            Span::styled("Balance : ", Style::default().fg(MUTED)),
            Span::styled(format!("{unit_text} {}  |  {usd_text}", asset.symbol), Style::default().add_modifier(Modifier::BOLD)),
        ]));
        lines.push(Line::from(vec![
            Span::styled("Address : ", Style::default().fg(MUTED)),
            Span::styled(holding.address.as_str(), Style::default().add_modifier(Modifier::BOLD)),
        ]));
        if let Some(url) = app.network.explorer_address_url(chain, &holding.address) {
            lines.push(Line::from(vec![Span::styled("Explorer: ", Style::default().fg(MUTED)), Span::raw(url)]));
        }
        lines.push(Line::from(Span::styled("[y] Copy Address   [Enter] Send   [h] Fetch History", Style::default().fg(SUCCESS))));
        lines.push(Line::from(""));
        for qr_line in app.receive_qr_lines() {
            lines.push(Line::from(qr_line));
        }
    } else {
        lines.push(Line::from("No active chain account available."));
    }

    frame.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Address, Balance & QR")), chunks[1]);
}

fn render_send(frame: &mut Frame, area: Rect, app: &App) {
    let Some(asset) = app.selected_send_asset() else {
        frame.render_widget(Paragraph::new("No assets available in this wallet.").block(Block::default().borders(Borders::ALL).title("Send")), area);
        return;
    };

    let chain = asset.chain();
    let balance = app.format_send_balance(asset);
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
        Line::from(Span::styled("Send Transaction  (Tab / Up / Down to navigate, Esc to go back)", Style::default().fg(MUTED))),
        Line::from(""),
        Line::from(vec![
            Span::styled(" Asset     : ", Style::default().fg(MUTED)),
            Span::raw(format!(" {} ({}) on {}  |  Available: {} {}", asset.symbol, asset.name, chain, balance, asset.symbol)),
        ]),
        Line::from(""),
        Line::from(vec![Span::styled(" Recipient : ", row_style(SendField::Recipient)), Span::raw(format!(" {}", app.send.recipient)), recipient_badge]),
        Line::from(""),
        Line::from(vec![
            Span::styled(" Amount    : ", row_style(SendField::Amount)),
            Span::raw(format!(" {} {}{}", app.send.amount, asset.symbol, if app.send.is_max { " [MAX]" } else { "" })),
            Span::styled("   (Press 'm' or Alt+M for Max)", Style::default().fg(MUTED)),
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

fn render_history(frame: &mut Frame, area: Rect, app: &mut App) {
    let chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(8)]).split(area);

    let chain_label = app
        .history_selected_chain()
        .map(|chain| format!("Chain: {} ({})   [r] Fetch On-Chain History   [y] Copy Explorer Link   [Esc] Back", ChainAsset::from_chain(chain).network_name, chain))
        .unwrap_or_else(|| "No chain selected   [Esc] Back".to_string());
    frame.render_widget(Paragraph::new(chain_label).block(Block::default().borders(Borders::ALL).title("Transaction History")), chunks[0]);

    let body = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(55), Constraint::Percentage(45)]).split(chunks[1]);

    let (table, tx_len) = {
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
        (table, txs.len())
    };
    render_stateful_table(frame, body[0], table, app.history_selected, tx_len, &mut app.scroll.history);

    let txs = app.visible_transactions();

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

fn render_nodes(frame: &mut Frame, area: Rect, app: &mut App) {
    let chunks = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(35), Constraint::Percentage(65)]).split(area);

    let chain_len = app.nodes.len();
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

    render_stateful_list(
        frame,
        chunks[0],
        List::new(chain_items).block(Block::default().borders(Borders::ALL).title("Chains [Tab]")),
        app.node_chain_index,
        chain_len,
        &mut app.scroll.node_chains,
    );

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
    let url_len = url_items.len();

    render_stateful_list(
        frame,
        chunks[1],
        List::new(url_items).block(Block::default().borders(Borders::ALL).title("RPC Endpoints ([Enter] select, [t] test, [a] add, [d] delete)")),
        app.node_url_index,
        url_len,
        &mut app.scroll.node_urls,
    );
}

fn render_wallets(frame: &mut Frame, area: Rect, app: &mut App) {
    let chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(6)]).split(area);

    frame.render_widget(
        Paragraph::new("[Enter] Switch   [n] Create   [i] Import   [e] Export   [p] Change Password   [x] Delete   [L] Lock").block(Block::default().borders(Borders::ALL).title("Wallet Management")),
        chunks[0],
    );

    let active_id = app.active_wallet.as_ref().map(|w| &w.id);
    let wallet_len = app.wallets.len();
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

    render_stateful_list(
        frame,
        chunks[1],
        List::new(items).block(Block::default().borders(Borders::ALL).title(format!("Wallets ({wallet_len})  |  Data: {}", app.store.data_dir().display()))),
        app.wallets_selected,
        wallet_len,
        &mut app.scroll.wallets,
    );
}

fn render_onboarding(frame: &mut Frame, area: Rect, state: &OnboardingState, can_cancel: bool, pw_req: LockPasswordRequirement) {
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
            let field_style = |f: CreateSecretField| {
                if state.create_field == f { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() }
            };
            let bip39_display = if state.bip39_passphrase.is_empty() {
                " <optional 25th word; leave blank for standard>".to_string()
            } else {
                format!(" {}", "*".repeat(state.bip39_passphrase.len()))
            };
            lines.push(Line::from(match pw_req {
                LockPasswordRequirement::CreateNew => "Optional BIP-39 passphrase + global lock password to encrypt your keystore (min 6 chars):",
                LockPasswordRequirement::VerifyExisting => "Optional BIP-39 passphrase + enter your existing global lock password:",
                LockPasswordRequirement::AlreadyUnlocked => "Optional BIP-39 passphrase (will encrypt using your active global lock password):",
            }));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![Span::styled(" BIP-39 Passphrase  : ", field_style(CreateSecretField::Bip39Passphrase)), Span::raw(bip39_display)]));
            match pw_req {
                LockPasswordRequirement::CreateNew => {
                    lines.push(Line::from(vec![
                        Span::styled(" Lock Password      : ", field_style(CreateSecretField::LockPassword)),
                        Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled(" Confirm Password   : ", field_style(CreateSecretField::ConfirmLockPassword)),
                        Span::raw(format!(" {}", "*".repeat(state.confirm_passphrase.len()))),
                    ]));
                }
                LockPasswordRequirement::VerifyExisting => {
                    lines.push(Line::from(vec![
                        Span::styled(" Global Password    : ", field_style(CreateSecretField::LockPassword)),
                        Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
                    ]));
                }
                LockPasswordRequirement::AlreadyUnlocked => {
                    lines.push(Line::from(Span::styled(" Lock Password      : Using active global lock password", Style::default().fg(SUCCESS))));
                }
            }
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
            let bip39_display = if state.bip39_passphrase.is_empty() {
                " <optional 25th word; leave blank if none>".to_string()
            } else {
                format!(" {}", "*".repeat(state.bip39_passphrase.len()))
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
            lines.push(Line::from(vec![Span::styled(" BIP-39 Passphrase  : ", field_style(ImportMnemonicField::Bip39Passphrase)), Span::raw(bip39_display)]));
            match pw_req {
                LockPasswordRequirement::CreateNew => {
                    lines.push(Line::from(Span::styled(" New global lock password (encrypts local keystore on disk):", Style::default().fg(MUTED))));
                    lines.push(Line::from(vec![
                        Span::styled(" Lock Password      : ", field_style(ImportMnemonicField::Passphrase)),
                        Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled(" Confirm Password   : ", field_style(ImportMnemonicField::ConfirmPassphrase)),
                        Span::raw(format!(" {}", "*".repeat(state.confirm_passphrase.len()))),
                    ]));
                }
                LockPasswordRequirement::VerifyExisting => {
                    lines.push(Line::from(vec![
                        Span::styled(" Global Password    : ", field_style(ImportMnemonicField::Passphrase)),
                        Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
                    ]));
                }
                LockPasswordRequirement::AlreadyUnlocked => {
                    lines.push(Line::from(Span::styled(" Lock Password      : Using active global lock password", Style::default().fg(SUCCESS))));
                }
            }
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
            match pw_req {
                LockPasswordRequirement::CreateNew => {
                    lines.push(Line::from(Span::styled(" New global lock password (encrypts local keystore on disk):", Style::default().fg(MUTED))));
                    lines.push(Line::from(vec![
                        Span::styled(" Lock Password      : ", field_style(ImportKeyField::Passphrase)),
                        Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled(" Confirm Password   : ", field_style(ImportKeyField::ConfirmPassphrase)),
                        Span::raw(format!(" {}", "*".repeat(state.confirm_passphrase.len()))),
                    ]));
                }
                LockPasswordRequirement::VerifyExisting => {
                    lines.push(Line::from(vec![
                        Span::styled(" Global Password    : ", field_style(ImportKeyField::Passphrase)),
                        Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
                    ]));
                }
                LockPasswordRequirement::AlreadyUnlocked => {
                    lines.push(Line::from(Span::styled(" Lock Password      : Using active global lock password", Style::default().fg(SUCCESS))));
                }
            }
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
                Line::from("1-3       Switch tabs (Portfolio, Nodes, Wallets)"),
                Line::from("j/k, ↑/↓  Move selection"),
                Line::from("Enter     Open asset Receive/Chains -> Enter chain to Send"),
                Line::from("h         Fetch transaction history (from Receive page)"),
                Line::from("Esc       Go back to previous view"),
                Line::from("r         Refresh balances or transaction history"),
                Line::from("/         Filter assets (Portfolio) or chains (Manage Chains)"),
                Line::from("c / t / x Manage chains / Add custom token / Remove asset"),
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
                Line::from(Span::styled("Forgot lock password? [Ctrl+R] Reset local data & re-import seed phrase", Style::default().fg(WARN))),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Unlock")), box_area);
        }
        Modal::ConfirmSend { prepared } => {
            let amount = BigNumberFormatter::plain_value(&prepared.value, prepared.asset.decimals).unwrap_or_else(|_| prepared.value.to_string());
            let fee_asset = app
                .assets
                .iter()
                .find(|asset| asset.id == prepared.load_data.fee.fee_asset)
                .cloned()
                .unwrap_or_else(|| Asset::from_chain(prepared.load_data.fee.fee_asset.chain));
            let fee = BigNumberFormatter::plain_value(&prepared.load_data.fee.fee, fee_asset.decimals).unwrap_or_else(|_| prepared.load_data.fee.fee.to_string());
            let max_note = if prepared.load_input.is_max_value && prepared.asset.id == fee_asset.id {
                if matches!(prepared.load_data.fee.gas_price_type, primitives::GasPriceType::Regular { .. }) {
                    "  (MAX after fee, Legacy tx)"
                } else {
                    "  (MAX after fee)"
                }
            } else {
                ""
            };
            let mut lines = vec![
                Line::from(Span::styled("Confirm Transaction", Style::default().fg(WARN).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from(format!("Chain   : {}", prepared.chain)),
                Line::from(format!("Asset   : {} ({})", prepared.asset.symbol, prepared.asset.name)),
                Line::from(format!("From    : {}", prepared.from_address)),
                Line::from(format!("To      : {}", prepared.to_address)),
                Line::from(format!("Amount  : {} {}{}", amount, prepared.asset.symbol, max_note)),
                Line::from(format!("Fee     : {} {} ({:?})", fee, fee_asset.symbol, prepared.fee_priority)),
            ];
            if prepared.asset.id == fee_asset.id
                && let Some(fee_uint) = prepared.load_data.fee.fee.to_biguint()
            {
                let total_uint = &prepared.value + fee_uint;
                let total = BigNumberFormatter::plain_value(&total_uint, prepared.asset.decimals).unwrap_or_else(|_| total_uint.to_string());
                lines.push(Line::from(format!("Total   : {} {}", total, prepared.asset.symbol)));
            }
            lines.push(Line::from(format!("Memo    : {}", prepared.memo.as_deref().unwrap_or("-"))));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("[Enter / y] Sign & Broadcast   [Esc / n] Cancel", Style::default().fg(SUCCESS))));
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
        Modal::ManageChains { .. } => {}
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
        Modal::ExportSecretReveal { wallet_name, secret, bip39_passphrase } => {
            let mut lines = vec![
                Line::from(Span::styled(format!("SECRET FOR '{wallet_name}' — KEEP OFFLINE"), Style::default().fg(DANGER).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from(secret.as_str()),
            ];
            if let Some(bip39) = bip39_passphrase {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled("BIP-39 Passphrase:", Style::default().fg(WARN).add_modifier(Modifier::BOLD))));
                lines.push(Line::from(bip39.as_str()));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("[Enter / Esc] Clear from screen & close", Style::default().fg(MUTED))));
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
        Modal::ChangeLockPassword {
            current,
            new_password,
            confirm_password,
            focus,
            error,
        } => {
            let field_style = |f: ChangePasswordField| {
                if *focus == f { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() }
            };
            let mut lines = vec![
                Line::from("Change the global lock password for all local wallets (min 6 chars):"),
                Line::from(""),
                Line::from(vec![Span::styled(" Current Password : ", field_style(ChangePasswordField::Current)), Span::raw(format!(" {}", "*".repeat(current.len())))]),
                Line::from(vec![Span::styled(" New Password     : ", field_style(ChangePasswordField::New)), Span::raw(format!(" {}", "*".repeat(new_password.len())))]),
                Line::from(vec![
                    Span::styled(" Confirm Password : ", field_style(ChangePasswordField::Confirm)),
                    Span::raw(format!(" {}", "*".repeat(confirm_password.len()))),
                ]),
                Line::from(""),
                Line::from(Span::styled("[Tab] Switch field   [Enter] Save   [Esc] Cancel", Style::default().fg(MUTED))),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Change Lock Password")), box_area);
        }
        Modal::ConfirmResetApp { confirmation, error } => {
            let mut lines = vec![
                Line::from(Span::styled("FORGOT LOCK PASSWORD — RESET LOCAL APP DATA?", Style::default().fg(DANGER).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from("Encrypted keystores cannot be recovered without the lock password."),
                Line::from("Resetting erases all local wallets so you can re-import from your 12/24-word recovery phrases."),
                Line::from(""),
                Line::from(vec![Span::raw("Type RESET to confirm: "), Span::styled(confirmation.as_str(), Style::default().add_modifier(Modifier::BOLD))]),
                Line::from(""),
                Line::from(Span::styled("[Enter] Erase & Reset   [Esc] Cancel", Style::default().fg(MUTED))),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: false })
                    .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(DANGER)).title("Reset Local Store")),
                box_area,
            );
        }
    }
}

fn render_manage_chains_modal(frame: &mut Frame, area: Rect, filter: &str, filtering: bool, selected: usize, chains: &[Chain], enabled: &std::collections::HashSet<Chain>, scroll_state: &mut ListState) {
    let box_area = centered_rect(72, 72, area);
    frame.render_widget(Clear, box_area);

    let chain_len = chains.len();
    let chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(5)]).split(box_area);

    let top = if filtering {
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
            let style = if idx == selected {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else if enabled.contains(chain) {
                Style::default().fg(SUCCESS)
            } else {
                Style::default()
            };
            ListItem::new(format!(" {check} {} ({chain})", ChainAsset::from_chain(*chain).network_name)).style(style)
        })
        .collect();
    render_stateful_list(frame, chunks[1], List::new(items).block(Block::default().borders(Borders::ALL)), selected, chain_len, scroll_state);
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
        wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("passphrase123".to_string())))
            .unwrap();
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);

        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        assert_eq!(Tab::ALL, [Tab::Portfolio, Tab::Nodes, Tab::Wallets]);

        for tab in Tab::ALL {
            app.tab = tab;
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
        }
        app.tab = Tab::Portfolio;
        for screen in [
            PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 0 },
            PortfolioScreen::Send {
                symbol: "ETH".to_string(),
                return_chain_index: 0,
            },
            PortfolioScreen::History {
                symbol: "ETH".to_string(),
                return_chain_index: 0,
                chain: Chain::Ethereum,
                address: String::new(),
            },
        ] {
            app.portfolio_screen = screen;
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
        }
        app.modal = Some(Modal::Help);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_combined_eth_portfolio_and_receive_screen_render() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_eth_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let words = wallet_service.generate_mnemonic(12).unwrap();
        let wallet = wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("passphrase123".to_string())))
            .unwrap();
        let wallet = wallet_service.enable_chain(&wallet, Chain::Arbitrum).unwrap();

        let eth_bal = primitives::AssetBalance::new(Chain::Ethereum.as_asset_id(), 1_000_000_000_000_000_000u128.into());
        let arb_bal = primitives::AssetBalance::new(Chain::Arbitrum.as_asset_id(), 500_000_123_456_789_012u128.into());
        store.save_balances(&wallet.id, vec![eth_bal, arb_bal]).unwrap();

        let mut prices = std::collections::HashMap::new();
        prices.insert(Chain::Ethereum.as_asset_id().to_string(), Price::new(2000.0, 5.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(Chain::Arbitrum.as_asset_id().to_string(), Price::new(2000.0, 5.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        store.save_prices(prices).unwrap();

        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);

        let backend = TestBackend::new(140, 32);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();

        let buffer = terminal.backend().buffer();
        let portfolio_text: String = (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(portfolio_text.contains("4 chains"), "expected combined ETH chains count in:\n{portfolio_text}");
        assert!(portfolio_text.contains("$3,000.00"), "expected combined $3,000.00 ETH balance in:\n{portfolio_text}");

        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 1 };
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let receive_text: String = (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(receive_text.contains("Receive ETH on Arbitrum"));
        // Left chain list remains trimmed to 4 decimals while right balance pane shows full unit precision
        assert!(receive_text.contains("Arbitrum  0.5 ETH"));
        assert!(receive_text.contains("0.500000123456789012 ETH  |  $1,000.00"));
        assert!(receive_text.contains("[h] Fetch History"));

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_chain_selection_scrolls_to_keep_selected_item_visible() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_scroll_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let words = wallet_service.generate_mnemonic(12).unwrap();
        wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("passphrase123".to_string())))
            .unwrap();
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);

        let chains = app.manage_chains_list("");
        let last_index = chains.len() - 1;
        let last_chain = chains[last_index];
        let last_label = format!("{} ({last_chain})", ChainAsset::from_chain(last_chain).network_name);

        let backend = TestBackend::new(100, 20);
        let mut terminal = Terminal::new(backend).unwrap();

        app.modal = Some(Modal::ManageChains {
            filter: String::new(),
            filtering: false,
            selected: last_index,
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();

        let buffer = terminal.backend().buffer();
        let modal_text: String = (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(modal_text.contains(&last_label), "expected scrolled modal to render '{last_label}'");
        assert!(app.scroll.manage_chains.offset() > 0);

        app.modal = None;
        app.tab = Tab::Nodes;
        app.nodes = chains
            .iter()
            .map(|&chain| crate::network::NodeOverview {
                chain,
                active_url: "https://example.invalid".to_string(),
                available_nodes: Vec::new(),
            })
            .collect();
        app.node_chain_index = last_index;
        terminal.draw(|frame| render(frame, &mut app)).unwrap();

        let buffer = terminal.backend().buffer();
        let nodes_text: String = (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(nodes_text.contains(&last_label), "expected scrolled Nodes list to render '{last_label}'");
        assert!(app.scroll.node_chains.offset() > 0);

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_portfolio_renders_usd_price_balance_and_colored_pnl() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_pnl_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let words = wallet_service.generate_mnemonic(12).unwrap();
        let wallet = wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("passphrase123".to_string())))
            .unwrap();
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store.clone(), wallet_service, network, tx);

        // Set 1 ETH @ $2,100 (+5%) and 1 SOL @ $90 (-10%)
        let eth_bal = primitives::AssetBalance::new(Chain::Ethereum.as_asset_id(), 1_000_000_000_000_000_000u128.into());
        let sol_bal = primitives::AssetBalance::new(Chain::Solana.as_asset_id(), 1_000_000_000u64.into());
        store.save_balances(&wallet.id, vec![eth_bal, sol_bal]).unwrap();
        let mut prices = std::collections::HashMap::new();
        prices.insert(Chain::Ethereum.as_asset_id().to_string(), Price::new(2100.0, 5.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(Chain::Solana.as_asset_id().to_string(), Price::new(90.0, -10.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        store.save_prices(prices).unwrap();
        app.reload_active_wallet_data();

        let backend = TestBackend::new(140, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();

        let buffer = terminal.backend().buffer();
        let all_text: String = (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");

        assert!(all_text.contains("USD Price"));
        assert!(all_text.contains("USD Balance"));
        assert!(all_text.contains("$2,100"));
        assert!(all_text.contains("+5.00%"));
        assert!(all_text.contains("-10.00%"));

        let has_green = (0..buffer.area.height).any(|y| (0..buffer.area.width).any(|x| buffer[(x, y)].fg == SUCCESS));
        let has_red = (0..buffer.area.height).any(|y| (0..buffer.area.width).any(|x| buffer[(x, y)].fg == DANGER));
        assert!(has_green, "expected green profit PnL cells");
        assert!(has_red, "expected red loss PnL cells");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_portfolio_balance_and_usd_truncation_thresholds() {
        let id = Chain::Ethereum.as_asset_id();
        assert_eq!(format_portfolio_unit_balance(None, 18), "-");
        assert_eq!(format_portfolio_unit_balance(Some(&AssetBalance::new(id.clone(), 0u32.into())), 18), "0");
        assert_eq!(format_portfolio_unit_balance(Some(&AssetBalance::new(id.clone(), 99_999_999_999_999u128.into())), 18), "<0.0001");
        assert_eq!(format_portfolio_unit_balance(Some(&AssetBalance::new(id.clone(), 100_000_000_000_000u128.into())), 18), "0.0001");
        assert_eq!(format_portfolio_unit_balance(Some(&AssetBalance::new(id, 1_234_567_890_000_000_000_000u128.into())), 18), "1,234.5678");

        assert_eq!(format_usd_balance(0.0), "$0.00");
        assert_eq!(format_usd_balance(0.0099), "<$0.01");
        assert_eq!(format_usd_balance(0.01), "$0.01");
        assert_eq!(format_usd_balance(1234.567), "$1,234.56");

        assert_eq!(format_pnl_span_parts(0.005, 1.0), ("(+<$0.01 +1.00%)".to_string(), SUCCESS));
        assert_eq!(format_pnl_span_parts(-0.005, -1.0), ("(-<$0.01 -1.00%)".to_string(), DANGER));
        assert_eq!(format_pnl_span_parts(1234.567, 5.0), ("(+$1,234.56 +5.00%)".to_string(), SUCCESS));
    }
}

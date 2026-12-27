use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use gem_derivation::supports_legacy_substrate_derivation;
use gem_keystore::Mnemonic;
use gem_near::address::is_implicit_address;
use gemstone::address::validate_address;
use gemstone::services::portfolio::wallet::{FetchStatus, asset_usd_value, combine_fetch_statuses, market_totals, total_asset_quantity};
use number_formatter::currency::add_thousands_separator;
use number_formatter::{BigNumberFormatter, Decimal, Rounding};
#[cfg(test)]
use primitives::AssetId;
use primitives::{Asset, AssetBalance, Chain, ChainAsset, Price, TransactionInputType, WalletId};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Cell, Clear, Gauge, List, ListItem, ListState, Paragraph, Row, Table, TableState, Wrap};
use wallet_session::display_currency::{DisplayCurrency, DisplayRate};
use wallet_session::input::{Command, Input, Modifiers};
#[cfg(test)]
use wallet_session::presentation::format_usd_balance;
use wallet_session::presentation::{self, AccountStatus, Detail, MASK, ScanStatus, address_type_label, balance_text, bitcoin_address_type_for_account, shorten_mid};

use gemstone::execution::{accepts_value, supports_execution};
use wallet_session::app::{
    AddTokenPage, AddressPreview, App, ChainHolding, ChainSearch, ChangePasswordField, DEFAULT_MONERO_NODE_URL, HitTarget, ImportKeyField, ImportMnemonicField, LockPasswordField, LockPasswordRequirement, MessageAction, MessageField,
    MnemonicScheme, Modal, MoneroSendState, NodeFocus, NodeGroup, OnboardingChoice, OnboardingMode, OnboardingState, PendingOnboardingAction, PhraseType, PortfolioGroup, PortfolioScreen, SecretCopy, SecretTargets, SendField, Tab,
    WalletChainScan, WalletSecret, network_label, private_key_options, signing_accounts,
};
use wallet_session::contacts::{ContactEditor, ContactField, contact_addresses};
use wallet_session::contract::{ContractField, ContractForm, execution_labels};
use wallet_session::debug_log::{DebugLog, LogEntry, LogLevel};
use wallet_session::message::MessageFormat;
use wallet_session::network::{ChainScanStatus, HypercoreBalances, HypercoreTokenBalance};
use wallet_session::statistics::{History, PnlRange, SortMetric, StatisticsAsset};
use wallet_session::wallet_service::is_bitcoin_address_chain;

const ACCENT: Color = Color::Cyan;
const SUCCESS: Color = Color::Green;
const WARN: Color = Color::Yellow;
const DANGER: Color = Color::Red;
const MUTED: Color = Color::DarkGray;
const CONVERSION: Color = Color::Rgb(130, 170, 255);
const APP_SHORTCUTS: &str = "[?] Help  [q] Quit";
const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn page_shortcuts(app: &App) -> &'static str {
    if app.debug_log.enabled {
        "[N] Nodes  [S] Statistics  [P] Contacts  [0] Debug"
    } else {
        "[N] Nodes  [S] Statistics  [P] Contacts"
    }
}

pub fn render(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    if app.onboarding.is_some() {
        render_onboarding(frame, area, app);
        return;
    }

    let [header, body, footer] = Layout::vertical([Constraint::Length(3), Constraint::Min(10), Constraint::Length(2)]).areas(area);
    render_footer(frame, footer, app);
    render_header(frame, header, app);

    match app.tab {
        Tab::Portfolio => match app.portfolio_screen.clone() {
            PortfolioScreen::Overview => render_portfolio(frame, body, app),
            PortfolioScreen::AssetReceive { symbol, chain_index } | PortfolioScreen::Send { symbol, return_chain_index: chain_index, .. } => render_receive(frame, body, app, &symbol, chain_index),
        },
        Tab::Nodes => render_nodes(frame, body, app),
        Tab::Contacts => render_contacts(frame, body, app),
        Tab::Debug => render_debug(frame, body, &mut app.debug_log),
        Tab::Wallets => render_wallets(frame, body, app),
        Tab::Statistics if app.wallet_service.is_unlocked() => render_statistics(frame, body, app),
        Tab::Statistics => {}
    }

    let reviewing = app.modal.as_ref().is_some_and(Modal::is_transfer_review);
    let popup_area = Rect {
        height: footer.y.saturating_sub(area.y),
        ..area
    };
    let dim = Style::default().fg(MUTED).bg(Color::Reset).add_modifier(Modifier::DIM);
    if app.is_in_send_view() && !reviewing {
        if app.modal.is_none() {
            frame.buffer_mut().set_style(popup_area, dim);
        }
        render_send(frame, popup_area, app);
    }

    let Some(modal) = &app.modal else { return };
    let area = if reviewing { popup_area } else { area };
    frame.buffer_mut().set_style(area, dim);
    if let Modal::ManageChains { filter, filtering, selected } = modal {
        let chains = app.manage_chains_list(filter);
        let enabled = app.active_wallet_chains();
        let rows = render_manage_chains_modal(frame, area, filter, *filtering, *selected, &chains, &enabled, &mut app.scroll.manage_chains);
        app.scroll.visible_rows.set(rows);
    } else {
        render_modal(frame, area, app, modal);
    }
}

fn render_stateful_list(frame: &mut Frame, area: Rect, list: List<'_>, selected: usize, len: usize, offset: &mut usize) {
    let mut state = ListState::default().with_offset(*offset);
    state.select((len > 0).then_some(selected.min(len.saturating_sub(1))));
    frame.render_stateful_widget(list, area, &mut state);
    *offset = state.offset();
}

fn render_stateful_table(frame: &mut Frame, area: Rect, table: Table<'_>, selected: Option<usize>, len: usize, offset: &mut usize) {
    let mut state = TableState::default().with_offset(*offset);
    state.select(selected.filter(|selected| *selected < len));
    frame.render_stateful_widget(table, area, &mut state);
    *offset = state.offset();
}

fn unique_wallet_chain_count(wallet: &primitives::Wallet) -> usize {
    let mut chains = std::collections::HashSet::new();
    for account in &wallet.accounts {
        chains.insert(account.chain);
    }
    chains.len() + usize::from(matches!(wallet.id, WalletId::PrivateKey(Chain::Monero, _) | WalletId::Single(Chain::Monero, _)))
}

fn render_header(frame: &mut Frame, area: Rect, app: &App) {
    let wallet_text = if app.tab == Tab::Statistics {
        format!("{} · Wallets ({})  [g] Groups", app.store.current_group_name(), app.portfolio.wallets.len())
    } else {
        app.portfolio
            .active_wallet
            .as_ref()
            .map(|wallet| format!("{} ({:?}, {} chains)", wallet.name, wallet.wallet_type, unique_wallet_chain_count(wallet)))
            .unwrap_or_else(|| "No wallet selected".to_string())
    };

    let unlocked = app.wallet_service.is_unlocked();
    let (lock_text, lock_color) = if unlocked { (" UNLOCKED ", SUCCESS) } else { (" LOCKED ", WARN) };

    let mut line = Line::from(vec![
        Span::styled(" GEM WALLET ", Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        Span::styled(wallet_text, Style::default().add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        Span::styled(lock_text, Style::default().fg(Color::Black).bg(lock_color).add_modifier(Modifier::BOLD)),
    ]);
    if app.portfolio.active_wallet.as_ref().is_some_and(|w| w.wallet_type == primitives::WalletType::View) {
        line = Line::from(vec![
            Span::styled(" WATCH ONLY ", Style::default().fg(Color::Black).bg(WARN)),
            Span::raw(app.portfolio.active_wallet.as_ref().map(|w| w.name.clone()).unwrap_or_default()),
        ]);
    } else if !unlocked {
        line.spans.extend(shortcut_hints("  [u]").spans);
    }

    let mut block = Block::default().borders(Borders::ALL).border_style(Style::default().fg(MUTED));
    if app.tab == Tab::Portfolio {
        let stale = |time: Option<std::time::Instant>| time.is_none_or(|t| t.elapsed().as_secs() >= 300);
        let balances = stale(app.portfolio.last_balance) || app.portfolio.balance_statuses.values().any(|v| matches!(v, FetchStatus::Failed(_)));
        let prices = stale(app.portfolio.last_price) || app.portfolio.price_statuses.values().any(|v| matches!(v, FetchStatus::Failed(_)));
        if balances || prices {
            let label = match (balances, prices) {
                (true, true) => "Balances & prices",
                (true, false) => "Balances",
                _ => "Prices",
            };
            block = block.title_bottom(Line::styled(format!(" {label} may be stale "), Style::default().fg(WARN)));
        }
    }
    frame.render_widget(Paragraph::new(line).block(block), area);
}

fn footer_status(app: &App) -> Line<'_> {
    let mut spans = Vec::new();
    if app.portfolio.active_wallet.as_ref().is_some_and(|w| app.store.uncertain_send(&w.id).is_some()) {
        spans.push(Span::styled("[U] Unresolved broadcast  ", Style::default().fg(WARN)));
    }
    if let Some((activity, time)) = &app.activity
        && time.elapsed().as_secs() < 12
    {
        spans.push(Span::styled(format!("{activity}  "), Style::default().fg(ACCENT)));
    }
    if let Some(busy) = &app.busy_label {
        spans.push(Span::styled(format!(" [BUSY] {busy}  "), Style::default().fg(WARN).add_modifier(Modifier::BOLD)));
    }
    if let Some((msg, is_error)) = &app.status_message {
        let color = if *is_error { DANGER } else { SUCCESS };
        spans.push(Span::styled(msg.as_str(), Style::default().fg(color)));
    }
    Line::from(spans)
}

fn render_footer(frame: &mut Frame, area: Rect, app: &App) {
    let [message, shortcuts] = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
    frame.render_widget(footer_status(app), message);
    let toggle = if app.portfolio.balances_hidden { "[V] Show" } else { "[V] Mask" };
    let width = usize::from(area.width);
    let mut hints = if width < 40 {
        format!("[?] Help  {toggle}  [q] Quit")
    } else if width < 65 {
        format!("[?] Help  [Ctrl+F] Find  {toggle}  [q] Quit")
    } else {
        let pages = page_shortcuts(app);
        if pages.len() + toggle.len() + APP_SHORTCUTS.len() + 4 <= width {
            format!("{pages}  {toggle}  {APP_SHORTCUTS}")
        } else {
            format!("{pages}  {APP_SHORTCUTS}")
        }
    };
    if hints.len() > width {
        hints = hints.replace("  ", " ");
    }
    let line = shortcut_hints(&hints);
    if width < 65 {
        frame.render_widget(line, shortcuts);
    } else {
        frame.render_widget(line.right_aligned().style(Style::default().fg(Color::Gray)), shortcuts);
    }
}

fn render_action_bar(frame: &mut Frame, area: Rect, bar: Paragraph<'_>) -> Rect {
    let bar = bar.wrap(Wrap { trim: true });
    let height = bar.line_count(area.width) as u16;
    let [header, body] = Layout::vertical([Constraint::Length(height), Constraint::Min(3)]).areas(area);
    frame.render_widget(bar, header);
    body
}

fn debug_field(line: &str, payload: bool) -> Line<'_> {
    if let Some((key, value)) = line.split_once(": ") {
        let value_style = if payload && value.starts_with('"') { Style::default().fg(SUCCESS) } else { Style::default() };
        Line::from(vec![Span::styled(key, Style::default().fg(CONVERSION)), Span::raw(": "), Span::styled(value, value_style)])
    } else if payload && line.trim_start().starts_with('"') {
        Line::styled(line, Style::default().fg(SUCCESS))
    } else {
        Line::raw(line)
    }
}

fn http_status_color(status: u16) -> Color {
    match status {
        200..=299 => SUCCESS,
        300..=399 => ACCENT,
        400..=499 => WARN,
        500..=599 => DANGER,
        _ => MUTED,
    }
}

fn elapsed_color(ms: u128) -> Color {
    let ms = ms.min(1500) as u32;
    if ms <= 500 {
        Color::Rgb((70 + ms * 175 / 500) as u8, 210, 100)
    } else {
        Color::Rgb(245, (210 - (ms - 500) * 135 / 1000) as u8, 100)
    }
}

fn http_method_line(text: &str) -> Line<'_> {
    let Some((method, rest)) = text.split_once(' ') else { return Line::raw(text) };
    let color = match method {
        "GET" => SUCCESS,
        "POST" => ACCENT,
        "PUT" => WARN,
        "PATCH" => Color::Magenta,
        "DELETE" => DANGER,
        "HEAD" => CONVERSION,
        "OPTIONS" => Color::LightMagenta,
        _ => Color::Reset,
    };
    Line::from(vec![Span::styled(method, Style::default().fg(color).add_modifier(Modifier::BOLD)), Span::raw(" "), Span::raw(rest)])
}

fn debug_summary(entry: &LogEntry, show_level: bool) -> Line<'_> {
    let (label, color) = match entry.level {
        LogLevel::Info => ("INFO  ", ACCENT),
        LogLevel::Error => ("ERROR ", DANGER),
    };
    let mut line = Line::from(vec![Span::styled(entry.timestamp.as_str(), Style::default().fg(CONVERSION)), Span::raw("  ")]);
    if show_level {
        line.push_span(Span::styled(label, Style::default().fg(color)));
    }
    let Some(request) = &entry.request else {
        line.push_span(entry.message.as_str());
        return line;
    };
    let (endpoint, methods) = entry.message.split_once(" · ").unwrap_or((&entry.message, ""));
    line.spans.extend(http_method_line(endpoint).spans);
    if !methods.is_empty() {
        line.push_span(" · ");
        line.push_span(Span::styled(methods, Style::default().fg(Color::LightMagenta)));
    }
    if let Some(status) = request.status {
        line.push_span(" · ");
        line.push_span(Span::styled(format!("HTTP {status}"), Style::default().fg(http_status_color(status)).add_modifier(Modifier::BOLD)));
    }
    if let Some(note) = &request.note {
        line.push_span(" · ");
        line.push_span(Span::styled(note.as_str(), Style::default().fg(color)));
    }
    line.push_span(" · ");
    line.push_span(Span::styled(format!("{} ms", request.elapsed_ms), Style::default().fg(elapsed_color(request.elapsed_ms))));
    line
}

fn debug_sections(entry: &LogEntry, hide_response: bool) -> Vec<(&'static str, Text<'_>)> {
    let summary = debug_summary(entry, false);
    let Some(request) = &entry.request else { return vec![("Log details", Text::from(summary))] };
    let bold = Style::default().add_modifier(Modifier::BOLD);
    let mut request_lines = Vec::new();
    let mut response_lines = vec![summary];
    let mut lines = &mut request_lines;
    let mut payload = false;
    for (index, line) in request.text.lines().enumerate() {
        if line == "Response headers" {
            lines.pop_if(|line: &mut Line<'_>| line.width() == 0);
            lines = &mut response_lines;
            lines.push(Line::default());
        }
        let row = if index == 0 {
            http_method_line(line).style(bold)
        } else if matches!(line, "Query parameters" | "Request headers" | "Payload" | "Response headers") {
            payload = line == "Payload";
            Line::styled(format!("── {line} "), bold.fg(ACCENT))
        } else if line.starts_with('(') || line == "<redacted>" {
            Line::styled(line, Style::default().fg(MUTED))
        } else {
            debug_field(line, payload)
        };
        lines.push(row);
    }
    if let Some(body) = entry.response.as_ref().filter(|_| !hide_response) {
        response_lines.push(Line::default());
        response_lines.push(Line::styled("── Response data", bold.fg(ACCENT)));
        response_lines.extend(body.lines().map(|line| debug_field(line, true)));
    }
    vec![("Request", Text::from(request_lines)), ("Response", Text::from(response_lines))]
}

fn render_debug(frame: &mut Frame, area: Rect, debug: &mut DebugLog) {
    if let Some(detail) = &debug.detail {
        let mut actions = shortcut_hints("[↑/↓ or wheel] Scroll  [PgUp/PgDn] Page");
        if detail.response.is_some() {
            actions.spans.extend(shortcut_hints(if debug.hide_response { "  [b] Show body" } else { "  [b] Hide body" }).spans);
        }
        actions.spans.extend(shortcut_hints("  [h/Esc] Back").spans);
        let logs = render_action_bar(frame, area, Paragraph::new(actions).block(Block::bordered().title("Debug Actions")));
        debug.detail_height = logs.height;
        let sections = debug_sections(detail, debug.hide_response)
            .into_iter()
            .map(|(title, text)| {
                let body = Paragraph::new(text).wrap(Wrap { trim: false });
                let height = body.line_count(logs.width.saturating_sub(2)).saturating_add(2);
                (title, body, height)
            })
            .collect::<Vec<_>>();
        let total = sections.iter().map(|(_, _, height)| height).sum::<usize>();
        let max = total.saturating_sub(usize::from(logs.height));
        debug.detail_scroll = debug.detail_scroll.min(u16::try_from(max).unwrap_or(u16::MAX));
        let mut skip = usize::from(debug.detail_scroll);
        let mut remaining = logs;
        for (title, body, height) in sections {
            if skip >= height {
                skip -= height;
                continue;
            }
            let visible = (height - skip).min(usize::from(remaining.height)) as u16;
            if visible == 0 {
                break;
            }
            let mut borders = Borders::LEFT | Borders::RIGHT;
            if skip == 0 {
                borders |= Borders::TOP;
            }
            if skip + usize::from(visible) == height {
                borders |= Borders::BOTTOM;
            }
            let mut block = Block::default().borders(borders);
            if skip == 0 {
                block = block.title(title);
            }
            let rect = Rect { height: visible, ..remaining };
            frame.render_widget(body.block(block).scroll((skip.saturating_sub(1) as u16, 0)), rect);
            remaining.y += visible;
            remaining.height -= visible;
            skip = 0;
        }
        return;
    }
    let filter_labels = [(None, "[a] All"), (Some(LogLevel::Info), "[i] Info"), (Some(LogLevel::Error), "[e] Errors")];
    let mut actions = shortcut_hints("[↑/↓ or wheel] Scroll  [←/→] Pan");
    for (filter, label) in filter_labels {
        let style = if debug.filter == filter { Style::default().fg(ACCENT).add_modifier(Modifier::BOLD) } else { Style::default() };
        actions.push_span(Span::raw("  "));
        actions.spans.extend(shortcut_hints(label).spans.into_iter().map(|span| span.patch_style(style)));
    }
    actions.spans.extend(shortcut_hints("  [Enter] Open  [h/Esc] Back").spans);
    let logs = render_action_bar(frame, area, Paragraph::new(actions).block(Block::bordered().title("Debug Actions")));

    let block = Block::bordered().title("Session logs");
    debug.list_area = hit_target(block.inner(logs));
    let visible_rows = usize::from(debug.list_area.height).max(1);
    let count = debug.entries().count();
    debug.selected = debug.selected.min(count.saturating_sub(1));
    debug.offset = debug.offset.min(count.saturating_sub(visible_rows)).min(debug.selected).max((debug.selected + 1).saturating_sub(visible_rows));
    let entries: Vec<_> = debug
        .entries()
        .enumerate()
        .skip(debug.offset)
        .take(visible_rows)
        .map(|(index, entry)| {
            let line = debug_summary(entry, true);
            if index == debug.selected {
                line.style(Style::default().bg(Color::DarkGray).add_modifier(Modifier::BOLD))
            } else {
                line
            }
        })
        .collect();
    if entries.is_empty() {
        frame.render_widget(Paragraph::new("No logs for this filter").block(block), logs);
    } else {
        let max_width = entries.iter().map(Line::width).max().unwrap_or(0);
        let max_offset = max_width.saturating_sub(usize::from(logs.width.saturating_sub(2)));
        let column = debug.column.min(u16::try_from(max_offset).unwrap_or(u16::MAX));
        frame.render_widget(Paragraph::new(entries).block(block).scroll((0, column)), logs);
        debug.column = column;
    }
}

fn hit_target(area: Rect) -> HitTarget {
    HitTarget {
        x: area.x,
        y: area.y,
        width: area.width,
        height: area.height,
    }
}

pub fn handle_mouse(app: &mut App, mouse: MouseEvent) {
    if let Some(Modal::ExportSecretReveal {
        targets,
        selected,
        seed_visible,
        copy_status,
        ..
    }) = &mut app.modal
    {
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            let targets = targets.get();
            if targets.copy.contains(mouse.column, mouse.row) {
                *copy_status = SecretCopy::Requested;
            } else if targets.visibility.contains(mouse.column, mouse.row) {
                *seed_visible = !*seed_visible;
            } else if let Some(index) = targets.keys.iter().position(|area| area.contains(mouse.column, mouse.row)) {
                *selected = index;
                *copy_status = SecretCopy::Idle;
            }
        }
        return;
    }
    if !matches!(app.tab, Tab::Statistics | Tab::Debug) || app.modal.is_some() || app.onboarding.is_some() {
        return;
    }
    if app.tab == Tab::Debug && app.debug_log.detail.is_none() {
        let debug = &mut app.debug_log;
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if debug.list_area.contains(mouse.column, mouse.row) => {
                debug.open(debug.offset + usize::from(mouse.row - debug.list_area.y));
                return;
            }
            MouseEventKind::ScrollDown => debug.offset += 1,
            MouseEventKind::ScrollUp => debug.offset = debug.offset.saturating_sub(1),
            _ => {}
        }
    }
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) if app.tab == Tab::Statistics => {
            if let Some((_, range)) = app.statistics.range_click_targets.iter().find(|(area, _)| area.contains(mouse.column, mouse.row)) {
                app.statistics.history.select(*range);
            } else if app.statistics.detail.is_none()
                && let Some((_, id)) = app.statistics.asset_click_targets.iter().find(|(area, _)| area.contains(mouse.column, mouse.row))
            {
                app.statistics.open_asset(id.clone());
            }
        }
        MouseEventKind::ScrollDown => app.handle_input(Input::new(Command::Down, Modifiers::NONE)),
        MouseEventKind::ScrollUp => app.handle_input(Input::new(Command::Up, Modifiers::NONE)),
        _ => {}
    }
}

fn fiat_reference(app: &App) -> Option<Line<'static>> {
    let quote = app.fiat_quote()?;
    let text = match &quote.previous {
        Some((date, _)) => format!("24h estimate · ECB FX {date} → {}", quote.date),
        None => format!("ECB FX {} · 24h change unavailable", quote.date),
    };
    Some(Line::styled(text, Style::default().fg(MUTED)))
}

fn render_statistics(frame: &mut Frame, area: Rect, app: &mut App) {
    let display = app.display_rate();
    let hidden = app.portfolio.balances_hidden;
    let rate = &display;
    let statistics = &mut app.statistics;
    statistics.asset_click_targets.clear();
    let range = statistics.history.range;
    let detail = statistics.detail.as_ref().and_then(|id| statistics.asset(id));
    let actions_block = Block::bordered().title("Statistics Actions");
    let (tracked_accounts, total_accounts) = statistics.group.account_tracking();
    let mut account_tracking = Line::raw(format!("{tracked_accounts}/{total_accounts} Accounts Tracked"));
    if let Some(indicator) = fetch_status_span(&statistics.refresh_status(), app.spinner_tick) {
        account_tracking.push_span(Span::raw(" "));
        account_tracking.push_span(indicator);
    }

    if statistics.history.xbt_daily_open() {
        account_tracking.push_span(Span::styled(" · XBT daily open", Style::default().fg(MUTED)));
    }
    if let Some(detail) = detail {
        let [actions, content] = Layout::vertical([Constraint::Length(3), Constraint::Min(3)]).areas(area);
        frame.render_widget(Paragraph::new(shortcut_hints("[r] Refresh  [c] Currency")).block(actions_block), actions);
        let mut summary_lines = statistics_asset_summary(rate, hidden, &detail);
        summary_lines.push(account_tracking);
        let title = Span::styled(format!("{} ({})", detail.symbol, detail.name), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));
        let summary_panel = Paragraph::new(summary_lines).block(Block::bordered().title(title)).wrap(Wrap { trim: true });
        let summary_height = summary_panel.line_count(area.width.saturating_sub(2)) as u16 + 1;
        let [summary, wallets] = Layout::vertical([Constraint::Length(summary_height), Constraint::Fill(1)]).areas(content);
        frame.render_widget(summary_panel, summary);
        let targets = render_range(frame, summary, range, "[t/T] ");

        let rows = statistics
            .wallet_rows(&detail.id, &app.portfolio.wallets)
            .into_iter()
            .map(|(name, row)| {
                Row::new([
                    name.to_string(),
                    format!("{} {}", row.symbol, balance_text(hidden, || statistics_exact_balance(&row))),
                    balance_text(hidden, || row.usd.map_or_else(|| "-".to_string(), |v| rate.balance(v))),
                ])
            })
            .collect::<Vec<_>>();
        let len = rows.len();
        let wallet_title = if detail.id == Chain::Monero.as_asset_id() { "Wallets · Scanned balances" } else { "Wallets" };
        statistics.range_click_targets = targets;
        let table = Table::new(rows, [Constraint::Fill(3), Constraint::Fill(4), Constraint::Fill(2)])
            .header(Row::new(["Wallet".into(), "Balance".into(), format!("{} Value", rate.currency.symbol())]).style(Style::default().fg(ACCENT)))
            .block(Block::default().borders(Borders::ALL).title(wallet_title))
            .row_highlight_style(Style::default().bg(Color::DarkGray).fg(Color::White).add_modifier(Modifier::BOLD));
        statistics.visible_rows = wallets.height.saturating_sub(3);
        render_stateful_table(frame, wallets, table, Some(statistics.wallet_selected.min(len.saturating_sub(1))), len, &mut statistics.wallet_scroll);
        return;
    }

    let mut rows = statistics.rows(rate);
    let area = if statistics.analytics_only || (area.width >= 120 && area.height >= 15) {
        let [left, right] = Layout::horizontal([Constraint::Min(80), Constraint::Percentage(35)]).areas(area);
        let analytics = if statistics.analytics_only { area } else { right };
        let wallet = statistics.analytics_wallet.as_ref();
        let name = app.portfolio.wallets.iter().find(|w| Some(&w.id) == wallet).map_or("All wallets", |w| w.name.as_str());
        let panel = Block::bordered()
            .title(format!("Portfolio · {name}"))
            .title(shortcut_hints(if statistics.analytics_only { " [a] Back " } else { " [a] Expand " }).right_aligned())
            .title_bottom(shortcut_hints(if statistics.performance { " [Tab] Allocation  [w/W] Wallet " } else { " [Tab] Performance  [w/W] Wallet " }));
        let inside = panel.inner(analytics);
        frame.render_widget(panel, analytics);
        if hidden {
            frame.render_widget(Paragraph::new("Balances hidden · V to show").centered(), inside);
        } else {
            let scoped;
            let holdings = if let Some(wallet) = wallet {
                scoped = rows.iter().filter_map(|row| statistics.wallet_asset(&row.id, wallet)).collect::<Vec<_>>();
                &scoped
            } else {
                &rows
            };
            render_analytics(frame, inside, rate, holdings, &app.portfolio.wallets, statistics);
        }
        if statistics.analytics_only {
            statistics.range_click_targets.clear();
            return;
        }
        left
    } else {
        area
    };
    let (sort_metric, ascending) = statistics.sorting();
    let summary_lines = vec![
        statistics_summary(rate, hidden, range.label(), &rows, statistics.hypercore_totals_adjustment()),
        account_tracking,
        statistics_sort_line(rate.currency.symbol(), sort_metric, ascending),
    ];
    let actions = if statistics.filtering {
        vec![Line::from(format!("Filter: {}_", shorten_mid(&statistics.filter, 6, 10))), shortcut_hints("[Enter] Done")]
    } else {
        let mut lines = vec![shortcut_hints("[s/S] Sort  [d] Direction"), shortcut_hints("[r] Refresh  [c] Currency"), shortcut_hints("[t/T] Range  [/] Filter")];
        if !statistics.filter.is_empty() {
            lines.push(Line::styled(format!("Filter: {}", shorten_mid(&statistics.filter, 6, 10)), Style::default().fg(ACCENT)));
        }
        lines
    };
    let (tables, summary) = render_statistics_panels(frame, area, actions_block, actions, summary_lines);
    statistics.filter_rows(&mut rows);
    let targets = render_range(frame, summary, range, "Range : ");
    let defi_tokens = statistics.sorted_hypercore_tokens(rate);
    let defi_count = defi_tokens.len();
    let asset_count = rows.len();
    let selected = statistics.selected.min((asset_count + defi_count).saturating_sub(1));
    let (tables, defi) = if defi_count > 0 {
        let [assets, area] = hyperliquid_defi_areas(tables, asset_count, defi_count);
        let table = hyperliquid_defi_table(rate, hidden, Some(&statistics.history), defi_tokens, statistics.hypercore_balances.as_ref(), area.width, |_| false);
        (assets, Some((area, table)))
    } else {
        (tables, None)
    };
    let native_count = rows.partition_point(|row| row.id.is_native());
    let (native, tokens) = rows.split_at(native_count);
    let mut sections = Vec::new();
    match (native.is_empty(), tokens.is_empty()) {
        (true, true) if defi.is_none() => {
            let title = if statistics.filter.is_empty() { "No assets" } else { "No matching assets" };
            frame.render_widget(statistics_table(rate, Vec::new(), title.into()), tables);
        }
        (true, true) => {}
        (false, true) => sections.push((native, tables, 0, "Native Assets")),
        (true, false) => sections.push((tokens, tables, 0, "Contract Tokens")),
        (false, false) => {
            let native_percent = (native.len() * 100 / rows.len()).clamp(25, 75) as u16;
            let minimum = 4.min(tables.height / 2);
            let native_minimum = if selected < native_count { 4.min(tables.height - minimum) } else { minimum };
            let token_minimum = if (native_count..asset_count).contains(&selected) { 4.min(tables.height - minimum) } else { minimum };
            let native_height = (u32::from(tables.height) * u32::from(native_percent) / 100) as u16;
            let native_height = native_height.clamp(native_minimum, tables.height - token_minimum);
            let [native_area, token_area] = Layout::vertical([Constraint::Length(native_height), Constraint::Fill(1)]).areas(tables);
            sections.extend([(native, native_area, 0, "Native Assets"), (tokens, token_area, native_count, "Contract Tokens")]);
        }
    }
    let sections: Vec<_> = sections
        .into_iter()
        .map(|(rows, area, start, title)| {
            let ids = rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
            let table = statistics_table(rate, rows.iter().map(|row| statistics_row(rate, hidden, row)).collect(), title.into());
            (ids, table, area, start)
        })
        .collect();
    statistics.range_click_targets = targets;
    for (ids, table, area, start) in sections {
        if (start..start + ids.len()).contains(&selected) {
            statistics.visible_rows = area.height.saturating_sub(3);
        }
        let is_native = ids[0].is_native();
        let scroll = if is_native { &mut statistics.native_scroll } else { &mut statistics.token_scroll };
        render_stateful_table(frame, area, table, selected.checked_sub(start), ids.len(), scroll);
        let visible_rows = usize::from(area.height.saturating_sub(3));
        for (index, id) in ids.into_iter().skip(*scroll).take(visible_rows).enumerate() {
            let rect = Rect::new(area.left().saturating_add(1), area.top() + 2 + index as u16, area.width.saturating_sub(2), 1);
            statistics.asset_click_targets.push((hit_target(rect), id));
        }
    }
    if let Some((area, table)) = defi {
        if selected >= asset_count {
            statistics.visible_rows = area.height.saturating_sub(3);
        }
        render_stateful_table(frame, area, table, selected.checked_sub(asset_count), defi_count, &mut statistics.defi_scroll);
    }
}

fn render_analytics(frame: &mut Frame, area: Rect, rate: &DisplayRate, rows: &[StatisticsAsset<'_>], app_wallets: &[primitives::Wallet], statistics: &wallet_session::statistics::Statistics) {
    let mut holdings: Vec<_> = rows.iter().filter_map(|row| Some((row, row.usd?))).filter(|(_, value)| value.is_finite() && *value > 0.0).collect();
    holdings.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.symbol.cmp(b.0.symbol)).then_with(|| a.0.id.to_string().cmp(&b.0.id.to_string())));
    let total: f64 = holdings.iter().map(|(_, value)| value).sum();
    if total == 0.0 {
        frame.render_widget(Paragraph::new("No priced holdings").centered(), area);
        return;
    }
    let range = statistics.history.range;
    let area = area.inner(ratatui::layout::Margin::new(1, 0));
    let width = usize::from(area.width);
    let mut lines = vec![analytics_row(
        width,
        Span::styled(rate.balance(total), Style::default().add_modifier(Modifier::BOLD)),
        Span::styled(format!("{} holdings", holdings.len()), Style::default().fg(MUTED)),
    )];
    let mut headings = Vec::new();
    let mut section = |lines: &mut Vec<Line<'static>>, title: String, color| {
        headings.push(lines.len());
        let mut heading = Line::styled(title, Style::default().fg(color).add_modifier(Modifier::BOLD));
        let rule = width.saturating_sub(heading.width() + 1);
        if rule > 0 {
            heading.push_span(Span::styled(format!(" {}", "─".repeat(rule)), Style::default().fg(MUTED)));
        }
        lines.push(heading);
    };
    let height = usize::from(area.height.saturating_sub(2));
    let mut wallet_totals = Vec::new();
    if statistics.performance || (statistics.analytics_wallet.is_none() && app_wallets.len() > 1) {
        for wallet in app_wallets.iter().filter(|wallet| statistics.analytics_wallet.as_ref().is_none_or(|id| id == &wallet.id)) {
            let totals = market_totals(holdings.iter().filter_map(|(row, _)| {
                let position = statistics.wallet_asset(&row.id, &wallet.id)?;
                Some((position.usd?, position.pnl_usd()))
            }));
            if let Some((usd, pnl)) = totals
                && usd > 0.0
            {
                wallet_totals.push((wallet.name.as_str(), usd, pnl));
            }
        }
        wallet_totals.sort_by(|a, b| b.1.total_cmp(&a.1));
    }
    if statistics.performance {
        let wallet_rows = wallet_totals.len().min(height.saturating_sub(8).max(1));
        let mut changes = holdings
            .iter()
            .filter_map(|(row, usd)| {
                let (amount, percent) = rate.pnl(*usd, row.pnl_usd()?)?;
                Some((row.symbol, amount, percent))
            })
            .collect::<Vec<_>>();
        changes.sort_by(|a, b| b.2.total_cmp(&a.2));
        section(&mut lines, format!("{} returns · {}/{} priced positions", range.label(), changes.len(), holdings.len()), ACCENT);
        if let (Some(best), Some(worst)) = (changes.first(), changes.last()) {
            if best.2 == worst.2 {
                lines.push(analytics_row(width, Span::raw("Return"), Span::raw(format!("{:+.2}%", best.2))));
            } else {
                for (label, (symbol, _, percent)) in [("Best ", best), ("Worst", worst)] {
                    lines.push(analytics_row(width, Span::raw(format!("{label}  {symbol:.10}")), Span::raw(format!("{percent:+.2}%"))));
                }
            }
            changes.retain(|(_, amount, _)| *amount != 0.0);
            changes.sort_by(|a, b| b.1.total_cmp(&a.1));
            let positive = changes.partition_point(|(_, amount, _)| *amount > 0.0);
            let (gains, losses) = changes.split_at_mut(positive);
            losses.reverse();
            let room = height.saturating_sub(lines.len() + 2 + wallet_rows);
            let gain_rows = room.div_ceil(2).max(room.saturating_sub(losses.len().max(1))).min(gains.len().max(1));
            for (title, entries, limit, color) in [("Largest gains", gains, gain_rows, SUCCESS), ("Largest losses", losses, room.saturating_sub(gain_rows), DANGER)] {
                section(&mut lines, title.into(), color);
                if entries.is_empty() {
                    lines.push(Line::styled("None", Style::default().fg(MUTED)));
                }
                for &(symbol, amount, percent) in entries.iter().take(limit.min(5)) {
                    lines.push(analytics_row(width, Span::raw(format!("{symbol:.10}")), statistics_pnl(rate, Some((amount, percent)))));
                }
            }
        } else {
            lines.push(Line::raw("Market changes unavailable"));
        }
        if wallet_rows > 0 {
            section(&mut lines, format!("Wallet PnL · {} · {wallet_rows}/{}", range.label(), wallet_totals.len()), ACCENT);
            for (name, usd, pnl) in wallet_totals.into_iter().take(wallet_rows) {
                lines.push(analytics_row(width, Span::raw(format!("{name:.14}")), statistics_pnl(rate, pnl.and_then(|amount| rate.pnl(usd, amount)))));
            }
        }
    } else {
        let top: f64 = holdings.iter().take(3).map(|(_, usd)| usd).sum();
        section(&mut lines, format!("Asset allocation · Top {} · {:.1}%", holdings.len().min(3), 100.0 * top / total), ACCENT);
        let mut assets = Vec::new();
        let mut funds = [0.0; 3];
        for (row, usd) in &holdings {
            assets.push((row.symbol, *usd));
            if let (Some(balance), Some(price)) = (&row.balance, row.price) {
                for (sum, quantity) in funds.iter_mut().zip([balance.available.clone(), balance.staked.clone(), &balance.locked + &balance.frozen]) {
                    *sum += BigNumberFormatter::f64_value(quantity, row.decimals) * price.price;
                }
            }
        }
        let mut wallets: Vec<_> = wallet_totals.iter().map(|&(name, usd, _)| (name, usd)).collect();
        let room = height.saturating_sub(5);
        const MAX_ASSETS: usize = 10;
        let allocation_rows = assets.len().min(MAX_ASSETS + 1);
        let wallet_rows = wallets.len().min(room.saturating_sub(allocation_rows + 1).max(2));
        let asset_rows = room.saturating_sub(wallet_rows + usize::from(wallet_rows > 0)).max(1);
        if assets.len() > MAX_ASSETS || assets.len() > asset_rows {
            let others = assets.drain((asset_rows - 1).min(MAX_ASSETS)..).map(|(_, value)| value).sum();
            assets.push(("Others", others));
        }
        lines.extend(allocation_lines(area.width, assets, total));
        section(&mut lines, "Balances".into(), ACCENT);
        for (label, value) in ["Available", "Staked", "Locked / frozen"].into_iter().zip(funds) {
            lines.push(analytics_row(width, Span::raw(label), Span::raw(format!("{}  {:>5.1}%", rate.balance(value), 100.0 * value / total))));
        }
        if wallet_rows > 0 {
            let overlap = wallets.iter().map(|(_, v)| v).sum::<f64>() > total * 1.00000001;
            let title = if overlap { "Wallet shares · overlap" } else { "Wallet shares" };
            section(&mut lines, format!("{title} · {wallet_rows}/{}", wallets.len()), ACCENT);
            wallets.truncate(wallet_rows);
            lines.extend(allocation_lines(area.width, wallets, total));
        }
    }
    let [body, note] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    let spare = usize::from(body.height).saturating_sub(lines.len());
    let top_padding = spare > headings.len();
    let after_heading = spare > 2 * headings.len();
    for (index, heading) in headings.into_iter().enumerate().rev() {
        if after_heading {
            lines.insert(heading + 1, Line::default());
        }
        if index < spare {
            lines.insert(heading, Line::default());
        }
    }
    if top_padding {
        lines.insert(0, Line::default());
    }
    frame.render_widget(Paragraph::new(lines), body);
    frame.render_widget(Paragraph::new("Priced assets · excludes DeFi table").centered().style(Style::default().fg(MUTED)), note);
}

fn analytics_row(width: usize, label: Span<'static>, value: Span<'static>) -> Line<'static> {
    let padding = width.saturating_sub(label.width() + value.width()).max(1);
    Line::from(vec![label, Span::raw(" ".repeat(padding)), value])
}

fn allocation_lines(width: u16, values: Vec<(&str, f64)>, total: f64) -> Vec<Line<'static>> {
    let colors = [ACCENT, CONVERSION, Color::Magenta, WARN, SUCCESS, Color::Blue];
    let width = usize::from(width.saturating_sub(21));
    values
        .into_iter()
        .enumerate()
        .map(|(index, (symbol, value))| {
            let share = value / total;
            let filled = ((width as f64 * share).round() as usize).min(width);
            Line::from(vec![
                Span::raw(format!("{symbol:<13.13} ")),
                Span::styled("█".repeat(filled), Style::default().fg(colors[index % colors.len()])),
                Span::styled("─".repeat(width - filled), Style::default().fg(MUTED)),
                Span::raw(format!(" {:>5.1}%", share * 100.0)),
            ])
        })
        .collect()
}

fn render_statistics_panels(frame: &mut Frame, area: Rect, actions_block: Block<'_>, actions: Vec<Line<'_>>, summary: Vec<Line<'_>>) -> (Rect, Rect) {
    let summary = Paragraph::new(summary).block(Block::bordered().title("Statistics Summary")).wrap(Wrap { trim: true });
    let actions_width = 30;
    let side_by_side = area.width >= 76;
    let summary_width = if side_by_side { area.width - actions_width } else { area.width };
    let summary_height = summary.line_count(summary_width.saturating_sub(2)) as u16 + 1;
    let actions = Paragraph::new(actions).block(actions_block).wrap(Wrap { trim: true });
    if side_by_side {
        let [panels, tables] = Layout::vertical([Constraint::Length(summary_height.max(5)), Constraint::Min(4)]).areas(area);
        let [actions_area, summary_area] = Layout::horizontal([Constraint::Length(actions_width), Constraint::Fill(1)]).areas(panels);
        frame.render_widget(actions, actions_area);
        frame.render_widget(summary, summary_area);
        (tables, summary_area)
    } else {
        let actions_height = actions.line_count(area.width.saturating_sub(2)) as u16;
        let [actions_area, summary_area, tables] = Layout::vertical([Constraint::Length(actions_height), Constraint::Length(summary_height), Constraint::Min(4)]).areas(area);
        frame.render_widget(actions, actions_area);
        frame.render_widget(summary, summary_area);
        (tables, summary_area)
    }
}

fn render_range(frame: &mut Frame, panel: Rect, selected: PnlRange, hint: &'static str) -> Vec<(HitTarget, PnlRange)> {
    if panel.height < 3 || panel.width < 3 {
        return Vec::new();
    }
    let labels_width = PnlRange::ALL.iter().map(|range| range.label().len() + 2).sum::<usize>();
    let spaced_width = labels_width + PnlRange::ALL.len() - 1;
    let inner = usize::from(panel.width - 2);
    let mut line = if inner >= labels_width + hint.len() { shortcut_hints(hint) } else { Line::default() };
    let spaced = inner >= spaced_width + line.width();
    let mut targets = Vec::new();
    let y = panel.bottom() - 2;
    for range in PnlRange::ALL {
        let label = format!("[{}]", range.label());
        let x = panel.x + 1 + line.width() as u16;
        let area = Rect::new(x, y, label.len() as u16, 1);
        if area.right() >= panel.right() {
            break;
        }
        targets.push((hit_target(area), range));
        let style = if range == selected {
            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED)
        };
        line.push_span(Span::styled(label, style));
        if spaced {
            line.push_span(" ");
        }
    }
    frame.render_widget(line, Rect::new(panel.x + 1, y, panel.width - 2, 1));
    targets
}

fn statistics_sort_line(currency: &str, selected: SortMetric, ascending: bool) -> Line<'static> {
    let mut line = Line::raw("Sort  :");
    for metric in SortMetric::ALL {
        line.push_span(Span::raw(" "));
        let label = format!("[{}]", metric.label(currency));
        if metric == selected {
            line.push_span(Span::styled(label, Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)));
        } else {
            line.push_span(Span::styled(label, Style::default().fg(MUTED)));
        }
    }
    line.push_span(Span::raw(if ascending { " ↑" } else { " ↓" }));
    line
}

fn statistics_asset_summary(rate: &DisplayRate, hidden: bool, row: &StatisticsAsset<'_>) -> Vec<Line<'static>> {
    let total = Line::raw(format!("Total: {}", balance_text(hidden, || statistics_exact_balance(row))));
    let price = Line::from([Span::raw("Price: ")].into_iter().chain(format_market_price_spans(rate, row.price.map(|p| p.price), row.change)).collect::<Vec<_>>());
    if hidden {
        return vec![total, price, Line::raw(format!("Value: {MASK}"))];
    }
    let usd = row.usd.map_or_else(|| "-".to_string(), |v| rate.balance(v));
    let mut value = vec![Span::raw(format!("Value: {usd}"))];
    if let Some((amount, percentage)) = row.usd.zip(row.pnl_usd()).and_then(|(usd, pnl)| rate.pnl(usd, pnl)) {
        let (amount, color) = format_pnl_amount(rate, amount, percentage);
        value.push(Span::styled(format!(" ({amount})"), Style::default().fg(color)));
    } else if row.usd.is_some() {
        value.push(Span::styled(" (—)", Style::default().fg(MUTED)));
    }
    vec![total, price, Line::from(value)]
}

fn statistics_exact_balance(row: &StatisticsAsset<'_>) -> String {
    row.quantity.as_ref().map_or_else(|| "-".to_string(), |quantity| Decimal::new(quantity.clone(), i64::from(row.decimals)).to_plain_string())
}

fn statistics_summary(rate: &DisplayRate, hidden: bool, range: &str, rows: &[StatisticsAsset<'_>], defi: Option<(f64, Option<f64>)>) -> Line<'static> {
    if hidden {
        return Line::raw(format!("Total {MASK}  {range} PnL {MASK}"));
    }
    let totals = market_totals(rows.iter().filter_map(|row| Some((row.usd?, row.pnl_usd()))).chain(defi));
    let usd = totals.map(|(usd, _)| usd);
    let pnl = totals.and_then(|(usd, pnl)| rate.pnl(usd, pnl?));
    let usd_text = usd.map_or_else(|| "-".into(), |v| rate.balance(v));
    Line::from(vec![Span::raw(format!("Total {usd_text}  {range} PnL ")), statistics_pnl(rate, pnl)])
}

fn statistics_pnl(rate: &DisplayRate, pnl: Option<(f64, f64)>) -> Span<'static> {
    let (pnl_text, pnl_color) = pnl.map_or(("—".into(), MUTED), |(amount, percentage)| {
        let (amount, color) = format_pnl_amount(rate, amount, percentage);
        (format!("{amount} {percentage:+.2}%"), color)
    });
    Span::styled(pnl_text, Style::default().fg(pnl_color))
}

fn statistics_table(rate: &DisplayRate, rows: Vec<Row<'static>>, title: String) -> Table<'static> {
    Table::new(rows, [Constraint::Fill(2), Constraint::Fill(2), Constraint::Fill(3), Constraint::Fill(3)])
        .header(Row::new(["Asset".into(), "Balance".into(), "Price".into(), format!("{} Value", rate.currency.symbol())]).style(Style::default().fg(ACCENT)))
        .block(Block::default().borders(Borders::ALL).title(title))
        .row_highlight_style(Style::default().bg(Color::DarkGray).fg(Color::White).add_modifier(Modifier::BOLD))
}

fn statistics_row(rate: &DisplayRate, hidden: bool, row: &StatisticsAsset<'_>) -> Row<'static> {
    Row::new([
        Cell::from(row.symbol.to_string()),
        Cell::from(balance_text(hidden, || format_unit_amount(row.quantity.as_ref(), row.decimals))),
        Cell::from(Line::from(format_market_price_spans(rate, row.price.map(|p| p.price), row.change))),
        Cell::from(portfolio_usd_balance(rate, hidden, row.usd, row.pnl_usd(), u16::MAX)),
    ])
}

fn shortcut_hints(mut text: &str) -> Line<'_> {
    let mut line = Line::default();
    while let Some(start) = text.find('[')
        && let Some(end) = text[start..].find(']')
    {
        let (prefix, rest) = text.split_at(start);
        let (key, suffix) = rest.split_at(end + 1);
        line.push_span(Span::raw(prefix));
        line.push_span(Span::styled(key, Style::default().fg(ACCENT)));
        text = suffix;
    }
    line.push_span(Span::raw(text));
    line
}

fn action_shortcuts(actions: &[(&'static str, &'static str, bool)]) -> Line<'static> {
    let mut spans = Vec::new();
    for &(key, label, enabled) in actions {
        if !spans.is_empty() {
            spans.push(Span::raw("  "));
        }
        if enabled {
            spans.extend([Span::styled(key, Style::default().fg(ACCENT)), Span::raw(label)]);
        } else {
            spans.extend([Span::styled(key, Style::default().fg(MUTED)), Span::styled(label, Style::default().fg(MUTED))]);
        }
    }
    Line::from(spans)
}

fn render_portfolio(frame: &mut Frame, area: Rect, app: &mut App) {
    let display = app.display_rate();
    let hidden = app.portfolio.balances_hidden;
    let rate = &display;
    let groups = app.filtered_portfolio_groups();
    let native_group_count = groups.partition_point(PortfolioGroup::is_native);
    let defi_count = app.filtered_hypercore_tokens().count();
    let show_defi = defi_count > 0;
    let defi_value = show_defi.then(|| app.hypercore_portfolio_value(&groups)).flatten();
    let total_count = groups.len();

    let filtered = !app.portfolio_filter.is_empty();
    let (title, actions) = if app.portfolio_filtering {
        ("Portfolio Actions".to_string(), vec![Line::from(format!("Filter: {}_", app.portfolio_filter)), action_shortcuts(&[("[Enter]", " Done", true)])])
    } else {
        let title = if filtered {
            format!("Portfolio Actions · Filter: {}", app.portfolio_filter)
        } else {
            "Portfolio Actions".to_string()
        };
        let can_swap = app.portfolio_swap_holding(&groups).is_some();
        let can_add_token = app.portfolio_add_token_chain_index(&groups).is_some();
        let mut tools = vec![("[/]", " Filter", true)];
        if filtered {
            tools.push(("[Esc]", " Clear", true));
        }
        tools.extend([("[r]", " Refresh", true), ("[c]", " Currency", true), ("[d]", " Remove", !app.monero_only())]);
        (
            title,
            vec![
                action_shortcuts(&[("[w]", " Swap", can_swap), ("[a]", " Add Chain", app.can_manage_chains()), ("[t]", " Add Token", can_add_token), ("[p]", " Pin/Unpin", true)]),
                action_shortcuts(&tools),
            ],
        )
    };
    let compact = area.width < 72;
    let actions = if compact && !app.portfolio_filtering { vec![shortcut_hints("[/] Filter  [r] Refresh")] } else { actions };
    let bar = Paragraph::new(actions).block(Block::default().borders(Borders::ALL).title(title));
    let content = render_action_bar(frame, area, bar);
    let mut lines = vec![portfolio_title(rate, hidden, &groups, defi_value)];
    lines.extend(fiat_reference(app));
    let [summary, tables] = Layout::vertical([Constraint::Length(lines.len() as u16), Constraint::Min(2)]).areas(content);
    frame.render_widget(Paragraph::new(lines), summary);

    let mut rows: Vec<Row> = groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let row_index = index;
            let first_chain = group.holdings[0].asset.chain();
            let same_chain = group.holdings.iter().all(|holding| holding.asset.chain() == first_chain);
            let chain_label = if group.holdings.len() == 1 {
                ChainAsset::from_chain(first_chain).network_name
            } else if same_chain {
                format!("{} ({} addrs)", ChainAsset::from_chain(first_chain).network_name, group.holdings.len())
            } else {
                format!("{} chains", group.holdings.len())
            };
            let combined = group.combined_balance();
            let units = balance_text(hidden, || match &combined {
                Some((balance, decimals)) => format_unit_amount(Some(&balance.available), *decimals),
                None => "-".to_string(),
            });
            let balance_status = app.group_balance_status(group);
            let price_status = app.group_price_status(group);
            let local_scan = first_chain.requires_local_scan();
            let asset_status = if local_scan { balance_status.clone() } else { app.group_fetch_status(group) };

            let indicator = fetch_status_span(&asset_status, app.spinner_tick).unwrap_or_else(|| Span::raw(" "));
            let mut asset_label = pinned_asset_label(format!("{} ({})", group.symbol, group.display_name), group.pinned);
            asset_label.spans.splice(0..0, [indicator, Span::raw(" ")]);
            let asset_cell = Cell::from(asset_label);

            let mut balance_spans = vec![Span::raw(units)];
            if local_scan && group.holdings[0].balance.is_none() {
                balance_spans = scan_status(app, &group.holdings[0]).spans;
            } else if let Some(indicator) = fetch_status_span(&balance_status, app.spinner_tick) {
                balance_spans.push(Span::raw(" "));
                balance_spans.push(indicator);
            }
            let mut balance_lines = vec![Line::from(balance_spans)];
            if let Some((balance, component_decimals)) = combined {
                for (label, amount) in [("Staked", &balance.staked), ("Frozen", &balance.frozen), ("Locked", &balance.locked)] {
                    if amount > &num_bigint::BigUint::ZERO {
                        let amount_text = balance_text(hidden, || format_unit_amount(Some(amount), component_decimals));
                        let component_color = if row_index == app.portfolio_selected { Color::LightBlue } else { Color::Blue };
                        balance_lines.push(Line::from(Span::styled(format!("{label}: {amount_text}"), Style::default().fg(component_color))));
                    }
                }
            }
            let balance_height = balance_lines.len() as u16;
            let balance_cell = Cell::from(Text::from(balance_lines));

            let price_cell = format_usd_price_cell(rate, group.representative_price.as_ref(), &price_status, app.spinner_tick);
            let usd_balance = portfolio_usd_balance(rate, hidden, group.total_usd, group.pnl_24h_usd, area.width.saturating_sub(6) / 5);
            let row_height = balance_height.max(usd_balance.height() as u16);

            let style = if row_index == app.portfolio_selected {
                Style::default().bg(Color::DarkGray).fg(Color::White).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };

            let cells = if compact {
                vec![asset_cell, balance_cell, Cell::from(usd_balance)]
            } else {
                vec![asset_cell, Cell::from(chain_label), balance_cell, price_cell, Cell::from(usd_balance)]
            };
            Row::new(cells).height(row_height).style(style)
        })
        .collect();
    let asset_area = if show_defi {
        let [assets, defi] = hyperliquid_defi_areas(tables, total_count, defi_count);
        let table = hyperliquid_defi_table(rate, hidden, None, app.filtered_hypercore_tokens(), app.hypercore_balances.as_ref(), defi.width, |token| {
            app.portfolio.pins.contains(&format!("defi:{}", token.index))
        });
        if app.portfolio_selected >= total_count {
            app.scroll.visible_rows.set(defi.height.saturating_sub(3));
        }
        render_stateful_table(frame, defi, table, app.portfolio_selected.checked_sub(total_count), defi_count, &mut app.scroll.portfolio_defi);
        if total_count == 0 {
            return;
        }
        assets
    } else {
        tables
    };
    if app.portfolio_selected < total_count {
        app.scroll.visible_rows.set(asset_area.height.saturating_sub(3));
    }
    let selected_native = (app.portfolio_selected < native_group_count).then_some(app.portfolio_selected);
    let selected_token = app.portfolio_selected.checked_sub(native_group_count);
    let token_rows = rows.split_off(native_group_count);
    let native_table = portfolio_table(compact, rate, rows, "Native Assets");
    let token_table = portfolio_table(compact, rate, token_rows, "Contract Tokens");

    match (native_group_count, total_count - native_group_count) {
        (0, 0) => {
            let table = portfolio_table(compact, rate, Vec::new(), "Assets");
            render_stateful_table(frame, asset_area, table, None, 0, &mut app.scroll.portfolio_native);
        }
        (0, token_count) => {
            render_stateful_table(frame, asset_area, token_table, selected_token, token_count, &mut app.scroll.portfolio_tokens);
        }
        (native_count, 0) => {
            render_stateful_table(frame, asset_area, native_table, selected_native, native_count, &mut app.scroll.portfolio_native);
        }
        (native_count, token_count) => {
            let native_percent = (native_count * 100 / total_count).clamp(25, 75) as u16;
            let constraints = if show_defi && asset_area.height >= 8 {
                let native_height = (u32::from(asset_area.height) * u32::from(native_percent) / 100) as u16;
                [Constraint::Length(native_height.clamp(4, asset_area.height - 4)), Constraint::Fill(1)]
            } else {
                [Constraint::Percentage(native_percent), Constraint::Percentage(100 - native_percent)]
            };
            let sections = Layout::vertical(constraints).split(asset_area);
            if app.portfolio_selected < total_count {
                app.scroll.visible_rows.set(sections[usize::from(selected_native.is_none())].height.saturating_sub(3));
            }
            render_stateful_table(frame, sections[0], native_table, selected_native, native_count, &mut app.scroll.portfolio_native);
            render_stateful_table(frame, sections[1], token_table, selected_token, token_count, &mut app.scroll.portfolio_tokens);
        }
    }
}

fn hyperliquid_defi_areas(area: Rect, asset_count: usize, defi_count: usize) -> [Rect; 2] {
    if asset_count == 0 {
        return [Rect::default(), area];
    }
    let max_defi_height = (area.height / 3).max(4);
    let defi_height = (defi_count.saturating_add(3).max(4)).min(usize::from(max_defi_height)) as u16;
    Layout::vertical([Constraint::Fill(1), Constraint::Length(defi_height)]).areas(area)
}

fn pinned_asset_label(label: String, pinned: bool) -> Line<'static> {
    if pinned {
        Line::from(vec![Span::styled("★ ", Style::default().fg(Color::Yellow)), Span::raw(label)])
    } else {
        Line::from(label)
    }
}

fn hyperliquid_defi_table<'a>(
    rate: &DisplayRate,
    hidden: bool,
    history: Option<&History>,
    tokens: impl IntoIterator<Item = &'a HypercoreTokenBalance>,
    balances: Option<&HypercoreBalances>,
    width: u16,
    is_pinned: impl Fn(&HypercoreTokenBalance) -> bool,
) -> Table<'static> {
    let pnl_width = width.saturating_sub(5).saturating_mul(3) / 10;
    let mut subtotal = None;
    let mut unpriced = false;
    let rows: Vec<_> = tokens
        .into_iter()
        .map(|token| {
            let usd = token.usd_value();
            if let Some(usd) = usd {
                *subtotal.get_or_insert(0.0) += usd;
            } else {
                unpriced = true;
            }
            let balance = balance_text(hidden, || token.balance().map_or_else(|| "—".to_string(), |amount| amount.normalized().to_plain_string()));
            let (change, pnl) = match history {
                Some(history) => (history.defi_change(token), history.defi_pnl(token)),
                None => (token.price_change_24h(), token.market_pnl()),
            };
            let value = portfolio_usd_balance(rate, hidden, usd, pnl, pnl_width);
            let height = value.height() as u16;
            Row::new([
                Cell::from(pinned_asset_label(token.symbol.clone(), is_pinned(token))),
                Cell::from(balance),
                Cell::from(Line::from(format_market_price_spans(rate, token.usd_price(), change))),
                Cell::from(value),
            ])
            .height(height)
        })
        .collect();
    let partial = unpriced || balances.is_some_and(|balances| balances.spot_error.is_some() || balances.earn_error.is_some());
    let mut title = "Hyperliquid DeFi".to_string();
    if let Some(subtotal) = subtotal {
        title.push_str(&format!(" · {}", balance_text(hidden, || rate.balance(subtotal))));
    }
    if partial {
        title.push_str(if subtotal.is_some() { " · Partial" } else { " · Balance value unavailable" });
    }
    Table::new(rows, [Constraint::Fill(2), Constraint::Fill(2), Constraint::Fill(3), Constraint::Fill(3)])
        .header(Row::new(["Asset".into(), "Balance".into(), "Price".into(), format!("{} Balance", rate.currency.symbol())]).style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)))
        .block(Block::default().borders(Borders::ALL).title(title))
        .row_highlight_style(Style::default().bg(Color::DarkGray).fg(Color::White).add_modifier(Modifier::BOLD))
}

fn portfolio_table(compact: bool, rate: &DisplayRate, rows: Vec<Row<'static>>, title: &'static str) -> Table<'static> {
    if compact {
        return Table::new(rows, [Constraint::Percentage(32), Constraint::Percentage(35), Constraint::Percentage(33)])
            .header(Row::new(["Asset".to_string(), "Balance".into(), rate.currency.symbol().to_string()]).style(Style::default().fg(ACCENT)))
            .block(Block::bordered().title(title));
    }
    Table::new(
        rows,
        [Constraint::Percentage(20), Constraint::Percentage(15), Constraint::Percentage(20), Constraint::Percentage(25), Constraint::Percentage(20)],
    )
    .header(
        Row::new(vec![
            "Asset".to_string(),
            "Chain".into(),
            "Balance".into(),
            format!("{} Price", rate.currency.symbol()),
            format!("{} Balance", rate.currency.symbol()),
        ])
        .style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
    )
    .block(Block::default().borders(Borders::ALL).title(title))
}

fn format_receive_total(balance: Option<&AssetBalance>, decimals: u32) -> String {
    format_unit_amount(balance.map(total_asset_quantity).as_ref(), decimals)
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

pub(crate) fn format_price_spans(rate: &DisplayRate, price: Option<&Price>) -> Vec<Span<'static>> {
    format_market_price_spans(rate, price.map(|price| price.price), price.map(|price| price.price_change_percentage_24h))
}

fn format_market_price_spans(rate: &DisplayRate, price: Option<f64>, change: Option<f64>) -> Vec<Span<'static>> {
    let Some((price_text, change)) = rate.market_price(price, change) else {
        return vec![Span::raw("-")];
    };
    let Some(pct) = change else {
        return vec![Span::raw(price_text), Span::styled(" (—)", Style::default().fg(MUTED))];
    };
    let color = if pct > 0.0 {
        SUCCESS
    } else if pct < 0.0 {
        DANGER
    } else {
        MUTED
    };

    vec![Span::raw(format!("{price_text} ")), Span::styled(format!("({pct:+.2}%)"), Style::default().fg(color))]
}

fn spinner_glyph(spinner_tick: usize) -> &'static str {
    SPINNER[spinner_tick % SPINNER.len()]
}

fn fetch_status_span(status: &FetchStatus, spinner_tick: usize) -> Option<Span<'static>> {
    match status {
        FetchStatus::Idle => None,
        FetchStatus::Pending => Some(Span::styled(spinner_glyph(spinner_tick).to_string(), Style::default().fg(ACCENT))),
        FetchStatus::Success => Some(Span::styled("✓", Style::default().fg(SUCCESS))),
        FetchStatus::Failed(_) => Some(Span::styled("✗", Style::default().fg(DANGER))),
    }
}

fn append_detail_fetch_status(spans: &mut Vec<Span<'static>>, status: &FetchStatus, spinner_tick: usize) {
    if let Some(indicator) = fetch_status_span(status, spinner_tick) {
        spans.push(Span::raw(" "));
        spans.push(indicator);
    }
    if let FetchStatus::Failed(err) = status {
        spans.push(Span::styled(format!(" ({err})"), Style::default().fg(DANGER)));
    }
}

fn format_usd_price_cell(rate: &DisplayRate, price: Option<&Price>, status: &FetchStatus, spinner_tick: usize) -> Cell<'static> {
    let mut spans = format_price_spans(rate, price);
    if let Some(indicator) = fetch_status_span(status, spinner_tick) {
        spans.push(Span::raw(" "));
        spans.push(indicator);
    }
    Cell::from(Line::from(spans))
}

fn portfolio_usd_balance(rate: &DisplayRate, hidden: bool, usd: Option<f64>, pnl: Option<f64>, width: u16) -> Text<'static> {
    if hidden {
        return Text::from(MASK);
    }
    let Some(value) = usd.filter(|_| rate.units_per_usd.is_some()) else { return Text::from("-") };
    let balance = rate.balance(value);
    let (amount, color) = pnl.and_then(|pnl| rate.pnl(value, pnl)).map_or(("—".into(), MUTED), |(amount, pct)| format_pnl_amount(rate, amount, pct));
    let change = Span::styled(format!("({amount})"), Style::default().fg(color));
    if balance.len() + 1 + change.width() <= usize::from(width) {
        Text::from(Line::from(vec![Span::raw(balance), Span::raw(" "), change]))
    } else {
        Text::from(vec![Line::from(balance), Line::from(change)])
    }
}

fn format_pnl_span_parts(rate: &DisplayRate, amount: f64, pct: f64) -> (String, Color) {
    let (amount, color) = format_pnl_amount(rate, amount, pct);
    (format!("({amount} {pct:+.2}%)"), color)
}

fn format_pnl_amount(rate: &DisplayRate, amount: f64, pct: f64) -> (String, Color) {
    let color = if pct > 0.0 || amount > 0.0 {
        SUCCESS
    } else if pct < 0.0 || amount < 0.0 {
        DANGER
    } else {
        MUTED
    };

    (rate.signed_pnl(amount), color)
}

fn portfolio_title(rate: &DisplayRate, hidden: bool, groups: &[PortfolioGroup], defi: Option<(f64, Option<f64>)>) -> Line<'static> {
    let mut spans = vec![Span::raw(format!("Assets ({})", groups.len()))];
    if hidden {
        spans.push(Span::raw(format!("  |  Total: {MASK}")));
        return Line::from(spans);
    }
    let assets = groups.iter().filter_map(|group| Some((group.total_usd?, group.pnl_24h_usd)));
    if let Some((total_usd, total_pnl)) = market_totals(assets.chain(defi)) {
        let total_text = rate.balance(total_usd);
        let (pnl_text, pnl_color) = total_pnl.and_then(|pnl| rate.pnl(total_usd, pnl)).map_or(("(—)".into(), MUTED), |(amount, pct)| format_pnl_span_parts(rate, amount, pct));
        spans.push(Span::raw(format!("  |  Total: {total_text} ")));
        spans.push(Span::styled(pnl_text, Style::default().fg(pnl_color).add_modifier(Modifier::BOLD)));
    }
    Line::from(spans)
}

fn render_receive_layout<'a>(frame: &mut Frame, area: Rect, symbol: &str, mut actions: Line<'a>, footer: Line<'a>) -> [Rect; 2] {
    let action_bar = if actions.spans.is_empty() {
        Text::from(footer)
    } else if actions.width() + footer.width() + 4 > usize::from(area.width) {
        Text::from(vec![actions, footer])
    } else {
        actions.push_span("  ");
        actions.spans.extend(footer.spans);
        Text::from(actions)
    };

    let content = render_action_bar(frame, area, Paragraph::new(action_bar).block(Block::bordered().title(format!("Receive — {symbol}"))));
    if area.width < 78 {
        Layout::vertical([Constraint::Length(5), Constraint::Fill(1)]).areas(content)
    } else {
        Layout::horizontal([Constraint::Length(48), Constraint::Min(30)]).areas(content)
    }
}

fn receive_address_actions(width: u16, actions: &[&'static str]) -> Vec<Line<'static>> {
    let mut lines = vec![Line::default()];
    let label = Style::default().fg(Color::LightMagenta);
    let mut row = shortcut_hints("[y] Copy Address").style(label);
    for action in actions {
        let hint = shortcut_hints(action).style(label);
        if row.width() + 2 + hint.width() > usize::from(width.saturating_sub(2)) {
            lines.push(row);
            row = hint;
        } else {
            row.push_span("  ");
            row.spans.extend(hint.spans);
        }
    }
    lines.push(row);
    lines
}

fn receive_balance_lines(
    app: &App,
    asset: &Asset,
    (balance, balance_status): (Option<&AssetBalance>, &FetchStatus),
    (price, price_status): (Option<&Price>, FetchStatus),
    usd_text: &str,
    rate: &DisplayRate,
    width: u16,
) -> Vec<Line<'static>> {
    let hidden = app.portfolio.balances_hidden;
    let mut lines = Vec::new();
    let unit_text = balance_text(hidden, || balance.and_then(|b| BigNumberFormatter::plain_value(total_asset_quantity(b), asset.decimals).ok()).unwrap_or_else(|| "-".into()));
    let breakdown = balance.map(|b| receive_breakdown(b, asset, price, rate, hidden, width)).unwrap_or_default();
    if breakdown.is_empty() {
        lines.push(Line::from(""));
    }

    let label_width = if breakdown.is_empty() { 7 } else { 12 };
    let mut price_spans = vec![Span::styled(format!("{:<label_width$} : ", "Price"), Style::default().fg(MUTED))];
    price_spans.extend(format_price_spans(rate, price));
    append_detail_fetch_status(&mut price_spans, &price_status, app.spinner_tick);
    lines.push(Line::from(price_spans));

    let bold = Style::default().add_modifier(Modifier::BOLD);
    let mut total = receive_balance_row(
        Span::styled(format!("{:<label_width$} : ", "Balance"), Style::default().fg(MUTED)),
        Span::styled(format!("{unit_text} {}", asset.symbol), bold),
        Span::styled(format!(" | {usd_text}"), bold),
        width,
    );
    if let Some(line) = total.last_mut() {
        append_detail_fetch_status(&mut line.spans, balance_status, app.spinner_tick);
    }
    lines.extend(total);
    lines.extend(breakdown);
    lines
}

fn receive_balance_row(label: Span<'static>, amount: Span<'static>, value: Span<'static>, width: u16) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut line = Line::from(label);
    let width = usize::from(width);
    if line.width() + amount.width() > width {
        lines.push(line);
        line = Line::raw("  ");
    }
    line.push_span(amount);
    if line.width() + value.width() > width {
        lines.push(line);
        line = Line::raw("  ");
    }
    line.push_span(value);
    lines.push(line);
    lines
}

fn receive_breakdown(balance: &AssetBalance, asset: &Asset, price: Option<&Price>, rate: &DisplayRate, hidden: bool, width: u16) -> Vec<Line<'static>> {
    let mut rows = wallet_session::app::receive_components(balance).into_iter().peekable();
    let mut lines = Vec::new();
    while let Some((label, amount)) = rows.next() {
        let branch = if rows.peek().is_some() { "├─" } else { "╰─" };
        let units = balance_text(hidden, || BigNumberFormatter::plain_value(amount, asset.decimals).unwrap_or_else(|_| "-".into()));
        let value = balance_text(hidden, || {
            let Some(price) = price.filter(|p| p.price.is_finite() && p.price > 0.0) else { return "-".into() };
            BigNumberFormatter::value_as_f64(amount, asset.decimals).map_or_else(|_| "-".into(), |qty| rate.balance(qty * price.price))
        });
        lines.extend(receive_balance_row(
            Span::styled(format!("{branch} {label:<9} : "), Style::default().fg(Color::LightBlue)),
            Span::raw(format!("{units} {}", asset.symbol)),
            Span::raw(format!(" | {value}")),
            width,
        ));
    }
    lines
}

fn render_receive(frame: &mut Frame, area: Rect, app: &mut App, symbol: &str, chain_index: usize) {
    let display = app.display_rate();
    let hidden = app.portfolio.balances_hidden;
    let rate = &display;
    let holdings = app.group_holdings(symbol);
    let selected_idx = chain_index.min(holdings.len().saturating_sub(1));
    let selected_holding = holdings.get(selected_idx);
    let local_scan = selected_holding.is_some_and(|holding| holding.asset.chain().requires_local_scan());
    let selected_starknet = selected_holding.filter(|holding| holding.asset.chain() == Chain::Starknet);
    let unsupported_contract = selected_holding.is_some_and(|holding| app.unsupported_contract(holding));
    let can_manage_starknet = !unsupported_contract && selected_starknet.is_some() && app.portfolio.active_wallet.as_ref().is_some_and(|wallet| wallet.wallet_type != primitives::WalletType::View);
    let watching = app.portfolio.active_wallet.as_ref().is_some_and(|w| w.wallet_type == primitives::WalletType::View);
    let supports_fetch_addresses = if unsupported_contract || watching {
        false
    } else if selected_starknet.is_some() {
        can_manage_starknet
    } else {
        holdings
            .iter()
            .any(|h| is_bitcoin_address_chain(h.asset.chain()) || supports_legacy_substrate_derivation(h.asset.chain()) || matches!(h.asset.chain(), Chain::Near | Chain::Ton))
    };
    let show_activate = !watching
        && !unsupported_contract
        && selected_holding.is_some_and(|holding| match holding.asset.chain() {
            Chain::Starknet => can_manage_starknet && !matches!(app.starknet_status.get(&holding.address), Some(Ok(true))),
            Chain::Ton => holding.asset.id.is_native() && !app.ton_account_active(holding),
            _ => false,
        });

    let mut actions = Vec::new();
    if !watching {
        actions.push(("[s]", " Send", !unsupported_contract));
        if !local_scan {
            let can_swap = !unsupported_contract && selected_holding.is_some_and(|holding| app.can_swap_from(&holding.asset.id, &holding.address));
            actions.push(("[w]", " Swap", can_swap));
        }
    }
    if selected_holding.is_some() {
        actions.push(("[t]", " History", true));
    }
    if supports_fetch_addresses {
        actions.push(("[f]", " Fetch Addresses", true));
    }
    let actions = action_shortcuts(&actions);
    let mut footer = shortcut_hints("[r] Refresh");
    if !local_scan || !app.monero_only() {
        footer.spans.extend(shortcut_hints("  [d] Remove").spans);
    }
    let chunks = render_receive_layout(frame, area, symbol, actions, footer);
    app.scroll.visible_rows.set(chunks[0].height.saturating_sub(2));

    let holding_len = holdings.len();
    let multi_same_chain = holdings.iter().any(|h| holdings.iter().filter(|other| other.asset.chain() == h.asset.chain()).count() > 1);

    let mut items = Vec::with_capacity(holding_len);
    let mut lines = Vec::new();
    for (idx, holding) in holdings.iter().enumerate() {
        let asset = &holding.asset;
        let chain = asset.chain();
        let network = ChainAsset::from_chain(chain).network_name;
        let type_label = address_type_label(app, chain, &holding.address);
        let label = match type_label {
            Some(kind) => {
                let display_addr = if chain == Chain::Near && !is_implicit_address(&holding.address) && holding.address.len() <= 20 {
                    holding.address.clone()
                } else {
                    shorten_mid(&holding.address, 4, 4)
                };
                format!("{kind} ({display_addr})")
            }
            None if multi_same_chain => format!("{network} ({})", shorten_mid(&holding.address, 6, 4)),
            None => network.clone(),
        };
        let price = app.portfolio.prices.get(&asset.id.to_string());
        let price_status = app.portfolio.asset_price_status(&asset.id);
        let balance = holding.balance.as_ref();
        let balance_status = holding.balance_status(&app.portfolio, app.monero_error.as_deref());
        let (price, usd) = if price.is_none() && !local_scan {
            let fallback = app.group_representative_price(symbol);
            (fallback, asset_usd_value(asset, balance, fallback))
        } else {
            (price, holding.usd_value)
        };
        let unit_text = balance_text(hidden, || format_receive_total(balance, asset.decimals));
        let usd_text = balance_text(hidden, || usd.map_or_else(|| "-".into(), |v| rate.balance(v)));
        let holding_status = combine_fetch_statuses([&balance_status, &price_status]);
        let selected = idx == selected_idx;
        let style = if selected { Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD) } else { Style::default() };
        let prefix = match fetch_status_span(&holding_status, app.spinner_tick) {
            Some(span) if selected => Span::styled(span.content, Style::default().fg(Color::Black).add_modifier(Modifier::BOLD)),
            Some(span) => span,
            None => Span::raw(" "),
        };
        let line = Line::from(vec![Span::raw(" "), prefix, Span::raw(format!(" {label}  {unit_text} {} ({usd_text})", holding.asset.symbol))]);
        items.push(ListItem::new(line).style(style));
        if !selected {
            continue;
        }
        let header = match type_label {
            Some(kind) => format!("Receive {} on {network} — {kind}", asset.symbol),
            None => format!("Receive {} on {network} ({chain})", asset.symbol),
        };
        lines.push(Line::from(Span::styled(header, Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))));
        lines.extend(receive_balance_lines(app, asset, (balance, &balance_status), (price, price_status), &usd_text, rate, chunks[1].width.saturating_sub(2)));
        if local_scan {
            lines.push(scan_status(app, holding));
        }
        lines.push(Line::from(vec![
            Span::styled("Address : ", Style::default().fg(MUTED)),
            Span::styled(holding.address.as_str(), Style::default().add_modifier(Modifier::BOLD)),
        ]));
        if !local_scan {
            lines.extend(presentation::receive_account_details(app, holding, type_label, balance, &balance_status).into_iter().map(detail_line));
            if let Some(url) = app.network.explorer_address_url(chain, &holding.address) {
                lines.push(Line::from(vec![Span::styled("Explorer: ", Style::default().fg(MUTED)), Span::raw(url)]));
            }
        }
        if unsupported_contract {
            let warning = if chain == Chain::Ton { "Signing disabled" } else { "Signing and activation disabled" };
            lines.push(Line::from(Span::styled(warning, Style::default().fg(WARN))));
        }
        let mut address_actions = Vec::new();
        if !watching && supports_execution(chain) {
            address_actions.push(if primitives::EVMChain::from_chain(chain).is_some() { "[e] Execute Contract" } else { "[e] Execute" });
        }
        if holding.supports_outputs() {
            address_actions.push("[c] Coin Control");
        }
        if show_activate {
            address_actions.push("[A] Activate");
        }
        if local_scan {
            address_actions.push("[R] Rescan");
        }
        lines.extend(receive_address_actions(chunks[1].width, &address_actions));
        lines.extend(crate::qr::render_qr_lines(&holding.address).unwrap_or_default().into_iter().map(Line::from));
    }
    if holdings.is_empty() {
        lines.push(Line::from("No active chain account available."));
    }
    let details = Paragraph::new(lines).block(Block::bordered().title("Address, Balance & QR"));
    let details = if local_scan { details.wrap(Wrap { trim: false }) } else { details };
    frame.render_widget(details, chunks[1]);
    render_stateful_list(
        frame,
        chunks[0],
        List::new(items).block(Block::bordered().title(format!("Chains ({holding_len})"))),
        selected_idx,
        holding_len,
        &mut app.scroll.receive_chains,
    );
}

fn transfer_popup(frame: &mut Frame, area: Rect, title: &str, color: Color) -> Rect {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(color))
        .title(Line::styled(format!(" {title} "), Style::default().fg(color).add_modifier(Modifier::BOLD)).centered());
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    inner
}

fn transfer_bounds(area: Rect, width: u16, height: u16) -> Rect {
    let inset = if area.width >= 80 { 4 } else { 2 };
    let width = width.min(area.width.saturating_sub(inset));
    let height = height.min(area.height.saturating_sub(if area.height >= 20 { 2 } else { 0 }));
    centered_dialog(area, width, height)
}

fn render_contract(frame: &mut Frame, area: Rect, form: &ContractForm) {
    let chain = form.network;
    let network = primitives::EVMChain::from_chain(chain);
    let body = transfer_popup(frame, area, if network.is_some() { "Execute Contract" } else { "Execute" }, ACCENT);
    let (target, action, hint) = execution_labels(chain);
    let [fields, footer] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).spacing(1).areas(body);
    let mut lines = vec![
        Line::from(network.map_or_else(|| format!(" Network         {chain}"), |network| format!(" Network         {chain} (chain ID {})", network.chain_id()))),
        Line::from(format!(" From            {}", form.sender)),
        Line::default(),
    ];
    let mut focus = 0;
    let mut field = |id, label: &str, value: &str, placeholder: &str| {
        let style = if form.field == id {
            focus = lines.len();
            Style::default().bg(ACCENT).fg(Color::Black)
        } else {
            Style::default()
        };
        let text = if value.is_empty() { placeholder.to_string() } else { shorten_mid(value, 20, 24) };
        lines.push(Line::from(vec![
            Span::styled(format!(" {label:<15} "), style),
            Span::styled(text, Style::default().fg(if value.is_empty() { MUTED } else { Color::White })),
        ]));
    };
    field(ContractField::Address, target, &form.target, if network.is_some() { "0x…" } else { "…" });
    field(ContractField::Data, action, &form.data, hint);
    if let Some(call) = &form.method {
        for (index, label, value) in call.fields() {
            field(ContractField::Argument(index), &label, value, "…");
        }
    }
    if accepts_value(chain) {
        field(ContractField::Value, &format!("Value ({})", Asset::from_chain(chain).symbol), &form.value, "0");
    }
    field(
        ContractField::Review,
        "Review",
        if form.pending.is_some() {
            "Checking fees…"
        } else if network.is_some() {
            "Check contract and estimate gas"
        } else {
            "Prepare transaction"
        },
        "",
    );
    if chain == Chain::Tempo {
        lines.push(Line::from(" Tempo has no native value. Fees use a token."));
    }
    lines.push(Line::default());
    lines.push(Line::styled(" Calls can move tokens or grant spending access even at zero value.", Style::default().fg(WARN)));
    if let Some(error) = &form.error {
        lines.push(Line::styled(error.as_str(), Style::default().fg(DANGER)));
    }
    let wrap = Wrap { trim: false };
    let visible = if form.field == ContractField::Review || form.error.is_some() { lines.len() } else { focus + 1 };
    let height = Paragraph::new(lines[..visible].to_vec()).wrap(wrap).line_count(fields.width);
    let offset = height.saturating_sub(usize::from(fields.height)) as u16;
    frame.render_widget(Paragraph::new(lines).wrap(wrap).scroll((offset, 0)), fields);
    frame.render_widget(Paragraph::new(shortcut_hints("[↑/↓] Field   [Ctrl+U] Clear   [Enter] Next / Review   [Esc] Cancel")), footer);
}

fn render_send(frame: &mut Frame, area: Rect, app: &App) {
    let mut area = transfer_popup(frame, transfer_bounds(area, 88, 20), "Send", ACCENT);
    if area.width >= 76 {
        area.x += 1;
        area.width -= 2;
    }
    let Some(asset) = app.selected_send_asset() else {
        frame.render_widget(Paragraph::new("No assets available in this wallet.").block(Block::default().borders(Borders::ALL).title("Send")), area);
        return;
    };
    let chain = asset.chain();
    let monero = chain == Chain::Monero;
    let tab = app.send.tab();
    let rate = app.display_rate();
    let symbol = asset.symbol.as_str();
    let asset_id = &asset.id;
    let decimals = asset.decimals;
    let balance = app.send_balance(asset);
    let recipient_valid = validate_address(tab.recipient.trim(), chain);
    let from_label = if app.send.from_address.is_empty() {
        String::new()
    } else if is_bitcoin_address_chain(chain)
        && let Some(kind) = bitcoin_address_type_for_account(app.portfolio.active_wallet.as_ref(), chain, &app.send.from_address)
    {
        format!("  |  From: {} ({})", shorten_mid(&app.send.from_address, 6, 4), kind.label())
    } else {
        format!("  |  From: {}", shorten_mid(&app.send.from_address, 6, 4))
    };
    let asset_label = format!(" {symbol} ({}) on {chain}{from_label}", asset.name);

    let total = if tab.is_max { balance.clone().unwrap_or_default() } else { app.send_total(asset_id, decimals) };
    let over_balance = balance.as_ref().is_some_and(|value| &total > value);
    let balance_line = |label: &'static str, value: Option<&num_bigint::BigUint>| {
        let (units, estimate) = if app.portfolio.balances_hidden {
            (MASK.to_string(), Span::default())
        } else if let Some(value) = value {
            let units = BigNumberFormatter::plain_value(value, decimals).unwrap_or_else(|_| "0".into());
            (units, Span::styled(rate.transaction_estimate(app, value, decimals, asset_id), Style::default().fg(CONVERSION)))
        } else {
            ("-".into(), Span::default())
        };
        Line::from(vec![Span::styled(label, Style::default().fg(MUTED)), Span::raw(format!("  {units} {symbol}")), estimate])
    };

    let recipient_badge = if tab.recipient.trim().is_empty() {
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

    let amount_text = if let Some(fiat) = &tab.fiat {
        format!(" {} {}", tab.amount, fiat.currency.symbol())
    } else if monero && tab.is_max {
        " MAX (network fee deducted at review)".into()
    } else {
        format!(" {} {symbol}{}", tab.amount, if tab.is_max { " [MAX]" } else { "" })
    };
    let estimate = if let Some(fiat) = &tab.fiat {
        if tab.amount.is_empty() {
            Span::default()
        } else {
            match fiat.crypto_text(app, &tab.amount, asset_id, decimals) {
                Ok(value) => Span::styled(format!(" ≈ {value} {symbol}"), Style::default().fg(CONVERSION)),
                Err(error) => Span::styled(format!("  {error}"), Style::default().fg(WARN)),
            }
        }
    } else if !tab.is_max
        && let Ok(value) = app.send_value(tab, asset_id, decimals)
    {
        Span::styled(rate.transaction_estimate(app, &value, decimals, asset_id), Style::default().fg(CONVERSION))
    } else {
        Span::default()
    };
    let count = app.send.tab_count();
    let mut amount = Line::from(vec![Span::styled(" Amount    :", row_style(SendField::Amount)), Span::raw(amount_text), estimate]);
    if over_balance {
        amount.push_span(Span::styled("  Not enough balance", Style::default().fg(DANGER).add_modifier(Modifier::BOLD)));
    }
    amount.push_span("  ");
    amount.spans.extend(action_shortcuts(&[("[m]", " max", count == 1), ("[f]", if tab.fiat.is_some() { " crypto" } else { " fiat" }, true)]).spans);
    let recipient = app
        .recipient_name(chain, &tab.recipient, Some(&app.send.memo))
        .map_or_else(|| tab.recipient.clone(), |(_, name)| format!("{name} · {}", tab.recipient));
    let address = Line::from(vec![Span::styled(" Recipient :", row_style(SendField::Recipient)), Span::raw(format!(" {recipient}")), recipient_badge]);
    let outputs = app.supports_payments();
    let shortcuts = "[ctrl+p] Pick Recipient  [ctrl+s] Save Recipient";
    let focused = app.send.focused;
    let mut top = vec![shortcut_hints(shortcuts)];
    if outputs {
        let selected = app.send.tab_index();
        let mut row = Line::from(Span::styled("Output:", row_style(SendField::Output)));
        let mut actions = shortcut_hints(" [ctrl+a] Add");
        actions.spans.extend(action_shortcuts(&[(" [ctrl+d]", " Delete", count > 1)]).spans);
        let width = count.to_string().len() + 3;
        let slots = (usize::from(area.width).saturating_sub(row.width() + actions.width()) / width).max(1).min(count);
        let start = selected.saturating_sub(slots / 2).min(count - slots);
        for index in start..start + slots {
            let style = if selected == index {
                Style::default().fg(Color::Black).bg(if focused == SendField::Output { ACCENT } else { SUCCESS }).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(MUTED)
            };
            row.push_span(" ");
            row.push_span(Span::styled(format!("[{}]", index + 1), style));
        }
        row.spans.extend(actions.spans);
        top.push(row);
    }
    let mut bottom = Vec::new();
    if !monero {
        bottom.push(Line::from(vec![
            Span::styled("Memo/Tag  :", row_style(SendField::Memo)),
            Span::raw(format!(" {}", if app.send.memo.is_empty() { "<optional>" } else { &app.send.memo })),
        ]));
        bottom.push(Line::from(vec![Span::styled("Fee Speed :", row_style(SendField::Priority)), Span::raw(format!(" {:?}", app.send.priority))]));
    }
    bottom.push(shortcut_hints("[Enter] Review and Prepare").style(if focused == SendField::Submit {
        Style::default().fg(Color::Black).bg(SUCCESS).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(SUCCESS)
    }));
    let wrap = Wrap { trim: false };
    let inner_width = area.width.saturating_sub(2);
    let address_height = Paragraph::new(address.clone()).wrap(wrap).line_count(inner_width);
    let panel = Paragraph::new(vec![address, amount]).wrap(wrap);
    let panel_height = panel.line_count(inner_width).saturating_add(2);
    let height = |lines: &[Line<'_>]| Paragraph::new(lines.to_vec()).wrap(wrap).line_count(area.width);
    let needed = height(&top) + panel_height + height(&bottom);
    if usize::from(area.height) > needed {
        bottom.insert(bottom.len() - 1, Line::default());
    }
    if usize::from(area.height) >= needed + 3 {
        if outputs {
            top.insert(1, Line::default());
        }
        if !monero {
            bottom.insert(0, Line::default());
        }
    }
    let top_height = height(&top);
    let bottom_height = height(&bottom);
    let in_footer = matches!(focused, SendField::Memo | SendField::Priority | SendField::Submit);
    let room = usize::from(area.height);
    let footer_rows = if in_footer { bottom_height.min(room) } else { bottom_height.min(room.saturating_sub(top_height + panel_height)) };
    let remaining = room - footer_rows;
    let header_rows = if focused == SendField::Output {
        top_height.min(remaining)
    } else {
        top_height.min(remaining.saturating_sub(panel_height.min(5)))
    };
    let panel_rows = panel_height.min(remaining - header_rows);
    let [header, fields, footer, context] = Layout::vertical([Constraint::Length(header_rows as u16), Constraint::Length(panel_rows as u16), Constraint::Length(footer_rows as u16), Constraint::Min(0)]).areas(area);
    frame.render_widget(Paragraph::new(top).wrap(wrap).scroll(((top_height - header_rows) as u16, 0)), header);
    let through = if focused == SendField::Recipient { address_height } else { panel_height.saturating_sub(2) };
    let scroll = through.saturating_sub(panel_rows.saturating_sub(2));
    let border = if matches!(focused, SendField::Recipient | SendField::Amount) { ACCENT } else { MUTED };
    frame.render_widget(panel.scroll((u16::try_from(scroll).unwrap_or(u16::MAX), 0)).block(Block::bordered().border_style(Style::default().fg(border))), fields);
    let through = match focused {
        SendField::Memo => height(&bottom[..bottom.len().saturating_sub(2)]),
        SendField::Priority => height(&bottom[..bottom.len() - 1]),
        SendField::Submit => bottom_height,
        _ => 0,
    };
    frame.render_widget(Paragraph::new(bottom).wrap(wrap).scroll((through.saturating_sub(footer_rows) as u16, 0)), footer);
    let remaining = balance.as_ref().map(|value| value - value.min(&total));
    let mut details = vec![
        Line::styled(asset_label, Style::default().fg(MUTED)),
        balance_line(" Available :", balance.as_ref()),
        balance_line(" Remaining :", remaining.as_ref()),
    ];
    if monero {
        details.push(Line::from("Use a trusted Monero node. It supplies funding blocks and decoys."));
    }
    let info = Paragraph::new(details).wrap(wrap);
    let [_, summary] = Layout::vertical([Constraint::Min(0), Constraint::Length(info.line_count(context.width) as u16)]).areas(context);
    frame.render_widget(info, summary);
}

fn scan_status(app: &App, holding: &ChainHolding) -> Line<'static> {
    let status = presentation::scan_status(app, holding);
    match status {
        ScanStatus::Synced => Line::from(Span::styled(status.to_string(), Style::default().fg(SUCCESS))),
        ScanStatus::Paused => shortcut_hints("Sync paused [r]").style(Style::default().fg(DANGER)),
        ScanStatus::Syncing(text) => Line::from(text),
    }
}

fn render_contacts(frame: &mut Frame, area: Rect, app: &mut App) {
    let body = render_action_bar(frame, area, Paragraph::new(shortcut_hints("[n] New  [a] Add address  [d] Remove address")).block(Block::bordered().title("Contacts")));
    let contacts = app.store.contacts();
    let rows: Vec<_> = contact_addresses(&contacts).collect();
    if rows.is_empty() {
        frame.render_widget(Paragraph::new(shortcut_hints("No contacts yet. Press [n] to add one.")), body);
        return;
    }

    let [list_area, detail_area] = Layout::horizontal([Constraint::Percentage(42), Constraint::Fill(1)]).areas(body);
    let selected = app.contact_selected.min(rows.len() - 1);
    let items = rows
        .iter()
        .map(|(contact, address)| ListItem::new(format!("{} · {} · {}", contact.contact.name, ChainAsset::from_chain(address.chain).network_name, shorten_mid(&address.address, 8, 6))));
    let list = List::new(items).block(Block::bordered()).highlight_style(Style::default().fg(Color::Black).bg(ACCENT));
    app.scroll.visible_rows.set(list_area.height.saturating_sub(2));
    render_stateful_list(frame, list_area, list, selected, rows.len(), &mut app.scroll.contacts);

    let (entry, address) = rows[selected];
    let mut lines = vec![Line::from(ChainAsset::from_chain(address.chain).network_name), Line::from(address.address.as_str())];
    if let Some(memo) = &address.memo {
        lines.push(Line::from(format!("Memo / Tag  {memo}")));
    }
    if let Some(description) = &entry.contact.description {
        lines.push(Line::from(""));
        lines.push(Line::from(description.as_str()));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::bordered().title(entry.contact.name.as_str())), detail_area);
}

fn render_nodes(frame: &mut Frame, area: Rect, app: &mut App) {
    let filter_label = if app.node_filtering {
        Line::from(format!("Filter (typing): {}_", app.node_filter))
    } else if app.node_filter.is_empty() {
        shortcut_hints("[/] Filter")
    } else {
        let mut label = Line::from(format!("Filter: '{}' ", app.node_filter));
        label.spans.extend(shortcut_hints("[p] Pin/Unpin  ([/] edit, [Esc] clear)").spans);
        label
    };
    let content = render_action_bar(frame, area, Paragraph::new(filter_label).block(Block::bordered().title("Nodes & Explorers")));

    let chunks = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(42), Constraint::Percentage(58)]).split(content);
    let right_chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Percentage(55), Constraint::Percentage(45)]).split(chunks[1]);

    let active_chains = app.active_wallet_chains();
    let (chain_items, url_items, explorer_items, selected_monero) = {
        let filtered_nodes = app.filtered_nodes();
        let chain_items: Vec<ListItem> = filtered_nodes
            .iter()
            .enumerate()
            .map(|(index, node)| {
                let selected = index == app.node_chain_index;
                let label = format!(" {}", network_label(*node));
                let in_portfolio = active_chains.contains(node);
                let style = if selected && app.node_focus == NodeFocus::Chains {
                    Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
                } else if selected {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else if !in_portfolio {
                    Style::default().fg(MUTED)
                } else {
                    Style::default()
                };
                ListItem::new(label).style(style)
            })
            .collect();

        let selected_node = filtered_nodes.get(app.node_chain_index).copied();
        let selected_monero = matches!(selected_node, Some(Chain::Monero));
        let mut url_items = Vec::new();
        let mut explorer_items = Vec::new();
        if let Some(overview) = selected_node.and_then(|chain| app.node_overview(chain)) {
            for (index, node) in overview.available_nodes.iter().enumerate() {
                let active = node.url == overview.active_url;
                let prefix = if active { "*" } else { " " };
                let check = app.node_checks.get(&(overview.chain, node.url.clone()));
                let latency = match check {
                    Some(Ok(summary)) => format!(" [block #{}, {}ms]", summary.latest_block.unwrap_or(0), summary.latency_ms),
                    Some(Err(_)) => " [failed]".to_string(),
                    None => String::new(),
                };
                let selected = index == app.node_url_index;
                let style = if selected && app.node_focus == NodeFocus::RpcList {
                    Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
                } else if active {
                    Style::default().fg(SUCCESS)
                } else if matches!(check, Some(Err(_))) {
                    Style::default().fg(DANGER)
                } else {
                    Style::default()
                };
                url_items.push(ListItem::new(format!(" {prefix} {}{}", node.url, latency)).style(style));
            }
            for (index, explorer) in overview.available_explorers.iter().enumerate() {
                let active = explorer == &overview.active_explorer;
                let prefix = if active { "*" } else { " " };
                let selected = index == app.node_explorer_index;
                let style = if selected && app.node_focus == NodeFocus::ExplorerList {
                    Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
                } else if active {
                    Style::default().fg(SUCCESS)
                } else {
                    Style::default()
                };
                explorer_items.push(ListItem::new(format!(" {prefix} {explorer}")).style(style));
            }
        }
        (chain_items, url_items, explorer_items, selected_monero)
    };

    let border_style = |focused: bool| {
        if focused { Style::default().fg(ACCENT).add_modifier(Modifier::BOLD) } else { Style::default() }
    };

    let focused = match app.node_focus {
        NodeFocus::RpcList => right_chunks[0],
        NodeFocus::ExplorerList => right_chunks[1],
        _ => chunks[0],
    };
    app.scroll.visible_rows.set(focused.height.saturating_sub(2));
    let chain_len = chain_items.len();
    render_stateful_list(
        frame,
        chunks[0],
        List::new(chain_items).block(Block::default().borders(Borders::ALL).border_style(border_style(app.node_focus == NodeFocus::Chains)).title(format!("Chains ({chain_len})"))),
        app.node_chain_index,
        chain_len,
        &mut app.scroll.node_chains,
    );

    let url_len = url_items.len();
    let rpc_title = match app.node_focus {
        NodeFocus::Group(NodeGroup::Rpc) => "▶ Global RPC Endpoints",
        _ if selected_monero => "Global RPC Endpoints ([Enter/a] edit, [t] test, [d] reset)",
        _ => "Global RPC Endpoints ([Enter] select, [t] test all, [a] add, [d] delete)",
    };
    render_stateful_list(
        frame,
        right_chunks[0],
        List::new(url_items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(border_style(matches!(app.node_focus, NodeFocus::Group(NodeGroup::Rpc) | NodeFocus::RpcList)))
                .title(shortcut_hints(rpc_title)),
        ),
        app.node_url_index,
        url_len,
        &mut app.scroll.node_urls,
    );

    let explorer_len = explorer_items.len();
    let explorer_title = match app.node_focus {
        NodeFocus::Group(NodeGroup::Explorer) => "▶ Explorers",
        _ if selected_monero => "Explorers ([Enter] copy URL)",
        _ => "Explorers ([Enter] select)",
    };
    render_stateful_list(
        frame,
        right_chunks[1],
        List::new(explorer_items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(border_style(matches!(app.node_focus, NodeFocus::Group(NodeGroup::Explorer) | NodeFocus::ExplorerList)))
                .title(shortcut_hints(explorer_title)),
        ),
        app.node_explorer_index,
        explorer_len,
        &mut app.scroll.node_explorers,
    );
}

fn render_wallets(frame: &mut Frame, area: Rect, app: &mut App) {
    let management_shortcuts = format!("[K] Move Up  [J] Move Down  [c] Currency ({})", app.display_currency.symbol());
    let actions = if app.portfolio.wallets.is_empty() {
        vec![shortcut_hints("[g] Groups  [a] Add Wallet  [p] Password")]
    } else {
        vec![
            shortcut_hints("[e] Export  [a] Add Wallet  [d] Delete  [r] Rename  [p] Password"),
            shortcut_hints(&management_shortcuts),
            shortcut_hints("[g] Groups  [m] Move to group"),
        ]
    };
    let body = render_action_bar(frame, area, Paragraph::new(actions).block(Block::bordered().title(format!("Wallet Management · {}", app.store.current_group_name()))));

    if app.portfolio.wallets.is_empty() {
        frame.render_widget(Paragraph::new(shortcut_hints("Empty group. Press [g] to switch or [a] to add a wallet.")).block(Block::bordered().title("Wallets")), body);
        return;
    }
    let active_id = app.portfolio.active_wallet.as_ref().map(|w| &w.id);
    let wallet_len = app.portfolio.wallets.len();
    let header = Row::new(vec!["Wallet", "Derived From", "Type", "Chains"]).style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = app
        .portfolio
        .wallets
        .iter()
        .enumerate()
        .map(|(index, wallet)| {
            let wallet_label = if Some(&wallet.id) == active_id { format!("{} *", wallet.name) } else { wallet.name.clone() };
            let style = if index == app.wallets_selected {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else if Some(&wallet.id) == active_id {
                Style::default().fg(SUCCESS)
            } else {
                Style::default()
            };
            let derived_label = app
                .store
                .derived_wallet_origin(&wallet.id)
                .map(|origin| {
                    let source_name = app
                        .portfolio
                        .wallets
                        .iter()
                        .find(|candidate| candidate.id == origin.source_wallet_id)
                        .map(|source| source.name.as_str())
                        .unwrap_or(origin.source_wallet_name.as_str());
                    format!("{source_name} (account {})", origin.account_index)
                })
                .unwrap_or_else(|| match &wallet.id {
                    WalletId::Multicoin(_) | WalletId::Single(_, _) => "Seed Phrase".to_string(),
                    WalletId::PrivateKey(Chain::Monero, _) => "Monero Private Keys".into(),
                    WalletId::PrivateKey(chain, _) => format!("{} Private Key", ChainAsset::from_chain(*chain).network_name),
                    WalletId::View(_, _) => "Address".to_string(),
                });
            let type_label = match &wallet.id {
                WalletId::Multicoin(_) => "Multichain",
                WalletId::Single(_, _) | WalletId::PrivateKey(_, _) | WalletId::View(_, _) => "Singlechain",
            };
            Row::new(vec![Cell::from(wallet_label), Cell::from(derived_label), Cell::from(type_label), Cell::from(unique_wallet_chain_count(wallet).to_string())]).style(style)
        })
        .collect();

    let table = Table::new(rows, [Constraint::Percentage(32), Constraint::Percentage(36), Constraint::Percentage(17), Constraint::Percentage(15)])
        .header(header)
        .column_spacing(1)
        .block(Block::default().borders(Borders::ALL).title(format!("Wallets ({wallet_len})  |  Data: {}", app.store.data_dir().display())));
    app.scroll.visible_rows.set(body.height.saturating_sub(3));
    render_stateful_table(frame, body, table, Some(app.wallets_selected), wallet_len, &mut app.scroll.wallets);
}

fn phrase_type_line(state: &OnboardingState, label_style: Style) -> Line<'static> {
    let types = state.phrase_types();
    let mut type_line = Line::from(Span::styled(" Phrase Type : ", label_style));
    for kind in types {
        let style = if *kind == state.phrase_type { Style::default().fg(Color::LightBlue) } else { Style::default() };
        type_line.push_span(Span::styled(format!("[{}]", kind.label()), style));
        type_line.push_span(" ");
    }
    if types.len() > 1 {
        type_line.push_span(Span::styled("  [←/→]", Style::default().fg(ACCENT)));
    }
    type_line
}

fn mnemonic_field_style(state: &OnboardingState, f: ImportMnemonicField) -> Style {
    if state.mnemonic_field == f {
        Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    }
}

fn mnemonic_header(state: &OnboardingState) -> Vec<Line<'static>> {
    let field_style = |f| mnemonic_field_style(state, f);
    let network = state.mnemonic_network;
    let mut meta_lines = vec![
        Line::from(vec![Span::styled(" Wallet Name : ", field_style(ImportMnemonicField::Name)), Span::raw(format!(" {}", state.name))]),
        Line::from(vec![
            Span::styled(" Mode        : ", field_style(ImportMnemonicField::Kind)),
            Span::raw(if !state.multicoin {
                " Singlechain  "
            } else if state.mode == OnboardingMode::ImportMnemonic {
                " Multichain (auto-scan all chains)  "
            } else {
                " Multichain  "
            }),
            Span::styled("[←/→]", Style::default().fg(ACCENT)),
        ]),
    ];
    if !state.multicoin {
        meta_lines.push(Line::from(vec![
            Span::styled(" Chain       : ", field_style(ImportMnemonicField::Chain)),
            Span::raw(format!(" {}  ", network_label(network))),
            Span::styled("[←/→] [/] Search", Style::default().fg(ACCENT)),
        ]));
    }
    meta_lines
}

fn append_phrase_options(meta_lines: &mut Vec<Line<'_>>, state: &OnboardingState) {
    let field_style = |f| mnemonic_field_style(state, f);
    meta_lines.push(phrase_type_line(state, field_style(ImportMnemonicField::PhraseType)));
    if state.phrase_type == PhraseType::Bip39 {
        let mut line = Line::from(Span::styled(" Phrase Size : ", field_style(ImportMnemonicField::WordCount)));
        for size in OnboardingState::BIP39_SIZES {
            let style = if size == state.active_word_count() { Style::default().fg(Color::Yellow) } else { Style::default() };
            line.push_span(Span::styled(format!("[{size} Words]"), style));
            line.push_span(" ");
        }
        line.push_span(Span::styled("[←/→]", Style::default().fg(ACCENT)));
        meta_lines.push(line);
    } else if state.mode == OnboardingMode::CreateWallet {
        meta_lines.push(Line::from(format!(" Phrase Size :  {} words", state.active_word_count())));
    }
}

fn render_onboarding(frame: &mut Frame, area: Rect, app: &mut App) {
    let Some(state) = &app.onboarding else { return };
    let can_cancel = app.store.has_wallets();
    let pw_req = app.lock_password_requirement();
    match state.mode {
        OnboardingMode::ImportMnemonic => {
            render_import_mnemonic(frame, area, state);
            return;
        }
        OnboardingMode::LockPassword(action) => {
            render_lock_password(frame, area, state, action, pw_req);
            return;
        }
        OnboardingMode::ScanningChains => {
            render_scanning_chains(frame, area, state, app.spinner_tick, app.portfolio.balances_hidden);
            return;
        }
        OnboardingMode::PickCreateChain | OnboardingMode::PickPrivateKeyChain | OnboardingMode::PickMnemonicChain => {
            render_chain_picker(frame, area, &state.chain_search, OnboardingState::key_networks(), &mut app.scroll.private_key_chains, "[↑/↓] Move  [Enter] Select  [Esc] Back");
            return;
        }
        OnboardingMode::Menu | OnboardingMode::DeriveWallet | OnboardingMode::CreateWallet | OnboardingMode::CreateShowPhrase | OnboardingMode::VerifyBackup | OnboardingMode::CreateConfirmPassphrase | OnboardingMode::ImportPrivateKey => {}
    }

    let mut lines = Vec::new();

    match state.mode {
        OnboardingMode::Menu => {
            lines.push(Line::default());
            for (index, choice) in state.menu_choices().enumerate() {
                let item = match choice {
                    OnboardingChoice::CreateWallet => "Create Wallet".to_string(),
                    OnboardingChoice::ImportMnemonic => "Import Recovery Phrase".to_string(),
                    OnboardingChoice::WatchAddress => "Watch Public Address".to_string(),
                    OnboardingChoice::ImportPrivateKey => "Import Singlechain Private Key".to_string(),
                    OnboardingChoice::Derive(wallet) => format!("Derive from {}", wallet.name),
                };
                let style = if index == state.menu_index {
                    Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                lines.push(Line::from(Span::styled(format!("  {item}  "), style)));
                lines.push(Line::from(""));
            }
            let width = usize::from(area.width.min(50).saturating_sub(2));
            let padding = width.saturating_sub(lines.iter().map(Line::width).max().unwrap_or_default()) / 2;
            if !can_cancel {
                lines.push(shortcut_hints("  [q] Quit"));
                lines.push(Line::default());
            }
            for line in lines.iter_mut().filter(|line| !line.spans.is_empty()) {
                line.spans.insert(0, Span::raw(" ".repeat(padding)));
            }
        }
        OnboardingMode::DeriveWallet => {
            if let Some(source) = &state.derivation_source {
                lines.push(Line::from(format!(" Derive from {}", source.name)));
            }
            lines.push(Line::from(vec![Span::styled(" Wallet Name : ", Style::default().fg(Color::Black).bg(ACCENT)), Span::raw(format!(" {}_", state.name))]));
        }
        OnboardingMode::CreateWallet => {
            lines = mnemonic_header(state);
            append_phrase_options(&mut lines, state);
            if state.monero_phrase() {
                lines.push(Line::from(vec![
                    Span::styled(" Restore Height: ", mnemonic_field_style(state, ImportMnemonicField::Height)),
                    Span::raw(state.restore_height.clone()),
                ]));
                lines.push(Line::styled(" Use 0 to scan from the beginning.", Style::default().fg(MUTED)));
            }
            if state.ton_generation.is_some() {
                lines.push(Line::styled("Generating TON phrase…", Style::default().fg(MUTED)));
            }
        }
        OnboardingMode::CreateShowPhrase => {
            let Some(words) = &state.generated_words else { return };
            let words = words.iter().map(String::as_str).collect::<Vec<_>>();
            let width = area.width.min(78);
            let rows = words.len().div_ceil(seed_columns(width.saturating_sub(2), &words, true).0) as u16;
            let title = if state.multicoin {
                "Seed Phrase".to_string()
            } else {
                format!("{} · {}", network_label(state.mnemonic_network), state.phrase_type.label())
            };
            let warning = Paragraph::new("Write down every word offline. Never share this phrase.").style(Style::default().fg(WARN)).wrap(Wrap { trim: false });
            let height = warning.line_count(width.saturating_sub(2)) as u16;
            let dialog = centered_dialog(area, width, rows + height + 6);
            let block = Block::bordered().title(title).border_style(Style::default().fg(ACCENT));
            let [header, grid, _, footer] = Layout::vertical([Constraint::Length(height), Constraint::Fill(1), Constraint::Length(1), Constraint::Length(1)]).areas(block.inner(dialog));
            frame.render_widget(Clear, dialog);
            frame.render_widget(block, dialog);
            frame.render_widget(warning, header);
            render_seed_grid(frame, grid, &words, None, true);
            frame.render_widget(shortcut_hints("[Enter] Backup complete  [Esc] Back"), footer);
            return;
        }
        OnboardingMode::VerifyBackup => {
            if let Some(position) = state.backup_positions.last() {
                lines.push(Line::styled(format!("Check your backup · {} of 3", 4 - state.backup_positions.len()), Style::default().fg(ACCENT)));
                lines.push(Line::from(format!("Enter word #{}", position + 1)));
                lines.push(Line::from("*".repeat(state.backup_answer.len().min(32))));
                lines.push(Line::default());
                lines.push(shortcut_hints("[Enter] Verify"));
            }
        }
        OnboardingMode::CreateConfirmPassphrase => {
            let bip39_display = if state.bip39_passphrase.is_empty() {
                " <optional 25th word; leave blank for standard>".to_string()
            } else {
                format!(" {}", "*".repeat(state.bip39_passphrase.len()))
            };
            lines.push(Line::from("Optional BIP-39 passphrase (extra 25th word for your recovery phrase):"));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![Span::styled(" BIP-39 Passphrase  : ", Style::default().fg(Color::Black).bg(ACCENT)), Span::raw(bip39_display)]));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                match pw_req {
                    LockPasswordRequirement::AlreadyUnlocked => "[Enter] Create Wallet  [Esc] Back",
                    LockPasswordRequirement::CreateNew | LockPasswordRequirement::VerifyExisting => "[Enter] Next: Lock Password  [Esc] Back",
                },
                Style::default().fg(MUTED),
            )));
        }
        OnboardingMode::ImportPrivateKey => {
            let (first, second, height) = match state.key_network {
                _ if state.watch_only => ("Public address", None, None),
                Chain::Monero => ("Private spend key", Some("Private view key"), Some("Restore block height")),
                Chain::Cardano => ("Payment private key", Some("Stake private key"), None),
                _ => ("Private Key", None, None),
            };
            let width = first.len().max(second.unwrap_or_default().len()).max(height.unwrap_or_default().len());
            let mut field = |id, label: &str, value: String| {
                let style = if state.key_field == id { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() };
                let mut line = Line::from(vec![Span::styled(format!(" {label:<width$} : "), style), Span::raw(value)]);
                if id == ImportKeyField::Chain {
                    line.spans.extend(shortcut_hints("  [←/→] [/] Search").spans);
                }
                lines.push(line);
            };
            field(ImportKeyField::Name, "Wallet Name", state.name.clone());
            field(ImportKeyField::Chain, "Chain", network_label(state.key_network));
            if state.watch_only {
                let address = gemstone::address::parse_address(state.key_input.trim(), state.key_network).unwrap_or_else(|| "*".repeat(state.key_input.len().min(32)));
                field(ImportKeyField::PrivateKey, first, address);
            } else {
                field(ImportKeyField::PrivateKey, first, "*".repeat(state.key_input.len().min(32)));
                if let Some(label) = second {
                    field(ImportKeyField::SecondKey, label, "*".repeat(state.second_key.len().min(32)));
                }
                if let Some(label) = height {
                    field(ImportKeyField::Height, label, state.restore_height.clone());
                }
                let hint = match state.key_network {
                    Chain::Monero => " Use matching hex keys and a block before your first payment.",
                    Chain::Cardano => " Payment starts with addr_xsk1 and stake starts with stake_xsk1.",
                    chain if chain.chain_type() == primitives::ChainType::Bitcoin => " Use compressed mainnet WIF. Check the selected network.",
                    _ => "",
                };
                if !hint.is_empty() {
                    lines.push(Line::from(hint));
                }
            }
        }
        OnboardingMode::ImportMnemonic | OnboardingMode::PickCreateChain | OnboardingMode::PickPrivateKeyChain | OnboardingMode::PickMnemonicChain | OnboardingMode::LockPassword(_) | OnboardingMode::ScanningChains => {}
    }

    if let Some(error) = &state.error {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(format!("Error: {error}"), Style::default().fg(DANGER).add_modifier(Modifier::BOLD))));
    }

    let action = match state.mode {
        OnboardingMode::ImportPrivateKey => action_shortcuts(&[("[Enter]", " Import", state.can_import_key())]),
        OnboardingMode::CreateWallet if state.ton_generation.is_none() => shortcut_hints("[Enter] Create"),
        OnboardingMode::DeriveWallet => action_shortcuts(&[("[Enter]", " Derive", !state.name.trim().is_empty())]),
        _ => Line::default(),
    };
    if !action.spans.is_empty() {
        lines.extend([Line::default(), action]);
    }
    let content = Paragraph::new(lines).wrap(Wrap { trim: false });
    let box_area = match state.mode {
        OnboardingMode::Menu | OnboardingMode::VerifyBackup | OnboardingMode::DeriveWallet => {
            let width = area.width.min(50);
            centered_dialog(area, width, content.line_count(width.saturating_sub(2)) as u16 + 2)
        }
        OnboardingMode::ImportPrivateKey => centered_dialog(area, 72, content.line_count(area.width.min(72).saturating_sub(2)) as u16 + 2),
        OnboardingMode::CreateWallet => centered_dialog(area, 82, content.line_count(area.width.min(82).saturating_sub(2)) as u16 + 2),
        _ if area.height < 24 || area.width < 80 => centered_dialog(area, 78, 24),
        _ => centered_rect(76, 72, area),
    };
    let title = match state.mode {
        OnboardingMode::CreateWallet => " Create Wallet ",
        OnboardingMode::DeriveWallet => " Derive Wallet ",
        OnboardingMode::ImportPrivateKey if state.watch_only => " Watch Public Address ",
        OnboardingMode::ImportPrivateKey => " Import Singlechain Private Key ",
        _ => "Onboarding",
    };
    frame.render_widget(Clear, box_area);
    frame.render_widget(content.block(Block::bordered().border_style(Style::default().fg(ACCENT)).title(title)), box_area);
}

fn render_chain_picker(frame: &mut Frame, area: Rect, search: &ChainSearch, chains: impl Iterator<Item = Chain>, scroll: &mut usize, shortcuts: &str) {
    let box_area = centered_dialog(area, 48, 18);
    frame.render_widget(Clear, box_area);
    let block = Block::default().borders(Borders::ALL).border_style(Style::default().fg(ACCENT)).title("Select Chain");
    let [search_area, list_area, _, footer_area] = Layout::vertical([Constraint::Length(2), Constraint::Min(1), Constraint::Length(1), Constraint::Length(1)]).areas(block.inner(box_area));
    frame.render_widget(block, box_area);
    frame.render_widget(Paragraph::new(format!("Search: {}_", search.query)), search_area);

    let items: Vec<_> = search.matches(chains).map(|network| ListItem::new(format!(" {}", network_label(network)))).collect();
    if items.is_empty() {
        frame.render_widget(Paragraph::new("No matching chains").style(Style::default().fg(MUTED)), list_area);
    } else {
        let count = items.len();
        let list = List::new(items).highlight_style(Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD));
        render_stateful_list(frame, list_area, list, search.selected, count, scroll);
    }
    frame.render_widget(Paragraph::new(shortcut_hints(shortcuts)).style(Style::default().fg(MUTED)), footer_area);
}

fn render_import_mnemonic(frame: &mut Frame, area: Rect, state: &OnboardingState) {
    let width = area.width.saturating_sub(6).clamp(78, 92);
    let width = area.width.min(if state.multicoin && state.reviewing_address { 60 } else { width });
    let inner_width = width.saturating_sub(2);
    let outer = Block::bordered().border_style(Style::default().fg(ACCENT)).title(" Import Recovery Phrase ");
    let network = state.mnemonic_network;
    let monero = state.monero_phrase();
    let bip39 = state.phrase_type == PhraseType::Bip39;
    let address = state.preview_address();
    let label = if state.multicoin && state.reviewing_address {
        " Multichain addresses "
    } else if state.multicoin {
        " Ethereum address · Multichain "
    } else if state.custom_contract() && network == Chain::Ton {
        " Contract address from code and data · Verify ownership "
    } else {
        " Derived address "
    };
    let style = Style::default().fg(Color::LightMagenta);
    let address_style = style.add_modifier(Modifier::BOLD);
    let content = if state.reviewing_address
        && let Some(AddressPreview::Multichain { ethereum, bitcoin, solana }) = state.preview()
    {
        Text::from(vec![
            Line::from("Ethereum (EVM)"),
            Line::styled(ethereum.as_str(), address_style),
            Line::from(""),
            Line::from("Bitcoin (Native SegWit)"),
            Line::styled(bitcoin.as_str(), address_style),
            Line::from(""),
            Line::from("Solana"),
            Line::styled(solana.as_str(), address_style),
        ])
    } else if let Some(value) = address {
        Text::styled(value, address_style)
    } else {
        Text::styled("Waiting for valid import details…", Style::default().fg(MUTED))
    };
    let panel = Paragraph::new(content)
        .block(Block::bordered().border_type(BorderType::Rounded).border_style(style).title(Span::styled(label, style)))
        .wrap(Wrap { trim: false });
    let preview_height = panel.line_count(inner_width.saturating_sub(2)) as u16;

    if state.reviewing_address && address.is_some() {
        let mut text = Text::default();
        if state.multicoin {
            text.push_line(Line::styled("Verify your receiving addresses", Style::default().fg(ACCENT)));
        } else {
            text.push_line(Line::styled(format!("Verify the receiving address for {}", network_label(network)), Style::default().fg(ACCENT)));
            if monero {
                text.push_line(format!("{} · {} words · Restore block height {}", state.phrase_type.label(), state.active_word_count(), state.restore_height));
                if bip39 {
                    text.push_line(format!("Path  {}", state.mnemonic_account_path()));
                }
            } else if !bip39 {
                text.push_line(format!("{} · {} words", state.phrase_type.label(), state.active_word_count()));
            } else {
                text.push_line(format!("Path  {}", if state.mnemonic_account_path() == "substrate" { "(substrate)" } else { state.mnemonic_account_path() }));
            }
        }
        text.push_line("");
        if let Some(scheme) = state.mnemonic_scheme {
            text.push_line(scheme.label());
        }
        if state.ton_version().is_some() {
            text.push_line(format!("Wallet ID  {}", state.ton_wallet_id));
        }
        let header = Paragraph::new(text).wrap(Wrap { trim: false });
        let mut text = Text::default();
        text.push_line("");
        if state.multicoin {
            text.push_line("Compare each address with your original wallet.");
        } else if monero {
            text.push_line("Choose a block at or before the first payment to avoid missing funds.");
            text.push_line(if bip39 {
                "Keep your phrase, path and any BIP-39 passphrase for recovery."
            } else {
                "Keep your original seed phrase for recovery."
            });
        } else if state.custom_contract() && network == Chain::Ton {
            text.push_line(Line::styled("Code and data determine this address. Verify it carefully.", Style::default().fg(WARN)));
            text.push_line("The phrase may not control it. Unknown contracts cannot sign.");
            text.push_line(if state.phrase_type == PhraseType::TonNative {
                "Keep both BOCs and the TON Native phrase for recovery."
            } else {
                "Keep both BOCs and the path for recovery."
            });
        } else if state.custom_contract() {
            text.push_line(Line::styled("Unknown contracts cannot sign or activate. Verify this address.", Style::default().fg(WARN)));
            text.push_line("Keep the class hash, constructor JSON and path for recovery.");
        } else if state.ton_version().is_some() {
            text.push_line(if state.phrase_type == PhraseType::TonNative {
                "Keep the wallet ID, version and TON Native phrase for recovery."
            } else {
                "Keep the wallet ID, version and path for recovery."
            });
        } else if state.phrase_type == PhraseType::AlgorandNative {
            text.push_line("Keep your 25-word Algorand Native phrase for recovery.");
        } else {
            text.push_line("Keep this path with your recovery information.");
        }
        if state.scans_address_types() {
            text.push_line("After saving, the wallet checks other address types for balances.");
        }
        let instructions = Paragraph::new(text).wrap(Wrap { trim: false });
        let heading_height = header.line_count(inner_width) as u16;
        let height = heading_height + preview_height + instructions.line_count(inner_width) as u16 + 4;
        let dialog = centered_dialog(area, width, height);
        let [heading, address_area, details, _, footer] =
            Layout::vertical([Constraint::Length(heading_height), Constraint::Length(preview_height), Constraint::Fill(1), Constraint::Length(1), Constraint::Length(1)]).areas(outer.inner(dialog));
        frame.render_widget(Clear, dialog);
        frame.render_widget(outer, dialog);
        frame.render_widget(header, heading);
        frame.render_widget(panel, address_area);
        frame.render_widget(instructions, details);
        frame.render_widget(shortcut_hints("[Enter] Continue"), footer);
        return;
    }

    let box_area = centered_dialog(area, width, if state.multicoin { 22 } else { 27 });
    let inner = outer.inner(box_area);
    frame.render_widget(Clear, box_area);
    frame.render_widget(outer, box_area);

    let field_style = |f| mnemonic_field_style(state, f);
    let mut meta_lines = mnemonic_header(state);
    if !state.multicoin {
        if let Some(scheme) = state.mnemonic_scheme {
            meta_lines.push(Line::from(vec![
                Span::styled(
                    if matches!(network, Chain::Starknet | Chain::Ton) {
                        " Contract    : "
                    } else if matches!(scheme, MnemonicScheme::Bitcoin(_)) {
                        " Address type: "
                    } else {
                        " Scheme      : "
                    },
                    field_style(ImportMnemonicField::Scheme),
                ),
                Span::raw(format!(" {}  ", scheme.label())),
                Span::styled("[←/→]", Style::default().fg(ACCENT)),
            ]));
        }
        if state.ton_version().is_some() {
            meta_lines.push(Line::from(vec![
                Span::styled(" Wallet ID   : ", field_style(ImportMnemonicField::TonWalletId)),
                Span::raw(format!(" {}  ", state.ton_wallet_id)),
                Span::styled("Decimal or 0x hex  [Ctrl+U] Clear", Style::default().fg(MUTED)),
            ]));
        }
        if state.custom_contract() {
            let fields = if network == Chain::Ton {
                [(" Code BOC    : ", "Base64 contract code"), (" Data BOC    : ", "Base64 initial data")]
            } else {
                [(" Class hash  : ", "0x…"), (" Constructor : ", r#"JSON array, e.g. ["$pubkey"]"#)]
            };
            for ((label, hint), (field, input)) in fields.into_iter().zip([(ImportMnemonicField::ContractCode, &state.contract_code), (ImportMnemonicField::ContractData, &state.contract_data)]) {
                let value = if input.is_empty() {
                    Span::styled(format!(" {hint}"), Style::default().fg(MUTED))
                } else {
                    Span::raw(format!(" {}", shorten_mid(input, 6, usize::from(inner.width.saturating_sub(25)))))
                };
                meta_lines.push(Line::from(vec![Span::styled(label, field_style(field)), value]));
            }
        }
        let path = if state.mnemonic_path.is_empty() {
            let hint = if !bip39 {
                state.base_mnemonic_path()
            } else if state.mnemonic_account_path() == "substrate" {
                "(substrate)  /soft or //hard"
            } else {
                state.mnemonic_account_path()
            };
            Span::styled(format!(" {hint}"), Style::default().fg(MUTED))
        } else {
            let width = usize::from(inner.width.saturating_sub(17));
            let start = state.mnemonic_path.len().saturating_sub(width);
            Span::raw(format!("{}{}", if start > 0 { "…" } else { " " }, &state.mnemonic_path[start..]))
        };
        let label = if bip39 { field_style(ImportMnemonicField::Path) } else { Style::default().fg(MUTED) };
        let mut path_line = Line::from(vec![Span::styled(" Path        : ", label), path]);
        if !bip39 {
            path_line = path_line.style(label);
        }
        if bip39 && state.validate_mnemonic_path().is_err() {
            path_line.push_span(Span::styled("  Invalid path", Style::default().fg(DANGER)));
        }
        meta_lines.push(path_line);
    }
    append_phrase_options(&mut meta_lines, state);
    let error_height = if state.error.is_some() { 1 } else { 0 };
    let [meta, grid, passphrase, restore, address_area, _, footer] = Layout::vertical([
        Constraint::Length(meta_lines.len() as u16),
        Constraint::Min(5),
        Constraint::Length(u16::from(bip39)),
        Constraint::Length(u16::from(monero)),
        Constraint::Length(preview_height),
        Constraint::Length(1),
        Constraint::Length(1 + error_height),
    ])
    .areas(inner);

    frame.render_widget(Paragraph::new(meta_lines), meta);

    let active_count = state.active_word_count();
    let cols = wallet_session::app::PHRASE_COLUMNS;
    let rows_count = active_count.div_ceil(cols);
    let filled = state.filled_word_count();
    let valid_words = state.valid_word_count();
    let phrase_ok = if monero || !bip39 {
        state.preview_address().is_some()
    } else {
        filled == active_count && Mnemonic::is_valid(state.joined_phrase().as_str())
    };

    let grid_title = if monero {
        let status = if phrase_ok { "Checksum OK" } else { state.phrase_type.label() };
        format!(" Monero seed ({filled}/{active_count} filled · {valid_words} valid words · {status}) ")
    } else if !bip39 {
        let label = state.phrase_type.label();
        let verified = if phrase_ok { " verified" } else { "" };
        format!(" Recovery Words ({filled}/{active_count} filled · {valid_words} valid words · {label}{verified}) ")
    } else if phrase_ok {
        format!(" Recovery Words ({valid_words}/{active_count} valid · Checksum OK) ")
    } else {
        format!(" Recovery Words ({filled}/{active_count} filled · {valid_words} valid BIP-39) ")
    };
    let grid_border_color = if state.mnemonic_field == ImportMnemonicField::PhraseGrid {
        ACCENT
    } else if phrase_ok {
        SUCCESS
    } else {
        MUTED
    };

    let mut table_rows = Vec::with_capacity(rows_count);
    for r in 0..rows_count {
        let mut cells = Vec::with_capacity(cols);
        for idx in r * cols..((r + 1) * cols).min(active_count) {
            let raw = state.phrase_words[idx].trim();
            let is_focused = state.mnemonic_field == ImportMnemonicField::PhraseGrid && idx == state.phrase_cell;
            let word_display = if raw.is_empty() { "________".to_string() } else { "*".repeat(raw.chars().count()) };
            let badge = if raw.is_empty() {
                " "
            } else if state.valid_word(raw) {
                "✓"
            } else {
                "!"
            };
            let style = if is_focused {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else if raw.is_empty() {
                Style::default().fg(MUTED)
            } else if state.valid_word(raw) {
                Style::default().fg(SUCCESS)
            } else {
                Style::default().fg(DANGER)
            };
            cells.push(Cell::from(format!(" {:>2}. {:<10} {badge}", idx + 1, word_display)).style(style));
        }
        table_rows.push(Row::new(cells).height(1));
    }
    let widths = vec![Constraint::Ratio(1, cols as u32); cols];
    let table = Table::new(table_rows, widths)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(grid_border_color))
                .title(Span::styled(grid_title, Style::default().fg(grid_border_color).add_modifier(Modifier::BOLD))),
        )
        .column_spacing(1);
    frame.render_widget(table, grid);

    if monero {
        let height = if state.restore_height.is_empty() { "At or before first payment" } else { &state.restore_height };
        frame.render_widget(Line::from(vec![Span::styled(" Restore block height : ", field_style(ImportMnemonicField::Height)), Span::raw(height)]), restore);
    }
    if bip39 {
        let bip39_display = if state.bip39_passphrase.is_empty() {
            " <optional; leave blank if none>".to_string()
        } else {
            format!(" {}", "*".repeat(state.bip39_passphrase.len()))
        };
        frame.render_widget(Line::from(vec![Span::styled(" BIP-39 Passphrase : ", field_style(ImportMnemonicField::Bip39Passphrase)), Span::raw(bip39_display)]), passphrase);
    }
    frame.render_widget(panel, address_area);
    let mut footer_lines = vec![action_shortcuts(&[("[Space]", " Next cell", true), ("[Enter]", " Import", state.can_review_import())])];
    if let Some(error) = &state.error {
        footer_lines.push(Line::from(Span::styled(format!("Error: {error}"), Style::default().fg(DANGER).add_modifier(Modifier::BOLD))));
    }
    frame.render_widget(Paragraph::new(footer_lines), footer);
}

fn render_lock_password(frame: &mut Frame, area: Rect, state: &OnboardingState, action: PendingOnboardingAction, pw_req: LockPasswordRequirement) {
    let box_area = centered_rect(64, 52, area);
    frame.render_widget(Clear, box_area);

    let action_summary = match action {
        PendingOnboardingAction::CreateWallet if !state.multicoin => format!("Create {} · {}", network_label(state.mnemonic_network), state.phrase_type.label()),
        PendingOnboardingAction::CreateWallet => format!("Create Multichain Wallet ({})", state.name),
        PendingOnboardingAction::ImportMnemonic if state.multicoin => format!("Import Multichain Wallet ({})", state.name),
        PendingOnboardingAction::ImportMnemonic => {
            let chain = network_label(state.mnemonic_network);
            format!("Import Singlechain Wallet ({} · {})", state.name, chain)
        }
        PendingOnboardingAction::ImportPrivateKey => format!("Import Private Key ({} · {})", state.name, network_label(state.key_network)),
    };

    let field_style = |f: LockPasswordField| {
        if state.lock_field == f {
            Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        }
    };

    let mut lines = vec![
        Line::from(Span::styled("LOCAL LOCK PASSWORD", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
        Line::from(Span::styled(format!("Wallet: {action_summary}"), Style::default().fg(MUTED))),
        Line::from(""),
    ];

    match pw_req {
        LockPasswordRequirement::CreateNew => {
            lines.push(Line::from("Set a global lock password to encrypt your local keystore (min 6 chars):"));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled(" Lock Password    : ", field_style(LockPasswordField::Password)),
                Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" Confirm Password : ", field_style(LockPasswordField::ConfirmPassword)),
                Span::raw(format!(" {}", "*".repeat(state.confirm_passphrase.len()))),
            ]));
            lines.push(Line::from(""));
            lines.push(shortcut_hints("[Enter] Save & Continue  [Esc] Back").style(Style::default().fg(MUTED)));
        }
        LockPasswordRequirement::VerifyExisting | LockPasswordRequirement::AlreadyUnlocked => {
            lines.push(Line::from("Enter your existing global lock password to unlock and save this wallet:"));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled(" Global Password  : ", field_style(LockPasswordField::Password)),
                Span::raw(format!(" {}", "*".repeat(state.passphrase.len()))),
            ]));
            lines.push(Line::from(""));
            lines.push(shortcut_hints("[Enter] Unlock & Save  [Esc] Back").style(Style::default().fg(MUTED)));
        }
    }

    if let Some(error) = &state.error {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(format!("Error: {error}"), Style::default().fg(DANGER).add_modifier(Modifier::BOLD))));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(ACCENT)).title(" Local Security ")),
        box_area,
    );
}

fn render_scanning_chains(frame: &mut Frame, area: Rect, state: &OnboardingState, spinner_tick: usize, hidden: bool) {
    let spinner = spinner_glyph(spinner_tick);

    let box_area = centered_rect(90, 88, area);
    frame.render_widget(Clear, box_area);

    let (title, action) = match state.scan.as_ref().map(|scan| scan.scope) {
        Some(WalletChainScan::AddressTypes) => (" Checking Addresses ", "Checking additional address types"),
        Some(WalletChainScan::Ton) => (" Checking TON Addresses ", "Checking V4R2 and W5"),
        Some(WalletChainScan::Sibling) => (" Checking Sibling Wallet ", "Scanning supported chains for balances"),
        Some(WalletChainScan::AllChains) | None => (" Importing Wallet ", "Scanning chains for balances"),
    };
    let outer = Block::default().borders(Borders::ALL).border_style(Style::default().fg(ACCENT)).title(title);
    let inner = outer.inner(box_area);
    frame.render_widget(outer, box_area);

    let Some(scan) = &state.scan else {
        frame.render_widget(Paragraph::new(format!(" {spinner} Scanning chains...")), inner);
        return;
    };

    let (done, total, found, failed) = scan.counts();
    let ratio = if total == 0 { 1.0 } else { (done as f64 / total as f64).clamp(0.0, 1.0) };
    let pct = (ratio * 100.0).round() as u16;

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Length(3), Constraint::Min(8), Constraint::Length(3)])
        .split(inner);

    let header_lines = vec![
        Line::from(Span::styled(format!(" {spinner} {action} — {}", scan.wallet_name), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
        Line::from(vec![
            Span::raw(format!(" Progress: {done}/{total} chains checked  ·  ")),
            Span::styled(format!("{found} active found"), Style::default().fg(SUCCESS).add_modifier(Modifier::BOLD)),
            Span::raw(if failed > 0 { format!("  ·  {failed} warnings") } else { String::new() }),
        ]),
    ];
    frame.render_widget(Paragraph::new(header_lines), chunks[0]);

    let gauge = Gauge::default()
        .block(Block::default().borders(Borders::ALL).title(" Scan Progress "))
        .gauge_style(Style::default().fg(if done == total { SUCCESS } else { ACCENT }).bg(Color::Black))
        .ratio(ratio)
        .label(format!("{pct}% ({done}/{total})"));
    frame.render_widget(gauge, chunks[1]);

    let cols = 3usize;
    let rows_count = scan.statuses.len().div_ceil(cols);
    let mut table_rows = Vec::with_capacity(rows_count);
    for r in 0..rows_count {
        let mut cells = Vec::with_capacity(cols);
        for c in 0..cols {
            let idx = r * cols + c;
            if let Some((chain, status)) = scan.statuses.get(idx) {
                let name = ChainAsset::from_chain(*chain).network_name;
                let (label, style) = match status {
                    ChainScanStatus::Scanning => (format!(" {spinner} {name}"), Style::default().fg(ACCENT)),
                    ChainScanStatus::Empty => (format!(" · {name}"), Style::default().fg(MUTED)),
                    ChainScanStatus::Found { formatted_balance } => (format!(" ✓ {name}: {}", if hidden { MASK } else { formatted_balance }), Style::default().fg(SUCCESS).add_modifier(Modifier::BOLD)),
                    ChainScanStatus::Failed(_) => (format!(" ! {name}"), Style::default().fg(WARN)),
                };
                cells.push(Cell::from(label).style(style));
            } else {
                cells.push(Cell::from(""));
            }
        }
        table_rows.push(Row::new(cells).height(1));
    }
    let widths = vec![Constraint::Ratio(1, cols as u32); cols];
    let grid = Table::new(table_rows, widths).block(Block::default().borders(Borders::ALL).title(" Networks ")).column_spacing(1);
    frame.render_widget(grid, chunks[2]);

    let active_names: Vec<String> = scan
        .statuses
        .iter()
        .filter(|(_, status)| matches!(status, ChainScanStatus::Found { .. }))
        .map(|(chain, _)| ChainAsset::from_chain(*chain).network_name)
        .collect();
    let active_line = if active_names.is_empty() {
        " Discovered chains: checking public RPCs...".to_string()
    } else {
        format!(" Discovered chains: {}", active_names.join(", "))
    };
    let footer = Paragraph::new(vec![
        Line::from(Span::styled(active_line, Style::default().fg(if active_names.is_empty() { MUTED } else { SUCCESS }))),
        Line::default(),
        shortcut_hints(" [Enter / Esc] Open Portfolio now (continue scan in background)").style(Style::default().fg(MUTED)),
    ]);
    frame.render_widget(footer, chunks[3]);
}

fn lock_password_field(passphrase: &str, focused: bool) -> Line<'static> {
    Line::from(vec![
        Span::styled("Lock Password: ", Style::default().fg(if focused { ACCENT } else { Color::Reset })),
        Span::styled("*".repeat(passphrase.len()), Style::default().add_modifier(Modifier::BOLD)),
    ])
}

fn detail_lines(details: Vec<Detail>) -> Vec<Line<'static>> {
    details.into_iter().map(detail_line).collect()
}

fn detail_line<'a>(detail: Detail) -> Line<'a> {
    match detail {
        Detail::Heading(text) => Line::from(Span::styled(text, Style::default().fg(WARN).add_modifier(Modifier::BOLD))),
        Detail::Text(text) => Line::from(text),
        Detail::Warning(text) => Line::styled(text, Style::default().fg(WARN)),
        Detail::Method(text) => Line::styled(text, Style::default().fg(ACCENT)),
        Detail::Recipient(text) => Line::styled(text, Style::default().fg(MUTED)),
        Detail::Message(label, value) => message_detail(label, value),
        Detail::Export(label, value) => Line::from(vec![Span::raw(format!("{label:<7} : ")), Span::styled(value, Style::default().fg(WARN))]),
        Detail::ExportAddress(value) => Line::from(vec![Span::raw("Address : "), Span::styled(value, Style::default().fg(SUCCESS))]),
        Detail::Amount(units, estimate, suffix) => Line::from(vec![Span::raw(units), Span::styled(estimate, Style::default().fg(CONVERSION)), Span::raw(suffix)]),
        Detail::Output(label, amount, estimate) => Line::from(vec![Span::raw(label), Span::styled(amount, Style::default().fg(ACCENT)), Span::styled(estimate, Style::default().fg(CONVERSION))]),
        Detail::Account(label, mut value, status) => {
            let style = match status {
                AccountStatus::Detail => Style::default(),
                AccountStatus::Active => Style::default().fg(SUCCESS),
                AccountStatus::Inactive => Style::default().fg(WARN),
                AccountStatus::Unknown => Style::default().fg(MUTED),
                AccountStatus::RefreshNeeded => {
                    value.push_str(" — [r] Refresh");
                    Style::default().fg(MUTED)
                }
                AccountStatus::Deployed => Style::default().fg(SUCCESS).add_modifier(Modifier::BOLD),
                AccountStatus::NotDeployed => Style::default().fg(WARN).add_modifier(Modifier::BOLD),
            };
            Line::from(vec![Span::styled(label, Style::default().fg(MUTED)), Span::styled(value, style)])
        }
    }
}

fn message_detail(label: &str, value: impl Into<String>) -> Line<'static> {
    Line::from(vec![Span::styled(format!("{label:<9} "), Style::default().fg(MUTED)), Span::raw(value.into())])
}

fn message_input(frame: &mut Frame, area: Rect, label: &str, value: &str, focused: bool) {
    let color = if focused { ACCENT } else { MUTED };
    let mut block = Block::bordered().border_style(Style::default().fg(color)).title(format!(" {label} "));
    let inner = block.inner(area);
    let mut lines = value.split('\n').map(|line| Line::from(line.escape_debug().to_string())).collect::<Vec<_>>();
    if focused && let Some(last) = lines.last_mut() {
        last.push_span(Span::styled("▏", Style::default().fg(ACCENT)));
    }
    let text = Paragraph::new(lines).wrap(Wrap { trim: false });
    let rows = text.line_count(inner.width);
    let offset = rows.saturating_sub(usize::from(inner.height));
    if offset > 0 {
        block = block.title_bottom(Line::from(format!(" Last {} of {rows} lines ", inner.height)).right_aligned());
    }
    frame.render_widget(block, area);
    frame.render_widget(text.scroll((offset.min(u16::MAX as usize) as u16, 0)), inner);
}

fn message_action(frame: &mut Frame, area: Rect, field: MessageField, action: &str) {
    let style = if field == MessageField::Submit {
        Style::default().bg(ACCENT).fg(Color::Black).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(MUTED)
    };
    let label = if field == MessageField::Submit { format!(" [Enter] {action} ") } else { format!(" {action} ") };
    let mut line = Line::from(Span::styled(label, style));
    if field != MessageField::Submit {
        line.spans.extend(
            shortcut_hints(if field == MessageField::Message {
                "  [Tab] Next  [Enter] New line  [Ctrl+U] Clear"
            } else {
                "  [Tab] Next  [Ctrl+U] Clear"
            })
            .spans,
        );
    }
    frame.render_widget(line, area);
}

fn render_contact_editor(frame: &mut Frame, area: Rect, editor: &ContactEditor) {
    if let Some(search) = &editor.network_search {
        let [input, list] = Layout::vertical([Constraint::Length(3), Constraint::Fill(1)]).areas(area);
        let query = Paragraph::new(format!("{}_", search.query)).block(Block::bordered().title("Search by network or symbol"));
        frame.render_widget(query, input);
        let items = search
            .matches()
            .map(|chain| {
                let asset = ChainAsset::from_chain(chain);
                ListItem::new(format!(" {} ({})", asset.network_name, asset.asset.symbol))
            })
            .collect();
        render_picker_options(frame, list, "Select Network", items, search.selected, "[↑/↓] Move  [Enter] Select  [Esc] Cancel", "No matching networks");
        return;
    }

    let block = Block::bordered().title(" Edit Contact ").border_style(Style::default().fg(ACCENT));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let hint = match editor.field {
        ContactField::Network => "[↑/↓] Move  [Enter or /] Search  [←/→] Cycle  [Esc] Cancel",
        ContactField::Save => "[↑/↓] Move  [Enter] Save  [Esc] Cancel",
        _ => "[↑/↓] Move  [Enter] Next  [Ctrl+U] Clear  [Esc] Cancel",
    };
    let mut footer = Vec::new();
    if let Some(error) = &editor.error {
        footer.push(Line::styled(error.as_str(), Style::default().fg(DANGER)));
    }
    footer.push(shortcut_hints(hint).style(Style::default().fg(MUTED)));
    let footer = Paragraph::new(footer).wrap(Wrap { trim: true });
    let [form, hints] = Layout::vertical([Constraint::Min(1), Constraint::Length(footer.line_count(inner.width) as u16)]).spacing(1).areas(inner);
    frame.render_widget(footer, hints);

    let [labels, values] = Layout::horizontal([Constraint::Length(13), Constraint::Fill(1)]).spacing(2).areas(form);
    let mut label_lines = Vec::new();
    let mut value_lines = Vec::new();
    let mut focus_end = 0;
    let spaced = form.height >= 12;
    for field in editor.fields() {
        let focused = editor.field == field;
        let style = if focused {
            Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED)
        };
        let mut value = match field {
            ContactField::Name => editor.name.clone(),
            ContactField::Description => editor.description.clone(),
            ContactField::Network => ChainAsset::from_chain(editor.recipient.chain).network_name,
            ContactField::Address => editor.recipient.address.clone(),
            ContactField::Memo => editor.recipient.memo.clone(),
            ContactField::Save => String::new(),
        };
        if focused && !matches!(field, ContactField::Network | ContactField::Save) {
            value.push('_');
        }
        let height = Paragraph::new(value.as_str()).wrap(Wrap { trim: false }).line_count(values.width).max(1);
        label_lines.push(Line::styled(format!(" {:<11} ", field.label()), style));
        label_lines.resize(label_lines.len() + height - 1, Line::default());
        value_lines.push(Line::from(value));
        if focused {
            focus_end = label_lines.len();
        }
        if spaced {
            label_lines.push(Line::default());
            value_lines.push(Line::default());
        }
    }
    let scroll = (focus_end.saturating_sub(usize::from(form.height)) as u16, 0);
    frame.render_widget(Paragraph::new(label_lines).scroll(scroll), labels);
    frame.render_widget(Paragraph::new(value_lines).wrap(Wrap { trim: false }).scroll(scroll), values);
}

fn render_picker_options(frame: &mut Frame, area: Rect, title: &str, items: Vec<ListItem<'_>>, selected: usize, shortcuts: &str, empty: &str) {
    let block = Block::bordered().title(title);
    let hints = shortcut_hints(shortcuts);
    let [list_area, help] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).spacing(1).areas(block.inner(area));
    frame.render_widget(block, area);
    if items.is_empty() {
        frame.render_widget(Paragraph::new(empty), list_area);
    } else {
        let len = items.len();
        let list = List::new(items).highlight_style(Style::default().fg(Color::Black).bg(ACCENT));
        render_stateful_list(frame, list_area, list, selected, len, &mut 0);
    }
    frame.render_widget(Paragraph::new(hints).style(Style::default().fg(MUTED)), help);
}

fn monero_net_change(transfer: &gem_monero::WalletTransfer) -> String {
    let sign = match transfer.received.cmp(&transfer.spent) {
        std::cmp::Ordering::Less => "-",
        std::cmp::Ordering::Greater => "+",
        std::cmp::Ordering::Equal => "",
    };
    match BigNumberFormatter::plain_value(transfer.received.abs_diff(transfer.spent), 12) {
        Ok(value) => format!("{sign}{value} XMR"),
        Err(_) => "— XMR".into(),
    }
}

fn history_body(frame: &mut Frame, area: Rect, title: &str, lines: Vec<Line<'_>>, shortcuts: &str) -> Rect {
    let inner = transfer_popup(frame, area, title, ACCENT).inner(ratatui::layout::Margin::new(1, 0));
    let header = Paragraph::new(lines).wrap(Wrap { trim: false });
    let footer = Paragraph::new(shortcut_hints(shortcuts)).centered().wrap(Wrap { trim: true });
    let [top, body, bottom] = Layout::vertical([Constraint::Length(header.line_count(inner.width) as u16), Constraint::Fill(1), Constraint::Length(footer.line_count(inner.width) as u16)]).areas(inner);
    frame.render_widget(header, top);
    frame.render_widget(footer, bottom);
    body
}

fn history_field<'a>(label: &'static str, value: impl Into<Span<'a>>) -> Line<'a> {
    Line::from(vec![Span::styled(label, Style::default().fg(Color::LightBlue)), value.into()])
}

fn render_history_table(frame: &mut Frame, area: Rect, selected: usize, len: usize, details: Vec<Line<'_>>, table: impl FnOnce(std::ops::Range<usize>) -> Table<'static>) {
    let details = Paragraph::new(details).wrap(Wrap { trim: false }).block(
        Block::default()
            .borders(Borders::TOP)
            .border_style(Style::default().fg(MUTED))
            .title(Span::styled(format!(" {} of {} ", selected + 1, len), Style::default().fg(ACCENT))),
    );
    let height = (details.line_count(area.width) as u16).min(area.height.saturating_sub(2));
    let [list, info] = Layout::vertical([Constraint::Fill(1), Constraint::Length(height)]).areas(area);
    let visible = usize::from(list.height.saturating_sub(1));
    let start = selected.saturating_sub(visible.saturating_sub(1));
    let table = table(start..len.min(start + visible)).row_highlight_style(Style::default().bg(Color::DarkGray).fg(Color::White).add_modifier(Modifier::BOLD));
    render_stateful_table(frame, list, table, Some(selected - start), visible, &mut 0);
    frame.render_widget(details, info);
}

fn history_message(frame: &mut Frame, area: Rect, message: &str, color: Color) {
    let text = Paragraph::new(message).style(Style::default().fg(color)).centered().wrap(Wrap { trim: true });
    let height = text.line_count(area.width) as u16;
    frame.render_widget(text, centered_dialog(area, area.width, height));
}

fn render_monero_history(frame: &mut Frame, area: Rect, app: &App, address: &str, transfers: Result<&[gem_monero::WalletTransfer], &String>, selected: usize) {
    use ratatui::style::Stylize;

    let mut lines = vec![history_field("Address: ", address)];
    if let Some(holding) = app.receive_selected_holding() {
        lines.push(Line::from(format!("Local scan · {}", presentation::scan_status(app, &holding))).fg(MUTED));
    }
    let body = history_body(frame, area, "Transaction history · XMR · Monero", lines, "[↑/↓] Select  [Esc] Close");
    match transfers {
        Err(error) => history_message(frame, body, error, DANGER),
        Ok([]) => history_message(frame, body, "No transactions in scanned blocks", MUTED),
        Ok(rows) => {
            let row = &rows[selected];
            let details = vec![
                Line::from(format!("Block {}   Net change: {}", row.height, monero_net_change(row))).bold(),
                history_field("Hash: ", gem_encoding::encode_hex(row.transaction)),
                Line::from("Net change includes change outputs and fees.").fg(MUTED),
            ];
            render_history_table(frame, body, selected, rows.len(), details, |range| {
                let entries = rows[range]
                    .iter()
                    .map(|tx| Row::new([tx.height.to_string(), monero_net_change(tx), shorten_mid(&gem_encoding::encode_hex(tx.transaction), 8, 6)]));
                let hash_width = if body.width >= 53 { 17 } else { 0 };
                Table::new(entries, [Constraint::Length(10), Constraint::Fill(1), Constraint::Length(hash_width)]).header(Row::new(["Block", "Net change", "Hash"]).fg(ACCENT))
            });
        }
    }
}

fn render_history(frame: &mut Frame, area: Rect, app: &App, history: &wallet_session::app::TransactionHistory) {
    use ratatui::style::Stylize;
    use wallet_session::app::{HistoryMode, HistoryStatus};

    let chain = history.asset.chain();
    let rows = &history.rows;
    let mut lines = vec![history_field("Address: ", history.address.as_str())];
    if let Some(token) = history.asset.token_id() {
        lines.push(history_field("Token: ", token.to_string()));
        if app.network.token_history_uses_publicnode(chain) {
            lines.push(Line::from("Fetch sends the address and contract to PublicNode. Add sends the hash.").fg(MUTED));
        }
    }
    if chain == Chain::HyperCore {
        lines.push(Line::from("Fetch and Add check recent trades and transfers by address.").fg(MUTED));
    }
    if let Some(name) = app.network.history_indexer(chain) {
        let notice = if chain == Chain::Axelar {
            "Fetch sends the address to Axelarscan. Add sends the hash. RPC checks IBC receipts.".into()
        } else if matches!(chain, Chain::Kusama | Chain::Polkadot) {
            "Fetch and Add send the address to Statescan. Add may also send the hash.".into()
        } else if chain == Chain::Bittensor {
            format!("Fetch and Add send the address to {name}. Add also sends the hash.")
        } else {
            format!("Fetch sends the address to {name}. Add sends the hash.")
        };
        lines.push(Line::from(notice).fg(MUTED));
    }
    if let Some(url) = app.network.history_archive_rpc(chain) {
        let notice = if chain == Chain::Celo && !history.asset.id.is_token() {
            format!("Fetch uses {url}. Fetch and Add send hashes to Ankr.")
        } else {
            format!("Fetch and Add use {url} for historical data.")
        };
        lines.push(Line::from(notice).fg(MUTED));
    }
    if app.network.history_uses_zelcore(chain) {
        lines.push(Line::from("Fetch sends the address to Zelcore. Add sends the hash.").fg(MUTED));
    }
    let shortcuts = match &history.mode {
        HistoryMode::Browse => {
            if chain == Chain::Tron {
                let notice = if history.asset.id.is_token() {
                    "Fetch sends the address and token contract to TronGrid."
                } else {
                    "Fetch sends the address to TronGrid for confirmed TRX transfers."
                };
                lines.push(Line::from(notice).fg(MUTED));
            } else if chain == Chain::Cosmos && app.network.history_archive_rpc(chain).is_some() {
                lines.push(Line::from("Fetch checks PublicNode first, then one archive block if needed.").fg(MUTED));
            } else if chain == Chain::Aptos && app.network.history_archive_rpc(chain).is_some() {
                lines.push(Line::from("Fetch sends the address to the Aptos Labs indexer.").fg(MUTED));
            } else if matches!(chain, Chain::SeiEvm | Chain::Stable | Chain::OpBNB) && !history.asset.id.is_token() {
                let name = match chain {
                    Chain::Stable => "StableScan",
                    Chain::OpBNB => "opBNBScan",
                    _ => "SeiScan",
                };
                lines.push(Line::from(format!("Fetch shares this address with {name}.")).fg(MUTED));
            } else if wallet_session::network::uses_routescan(chain) {
                let notice = if history.asset.id.is_token() {
                    "Fetch shares this address and token contract with Routescan"
                } else {
                    "Fetch shares this address with Routescan"
                };
                lines.push(Line::from(notice).fg(MUTED));
            } else if chain == Chain::SmartChain {
                if history.asset.id.is_token() {
                    lines.push(Line::from("Fetch shares this address, token contract and your IP with Binplorer").fg(MUTED));
                } else {
                    lines.push(Line::from("Fetch shares this address and your IP with Binplorer").fg(MUTED));
                    lines.push(Line::from("RPC fallback checks only the last 4096 blocks.").fg(MUTED));
                }
            } else if history.asset.id.is_token() && chain.chain_type() == primitives::ChainType::Ethereum {
                let notice = if chain == Chain::Tempo {
                    "Checks 1,000 blocks, then up to 3 token balance changes if no transfers appear."
                } else if chain == Chain::Plasma {
                    "Checks 3 balance changes, then 10,000 blocks of transfers if balances stay flat."
                } else if wallet_session::network::uses_native_history(chain) || app.network.token_history_uses_publicnode(chain) {
                    "Checks up to 3 recent token balance changes."
                } else {
                    "Checks token transfers in the last 1,000 blocks on the selected RPC."
                };
                lines.push(Line::from(notice).fg(MUTED));
            } else if chain == Chain::XLayer {
                lines.push(Line::from("Checks up to 3 recent OKB balance changes.").fg(MUTED));
            } else if wallet_session::network::uses_native_history(chain) {
                lines.push(Line::from("Checks 3 recent account changes. Token transfers may be missing.").fg(MUTED));
            } else if chain == Chain::Hyperliquid {
                lines.push(Line::from("Fetch shares this address and your IP with HypurrScan").fg(MUTED));
            } else if chain == Chain::Sui {
                lines.push(Line::from("Fetch shares this address with graphql.mainnet.sui.io").fg(MUTED));
            }
            "[f] Fetch  [a] Add hash  [↑/↓] Select  [Esc] Close"
        }
        HistoryMode::Hash(hash) => {
            if chain == Chain::Sui {
                lines.push(Line::from("If RPC fails, graphql.mainnet.sui.io receives the hash").fg(MUTED));
            }
            lines.push(history_field("Hash: ", format!("{hash}▏").fg(ACCENT)));
            "[Enter] Check hash  [Esc] Cancel"
        }
        HistoryMode::Loading(_) => {
            lines.push(Line::from("Loading transactions…").fg(ACCENT));
            "[Esc] Cancel"
        }
    };
    match &history.status {
        HistoryStatus::Idle => {}
        HistoryStatus::Failed(error) => lines.push(Line::from(error.as_str()).fg(DANGER)),
        HistoryStatus::Complete { matched: 0, skipped: 0, archive_denied: 0 } => {
            let hint = if history.asset.id == Chain::Monad.as_asset_id() {
                "No matching MON payments found. Try Add hash for older activity."
            } else {
                "No results. Provider coverage varies."
            };
            lines.push(Line::from(hint).fg(MUTED));
        }
        HistoryStatus::Complete { matched, skipped, archive_denied } => {
            let mut parts = vec![format!("{matched} Matched")];
            if *archive_denied > 0 {
                parts.push(format!("{archive_denied} denied archive access"));
            }
            if *skipped > 0 {
                parts.push(format!("{skipped} unavailable or unrelated"));
            }
            let color = if *archive_denied > 0 || *skipped > 0 { WARN } else { SUCCESS };
            lines.push(Line::from(parts.join(", ")).fg(color));
        }
    }
    let title = format!("Transaction history · {} · {}", history.asset.symbol, ChainAsset::from_chain(chain).network_name);
    let body = history_body(frame, area, &title, lines, shortcuts);
    if let Some(row) = rows.get(history.selected) {
        use primitives::{TransactionDirection, TransactionState};
        let activity = |entry: &wallet_session::storage::HistoryEntry| {
            if chain == Chain::HyperCore && entry.id.hash.contains(':') {
                "Trade"
            } else {
                match entry.direction {
                    TransactionDirection::Incoming => "Incoming",
                    TransactionDirection::Outgoing => "Outgoing",
                    TransactionDirection::SelfTransfer => "Self transfer",
                }
            }
        };
        let amount = |row: &wallet_session::storage::HistoryEntry| {
            BigNumberFormatter::plain_value(&row.value, history.asset.decimals)
                .map(|value| format!("{value} {}", history.asset.symbol))
                .unwrap_or_else(|_| format!("{} base units", row.value))
        };
        let sender = if chain == Chain::Dash && row.from.is_empty() { "Block reward" } else { &row.from };
        let status = |state: &TransactionState| match state {
            TransactionState::Confirmed => ("Confirmed", SUCCESS),
            TransactionState::Pending => ("Pending", WARN),
            TransactionState::InTransit => ("In transit", WARN),
            TransactionState::Refunded => ("Refunded", WARN),
            TransactionState::Failed => ("Failed", DANGER),
            TransactionState::Reverted => ("Reverted", DANGER),
        };
        let (state, color) = status(&row.state);
        let details = vec![
            Line::from(vec![format!("{}   {}   ", activity(row), amount(row)).bold(), state.fg(color)]),
            history_field("Asset: ", row.asset_id.to_string()),
            history_field("Hash: ", row.id.hash.as_str()),
            history_field("From: ", sender),
            history_field("To: ", row.to.as_str()),
        ];
        render_history_table(frame, body, history.selected, rows.len(), details, |range| {
            let status_width = if body.width >= 66 { 10 } else { 0 };
            let hash = if body.width >= 86 { 17 } else { 0 };
            let amount_width = usize::from(body.width.saturating_sub(16 + 13 + status_width + hash + 4));
            let entries = rows[range].iter().map(|tx| {
                let date = chrono::DateTime::from_timestamp(tx.created_at.timestamp(), 0).map(|date| date.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
                let value = amount(tx);
                let value = if amount_width < 10 { "…".to_string() } else { shorten_mid(&value, amount_width - 10, 7) };
                Row::new([Cell::from(date), Cell::from(activity(tx)), Cell::from(value), Cell::from(status(&tx.state).0), Cell::from(shorten_mid(&tx.id.hash, 8, 6))])
            });
            Table::new(entries, [Constraint::Length(16), Constraint::Length(13), Constraint::Fill(1), Constraint::Length(status_width), Constraint::Length(hash)])
                .header(Row::new(["Date (UTC)", "Activity", "Amount", "Status", "Hash"]).fg(ACCENT))
        });
    } else if matches!(history.mode, HistoryMode::Browse) {
        history_message(frame, body, "No transactions loaded", MUTED);
    }
}

fn render_output_picker(frame: &mut Frame, area: Rect, app: &App, picker: &wallet_session::app::OutputPicker) {
    use wallet_session::app::{OutputSource, PickerScan};
    let width = usize::from(area.width.saturating_sub(2)).max(1);
    let rows = 1 + 64usize.div_ceil(width);
    app.scroll.visible_rows.set(area.height.saturating_sub(4) / rows as u16);
    let mut items = Vec::new();
    let mut add = |frozen: bool, label: String, transaction: &str| {
        let mark = if frozen { "[x] Frozen" } else { "[ ] Open  " };
        let mut lines = vec![Line::from(format!("{mark}  {label}"))];
        lines.extend(transaction.as_bytes().chunks(width).map(|part| Line::from(String::from_utf8_lossy(part).into_owned())));
        items.push(ListItem::new(lines));
    };
    let mut message = "No unspent outputs";
    let (symbol, address) = match &picker.source {
        OutputSource::Network { asset, address, scan } => {
            match scan {
                PickerScan::Loading(_) => message = "Loading unspent outputs…",
                PickerScan::Finished(Err(error)) => message = error,
                PickerScan::Finished(Ok((_, outputs))) => {
                    let frozen = app.store.frozen_outputs(asset.chain(), address).unwrap_or_default();
                    for item in outputs {
                        let output = &item.utxo;
                        let amount = balance_text(app.portfolio.balances_hidden, || BigNumberFormatter::plain_value(&output.value, asset.decimals).unwrap_or_else(|_| "—".into()));
                        let pending = if item.pending { " · Pending" } else { "" };
                        add(frozen.contains(output), format!("#{:<5}  {amount} {}{pending}", output.vout, asset.symbol), &output.transaction_id);
                    }
                }
            }
            (asset.symbol.as_str(), address)
        }
        OutputSource::Monero { address, outputs } => {
            for (position, output) in outputs.iter().enumerate() {
                let index = output.index.map_or_else(|| format!("Row {}", position + 1), |index| format!("#{index}"));
                let amount = balance_text(app.portfolio.balances_hidden, || BigNumberFormatter::plain_value(output.amount, 12).unwrap_or_else(|_| "—".into()));
                add(output.frozen, format!("{index:<6}  {amount} XMR"), &primitives::hex::encode(output.transaction));
            }
            ("XMR", address)
        }
    };
    let mut title = format!(" {symbol} UTXOs · {} ", shorten_mid(address, 10, 8));
    let shortcuts = if items.is_empty() {
        "[r] Refresh  [Esc] Back"
    } else {
        title.push_str(&format!("· {}/{} ", picker.selected + 1, items.len()));
        if area.width < 62 {
            "[Space] Toggle  [r] Reload  [Esc] Back"
        } else {
            "[↑/↓] Move  [Space] Freeze/unfreeze  [r] Refresh  [Esc] Back"
        }
    };
    render_picker_options(frame, area, &title, items, picker.selected, shortcuts, message);
}

fn render_token_picker(frame: &mut Frame, area: Rect, picker: &wallet_session::app::TokenPicker) -> u16 {
    use wallet_session::app::PickerScan;
    let title = format!(" Find tokens · {} · {} selected ", ChainAsset::from_chain(picker.chain).network_name, picker.checked.len());
    let width = area.width.min(68);
    let inner_width = width.saturating_sub(2);
    let source = if picker.chain == Chain::XLayer {
        format!("Last {} outgoing transactions · {}", gem_evm::rpc::discovery::HISTORY_LIMIT, picker.address)
    } else {
        picker.address.clone()
    };
    let source = Line::styled(source, Style::default().fg(ACCENT));
    let mut status = |message: &str, color| {
        render_text_dialog(frame, area, width, &title, vec![source.clone(), Line::default(), Line::styled(message, Style::default().fg(color))]);
        0
    };
    let results = match &picker.scan {
        PickerScan::Loading(_) => return status("Finding tokens…", MUTED),
        PickerScan::Finished(Err(error)) => return status(error, DANGER),
        PickerScan::Finished(Ok(results)) if results.tokens.is_empty() => {
            return if results.failed == 0 { status("No new tokens found", MUTED) } else { status("Could not load token details", DANGER) };
        }
        PickerScan::Finished(Ok(results)) => results,
    };
    let block = Block::bordered().title(title);
    let source = Paragraph::new(source).wrap(Wrap { trim: false });
    let source_height = source.line_count(inner_width) as u16;
    let mut message = "Unverified tokens · Check addresses before adding".to_string();
    if results.failed > 0 {
        message = format!("{} unavailable · {message}", results.failed);
    }
    let message = Paragraph::new(picker.error.as_deref().unwrap_or(&message)).wrap(Wrap { trim: false }).style(Style::default().fg(WARN));
    let notice_height = message.line_count(inner_width) as u16;
    let id_width = usize::from(inner_width.saturating_sub(4).max(1));
    let items: Vec<_> = results
        .tokens
        .iter()
        .enumerate()
        .map(|(index, asset)| {
            let mark = if picker.checked.contains(&index) { "[x]" } else { "[ ]" };
            let mut lines = vec![Line::from(format!("{mark} {}", asset.name))];
            let id: Vec<_> = asset.id.token_id.as_deref().unwrap_or_default().chars().collect();
            lines.extend(id.chunks(id_width).map(|part| Line::from(format!("    {}", part.iter().collect::<String>()))));
            ListItem::new(lines)
        })
        .collect();
    let rows = items.iter().map(ListItem::height).sum::<usize>().min(10) as u16;
    let dialog = centered_dialog(area, width, 4 + source_height + rows + notice_height);
    let [address, list, notice, _, help] = Layout::vertical([Constraint::Length(source_height), Constraint::Fill(1), Constraint::Length(notice_height), Constraint::Length(1), Constraint::Length(1)]).areas(block.inner(dialog));
    frame.render_widget(Clear, dialog);
    frame.render_widget(block, dialog);
    frame.render_widget(source, address);
    let rows = List::new(items).highlight_style(Style::default().fg(Color::Black).bg(ACCENT));
    render_stateful_list(frame, list, rows, picker.selected, results.tokens.len(), &mut 0);
    frame.render_widget(message, notice);
    frame.render_widget(shortcut_hints("[Space] Toggle  [Enter] Add selected"), help);
    list.height / 2
}

fn centered_dialog(area: Rect, width: u16, height: u16) -> Rect {
    let width = area.width.min(width);
    let height = area.height.min(height);
    Rect::new(area.x + (area.width - width) / 2, area.y + (area.height - height) / 2, width, height)
}

fn seed_columns(width: u16, words: &[&str], visible: bool) -> (usize, usize) {
    let word_width = if visible { words.iter().map(|word| Span::raw(*word).width()).max().unwrap_or_default() } else { SEED_MASK.len() };
    let cell_width = (word_width + 6).max(16);
    let columns = (usize::from(width.saturating_sub(2)) / cell_width).clamp(1, wallet_session::app::PHRASE_COLUMNS);
    (columns, cell_width)
}

const SEED_MASK: &str = "********";

fn seed_passphrase(value: &str, visible: bool) -> Paragraph<'_> {
    Paragraph::new(Line::from(vec![
        Span::styled(" BIP-39 Passphrase: ", Style::default().fg(WARN).add_modifier(Modifier::BOLD)),
        Span::raw(if visible { value } else { SEED_MASK }),
    ]))
    .wrap(Wrap { trim: false })
}

fn render_seed_grid(frame: &mut Frame, area: Rect, words: &[&str], passphrase: Option<Paragraph<'_>>, visible: bool) {
    let (columns, cell_width) = seed_columns(area.width, words, visible);
    let height = words.len().div_ceil(columns) as u16 + 2;
    let [grid, extra] = Layout::vertical([Constraint::Length(height), Constraint::Fill(1)]).areas(area);
    if grid.height < height || usize::from(grid.width) < cell_width + 2 || passphrase.as_ref().is_some_and(|text| text.line_count(extra.width) > usize::from(extra.height)) {
        frame.render_widget(Paragraph::new("Enlarge the terminal to see the full backup.").wrap(Wrap { trim: false }), area);
        return;
    }
    let rows = words.chunks(columns).enumerate().map(|(row, chunk)| {
        Row::new(chunk.iter().enumerate().map(move |(column, word)| {
            let number = row * columns + column + 1;
            Cell::from(Line::from(vec![Span::styled(format!(" {number:>2}. "), Style::default().fg(ACCENT)), Span::raw(if visible { *word } else { SEED_MASK })]))
        }))
    });
    let block = Block::bordered().border_style(Style::default().fg(MUTED)).title(format!(" Recovery Words ({}) ", words.len()));
    frame.render_widget(Table::new(rows, vec![Constraint::Fill(1); columns]).block(block), grid);
    if let Some(text) = passphrase {
        frame.render_widget(text, extra);
    }
}

fn render_utxo_review(frame: &mut Frame, area: Rect, app: &App, asset: &Asset, plan: &primitives::UtxoPlan, memo: Option<&str>) {
    let sections = presentation::utxo_sections(app, asset, plan, memo);
    let sections = sections.map(|(title, details)| {
        let width = usize::from(area.width.saturating_sub(4).max(1));
        let mut lines = Vec::new();
        for detail in details {
            let Detail::Output(mut label, amount, estimate) = detail else {
                lines.push(detail_line(detail));
                continue;
            };
            if label.is_ascii() {
                while label.len() > width {
                    let rest = label.split_off(width);
                    lines.push(Line::from(label));
                    label = rest;
                }
            }
            let amount = Span::styled(amount, Style::default().fg(ACCENT));
            let estimate = Span::styled(estimate, Style::default().fg(CONVERSION));
            let mut line = Line::from(label);
            if line.width() + amount.width() + estimate.width() > width {
                lines.push(line);
                line = Line::default();
            }
            line.push_span(amount);
            line.push_span(estimate);
            lines.push(line);
        }

        let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
        let height = paragraph.line_count(area.width.saturating_sub(4)) + 2;
        (title, paragraph, height)
    });
    let height = sections.iter().map(|s| s.2).sum::<usize>();
    let title = format!("Review Transfer · {} ({})", asset.name, asset.symbol);
    let (body, offset) = review_popup(frame, area, app, &title, height);
    let mut skip = usize::from(offset);
    let mut remaining = body;
    for (name, paragraph, height) in sections {
        if skip >= height {
            skip -= height;
            continue;
        }
        let visible = (height - skip).min(usize::from(remaining.height)) as u16;
        if visible == 0 {
            break;
        }
        let mut borders = Borders::LEFT | Borders::RIGHT;
        if skip == 0 {
            borders |= Borders::TOP;
        }
        if skip + usize::from(visible) == height {
            borders |= Borders::BOTTOM;
        }
        let mut block = Block::default().borders(borders).border_style(Style::default().fg(MUTED));
        if skip == 0 && !name.is_empty() {
            block = block.title(Line::styled(format!(" {name} "), Style::default().fg(ACCENT)));
        }
        let rect = Rect { height: visible, ..remaining };
        frame.render_widget(paragraph.block(block).scroll((skip.saturating_sub(1) as u16, 0)), rect);
        remaining.y += visible;
        remaining.height -= visible;
        skip = 0;
    }
}

fn review_popup(frame: &mut Frame, area: Rect, app: &App, title: &str, height: usize) -> (Rect, u16) {
    let bounds = centered_dialog(area, area.width, u16::try_from(height.saturating_add(4)).unwrap_or(u16::MAX));
    let inner = transfer_popup(frame, bounds, title, WARN);
    let [body, actions] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).spacing(1).areas(inner);
    let end = height.saturating_sub(usize::from(body.height));
    let limit = u16::try_from(end).unwrap_or(u16::MAX);
    app.scroll.review_end.set(limit);
    let offset = app.send.review_offset.get().min(limit);
    app.send.review_offset.set(offset);
    let complete = usize::from(offset) == end && body.height > 0 && body.width > 3;
    app.send.review_complete.set(complete);
    let hints = if !complete {
        "[↓] Scroll to review all details   [Esc] Back"
    } else if matches!(&app.modal, Some(Modal::ConfirmSend { prepared }) if matches!(prepared.load_input.input_type, TransactionInputType::Generic { .. })) {
        "[y] Sign and execute   [Esc] Back"
    } else {
        "[Enter] Sign and send   [Esc] Back"
    };
    frame.render_widget(Paragraph::new(shortcut_hints(hints)), actions);
    (body, offset)
}

fn render_text_dialog(frame: &mut Frame, area: Rect, width: u16, title: &str, lines: Vec<Line<'_>>) {
    let width = width.min(area.width);
    let content = Paragraph::new(lines).wrap(Wrap { trim: false });
    let dialog = centered_dialog(area, width, content.line_count(width.saturating_sub(2)) as u16 + 2);
    frame.render_widget(Clear, dialog);
    frame.render_widget(content.block(Block::bordered().title(title)), dialog);
}

fn render_swap_picker(frame: &mut Frame, area: Rect, app: &App, picker: &wallet_session::swap::SwapPicker) {
    let mut items = Vec::new();
    let mut current_group = None;
    let mut selected = 0;
    let bounds = transfer_bounds(area, 72, area.height);
    let inner_width = usize::from(bounds.width.saturating_sub(2).max(1));
    for (index, (group, name, label)) in picker.labels().enumerate() {
        if Some(group) != current_group {
            if let Some(name) = name {
                items.push(ListItem::new(name).style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)));
            }
            current_group = Some(group);
        }
        if index == picker.selected {
            selected = items.len();
        }
        let label = if name.is_some() { format!("  {label}") } else { label.to_owned() };
        let mut lines = Vec::new();
        for line in label.lines() {
            let chars: Vec<_> = line.chars().collect();
            lines.extend(chars.chunks(inner_width).map(|part| Line::from(part.iter().collect::<String>())));
        }
        items.push(ListItem::new(lines));
    }
    let count = items.iter().map(ListItem::height).sum::<usize>().clamp(1, 12) as u16;
    let height = count + 4 + if picker.search.is_some() { 3 } else { 0 };
    let width = items.iter().map(ListItem::width).max().unwrap_or_default().clamp(46, 70) as u16 + 2;
    let dialog = centered_dialog(bounds, width, height);
    frame.render_widget(Clear, dialog);
    let (list, hints) = if let Some(search) = &picker.search {
        let [filter, list] = Layout::vertical([Constraint::Length(3), Constraint::Fill(1)]).areas(dialog);
        frame.render_widget(Paragraph::new(format!("{search}_")).block(Block::bordered().title(" Search ")), filter);
        (list, "[Enter] Select  [Esc] Clear search")
    } else {
        (dialog, "[Enter] Select  [/] Filter")
    };
    app.scroll.visible_rows.set(list.height.saturating_sub(4));
    render_picker_options(frame, list, picker.title, items, selected, hints, "No matching options");
}

fn render_swap(frame: &mut Frame, area: Rect, app: &App, form: &wallet_session::swap::SwapForm) {
    use wallet_session::swap::SwapField;
    if let Some(picker) = &form.picker {
        render_swap_picker(frame, area, app, picker);
        return;
    }
    let bounds = transfer_bounds(area, 72, area.height);
    let width = bounds.width.saturating_sub(2);
    let wrap = Wrap { trim: false };
    let mut lines = Vec::new();
    let mut focused_row = None;
    let selected = Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD);
    if form.is_input() {
        for (field, label, value) in form.input_fields(app) {
            if matches!(field, SwapField::Receive | SwapField::Provider) {
                lines.push(Line::default());
            }
            let active = field == form.focused_field();
            let style = if active { selected } else { Style::default().fg(MUTED) };
            let mut row = Line::from(vec![Span::styled(format!(" {label:<15} "), style), Span::raw(value)]);
            if active && !matches!(field, SwapField::Amount | SwapField::Slippage) {
                let hint = shortcut_hints("  [Enter] Select");
                if row.width() + hint.width() <= usize::from(width) {
                    row.spans.extend(hint.spans);
                }
            }
            lines.push(row);
            if field == SwapField::Recipient
                && let Some(address) = form.recipient_address()
            {
                lines.push(Line::styled(format!(" {address}"), Style::default().fg(SUCCESS)));
            }
            if active {
                focused_row = Some(lines.len() - 1);
            }
        }
    }
    let details = form.details(app);
    if form.is_input() && !details.is_empty() {
        lines.push(Line::default());
    }
    lines.extend(details.into_iter().map(|detail| Line::from(format!(" {detail}"))));
    if form.is_input() {
        lines.push(Line::default());
        if form.focused_field() == SwapField::Review {
            focused_row = Some(lines.len());
            lines.push(Line::styled(" [Enter] Review swap ", selected));
        } else {
            lines.push(Line::styled(" Review swap", Style::default().fg(ACCENT)));
        }
    }
    let footer = || {
        let hints = form.footer().lines().map(|hint| shortcut_hints(hint).centered()).collect::<Vec<_>>();
        Paragraph::new(hints).wrap(wrap).style(Style::default().fg(MUTED))
    };
    let footer_height = (footer().line_count(width) as u16).min(bounds.height / 2);
    let focus_end = focused_row.map(|index| Paragraph::new(lines[..=index].to_vec()).wrap(wrap).line_count(width));
    let content = Paragraph::new(lines).wrap(wrap);
    let height = u16::try_from(content.line_count(width)).unwrap_or(u16::MAX);
    let dialog = centered_dialog(bounds, bounds.width, height.saturating_add(footer_height + 3));
    let inner = transfer_popup(frame, dialog, form.title(), ACCENT);
    let [body, actions] = Layout::vertical([Constraint::Fill(1), Constraint::Length(footer_height)]).spacing(1).areas(inner);
    let end = height.saturating_sub(body.height);
    let scroll = focus_end.map_or(form.scroll, |row| u16::try_from(row).unwrap_or(u16::MAX).saturating_sub(body.height));
    app.scroll.visible_rows.set(body.height);
    form.scroll_end.set(end);
    frame.render_widget(content.scroll((scroll.min(end), 0)), body);
    frame.render_widget(footer(), actions);
}

fn render_modal(frame: &mut Frame, area: Rect, app: &App, modal: &Modal) {
    let box_area = if modal.is_transfer_review() {
        transfer_bounds(area, 96, 32)
    } else if let Modal::Contract(form) = modal {
        transfer_bounds(area, 84, 17 + form.method.as_ref().map_or(0, |call| call.arguments.len() as u16))
    } else if let Modal::WalletGroups { names, .. } = modal {
        centered_dialog(area, 46, names.len().min(14) as u16 + 4)
    } else if matches!(modal, Modal::DisplayCurrency { .. }) {
        centered_dialog(area, 42, 20)
    } else if let Modal::WalletExport { wallet, .. } = modal {
        centered_dialog(area, 44, wallet_session::app::WalletAction::options(wallet).len() as u16 + 2)
    } else if let Modal::PickPrivateKey { wallet, .. } = modal {
        centered_dialog(area, 88, private_key_options(wallet, &app.store).count().min(16) as u16 + 2)
    } else if matches!(modal, Modal::SignMessage { .. } | Modal::VerifyMessage { .. } | Modal::ReviewMessage { .. }) {
        centered_dialog(area, 84, 22)
    } else if matches!(modal, Modal::MessageSignature { .. }) {
        centered_dialog(area, 84, 13)
    } else if area.width < 72 || area.height < 22 || matches!(modal, Modal::Search { .. }) {
        area
    } else if matches!(modal, Modal::History(_) | Modal::MoneroHistory { .. }) {
        centered_rect(80, 72, area)
    } else if matches!(modal, Modal::Outputs(_)) {
        centered_rect(94, 84, area)
    } else if matches!(modal, Modal::UnlockSaveWarning { .. }) {
        centered_dialog(area, 42, 6)
    } else if let Modal::Unlock { error, .. } = modal {
        centered_dialog(area, 40, 6 + u16::from(cfg!(any(target_os = "linux", windows))) + u16::from(error.is_some()))
    } else if matches!(modal, Modal::ContactEditor(_)) {
        centered_dialog(area, 84, 18)
    } else {
        centered_rect(72, 72, area)
    };
    if !modal.is_transfer_review()
        && !matches!(
            modal,
            Modal::Swap(_)
                | Modal::AddToken { .. }
                | Modal::ExportSecretReveal { .. }
                | Modal::ExportSecretPrompt { .. }
                | Modal::PickMessageChain { .. }
                | Modal::RenameWallet { .. }
                | Modal::ChangeLockPassword { .. }
                | Modal::ConfirmDeleteWallet { .. }
                | Modal::GroupName { .. }
        )
    {
        frame.render_widget(Clear, box_area);
    }
    app.scroll.visible_rows.set(box_area.height.saturating_sub(3));

    match modal {
        Modal::Contract(form) => render_contract(frame, box_area, form),
        Modal::History(history) => render_history(frame, box_area, app, history),
        Modal::MoneroHistory { address, transfers, selected, .. } => render_monero_history(frame, box_area, app, address, transfers.as_deref(), *selected),
        Modal::Outputs(picker) => render_output_picker(frame, box_area, app, picker),
        Modal::Swap(form) => render_swap(frame, area, app, form),
        Modal::DisplayCurrency { choices, selected, search, searching } => {
            let list = if *searching || !search.is_empty() {
                let [input, list] = Layout::vertical([Constraint::Length(3), Constraint::Fill(1)]).areas(box_area);
                let (text, title) = if *searching { (format!("{search}_"), "Search currencies") } else { (search.clone(), "Filter") };
                frame.render_widget(Paragraph::new(text).block(Block::bordered().title(title)), input);
                list
            } else {
                box_area
            };
            let mut items = Vec::new();
            let mut selected_row = 0;
            let mut last_group = None;
            for (index, currency) in DisplayCurrency::search(choices, search).into_iter().enumerate() {
                let fiat = currency.is_fiat();
                if last_group != Some(fiat) {
                    items.push(ListItem::new(if fiat { "Fiat" } else { "Tokens" }).style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)));
                    last_group = Some(fiat);
                }
                if index == *selected {
                    selected_row = items.len();
                }
                items.push(ListItem::new(format!("  {}", currency.label())));
            }
            let shortcuts = if *searching { "[Enter] Done" } else { "[/] Search  [Enter] Select" };
            app.scroll.visible_rows.set(list.height.saturating_sub(4));
            render_picker_options(frame, list, "Global Display Currency", items, selected_row, shortcuts, "No matching currencies");
        }
        Modal::CheckingSend(_) => {
            frame.render_widget(Paragraph::new("Rechecking network fee and balance…  [Esc] Cancel").wrap(Wrap { trim: true }).block(Block::bordered().title("Send")), box_area);
        }
        Modal::ResolveSend { details, confirmation, .. } => {
            frame.render_widget(Paragraph::new(format!("{details}\n\nThe network may have accepted this transfer. Verify the sender's history independently. Clearing this warning permits another payment.\n\nType CHECKED and press Enter to clear. Esc keeps the warning.\n{confirmation}_")).wrap(Wrap{trim:true}).block(Block::bordered().title("Unresolved broadcast")),box_area);
        }
        Modal::Search { entries, query, selected } => {
            let query_lower = query.to_lowercase();
            let results: Vec<_> = entries.iter().filter(|s| s.to_lowercase().contains(&query_lower)).collect();
            let [input, list, detail] = Layout::vertical([Constraint::Length(3), Constraint::Min(1), Constraint::Length((box_area.height / 3).clamp(4, 10))]).areas(box_area);
            frame.render_widget(Paragraph::new(format!("{query}_")).block(Block::bordered().title(format!(" Find · {} matches · ↑/↓ · Esc ", results.len()))), input);
            let mut state = ListState::default().with_selected(Some(*selected));
            frame.render_stateful_widget(List::new(results.iter().map(|s| ListItem::new(s.as_str()))).highlight_style(Style::default().fg(Color::Black).bg(ACCENT)), list, &mut state);
            let text = results.get(*selected).map(|s| s.as_str()).unwrap_or("No matches");
            frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }).block(Block::bordered().title("Details")), detail);
        }
        Modal::Help => {
            let tips = match app.tab {
                Tab::Wallets => "a Add wallet · r Rename · e Export or sign\ng Groups · m Move · K/J Reorder · p Password · d Delete\nSecret copy on local Wayland lasts one paste or 60 seconds",
                Tab::Portfolio => match app.portfolio_screen {
                    PortfolioScreen::Overview => "Enter Open · / Filter · p Pin · r Refresh\na Chains · t Token · d Remove · w Swap · h Wallets",
                    PortfolioScreen::Send { .. } if app.supports_payments() => "Ctrl+A Add output · Ctrl+D Delete output\n← / → Switch on Output\nCtrl+P Pick contact or wallet · Ctrl+S Save contact\nCtrl+U Clear field · Esc Back",
                    PortfolioScreen::Send { .. } => "Ctrl+P Pick contact or wallet · Ctrl+S Save contact\nCtrl+U Clear field · Esc Back",
                    _ => "j/k Select address · y Copy · s Send · r Refresh · Esc Back",
                },
                Tab::Contacts => "n New contact · e Edit · d Remove address · Esc Back",
                Tab::Debug if app.debug_log.detail.is_some() => "↑/↓ Scroll · Ctrl+U/D Half page · b Toggle body · Esc Back",
                Tab::Debug => "↑/↓ Select · Enter Open · ←/→ Pan · a All · i Info · e Errors",
                Tab::Nodes => "/ Filter · ↑/↓ Select · Enter Open · Esc Back",
                Tab::Statistics if app.statistics.detail.is_some() => "t/T Range · c Currency · ↑/↓ Scroll · Esc Assets",
                Tab::Statistics => "/ Filter · a Analytics · Tab View · [w/W] Wallet · t/T Range · s/S Sort · d Direction · g Groups · c Currency · ↑/↓ Scroll · Esc Back",
            };
            let lines = vec![
                Line::styled(format!("{:?}", app.tab), Style::default().fg(ACCENT)),
                Line::from(""),
                Line::from(tips.replace('\n', "  ")),
                Line::from(""),
                shortcut_hints("[Ctrl+U/D] Half page up/down in lists"),
                shortcut_hints(page_shortcuts(app)),
                shortcut_hints("[Ctrl+F] Find  [V] Toggle balances  [U] Unresolved send"),
                shortcut_hints("[L] Lock  [u] Unlock  [q] Quit"),
                Line::default(),
                shortcut_hints("[Esc / Enter] Close"),
            ];
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(Block::bordered().title("Help")), box_area);
        }
        Modal::ContactEditor(editor) => render_contact_editor(frame, box_area, editor),
        Modal::PickRecipient { choices, selected, .. } => {
            let items = choices
                .iter()
                .map(|choice| {
                    let mut label = format!("{} · {} · {}", choice.source.label(), choice.name, shorten_mid(&choice.address, 8, 6));
                    if let Some(memo) = &choice.memo {
                        label.push_str(&format!(" · Memo / Tag {memo}"));
                    }
                    ListItem::new(label)
                })
                .collect();
            let empty = "No contacts or other wallets on this network.";
            render_picker_options(frame, box_area, "Choose Recipient", items, *selected, "[Enter] Select  [Esc] Back", empty);
        }
        Modal::SaveToContact { selected, .. } => {
            let contacts = app.store.contacts();
            let items = contacts.iter().map(|contact| ListItem::new(contact.contact.name.as_str())).collect();
            render_picker_options(frame, box_area, "Save to Contact", items, *selected, "[Enter] Existing contact  [n] New contact  [Esc] Back", "No contacts yet.");
        }
        Modal::RemoveContactAddress { name, .. } => {
            frame.render_widget(
                Paragraph::new(vec![Line::from(format!("Remove the selected address from {name}?")), Line::from(""), shortcut_hints("[Enter] Remove  [Esc] Cancel")])
                    .wrap(Wrap { trim: false })
                    .block(Block::bordered().title("Remove Contact Address")),
                box_area,
            );
        }
        Modal::UnlockSaveWarning { .. } => {
            let lines = vec![
                Line::from("Unlocked for this session only."),
                Line::from("Enter your password next time."),
                Line::from(""),
                shortcut_hints("[Enter/Esc] Continue"),
            ];
            let block = Block::bordered().title(" Remember me unavailable ").border_style(Style::default().fg(WARN));
            frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: true }), box_area);
        }
        Modal::Unlock {
            passphrase,
            error,
            remember_focused,
            #[cfg(any(target_os = "linux", windows))]
            remember,
            ..
        } => {
            let mut lines = vec![
                lock_password_field(passphrase, !*remember_focused),
                #[cfg(any(target_os = "linux", windows))]
                if !app.wallet_service.remember_allowed {
                    Line::from("Browser session only")
                } else {
                    Line::styled(
                        format!("{} Remember me for 24 hours", if *remember { "[x]" } else { "[ ]" }),
                        Style::default().fg(if *remember_focused { ACCENT } else { Color::Reset }),
                    )
                },
                Line::from(""),
                shortcut_hints("[Enter] Unlock   [Esc] Browse Locked").style(Style::default().fg(MUTED)),
                shortcut_hints("[Ctrl+R] Reset Data").style(Style::default().fg(WARN)),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(" Unlock Wallet ")), box_area);
        }
        Modal::ConfirmSend { prepared } => {
            if let Some(plan) = &prepared.utxo_plan {
                return render_utxo_review(frame, box_area, app, &prepared.asset, plan, prepared.memo.as_deref());
            }
            let Some((title, details)) = presentation::transfer_review(app, prepared) else { return };
            let lines = detail_lines(details);
            let content = Paragraph::new(lines).wrap(Wrap { trim: false });
            let height = content.line_count(box_area.width.saturating_sub(2));
            let (body, offset) = review_popup(frame, box_area, app, title, height);
            frame.render_widget(content.scroll((offset, 0)), body);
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
            lines.push(shortcut_hints("[y] Copy Link (OSC 52)   [Enter / Esc] Close").style(Style::default().fg(MUTED)));
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Broadcast Success")), box_area);
        }
        Modal::MoneroSend(state) => {
            let (title, lines) = match state {
                MoneroSendState::Preparing { .. } => ("Send XMR", vec![Line::from("Preparing Monero transfer…"), Line::default(), shortcut_hints("[Esc] Cancel")]),
                MoneroSendState::Confirm { prepared, .. } => return render_utxo_review(frame, box_area, app, &Asset::from_chain(Chain::Monero), prepared.plan(), None),
                MoneroSendState::Signing { .. } => ("Send XMR", vec![Line::from("Signing Monero transaction locally…"), Line::default(), shortcut_hints("[Esc] Cancel")]),
                MoneroSendState::Pending { hash, sending, status } => {
                    let mut lines = vec![Line::from(format!("Transaction: {}", gem_encoding::encode_hex(hash)))];
                    if *sending {
                        lines.push(Line::from("Broadcasting signed transaction…"));
                    } else {
                        lines.push(match status {
                            Some(Ok(())) => Line::from(Span::styled("Broadcast accepted. Waiting for confirmations.", Style::default().fg(SUCCESS))),
                            Some(Err(error)) => Line::from(Span::styled(format!("Broadcast could not be confirmed: {error}"), Style::default().fg(DANGER))),
                            None => Line::from("Waiting for the scan to confirm this transaction."),
                        });
                        lines.push(Line::default());
                        lines.push(shortcut_hints("[r] Resend signed transaction   [y] Copy hash   [Esc] Close"));
                    }
                    ("Monero Transaction", lines)
                }
            };
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title(title)), box_area);
        }
        Modal::Monero {
            restore,
            checking,
            rescan,
            error,
            node_height,
            ..
        } => {
            let mut lines = Vec::new();
            if let Some(error) = error {
                lines.push(Line::from(Span::styled(error.as_str(), Style::default().fg(DANGER))));
            }
            if *checking {
                lines.extend([Line::from("Checking Monero mainnet…"), Line::default(), shortcut_hints("[Esc] Cancel")]);
            } else {
                if let Some(height) = node_height {
                    lines.push(Line::from(format!("Mainnet height: {height}")));
                }
                lines.push(Line::from(format!("Node: {}", app.monero_node_url())));
                if *rescan || node_height.is_some() {
                    lines.extend([
                        Line::from("Restore height or UTC date (YYYY-MM-DD)"),
                        Line::from(format!("> {restore}")),
                        Line::from("Use a restore point at or before your first XMR payment. Enter 0 to scan from genesis."),
                    ]);
                    if *rescan {
                        lines.extend([Line::from("Rebuilds the local XMR balance from the new restore point."), Line::default(), shortcut_hints("[Enter] Start rescan   [Esc] Cancel")]);
                    } else {
                        lines.push(Line::default());
                        lines.push(shortcut_hints("[Enter] Enable Monero   [n] Node   [Esc] Cancel"));
                    }
                } else {
                    lines.push(Line::default());
                    lines.push(shortcut_hints("[n] Change node   [Esc] Close and reopen Monero to retry"));
                }
            }
            let title = if *rescan { "Rescan Monero" } else { "Monero" };
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title(title)), box_area);
        }
        Modal::MoneroNode { url, error, .. } => {
            let mut lines = vec![
                Line::from("Monero Daemon RPC Endpoint"),
                Line::from(format!("Default: {DEFAULT_MONERO_NODE_URL}")),
                Line::from(""),
                Line::from(format!("URL: {url}")),
                Line::from(""),
                shortcut_hints("[Enter] Save (empty = default)   [Esc] Cancel").style(Style::default().fg(MUTED)),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Monero Node")), box_area);
        }
        Modal::ManageChains { .. } => {}
        Modal::AddToken { page: AddTokenPage::ChainSearch(search), .. } => {
            render_chain_picker(frame, area, search, app.token_capable_chains().into_iter(), &mut 0, "[↑/↓] Move  [Enter] Select");
        }
        Modal::AddToken { page: AddTokenPage::Find(picker), .. } => {
            app.scroll.visible_rows.set(render_token_picker(frame, area, picker));
        }
        Modal::AddToken {
            page: AddTokenPage::Form,
            chain_index,
            token_address,
            focus_address,
            error,
        } => {
            let chains = app.token_capable_chains();
            let discovery = chains.get(*chain_index).copied().is_some_and(wallet_session::network::supports_token_discovery);
            let chain_label = chains.get(*chain_index).copied().map(network_label).unwrap_or_else(|| "None".to_string());
            let field_style = |focused| if focused { Style::default().fg(Color::Black).bg(ACCENT) } else { Style::default() };
            let mut chain = Line::from(vec![Span::styled(" Chain   : ", field_style(!*focus_address)), Span::raw(chain_label)]);
            chain.spans.extend(shortcut_hints("  [←/→] [/] Search").spans);
            let mut lines = vec![chain, Line::from(vec![Span::styled(" Address : ", field_style(*focus_address)), Span::raw(token_address)])];
            if let Some(err) = error {
                lines.push(Line::styled(err.as_str(), Style::default().fg(DANGER)));
            }
            lines.extend([
                Line::default(),
                action_shortcuts(&[("[Enter]", " Lookup & Add", true), ("[Ctrl+F]", " Find tokens", discovery)]).style(Style::default().fg(Color::White)),
            ]);
            render_text_dialog(frame, area, 64, "Add Custom Token", lines);
        }
        Modal::AddNode { chain, url, error } => {
            let mut lines = vec![
                Line::from(format!("Add Custom RPC Endpoint for {chain}")),
                Line::from(""),
                Line::from(format!("URL: {url}")),
                Line::from(""),
                shortcut_hints("[Enter] Save & Select   [Esc] Cancel").style(Style::default().fg(MUTED)),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Custom RPC")), box_area);
        }
        Modal::WalletExport { wallet, selected } => {
            use wallet_session::app::WalletAction;
            let block = Block::bordered().title(format!("Export Wallet · {}", wallet.name));
            let choices = block.inner(box_area);
            frame.render_widget(block, box_area);
            let options = WalletAction::options(wallet);
            let list = List::new(options.iter().map(|action| match action {
                WalletAction::Seed => "Export Seed Phrase",
                WalletAction::PrivateKey => "Export Private Key",
                WalletAction::Sign => "Sign Message",
                WalletAction::Verify => "Verify Message",
            }))
            .highlight_style(Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD));
            render_stateful_list(frame, choices, list, *selected, options.len(), &mut 0);
        }
        Modal::PickPrivateKey { wallet, selected } => {
            app.scroll.visible_rows.set(box_area.height.saturating_sub(2));
            let items = private_key_options(wallet, &app.store)
                .filter_map(|option| match option {
                    WalletSecret::PrivateKey(account) => Some(ListItem::new(format!("{}  {}", ChainAsset::from_chain(account.chain).network_name, account.address))),
                    WalletSecret::MoneroKeys { address } => Some(ListItem::new(format!("Monero  {address}"))),
                    WalletSecret::SeedPhrase | WalletSecret::ImportedPrivateKey(_) => None,
                })
                .collect::<Vec<_>>();
            let count = items.len();
            let list = List::new(items).block(Block::bordered().title("Export Private Key")).highlight_style(Style::default().bg(ACCENT).fg(Color::Black));
            render_stateful_list(frame, box_area, list, *selected, count, &mut 0);
        }
        Modal::PickMessageChain { wallet, action, selected } => {
            let (title, items) = match action {
                MessageAction::Sign => (
                    "Sign Message · Select Chain",
                    signing_accounts(wallet)
                        .map(|account| ListItem::new(format!("{}  {}", ChainAsset::from_chain(account.chain).network_name, account.address)))
                        .collect::<Vec<_>>(),
                ),
                MessageAction::Verify => (
                    "Verify Message · Select Chain",
                    MessageFormat::verification_chains().map(|(chain, _)| ListItem::new(ChainAsset::from_chain(chain).network_name)).collect::<Vec<_>>(),
                ),
            };
            let count = items.len();
            let width = if matches!(action, MessageAction::Sign) { 84 } else { 44 };
            let picker = centered_dialog(area, width, count.min(16) as u16 + 2);
            app.scroll.visible_rows.set(picker.height.saturating_sub(2));
            frame.render_widget(Clear, picker);
            let list = List::new(items).block(Block::bordered().title(title)).highlight_style(Style::default().bg(ACCENT).fg(Color::Black));
            render_stateful_list(frame, picker, list, *selected, count, &mut 0);
        }
        Modal::SignMessage { wallet, account, message, field } => {
            let block = Block::bordered().title(" Sign Message ");
            let inner = block.inner(box_area);
            frame.render_widget(block, box_area);
            let mut lines = detail_lines(presentation::signing_summary(&wallet.name, account));
            if let Some(hint) = MessageFormat::for_chain(account.chain).and_then(MessageFormat::input_hint) {
                lines.push(Line::styled(hint, Style::default().fg(WARN)));
            }
            let summary = Paragraph::new(lines).wrap(Wrap { trim: false });
            let [info, input, _, action] = Layout::vertical([Constraint::Length(summary.line_count(inner.width) as u16), Constraint::Fill(1), Constraint::Length(1), Constraint::Length(1)]).areas(inner);
            frame.render_widget(summary, info);
            message_input(frame, input, "Message", message, *field == MessageField::Message);
            message_action(frame, action, *field, "Review");
        }
        Modal::ReviewMessage {
            wallet,
            account,
            message,
            scroll,
            near_check,
            error,
            ..
        } => {
            let block = Block::default().borders(Borders::ALL).title("Review Message");
            let inner = block.inner(box_area);
            frame.render_widget(block, box_area);
            let summary = Paragraph::new(detail_lines(presentation::signing_summary(&wallet.name, account))).wrap(Wrap { trim: false });
            let [info, body, _, footer] = Layout::vertical([Constraint::Length(summary.line_count(inner.width) as u16), Constraint::Fill(1), Constraint::Length(1), Constraint::Length(3)]).areas(inner);
            frame.render_widget(summary, info);
            let block = Block::bordered().title(" Exact message · escaped ").border_style(Style::default().fg(ACCENT));
            let text = block.inner(body);
            frame.render_widget(block, body);
            app.scroll.visible_rows.set(text.height);
            let quoted = format!("\"{}\"", message.escape_default());
            let rows = quoted.as_bytes().chunks(usize::from(text.width.max(1)));
            let end = rows.len().saturating_sub(usize::from(text.height));
            app.scroll.review_end.set(u16::try_from(end).unwrap_or(u16::MAX));
            let offset = usize::from(*scroll).min(end);
            let lines = rows
                .skip(offset)
                .take(usize::from(text.height))
                .map(|row| Line::from(std::str::from_utf8(row).expect("escaped message is ASCII")))
                .collect::<Vec<_>>();
            frame.render_widget(Paragraph::new(lines), text);
            let actions = if near_check.is_some() { "Checking NEAR full-access key…  [h/Esc] Cancel" } else { "[Enter] Sign" };
            let mut footer_lines = vec![shortcut_hints(actions)];
            if let Some(error) = error {
                footer_lines.push(Line::from(Span::styled(error.as_str(), Style::default().fg(DANGER))));
            } else {
                footer_lines.push(Line::from(Span::styled("A signature can authorize actions. Sign only messages you trust.", Style::default().fg(WARN))));
            }
            frame.render_widget(Paragraph::new(footer_lines).wrap(Wrap { trim: false }), footer);
        }
        Modal::MessageSignature { account, signature } => {
            let mut lines = vec![message_detail("Signer", &account.address)];
            if account.chain == Chain::Near
                && let Some(key) = gem_near::address::address_to_public_key(&account.address).ok().or_else(|| account.extended_public_key.clone())
            {
                lines.push(message_detail("NEAR public key", key));
            }
            lines.extend([message_detail("Signature", signature.as_str()), Line::from(""), shortcut_hints("[y] Copy signature")]);
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Message Signature")), box_area);
        }
        Modal::VerifyMessage { form, .. } => {
            let block = Block::bordered().title(format!(" Verify Message · {} ", ChainAsset::from_chain(form.chain).network_name));
            let inner = block.inner(box_area);
            frame.render_widget(block, box_area);
            let mut lines = vec![message_detail("Format", form.format.label())];
            if let Some(hint) = form.format.input_hint() {
                lines.push(Line::styled(hint, Style::default().fg(WARN)));
            }
            let summary = Paragraph::new(lines).wrap(Wrap { trim: false });
            let [info, signer, message, signature, result, _, action] = Layout::vertical([
                Constraint::Length(summary.line_count(inner.width) as u16),
                Constraint::Length(4),
                Constraint::Fill(1),
                Constraint::Length(5),
                Constraint::Length(u16::from(form.result.is_some())),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .areas(inner);
            frame.render_widget(summary, info);
            let label = if form.chain == Chain::Near { "Signer address or NEAR public key" } else { "Signer address" };
            message_input(frame, signer, label, &form.address, form.field == MessageField::Address);
            message_input(frame, message, "Message", &form.message, form.field == MessageField::Message);
            message_input(frame, signature, "Signature", &form.signature, form.field == MessageField::Signature);
            if let Some(outcome) = form.result {
                let (message, color) = match outcome {
                    Ok(true) => ("Signature matches the message and signer", SUCCESS),
                    Ok(false) => ("Signature does not match the message and signer", DANGER),
                    Err(error) => (error, DANGER),
                };
                frame.render_widget(Line::styled(message, Style::default().fg(color)), result);
            }
            message_action(frame, action, form.field, "Verify");
        }
        Modal::ExportSecretPrompt { wallet, kind, passphrase, error, .. } => {
            let title = if matches!(kind, WalletSecret::SeedPhrase) { "Export Seed Phrase" } else { "Export Private Key" };
            let mut lines = detail_lines(presentation::export_details(wallet, kind));
            lines.extend([
                Line::default(),
                Line::from("Re-enter the lock password to continue."),
                lock_password_field(passphrase, true),
                Line::from(""),
                shortcut_hints("[Enter] Reveal"),
            ]);
            if let Some(err) = error {
                lines.push(Line::styled(err.as_str(), Style::default().fg(DANGER)));
            }
            render_text_dialog(frame, area, if matches!(kind, WalletSecret::SeedPhrase) { 48 } else { 80 }, title, lines);
        }
        Modal::ExportSecretReveal {
            wallet,
            selected,
            copy_status,
            seed_visible,
            targets,
            kind,
            shared_networks,
            secret,
            bip39_passphrase,
            ..
        } => {
            let seed = matches!(kind, WalletSecret::SeedPhrase);
            let title = if seed { "Seed Phrase" } else { "Private Key" };
            let mut lines = detail_lines(presentation::export_details(wallet, kind));
            if seed {
                lines.push(Line::from("Keep offline"));
            } else {
                lines.push(Line::from(if matches!(kind, WalletSecret::MoneroKeys { .. }) {
                    "Anyone with the private spend key can control this account."
                } else {
                    "Anyone with this private key can control this account."
                }));
                if !shared_networks.is_empty() {
                    let networks = shared_networks.iter().map(|chain| ChainAsset::from_chain(*chain).network_name).collect::<Vec<_>>().join(", ");
                    lines.push(Line::from(format!("This key also controls accounts on {networks}.")));
                }
            }
            let block = Block::bordered().border_style(Style::default().fg(DANGER)).title(title);
            let keys = kind.keys(secret);
            let mut hits = SecretTargets::default();
            let footer_height = u16::from(keys.len() > 1);
            if seed && let Some(derivation) = app.store.monero_derivation(&wallet.id) {
                lines.push(Line::from(match derivation {
                    gem_derivation::MoneroDerivation::Bip39(path) => format!("Monero · BIP-39 · {path}"),
                    gem_derivation::MoneroDerivation::Polyseed => "Monero · Polyseed".into(),
                    gem_derivation::MoneroDerivation::Legacy => "Monero · Legacy".into(),
                }));
            }
            let width = area.width.min(if seed { 78 } else { 88 });
            let inner_width = width.saturating_sub(2);
            let header = Paragraph::new(lines).wrap(Wrap { trim: false });
            let height = header.line_count(inner_width) as u16;
            let words = if seed { secret.split_whitespace().collect::<Vec<_>>() } else { Vec::new() };
            let passphrase = bip39_passphrase.as_ref().map(|value| seed_passphrase(value, *seed_visible));
            let status_height = u16::from(matches!(copy_status, SecretCopy::Status(_)));
            let rows = if seed {
                let grid = words.len().div_ceil(seed_columns(inner_width, &words, *seed_visible).0);
                let extra = passphrase.as_ref().map_or(0, |text| text.line_count(inner_width));
                grid + extra + 2 + usize::from(status_height)
            } else {
                keys.iter().map(|(_, value)| 2 + Paragraph::new(*value).wrap(Wrap { trim: false }).line_count(inner_width.saturating_sub(2))).sum::<usize>()
            };
            let total = usize::from(height) + rows + 4 + usize::from(footer_height);
            let dialog = centered_dialog(area, width, u16::try_from(total).unwrap_or(u16::MAX));
            let inner = block.inner(dialog);
            frame.render_widget(Clear, dialog);
            frame.render_widget(block, dialog);
            if !seed && total > usize::from(dialog.height) {
                targets.set(hits);
                frame.render_widget(Paragraph::new("Enlarge the terminal to see the full private key.").wrap(Wrap { trim: false }), inner);
                return;
            }
            let [body, _, button, footer] = Layout::vertical([Constraint::Min(1), Constraint::Length(1), Constraint::Length(1), Constraint::Length(footer_height)]).areas(inner);
            let [info, mut remaining] = Layout::vertical([Constraint::Length(height), Constraint::Min(keys.len() as u16 * 3)]).areas(body);
            frame.render_widget(header, info);
            if seed {
                let [grid, status] = Layout::vertical([Constraint::Fill(1), Constraint::Length(status_height)]).areas(remaining);
                render_seed_grid(frame, grid, &words, passphrase, *seed_visible);
                if let SecretCopy::Status(message) = copy_status {
                    frame.render_widget(Paragraph::new(*message).style(Style::default().fg(WARN)), status);
                }
            } else {
                for (index, (label, value)) in keys.iter().enumerate() {
                    let active = index == *selected;
                    let color = if active { ACCENT } else { MUTED };
                    let title = format!("{} {label} ", if active { "▶" } else { " " });
                    let key = Paragraph::new(*value)
                        .style(Style::default().fg(if active { Color::White } else { MUTED }))
                        .block(Block::bordered().title(title).border_style(Style::default().fg(color)))
                        .wrap(Wrap { trim: false });
                    let height = key.line_count(remaining.width.saturating_sub(2)) as u16;
                    let reserve = (keys.len() - index - 1) as u16 * 3;
                    let [row, rest] = Layout::vertical([Constraint::Length(height), Constraint::Min(reserve)]).areas(remaining);
                    hits.keys[index] = hit_target(row);
                    frame.render_widget(key, row);
                    remaining = rest;
                }
            }
            let copy = if seed { " [y] Copy seed phrase " } else { " [y] Copy selected key " };
            let [copy_area, status] = Layout::horizontal([Constraint::Length(copy.len() as u16), Constraint::Fill(1)]).areas(button);
            if (seed || !keys.is_empty()) && copy_area.width == copy.len() as u16 {
                hits.copy = hit_target(copy_area);
                frame.render_widget(Paragraph::new(copy).style(Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)), copy_area);
            }
            if seed {
                let toggle = if *seed_visible { " [s] Hide " } else { " [s] Show " };
                let [_, button] = Layout::horizontal([Constraint::Length(1), Constraint::Length(toggle.len() as u16)]).flex(ratatui::layout::Flex::Start).areas(status);
                if button.width == toggle.len() as u16 {
                    hits.visibility = hit_target(button);
                    frame.render_widget(Paragraph::new(toggle).style(Style::default().fg(Color::Black).bg(WARN).add_modifier(Modifier::BOLD)), button);
                }
            } else if let SecretCopy::Status(message) = copy_status {
                frame.render_widget(Paragraph::new(format!(" {message}")).style(Style::default().fg(WARN)), status);
            }
            if keys.len() > 1 {
                frame.render_widget(shortcut_hints("[↑/↓ or j/k] Select"), footer);
            }
            targets.set(hits);
        }
        Modal::RenameWallet { wallet, name, error } => {
            let mut lines = vec![
                Line::from(Span::styled(format!("Rename wallet '{}'", wallet.name), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from(vec![Span::styled(" New Name : ", Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)), Span::raw(format!(" {name}_"))]),
                Line::from(""),
                shortcut_hints("[Enter] Save").style(Style::default().fg(MUTED)),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            render_text_dialog(frame, area, 48, "Rename Wallet", lines);
        }
        Modal::WalletGroups { names, selected, wallet } => {
            let current = app.store.current_group_name();
            let items = names.iter().map(|name| ListItem::new(if *name == current { format!("{name} *") } else { name.clone() })).collect();
            let title = wallet.as_ref().map_or_else(|| "Wallet Groups".to_string(), |w| format!("Move {} to group", w.name));
            app.scroll.visible_rows.set(box_area.height.saturating_sub(4));
            render_picker_options(frame, box_area, &title, items, *selected, "[a] Add  [d] Delete  [r] Rename", "");
        }
        Modal::GroupName { rename, wallet, name, error, .. } => {
            let title = if *rename {
                "Rename Group"
            } else if wallet.is_some() {
                "New Group · Move Wallet"
            } else {
                "New Group · Switch"
            };
            let mut lines = vec![Line::from(format!("Name  {name}_")), Line::from(""), shortcut_hints("[Enter] Save  [Esc] Cancel")];
            if let Some(err) = error {
                lines.push(Line::styled(err.as_str(), Style::default().fg(DANGER)));
            }
            render_text_dialog(frame, area, 46, title, lines);
        }
        Modal::ConfirmDeleteWallet { wallet } => {
            let lines = vec![
                Line::from(Span::styled(format!("Delete wallet '{}' ({})?", wallet.name, wallet.id), Style::default().fg(DANGER).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from("This removes the local keystore file and cached wallet state."),
                Line::from(""),
                shortcut_hints("[Enter] Confirm").style(Style::default().fg(MUTED)),
            ];
            render_text_dialog(frame, area, 64, "Confirm Delete", lines);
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
                Line::from("All local wallets · At least 6 characters"),
                Line::from(""),
                Line::from(vec![Span::styled(" Current Password : ", field_style(ChangePasswordField::Current)), Span::raw(format!(" {}", "*".repeat(current.len())))]),
                Line::from(vec![Span::styled(" New Password     : ", field_style(ChangePasswordField::New)), Span::raw(format!(" {}", "*".repeat(new_password.len())))]),
                Line::from(vec![
                    Span::styled(" Confirm Password : ", field_style(ChangePasswordField::Confirm)),
                    Span::raw(format!(" {}", "*".repeat(confirm_password.len()))),
                ]),
                Line::from(""),
                shortcut_hints("[Enter] Save").style(Style::default().fg(MUTED)),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(DANGER))));
            }
            render_text_dialog(frame, area, 58, "Change Lock Password", lines);
        }
        Modal::ConfirmResetApp { confirmation, error } => {
            let mut lines = vec![
                Line::from(Span::styled("FORGOT LOCK PASSWORD — RESET LOCAL APP DATA?", Style::default().fg(DANGER).add_modifier(Modifier::BOLD))),
                Line::from(""),
                Line::from("Encrypted keystores cannot be recovered without the lock password."),
                Line::from("Resetting erases all local wallets and contacts. You can re-import wallets from your 12/24-word recovery phrases."),
                Line::from(""),
                Line::from(vec![Span::raw("Type RESET to confirm: "), Span::styled(confirmation.as_str(), Style::default().add_modifier(Modifier::BOLD))]),
                Line::from(""),
                shortcut_hints("[Enter] Erase & Reset   [Esc] Cancel").style(Style::default().fg(MUTED)),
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

fn render_manage_chains_modal(frame: &mut Frame, area: Rect, filter: &str, filtering: bool, selected: usize, chains: &[Chain], enabled: &std::collections::HashSet<Chain>, scroll_state: &mut usize) -> u16 {
    let box_area = centered_dialog(area, 50, area.height - area.height / 4);
    frame.render_widget(Clear, box_area);

    let chain_len = chains.len();
    let chunks = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(5)]).split(box_area);

    let top = if filtering {
        Line::from(format!("Filter (typing): {filter}_"))
    } else {
        let mut line = shortcut_hints("[/] Filter  [Space/Enter] Toggle");
        if !filter.is_empty() {
            line.push_span(format!("  {filter}"));
        }
        line
    };
    frame.render_widget(Paragraph::new(top).block(Block::default().borders(Borders::ALL).title("Add Chain")), chunks[0]);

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
    chunks[1].height.saturating_sub(2)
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

#[cfg(test)]
mod tests {
    use super::*;
    use prices::providers::frankfurter::FiatQuote;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::fs;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::sync::mpsc;
    use wallet_session::network::WalletNetwork;
    use wallet_session::storage::LocalStore;
    use wallet_session::wallet_service::WalletService;
    use zeroize::Zeroizing;

    fn statistics_test_holdings() -> Vec<StatisticsAsset<'static>> {
        let symbols = ["G1", "G2", "G3", "G4", "G5", "G6", "L1", "L2", "L3", "L4", "L5", "L6"];
        symbols
            .into_iter()
            .enumerate()
            .map(|(index, symbol)| StatisticsAsset {
                id: AssetId::from_token(Chain::Ethereum, symbol),
                symbol,
                name: symbol,
                decimals: 0,
                price: None,
                change: Some(if index < 6 { 10.0 } else { -10.0 }),
                quantity: None,
                balance: None,
                usd: Some((index % 6 + 1) as f64 * 100.0),
            })
            .collect()
    }

    #[test]
    fn test_statistics_groups_assets_beyond_top_ten() {
        let statistics = wallet_session::statistics::Statistics::default();
        let rate = DisplayRate {
            currency: DisplayCurrency::Usd,
            units_per_usd: Some(1.0),
            benchmark_change: Some(0.0),
        };
        let rows = statistics_test_holdings();
        for (height, count, visible, remaining) in [(32, 10, 10, None), (32, 11, 10, Some("2.8%")), (32, 12, 10, Some("4.8%")), (13, 12, 5, Some("38.1%"))] {
            let mut terminal = Terminal::new(TestBackend::new(60, height)).unwrap();
            terminal.draw(|frame| render_analytics(frame, frame.area(), &rate, &rows[..count], &[], &statistics)).unwrap();
            let screen = buffer_text(terminal.backend().buffer());
            let mut allocation = screen
                .lines()
                .map(str::trim)
                .skip_while(|line| !line.starts_with("Asset allocation"))
                .skip(1)
                .take_while(|line| !line.starts_with("Balances"))
                .filter(|line| !line.is_empty());
            assert_eq!(allocation.by_ref().take(visible).filter(|line| line.starts_with(['G', 'L'])).count(), visible);
            if let Some(percentage) = remaining {
                let others = allocation.next().unwrap();
                assert!(others.starts_with("Others") && others.trim_end().ends_with(percentage), "{others}");
            }
            assert!(allocation.next().is_none());
        }
    }

    #[test]
    fn test_statistics_limits_gains_and_losses_independently() {
        let mut statistics = wallet_session::statistics::Statistics::default();
        statistics.performance = true;
        let rate = DisplayRate {
            currency: DisplayCurrency::Usd,
            units_per_usd: Some(1.0),
            benchmark_change: Some(0.0),
        };
        let rows = statistics_test_holdings();
        let mut terminal = Terminal::new(TestBackend::new(60, 32)).unwrap();
        terminal.draw(|frame| render_analytics(frame, frame.area(), &rate, &rows, &[], &statistics)).unwrap();
        let screen = buffer_text(terminal.backend().buffer());
        let (gains, losses) = screen.split_once("Largest gains").unwrap().1.split_once("Largest losses").unwrap();
        let ranked = |section: &str, prefix: char| section.lines().map(str::trim).filter(|line| line.starts_with(prefix)).map(|line| line[..2].to_owned()).collect::<Vec<_>>();
        assert_eq!(ranked(gains, 'G'), ["G6", "G5", "G4", "G3", "G2"]);
        assert_eq!(ranked(losses, 'L'), ["L6", "L5", "L4", "L3", "L2"]);
    }

    fn check_statistics_filter(app: &mut App, terminal: &mut Terminal<TestBackend>) {
        let draw = |app: &mut App, terminal: &mut Terminal<TestBackend>| {
            terminal.draw(|frame| render(frame, app)).unwrap();
            buffer_text(terminal.backend().buffer())
        };
        assert!(draw(app, terminal).contains("[/] Filter"));
        app.handle_input(Command::Character('/').into());
        app.handle_input(Command::Character('q').into());
        assert!(!app.should_quit);
        app.handle_paste("qq");
        let empty = draw(app, terminal);
        assert!(empty.contains("[Enter] Done") && empty.contains("No matching assets"));
        assert!(app.statistics.asset_click_targets.is_empty());
        app.handle_input(Command::Submit.into());
        app.handle_input(Command::Submit.into());
        assert!(app.statistics.detail.is_none());
        app.handle_input(Command::Character('/').into());
        let clear = Input::new(Command::Character('u'), Modifiers::CONTROL);
        app.handle_input(clear);
        app.handle_paste("uSdC");
        let defi = draw(app, terminal);
        assert!(defi.contains("Hyperliquid DeFi") && !defi.contains("Native Assets") && !defi.contains("Contract Tokens"));
        assert!(defi.contains("Total $7,925.00"));
        app.handle_input(clear);
        app.handle_paste("Base");
        let native = draw(app, terminal);
        assert!(native.contains("│ETH ") && !native.contains("│XMR ") && !native.contains("Hyperliquid DeFi"));
        app.handle_input(clear);
        app.handle_paste("test token");
        app.handle_input(Command::Submit.into());
        let token = draw(app, terminal);
        assert!(token.contains("Filter: test token") && token.contains("│TEST ") && !token.contains("Native Assets"));
        assert_eq!(app.statistics.asset_click_targets.len(), 1);
        let selected = app.statistics.asset_click_targets[0].1.clone();
        app.handle_input(Command::Down.into());
        app.handle_input(Command::Submit.into());
        assert_eq!(app.statistics.detail.as_ref(), Some(&selected));
        app.handle_input(Command::Back.into());
        assert_eq!(app.statistics.filter, "test token");
        app.handle_input(Command::Back.into());
        assert_eq!(app.tab, Tab::Statistics);
        assert!(app.statistics.filter.is_empty());
        assert!(draw(app, terminal).contains("Native Assets"));
    }

    #[tokio::test]
    async fn test_statistics_totals_and_wallet_breakdown() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_statistics_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let first = wallet_service
            .create_wallet(
                "Main Wallet".to_string(),
                wallet_service.generate_mnemonic(12).unwrap(),
                Zeroizing::new(String::new()),
                Some(Zeroizing::new("passphrase123".to_string())),
            )
            .unwrap();
        let first = wallet_service.enable_chain(&first, Chain::Base).unwrap();
        let (second, _, _) = wallet_service.create_sibling_wallet(&first, &wallet_service.next_sibling_name(&first)).unwrap();
        let id = Chain::Ethereum.as_asset_id();
        for (wallet, chain, available, staked) in [(&first, Chain::Ethereum, 1_000_000_000_000_000_001u128, 500_000_000_000_000_000u128), (&second, Chain::Base, 2_000_000_000_000_000_000u128, 0)] {
            let mut balance = AssetBalance::new(chain.as_asset_id(), available.into());
            balance.balance.staked = staked.into();
            store.save_account_balances(&wallet.id, vec![(wallet.account(chain).unwrap().address.clone(), balance)]).unwrap();
        }
        store
            .save_prices([(id.to_string(), Price::new(2_000.0, 25.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko))].into())
            .unwrap();

        for (wallet, quantity) in [(&first, 1_000_000_000_000u64), (&second, 2_000_000_000_000u64)] {
            let scan = serde_json::from_value(serde_json::json!({
                "restore_height": 100,
                "blocks": [{"height": 100, "hash": ([1u8; 32])}],
                "outputs": [{
                    "height": 100,
                    "transaction": ([2u8; 32]),
                    "key_image": ([3u8; 32]),
                    "amount": quantity,
                    "unlock": "Standard",
                    "spent": null
                }]
            }))
            .unwrap();
            store
                .save_monero_wallet(
                    &wallet.id,
                    wallet_session::storage::MoneroWalletState {
                        address: wallet.id.id(),
                        scan,
                        disabled: false,
                    },
                )
                .unwrap();
        }
        store
            .save_prices([(Chain::Monero.as_asset_id().to_string(), Price::new(300.0, 25.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko))].into())
            .unwrap();

        let token_id = primitives::AssetId::from_token(Chain::Ethereum, "0x0000000000000000000000000000000000000001");
        store.add_asset(&first.id, Asset::new(token_id.clone(), "Test Token".into(), "TEST".into(), 0, primitives::AssetType::ERC20)).unwrap();
        store
            .save_account_balances(&first.id, vec![(first.account(Chain::Ethereum).unwrap().address.clone(), AssetBalance::new(token_id, 1u32.into()))])
            .unwrap();

        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);
        let active_wallet_id = app.portfolio.active_wallet.as_ref().unwrap().id.clone();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();

        app.debug_log.record(LogLevel::Info, "disabled");
        assert_eq!(app.debug_log.entries().count(), 0);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let normal = buffer_text(terminal.backend().buffer());
        assert!(normal.contains("[P] Contacts"));
        assert!(!normal.contains("[0] Debug"));
        app.handle_input(Input::from(Command::Character('?')));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let help = buffer_text(terminal.backend().buffer());
        assert!(matches!(app.modal, Some(Modal::Help)));
        assert!(!help.contains("[0] Debug"));
        app.handle_input(Input::from(Command::Back));
        app.debug_log.enabled = true;
        app.handle_input(Input::new(Command::Character('S'), Modifiers::NONE));
        assert_eq!(app.tab, Tab::Statistics);
        app.set_status("Statistics status", false);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let overview = buffer_text(buffer);
        let statistics_actions = overview.lines().position(|line| line.starts_with("┌Statistics Actions")).unwrap();
        let action_row = overview.lines().nth(statistics_actions + 1).unwrap();
        assert!(action_row.starts_with("│[s/S] Sort  [d] Direction") && action_row.ends_with('│'));
        assert_eq!(buffer[(1, (statistics_actions + 1) as u16)].fg, ACCENT);
        assert!(!overview.contains("[Enter] Wallets") && !overview.contains("[h/Esc]"));
        assert!(overview.lines().nth(statistics_actions + 2).unwrap().contains("[r] Refresh  [c] Currency"));
        let summary_column = 30;
        assert!(overview.lines().nth(statistics_actions).unwrap().chars().skip(summary_column).collect::<String>().starts_with("┌Statistics Summary"));
        let tracking = format!("0/{} Accounts Tracked", app.statistics.group.account_tracking().1);
        for (offset, expected) in [
            (1, "Total $7,900.00  24h PnL +$1,580.00 +25.00%"),
            (2, tracking.as_str()),
            (3, "Sort  : [USD Value] [Price] [Percentage] [PnL] ↓"),
            (4, "Range : [24h] [7d] [30d] [90d] [1y] [YTD]"),
        ] {
            let line = overview.lines().nth(statistics_actions + offset).unwrap().chars().skip(summary_column).collect::<String>();
            assert!(line.starts_with(&format!("│{expected}")) && line.ends_with('│'), "{line}");
        }
        assert_eq!(buffer[((summary_column + 1 + "Sort  : ".len()) as u16, (statistics_actions + 3) as u16)].fg, Color::Yellow);
        assert_eq!(buffer[((summary_column + 1 + "Sort  : [USD Value] ".len()) as u16, (statistics_actions + 3) as u16)].fg, MUTED);
        let footer = overview.lines().last().unwrap();
        assert_eq!(statistics_actions, 3);
        assert!(footer.contains("[N] Nodes  [S] Statistics  [P] Contacts  [0] Debug"));
        assert!(footer.ends_with("[?] Help  [q] Quit"));
        assert_eq!(buffer[(buffer.area.right() - 4, buffer.area.bottom() - 1)].fg, Color::Gray);
        assert!(overview.lines().rev().nth(1).unwrap().starts_with("Statistics status"));
        let eth_rows: Vec<_> = overview.lines().filter(|line| line.starts_with("│ETH ")).collect();
        assert_eq!(eth_rows.len(), 1);
        let eth_row = eth_rows[0];
        assert_eq!(eth_row.trim_matches('│').split_whitespace().collect::<Vec<_>>(), ["ETH", "3.5", "$2,000.00", "(+25.00%)", "$7,000.00", "(+$1,400.00)"]);
        assert!(!eth_row.contains("Ethereum") && !eth_row.contains("Base"));

        let mut wide = Terminal::new(TestBackend::new(132, 28)).unwrap();
        wide.draw(|frame| render(frame, &mut app)).unwrap();
        let split = buffer_text(wide.backend().buffer());

        assert!(split.contains("Locked / frozen") && split.contains("$900.00") && split.contains("$6,000.00"));
        assert!(split.contains("Portfolio · All wallets") && split.contains("88.6%") && split.contains("41.8%") && split.contains("Staked") && split.contains("$1,000.00"));
        assert!(split.contains("[w/W] Wallet") && !split.contains("[a] Analytics"));
        assert!(split.lines().any(|line| line.contains("Portfolio · All wallets") && line.contains("[a] Expand")));
        app.handle_input(Command::Character('w').into());
        wide.draw(|frame| render(frame, &mut app)).unwrap();
        let filtered = buffer_text(wide.backend().buffer());
        assert!(filtered.contains("Total $7,900.00") && filtered.contains("Portfolio · Main Wallet") && filtered.contains("$3,300.00"), "{filtered}");
        app.handle_input(Command::Character('w').into());
        assert_eq!(app.statistics.analytics_wallet.as_ref(), Some(&second.id));
        app.handle_input(Command::Character('w').into());
        assert!(app.statistics.analytics_wallet.is_none());
        for expected in [Some(&second.id), Some(&first.id), None] {
            app.handle_input(Input::new(Command::Character('W'), Modifiers::SHIFT));
            assert_eq!(app.statistics.analytics_wallet.as_ref(), expected);
        }
        app.handle_input(Command::Character('a').into());
        let mut expanded = Terminal::new(TestBackend::new(80, 32)).unwrap();
        expanded.draw(|frame| render(frame, &mut app)).unwrap();
        let full = buffer_text(expanded.backend().buffer());
        assert!(full.contains("[a] Back") && !full.contains("Statistics Actions"));
        let section_rows: Vec<_> = full.lines().map(|line| line.trim_matches('│').trim()).collect();
        for title in ["Asset allocation", "Balances", "Wallet shares"] {
            let index = section_rows.iter().position(|line| line.starts_with(title)).unwrap();
            assert!(section_rows[index - 1].is_empty() && section_rows[index + 1].is_empty());
        }
        app.handle_input(Command::Character('V').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let masked = buffer_text(terminal.backend().buffer());
        assert!(masked.contains("[a] Back"));
        assert!(masked.contains("Balances hidden") && !masked.contains("88.6%") && !masked.contains("$7,900"));
        app.handle_input(Command::Character('V').into());
        app.handle_input(Command::Character('a').into());
        app.handle_input(Command::NextField.into());
        wide.draw(|frame| render(frame, &mut app)).unwrap();
        let performance = buffer_text(wide.backend().buffer());

        assert!(
            performance.contains("Largest gains")
                && performance.contains("Largest losses")
                && performance.contains("None")
                && performance.contains("+$180.00")
                && performance.lines().any(|line| line.contains("Return") && line.contains("+25.00%"))
        );
        let xmr_quote = |change| Price::new(300.0, change, primitives::DateTime::now(), primitives::PriceProvider::Coingecko);
        app.statistics.group.update_price(Chain::Monero.as_asset_id(), xmr_quote(-10.0));
        wide.draw(|frame| render(frame, &mut app)).unwrap();
        let movers = buffer_text(wide.backend().buffer());
        assert!(movers.contains("Wallet PnL · 24h · 2/2") && movers.contains("+$566.66 +20.73%") && movers.contains("+$733.33 +18.97%"), "{movers}");
        app.handle_input(Command::Character('w').into());
        wide.draw(|frame| render(frame, &mut app)).unwrap();
        let wallet_performance = buffer_text(wide.backend().buffer());
        assert!(wallet_performance.contains("Wallet PnL · 24h · 1/1") && wallet_performance.contains("+$566.66") && !wallet_performance.contains("+$733.33"));
        app.handle_input(Command::Character('w').into());
        app.handle_input(Command::Character('w').into());

        let (gains, losses) = movers.split_once("Largest losses").unwrap();
        assert!(gains.split_once("Largest gains").unwrap().1.contains("+$1,400.00"));
        assert!(losses.lines().any(|line| line.contains("XMR") && line.contains("-$100.00")));
        assert!(movers.contains("Best   ETH") && movers.contains("Worst  XMR"));
        app.statistics.group.update_price(Chain::Monero.as_asset_id(), xmr_quote(0.0));
        wide.draw(|frame| render(frame, &mut app)).unwrap();
        let flat = buffer_text(wide.backend().buffer());
        assert!(!flat.split_once("Largest gains").unwrap().1.lines().filter_map(|line| line.split_once("││")).any(|(_, panel)| panel.contains("XMR")));
        app.statistics.group.update_price(Chain::Monero.as_asset_id(), xmr_quote(25.0));
        app.handle_input(Command::NextField.into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(!overview.contains("Hyperliquid DeFi"));
        assert!(overview.contains("[t/T] Range"));
        app.handle_input(Command::Character('t').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let pending = buffer_text(terminal.backend().buffer());
        app.handle_input(Command::NextField.into());
        wide.draw(|frame| render(frame, &mut app)).unwrap();
        let unavailable = buffer_text(wide.backend().buffer());
        assert!(unavailable.contains("Market changes unavailable") && unavailable.lines().any(|line| line.contains("Main Wallet") && line.trim_end_matches('│').trim_end().ends_with('—')));
        app.handle_input(Command::NextField.into());
        assert!(pending.contains("7d PnL —") && !pending.contains("+25.00%"));
        let (target, _) = app.statistics.range_click_targets.iter().find(|(_, r)| *r == PnlRange::Month).unwrap();
        let click_range = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: target.x + 1,
            row: target.y,
            modifiers: crossterm::event::KeyModifiers::NONE,
        };
        handle_mouse(&mut app, click_range);
        assert_eq!(app.statistics.history.range, PnlRange::Month);
        app.handle_background(wallet_session::app::BackgroundEvent::StatisticsLoaded {
            refresh_id: 1,
            update: wallet_session::statistics::StatisticsUpdate::History(wallet_session::statistics::Snapshot {
                markets: Default::default(),
                range: PnlRange::Month,
                cutoff: 1,
                currency: DisplayCurrency::Usd,
                fiat: vec![],
                prices: [("coingecko:ethereum".into(), 1000.0), ("coingecko:monero".into(), 150.0)].into(),
            }),
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let monthly = buffer_text(terminal.backend().buffer());
        assert!(monthly.contains("30d PnL +$3,950.00 +100.00%"), "{monthly}");
        assert_eq!(terminal.backend().buffer()[(click_range.column, click_range.row)].fg, Color::Yellow);
        app.handle_input(Command::Submit.into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let monthly_detail = buffer_text(terminal.backend().buffer());
        assert!(monthly_detail.contains("Value: $7,000.00 (+$3,500.00)") && monthly_detail.contains("Price: $2,000.00 (+100.00%)"));
        app.handle_input(Command::Character('T').into());
        app.handle_input(Command::Back.into());
        assert_eq!(app.statistics.history.range, PnlRange::Week);
        app.handle_input(Command::Character('T').into());
        app.handle_input(Command::Character('V').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let masked = buffer_text(terminal.backend().buffer());
        assert!(masked.contains("Total ****  24h PnL ****") && masked.contains("$2,000.00"));
        assert!(!masked.contains("$7,000.00") && !masked.contains("$1,400.00") && !masked.contains("3.5 "));
        app.handle_input(Command::Character('V').into());
        app.display_currency = DisplayCurrency::Asset {
            id: Chain::Ethereum.as_asset_id(),
            symbol: "ETH".into(),
        };
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let relative = buffer_text(terminal.backend().buffer());
        assert!(relative.contains("Total 3.95 ETH  24h PnL 0 ETH +0.00%"), "{relative}");
        assert!(relative.lines().any(|line| line.starts_with("│ETH ") && line.contains("(+0.00%)") && line.contains("(0 ETH)")));
        app.display_currency = DisplayCurrency::Eur;
        app.fiat_rates.push(FiatQuote {
            symbol: primitives::Currency::EUR,
            rate: 0.8,
            date: "2025-12-08".into(),
            previous: Some(("2025-12-05".into(), 1.0)),
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let euros = buffer_text(terminal.backend().buffer());
        assert!(!euros.contains("ECB FX"));
        assert!(euros.lines().any(|line| line.contains("24h PnL") && line.contains("+0.00%")));
        app.statistics.history.select(PnlRange::Month);
        app.statistics.history.loaded(wallet_session::statistics::Snapshot {
            markets: Default::default(),
            range: PnlRange::Month,
            cutoff: 1,
            currency: DisplayCurrency::Eur,
            fiat: vec![FiatQuote {
                symbol: primitives::Currency::EUR,
                rate: 1.0,
                date: "2025-11-07".into(),
                previous: None,
            }],
            prices: [("coingecko:ethereum".into(), 1000.0), ("coingecko:monero".into(), 150.0)].into(),
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let monthly_euros = buffer_text(terminal.backend().buffer());
        assert!(!monthly_euros.contains("ECB FX"));
        app.statistics.open_asset(id.clone());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let euro_detail = buffer_text(terminal.backend().buffer());
        assert!(euro_detail.contains("ETH (Ethereum)") && !euro_detail.contains("ECB FX"));
        app.handle_input(Command::Back.into());
        // The positions doubled in USD while each dollar now buys 20% fewer euros.
        assert!(monthly_euros.lines().any(|line| line.contains("30d PnL") && line.contains("+60.00%")), "{monthly_euros}");
        app.statistics.history.select(PnlRange::Day);
        app.display_currency = DisplayCurrency::Usd;
        let mut narrow = Terminal::new(TestBackend::new(65, 32)).unwrap();
        app.set_status("Statistics status", false);
        narrow.draw(|frame| render(frame, &mut app)).unwrap();
        let stacked = buffer_text(narrow.backend().buffer());
        assert!(stacked.lines().rev().nth(1).unwrap().starts_with("Statistics status"));
        let footer = stacked.lines().last().unwrap();
        assert!(footer.contains(&page_shortcuts(&app).replace("  ", " ")) && footer.ends_with("[?] Help [q] Quit"));
        assert!(stacked.contains("[s/S] Sort  [d] Direction"));
        assert!(stacked.lines().any(|line| line.starts_with("┌Statistics Summary")));
        assert!(stacked.lines().any(|line| line.starts_with(&format!("│{tracking}"))));
        app.handle_input(Input::new(Command::Character('S'), Modifiers::SHIFT));
        app.handle_input(Input::from(Command::Character('d')));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let sorted = buffer_text(buffer);
        let (row, line) = sorted.lines().enumerate().find(|(_, line)| line.contains("Sort  :")).unwrap();
        assert!(line.contains("[PnL] ↑"));
        let (prefix, _) = line.split_once("[PnL]").unwrap();
        assert_eq!(buffer[(prefix.chars().count() as u16, row as u16)].fg, Color::Yellow);
        app.handle_input(Input::from(Command::Character('d')));
        app.handle_input(Input::from(Command::Character('s')));
        assert_eq!(app.statistics.sorting(), (SortMetric::Value, false));
        app.handle_background(wallet_session::app::BackgroundEvent::StatisticsLoaded {
            refresh_id: 1,
            update: wallet_session::statistics::StatisticsUpdate::Hypercore(wallet_session::network::HypercoreBalances {
                paths: Default::default(),
                tokens: vec![wallet_session::network::HypercoreTokenBalance {
                    index: 0,
                    symbol: "USDC".into(),
                    price: Some((1.0, Some(1.0))),
                    spot: Some(Decimal::zero()),
                    earn: Some(Decimal::zero()),
                }],
                spot_error: None,
                earn_error: None,
                price_error: None,
            }),
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(!buffer_text(terminal.backend().buffer()).contains("Hyperliquid DeFi"));
        app.handle_background(wallet_session::app::BackgroundEvent::StatisticsLoaded {
            refresh_id: 1,
            update: wallet_session::statistics::StatisticsUpdate::Hypercore(wallet_session::network::HypercoreBalances {
                paths: Default::default(),
                tokens: vec![wallet_session::network::HypercoreTokenBalance {
                    index: 0,
                    symbol: "USDC".into(),
                    price: Some((1.0, Some(0.75))),
                    spot: Some(Decimal::from(20)),
                    earn: Some(Decimal::from(5)),
                }],
                spot_error: None,
                earn_error: None,
                price_error: None,
            }),
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let with_defi = buffer_text(terminal.backend().buffer());
        assert!(with_defi.contains("Total $7,925.00  24h PnL +$1,586.25 +25.02%"));
        let token_group = with_defi.lines().position(|line| line.contains("Contract Tokens")).unwrap();
        let defi_group = with_defi.lines().position(|line| line.contains("Hyperliquid DeFi") && line.contains("$25.00")).unwrap();
        assert!(token_group < defi_group);
        let mut defi_lines = with_defi.lines().skip(defi_group + 1);
        let columns = defi_lines.next().unwrap();
        assert!(columns.contains("Balance") && columns.contains("Price") && columns.contains("USD Balance"));
        let usdc = defi_lines.next().unwrap();
        assert_eq!(usdc.trim_matches('│').split_whitespace().collect::<Vec<_>>(), ["USDC", "25", "$1.00", "(+33.33%)", "$25.00", "(+$6.25)"]);
        app.statistics.selected = app.statistics.rows(&app.display_rate()).len() - 1;
        app.handle_input(Input::from(Command::Down));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert_eq!(terminal.backend().buffer()[(1, defi_group as u16 + 2)].bg, Color::DarkGray);
        check_statistics_filter(&mut app, &mut terminal);
        let xmr_row = overview.lines().find(|line| line.starts_with("│XMR ")).unwrap();
        assert!(xmr_row.contains("$900.00") && xmr_row.contains("$300.00") && xmr_row.contains("(+$180.00)") && xmr_row.contains("(+25.00%)"));
        let native_header = overview.lines().position(|line| line.contains("Native Assets")).unwrap();
        let token_header = overview.lines().position(|line| line.contains("Contract Tokens")).unwrap();
        let token_row = overview.lines().position(|line| line.starts_with("│TEST ")).unwrap();
        assert!(native_header < token_header && token_header < token_row);
        assert!(!overview.contains("Staked"));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let ethereum_row = buffer_text(terminal.backend().buffer()).lines().position(|line| line.starts_with("│ETH ")).unwrap();
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: ethereum_row as u16,
            modifiers: crossterm::event::KeyModifiers::NONE,
        };
        handle_mouse(&mut app, click);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let detail = buffer_text(terminal.backend().buffer());
        let detail_lines: Vec<_> = detail.lines().collect();
        assert!(
            detail_lines
                .windows(2)
                .any(|rows| rows[0].starts_with("┌Statistics Actions") && rows[1].starts_with("│[r] Refresh  [c] Currency") && rows[1].ends_with('│')),
            "{detail}"
        );
        let expected = ["┌ETH (Ethereum)", "│Total: 3.500000000000000001", "Price: $2,000.00 (+25.00%)", "Value: $7,000.00 (+$1,400.00)", tracking.as_str(), "┌Wallets"];
        let positions: Vec<_> = expected
            .iter()
            .map(|text| detail_lines.iter().position(|line| line.contains(text)).unwrap_or_else(|| panic!("missing {text} in {detail}")))
            .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(!detail.contains("Staked"));
        let first_eth_row = detail.lines().position(|line| line.contains(&first.name) && line.contains("ETH 1.500000000000000001") && line.contains("$3,000.00")).unwrap();
        let second_eth_row = detail.lines().position(|line| line.contains(&second.name) && line.contains("ETH 2.000000000000000000") && line.contains("$4,000.00")).unwrap();
        assert!(second_eth_row < first_eth_row);
        assert!(!detail.contains("[s] Send"));
        assert_eq!(app.portfolio.active_wallet.as_ref().unwrap().id, active_wallet_id);
        app.handle_input(Input::new(Command::Back, Modifiers::NONE));
        assert!(app.statistics.detail.is_none());
        app.handle_input(Input::from(Command::Down));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let xmr_row = buffer_text(terminal.backend().buffer()).lines().position(|line| line.starts_with("│XMR ")).unwrap();
        handle_mouse(&mut app, MouseEvent { row: xmr_row as u16, ..click });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let monero = buffer_text(terminal.backend().buffer());
        assert!(monero.contains("XMR (Monero)"));
        assert!(monero.contains("Total: 3.000000000000"));
        let first_xmr_row = monero.lines().position(|line| line.contains(&first.name) && line.contains("XMR 1.000000000000") && line.contains("$300.00")).unwrap();
        let second_xmr_row = monero.lines().position(|line| line.contains(&second.name) && line.contains("XMR 2.000000000000") && line.contains("$600.00")).unwrap();
        assert!(second_xmr_row < first_xmr_row);
        app.handle_input(Input::from(Command::Back));
        app.handle_input(Input::from(Command::Up));
        let mut disabled = app.store.monero_wallet(&second.id).unwrap();
        disabled.disabled = true;
        app.store.save_monero_wallet(&second.id, disabled).unwrap();
        app.handle_input(Input::from(Command::Back));
        app.handle_input(Input::from(Command::Character('S')));
        let monero = app.statistics.asset(&Chain::Monero.as_asset_id()).unwrap();
        assert_eq!(monero.usd, Some(300.0));
        assert_eq!(app.statistics.wallet_rows(&Chain::Monero.as_asset_id(), &app.portfolio.wallets).len(), 1);
        app.handle_background(wallet_session::app::BackgroundEvent::StatisticsLoaded {
            refresh_id: 1,
            update: wallet_session::statistics::StatisticsUpdate::Account {
                key: (Chain::Ethereum, first.account(Chain::Ethereum).unwrap().address.to_ascii_lowercase()),
                balances: Box::new(wallet_session::network::StatisticsAccountBalances {
                    coin: Err(wallet_session::debug_log::client_error_reason(&gem_client::ClientError::Response {
                        status: 429,
                        message: "https://example.invalid/?key=example-key".into(),
                        body: Vec::new(),
                    })),
                    staking: Ok(None),
                    tokens: Ok(Vec::new()),
                }),
            },
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let after_error = buffer_text(terminal.backend().buffer());
        assert!(after_error.contains(&tracking));
        assert!(!after_error.contains("XMR reflects locally scanned blocks"));
        app.handle_input(Input::from(Command::Character('0')));
        assert_eq!(app.tab, Tab::Debug);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let logs = buffer_text(terminal.backend().buffer());
        assert!(logs.contains("Statistics refresh started"));
        assert!(logs.contains("ethereum native balance · HTTP 429"));
        assert!(!logs.contains("example-key"));

        app.handle_input(Input::from(Command::Character('e')));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let logs = buffer_text(terminal.backend().buffer());
        assert!(logs.contains("HTTP 429"));
        assert!(!logs.contains("Statistics refresh started"));

        app.handle_input(Input::from(Command::Character('i')));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let logs = buffer_text(terminal.backend().buffer());
        assert!(logs.lines().any(|line| line.starts_with("┌Debug Actions") && line.ends_with('┐')));
        assert!(logs.lines().any(|line| line.starts_with("│[↑/↓ or wheel] Scroll  [←/→] Pan  [a] All  [i] Info  [e] Errors") && line.ends_with('│')));
        assert!(logs.contains("Statistics refresh started"));
        assert!(!logs.contains("HTTP 429"));

        for index in 0..20 {
            app.debug_log.record(LogLevel::Info, format!("Scroll test entry {index:02}"));
        }
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("Scroll test entry 19"));
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 2,
            row: 10,
            modifiers: crossterm::event::KeyModifiers::NONE,
        };
        handle_mouse(&mut app, wheel);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let scrolled = buffer_text(terminal.backend().buffer());
        assert!(!scrolled.contains("Scroll test entry 19"));
        assert!(scrolled.contains("Scroll test entry 18"));
        handle_mouse(&mut app, MouseEvent { kind: MouseEventKind::ScrollUp, ..wheel });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("Scroll test entry 19"));

        let half = usize::from(app.debug_log.list_area.height / 2);
        app.handle_input(Input::new(Command::Character('d'), Modifiers::CONTROL));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert_eq!((app.debug_log.selected, app.debug_log.offset), (half, half));
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert_eq!((app.debug_log.selected, app.debug_log.offset), (0, 0));
        let row = app.debug_log.list_area.y + 1;
        handle_mouse(
            &mut app,
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                row,
                ..wheel
            },
        );
        assert_eq!(app.debug_log.detail.as_ref().map(|detail| detail.message.as_str()), Some("Scroll test entry 18"));
        app.handle_input(Input::from(Command::Back));
        assert!(app.debug_log.detail.is_none());
        assert_eq!(app.tab, Tab::Debug);

        let refresh_count = |app: &App| app.debug_log.entries().filter(|entry| entry.message == "Statistics refresh started").count();
        app.handle_input(Input::from(Command::Character('S')));
        assert_eq!(app.tab, Tab::Statistics);
        assert_eq!(refresh_count(&app), 1);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("$7,000.00"));
        app.handle_input(Input::from(Command::Character('r')));
        assert_eq!(refresh_count(&app), 2);

        app.handle_input(Input::from(Command::Character('L')));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(!buffer_text(terminal.backend().buffer()).contains("$7,000.00"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn message_editor_follows_multiline_input() {
        let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();
        let message = format!("{}\nfinal line", "long draft ".repeat(35));
        terminal.draw(|frame| message_input(frame, frame.area(), "Message", &message, true)).unwrap();
        let screen = buffer_text(terminal.backend().buffer());
        assert!(screen.contains("final line▏") && screen.contains("Last 4 of"));
    }

    #[tokio::test]
    async fn test_render_all_tabs_with_test_backend() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_ui_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let words = wallet_service.generate_mnemonic(12).unwrap();
        let wallet = wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("passphrase123".to_string())))
            .unwrap();
        wallet_service.create_sibling_wallet(&wallet, &wallet_service.next_sibling_name(&wallet)).unwrap();
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);

        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        for tab in [Tab::Wallets, Tab::Portfolio, Tab::Nodes, Tab::Statistics, Tab::Contacts, Tab::Debug] {
            app.tab = tab;
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
        }
        app.tab = Tab::Portfolio;
        for screen in [
            PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 0 },
            PortfolioScreen::Send {
                asset_id: Chain::Ethereum.as_asset_id(),
                symbol: "ETH".to_string(),
                return_chain_index: 0,
            },
        ] {
            app.portfolio_screen = screen;
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
        }
        app.modal = Some(Modal::Help);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        app.modal = None;
        app.tab = Tab::Wallets;
        app.portfolio.wallets.extend(
            [
                (WalletId::Single(Chain::Solana, "sol-phrase-wallet".into()), "Imported SOL"),
                (WalletId::PrivateKey(Chain::Bitcoin, "btc-key-wallet".into()), "Imported BTC"),
                (WalletId::PrivateKey(Chain::Ton, "ton-key-wallet".into()), "Imported TON"),
                (WalletId::View(Chain::Ethereum, "address-wallet".into()), "Watched address"),
            ]
            .map(|(id, name)| primitives::Wallet {
                wallet_type: id.wallet_type(),
                id,
                name: name.into(),
                ..primitives::Wallet::mock_with_accounts(Vec::new())
            }),
        );
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let wallets_text = buffer_text(terminal.backend().buffer());
        let wallets_actions = wallets_text.lines().position(|line| line.starts_with("│[e] Export")).unwrap();
        assert_eq!(terminal.backend().buffer()[(1, wallets_actions as u16)].fg, ACCENT);
        let active_name = app.portfolio.active_wallet.as_ref().unwrap().name.clone();
        assert!(wallets_text.contains(&format!("{active_name} *")));
        assert!(wallets_text.contains("Test-1"));
        assert!(wallets_text.contains("Test (account 1)"));
        assert!(wallets_text.contains("Derived From"));
        assert!(wallets_text.lines().any(|row| row.contains("Seed Phrase") && row.contains("Test") && row.contains("Multichain")));
        assert!(wallets_text.lines().any(|row| row.contains("Seed Phrase") && row.contains("Imported SOL") && row.contains("Singlechain")));
        assert!(wallets_text.lines().any(|row| row.contains("Bitcoin Private Key") && row.contains("Imported BTC") && row.contains("Singlechain")));
        assert!(wallets_text.lines().any(|row| row.contains("TON Private Key") && row.contains("Imported TON")));
        assert!(wallets_text.lines().any(|row| row.contains("Address") && row.contains("Watched address") && row.contains("Singlechain")));
        assert!(wallets_text.contains("[a] Add Wallet  [d] Delete"));
        assert!(wallets_text.contains("[K] Move Up"));
        assert!(wallets_text.contains("[g] Groups  [m] Move to group"));
        assert!(wallets_text.contains("[e] Export") && !wallets_text.contains("[x] Actions"));
        app.handle_input(Input::from(Command::Character('x')));
        assert!(app.modal.is_none());
        let original = app.wallets_selected;
        let labels = ["Export Seed Phrase", "Export Private Key", "Sign Message", "Verify Message"];
        for (index, first) in [(original, 0), (app.portfolio.wallets.len() - 2, 1), (app.portfolio.wallets.len() - 1, 3)] {
            app.wallets_selected = index;
            app.handle_input(Input::from(Command::Character('e')));
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let menu = buffer_text(terminal.backend().buffer());
            assert!(menu.contains(&format!("Export Wallet · {}", app.portfolio.wallets[index].name)));
            assert!(labels[..first].iter().all(|label| !menu.contains(label)));
            let positions = labels[first..].iter().map(|label| menu.find(label).unwrap()).collect::<Vec<_>>();
            assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
            if first < 2 {
                app.handle_input(Command::Submit.into());
                terminal.draw(|frame| render(frame, &mut app)).unwrap();
                let buffer = terminal.backend().buffer();
                let prompt = buffer_text(buffer);
                let rows: Vec<_> = prompt.lines().collect();
                let field = rows.iter().position(|line| line.contains("Lock Password:")).unwrap();
                assert!(rows[field - 1].contains("Re-enter the lock password"));
                let column = rows[field].split_once("Lock Password:").unwrap().0.chars().count();
                assert!(rows[field - 2].chars().skip(column).take_while(|ch| *ch != '│').all(|ch| ch == ' '));
                assert_eq!(buffer[(column as u16, field as u16)].fg, ACCENT);
                let check_detail = |text: &str, color| {
                    let row = rows.iter().position(|line| line.contains(text)).unwrap();
                    assert_eq!(buffer[((column + "Wallet  : ".len()) as u16, row as u16)].fg, color);
                };
                check_detail(&format!("Wallet  : {}", app.portfolio.wallets[index].name), WARN);
                if first == 1 {
                    check_detail("Chain   : TON (ton)", WARN);
                    check_detail("Address : ton-key-wallet", SUCCESS);
                }
            }
            app.handle_input(Input::from(Command::Back));
        }
        app.wallets_selected = original;

        app.handle_input(Input::from(Command::Character('a')));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let onboarding_text = buffer_text(terminal.backend().buffer());
        let import_row = onboarding_text.find("Import Singlechain Private Key").unwrap();
        let create_row = onboarding_text.find("Create Wallet").unwrap();
        let derive_row = onboarding_text.find("Derive from Test").unwrap();
        let phrase_row = onboarding_text.find("Import Recovery Phrase").unwrap();
        assert!(create_row < phrase_row && phrase_row < import_row && import_row < derive_row);
        app.handle_input(Input::from(Command::Back));

        app.handle_input(Input::from(Command::Character('L')));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let unlock_text = buffer_text(terminal.backend().buffer());
        let title = unlock_text.lines().find_map(|line| line.split_once("┌ Unlock Wallet ")).unwrap().1;
        assert!(title.starts_with(&format!("{}┐", "─".repeat(23))));
        #[cfg(any(target_os = "linux", windows))]
        {
            assert!(unlock_text.contains("[ ] Remember me for 24 hours"));
            app.handle_input(Input::from(Command::NextField));
            app.handle_input(Input::from(Command::Character(' ')));
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            assert!(buffer_text(terminal.backend().buffer()).contains("[x] Remember me for 24 hours"));
            app.handle_input(Input::from(Command::Character(' ')));
            app.handle_input(Input::from(Command::Up));
            app.handle_input(Input::from(Command::Character(' ')));
            assert!(matches!(&app.modal, Some(Modal::Unlock { remember: false, passphrase, .. }) if passphrase.as_str() == " "));
            app.handle_input(Input::from(Command::Erase));
        }
        assert!(unlock_text.contains("[Ctrl+R] Reset Data"));

        app.handle_input(Input::from(Command::Submit));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("lock password cannot be empty"));
        app.handle_input(Input::new(Command::Character('r'), Modifiers::CONTROL));
        assert!(matches!(app.modal, Some(Modal::ConfirmResetApp { .. })));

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
        let wallet = wallet_service.enable_chain(&wallet, Chain::Optimism).unwrap();
        let wallet = wallet_service.enable_chain(&wallet, Chain::Base).unwrap();

        let eth_bal = primitives::AssetBalance::new_balance(
            Chain::Ethereum.as_asset_id(),
            primitives::Balance {
                staked: 250_000_000_000_000_000u128.into(),
                ..primitives::Balance::coin_balance(1_000_000_000_000_000_000u128.into())
            },
        );
        let arb_bal = primitives::AssetBalance::new(Chain::Arbitrum.as_asset_id(), 500_000_123_456_789_012u128.into());
        store.save_balances(&wallet.id, vec![eth_bal, arb_bal]).unwrap();

        let mut prices = std::collections::HashMap::new();
        prices.insert(Chain::Ethereum.as_asset_id().to_string(), Price::new(2000.0, 5.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(Chain::Arbitrum.as_asset_id().to_string(), Price::new(2000.0, 5.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        store.save_prices(prices).unwrap();

        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);
        app.portfolio_selected = app.portfolio_groups().iter().position(|group| group.symbol == "ETH").unwrap();

        let backend = TestBackend::new(140, 32);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();

        let buffer = terminal.backend().buffer();
        let portfolio_text: String = (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(portfolio_text.contains("4 chains"), "expected combined ETH chains count in:\n{portfolio_text}");
        assert!(portfolio_text.contains("Staked: 0.25"), "expected staked ETH balance in:\n{portfolio_text}");
        assert!(portfolio_text.contains("$3,500.00"), "expected combined $3,500.00 ETH balance including staked ETH in:\n{portfolio_text}");
        let staked_row = portfolio_text.lines().position(|line| line.contains("Staked: 0.25")).unwrap();
        let staked_column = portfolio_text.lines().nth(staked_row).unwrap().find("Staked: 0.25").unwrap();
        assert_eq!(buffer[(staked_column as u16, staked_row as u16)].fg, Color::LightBlue);

        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "ETH".to_string(), chain_index: 1 };
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let receive_text: String = (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(receive_text.contains("Receive ETH on Arbitrum"));
        // Left chain list remains trimmed to 4 decimals while right balance pane shows full unit precision
        assert!(receive_text.contains("Arbitrum  0.5 ETH"));
        assert!(receive_text.contains("0.500000123456789012 ETH | $1,000.00"));
        assert!(!receive_text.contains("[H]"));
        assert!(receive_text.contains("[t] History"));
        app.handle_input(Command::Character('t').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        assert!(buffer_text(buffer).contains("No transactions loaded"));
        assert_eq!(buffer[(14, 4)].symbol(), "╭");
        assert!(buffer[(0, 3)].modifier.contains(Modifier::DIM));
        assert!(!buffer[(70, 16)].modifier.contains(Modifier::DIM));
        app.handle_input(Command::Character('a').into());
        app.handle_paste("0x1234");
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("Hash: 0x1234"));
        app.handle_input(Command::Submit.into());
        let request_id = |app: &App| {
            let Some(Modal::History(history)) = &app.modal else { panic!("history closed") };
            let wallet_session::app::HistoryMode::Loading(task) = &history.mode else { panic!("no request") };
            task.id()
        };
        let canceled = request_id(&app);
        app.handle_input(Command::Back.into());
        app.handle_input(Command::Character('t').into());
        app.handle_input(Command::Character('f').into());
        let current = request_id(&app);
        let mut row = primitives::Transaction::mock();
        row.id.chain = Chain::Arbitrum;
        row.asset_id.chain = Chain::Arbitrum;
        app.handle_background(wallet_session::app::BackgroundEvent::HistoryFound(
            canceled,
            Ok(wallet_session::network::HistoryFetch {
                rows: vec![row.clone()],
                ..Default::default()
            }),
        ));
        assert_eq!(request_id(&app), current);
        app.handle_background(wallet_session::app::BackgroundEvent::HistoryFound(
            current,
            Ok(wallet_session::network::HistoryFetch {
                rows: vec![row.clone(), row.clone()],
                skipped: 1,
                archive_denied: 1,
            }),
        ));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let history = buffer_text(terminal.backend().buffer());
        assert!(history.contains("Date (UTC)") && history.contains("Status") && history.contains("Hash: 0x1234567890abcdef"));
        let mut compact = Terminal::new(TestBackend::new(60, 18)).unwrap();
        compact.draw(|frame| render(frame, &mut app)).unwrap();
        let screen = buffer_text(compact.backend().buffer());
        assert!(screen.contains("Hash: 0x1234567890abcdef") && screen.contains("[Esc] Close"));
        assert!(history.contains("1 of 1") && history.contains("1 unavailable") && history.contains("archive access") && history.contains("0x1234567890abcdef"));
        let status_color = |buffer: &ratatui::buffer::Buffer, message: &str| {
            let text = buffer_text(buffer);
            let (y, line) = text.lines().enumerate().find(|(_, line)| line.contains(message)).unwrap();
            let x = line.split_once(message).unwrap().0.chars().count();
            buffer[(x as u16, y as u16)].fg
        };
        assert_eq!(status_color(terminal.backend().buffer(), "2 Matched"), WARN);
        app.handle_input(Command::Character('f').into());
        app.handle_background(wallet_session::app::BackgroundEvent::HistoryFound(
            request_id(&app),
            Ok(wallet_session::network::HistoryFetch { rows: vec![row], ..Default::default() }),
        ));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert_eq!(status_color(terminal.backend().buffer(), "1 Matched"), SUCCESS);
        assert!(!buffer_text(terminal.backend().buffer()).contains("unavailable"));
        app.handle_input(Command::Character('f').into());
        app.handle_background(wallet_session::app::BackgroundEvent::HistoryFound(request_id(&app), Err("Lookup failed".into())));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert_eq!(status_color(terminal.backend().buffer(), "Lookup failed"), DANGER);
        app.handle_input(Command::Back.into());
        app.handle_input(Command::Character('t').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let reopened = buffer_text(terminal.backend().buffer());
        assert!(reopened.contains("0x1234567890abcdef") && !reopened.contains("Loading transactions"));
        app.handle_input(Command::Back.into());

        let holding = app.receive_selected_holding().unwrap();
        let mut balance = app.portfolio.holding_balance(&holding.asset, &holding.address).unwrap().clone();
        balance.balance.staked = 250_000_000_000_000_000u128.into();
        let breakdown = receive_breakdown(&balance, &holding.asset, app.portfolio.prices.get(&holding.asset.id.to_string()), &app.display_rate(), false, 90);
        assert_eq!(breakdown.len(), 2);
        assert_eq!(breakdown[1].to_string(), "╰─ Staked    : 0.25 ETH | $500.00");
        balance.balance.frozen = 125_000_000_000_000_000u128.into();
        balance.balance.locked = 25_000_000_000_000_000u128.into();
        app.portfolio.account_balances.entry(holding.address.clone()).or_default().insert(holding.asset.id.to_string(), balance);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let full = buffer_text(terminal.backend().buffer());
        for expected in [
            "Arbitrum  0.9 ETH ($1,800.00)",
            "Balance      : 0.900000123456789012 ETH | $1,800.00",
            "├─ Available : 0.500000123456789012 ETH | $1,000.00",
            "├─ Staked    : 0.25 ETH | $500.00",
            "├─ Frozen    : 0.125 ETH | $250.00",
            "╰─ Locked    : 0.025 ETH | $50.00",
        ] {
            assert!(full.contains(expected), "missing {expected}");
        }
        let mut narrow = Terminal::new(TestBackend::new(40, 32)).unwrap();
        narrow.draw(|frame| render(frame, &mut app)).unwrap();
        let compact = buffer_text(narrow.backend().buffer());
        for expected in [
            "0.900000123456789012 ETH",
            "├─ Available :",
            "0.500000123456789012 ETH | $1,000.00",
            "├─ Staked    : 0.25",
            "├─ Frozen    : 0.125",
            "╰─ Locked    : 0.025",
            "Address : ",
        ] {
            assert!(compact.contains(expected), "missing {expected}");
        }
        assert_eq!(app.format_send_balance(&holding.asset), "0.500000123456789012");
        app.handle_input(Command::Character('V').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let masked = buffer_text(terminal.backend().buffer());
        assert!(masked.contains("Arbitrum  **** ETH") && masked.contains("**** ETH | ****"));
        assert!(masked.contains("[V] Show") && masked.contains("Address : "));
        assert!(masked.contains("├─ Available : **** ETH | ****") && masked.contains("├─ Staked    : **** ETH | ****") && masked.contains("├─ Frozen    : **** ETH | ****") && masked.contains("╰─ Locked    : **** ETH | ****"));
        for amount in ["0.9 ETH", "0.900000123456789012", "0.500000123456789012", "0.25", "0.125", "0.025", "$1,800.00"] {
            assert!(!masked.contains(amount), "unmasked {amount}");
        }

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
        assert!(modal_text.contains("[/] Filter  [Space/Enter] Toggle") && !modal_text.contains("[Esc] close"));
        assert!(modal_text.contains(&last_label), "expected scrolled modal to render '{last_label}'");
        assert!(app.scroll.manage_chains > 0);
        let half = usize::from(app.scroll.visible_rows.get() / 2);
        assert!(half > 1);
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        assert!(matches!(app.modal,Some(Modal::ManageChains {selected,..}) if selected == last_index - half));

        app.modal = None;
        app.tab = Tab::Nodes;
        let nodes = chains
            .iter()
            .map(|&chain| wallet_session::network::NodeOverview {
                chain,
                active_url: "https://example.invalid".to_string(),
                available_nodes: Vec::new(),
                active_explorer: String::new(),
                available_explorers: Vec::new(),
            })
            .collect();
        app.handle_background(wallet_session::app::BackgroundEvent::NodesLoaded(nodes));
        app.node_chain_index = app.filtered_nodes().iter().position(|node| *node == last_chain).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();

        let buffer = terminal.backend().buffer();
        let nodes_text: String = (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(nodes_text.contains(&last_label), "expected scrolled Nodes list to render '{last_label}'");
        assert!(app.scroll.node_chains > 0);
        let last = app.node_chain_index;
        let half = usize::from(app.scroll.visible_rows.get() / 2);
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        assert_eq!(app.node_chain_index, last - half);
        app.handle_input(Input::new(Command::Character('d'), Modifiers::CONTROL));
        assert_eq!(app.node_chain_index, last);
        assert!(app.modal.is_none());
        app.handle_input(Command::Character('/').into());
        app.handle_input(Command::Character('a').into());
        app.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        assert!(app.node_filtering && app.node_filter.is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_portfolio_add_chain_is_disabled_for_single_chain_wallets() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_add_chain_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);
        app.onboarding = None;
        app.tab = Tab::Portfolio;
        app.portfolio.assets = vec![Asset::from_chain(Chain::Ethereum)];
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        let account = primitives::Account::mock(Chain::Ethereum, "address");

        for (id, color) in [(primitives::WalletId::Single(Chain::Ethereum, "single".into()), MUTED), (primitives::WalletId::Multicoin("multicoin".into()), ACCENT)] {
            app.portfolio.active_wallet = Some(primitives::Wallet {
                wallet_type: id.wallet_type(),
                id,
                ..primitives::Wallet::mock_with_accounts(vec![account.clone()])
            });
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let buffer = terminal.backend().buffer();
            let text = buffer_text(buffer);
            let (row, column) = text.lines().enumerate().find_map(|(row, line)| line.find("[a] Add Chain").map(|column| (row as u16, column as u16))).unwrap();
            assert_eq!(buffer[(column, row)].fg, color);

            app.handle_input(Input::from(Command::Character('a')));
            if color == MUTED {
                assert!(app.modal.is_none());
                assert!(app.status_message.is_none());
            } else {
                assert!(matches!(app.modal, Some(Modal::Unlock { .. })));
            }
        }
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
        let bonk = Asset::new(
            primitives::AssetId::from_token(Chain::Solana, "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263"),
            "Bonk".to_string(),
            "BONK".to_string(),
            5,
            primitives::AssetType::SPL,
        );
        store.add_asset(&wallet.id, bonk.clone()).unwrap();

        // Set 1 ETH @ $2,100 (+5%) and 1 SOL @ $90 (-10%)
        let eth_bal = primitives::AssetBalance::new(Chain::Ethereum.as_asset_id(), 1_000_000_000_000_000_000u128.into());
        let sol_bal = primitives::AssetBalance::new(Chain::Solana.as_asset_id(), 1_000_000_000u64.into());
        let bonk_bal = primitives::AssetBalance::new(bonk.id.clone(), 100_000u64.into());
        let tron_bal = primitives::AssetBalance::new_balance(
            Chain::Tron.as_asset_id(),
            primitives::Balance {
                staked: 1_000_000u32.into(),
                frozen: 1_000_000u32.into(),
                locked: 2_000_000u32.into(),
                ..primitives::Balance::coin_balance(4_000_000u32.into())
            },
        );
        store.save_balances(&wallet.id, vec![eth_bal, sol_bal, bonk_bal, tron_bal]).unwrap();
        let mut prices = std::collections::HashMap::new();
        prices.insert(Chain::Ethereum.as_asset_id().to_string(), Price::new(2100.0, 5.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(Chain::Solana.as_asset_id().to_string(), Price::new(90.0, -10.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(Chain::Tron.as_asset_id().to_string(), Price::new(0.25, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(bonk.id.to_string(), Price::new(0.00002, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        store.save_prices(prices).unwrap();
        app.reload_active_wallet_data();

        let backend = TestBackend::new(140, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();

        let buffer = terminal.backend().buffer();
        let all_text: String = (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");

        assert!(all_text.contains("[c] Currency"));
        assert!(all_text.contains("[a] Add Chain"));
        assert!(all_text.contains("USD Price"));
        assert!(all_text.contains("USD Balance"));
        assert!(all_text.contains("$2,100"));
        assert!(all_text.contains("Staked: 1"));
        assert!(all_text.contains("Frozen: 1"));
        assert!(all_text.contains("Locked: 2"));
        assert!(all_text.contains("$2.00"));
        for component in ["Staked: 1", "Frozen: 1", "Locked: 2"] {
            let row = all_text.lines().position(|line| line.contains(component)).unwrap();
            let column = all_text.lines().nth(row).unwrap().find(component).unwrap();
            assert_eq!(buffer[(column as u16, row as u16)].fg, Color::Blue);
        }
        assert!(all_text.contains("+5.00%"));
        assert!(all_text.contains("-10.00%"));
        let actions_row = all_text.lines().position(|line| line.contains("Portfolio Actions")).unwrap();
        let summary_row = all_text.lines().position(|line| line.contains("Assets (") && line.contains("Total:")).unwrap();
        let native_table_row = all_text.lines().position(|line| line.contains("Native Assets")).unwrap();
        let contract_table_row = all_text.lines().position(|line| line.contains("Contract Tokens")).unwrap();
        assert!(actions_row < summary_row);
        assert!(summary_row < native_table_row);
        assert!(native_table_row < contract_table_row);
        assert!(all_text.contains("BONK (Bonk)"));

        for (asset, change, color) in [("ETH (Ethereum)", "(+$100.00)", SUCCESS), ("SOL (Solana)", "(-$10.00)", DANGER)] {
            let row = all_text.lines().position(|line| line.contains(asset)).unwrap() as u16;
            let line = all_text.lines().nth(usize::from(row)).unwrap();
            let (prefix, _) = line.split_once(change).unwrap();
            let column = prefix.chars().count() as u16;
            assert_eq!(buffer[(column, row)].fg, color);
        }

        app.handle_input(Command::Character('V').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let masked = buffer_text(terminal.backend().buffer());
        for label in ["Total: ****", "Staked: ****", "Frozen: ****", "Locked: ****", "ETH (Ethereum)", "$2,100"] {
            assert!(masked.contains(label), "{label}");
        }
        assert!(!masked.contains("+$100.00") && !masked.contains("-$10.00"));
        app.handle_input(Command::Character('V').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("Staked: 1"));

        for tab in [Tab::Portfolio, Tab::Statistics] {
            if tab == Tab::Statistics {
                app.handle_input(Input::from(Command::Character('S')));
            }
            assert_eq!(app.tab, tab);
            app.handle_input(Input::from(Command::Character('c')));
            let Some(Modal::DisplayCurrency { choices, .. }) = &app.modal else { panic!("expected picker") };
            let bitcoin = choices.iter().position(|c| matches!(c, DisplayCurrency::Asset { id, .. } if *id == Chain::Bitcoin.as_asset_id())).unwrap();
            assert_eq!(choices[bitcoin + 1], DisplayCurrency::Sat);
            app.handle_input(Input::from(Command::Back));
        }
        app.portfolio
            .prices
            .insert(Chain::Bitcoin.to_string(), Price::new(50000.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        app.select_display_currency(DisplayCurrency::Sat).unwrap();
        assert_eq!(app.display_rate().balance(1.0), "2,000 sat");
        app.handle_input(Input::from(Command::Back));
        assert_eq!(app.tab, Tab::Portfolio);
        app.handle_input(Input::from(Command::Character('h')));
        assert_eq!(app.tab, Tab::Wallets);
        app.handle_input(Input::from(Command::Character('c')));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let picker = buffer_text(terminal.backend().buffer());
        assert!(picker.contains("Fiat") && picker.contains("EUR · Euro") && picker.contains("Tokens"));
        assert!(picker.contains("[/] Search") && !picker.contains("Search currencies"));
        let Some(Modal::DisplayCurrency { selected, .. }) = &app.modal else { panic!("expected picker") };
        let initial = *selected;
        for (key, expected) in [(Command::Character('k'), initial - 1), (Command::Character('j'), initial), (Command::Up, initial - 1), (Command::Down, initial)] {
            app.handle_input(Input::from(key));
            assert!(matches!(&app.modal, Some(Modal::DisplayCurrency { selected, search, searching: false, .. }) if *selected == expected && search.is_empty()));
        }
        app.handle_paste("ignored while browsing");
        app.handle_input(Input::from(Command::Character('/')));
        for character in ['j', 'k'] {
            app.handle_input(Input::from(Command::Character(character)));
        }
        assert!(matches!(&app.modal, Some(Modal::DisplayCurrency { search, searching: true, selected: 0, .. }) if search == "jk"));
        app.handle_input(Input::from(Command::Erase));
        app.handle_input(Input::from(Command::Erase));
        for c in "ethereum".chars() {
            app.handle_input(Input::from(Command::Character(c)));
        }
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let searching = buffer_text(terminal.backend().buffer());
        assert!(searching.contains("Search currencies") && searching.contains("ethereum_"));
        app.handle_input(Input::from(Command::Submit));
        assert!(matches!(&app.modal, Some(Modal::DisplayCurrency { search, searching: false, .. }) if search == "ethereum"));
        let eth = DisplayCurrency::Asset {
            id: Chain::Ethereum.as_asset_id(),
            symbol: "ETH".into(),
        };
        app.handle_input(Input::from(Command::Submit));
        assert_eq!(DisplayCurrency::load(&store), eth);
        app.handle_input(Input::from(Command::Submit));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let converted = buffer_text(terminal.backend().buffer());
        assert!(converted.contains("ETH Balance"));
        assert!(converted.lines().any(|line| line.contains("ETH (Ethereum)") && line.contains("1 ETH")));
        assert_eq!(app.display_rate().balance(1050.0), "0.5 ETH");
        let eth_line = converted.lines().find(|line| line.contains("ETH (Ethereum)")).unwrap();
        assert!(eth_line.contains("(+0.00%)") && eth_line.contains("(0 ETH)"), "{eth_line}");
        assert!(converted.lines().any(|line| line.contains("SOL (Solana)") && line.contains("(-14.29%)")));
        app.display_currency = DisplayCurrency::Sat;
        app.portfolio
            .prices
            .insert(Chain::Bitcoin.to_string(), Price::new(90_000.0, -10.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let sat_text = buffer_text(terminal.backend().buffer());
        assert!(sat_text.lines().any(|line| line.contains("ETH (Ethereum)") && line.contains("(+16.67%)")));
        assert!(sat_text.contains("(+333,333 sat)"));
        app.display_currency = DisplayCurrency::Asset {
            id: Chain::Bitcoin.as_asset_id(),
            symbol: "BTC".into(),
        };
        let btc_address = &wallet.account(Chain::Bitcoin).unwrap().address;
        let btc = AssetBalance::new(Chain::Bitcoin.as_asset_id(), 100_000_000u64.into());
        app.portfolio.account_balances.entry(btc_address.clone()).or_default().insert(Chain::Bitcoin.to_string(), btc);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let btc_text = buffer_text(terminal.backend().buffer());
        let btc_line = btc_text.lines().find(|line| line.contains("BTC (Bitcoin)")).unwrap();
        assert!(btc_line.contains("1 BTC (+0.00%)") && btc_line.contains("1 BTC (0 BTC)"), "{btc_line}");
        app.portfolio.account_balances.get_mut(btc_address).unwrap().remove(&Chain::Bitcoin.to_string());
        app.portfolio.prices.remove(&Chain::Bitcoin.to_string());
        app.fiat_rates_pending = true;
        app.select_display_currency(DisplayCurrency::Jpy).unwrap();
        assert_eq!(app.display_rate().balance(2.0), "-");
        app.handle_background(wallet_session::app::BackgroundEvent::FiatRates(Ok(vec![
            FiatQuote {
                symbol: primitives::Currency::JPY,
                rate: 150.0,
                date: "2025-12-08".into(),
                previous: None,
            },
            FiatQuote {
                symbol: primitives::Currency::IDR,
                rate: 16000.0,
                date: "2025-12-08".into(),
                previous: Some(("2025-12-05".into(), 15_000.0)),
            },
        ])));
        assert_eq!(app.display_rate().convert(2.0), Some(300.0));
        assert!(app.display_rate().pnl(2100.0, 100.0).is_none());
        app.fiat_rates_pending = true;
        app.select_display_currency(DisplayCurrency::Idr).unwrap();
        assert_eq!(app.display_rate().convert(2.0), Some(32000.0));
        assert_eq!(app.display_rate().balance(2.0), "Rp32,000");
        let (gain, change) = app.display_rate().pnl(2100.0, 100.0).unwrap();
        assert_eq!(gain, 3_600_000.0);
        assert!((change - 12.0).abs() < 1e-10);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let rupiah = buffer_text(terminal.backend().buffer());
        assert!(rupiah.contains("24h estimate · ECB FX 2025-12-05 → 2025-12-08"));
        assert!(rupiah.contains("(+Rp3,600,000)") && rupiah.contains("(+12.00%)"));
        app.handle_background(wallet_session::app::BackgroundEvent::FiatRates(Err("offline".into())));
        assert_eq!(app.display_rate().balance(2.0), "Rp32,000");
        assert!(app.display_rate().pnl(2100.0, 100.0).is_none());
        assert_eq!(app.display_rate().balance(0.077225), "Rp1,236");
        assert_eq!(app.display_rate().balance(0.00001), "Rp0.16");
        assert_eq!(app.display_rate().balance(0.00000001), "<Rp0.001");
        assert_eq!(app.display_rate().format_converted(0.1239), "Rp0.123");
        assert_eq!(app.display_rate().format_converted(0.9999), "Rp0.999");
        assert_eq!(app.display_rate().balance(0.0), "Rp0");
        app.select_display_currency(DisplayCurrency::Usd).unwrap();

        app.portfolio_selected = app.portfolio_groups().iter().position(|group| group.symbol == "TRX").unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let selected_buffer = terminal.backend().buffer();
        let selected_text = buffer_text(selected_buffer);
        for component in ["Staked: 1", "Frozen: 1", "Locked: 2"] {
            let row = selected_text.lines().position(|line| line.contains(component)).unwrap();
            let column = selected_text.lines().nth(row).unwrap().find(component).unwrap();
            assert_eq!(selected_buffer[(column as u16, row as u16)].fg, Color::LightBlue);
        }

        let active_wallet = app.portfolio.active_wallet.as_mut().unwrap();
        let mut hypercore = active_wallet.account(Chain::Ethereum).unwrap().clone();
        hypercore.chain = Chain::HyperCore;
        active_wallet.accounts.push(hypercore);
        let hype = Asset::from_chain(Chain::HyperCore);
        let hype_id = hype.id.to_string();
        app.portfolio.balances.insert(hype_id.clone(), AssetBalance::new(hype.id.clone(), num_bigint::BigUint::from(10u32).pow(hype.decimals)));
        app.portfolio.prices.insert(hype_id, Price::new(40.0, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        app.portfolio.assets.push(hype);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(!buffer_text(terminal.backend().buffer()).contains("Hyperliquid DeFi"));
        app.hypercore_balances = Some(wallet_session::network::HypercoreBalances {
            paths: Default::default(),
            tokens: Vec::new(),
            spot_error: None,
            earn_error: None,
            price_error: None,
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(!buffer_text(terminal.backend().buffer()).contains("Hyperliquid DeFi"));
        app.hypercore_balances = Some(wallet_session::network::HypercoreBalances {
            paths: Default::default(),
            tokens: vec![
                wallet_session::network::HypercoreTokenBalance {
                    index: 150,
                    symbol: "HYPE".to_string(),
                    price: Some((50.0, Some(40.0))),
                    spot: Some(Decimal::from(1)),
                    earn: Some(Decimal::zero()),
                },
                wallet_session::network::HypercoreTokenBalance {
                    index: 0,
                    symbol: "USDC".to_string(),
                    price: Some((1.0, Some(1.0))),
                    spot: Some(Decimal::from(25)),
                    earn: Some(Decimal::from(10)),
                },
            ],
            spot_error: None,
            earn_error: None,
            price_error: None,
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let portfolio = buffer_text(terminal.backend().buffer());
        let native_row = portfolio.lines().position(|line| line.contains("Native Assets")).unwrap();
        let token_row = portfolio.lines().position(|line| line.contains("Contract Tokens")).unwrap();
        let defi_row = portfolio.lines().position(|line| line.contains("Hyperliquid DeFi") && line.contains("$35.00")).unwrap();
        assert!(native_row < token_row && token_row < defi_row, "{portfolio}");
        let defi_lines: Vec<_> = portfolio.lines().skip(defi_row + 1).take(2).collect();
        assert!(defi_lines[0].contains("Balance") && defi_lines[0].contains("Price") && defi_lines[0].contains("USD Balance"), "{portfolio}");
        assert!(!portfolio.lines().skip(defi_row).any(|line| line.contains("HYPE")));
        assert_eq!(defi_lines[1].trim_matches('│').split_whitespace().collect::<Vec<_>>(), ["USDC", "35", "$1.00", "(+0.00%)", "$35.00", "($0.00)"]);
        assert!(portfolio.contains("Total: $2,267.00"), "{portfolio}");

        app.portfolio_selected = app.filtered_portfolio_groups().len() - 1;
        app.handle_input(Input::new(Command::Down, Modifiers::NONE));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert_eq!(terminal.backend().buffer()[(1, defi_row as u16 + 2)].bg, Color::DarkGray);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_portfolio_balance_and_usd_truncation_thresholds() {
        let id = Chain::Ethereum.as_asset_id();
        assert_eq!(format_receive_total(None, 18), "-");
        assert_eq!(format_receive_total(Some(&AssetBalance::new(id.clone(), 0u32.into())), 18), "0");
        assert_eq!(format_receive_total(Some(&AssetBalance::new(id.clone(), 99_999_999_999_999u128.into())), 18), "<0.0001");
        assert_eq!(format_receive_total(Some(&AssetBalance::new(id.clone(), 100_000_000_000_000u128.into())), 18), "0.0001");
        assert_eq!(format_receive_total(Some(&AssetBalance::new(id, 1_234_567_890_000_000_000_000u128.into())), 18), "1,234.5678");

        assert_eq!(format_usd_balance(0.0), "$0.00");
        assert_eq!(format_usd_balance(0.0099), "<$0.01");
        assert_eq!(format_usd_balance(0.01), "$0.01");
        assert_eq!(format_usd_balance(1234.567), "$1,234.56");

        let display = DisplayRate {
            currency: DisplayCurrency::Usd,
            units_per_usd: Some(1.0),
            benchmark_change: Some(0.0),
        };
        let rate = &display;
        assert_eq!(format_pnl_span_parts(rate, 0.005, 1.0), ("(+<$0.01 +1.00%)".to_string(), SUCCESS));
        assert_eq!(format_pnl_span_parts(rate, -0.005, -1.0), ("(-<$0.01 -1.00%)".to_string(), DANGER));
        assert_eq!(format_pnl_span_parts(rate, 1234.567, 5.0), ("(+$1,234.56 +5.00%)".to_string(), SUCCESS));
    }

    #[tokio::test]
    async fn test_private_key_import_chain_picker() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_private_key_picker_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);
        let mut terminal = Terminal::new(TestBackend::new(120, 38)).unwrap();

        for code in [Command::Down, Command::Down, Command::Submit, Command::Down, Command::Character('/')] {
            app.handle_input(Input::from(code));
        }
        let original_network = app.onboarding.as_ref().unwrap().key_network;
        app.handle_paste("no matching network");
        app.handle_input(Input::from(Command::Submit));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("No matching chains"));
        app.handle_input(Input::from(Command::Back));
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mode, OnboardingMode::ImportPrivateKey);
        assert_eq!(state.key_network, original_network);

        app.handle_input(Input::from(Command::Submit));
        assert_eq!(app.onboarding.as_ref().unwrap().key_field, ImportKeyField::PrivateKey);
        app.handle_input(Command::Up.into());
        app.handle_input(Command::Character('/').into());
        for ch in "SOL".chars() {
            app.handle_input(Input::new(Command::Character(ch), Modifiers::SHIFT));
        }
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let picker = buffer_text(terminal.backend().buffer());
        let title = picker.lines().find(|line| line.contains("Select Chain")).unwrap();
        assert_eq!(title.trim().chars().count(), 48);
        assert!(picker.contains("[↑/↓] Move  [Enter] Select  [Esc] Back"));
        assert!(picker.contains("Solana (solana)"));
        assert!(!picker.contains("Ethereum"));

        app.handle_input(Input::from(Command::Submit));
        let state = app.onboarding.as_ref().unwrap();
        assert_eq!(state.mode, OnboardingMode::ImportPrivateKey);
        assert_eq!(state.key_field, ImportKeyField::PrivateKey);
        assert_eq!(state.key_network, Chain::Solana);
        assert!(state.key_input.is_empty());
        assert!(app.store.wallets().is_empty());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let import = buffer_text(terminal.backend().buffer());
        assert!(import.contains("Solana (solana)"));
        assert!(import.contains("Private Key") && import.contains("[←/→] [/] Search") && import.contains("[Enter] Import"));
        let rows: Vec<_> = import.lines().collect();
        let action = rows.iter().position(|line| line.contains("[Enter] Import")).unwrap();
        assert!(rows[action - 1].trim_matches([' ', '│']).is_empty());
        assert!(rows[action - 2].contains("Private Key"));
        app.handle_paste("invalid");
        assert!(!app.onboarding.as_ref().unwrap().can_import_key());
        app.handle_input(Command::Submit.into());
        assert_eq!(app.onboarding.as_ref().unwrap().mode, OnboardingMode::ImportPrivateKey);

        let mut terminal = Terminal::new(TestBackend::new(72, 24)).unwrap();
        for watch_only in [false, true] {
            let state = app.onboarding.as_mut().unwrap();
            state.watch_only = watch_only;
            state.key_network = Chain::BitcoinBlake2b;
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let form = buffer_text(terminal.backend().buffer());
            let chain = form.lines().find(|line| line.contains("Chain ")).unwrap();
            assert!(chain.contains("Bitcoin BLAKE2b (bitcoinblake2b)  [←/→] [/] Search"));
            let name = form.lines().find(|line| line.contains("Wallet Name")).unwrap();
            assert_eq!(name.find(':'), chain.find(':'));
        }

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_render_import_word_table_lock_password_and_scanning_screens() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_import_ui_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);

        let backend = TestBackend::new(120, 38);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("Import Singlechain Private Key"));
        assert!(!text.contains("Derive from"));

        // 1. Word table UI: all entered cells (including the active focused cell) are masked with *
        app.onboarding.as_mut().unwrap().mode = OnboardingMode::ImportMnemonic;
        app.onboarding.as_mut().unwrap().paste_into_grid("abandon ability able");
        app.onboarding.as_mut().unwrap().paste_into_grid("zoo");
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("Import Recovery Phrase"));
        assert!(text.contains("Wallet Name :  #1"));
        let phrase_type = text.lines().find(|line| line.contains("Phrase Type")).unwrap();
        assert!(phrase_type.contains("Phrase Type : [BIP-39]") && !phrase_type.contains("[←/→]"));
        assert!(text.contains("Recovery Words"));
        assert!(text.contains("1. *******"));
        assert!(!text.contains("1. abandon"));
        assert!(text.contains("4. ***"));
        assert!(!text.contains("zoo"));

        // 2. Dedicated Lock Password UI
        app.onboarding.as_mut().unwrap().mode = OnboardingMode::LockPassword(PendingOnboardingAction::ImportMnemonic);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("LOCAL LOCK PASSWORD"));
        assert!(text.contains("Confirm Password"));

        // 3. Dedicated Scanning Chains UI
        let dummy_wallet = primitives::Wallet {
            id: primitives::WalletId::Multicoin("w1".to_string()),
            external_id: None,
            name: "Imported".to_string(),
            index: 0,
            wallet_type: primitives::WalletType::Multicoin,
            accounts: Vec::new(),
            is_pinned: false,
            image_url: None,
            source: primitives::WalletSource::Import,
        };
        let mut scan = wallet_session::app::WalletChainScanState::new(&dummy_wallet, WalletChainScan::AllChains);
        scan.update_chain(Chain::Ethereum, ChainScanStatus::Found { formatted_balance: "1.2 ETH".to_string() });
        scan.update_chain(Chain::Bitcoin, ChainScanStatus::Empty);
        app.onboarding.as_mut().unwrap().mode = OnboardingMode::ScanningChains;
        app.onboarding.as_mut().unwrap().scan = Some(scan);
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("Scanning chains for balances"));
        assert!(text.contains("Scan Progress"));
        assert!(text.contains("Ethereum: 1.2 ETH"));

        // 4. Rename Wallet modal UI
        app.onboarding = None;
        app.modal = Some(Modal::RenameWallet {
            wallet: dummy_wallet,
            name: "Vault".to_string(),
            error: None,
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("Rename Wallet"));
        assert!(text.contains("New Name"));
        assert!(text.contains("Vault_"));

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_portfolio_and_receive_render_asset_fetch_indicators() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_fetch_ind_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let words = wallet_service.generate_mnemonic(12).unwrap();
        let wallet = wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("passphrase123".to_string())))
            .unwrap();

        let eth_bal = primitives::AssetBalance::new(Chain::Ethereum.as_asset_id(), 1_000_000_000_000_000_000u128.into());
        store.save_balances(&wallet.id, vec![eth_bal]).unwrap();
        let mut prices = std::collections::HashMap::new();
        prices.insert(Chain::Ethereum.as_asset_id().to_string(), Price::new(2000.0, 2.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        prices.insert(Chain::Solana.as_asset_id().to_string(), Price::new(100.0, 1.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko));
        store.save_prices(prices).unwrap();

        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);
        app.onboarding = None;
        app.reload_active_wallet_data();
        app.portfolio.balance_statuses.clear();
        app.portfolio.price_statuses.clear();

        let btc_addr = wallet.account(Chain::Bitcoin).unwrap().address.clone();
        let sol_addr = wallet.account(Chain::Solana).unwrap().address.clone();

        // ETH (all chains in group): balance Success, price Success -> ✓ ETH (Ethereum)
        for chain in [Chain::Ethereum, Chain::Arbitrum, Chain::Base, Chain::Optimism] {
            if let Some(acc) = wallet.account(chain) {
                app.portfolio.balance_statuses.insert((chain.as_asset_id().to_string(), acc.address.clone()), FetchStatus::Success);
                app.portfolio.price_statuses.insert(chain.as_asset_id().to_string(), FetchStatus::Success);
            }
        }

        // BTC: balance Pending, price Idle -> ⠋ BTC (Bitcoin)
        app.portfolio.balance_statuses.insert((Chain::Bitcoin.as_asset_id().to_string(), btc_addr), FetchStatus::Pending);

        // SOL: balance Failed, price Success -> ✗ SOL (Solana)
        app.portfolio.balance_statuses.insert((Chain::Solana.as_asset_id().to_string(), sol_addr), FetchStatus::Failed("RPC timeout".to_string()));
        app.portfolio.price_statuses.insert(Chain::Solana.as_asset_id().to_string(), FetchStatus::Success);

        let backend = TestBackend::new(140, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let portfolio_text = buffer_text(terminal.backend().buffer());

        assert!(portfolio_text.contains("✓ ETH (Ethereum)"), "expected success indicator on ETH:\n{portfolio_text}");
        assert!(portfolio_text.contains("⠋ BTC (Bitcoin)"), "expected pending spinner on BTC:\n{portfolio_text}");
        assert!(portfolio_text.contains("✗ SOL (Solana)"), "expected failed indicator on SOL:\n{portfolio_text}");

        // Receive screen for SOL displays error detail on Balance and success on Price
        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "SOL".to_string(), chain_index: 0 };
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let receive_text = buffer_text(terminal.backend().buffer());

        assert!(!receive_text.contains("[c] Coin Control"));
        assert!(receive_text.contains("✗ (RPC timeout)"), "expected failed balance error detail:\n{receive_text}");
        assert!(receive_text.contains("Price   : $100.00 (+1.00%) ✓"), "expected success price indicator:\n{receive_text}");

        // BTC Receive screen lists all 4 address types cleanly
        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "BTC".to_string(), chain_index: 0 };
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let btc_receive_text = buffer_text(terminal.backend().buffer());
        assert_eq!(btc_receive_text.matches("[s] Send").count(), 1);
        assert!(btc_receive_text.contains("Native SegWit"), "expected Native SegWit in:\n{btc_receive_text}");
        assert!(btc_receive_text.contains("Legacy-SegWit"), "expected Legacy-SegWit in:\n{btc_receive_text}");
        assert!(btc_receive_text.contains("Legacy ("), "expected Legacy in:\n{btc_receive_text}");
        assert!(btc_receive_text.contains("Taproot"), "expected Taproot in:\n{btc_receive_text}");

        let mut narrow = Terminal::new(TestBackend::new(80, 24)).unwrap();
        narrow.draw(|frame| render(frame, &mut app)).unwrap();
        let narrow_receive = buffer_text(narrow.backend().buffer());
        assert!(narrow_receive.contains("[s] Send  [w] Swap"));
        app.handle_input(Command::Character('t').into());
        narrow.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(narrow.backend().buffer()).contains("Fetch sends the address to Zelcore"));
        app.handle_input(Command::Back.into());
        for screen in [&btc_receive_text, &narrow_receive] {
            let (header, details) = screen.split_once("Address, Balance & QR").unwrap();
            let (before_qr, _) = details.split_once('▄').unwrap();
            assert!(header.contains("[t] History"));
            assert!(!details.contains("[t] History"));
            assert!(header.contains("[f] Fetch Addresses"));
            assert!(!details.contains("[f] Fetch Addresses"));
            for action in ["[y] Copy Address", "[c] Coin Control"] {
                assert!(!header.contains(action));
                assert!(before_qr.contains(action), "{screen}");
            }
        }
        assert!(narrow_receive.contains("[d] Remove") && !narrow_receive.contains("[h/Esc] Back"));

        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Bittensor).unwrap();
        app.reload_active_wallet_data();
        let symbol = Asset::from_chain(Chain::Bittensor).symbol;
        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol, chain_index: 0 };
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let receive = buffer_text(terminal.backend().buffer());
        assert!(receive.lines().any(|line| line.trim_end_matches(['│', ' ']).ends_with("Path    : (substrate)")));
        assert!(receive.contains("Receive — TAO") && receive.contains("[s] Send"), "{receive}");
        let account = app.portfolio.active_wallet.as_mut().unwrap().accounts.iter_mut().find(|account| account.chain == Chain::Bittensor).unwrap();
        account.derivation_path = "//actual/path/here".into();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("Path    : (substrate) //actual/path/here"));
        app.handle_input(Input::from(Command::Character('s')));
        assert!(app.is_in_send_view());
        assert_eq!(app.selected_send_asset().unwrap().id, Chain::Bittensor.as_asset_id());

        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Ton).unwrap();
        app.reload_active_wallet_data();
        let symbol = Asset::from_chain(Chain::Ton).symbol;
        for index in 0..2 {
            app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: symbol.clone(), chain_index: index };
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let receive = buffer_text(terminal.backend().buffer());
            assert!(receive.contains("V4R2 (") && receive.contains("W5 ("), "{receive}");
            let holding = &app.group_holdings(&symbol)[index];
            assert!(receive.contains(&holding.address), "{receive}");
            assert!(receive.contains("[f] Fetch Addresses") && receive.contains("[A] Activate"), "{receive}");
            assert!(receive.contains("Status  : Unknown"), "{receive}");
            let address = holding.address.clone();
            let mut balance = primitives::AssetBalance::new_zero_balance(Chain::Ton.as_asset_id());
            balance.is_active = index == 1;
            let key = balance.asset_id.to_string();
            app.portfolio.account_balances.entry(address.clone()).or_default().insert(key.clone(), balance);
            app.portfolio.balance_statuses.insert((key, address), FetchStatus::Success);
            terminal.draw(|frame| render(frame, &mut app)).unwrap();
            let receive = buffer_text(terminal.backend().buffer());
            assert!(receive.contains(if index == 1 { "Status  : Active" } else { "Inactive" }), "{receive}");
            assert!(!receive.contains("Deploy now or on first send"), "{receive}");
            assert_eq!(receive.contains("[A] Activate"), index == 0, "{receive}");
            if index == 1 {
                app.handle_input(Input::new(Command::Character('A'), Modifiers::SHIFT));
                assert_eq!(app.status_message.as_ref().map(|(message, _)| message.as_str()), Some("TON account is already deployed"));
            }
        }

        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Polkadot).unwrap();
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Kusama).unwrap();
        let wallet = app.wallet_service.enable_chain(&wallet, Chain::Near).unwrap();
        let (wallet, _) = app
            .wallet_service
            .add_accounts_counting(
                &wallet,
                vec![primitives::Account {
                    chain: Chain::Near,
                    address: "aldinh777.near".to_string(),
                    derivation_path: "m/44'/397'/0'".to_string(),
                    extended_public_key: None,
                }],
            )
            .unwrap();
        let _ = wallet;
        app.reload_active_wallet_data();

        for symbol in ["DOT", "KSM"] {
            let holdings = app.group_holdings(symbol);
            assert_eq!(holdings.len(), 2);
            for (chain_index, holding) in holdings.iter().enumerate() {
                app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: symbol.to_string(), chain_index };
                terminal.draw(|frame| render(frame, &mut app)).unwrap();
                let receive = buffer_text(terminal.backend().buffer());
                for label in ["Legacy (", "Substrate", "[f] Fetch Addresses"] {
                    assert!(receive.contains(label), "{receive}");
                }
                let account = wallet.accounts.iter().find(|account| account.address == holding.address && account.chain == holding.asset.chain()).unwrap();
                if account.derivation_path == "substrate" {
                    assert!(receive.lines().any(|line| line.trim_end_matches(['│', ' ']).ends_with("Path    : (substrate)")));
                } else {
                    assert!(receive.contains(&format!("Path    : {}", account.derivation_path)));
                }
            }
        }

        // NEAR Receive screen lists Legacy and Named accounts and [f] Fetch Addresses action
        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "NEAR".to_string(), chain_index: 0 };
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let near_receive_text = buffer_text(terminal.backend().buffer());
        assert!(near_receive_text.contains("Legacy ("), "expected Legacy in:\n{near_receive_text}");
        assert!(near_receive_text.contains("Named (aldinh777.near)"), "expected Named (aldinh777.near) in:\n{near_receive_text}");
        assert!(near_receive_text.contains("[f] Fetch Addresses"), "expected [f] Fetch Addresses action in:\n{near_receive_text}");

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_nodes_tab_dims_unused_chains_below_active_portfolio_chains() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_nodes_dim_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let words = wallet_service.generate_mnemonic(12).unwrap();
        wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("passphrase123".to_string())))
            .unwrap();
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);

        app.tab = Tab::Nodes;
        app.nodes = vec![
            wallet_session::network::NodeOverview {
                chain: Chain::Ethereum,
                active_url: "https://eth.example".to_string(),
                available_nodes: Vec::new(),
                active_explorer: String::new(),
                available_explorers: Vec::new(),
            },
            wallet_session::network::NodeOverview {
                chain: Chain::Robinhood,
                active_url: "https://robinhood.drpc.org".to_string(),
                available_nodes: Vec::new(),
                active_explorer: String::new(),
                available_explorers: Vec::new(),
            },
        ];
        app.node_chain_index = 0;

        let backend = TestBackend::new(120, 20);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();

        let nodes_text = buffer_text(terminal.backend().buffer());
        let chains_pos = nodes_text.lines().enumerate().find_map(|(y, line)| line.find("Chains (").map(|x| (x, y))).expect("expected Chains pane");
        let rpc_pos = nodes_text.lines().enumerate().find_map(|(y, line)| line.find("Global RPC Endpoints").map(|x| (x, y))).expect("expected RPC pane");
        let explorer_pos = nodes_text.lines().enumerate().find_map(|(y, line)| line.find("Explorers (").map(|x| (x, y))).expect("expected Explorers pane");
        assert!(chains_pos.0 < rpc_pos.0 && chains_pos.0 < explorer_pos.0, "expected Chains on left of RPC & Explorers");
        assert!(rpc_pos.1 < explorer_pos.1, "expected RPC above Explorers");

        let buffer = terminal.backend().buffer();
        let robinhood_y = (0..buffer.area.height)
            .find(|&y| {
                let row: String = (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect();
                row.contains("Robinhood (robinhood)")
            })
            .expect("expected Robinhood row in Nodes tab");
        let label_x = (0..buffer.area.width).find(|&x| buffer[(x, robinhood_y)].symbol() == "R").expect("expected 'R' cell");
        assert_eq!(buffer[(label_x, robinhood_y)].fg, MUTED);

        app.node_filter = "robin".to_string();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let filtered_text = buffer_text(terminal.backend().buffer());
        assert!(filtered_text.contains("[/] edit, [Esc] clear"), "expected active filter bar in:\n{filtered_text}");
        assert!(filtered_text.contains("Robinhood (robinhood)"), "expected Robinhood in:\n{filtered_text}");
        assert!(!filtered_text.contains("Ethereum (ethereum)"), "expected Ethereum filtered out in:\n{filtered_text}");

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_send_and_review_show_estimates_using_the_transfer_and_fee_assets() {
        let foreground = |buffer: &ratatui::buffer::Buffer, text: &str, value: &str| {
            let (row, prefix) = text.lines().enumerate().find_map(|(row, line)| line.split_once(value).map(|(prefix, _)| (row, prefix))).unwrap();
            buffer[(prefix.chars().count() as u16, row as u16)].fg
        };
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_send_estimates_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);
        let asset = primitives::known_assets::ETHEREUM_USDC.clone();
        let fee_id = Chain::Ethereum.as_asset_id();
        let price = |usd| Price::new(usd, 0.0, primitives::DateTime::now(), primitives::PriceProvider::Coingecko);
        app.portfolio.assets = vec![asset.clone()];
        app.portfolio.prices.insert(asset.id.to_string(), price(1.0));
        app.portfolio.prices.insert(fee_id.to_string(), price(2_000.0));
        app.portfolio.prices.insert(Chain::Monero.as_asset_id().to_string(), price(100.0));
        app.onboarding = None;
        app.modal = None;
        app.send.tab_mut().amount = "2".to_string();
        let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();

        app.portfolio_screen = PortfolioScreen::Send {
            asset_id: Chain::Monero.as_asset_id(),
            symbol: "XMR".into(),
            return_chain_index: 0,
        };
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("2 XMR ($200.00)"));
        app.send.focused = SendField::Amount;
        app.handle_input(Command::Character('f').into());
        app.handle_paste("25");
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let xmr = buffer_text(terminal.backend().buffer());
        assert!(xmr.contains("25 USD ≈ 0.25 XMR"), "{xmr}");
        assert!(xmr.contains("Remaining :  - XMR") && !xmr.contains("Not enough balance"));
        app.handle_input(Command::Character('f').into());
        assert!(app.send.tab().amount.is_empty());

        app.portfolio_screen = PortfolioScreen::Send {
            asset_id: asset.id.clone(),
            symbol: asset.symbol.clone(),
            return_chain_index: 0,
        };
        app.send.tab_mut().amount = "0.001234".to_string();
        app.send.from_address = "sender".to_string();
        app.portfolio
            .account_balances
            .entry("sender".to_string())
            .or_default()
            .insert(asset.id.to_string(), AssetBalance::new(asset.id.clone(), 42_123_456u32.into()));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let send = buffer_text(terminal.backend().buffer());
        assert!(send.contains("Receive — USDC") && send.contains("─ Send ─"), "{send}");
        assert_eq!(terminal.backend().buffer()[(16, 6)].symbol(), "╭");
        assert!(terminal.backend().buffer()[(0, 3)].modifier.contains(Modifier::DIM));
        assert!(send.contains("0.001234 USDC ($0.001234)"));
        assert!(send.contains("Available :  42.123456 USDC ($42.123456)"));
        assert!(send.contains("Remaining :  42.122222 USDC ($42.122222)"), "{send}");
        let buffer = terminal.backend().buffer();
        assert_eq!(foreground(buffer, &send, "$0.001234"), CONVERSION);
        assert_eq!(foreground(buffer, &send, "$42.123456"), CONVERSION);
        assert_ne!(foreground(buffer, &send, "42.123456 USDC"), CONVERSION);
        app.portfolio.balances_hidden = true;
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let masked = buffer_text(terminal.backend().buffer());
        assert!(masked.contains("Available :  **** USDC") && !masked.contains("42.123456"));
        assert!(masked.contains("Remaining :  **** USDC") && !masked.contains("42.122222"));
        assert!(masked.contains("0.001234 USDC ($0.001234)"));
        app.portfolio.balances_hidden = false;

        app.send.tab_mut().amount.clear();
        app.handle_paste("42.12345");
        app.handle_input(Command::Character('7').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let over = buffer_text(terminal.backend().buffer());
        assert!(over.contains("42.123457 USDC ($42.123457)  Not enough balance"), "{over}");
        assert_eq!(foreground(terminal.backend().buffer(), &over, "Not enough balance"), DANGER);
        app.handle_input(Command::Erase.into());
        app.handle_input(Command::Character('6').into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let equal = buffer_text(terminal.backend().buffer());
        assert!(equal.contains("Remaining :  0 USDC") && !equal.contains("Not enough balance"), "{equal}");
        app.handle_input(Command::Character('f').into());
        app.handle_paste("43");
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let fiat = buffer_text(terminal.backend().buffer());
        assert!(fiat.contains("43 USD ≈ 43 USDC  Not enough balance"), "{fiat}");
        app.handle_input(Command::Erase.into());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        assert!(buffer_text(terminal.backend().buffer()).contains("Remaining :  38.123456 USDC"));
        app.handle_input(Command::Character('f').into());

        let fee = primitives::TransactionFee::new_from_fee(937_500_000_000u64.into(), fee_id.clone());
        let load_input = primitives::TransactionLoadInput {
            input_type: TransactionInputType::Transfer { asset: asset.clone() },
            sender_address: "sender".into(),
            destination_address: "recipient".into(),
            value: 2_375u32.into(),
            gas_price: fee.gas_price_type.clone(),
            memo: None,
            is_max_value: false,
            metadata: primitives::TransactionLoadMetadata::None,
        };
        app.handle_background(wallet_session::app::BackgroundEvent::TransferPrepared(Ok(wallet_session::network::PreparedTransfer {
            contract_method: None,
            utxo_plan: None,
            chain: Chain::Ethereum,
            asset,
            from_address: load_input.sender_address.clone(),
            to_address: load_input.destination_address.clone(),
            value: load_input.value.clone(),
            memo: None,
            fee_priority: primitives::FeePriority::Normal,
            load_input,
            load_data: primitives::TransactionLoadData {
                fee,
                metadata: primitives::TransactionLoadMetadata::None,
            },
        })));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let review = buffer_text(terminal.backend().buffer());
        assert!(review.contains("Receive — USDC") && review.contains("─ Review Transfer ─") && !review.contains("[ctrl+p] Pick Recipient"), "{review}");
        let Some(Modal::ConfirmSend { prepared }) = app.modal.as_ref() else { unreachable!() };
        let (_, details) = presentation::transfer_review(&app, prepared).unwrap();
        let plain = details.iter().map(ToString::to_string).collect::<Vec<_>>();
        for row in ["From    : sender", "To      : recipient", "Amount  : 0.002375 USDC ($0.002375)", "Fee     : 0.0000009375 ETH ($0.001875) (Normal)"] {
            assert!(plain.iter().any(|line| line == row));
            assert!(review.contains(row));
        }
        let buffer = terminal.backend().buffer();
        assert_eq!(foreground(buffer, &review, "$0.002375"), CONVERSION);
        assert_eq!(foreground(buffer, &review, "$0.001875"), CONVERSION);
        assert_ne!(foreground(buffer, &review, "0.0000009375 ETH"), CONVERSION);

        app.display_currency = DisplayCurrency::Idr;
        app.fiat_rates.push(FiatQuote {
            symbol: primitives::Currency::IDR,
            rate: 16_000.0,
            date: "2025-12-08".into(),
            previous: None,
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let review = buffer_text(terminal.backend().buffer());
        assert!(review.contains("0.002375 USDC (Rp38)"));
        assert!(review.contains("0.0000009375 ETH (Rp30)"));

        app.portfolio.prices.remove(&fee_id.to_string());
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let review = buffer_text(terminal.backend().buffer());
        assert!(review.contains("Fee     : 0.0000009375 ETH (Normal)"));
        assert!(review.contains("0.002375 USDC (Rp38)"));

        app.fiat_rates.clear();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let review = buffer_text(terminal.backend().buffer());
        assert!(review.contains("Amount  : 0.002375 USDC"));
        assert!(!review.contains("Rp"));

        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_starknet_receive_shows_status_and_activate_action_and_modal() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("gemwallet_tui_starknet_ui_{nanos}"));
        let store = Arc::new(LocalStore::open(Some(dir.clone())).unwrap());
        let wallet_service = Arc::new(WalletService::new(store.clone()).unwrap());
        let words = wallet_service.generate_mnemonic(12).unwrap();
        let wallet = wallet_service
            .create_wallet("Test".to_string(), words, Zeroizing::new(String::new()), Some(Zeroizing::new("passphrase123".to_string())))
            .unwrap();
        let wallet = wallet_service.enable_chain(&wallet, Chain::Starknet).unwrap();
        let sn_addr = wallet.account(Chain::Starknet).unwrap().address.clone();

        let network = Arc::new(WalletNetwork::new(store.clone()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut app = App::new(store, wallet_service, network, tx);
        app.portfolio_screen = PortfolioScreen::AssetReceive { symbol: "STRK".to_string(), chain_index: 0 };
        app.starknet_status.insert(sn_addr.clone(), Ok(false));

        let backend = TestBackend::new(120, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let undeployed_text = buffer_text(terminal.backend().buffer());
        assert!(undeployed_text.contains("Not Deployed (OpenZeppelin)"), "expected undeployed status in:\n{undeployed_text}");
        assert!(undeployed_text.contains("[A] Activate"), "expected [A] Activate hint in:\n{undeployed_text}");
        for label in ["OpenZeppelin", "Argent", "Braavos", "OKX"] {
            assert!(undeployed_text.contains(&format!("{label} (")), "expected {label} in:\n{undeployed_text}");
        }
        assert!(undeployed_text.contains("[f] Fetch Addresses"));

        app.starknet_status.insert(sn_addr.clone(), Ok(true));
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let deployed_text = buffer_text(terminal.backend().buffer());
        assert!(deployed_text.contains("Active (OpenZeppelin)"), "expected active status in:\n{deployed_text}");
        assert!(!deployed_text.contains("[A] Activate"), "did not expect [A] Activate when deployed:\n{deployed_text}");

        let asset = Asset::from_chain(Chain::Starknet);
        let input_type = TransactionInputType::Account {
            asset: asset.clone(),
            account_type: primitives::AccountDataType::Activate,
        };
        let fee = primitives::TransactionFee::new_from_fee(num_bigint::BigInt::from(10_000_000_000_000_000u128), Chain::Starknet.as_asset_id());
        let metadata = primitives::TransactionLoadMetadata::Starknet {
            nonce: 0,
            chain_id: "0x534e5f4d41494e".to_string(),
            is_deployed: false,
            class_hash: "0x05b4b537eaa2399e3aa99c4e2e0208ebd6c71bc1467938cd52c798c601e43564".to_string(),
            l1_gas_price: "0x1".to_string(),
            l2_gas_price: "0x1".to_string(),
            l1_data_gas_price: "0x1".to_string(),
        };
        app.modal = Some(Modal::ConfirmSend {
            prepared: Box::new(wallet_session::network::PreparedTransfer {
                contract_method: None,
                utxo_plan: None,
                chain: Chain::Starknet,
                asset,
                from_address: sn_addr,
                to_address: String::new(),
                value: num_bigint::BigUint::ZERO,
                memo: None,
                fee_priority: primitives::FeePriority::Normal,
                load_input: primitives::TransactionLoadInput {
                    input_type,
                    sender_address: String::new(),
                    destination_address: String::new(),
                    value: num_bigint::BigUint::ZERO,
                    gas_price: fee.gas_price_type.clone(),
                    memo: None,
                    is_max_value: false,
                    metadata: metadata.clone(),
                },
                load_data: primitives::TransactionLoadData { fee, metadata },
            }),
        });
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let modal_text = buffer_text(terminal.backend().buffer());
        assert!(modal_text.contains("Confirm Account Activation"), "expected activation modal title in:\n{modal_text}");
        assert!(modal_text.contains("Deploy OpenZeppelin Account"), "expected deploy action line in:\n{modal_text}");
        assert!(modal_text.contains("Review Activation"), "expected modal block title in:\n{modal_text}");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn debug_status_and_latency_colors() {
        for (code, color) in [(200, SUCCESS), (299, SUCCESS), (300, ACCENT), (399, ACCENT), (400, WARN), (499, WARN), (500, DANGER), (599, DANGER)] {
            assert_eq!(http_status_color(code), color);
        }
        assert_eq!(elapsed_color(0), Color::Rgb(70, 210, 100));
        assert_eq!(elapsed_color(500), Color::Rgb(245, 210, 100));
        assert_eq!(elapsed_color(1500), Color::Rgb(245, 75, 100));
        assert_eq!(elapsed_color(u128::MAX), elapsed_color(1500));
    }

    #[test]
    fn debug_opens_rpc_request() {
        let mut receiver = wallet_session::debug_log::request_logs();
        let target = gem_jsonrpc::Target {
            url: "https://test-rpc.example/private?network=chain%20one".into(),
            method: gem_jsonrpc::HttpMethod::Post,
            headers: Some([("Content-Type".into(), "application/json".into()), ("Authorization".into(), "Bearer example".into())].into()),
            body: Some(br#"{"method":"eth_getBalance","params":["0x1234","latest"]}"#.to_vec()),
        };
        let request = wallet_session::debug_log::RequestLog::start(&target).unwrap();
        request.finish(&Ok(gem_jsonrpc::RpcResponse {
            status: Some(429),
            headers: [("Retry-After".into(), "60".into()), ("Set-Cookie".into(), "session=example".into())].into(),
            data: br#"{"error":"rate limited"}"#.to_vec(),
        }));
        let mut debug = DebugLog::default();
        debug.enabled = true;
        while let Ok(entry) = receiver.try_recv() {
            if entry.message.contains("test-rpc.example") {
                debug.push(entry);
            }
        }
        debug.handle_input(Command::Character('e').into());
        let mut terminal = Terminal::new(TestBackend::new(120, 38)).unwrap();
        terminal.draw(|frame| render_debug(frame, frame.area(), &mut debug)).unwrap();
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("ERROR POST test-rpc.example · eth_getBalance · HTTP 429"));
        let timestamp = &debug.entries().next().unwrap().timestamp;
        assert!(text.contains(timestamp));
        assert!(chrono::NaiveTime::parse_from_str(timestamp, "%H:%M:%S%.3fZ").is_ok());
        assert!(!text.contains("Bearer example"));
        debug.handle_input(Command::Submit.into());
        debug.record(LogLevel::Error, "new failure");
        terminal.draw(|frame| render_debug(frame, frame.area(), &mut debug)).unwrap();
        let text = buffer_text(terminal.backend().buffer());
        for expected in [
            "Content-Type: application/json",
            "Payload",
            "0x1234",
            "latest",
            "Retry-After: 60",
            "Authorization: Bearer example",
            "Set-Cookie: session=example",
            "https://test-rpc.example/private",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        for title in ["┌Request", "┌Response"] {
            assert!(text.lines().any(|line| line.starts_with(title) && line.ends_with('┐')), "{text}");
        }
        assert!(text.contains("── Query parameters"));
        assert!(text.contains("network: chain one"));
        assert!(!text.contains("?network="));
        assert!(text.contains("── Request headers"));
        assert!(text.contains("── Response headers"));
        let buffer = terminal.backend().buffer();
        let status_row = text.lines().position(|line| line.contains("HTTP 429")).unwrap() as u16;
        let row = text.lines().nth(status_row as usize).unwrap();
        let color_at = |needle: &str| buffer[(row[..row.find(needle).unwrap()].chars().count() as u16, status_row)].fg;
        assert_eq!(color_at("POST"), ACCENT);
        assert_eq!(color_at("HTTP 429"), WARN);
        assert_eq!(color_at(" ms"), elapsed_color(debug.detail.as_ref().unwrap().request.as_ref().unwrap().elapsed_ms));
        assert!(text.contains("── Response data") && text.contains("rate limited"));
        debug.handle_input(Command::Character('b').into());
        terminal.draw(|frame| render_debug(frame, frame.area(), &mut debug)).unwrap();
        let hidden = buffer_text(terminal.backend().buffer());
        assert!(!hidden.contains("rate limited") && hidden.contains("Retry-After: 60") && hidden.contains("Show body"));
        let mut narrow = Terminal::new(TestBackend::new(38, 12)).unwrap();
        debug.handle_input(Command::Last.into());
        narrow.draw(|frame| render_debug(frame, frame.area(), &mut debug)).unwrap();
        assert!(buffer_text(narrow.backend().buffer()).contains("Set-Cookie: session=example"));
        debug.handle_input(Command::Character('b').into());
        debug.handle_input(Command::Last.into());
        narrow.draw(|frame| render_debug(frame, frame.area(), &mut debug)).unwrap();
        assert!(buffer_text(narrow.backend().buffer()).contains("rate limited"));
        debug.handle_input(Command::First.into());
        narrow.draw(|frame| render_debug(frame, frame.area(), &mut debug)).unwrap();
        let top = buffer_text(narrow.backend().buffer());
        debug.handle_input(Input::new(Command::Character('d'), Modifiers::CONTROL));
        assert_eq!(debug.detail_scroll, debug.detail_height / 2);
        debug.handle_input(Input::new(Command::Character('u'), Modifiers::CONTROL));
        assert_eq!(debug.detail_scroll, 0);
        assert!(top.contains("┌Request") && top.contains("POST") && top.contains("https://test-rpc.example/private"), "{top}");
        debug.handle_input(Command::Back.into());
        assert!(debug.entries().nth(debug.selected).unwrap().message.contains("test-rpc.example"));
    }

    fn buffer_text(buffer: &ratatui::buffer::Buffer) -> String {
        (0..buffer.area.height).map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }
}

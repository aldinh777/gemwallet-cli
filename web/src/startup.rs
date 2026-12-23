use std::{
    io::{self, IsTerminal},
    net::{IpAddr, SocketAddr},
};

use crossterm::style::{Color, Stylize};
use if_addrs::Interface;

fn paint(text: &str, color: Color) -> String {
    if !io::stderr().is_terminal()
        || std::env::var_os("NO_COLOR").is_some()
        || std::env::var("TERM").as_deref() == Ok("dumb")
    {
        return text.to_owned();
    }
    #[cfg(windows)]
    if !crossterm::ansi_support::supports_ansi() {
        return text.to_owned();
    }
    text.with(color).to_string()
}

pub fn password_prompt() {
    eprintln!(
        "\n  {}  /  Browser access",
        paint("Gem Wallet", Color::Cyan)
    );
    eprintln!(
        "  {}\n",
        paint(
            "Choose 12+ characters. Keep this separate from your wallet password.",
            Color::DarkGrey
        )
    );
}

pub fn show(interfaces: &[Interface], addresses: &[IpAddr], port: u16, fingerprint: &[u8]) {
    let mut rows = interfaces
        .iter()
        .map(|interface| {
            let ip = interface.ip();
            let label = if ip.is_loopback() {
                "Localhost".to_owned()
            } else {
                interface.name.escape_default().to_string()
            };
            (!addresses.contains(&ip), ip.is_loopback(), label, ip)
        })
        .collect::<Vec<_>>();
    rows.sort();
    rows.dedup();
    let width = rows
        .iter()
        .map(|(_, _, name, _)| name.len())
        .max()
        .unwrap_or_default()
        .clamp(12, 22);
    let mut previous = None;
    for (inactive, _, name, ip) in &rows {
        if previous.is_none_or(|(last, _)| last != inactive) {
            let heading = if *inactive {
                paint("Not listening", Color::DarkGrey)
            } else {
                paint("HTTPS ready", Color::Green)
            };
            eprintln!("\n  {heading}");
        }
        let label = if previous == Some((inactive, name)) {
            ""
        } else {
            name
        };
        let value = if *inactive {
            paint(&ip.to_string(), Color::DarkGrey)
        } else {
            paint(
                &format!("https://{}/", SocketAddr::new(*ip, port)),
                Color::Cyan,
            )
        };
        eprintln!("  {label:width$}  {value}");
        previous = Some((inactive, name));
    }
    eprintln!(
        "\n  {}  Verify before signing in",
        paint("Certificate SHA-256", Color::Yellow)
    );
    for line in fingerprint.chunks(16) {
        let hex = line
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        eprintln!("  {hex}");
    }
    eprintln!(
        "\n  {}    {}\n",
        paint("Waiting for sign-in", Color::Green),
        paint("Ctrl+C to stop", Color::DarkGrey)
    );
}

pub fn connected() {
    eprintln!(
        "  {}  Browser session started",
        paint("Connected", Color::Green)
    );
}

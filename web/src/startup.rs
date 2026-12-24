use std::{
    io::{self, IsTerminal},
    net::{IpAddr, SocketAddr},
};

use if_addrs::Interface;

const CYAN: u8 = 96;
const GREEN: u8 = 92;
const YELLOW: u8 = 93;
const GREY: u8 = 90;

fn paint(text: &str, color: u8) -> String {
    if !io::stderr().is_terminal()
        || std::env::var_os("NO_COLOR").is_some()
        || std::env::var("TERM").as_deref() == Ok("dumb")
    {
        return text.to_owned();
    }
    #[cfg(windows)]
    if std::env::var_os("WT_SESSION").is_none() && std::env::var_os("TERM").is_none() {
        return text.to_owned();
    }
    format!("\x1b[{color}m{text}\x1b[39m")
}

pub fn show(interfaces: &[Interface], addresses: &[IpAddr], port: u16, fingerprint: &[u8]) {
    eprintln!("\n  {}  /  Browser access", paint("Gem Wallet", CYAN));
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
                paint("Not listening", GREY)
            } else {
                paint("Ready", GREEN)
            };
            eprintln!("\n  {heading}");
        }
        let label = if previous == Some((inactive, name)) {
            ""
        } else {
            name
        };
        let value = if *inactive {
            paint(&ip.to_string(), GREY)
        } else {
            let scheme = if ip.is_loopback() { "http" } else { "https" };
            paint(&format!("{scheme}://{}/", SocketAddr::new(*ip, port)), CYAN)
        };
        eprintln!("  {label:width$}  {value}");
        previous = Some((inactive, name));
    }
    if addresses.iter().any(|ip| !ip.is_loopback()) {
        let sha = fingerprint
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        eprintln!("\n  Verify the HTTPS certificate before using the wallet.\n  SHA-256  {sha}");
    }
    eprintln!(
        "\n  {}",
        paint(
            "Anyone who can reach these addresses can open the wallet interface. Keep these addresses private.",
            YELLOW
        )
    );
    waiting();
}

pub fn waiting() {
    eprintln!(
        "\n  {}    {}\n",
        paint("Waiting for browser", GREEN),
        paint("Ctrl+C to stop", GREY)
    );
}

pub fn connected() {
    eprintln!("  {}  Browser session started", paint("Connected", GREEN));
}

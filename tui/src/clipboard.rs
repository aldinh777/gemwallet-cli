use std::io::Write;
use std::process::{Command, Stdio};

pub fn copy_secret(value: &str) -> &'static str {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() || std::env::var_os("SSH_CONNECTION").is_some() {
        return "Copy requires a local Wayland clipboard";
    }
    if !std::path::Path::new("/usr/bin/wl-copy").is_file() {
        return "Copy requires wl-copy";
    }
    let Ok(mut owner) = Command::new("/usr/bin/timeout")
        .args(["60s", "/usr/bin/wl-copy", "--foreground", "--sensitive", "--paste-once", "--type", "text/plain;charset=utf-8"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return "Could not open the private clipboard";
    };
    let written = owner.stdin.take().is_some_and(|mut pipe| pipe.write_all(value.as_bytes()).is_ok());
    std::thread::spawn(move || {
        let _ = owner.wait();
    });
    if written { "Copy requested for one paste (60 seconds)" } else { "Could not copy the secret" }
}

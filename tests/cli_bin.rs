//! CLI binary integration tests.

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn bin() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_casterm"));
    cmd.env_remove("PORT")
        .env_remove("CASTERM_NO_BROWSER")
        .env_remove("CASTERM_NO_PERSIST")
        .env_remove("CASTERM_HOSTS")
        .env_remove("CASTERM_SHELL")
        .stdin(Stdio::null());
    cmd
}

fn first_line(mut cmd: Command) -> String {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child: Child = cmd.spawn().unwrap();
    let (tx, rx) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_secs(10));
    let _ = child.kill();
    let _ = child.wait();
    line.expect("no output in time").trim_end().to_owned()
}

#[test]
fn help_and_version() {
    let short = bin().arg("-h").output().unwrap();
    assert!(short.status.success());
    let text = String::from_utf8(short.stdout).unwrap();
    assert!(text.starts_with(casterm::cli::HELP_TITLE));
    for flag in [
        "--host",
        "--port",
        "--no-browser",
        "--no-persist",
        "--theme",
        "--font-size",
    ] {
        assert!(text.contains(flag), "missing {flag} in:\n{text}");
    }

    let long = bin().arg("--help").output().unwrap();
    assert!(long.status.success());
    let long_text = String::from_utf8(long.stdout)
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(long_text.contains("defaults to \"auto\""), "{long_text}");
    assert!(long_text.contains("tokyo-night"), "{long_text}");

    let ver = bin().arg("--version").output().unwrap();
    assert!(ver.status.success());
    let v = String::from_utf8(ver.stdout).unwrap();
    assert!(
        v.starts_with(&format!("casterm {}", casterm::VERSION)),
        "{v}"
    );
}

#[test]
fn prints_auth_url_on_free_port() {
    let mut cmd = bin();
    cmd.args(["--no-browser"]);
    let url = first_line(cmd);
    let rest = url
        .strip_prefix("http://127.0.0.1:")
        .unwrap_or_else(|| panic!("unexpected url: {url}"));
    let (port, token) = rest
        .split_once("/auth/")
        .unwrap_or_else(|| panic!("missing auth route: {url}"));
    assert!(port.parse::<u16>().unwrap() > 0);
    assert_eq!(token.len(), 22);
    assert!(
        token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    );
}

#[test]
fn env_port_and_no_browser_work() {
    let mut cmd = bin();
    cmd.env("CASTERM_NO_BROWSER", "1").env("PORT", "0");
    let url = first_line(cmd);
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    assert!(url.contains("/auth/"), "{url}");
}

#[test]
fn invalid_theme_exits_with_code_2() {
    let out = bin()
        .args(["--no-browser", "--theme", "does-not-exist"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--theme"), "{err}");
}

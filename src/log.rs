//! Minimal stderr logging with aligned labels and TTY-aware colors.

use std::fmt::Arguments;
use std::io::IsTerminal as _;
use std::sync::OnceLock;

#[derive(Clone, Copy)]
pub enum Level {
    Info,
    Dim,
    Warn,
    Error,
}

fn use_color() -> bool {
    static COLOR: OnceLock<bool> = OnceLock::new();
    *COLOR.get_or_init(|| std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none())
}

pub fn write(level: Level, label: &str, msg: Arguments<'_>) {
    if use_color() {
        let code = match level {
            Level::Info => "\x1b[32m",
            Level::Dim => "\x1b[2m",
            Level::Warn => "\x1b[33m",
            Level::Error => "\x1b[31m",
        };
        eprintln!("  {code}{label:<8}\x1b[0m {msg}");
    } else {
        eprintln!("  {label:<8} {msg}");
    }
}

pub fn info(label: &str, msg: Arguments<'_>) {
    write(Level::Info, label, msg);
}

pub fn dim(label: &str, msg: Arguments<'_>) {
    write(Level::Dim, label, msg);
}

pub fn warn(label: &str, msg: Arguments<'_>) {
    write(Level::Warn, label, msg);
}

pub fn error(label: &str, msg: Arguments<'_>) {
    write(Level::Error, label, msg);
}

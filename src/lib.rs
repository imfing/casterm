//! casterm: serve a local shell to a browser tab, rendered by libghostty-vt (wasm).

pub mod cli;
pub mod log;
pub mod pty;
pub mod server;
pub mod session;
pub mod themes;

use std::ffi::OsString;
use std::net::IpAddr;
use std::path::PathBuf;

use crate::themes::ThemeChoice;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const LONG_VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " (",
    env!("CASTERM_GIT_SHA"),
    ")"
);

#[derive(Debug, Clone)]
pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub open_browser: bool,
    pub persist: bool,
    pub font_size: u16,
    pub theme: ThemeChoice,
    pub command: Vec<OsString>,
    pub cwd: PathBuf,
    pub extra_hosts: Vec<String>,
}

pub use server::{Server, ShutdownHandle, run};

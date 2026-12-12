use std::ffi::OsString;
use std::net::{IpAddr, Ipv4Addr};
use std::ops::RangeInclusive;

use anyhow::{Context as _, Result};
use clap::Parser;

use crate::themes::{self, ThemeChoice};
use crate::{Config, LONG_VERSION};

pub const FONT_SIZE_RANGE: RangeInclusive<u16> = 4..=200;

/// figlet "casterm" (pagga font).
pub const HELP_TITLE: &str = "\
░█▀▀░█▀█░█▀▀░▀█▀░█▀▀░█▀▄░█▄█
░█░░░█▀█░▀▀█░░█░░█▀▀░█▀▄░█░█
░▀▀▀░▀░▀░▀▀▀░░▀░░▀▀▀░▀░▀░▀░▀";

#[derive(Debug, Parser)]
#[command(
    name = "casterm",
    version = LONG_VERSION,
    about = "Run your local shell in a browser tab",
    before_help = HELP_TITLE,
    override_usage = "casterm [OPTIONS] [-- COMMAND [ARGS]...]",
    max_term_width = 100,
    after_help = "Env: PORT, CASTERM_NO_BROWSER=1, CASTERM_NO_PERSIST=1, CASTERM_SHELL, CASTERM_HOSTS"
)]
pub struct Cli {
    /// Listen address (bare --host means 0.0.0.0)
    #[arg(
        short = 'H',
        long,
        value_name = "ADDR",
        num_args = 0..=1,
        default_value = "127.0.0.1",
        default_missing_value = "0.0.0.0"
    )]
    pub host: IpAddr,

    /// Listen port (default: $PORT, else a free port)
    #[arg(short, long, value_name = "PORT")]
    pub port: Option<u16>,

    /// Do not open the browser automatically (also CASTERM_NO_BROWSER=1)
    #[arg(long)]
    pub no_browser: bool,

    /// End shells when the tab closes instead of keeping them alive (also CASTERM_NO_PERSIST=1)
    #[arg(long)]
    pub no_persist: bool,

    /// Color theme, Ghostty theme file, or "auto"
    #[arg(long, value_name = "NAME|FILE", long_help = theme_help())]
    pub theme: Option<String>,

    /// Font size in CSS pixels
    #[arg(
        long,
        value_name = "PX",
        default_value_t = 14,
        value_parser = clap::value_parser!(u16).range(*FONT_SIZE_RANGE.start() as i64..=*FONT_SIZE_RANGE.end() as i64)
    )]
    pub font_size: u16,

    /// Command to run instead of the login shell (e.g. `casterm -- htop`)
    #[arg(value_name = "COMMAND", trailing_var_arg = true)]
    pub command: Vec<OsString>,
}

fn theme_help() -> String {
    let names: Vec<_> = themes::builtin_names().collect();
    format!(
        "Color theme, Ghostty theme file, or installed Ghostty theme name; defaults to \"auto\" \
         (follows the browser's light/dark setting, as does \"light:NAME,dark:NAME\"). Built-ins: {}",
        names.join(", ")
    )
}

impl Cli {
    pub fn into_config(self) -> Result<Config> {
        let port = match self.port {
            Some(p) => p,
            None => std::env::var("PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(0),
        };
        let open_browser =
            !self.no_browser && std::env::var("CASTERM_NO_BROWSER").as_deref() != Ok("1");
        let persist = !self.no_persist && std::env::var("CASTERM_NO_PERSIST").as_deref() != Ok("1");
        let theme = match &self.theme {
            Some(spec) => ThemeChoice::resolve(spec).context("--theme")?,
            None => ThemeChoice::default(),
        };
        let cwd = std::env::current_dir().context("cannot determine current directory")?;
        let extra_hosts = std::env::var("CASTERM_HOSTS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .map(String::from)
            .collect();

        Ok(Config {
            host: self.host,
            port,
            open_browser,
            persist,
            font_size: self.font_size,
            theme,
            command: self.command,
            cwd,
            extra_hosts,
        })
    }
}

pub fn display_host(host: IpAddr) -> String {
    if host.is_unspecified() {
        Ipv4Addr::LOCALHOST.to_string()
    } else if host.is_ipv6() {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("casterm").chain(args.iter().copied())).unwrap()
    }

    #[test]
    fn defaults() {
        let cli = parse(&[]);
        assert_eq!(cli.host, IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(cli.port, None);
        assert!(!cli.no_browser);
        assert!(!cli.no_persist);
        assert_eq!(cli.font_size, 14);
        assert!(cli.theme.is_none());
        assert!(cli.command.is_empty());

        assert!(parse(&[]).into_config().unwrap().persist);
        assert!(!parse(&["--no-persist"]).into_config().unwrap().persist);
    }

    #[test]
    fn bare_host_binds_all_interfaces() {
        assert_eq!(parse(&["--host"]).host, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        assert_eq!(
            parse(&["--host", "--port", "3000"]).host,
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        );
        assert_eq!(parse(&["--host", "--port", "3000"]).port, Some(3000));
        assert_eq!(
            parse(&["--host", "::1"]).host,
            "::1".parse::<IpAddr>().unwrap()
        );
        assert_eq!(parse(&["--host", "--", "htop"]).command, ["htop"]);
    }

    #[test]
    fn trailing_command() {
        let c = parse(&["--no-browser", "--", "sh", "-c", "exit 3"]);
        assert!(c.no_browser);
        assert_eq!(c.command, ["sh", "-c", "exit 3"]);
        let c = parse(&["htop", "-d", "10"]);
        assert_eq!(c.command, ["htop", "-d", "10"]);
    }

    #[test]
    fn theme_and_font_size() {
        let def = parse(&[]).into_config().unwrap();
        assert_eq!(def.theme.dark.background, "#282c34");
        assert_eq!(def.theme.light.unwrap().background, "#ffffff");

        let cfg = parse(&["--theme", "dracula", "--font-size", "16"])
            .into_config()
            .unwrap();
        assert_eq!(cfg.font_size, 16);
        assert_eq!(cfg.theme.dark.background, "#282a36");
        assert!(cfg.theme.light.is_none());

        let auto = parse(&["--theme", "auto"]).into_config().unwrap();
        assert_eq!(auto.theme.dark.background, "#282c34");
        assert_eq!(auto.theme.light.unwrap().background, "#ffffff");

        assert!(Cli::try_parse_from(["casterm", "--font-size", "2"]).is_err());
        assert!(parse(&["--theme", "nope"]).into_config().is_err());
    }
}

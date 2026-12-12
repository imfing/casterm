use std::process::ExitCode;
use std::time::Duration;

use casterm::cli::Cli;
use casterm::log;
use clap::Parser as _;

/// Bound runtime shutdown; PTY threads are independent of tokio.
const RUNTIME_SHUTDOWN: Duration = Duration::from_secs(1);

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            log::error("error", format_args!("cannot start the async runtime: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let code = runtime.block_on(run());
    runtime.shutdown_timeout(RUNTIME_SHUTDOWN);
    code
}

async fn run() -> ExitCode {
    let cli = Cli::parse();
    let config = match cli.into_config() {
        Ok(c) => c,
        Err(e) => {
            log::error("error", format_args!("{e:#}"));
            return ExitCode::from(2);
        }
    };
    let host = config.host;
    let open_browser = config.open_browser;
    let persist = config.persist;

    let server = match casterm::run(config).await {
        Ok(s) => s,
        Err(e) => {
            log::error("error", format_args!("{e:#}"));
            return ExitCode::FAILURE;
        }
    };

    if !host.is_loopback() {
        log::warn(
            "warn",
            format_args!(
                "listening on {host}:{} (Host allowlist skipped; token is the only gate)",
                server.addr.port()
            ),
        );
    }

    let mode = if !persist { ", no-persist" } else { "" };
    println!("{}", server.url);
    log::info(
        "shell",
        format_args!(
            "{} in {} (TERM={}{mode}; Ctrl+C to stop)",
            server.shell.display_command(),
            server.shell.cwd.display(),
            casterm::pty::TERM
        ),
    );
    if open_browser && let Err(e) = open::that_detached(&server.url) {
        log::warn(
            "warn",
            format_args!("could not open browser ({e}); open the URL above manually"),
        );
    }

    let handle = server.shutdown_handle();
    tokio::spawn(async move {
        shutdown_signal().await;
        handle.shutdown();
        // A second Ctrl+C skips graceful teardown.
        shutdown_signal().await;
        std::process::exit(130);
    });

    match server.wait().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error("error", format_args!("{e:#}"));
            ExitCode::FAILURE
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(windows)]
    let term = async {
        use tokio::signal::windows::{ctrl_break, ctrl_close};
        match (ctrl_break(), ctrl_close()) {
            (Ok(mut brk), Ok(mut close)) => {
                tokio::select! {
                    _ = brk.recv() => {}
                    _ = close.recv() => {}
                }
            }
            _ => std::future::pending().await,
        }
    };
    #[cfg(not(any(unix, windows)))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = term => {}
    }
}

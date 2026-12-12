<h1 align="center">
  <img src="assets/logo.svg" width="96" alt="casterm"/><br/>
  casterm
</h1>

<p align="center">
  <a href="https://github.com/imfing/casterm/releases/latest"><img src="https://img.shields.io/github/v/release/imfing/casterm?display_name=tag" alt="Latest release"/></a>
  <a href="https://github.com/imfing/casterm/actions/workflows/ci.yml"><img src="https://github.com/imfing/casterm/actions/workflows/ci.yml/badge.svg" alt="CI"/></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/imfing/casterm" alt="License"/></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey" alt="Platform: macOS, Linux, Windows"/>
</p>

<p align="center">
  A tiny single-binary utility for casting a local terminal or command to a browser tab, rendered by <a href="https://github.com/ghostty-org/ghostty">libghostty-vt</a> (WebAssembly).
</p>

Handy when you want to keep an eye on a job or TUI alongside your browser tabs, demo a CLI in a browser window, or pop open a quick shell on a remote host over SSH.

- Zero setup: one self-contained binary embedding the server, frontend, `ghostty-vt.wasm`, and Ioskeley Mono Term Nerd Font Mono.
- Faithful terminal rendering via `libghostty-vt`: truecolor, wide characters, Kitty keyboard, SGR mouse, VT selection, OSC 52 clipboard, OSC 8 links, OSC 9;4 progress bars, and notifications.
- Persistent sessions by default with a 256 KB replay buffer, so reloads, dropped SSH tunnels, or a second tab on the same `/?s=<id>` URL reattach seamlessly (`--no-persist` to end shells on tab close).
- Follows your browser's light/dark theme automatically, with 22 built-in palettes, Ghostty theme file support, and an in-browser settings panel.
- Safe local defaults: binds to `127.0.0.1`, gates access with a per-run random token, and enforces `Host`, `Origin`, and port-scoped `HttpOnly; SameSite=Strict` cookies.

```console
$ casterm
http://127.0.0.1:54321/auth/aB3d...
  shell    /bin/zsh in /Users/you/project (TERM=xterm-256color; Ctrl+C to stop)
```

## Installation

```sh
# Homebrew (macOS and Linux)
brew install --cask imfing/tap/casterm

# Cargo (Rust 1.88+)
cargo install --git https://github.com/imfing/casterm --locked
```

Prebuilt binaries for macOS, Linux, and Windows are available from the
[latest GitHub release](https://github.com/imfing/casterm/releases/latest).

## Usage

Each new tab starts a shell in the current directory and assigns it a `/?s=<id>` URL. Sessions stay alive across reloads and reconnects until you `exit` the shell or stop `casterm` with `Ctrl+C` (pass `--no-persist` to kill shells when a tab closes).

```sh
casterm                        # cast a login shell to a browser tab
casterm -- htop                # cast a single command or TUI (e.g. monitoring, demos)
casterm --no-persist           # end shells when the tab closes
casterm --port 3000            # fixed port
casterm --host                 # listen on 0.0.0.0 (e.g. container port mapping)
casterm --no-browser           # print the URL without opening a browser
casterm --theme dracula        # built-in theme, Ghostty theme file, or auto
casterm --font-size 16         # font size in CSS pixels
```

### Remote host (SSH forwarding)

```sh
ssh <host> 'CASTERM_NO_BROWSER=1 nohup casterm --port 3000 > ~/casterm.log 2>&1 &'
ssh <host> 'head -1 ~/casterm.log'          # prints /auth/<token> URL
ssh -N -L 9000:127.0.0.1:3000 <host>        # open http://127.0.0.1:9000/auth/<token>
```

## Command reference

```console
casterm [OPTIONS] [-- COMMAND [ARGS]...]

-H, --host [ADDR]       Listen address (default: 127.0.0.1; bare --host means 0.0.0.0)
-p, --port <PORT>       Listen port (default: $PORT, else a random free port)
    --no-browser        Do not open the browser automatically (also CASTERM_NO_BROWSER=1)
    --no-persist        End shells when the tab closes (also CASTERM_NO_PERSIST=1)
    --theme <NAME|FILE> Built-in theme, Ghostty theme file, "auto", or "light:NAME,dark:NAME"
    --font-size <PX>    Font size in CSS pixels, 4-200 (default: 14)
-h, --help              Print help (--help lists all built-in themes)
-V, --version           Print version and git commit
```

Environment variables:

- `PORT` — default listen port when `--port` is omitted.
- `CASTERM_NO_BROWSER=1` — skip opening the browser automatically.
- `CASTERM_NO_PERSIST=1` — disable persistent sessions by default.
- `CASTERM_SHELL` — shell to spawn when no `COMMAND` is given (defaults to the account login shell).
- `CASTERM_HOSTS` — comma-separated extra allowed `Host` header values (e.g. behind a reverse proxy).

## Themes & settings

By default (`--theme auto`), casterm follows the browser's light/dark scheme (`ghostty-light` / `ghostty`). `--theme` accepts any of the 22 built-in themes (`ghostty`, `ghostty-light`, `catppuccin-mocha`, `catppuccin-latte`, `dracula`, `nord`, `gruvbox-dark`, `gruvbox-light`, `solarized-dark`, `solarized-light`, `tokyo-night`, `tokyo-night-day`, `one-dark`, `one-light`, `github-dark`, `github-light`, `github-dark-high-contrast`, `github-light-high-contrast`, `rose-pine`, `rose-pine-dawn`, `kanagawa`, `everforest-dark`), a Ghostty theme file path, an installed Ghostty theme name, or `light:NAME,dark:NAME`.

You can override a tab's theme in the query string (`/?theme=dracula`, `/?theme=auto:catppuccin`, `/?theme=light:github-light,dark:tokyo-night`), or open the settings panel via `/?settings` (or the bottom-right corner) to configure an adaptive theme pair, fixed theme, font size, cursor style, and notifications per browser.

## Security

- **Loopback by default.** Binds to `127.0.0.1` and enforces a `Host` allowlist (`127.0.0.1`, `localhost`, `*.localhost`, `[::1]`, plus `CASTERM_HOSTS`) to block DNS rebinding.
- **Per-run session cookie.** Opening `/auth/<token>` verifies the random 128-bit base64url token in constant time, sets a port-scoped `HttpOnly; SameSite=Strict` cookie, and redirects (`303`) to `/`.
- **Origin check.** WebSocket upgrades require a valid session cookie and an `Origin` matching `Host`.
- **Non-loopback warning.** Passing `--host` (or any non-loopback address) skips the `Host` allowlist, making the token the only gate over plain HTTP; prefer `ssh -L` on untrusted networks.

## Protocol

<details>
<summary>HTTP and WebSocket wire protocol</summary>

`GET /auth/<token>` sets the session cookie and redirects (`303`) to `/`.

`GET /ws?cols=<COLS>&rows=<ROWS>[&pxw=<PXW>&pxh=<PXH>&cwd=<DIR>&s=<ID>&after=<BYTES>]` opens or reattaches a PTY per WebSocket connection (requires the session cookie):

1. Binary frames carry raw PTY bytes in both directions.
2. Client text frames `"<COLS> <ROWS>"` or `"<COLS> <ROWS> <PXW> <PXH>"` resize the PTY.
3. For persistent sessions (default, keyed by `s=<ID>`), server text frames `"replay <OFFSET> <RESET>"` and `"live"` bracket replayed output so the client suppresses side effects during replay and resumes cleanly at `<OFFSET>`.

</details>

## Development

Requires Rust 1.88+ and Node.js.

```sh
make dev            # debug build (reads web/public from disk on reload)
make check          # tsc, oxlint, cargo fmt, clippy
make test           # frontend + Rust test suites
make build          # release binary in target/release/casterm
make install        # install release binary to ~/.local/bin
make wasm           # fetch latest nightly ghostty-vt.wasm
make fonts          # rebuild assets/fonts/*.woff2
```

## License

[Apache License 2.0](LICENSE). Embedded third-party assets carry their own licenses:

- `libghostty-vt` (`ghostty-vt.wasm`): MIT (`web/public/LICENSE-ghostty.txt`)
- Ioskeley Mono Term Nerd Font Mono: OFL-1.1 / MIT (`assets/fonts/LICENSE.txt`)

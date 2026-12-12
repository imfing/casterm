# casterm

[![CI](https://github.com/imfing/casterm/actions/workflows/ci.yml/badge.svg)](https://github.com/imfing/casterm/actions/workflows/ci.yml)
[![Release](https://github.com/imfing/casterm/actions/workflows/release.yml/badge.svg)](https://github.com/imfing/casterm/actions/workflows/release.yml)

Your local shell in a browser tab, rendered directly by [libghostty-vt](https://github.com/ghostty-org/ghostty) (WebAssembly).

One self-contained binary: the Rust server embeds the TypeScript frontend, `ghostty-vt.wasm`, and Ioskeley Mono Term Nerd Font Mono. It binds to `127.0.0.1` by default and guards sessions with a random per-run token.

```console
$ casterm
http://127.0.0.1:54321/auth/aB3d...
casterm: shell /bin/zsh in /Users/you/project (TERM=xterm-256color; Ctrl+C to stop)
```

Each tab gets a fresh shell in the current directory; closing or reloading the tab ends it unless `--persist` is enabled (which keeps shells alive in memory with a 256 KB replay buffer so reloads, dropped SSH tunnels, or a second tab on the same `/?s=<id>` URL reattach seamlessly).

## Install

**With Homebrew** (macOS & Linux):

```sh
brew install --cask imfing/tap/casterm
```

**From a GitHub release.** Download the archive for your platform from [Releases](https://github.com/imfing/casterm/releases) (`casterm-<target>.tar.gz`, `.zip` on Windows), then:

```sh
tar -xzf casterm-<target>.tar.gz casterm
chmod +x casterm
mv casterm ~/.local/bin/
```

**With Cargo** (Rust 1.88 or newer):

```sh
cargo install --git https://github.com/imfing/casterm
```

## Usage

```sh
casterm                        # login shell in a browser tab on a random free port
casterm --port 3000            # fixed port
casterm --host                 # listen on 0.0.0.0 (e.g. behind a container port mapping)
casterm --no-browser           # print the URL without opening a browser
casterm --persist              # keep shells alive across reloads and dropped connections
casterm --theme auto           # follow the browser's light/dark setting
casterm --theme dracula        # use a built-in theme or Ghostty theme file
casterm --font-size 16         # font size in CSS pixels
casterm -- htop                # run a command instead of the login shell
```

### Options

```
casterm [OPTIONS] [-- COMMAND [ARGS]...]
```

| Flag | Default | Purpose |
| --- | --- | --- |
| `-H, --host [ADDR]` | `127.0.0.1` | Listen address (bare `--host` means `0.0.0.0`) |
| `-p, --port <PORT>` | `$PORT` or random free port | Listen port |
| `--no-browser` | off | Do not open the browser automatically |
| `--persist` | off | Keep shells alive across reloads/reconnects (sessions keyed by `/?s=<id>`) |
| `--theme <NAME\|FILE>` | `auto` | Built-in theme, Ghostty theme file, `auto`, or `light:NAME,dark:NAME` |
| `--font-size <PX>` | `14` | Font size in CSS pixels (`4`–`200`) |
| `[COMMAND]...` | login shell | Command to run instead of the login shell |
| `-h, --help` | | Print help (`--help` lists all built-in themes) |
| `-V, --version` | | Print version and git commit |

### Environment variables

| Env var | Default | Purpose |
| --- | --- | --- |
| `PORT` | random free port | Default listen port when `--port` is omitted |
| `NO_BROWSER` | unset | `1` skips opening the browser |
| `CASTERM_PERSIST` | unset | `1` enables `--persist` by default |
| `CASTERM_SHELL` | account login shell | Shell to spawn when no `COMMAND` is given |
| `CASTERM_HOSTS` | none | Comma-separated extra allowed `Host` header values (e.g. reverse proxy) |

### Remote host (SSH forwarding)

```sh
ssh <host> 'NO_BROWSER=1 nohup casterm --port 3000 > ~/casterm.log 2>&1 &'
ssh <host> 'head -1 ~/casterm.log'          # prints /auth/<token> URL
ssh -N -L 9000:127.0.0.1:3000 <host>        # then open http://127.0.0.1:9000/auth/<token>
```

## Themes

By default (`--theme auto`), casterm follows the browser's light/dark scheme (`ghostty-light` / `ghostty`). `--theme` also accepts any of the 22 built-in themes (`ghostty`, `ghostty-light`, `catppuccin-mocha`, `catppuccin-latte`, `dracula`, `nord`, `gruvbox-dark`, `gruvbox-light`, `solarized-dark`, `solarized-light`, `tokyo-night`, `tokyo-night-day`, `one-dark`, `one-light`, `github-dark`, `github-light`, `github-dark-high-contrast`, `github-light-high-contrast`, `rose-pine`, `rose-pine-dawn`, `kanagawa`, `everforest-dark`), a Ghostty theme file path, an installed Ghostty theme name, or `light:NAME,dark:NAME`.

You can also override a tab's theme in the URL query string (e.g. `/?theme=dracula`, `/?theme=auto:catppuccin`, or `/?theme=light:github-light,dark:tokyo-night`), or open the browser settings panel via `/?settings` (or the bottom-right corner) to choose an adaptive system theme pair, fixed theme, font size, cursor style, and notifications per browser.

## Security

- **Loopback by default.** Binds to `127.0.0.1` and enforces a `Host` allowlist (`127.0.0.1`, `localhost`, `*.localhost`, `[::1]`, plus `CASTERM_HOSTS`) to block DNS rebinding.
- **Per-run session cookie.** Opening `/auth/<token>` verifies the random 128-bit base64url token in constant time, sets a port-scoped `HttpOnly; SameSite=Strict` cookie, and redirects to `/`.
- **Origin check.** WebSocket upgrades require a valid session cookie and an `Origin` matching `Host`.
- **Non-loopback warning.** Passing `--host` (or a non-loopback address) skips the `Host` allowlist, making the token the only gate over plain HTTP; prefer `ssh -L` on untrusted networks.

## Protocol

`GET /auth/<token>` sets the session cookie and redirects (`303`) to `/`.

`GET /ws?cols=<COLS>&rows=<ROWS>[&pxw=<PXW>&pxh=<PXH>&cwd=<DIR>&s=<ID>&after=<BYTES>]` opens or reattaches a PTY per WebSocket connection (requires the session cookie):

1. Binary frames carry raw PTY bytes in both directions.
2. Client text frames `"<COLS> <ROWS>"` or `"<COLS> <ROWS> <PXW> <PXH>"` resize the PTY.
3. Under `--persist`, server text frames `"replay <OFFSET> <RESET>"` and `"live"` bracket replayed output so the client suppresses side effects during replay and resumes cleanly at `<OFFSET>`.

## Development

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

Apache-2.0. Embedded third-party assets carry their own licenses:

- `libghostty-vt` (`ghostty-vt.wasm`): MIT (`web/public/LICENSE-ghostty.txt`)
- Ioskeley Mono Term Nerd Font Mono: OFL-1.1 / MIT (`assets/fonts/LICENSE.txt`)

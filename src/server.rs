//! HTTP server, embedded web/font assets, security checks, and `/ws` PTY bridge.
//!
//! GET /auth/{token}      Sets an HttpOnly SameSite=Strict session cookie and redirects to `/`.
//! GET /ws?cols=C&rows=R  WebSocket, one shell per connection (authenticated by session cookie).
//!                        Optional `&pxw=W&pxh=H&cwd=PATH` set initial pixel size and working dir.
//!                        Binary frames carry raw PTY I/O; text frames (`"COLS ROWS [PXW PXH]"`) resize.

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bytes::{Bytes, BytesMut};
use futures_util::{Sink, SinkExt as _, StreamExt as _};
use rand::TryRng as _;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq as _;
use tokio::net::TcpListener;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::cli::display_host;
use crate::log;
use crate::pty::{PtySession, ShellSpec, WinSize};
use crate::session::{AttachedSession, SessionEvent, SessionStore, valid_session_id};
use crate::themes::{self, ThemeChoice};
use crate::{Config, VERSION};

#[derive(RustEmbed)]
#[folder = "web/public"]
struct Web;

#[derive(RustEmbed)]
#[folder = "assets/fonts"]
struct Fonts;

const INDEX: &str = "index.html";
const CONFIG_PLACEHOLDER: &str = "<!-- casterm:config -->";
const FONT_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

const MAX_FRAME: usize = 256 * 1024;
const DRAIN_GRACE: Duration = Duration::from_millis(500);
const REAP_GRACE: Duration = Duration::from_secs(2);
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
const HTTP_DRAIN: Duration = Duration::from_secs(2);
const MAX_DIM: u16 = 4096;

struct AppState {
    token: String,
    shell: ShellSpec,
    persist: bool,
    sessions: SessionStore,
    next_session: AtomicU64,
    font_size: u16,
    theme: ThemeChoice,
    extra_hosts: Vec<String>,
    any_host: bool,
    shutdown_tx: watch::Sender<bool>,
}

impl AppState {
    fn trigger_shutdown(&self) {
        self.shutdown_tx.send_replace(true);
    }

    fn shutdown_signal(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    /// Blocks DNS rebinding: an attacker's domain resolving to 127.0.0.1 still carries its own
    /// name. Any loopback port is fine so `ssh -L` can forward to a different local port.
    fn host_ok(&self, h: &HeaderMap) -> bool {
        let Some(host) = h.get(header::HOST).and_then(|v| v.to_str().ok()) else {
            return false;
        };
        let name = host_name(host);
        let lower = name.to_ascii_lowercase();
        self.any_host
            || matches!(lower.as_str(), "127.0.0.1" | "localhost" | "[::1]")
            || lower.ends_with(".localhost")
            || self
                .extra_hosts
                .iter()
                .any(|a| a.eq_ignore_ascii_case(host) || a.eq_ignore_ascii_case(name))
    }

    /// Browsers don't apply CORS to WebSockets, so Origin must match Host.
    fn ws_ok(&self, h: &HeaderMap) -> bool {
        let host = h.get(header::HOST).and_then(|v| v.to_str().ok());
        let origin = h.get(header::ORIGIN).and_then(|v| v.to_str().ok());
        let same = match (host, origin) {
            (Some(host), Some(o)) => o
                .strip_prefix("http://")
                .or_else(|| o.strip_prefix("https://"))
                .map(|rest| rest.strip_suffix('/').unwrap_or(rest))
                .is_some_and(|rest| rest.eq_ignore_ascii_case(host)),
            _ => false,
        };
        same && self.host_ok(h)
    }

    fn cookie_ok(&self, h: &HeaderMap) -> bool {
        let name = cookie_name(h);
        h.get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|s| s.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(k, v)| k == name && bool::from(v.as_bytes().ct_eq(self.token.as_bytes())))
    }
}

fn cookie_name(h: &HeaderMap) -> String {
    match h
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(host_port)
    {
        Some(port) => format!("casterm_{port}"),
        None => "casterm".to_owned(),
    }
}

fn host_port(host: &str) -> Option<&str> {
    let rest = host.rfind(']').map(|i| &host[i + 1..]).unwrap_or(host);
    let (_, port) = rest.rsplit_once(':')?;
    (!port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())).then_some(port)
}

fn host_name(host: &str) -> &str {
    if let Some(end) = host.find(']') {
        return &host[..=end];
    }
    match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    }
}

pub struct Server {
    pub addr: SocketAddr,
    pub url: String,
    pub token: String,
    pub shell: ShellSpec,
    state: Arc<AppState>,
    task: JoinHandle<std::io::Result<()>>,
}

#[derive(Clone)]
pub struct ShutdownHandle(Arc<AppState>);

impl ShutdownHandle {
    pub fn shutdown(&self) {
        self.0.trigger_shutdown();
    }
}

impl Server {
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        ShutdownHandle(self.state.clone())
    }

    pub fn shutdown(&self) {
        self.state.trigger_shutdown();
    }

    pub async fn wait(self) -> Result<()> {
        let mut task = self.task;
        let mut stop = self.state.shutdown_signal();
        tokio::select! {
            res = &mut task => res.context("server task panicked")??,
            _ = stop.wait_for(|s| *s) => {
                match tokio::time::timeout(HTTP_DRAIN, &mut task).await {
                    Ok(res) => res.context("server task panicked")??,
                    Err(_) => task.abort(),
                }
            }
        }
        self.state
            .sessions
            .shutdown_all(REAP_GRACE + Duration::from_secs(1))
            .await;
        Ok(())
    }
}

pub async fn run(config: Config) -> Result<Server> {
    let listener = match TcpListener::bind((config.host, config.port)).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => bail!(
            "port {} on {} is already in use; choose another with --port <PORT>",
            config.port,
            config.host
        ),
        Err(e) => {
            return Err(e)
                .with_context(|| format!("cannot listen on {}:{}", config.host, config.port));
        }
    };
    let addr = listener.local_addr()?;
    let token = random_token(16);
    let url = format!(
        "http://{}:{}/auth/{token}",
        display_host(config.host),
        addr.port()
    );
    let shell = ShellSpec::detect(config.command, config.cwd);

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let state = Arc::new(AppState {
        token: token.clone(),
        shell: shell.clone(),
        persist: config.persist,
        sessions: SessionStore::new(DRAIN_GRACE, REAP_GRACE),
        next_session: AtomicU64::new(0),
        font_size: config.font_size,
        theme: config.theme,
        extra_hosts: config.extra_hosts,
        any_host: !config.host.is_loopback(),
        shutdown_tx,
    });

    // woff2 is already compressed; ghostty-vt.wasm shrinks to about a third.
    let compress = CompressionLayer::new()
        .compress_when(SizeAbove::new(1024).and(NotForContentType::const_new("font/")));

    let router = Router::new()
        .route("/", get(index))
        .route("/auth/{token}", get(auth))
        .route("/healthz", get(healthz))
        .route("/themes.json", get(themes_json))
        .route("/fonts/{*path}", get(font_asset))
        .route("/ws", get(ws_handler))
        .fallback_service(get(web_asset).with_state(state.clone()).layer(compress))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .with_state(state.clone());

    // Nagle would hold back keystroke echoes until the previous packet is ACKed.
    let listener = axum::serve::ListenerExt::tap_io(listener, |tcp| {
        let _ = tcp.set_nodelay(true);
    });
    let task = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.wait_for(|s| *s).await;
            })
            .await
    });

    Ok(Server {
        addr,
        url,
        token,
        shell,
        state,
        task,
    })
}

fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    rand::rngs::SysRng
        .try_fill_bytes(&mut buf)
        .expect("OS random number generator failed");
    buf
}

fn random_hex(n: usize) -> String {
    hex(&random_bytes(n))
}

fn random_token(n: usize) -> String {
    base64url(&random_bytes(n))
}

fn base64url(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 3) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[b2 & 0x3f] as char);
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

fn csp(nonce: &str, host: Option<&str>) -> String {
    let ws = host
        .filter(|h| {
            !h.is_empty()
                && h.bytes().all(|b| {
                    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b':' | b'[' | b']')
                })
        })
        .map(|h| format!(" ws://{h} wss://{h}"))
        .unwrap_or_default();
    format!(
        "default-src 'self'; script-src 'self' 'nonce-{nonce}' 'wasm-unsafe-eval'; \
         style-src 'self' 'unsafe-inline'; connect-src 'self'{ws}; font-src 'self'; \
         img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PageConfig<'a> {
    authed: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    persist: bool,
    version: &'static str,
    font_size: u16,
    theme: [&'a str; 19],
    #[serde(skip_serializing_if = "Option::is_none")]
    theme_light: Option<[&'a str; 19]>,
}

async fn auth(
    State(app): State<Arc<AppState>>,
    Path(token): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !app.host_ok(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !bool::from(token.as_bytes().ct_eq(app.token.as_bytes())) {
        log::warn("auth", format_args!("rejected (invalid token)"));
        return (
            StatusCode::FORBIDDEN,
            [(header::CACHE_CONTROL, "no-store")],
            "invalid token; open the URL printed by casterm\n",
        )
            .into_response();
    }
    let cookie = format!(
        "{}={}; HttpOnly; SameSite=Strict; Path=/",
        cookie_name(&headers),
        app.token
    );
    let dest = match uri.query() {
        Some(q) if !q.is_empty() => format!("/?{q}"),
        _ => "/".to_owned(),
    };
    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, dest),
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
    )
        .into_response()
}

async fn healthz(State(app): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !app.host_ok(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    "ok".into_response()
}

async fn themes_json(State(app): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !app.host_ok(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    static JSON: LazyLock<String> =
        LazyLock::new(|| serde_json::to_string(&themes::BUILTINS).expect("themes serialize"));
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        JSON.as_str(),
    )
        .into_response()
}

async fn index(State(app): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !app.host_ok(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(file) = Web::get(INDEX) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "index.html missing\n").into_response();
    };
    let page = PageConfig {
        authed: app.cookie_ok(&headers),
        persist: app.persist,
        version: VERSION,
        font_size: app.font_size,
        theme: app.theme.dark.to_array(),
        theme_light: app.theme.light.as_ref().map(|t| t.to_array()),
    };
    let json = script_safe_json(&serde_json::to_string(&page).expect("page config serializes"));
    let nonce = random_hex(16);
    let script = format!("<script nonce=\"{nonce}\">window.__CASTERM__ = {json};</script>");
    let html = String::from_utf8_lossy(&file.data).replacen(CONFIG_PLACEHOLDER, &script, 1);

    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::CONTENT_SECURITY_POLICY, csp(&nonce, host)),
        ],
        html,
    )
        .into_response()
}

async fn font_asset(
    State(app): State<Arc<AppState>>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !app.host_ok(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(file) = Fonts::get(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    serve_embedded(&path, file, FONT_CACHE_CONTROL, &headers)
}

async fn web_asset(State(app): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    if !app.host_ok(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let path = uri.path().trim_start_matches('/');
    if path.is_empty() || path == INDEX {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(file) = Web::get(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    serve_embedded(path, file, "no-cache", &headers)
}

fn serve_embedded(
    path: &str,
    file: rust_embed::EmbeddedFile,
    cache_control: &'static str,
    req_headers: &HeaderMap,
) -> Response {
    let etag = format!("\"{}\"", hex(&file.metadata.sha256_hash()[..16]));
    let cache = [
        (header::ETAG, etag.clone()),
        (header::CACHE_CONTROL, cache_control.into()),
    ];
    if req_headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == etag.as_bytes())
    {
        return (StatusCode::NOT_MODIFIED, cache).into_response();
    }
    // WebAssembly.instantiateStreaming requires application/wasm.
    let mime = match path.rsplit('.').next() {
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    ([(header::CONTENT_TYPE, mime)], cache, file.data).into_response()
}

fn script_safe_json(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn parse_size<'a>(mut it: impl Iterator<Item = &'a str>) -> Option<WinSize> {
    let cols: u16 = it.next()?.parse().ok()?;
    let rows: u16 = it.next()?.parse().ok()?;
    if cols == 0 || rows == 0 {
        return None;
    }
    let (pxw, pxh) = match (it.next(), it.next(), it.next()) {
        (None, None, None) => (0, 0),
        (Some(w), Some(h), None) => (w.parse().ok()?, h.parse().ok()?),
        _ => return None,
    };
    Some(WinSize::with_pixels(
        cols.min(MAX_DIM),
        rows.min(MAX_DIM),
        pxw,
        pxh,
    ))
}

#[derive(Deserialize)]
struct WsQuery {
    cols: u16,
    rows: u16,
    #[serde(default)]
    pxw: u16,
    #[serde(default)]
    pxh: u16,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    s: Option<String>,
    #[serde(default)]
    after: u64,
}

async fn ws_handler(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<WsQuery>, QueryRejection>,
    up: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    if !app.ws_ok(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !app.cookie_ok(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(Query(WsQuery {
        cols,
        rows,
        pxw,
        pxh,
        cwd,
        s,
        after,
    })) = query
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if cols == 0 || rows == 0 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(ref sid) = s
        && !valid_session_id(sid)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let size = WinSize::with_pixels(cols.min(MAX_DIM), rows.min(MAX_DIM), pxw, pxh);
    let up = match up {
        Ok(up) => up,
        Err(rejection) => return rejection.into_response(),
    };
    up.on_upgrade(move |mut sock| async move {
        let res = match (app.persist, s) {
            (true, Some(sid)) => {
                run_persistent_session(&app, &mut sock, &sid, size, after, cwd).await
            }
            _ => run_session(&app, &mut sock, size, cwd).await,
        };
        if let Err(e) = res {
            let _ = sock
                .send(Message::Close(Some(CloseFrame {
                    code: close_code::ERROR,
                    reason: Utf8Bytes::from(e.to_string()),
                })))
                .await;
        }
    })
}

fn resolve_spec(app: &AppState, cwd: Option<String>) -> ShellSpec {
    let mut spec = app.shell.clone();
    if let Some(dir) = cwd.filter(|d| !d.is_empty()) {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            spec.cwd = path;
        }
    }
    spec
}

async fn run_session(
    app: &AppState,
    sock: &mut WebSocket,
    size: WinSize,
    cwd: Option<String>,
) -> Result<()> {
    let spec = resolve_spec(app, cwd);
    let mut pty = tokio::task::spawn_blocking(move || PtySession::spawn(&spec, size))
        .await
        .context("spawn task panicked")??;

    let id = app.next_session.fetch_add(1, Ordering::Relaxed) + 1;
    log::info(
        "session",
        format_args!("#{id} opened ({}x{})", size.cols, size.rows),
    );

    let mut shutdown = app.shutdown_signal();
    let outcome = session_loop(sock, &mut pty, &mut shutdown).await;
    match outcome {
        Outcome::Exited(code) => log::dim("close", format_args!("#{id} (exited, code={code})")),
        Outcome::ClientGone => log::dim("close", format_args!("#{id} (client disconnected)")),
        Outcome::Shutdown => log::dim("close", format_args!("#{id} (shutdown)")),
    }
    close_ws(sock, outcome).await;

    pty.terminate(REAP_GRACE).await;
    Ok(())
}

async fn run_persistent_session(
    app: &AppState,
    sock: &mut WebSocket,
    sid: &str,
    size: WinSize,
    after: u64,
    cwd: Option<String>,
) -> Result<()> {
    let spec = resolve_spec(app, cwd);
    let mut attached = app
        .sessions
        .attach_or_spawn(sid, spec, size, after, app.shutdown_signal())
        .await?;

    if !attached.reattached {
        log::info(
            "session",
            format_args!("{sid} created ({}x{})", size.cols, size.rows),
        );
    } else {
        log::info(
            "attach",
            format_args!(
                "{sid} ({}x{}, clients={}, replay={})",
                size.cols,
                size.rows,
                attached.clients,
                fmt_bytes(attached.replay.data.len())
            ),
        );
    }

    let mut shutdown = app.shutdown_signal();
    let outcome = persistent_session_loop(sock, &mut attached, &mut shutdown).await;
    let session = attached.session.clone();
    drop(attached);

    match outcome {
        Outcome::Exited(_) => app.sessions.remove_if_exited(sid, &session),
        Outcome::ClientGone => {
            let left = session.detach();
            log::dim("detach", format_args!("{sid} (clients={left})"));
        }
        Outcome::Shutdown => {}
    }
    close_ws(sock, outcome).await;
    Ok(())
}

fn fmt_bytes(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else {
        format!("{:.1} KiB", n as f64 / 1024.0)
    }
}

async fn close_ws(sock: &mut WebSocket, outcome: Outcome) {
    match outcome {
        Outcome::Exited(_) => {
            let _ = sock
                .send(Message::Close(Some(CloseFrame {
                    code: close_code::NORMAL,
                    reason: Utf8Bytes::from_static("exited"),
                })))
                .await;
        }
        Outcome::Shutdown => {
            let _ = sock
                .send(Message::Close(Some(CloseFrame {
                    code: close_code::AWAY,
                    reason: Utf8Bytes::from_static("server shutting down"),
                })))
                .await;
        }
        Outcome::ClientGone => {}
    }
}

async fn persistent_session_loop(
    socket: &mut WebSocket,
    attached: &mut AttachedSession,
    shutdown: &mut watch::Receiver<bool>,
) -> Outcome {
    let (mut sink, mut stream) = socket.split();

    if !attached.replay.data.is_empty() || attached.replay.reset || attached.reattached {
        let reset_flag = u8::from(attached.replay.reset);
        let header = format!("replay {} {reset_flag}", attached.replay.offset);
        if let Err(outcome) = send(&mut sink, Message::Text(header.into()), shutdown).await {
            return outcome;
        }
        for chunk in attached.replay.data.chunks(MAX_FRAME) {
            if let Err(outcome) = send(
                &mut sink,
                Message::Binary(attached.replay.data.slice_ref(chunk)),
                shutdown,
            )
            .await
            {
                return outcome;
            }
        }
    }
    if let Err(outcome) = send(&mut sink, Message::Text("live".into()), shutdown).await {
        return outcome;
    }

    if attached.already_exited {
        return Outcome::Exited(0);
    }

    let input = attached.session.input();
    let mut pending_input: Option<Bytes> = None;

    loop {
        tokio::select! {
            () = stopped(shutdown) => break Outcome::Shutdown,

            ev = attached.rx.recv() => match ev {
                Some(SessionEvent::Data(frame)) => {
                    if let Err(outcome) = send(&mut sink, Message::Binary(frame), shutdown).await {
                        break outcome;
                    }
                }
                Some(SessionEvent::Exited) => break Outcome::Exited(0),
                Some(SessionEvent::Shutdown) => break Outcome::Shutdown,
                None => break Outcome::ClientGone,
            },

            permit = input.reserve(), if pending_input.is_some() => {
                if let (Ok(permit), Some(data)) = (permit, pending_input.take()) {
                    permit.send(data);
                }
            }

            msg = stream.next(), if pending_input.is_none() => match msg {
                Some(Ok(Message::Binary(data))) => {
                    if let Err(TrySendError::Full(data)) = input.try_send(data) {
                        pending_input = Some(data);
                    }
                }
                Some(Ok(Message::Text(text))) => {
                    if let Some(size) = parse_size(text.split_whitespace()) {
                        attached.session.resize(size);
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => break Outcome::ClientGone,
            }
        }
    }
}

enum Outcome {
    Exited(u32),
    ClientGone,
    Shutdown,
}

async fn session_loop(
    socket: &mut WebSocket,
    pty: &mut PtySession,
    shutdown: &mut watch::Receiver<bool>,
) -> Outcome {
    let input = pty.input();
    let mut pending_input: Option<Bytes> = None;
    let (mut sink, mut stream) = socket.split();
    let mut exit_code: Option<u32> = None;
    let mut output_done = false;
    let drain_deadline = tokio::time::sleep(Duration::MAX);
    tokio::pin!(drain_deadline);

    loop {
        if let Some(code) = exit_code
            && output_done
        {
            break Outcome::Exited(code);
        }
        tokio::select! {
            () = stopped(shutdown) => break Outcome::Shutdown,

            chunk = pty.output.recv(), if !output_done => match chunk {
                Some(first) => {
                    let frame = coalesce(first, &mut pty.output);
                    if let Err(outcome) = send(&mut sink, Message::Binary(frame), shutdown).await {
                        break outcome;
                    }
                }
                None => output_done = true,
            },

            code = pty.exit.wait(), if exit_code.is_none() => {
                exit_code = Some(code);
                drain_deadline.as_mut().reset(tokio::time::Instant::now() + DRAIN_GRACE);
            }

            () = &mut drain_deadline, if exit_code.is_some() && !output_done => {
                output_done = true;
            }

            permit = input.reserve(), if pending_input.is_some() => {
                if let (Ok(permit), Some(data)) = (permit, pending_input.take()) {
                    permit.send(data);
                }
            }

            msg = stream.next(), if pending_input.is_none() => match msg {
                Some(Ok(Message::Binary(data))) => {
                    if let Err(TrySendError::Full(data)) = input.try_send(data) {
                        pending_input = Some(data);
                    }
                }
                Some(Ok(Message::Text(text))) => {
                    if let Some(size) = parse_size(text.split_whitespace()) {
                        let _ = pty.resize(size);
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => break Outcome::ClientGone,
            }
        }
    }
}

async fn stopped(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|stop| *stop).await;
}

async fn send<S>(
    sink: &mut S,
    msg: Message,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<(), Outcome>
where
    S: Sink<Message> + Unpin,
{
    tokio::select! {
        res = tokio::time::timeout(SEND_TIMEOUT, sink.send(msg)) => match res {
            Ok(Ok(())) => Ok(()),
            _ => Err(Outcome::ClientGone),
        },
        () = stopped(shutdown) => Err(Outcome::Shutdown),
    }
}

fn coalesce(first: Bytes, rx: &mut tokio::sync::mpsc::Receiver<Bytes>) -> Bytes {
    let mut len = first.len();
    let mut chunks = Vec::new();
    while len < MAX_FRAME {
        let Ok(next) = rx.try_recv() else { break };
        len += next.len();
        chunks.push(next);
    }
    if chunks.is_empty() {
        return first;
    }
    let mut buf = BytesMut::with_capacity(len);
    buf.extend_from_slice(&first);
    for chunk in &chunks {
        buf.extend_from_slice(chunk);
    }
    buf.freeze()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_name_and_port_parse_ipv4_and_ipv6() {
        assert_eq!(host_name("127.0.0.1:7681"), "127.0.0.1");
        assert_eq!(host_name("localhost:3000"), "localhost");
        assert_eq!(host_name("localhost"), "localhost");
        assert_eq!(host_name("[::1]:8080"), "[::1]");
        assert_eq!(host_name("[::1]"), "[::1]");
        assert_eq!(host_name("evil.com:9000"), "evil.com");
        assert_eq!(host_port("127.0.0.1:7681"), Some("7681"));
        assert_eq!(host_port("[::1]:8080"), Some("8080"));
        assert_eq!(host_port("[::1]"), None);
        assert_eq!(host_port("localhost"), None);
    }

    #[test]
    fn base64url_encodes_without_padding() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff, 0xbf]), "-_-_");
        assert_eq!(random_token(16).len(), 22);
    }

    #[test]
    fn parse_size_validates_bounds() {
        assert_eq!(
            parse_size("80 24".split_whitespace()),
            Some(WinSize::cells(80, 24))
        );
        assert_eq!(
            parse_size("80 24 720 432".split_whitespace()),
            Some(WinSize::with_pixels(80, 24, 720, 432))
        );
        assert_eq!(
            parse_size("9999 5000".split_whitespace()),
            Some(WinSize::cells(MAX_DIM, MAX_DIM))
        );
        assert_eq!(parse_size("80 24 720".split_whitespace()), None);
        assert_eq!(parse_size("80 24 720 432 1".split_whitespace()), None);
        assert_eq!(parse_size("80 24 a b".split_whitespace()), None);
        assert_eq!(parse_size("0 24".split_whitespace()), None);
        assert_eq!(parse_size("80".split_whitespace()), None);
        assert_eq!(parse_size("a b".split_whitespace()), None);
    }

    #[test]
    fn assets_are_embedded() {
        let index = Web::get(INDEX).expect("index.html");
        let html = String::from_utf8_lossy(&index.data);
        assert!(html.contains(CONFIG_PLACEHOLDER));
        assert!(Web::get("app.js").is_some(), "app.js missing; build web/");
        let wasm = Web::get("ghostty-vt.wasm").expect("ghostty-vt.wasm");
        assert_eq!(&wasm.data[..4], b"\0asm");
        for face in ["regular", "bold", "italic", "bold-italic", "symbols"] {
            let name = format!("{face}.woff2");
            let f = Fonts::get(&name)
                .unwrap_or_else(|| panic!("{name} missing; run scripts/fetch-fonts.sh"));
            assert_eq!(&f.data[..4], b"wOF2", "{name}");
            assert!(html.contains(&format!("fonts/{name}?v=")), "{name}");
        }
    }
}

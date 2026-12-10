//! End-to-end WebSocket + PTY tests.

use std::time::Duration;

#[cfg(unix)]
use bytes::Bytes;
use casterm::cli::Cli;
use clap::Parser as _;
#[cfg(unix)]
use futures_util::SinkExt as _;
use futures_util::StreamExt as _;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const DEADLINE: Duration = Duration::from_secs(10);

fn script(unix: &'static str, windows: &'static str) -> [&'static str; 3] {
    if cfg!(windows) {
        ["cmd", "/c", windows]
    } else {
        ["sh", "-c", unix]
    }
}

async fn start(command: &[&str]) -> casterm::Server {
    let mut args = vec!["casterm", "--port", "0", "--no-browser", "--"];
    args.extend_from_slice(command);
    let config = Cli::try_parse_from(args).unwrap().into_config().unwrap();
    casterm::run(config).await.unwrap()
}

async fn connect_query(server: &casterm::Server, query: &str) -> Ws {
    let port = server.addr.port();
    let host = format!("127.0.0.1:{port}");
    let mut req = format!("ws://{host}/ws?{query}")
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("Origin", format!("http://{host}").parse().unwrap());
    req.headers_mut().insert(
        "Cookie",
        format!("casterm_{port}={}", server.token).parse().unwrap(),
    );
    connect_async(req).await.expect("ws connect").0
}

async fn connect(server: &casterm::Server, cols: u16, rows: u16) -> Ws {
    connect_query(server, &format!("cols={cols}&rows={rows}")).await
}

async fn read_until(ws: &mut Ws, buf: &mut Vec<u8>, needle: &str) {
    timeout(DEADLINE, async {
        while !String::from_utf8_lossy(buf).contains(needle) {
            match ws.next().await {
                Some(Ok(Message::Binary(b))) => buf.extend_from_slice(&b),
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(e)) => panic!("ws error: {e}"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "timed out waiting for {needle:?}; output so far: {:?}",
            String::from_utf8_lossy(buf)
        )
    });
}

#[tokio::test]
async fn output_and_clean_exit() {
    let server = start(&script("printf hello-casterm", "echo hello-casterm")).await;
    let mut ws = connect(&server, 100, 30).await;
    let mut out = Vec::new();
    let mut close_code = None;
    timeout(DEADLINE, async {
        while let Some(msg) = ws.next().await {
            match msg.unwrap() {
                Message::Binary(b) => out.extend_from_slice(&b),
                Message::Close(Some(cf)) => {
                    close_code = Some(u16::from(cf.code));
                    break;
                }
                Message::Close(None) => break,
                _ => {}
            }
        }
    })
    .await
    .expect("session completes");

    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("hello-casterm"), "output was {text:?}");
    assert_eq!(close_code, Some(1000));
    server.shutdown();
    server.wait().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn input_echo_and_resize() {
    let server = start(&[
        "sh",
        "-c",
        "stty -echo; echo ready; read line; echo \"got:$line\"; stty size",
    ])
    .await;
    let mut ws = connect(&server, 80, 24).await;
    let mut out = Vec::new();
    read_until(&mut ws, &mut out, "ready").await;

    ws.send(Message::Text("132 45 1056 720".into()))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    ws.send(Message::Binary(Bytes::from_static(b"ping\n")))
        .await
        .unwrap();

    read_until(&mut ws, &mut out, "45 132").await;
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("got:ping"), "{text:?}");
    assert!(text.contains("45 132"), "{text:?}");

    server.shutdown();
    server.wait().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn ws_cwd_and_pixel_params_start_shell_in_requested_dir() {
    let dir = std::env::temp_dir().canonicalize().unwrap();
    let server = start(&["sh", "-c", "pwd -P"]).await;
    let mut ws = connect_query(
        &server,
        &format!("cols=80&rows=24&pxw=720&pxh=432&cwd={}", dir.display()),
    )
    .await;
    let mut out = Vec::new();
    read_until(&mut ws, &mut out, &dir.to_string_lossy()).await;

    server.shutdown();
    server.wait().await.unwrap();
}

#[tokio::test]
async fn server_shutdown_closes_ws_with_going_away() {
    let server = start(&script(
        "echo alive; sleep 30",
        "echo alive & timeout /t 30",
    ))
    .await;
    let mut ws = connect(&server, 80, 24).await;
    let mut out = Vec::new();
    read_until(&mut ws, &mut out, "alive").await;

    server.shutdown();
    let code = timeout(DEADLINE, async {
        while let Some(msg) = ws.next().await {
            if let Ok(Message::Close(Some(cf))) = msg {
                return Some(u16::from(cf.code));
            }
        }
        None
    })
    .await
    .expect("close frame on shutdown");
    assert_eq!(code, Some(1001));
    timeout(DEADLINE, server.wait()).await.unwrap().unwrap();
}

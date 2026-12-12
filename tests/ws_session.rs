//! End-to-end WebSocket + PTY tests.

use std::time::Duration;

use bytes::Bytes;
use casterm::cli::Cli;
use clap::Parser as _;
use futures_util::{SinkExt as _, StreamExt as _};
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

async fn start_with(extra: &[&str], command: &[&str]) -> casterm::Server {
    let mut args = vec!["casterm", "--port", "0", "--no-browser"];
    args.extend_from_slice(extra);
    args.push("--");
    args.extend_from_slice(command);
    let config = Cli::try_parse_from(args).unwrap().into_config().unwrap();
    casterm::run(config).await.unwrap()
}

async fn start(command: &[&str]) -> casterm::Server {
    start_with(&[], command).await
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

/// Windows ConPTY sends DSR (`ESC [ 6 n`) on startup and waits for a CPR reply
/// before flushing child output; in production `libghostty-vt` answers automatically.
async fn reply_if_dsr(ws: &mut Ws, chunk: &[u8]) {
    if chunk.windows(4).any(|w| w == b"\x1b[6n") {
        let _ = ws
            .send(Message::Binary(Bytes::from_static(b"\x1b[1;1R")))
            .await;
    }
}

async fn read_until(ws: &mut Ws, buf: &mut Vec<u8>, needle: &str) {
    timeout(DEADLINE, async {
        while !String::from_utf8_lossy(buf).contains(needle) {
            match ws.next().await {
                Some(Ok(Message::Binary(b))) => {
                    reply_if_dsr(ws, &b).await;
                    buf.extend_from_slice(&b);
                }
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
                Message::Binary(b) => {
                    reply_if_dsr(&mut ws, &b).await;
                    out.extend_from_slice(&b);
                }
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

#[cfg(unix)]
#[tokio::test]
async fn persist_reattaches_with_replay_incremental_and_multi_client() {
    let server = start(&[
        "sh",
        "-c",
        "stty -echo; echo first-line; read a; echo got-a:$a; read b; echo got-b:$b",
    ])
    .await;

    // 1. First client attaches, reads initial output, then detaches.
    let mut c1 = connect_query(&server, "cols=80&rows=24&s=work").await;
    let mut out1 = Vec::new();
    read_until(&mut c1, &mut out1, "first-line").await;
    let seen_after_c1 = out1.len();
    drop(c1);

    // 2. Full reload reattach (after=0) receives replay framing + prior output and drives the same shell.
    let mut c2 = connect_query(&server, "cols=80&rows=24&s=work").await;
    let mut controls2 = Vec::new();
    let mut out2 = Vec::new();
    timeout(DEADLINE, async {
        while !controls2.iter().any(|m| m == "live") {
            match c2.next().await.unwrap().unwrap() {
                Message::Text(t) => controls2.push(t.to_string()),
                Message::Binary(b) => out2.extend_from_slice(&b),
                _ => {}
            }
        }
    })
    .await
    .expect("c2 replay and live");
    assert_eq!(controls2[0], "replay 0 0");
    assert_eq!(controls2[1], "live");
    assert!(String::from_utf8_lossy(&out2).contains("first-line"));

    c2.send(Message::Binary(Bytes::from_static(b"alpha\n")))
        .await
        .unwrap();
    read_until(&mut c2, &mut out2, "got-a:alpha").await;

    // 3. Multi-client + incremental attach: c3 joins concurrently at c1's offset and only gets missed bytes.
    let mut c3 = connect_query(
        &server,
        &format!("cols=80&rows=24&s=work&after={seen_after_c1}"),
    )
    .await;
    let mut controls3 = Vec::new();
    let mut out3 = Vec::new();
    timeout(DEADLINE, async {
        while !controls3.iter().any(|m| m == "live") {
            match c3.next().await.unwrap().unwrap() {
                Message::Text(t) => controls3.push(t.to_string()),
                Message::Binary(b) => out3.extend_from_slice(&b),
                _ => {}
            }
        }
    })
    .await
    .expect("c3 incremental replay");
    assert_eq!(controls3[0], format!("replay {seen_after_c1} 0"));
    assert_eq!(controls3[1], "live");
    let text3 = String::from_utf8_lossy(&out3);
    assert!(
        !text3.contains("first-line"),
        "should not replay already-seen bytes: {text3:?}"
    );
    assert!(
        text3.contains("got-a:alpha"),
        "missing missed bytes: {text3:?}"
    );

    // 4. Both c2 and c3 receive live output simultaneously when c3 sends input.
    c3.send(Message::Binary(Bytes::from_static(b"beta\n")))
        .await
        .unwrap();
    read_until(&mut c2, &mut out2, "got-b:beta").await;
    read_until(&mut c3, &mut out3, "got-b:beta").await;

    server.shutdown();
    timeout(DEADLINE, server.wait()).await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn persist_delivers_final_output_if_shell_exits_while_detached() {
    let server = start(&[
        "sh",
        "-c",
        "echo started; sleep 0.25; echo finished-while-away",
    ])
    .await;

    let mut c1 = connect_query(&server, "cols=80&rows=24&s=job").await;
    let mut out1 = Vec::new();
    read_until(&mut c1, &mut out1, "started").await;
    drop(c1);

    // Let the command finish while nobody is attached.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let mut c2 = connect_query(&server, "cols=80&rows=24&s=job").await;
    let mut out2 = Vec::new();
    let mut close_code = None;
    timeout(DEADLINE, async {
        while let Some(msg) = c2.next().await {
            match msg.unwrap() {
                Message::Binary(b) => out2.extend_from_slice(&b),
                Message::Close(Some(cf)) => {
                    close_code = Some(u16::from(cf.code));
                    break;
                }
                _ => {}
            }
        }
    })
    .await
    .expect("c2 sees exit");
    let text2 = String::from_utf8_lossy(&out2);
    assert!(text2.contains("finished-while-away"), "{text2:?}");
    assert_eq!(close_code, Some(1000));

    // Reconnecting after observing exit starts a fresh shell.
    let mut c3 = connect_query(&server, "cols=80&rows=24&s=job").await;
    let mut out3 = Vec::new();
    read_until(&mut c3, &mut out3, "started").await;

    server.shutdown();
    timeout(DEADLINE, server.wait()).await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn no_persist_ends_session_on_disconnect() {
    let server = start_with(
        &["--no-persist"],
        &["sh", "-c", "stty -echo; echo pid=$$; read _"],
    )
    .await;

    let mut c1 = connect_query(&server, "cols=80&rows=24&s=ephem").await;
    let mut out1 = Vec::new();
    read_until(&mut c1, &mut out1, "pid=").await;
    drop(c1);

    // Reconnecting with the same `s` ID spawns a fresh process rather than reattaching.
    let mut c2 = connect_query(&server, "cols=80&rows=24&s=ephem").await;
    let mut out2 = Vec::new();
    read_until(&mut c2, &mut out2, "pid=").await;
    assert_ne!(
        String::from_utf8_lossy(&out1).trim(),
        String::from_utf8_lossy(&out2).trim()
    );

    server.shutdown();
    timeout(DEADLINE, server.wait()).await.unwrap().unwrap();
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

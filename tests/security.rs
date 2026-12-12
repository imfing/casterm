//! Host/Origin, `/auth/{token}`, and WebSocket cookie/size security tests.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use casterm::cli::Cli;
use clap::Parser as _;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;

const DEADLINE: Duration = Duration::from_secs(10);

async fn start(extra: &[&str], extra_hosts: Vec<String>) -> casterm::Server {
    let mut args = vec!["casterm", "--port", "0", "--no-browser"];
    args.extend_from_slice(extra);
    let mut config = Cli::try_parse_from(args).unwrap().into_config().unwrap();
    config.extra_hosts = extra_hosts;
    casterm::run(config).await.unwrap()
}

async fn stop(server: casterm::Server) {
    server.shutdown();
    timeout(DEADLINE, server.wait()).await.unwrap().unwrap();
}

async fn raw_get(server: &casterm::Server, path: &str, host: &str, extra: &[(&str, &str)]) -> u16 {
    let addr = match server.addr {
        SocketAddr::V4(a) if a.ip().is_unspecified() => {
            SocketAddr::from((Ipv4Addr::LOCALHOST, a.port()))
        }
        SocketAddr::V6(a) if a.ip().is_unspecified() => {
            SocketAddr::from((Ipv6Addr::LOCALHOST, a.port()))
        }
        other => other,
    };
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let has_connection = extra
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("connection"));
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n");
    if !has_connection {
        req.push_str("Connection: close\r\n");
    }
    for (k, v) in extra {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut line = String::new();
    timeout(DEADLINE, BufReader::new(stream).read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    line.split(' ').nth(1).unwrap().parse().unwrap()
}

const UPGRADE: [(&str, &str); 4] = [
    ("Upgrade", "websocket"),
    ("Connection", "Upgrade"),
    ("Sec-WebSocket-Version", "13"),
    ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="),
];

#[tokio::test]
async fn foreign_host_is_forbidden() {
    let server = start(&[], vec![]).await;
    let port = server.addr.port();
    let auth_path = format!("/auth/{}", server.token);

    for path in ["/", "/healthz", "/app.js", "/ws", &auth_path] {
        for host in [
            "evil.com",
            &format!("evil.com:{port}"),
            "localhost.evil.com",
        ] {
            let status = raw_get(&server, path, host, &UPGRADE).await;
            assert_eq!(status, 403, "{path} with Host {host}");
        }
    }

    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        "localhost".to_owned(),
        format!("app.localhost:{port}"),
        format!("[::1]:{port}"),
    ] {
        assert_eq!(
            raw_get(&server, "/healthz", &host, &[]).await,
            200,
            "{host}"
        );
    }
    stop(server).await;
}

#[tokio::test]
async fn extra_hosts_and_any_host_allow_custom_names() {
    let server = start(&[], vec!["term.example.com".into()]).await;
    assert_eq!(
        raw_get(&server, "/healthz", "term.example.com", &[]).await,
        200
    );
    assert_eq!(
        raw_get(&server, "/healthz", "term.example.com:8443", &[]).await,
        200
    );
    assert_eq!(
        raw_get(&server, "/healthz", "other.example.com", &[]).await,
        403
    );
    stop(server).await;

    let server = start(&["--host"], vec![]).await;
    assert_eq!(
        raw_get(&server, "/healthz", "anything.example.com", &[]).await,
        200
    );
    stop(server).await;
}

#[tokio::test]
async fn ws_requires_matching_origin() {
    let server = start(&[], vec![]).await;
    let host = format!("127.0.0.1:{}", server.addr.port());

    assert_eq!(
        raw_get(&server, "/ws?cols=80&rows=24", &host, &UPGRADE).await,
        403
    );

    let mut headers = UPGRADE.to_vec();
    headers.push(("Origin", "http://evil.com"));
    assert_eq!(
        raw_get(&server, "/ws?cols=80&rows=24", &host, &headers).await,
        403
    );

    stop(server).await;
}

#[tokio::test]
async fn auth_and_ws_reject_bad_cookie_and_bad_size() {
    let server = start(&[], vec![]).await;
    let port = server.addr.port();
    let host = format!("127.0.0.1:{port}");
    let origin = format!("http://{host}");
    let good_cookie = format!("casterm_{port}={}", server.token);
    let wrong_port_cookie = format!("casterm_9999={}", server.token);
    let bad_cookie = format!("casterm_{port}=wrong-token");

    assert_eq!(raw_get(&server, "/auth/wrong-token", &host, &[]).await, 403);
    assert_eq!(
        raw_get(&server, &format!("/auth/{}", server.token), &host, &[]).await,
        303
    );

    fn ws_headers<'a>(origin: &'a str, cookie: Option<&'a str>) -> Vec<(&'static str, &'a str)> {
        let mut h = UPGRADE.to_vec();
        h.push(("Origin", origin));
        if let Some(c) = cookie {
            h.push(("Cookie", c));
        }
        h
    }

    assert_eq!(
        raw_get(
            &server,
            "/ws?cols=80&rows=24",
            &host,
            &ws_headers(&origin, None)
        )
        .await,
        401
    );
    assert_eq!(
        raw_get(
            &server,
            "/ws?cols=80&rows=24",
            &host,
            &ws_headers(&origin, Some(&bad_cookie))
        )
        .await,
        401
    );
    assert_eq!(
        raw_get(
            &server,
            "/ws?cols=80&rows=24",
            &host,
            &ws_headers(&origin, Some(&wrong_port_cookie))
        )
        .await,
        401
    );

    for bad_path in [
        "/ws",
        "/ws?cols=0&rows=24",
        "/ws?cols=80&rows=nope",
        "/ws?cols=80&rows=24&s=../bad",
    ] {
        assert_eq!(
            raw_get(
                &server,
                bad_path,
                &host,
                &ws_headers(&origin, Some(&good_cookie))
            )
            .await,
            400,
            "{bad_path}"
        );
    }

    stop(server).await;
}

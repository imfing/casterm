//! HTTP asset serving, config injection, caching, compression and CSP headers.

use std::time::Duration;

use casterm::cli::Cli;
use clap::Parser as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout;

const DEADLINE: Duration = Duration::from_secs(10);

async fn start(extra: &[&str]) -> casterm::Server {
    let mut args = vec!["casterm", "--port", "0", "--no-browser"];
    args.extend_from_slice(extra);
    let config = Cli::try_parse_from(args).unwrap().into_config().unwrap();
    casterm::run(config).await.unwrap()
}

async fn stop(server: casterm::Server) {
    server.shutdown();
    timeout(DEADLINE, server.wait()).await.unwrap().unwrap();
}

async fn http_get(
    server: &casterm::Server,
    path: &str,
    extra: &[(&str, &str)],
) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(server.addr).await.unwrap();
    let host = format!("127.0.0.1:{}", server.addr.port());
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (k, v) in extra {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    timeout(DEADLINE, stream.read_to_end(&mut raw))
        .await
        .unwrap()
        .unwrap();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http header separator");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head, raw[split + 4..].to_vec())
}

fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

#[tokio::test]
async fn index_injects_config_and_security_headers() {
    let server = start(&["--theme", "auto", "--font-size", "16"]).await;
    let (status, head, body) = http_get(&server, "/", &[]).await;
    let body = String::from_utf8(body).unwrap();

    assert_eq!(status, 200);
    assert_eq!(header_value(&head, "cache-control"), Some("no-store"));
    assert_eq!(
        header_value(&head, "x-content-type-options"),
        Some("nosniff")
    );
    assert_eq!(header_value(&head, "referrer-policy"), Some("no-referrer"));
    let csp = header_value(&head, "content-security-policy").expect("csp");
    assert!(csp.contains("'wasm-unsafe-eval'"), "{csp}");
    assert!(csp.contains("'nonce-"), "{csp}");

    assert!(!body.contains("<!-- casterm:config -->"));
    assert!(body.contains("window.__CASTERM__ = "));
    assert!(body.contains("\"authed\":false"));
    assert!(body.contains("\"persist\":true"));
    assert!(body.contains(&format!("\"version\":\"{}\"", casterm::VERSION)));
    assert!(body.contains("\"fontSize\":16"));
    assert!(body.contains("\"theme\":[\"#282c34\""));
    assert!(body.contains("\"themeLight\":[\"#ffffff\""));

    let (status, head, _) = http_get(
        &server,
        &format!("/auth/{}?theme=dracula", server.token),
        &[],
    )
    .await;
    assert_eq!(status, 303);
    assert_eq!(header_value(&head, "location"), Some("/?theme=dracula"));
    assert_eq!(header_value(&head, "cache-control"), Some("no-store"));
    let set_cookie = header_value(&head, "set-cookie").expect("set-cookie");
    assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
    assert!(set_cookie.contains("SameSite=Strict"), "{set_cookie}");
    let cookie_pair = set_cookie.split(';').next().unwrap();

    let (status, _, body) = http_get(&server, "/", &[("Cookie", cookie_pair)]).await;
    assert_eq!(status, 200);
    assert!(String::from_utf8(body).unwrap().contains("\"authed\":true"));

    let (s, _, _) = http_get(&server, "/index.html", &[]).await;
    assert_eq!(s, 404);

    stop(server).await;

    let ephemeral = start(&["--no-persist"]).await;
    let (status, _, body) = http_get(&ephemeral, "/", &[]).await;
    assert_eq!(status, 200);
    assert!(
        !String::from_utf8(body)
            .unwrap()
            .contains("\"persist\":true")
    );
    stop(ephemeral).await;
}

#[tokio::test]
async fn assets_wasm_and_fonts_serve_with_etags_and_mime() {
    let server = start(&[]).await;

    let (status, _, body) = http_get(&server, "/healthz", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(body, b"ok");

    let (status, head, body) = http_get(&server, "/themes.json", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(
        header_value(&head, "content-type"),
        Some("application/json")
    );
    let list: Vec<(String, Vec<String>)> = serde_json::from_slice(&body).unwrap();
    assert_eq!(list.len(), 22);
    assert_eq!(list[0].0, "ghostty");
    assert_eq!(list[0].1.len(), 19);
    assert_eq!(list[0].1[0], "#282c34");

    let (status, head, body) = http_get(&server, "/app.js", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(
        header_value(&head, "content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert!(!body.is_empty());
    let etag = header_value(&head, "etag").expect("etag").to_owned();
    let (status, _, empty) = http_get(&server, "/app.js", &[("If-None-Match", &etag)]).await;
    assert_eq!(status, 304);
    assert!(empty.is_empty());

    let (status, head, raw_wasm) = http_get(&server, "/ghostty-vt.wasm", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(
        header_value(&head, "content-type"),
        Some("application/wasm")
    );
    assert_eq!(&raw_wasm[..4], b"\0asm");

    let (status, head, gz_wasm) =
        http_get(&server, "/ghostty-vt.wasm", &[("Accept-Encoding", "gzip")]).await;
    assert_eq!(status, 200);
    assert_eq!(header_value(&head, "content-encoding"), Some("gzip"));
    assert!(gz_wasm.len() < raw_wasm.len() / 2);

    let (status, head, font) = http_get(&server, "/fonts/regular.woff2", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(header_value(&head, "content-type"), Some("font/woff2"));
    assert!(
        header_value(&head, "cache-control")
            .unwrap()
            .contains("immutable")
    );
    assert_eq!(&font[..4], b"wOF2");

    stop(server).await;
}

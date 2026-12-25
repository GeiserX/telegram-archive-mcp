//! The HTTP endpoint: both protocol eras, and who may call it.

mod common;

use common::Mcp;
use reqwest::{Method, RequestBuilder, StatusCode, header::HeaderValue};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

const NO_VIEWER: &str = "http://127.0.0.1:1";
const APP: &str = "https://app.example";

fn list(mcp: &Mcp) -> RequestBuilder {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}});
    mcp.request(Method::POST)
        .header("content-type", "application/json")
        .body(body.to_string())
}

async fn status(request: RequestBuilder) -> StatusCode {
    request.send().await.unwrap().status()
}

#[tokio::test]
async fn serves_a_2026_07_28_client() {
    let mcp = Mcp::new(NO_VIEWER).await;
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "0"},
    });
    for method in ["server/discover", "tools/list"] {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": {"_meta": meta}});
        let response = mcp
            .request(Method::POST)
            .header("content-type", "application/json")
            .header("mcp-protocol-version", "2026-07-28")
            .header("mcp-method", method)
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert!(!response.headers().contains_key("mcp-session-id"));
        let reply: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
        let result = &reply["result"];
        assert_eq!(result["resultType"], "complete", "{reply}");
        assert_eq!(
            (&result["ttlMs"], &result["cacheScope"]),
            (&json!(300_000), &json!("public"))
        );
    }
}

#[tokio::test]
async fn serves_every_legacy_version_without_a_session() {
    let mcp = Mcp::new(NO_VIEWER).await;
    for version in ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"] {
        let params = json!({"protocolVersion": version, "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}});
        let reply = mcp.rpc("initialize", params).await;
        let result = &reply["result"];
        assert_eq!(result["protocolVersion"], version, "{reply}");
        assert_eq!(result["serverInfo"]["name"], "Archive-TG MCP Bridge");
        assert_eq!(result["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
        assert!(
            result["instructions"]
                .as_str()
                .unwrap()
                .contains("list_chats")
        );
    }
    let body = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let sent = mcp
        .request(Method::POST)
        .header("content-type", "application/json")
        .body(body.to_string());
    assert_eq!(status(sent).await, 202);
    let reply = mcp.rpc("tools/list", json!({})).await;
    assert!(
        reply["result"].get("ttlMs").is_none(),
        "a legacy client gets the legacy shape"
    );
}

#[tokio::test]
async fn takes_any_accept_header_and_only_post() {
    let mcp = Mcp::new(NO_VIEWER).await;
    for accept in ["application/json", "*/*", "text/event-stream"] {
        assert_eq!(
            status(list(&mcp).header("accept", accept)).await,
            200,
            "{accept}"
        );
    }
    assert_eq!(status(mcp.request(Method::GET)).await, 405);
    assert_eq!(status(mcp.request(Method::DELETE)).await, 405);
    let other = reqwest::get(format!("http://{}/other", mcp.addr))
        .await
        .unwrap();
    assert_eq!(other.status(), 404);
}

#[tokio::test]
async fn a_token_is_required_and_matched_whole() {
    let mcp = Mcp::with(NO_VIEWER, Some("s3cret"), &[], false).await;
    let response = list(&mcp).send().await.unwrap();
    assert_eq!(response.status(), 401);
    assert_eq!(
        response.headers()["www-authenticate"],
        "Bearer realm=\"telegram-archive-mcp\""
    );
    for (header, want) in [
        ("Bearer s3cret", 200),
        ("bearer  s3cret", 200),
        ("s3cret", 401),
        ("Basic s3cret", 401),
        ("Bearer s3cre", 401),
        ("Bearer s3cret2", 401),
        ("Bearer s3cret x", 401),
        ("Bearer ", 401),
    ] {
        assert_eq!(
            status(list(&mcp).header("authorization", header)).await,
            want,
            "{header:?}"
        );
    }
}

#[tokio::test]
async fn refuses_a_browser_page_of_another_origin() {
    let mcp = Mcp::with(NO_VIEWER, None, &[APP], false).await;
    let own = format!("http://{}", mcp.addr);
    for (headers, want) in [
        (vec![], 200),
        (vec![("origin", "https://evil.example")], 403),
        (vec![("origin", "null")], 403),
        (vec![("sec-fetch-site", "cross-site")], 403),
        (vec![("sec-fetch-site", "same-site")], 403),
        (vec![("sec-fetch-site", "same-origin")], 200),
        (vec![("origin", own.as_str())], 200),
        (vec![("origin", APP), ("sec-fetch-site", "cross-site")], 200),
        (
            vec![
                ("origin", "https://app.example.evil"),
                ("sec-fetch-site", "cross-site"),
            ],
            403,
        ),
    ] {
        let request = headers.iter().fold(list(&mcp), |request, (name, value)| {
            request.header(*name, *value)
        });
        assert_eq!(status(request).await, want, "{headers:?}");
    }
}

#[tokio::test]
async fn a_trusted_origin_gets_cors_and_no_other_does() {
    let mcp = Mcp::with(NO_VIEWER, Some("s3cret"), &[APP], false).await;
    let preflight = |origin: &'static str| {
        mcp.request(Method::OPTIONS)
            .header("origin", origin)
            .header("access-control-request-method", "POST")
    };
    let response = preflight(APP).send().await.unwrap();
    assert_eq!(response.status(), 204);
    assert_eq!(response.headers()["access-control-allow-origin"], APP);
    let allowed = response.headers()["access-control-allow-headers"]
        .to_str()
        .unwrap();
    for header in [
        "Authorization",
        "Mcp-Protocol-Version",
        "Mcp-Method",
        "Mcp-Name",
    ] {
        assert!(allowed.contains(header), "{allowed}");
    }
    let response = preflight("https://evil.example").send().await.unwrap();
    assert!(
        !response
            .headers()
            .contains_key("access-control-allow-origin")
    );

    // The reply carries it too, and so does a refusal, so the page can read it.
    for (token, want) in [("Bearer s3cret", 200), ("Bearer no", 401)] {
        let response = list(&mcp)
            .header("origin", APP)
            .header("authorization", token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), want);
        assert_eq!(response.headers()["access-control-allow-origin"], APP);
    }
}

#[tokio::test]
async fn refuses_a_rebinding_host() {
    let mcp = Mcp::new(NO_VIEWER).await;
    for (host, want) in [
        ("evil.example", 403),
        ("evil.example:8080", 403),
        ("127.0.0.1.evil.example", 403),
        ("localhost", 200),
        ("LOCALHOST:8080", 200),
        ("127.0.0.1:1", 200),
        ("[::1]:8080", 200),
    ] {
        assert_eq!(
            status(list(&mcp).header("host", host)).await,
            want,
            "{host}"
        );
    }
}

#[tokio::test]
async fn refuses_a_body_over_4_mib() {
    let mcp = Mcp::new(NO_VIEWER).await;
    let post = |size: usize| {
        mcp.request(Method::POST)
            .header("content-type", "application/json")
            .body(vec![b' '; size])
    };
    let response = post((4 << 20) + 1).send().await.unwrap();
    assert_eq!(response.status(), 413);
    assert!(
        response
            .text()
            .await
            .unwrap()
            .contains("exceeds 4194304 bytes")
    );
    // At the limit it is read, and refused only for not being JSON.
    assert_ne!(status(post(4 << 20)).await, 413);

    // Without a Content-Length the limit is found while reading.
    let mut stream = TcpStream::connect(mcp.addr).await.unwrap();
    let head = "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n";
    stream.write_all(head.as_bytes()).await.unwrap();
    let chunk = [b"10000\r\n".as_slice(), &[b' '; 0x10000], b"\r\n"].concat();
    for _ in 0..65 {
        if stream.write_all(&chunk).await.is_err() {
            break;
        }
    }
    let mut start = [0; 12];
    stream.read_exact(&mut start).await.unwrap();
    assert_eq!(&start, b"HTTP/1.1 413");
}

#[tokio::test]
async fn a_token_can_hold_any_character() {
    let mcp = Mcp::with(NO_VIEWER, Some("contraseña"), &[], false).await;
    let header = |token: &str| HeaderValue::from_bytes(format!("Bearer {token}").as_bytes());
    for (token, want) in [("contraseña", 200), ("contrasena", 401)] {
        let request = list(&mcp).header("authorization", header(token).unwrap());
        assert_eq!(status(request).await, want, "{token}");
    }
}

#[tokio::test]
async fn a_client_that_asks_before_it_sends_is_refused_at_once() {
    let mcp = Mcp::new(NO_VIEWER).await;
    let mut stream = TcpStream::connect(mcp.addr).await.unwrap();
    let head = "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5000000\r\nExpect: 100-continue\r\n\r\n";
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut start = [0; 12];
    stream.read_exact(&mut start).await.unwrap();
    assert_eq!(&start, b"HTTP/1.1 413");
}

#[tokio::test]
async fn a_refusal_arrives_even_when_the_body_was_not_read() {
    let mcp = Mcp::with(NO_VIEWER, Some("secret"), &[], false).await;
    for _ in 0..20 {
        let request = mcp
            .request(Method::POST)
            .header("authorization", "Bearer wrong")
            .body(vec![b' '; 3 << 20]);
        assert_eq!(status(request).await, 401);
    }
}

#[tokio::test]
async fn a_client_that_never_finishes_its_headers_is_dropped() {
    let mcp = Mcp::new(NO_VIEWER).await;
    let mut stream = TcpStream::connect(mcp.addr).await.unwrap();
    stream
        .write_all(b"POST /mcp HTTP/1.1\r\nHost: loc")
        .await
        .unwrap();
    let mut rest = Vec::new();
    let limit = std::time::Duration::from_secs(45);
    tokio::time::timeout(limit, stream.read_to_end(&mut rest))
        .await
        .expect("dropped")
        .unwrap();
}

#[test]
fn a_trusted_origin_must_be_one_a_browser_can_send() {
    use archive_tg_mcp::{client::Client, http::Endpoint, server::Server};
    let check = |origin: &str| {
        let server = Server::new(Client::new(NO_VIEWER, common::password()), false);
        Endpoint::new(server, None, vec![origin.to_owned()]).map(drop)
    };
    for good in [APP, "http://localhost:3000", "http://[::1]:3000"] {
        check(good).unwrap();
    }
    for bad in [
        "app.example",
        "https://app.example/",
        "https://app.example/x",
        "https://u@app.example",
        "*",
    ] {
        assert!(
            check(bad).unwrap_err().contains("MCP_ALLOWED_ORIGINS"),
            "{bad}"
        );
    }
}

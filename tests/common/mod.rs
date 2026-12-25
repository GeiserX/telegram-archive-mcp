//! A fake viewer, and a client that talks to the real server over HTTP.
#![allow(dead_code)]

use std::net::SocketAddr;

use archive_tg_mcp::{
    client::{Client, Credentials},
    http::Endpoint,
    server::Server,
};
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::oneshot};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

pub const COOKIE: &str = "viewer_auth=session-1";

/// A viewer that accepts any login.
pub async fn viewer() -> MockServer {
    let viewer = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", format!("{COOKIE}; Path=/; HttpOnly"))
                .set_body_json(json!({"success": true})),
        )
        .mount(&viewer)
        .await;
    viewer
}

/// Answers GET `route` with this JSON.
pub async fn on_get(viewer: &MockServer, route: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(viewer)
        .await;
}

/// The query of every request the viewer got on `route`, in order.
pub async fn queries(viewer: &MockServer, route: &str) -> Vec<String> {
    let requests = viewer.received_requests().await.unwrap();
    requests
        .iter()
        .filter(|request| request.url.path() == route)
        .map(|request| request.url.query().unwrap_or_default().to_owned())
        .collect()
}

pub fn password() -> Credentials {
    Credentials::Password {
        user: "ada".into(),
        pass: "pw".into(),
    }
}

/// The server, listening on a loopback port until this value is dropped.
pub struct Mcp {
    pub addr: SocketAddr,
    http: reqwest::Client,
    _stop: oneshot::Sender<()>,
}

impl Mcp {
    pub async fn new(viewer_url: &str) -> Self {
        Self::with(viewer_url, None, &[], false).await
    }

    pub async fn with(
        viewer_url: &str,
        token: Option<&str>,
        origins: &[&str],
        read_only: bool,
    ) -> Self {
        let server = Server::new(Client::new(viewer_url, password()), read_only);
        let origins = origins.iter().map(|origin| (*origin).to_owned()).collect();
        let endpoint = Endpoint::new(server, token.map(str::to_owned), origins).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel();
        tokio::spawn(endpoint.serve(listener, async {
            let _ = stopped.await;
        }));
        Self {
            addr,
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            _stop: stop,
        }
    }

    pub fn request(&self, method: reqwest::Method) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("http://{}/mcp", self.addr))
    }

    /// One legacy, stateless request; returns the whole JSON-RPC reply.
    pub async fn rpc(&self, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let response = self
            .request(reqwest::Method::POST)
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        let body = response.text().await.unwrap();
        serde_json::from_str(&body).unwrap_or_else(|_| panic!("{method}: not JSON: {body}"))
    }

    pub async fn call(&self, tool: &str, arguments: Value) -> Value {
        let reply = self
            .rpc("tools/call", json!({"name": tool, "arguments": arguments}))
            .await;
        assert!(reply["result"].is_object(), "{tool}: {reply}");
        reply["result"].clone()
    }

    /// Calls a tool that must succeed and returns its structured content.
    pub async fn ok(&self, tool: &str, arguments: Value) -> Value {
        let result = self.call(tool, arguments).await;
        assert_ne!(result["isError"], true, "{tool}: {result}");
        result["structuredContent"].clone()
    }

    /// Calls a tool that must fail and returns what the model reads.
    pub async fn fails(&self, tool: &str, arguments: Value) -> String {
        let result = self.call(tool, arguments).await;
        assert_eq!(result["isError"], true, "{tool}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }
}

pub fn ids(messages: &Value) -> Vec<i64> {
    messages
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["id"].as_i64().unwrap())
        .collect()
}

//! The Streamable HTTP endpoint, with the protections rmcp leaves to the
//! server: a bearer token, an Origin check, a Host check on loopback, a body
//! limit and timeouts. It keeps no sessions.

use std::{convert::Infallible, future::Future, net::SocketAddr, sync::Arc, time::Duration};

use bytes::Bytes;
use http::{
    HeaderMap, HeaderValue, Method, Request, Response, StatusCode, Uri,
    header::{
        ACCEPT, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
        ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_REQUEST_METHOD, AUTHORIZATION, CONTENT_LENGTH,
        CONTENT_TYPE, EXPECT, HOST, ORIGIN, VARY, WWW_AUTHENTICATE,
    },
    request::Parts,
};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited, combinators::BoxBody};
use hyper::{body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    server::graceful::GracefulShutdown,
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, time::timeout};

use crate::server::Server;

/// MCP requests are small JSON documents held in memory whole.
const MAX_BODY: usize = 4 << 20;
const MAX_HEADERS: usize = 64 << 10;
/// How long a client may take to send its headers. It also ends a connection
/// left idle, so a client that trickles bytes cannot hold one.
const HEADER_TIMEOUT: Duration = Duration::from_secs(30);
const BODY_TIMEOUT: Duration = Duration::from_secs(60);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// The headers a trusted browser origin may send.
const CORS_HEADERS: &str = "Content-Type, Authorization, Last-Event-ID, Mcp-Session-Id, Mcp-Protocol-Version, Mcp-Method, Mcp-Name";

type Body = BoxBody<Bytes, Infallible>;

/// The endpoint at /mcp.
pub struct Endpoint {
    mcp: StreamableHttpService<Server, NeverSessionManager>,
    token: Option<String>,
    origins: Vec<String>,
}

impl Endpoint {
    /// `origins` are the browser origins (scheme://host[:port]) that may call
    /// the endpoint from another site. A client that is not a browser sends no
    /// Origin header and needs no entry.
    pub fn new(
        server: Server,
        token: Option<String>,
        origins: Vec<String>,
    ) -> Result<Self, String> {
        for origin in &origins {
            check_origin(origin)?;
        }
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            // The checks below replace these two: they know the address the
            // request came in on, and they answer before the body is read.
            .disable_allowed_hosts()
            .disable_allowed_origins();
        Ok(Self {
            mcp: StreamableHttpService::new(move || Ok(server.clone()), Arc::default(), config),
            token,
            origins,
        })
    }

    /// Serves connections until `stop` resolves, then gives running requests
    /// 5 seconds to finish.
    pub async fn serve(self, listener: TcpListener, stop: impl Future<Output = ()>) {
        let endpoint = Arc::new(self);
        let graceful = GracefulShutdown::new();
        let mut builder = http1::Builder::new();
        builder
            .timer(TokioTimer::new())
            .header_read_timeout(HEADER_TIMEOUT)
            .max_buf_size(MAX_HEADERS);
        tokio::pin!(stop);
        loop {
            let stream = tokio::select! {
                () = &mut stop => break,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => stream,
                    Err(error) => {
                        // Out of file descriptors, most likely: wait for some.
                        eprintln!("accept failed: {error}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                },
            };
            let Ok(local) = stream.local_addr() else {
                continue;
            };
            let endpoint = endpoint.clone();
            let service = service_fn(move |request| {
                let endpoint = endpoint.clone();
                async move { Ok::<_, Infallible>(endpoint.answer(request, local).await) }
            });
            let connection = builder.serve_connection(TokioIo::new(stream), service);
            let connection = graceful.watch(connection);
            tokio::spawn(async move {
                // A client that goes away mid-request is not worth a log line.
                let _ = connection.await;
            });
        }
        drop(listener);
        if timeout(SHUTDOWN_TIMEOUT, graceful.shutdown())
            .await
            .is_err()
        {
            eprintln!("HTTP shutdown: some requests did not finish in time");
        }
    }

    async fn answer(&self, request: Request<Incoming>, local: SocketAddr) -> Response<Body> {
        let origin = request.headers().get(ORIGIN).cloned();
        let trusted = origin.filter(|origin| self.trusts(origin));
        let asks_first = request.headers().contains_key(EXPECT);
        let (parts, mut body) = request.into_parts();
        let mut response = self
            .checked(parts, &mut body, local, trusted.is_some())
            .await;
        // Closing a connection with unread data resets it, and the client can
        // lose the reply that says why. So read what a refusal left, up to a
        // limit. A client that asked first (Expect: 100-continue) has not sent
        // its body, and reading would ask it to.
        let _ = timeout(DRAIN_TIMEOUT, async {
            let mut left = if asks_first { 0 } else { MAX_BODY };
            while left > 0
                && let Some(Ok(frame)) = body.frame().await
            {
                let size = frame.data_ref().map_or(0, Bytes::len);
                left = left.saturating_sub(size);
            }
        })
        .await;
        if !self.origins.is_empty() {
            response
                .headers_mut()
                .append(VARY, HeaderValue::from_static("Origin"));
        }
        if let Some(origin) = trusted {
            // A browser hands the reply to the page only with this header.
            response
                .headers_mut()
                .insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        }
        response
    }

    fn trusts(&self, origin: &HeaderValue) -> bool {
        self.origins
            .iter()
            .any(|trusted| origin == trusted.as_str())
    }

    async fn checked(
        &self,
        mut parts: Parts,
        body: &mut Incoming,
        local: SocketAddr,
        trusted: bool,
    ) -> Response<Body> {
        if parts.uri.path() != "/mcp" {
            return text(StatusCode::NOT_FOUND, "404 page not found");
        }
        if !trusted && is_cross_origin(&parts.method, &parts.headers) {
            return text(StatusCode::FORBIDDEN, "cross-origin request refused");
        }
        // A page whose name was re-pointed at 127.0.0.1 (DNS rebinding) looks
        // same-origin, but it still sends its own name as Host.
        if local.ip().to_canonical().is_loopback() && !names_loopback(&parts.headers) {
            return text(StatusCode::FORBIDDEN, "Host is not a loopback name");
        }
        if parts.method == Method::OPTIONS
            && parts.headers.contains_key(ACCESS_CONTROL_REQUEST_METHOD)
        {
            // A browser never sends credentials on a preflight, and a
            // preflight runs no tool, so it is answered before the token.
            return preflight();
        }
        if !self.authorized(&parts.headers) {
            let mut response = text(StatusCode::UNAUTHORIZED, "unauthorized");
            response.headers_mut().insert(
                WWW_AUTHENTICATE,
                HeaderValue::from_static("Bearer realm=\"telegram-archive-mcp\""),
            );
            return response;
        }
        // rmcp refuses a client that does not list both types it could answer
        // with. This endpoint always answers JSON, so what the client lists
        // makes no difference.
        parts.headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        let declared = parts
            .headers
            .get(CONTENT_LENGTH)
            .and_then(|length| length.to_str().ok()?.parse::<u64>().ok());
        if declared.is_some_and(|length| length > MAX_BODY as u64) {
            return too_large();
        }
        let body = match timeout(BODY_TIMEOUT, Limited::new(body, MAX_BODY).collect()).await {
            Ok(Ok(body)) => body.to_bytes(),
            Ok(Err(error)) if error.is::<LengthLimitError>() => return too_large(),
            Ok(Err(_)) => return text(StatusCode::BAD_REQUEST, "could not read the request body"),
            Err(_) => {
                return text(
                    StatusCode::REQUEST_TIMEOUT,
                    "the request body took too long",
                );
            }
        };
        self.mcp
            .handle(Request::from_parts(parts, Full::new(body)))
            .await
    }

    fn authorized(&self, headers: &HeaderMap) -> bool {
        let Some(token) = &self.token else {
            return true;
        };
        headers
            .get(AUTHORIZATION)
            .and_then(|header| bearer_token(header.as_bytes()))
            .is_some_and(|got| got.ct_eq(token.as_bytes()).into())
    }
}

/// The token of an `Authorization: Bearer <token>` header. The scheme must be
/// there, in any case: a bare token is refused.
fn bearer_token(header: &[u8]) -> Option<&[u8]> {
    let (scheme, token) = header.split_at_checked(6)?;
    let start = token.iter().position(|byte| *byte != b' ')?;
    let valid = scheme.eq_ignore_ascii_case(b"bearer")
        && start > 0
        && !token[start..]
            .iter()
            .any(|byte| matches!(byte, b' ' | b'\t'));
    valid.then_some(&token[start..])
}

/// Whether a browser sent this request from a page of another origin. Clients
/// that are not browsers send neither header.
fn is_cross_origin(method: &Method, headers: &HeaderMap) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    if let Some(site) = headers
        .get("sec-fetch-site")
        .filter(|site| !site.is_empty())
    {
        return site != "same-origin" && site != "none";
    }
    let Some(origin) = headers.get(ORIGIN).filter(|origin| !origin.is_empty()) else {
        return false;
    };
    // Same origin when the Origin's host and port are the Host asked for.
    let same = origin
        .to_str()
        .ok()
        .and_then(|origin| origin.split_once("://"))
        .zip(headers.get(HOST))
        .is_some_and(|((_, authority), host)| host == authority);
    !same
}

/// Whether the Host header names this machine: localhost or a loopback IP,
/// with or without a port. HTTP/1.1 requires the header; without it there is
/// no name to distrust.
fn names_loopback(headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(HOST) else {
        return true;
    };
    let Some(uri) = host.to_str().ok().and_then(|host| host.parse::<Uri>().ok()) else {
        return false;
    };
    uri.host().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.to_canonical().is_loopback())
    })
}

/// A trusted origin is compared with the header byte by byte, so an entry a
/// browser could never send is a mistake worth stopping for.
fn check_origin(origin: &str) -> Result<(), String> {
    let valid = origin.parse::<Uri>().is_ok_and(|uri| {
        uri.scheme().is_some()
            && uri
                .authority()
                .is_some_and(|authority| !authority.as_str().contains('@'))
            && uri.path_and_query().is_none_or(|path| path == "/")
    });
    if valid && !origin.ends_with('/') {
        return Ok(());
    }
    Err(format!(
        "MCP_ALLOWED_ORIGINS: {origin:?} is not an origin; write scheme://host[:port] with no path"
    ))
}

fn preflight() -> Response<Body> {
    let mut response = text(StatusCode::NO_CONTENT, "");
    let headers = response.headers_mut();
    headers.remove(CONTENT_TYPE);
    headers.insert(
        ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("POST, OPTIONS"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(CORS_HEADERS),
    );
    response
}

fn too_large() -> Response<Body> {
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":null,"error":{{"code":-32600,"message":"request body exceeds {MAX_BODY} bytes"}}}}"#
    );
    reply(StatusCode::PAYLOAD_TOO_LARGE, "application/json", body)
}

fn text(status: StatusCode, message: &'static str) -> Response<Body> {
    reply(status, "text/plain; charset=utf-8", message)
}

fn reply(status: StatusCode, content_type: &'static str, body: impl Into<Bytes>) -> Response<Body> {
    let mut response = Response::new(Full::new(body.into()).boxed());
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

//! HTTP client for the viewer's API. It signs in once, keeps the session
//! cookie in memory and signs in again when the viewer answers 401.

use std::{
    error::Error as _,
    fmt,
    net::IpAddr,
    time::{Duration, Instant},
};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{
    Method, Response, StatusCode, Url,
    header::{CONTENT_TYPE, COOKIE, LOCATION, SET_COOKIE},
    redirect::Policy,
};
use serde_json::{Value, json};
use tokio::sync::Mutex;

const MAX_RESPONSE_BODY: usize = 10 << 20;
const MAX_REDIRECTS: usize = 10;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Set by the viewer when `hide_pending_media` left messages out.
const PENDING_MEDIA_HEADER: &str = "x-viewer-pending-media-hidden";

/// Everything but the unreserved characters of RFC 3986, so a ref can never
/// add a path segment, a query or a fragment.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Why a call to the viewer failed. The text is a fixed sentence and never the
/// viewer's own body or address: a reverse proxy could otherwise put stack
/// traces or internal host names in front of the model.
#[derive(Debug, PartialEq)]
pub enum Error {
    /// The viewer answered this status.
    Status(u16),
    /// The sign-in was refused with this status.
    Login(u16),
    /// The answer is larger than this many bytes. It is not returned.
    TooLarge(usize),
    /// A ref or key that would change the route.
    InvalidRef,
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Login(429) => f.write_str(
                "login failed (429): the archive allows 15 logins per client IP in 5 minutes; wait before retrying",
            ),
            Self::Login(status @ (400 | 401 | 403)) => write!(
                f,
                "login failed ({status}): the viewer did not accept TELEGRAM_ARCHIVE_USER and TELEGRAM_ARCHIVE_PASS, or TELEGRAM_ARCHIVE_TOKEN"
            ),
            Self::Login(status) => write!(
                f,
                "login failed ({status}): the archive viewer did not accept the login"
            ),
            Self::Status(status) => {
                write!(f, "telegram-archive error {status}")?;
                f.write_str(match status {
                    400 | 422 => ": the archive rejected the request arguments",
                    401 => ": the archive refused the session; check the viewer login in the server's settings",
                    403 => ": this archive login may not see that chat, file or action",
                    404 => ": not found; check chat_id (the ref from list_chats) and the message id",
                    429 => ": the archive is rate limiting this server; wait before retrying",
                    500.. => ": the archive failed to answer; try again later",
                    _ => "",
                })
            }
            Self::TooLarge(limit) => write!(f, "telegram-archive response exceeds {limit} bytes"),
            Self::InvalidRef => f.write_str("invalid id: it must not be empty, \".\" or \"..\""),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

/// How to sign in to the viewer.
pub enum Credentials {
    Password {
        user: String,
        pass: String,
    },
    /// A share token: the session sees only the chats the token names.
    Token(String),
}

#[derive(Clone, PartialEq)]
enum Session {
    Cookie(String),
    /// The viewer runs in anonymous mode: it accepts the login and sets no
    /// cookie.
    Anonymous,
}

/// One successful answer.
pub struct Reply {
    pub body: Vec<u8>,
    /// `hide_pending_media` was asked for and the chat holds hidden messages.
    pub pending_media_hidden: bool,
}

pub struct Client {
    base: String,
    http: reqwest::Client,
    credentials: Credentials,
    session: Mutex<Option<Session>>,
}

/// Percent-encodes one path segment. Encoding leaves "." and ".." alone, and
/// `/api/chats/../stats` is a different route, so those are refused.
pub fn segment(raw: &str) -> Result<String, Error> {
    if matches!(raw, "" | "." | "..") {
        return Err(Error::InvalidRef);
    }
    Ok(utf8_percent_encode(raw, SEGMENT).to_string())
}

impl Client {
    pub fn new(base: &str, credentials: Credentials) -> Self {
        // Redirects are followed by `send`, which keeps the cookie when the
        // viewer's own proxy moves http to https.
        let builder = || {
            let builder = reqwest::Client::builder().redirect(Policy::none());
            if is_loopback_url(base) {
                // HTTP_PROXY names a proxy on another machine, whose localhost
                // is not this one.
                builder.no_proxy()
            } else {
                builder
            }
        };
        let http = builder().build().unwrap_or_else(|_| {
            // A slim Linux image can come without CA certificates. A viewer on
            // http does not need them.
            eprintln!("warning: this system has no CA certificates, so a viewer on https cannot be reached; install ca-certificates");
            builder()
                .tls_certs_only([])
                .build()
                .expect("the HTTP client settings are fixed")
        });
        Self {
            base: base.trim_end_matches('/').to_owned(),
            http,
            credentials,
            session: Mutex::new(None),
        }
    }

    pub async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Reply, Error> {
        self.request(Method::GET, path, query, MAX_RESPONSE_BODY)
            .await
    }

    pub async fn post(&self, path: &str) -> Result<Reply, Error> {
        self.request(Method::POST, path, &[], MAX_RESPONSE_BODY)
            .await
    }

    /// Downloads a file of at most `limit` bytes.
    pub async fn download(&self, path: &str, limit: usize) -> Result<Vec<u8>, Error> {
        Ok(self.request(Method::GET, path, &[], limit).await?.body)
    }

    /// The viewer's health. The route needs no login, so a wrong password or a
    /// database that is down does not hide the answer. Any other server's page
    /// is refused: it means that TELEGRAM_ARCHIVE_URL is wrong.
    pub async fn health(&self) -> Result<Vec<u8>, Error> {
        let url = self.url("/api/health")?;
        let response = self
            .send("GET request", Method::GET, url, None, None)
            .await?;
        let status = response.status();
        if status.is_success() {
            let body = read_body(response, MAX_RESPONSE_BODY).await?;
            if serde_json::from_slice::<Value>(&body).is_ok_and(|value| value["status"].is_string())
            {
                return Ok(body);
            }
        } else if status == StatusCode::SERVICE_UNAVAILABLE {
            // The viewer's own "degraded" answer, rebuilt from its two known
            // fields: a proxy's 503 page must not get through.
            let body = read_body(response, MAX_RESPONSE_BODY).await?;
            if let Ok(value) = serde_json::from_slice::<Value>(&body)
                && value["status"] == "degraded"
            {
                let answer = json!({"status": "degraded", "database": "unreachable"});
                return Ok(answer.to_string().into_bytes());
            }
        }
        Err(Error::Other(format!(
            "health check: the answer ({}) is not from an Archive-TG viewer; check TELEGRAM_ARCHIVE_URL and that the viewer is running",
            status.as_u16()
        )))
    }

    fn url(&self, path: &str) -> Result<Url, Error> {
        Url::parse(&format!("{}{path}", self.base))
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .ok_or_else(|| Error::Other("TELEGRAM_ARCHIVE_URL is not a valid http(s) URL".into()))
    }

    /// Sends one request and follows up to 10 redirects that stay on the
    /// viewer's host. A 307 or 308 replays the body, and the login body holds
    /// the password, so another host or a drop to plain http is refused.
    async fn send(
        &self,
        op: &str,
        mut method: Method,
        mut url: Url,
        cookie: Option<&str>,
        mut body: Option<String>,
    ) -> Result<Response, Error> {
        // One limit for every hop and for reading the last one's body.
        let deadline = Instant::now() + TIMEOUT;
        for _ in 0..=MAX_REDIRECTS {
            let mut request = self
                .http
                .request(method.clone(), url.clone())
                .timeout(deadline.saturating_duration_since(Instant::now()));
            if let Some(cookie) = cookie {
                request = request.header(COOKIE, format!("viewer_auth={cookie}"));
            }
            if let Some(body) = &body {
                request = request
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.clone());
            }
            let response = request
                .send()
                .await
                .map_err(|error| transport(op, &url, error))?;
            let status = response.status();
            let next = match status.as_u16() {
                301 | 302 | 303 | 307 | 308 => response
                    .headers()
                    .get(LOCATION)
                    .and_then(|location| url.join(location.to_str().ok()?).ok()),
                _ => None,
            };
            let Some(next) = next else {
                return Ok(response);
            };
            if (next.host_str(), next.port()) != (url.host_str(), url.port())
                || (url.scheme() == "https" && next.scheme() != "https")
                || !matches!(next.scheme(), "http" | "https")
            {
                return Err(Error::Other(format!(
                    "{op}: the archive redirected to another host or to plain http; refusing to follow"
                )));
            }
            if !matches!(status.as_u16(), 307 | 308) && method != Method::GET {
                method = Method::GET;
                body = None;
            }
            url = next;
        }
        Err(Error::Other(format!(
            "{op}: the archive redirected more than {MAX_REDIRECTS} times"
        )))
    }

    async fn login(&self) -> Result<Session, Error> {
        let (path, body) = match &self.credentials {
            Credentials::Password { user, pass } => {
                ("/api/login", json!({"username": user, "password": pass}))
            }
            Credentials::Token(token) => ("/auth/token", json!({"token": token})),
        };
        let url = self.url(path)?;
        let response = self
            .send("login", Method::POST, url, None, Some(body.to_string()))
            .await?;
        if !response.status().is_success() {
            return Err(Error::Login(response.status().as_u16()));
        }
        let cookie = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|header| header.to_str().ok())
            .filter_map(|header| header.split(';').next()?.split_once('='))
            .find(|(name, value)| name.trim() == "viewer_auth" && !value.trim().is_empty())
            .map(|(_, value)| value.trim().to_owned());
        if let Some(cookie) = cookie {
            return Ok(Session::Cookie(cookie));
        }
        let body = read_body(response, MAX_RESPONSE_BODY).await?;
        match serde_json::from_slice::<Value>(&body) {
            Ok(answer) if answer["success"] == true => Ok(Session::Anonymous),
            _ => Err(Error::Other(
                "login: the viewer's answer holds no session; check TELEGRAM_ARCHIVE_URL".into(),
            )),
        }
    }

    /// The current session, signing in when there is none. Concurrent callers
    /// wait here, so they share one login: the viewer allows 15 per client IP
    /// in 5 minutes.
    async fn session(&self) -> Result<Session, Error> {
        let mut session = self.session.lock().await;
        if let Some(session) = &*session {
            return Ok(session.clone());
        }
        Ok(session.insert(self.login().await?).clone())
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        limit: usize,
    ) -> Result<Reply, Error> {
        let mut url = self.url(path)?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let op = format!("{method} request");
        let mut retried = false;
        loop {
            let session = self.session().await?;
            let cookie = match &session {
                Session::Cookie(cookie) => Some(cookie.as_str()),
                Session::Anonymous => None,
            };
            let response = self
                .send(&op, method.clone(), url.clone(), cookie, None)
                .await?;
            let status = response.status();
            if status == StatusCode::UNAUTHORIZED && !retried {
                // Drop the session only if it is still the one this request
                // used: another call may have signed in again meanwhile.
                self.session
                    .lock()
                    .await
                    .take_if(|current| *current == session);
                retried = true;
                continue;
            }
            if !status.is_success() {
                return Err(Error::Status(status.as_u16()));
            }
            let pending_media_hidden = response.headers().contains_key(PENDING_MEDIA_HEADER);
            return Ok(Reply {
                body: read_body(response, limit).await?,
                pending_media_hidden,
            });
        }
    }
}

fn is_loopback_url(raw: &str) -> bool {
    Url::parse(raw)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|host| {
            host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
}

async fn read_body(mut response: Response, limit: usize) -> Result<Vec<u8>, Error> {
    let url = response.url().clone();
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| transport("reading the answer", &url, error))?
    {
        if body.len() + chunk.len() > limit {
            return Err(Error::TooLarge(limit));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Turns a failed round trip into a sentence for the model. The address and the
/// cause go to the server's log only.
fn transport(op: &str, url: &Url, error: reqwest::Error) -> Error {
    eprintln!("telegram-archive {}", failure(op, url, &error));
    let reason = if error.is_timeout() {
        "the archive viewer did not answer in time"
    } else {
        "cannot reach the archive viewer; check TELEGRAM_ARCHIVE_URL"
    };
    Error::Other(format!("{op}: {reason}"))
}

/// The log line of a failed round trip. The address is only the scheme, host
/// and port: the rest of a URL can hold a password or a search text.
fn failure(op: &str, url: &Url, error: &reqwest::Error) -> String {
    let address = url.origin().ascii_serialization();
    let mut cause = error.source();
    while let Some(next) = cause.and_then(|cause| cause.source()) {
        cause = Some(next);
    }
    match cause {
        Some(cause) => format!("{op} to {address} failed: {cause}"),
        None => format!("{op} to {address} failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failure_logs_the_address_and_the_cause_but_no_secret() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port();
        let url: Url = format!("http://sergeant:hunter2@127.0.0.1:{port}/api/search?q=private")
            .parse()
            .unwrap();
        let error = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(url.clone())
            .send()
            .await
            .unwrap_err();
        let line = failure("GET request", &url, &error);
        let start = format!("GET request to http://127.0.0.1:{port} failed: ");
        let cause = line.strip_prefix(&start).expect(&line);
        assert!(cause.contains("refused"), "{line}");
        assert!(!cause.contains(['{', '"']), "{line}");
        for secret in ["sergeant", "hunter2", "private"] {
            assert!(!line.contains(secret), "{line}");
        }
    }

    #[test]
    fn segments_cannot_change_the_route() {
        assert_eq!(segment("c/1?x#y").unwrap(), "c%2F1%3Fx%23y");
        assert_eq!(segment("%2e%2e").unwrap(), "%252e%252e");
        assert_eq!(segment("42_photo").unwrap(), "42_photo");
        for raw in ["", ".", ".."] {
            assert_eq!(segment(raw), Err(Error::InvalidRef), "{raw:?}");
        }
    }

    #[test]
    fn a_loopback_viewer_skips_the_proxy() {
        assert!(is_loopback_url("http://localhost:8000"));
        assert!(is_loopback_url("http://[::1]:8000/x"));
        assert!(!is_loopback_url("http://viewer:8000"));
    }
}

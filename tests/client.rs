//! The viewer client: sign-in, sessions, redirects and what an error says.

mod common;

use archive_tg_mcp::client::{Client, Credentials, Error};
use common::{COOKIE, on_get, password, viewer};
use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, header, method, path},
};

fn requests_to(requests: &[wiremock::Request], route: &str) -> usize {
    requests.iter().filter(|r| r.url.path() == route).count()
}

#[tokio::test]
async fn signs_in_once_for_concurrent_calls_and_sends_the_cookie() {
    let viewer = viewer().await;
    Mock::given(path("/api/stats"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"chats": 3})))
        .mount(&viewer)
        .await;
    // A trailing slash in the setting must not double the path's.
    let client = Client::new(&format!("{}/", viewer.uri()), password());
    let (a, b, c) = tokio::join!(
        client.get("/api/stats", &[]),
        client.get("/api/stats", &[]),
        client.get("/api/stats", &[]),
    );
    for reply in [a, b, c] {
        assert_eq!(reply.unwrap().body, br#"{"chats":3}"#);
    }
    let requests = viewer.received_requests().await.unwrap();
    assert_eq!(requests_to(&requests, "/api/login"), 1);
    let login: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(login, json!({"username": "ada", "password": "pw"}));
}

#[tokio::test]
async fn an_expired_session_signs_in_again_once() {
    let viewer = viewer().await;
    Mock::given(path("/api/stats"))
        .respond_with(ResponseTemplate::new(401))
        .up_to_n_times(1)
        .mount(&viewer)
        .await;
    on_get(&viewer, "/api/stats", json!({})).await;
    let client = Client::new(&viewer.uri(), password());
    assert!(client.get("/api/stats", &[]).await.is_ok());
    let requests = viewer.received_requests().await.unwrap();
    assert_eq!(requests_to(&requests, "/api/login"), 2);
}

#[tokio::test]
async fn a_session_that_is_always_refused_stops_after_one_retry() {
    let viewer = viewer().await;
    Mock::given(path("/api/stats"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&viewer)
        .await;
    let client = Client::new(&viewer.uri(), password());
    assert_eq!(
        client.get("/api/stats", &[]).await.err(),
        Some(Error::Status(401))
    );
    let requests = viewer.received_requests().await.unwrap();
    assert_eq!(requests_to(&requests, "/api/login"), 2);
}

#[tokio::test]
async fn a_share_token_signs_in_on_its_own_route() {
    let viewer = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/auth/token"))
        .and(body_json(json!({"token": "shared"})))
        .respond_with(ResponseTemplate::new(200).insert_header("set-cookie", COOKIE))
        .mount(&viewer)
        .await;
    Mock::given(path("/api/chats"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200))
        .mount(&viewer)
        .await;
    let client = Client::new(&viewer.uri(), Credentials::Token("shared".into()));
    assert!(client.get("/api/chats", &[]).await.is_ok());
}

#[tokio::test]
async fn an_anonymous_viewer_needs_no_cookie() {
    let viewer = MockServer::start().await;
    Mock::given(path("/api/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"success": true})))
        .mount(&viewer)
        .await;
    on_get(&viewer, "/api/stats", json!({})).await;
    let client = Client::new(&viewer.uri(), password());
    assert!(client.get("/api/stats", &[]).await.is_ok());
    let requests = viewer.received_requests().await.unwrap();
    assert!(!requests.last().unwrap().headers.contains_key("cookie"));
}

#[tokio::test]
async fn a_page_that_is_not_the_viewer_is_not_a_login() {
    let viewer = MockServer::start().await;
    Mock::given(path("/api/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>welcome</html>"))
        .mount(&viewer)
        .await;
    let error = Client::new(&viewer.uri(), password())
        .get("/api/stats", &[])
        .await;
    assert!(
        error
            .err()
            .unwrap()
            .to_string()
            .contains("TELEGRAM_ARCHIVE_URL")
    );
}

#[tokio::test]
async fn errors_never_carry_the_viewers_body_or_address() {
    for (status, want) in [
        (400, "rejected the request arguments"),
        (403, "may not see"),
        (404, "not found"),
        (422, "rejected the request arguments"),
        (429, "rate limiting"),
        (500, "failed to answer"),
        (503, "failed to answer"),
        (418, "418"),
    ] {
        let viewer = viewer().await;
        Mock::given(path("/api/stats"))
            .respond_with(ResponseTemplate::new(status).set_body_string("secret-host trace"))
            .mount(&viewer)
            .await;
        let client = Client::new(&viewer.uri(), password());
        let text = client
            .get("/api/stats", &[])
            .await
            .err()
            .unwrap()
            .to_string();
        assert!(text.contains(want), "{status}: {text}");
        assert!(!text.contains("secret-host"), "{status}: {text}");
    }
    // Nothing listens on port 1.
    let client = Client::new("http://127.0.0.1:1", password());
    let text = client
        .get("/api/stats", &[])
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(text.contains("cannot reach the archive viewer"), "{text}");
    assert!(!text.contains("127.0.0.1"), "{text}");
}

#[tokio::test]
async fn a_refused_login_names_the_settings_or_the_limit() {
    for (status, want) in [
        (401, "TELEGRAM_ARCHIVE_PASS"),
        (429, "5 minutes"),
        (502, "502"),
    ] {
        let viewer = MockServer::start().await;
        Mock::given(path("/api/login"))
            .respond_with(ResponseTemplate::new(status).set_body_string("pw was wrong"))
            .mount(&viewer)
            .await;
        let error = Client::new(&viewer.uri(), password())
            .get("/api/stats", &[])
            .await;
        let text = error.err().unwrap().to_string();
        assert!(
            text.contains(want) && !text.contains("pw was wrong"),
            "{text}"
        );
    }
}

#[tokio::test]
async fn follows_a_redirect_on_the_same_host_and_replays_the_login() {
    let viewer = MockServer::start().await;
    Mock::given(path("/api/login"))
        .respond_with(ResponseTemplate::new(308).insert_header("location", "/v/api/login"))
        .mount(&viewer)
        .await;
    Mock::given(method("POST"))
        .and(path("/v/api/login"))
        .and(body_json(json!({"username": "ada", "password": "pw"})))
        .respond_with(ResponseTemplate::new(200).insert_header("set-cookie", COOKIE))
        .mount(&viewer)
        .await;
    Mock::given(path("/api/stats"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/v/api/stats"))
        .mount(&viewer)
        .await;
    Mock::given(path("/v/api/stats"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200))
        .mount(&viewer)
        .await;
    let client = Client::new(&viewer.uri(), password());
    assert!(client.get("/api/stats", &[]).await.is_ok());
}

#[tokio::test]
async fn never_sends_the_password_to_another_host() {
    let other = viewer().await;
    let viewer = MockServer::start().await;
    Mock::given(path("/api/login"))
        .respond_with(
            ResponseTemplate::new(307)
                .insert_header("location", format!("{}/api/login", other.uri())),
        )
        .mount(&viewer)
        .await;
    let error = Client::new(&viewer.uri(), password())
        .get("/api/stats", &[])
        .await;
    assert!(
        error
            .err()
            .unwrap()
            .to_string()
            .contains("refusing to follow")
    );
    assert!(other.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn follows_only_http_redirects() {
    let viewer = viewer().await;
    let ftp = viewer.uri().replace("http", "ftp");
    Mock::given(path("/api/stats"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", ftp))
        .mount(&viewer)
        .await;
    let error = Client::new(&viewer.uri(), password())
        .get("/api/stats", &[])
        .await;
    let text = error.err().unwrap().to_string();
    assert!(text.contains("refusing to follow"), "{text}");
}

#[tokio::test]
async fn a_redirect_loop_ends() {
    let viewer = viewer().await;
    Mock::given(path("/api/stats"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/api/stats"))
        .mount(&viewer)
        .await;
    let error = Client::new(&viewer.uri(), password())
        .get("/api/stats", &[])
        .await;
    assert!(
        error
            .err()
            .unwrap()
            .to_string()
            .contains("more than 10 times")
    );
}

#[tokio::test]
async fn a_download_over_its_limit_is_refused() {
    let viewer = viewer().await;
    Mock::given(path("/media/c1/1_photo"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0; 11]))
        .mount(&viewer)
        .await;
    let client = Client::new(&viewer.uri(), password());
    assert_eq!(
        client.download("/media/c1/1_photo", 10).await.err(),
        Some(Error::TooLarge(10))
    );
    assert_eq!(
        client
            .download("/media/c1/1_photo", 11)
            .await
            .unwrap()
            .len(),
        11
    );
}

#[tokio::test]
async fn health_needs_no_login_and_shows_a_degraded_viewer() {
    let viewer = MockServer::start().await;
    Mock::given(path("/api/health"))
        .respond_with(
            ResponseTemplate::new(503)
                .set_body_json(json!({"status": "degraded", "database": "unreachable"})),
        )
        .up_to_n_times(1)
        .mount(&viewer)
        .await;
    Mock::given(path("/api/health"))
        .respond_with(ResponseTemplate::new(503).set_body_string("proxy says no"))
        .mount(&viewer)
        .await;
    let client = Client::new(&viewer.uri(), password());
    let body = client.health().await.unwrap();
    assert!(String::from_utf8(body).unwrap().contains("degraded"));
    let error = client.health().await.err().unwrap().to_string();
    assert!(error.contains("(503)"), "{error}");
    let requests = viewer.received_requests().await.unwrap();
    assert_eq!(requests_to(&requests, "/api/login"), 0);
}

#[tokio::test]
async fn health_refuses_a_server_that_is_not_a_viewer() {
    for (status, body) in [
        (200, "<html>Welcome to nginx</html>"),
        (200, "{\"hello\": 1}"),
        (200, "[]"),
        (404, "not here"),
        (502, "bad gateway"),
    ] {
        let viewer = MockServer::start().await;
        Mock::given(path("/api/health"))
            .respond_with(ResponseTemplate::new(status).set_body_string(body))
            .mount(&viewer)
            .await;
        let error = Client::new(&viewer.uri(), password()).health().await;
        let error = error.expect_err(body).to_string();
        assert!(error.contains("check TELEGRAM_ARCHIVE_URL"), "{error}");
        assert!(error.contains(&status.to_string()), "{error}");
        assert!(
            !error.contains("chat_id") && !error.contains(body),
            "{error}"
        );
    }
}

#[tokio::test]
async fn keeps_a_path_prefix_and_refuses_a_bad_url() {
    let viewer = MockServer::start().await;
    on_get(&viewer, "/archive/api/health", json!({"status": "ok"})).await;
    let client = Client::new(&format!("{}/archive/", viewer.uri()), password());
    assert!(client.health().await.is_ok());

    for bad in ["not a url", "ftp://viewer"] {
        let error = Client::new(bad, password()).health().await.err().unwrap();
        assert!(error.to_string().contains("not a valid"), "{bad}: {error}");
    }
}

//! The executable: its flags, its settings and the stdio transport.

mod common;

use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Child, ChildStdout, Command, Output, Stdio},
};

use common::{on_get, viewer};
use serde_json::{Value, json};

fn command(vars: &[(&str, &str)]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_telegram-archive-mcp"));
    for name in [
        "TRANSPORT",
        "LISTEN_ADDR",
        "MCP_AUTH_TOKEN",
        "MCP_ALLOWED_ORIGINS",
        "READ_ONLY",
        "TELEGRAM_ARCHIVE_URL",
        "TELEGRAM_ARCHIVE_USER",
        "TELEGRAM_ARCHIVE_PASS",
        "TELEGRAM_ARCHIVE_TOKEN",
    ] {
        command.env_remove(name);
    }
    command
        .envs(vars.iter().copied())
        // Not the checkout, which can hold a developer's .env.
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .stdin(Stdio::null());
    command
}

fn stderr(output: &Output) -> String {
    assert!(output.stdout.is_empty(), "stdout belongs to the protocol");
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn flags_print_to_stderr_and_succeed() {
    for (flag, want) in [
        ("--version", env!("CARGO_PKG_VERSION")),
        ("-v", env!("CARGO_PKG_VERSION")),
        ("--help", "MCP_AUTH_TOKEN"),
        ("-h", "TELEGRAM_ARCHIVE_TOKEN"),
    ] {
        let output = command(&[]).arg(flag).output().unwrap();
        assert!(output.status.success());
        assert!(stderr(&output).contains(want), "{flag}");
    }
}

#[test]
fn a_bad_setting_stops_the_server() {
    for (vars, want) in [
        (
            vec![("LISTEN_ADDR", "0.0.0.0:0")],
            "MCP_AUTH_TOKEN is required",
        ),
        (
            vec![("TRANSPORT", "stdio"), ("READ_ONLY", "yes")],
            "READ_ONLY must be true or false",
        ),
        (
            vec![
                ("LISTEN_ADDR", "127.0.0.1:0"),
                ("MCP_ALLOWED_ORIGINS", "app"),
            ],
            "MCP_ALLOWED_ORIGINS",
        ),
        (vec![("LISTEN_ADDR", "127.0.0.1:99999")], "cannot listen"),
    ] {
        let output = command(&vars).output().unwrap();
        assert!(!output.status.success(), "{vars:?}");
        assert!(
            stderr(&output).contains(want),
            "{vars:?}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn stdio_ignores_a_dotenv_and_ends_with_its_input() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), "READ_ONLY=typo\n").unwrap();
    let run = |vars: &[(&str, &str)], dir: &Path| command(vars).current_dir(dir).output().unwrap();
    // http reads it: the typo proves that, and a typo there stops the server.
    assert!(stderr(&run(&[], dir.path())).contains("READ_ONLY must be"));
    let output = run(&[("TRANSPORT", "stdio")], dir.path());
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn a_bad_dotenv_stops_the_server_and_shows_no_secret() {
    let dir = tempfile::tempdir().unwrap();
    let text = "TELEGRAM_ARCHIVE_PASS=my pass phrase\nhunter2\nMCP_AUTH_TOKEN=t0ken\n";
    std::fs::write(dir.path().join(".env"), text).unwrap();
    let output = command(&[]).current_dir(dir.path()).output().unwrap();
    let stderr = stderr(&output);
    assert!(!output.status.success());
    assert!(stderr.contains("line 2 is not NAME=value"), "{stderr}");
    for secret in ["phrase", "hunter2", "t0ken"] {
        assert!(!stderr.contains(secret), "{stderr}");
    }
}

#[test]
fn every_way_to_name_an_address_takes_ipv4_clients() {
    for host in ["", "localhost", "127.0.0.1", "0.0.0.0"] {
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port();
        let addr = format!("{host}:{port}");
        let mut child = command(&[("LISTEN_ADDR", &addr), ("MCP_AUTH_TOKEN", "t")])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let ready = lines.any(|line| line.unwrap().contains("bridge listening"));
        let connected = TcpStream::connect(("127.0.0.1", port));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(ready, "{addr}");
        connected.expect(&addr);
    }
}

/// A slim image has none, and a viewer on http does not need them.
#[cfg(target_os = "linux")]
#[test]
fn starts_without_ca_certificates() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("none.pem");
    std::fs::write(&file, "").unwrap();
    let output = command(&[("TRANSPORT", "stdio")])
        .env("SSL_CERT_FILE", &file)
        .env("SSL_CERT_DIR", dir.path())
        .output()
        .unwrap();
    let stderr = stderr(&output);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("no CA certificates"), "{stderr}");
}

struct Peer {
    child: Child,
    replies: BufReader<ChildStdout>,
}

impl Peer {
    fn new(viewer: &str) -> Self {
        let mut child = command(&[("TRANSPORT", "stdio"), ("TELEGRAM_ARCHIVE_URL", viewer)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let replies = BufReader::new(child.stdout.take().unwrap());
        Self { child, replies }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.child.stdin.as_ref().unwrap(), "{message}").unwrap();
    }

    fn call(&mut self, id: u32, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut line = String::new();
        self.replies.read_line(&mut line).unwrap();
        let reply: Value =
            serde_json::from_str(&line).unwrap_or_else(|_| panic!("{method}: {line:?}"));
        assert_eq!(reply["id"], id, "{reply}");
        reply
    }

    fn end(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stdio_speaks_the_legacy_handshake() {
    let viewer = viewer().await;
    on_get(&viewer, "/api/folders", json!([{"ref": "f1"}])).await;
    let mut peer = Peer::new(&viewer.uri());
    let hello = json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}});
    let reply = peer.call(1, "initialize", hello);
    assert_eq!(reply["result"]["protocolVersion"], "2025-11-25");
    peer.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let reply = peer.call(2, "tools/call", json!({"name": "list_folders"}));
    assert_eq!(
        reply["result"]["structuredContent"],
        json!({"folders": [{"ref": "f1"}]})
    );
    assert_eq!(peer.call(3, "ping", json!({}))["result"], json!({}));
    peer.end();
}

#[test]
fn stdio_logs_a_line_that_is_not_json_and_carries_on() {
    let mut child = command(&[("TRANSPORT", "stdio")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}});
    // An empty line is no message, so it is not logged.
    write!(stdin, "{hello}\n\r\n").unwrap();
    // Text that is not UTF-8 is not JSON either.
    stdin.write_all(b"{\"secret\":\"hunter2\xFF\"}\n").unwrap();
    write!(
        stdin,
        "{{\"id\":2,\"secret\":\"hunter2\",}}\n{{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}}\n"
    )
    .unwrap();
    let mut replies = BufReader::new(child.stdout.take().unwrap()).lines();
    for id in [1, 3] {
        let reply: Value = serde_json::from_str(&replies.next().unwrap().unwrap()).unwrap();
        assert_eq!(reply["id"], id, "{reply}");
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let log = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{log}");
    assert_eq!(log.matches("not valid JSON").count(), 2, "{log}");
    assert!(!log.contains("hunter2"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn stdio_speaks_2026_07_28() {
    let viewer = viewer().await;
    on_get(&viewer, "/api/folders", json!([])).await;
    let mut peer = Peer::new(&viewer.uri());
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "t", "version": "0"},
    });
    let result = peer.call(1, "server/discover", json!({"_meta": meta}))["result"].clone();
    let versions = result["supportedVersions"].as_array().unwrap();
    for version in ["2024-11-05", "2025-11-25", "2026-07-28"] {
        assert!(versions.contains(&json!(version)), "{versions:?}");
    }
    let result = peer.call(2, "tools/list", json!({"_meta": meta}))["result"].clone();
    assert_eq!(
        (&result["ttlMs"], &result["cacheScope"]),
        (&json!(300_000), &json!("public"))
    );
    let read = json!({"_meta": meta, "uri": "telegram-archive://folders"});
    let result = peer.call(3, "resources/read", read)["result"].clone();
    assert_eq!(
        (&result["ttlMs"], &result["cacheScope"]),
        (&json!(0), &json!("private"))
    );
    // 2026-07-28 has no ping.
    assert_eq!(
        peer.call(4, "ping", json!({"_meta": meta}))["error"]["code"],
        -32601
    );
    peer.end();
}

#[cfg(unix)]
#[test]
fn a_stop_signal_ends_both_transports_cleanly() {
    for transport in ["stdio", "http"] {
        let mut child = command(&[("TRANSPORT", transport), ("LISTEN_ADDR", "127.0.0.1:0")])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let ready = lines.find(|line| line.as_ref().unwrap().contains("MCP bridge"));
        assert!(ready.is_some(), "{transport}");
        std::thread::sleep(std::time::Duration::from_millis(200));
        Command::new("kill")
            .arg(child.id().to_string())
            .status()
            .unwrap();
        assert!(child.wait().unwrap().success(), "{transport}");
    }
}

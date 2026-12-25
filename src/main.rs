use std::{
    collections::HashMap,
    env, fs,
    io::{self, ErrorKind},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    process::ExitCode,
};

use archive_tg_mcp::{
    client::Client,
    config::{Config, HELP, Transport, insecure_archive_url},
    dotenv,
    http::Endpoint,
    server::Server,
    version,
};
use rmcp::{ServiceExt, service::ServerInitializeError, transport::stdio};
use serde::de::IgnoredAny;
use socket2::{Domain, Socket, Type};
use tokio::net::{TcpListener, lookup_host};
use tokio_util::io::InspectReader;

fn main() -> ExitCode {
    // MCP clients probe with these. stdout belongs to the protocol.
    match env::args().nth(1).as_deref() {
        Some("--help" | "-h") => {
            eprintln!("Archive-TG MCP Bridge {}\n\n{HELP}", version());
            return ExitCode::SUCCESS;
        }
        Some("--version" | "-v") => {
            eprintln!("{}", version());
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    eprintln!("Archive-TG MCP {} starting...", version());
    // On stdio the MCP client sets the environment, and the working directory
    // is whatever project it runs in: its .env is not for this server.
    let file = if env::var("TRANSPORT").is_ok_and(|t| t.eq_ignore_ascii_case("stdio")) {
        HashMap::new()
    } else {
        match fs::read_to_string(".env") {
            Ok(text) => dotenv::parse(&text)?,
            Err(error) if error.kind() == ErrorKind::NotFound => HashMap::new(),
            Err(error) => return Err(format!("cannot read .env: {error}")),
        }
    };
    let config = Config::load(|name| env::var(name).ok().or_else(|| file.get(name).cloned()))?;
    if insecure_archive_url(&config.base_url) {
        eprintln!(
            "warning: TELEGRAM_ARCHIVE_URL uses plain http to a public host; the viewer password and session cookie cross the network unencrypted"
        );
    }
    if config.read_only {
        eprintln!("READ_ONLY is set: tools that ask the viewer to do work are hidden");
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start: {error}"))?
        .block_on(serve(config))
}

async fn serve(config: Config) -> Result<(), String> {
    let server = Server::new(
        Client::new(&config.base_url, config.credentials),
        config.read_only,
    );
    let (addr, token, origins) = match config.transport {
        Transport::Stdio => {
            eprintln!("Archive-TG MCP bridge running on stdio");
            tokio::select! {
                result = serve_stdio(server) => return result,
                () = stop_signal() => {
                    // The read of stdin cannot be interrupted, and the runtime
                    // would wait for it.
                    std::process::exit(0);
                }
            }
        }
        Transport::Http {
            addr,
            token,
            origins,
        } => (addr, token, origins),
    };
    let auth = if token.is_some() {
        " (auth enabled)"
    } else {
        ""
    };
    let endpoint = Endpoint::new(server, token, origins)?;
    let listener = listen(&addr)
        .await
        .map_err(|error| format!("cannot listen on {addr}: {error}"))?;
    eprintln!("Archive-TG MCP bridge listening on {addr}{auth}");
    endpoint.serve(listener, stop_signal()).await;
    Ok(())
}

/// Binds `host:port`. ":8080" means every interface, for IPv4 and IPv6. A name
/// such as localhost is bound on its IPv4 address first, where clients look.
async fn listen(addr: &str) -> io::Result<TcpListener> {
    if let Some(port) = addr.strip_prefix(':') {
        let port = port.parse().map_err(io::Error::other)?;
        return match listen_dual_stack(port) {
            // A host without IPv6.
            Err(error) if error.kind() != ErrorKind::AddrInUse => {
                TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await
            }
            listener => listener,
        };
    }
    let mut addrs: Vec<_> = lookup_host(addr).await?.collect();
    addrs.sort_by_key(SocketAddr::is_ipv6);
    TcpListener::bind(&addrs[..]).await
}

/// Windows keeps IPv4 out of an IPv6 socket unless it is told not to.
fn listen_dual_stack(port: u16) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::IPV6, Type::STREAM, None)?;
    socket.set_only_v6(false)?;
    // As tokio does. On Windows this option would let two servers share a port.
    #[cfg(unix)]
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
    socket.listen(1024)?;
    TcpListener::from_std(socket.into())
}

/// rmcp skips a line that is not JSON without a word, as the other MCP SDKs do:
/// it has no id to answer. The log says so, and never shows the line itself.
fn log_bad_json(line: &mut Vec<u8>, bytes: &[u8]) {
    // rmcp drops longer lines itself.
    const MAX_LINE: usize = 16 << 20;
    for part in bytes.split_inclusive(|byte| *byte == b'\n') {
        if line.len() <= MAX_LINE {
            line.extend_from_slice(part);
        }
        if !part.ends_with(b"\n") {
            continue;
        }
        let whole = std::mem::take(line);
        let text = whole.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&whole);
        if whole.len() <= MAX_LINE
            && !text.trim_ascii().is_empty()
            && let Err(error) = serde_json::from_slice::<IgnoredAny>(text)
        {
            eprintln!(
                "ignored a message on stdin that is not valid JSON, so it gets no answer: {error}"
            );
        }
    }
}

async fn serve_stdio(server: Server) -> Result<(), String> {
    let (stdin, stdout) = stdio();
    let mut line = Vec::new();
    let stdin = InspectReader::new(stdin, move |bytes: &[u8]| log_bad_json(&mut line, bytes));
    let running = match server.serve((stdin, stdout)).await {
        Ok(running) => running,
        // The client closed stdin before it said anything.
        Err(ServerInitializeError::ConnectionClosed(_)) => return Ok(()),
        Err(error) => return Err(format!("stdio server error: {error}")),
    };
    running
        .waiting()
        .await
        .map(drop)
        .map_err(|error| format!("stdio server error: {error}"))
}

#[cfg(unix)]
async fn stop_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate()).expect("SIGTERM can be handled");
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

#[cfg(not(unix))]
async fn stop_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

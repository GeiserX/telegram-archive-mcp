use std::{env, io::ErrorKind, process::ExitCode};

use archive_tg_mcp::{
    client::Client,
    config::{Config, HELP, Transport, insecure_archive_url},
    http::Endpoint,
    server::Server,
    version,
};
use rmcp::{ServiceExt, service::ServerInitializeError, transport::stdio};
use tokio::net::TcpListener;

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
    if !env::var("TRANSPORT").is_ok_and(|t| t.eq_ignore_ascii_case("stdio")) {
        match dotenvy::from_path(".env") {
            Err(error) if !error.not_found() => eprintln!("could not read .env: {error}"),
            _ => {}
        }
    }
    let config = Config::load(|name| env::var(name).ok())?;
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
    // ":8080" means every interface, on a host with IPv6 or without.
    let listener = match addr.strip_prefix(':') {
        Some(port) => match TcpListener::bind(format!("[::]:{port}")).await {
            Err(error) if error.kind() != ErrorKind::AddrInUse => {
                TcpListener::bind(format!("0.0.0.0:{port}")).await
            }
            bound => bound,
        },
        None => TcpListener::bind(&addr).await,
    };
    let listener = listener.map_err(|error| format!("cannot listen on {addr}: {error}"))?;
    eprintln!("Archive-TG MCP bridge listening on {addr}{auth}");
    endpoint.serve(listener, stop_signal()).await;
    Ok(())
}

async fn serve_stdio(server: Server) -> Result<(), String> {
    let running = match server.serve(stdio()).await {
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

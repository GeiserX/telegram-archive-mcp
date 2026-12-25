//! MCP server for an Archive-TG viewer. It reads the archive through the
//! viewer's HTTP API and never talks to Telegram.

pub mod client;
pub mod config;
pub mod dotenv;
pub mod http;
mod resources;
pub mod server;
mod time;
pub mod tools;

/// The version line `--version` prints: the version, the commit and the build
/// date. The release workflow sets the last two.
pub fn version() -> String {
    format!(
        "{} ({}) {}",
        env!("CARGO_PKG_VERSION"),
        option_env!("BUILD_COMMIT").unwrap_or("none"),
        option_env!("BUILD_DATE").unwrap_or("unknown"),
    )
}

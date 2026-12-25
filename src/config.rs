//! Settings, all read from the environment.

use std::net::IpAddr;

use crate::client::Credentials;

pub const HELP: &str = "\
Environment variables:
  TRANSPORT               stdio or http (default: http)
  LISTEN_ADDR             HTTP listen address (default: 127.0.0.1:8080)
  TELEGRAM_ARCHIVE_URL    Base URL of the Archive-TG instance
  TELEGRAM_ARCHIVE_USER   Username for authentication
  TELEGRAM_ARCHIVE_PASS   Password for authentication
  TELEGRAM_ARCHIVE_TOKEN  Share token to sign in with, instead of a username and password
  MCP_AUTH_TOKEN          Bearer token for HTTP; required when LISTEN_ADDR is not loopback
  READ_ONLY               1 hides refresh_stats, the one tool that asks the viewer to do work
  MCP_ALLOWED_ORIGINS     Comma-separated browser origins allowed to call /mcp (default: none)";

/// How to reach the viewer, and what the server offers.
pub struct Config {
    pub base_url: String,
    pub credentials: Credentials,
    pub read_only: bool,
    pub transport: Transport,
}

pub enum Transport {
    Stdio,
    Http {
        addr: String,
        token: Option<String>,
        origins: Vec<String>,
    },
}

impl Config {
    /// Reads the settings through `var`, which returns `None` for an unset
    /// variable. An empty value counts as unset.
    pub fn load(var: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let var = |name: &str| var(name).filter(|value| !value.is_empty());
        let credentials = match var("TELEGRAM_ARCHIVE_TOKEN") {
            Some(token) => Credentials::Token(token),
            None => Credentials::Password {
                user: var("TELEGRAM_ARCHIVE_USER").unwrap_or_default(),
                pass: var("TELEGRAM_ARCHIVE_PASS").unwrap_or_default(),
            },
        };
        let transport = if var("TRANSPORT").is_some_and(|t| t.eq_ignore_ascii_case("stdio")) {
            Transport::Stdio
        } else {
            let addr = var("LISTEN_ADDR").unwrap_or_else(|| "127.0.0.1:8080".into());
            let token = var("MCP_AUTH_TOKEN");
            if token.is_none() && !is_loopback_addr(&addr) {
                return Err("MCP_AUTH_TOKEN is required when LISTEN_ADDR is not loopback".into());
            }
            Transport::Http {
                addr,
                token,
                origins: split_list(&var("MCP_ALLOWED_ORIGINS").unwrap_or_default()),
            }
        };
        Ok(Self {
            base_url: var("TELEGRAM_ARCHIVE_URL").unwrap_or_else(|| "http://localhost:8000".into()),
            credentials,
            read_only: read_only(&var("READ_ONLY").unwrap_or_default())?,
            transport,
        })
    }
}

/// Parses READ_ONLY. An unrecognised value is an error, not a silent "off", so
/// a typo cannot expose a tool the operator meant to hide.
fn read_only(value: &str) -> Result<bool, String> {
    match value.trim() {
        "" | "0" | "f" | "F" | "false" | "FALSE" | "False" => Ok(false),
        "1" | "t" | "T" | "true" | "TRUE" | "True" => Ok(true),
        other => Err(format!(
            "READ_ONLY must be true or false (1/0), got {other:?}"
        )),
    }
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether a listen address binds only the loopback interface. An empty host
/// (":8080") binds every interface, so it does not.
fn is_loopback_addr(addr: &str) -> bool {
    addr.rsplit_once(':').is_some_and(|(host, _)| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_matches(['[', ']'])
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}

/// Whether the viewer URL sends the password and the session cookie in
/// cleartext across a network: plain http to a host that is not loopback, not
/// a private address and not a single-label name such as a Compose service.
pub fn insecure_archive_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    let Some(host) = url.host_str().filter(|_| url.scheme() == "http") else {
        return false;
    };
    match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            // 100.64.0.0/10 is what Tailscale and other private networks use.
            let shared = matches!(ip.octets(), [100, 64..=127, ..]);
            !(ip.is_loopback() || ip.is_private() || ip.is_link_local() || shared)
        }
        Ok(IpAddr::V6(ip)) => {
            !(ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local())
        }
        Err(_) => {
            let private = [".internal", ".local", ".lan", ".ts.net"];
            host.contains('.') && !private.iter().any(|suffix| host.ends_with(suffix))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(vars: &[(&str, &str)]) -> Result<Config, String> {
        Config::load(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        })
    }

    #[test]
    fn defaults() {
        let config = load(&[("TELEGRAM_ARCHIVE_URL", "")]).unwrap();
        assert_eq!(config.base_url, "http://localhost:8000");
        assert!(!config.read_only);
        let Transport::Http {
            addr,
            token,
            origins,
        } = config.transport
        else {
            panic!("want http");
        };
        assert_eq!(addr, "127.0.0.1:8080");
        assert!(token.is_none() && origins.is_empty());
    }

    #[test]
    fn reads_every_variable() {
        let config = load(&[
            ("TELEGRAM_ARCHIVE_URL", "https://tg.example"),
            ("TELEGRAM_ARCHIVE_USER", "ada"),
            ("TELEGRAM_ARCHIVE_PASS", "pw"),
            ("LISTEN_ADDR", "0.0.0.0:9000"),
            ("MCP_AUTH_TOKEN", "s3cret"),
            (
                "MCP_ALLOWED_ORIGINS",
                "https://a.example, ,https://b.example",
            ),
            ("READ_ONLY", "1"),
        ])
        .unwrap();
        assert_eq!(config.base_url, "https://tg.example");
        assert!(config.read_only);
        assert!(
            matches!(config.credentials, Credentials::Password { user, pass } if user == "ada" && pass == "pw")
        );
        let Transport::Http { token, origins, .. } = config.transport else {
            panic!("want http");
        };
        assert_eq!(token.as_deref(), Some("s3cret"));
        assert_eq!(origins, ["https://a.example", "https://b.example"]);
    }

    #[test]
    fn a_share_token_replaces_the_password() {
        let config = load(&[
            ("TELEGRAM_ARCHIVE_USER", "ada"),
            ("TELEGRAM_ARCHIVE_TOKEN", "abc"),
        ])
        .unwrap();
        assert!(matches!(config.credentials, Credentials::Token(token) if token == "abc"));
    }

    #[test]
    fn a_public_listener_needs_a_token() {
        assert!(load(&[("LISTEN_ADDR", ":8080")]).is_err());
        assert!(load(&[("LISTEN_ADDR", ":8080"), ("TRANSPORT", "STDIO")]).is_ok());
    }

    #[test]
    fn read_only_refuses_a_typo() {
        for (value, want) in [("", false), ("0", false), ("False", false)] {
            assert_eq!(read_only(value), Ok(want), "{value:?}");
        }
        for value in ["1", "t", "T", "true", "TRUE", "True"] {
            assert_eq!(read_only(value), Ok(true), "{value:?}");
        }
        for value in ["yes", "on", "tRuE"] {
            assert!(read_only(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn loopback_addresses() {
        for (addr, want) in [
            ("127.0.0.1:8080", true),
            ("[::1]:8080", true),
            ("LOCALHOST:8080", true),
            (":8080", false),
            ("0.0.0.0:8080", false),
            ("10.0.0.5:8080", false),
            ("example.com:80", false),
            ("no-port", false),
        ] {
            assert_eq!(is_loopback_addr(addr), want, "{addr}");
        }
    }

    #[test]
    fn insecure_urls() {
        for (url, want) in [
            ("http://localhost:8000", false),
            ("http://127.0.0.1:8000", false),
            ("http://telegram-viewer:8000", false),
            ("http://192.168.1.10:8000", false),
            ("http://[fd00::1]:8000", false),
            ("https://archive.example.com", false),
            ("http://host.docker.internal:8000", false),
            ("http://nas.local:8000", false),
            ("http://nas.lan", false),
            ("http://nas.tail1234.ts.net:8000", false),
            ("http://100.64.0.1:8000", false),
            ("http://100.127.255.254", false),
            ("http://100.63.0.1", true),
            ("http://100.128.0.1", true),
            ("http://local.example.com", true),
            ("http://archive.example.com", true),
            ("http://203.0.113.7:8000", true),
            ("http://[2001:db8::1]:8000/api", true),
        ] {
            assert_eq!(insecure_archive_url(url), want, "{url}");
        }
    }
}

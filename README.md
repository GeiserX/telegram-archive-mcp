<p align="center">
  <img src="https://raw.githubusercontent.com/GeiserX/archive-tg-mcp/main/docs/images/banner.svg" alt="archive-tg-mcp" width="900"/>
</p>

<h1 align="center">archive-tg-mcp</h1>

<p align="center">
  <a href="https://www.npmjs.com/package/archive-tg-mcp"><img src="https://img.shields.io/npm/v/archive-tg-mcp?style=flat-square&logo=npm" alt="npm"/></a>
  <a href="https://github.com/GeiserX/archive-tg-mcp/actions/workflows/ci.yml"><img src="https://github.com/GeiserX/archive-tg-mcp/actions/workflows/ci.yml/badge.svg" alt="CI"/></a>
  <a href="https://github.com/GeiserX/archive-tg-mcp/blob/main/LICENSE"><img src="https://img.shields.io/github/license/GeiserX/archive-tg-mcp?style=flat-square" alt="License"/></a>
  <a href="https://hub.docker.com/r/drumsergio/telegram-archive-mcp"><img src="https://img.shields.io/docker/pulls/drumsergio/telegram-archive-mcp?style=flat-square&logo=docker" alt="Docker Pulls"/></a>
  <a href="https://codecov.io/gh/GeiserX/archive-tg-mcp"><img src="https://codecov.io/gh/GeiserX/archive-tg-mcp/graph/badge.svg" alt="codecov"/></a>
  <a href="https://www.tensorblock.co/mcp/servers/github-geiserx-telegram-archive-mcp-4f576153"><img src="https://mcp-index.tensorblock.co/v1/servers/github-geiserx-telegram-archive-mcp-4f576153/badge.svg" alt="Indexed on TensorBlock MCP Index" /></a>
</p>

<p align="center"><strong>An MCP server for any <a href="https://github.com/GeiserX/Archive-TG">Archive-TG</a> instance. LLMs use it to search messages, browse chats and read archived Telegram history.</strong></p>

The npm package is now `archive-tg-mcp` (formerly telegram-archive-mcp). Install it with `npm install -g archive-tg-mcp`. If you have the old package installed globally, run `npm uninstall -g telegram-archive-mcp` first. Both `archive-tg-mcp` and `telegram-archive-mcp` run the same server. If your client uses `npx`, change the package argument to `archive-tg-mcp`.

## Features

- One small static Rust binary, built on the [official MCP SDK](https://github.com/modelcontextprotocol/rust-sdk). The Docker image is about 10 MB and holds nothing else.
- Speaks MCP 2026-07-28 and every earlier revision down to 2024-11-05 on stdio and Streamable HTTP. Clients that still use the `initialize` handshake work unchanged.
- Search one chat or every chat at once, read a chat page by page, one calendar day in your timezone, or the conversation around one message.
- See what was deleted or edited, with the earlier text of an edited message, and find every message with a #hashtag.
- Forum topics, pinned messages, folders, a chat's files, archived accounts and per-chat statistics.
- The photo attached to a message, returned as an image the model can look at and scaled to 1568 pixels when larger (`get_media`).
- Every tool is read-only except `refresh_stats`; `READ_ONLY=1` hides that one too.
- Signs in with a viewer login (`TELEGRAM_ARCHIVE_USER` and `TELEGRAM_ARCHIVE_PASS`) or a share token (`TELEGRAM_ARCHIVE_TOKEN`) that opens only the chats you choose.
- HTTP listens on loopback by default, checks `Origin`, caps request bodies, and requires `MCP_AUTH_TOKEN` on any other address.
- Works with Archive-TG 10 and 9.x. Ships as an npm package, a Docker image, and binaries for Linux, macOS and Windows on amd64 and arm64.

## Install

Every client below runs the server over stdio. Set the URL, user and password of your Archive-TG viewer. If the viewer is anonymous (it has no login), leave out the user and password.

**Claude Code**

```sh
claude mcp add --env TELEGRAM_ARCHIVE_URL=http://localhost:8000 \
  --env TELEGRAM_ARCHIVE_USER=admin --env TELEGRAM_ARCHIVE_PASS=your-viewer-password \
  --transport stdio telegram-archive -- npx -y archive-tg-mcp
```

**Claude Desktop** (`claude_desktop_config.json`) and **Cursor** (`~/.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "telegram-archive": {
      "command": "npx",
      "args": ["-y", "archive-tg-mcp"],
      "env": {
        "TELEGRAM_ARCHIVE_URL": "http://localhost:8000",
        "TELEGRAM_ARCHIVE_USER": "admin",
        "TELEGRAM_ARCHIVE_PASS": "your-viewer-password"
      }
    }
  }
}
```

**VS Code** (`.vscode/mcp.json`, asks for the password once)

```json
{
  "inputs": [
    { "type": "promptString", "id": "tg-pass", "description": "Archive-TG viewer password", "password": true }
  ],
  "servers": {
    "telegram-archive": {
      "type": "stdio",
      "command": "npx",
      "args": ["-y", "archive-tg-mcp"],
      "env": {
        "TELEGRAM_ARCHIVE_URL": "http://localhost:8000",
        "TELEGRAM_ARCHIVE_USER": "admin",
        "TELEGRAM_ARCHIVE_PASS": "${input:tg-pass}"
      }
    }
  }
}
```

**Codex** (`~/.codex/config.toml`)

```toml
[mcp_servers.telegram-archive]
command = "npx"
args = ["-y", "archive-tg-mcp"]
env = { TELEGRAM_ARCHIVE_URL = "http://localhost:8000", TELEGRAM_ARCHIVE_USER = "admin", TELEGRAM_ARCHIVE_PASS = "your-viewer-password" }
```

**Docker**, for any client above: use `docker` as the command with these arguments, and a release tag from the [releases page](https://github.com/GeiserX/archive-tg-mcp/releases), never `latest`:

```sh
docker run -i --rm -e TELEGRAM_ARCHIVE_URL -e TELEGRAM_ARCHIVE_USER -e TELEGRAM_ARCHIVE_PASS drumsergio/telegram-archive-mcp:vX.Y.Z
```

Inside the container `localhost` is the container itself. For a viewer on the same machine, set `TELEGRAM_ARCHIVE_URL` to `http://host.docker.internal:8000` on Docker Desktop. On a Linux host, add `--network host` and use `http://127.0.0.1:8000`, or join the viewer's network with `--network <project>_telegram-network` and use `http://telegram-viewer:8000` ([details](https://geiserx.github.io/archive-tg-mcp/getting-started/#reach-the-viewer-from-the-container)).

The npm package downloads the release binary on first start and checks it against the checksums published with the package, so it also works with npm 12, which skips install scripts. A long-running HTTP server (Docker Compose), the release binaries and local builds are in [Getting started](https://geiserx.github.io/archive-tg-mcp/getting-started/).

## Tools

| Tool | What it does |
|---|---|
| `list_chats` | Lists chats, most recent first; filter by `search` (name), `archived` or `folder`. Each chat's `ref` is the `chat_id` the other tools take. |
| `list_folders` | Lists your Telegram folders. |
| `list_accounts` | Lists the Telegram accounts the archive holds. |
| `search_all_chats` | Searches message text in every chat at once. |
| `search_messages` | Searches one chat, optionally one forum topic. |
| `search_tag` | Finds the messages with a #hashtag or $CASHTAG. |
| `get_messages` | Reads a chat newest first, by offset or keyset cursor, optionally one forum topic. |
| `get_message_context` | Returns one message with the messages before and after it. |
| `get_messages_by_date` | Returns every message of one calendar day in a timezone. |
| `get_pinned_messages` | Returns a chat's pinned messages. |
| `list_changes` | Lists deleted and edited messages and new transcripts. |
| `get_message_versions` | Returns the earlier text of an edited message. |
| `get_topics` | Lists a forum group's topics; their ids feed `topic_id`. |
| `get_chat_stats` | Message and media counts and size of one chat. |
| `list_media` | Lists a chat's photos and files. |
| `get_media` | The photo attached to a message, as an image, or the file's details. |
| `refresh_stats` | Makes the viewer recalculate archive-wide statistics. Hidden with `READ_ONLY=1`. |

Every tool returns structured content with an output schema, alongside the same JSON as text. Arguments and defaults are on [Usage](https://geiserx.github.io/archive-tg-mcp/usage/).

## Documentation

The full documentation is at [geiserx.github.io/archive-tg-mcp](https://geiserx.github.io/archive-tg-mcp/).

- [Getting started](https://geiserx.github.io/archive-tg-mcp/getting-started/): Docker, Docker Compose, npm, release binary, local build
- [Configuration](https://geiserx.github.io/archive-tg-mcp/configuration/): environment variables and client configuration
- [Usage](https://geiserx.github.io/archive-tg-mcp/usage/): the 5 resources and 17 tools, paging, reading one day at a time
- [Development](https://geiserx.github.io/archive-tg-mcp/development/): testing, contributing, credits
- [Related projects](https://geiserx.github.io/archive-tg-mcp/related/): Archive-TG, other MCP servers, where this one is listed

## Useful tools & discounts

A server to run Archive-TG and this MCP server, and encrypted off-site storage for the archive, with their discounts, are on the docs page **[Tools & Discounts](https://geiserx.github.io/archive-tg-mcp/tools/)**.

- **[CashPilot](https://github.com/GeiserX/CashPilot)** — another project by the same author: a self-hosted dashboard that puts idle homelab hardware to work.
- More tools and discounts across GeiserX projects: **[geiserx.github.io/referrals](https://geiserx.github.io/referrals/)**.

<sub>Some links above may be affiliate links — if you use them, the author may earn a small commission at no extra cost to you, which helps keep this project maintained. Direct support: [GitHub Sponsors](https://github.com/sponsors/geiserx) · [Buy Me a Coffee](https://www.buymeacoffee.com/geiser).</sub>

## License

[GPL-3.0-or-later](https://github.com/GeiserX/archive-tg-mcp/blob/main/LICENSE)

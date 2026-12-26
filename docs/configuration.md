# Configuration

| Variable                | Default                    | Description                                      |
|-------------------------|----------------------------|--------------------------------------------------|
| `TELEGRAM_ARCHIVE_URL`  | `http://localhost:8000` (`http://telegram-viewer:8000` in Docker) | Archive-TG viewer URL (without trailing /). The server warns at startup when it is plain `http` to a public host, because the password would cross the network in cleartext. |
| `TELEGRAM_ARCHIVE_USER` | _(empty)_                  | Login username for session auth via `/api/login` |
| `TELEGRAM_ARCHIVE_PASS` | _(empty)_                  | Login password for session auth via `/api/login` |
| `TELEGRAM_ARCHIVE_TOKEN` | _(empty)_                 | A share token from the viewer. When it is set, the server signs in with it and ignores the username and password. |
| `READ_ONLY`             | `false`                    | A true value hides `refresh_stats`, the one tool that asks the viewer to do work. `1`, `t`, `true` (or `T`, `TRUE`, `True`) hide it; `0`, `f`, `false` (or `F`, `FALSE`, `False`) or unset keep it. Anything else stops the server, so a typo never leaves it on. |
| `TRANSPORT`             | `http` (`stdio` in Docker and npm) | `stdio` or `http` |
| `LISTEN_ADDR`           | `127.0.0.1:8080` (`0.0.0.0:8080` in Docker) | HTTP listen address |
| `MCP_AUTH_TOKEN`        | _(empty)_                  | Bearer token for HTTP. Required when `LISTEN_ADDR` is not loopback (`:8080` binds every interface, so it needs one too); clients send `Authorization: Bearer <token>`. |
| `MCP_ALLOWED_ORIGINS`   | _(empty)_                  | Comma-separated browser origins (e.g. `https://inspector.example`) allowed to call `/mcp` cross-origin. They pass the Origin check, get CORS headers, and their preflight is answered without the token. Requests without an `Origin` header, which is every non-browser client, are not affected. |

Set them in the environment. Over HTTP, the server also reads a `.env` file in its working directory (start from `.env.example`), and the environment wins over the file. On stdio, the default in Docker and npm, it does not read `.env`: put the variables in your MCP client's configuration.

A value in `.env` is read as it is written, up to the end of the line. Put it in single quotes when it contains ` #` or starts with a double quote. Put it in double quotes when it starts with an apostrophe.

## Which login to use

If the viewer is anonymous (it has no login), leave `TELEGRAM_ARCHIVE_USER`, `TELEGRAM_ARCHIVE_PASS` and `TELEGRAM_ARCHIVE_TOKEN` empty. The rest of this section is for a viewer with a login.

Create a viewer login for this server in Archive-TG, instead of using the master login. You then choose which chats an assistant can read, and you can remove the login without changing your own. A share token does the same without a username.

Two features need the master login: the `refresh_stats` tool and the `telegram-archive://status` resource.

The viewer keeps at most 10 sessions per login. Each start of this server opens one, so with a login of its own it never signs you out of the browser.

## Client configuration

With the npm package, the client starts the server itself and talks to it over stdio. For Claude Desktop or Cursor (the [README](https://github.com/GeiserX/Archive-TG-MCP#install) has Claude Code, VS Code, Codex and Docker too):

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

Run as an HTTP server (`TRANSPORT=http`, see [Getting started](getting-started.md#docker-compose-http)), it listens on `/mcp`. Point a client that supports HTTP servers at it and send `MCP_AUTH_TOKEN` as a bearer token:

```json
{
  "mcpServers": {
    "telegram-archive": {
      "type": "http",
      "url": "http://127.0.0.1:8080/mcp",
      "headers": { "Authorization": "Bearer your-mcp-auth-token" }
    }
  }
}
```

## Protocol versions

The server speaks MCP 2026-07-28 and every earlier revision down to 2024-11-05, on stdio and on HTTP. A client that opens with `initialize` gets the 2025-11-25 behaviour; a 2026-07-28 client calls `server/discover` and sends its version with each request. Nothing needs configuring for either.

## HTTP hardening

- `Origin` is checked on every request: a browser page from another site gets 403 unless its origin is in `MCP_ALLOWED_ORIGINS`.
- Request bodies over 4 MiB are refused, and slow or idle connections are closed (30 s for headers or between requests, 60 s for the body).
- A request that arrives over the loopback interface must name the loopback in `Host` (`localhost`, `127.0.0.1` or `[::1]`), which stops a DNS-rebinding page from reaching the server. A reverse proxy on the same machine should set `Host` to `localhost` when it forwards.
- The endpoint is stateless: it never issues an `Mcp-Session-Id`.
- `/mcp` takes `POST` only and answers with JSON. `GET` and `DELETE` get 405: the server pushes no notifications and keeps no sessions, so there is no stream to open.

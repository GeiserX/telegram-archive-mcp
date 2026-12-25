# Getting started

## Docker (stdio)

The image runs the server over stdio by default, so any MCP client can start it like a local binary. Use a release tag from the [releases page](https://github.com/GeiserX/archive-tg-mcp/releases), never `latest`:

```sh
docker run -i --rm \
  -e TELEGRAM_ARCHIVE_URL=http://host.docker.internal:8000 \
  -e TELEGRAM_ARCHIVE_USER=your-username -e TELEGRAM_ARCHIVE_PASS=your-password \
  drumsergio/telegram-archive-mcp:vX.Y.Z
```

Inside the container `localhost` is the container itself; reach a viewer on the host through `host.docker.internal` (Docker Desktop) or the host's address.

## Docker Compose (HTTP)

To run it next to the viewer as a long-running HTTP server, switch the transport to HTTP and set a token. Inside the container it listens on `0.0.0.0:8080`, and it refuses to start on that address without `MCP_AUTH_TOKEN`:

```yaml
services:
  archive-tg-mcp:
    image: drumsergio/telegram-archive-mcp:vX.Y.Z
    ports:
      - "127.0.0.1:8080:8080"
    environment:
      - TRANSPORT=http
      - MCP_AUTH_TOKEN=a-long-random-token   # clients send it as "Authorization: Bearer ..."
      - TELEGRAM_ARCHIVE_URL=http://telegram-viewer:8000   # the Archive-TG viewer, on the same Docker network
      - TELEGRAM_ARCHIVE_USER=your-username
      - TELEGRAM_ARCHIVE_PASS=your-password
      - READ_ONLY=1   # optional: hide refresh_stats
```

The container runs as an unprivileged user (uid 65532). The image holds the binary and the CA certificates only, with no shell, so `docker exec` has nothing to run in it. Images before the 2026-07-28 upgrade started HTTP on the container's loopback, which no port mapping can reach; with those, set `LISTEN_ADDR=0.0.0.0:8080` as well.

## npm (stdio transport)

```sh
npx archive-tg-mcp
```

Or install globally:

```sh
npm install -g archive-tg-mcp
archive-tg-mcp
```

If the old `telegram-archive-mcp` package is installed globally, run `npm uninstall -g telegram-archive-mcp` first. Both packages contain the `telegram-archive-mcp` command, and npm refuses to replace it.

This downloads the pre-built binary from GitHub Releases for your platform, checks its SHA-256 against the `checksums.txt` published inside the npm package, and runs it with stdio transport. The download happens on install, or on first start when the package manager skipped install scripts (npm 12, pnpm, Bun do by default).

## Local build

```sh
git clone https://github.com/GeiserX/archive-tg-mcp
cd archive-tg-mcp

# (optional) create .env from the sample
cp .env.example .env && $EDITOR .env

cargo run --release
```

[rustup](https://rustup.rs) installs the pinned Rust version by itself. The build also needs a C compiler. To build the Docker image instead, run `docker build -t archive-tg-mcp .`.

See [Configuration](configuration.md) for the environment variables.

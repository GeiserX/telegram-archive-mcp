# syntax=docker/dockerfile:1
# Builds the static Linux binary and an image that holds nothing else. The
# release takes its Linux archives out of this image, so both ship one binary.
#   docker build -t archive-tg-mcp .
FROM rust:1.100.1-alpine3.25@sha256:1906bb6dd3d6de828a5b0707f06fb35c1f1de4e79c3bceb0193df54e7caa6d32 AS build
# The base image can lag the CA bundle; take the current one, which drops
# the compromised eMudhra (emSign) intermediates.
RUN apk upgrade --no-cache ca-certificates-bundle && apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
ARG BUILD_COMMIT=none
ARG BUILD_DATE=unknown
ARG TARGETARCH
# The image already has the toolchain rust-toolchain.toml names, so that file
# stays out: rustup would fetch the lint components for it.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,id=archive-tg-mcp-target-$TARGETARCH,target=/src/target \
    cargo build --release --locked && cp target/release/telegram-archive-mcp /

FROM scratch
LABEL io.modelcontextprotocol.server.name="io.github.GeiserX/archive-tg-mcp"
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /telegram-archive-mcp /usr/local/bin/telegram-archive-mcp
# Any non-root uid works; 65532 is the conventional "nonroot".
USER 65532:65532
EXPOSE 8080
# stdio by default, as the MCP registry entry declares, so a client can run
#   docker run -i --rm -e TELEGRAM_ARCHIVE_URL=... drumsergio/telegram-archive-mcp:<version>
# For a long-running HTTP server (Docker Compose) set TRANSPORT=http and
# MCP_AUTH_TOKEN: the server listens on 0.0.0.0:8080 inside the container and
# refuses to start without a token on a non-loopback address.
ENV TRANSPORT=stdio
ENV LISTEN_ADDR=0.0.0.0:8080
ENV TELEGRAM_ARCHIVE_URL=http://telegram-viewer:8000
ENTRYPOINT ["/usr/local/bin/telegram-archive-mcp"]

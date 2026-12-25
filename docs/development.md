# Development

## Testing

```bash
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
node --test
```

- `tests/cli.rs` runs the real executable: its flags, its settings, and stdio once as a 2026-07-28 client (`server/discover`, no handshake) and once as a legacy client (`initialize`, then `tools/call`).
- `tests/http.rs` covers the HTTP endpoint: both protocol eras, the bearer token, the Origin and Host checks, CORS and the body limit.
- `tests/tools.rs` calls every tool against a fake viewer. It checks the request the viewer gets, and the answer against the tool's `outputSchema`.
- `tests/media.rs` covers images: formats, scaling, transparency, orientation and the size limits.
- `tests/client.rs` covers the viewer client: sign-in, expired sessions, redirects and error texts.
- `postinstall.test.js` covers the npm installer's URL and checksum checks. `rename.test.js` checks that every file names the same version, and that both npm commands start the server.

In a checkout, run `npm install --ignore-scripts` if you need the Node dependencies. The postinstall step downloads a release binary and checks it against `checksums.txt`, which is only bundled when the package is published, so without the flag it stops with "checksums.txt is not bundled".

For a manual check, [MCP Inspector](https://modelcontextprotocol.io/docs/tools/inspector) connects over stdio or HTTP and shows each call.

## Releasing

1. Set the new version in `Cargo.toml`, `package.json` and `server.json` (three places), and run `cargo update --workspace` for `Cargo.lock`.
2. Add the version's entry to `CHANGELOG.md`. It becomes the release notes.
3. Merge, then push the tag `vX.Y.Z`. The release workflow builds the six archives and the Docker image, signs and notarizes the macOS binaries, and publishes the GitHub release. The npm package and the MCP Registry entry follow.

`.github/workflows/build.yml` builds the same archives and images on every pull request, without publishing them.

## Contributing

Feel free to dive in! [Open an issue](https://github.com/GeiserX/archive-tg-mcp/issues/new) or submit PRs.

Archive-TG MCP follows the [Contributor Covenant](http://contributor-covenant.org/version/2/1/) Code of Conduct.

## Maintainers

[@GeiserX](https://github.com/GeiserX).

## Credits

[Archive-TG](https://github.com/GeiserX/Telegram-Archive) -- Telegram message archival and search

[rmcp](https://github.com/modelcontextprotocol/rust-sdk) -- the official Rust SDK for MCP

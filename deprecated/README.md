# Final release of telegram-archive-mcp

Keep the forwarding package out of the normal release workflow. Its launcher writes the warning to stderr so the MCP client can read stdout.

Leave the repository variable `MCP_REGISTRY_READY` unset through step 3. Both the npm and registry jobs require it. The registry workflow also checks it when run manually.

0. On release day, rename `GeiserX/telegram-archive-mcp` to `GeiserX/Archive-TG-MCP`. The release workflow and the installer use this repository. Update the release URLs and image references. Commit the version changes together before tagging `v0.5.0`.
   - Check that `version` is `0.5.0` in `Cargo.toml`, `Cargo.lock` and the root `package.json`, and that `CHANGELOG.md` has its entry.
   - Set both `version` and `packages[0].version` in `server.json` to `0.5.0` and update the OCI identifier to end in `:v0.5.0`.
   - Pin the forwarding package's `archive-tg-mcp` dependency to `0.5.0` and check that the forwarding package's own version is unused and newer than the previous release.
1. Tag the release and wait for the release workflow to upload the archives and checksums. From a clean checkout of that tag, download its `checksums.txt` into the repository root. Check the six archive entries against the release and confirm that `npm pack --dry-run` includes the file. Sergio runs `npm publish --access public` with his browser login and one-time password. After the first publish, configure Trusted Publishing for `archive-tg-mcp` on npmjs.com with `GeiserX/Archive-TG-MCP` and `release.yml`.
2. Check that the dependency in `deprecated/telegram-archive-mcp/package.json` matches the published version. From that directory, publish the final `telegram-archive-mcp` with `npm publish --access public`. Use the browser login and one-time password if npm requires two-factor authentication.
3. Run `npm deprecate telegram-archive-mcp "Renamed to archive-tg-mcp. Installed globally? Run: npm uninstall -g telegram-archive-mcp && npm install -g archive-tg-mcp"`.
4. Set `MCP_REGISTRY_READY=true` and run the MCP Registry workflow on the release tag. Leave the variable enabled for future releases.
5. Check Glama’s listing, install command and links after the registry refresh.

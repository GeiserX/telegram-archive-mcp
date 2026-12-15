# Final release of telegram-archive-mcp

Keep this package out of the normal release workflow. The launcher sends its warning to stderr so the MCP client can still read stdout.

Before tagging the first renamed release, set the repository variable `DEFER_MCP_REGISTRY` to `true`. This lets the npm packages reach users before the registry changes. Confirm that npm trusts the renamed repository and release workflow.

1. Publish `archive-tg-mcp` through the release workflow. Confirm the version on npm.
2. In `telegram-archive-mcp/package.json` here, pin the dependency to that version. The proposed shim version is 0.4.4. Check that it exceeds the last old release and is unused. Publish only this subdirectory as `telegram-archive-mcp`.
3. Run `npm deprecate telegram-archive-mcp "Renamed to archive-tg-mcp"`.
4. Run the MCP Registry workflow on the release tag. Check that Glama shows the new install command and links. Remove `DEFER_MCP_REGISTRY` to resume automatic registry releases.

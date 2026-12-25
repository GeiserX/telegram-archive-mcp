# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). Older releases are on the [releases page](https://github.com/GeiserX/archive-tg-mcp/releases).

## [0.5.0] - 2026-12-25

The project is now called **archive-tg-mcp**, like Archive-TG itself, and the server is written in Rust. Your configuration keeps working: the environment variables, the tool names, the Docker image name and the `telegram-archive-mcp` command are the same.

### Changed

- The npm package is `archive-tg-mcp`. In a client that uses `npx`, change the package argument to it. The old package forwards to the new one. If the old package is installed globally, run `npm uninstall -g telegram-archive-mcp` before you install the new one, because both contain the `telegram-archive-mcp` command.
- The server is rewritten in Rust on the official MCP SDK. The Docker image is about 10 MB and holds only the binary and the CA certificates, so it has no shell.
- `GET /mcp` answers 405 to every client. Legacy clients used to get an event stream that stayed empty.
- Idle HTTP connections close after 30 seconds instead of 120.
- `telegram-archive://health` needs no login, and shows a viewer whose database is down as `degraded` instead of failing.
- `get_messages_by_date` no longer skips imported messages whose ids are out of order with their dates.
- Values in a `.env` file are read as they are written, so `$NAME` in a password is no longer replaced. A line that is not `NAME=value` stops the server.
- `get_messages` refuses a `before_` cursor together with an `after_` cursor. The viewer used to follow one and ignore the other.
- The new logo and colours match Archive-TG.

### Added

- Support for Archive-TG 10, whose dates end in `Z`. Viewers on 9.x still work.
- `list_changes`: deleted messages, edits with their old and new text, and new transcripts.
- `get_message_versions`: the earlier text of an edited message.
- `search_tag`: the messages with a #hashtag or $CASHTAG.
- `list_media`: a chat's photos and files.
- `list_accounts`: the Telegram accounts the archive holds.
- `telegram-archive://status`: backup, listener, media and database health.
- `deleted_only`, `edited_only`, `hide_service` and `hide_pending_media` on `get_messages` and `search_messages`. The last two are on `get_messages_by_date` too.
- `after_date` on `get_messages`, to read forward from a date, and `offset` on `search_messages`.
- `folder` on `list_chats`: a folder's `ref`, which is never mixed up with a folder of another account.
- `TELEGRAM_ARCHIVE_TOKEN`: sign in with a share token instead of a username and password.
- Viewers in anonymous mode work. The server used to stop, because their login sets no cookie.

[0.5.0]: https://github.com/GeiserX/archive-tg-mcp/releases/tag/v0.5.0

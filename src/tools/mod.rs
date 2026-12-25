//! The MCP tools: what each one is called, takes and returns, and the calls to
//! the viewer behind it.

mod args;
mod by_date;
mod context;
mod media;
mod messages;
mod scale;

use std::sync::Arc;

use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations};
use serde_json::{Value, json};

use self::args::{Args, MAX_INTEGER, Param, schema};
use crate::client::{Client, Error, Reply, segment};

/// A finished call, or a sentence that says why it failed. Both reach the
/// model: a failure becomes an `isError` result it can act on.
type Outcome = Result<CallToolResult, String>;

impl From<Error> for String {
    fn from(error: Error) -> Self {
        error.to_string()
    }
}

/// Builds a tool with its title and all four behaviour hints, so no client
/// falls back on the spec defaults (destructive, open world). Every tool reads
/// a closed, self-hosted archive; the only one that is not read-only,
/// refresh_stats, recomputes statistics and destroys nothing.
fn tool(
    name: &'static str,
    title: &str,
    description: &'static str,
    params: Vec<Param>,
    output: Value,
) -> Tool {
    let Value::Object(output) = output else {
        unreachable!("output schemas are objects");
    };
    Tool::new(name, description, schema(params))
        .with_title(title)
        .with_raw_output_schema(Arc::new(output))
        .with_annotations(
            ToolAnnotations::with_title(title)
                .read_only(name != "refresh_stats")
                .destructive(false)
                .idempotent(true)
                .open_world(false),
        )
}

/// Every tool, in the order clients list them.
pub fn all(read_only: bool) -> Vec<Tool> {
    let mut tools = vec![
        tool(
            "list_chats",
            "List archived chats",
            "List archived Telegram chats, most recent first. Use this first: each chat's ref is the chat_id the other tools take. Each row also carries id (the numeric Telegram chat id), type, accounts (the archive account ids holding the chat), and its title or name. Narrow it with search (by name), archived or folder (from list_folders). The answer is {chats, total, limit, offset, has_more}; page with offset while has_more is true.",
            vec![
                Param::integer("limit", 1, Some(500), "Maximum chats to return, 1 to 500 (default 100).").with("default", 100),
                Param::integer("offset", 0, Some(i64::from(i32::MAX)), "Number of chats to skip (default 0).").with("default", 0),
                Param::string("search", "Keep chats whose title, first or last name, or username contains this text, case-insensitive (e.g. \"climbing\").").with("maxLength", 200),
                Param::boolean("archived", "true keeps only chats archived in Telegram, false only the others. Omit for both."),
                Param::string("folder", "Keep only the chats of one Telegram folder: its ref from list_folders. Needs Archive-TG 10; when a folder has no ref, use folder_id."),
                Param::integer("folder_id", 0, Some(MAX_INTEGER), "Keep only the chats of one Telegram folder, by its numeric id from list_folders. Two accounts can use the same id for different folders; folder has no such clash."),
            ],
            object(json!({
                "chats": rows("One row per chat: ref (the chat_id other tools take), id (numeric Telegram chat id), type, accounts, and its title or name."),
                "total": {"type": "integer", "description": "Chats matching the filters, across all pages."},
                "limit": {"type": "integer"},
                "offset": {"type": "integer"},
                "has_more": {"type": "boolean", "description": "True when another page follows; call again with offset + limit."},
            })),
        ),
        tool(
            "list_folders",
            "List chat folders",
            "List the Telegram chat folders (Telegram's dialog filters, such as Work or Family). Pass a folder's ref to list_chats as folder to see the chats inside it.",
            vec![],
            object(json!({"folders": rows("One row per Telegram folder: ref (the folder list_chats takes), id (its folder_id) and title.")})),
        ),
        tool(
            "list_accounts",
            "List archived accounts",
            "List the Telegram accounts this archive backs up, as {accounts: [{id, label}]}. The ids are the ones in a chat's accounts. Useful when the archive holds more than one account.",
            vec![],
            object(json!({"accounts": rows("One row per archived account: id and label.")})),
        ),
        tool(
            "search_all_chats",
            "Search every chat",
            "Search message text across every chat this archive login may see, newest first. Matching is by word prefix on the viewer's full-text index. Each hit names its chat, and chat.ref is the chat_id for get_message_context or get_messages. Use search_messages instead to search one known chat. Needs an Archive-TG viewer with cross-chat search; an older viewer answers 404.",
            vec![
                query("Words to find (e.g. \"climbing gym address\")."),
                Param::integer("limit", 1, Some(100), "Maximum hits to return, 1 to 100 (default 20).").with("default", 20),
                Param::integer("offset", 0, Some(5000), "Hits to skip, 0 to 5000 (default 0).").with("default", 0),
            ],
            object(json!({
                "query": {"type": "string"},
                "limit": {"type": "integer"},
                "offset": {"type": "integer"},
                "has_more": {"type": "boolean", "description": "True when more hits follow; call again with offset + limit."},
                "total": {"type": ["integer", "null"], "description": "Hits in all. Null on the pages after the first, and missing on an older viewer."},
                "total_capped": {"type": ["boolean", "null"], "description": "True when counting stopped early, so there are more hits than total. Null on the pages after the first."},
                "indexed": {"type": "boolean", "description": "False while the viewer is still building its search index, so hits may be missing."},
                "results": rows("Hits, newest first: id, date (UTC), text, sender_name, topic_title, matched_in, and chat {ref, title, type, ...}. chat.ref is the chat_id other tools take."),
            })),
        ),
        tool(
            "search_messages",
            "Search one chat",
            "Search the messages of one chat for a keyword, newest first, and return the matching messages with the same fields as get_messages. Use search_all_chats when you do not know the chat. To read the conversation around a hit, pass its id to get_message_context.",
            [
                vec![
                    chat_id(),
                    query("Text to find in the message text (e.g. \"invoice\")."),
                    Param::integer("limit", 1, Some(200), "Maximum messages to return, 1 to 200 (default 20).").with("default", 20),
                    Param::integer("offset", 0, Some(100_000), "Matches to skip, 0 to 100000 (default 0).").with("default", 0),
                    topic_id(),
                ],
                change_filters(),
                clutter_filters(),
            ]
            .into_iter()
            .flatten()
            .collect(),
            messages_output(),
        ),
        tool(
            "search_tag",
            "Find a hashtag",
            "Find the messages that carry one #hashtag or $CASHTAG, newest first, in one chat or in every chat this login may see. It matches the whole tag in the message text, where search_all_chats also matches longer words that start the same.",
            vec![
                    Param::string("tag", "The tag with its sign, e.g. \"#holiday\" or \"$BTC\".").with("minLength", 2).with("maxLength", 256).required(),
                    Param::string("chat_id", "Search only this chat: its ref from list_chats. Omit for every chat.").with("minLength", 1),
                    Param::integer("limit", 1, Some(200), "Maximum messages to return, 1 to 200 (default 50).").with("default", 50),
                    Param::integer("offset", 0, Some(5000), "Messages to skip, 0 to 5000 (default 0).").with("default", 0),
            ],
            object(json!({
                "tag": {"type": "string"},
                "results": rows("The messages, newest first. chat_ref is the chat_id other tools take."),
                "has_more": {"type": "boolean", "description": "True when more follow; call again with offset + limit."},
                "truncated": {"type": "boolean", "description": "True when the viewer stopped counting before the end."},
            })),
        ),
        tool(
            "get_messages",
            "Read a chat's messages",
            "Get messages from a Telegram chat, newest first. Page with offset, or with the keyset cursor: pass the date and id of the last message you received as before_date and before_id to get the older ones (constant time on huge chats). To read forward, pass after_date, then the date and id of the newest message you received as after_date and after_id. after_id alone returns the messages right after an id. Dates are UTC. Each message carries reply_to_msg_id and, when it has a file, media (pass the message's id to get_media).",
            [
                vec![
                    chat_id(),
                    Param::integer("limit", 1, Some(500), "Maximum messages to return, 1 to 500 (default 50).").with("default", 50),
                    Param::integer("offset", 0, Some(100_000), "Messages to skip, 0 to 100000 (default 0). Slow deep into a long chat; ignored when a cursor is given.").with("default", 0),
                    Param::string("before_date", "Keyset cursor: ISO 8601 date-time, UTC when it names no zone (e.g. 2026-06-10T18:04:17Z). Returns messages older than this instant; pair with before_id."),
                    Param::integer("before_id", 0, Some(MAX_INTEGER), "Keyset cursor: message id. Returns messages with a smaller id; pair with before_date."),
                    Param::string("after_date", "Keyset cursor: ISO 8601 date-time, UTC when it names no zone. Returns the messages right after this instant, still newest first; pair with after_id on later pages. Needs Archive-TG 10; an older viewer ignores it."),
                    Param::integer("after_id", 0, Some(MAX_INTEGER), "Returns the messages right after this message id (newer), still newest first."),
                    topic_id(),
                ],
                change_filters(),
                clutter_filters(),
            ]
            .into_iter()
            .flatten()
            .collect(),
            messages_output(),
        ),
        context::tool(),
        tool(
            "get_message_versions",
            "Read a message's earlier versions",
            "Get the earlier versions of an edited message, newest first: the text it had before each edit the archive saw. Use it when a message has an edit_date or a version_count above 0. An empty list means no earlier text was kept.",
            vec![
                chat_id(),
                Param::integer("message_id", 1, Some(MAX_INTEGER), "Id of the edited message (a message's id field).").required(),
                Param::integer("limit", 1, Some(500), "Maximum versions to return, 1 to 500 (default 100).").with("default", 100),
            ],
            object(json!({"versions": rows("Earlier versions, newest first: text, date (when that text was current), captured_at and source.")})),
        ),
        tool(
            "get_pinned_messages",
            "Read pinned messages",
            "Get every pinned message of a Telegram chat, newest first, with the same fields as get_messages. Pinned messages often hold a group's rules, addresses or key links.",
            vec![chat_id()],
            messages_output(),
        ),
        by_date::tool(),
        tool(
            "list_changes",
            "List deletions and edits",
            "List what changed in the archive, newest first: messages deleted in Telegram that the archive kept, edits, and new transcripts. An edit's old_text is the text before it, and new_text is the message's current text; for the steps between several edits, use get_message_versions. It does not list new messages. The answer is {changes, next_cursor}; pass next_cursor as cursor, with the other arguments unchanged, until it is null.",
            vec![
                Param::string("since", "Only changes at or after this ISO 8601 date-time, UTC when it names no zone (e.g. 2026-06-10T00:00:00Z)."),
                Param::string("before", "Only changes before this ISO 8601 date-time."),
                Param::string("cursor", "The next_cursor of the previous answer, to read the next older page.").with("minLength", 1),
                Param::string("chat_id", "Only the changes of this chat: its ref from list_chats. Omit for every chat.").with("minLength", 1),
                Param::boolean("reactions", "true adds the reactions people took back (default false).").with("default", false),
                Param::integer("limit", 1, Some(200), "Maximum changes to return, 1 to 200 (default 50).").with("default", 50),
            ],
            object(json!({
                "changes": rows("One row per change: kind (deleted, edited, transcript or reaction), date, chat {ref, title, type}, message_id, sender_name, and text, or old_text (before this edit) and new_text (the message's current text) for an edit."),
                "next_cursor": {"type": ["string", "null"], "description": "Pass it as cursor for the next older page; null at the end."},
            })),
        ),
        tool(
            "get_chat_stats",
            "Chat statistics",
            "Get the archive's statistics for one chat: how many messages and media files it holds, their total size, and the dates of its first and last message. Use telegram-archive://stats for the totals of the whole archive.",
            vec![chat_id()],
            json!({"type": "object"}),
        ),
        tool(
            "get_topics",
            "List forum topics",
            "List the forum topics (threads) of a forum supergroup, with message counts. Pass a topic's id as topic_id to get_messages, search_messages or get_messages_by_date to read only that thread. A chat that is not a forum has no topics.",
            vec![chat_id()],
            object(json!({"topics": rows("One row per forum topic: id (the topic_id other tools take), title, message_count, last_message_date, is_closed, is_pinned.")})),
        ),
        tool(
            "list_media",
            "List a chat's files",
            "List the photos and files of one chat, newest first, without reading its messages. It lists only files the archive has downloaded. Pass an item's message_id to get_media to look at a photo. The answer is {items, has_more}; for the next older page pass the last item's id as before_key.",
            vec![
                chat_id(),
                Param::string("types", "Keep only these kinds, separated by commas: photo, video, document, audio, voice, video_note, animation, sticker (e.g. \"photo,video\"). Omit for all."),
                Param::string("before_key", "The id of the last item you received (e.g. \"42_photo\"); returns older items.").with("minLength", 1),
                Param::string("after_key", "The id of an item; returns newer items. Not together with before_key.").with("minLength", 1),
                Param::integer("limit", 1, Some(200), "Maximum items to return, 1 to 200 (default 50).").with("default", 50),
            ],
            object(json!({
                "items": rows("One row per file: id (the media key), message_id, type, file_name, file_size, mime_type, message_date, sender_name, and text (the caption)."),
                "has_more": {"type": "boolean", "description": "True when more items follow in the same direction."},
            })),
        ),
        media::tool(),
    ];
    if !read_only {
        tools.push(tool(
            "refresh_stats",
            "Recalculate archive statistics",
            "Make the viewer recalculate the archive-wide statistics now and return them (chat, message and media counts, total size). It scans the whole archive, so it can take a while and load the viewer's database; it changes no message. Needs the viewer's master login. The cached totals in telegram-archive://stats are usually enough. Hidden when the server runs with READ_ONLY=1.",
            vec![],
            json!({"type": "object"}),
        ));
    }
    tools
}

/// Runs one tool with arguments that are not checked yet.
pub async fn call(client: &Client, tool: &Tool, args: JsonObject) -> CallToolResult {
    let outcome = match Args::check(&tool.input_schema, args) {
        Ok(args) => dispatch(client, &tool.name, &args).await,
        Err(message) => Err(message),
    };
    outcome.unwrap_or_else(|message| CallToolResult::error(vec![ContentBlock::text(message)]))
}

async fn dispatch(client: &Client, name: &str, args: &Args) -> Outcome {
    match name {
        "list_chats" => messages::list_chats(client, args).await,
        "list_folders" => json_result(&client.get("/api/folders", &[]).await?, "folders"),
        "list_accounts" => json_result(&client.get("/api/accounts", &[]).await?, ""),
        "search_all_chats" => messages::search_all_chats(client, args).await,
        "search_messages" => messages::search_messages(client, args).await,
        "search_tag" => messages::search_tag(client, args).await,
        "get_messages" => messages::get_messages(client, args).await,
        "get_message_context" => context::run(client, args).await,
        "get_message_versions" => messages::get_message_versions(client, args).await,
        "get_pinned_messages" => json_result(
            &client.get(&chat_path(args, "pinned")?, &[]).await?,
            "messages",
        ),
        "get_messages_by_date" => by_date::run(client, args).await,
        "list_changes" => messages::list_changes(client, args).await,
        "get_chat_stats" => json_result(&client.get(&chat_path(args, "stats")?, &[]).await?, ""),
        "get_topics" => json_result(
            &client.get(&chat_path(args, "topics")?, &[]).await?,
            "topics",
        ),
        "list_media" => messages::list_media(client, args).await,
        "get_media" => media::run(client, args).await,
        "refresh_stats" => json_result(&client.post("/api/stats/refresh").await?, ""),
        _ => Err(format!("unknown tool {name:?}")),
    }
}

/// An output schema. It describes the envelope and leaves the rows open: they
/// are the viewer's own JSON, whose fields grow with its versions.
fn object(properties: Value) -> Value {
    json!({"type": "object", "properties": properties})
}

fn rows(description: &str) -> Value {
    json!({"type": "array", "description": description, "items": {"type": "object"}})
}

/// The property an answer carries when hide_pending_media may have left
/// messages out: the viewer says so for the chat, not for the page.
fn pending_media_hidden() -> Value {
    json!({"type": "boolean", "description": "Present and true when hide_pending_media is on and the chat has messages whose file the archive has not downloaded yet, so some may be missing here."})
}

fn messages_output() -> Value {
    object(json!({
        "messages": rows("Archived messages as the viewer returns them: id, date (UTC), text, sender fields, reply_to_msg_id, media and more."),
        "pending_media_hidden": pending_media_hidden(),
    }))
}

fn chat_id() -> Param {
    Param::string("chat_id", "The chat's ref, as list_chats or search_all_chats returns it (an opaque string; not the numeric Telegram id).")
        .with("minLength", 1)
        .required()
}

fn topic_id() -> Param {
    Param::integer(
        "topic_id",
        1,
        Some(MAX_INTEGER),
        "Forum topic id from get_topics; keeps only that topic's messages. 1 is the General topic. Omit for the whole chat.",
    )
}

fn query(description: &str) -> Param {
    Param::string("query", description)
        .with("minLength", 1)
        .with("maxLength", 500)
        .required()
}

fn change_filters() -> Vec<Param> {
    vec![
        Param::boolean(
            "deleted_only",
            "true keeps only messages deleted in Telegram that the archive kept.",
        ),
        Param::boolean(
            "edited_only",
            "true keeps only edited messages; get_message_versions shows their earlier text.",
        ),
    ]
}

fn clutter_filters() -> Vec<Param> {
    vec![
        Param::boolean(
            "hide_service",
            "true leaves out service messages, such as \"X joined the group\".",
        ),
        Param::boolean(
            "hide_pending_media",
            "true leaves out messages whose photo or file the archive has not downloaded yet.",
        ),
    ]
}

/// The viewer's route for one part of a chat.
fn chat_path(args: &Args, part: &str) -> Result<String, Error> {
    Ok(format!(
        "/api/chats/{}/{part}",
        segment(args.required("chat_id"))?
    ))
}

/// The query of one viewer call. Values left out are not sent.
#[derive(Default)]
struct Query(Vec<(&'static str, String)>);

impl Query {
    fn add(mut self, name: &'static str, value: Option<impl ToString>) -> Self {
        self.0.extend(value.map(|value| (name, value.to_string())));
        self
    }

    /// Copies boolean filters that are on. The viewer's default is off.
    fn flags(mut self, args: &Args, names: &[&'static str]) -> Self {
        for name in names {
            self = self.add(name, args.boolean(name).filter(|on| *on));
        }
        self
    }
}

const PENDING_NOTE: &str = "This chat has messages whose file is not in the archive yet, and hide_pending_media leaves them out; call again without it to see them.";

/// Returns the viewer's JSON as text, unchanged for clients that read only
/// content, and as structuredContent. An array is wrapped as {key: [...]},
/// because structuredContent must be an object for clients before 2026-07-28.
fn json_result(reply: &Reply, key: &str) -> Outcome {
    let text = String::from_utf8_lossy(&reply.body);
    let mut structured = match serde_json::from_str(&text) {
        Ok(value @ Value::Object(_)) => value,
        Ok(value @ Value::Array(_)) if !key.is_empty() => json!({ key: value }),
        Ok(_) => {
            return Err("unexpected answer from the archive: not the JSON this tool reads".into());
        }
        Err(_) => return Err("unexpected answer from the archive: not JSON".into()),
    };
    let mut content = vec![ContentBlock::text(text)];
    if reply.pending_media_hidden {
        structured["pending_media_hidden"] = true.into();
        content.push(ContentBlock::text(PENDING_NOTE));
    }
    let mut result = CallToolResult::success(content);
    result.structured_content = Some(structured);
    Ok(result)
}

/// Returns an answer this server put together, as text and as structured
/// content.
fn structured(value: Value) -> CallToolResult {
    let mut result = CallToolResult::success(vec![ContentBlock::text(value.to_string())]);
    result.structured_content = Some(value);
    result
}

/// Decodes a page of messages.
fn message_rows(body: &[u8]) -> Result<Vec<Value>, String> {
    serde_json::from_slice(body)
        .map_err(|_| "unexpected answer from the archive: not a list of messages".into())
}

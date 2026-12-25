//! get_message_context: the conversation around one message.

use rmcp::model::Tool;
use serde_json::{Value, json};

use super::{
    Args, MAX_INTEGER, Outcome, Param, Query, chat_id, chat_path, message_rows, rows, structured,
    tool as define,
};
use crate::client::Client;

const MAX_SIDE: i64 = 50;
const DEFAULT_SIDE: i64 = 5;

pub fn tool() -> Tool {
    define(
        "get_message_context",
        "Read around a message",
        "Read the conversation around one message: the message itself with up to `before` older and `after` newer messages of the same chat, oldest first. Use it after search_messages or search_all_chats finds a hit, or to see what a reply_to_msg_id points at.",
        vec![
            chat_id(),
            message_id("Id of the message to centre on (a message's id field)."),
            Param::integer(
                "before",
                0,
                Some(MAX_SIDE),
                "Older messages to include, 0 to 50 (default 5).",
            )
            .with("default", DEFAULT_SIDE),
            Param::integer(
                "after",
                0,
                Some(MAX_SIDE),
                "Newer messages to include, 0 to 50 (default 5).",
            )
            .with("default", DEFAULT_SIDE),
        ],
        json!({
            "type": "object",
            "properties": {
                "message_id": {"type": "integer", "description": "The message asked for; it is in messages."},
                "before": {"type": "integer", "description": "How many older messages came back (fewer than asked at the start of the chat)."},
                "after": {"type": "integer", "description": "How many newer messages came back (fewer than asked at the end of the chat)."},
                "messages": rows("Oldest first: the older messages, the message itself, then the newer ones, with the same fields as get_messages."),
            },
            "required": ["message_id", "before", "after", "messages"],
        }),
    )
}

/// The message_id of a tool that looks one message up. The lookup asks for
/// `before_id = message_id + 1`, which must stay an exact integer.
pub fn message_id(description: &str) -> Param {
    Param::integer("message_id", 1, Some(MAX_INTEGER - 1), description).required()
}

/// Returns message `id` and up to `older` messages before it, newest first.
/// The viewer has no single-message route, but a lone before_id is ordered by
/// id, newest first, so `before_id = id + 1` starts at the message itself.
pub async fn message_and_older(
    client: &Client,
    args: &Args,
    id: i64,
    older: i64,
) -> Result<Vec<Value>, String> {
    let query = Query::default()
        .add("limit", Some(older + 1))
        .add("before_id", Some(id + 1));
    let reply = client.get(&chat_path(args, "messages")?, &query.0).await?;
    let found = message_rows(&reply.body)?;
    if found.first().and_then(|row| row["id"].as_i64()) != Some(id) {
        return Err(format!("message {id} not found in this chat"));
    }
    Ok(found)
}

pub async fn run(client: &Client, args: &Args) -> Outcome {
    let id = args.integer("message_id").unwrap_or_default();
    let before = args.integer("before").unwrap_or(DEFAULT_SIDE);
    let after = args.integer("after").unwrap_or(DEFAULT_SIDE);

    let mut messages = message_and_older(client, args, id, before).await?;
    let older = messages.len() - 1;
    messages.reverse();
    if after > 0 {
        let query = Query::default()
            .add("limit", Some(after))
            .add("after_id", Some(id));
        let reply = client.get(&chat_path(args, "messages")?, &query.0).await?;
        // These are the messages right after this one, newest first too.
        messages.extend(message_rows(&reply.body)?.into_iter().rev());
    }
    Ok(structured(json!({
        "message_id": id,
        "before": older,
        "after": messages.len() - older - 1,
        "messages": messages,
    })))
}

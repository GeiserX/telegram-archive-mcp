//! get_message_context: the conversation around one message.

use jiff::Timestamp;
use rmcp::model::Tool;
use serde_json::{Value, json};

use super::{
    Args, MAX_INTEGER, Outcome, Param, Query, chat_id, chat_path, message_rows, rows, structured,
    tool as define,
};
use crate::{client::Client, time};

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

/// Returns message `id`. The viewer has no single-message route, but a lone
/// before_id is ordered by id, newest first, so `before_id = id + 1` starts at
/// the message itself.
pub async fn find_message(client: &Client, args: &Args, id: i64) -> Result<Value, String> {
    let query = Query::default()
        .add("limit", Some(1))
        .add("before_id", Some(id + 1));
    page(client, args, query)
        .await?
        .into_iter()
        .next()
        .filter(|row| row["id"] == id)
        .ok_or_else(|| format!("message {id} not found in this chat"))
}

async fn page(client: &Client, args: &Args, query: Query) -> Result<Vec<Value>, String> {
    let reply = client.get(&chat_path(args, "messages")?, &query.0).await?;
    message_rows(&reply.body)
}

/// Up to `limit` messages on one side of `centre`, oldest first. Imported
/// messages can have ids out of step with their dates, so the cursor is the
/// date with the id. A 9.x viewer ignores after_date and pages the newer side
/// by id alone, so what it returns from before `centre` is left out.
async fn side(
    client: &Client,
    args: &Args,
    centre: (Timestamp, i64),
    limit: i64,
    (date_param, id_param): (&'static str, &'static str),
) -> Result<Vec<Value>, String> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let query = Query::default()
        .add("limit", Some(limit))
        .add(date_param, Some(time::format(centre.0)))
        .add(id_param, Some(centre.1));
    let mut found = Vec::new();
    for row in page(client, args, query).await? {
        let position = position(&row)?;
        if (id_param == "before_id" && position < centre)
            || (id_param == "after_id" && position > centre)
        {
            found.push((position, row));
        }
    }
    found.sort_by_key(|(position, _)| *position);
    Ok(found.into_iter().map(|(_, row)| row).collect())
}

/// Where a message stands in its chat.
fn position(message: &Value) -> Result<(Timestamp, i64), String> {
    let id = message["id"]
        .as_i64()
        .ok_or("unexpected message shape: no id")?;
    let date = time::parse(message["date"].as_str().unwrap_or_default())?;
    Ok((date, id))
}

pub async fn run(client: &Client, args: &Args) -> Outcome {
    let id = args.integer("message_id").unwrap_or_default();
    let before = args.integer("before").unwrap_or(DEFAULT_SIDE);
    let after = args.integer("after").unwrap_or(DEFAULT_SIDE);

    let message = find_message(client, args, id).await?;
    let centre = position(&message)?;
    let (mut messages, newer) = tokio::try_join!(
        side(client, args, centre, before, ("before_date", "before_id")),
        side(client, args, centre, after, ("after_date", "after_id")),
    )?;
    let (before, after) = (messages.len(), newer.len());
    messages.push(message);
    messages.extend(newer);
    Ok(structured(json!({
        "message_id": id,
        "before": before,
        "after": after,
        "messages": messages,
    })))
}

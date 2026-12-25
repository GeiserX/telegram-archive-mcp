//! get_messages_by_date: every message of one calendar day.

use jiff::{Timestamp, civil::Date, tz::TimeZone};
use rmcp::model::Tool;
use serde_json::{Value, json};

use super::{
    Args, Outcome, Param, Query, chat_id, chat_path, clutter_filters, message_rows,
    pending_media_hidden, rows, structured, tool as define, topic_id,
};
use crate::{client::Client, time};

const PAGE: i64 = 500;
const DEFAULT_LIMIT: i64 = 1000;
const MAX_LIMIT: i64 = 5000;

pub fn tool() -> Tool {
    let mut params = vec![
        chat_id(),
        Param::string("date", "The calendar day, YYYY-MM-DD (e.g. 2026-06-10).")
            .with("pattern", r"^\d{4}-\d{2}-\d{2}$")
            .required(),
        Param::string("timezone", "IANA timezone the date is expressed in (e.g. Europe/Madrid). Default UTC."),
        Param::integer("limit", 1, Some(MAX_LIMIT), "Maximum messages to return, 1 to 5000 (default 1000). When the day has more, the newest are dropped and truncated is true.").with("default", DEFAULT_LIMIT),
        topic_id(),
    ];
    params.extend(clutter_filters());
    define(
        "get_messages_by_date",
        "Read one day of a chat",
        "Get every message of a Telegram chat sent on one calendar day, oldest first. The day is taken in the given timezone (default UTC); the archive stores dates in UTC. Walks the chat with the keyset cursor, so it is cheap even on chats with hundreds of thousands of messages. Use it to answer \"what was said on <day>\"; use get_messages to page through a chat instead.",
        params,
        json!({
            "type": "object",
            "properties": {
                "date": {"type": "string", "description": "The day asked for, YYYY-MM-DD."},
                "timezone": {"type": "string", "description": "IANA timezone the day was taken in."},
                "topic_id": {"type": "integer", "description": "The forum topic filter, when one was given."},
                "count": {"type": "integer", "description": "Messages returned."},
                "truncated": {"type": "boolean", "description": "True when the day held more than limit messages and the newest were dropped."},
                "pending_media_hidden": pending_media_hidden(),
                "messages": rows("The day's messages, oldest first, with the same fields as get_messages."),
            },
            "required": ["date", "timezone", "count", "truncated", "messages"],
        }),
    )
}

pub async fn run(client: &Client, args: &Args) -> Outcome {
    let date = args.required("date");
    let timezone = args
        .text("timezone")
        .filter(|name| !name.is_empty())
        .unwrap_or("UTC");
    let (start, end) = day(date, timezone)?;
    let limit = args.integer("limit").unwrap_or(DEFAULT_LIMIT) as usize;
    let walk = walk(client, args, start, end, limit).await?;

    let mut answer = json!({"date": date, "timezone": timezone});
    if let Some(topic) = args.integer("topic_id") {
        answer["topic_id"] = topic.into();
    }
    answer["count"] = walk.messages.len().into();
    answer["truncated"] = walk.truncated.into();
    if walk.pending_media_hidden {
        answer["pending_media_hidden"] = true.into();
    }
    answer["messages"] = walk.messages.into();
    Ok(structured(answer))
}

/// The instants a calendar day starts and ends in a timezone. A day of a clock
/// change is 23 or 25 hours long.
fn day(date: &str, timezone: &str) -> Result<(Timestamp, Timestamp), String> {
    let bad_date = || "invalid date format: expected YYYY-MM-DD".to_owned();
    let zone = TimeZone::get(timezone)
        .map_err(|_| "invalid timezone: expected an IANA name such as Europe/Madrid")?;
    // The parser also takes other ISO 8601 forms, such as 20260610.
    if date.len() != 10 {
        return Err(bad_date());
    }
    let date: Date = date.parse().map_err(|_| bad_date())?;
    let start = date
        .to_zoned_datetime(zone.clone())
        .map_err(|_| bad_date())?;
    let end = date
        .tomorrow()
        .and_then(|next| next.to_zoned_datetime(zone))
        .map_err(|_| bad_date())?;
    Ok((start.timestamp(), end.timestamp()))
}

struct Walk {
    /// Oldest first.
    messages: Vec<Value>,
    truncated: bool,
    pending_media_hidden: bool,
}

/// Walks the chat backwards from `end` until the day's start, an empty page or
/// a cursor that does not advance, and keeps the messages of the day. When
/// there are more than `limit`, the oldest are kept. Memory stays bounded by
/// 2 * `limit` messages.
async fn walk(
    client: &Client,
    args: &Args,
    start: Timestamp,
    end: Timestamp,
    limit: usize,
) -> Result<Walk, String> {
    let path = chat_path(args, "messages")?;
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut pending_media_hidden = false;
    let mut before = end;
    let mut before_id = None;

    'pages: loop {
        let query = Query::default()
            .add("limit", Some(PAGE))
            .add("before_date", Some(time::format(before)))
            .add("before_id", before_id)
            .add("topic_id", args.integer("topic_id"))
            .flags(args, &["hide_service", "hide_pending_media"]);
        let reply = client.get(&path, &query.0).await?;
        pending_media_hidden |= reply.pending_media_hidden;
        let page = message_rows(&reply.body)?;
        if page.is_empty() {
            break;
        }
        // Imported messages can have ids out of step with their dates, so the
        // walk compares the date first and the id only within one date.
        let mut last = (before, before_id.unwrap_or(i64::MAX));
        for message in page {
            let id = message["id"]
                .as_i64()
                .ok_or("unexpected message shape: no id")?;
            let date = time::parse(message["date"].as_str().unwrap_or_default())?;
            if date < start {
                break 'pages;
            }
            if (date, id) >= last {
                // Already seen: the viewer did not honour the cursor.
                continue;
            }
            last = (date, id);
            if date >= end {
                continue;
            }
            kept.push(message);
            if kept.len() >= 2 * limit {
                // Newest first, so the oldest are at the tail: drop the head.
                kept.drain(..kept.len() - limit);
                truncated = true;
            }
        }
        if last == (before, before_id.unwrap_or(i64::MAX)) {
            break;
        }
        (before, before_id) = (last.0, Some(last.1));
    }

    if kept.len() > limit {
        kept.drain(..kept.len() - limit);
        truncated = true;
    }
    kept.reverse();
    Ok(Walk {
        messages: kept,
        truncated,
        pending_media_hidden,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(date: &str, timezone: &str) -> Result<(String, String), String> {
        day(date, timezone).map(|(start, end)| (time::format(start), time::format(end)))
    }

    #[test]
    fn a_day_follows_its_timezone() {
        for (date, zone, start, end) in [
            (
                "2026-06-10",
                "UTC",
                "2026-06-10T00:00:00",
                "2026-06-11T00:00:00",
            ),
            (
                "2026-06-10",
                "Europe/Madrid",
                "2026-06-09T22:00:00",
                "2026-06-10T22:00:00",
            ),
            // The clocks change: 23 hours, then 25.
            (
                "2026-03-29",
                "Europe/Madrid",
                "2026-03-28T23:00:00",
                "2026-03-29T22:00:00",
            ),
            (
                "2026-10-25",
                "Europe/Madrid",
                "2026-10-24T22:00:00",
                "2026-10-25T23:00:00",
            ),
        ] {
            assert_eq!(
                bounds(date, zone),
                Ok((start.into(), end.into())),
                "{date} {zone}"
            );
        }
    }

    #[test]
    fn refuses_a_bad_day_or_zone() {
        for date in ["2026-02-30", "20260610", "2026-6-10", "10/06/2026", ""] {
            assert!(
                bounds(date, "UTC").unwrap_err().contains("YYYY-MM-DD"),
                "{date}"
            );
        }
        assert!(bounds("2026-06-10", "Madrid").unwrap_err().contains("IANA"));
    }
}

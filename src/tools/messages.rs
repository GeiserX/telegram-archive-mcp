//! The tools that pass one call on to the viewer and return its answer.

use super::{Args, Outcome, Query, chat_path, json_result};
use crate::{
    client::{Client, Error, segment},
    time,
};

/// The filters a page of messages takes.
const FILTERS: [&str; 4] = [
    "deleted_only",
    "edited_only",
    "hide_service",
    "hide_pending_media",
];

pub async fn list_chats(client: &Client, args: &Args) -> Outcome {
    let query = Query::default()
        .add("limit", args.integer("limit").or(Some(100)))
        .add(
            "offset",
            args.integer("offset").filter(|offset| *offset > 0),
        )
        .add(
            "search",
            args.text("search").filter(|text| !text.is_empty()),
        )
        .add("archived", args.boolean("archived"))
        .add(
            "folder",
            args.text("folder").filter(|text| !text.is_empty()),
        )
        .add("folder_id", args.integer("folder_id"));
    json_result(&client.get("/api/chats", &query.0).await?, "chats")
}

/// The search words. The viewer reads a blank search as no search and returns
/// the newest messages, so a blank one is refused.
fn words(args: &Args) -> Result<&str, String> {
    let query = args.required("query");
    if query.trim().is_empty() {
        return Err("query must not be empty".into());
    }
    Ok(query)
}

pub async fn search_all_chats(client: &Client, args: &Args) -> Outcome {
    let query = Query::default()
        .add("q", Some(words(args)?))
        .add("limit", args.integer("limit").or(Some(20)))
        .add(
            "offset",
            args.integer("offset").filter(|offset| *offset > 0),
        );
    match client.get("/api/search/messages", &query.0).await {
        Err(Error::Status(404)) => Err("this Archive-TG viewer has no cross-chat search; update it, or use list_chats and search_messages on one chat".into()),
        reply => json_result(&reply?, ""),
    }
}

pub async fn search_messages(client: &Client, args: &Args) -> Outcome {
    let query = Query::default()
        .add("search", Some(words(args)?))
        .add("limit", args.integer("limit").or(Some(20)))
        .add(
            "offset",
            args.integer("offset").filter(|offset| *offset > 0),
        )
        .add("topic_id", args.integer("topic_id"))
        .flags(args, &FILTERS);
    let path = chat_path(args, "messages")?;
    json_result(&client.get(&path, &query.0).await?, "messages")
}

pub async fn search_tag(client: &Client, args: &Args) -> Outcome {
    let tag = args.required("tag").trim();
    if !tag.starts_with(['#', '$']) {
        return Err("tag must start with # or $, e.g. #holiday".into());
    }
    let chat = args.text("chat_id");
    let query = Query::default()
        .add("scope", chat.map(|_| "chat"))
        .add("chat_ref", chat)
        .add("limit", args.integer("limit").or(Some(50)))
        .add(
            "offset",
            args.integer("offset").filter(|offset| *offset > 0),
        );
    let path = format!("/api/tags/{}", segment(tag)?);
    json_result(&client.get(&path, &query.0).await?, "")
}

pub async fn get_messages(client: &Client, args: &Args) -> Outcome {
    // 0 is no message's id: it means "no cursor", as it always has.
    let id = |name| args.integer(name).filter(|id| *id > 0);
    let given =
        |date, name| args.text(date).is_some_and(|date| !date.is_empty()) || id(name).is_some();
    // The viewer would follow one and drop the other without a word.
    if given("before_date", "before_id") && given("after_date", "after_id") {
        return Err("pass a before_ cursor or an after_ cursor, not both".into());
    }
    let cursor = Query::default()
        .add("before_date", instant(args, "before_date")?)
        .add("before_id", id("before_id"))
        .add("after_date", instant(args, "after_date")?)
        .add("after_id", id("after_id"));
    let paged = !cursor.0.is_empty();
    let query = cursor
        .add("limit", args.integer("limit").or(Some(50)))
        .add(
            "offset",
            args.integer("offset")
                .filter(|offset| *offset > 0 && !paged),
        )
        .add("topic_id", args.integer("topic_id"))
        .flags(args, &FILTERS);
    let path = chat_path(args, "messages")?;
    json_result(&client.get(&path, &query.0).await?, "messages")
}

pub async fn get_message_versions(client: &Client, args: &Args) -> Outcome {
    let id = args.integer("message_id").unwrap_or_default();
    let query = Query::default().add("limit", args.integer("limit").or(Some(100)));
    let path = chat_path(args, &format!("messages/{id}/versions"))?;
    json_result(&client.get(&path, &query.0).await?, "versions")
}

pub async fn list_changes(client: &Client, args: &Args) -> Outcome {
    let query = Query::default()
        .add("since", instant(args, "since")?)
        .add("before", instant(args, "before")?)
        .add("cursor", args.text("cursor"))
        .add("chat_ref", args.text("chat_id"))
        .add("limit", args.integer("limit").or(Some(50)))
        .flags(args, &["reactions"]);
    json_result(&client.get("/api/changes", &query.0).await?, "")
}

pub async fn list_media(client: &Client, args: &Args) -> Outcome {
    if args.text("before_key").is_some() && args.text("after_key").is_some() {
        return Err("pass before_key or after_key, not both".into());
    }
    let types = args.text("types").map(|types| types.replace(' ', ""));
    let query = Query::default()
        .add("types", types.filter(|types| !types.is_empty()))
        .add("before_id", args.text("before_key"))
        .add("after_id", args.text("after_key"))
        .add("limit", args.integer("limit").or(Some(50)));
    let path = chat_path(args, "media")?;
    json_result(&client.get(&path, &query.0).await?, "")
}

/// An optional date argument, written the way every viewer version reads it.
fn instant(args: &Args, name: &str) -> Result<Option<String>, String> {
    args.text(name)
        .filter(|raw| !raw.is_empty())
        .map(|raw| time::parse(raw).map(time::format))
        .transpose()
        .map_err(|error| format!("invalid {name}: {error}"))
}

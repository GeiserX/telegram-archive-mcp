//! get_media: the photo or file of one message.

use base64::{Engine, engine::general_purpose::STANDARD};
use rmcp::model::{ContentBlock, Tool};
use serde_json::{Value, json};

use super::{
    Args, Outcome, chat_id,
    context::{find_message, message_id},
    scale::{self, Picture},
    structured, tool as define,
};
use crate::client::{Client, Error, segment};

/// The largest original this downloads. Bigger images are scaled down, so it
/// is far above what the tool returns.
const MAX_DOWNLOAD: usize = 20 << 20;

/// Media kinds that are a Telegram payload, not a file. A location or venue can
/// still carry a map picture, which then has a url.
const METADATA_ONLY: [&str; 12] = [
    "contact",
    "geo",
    "poll",
    "venue",
    "dice",
    "invoice",
    "story",
    "giveaway",
    "giveaway_results",
    "geo_live",
    "game",
    "unsupported",
];

pub fn tool() -> Tool {
    define(
        "get_media",
        "Look at a message's photo",
        "Get the photo or file attached to one message. A JPEG, PNG, WebP or GIF image comes back as an image you can look at, scaled to at most 1568 pixels on its longest side, after a JSON text block with the message's message_id, date, sender, text (the caption) and reply_to_msg_id, and the file's media_key, kind, file_name, mime_type, size_bytes, image_returned, width, height and scaled. Any other file returns only that JSON text block, with a note saying why the file is not included.",
        vec![
            chat_id(),
            message_id(
                "Id of the message that carries the media; for a reply such as \"see my picture\", its reply_to_msg_id.",
            ),
        ],
        json!({
            "type": "object",
            "properties": {
                "message_id": {"type": "integer"},
                "date": {"type": ["string", "null"], "description": "UTC."},
                "sender": {"type": ["string", "null"]},
                "text": {"type": ["string", "null"], "description": "The caption."},
                "reply_to_msg_id": {"type": ["integer", "null"]},
                "media_key": {"type": "string"},
                "kind": {"type": "string", "description": "photo, document, video, geo..."},
                "file_name": {"type": ["string", "null"]},
                "mime_type": {"type": ["string", "null"]},
                "size_bytes": {"type": ["integer", "null"]},
                "image_returned": {"type": "boolean", "description": "True when an image content block follows."},
                "width": {"type": "integer"},
                "height": {"type": "integer"},
                "scaled": {"type": "boolean"},
                "note": {"type": "string", "description": "Why the file is not included, when it is not."},
            },
            "required": ["message_id", "media_key", "kind", "image_returned"],
        }),
    )
}

pub async fn run(client: &Client, args: &Args) -> Outcome {
    let id = args.integer("message_id").unwrap_or_default();
    let message = find_message(client, args, id).await?;
    let media = &message["media"];
    if media.is_null() {
        return Err(format!("message {id} has no media"));
    }
    let kind = text(&media["type"]);
    let has_url = media["url"].is_string();
    if !has_url && METADATA_ONLY.contains(&kind) {
        return Err(format!(
            "message {id} has a {kind}, which has no file; get_messages shows its details"
        ));
    }
    if media["no_download"] == true {
        return Err(format!(
            "message {id} has a {kind}, but downloads are disabled for this archive login"
        ));
    }
    let key = text(&media["id"]);
    if !has_url || key.is_empty() {
        if media["downloaded"] == true {
            return Err(format!(
                "message {id} has a {kind} whose file is missing from the archive"
            ));
        }
        let reason = match text(&media["skip_reason"]) {
            "" => String::new(),
            reason => format!(" (skip reason: {reason})"),
        };
        return Err(format!(
            "message {id} has a {kind} that the archive has not downloaded{reason}"
        ));
    }

    let mut info = json!({
        "message_id": id,
        "date": message["date"],
        "sender": sender(&message),
        "text": message["text"],
        "reply_to_msg_id": message["reply_to_msg_id"],
        "media_key": key,
        "kind": kind,
        "file_name": media["file_name"],
        "mime_type": media["mime_type"],
        "size_bytes": media["file_size"],
        "image_returned": false,
    });
    match picture(client, args, key, media, &mut info).await? {
        Ok(picture) => {
            info["image_returned"] = true.into();
            info["width"] = picture.width.into();
            info["height"] = picture.height.into();
            if picture.scaled {
                info["scaled"] = true.into();
            }
            let mut result = structured(info);
            result.content.push(ContentBlock::image(
                STANDARD.encode(picture.data),
                picture.mime_type,
            ));
            Ok(result)
        }
        Err(note) => {
            info["note"] = note.into();
            Ok(structured(info))
        }
    }
}

/// Downloads the file and makes it a picture, noting its real size and type in
/// `info`. The inner error is a note that says why there is no picture.
async fn picture(
    client: &Client,
    args: &Args,
    key: &str,
    media: &Value,
    info: &mut Value,
) -> Result<Result<Picture, String>, Error> {
    if !looks_like_image(media) {
        return Ok(Err("not an image; the file itself is not returned".into()));
    }
    let too_big = || {
        Ok(Err(format!(
            "image file larger than {MAX_DOWNLOAD} bytes; not returned"
        )))
    };
    if media["file_size"]
        .as_u64()
        .is_some_and(|size| size > MAX_DOWNLOAD as u64)
    {
        return too_big();
    }
    let path = format!(
        "/media/{}/{}",
        segment(args.required("chat_id"))?,
        segment(key)?
    );
    let data = match client.download(&path, MAX_DOWNLOAD).await {
        Err(Error::TooLarge(_)) => return too_big(),
        // The message was found, so its ids are right.
        Err(Error::Status(404)) => {
            return Err(Error::Other(format!(
                "message {} has a {} whose file is missing from the archive",
                info["message_id"],
                text(&media["type"])
            )));
        }
        data => data?,
    };
    info["size_bytes"] = data.len().into();
    let Some((format, mime_type)) = scale::sniff(&data) else {
        return Ok(Err(
            "the file is not a JPEG, PNG, WebP or GIF image; not returned".into(),
        ));
    };
    info["mime_type"] = mime_type.into();
    Ok(scale::fit(data, format, mime_type).await)
}

/// Decides from the metadata whether the file is worth downloading as an
/// image. The bytes have the final say.
fn looks_like_image(media: &Value) -> bool {
    let extension = text(&media["file_name"])
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    text(&media["type"]) == "photo"
        || text(&media["mime_type"]).starts_with("image/")
        || matches!(
            extension.as_deref(),
            Some("jpg" | "jpeg" | "png" | "webp" | "gif")
        )
}

/// Names the author the way the viewer does: the stored sender name, else the
/// user's first and last name, else the username.
fn sender(message: &Value) -> Option<String> {
    let full = format!(
        "{} {}",
        text(&message["first_name"]),
        text(&message["last_name"])
    );
    [
        text(&message["sender_name"]),
        &full,
        text(&message["username"]),
    ]
    .into_iter()
    .map(str::trim)
    .find(|name| !name.is_empty())
    .map(str::to_owned)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

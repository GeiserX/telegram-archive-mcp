//! The `telegram-archive://` resources: JSON documents a client can read
//! without calling a tool.

use rmcp::model::{Resource, ResourceContents};

use crate::client::{Client, Error};

struct Document {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    path: &'static str,
}

const DOCUMENTS: [Document; 5] = [
    Document {
        name: "stats",
        title: "Global backup statistics",
        description: "Chat count, message count, media count, total size",
        path: "/api/stats",
    },
    Document {
        name: "chats",
        title: "Chat list",
        description: "The 500 most recent archived chats with basic info, as {chats, total, limit, offset, has_more}; list_chats pages further and filters by name.",
        path: "/api/chats",
    },
    Document {
        name: "folders",
        title: "Chat folders",
        description: "List of Telegram chat folders",
        path: "/api/folders",
    },
    Document {
        name: "health",
        title: "Health check",
        description: "Health status of the telegram-archive instance",
        path: "/api/health",
    },
    Document {
        name: "status",
        title: "Backup status",
        description: "Whether the backup, the live listener, the media downloads and the database are healthy, with counts and times. Needs the viewer's master login.",
        path: "/api/status",
    },
];

const SCHEME: &str = "telegram-archive://";
const MIME_TYPE: &str = "application/json";

pub fn all() -> Vec<Resource> {
    DOCUMENTS
        .iter()
        .map(|document| {
            Resource::new(format!("{SCHEME}{}", document.name), document.title)
                .with_description(document.description)
                .with_mime_type(MIME_TYPE)
        })
        .collect()
}

/// Reads one resource, or returns `None` for a URI that is not one.
pub async fn read(client: &Client, uri: &str) -> Option<Result<ResourceContents, Error>> {
    let name = uri.strip_prefix(SCHEME)?;
    let document = DOCUMENTS.iter().find(|document| document.name == name)?;
    let body = match name {
        "health" => client.health().await,
        // Without a limit the viewer returns its default page of 50.
        "chats" => get(client, document.path, &[("limit", "500".into())]).await,
        _ => get(client, document.path, &[]).await,
    };
    Some(body.map(|body| {
        ResourceContents::text(String::from_utf8_lossy(&body), uri).with_mime_type(MIME_TYPE)
    }))
}

async fn get(client: &Client, path: &str, query: &[(&str, String)]) -> Result<Vec<u8>, Error> {
    Ok(client.get(path, query).await?.body)
}

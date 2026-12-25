//! Every tool against a fake viewer: what it asks for and what it returns.

mod common;

use std::collections::{BTreeSet, HashMap};

use common::{Mcp, ids, on_get, queries, viewer};
use serde_json::{Value, json};
use wiremock::{
    Mock, MockServer, Request, ResponseTemplate,
    matchers::{method, path},
};

const MESSAGES: &str = "/api/chats/c1/messages";

fn message(id: i64, date: &str) -> Value {
    json!({"id": id, "date": date, "text": format!("m{id}")})
}

/// A viewer that knows every route the tools use.
async fn full_viewer() -> MockServer {
    let viewer = viewer().await;
    let chat = json!({"ref": "c1", "title": "Garden", "type": "group"});
    for (route, body) in [
        (
            "/api/chats",
            json!({"chats": [chat], "total": 1, "limit": 100, "offset": 0, "has_more": false}),
        ),
        (
            "/api/folders",
            json!([{"ref": "f1", "id": 2, "title": "Work"}]),
        ),
        (
            "/api/accounts",
            json!({"accounts": [{"id": 1, "label": "default"}]}),
        ),
        (
            "/api/search/messages",
            json!({"query": "hi", "limit": 20, "offset": 0, "has_more": false, "indexed": true, "total": null, "total_capped": null, "results": [{"id": 1, "chat": chat}]}),
        ),
        (
            "/api/tags/%23holiday",
            json!({"tag": "#holiday", "results": [{"id": 1, "chat_ref": "c1"}], "has_more": false, "truncated": false}),
        ),
        (MESSAGES, json!([message(10, "2026-06-10T10:00:00Z")])),
        (
            "/api/chats/c1/messages/10/versions",
            json!([{"text": "before"}]),
        ),
        (
            "/api/chats/c1/pinned",
            json!([message(10, "2026-06-10T10:00:00Z")]),
        ),
        ("/api/chats/c1/stats", json!({"messages": 5})),
        (
            "/api/chats/c1/topics",
            json!([{"id": 1, "title": "General"}]),
        ),
        (
            "/api/chats/c1/media",
            json!({"items": [{"id": "10_photo", "message_id": 10}], "has_more": false}),
        ),
        (
            "/api/changes",
            json!({"changes": [{"kind": "deleted"}], "next_cursor": null, "next_before": null}),
        ),
        ("/api/stats", json!({"chats": 1})),
        ("/api/health", json!({"status": "ok"})),
        ("/api/status", json!({"backup": {}})),
    ] {
        on_get(&viewer, route, body).await;
    }
    Mock::given(method("POST"))
        .and(path("/api/stats/refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"chats": 1})))
        .mount(&viewer)
        .await;
    viewer
}

/// One valid call of every tool, and the request it must send to the viewer.
fn calls() -> Vec<(&'static str, Value, &'static str, &'static str)> {
    vec![
        (
            "list_chats",
            json!({"search": "g d", "archived": false, "folder": "f1", "folder_id": 0, "offset": 5}),
            "/api/chats",
            "limit=100&offset=5&search=g+d&archived=false&folder=f1&folder_id=0",
        ),
        ("list_folders", json!({}), "/api/folders", ""),
        ("list_accounts", json!({}), "/api/accounts", ""),
        (
            "search_all_chats",
            json!({"query": "a&b", "offset": 20}),
            "/api/search/messages",
            "q=a%26b&limit=20&offset=20",
        ),
        (
            "search_messages",
            json!({"chat_id": "c1", "query": "hi", "offset": 20, "topic_id": 1, "deleted_only": true, "hide_service": false}),
            MESSAGES,
            "search=hi&limit=20&offset=20&topic_id=1&deleted_only=true",
        ),
        (
            "search_tag",
            json!({"tag": "#holiday", "chat_id": "c1"}),
            "/api/tags/%23holiday",
            "scope=chat&chat_ref=c1&limit=50",
        ),
        (
            "get_messages",
            json!({"chat_id": "c1", "limit": 2, "offset": 4, "edited_only": true, "hide_service": true, "hide_pending_media": true}),
            MESSAGES,
            "limit=2&offset=4&edited_only=true&hide_service=true&hide_pending_media=true",
        ),
        (
            "get_message_context",
            json!({"chat_id": "c1", "message_id": 10, "before": 0, "after": 0}),
            MESSAGES,
            "limit=1&before_id=11",
        ),
        (
            "get_message_versions",
            json!({"chat_id": "c1", "message_id": 10}),
            "/api/chats/c1/messages/10/versions",
            "limit=100",
        ),
        (
            "get_pinned_messages",
            json!({"chat_id": "c1"}),
            "/api/chats/c1/pinned",
            "",
        ),
        (
            "get_messages_by_date",
            json!({"chat_id": "c1", "date": "2026-06-10", "topic_id": 3}),
            MESSAGES,
            "limit=500&before_date=2026-06-11T00%3A00%3A00&topic_id=3",
        ),
        (
            "list_changes",
            json!({"since": "2026-06-10T02:00:00+02:00", "chat_id": "c1", "cursor": "x=", "reactions": true}),
            "/api/changes",
            "since=2026-06-10T00%3A00%3A00&cursor=x%3D&chat_ref=c1&limit=50&reactions=true",
        ),
        (
            "get_chat_stats",
            json!({"chat_id": "c1"}),
            "/api/chats/c1/stats",
            "",
        ),
        (
            "get_topics",
            json!({"chat_id": "c1"}),
            "/api/chats/c1/topics",
            "",
        ),
        (
            "list_media",
            json!({"chat_id": "c1", "types": "photo, video", "before_key": "9_photo"}),
            "/api/chats/c1/media",
            "types=photo%2Cvideo&before_id=9_photo&limit=50",
        ),
        ("refresh_stats", json!({}), "/api/stats/refresh", ""),
    ]
}

#[tokio::test]
async fn every_tool_asks_the_right_route_and_returns_what_its_schema_says() {
    let mcp = Mcp::new("http://127.0.0.1:1").await;
    let listed = mcp.rpc("tools/list", json!({})).await["result"]["tools"].clone();
    let listed = listed.as_array().unwrap();

    let mut covered: BTreeSet<_> = calls().iter().map(|call| call.0).collect();
    covered.insert("get_media"); // tests/media.rs
    let names: BTreeSet<_> = listed
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, covered, "every tool needs a call in this test");

    for (name, arguments, route, query) in calls() {
        let viewer = full_viewer().await;
        let mcp = Mcp::new(&viewer.uri()).await;
        let result = mcp.call(name, arguments).await;
        assert_ne!(result["isError"], true, "{name}: {result}");
        assert_eq!(
            queries(&viewer, route).await.first().map(String::as_str),
            Some(query),
            "{name}"
        );

        let tool = listed.iter().find(|tool| tool["name"] == name).unwrap();
        let schema = jsonschema::validator_for(&tool["outputSchema"]).unwrap();
        let structured = &result["structuredContent"];
        if let Err(error) = schema.validate(structured) {
            panic!("{name}: {error}\n{structured}");
        }
        // The text is the same answer, for a client that reads only content.
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            text == *structured || structured.as_object().unwrap().values().any(|v| *v == text),
            "{name}"
        );
    }
}

#[tokio::test]
async fn every_tool_describes_itself_completely() {
    let mcp = Mcp::new("http://127.0.0.1:1").await;
    let tools = mcp.rpc("tools/list", json!({})).await["result"]["tools"].clone();
    let tools = tools.as_array().unwrap();
    assert_eq!(tools.len(), 17);
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        assert!(
            tool["title"].is_string() && tool["description"].is_string(),
            "{name}"
        );
        assert_eq!(
            tool["annotations"],
            json!({
                "title": tool["title"],
                "readOnlyHint": name != "refresh_stats",
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false,
            }),
            "{name}"
        );
        let input = &tool["inputSchema"];
        jsonschema::meta::validate(input).unwrap();
        jsonschema::meta::validate(&tool["outputSchema"]).unwrap();
        assert_eq!(input["additionalProperties"], false, "{name}");
        for (param, schema) in input["properties"].as_object().unwrap() {
            assert!(schema["description"].is_string(), "{name}.{param}");
        }
    }
}

#[tokio::test]
async fn read_only_hides_refresh_stats_and_refuses_it() {
    let viewer = full_viewer().await;
    let mcp = Mcp::with(&viewer.uri(), None, &[], true).await;
    let tools = mcp.rpc("tools/list", json!({})).await["result"]["tools"].clone();
    assert_eq!(tools.as_array().unwrap().len(), 16);
    let reply = mcp
        .rpc(
            "tools/call",
            json!({"name": "refresh_stats", "arguments": {}}),
        )
        .await;
    assert_eq!(reply["error"]["code"], -32602, "{reply}");
    assert!(queries(&viewer, "/api/stats/refresh").await.is_empty());
}

#[tokio::test]
async fn a_bad_call_never_reaches_the_viewer() {
    let viewer = full_viewer().await;
    let mcp = Mcp::new(&viewer.uri()).await;
    for (tool, arguments, want) in [
        ("list_chats", json!({"limit": 501}), "between 1 and 500"),
        (
            "list_chats",
            json!({"limit": i64::MIN}),
            "too large to be represented",
        ),
        ("list_chats", json!({"nope": 1}), "unknown argument"),
        ("get_messages", json!({}), "chat_id"),
        ("get_messages", json!({"chat_id": ".."}), "invalid id"),
        (
            "get_messages",
            json!({"chat_id": "c1", "before_date": "yesterday"}),
            "invalid before_date",
        ),
        (
            "search_messages",
            json!({"chat_id": "c1", "query": "  "}),
            "query must not be empty",
        ),
        (
            "search_all_chats",
            json!({"query": " "}),
            "query must not be empty",
        ),
        (
            "get_messages",
            json!({"chat_id": "c1", "before_date": "2026-06-10", "after_id": 5}),
            "not both",
        ),
        ("search_tag", json!({"tag": "holiday"}), "must start with #"),
        ("search_tag", json!({"tag": "#"}), "at least 2 characters"),
        ("search_tag", json!({"tag": ""}), "must not be empty"),
        (
            "list_media",
            json!({"chat_id": "c1", "before_key": "1_photo", "after_key": "2_photo"}),
            "not both",
        ),
        (
            "get_messages_by_date",
            json!({"chat_id": "c1", "date": "10/06/2026"}),
            "YYYY-MM-DD",
        ),
        (
            "get_messages_by_date",
            json!({"chat_id": "c1", "date": "2026-06-10", "timezone": "Mars"}),
            "IANA",
        ),
        (
            "get_message_context",
            json!({"chat_id": "c1", "message_id": 0}),
            "message_id must be between 1",
        ),
    ] {
        let text = mcp.fails(tool, arguments).await;
        assert!(text.contains(want), "{tool}: {text}");
    }
    assert!(viewer.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_chat_ref_is_one_path_segment() {
    let viewer = viewer().await;
    on_get(&viewer, "/api/chats/a%2Fb%3Fc/pinned", json!([])).await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let answer = mcp
        .ok("get_pinned_messages", json!({"chat_id": "a/b?c"}))
        .await;
    assert_eq!(answer, json!({"messages": []}));
}

#[tokio::test]
async fn keeps_ids_exact_and_the_text_unchanged() {
    let viewer = viewer().await;
    let body = r#"{"chats": [ {"id": -1009223372036854775, "big": 9223372036854775807} ]}"#;
    Mock::given(path("/api/chats"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&viewer)
        .await;
    let result = Mcp::new(&viewer.uri())
        .await
        .call("list_chats", json!({}))
        .await;
    assert_eq!(result["content"][0]["text"], body);
    let chat = &result["structuredContent"]["chats"][0];
    assert_eq!(chat["id"].as_i64(), Some(-1009223372036854775));
    assert_eq!(chat["big"].as_i64(), Some(i64::MAX));
}

#[tokio::test]
async fn an_answer_that_is_not_the_viewers_json_is_an_error() {
    let viewer = viewer().await;
    Mock::given(path("/api/chats"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>"))
        .mount(&viewer)
        .await;
    on_get(&viewer, "/api/accounts", json!([1])).await;
    let mcp = Mcp::new(&viewer.uri()).await;
    assert!(
        mcp.fails("list_chats", json!({}))
            .await
            .contains("not JSON")
    );
    assert!(
        mcp.fails("list_accounts", json!({}))
            .await
            .contains("not the JSON")
    );
}

#[tokio::test]
async fn an_old_viewer_without_cross_chat_search_says_so() {
    let viewer = viewer().await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let text = mcp.fails("search_all_chats", json!({"query": "hi"})).await;
    assert!(text.contains("no cross-chat search"), "{text}");
}

#[tokio::test]
async fn get_messages_sends_both_cursors_and_drops_the_offset() {
    let viewer = full_viewer().await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let page = json!({"chat_id": "c1", "offset": 9, "before_date": "2026-06-10T18:04:17.25Z", "before_id": 7});
    mcp.ok("get_messages", page).await;
    let page = json!({"chat_id": "c1", "after_date": "2026-06-10 18:04:17", "after_id": 8, "before_id": 0});
    mcp.ok("get_messages", page).await;
    assert_eq!(
        queries(&viewer, MESSAGES).await,
        [
            "before_date=2026-06-10T18%3A04%3A17.25&before_id=7&limit=50",
            "after_date=2026-06-10T18%3A04%3A17&after_id=8&limit=50",
        ]
    );
}

#[tokio::test]
async fn says_when_messages_were_left_out() {
    let viewer = viewer().await;
    Mock::given(path(MESSAGES))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-viewer-pending-media-hidden", "1")
                .set_body_json(json!([])),
        )
        .mount(&viewer)
        .await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let result = mcp
        .call(
            "get_messages",
            json!({"chat_id": "c1", "hide_pending_media": true}),
        )
        .await;
    assert_eq!(
        result["structuredContent"],
        json!({"messages": [], "pending_media_hidden": true})
    );
    assert_eq!(result["content"][0]["text"], "[]");
    assert!(
        result["content"][1]["text"]
            .as_str()
            .unwrap()
            .contains("leaves them out")
    );

    let day = json!({"chat_id": "c1", "date": "2026-06-10", "hide_pending_media": true});
    assert_eq!(
        mcp.ok("get_messages_by_date", day).await["pending_media_hidden"],
        true
    );
}

/// Serves one page of `rows`, which are in date order, the way each viewer
/// version does. A lone id cursor goes by id. 9.x ignores after_date.
async fn chat_viewer(rows: Vec<Value>, version: u8) -> MockServer {
    let viewer = viewer().await;
    Mock::given(path(MESSAGES))
        .respond_with(move |request: &Request| {
            let query: HashMap<String, String> = request.url.query_pairs().into_owned().collect();
            let id = |row: &Value| row["id"].as_i64().unwrap();
            let number = |name: &str| query.get(name).map(|raw| raw.parse::<i64>().unwrap());
            let limit = number("limit").unwrap() as usize;
            let date = |row: &Value| {
                row["date"]
                    .as_str()
                    .unwrap()
                    .trim_end_matches('Z')
                    .to_owned()
            };
            let mut rows = rows.clone();
            let mut page: Vec<Value>;
            if let Some(before) = number("before_id") {
                if let Some(day) = query.get("before_date") {
                    rows.retain(|row| (date(row), id(row)) < (day.clone(), before));
                } else {
                    rows.sort_by_key(id);
                    rows.retain(|row| id(row) < before);
                }
                page = rows.into_iter().rev().take(limit).collect();
            } else {
                let after = number("after_id").unwrap();
                match query.get("after_date").filter(|_| version >= 10) {
                    Some(day) => rows.retain(|row| (date(row), id(row)) > (day.clone(), after)),
                    None => {
                        rows.sort_by_key(id);
                        rows.retain(|row| id(row) > after);
                    }
                }
                page = rows.into_iter().take(limit).collect();
                page.reverse();
            }
            ResponseTemplate::new(200).set_body_json(page)
        })
        .mount(&viewer)
        .await;
    viewer
}

#[tokio::test]
async fn context_follows_the_dates_when_the_ids_are_out_of_order() {
    // The third date is shared: the id orders it.
    let imported = [7, 2, 5, 9, 1, 10, 3, 8, 4, 6];
    for (version, order, id, want) in [
        (10, imported, 1, vec![5, 9, 1, 10, 3]),
        (10, imported, 9, vec![2, 5, 9, 1, 10]),
        (10, imported, 7, vec![7, 2, 5]),
        (10, imported, 6, vec![8, 4, 6]),
        // The two next ids are 2, which is older, and 3.
        (9, imported, 1, vec![5, 9, 1, 3]),
        (9, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 5, vec![3, 4, 5, 6, 7]),
    ] {
        let rows = order.iter().enumerate().map(|(at, id)| {
            let minute = if at == 3 { 2 } else { at };
            let zone = if version == 10 { "Z" } else { "" };
            message(*id, &format!("2026-06-10T10:0{minute}:00{zone}"))
        });
        let viewer = chat_viewer(rows.collect(), version).await;
        let mcp = Mcp::new(&viewer.uri()).await;
        let arguments = json!({"chat_id": "c1", "message_id": id, "before": 2, "after": 2});
        let answer = mcp.ok("get_message_context", arguments).await;
        assert_eq!(ids(&answer["messages"]), want, "{version}.x, message {id}");
        let at = want.iter().position(|row| *row == id).unwrap();
        assert_eq!(
            (&answer["before"], &answer["after"]),
            (&json!(at), &json!(want.len() - at - 1))
        );
    }
}

#[tokio::test]
async fn context_refuses_a_message_that_is_not_there() {
    let viewer = viewer().await;
    on_get(
        &viewer,
        MESSAGES,
        json!([message(9, "2026-06-10T10:00:00Z")]),
    )
    .await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let text = mcp
        .fails(
            "get_message_context",
            json!({"chat_id": "c1", "message_id": 10}),
        )
        .await;
    assert_eq!(text, "message 10 not found in this chat");
}

/// Serves `rows` (newest first) the way the viewer pages them.
async fn paged_viewer(rows: Vec<Value>, page: usize) -> MockServer {
    let viewer = viewer().await;
    Mock::given(path(MESSAGES))
        .respond_with(move |request: &Request| {
            let param = |name: &str| {
                request
                    .url
                    .query_pairs()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.into_owned())
            };
            let date = param("before_date").unwrap();
            let id = param("before_id").map_or(0, |id| id.parse::<i64>().unwrap());
            let rows: Vec<_> = rows
                .iter()
                .filter(|row| {
                    let at = row["date"].as_str().unwrap().trim_end_matches('Z');
                    at < date.as_str() || at == date && row["id"].as_i64().unwrap() < id
                })
                .take(page)
                .collect();
            ResponseTemplate::new(200).set_body_json(rows)
        })
        .mount(&viewer)
        .await;
    viewer
}

#[tokio::test]
async fn a_day_is_walked_to_its_start() {
    let rows = vec![
        message(9, "2026-06-10T22:00:00Z"), // the next day in Madrid
        message(8, "2026-06-10T21:59:59Z"),
        // An imported message: its id is out of step with its date.
        message(900, "2026-06-10T12:00:00Z"),
        message(7, "2026-06-10T12:00:00Z"),
        message(6, "2026-06-10T11:00:00.5Z"),
        message(5, "2026-06-09T22:00:00Z"),
        message(4, "2026-06-09T21:59:59Z"), // the day before
        message(3, "2026-06-09T20:00:00Z"),
    ];
    // Naive dates are what a 9.x viewer sends.
    let naive = rows.iter().cloned().map(|mut row| {
        row["date"] = row["date"].as_str().unwrap().trim_end_matches('Z').into();
        row
    });
    for rows in [rows.clone(), naive.collect()] {
        for page in [1, 2, 500] {
            let viewer = paged_viewer(rows.clone(), page).await;
            let mcp = Mcp::new(&viewer.uri()).await;
            let day = json!({"chat_id": "c1", "date": "2026-06-10", "timezone": "Europe/Madrid"});
            let answer = mcp.ok("get_messages_by_date", day).await;
            assert_eq!(ids(&answer["messages"]), [5, 6, 7, 900, 8], "page {page}");
            assert_eq!(
                (&answer["count"], &answer["truncated"]),
                (&json!(5), &json!(false))
            );
        }
    }
}

#[tokio::test]
async fn a_day_over_its_limit_keeps_the_oldest() {
    let rows: Vec<_> = (1..=9)
        .rev()
        .map(|id| message(id, &format!("2026-06-10T10:00:0{id}Z")))
        .collect();
    let viewer = paged_viewer(rows, 2).await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let answer = mcp
        .ok(
            "get_messages_by_date",
            json!({"chat_id": "c1", "date": "2026-06-10", "limit": 3}),
        )
        .await;
    assert_eq!(ids(&answer["messages"]), [1, 2, 3]);
    assert_eq!(answer["truncated"], true);
}

#[tokio::test]
async fn a_viewer_that_ignores_the_cursor_does_not_loop_the_walk() {
    let viewer = viewer().await;
    on_get(
        &viewer,
        MESSAGES,
        json!([message(7, "2026-06-10T12:00:00Z")]),
    )
    .await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let answer = mcp
        .ok(
            "get_messages_by_date",
            json!({"chat_id": "c1", "date": "2026-06-10"}),
        )
        .await;
    assert_eq!(ids(&answer["messages"]), [7]);
    assert_eq!(queries(&viewer, MESSAGES).await.len(), 2);
}

#[tokio::test]
async fn a_day_with_an_unreadable_message_is_an_error() {
    for row in [
        json!({"id": 1, "date": null}),
        json!({"date": "2026-06-10T10:00:00Z"}),
    ] {
        let viewer = viewer().await;
        on_get(&viewer, MESSAGES, json!([row])).await;
        let mcp = Mcp::new(&viewer.uri()).await;
        mcp.fails(
            "get_messages_by_date",
            json!({"chat_id": "c1", "date": "2026-06-10"}),
        )
        .await;
    }
}

#[tokio::test]
async fn resources_read_the_viewer() {
    let viewer = full_viewer().await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let listed = mcp.rpc("resources/list", json!({})).await["result"]["resources"].clone();
    assert_eq!(listed.as_array().unwrap().len(), 5);
    for resource in listed.as_array().unwrap() {
        assert_eq!(resource["mimeType"], "application/json");
        let uri = &resource["uri"];
        let reply = mcp.rpc("resources/read", json!({"uri": uri})).await;
        let contents = &reply["result"]["contents"][0];
        assert_eq!(contents["uri"], *uri, "{reply}");
        serde_json::from_str::<Value>(contents["text"].as_str().unwrap()).unwrap();
    }
    assert_eq!(queries(&viewer, "/api/chats").await, ["limit=500"]);

    let reply = mcp
        .rpc("resources/read", json!({"uri": "telegram-archive://nope"}))
        .await;
    assert_eq!(reply["error"]["code"], -32002, "{reply}");
    viewer.reset().await;
    let reply = mcp
        .rpc("resources/read", json!({"uri": "telegram-archive://stats"}))
        .await;
    assert_eq!(reply["error"]["code"], -32603, "{reply}");
}

#[tokio::test]
async fn an_unfiltered_list_sends_no_filter() {
    let viewer = full_viewer().await;
    Mcp::new(&viewer.uri())
        .await
        .ok("list_chats", json!({}))
        .await;
    assert_eq!(queries(&viewer, "/api/chats").await, ["limit=100"]);
}

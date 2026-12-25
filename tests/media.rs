//! get_media: which files come back as an image, and in what shape.

mod common;

use std::io::Cursor;

use base64::{Engine, engine::general_purpose::STANDARD};
use common::{Mcp, on_get, viewer};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

const FILE: &str = "/media/c1/10_photo";

fn encode(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.into().write_to(&mut out, format).unwrap();
    out.into_inner()
}

fn message(media: Value) -> Value {
    json!([{
        "id": 10, "date": "2026-06-10T10:00:00Z", "text": "look", "reply_to_msg_id": 7,
        "first_name": "Ada", "last_name": "Lovelace", "media": media,
    }])
}

fn photo(extra: Value) -> Value {
    let mut media = json!({
        "id": "10_photo", "type": "photo", "file_name": null, "file_size": 5,
        "mime_type": "image/jpeg", "downloaded": true, "url": FILE,
    });
    media
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    media
}

/// Asks for message 10, whose media is `media` and whose file holds `bytes`.
async fn get(media: Value, bytes: Vec<u8>) -> (Value, MockServer) {
    let viewer = viewer().await;
    on_get(&viewer, "/api/chats/c1/messages", message(media)).await;
    Mock::given(path(FILE))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
        .mount(&viewer)
        .await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let result = mcp
        .call("get_media", json!({"chat_id": "c1", "message_id": 10}))
        .await;
    (result, viewer)
}

/// The image block, decoded.
fn image_of(result: &Value) -> (Vec<u8>, DynamicImage) {
    assert_eq!(
        result["structuredContent"]["image_returned"], true,
        "{result}"
    );
    let block = &result["content"][1];
    assert_eq!(block["type"], "image");
    let data = STANDARD.decode(block["data"].as_str().unwrap()).unwrap();
    let format = image::guess_format(&data).unwrap();
    assert_eq!(
        block["mimeType"],
        format.to_mime_type(),
        "a client refuses a wrong type"
    );
    let image = image::load_from_memory(&data).unwrap();
    let info = &result["structuredContent"];
    assert_eq!(
        (&info["width"], &info["height"]),
        (&json!(image.width()), &json!(image.height()))
    );
    (data, image)
}

#[tokio::test]
async fn a_small_image_is_sent_as_it_is_with_its_message() {
    // The archive says JPEG; the bytes are PNG and win.
    let png = encode(RgbImage::new(4, 3), ImageFormat::Png);
    let (result, _) = get(photo(json!({})), png.clone()).await;
    assert_eq!(image_of(&result).0, png);
    let info = &result["structuredContent"];
    assert_eq!(
        *info,
        json!({
            "message_id": 10, "date": "2026-06-10T10:00:00Z", "sender": "Ada Lovelace",
            "text": "look", "reply_to_msg_id": 7, "media_key": "10_photo", "kind": "photo",
            "file_name": null, "mime_type": "image/png", "size_bytes": png.len(),
            "image_returned": true, "width": 4, "height": 3,
        })
    );
    let schema = Mcp::new("http://127.0.0.1:1")
        .await
        .rpc("tools/list", json!({}))
        .await;
    let tools = schema["result"]["tools"].as_array().unwrap();
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "get_media")
        .unwrap();
    jsonschema::validate(&tool["outputSchema"], info).unwrap();
}

#[tokio::test]
async fn a_large_image_is_scaled_in_every_format() {
    for (format, name) in [
        (ImageFormat::Jpeg, "jpeg"),
        (ImageFormat::Png, "png"),
        (ImageFormat::Gif, "gif"),
        (ImageFormat::WebP, "webp"),
    ] {
        let bytes = encode(RgbImage::from_pixel(3136, 20, Rgb([200, 0, 0])), format);
        let (result, _) = get(photo(json!({})), bytes).await;
        let (_, image) = image_of(&result);
        assert_eq!((image.width(), image.height()), (1568, 10), "{name}");
        assert_eq!(result["structuredContent"]["scaled"], true, "{name}");
        assert_eq!(
            result["structuredContent"]["mime_type"],
            format.to_mime_type()
        );
        let [r, g, b] = image.to_rgb8().get_pixel(700, 5).0;
        assert!(r > 180 && g < 20 && b < 20, "{name}: {r} {g} {b}");
    }
}

#[tokio::test]
async fn a_transparent_area_becomes_white() {
    let mut image = RgbaImage::from_pixel(2000, 10, Rgba([0, 0, 0, 0]));
    for x in 0..1000 {
        for y in 0..10 {
            image.put_pixel(x, y, Rgba([0, 0, 255, 255]));
        }
    }
    let (result, _) = get(photo(json!({})), encode(image, ImageFormat::Png)).await;
    let image = image_of(&result).1.to_rgb8();
    let (left, right) = (image.get_pixel(100, 3).0, image.get_pixel(1400, 3).0);
    assert!(left[2] > 230 && left[0] < 25, "{left:?}");
    assert!(right.iter().all(|channel| *channel > 245), "{right:?}");
}

#[tokio::test]
async fn a_lossy_webp_with_alpha_can_be_read() {
    let (result, _) = get(photo(json!({})), include_bytes!("data/wide.webp").to_vec()).await;
    let image = image_of(&result).1.to_rgb8();
    assert_eq!(image.dimensions(), (1568, 78));
    let (left, right) = (image.get_pixel(100, 40).0, image.get_pixel(1400, 40).0);
    assert!(left[0] > 230 && left[1] < 25, "red on the left: {left:?}");
    assert!(
        right.iter().all(|channel| *channel > 245),
        "white on the right: {right:?}"
    );
}

#[tokio::test]
async fn a_heavy_image_is_encoded_again() {
    // Noise does not compress: this PNG is far over 2 MB at 1200x1200.
    let mut seed = 1_u32;
    let noise = RgbImage::from_fn(1200, 1200, |_, _| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [_, r, g, b] = seed.to_be_bytes();
        Rgb([r, g, b])
    });
    let png = encode(noise, ImageFormat::Png);
    assert!(png.len() > 2_000_000);
    let (result, _) = get(photo(json!({})), png).await;
    let (data, image) = image_of(&result);
    assert!(data.len() <= 2_000_000);
    assert_eq!((image.width(), image.height()), (1200, 1200));
}

#[tokio::test]
async fn a_sideways_photo_is_turned_upright() {
    // Red on the left, blue on the right; orientation 6 means "turn it
    // clockwise to view", which puts red on top.
    let stored = RgbImage::from_fn(40, 20, |x, _| {
        if x < 20 {
            Rgb([255, 0, 0])
        } else {
            Rgb([0, 0, 255])
        }
    });
    let jpeg = encode(stored, ImageFormat::Jpeg);
    let exif = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let mut turned = jpeg[..2].to_vec();
    turned.extend_from_slice(exif);
    turned.extend_from_slice(&jpeg[2..]);

    let (result, _) = get(photo(json!({})), turned).await;
    let image = image_of(&result).1.to_rgb8();
    assert_eq!(image.dimensions(), (20, 40));
    assert!(image.get_pixel(10, 5).0[0] > 200, "red on top");
    assert!(image.get_pixel(10, 35).0[2] > 200, "blue at the bottom");

    let (result, _) = get(photo(json!({})), jpeg.clone()).await;
    assert_eq!(image_of(&result).0, jpeg, "an upright one is untouched");
}

#[tokio::test]
async fn files_that_cannot_be_shown_say_why() {
    // A PNG whose header claims 20000 x 20000 pixels.
    let mut bomb = encode(RgbImage::new(1, 1), ImageFormat::Png);
    bomb[16..24].copy_from_slice(&[0, 0, 0x4e, 0x20, 0, 0, 0x4e, 0x20]);
    let crc = crc32(&bomb[12..29]);
    bomb[29..33].copy_from_slice(&crc.to_be_bytes());
    let mut cut = encode(RgbImage::new(2000, 2000), ImageFormat::Png);
    cut.truncate(200);
    for (media, bytes, want) in [
        (
            photo(
                json!({"type": "document", "mime_type": "application/pdf", "file_name": "a.pdf"}),
            ),
            vec![],
            "not an image",
        ),
        (
            photo(json!({"file_size": 21 << 20})),
            vec![],
            "larger than 20971520 bytes",
        ),
        (
            photo(json!({})),
            vec![0; (20 << 20) + 1],
            "larger than 20971520 bytes",
        ),
        (
            photo(json!({})),
            b"<svg/>".to_vec(),
            "not a JPEG, PNG, WebP or GIF",
        ),
        (photo(json!({})), bomb, "20000x20000 pixels is too large"),
        (photo(json!({})), cut, "could not be read"),
    ] {
        let (result, _) = get(media, bytes).await;
        assert_ne!(result["isError"], true, "{result}");
        let info = &result["structuredContent"];
        assert_eq!(info["image_returned"], false);
        assert!(
            info["note"].as_str().unwrap().contains(want),
            "{want}: {info}"
        );
        assert_eq!(result["content"].as_array().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn a_message_without_a_file_is_an_error() {
    for (media, want) in [
        (json!(null), "message 10 has no media"),
        (
            json!({"type": "poll", "url": null}),
            "has a poll, which has no file",
        ),
        (
            photo(json!({"no_download": true})),
            "downloads are disabled",
        ),
        (
            photo(json!({"url": null, "downloaded": false, "skip_reason": "too_large"})),
            "has not downloaded (skip reason: too_large)",
        ),
        (photo(json!({"url": null})), "missing from the archive"),
    ] {
        let (result, viewer) = get(media, vec![]).await;
        assert_eq!(result["isError"], true, "{result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(want), "{want}: {text}");
        let requests = viewer.received_requests().await.unwrap();
        assert!(requests.iter().all(|request| request.url.path() != FILE));
    }
}

#[tokio::test]
async fn a_file_that_is_gone_does_not_blame_the_ids() {
    let viewer = viewer().await;
    // The file's own route answers 404.
    on_get(
        &viewer,
        "/api/chats/c1/messages",
        message(photo(json!({"downloaded": true}))),
    )
    .await;
    let mcp = Mcp::new(&viewer.uri()).await;
    let text = mcp
        .fails("get_media", json!({"chat_id": "c1", "message_id": 10}))
        .await;
    assert_eq!(
        text,
        "message 10 has a photo whose file is missing from the archive"
    );
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1))
        })
    })
}

//! Makes an archived image fit what a model accepts.

use std::io::Cursor;

use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader, Limits, Rgb, RgbImage,
    codecs::jpeg::JpegEncoder, imageops::FilterType, metadata::Orientation,
};
use tokio::{sync::Semaphore, task::spawn_blocking};

/// Refuses to decode an image whose header claims more pixels than this, so a
/// crafted file cannot exhaust memory. A 12 MP phone photo is well within it.
const MAX_PIXELS: u64 = 25_000_000;
/// The most one decoder may allocate: 25 MP at 8 bytes a pixel, and some room.
const MAX_DECODE_BYTES: u64 = 256 << 20;
/// The longest side of a returned image. The Claude API scales anything longer
/// down to it anyway, and rejects some larger ones.
const MAX_EDGE: u32 = 1568;
/// The largest returned image. A heavier one is encoded again as JPEG.
const MAX_BYTES: usize = 2_000_000;
/// Tried in order until the encoded image fits `MAX_BYTES`.
const JPEG_QUALITIES: [u8; 3] = [85, 70, 50];

/// Lets one image be decoded and scaled at a time, so concurrent calls do not
/// multiply the memory a large image takes.
static SLOT: Semaphore = Semaphore::const_new(1);

pub struct Picture {
    pub data: Vec<u8>,
    pub mime_type: &'static str,
    pub width: u32,
    pub height: u32,
    /// Encoded again, so not the original file.
    pub scaled: bool,
}

/// The formats returned as an image block. The type comes from the bytes,
/// never from the archive's metadata: a client rejects an image whose declared
/// type does not match its data.
pub fn sniff(data: &[u8]) -> Option<(ImageFormat, &'static str)> {
    let format = image::guess_format(data).ok()?;
    match format {
        ImageFormat::Jpeg => Some((format, "image/jpeg")),
        ImageFormat::Png => Some((format, "image/png")),
        ImageFormat::WebP => Some((format, "image/webp")),
        ImageFormat::Gif => Some((format, "image/gif")),
        _ => None,
    }
}

/// Returns the original when it is upright and within the limits, otherwise a
/// JPEG scaled to fit. The error is a note that says why there is no image.
pub async fn fit(
    data: Vec<u8>,
    format: ImageFormat,
    mime_type: &'static str,
) -> Result<Picture, String> {
    let slot = SLOT.acquire().await.expect("the slot is never closed");
    spawn_blocking(move || {
        let _slot = slot;
        fit_blocking(data, format, mime_type)
    })
    .await
    .unwrap_or_else(|_| Err(unreadable()))
}

fn unreadable() -> String {
    "the image could not be read; not returned".into()
}

fn fit_blocking(
    data: Vec<u8>,
    format: ImageFormat,
    mime_type: &'static str,
) -> Result<Picture, String> {
    let mut reader = ImageReader::with_format(Cursor::new(&data), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| unreadable())?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!(
            "image of {width}x{height} pixels is too large to scale; not returned"
        ));
    }
    // A photo straight from a camera can be stored sideways, with an EXIF tag
    // that says how to turn it. Not every client reads the tag, so such an
    // image is always encoded again upright.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    if orientation == Orientation::NoTransforms
        && width.max(height) <= MAX_EDGE
        && data.len() <= MAX_BYTES
    {
        drop(decoder);
        return Ok(Picture {
            data,
            mime_type,
            width,
            height,
            scaled: false,
        });
    }

    let image = DynamicImage::from_decoder(decoder).map_err(|_| unreadable())?;
    let mut image = DynamicImage::ImageRgb8(on_white(image));
    if width.max(height) > MAX_EDGE {
        // Keeps the proportions, and at least one pixel on the short side.
        image = image.resize(MAX_EDGE, MAX_EDGE, FilterType::CatmullRom);
    }
    image.apply_orientation(orientation);
    let (width, height) = image.dimensions();
    for quality in JPEG_QUALITIES {
        let mut out = Vec::new();
        image
            .write_with_encoder(JpegEncoder::new_with_quality(&mut out, quality))
            .map_err(|_| "the image could not be re-encoded; not returned")?;
        if out.len() <= MAX_BYTES {
            return Ok(Picture {
                data: out,
                mime_type: "image/jpeg",
                width,
                height,
                scaled: true,
            });
        }
    }
    Err(format!(
        "image still larger than {MAX_BYTES} bytes after scaling; not returned"
    ))
}

/// JPEG has no transparency: paints the image on white, so a transparent area
/// does not turn black.
fn on_white(image: DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let image = image.into_rgba8();
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, alpha] = image.get_pixel(x, y).0;
        let blend = |channel: u8| {
            let alpha = u32::from(alpha);
            ((u32::from(channel) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
        };
        Rgb([blend(r), blend(g), blend(b)])
    })
}

//! The image optimizer every upload goes through (product images, and attachments from Sprint 16):
//! it turns a stored image into lossy WebP versions that fit inside the sizes it's given. Each use
//! runs it from its own queued job, off the request threads.

use std::io::Cursor;
use std::path::PathBuf;

use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use img_parts::jpeg::{Jpeg, JpegSegment, markers};
use img_parts::png::Png;
use img_parts::webp::{self as riff_webp, WebP};
use img_parts::{Bytes, ImageEXIF};
use laravel::{storage, task};

/// The longest side an upload may have, in pixels.
pub const MAX_SIDE: u32 = 10_000;

/// The most pixels an upload may have: a 40 MP RGB photo decodes to about 120 MB.
pub const MAX_PIXELS: u64 = 40_000_000;

/// The most memory one decode may take. A flat-colour PNG of a few megabytes can claim more pixels
/// than this holds; it fails instead of taking the worker's memory.
const MAX_DECODE_BYTES: u64 = 256 << 20;

/// The largest stored upload [`optimize`] reads: attachments may be 10 MiB, and `storage::get`
/// alone stops at 8 MiB.
pub const MAX_SOURCE_BYTES: u64 = 11 << 20;

/// libwebp's quality, 0 to 100: small files that still look like the photo.
const WEBP_QUALITY: f32 = 80.0;

/// An image's width and height, read from its header only: a huge image is refused before
/// anything decodes it. Fails when the file isn't an image the decoder knows.
pub async fn dimensions(path: PathBuf) -> laravel::Result<(u32, u32)> {
    task::spawn_blocking(move || -> laravel::Result<(u32, u32)> {
        Ok(ImageReader::open(path)?.with_guessed_format()?.into_dimensions()?)
    })
    .await?
}

/// Why an upload can't go through the optimizer, read from its header only, so a huge image is
/// refused before anything decodes it: unreadable, more than [`MAX_SIDE`] on a side, or more than
/// [`MAX_PIXELS`]. Product images and attachments give the same messages.
pub async fn check_size(path: PathBuf) -> Result<(), String> {
    let Ok((width, height)) = dimensions(path).await else {
        return Err("This image can't be read. Try a JPEG, PNG or WebP file.".to_owned());
    };
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!(
            "An image may be at most {} pixels on each side.",
            thousands(u64::from(MAX_SIDE))
        ));
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!(
            "An image may be at most {} megapixels.",
            MAX_PIXELS / 1_000_000
        ));
    }
    Ok(())
}

/// `10000` as "10,000".
fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// The image without its metadata (EXIF with GPS and camera serials, XMP, comments, text), its
/// pixels untouched: what an attachment keeps as its original. `content_type` is one of
/// `image/jpeg`, `image/png` or `image/webp`; anything else comes back as it is (a PDF).
///
/// - JPEG: keeps only the segments needed to show it the same (JFIF, the ICC colour profile,
///   Adobe's colour transform), plus a new EXIF holding only the orientation, so a camera photo
///   still opens upright. Anything after the main image's end marker (MPF's extra images, which
///   carry their own EXIF, or text glued on) is cut.
/// - PNG: drops `eXIf`, `tEXt`, `iTXt` and `zTXt` chunks, and anything after `IEND`.
/// - WebP: drops `EXIF` and `XMP ` chunks, and their flags in `VP8X`.
///
/// Fails when the container can't be parsed.
pub async fn without_metadata(content_type: &str, bytes: Vec<u8>) -> laravel::Result<Vec<u8>> {
    let strip: fn(Bytes) -> img_parts::Result<Bytes> = match content_type {
        "image/jpeg" => jpeg_without_metadata,
        "image/png" => png_without_metadata,
        "image/webp" => webp_without_metadata,
        _ => return Ok(bytes),
    };
    task::spawn_blocking(move || {
        strip(Bytes::from(bytes))
            .map(Vec::from)
            .map_err(|error| laravel::Error::msg(format!("The image's metadata can't be read: {error}")))
    })
    .await?
}

fn jpeg_without_metadata(bytes: Bytes) -> img_parts::Result<Bytes> {
    let main_image = bytes.slice(..main_jpeg_len(&bytes).unwrap_or(bytes.len()));
    let mut jpeg = Jpeg::from_bytes(main_image)?;
    let orientation = jpeg
        .exif()
        .and_then(|exif| Orientation::from_exif_chunk(&exif))
        .filter(|orientation| *orientation != Orientation::NoTransforms);
    jpeg.segments_mut().retain(shows_the_picture);
    if let Some(orientation) = orientation {
        jpeg.set_exif(Some(orientation_exif(orientation)));
    }
    Ok(jpeg.encoder().bytes())
}

/// Whether a JPEG segment is needed to show the picture as it was: every segment but the
/// application ones (APP0–APP15) and comments, except JFIF, the ICC profile and Adobe's colour
/// transform (without which CMYK photos change colour).
fn shows_the_picture(segment: &JpegSegment) -> bool {
    let contents = segment.contents();
    match segment.marker() {
        markers::APP0 => contents.starts_with(b"JFIF\0"),
        markers::APP2 => contents.starts_with(b"ICC_PROFILE\0"),
        markers::APP14 => contents.starts_with(b"Adobe"),
        markers::APP1..=markers::APP15 | markers::COM => false,
        _ => true,
    }
}

/// The length of a JPEG up to and with the main image's end marker (EOI), or `None` when it has
/// none (a cut-off file). Walks the markers: segments are skipped by their length, scan data byte
/// by byte, where a 0xFF is always followed by 0x00 (stuffing), a restart marker or a real marker.
fn main_jpeg_len(bytes: &[u8]) -> Option<usize> {
    let mut at = 2;
    while at + 1 < bytes.len() {
        if bytes[at] != 0xff {
            at += 1;
            continue;
        }
        match bytes[at + 1] {
            markers::EOI => return Some(at + 2),
            // Fill bytes, stuffing, a restart or TEM carry no length.
            0xff => at += 1,
            0x00 | 0x01 | markers::RST0..=markers::RST7 => at += 2,
            _ => {
                let length = bytes.get(at + 2..at + 4)?;
                at += 2 + usize::from(u16::from_be_bytes([length[0], length[1]]));
            }
        }
    }
    None
}

/// A minimal EXIF block (little-endian TIFF) holding one tag: the orientation.
fn orientation_exif(orientation: Orientation) -> Bytes {
    let mut tiff = Vec::with_capacity(26);
    tiff.extend_from_slice(b"II*\0");
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes());
    // Tag 0x0112 (Orientation), type SHORT, one value, held in the entry.
    tiff.extend_from_slice(&0x0112u16.to_le_bytes());
    tiff.extend_from_slice(&3u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&u16::from(orientation.to_exif()).to_le_bytes());
    tiff.extend_from_slice(&[0, 0]);
    // No next IFD.
    tiff.extend_from_slice(&0u32.to_le_bytes());
    Bytes::from(tiff)
}

fn png_without_metadata(bytes: Bytes) -> img_parts::Result<Bytes> {
    let mut png = Png::from_bytes(bytes)?;
    for kind in [*b"eXIf", *b"tEXt", *b"iTXt", *b"zTXt"] {
        png.remove_chunks_by_type(kind);
    }
    Ok(png.encoder().bytes())
}

fn webp_without_metadata(bytes: Bytes) -> img_parts::Result<Bytes> {
    let mut webp = WebP::from_bytes(bytes)?;
    webp.remove_chunks_by_id(riff_webp::CHUNK_XMP);
    // Also clears the EXIF and XMP flags in `VP8X`.
    webp.set_exif(None);
    Ok(webp.encoder().bytes())
}

/// Reads the image at `source` on the default disk and writes `{size}.webp` into `dest_dir` for
/// each size: the whole picture fitted inside a size×size box, never enlarged, turned the way the
/// photo's orientation says. Re-encoding from pixels drops metadata such as GPS.
pub async fn optimize(source: &str, dest_dir: &str, sizes: &[u32]) -> laravel::Result<()> {
    let bytes = storage::get_with_limit(source, MAX_SOURCE_BYTES).await?;
    let sizes = sizes.to_vec();
    let encoded = task::spawn_blocking(move || -> laravel::Result<Vec<(u32, Vec<u8>)>> {
        let (image, orientation) = decode(&bytes)?;
        sizes
            .into_iter()
            .map(|size| {
                let mut fitted = fit(&image, size);
                fitted.apply_orientation(orientation);
                Ok((size, webp(&fitted)?))
            })
            .collect()
    })
    .await??;

    for (size, webp) in encoded {
        storage::put(&format!("{dest_dir}/{size}.webp"), webp).await?;
    }
    Ok(())
}

/// The image as stored, with the turn its orientation asks for. Turning is left to each small
/// output, so the full-size image is never copied: the box is square, so fitting first gives the
/// same result.
fn decode(bytes: &[u8]) -> laravel::Result<(DynamicImage, Orientation)> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);

    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder()?;
    // `into_decoder` leaves the decoded size unchecked (only `ImageReader::decode` checks it).
    limits.reserve(decoder.total_bytes())?;
    let orientation = decoder.orientation()?;
    let image = DynamicImage::from_decoder(decoder)?;
    Ok((image, orientation))
}

/// The image fitted inside a `size`×`size` box, keeping its shape; a smaller one stays as it is.
fn fit(image: &DynamicImage, size: u32) -> DynamicImage {
    if image.width() <= size && image.height() <= size {
        image.clone()
    } else {
        image.resize(size, size, FilterType::Lanczos3)
    }
}

fn webp(image: &DynamicImage) -> laravel::Result<Vec<u8>> {
    let (width, height) = (image.width(), image.height());
    let encoded = if image.color().has_alpha() {
        let pixels = image.to_rgba8();
        webp::Encoder::from_rgba(&pixels, width, height).encode_simple(false, WEBP_QUALITY)
    } else {
        let pixels = image.to_rgb8();
        webp::Encoder::from_rgb(&pixels, width, height).encode_simple(false, WEBP_QUALITY)
    };
    let memory = encoded.map_err(|error| laravel::Error::msg(format!("WebP encoding failed: {error:?}")))?;
    Ok(memory.to_vec())
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, RgbImage};

    use super::*;

    fn photo(width: u32, height: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        }))
    }

    #[test]
    fn a_large_image_fits_inside_the_box() {
        let fitted = fit(&photo(4000, 3000), 512);
        assert_eq!((fitted.width(), fitted.height()), (512, 384));
        let fitted = fit(&photo(3000, 4000), 96);
        assert_eq!((fitted.width(), fitted.height()), (72, 96));
    }

    #[test]
    fn a_small_image_is_never_enlarged() {
        let fitted = fit(&photo(50, 30), 512);
        assert_eq!((fitted.width(), fitted.height()), (50, 30));
    }

    #[test]
    fn a_40_megapixel_photo_still_decodes() {
        let mut bytes = Cursor::new(Vec::new());
        photo(8000, 5000).write_to(&mut bytes, ImageFormat::Png).unwrap();
        let (image, _) = decode(bytes.get_ref()).unwrap();
        assert_eq!((image.width(), image.height()), (8000, 5000));
    }

    /// A PNG that says it is `width`×`height` 8-bit RGBA, with no real pixels after the header.
    fn png_claiming(width: u32, height: u32) -> Vec<u8> {
        let mut header = width.to_be_bytes().to_vec();
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in [
            (b"IHDR", header.as_slice()),
            (b"IDAT", &[0x78, 0x9c][..]),
            (b"IEND", &[][..]),
        ] {
            bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let mut checked = kind.to_vec();
            checked.extend_from_slice(data);
            bytes.extend_from_slice(&checked);
            bytes.extend_from_slice(&crc32(&checked).to_be_bytes());
        }
        bytes
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    #[test]
    fn an_image_too_big_for_memory_is_refused_before_it_is_read() {
        // 9,000 × 9,000 RGBA would take 324 MB once decoded, though a flat-colour PNG is small.
        let error = decode(&png_claiming(9_000, 9_000)).unwrap_err();
        let error = error.downcast_ref::<image::ImageError>().expect("an image error");
        assert!(matches!(error, image::ImageError::Limits(_)), "{error:?}");
    }

    #[test]
    fn the_output_is_a_lossy_webp() {
        let bytes = webp(&photo(64, 48)).unwrap();
        let decoded = image::load_from_memory_with_format(&bytes, ImageFormat::WebP).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (64, 48));
        // A lossy WebP's first chunk is `VP8 ` (lossless is `VP8L`).
        assert_eq!(&bytes[12..16], b"VP8 ");
    }
}

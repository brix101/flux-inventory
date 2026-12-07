//! Edge cases of product images beyond `tests/product_images.rs`: EXIF orientation and metadata,
//! crafted and corrupt files, transparency and WebP uploads, archived and hidden products, what
//! `show` will and won't serve, removal while processing, and the guest 401.

mod support;

use std::io::Cursor;

use app::jobs::OptimizeProductImage;
use app::models::{CompanyProduct, Product, User};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbImage, RgbaImage};
use laravel::http::client::Attachment;
use laravel::model::create;
use laravel::queue;
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{entries, join, manager_of, product, put_in_groups, two_companies};

/// A JPEG stored 800×400 (top half red, bottom half blue) with EXIF Orientation 6 (turn 90°
/// clockwise to show it), a `Make` of `FLUXEXIFMAKE` and a GPS block. Shown upright it is 400×800,
/// blue on the left and red on the right. Built with `sips` plus a hand-written APP1 segment.
const ROTATED: &str = "tests/fixtures/rotated-exif-6.jpg";

fn encode(image: DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

fn jpeg(width: u32, height: u32) -> Vec<u8> {
    encode(
        DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x * 255 / width) as u8, (y * 255 / height) as u8, 90])
        })),
        ImageFormat::Jpeg,
    )
}

fn photo() -> Attachment {
    Attachment::from_data(jpeg(800, 600), "photo.jpg")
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

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    let mut checked = kind.to_vec();
    checked.extend_from_slice(data);
    chunk.extend_from_slice(&crc32(&checked).to_be_bytes());
    chunk
}

/// A PNG whose header says `width`×`height` (8-bit RGB) followed by pixel data that isn't valid:
/// a few hundred bytes however large it claims to be.
fn png_header_only(width: u32, height: u32) -> Vec<u8> {
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(png_chunk(b"IHDR", &header));
    bytes.extend(png_chunk(b"IDAT", &[0x55; 200]));
    bytes.extend(png_chunk(b"IEND", &[]));
    bytes
}

/// A real JPEG cut off before its scan: the header (and so its size) reads, the pixels don't.
fn truncated_jpeg() -> Vec<u8> {
    let bytes = jpeg(800, 600);
    let scan = bytes
        .windows(2)
        .position(|pair| pair == [0xff, 0xda])
        .expect("a start of scan");
    let mut cut = bytes[..scan].to_vec();
    cut.extend_from_slice(&[0xff, 0xd9]);
    cut
}

fn image_base(code: &str, product: &Product) -> String {
    format!("/{code}/products/{}/image", product.id)
}

fn product_url(code: &str, product: &Product) -> String {
    format!("/{code}/products/{}", product.id)
}

async fn upload(app: &Application, user: &User, code: &str, product: &Product, file: Attachment) -> TestResponse {
    app.post(image_base(code, product))
        .acting_as(user)
        .from(&product_url(code, product))
        .attach("image", file)
        .await
}

async fn reload(product: &Product) -> laravel::Result<Product> {
    Product::find_or_fail(product.id).await
}

async fn stored_files() -> laravel::Result<Vec<String>> {
    let mut files: Vec<String> = storage::all_files("products")?.try_collect().await?;
    files.sort_unstable();
    Ok(files)
}

async fn webp_at(path: &str) -> (Vec<u8>, DynamicImage) {
    let bytes = storage::get(path).await.expect("the file is on the disk").to_vec();
    let image = image::load_from_memory_with_format(&bytes, ImageFormat::WebP).expect("a WebP image");
    (bytes, image)
}

/// The chunk names of a WebP file (`VP8 `, `VP8X`, `ALPH`, `EXIF`, ..), in order.
fn riff_chunks(bytes: &[u8]) -> Vec<String> {
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WEBP");
    let mut chunks = Vec::new();
    let mut at = 12;
    while at + 8 <= bytes.len() {
        chunks.push(String::from_utf8_lossy(&bytes[at..at + 4]).into_owned());
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        at += 8 + size + size % 2;
    }
    chunks
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle)
}

#[laravel::test]
async fn a_rotated_photo_comes_out_upright_without_its_exif_or_gps(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    // The fixture is what it claims: stored sideways, with orientation 6 and the metadata.
    let fixture = std::fs::read(ROTATED)?;
    let mut decoder = ImageReader::new(Cursor::new(&fixture))
        .with_guessed_format()?
        .into_decoder()
        .unwrap();
    assert_eq!(decoder.dimensions(), (800, 400));
    assert_eq!(decoder.orientation().unwrap(), image::metadata::Orientation::Rotate90);
    assert!(contains(&fixture, b"FLUXEXIFMAKE") && contains(&fixture, b"Exif\0\0"));

    upload(&app, &ana, "alpha", &bolt, Attachment::from_path(ROTATED))
        .await
        .assert_redirect_back_without_errors();

    let bolt = reload(&bolt).await?;
    let folder = Product::image_folder(bolt.id, bolt.image_version.as_deref().expect("shown"));
    disk.assert_missing(&format!("{folder}/original.jpg")).await;

    for (size, expected) in [(512, (256, 512)), (96, (48, 96))] {
        let (bytes, image) = webp_at(&format!("{folder}/{size}.webp")).await;
        assert_eq!((image.width(), image.height()), expected, "{size} px is upright");

        // Upright: the stored top (red) is now on the right, the bottom (blue) on the left.
        let rgb = image.to_rgb8();
        let (width, height) = expected;
        let left = rgb.get_pixel(width / 8, height / 2);
        let right = rgb.get_pixel(width - 1 - width / 8, height / 2);
        assert!(
            left[2] > 150 && left[0] < 100,
            "{size} px: blue on the left, got {left:?}"
        );
        assert!(
            right[0] > 150 && right[2] < 100,
            "{size} px: red on the right, got {right:?}"
        );

        let chunks = riff_chunks(&bytes);
        assert!(
            chunks
                .iter()
                .all(|chunk| chunk == "VP8 " || chunk == "VP8X" || chunk == "ALPH"),
            "{size} px: no metadata chunks, got {chunks:?}"
        );
        for marker in [&b"Exif"[..], b"FLUXEXIFMAKE", b"XMP"] {
            assert!(!contains(&bytes, marker), "{size} px still carries {marker:?}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn a_header_over_10000_pixels_is_refused_before_anything_is_stored(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    for (width, height) in [(10_000, 10_001), (10_001, 10_000)] {
        app.post(image_base("alpha", &bolt))
            .acting_as(&ana)
            .header("accept", "application/json")
            .attach(
                "image",
                Attachment::from_data(png_header_only(width, height), "huge.png"),
            )
            .await
            .assert_invalid_messages(&[("image", "at most 10,000 pixels")]);
    }

    let bolt = reload(&bolt).await?;
    assert_eq!((bolt.image_version, bolt.image_pending_version), (None, None));
    assert!(stored_files().await?.is_empty());
    assert!(
        entries("product", bolt.id)
            .await?
            .iter()
            .all(|e| e.event != "product.image_changed")
    );

    Ok(())
}

/// A JPEG cut off before its scan is refused at upload (its size can't be read without it).
#[laravel::test]
async fn a_jpeg_cut_off_before_its_pixels_is_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(image_base("alpha", &bolt))
        .acting_as(&ana)
        .header("accept", "application/json")
        .attach("image", Attachment::from_data(truncated_jpeg(), "broken.jpg"))
        .await
        .assert_invalid_messages(&[("image", "can't be read")]);
    assert!(stored_files().await?.is_empty());
    assert_eq!(reload(&bolt).await?.image_pending_version, None);

    Ok(())
}

/// A file whose header reads but whose pixels don't gets through the upload checks (they read the
/// header only); the job then fails on it. It never replaces the current image, and once its tries
/// are used up nothing of it is left.
#[laravel::test]
async fn a_corrupt_file_with_a_valid_header_never_becomes_the_image(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let current = reload(&bolt).await?.image_pending_version.unwrap();
    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version: current.clone(),
    })
    .await
    .assert_succeeded();
    let good_files = stored_files().await?;

    upload(
        &app,
        &ana,
        "alpha",
        &bolt,
        Attachment::from_data(png_header_only(800, 600), "broken.png"),
    )
    .await
    .assert_redirect_back_without_errors();
    let pending = reload(&bolt).await?.image_pending_version.expect("pending");

    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version: pending.clone(),
    })
    .await
    .assert_failed();
    let after = reload(&bolt).await?;
    assert_eq!(
        after.image_version.as_deref(),
        Some(current.as_str()),
        "the old image stays"
    );
    assert_eq!(
        after.image_pending_version.as_deref(),
        Some(pending.as_str()),
        "retried later"
    );

    // Out of tries.
    OptimizeProductImage {
        product_id: bolt.id,
        version: pending,
    }
    .drop_upload()
    .await?;
    let after = reload(&bolt).await?;
    assert_eq!(after.image_version.as_deref(), Some(current.as_str()));
    assert_eq!(after.image_pending_version, None);
    assert_eq!(
        stored_files().await?,
        good_files,
        "only the current image's files are left"
    );

    Ok(())
}

#[laravel::test]
async fn a_transparent_png_keeps_its_transparency(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    // Left half see-through, right half solid green.
    let png = encode(
        DynamicImage::ImageRgba8(RgbaImage::from_fn(600, 300, |x, _| {
            if x < 300 {
                image::Rgba([0, 0, 0, 0])
            } else {
                image::Rgba([20, 180, 40, 255])
            }
        })),
        ImageFormat::Png,
    );

    upload(&app, &ana, "alpha", &bolt, Attachment::from_data(png, "logo.png"))
        .await
        .assert_redirect_back_without_errors();

    let bolt = reload(&bolt).await?;
    let folder = Product::image_folder(bolt.id, bolt.image_version.as_deref().unwrap());
    let (_, image) = webp_at(&format!("{folder}/512.webp")).await;
    assert_eq!((image.width(), image.height()), (512, 256));
    assert!(image.color().has_alpha(), "the WebP has an alpha channel");
    let rgba = image.to_rgba8();
    assert!(rgba.get_pixel(40, 128)[3] < 16, "still see-through");
    assert!(rgba.get_pixel(470, 128)[3] > 240, "still solid");

    Ok(())
}

#[laravel::test]
async fn a_webp_upload_is_accepted_and_its_original_deleted(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let webp = encode(
        DynamicImage::ImageRgb8(RgbImage::from_fn(700, 350, |x, _| {
            image::Rgb([(x % 256) as u8, 60, 60])
        })),
        ImageFormat::WebP,
    );

    // Named `.png`: the type comes from the content.
    upload(
        &app,
        &ana,
        "alpha",
        &bolt,
        Attachment::from_data(webp, "named-wrong.png"),
    )
    .await
    .assert_redirect_back_without_errors();

    let bolt = reload(&bolt).await?;
    let folder = Product::image_folder(bolt.id, bolt.image_version.as_deref().expect("shown"));
    let (_, large) = webp_at(&format!("{folder}/512.webp")).await;
    assert_eq!((large.width(), large.height()), (512, 256));
    let (_, small) = webp_at(&format!("{folder}/96.webp")).await;
    assert_eq!((small.width(), small.height()), (96, 48));
    disk.assert_missing(&format!("{folder}/original.webp")).await;
    disk.assert_missing(&format!("{folder}/original.png")).await;
    assert_eq!(stored_files().await?.len(), 2);

    Ok(())
}

#[laravel::test]
async fn a_one_pixel_strip_stays_at_least_one_pixel_high(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    upload(
        &app,
        &ana,
        "alpha",
        &bolt,
        Attachment::fake_image("strip.png", 10_000, 1),
    )
    .await
    .assert_redirect_back_without_errors();

    let bolt = reload(&bolt).await?;
    let folder = Product::image_folder(bolt.id, bolt.image_version.as_deref().expect("shown"));
    let (_, large) = webp_at(&format!("{folder}/512.webp")).await;
    assert_eq!((large.width(), large.height()), (512, 1));
    let (_, small) = webp_at(&format!("{folder}/96.webp")).await;
    assert_eq!((small.width(), small.height()), (96, 1));

    Ok(())
}

/// The catalog is shared: archiving it for everyone or hiding it in one company doesn't freeze the
/// shared details (the product form saves either way), so the image follows the same rule.
#[laravel::test]
async fn archived_and_hidden_products_can_still_change_their_image(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@images.test").await?;
    let archived = product(&s.alpha, "Old bolt", "OLD-1").await?;
    let hidden = product(&s.alpha, "Hidden bolt", "HID-1").await?;

    app.post(format!("{}/archive", product_url("alpha", &archived)))
        .acting_as(&ana)
        .await
        .assert_redirect();
    assert!(!reload(&archived).await?.active);
    create!(CompanyProduct::factory().for_product(&hidden) { company_id: s.beta.id, active: false }).await?;

    upload(&app, &ana, "alpha", &archived, photo())
        .await
        .assert_redirect_back_without_errors();
    upload(&app, &ben, "beta", &hidden, photo())
        .await
        .assert_redirect_back_without_errors();

    assert!(reload(&archived).await?.image_version.is_some());
    assert!(reload(&hidden).await?.image_version.is_some());

    Ok(())
}

#[laravel::test]
async fn the_job_still_finishes_after_the_product_is_archived(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_pending_version.unwrap();
    app.post(format!("{}/archive", product_url("alpha", &bolt)))
        .acting_as(&ana)
        .await
        .assert_redirect();
    let before = entries("product", bolt.id).await?.len();

    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version: version.clone(),
    })
    .await
    .assert_succeeded();

    let bolt = reload(&bolt).await?;
    assert!(!bolt.active, "still archived");
    assert_eq!(bolt.image_version.as_deref(), Some(version.as_str()));
    assert_eq!(bolt.image_pending_version, None);
    assert_eq!(
        entries("product", bolt.id).await?.len(),
        before,
        "the job writes no history"
    );

    Ok(())
}

#[laravel::test]
async fn only_the_current_version_is_cached_for_good(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let current = reload(&bolt).await?.image_pending_version.unwrap();
    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version: current.clone(),
    })
    .await
    .assert_succeeded();
    // A newer upload still processing: its version isn't served yet.
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let pending = reload(&bolt).await?.image_pending_version.unwrap();
    let base = image_base("alpha", &bolt);

    let immutable = "private, max-age=31536000, immutable";
    for size in ["96", "512"] {
        app.get(format!("{base}/{size}?v={current}"))
            .acting_as(&ana)
            .await
            .assert_ok()
            .assert_header("cache-control", immutable);
    }
    for query in [
        String::new(),
        "?v=".to_owned(),
        format!("?v={pending}"),
        "?v=00000000-0000-0000-0000-000000000000".to_owned(),
        format!("?v={}", current.to_uppercase()),
        "?v=../../..".to_owned(),
        format!("?v={current}&v=other"),
    ] {
        app.get(format!("{base}/96{query}"))
            .acting_as(&ana)
            .await
            .assert_ok()
            .assert_header("cache-control", "private, no-cache");
    }

    Ok(())
}

/// The served bytes are the optimized file of the size asked for: never the original, never the
/// other size, and nothing outside the product's version folder.
#[laravel::test]
async fn show_serves_only_the_optimized_file_it_was_asked_for(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    storage::put(".env", "APP_KEY=secret").await?;
    storage::put("products/secret.txt", "not an image").await?;

    // Pending only: the original sits on the disk, and is not served.
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_pending_version.unwrap();
    for size in ["96", "512"] {
        let response = app
            .get(format!("{}/{size}?v={version}", image_base("alpha", &bolt)))
            .acting_as(&ana)
            .await;
        response.assert_not_found();
        assert!(
            !response.header("cache-control").unwrap_or("").contains("immutable"),
            "a 404 is never cached for good"
        );
    }

    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version: version.clone(),
    })
    .await
    .assert_succeeded();
    let folder = Product::image_folder(bolt.id, &version);
    for size in ["96", "512"] {
        let file = storage::get(&format!("{folder}/{size}.webp")).await?;
        let response = app
            .get(format!("{}/{size}?v={version}", image_base("alpha", &bolt)))
            .acting_as(&ana)
            .await;
        response.assert_ok().assert_header("content-type", "image/webp");
        assert_eq!(
            response.header("content-length"),
            Some(file.len().to_string().as_str()),
            "{size}: the {size} px file"
        );
    }

    for size in [
        "original",
        "original.jpg",
        "96.webp",
        "1024",
        "-96",
        "96%2F..%2F..%2F..%2F.env",
        "..%2F..%2Fsecret.txt",
        "%2e%2e",
        "96%00",
        "%2096",
    ] {
        let response = app
            .get(format!("{}/{size}", image_base("alpha", &bolt)))
            .acting_as(&ana)
            .await;
        response.assert_not_found();
    }
    for product in ["abc", "0", "-1", "999999999", "1.5", "..%2Fsecret.txt"] {
        app.get(format!("/alpha/products/{product}/image/96"))
            .acting_as(&ana)
            .await
            .assert_not_found();
    }

    Ok(())
}

#[laravel::test]
async fn a_beta_member_sees_an_alpha_owned_image_and_strangers_do_not(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_version.unwrap();

    // Beta only, read only.
    put_in_groups(&s.beta, &s.beta_user, &["viewer"]).await?;
    app.get(format!("{}/96?v={version}", image_base("beta", &bolt)))
        .acting_as(&s.beta_user)
        .await
        .assert_ok()
        .assert_header("content-type", "image/webp");
    // Viewer can't change it, and a 403 stores nothing.
    upload(&app, &s.beta_user, "beta", &bolt, photo())
        .await
        .assert_forbidden();
    app.delete(image_base("beta", &bolt))
        .acting_as(&s.beta_user)
        .await
        .assert_forbidden();
    assert_eq!(stored_files().await?.len(), 2);
    assert_eq!(reload(&bolt).await?.image_version, Some(version.clone()));

    // A member of neither company, even with every group in a third.
    let stranger = create!(User::factory() { name: "Sam Stranger", email: "sam@stranger.test" }).await?;
    let gamma = support::gamma().await?;
    join(&gamma, &stranger).await?;
    put_in_groups(&gamma, &stranger, &["inventory_manager", app::access::ADMINISTRATOR]).await?;
    for code in ["alpha", "beta"] {
        app.get(format!("{}/96?v={version}", image_base(code, &bolt)))
            .acting_as(&stranger)
            .await
            .assert_forbidden();
        upload(&app, &stranger, code, &bolt, photo()).await.assert_forbidden();
        app.delete(image_base(code, &bolt))
            .acting_as(&stranger)
            .await
            .assert_forbidden();
    }
    // Through their own company, the shared image is theirs to see.
    app.get(format!("{}/96?v={version}", image_base("gamma", &bolt)))
        .acting_as(&stranger)
        .await
        .assert_ok();
    assert_eq!(reload(&bolt).await?.image_version, Some(version));

    Ok(())
}

#[laravel::test]
async fn a_super_admin_changes_an_image_without_any_group(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let root = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;

    upload(&app, &root, "beta", &bolt, photo())
        .await
        .assert_redirect_back_without_errors();
    let version = reload(&bolt).await?.image_version.expect("shown");
    app.get(format!("{}/512?v={version}", image_base("alpha", &bolt)))
        .acting_as(&root)
        .await
        .assert_ok();
    app.delete(image_base("alpha", &bolt))
        .acting_as(&root)
        .await
        .assert_redirect();
    assert_eq!(reload(&bolt).await?.image_version, None);

    let events: Vec<(String, String)> = entries("product", bolt.id)
        .await?
        .into_iter()
        .map(|entry| (entry.event, entry.user_name))
        .collect();
    assert_eq!(
        &events[events.len() - 2..],
        [
            ("product.image_changed".to_owned(), "Sam Super".to_owned()),
            ("product.image_removed".to_owned(), "Sam Super".to_owned()),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn removing_while_processing_drops_both_and_the_job_then_does_nothing(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let first = reload(&bolt).await?.image_pending_version.unwrap();
    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version: first,
    })
    .await
    .assert_succeeded();
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let pending = reload(&bolt).await?.image_pending_version.unwrap();
    let before = entries("product", bolt.id).await?.len();

    app.delete(image_base("alpha", &bolt))
        .acting_as(&ana)
        .from(&product_url("alpha", &bolt))
        .await
        .assert_redirect_back();

    let after = reload(&bolt).await?;
    assert_eq!((after.image_version, after.image_pending_version), (None, None));
    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 1, "one entry");
    assert_eq!(logs[before].event, "product.image_removed");
    assert!(stored_files().await?.is_empty(), "{:?}", stored_files().await?);

    // The upload's job runs afterwards, its folder already gone: nothing comes back.
    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version: pending,
    })
    .await
    .assert_succeeded();
    let after = reload(&bolt).await?;
    assert_eq!((after.image_version, after.image_pending_version), (None, None));
    assert!(stored_files().await?.is_empty());
    assert_eq!(entries("product", bolt.id).await?.len(), before + 1);

    Ok(())
}

#[laravel::test]
async fn a_removal_from_beta_shows_in_both_audit_logs_by_its_actor(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();

    app.delete(image_base("beta", &bolt))
        .acting_as(&ben)
        .await
        .assert_redirect();

    let entry = entries("product", bolt.id).await?.pop().unwrap();
    assert_eq!(entry.event, "product.image_removed");
    assert_eq!(entry.user_name, "Ben Cruz");
    assert_eq!(
        (entry.company_id, entry.owner_company_id),
        (Some(s.beta.id), Some(s.alpha.id))
    );
    for (user, code) in [(&ana, "alpha"), (&ben, "beta")] {
        let page = app
            .get(format!("/{code}/settings/audit?event=product.image_removed"))
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia();
        let rows = page.prop("entries.data").and_then(Value::as_array).cloned().unwrap();
        assert_eq!(rows.len(), 1, "{code}'s Audit log lists the removal once");
    }

    Ok(())
}

#[laravel::test]
async fn uploads_without_a_file_or_to_a_missing_product_store_nothing(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(image_base("alpha", &bolt))
        .acting_as(&ana)
        .json(serde_json::json!({}))
        .await
        .assert_invalid(&["image"]);
    app.post(image_base("alpha", &bolt))
        .acting_as(&ana)
        .json(serde_json::json!({ "image": "products/1/x/original.jpg" }))
        .await
        .assert_invalid(&["image"]);
    app.post("/alpha/products/999999999/image")
        .acting_as(&ana)
        .attach("image", photo())
        .await
        .assert_not_found();
    app.delete("/alpha/products/999999999/image")
        .acting_as(&ana)
        .await
        .assert_not_found();

    assert!(stored_files().await?.is_empty());
    assert!(
        entries("product", bolt.id)
            .await?
            .iter()
            .all(|e| !e.event.starts_with("product.image"))
    );

    Ok(())
}

/// Browsers that don't send `Sec-Fetch-Dest` (Safari before 16.4, some embedded views) still ask
/// for images with an image-first `Accept`. The plan: a signed-out image request gets 401 and is
/// never where login lands.
#[laravel::test]
async fn a_guest_image_request_without_sec_fetch_dest_is_not_where_login_lands(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &s.alpha_user, "alpha", &bolt, photo())
        .await
        .assert_redirect();

    let request = app
        .get(format!("{}/96", image_base("alpha", &bolt)))
        .header("accept", "image/avif,image/webp,image/apng,image/*,*/*;q=0.8")
        .await;

    let login_page = app.get("/login").with_cookies_from(&request).await;
    app.post("/login")
        .with_cookies_from(&login_page)
        .form([("email", s.alpha_user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/");

    Ok(())
}

#[laravel::test]
async fn a_guest_gets_401_for_any_image_url_and_never_a_file(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_version.unwrap();

    for url in [
        format!("{}/96?v={version}", image_base("alpha", &bolt)),
        format!("{}/512", image_base("beta", &bolt)),
        format!("{}/300", image_base("alpha", &bolt)),
        "/nowhere/products/1/image/96".to_owned(),
    ] {
        let response = app.get(&url).header("sec-fetch-dest", "image").await;
        response.assert_unauthorized();
        assert_ne!(response.header("content-type"), Some("image/webp"), "{url}");
    }
    // An image-destination POST or DELETE is not let through either.
    app.delete(image_base("alpha", &bolt))
        .header("sec-fetch-dest", "image")
        .await
        .assert_status(302);
    assert_eq!(reload(&bolt).await?.image_version, Some(version));

    Ok(())
}

/// Reseeding (`migrate:fresh --seed`) starts the ids over, so an earlier seed's folders sit under
/// the same product ids. Tests seed once, so the earlier seed's leftovers are put there by hand: an
/// old version's sizes, a stray original, and a folder for a product that no longer exists. Only
/// the new seed's two sizes per pictured product are left.
#[laravel::test]
async fn a_second_seed_leaves_no_originals_or_orphan_folders(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    for id in 1..=40 {
        storage::put(&format!("products/{id}/old-version/96.webp"), "old").await?;
        storage::put(&format!("products/{id}/old-version/512.webp"), "old").await?;
        storage::put(&format!("products/{id}/half-done/original.png"), "old").await?;
    }
    storage::put("products/5000/old-version/96.webp", "old").await?;
    app.seed(app::seeders::database).await;

    let products = Product::query().get().await?;
    let mut expected: Vec<String> = products
        .iter()
        .filter_map(|product| {
            let version = product.image_version.as_deref()?;
            let folder = Product::image_folder(product.id, version);
            Some([format!("{folder}/512.webp"), format!("{folder}/96.webp")])
        })
        .flatten()
        .collect();
    expected.sort_unstable();
    assert!(!expected.is_empty());
    assert_eq!(stored_files().await?, expected, "only the current versions' two sizes");
    let folders: Vec<String> = storage::all_directories("products")?.try_collect().await?;
    assert_eq!(
        folders.len(),
        expected.len(),
        "a product folder and a version folder per pictured product: {folders:?}"
    );

    Ok(())
}

/// Any guest GET that isn't the browser opening a page gets 401 and is never where login lands: a
/// `fetch` (`Sec-Fetch-Dest: empty`), or a client without `Sec-Fetch-Dest` asking for JSON.
#[laravel::test]
async fn a_guest_fetch_that_is_not_a_page_gets_401_and_is_not_where_login_lands(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;

    for (name, value) in [("sec-fetch-dest", "empty"), ("accept", "application/json")] {
        let request = app.get("/alpha/products").header(name, value).await;
        request.assert_unauthorized();
        let login_page = app.get("/login").with_cookies_from(&request).await;
        app.post("/login")
            .with_cookies_from(&login_page)
            .form([("email", s.alpha_user.email.as_str()), ("password", "password")])
            .await
            .assert_redirect_to("/");
    }

    Ok(())
}

/// A page the guest opens in the browser still goes to login and is where login lands, with or
/// without `Sec-Fetch-Dest`; an Inertia visit still goes to login without being remembered.
#[laravel::test]
async fn a_guest_opening_a_page_is_still_sent_to_login_and_back(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let navigation = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

    for with_fetch_dest in [true, false] {
        let mut visit = app.get("/alpha/products").header("accept", navigation);
        if with_fetch_dest {
            visit = visit.header("sec-fetch-dest", "document");
        }
        let visit = visit.await;
        visit.assert_redirect_to("/login");
        let login_page = app.get("/login").with_cookies_from(&visit).await;
        app.post("/login")
            .with_cookies_from(&login_page)
            .form([("email", s.alpha_user.email.as_str()), ("password", "password")])
            .await
            .assert_redirect_to("/alpha/products");
    }

    let login_page = app.get("/login").await;
    let version = login_page
        .text()
        .split_once(r#""version":""#)
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(version, _)| version.to_owned())
        .expect("the page has an asset version");
    let visit = app
        .get("/alpha/products")
        .with_cookies_from(&login_page)
        .header("x-inertia", "true")
        .header("x-inertia-version", &version)
        .header("sec-fetch-dest", "empty")
        .header("accept", "text/html, application/xhtml+xml")
        .await;
    visit.assert_redirect_to("/login");
    let login_page = app.get("/login").with_cookies_from(&visit).await;
    app.post("/login")
        .with_cookies_from(&login_page)
        .form([("email", s.alpha_user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/");

    Ok(())
}

/// A retry after the job's commit (its after-commit cleanup failed) or a redelivery after a worker
/// died finds the version already shown: it does nothing, and the image stays.
#[laravel::test]
async fn running_the_job_again_keeps_the_image_it_showed(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_pending_version.unwrap();
    let job = || OptimizeProductImage {
        product_id: bolt.id,
        version: version.clone(),
    };

    app.job(job()).await.assert_succeeded();
    let files = stored_files().await?;
    let folder = Product::image_folder(bolt.id, &version);
    assert_eq!(files, [format!("{folder}/512.webp"), format!("{folder}/96.webp")]);

    app.job(job()).await.assert_succeeded();
    // What the `failed` hook would run if a later try of the same job ran out.
    job().drop_upload().await?;

    let after = reload(&bolt).await?;
    assert_eq!(after.image_version.as_deref(), Some(version.as_str()));
    assert_eq!(after.image_pending_version, None);
    assert_eq!(stored_files().await?, files, "both sizes are still there");
    assert!(
        entries("product", bolt.id)
            .await?
            .iter()
            .all(|e| e.event != "product.image_failed")
    );

    Ok(())
}

/// When an upload's job fails for good, the product's history says so ("Image: couldn't be
/// processed") on the product page in every company and in both companies' Audit logs, by the
/// person who uploaded it. Under the `sync` queue the job fails during the upload itself, so the
/// upload answers with an error toast instead of "Image uploaded", and leaves no files.
#[laravel::test]
async fn an_upload_that_cant_be_processed_says_so_in_its_history(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(image_base("beta", &bolt))
        .acting_as(&ben)
        .from(&product_url("beta", &bolt))
        .attach("image", Attachment::from_data(png_header_only(800, 600), "broken.png"))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("error", "The image for Hex bolt M8 couldn't be processed.");

    let after = reload(&bolt).await?;
    assert_eq!((after.image_version, after.image_pending_version), (None, None));
    assert!(stored_files().await?.is_empty());
    let folders: Vec<String> = storage::directories("products")?.try_collect().await?;
    assert!(folders.is_empty(), "{folders:?}");

    let logs = entries("product", bolt.id).await?;
    let failed = logs.last().unwrap();
    assert_eq!(failed.event, "product.image_failed");
    assert_eq!(failed.changes.0.len(), 1);
    assert_eq!(failed.changes.0[0].field, "Image");
    assert_eq!(failed.changes.0[0].new.as_deref(), Some("couldn't be processed"));
    assert_eq!(failed.user_name, "Ben Cruz", "the uploader, carried into the job");
    assert_eq!(failed.company_id, Some(s.beta.id), "the editing company");
    assert_eq!(failed.owner_company_id, Some(s.alpha.id), "and the owner");

    Ok(())
}

/// A failed upload that a newer one (or Remove image) already replaced writes nothing.
#[laravel::test]
async fn a_replaced_upload_that_fails_writes_no_history(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let first = reload(&bolt).await?.image_pending_version.unwrap();
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let second = reload(&bolt).await?.image_pending_version.unwrap();
    let before = entries("product", bolt.id).await?.len();

    OptimizeProductImage {
        product_id: bolt.id,
        version: first.clone(),
    }
    .drop_upload()
    .await?;

    assert_eq!(entries("product", bolt.id).await?.len(), before);
    assert_eq!(reload(&bolt).await?.image_pending_version, Some(second.clone()));
    let files = stored_files().await?;
    assert!(files.iter().all(|f| !f.contains(&first)), "{files:?}");
    assert!(files.iter().any(|f| f.contains(&second)), "{files:?}");

    Ok(())
}

/// Removing the image, or replacing it, leaves no empty folders behind.
#[laravel::test]
async fn removing_or_replacing_leaves_no_empty_folders(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let products_folder = || async { storage::directories("products")?.try_collect::<Vec<String>>().await };

    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_version.unwrap();
    let versions: Vec<String> = storage::directories(&Product::images_folder(bolt.id))?
        .try_collect()
        .await?;
    assert_eq!(versions, [Product::image_folder(bolt.id, &version)]);

    app.delete(image_base("alpha", &bolt))
        .acting_as(&ana)
        .from(&product_url("alpha", &bolt))
        .await
        .assert_redirect_back();
    assert!(products_folder().await?.is_empty(), "{:?}", products_folder().await?);

    Ok(())
}

/// An image may have at most 40 megapixels (each side within 10,000): a flat-colour PNG of a few
/// megabytes could otherwise take most of a gigabyte to process.
#[laravel::test]
async fn an_image_over_40_megapixels_is_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(image_base("alpha", &bolt))
        .acting_as(&ana)
        .header("accept", "application/json")
        .attach("image", Attachment::from_data(png_header_only(8_000, 5_001), "big.png"))
        .await
        .assert_invalid_messages(&[("image", "at most 40 megapixels")]);
    assert!(stored_files().await?.is_empty());

    // Exactly 40 megapixels gets through the upload checks.
    let _queue = queue::fake();
    app.post(image_base("alpha", &bolt))
        .acting_as(&ana)
        .header("accept", "application/json")
        .attach("image", Attachment::from_data(png_header_only(8_000, 5_000), "big.png"))
        .await
        .assert_redirect();
    assert!(reload(&bolt).await?.image_pending_version.is_some());

    Ok(())
}

/// Someone without `catalog:edit` is refused before the file is looked at: no 422 for a missing
/// or oversized file, a 403.
#[laravel::test]
async fn a_non_editor_is_refused_before_the_file_is_checked(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(image_base("alpha", &bolt))
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_forbidden();
    app.post(image_base("alpha", &bolt))
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .attach("image", Attachment::from_data(vec![0; 6 * 1024 * 1024], "huge.jpg"))
        .await
        .assert_forbidden();
    assert!(stored_files().await?.is_empty());

    Ok(())
}

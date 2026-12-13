//! Sprint 16 slice 2: uploading attachments with a note (`POST /{company}/attachments`,
//! `attachments::store`), `OptimizeAttachmentImage`, and the attachments in the notes prop.

use std::io::Cursor;

use crate::support::{join, jpeg, manager_of, member_in, notifications_of, page_notes, pdf, product, two_companies};
use app::attachments::{self, clean_name};
use app::jobs::OptimizeAttachmentImage;
use app::models::{Attachment, AttachmentStatus, Company, Note, Product, User};
use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage};
use laravel::http::client::Attachment as File;
use laravel::model::{create, update};
use laravel::queue;
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

const URL: &str = "/alpha/attachments";

/// Ana edits products in Alpha (Inventory Manager, Administrator); Vic only views them.
struct People {
    alpha: Company,
    beta: Company,
    ana: User,
    vic: User,
    bolt: Product,
}

async fn people() -> laravel::Result<People> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@uploads.test").await?;
    let vic = member_in(&s.alpha, "Vic Viewer", "vic@uploads.test", &["inventory_user"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    Ok(People {
        alpha: s.alpha,
        beta: s.beta,
        ana,
        vic,
        bolt,
    })
}

fn page(product: &Product) -> String {
    format!("/alpha/products/{}", product.id)
}

/// A JSON-answered upload on the product with this text and these files.
async fn upload(app: &Application, user: &User, product: &Product, body: &str, files: Vec<File>) -> TestResponse {
    let mut request = app
        .post(URL)
        .acting_as(user)
        .header("accept", "application/json")
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", product.id.to_string()),
            ("body", body.to_owned()),
        ]);
    for file in files {
        request = request.attach("files[]", file);
    }
    request.await
}

fn photo(name: &str) -> File {
    File::from_data(jpeg(800, 600), name)
}

fn sheet(name: &str) -> File {
    File::from_data(pdf(), name)
}

async fn attachments_on(product: &Product) -> laravel::Result<Vec<Attachment>> {
    Attachment::query()
        .filter(Attachment::record_id.eq(product.id))
        .order_by(Attachment::id)
        .get()
        .await
}

async fn stored_files() -> laravel::Result<Vec<String>> {
    let mut files: Vec<String> = storage::all_files("companies")?.try_collect().await?;
    files.sort_unstable();
    Ok(files)
}

async fn webp_size(path: &str) -> (u32, u32) {
    let bytes = storage::get(path).await.expect("the version is on the disk");
    let image = image::load_from_memory_with_format(&bytes, ImageFormat::WebP).expect("a WebP image");
    (image.width(), image.height())
}

/// A JPEG of random-looking pixels at full quality, which barely compresses: about 4 bytes a pixel.
fn noise_jpeg(width: u32, height: u32) -> Vec<u8> {
    let mut state: u32 = 2_463_534_242;
    let image = RgbImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let [r, g, b, _] = state.to_le_bytes();
        image::Rgb([r, g, b])
    });
    let mut bytes = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut bytes, 100)
        .encode_image(&image)
        .expect("a JPEG");
    bytes.into_inner()
}

/// A PDF padded past 12 MB: the right type, too big.
fn huge_pdf() -> Vec<u8> {
    let mut bytes = pdf();
    bytes.resize(12 << 20, b' ');
    bytes
}

/// A Windows program renamed to look like a photo.
fn renamed_exe() -> File {
    let mut bytes = b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00\xff\xff\x00\x00".to_vec();
    bytes.resize(4096, 0);
    File::from_data(bytes, "holiday.jpg")
}

// --- Refusals -----------------------------------------------------------------------------------

#[laravel::test]
async fn a_large_file_an_svg_a_gif_and_a_renamed_program_are_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    let refused = [
        (File::from_data(huge_pdf(), "manual.pdf"), "at most 10 MB"),
        (File::from_path("tests/fixtures/drawing.svg"), "JPEG, PNG, WebP or PDF"),
        (File::from_path("tests/fixtures/pixel.gif"), "JPEG, PNG, WebP or PDF"),
        (renamed_exe(), "JPEG, PNG, WebP or PDF"),
        (
            File::from_data("<html><script>alert(1)</script></html>", "page.pdf"),
            "JPEG, PNG, WebP or PDF",
        ),
    ];
    for (file, message) in refused {
        upload(&app, &p.ana, &p.bolt, "See the file.", vec![file])
            .await
            .assert_invalid_messages(&[("files.0", message)]);
    }

    assert_eq!(Note::query().count().await?, 0, "no note without its files");
    assert!(attachments_on(&p.bolt).await?.is_empty());
    assert!(stored_files().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn each_refused_file_is_named_by_its_place_and_the_good_ones_are_not_kept(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    upload(
        &app,
        &p.ana,
        &p.bolt,
        "Three files.",
        vec![
            photo("ok.jpg"),
            File::from_path("tests/fixtures/drawing.svg"),
            sheet("ok.pdf"),
        ],
    )
    .await
    .assert_invalid(&["files.1"]);

    assert!(attachments_on(&p.bolt).await?.is_empty());
    assert!(
        stored_files().await?.is_empty(),
        "nothing is written before every file passes"
    );

    Ok(())
}

#[laravel::test]
async fn eleven_files_are_refused_and_ten_are_accepted(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    let files = |count: usize| (0..count).map(|n| sheet(&format!("page-{n}.pdf"))).collect::<Vec<_>>();
    upload(&app, &p.ana, &p.bolt, "Eleven.", files(11))
        .await
        .assert_invalid(&["files"]);
    assert!(attachments_on(&p.bolt).await?.is_empty());

    upload(&app, &p.ana, &p.bolt, "Ten.", files(10)).await.assert_redirect();
    assert_eq!(attachments_on(&p.bolt).await?.len(), 10);

    Ok(())
}

#[laravel::test]
async fn an_image_over_10000_pixels_a_side_is_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    upload(
        &app,
        &p.ana,
        &p.bolt,
        "Strip.",
        vec![File::fake_image("strip.png", 10_001, 10)],
    )
    .await
    .assert_invalid_messages(&[("files.0", "at most 10,000 pixels")]);
    assert!(attachments_on(&p.bolt).await?.is_empty());

    Ok(())
}

/// The permission comes before any rule: a viewer learns nothing about which files would pass.
#[laravel::test]
async fn a_viewer_without_edit_gets_403_before_any_file_error(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    for files in [
        vec![File::from_path("tests/fixtures/drawing.svg")],
        vec![File::from_data(huge_pdf(), "manual.pdf")],
        vec![photo("shelf.jpg")],
        (0..11).map(|n| sheet(&format!("page-{n}.pdf"))).collect(),
    ] {
        upload(&app, &p.vic, &p.bolt, "", files).await.assert_forbidden();
    }
    // The browser form too.
    app.post(URL)
        .acting_as(&p.vic)
        .from(&page(&p.bolt))
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", p.bolt.id.to_string()),
        ])
        .attach("files[]", File::from_path("tests/fixtures/drawing.svg"))
        .await
        .assert_forbidden();
    assert!(attachments_on(&p.bolt).await?.is_empty());
    assert!(stored_files().await?.is_empty());

    // They still post text-only notes.
    app.post("/alpha/notes")
        .acting_as(&p.vic)
        .json(serde_json::json!({ "type": "product", "id": p.bolt.id, "body": "Looks short." }))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn an_unknown_record_is_not_found_and_a_missing_one_a_field_error(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    app.post(URL)
        .acting_as(&p.ana)
        .header("accept", "application/json")
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", "999999".to_owned()),
        ])
        .attach("files[]", photo("a.jpg"))
        .await
        .assert_not_found();
    app.post(URL)
        .acting_as(&p.ana)
        .header("accept", "application/json")
        .attach("files[]", photo("a.jpg"))
        .await
        .assert_invalid(&["record_type", "record_id"]);

    Ok(())
}

#[laravel::test]
async fn a_browser_upload_gets_its_errors_in_the_note_form(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    app.post(URL)
        .acting_as(&p.ana)
        .from(&page(&p.bolt))
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", p.bolt.id.to_string()),
        ])
        .attach("files[]", File::from_path("tests/fixtures/drawing.svg"))
        .await
        .assert_invalid_in("note", &["files.0"]);

    Ok(())
}

// --- Text and files -----------------------------------------------------------------------------

#[laravel::test]
async fn a_note_with_only_files_is_accepted_and_one_with_neither_is_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    upload(&app, &p.ana, &p.bolt, "  ", vec![])
        .await
        .assert_invalid(&["body"]);
    upload(&app, &p.ana, &p.bolt, "\u{200B}", vec![])
        .await
        .assert_invalid(&["body"]);
    assert_eq!(Note::query().count().await?, 0);

    upload(&app, &p.ana, &p.bolt, "", vec![sheet("invoice.pdf")])
        .await
        .assert_redirect();
    let note = Note::query().first_or_fail().await?;
    assert_eq!(note.body, "");
    assert_eq!(note.user_id, Some(p.ana.id));
    let attachments = attachments_on(&p.bolt).await?;
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0].note_id, Some(note.id));
    assert_eq!(attachments[0].company_id, p.alpha.id);
    assert_eq!(attachments[0].original_name, "invoice.pdf");
    assert_eq!(attachments[0].status, AttachmentStatus::Ready, "a PDF is ready at once");
    assert_eq!(attachments[0].uploaded_by, Some(p.ana.id));

    // A text-only post here still works for someone who may attach.
    upload(&app, &p.ana, &p.bolt, "Just text.", vec![])
        .await
        .assert_redirect();
    assert_eq!(Note::query().count().await?, 2);

    Ok(())
}

#[laravel::test]
async fn the_note_rules_still_apply_with_files(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let bo = member_in(&p.beta, "Bo Beta", "bo@uploads.test", &["inventory_user"]).await?;

    upload(&app, &p.ana, &p.bolt, "Bad \u{202E}text", vec![sheet("a.pdf")])
        .await
        .assert_invalid(&["body"]);
    upload(&app, &p.ana, &p.bolt, &"x".repeat(5_001), vec![sheet("a.pdf")])
        .await
        .assert_invalid(&["body"]);
    // A mention of someone outside Alpha, together with a bad file: both errors at once.
    app.post(URL)
        .acting_as(&p.ana)
        .header("accept", "application/json")
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", p.bolt.id.to_string()),
            ("body", "Look".to_owned()),
            ("mentions[]", bo.id.to_string()),
        ])
        .attach("files[]", File::from_path("tests/fixtures/pixel.gif"))
        .await
        .assert_invalid(&["mentions", "files.0"]);

    assert!(attachments_on(&p.bolt).await?.is_empty());
    assert!(stored_files().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn mentions_still_notify_and_a_note_without_text_quotes_its_files(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    for body in ["Shelf photo, @Vic Viewer.", ""] {
        app.post(URL)
            .acting_as(&p.ana)
            .header("accept", "application/json")
            .form([
                ("record_type", "product".to_owned()),
                ("record_id", p.bolt.id.to_string()),
                ("body", body.to_owned()),
                ("mentions[]", p.vic.id.to_string()),
            ])
            .attach("files[]", photo("shelf.jpg"))
            .attach("files[]", sheet("count.pdf"))
            .await
            .assert_redirect();
    }

    let notifications = notifications_of(&p.vic).await?;
    assert_eq!(notifications.len(), 2);
    assert_eq!(notifications[0].actor_id, Some(p.ana.id));
    assert_eq!(
        notifications[0].data.0.excerpt.as_deref(),
        Some("Shelf photo, @Vic Viewer.")
    );
    assert_eq!(
        notifications[1].data.0.excerpt.as_deref(),
        Some("Attached shelf.jpg, count.pdf")
    );
    assert!(notifications_of(&p.ana).await?.is_empty(), "never the author");

    Ok(())
}

#[laravel::test]
async fn the_name_is_cleaned_and_never_a_path(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let p = people().await?;

    upload(
        &app,
        &p.ana,
        &p.bolt,
        "",
        vec![File::from_data(pdf(), "../../etc/inv\u{202E}fdp.exe.pdf")],
    )
    .await
    .assert_redirect();
    let attachment = attachments_on(&p.bolt).await?.remove(0);
    assert_eq!(attachment.original_name, "invfdp.exe.pdf");
    assert_eq!(attachment.extension, "pdf");
    assert_eq!(
        stored_files().await?,
        [attachment.original_path()],
        "stored under its folder as original.pdf"
    );
    assert!(attachment.original_path().ends_with("/original.pdf"));
    disk.assert_exists(&attachment.original_path()).await;

    assert_eq!(clean_name(&"é".repeat(250), "jpg").chars().count(), 200);
    assert!(
        clean_name(&"é".repeat(250), "jpg").ends_with("é.jpg"),
        "the extension survives the cut"
    );
    assert_eq!(clean_name("\u{202E}\u{0000} ", "jpg"), "file.jpg");
    assert_eq!(clean_name("a\u{0007}b\tc.pdf", "pdf"), "abc.pdf");
    assert_eq!(clean_name("C:\\photos\\shelf.jpg", "jpg"), "shelf.jpg");
    // Invisible characters that could hide the real ending.
    assert_eq!(
        clean_name(
            "sc\u{200B}an\u{200C}\u{200D}\u{FEFF}\u{2028}\u{2029}\u{180E}.pdf",
            "pdf"
        ),
        "scan.pdf"
    );
    // One or two dots, or only dots, are no name.
    for name in [".", "..", "...", " . "] {
        assert_eq!(clean_name(name, "pdf"), "file.pdf", "{name:?}");
    }
    assert_eq!(clean_name(".pdf", "pdf"), "file.pdf");

    Ok(())
}

/// The download name ends in the extension read from the content: a PDF named `invoice.html`
/// downloads as `invoice.html.pdf`; `photo.jpeg` holding a JPEG and `scan.PDF` stay as they are.
#[laravel::test]
async fn the_name_ends_in_the_extension_of_its_content(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let p = people().await?;

    upload(
        &app,
        &p.ana,
        &p.bolt,
        "",
        vec![
            sheet("invoice.html"),
            photo("photo.jpeg"),
            sheet("scan.PDF"),
            photo("page.html"),
        ],
    )
    .await
    .assert_redirect();
    let names: Vec<String> = attachments_on(&p.bolt)
        .await?
        .into_iter()
        .map(|attachment| attachment.original_name)
        .collect();
    assert_eq!(names, ["invoice.html.pdf", "photo.jpeg", "scan.PDF", "page.html.jpg"]);

    let invoice = attachments_on(&p.bolt).await?.remove(0);
    app.get(format!("/alpha/attachments/{}/original", invoice.id))
        .acting_as(&p.ana)
        .await
        .assert_ok()
        .assert_download("invoice.html.pdf");

    Ok(())
}

/// Someone who may attach files to nothing in the company is refused before the body is read: a
/// 20 MB upload that doesn't even name a record gets 403, not the form's field errors, and
/// nothing is stored. A super admin outside every group passes the same check.
#[laravel::test]
async fn a_member_who_edits_nothing_is_refused_before_the_body_is_read(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let guest = create!(User::factory() { name: "Gus Guest", email: "gus@uploads.test" }).await?;
    join(&p.alpha, &guest).await?;
    let mut large = pdf();
    large.resize(20 << 20, b' ');

    app.post(URL)
        .acting_as(&guest)
        .header("accept", "application/json")
        .attach("files[]", File::from_data(large, "manual.pdf"))
        .await
        .assert_forbidden();
    assert!(stored_files().await?.is_empty());

    let root = create!(User::factory() { name: "Sam Super", email: "sam@uploads.test", is_super_admin: true }).await?;
    upload(&app, &root, &p.bolt, "", vec![sheet("count.pdf")])
        .await
        .assert_redirect();
    assert_eq!(attachments_on(&p.bolt).await?.len(), 1);

    Ok(())
}

// --- Metadata -----------------------------------------------------------------------------------

/// A little-endian EXIF block (TIFF) with the camera's make, a serial number, a GPS position and
/// this orientation.
fn camera_exif(orientation: u16) -> Vec<u8> {
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    let entry = |tag: u16, kind: u16, count: u32, value: u32| {
        let mut bytes = tag.to_le_bytes().to_vec();
        bytes.extend_from_slice(&kind.to_le_bytes());
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
        bytes
    };
    // IFD0 at 8: four entries (8 + 2 + 48 + 4 = 62), then its strings, then the GPS IFD at 84.
    tiff.extend_from_slice(&4u16.to_le_bytes());
    tiff.extend(entry(0x010f, 2, 10, 62));
    tiff.extend(entry(0x0112, 3, 1, u32::from(orientation)));
    tiff.extend(entry(0x8825, 4, 1, 84));
    tiff.extend(entry(0xa431, 2, 12, 72));
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(b"SECRETCAM\0");
    tiff.extend_from_slice(b"SERIAL-0042\0");
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend(entry(0x0001, 2, 2, u32::from_le_bytes(*b"N\0\0\0")));
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff
}

/// A JPEG segment: marker, length, contents.
fn segment(marker: u8, contents: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xff, marker];
    bytes.extend_from_slice(&((contents.len() + 2) as u16).to_be_bytes());
    bytes.extend_from_slice(contents);
    bytes
}

/// `jpeg(400, 300)` as a phone would send it: EXIF with GPS, a serial and orientation 6 (turn 90°),
/// XMP naming the place, and a comment, all before the picture.
fn phone_photo() -> Vec<u8> {
    let plain = jpeg(400, 300);
    let mut exif = b"Exif\0\0".to_vec();
    exif.extend(camera_exif(6));
    let mut bytes = plain[..2].to_vec();
    bytes.extend(segment(0xe1, &exif));
    bytes.extend(segment(
        0xe1,
        b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta><exif:GPSLatitude>14,35.5N</exif:GPSLatitude></x:xmpmeta>",
    ));
    bytes.extend(segment(0xfe, b"Taken at home"));
    bytes.extend_from_slice(&plain[2..]);
    bytes
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle)
}

/// A phone photo's EXIF (GPS, camera serial), XMP and comment are gone from the kept original;
/// only its orientation stays, in a new EXIF of its own, and the pixels, dimensions and preview
/// are unchanged.
#[laravel::test]
async fn a_photo_with_gps_exif_is_kept_without_its_metadata(app: Application) -> laravel::Result<()> {
    use image::metadata::Orientation;
    use img_parts::ImageEXIF;
    use img_parts::jpeg::Jpeg;

    let _disk = storage::fake("local")?;
    let p = people().await?;
    let sent = phone_photo();
    assert!(contains(&sent, b"SECRETCAM") && contains(&sent, b"GPSLatitude"));

    upload(
        &app,
        &p.ana,
        &p.bolt,
        "",
        vec![File::from_data(sent.clone(), "IMG_0042.JPG")],
    )
    .await
    .assert_redirect();
    let attachment = attachments_on(&p.bolt).await?.remove(0);
    assert_eq!(attachment.original_name, "IMG_0042.JPG");
    let kept = storage::get(&attachment.original_path()).await?;
    assert_eq!(attachment.size, kept.len() as i64, "the size is the stored one");
    for secret in [
        &b"SECRETCAM"[..],
        b"SERIAL-0042",
        b"GPSLatitude",
        b"Taken at home",
        b"http://ns.adobe.com",
    ] {
        assert!(!contains(&kept, secret), "{}", String::from_utf8_lossy(secret));
    }

    let exif = Jpeg::from_bytes(kept.clone())?
        .exif()
        .expect("the orientation's own EXIF");
    assert_eq!(exif.len(), 26, "one tag: the orientation");
    assert_eq!(Orientation::from_exif_chunk(&exif), Some(Orientation::Rotate90));

    let before = image::load_from_memory_with_format(&sent, ImageFormat::Jpeg).expect("the photo");
    let after = image::load_from_memory_with_format(&kept, ImageFormat::Jpeg).expect("the original");
    assert_eq!((after.width(), after.height()), (400, 300));
    assert_eq!(
        before.to_rgb8().into_raw(),
        after.to_rgb8().into_raw(),
        "the same pixels"
    );
    assert_eq!(
        webp_size(&attachment.webp_path(256)).await,
        (192, 256),
        "still turned upright"
    );

    let download = app
        .get(format!("/alpha/attachments/{}/original", attachment.id))
        .acting_as(&p.ana)
        .await;
    download.assert_ok().assert_download("IMG_0042.JPG");
    assert!(!download.text().contains("SECRETCAM"));

    Ok(())
}

/// A PNG's text and EXIF chunks and a WebP's EXIF and XMP chunks are dropped; a PDF is kept as
/// uploaded.
#[laravel::test]
async fn png_and_webp_metadata_is_dropped_and_a_pdf_kept_as_is(app: Application) -> laravel::Result<()> {
    use img_parts::png::{Png, PngChunk};
    use img_parts::riff::{RiffChunk, RiffContent};
    use img_parts::webp::WebP;
    use img_parts::{Bytes, ImageEXIF};

    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let p = people().await?;

    let picture = image::DynamicImage::ImageRgb8(RgbImage::from_fn(64, 48, |x, y| {
        image::Rgb([(x * 4) as u8, (y * 5) as u8, 70])
    }));
    let mut png_bytes = Cursor::new(Vec::new());
    picture.write_to(&mut png_bytes, ImageFormat::Png).expect("a PNG");
    let mut png = Png::from_bytes(png_bytes.into_inner().into())?;
    for (kind, text) in [
        (*b"tEXt", &b"Author\0SECRET-AUTHOR"[..]),
        (*b"iTXt", b"Location\0\0\0\0\0SECRET-PLACE"),
        (*b"zTXt", b"Comment\0\0x"),
    ] {
        png.chunks_mut()
            .insert(1, PngChunk::new(kind, Bytes::copy_from_slice(text)));
    }
    png.set_exif(Some(camera_exif(1).into()));
    let png_sent: Vec<u8> = png.encoder().bytes().into();

    let mut webp_bytes = Cursor::new(Vec::new());
    picture.write_to(&mut webp_bytes, ImageFormat::WebP).expect("a WebP");
    let mut webp = WebP::from_bytes(webp_bytes.into_inner().into())?;
    webp.set_exif(Some(camera_exif(1).into()));
    webp.chunks_mut().push(RiffChunk::new(
        *b"XMP ",
        RiffContent::Data(Bytes::from_static(b"<x:xmpmeta>SECRET-XMP</x:xmpmeta>")),
    ));
    let webp_sent: Vec<u8> = webp.encoder().bytes().into();

    upload(
        &app,
        &p.ana,
        &p.bolt,
        "",
        vec![
            File::from_data(png_sent, "drawing.png"),
            File::from_data(webp_sent, "shot.webp"),
            sheet("manual.pdf"),
        ],
    )
    .await
    .assert_redirect();
    let [png, webp, manual]: [Attachment; 3] = attachments_on(&p.bolt).await?.try_into().expect("three files");

    let png_kept = storage::get(&png.original_path()).await?;
    let kinds: Vec<[u8; 4]> = Png::from_bytes(png_kept.clone())?
        .chunks()
        .iter()
        .map(PngChunk::kind)
        .collect();
    for dropped in [*b"tEXt", *b"iTXt", *b"zTXt", *b"eXIf"] {
        assert!(!kinds.contains(&dropped), "{kinds:?}");
    }
    let webp_kept = storage::get(&webp.original_path()).await?;
    let ids: Vec<[u8; 4]> = WebP::from_bytes(webp_kept.clone())?
        .chunks()
        .iter()
        .map(RiffChunk::id)
        .collect();
    assert!(!ids.contains(b"EXIF") && !ids.contains(b"XMP "), "{ids:?}");
    for (kept, format) in [(&png_kept, ImageFormat::Png), (&webp_kept, ImageFormat::WebP)] {
        assert!(!contains(kept, b"SECRET"));
        let image = image::load_from_memory_with_format(kept, format).expect("still an image");
        assert_eq!((image.width(), image.height()), (64, 48));
    }
    assert_eq!(png_kept.len() as i64, png.size);
    assert_eq!(
        storage::get(&manual.original_path()).await?,
        pdf(),
        "a PDF is kept as uploaded"
    );

    Ok(())
}

/// A PNG whose header says 800×600 followed by pixel data that isn't valid: it passes the upload
/// checks (the size reads from the header), then its job fails under the `sync` queue. The upload
/// still goes through, and the image shows as failed.
#[laravel::test]
async fn an_image_whose_job_fails_at_once_is_marked_failed_and_the_note_kept(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let p = people().await?;
    let chunk = |kind: &[u8; 4], data: &[u8]| {
        let mut checked = kind.to_vec();
        checked.extend_from_slice(data);
        let mut crc = 0xffff_ffffu32;
        for byte in &checked {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        let mut bytes = (data.len() as u32).to_be_bytes().to_vec();
        bytes.extend(checked);
        bytes.extend_from_slice(&(!crc).to_be_bytes());
        bytes
    };
    let mut header = 800u32.to_be_bytes().to_vec();
    header.extend_from_slice(&600u32.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut broken = b"\x89PNG\r\n\x1a\n".to_vec();
    broken.extend(chunk(b"IHDR", &header));
    broken.extend(chunk(b"IDAT", &[0x55; 200]));
    broken.extend(chunk(b"IEND", &[]));

    upload(
        &app,
        &p.ana,
        &p.bolt,
        "Cut off.",
        vec![File::from_data(broken, "broken.png")],
    )
    .await
    .assert_redirect();
    let attachment = attachments_on(&p.bolt).await?.remove(0);
    assert_eq!(attachment.status, AttachmentStatus::Failed);
    let note = Note::find_or_fail(attachment.note_id.expect("its note")).await?;
    assert_eq!(note.body, "Cut off.");
    disk.assert_exists(&attachment.original_path()).await;

    Ok(())
}

// --- Images -------------------------------------------------------------------------------------

#[laravel::test]
async fn a_4000_pixel_photo_gets_256_and_1600_pixel_webp_and_keeps_its_original(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let bytes = jpeg(4000, 3000);

    upload(
        &app,
        &p.ana,
        &p.bolt,
        "Big photo.",
        vec![File::from_data(bytes.clone(), "big.jpg")],
    )
    .await
    .assert_redirect();

    let attachment = attachments_on(&p.bolt).await?.remove(0);
    assert_eq!(attachment.status, AttachmentStatus::Ready, "the job ran after commit");
    assert_eq!(
        (attachment.content_type.as_str(), attachment.extension.as_str()),
        ("image/jpeg", "jpg")
    );
    assert_eq!(attachment.size, bytes.len() as i64);
    assert_eq!(webp_size(&attachment.webp_path(256)).await, (256, 192));
    assert_eq!(webp_size(&attachment.webp_path(1600)).await, (1600, 1200));
    assert_eq!(
        storage::get(&attachment.original_path()).await?,
        bytes,
        "the same image without metadata: this one had none beyond JFIF"
    );

    Ok(())
}

#[laravel::test]
async fn an_8_to_10_megabyte_jpeg_is_processed(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let bytes = noise_jpeg(1500, 1500);
    assert!(
        (8_000_000..=10 << 20).contains(&bytes.len()),
        "an 8–10 MB JPEG, got {} bytes",
        bytes.len()
    );

    app.post(URL)
        .acting_as(&p.ana)
        .header("accept", "application/json")
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", p.bolt.id.to_string()),
        ])
        .attach("files[]", File::from_data(bytes, "heavy.jpg"))
        .await
        .assert_redirect();

    let attachment = attachments_on(&p.bolt).await?.remove(0);
    assert_eq!(attachment.status, AttachmentStatus::Ready);
    assert_eq!(webp_size(&attachment.webp_path(1600)).await, (1500, 1500));

    Ok(())
}

#[laravel::test]
async fn an_image_waits_for_its_job_and_the_job_is_safe_to_run_again(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let queue = queue::fake();
    let p = people().await?;

    upload(
        &app,
        &p.ana,
        &p.bolt,
        "",
        vec![photo("a.jpg"), sheet("b.pdf"), photo("c.jpg")],
    )
    .await
    .assert_redirect();
    queue.assert_pushed_times::<OptimizeAttachmentImage>(2);
    let attachments = attachments_on(&p.bolt).await?;
    let statuses: Vec<AttachmentStatus> = attachments.iter().map(|a| a.status).collect();
    assert_eq!(
        statuses,
        [
            AttachmentStatus::Processing,
            AttachmentStatus::Ready,
            AttachmentStatus::Processing
        ]
    );

    let job = || OptimizeAttachmentImage {
        attachment_id: attachments[0].id,
    };
    app.job(job()).await.assert_succeeded();
    app.job(job()).await.assert_succeeded();
    let first = Attachment::find_or_fail(attachments[0].id).await?;
    assert_eq!(first.status, AttachmentStatus::Ready);
    // A ready image stays ready if a stale `failed` arrives.
    job().mark_failed().await?;
    assert_eq!(
        Attachment::find_or_fail(first.id).await?.status,
        AttachmentStatus::Ready
    );

    // A PDF is never touched.
    app.job(OptimizeAttachmentImage {
        attachment_id: attachments[1].id,
    })
    .await
    .assert_succeeded();
    let files = stored_files().await?;
    assert!(
        !files
            .iter()
            .any(|path| path.starts_with(&attachments[1].folder_path()) && path.ends_with(".webp"))
    );

    Ok(())
}

#[laravel::test]
async fn a_job_out_of_tries_marks_it_failed_and_keeps_the_original(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let _queue = queue::fake();
    let p = people().await?;

    upload(&app, &p.ana, &p.bolt, "", vec![photo("a.jpg")])
        .await
        .assert_redirect();
    let attachment = attachments_on(&p.bolt).await?.remove(0);
    // An original the decoder can't read: each try fails.
    storage::put(&attachment.original_path(), b"\xff\xd8\xff broken".to_vec()).await?;
    let job = || OptimizeAttachmentImage {
        attachment_id: attachment.id,
    };
    app.job(job()).await.assert_failed();
    assert_eq!(
        Attachment::find_or_fail(attachment.id).await?.status,
        AttachmentStatus::Processing
    );

    // What the `failed` hook runs once the tries are used up.
    job().mark_failed().await?;
    assert_eq!(
        Attachment::find_or_fail(attachment.id).await?.status,
        AttachmentStatus::Failed
    );
    disk.assert_exists(&attachment.original_path()).await;
    disk.assert_missing(&attachment.webp_path(256)).await;

    let notes = page_notes(&app, &p.ana, page(&p.bolt)).await;
    assert_eq!(notes[0]["attachments"][0]["status"], "failed");

    Ok(())
}

#[laravel::test]
async fn a_job_on_a_removed_or_deleted_attachment_writes_nothing(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let p = people().await?;

    upload(&app, &p.ana, &p.bolt, "", vec![photo("a.jpg"), photo("b.jpg")])
        .await
        .assert_redirect();
    let mut attachments = attachments_on(&p.bolt).await?;
    let now = laravel::now().timestamp();
    let mut deleted = attachments.remove(1);
    let mut removed = attachments.remove(0);
    update!(removed {
        removed_by: Some(p.ana.id),
        removed_at: Some(now),
    })
    .await?;
    // Delete for good wiped the folder.
    storage::delete_directory(&deleted.folder_path()).await?;
    update!(deleted {
        removed_by: Some(p.ana.id),
        removed_at: Some(now),
        deleted_by: Some(p.ana.id),
        deleted_at: Some(now),
    })
    .await?;

    for attachment in [&removed, &deleted] {
        app.job(OptimizeAttachmentImage {
            attachment_id: attachment.id,
        })
        .await
        .assert_succeeded();
    }

    assert_eq!(
        stored_files().await?,
        [removed.original_path()],
        "no versions written, the deleted folder stays empty"
    );
    assert_eq!(
        Attachment::find_or_fail(removed.id).await?.status,
        AttachmentStatus::Processing
    );

    Ok(())
}

// --- The notes prop -----------------------------------------------------------------------------

#[laravel::test]
async fn the_notes_prop_lists_attachments_without_paths_or_file_urls(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    upload(&app, &p.ana, &p.bolt, "", vec![photo("shelf.jpg"), sheet("count.pdf")])
        .await
        .assert_redirect();
    upload(&app, &p.ana, &p.bolt, "No files.", vec![])
        .await
        .assert_redirect();
    let attachments = attachments_on(&p.bolt).await?;

    let notes = page_notes(&app, &p.vic, page(&p.bolt)).await;
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0]["attachments"], Value::Array(vec![]), "always a list");
    let listed = notes[1]["attachments"].as_array().expect("a list");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["id"], attachments[0].id);
    assert_eq!(listed[0]["name"], "shelf.jpg");
    assert_eq!(listed[0]["kind"], "image");
    assert_eq!(listed[0]["status"], "ready");
    assert_eq!(listed[0]["removed"], Value::Null);
    assert_eq!(listed[0]["deleted"], false);
    assert_eq!(listed[1]["kind"], "pdf");
    let mut keys: Vec<&str> = listed[0].as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["deleted", "id", "kind", "name", "removed", "size", "status"]);

    let text = serde_json::to_string(&notes).unwrap();
    for attachment in &attachments {
        assert!(!text.contains(&attachment.folder.to_string()), "no folder");
    }
    for leak in ["companies/", "original", ".webp", "/attachments/"] {
        assert!(!text.contains(leak), "the prop holds {leak:?}: {text}");
    }

    Ok(())
}

#[laravel::test]
async fn a_removed_attachment_shows_who_removed_it(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    upload(&app, &p.ana, &p.bolt, "", vec![sheet("count.pdf")])
        .await
        .assert_redirect();
    let mut attachment = attachments_on(&p.bolt).await?.remove(0);
    update!(attachment {
        removed_by: Some(p.ana.id),
        removed_at: Some(laravel::now().timestamp()),
    })
    .await?;

    let entries = attachments::for_notes(p.alpha.id, &[attachment.note_id.unwrap()]).await?;
    let entry = &entries[&attachment.note_id.unwrap()][0];
    assert_eq!(
        entry.removed.as_ref().and_then(|r| r.by_name.as_deref()),
        Some("Ana Reyes")
    );
    assert!(!entry.deleted);

    Ok(())
}

#[laravel::test]
async fn alphas_files_never_show_in_betas_notes_on_a_shared_product(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let ben = manager_of(&p.beta, "Ben Cruz", "ben@uploads.test").await?;

    upload(&app, &p.ana, &p.bolt, "Alpha's photo.", vec![photo("alpha.jpg")])
        .await
        .assert_redirect();
    let alpha_note = Note::query().first_or_fail().await?;
    // Beta posts its own file on the same shared product.
    app.post("/beta/attachments")
        .acting_as(&ben)
        .header("accept", "application/json")
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", p.bolt.id.to_string()),
            ("body", "Beta's sheet.".to_owned()),
        ])
        .attach("files[]", sheet("beta.pdf"))
        .await
        .assert_redirect();

    let beta_notes = page_notes(&app, &ben, format!("/beta/products/{}", p.bolt.id)).await;
    assert_eq!(beta_notes.len(), 1);
    assert_eq!(beta_notes[0]["attachments"][0]["name"], "beta.pdf");
    let alpha_notes = page_notes(&app, &p.ana, page(&p.bolt)).await;
    assert_eq!(alpha_notes.len(), 1);
    assert_eq!(alpha_notes[0]["attachments"][0]["name"], "alpha.jpg");

    // Asking for Alpha's note in Beta finds nothing.
    assert!(attachments::for_notes(p.beta.id, &[alpha_note.id]).await?.is_empty());
    let beta_file = Attachment::query()
        .filter(Attachment::company_id.eq(p.beta.id))
        .first_or_fail()
        .await?;
    assert!(
        beta_file
            .original_path()
            .starts_with(&format!("companies/{}/", p.beta.id))
    );

    // An Alpha-only editor can't post through Beta.
    app.post("/beta/attachments")
        .acting_as(&p.ana)
        .header("accept", "application/json")
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", p.bolt.id.to_string()),
        ])
        .attach("files[]", sheet("x.pdf"))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn the_eleventh_upload_in_a_minute_gets_429(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    app.freeze_time();
    for n in 0..10 {
        upload(&app, &p.ana, &p.bolt, &format!("Upload {n}"), vec![sheet("a.pdf")])
            .await
            .assert_redirect();
    }
    upload(&app, &p.ana, &p.bolt, "One too many", vec![sheet("a.pdf")])
        .await
        .assert_status(429);
    assert_eq!(attachments_on(&p.bolt).await?.len(), 10);

    Ok(())
}

#[laravel::test]
async fn the_dev_seeder_adds_a_photo_and_a_pdf_on_alphas_products(app: Application) -> laravel::Result<()> {
    use app::models::AttachmentKind;

    let disk = storage::fake("local")?;
    app.seed(app::seeders::database).await;

    let attachments = Attachment::query().order_by(Attachment::id).get().await?;
    let kinds: Vec<(AttachmentKind, AttachmentStatus)> = attachments.iter().map(|a| (a.kind, a.status)).collect();
    assert_eq!(
        kinds,
        [
            (AttachmentKind::Image, AttachmentStatus::Ready),
            (AttachmentKind::Pdf, AttachmentStatus::Ready)
        ]
    );
    let alpha = Company::query()
        .filter(Company::code.eq("alpha"))
        .first_or_fail()
        .await?;
    for attachment in &attachments {
        assert_eq!(attachment.company_id, alpha.id);
        assert!(attachment.note_id.is_some(), "posted with a note");
        disk.assert_exists(&attachment.original_path()).await;
    }
    assert_eq!(webp_size(&attachments[0].webp_path(256)).await, (256, 192));
    assert!(
        storage::get(&attachments[1].original_path())
            .await?
            .starts_with(b"%PDF-")
    );

    Ok(())
}

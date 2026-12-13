//! Sprint 16 slice 2, tester's edges: hostile files (polyglots, disguised types, empty files,
//! header-only decompression bombs, the 10 MiB boundary), hostile names, records named across
//! companies and states, wrong types in the form, and mentions of people who can't see the record.

use crate::support::{
    customer, jpeg, manager_of, member_in, notifications_of, override_access, page_notes, pdf, po_line, product,
    purchase_order, set_po_state, supplier, two_companies,
};
use app::access::Permission;
use app::models::{Attachment, AttachmentKind, AttachmentStatus, Company, Note, PoState, Product, User};
use laravel::http::client::Attachment as File;
use laravel::model::update;
use laravel::queue;
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::json;

const URL: &str = "/alpha/attachments";

struct People {
    alpha: Company,
    beta: Company,
    ana: User,
    bolt: Product,
}

/// Ana edits products in Alpha; "Hex bolt M8" is owned by Alpha.
async fn people() -> laravel::Result<People> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@edges.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    Ok(People {
        alpha: s.alpha,
        beta: s.beta,
        ana,
        bolt,
    })
}

/// A JSON-answered upload naming the record by type and id.
async fn upload_to(
    app: &Application,
    user: &User,
    code: &str,
    record_type: &str,
    record_id: &str,
    body: &str,
    files: Vec<File>,
) -> TestResponse {
    let mut request = app
        .post(format!("/{code}/attachments"))
        .acting_as(user)
        .header("accept", "application/json")
        .form([
            ("record_type", record_type.to_owned()),
            ("record_id", record_id.to_owned()),
            ("body", body.to_owned()),
        ]);
    for file in files {
        request = request.attach("files[]", file);
    }
    request.await
}

async fn upload(app: &Application, user: &User, product: &Product, files: Vec<File>) -> TestResponse {
    upload_to(app, user, "alpha", "product", &product.id.to_string(), "", files).await
}

async fn attachments_all() -> laravel::Result<Vec<Attachment>> {
    Attachment::query().order_by(Attachment::id).get().await
}

async fn stored_files() -> laravel::Result<Vec<String>> {
    let mut files: Vec<String> = storage::all_files("companies")?.try_collect().await?;
    files.sort_unstable();
    Ok(files)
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

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
    out
}

/// A tiny PNG whose header claims `width` × `height` pixels with no image data: what a
/// decompression bomb looks like to a header check.
fn png_claiming(width: u32, height: u32) -> Vec<u8> {
    let mut ihdr = width.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]); // 8-bit grey, no interlace
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(chunk(b"IHDR", &ihdr));
    // An empty zlib stream: the reader stops at the first IDAT once it knows the size.
    png.extend(chunk(b"IDAT", &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]));
    png.extend(chunk(b"IEND", &[]));
    png
}

fn sheet(name: &str) -> File {
    File::from_data(pdf(), name)
}

// --- Hostile files ------------------------------------------------------------------------------

/// A JPEG with an HTML page after its end marker is still a JPEG by content: it is stored as
/// `original.jpg` with `image/jpeg`, and downloads as an attachment with `nosniff`.
#[laravel::test]
async fn a_polyglot_jpeg_with_trailing_html_is_kept_and_served_as_a_jpeg(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let _queue = queue::fake();
    let p = people().await?;
    let mut bytes = jpeg(40, 30);
    bytes.extend_from_slice(b"<html><body><script>alert(document.cookie)</script></body></html>");

    upload(&app, &p.ana, &p.bolt, vec![File::from_data(bytes.clone(), "photo.jpg")])
        .await
        .assert_redirect();
    let attachment = attachments_all().await?.remove(0);
    assert_eq!(attachment.kind, AttachmentKind::Image);
    assert_eq!(
        (attachment.content_type.as_str(), attachment.extension.as_str()),
        ("image/jpeg", "jpg")
    );
    assert!(attachment.original_path().ends_with("/original.jpg"));
    disk.assert_exists(&attachment.original_path()).await;
    assert_eq!(
        storage::get(&attachment.original_path()).await?,
        jpeg(40, 30),
        "stored without what follows its end marker"
    );

    let response = app
        .get(format!("/alpha/attachments/{}/original", attachment.id))
        .acting_as(&p.ana)
        .await;
    response
        .assert_ok()
        .assert_header("content-type", "image/jpeg")
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("cache-control", "private, no-store");
    let disposition = response.header("content-disposition").unwrap_or_default().to_owned();
    assert!(disposition.starts_with("attachment;"), "{disposition}");
    Ok(())
}

/// The type comes from the content, never the name: an SVG named `.png`, a GIF named `.jpg`, HTML
/// named `.pdf` or `.png`, an empty file, and text are all refused, each at its own index.
#[laravel::test]
async fn disguised_and_empty_files_are_refused_by_content(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let svg = std::fs::read("tests/fixtures/drawing.svg")?;
    let gif = std::fs::read("tests/fixtures/pixel.gif")?;

    let files = vec![
        File::from_data(svg, "logo.png"),
        File::from_data(gif, "photo.jpg"),
        File::from_data("<!doctype html><script>alert(1)</script>", "scan.png"),
        File::from_data(Vec::<u8>::new(), "empty.pdf"),
        File::from_data("just some words", "notes.pdf"),
        // An SVG with a PNG signature in a comment is still text.
        File::from_data(
            "<svg xmlns='http://www.w3.org/2000/svg'><!-- \u{89}PNG --></svg>",
            "x.png",
        ),
    ];
    let count = files.len();
    let response = upload(&app, &p.ana, &p.bolt, files).await;
    let keys: Vec<String> = (0..count).map(|i| format!("files.{i}")).collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    response.assert_invalid(&keys);
    for key in &keys {
        response.assert_invalid_messages(&[(*key, "JPEG, PNG, WebP or PDF")]);
    }

    assert_eq!(Note::query().count().await?, 0);
    assert!(attachments_all().await?.is_empty());
    assert!(stored_files().await?.is_empty());
    Ok(())
}

/// A tiny PNG whose header claims a huge image is refused by its header, before anything decodes
/// it; exactly 40 MP (10,000 × 4,000) passes the checks, one row more doesn't.
#[laravel::test]
async fn a_decompression_bomb_is_refused_by_its_header(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let queue = queue::fake();
    let p = people().await?;

    let bomb = png_claiming(60_000, 60_000);
    assert!(bomb.len() < 100, "a few dozen bytes");
    let mut messages = Vec::new();
    for (width, height) in [(60_000, 60_000), (10_000, 10_001), (9_000, 9_000), (10_000, 4_001)] {
        let response = upload(
            &app,
            &p.ana,
            &p.bolt,
            vec![File::from_data(png_claiming(width, height), "bomb.png")],
        )
        .await;
        response.assert_invalid(&["files.0"]);
        let body: serde_json::Value = response.json();
        messages.push(body["errors"]["files.0"][0].as_str().unwrap_or_default().to_owned());
    }
    // Refused either by the size checks or, past the PNG reader's own memory limit, as unreadable.
    for message in &messages {
        assert!(
            message.contains("10,000 pixels") || message.contains("40 megapixels") || message.contains("can't be read"),
            "{messages:?}"
        );
    }
    assert!(messages[1].contains("10,000 pixels"), "{messages:?}");
    assert!(messages[3].contains("40 megapixels"), "{messages:?}");
    assert!(attachments_all().await?.is_empty());

    upload(
        &app,
        &p.ana,
        &p.bolt,
        vec![File::from_data(png_claiming(10_000, 4_000), "edge.png")],
    )
    .await
    .assert_redirect();
    let attachment = attachments_all().await?.remove(0);
    assert_eq!(attachment.status, AttachmentStatus::Processing);
    queue.assert_pushed_times::<app::jobs::OptimizeAttachmentImage>(1);
    Ok(())
}

/// The limit is 10 MiB: a file of exactly 10,485,760 bytes is accepted and one byte more refused.
#[laravel::test]
async fn exactly_10_mib_is_accepted_and_one_byte_more_is_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let padded = |len: usize| {
        let mut bytes = pdf();
        bytes.resize(len, b' ');
        bytes
    };

    upload(
        &app,
        &p.ana,
        &p.bolt,
        vec![File::from_data(padded((10 << 20) + 1), "over.pdf")],
    )
    .await
    .assert_invalid_messages(&[("files.0", "at most 10 MB")]);
    assert!(stored_files().await?.is_empty());

    upload(
        &app,
        &p.ana,
        &p.bolt,
        vec![File::from_data(padded(10 << 20), "edge.pdf")],
    )
    .await
    .assert_redirect();
    let attachment = attachments_all().await?.remove(0);
    assert_eq!(attachment.size, 10 << 20);
    assert_eq!(
        storage::get_with_limit(&attachment.original_path(), 11 << 20)
            .await?
            .len(),
        10 << 20
    );
    Ok(())
}

/// Ten files are fine and an eleventh fails the whole note: a count error, not a file error, and
/// nothing is stored even though every file is good.
#[laravel::test]
async fn eleven_good_files_store_nothing_and_ten_store_ten_folders(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let files = |count: usize| (0..count).map(|_| sheet("same.pdf")).collect::<Vec<_>>();

    let response = upload(&app, &p.ana, &p.bolt, files(11)).await;
    response.assert_invalid(&["files"]);
    assert!(stored_files().await?.is_empty());

    upload(&app, &p.ana, &p.bolt, files(10)).await.assert_redirect();
    let attachments = attachments_all().await?;
    assert_eq!(attachments.len(), 10);
    let mut folders: Vec<String> = attachments.iter().map(|a| a.folder.to_string()).collect();
    folders.sort_unstable();
    folders.dedup();
    assert_eq!(folders.len(), 10, "duplicate names never share a folder");
    assert!(attachments.iter().all(|a| a.original_name == "same.pdf"));
    assert_eq!(stored_files().await?.len(), 10);
    Ok(())
}

// --- Hostile names ------------------------------------------------------------------------------

#[laravel::test]
async fn hostile_names_are_cleaned_and_never_reach_the_disk(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let emoji = "📦".repeat(300);

    let cases: Vec<(String, String)> = vec![
        ("../../etc/passwd".into(), "passwd.pdf".into()),
        ("..\\..\\windows\\system32\\evil.pdf".into(), "evil.pdf".into()),
        ("re\u{202E}fdp.exe".into(), "refdp.exe.pdf".into()),
        ("\u{2066}scan\u{2069}\u{200F}.pdf".into(), "scan.pdf".into()),
        (format!("{emoji}.pdf"), format!("{}.pdf", "📦".repeat(196))),
        ("\u{200B}".into(), "file.pdf".into()),
        ("dir/".into(), "file.pdf".into()),
    ];
    for (name, _) in &cases {
        upload(&app, &p.ana, &p.bolt, vec![sheet(name)]).await.assert_redirect();
    }

    let attachments = attachments_all().await?;
    let names: Vec<&str> = attachments.iter().map(|a| a.original_name.as_str()).collect();
    let expected: Vec<&str> = cases.iter().map(|(_, kept)| kept.as_str()).collect();
    assert_eq!(names, expected);
    assert!(attachments.iter().all(|a| a.original_name.chars().count() <= 200));

    // A NUL can't travel in a multipart header; the cleaner drops it all the same.
    assert_eq!(app::attachments::clean_name("in\u{0}voice.pdf", "pdf"), "invoice.pdf");
    assert_eq!(app::attachments::clean_name("\u{0}", "pdf"), "file.pdf");

    let files = stored_files().await?;
    assert_eq!(files.len(), cases.len());
    for (file, attachment) in files.iter().zip({
        let mut sorted = attachments.clone();
        sorted.sort_by_key(|a| a.original_path());
        sorted
    }) {
        assert_eq!(file, &attachment.original_path());
        assert!(file.starts_with(&format!("companies/{}/attachments/", p.alpha.id)));
        assert!(file.ends_with("/original.pdf"), "{file}");
    }
    Ok(())
}

/// A name of one or two dots is no file name: it should fall back to `file.pdf` rather than become
/// the download name.
#[laravel::test]
async fn a_dot_name_falls_back_to_a_plain_file_name(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    for name in ["..", "."] {
        upload(&app, &p.ana, &p.bolt, vec![sheet(name)]).await.assert_redirect();
    }
    let names: Vec<String> = attachments_all().await?.into_iter().map(|a| a.original_name).collect();
    assert_eq!(names, ["file.pdf", "file.pdf"]);
    Ok(())
}

// --- Records named in the form ------------------------------------------------------------------

#[laravel::test]
async fn another_companys_record_or_an_unknown_type_is_404_and_stores_nothing(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let ben = manager_of(&p.beta, "Ben Cruz", "ben@edges.test").await?;
    put_in_groups_purchase(&p.beta, &ben).await?;
    let acme = supplier(&p.beta, "Acme Supply").await?;
    let beta_po = purchase_order(&p.beta, &acme, &ben, vec![po_line(&p.bolt, "1", "2")]).await?;
    put_in_groups_purchase(&p.alpha, &p.ana).await?;

    let id = beta_po.id.to_string();
    upload_to(&app, &p.ana, "alpha", "purchase_order", &id, "", vec![sheet("a.pdf")])
        .await
        .assert_not_found();
    for record_type in ["attachment", "user", "stock_move", "company", "Product", "products", ""] {
        let status = upload_to(
            &app,
            &p.ana,
            "alpha",
            record_type,
            &p.bolt.id.to_string(),
            "",
            vec![sheet("a.pdf")],
        )
        .await
        .status()
        .as_u16();
        assert!(matches!(status, 404 | 422), "{record_type:?} gave {status}");
    }
    // Through Beta's URL Ana isn't a member.
    let status = upload_to(&app, &p.ana, "beta", "purchase_order", &id, "", vec![sheet("a.pdf")])
        .await
        .status()
        .as_u16();
    assert!(matches!(status, 403 | 404), "{status}");

    assert!(attachments_all().await?.is_empty());
    assert!(stored_files().await?.is_empty());
    Ok(())
}

async fn put_in_groups_purchase(company: &Company, user: &User) -> laravel::Result<()> {
    crate::support::put_in_groups(company, user, &["purchase_manager"]).await
}

/// Ids that aren't ids get a field error or 404, never a 500.
#[laravel::test]
async fn record_ids_of_the_wrong_type_are_refused_cleanly(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;

    for id in ["abc", "1.5", "-1", "0", "99999999999999999999", "", " ", "1e3", "0x10"] {
        let status = upload_to(&app, &p.ana, "alpha", "product", id, "", vec![sheet("a.pdf")])
            .await
            .status()
            .as_u16();
        assert!(matches!(status, 404 | 422), "{id:?} gave {status}");
    }
    // The upload throttle allows 10 a minute per user: the last two go as another editor.
    let eve = manager_of(&p.alpha, "Eve Editor", "eve@edges.test").await?;
    // A JSON body with files as text.
    let status = app
        .post(URL)
        .acting_as(&eve)
        .json(json!({ "record_type": "product", "record_id": p.bolt.id, "files": ["a.pdf"] }))
        .await
        .status()
        .as_u16();
    assert!(matches!(status, 415 | 422), "{status}");
    // Mentions that aren't ids.
    let status = app
        .post(URL)
        .acting_as(&eve)
        .header("accept", "application/json")
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", p.bolt.id.to_string()),
            ("mentions[]", "ana".to_owned()),
        ])
        .attach("files[]", sheet("a.pdf"))
        .await
        .status()
        .as_u16();
    assert_eq!(status, 422);

    assert!(attachments_all().await?.is_empty());
    assert!(stored_files().await?.is_empty());
    Ok(())
}

/// A PO takes files in every state from someone with `purchase-orders:edit`; contacts and an
/// archived product take them too.
#[laravel::test]
async fn a_po_in_each_state_a_contact_and_an_archived_product_take_files(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let buyer = member_in(
        &p.alpha,
        "Bea Buyer",
        "bea@edges.test",
        &["purchase_manager", "sales_manager", "inventory_manager"],
    )
    .await?;
    let acme = supplier(&p.alpha, "Acme Supply").await?;
    let northwind = customer(&p.alpha, "Northwind Retail").await?;

    for state in PoState::ALL {
        let order = purchase_order(&p.alpha, &acme, &buyer, vec![po_line(&p.bolt, "1", "2")]).await?;
        let order = set_po_state(&order, state).await?;
        upload_to(
            &app,
            &buyer,
            "alpha",
            "purchase_order",
            &order.id.to_string(),
            "",
            vec![sheet("po.pdf")],
        )
        .await
        .assert_redirect();
    }
    for contact in [&acme, &northwind] {
        upload_to(
            &app,
            &buyer,
            "alpha",
            "partner",
            &contact.id.to_string(),
            "",
            vec![sheet("c.pdf")],
        )
        .await
        .assert_redirect();
    }

    let mut bolt = p.bolt.clone();
    app::audit::transaction(async || {
        update!(bolt { active: false }).await?;
        Ok(())
    })
    .await?;
    upload(&app, &buyer, &p.bolt, vec![sheet("archived.pdf")])
        .await
        .assert_redirect();

    assert_eq!(attachments_all().await?.len(), PoState::ALL.len() + 3);

    // The PO page's notes carry their attachments too.
    let order = app::models::PurchaseOrder::query()
        .filter(app::models::PurchaseOrder::company_id.eq(p.alpha.id))
        .order_by(app::models::PurchaseOrder::id)
        .first_or_fail()
        .await?;
    let notes = page_notes(&app, &buyer, format!("/alpha/purchase-orders/{}", order.id)).await;
    assert_eq!(notes[0]["attachments"][0]["name"], "po.pdf");
    let notes = page_notes(&app, &buyer, format!("/alpha/contacts/{}", northwind.id)).await;
    assert_eq!(notes[0]["attachments"][0]["name"], "c.pdf");
    Ok(())
}

/// Someone who views POs but can't edit them is refused files on a PO (403), even a cancelled one.
#[laravel::test]
async fn a_po_viewer_without_edit_gets_403(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let viewer = member_in(&p.alpha, "Pia Viewer", "pia@edges.test", &[]).await?;
    override_access(&p.alpha, &viewer, &[(Permission::PurchaseOrdersView, true)]).await?;
    let acme = supplier(&p.alpha, "Acme Supply").await?;
    let order = purchase_order(&p.alpha, &acme, &p.ana, vec![po_line(&p.bolt, "1", "2")]).await?;

    upload_to(
        &app,
        &viewer,
        "alpha",
        "purchase_order",
        &order.id.to_string(),
        "",
        vec![sheet("po.pdf")],
    )
    .await
    .assert_forbidden();
    assert!(attachments_all().await?.is_empty());
    Ok(())
}

// --- Mentions -----------------------------------------------------------------------------------

/// A mention of someone who can't see the record refuses the whole note: no files kept, no
/// notification. A viewer who can't edit may be mentioned.
#[laravel::test]
async fn a_mention_of_someone_who_cant_view_the_record_refuses_the_note_and_its_files(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let blind = member_in(&p.alpha, "Bo Blind", "bo@edges.test", &[]).await?;
    let viewer = member_in(&p.alpha, "Vi Viewer", "vi@edges.test", &["inventory_user"]).await?;

    let post = |mention: i64| {
        app.post(URL)
            .acting_as(&p.ana)
            .header("accept", "application/json")
            .form([
                ("record_type", "product".to_owned()),
                ("record_id", p.bolt.id.to_string()),
                ("body", String::new()),
                ("mentions[]", mention.to_string()),
            ])
            .attach("files[]", File::from_data(jpeg(40, 30), "shelf.jpg"))
    };
    post(blind.id).await.assert_invalid(&["mentions"]);
    assert!(attachments_all().await?.is_empty());
    assert!(stored_files().await?.is_empty());
    assert!(notifications_of(&blind).await?.is_empty());

    post(viewer.id).await.assert_redirect();
    let sent = notifications_of(&viewer).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].data.0.excerpt.as_deref(), Some("Attached shelf.jpg"));
    Ok(())
}

/// The notification quoting file names is redacted once the reader loses the record's view
/// permission: the names don't show on See all.
#[laravel::test]
async fn a_files_only_notification_hides_the_names_from_someone_who_lost_view(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    let viewer = member_in(&p.alpha, "Vi Viewer", "vi@edges.test", &["inventory_user"]).await?;

    app.post(URL)
        .acting_as(&p.ana)
        .header("accept", "application/json")
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", p.bolt.id.to_string()),
            ("mentions[]", viewer.id.to_string()),
        ])
        .attach("files[]", sheet("secret-count.pdf"))
        .await
        .assert_redirect();
    override_access(&p.alpha, &viewer, &[(Permission::ProductsView, false)]).await?;

    let response = app.get("/alpha/notifications").acting_as(&viewer).await;
    let page = response.assert_ok().assert_inertia();
    let text = serde_json::to_string(&page.prop("notifications")).unwrap();
    assert!(!text.contains("secret-count"), "{text}");
    assert!(!text.contains("Hex bolt"), "{text}");
    Ok(())
}

// --- Isolation ----------------------------------------------------------------------------------

/// A member of both companies who edits products in each: files posted through Alpha land in
/// Alpha's folder and notes only, and Beta's page of the same product shows none of them.
#[laravel::test]
async fn a_member_of_both_companies_keeps_each_companys_files_apart(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let p = people().await?;
    crate::support::join(&p.beta, &p.ana).await?;
    crate::support::put_in_groups(&p.beta, &p.ana, &["inventory_manager"]).await?;

    upload_to(
        &app,
        &p.ana,
        "alpha",
        "product",
        &p.bolt.id.to_string(),
        "Alpha",
        vec![sheet("alpha-only.pdf")],
    )
    .await
    .assert_redirect();

    let beta_notes = page_notes(&app, &p.ana, format!("/beta/products/{}", p.bolt.id)).await;
    assert!(beta_notes.is_empty(), "{beta_notes:?}");
    let attachment = attachments_all().await?.remove(0);
    assert_eq!(attachment.company_id, p.alpha.id);
    app.get(format!("/beta/attachments/{}/original", attachment.id))
        .acting_as(&p.ana)
        .await
        .assert_not_found();
    Ok(())
}

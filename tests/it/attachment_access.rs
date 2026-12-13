//! Sprint 16 slice 3: opening, removing and deleting attachments for good (`attachment_versions`,
//! `attachment_removals`, `attachment_files`): each version with the record's view permission,
//! another company's attachment hidden, removed files for super admins only, Delete for good, the
//! headers, and the History entries staying in their company. One user per permission case:
//! permissions load once per test.

use crate::support::{
    TwoCompanies, attach, customer, entries, join, jpeg, member_in, override_access, page_history, pdf, po_line,
    product, purchase_order, put_in_groups, put_original, supplier, two_companies,
};
use app::access::Permission;
use app::attachments;
use app::models::{Attachment, AttachmentStatus, AuditLog, Company, Note, NoteKind, User};
use app::records::RecordType;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::storage;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::json;

const VERSIONS: [&str; 3] = ["preview", "view", "original"];

/// A note written straight to the table (notes may be inserted, never changed).
async fn note_in(company: &Company, record_type: RecordType, record_id: i64, author: &User) -> laravel::Result<Note> {
    create!(Note {
        company_id: company.id,
        record_type: record_type,
        record_id: record_id,
        kind: NoteKind::Note,
        body: "See the files.",
        mentions: Json(Vec::new()),
        user_id: author.id,
        user_name: &author.name,
        created_at: laravel::now().timestamp(),
    })
    .await
}

/// A ready photo on `note` with its original and both WebP versions on the (fake) disk; each WebP
/// holds its own marker text so a test can tell which file was served.
async fn photo_on(note: &Note, name: &str) -> laravel::Result<Attachment> {
    let photo = attach(note, name, &jpeg(40, 30)).await?;
    put_original(&photo, &jpeg(40, 30)).await?;
    storage::put(&photo.webp_path(Attachment::PREVIEW_SIZE), b"preview-256".to_vec()).await?;
    storage::put(&photo.webp_path(Attachment::VIEW_SIZE), b"view-1600".to_vec()).await?;
    Ok(photo)
}

async fn pdf_on(note: &Note, name: &str) -> laravel::Result<Attachment> {
    let file = attach(note, name, &pdf()).await?;
    put_original(&file, &pdf()).await?;
    Ok(file)
}

async fn super_admin(email: &str) -> laravel::Result<User> {
    create!(User::factory() { name: "Sam Super", email: email, is_super_admin: true }).await
}

async fn reload(attachment: &Attachment) -> Attachment {
    Attachment::find(attachment.id).await.unwrap().expect("the row stays")
}

fn url(code: &str, attachment: &Attachment, version: &str) -> String {
    format!("/{code}/attachments/{}/{version}", attachment.id)
}

fn removal_url(code: &str, attachment: &Attachment) -> String {
    format!("/{code}/attachments/{}/removal", attachment.id)
}

fn file_url(code: &str, attachment: &Attachment) -> String {
    format!("/{code}/attachments/{}/file", attachment.id)
}

struct Setup {
    s: TwoCompanies,
    note: Note,
    bolt_id: i64,
}

/// "Hex bolt M8", shared and owned by Beta, with a note in Alpha by its member.
async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    // Alpha's member views products there (Inventory: User), without editing them.
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    let note = note_in(&s.alpha, RecordType::Product, bolt.id, &s.alpha_user).await?;
    Ok(Setup {
        s,
        note,
        bolt_id: bolt.id,
    })
}

async fn remove_as(app: &Application, user: &User, attachment: &Attachment) -> TestResponse {
    app.post(removal_url("alpha", attachment))
        .acting_as(user)
        .json(json!({}))
        .await
}

async fn delete_as(app: &Application, user: &User, attachment: &Attachment) -> TestResponse {
    app.delete(file_url("alpha", attachment))
        .acting_as(user)
        .header("accept", "application/json")
        .await
}

fn count_events(rows: &[AuditLog], event: &str) -> usize {
    rows.iter().filter(|row| row.event == event).count()
}

// --- Opening ------------------------------------------------------------------------------------

#[laravel::test]
async fn each_version_opens_with_the_records_view_permission(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let viewer = member_in(&s.alpha, "Val Viewer", "val@viewer.test", &["inventory_user"]).await?;

    let preview = app.get(url("alpha", &photo, "preview")).acting_as(&viewer).await;
    preview.assert_ok().assert_header("content-type", "image/webp");
    assert_eq!(preview.text(), "preview-256");

    let view = app.get(url("alpha", &photo, "view")).acting_as(&viewer).await;
    view.assert_ok().assert_header("content-type", "image/webp");
    assert_eq!(view.text(), "view-1600");

    let original = app.get(url("alpha", &photo, "original")).acting_as(&viewer).await;
    original
        .assert_ok()
        .assert_download("shelf.jpg")
        .assert_header("content-type", "image/jpeg")
        .assert_header("content-length", &jpeg(40, 30).len().to_string());
    Ok(())
}

#[laravel::test]
async fn the_original_downloads_the_stored_file_under_its_name(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let manual = pdf_on(&note, "Manual v2.pdf").await?;

    let response = app
        .get(url("alpha", &manual, "original"))
        .acting_as(&s.alpha_user)
        .await;
    response
        .assert_ok()
        .assert_download("Manual v2.pdf")
        .assert_header("content-type", "application/pdf")
        .assert_header_contains("content-disposition", "attachment;");
    // The PDF fixture is plain ASCII, so the text is the bytes.
    assert_eq!(response.text().as_bytes(), pdf().as_slice());
    Ok(())
}

#[laravel::test]
async fn a_pdf_opens_inline_as_its_view_and_has_no_preview(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let manual = pdf_on(&note, "manual.pdf").await?;

    let view = app.get(url("alpha", &manual, "view")).acting_as(&s.alpha_user).await;
    view.assert_ok()
        .assert_header("content-type", "application/pdf")
        .assert_header("content-disposition", r#"inline; filename="manual.pdf""#)
        .assert_header("cache-control", "private, no-store")
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("cross-origin-resource-policy", "same-origin")
        // The file response's `sandbox` policy would keep the browser's PDF viewer out.
        .assert_header(
            "content-security-policy",
            "default-src 'none'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'",
        );
    assert_eq!(view.text().as_bytes(), pdf().as_slice());

    app.get(url("alpha", &manual, "preview"))
        .acting_as(&s.alpha_user)
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn every_version_is_private_no_store_and_nosniff(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let manual = pdf_on(&note, "manual.pdf").await?;

    for version in VERSIONS {
        app.get(url("alpha", &photo, version))
            .acting_as(&s.alpha_user)
            .await
            .assert_ok()
            .assert_header("cache-control", "private, no-store")
            .assert_header("x-content-type-options", "nosniff")
            .assert_header("cross-origin-resource-policy", "same-origin")
            .assert_header_contains("content-security-policy", "sandbox");
    }
    for version in ["view", "original"] {
        app.get(url("alpha", &manual, version))
            .acting_as(&s.alpha_user)
            .await
            .assert_ok()
            .assert_header("cross-origin-resource-policy", "same-origin");
    }
    Ok(())
}

#[laravel::test]
async fn an_unknown_version_is_404(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;

    for version in ["thumbnail", "256", "original.jpg", "Original"] {
        app.get(url("alpha", &photo, version))
            .acting_as(&s.alpha_user)
            .await
            .assert_not_found();
    }
    Ok(())
}

#[laravel::test]
async fn a_hostile_name_downloads_with_a_safe_disposition(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    // Uploads strip control characters; the header must be safe even if one got through.
    let file = pdf_on(&note, "Résumé \"final\"\r\n; x=../a\\b.pdf").await?;

    let response = app.get(url("alpha", &file, "original")).acting_as(&s.alpha_user).await;
    response.assert_ok().assert_header(
        "content-disposition",
        "attachment; filename=\"Resume _final_; x=.._a_b.pdf\"; \
         filename*=UTF-8''R%C3%A9sum%C3%A9%20%22final%22%0D%0A%3B%20x%3D..%2Fa%5Cb.pdf",
    );
    let disposition = response.header("content-disposition").unwrap_or_default().to_owned();
    assert!(!disposition.contains(['\r', '\n']));
    assert_eq!(disposition.matches('"').count(), 2, "only the fallback's own quotes");
    Ok(())
}

#[laravel::test]
async fn an_image_not_ready_has_no_webp_versions_but_its_original_downloads(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;

    for status in [AttachmentStatus::Processing, AttachmentStatus::Failed] {
        let mut photo = photo_on(&note, "shelf.jpg").await?;
        update!(photo { status: status }).await?;
        for version in ["preview", "view"] {
            app.get(url("alpha", &photo, version))
                .acting_as(&s.alpha_user)
                .await
                .assert_not_found();
        }
        app.get(url("alpha", &photo, "original"))
            .acting_as(&s.alpha_user)
            .await
            .assert_ok()
            .assert_download("shelf.jpg");
    }
    Ok(())
}

#[laravel::test]
async fn a_file_missing_on_disk_is_404_not_500(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let photo = attach(&note, "shelf.jpg", &jpeg(40, 30)).await?;

    for version in VERSIONS {
        app.get(url("alpha", &photo, version))
            .acting_as(&s.alpha_user)
            .await
            .assert_not_found();
    }
    Ok(())
}

#[laravel::test]
async fn without_the_records_view_permission_every_version_is_403(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let manual = pdf_on(&note, "manual.pdf").await?;
    // A member of Alpha with no groups: no `products:view`.
    let stranger = member_in(&s.alpha, "Sid Stranger", "sid@stranger.test", &[]).await?;

    for version in VERSIONS {
        app.get(url("alpha", &photo, version))
            .acting_as(&stranger)
            .await
            .assert_forbidden();
        app.get(url("alpha", &manual, version))
            .acting_as(&stranger)
            .await
            .assert_forbidden();
    }
    Ok(())
}

#[laravel::test]
async fn another_companys_attachment_is_404_through_this_companys_url(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, bolt_id } = setup().await?;
    let alphas = photo_on(&note, "alpha.jpg").await?;
    let beta_note = note_in(&s.beta, RecordType::Product, bolt_id, &s.beta_user).await?;
    let betas = photo_on(&beta_note, "beta.jpg").await?;

    let root = super_admin("root@access.test").await?;
    let both = member_in(&s.alpha, "Bo Both", "bo@both.test", &["inventory_manager"]).await?;
    join(&s.beta, &both).await?;
    put_in_groups(&s.beta, &both, &["inventory_manager"]).await?;

    for user in [&root, &both] {
        for version in VERSIONS {
            app.get(url("alpha", &betas, version))
                .acting_as(user)
                .await
                .assert_not_found();
            app.get(url("alpha", &alphas, version))
                .acting_as(user)
                .await
                .assert_ok();
            app.get(url("beta", &betas, version)).acting_as(user).await.assert_ok();
        }
        remove_as(&app, user, &betas).await.assert_not_found();
        delete_as(&app, user, &betas).await.assert_not_found();
    }
    assert!(!reload(&betas).await.is_removed());
    // An Alpha-only member never reaches Beta's company at all.
    app.get(url("beta", &betas, "original"))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    Ok(())
}

// --- Remove -------------------------------------------------------------------------------------

#[laravel::test]
async fn remove_hides_the_file_keeps_it_and_writes_one_entry(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let Setup { s, note, bolt_id } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let editor = member_in(&s.alpha, "Eve Editor", "eve@editor.test", &["inventory_manager"]).await?;

    app.post(removal_url("alpha", &photo))
        .acting_as(&editor)
        .from(&format!("/alpha/products/{bolt_id}"))
        .await
        .assert_redirect_back();

    let removed = reload(&photo).await;
    assert_eq!(removed.removed_by, Some(editor.id));
    assert!(removed.removed_at.is_some() && !removed.is_deleted());
    disk.assert_exists(&photo.original_path()).await;
    disk.assert_exists(&photo.webp_path(Attachment::PREVIEW_SIZE)).await;

    // Removing again changes nothing and writes nothing.
    remove_as(&app, &editor, &photo).await.assert_redirect();
    assert_eq!(reload(&photo).await.removed_at, removed.removed_at);

    let rows = entries("attachment", photo.id).await?;
    assert_eq!(count_events(&rows, "attachment.removed"), 1);
    let entry = &rows[0];
    assert_eq!(entry.record_label, "shelf.jpg on Hex bolt M8");
    assert_eq!((entry.subject_type.as_str(), entry.subject_id), ("product", bolt_id));
    assert_eq!((entry.company_id, entry.owner_company_id), (Some(s.alpha.id), None));
    assert_eq!(entry.user_id, Some(editor.id));
    Ok(())
}

#[laravel::test]
async fn a_removed_file_opens_only_for_a_super_admin(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let editor = member_in(&s.alpha, "Eve Editor", "eve@editor.test", &["inventory_manager"]).await?;
    let root = super_admin("root@access.test").await?;
    remove_as(&app, &editor, &photo).await.assert_redirect();

    for version in VERSIONS {
        app.get(url("alpha", &photo, version))
            .acting_as(&editor)
            .await
            .assert_forbidden();
        app.get(url("alpha", &photo, version))
            .acting_as(&s.alpha_user)
            .await
            .assert_forbidden();
        app.get(url("alpha", &photo, version))
            .acting_as(&root)
            .await
            .assert_ok();
    }
    Ok(())
}

#[laravel::test]
async fn remove_needs_the_records_edit_permission(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    // Views products but doesn't edit them.
    let viewer = member_in(&s.alpha, "Val Viewer", "val@viewer.test", &["inventory_user"]).await?;

    remove_as(&app, &viewer, &photo).await.assert_forbidden();
    assert!(!reload(&photo).await.is_removed());

    let editor = member_in(&s.alpha, "Eve Editor", "eve@editor.test", &["inventory_manager"]).await?;
    remove_as(&app, &editor, &photo).await.assert_redirect();
    assert!(reload(&photo).await.is_removed());
    Ok(())
}

#[laravel::test]
async fn remove_checks_access_again_under_the_lock(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let editor = member_in(&s.alpha, "Eve Editor", "eve@editor.test", &["inventory_manager"]).await?;
    let target = attachments::target(&photo).await?;
    target.ensure_can_attach(&editor, &s.alpha).await?;

    // Access taken away after the request loaded it: the fresh re-check refuses.
    override_access(&s.alpha, &editor, &[(Permission::ProductsEdit, false)]).await?;
    let refused = attachments::remove(&editor, &s.alpha, &photo).await;
    assert_eq!(refused.unwrap_err().status().as_u16(), 403);
    assert!(!reload(&photo).await.is_removed());
    assert!(entries("attachment", photo.id).await?.is_empty());
    Ok(())
}

/// The re-check under the lock for a contact: the edit permission of a role it has, read fresh.
#[laravel::test]
async fn remove_checks_a_contacts_role_again_under_the_lock(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let vendor = supplier(&s.alpha, "Acme Supply").await?;
    let buyer = customer(&s.alpha, "Northwind Retail").await?;
    let editor = member_in(&s.alpha, "Pia Purchaser", "pia@editor.test", &[]).await?;
    override_access(
        &s.alpha,
        &editor,
        &[(Permission::SuppliersView, true), (Permission::SuppliersEdit, true)],
    )
    .await?;
    let vendor_note = note_in(&s.alpha, RecordType::Partner, vendor.id, &editor).await?;
    let sheet = pdf_on(&vendor_note, "prices.pdf").await?;
    attachments::target(&sheet)
        .await?
        .ensure_can_attach(&editor, &s.alpha)
        .await?;
    // A customer-only contact never took files from a suppliers editor, fresh or not.
    let buyer_note = note_in(&s.alpha, RecordType::Partner, buyer.id, &editor).await?;
    let terms = pdf_on(&buyer_note, "terms.pdf").await?;
    let refused = attachments::remove(&editor, &s.alpha, &terms).await;
    assert_eq!(refused.unwrap_err().status().as_u16(), 403);

    override_access(&s.alpha, &editor, &[(Permission::SuppliersView, true)]).await?;
    let refused = attachments::remove(&editor, &s.alpha, &sheet).await;
    assert_eq!(refused.unwrap_err().status().as_u16(), 403);
    assert!(!reload(&sheet).await.is_removed());
    assert!(entries("attachment", sheet.id).await?.is_empty());
    Ok(())
}

/// The re-check under the lock for a purchase order: `purchase-orders:edit`, read fresh.
#[laravel::test]
async fn remove_checks_a_purchase_orders_edit_again_under_the_lock(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let vendor = supplier(&s.alpha, "Acme Supply").await?;
    let order = purchase_order(&s.alpha, &vendor, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;
    let editor = member_in(&s.alpha, "Pia Purchaser", "pia@editor.test", &[]).await?;
    override_access(
        &s.alpha,
        &editor,
        &[
            (Permission::PurchaseOrdersView, true),
            (Permission::PurchaseOrdersEdit, true),
        ],
    )
    .await?;
    let note = note_in(&s.alpha, RecordType::PurchaseOrder, order.id, &editor).await?;
    let quote = pdf_on(&note, "quote.pdf").await?;
    attachments::target(&quote)
        .await?
        .ensure_can_attach(&editor, &s.alpha)
        .await?;

    override_access(&s.alpha, &editor, &[(Permission::PurchaseOrdersView, true)]).await?;
    let refused = attachments::remove(&editor, &s.alpha, &quote).await;
    assert_eq!(refused.unwrap_err().status().as_u16(), 403);
    assert!(!reload(&quote).await.is_removed());
    assert!(entries("attachment", quote.id).await?.is_empty());

    // Given back: the fresh check lets it through.
    override_access(
        &s.alpha,
        &editor,
        &[
            (Permission::PurchaseOrdersView, true),
            (Permission::PurchaseOrdersEdit, true),
        ],
    )
    .await?;
    attachments::remove(&editor, &s.alpha, &quote).await?;
    assert!(reload(&quote).await.is_removed());
    Ok(())
}

// Two removals racing the lock, or access changing between the lock and the commit, can't be
// shown on the tests' single connection; `remove` re-reads access under the attachment's lock.

// --- Delete for good ----------------------------------------------------------------------------

#[laravel::test]
async fn delete_for_good_is_for_super_admins_only(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let admin = member_in(
        &s.alpha,
        "Ada Admin",
        "ada@admin.test",
        &["inventory_manager", app::access::ADMINISTRATOR],
    )
    .await?;
    remove_as(&app, &admin, &photo).await.assert_redirect();

    delete_as(&app, &admin, &photo).await.assert_forbidden();
    delete_as(&app, &s.alpha_user, &photo).await.assert_forbidden();
    assert!(!reload(&photo).await.is_deleted());
    Ok(())
}

#[laravel::test]
async fn delete_for_good_is_refused_on_a_file_not_removed(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let Setup { note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let root = super_admin("root@access.test").await?;

    delete_as(&app, &root, &photo).await.assert_invalid(&["attachment"]);
    assert!(!reload(&photo).await.is_deleted());
    disk.assert_exists(&photo.original_path()).await;
    assert!(entries("attachment", photo.id).await?.is_empty());
    Ok(())
}

/// From the note box (a browser request), the refusal comes back as an error toast on the page,
/// since there is no field to show it next to.
#[laravel::test]
async fn a_refused_delete_for_good_shows_as_an_error_toast(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { note, bolt_id, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let root = super_admin("root@access.test").await?;

    app.delete(file_url("alpha", &photo))
        .acting_as(&root)
        .from(&format!("/alpha/products/{bolt_id}"))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .flash("error", "Remove the file before deleting it for good.");
    assert!(!reload(&photo).await.is_deleted());
    Ok(())
}

#[laravel::test]
async fn the_31st_delete_for_good_in_a_minute_gets_429(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { note, .. } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let root = super_admin("root@access.test").await?;

    app.freeze_time();
    for _ in 0..30 {
        delete_as(&app, &root, &photo).await.assert_invalid(&["attachment"]);
    }
    delete_as(&app, &root, &photo).await.assert_status(429);
    Ok(())
}

#[laravel::test]
async fn delete_for_good_deletes_the_folder_keeps_the_row_and_writes_one_entry(
    app: Application,
) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let Setup { s, note, bolt_id } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let other = photo_on(&note, "other.jpg").await?;
    let editor = member_in(&s.alpha, "Eve Editor", "eve@editor.test", &["inventory_manager"]).await?;
    let root = super_admin("root@access.test").await?;
    remove_as(&app, &editor, &photo).await.assert_redirect();

    app.delete(file_url("alpha", &photo))
        .acting_as(&root)
        .from(&format!("/alpha/products/{bolt_id}"))
        .await
        .assert_redirect_back();

    let deleted = reload(&photo).await;
    assert_eq!(deleted.deleted_by, Some(root.id));
    assert!(deleted.is_deleted() && deleted.is_removed());
    disk.assert_missing(&photo.original_path()).await;
    disk.assert_missing(&photo.webp_path(Attachment::PREVIEW_SIZE)).await;
    disk.assert_missing(&photo.webp_path(Attachment::VIEW_SIZE)).await;
    disk.assert_exists(&other.original_path()).await;

    // A second request (or one racing the first) finds it deleted under the lock: no second entry.
    delete_as(&app, &root, &photo).await.assert_invalid(&["attachment"]);
    let rows = entries("attachment", photo.id).await?;
    assert_eq!(count_events(&rows, "attachment.deleted"), 1);
    assert_eq!(count_events(&rows, "attachment.removed"), 1);
    let entry = rows.iter().find(|row| row.event == "attachment.deleted").unwrap();
    assert_eq!(entry.record_label, "shelf.jpg on Hex bolt M8");
    assert_eq!(entry.user_id, Some(root.id));

    // Even a super admin can't open a file that is gone.
    for version in VERSIONS {
        app.get(url("alpha", &photo, version))
            .acting_as(&root)
            .await
            .assert_not_found();
    }
    Ok(())
}

// --- History ------------------------------------------------------------------------------------

#[laravel::test]
async fn the_entries_show_on_the_records_history_in_this_company_only(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let Setup { s, note, bolt_id } = setup().await?;
    let photo = photo_on(&note, "shelf.jpg").await?;
    let root = super_admin("root@access.test").await?;
    let alpha_editor = member_in(&s.alpha, "Eve Editor", "eve@editor.test", &["inventory_manager"]).await?;
    let beta_viewer = member_in(&s.beta, "Ben Viewer", "ben@viewer.test", &["inventory_manager"]).await?;
    remove_as(&app, &alpha_editor, &photo).await.assert_redirect();
    delete_as(&app, &root, &photo).await.assert_redirect();

    let alpha = page_history(&app, &alpha_editor, format!("/alpha/products/{bolt_id}")).await;
    let events: Vec<&str> = alpha
        .iter()
        .filter(|entry| entry["recordType"] == "attachment")
        .map(|entry| entry["event"].as_str().unwrap())
        .collect();
    assert_eq!(events, ["attachment.deleted", "attachment.removed"]);
    assert!(
        alpha
            .iter()
            .filter(|entry| entry["recordType"] == "attachment")
            .all(|entry| entry["recordLabel"] == "shelf.jpg on Hex bolt M8")
    );

    // The product is shared and owned by Beta, yet Beta's history never shows Alpha's file.
    let beta = page_history(&app, &beta_viewer, format!("/beta/products/{bolt_id}")).await;
    assert!(beta.iter().all(|entry| entry["recordType"] != "attachment"));
    Ok(())
}

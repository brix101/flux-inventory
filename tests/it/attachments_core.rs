//! Sprint 16 slice 1, attachments core: the `attachments` table's keys and checks (a note from
//! another company is refused through the composite key), who may attach files to each record type
//! (`Target::can_attach`, one user per case: permissions load once per test), `images::optimize`
//! reading uploads above `storage::get`'s 8 MiB, the attachment audit labels and the history entry
//! staying in its company, the support fixtures, and the attachment routes answering 404 until
//! their slices.

use std::io::Cursor;

use crate::support::{
    TwoCompanies, attach, customer, customer_and_supplier, jpeg, override_access, pdf, po_line, product,
    purchase_order, put_original, set_po_state, supplier, two_companies,
};
use app::access::Permission;
use app::models::{Attachment, AttachmentKind, AttachmentStatus, Company, CompanyUser, Note, NoteKind, PoState, User};
use app::records::{RecordType, Target};
use app::{attachments, audit, images};
use image::{DynamicImage, ImageFormat, RgbImage};
use laravel::db::{self, Json};
use laravel::model::{create, joined};
use laravel::storage;
use laravel::testing::prelude::*;

fn key_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_foreign_key_violation(&error))
}

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

/// A note written straight to the table (notes may be inserted, never changed).
async fn note_in(company: &Company, record_type: RecordType, record_id: i64, author: &User) -> laravel::Result<Note> {
    create!(Note {
        company_id: company.id,
        record_type: record_type,
        record_id: record_id,
        kind: NoteKind::Note,
        body: "See the photo.",
        mentions: Json(Vec::new()),
        user_id: author.id,
        user_name: &author.name,
        created_at: laravel::now().timestamp(),
    })
    .await
}

/// A member of `company` with no groups and exactly these permissions, as overrides.
async fn member_with(company: &Company, email: &str, permissions: &[Permission]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Pat Person", email: email }).await?;
    company
        .users()
        .attach((&user, joined!(CompanyUser { is_default: true })))
        .await?;
    let grants: Vec<(Permission, bool)> = permissions.iter().map(|permission| (*permission, true)).collect();
    override_access(company, &user, &grants).await?;
    Ok(user)
}

// --- The table ----------------------------------------------------------------------------------

#[laravel::test]
async fn an_attachment_keeps_to_its_notes_company(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let alpha_note = note_in(&s.alpha, RecordType::Product, bolt.id, &s.alpha_user).await?;
    let beta_note = note_in(&s.beta, RecordType::Product, bolt.id, &s.beta_user).await?;

    let photo = attach(&alpha_note, "shelf.jpg", &jpeg(40, 30)).await?;
    assert_eq!(photo.company_id, s.alpha.id);
    assert_eq!(photo.note_id, Some(alpha_note.id));
    assert_eq!((photo.kind, photo.extension.as_str()), (AttachmentKind::Image, "jpg"));

    // Alpha's attachment pointing at Beta's note: the composite key refuses it.
    let crossed = create!(Attachment::factory() {
        company: &s.alpha,
        record_id: bolt.id,
        note_id: beta_note.id,
    })
    .await;
    assert!(key_violation(crossed), "a note from another company is refused");

    // Without a note (Sprint 18's payment form) is fine.
    let loose = create!(Attachment::factory() { company: &s.alpha, record_id: bolt.id }).await?;
    assert_eq!(loose.note_id, None);
    Ok(())
}

#[laravel::test]
async fn the_table_refuses_mismatched_types_and_unremoved_deletes(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = &s.alpha_user;

    let mixed = create!(Attachment::factory() {
        company: &s.alpha,
        kind: AttachmentKind::Pdf,
        content_type: "image/jpeg",
        extension: "jpg",
    })
    .await;
    assert!(check_violation(mixed), "kind, content type and extension go together");

    let svg = create!(Attachment::factory() {
        company: &s.alpha,
        content_type: "image/svg+xml",
        extension: "svg",
    })
    .await;
    assert!(check_violation(svg), "only JPEG, PNG, WebP and PDF");

    let empty = create!(Attachment::factory() { company: &s.alpha, size: 0 }).await;
    assert!(check_violation(empty), "a file has bytes");

    let blank = create!(Attachment::factory() { company: &s.alpha, original_name: "  " }).await;
    assert!(check_violation(blank), "a file has a name");

    let deleted_unremoved = create!(Attachment::factory() {
        company: &s.alpha,
        deleted_by: user.id,
        deleted_at: laravel::now().timestamp(),
    })
    .await;
    assert!(
        check_violation(deleted_unremoved),
        "only a removed file is deleted for good"
    );

    let deleted = create!(Attachment::factory() {
        company: &s.alpha,
        removed_by: user.id,
        removed_at: laravel::now().timestamp(),
        deleted_by: user.id,
        deleted_at: laravel::now().timestamp(),
    })
    .await?;
    assert!(deleted.is_removed() && deleted.is_deleted());
    Ok(())
}

#[laravel::test]
async fn a_new_attachment_is_processing_and_its_files_sit_in_its_companys_folder(
    _app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let note = note_in(&s.alpha, RecordType::Product, bolt.id, &s.alpha_user).await?;

    let pending = create!(Attachment {
        company_id: s.alpha.id,
        record_type: RecordType::Product,
        record_id: bolt.id,
        note_id: note.id,
        original_name: "invoice.pdf",
        kind: AttachmentKind::Pdf,
        content_type: "application/pdf",
        extension: "pdf",
        size: 512,
        folder: laravel::str::uuid(),
        uploaded_at: laravel::now().timestamp(),
    })
    .await?;
    assert_eq!(pending.status, AttachmentStatus::Processing, "the column's default");

    let folder = format!("companies/{}/attachments/{}", s.alpha.id, pending.folder);
    assert_eq!(pending.folder_path(), folder);
    assert_eq!(pending.original_path(), format!("{folder}/original.pdf"));
    assert_eq!(
        pending.webp_path(Attachment::PREVIEW_SIZE),
        format!("{folder}/256.webp")
    );
    assert_eq!(pending.webp_path(Attachment::VIEW_SIZE), format!("{folder}/1600.webp"));
    Ok(())
}

#[laravel::test]
async fn the_fixtures_are_what_they_say(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let note = note_in(&s.alpha, RecordType::Product, bolt.id, &s.alpha_user).await?;

    let photo = jpeg(64, 48);
    let decoded = image::load_from_memory_with_format(&photo, ImageFormat::Jpeg).expect("a JPEG");
    assert_eq!((decoded.width(), decoded.height()), (64, 48));
    assert!(pdf().starts_with(b"%PDF-") && pdf().ends_with(b"%%EOF\n"));

    let file = attach(&note, "invoice.pdf", &pdf()).await?;
    assert_eq!(
        (file.kind, file.content_type.as_str(), file.size),
        (AttachmentKind::Pdf, "application/pdf", pdf().len() as i64)
    );
    put_original(&file, &pdf()).await?;
    assert_eq!(storage::get(&file.original_path()).await?.to_vec(), pdf());
    Ok(())
}

// --- Who may attach -----------------------------------------------------------------------------

#[laravel::test]
async fn a_product_takes_files_from_products_edit(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Owned by Beta: shared, so Alpha's editors attach too.
    let bolt = Target::Product(product(&s.beta, "Hex bolt M8", "HB-M8").await?);

    let viewer = member_with(&s.alpha, "viewer@attach.test", &[Permission::ProductsView]).await?;
    let editor = member_with(
        &s.alpha,
        "editor@attach.test",
        &[Permission::ProductsView, Permission::ProductsEdit],
    )
    .await?;
    let blind = member_with(&s.alpha, "blind@attach.test", &[Permission::ProductsEdit]).await?;

    assert!(!bolt.can_attach(&viewer, &s.alpha).await?, "view only");
    assert!(bolt.can_attach(&editor, &s.alpha).await?);
    assert!(!bolt.can_attach(&blind, &s.alpha).await?, "edit without view");
    assert!(!bolt.can_attach(&s.alpha_user, &s.alpha).await?, "no groups");

    let refused = bolt.ensure_can_attach(&viewer, &s.alpha).await.unwrap_err();
    assert_eq!(refused.status(), 403);
    bolt.ensure_can_attach(&editor, &s.alpha).await?;
    Ok(())
}

#[laravel::test]
async fn a_contact_takes_files_from_the_edit_permission_of_a_role_it_has(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let buyer = Target::Partner(customer(&s.alpha, "Northwind Retail").await?);
    let both = Target::Partner(customer_and_supplier(&s.alpha, "Acme Trading").await?);
    let vendor = Target::Partner(supplier(&s.alpha, "Acme Supply").await?);

    let customer_editor = member_with(
        &s.alpha,
        "customers@attach.test",
        &[Permission::CustomersView, Permission::CustomersEdit],
    )
    .await?;
    let supplier_editor = member_with(
        &s.alpha,
        "suppliers@attach.test",
        &[Permission::SuppliersView, Permission::SuppliersEdit],
    )
    .await?;
    let customer_viewer = member_with(&s.alpha, "looker@attach.test", &[Permission::CustomersView]).await?;
    // Sees customers, edits suppliers: no role of a customer-only contact to edit.
    let crossed = member_with(
        &s.alpha,
        "crossed@attach.test",
        &[Permission::CustomersView, Permission::SuppliersEdit],
    )
    .await?;

    assert!(buyer.can_attach(&customer_editor, &s.alpha).await?);
    assert!(
        !vendor.can_attach(&customer_editor, &s.alpha).await?,
        "can't see a supplier"
    );
    assert!(both.can_attach(&customer_editor, &s.alpha).await?);

    assert!(vendor.can_attach(&supplier_editor, &s.alpha).await?);
    assert!(both.can_attach(&supplier_editor, &s.alpha).await?);
    assert!(!buyer.can_attach(&supplier_editor, &s.alpha).await?);

    assert!(!buyer.can_attach(&customer_viewer, &s.alpha).await?, "view only");
    assert!(!buyer.can_attach(&crossed, &s.alpha).await?);
    Ok(())
}

#[laravel::test]
async fn a_purchase_order_takes_files_from_purchase_orders_edit_in_any_state_and_only_at_home(
    _app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let draft = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "12")]).await?;
    let cancelled = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "5", "12")]).await?;
    let cancelled = set_po_state(&cancelled, PoState::Cancelled).await?;
    let (draft, cancelled) = (Target::PurchaseOrder(draft), Target::PurchaseOrder(cancelled));

    let editor = member_with(
        &s.alpha,
        "buyer@attach.test",
        &[Permission::PurchaseOrdersView, Permission::PurchaseOrdersEdit],
    )
    .await?;
    let viewer = member_with(&s.alpha, "reader@attach.test", &[Permission::PurchaseOrdersView]).await?;
    // Edits POs in Beta: Alpha's PO is never Beta's to attach to.
    let beta_editor = member_with(
        &s.beta,
        "beta-buyer@attach.test",
        &[Permission::PurchaseOrdersView, Permission::PurchaseOrdersEdit],
    )
    .await?;

    assert!(draft.can_attach(&editor, &s.alpha).await?);
    assert!(cancelled.can_attach(&editor, &s.alpha).await?, "any state");
    assert!(!draft.can_attach(&viewer, &s.alpha).await?);
    assert_eq!(
        draft.ensure_can_attach(&viewer, &s.alpha).await.unwrap_err().status(),
        403
    );

    assert!(!draft.can_attach(&beta_editor, &s.beta).await?);
    assert_eq!(
        draft
            .ensure_can_attach(&beta_editor, &s.beta)
            .await
            .unwrap_err()
            .status(),
        404,
        "another company's document stays hidden"
    );
    Ok(())
}

#[laravel::test]
async fn a_super_admin_may_attach_to_anything_here(_app: Application) -> laravel::Result<()> {
    let TwoCompanies { alpha, beta, .. } = two_companies().await?;
    let root = create!(User::factory() { name: "Sam Super", email: "sam@attach.test", is_super_admin: true }).await?;
    let acme = supplier(&alpha, "Acme Supply").await?;
    let bolt = product(&alpha, "Hex bolt M8", "HB-M8").await?;
    let order = purchase_order(&alpha, &acme, &root, vec![po_line(&bolt, "1", "1")]).await?;

    assert!(Target::Product(bolt).can_attach(&root, &alpha).await?);
    assert!(Target::Partner(acme).can_attach(&root, &alpha).await?);
    let order = Target::PurchaseOrder(order);
    assert!(order.can_attach(&root, &alpha).await?);
    assert!(
        !order.can_attach(&root, &beta).await?,
        "still only in the PO's own company"
    );
    Ok(())
}

// --- The optimizer's read limit -----------------------------------------------------------------

/// A PNG of random-looking pixels, which doesn't compress: about `width * height * 3` bytes.
fn noise_png(width: u32, height: u32) -> Vec<u8> {
    let mut state: u32 = 2_463_534_242;
    let image = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let [r, g, b, _] = state.to_le_bytes();
        image::Rgb([r, g, b])
    }));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).unwrap();
    bytes.into_inner()
}

#[laravel::test]
async fn the_optimizer_reads_a_9_mb_upload(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let big = noise_png(1800, 1700);
    assert!(big.len() > 9_000_000 && big.len() < 10 << 20, "{} bytes", big.len());
    storage::put("uploads/big/original.png", big).await?;

    assert!(
        storage::get("uploads/big/original.png").await.is_err(),
        "storage::get alone stops at 8 MiB"
    );
    images::optimize("uploads/big/original.png", "uploads/big", &[Attachment::PREVIEW_SIZE]).await?;

    disk.assert_exists("uploads/big/256.webp").await;
    let preview = storage::get("uploads/big/256.webp").await?;
    let preview = image::load_from_memory_with_format(&preview, ImageFormat::WebP).expect("a WebP");
    assert_eq!(preview.width(), 256);
    assert!(preview.height() < 256, "fitted, keeping its shape");
    Ok(())
}

// --- History ------------------------------------------------------------------------------------

#[test]
fn the_attachment_events_and_record_type_have_labels() {
    assert!(audit::EVENTS.contains(&"attachment.removed"));
    assert!(audit::EVENTS.contains(&"attachment.deleted"));
    assert!(audit::RECORD_TYPES.contains(&"attachment"));
    assert_eq!(audit::event_label("attachment.removed"), "Attachment removed");
    assert_eq!(audit::event_label("attachment.deleted"), "Attachment deleted for good");
    assert_eq!(audit::record_type_label("attachment"), "Attachment");
}

#[laravel::test]
async fn an_attachment_entry_shows_on_its_record_in_its_company_only(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Shared and owned by Beta: still only Alpha's history shows Alpha's file.
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    let note = note_in(&s.alpha, RecordType::Product, bolt.id, &s.alpha_user).await?;
    let photo = attach(&note, "shelf.jpg", &jpeg(40, 30)).await?;

    let target = attachments::target(&photo).await?;
    let record = photo.audit_record_on(&target);
    assert_eq!(
        (record.record_type, record.record_id, record.label.as_str()),
        ("attachment", photo.id, "shelf.jpg on Hex bolt M8")
    );
    assert_eq!((record.subject_type, record.subject_id), ("product", bolt.id));
    assert_eq!((record.company_id, record.owner_company_id), (Some(s.alpha.id), None));

    audit::transaction(async || {
        audit::change(
            photo.audit_record_on(&target),
            "attachment.removed",
            "Attachment",
            Some("shelf.jpg".to_owned()),
            None,
        )
        .await
    })
    .await?;

    let alpha = audit::history(s.alpha.id, "product", bolt.id).await?;
    let alpha = serde_json::to_value(&alpha)?;
    assert_eq!(alpha[0]["event"], "attachment.removed");
    assert_eq!(alpha[0]["recordLabel"], "shelf.jpg on Hex bolt M8");
    let beta = audit::history(s.beta.id, "product", bolt.id).await?;
    assert!(
        serde_json::to_value(&beta)?
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["event"] != "attachment.removed"),
        "Beta never sees Alpha's file"
    );
    Ok(())
}

// --- Routes -------------------------------------------------------------------------------------

#[laravel::test]
async fn another_companys_attachment_does_not_bind_through_this_companys_url(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let note = note_in(&s.alpha, RecordType::Product, bolt.id, &s.alpha_user).await?;
    let photo = attach(&note, "shelf.jpg", &jpeg(40, 30)).await?;
    // Through Beta, Alpha's attachment doesn't bind at all.
    app.get(format!("/beta/attachments/{}/preview", photo.id))
        .acting_as(&s.beta_user)
        .await
        .assert_not_found();
    Ok(())
}
